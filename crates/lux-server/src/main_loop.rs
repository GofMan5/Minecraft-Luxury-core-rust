//! Server bootstrap, multi-threaded Tokio IO runtime, and coordinator thread (`>= 8 MiB` stack).

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use anyhow::Result;
use lux_game::server::minecraft_server::MinecraftServer;
use lux_game::server::network::connection::TaskQueue;
use tokio::net::TcpListener;

use crate::authlib::yggdrasil::Yggdrasil;
use crate::dedicated::dedicated_server_properties::DedicatedServerProperties;
use crate::network::packet_processor::PacketProcessor;
use crate::network::server_connection_listener::{AcceptConfig, accept_loop};

/// Optional administrative & management listeners (RCON, UDP Query, JSON-RPC, Watchdog).
#[derive(Debug, Clone, Default)]
pub struct ManagementConfig {
    pub server_dir: Option<std::path::PathBuf>,
    pub rcon_bind: Option<SocketAddr>,
    pub rcon_password: String,
    pub query_bind: Option<SocketAddr>,
    pub jsonrpc_bind: Option<SocketAddr>,
    pub jsonrpc_secret: String,
    pub max_tick_time_ms: i64,
}

/// Live running server handle (used both by `luxd` and in-process `lux-testkit` scenarios).
pub struct RunningServer {
    pub local_addr: SocketAddr,
    pub rcon_addr: Option<SocketAddr>,
    pub query_addr: Option<SocketAddr>,
    pub jsonrpc_addr: Option<SocketAddr>,
    pub tasks: TaskQueue,
    pub stop_flag: Arc<AtomicBool>,
    pub metrics: Arc<lux_game::runtime::region::ServerMetrics>,
    pub tick_workers: usize,
    pub compute_workers: usize,
    coord_handle: Option<JoinHandle<()>>,
    watchdog_handle: Option<JoinHandle<()>>,
    rt_shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    rt_handle: Option<JoinHandle<()>>,
}

impl RunningServer {
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        self.tasks.execute(|srv| srv.halt());
        if let Some(tx) = self.rt_shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.coord_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.watchdog_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.rt_handle.take() {
            let _ = h.join();
        }
    }

    pub fn wait(mut self) {
        if let Some(h) = self.coord_handle.take() {
            let _ = h.join();
        }
        self.stop_flag.store(true, Ordering::Release);
        if let Some(tx) = self.rt_shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.watchdog_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.rt_handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_server_on_port(
    server: MinecraftServer,
    bind_addr: SocketAddr,
    io_threads: usize,
    yggdrasil_url: &str,
) -> Result<RunningServer> {
    start_server_with_management(
        server,
        bind_addr,
        io_threads,
        yggdrasil_url,
        ManagementConfig::default(),
    )
}

pub fn start_server_with_management(
    server: MinecraftServer,
    bind_addr: SocketAddr,
    io_threads: usize,
    yggdrasil_url: &str,
    mgmt: ManagementConfig,
) -> Result<RunningServer> {
    let tasks = server.task_queue();
    let stop_flag = Arc::clone(&server.stop_flag);
    let metrics = Arc::clone(&server.metrics);
    let tick_workers = server.scheduler.worker_count();
    let compute_workers = server.compute_pool.worker_count();
    let last_tick_epoch_ms = Arc::clone(&server.last_tick_epoch_ms);
    let status_cache = server.status_handle();
    let level_name = server.config.level_name.clone();

    #[derive(Debug)]
    struct BoundAddrs {
        main: SocketAddr,
        rcon: Option<SocketAddr>,
        query: Option<SocketAddr>,
        jsonrpc: Option<SocketAddr>,
    }

    let (addr_tx, addr_rx) = std::sync::mpsc::channel::<Result<BoundAddrs>>();
    let (shut_tx, shut_rx) = tokio::sync::oneshot::channel::<()>();

    let processor = Arc::new(PacketProcessor::new(server.config.rate_limit));
    let accept_cfg = AcceptConfig {
        scheduler: Arc::clone(&server.scheduler),
        region_shift: server.config.threading.region_shift,
        threading_mode: server.config.threading.mode,
        status_cache: Arc::clone(&status_cache),
        tasks: tasks.clone(),
        processor: Arc::clone(&processor),
        yggdrasil: Yggdrasil::new(yggdrasil_url),
        enable_status: server.config.enable_status,
        accepts_transfers: server.config.accepts_transfers,
        online_mode: server.config.online_mode,
        prevent_proxy_connections: server.config.prevent_proxy_connections,
        compression_threshold: server.config.network_compression_threshold,
        motd: server.config.motd.clone(),
        max_players: server.config.max_players,
    };

    let io_workers = io_threads.max(2);
    let mgmt_tasks = tasks.clone();
    let mgmt_stop = Arc::clone(&stop_flag);
    let mgmt_cfg = mgmt.clone();
    let rt_handle = thread::Builder::new()
        .name("lux-io-driver".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(io_workers)
                .thread_name("lux-io")
                .enable_all()
                .build()
                .expect("tokio multi-thread runtime");

            rt.block_on(async move {
                match TcpListener::bind(bind_addr).await {
                    Ok(listener) => match listener.local_addr() {
                        Ok(main) => {
                            let mut rcon_addr = None;
                            if let Some(ra) = mgmt_cfg.rcon_bind
                                && let Ok(rl) = crate::rcon::bind_rcon(ra).await
                            {
                                rcon_addr = rl.local_addr().ok();
                                let pw = mgmt_cfg.rcon_password.clone();
                                let tq = mgmt_tasks.clone();
                                let st = Arc::clone(&mgmt_stop);
                                tokio::spawn(crate::rcon::run_rcon_listener(rl, pw, tq, st));
                            }
                            let mut query_addr = None;
                            if let Some(qa) = mgmt_cfg.query_bind
                                && let Ok(qs) = tokio::net::UdpSocket::bind(qa).await
                            {
                                query_addr = qs.local_addr().ok();
                                let sc = Arc::clone(&status_cache);
                                let ln = level_name.clone();
                                let st = Arc::clone(&mgmt_stop);
                                tokio::spawn(crate::query::run_query_listener(
                                    qs,
                                    main.port(),
                                    ln,
                                    sc,
                                    st,
                                ));
                            }
                            let mut jsonrpc_addr = None;
                            if let Some(ja) = mgmt_cfg.jsonrpc_bind
                                && let Ok(jl) = TcpListener::bind(ja).await
                            {
                                jsonrpc_addr = jl.local_addr().ok();
                                let sec = mgmt_cfg.jsonrpc_secret.clone();
                                let tq = mgmt_tasks.clone();
                                let st = Arc::clone(&mgmt_stop);
                                tokio::spawn(crate::jsonrpc::run_jsonrpc_listener(jl, sec, tq, st));
                            }

                            let _ = addr_tx.send(Ok(BoundAddrs {
                                main,
                                rcon: rcon_addr,
                                query: query_addr,
                                jsonrpc: jsonrpc_addr,
                            }));
                            tokio::select! {
                                _ = accept_loop(listener, accept_cfg) => {}
                                _ = shut_rx => {}
                            }
                        }
                        Err(e) => {
                            let _ = addr_tx.send(Err(e.into()));
                        }
                    },
                    Err(e) => {
                        let _ = addr_tx.send(Err(e.into()));
                    }
                }
            });
        })?;

    let bound = addr_rx.recv()??;

    let watchdog_handle = mgmt.server_dir.as_ref().and_then(|dir| {
        crate::dedicated::watchdog::spawn_watchdog(
            mgmt.max_tick_time_ms,
            last_tick_epoch_ms,
            Arc::clone(&stop_flag),
            dir.clone(),
        )
    });

    // Coordinator thread with >= 8 MiB stack (ARCHITECTURE §5)
    let coord_handle = thread::Builder::new()
        .name("lux-coordinator".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let mut server = server;
            let mut net = PacketProcessorHandle(processor);
            server.run_server(&mut net);
        })?;

    Ok(RunningServer {
        local_addr: bound.main,
        rcon_addr: bound.rcon,
        query_addr: bound.query,
        jsonrpc_addr: bound.jsonrpc,
        tasks,
        stop_flag,
        metrics,
        tick_workers,
        compute_workers,
        coord_handle: Some(coord_handle),
        watchdog_handle,
        rt_shutdown: Some(shut_tx),
        rt_handle: Some(rt_handle),
    })
}

/// Wrapper implementing `NetworkTick` around `Arc<PacketProcessor>`.
struct PacketProcessorHandle(Arc<PacketProcessor>);

impl lux_game::server::network::connection::NetworkTick for PacketProcessorHandle {
    fn process_queued_packets(&mut self, server: &mut MinecraftServer) {
        let now = lux_game::server::network::server_game_packet_listener_impl::monotonic_millis();
        // Also see PacketProcessor::drain_into
        self.0.drain_and_process(server, now);
    }

    fn tick_connections(&mut self, server: &mut MinecraftServer) {
        self.0.tick_all(server);
    }
}

pub fn run_server(props: DedicatedServerProperties, server_dir: &std::path::Path) -> Result<()> {
    let running = crate::dedicated::dedicated_server::DedicatedServer::boot(server_dir, props)?;
    tracing::info!(
        addr = %running.local_addr,
        tick_workers = running.tick_workers,
        compute_workers = running.compute_workers,
        "Luxury Core multi-core server listening"
    );
    crate::console::spawn_console_reader(running.tasks.clone(), Arc::clone(&running.stop_flag));
    running.wait();
    Ok(())
}
