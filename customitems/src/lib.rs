//! CustomItems - plugin Pumpkin façon "CraftEngine" (MVP)
//!
//! - Items customs : config + resource pack + `/custom give`
//! - Blocs customs : note_block avec etat dedie (note + instrument), rendu par le resource pack
//! - Interface : `/custom` ouvre un coffre listant tous les items/blocs customs (clic = recevoir)

#![cfg(target_family = "wasm")]

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, RwLock};

use pumpkin_plugin_api::{
    Context, EventPriority, ItemStack, ItemStackExt, Plugin, PluginMetadata, Result, Screen,
    Server, TextComponent,
    commands::{CommandHandler, CommandSuggestionHandler},
    events::{
        BlockBreakEvent, BlockPlaceEvent, BlockRedstoneEvent, EventHandler, EventRef,
        InventoryClickEvent, InventoryCloseEvent, NotePlayEvent, PlayerInteractEvent,
        PlayerJoinEvent,
    },
    host::{
        command::{
            Arg, ArgumentType, Command, CommandError, CommandNode, CommandSender,
            CommandSuggestion, CommandSuggestions, ConsumedArgs, StringType, SuggestionRequest,
        },
        common::GameMode,
        event::InteractAction,
        gui::Gui,
        permission::{Permission, PermissionDefault, PermissionLevel},
        player::{JavaResourcePack, Player},
        uuid::Uuid,
        world::{
            BlockDirection, BlockFlags, BlockPos, World, get_block_by_name, resolve_block_state,
        },
    },
    register_plugin,
};

/// Config par défaut embarquée dans le wasm.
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

#[derive(Clone, Debug, serde::Deserialize)]
struct BlockConfig {
    id: String,
    #[serde(default = "default_block_base")]
    base: String,
    name: String,
    #[serde(default)]
    lore: Vec<String>,
    #[serde(default = "default_facing")]
    facing: String,
}

fn default_block_base() -> String {
    "minecraft:furnace".to_string()
}

fn default_facing() -> String {
    "north".to_string()
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
struct Config {
    #[serde(default)]
    pack: PackConfig,
    #[serde(default)]
    items: Vec<ItemConfig>,
    #[serde(default)]
    blocks: Vec<BlockConfig>,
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

/// Bloc custom résolu : état du bloc de base (ex: stonecutter[facing=north]).
#[derive(Clone, Debug)]
struct ResolvedBlock {
    id: String,
    state_id: u16,
    base_name: String,
    facing: String,
}

static BLOCKS: LazyLock<RwLock<Vec<ResolvedBlock>>> = LazyLock::new(|| RwLock::new(Vec::new()));

const PACK_UUID: Uuid = Uuid {
    high: 0x4365_7374_6f6d_4974,
    low: 0x656d_7342_6167_0001,
};

fn current_config() -> Config {
    CONFIG.read().map(|c| c.clone()).unwrap_or_default()
}

fn current_blocks() -> Vec<ResolvedBlock> {
    BLOCKS.read().map(|b| b.clone()).unwrap_or_default()
}

fn resolve_blocks(cfg: &Config) -> Vec<ResolvedBlock> {
    let mut out = Vec::new();
    for block in &cfg.blocks {
        let base_name = block
            .base
            .rsplit(':')
            .next()
            .unwrap_or(&block.base)
            .to_string();
        let mut props = vec![("facing".to_string(), block.facing.clone())];
        if base_name == "furnace" {
            props.push(("lit".to_string(), "false".to_string()));
        }
        match resolve_block_state(&block.base, &props) {
            Some(state_id) => {
                tracing::info!(
                    "CustomItems: bloc {} -> {}[facing={}] state={}",
                    block.id,
                    base_name,
                    block.facing,
                    state_id
                );
                out.push(ResolvedBlock {
                    id: block.id.clone(),
                    state_id,
                    base_name,
                    facing: block.facing.clone(),
                });
            }
            None => {
                tracing::warn!(
                    "CustomItems: etat introuvable pour {} ({}[facing={}])",
                    block.id,
                    block.base,
                    block.facing
                );
            }
        }
    }
    out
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

async fn build_item_stack(
    base: &str,
    id: &str,
    name: &str,
    lore: &[String],
    amount: u8,
) -> ItemStack {
    let stack = ItemStack::of(base, amount.max(1));
    stack
        .set_item_model(Some(format!("custom:{id}")))
        .await;
    stack
        .set_custom_name(Some(TextComponent::from_legacy_string(&format!(
            "§f{name}"
        ))))
        .await;
    if !lore.is_empty() {
        let lines = lore
            .iter()
            .map(|line| TextComponent::from_legacy_string(&format!("§7{line}")))
            .collect();
        stack.set_lore(lines).await;
    }
    stack
}

/// Construit l'ItemStack d'un item ou d'un bloc custom par son id.
async fn build_by_id(id: &str) -> Option<ItemStack> {
    let cfg = current_config();
    if let Some(item) = cfg.items.iter().find(|i| i.id.eq_ignore_ascii_case(id)) {
        return Some(
            build_item_stack(&item.base, &item.id, &item.name, &item.lore, item.amount).await,
        );
    }
    if let Some(block) = cfg.blocks.iter().find(|b| b.id.eq_ignore_ascii_case(id)) {
        return Some(build_item_stack(&block.base, &block.id, &block.name, &block.lore, 1).await);
    }
    None
}

fn all_ids() -> Vec<String> {
    let cfg = current_config();
    let mut ids: Vec<String> = cfg.items.iter().map(|i| i.id.clone()).collect();
    ids.extend(cfg.blocks.iter().map(|b| b.id.clone()));
    ids
}

/// Retourne le bloc custom present a `pos` : meme bloc de base et meme facing.
fn custom_block_at(world: &World, pos: BlockPos) -> Option<ResolvedBlock> {
    let state = world.get_block_state(pos);
    let base_name = state.block_name.rsplit(':').next().unwrap_or(&state.block_name);
    let mut facing: Option<String> = None;
    let mut lit_false = true;
    for (key, value) in &state.properties {
        if key == "facing" {
            facing = Some(value.clone());
        } else if key == "lit" {
            lit_false = value == "false";
        }
    }
    if !lit_false {
        return None;
    }
    let facing = facing?;
    current_blocks()
        .into_iter()
        .find(|b| b.base_name == base_name && b.facing == facing)
}

fn block_for_item_model(model: &str) -> Option<ResolvedBlock> {
    let id = model.strip_prefix("custom:")?;
    current_blocks()
        .into_iter()
        .find(|b| b.id.eq_ignore_ascii_case(id))
}

// ---------------------------------------------------------------- commandes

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
    let Some(template) = build_by_id(item_id).await else {
        let ids = all_ids();
        return Err(CommandError::CommandFailed(TextComponent::from_legacy_string(
            &format!(
                "§cItem inconnu: {item_id}. Items: {}. Pour un autre joueur: /custom giveplayer <joueur> <item>",
                ids.join(", ")
            ),
        )));
    };
    for player in players {
        let leftover = player
            .get_inventory()
            .give_item(template.clone().await, true)
            .await;
        if leftover.is_some() {
            sender.send_system_message(TextComponent::from_legacy_string(&format!(
                "§eInventaire plein pour {}",
                player.get_name()
            )));
        } else {
            sender.send_system_message(TextComponent::from_legacy_string(&format!(
                "§aDonne {} a {}",
                item_id,
                player.get_name()
            )));
        }
    }
    Ok(1)
}

/// `/custom` : ouvre l'interface listant tous les items et blocs customs.
struct OpenMenu;

impl CommandHandler for OpenMenu {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> std::result::Result<i32, CommandError> {
        let Some(player) = sender.as_player() else {
            return Err(CommandError::CommandFailed(TextComponent::text(
                "Console: utilise /custom list ou /custom giveplayer <joueur> <item>",
            )));
        };
        open_menu(&player).await;
        Ok(1)
    }
}

static MENUS: LazyLock<Mutex<HashMap<(u64, u64), Vec<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn player_key(player: &Player) -> (u64, u64) {
    let id = player.get_id();
    (id.high, id.low)
}

async fn open_menu(player: &Player) {
    let ids = all_ids();
    if ids.is_empty() {
        player
            .send_system_message(TextComponent::text("Aucun item custom configure."), false);
        return;
    }
    let gui = Gui::new(Screen::Generic9x6, TextComponent::text("Items custom"));
    gui.set_allow_grab_items(false).await;
    gui.set_allow_put_items(false).await;
    for (slot, id) in ids.iter().enumerate().take(54) {
        if let Some(stack) = build_by_id(id).await {
            gui.set_item(slot as u32, stack).await;
        }
    }
    MENUS
        .lock()
        .unwrap()
        .insert(player_key(player), ids.into_iter().take(54).collect());
    player.open_gui(gui).await;
    tracing::info!("Menu custom ouvert pour {}", player.get_name());
}

/// `/custom give <item>` : se donne l'item a soi-meme.
struct GiveSelf;

impl CommandHandler for GiveSelf {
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

/// `/custom giveplayer <joueur> <item>` : donne l'item a un joueur (op/console).
struct GivePlayer;

impl CommandHandler for GivePlayer {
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

/// `/custom list`
struct List;

impl CommandHandler for List {
    async fn handle(
        &self,
        sender: CommandSender,
        _server: Server,
        _args: ConsumedArgs,
    ) -> std::result::Result<i32, CommandError> {
        let cfg = current_config();
        let mut text = String::from("§6Items custom:");
        for item in &cfg.items {
            text.push_str(&format!("\n§e- §f{} §7({})", item.id, item.name));
        }
        if !cfg.blocks.is_empty() {
            text.push_str("\n§6Blocs custom:");
            for block in &cfg.blocks {
                text.push_str(&format!("\n§e- §f{} §7({})", block.id, block.name));
            }
        }
        sender.send_system_message(TextComponent::from_legacy_string(&text));
        Ok((cfg.items.len() + cfg.blocks.len()) as i32)
    }
}

/// `/custom pack` : renvoie le pack à l'expediteur.
struct PackCmd;

impl CommandHandler for PackCmd {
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

/// Complete les ids d'items et de blocs dans les commandes.
struct ItemSuggest;

impl CommandSuggestionHandler for ItemSuggest {
    async fn suggest(
        &self,
        _sender: CommandSender,
        _server: Server,
        request: SuggestionRequest,
    ) -> CommandSuggestions {
        let prefix = request.remaining.to_lowercase();
        let cfg = current_config();
        let mut values: Vec<CommandSuggestion> = cfg
            .items
            .iter()
            .filter(|i| i.id.to_lowercase().starts_with(&prefix))
            .map(|i| CommandSuggestion {
                value: i.id.clone(),
                tooltip: Some(TextComponent::text(&i.name)),
            })
            .collect();
        values.extend(
            cfg.blocks
                .iter()
                .filter(|b| b.id.to_lowercase().starts_with(&prefix))
                .map(|b| CommandSuggestion {
                    value: b.id.clone(),
                    tooltip: Some(TextComponent::text(&b.name)),
                }),
        );
        CommandSuggestions {
            start: request.start,
            length: request.remaining.len() as u32,
            values,
        }
    }
}

// ------------------------------------------------------------- evenements

/// Clic dans l'interface `/custom` : donne l'item correspondant au slot.
struct OnInventoryClick;

impl EventHandler<InventoryClickEvent> for OnInventoryClick {
    async fn handle(&self, _server: Server, event: EventRef<'_, InventoryClickEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        let key = player_key(&ev.player);
        let entry = {
            let menus = MENUS.lock().unwrap();
            let Some(ids) = menus.get(&key) else {
                return;
            };
            if ev.slot < 0 {
                None
            } else {
                ids.get(ev.slot as usize).cloned()
            }
        };
        let _ = event.update(|e| e.cancelled = true);
        if let Some(id) = entry
            && let Some(stack) = build_by_id(&id).await
        {
            ev.player
                .get_inventory()
                .give_item(stack, true)
                .await;
        }
    }
}

/// Fermeture de l'interface : oublie le menu du joueur.
struct OnInventoryClose;

impl EventHandler<InventoryCloseEvent> for OnInventoryClose {
    async fn handle(&self, _server: Server, event: EventRef<'_, InventoryCloseEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        MENUS.lock().unwrap().remove(&player_key(&ev.player));
    }
}

/// Pose d'un bloc custom : on annule la pose vanilla et on place l'etat note_block dedie.
struct OnBlockPlace;

impl EventHandler<BlockPlaceEvent> for OnBlockPlace {
    async fn handle(&self, _server: Server, event: EventRef<'_, BlockPlaceEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        let player = ev.player;
        let pos = ev.block_pos;
        let Some(stack) = player.get_inventory().get_main_hand() else {
            return;
        };
        let Some(model) = stack.get_item_model().await.map(|m| m.to_string()) else {
            return;
        };
        let Some(block) = block_for_item_model(&model) else {
            return;
        };
        let _ = event.update(|e| e.cancelled = true);
        // Place l'etat custom et corrige tout de suite le client
        let flags = BlockFlags::NOTIFY_NEIGHBORS | BlockFlags::NOTIFY_LISTENERS;
        player
            .get_world()
            .set_block_state(pos, block.state_id, flags)
            .await;
        player.send_block_change(pos, block.state_id);
        // En survie on consomme l'item place, en creatif on le garde (comme un vrai bloc)
        if !matches!(player.get_gamemode(), GameMode::Creative) {
            let inventory = player.get_inventory();
            let count = stack.get_count().await;
            if count <= 1 {
                inventory.set_main_hand(None).await;
            } else {
                stack.set_count(count - 1).await;
                inventory.set_main_hand(Some(stack)).await;
            }
        }
        tracing::info!("Bloc custom {} place par {}", block.id, player.get_name());
    }
}

/// Casse d'un bloc custom : pas de drop vanilla, on fait tomber l'item custom
/// au sol (seulement avec une pioche, et pas en creatif).
struct OnBlockBreak;

impl EventHandler<BlockBreakEvent> for OnBlockBreak {
    async fn handle(&self, _server: Server, event: EventRef<'_, BlockBreakEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        let Some(block) = custom_block_at(&ev.target_world, ev.block_pos) else {
            return;
        };
        let _ = event.update(|e| e.should_drop = false);

        let creative = ev
            .player
            .as_ref()
            .is_some_and(|p| matches!(p.get_gamemode(), GameMode::Creative));
        if creative {
            return;
        }
        if let Some(player) = ev.player.as_ref() {
            let has_pickaxe = match player.get_inventory().get_main_hand() {
                Some(stack) => stack.has_tag("minecraft:pickaxes".to_string()).await,
                None => false,
            };
            if !has_pickaxe {
                tracing::info!(
                    "Bloc custom {} casse sans pioche par {} : pas de drop",
                    block.id,
                    player.get_name()
                );
                return;
            }
        }
        if let Some(stack) = build_by_id(&block.id).await {
            let drop_pos = (
                f64::from(ev.block_pos.x) + 0.5,
                f64::from(ev.block_pos.y) + 0.5,
                f64::from(ev.block_pos.z) + 0.5,
            );
            let drop_uuid = pumpkin_plugin_api::host::uuid::generate();
            ev.target_world
                .spawn_item_with_uuid(drop_pos, stack, drop_uuid, 0.0, 0.0)
                .await;
        }
        tracing::info!("Bloc custom {} casse (drop au sol)", block.id);
    }
}

/// Clic droit sur un bloc custom : empeche l'interaction du bloc de base
/// et place le bloc tenu contre lui si c'est un bloc placable.
struct OnInteract;

impl EventHandler<PlayerInteractEvent> for OnInteract {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerInteractEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        if !matches!(ev.action, InteractAction::RightClickBlock) {
            return;
        }
        let Some(clicked) = ev.clicked_pos else {
            return;
        };
        let player = ev.player;
        let world = player.get_world();
        if custom_block_at(&world, clicked).is_none() {
            return;
        }
        // Toujours annuler : le bloc custom ne doit pas ouvrir d'interface.
        let _ = event.update(|e| e.cancelled = true);

        let Some(face) = ev.clicked_face else {
            return;
        };
        let Some(stack) = player.get_inventory().get_main_hand() else {
            return;
        };
        let key = stack.get_registry_key().await;
        // Seuls les blocs placables peuvent etre poses contre le bloc custom.
        let Some(vanilla_block) = get_block_by_name(&key) else {
            return;
        };
        let target = match face {
            BlockDirection::Down => BlockPos { x: clicked.x, y: clicked.y - 1, z: clicked.z },
            BlockDirection::Up => BlockPos { x: clicked.x, y: clicked.y + 1, z: clicked.z },
            BlockDirection::North => BlockPos { x: clicked.x, y: clicked.y, z: clicked.z - 1 },
            BlockDirection::South => BlockPos { x: clicked.x, y: clicked.y, z: clicked.z + 1 },
            BlockDirection::West => BlockPos { x: clicked.x - 1, y: clicked.y, z: clicked.z },
            BlockDirection::East => BlockPos { x: clicked.x + 1, y: clicked.y, z: clicked.z },
        };
        if !world.get_block_state(target).replaceable {
            return;
        }
        let place_state = match stack.get_item_model().await.map(|m| m.to_string()) {
            Some(model) => match block_for_item_model(&model) {
                Some(custom) => custom.state_id,
                None => vanilla_block.default_state_id,
            },
            None => vanilla_block.default_state_id,
        };
        let flags = BlockFlags::NOTIFY_NEIGHBORS | BlockFlags::NOTIFY_LISTENERS;
        world.set_block_state(target, place_state, flags).await;
        player.send_block_change(target, place_state);
        if !matches!(player.get_gamemode(), GameMode::Creative) {
            let inventory = player.get_inventory();
            let count = stack.get_count().await;
            if count <= 1 {
                inventory.set_main_hand(None).await;
            } else {
                stack.set_count(count - 1).await;
                inventory.set_main_hand(Some(stack)).await;
            }
        }
    }
}

/// Redstone sur un bloc custom : on annule pour ne pas changer son etat.
struct OnRedstone;

impl EventHandler<BlockRedstoneEvent> for OnRedstone {
    async fn handle(&self, _server: Server, event: EventRef<'_, BlockRedstoneEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        if custom_block_at(&ev.target_world, ev.block_pos).is_some() {
            let _ = event.update(|e| e.cancelled = true);
        }
    }
}

/// Empeche le son de note_block (clic gauche / droit) sur un bloc custom.
struct OnNotePlay;

impl EventHandler<NotePlayEvent> for OnNotePlay {
    async fn handle(&self, server: Server, event: EventRef<'_, NotePlayEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        for world in server.get_all_worlds() {
            if custom_block_at(&world, ev.block_pos).is_some() {
                let _ = event.update(|e| e.cancelled = true);
                return;
            }
        }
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
            version: "0.3.1".into(),
            authors: vec!["Nathmatt22".into()],
            description: "Items et blocs customs facon CraftEngine: config, resource pack, /custom".into(),
            dependencies: Vec::new(),
            permissions: Vec::new(),
        }
    }

    async fn on_load(&self, context: Context) -> Result<()> {
        let cfg = Config::parse(DEFAULT_CONFIG);
        let blocks = resolve_blocks(&cfg);
        tracing::info!(
            "CustomItems charge: {} items, {} blocs, pack url = '{}'",
            cfg.items.len(),
            blocks.len(),
            cfg.pack.url
        );
        if let Ok(mut guard) = CONFIG.write() {
            *guard = cfg;
        }
        if let Ok(mut guard) = BLOCKS.write() {
            *guard = blocks;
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
        let custom = Command::new(&["custom".to_string()], "Gere les items et blocs custom")
            .execute(OpenMenu)
            .then(give)
            .then(giveplayer)
            .then(list)
            .then(pack);
        context
            .register_command(custom, "customitems:command".to_string())
            .await;

        context.register_event_handler::<PlayerJoinEvent, _>(OnJoin, EventPriority::Normal, false);
        context.register_event_handler::<InventoryClickEvent, _>(
            OnInventoryClick,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<InventoryCloseEvent, _>(
            OnInventoryClose,
            EventPriority::Normal,
            false,
        );
        context.register_event_handler::<BlockPlaceEvent, _>(
            OnBlockPlace,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<BlockBreakEvent, _>(
            OnBlockBreak,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<PlayerInteractEvent, _>(
            OnInteract,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<BlockRedstoneEvent, _>(
            OnRedstone,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<NotePlayEvent, _>(
            OnNotePlay,
            EventPriority::Normal,
            true,
        );
        tracing::info!("CustomItems: commande /custom et evenements enregistres");
        Ok(())
    }
}

register_plugin!(CustomItems);
