use lux_jcompat::JavaString;

use crate::{CompoundTag, ListTag};

/// One NBT value. Ids follow `TagTypes` (0 = End … 12 = LongArray).
#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    End,
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(JavaString),
    List(ListTag),
    Compound(CompoundTag),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl Tag {
    pub const fn id(&self) -> u8 {
        match self {
            Tag::End => 0,
            Tag::Byte(_) => 1,
            Tag::Short(_) => 2,
            Tag::Int(_) => 3,
            Tag::Long(_) => 4,
            Tag::Float(_) => 5,
            Tag::Double(_) => 6,
            Tag::ByteArray(_) => 7,
            Tag::String(_) => 8,
            Tag::List(_) => 9,
            Tag::Compound(_) => 10,
            Tag::IntArray(_) => 11,
            Tag::LongArray(_) => 12,
        }
    }

    /// Both zeros share the cached `ZERO` (+0.0), so -0.0 never survives a read.
    // port: net.minecraft.nbt.FloatTag#valueOf h=32be71a8
    pub fn float(v: f32) -> Tag {
        Tag::Float(if v == 0.0 { 0.0 } else { v })
    }

    // port: net.minecraft.nbt.DoubleTag#valueOf h=6a5ba95c
    pub fn double(v: f64) -> Tag {
        Tag::Double(if v == 0.0 { 0.0 } else { v })
    }
}

impl From<CompoundTag> for Tag {
    fn from(c: CompoundTag) -> Self {
        Tag::Compound(c)
    }
}

impl From<ListTag> for Tag {
    fn from(l: ListTag) -> Self {
        Tag::List(l)
    }
}
