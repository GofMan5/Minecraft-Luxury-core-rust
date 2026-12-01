//! port: net.minecraft.server.network.PlayerChunkSender @26.3

use std::sync::Arc;

use lux_core::ChunkPos;
use lux_jcompat::{LongOpenHashSet, mth};
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{ChunkBatchFinished, ChunkBatchStart, ForgetLevelChunk};

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;
use crate::server::network::connection::ConnRef;

const MIN_CHUNKS_PER_TICK: f32 = 0.01;
const MAX_CHUNKS_PER_TICK: f32 = 64.0;
const START_CHUNKS_PER_TICK: f32 = 9.0;
const MAX_UNACKED_BATCHES: i32 = 10;

/// Flow-controlled per-player chunk batch sender (`04-chunks.md` §10.3).
#[derive(Debug)]
pub struct PlayerChunkSender {
    pending: LongOpenHashSet,
    sent: LongOpenHashSet,
    desired_chunks_per_tick: f32,
    batch_quota: f32,
    unacknowledged_batches: i32,
    max_unacknowledged_batches: i32,
}

impl Default for PlayerChunkSender {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerChunkSender {
    pub fn new() -> Self {
        Self {
            pending: LongOpenHashSet::new(),
            sent: LongOpenHashSet::new(),
            desired_chunks_per_tick: START_CHUNKS_PER_TICK,
            batch_quota: 0.0,
            unacknowledged_batches: 0,
            max_unacknowledged_batches: 1,
        }
    }

    pub fn mark_chunk_pending(&mut self, pos: ChunkPos) {
        let key = pos.as_long();
        if !self.sent.contains(&key) {
            self.pending.insert(key);
        }
    }

    // port: net.minecraft.server.network.PlayerChunkSender#dropChunk h=9ec92d55
    pub fn drop_chunk(&mut self, conn: &ConnRef, pos: ChunkPos, player_alive: bool) {
        let key = pos.as_long();
        if self.pending.remove(&key) {
            return;
        }
        if self.sent.remove(&key)
            && player_alive
            && let Ok(frame) = PreparedFrame::new(&ForgetLevelChunk { pos })
        {
            conn.send(frame);
        }
    }

    pub fn has_sent_chunk(&self, pos: ChunkPos) -> bool {
        self.sent.contains(&pos.as_long())
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn sent_count(&self) -> usize {
        self.sent.len()
    }

    // port: net.minecraft.server.network.PlayerChunkSender#onChunkBatchReceivedByClient h=99b792e6
    pub fn on_chunk_batch_received_by_client(&mut self, desired_chunks_per_tick: f32) {
        self.unacknowledged_batches = (self.unacknowledged_batches - 1).max(0);
        self.desired_chunks_per_tick = if desired_chunks_per_tick.is_nan() {
            MIN_CHUNKS_PER_TICK
        } else {
            desired_chunks_per_tick.clamp(MIN_CHUNKS_PER_TICK, MAX_CHUNKS_PER_TICK)
        };
        if self.unacknowledged_batches == 0 {
            self.batch_quota = 1.0;
        }
        self.max_unacknowledged_batches = MAX_UNACKED_BATCHES;
    }

    /// Schedules missing pending chunks onto `pool` and sends up to `floor(batch_quota)` ready
    /// chunks nearest to `player_chunk` inside `chunk_batch_start`/`chunk_batch_finished`.
    pub fn send_next_chunks(
        &mut self,
        conn: &ConnRef,
        player_chunk: ChunkPos,
        chunks: &Arc<ShardedChunkStore>,
        pool: &ComputePool,
    ) {
        if self.pending.is_empty() {
            return;
        }

        let mut pending_positions: Vec<ChunkPos> =
            self.pending.iter().map(|&k| ChunkPos::unpack(k)).collect();
        // When ComputePool has background workers (Regional), schedule all pending chunks
        // asynchronously off the tick thread. In Sequential mode (`worker_count == 0`), defer
        // synchronous inline builds until a batch slot is open and build only up to `limit`
        // nearest chunks so tick 0 does not stall generating the entire view square at once.
        if pool.worker_count() > 0 {
            chunks.ensure_scheduled(&pending_positions, pool);
        }

        if self.unacknowledged_batches >= self.max_unacknowledged_batches {
            return;
        }

        let max_cap = 1.0f32.max(self.desired_chunks_per_tick);
        self.batch_quota = (self.batch_quota + self.desired_chunks_per_tick).min(max_cap);
        if self.batch_quota < 1.0 {
            return;
        }

        let limit = mth::floor(f64::from(self.batch_quota)) as usize;
        if limit == 0 {
            return;
        }

        if pool.worker_count() == 0 {
            pending_positions
                .sort_by_key(|pos| (player_chunk.distance_squared(*pos), pos.x, pos.z));
            let batch_slice = &pending_positions[..pending_positions.len().min(limit)];
            chunks.ensure_scheduled(batch_slice, pool);
        }

        let mut ready: Vec<(
            i32,
            ChunkPos,
            Arc<crate::runtime::chunk_store::PreparedChunk>,
        )> = Vec::new();
        for pos in pending_positions {
            if let Some(chunk) = chunks.get_ready(pos) {
                ready.push((player_chunk.distance_squared(pos), pos, chunk));
            }
        }
        if ready.is_empty() {
            return;
        }

        ready.sort_by_key(|(dist, pos, _)| (*dist, pos.x, pos.z));
        if ready.len() > limit {
            ready.truncate(limit);
        }

        let count = ready.len() as i32;
        self.unacknowledged_batches += 1;
        if let Ok(start) = PreparedFrame::new(&ChunkBatchStart) {
            conn.send(start);
        }
        for (_, pos, prepared) in ready {
            let key = pos.as_long();
            self.pending.remove(&key);
            self.sent.insert(key);
            conn.send(prepared.packet_frame.clone());
        }
        if let Ok(fin) = PreparedFrame::new(&ChunkBatchFinished { batch_size: count }) {
            conn.send(fin);
        }
        self.batch_quota -= count as f32;
    }
}
