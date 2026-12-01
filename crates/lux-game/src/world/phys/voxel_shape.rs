//! port: net.minecraft.world.phys.shapes.VoxelShape @26.3

use lux_core::phys::{AABB, Vec3};
use lux_core::pos::{Axis, BlockPos, Direction};
use lux_jcompat::mth;

/// Local block-space axis-aligned shape (`[0.0..1.0]^3` unless protruding like fences/walls).
#[derive(Debug, Clone, PartialEq)]
pub struct VoxelShape {
    /// Boxes in local `[min_x, min_y, min_z, max_x, max_y, max_z]` coordinates.
    pub boxes: Vec<[f64; 6]>,
}

impl VoxelShape {
    pub fn empty() -> Self {
        Self { boxes: Vec::new() }
    }

    pub fn full_cube() -> Self {
        Self {
            boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }
    }

    /// Creates a single-box shape from pixel coordinates (`0.0..=16.0` -> `/ 16.0`).
    pub fn from_pixels(x0: f64, y0: f64, z0: f64, x1: f64, y1: f64, z1: f64) -> Self {
        Self {
            boxes: vec![[
                x0 / 16.0,
                y0 / 16.0,
                z0 / 16.0,
                x1 / 16.0,
                y1 / 16.0,
                z1 / 16.0,
            ]],
        }
    }

    pub fn from_boxes(boxes: Vec<[f64; 6]>) -> Self {
        Self { boxes }
    }

    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    pub fn is_full_cube(&self) -> bool {
        self.boxes.len() == 1 && self.boxes[0] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
    }

    pub fn world_aabbs(&self, pos: BlockPos) -> Vec<AABB> {
        let ox = f64::from(pos.x);
        let oy = f64::from(pos.y);
        let oz = f64::from(pos.z);
        self.boxes
            .iter()
            .map(|b| {
                AABB::new(
                    ox + b[0],
                    oy + b[1],
                    oz + b[2],
                    ox + b[3],
                    oy + b[4],
                    oz + b[5],
                )
            })
            .collect()
    }

    pub fn intersects(&self, pos: BlockPos, mover: &AABB) -> bool {
        let ox = f64::from(pos.x);
        let oy = f64::from(pos.y);
        let oz = f64::from(pos.z);
        self.boxes.iter().any(|b| {
            mover.intersects_bounds(
                ox + b[0],
                oy + b[1],
                oz + b[2],
                ox + b[3],
                oy + b[4],
                oz + b[5],
            )
        })
    }

    /// `Shapes#collide`: clamps `desired` displacement of `mover` along `axis` against `boxes` at `pos`.
    #[inline]
    pub fn collide_boxes_axis(
        boxes: &[[f64; 6]],
        axis: Axis,
        pos: BlockPos,
        mover: &AABB,
        mut desired: f64,
    ) -> f64 {
        if desired.abs() < 1.0E-7 || boxes.is_empty() {
            return desired;
        }
        let ox = f64::from(pos.x);
        let oy = f64::from(pos.y);
        let oz = f64::from(pos.z);
        const COLLIDE_EPS: f64 = 1.0E-7;

        for b in boxes {
            let bmin = [ox + b[0], oy + b[1], oz + b[2]];
            let bmax = [ox + b[3], oy + b[4], oz + b[5]];
            match axis {
                Axis::Y => {
                    if mover.max_x - COLLIDE_EPS > bmin[0]
                        && mover.min_x + COLLIDE_EPS < bmax[0]
                        && mover.max_z - COLLIDE_EPS > bmin[2]
                        && mover.min_z + COLLIDE_EPS < bmax[2]
                    {
                        if desired > 0.0 && mover.max_y <= bmin[1] + COLLIDE_EPS {
                            desired = desired.min(bmin[1] - mover.max_y).max(0.0);
                        } else if desired < 0.0 && mover.min_y >= bmax[1] - COLLIDE_EPS {
                            desired = desired.max(bmax[1] - mover.min_y).min(0.0);
                        }
                    }
                }
                Axis::X => {
                    if mover.max_y - COLLIDE_EPS > bmin[1]
                        && mover.min_y + COLLIDE_EPS < bmax[1]
                        && mover.max_z - COLLIDE_EPS > bmin[2]
                        && mover.min_z + COLLIDE_EPS < bmax[2]
                    {
                        if desired > 0.0 && mover.max_x <= bmin[0] + COLLIDE_EPS {
                            desired = desired.min(bmin[0] - mover.max_x).max(0.0);
                        } else if desired < 0.0 && mover.min_x >= bmax[0] - COLLIDE_EPS {
                            desired = desired.max(bmax[0] - mover.min_x).min(0.0);
                        }
                    }
                }
                Axis::Z => {
                    if mover.max_x - COLLIDE_EPS > bmin[0]
                        && mover.min_x + COLLIDE_EPS < bmax[0]
                        && mover.max_y - COLLIDE_EPS > bmin[1]
                        && mover.min_y + COLLIDE_EPS < bmax[1]
                    {
                        if desired > 0.0 && mover.max_z <= bmin[2] + COLLIDE_EPS {
                            desired = desired.min(bmin[2] - mover.max_z).max(0.0);
                        } else if desired < 0.0 && mover.min_z >= bmax[2] - COLLIDE_EPS {
                            desired = desired.max(bmax[2] - mover.min_z).min(0.0);
                        }
                    }
                }
            }
        }
        desired
    }

    /// `Shapes#collide`: clamps `desired` displacement of `mover` along `axis` against all AABBs at `pos`.
    pub fn collide_axis(&self, axis: Axis, pos: BlockPos, mover: &AABB, desired: f64) -> f64 {
        Self::collide_boxes_axis(&self.boxes, axis, pos, mover, desired)
    }

    /// Ray-vs-box-slice intersection returning `(t, hit_pos, face, inside)` if `[from -> to]` hits.
    pub fn clip_boxes(
        boxes: &[[f64; 6]],
        pos: BlockPos,
        from: Vec3,
        to: Vec3,
    ) -> Option<(f64, Vec3, Direction, bool)> {
        if boxes.is_empty() {
            return None;
        }
        let ox = f64::from(pos.x);
        let oy = f64::from(pos.y);
        let oz = f64::from(pos.z);
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let dz = to.z - from.z;

        let mut best: Option<(f64, Vec3, Direction, bool)> = None;
        for b in boxes {
            let aabb = AABB::new(
                ox + b[0],
                oy + b[1],
                oz + b[2],
                ox + b[3],
                oy + b[4],
                oz + b[5],
            );
            if aabb.contains(&from) {
                let face = if dx.abs() >= dy.abs() && dx.abs() >= dz.abs() {
                    if dx > 0.0 {
                        Direction::West
                    } else {
                        Direction::East
                    }
                } else if dy.abs() >= dz.abs() {
                    if dy > 0.0 {
                        Direction::Down
                    } else {
                        Direction::Up
                    }
                } else if dz > 0.0 {
                    Direction::North
                } else {
                    Direction::South
                };
                return Some((0.0, from, face, true));
            }
            if let Some(hit) = aabb.clip(&from, &to) {
                let dist_sq = (hit.x - from.x) * (hit.x - from.x)
                    + (hit.y - from.y) * (hit.y - from.y)
                    + (hit.z - from.z) * (hit.z - from.z);
                let tot_sq = dx * dx + dy * dy + dz * dz;
                let t = if tot_sq > 0.0 {
                    (dist_sq / tot_sq).sqrt()
                } else {
                    0.0
                };
                let face = classify_hit_face(&aabb, &hit);
                if best.as_ref().is_none_or(|(bt, _, _, _)| t < *bt) {
                    best = Some((t, hit, face, false));
                }
            }
        }
        best
    }

    /// Ray-vs-shape intersection returning `(t, hit_pos, face, inside)` if `[from -> to]` hits.
    pub fn clip(
        &self,
        pos: BlockPos,
        from: Vec3,
        to: Vec3,
    ) -> Option<(f64, Vec3, Direction, bool)> {
        Self::clip_boxes(&self.boxes, pos, from, to)
    }
}

fn classify_hit_face(aabb: &AABB, hit: &Vec3) -> Direction {
    let eps = 1.0E-5;
    if (hit.x - aabb.min_x).abs() < eps {
        Direction::West
    } else if (hit.x - aabb.max_x).abs() < eps {
        Direction::East
    } else if (hit.y - aabb.min_y).abs() < eps {
        Direction::Down
    } else if (hit.y - aabb.max_y).abs() < eps {
        Direction::Up
    } else if (hit.z - aabb.min_z).abs() < eps {
        Direction::North
    } else {
        Direction::South
    }
}

fn dda_raycast(
    mut clip_at: impl FnMut(BlockPos) -> Option<(f64, Vec3, Direction, bool)>,
    from: Vec3,
    to: Vec3,
) -> Option<(BlockPos, Direction, Vec3, bool)> {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let dz = to.z - from.z;
    if (dx * dx + dy * dy + dz * dz) < 1.0E-12 {
        let p = BlockPos::new(mth::floor(from.x), mth::floor(from.y), mth::floor(from.z));
        return clip_at(p).map(|(_, hp, dir, inside)| (p, dir, hp, inside));
    }

    let steps = 200;
    let mut cx = mth::floor(from.x);
    let mut cy = mth::floor(from.y);
    let mut cz = mth::floor(from.z);
    let end_x = mth::floor(to.x);
    let end_y = mth::floor(to.y);
    let end_z = mth::floor(to.z);

    let first_pos = BlockPos::new(cx, cy, cz);
    if let Some((_, hp, dir, inside)) = clip_at(first_pos) {
        return Some((first_pos, dir, hp, inside));
    }

    let step_x = if dx > 0.0 {
        1
    } else if dx < 0.0 {
        -1
    } else {
        0
    };
    let step_y = if dy > 0.0 {
        1
    } else if dy < 0.0 {
        -1
    } else {
        0
    };
    let step_z = if dz > 0.0 {
        1
    } else if dz < 0.0 {
        -1
    } else {
        0
    };

    let t_delta_x = if dx == 0.0 {
        f64::INFINITY
    } else {
        f64::from(step_x) / dx
    };
    let t_delta_y = if dy == 0.0 {
        f64::INFINITY
    } else {
        f64::from(step_y) / dy
    };
    let t_delta_z = if dz == 0.0 {
        f64::INFINITY
    } else {
        f64::from(step_z) / dz
    };

    let mut t_max_x = t_delta_x
        * if dx > 0.0 {
            1.0 - (from.x - f64::from(cx))
        } else {
            from.x - f64::from(cx)
        };
    let mut t_max_y = t_delta_y
        * if dy > 0.0 {
            1.0 - (from.y - f64::from(cy))
        } else {
            from.y - f64::from(cy)
        };
    let mut t_max_z = t_delta_z
        * if dz > 0.0 {
            1.0 - (from.z - f64::from(cz))
        } else {
            from.z - f64::from(cz)
        };

    for _ in 0..steps {
        if cx == end_x && cy == end_y && cz == end_z {
            break;
        }
        if t_max_x < t_max_y {
            if t_max_x < t_max_z {
                cx += step_x;
                t_max_x += t_delta_x;
            } else {
                cz += step_z;
                t_max_z += t_delta_z;
            }
        } else if t_max_y < t_max_z {
            cy += step_y;
            t_max_y += t_delta_y;
        } else {
            cz += step_z;
            t_max_z += t_delta_z;
        }
        let pos = BlockPos::new(cx, cy, cz);
        if let Some((_, hp, dir, inside)) = clip_at(pos) {
            return Some((pos, dir, hp, inside));
        }
    }
    None
}

/// 3D DDA raycast (`BlockGetter#clip`) returning the first non-empty shape hit.
pub fn raycast_blocks(
    shape_at: impl Fn(BlockPos) -> VoxelShape,
    from: Vec3,
    to: Vec3,
) -> Option<(BlockPos, Direction, Vec3, bool)> {
    dda_raycast(|p| shape_at(p).clip(p, from, to), from, to)
}

/// Zero-allocation 3D DDA raycast against static collision box slices.
pub fn raycast_boxes(
    mut boxes_at: impl FnMut(BlockPos) -> &'static [[f64; 6]],
    from: Vec3,
    to: Vec3,
) -> Option<(BlockPos, Direction, Vec3, bool)> {
    dda_raycast(
        |p| VoxelShape::clip_boxes(boxes_at(p), p, from, to),
        from,
        to,
    )
}
