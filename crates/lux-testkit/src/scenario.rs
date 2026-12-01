//! In-process multi-core / sequential server + bot test harness.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::Result;
use lux_client::{Bot, BotConfig};
use lux_game::runtime::region::{RegionConfig, ServerMetrics, ThreadingMode};
use lux_game::server::minecraft_server::{MinecraftServer, ServerConfig};
use lux_game::server::network::connection::TaskQueue;
use lux_game::server::packs::vanilla_pack::VanillaPack;
use lux_server::main_loop::{RunningServer, start_server_on_port};

#[derive(Debug, Clone)]
pub struct ScenarioConfig {
    pub server: ServerConfig,
    pub io_threads: usize,
    pub yggdrasil_url: String,
    pub pack_dir: Option<std::path::PathBuf>,
}

impl ScenarioConfig {
    pub fn regional(tick_threads: usize, compute_threads: usize) -> Self {
        Self {
            server: ServerConfig {
                threading: RegionConfig {
                    region_shift: 4, // 16x16 chunks = 256x256 blocks per spatial region
                    mode: ThreadingMode::Regional,
                    tick_threads,
                    compute_threads,
                },
                ..ServerConfig::default()
            },
            io_threads: 2,
            yggdrasil_url: "http://127.0.0.1:0/invalid".into(),
            pack_dir: None,
        }
    }

    pub fn sequential() -> Self {
        Self {
            server: ServerConfig {
                threading: RegionConfig {
                    region_shift: 4,
                    mode: ThreadingMode::Sequential,
                    tick_threads: 1,
                    compute_threads: 0,
                },
                ..ServerConfig::default()
            },
            io_threads: 2,
            yggdrasil_url: "http://127.0.0.1:0/invalid".into(),
            pack_dir: None,
        }
    }
}

pub struct Scenario {
    running: Option<RunningServer>,
    pub addr: SocketAddr,
    pub tasks: TaskQueue,
    pub stop_flag: Arc<AtomicBool>,
    pub metrics: Arc<ServerMetrics>,
}

impl Scenario {
    pub fn start(cfg: ScenarioConfig) -> Result<Self> {
        let pack = match &cfg.pack_dir {
            Some(dir) => VanillaPack::load_or_builtin(dir)?,
            None => VanillaPack::builtin_minimal(),
        };
        let srv = MinecraftServer::new(cfg.server, pack);
        let running = start_server_on_port(
            srv,
            "127.0.0.1:0".parse().expect("loopback"),
            cfg.io_threads,
            &cfg.yggdrasil_url,
        )?;
        let addr = running.local_addr;
        let tasks = running.tasks.clone();
        let stop_flag = Arc::clone(&running.stop_flag);
        let metrics = Arc::clone(&running.metrics);
        Ok(Self {
            running: Some(running),
            addr,
            tasks,
            stop_flag,
            metrics,
        })
    }

    pub async fn join_bot(&self, name: &str) -> Result<Bot> {
        let mut cfg = BotConfig::offline(name);
        cfg.port = self.addr.port();
        Bot::join(self.addr, cfg).await
    }

    pub async fn join_ready_bot(&self, name: &str) -> Result<Bot> {
        let mut bot = self.join_bot(name).await?;
        bot.pump_until(Duration::from_secs(10), |w| {
            w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
        })
        .await?;
        Ok(bot)
    }

    pub async fn join_bot_with(&self, mut cfg: BotConfig) -> Result<Bot> {
        cfg.port = self.addr.port();
        Bot::join(self.addr, cfg).await
    }

    pub fn stop(mut self) {
        if let Some(mut r) = self.running.take() {
            r.stop();
        }
    }
}

impl Drop for Scenario {
    fn drop(&mut self) {
        if let Some(mut r) = self.running.take() {
            r.stop();
        }
    }
}
