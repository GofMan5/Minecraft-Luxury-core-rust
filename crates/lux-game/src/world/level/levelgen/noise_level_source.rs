//! port: net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator @26.3
//!
//! Full parallel chunk generator bridging `lux-worldgen` (`NoiseWorldGenerator`) with `lux-game`
//! carvers, features, structures, and `LevelChunk`.

use std::sync::OnceLock;

use indexmap::IndexMap;
use lux_worldgen::{BlockMaterialRole, DimensionKind, NoiseWorldGenerator};

use crate::world::level::block_state_props::default_state_by_name;
use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::levelgen::carver::carve_chunk;
use crate::world::level::levelgen::feature::decorate_chunk;
use crate::world::level::levelgen::structure::place_structures_in_chunk;

static ROLE_STATES: OnceLock<[u16; 14]> = OnceLock::new();

#[inline]
fn role_states() -> &'static [u16; 14] {
    ROLE_STATES.get_or_init(|| {
        [
            default_state_by_name("minecraft:air").unwrap_or(0),
            default_state_by_name("minecraft:bedrock").unwrap_or(0),
            default_state_by_name("minecraft:stone").unwrap_or(0),
            default_state_by_name("minecraft:deepslate").unwrap_or(0),
            default_state_by_name("minecraft:water").unwrap_or(0),
            default_state_by_name("minecraft:lava").unwrap_or(0),
            default_state_by_name("minecraft:grass_block").unwrap_or(0),
            default_state_by_name("minecraft:dirt").unwrap_or(0),
            default_state_by_name("minecraft:sand").unwrap_or(0),
            default_state_by_name("minecraft:sandstone").unwrap_or(0),
            default_state_by_name("minecraft:snow_block").unwrap_or(0),
            default_state_by_name("minecraft:netherrack").unwrap_or(0),
            default_state_by_name("minecraft:soul_sand").unwrap_or(0),
            default_state_by_name("minecraft:end_stone").unwrap_or(0),
        ]
    })
}

pub struct NoiseLevelSource {
    pub noise_gen: NoiseWorldGenerator,
    pub default_biome_id: i32,
    pub biome_count: i32,
}

impl NoiseLevelSource {
    pub fn new(seed: i64, dim: DimensionKind, default_biome_id: i32, biome_count: i32) -> Self {
        Self {
            noise_gen: NoiseWorldGenerator::new(seed, dim),
            default_biome_id,
            biome_count,
        }
    }

    pub fn build_terrain(&self, chunk: &mut LevelChunk, biome_map: &IndexMap<String, i32>) {
        std::thread_local! {
            static BLOCKS_SCRATCH: std::cell::RefCell<Vec<BlockMaterialRole>> =
                const { std::cell::RefCell::new(Vec::new()) };
        }

        let primary_biome = BLOCKS_SCRATCH.with(|cell| {
            let mut blocks = cell.borrow_mut();
            let biome_cols =
                self.noise_gen
                    .generate_chunk_base_cols_into(chunk.x, chunk.z, &mut blocks);
            let base_min_y = self.noise_gen.settings.min_y;
            let base_height = self.noise_gen.settings.height as usize;
            let states = role_states();

            let mut biome_ids = [self.default_biome_id; 16];
            for (idx, &bname) in biome_cols.iter().enumerate() {
                biome_ids[idx] = biome_map
                    .get(bname)
                    .copied()
                    .unwrap_or(self.default_biome_id);
            }
            for (sec_idx, sec) in chunk.sections.iter_mut().enumerate() {
                sec.fill_biomes_2d(&biome_ids, self.biome_count);
                let sec_wy = chunk.min_y + (sec_idx as i32) * 16;
                if sec_wy < base_min_y || sec_wy + 16 > base_min_y + base_height as i32 {
                    continue;
                }
                let iy0 = (sec_wy - base_min_y) as usize;
                let first = blocks[iy0];
                let mut uniform = true;
                'check_uniform: for lx in 0..16 {
                    for lz in 0..16 {
                        let col_off = (lx * 16 + lz) * base_height + iy0;
                        if blocks[col_off..col_off + 16].iter().any(|&r| r != first) {
                            uniform = false;
                            break 'check_uniform;
                        }
                    }
                }
                if uniform {
                    if first != BlockMaterialRole::Air {
                        sec.fill_blocks_uniform(states[first as usize]);
                        chunk.dirty = true;
                    }
                } else {
                    for ly in 0..16 {
                        for lz in 0..16 {
                            for lx in 0..16 {
                                let role = blocks[(lx * 16 + lz) * base_height + iy0 + ly];
                                if role != BlockMaterialRole::Air {
                                    sec.set_block_state(
                                        lx as u32,
                                        ly as u32,
                                        lz as u32,
                                        states[role as usize],
                                    );
                                    chunk.dirty = true;
                                }
                            }
                        }
                    }
                }
            }

            biome_cols[0]
        });

        carve_chunk(self.noise_gen.seed, self.noise_gen.dim, chunk);
        decorate_chunk(
            self.noise_gen.seed,
            self.noise_gen.dim,
            chunk,
            primary_biome,
        );
        place_structures_in_chunk(self.noise_gen.seed, self.noise_gen.dim, chunk);
        chunk.recompute_heightmaps();
    }
}
