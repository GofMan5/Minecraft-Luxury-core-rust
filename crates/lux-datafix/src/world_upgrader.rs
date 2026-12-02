//! port: net.minecraft.util.worldupdate.WorldUpgrader @26.3

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::{MultiGzDecoder, ZlibDecoder};
use flate2::write::{GzEncoder, ZlibEncoder};
use lux_nbt::io::{read as read_nbt, read_compressed, write as write_nbt, write_compressed};
use lux_nbt::{CompoundTag, NbtAccounter};

use crate::data_fixers::DataFixer;
use crate::types::DataFixType;

const SECTOR_BYTES: usize = 4096;
const HEADER_SECTORS: usize = 2;
const HEADER_BYTES: usize = SECTOR_BYTES * HEADER_SECTORS;
const MAX_CHUNK_DECOMPRESSED_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WorldUpgradeReport {
    pub level_upgraded: bool,
    pub players_upgraded: usize,
    pub regions_scanned: usize,
    pub chunks_upgraded: usize,
}

/// Upgrades `level.dat`, `playerdata/*.dat`, and all Anvil region chunks (`region`, `DIM-1/region`,
/// `DIM1/region`, and entity/poi regions) inside `world_dir` to `target_version` (`5023` for 26.3).
pub fn upgrade_world(
    world_dir: &Path,
    target_version: i32,
    erase_cache: bool,
) -> io::Result<WorldUpgradeReport> {
    let fixer = DataFixer::new_vanilla();
    let mut report = WorldUpgradeReport::default();

    // 1. Upgrade level.dat
    let level_dat = world_dir.join("level.dat");
    if level_dat.is_file() {
        let f = File::open(&level_dat)?;
        let mut root = read_compressed(&mut BufReader::new(f), &mut NbtAccounter::unlimited_heap())
            .map_err(io::Error::other)?;
        let from = DataFixer::read_data_version(&root);
        if from < target_version {
            fixer.update(DataFixType::Level, &mut root, from, target_version);
            let tmp = world_dir.join("level.dat.tmp");
            {
                let out = File::create(&tmp)?;
                write_compressed(&root, &mut io::BufWriter::new(out)).map_err(io::Error::other)?;
            }
            fs::rename(&tmp, &level_dat)?;
            report.level_upgraded = true;
        }
    }

    // 2. Upgrade playerdata/*.dat
    let playerdata_dir = world_dir.join("playerdata");
    if playerdata_dir.is_dir() {
        for entry in fs::read_dir(&playerdata_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("dat") {
                let f = File::open(&path)?;
                let mut root =
                    read_compressed(&mut BufReader::new(f), &mut NbtAccounter::unlimited_heap())
                        .map_err(io::Error::other)?;
                let from = DataFixer::read_data_version(&root);
                if from < target_version {
                    fixer.update(DataFixType::Player, &mut root, from, target_version);
                    let tmp = path.with_extension("dat.tmp");
                    {
                        let out = File::create(&tmp)?;
                        write_compressed(&root, &mut io::BufWriter::new(out))
                            .map_err(io::Error::other)?;
                    }
                    fs::rename(&tmp, &path)?;
                    report.players_upgraded += 1;
                }
            }
        }
    }

    // 3. Upgrade region / DIM-1/region / DIM1/region (+ entities / poi)
    for rel in [
        "region",
        "entities",
        "poi",
        "DIM-1/region",
        "DIM-1/entities",
        "DIM-1/poi",
        "DIM1/region",
        "DIM1/entities",
        "DIM1/poi",
    ] {
        let dir = world_dir.join(rel);
        if !dir.is_dir() {
            continue;
        }
        let fix_type = if rel.ends_with("entities") {
            DataFixType::EntityChunk
        } else if rel.ends_with("poi") {
            DataFixType::PoiChunk
        } else {
            DataFixType::Chunk
        };
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("mca") {
                report.regions_scanned += 1;
                report.chunks_upgraded +=
                    upgrade_mca_file(&path, &fixer, fix_type, target_version, erase_cache)?;
            }
        }
    }

    Ok(report)
}

fn upgrade_mca_file(
    path: &Path,
    fixer: &DataFixer,
    fix_type: DataFixType,
    target_version: i32,
    erase_cache: bool,
) -> io::Result<usize> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let len = file.metadata()?.len();
    if len < HEADER_BYTES as u64 {
        return Ok(0);
    }
    let mut header = [0u8; HEADER_BYTES];
    file.read_exact(&mut header)?;

    let mut offsets = [0u32; 1024];
    for (i, slot) in offsets.iter_mut().enumerate() {
        let base = i * 4;
        *slot = u32::from_be_bytes([
            header[base],
            header[base + 1],
            header[base + 2],
            header[base + 3],
        ]);
    }

    let mut upgraded_chunks = Vec::<(usize, Vec<u8>)>::new();
    for (idx, &packed) in offsets.iter().enumerate() {
        if packed == 0 {
            continue;
        }
        let sector = (packed >> 8) as u64;
        let count = (packed & 0xFF) as usize;
        if sector < HEADER_SECTORS as u64 || count == 0 {
            continue;
        }
        file.seek(SeekFrom::Start(sector * SECTOR_BYTES as u64))?;
        let mut len_buf = [0u8; 4];
        if file.read_exact(&mut len_buf).is_err() {
            continue;
        }
        let payload_len = u32::from_be_bytes(len_buf) as usize;
        if payload_len < 2 || payload_len > count * SECTOR_BYTES {
            continue;
        }
        let mut mode_buf = [0u8; 1];
        file.read_exact(&mut mode_buf)?;
        let mode = mode_buf[0] & 0x7F;
        let mut compressed = vec![0u8; payload_len - 1];
        file.read_exact(&mut compressed)?;

        let raw_nbt = match mode {
            1 => {
                let mut dec =
                    MultiGzDecoder::new(&compressed[..]).take(MAX_CHUNK_DECOMPRESSED_BYTES + 1);
                let mut out = Vec::new();
                dec.read_to_end(&mut out)?;
                if (out.len() as u64) > MAX_CHUNK_DECOMPRESSED_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "gzip chunk exceeds max decompressed size",
                    ));
                }
                out
            }
            2 => {
                let mut dec =
                    ZlibDecoder::new(&compressed[..]).take(MAX_CHUNK_DECOMPRESSED_BYTES + 1);
                let mut out = Vec::new();
                dec.read_to_end(&mut out)?;
                if (out.len() as u64) > MAX_CHUNK_DECOMPRESSED_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "zlib chunk exceeds max decompressed size",
                    ));
                }
                out
            }
            3 => compressed,
            4 => {
                decode_lz4_block_stream_limited(&compressed, MAX_CHUNK_DECOMPRESSED_BYTES as usize)?
            }
            _ => continue,
        };

        let mut cursor = io::Cursor::new(&raw_nbt);
        let mut root = read_nbt(
            &mut cursor,
            &mut NbtAccounter::create(MAX_CHUNK_DECOMPRESSED_BYTES),
        )
        .map_err(io::Error::other)?;
        let from = DataFixer::read_data_version(&root);
        if from < target_version || erase_cache {
            fixer.update(fix_type, &mut root, from, target_version);
            if erase_cache {
                root.remove("Heightmaps");
                root.remove("isLightOn");
            }
            let mut nbt_buf = Vec::new();
            write_nbt(&root, &mut nbt_buf).map_err(io::Error::other)?;
            let mut out_comp = Vec::new();
            let comp_id = match mode {
                1 => {
                    let mut enc = GzEncoder::new(&mut out_comp, Compression::default());
                    enc.write_all(&nbt_buf)?;
                    enc.finish()?;
                    1u8
                }
                3 => {
                    out_comp = nbt_buf;
                    3u8
                }
                4 => {
                    out_comp = encode_lz4_block_stream(&nbt_buf);
                    4u8
                }
                _ => {
                    let mut enc = ZlibEncoder::new(&mut out_comp, Compression::default());
                    enc.write_all(&nbt_buf)?;
                    enc.finish()?;
                    2u8
                }
            };
            upgraded_chunks.push((idx, frame_chunk_bytes(comp_id, &out_comp)));
        }
    }

    if upgraded_chunks.is_empty() {
        return Ok(0);
    }

    // Rewrite region cleanly with upgraded sectors appended (preserving unchanged chunks)
    let mut all_chunks: Vec<Option<Vec<u8>>> = vec![None; 1024];
    for (idx, &packed) in offsets.iter().enumerate() {
        if let Some((_, bytes)) = upgraded_chunks.iter().find(|(i, _)| *i == idx) {
            all_chunks[idx] = Some(bytes.clone());
            continue;
        }
        if packed == 0 {
            continue;
        }
        let sector = (packed >> 8) as u64;
        let count = (packed & 0xFF) as usize;
        if sector < HEADER_SECTORS as u64 || count == 0 {
            continue;
        }
        file.seek(SeekFrom::Start(sector * SECTOR_BYTES as u64))?;
        let mut len_buf = [0u8; 4];
        if file.read_exact(&mut len_buf).is_err() {
            continue;
        }
        let payload_len = u32::from_be_bytes(len_buf) as usize;
        if payload_len < 2 || payload_len > count * SECTOR_BYTES {
            continue;
        }
        let mut raw = vec![0u8; 4 + payload_len];
        raw[..4].copy_from_slice(&len_buf);
        file.read_exact(&mut raw[4..])?;
        all_chunks[idx] = Some(raw);
    }

    let now_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32);
    let mut new_header = [0u8; HEADER_BYTES];
    let mut body = Vec::new();
    let mut next_sector = HEADER_SECTORS as u32;
    for (idx, maybe) in all_chunks.into_iter().enumerate() {
        if let Some(chunk_bytes) = maybe {
            let sectors = chunk_bytes.len().div_ceil(SECTOR_BYTES).max(1) as u32;
            let packed = (next_sector << 8) | (sectors & 0xFF);
            new_header[idx * 4..idx * 4 + 4].copy_from_slice(&packed.to_be_bytes());
            let ts_off = SECTOR_BYTES + idx * 4;
            new_header[ts_off..ts_off + 4].copy_from_slice(&now_ts.to_be_bytes());
            body.extend_from_slice(&chunk_bytes);
            let pad = (sectors as usize) * SECTOR_BYTES - chunk_bytes.len();
            body.resize(body.len() + pad, 0);
            next_sector += sectors;
        }
    }

    file.seek(SeekFrom::Start(0))?;
    file.set_len((HEADER_BYTES + body.len()) as u64)?;
    file.write_all(&new_header)?;
    file.write_all(&body)?;
    file.sync_data()?;
    Ok(upgraded_chunks.len())
}

fn frame_chunk_bytes(comp_id: u8, payload: &[u8]) -> Vec<u8> {
    let total_len = (1 + payload.len()) as u32;
    let mut out = Vec::with_capacity(4 + 1 + payload.len());
    out.extend_from_slice(&total_len.to_be_bytes());
    out.push(comp_id);
    out.extend_from_slice(payload);
    out
}

fn encode_lz4_block_stream(input: &[u8]) -> Vec<u8> {
    const MAGIC: &[u8; 8] = b"LZ4Block";
    const BLOCK_SIZE: usize = 65_536;
    let mut out = Vec::with_capacity(input.len() + 64);
    let comp_level = 6u8;
    for chunk in input.chunks(BLOCK_SIZE) {
        let compressed = lz4_flex::block::compress(chunk);
        let check = xxhash32_lz4(chunk);
        let (method, payload) = if compressed.len() < chunk.len() {
            (0x20 | comp_level, compressed.as_slice())
        } else {
            (0x10 | comp_level, chunk)
        };
        out.extend_from_slice(MAGIC);
        out.push(method);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
        out.extend_from_slice(&check.to_le_bytes());
        out.extend_from_slice(payload);
    }
    out.extend_from_slice(MAGIC);
    out.push(0x10 | comp_level);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

fn decode_lz4_block_stream_limited(mut input: &[u8], max_bytes: usize) -> io::Result<Vec<u8>> {
    const MAGIC: &[u8; 8] = b"LZ4Block";
    const HEADER_LEN: usize = 21;
    let mut out = Vec::new();
    while !input.is_empty() {
        if input.len() < HEADER_LEN || &input[..8] != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid LZ4Block header",
            ));
        }
        let token = input[8];
        let method = token & 0xF0;
        let comp_len = u32::from_le_bytes(input[9..13].try_into().unwrap()) as usize;
        let decomp_len = u32::from_le_bytes(input[13..17].try_into().unwrap()) as usize;
        let checksum = u32::from_le_bytes(input[17..21].try_into().unwrap());
        input = &input[HEADER_LEN..];
        if comp_len == 0 && decomp_len == 0 {
            break;
        }
        if decomp_len > max_bytes || out.len().saturating_add(decomp_len) > max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "lz4 chunk exceeds max decompressed size",
            ));
        }
        if input.len() < comp_len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated LZ4Block payload",
            ));
        }
        let payload = &input[..comp_len];
        input = &input[comp_len..];
        let block = match method {
            0x10 => payload.to_vec(),
            0x20 => lz4_flex::block::decompress(payload, decomp_len)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unknown LZ4Block method",
                ));
            }
        };
        if xxhash32_lz4(&block) != checksum {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "LZ4Block checksum mismatch",
            ));
        }
        out.extend_from_slice(&block);
    }
    Ok(out)
}

fn xxhash32_lz4(data: &[u8]) -> u32 {
    const P1: u32 = 0x9E37_79B1;
    const P2: u32 = 0x85EB_CA77;
    const P3: u32 = 0xC2B2_AE3D;
    const P4: u32 = 0x27D4_EB2F;
    const P5: u32 = 0x1656_67B1;
    const SEED: u32 = 0x9747_b28c;

    let mut pos = 0usize;
    let mut h32 = if data.len() >= 16 {
        let mut v1 = SEED.wrapping_add(P1).wrapping_add(P2);
        let mut v2 = SEED.wrapping_add(P2);
        let mut v3 = SEED;
        let mut v4 = SEED.wrapping_sub(P1);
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
        SEED.wrapping_add(P5)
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
    (h32 ^ (h32 >> 16)) & 0x0FFF_FFFF
}

pub fn upgrade_nbt_compound(
    fix_type: DataFixType,
    root: &mut CompoundTag,
    target_version: i32,
) -> bool {
    let fixer = DataFixer::new_vanilla();
    let from = DataFixer::read_data_version(root);
    if from < target_version {
        fixer.update(fix_type, root, from, target_version);
        true
    } else {
        false
    }
}
