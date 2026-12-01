//! port: net.minecraft.server.network.ServerConnectionListener @26.3

use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use lux_game::runtime::region::ThreadingMode;
use lux_game::runtime::scheduler::RegionScheduler;
use lux_game::server::minecraft_server::StatusSnapshot;
use lux_game::server::network::connection::TaskQueue;
use lux_protocol::crypto::ServerKeyPair;
use tokio::net::TcpListener;
use uuid::Uuid;

use crate::authlib::yggdrasil::Yggdrasil;
use crate::network::connection::{IoSpawnParams, spawn_io_tasks};
use crate::network::packet_processor::PacketProcessor;

/// Sliding-window per-IP login throttle (mitigates `rsa` 0.9 timing side channel).
pub struct LoginThrottle {
    entries: Mutex<IndexMap<IpAddr, (Instant, u32)>>,
}

impl Default for LoginThrottle {
    fn default() -> Self {
        Self::new()
    }
}

impl LoginThrottle {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(IndexMap::new()),
        }
    }

    pub fn allow(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut guard = self.entries.lock().expect("throttle poisoned");
        if guard.len() > 4096 {
            guard.retain(|_, (t, _)| now.duration_since(*t) < Duration::from_secs(60));
        }
        let slot = guard.entry(ip).or_insert((now, 0));
        if now.duration_since(slot.0) >= Duration::from_secs(10) {
            *slot = (now, 1);
            true
        } else {
            slot.1 += 1;
            slot.1 <= 20
        }
    }
}

pub struct AcceptConfig {
    pub scheduler: Arc<RegionScheduler>,
    pub region_shift: u8,
    pub threading_mode: ThreadingMode,
    pub status_cache: Arc<RwLock<StatusSnapshot>>,
    pub tasks: TaskQueue,
    pub processor: Arc<PacketProcessor>,
    pub yggdrasil: Yggdrasil,
    pub enable_status: bool,
    pub accepts_transfers: bool,
    pub online_mode: bool,
    pub prevent_proxy_connections: bool,
    pub compression_threshold: i32,
    pub motd: String,
    pub max_players: i32,
}

pub async fn accept_loop(listener: TcpListener, cfg: AcceptConfig) {
    let key_pair = Arc::new(ServerKeyPair::generate());
    let session_id = Uuid::new_v4();
    let throttle = Arc::new(LoginThrottle::new());
    let next_conn_id = AtomicU64::new(1);

    loop {
        let (stream, addr) = match listener.accept().await {
            Ok(pair) => pair,
            Err(e) => {
                tracing::warn!(error = %e, "TCP accept error");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };

        let conn_id = next_conn_id.fetch_add(1, Ordering::Relaxed);
        let conn = spawn_io_tasks(
            stream,
            IoSpawnParams {
                conn_id,
                addr,
                processor: Arc::clone(&cfg.processor),
                scheduler: Arc::clone(&cfg.scheduler),
                region_shift: cfg.region_shift,
                threading_mode: cfg.threading_mode,
                status_cache: Arc::clone(&cfg.status_cache),
                tasks: cfg.tasks.clone(),
                key_pair: Arc::clone(&key_pair),
                session_id,
                yggdrasil: cfg.yggdrasil.clone(),
                login_throttle: Arc::clone(&throttle),
                enable_status: cfg.enable_status,
                accepts_transfers: cfg.accepts_transfers,
                online_mode: cfg.online_mode,
                prevent_proxy_connections: cfg.prevent_proxy_connections,
                compression_threshold: cfg.compression_threshold,
                motd: cfg.motd.clone(),
                max_players: cfg.max_players,
            },
        );
        cfg.processor.register(conn);
    }
}
