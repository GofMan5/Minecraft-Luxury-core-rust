//! port: net.minecraft.world.phys.Vec3 @26.3 h=729f90b7

use std::fmt;

use lux_jcompat::{JavaHash, mth};

use crate::pos::{Axis, Direction, Vec3i};
use lux_jcompat::number::double_to_string;

/// Immutable double 3-vector. Equality is Java `Double.compare` per component.
#[derive(Clone, Copy, Debug, Default)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3::new(0.0, 0.0, 0.0);
    pub const X_AXIS: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    pub const Y_AXIS: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    pub const Z_AXIS: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    // port: net.minecraft.world.phys.Vec3#atLowerCornerOf h=b9103dc6
    pub fn at_lower_corner_of(pos: &Vec3i) -> Vec3 {
        Vec3::new(f64::from(pos.x), f64::from(pos.y), f64::from(pos.z))
    }

    // port: net.minecraft.world.phys.Vec3#atLowerCornerWithOffset h=88f46dd3
    pub fn at_lower_corner_with_offset(pos: &Vec3i, x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(
            f64::from(pos.x) + x,
            f64::from(pos.y) + y,
            f64::from(pos.z) + z,
        )
    }

    // port: net.minecraft.world.phys.Vec3#atCenterOf h=d11e5c20
    pub fn at_center_of(pos: &Vec3i) -> Vec3 {
        Self::at_lower_corner_with_offset(pos, 0.5, 0.5, 0.5)
    }

    // port: net.minecraft.world.phys.Vec3#atCenterOfWithY h=ad97ba0d
    pub fn at_center_of_with_y(pos: &Vec3i, y: f64) -> Vec3 {
        Vec3::new(f64::from(pos.x) + 0.5, y, f64::from(pos.z) + 0.5)
    }

    // port: net.minecraft.world.phys.Vec3#atBottomCenterOf h=a0237b05
    pub fn at_bottom_center_of(pos: &Vec3i) -> Vec3 {
        Self::at_lower_corner_with_offset(pos, 0.5, 0.0, 0.5)
    }

    // port: net.minecraft.world.phys.Vec3#upFromBottomCenterOf h=aa4d9e48
    pub fn up_from_bottom_center_of(pos: &Vec3i, y_offset: f64) -> Vec3 {
        Self::at_lower_corner_with_offset(pos, 0.5, y_offset, 0.5)
    }

    // port: net.minecraft.world.phys.Vec3#vectorTo h=05549aac
    pub fn vector_to(&self, vec: &Vec3) -> Vec3 {
        Vec3::new(vec.x - self.x, vec.y - self.y, vec.z - self.z)
    }

    // port: net.minecraft.world.phys.Vec3#normalize h=f4311d6d
    pub fn normalize(&self) -> Vec3 {
        let dist = (self.x * self.x + self.y * self.y + self.z * self.z).sqrt();
        if dist < f64::from(1.0E-5f32) {
            Vec3::ZERO
        } else {
            Vec3::new(self.x / dist, self.y / dist, self.z / dist)
        }
    }

    // port: net.minecraft.world.phys.Vec3#dot h=a31e3ee0
    pub fn dot(&self, vec: &Vec3) -> f64 {
        self.x * vec.x + self.y * vec.y + self.z * vec.z
    }

    // port: net.minecraft.world.phys.Vec3#cross h=14aec7d7
    pub fn cross(&self, vec: &Vec3) -> Vec3 {
        Vec3::new(
            self.y * vec.z - self.z * vec.y,
            self.z * vec.x - self.x * vec.z,
            self.x * vec.y - self.y * vec.x,
        )
    }

    // port: net.minecraft.world.phys.Vec3#subtract(Vec3) h=b0a443dc
    pub fn subtract(&self, vec: &Vec3) -> Vec3 {
        self.subtract_xyz(vec.x, vec.y, vec.z)
    }

    // port: net.minecraft.world.phys.Vec3#subtract(double) h=4ef4cec6
    pub fn subtract_scalar(&self, value: f64) -> Vec3 {
        self.subtract_xyz(value, value, value)
    }

    // port: net.minecraft.world.phys.Vec3#subtract(double,double,double) h=754116c2
    pub fn subtract_xyz(&self, x: f64, y: f64, z: f64) -> Vec3 {
        self.add_xyz(-x, -y, -z)
    }

    // port: net.minecraft.world.phys.Vec3#add(double) h=115bf276
    pub fn add_scalar(&self, value: f64) -> Vec3 {
        self.add_xyz(value, value, value)
    }

    // port: net.minecraft.world.phys.Vec3#add(Vec3) h=d268cd5f
    pub fn add(&self, vec: &Vec3) -> Vec3 {
        self.add_xyz(vec.x, vec.y, vec.z)
    }

    // port: net.minecraft.world.phys.Vec3#add(double,double,double) h=f85907a0
    pub fn add_xyz(&self, x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(self.x + x, self.y + y, self.z + z)
    }

    // port: net.minecraft.world.phys.Vec3#closerThan(Position,double) h=fadec4c9
    pub fn closer_than(&self, pos: &Vec3, distance: f64) -> bool {
        self.distance_to_sqr_xyz(pos.x, pos.y, pos.z) < distance * distance
    }

    // port: net.minecraft.world.phys.Vec3#distanceTo h=f462e4cf
    pub fn distance_to(&self, vec: &Vec3) -> f64 {
        self.distance_to_sqr(vec).sqrt()
    }

    // port: net.minecraft.world.phys.Vec3#distanceToSqr(Vec3) h=4e8e5603
    pub fn distance_to_sqr(&self, vec: &Vec3) -> f64 {
        self.distance_to_sqr_xyz(vec.x, vec.y, vec.z)
    }

    // port: net.minecraft.world.phys.Vec3#distanceToSqr(double,double,double) h=90f0c687
    pub fn distance_to_sqr_xyz(&self, x: f64, y: f64, z: f64) -> f64 {
        let xd = x - self.x;
        let yd = y - self.y;
        let zd = z - self.z;
        xd * xd + yd * yd + zd * zd
    }

    // port: net.minecraft.world.phys.Vec3#closerThan(Vec3,double,double) h=fb87f6c0
    pub fn closer_than_xz_y(&self, vec: &Vec3, distance_xz: f64, distance_y: f64) -> bool {
        let dx = vec.x - self.x;
        let dy = vec.y - self.y;
        let dz = vec.z - self.z;
        dx * dx + dz * dz < distance_xz * distance_xz && dy.abs() < distance_y
    }

    // port: net.minecraft.world.phys.Vec3#scale h=132cdc64
    pub fn scale(&self, scale: f64) -> Vec3 {
        self.multiply_xyz(scale, scale, scale)
    }

    // port: net.minecraft.world.phys.Vec3#reverse h=dc54522f
    pub fn reverse(&self) -> Vec3 {
        self.scale(-1.0)
    }

    // port: net.minecraft.world.phys.Vec3#multiply(Vec3) h=abba68b6
    pub fn multiply(&self, scale: &Vec3) -> Vec3 {
        self.multiply_xyz(scale.x, scale.y, scale.z)
    }

    // port: net.minecraft.world.phys.Vec3#multiply(double,double,double) h=366a8409
    pub fn multiply_xyz(&self, x_scale: f64, y_scale: f64, z_scale: f64) -> Vec3 {
        Vec3::new(self.x * x_scale, self.y * y_scale, self.z * z_scale)
    }

    // port: net.minecraft.world.phys.Vec3#horizontal h=afe3220a
    pub fn horizontal(&self) -> Vec3 {
        Vec3::new(self.x, 0.0, self.z)
    }

    // port: net.minecraft.world.phys.Vec3#length h=7535353c
    pub fn length(&self) -> f64 {
        self.length_sqr().sqrt()
    }

    // port: net.minecraft.world.phys.Vec3#lengthSqr h=f8efc230
    pub fn length_sqr(&self) -> f64 {
        self.x * self.x + self.y * self.y + self.z * self.z
    }

    // port: net.minecraft.world.phys.Vec3#horizontalDistance h=45020727
    pub fn horizontal_distance(&self) -> f64 {
        self.horizontal_distance_sqr().sqrt()
    }

    // port: net.minecraft.world.phys.Vec3#horizontalDistanceSqr h=c9a0e65d
    pub fn horizontal_distance_sqr(&self) -> f64 {
        self.x * self.x + self.z * self.z
    }

    // port: net.minecraft.world.phys.Vec3#lerp h=77367f41
    pub fn lerp(&self, vec: &Vec3, a: f64) -> Vec3 {
        Vec3::new(
            mth::lerp(a, self.x, vec.x),
            mth::lerp(a, self.y, vec.y),
            mth::lerp(a, self.z, vec.z),
        )
    }

    // port: net.minecraft.world.phys.Vec3#xRot h=03b4b26a
    pub fn x_rot(&self, radians: f32) -> Vec3 {
        let cos = f64::from(mth::cos(f64::from(radians)));
        let sin = f64::from(mth::sin(f64::from(radians)));
        Vec3::new(
            self.x,
            self.y * cos + self.z * sin,
            self.z * cos - self.y * sin,
        )
    }

    // port: net.minecraft.world.phys.Vec3#yRot h=ca5c6467
    pub fn y_rot(&self, radians: f32) -> Vec3 {
        let cos = f64::from(mth::cos(f64::from(radians)));
        let sin = f64::from(mth::sin(f64::from(radians)));
        Vec3::new(
            self.x * cos + self.z * sin,
            self.y,
            self.z * cos - self.x * sin,
        )
    }

    // port: net.minecraft.world.phys.Vec3#zRot h=47785ba4
    pub fn z_rot(&self, radians: f32) -> Vec3 {
        let cos = f64::from(mth::cos(f64::from(radians)));
        let sin = f64::from(mth::sin(f64::from(radians)));
        Vec3::new(
            self.x * cos + self.y * sin,
            self.y * cos - self.x * sin,
            self.z,
        )
    }

    // port: net.minecraft.world.phys.Vec3#rotateClockwise90 h=5296e0fa
    pub fn rotate_clockwise_90(&self) -> Vec3 {
        Vec3::new(-self.z, self.y, self.x)
    }

    // port: net.minecraft.world.phys.Vec3#directionFromRotation(float,float) h=1ef30fb1
    pub fn direction_from_rotation(rot_x: f32, rot_y: f32) -> Vec3 {
        let y_angle = f64::from(-rot_y * mth::DEG_TO_RAD - mth::PI);
        let y_cos = mth::cos(y_angle);
        let y_sin = mth::sin(y_angle);
        let x_angle = f64::from(-rot_x * mth::DEG_TO_RAD);
        let x_cos = -mth::cos(x_angle);
        let x_sin = mth::sin(x_angle);
        Vec3::new(
            f64::from(y_sin * x_cos),
            f64::from(x_sin),
            f64::from(y_cos * x_cos),
        )
    }

    // port: net.minecraft.world.phys.Vec3#get h=90b637e0
    pub fn get(&self, axis: Axis) -> f64 {
        axis.choose_f64(self.x, self.y, self.z)
    }

    // port: net.minecraft.world.phys.Vec3#with h=89860bb9
    pub fn with(&self, axis: Axis, value: f64) -> Vec3 {
        let x = if axis == Axis::X { value } else { self.x };
        let y = if axis == Axis::Y { value } else { self.y };
        let z = if axis == Axis::Z { value } else { self.z };
        Vec3::new(x, y, z)
    }

    // port: net.minecraft.world.phys.Vec3#relative h=d7ccf449
    pub fn relative(&self, direction: Direction, distance: f64) -> Vec3 {
        let normal = direction.get_unit_vec3i();
        Vec3::new(
            self.x + distance * f64::from(normal.x),
            self.y + distance * f64::from(normal.y),
            self.z + distance * f64::from(normal.z),
        )
    }

    // port: net.minecraft.world.phys.Vec3#projectedOn h=55c9b6c9
    pub fn projected_on(&self, onto: &Vec3) -> Vec3 {
        if onto.length_sqr() == 0.0 {
            *onto
        } else {
            onto.scale(self.dot(onto)).scale(1.0 / onto.length_sqr())
        }
    }

    // port: net.minecraft.world.phys.Vec3#isFinite h=82abb872
    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

impl From<Vec3i> for Vec3 {
    fn from(v: Vec3i) -> Self {
        Vec3::at_lower_corner_of(&v)
    }
}

impl PartialEq for Vec3 {
    // port: net.minecraft.world.phys.Vec3#equals h=6bbfe9c8
    fn eq(&self, other: &Self) -> bool {
        super::double_eq(self.x, other.x)
            && super::double_eq(self.y, other.y)
            && super::double_eq(self.z, other.z)
    }
}

impl Eq for Vec3 {}

impl JavaHash for Vec3 {
    // port: net.minecraft.world.phys.Vec3#hashCode h=4a9b90a4
    fn java_hash(&self) -> i32 {
        let result = self.x.java_hash();
        let result = result.wrapping_mul(31).wrapping_add(self.y.java_hash());
        result.wrapping_mul(31).wrapping_add(self.z.java_hash())
    }
}

impl fmt::Display for Vec3 {
    // port: net.minecraft.world.phys.Vec3#toString h=6e40a7aa
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "({}, {}, {})",
            double_to_string(self.x),
            double_to_string(self.y),
            double_to_string(self.z)
        )
    }
}
