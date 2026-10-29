//! port: net.minecraft.world.level.ChunkPos @26.3 h=519bc85a

use std::fmt;

use lux_jcompat::{JavaHash, mth};

use super::BlockPos;
use super::section_pos::{self, block_to_section_coord, section_to_block_coord};

pub const REGION_SIZE: i32 = 32;
pub const REGION_MAX_INDEX: i32 = 31;
const COORD_MASK: i64 = 0xFFFF_FFFF;

/// Chunk column coordinate.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

// port: net.minecraft.world.level.ChunkPos#INVALID_CHUNK_POS h=b623d960
pub const INVALID_CHUNK_POS: i64 = ChunkPos::pack(1_875_066, 1_875_066);

impl ChunkPos {
    pub const ZERO: ChunkPos = ChunkPos::new(0, 0);

    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    // port: net.minecraft.world.level.ChunkPos#containing h=76932334
    pub fn containing(pos: &BlockPos) -> ChunkPos {
        ChunkPos::new(block_to_section_coord(pos.x), block_to_section_coord(pos.z))
    }

    // port: net.minecraft.world.level.ChunkPos#unpack h=9f2a5c09
    pub fn unpack(key: i64) -> ChunkPos {
        ChunkPos::new(key as i32, (key >> 32) as i32)
    }

    // port: net.minecraft.world.level.ChunkPos#minFromRegion h=2d37b3f9
    pub fn min_from_region(region_x: i32, region_z: i32) -> ChunkPos {
        ChunkPos::new(region_x << 5, region_z << 5)
    }

    // port: net.minecraft.world.level.ChunkPos#maxFromRegion h=5b7f25b0
    pub fn max_from_region(region_x: i32, region_z: i32) -> ChunkPos {
        ChunkPos::new(
            (region_x << 5).wrapping_add(31),
            (region_z << 5).wrapping_add(31),
        )
    }

    // port: net.minecraft.world.level.ChunkPos#pack() h=b01d5b19
    pub fn as_long(&self) -> i64 {
        Self::pack(self.x, self.z)
    }

    // port: net.minecraft.world.level.ChunkPos#pack(int,int) h=b8c6abde
    pub const fn pack(x: i32, z: i32) -> i64 {
        (x as i64 & COORD_MASK) | ((z as i64 & COORD_MASK) << 32)
    }

    // port: net.minecraft.world.level.ChunkPos#fromSectionNode h=d82999b3
    pub fn from_section_node(section_node: i64) -> i64 {
        Self::pack(section_pos::x(section_node), section_pos::z(section_node))
    }

    // port: net.minecraft.world.level.ChunkPos#pack(BlockPos) h=e808be5f
    pub fn pack_block(pos: &BlockPos) -> i64 {
        Self::pack(block_to_section_coord(pos.x), block_to_section_coord(pos.z))
    }

    // port: net.minecraft.world.level.ChunkPos#getX(long) h=df0df3fe
    pub fn get_x(pos: i64) -> i32 {
        (pos & COORD_MASK) as i32
    }

    // port: net.minecraft.world.level.ChunkPos#getZ(long) h=9d449955
    pub fn get_z(pos: i64) -> i32 {
        (((pos as u64) >> 32) as i64 & COORD_MASK) as i32
    }

    // port: net.minecraft.world.level.ChunkPos#hash h=985f01d0
    pub fn hash(x: i32, z: i32) -> i32 {
        let x_transform = 1_664_525i32.wrapping_mul(x).wrapping_add(1_013_904_223);
        let z_transform = 1_664_525i32
            .wrapping_mul(z ^ -559_038_737)
            .wrapping_add(1_013_904_223);
        x_transform ^ z_transform
    }

    // port: net.minecraft.world.level.ChunkPos#getMiddleBlockX h=d75f322e
    pub fn get_middle_block_x(&self) -> i32 {
        self.get_block_x(8)
    }

    // port: net.minecraft.world.level.ChunkPos#getMiddleBlockZ h=b12ad338
    pub fn get_middle_block_z(&self) -> i32 {
        self.get_block_z(8)
    }

    // port: net.minecraft.world.level.ChunkPos#getMinBlockX h=a652d838
    pub fn get_min_block_x(&self) -> i32 {
        section_to_block_coord(self.x)
    }

    // port: net.minecraft.world.level.ChunkPos#getMinBlockZ h=2e538856
    pub fn get_min_block_z(&self) -> i32 {
        section_to_block_coord(self.z)
    }

    // port: net.minecraft.world.level.ChunkPos#getMaxBlockX h=fd2bb35d
    pub fn get_max_block_x(&self) -> i32 {
        self.get_block_x(15)
    }

    // port: net.minecraft.world.level.ChunkPos#getMaxBlockZ h=b4fc9df8
    pub fn get_max_block_z(&self) -> i32 {
        self.get_block_z(15)
    }

    // port: net.minecraft.world.level.ChunkPos#getRegionX() h=7aeadad6
    pub fn get_region_x(&self) -> i32 {
        self.x >> 5
    }

    // port: net.minecraft.world.level.ChunkPos#getRegionZ() h=301e9b93
    pub fn get_region_z(&self) -> i32 {
        self.z >> 5
    }

    // port: net.minecraft.world.level.ChunkPos#getRegionX(long) h=2f815fff
    pub fn get_region_x_packed(pos: i64) -> i32 {
        Self::get_x(pos) >> 5
    }

    // port: net.minecraft.world.level.ChunkPos#getRegionZ(long) h=2e8b8d51
    pub fn get_region_z_packed(pos: i64) -> i32 {
        Self::get_z(pos) >> 5
    }

    // port: net.minecraft.world.level.ChunkPos#getRegionLocalX h=1e2cb4e2
    pub fn get_region_local_x(&self) -> i32 {
        self.x & 31
    }

    // port: net.minecraft.world.level.ChunkPos#getRegionLocalZ h=b0bb9710
    pub fn get_region_local_z(&self) -> i32 {
        self.z & 31
    }

    // port: net.minecraft.world.level.ChunkPos#getBlockAt h=65f5f48e
    pub fn get_block_at(&self, x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(self.get_block_x(x), y, self.get_block_z(z))
    }

    // port: net.minecraft.world.level.ChunkPos#getBlockX h=e2e4b008
    pub fn get_block_x(&self, offset: i32) -> i32 {
        section_pos::section_to_block_coord_offset(self.x, offset)
    }

    // port: net.minecraft.world.level.ChunkPos#getBlockZ h=cbe10d0d
    pub fn get_block_z(&self, offset: i32) -> i32 {
        section_pos::section_to_block_coord_offset(self.z, offset)
    }

    // port: net.minecraft.world.level.ChunkPos#getMiddleBlockPosition h=35a3808a
    pub fn get_middle_block_position(&self, y: i32) -> BlockPos {
        BlockPos::new(self.get_middle_block_x(), y, self.get_middle_block_z())
    }

    // port: net.minecraft.world.level.ChunkPos#contains h=6faa7f8c
    pub fn contains(&self, pos: &BlockPos) -> bool {
        pos.x >= self.get_min_block_x()
            && pos.z >= self.get_min_block_z()
            && pos.x <= self.get_max_block_x()
            && pos.z <= self.get_max_block_z()
    }

    // port: net.minecraft.world.level.ChunkPos#getWorldPosition h=3f1dd580
    pub fn get_world_position(&self) -> BlockPos {
        BlockPos::new(self.get_min_block_x(), 0, self.get_min_block_z())
    }

    // port: net.minecraft.world.level.ChunkPos#getChessboardDistance(ChunkPos) h=6ed5096d
    pub fn get_chessboard_distance(&self, pos: ChunkPos) -> i32 {
        self.get_chessboard_distance_xz(pos.x, pos.z)
    }

    // port: net.minecraft.world.level.ChunkPos#getChessboardDistance(int,int) h=5a8d6613
    pub fn get_chessboard_distance_xz(&self, x: i32, z: i32) -> i32 {
        mth::chessboard_distance(x, z, self.x, self.z)
    }

    // port: net.minecraft.world.level.ChunkPos#distanceSquared(ChunkPos) h=68734bb3
    pub fn distance_squared(&self, pos: ChunkPos) -> i32 {
        self.distance_squared_xz(pos.x, pos.z)
    }

    // port: net.minecraft.world.level.ChunkPos#distanceSquared(long) h=f7eb206f
    pub fn distance_squared_packed(&self, pos: i64) -> i32 {
        self.distance_squared_xz(Self::get_x(pos), Self::get_z(pos))
    }

    // port: net.minecraft.world.level.ChunkPos#distanceSquared(int,int) h=67911ca7
    fn distance_squared_xz(&self, x: i32, z: i32) -> i32 {
        let dx = x.wrapping_sub(self.x);
        let dz = z.wrapping_sub(self.z);
        dx.wrapping_mul(dx).wrapping_add(dz.wrapping_mul(dz))
    }
}

impl JavaHash for ChunkPos {
    // port: net.minecraft.world.level.ChunkPos#hashCode h=3fbe11e6
    fn java_hash(&self) -> i32 {
        Self::hash(self.x, self.z)
    }
}

impl fmt::Display for ChunkPos {
    // port: net.minecraft.world.level.ChunkPos#toString h=bf4cf06d
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}, {}]", self.x, self.z)
    }
}
