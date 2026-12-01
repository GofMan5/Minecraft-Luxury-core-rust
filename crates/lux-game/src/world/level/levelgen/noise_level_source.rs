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
        let base = self.noise_gen.generate_chunk_base_cols(chunk.x, chunk.z);
        let states = role_states();

        let mut biome_ids = [self.default_biome_id; 16];
        for (idx, &bname) in base.biome_cols.iter().enumerate() {
            biome_ids[idx] = biome_map
                .get(bname)
                .copied()
                .unwrap_or(self.default_biome_id);
        }
        for sec in &mut chunk.sections {
            sec.fill_biomes_2d(&biome_ids, self.biome_count);
        }

        let max_iy = base.height.min(chunk.height as usize);
        for lx in 0..16 {
            for lz in 0..16 {
                let col_base = (lx * 16 + lz) * base.height;
                for iy in 0..max_iy {
                    let wy = base.min_y + iy as i32;
                    if wy < chunk.min_y || wy >= chunk.min_y + chunk.height {
                        continue;
                    }
                    let role = base.blocks[col_base + iy];
                    if role != BlockMaterialRole::Air {
                        chunk.set_block_state_raw(lx, wy, lz, states[role as usize]);
                    }
                }
            }
        }

        let primary_biome = base.biome_cols[0];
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
