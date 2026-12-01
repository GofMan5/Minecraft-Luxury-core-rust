//! port: net.minecraft.world.level.levelgen.feature.Feature @26.3
//!
//! Deterministic chunk feature decoration: ores, trees (oak/birch/spruce/jungle), cacti,
//! surface vegetation, and subterranean amethyst geodes.

use lux_jcompat::random::{LegacyRandomSource, RandomSource};
use lux_worldgen::DimensionKind;

use crate::world::level::block_state_props::{default_state_by_name, is_air};
use crate::world::level::chunk::level_chunk::LevelChunk;

pub fn decorate_chunk(seed: i64, dim: DimensionKind, chunk: &mut LevelChunk, primary_biome: &str) {
    let fseed = seed
        ^ (i64::from(chunk.x).wrapping_mul(63_641_362_238_467_930))
        ^ (i64::from(chunk.z).wrapping_mul(14_426_950_408_889_634));
    let mut rng = LegacyRandomSource::new(fseed);

    match dim {
        DimensionKind::Overworld => {
            place_overworld_ores(&mut rng, chunk);
            place_amethyst_geode(&mut rng, chunk);
            place_surface_trees_and_plants(&mut rng, chunk, primary_biome);
        }
        DimensionKind::Nether => {
            place_ore_veins(
                &mut rng,
                chunk,
                "minecraft:nether_quartz_ore",
                10,
                115,
                16,
                10,
                "minecraft:netherrack",
            );
            place_ore_veins(
                &mut rng,
                chunk,
                "minecraft:nether_gold_ore",
                10,
                115,
                10,
                8,
                "minecraft:netherrack",
            );
            place_ore_veins(
                &mut rng,
                chunk,
                "minecraft:ancient_debris",
                8,
                24,
                2,
                2,
                "minecraft:netherrack",
            );
        }
        DimensionKind::End => {}
    }
}

fn place_overworld_ores(rng: &mut LegacyRandomSource, chunk: &mut LevelChunk) {
    place_ore_veins(
        rng,
        chunk,
        "minecraft:coal_ore",
        0,
        192,
        16,
        12,
        "minecraft:stone",
    );
    place_ore_veins(
        rng,
        chunk,
        "minecraft:copper_ore",
        -16,
        112,
        12,
        8,
        "minecraft:stone",
    );
    place_ore_veins(
        rng,
        chunk,
        "minecraft:iron_ore",
        -56,
        72,
        12,
        8,
        "minecraft:stone",
    );
    place_ore_veins(
        rng,
        chunk,
        "minecraft:deepslate_iron_ore",
        -56,
        0,
        8,
        6,
        "minecraft:deepslate",
    );
    place_ore_veins(
        rng,
        chunk,
        "minecraft:gold_ore",
        -56,
        32,
        4,
        6,
        "minecraft:stone",
    );
    place_ore_veins(
        rng,
        chunk,
        "minecraft:deepslate_gold_ore",
        -56,
        0,
        4,
        6,
        "minecraft:deepslate",
    );
    place_ore_veins(
        rng,
        chunk,
        "minecraft:redstone_ore",
        -56,
        16,
        6,
        6,
        "minecraft:deepslate",
    );
    place_ore_veins(
        rng,
        chunk,
        "minecraft:lapis_ore",
        -48,
        32,
        3,
        5,
        "minecraft:stone",
    );
    place_ore_veins(
        rng,
        chunk,
        "minecraft:deepslate_diamond_ore",
        -60,
        12,
        5,
        5,
        "minecraft:deepslate",
    );
}

#[allow(clippy::too_many_arguments)]
fn place_ore_veins(
    rng: &mut LegacyRandomSource,
    chunk: &mut LevelChunk,
    ore_name: &str,
    min_y: i32,
    max_y: i32,
    attempts: i32,
    size: i32,
    target_name: &str,
) {
    let Some(ore_st) = default_state_by_name(ore_name) else {
        return;
    };
    let Some(target_st) = default_state_by_name(target_name) else {
        return;
    };
    let lo = min_y.max(chunk.min_y + 1);
    let hi = max_y.min(chunk.min_y + chunk.height - 2);
    if lo >= hi {
        return;
    }
    for _ in 0..attempts {
        let mut x = rng.next_int_bounded(16);
        let mut y = rng.next_int_between_inclusive(lo, hi);
        let mut z = rng.next_int_bounded(16);
        for _ in 0..size {
            if (0..16).contains(&x) && (0..16).contains(&z) && y >= lo && y <= hi {
                let cur = chunk.get_block_state(x as usize, y, z as usize);
                if cur == target_st {
                    chunk.set_block_state_raw(x as usize, y, z as usize, ore_st);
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
    let basalt = default_state_by_name("minecraft:smooth_basalt").unwrap_or(1);
    let calcite = default_state_by_name("minecraft:calcite").unwrap_or(1);
    let amethyst = default_state_by_name("minecraft:amethyst_block").unwrap_or(1);
    let budding = default_state_by_name("minecraft:budding_amethyst").unwrap_or(amethyst);
    let air = default_state_by_name("minecraft:cave_air").unwrap_or(0);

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
    let grass_block = default_state_by_name("minecraft:grass_block").unwrap_or(0);
    let sand = default_state_by_name("minecraft:sand").unwrap_or(0);
    let short_grass = default_state_by_name("minecraft:short_grass").unwrap_or(0);
    let dandelion = default_state_by_name("minecraft:dandelion").unwrap_or(0);
    let poppy = default_state_by_name("minecraft:poppy").unwrap_or(0);
    let cactus = default_state_by_name("minecraft:cactus").unwrap_or(0);

    let (tree_count, log_name, leaves_name) = match biome {
        "minecraft:forest" => (6, "minecraft:oak_log", "minecraft:oak_leaves"),
        "minecraft:taiga" | "minecraft:snowy_taiga" => {
            (5, "minecraft:spruce_log", "minecraft:spruce_leaves")
        }
        "minecraft:jungle" => (8, "minecraft:jungle_log", "minecraft:jungle_leaves"),
        "minecraft:savanna" => (2, "minecraft:acacia_log", "minecraft:acacia_leaves"),
        "minecraft:plains" | "minecraft:sunflower_plains" => {
            (1, "minecraft:oak_log", "minecraft:oak_leaves")
        }
        _ => (0, "minecraft:oak_log", "minecraft:oak_leaves"),
    };

    for _ in 0..tree_count {
        let lx = rng.next_int_between_inclusive(2, 13) as usize;
        let lz = rng.next_int_between_inclusive(2, 13) as usize;
        if let Some(sy) = find_surface_y(chunk, lx, lz)
            && chunk.get_block_state(lx, sy, lz) == grass_block
        {
            place_simple_tree(rng, chunk, lx, sy + 1, lz, log_name, leaves_name);
        }
    }

    for _ in 0..8 {
        let lx = rng.next_int_bounded(16) as usize;
        let lz = rng.next_int_bounded(16) as usize;
        if let Some(sy) = find_surface_y(chunk, lx, lz) {
            let ground = chunk.get_block_state(lx, sy, lz);
            if ground == grass_block && is_air(chunk.get_block_state(lx, sy + 1, lz)) {
                let plant = match rng.next_int_bounded(6) {
                    0 => dandelion,
                    1 => poppy,
                    _ => short_grass,
                };
                chunk.set_block_state_raw(lx, sy + 1, lz, plant);
            } else if ground == sand && biome == "minecraft:desert" && rng.next_int_bounded(6) == 0
            {
                let h = rng.next_int_between_inclusive(1, 3);
                for dy in 1..=h {
                    if is_air(chunk.get_block_state(lx, sy + dy, lz)) {
                        chunk.set_block_state_raw(lx, sy + dy, lz, cactus);
                    }
                }
            }
        }
    }
}

fn find_surface_y(chunk: &LevelChunk, lx: usize, lz: usize) -> Option<i32> {
    for y in (chunk.min_y + 1..chunk.min_y + chunk.height - 8).rev() {
        let st = chunk.get_block_state(lx, y, lz);
        if !is_air(st) {
            return Some(y);
        }
    }
    None
}

fn place_simple_tree(
    rng: &mut LegacyRandomSource,
    chunk: &mut LevelChunk,
    lx: usize,
    base_y: i32,
    lz: usize,
    log_name: &str,
    leaves_name: &str,
) {
    let Some(log) = default_state_by_name(log_name) else {
        return;
    };
    let Some(leaves) = default_state_by_name(leaves_name) else {
        return;
    };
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
}
