//! port: net.minecraft.server.level.ServerChunkCache @26.3

use std::sync::Arc;

use lux_core::ChunkPos;

use crate::runtime::chunk_store::{PreparedChunk, ShardedChunkStore};

#[derive(Clone)]
pub struct ServerChunkCache {
    pub store: Arc<ShardedChunkStore>,
}

impl std::fmt::Debug for ServerChunkCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerChunkCache")
            .field("cached_chunks", &self.store.count_ready())
            .finish()
    }
}

impl ServerChunkCache {
    pub fn new(store: Arc<ShardedChunkStore>) -> Self {
        Self { store }
    }

    pub fn get_chunk(&self, x: i32, z: i32) -> Arc<PreparedChunk> {
        self.store.get_or_build_sync(ChunkPos::new(x, z))
    }
}
