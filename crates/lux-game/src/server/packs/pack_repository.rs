//! port: net.minecraft.server.packs.repository.PackRepository @26.3

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::DeflateDecoder;
use indexmap::IndexMap;
use lux_codec::lenient_json;
use lux_data::version;
use lux_protocol::packets::configuration::KnownPack;
use serde_json::Value;

use crate::server::packs::vanilla_pack::PackError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackSourceKind {
    BuiltIn,
    World,
}

#[derive(Debug, Clone, Default)]
pub struct PackFilterRule {
    pub namespace: Option<String>,
    pub path: Option<String>,
}

impl PackFilterRule {
    pub fn matches(&self, ns: &str, path: &str) -> bool {
        let ns_ok = self.namespace.as_deref().is_none_or(|pat| pat == ns);
        let path_ok = self
            .path
            .as_deref()
            .is_none_or(|pat| path.starts_with(pat) || path.contains(pat));
        ns_ok && path_ok
    }
}

#[derive(Debug, Clone)]
pub enum PackBacking {
    /// Directory pointing to a pack root (`<root>/data/<ns>/...`), or a direct `data/minecraft`
    /// fallback directory for M1 compatibility.
    Directory {
        data_root: PathBuf,
        single_namespace: Option<String>,
    },
    /// In-memory indexed ZIP datapack (`data/<ns>/...` normalized forward-slash paths -> raw bytes).
    Zip { files: BTreeMap<String, Vec<u8>> },
}

#[derive(Debug, Clone)]
pub struct LoadedPack {
    pub id: String,
    pub source: PackSourceKind,
    pub known_pack: Option<KnownPack>,
    pub description: Option<String>,
    pub filter_blocks: Vec<PackFilterRule>,
    pub backing: PackBacking,
}

impl LoadedPack {
    /// Wraps a legacy `data/minecraft` directory (or `<pack>/data/minecraft`) as the built-in
    /// `vanilla` known pack.
    pub fn from_minecraft_dir(minecraft_data_dir: &Path) -> Self {
        let is_minecraft_dir = minecraft_data_dir
            .file_name()
            .is_some_and(|n| n == "minecraft");
        let (data_root, single_namespace) = if is_minecraft_dir {
            if let Some(parent) = minecraft_data_dir.parent()
                && parent.file_name().is_some_and(|n| n == "data")
            {
                (parent.to_path_buf(), None)
            } else {
                (
                    minecraft_data_dir.to_path_buf(),
                    Some("minecraft".to_string()),
                )
            }
        } else {
            (minecraft_data_dir.to_path_buf(), None)
        };

        Self {
            id: "vanilla".to_string(),
            source: PackSourceKind::BuiltIn,
            known_pack: Some(KnownPack {
                namespace: "minecraft".to_string(),
                id: "core".to_string(),
                version: version::ID.to_string(),
            }),
            description: Some("Vanilla datapack".to_string()),
            filter_blocks: Vec::new(),
            backing: PackBacking::Directory {
                data_root,
                single_namespace,
            },
        }
    }

    pub fn from_directory_pack(
        id: String,
        root: &Path,
        source: PackSourceKind,
        known_pack: Option<KnownPack>,
    ) -> Result<Option<Self>, PackError> {
        let mcmeta_path = root.join("pack.mcmeta");
        if !mcmeta_path.is_file() {
            return Ok(None);
        }
        let mcmeta_text = fs::read_to_string(&mcmeta_path).map_err(|e| PackError::Invalid {
            path: mcmeta_path.display().to_string(),
            msg: e.to_string(),
        })?;
        let (description, filter_blocks) = parse_pack_mcmeta(&mcmeta_text, &mcmeta_path)?;
        Ok(Some(Self {
            id,
            source,
            known_pack,
            description,
            filter_blocks,
            backing: PackBacking::Directory {
                data_root: root.join("data"),
                single_namespace: None,
            },
        }))
    }

    pub fn from_zip_pack(
        id: String,
        zip_path: &Path,
        source: PackSourceKind,
    ) -> Result<Option<Self>, PackError> {
        let raw = fs::read(zip_path).map_err(|e| PackError::Invalid {
            path: zip_path.display().to_string(),
            msg: e.to_string(),
        })?;
        let files = read_zip_to_map(&raw).map_err(|msg| PackError::Invalid {
            path: zip_path.display().to_string(),
            msg,
        })?;
        let Some(mcmeta_bytes) = files.get("pack.mcmeta") else {
            return Ok(None);
        };
        let mcmeta_text = std::str::from_utf8(mcmeta_bytes).map_err(|e| PackError::Invalid {
            path: zip_path.display().to_string(),
            msg: format!("pack.mcmeta UTF-8 error: {e}"),
        })?;
        let (description, filter_blocks) = parse_pack_mcmeta(mcmeta_text, zip_path)?;
        Ok(Some(Self {
            id,
            source,
            known_pack: None,
            description,
            filter_blocks,
            backing: PackBacking::Zip { files },
        }))
    }

    pub fn is_filtered(&self, namespace: &str, category_rel_path: &str) -> bool {
        self.filter_blocks
            .iter()
            .any(|rule| rule.matches(namespace, category_rel_path))
    }

    /// Lists all `(namespace, rel_path_from_category, raw_bytes)` entries for JSON files under
    /// `data/<namespace>/<category>/**/*.json`, sorted deterministically by `(namespace, rel_path)`.
    pub fn list_json_resources(
        &self,
        category: &str,
    ) -> Result<Vec<(String, String, Vec<u8>)>, PackError> {
        self.list_resources_with_ext(category, "json")
    }

    pub fn list_resources_with_ext(
        &self,
        category: &str,
        ext: &str,
    ) -> Result<Vec<(String, String, Vec<u8>)>, PackError> {
        let mut out = Vec::new();
        let dot_ext = format!(".{ext}");
        match &self.backing {
            PackBacking::Directory {
                data_root,
                single_namespace,
            } => {
                if let Some(ns) = single_namespace {
                    let cat_dir = data_root.join(category);
                    collect_dir_ext(ns, &cat_dir, &cat_dir, ext, &mut out)?;
                } else if data_root.is_dir() {
                    let entries = fs::read_dir(data_root).map_err(|e| PackError::Invalid {
                        path: data_root.display().to_string(),
                        msg: e.to_string(),
                    })?;
                    let mut namespaces = Vec::new();
                    for entry in entries {
                        let entry = entry.map_err(|e| PackError::Invalid {
                            path: data_root.display().to_string(),
                            msg: e.to_string(),
                        })?;
                        if entry.file_type().is_ok_and(|t| t.is_dir()) {
                            let ns = entry.file_name().to_string_lossy().into_owned();
                            namespaces.push((ns, entry.path()));
                        }
                    }
                    namespaces.sort_by(|(a, _), (b, _)| a.cmp(b));
                    for (ns, ns_dir) in namespaces {
                        let cat_dir = ns_dir.join(category);
                        collect_dir_ext(&ns, &cat_dir, &cat_dir, ext, &mut out)?;
                    }
                }
            }
            PackBacking::Zip { files } => {
                let cat_norm = category.trim_matches('/');
                for (path, bytes) in files {
                    let Some(rest) = path.strip_prefix("data/") else {
                        continue;
                    };
                    let Some((ns, after_ns)) = rest.split_once('/') else {
                        continue;
                    };
                    let prefix = format!("{cat_norm}/");
                    let Some(rel) = after_ns.strip_prefix(&prefix) else {
                        continue;
                    };
                    if rel.ends_with(&dot_ext) {
                        out.push((ns.to_string(), rel.to_string(), bytes.clone()));
                    }
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        Ok(out)
    }
}

fn collect_dir_ext(
    namespace: &str,
    cat_root: &Path,
    dir: &Path,
    ext: &str,
    out: &mut Vec<(String, String, Vec<u8>)>,
) -> Result<(), PackError> {
    if !dir.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|e| PackError::Invalid {
        path: dir.display().to_string(),
        msg: e.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| PackError::Invalid {
            path: dir.display().to_string(),
            msg: e.to_string(),
        })?;
        let p = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            collect_dir_ext(namespace, cat_root, &p, ext, out)?;
        } else if p.extension().is_some_and(|x| x == ext) {
            let rel = p
                .strip_prefix(cat_root)
                .map_err(|e| PackError::Invalid {
                    path: p.display().to_string(),
                    msg: e.to_string(),
                })?
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = fs::read(&p).map_err(|e| PackError::Invalid {
                path: p.display().to_string(),
                msg: e.to_string(),
            })?;
            out.push((namespace.to_string(), rel, bytes));
        }
    }
    Ok(())
}

/// Discovers and orders data packs (`vanilla` + `world/datapacks/*` dirs and zips).
#[derive(Debug, Clone)]
pub struct PackRepository {
    pub base_dir: PathBuf,
    pub datapacks_dir: Option<PathBuf>,
    pub disabled: Vec<String>,
    pub available: IndexMap<String, LoadedPack>,
    pub selected: Vec<String>,
}

impl PackRepository {
    pub fn discover(
        base_dir: &Path,
        datapacks_dir: Option<&Path>,
        disabled: &[String],
    ) -> Result<Option<Self>, PackError> {
        let Some(mc_dir) = resolve_minecraft_data_dir(base_dir) else {
            return Ok(None);
        };
        let vanilla = LoadedPack::from_minecraft_dir(&mc_dir);
        let dp_dir = datapacks_dir
            .map(Path::to_path_buf)
            .or_else(|| resolve_world_datapacks_dir(base_dir));

        let mut available = IndexMap::new();
        available.insert(vanilla.id.clone(), vanilla);

        let mut world_ids = Vec::new();
        if let Some(dp_dir) = &dp_dir
            && dp_dir.is_dir()
        {
            discover_world_packs(dp_dir, &mut available, &mut world_ids)?;
        }
        world_ids.sort();

        let mut selected = vec!["vanilla".to_string()];
        for id in world_ids {
            if !disabled.contains(&id) {
                selected.push(id);
            }
        }

        Ok(Some(Self {
            base_dir: base_dir.to_path_buf(),
            datapacks_dir: dp_dir,
            disabled: disabled.to_vec(),
            available,
            selected,
        }))
    }

    /// Scans `datapacks_dir` alone (used when vanilla is built-in fallback plus world datapacks).
    pub fn discover_world_only(
        datapacks_dir: &Path,
        disabled: &[String],
    ) -> Result<Vec<LoadedPack>, PackError> {
        if !datapacks_dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut available = IndexMap::new();
        let mut world_ids = Vec::new();
        discover_world_packs(datapacks_dir, &mut available, &mut world_ids)?;
        world_ids.sort();
        Ok(world_ids
            .into_iter()
            .filter(|id| !disabled.contains(id))
            .filter_map(|id| available.shift_remove(&id))
            .collect())
    }

    pub fn reload(&mut self) -> Result<(), PackError> {
        if let Some(fresh) = Self::discover(
            &self.base_dir,
            self.datapacks_dir.as_deref(),
            &self.disabled,
        )? {
            self.available = fresh.available;
            self.selected = fresh.selected;
        }
        Ok(())
    }

    pub fn selected_packs(&self) -> Vec<&LoadedPack> {
        self.selected
            .iter()
            .filter_map(|id| self.available.get(id))
            .collect()
    }

    pub fn offered_known_packs(&self) -> Vec<KnownPack> {
        self.selected_packs()
            .into_iter()
            .filter_map(|p| p.known_pack.clone())
            .collect()
    }
}

fn discover_world_packs(
    dp_dir: &Path,
    available: &mut IndexMap<String, LoadedPack>,
    world_ids: &mut Vec<String>,
) -> Result<(), PackError> {
    let entries = fs::read_dir(dp_dir).map_err(|e| PackError::Invalid {
        path: dp_dir.display().to_string(),
        msg: e.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| PackError::Invalid {
            path: dp_dir.display().to_string(),
            msg: e.to_string(),
        })?;
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let id = format!("file/{name}");
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if let Some(pack) =
                LoadedPack::from_directory_pack(id.clone(), &p, PackSourceKind::World, None)?
            {
                available.insert(id.clone(), pack);
                world_ids.push(id);
            }
        } else if p
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            && let Some(pack) = LoadedPack::from_zip_pack(id.clone(), &p, PackSourceKind::World)?
        {
            available.insert(id.clone(), pack);
            world_ids.push(id);
        }
    }
    Ok(())
}

pub fn resolve_minecraft_data_dir(dir: &Path) -> Option<PathBuf> {
    let candidates = [
        dir.join("vanilla")
            .join(version::ID)
            .join("data")
            .join("minecraft"),
        dir.join("data").join("minecraft"),
        dir.to_path_buf(),
    ];
    candidates
        .into_iter()
        .find(|p| p.join("worldgen").join("biome").is_dir())
}

pub fn resolve_world_datapacks_dir(base_dir: &Path) -> Option<PathBuf> {
    let world_dp = base_dir.join("world").join("datapacks");
    if world_dp.is_dir() {
        return Some(world_dp);
    }
    let direct_dp = base_dir.join("datapacks");
    if direct_dp.is_dir() {
        return Some(direct_dp);
    }
    None
}

fn parse_pack_mcmeta(
    text: &str,
    path: &Path,
) -> Result<(Option<String>, Vec<PackFilterRule>), PackError> {
    let v = lenient_json::parse_str(text).map_err(|e| PackError::Invalid {
        path: path.display().to_string(),
        msg: format!("pack.mcmeta parse error: {e}"),
    })?;
    let Some(obj) = v.as_object() else {
        return Err(PackError::Invalid {
            path: path.display().to_string(),
            msg: "pack.mcmeta root must be an object".into(),
        });
    };
    let pack_obj =
        obj.get("pack")
            .and_then(Value::as_object)
            .ok_or_else(|| PackError::Invalid {
                path: path.display().to_string(),
                msg: "pack.mcmeta missing `pack` section".into(),
            })?;
    let desc = pack_obj.get("description").map(|d| match d {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    });
    let mut filters = Vec::new();
    if let Some(arr) = obj
        .get("filter")
        .and_then(Value::as_object)
        .and_then(|f| f.get("block"))
        .and_then(Value::as_array)
    {
        for rule in arr {
            if let Some(rm) = rule.as_object() {
                filters.push(PackFilterRule {
                    namespace: rm
                        .get("namespace")
                        .and_then(Value::as_str)
                        .map(String::from),
                    path: rm.get("path").and_then(Value::as_str).map(String::from),
                });
            }
        }
    }
    Ok((desc, filters))
}

fn le_u16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn read_zip_to_map(zip: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let min_pos = zip.len().saturating_sub(65_557);
    let eocd_pos = (min_pos..=zip.len().saturating_sub(22))
        .rev()
        .find(|&i| &zip[i..i + 4] == b"PK\x05\x06")
        .ok_or_else(|| "ZIP EOCD signature not found".to_string())?;

    let entry_count = usize::from(le_u16(&zip[eocd_pos + 10..eocd_pos + 12]));
    let cd_offset = le_u32(&zip[eocd_pos + 16..eocd_pos + 20]) as usize;
    if cd_offset >= zip.len() {
        return Err("invalid central directory offset".to_string());
    }

    let mut pos = cd_offset;
    let mut out = BTreeMap::new();
    for _ in 0..entry_count {
        if pos + 46 > zip.len() || &zip[pos..pos + 4] != b"PK\x01\x02" {
            return Err("corrupt central directory header".to_string());
        }
        let method = le_u16(&zip[pos + 10..pos + 12]);
        let compressed_size = le_u32(&zip[pos + 20..pos + 24]) as usize;
        let uncompressed_size = le_u32(&zip[pos + 24..pos + 28]) as usize;
        let name_len = usize::from(le_u16(&zip[pos + 28..pos + 30]));
        let extra_len = usize::from(le_u16(&zip[pos + 30..pos + 32]));
        let comment_len = usize::from(le_u16(&zip[pos + 32..pos + 34]));
        let lh = le_u32(&zip[pos + 42..pos + 46]) as usize;
        let name_start = pos + 46;
        let name_end = name_start + name_len;
        if name_end > zip.len() {
            return Err("corrupt entry name bounds".to_string());
        }
        let name = String::from_utf8_lossy(&zip[name_start..name_end]).replace('\\', "/");
        pos = name_end + extra_len + comment_len;

        if name.ends_with('/') {
            continue;
        }
        if lh + 30 > zip.len() || &zip[lh..lh + 4] != b"PK\x03\x04" {
            return Err(format!("invalid local header for {name}"));
        }
        let lh_name_len = usize::from(le_u16(&zip[lh + 26..lh + 28]));
        let lh_extra_len = usize::from(le_u16(&zip[lh + 28..lh + 30]));
        let data_start = lh + 30 + lh_name_len + lh_extra_len;
        let data_end = data_start + compressed_size;
        if data_end > zip.len() {
            return Err(format!("truncated entry {name}"));
        }
        let payload = &zip[data_start..data_end];
        let bytes = match method {
            0 => payload.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(payload);
                let mut buf = Vec::with_capacity(uncompressed_size);
                dec.read_to_end(&mut buf)
                    .map_err(|e| format!("deflate {name}: {e}"))?;
                buf
            }
            m => return Err(format!("unsupported ZIP compression method {m} for {name}")),
        };
        out.insert(name, bytes);
    }
    Ok(out)
}
