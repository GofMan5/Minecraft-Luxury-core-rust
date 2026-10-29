//! port: net.minecraft.core.Direction @26.3 h=cce3f6d6

use std::fmt;

use lux_jcompat::mth;

use super::Vec3i;
use crate::phys::Vec3;

/// The six block faces, in vanilla declaration (= 3D data value) order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Direction {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

use Direction::{Down, East, North, South, Up, West};

const BY_3D_DATA: [Direction; 6] = [Down, Up, North, South, West, East];
const BY_2D_DATA: [Direction; 4] = [South, West, North, East];

impl Direction {
    pub const VALUES: [Direction; 6] = BY_3D_DATA;

    fn data(self) -> (i32, i32, &'static str, Axis, AxisDirection) {
        use AxisDirection::{Negative, Positive};
        match self {
            Down => (1, -1, "down", Axis::Y, Negative),
            Up => (0, -1, "up", Axis::Y, Positive),
            North => (3, 2, "north", Axis::Z, Negative),
            South => (2, 0, "south", Axis::Z, Positive),
            West => (5, 1, "west", Axis::X, Negative),
            East => (4, 3, "east", Axis::X, Positive),
        }
    }

    // port: net.minecraft.core.Direction#getYRot h=f080d739
    pub fn get_y_rot(direction: Direction) -> f32 {
        match direction {
            North => 180.0,
            South => 0.0,
            West => 90.0,
            East => -90.0,
            _ => panic!("No y-Rot for vertical axis: {direction}"),
        }
    }

    // port: net.minecraft.core.Direction#get3DDataValue h=32390494
    pub fn get_3d_data_value(self) -> i32 {
        self as i32
    }

    // port: net.minecraft.core.Direction#get2DDataValue h=7963eebe
    pub fn get_2d_data_value(self) -> i32 {
        self.data().1
    }

    // port: net.minecraft.core.Direction#getAxisDirection h=648a0b42
    pub fn get_axis_direction(self) -> AxisDirection {
        self.data().4
    }

    // port: net.minecraft.core.Direction#getOpposite h=3439dc4c
    pub fn get_opposite(self) -> Direction {
        Self::from_3d_data_value(self.data().0)
    }

    // port: net.minecraft.core.Direction#getClockWise(Axis) h=5c9d8214
    pub fn get_clock_wise_axis(self, axis: Axis) -> Direction {
        match axis {
            Axis::X if self != West && self != East => self.get_clock_wise_x(),
            Axis::Y if self != Up && self != Down => self.get_clock_wise(),
            Axis::Z if self != North && self != South => self.get_clock_wise_z(),
            _ => self,
        }
    }

    // port: net.minecraft.core.Direction#getCounterClockWise(Axis) h=2087eba3
    pub fn get_counter_clock_wise_axis(self, axis: Axis) -> Direction {
        match axis {
            Axis::X if self != West && self != East => self.get_counter_clock_wise_x(),
            Axis::Y if self != Up && self != Down => self.get_counter_clock_wise(),
            Axis::Z if self != North && self != South => self.get_counter_clock_wise_z(),
            _ => self,
        }
    }

    // port: net.minecraft.core.Direction#getClockWise() h=fbc7d49f
    pub fn get_clock_wise(self) -> Direction {
        match self {
            North => East,
            South => West,
            West => North,
            East => South,
            _ => panic!("Unable to get Y-rotated facing of {self}"),
        }
    }

    // port: net.minecraft.core.Direction#getClockWiseX h=82abcfe8
    fn get_clock_wise_x(self) -> Direction {
        match self {
            Down => South,
            Up => North,
            North => Down,
            South => Up,
            _ => panic!("Unable to get X-rotated facing of {self}"),
        }
    }

    // port: net.minecraft.core.Direction#getCounterClockWiseX h=a33e2582
    fn get_counter_clock_wise_x(self) -> Direction {
        match self {
            Down => North,
            Up => South,
            North => Up,
            South => Down,
            _ => panic!("Unable to get X-rotated facing of {self}"),
        }
    }

    // port: net.minecraft.core.Direction#getClockWiseZ h=20d25674
    fn get_clock_wise_z(self) -> Direction {
        match self {
            Down => West,
            Up => East,
            West => Up,
            East => Down,
            _ => panic!("Unable to get Z-rotated facing of {self}"),
        }
    }

    // port: net.minecraft.core.Direction#getCounterClockWiseZ h=31e0582e
    fn get_counter_clock_wise_z(self) -> Direction {
        match self {
            Down => East,
            Up => West,
            West => Down,
            East => Up,
            _ => panic!("Unable to get Z-rotated facing of {self}"),
        }
    }

    // port: net.minecraft.core.Direction#getCounterClockWise() h=3245778b
    pub fn get_counter_clock_wise(self) -> Direction {
        match self {
            North => West,
            South => East,
            West => South,
            East => North,
            _ => panic!("Unable to get CCW facing of {self}"),
        }
    }

    // port: net.minecraft.core.Direction#getStepX h=9fb7daa2
    pub fn step_x(self) -> i32 {
        self.get_normal().x
    }

    // port: net.minecraft.core.Direction#getStepY h=eae51a06
    pub fn step_y(self) -> i32 {
        self.get_normal().y
    }

    // port: net.minecraft.core.Direction#getStepZ h=2401b75c
    pub fn step_z(self) -> i32 {
        self.get_normal().z
    }

    fn get_normal(self) -> Vec3i {
        match self {
            Down => Vec3i::new(0, -1, 0),
            Up => Vec3i::new(0, 1, 0),
            North => Vec3i::new(0, 0, -1),
            South => Vec3i::new(0, 0, 1),
            West => Vec3i::new(-1, 0, 0),
            East => Vec3i::new(1, 0, 0),
        }
    }

    // port: net.minecraft.core.Direction#getUnitVec3i h=e1084dce
    pub fn get_unit_vec3i(self) -> Vec3i {
        self.get_normal()
    }

    // port: net.minecraft.core.Direction#getUnitVec3 h=e3dd9293
    pub fn get_unit_vec3(self) -> Vec3 {
        let n = self.get_normal();
        Vec3::new(f64::from(n.x), f64::from(n.y), f64::from(n.z))
    }

    // port: net.minecraft.core.Direction#getName h=9825e9b7
    pub fn get_name(self) -> &'static str {
        self.data().2
    }

    // port: net.minecraft.core.Direction#getAxis h=d3bb426a
    pub fn get_axis(self) -> Axis {
        self.data().3
    }

    // port: net.minecraft.core.Direction#byName h=f0f3ba2d
    pub fn by_name(name: &str) -> Option<Direction> {
        Self::VALUES.into_iter().find(|d| d.get_name() == name)
    }

    // port: net.minecraft.core.Direction#from3DDataValue h=20ef7e42
    pub fn from_3d_data_value(data: i32) -> Direction {
        BY_3D_DATA[(data % 6).unsigned_abs() as usize]
    }

    // port: net.minecraft.core.Direction#from2DDataValue h=64b4dd8e
    pub fn from_2d_data_value(data: i32) -> Direction {
        BY_2D_DATA[(data % 4).unsigned_abs() as usize]
    }

    // port: net.minecraft.core.Direction#fromYRot h=628a1a5a
    pub fn from_y_rot(y_rot: f64) -> Direction {
        Self::from_2d_data_value(mth::floor(y_rot / 90.0 + 0.5) & 3)
    }

    // port: net.minecraft.core.Direction#fromAxisAndDirection h=ccb279f7
    pub fn from_axis_and_direction(axis: Axis, direction: AxisDirection) -> Direction {
        let pos = direction == AxisDirection::Positive;
        match axis {
            Axis::X => {
                if pos {
                    East
                } else {
                    West
                }
            }
            Axis::Y => {
                if pos {
                    Up
                } else {
                    Down
                }
            }
            Axis::Z => {
                if pos {
                    South
                } else {
                    North
                }
            }
        }
    }

    // port: net.minecraft.core.Direction#toYRot h=8efcacf3
    pub fn to_y_rot(self) -> f32 {
        ((self.get_2d_data_value() & 3) * 90) as f32
    }

    // port: net.minecraft.core.Direction#getApproximateNearest(double,double,double) h=505c0375
    pub fn get_approximate_nearest(dx: f64, dy: f64, dz: f64) -> Direction {
        Self::get_approximate_nearest_f32(dx as f32, dy as f32, dz as f32)
    }

    // port: net.minecraft.core.Direction#getApproximateNearest(float,float,float) h=a075a866
    pub fn get_approximate_nearest_f32(dx: f32, dy: f32, dz: f32) -> Direction {
        let mut result = North;
        // Java Float.MIN_VALUE: the smallest positive subnormal.
        let mut highest_dot = f32::from_bits(1);
        for direction in Self::VALUES {
            let n = direction.get_normal();
            let dot = dx * n.x as f32 + dy * n.y as f32 + dz * n.z as f32;
            if dot > highest_dot {
                highest_dot = dot;
                result = direction;
            }
        }
        result
    }

    // port: net.minecraft.core.Direction#getApproximateNearest(Vec3) h=b6a81618
    pub fn get_approximate_nearest_vec(vec: &Vec3) -> Direction {
        Self::get_approximate_nearest(vec.x, vec.y, vec.z)
    }

    // port: net.minecraft.core.Direction#getNearest(int,int,int,Direction) h=1f6b891d
    pub fn get_nearest(x: i32, y: i32, z: i32, or_else: Option<Direction>) -> Option<Direction> {
        let (ax, ay, az) = (x.wrapping_abs(), y.wrapping_abs(), z.wrapping_abs());
        if ax > az && ax > ay {
            Some(if x < 0 { West } else { East })
        } else if az > ax && az > ay {
            Some(if z < 0 { North } else { South })
        } else if ay > ax && ay > az {
            Some(if y < 0 { Down } else { Up })
        } else {
            or_else
        }
    }

    // port: net.minecraft.core.Direction#getNearest(Vec3i,Direction) h=f8b35700
    pub fn get_nearest_vec(vec: &Vec3i, or_else: Option<Direction>) -> Option<Direction> {
        Self::get_nearest(vec.x, vec.y, vec.z, or_else)
    }

    // port: net.minecraft.core.Direction#getSerializedName h=f2f5feff
    pub fn get_serialized_name(self) -> &'static str {
        self.get_name()
    }

    // port: net.minecraft.core.Direction#get h=faa7d800
    pub fn get(axis_direction: AxisDirection, axis: Axis) -> Direction {
        Self::VALUES
            .into_iter()
            .find(|d| d.get_axis_direction() == axis_direction && d.get_axis() == axis)
            .unwrap_or_else(|| panic!("No such direction: {axis_direction} {axis}"))
    }

    // port: net.minecraft.core.Direction#isFacingAngle h=1765304c
    pub fn is_facing_angle(self, y_angle: f32) -> bool {
        let radians = y_angle * mth::DEG_TO_RAD;
        let dx = -mth::sin(f64::from(radians));
        let dz = mth::cos(f64::from(radians));
        let n = self.get_normal();
        n.x as f32 * dx + n.z as f32 * dz > 0.0
    }
}

impl fmt::Display for Direction {
    // port: net.minecraft.core.Direction#toString h=e23ec098
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.get_name())
    }
}

/// `Direction.Axis`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub const VALUES: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    // port: net.minecraft.core.Direction$Axis#byName h=e436f279
    pub fn by_name(name: &str) -> Option<Axis> {
        Self::VALUES.into_iter().find(|a| a.get_name() == name)
    }

    // port: net.minecraft.core.Direction$Axis#getName h=9825e9b7
    pub fn get_name(self) -> &'static str {
        match self {
            Axis::X => "x",
            Axis::Y => "y",
            Axis::Z => "z",
        }
    }

    // port: net.minecraft.core.Direction$Axis#isVertical h=356974bd
    pub fn is_vertical(self) -> bool {
        self == Axis::Y
    }

    // port: net.minecraft.core.Direction$Axis#isHorizontal h=b85bda00
    pub fn is_horizontal(self) -> bool {
        self == Axis::X || self == Axis::Z
    }

    // port: net.minecraft.core.Direction$Axis#getPositive h=5bc4d656
    pub fn get_positive(self) -> Direction {
        match self {
            Axis::X => East,
            Axis::Y => Up,
            Axis::Z => South,
        }
    }

    // port: net.minecraft.core.Direction$Axis#getNegative h=cda146a5
    pub fn get_negative(self) -> Direction {
        match self {
            Axis::X => West,
            Axis::Y => Down,
            Axis::Z => North,
        }
    }

    // port: net.minecraft.core.Direction$Axis#getDirections h=140a91c3
    pub fn get_directions(self) -> [Direction; 2] {
        [self.get_positive(), self.get_negative()]
    }

    // port: net.minecraft.core.Direction$Axis#test h=35df669a
    pub fn test(self, input: Option<Direction>) -> bool {
        input.is_some_and(|d| d.get_axis() == self)
    }

    // port: net.minecraft.core.Direction$Axis#getSerializedName h=f2f5feff
    pub fn get_serialized_name(self) -> &'static str {
        self.get_name()
    }

    // port: net.minecraft.core.Direction$Axis#choose(int,int,int) h=12f7f7c6
    pub fn choose(self, x: i32, y: i32, z: i32) -> i32 {
        self.choose_any(x, y, z)
    }

    // port: net.minecraft.core.Direction$Axis#choose(double,double,double) h=39d70bb8
    pub fn choose_f64(self, x: f64, y: f64, z: f64) -> f64 {
        self.choose_any(x, y, z)
    }

    // port: net.minecraft.core.Direction$Axis#choose(boolean,boolean,boolean) h=800260c3
    pub fn choose_bool(self, x: bool, y: bool, z: bool) -> bool {
        self.choose_any(x, y, z)
    }

    fn choose_any<T>(self, x: T, y: T, z: T) -> T {
        match self {
            Axis::X => x,
            Axis::Y => y,
            Axis::Z => z,
        }
    }
}

impl fmt::Display for Axis {
    // port: net.minecraft.core.Direction$Axis#toString h=e23ec098
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.get_name())
    }
}

/// `Direction.AxisDirection`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AxisDirection {
    Positive,
    Negative,
}

impl AxisDirection {
    // port: net.minecraft.core.Direction$AxisDirection#getStep h=6d51ef03
    pub fn get_step(self) -> i32 {
        match self {
            AxisDirection::Positive => 1,
            AxisDirection::Negative => -1,
        }
    }

    // port: net.minecraft.core.Direction$AxisDirection#getName h=9825e9b7
    pub fn get_name(self) -> &'static str {
        match self {
            AxisDirection::Positive => "Towards positive",
            AxisDirection::Negative => "Towards negative",
        }
    }

    // port: net.minecraft.core.Direction$AxisDirection#opposite h=d3b7f57b
    pub fn opposite(self) -> AxisDirection {
        match self {
            AxisDirection::Positive => AxisDirection::Negative,
            AxisDirection::Negative => AxisDirection::Positive,
        }
    }
}

impl fmt::Display for AxisDirection {
    // port: net.minecraft.core.Direction$AxisDirection#toString h=e23ec098
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.get_name())
    }
}
