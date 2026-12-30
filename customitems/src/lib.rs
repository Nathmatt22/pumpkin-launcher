//! CustomItems - plugin Pumpkin façon "CraftEngine" (MVP)
//!
//! - Items customs : config + resource pack + `/custom give`
//! - Blocs customs : etat dedie d'un bloc vanilla (four, pilier...), rendu par le resource pack
//! - Generation : monde "volcano" (biome volcanique) avec minerai de rubis
//! - Interface : `/custom` ouvre un coffre listant tous les items/blocs customs (clic = recevoir)

#![cfg(target_family = "wasm")]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex, RwLock};

use pumpkin_plugin_api::{
    Context, EventPriority, ItemStack, ItemStackExt, Plugin, PluginMetadata, Result, Screen,
    Server, TextComponent,
    commands::{CommandHandler, CommandSuggestionHandler},
    events::{
        BlockBreakEvent, BlockPlaceEvent, BlockRedstoneEvent, DialogClickActionEvent, EventHandler,
        EventRef, InventoryClickEvent, InventoryCloseEvent, NotePlayEvent, PacketReceivedEvent,
        PlayerInteractEvent, PlayerJoinEvent, ServerTickStartEvent,
    },

    host::{
        command::{
            Arg, ArgumentType, Command, CommandError, CommandNode, CommandSender,
            CommandSuggestion, CommandSuggestions, ConsumedArgs, StringType, SuggestionRequest,
        },
        common::GameMode,
        event::InteractAction,
        gui::Gui,
        inventory::Inventory,
        permission::{Permission, PermissionDefault, PermissionLevel},
        player::{JavaResourcePack, Player},
        uuid::Uuid,
        server::{CustomBiomeConfig, Dimension},
        status_effect::{StatusEffectInstance, StatusEffectType},
        world::{
            BlockDirection, BlockFlags, BlockPos, GeneratorPhases, PhaseMode, World,
            get_all_blocks, get_block_by_name, resolve_block_state,
        },
    },
    persistent_data::PersistentDataHolder,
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
        let mut base_state: BTreeMap<String, String> = BTreeMap::new();
        if matches!(base_name.as_str(), "furnace" | "blast_furnace" | "smoker") {
            base_state.insert("lit".to_string(), "false".to_string());
        }
        for (key, value) in &block.state {
            base_state.insert(key.clone(), value.clone());
        }
        let candidate_states: Vec<BTreeMap<String, String>> = if block.id == "forge" {
            ["north", "east", "south", "west"]
                .iter()
                .map(|facing| {
                    let mut st = base_state.clone();
                    st.insert("facing".to_string(), (*facing).to_string());
                    st
                })
                .collect()
        } else {
            vec![base_state]
        };
        for state in candidate_states {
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
                        base_name: base_name.clone(),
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
        // Mini-map active par defaut a chaque connexion, et boss bar a re-creer.
        let pkey = player_key(&join.player);
        MINIMAP_DISABLED.lock().unwrap().remove(&pkey);
        MINIMAP_ACTIVE.lock().unwrap().remove(&pkey);
        // Recharge les amulettes actives sauvegardees.
        if let Some(mask) = join.player.get_string("customitems", "amulet_active").await {
            let bytes = mask.as_bytes();
            if bytes.len() == 4 {
                let mut flags = [false; 4];
                for (i, b) in bytes.iter().enumerate() {
                    flags[i] = *b == b'1';
                }
                EQUIPPED_AMULETS.lock().unwrap().insert(pkey, flags);
            }
        }
        send_pack(&join.player).await;
    }
}

// ------------------------------------------------------------- mini-map HUD

/// Mini-map HUD dessinee dans le titre d'une boss bar (barre masquee par le pack).
const MINIMAP_RADIUS: i32 = 4;
const MINIMAP_STEP: i32 = 2;
const MINIMAP_ROWS_COUNT: usize = 11; // bord haut + 9 lignes + bord bas
const MM_OFFSET_NEG1: char = '\u{E100}';
const MM_OFFSET_BACK8: char = '\u{E101}';
const MM_ROW_RESET: char = '\u{E102}';
const MM_SHADE_GLYPHS: [char; 9] = [
    '\u{E030}', '\u{E031}', '\u{E032}', '\u{E033}', '\u{E034}',
    '\u{E035}', '\u{E036}', '\u{E037}', '\u{E038}',
];
const MM_COMPASS_N: char = '\u{E040}';
const MM_COMPASS_E: char = '\u{E041}';
const MM_COMPASS_S: char = '\u{E042}';
const MM_COMPASS_W: char = '\u{E043}';
const MM_GLYPH_UP: char = '\u{E0F0}';
const MM_GLYPH_UP_RIGHT: char = '\u{E0F3}';
const MM_GLYPH_RIGHT: char = '\u{E0F4}';
const MM_GLYPH_DOWN_RIGHT: char = '\u{E0F5}';
const MM_GLYPH_DOWN: char = '\u{E0F6}';
const MM_GLYPH_DOWN_LEFT: char = '\u{E0F7}';
const MM_GLYPH_LEFT: char = '\u{E0F8}';
const MM_GLYPH_UP_LEFT: char = '\u{E0F9}';
const MM_FRAME_TL: char = '\u{E020}';
const MM_FRAME_TOP: char = '\u{E021}';
const MM_FRAME_TR: char = '\u{E022}';
const MM_FRAME_LEFT: char = '\u{E023}';
const MM_FRAME_RIGHT: char = '\u{E024}';
const MM_FRAME_BL: char = '\u{E025}';
const MM_FRAME_BOTTOM: char = '\u{E026}';
const MM_FRAME_BR: char = '\u{E027}';

const MM_CAT_GRASS: u8 = 0;
const MM_CAT_FOREST: u8 = 1;
const MM_CAT_WATER: u8 = 2;
const MM_CAT_LAVA: u8 = 3;
const MM_CAT_SAND: u8 = 4;
const MM_CAT_DIRT: u8 = 5;
const MM_CAT_STONE: u8 = 6;
const MM_CAT_DEEP: u8 = 7;
const MM_CAT_BLACK: u8 = 8;
const MM_CAT_SNOW: u8 = 9;
const MM_CAT_FLOWER: u8 = 10;
const MM_CAT_RUBY: u8 = 11;
const MM_CAT_EMERALD: u8 = 12;
const MM_CAT_UNKNOWN: u8 = 13;

static MINIMAP_DISABLED: LazyLock<Mutex<HashSet<(u64, u64)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
/// Joueurs ayant active le mode 3x3 de la pioche de forge.
static PICKAXE_3X3: LazyLock<Mutex<HashSet<(u64, u64)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
/// Amulettes equipees dans le menu custom : [regen, speed, jump, haste].
static EQUIPPED_AMULETS: LazyLock<Mutex<HashMap<(u64, u64), [bool; 4]>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Joueurs dont le menu amulettes doit s'ouvrir au prochain tick.
static PENDING_AMULET_MENU: LazyLock<Mutex<HashSet<(u64, u64)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
/// Inventaire des menus amulettes ouverts (pour recuperer les items a la fermeture).
static AMULET_GUI_INV: LazyLock<Mutex<HashMap<(u64, u64), Inventory>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Joueurs ayant le menu amulettes (inventaire libre) ouvert.
static AMULET_GUI_OPEN: LazyLock<Mutex<HashSet<(u64, u64)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
/// Garde pour eviter la recursion quand la pioche casse les blocs voisins.
static BREAK_3X3_BUSY: LazyLock<Mutex<HashSet<(u64, u64)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
const FORGE_PICKAXE_MODEL: &str = "custom:forge_pickaxe";
const FORGE_PICKAXE_ACTIVE_MODEL: &str = "custom:forge_pickaxe_3x3";
const FORGE_CHESTPLATE_MODEL: &str = "custom:forge_chestplate";

fn is_forge_pickaxe_model(model: Option<&str>) -> bool {
    model.is_some_and(|m| m == FORGE_PICKAXE_MODEL || m == FORGE_PICKAXE_ACTIVE_MODEL)
}
/// Joueurs dont la boss bar mini-map est deja affichee.
static MINIMAP_ACTIVE: LazyLock<Mutex<HashSet<(u64, u64)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));
/// Etat de bloc -> categorie de tuile pour la mini-map (construit une fois).
static MINIMAP_PALETTE: LazyLock<HashMap<u16, u8>> = LazyLock::new(build_minimap_palette);

fn minimap_block_category(name: &str, map_color: u8, is_solid: bool) -> Option<u8> {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    if matches!(n, "air" | "cave_air" | "void_air") {
        return None;
    }
    let water_like = n == "water"
        || n == "bubble_column"
        || n == "kelp"
        || n == "kelp_plant"
        || n == "seagrass"
        || n == "tall_seagrass";
    let lava_like = n == "lava";
    if !is_solid && !water_like && !lava_like && !n.contains("ice") {
        return None;
    }
    if water_like || n.contains("water") {
        return Some(MM_CAT_WATER);
    }
    if lava_like || matches!(n, "magma_block" | "fire" | "soul_fire") {
        return Some(MM_CAT_LAVA);
    }
    if n.contains("obsidian") || n.contains("blackstone") || n == "coal_block" || n.contains("coal_ore")
    {
        return Some(MM_CAT_BLACK);
    }
    if n.contains("deepslate") || n.contains("basalt") || n.contains("netherrack") {
        return Some(MM_CAT_DEEP);
    }
    if n.contains("ice")
        || n.contains("powder_snow")
        || n.contains("snow")
        || n.contains("calcite")
        || n.contains("quartz")
    {
        return Some(MM_CAT_SNOW);
    }
    if n.contains("sand") || n.contains("gravel") {
        return Some(MM_CAT_SAND);
    }
    if n == "grass_block" || n.contains("moss") || n == "dirt_path" || n.contains("farmland") {
        return Some(MM_CAT_GRASS);
    }
    if n.contains("leaves") || n.contains("vine") || n.contains("grass") || n.contains("fern") {
        return Some(MM_CAT_FOREST);
    }
    if n.contains("flower")
        || n.contains("tulip")
        || n.contains("poppy")
        || n.contains("dandelion")
        || n.contains("orchid")
        || n.contains("allium")
        || n.contains("cornflower")
        || n.contains("lilac")
        || n.contains("rose")
        || n.contains("peony")
    {
        return Some(MM_CAT_FLOWER);
    }
    if n.contains("emerald") {
        return Some(MM_CAT_EMERALD);
    }
    if n.contains("diamond") {
        return Some(MM_CAT_SNOW);
    }
    if n.contains("gold") || n.contains("glowstone") || n.contains("torch") {
        return Some(MM_CAT_SAND);
    }
    if n.contains("dirt")
        || n.contains("podzol")
        || n.contains("mud")
        || n.contains("clay")
        || n.contains("log")
        || n.contains("wood")
        || n.contains("planks")
        || n.contains("stem")
        || n.contains("chest")
        || n.contains("crafting_table")
        || n.contains("barrel")
        || n.contains("bookshelf")
        || n.contains("copper")
    {
        return Some(MM_CAT_DIRT);
    }
    if n.contains("stone")
        || n.contains("cobble")
        || n.contains("andesite")
        || n.contains("tuff")
        || n.contains("iron")
        || n.contains("diorite")
        || n.contains("granite")
    {
        return Some(MM_CAT_STONE);
    }
    // Repli sur la couleur de carte vanilla (base = map_color / 4).
    Some(match map_color / 4 {
        1 | 7 | 19 => MM_CAT_GRASS,
        2 | 18 => MM_CAT_SAND,
        3 | 8 | 14 => MM_CAT_SNOW,
        4 => MM_CAT_LAVA,
        5 | 17 | 23 => MM_CAT_WATER,
        6 | 9 | 11 | 21 | 22 => MM_CAT_STONE,
        10 | 13 | 15 | 24 | 25 | 26 => MM_CAT_DIRT,
        12 => MM_CAT_WATER,
        16 | 20 => MM_CAT_FLOWER,
        _ => MM_CAT_UNKNOWN,
    })
}

fn build_minimap_palette() -> HashMap<u16, u8> {
    let mut palette = HashMap::new();
    for block in get_all_blocks() {
        let Some(cat) = minimap_block_category(&block.name, block.map_color, block.is_solid) else {
            continue;
        };
        for state_id in block.state_ids {
            palette.insert(state_id, cat);
        }
    }
    // Etats des blocs custom (furnace / purpur_pillar detournes).
    palette.insert(6884, MM_CAT_RUBY); // ruby_block
    palette.insert(6890, MM_CAT_EMERALD); // emerald_block
    palette.insert(17520, MM_CAT_RUBY); // ruby_ore
    palette
}

fn minimap_tile_glyph(cat: u8, bx: i32, bz: i32) -> char {
    match cat {
        MM_CAT_GRASS => {
            if bx.wrapping_add(bz.wrapping_mul(3)) & 1 == 0 {
                '\u{E000}'
            } else {
                '\u{E001}'
            }
        }
        MM_CAT_FOREST => {
            if bx.wrapping_mul(5).wrapping_add(bz) & 1 == 0 {
                '\u{E002}'
            } else {
                '\u{E003}'
            }
        }
        MM_CAT_WATER => {
            if bx.wrapping_add(bz.wrapping_mul(7)) & 1 == 0 {
                '\u{E004}'
            } else {
                '\u{E005}'
            }
        }
        MM_CAT_LAVA => '\u{E006}',
        MM_CAT_SAND => '\u{E007}',
        MM_CAT_DIRT => '\u{E008}',
        MM_CAT_STONE => {
            if bx.wrapping_add(bz.wrapping_mul(5)) & 1 == 0 {
                '\u{E009}'
            } else {
                '\u{E00A}'
            }
        }
        MM_CAT_DEEP => '\u{E00B}',
        MM_CAT_BLACK => '\u{E00C}',
        MM_CAT_SNOW => '\u{E00D}',
        MM_CAT_FLOWER => '\u{E00E}',
        MM_CAT_RUBY => '\u{E00F}',
        MM_CAT_EMERALD => '\u{E010}',
        _ => '\u{E011}',
    }
}

fn mm_push_glyph(out: &mut String, glyph: char) {
    out.push(glyph);
    out.push(MM_OFFSET_NEG1);
}

/// Fleche orientee selon le yaw Minecraft (8 directions, 0 = sud, 90 = ouest,
/// 180 = nord, 270 = est).
fn minimap_arrow_glyph(yaw: f32) -> char {
    let yaw = yaw.rem_euclid(360.0);
    let sector = (((yaw + 22.5) / 45.0).floor() as i32) % 8;
    match sector {
        0 => MM_GLYPH_DOWN,       // sud
        1 => MM_GLYPH_DOWN_LEFT,  // sud-ouest
        2 => MM_GLYPH_LEFT,       // ouest
        3 => MM_GLYPH_UP_LEFT,    // nord-ouest
        4 => MM_GLYPH_UP,         // nord
        5 => MM_GLYPH_UP_RIGHT,   // nord-est
        6 => MM_GLYPH_RIGHT,      // est
        _ => MM_GLYPH_DOWN_RIGHT, // sud-est
    }
}

fn minimap_hud_component(rows: &[String]) -> TextComponent {
    let mut extra = String::new();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            extra.push(',');
        }
        let mut text = String::new();
        text.push_str(row);
        if i + 1 < rows.len() {
            text.push(MM_ROW_RESET);
        }
        // #0000C8 = marqueur du shader text.vsh qui ancre le HUD en haut a droite.
        extra.push_str(&format!(
            "{{\"text\":\"{}\",\"font\":\"custom:hud_r{}\",\"color\":\"#0000C8\",\"shadow_color\":0}}",
            text, i
        ));
    }
    let json = format!("{{\"text\":\"\",\"extra\":[{}]}}", extra);
    TextComponent::from_json(&json).unwrap_or_else(|_| TextComponent::text(""))
}

fn build_minimap_rows(player: &Player, arrow: char) -> Vec<String> {
    let pos = player.get_position();
    let px = pos.0.floor() as i32;
    let py = pos.1.floor() as i32;
    let pz = pos.2.floor() as i32;
    let world = player.get_world();
    let palette = &*MINIMAP_PALETTE;
    let side = (MINIMAP_RADIUS * 2 + 1) as usize;
    let mut cats = vec![MM_CAT_UNKNOWN; side * side];
    let mut heights = vec![py - 16; side * side];
    let mut depths = vec![0i32; side * side];

    // Hauteur du bloc le plus haut et profondeur de l'eau pour chaque colonne.
    for iz in 0..side {
        let dz = iz as i32 - MINIMAP_RADIUS;
        for ix in 0..side {
            let dx = ix as i32 - MINIMAP_RADIUS;
            let bx = px + dx * MINIMAP_STEP;
            let bz = pz + dz * MINIMAP_STEP;
            let idx = iz * side + ix;
            let mut top_y = py - 16;
            for y in ((py - 16)..=(py + 16)).rev() {
                let state_id = world.get_block_state_id(BlockPos { x: bx, y, z: bz });
                if let Some(found) = palette.get(&state_id) {
                    cats[idx] = *found;
                    top_y = y;
                    break;
                }
            }
            heights[idx] = top_y;
            if cats[idx] == MM_CAT_WATER {
                let mut depth = 0i32;
                let mut y = top_y - 1;
                while y > top_y - 16 && y > py - 20 {
                    let state_id = world.get_block_state_id(BlockPos { x: bx, y, z: bz });
                    if palette.get(&state_id) == Some(&MM_CAT_WATER) {
                        depth += 1;
                        y -= 1;
                    } else {
                        break;
                    }
                }
                depths[idx] = depth;
            }
        }
    }

    let mut rows = Vec::with_capacity(MINIMAP_ROWS_COUNT);

    // Ligne 0 : bord haut.
    let mut top = String::new();
    mm_push_glyph(&mut top, MM_FRAME_TL);
    for _ in 0..side {
        mm_push_glyph(&mut top, MM_FRAME_TOP);
    }
    mm_push_glyph(&mut top, MM_FRAME_TR);
    rows.push(top);

    // Lignes 1..17 : map carree.
    for iz in 0..side {
        let dz = iz as i32 - MINIMAP_RADIUS;
        let mut row = String::new();
        mm_push_glyph(&mut row, MM_FRAME_LEFT);
        for ix in 0..side {
            let dx = ix as i32 - MINIMAP_RADIUS;
            let idx = iz * side + ix;
            let bx = px + dx * MINIMAP_STEP;
            let bz = pz + dz * MINIMAP_STEP;
            let cat = cats[idx];
            let tile = minimap_tile_glyph(cat, bx, bz);

            if dx == 0 && dz == 0 {
                mm_push_glyph(&mut row, tile);
                row.push(MM_OFFSET_BACK8);
                row.push(arrow);
                row.push(MM_OFFSET_NEG1);
            } else {
                // Relief : hauteur par rapport au joueur + pente eclairee
                // depuis le nord-ouest (meme principe que Xaero).
                let h = heights[idx];
                let rel = h - (py - 1);
                let h_nw = if ix > 0 && iz > 0 { heights[idx - side - 1] } else { h };
                let h_ne = if ix + 1 < side && iz > 0 { heights[idx - side + 1] } else { h };
                let h_sw = if ix > 0 && iz + 1 < side { heights[idx + side - 1] } else { h };
                let level = 4.0 + rel as f32 * 0.18
                    + (h - h_nw) as f32 * 0.65
                    + (h - h_ne) as f32 * 0.15
                    + (h - h_sw) as f32 * 0.15
                    - depths[idx] as f32 * 0.45;
                let shade = level.round().clamp(0.0, 8.0) as usize;
                mm_push_glyph(&mut row, tile);
                row.push(MM_OFFSET_BACK8);
                mm_push_glyph(&mut row, MM_SHADE_GLYPHS[shade]);
                let compass = if dz == -MINIMAP_RADIUS && dx == 0 {
                    Some(MM_COMPASS_N)
                } else if dz == MINIMAP_RADIUS && dx == 0 {
                    Some(MM_COMPASS_S)
                } else if dx == -MINIMAP_RADIUS && dz == 0 {
                    Some(MM_COMPASS_W)
                } else if dx == MINIMAP_RADIUS && dz == 0 {
                    Some(MM_COMPASS_E)
                } else {
                    None
                };
                if let Some(letter) = compass {
                    row.push(MM_OFFSET_BACK8);
                    mm_push_glyph(&mut row, letter);
                }
            }
        }
        mm_push_glyph(&mut row, MM_FRAME_RIGHT);
        rows.push(row);
    }

    // Derniere ligne : bord bas.
    let mut bottom = String::new();
    mm_push_glyph(&mut bottom, MM_FRAME_BL);
    for _ in 0..side {
        mm_push_glyph(&mut bottom, MM_FRAME_BOTTOM);
    }
    mm_push_glyph(&mut bottom, MM_FRAME_BR);
    rows.push(bottom);
    rows
}

fn update_minimap(player: &Player) {
    let pkey = player_key(player);
    let first = !MINIMAP_ACTIVE.lock().unwrap().contains(&pkey);
    let arrow = minimap_arrow_glyph(player.get_yaw());
    let rows = build_minimap_rows(player, arrow);
    let title = minimap_hud_component(&rows);
    let id = player.get_id();
    if first {
        player.send_bossbar_raw(id, 0, Some(title), 1.0, 6, 0, 0);
        MINIMAP_ACTIVE.lock().unwrap().insert(pkey);
        tracing::info!("CustomItems: mini-map activee pour {}", player.get_name());
    } else {
        player.send_bossbar_raw(id, 3, Some(title), 1.0, 6, 0, 0);
    }
}

fn clear_minimap(player: &Player) {
    let pkey = player_key(player);
    let was_active = MINIMAP_ACTIVE.lock().unwrap().remove(&pkey);
    if was_active {
        let id = player.get_id();
        player.send_bossbar_raw(id, 1, None, 1.0, 6, 0, 0);
    }
}

/// `/custom minimap` : active ou desactive la mini-map HUD du joueur.
struct MinimapCmd;

impl CommandHandler for MinimapCmd {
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
        if player.as_java().is_none() {
            player.send_system_message(
                TextComponent::from_legacy_string(
                    "§cLa mini-map est disponible uniquement en Java Edition.",
                ),
                false,
            );
            return Ok(0);
        }
        let pkey = player_key(&player);
        let enabled = {
            let mut disabled = MINIMAP_DISABLED.lock().unwrap();
            if disabled.remove(&pkey) {
                true
            } else {
                disabled.insert(pkey);
                false
            }
        };
        if enabled {
            update_minimap(&player);
            player.send_system_message(
                TextComponent::from_legacy_string("§aMini-map activee."),
                false,
            );
        } else {
            clear_minimap(&player);
            player.send_system_message(
                TextComponent::from_legacy_string("§7Mini-map desactivee."),
                false,
            );
        }
        Ok(1)
    }
}

fn minimap_enabled_for(player: &Player) -> bool {
    !MINIMAP_DISABLED.lock().unwrap().contains(&player_key(player))
}

fn toggle_minimap_for(player: &Player) -> bool {
    let pkey = player_key(player);
    let enabled = {
        let mut disabled = MINIMAP_DISABLED.lock().unwrap();
        if disabled.remove(&pkey) {
            true
        } else {
            disabled.insert(pkey);
            false
        }
    };
    if enabled {
        update_minimap(player);
    } else {
        clear_minimap(player);
    }
    enabled
}

fn pickaxe_3x3_enabled_for(player: &Player) -> bool {
    PICKAXE_3X3.lock().unwrap().contains(&player_key(player))
}

async fn toggle_pickaxe_3x3_for(player: &Player) -> bool {
    let key = player_key(player);
    let enabled = {
        let mut active = PICKAXE_3X3.lock().unwrap();
        if active.remove(&key) {
            false
        } else {
            active.insert(key);
            true
        }
    };
    refresh_forge_pickaxe_model(player).await;
    enabled
}

/// Met a jour le modele de la pioche de forge selon le mode 3x3.
async fn refresh_forge_pickaxe_model(player: &Player) {
    let Some(stack) = player.get_inventory().get_main_hand() else {
        return;
    };
    let Some(model) = stack.get_item_model().await.map(|m| m.to_string()) else {
        return;
    };
    if !is_forge_pickaxe_model(Some(model.as_str())) {
        return;
    }
    let active = PICKAXE_3X3.lock().unwrap().contains(&player_key(player));
    let wanted = if active {
        FORGE_PICKAXE_ACTIVE_MODEL
    } else {
        FORGE_PICKAXE_MODEL
    };
    if model != wanted {
        stack.set_item_model(Some(wanted.to_string())).await;
        player.get_inventory().set_main_hand(Some(stack)).await;
    }
}

/// Effet associe a une amulette (index 0..3).
fn amulet_index_for_model(model: &str) -> Option<usize> {
    match model {
        "custom:amulet_regen" => Some(0),
        "custom:amulet_speed" => Some(1),
        "custom:amulet_jump_boost" => Some(2),
        "custom:amulet_haste" => Some(3),
        _ => None,
    }
}

async fn refresh_passive_effect(player: &Player, effect: StatusEffectType) {
    if let Some(current) = player.get_effect(effect) {
        if current.amplifier > 0 || current.duration > 45 {
            return;
        }
    }
    player
        .add_effect(StatusEffectInstance {
            effect_type: effect,
            duration: 60,
            amplifier: 0,
            ambient: false,
            show_particles: false,
            show_icon: true,
        })
        .await;
}

/// Applique les effets des amulettes presentes dans l'inventaire.
async fn apply_amulet_effects(player: &Player) {
    let equipped = equipped_amulets(player);
    let effects = [
        StatusEffectType::Regeneration,
        StatusEffectType::Speed,
        StatusEffectType::JumpBoost,
        StatusEffectType::Haste,
    ];
    for (idx, effect) in effects.into_iter().enumerate() {
        if equipped[idx] {
            refresh_passive_effect(player, effect).await;
        }
    }
}

/// Applique Resistance tant que le plastron de forge est porte.
async fn apply_forge_chestplate(player: &Player) {
    let inventory = player.get_inventory();
    let worn = match inventory.get_chestplate() {
        Some(stack) => stack
            .get_item_model()
            .await
            .map(|m| m.to_string())
            .as_deref()
            == Some(FORGE_CHESTPLATE_MODEL),
        None => false,
    };
    if !worn {
        return;
    }
    if let Some(current) = player.get_effect(StatusEffectType::Resistance) {
        if current.amplifier > 0 || current.duration > 45 {
            return;
        }
    }
    player
        .add_effect(StatusEffectInstance {
            effect_type: StatusEffectType::Resistance,
            duration: 60,
            amplifier: 0,
            ambient: false,
            show_particles: false,
            show_icon: true,
        })
        .await;
}

/// Met a jour la mini-map de tous les joueurs toutes les 10 ticks (0,5 s).
struct OnServerTick;

impl EventHandler<ServerTickStartEvent> for OnServerTick {
    async fn handle(&self, server: Server, event: EventRef<'_, ServerTickStartEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        // Ouverture differee des menus (un clic annule l'ecran courant).
        let pending = {
            let mut set = PENDING_AMULET_MENU.lock().unwrap();
            if set.is_empty() {
                None
            } else {
                Some(std::mem::take(&mut *set))
            }
        };
        if let Some(pending) = pending {
            for player in server.get_all_players() {
                if pending.contains(&player_key(&player)) {
                    open_amulet_menu(&player).await;
                }
            }
        }
        if ev.tick % 10 != 0 {
            return;
        }
        let disabled = MINIMAP_DISABLED.lock().unwrap().clone();
        for player in server.get_all_players() {
            refresh_forge_pickaxe_model(&player).await;
            apply_forge_chestplate(&player).await;
            apply_amulet_effects(&player).await;
            if disabled.contains(&player_key(&player)) || player.as_java().is_none() {
                continue;
            }
            update_minimap(&player);
        }
    }
}

fn write_varint(bytes: &mut Vec<u8>, mut value: u32) {
    loop {
        let mut b = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            b |= 0x80;
        }
        bytes.push(b);
        if value == 0 {
            break;
        }
    }
}

/// Composant minecraft:equippable (slot plastron + asset d'armure custom).
fn equippable_chestplate_bytes(asset_id: &str) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(3); // EquipmentSlot::CHEST
    b.push(1); // equip_sound present
    b.push(0); // IdOr::Value (nom de son inline)
    let sound = b"minecraft:item.armor.equip_diamond";
    write_varint(&mut b, sound.len() as u32);
    b.extend_from_slice(sound);
    b.push(0); // pas de range custom
    b.push(1); // asset_id present
    write_varint(&mut b, asset_id.len() as u32);
    b.extend_from_slice(asset_id.as_bytes());
    b.push(0); // camera_overlay absent
    b.push(0); // allowed_entities absent
    b.push(1); // dispensable
    b.push(1); // swappable
    b.push(1); // damage_on_hurt
    b.push(0); // equip_on_interact
    b.push(0); // can_be_sheared
    b.push(0); // shearing_sound absent
    b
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
    if id == "forge_chestplate" {
        stack
            .set_component(
                pumpkin_plugin_api::host::data_components::DataComponent::Equippable,
                equippable_chestplate_bytes("custom:forge_chestplate"),
            )
            .await;
    }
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

/// Direction du regard du joueur (yaw Minecraft) -> facing de bloc.
fn facing_from_yaw(yaw: f32) -> &'static str {
    let idx = ((yaw.rem_euclid(360.0) / 90.0).floor() as i32).rem_euclid(4);
    ["north", "east", "south", "west"][idx as usize]
}

/// Etat a poser pour un bloc custom (la forge s'oriente selon le joueur).
fn block_place_state_id(block: &ResolvedBlock, yaw: f32) -> u16 {
    if block.id == "forge" {
        let facing = facing_from_yaw(yaw);
        if let Some(b) = current_blocks().into_iter().find(|b| {
            b.id == "forge" && b.state.get("facing").map(String::as_str) == Some(facing)
        }) {
            return b.state_id;
        }
    }
    block.state_id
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

static MENUS: LazyLock<Mutex<HashMap<(u64, u64), HashMap<u32, String>>>> =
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
    let mut slots: HashMap<u32, String> = HashMap::new();
    for (slot, id) in ids.iter().enumerate().take(54) {
        if let Some(stack) = build_by_id(id).await {
            gui.set_item(slot as u32, stack).await;
            slots.insert(slot as u32, id.clone());
        }
    }
    MENUS.lock().unwrap().insert(player_key(player), slots);
    player.open_gui(gui).await;
    tracing::info!("Menu custom ouvert pour {}", player.get_name());
}

/// Menu de la forge : choisir la pioche ou le plastron a forger.
async fn open_forge_menu(player: &Player) {
    let gui = Gui::new(Screen::Generic9x3, TextComponent::from_legacy_string("§6Forge"));
    gui.set_allow_grab_items(false).await;
    gui.set_allow_put_items(false).await;
    let mut slots: HashMap<u32, String> = HashMap::new();
    if let Some(stack) = build_by_id("forge_pickaxe").await {
        gui.set_item(11, stack).await;
        slots.insert(11, "forge_pickaxe".to_string());
    }
    if let Some(stack) = build_by_id("forge_chestplate").await {
        gui.set_item(15, stack).await;
        slots.insert(15, "forge_chestplate".to_string());
    }
    // Les amulettes se forgent directement ici (clic = recevoir l'amulette).
    for (slot, id) in [
        (19u32, "amulet_regen"),
        (20, "amulet_speed"),
        (21, "amulet_jump_boost"),
        (22, "amulet_haste"),
    ] {
        if let Some(stack) = build_by_id(id).await {
            gui.set_item(slot, stack).await;
            slots.insert(slot, id.to_string());
        }
    }
    MENUS.lock().unwrap().insert(player_key(player), slots);
    player.open_gui(gui).await;
    tracing::info!("Menu forge ouvert pour {}", player.get_name());
}

/// Etat des amulettes actives pour un joueur.
fn equipped_amulets(player: &Player) -> [bool; 4] {
    EQUIPPED_AMULETS
        .lock()
        .unwrap()
        .get(&player_key(player))
        .copied()
        .unwrap_or([false; 4])
}

/// Menu custom des amulettes : inventaire vide ou le joueur depose ses amulettes forgees.
async fn open_amulet_menu(player: &Player) {
    let gui = Gui::new(
        Screen::ShulkerBox,
        TextComponent::from_legacy_string("§dAmulettes - Depose tes amulettes forgees"),
    );
    gui.set_allow_grab_items(true).await;
    gui.set_allow_put_items(true).await;
    // Restaure les amulettes laissees dans le menu.
    let saved = player
        .get_string("customitems", "amulet_menu")
        .await
        .unwrap_or_default();
    for entry in saved.split(';') {
        let parts: Vec<&str> = entry.split(',').collect();
        if parts.len() != 3 {
            continue;
        }
        let Ok(slot) = parts[0].parse::<u32>() else {
            continue;
        };
        let Ok(count) = parts[2].parse::<u8>() else {
            continue;
        };
        if slot >= 27 || !parts[1].starts_with("amulet_") {
            continue;
        }
        if amulet_index_for_model(&format!("custom:{}", parts[1])).is_none() {
            continue;
        }
        if let Some(stack) = build_by_id(parts[1]).await {
            stack.set_count(count.max(1)).await;
            gui.set_item(slot, stack).await;
        }
    }
    let inventory = gui.get_inventory().await;
    let key = player_key(player);
    AMULET_GUI_INV.lock().unwrap().insert(key, inventory);
    AMULET_GUI_OPEN.lock().unwrap().insert(key);
    MENUS.lock().unwrap().insert(key, HashMap::new());
    player.open_gui(gui).await;
    tracing::info!("Menu amulettes ouvert pour {}", player.get_name());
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
        // Menu amulettes : inventaire libre, on laisse le joueur deplacer ses items.
        if AMULET_GUI_OPEN.lock().unwrap().contains(&key) {
            return;
        }
        let entry = {
            let menus = MENUS.lock().unwrap();
            let Some(slots) = menus.get(&key) else {
                return;
            };
            if ev.slot < 0 {
                None
            } else {
                slots.get(&(ev.slot as u32)).cloned()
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
        let key = player_key(&ev.player);
        let was_amulet_menu = AMULET_GUI_OPEN.lock().unwrap().remove(&key);
        MENUS.lock().unwrap().remove(&key);
        if !was_amulet_menu {
            return;
        }
        let inv = AMULET_GUI_INV.lock().unwrap().remove(&key);
        let Some(inv) = inv else {
            return;
        };
        // Les amulettes restent stockees dans le menu et deviennent actives.
        let mut flags = [false; 4];
        let mut saved_entries: Vec<String> = Vec::new();
        let mut to_return: Vec<ItemStack> = Vec::new();
        for (slot, item) in inv.get_all_items().into_iter().enumerate() {
            let Some(stack) = item else {
                continue;
            };
            let model = stack.get_item_model().await.map(|m| m.to_string());
            let count = stack.get_count().await;
            if let Some(model) = model
                && let Some(idx) = amulet_index_for_model(&model)
                && let Some(id) = model.strip_prefix("custom:")
                && id.starts_with("amulet_")
            {
                flags[idx] = true;
                saved_entries.push(format!("{slot},{id},{count}"));
            } else {
                // Seules les amulettes restent dans le menu ; le reste est rendu.
                to_return.push(stack);
            }
        }
        EQUIPPED_AMULETS.lock().unwrap().insert(key, flags);
        let saved = saved_entries.join(";");
        ev.player
            .set_string("customitems", "amulet_menu", &saved)
            .await;
        let mask: String = flags
            .iter()
            .map(|b| if *b { '1' } else { '0' })
            .collect();
        ev.player
            .set_string("customitems", "amulet_active", &mask)
            .await;
        inv.clear().await;
        for stack in to_return {
            ev.player.get_inventory().give_item(stack, true).await;
        }
        let names = ["Regeneration", "Vitesse", "Saut", "Celerite"];
        let actives: Vec<&str> = names
            .iter()
            .enumerate()
            .filter(|(i, _)| flags[*i])
            .map(|(_, n)| *n)
            .collect();
        if actives.is_empty() {
            ev.player.send_system_message(
                TextComponent::from_legacy_string("§7Aucune amulette active."),
                true,
            );
        } else {
            ev.player.send_system_message(
                TextComponent::from_legacy_string(&format!(
                    "§aAmulettes actives : {}",
                    actives.join(", ")
                )),
                true,
            );
        }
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
        // Place l'etat custom (orientation selon le joueur) et corrige le client
        let state_id = block_place_state_id(&block, player.get_yaw());
        let flags = BlockFlags::NOTIFY_NEIGHBORS | BlockFlags::NOTIFY_LISTENERS;
        player
            .get_world()
            .set_block_state(pos, state_id, flags)
            .await;
        player.send_block_change(pos, state_id);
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
        // Pioche de forge : mode 3x3 (plan horizontal autour du bloc casse).
        if let Some(player) = ev.player.as_ref() {
            let key = player_key(player);
            let busy = BREAK_3X3_BUSY.lock().unwrap().contains(&key);
            if !busy {
                let active = PICKAXE_3X3.lock().unwrap().contains(&key);
                let holding = match player.get_inventory().get_main_hand() {
                    Some(stack) => {
                        let model = stack.get_item_model().await.map(|m| m.to_string());
                        is_forge_pickaxe_model(model.as_deref())
                    }
                    None => false,
                };
                if active && holding {
                    BREAK_3X3_BUSY.lock().unwrap().insert(key);
                    let center = ev.block_pos;
                    let pitch = player.get_pitch();
                    let yaw = player.get_yaw().to_radians();
                    // Plan 3x3 : sol/plafond si on regarde haut/bas, sinon mur face au joueur.
                    let mut offsets: Vec<(i32, i32, i32)> = Vec::new();
                    if pitch.abs() >= 45.0 {
                        for dx in -1..=1 {
                            for dz in -1..=1 {
                                if dx != 0 || dz != 0 {
                                    offsets.push((dx, 0, dz));
                                }
                            }
                        }
                    } else if yaw.cos().abs() >= yaw.sin().abs() {
                        for dx in -1..=1 {
                            for dy in -1..=1 {
                                if dx != 0 || dy != 0 {
                                    offsets.push((dx, dy, 0));
                                }
                            }
                        }
                    } else {
                        for dz in -1..=1 {
                            for dy in -1..=1 {
                                if dz != 0 || dy != 0 {
                                    offsets.push((0, dy, dz));
                                }
                            }
                        }
                    }
                    for (dx, dy, dz) in offsets {
                        let np = BlockPos {
                            x: center.x + dx,
                            y: center.y + dy,
                            z: center.z + dz,
                        };
                        let state = ev.target_world.get_block_state(np);
                        let name = state
                            .block_name
                            .rsplit(':')
                            .next()
                            .unwrap_or(&state.block_name);
                        if matches!(name, "air" | "cave_air" | "void_air" | "bedrock" | "barrier" | "command_block" | "chain_command_block" | "repeating_command_block") {
                            continue;
                        }
                        let _ = player.break_block(np).await;
                    }
                    BREAK_3X3_BUSY.lock().unwrap().remove(&key);
                }
            }
        }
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
        let clicked_custom = custom_block_at(&world, clicked);
        // Bloc de forge : clic droit = menu de forge.
        if clicked_custom.as_ref().is_some_and(|b| b.id == "forge") {
            let _ = event.update(|e| e.cancelled = true);
            open_forge_menu(&player).await;
            return;
        }
        // Pioche de forge : clic droit sur un bloc = bascule du mode 3x3.
        let main_model = match player.get_inventory().get_main_hand() {
            Some(stack) => stack.get_item_model().await.map(|m| m.to_string()),
            None => None,
        };
        if is_forge_pickaxe_model(main_model.as_deref()) {
            let _ = event.update(|e| e.cancelled = true);
            let key = player_key(&player);
            let enabled = {
                let mut active = PICKAXE_3X3.lock().unwrap();
                if active.remove(&key) {
                    false
                } else {
                    active.insert(key);
                    true
                }
            };
            if let Some(stack) = player.get_inventory().get_main_hand() {
                let wanted = if enabled {
                    FORGE_PICKAXE_ACTIVE_MODEL
                } else {
                    FORGE_PICKAXE_MODEL
                };
                stack.set_item_model(Some(wanted.to_string())).await;
                player.get_inventory().set_main_hand(Some(stack)).await;
            }
            if enabled {
                player.send_system_message(
                    TextComponent::from_legacy_string("§6Pioche de forge : §amode 3x3 ACTIVÉ"),
                    true,
                );
            } else {
                player.send_system_message(
                    TextComponent::from_legacy_string("§6Pioche de forge : §7mode 3x3 désactivé"),
                    true,
                );
            }
            return;
        }
        if clicked_custom.is_none() {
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
                Some(custom) => block_place_state_id(&custom, player.get_yaw()),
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

/// Enregistre le biome custom aupres du serveur (ID + couleurs envoyes aux clients).
/// Doit etre fait avant la connexion du premier joueur.
/// L'ID reseau brut est garde pour le worker de generation du monde volcano.
static VOLCANO_BIOME_ID: LazyLock<RwLock<Option<u8>>> = LazyLock::new(|| RwLock::new(None));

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
        Ok(raw_id) => {
            if let Ok(mut guard) = VOLCANO_BIOME_ID.write() {
                *guard = Some(raw_id);
            }
            tracing::info!(
                "CustomItems: biome custom '{}' enregistre (id reseau {})",
                biome_id,
                raw_id
            );
        }
        Err(err) => tracing::warn!(
            "CustomItems: impossible d'enregistrer le biome '{}': {}",
            biome_id,
            err
        ),
    }
}

/// Worker de generation (wasm32-unknown-unknown) compile avec pumpkin-worldgen-api.
/// Il pose directement l'ID reseau brut du biome custom dans les chunks.
static VOLCANO_WORKER_WASM: &[u8] = include_bytes!("../volcano_worldgen.wasm");

async fn ensure_volcano_world(server: &Server) -> Option<World> {
    let cfg = current_config();
    if let Some(world) = server.get_world_by_name(&cfg.volcano.world) {
        return Some(world);
    }
    let Some(biome_id) = *VOLCANO_BIOME_ID.read().unwrap() else {
        tracing::warn!(
            "CustomItems: biome custom indisponible, monde '{}' non cree",
            cfg.volcano.world
        );
        return None;
    };
    let ore = current_blocks()
        .into_iter()
        .find(|b| b.id == "ruby_ore")
        .map(|b| b.state_id)
        .unwrap_or(0);
    let mut config = vec![biome_id];
    config.extend_from_slice(&ore.to_le_bytes());
    let phases = GeneratorPhases {
        biomes: PhaseMode::Custom,
        noise: PhaseMode::Custom,
        surface: PhaseMode::Skip,
        carvers: PhaseMode::Skip,
        features: PhaseMode::Custom,
        vanilla_structures: false,
    };
    match server
        .create_world_with_worker(
            cfg.volcano.world.clone(),
            Dimension::Overworld,
            Some(cfg.volcano.seed),
            VOLCANO_WORKER_WASM.to_vec(),
            config,
            phases,
        )
        .await
    {
        Ok(world) => {
            tracing::info!(
                "CustomItems: monde '{}' pret (seed {}, biome brut {}, generateur worker)",
                cfg.volcano.world,
                cfg.volcano.seed,
                biome_id
            );
            Some(world)
        }
        Err(err) => {
            tracing::warn!(
                "CustomItems: impossible de creer le monde '{}': {}",
                cfg.volcano.world,
                err
            );
            None
        }
    }
}

/// Applique le biome volcan a l'overworld principal : biomes vanilla partout,
/// avec des taches naturelles de biome volcan generees par bruit, terrain vanilla conserve.
async fn ensure_overworld_volcano(server: &Server) {
    let cfg = current_config();
    let Some(biome_id) = *VOLCANO_BIOME_ID.read().unwrap() else {
        tracing::warn!("CustomItems: biome custom indisponible, overworld non modifie");
        return;
    };
    let Some(world) = server
        .get_all_worlds()
        .into_iter()
        .find(|w| w.get_name() != cfg.volcano.world && w.get_dimension() == "minecraft:overworld")
    else {
        tracing::warn!("CustomItems: overworld principal introuvable");
        return;
    };
    let ore = current_blocks()
        .into_iter()
        .find(|b| b.id == "ruby_ore")
        .map(|b| b.state_id)
        .unwrap_or(0);
    let mut config = vec![biome_id];
    config.extend_from_slice(&ore.to_le_bytes());
    config.push(1); // mode overlay overworld
    let phases = GeneratorPhases {
        biomes: PhaseMode::Custom,
        noise: PhaseMode::Custom,
        surface: PhaseMode::Custom,
        carvers: PhaseMode::Vanilla,
        features: PhaseMode::Custom,
        vanilla_structures: true,
    };
    match world
        .set_worldgen_worker(VOLCANO_WORKER_WASM.to_vec(), config, phases)
        .await
    {
        Ok(()) => tracing::info!(
            "CustomItems: biomes et volcans actifs dans l'overworld '{}' (pierre, obsidienne, lave)",
            world.get_name()
        ),
        Err(err) => tracing::warn!(
            "CustomItems: impossible d'activer le biome volcan dans l'overworld: {}",
            err
        ),
    }
}

/// `/custom amulets` : ouvre le menu custom des amulettes.
struct AmuletMenuCmd;

impl CommandHandler for AmuletMenuCmd {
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
        open_amulet_menu(&player).await;
        Ok(1)
    }
}

/// `/custom menu` : exemple de menu custom avec un Dialog vanilla (26.4+).
struct MenuDialogCmd;

impl CommandHandler for MenuDialogCmd {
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
        if player.as_java().is_none() {
            player.send_system_message(
                TextComponent::from_legacy_string(
                    "§cLes Dialogs sont disponibles uniquement en Java Edition.",
                ),
                false,
            );
            return Ok(0);
        }
        // Pumpkin 0.3.1 ne sait pas serialiser un Dialog de plugin en NBT.
        // On passe donc par la commande vanilla /dialog show en SNBT.
        let snbt = r#"{type:"minecraft:multi_action",title:{text:"Menu CustomItems",color:"gold",bold:true},body:[{type:"minecraft:plain_message",contents:{text:"Bienvenue sur le serveur.\nChoisis une action ci-dessous :",color:"gray"}},{type:"minecraft:plain_message",contents:{text:"Ceci est un exemple de Dialog vanilla, sans mod client.",color:"gray"}}],actions:[{label:{text:"Recevoir un rubis",color:"green"},tooltip:{text:"Clique pour recevoir un rubis custom",color:"gray"},width:140,action:{type:"minecraft:custom",id:"customitems:give_ruby"}},{label:{text:"Recevoir un saphir",color:"aqua"},tooltip:{text:"Clique pour recevoir un saphir custom",color:"gray"},width:140,action:{type:"minecraft:custom",id:"customitems:give_sapphire"}},{label:{text:"Ouvrir le site Pumpkin",color:"yellow"},tooltip:{text:"Exemple de bouton lien",color:"gray"},width:140,action:{type:"minecraft:open_url",url:"https://pumpkinmc.org"}}],can_close_with_escape:true,after_action:"close",columns:2,external_title:"Menu CustomItems"}"#;
        let command = format!(
            "/dialog show {} {}",
            player.get_name(),
            snbt
        );
        server
            .execute_command(command, pumpkin_plugin_api::host::server::CommandSender::Console)
            .await;
        tracing::info!("Menu Dialog envoye pour {}", player.get_name());
        Ok(1)
    }
}

/// Clic molette (pick block) sur un bloc custom : donne l'item custom, pas le bloc de base.
struct OnPacketReceived;

impl EventHandler<PacketReceivedEvent> for OnPacketReceived {
    async fn handle(&self, _server: Server, event: EventRef<'_, PacketReceivedEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        let pos = match &ev.packet {
            pumpkin_plugin_api::host::event::ServerboundPacket::Java(
                pumpkin_plugin_api::host::java_packets::ServerboundPacket::SPickItemFromBlock(data),
            ) => {
                let (x, y, z) = data.pos;
                BlockPos { x, y, z }
            }
            _ => return,
        };
        let player = ev.player;
        let world = player.get_world();
        let Some(block) = custom_block_at(&world, pos) else {
            return;
        };
        let block_id = block.id.clone();
        let _ = event.update(|e| e.cancelled = true);
        if let Some(stack) = build_by_id(&block_id).await {
            let _ = player.get_inventory().give_item(stack, true).await;
        }
        tracing::info!("Pick block custom {} pour {}", block_id, player.get_name());
    }
}

/// Construit un bouton de Dialog au format SNBT.
fn menu_button(label: &str, color: &str, bold: bool, id: &str, tooltip: Option<&str>) -> String {
    let bold_part = if bold { ",bold:true" } else { "" };
    let tooltip_part = match tooltip {
        Some(t) => format!(",tooltip:{{text:\"{t}\",color:\"gray\"}}"),
        None => String::new(),
    };
    format!(
        "{{label:{{text:\"{label}\",color:\"{color}\"{bold_part}}}{tooltip_part},action:{{type:\"minecraft:custom\",id:\"{id}\"}}}}"
    )
}

/// Envoie le Dialog Ore UI `/menu` a l'onglet demande (0 accueil, 1 parametres, 2 amulettes).
async fn show_menu_dialog(player: &Player, server: &Server, tab: u8) {
    if player.as_java().is_none() {
        player.send_system_message(
            TextComponent::from_legacy_string(
                "§cLe menu Ore UI est disponible uniquement en Java Edition.",
            ),
            false,
        );
        return;
    }
    let tab_buttons = format!(
        "{},{},{}",
        menu_button("Accueil", if tab == 0 { "gold" } else { "gray" }, tab == 0, "customitems:menu_tab_home", None),
        menu_button("Parametres", if tab == 1 { "gold" } else { "gray" }, tab == 1, "customitems:menu_tab_settings", None),
        menu_button("Amulettes", if tab == 2 { "gold" } else { "gray" }, tab == 2, "customitems:menu_tab_amulets", None),
    );
    let (title, body, actions) = match tab {
        1 => {
            let minimap = if minimap_enabled_for(player) { "Activee" } else { "Desactivee" };
            let pickaxe = if pickaxe_3x3_enabled_for(player) { "Active" } else { "Desactive" };
            let body = format!(
                "{{type:\"minecraft:plain_message\",contents:{{text:\"Active ou desactive les options de jeu.\",color:\"gray\"}}}}"
            );
            let actions = format!(
                "{},{},{}",
                menu_button(&format!("Mini-map : {minimap}"), if minimap == "Activee" { "green" } else { "red" }, true, "customitems:menu_toggle_minimap", Some("Clique pour activer ou desactiver la mini-map")),
                menu_button(&format!("Pioche 3x3 : {pickaxe}"), if pickaxe == "Active" { "green" } else { "red" }, true, "customitems:menu_toggle_pickaxe", Some("Clique pour activer ou desactiver le mode 3x3 de la pioche de forge")),
                menu_button("Recevoir le resource pack", "aqua", false, "customitems:menu_pack", None),
            );
            ("Menu CustomItems - Parametres", body, actions)
        }
        2 => {
            let flags = equipped_amulets(player);
            let names = ["Regeneration", "Vitesse", "Saut", "Celerite"];
            let actives: Vec<&str> = names
                .iter()
                .enumerate()
                .filter(|(i, _)| flags[*i])
                .map(|(_, n)| *n)
                .collect();
            let active_text = if actives.is_empty() {
                "Aucune amulette active.".to_string()
            } else {
                format!("Amulettes actives : {}.", actives.join(", "))
            };
            let body = format!(
                "{{type:\"minecraft:plain_message\",contents:{{text:\"Depose tes amulettes forgees dans le menu pour activer leurs effets.\\n{active_text}\",color:\"light_purple\"}}}}"
            );
            let actions = format!(
                "{}",
                menu_button("Ouvrir le menu des amulettes", "light_purple", true, "customitems:menu_open_amulets", Some("Forge et depose tes amulettes"))
            );
            ("Menu CustomItems - Amulettes", body, actions)
        }
        _ => {
            let body = String::from(
                "{type:\"minecraft:plain_message\",contents:{text:\"Bienvenue sur le serveur.\\nChoisis un onglet ou une action ci-dessous.\",color:\"gray\"}}",
            );
            let actions = format!(
                "{},{},{}",
                menu_button("Ouvrir le menu Amulettes", "light_purple", true, "customitems:menu_open_amulets", Some("Ouvre le menu des amulettes")),
                menu_button("Monde volcan", "red", true, "customitems:menu_volcano", Some("Teleporte dans le biome volcanique")),
                menu_button("Recevoir le resource pack", "aqua", false, "customitems:menu_pack", None),
            );
            ("Menu CustomItems - Accueil", body, actions)
        }
    };
    let snbt = format!(
        "{{type:\"minecraft:multi_action\",title:{{text:\"{title}\",color:\"gold\",bold:true}},body:[{body}],actions:[{tab_buttons},{actions}],can_close_with_escape:true,after_action:\"none\",columns:3,external_title:\"Menu CustomItems\"}}"
    );
    let command = format!("/dialog show {} {}", player.get_name(), snbt);
    server
        .execute_command(command, pumpkin_plugin_api::host::server::CommandSender::Console)
        .await;
}

/// `/menu` : ouvre le menu Ore UI avec onglets.
struct MenuHubCmd;

impl CommandHandler for MenuHubCmd {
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
        show_menu_dialog(&player, &server, 0).await;
        Ok(1)
    }
}

/// Clic sur un bouton custom du Dialog.
struct OnDialogClick;

impl EventHandler<DialogClickActionEvent> for OnDialogClick {
    async fn handle(&self, server: Server, event: EventRef<'_, DialogClickActionEvent>) {
        let Ok(ev) = event.get() else {
            return;
        };
        match ev.id.as_str() {
            "customitems:menu_tab_home" => {
                show_menu_dialog(&ev.player, &server, 0).await;
                return;
            }
            "customitems:menu_tab_settings" => {
                show_menu_dialog(&ev.player, &server, 1).await;
                return;
            }
            "customitems:menu_tab_amulets" => {
                show_menu_dialog(&ev.player, &server, 2).await;
                return;
            }
            "customitems:menu_toggle_minimap" => {
                let enabled = toggle_minimap_for(&ev.player);
                ev.player.send_system_message(
                    TextComponent::from_legacy_string(if enabled {
                        "§aMini-map activee."
                    } else {
                        "§7Mini-map desactivee."
                    }),
                    true,
                );
                show_menu_dialog(&ev.player, &server, 1).await;
                return;
            }
            "customitems:menu_toggle_pickaxe" => {
                let enabled = toggle_pickaxe_3x3_for(&ev.player).await;
                ev.player.send_system_message(
                    TextComponent::from_legacy_string(if enabled {
                        "§6Pioche de forge : §amode 3x3 active"
                    } else {
                        "§6Pioche de forge : §7mode 3x3 desactive"
                    }),
                    true,
                );
                show_menu_dialog(&ev.player, &server, 1).await;
                return;
            }
            "customitems:menu_open_amulets" => {
                open_amulet_menu(&ev.player).await;
                return;
            }
            "customitems:menu_pack" => {
                send_pack(&ev.player).await;
                show_menu_dialog(&ev.player, &server, 0).await;
                return;
            }
            "customitems:menu_volcano" => {
                if let Some(world) = ensure_volcano_world(&server).await {
                    let seed = current_config().volcano.seed;
                    let pos = volcano_spawn(seed);
                    ev.player.teleport(pos, None, None, world).await;
                    ev.player.send_system_message(
                        TextComponent::from_legacy_string(
                            "§aBienvenue dans le biome volcanique !",
                        ),
                        false,
                    );
                }
                return;
            }
            _ => {}
        }
        let item = match ev.id.as_str() {
            "customitems:give_ruby" => "ruby",
            "customitems:give_sapphire" => "sapphire_gem",
            _ => return,
        };
        if let Some(stack) = build_by_id(item).await {
            ev.player
                .get_inventory()
                .give_item(stack, true)
                .await;
            ev.player.send_system_message(
                TextComponent::from_legacy_string("§aItem reçu depuis le menu Dialog !"),
                false,
            );
        }
    }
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
        let Some(world) = ensure_volcano_world(&server).await else {
            player.send_system_message(
                TextComponent::from_legacy_string("§cMonde volcanique indisponible."),
                false,
            );
            return Ok(0);
        };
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
            version: "1.0.12".into(),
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
        let menu = CommandNode::literal("menu").execute(MenuDialogCmd);
        let minimap = CommandNode::literal("minimap").execute(MinimapCmd);
        let amulets = CommandNode::literal("amulets").execute(AmuletMenuCmd);
        let custom = Command::new(&["custom".to_string()], "Gere les items et blocs custom")
            .execute(OpenMenu)
            .then(give)
            .then(giveplayer)
            .then(list)
            .then(pack)
            .then(volcano)
            .then(menu)
            .then(amulets)
            .then(minimap);
        context
            .register_command(custom, "customitems:command".to_string())
            .await;

        let player_permission = Permission {
            node: "customitems:player".into(),
            description: "Utiliser les commandes joueur CustomItems".into(),
            default: PermissionDefault::Allow,
            children: Vec::new(),
        };
        let _ = context.register_permission(&player_permission);

        let root_menu = Command::new(&["menu".to_string()], "Ouvre le menu Ore UI avec onglets")
            .execute(MenuHubCmd);
        let root_amulets =
            Command::new(&["amulets".to_string()], "Ouvre le menu des amulettes")
                .execute(AmuletMenuCmd);
        let root_minimap =
            Command::new(&["minimap".to_string()], "Affiche ou masque la mini-map")
                .execute(MinimapCmd);
        let root_pack = Command::new(&["pack".to_string()], "Recoit le resource pack custom")
            .execute(PackCmd);
        let root_volcano =
            Command::new(&["volcano".to_string()], "Teleporte dans le monde volcanique")
                .execute(VolcanoCmd);
        for command in [root_menu, root_amulets, root_minimap, root_pack, root_volcano] {
            context
                .register_command(command, "customitems:player".to_string())
                .await;
        }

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
        context.register_event_handler::<DialogClickActionEvent, _>(
            OnDialogClick,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<PacketReceivedEvent, _>(
            OnPacketReceived,
            EventPriority::Normal,
            true,
        );
        context.register_event_handler::<ServerTickStartEvent, _>(
            OnServerTick,
            EventPriority::Normal,
            false,
        );
        let server = context.get_server();
        register_volcano_biome(&server, &current_config().volcano.biome);
        let _ = ensure_volcano_world(&server).await;
        ensure_overworld_volcano(&server).await;
        tracing::info!("CustomItems: commande /custom et evenements enregistres");
        Ok(())
    }
}

register_plugin!(CustomItems);
