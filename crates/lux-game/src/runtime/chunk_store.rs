//! 64-shard concurrent chunk cache (`ShardedChunkStore`) with off-tick parallel generation,
//! Anvil `.mca` persistence, chunk ticket lifecycle, and region-aware incremental lighting.

use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

use indexmap::IndexMap;
use lux_core::{BlockPos, ChunkPos};
use lux_jcompat::{LongOpenHashMap, LongOpenHashSet};
use lux_protocol::frame::PreparedFrame;
use lux_worldgen::DimensionKind;

use crate::runtime::compute_pool::ComputePool;
use crate::server::level::distance_manager::DistanceManager;
use crate::world::item::crafting::RecipeBook;
use crate::world::level::block::block_entities::{
    BlockEntityDataModel, tag_needs_be_tick_at_state,
};

pub type ChunkEntityTickOutcome = (
    Vec<(BlockPos, u16)>,
    Vec<ChunkLightUpdate>,
    Vec<BlockPos>,
    Vec<BlockPos>,
);
use crate::world::level::block::random_tick::tick_chunk_random;
use crate::world::level::block_state_props::block_behaviour;
use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::chunk::storage::chunk_serializer::{
    deserialize_chunk_with_bounds, serialize_chunk,
};
use crate::world::level::chunk::storage::region_file::RegionFileStorage;
use crate::world::level::levelgen::flat_level_source::FlatLevelSource;
use crate::world::level::levelgen::noise_level_source::NoiseLevelSource;
use crate::world::level::lighting::threaded_level_light_engine::{
    ChunkLightUpdate, MultiChunkLightWorkspace, clone_chunk_for_relight, init_chunk_light,
};

const SHARDS: usize = 256;
const LIGHT_STRIPES: usize = 64;

#[repr(align(64))]
struct CacheAligned<T>(T);

impl<T> Deref for CacheAligned<T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for CacheAligned<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// A loaded/generated chunk together with an on-demand cached `level_chunk_with_light` wire frame.
pub struct PreparedChunk {
    pub chunk: Arc<LevelChunk>,
    dirty: AtomicBool,
    packet_frame: OnceLock<PreparedFrame>,
}

impl Clone for PreparedChunk {
    fn clone(&self) -> Self {
        let next = OnceLock::new();
        if let Some(f) = self.packet_frame.get() {
            let _ = next.set(f.clone());
        }
        Self {
            chunk: Arc::clone(&self.chunk),
            dirty: AtomicBool::new(self.dirty.load(Ordering::Acquire)),
            packet_frame: next,
        }
    }
}

impl PreparedChunk {
    /// Builds `PreparedChunk` without serializing or Zlib-compressing the wire chunk packet yet.
    /// Used by in-tick block mutations where connected viewers only receive deltas/light updates.
    #[inline]
    pub fn lazy(chunk: LevelChunk) -> Arc<Self> {
        let dirty = chunk.dirty;
        Arc::new(Self {
            chunk: Arc::new(chunk),
            dirty: AtomicBool::new(dirty),
            packet_frame: OnceLock::new(),
        })
    }

    #[inline]
    pub fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    #[inline]
    pub fn clear_dirty(&self) {
        self.dirty.store(false, Ordering::Release);
    }

    #[inline]
    pub fn has_frame(&self) -> bool {
        self.packet_frame.get().is_some()
    }

    /// Returns the cached `level_chunk_with_light` wire frame, building (and compactly Zlib
    /// compressing when `precompress` is enabled) lazily on first request.
    #[inline]
    pub fn frame(&self, precompress: bool) -> &PreparedFrame {
        self.frame_with_threshold(precompress, Some(256))
    }

    /// Returns the cached `level_chunk_with_light` wire frame using explicit `compression_threshold`.
    #[inline]
    pub fn frame_with_threshold(
        &self,
        precompress: bool,
        compression_threshold: Option<u32>,
    ) -> &PreparedFrame {
        self.packet_frame.get_or_init(|| {
            let pkt = self.chunk.to_packet();
            if precompress {
                PreparedFrame::new_compact_fast(&pkt, compression_threshold)
                    .expect("chunk packet encode")
            } else {
                PreparedFrame::new(&pkt).expect("chunk packet encode")
            }
        })
    }
}

/// Vertical chunk height and skylight properties for a dimension's chunk store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DimensionBounds {
    pub min_y: i32,
    pub height: i32,
    pub has_skylight: bool,
}

impl DimensionBounds {
    pub const OVERWORLD: Self = Self {
        min_y: -64,
        height: 384,
        has_skylight: true,
    };
    pub const THE_NETHER: Self = Self {
        min_y: 0,
        height: 256,
        has_skylight: false,
    };
    pub const THE_END: Self = Self {
        min_y: 0,
        height: 256,
        has_skylight: true,
    };

    #[inline]
    pub fn from_dimension_kind(kind: DimensionKind) -> Self {
        match kind {
            DimensionKind::Overworld => Self::OVERWORLD,
            DimensionKind::Nether => Self::THE_NETHER,
            DimensionKind::End => Self::THE_END,
        }
    }
}

struct GeneratingSlot {
    done: Mutex<bool>,
    cv: Condvar,
}

impl GeneratingSlot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            done: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    fn finish(&self) {
        let mut done = self.done.lock().expect("chunk gen waiter poisoned");
        *done = true;
        self.cv.notify_all();
    }

    fn wait(&self) {
        let mut done = self.done.lock().expect("chunk gen waiter poisoned");
        while !*done {
            done = self.cv.wait(done).expect("chunk gen waiter poisoned");
        }
    }
}

struct GeneratingGuard<'a> {
    store: &'a ShardedChunkStore,
    key: i64,
    slot: &'a Arc<GeneratingSlot>,
    committed: bool,
}

impl Drop for GeneratingGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let mut shard = self.store.shards[ShardedChunkStore::shard_idx(self.key)]
                .write()
                .expect("chunk shard poisoned");
            if let Some(ChunkSlot::Generating(cur)) = shard.get(&self.key)
                && Arc::ptr_eq(cur, self.slot)
            {
                shard.remove(&self.key);
            }
        }
        self.slot.finish();
    }
}

enum ChunkSlot {
    Generating(Arc<GeneratingSlot>),
    Ready(Arc<PreparedChunk>),
}

/// Thread-safe sharded chunk store shared across all regions and off-tick compute workers.
pub struct ShardedChunkStore {
    shards: Vec<CacheAligned<RwLock<LongOpenHashMap<ChunkSlot>>>>,
    generator: Arc<FlatLevelSource>,
    noise_generator: Option<Arc<NoiseLevelSource>>,
    pub bounds: DimensionBounds,
    precompress_chunks: bool,
    compression_threshold: AtomicI32,
    pub storage: Option<Arc<RegionFileStorage>>,
    pub biome_names: Vec<String>,
    biome_map: IndexMap<String, i32>,
    distance_shards: Vec<CacheAligned<Mutex<DistanceManager>>>,
    light_mutexes: Vec<CacheAligned<Mutex<()>>>,
}

impl ShardedChunkStore {
    pub fn new(generator: Arc<FlatLevelSource>, precompress_chunks: bool) -> Self {
        Self::new_with_storage(generator, precompress_chunks, None, Vec::new())
    }

    pub fn new_with_storage(
        generator: Arc<FlatLevelSource>,
        precompress_chunks: bool,
        storage: Option<Arc<RegionFileStorage>>,
        biome_names: Vec<String>,
    ) -> Self {
        Self::new_inner(generator, None, precompress_chunks, storage, biome_names)
    }

    pub fn new_noise(
        noise_generator: Arc<NoiseLevelSource>,
        precompress_chunks: bool,
        storage: Option<Arc<RegionFileStorage>>,
        biome_names: Vec<String>,
    ) -> Self {
        let flat = Arc::new(FlatLevelSource::default());
        Self::new_inner(
            flat,
            Some(noise_generator),
            precompress_chunks,
            storage,
            biome_names,
        )
    }

    fn new_inner(
        generator: Arc<FlatLevelSource>,
        noise_generator: Option<Arc<NoiseLevelSource>>,
        precompress_chunks: bool,
        storage: Option<Arc<RegionFileStorage>>,
        biome_names: Vec<String>,
    ) -> Self {
        let mut shards = Vec::with_capacity(SHARDS);
        let mut distance_shards = Vec::with_capacity(SHARDS);
        for _ in 0..SHARDS {
            shards.push(CacheAligned(RwLock::new(LongOpenHashMap::new())));
            distance_shards.push(CacheAligned(Mutex::new(DistanceManager::new())));
        }
        let mut light_mutexes = Vec::with_capacity(LIGHT_STRIPES);
        for _ in 0..LIGHT_STRIPES {
            light_mutexes.push(CacheAligned(Mutex::new(())));
        }
        let mut biome_map = IndexMap::with_capacity(biome_names.len());
        for (idx, name) in biome_names.iter().enumerate() {
            biome_map.insert(name.clone(), idx as i32);
        }
        let bounds = noise_generator
            .as_ref()
            .map(|ng| DimensionBounds::from_dimension_kind(ng.noise_gen.dim))
            .unwrap_or(DimensionBounds::OVERWORLD);
        Self {
            shards,
            generator,
            noise_generator,
            bounds,
            precompress_chunks,
            compression_threshold: AtomicI32::new(256),
            storage,
            biome_names,
            biome_map,
            distance_shards,
            light_mutexes,
        }
    }

    #[inline]
    pub fn set_network_compression_threshold(&self, threshold: i32) {
        self.compression_threshold
            .store(threshold, Ordering::Release);
    }

    #[inline]
    pub fn compression_threshold(&self) -> Option<u32> {
        let thr = self.compression_threshold.load(Ordering::Acquire);
        if thr >= 0 { Some(thr as u32) } else { None }
    }

    #[inline]
    fn shard_idx(packed_pos: i64) -> usize {
        ((packed_pos as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize & (SHARDS - 1)
    }

    #[inline]
    fn light_stripe_idx(cx: i32, cz: i32) -> usize {
        let sx = (cx >> 2) as u64;
        let sz = (cz >> 2) as u64;
        (sx.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ sz.wrapping_mul(0x517C_C1B7_2722_0A95)) as usize
            & (LIGHT_STRIPES - 1)
    }

    fn lock_light_neighborhood(&self, center: ChunkPos) -> Vec<std::sync::MutexGuard<'_, ()>> {
        let mut stripes = [0usize; 4];
        let mut count = 0usize;
        for dz in [-1i32, 1i32] {
            for dx in [-1i32, 1i32] {
                let s = Self::light_stripe_idx(center.x + dx, center.z + dz);
                if !stripes[..count].contains(&s) {
                    stripes[count] = s;
                    count += 1;
                }
            }
        }
        stripes[..count].sort_unstable();
        let mut guards = Vec::with_capacity(count);
        for &s in &stripes[..count] {
            guards.push(self.light_mutexes[s].lock().expect("light mutex poisoned"));
        }
        guards
    }

    #[inline]
    pub fn precompress_chunks(&self) -> bool {
        self.precompress_chunks
    }

    fn package_chunk(&self, chunk: LevelChunk) -> Arc<PreparedChunk> {
        let prepared = PreparedChunk::lazy(chunk);
        let _ =
            prepared.frame_with_threshold(self.precompress_chunks, self.compression_threshold());
        prepared
    }

    pub fn get_ready(&self, pos: ChunkPos) -> Option<Arc<PreparedChunk>> {
        let key = pos.as_long();
        let shard = self.shards[Self::shard_idx(key)]
            .read()
            .expect("chunk shard poisoned");
        match shard.get(&key) {
            Some(ChunkSlot::Ready(c)) => Some(Arc::clone(c)),
            _ => None,
        }
    }

    pub fn get_sky_light(&self, pos: BlockPos) -> u8 {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let Some(pc) = self.get_ready(cp) else {
            return 15;
        };
        let lx = pos.x.rem_euclid(16) as usize;
        let lz = pos.z.rem_euclid(16) as usize;
        pc.chunk.light.get_sky(pc.chunk.min_y, lx, pos.y, lz)
    }

    pub fn get_block_light(&self, pos: BlockPos) -> u8 {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let Some(pc) = self.get_ready(cp) else {
            return 0;
        };
        let lx = pos.x.rem_euclid(16) as usize;
        let lz = pos.z.rem_euclid(16) as usize;
        pc.chunk.light.get_block(pc.chunk.min_y, lx, pos.y, lz)
    }

    pub fn is_ready(&self, pos: ChunkPos) -> bool {
        self.get_ready(pos).is_some()
    }

    #[inline]
    pub fn is_generating(&self, pos: ChunkPos) -> bool {
        let key = pos.as_long();
        let shard = self.shards[Self::shard_idx(key)]
            .read()
            .expect("chunk shard poisoned");
        matches!(shard.get(&key), Some(ChunkSlot::Generating(_)))
    }

    #[inline]
    pub fn has_noise_generator(&self) -> bool {
        self.noise_generator.is_some()
    }

    /// Generates or loads `pos` synchronously if missing, deduplicating concurrent builds for
    /// the same chunk and never overwriting already-mutated `Ready` chunks.
    pub fn get_or_build_sync(&self, pos: ChunkPos) -> Arc<PreparedChunk> {
        if let Some(ready) = self.get_ready(pos) {
            return ready;
        }
        let key = pos.as_long();
        let idx = Self::shard_idx(key);
        loop {
            enum Action {
                Ready(Arc<PreparedChunk>),
                Wait(Arc<GeneratingSlot>),
                Build(Arc<GeneratingSlot>),
            }

            let action = {
                let mut shard = self.shards[idx].write().expect("chunk shard poisoned");
                match shard.get(&key) {
                    Some(ChunkSlot::Ready(c)) => Action::Ready(Arc::clone(c)),
                    Some(ChunkSlot::Generating(slot)) => Action::Wait(Arc::clone(slot)),
                    None => {
                        let slot = GeneratingSlot::new();
                        shard.insert(key, ChunkSlot::Generating(Arc::clone(&slot)));
                        Action::Build(slot)
                    }
                }
            };

            match action {
                Action::Ready(c) => return c,
                Action::Wait(slot) => {
                    slot.wait();
                }
                Action::Build(slot) => {
                    let mut guard = GeneratingGuard {
                        store: self,
                        key,
                        slot: &slot,
                        committed: false,
                    };
                    let prepared = self.build_one_inner(pos, false);
                    let mut shard = self.shards[idx].write().expect("chunk shard poisoned");
                    let out = if matches!(shard.get(&key), Some(ChunkSlot::Ready(_))) {
                        if let Some(ChunkSlot::Ready(existing)) = shard.get(&key) {
                            Arc::clone(existing)
                        } else {
                            prepared
                        }
                    } else {
                        shard.insert(key, ChunkSlot::Ready(Arc::clone(&prepared)));
                        prepared
                    };
                    guard.committed = true;
                    return out;
                }
            }
        }
    }

    /// Schedules missing chunks onto `pool` so loading/generation, lighting, serialization and
    /// compression run across all CPU cores off the region tick thread.
    pub fn ensure_scheduled(self: &Arc<Self>, positions: &[ChunkPos], pool: &ComputePool) {
        let mut to_build = Vec::new();
        let mut seen = LongOpenHashSet::new();
        for &pos in positions {
            let key = pos.as_long();
            if !seen.insert(key) {
                continue;
            }
            let idx = Self::shard_idx(key);
            {
                let shard = self.shards[idx].read().expect("chunk shard poisoned");
                if shard.contains_key(&key) {
                    continue;
                }
            }
            let mut shard = self.shards[idx].write().expect("chunk shard poisoned");
            if !shard.contains_key(&key) {
                let slot = GeneratingSlot::new();
                shard.insert(key, ChunkSlot::Generating(Arc::clone(&slot)));
                to_build.push((pos, key, slot));
            }
        }

        if to_build.is_empty() {
            return;
        }

        let jobs = to_build.into_iter().map(|(pos, key, slot)| {
            let store = Arc::clone(self);
            move || {
                let mut guard = GeneratingGuard {
                    store: &store,
                    key,
                    slot: &slot,
                    committed: false,
                };
                let prepared = store.build_one_inner(pos, true);
                let mut shard = store.shards[Self::shard_idx(key)]
                    .write()
                    .expect("chunk shard poisoned");
                if let Some(ChunkSlot::Generating(cur)) = shard.get(&key)
                    && Arc::ptr_eq(cur, &slot)
                {
                    shard.insert(key, ChunkSlot::Ready(prepared));
                }
                guard.committed = true;
            }
        });
        pool.spawn_batch(jobs);
    }

    /// Sets `new_state` at `pos` (in `pos`'s owning chunk) and runs multi-chunk incremental sky +
    /// block light propagation across the 3×3 neighborhood, updating cached chunks and returning
    /// light update packets for every affected chunk (potentially spanning adjacent regions).
    pub fn set_block_and_relight(&self, pos: BlockPos, new_state: u16) -> Vec<ChunkLightUpdate> {
        let center = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let lx = pos.x.rem_euclid(16) as usize;
        let lz = pos.z.rem_euclid(16) as usize;

        // Fast path: when old and new states share identical lighting properties, mutate only
        // the center chunk under its single shard lock without cloning neighbors or running BFS.
        let center_pc = self.get_or_build_sync(center);
        let old_state = center_pc.chunk.get_block_state(lx, pos.y, lz);
        if old_state == new_state {
            return Vec::new();
        }
        let light_same = crate::world::level::block_state_props::light_emission(old_state)
            == crate::world::level::block_state_props::light_emission(new_state)
            && crate::world::level::block_state_props::light_dampening(old_state)
                == crate::world::level::block_state_props::light_dampening(new_state)
            && crate::world::level::block_state_props::can_occlude(old_state)
                == crate::world::level::block_state_props::can_occlude(new_state);
        if light_same {
            let key = center.as_long();
            let _stripe = self.light_mutexes[Self::light_stripe_idx(center.x, center.z)]
                .lock()
                .expect("light mutex poisoned");
            let mut shard = self.shards[Self::shard_idx(key)]
                .write()
                .expect("chunk shard poisoned");
            let cur_chunk = match shard.get(&key) {
                Some(ChunkSlot::Ready(pc)) => &pc.chunk,
                _ => &center_pc.chunk,
            };
            let cur_old = cur_chunk.get_block_state(lx, pos.y, lz);
            if cur_old == new_state {
                return Vec::new();
            }
            let cur_light_same = crate::world::level::block_state_props::light_emission(cur_old)
                == crate::world::level::block_state_props::light_emission(new_state)
                && crate::world::level::block_state_props::light_dampening(cur_old)
                    == crate::world::level::block_state_props::light_dampening(new_state)
                && crate::world::level::block_state_props::can_occlude(cur_old)
                    == crate::world::level::block_state_props::can_occlude(new_state);
            if cur_light_same {
                let mut next = (**cur_chunk).clone();
                next.set_block_state(lx, pos.y, lz, new_state);
                next.dirty = true;
                shard.insert(key, ChunkSlot::Ready(PreparedChunk::lazy(next)));
                return Vec::new();
            }
        }

        let _lg = self.lock_light_neighborhood(center);
        let center_chunk = self.get_or_build_sync(center);
        let mut map = IndexMap::new();
        map.insert(center, clone_chunk_for_relight(&center_chunk.chunk));

        for dz in -1..=1 {
            for dx in -1..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let np = ChunkPos::new(center.x + dx, center.z + dz);
                if let Some(ready) = self.get_ready(np) {
                    map.insert(np, clone_chunk_for_relight(&ready.chunk));
                }
            }
        }

        if let Some(c) = map.get_mut(&center) {
            c.set_block_state(lx, pos.y, lz, new_state);
            c.dirty = true;
        }

        let mut ws = MultiChunkLightWorkspace::from_chunks(map);
        let modified = ws.relight_at(pos, new_state);

        let mut updates = Vec::with_capacity(modified.len());
        let mut to_commit = Vec::new();
        for &cp in &modified {
            if let Some(mut chunk) = ws.chunks.swap_remove(&cp) {
                chunk.dirty = true;
                updates.push(ChunkLightUpdate {
                    chunk_pos: cp,
                    light_data: chunk.light.to_light_data(),
                });
                to_commit.push((cp, PreparedChunk::lazy(chunk)));
            }
        }
        // Always commit center chunk even if light levels happened to stay unchanged (block state changed)
        if let Some(chunk) = ws.chunks.swap_remove(&center) {
            to_commit.push((center, PreparedChunk::lazy(chunk)));
        }

        for (cp, prepared) in to_commit {
            let key = cp.as_long();
            let mut shard = self.shards[Self::shard_idx(key)]
                .write()
                .expect("chunk shard poisoned");
            shard.insert(key, ChunkSlot::Ready(prepared));
        }
        updates
    }

    pub fn set_blocks_batch(&self, edits: &[(BlockPos, u16)]) {
        let mut by_chunk: IndexMap<ChunkPos, Vec<(BlockPos, u16)>> = IndexMap::new();
        for &(pos, st) in edits {
            by_chunk
                .entry(ChunkPos::new(pos.x >> 4, pos.z >> 4))
                .or_default()
                .push((pos, st));
        }
        for (cp, list) in by_chunk {
            let _stripe = self.light_mutexes[Self::light_stripe_idx(cp.x, cp.z)]
                .lock()
                .expect("light mutex poisoned");
            let ready = self.get_or_build_sync(cp);
            let mut next = (*ready.chunk).clone();
            for (pos, st) in list {
                next.set_block_state(
                    pos.x.rem_euclid(16) as usize,
                    pos.y,
                    pos.z.rem_euclid(16) as usize,
                    st,
                );
            }
            next.dirty = true;
            init_chunk_light(&mut next);
            let prepared = PreparedChunk::lazy(next);
            let key = cp.as_long();
            let mut shard = self.shards[Self::shard_idx(key)]
                .write()
                .expect("chunk shard poisoned");
            shard.insert(key, ChunkSlot::Ready(prepared));
        }
    }

    pub fn get_block_state_at(&self, pos: BlockPos) -> u16 {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let ready = self.get_or_build_sync(cp);
        ready.chunk.get_block_state(
            pos.x.rem_euclid(16) as usize,
            pos.y,
            pos.z.rem_euclid(16) as usize,
        )
    }

    pub fn get_block_entity_model(&self, pos: BlockPos) -> Option<BlockEntityDataModel> {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let ready = self.get_ready(cp)?;
        ready
            .chunk
            .block_entity_at(pos)
            .and_then(BlockEntityDataModel::from_anvil_nbt)
    }

    pub fn put_block_entity_model(&self, model: &BlockEntityDataModel) {
        let pos = model.pos();
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let key = cp.as_long();
        let _stripe = self.light_mutexes[Self::light_stripe_idx(cp.x, cp.z)]
            .lock()
            .expect("light mutex poisoned");
        let mut shard = self.shards[Self::shard_idx(key)]
            .write()
            .expect("chunk shard poisoned");
        if let Some(ChunkSlot::Ready(cur)) = shard.get(&key) {
            let mut next = (*cur.chunk).clone();
            next.upsert_block_entity(model.to_anvil_nbt());
            next.dirty = true;
            let prepared = PreparedChunk::lazy(next);
            shard.insert(key, ChunkSlot::Ready(prepared));
        }
    }

    /// Atomically updates `pos` to `new_state` (creating or removing block entities as appropriate),
    /// incrementally relights the 3×3 neighborhood across region borders, and returns the previous
    /// state, removed block entity (if any), newly attached block entity NBT (if any), and affected
    /// `ChunkLightUpdate`s.
    pub fn apply_block_transaction(
        &self,
        pos: BlockPos,
        new_state: u16,
    ) -> (
        u16,
        Option<BlockEntityDataModel>,
        Option<BlockEntityDataModel>,
        Vec<ChunkLightUpdate>,
    ) {
        self.apply_block_transaction_with_be(pos, new_state, None)
    }

    pub fn apply_block_transaction_with_be(
        &self,
        pos: BlockPos,
        new_state: u16,
        custom_be: Option<BlockEntityDataModel>,
    ) -> (
        u16,
        Option<BlockEntityDataModel>,
        Option<BlockEntityDataModel>,
        Vec<ChunkLightUpdate>,
    ) {
        let center = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let lx = pos.x.rem_euclid(16) as usize;
        let lz = pos.z.rem_euclid(16) as usize;
        let center_pc = self.get_or_build_sync(center);
        let probe_old = center_pc.chunk.get_block_state(lx, pos.y, lz);
        let light_same = crate::world::level::block_state_props::light_emission(probe_old)
            == crate::world::level::block_state_props::light_emission(new_state)
            && crate::world::level::block_state_props::light_dampening(probe_old)
                == crate::world::level::block_state_props::light_dampening(new_state)
            && crate::world::level::block_state_props::can_occlude(probe_old)
                == crate::world::level::block_state_props::can_occlude(new_state);
        if light_same {
            let key = center.as_long();
            let _stripe = self.light_mutexes[Self::light_stripe_idx(center.x, center.z)]
                .lock()
                .expect("light mutex poisoned");
            let mut shard = self.shards[Self::shard_idx(key)]
                .write()
                .expect("chunk shard poisoned");
            let cur_chunk = match shard.get(&key) {
                Some(ChunkSlot::Ready(pc)) => &pc.chunk,
                _ => &center_pc.chunk,
            };
            let cur_old = cur_chunk.get_block_state(lx, pos.y, lz);
            let cur_light_same = crate::world::level::block_state_props::light_emission(cur_old)
                == crate::world::level::block_state_props::light_emission(new_state)
                && crate::world::level::block_state_props::light_dampening(cur_old)
                    == crate::world::level::block_state_props::light_dampening(new_state)
                && crate::world::level::block_state_props::can_occlude(cur_old)
                    == crate::world::level::block_state_props::can_occlude(new_state);
            if cur_light_same {
                let mut next = (**cur_chunk).clone();
                let old_state = next.set_block_state(lx, pos.y, lz, new_state);
                let mut removed_be = None;
                let mut added_be = None;
                if let Some(model) = custom_be {
                    removed_be = next
                        .remove_block_entity(pos)
                        .and_then(|tag| BlockEntityDataModel::from_anvil_nbt(&tag));
                    next.upsert_block_entity(model.to_anvil_nbt());
                    added_be = Some(model);
                } else {
                    let existing_reg = next
                        .block_entity_at(pos)
                        .and_then(BlockEntityDataModel::from_anvil_nbt)
                        .map(|m| m.registry_id());
                    let desired = BlockEntityDataModel::default_for_block(new_state, pos);
                    let desired_reg = desired.as_ref().map(BlockEntityDataModel::registry_id);
                    if !(existing_reg.is_some() && existing_reg == desired_reg) {
                        if old_state != new_state {
                            removed_be = next
                                .remove_block_entity(pos)
                                .and_then(|tag| BlockEntityDataModel::from_anvil_nbt(&tag));
                        }
                        if let Some(model) = desired {
                            next.upsert_block_entity(model.to_anvil_nbt());
                            added_be = Some(model);
                        }
                    }
                }
                next.dirty = true;
                shard.insert(key, ChunkSlot::Ready(PreparedChunk::lazy(next)));
                return (old_state, removed_be, added_be, Vec::new());
            }
        }

        let _lg = self.lock_light_neighborhood(center);
        let center_chunk = self.get_or_build_sync(center);
        let mut map = IndexMap::new();
        map.insert(center, clone_chunk_for_relight(&center_chunk.chunk));

        for dz in -1..=1 {
            for dx in -1..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let np = ChunkPos::new(center.x + dx, center.z + dz);
                if let Some(ready) = self.get_ready(np) {
                    map.insert(np, clone_chunk_for_relight(&ready.chunk));
                }
            }
        }

        let mut old_state = 0u16;
        let mut removed_be = None;
        let mut added_be = None;
        if let Some(c) = map.get_mut(&center) {
            old_state = c.set_block_state(lx, pos.y, lz, new_state);
            if let Some(model) = custom_be {
                removed_be = c
                    .remove_block_entity(pos)
                    .and_then(|tag| BlockEntityDataModel::from_anvil_nbt(&tag));
                c.upsert_block_entity(model.to_anvil_nbt());
                added_be = Some(model);
            } else {
                let existing_reg = c
                    .block_entity_at(pos)
                    .and_then(BlockEntityDataModel::from_anvil_nbt)
                    .map(|m| m.registry_id());
                let desired = BlockEntityDataModel::default_for_block(new_state, pos);
                let desired_reg = desired.as_ref().map(BlockEntityDataModel::registry_id);
                if !(existing_reg.is_some() && existing_reg == desired_reg) {
                    if old_state != new_state {
                        removed_be = c
                            .remove_block_entity(pos)
                            .and_then(|tag| BlockEntityDataModel::from_anvil_nbt(&tag));
                    }
                    if let Some(model) = desired {
                        c.upsert_block_entity(model.to_anvil_nbt());
                        added_be = Some(model);
                    }
                }
            }
            c.dirty = true;
        }

        let mut ws = MultiChunkLightWorkspace::from_chunks(map);
        let modified = ws.relight_at(pos, new_state);

        let mut updates = Vec::with_capacity(modified.len());
        let mut to_commit = Vec::new();
        for &cp in &modified {
            if let Some(mut chunk) = ws.chunks.swap_remove(&cp) {
                chunk.dirty = true;
                updates.push(ChunkLightUpdate {
                    chunk_pos: cp,
                    light_data: chunk.light.to_light_data(),
                });
                to_commit.push((cp, PreparedChunk::lazy(chunk)));
            }
        }
        if let Some(chunk) = ws.chunks.swap_remove(&center) {
            to_commit.push((center, PreparedChunk::lazy(chunk)));
        }

        for (cp, prepared) in to_commit {
            let key = cp.as_long();
            let mut shard = self.shards[Self::shard_idx(key)]
                .write()
                .expect("chunk shard poisoned");
            shard.insert(key, ChunkSlot::Ready(prepared));
        }
        (old_state, removed_be, added_be, updates)
    }

    /// Applies many block updates cleanly in a single chunk pass (used by `/fill` and `/clone`),
    /// recomputing column light on touched chunks and returning changed `(BlockPos, u16)` + light.
    pub fn apply_block_batch(
        &self,
        edits: &[(BlockPos, u16, Option<lux_nbt::CompoundTag>)],
    ) -> (Vec<(BlockPos, u16)>, Vec<ChunkLightUpdate>) {
        let mut by_chunk: IndexMap<ChunkPos, Vec<(BlockPos, u16, Option<lux_nbt::CompoundTag>)>> =
            IndexMap::new();
        let max_y = self.bounds.min_y + self.bounds.height;
        for &(pos, st, ref be) in edits {
            if pos.y < self.bounds.min_y || pos.y >= max_y {
                continue;
            }
            let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
            by_chunk.entry(cp).or_default().push((pos, st, be.clone()));
        }

        let mut changed = Vec::new();
        let mut light_updates = Vec::new();
        for (cp, list) in by_chunk {
            let _stripe = self.light_mutexes[Self::light_stripe_idx(cp.x, cp.z)]
                .lock()
                .expect("light mutex poisoned");
            let ready = self.get_or_build_sync(cp);
            let mut chunk = clone_chunk_for_relight(&ready.chunk);
            let mut any_change = false;
            for (pos, st, be_opt) in list {
                let lx = pos.x.rem_euclid(16) as usize;
                let lz = pos.z.rem_euclid(16) as usize;
                let old = chunk.set_block_state(lx, pos.y, lz, st);
                if old != st {
                    any_change = true;
                    changed.push((pos, st));
                }
                chunk.remove_block_entity(pos);
                if let Some(tag) = be_opt {
                    let mut c = tag;
                    c.insert("x", lux_nbt::Tag::Int(pos.x));
                    c.insert("y", lux_nbt::Tag::Int(pos.y));
                    c.insert("z", lux_nbt::Tag::Int(pos.z));
                    chunk.upsert_block_entity(c);
                } else if let Some(model) = BlockEntityDataModel::default_for_block(st, pos) {
                    chunk.upsert_block_entity(model.to_anvil_nbt());
                }
            }
            if any_change {
                init_chunk_light(&mut chunk);
                chunk.dirty = true;
                light_updates.push(ChunkLightUpdate {
                    chunk_pos: cp,
                    light_data: chunk.light.to_light_data(),
                });
                let prepared = PreparedChunk::lazy(chunk);
                let key = cp.as_long();
                let mut shard = self.shards[Self::shard_idx(key)]
                    .write()
                    .expect("chunk shard poisoned");
                shard.insert(key, ChunkSlot::Ready(prepared));
            }
        }
        (changed, light_updates)
    }

    /// Runs random block ticks + furnace block-entity smelting ticks for one chunk owned by the
    /// calling region, returning changed `(BlockPos, new_state)`, affected `ChunkLightUpdate`s, and
    /// ticked furnace positions whose menu UI data should refresh.
    pub fn tick_chunk_blocks_and_entities(
        &self,
        cp: ChunkPos,
        seed: i64,
        random_tick_speed: u32,
        recipes: &RecipeBook,
    ) -> (Vec<(BlockPos, u16)>, Vec<ChunkLightUpdate>, Vec<BlockPos>) {
        let (changed, lights, furnaces, _) =
            self.tick_chunk_blocks_and_entities_with_hoppers(cp, seed, random_tick_speed, recipes);
        (changed, lights, furnaces)
    }

    pub fn tick_chunk_blocks_and_entities_with_hoppers(
        &self,
        cp: ChunkPos,
        seed: i64,
        random_tick_speed: u32,
        recipes: &RecipeBook,
    ) -> ChunkEntityTickOutcome {
        let Some(ready) = self.get_ready(cp) else {
            return (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        };
        let random_changes = tick_chunk_random(&ready.chunk, seed, random_tick_speed);
        let mut has_tickable_be = false;
        let mut hopper_positions = Vec::new();
        for tag in &ready.chunk.block_entities {
            if !has_tickable_be {
                let cur_state = if let (
                    Some(lux_nbt::Tag::Int(x)),
                    Some(lux_nbt::Tag::Int(y)),
                    Some(lux_nbt::Tag::Int(z)),
                ) = (tag.get("x"), tag.get("y"), tag.get("z"))
                {
                    Some(ready.chunk.get_block_state(
                        x.rem_euclid(16) as usize,
                        *y,
                        z.rem_euclid(16) as usize,
                    ))
                } else {
                    None
                };
                if tag_needs_be_tick_at_state(tag, cur_state) {
                    has_tickable_be = true;
                }
            }
            if matches!(
                tag.get("id"),
                Some(lux_nbt::Tag::String(s)) if s.as_str() == Some("minecraft:hopper")
            ) && let (
                Some(lux_nbt::Tag::Int(x)),
                Some(lux_nbt::Tag::Int(y)),
                Some(lux_nbt::Tag::Int(z)),
            ) = (tag.get("x"), tag.get("y"), tag.get("z"))
            {
                hopper_positions.push(BlockPos::new(*x, *y, *z));
            }
        }
        if random_changes.is_empty() && !has_tickable_be {
            return (Vec::new(), Vec::new(), Vec::new(), hopper_positions);
        }

        let mut changed_blocks = Vec::new();
        let mut ticked_furnaces = Vec::new();
        let mut light_updates = Vec::new();

        if has_tickable_be {
            let _stripe = self.light_mutexes[Self::light_stripe_idx(cp.x, cp.z)]
                .lock()
                .expect("light mutex poisoned");
            let cur_ready = self.get_ready(cp).unwrap_or(ready);
            let mut chunk = clone_chunk_for_relight(&cur_ready.chunk);
            let mut mutated = false;
            let mut lit_toggles: Vec<(BlockPos, u16)> = Vec::new();
            for idx in 0..chunk.block_entities.len() {
                if let Some(mut model) =
                    BlockEntityDataModel::from_anvil_nbt(&chunk.block_entities[idx])
                {
                    if matches!(model, BlockEntityDataModel::Furnace { .. }) {
                        let pos = model.pos();
                        let cur_st = chunk.get_block_state(
                            pos.x.rem_euclid(16) as usize,
                            pos.y,
                            pos.z.rem_euclid(16) as usize,
                        );
                        let before_lit = if let BlockEntityDataModel::Furnace {
                            lit_time_remaining,
                            cooking_time_spent,
                            ..
                        } = model
                        {
                            (lit_time_remaining, cooking_time_spent)
                        } else {
                            (0, 0)
                        };
                        if let Some(new_st) = model.tick_furnace(recipes, cur_st) {
                            lit_toggles.push((pos, new_st));
                        }
                        if let BlockEntityDataModel::Furnace {
                            lit_time_remaining,
                            cooking_time_spent,
                            ..
                        } = model
                            && (lit_time_remaining > 0
                                || cooking_time_spent > 0
                                || (lit_time_remaining, cooking_time_spent) != before_lit)
                        {
                            chunk.block_entities[idx] = model.to_anvil_nbt();
                            mutated = true;
                            ticked_furnaces.push(pos);
                        }
                    } else if matches!(model, BlockEntityDataModel::BrewingStand { .. }) {
                        let pos = model.pos();
                        let cur_st = chunk.get_block_state(
                            pos.x.rem_euclid(16) as usize,
                            pos.y,
                            pos.z.rem_euclid(16) as usize,
                        );
                        let before_brew =
                            if let BlockEntityDataModel::BrewingStand {
                                brew_time, fuel, ..
                            } = model
                            {
                                (brew_time, fuel)
                            } else {
                                (0, 0)
                            };
                        let (new_st_opt, finished) = model.tick_brewing_stand(cur_st);
                        if let Some(new_st) = new_st_opt {
                            lit_toggles.push((pos, new_st));
                        }
                        if let BlockEntityDataModel::BrewingStand {
                            brew_time, fuel, ..
                        } = model
                            && (brew_time > 0 || finished || (brew_time, fuel) != before_brew)
                        {
                            chunk.block_entities[idx] = model.to_anvil_nbt();
                            mutated = true;
                            ticked_furnaces.push(pos);
                        }
                    }
                }
            }
            if mutated {
                chunk.dirty = true;
                let key = cp.as_long();
                let prepared = PreparedChunk::lazy(chunk);
                let mut shard = self.shards[Self::shard_idx(key)]
                    .write()
                    .expect("chunk shard poisoned");
                shard.insert(key, ChunkSlot::Ready(prepared));
            }
            drop(_stripe);
            for (pos, new_st) in lit_toggles {
                let (_, _, _, lus) = self.apply_block_transaction(pos, new_st);
                changed_blocks.push((pos, new_st));
                light_updates.extend(lus);
            }
        }

        for rc in random_changes {
            if !block_behaviour(rc.new_state).is_fluid {
                let (_, _, _, lus) = self.apply_block_transaction(rc.pos, rc.new_state);
                changed_blocks.push((rc.pos, rc.new_state));
                light_updates.extend(lus);
            }
        }

        (
            changed_blocks,
            light_updates,
            ticked_furnaces,
            hopper_positions,
        )
    }

    /// Collects all dirty chunks, serializes them in parallel on `pool`, writes them to Anvil
    /// `.mca` storage, and clears their dirty flags. Returns number of chunks flushed.
    pub fn flush_dirty_chunks(&self, game_time: i64, pool: &ComputePool) -> usize {
        let Some(storage) = &self.storage else {
            return 0;
        };

        let mut dirty_list: Vec<(ChunkPos, Arc<PreparedChunk>)> = Vec::new();
        for shard in &self.shards {
            let map = shard.read().expect("chunk shard poisoned");
            for (_, slot) in map.iter() {
                if let ChunkSlot::Ready(pc) = slot
                    && pc.is_dirty()
                {
                    dirty_list.push((ChunkPos::new(pc.chunk.x, pc.chunk.z), Arc::clone(pc)));
                }
            }
        }

        let count = dirty_list.len();
        if count == 0 {
            return 0;
        }

        let biome_names = self.biome_names.clone();
        let write_ok: Arc<Vec<std::sync::atomic::AtomicBool>> = Arc::new(
            (0..count)
                .map(|_| std::sync::atomic::AtomicBool::new(false))
                .collect(),
        );
        let tasks = dirty_list.iter().enumerate().map(|(idx, (cp, pc))| {
            let cp = *cp;
            let pc = Arc::clone(pc);
            let st = Arc::clone(storage);
            let bnames = biome_names.clone();
            let flags = Arc::clone(&write_ok);
            move || {
                let tag = serialize_chunk(&pc.chunk, game_time, &bnames);
                if let Err(err) = st.write_chunk(cp, &tag) {
                    tracing::warn!(chunk_x = cp.x, chunk_z = cp.z, %err, "failed to save Anvil chunk");
                } else {
                    flags[idx].store(true, Ordering::Release);
                }
            }
        });
        pool.scope_batch_priority(tasks);
        let _ = storage.flush_all();

        let mut flushed = 0usize;
        for (idx, (cp, saved_pc)) in dirty_list.into_iter().enumerate() {
            if !write_ok[idx].load(Ordering::Acquire) {
                continue;
            }
            flushed += 1;
            let key = cp.as_long();
            let shard = self.shards[Self::shard_idx(key)]
                .read()
                .expect("chunk shard poisoned");
            if let Some(ChunkSlot::Ready(cur)) = shard.get(&key)
                && Arc::ptr_eq(cur, &saved_pc)
            {
                cur.clear_dirty();
            }
        }
        flushed
    }

    #[inline]
    pub fn has_sculk_in_chunk_box(
        &self,
        min_cx: i32,
        max_cx: i32,
        min_cz: i32,
        max_cz: i32,
    ) -> bool {
        for cx in min_cx..=max_cx {
            for cz in min_cz..=max_cz {
                if let Some(pc) = self.get_ready(ChunkPos::new(cx, cz))
                    && pc.chunk.has_sculk_listener
                {
                    return true;
                }
            }
        }
        false
    }

    pub fn add_ticket(&self, pos: ChunkPos) {
        let key = pos.as_long();
        self.distance_shards[Self::shard_idx(key)]
            .lock()
            .expect("distance_manager poisoned")
            .add_ticket(pos);
    }

    pub fn remove_ticket(&self, pos: ChunkPos) -> u32 {
        let key = pos.as_long();
        self.distance_shards[Self::shard_idx(key)]
            .lock()
            .expect("distance_manager poisoned")
            .remove_ticket(pos)
    }

    pub fn update_tickets_batch(&self, entered: &[ChunkPos], dropped: &[ChunkPos]) {
        if entered.is_empty() && dropped.is_empty() {
            return;
        }
        for &pos in entered {
            self.add_ticket(pos);
        }
        for &pos in dropped {
            self.remove_ticket(pos);
        }
    }

    pub fn add_spawn_tickets(&self, center: ChunkPos, radius: i32) {
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                self.add_ticket(ChunkPos::new(center.x + dx, center.z + dz));
            }
        }
    }

    pub fn has_ticket(&self, pos: ChunkPos) -> bool {
        let key = pos.as_long();
        self.distance_shards[Self::shard_idx(key)]
            .lock()
            .expect("distance_manager poisoned")
            .has_ticket(pos)
    }

    pub fn total_ticketed_chunks(&self) -> usize {
        self.distance_shards
            .iter()
            .map(|dm| {
                dm.lock()
                    .expect("distance_manager poisoned")
                    .total_ticketed_chunks()
            })
            .sum()
    }

    /// Saves any dirty unticketed chunks to disk and unloads them from RAM. Returns unloaded count.
    pub fn unload_unticketed(&self, game_time: i64) -> usize {
        self.unload_unticketed_with_pool(game_time, None)
    }

    /// Saves dirty unticketed chunks in parallel batches on `pool` (or inline when `None`),
    /// evicting each saved batch immediately so multi-core chunk streaming keeps RAM bounded.
    pub fn unload_unticketed_with_pool(&self, game_time: i64, pool: Option<&ComputePool>) -> usize {
        let mut candidates: Vec<(ChunkPos, Arc<PreparedChunk>)> = Vec::new();
        for idx in 0..SHARDS {
            let dm = self.distance_shards[idx]
                .lock()
                .expect("distance_manager poisoned");
            let shard = self.shards[idx].read().expect("chunk shard poisoned");
            for (_, slot) in shard.iter() {
                if let ChunkSlot::Ready(pc) = slot {
                    if pc.is_dirty() && self.storage.is_none() {
                        continue;
                    }
                    let cp = ChunkPos::new(pc.chunk.x, pc.chunk.z);
                    if !dm.has_ticket(cp) {
                        candidates.push((cp, Arc::clone(pc)));
                    }
                }
            }
        }
        if candidates.is_empty() {
            return 0;
        }

        let mut unloaded = 0usize;
        if let Some(storage) = &self.storage {
            const UNLOAD_BATCH: usize = 96;
            for batch in candidates.chunks(UNLOAD_BATCH) {
                let write_ok: Arc<Vec<AtomicBool>> =
                    Arc::new((0..batch.len()).map(|_| AtomicBool::new(false)).collect());
                let dirty_tasks = batch.iter().enumerate().filter_map(|(idx, (cp, pc))| {
                    if !pc.is_dirty() {
                        write_ok[idx].store(true, Ordering::Release);
                        return None;
                    }
                    let cp = *cp;
                    let pc = Arc::clone(pc);
                    let st = Arc::clone(storage);
                    let bnames = self.biome_names.clone();
                    let flags = Arc::clone(&write_ok);
                    let cur_same = {
                        let key = cp.as_long();
                        let shard = self.shards[Self::shard_idx(key)]
                            .read()
                            .expect("chunk shard poisoned");
                        matches!(shard.get(&key), Some(ChunkSlot::Ready(cur)) if Arc::ptr_eq(cur, &pc))
                    };
                    if !cur_same {
                        return None;
                    }
                    Some(move || {
                        let tag = serialize_chunk(&pc.chunk, game_time, &bnames);
                        if let Err(err) = st.write_chunk(cp, &tag) {
                            tracing::warn!(
                                chunk_x = cp.x,
                                chunk_z = cp.z,
                                %err,
                                "failed to save chunk before unload; keeping in memory"
                            );
                        } else {
                            flags[idx].store(true, Ordering::Release);
                        }
                    })
                });
                if let Some(p) = pool {
                    p.scope_batch_priority(dirty_tasks);
                } else {
                    for task in dirty_tasks {
                        task();
                    }
                }

                // Strict lock order per shard: `distance_shards[s]` -> `shards[s]`.
                for (idx, (cp, saved_pc)) in batch.iter().enumerate() {
                    if !write_ok[idx].load(Ordering::Acquire) {
                        continue;
                    }
                    let key = cp.as_long();
                    let s = Self::shard_idx(key);
                    let dm = self.distance_shards[s]
                        .lock()
                        .expect("distance_manager poisoned");
                    if dm.has_ticket(*cp) {
                        continue;
                    }
                    let mut shard = self.shards[s].write().expect("chunk shard poisoned");
                    if let Some(ChunkSlot::Ready(cur)) = shard.get(&key)
                        && Arc::ptr_eq(cur, saved_pc)
                    {
                        shard.remove(&key);
                        unloaded += 1;
                    }
                }
            }
            let _ = storage.flush_all();
        } else {
            for (cp, saved_pc) in candidates {
                let key = cp.as_long();
                let s = Self::shard_idx(key);
                let dm = self.distance_shards[s]
                    .lock()
                    .expect("distance_manager poisoned");
                if dm.has_ticket(cp) {
                    continue;
                }
                let mut shard = self.shards[s].write().expect("chunk shard poisoned");
                if let Some(ChunkSlot::Ready(cur)) = shard.get(&key)
                    && Arc::ptr_eq(cur, &saved_pc)
                {
                    shard.remove(&key);
                    unloaded += 1;
                }
            }
        }
        unloaded
    }

    pub fn count_ready(&self) -> usize {
        let mut total = 0;
        for shard in &self.shards {
            let map = shard.read().expect("chunk shard poisoned");
            for (_, slot) in map.iter() {
                if matches!(slot, ChunkSlot::Ready(_)) {
                    total += 1;
                }
            }
        }
        total
    }

    fn build_one_inner(&self, pos: ChunkPos, eager_frame: bool) -> Arc<PreparedChunk> {
        let default_biome = self.generator.biome_id();
        let biome_count = self.generator.biome_count();

        if let Some(storage) = &self.storage
            && let Ok(Some(tag)) = storage.read_chunk(pos)
            && let Ok(mut loaded) = deserialize_chunk_with_bounds(
                &tag,
                self.bounds.min_y,
                self.bounds.height,
                self.bounds.has_skylight,
                default_biome,
                biome_count,
                &|name| self.biome_map.get(name).copied().unwrap_or(default_biome),
            )
        {
            if !loaded.light.is_light_on {
                init_chunk_light(&mut loaded);
                loaded.dirty = true;
            }
            return if eager_frame {
                self.package_chunk(loaded)
            } else {
                PreparedChunk::lazy(loaded)
            };
        }

        let mut chunk = LevelChunk::with_bounds(
            pos.x,
            pos.z,
            self.bounds.min_y,
            self.bounds.height,
            self.bounds.has_skylight,
            default_biome,
            biome_count,
        );
        if let Some(ng) = &self.noise_generator {
            ng.build_terrain(&mut chunk, &self.biome_map);
        } else {
            self.generator.build_terrain(&mut chunk);
        }
        init_chunk_light(&mut chunk);
        if self.storage.is_none() {
            // Fresh deterministic chunks without persistence can evict freely once unticketed.
            chunk.dirty = false;
        }
        if eager_frame {
            self.package_chunk(chunk)
        } else {
            PreparedChunk::lazy(chunk)
        }
    }
}

/// Thread-local stack 8-slot direct-mapped cache for chunk-local block & sky-light lookups,
/// eliminating repeated `RwLock::read` + `Arc::clone` traffic across entities & pathfinding.
pub struct ChunkBlockReader<'a> {
    store: &'a ShardedChunkStore,
    slots: [Option<(i64, Arc<PreparedChunk>)>; 8],
}

impl<'a> ChunkBlockReader<'a> {
    #[inline]
    pub fn new(store: &'a ShardedChunkStore) -> Self {
        Self {
            store,
            slots: std::array::from_fn(|_| None),
        }
    }

    #[inline]
    pub fn store(&self) -> &'a ShardedChunkStore {
        self.store
    }

    #[inline]
    fn slot_idx(cp: ChunkPos) -> usize {
        (cp.x.wrapping_mul(3) ^ cp.z) as usize & 7
    }

    #[inline]
    pub fn get_chunk(&mut self, cp: ChunkPos) -> &Arc<PreparedChunk> {
        let key = cp.as_long();
        let idx = Self::slot_idx(cp);
        let hit = matches!(&self.slots[idx], Some((k, _)) if *k == key);
        if !hit {
            let chunk = self.store.get_or_build_sync(cp);
            self.slots[idx] = Some((key, chunk));
        }
        &self.slots[idx].as_ref().expect("cached chunk present").1
    }

    #[inline]
    pub fn get_block_state_at(&mut self, pos: BlockPos) -> u16 {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let ready = self.get_chunk(cp);
        ready
            .chunk
            .get_block_state((pos.x & 15) as usize, pos.y, (pos.z & 15) as usize)
    }

    #[inline]
    pub fn get_sky_light_at(&mut self, pos: BlockPos) -> u8 {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let ready = self.get_chunk(cp);
        ready.chunk.light.get_sky(
            ready.chunk.min_y,
            (pos.x & 15) as usize,
            pos.y,
            (pos.z & 15) as usize,
        )
    }
}
