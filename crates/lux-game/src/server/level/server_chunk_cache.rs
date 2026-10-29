//! port: net.minecraft.server.level.ServerChunkCache @26.3

use crate::world::level::chunk::level_chunk::LevelChunk;

#[derive(Debug, Default)]
pub struct ServerChunkCache {}

impl ServerChunkCache {
    // port: net.minecraft.server.level.ServerChunkCache#getChunk h=f6bbd42a
    pub fn get_chunk(&mut self, _x: i32, _z: i32) -> &LevelChunk {
        crate::todo_port!("ServerChunkCache#getChunk")
    }
}
