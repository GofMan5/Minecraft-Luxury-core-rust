//! port: net.minecraft.world.level.levelgen.flat.FlatLevelGeneratorSettings @26.3

use lux_data::blocks::BLOCKS;
use lux_data::builtin_registries::BLOCK;

use super::flat_layer_info::FlatLayerInfo;

#[derive(Debug, Clone)]
pub struct FlatLevelGeneratorSettings {
    pub layers: Vec<FlatLayerInfo>,
    pub biome_id: i32,
    pub biome_count: i32,
}

impl FlatLevelGeneratorSettings {
    /// Classic superflat: 1 bedrock, 2 dirt, 1 grass_block, biome `plains`.
    pub fn default_superflat(biome_id: i32, biome_count: i32) -> Self {
        let state = |name: &str| {
            let id = BLOCK.id(name).expect("block in builtin registry") as usize;
            BLOCKS[id].default_state as u16
        };
        Self {
            layers: vec![
                FlatLayerInfo::new(1, state("minecraft:bedrock")),
                FlatLayerInfo::new(2, state("minecraft:dirt")),
                FlatLayerInfo::new(1, state("minecraft:grass_block")),
            ],
            biome_id,
            biome_count,
        }
    }

    pub fn spawn_y(&self) -> f64 {
        let total: i32 = self.layers.iter().map(|l| l.height).sum();
        f64::from(-64 + total)
    }
}
