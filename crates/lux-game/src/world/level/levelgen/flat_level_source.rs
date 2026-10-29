//! port: net.minecraft.world.level.levelgen.FlatLevelSource @26.3

use crate::world::level::chunk::level_chunk::LevelChunk;

#[derive(Debug, Default)]
pub struct FlatLevelSource {}

impl FlatLevelSource {
    // port: net.minecraft.world.level.levelgen.FlatLevelSource#buildTerrain h=a3ca7b9e
    pub fn build_terrain(&self, _chunk: &mut LevelChunk) {
        crate::todo_port!("FlatLevelSource#buildTerrain")
    }
}
