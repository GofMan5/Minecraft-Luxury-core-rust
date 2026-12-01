//! port: net.minecraft.server.network.config.PrepareSpawnTask @26.3

use std::sync::Arc;

use lux_core::ChunkPos;

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;

pub const PREPARE_CHUNK_RADIUS: i32 = 3;

#[derive(Debug)]
pub struct PrepareSpawnTask {
    pub spawn_chunk: ChunkPos,
    scheduled: bool,
}

impl PrepareSpawnTask {
    pub fn new(spawn_chunk: ChunkPos) -> Self {
        Self {
            spawn_chunk,
            scheduled: false,
        }
    }

    pub fn poll_ready(&mut self, chunks: &Arc<ShardedChunkStore>, pool: &ComputePool) -> bool {
        let mut positions = Vec::with_capacity(49);
        for dx in -PREPARE_CHUNK_RADIUS..=PREPARE_CHUNK_RADIUS {
            for dz in -PREPARE_CHUNK_RADIUS..=PREPARE_CHUNK_RADIUS {
                positions.push(ChunkPos::new(
                    self.spawn_chunk.x + dx,
                    self.spawn_chunk.z + dz,
                ));
            }
        }
        if !self.scheduled {
            chunks.ensure_scheduled(&positions, pool);
            self.scheduled = true;
        }
        positions.iter().all(|&p| chunks.is_ready(p))
    }
}
