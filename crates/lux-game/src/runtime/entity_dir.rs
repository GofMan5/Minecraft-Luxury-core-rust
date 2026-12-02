//! 64-shard concurrent entity visibility directory (`ShardedEntityDirectory`).
//!
//! Allows every region to publish owned player/entity snapshots and query nearby entities
//! across region borders with minimal lock contention and deterministic ID ordering.

use std::fmt;
use std::sync::{Arc, RwLock};

use lux_core::{ChunkPos, GameType, Vec3};
use lux_jcompat::{IntOpenHashMap, LongOpenHashMap};
use lux_protocol::packets::common::HumanoidArm;
use lux_protocol::packets::play::EntityDataEntry;
use uuid::Uuid;

use crate::server::network::connection::ConnRef;

const SHARDS: usize = 64;
const CELL_SHIFT: i32 = 5; // 32x32 block spatial cells (2x2 chunks)

/// Immutable snapshot of a player/entity visible to nearby viewers across regions.
#[derive(Clone)]
pub struct EntitySnapshot {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub name: String,
    pub is_player: bool,
    pub entity_type_id: i32,
    pub extra_data: i32,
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
    pub sim_data: Vec<EntityDataEntry>,
    pub chunk: ChunkPos,
    pub conn_id: u64,
    pub conn: Option<ConnRef>,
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

/// 64-shard `IntOpenHashMap` directory keyed by `entity_id`, paired with a sharded spatial
/// cell grid (`CELL_SHIFT = 5`, 32x32 blocks) for `O(local)` tracking queries and a player index.
pub struct ShardedEntityDirectory {
    shards: Vec<RwLock<IntOpenHashMap<DirectoryEntry>>>,
    spatial: Vec<RwLock<LongOpenHashMap<Vec<Arc<EntitySnapshot>>>>>,
    players: RwLock<IntOpenHashMap<Arc<EntitySnapshot>>>,
}

impl Default for ShardedEntityDirectory {
    fn default() -> Self {
        Self::new()
    }
}

impl ShardedEntityDirectory {
    pub fn new() -> Self {
        let mut shards = Vec::with_capacity(SHARDS);
        let mut spatial = Vec::with_capacity(SHARDS);
        for _ in 0..SHARDS {
            shards.push(RwLock::new(IntOpenHashMap::new()));
            spatial.push(RwLock::new(LongOpenHashMap::new()));
        }
        Self {
            shards,
            spatial,
            players: RwLock::new(IntOpenHashMap::new()),
        }
    }

    #[inline]
    fn shard_idx(entity_id: i32) -> usize {
        (entity_id as u32).wrapping_mul(0x9E37_79B9) as usize & (SHARDS - 1)
    }

    #[inline]
    fn spatial_idx(cell_key: i64) -> usize {
        ((cell_key as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize & (SHARDS - 1)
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
        // Lock order: `shards[idx]` -> `players` -> `spatial[..]`, matching `remove()` so concurrent
        // removes can never leave an orphaned ghost in `shards`/`spatial`.
        let mut map = self.shards[idx].write().expect("entity dir poisoned");
        if snap.is_player {
            self.players
                .write()
                .expect("entity players dir poisoned")
                .insert(eid, Arc::clone(&snap));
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
            let mut sp = self.spatial[Self::spatial_idx(new_cell)]
                .write()
                .expect("entity spatial dir poisoned");
            if let Some(bucket) = sp.get_mut(&new_cell) {
                if let Some(slot) = bucket.iter_mut().find(|s| s.entity_id == eid) {
                    *slot = snap;
                } else {
                    bucket.push(snap);
                }
            } else {
                sp.insert(new_cell, vec![snap]);
            }
        } else {
            if let Some(oc) = old_cell {
                let mut old_sp = self.spatial[Self::spatial_idx(oc)]
                    .write()
                    .expect("entity spatial dir poisoned");
                if let Some(bucket) = old_sp.get_mut(&oc) {
                    if let Some(pos) = bucket.iter().position(|s| s.entity_id == eid) {
                        bucket.swap_remove(pos);
                    }
                    if bucket.is_empty() {
                        old_sp.remove(&oc);
                    }
                }
            }
            let mut new_sp = self.spatial[Self::spatial_idx(new_cell)]
                .write()
                .expect("entity spatial dir poisoned");
            if let Some(bucket) = new_sp.get_mut(&new_cell) {
                bucket.push(snap);
            } else {
                new_sp.insert(new_cell, vec![snap]);
            }
        }
    }

    pub fn remove(&self, entity_id: i32) {
        let idx = Self::shard_idx(entity_id);
        let mut map = self.shards[idx].write().expect("entity dir poisoned");
        if let Some(removed) = map.remove(&entity_id) {
            if removed.snap.is_player {
                self.players
                    .write()
                    .expect("entity players dir poisoned")
                    .remove(&entity_id);
            }
            let oc = removed.cell_key;
            let mut sp = self.spatial[Self::spatial_idx(oc)]
                .write()
                .expect("entity spatial dir poisoned");
            if let Some(bucket) = sp.get_mut(&oc) {
                if let Some(pos) = bucket.iter().position(|s| s.entity_id == entity_id) {
                    bucket.swap_remove(pos);
                }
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

    /// Collects `Arc<EntitySnapshot>` references within horizontal range squared of `(x, z)`,
    /// sorted deterministically by `entity_id`. Uses spatial macro-cell lookup when bounded.
    pub fn query_range_sorted_arc(
        &self,
        exclude_entity_id: i32,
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
                        let sp = self.spatial[Self::spatial_idx(key)]
                            .read()
                            .expect("entity spatial dir poisoned");
                        if let Some(bucket) = sp.get(&key) {
                            for snap in bucket {
                                if snap.entity_id == exclude_entity_id {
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
                out.sort_unstable_by_key(|s| s.entity_id);
                return out;
            }
        }

        for shard in &self.shards {
            let map = shard.read().expect("entity dir poisoned");
            for (&eid, entry) in map.iter() {
                if eid == exclude_entity_id {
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
        let map = self.players.read().expect("entity players dir poisoned");
        map.values().cloned().collect()
    }

    pub fn find_player_by_uuid(&self, uuid: Uuid) -> Option<Arc<EntitySnapshot>> {
        let map = self.players.read().expect("entity players dir poisoned");
        map.values().find(|s| s.uuid == uuid).map(Arc::clone)
    }

    pub fn find_player_by_conn(&self, conn_id: u64) -> Option<Arc<EntitySnapshot>> {
        let map = self.players.read().expect("entity players dir poisoned");
        map.values().find(|s| s.conn_id == conn_id).map(Arc::clone)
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
