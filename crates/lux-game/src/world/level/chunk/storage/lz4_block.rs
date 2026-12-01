//! Java `net.jpountz.lz4.LZ4BlockOutputStream` / `LZ4BlockInputStream` compatible framing for
//! Anvil compression mode 4 (`lz4`).

use std::io;

use lz4_flex::block::{compress, decompress};

const MAGIC: &[u8; 8] = b"LZ4Block";
const HEADER_LEN: usize = 21;
const METHOD_RAW: u8 = 0x10;
const METHOD_LZ4: u8 = 0x20;
const BLOCK_SIZE: usize = 65_536;
const XXH32_SEED: u32 = 0x9747_b28c;

/// Standard xxHash32 matching `net.jpountz.xxhash.XXHash32` (`seed = 0x9747b28c`).
fn xxhash32(data: &[u8], seed: u32) -> u32 {
    const P1: u32 = 0x9E37_79B1;
    const P2: u32 = 0x85EB_CA77;
    const P3: u32 = 0xC2B2_AE3D;
    const P4: u32 = 0x27D4_EB2F;
    const P5: u32 = 0x1656_67B1;

    let mut pos = 0usize;
    let mut h32 = if data.len() >= 16 {
        let mut v1 = seed.wrapping_add(P1).wrapping_add(P2);
        let mut v2 = seed.wrapping_add(P2);
        let mut v3 = seed;
        let mut v4 = seed.wrapping_sub(P1);
        while pos + 16 <= data.len() {
            let step = |v: &mut u32, idx: usize| {
                let k = u32::from_le_bytes(data[idx..idx + 4].try_into().unwrap());
                *v = v
                    .wrapping_add(k.wrapping_mul(P2))
                    .rotate_left(13)
                    .wrapping_mul(P1);
            };
            step(&mut v1, pos);
            step(&mut v2, pos + 4);
            step(&mut v3, pos + 8);
            step(&mut v4, pos + 12);
            pos += 16;
        }
        v1.rotate_left(1)
            .wrapping_add(v2.rotate_left(7))
            .wrapping_add(v3.rotate_left(12))
            .wrapping_add(v4.rotate_left(18))
    } else {
        seed.wrapping_add(P5)
    };

    h32 = h32.wrapping_add(data.len() as u32);
    while pos + 4 <= data.len() {
        let k = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap());
        h32 = h32
            .wrapping_add(k.wrapping_mul(P3))
            .rotate_left(17)
            .wrapping_mul(P4);
        pos += 4;
    }
    while pos < data.len() {
        h32 = h32
            .wrapping_add(u32::from(data[pos]).wrapping_mul(P5))
            .rotate_left(11)
            .wrapping_mul(P1);
        pos += 1;
    }

    h32 ^= h32 >> 15;
    h32 = h32.wrapping_mul(P2);
    h32 ^= h32 >> 13;
    h32 = h32.wrapping_mul(P3);
    h32 ^ (h32 >> 16)
}

#[inline]
fn block_check(data: &[u8]) -> u32 {
    xxhash32(data, XXH32_SEED) & 0x0FFF_FFFF
}

/// Encodes `input` into one or more `LZ4Block` frames followed by the EOF trailer.
pub fn encode_lz4_block_stream(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + 64);
    let comp_level = 6u8; // matches 64 KiB blockSize (1 << (10 + 6))
    for chunk in input.chunks(BLOCK_SIZE) {
        let compressed = compress(chunk);
        let check = block_check(chunk);
        let (method, payload) = if compressed.len() < chunk.len() {
            (METHOD_LZ4 | comp_level, compressed.as_slice())
        } else {
            (METHOD_RAW | comp_level, chunk)
        };
        out.extend_from_slice(MAGIC);
        out.push(method);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
        out.extend_from_slice(&check.to_le_bytes());
        out.extend_from_slice(payload);
    }
    // EOF empty block
    out.extend_from_slice(MAGIC);
    out.push(METHOD_RAW | comp_level);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

/// Decodes a Java `LZ4BlockInputStream` byte slice, verifying magic & checksums.
pub fn decode_lz4_block_stream(mut input: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        if input.len() < HEADER_LEN {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated LZ4Block header",
            ));
        }
        if &input[..8] != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid LZ4Block magic",
            ));
        }
        let token = input[8];
        let method = token & 0xF0;
        let comp_len = u32::from_le_bytes(input[9..13].try_into().unwrap()) as usize;
        let orig_len = u32::from_le_bytes(input[13..17].try_into().unwrap()) as usize;
        let check = u32::from_le_bytes(input[17..21].try_into().unwrap());
        input = &input[HEADER_LEN..];

        if orig_len == 0 && comp_len == 0 {
            break;
        }
        if input.len() < comp_len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated LZ4Block payload",
            ));
        }
        let payload = &input[..comp_len];
        input = &input[comp_len..];

        let decoded = match method {
            METHOD_RAW => {
                if payload.len() != orig_len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "LZ4Block raw length mismatch",
                    ));
                }
                payload.to_vec()
            }
            METHOD_LZ4 => decompress(payload, orig_len)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?,
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unsupported LZ4Block method {other:#x}"),
                ));
            }
        };

        let actual_check = block_check(&decoded);
        if actual_check != check {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("LZ4Block checksum mismatch: got {actual_check:#x}, expected {check:#x}"),
            ));
        }
        out.extend_from_slice(&decoded);
    }
    Ok(out)
}
