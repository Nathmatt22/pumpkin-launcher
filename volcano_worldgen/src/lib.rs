//! Generateur de monde volcanique (worker worldgen Pumpkin).
//!
//! Le plugin CustomItems enregistre le biome custom `customitems:volcano`, puis
//! transmet son ID reseau brut dans les octets de config :
//!   config[0] = id reseau du biome volcanique
//!   config[1..3] = state id du bloc ruby_ore (u16 little-endian, optionnel)

use pumpkin_worldgen_api::{
    Biome, BlockStateId, WorldgenChunkBuffer, WorldgenGenerator, register_worldgen_worker,
    resolve_block_state,
};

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
    hash2(
        y.wrapping_add((seed as i32).wrapping_mul(1013)),
        hash2(x, z, seed) as i32,
        seed ^ 0x55AA,
    )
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

const VOLCANO_CELL: i32 = 320;
const VOLCANO_CRATER: f64 = 6.5;
/// Rayon (en blocs) de la zone volcanique du monde dedie autour de 0,0.
const VOLCANO_BIOME_RADIUS: f64 = 768.0;

/// Volcan le plus proche d'un point : (cx, cz, rayon, hauteur).
fn nearest_volcano(wx: f64, wz: f64, seed: i64, restrict_zone: bool) -> (f64, f64, f64, f64) {
    let cell_x = (wx / f64::from(VOLCANO_CELL)).floor() as i32;
    let cell_z = (wz / f64::from(VOLCANO_CELL)).floor() as i32;
    let mut best: Option<(f64, f64, f64, f64, f64)> = None;
    for dx in -1..=1 {
        for dz in -1..=1 {
            let cx_cell = cell_x + dx;
            let cz_cell = cell_z + dz;
            let (cx, cz, radius, height) = if restrict_zone && cx_cell == 0 && cz_cell == 0 {
                (0.0, 0.0, 46.0, 62.0)
            } else {
                let base_x = f64::from(cx_cell * VOLCANO_CELL);
                let base_z = f64::from(cz_cell * VOLCANO_CELL);
                let jx = hash_f2(cx_cell, cz_cell, seed ^ 11) * 160.0 - 80.0;
                let jz = hash_f2(cx_cell, cz_cell, seed ^ 23) * 160.0 - 80.0;
                let radius = 34.0 + hash_f2(cx_cell, cz_cell, seed ^ 37) * 24.0;
                let height = 42.0 + hash_f2(cx_cell, cz_cell, seed ^ 51) * 30.0;
                (
                    base_x + 160.0 + jx,
                    base_z + 160.0 + jz,
                    radius,
                    height,
                )
            };
            // Dans le monde volcan dedie, les volcans restent dans la zone.
            if restrict_zone && (cx * cx + cz * cz).sqrt() > VOLCANO_BIOME_RADIUS - 60.0 {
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

fn cone_height(d: f64, radius: f64, height: f64) -> f64 {
    if radius <= 0.0 || d >= radius {
        return 0.0;
    }
    let mut cone = height * (1.0 - d / radius).powf(1.35);
    if d < VOLCANO_CRATER {
        cone -= 8.0 * (1.0 - d / VOLCANO_CRATER);
    }
    cone.max(0.0)
}

#[derive(Clone, Copy)]
struct TerrainInfo {
    top: i32,
    d: f64,
    in_cone: bool,
    in_volcano: bool,
    cx: f64,
    cz: f64,
    radius: f64,
    height: f64,
}

/// Infos completes du terrain a un point.
fn terrain_full(wx: f64, wz: f64, seed: i64, overworld: bool) -> TerrainInfo {
    let base = 64.0
        + value_noise(wx / 110.0, wz / 110.0, seed ^ 13) * 9.0
        + value_noise(wx / 55.0, wz / 55.0, seed) * 5.0
        + value_noise(wx / 28.0, wz / 28.0, seed ^ 7) * 2.0;
    let in_volcano = if overworld {
        in_overworld_volcano_cell(wx, wz, seed)
    } else {
        (wx * wx + wz * wz).sqrt() <= VOLCANO_BIOME_RADIUS
    };
    if !in_volcano {
        return TerrainInfo {
            top: base.floor() as i32,
            d: 0.0,
            in_cone: false,
            in_volcano: false,
            cx: 0.0,
            cz: 0.0,
            radius: 0.0,
            height: 0.0,
        };
    }
    let (cx, cz, radius, height) = nearest_volcano(wx, wz, seed, !overworld);
    let d = ((wx - cx).powi(2) + (wz - cz).powi(2)).sqrt();
    let in_cone = radius > 0.0 && d < radius;
    let top = if in_cone {
        base + cone_height(d, radius, height)
    } else {
        base
    };
    TerrainInfo {
        top: top.floor() as i32,
        d,
        in_cone,
        in_volcano: true,
        cx,
        cz,
        radius,
        height,
    }
}

/// Infos du terrain a un point : hauteur, distance au volcan, dans un cone,
/// dans la zone volcanique.
fn terrain_at(wx: f64, wz: f64, seed: i64, overworld: bool) -> (i32, f64, bool, bool) {
    let info = terrain_full(wx, wz, seed, overworld);
    (info.top, info.d, info.in_cone, info.in_volcano)
}

/// Point d'apparition sur le flanc du grand volcan (proche de 0,0).
fn volcano_spawn(seed: i64) -> (f64, f64, f64) {
    let x = 74.0;
    let z = 0.0;
    let (top, _, _, _) = terrain_at(x, z, seed, false);
    (x + 0.5, f64::from(top) + 2.0, z + 0.5)
}

struct VolcanoGenerator {
    seed: i64,
    overworld: bool,
    volcano_biome: u8,
    stone: BlockStateId,
    calcite: BlockStateId,
    basalt: BlockStateId,
    blackstone: BlockStateId,
    obsidian: BlockStateId,
    magma: BlockStateId,
    lava: BlockStateId,
    water: BlockStateId,
    ore: BlockStateId,
    grass: BlockStateId,
    dirt: BlockStateId,
    oak_log: BlockStateId,
    oak_leaves: BlockStateId,
}

impl VolcanoGenerator {
    fn resolve(name: &str, props: &[(&str, &str)]) -> BlockStateId {
        resolve_block_state(name, props)
            .or_else(|| pumpkin_worldgen_api::get_default_block_state(name))
            .unwrap_or(1)
    }

    fn top_block(&self, wx: i32, wz: i32, d: f64, in_cone: bool) -> BlockStateId {
        if in_cone && d < VOLCANO_CRATER {
            return self.lava;
        }
        if in_cone {
            if d < VOLCANO_CRATER + 3.0 {
                return self.obsidian;
            }
            let roll = hash2(wx, wz, self.seed ^ 91) % 100;
            return if roll < 78 {
                self.obsidian
            } else if roll < 95 {
                self.blackstone
            } else {
                self.magma
            };
        }
        let roll = hash2(wx, wz, self.seed ^ 77) % 100;
        if roll < 90 {
            self.blackstone
        } else if roll < 94 {
            self.obsidian
        } else {
            self.magma
        }
    }

    /// Vrai si le point est sur une coulee de lave qui descend du volcan.
    fn on_lava_stream(&self, wx: i32, wz: i32, info: &TerrainInfo) -> bool {
        if !info.in_cone
            || info.d < VOLCANO_CRATER
            || info.d > info.radius * 0.96
            || info.radius <= 0.0
        {
            return false;
        }
        let cx_i = info.cx as i32;
        let cz_i = info.cz as i32;
        let angle = (f64::from(wz) - info.cz).atan2(f64::from(wx) - info.cx);
        let seed_angle =
            hash_f2(cx_i, cz_i, self.seed ^ 0x0F1A) * std::f64::consts::TAU;
        let streams = 3.0 + hash_f2(cx_i, cz_i, self.seed ^ 0x0AA1) * 2.0;
        let seg = std::f64::consts::TAU / streams;
        let a = (angle - seed_angle).rem_euclid(std::f64::consts::TAU);
        let dist = (a % seg).min(seg - (a % seg));
        dist * info.d < 2.8
    }
}

impl VolcanoGenerator {
    /// Dans l'overworld : remplace uniquement les colonnes des taches volcan.
    fn write_overworld_volcano_columns(&self, chunk: &WorldgenChunkBuffer) {
        let base_x = chunk.get_x() * 16;
        let base_z = chunk.get_z() * 16;
        let min_y = chunk.get_min_y();
        let height = chunk.get_height() as i32;
        let max_y = min_y + height;
        let mut column: Vec<BlockStateId> = Vec::with_capacity(height as usize);
        for lx in 0..16u8 {
            for lz in 0..16u8 {
                let wx = base_x + i32::from(lx);
                let wz = base_z + i32::from(lz);
                let info = terrain_full(f64::from(wx), f64::from(wz), self.seed, true);
                if !info.in_volcano {
                    continue;
                }
                // Hauteur du terrain vanilla deja genere dans le chunk.
                let mut vanilla_top = min_y;
                for y in (min_y..max_y).rev() {
                    if chunk.get_block_state_id(lx, y, lz) != 0 {
                        vanilla_top = y;
                        break;
                    }
                }
                // Ne pas toucher aux colonnes d'eau (ocean, lac, riviere) :
                // cela evite les trous ou l'eau ne peut pas couler.
                let mut has_water = false;
                for y in vanilla_top.saturating_sub(3).max(min_y)..=vanilla_top {
                    if chunk.get_block_state_id(lx, y, lz) == self.water {
                        has_water = true;
                        break;
                    }
                }
                if has_water {
                    continue;
                }
                let cone = if info.in_cone {
                    cone_height(info.d, info.radius, info.height)
                } else {
                    0.0
                };
                let relief = overworld_volcano_relief(
                    f64::from(wx),
                    f64::from(wz),
                    self.seed,
                );
                let top = ((f64::from(vanilla_top) + relief + cone).floor() as i32)
                    .clamp(min_y, max_y - 1);
                let column_top = vanilla_top.max(top).clamp(min_y, max_y - 1);
                let len = (column_top - min_y + 1) as usize;
                column.clear();
                column.resize(len, self.blackstone);
                for y in (top + 1)..=column_top {
                    let index = (y - min_y) as usize;
                    if index < column.len() {
                        column[index] = 0;
                    }
                }
                let mut set = |y: i32, state: BlockStateId| {
                    if y >= min_y && y <= top {
                        column[(y - min_y) as usize] = state;
                    }
                };
                if info.in_cone && info.d < VOLCANO_CRATER {
                    // Lac de lave dans le cratere, paroi en obsidienne.
                    for y in (top - 2)..=top {
                        set(y, self.lava);
                    }
                    for y in (top - 8)..(top - 2) {
                        set(y, self.obsidian);
                    }
                } else if info.in_cone && self.on_lava_stream(wx, wz, &info) {
                    // Coulée de lave sur le flanc du volcan.
                    set(top, self.lava);
                    set(top - 1, self.lava);
                    for y in (top - 4)..=(top - 2) {
                        set(y, self.obsidian);
                    }
                } else if let Some(depth) = self.calcite_vein(wx, wz)
                    && !(info.in_cone && info.d < VOLCANO_CRATER + 2.0)
                {
                    for y in (top - depth + 1)..=top {
                        set(y, self.calcite);
                    }
                } else {
                    let surface = self.top_block(wx, wz, info.d, info.in_cone);
                    set(top, surface);
                    let second = if info.in_cone {
                        self.obsidian
                    } else {
                        self.blackstone
                    };
                    set(top - 1, second);
                    set(top - 2, self.blackstone);
                }
                chunk.set_column_blocks(lx, lz, min_y, &column);
            }
        }
    }

    /// Retire toute la vegetation (arbres, herbe, fleurs...) au-dessus du terrain
    /// volcan, dans les colonnes du biome volcan.
    fn strip_volcano_vegetation(&self, chunk: &WorldgenChunkBuffer) {
        let base_x = chunk.get_x() * 16;
        let base_z = chunk.get_z() * 16;
        let min_y = chunk.get_min_y();
        let height = chunk.get_height() as i32;
        let max_y = min_y + height;
        for lx in 0..16u8 {
            for lz in 0..16u8 {
                let wx = base_x + i32::from(lx);
                let wz = base_z + i32::from(lz);
                if !in_overworld_volcano_cell(f64::from(wx), f64::from(wz), self.seed) {
                    continue;
                }
                // Colonne d'eau (ocean, lac, riviere) : on n'y touche pas.
                let mut top_non_air = None;
                for y in (min_y..max_y).rev() {
                    if chunk.get_block_state_id(lx, y, lz) != 0 {
                        top_non_air = Some(y);
                        break;
                    }
                }
                let Some(top_y) = top_non_air else {
                    continue;
                };
                if chunk.get_block_state_id(lx, top_y, lz) == self.water {
                    continue;
                }
                // Cherche le haut du terrain volcan (pierre, obsidienne, calcite, lave, magma).
                let mut terrain_top = None;
                for y in (min_y..=top_y).rev() {
                    let block = chunk.get_block_state_id(lx, y, lz);
                    if block == self.stone
                        || block == self.blackstone
                        || block == self.obsidian
                        || block == self.calcite
                        || block == self.lava
                        || block == self.magma
                    {
                        terrain_top = Some(y);
                        break;
                    }
                }
                let Some(terrain_top) = terrain_top else {
                    continue;
                };
                for y in (terrain_top + 1)..=top_y {
                    chunk.set_block_state_id(lx, y, lz, 0);
                }
            }
        }
    }

    /// Filon de calcite : bande courte de 3 a 6 blocs de large, 10 a 18 de long,
    /// 3 a 6 blocs de profondeur. Retourne la profondeur, ou None hors filon.
    fn calcite_vein(&self, wx: i32, wz: i32) -> Option<i32> {
        const CELL: i32 = 32;
        let cell_x = wx.div_euclid(CELL);
        let cell_z = wz.div_euclid(CELL);
        for dx in -1..=1 {
            for dz in -1..=1 {
                let gx = cell_x + dx;
                let gz = cell_z + dz;
                if hash2(gx, gz, self.seed ^ 0x0000_CA20) % 100 >= 32 {
                    continue;
                }
                let jitter_x = (hash2(gx, gz, self.seed ^ 0xCA21) % 13) as f64 - 6.0;
                let jitter_z = (hash2(gx, gz, self.seed ^ 0xCA22) % 13) as f64 - 6.0;
                let center_x = f64::from(gx * CELL) + 16.0 + jitter_x;
                let center_z = f64::from(gz * CELL) + 16.0 + jitter_z;
                let angle = hash_f2(gx, gz, self.seed ^ 0xCA23) * std::f64::consts::TAU;
                let half_len = 5.0 + hash_f2(gx, gz, self.seed ^ 0xCA24) * 4.0;
                // Largeur totale de 3 a 6 blocs.
                let half_width = 1.5 + hash_f2(gx, gz, self.seed ^ 0xCA25) * 1.5;
                let (sin, cos) = angle.sin_cos();
                let px = f64::from(wx) - center_x;
                let pz = f64::from(wz) - center_z;
                let along = px * cos + pz * sin;
                let across = -px * sin + pz * cos;
                if along.abs() <= half_len && across.abs() <= half_width {
                    return Some(3 + (hash2(gx, gz, self.seed ^ 0xCA26) % 4) as i32);
                }
            }
        }
        None
    }
}

/// Echelle des taches de biome volcan dans l'overworld (blocs).
const OVERWORLD_VOLCANO_SCALE: f64 = 420.0;
const OVERWORLD_VOLCANO_THRESHOLD: f64 = 0.36;

/// Valeur de bruit du biome volcan dans l'overworld.
fn overworld_volcano_value(wx: f64, wz: f64, seed: i64) -> f64 {
    let large = value_noise(
        wx / OVERWORLD_VOLCANO_SCALE,
        wz / OVERWORLD_VOLCANO_SCALE,
        seed ^ 0x0000_5EED,
    );
    let small = value_noise(
        wx / 190.0 + 13.7,
        wz / 190.0 - 7.3,
        seed ^ 0x0000_B10E,
    );
    large * 0.72 + small * 0.28
}

/// Vrai si le point (wx, wz) de l'overworld est dans une tache de biome volcan.
/// Bruit lisse a grande echelle pour des regions naturelles, comme un biome normal.
fn in_overworld_volcano(wx: f64, wz: f64, seed: i64) -> bool {
    overworld_volcano_value(wx, wz, seed) > OVERWORLD_VOLCANO_THRESHOLD
}

/// Vrai si la cellule de biome 4x4 contenant le point est volcan.
/// Utilise le meme centre de cellule que generate_biomes.
fn in_overworld_volcano_cell(wx: f64, wz: f64, seed: i64) -> bool {
    let x = (wx.floor() as i32).div_euclid(4) * 4 + 2;
    let z = (wz.floor() as i32).div_euclid(4) * 4 + 2;
    in_overworld_volcano(f64::from(x), f64::from(z), seed)
}

/// Relief du biome volcan dans l'overworld : collines, cretes et depressions.
/// Fondu sur les bords de la tache pour eviter une falaise nette.
fn overworld_volcano_relief(wx: f64, wz: f64, seed: i64) -> f64 {
    let value = overworld_volcano_value(wx, wz, seed);
    let edge = ((value - OVERWORLD_VOLCANO_THRESHOLD) / 0.10).clamp(0.0, 1.0);
    if edge <= 0.0 {
        return 0.0;
    }
    let hills = value_noise(wx / 85.0, wz / 85.0, seed ^ 0x0000_0A11) * 14.0
        + value_noise(wx / 38.0, wz / 38.0, seed ^ 0x0000_0B22) * 6.0;
    let ridge = (1.0 - value_noise(wx / 55.0, wz / 55.0, seed ^ 0x0000_0C33).abs()).powi(2)
        * 10.0
        - 5.0;
    let detail = value_noise(wx / 17.0, wz / 17.0, seed ^ 0x0000_0D44) * 2.5;
    ((hills + ridge + detail + 1.5) * edge).max(0.0)
}

impl WorldgenGenerator for VolcanoGenerator {
    fn new(seed: u64, config: &[u8]) -> Self {
        let volcano_biome = config
            .first()
            .copied()
            .unwrap_or(Biome::BasaltDeltas.id());
        let configured_ore = (config.len() >= 3)
            .then(|| u16::from_le_bytes([config[1], config[2]]))
            .filter(|&id| id != 0);
        let overworld = config.get(3).copied().unwrap_or(0) == 1;
        Self {
            seed: seed as i64,
            overworld,
            volcano_biome,
            stone: Self::resolve("minecraft:stone", &[]),
            calcite: Self::resolve("minecraft:calcite", &[]),
            basalt: Self::resolve("minecraft:basalt", &[("axis", "y")]),
            blackstone: Self::resolve("minecraft:blackstone", &[]),
            obsidian: Self::resolve("minecraft:obsidian", &[]),
            magma: Self::resolve("minecraft:magma_block", &[]),
            lava: Self::resolve("minecraft:lava", &[]),
            water: Self::resolve("minecraft:water", &[]),
            ore: configured_ore
                .unwrap_or_else(|| Self::resolve("minecraft:purpur_pillar", &[("axis", "y")])),
            grass: Self::resolve("minecraft:grass_block", &[("snowy", "false")]),
            dirt: Self::resolve("minecraft:dirt", &[]),
            oak_log: Self::resolve("minecraft:oak_log", &[("axis", "y")]),
            oak_leaves: Self::resolve(
                "minecraft:oak_leaves",
                &[
                    ("distance", "7"),
                    ("persistent", "true"),
                    ("waterlogged", "false"),
                ],
            ),
        }
    }

    fn generate_biomes(&mut self, chunk: &WorldgenChunkBuffer) {
        let base_x = f64::from(chunk.get_x() * 16);
        let base_z = f64::from(chunk.get_z() * 16);
        let dist_min = (base_x * base_x + base_z * base_z).sqrt();
        let far_x = base_x + 16.0;
        let far_z = base_z + 16.0;
        let dist_max = (far_x * far_x + far_z * far_z).sqrt();
        if self.overworld {
            // Overlay dans l'overworld : biomes vanilla, puis taches de biome volcan.
            chunk.run_vanilla();
            let mut cells = [[false; 4]; 4];
            let mut any = false;
            let mut all = true;
            for cx in 0..4 {
                for cz in 0..4 {
                    let wx = base_x + cx as f64 * 4.0 + 2.0;
                    let wz = base_z + cz as f64 * 4.0 + 2.0;
                    let inside = in_overworld_volcano(wx, wz, self.seed);
                    cells[cx][cz] = inside;
                    any |= inside;
                    all &= inside;
                }
            }
            if !any {
                return;
            }
            if all {
                chunk.fill_biome_id(self.volcano_biome);
                return;
            }
            let min_y = chunk.get_min_y();
            let max_y = min_y + chunk.get_height() as i32;
            for cx in 0..4 {
                for cz in 0..4 {
                    if !cells[cx][cz] {
                        continue;
                    }
                    let lx = (cx * 4) as u8;
                    let lz = (cz * 4) as u8;
                    let mut y = min_y;
                    while y < max_y {
                        chunk.set_biome_id(lx, y, lz, self.volcano_biome);
                        y += 4;
                    }
                }
            }
            return;
        }
        let plains = Biome::Plains.id();
        if dist_max <= VOLCANO_BIOME_RADIUS {
            chunk.fill_biome_id(self.volcano_biome);
            return;
        }
        if dist_min > VOLCANO_BIOME_RADIUS {
            chunk.fill_biome_id(plains);
            return;
        }
        // Chunk a cheval sur la limite : biome par cellule 4x4x4.
        let min_y = chunk.get_min_y();
        let max_y = min_y + chunk.get_height() as i32;
        for lx in (0..16u8).step_by(4) {
            for lz in (0..16u8).step_by(4) {
                let wx = base_x + f64::from(lx) + 2.0;
                let wz = base_z + f64::from(lz) + 2.0;
                let biome = if (wx * wx + wz * wz).sqrt() <= VOLCANO_BIOME_RADIUS {
                    self.volcano_biome
                } else {
                    plains
                };
                let mut y = min_y;
                while y < max_y {
                    chunk.set_biome_id(lx, y, lz, biome);
                    y += 4;
                }
            }
        }
    }

    fn generate_surface(&mut self, chunk: &WorldgenChunkBuffer) {
        if self.overworld {
            chunk.run_vanilla();
            self.write_overworld_volcano_columns(chunk);
        }
    }

    fn generate_noise(&mut self, chunk: &WorldgenChunkBuffer) {
        if self.overworld {
            chunk.run_vanilla();
            self.write_overworld_volcano_columns(chunk);
            return;
        }
        let base_x = chunk.get_x() * 16;
        let base_z = chunk.get_z() * 16;
        let min_y = chunk.get_min_y();
        let height = chunk.get_height() as i32;
        let mut column: Vec<BlockStateId> = Vec::with_capacity(height as usize);
        for lx in 0..16u8 {
            for lz in 0..16u8 {
                let wx = base_x + i32::from(lx);
                let wz = base_z + i32::from(lz);
                let (top, d, in_cone, in_volcano) =
                    terrain_at(f64::from(wx), f64::from(wz), self.seed, false);
                let top = top.clamp(min_y, min_y + height - 1);
                let len = (top - min_y + 1) as usize;
                column.clear();
                column.resize(len, self.blackstone);
                let mut set = |y: i32, state: BlockStateId| {
                    if y >= min_y && y <= top {
                        column[(y - min_y) as usize] = state;
                    }
                };
                if !in_volcano {
                    // Plaine normale : herbe + terre.
                    set(top, self.grass);
                    set(top - 1, self.dirt);
                    set(top - 2, self.dirt);
                    set(top - 3, self.dirt);
                } else {
                    let surface = self.top_block(wx, wz, d, in_cone);
                    if in_cone && d < VOLCANO_CRATER {
                        // Lac de lave dans le cratere, fond en obsidienne.
                        let lava_top = top;
                        let lava_bottom = top - 2;
                        for y in lava_bottom..=lava_top {
                            set(y, self.lava);
                        }
                        for y in (top - 6)..lava_bottom {
                            set(y, self.obsidian);
                        }
                    } else if let Some(depth) = self.calcite_vein(wx, wz)
                        && !(in_cone && d < VOLCANO_CRATER + 2.0)
                    {
                        for y in (top - depth + 1)..=top {
                            set(y, self.calcite);
                        }
                    } else if in_cone {
                        set(top, surface);
                        set(top - 1, self.obsidian);
                        set(top - 2, self.blackstone);
                    } else {
                        set(top, surface);
                        set(top - 1, self.blackstone);
                        set(top - 2, self.blackstone);
                    }
                }
                chunk.set_column_blocks(lx, lz, min_y, &column);
            }
        }
    }

    fn generate_features(&mut self, chunk: &WorldgenChunkBuffer) {
        if self.overworld {
            chunk.run_vanilla();
            self.strip_volcano_vegetation(chunk);
            return;
        }
        let base_x = chunk.get_x() * 16;
        let base_z = chunk.get_z() * 16;
        for lx in 0..16u8 {
            for lz in 0..16u8 {
                let wx = base_x + i32::from(lx);
                let wz = base_z + i32::from(lz);
                let (top, d, in_cone, in_volcano) =
                    terrain_at(f64::from(wx), f64::from(wz), self.seed, self.overworld);
                if !in_volcano {
                    continue;
                }
                if !in_cone || d < VOLCANO_CRATER + 1.0 {
                    continue;
                }
                let low = top - 26;
                let high = top - 2;
                for y in low..=high {
                    let block = chunk.get_block_state_id(lx, y, lz);
                    if block != self.stone && block != self.blackstone {
                        continue;
                    }
                    if hash3(wx, y, wz, self.seed ^ 0x1234) % 48 == 0 {
                        chunk.set_block_state_id(lx, y, lz, self.ore);
                    }
                }
            }
        }
        // Arbres dans la plaine (hors zone volcanique).
        let tree_count = hash2(chunk.get_x(), chunk.get_z(), self.seed ^ 0x5555) % 3;
        for i in 0..tree_count {
            let lx = (hash2(
                chunk.get_x().wrapping_mul(31).wrapping_add(i as i32),
                chunk.get_z(),
                self.seed ^ 0x81,
            ) % 14) as u8
                + 1;
            let lz = (hash2(
                chunk.get_x(),
                chunk.get_z().wrapping_mul(17).wrapping_add(i as i32),
                self.seed ^ 0x93,
            ) % 14) as u8
                + 1;
            let wx = base_x + i32::from(lx);
            let wz = base_z + i32::from(lz);
            let (top, _, _, in_volcano) = terrain_at(f64::from(wx), f64::from(wz), self.seed, self.overworld);
            if in_volcano {
                continue;
            }
            let trunk = 4 + (hash2(wx, wz, self.seed ^ 0x77) % 2) as i32;
            let crown = top + trunk;
            for y in (top + 1)..=crown {
                chunk.set_block_state_id(lx, y, lz, self.oak_log);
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
                        if chunk.get_block_state_id(x as u8, y, z as u8) == 0 {
                            chunk.set_block_state_id(x as u8, y, z as u8, self.oak_leaves);
                        }
                    }
                }
            }
        }
    }

    fn find_spawn_position(&mut self) -> Option<(i32, i32, i32)> {
        if self.overworld {
            return None;
        }
        let (x, y, z) = volcano_spawn(self.seed);
        Some((x as i32, y as i32, z as i32))
    }

    fn structure_surface(&mut self, x: i32, z: i32) -> Option<i32> {
        if self.overworld {
            return None;
        }
        let (top, _, _, _) = terrain_at(f64::from(x), f64::from(z), self.seed, false);
        Some(top)
    }

    fn structure_biome_id(&mut self, x: i32, _y: i32, z: i32) -> Option<u8> {
        let x = f64::from(x);
        let z = f64::from(z);
        if self.overworld {
            if in_overworld_volcano_cell(x, z, self.seed) {
                Some(self.volcano_biome)
            } else {
                // Laisse le biome vanilla et la source vanilla pour les structures.
                None
            }
        } else if (x * x + z * z).sqrt() <= VOLCANO_BIOME_RADIUS {
            Some(self.volcano_biome)
        } else {
            Some(Biome::Plains.id())
        }
    }
}

register_worldgen_worker!(VolcanoGenerator);
