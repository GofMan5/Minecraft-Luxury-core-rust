//! port: net.minecraft.server.players.StoredUserList @26.3
//! Persistent JSON administration lists: `banned-players.json`, `banned-ips.json`,
//! `whitelist.json`, `ops.json`, and `usercache.json`.

use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn format_utc_mc_timestamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (y, m, d, hh, mm, ss) = civil_from_unix_secs(secs);
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02} +0000")
}

pub fn format_iso_filename_timestamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (y, m, d, hh, mm, ss) = civil_from_unix_secs(secs);
    format!("{y:04}-{m:02}-{d:02}_{hh:02}.{mm:02}.{ss:02}")
}

fn civil_from_unix_secs(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hh = (rem / 3600) as u32;
    let mm = ((rem % 3600) / 60) as u32;
    let ss = (rem % 60) as u32;
    // Howard Hinnant civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, hh, mm, ss)
}

// port: net.minecraft.server.players.UserBanListEntry @26.3
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserBanEntry {
    pub uuid: Uuid,
    pub name: String,
    pub created: String,
    pub source: String,
    pub expires: String,
    pub reason: String,
}

impl UserBanEntry {
    pub fn to_json(&self) -> Value {
        json!({
            "uuid": self.uuid.to_string(),
            "name": self.name,
            "created": self.created,
            "source": self.source,
            "expires": self.expires,
            "reason": self.reason,
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let uuid = Uuid::parse_str(v.get("uuid")?.as_str()?).ok()?;
        let name = v
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let created = v
            .get("created")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let source = v
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("(Unknown)")
            .to_string();
        let expires = v
            .get("expires")
            .and_then(Value::as_str)
            .unwrap_or("forever")
            .to_string();
        let reason = v
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("Banned by an operator.")
            .to_string();
        Some(Self {
            uuid,
            name,
            created,
            source,
            expires,
            reason,
        })
    }
}

// port: net.minecraft.server.players.IpBanListEntry @26.3
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpBanEntry {
    pub ip: String,
    pub created: String,
    pub source: String,
    pub expires: String,
    pub reason: String,
}

impl IpBanEntry {
    pub fn to_json(&self) -> Value {
        json!({
            "ip": self.ip,
            "created": self.created,
            "source": self.source,
            "expires": self.expires,
            "reason": self.reason,
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let ip = v.get("ip")?.as_str()?.to_string();
        Some(Self {
            ip,
            created: v
                .get("created")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            source: v
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("(Unknown)")
                .to_string(),
            expires: v
                .get("expires")
                .and_then(Value::as_str)
                .unwrap_or("forever")
                .to_string(),
            reason: v
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("Banned by an operator.")
                .to_string(),
        })
    }
}

// port: net.minecraft.server.players.UserWhiteListEntry @26.3
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhiteListEntry {
    pub uuid: Uuid,
    pub name: String,
}

impl WhiteListEntry {
    pub fn to_json(&self) -> Value {
        json!({
            "uuid": self.uuid.to_string(),
            "name": self.name,
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let uuid = Uuid::parse_str(v.get("uuid")?.as_str()?).ok()?;
        let name = v
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Some(Self { uuid, name })
    }
}

// port: net.minecraft.server.players.ServerOpListEntry @26.3
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpEntry {
    pub uuid: Uuid,
    pub name: String,
    pub level: u8,
    pub bypasses_player_limit: bool,
}

impl OpEntry {
    pub fn to_json(&self) -> Value {
        json!({
            "uuid": self.uuid.to_string(),
            "name": self.name,
            "level": self.level,
            "bypassesPlayerLimit": self.bypasses_player_limit,
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let uuid = Uuid::parse_str(v.get("uuid")?.as_str()?).ok()?;
        let name = v
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let level = v
            .get("level")
            .and_then(Value::as_u64)
            .unwrap_or(4)
            .clamp(1, 4) as u8;
        let bypasses_player_limit = v
            .get("bypassesPlayerLimit")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Some(Self {
            uuid,
            name,
            level,
            bypasses_player_limit,
        })
    }
}

// port: net.minecraft.server.players.GameProfileCache @26.3
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedProfileEntry {
    pub name: String,
    pub uuid: Uuid,
    pub expires_on: String,
}

impl CachedProfileEntry {
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "uuid": self.uuid.to_string(),
            "expiresOn": self.expires_on,
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let uuid = Uuid::parse_str(v.get("uuid")?.as_str()?).ok()?;
        let name = v.get("name")?.as_str()?.to_string();
        let expires_on = v
            .get("expiresOn")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Some(Self {
            name,
            uuid,
            expires_on,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct AdminListsState {
    pub base_dir: Option<PathBuf>,
    pub user_bans: IndexMap<Uuid, UserBanEntry>,
    pub ip_bans: IndexMap<String, IpBanEntry>,
    pub whitelist: IndexMap<Uuid, WhiteListEntry>,
    pub ops: IndexMap<Uuid, OpEntry>,
    pub usercache: IndexMap<Uuid, CachedProfileEntry>,
    pub usercache_dirty: bool,
    usercache_file_written: bool,
    pub whitelist_enabled: bool,
    pub enforce_whitelist: bool,
    pub default_op_level: u8,
}

impl AdminListsState {
    pub fn new(
        base_dir: Option<PathBuf>,
        initial_ops: &[Uuid],
        whitelist_enabled: bool,
        enforce_whitelist: bool,
    ) -> Self {
        let mut s = Self {
            base_dir,
            user_bans: IndexMap::new(),
            ip_bans: IndexMap::new(),
            whitelist: IndexMap::new(),
            ops: IndexMap::new(),
            usercache: IndexMap::new(),
            usercache_dirty: false,
            usercache_file_written: false,
            whitelist_enabled,
            enforce_whitelist,
            default_op_level: 4,
        };
        s.load_from_disk();
        for &u in initial_ops {
            s.ops.entry(u).or_insert_with(|| OpEntry {
                uuid: u,
                name: u.to_string(),
                level: 4,
                bypasses_player_limit: false,
            });
        }
        s
    }

    pub fn load_from_disk(&mut self) {
        let Some(dir) = self.base_dir.clone() else {
            return;
        };
        if let Some(arr) = read_json_array(&dir.join("banned-players.json")) {
            self.user_bans.clear();
            for item in arr {
                if let Some(e) = UserBanEntry::from_json(&item) {
                    self.user_bans.insert(e.uuid, e);
                }
            }
        }
        if let Some(arr) = read_json_array(&dir.join("banned-ips.json")) {
            self.ip_bans.clear();
            for item in arr {
                if let Some(e) = IpBanEntry::from_json(&item) {
                    self.ip_bans.insert(e.ip.clone(), e);
                }
            }
        }
        if let Some(arr) = read_json_array(&dir.join("whitelist.json")) {
            self.whitelist.clear();
            for item in arr {
                if let Some(e) = WhiteListEntry::from_json(&item) {
                    self.whitelist.insert(e.uuid, e);
                }
            }
        }
        if let Some(arr) = read_json_array(&dir.join("ops.json")) {
            self.ops.clear();
            for item in arr {
                if let Some(e) = OpEntry::from_json(&item) {
                    self.ops.insert(e.uuid, e);
                }
            }
        }
        if let Some(arr) = read_json_array(&dir.join("usercache.json")) {
            self.usercache.clear();
            for item in arr {
                if let Some(e) = CachedProfileEntry::from_json(&item) {
                    self.usercache.insert(e.uuid, e);
                }
            }
            self.usercache_file_written = true;
        } else {
            self.usercache_file_written = dir.join("usercache.json").is_file();
        }
    }

    pub fn save_banned_players(&self) {
        if let Some(dir) = &self.base_dir {
            let items: Vec<Value> = self.user_bans.values().map(UserBanEntry::to_json).collect();
            let _ = write_json_array(&dir.join("banned-players.json"), &items);
        }
    }

    pub fn save_banned_ips(&self) {
        if let Some(dir) = &self.base_dir {
            let items: Vec<Value> = self.ip_bans.values().map(IpBanEntry::to_json).collect();
            let _ = write_json_array(&dir.join("banned-ips.json"), &items);
        }
    }

    pub fn save_whitelist(&self) {
        if let Some(dir) = &self.base_dir {
            let items: Vec<Value> = self
                .whitelist
                .values()
                .map(WhiteListEntry::to_json)
                .collect();
            let _ = write_json_array(&dir.join("whitelist.json"), &items);
        }
    }

    pub fn save_ops(&self) {
        if let Some(dir) = &self.base_dir {
            let items: Vec<Value> = self.ops.values().map(OpEntry::to_json).collect();
            let _ = write_json_array(&dir.join("ops.json"), &items);
        }
    }

    pub fn save_usercache(&self) {
        if let Some(dir) = &self.base_dir {
            let items: Vec<Value> = self
                .usercache
                .values()
                .map(CachedProfileEntry::to_json)
                .collect();
            let _ = write_json_array(&dir.join("usercache.json"), &items);
        }
    }

    pub fn save_usercache_if_dirty(&mut self) {
        if self.usercache_dirty {
            self.save_usercache();
            self.usercache_dirty = false;
            self.usercache_file_written = self.base_dir.is_some();
        }
    }

    pub fn take_dirty_usercache_snapshot(&mut self) -> Option<(PathBuf, Vec<Value>)> {
        if !self.usercache_dirty {
            return None;
        }
        self.usercache_dirty = false;
        let dir = self.base_dir.as_ref()?;
        self.usercache_file_written = true;
        let items: Vec<Value> = self
            .usercache
            .values()
            .map(CachedProfileEntry::to_json)
            .collect();
        Some((dir.join("usercache.json"), items))
    }

    pub fn needs_usercache_update(&self, uuid: Uuid, name: &str) -> bool {
        !self.usercache_file_written || self.usercache.get(&uuid).is_none_or(|e| e.name != name)
    }

    pub fn record_user_cache(&mut self, uuid: Uuid, name: &str) {
        const MAX_USERCACHE_ENTRIES: usize = 4096;
        if self.usercache.len() >= MAX_USERCACHE_ENTRIES && !self.usercache.contains_key(&uuid) {
            self.usercache.swap_remove_index(0);
        }
        let expires = SystemTime::now() + std::time::Duration::from_secs(30 * 86_400);
        self.usercache.insert(
            uuid,
            CachedProfileEntry {
                name: name.to_string(),
                uuid,
                expires_on: format_utc_mc_timestamp(expires),
            },
        );
        if !self.usercache_file_written && self.base_dir.is_some() {
            self.usercache_file_written = true;
            self.usercache_dirty = false;
            self.save_usercache();
        } else if self.base_dir.is_some() {
            self.usercache_dirty = true;
        }
    }

    pub fn resolve_uuid_by_name(&self, name: &str) -> Option<Uuid> {
        self.usercache
            .values()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| e.uuid)
            .or_else(|| {
                self.ops
                    .values()
                    .find(|e| e.name.eq_ignore_ascii_case(name))
                    .map(|e| e.uuid)
            })
            .or_else(|| {
                self.whitelist
                    .values()
                    .find(|e| e.name.eq_ignore_ascii_case(name))
                    .map(|e| e.uuid)
            })
            .or_else(|| {
                self.user_bans
                    .values()
                    .find(|e| e.name.eq_ignore_ascii_case(name))
                    .map(|e| e.uuid)
            })
    }

    pub fn op_level(&self, uuid: &Uuid) -> u8 {
        self.ops.get(uuid).map_or(0, |e| e.level)
    }

    pub fn bypasses_player_limit(&self, uuid: &Uuid) -> bool {
        self.ops
            .get(uuid)
            .is_some_and(|e| e.bypasses_player_limit || e.level >= 4)
    }

    pub fn is_ip_banned(&self, ip: IpAddr) -> Option<&IpBanEntry> {
        self.ip_bans.get(&ip.to_string())
    }
}

#[derive(Clone, Default)]
pub struct SharedAdminState {
    inner: Arc<RwLock<AdminListsState>>,
}

impl SharedAdminState {
    pub fn new(
        base_dir: Option<PathBuf>,
        initial_ops: &[Uuid],
        whitelist_enabled: bool,
        enforce_whitelist: bool,
    ) -> Self {
        Self {
            inner: Arc::new(RwLock::new(AdminListsState::new(
                base_dir,
                initial_ops,
                whitelist_enabled,
                enforce_whitelist,
            ))),
        }
    }

    pub fn read(&self) -> std::sync::RwLockReadGuard<'_, AdminListsState> {
        self.inner.read().expect("admin state lock")
    }

    pub fn write(&self) -> std::sync::RwLockWriteGuard<'_, AdminListsState> {
        self.inner.write().expect("admin state lock")
    }
}

fn read_json_array(path: &Path) -> Option<Vec<Value>> {
    let raw = fs::read_to_string(path).ok()?;
    match serde_json::from_str(&raw).ok()? {
        Value::Array(arr) => Some(arr),
        _ => None,
    }
}

pub fn flush_json_array(path: &Path, items: &[Value]) -> std::io::Result<()> {
    write_json_array(path, items)
}

fn write_json_array(path: &Path, items: &[Value]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(items).unwrap_or_else(|_| "[]".to_string());
    fs::write(path, body)
}
