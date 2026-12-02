//! port: net.minecraft.world.entity.Entity @26.3

use lux_core::{Axis, BlockPos, ChunkPos, Vec3};
use lux_data::entity_data::entity as ed;
use lux_protocol::packets::play::{EntityDataEntry, EntityDataValue};
use uuid::Uuid;

use crate::runtime::chunk_store::{ChunkBlockReader, ShardedChunkStore};
use crate::world::level::block_state_props::collision_boxes;
use crate::world::phys::voxel_shape::VoxelShape;

pub mod flags {
    pub const ON_FIRE: u8 = 0;
    pub const SHIFT_KEY_DOWN: u8 = 1;
    pub const SPRINTING: u8 = 3;
    pub const SWIMMING: u8 = 4;
    pub const INVISIBLE: u8 = 5;
    pub const GLOWING: u8 = 6;
    pub const FALL_FLYING: u8 = 7;
}

/// Base entity state (`net.minecraft.world.entity.Entity`).
#[derive(Debug, Clone)]
pub struct Entity {
    pub id: i32,
    pub uuid: Uuid,
    pub pos: Vec3,
    pub xo: f64,
    pub yo: f64,
    pub zo: f64,
    pub delta_movement: Vec3,
    pub y_rot: f32,
    pub x_rot: f32,
    pub y_rot_o: f32,
    pub x_rot_o: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub vertical_collision: bool,
    pub vertical_collision_below: bool,
    pub fall_distance: f64,
    pub tick_count: i32,
    pub shared_flags: i8,
    pub pose: i32,
    pub removed: bool,
    pub tags: Vec<String>,
    pub custom_name: Option<String>,
}

impl Entity {
    pub fn new(id: i32, uuid: Uuid, pos: Vec3) -> Self {
        Self {
            id,
            uuid,
            pos,
            xo: pos.x,
            yo: pos.y,
            zo: pos.z,
            delta_movement: Vec3::ZERO,
            y_rot: 0.0,
            x_rot: 0.0,
            y_rot_o: 0.0,
            x_rot_o: 0.0,
            on_ground: false,
            horizontal_collision: false,
            vertical_collision: false,
            vertical_collision_below: false,
            fall_distance: 0.0,
            tick_count: 0,
            shared_flags: 0,
            pose: 0,
            removed: false,
            tags: Vec::new(),
            custom_name: None,
        }
    }

    pub fn chunk_pos(&self) -> ChunkPos {
        ChunkPos::new(
            lux_jcompat::mth::floor(self.pos.x) >> 4,
            lux_jcompat::mth::floor(self.pos.z) >> 4,
        )
    }

    /// Axis-aligned bounding box around foot position `self.pos` with given width and height.
    pub fn bounding_box_with_size(&self, width: f64, height: f64) -> lux_core::AABB {
        let hw = width * 0.5;
        lux_core::AABB::new(
            self.pos.x - hw,
            self.pos.y,
            self.pos.z - hw,
            self.pos.x + hw,
            self.pos.y + height,
            self.pos.z + hw,
        )
    }

    /// Standard player/humanoid bounding box (`0.6 x 1.8`).
    pub fn bounding_box(&self) -> lux_core::AABB {
        let h = if self.is_shift_key_down() { 1.5 } else { 1.8 };
        self.bounding_box_with_size(0.6, h)
    }

    /// `Entity#collide` + `Entity#move`: resolves voxel `VoxelShape` collisions across
    /// `Y -> X -> Z` (with `step_height` step-up), updating position, ground state, and collision flags.
    pub fn collide_movement(
        start_aabb: lux_core::AABB,
        delta: Vec3,
        step_height: f64,
        on_ground: bool,
        chunks: &ShardedChunkStore,
    ) -> Vec3 {
        let mut reader = ChunkBlockReader::new(chunks);
        Self::collide_movement_with_reader(start_aabb, delta, step_height, on_ground, &mut reader)
    }

    /// Cached variant sharing `reader` across entities in the same `RegionWorld` tick.
    pub fn collide_movement_with_reader(
        mut start_aabb: lux_core::AABB,
        delta: Vec3,
        step_height: f64,
        on_ground: bool,
        reader: &mut ChunkBlockReader<'_>,
    ) -> Vec3 {
        let dx_in = if delta.x.is_finite() {
            delta.x.clamp(-16.0, 16.0)
        } else {
            0.0
        };
        let dy_in = if delta.y.is_finite() {
            delta.y.clamp(-16.0, 16.0)
        } else {
            0.0
        };
        let dz_in = if delta.z.is_finite() {
            delta.z.clamp(-16.0, 16.0)
        } else {
            0.0
        };
        let delta = Vec3::new(dx_in, dy_in, dz_in);
        if delta.x == 0.0 && delta.y == 0.0 && delta.z == 0.0 {
            return Vec3::ZERO;
        }

        // Fast-path for resting ground gravity checks (horizontal delta == 0, small negative dy):
        // scan only the 1..4 columns directly underfoot, grouped by chunk and skipping air sections.
        if on_ground && delta.x == 0.0 && delta.z == 0.0 && delta.y < 0.0 && delta.y >= -0.25 {
            let min_fx = lux_jcompat::mth::floor(start_aabb.min_x + 1.0e-7);
            let max_fx = lux_jcompat::mth::floor(start_aabb.max_x - 1.0e-7);
            let min_fz = lux_jcompat::mth::floor(start_aabb.min_z + 1.0e-7);
            let max_fz = lux_jcompat::mth::floor(start_aabb.max_z - 1.0e-7);
            let fy_bot = lux_jcompat::mth::floor(start_aabb.min_y + delta.y - 0.5) - 1;
            let fy_top = lux_jcompat::mth::floor(start_aabb.min_y + 1.0e-7);
            let min_cx = min_fx >> 4;
            let max_cx = max_fx >> 4;
            let min_cz = min_fz >> 4;
            let max_cz = max_fz >> 4;
            let mut rem_y = delta.y;
            for cx in min_cx..=max_cx {
                let x_lo = (cx << 4).max(min_fx);
                let x_hi = ((cx << 4) + 15).min(max_fx);
                for cz in min_cz..=max_cz {
                    let z_lo = (cz << 4).max(min_fz);
                    let z_hi = ((cz << 4) + 15).min(max_fz);
                    let chunk = &reader.get_chunk(ChunkPos::new(cx, cz)).chunk;
                    let c_bot = fy_bot.max(chunk.min_y);
                    let c_top = fy_top.min(chunk.min_y + chunk.height - 1);
                    if c_bot > c_top {
                        continue;
                    }
                    let min_sec = ((c_bot - chunk.min_y) >> 4) as usize;
                    let max_sec = ((c_top - chunk.min_y) >> 4) as usize;
                    for s_idx in (min_sec..=max_sec).rev() {
                        let sec = chunk.section(s_idx);
                        if sec.has_only_air() {
                            continue;
                        }
                        let sec_base_y = chunk.min_y + (s_idx as i32) * 16;
                        let sy_lo = c_bot.max(sec_base_y);
                        let sy_hi = c_top.min(sec_base_y + 15);
                        for bx in x_lo..=x_hi {
                            let lx = (bx & 15) as u32;
                            for bz in z_lo..=z_hi {
                                let lz = (bz & 15) as u32;
                                for by in (sy_lo..=sy_hi).rev() {
                                    let ly = (by - sec_base_y) as u32;
                                    let boxes = collision_boxes(sec.get_block_state(lx, ly, lz));
                                    if !boxes.is_empty() {
                                        rem_y = VoxelShape::collide_boxes_axis(
                                            boxes,
                                            Axis::Y,
                                            BlockPos::new(bx, by, bz),
                                            &start_aabb,
                                            rem_y,
                                        );
                                        if rem_y.abs() < 1.0e-7 {
                                            return Vec3::ZERO;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if rem_y == 0.0 {
                return Vec3::ZERO;
            }
        }

        let sweep = start_aabb.expand_towards_vec(&delta).inflate(1.0e-3);
        let min_bx = lux_jcompat::mth::floor(sweep.min_x);
        let max_bx = lux_jcompat::mth::floor(sweep.max_x);
        let min_by = lux_jcompat::mth::floor(sweep.min_y) - 1;
        let max_by = lux_jcompat::mth::floor(sweep.max_y + step_height.max(0.0));
        let min_bz = lux_jcompat::mth::floor(sweep.min_z);
        let max_bz = lux_jcompat::mth::floor(sweep.max_z);

        let mut inline_buf: [(BlockPos, &'static [[f64; 6]]); 64] = [(BlockPos::ZERO, &[]); 64];
        let mut inline_len = 0usize;
        let mut extra_shapes: Vec<(BlockPos, &'static [[f64; 6]])> = Vec::new();

        let min_cx = min_bx >> 4;
        let max_cx = max_bx >> 4;
        let min_cz = min_bz >> 4;
        let max_cz = max_bz >> 4;
        for cx in min_cx..=max_cx {
            let x_lo = (cx << 4).max(min_bx);
            let x_hi = ((cx << 4) + 15).min(max_bx);
            for cz in min_cz..=max_cz {
                let z_lo = (cz << 4).max(min_bz);
                let z_hi = ((cz << 4) + 15).min(max_bz);
                let chunk = &reader.get_chunk(ChunkPos::new(cx, cz)).chunk;
                let c_bot = min_by.max(chunk.min_y);
                let c_top = max_by.min(chunk.min_y + chunk.height - 1);
                if c_bot > c_top {
                    continue;
                }
                let min_sec = ((c_bot - chunk.min_y) >> 4) as usize;
                let max_sec = ((c_top - chunk.min_y) >> 4) as usize;
                for s_idx in min_sec..=max_sec {
                    let sec = chunk.section(s_idx);
                    if sec.has_only_air() {
                        continue;
                    }
                    let sec_base_y = chunk.min_y + (s_idx as i32) * 16;
                    let sy_lo = c_bot.max(sec_base_y);
                    let sy_hi = c_top.min(sec_base_y + 15);
                    for bx in x_lo..=x_hi {
                        let lx = (bx & 15) as u32;
                        for bz in z_lo..=z_hi {
                            let lz = (bz & 15) as u32;
                            for by in sy_lo..=sy_hi {
                                let ly = (by - sec_base_y) as u32;
                                let boxes = collision_boxes(sec.get_block_state(lx, ly, lz));
                                if !boxes.is_empty() {
                                    let bp = BlockPos::new(bx, by, bz);
                                    if inline_len < inline_buf.len() {
                                        inline_buf[inline_len] = (bp, boxes);
                                        inline_len += 1;
                                    } else {
                                        if extra_shapes.is_empty() {
                                            extra_shapes.extend_from_slice(&inline_buf);
                                        }
                                        extra_shapes.push((bp, boxes));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let shapes: &[(BlockPos, &'static [[f64; 6]])] = if extra_shapes.is_empty() {
            &inline_buf[..inline_len]
        } else {
            &extra_shapes
        };

        let collide_axis_all = |axis: Axis, mover: &lux_core::AABB, mut d: f64| -> f64 {
            for &(bp, boxes) in shapes {
                d = VoxelShape::collide_boxes_axis(boxes, axis, bp, mover, d);
                if d.abs() < 1.0e-7 {
                    return 0.0;
                }
            }
            d
        };

        let orig_aabb = start_aabb;
        let dx_first = delta.x.abs() < delta.z.abs();
        let dy = if delta.y != 0.0 {
            let y_out = collide_axis_all(Axis::Y, &start_aabb, delta.y);
            start_aabb = start_aabb.move_xyz(0.0, y_out, 0.0);
            y_out
        } else {
            0.0
        };
        let (dx, dz) = if dx_first {
            let z_out = collide_axis_all(Axis::Z, &start_aabb, delta.z);
            start_aabb = start_aabb.move_xyz(0.0, 0.0, z_out);
            let x_out = collide_axis_all(Axis::X, &start_aabb, delta.x);
            (x_out, z_out)
        } else {
            let x_out = collide_axis_all(Axis::X, &start_aabb, delta.x);
            start_aabb = start_aabb.move_xyz(x_out, 0.0, 0.0);
            let z_out = collide_axis_all(Axis::Z, &start_aabb, delta.z);
            (x_out, z_out)
        };

        let plain = Vec3::new(dx, dy, dz);
        let horiz_collided = (dx - delta.x).abs() > 1.0e-7 || (dz - delta.z).abs() > 1.0e-7;
        let touched_ground = on_ground || (dy != delta.y && delta.y < 0.0);

        if step_height > 0.0 && touched_ground && horiz_collided {
            // Try stepping up by `step_height` from original `min_y`, preserving diagonal axis priority
            let mut step_box = orig_aabb;
            let step_up = collide_axis_all(Axis::Y, &step_box, step_height);
            step_box = step_box.move_xyz(0.0, step_up, 0.0);
            let (s_dx, s_dz) = if dx_first {
                let sz = collide_axis_all(Axis::Z, &step_box, delta.z);
                step_box = step_box.move_xyz(0.0, 0.0, sz);
                let sx = collide_axis_all(Axis::X, &step_box, delta.x);
                step_box = step_box.move_xyz(sx, 0.0, 0.0);
                (sx, sz)
            } else {
                let sx = collide_axis_all(Axis::X, &step_box, delta.x);
                step_box = step_box.move_xyz(sx, 0.0, 0.0);
                let sz = collide_axis_all(Axis::Z, &step_box, delta.z);
                step_box = step_box.move_xyz(0.0, 0.0, sz);
                (sx, sz)
            };
            let s_dy = collide_axis_all(Axis::Y, &step_box, -step_up + delta.y.min(0.0));
            let total_y = step_up + s_dy;
            let step_horiz = s_dx * s_dx + s_dz * s_dz;
            let plain_horiz = dx * dx + dz * dz;
            if step_horiz > plain_horiz + 1.0e-9 {
                return Vec3::new(s_dx, total_y, s_dz);
            }
        }
        plain
    }

    pub fn move_colliding(
        &mut self,
        delta: Vec3,
        width: f64,
        height: f64,
        step_height: f64,
        chunks: &ShardedChunkStore,
    ) -> Vec3 {
        let mut reader = ChunkBlockReader::new(chunks);
        self.move_colliding_with_reader(delta, width, height, step_height, &mut reader)
    }

    pub fn move_colliding_with_reader(
        &mut self,
        delta: Vec3,
        width: f64,
        height: f64,
        step_height: f64,
        reader: &mut ChunkBlockReader<'_>,
    ) -> Vec3 {
        let aabb = self.bounding_box_with_size(width, height);
        let resolved =
            Self::collide_movement_with_reader(aabb, delta, step_height, self.on_ground, reader);
        self.pos = Vec3::new(
            self.pos.x + resolved.x,
            self.pos.y + resolved.y,
            self.pos.z + resolved.z,
        );
        let x_eq = (delta.x - resolved.x).abs() <= 1.0e-6;
        let z_eq = (delta.z - resolved.z).abs() <= 1.0e-6;
        let y_eq = (delta.y - resolved.y).abs() <= 1.0e-6;
        self.horizontal_collision = !x_eq || !z_eq;
        self.vertical_collision = !y_eq;
        self.vertical_collision_below = !y_eq && delta.y < 0.0;
        self.on_ground = self.vertical_collision_below;
        if self.on_ground {
            self.fall_distance = 0.0;
        } else if resolved.y < 0.0 {
            self.fall_distance -= resolved.y;
        }
        resolved
    }

    pub fn set_shared_flag(&mut self, bit: u8, value: bool) {
        let mask = 1i8 << bit;
        if value {
            self.shared_flags |= mask;
        } else {
            self.shared_flags &= !mask;
        }
    }

    pub fn get_shared_flag(&self, bit: u8) -> bool {
        (self.shared_flags & (1i8 << bit)) != 0
    }

    pub fn is_shift_key_down(&self) -> bool {
        self.get_shared_flag(flags::SHIFT_KEY_DOWN)
    }

    pub fn is_sprinting(&self) -> bool {
        self.get_shared_flag(flags::SPRINTING)
    }

    pub fn tick_base(&mut self) {
        self.tick_count = self.tick_count.wrapping_add(1);
        self.xo = self.pos.x;
        self.yo = self.pos.y;
        self.zo = self.pos.z;
        self.y_rot_o = self.y_rot;
        self.x_rot_o = self.x_rot;
    }

    pub fn append_non_default_data(&self, out: &mut Vec<EntityDataEntry>) {
        if self.shared_flags != 0 {
            out.push(EntityDataEntry {
                index: ed::DATA_SHARED_FLAGS_ID.id,
                serializer: ed::DATA_SHARED_FLAGS_ID.serializer,
                value: EntityDataValue::Byte(self.shared_flags),
            });
        }
        if self.pose != 0 {
            out.push(EntityDataEntry {
                index: ed::DATA_POSE.id,
                serializer: ed::DATA_POSE.serializer,
                value: EntityDataValue::VarInt(self.pose),
            });
        }
    }
}
