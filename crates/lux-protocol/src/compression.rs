//! Compressed-packet envelope (docs/protocol/01-connection-login.md §3).

use std::io::{Read, Write};

use bytes::{BufMut, Bytes, BytesMut};
use flate2::Compression;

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

/// zlib stream (RFC 1950) at the default level.
pub fn deflate(raw: &[u8]) -> Bytes {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), Compression::default());
    e.write_all(raw).expect("writing to a Vec cannot fail");
    e.finish().expect("writing to a Vec cannot fail").into()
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
    // read one byte past `declared` to detect an over-long stream
    // ponytail: fresh inflate state per frame (vanilla reuses one Inflater); keep a
    // `flate2::Decompress` per connection if allocation churn shows up in profiles
    flate2::bufread::ZlibDecoder::new(&payload[..])
        .take(declared as u64 + 1)
        .read_to_end(&mut out)
        .map_err(FrameError::Inflate)?;
    if out.len() > declared {
        // ponytail: vanilla silently truncates here; we reject (stricter, harmless to vanilla clients)
        return Err(FrameError::OverlongInflate { declared });
    }
    if out.len() != declared {
        return Err(FrameError::SizeMismatch {
            actual: out.len(),
            declared,
        });
    }
    Ok(out.into())
}
