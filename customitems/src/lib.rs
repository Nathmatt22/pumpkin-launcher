//! CustomItems - plugin Pumpkin façon "CraftEngine" (MVP)
//!
//! - Items customs : config + resource pack + `/custom give`
//! - Blocs customs : etat dedie d'un bloc vanilla (four, pilier...), rendu par le resource pack
//! - Generation : monde "volcano" (biome volcanique) avec minerai de rubis
//! - Interface : `/custom` ouvre un coffre listant tous les items/blocs customs (clic = recevoir)

#![cfg(target_family = "wasm")]

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex, RwLock};

use pumpkin_plugin_api::{
    ChunkBuffer, Context, EventPriority, ItemStack, ItemStackExt, Plugin, PluginMetadata, Result, Screen,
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
        biomes::Biome,
        server::{CustomBiomeConfig, Dimension},
        world::{
            BlockDirection, BlockFlags, BlockPos, World, get_block_by_name, resolve_block_state,
        },
    },
    register_plugin,
    worldgen::{ChunkGenerator, register_chunk_generator},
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
    /// Proprietes qui definissent l'etat custom (ex: facing = "north").
    #[serde(default)]
    state: BTreeMap<String, String>,
    /// Id de l'item lache au minage (par defaut le bloc lui-meme).
    #[serde(default)]
    drop: Option<String>,
}

fn default_block_base() -> String {
    "minecraft:furnace".to_string()
}

#[derive(Clone, Debug, serde::Deserialize)]
struct VolcanoConfig {
    #[serde(default = "default_volcano_world")]
    world: String,
    #[serde(default = "default_volcano_seed")]
    seed: i64,
    #[serde(default = "default_volcano_biome")]
    biome: String,
}

fn default_volcano_biome() -> String {
    "customitems:volcano".to_string()
}

fn default_volcano_world() -> String {
    "volcano".to_string()
}

fn default_volcano_seed() -> i64 {
    424242
}

impl Default for VolcanoConfig {
    fn default() -> Self {
        Self {
            world: default_volcano_world(),
            seed: default_volcano_seed(),
            biome: default_volcano_biome(),
        }
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
struct Config {
    #[serde(default)]
    pack: PackConfig,
    #[serde(default)]
    items: Vec<ItemConfig>,
    #[serde(default)]
    blocks: Vec<BlockConfig>,
    #[serde(default)]
    volcano: VolcanoConfig,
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

/// Bloc custom résolu : état du bloc de base (ex: furnace[facing=north,lit=false]).
#[derive(Clone, Debug)]
struct ResolvedBlock {
    id: String,
    state_id: u16,
    base_name: String,
    state: BTreeMap<String, String>,
    drop: Option<String>,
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
        // Proprietes par defaut du bloc de base, puis celles de la config.
        let mut state: BTreeMap<String, String> = BTreeMap::new();
        if base_name == "furnace" {
            state.insert("lit".to_string(), "false".to_string());
        }
        for (key, value) in &block.state {
            state.insert(key.clone(), value.clone());
        }
        let props: Vec<(String, String)> = state
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let state_text: Vec<String> = state.iter().map(|(k, v)| format!("{k}={v}")).collect();
        match resolve_block_state(&block.base, &props) {
            Some(state_id) => {
                tracing::info!(
                    "CustomItems: bloc {} -> {}[{}] state={}",
                    block.id,
                    base_name,
                    state_text.join(","),
                    state_id
                );
                out.push(ResolvedBlock {
                    id: block.id.clone(),
                    state_id,
                    base_name,
                    state,
                    drop: block.drop.clone(),
                });
            }
            None => {
                tracing::warn!(
                    "CustomItems: etat introuvable pour {} ({}[{}])",
                    block.id,
                    block.base,
                    state_text.join(",")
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
            "Â§f{name}"
        ))))
        .await;
    if !lore.is_empty() {
        let lines = lore
            .iter()
            .map(|line| TextComponent::from_legacy_string(&format!("Â§7{line}")))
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


/// Retourne le bloc custom present a `pos` : meme bloc de base et memes proprietes.
fn custom_block_at(world: &World, pos: BlockPos) -> Option<ResolvedBlock> {
    let state = world.get_block_state(pos);
    let base_name = state.block_name.rsplit(':').next().unwrap_or(&state.block_name);
    current_blocks().into_iter().find(|b| {
        b.base_name == base_name
            && b.state.iter().all(|(key, value)| {
                state
                    .properties
                    .iter()
                    .any(|(k, v)| k == key && v == value)
            })
    })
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
        let drop_id = block.drop.clone().unwrap_or_else(|| block.id.clone());
        if let Some(stack) = build_by_id(&drop_id).await {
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
        tracing::info!("Bloc custom {} casse (drop {} au sol)", block.id, drop_id);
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

// ------------------------------------------------------------- generation

/// Melange deterministe de coordonnees + graine.
fn hash2(x: i32, z: i32, seed: i64) -> u32 {
    let mut h = (seed as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (x as i64 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (z as i64 as u64).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    (h ^ (h >> 31)) as u32
}

fn hash3(x: i32, y: i32, z: i32, seed: i64) -> u32 {
    hash2(y.wrapping_add((seed as i32).wrapping_mul(1013)), hash2(x, z, seed) as i32, seed ^ 0x55AA)
}

fn hash_f2(x: i32, z: i32, seed: i64) -> f64 {
    (hash2(x, z, seed) % 10_000) as f64 / 10_000.0
}

/// Bruit de valeur lisse entre -1 et 1.
fn value_noise(x: f64, z: f64, seed: i64) -> f64 {
    let xi = x.floor() as i32;
    let zi = z.floor() as i32;
    let fx = x - f64::from(xi);
    let fz = z - f64::from(zi);
    let u = fx * fx * (3.0 - 2.0 * fx);
    let v = fz * fz * (3.0 - 2.0 * fz);
    let a = hash_f2(xi, zi, seed) * 2.0 - 1.0;
    let b = hash_f2(xi + 1, zi, seed) * 2.0 - 1.0;
    let c = hash_f2(xi, zi + 1, seed) * 2.0 - 1.0;
    let d = hash_f2(xi + 1, zi + 1, seed) * 2.0 - 1.0;
    let top = a + (b - a) * u;
    let bottom = c + (d - c) * u;
    top + (bottom - top) * v
}

const VOLCANO_CELL: i32 = 224;
const VOLCANO_CRATER: f64 = 5.5;
/// Rayon (en blocs) de la zone volcanique autour de 0,0. Au-dela : biome plaine.
const VOLCANO_BIOME_RADIUS: f64 = 768.0;

/// Volcan le plus proche d'un point : (cx, cz, rayon, hauteur).
fn nearest_volcano(wx: f64, wz: f64, seed: i64) -> (f64, f64, f64, f64) {
    let cell_x = (wx / f64::from(VOLCANO_CELL)).floor() as i32;
    let cell_z = (wz / f64::from(VOLCANO_CELL)).floor() as i32;
    let mut best: Option<(f64, f64, f64, f64, f64)> = None;
    for dx in -1..=1 {
        for dz in -1..=1 {
            let cx_cell = cell_x + dx;
            let cz_cell = cell_z + dz;
            let (cx, cz, radius, height) = if cx_cell == 0 && cz_cell == 0 {
                (0.0, 0.0, 38.0, 44.0)
            } else {
                let base_x = f64::from(cx_cell * VOLCANO_CELL);
                let base_z = f64::from(cz_cell * VOLCANO_CELL);
                let jx = hash_f2(cx_cell, cz_cell, seed ^ 11) * 120.0 - 60.0;
                let jz = hash_f2(cx_cell, cz_cell, seed ^ 23) * 120.0 - 60.0;
                let radius = 26.0 + hash_f2(cx_cell, cz_cell, seed ^ 37) * 14.0;
                let height = 30.0 + hash_f2(cx_cell, cz_cell, seed ^ 51) * 18.0;
                (base_x + 112.0 + jx, base_z + 112.0 + jz, radius, height)
            };
            // Les volcans restent dans la zone volcanique.
            if (cx * cx + cz * cz).sqrt() > VOLCANO_BIOME_RADIUS - 40.0 {
                continue;
            }
            let d = ((wx - cx).powi(2) + (wz - cz).powi(2)).sqrt();
            if d < radius && best.is_none_or(|b| d < b.4) {
                best = Some((cx, cz, radius, height, d));
            }
        }
    }
    match best {
        Some((cx, cz, radius, height, _)) => (cx, cz, radius, height),
        None => (0.0, 0.0, 0.0, 0.0),
    }
}

/// Infos du terrain a un point : hauteur, distance au volcan, dans un cone,
/// dans la zone volcanique.
fn terrain_at(wx: f64, wz: f64, seed: i64) -> (i32, f64, bool, bool) {
    let mut base = 64.0
        + value_noise(wx / 90.0, wz / 90.0, seed) * 5.0
        + value_noise(wx / 28.0, wz / 28.0, seed ^ 7) * 2.0;
    let in_volcano = (wx * wx + wz * wz).sqrt() <= VOLCANO_BIOME_RADIUS;
    if !in_volcano {
        return (base.floor() as i32, 0.0, false, false);
    }
    let (cx, cz, radius, height) = nearest_volcano(wx, wz, seed);
    let d = ((wx - cx).powi(2) + (wz - cz).powi(2)).sqrt();
    let mut in_cone = false;
    if radius > 0.0 && d < radius {
        in_cone = true;
        let mut cone = height * (1.0 - d / radius).powf(1.35);
        if d < VOLCANO_CRATER {
            cone -= 8.0 * (1.0 - d / VOLCANO_CRATER);
        }
        base += cone.max(0.0);
    }
    (base.floor() as i32, d, in_cone && radius > 0.0, true)
}

/// Point d'apparition sur le flanc du grand volcan (proche de 0,0).
fn volcano_spawn(seed: i64) -> (f64, f64, f64) {
    let x = 74.0;
    let z = 0.0;
    let (top, _, _, _) = terrain_at(x, z, seed);
    (x + 0.5, f64::from(top) + 2.0, z + 0.5)
}

struct VolcanoGenerator {
    seed: i64,
    stone: u16,
    basalt: u16,
    blackstone: u16,
    obsidian: u16,
    magma: u16,
    lava: u16,
    ore: u16,
    grass: u16,
    dirt: u16,
    oak_log: u16,
    oak_leaves: u16,
}

impl VolcanoGenerator {
    fn new(seed: i64) -> Self {
        let resolve = |name: &str, props: &[(&str, &str)]| -> u16 {
            let props: Vec<(String, String)> = props
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect();
            resolve_block_state(name, &props).unwrap_or(1)
        };
        let ore = current_blocks()
            .into_iter()
            .find(|b| b.id == "ruby_ore")
            .map(|b| b.state_id)
            .unwrap_or_else(|| resolve("minecraft:purpur_pillar", &[("axis", "y")]));
        Self {
            seed,
            stone: resolve("minecraft:stone", &[]),
            basalt: resolve("minecraft:basalt", &[("axis", "y")]),
            blackstone: resolve("minecraft:blackstone", &[]),
            obsidian: resolve("minecraft:obsidian", &[]),
            magma: resolve("minecraft:magma_block", &[]),
            lava: resolve("minecraft:lava", &[]),
            ore,
            grass: resolve("minecraft:grass_block", &[("snowy", "false")]),
            dirt: resolve("minecraft:dirt", &[]),
            oak_log: resolve("minecraft:oak_log", &[("axis", "y")]),
            oak_leaves: resolve(
                "minecraft:oak_leaves",
                &[("distance", "7"), ("persistent", "true"), ("waterlogged", "false")],
            ),
        }
    }

    fn top_block(&self, wx: i32, wz: i32, d: f64, in_cone: bool) -> u16 {
        if in_cone && d < VOLCANO_CRATER {
            return self.lava;
        }
        if in_cone {
            return match hash2(wx, wz, self.seed ^ 91) % 100 {
                0..=49 => self.basalt,
                50..=84 => self.blackstone,
                85..=92 => self.magma,
                _ => self.obsidian,
            };
        }
        match hash2(wx, wz, self.seed ^ 77) % 100 {
            0..=54 => self.basalt,
            55..=84 => self.blackstone,
            85..=96 => self.stone,
            _ => self.magma,
        }
    }
}

impl ChunkGenerator for VolcanoGenerator {
    async fn generate_biomes(&self, chunk: ChunkBuffer) {
        let base_x = f64::from(chunk.x() * 16);
        let base_z = f64::from(chunk.z() * 16);
        let dist_min = (base_x * base_x + base_z * base_z).sqrt();
        let far_x = base_x + 16.0;
        let far_z = base_z + 16.0;
        let dist_max = (far_x * far_x + far_z * far_z).sqrt();
        if dist_max <= VOLCANO_BIOME_RADIUS {
            chunk.fill_biome(Biome::BasaltDeltas);
            return;
        }
        if dist_min > VOLCANO_BIOME_RADIUS {
            chunk.fill_biome(Biome::Plains);
            return;
        }
        // Chunk a cheval sur la limite : biome par cellule 4x4x4.
        let min_y = chunk.min_y();
        let max_y = min_y + chunk.height() as i32;
        for lx in (0..16u8).step_by(4) {
            for lz in (0..16u8).step_by(4) {
                let wx = base_x + f64::from(lx) + 2.0;
                let wz = base_z + f64::from(lz) + 2.0;
                let biome = if (wx * wx + wz * wz).sqrt() <= VOLCANO_BIOME_RADIUS {
                    Biome::BasaltDeltas
                } else {
                    Biome::Plains
                };
                let mut y = min_y;
                while y < max_y {
                    chunk.set_biome(lx, y, lz, biome);
                    y += 4;
                }
            }
        }
    }

    async fn generate_noise(&self, chunk: ChunkBuffer) {
        let base_x = chunk.x() * 16;
        let base_z = chunk.z() * 16;
        let min_y = chunk.min_y();
        for lx in 0..16u8 {
            for lz in 0..16u8 {
                let wx = base_x + i32::from(lx);
                let wz = base_z + i32::from(lz);
                let (top, d, in_cone, in_volcano) =
                    terrain_at(f64::from(wx), f64::from(wz), self.seed);
                chunk.fill_range(lx, min_y, top, lz, self.stone);
                if !in_volcano {
                    // Plaine normale : herbe + terre.
                    chunk.set_block(lx, top, lz, self.grass);
                    chunk.set_block(lx, top - 1, lz, self.dirt);
                    chunk.set_block(lx, top - 2, lz, self.dirt);
                    chunk.set_block(lx, top - 3, lz, self.dirt);
                    continue;
                }
                let surface = self.top_block(wx, wz, d, in_cone);
                if in_cone && d < VOLCANO_CRATER {
                    // Lac de lave dans le cratere, fond en obsidienne.
                    let lava_top = top;
                    let lava_bottom = top - 2;
                    for y in lava_bottom..=lava_top {
                        chunk.set_block(lx, y, lz, self.lava);
                    }
                    for y in (top - 6)..lava_bottom {
                        chunk.set_block(lx, y, lz, self.obsidian);
                    }
                } else if in_cone {
                    chunk.set_block(lx, top, lz, surface);
                    chunk.set_block(lx, top - 1, lz, self.blackstone);
                    chunk.set_block(lx, top - 2, lz, self.basalt);
                } else {
                    chunk.set_block(lx, top, lz, surface);
                    chunk.set_block(lx, top - 1, lz, self.blackstone);
                    chunk.set_block(lx, top - 2, lz, self.stone);
                }
            }
        }
    }

    async fn generate_features(&self, chunk: ChunkBuffer) {
        let base_x = chunk.x() * 16;
        let base_z = chunk.z() * 16;
        let mut tree_lx: Vec<u8> = Vec::new();
        let mut tree_lz: Vec<u8> = Vec::new();
        for lx in 0..16u8 {
            for lz in 0..16u8 {
                let wx = base_x + i32::from(lx);
                let wz = base_z + i32::from(lz);
                let (top, d, in_cone, in_volcano) =
                    terrain_at(f64::from(wx), f64::from(wz), self.seed);
                if !in_volcano {
                    continue;
                }
                if !in_cone || d < VOLCANO_CRATER + 1.0 {
                    continue;
                }
                let low = top - 26;
                let high = top - 2;
                for y in low..=high {
                    if chunk.get_block(lx, y, lz) != self.stone {
                        continue;
                    }
                    if hash3(wx, y, wz, self.seed ^ 0x1234) % 48 == 0 {
                        chunk.set_block(lx, y, lz, self.ore);
                    }
                }
            }
        }
        // Arbres dans la plaine (hors zone volcanique).
        let tree_count = hash2(chunk.x(), chunk.z(), self.seed ^ 0x5555) % 3;
        for i in 0..tree_count {
            let lx = (hash2(chunk.x().wrapping_mul(31).wrapping_add(i as i32), chunk.z(), self.seed ^ 0x81)
                % 14) as u8
                + 1;
            let lz = (hash2(chunk.x(), chunk.z().wrapping_mul(17).wrapping_add(i as i32), self.seed ^ 0x93)
                % 14) as u8
                + 1;
            let wx = base_x + i32::from(lx);
            let wz = base_z + i32::from(lz);
            let (top, _, _, in_volcano) = terrain_at(f64::from(wx), f64::from(wz), self.seed);
            if in_volcano {
                continue;
            }
            let trunk = 4 + (hash2(wx, wz, self.seed ^ 0x77) % 2) as i32;
            let crown = top + trunk;
            for y in (top + 1)..=crown {
                chunk.set_block(lx, y, lz, self.oak_log);
            }
            for dy in -1i32..=1 {
                let radius: i32 = if dy == 1 { 1 } else { 2 };
                for dx in -radius..=radius {
                    for dz in -radius..=radius {
                        if dx.abs() == radius && dz.abs() == radius && dy != 0 {
                            continue;
                        }
                        let x = i32::from(lx) + dx;
                        let z = i32::from(lz) + dz;
                        if !(0..16).contains(&x) || !(0..16).contains(&z) {
                            continue;
                        }
                        let y = crown + dy;
                        if chunk.get_block(x as u8, y, z as u8) == 0 {
                            chunk.set_block(x as u8, y, z as u8, self.oak_leaves);
                        }
                    }
                }
            }
            let _ = (&mut tree_lx, &mut tree_lz);
        }
    }
}

/// Enregistre le biome custom aupres du serveur (ID + couleurs envoyes aux clients).
/// Doit etre fait avant la connexion du premier joueur.
fn register_volcano_biome(server: &Server, biome_id: &str) {
    let biome = CustomBiomeConfig {
        id: biome_id.to_string(),
        has_precipitation: false,
        temperature: 2.0,
        downfall: 0.0,
        sky_color: 0x2b1512,
        fog_color: Some(0x5a2a18),
        water_color: 0xd94a12,
        water_fog_color: Some(0x7a2a12),
        grass_color: None,
        foliage_color: None,
    };
    match server.register_custom_biome(&biome) {
        Ok(raw_id) => tracing::info!(
            "CustomItems: biome custom '{}' enregistre (id reseau {})",
            biome_id,
            raw_id
        ),
        Err(err) => tracing::warn!(
            "CustomItems: impossible d'enregistrer le biome '{}': {}",
            biome_id,
            err
        ),
    }
}

static VOLCANO_GENERATOR_ID: LazyLock<RwLock<Option<u32>>> = LazyLock::new(|| RwLock::new(None));

async fn ensure_volcano_world(server: &Server) -> World {
    let cfg = current_config();
    let seed = cfg.volcano.seed;
    let id = {
        let mut guard = VOLCANO_GENERATOR_ID.write().unwrap();
        match *guard {
            Some(id) => id,
            None => {
                let id = register_chunk_generator(VolcanoGenerator::new(seed));
                *guard = Some(id);
                id
            }
        }
    };
    let world = server
        .create_world_with_seed(cfg.volcano.world.clone(), Dimension::Overworld, Some(seed))
        .await;
    world.set_chunk_generator(id);
    tracing::info!(
        "CustomItems: monde '{}' pret (seed {}, generateur {})",
        cfg.volcano.world,
        seed,
        id
    );
    world
}

/// `/custom volcano` : teleporte le joueur dans le monde volcanique.
struct VolcanoCmd;

impl CommandHandler for VolcanoCmd {
    async fn handle(
        &self,
        sender: CommandSender,
        server: Server,
        _args: ConsumedArgs,
    ) -> std::result::Result<i32, CommandError> {
        let Some(player) = sender.as_player() else {
            return Err(CommandError::CommandFailed(TextComponent::text(
                "Commande joueur uniquement.",
            )));
        };
        let world = ensure_volcano_world(&server).await;
        let seed = current_config().volcano.seed;
        let pos = volcano_spawn(seed);
        player.teleport(pos, None, None, world).await;
        player.send_system_message(
            TextComponent::from_legacy_string("§aBienvenue dans le biome volcanique !"),
            false,
        );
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
            version: "0.5.0".into(),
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
        let volcano = CommandNode::literal("volcano").execute(VolcanoCmd);
        let custom = Command::new(&["custom".to_string()], "Gere les items et blocs custom")
            .execute(OpenMenu)
            .then(give)
            .then(giveplayer)
            .then(list)
            .then(pack)
            .then(volcano);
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
        let server = context.get_server();
        register_volcano_biome(&server, &current_config().volcano.biome);
        let _ = ensure_volcano_world(&server).await;
        tracing::info!("CustomItems: commande /custom et evenements enregistres");
        Ok(())
    }
}

register_plugin!(CustomItems);
