//! port: net.minecraft.world.level.ServerExplosion @26.3
//!
//! Raymarched explosion destruction & exposure-scaled entity damage/knockback executed cleanly
//! over `ShardedChunkStore` across region boundaries.

use indexmap::IndexSet;
use lux_core::{AABB, BlockPos, Identifier, ItemStack, Vec3};
use lux_jcompat::mth;
use lux_jcompat::random::{LegacyRandomSource, RandomSource};

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::world::level::block::drops::compute_block_drops;
use crate::world::level::block_state_props::{block_behaviour, collision_shape, is_air};
use crate::world::level::lighting::threaded_level_light_engine::ChunkLightUpdate;
use crate::world::phys::voxel_shape::raycast_blocks;

#[derive(Debug, Clone)]
pub struct ExplosionEntityTarget {
    pub entity_id: i32,
    pub conn_id: Option<u64>,
    pub aabb: AABB,
    pub eye_pos: Vec3,
    pub ignore_explosion: bool,
    pub knockback_resistance: f64,
}

#[derive(Debug, Clone)]
pub struct ExplosionEntityHit {
    pub entity_id: i32,
    pub conn_id: Option<u64>,
    pub damage: f32,
    pub knockback: Vec3,
}

pub struct ExplosionResult {
    pub center: Vec3,
    pub radius: f32,
    pub destroyed: Vec<BlockPos>,
    pub changed_blocks: Vec<(BlockPos, u16)>,
    pub light_updates: Vec<ChunkLightUpdate>,
    pub spawned_drops: Vec<(Vec3, ItemStack)>,
    pub entity_hits: Vec<ExplosionEntityHit>,
}

/// Executes vanilla 16x16x16 grid explosion raymarch and entity exposure calculation.
pub fn run_explosion(
    chunks: &ShardedChunkStore,
    targets: &[ExplosionEntityTarget],
    center: Vec3,
    radius: f32,
    seed: i64,
    breaks_blocks: bool,
) -> ExplosionResult {
    let mut rng = LegacyRandomSource::new(seed ^ center.x.to_bits().cast_signed());
    let mut to_blow: IndexSet<BlockPos> = IndexSet::new();

    if breaks_blocks && radius >= 0.05 {
        for xx in 0..16 {
            for yy in 0..16 {
                for zz in 0..16 {
                    if xx == 0 || xx == 15 || yy == 0 || yy == 15 || zz == 0 || zz == 15 {
                        let mut xd = (xx as f64 / 15.0) * 2.0 - 1.0;
                        let mut yd = (yy as f64 / 15.0) * 2.0 - 1.0;
                        let mut zd = (zz as f64 / 15.0) * 2.0 - 1.0;
                        let d = (xd * xd + yd * yd + zd * zd).sqrt();
                        if d < 1.0e-12 {
                            continue;
                        }
                        xd /= d;
                        yd /= d;
                        zd /= d;
                        let mut rem = radius * (0.7 + rng.next_float() * 0.6);
                        let mut xp = center.x;
                        let mut yp = center.y;
                        let mut zp = center.z;
                        while rem > 0.0 {
                            let bp = BlockPos::new(mth::floor(xp), mth::floor(yp), mth::floor(zp));
                            if bp.y < -64 || bp.y >= 320 {
                                break;
                            }
                            let st = chunks.get_block_state_at(bp);
                            if !is_air(st) {
                                let beh = block_behaviour(st);
                                rem -= (beh.explosion_resistance + 0.3) * 0.3;
                            }
                            if rem > 0.0 && !is_air(st) {
                                let beh = block_behaviour(st);
                                if beh.hardness >= 0.0 {
                                    to_blow.insert(bp);
                                }
                            }
                            rem -= 0.225_000_01;
                            xp += xd * 0.3;
                            yp += yd * 0.3;
                            zp += zd * 0.3;
                        }
                    }
                }
            }
        }
    }

    let destroyed: Vec<BlockPos> = to_blow.into_iter().collect();
    let mut spawned_drops = Vec::new();
    let mut batch_edits = Vec::with_capacity(destroyed.len());
    let dummy_pick = ItemStack::new(Identifier::vanilla("diamond_pickaxe"), 1);
    for (idx, &bp) in destroyed.iter().enumerate() {
        let old = chunks.get_block_state_at(bp);
        if (idx % 4) == 0 {
            for stack in compute_block_drops(old, &dummy_pick, false) {
                spawned_drops.push((
                    Vec3::new(
                        f64::from(bp.x) + 0.5,
                        f64::from(bp.y) + 0.5,
                        f64::from(bp.z) + 0.5,
                    ),
                    stack,
                ));
            }
        }
        batch_edits.push((bp, 0u16, None));
    }

    let (changed_blocks, light_updates) = if batch_edits.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        chunks.apply_block_batch(&batch_edits)
    };

    // Entity exposure damage & knockback
    let mut entity_hits = Vec::new();
    let double_r = f64::from(radius) * 2.0;
    if double_r > 1.0e-5 {
        for t in targets {
            if t.ignore_explosion {
                continue;
            }
            let dist_sq = (t.aabb.min_x + t.aabb.max_x) * 0.5 - center.x;
            let dy_c = t.aabb.min_y - center.y;
            let dz_c = (t.aabb.min_z + t.aabb.max_z) * 0.5 - center.z;
            let dist = (dist_sq * dist_sq + dy_c * dy_c + dz_c * dz_c).sqrt() / double_r;
            if dist > 1.0 {
                continue;
            }
            let dir_x = t.eye_pos.x - center.x;
            let dir_y = t.eye_pos.y - center.y;
            let dir_z = t.eye_pos.z - center.z;
            let dir_len = (dir_x * dir_x + dir_y * dir_y + dir_z * dir_z).sqrt();
            let norm_dir = if dir_len > 1.0e-8 {
                Vec3::new(dir_x / dir_len, dir_y / dir_len, dir_z / dir_len)
            } else {
                Vec3::new(0.0, 1.0, 0.0)
            };
            let exposure = seen_percent(center, &t.aabb, chunks);
            let impact = (1.0 - dist) * f64::from(exposure);
            let damage = ((impact * impact + impact) / 2.0 * 7.0 * double_r + 1.0) as f32;
            let kb_power = impact * (1.0 - t.knockback_resistance).clamp(0.0, 1.0);
            let knockback = Vec3::new(
                norm_dir.x * kb_power,
                norm_dir.y * kb_power,
                norm_dir.z * kb_power,
            );
            entity_hits.push(ExplosionEntityHit {
                entity_id: t.entity_id,
                conn_id: t.conn_id,
                damage,
                knockback,
            });
        }
    }

    ExplosionResult {
        center,
        radius,
        destroyed,
        changed_blocks,
        light_updates,
        spawned_drops,
        entity_hits,
    }
}

/// Mojang `ServerExplosion#getSeenPercent` visibility sampling over target bounding box.
pub fn seen_percent(center: Vec3, bb: &AABB, chunks: &ShardedChunkStore) -> f32 {
    let xs = 1.0 / ((bb.max_x - bb.min_x) * 2.0 + 1.0);
    let ys = 1.0 / ((bb.max_y - bb.min_y) * 2.0 + 1.0);
    let zs = 1.0 / ((bb.max_z - bb.min_z) * 2.0 + 1.0);
    if xs < 0.0 || ys < 0.0 || zs < 0.0 {
        return 0.0;
    }
    let x_offset = (1.0 - (1.0 / xs).floor() * xs) / 2.0;
    let z_offset = (1.0 - (1.0 / zs).floor() * zs) / 2.0;
    let mut hits = 0i32;
    let mut count = 0i32;

    let mut xx: f64 = 0.0;
    while xx <= 1.0 + 1.0e-9 {
        let mut yy: f64 = 0.0;
        while yy <= 1.0 + 1.0e-9 {
            let mut zz: f64 = 0.0;
            while zz <= 1.0 + 1.0e-9 {
                let x = mth::lerp(xx.min(1.0), bb.min_x, bb.max_x) + x_offset;
                let y = mth::lerp(yy.min(1.0), bb.min_y, bb.max_y);
                let z = mth::lerp(zz.min(1.0), bb.min_z, bb.max_z) + z_offset;
                let from = Vec3::new(x, y, z);
                if raycast_blocks(
                    |p| collision_shape(chunks.get_block_state_at(p)),
                    from,
                    center,
                )
                .is_none()
                {
                    hits += 1;
                }
                count += 1;
                zz += zs;
            }
            yy += ys;
        }
        xx += xs;
    }
    if count == 0 {
        0.0
    } else {
        hits as f32 / count as f32
    }
}
