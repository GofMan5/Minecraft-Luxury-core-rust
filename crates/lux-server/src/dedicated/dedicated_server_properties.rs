//! port: net.minecraft.server.dedicated.DedicatedServerProperties @26.3

use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use anyhow::{Context, Result};
use base64::Engine;
use indexmap::IndexMap;
use lux_core::GameType;
use lux_game::runtime::region::{RegionConfig, ThreadingMode};
use lux_game::server::minecraft_server::ServerConfig;
use lux_game::server::network::server_configuration_packet_listener_impl::ResourcePackConfig;
use lux_game::world::level::chunk::storage::region_file::CompressionMode;
use lux_protocol::packets::play::Difficulty;
use uuid::Uuid;

use crate::authlib::yggdrasil::DEFAULT_HAS_JOINED_URL;

#[derive(Debug, Clone)]
pub struct DedicatedServerProperties {
    pub server_ip: String,
    pub server_port: u16,
    pub motd: String,
    pub max_players: i32,
    pub online_mode: bool,
    pub prevent_proxy_connections: bool,
    pub network_compression_threshold: i32,
    pub enable_status: bool,
    pub hide_online_players: bool,
    pub accepts_transfers: bool,
    pub rate_limit: i32,
    pub gamemode: GameType,
    pub difficulty: Difficulty,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub entity_broadcast_range_percentage: i32,
    pub level_name: String,
    pub level_seed: i64,
    pub level_type: String,
    pub region_file_compression: CompressionMode,
    pub threading_mode: ThreadingMode,
    pub tick_threads: usize,
    pub compute_threads: usize,
    pub io_threads: usize,
    pub region_shift: u8,
    pub yggdrasil_url: String,
    pub operators: Vec<Uuid>,
    pub status_favicon: Option<String>,
    pub status_favicon_bytes: Option<bytes::Bytes>,
    pub white_list: bool,
    pub enforce_whitelist: bool,
    pub enforce_secure_profile: bool,
    pub max_tick_time: i64,
    pub enable_rcon: bool,
    pub rcon_port: u16,
    pub rcon_password: String,
    pub enable_query: bool,
    pub query_port: u16,
    pub resource_pack: String,
    pub resource_pack_sha1: String,
    pub require_resource_pack: bool,
    pub resource_pack_prompt: String,
    pub management_server_enabled: bool,
    pub management_server_port: u16,
    pub management_server_secret: String,
    pub log_ips: bool,
    pub pvp: bool,
    pub allow_nether: bool,
    pub enable_command_block: bool,
    pub spawn_protection: i32,
    pub op_permission_level: u8,
    pub function_permission_level: u8,
}

impl Default for DedicatedServerProperties {
    fn default() -> Self {
        let def_rc = RegionConfig::default();
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Self {
            server_ip: "0.0.0.0".into(),
            server_port: 25565,
            motd: "A Minecraft Server".into(),
            max_players: 20,
            online_mode: true,
            prevent_proxy_connections: false,
            network_compression_threshold: 256,
            enable_status: true,
            hide_online_players: false,
            accepts_transfers: false,
            rate_limit: 0,
            gamemode: GameType::Survival,
            difficulty: Difficulty::Easy,
            view_distance: 10,
            simulation_distance: 10,
            entity_broadcast_range_percentage: 100,
            level_name: "world".into(),
            level_seed: 0,
            level_type: "minecraft:normal".into(),
            region_file_compression: CompressionMode::Zlib,
            threading_mode: def_rc.mode,
            tick_threads: def_rc.tick_threads,
            compute_threads: def_rc.compute_threads,
            io_threads: (cpus / 4).clamp(2, 16),
            region_shift: def_rc.region_shift,
            yggdrasil_url: DEFAULT_HAS_JOINED_URL.into(),
            operators: Vec::new(),
            status_favicon: None,
            status_favicon_bytes: None,
            white_list: false,
            enforce_whitelist: false,
            enforce_secure_profile: true,
            max_tick_time: 60_000,
            enable_rcon: false,
            rcon_port: 25575,
            rcon_password: String::new(),
            enable_query: false,
            query_port: 25565,
            resource_pack: String::new(),
            resource_pack_sha1: String::new(),
            require_resource_pack: false,
            resource_pack_prompt: String::new(),
            management_server_enabled: false,
            management_server_port: 25585,
            management_server_secret: String::new(),
            log_ips: true,
            pvp: true,
            allow_nether: true,
            enable_command_block: false,
            spawn_protection: 16,
            op_permission_level: 4,
            function_permission_level: 2,
        }
    }
}

impl DedicatedServerProperties {
    pub fn bind_addr(&self) -> SocketAddr {
        let ip: IpAddr = if self.server_ip.trim().is_empty() {
            "0.0.0.0".parse().expect("valid ip")
        } else {
            self.server_ip
                .parse()
                .unwrap_or_else(|_| "0.0.0.0".parse().expect("valid ip"))
        };
        SocketAddr::new(ip, self.server_port)
    }

    pub fn load_or_create(server_dir: &Path) -> Result<Self> {
        let prop_path = server_dir.join("server.properties");
        let mut props = Self::default();

        if prop_path.is_file() {
            let text = fs::read_to_string(&prop_path)
                .with_context(|| format!("read {}", prop_path.display()))?;
            let mut map = IndexMap::new();
            for line in text.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = t.split_once('=') {
                    map.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
            props.apply_map(&map);
        } else {
            fs::create_dir_all(server_dir)?;
            fs::write(&prop_path, props.to_properties_string())?;
        }

        // Optional ops.json
        let ops_path = server_dir.join("ops.json");
        if ops_path.is_file()
            && let Ok(raw) = fs::read_to_string(&ops_path)
            && let Ok(serde_json::Value::Array(arr)) = serde_json::from_str(&raw)
        {
            for entry in arr {
                if let Some(u) = entry
                    .get("uuid")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok())
                {
                    props.operators.push(u);
                }
            }
        }

        // Optional server-icon.png
        let icon_path = server_dir.join("server-icon.png");
        if icon_path.is_file()
            && let Ok(bytes) = fs::read(&icon_path)
        {
            let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            props.status_favicon = Some(format!("data:image/png;base64,{encoded}"));
            props.status_favicon_bytes = Some(bytes::Bytes::from(bytes));
        }

        Ok(props)
    }

    fn apply_map(&mut self, map: &IndexMap<String, String>) {
        let get = |k: &str| map.get(k).map(String::as_str);
        if let Some(v) = get("server-ip") {
            self.server_ip = v.to_string();
        }
        if let Some(v) = get("server-port").and_then(|s| s.parse().ok()) {
            self.server_port = v;
        }
        if let Some(v) = get("motd") {
            self.motd = v.to_string();
        }
        if let Some(v) = get("max-players").and_then(|s| s.parse().ok()) {
            self.max_players = v;
        }
        if let Some(v) = get("online-mode").and_then(|s| s.parse().ok()) {
            self.online_mode = v;
        }
        if let Some(v) = get("prevent-proxy-connections").and_then(|s| s.parse().ok()) {
            self.prevent_proxy_connections = v;
        }
        if let Some(v) = get("network-compression-threshold").and_then(|s| s.parse().ok()) {
            self.network_compression_threshold = v;
        }
        if let Some(v) = get("enable-status").and_then(|s| s.parse().ok()) {
            self.enable_status = v;
        }
        if let Some(v) = get("hide-online-players").and_then(|s| s.parse().ok()) {
            self.hide_online_players = v;
        }
        if let Some(v) = get("accepts-transfers").and_then(|s| s.parse().ok()) {
            self.accepts_transfers = v;
        }
        if let Some(v) = get("rate-limit").and_then(|s| s.parse().ok()) {
            self.rate_limit = v;
        }
        if let Some(v) = get("gamemode").and_then(GameType::by_name) {
            self.gamemode = v;
        }
        if let Some(v) = get("difficulty") {
            self.difficulty = match v {
                "peaceful" | "0" => Difficulty::Peaceful,
                "easy" | "1" => Difficulty::Easy,
                "normal" | "2" => Difficulty::Normal,
                "hard" | "3" => Difficulty::Hard,
                _ => self.difficulty,
            };
        }
        if let Some(v) = get("view-distance").and_then(|s| s.parse::<i32>().ok()) {
            self.view_distance = v.clamp(2, 32);
        }
        if let Some(v) = get("simulation-distance").and_then(|s| s.parse::<i32>().ok()) {
            self.simulation_distance = v.clamp(2, 32);
        }
        if let Some(v) =
            get("entity-broadcast-range-percentage").and_then(|s| s.parse::<i32>().ok())
        {
            self.entity_broadcast_range_percentage = v.clamp(10, 1000);
        }
        if let Some(v) = get("level-name")
            && !v.trim().is_empty()
        {
            self.level_name = v.trim().to_string();
        }
        if let Some(v) = get("level-seed").and_then(|s| s.parse::<i64>().ok()) {
            self.level_seed = v;
        }
        if let Some(v) = get("region-file-compression")
            && let Some(mode) = CompressionMode::from_config_str(v)
        {
            self.region_file_compression = mode;
        }
        if let Some(v) = get("threading-mode") {
            self.threading_mode = match v.to_ascii_lowercase().as_str() {
                "sequential" => ThreadingMode::Sequential,
                _ => ThreadingMode::Regional,
            };
        }
        if let Some(v) = get("tick-threads").and_then(|s| s.parse::<usize>().ok())
            && v > 0
        {
            self.tick_threads = v;
        }
        if let Some(v) = get("compute-threads").and_then(|s| s.parse::<usize>().ok())
            && v > 0
        {
            self.compute_threads = v;
        }
        if let Some(v) = get("io-threads").and_then(|s| s.parse::<usize>().ok())
            && v > 0
        {
            self.io_threads = v;
        }
        if let Some(v) = get("region-shift").and_then(|s| s.parse::<u8>().ok()) {
            self.region_shift = v.clamp(2, 6);
        }
        if let Some(v) = get("white-list").and_then(|s| s.parse().ok()) {
            self.white_list = v;
        }
        if let Some(v) = get("enforce-whitelist").and_then(|s| s.parse().ok()) {
            self.enforce_whitelist = v;
        }
        if let Some(v) = get("enforce-secure-profile").and_then(|s| s.parse().ok()) {
            self.enforce_secure_profile = v;
        }
        if let Some(v) = get("max-tick-time").and_then(|s| s.parse().ok()) {
            self.max_tick_time = v;
        }
        if let Some(v) = get("enable-rcon").and_then(|s| s.parse().ok()) {
            self.enable_rcon = v;
        }
        if let Some(v) = get("rcon.port").and_then(|s| s.parse().ok()) {
            self.rcon_port = v;
        }
        if let Some(v) = get("rcon.password") {
            self.rcon_password = v.to_string();
        }
        if let Some(v) = get("enable-query").and_then(|s| s.parse().ok()) {
            self.enable_query = v;
        }
        if let Some(v) = get("query.port").and_then(|s| s.parse().ok()) {
            self.query_port = v;
        }
        if let Some(v) = get("resource-pack") {
            self.resource_pack = v.to_string();
        }
        if let Some(v) = get("resource-pack-sha1") {
            self.resource_pack_sha1 = v.to_string();
        }
        if let Some(v) = get("require-resource-pack").and_then(|s| s.parse().ok()) {
            self.require_resource_pack = v;
        }
        if let Some(v) = get("resource-pack-prompt") {
            self.resource_pack_prompt = v.to_string();
        }
        if let Some(v) = get("management-server-enabled").and_then(|s| s.parse().ok()) {
            self.management_server_enabled = v;
        }
        if let Some(v) = get("management-server-port").and_then(|s| s.parse().ok()) {
            self.management_server_port = v;
        }
        if let Some(v) = get("management-server-secret") {
            self.management_server_secret = v.to_string();
        }
        if let Some(v) = get("log-ips").and_then(|s| s.parse().ok()) {
            self.log_ips = v;
        }
        if let Some(v) = get("pvp").and_then(|s| s.parse().ok()) {
            self.pvp = v;
        }
        if let Some(v) = get("allow-nether").and_then(|s| s.parse().ok()) {
            self.allow_nether = v;
        }
        if let Some(v) = get("enable-command-block").and_then(|s| s.parse().ok()) {
            self.enable_command_block = v;
        }
        if let Some(v) = get("spawn-protection").and_then(|s| s.parse().ok()) {
            self.spawn_protection = v;
        }
        if let Some(v) = get("level-type") {
            self.level_type = v.replace("\\:", ":");
        }
        if let Some(v) = get("op-permission-level").and_then(|s| s.parse::<u8>().ok()) {
            self.op_permission_level = v.clamp(1, 4);
        }
        if let Some(v) = get("function-permission-level").and_then(|s| s.parse::<u8>().ok()) {
            self.function_permission_level = v.clamp(1, 4);
        }
    }

    pub fn to_properties_string(&self) -> String {
        format!(
            "# Luxury Core Multi-Core Minecraft 26.3 Server Properties\n\
             server-ip={}\n\
             server-port={}\n\
             motd={}\n\
             max-players={}\n\
             online-mode={}\n\
             prevent-proxy-connections={}\n\
             network-compression-threshold={}\n\
             enable-status={}\n\
             hide-online-players={}\n\
             accepts-transfers={}\n\
             rate-limit={}\n\
             gamemode={}\n\
             difficulty=easy\n\
             view-distance={}\n\
             simulation-distance={}\n\
             entity-broadcast-range-percentage={}\n\
             level-name={}\n\
             level-seed={}\n\
             region-file-compression={}\n\
             threading-mode={}\n\
             tick-threads={}\n\
             compute-threads={}\n\
             io-threads={}\n\
             region-shift={}\n\
             white-list={}\n\
             enforce-whitelist={}\n\
             enforce-secure-profile={}\n\
             max-tick-time={}\n\
             enable-rcon={}\n\
             rcon.port={}\n\
             rcon.password={}\n\
             enable-query={}\n\
             query.port={}\n\
             resource-pack={}\n\
             resource-pack-sha1={}\n\
             require-resource-pack={}\n\
             resource-pack-prompt={}\n\
             management-server-enabled={}\n\
             management-server-port={}\n\
             management-server-secret={}\n\
             log-ips={}\n\
             pvp={}\n\
             allow-nether={}\n\
             enable-command-block={}\n\
             spawn-protection={}\n\
             op-permission-level={}\n\
             function-permission-level={}\n\
             level-type={}\n",
            self.server_ip,
            self.server_port,
            self.motd,
            self.max_players,
            self.online_mode,
            self.prevent_proxy_connections,
            self.network_compression_threshold,
            self.enable_status,
            self.hide_online_players,
            self.accepts_transfers,
            self.rate_limit,
            self.gamemode.get_name(),
            self.view_distance,
            self.simulation_distance,
            self.entity_broadcast_range_percentage,
            self.level_name,
            self.level_seed,
            match self.region_file_compression {
                CompressionMode::Gzip => "gzip",
                CompressionMode::Zlib => "deflate",
                CompressionMode::None => "none",
                CompressionMode::Lz4 => "lz4",
            },
            match self.threading_mode {
                ThreadingMode::Regional => "regional",
                ThreadingMode::Sequential => "sequential",
            },
            self.tick_threads,
            self.compute_threads,
            self.io_threads,
            self.region_shift,
            self.white_list,
            self.enforce_whitelist,
            self.enforce_secure_profile,
            self.max_tick_time,
            self.enable_rcon,
            self.rcon_port,
            self.rcon_password,
            self.enable_query,
            self.query_port,
            self.resource_pack,
            self.resource_pack_sha1,
            self.require_resource_pack,
            self.resource_pack_prompt,
            self.management_server_enabled,
            self.management_server_port,
            self.management_server_secret,
            self.log_ips,
            self.pvp,
            self.allow_nether,
            self.enable_command_block,
            self.spawn_protection,
            self.op_permission_level,
            self.function_permission_level,
            self.level_type,
        )
    }

    pub fn to_server_config(&self) -> ServerConfig {
        ServerConfig {
            motd: self.motd.clone(),
            max_players: self.max_players,
            online_mode: self.online_mode,
            network_compression_threshold: self.network_compression_threshold,
            view_distance: self.view_distance,
            simulation_distance: self.simulation_distance,
            accepts_transfers: self.accepts_transfers,
            gamemode: self.gamemode,
            difficulty: self.difficulty,
            hide_online_players: self.hide_online_players,
            rate_limit: self.rate_limit,
            operators: self.operators.clone(),
            enable_status: self.enable_status,
            prevent_proxy_connections: self.prevent_proxy_connections,
            entity_broadcast_range_percentage: self.entity_broadcast_range_percentage,
            level_name: self.level_name.clone(),
            world_dir: None,
            region_compression: self.region_file_compression,
            autosave_interval_ticks: 6000,
            world_seed: self.level_seed,
            use_noise_worldgen: !self.level_type.eq_ignore_ascii_case("minecraft:flat"),
            status_favicon: self.status_favicon.clone(),
            status_favicon_bytes: self.status_favicon_bytes.clone(),
            white_list: self.white_list,
            enforce_whitelist: self.enforce_whitelist,
            enforce_secure_profile: self.enforce_secure_profile && self.online_mode,
            resource_pack: if self.resource_pack.is_empty() {
                None
            } else {
                Some(ResourcePackConfig {
                    id: lux_core::uuid_util::create_offline_player_uuid(&self.resource_pack),
                    url: self.resource_pack.clone(),
                    hash: self.resource_pack_sha1.clone(),
                    required: self.require_resource_pack,
                    prompt: if self.resource_pack_prompt.is_empty() {
                        None
                    } else {
                        Some(self.resource_pack_prompt.clone())
                    },
                })
            },
            code_of_conduct: None,
            custom_report_details: Vec::new(),
            max_tick_time_ms: self.max_tick_time,
            pvp: self.pvp,
            allow_nether: self.allow_nether,
            enable_command_block: self.enable_command_block,
            spawn_protection: self.spawn_protection,
            op_permission_level: self.op_permission_level,
            function_permission_level: self.function_permission_level,
            require_resource_pack: self.require_resource_pack,
            threading: RegionConfig {
                region_shift: self.region_shift,
                mode: self.threading_mode,
                tick_threads: self.tick_threads,
                compute_threads: self.compute_threads,
            },
        }
    }
}
