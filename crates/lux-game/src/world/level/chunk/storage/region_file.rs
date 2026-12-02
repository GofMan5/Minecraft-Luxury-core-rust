//! port: net.minecraft.world.level.chunk.storage.RegionFile @26.3

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::{MultiGzDecoder, ZlibDecoder};
use flate2::write::{GzEncoder, ZlibEncoder};
use indexmap::IndexMap;
use lux_core::ChunkPos;
use lux_jcompat::LongOpenHashMap;
use lux_nbt::io::{read as read_nbt, write as write_nbt};
use lux_nbt::{CompoundTag, NbtAccounter};

use super::lz4_block::{decode_lz4_block_stream, encode_lz4_block_stream};

const SECTOR_BYTES: usize = 4096;
const HEADER_SECTORS: usize = 2;
const HEADER_BYTES: usize = SECTOR_BYTES * HEADER_SECTORS;
const EXTERNAL_FLAG: u8 = 0x80;
const EXTERNAL_SECTOR_THRESHOLD: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompressionMode {
    Gzip = 1,
    #[default]
    Zlib = 2,
    None = 3,
    Lz4 = 4,
}

impl CompressionMode {
    pub fn from_id(id: u8) -> Option<Self> {
        match id & 0x7F {
            1 => Some(Self::Gzip),
            2 => Some(Self::Zlib),
            3 => Some(Self::None),
            4 => Some(Self::Lz4),
            _ => None,
        }
    }

    pub fn from_config_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "gzip" => Some(Self::Gzip),
            "deflate" | "zlib" => Some(Self::Zlib),
            "none" | "raw" => Some(Self::None),
            "lz4" => Some(Self::Lz4),
            _ => None,
        }
    }

    pub fn compress(self, raw: &[u8]) -> io::Result<Vec<u8>> {
        match self {
            Self::Gzip => {
                let mut enc = GzEncoder::new(Vec::new(), Compression::default());
                enc.write_all(raw)?;
                enc.finish()
            }
            Self::Zlib => {
                let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
                enc.write_all(raw)?;
                enc.finish()
            }
            Self::None => Ok(raw.to_vec()),
            Self::Lz4 => Ok(encode_lz4_block_stream(raw)),
        }
    }

    pub fn decompress(self, payload: &[u8]) -> io::Result<Vec<u8>> {
        match self {
            Self::Gzip => {
                let mut dec = MultiGzDecoder::new(payload);
                let mut out = Vec::new();
                dec.read_to_end(&mut out)?;
                Ok(out)
            }
            Self::Zlib => {
                let mut dec = ZlibDecoder::new(payload);
                let mut out = Vec::new();
                dec.read_to_end(&mut out)?;
                Ok(out)
            }
            Self::None => Ok(payload.to_vec()),
            Self::Lz4 => decode_lz4_block_stream(payload),
        }
    }
}

/// Dynamic free-sector allocation bitmap for Anvil `.mca` 4 KiB sectors.
#[derive(Debug, Default)]
pub struct RegionBitmap {
    used: Vec<bool>,
}

impl RegionBitmap {
    pub fn force(&mut self, from: usize, len: usize) {
        let end = from + len;
        if end > self.used.len() {
            self.used.resize(end, false);
        }
        for slot in &mut self.used[from..end] {
            *slot = true;
        }
    }

    pub fn free(&mut self, from: usize, len: usize) {
        let end = (from + len).min(self.used.len());
        for slot in &mut self.used[from.min(end)..end] {
            *slot = false;
        }
    }

    pub fn allocate(&mut self, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        let mut run = 0usize;
        let mut start = HEADER_SECTORS;
        for i in HEADER_SECTORS..self.used.len() {
            if !self.used[i] {
                if run == 0 {
                    start = i;
                }
                run += 1;
                if run == len {
                    self.force(start, len);
                    return start;
                }
            } else {
                run = 0;
            }
        }
        let alloc_start = if run > 0 && start + run == self.used.len() {
            start
        } else {
            self.used.len().max(HEADER_SECTORS)
        };
        self.force(alloc_start, len);
        alloc_start
    }

    pub fn is_used(&self, sector: usize) -> bool {
        self.used.get(sector).copied().unwrap_or(false)
    }
}

/// Anvil `.mca` region file (`32x32 = 1024` chunks per file).
pub struct RegionFile {
    pub path: PathBuf,
    pub external_dir: PathBuf,
    pub compression: CompressionMode,
    file: File,
    offsets: [u32; 1024],
    timestamps: [u32; 1024],
    pub used_sectors: RegionBitmap,
}

impl RegionFile {
    pub fn open(
        path: &Path,
        external_dir: &Path,
        compression: CompressionMode,
    ) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir_all(external_dir)?;

        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)?;

        let size = file.metadata()?.len() as usize;
        let mut offsets = [0u32; 1024];
        let mut timestamps = [0u32; 1024];
        let mut used_sectors = RegionBitmap::default();
        used_sectors.force(0, HEADER_SECTORS);

        if size == 0 {
            let zero_header = [0u8; HEADER_BYTES];
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&zero_header)?;
            file.flush()?;
        } else {
            let mut hdr = vec![0u8; HEADER_BYTES.min(size)];
            file.seek(SeekFrom::Start(0))?;
            file.read_exact(&mut hdr)?;
            if hdr.len() < HEADER_BYTES {
                hdr.resize(HEADER_BYTES, 0);
                file.seek(SeekFrom::Start(0))?;
                file.write_all(&hdr)?;
            }
            for i in 0..1024 {
                let raw_off = u32::from_be_bytes(hdr[i * 4..i * 4 + 4].try_into().unwrap());
                let raw_ts =
                    u32::from_be_bytes(hdr[4096 + i * 4..4096 + i * 4 + 4].try_into().unwrap());
                timestamps[i] = raw_ts;
                if raw_off != 0 {
                    let sec = (raw_off >> 8) as usize;
                    let cnt = (raw_off & 0xFF) as usize;
                    if sec >= HEADER_SECTORS && cnt > 0 && sec * SECTOR_BYTES <= size {
                        offsets[i] = raw_off;
                        used_sectors.force(sec, cnt);
                    }
                }
            }
        }

        Ok(Self {
            path: path.to_path_buf(),
            external_dir: external_dir.to_path_buf(),
            compression,
            file,
            offsets,
            timestamps,
            used_sectors,
        })
    }

    #[inline]
    fn slot(pos: ChunkPos) -> usize {
        ((pos.x & 31) as usize) + ((pos.z & 31) as usize) * 32
    }

    fn external_path(&self, pos: ChunkPos) -> PathBuf {
        self.external_dir.join(format!("c.{}.{}.mcc", pos.x, pos.z))
    }

    pub fn has_chunk(&self, pos: ChunkPos) -> bool {
        self.offsets[Self::slot(pos)] != 0
    }

    pub fn read_chunk_nbt(&mut self, pos: ChunkPos) -> io::Result<Option<CompoundTag>> {
        let raw_off = self.offsets[Self::slot(pos)];
        if raw_off == 0 {
            return Ok(None);
        }
        let sec = (raw_off >> 8) as usize;
        let cnt = (raw_off & 0xFF) as usize;
        let mut buf = vec![0u8; cnt * SECTOR_BYTES];
        self.file
            .seek(SeekFrom::Start((sec * SECTOR_BYTES) as u64))?;
        let n = self.file.read(&mut buf)?;
        if n < 5 {
            return Ok(None);
        }
        let declared_len = u32::from_be_bytes(buf[0..4].try_into().unwrap()) as usize;
        let ver_byte = buf[4];
        let Some(mode) = CompressionMode::from_id(ver_byte) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown Anvil compression id {ver_byte}"),
            ));
        };

        let raw_nbt = if (ver_byte & EXTERNAL_FLAG) != 0 {
            let ext = fs::read(self.external_path(pos))?;
            mode.decompress(&ext)?
        } else {
            if declared_len == 0 || declared_len - 1 > n.saturating_sub(5) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "truncated chunk stream in .mca",
                ));
            }
            mode.decompress(&buf[5..5 + (declared_len - 1)])?
        };

        let mut cursor = &raw_nbt[..];
        let mut acc = NbtAccounter::unlimited_heap();
        let tag = read_nbt(&mut cursor, &mut acc)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        Ok(Some(tag))
    }

    pub fn write_chunk_nbt(&mut self, pos: ChunkPos, tag: &CompoundTag) -> io::Result<()> {
        let mut raw_nbt = Vec::new();
        write_nbt(tag, &mut raw_nbt)?;
        let compressed = self.compression.compress(&raw_nbt)?;
        self.write_compressed_chunk(pos, &compressed)
    }

    /// Writes an already-compressed NBT payload to the chunk slot inside this `.mca` file.
    pub fn write_compressed_chunk(&mut self, pos: ChunkPos, compressed: &[u8]) -> io::Result<()> {
        let idx = Self::slot(pos);
        let old_off = self.offsets[idx];
        let old_sec = (old_off >> 8) as usize;
        let old_cnt = (old_off & 0xFF) as usize;

        let total_stream_len = 5 + compressed.len();
        let needed_sectors = total_stream_len.div_ceil(SECTOR_BYTES);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as u32);

        let (new_sec, new_cnt) = if needed_sectors >= EXTERNAL_SECTOR_THRESHOLD {
            let ext_tmp = self
                .external_dir
                .join(format!("c.{}.{}.mcc.tmp", pos.x, pos.z));
            let ext_dst = self.external_path(pos);
            fs::write(&ext_tmp, compressed)?;
            fs::rename(ext_tmp, ext_dst)?;

            if old_sec >= HEADER_SECTORS && old_cnt > 0 {
                self.used_sectors.free(old_sec, old_cnt);
            }
            let alloc_sec = self.used_sectors.allocate(1);
            let mut sector_buf = vec![0u8; SECTOR_BYTES];
            sector_buf[0..4].copy_from_slice(&1u32.to_be_bytes());
            sector_buf[4] = (self.compression as u8) | EXTERNAL_FLAG;
            self.file
                .seek(SeekFrom::Start((alloc_sec * SECTOR_BYTES) as u64))?;
            self.file.write_all(&sector_buf)?;
            (alloc_sec, 1)
        } else {
            let alloc_sec = if old_sec >= HEADER_SECTORS && old_cnt == needed_sectors {
                old_sec
            } else {
                if old_sec >= HEADER_SECTORS && old_cnt > 0 {
                    self.used_sectors.free(old_sec, old_cnt);
                }
                self.used_sectors.allocate(needed_sectors)
            };

            let mut padded = vec![0u8; needed_sectors * SECTOR_BYTES];
            let stream_len = (1 + compressed.len()) as u32;
            padded[0..4].copy_from_slice(&stream_len.to_be_bytes());
            padded[4] = self.compression as u8;
            padded[5..5 + compressed.len()].copy_from_slice(compressed);

            self.file
                .seek(SeekFrom::Start((alloc_sec * SECTOR_BYTES) as u64))?;
            self.file.write_all(&padded)?;
            (alloc_sec, needed_sectors)
        };

        let packed_off = ((new_sec as u32) << 8) | (new_cnt as u32);
        self.offsets[idx] = packed_off;
        self.timestamps[idx] = ts;

        self.file.seek(SeekFrom::Start((idx * 4) as u64))?;
        self.file.write_all(&packed_off.to_be_bytes())?;
        self.file.seek(SeekFrom::Start((4096 + idx * 4) as u64))?;
        self.file.write_all(&ts.to_be_bytes())?;
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

const MAX_OPEN_REGION_FILES: usize = 64;

struct CachedRegionFile {
    file: Arc<Mutex<RegionFile>>,
    last_used: u64,
}

/// Thread-safe multi-file Anvil storage cache (`r.<rx>.<rz>.mca`) allowing concurrent reads/writes
/// across distinct `.mca` files while bounding open file descriptors with LRU eviction.
pub struct RegionFileStorage {
    pub region_dir: PathBuf,
    pub compression: CompressionMode,
    files: Mutex<(u64, LongOpenHashMap<CachedRegionFile>)>,
}

impl RegionFileStorage {
    pub fn new(region_dir: PathBuf, compression: CompressionMode) -> Self {
        Self {
            region_dir,
            compression,
            files: Mutex::new((0, LongOpenHashMap::new())),
        }
    }

    #[inline]
    fn region_key(pos: ChunkPos) -> i64 {
        let rx = pos.x >> 5;
        let rz = pos.z >> 5;
        ChunkPos::new(rx, rz).as_long()
    }

    fn try_get_cached(&self, key: i64) -> Option<Arc<Mutex<RegionFile>>> {
        let mut guard = self.files.lock().expect("region storage lock");
        guard.0 = guard.0.wrapping_add(1);
        let seq = guard.0;
        let entry = guard.1.get_mut(&key)?;
        entry.last_used = seq;
        Some(Arc::clone(&entry.file))
    }

    fn get_or_open(&self, pos: ChunkPos) -> io::Result<Arc<Mutex<RegionFile>>> {
        let key = Self::region_key(pos);
        let mut evicted: Option<Arc<Mutex<RegionFile>>> = None;
        let out = {
            let mut guard = self.files.lock().expect("region storage lock");
            guard.0 = guard.0.wrapping_add(1);
            let seq = guard.0;
            if let Some(existing) = guard.1.get_mut(&key) {
                existing.last_used = seq;
                return Ok(Arc::clone(&existing.file));
            }
            // Open inside the storage mutex so concurrent writers never race to zero-init
            // a brand-new `.mca` file's 8 KiB header.
            let rx = pos.x >> 5;
            let rz = pos.z >> 5;
            let path = self.region_dir.join(format!("r.{rx}.{rz}.mca"));
            let rf = RegionFile::open(&path, &self.region_dir, self.compression)?;
            let arc = Arc::new(Mutex::new(rf));

            if guard.1.len() >= MAX_OPEN_REGION_FILES {
                let mut oldest: Option<(i64, u64)> = None;
                for (&k, entry) in guard.1.iter() {
                    if Arc::strong_count(&entry.file) == 1
                        && oldest.is_none_or(|(_, prev_seq)| entry.last_used < prev_seq)
                    {
                        oldest = Some((k, entry.last_used));
                    }
                }
                if let Some((evict_key, _)) = oldest
                    && let Some(old_entry) = guard.1.remove(&evict_key)
                {
                    evicted = Some(old_entry.file);
                }
            }
            guard.1.insert(
                key,
                CachedRegionFile {
                    file: Arc::clone(&arc),
                    last_used: seq,
                },
            );
            arc
        };
        if let Some(ev) = evicted
            && let Ok(mut f) = ev.lock()
        {
            let _ = f.flush();
        }
        Ok(out)
    }

    pub fn read_chunk(&self, pos: ChunkPos) -> io::Result<Option<CompoundTag>> {
        let key = Self::region_key(pos);
        let rf = if let Some(cached) = self.try_get_cached(key) {
            cached
        } else {
            let rx = pos.x >> 5;
            let rz = pos.z >> 5;
            let path = self.region_dir.join(format!("r.{rx}.{rz}.mca"));
            if !path.is_file() {
                return Ok(None);
            }
            self.get_or_open(pos)?
        };
        let mut guard = rf.lock().expect("region file lock");
        guard.read_chunk_nbt(pos)
    }

    pub fn write_chunk(&self, pos: ChunkPos, tag: &CompoundTag) -> io::Result<()> {
        // Encode NBT and compress outside `RegionFile` mutex so multiple threads writing
        // to the same `.mca` run compression in parallel across all cores.
        let mut raw_nbt = Vec::new();
        write_nbt(tag, &mut raw_nbt)?;
        let compressed = self.compression.compress(&raw_nbt)?;
        let rf = self.get_or_open(pos)?;
        let mut guard = rf.lock().expect("region file lock");
        guard.write_compressed_chunk(pos, &compressed)
    }

    pub fn flush_all(&self) -> io::Result<()> {
        let handles: Vec<Arc<Mutex<RegionFile>>> = {
            let guard = self.files.lock().expect("region storage lock");
            let mut list = Vec::with_capacity(guard.1.len());
            let mut idx_map: IndexMap<usize, Arc<Mutex<RegionFile>>> = IndexMap::new();
            for (_, entry) in guard.1.iter() {
                let ptr = Arc::as_ptr(&entry.file) as usize;
                idx_map.insert(ptr, Arc::clone(&entry.file));
            }
            for (_, rf) in idx_map {
                list.push(rf);
            }
            list
        };
        for rf in handles {
            let mut guard = rf.lock().expect("region file lock");
            guard.flush()?;
        }
        Ok(())
    }

    pub fn close_all(&self) -> io::Result<()> {
        self.flush_all()?;
        let mut guard = self.files.lock().expect("region storage lock");
        guard.1 = LongOpenHashMap::new();
        Ok(())
    }
}
