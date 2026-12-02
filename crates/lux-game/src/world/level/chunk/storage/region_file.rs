//! port: net.minecraft.world.level.chunk.storage.RegionFile @26.3

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::{MultiGzDecoder, ZlibDecoder};
use flate2::write::GzEncoder;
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
            Self::Zlib => Ok(lux_protocol::compression::deflate_fast(raw).to_vec()),
            Self::None => Ok(raw.to_vec()),
            Self::Lz4 => Ok(encode_lz4_block_stream(raw)),
        }
    }

    pub fn compress_bytes(self, raw: &[u8]) -> io::Result<bytes::Bytes> {
        match self {
            Self::Zlib => Ok(lux_protocol::compression::deflate_fast(raw)),
            _ => self.compress(raw).map(bytes::Bytes::from),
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

/// Bitword free-sector allocation bitmap for Anvil `.mca` 4 KiB sectors (`u64` words = 64x denser).
#[derive(Debug, Default)]
pub struct RegionBitmap {
    words: Vec<u64>,
    bit_len: usize,
}

impl RegionBitmap {
    pub fn force(&mut self, from: usize, len: usize) {
        if len == 0 {
            return;
        }
        let end = from + len;
        if end > self.bit_len {
            self.bit_len = end;
        }
        let need_words = end.div_ceil(64);
        if need_words > self.words.len() {
            self.words.resize(need_words, 0);
        }
        for i in from..end {
            self.words[i >> 6] |= 1u64 << (i & 63);
        }
    }

    pub fn free(&mut self, from: usize, len: usize) {
        let end = (from + len).min(self.bit_len);
        for i in from.min(end)..end {
            self.words[i >> 6] &= !(1u64 << (i & 63));
        }
    }

    pub fn allocate(&mut self, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        let mut run = 0usize;
        let mut start = HEADER_SECTORS;
        let mut i = HEADER_SECTORS;
        while i < self.bit_len {
            let word = self.words[i >> 6];
            if (i & 63) == 0 && word == u64::MAX {
                run = 0;
                i += 64;
                continue;
            }
            if (i & 63) == 0 && word == 0 && (self.bit_len - i) >= 64 {
                if run == 0 {
                    start = i;
                }
                let take = 64.min(len - run);
                run += take;
                if run == len {
                    self.force(start, len);
                    return start;
                }
                i += 64;
                continue;
            }
            let used = (word & (1u64 << (i & 63))) != 0;
            if !used {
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
            i += 1;
        }
        let alloc_start = if run > 0 && start + run == self.bit_len {
            start
        } else {
            self.bit_len.max(HEADER_SECTORS)
        };
        self.force(alloc_start, len);
        alloc_start
    }

    pub fn is_used(&self, sector: usize) -> bool {
        if sector >= self.bit_len {
            return false;
        }
        let w = self.words.get(sector >> 6).copied().unwrap_or(0);
        (w & (1u64 << (sector & 63))) != 0
    }

    pub fn highest_used_sector(&self) -> usize {
        for (w_idx, &w) in self.words.iter().enumerate().rev() {
            if w != 0 {
                let top_bit = 63 - w.leading_zeros() as usize;
                return w_idx * 64 + top_bit;
            }
        }
        HEADER_SECTORS - 1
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
    maybe_external: [u64; 16],
    pub used_sectors: RegionBitmap,
    file_sectors: usize,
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
        let mut maybe_external = [0u64; 16];
        let mut used_sectors = RegionBitmap::default();
        used_sectors.force(0, HEADER_SECTORS);
        let file_sectors = size.div_ceil(SECTOR_BYTES).max(HEADER_SECTORS);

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
                    if sec >= HEADER_SECTORS
                        && cnt > 0
                        && sec.saturating_add(cnt).saturating_mul(SECTOR_BYTES) <= size
                    {
                        offsets[i] = raw_off;
                        used_sectors.force(sec, cnt);
                        if cnt == 1 {
                            maybe_external[i >> 6] |= 1u64 << (i & 63);
                        }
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
            maybe_external,
            used_sectors,
            file_sectors,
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
        let mut n = 0usize;
        while n < buf.len() {
            match self.file.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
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
            self.maybe_external[idx >> 6] |= 1u64 << (idx & 63);

            if old_sec >= HEADER_SECTORS && old_cnt > 0 {
                self.used_sectors.free(old_sec, old_cnt);
            }
            let alloc_sec = self.used_sectors.allocate(1);
            let mut sector_buf = [0u8; SECTOR_BYTES];
            sector_buf[0..4].copy_from_slice(&1u32.to_be_bytes());
            sector_buf[4] = (self.compression as u8) | EXTERNAL_FLAG;
            self.file
                .seek(SeekFrom::Start((alloc_sec * SECTOR_BYTES) as u64))?;
            self.file.write_all(&sector_buf)?;
            (alloc_sec, 1)
        } else {
            if (self.maybe_external[idx >> 6] & (1u64 << (idx & 63))) != 0 {
                let ext_dst = self.external_path(pos);
                let _ = fs::remove_file(ext_dst);
                self.maybe_external[idx >> 6] &= !(1u64 << (idx & 63));
            }
            let alloc_sec = if old_sec >= HEADER_SECTORS && old_cnt == needed_sectors {
                old_sec
            } else {
                if old_sec >= HEADER_SECTORS && old_cnt > 0 {
                    self.used_sectors.free(old_sec, old_cnt);
                }
                self.used_sectors.allocate(needed_sectors)
            };

            std::thread_local! {
                static SECTOR_SCRATCH: std::cell::RefCell<Vec<u8>> =
                    std::cell::RefCell::new(Vec::with_capacity(64 * 1024));
            }
            SECTOR_SCRATCH.with(|cell| -> io::Result<()> {
                let mut padded = cell.borrow_mut();
                let target_len = needed_sectors * SECTOR_BYTES;
                padded.clear();
                padded.resize(target_len, 0);
                let stream_len = (1 + compressed.len()) as u32;
                padded[0..4].copy_from_slice(&stream_len.to_be_bytes());
                padded[4] = self.compression as u8;
                padded[5..5 + compressed.len()].copy_from_slice(compressed);

                self.file
                    .seek(SeekFrom::Start((alloc_sec * SECTOR_BYTES) as u64))?;
                self.file.write_all(&padded)?;
                if padded.capacity() > 512 * 1024 {
                    *padded = Vec::with_capacity(64 * 1024);
                }
                Ok(())
            })?;
            (alloc_sec, needed_sectors)
        };
        if new_sec + new_cnt > self.file_sectors {
            self.file_sectors = new_sec + new_cnt;
        }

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
        let need_sectors = (self.used_sectors.highest_used_sector() + 1).max(HEADER_SECTORS);
        if self.file_sectors > need_sectors + 16 {
            self.file.set_len((need_sectors * SECTOR_BYTES) as u64)?;
            self.file_sectors = need_sectors;
        }
        self.file.flush()
    }
}

const STORAGE_SHARDS: usize = 64;
const MAX_OPEN_PER_SHARD: usize = 4;

struct CachedRegionFile {
    file: Arc<Mutex<RegionFile>>,
    last_used: u64,
}

type RegionShardCache = Mutex<(u64, LongOpenHashMap<CachedRegionFile>)>;

/// 64-shard thread-safe multi-file Anvil storage cache (`r.<rx>.<rz>.mca`) allowing concurrent
/// reads/writes/opens across `.mca` files while bounding open file descriptors per shard.
pub struct RegionFileStorage {
    pub region_dir: PathBuf,
    pub compression: CompressionMode,
    shards: Box<[RegionShardCache]>,
}

impl RegionFileStorage {
    pub fn new(region_dir: PathBuf, compression: CompressionMode) -> Self {
        Self {
            region_dir,
            compression,
            shards: (0..STORAGE_SHARDS)
                .map(|_| Mutex::new((0, LongOpenHashMap::new())))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }
    }

    #[inline]
    fn region_key(pos: ChunkPos) -> i64 {
        let rx = pos.x >> 5;
        let rz = pos.z >> 5;
        ChunkPos::new(rx, rz).as_long()
    }

    #[inline]
    fn shard_idx(key: i64) -> usize {
        ((key as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize & (STORAGE_SHARDS - 1)
    }

    fn try_get_cached(&self, key: i64) -> Option<Arc<Mutex<RegionFile>>> {
        let mut guard = self.shards[Self::shard_idx(key)]
            .lock()
            .expect("region storage lock");
        guard.0 = guard.0.wrapping_add(1);
        let seq = guard.0;
        let entry = guard.1.get_mut(&key)?;
        entry.last_used = seq;
        Some(Arc::clone(&entry.file))
    }

    fn get_or_open(&self, pos: ChunkPos) -> io::Result<Arc<Mutex<RegionFile>>> {
        let key = Self::region_key(pos);
        let s_idx = Self::shard_idx(key);
        let mut evicted: Option<Arc<Mutex<RegionFile>>> = None;
        let out = {
            let mut guard = self.shards[s_idx].lock().expect("region storage lock");
            guard.0 = guard.0.wrapping_add(1);
            let seq = guard.0;
            if let Some(existing) = guard.1.get_mut(&key) {
                existing.last_used = seq;
                return Ok(Arc::clone(&existing.file));
            }
            let rx = pos.x >> 5;
            let rz = pos.z >> 5;
            let path = self.region_dir.join(format!("r.{rx}.{rz}.mca"));
            let rf = RegionFile::open(&path, &self.region_dir, self.compression)?;
            let arc = Arc::new(Mutex::new(rf));

            if guard.1.len() >= MAX_OPEN_PER_SHARD {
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
        std::thread_local! {
            static NBT_SCRATCH: std::cell::RefCell<Vec<u8>> =
                std::cell::RefCell::new(Vec::with_capacity(32_768));
        }
        let compressed = NBT_SCRATCH.with(|cell| -> io::Result<bytes::Bytes> {
            let mut raw_nbt = cell.borrow_mut();
            raw_nbt.clear();
            write_nbt(tag, &mut *raw_nbt)?;
            let out = self.compression.compress_bytes(&raw_nbt)?;
            if raw_nbt.capacity() > 262_144 {
                *raw_nbt = Vec::with_capacity(32_768);
            }
            Ok(out)
        })?;
        let rf = self.get_or_open(pos)?;
        let mut guard = rf.lock().expect("region file lock");
        guard.write_compressed_chunk(pos, &compressed)
    }

    pub fn flush_all(&self) -> io::Result<()> {
        let mut handles: Vec<Arc<Mutex<RegionFile>>> = Vec::new();
        for shard in &self.shards {
            let guard = shard.lock().expect("region storage lock");
            for (_, entry) in guard.1.iter() {
                handles.push(Arc::clone(&entry.file));
            }
        }
        for rf in handles {
            let mut guard = rf.lock().expect("region file lock");
            guard.flush()?;
        }
        Ok(())
    }

    pub fn close_all(&self) -> io::Result<()> {
        self.flush_all()?;
        for shard in &self.shards {
            let mut guard = shard.lock().expect("region storage lock");
            guard.1 = LongOpenHashMap::new();
        }
        Ok(())
    }
}
