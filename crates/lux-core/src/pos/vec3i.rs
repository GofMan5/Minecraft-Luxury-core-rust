//! port: net.minecraft.core.Vec3i @26.3 h=ca824a70

use std::cmp::Ordering;
use std::fmt;

use lux_jcompat::JavaHash;

use super::{Axis, Direction};

/// Integer 3-vector. `BlockPos` and `SectionPos` deref to it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Vec3i {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Vec3i {
    pub const ZERO: Vec3i = Vec3i::new(0, 0, 0);

    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// Java `compareTo`: y, then z, then x, by (wrapping) subtraction.
    // port: net.minecraft.core.Vec3i#compareTo h=5079387d
    pub fn compare_to(&self, pos: &Vec3i) -> i32 {
        if self.y == pos.y {
            if self.z == pos.z {
                self.x.wrapping_sub(pos.x)
            } else {
                self.z.wrapping_sub(pos.z)
            }
        } else {
            self.y.wrapping_sub(pos.y)
        }
    }

    // port: net.minecraft.core.Vec3i#offset(int,int,int) h=970c6912
    pub fn offset(&self, x: i32, y: i32, z: i32) -> Vec3i {
        if x == 0 && y == 0 && z == 0 {
            *self
        } else {
            Vec3i::new(
                self.x.wrapping_add(x),
                self.y.wrapping_add(y),
                self.z.wrapping_add(z),
            )
        }
    }

    // port: net.minecraft.core.Vec3i#offset(Vec3i) h=37f72873
    pub fn offset_vec(&self, vec: &Vec3i) -> Vec3i {
        self.offset(vec.x, vec.y, vec.z)
    }

    // port: net.minecraft.core.Vec3i#subtract h=c10979b5
    pub fn subtract(&self, vec: &Vec3i) -> Vec3i {
        self.offset(
            vec.x.wrapping_neg(),
            vec.y.wrapping_neg(),
            vec.z.wrapping_neg(),
        )
    }

    // port: net.minecraft.core.Vec3i#multiply(int) h=51f34fd9
    pub fn multiply(&self, scale: i32) -> Vec3i {
        match scale {
            1 => *self,
            0 => Vec3i::ZERO,
            _ => self.multiply_xyz(scale, scale, scale),
        }
    }

    // port: net.minecraft.core.Vec3i#multiply(int,int,int) h=6b1dc4cd
    pub fn multiply_xyz(&self, x_scale: i32, y_scale: i32, z_scale: i32) -> Vec3i {
        Vec3i::new(
            self.x.wrapping_mul(x_scale),
            self.y.wrapping_mul(y_scale),
            self.z.wrapping_mul(z_scale),
        )
    }

    // port: net.minecraft.core.Vec3i#above() h=6f3837a7
    pub fn above(&self) -> Vec3i {
        self.above_n(1)
    }

    // port: net.minecraft.core.Vec3i#above(int) h=6ab5e27f
    pub fn above_n(&self, steps: i32) -> Vec3i {
        self.relative_n(Direction::Up, steps)
    }

    // port: net.minecraft.core.Vec3i#below() h=40cfb6dc
    pub fn below(&self) -> Vec3i {
        self.below_n(1)
    }

    // port: net.minecraft.core.Vec3i#below(int) h=6d056537
    pub fn below_n(&self, steps: i32) -> Vec3i {
        self.relative_n(Direction::Down, steps)
    }

    // port: net.minecraft.core.Vec3i#north() h=b94a5b3c
    pub fn north(&self) -> Vec3i {
        self.north_n(1)
    }

    // port: net.minecraft.core.Vec3i#north(int) h=69d6f29b
    pub fn north_n(&self, steps: i32) -> Vec3i {
        self.relative_n(Direction::North, steps)
    }

    // port: net.minecraft.core.Vec3i#south() h=0dbdf9e4
    pub fn south(&self) -> Vec3i {
        self.south_n(1)
    }

    // port: net.minecraft.core.Vec3i#south(int) h=72eb6b63
    pub fn south_n(&self, steps: i32) -> Vec3i {
        self.relative_n(Direction::South, steps)
    }

    // port: net.minecraft.core.Vec3i#west() h=d6141e5b
    pub fn west(&self) -> Vec3i {
        self.west_n(1)
    }

    // port: net.minecraft.core.Vec3i#west(int) h=a526d2d6
    pub fn west_n(&self, steps: i32) -> Vec3i {
        self.relative_n(Direction::West, steps)
    }

    // port: net.minecraft.core.Vec3i#east() h=eaa09fba
    pub fn east(&self) -> Vec3i {
        self.east_n(1)
    }

    // port: net.minecraft.core.Vec3i#east(int) h=559f4065
    pub fn east_n(&self, steps: i32) -> Vec3i {
        self.relative_n(Direction::East, steps)
    }

    // port: net.minecraft.core.Vec3i#relative(Direction) h=a883d156
    pub fn relative(&self, direction: Direction) -> Vec3i {
        self.relative_n(direction, 1)
    }

    // port: net.minecraft.core.Vec3i#relative(Direction,int) h=d915eb81
    pub fn relative_n(&self, direction: Direction, steps: i32) -> Vec3i {
        if steps == 0 {
            *self
        } else {
            Vec3i::new(
                self.x.wrapping_add(direction.step_x().wrapping_mul(steps)),
                self.y.wrapping_add(direction.step_y().wrapping_mul(steps)),
                self.z.wrapping_add(direction.step_z().wrapping_mul(steps)),
            )
        }
    }

    // port: net.minecraft.core.Vec3i#relative(Axis,int) h=3af5d2c1
    pub fn relative_axis(&self, axis: Axis, steps: i32) -> Vec3i {
        if steps == 0 {
            return *self;
        }
        let (dx, dy, dz) = match axis {
            Axis::X => (steps, 0, 0),
            Axis::Y => (0, steps, 0),
            Axis::Z => (0, 0, steps),
        };
        self.offset(dx, dy, dz)
    }

    // port: net.minecraft.core.Vec3i#cross h=fd9c1f22
    pub fn cross(&self, up: &Vec3i) -> Vec3i {
        Vec3i::new(
            self.y
                .wrapping_mul(up.z)
                .wrapping_sub(self.z.wrapping_mul(up.y)),
            self.z
                .wrapping_mul(up.x)
                .wrapping_sub(self.x.wrapping_mul(up.z)),
            self.x
                .wrapping_mul(up.y)
                .wrapping_sub(self.y.wrapping_mul(up.x)),
        )
    }

    // port: net.minecraft.core.Vec3i#closerThan h=9a3002fd
    pub fn closer_than(&self, pos: &Vec3i, distance: f64) -> bool {
        self.dist_sqr(pos) < distance * distance
    }

    // port: net.minecraft.core.Vec3i#distSqr h=5a266b04
    pub fn dist_sqr(&self, pos: &Vec3i) -> f64 {
        self.dist_to_low_corner_sqr(f64::from(pos.x), f64::from(pos.y), f64::from(pos.z))
    }

    // port: net.minecraft.core.Vec3i#distToCenterSqr(double,double,double) h=909ae38e
    pub fn dist_to_center_sqr(&self, x: f64, y: f64, z: f64) -> f64 {
        let dx = f64::from(self.x) + 0.5 - x;
        let dy = f64::from(self.y) + 0.5 - y;
        let dz = f64::from(self.z) + 0.5 - z;
        dx * dx + dy * dy + dz * dz
    }

    // port: net.minecraft.core.Vec3i#distToLowCornerSqr h=ae796fc1
    pub fn dist_to_low_corner_sqr(&self, x: f64, y: f64, z: f64) -> f64 {
        let dx = f64::from(self.x) - x;
        let dy = f64::from(self.y) - y;
        let dz = f64::from(self.z) - z;
        dx * dx + dy * dy + dz * dz
    }

    // port: net.minecraft.core.Vec3i#distManhattan h=dc02d2f3
    pub fn dist_manhattan(&self, pos: &Vec3i) -> i32 {
        let xd = pos.x.wrapping_sub(self.x).wrapping_abs() as f32;
        let yd = pos.y.wrapping_sub(self.y).wrapping_abs() as f32;
        let zd = pos.z.wrapping_sub(self.z).wrapping_abs() as f32;
        (xd + yd + zd) as i32
    }

    // port: net.minecraft.core.Vec3i#distChessboard h=8a883b0e
    pub fn dist_chessboard(&self, pos: &Vec3i) -> i32 {
        let xd = self.x.wrapping_sub(pos.x).wrapping_abs();
        let yd = self.y.wrapping_sub(pos.y).wrapping_abs();
        let zd = self.z.wrapping_sub(pos.z).wrapping_abs();
        xd.max(yd).max(zd)
    }

    // port: net.minecraft.core.Vec3i#differsHorizontally h=5c5c783a
    pub fn differs_horizontally(&self, pos: &Vec3i) -> bool {
        self.x != pos.x || self.z != pos.z
    }

    // port: net.minecraft.core.Vec3i#get h=6310da0a
    pub fn get(&self, axis: Axis) -> i32 {
        axis.choose(self.x, self.y, self.z)
    }

    // port: net.minecraft.core.Vec3i#toShortString h=1b24a67e
    pub fn to_short_string(&self) -> String {
        format!("{}, {}, {}", self.x, self.y, self.z)
    }
}

impl fmt::Display for Vec3i {
    // port: net.minecraft.core.Vec3i#toString h=dc99efe2
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Vec3i{{x={}, y={}, z={}}}", self.x, self.y, self.z)
    }
}

impl JavaHash for Vec3i {
    // port: net.minecraft.core.Vec3i#hashCode h=badb26e8
    fn java_hash(&self) -> i32 {
        self.y
            .wrapping_add(self.z.wrapping_mul(31))
            .wrapping_mul(31)
            .wrapping_add(self.x)
    }

    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        Some(self.compare_to(other).cmp(&0))
    }
}
