//! port: net.minecraft.server.level.ServerLevel#tickChunk @26.3
//!
//! Deterministic per-region random chunk ticks (`grass_block` decay, crops growth, farmland
//! moisture, ice melting).

use lux_core::BlockPos;
use lux_jcompat::random::{LegacyRandomSource, RandomSource};

use crate::world::level::block_state_props::{
    block_behaviour, block_name, default_state_by_name, get_state_property, is_random_ticking,
    with_state_property,
};
use crate::world::level::chunk::level_chunk::LevelChunk;

#[derive(Debug, Clone, Copy)]
pub struct RandomTickChange {
    pub pos: BlockPos,
    pub new_state: u16,
}

/// Executes `random_tick_speed` (vanilla default 3) random ticks per non-air section in `chunk`.
pub fn tick_chunk_random(
    chunk: &LevelChunk,
    seed: i64,
    random_tick_speed: u32,
) -> Vec<RandomTickChange> {
    if random_tick_speed == 0 {
        return Vec::new();
    }
    let mut rng = LegacyRandomSource::new(
        seed ^ (i64::from(chunk.x).wrapping_mul(341873128712))
            ^ (i64::from(chunk.z).wrapping_mul(132897987541)),
    );
    let mut changes = Vec::new();
    let max_y = chunk.min_y + chunk.height - 1;

    for (sec_idx, sec) in chunk.sections.iter().enumerate() {
        if sec.has_only_air() || !sec.any_block_state_matches(is_random_ticking) {
            continue;
        }
        let base_y = chunk.min_y + (sec_idx as i32) * 16;
        for _ in 0..random_tick_speed {
            let r = rng.next_int_bounded(4096) as usize;
            let lx = r & 15;
            let lz = (r >> 4) & 15;
            let ly = (r >> 8) & 15;
            let wy = base_y + ly as i32;
            let state = sec.get_block_state(lx as u32, ly as u32, lz as u32);
            if !is_random_ticking(state) {
                continue;
            }
            let wx = (chunk.x << 4) + lx as i32;
            let wz = (chunk.z << 4) + lz as i32;
            let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
            match bare {
                "grass_block" => {
                    if wy < max_y {
                        let above = chunk.get_block_state(lx, wy + 1, lz);
                        if block_behaviour(above).solid_blocking
                            && let Some(dirt) = default_state_by_name("minecraft:dirt")
                        {
                            changes.push(RandomTickChange {
                                pos: BlockPos::new(wx, wy, wz),
                                new_state: dirt,
                            });
                        }
                    }
                }
                "ice" => {
                    if chunk.light.get_block(chunk.min_y, lx, wy, lz) > 11
                        && let Some(water) = default_state_by_name("minecraft:water")
                    {
                        changes.push(RandomTickChange {
                            pos: BlockPos::new(wx, wy, wz),
                            new_state: water,
                        });
                    }
                }
                "wheat" | "carrots" | "potatoes" | "beetroots" => {
                    if let Some(age_s) = get_state_property(state, "age")
                        && let Ok(age) = age_s.parse::<u8>()
                    {
                        let max_age = if bare == "beetroots" { 3 } else { 7 };
                        if age < max_age
                            && chunk.light.get_sky(chunk.min_y, lx, wy, lz) >= 9
                            && let Some(next) =
                                with_state_property(state, "age", &(age + 1).to_string())
                        {
                            changes.push(RandomTickChange {
                                pos: BlockPos::new(wx, wy, wz),
                                new_state: next,
                            });
                        }
                    }
                }
                "farmland" => {
                    if let Some(moist_s) = get_state_property(state, "moisture")
                        && let Ok(m) = moist_s.parse::<u8>()
                        && m > 0
                        && let Some(next) =
                            with_state_property(state, "moisture", &(m - 1).to_string())
                    {
                        changes.push(RandomTickChange {
                            pos: BlockPos::new(wx, wy, wz),
                            new_state: next,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    changes
}
