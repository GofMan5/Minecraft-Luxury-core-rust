//! port: net.minecraft.world.level.levelgen.FlatLevelSource @26.3

use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::levelgen::flat::flat_level_generator_settings::FlatLevelGeneratorSettings;

#[derive(Debug, Clone)]
pub struct FlatLevelSource {
    settings: FlatLevelGeneratorSettings,
}

impl Default for FlatLevelSource {
    fn default() -> Self {
        Self::new(FlatLevelGeneratorSettings::default_superflat(41, 67))
    }
}

impl FlatLevelSource {
    pub fn new(settings: FlatLevelGeneratorSettings) -> Self {
        Self { settings }
    }

    pub fn biome_id(&self) -> i32 {
        self.settings.biome_id
    }

    pub fn biome_count(&self) -> i32 {
        self.settings.biome_count
    }

    pub fn spawn_y(&self) -> f64 {
        self.settings.spawn_y()
    }

    // port: net.minecraft.world.level.levelgen.FlatLevelSource#buildTerrain h=a3ca7b9e
    pub fn build_terrain(&self, chunk: &mut LevelChunk) {
        let mut y = chunk.min_y;
        for layer in &self.settings.layers {
            for _ in 0..layer.height {
                if y >= chunk.min_y && y < chunk.min_y + chunk.height {
                    for z in 0..16 {
                        for x in 0..16 {
                            chunk.set_block_state(x, y, z, layer.block_state);
                        }
                    }
                }
                y += 1;
            }
        }
    }
}
