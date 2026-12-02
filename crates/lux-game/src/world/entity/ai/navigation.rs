//! port: net.minecraft.world.entity.ai.navigation.PathNavigation @26.3
//!
//! PathNavigation, MoveControl, and LookControl for mobs moving over `ShardedChunkStore`.

use lux_core::{BlockPos, Vec3};
use lux_jcompat::mth;

use crate::runtime::chunk_store::{ChunkBlockReader, ShardedChunkStore};
use crate::world::level::pathfinder::PathFinder;
use crate::world::level::pathfinder::path::Path;

#[derive(Debug, Clone, Default)]
pub struct LookControl {
    pub wanted_pos: Option<Vec3>,
    pub y_max_rot_speed: f32,
    pub x_max_rot_angle: f32,
}

impl LookControl {
    pub fn set_look_at(&mut self, pos: Vec3) {
        self.wanted_pos = Some(pos);
        self.y_max_rot_speed = 10.0;
        self.x_max_rot_angle = 40.0;
    }

    pub fn tick(&mut self, eye_pos: Vec3, y_head_rot: &mut f32, x_rot: &mut f32, y_rot: &mut f32) {
        let Some(target) = self.wanted_pos.take() else {
            return;
        };
        let dx = target.x - eye_pos.x;
        let dy = target.y - eye_pos.y;
        let dz = target.z - eye_pos.z;
        let horiz = (dx * dx + dz * dz).sqrt();
        if horiz > 1.0e-5 {
            let yaw = (mth::atan2(dz, dx) as f32) * (180.0 / std::f32::consts::PI) - 90.0;
            *y_head_rot = rot_lerp(*y_head_rot, yaw, self.y_max_rot_speed.max(15.0));
            *y_rot = rot_lerp(*y_rot, *y_head_rot, 15.0);
        }
        let pitch = -((mth::atan2(dy, horiz) as f32) * (180.0 / std::f32::consts::PI));
        *x_rot = rot_lerp(
            *x_rot,
            pitch.clamp(-85.0, 85.0),
            self.x_max_rot_angle.max(20.0),
        );
    }
}

#[derive(Debug, Clone, Default)]
pub struct MoveControl {
    pub wanted: Option<Vec3>,
    pub speed_modifier: f64,
    pub want_jump: bool,
}

impl MoveControl {
    pub fn set_wanted_position(&mut self, pos: Vec3, speed_modifier: f64) {
        self.wanted = Some(pos);
        self.speed_modifier = speed_modifier;
    }

    pub fn stop(&mut self) {
        self.wanted = None;
        self.want_jump = false;
    }

    pub fn tick(
        &mut self,
        cur_pos: Vec3,
        on_ground: bool,
        base_speed: f64,
        y_rot: &mut f32,
        y_head_rot: &mut f32,
        delta: &mut Vec3,
    ) {
        let Some(target) = self.wanted else {
            return;
        };
        if !target.x.is_finite()
            || !target.y.is_finite()
            || !target.z.is_finite()
            || !cur_pos.x.is_finite()
            || !cur_pos.z.is_finite()
        {
            self.wanted = None;
            return;
        }
        let dx = target.x - cur_pos.x;
        let dy = target.y - cur_pos.y;
        let dz = target.z - cur_pos.z;
        let dist2 = dx * dx + dz * dz;
        if dist2 < 0.04 {
            self.wanted = None;
            return;
        }
        let yaw = (mth::atan2(dz, dx) as f32) * (180.0 / std::f32::consts::PI) - 90.0;
        *y_rot = rot_lerp(*y_rot, yaw, 30.0);
        *y_head_rot = *y_rot;

        let speed = (base_speed * self.speed_modifier).clamp(0.01, 0.75);
        let dist = dist2.sqrt();
        let nx = dx / dist;
        let nz = dz / dist;
        delta.x = nx * speed;
        delta.z = nz * speed;

        if dy > 0.5 && on_ground && dist2 < 4.0 {
            self.want_jump = true;
        }
        if self.want_jump && on_ground {
            delta.y = 0.42;
            self.want_jump = false;
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PathNavigation {
    pub path: Option<Path>,
    pub speed_modifier: f64,
    pub recompute_cooldown: i32,
    pub stuck_ticks: i32,
    pub last_pos: Vec3,
}

impl PathNavigation {
    pub fn is_done(&self) -> bool {
        self.path.as_ref().is_none_or(Path::is_done)
    }

    pub fn stop(&mut self) {
        self.path = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn move_to_pos(
        &mut self,
        chunks: &ShardedChunkStore,
        cur_pos: Vec3,
        target: BlockPos,
        mob_height: f32,
        can_swim: bool,
        avoid_water: bool,
        speed_modifier: f64,
        reach_dist: i32,
    ) -> bool {
        let mut reader = ChunkBlockReader::new(chunks);
        self.move_to_pos_with_reader(
            &mut reader,
            cur_pos,
            target,
            mob_height,
            can_swim,
            avoid_water,
            speed_modifier,
            reach_dist,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn move_to_pos_with_reader(
        &mut self,
        reader: &mut ChunkBlockReader<'_>,
        cur_pos: Vec3,
        target: BlockPos,
        mob_height: f32,
        can_swim: bool,
        avoid_water: bool,
        speed_modifier: f64,
        reach_dist: i32,
    ) -> bool {
        self.move_to_pos_sized_with_reader(
            reader,
            cur_pos,
            target,
            0.6,
            mob_height,
            can_swim,
            avoid_water,
            speed_modifier,
            reach_dist,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn move_to_pos_sized_with_reader(
        &mut self,
        reader: &mut ChunkBlockReader<'_>,
        cur_pos: Vec3,
        target: BlockPos,
        mob_width: f32,
        mob_height: f32,
        can_swim: bool,
        avoid_water: bool,
        speed_modifier: f64,
        reach_dist: i32,
    ) -> bool {
        let start = BlockPos::new(
            mth::floor(cur_pos.x),
            mth::floor(cur_pos.y),
            mth::floor(cur_pos.z),
        );
        let pf = PathFinder::default();
        if let Some(p) = pf.find_path_sized_with_reader(
            reader,
            start,
            target,
            mob_width,
            mob_height,
            can_swim,
            avoid_water,
            reach_dist,
        ) {
            self.path = Some(p);
            self.speed_modifier = speed_modifier;
            self.stuck_ticks = 0;
            true
        } else {
            self.recompute_cooldown = self.recompute_cooldown.max(10);
            false
        }
    }

    pub fn tick(&mut self, cur_pos: Vec3, move_ctrl: &mut MoveControl) {
        if self.recompute_cooldown > 0 {
            self.recompute_cooldown -= 1;
        }
        let Some(ref mut path) = self.path else {
            return;
        };
        if path.is_done() {
            self.path = None;
            return;
        }
        if let Some(wp) = path.current_entity_pos() {
            let dx = wp.x - cur_pos.x;
            let dz = wp.z - cur_pos.z;
            let dy = (wp.y - cur_pos.y).abs();
            if dx * dx + dz * dz < 0.36 && dy < 1.2 {
                path.advance();
            }
        }
        if let Some(wp) = path.current_entity_pos() {
            move_ctrl.set_wanted_position(wp, self.speed_modifier);
        } else {
            self.path = None;
            return;
        }

        let moved2 = (cur_pos.x - self.last_pos.x).powi(2) + (cur_pos.z - self.last_pos.z).powi(2);
        if moved2 < 1.0e-4 {
            self.stuck_ticks += 1;
            if self.stuck_ticks > 40 {
                self.path = None;
                move_ctrl.stop();
                self.stuck_ticks = 0;
            }
        } else {
            self.stuck_ticks = 0;
        }
        self.last_pos = cur_pos;
    }
}

pub fn rot_lerp(angle: f32, target: f32, max_delta: f32) -> f32 {
    let mut delta = mth::wrap_degrees(target - angle);
    if delta > max_delta {
        delta = max_delta;
    }
    if delta < -max_delta {
        delta = -max_delta;
    }
    angle + delta
}
