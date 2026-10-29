//! `Encode`/`Decode` for primitives and small composites (docs/protocol/00-primitives.md §1–§11, §18).

use crate::EncodeError;
use bytes::{BufMut, Bytes, BytesMut};
use uuid::Uuid;

use super::{
    Decode, DecodeError, DecodeLimited, Encode, EncodeLimited, MAX_STRING_LENGTH, PREALLOC_CAP,
    read_byte_array, read_count, read_string, read_u8, read_varint, read_varlong, take,
    write_byte_array, write_count, write_string, write_varint, write_varlong,
};

macro_rules! be_num {
    ($($t:ty => $put:ident),* $(,)?) => {$(
        impl Encode for $t {
            fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> { w.$put(*self);
                Ok(())
            }
        }
        impl Decode for $t {
            fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
                Ok(<$t>::from_be_bytes(take(r, size_of::<$t>())?.try_into().expect("sized")))
            }
        }
    )*};
}
be_num!(i8 => put_i8, u8 => put_u8, i16 => put_i16, u16 => put_u16, i32 => put_i32, u32 => put_u32, u64 => put_u64, i64 => put_i64,
        f32 => put_f32, f64 => put_f64);

impl Encode for bool {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        w.put_u8(*self as u8);
        Ok(())
    }
}
impl Decode for bool {
    // Netty readBoolean: any non-zero byte is true.
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(read_u8(r)? != 0)
    }
}

// port: net.minecraft.core.UUIDUtil#STREAM_CODEC h=dd299946
impl Encode for Uuid {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        w.put_slice(self.as_bytes());
        Ok(())
    }
}
impl Decode for Uuid {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(Uuid::from_bytes(take(r, 16)?.try_into().expect("sized")))
    }
}

/// `String` without an explicit limit uses the vanilla default of 32767 UTF-16 units.
impl Encode for String {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_string(w, self, MAX_STRING_LENGTH)?;
        Ok(())
    }
}
impl Decode for String {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        read_string(r, MAX_STRING_LENGTH)
    }
}
impl EncodeLimited for String {
    fn encode_limited(&self, w: &mut BytesMut, max: usize) -> Result<(), EncodeError> {
        write_string(w, self, max)?;
        Ok(())
    }
}
impl DecodeLimited for String {
    fn decode_limited(r: &mut &[u8], max: usize) -> Result<Self, DecodeError> {
        read_string(r, max)
    }
}

/// Optional / nullable: bool presence prefix, then the value.
impl<T: Encode> Encode for Option<T> {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.is_some().encode(w)?;
        if let Some(v) = self {
            v.encode(w)?;
        }
        Ok(())
    }
}
impl<T: Decode> Decode for Option<T> {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        if bool::decode(r)? {
            T::decode(r).map(Some)
        } else {
            Ok(None)
        }
    }
}
impl<T: EncodeLimited> EncodeLimited for Option<T> {
    fn encode_limited(&self, w: &mut BytesMut, max: usize) -> Result<(), EncodeError> {
        self.is_some().encode(w)?;
        if let Some(v) = self {
            v.encode_limited(w, max)?;
        }
        Ok(())
    }
}
impl<T: DecodeLimited> DecodeLimited for Option<T> {
    fn decode_limited(r: &mut &[u8], max: usize) -> Result<Self, DecodeError> {
        if bool::decode(r)? {
            T::decode_limited(r, max).map(Some)
        } else {
            Ok(None)
        }
    }
}

/// Collection: VarInt count + elements. Unlimited means `Integer.MAX_VALUE` like vanilla `list()`.
impl<T: Encode> Encode for Vec<T> {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.encode_limited(w, i32::MAX as usize)?;
        Ok(())
    }
}
impl<T: Decode> Decode for Vec<T> {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Self::decode_limited(r, i32::MAX as usize)
    }
}
impl<T: Encode> EncodeLimited for Vec<T> {
    fn encode_limited(&self, w: &mut BytesMut, max: usize) -> Result<(), EncodeError> {
        write_count(w, self.len(), max)?;
        self.iter().try_for_each(|v| v.encode(w))?;
        Ok(())
    }
}
impl<T: Decode> DecodeLimited for Vec<T> {
    fn decode_limited(r: &mut &[u8], max: usize) -> Result<Self, DecodeError> {
        let n = read_count(r, max)?;
        if size_of::<T>() == 0 && n > r.len() {
            // a zero-sized element costs no input: cap the loop by what was actually sent
            return Err(DecodeError::TooLarge {
                what: "collection",
                len: n,
            });
        }
        // every non-ZST element takes at least one byte; cap the reservation in bytes, not count
        let mut out = Vec::with_capacity(n.min(r.len()).min(PREALLOC_CAP / size_of::<T>().max(1)));
        for _ in 0..n {
            out.push(T::decode(r)?);
        }
        Ok(out)
    }
}

/// Byte array (`FriendlyByteBuf.writeByteArray`). Unlimited decode is bounded by the buffer.
impl Encode for Bytes {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_byte_array(w, self, usize::MAX)?;
        Ok(())
    }
}
impl Decode for Bytes {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Self::decode_limited(r, r.len())
    }
}
impl EncodeLimited for Bytes {
    fn encode_limited(&self, w: &mut BytesMut, max: usize) -> Result<(), EncodeError> {
        write_byte_array(w, self, max)?;
        Ok(())
    }
}
impl DecodeLimited for Bytes {
    fn decode_limited(r: &mut &[u8], max: usize) -> Result<Self, DecodeError> {
        read_byte_array(r, max).map(Bytes::copy_from_slice)
    }
}

/// Fixed-length run without a prefix: RGB_COLOR `[u8; 3]`, VECTOR3F `[f32; 3]`, QUATERNIONF `[f32; 4]`.
impl<T: Encode, const N: usize> Encode for [T; N] {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.iter().try_for_each(|v| v.encode(w))?;
        Ok(())
    }
}
impl<T: Decode, const N: usize> Decode for [T; N] {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let v = (0..N)
            .map(|_| T::decode(r))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v.try_into()
            .unwrap_or_else(|_| unreachable!("exactly N elements")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct VarInt(pub i32);
impl Encode for VarInt {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.0);
        Ok(())
    }
}
impl Decode for VarInt {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        read_varint(r).map(VarInt)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct VarLong(pub i64);
impl Encode for VarLong {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varlong(w, self.0);
        Ok(())
    }
}
impl Decode for VarLong {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        read_varlong(r).map(VarLong)
    }
}

// port: net.minecraft.network.codec.ByteBufCodecs#OPTIONAL_VAR_INT h=95fbdb41
/// `0` = empty, otherwise `value + 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct OptionalVarInt(pub Option<i32>);
impl Encode for OptionalVarInt {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.0.map_or(0, |v| v.wrapping_add(1)));
        Ok(())
    }
}
impl Decode for OptionalVarInt {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let v = read_varint(r)?;
        Ok(OptionalVarInt((v != 0).then(|| v.wrapping_sub(1))))
    }
}

/// Rotation byte (256 steps per turn).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Angle(pub i8);
impl Angle {
    // port: net.minecraft.util.Mth#packDegrees h=8e6dc99c
    pub fn from_degrees(deg: f32) -> Self {
        // float math, floor, saturating cast to int, then truncate to byte — as vanilla
        Angle((deg * 256.0f32 / 360.0f32).floor() as i32 as i8)
    }
    // port: net.minecraft.util.Mth#unpackDegrees h=39bf4885
    pub fn degrees(self) -> f32 {
        (self.0 as i32 * 360) as f32 / 256.0f32
    }
}
impl Encode for Angle {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.0.encode(w)?;
        Ok(())
    }
}
impl Decode for Angle {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        i8::decode(r).map(Angle)
    }
}

/// Low-precision velocity vector (docs/protocol/00-primitives.md §18).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LpVec3(pub [f64; 3]);

const LP_ABS_MAX: f64 = 1.7179869183E10;
const LP_ABS_MIN: f64 = 3.051944088384301E-5;

/// `Math.round(double)`: half-up, NaN -> 0, saturating. `x - floor(x)` is exact, so no
/// `floor(x + 0.5)` double-rounding error.
fn java_round(x: f64) -> i64 {
    let f = x.floor();
    (if x - f >= 0.5 { f + 1.0 } else { f }) as i64
}

fn lp_unpack(v: i64) -> f64 {
    ((v & 32767) as f64).min(32766.0) * 2.0 / 32766.0 - 1.0
}

fn lp_pack(v: f64) -> i64 {
    java_round((v * 0.5 + 0.5) * 32766.0)
}

// port: net.minecraft.network.LpVec3#write h=180e13ec
impl Encode for LpVec3 {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let [x, y, z] = self.0.map(|v| {
            if v.is_nan() {
                0.0
            } else {
                v.clamp(-LP_ABS_MAX, LP_ABS_MAX)
            }
        });
        let m = x.abs().max(y.abs()).max(z.abs());
        if m < LP_ABS_MIN {
            w.put_u8(0);
            return Ok(());
        }
        let scale = m.ceil() as i64;
        let partial = (scale & 3) != scale;
        let markers = if partial { scale & 3 | 4 } else { scale };
        let s = scale as f64;
        let buf = markers | lp_pack(x / s) << 3 | lp_pack(y / s) << 18 | lp_pack(z / s) << 33;
        w.put_u8(buf as u8);
        w.put_u8((buf >> 8) as u8);
        w.put_i32((buf >> 16) as i32);
        if partial {
            write_varint(w, (scale >> 2) as i32);
        }
        Ok(())
    }
}

// port: net.minecraft.network.LpVec3#read h=d43276dc
impl Decode for LpVec3 {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let lo = read_u8(r)? as i64;
        if lo == 0 {
            return Ok(LpVec3([0.0; 3]));
        }
        let mid = read_u8(r)? as i64;
        let hi = u32::decode(r)? as i64;
        let buf = hi << 16 | mid << 8 | lo;
        let mut scale = lo & 3;
        if lo & 4 == 4 {
            scale |= (read_varint(r)? as u32 as i64) << 2;
        }
        let s = scale as f64;
        Ok(LpVec3([
            lp_unpack(buf >> 3) * s,
            lp_unpack(buf >> 18) * s,
            lp_unpack(buf >> 33) * s,
        ]))
    }
}

/// Pair written as its two fields back to back: map entries (`ByteBufCodecs.map`) and
/// `Pair`/record codecs of two components.
impl<A: Encode, B: Encode> Encode for (A, B) {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.0.encode(w)?;
        self.1.encode(w)?;
        Ok(())
    }
}
impl<A: Decode, B: Decode> Decode for (A, B) {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok((A::decode(r)?, B::decode(r)?))
    }
}
