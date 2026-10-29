//! port: net.minecraft.core.SectionPos @26.3 h=435e8941

use std::ops::Deref;

use lux_jcompat::mth;

use super::{BlockPos, ChunkPos, Direction, Vec3i};
use crate::phys::Vec3;

pub const SECTION_BITS: i32 = 4;
pub const SECTION_SIZE: i32 = 16;
pub const SECTION_BLOCK_COUNT: i32 = 4096;
pub const SECTION_MASK: i32 = 15;
pub const SECTION_HALF_SIZE: i32 = 8;
pub const SECTION_MAX_INDEX: i32 = 15;
const PACKED_X_MASK: i64 = 4_194_303;
const PACKED_Y_MASK: i64 = 1_048_575;
const PACKED_Z_MASK: i64 = 4_194_303;
const Y_OFFSET: i32 = 0;
const Z_OFFSET: i32 = 20;
const X_OFFSET: i32 = 42;
const RELATIVE_X_SHIFT: i32 = 8;
const RELATIVE_Y_SHIFT: i32 = 0;
const RELATIVE_Z_SHIFT: i32 = 4;

/// 16³ chunk-section coordinate; derefs to [`Vec3i`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct SectionPos(pub Vec3i);

impl Deref for SectionPos {
    type Target = Vec3i;
    fn deref(&self) -> &Vec3i {
        &self.0
    }
}

impl SectionPos {
    // port: net.minecraft.core.SectionPos#of(int,int,int) h=e739b00e
    pub fn of(x: i32, y: i32, z: i32) -> SectionPos {
        SectionPos(Vec3i::new(x, y, z))
    }

    // port: net.minecraft.core.SectionPos#of(BlockPos) h=01403a8f
    pub fn of_block(pos: &BlockPos) -> SectionPos {
        Self::of(
            block_to_section_coord(pos.x),
            block_to_section_coord(pos.y),
            block_to_section_coord(pos.z),
        )
    }

    // port: net.minecraft.core.SectionPos#of(ChunkPos,int) h=67c618a1
    pub fn of_chunk(pos: ChunkPos, section_y: i32) -> SectionPos {
        Self::of(pos.x, section_y, pos.z)
    }

    // port: net.minecraft.core.SectionPos#of(Position) h=d24c4c9b
    pub fn of_position(pos: &Vec3) -> SectionPos {
        Self::of(
            block_to_section_coord_f64(pos.x),
            block_to_section_coord_f64(pos.y),
            block_to_section_coord_f64(pos.z),
        )
    }

    // port: net.minecraft.core.SectionPos#of(long) h=7e7f44bd
    pub fn of_long(section_node: i64) -> SectionPos {
        Self::of(x(section_node), y(section_node), z(section_node))
    }

    // port: net.minecraft.core.SectionPos#relativeToBlockX h=352ca4d2
    pub fn relative_to_block_x(&self, relative: i16) -> i32 {
        self.min_block_x() + section_relative_x(relative)
    }

    // port: net.minecraft.core.SectionPos#relativeToBlockY h=4dea8f6d
    pub fn relative_to_block_y(&self, relative: i16) -> i32 {
        self.min_block_y() + section_relative_y(relative)
    }

    // port: net.minecraft.core.SectionPos#relativeToBlockZ h=55a78ad6
    pub fn relative_to_block_z(&self, relative: i16) -> i32 {
        self.min_block_z() + section_relative_z(relative)
    }

    // port: net.minecraft.core.SectionPos#relativeToBlockPos h=198cc303
    pub fn relative_to_block_pos(&self, relative: i16) -> BlockPos {
        BlockPos::new(
            self.relative_to_block_x(relative),
            self.relative_to_block_y(relative),
            self.relative_to_block_z(relative),
        )
    }

    // port: net.minecraft.core.SectionPos#x() h=1c59eaa9
    pub fn x(&self) -> i32 {
        self.0.x
    }

    // port: net.minecraft.core.SectionPos#y() h=d9f758dd
    pub fn y(&self) -> i32 {
        self.0.y
    }

    // port: net.minecraft.core.SectionPos#z() h=880c98a7
    pub fn z(&self) -> i32 {
        self.0.z
    }

    // port: net.minecraft.core.SectionPos#minBlockX h=0c9f7081
    pub fn min_block_x(&self) -> i32 {
        section_to_block_coord(self.x())
    }

    // port: net.minecraft.core.SectionPos#minBlockY h=1d0f5641
    pub fn min_block_y(&self) -> i32 {
        section_to_block_coord(self.y())
    }

    // port: net.minecraft.core.SectionPos#minBlockZ h=e43d8dcc
    pub fn min_block_z(&self) -> i32 {
        section_to_block_coord(self.z())
    }

    // port: net.minecraft.core.SectionPos#maxBlockX h=ba92bb36
    pub fn max_block_x(&self) -> i32 {
        section_to_block_coord_offset(self.x(), 15)
    }

    // port: net.minecraft.core.SectionPos#maxBlockY h=2b40c10a
    pub fn max_block_y(&self) -> i32 {
        section_to_block_coord_offset(self.y(), 15)
    }

    // port: net.minecraft.core.SectionPos#maxBlockZ h=ee784aff
    pub fn max_block_z(&self) -> i32 {
        section_to_block_coord_offset(self.z(), 15)
    }

    // port: net.minecraft.core.SectionPos#origin h=9b1755d7
    pub fn origin(&self) -> BlockPos {
        BlockPos::new(
            section_to_block_coord(self.x()),
            section_to_block_coord(self.y()),
            section_to_block_coord(self.z()),
        )
    }

    // port: net.minecraft.core.SectionPos#center h=34144749
    pub fn center(&self) -> BlockPos {
        self.origin().offset(8, 8, 8)
    }

    // port: net.minecraft.core.SectionPos#chunk h=c4aab826
    pub fn chunk(&self) -> ChunkPos {
        ChunkPos::new(self.x(), self.z())
    }

    // port: net.minecraft.core.SectionPos#asLong() h=70fed4fa
    pub fn as_long(&self) -> i64 {
        as_long(self.x(), self.y(), self.z())
    }

    // port: net.minecraft.core.SectionPos#offset(int,int,int) h=48cd2852
    pub fn offset(&self, x: i32, y: i32, z: i32) -> SectionPos {
        if x == 0 && y == 0 && z == 0 {
            *self
        } else {
            Self::of(
                self.x().wrapping_add(x),
                self.y().wrapping_add(y),
                self.z().wrapping_add(z),
            )
        }
    }
}

// port: net.minecraft.core.SectionPos#offset(long,Direction) h=7bb86068
pub fn offset_packed(section_node: i64, offset: Direction) -> i64 {
    offset_packed_xyz(
        section_node,
        offset.step_x(),
        offset.step_y(),
        offset.step_z(),
    )
}

// port: net.minecraft.core.SectionPos#offset(long,int,int,int) h=e9ecd031
pub fn offset_packed_xyz(section_node: i64, sx: i32, sy: i32, sz: i32) -> i64 {
    as_long(
        x(section_node).wrapping_add(sx),
        y(section_node).wrapping_add(sy),
        z(section_node).wrapping_add(sz),
    )
}

// port: net.minecraft.core.SectionPos#posToSectionCoord h=7a2f1030
pub fn pos_to_section_coord(pos: f64) -> i32 {
    block_to_section_coord(mth::floor(pos))
}

// port: net.minecraft.core.SectionPos#blockToSectionCoord(int) h=548d1d26
pub fn block_to_section_coord(block_coord: i32) -> i32 {
    block_coord >> 4
}

// port: net.minecraft.core.SectionPos#blockToSectionCoord(double) h=0d101933
pub fn block_to_section_coord_f64(coord: f64) -> i32 {
    mth::floor(coord) >> 4
}

// port: net.minecraft.core.SectionPos#sectionRelative h=6ef9095a
pub fn section_relative(block_coord: i32) -> i32 {
    block_coord & 15
}

// port: net.minecraft.core.SectionPos#sectionRelativePos h=1769c21a
pub fn section_relative_pos(pos: &BlockPos) -> i16 {
    let x = section_relative(pos.x);
    let y = section_relative(pos.y);
    let z = section_relative(pos.z);
    (x << RELATIVE_X_SHIFT | z << RELATIVE_Z_SHIFT | y << RELATIVE_Y_SHIFT) as i16
}

// port: net.minecraft.core.SectionPos#sectionRelativeX h=6aa45c11
pub fn section_relative_x(relative: i16) -> i32 {
    ((i32::from(relative) as u32) >> RELATIVE_X_SHIFT) as i32 & 15
}

// port: net.minecraft.core.SectionPos#sectionRelativeY h=0050591d
pub fn section_relative_y(relative: i16) -> i32 {
    ((i32::from(relative) as u32) >> RELATIVE_Y_SHIFT) as i32 & 15
}

// port: net.minecraft.core.SectionPos#sectionRelativeZ h=b6831ae1
pub fn section_relative_z(relative: i16) -> i32 {
    ((i32::from(relative) as u32) >> RELATIVE_Z_SHIFT) as i32 & 15
}

// port: net.minecraft.core.SectionPos#sectionToBlockCoord(int) h=31aa23d5
pub fn section_to_block_coord(section_coord: i32) -> i32 {
    section_coord << 4
}

// port: net.minecraft.core.SectionPos#sectionToBlockCoord(int,int) h=cd09d2e1
pub fn section_to_block_coord_offset(section_coord: i32, offset: i32) -> i32 {
    section_to_block_coord(section_coord).wrapping_add(offset)
}

// port: net.minecraft.core.SectionPos#x(long) h=904d3f55
pub fn x(section_node: i64) -> i32 {
    (section_node >> X_OFFSET) as i32
}

// port: net.minecraft.core.SectionPos#y(long) h=255bb32f
pub fn y(section_node: i64) -> i32 {
    ((section_node << 44) >> 44) as i32
}

// port: net.minecraft.core.SectionPos#z(long) h=6521bf27
pub fn z(section_node: i64) -> i32 {
    ((section_node << 22) >> 42) as i32
}

// port: net.minecraft.core.SectionPos#blockToSection h=bbb59337
pub fn block_to_section(block_node: i64) -> i64 {
    as_long(
        block_to_section_coord(BlockPos::get_x(block_node)),
        block_to_section_coord(BlockPos::get_y(block_node)),
        block_to_section_coord(BlockPos::get_z(block_node)),
    )
}

// port: net.minecraft.core.SectionPos#getZeroNode(int,int) h=472e1187
pub fn get_zero_node(x: i32, z: i32) -> i64 {
    get_zero_node_long(as_long(x, 0, z))
}

// port: net.minecraft.core.SectionPos#getZeroNode(long) h=a0b3b832
pub fn get_zero_node_long(section_node: i64) -> i64 {
    section_node & -1_048_576
}

// port: net.minecraft.core.SectionPos#sectionToChunk h=08d3e293
pub fn section_to_chunk(section_node: i64) -> i64 {
    ChunkPos::pack(x(section_node), z(section_node))
}

// port: net.minecraft.core.SectionPos#asLong(BlockPos) h=0f08a3a1
pub fn as_long_block(pos: &BlockPos) -> i64 {
    as_long(
        block_to_section_coord(pos.x),
        block_to_section_coord(pos.y),
        block_to_section_coord(pos.z),
    )
}

// port: net.minecraft.core.SectionPos#asLong(int,int,int) h=50907a8e
pub fn as_long(x: i32, y: i32, z: i32) -> i64 {
    ((i64::from(x) & PACKED_X_MASK) << X_OFFSET)
        | ((i64::from(y) & PACKED_Y_MASK) << Y_OFFSET)
        | ((i64::from(z) & PACKED_Z_MASK) << Z_OFFSET)
}
