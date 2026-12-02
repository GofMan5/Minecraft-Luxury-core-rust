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

use std::path::PathBuf;

use lux_game::server::packs::vanilla_pack::VanillaPack;

fn extract_minecraft_data_entries(
    jar_bytes: &[u8],
    server_dir: &Path,
    marker_extra: &str,
) -> Result<usize> {
    let entries = parse_central_directory(jar_bytes)?;
    let vanilla_dir = server_dir.join("vanilla");
    let target_root = vanilla_dir.join(version::ID);
    let tmp_root = vanilla_dir.join(format!(".tmp-{}", version::ID));
    if tmp_root.exists() {
        let _ = fs::remove_dir_all(&tmp_root);
    }
    fs::create_dir_all(&tmp_root)?;
    let mut extracted = 0usize;

    for entry in &entries {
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
        let dest = tmp_root.join(&entry.name);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = read_zip_entry(jar_bytes, entry)?;
        fs::write(&dest, data)?;
        extracted += 1;
    }
    if extracted == 0 {
        let _ = fs::remove_dir_all(&tmp_root);
        bail!("no data/minecraft/** assets found in jar archive");
    }

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    fs::write(
        tmp_root.join(".lux-installed"),
        format!(
            "{marker_extra}\nversion={}\ntimestamp={ts}\nfiles={extracted}\n",
            version::ID
        ),
    )?;
    if target_root.exists() {
        fs::remove_dir_all(&target_root)?;
    }
    fs::rename(&tmp_root, &target_root)?;
    Ok(extracted)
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
    extract_minecraft_data_entries(&inner_bytes, server_dir, &format!("sha1={got}"))
}

/// Extracts `data/minecraft/**` from a Mojang client jar (`26.3.jar`) after verifying its
/// `version.json` identity (`id`, `protocol_version`, `world_version`).
pub fn install_from_client_jar(jar_path: &Path, server_dir: &Path) -> Result<usize> {
    let jar_bytes = fs::read(jar_path).with_context(|| format!("read {}", jar_path.display()))?;
    let entries = parse_central_directory(&jar_bytes)?;
    let ver_entry = entries
        .iter()
        .find(|e| e.name == "version.json")
        .with_context(|| format!("version.json missing in {}", jar_path.display()))?;
    let ver_bytes = read_zip_entry(&jar_bytes, ver_entry)?;
    let v: serde_json::Value =
        serde_json::from_slice(&ver_bytes).context("parse version.json inside jar")?;
    ensure!(
        v.get("id").and_then(serde_json::Value::as_str) == Some(version::ID)
            && v.get("protocol_version")
                .and_then(serde_json::Value::as_i64)
                == Some(i64::from(version::PROTOCOL))
            && v.get("world_version").and_then(serde_json::Value::as_i64)
                == Some(i64::from(version::DATA_VERSION)),
        "jar {} does not match Minecraft {} (protocol={}, data_version={})",
        jar_path.display(),
        version::ID,
        version::PROTOCOL,
        version::DATA_VERSION
    );
    let got = sha1_hex(&jar_bytes);
    extract_minecraft_data_entries(&jar_bytes, server_dir, &format!("client_jar_sha1={got}"))
}

/// Automatically locates an authentic local 26.3 server or client jar and extracts vanilla data
/// packs into `<server_dir>/vanilla/26.3/` when no vanilla pack is already available.
pub fn ensure_vanilla_installed_for_server(server_dir: &Path) -> Result<Option<PathBuf>> {
    if VanillaPack::has_installed_vanilla(server_dir) {
        return Ok(None);
    }

    let server_jar_name = format!("server-{}.jar", version::ID);
    let mut server_jars = vec![server_dir.join(&server_jar_name)];
    if let Ok(cwd) = std::env::current_dir() {
        server_jars.push(cwd.join(&server_jar_name));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        server_jars.push(exe_dir.join(&server_jar_name));
    }
    if let Some(env_dir) = std::env::var_os("LUX_VANILLA_DIR") {
        server_jars.push(PathBuf::from(env_dir).join(&server_jar_name));
    }

    for jar in server_jars {
        if jar.is_file() && install_from_jar(&jar, server_dir).is_ok() {
            return Ok(Some(jar));
        }
    }

    let mut client_jars = Vec::new();
    let rel = Path::new(".minecraft")
        .join("versions")
        .join(version::ID)
        .join(format!("{}.jar", version::ID));
    if let Some(appdata) = std::env::var_os("APPDATA") {
        client_jars.push(PathBuf::from(appdata).join(&rel));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        client_jars.push(
            PathBuf::from(profile)
                .join("AppData")
                .join("Roaming")
                .join(&rel),
        );
    }
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        client_jars.push(h.join(&rel));
        client_jars.push(
            h.join("Library")
                .join("Application Support")
                .join("minecraft")
                .join("versions")
                .join(version::ID)
                .join(format!("{}.jar", version::ID)),
        );
    }

    for jar in client_jars {
        if jar.is_file() && install_from_client_jar(&jar, server_dir).is_ok() {
            return Ok(Some(jar));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let offset = out.len() as u32;
            let nb = name.as_bytes();
            let sz = data.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&sz.to_le_bytes());
            out.extend_from_slice(&sz.to_le_bytes());
            out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(nb);
            out.extend_from_slice(data);

            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&sz.to_le_bytes());
            central.extend_from_slice(&sz.to_le_bytes());
            central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(nb);
        }
        let cd_off = out.len() as u32;
        let cd_sz = central.len() as u32;
        let cnt = entries.len() as u16;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&cnt.to_le_bytes());
        out.extend_from_slice(&cnt.to_le_bytes());
        out.extend_from_slice(&cd_sz.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn install_from_client_jar_validates_version_json_and_extracts_data() {
        let dir = std::env::temp_dir().join(format!("lux_install_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let good_vj = format!(
            r#"{{"id":"{}","protocol_version":{},"world_version":{}}}"#,
            version::ID,
            version::PROTOCOL,
            version::DATA_VERSION
        );
        let good_jar = dir.join("client_good.jar");
        fs::write(
            &good_jar,
            stored_zip(&[
                ("version.json", good_vj.as_bytes()),
                ("data/minecraft/tags/item/test.json", b"{}"),
            ]),
        )
        .unwrap();
        let n = install_from_client_jar(&good_jar, &dir).unwrap();
        assert_eq!(n, 1);
        assert!(
            dir.join("vanilla")
                .join(version::ID)
                .join("data/minecraft/tags/item/test.json")
                .is_file()
        );

        let bad_jar = dir.join("client_bad.jar");
        fs::write(
            &bad_jar,
            stored_zip(&[
                (
                    "version.json",
                    br#"{"id":"1.0","protocol_version":1,"world_version":1}"#,
                ),
                ("data/minecraft/tags/item/test.json", b"{}"),
            ]),
        )
        .unwrap();
        assert!(install_from_client_jar(&bad_jar, &dir).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
