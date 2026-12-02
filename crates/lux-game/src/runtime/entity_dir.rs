//! 64-shard concurrent entity visibility directory (`ShardedEntityDirectory`).
//!
//! Allows every region to publish owned player/entity snapshots and query nearby entities
//! across region borders with minimal lock contention and deterministic ID ordering.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, OnceLock, RwLock};

use lux_core::{ChunkPos, GameType, Vec3};
use lux_jcompat::{IntOpenHashMap, LongOpenHashMap};
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::common::HumanoidArm;
use lux_protocol::packets::play::EntityDataEntry;
use uuid::Uuid;

use crate::server::network::connection::ConnRef;

const SHARDS: usize = 64;
const PLAYER_SHARDS: usize = 64;
const SPATIAL_LANES: usize = 8;
const SPATIAL_SHARDS: usize = SHARDS * SPATIAL_LANES;
const CELL_SHIFT: i32 = 4; // 16x16 block spatial cells (1 chunk)

/// Immutable snapshot of a player/entity visible to nearby viewers across regions.
pub struct EntitySnapshot {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub name: Cow<'static, str>,
    pub is_player: bool,
    pub entity_type_id: i32,
    pub extra_data: i32,
    pub dim_id: u16,
    pub pos: Vec3,
    pub delta_movement: Vec3,
    pub y_rot: f32,
    pub x_rot: f32,
    pub y_head_rot: f32,
    pub on_ground: bool,
    pub shared_flags: i8,
    pub pose: i32,
    pub skin_parts: u8,
    pub main_hand: HumanoidArm,
    pub game_mode: GameType,
    pub health: f32,
    pub experience_level: i32,
    pub tags: Vec<String>,
    pub custom_name: Option<String>,
    pub sim_data: Arc<[EntityDataEntry]>,
    pub sim_data_version: u64,
    pub chunk: ChunkPos,
    pub conn_id: u64,
    pub conn: Option<ConnRef>,
    pub pairing_packets: OnceLock<Box<[PreparedFrame]>>,
}

impl Clone for EntitySnapshot {
    fn clone(&self) -> Self {
        Self {
            entity_id: self.entity_id,
            uuid: self.uuid,
            name: self.name.clone(),
            is_player: self.is_player,
            entity_type_id: self.entity_type_id,
            extra_data: self.extra_data,
            dim_id: self.dim_id,
            pos: self.pos,
            delta_movement: self.delta_movement,
            y_rot: self.y_rot,
            x_rot: self.x_rot,
            y_head_rot: self.y_head_rot,
            on_ground: self.on_ground,
            shared_flags: self.shared_flags,
            pose: self.pose,
            skin_parts: self.skin_parts,
            main_hand: self.main_hand,
            game_mode: self.game_mode,
            health: self.health,
            experience_level: self.experience_level,
            tags: self.tags.clone(),
            custom_name: self.custom_name.clone(),
            sim_data: Arc::clone(&self.sim_data),
            sim_data_version: self.sim_data_version,
            chunk: self.chunk,
            conn_id: self.conn_id,
            conn: self.conn.clone(),
            pairing_packets: OnceLock::new(),
        }
    }
}

impl EntitySnapshot {
    #[inline]
    pub fn pairing_packets_or_init(
        &self,
        build: impl FnOnce() -> Vec<PreparedFrame>,
    ) -> &[PreparedFrame] {
        self.pairing_packets
            .get_or_init(|| build().into_boxed_slice())
    }
}

impl fmt::Debug for EntitySnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntitySnapshot")
            .field("entity_id", &self.entity_id)
            .field("name", &self.name)
            .field("pos", &self.pos)
            .finish()
    }
}

struct DirectoryEntry {
    snap: Arc<EntitySnapshot>,
    cell_key: i64,
}

/// 64-shard `IntOpenHashMap` directory keyed by `entity_id`, paired with a 512-shard lane-split
/// spatial chunk grid (`CELL_SHIFT = 4`, 16x16 blocks, 8 lanes per cell) for `O(local)` tracking queries.
pub struct ShardedEntityDirectory {
    shards: Vec<RwLock<IntOpenHashMap<DirectoryEntry>>>,
    spatial: Vec<RwLock<LongOpenHashMap<IntOpenHashMap<Arc<EntitySnapshot>>>>>,
    players: Vec<RwLock<IntOpenHashMap<Arc<EntitySnapshot>>>>,
    player_count: AtomicUsize,
}

impl Default for ShardedEntityDirectory {
    fn default() -> Self {
        Self::new()
    }
}

impl ShardedEntityDirectory {
    pub fn new() -> Self {
        let mut shards = Vec::with_capacity(SHARDS);
        let mut spatial = Vec::with_capacity(SPATIAL_SHARDS);
        let mut players = Vec::with_capacity(PLAYER_SHARDS);
        for _ in 0..SHARDS {
            shards.push(RwLock::new(IntOpenHashMap::new()));
        }
        for _ in 0..SPATIAL_SHARDS {
            spatial.push(RwLock::new(LongOpenHashMap::new()));
        }
        for _ in 0..PLAYER_SHARDS {
            players.push(RwLock::new(IntOpenHashMap::new()));
        }
        Self {
            shards,
            spatial,
            players,
            player_count: AtomicUsize::new(0),
        }
    }

    #[inline]
    fn player_shard_idx(entity_id: i32) -> usize {
        (entity_id as usize) & (PLAYER_SHARDS - 1)
    }

    #[inline]
    fn shard_idx(entity_id: i32) -> usize {
        (entity_id as u32).wrapping_mul(0x9E37_79B9) as usize & (SHARDS - 1)
    }

    #[inline]
    fn spatial_cell_lane_idx(cell_key: i64, lane: usize) -> usize {
        let base =
            ((cell_key as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize & (SHARDS - 1);
        base * SPATIAL_LANES + (lane & (SPATIAL_LANES - 1))
    }

    #[inline]
    fn spatial_idx(cell_key: i64, entity_id: i32) -> usize {
        Self::spatial_cell_lane_idx(cell_key, entity_id.unsigned_abs() as usize)
    }

    #[inline]
    fn cell_key(x: f64, z: f64) -> i64 {
        let cx = lux_jcompat::mth::floor(x) >> CELL_SHIFT;
        let cz = lux_jcompat::mth::floor(z) >> CELL_SHIFT;
        ChunkPos::new(cx, cz).as_long()
    }

    pub fn upsert(&self, snap: EntitySnapshot) {
        self.upsert_arc(Arc::new(snap));
    }

    pub fn upsert_arc(&self, snap: Arc<EntitySnapshot>) {
        let eid = snap.entity_id;
        let new_cell = Self::cell_key(snap.pos.x, snap.pos.z);
        let idx = Self::shard_idx(eid);
        // Lock order: `shards[idx]` -> `players[p_idx]` -> `spatial[..]`, matching `remove()` so
        // concurrent removes can never leave an orphaned ghost in `shards`/`spatial`.
        let mut map = self.shards[idx].write().expect("entity dir poisoned");
        if snap.is_player {
            let prev = self.players[Self::player_shard_idx(eid)]
                .write()
                .expect("entity players dir poisoned")
                .insert(eid, Arc::clone(&snap));
            if prev.is_none() {
                self.player_count.fetch_add(1, AtomicOrdering::Relaxed);
            }
        }
        let old_cell = map
            .insert(
                eid,
                DirectoryEntry {
                    snap: Arc::clone(&snap),
                    cell_key: new_cell,
                },
            )
            .map(|old| old.cell_key);

        if old_cell == Some(new_cell) {
            let mut sp = self.spatial[Self::spatial_idx(new_cell, eid)]
                .write()
                .expect("entity spatial dir poisoned");
            if let Some(bucket) = sp.get_mut(&new_cell) {
                bucket.insert(eid, snap);
            } else {
                let mut bucket = IntOpenHashMap::new();
                bucket.insert(eid, snap);
                sp.insert(new_cell, bucket);
            }
        } else {
            if let Some(oc) = old_cell {
                let mut old_sp = self.spatial[Self::spatial_idx(oc, eid)]
                    .write()
                    .expect("entity spatial dir poisoned");
                if let Some(bucket) = old_sp.get_mut(&oc) {
                    bucket.remove(&eid);
                    if bucket.is_empty() {
                        old_sp.remove(&oc);
                    }
                }
            }
            let mut new_sp = self.spatial[Self::spatial_idx(new_cell, eid)]
                .write()
                .expect("entity spatial dir poisoned");
            if let Some(bucket) = new_sp.get_mut(&new_cell) {
                bucket.insert(eid, snap);
            } else {
                let mut bucket = IntOpenHashMap::new();
                bucket.insert(eid, snap);
                new_sp.insert(new_cell, bucket);
            }
        }
    }

    pub fn remove(&self, entity_id: i32) {
        let idx = Self::shard_idx(entity_id);
        let mut map = self.shards[idx].write().expect("entity dir poisoned");
        if let Some(removed) = map.remove(&entity_id) {
            if removed.snap.is_player
                && self.players[Self::player_shard_idx(entity_id)]
                    .write()
                    .expect("entity players dir poisoned")
                    .remove(&entity_id)
                    .is_some()
            {
                self.player_count.fetch_sub(1, AtomicOrdering::Relaxed);
            }
            let oc = removed.cell_key;
            let mut sp = self.spatial[Self::spatial_idx(oc, entity_id)]
                .write()
                .expect("entity spatial dir poisoned");
            if let Some(bucket) = sp.get_mut(&oc) {
                bucket.remove(&entity_id);
                if bucket.is_empty() {
                    sp.remove(&oc);
                }
            }
        }
    }

    pub fn get(&self, entity_id: i32) -> Option<EntitySnapshot> {
        let idx = Self::shard_idx(entity_id);
        let map = self.shards[idx].read().expect("entity dir poisoned");
        map.get(&entity_id).map(|e| (*e.snap).clone())
    }

    #[inline]
    pub fn player_count(&self) -> usize {
        self.player_count.load(AtomicOrdering::Relaxed)
    }

    /// Visits every snapshot matching `dim_id` within `max_range_sq` of `(x, z)` without
    /// allocating a result `Vec`, cloning `Arc<EntitySnapshot>`, or sorting.
    pub fn for_each_in_range(
        &self,
        exclude_entity_id: i32,
        dim_id: u16,
        x: f64,
        z: f64,
        max_range_sq: f64,
        mut f: impl FnMut(&EntitySnapshot),
    ) {
        let r = max_range_sq.sqrt();
        if r.is_finite() {
            let min_cx = lux_jcompat::mth::floor(x - r) >> CELL_SHIFT;
            let max_cx = lux_jcompat::mth::floor(x + r) >> CELL_SHIFT;
            let min_cz = lux_jcompat::mth::floor(z - r) >> CELL_SHIFT;
            let max_cz = lux_jcompat::mth::floor(z + r) >> CELL_SHIFT;
            let cell_span =
                i64::from(max_cx - min_cx + 1).saturating_mul(i64::from(max_cz - min_cz + 1));
            if cell_span > 0 && cell_span <= 1024 {
                for cx in min_cx..=max_cx {
                    for cz in min_cz..=max_cz {
                        let key = ChunkPos::new(cx, cz).as_long();
                        for lane in 0..SPATIAL_LANES {
                            let sp = self.spatial[Self::spatial_cell_lane_idx(key, lane)]
                                .read()
                                .expect("entity spatial dir poisoned");
                            if let Some(bucket) = sp.get(&key) {
                                for snap in bucket.values() {
                                    if snap.entity_id == exclude_entity_id || snap.dim_id != dim_id
                                    {
                                        continue;
                                    }
                                    let dx = snap.pos.x - x;
                                    let dz = snap.pos.z - z;
                                    if dx * dx + dz * dz <= max_range_sq {
                                        f(snap);
                                    }
                                }
                            }
                        }
                    }
                }
                return;
            }
        }

        for shard in &self.shards {
            let map = shard.read().expect("entity dir poisoned");
            for (&eid, entry) in map.iter() {
                if eid == exclude_entity_id || entry.snap.dim_id != dim_id {
                    continue;
                }
                let dx = entry.snap.pos.x - x;
                let dz = entry.snap.pos.z - z;
                if dx * dx + dz * dz <= max_range_sq {
                    f(&entry.snap);
                }
            }
        }
    }

    /// Selects up to `limit` nearest snapshots passing `filter` in `dim_id` within
    /// `max_range_sq` using a bounded max-heap (only cloning `Arc` for top-`limit` survivors),
    /// then returns them sorted deterministically by `entity_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn query_range_nearest_capped_arc(
        &self,
        exclude_entity_id: i32,
        dim_id: u16,
        x: f64,
        z: f64,
        max_range_sq: f64,
        limit: usize,
        mut filter: impl FnMut(&EntitySnapshot) -> bool,
    ) -> Vec<Arc<EntitySnapshot>> {
        if limit == 0 {
            return Vec::new();
        }
        struct HeapItem {
            dist_sq: f64,
            entity_id: i32,
            snap: Arc<EntitySnapshot>,
        }
        impl PartialEq for HeapItem {
            fn eq(&self, other: &Self) -> bool {
                self.entity_id == other.entity_id
                    && self.dist_sq.to_bits() == other.dist_sq.to_bits()
            }
        }
        impl Eq for HeapItem {}
        impl Ord for HeapItem {
            fn cmp(&self, other: &Self) -> Ordering {
                self.dist_sq
                    .total_cmp(&other.dist_sq)
                    .then_with(|| self.entity_id.cmp(&other.entity_id))
            }
        }
        impl PartialOrd for HeapItem {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        let mut heap: BinaryHeap<HeapItem> = BinaryHeap::with_capacity(limit + 1);
        let mut consider = |snap: &Arc<EntitySnapshot>| {
            if snap.entity_id == exclude_entity_id || snap.dim_id != dim_id {
                return;
            }
            let dx = snap.pos.x - x;
            let dz = snap.pos.z - z;
            let d2 = dx * dx + dz * dz;
            if !matches!(
                d2.partial_cmp(&max_range_sq),
                Some(Ordering::Less | Ordering::Equal)
            ) {
                return;
            }
            if !filter(snap) {
                return;
            }
            if heap.len() < limit {
                heap.push(HeapItem {
                    dist_sq: d2,
                    entity_id: snap.entity_id,
                    snap: Arc::clone(snap),
                });
            } else if let Some(worst) = heap.peek() {
                let ord = d2
                    .total_cmp(&worst.dist_sq)
                    .then_with(|| snap.entity_id.cmp(&worst.entity_id));
                if ord == Ordering::Less {
                    heap.pop();
                    heap.push(HeapItem {
                        dist_sq: d2,
                        entity_id: snap.entity_id,
                        snap: Arc::clone(snap),
                    });
                }
            }
        };

        let r = max_range_sq.sqrt();
        if r.is_finite() {
            let min_cx = lux_jcompat::mth::floor(x - r) >> CELL_SHIFT;
            let max_cx = lux_jcompat::mth::floor(x + r) >> CELL_SHIFT;
            let min_cz = lux_jcompat::mth::floor(z - r) >> CELL_SHIFT;
            let max_cz = lux_jcompat::mth::floor(z + r) >> CELL_SHIFT;
            let cell_span =
                i64::from(max_cx - min_cx + 1).saturating_mul(i64::from(max_cz - min_cz + 1));
            if cell_span > 0 && cell_span <= 1024 {
                let start_lane = exclude_entity_id.unsigned_abs() as usize;
                let cell_budget = if limit <= 64 {
                    limit.saturating_mul(8).max(128)
                } else {
                    usize::MAX
                };
                for cx in min_cx..=max_cx {
                    for cz in min_cz..=max_cz {
                        let key = ChunkPos::new(cx, cz).as_long();
                        let mut checked = 0usize;
                        for lane_off in 0..SPATIAL_LANES {
                            let lane = (start_lane + lane_off) & (SPATIAL_LANES - 1);
                            let sp = self.spatial[Self::spatial_cell_lane_idx(key, lane)]
                                .read()
                                .expect("entity spatial dir poisoned");
                            if let Some(bucket) = sp.get(&key) {
                                for snap in bucket.values() {
                                    checked += 1;
                                    consider(snap);
                                    if checked >= cell_budget {
                                        break;
                                    }
                                }
                            }
                            if checked >= cell_budget {
                                break;
                            }
                        }
                    }
                }
                let mut out: Vec<Arc<EntitySnapshot>> = heap.into_iter().map(|i| i.snap).collect();
                out.sort_unstable_by_key(|s| s.entity_id);
                return out;
            }
        }

        for shard in &self.shards {
            let map = shard.read().expect("entity dir poisoned");
            for entry in map.values() {
                consider(&entry.snap);
            }
        }
        let mut out: Vec<Arc<EntitySnapshot>> = heap.into_iter().map(|i| i.snap).collect();
        out.sort_unstable_by_key(|s| s.entity_id);
        out
    }

    /// Collects `Arc<EntitySnapshot>` references within horizontal range squared of `(x, z)`,
    /// sorted deterministically by `entity_id`. Uses spatial macro-cell lookup when bounded.
    pub fn query_range_sorted_arc(
        &self,
        exclude_entity_id: i32,
        x: f64,
        z: f64,
        max_range_sq: f64,
    ) -> Vec<Arc<EntitySnapshot>> {
        self.query_range_sorted_inner(exclude_entity_id, None, x, z, max_range_sq)
    }

    /// Collects `Arc<EntitySnapshot>` references within horizontal range squared of `(x, z)`
    /// restricted to `dim_id`, sorted deterministically by `entity_id`.
    pub fn query_range_sorted_dim_arc(
        &self,
        exclude_entity_id: i32,
        dim_id: u16,
        x: f64,
        z: f64,
        max_range_sq: f64,
    ) -> Vec<Arc<EntitySnapshot>> {
        self.query_range_sorted_inner(exclude_entity_id, Some(dim_id), x, z, max_range_sq)
    }

    fn query_range_sorted_inner(
        &self,
        exclude_entity_id: i32,
        dim_filter: Option<u16>,
        x: f64,
        z: f64,
        max_range_sq: f64,
    ) -> Vec<Arc<EntitySnapshot>> {
        let mut out = Vec::new();
        let r = max_range_sq.sqrt();
        if r.is_finite() {
            let min_cx = lux_jcompat::mth::floor(x - r) >> CELL_SHIFT;
            let max_cx = lux_jcompat::mth::floor(x + r) >> CELL_SHIFT;
            let min_cz = lux_jcompat::mth::floor(z - r) >> CELL_SHIFT;
            let max_cz = lux_jcompat::mth::floor(z + r) >> CELL_SHIFT;
            let cell_span =
                i64::from(max_cx - min_cx + 1).saturating_mul(i64::from(max_cz - min_cz + 1));
            if cell_span > 0 && cell_span <= 1024 {
                for cx in min_cx..=max_cx {
                    for cz in min_cz..=max_cz {
                        let key = ChunkPos::new(cx, cz).as_long();
                        for lane in 0..SPATIAL_LANES {
                            let sp = self.spatial[Self::spatial_cell_lane_idx(key, lane)]
                                .read()
                                .expect("entity spatial dir poisoned");
                            if let Some(bucket) = sp.get(&key) {
                                for snap in bucket.values() {
                                    if snap.entity_id == exclude_entity_id
                                        || dim_filter.is_some_and(|d| snap.dim_id != d)
                                    {
                                        continue;
                                    }
                                    let dx = snap.pos.x - x;
                                    let dz = snap.pos.z - z;
                                    if dx * dx + dz * dz <= max_range_sq {
                                        out.push(Arc::clone(snap));
                                    }
                                }
                            }
                        }
                    }
                }
                out.sort_unstable_by_key(|s| s.entity_id);
                return out;
            }
        }

        for shard in &self.shards {
            let map = shard.read().expect("entity dir poisoned");
            for (&eid, entry) in map.iter() {
                if eid == exclude_entity_id || dim_filter.is_some_and(|d| entry.snap.dim_id != d) {
                    continue;
                }
                let dx = entry.snap.pos.x - x;
                let dz = entry.snap.pos.z - z;
                if dx * dx + dz * dz <= max_range_sq {
                    out.push(Arc::clone(&entry.snap));
                }
            }
        }
        out.sort_unstable_by_key(|s| s.entity_id);
        out
    }

    /// Collects all snapshots within horizontal range squared of `(x, z)`, sorted by `entity_id`
    /// so every viewer builds deterministic tracking packets regardless of shard layout.
    pub fn query_range_sorted(
        &self,
        exclude_entity_id: i32,
        x: f64,
        z: f64,
        max_range_sq: f64,
    ) -> Vec<EntitySnapshot> {
        self.query_range_sorted_arc(exclude_entity_id, x, z, max_range_sq)
            .into_iter()
            .map(|s| (*s).clone())
            .collect()
    }

    pub fn all_players(&self) -> Vec<Arc<EntitySnapshot>> {
        let mut out = Vec::new();
        for shard in &self.players {
            let map = shard.read().expect("entity players dir poisoned");
            out.extend(map.values().cloned());
        }
        out
    }

    pub fn find_player_by_uuid(&self, uuid: Uuid) -> Option<Arc<EntitySnapshot>> {
        for shard in &self.players {
            let map = shard.read().expect("entity players dir poisoned");
            if let Some(found) = map.values().find(|s| s.uuid == uuid) {
                return Some(Arc::clone(found));
            }
        }
        None
    }

    pub fn find_player_by_conn(&self, conn_id: u64) -> Option<Arc<EntitySnapshot>> {
        for shard in &self.players {
            let map = shard.read().expect("entity players dir poisoned");
            if let Some(found) = map.values().find(|s| s.conn_id == conn_id) {
                return Some(Arc::clone(found));
            }
        }
        None
    }

    pub fn find_entity_by_uuid(&self, uuid: Uuid) -> Option<Arc<EntitySnapshot>> {
        if let Some(p) = self.find_player_by_uuid(uuid) {
            return Some(p);
        }
        for shard in &self.shards {
            let map = shard.read().expect("entity dir poisoned");
            if let Some(found) = map.values().find(|e| e.snap.uuid == uuid) {
                return Some(Arc::clone(&found.snap));
            }
        }
        None
    }

    pub fn all_sorted(&self) -> Vec<EntitySnapshot> {
        let mut out = Vec::new();
        for shard in &self.shards {
            let map = shard.read().expect("entity dir poisoned");
            for (_, entry) in map.iter() {
                out.push((*entry.snap).clone());
            }
        }
        out.sort_unstable_by_key(|s| s.entity_id);
        out
    }
}
