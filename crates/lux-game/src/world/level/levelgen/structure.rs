//! port: net.minecraft.world.level.levelgen.structure.Structure @26.3
//!
//! Deterministic structure placement (`RandomSpread` grid + `ConcentricRings` for Strongholds),
//! chunk-piece block generation with loot chests, and `/locate` query helpers.

use std::sync::{Arc, Mutex, OnceLock};

use lux_core::{BlockPos, ChunkPos};
use lux_jcompat::mth;
use lux_jcompat::random::{LegacyRandomSource, RandomSource};
use lux_nbt::{CompoundTag, Tag};
use lux_worldgen::{ClimatePoint, DimensionKind, NoiseWorldGenerator, pick_biome};

use crate::world::level::block_state_props::default_state_by_name;
use crate::world::level::chunk::level_chunk::LevelChunk;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StructureKind {
    Village,
    Stronghold,
    PillagerOutpost,
    Mineshaft,
    Monument,
    RuinedPortal,
    NetherFortress,
    BastionRemnant,
    EndCity,
    AncientCity,
}

impl StructureKind {
    pub fn parse(raw: &str) -> Option<Self> {
        let bare = raw.strip_prefix("minecraft:").unwrap_or(raw);
        match bare {
            "village" | "village_plains" | "village_desert" | "village_taiga"
            | "village_savanna" => Some(Self::Village),
            "stronghold" => Some(Self::Stronghold),
            "pillager_outpost" => Some(Self::PillagerOutpost),
            "mineshaft" => Some(Self::Mineshaft),
            "monument" => Some(Self::Monument),
            "ruined_portal" => Some(Self::RuinedPortal),
            "fortress" | "nether_fortress" => Some(Self::NetherFortress),
            "bastion_remnant" => Some(Self::BastionRemnant),
            "end_city" => Some(Self::EndCity),
            "ancient_city" => Some(Self::AncientCity),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Village => "minecraft:village",
            Self::Stronghold => "minecraft:stronghold",
            Self::PillagerOutpost => "minecraft:pillager_outpost",
            Self::Mineshaft => "minecraft:mineshaft",
            Self::Monument => "minecraft:monument",
            Self::RuinedPortal => "minecraft:ruined_portal",
            Self::NetherFortress => "minecraft:fortress",
            Self::BastionRemnant => "minecraft:bastion_remnant",
            Self::EndCity => "minecraft:end_city",
            Self::AncientCity => "minecraft:ancient_city",
        }
    }

    pub fn dimension(self) -> DimensionKind {
        match self {
            Self::NetherFortress | Self::BastionRemnant => DimensionKind::Nether,
            Self::EndCity => DimensionKind::End,
            _ => DimensionKind::Overworld,
        }
    }

    /// `(spacing, separation, salt)` matching Mojang RandomSpreadStructurePlacement.
    pub fn placement(self) -> (i32, i32, i64) {
        match self {
            Self::Village => (34, 8, 10_387_312),
            Self::PillagerOutpost => (32, 8, 165_745_296),
            Self::Mineshaft => (16, 4, 2_389_456),
            Self::Monument => (32, 5, 10_387_313),
            Self::RuinedPortal => (40, 15, 34_222_645),
            Self::NetherFortress => (27, 4, 30_084_232),
            Self::BastionRemnant => (27, 4, 30_084_233),
            Self::EndCity => (20, 11, 10_387_313),
            Self::AncientCity => (24, 8, 20_083_232),
            Self::Stronghold => (128, 16, 0),
        }
    }
}

pub fn structure_start_in_cell(seed: i64, kind: StructureKind, reg_x: i32, reg_z: i32) -> ChunkPos {
    let (spacing, separation, salt) = kind.placement();
    let spread = (spacing - separation).max(1);
    let rseed = seed
        .wrapping_add(i64::from(reg_x).wrapping_mul(341_873_128_712))
        .wrapping_add(i64::from(reg_z).wrapping_mul(132_897_987_541))
        .wrapping_add(salt);
    let mut rng = LegacyRandomSource::new(rseed);
    let ox = rng.next_int_bounded(spread);
    let oz = rng.next_int_bounded(spread);
    ChunkPos::new(reg_x * spacing + ox, reg_z * spacing + oz)
}

/// Generates deterministic stronghold ring positions (128 total across 8 concentric rings).
pub fn stronghold_chunks(seed: i64) -> Vec<ChunkPos> {
    let mut rng = LegacyRandomSource::new(seed);
    let mut angle = rng.next_double() * std::f64::consts::TAU;
    let mut out = Vec::with_capacity(128);
    let mut ring_size = 3;
    let mut ring_idx = 0;
    let mut placed_in_ring = 0;
    let base_dist = 32.0;

    for _ in 0..128 {
        let dist_chunks = (4.0 * base_dist + base_dist * f64::from(ring_idx) * 6.0)
            + (rng.next_double() - 0.5) * (base_dist * 2.5);
        let cx = mth::floor(mth::strict::cos(angle) * dist_chunks);
        let cz = mth::floor(mth::strict::sin(angle) * dist_chunks);
        out.push(ChunkPos::new(cx, cz));
        angle += std::f64::consts::TAU / f64::from(ring_size);
        placed_in_ring += 1;
        if placed_in_ring >= ring_size {
            ring_idx += 1;
            placed_in_ring = 0;
            ring_size += 2 * ring_size / (ring_idx + 1).max(1);
            ring_size = ring_size.min(128 - out.len() as i32);
            angle += rng.next_double() * std::f64::consts::TAU;
        }
    }
    out
}

pub fn locate_nearest_structure(
    seed: i64,
    kind: StructureKind,
    origin: BlockPos,
) -> Option<BlockPos> {
    if kind == StructureKind::Stronghold {
        let rings = stronghold_chunks(seed);
        return rings
            .into_iter()
            .map(|cp| BlockPos::new(cp.x * 16 + 4, 24, cp.z * 16 + 4))
            .min_by_key(|p| i64::from(p.x - origin.x).pow(2) + i64::from(p.z - origin.z).pow(2));
    }
    let (spacing, _, _) = kind.placement();
    let ocx = origin.x >> 4;
    let ocz = origin.z >> 4;
    let base_rx = ocx.div_euclid(spacing);
    let base_rz = ocz.div_euclid(spacing);
    let mut best: Option<(i64, BlockPos)> = None;
    for drx in -6..=6 {
        for drz in -6..=6 {
            let cp = structure_start_in_cell(seed, kind, base_rx + drx, base_rz + drz);
            let bp = BlockPos::new(
                cp.x * 16 + 8,
                match kind {
                    StructureKind::AncientCity => -50,
                    StructureKind::Mineshaft => 16,
                    _ => 64,
                },
                cp.z * 16 + 8,
            );
            let d2 = i64::from(bp.x - origin.x).pow(2) + i64::from(bp.z - origin.z).pow(2);
            if best.is_none_or(|(bd, _)| d2 < bd) {
                best = Some((d2, bp));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn cached_worldgen(seed: i64, dim: DimensionKind) -> Arc<NoiseWorldGenerator> {
    type Entry = (i64, DimensionKind, Arc<NoiseWorldGenerator>);
    static CACHE: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = lock.lock().expect("worldgen cache poisoned");
    if let Some((_, _, g)) = guard.iter().find(|(s, d, _)| *s == seed && *d == dim) {
        return Arc::clone(g);
    }
    let worldgen = Arc::new(NoiseWorldGenerator::new(seed, dim));
    if guard.len() >= 8 {
        guard.remove(0);
    }
    guard.push((seed, dim, Arc::clone(&worldgen)));
    worldgen
}

pub fn locate_nearest_biome(
    seed: i64,
    dim: DimensionKind,
    target_biome: &str,
    origin: BlockPos,
    radius: i32,
) -> Option<BlockPos> {
    let worldgen = cached_worldgen(seed, dim);
    let step = 32;
    let mut best: Option<(i64, BlockPos)> = None;
    let max_steps = (radius / step).clamp(1, 100);
    for dx in -max_steps..=max_steps {
        for dz in -max_steps..=max_steps {
            let wx = origin.x + dx * step;
            let wz = origin.z + dz * step;
            let d2 = i64::from(wx - origin.x).pow(2) + i64::from(wz - origin.z).pow(2);
            if d2 > i64::from(radius) * i64::from(radius) {
                continue;
            }
            let pt = ClimatePoint::sample(&worldgen.router, wx >> 2, 16, wz >> 2);
            let b = pick_biome(dim, pt, wx, wz);
            if b == target_biome && best.is_none_or(|(bd, _)| d2 < bd) {
                best = Some((d2, BlockPos::new(wx, 64, wz)));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Stamps deterministic structure pieces (village houses, ruined portals, ancient pillars)
/// when `chunk` contains a structure start.
pub fn place_structures_in_chunk(seed: i64, dim: DimensionKind, chunk: &mut LevelChunk) {
    let cp = ChunkPos::new(chunk.x, chunk.z);
    for kind in [
        StructureKind::Village,
        StructureKind::PillagerOutpost,
        StructureKind::RuinedPortal,
        StructureKind::NetherFortress,
        StructureKind::EndCity,
    ] {
        if kind.dimension() != dim {
            continue;
        }
        let (spacing, _, _) = kind.placement();
        let rx = cp.x.div_euclid(spacing);
        let rz = cp.z.div_euclid(spacing);
        if structure_start_in_cell(seed, kind, rx, rz) != cp {
            continue;
        }
        match kind {
            StructureKind::Village => build_village_cottage(chunk),
            StructureKind::PillagerOutpost => build_watchtower(chunk),
            StructureKind::RuinedPortal => build_ruined_portal(chunk),
            StructureKind::NetherFortress => build_nether_bridge(chunk),
            StructureKind::EndCity => build_end_tower(chunk),
            _ => {}
        }
    }
}

fn build_village_cottage(chunk: &mut LevelChunk) {
    let planks = default_state_by_name("minecraft:oak_planks").unwrap_or(1);
    let cobble = default_state_by_name("minecraft:cobblestone").unwrap_or(1);
    let log = default_state_by_name("minecraft:oak_log").unwrap_or(1);
    let chest = default_state_by_name("minecraft:chest").unwrap_or(1);
    let bell = default_state_by_name("minecraft:bell").unwrap_or(1);
    let y0 = find_chunk_center_y(chunk, 8, 8).unwrap_or(64);
    for x in 4..=11 {
        for z in 4..=11 {
            chunk.set_block_state_raw(x, y0, z, cobble);
            let wall = x == 4 || x == 11 || z == 4 || z == 11;
            for dy in 1..=4 {
                if wall {
                    let st = if (x == 4 || x == 11) && (z == 4 || z == 11) {
                        log
                    } else {
                        planks
                    };
                    chunk.set_block_state_raw(x, y0 + dy, z, st);
                }
            }
            chunk.set_block_state_raw(x, y0 + 5, z, planks);
        }
    }
    chunk.set_block_state_raw(6, y0 + 1, 6, chest);
    attach_loot_chest(
        chunk,
        6,
        y0 + 1,
        6,
        "minecraft:chests/village/village_plains_house",
    );
    chunk.set_block_state_raw(3, y0 + 1, 8, bell);
}

fn build_watchtower(chunk: &mut LevelChunk) {
    let cobble = default_state_by_name("minecraft:cobblestone").unwrap_or(1);
    let dark_oak = default_state_by_name("minecraft:dark_oak_planks").unwrap_or(1);
    let chest = default_state_by_name("minecraft:chest").unwrap_or(1);
    let y0 = find_chunk_center_y(chunk, 8, 8).unwrap_or(64);
    for dy in 0..=10 {
        for x in 5..=10 {
            for z in 5..=10 {
                if x == 5 || x == 10 || z == 5 || z == 10 || dy == 0 || dy == 10 {
                    chunk.set_block_state_raw(
                        x,
                        y0 + dy,
                        z,
                        if dy < 4 { cobble } else { dark_oak },
                    );
                }
            }
        }
    }
    chunk.set_block_state_raw(7, y0 + 1, 7, chest);
    attach_loot_chest(chunk, 7, y0 + 1, 7, "minecraft:chests/pillager_outpost");
}

fn build_ruined_portal(chunk: &mut LevelChunk) {
    let obsidian = default_state_by_name("minecraft:obsidian").unwrap_or(1);
    let crying = default_state_by_name("minecraft:crying_obsidian").unwrap_or(obsidian);
    let netherrack = default_state_by_name("minecraft:netherrack").unwrap_or(1);
    let y0 = find_chunk_center_y(chunk, 8, 8).unwrap_or(64);
    for x in 6..=9 {
        chunk.set_block_state_raw(x, y0, 7, netherrack);
        chunk.set_block_state_raw(x, y0 + 1, 8, obsidian);
    }
    for dy in 2..=5 {
        chunk.set_block_state_raw(6, y0 + dy, 8, if dy == 4 { crying } else { obsidian });
        chunk.set_block_state_raw(9, y0 + dy, 8, obsidian);
    }
}

fn build_nether_bridge(chunk: &mut LevelChunk) {
    let brick = default_state_by_name("minecraft:nether_bricks").unwrap_or(1);
    for x in 5..=10 {
        for z in 0..16 {
            chunk.set_block_state_raw(x, 60, z, brick);
            if x == 5 || x == 10 {
                chunk.set_block_state_raw(x, 61, z, brick);
            }
        }
    }
}

fn build_end_tower(chunk: &mut LevelChunk) {
    let purpur = default_state_by_name("minecraft:purpur_block").unwrap_or(1);
    let end_bricks = default_state_by_name("minecraft:end_stone_bricks").unwrap_or(1);
    let chest = default_state_by_name("minecraft:chest").unwrap_or(1);
    let y0 = find_chunk_center_y(chunk, 8, 8).unwrap_or(60);
    for dy in 0..=12 {
        for x in 6..=9 {
            for z in 6..=9 {
                chunk.set_block_state_raw(
                    x,
                    y0 + dy,
                    z,
                    if dy % 3 == 0 { end_bricks } else { purpur },
                );
            }
        }
    }
    chunk.set_block_state_raw(7, y0 + 13, 7, chest);
    attach_loot_chest(chunk, 7, y0 + 13, 7, "minecraft:chests/end_city_treasure");
}

fn find_chunk_center_y(chunk: &LevelChunk, lx: usize, lz: usize) -> Option<i32> {
    let air = default_state_by_name("minecraft:air").unwrap_or(0);
    let min_allowed = chunk.min_y + 1;
    let max_allowed = chunk.min_y + chunk.height - 17;
    for (sec_idx, sec) in chunk.sections.iter().enumerate().rev() {
        if sec.has_only_air() {
            continue;
        }
        let sec_base_y = chunk.min_y + (sec_idx as i32) * 16;
        let top_ly = (max_allowed - sec_base_y).min(15);
        let bot_ly = (min_allowed - sec_base_y).max(0);
        if top_ly < bot_ly {
            continue;
        }
        for ly in (bot_ly..=top_ly).rev() {
            if sec.get_block_state(lx as u32, ly as u32, lz as u32) != air {
                return Some(sec_base_y + ly);
            }
        }
    }
    None
}

fn attach_loot_chest(chunk: &mut LevelChunk, lx: usize, y: i32, lz: usize, loot_table: &str) {
    let mut tag = CompoundTag::new();
    tag.insert("id", Tag::String(loot_table_owner_id()));
    tag.insert("x", Tag::Int(chunk.x * 16 + lx as i32));
    tag.insert("y", Tag::Int(y));
    tag.insert("z", Tag::Int(chunk.z * 16 + lz as i32));
    tag.insert("LootTable", Tag::String(loot_table.to_string().into()));
    tag.insert("LootTableSeed", Tag::Long(1));
    chunk.upsert_block_entity(tag);
}

fn loot_table_owner_id() -> lux_jcompat::JavaString {
    "minecraft:chest".into()
}
