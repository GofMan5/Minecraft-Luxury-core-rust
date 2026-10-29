//! Light section data shared by `level_chunk_with_light` and `light_update` (docs/protocol/04).

use crate::EncodeError;
use bytes::{Bytes, BytesMut};

use crate::codec::{
    BitSet, Decode, DecodeError, Encode, read_byte_array, read_count, write_byte_array, write_count,
};

/// One `DataLayer`: 2048 bytes of nibbles.
const DATA_LAYER_MAX: usize = 2048;

// port: net.minecraft.network.protocol.game.ClientboundLightUpdatePacketData h=bff2e83a
/// Masks are indexed by light section (section index + 1); the update lists hold one layer per set
/// bit of the matching non-empty mask, in ascending order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LightData {
    pub sky_y_mask: BitSet,
    pub block_y_mask: BitSet,
    pub empty_sky_y_mask: BitSet,
    pub empty_block_y_mask: BitSet,
    pub sky_updates: Vec<Bytes>,
    pub block_updates: Vec<Bytes>,
}

fn write_layers(w: &mut BytesMut, layers: &[Bytes]) -> Result<(), EncodeError> {
    write_count(w, layers.len(), i32::MAX as usize)?;
    for l in layers {
        write_byte_array(w, l, DATA_LAYER_MAX)?;
    }
    Ok(())
}

fn read_layers(r: &mut &[u8]) -> Result<Vec<Bytes>, DecodeError> {
    let n = read_count(r, i32::MAX as usize)?;
    // every layer costs at least its length byte
    let mut out = Vec::with_capacity(n.min(r.len()));
    for _ in 0..n {
        out.push(Bytes::copy_from_slice(read_byte_array(r, DATA_LAYER_MAX)?));
    }
    Ok(out)
}

impl Encode for LightData {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.sky_y_mask.encode_bytes(w)?;
        self.block_y_mask.encode_bytes(w)?;
        self.empty_sky_y_mask.encode_bytes(w)?;
        self.empty_block_y_mask.encode_bytes(w)?;
        write_layers(w, &self.sky_updates)?;
        write_layers(w, &self.block_updates)?;
        Ok(())
    }
}

impl Decode for LightData {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(Self {
            sky_y_mask: BitSet::decode_bytes(r)?,
            block_y_mask: BitSet::decode_bytes(r)?,
            empty_sky_y_mask: BitSet::decode_bytes(r)?,
            empty_block_y_mask: BitSet::decode_bytes(r)?,
            sky_updates: read_layers(r)?,
            block_updates: read_layers(r)?,
        })
    }
}
