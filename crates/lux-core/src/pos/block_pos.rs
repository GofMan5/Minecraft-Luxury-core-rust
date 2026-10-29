//! port: net.minecraft.core.BlockPos @26.3 h=b3f7af80

use std::fmt;
use std::ops::Deref;

use lux_jcompat::mth;

use super::{Axis, Direction, Vec3i};

pub const PACKED_HORIZONTAL_LENGTH: i32 = 26;
pub const PACKED_Y_LENGTH: i32 = 12;
pub const MAX_HORIZONTAL_COORDINATE: i32 = 33_554_431;
const PACKED_X_MASK: i64 = (1 << PACKED_HORIZONTAL_LENGTH) - 1;
const PACKED_Y_MASK: i64 = (1 << PACKED_Y_LENGTH) - 1;
const PACKED_Z_MASK: i64 = (1 << PACKED_HORIZONTAL_LENGTH) - 1;
const Y_OFFSET: i32 = 0;
const Z_OFFSET: i32 = PACKED_Y_LENGTH;
const X_OFFSET: i32 = PACKED_Y_LENGTH + PACKED_HORIZONTAL_LENGTH;

/// Block position; derefs to [`Vec3i`] for the inherited methods.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct BlockPos(pub Vec3i);

impl Deref for BlockPos {
    type Target = Vec3i;
    fn deref(&self) -> &Vec3i {
        &self.0
    }
}

impl From<Vec3i> for BlockPos {
    fn from(v: Vec3i) -> Self {
        BlockPos(v)
    }
}

impl BlockPos {
    pub const ZERO: BlockPos = BlockPos::new(0, 0, 0);

    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        BlockPos(Vec3i::new(x, y, z))
    }

    // port: net.minecraft.core.BlockPos#offset(long,Direction) h=24892152
    pub fn offset_packed(pos: i64, direction: Direction) -> i64 {
        Self::offset_packed_xyz(
            pos,
            direction.step_x(),
            direction.step_y(),
            direction.step_z(),
        )
    }

    // port: net.minecraft.core.BlockPos#offset(long,int,int,int) h=8dab28ea
    pub fn offset_packed_xyz(pos: i64, sx: i32, sy: i32, sz: i32) -> i64 {
        Self::as_long_xyz(
            Self::get_x(pos).wrapping_add(sx),
            Self::get_y(pos).wrapping_add(sy),
            Self::get_z(pos).wrapping_add(sz),
        )
    }

    // port: net.minecraft.core.BlockPos#getX(long) h=7ff23c9c
    pub fn get_x(pos: i64) -> i32 {
        ((pos << (64 - X_OFFSET - PACKED_HORIZONTAL_LENGTH)) >> (64 - PACKED_HORIZONTAL_LENGTH))
            as i32
    }

    // port: net.minecraft.core.BlockPos#getY(long) h=e94bfd4e
    pub fn get_y(pos: i64) -> i32 {
        ((pos << (64 - PACKED_Y_LENGTH)) >> (64 - PACKED_Y_LENGTH)) as i32
    }

    // port: net.minecraft.core.BlockPos#getZ(long) h=09874a22
    pub fn get_z(pos: i64) -> i32 {
        ((pos << (64 - Z_OFFSET - PACKED_HORIZONTAL_LENGTH)) >> (64 - PACKED_HORIZONTAL_LENGTH))
            as i32
    }

    // port: net.minecraft.core.BlockPos#of(long) h=98667a77
    pub fn of(pos: i64) -> BlockPos {
        BlockPos::new(Self::get_x(pos), Self::get_y(pos), Self::get_z(pos))
    }

    // port: net.minecraft.core.BlockPos#containing(double,double,double) h=24cdae3e
    pub fn containing(x: f64, y: f64, z: f64) -> BlockPos {
        BlockPos::new(mth::floor(x), mth::floor(y), mth::floor(z))
    }

    // port: net.minecraft.core.BlockPos#asLong() h=25b5adbf
    pub fn as_long(&self) -> i64 {
        Self::as_long_xyz(self.x, self.y, self.z)
    }

    // port: net.minecraft.core.BlockPos#asLong(int,int,int) h=b0587970
    pub fn as_long_xyz(x: i32, y: i32, z: i32) -> i64 {
        ((i64::from(x) & PACKED_X_MASK) << X_OFFSET)
            | ((i64::from(y) & PACKED_Y_MASK) << Y_OFFSET)
            | ((i64::from(z) & PACKED_Z_MASK) << Z_OFFSET)
    }

    // port: net.minecraft.core.BlockPos#getFlatIndex h=4eb7cad6
    pub fn get_flat_index(neighbor_block_node: i64) -> i64 {
        neighbor_block_node & -16
    }

    // port: net.minecraft.core.BlockPos#min h=81ceb785
    pub fn min(a: &Vec3i, b: &Vec3i) -> BlockPos {
        BlockPos::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))
    }

    // port: net.minecraft.core.BlockPos#max h=4168d974
    pub fn max(a: &Vec3i, b: &Vec3i) -> BlockPos {
        BlockPos::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))
    }

    // port: net.minecraft.core.BlockPos#offset(int,int,int) h=e9626375
    pub fn offset(&self, x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos(self.0.offset(x, y, z))
    }

    // port: net.minecraft.core.BlockPos#offset(Vec3i) h=96959351
    pub fn offset_vec(&self, vec: &Vec3i) -> BlockPos {
        self.offset(vec.x, vec.y, vec.z)
    }

    // port: net.minecraft.core.BlockPos#subtract h=ace83fe7
    pub fn subtract(&self, vec: &Vec3i) -> BlockPos {
        BlockPos(self.0.subtract(vec))
    }

    // port: net.minecraft.core.BlockPos#multiply(int) h=a29f269c
    pub fn multiply(&self, scale: i32) -> BlockPos {
        BlockPos(self.0.multiply(scale))
    }

    // port: net.minecraft.core.BlockPos#above() h=5be9d026
    pub fn above(&self) -> BlockPos {
        self.relative(Direction::Up)
    }

    // port: net.minecraft.core.BlockPos#above(int) h=60c628b7
    pub fn above_n(&self, steps: i32) -> BlockPos {
        self.relative_n(Direction::Up, steps)
    }

    // port: net.minecraft.core.BlockPos#below() h=b10a9666
    pub fn below(&self) -> BlockPos {
        self.relative(Direction::Down)
    }

    // port: net.minecraft.core.BlockPos#below(int) h=49f85bc6
    pub fn below_n(&self, steps: i32) -> BlockPos {
        self.relative_n(Direction::Down, steps)
    }

    // port: net.minecraft.core.BlockPos#north() h=00dd2475
    pub fn north(&self) -> BlockPos {
        self.relative(Direction::North)
    }

    // port: net.minecraft.core.BlockPos#north(int) h=0fabf05e
    pub fn north_n(&self, steps: i32) -> BlockPos {
        self.relative_n(Direction::North, steps)
    }

    // port: net.minecraft.core.BlockPos#south() h=e6815e94
    pub fn south(&self) -> BlockPos {
        self.relative(Direction::South)
    }

    // port: net.minecraft.core.BlockPos#south(int) h=3f0d434f
    pub fn south_n(&self, steps: i32) -> BlockPos {
        self.relative_n(Direction::South, steps)
    }

    // port: net.minecraft.core.BlockPos#west() h=dc7ad301
    pub fn west(&self) -> BlockPos {
        self.relative(Direction::West)
    }

    // port: net.minecraft.core.BlockPos#west(int) h=f7c53d4e
    pub fn west_n(&self, steps: i32) -> BlockPos {
        self.relative_n(Direction::West, steps)
    }

    // port: net.minecraft.core.BlockPos#east() h=ac3488ef
    pub fn east(&self) -> BlockPos {
        self.relative(Direction::East)
    }

    // port: net.minecraft.core.BlockPos#east(int) h=df50a932
    pub fn east_n(&self, steps: i32) -> BlockPos {
        self.relative_n(Direction::East, steps)
    }

    // port: net.minecraft.core.BlockPos#relative(Direction) h=0d4c4bb6
    pub fn relative(&self, direction: Direction) -> BlockPos {
        BlockPos::new(
            self.x.wrapping_add(direction.step_x()),
            self.y.wrapping_add(direction.step_y()),
            self.z.wrapping_add(direction.step_z()),
        )
    }

    // port: net.minecraft.core.BlockPos#relative(Direction,int) h=f5fb8b58
    pub fn relative_n(&self, direction: Direction, steps: i32) -> BlockPos {
        BlockPos(self.0.relative_n(direction, steps))
    }

    // port: net.minecraft.core.BlockPos#relative(Axis,int) h=f9ab6d02
    pub fn relative_axis(&self, axis: Axis, steps: i32) -> BlockPos {
        BlockPos(self.0.relative_axis(axis, steps))
    }

    // port: net.minecraft.core.BlockPos#cross h=ef5763bc
    pub fn cross(&self, up: &Vec3i) -> BlockPos {
        BlockPos(self.0.cross(up))
    }

    // port: net.minecraft.core.BlockPos#atY h=e9908f99
    pub fn at_y(&self, y: i32) -> BlockPos {
        BlockPos::new(self.x, y, self.z)
    }

    // port: net.minecraft.core.BlockPos#immutable h=5a1bb0a2
    pub fn immutable(&self) -> BlockPos {
        *self
    }
}

impl fmt::Display for BlockPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BlockPos{{x={}, y={}, z={}}}", self.x, self.y, self.z)
    }
}

impl lux_jcompat::JavaHash for BlockPos {
    fn java_hash(&self) -> i32 {
        self.0.java_hash()
    }
    fn java_compare(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.0.java_compare(&other.0)
    }
}
