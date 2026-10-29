//! Wire codec: `Encode`/`Decode` traits and the shared VarInt / string / count helpers.
//! Format reference: docs/protocol/00-primitives.md.

pub mod bitset;
pub mod nbt;
pub mod primitives;

use bytes::{BufMut, BytesMut};

pub use bitset::BitSet;
pub use primitives::{Angle, LpVec3, OptionalVarInt, VarInt, VarLong};

/// A failed encode means vanilla's `EncoderException`: the packet is dropped and the connection
/// it was sent to is closed, unless the packet is [`crate::Packet::is_skippable`], in which case
/// it is only dropped and logged at debug. `w` may hold a partial write afterwards.
pub trait Encode {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError>;
}

pub trait Decode: Sized {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError>;
}

/// Length-limited form (`#[max_len = N]` in the derive). For strings `max` counts UTF-16 units,
/// for collections elements, for byte arrays bytes — exactly like the vanilla codec arguments.
pub trait EncodeLimited {
    /// Fails with [`EncodeError::TooLarge`] when `self` exceeds `max`.
    fn encode_limited(&self, w: &mut BytesMut, max: usize) -> Result<(), EncodeError>;
}

pub trait DecodeLimited: Sized {
    fn decode_limited(r: &mut &[u8], max: usize) -> Result<Self, DecodeError>;
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("unexpected end of packet")]
    Eof,
    #[error("VarInt too big")]
    VarIntTooLong,
    #[error("{what}: length {len} exceeds the allowed maximum")]
    TooLarge { what: &'static str, len: usize },
    #[error("malformed UTF-8")]
    BadUtf8,
    #[error("unknown enum ordinal {0}")]
    BadEnum(i32),
    #[error("{0} trailing bytes after packet")]
    Trailing(usize),
    #[error(transparent)]
    Nbt(#[from] lux_nbt::NbtError),
    #[error("{0}")]
    Invalid(&'static str),
}

/// The causes of a vanilla `EncoderException`.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("{what}: length {len} exceeds the allowed maximum {max}")]
    TooLarge {
        what: &'static str,
        len: usize,
        max: usize,
    },
    #[error(transparent)]
    Nbt(#[from] lux_nbt::NbtError),
    #[error("Failed to encode component: {0}")]
    Component(String),
    #[error("{0}")]
    Invalid(&'static str),
}

/// `Err(TooLarge)` when `len > max`.
pub(crate) fn check_len(what: &'static str, len: usize, max: usize) -> Result<(), EncodeError> {
    if len > max {
        return Err(EncodeError::TooLarge { what, len, max });
    }
    Ok(())
}

/// Decodes `T` and requires the whole buffer to be consumed (vanilla: "Packet ... was larger
/// than I expected, found N bytes extra").
pub fn decode_exact<T: Decode>(mut r: &[u8]) -> Result<T, DecodeError> {
    let v = T::decode(&mut r)?;
    if r.is_empty() {
        Ok(v)
    } else {
        Err(DecodeError::Trailing(r.len()))
    }
}

pub fn take<'a>(r: &mut &'a [u8], n: usize) -> Result<&'a [u8], DecodeError> {
    if r.len() < n {
        return Err(DecodeError::Eof);
    }
    let (head, tail) = r.split_at(n);
    *r = tail;
    Ok(head)
}

pub fn read_u8(r: &mut &[u8]) -> Result<u8, DecodeError> {
    Ok(take(r, 1)?[0])
}

// port: net.minecraft.network.VarInt#read h=756219c6
pub fn read_varint(r: &mut &[u8]) -> Result<i32, DecodeError> {
    let mut out = 0i32;
    for n in 0..5 {
        let b = read_u8(r)?;
        // bits shifted past 32 in the 5th byte are dropped, as in vanilla
        out |= ((b & 0x7f) as i32) << (n * 7);
        if b & 0x80 == 0 {
            return Ok(out);
        }
    }
    Err(DecodeError::VarIntTooLong)
}

// port: net.minecraft.network.VarInt#write h=bca07ae9
pub fn write_varint(w: &mut BytesMut, v: i32) {
    let mut v = v as u32;
    while v & !0x7f != 0 {
        w.put_u8((v & 0x7f) as u8 | 0x80);
        v >>= 7;
    }
    w.put_u8(v as u8);
}

// port: net.minecraft.network.VarInt#getByteSize h=c927326c
pub fn varint_size(v: i32) -> usize {
    (1..5).find(|i| (v as u32) >> (i * 7) == 0).unwrap_or(5)
}

// port: net.minecraft.network.VarLong#read h=a7f89c0b
pub fn read_varlong(r: &mut &[u8]) -> Result<i64, DecodeError> {
    let mut out = 0i64;
    for n in 0..10 {
        let b = read_u8(r)?;
        out |= ((b & 0x7f) as i64) << (n * 7);
        if b & 0x80 == 0 {
            return Ok(out);
        }
    }
    Err(DecodeError::VarIntTooLong)
}

// port: net.minecraft.network.VarLong#write h=a4197f4c
pub fn write_varlong(w: &mut BytesMut, v: i64) {
    let mut v = v as u64;
    while v & !0x7f != 0 {
        w.put_u8((v & 0x7f) as u8 | 0x80);
        v >>= 7;
    }
    w.put_u8(v as u8);
}

/// Default `FriendlyByteBuf` string limit.
pub const MAX_STRING_LENGTH: usize = 32767;

// port: net.minecraft.network.Utf8String#read h=99128902
/// `max` is in UTF-16 units. The byte length is checked against `max * 3` before anything is
/// allocated. Malformed UTF-8 is replaced exactly as the JDK does (vanilla never fails here
/// either), so `BadUtf8` is not produced.
pub fn read_string(r: &mut &[u8], max: usize) -> Result<String, DecodeError> {
    let len = read_varint(r)?;
    let max_bytes = max.saturating_mul(3);
    if len < 0 {
        return Err(DecodeError::Invalid(
            "encoded string length is less than zero",
        ));
    }
    let len = len as usize;
    if len > max_bytes {
        return Err(DecodeError::TooLarge {
            what: "encoded string buffer",
            len,
        });
    }
    let s = java_utf8_lossy(take(r, len)?);
    let units = s.encode_utf16().count();
    if units > max {
        return Err(DecodeError::TooLarge {
            what: "decoded string",
            len: units,
        });
    }
    Ok(s)
}

/// `new String(bytes, UTF_8)` with replacement: one U+FFFD per maximal ill-formed subpart, as
/// `from_utf8_lossy`, except that an encoded surrogate (`ED A0..BF xx`) is one U+FFFD, not three.
fn java_utf8_lossy(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_owned();
    }
    let mut out = String::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let b1 = b[i];
        // continuation bytes needed and the allowed range of the first one
        let (need, lo, hi) = match b1 {
            0x00..=0x7F => (0, 0, 0),
            0xC2..=0xDF => (1, 0x80, 0xBF),
            0xE0 => (2, 0xA0, 0xBF),
            0xE1..=0xEF => (2, 0x80, 0xBF), // surrogates are rejected after decoding, as the JDK
            0xF0 => (3, 0x90, 0xBF),
            0xF1..=0xF3 => (3, 0x80, 0xBF),
            0xF4 => (3, 0x80, 0x8F),
            _ => (0, 0, 0), // never a valid lead byte
        };
        if need == 0 {
            out.push(if b1 < 0x80 { b1 as char } else { '\u{FFFD}' });
            i += 1;
            continue;
        }
        let mut cp = u32::from(b1) & 0x3F >> need;
        let mut j = 1;
        while j <= need {
            let ok = |c: u8| {
                if j == 1 {
                    (lo..=hi).contains(&c)
                } else {
                    c & 0xC0 == 0x80
                }
            };
            match b.get(i + j) {
                Some(&c) if ok(c) => cp = cp << 6 | u32::from(c & 0x3F),
                _ => break,
            }
            j += 1;
        }
        i += j;
        let complete = j == need + 1;
        out.push(
            complete
                .then(|| char::from_u32(cp))
                .flatten()
                .unwrap_or('\u{FFFD}'),
        );
    }
    out
}

// port: net.minecraft.network.Utf8String#write h=92bb74eb
pub fn write_string(w: &mut BytesMut, s: &str, max: usize) -> Result<(), EncodeError> {
    check_len("string", s.encode_utf16().count(), max)?;
    // UTF-8 is at most 3 bytes per UTF-16 unit, so the vanilla byte check cannot fire here.
    write_len(w, "string", s.len())?;
    w.put_slice(s.as_bytes());
    Ok(())
}

/// A length prefix; Java lengths are `int`.
fn write_len(w: &mut BytesMut, what: &'static str, n: usize) -> Result<(), EncodeError> {
    check_len(what, n, i32::MAX as usize)?;
    write_varint(w, n as i32);
    Ok(())
}

// port: net.minecraft.network.codec.ByteBufCodecs#readCount h=4c95de58
pub fn read_count(r: &mut &[u8], max: usize) -> Result<usize, DecodeError> {
    let n = read_varint(r)?;
    if n < 0 {
        return Err(DecodeError::Invalid("negative element count"));
    }
    if n as usize > max {
        return Err(DecodeError::TooLarge {
            what: "collection",
            len: n as usize,
        });
    }
    Ok(n as usize)
}

// port: net.minecraft.network.codec.ByteBufCodecs#writeCount h=d2e5e62e
pub fn write_count(w: &mut BytesMut, n: usize, max: usize) -> Result<(), EncodeError> {
    check_len("collection", n, max)?;
    write_len(w, "collection", n)
}

/// Cap on speculative pre-allocation for attacker-controlled counts.
pub(crate) const PREALLOC_CAP: usize = 65536;

// port: net.minecraft.network.FriendlyByteBuf#readByteArray(ByteBuf,int) h=40a273fa
pub fn read_byte_array<'a>(r: &mut &'a [u8], max: usize) -> Result<&'a [u8], DecodeError> {
    let n = read_varint(r)?;
    if n < 0 {
        return Err(DecodeError::Invalid("negative byte array length"));
    }
    if n as usize > max {
        return Err(DecodeError::TooLarge {
            what: "byte array",
            len: n as usize,
        });
    }
    take(r, n as usize)
}

// port: net.minecraft.network.FriendlyByteBuf#writeByteArray(ByteBuf,byte[]) h=61ee2091
pub fn write_byte_array(w: &mut BytesMut, b: &[u8], max: usize) -> Result<(), EncodeError> {
    check_len("byte array", b.len(), max)?;
    write_len(w, "byte array", b.len())?;
    w.put_slice(b);
    Ok(())
}
