//! port: net.minecraft.world.level.levelgen.feature.Feature @26.3
//!
//! Deterministic chunk feature decoration: ores, trees (oak/birch/spruce/jungle), cacti,
//! surface vegetation, and subterranean amethyst geodes.

use std::sync::OnceLock;

use lux_jcompat::random::{LegacyRandomSource, RandomSource};
use lux_worldgen::DimensionKind;

use crate::world::level::block_state_props::{default_state_by_name, is_air};
use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::levelgen::carver::CarverTarget;

macro_rules! cached_state {
    ($name:literal) => {{
        static ST: OnceLock<u16> = OnceLock::new();
        *ST.get_or_init(|| default_state_by_name($name).unwrap_or(0))
    }};
    ($name:literal, $fallback:expr) => {{
        static ST: OnceLock<u16> = OnceLock::new();
        *ST.get_or_init(|| default_state_by_name($name).unwrap_or($fallback))
    }};
}

pub fn make_feature_rng(seed: i64, chunk_x: i32, chunk_z: i32) -> LegacyRandomSource {
    let fseed = seed
        ^ (i64::from(chunk_x).wrapping_mul(63_641_362_238_467_930))
        ^ (i64::from(chunk_z).wrapping_mul(14_426_950_408_889_634));
    LegacyRandomSource::new(fseed)
}

pub fn place_dimension_ores<T: CarverTarget>(
    rng: &mut LegacyRandomSource,
    dim: DimensionKind,
    target: &mut T,
) {
    match dim {
        DimensionKind::Overworld => place_overworld_ores(rng, target),
        DimensionKind::Nether => {
            let netherrack = cached_state!("minecraft:netherrack");
            place_ore_vein_states(
                rng,
                target,
                cached_state!("minecraft:nether_quartz_ore"),
                10,
                115,
                16,
                10,
                netherrack,
            );
            place_ore_vein_states(
                rng,
                target,
                cached_state!("minecraft:nether_gold_ore"),
                10,
                115,
                10,
                8,
                netherrack,
            );
            place_ore_vein_states(
                rng,
                target,
                cached_state!("minecraft:ancient_debris"),
                8,
                24,
                2,
                2,
                netherrack,
            );
        }
        DimensionKind::End => {}
    }
}

pub fn place_post_ore_features(
    rng: &mut LegacyRandomSource,
    dim: DimensionKind,
    chunk: &mut LevelChunk,
    primary_biome: &str,
) {
    if dim == DimensionKind::Overworld {
        place_amethyst_geode(rng, chunk);
        place_surface_trees_and_plants(rng, chunk, primary_biome);
    }
}

pub fn decorate_chunk(seed: i64, dim: DimensionKind, chunk: &mut LevelChunk, primary_biome: &str) {
    let mut rng = make_feature_rng(seed, chunk.x, chunk.z);
    place_dimension_ores(&mut rng, dim, chunk);
    place_post_ore_features(&mut rng, dim, chunk, primary_biome);
}

fn place_overworld_ores<T: CarverTarget>(rng: &mut LegacyRandomSource, target: &mut T) {
    let stone = cached_state!("minecraft:stone");
    let deepslate = cached_state!("minecraft:deepslate");
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:coal_ore"),
        0,
        192,
        16,
        12,
        stone,
    );
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:copper_ore"),
        -16,
        112,
        12,
        8,
        stone,
    );
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:iron_ore"),
        -56,
        72,
        12,
        8,
        stone,
    );
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:deepslate_iron_ore"),
        -56,
        0,
        8,
        6,
        deepslate,
    );
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:gold_ore"),
        -56,
        32,
        4,
        6,
        stone,
    );
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:deepslate_gold_ore"),
        -56,
        0,
        4,
        6,
        deepslate,
    );
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:redstone_ore"),
        -56,
        16,
        6,
        6,
        deepslate,
    );
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:lapis_ore"),
        -48,
        32,
        3,
        5,
        stone,
    );
    place_ore_vein_states(
        rng,
        target,
        cached_state!("minecraft:deepslate_diamond_ore"),
        -60,
        12,
        5,
        5,
        deepslate,
    );
}

#[allow(clippy::too_many_arguments)]
fn place_ore_vein_states<T: CarverTarget>(
    rng: &mut LegacyRandomSource,
    target: &mut T,
    ore_st: u16,
    min_y: i32,
    max_y: i32,
    attempts: i32,
    size: i32,
    target_st: u16,
) {
    if ore_st == 0 || target_st == 0 {
        return;
    }
    let lo = min_y.max(target.min_y() + 1);
    let hi = max_y.min(target.min_y() + target.height() - 2);
    if lo >= hi {
        return;
    }
    for _ in 0..attempts {
        let mut x = rng.next_int_bounded(16);
        let mut y = rng.next_int_between_inclusive(lo, hi);
        let mut z = rng.next_int_bounded(16);
        for _ in 0..size {
            if (0..16).contains(&x) && (0..16).contains(&z) && y >= lo && y <= hi {
                let cur = target.get_state(x as usize, y, z as usize);
                if cur == target_st {
                    target.set_state(x as usize, y, z as usize, ore_st);
                }
            }
            x += rng.next_int_between_inclusive(-1, 1);
            y += rng.next_int_between_inclusive(-1, 1);
            z += rng.next_int_between_inclusive(-1, 1);
        }
    }
}

fn place_amethyst_geode(rng: &mut LegacyRandomSource, chunk: &mut LevelChunk) {
    if rng.next_int_bounded(32) != 0 {
        return;
    }
    let cx = rng.next_int_between_inclusive(4, 11);
    let cy = rng.next_int_between_inclusive(-48, 20);
    let cz = rng.next_int_between_inclusive(4, 11);
    let basalt = cached_state!("minecraft:smooth_basalt", 1);
    let calcite = cached_state!("minecraft:calcite", 1);
    let amethyst = cached_state!("minecraft:amethyst_block", 1);
    let budding = cached_state!("minecraft:budding_amethyst", amethyst);
    let air = cached_state!("minecraft:cave_air", 0);

    for dx in -4..=4i32 {
        for dy in -4..=4i32 {
            for dz in -4..=4i32 {
                let x = cx + dx;
                let y = cy + dy;
                let z = cz + dz;
                if !(0..16).contains(&x) || !(0..16).contains(&z) || y <= chunk.min_y + 1 {
                    continue;
                }
                let d2 = dx * dx + dy * dy + dz * dz;
                let st = if d2 <= 4 {
                    air
                } else if d2 <= 9 {
                    if rng.next_int_bounded(10) == 0 {
                        budding
                    } else {
                        amethyst
                    }
                } else if d2 <= 13 {
                    calcite
                } else if d2 <= 18 {
                    basalt
                } else {
                    continue;
                };
                chunk.set_block_state_raw(x as usize, y, z as usize, st);
            }
        }
    }
}

fn place_surface_trees_and_plants(
    rng: &mut LegacyRandomSource,
    chunk: &mut LevelChunk,
    biome: &str,
) {
    let grass_block = cached_state!("minecraft:grass_block");
    let sand = cached_state!("minecraft:sand");
    let short_grass = cached_state!("minecraft:short_grass");
    let dandelion = cached_state!("minecraft:dandelion");
    let poppy = cached_state!("minecraft:poppy");
    let cactus = cached_state!("minecraft:cactus");

    let (tree_count, log_st, leaves_st) = match biome {
        "minecraft:forest" => (
            6,
            cached_state!("minecraft:oak_log"),
            cached_state!("minecraft:oak_leaves"),
        ),
        "minecraft:taiga" | "minecraft:snowy_taiga" => (
            5,
            cached_state!("minecraft:spruce_log"),
            cached_state!("minecraft:spruce_leaves"),
        ),
        "minecraft:jungle" => (
            8,
            cached_state!("minecraft:jungle_log"),
            cached_state!("minecraft:jungle_leaves"),
        ),
        "minecraft:savanna" => (
            2,
            cached_state!("minecraft:acacia_log"),
            cached_state!("minecraft:acacia_leaves"),
        ),
        "minecraft:plains" | "minecraft:sunflower_plains" => (
            1,
            cached_state!("minecraft:oak_log"),
            cached_state!("minecraft:oak_leaves"),
        ),
        _ => (
            0,
            cached_state!("minecraft:oak_log"),
            cached_state!("minecraft:oak_leaves"),
        ),
    };

    let mut surfaces = compute_surface_heights(chunk);

    for _ in 0..tree_count {
        let lx = rng.next_int_between_inclusive(2, 13) as usize;
        let lz = rng.next_int_between_inclusive(2, 13) as usize;
        if let Some(sy) = surfaces[lx * 16 + lz]
            && chunk.get_block_state(lx, sy, lz) == grass_block
        {
            let h = place_simple_tree(rng, chunk, lx, sy + 1, lz, log_st, leaves_st);
            if h > 0 {
                surfaces[lx * 16 + lz] = Some(sy + h);
            }
        }
    }

    for _ in 0..8 {
        let lx = rng.next_int_bounded(16) as usize;
        let lz = rng.next_int_bounded(16) as usize;
        if let Some(sy) = surfaces[lx * 16 + lz] {
            let ground = chunk.get_block_state(lx, sy, lz);
            if ground == grass_block && is_air(chunk.get_block_state(lx, sy + 1, lz)) {
                let plant = match rng.next_int_bounded(6) {
                    0 => dandelion,
                    1 => poppy,
                    _ => short_grass,
                };
                chunk.set_block_state_raw(lx, sy + 1, lz, plant);
                surfaces[lx * 16 + lz] = Some(sy + 1);
            } else if ground == sand && biome == "minecraft:desert" && rng.next_int_bounded(6) == 0
            {
                let h = rng.next_int_between_inclusive(1, 3);
                for dy in 1..=h {
                    if is_air(chunk.get_block_state(lx, sy + dy, lz)) {
                        chunk.set_block_state_raw(lx, sy + dy, lz, cactus);
                        surfaces[lx * 16 + lz] = Some(sy + dy);
                    }
                }
            }
        }
    }
}

fn compute_surface_heights(chunk: &LevelChunk) -> [Option<i32>; 256] {
    let min_allowed = chunk.min_y + 1;
    let max_allowed = chunk.min_y + chunk.height - 9;
    let mut surfaces = [None; 256];
    let mut remaining = 256usize;
    for (sec_idx, sec) in chunk.sections.iter().enumerate().rev() {
        if remaining == 0 {
            break;
        }
        if sec.has_only_air() {
            continue;
        }
        let sec_base_y = chunk.min_y + (sec_idx as i32) * 16;
        let top_ly = (max_allowed - sec_base_y).min(15);
        let bot_ly = (min_allowed - sec_base_y).max(0);
        if top_ly < bot_ly {
            continue;
        }
        for lx in 0..16usize {
            let col_base = lx * 16;
            for lz in 0..16usize {
                if surfaces[col_base + lz].is_some() {
                    continue;
                }
                for ly in (bot_ly..=top_ly).rev() {
                    let st = sec.get_block_state(lx as u32, ly as u32, lz as u32);
                    if !is_air(st) {
                        surfaces[col_base + lz] = Some(sec_base_y + ly);
                        remaining -= 1;
                        break;
                    }
                }
            }
        }
    }
    surfaces
}

fn place_simple_tree(
    rng: &mut LegacyRandomSource,
    chunk: &mut LevelChunk,
    lx: usize,
    base_y: i32,
    lz: usize,
    log: u16,
    leaves: u16,
) -> i32 {
    if log == 0 || leaves == 0 {
        return 0;
    }
    let h = rng.next_int_between_inclusive(4, 6);
    for dy in 0..h {
        chunk.set_block_state_raw(lx, base_y + dy, lz, log);
    }
    for dy in (h - 2)..=(h + 1) {
        let r = if dy >= h { 1i32 } else { 2i32 };
        for dx in -r..=r {
            for dz in -r..=r {
                if dx.abs() == r && dz.abs() == r && dy >= h {
                    continue;
                }
                let tx = lx as i32 + dx;
                let tz = lz as i32 + dz;
                if (0..16).contains(&tx)
                    && (0..16).contains(&tz)
                    && is_air(chunk.get_block_state(tx as usize, base_y + dy, tz as usize))
                {
                    chunk.set_block_state_raw(tx as usize, base_y + dy, tz as usize, leaves);
                }
            }
        }
    }
    h + 1
}
