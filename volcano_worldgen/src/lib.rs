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
                (
                    base_x + 112.0 + jx,
                    base_z + 112.0 + jz,
                    radius,
                    height,
                )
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
    overworld: bool,
    volcano_biome: u8,
    stone: BlockStateId,
    basalt: BlockStateId,
    blackstone: BlockStateId,
    obsidian: BlockStateId,
    magma: BlockStateId,
    lava: BlockStateId,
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

/// Echelle des taches de biome volcan dans l'overworld (blocs).
const OVERWORLD_VOLCANO_SCALE: f64 = 420.0;
const OVERWORLD_VOLCANO_THRESHOLD: f64 = 0.36;

/// Vrai si le point (wx, wz) de l'overworld est dans une tache de biome volcan.
/// Bruit lisse a grande echelle pour des regions naturelles, comme un biome normal.
fn in_overworld_volcano(wx: f64, wz: f64, seed: i64) -> bool {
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
    large * 0.72 + small * 0.28 > OVERWORLD_VOLCANO_THRESHOLD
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
            basalt: Self::resolve("minecraft:basalt", &[("axis", "y")]),
            blackstone: Self::resolve("minecraft:blackstone", &[]),
            obsidian: Self::resolve("minecraft:obsidian", &[]),
            magma: Self::resolve("minecraft:magma_block", &[]),
            lava: Self::resolve("minecraft:lava", &[]),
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

    fn generate_noise(&mut self, chunk: &WorldgenChunkBuffer) {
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
                    terrain_at(f64::from(wx), f64::from(wz), self.seed);
                let top = top.clamp(min_y, min_y + height - 1);
                let len = (top - min_y + 1) as usize;
                column.clear();
                column.resize(len, self.stone);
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
                    } else if in_cone {
                        set(top, surface);
                        set(top - 1, self.blackstone);
                        set(top - 2, self.basalt);
                    } else {
                        set(top, surface);
                        set(top - 1, self.blackstone);
                        set(top - 2, self.stone);
                    }
                }
                chunk.set_column_blocks(lx, lz, min_y, &column);
            }
        }
    }

    fn generate_features(&mut self, chunk: &WorldgenChunkBuffer) {
        let base_x = chunk.get_x() * 16;
        let base_z = chunk.get_z() * 16;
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
                    if chunk.get_block_state_id(lx, y, lz) != self.stone {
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
            let (top, _, _, in_volcano) = terrain_at(f64::from(wx), f64::from(wz), self.seed);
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
        let (top, _, _, _) = terrain_at(f64::from(x), f64::from(z), self.seed);
        Some(top)
    }

    fn structure_biome_id(&mut self, x: i32, _y: i32, z: i32) -> Option<u8> {
        let x = f64::from(x);
        let z = f64::from(z);
        if self.overworld {
            if in_overworld_volcano(x, z, self.seed) {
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
