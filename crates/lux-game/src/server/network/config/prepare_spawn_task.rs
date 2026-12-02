//! port: net.minecraft.server.network.config.PrepareSpawnTask @26.3

use std::sync::Arc;

use lux_core::ChunkPos;

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;

pub const PREPARE_CHUNK_RADIUS: i32 = 3;
const PREPARE_DIAMETER: usize = (PREPARE_CHUNK_RADIUS as usize) * 2 + 1;
const PREPARE_CHUNK_COUNT: usize = PREPARE_DIAMETER * PREPARE_DIAMETER;

#[derive(Debug)]
pub struct PrepareSpawnTask {
    pub spawn_chunk: ChunkPos,
    scheduled: bool,
    checked_idx: usize,
}

impl PrepareSpawnTask {
    pub fn new(spawn_chunk: ChunkPos) -> Self {
        Self {
            spawn_chunk,
            scheduled: false,
            checked_idx: 0,
        }
    }

    #[inline]
    fn chunk_at(&self, idx: usize) -> ChunkPos {
        let dx = (idx / PREPARE_DIAMETER) as i32 - PREPARE_CHUNK_RADIUS;
        let dz = (idx % PREPARE_DIAMETER) as i32 - PREPARE_CHUNK_RADIUS;
        ChunkPos::new(self.spawn_chunk.x + dx, self.spawn_chunk.z + dz)
    }

    pub fn poll_ready(&mut self, chunks: &Arc<ShardedChunkStore>, pool: &ComputePool) -> bool {
        if !self.scheduled {
            let mut positions = [ChunkPos::ZERO; PREPARE_CHUNK_COUNT];
            for (i, slot) in positions.iter_mut().enumerate() {
                *slot = self.chunk_at(i);
            }
            chunks.ensure_scheduled(&positions, pool);
            self.scheduled = true;
        }
        while self.checked_idx < PREPARE_CHUNK_COUNT {
            if !chunks.is_ready(self.chunk_at(self.checked_idx)) {
                return false;
            }
            self.checked_idx += 1;
        }
        // Final verification in case an earlier chunk was unloaded before join completed.
        for i in 0..PREPARE_CHUNK_COUNT {
            let pos = self.chunk_at(i);
            if !chunks.is_ready(pos) {
                self.checked_idx = i;
                chunks.ensure_scheduled(&[pos], pool);
                return false;
            }
        }
        true
    }
}
