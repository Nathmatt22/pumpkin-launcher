//! CustomItems - plugin Pumpkin façon "CraftEngine" (MVP)
//!
//! - Lit une config (items custom + resource pack)
//! - Envoie le resource pack aux joueurs à la connexion
//! - Commande `/custom give <joueur> <item>`, `/custom list`, `/custom pack`, `/custom reload`

#![cfg(target_family = "wasm")]

use std::sync::{LazyLock, RwLock};

use pumpkin_plugin_api::{
    Context, EventPriority, ItemStack, ItemStackExt, Plugin, PluginMetadata, Result, Server,
    TextComponent,
    events::{EventHandler, EventRef, PlayerJoinEvent},
    host::{
        command::{
            Arg, ArgumentType, Command, CommandError, CommandNode, CommandSender, ConsumedArgs,
            StringType,
        },
        permission::{Permission, PermissionDefault, PermissionLevel},
        player::{JavaResourcePack, Player},
        uuid::Uuid,
    },
    register_plugin,
};

/// Config par défaut embarquée dans le wasm (sert de secours si le dossier de données n'est pas lisible).
const DEFAULT_CONFIG: &str = include_str!("../customitems.toml");

#[derive(Clone, Debug, serde::Deserialize)]
struct PackConfig {
    #[serde(default)]
    url: String,
    #[serde(default)]
    sha1: String,
    #[serde(default)]
    forced: bool,
    #[serde(default = "default_prompt")]
    prompt: String,
}

fn default_prompt() -> String {
    "Resource pack du serveur".to_string()
}

impl Default for PackConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            sha1: String::new(),
            forced: false,
            prompt: default_prompt(),
        }
    }
}

#[derive(Clone, Debug, serde::Deserialize)]
struct ItemConfig {
    id: String,
    base: String,
    name: String,
    #[serde(default)]
    lore: Vec<String>,
    #[serde(default = "default_count")]
    amount: u8,
}

fn default_count() -> u8 {
    1
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
struct Config {
    #[serde(default)]
    pack: PackConfig,
    #[serde(default)]
    items: Vec<ItemConfig>,
}

impl Config {
    fn parse(text: &str) -> Self {
        toml::from_str(text).unwrap_or_else(|err| {
            tracing::error!("Config invalide: {err}");
            Self::default()
        })
    }
}

static CONFIG: LazyLock<RwLock<Config>> = LazyLock::new(|| RwLock::new(Config::parse(DEFAULT_CONFIG)));

const PACK_UUID: Uuid = Uuid {
    high: 0x4365_7374_6f6d_4974, // "CestIt..."
    low: 0x656d_7342_6167_0001,
};

fn load_config() -> Config {
    Config::parse(DEFAULT_CONFIG)
}

fn current_config() -> Config {
    CONFIG.read().map(|c| c.clone()).unwrap_or_default()
}

async fn send_pack(player: &Player) {
    let cfg = current_config();
    if cfg.pack.url.is_empty() {
        return;
    }
    let Some(java) = player.as_java() else {
        return;
    };
    let pack = JavaResourcePack {
        id: PACK_UUID,
        url: cfg.pack.url.clone(),
        hash: cfg.pack.sha1.clone(),
        forced: cfg.pack.forced,
        prompt_message: Some(TextComponent::text(&cfg.pack.prompt)),
    };
    java.send_resource_pack(pack).await;
    tracing::info!("Resource pack envoye a {}", player.get_name());
}

struct OnJoin;

impl EventHandler<PlayerJoinEvent> for OnJoin {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerJoinEvent>) {
        let Ok(join) = event.get() else {
            return;
        };
        send_pack(&join.player).await;
    }
}

async fn build_item(item: &ItemConfig) -> ItemStack {
    let stack = ItemStack::of(item.base.as_str(), item.amount.max(1));
    stack
        .set_item_model(Some(format!("custom:{}", item.id)))
        .await;
    stack
        .set_custom_name(Some(TextComponent::from_legacy_string(&format!(
            "§f{}",
            item.name
        ))))
        .await;
    if !item.lore.is_empty() {
        let lore = item
            .lore
            .iter()
            .map(|line| TextComponent::from_legacy_string(&format!("§7{line}")))
            .collect();
        stack.set_lore(lore).await;
    }
    stack
}

fn arg_text(value: &Arg) -> Option<String> {
    match value {
        Arg::Simple(s) | Arg::Msg(s) => Some(s.clone()),
        _ => None,
    }
}

async fn give_to_players(
    sender: &CommandSender,
    players: Vec<Player>,
    item_id: &str,
) -> std::result::Result<i32, CommandError> {
    let cfg = current_config();
    let Some(item) = cfg.items.iter().find(|i| i.id.eq_ignore_ascii_case(item_id)) else {
        let ids: Vec<String> = cfg.items.iter().map(|i| i.id.clone()).collect();
        return Err(CommandError::CommandFailed(TextComponent::from_legacy_string(
            &format!(
                "§cItem inconnu: {item_id}. Items: {}. Pour un autre joueur: /custom giveplayer <joueur> <item>",
                ids.join(", ")
            ),
        )));
    };
    let stack = build_item(item).await;
    for player in players {
        let leftover = player.get_inventory().give_item(stack.clone().await, true).await;
        if leftover.is_some() {
            sender.send_system_message(TextComponent::from_legacy_string(&format!(
                "§eInventaire plein pour {}",
                player.get_name()
            )));
        } else {
            sender.send_system_message(TextComponent::from_legacy_string(&format!(
                "§aDonne {} a {}",
                item.id,
                player.get_name()
            )));
        }
    }
    Ok(1)
}

/// `/custom give <item>` : se donne l'item a soi-meme
struct GiveSelf;

impl pumpkin_plugin_api::commands::CommandHandler for GiveSelf {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        args: ConsumedArgs,
    ) -> std::result::Result<i32, CommandError> {
        let Some(player) = sender.as_player() else {
            return Err(CommandError::CommandFailed(TextComponent::text(
                "Console: utilise /custom giveplayer <joueur> <item>",
            )));
        };
        let item_id = arg_text(&args.get_value("item")).unwrap_or_default();
        give_to_players(&sender, vec![player], &item_id).await
    }
}

/// `/custom giveplayer <joueur> <item>` : donne l'item a un joueur (op/console)
struct GivePlayer;

impl pumpkin_plugin_api::commands::CommandHandler for GivePlayer {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        args: ConsumedArgs,
    ) -> std::result::Result<i32, CommandError> {
        let players = match args.get_value("player") {
            Arg::Players(list) => list,
            other => {
                return Err(CommandError::CommandFailed(TextComponent::text(
                    &format!("Joueur invalide: {other:?}"),
                )));
            }
        };
        let item_id = arg_text(&args.get_value("item")).unwrap_or_default();
        give_to_players(&sender, players, &item_id).await
    }
}

/// Complete les ids d'items dans les commandes
struct ItemSuggest;

impl pumpkin_plugin_api::commands::CommandSuggestionHandler for ItemSuggest {
    async fn suggest(
        &self,
        _sender: CommandSender,
        _server: Server,
        request: pumpkin_plugin_api::command::SuggestionRequest,
    ) -> pumpkin_plugin_api::command::CommandSuggestions {
        let prefix = request.remaining.to_lowercase();
        let cfg = current_config();
        let values = cfg
            .items
            .iter()
            .filter(|i| i.id.to_lowercase().starts_with(&prefix))
            .map(|i| pumpkin_plugin_api::command::CommandSuggestion {
                value: i.id.clone(),
                tooltip: Some(TextComponent::text(&i.name)),
            })
            .collect();
        pumpkin_plugin_api::command::CommandSuggestions {
            start: request.start,
            length: request.remaining.len() as u32,
            values,
        }
    }
}

/// `/custom list`
struct List;

impl pumpkin_plugin_api::commands::CommandHandler for List {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> std::result::Result<i32, CommandError> {
        let cfg = current_config();
        if cfg.items.is_empty() {
            sender.send_system_message(TextComponent::text("Aucun item custom configure."));
            return Ok(0);
        }
        let mut text = String::from("§6Items custom:");
        for item in &cfg.items {
            text.push_str(&format!("\n§e- §f{} §7({})", item.id, item.name));
        }
        sender.send_system_message(TextComponent::from_legacy_string(&text));
        Ok(cfg.items.len() as i32)
    }
}

/// `/custom pack` : renvoie le pack à l'expediteur
struct PackCmd;

impl pumpkin_plugin_api::commands::CommandHandler for PackCmd {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> std::result::Result<i32, CommandError> {
        let Some(player) = sender.as_player() else {
            return Err(CommandError::CommandFailed(TextComponent::text(
                "Commande joueur uniquement.",
            )));
        };
        send_pack(&player).await;
        Ok(1)
    }
}

struct CustomItems;

impl Plugin for CustomItems {
    fn new() -> Self {
        Self
    }

    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            name: "customitems".into(),
            version: "0.1.0".into(),
            authors: vec!["Nathmatt22".into()],
            description: "Items custom facon CraftEngine: config, resource pack, /custom give".into(),
            dependencies: Vec::new(),
            permissions: Vec::new(),
        }
    }

    async fn on_load(&self, context: Context) -> Result<()> {
        let cfg = load_config();
        tracing::info!(
            "CustomItems charge: {} items, pack url = '{}'",
            cfg.items.len(),
            cfg.pack.url
        );
        if let Ok(mut guard) = CONFIG.write() {
            *guard = cfg;
        }

        let permission = Permission {
            node: "customitems:command".into(),
            description: "Utiliser /custom".into(),
            default: PermissionDefault::Op(PermissionLevel::Two),
            children: Vec::new(),
        };
        let _ = context.register_permission(&permission);

        let give = CommandNode::literal("give").then(
            CommandNode::argument("item", &ArgumentType::String(StringType::SingleWord))
                .suggest(ItemSuggest)
                .execute(GiveSelf),
        );
        let giveplayer = CommandNode::literal("giveplayer").then(
            CommandNode::argument("player", &ArgumentType::Players).then(
                CommandNode::argument("item", &ArgumentType::String(StringType::SingleWord))
                    .suggest(ItemSuggest)
                    .execute(GivePlayer),
            ),
        );
        let list = CommandNode::literal("list").execute(List);
        let pack = CommandNode::literal("pack").execute(PackCmd);
        let custom = Command::new(&["custom".to_string()], "Gere les items custom")
            .then(give)
            .then(giveplayer)
            .then(list)
            .then(pack);
        context
            .register_command(custom, "customitems:command".to_string())
            .await;

        context.register_event_handler::<PlayerJoinEvent, _>(OnJoin, EventPriority::Normal, false);
        tracing::info!("CustomItems: commande /custom et event join enregistres");
        Ok(())
    }
}

register_plugin!(CustomItems);
