//! port: net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator @26.3
//!
//! Full parallel chunk generator bridging `lux-worldgen` (`NoiseWorldGenerator`) with `lux-game`
//! carvers, features, structures, and `LevelChunk`.

use indexmap::IndexMap;
use lux_worldgen::{BlockMaterialRole, DimensionKind, NoiseWorldGenerator};

use crate::world::level::block_state_props::default_state_by_name;
use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::levelgen::carver::carve_chunk;
use crate::world::level::levelgen::feature::decorate_chunk;
use crate::world::level::levelgen::structure::place_structures_in_chunk;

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
        let base = self.noise_gen.generate_chunk_base(chunk.x, chunk.z);
        let state_of = |role: BlockMaterialRole| -> u16 {
            let name = match role {
                BlockMaterialRole::Air => "minecraft:air",
                BlockMaterialRole::Bedrock => "minecraft:bedrock",
                BlockMaterialRole::Stone => "minecraft:stone",
                BlockMaterialRole::Deepslate => "minecraft:deepslate",
                BlockMaterialRole::Water => "minecraft:water",
                BlockMaterialRole::Lava => "minecraft:lava",
                BlockMaterialRole::GrassBlock => "minecraft:grass_block",
                BlockMaterialRole::Dirt => "minecraft:dirt",
                BlockMaterialRole::Sand => "minecraft:sand",
                BlockMaterialRole::Sandstone => "minecraft:sandstone",
                BlockMaterialRole::SnowBlock => "minecraft:snow_block",
                BlockMaterialRole::Netherrack => "minecraft:netherrack",
                BlockMaterialRole::SoulSand => "minecraft:soul_sand",
                BlockMaterialRole::EndStone => "minecraft:end_stone",
            };
            default_state_by_name(name).unwrap_or(0)
        };

        let sec_count = chunk.sections.len();
        let q_h = base.height / 4;
        for qx in 0..4usize {
            for qz in 0..4usize {
                let bname = base.biomes[(qx * 4 + qz) * q_h];
                let bid = biome_map
                    .get(bname)
                    .copied()
                    .unwrap_or(self.default_biome_id);
                for sec_idx in 0..sec_count {
                    for qy in 0..4u32 {
                        chunk.sections[sec_idx].set_biome(qx as u32, qy, qz as u32, bid);
                    }
                }
            }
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
                        chunk.set_block_state(lx, wy, lz, state_of(role));
                    }
                }
            }
        }

        let primary_biome = base.biomes.first().copied().unwrap_or("minecraft:plains");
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
