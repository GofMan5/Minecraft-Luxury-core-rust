//! 64-shard concurrent entity visibility directory (`ShardedEntityDirectory`).
//!
//! Allows every region to publish owned player/entity snapshots and query nearby entities
//! across region borders with minimal lock contention and deterministic ID ordering.

use std::fmt;
use std::sync::RwLock;

use lux_core::{ChunkPos, GameType, Vec3};
use lux_jcompat::IntOpenHashMap;
use lux_protocol::packets::common::HumanoidArm;
use lux_protocol::packets::play::EntityDataEntry;
use uuid::Uuid;

use crate::server::network::connection::ConnRef;

const SHARDS: usize = 64;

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

/// 64-shard `IntOpenHashMap` directory keyed by `entity_id`.
pub struct ShardedEntityDirectory {
    shards: Vec<RwLock<IntOpenHashMap<EntitySnapshot>>>,
}

impl Default for ShardedEntityDirectory {
    fn default() -> Self {
        Self::new()
    }
}

impl ShardedEntityDirectory {
    pub fn new() -> Self {
        let mut shards = Vec::with_capacity(SHARDS);
        for _ in 0..SHARDS {
            shards.push(RwLock::new(IntOpenHashMap::new()));
        }
        Self { shards }
    }

    #[inline]
    fn shard_idx(entity_id: i32) -> usize {
        (entity_id as u32).wrapping_mul(0x9E37_79B9) as usize & (SHARDS - 1)
    }

    pub fn upsert(&self, snap: EntitySnapshot) {
        let idx = Self::shard_idx(snap.entity_id);
        let mut map = self.shards[idx].write().expect("entity dir poisoned");
        map.insert(snap.entity_id, snap);
    }

    pub fn remove(&self, entity_id: i32) {
        let idx = Self::shard_idx(entity_id);
        let mut map = self.shards[idx].write().expect("entity dir poisoned");
        map.remove(&entity_id);
    }

    pub fn get(&self, entity_id: i32) -> Option<EntitySnapshot> {
        let idx = Self::shard_idx(entity_id);
        let map = self.shards[idx].read().expect("entity dir poisoned");
        map.get(&entity_id).cloned()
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
        let mut out = Vec::new();
        for shard in &self.shards {
            let map = shard.read().expect("entity dir poisoned");
            for (&eid, snap) in map.iter() {
                if eid == exclude_entity_id {
                    continue;
                }
                let dx = snap.pos.x - x;
                let dz = snap.pos.z - z;
                if dx * dx + dz * dz <= max_range_sq {
                    out.push(snap.clone());
                }
            }
        }
        out.sort_unstable_by_key(|s| s.entity_id);
        out
    }

    pub fn all_sorted(&self) -> Vec<EntitySnapshot> {
        let mut out = Vec::new();
        for shard in &self.shards {
            let map = shard.read().expect("entity dir poisoned");
            for (_, snap) in map.iter() {
                out.push(snap.clone());
            }
        }
        out.sort_unstable_by_key(|s| s.entity_id);
        out
    }
}
