//! port: net.minecraft.world.phys.AABB @26.3 h=2225ac95

use std::fmt;

use lux_jcompat::JavaHash;
use lux_jcompat::mth::{self, java_max_f64 as max, java_min_f64 as min};

use lux_jcompat::number::double_to_string;

use super::{Vec3, double_eq};
use crate::pos::{Axis, BlockPos, Direction};

const EPSILON: f64 = 1.0E-7;

/// Axis-aligned box; the constructor sorts each min/max pair (Java `Math.min`/`max`).
#[derive(Clone, Copy, Debug)]
pub struct AABB {
    pub min_x: f64,
    pub min_y: f64,
    pub min_z: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub max_z: f64,
}

fn block_bounds(pos: &BlockPos) -> [f64; 6] {
    [
        f64::from(pos.x),
        f64::from(pos.y),
        f64::from(pos.z),
        f64::from(pos.x.wrapping_add(1)),
        f64::from(pos.y.wrapping_add(1)),
        f64::from(pos.z.wrapping_add(1)),
    ]
}

impl AABB {
    // port: net.minecraft.world.phys.AABB#AABB(double,double,double,double,double,double) h=3cfa91a6
    pub fn new(min_x: f64, min_y: f64, min_z: f64, max_x: f64, max_y: f64, max_z: f64) -> AABB {
        AABB {
            min_x: min(min_x, max_x),
            min_y: min(min_y, max_y),
            min_z: min(min_z, max_z),
            max_x: max(min_x, max_x),
            max_y: max(min_y, max_y),
            max_z: max(min_z, max_z),
        }
    }

    fn from_array(b: [f64; 6]) -> AABB {
        AABB::new(b[0], b[1], b[2], b[3], b[4], b[5])
    }

    // port: net.minecraft.world.phys.AABB#AABB(BlockPos) h=aa1bec5b
    pub fn of_block(pos: &BlockPos) -> AABB {
        Self::from_array(block_bounds(pos))
    }

    // port: net.minecraft.world.phys.AABB#AABB(Vec3,Vec3) h=b0e6fa74
    pub fn of_corners(begin: &Vec3, end: &Vec3) -> AABB {
        AABB::new(begin.x, begin.y, begin.z, end.x, end.y, end.z)
    }

    // port: net.minecraft.world.phys.AABB#unitCubeFromLowerCorner h=0f852e17
    pub fn unit_cube_from_lower_corner(pos: &Vec3) -> AABB {
        AABB::new(pos.x, pos.y, pos.z, pos.x + 1.0, pos.y + 1.0, pos.z + 1.0)
    }

    // port: net.minecraft.world.phys.AABB#encapsulatingFullBlocks h=bceab139
    pub fn encapsulating_full_blocks(pos0: &BlockPos, pos1: &BlockPos) -> AABB {
        AABB::new(
            f64::from(pos0.x.min(pos1.x)),
            f64::from(pos0.y.min(pos1.y)),
            f64::from(pos0.z.min(pos1.z)),
            f64::from(pos0.x.max(pos1.x).wrapping_add(1)),
            f64::from(pos0.y.max(pos1.y).wrapping_add(1)),
            f64::from(pos0.z.max(pos1.z).wrapping_add(1)),
        )
    }

    // port: net.minecraft.world.phys.AABB#setMinX h=3b9dd4f3
    pub fn set_min_x(&self, min_x: f64) -> AABB {
        AABB::new(
            min_x, self.min_y, self.min_z, self.max_x, self.max_y, self.max_z,
        )
    }

    // port: net.minecraft.world.phys.AABB#setMinY h=59597e5a
    pub fn set_min_y(&self, min_y: f64) -> AABB {
        AABB::new(
            self.min_x, min_y, self.min_z, self.max_x, self.max_y, self.max_z,
        )
    }

    // port: net.minecraft.world.phys.AABB#setMinZ h=1715fd40
    pub fn set_min_z(&self, min_z: f64) -> AABB {
        AABB::new(
            self.min_x, self.min_y, min_z, self.max_x, self.max_y, self.max_z,
        )
    }

    // port: net.minecraft.world.phys.AABB#setMaxX h=55c80ba3
    pub fn set_max_x(&self, max_x: f64) -> AABB {
        AABB::new(
            self.min_x, self.min_y, self.min_z, max_x, self.max_y, self.max_z,
        )
    }

    // port: net.minecraft.world.phys.AABB#setMaxY h=17b53d0c
    pub fn set_max_y(&self, max_y: f64) -> AABB {
        AABB::new(
            self.min_x, self.min_y, self.min_z, self.max_x, max_y, self.max_z,
        )
    }

    // port: net.minecraft.world.phys.AABB#setMaxZ h=a57c8723
    pub fn set_max_z(&self, max_z: f64) -> AABB {
        AABB::new(
            self.min_x, self.min_y, self.min_z, self.max_x, self.max_y, max_z,
        )
    }

    // port: net.minecraft.world.phys.AABB#min h=f1a54624
    pub fn min(&self, axis: Axis) -> f64 {
        axis.choose_f64(self.min_x, self.min_y, self.min_z)
    }

    // port: net.minecraft.world.phys.AABB#max h=04ffa1b2
    pub fn max(&self, axis: Axis) -> f64 {
        axis.choose_f64(self.max_x, self.max_y, self.max_z)
    }

    // port: net.minecraft.world.phys.AABB#contract h=d5493f3a
    pub fn contract(&self, xa: f64, ya: f64, za: f64) -> AABB {
        let mut b = self.to_array();
        for (axis, d) in [xa, ya, za].into_iter().enumerate() {
            if d < 0.0 {
                b[axis] -= d;
            } else if d > 0.0 {
                b[axis + 3] -= d;
            }
        }
        Self::from_array(b)
    }

    // port: net.minecraft.world.phys.AABB#expandTowards(Vec3) h=da199d59
    pub fn expand_towards_vec(&self, delta: &Vec3) -> AABB {
        self.expand_towards(delta.x, delta.y, delta.z)
    }

    // port: net.minecraft.world.phys.AABB#expandTowards(double,double,double) h=6e6e88d9
    pub fn expand_towards(&self, xa: f64, ya: f64, za: f64) -> AABB {
        let mut b = self.to_array();
        for (axis, d) in [xa, ya, za].into_iter().enumerate() {
            if d < 0.0 {
                b[axis] += d;
            } else if d > 0.0 {
                b[axis + 3] += d;
            }
        }
        Self::from_array(b)
    }

    // port: net.minecraft.world.phys.AABB#inflate(double,double,double) h=a95b437d
    pub fn inflate_xyz(&self, x_add: f64, y_add: f64, z_add: f64) -> AABB {
        AABB::new(
            self.min_x - x_add,
            self.min_y - y_add,
            self.min_z - z_add,
            self.max_x + x_add,
            self.max_y + y_add,
            self.max_z + z_add,
        )
    }

    // port: net.minecraft.world.phys.AABB#inflate(double) h=5d114185
    pub fn inflate(&self, amount: f64) -> AABB {
        self.inflate_xyz(amount, amount, amount)
    }

    // port: net.minecraft.world.phys.AABB#intersect h=8c09b45e
    pub fn intersect(&self, other: &AABB) -> AABB {
        AABB::new(
            max(self.min_x, other.min_x),
            max(self.min_y, other.min_y),
            max(self.min_z, other.min_z),
            min(self.max_x, other.max_x),
            min(self.max_y, other.max_y),
            min(self.max_z, other.max_z),
        )
    }

    // port: net.minecraft.world.phys.AABB#minmax h=a26c3128
    pub fn minmax(&self, other: &AABB) -> AABB {
        AABB::new(
            min(self.min_x, other.min_x),
            min(self.min_y, other.min_y),
            min(self.min_z, other.min_z),
            max(self.max_x, other.max_x),
            max(self.max_y, other.max_y),
            max(self.max_z, other.max_z),
        )
    }

    // port: net.minecraft.world.phys.AABB#move(double,double,double) h=9711246c
    pub fn move_xyz(&self, xa: f64, ya: f64, za: f64) -> AABB {
        AABB::new(
            self.min_x + xa,
            self.min_y + ya,
            self.min_z + za,
            self.max_x + xa,
            self.max_y + ya,
            self.max_z + za,
        )
    }

    // port: net.minecraft.world.phys.AABB#move(BlockPos) h=8d412d3d
    pub fn move_block(&self, pos: &BlockPos) -> AABB {
        self.move_xyz(f64::from(pos.x), f64::from(pos.y), f64::from(pos.z))
    }

    // port: net.minecraft.world.phys.AABB#move(Vec3) h=5f3d453c
    pub fn move_vec(&self, pos: &Vec3) -> AABB {
        self.move_xyz(pos.x, pos.y, pos.z)
    }

    // port: net.minecraft.world.phys.AABB#intersects(AABB) h=203ca616
    pub fn intersects(&self, aabb: &AABB) -> bool {
        self.intersects_bounds(
            aabb.min_x, aabb.min_y, aabb.min_z, aabb.max_x, aabb.max_y, aabb.max_z,
        )
    }

    // port: net.minecraft.world.phys.AABB#intersects(double,double,double,double,double,double) h=97d0d16a
    pub fn intersects_bounds(
        &self,
        min_x: f64,
        min_y: f64,
        min_z: f64,
        max_x: f64,
        max_y: f64,
        max_z: f64,
    ) -> bool {
        self.min_x < max_x
            && self.max_x > min_x
            && self.min_y < max_y
            && self.max_y > min_y
            && self.min_z < max_z
            && self.max_z > min_z
    }

    // port: net.minecraft.world.phys.AABB#intersects(Vec3,Vec3) h=a4b0173e
    pub fn intersects_corners(&self, a: &Vec3, b: &Vec3) -> bool {
        self.intersects_bounds(
            min(a.x, b.x),
            min(a.y, b.y),
            min(a.z, b.z),
            max(a.x, b.x),
            max(a.y, b.y),
            max(a.z, b.z),
        )
    }

    // port: net.minecraft.world.phys.AABB#intersects(BlockPos) h=85343780
    pub fn intersects_block(&self, pos: &BlockPos) -> bool {
        let b = block_bounds(pos);
        self.intersects_bounds(b[0], b[1], b[2], b[3], b[4], b[5])
    }

    // port: net.minecraft.world.phys.AABB#contains(Vec3) h=ba068c6e
    pub fn contains(&self, vec: &Vec3) -> bool {
        self.contains_xyz(vec.x, vec.y, vec.z)
    }

    // port: net.minecraft.world.phys.AABB#contains(double,double,double) h=6caadd0e
    pub fn contains_xyz(&self, x: f64, y: f64, z: f64) -> bool {
        x >= self.min_x
            && x < self.max_x
            && y >= self.min_y
            && y < self.max_y
            && z >= self.min_z
            && z < self.max_z
    }

    // port: net.minecraft.world.phys.AABB#getSize h=899c1497
    pub fn get_size(&self) -> f64 {
        (self.get_xsize() + self.get_ysize() + self.get_zsize()) / 3.0
    }

    // port: net.minecraft.world.phys.AABB#getXsize h=ce8761a8
    pub fn get_xsize(&self) -> f64 {
        self.max_x - self.min_x
    }

    // port: net.minecraft.world.phys.AABB#getYsize h=7e053c6e
    pub fn get_ysize(&self) -> f64 {
        self.max_y - self.min_y
    }

    // port: net.minecraft.world.phys.AABB#getZsize h=d7581e8c
    pub fn get_zsize(&self) -> f64 {
        self.max_z - self.min_z
    }

    // port: net.minecraft.world.phys.AABB#deflate(double,double,double) h=2dbc92fc
    pub fn deflate_xyz(&self, x: f64, y: f64, z: f64) -> AABB {
        self.inflate_xyz(-x, -y, -z)
    }

    // port: net.minecraft.world.phys.AABB#deflate(double) h=f1c1f721
    pub fn deflate(&self, amount: f64) -> AABB {
        self.inflate(-amount)
    }

    // port: net.minecraft.world.phys.AABB#clip(Vec3,Vec3) h=2708c5b5
    pub fn clip(&self, from: &Vec3, to: &Vec3) -> Option<Vec3> {
        Self::clip_bounds(self.to_array(), from, to)
    }

    /// Bounds as `[minX, minY, minZ, maxX, maxY, maxZ]`.
    // port: net.minecraft.world.phys.AABB#clip(double,double,double,double,double,double,Vec3,Vec3) h=c548e3d5
    pub fn clip_bounds(b: [f64; 6], from: &Vec3, to: &Vec3) -> Option<Vec3> {
        let mut scale = 1.0;
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let dz = to.z - from.z;
        get_direction(b, from, &mut scale, None, dx, dy, dz)?;
        Some(from.add_xyz(scale * dx, scale * dy, scale * dz))
    }

    // port: net.minecraft.world.phys.AABB#collidedAlongVector h=3287f776
    pub fn collided_along_vector(&self, vector: &Vec3, aabbs: &[AABB]) -> bool {
        let from = self.get_center();
        let to = from.add(vector);
        aabbs.iter().any(|part| {
            let inflated = part.inflate_xyz(
                self.get_xsize() * 0.5 - EPSILON,
                self.get_ysize() * 0.5 - EPSILON,
                self.get_zsize() * 0.5 - EPSILON,
            );
            inflated.contains(&to)
                || inflated.contains(&from)
                || inflated.clip(&from, &to).is_some()
        })
    }

    // port: net.minecraft.world.phys.AABB#distanceToSqr(Vec3) h=0c105cff
    pub fn distance_to_sqr(&self, point: &Vec3) -> f64 {
        let dx = max(max(self.min_x - point.x, point.x - self.max_x), 0.0);
        let dy = max(max(self.min_y - point.y, point.y - self.max_y), 0.0);
        let dz = max(max(self.min_z - point.z, point.z - self.max_z), 0.0);
        mth::length_squared(dx, dy, dz)
    }

    // port: net.minecraft.world.phys.AABB#distanceToSqr(AABB) h=3b95494f
    pub fn distance_to_sqr_aabb(&self, b: &AABB) -> f64 {
        let dx = max(max(self.min_x - b.max_x, b.min_x - self.max_x), 0.0);
        let dy = max(max(self.min_y - b.max_y, b.min_y - self.max_y), 0.0);
        let dz = max(max(self.min_z - b.max_z, b.min_z - self.max_z), 0.0);
        mth::length_squared(dx, dy, dz)
    }

    // port: net.minecraft.world.phys.AABB#hasNaN h=b6902574
    pub fn has_nan(&self) -> bool {
        self.to_array().iter().any(|v| v.is_nan())
    }

    // port: net.minecraft.world.phys.AABB#getCenter h=fc376219
    pub fn get_center(&self) -> Vec3 {
        Vec3::new(
            mth::lerp(0.5, self.min_x, self.max_x),
            mth::lerp(0.5, self.min_y, self.max_y),
            mth::lerp(0.5, self.min_z, self.max_z),
        )
    }

    // port: net.minecraft.world.phys.AABB#getBottomCenter h=65b8256a
    pub fn get_bottom_center(&self) -> Vec3 {
        Vec3::new(
            mth::lerp(0.5, self.min_x, self.max_x),
            self.min_y,
            mth::lerp(0.5, self.min_z, self.max_z),
        )
    }

    // port: net.minecraft.world.phys.AABB#getMinPosition h=fd124c95
    pub fn get_min_position(&self) -> Vec3 {
        Vec3::new(self.min_x, self.min_y, self.min_z)
    }

    // port: net.minecraft.world.phys.AABB#getMaxPosition h=9d706347
    pub fn get_max_position(&self) -> Vec3 {
        Vec3::new(self.max_x, self.max_y, self.max_z)
    }

    // port: net.minecraft.world.phys.AABB#ofSize h=3cf7c054
    pub fn of_size(center: &Vec3, size_x: f64, size_y: f64, size_z: f64) -> AABB {
        AABB::new(
            center.x - size_x / 2.0,
            center.y - size_y / 2.0,
            center.z - size_z / 2.0,
            center.x + size_x / 2.0,
            center.y + size_y / 2.0,
            center.z + size_z / 2.0,
        )
    }

    // port: net.minecraft.world.phys.AABB#nextDeflated h=4aee58f1
    pub fn next_deflated(&self) -> AABB {
        AABB::new(
            self.min_x.next_up(),
            self.min_y.next_up(),
            self.min_z.next_up(),
            self.max_x.next_down(),
            self.max_y.next_down(),
            self.max_z.next_down(),
        )
    }

    fn to_array(self) -> [f64; 6] {
        [
            self.min_x, self.min_y, self.min_z, self.max_x, self.max_y, self.max_z,
        ]
    }
}

// port: net.minecraft.world.phys.AABB#getDirection(double,double,double,double,double,double,Vec3,double[],Direction,double,double,double) h=159e65f3
fn get_direction(
    b: [f64; 6],
    from: &Vec3,
    scale: &mut f64,
    mut direction: Option<Direction>,
    dx: f64,
    dy: f64,
    dz: f64,
) -> Option<Direction> {
    let [min_x, min_y, min_z, max_x, max_y, max_z] = b;
    let (fx, fy, fz) = (from.x, from.y, from.z);
    if dx > EPSILON {
        direction = clip_point(
            scale,
            direction,
            [dx, dy, dz],
            min_x,
            [min_y, max_y, min_z, max_z],
            Direction::West,
            [fx, fy, fz],
        );
    } else if dx < -EPSILON {
        direction = clip_point(
            scale,
            direction,
            [dx, dy, dz],
            max_x,
            [min_y, max_y, min_z, max_z],
            Direction::East,
            [fx, fy, fz],
        );
    }
    if dy > EPSILON {
        direction = clip_point(
            scale,
            direction,
            [dy, dz, dx],
            min_y,
            [min_z, max_z, min_x, max_x],
            Direction::Down,
            [fy, fz, fx],
        );
    } else if dy < -EPSILON {
        direction = clip_point(
            scale,
            direction,
            [dy, dz, dx],
            max_y,
            [min_z, max_z, min_x, max_x],
            Direction::Up,
            [fy, fz, fx],
        );
    }
    if dz > EPSILON {
        direction = clip_point(
            scale,
            direction,
            [dz, dx, dy],
            min_z,
            [min_x, max_x, min_y, max_y],
            Direction::North,
            [fz, fx, fy],
        );
    } else if dz < -EPSILON {
        direction = clip_point(
            scale,
            direction,
            [dz, dx, dy],
            max_z,
            [min_x, max_x, min_y, max_y],
            Direction::South,
            [fz, fx, fy],
        );
    }
    direction
}

/// `d = [da, db, dc]`, `bc = [minB, maxB, minC, maxC]`, `from = [fromA, fromB, fromC]`.
// port: net.minecraft.world.phys.AABB#clipPoint h=0b1ef6e5
fn clip_point(
    scale: &mut f64,
    direction: Option<Direction>,
    d: [f64; 3],
    point: f64,
    bc: [f64; 4],
    new_direction: Direction,
    from: [f64; 3],
) -> Option<Direction> {
    let s = (point - from[0]) / d[0];
    let pb = from[1] + s * d[1];
    let pc = from[2] + s * d[2];
    if 0.0 < s
        && s < *scale
        && bc[0] - EPSILON < pb
        && pb < bc[1] + EPSILON
        && bc[2] - EPSILON < pc
        && pc < bc[3] + EPSILON
    {
        *scale = s;
        Some(new_direction)
    } else {
        direction
    }
}

impl PartialEq for AABB {
    // port: net.minecraft.world.phys.AABB#equals h=36953bcb
    fn eq(&self, other: &Self) -> bool {
        self.to_array()
            .iter()
            .zip(other.to_array())
            .all(|(&a, b)| double_eq(a, b))
    }
}

impl Eq for AABB {}

impl JavaHash for AABB {
    // port: net.minecraft.world.phys.AABB#hashCode h=80a78017
    fn java_hash(&self) -> i32 {
        let b = self.to_array();
        b[1..].iter().fold(b[0].java_hash(), |r, v| {
            r.wrapping_mul(31).wrapping_add(v.java_hash())
        })
    }
}

impl fmt::Display for AABB {
    // port: net.minecraft.world.phys.AABB#toString h=2fe2abcd
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "AABB[{}, {}, {}] -> [{}, {}, {}]",
            double_to_string(self.min_x),
            double_to_string(self.min_y),
            double_to_string(self.min_z),
            double_to_string(self.max_x),
            double_to_string(self.max_y),
            double_to_string(self.max_z)
        )
    }
}
