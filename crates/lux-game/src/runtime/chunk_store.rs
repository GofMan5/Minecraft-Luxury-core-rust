//! 64-shard concurrent chunk cache (`ShardedChunkStore`) with off-tick parallel generation,
//! Anvil `.mca` persistence, chunk ticket lifecycle, and region-aware incremental lighting.

use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

use indexmap::IndexMap;
use lux_core::{BlockPos, ChunkPos};
use lux_jcompat::{LongOpenHashMap, LongOpenHashSet};
use lux_protocol::frame::PreparedFrame;

use crate::runtime::compute_pool::ComputePool;
use crate::server::level::distance_manager::DistanceManager;
use crate::world::item::crafting::RecipeBook;
use crate::world::level::block::block_entities::BlockEntityDataModel;
use crate::world::level::block::random_tick::tick_chunk_random;
use crate::world::level::block_state_props::block_behaviour;
use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::chunk::storage::chunk_serializer::{deserialize_chunk, serialize_chunk};
use crate::world::level::chunk::storage::region_file::RegionFileStorage;
use crate::world::level::levelgen::flat_level_source::FlatLevelSource;
use crate::world::level::levelgen::noise_level_source::NoiseLevelSource;
use crate::world::level::lighting::threaded_level_light_engine::{
    ChunkLightUpdate, MultiChunkLightWorkspace, clone_chunk_for_relight, init_chunk_light,
};

const SHARDS: usize = 64;

/// A loaded/generated chunk together with an on-demand cached `level_chunk_with_light` wire frame.
pub struct PreparedChunk {
    pub chunk: Arc<LevelChunk>,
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
            packet_frame: next,
        }
    }
}

impl PreparedChunk {
    /// Builds `PreparedChunk` without serializing or Zlib-compressing the wire chunk packet yet.
    /// Used by in-tick block mutations where connected viewers only receive deltas/light updates.
    #[inline]
    pub fn lazy(chunk: LevelChunk) -> Arc<Self> {
        Arc::new(Self {
            chunk: Arc::new(chunk),
            packet_frame: OnceLock::new(),
        })
    }

    /// Returns the cached `level_chunk_with_light` wire frame, building (and compactly Zlib
    /// compressing when `precompress` is enabled) lazily on first request.
    #[inline]
    pub fn frame(&self, precompress: bool) -> &PreparedFrame {
        self.packet_frame.get_or_init(|| {
            let pkt = self.chunk.to_packet();
            if precompress {
                PreparedFrame::new_compact(&pkt, Some(256)).expect("chunk packet encode")
            } else {
                PreparedFrame::new(&pkt).expect("chunk packet encode")
            }
        })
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
    shards: Vec<RwLock<LongOpenHashMap<ChunkSlot>>>,
    generator: Arc<FlatLevelSource>,
    noise_generator: Option<Arc<NoiseLevelSource>>,
    precompress_chunks: bool,
    pub storage: Option<Arc<RegionFileStorage>>,
    pub biome_names: Vec<String>,
    biome_map: IndexMap<String, i32>,
    pub distance_manager: Mutex<DistanceManager>,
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
        for _ in 0..SHARDS {
            shards.push(RwLock::new(LongOpenHashMap::new()));
        }
        let mut biome_map = IndexMap::with_capacity(biome_names.len());
        for (idx, name) in biome_names.iter().enumerate() {
            biome_map.insert(name.clone(), idx as i32);
        }
        Self {
            shards,
            generator,
            noise_generator,
            precompress_chunks,
            storage,
            biome_names,
            biome_map,
            distance_manager: Mutex::new(DistanceManager::new()),
        }
    }

    #[inline]
    fn shard_idx(packed_pos: i64) -> usize {
        ((packed_pos as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize & (SHARDS - 1)
    }

    #[inline]
    pub fn precompress_chunks(&self) -> bool {
        self.precompress_chunks
    }

    fn package_chunk(&self, chunk: LevelChunk) -> Arc<PreparedChunk> {
        let prepared = PreparedChunk::lazy(chunk);
        let _ = prepared.frame(self.precompress_chunks);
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

        let lx = pos.x.rem_euclid(16) as usize;
        let lz = pos.z.rem_euclid(16) as usize;
        if let Some(c) = map.get_mut(&center) {
            c.set_block_state(lx, pos.y, lz, new_state);
            c.dirty = true;
        }

        let mut ws = MultiChunkLightWorkspace::from_chunks(map);
        let modified = ws.relight_at(pos, new_state);

        let mut updates = Vec::with_capacity(modified.len());
        let mut to_commit = Vec::new();
        for &cp in &modified {
            if let Some(mut chunk) = ws.chunks.shift_remove(&cp) {
                chunk.dirty = true;
                updates.push(ChunkLightUpdate {
                    chunk_pos: cp,
                    light_data: chunk.light.to_light_data(),
                });
                to_commit.push((cp, PreparedChunk::lazy(chunk)));
            }
        }
        // Always commit center chunk even if light levels happened to stay unchanged (block state changed)
        if let Some(chunk) = ws.chunks.shift_remove(&center) {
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
        let mut shard = self.shards[Self::shard_idx(key)]
            .write()
            .expect("chunk shard poisoned");
        if let Some(ChunkSlot::Ready(cur)) = shard.get(&key) {
            let mut next = (*cur.chunk).clone();
            next.upsert_block_entity(model.to_anvil_nbt());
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

        let lx = pos.x.rem_euclid(16) as usize;
        let lz = pos.z.rem_euclid(16) as usize;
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
            if let Some(mut chunk) = ws.chunks.shift_remove(&cp) {
                chunk.dirty = true;
                updates.push(ChunkLightUpdate {
                    chunk_pos: cp,
                    light_data: chunk.light.to_light_data(),
                });
                to_commit.push((cp, PreparedChunk::lazy(chunk)));
            }
        }
        if let Some(chunk) = ws.chunks.shift_remove(&center) {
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
        for &(pos, st, ref be) in edits {
            if pos.y < -64 || pos.y >= 320 {
                continue;
            }
            let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
            by_chunk.entry(cp).or_default().push((pos, st, be.clone()));
        }

        let mut changed = Vec::new();
        let mut light_updates = Vec::new();
        for (cp, list) in by_chunk {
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
        let Some(ready) = self.get_ready(cp) else {
            return (Vec::new(), Vec::new(), Vec::new());
        };
        let random_changes = tick_chunk_random(&ready.chunk, seed, random_tick_speed);
        let has_tickable_be = ready.chunk.block_entities.iter().any(|tag| {
            matches!(
                tag.get("id"),
                Some(lux_nbt::Tag::String(s))
                    if matches!(
                        s.as_str(),
                        Some(
                            "minecraft:furnace"
                                | "minecraft:blast_furnace"
                                | "minecraft:smoker"
                                | "minecraft:brewing_stand"
                        )
                    )
            )
        });
        if random_changes.is_empty() && !has_tickable_be {
            return (Vec::new(), Vec::new(), Vec::new());
        }

        let mut changed_blocks = Vec::new();
        let mut ticked_furnaces = Vec::new();
        let mut light_updates = Vec::new();

        if has_tickable_be {
            let mut chunk = clone_chunk_for_relight(&ready.chunk);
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

        (changed_blocks, light_updates, ticked_furnaces)
    }

    /// Collects all dirty chunks, serializes them in parallel on `pool`, writes them to Anvil
    /// `.mca` storage, and clears their dirty flags. Returns number of chunks flushed.
    pub fn flush_dirty_chunks(&self, game_time: i64, pool: &ComputePool) -> usize {
        let Some(storage) = &self.storage else {
            return 0;
        };

        let mut dirty_list: Vec<(ChunkPos, Arc<LevelChunk>)> = Vec::new();
        for shard in &self.shards {
            let map = shard.read().expect("chunk shard poisoned");
            for (_, slot) in map.iter() {
                if let ChunkSlot::Ready(pc) = slot
                    && pc.chunk.dirty
                {
                    dirty_list.push((ChunkPos::new(pc.chunk.x, pc.chunk.z), Arc::clone(&pc.chunk)));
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
        let tasks = dirty_list.iter().enumerate().map(|(idx, (cp, chunk))| {
            let cp = *cp;
            let chunk = Arc::clone(chunk);
            let st = Arc::clone(storage);
            let bnames = biome_names.clone();
            let flags = Arc::clone(&write_ok);
            move || {
                let tag = serialize_chunk(&chunk, game_time, &bnames);
                if let Err(err) = st.write_chunk(cp, &tag) {
                    tracing::warn!(chunk_x = cp.x, chunk_z = cp.z, %err, "failed to save Anvil chunk");
                } else {
                    flags[idx].store(true, std::sync::atomic::Ordering::Release);
                }
            }
        });
        pool.scope_batch(tasks);
        let _ = storage.flush_all();

        let mut flushed = 0usize;
        for (idx, (cp, saved_arc)) in dirty_list.into_iter().enumerate() {
            if !write_ok[idx].load(std::sync::atomic::Ordering::Acquire) {
                continue;
            }
            flushed += 1;
            let key = cp.as_long();
            let mut shard = self.shards[Self::shard_idx(key)]
                .write()
                .expect("chunk shard poisoned");
            if let Some(ChunkSlot::Ready(cur)) = shard.get(&key)
                && Arc::ptr_eq(&cur.chunk, &saved_arc)
            {
                let mut clean = cur.chunk.as_ref().clone();
                clean.dirty = false;
                let mut updated = cur.as_ref().clone();
                updated.chunk = Arc::new(clean);
                shard.insert(key, ChunkSlot::Ready(Arc::new(updated)));
            }
        }
        flushed
    }

    pub fn add_ticket(&self, pos: ChunkPos) {
        self.distance_manager
            .lock()
            .expect("distance_manager poisoned")
            .add_ticket(pos);
    }

    pub fn remove_ticket(&self, pos: ChunkPos) -> u32 {
        self.distance_manager
            .lock()
            .expect("distance_manager poisoned")
            .remove_ticket(pos)
    }

    pub fn add_spawn_tickets(&self, center: ChunkPos, radius: i32) {
        self.distance_manager
            .lock()
            .expect("distance_manager poisoned")
            .add_spawn_tickets(center, radius);
    }

    /// Saves any dirty unticketed chunks to disk and unloads them from RAM. Returns unloaded count.
    pub fn unload_unticketed(&self, game_time: i64) -> usize {
        let mut candidates = Vec::new();
        {
            let dm = self
                .distance_manager
                .lock()
                .expect("distance_manager poisoned");
            for shard in &self.shards {
                let map = shard.read().expect("chunk shard poisoned");
                for (_, slot) in map.iter() {
                    if let ChunkSlot::Ready(pc) = slot {
                        if pc.chunk.dirty && self.storage.is_none() {
                            continue;
                        }
                        let cp = ChunkPos::new(pc.chunk.x, pc.chunk.z);
                        if !dm.has_ticket(cp) {
                            candidates.push((cp, Arc::clone(&pc.chunk)));
                        }
                    }
                }
            }
        }
        if candidates.is_empty() {
            return 0;
        }

        let mut evictable = Vec::with_capacity(candidates.len());
        if let Some(storage) = &self.storage {
            for (cp, chunk) in candidates {
                if chunk.dirty {
                    let tag = serialize_chunk(&chunk, game_time, &self.biome_names);
                    if let Err(err) = storage.write_chunk(cp, &tag) {
                        tracing::warn!(
                            chunk_x = cp.x,
                            chunk_z = cp.z,
                            %err,
                            "failed to save chunk before unload; keeping in memory"
                        );
                        continue;
                    }
                }
                evictable.push((cp, chunk));
            }
            let _ = storage.flush_all();
        } else {
            evictable = candidates;
        }

        // Strict lock order: `distance_manager` -> `shards` (avoids AB-BA deadlock).
        let dm = self
            .distance_manager
            .lock()
            .expect("distance_manager poisoned");
        let mut unloaded = 0usize;
        for (cp, arc) in evictable {
            if dm.has_ticket(cp) {
                continue;
            }
            let key = cp.as_long();
            let mut shard = self.shards[Self::shard_idx(key)]
                .write()
                .expect("chunk shard poisoned");
            if let Some(ChunkSlot::Ready(cur)) = shard.get(&key)
                && Arc::ptr_eq(&cur.chunk, &arc)
            {
                shard.remove(&key);
                unloaded += 1;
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
            && let Ok(mut loaded) = deserialize_chunk(&tag, default_biome, biome_count, &|name| {
                self.biome_map.get(name).copied().unwrap_or(default_biome)
            })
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

        let mut chunk = LevelChunk::with_biome_count(pos.x, pos.z, default_biome, biome_count);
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
