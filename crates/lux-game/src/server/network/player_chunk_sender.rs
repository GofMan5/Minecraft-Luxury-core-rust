//! port: net.minecraft.server.network.PlayerChunkSender @26.3

use std::sync::{Arc, OnceLock};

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

#[inline]
fn batch_start_frame() -> Option<&'static PreparedFrame> {
    static START: OnceLock<Option<PreparedFrame>> = OnceLock::new();
    START
        .get_or_init(|| PreparedFrame::new(&ChunkBatchStart).ok())
        .as_ref()
}

#[inline]
fn batch_finished_frame(count: i32) -> Option<PreparedFrame> {
    static FINISHED: OnceLock<Box<[OnceLock<PreparedFrame>]>> = OnceLock::new();
    if !(0..=64).contains(&count) {
        return PreparedFrame::new(&ChunkBatchFinished { batch_size: count }).ok();
    }
    let table = FINISHED.get_or_init(|| {
        (0..=64)
            .map(|_| OnceLock::new())
            .collect::<Vec<_>>()
            .into_boxed_slice()
    });
    let frame = table[count as usize].get_or_init(|| {
        PreparedFrame::new(&ChunkBatchFinished { batch_size: count })
            .expect("ChunkBatchFinished encode")
    });
    Some(frame.clone())
}

/// Flow-controlled per-player chunk batch sender (`04-chunks.md` §10.3).
#[derive(Debug)]
pub struct PlayerChunkSender {
    pending: LongOpenHashSet,
    scheduled: LongOpenHashSet,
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
            scheduled: LongOpenHashSet::new(),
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
        self.scheduled.remove(&key);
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

    pub fn mark_chunk_sent(&mut self, pos: ChunkPos) {
        let key = pos.as_long();
        self.pending.remove(&key);
        self.scheduled.remove(&key);
        self.sent.insert(key);
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.scheduled.clear();
        self.sent.clear();
        self.desired_chunks_per_tick = START_CHUNKS_PER_TICK;
        self.batch_quota = 0.0;
        self.unacknowledged_batches = 0;
        self.max_unacknowledged_batches = 1;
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

        let can_send = self.unacknowledged_batches < self.max_unacknowledged_batches;
        let max_cap = 1.0f32.max(self.desired_chunks_per_tick);
        let limit_hint = mth::floor(f64::from(max_cap)) as usize;
        let prefetch_cap = (limit_hint * 2).clamp(32, 64);

        if !can_send && (pool.worker_count() == 0 || self.scheduled.len() >= prefetch_cap) {
            return;
        }

        let mut pending_positions: Vec<ChunkPos> =
            self.pending.iter().map(|&k| ChunkPos::unpack(k)).collect();
        pending_positions
            .sort_unstable_by_key(|pos| (player_chunk.distance_squared(*pos), pos.x, pos.z));

        // In Regional mode, schedule a bounded nearest-first window onto ComputePool so jumping
        // across chunks doesn't flood off-tick workers with unused outer-ring generation jobs.
        if pool.worker_count() > 0 && self.scheduled.len() < prefetch_cap {
            let mut room = prefetch_cap - self.scheduled.len();
            let mut newly_scheduled = Vec::new();
            for &pos in &pending_positions {
                let key = pos.as_long();
                if !self.scheduled.contains(&key) {
                    self.scheduled.insert(key);
                    newly_scheduled.push(pos);
                    room -= 1;
                    if room == 0 {
                        break;
                    }
                }
            }
            if !newly_scheduled.is_empty() {
                chunks.ensure_scheduled(&newly_scheduled, pool);
            }
        }

        if !can_send {
            return;
        }

        self.batch_quota = (self.batch_quota + self.desired_chunks_per_tick).min(max_cap);
        if self.batch_quota < 1.0 {
            return;
        }

        let limit = mth::floor(f64::from(self.batch_quota)) as usize;
        if limit == 0 {
            return;
        }

        if pool.worker_count() == 0 {
            let batch_slice = &pending_positions[..pending_positions.len().min(limit)];
            chunks.ensure_scheduled(batch_slice, pool);
        }

        let mut ready: Vec<(ChunkPos, Arc<crate::runtime::chunk_store::PreparedChunk>)> =
            Vec::with_capacity(limit);
        for pos in pending_positions {
            if let Some(chunk) = chunks.get_ready(pos) {
                ready.push((pos, chunk));
                if ready.len() >= limit {
                    break;
                }
            }
        }
        if ready.is_empty() {
            return;
        }

        let precompress = chunks.precompress_chunks();
        let compression_threshold = chunks.compression_threshold();
        let count = ready.len() as i32;
        self.unacknowledged_batches += 1;
        if let Some(start) = batch_start_frame() {
            conn.send(start.clone());
        }
        for (pos, prepared) in ready {
            let key = pos.as_long();
            self.pending.remove(&key);
            self.scheduled.remove(&key);
            self.sent.insert(key);
            conn.send(
                prepared
                    .frame_with_threshold(precompress, compression_threshold)
                    .clone(),
            );
        }
        if let Some(fin) = batch_finished_frame(count) {
            conn.send(fin);
        }
        self.batch_quota -= count as f32;
    }
}
