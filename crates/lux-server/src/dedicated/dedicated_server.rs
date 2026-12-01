//! port: net.minecraft.server.dedicated.DedicatedServer @26.3

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use lux_game::server::minecraft_server::MinecraftServer;
use lux_game::server::packs::vanilla_pack::VanillaPack;

use crate::dedicated::dedicated_server_properties::DedicatedServerProperties;
use crate::main_loop::{ManagementConfig, RunningServer, start_server_with_management};

pub struct DedicatedServer;

impl DedicatedServer {
    pub fn boot(server_dir: &Path, props: DedicatedServerProperties) -> Result<RunningServer> {
        let pack = VanillaPack::load_or_builtin(server_dir)?;
        let mut config = props.to_server_config();
        config.world_dir = Some(server_dir.join(&props.level_name));
        let addr = props.bind_addr();
        let ip = addr.ip();
        let mgmt = ManagementConfig {
            server_dir: Some(server_dir.to_path_buf()),
            rcon_bind: props
                .enable_rcon
                .then(|| SocketAddr::new(ip, props.rcon_port)),
            rcon_password: props.rcon_password.clone(),
            query_bind: props
                .enable_query
                .then(|| SocketAddr::new(ip, props.query_port)),
            jsonrpc_bind: props
                .management_server_enabled
                .then(|| SocketAddr::new(ip, props.management_server_port)),
            jsonrpc_secret: props.management_server_secret.clone(),
            max_tick_time_ms: props.max_tick_time,
        };
        let server = MinecraftServer::new(config, pack);
        start_server_with_management(server, addr, props.io_threads, &props.yggdrasil_url, mgmt)
    }
}

// Keep unused Arc/AtomicBool imports clean if needed
#[allow(dead_code)]
fn _keep_types(_: Arc<AtomicBool>) {}
