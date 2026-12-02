//! `java.util.BitSet` and its three wire forms (docs/protocol/00-primitives.md §8).

use crate::EncodeError;
use bytes::{BufMut, BytesMut};

use super::{Decode, DecodeError, Encode, read_byte_array, read_varint, take, write_varint};

/// Little-endian words with trailing zero words trimmed, so equality is by set bits like Java.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct BitSet(Vec<u64>);

impl BitSet {
    pub fn from_words(mut words: Vec<u64>) -> Self {
        while words.last() == Some(&0) {
            words.pop();
        }
        BitSet(words)
    }

    pub fn words(&self) -> &[u64] {
        &self.0
    }

    pub fn get(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }

    pub fn set(&mut self, i: usize, v: bool) {
        if v {
            if self.0.len() <= i / 64 {
                self.0.resize(i / 64 + 1, 0);
            }
            self.0[i / 64] |= 1 << (i % 64);
        } else if let Some(w) = self.0.get_mut(i / 64) {
            *w &= !(1 << (i % 64));
            *self = Self::from_words(std::mem::take(&mut self.0));
        }
    }

    /// Highest set bit + 1 (`BitSet.length()`).
    pub fn len(&self) -> usize {
        self.0
            .last()
            .map_or(0, |w| self.0.len() * 64 - w.leading_zeros() as usize)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `BitSet.toByteArray()`: little-endian bytes, trailing zeros trimmed.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b: Vec<u8> = self.0.iter().flat_map(|w| w.to_le_bytes()).collect();
        b.truncate(self.len().div_ceil(8));
        b
    }

    /// `BitSet.valueOf(byte[])`.
    pub fn from_bytes(b: &[u8]) -> Self {
        Self::from_words(
            b.chunks(8)
                .map(|c| {
                    let mut w = [0u8; 8];
                    w[..c.len()].copy_from_slice(c);
                    u64::from_le_bytes(w)
                })
                .collect(),
        )
    }

    // port: net.minecraft.network.codec.ByteBufCodecs#BIT_SET h=c474741f
    /// `ByteBufCodecs.BIT_SET`: byte array of `toByteArray()` written directly without heap temp.
    pub fn encode_bytes(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let byte_len = self.len().div_ceil(8);
        write_varint(w, byte_len as i32);
        self.put_le_bytes(w, byte_len);
        Ok(())
    }

    pub fn decode_bytes(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let n = r.len();
        read_byte_array(r, n).map(Self::from_bytes)
    }

    // port: net.minecraft.network.FriendlyByteBuf#writeFixedBitSet(ByteBuf,BitSet,int) h=32ee1ff2
    /// Fixed form: exactly `ceil(size / 8)` bytes, no prefix. Fails if a bit at or above `size`
    /// is set (vanilla `EncoderException`).
    pub fn encode_fixed(&self, w: &mut BytesMut, size: usize) -> Result<(), EncodeError> {
        super::check_len("BitSet", self.len(), size)?;
        self.put_le_bytes(w, size.div_ceil(8));
        Ok(())
    }

    #[inline]
    fn put_le_bytes(&self, w: &mut BytesMut, total_bytes: usize) {
        if total_bytes == 0 {
            return;
        }
        w.reserve(total_bytes);
        let mut written = 0usize;
        for &word in &self.0 {
            if written >= total_bytes {
                break;
            }
            let le = word.to_le_bytes();
            let take_n = (total_bytes - written).min(8);
            w.put_slice(&le[..take_n]);
            written += take_n;
        }
        if written < total_bytes {
            w.put_bytes(0, total_bytes - written);
        }
    }

    // port: net.minecraft.network.FriendlyByteBuf#readFixedBitSet(ByteBuf,int) h=776a7778
    /// Bits in the padding of the last byte are kept, as vanilla does.
    pub fn decode_fixed(r: &mut &[u8], size: usize) -> Result<Self, DecodeError> {
        take(r, size.div_ceil(8)).map(Self::from_bytes)
    }
}

// port: net.minecraft.network.FriendlyByteBuf#writeBitSet h=d5869782
/// Default `Encode`/`Decode` is the `long[]` form (`FriendlyByteBuf.writeBitSet`): VarInt word
/// count + big-endian words.
impl Encode for BitSet {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.0.len() as i32);
        self.0.iter().for_each(|x| w.put_u64(*x));
        Ok(())
    }
}

// port: net.minecraft.network.FriendlyByteBuf#readLongArray(ByteBuf) h=ad467599
impl Decode for BitSet {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let n = read_varint(r)?;
        if n < 0 {
            return Err(DecodeError::Invalid("negative long array length"));
        }
        let n = n as usize;
        if n > r.len() / 8 {
            return Err(DecodeError::TooLarge {
                what: "long array",
                len: n,
            });
        }
        Ok(Self::from_words(
            (0..n).map(|_| u64::decode(r)).collect::<Result<_, _>>()?,
        ))
    }
}
