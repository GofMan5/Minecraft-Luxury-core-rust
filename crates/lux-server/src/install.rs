//! Server jar installer (`luxd install --jar <path>`): verifies bundler SHA-1, opens the
//! bundled inner jar (`META-INF/versions/26.3/server-26.3.jar`), and extracts `data/minecraft/**`
//! to `<server>/vanilla/26.3/` (ARCHITECTURE §8.1).

use std::fs;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use flate2::read::DeflateDecoder;
use lux_data::version;
use sha1::{Digest, Sha1};

struct ZipEntry {
    name: String,
    method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    local_header_offset: usize,
}

fn le_u16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn parse_central_directory(zip: &[u8]) -> Result<Vec<ZipEntry>> {
    // Search backwards for End of Central Directory (PK\x05\x06).
    let min_pos = zip.len().saturating_sub(65_557);
    let eocd_pos = (min_pos..=zip.len().saturating_sub(22))
        .rev()
        .find(|&i| &zip[i..i + 4] == b"PK\x05\x06")
        .context("ZIP EOCD signature not found")?;

    let entry_count = usize::from(le_u16(&zip[eocd_pos + 10..eocd_pos + 12]));
    let cd_offset = le_u32(&zip[eocd_pos + 16..eocd_pos + 20]) as usize;
    ensure!(cd_offset < zip.len(), "invalid central directory offset");

    let mut pos = cd_offset;
    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        ensure!(
            pos + 46 <= zip.len() && &zip[pos..pos + 4] == b"PK\x01\x02",
            "corrupt central directory header"
        );
        let method = le_u16(&zip[pos + 10..pos + 12]);
        let compressed_size = le_u32(&zip[pos + 20..pos + 24]) as usize;
        let uncompressed_size = le_u32(&zip[pos + 24..pos + 28]) as usize;
        let name_len = usize::from(le_u16(&zip[pos + 28..pos + 30]));
        let extra_len = usize::from(le_u16(&zip[pos + 30..pos + 32]));
        let comment_len = usize::from(le_u16(&zip[pos + 32..pos + 34]));
        let local_header_offset = le_u32(&zip[pos + 42..pos + 46]) as usize;
        let name_start = pos + 46;
        let name_end = name_start + name_len;
        ensure!(name_end <= zip.len(), "corrupt entry name bounds");
        let name = String::from_utf8_lossy(&zip[name_start..name_end]).into_owned();
        entries.push(ZipEntry {
            name,
            method,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });
        pos = name_end + extra_len + comment_len;
    }
    Ok(entries)
}

fn read_zip_entry(zip: &[u8], entry: &ZipEntry) -> Result<Vec<u8>> {
    let lh = entry.local_header_offset;
    ensure!(
        lh + 30 <= zip.len() && &zip[lh..lh + 4] == b"PK\x03\x04",
        "invalid local header for {}",
        entry.name
    );
    let name_len = usize::from(le_u16(&zip[lh + 26..lh + 28]));
    let extra_len = usize::from(le_u16(&zip[lh + 28..lh + 30]));
    let data_start = lh + 30 + name_len + extra_len;
    let data_end = data_start + entry.compressed_size;
    ensure!(data_end <= zip.len(), "truncated entry {}", entry.name);
    let payload = &zip[data_start..data_end];
    match entry.method {
        0 => Ok(payload.to_vec()),
        8 => {
            let mut dec = DeflateDecoder::new(payload);
            let mut out = Vec::with_capacity(entry.uncompressed_size);
            dec.read_to_end(&mut out)
                .with_context(|| format!("deflate {}", entry.name))?;
            Ok(out)
        }
        m => bail!("unsupported ZIP method {m} for {}", entry.name),
    }
}

fn sha1_hex(bytes: &[u8]) -> String {
    Sha1::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn install_from_jar(jar_path: &Path, server_dir: &Path) -> Result<usize> {
    let bundler_bytes =
        fs::read(jar_path).with_context(|| format!("read {}", jar_path.display()))?;
    let got = sha1_hex(&bundler_bytes);
    ensure!(
        got == version::SERVER_JAR_SHA1,
        "SHA-1 mismatch for {}: got {got}, expected {}",
        jar_path.display(),
        version::SERVER_JAR_SHA1
    );

    let outer_entries = parse_central_directory(&bundler_bytes)?;
    let inner_name = format!(
        "META-INF/versions/{}/server-{}.jar",
        version::ID,
        version::ID
    );
    let inner_entry = outer_entries
        .iter()
        .find(|e| e.name == inner_name)
        .with_context(|| format!("inner jar {inner_name} missing in bundler"))?;
    let inner_bytes = read_zip_entry(&bundler_bytes, inner_entry)?;

    let inner_entries = parse_central_directory(&inner_bytes)?;
    let target_root = server_dir.join("vanilla").join(version::ID);
    let mut extracted = 0usize;

    for entry in &inner_entries {
        if !entry.name.starts_with("data/minecraft/") || entry.name.ends_with('/') {
            continue;
        }
        // Reject path traversal cleanly
        ensure!(
            !entry
                .name
                .split('/')
                .any(|seg| seg == ".." || seg.is_empty()),
            "unsafe zip entry path {}",
            entry.name
        );
        let dest = target_root.join(&entry.name);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = read_zip_entry(&inner_bytes, entry)?;
        fs::write(&dest, data)?;
        extracted += 1;
    }

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    fs::write(
        target_root.join(".lux-installed"),
        format!(
            "sha1={got}\nversion={}\ntimestamp={ts}\nfiles={extracted}\n",
            version::ID
        ),
    )?;
    Ok(extracted)
}
