//! port: net.minecraft.world.level.NaturalSpawner @26.3
//!
//! Deterministic per-region natural mob spawning & despawning respecting category caps,
//! player spawn exclusion radius (`>= 24` blocks), despawn radius (`> 128` blocks), and light levels.

use lux_core::{BlockPos, ChunkPos, Vec3};
use lux_jcompat::mth;
use lux_jcompat::random::{LegacyRandomSource, RandomSource};

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::world::entity::mob::{MobCategory, MobState, lookup_mob_species};
use crate::world::level::block_state_props::{block_name, collision_boxes, is_air};

pub struct NaturalSpawner {
    pub rng: LegacyRandomSource,
    pub tick_counter: u64,
}

impl NaturalSpawner {
    pub fn new(seed: i64) -> Self {
        Self {
            rng: LegacyRandomSource::new(seed),
            tick_counter: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick_spawn(
        &mut self,
        chunks: &ShardedChunkStore,
        owned_chunks: &[ChunkPos],
        player_positions: &[Vec3],
        existing_mobs: &[(MobCategory, Vec3, bool)],
        day_time: i64,
        do_mob_spawning: bool,
        next_id: &mut impl FnMut() -> i32,
    ) -> Vec<MobState> {
        self.tick_counter += 1;
        if !do_mob_spawning || owned_chunks.is_empty() || player_positions.is_empty() {
            return Vec::new();
        }
        // Check spawns every 20 ticks to stay fast while matching category caps
        if !self.tick_counter.is_multiple_of(20) {
            return Vec::new();
        }

        let chunk_count = owned_chunks.len().max(1);
        let monster_cap = (MobCategory::Monster.max_per_region_chunk_cap() * chunk_count) / 289;
        let creature_cap = (MobCategory::Creature.max_per_region_chunk_cap() * chunk_count) / 289;

        let cur_monsters = existing_mobs
            .iter()
            .filter(|(c, _, _)| *c == MobCategory::Monster)
            .count();
        let cur_creatures = existing_mobs
            .iter()
            .filter(|(c, _, _)| *c == MobCategory::Creature)
            .count();

        let tod = day_time.rem_euclid(24000);
        let is_night = (13000..23500).contains(&tod);
        let mut spawned = Vec::new();

        // Pick deterministic candidate chunk from owned chunks
        let cidx = self.rng.next_int_bounded(owned_chunks.len() as i32) as usize;
        let cp = owned_chunks[cidx];
        let lx = self.rng.next_int_bounded(16);
        let lz = self.rng.next_int_bounded(16);
        let wx = cp.x * 16 + lx;
        let wz = cp.z * 16 + lz;

        // Scan down from y=0..-64 (superflat/low) or top surface
        let Some(spawn_pos) = find_surface_spawn(chunks, wx, wz) else {
            return spawned;
        };
        let pos_vec = Vec3::new(
            f64::from(spawn_pos.x) + 0.5,
            f64::from(spawn_pos.y),
            f64::from(spawn_pos.z) + 0.5,
        );

        // Must be >= 24 blocks away from all players and < 128 blocks from at least one player
        let min_d2 = player_positions
            .iter()
            .map(|p| p.distance_to_sqr(&pos_vec))
            .reduce(f64::min)
            .unwrap_or(f64::MAX);
        if !(24.0 * 24.0..=128.0 * 128.0).contains(&min_d2) {
            return spawned;
        }

        let block_light = chunks.get_block_light(spawn_pos);
        if is_night && cur_monsters < monster_cap.max(4) && block_light == 0 {
            let pool = ["zombie", "skeleton", "creeper", "spider"];
            let sp_name = pool[self.rng.next_int_bounded(pool.len() as i32) as usize];
            if let Some(sp) = lookup_mob_species(sp_name) {
                let id = next_id();
                let seed = self.rng.next_long();
                spawned.push(MobState::new(id, uuid::Uuid::new_v4(), pos_vec, sp, seed));
            }
        } else if !is_night
            && cur_creatures < creature_cap.max(2)
            && self.tick_counter.is_multiple_of(200)
        {
            let below_name = block_name(chunks.get_block_state_at(spawn_pos.offset(0, -1, 0)));
            if below_name == "minecraft:grass_block" {
                let pool = ["pig", "cow", "sheep", "chicken"];
                let sp_name = pool[self.rng.next_int_bounded(pool.len() as i32) as usize];
                if let Some(sp) = lookup_mob_species(sp_name) {
                    let id = next_id();
                    let seed = self.rng.next_long();
                    spawned.push(MobState::new(id, uuid::Uuid::new_v4(), pos_vec, sp, seed));
                }
            }
        }

        spawned
    }
}

pub fn should_despawn(mob: &MobState, player_positions: &[Vec3]) -> bool {
    if mob.persistent || player_positions.is_empty() {
        return false;
    }
    let min_d2 = player_positions
        .iter()
        .map(|p| p.distance_to_sqr(&mob.living.entity.pos))
        .reduce(f64::min)
        .unwrap_or(0.0);
    min_d2 > 128.0 * 128.0
}

fn find_surface_spawn(chunks: &ShardedChunkStore, wx: i32, wz: i32) -> Option<BlockPos> {
    let cp = ChunkPos::new(wx >> 4, wz >> 4);
    let pc = chunks.get_ready(cp)?;
    let lx = (wx & 15) as usize;
    let lz = (wz & 15) as usize;
    for y in (-63..=120).rev() {
        let below = pc.chunk.get_block_state(lx, y - 1, lz);
        if collision_boxes(below).is_empty() {
            continue;
        }
        let feet = pc.chunk.get_block_state(lx, y, lz);
        let head = pc.chunk.get_block_state(lx, y + 1, lz);
        if is_air(feet) && is_air(head) {
            return Some(BlockPos::new(wx, y, wz));
        }
    }
    None
}

#[allow(dead_code)]
fn _mth_floor_ref() -> i32 {
    mth::floor(0.0)
}
