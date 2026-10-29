//! Chunk column payload of `level_chunk_with_light` (docs/protocol/04).

use crate::EncodeError;
use bytes::{BufMut, Bytes, BytesMut};

use crate::codec::nbt::OptionalCompound;
use crate::codec::{
    Decode, DecodeError, Encode, read_byte_array, read_varint, write_byte_array, write_varint,
};
use crate::packets::id_enum;

// port: net.minecraft.world.level.levelgen.Heightmap$Types h=2dd14d00
id_enum! { pub enum HeightmapType(zero) {
    WorldSurfaceWg, WorldSurface, OceanFloorWg, OceanFloor, MotionBlocking, MotionBlockingNoLeaves,
} }

/// `ByteBufCodecs.LONG_ARRAY`: VarInt length + big-endian longs, kept verbatim (no trimming).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LongArray(pub Vec<i64>);

impl Encode for LongArray {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.0.len() as i32);
        self.0.iter().for_each(|v| w.put_i64(*v));
        Ok(())
    }
}

impl Decode for LongArray {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let n = read_varint(r)?;
        let n =
            usize::try_from(n).map_err(|_| DecodeError::Invalid("negative long array length"))?;
        if n > r.len() / 8 {
            return Err(DecodeError::TooLarge {
                what: "long array",
                len: n,
            });
        }
        (0..n)
            .map(|_| i64::decode(r))
            .collect::<Result<_, _>>()
            .map(LongArray)
    }
}

// port: net.minecraft.network.protocol.game.ClientboundLevelChunkPacketData$BlockEntityInfo h=16387051
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct BlockEntityInfo {
    /// `(x & 15) << 4 | (z & 15)`.
    pub packed_xz: i8,
    pub y: i16,
    /// `minecraft:block_entity_type` registry id.
    #[varint]
    pub type_id: i32,
    pub tag: OptionalCompound,
}

const BUFFER_MAX: usize = 2097152;

// port: net.minecraft.network.protocol.game.ClientboundLevelChunkPacketData h=12b7a835
/// `buffer` holds the serialized `LevelChunkSection`s back to back.
// deviation: heightmaps are an ordered list of pairs rather than an `EnumMap`; duplicates are
// kept instead of collapsing to the last value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChunkData {
    pub heightmaps: Vec<(HeightmapType, LongArray)>,
    pub buffer: Bytes,
    pub block_entities: Vec<BlockEntityInfo>,
}

impl Encode for ChunkData {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.heightmaps.encode(w)?;
        write_byte_array(w, &self.buffer, BUFFER_MAX)?;
        self.block_entities.encode(w)?;
        Ok(())
    }
}

impl Decode for ChunkData {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(Self {
            heightmaps: Decode::decode(r)?,
            buffer: Bytes::copy_from_slice(read_byte_array(r, BUFFER_MAX)?),
            block_entities: Decode::decode(r)?,
        })
    }
}
