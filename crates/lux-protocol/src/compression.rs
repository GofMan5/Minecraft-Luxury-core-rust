//! Compressed-packet envelope (docs/protocol/01-connection-login.md §3).

use std::cell::RefCell;
use std::io::Read;

use bytes::{BufMut, Bytes, BytesMut};
use flate2::{Compression, FlushCompress, Status};

struct DeflateScratch {
    comp: flate2::Compress,
    out: Vec<u8>,
}

thread_local! {
    static ZLIB_COMPRESS: RefCell<DeflateScratch> = RefCell::new(DeflateScratch {
        comp: flate2::Compress::new(Compression::default(), true),
        out: Vec::with_capacity(16_384),
    });
}

use crate::codec::{read_varint, write_varint};
use crate::frame::FrameError;

pub const MAXIMUM_UNCOMPRESSED_LENGTH: usize = 8_388_608;

// port: net.minecraft.network.CompressionEncoder#encode h=a57f7326
/// Appends `VarInt(0) + raw` below the threshold, otherwise `VarInt(n) + zlib(raw)` (level 6,
/// `Deflater` default). `deflated` lets a caller reuse an already compressed stream.
pub fn compress_into(
    raw: &[u8],
    threshold: u32,
    deflated: impl FnOnce() -> Bytes,
    out: &mut BytesMut,
) -> Result<(), FrameError> {
    if raw.len() > MAXIMUM_UNCOMPRESSED_LENGTH {
        return Err(FrameError::PacketTooBig(raw.len()));
    }
    if raw.len() < threshold as usize {
        write_varint(out, 0);
        out.put_slice(raw);
    } else {
        write_varint(out, raw.len() as i32);
        out.put_slice(&deflated());
    }
    Ok(())
}

/// zlib stream (RFC 1950) at the default level, reusing a per-thread compressor and returning an
/// exact-sized `Bytes` without slack heap capacity.
pub fn deflate(raw: &[u8]) -> Bytes {
    ZLIB_COMPRESS.with(|cell| {
        let mut sc = cell.borrow_mut();
        let DeflateScratch { comp, out } = &mut *sc;
        comp.reset();
        out.clear();
        let initial_need = (raw.len() / 8).clamp(256, 16_384);
        if out.capacity() < initial_need {
            out.reserve(initial_need - out.capacity());
        }
        loop {
            if out.len() == out.capacity() {
                let extra = raw
                    .len()
                    .saturating_sub(comp.total_in() as usize)
                    .clamp(256, 32_768);
                out.reserve(extra);
            }
            let prev_in = comp.total_in() as usize;
            let status = comp
                .compress_vec(&raw[prev_in..], out, FlushCompress::Finish)
                .expect("zlib compress into Vec cannot fail");
            match status {
                Status::StreamEnd => break,
                Status::Ok | Status::BufError => {
                    if out.len() == out.capacity() {
                        out.reserve(out.capacity().max(256));
                    } else if comp.total_in() as usize >= raw.len() {
                        out.reserve(256);
                    }
                }
            }
        }
        let res = Bytes::copy_from_slice(out);
        if out.capacity() > 131_072 {
            *out = Vec::with_capacity(16_384);
        }
        res
    })
}

// port: net.minecraft.network.CompressionDecoder#decode h=7499926d
/// Unwraps one envelope with `validateDecompressed = true` (the server side).
pub fn decompress(body: Bytes, threshold: u32) -> Result<Bytes, FrameError> {
    let mut r = &body[..];
    let declared = read_varint(&mut r)?;
    let payload = body.slice(body.len() - r.len()..);
    if declared == 0 {
        return Ok(payload); // no "should have been compressed" check, as vanilla
    }
    if (declared as i64) < threshold as i64 {
        return Err(FrameError::BelowThreshold {
            size: declared,
            threshold,
        });
    }
    let declared = declared as usize;
    if declared > MAXIMUM_UNCOMPRESSED_LENGTH {
        return Err(FrameError::TooLarge(declared));
    }
    let mut out = Vec::with_capacity(declared);
    // Like vanilla's fixed-size output buffer: inflate at most `declared` bytes and silently drop
    // the rest of an over-long stream.
    // ponytail: fresh inflate state per frame (vanilla reuses one Inflater); keep a
    // `flate2::Decompress` per connection if allocation churn shows up in profiles
    flate2::bufread::ZlibDecoder::new(&payload[..])
        .take(declared as u64)
        .read_to_end(&mut out)
        .map_err(FrameError::Inflate)?;
    if out.len() != declared {
        return Err(FrameError::SizeMismatch {
            actual: out.len(),
            declared,
        });
    }
    Ok(out.into())
}
