//! port: net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator @26.3
//!
//! Full parallel chunk generator bridging `lux-worldgen` (`NoiseWorldGenerator`) with `lux-game`
//! carvers, features, structures, and `LevelChunk`.

use std::sync::{Arc, OnceLock};

use indexmap::IndexMap;
use lux_worldgen::{BlockMaterialRole, DimensionKind, NoiseWorldGenerator};

use crate::world::level::block_state_props::{default_state_by_name, is_liquid_state};
use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::chunk::level_chunk_section::is_air_state;
use crate::world::level::levelgen::carver::{CarverTarget, carve_target};
use crate::world::level::levelgen::feature::{
    make_feature_rng, place_dimension_ores, place_post_ore_features,
};
use crate::world::level::levelgen::structure::place_structures_in_chunk;

struct RawChunkGrid<'a> {
    chunk_x: i32,
    chunk_z: i32,
    min_y: i32,
    height: usize,
    states: &'a mut [u16],
}

impl CarverTarget for RawChunkGrid<'_> {
    #[inline]
    fn chunk_x(&self) -> i32 {
        self.chunk_x
    }
    #[inline]
    fn chunk_z(&self) -> i32 {
        self.chunk_z
    }
    #[inline]
    fn min_y(&self) -> i32 {
        self.min_y
    }
    #[inline]
    fn height(&self) -> i32 {
        self.height as i32
    }
    #[inline]
    fn get_state(&self, lx: usize, y: i32, lz: usize) -> u16 {
        let iy = y - self.min_y;
        if lx >= 16 || lz >= 16 || iy < 0 || (iy as usize) >= self.height {
            return 0;
        }
        self.states[(lx * 16 + lz) * self.height + iy as usize]
    }
    #[inline]
    fn set_state(&mut self, lx: usize, y: i32, lz: usize, state: u16) {
        let iy = y - self.min_y;
        if lx < 16 && lz < 16 && iy >= 0 && (iy as usize) < self.height {
            self.states[(lx * 16 + lz) * self.height + iy as usize] = state;
        }
    }
}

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
            static BLOCKS_SCRATCH: std::cell::RefCell<(Vec<BlockMaterialRole>, Vec<u16>)> =
                const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
        }

        let mut feature_rng = make_feature_rng(self.noise_gen.seed, chunk.x, chunk.z);
        let primary_biome = BLOCKS_SCRATCH.with(|cell| {
            let mut scratch = cell.borrow_mut();
            let (blocks, raw_states) = &mut *scratch;
            let biome_cols = self
                .noise_gen
                .generate_chunk_base_cols_into(chunk.x, chunk.z, blocks);
            let base_min_y = self.noise_gen.settings.min_y;
            let base_height = self.noise_gen.settings.height as usize;
            let states = role_states();

            raw_states.resize(blocks.len(), 0);
            for (dst, &role) in raw_states.iter_mut().zip(blocks.iter()) {
                *dst = states[role as usize];
            }

            {
                let mut grid = RawChunkGrid {
                    chunk_x: chunk.x,
                    chunk_z: chunk.z,
                    min_y: base_min_y,
                    height: base_height,
                    states: raw_states,
                };
                carve_target(self.noise_gen.seed, self.noise_gen.dim, &mut grid);
                place_dimension_ores(&mut feature_rng, self.noise_gen.dim, &mut grid);
            }

            let mut biome_ids = [self.default_biome_id; 16];
            for (idx, &bname) in biome_cols.iter().enumerate() {
                biome_ids[idx] = biome_map
                    .get(bname)
                    .copied()
                    .unwrap_or(self.default_biome_id);
            }
            let shared_biomes: Option<Arc<[i32; 16]>> =
                if biome_ids.iter().all(|&b| b == biome_ids[0]) {
                    None
                } else {
                    Some(Arc::new(biome_ids))
                };

            let mut yzx_ids = [0i32; 4096];
            let sec_count = chunk.sections.len();
            for sec_idx in 0..sec_count {
                let sec_wy = chunk.min_y + (sec_idx as i32) * 16;
                let sec = chunk.section_mut(sec_idx);
                if let Some(shared) = &shared_biomes {
                    sec.fill_biomes_2d_shared(shared, self.biome_count);
                } else {
                    sec.fill_biomes_uniform(biome_ids[0], self.biome_count);
                }
                if sec_wy < base_min_y || sec_wy + 16 > base_min_y + base_height as i32 {
                    continue;
                }
                let iy0 = (sec_wy - base_min_y) as usize;
                let first = raw_states[iy0];
                let mut uniform = true;
                'check_uniform: for lx in 0..16 {
                    for lz in 0..16 {
                        let col_off = (lx * 16 + lz) * base_height + iy0;
                        if raw_states[col_off..col_off + 16]
                            .iter()
                            .any(|&st| st != first)
                        {
                            uniform = false;
                            break 'check_uniform;
                        }
                    }
                }
                if uniform {
                    if !is_air_state(first) {
                        sec.fill_blocks_uniform(first);
                        chunk.dirty = true;
                    }
                } else {
                    let mut palette_vals: Vec<u16> = Vec::with_capacity(8);
                    let mut non_empty = 0i16;
                    let mut fluids = 0i16;
                    for lx in 0..16 {
                        for lz in 0..16 {
                            let col_off = (lx * 16 + lz) * base_height + iy0;
                            let col_slice = &raw_states[col_off..col_off + 16];
                            for (ly, &st) in col_slice.iter().enumerate() {
                                let pid =
                                    if let Some(idx) = palette_vals.iter().position(|&v| v == st) {
                                        idx as i32
                                    } else {
                                        let next_id = palette_vals.len() as i32;
                                        palette_vals.push(st);
                                        next_id
                                    };
                                if !is_air_state(st) {
                                    non_empty += 1;
                                }
                                if is_liquid_state(st) {
                                    fluids += 1;
                                }
                                yzx_ids[(ly << 8) | (lz << 4) | lx] = pid;
                            }
                        }
                    }
                    if palette_vals.len() <= 256 {
                        sec.fill_blocks_paletted(palette_vals, &yzx_ids, non_empty, fluids);
                    } else {
                        for i in 0..4096 {
                            let st = raw_states[((i & 15) * 16 + ((i >> 4) & 15)) * base_height
                                + iy0
                                + ((i >> 8) & 15)];
                            sec.set_block_state(
                                (i & 15) as u32,
                                ((i >> 8) & 15) as u32,
                                ((i >> 4) & 15) as u32,
                                st,
                            );
                        }
                    }
                    if non_empty > 0 {
                        chunk.dirty = true;
                    }
                }
            }

            biome_cols[0]
        });

        place_post_ore_features(&mut feature_rng, self.noise_gen.dim, chunk, primary_biome);
        place_structures_in_chunk(self.noise_gen.seed, self.noise_gen.dim, chunk);
        chunk.recompute_heightmaps();
    }
}
