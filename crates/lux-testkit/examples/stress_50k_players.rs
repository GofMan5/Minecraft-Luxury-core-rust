//! Extreme 10,000 -> 50,000 Simultaneous Players Scaling & TCP Stress Benchmark:
//!
//! Part 1: Multi-Core Engine Uncapped TPS/MSPT & RAM Ladder (`10k -> 20k -> 30k -> 40k -> 50k`
//!         simultaneous active `ServerPlayer`s across 256 regions, Sequential 1-Core vs Regional 12-Core).
//! Part 2: Live `luxd.exe --release` TCP Protocol Ladder (`10k -> 20k -> 30k -> 40k -> 50k`
//!         simultaneous TCP Minecraft 26.3 clients over local loopback aliases `127.0.0.1..127.0.0.16`,
//!         measuring true process RSS RAM, KB/player, join throughput, p50/p95 join latency, and wire TPS).
//!
//! Run in release mode:
//!   cargo build --release -p luxd
//!   cargo run --release -p lux-testkit --example stress_50k_players

#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use bytes::BytesMut;
use lux_core::chat::Component;
use lux_core::{GameProfile, GameType, Vec3, uuid_util};
use lux_data::version;
use lux_game::commands::command_source_stack::CommandSourceStack;
use lux_game::runtime::region::{RegionConfig, RegionCoord, RegionMsg};
use lux_game::server::network::connection::{CommonShared, ConnId, ConnRef, Connection};
use lux_game::server::packs::vanilla_pack::VanillaPack;
use lux_game::server::players::player_list::place_new_player;
use lux_protocol::ConnectionProtocol;
use lux_protocol::codec::{decode_exact, read_varint};
use lux_protocol::frame::{FrameReader, FrameWriter, PreparedFrame};
use lux_protocol::packets::handshake::{ClientIntent, Intention};
use lux_protocol::packets::login::{LoginAcknowledged, ServerboundHello};
use lux_protocol::packets::play::{
    AcceptTeleportation, ChunkBatchReceived, ClientTickEnd, MoveFlags, MovePlayerPos, PlayerLoaded,
    ServerboundKeepAlive,
};
use lux_protocol::packets::{configuration, login, play};
use lux_testkit::{Scenario, ScenarioConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpSocket;
use tokio::sync::{Notify, Semaphore};
use uuid::Uuid;

const VANILLA_GENERATED_DIR: &str = r"D:\Projects\mc-reference\vanilla";
const RUNGS: [usize; 5] = [10_000, 20_000, 30_000, 40_000, 50_000];
const CROWD_RUNGS: [usize; 3] = [1_000, 2_500, 5_000];

fn read_process_rss_mb(pid: u32) -> Option<f64> {
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Process -Id {pid} -ErrorAction SilentlyContinue).WorkingSet64"),
        ])
        .output()
        .ok()?;
    let txt = String::from_utf8_lossy(&out.stdout);
    let bytes: u64 = txt.trim().parse().ok()?;
    Some(bytes as f64 / (1024.0 * 1024.0))
}

fn find_free_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

fn find_luxd_release_exe() -> PathBuf {
    let exe = std::env::current_exe().expect("current_exe");
    let release_dir = exe
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("target/release"));
    let cand = release_dir.join("luxd.exe");
    if cand.is_file() {
        return cand;
    }
    PathBuf::from(r"target\release\luxd.exe")
}

fn percentile_ms(sorted_ms: &[f64], p: f64) -> f64 {
    if sorted_ms.is_empty() {
        return 0.0;
    }
    let idx = ((sorted_ms.len() as f64 - 1.0) * p).round() as usize;
    sorted_ms[idx.min(sorted_ms.len() - 1)]
}

/// Zero-overhead synthetic connection sink used for Suite 1 (pure in-process engine scaling).
struct SinkConn {
    id: ConnId,
    addr: SocketAddr,
    common: CommonShared,
    frames_sent: Arc<AtomicUsize>,
    bytes_sent: Arc<AtomicUsize>,
}

impl Connection for SinkConn {
    fn id(&self) -> ConnId {
        self.id
    }

    fn common(&self) -> &CommonShared {
        &self.common
    }

    fn send(&self, frame: PreparedFrame) {
        self.frames_sent.fetch_add(1, Ordering::Relaxed);
        self.bytes_sent
            .fetch_add(frame.approx_wire_len(), Ordering::Relaxed);
    }

    fn setup_inbound_protocol(&self, _protocol: ConnectionProtocol) {}

    fn setup_outbound_protocol(&self, _protocol: ConnectionProtocol) {}

    fn disconnect(&self, _reason: Component) {
        self.common.closed.store(true, Ordering::Release);
    }

    fn is_connected(&self) -> bool {
        !self.common.closed.load(Ordering::Acquire)
    }

    fn remote_address(&self) -> SocketAddr {
        self.addr
    }

    fn suspend_flushing(&self) {}

    fn resume_flushing(&self) {}
}

#[derive(Debug, Clone)]
struct InprocStepResult {
    label: String,
    join_ms: f64,
    sprint_ms: f64,
    tps: f64,
    mspt: f64,
    rss_mb: f64,
    kb_per_player: f64,
    frames_sent: usize,
}

fn run_inproc_players(
    player_count: usize,
    tick_threads: usize,
    compute_threads: usize,
    sequential: bool,
    sprint_ticks: i64,
) -> Result<InprocStepResult> {
    let regions_side = 16usize; // 16x16 = 256 active spatial regions
    let total_regions = regions_side * regions_side;
    let mut cfg = if sequential {
        ScenarioConfig::sequential()
    } else {
        ScenarioConfig::regional(tick_threads, compute_threads)
    };
    cfg.server.world_dir = None;
    cfg.server.online_mode = false;
    cfg.server.max_players = (player_count as i32).saturating_add(1000);
    cfg.server.view_distance = 2;
    cfg.server.simulation_distance = 2;
    cfg.server.rate_limit = 0;

    let sc = Scenario::start(cfg)?;
    let frames_sent = Arc::new(AtomicUsize::new(0));
    let bytes_sent = Arc::new(AtomicUsize::new(0));
    let bench_pack = Arc::new(VanillaPack::builtin_minimal());

    let join_t0 = Instant::now();
    let (join_tx, join_rx) = std::sync::mpsc::channel::<()>();
    let fs_ref = Arc::clone(&frames_sent);
    let bs_ref = Arc::clone(&bytes_sent);
    let pack_ref = Arc::clone(&bench_pack);
    sc.tasks.execute(move |srv| {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let client_info = lux_client::default_client_info();
        for i in 0..player_count {
            let rx = (i % regions_side) as i32 - 8;
            let rz = ((i / regions_side) % regions_side) as i32 - 8;
            let local_slot = i / total_regions;
            let lx = ((local_slot % 12) as f64) * 4.0 + 8.5;
            let lz = (((local_slot / 12) % 12) as f64) * 4.0 + 8.5;
            let pos = Vec3::new(f64::from(rx * 256) + lx, -60.0, f64::from(rz * 256) + lz);
            let cid = (i as u64) + 1;
            let conn: ConnRef = Arc::new(SinkConn {
                id: cid,
                addr: SocketAddr::new(
                    IpAddr::V4(Ipv4Addr::new(127, 0, ((i >> 8) & 0x7f) as u8, 1)),
                    (10_000 + (i % 50_000)) as u16,
                ),
                common: CommonShared::new(0, now_ms),
                frames_sent: Arc::clone(&fs_ref),
                bytes_sent: Arc::clone(&bs_ref),
            });
            let name = format!("Sim{i:05}");
            let profile = GameProfile::new(uuid_util::create_offline_player_uuid(&name), name);
            place_new_player(
                &mut srv.player_list,
                &srv.scheduler,
                srv.config.threading.region_shift,
                conn,
                profile,
                client_info.clone(),
                false,
                pos,
                GameType::Survival,
                srv.config.difficulty,
                false,
                srv.config.world_seed,
                &srv.config.operators,
                &srv.commands,
                &srv.overworld.clock,
                &srv.overworld.border,
                &srv.tick_rate,
                &srv.scoreboard,
                &srv.bossbars,
                &srv.gamerules,
                &pack_ref,
                None,
                None,
            );
        }
        let _ = join_tx.send(());
    });
    join_rx.recv()?;

    // Wait until all `player_count` players have landed in their respective regions
    let wait_deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < wait_deadline {
        let (tx, rx) = std::sync::mpsc::channel();
        sc.tasks.execute(move |srv| {
            let reg_cnt = srv.scheduler.region_count();
            let dir_players = srv.entity_dir.player_count();
            let _ = tx.send((dir_players, reg_cnt));
        });
        let (dir_players, reg_cnt) = rx.recv()?;
        if dir_players >= player_count && reg_cnt >= total_regions {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let join_ms = join_t0.elapsed().as_secs_f64() * 1000.0;

    // Issue one movement packet to every player to exercise active physics + routing
    let (move_tx, move_rx) = std::sync::mpsc::channel();
    sc.tasks.execute(move |srv| {
        for i in 0..player_count {
            let rx = (i % regions_side) as i32 - 8;
            let rz = ((i / regions_side) % regions_side) as i32 - 8;
            let local_slot = i / total_regions;
            let lx = ((local_slot % 12) as f64) * 4.0 + 9.0;
            let lz = (((local_slot / 12) % 12) as f64) * 4.0 + 8.5;
            let pos = [f64::from(rx * 256) + lx, -60.0, f64::from(rz * 256) + lz];
            let cid = (i as u64) + 1;
            srv.scheduler.send_to_region(
                RegionCoord::overworld(rx, rz),
                RegionMsg::Packet {
                    conn_id: cid,
                    seq: 1,
                    packet: lux_game::server::network::connection::ServerboundPacket::Play(
                        Box::new(play::Serverbound::MovePlayerPos(MovePlayerPos {
                            pos,
                            flags: MoveFlags {
                                on_ground: true,
                                horizontal_collision: false,
                            },
                        })),
                    ),
                },
            );
        }
        let _ = move_tx.send(());
    });
    move_rx.recv()?;

    // Run uncapped sprint across all regions
    let target_reg_ticks = (total_regions as u64) * (sprint_ticks as u64);
    let (start_tx, start_rx) = std::sync::mpsc::channel();
    sc.tasks.execute(move |srv| {
        let base = srv.metrics.region_ticks_total.load(Ordering::Relaxed);
        if sequential {
            srv.tick_rate.request_sprint(sprint_ticks);
        } else {
            srv.scheduler.set_sprint_mode(true);
        }
        let _ = start_tx.send(base);
    });
    let base_ticks = start_rx.recv()?;

    let sprint_start = Instant::now();
    let exec_reg_ticks = loop {
        let delta = sc
            .metrics
            .region_ticks_total
            .load(Ordering::Relaxed)
            .saturating_sub(base_ticks);
        if delta >= target_reg_ticks || sprint_start.elapsed() > Duration::from_secs(60) {
            break delta;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let sprint_dur = sprint_start.elapsed();

    let (stop_tx, stop_rx) = std::sync::mpsc::channel();
    sc.tasks.execute(move |srv| {
        srv.scheduler.set_sprint_mode(false);
        srv.tick_rate.stop_sprint();
        let _ = stop_tx.send(());
    });
    let _ = stop_rx.recv();

    let world_ticks_done = exec_reg_ticks as f64 / total_regions as f64;
    let sprint_ms = sprint_dur.as_secs_f64() * 1000.0;
    let tps = world_ticks_done / sprint_dur.as_secs_f64().max(0.0001);
    let mspt = sprint_ms / world_ticks_done.max(1.0);
    let rss_mb = read_process_rss_mb(std::process::id()).unwrap_or(0.0);
    let kb_per_player = (rss_mb * 1024.0) / (player_count as f64).max(1.0);
    let label = if sequential {
        format!("Sequential (1t) | {player_count:>5} pl")
    } else {
        format!("Regional ({tick_threads}t/{compute_threads}c) | {player_count:>5} pl")
    };
    let _ = &CommandSourceStack::for_console;
    let _ = &RegionConfig::default;

    Ok(InprocStepResult {
        label,
        join_ms,
        sprint_ms,
        tps,
        mspt,
        rss_mb,
        kb_per_player,
        frames_sent: frames_sent.load(Ordering::Relaxed),
    })
}

struct LuxdProc {
    child: Child,
    stdin: Option<ChildStdin>,
    logs: Arc<Mutex<Vec<String>>>,
    addr: SocketAddr,
    work_dir: PathBuf,
}

impl LuxdProc {
    fn rss_mb(&self) -> f64 {
        read_process_rss_mb(self.child.id()).unwrap_or(0.0)
    }

    fn send_command(&mut self, cmd: &str) -> Result<()> {
        if let Some(stdin) = self.stdin.as_mut() {
            writeln!(stdin, "{cmd}")?;
            stdin.flush()?;
        }
        Ok(())
    }

    fn recent_lines(&self) -> Vec<String> {
        self.logs.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl Drop for LuxdProc {
    fn drop(&mut self) {
        let _ = self.send_command("stop");
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.work_dir);
    }
}

async fn spawn_luxd_50k(port: u16) -> Result<(LuxdProc, Duration)> {
    let luxd = find_luxd_release_exe();
    assert!(
        luxd.is_file(),
        "Build `cargo build --release -p luxd` first (not found: {})",
        luxd.display()
    );
    let work_dir = std::env::temp_dir().join(format!("lux_50k_{}", Uuid::new_v4()));
    fs::create_dir_all(&work_dir)?;
    fs::write(work_dir.join("eula.txt"), "eula=true\n")?;
    let props = format!(
        "server-ip=0.0.0.0\n\
         server-port={port}\n\
         online-mode=false\n\
         white-list=false\n\
         enforce-whitelist=false\n\
         enforce-secure-profile=false\n\
         level-name=world\n\
         level-seed=424242\n\
         level-type=minecraft\\:flat\n\
         spawn-protection=0\n\
         max-players=60000\n\
         view-distance=2\n\
         simulation-distance=2\n\
         rate-limit=0\n\
         max-tick-time=-1\n\
         network-compression-threshold=512\n"
    );
    fs::write(work_dir.join("server.properties"), props)?;

    let boot_start = Instant::now();
    let mut cmd = Command::new(luxd);
    cmd.env("LUX_VANILLA_DIR", VANILLA_GENERATED_DIR)
        .arg("run")
        .arg("--dir")
        .arg(&work_dir)
        .arg("--port")
        .arg(port.to_string())
        .arg("--offline")
        .arg("--agree-eula")
        .arg("--tick-threads")
        .arg("12")
        .arg("--compute-threads")
        .arg("6")
        .arg("--io-threads")
        .arg("8")
        .arg("--nogui")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("spawn luxd.exe --release")?;
    let stdin = child.stdin.take();
    let logs = Arc::new(Mutex::new(Vec::<String>::new()));

    if let Some(stdout) = child.stdout.take() {
        let log_ref = Arc::clone(&logs);
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(mut g) = log_ref.lock() {
                    if g.len() > 2000 {
                        g.drain(..1000);
                    }
                    g.push(line);
                }
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let log_ref = Arc::clone(&logs);
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(mut g) = log_ref.lock() {
                    if g.len() > 2000 {
                        g.drain(..1000);
                    }
                    g.push(format!("[ERR] {line}"));
                }
            }
        });
    }

    let addr: SocketAddr = format!("127.0.0.1:{port}").parse()?;
    while boot_start.elapsed() < Duration::from_secs(60) {
        if let Some(status) = child.try_wait()? {
            let tail = logs.lock().map(|g| g.join("\n")).unwrap_or_default();
            bail!("luxd exited early ({status}):\n{tail}");
        }
        if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(80)).is_ok()
            && lux_client::Bot::status(addr, "127.0.0.1", port)
                .await
                .is_ok()
        {
            return Ok((
                LuxdProc {
                    child,
                    stdin,
                    logs,
                    addr,
                    work_dir,
                },
                boot_start.elapsed(),
            ));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    bail!("luxd failed to listen within 60s");
}

struct SharedClientState {
    server_addr: SocketAddr,
    stop: AtomicBool,
    active_play: AtomicUsize,
    join_sem: Semaphore,
    shutdown_notify: Notify,
    latest_game_time: AtomicI64,
    pre_client_info: PreparedFrame,
    pre_finish_cfg: PreparedFrame,
    pre_player_loaded: PreparedFrame,
    pre_chunk_batch_ack: PreparedFrame,
    pre_client_tick_end: PreparedFrame,
}

async fn send_raw_frame(
    writer: &mut FrameWriter,
    stream: &mut tokio::net::TcpStream,
    frame: &PreparedFrame,
    out: &mut BytesMut,
) -> Result<()> {
    out.clear();
    writer.write_prepared(frame, out)?;
    stream.write_all(out).await?;
    Ok(())
}

async fn run_tcp_50k_ladder() -> Result<()> {
    let port = find_free_port()?;
    let (mut luxd, boot_dur) = spawn_luxd_50k(port).await?;
    let idle_ram = luxd.rss_mb();
    println!(
        "\n[Suite 2/2] Live Out-of-Process `luxd.exe --release` TCP Protocol Ladder (10k..50k players)"
    );
    println!(
        "  Server booted in {:.1}ms | idle RSS = {:.1} MB | view=2, sim=2, 12t/6c/8io",
        boot_dur.as_secs_f64() * 1000.0,
        idle_ram
    );

    let state = Arc::new(SharedClientState {
        server_addr: luxd.addr,
        stop: AtomicBool::new(false),
        active_play: AtomicUsize::new(0),
        join_sem: Semaphore::new(512),
        shutdown_notify: Notify::new(),
        latest_game_time: AtomicI64::new(0),
        pre_client_info: PreparedFrame::new(&configuration::ClientInformation {
            information: lux_client::default_client_info(),
        })?,
        pre_finish_cfg: PreparedFrame::new(&configuration::ServerboundFinishConfiguration)?,
        pre_player_loaded: PreparedFrame::new(&PlayerLoaded)?,
        pre_chunk_batch_ack: PreparedFrame::new(&ChunkBatchReceived {
            desired_chunks_per_tick: 8.0,
        })?,
        pre_client_tick_end: PreparedFrame::new(&ClientTickEnd)?,
    });

    let mut next_idx = 0usize;
    let mut handles = Vec::with_capacity(50_000);
    let mut join_latencies: Vec<f64> = Vec::with_capacity(10_000);
    let err_count = Arc::new(AtomicUsize::new(0));
    let mut first_err_logged = false;

    for target in RUNGS {
        let wave_count = target - next_idx;
        let wave_start = Instant::now();
        let (done_tx, mut done_rx) = tokio::sync::mpsc::channel::<Result<f64>>(wave_count);

        for idx in next_idx..target {
            let st_ref = Arc::clone(&state);
            let tx = done_tx.clone();
            let errs = Arc::clone(&err_count);
            handles.push(tokio::spawn(async move {
                let mut res_sent = false;
                let res = run_stream_bot_with_ready_hook(idx, st_ref, |ms| {
                    res_sent = true;
                    let _ = tx.try_send(Ok(ms));
                })
                .await;
                if let Err(e) = res
                    && !res_sent
                {
                    errs.fetch_add(1, Ordering::Relaxed);
                    let _ = tx.try_send(Err(e));
                }
            }));
        }
        drop(done_tx);

        join_latencies.clear();
        let wave_deadline = tokio::time::Instant::now() + Duration::from_secs(90);
        let mut received = 0usize;
        while received < wave_count {
            match tokio::time::timeout(Duration::from_millis(1000), done_rx.recv()).await {
                Ok(Some(Ok(ms))) => {
                    join_latencies.push(ms);
                    received += 1;
                }
                Ok(Some(Err(e))) => {
                    received += 1;
                    if !first_err_logged {
                        first_err_logged = true;
                        eprintln!("  [warn] sample client join failure: {e:#}");
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    if tokio::time::Instant::now() >= wave_deadline {
                        eprintln!(
                            "  [warn] wave {} stopped at {received}/{wave_count} joins (errs={}); tail luxd logs:",
                            target,
                            err_count.load(Ordering::Relaxed),
                        );
                        for l in luxd
                            .recent_lines()
                            .into_iter()
                            .rev()
                            .take(12)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                        {
                            eprintln!("    [luxd] {l}");
                        }
                        break;
                    }
                }
            }
        }
        let wave_ms = wave_start.elapsed().as_secs_f64() * 1000.0;
        next_idx = target;

        join_latencies.sort_by(f64::total_cmp);
        let p50 = percentile_ms(&join_latencies, 0.50);
        let p95 = percentile_ms(&join_latencies, 0.95);
        let joined_rate = (join_latencies.len() as f64) / (wave_ms / 1000.0).max(0.001);

        // Hold for ~3.5s active simulation while bots move & measure wire TPS across SetTime edges
        let base_gt = state.latest_game_time.load(Ordering::Relaxed);
        let mut gt_1 = base_gt;
        let edge1_wait = Instant::now();
        while edge1_wait.elapsed() < Duration::from_millis(1200) {
            let cur = state.latest_game_time.load(Ordering::Relaxed);
            if cur > 0 && cur != base_gt {
                gt_1 = cur;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let hold_t0 = Instant::now();
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let gt_after_sleep = state.latest_game_time.load(Ordering::Relaxed);
        let mut gt_2 = gt_after_sleep;
        let edge2_wait = Instant::now();
        while edge2_wait.elapsed() < Duration::from_millis(1200) {
            let cur = state.latest_game_time.load(Ordering::Relaxed);
            if gt_1 > 0 && cur > gt_after_sleep {
                gt_2 = cur;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let hold_secs = hold_t0.elapsed().as_secs_f64().max(0.001);
        let wire_tps = if gt_1 > 0 && gt_2 > gt_1 {
            (gt_2 - gt_1) as f64 / hold_secs
        } else {
            0.0
        };

        let luxd_pid = luxd.child.id();
        let rss_mb = tokio::task::spawn_blocking(move || read_process_rss_mb(luxd_pid))
            .await
            .ok()
            .flatten()
            .unwrap_or(0.0);
        let alive = state.active_play.load(Ordering::Relaxed);
        let kb_per_player = (rss_mb * 1024.0) / (alive.max(1) as f64);

        println!(
            "  -> {:>5} target | alive {:>5}/{:<5} | wave {:>7.1}ms ({:>7.0} join/s, p50 {:>5.1}ms, p95 {:>6.1}ms) | RSS {:>7.1} MB ({:>5.2} KB/pl) | wire TPS {:>5.1}",
            target, alive, target, wave_ms, joined_rate, p50, p95, rss_mb, kb_per_player, wire_tps,
        );
    }

    let _ = luxd.send_command("list");
    tokio::time::sleep(Duration::from_millis(150)).await;
    if let Some(line) = luxd
        .recent_lines()
        .into_iter()
        .rev()
        .find(|l| l.contains("players online"))
    {
        println!("  [luxd console] {line}");
    }

    state.stop.store(true, Ordering::Release);
    state.shutdown_notify.notify_waiters();
    for h in handles {
        let _ = h.await;
    }
    let errs = err_count.load(Ordering::Relaxed);
    if errs > 0 {
        println!("  [note] total client handshake/drop errors during 50k storm: {errs}");
    }
    Ok(())
}

async fn run_stream_bot_with_ready_hook<F: FnOnce(f64)>(
    idx: usize,
    st: Arc<SharedClientState>,
    on_ready: F,
) -> Result<()> {
    let permit = st.join_sem.acquire().await?;
    let t0 = Instant::now();

    let sock = TcpSocket::new_v4()?;
    let local_ip = Ipv4Addr::new(127, 0, 0, 1 + ((idx % 16) as u8));
    sock.bind(SocketAddr::new(IpAddr::V4(local_ip), 0))?;
    let mut stream = tokio::time::timeout(Duration::from_secs(20), sock.connect(st.server_addr))
        .await
        .context("connect timeout")??;
    let _ = stream.set_nodelay(true);

    let mut reader = FrameReader::new();
    let mut writer = FrameWriter::new();
    let mut out = BytesMut::new();
    let mut tmp = [0u8; 4096];

    let name = format!("P{idx:05}");
    let uuid = uuid_util::create_offline_player_uuid(&name);
    let handshake = PreparedFrame::new(&Intention {
        protocol_version: version::PROTOCOL,
        host_name: "127.0.0.1".into(),
        port: st.server_addr.port(),
        intention: ClientIntent::Login,
    })?;
    let hello = PreparedFrame::new(&ServerboundHello {
        name,
        profile_id: uuid,
    })?;
    let login_ack = PreparedFrame::new(&LoginAcknowledged)?;

    send_raw_frame(&mut writer, &mut stream, &handshake, &mut out).await?;
    send_raw_frame(&mut writer, &mut stream, &hello, &mut out).await?;

    let mut in_login = true;
    while in_login {
        while let Some(body) = reader.next_frame()? {
            let mut s = &body[..];
            let id = read_varint(&mut s)?;
            match id {
                lux_data::packets::login::clientbound::LOGIN_COMPRESSION => {
                    let pkt: login::LoginCompression = decode_exact(s)?;
                    if pkt.compression_threshold >= 0 {
                        let thr = pkt.compression_threshold as u32;
                        reader.set_compression(Some(thr));
                        writer.set_compression(Some(thr));
                    }
                }
                lux_data::packets::login::clientbound::LOGIN_FINISHED => {
                    send_raw_frame(&mut writer, &mut stream, &login_ack, &mut out).await?;
                    in_login = false;
                    break;
                }
                lux_data::packets::login::clientbound::LOGIN_DISCONNECT => {
                    bail!("login disconnect");
                }
                _ => {}
            }
        }
        if !in_login {
            break;
        }
        let n = tokio::time::timeout(Duration::from_secs(25), stream.read(&mut tmp))
            .await
            .context("login read timeout")??;
        if n == 0 {
            bail!("eof during login");
        }
        reader.push(&tmp[..n]);
    }

    send_raw_frame(&mut writer, &mut stream, &st.pre_client_info, &mut out).await?;
    let mut in_cfg = true;
    while in_cfg {
        while let Some(body) = reader.next_frame()? {
            let mut s = &body[..];
            let id = read_varint(&mut s)?;
            match id {
                lux_data::packets::configuration::clientbound::SELECT_KNOWN_PACKS => {
                    let skp: configuration::ClientboundSelectKnownPacks = decode_exact(s)?;
                    let f = PreparedFrame::new(&configuration::ServerboundSelectKnownPacks {
                        known_packs: skp.known_packs,
                    })?;
                    send_raw_frame(&mut writer, &mut stream, &f, &mut out).await?;
                }
                lux_data::packets::configuration::clientbound::KEEP_ALIVE => {
                    let ka: configuration::ClientboundKeepAlive = decode_exact(s)?;
                    let f = PreparedFrame::new(&configuration::ServerboundKeepAlive { id: ka.id })?;
                    send_raw_frame(&mut writer, &mut stream, &f, &mut out).await?;
                }
                lux_data::packets::configuration::clientbound::PING => {
                    let p: configuration::Ping = decode_exact(s)?;
                    let f = PreparedFrame::new(&configuration::Pong { id: p.id })?;
                    send_raw_frame(&mut writer, &mut stream, &f, &mut out).await?;
                }
                lux_data::packets::configuration::clientbound::FINISH_CONFIGURATION => {
                    send_raw_frame(&mut writer, &mut stream, &st.pre_finish_cfg, &mut out).await?;
                    in_cfg = false;
                    break;
                }
                lux_data::packets::configuration::clientbound::DISCONNECT => {
                    bail!("disconnect in config");
                }
                _ => {}
            }
        }
        if !in_cfg {
            break;
        }
        let n = tokio::time::timeout(Duration::from_secs(25), stream.read(&mut tmp))
            .await
            .context("config read timeout")??;
        if n == 0 {
            bail!("eof during config");
        }
        reader.push(&tmp[..n]);
    }

    drop(permit);
    let join_ms = t0.elapsed().as_secs_f64() * 1000.0;
    on_ready(join_ms);
    st.active_play.fetch_add(1, Ordering::Relaxed);

    struct ActiveGuard(Arc<SharedClientState>);
    impl Drop for ActiveGuard {
        fn drop(&mut self) {
            self.0.active_play.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let _active_guard = ActiveGuard(Arc::clone(&st));

    const MOVE_DIRS: [(f64, f64); 8] = [
        (1.2, 0.0),
        (0.85, 0.85),
        (0.0, 1.2),
        (-0.85, 0.85),
        (-1.2, 0.0),
        (-0.85, -0.85),
        (0.0, -1.2),
        (0.85, -0.85),
    ];
    let mut pos = [8.5, -60.0, 8.5];
    let (vx, vz) = MOVE_DIRS[idx & 7];
    let mut loaded_sent = false;
    let mut teleport_acked = false;
    let mut move_interval = tokio::time::interval(Duration::from_millis(500));
    move_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        if st.stop.load(Ordering::Relaxed) {
            break;
        }
        tokio::select! {
            _ = st.shutdown_notify.notified() => break,
            _ = move_interval.tick() => {
                if teleport_acked {
                    pos[0] += vx;
                    pos[2] += vz;
                    if pos[0].abs() > 240.0 {
                        pos[0] = 240.0 * pos[0].signum();
                    }
                    if pos[2].abs() > 240.0 {
                        pos[2] = 240.0 * pos[2].signum();
                    }
                    let mv = PreparedFrame::new(&MovePlayerPos {
                        pos,
                        flags: MoveFlags {
                            on_ground: true,
                            horizontal_collision: false,
                        },
                    })?;
                    if send_raw_frame(&mut writer, &mut stream, &mv, &mut out).await.is_err() {
                        break;
                    }
                    if send_raw_frame(&mut writer, &mut stream, &st.pre_client_tick_end, &mut out).await.is_err() {
                        break;
                    }
                }
            }
            read_res = stream.read(&mut tmp) => {
                let Ok(n) = read_res else {
                    break;
                };
                if n == 0 {
                    break;
                }
                reader.push(&tmp[..n]);
                loop {
                    let Ok(opt) = reader.next_frame() else {
                        return Ok(());
                    };
                    let Some(body) = opt else {
                        break;
                    };
                    let mut s = &body[..];
                    let Ok(id) = read_varint(&mut s) else {
                        return Ok(());
                    };
                    match id {
                        lux_data::packets::play::clientbound::PLAYER_POSITION => {
                            if let Ok(pp) = decode_exact::<play::PlayerPosition>(s) {
                                pos = pp.change.position;
                                let ack = PreparedFrame::new(&AcceptTeleportation {
                                    id: pp.id,
                                    x: pos[0],
                                    y: pos[1],
                                    z: pos[2],
                                    y_rot: pp.change.y_rot,
                                    x_rot: pp.change.x_rot,
                                })?;
                                if send_raw_frame(&mut writer, &mut stream, &ack, &mut out).await.is_err() {
                                    return Ok(());
                                }
                                teleport_acked = true;
                            }
                        }
                        lux_data::packets::play::clientbound::GAME_EVENT => {
                            if !loaded_sent
                                && let Ok(ge) = decode_exact::<play::GameEvent>(s)
                                && ge.event == 13
                            {
                                loaded_sent = true;
                                if send_raw_frame(&mut writer, &mut stream, &st.pre_player_loaded, &mut out).await.is_err() {
                                    return Ok(());
                                }
                            }
                        }
                        lux_data::packets::play::clientbound::CHUNK_BATCH_FINISHED => {
                            if send_raw_frame(&mut writer, &mut stream, &st.pre_chunk_batch_ack, &mut out).await.is_err() {
                                return Ok(());
                            }
                        }
                        lux_data::packets::play::clientbound::KEEP_ALIVE => {
                            if let Ok(ka) = decode_exact::<play::ClientboundKeepAlive>(s) {
                                let ack = PreparedFrame::new(&ServerboundKeepAlive { id: ka.id })?;
                                if send_raw_frame(&mut writer, &mut stream, &ack, &mut out).await.is_err() {
                                    return Ok(());
                                }
                            }
                        }
                        lux_data::packets::play::clientbound::SET_TIME => {
                            if let Ok(st_pkt) = decode_exact::<play::SetTime>(s)
                                && st_pkt.clocks.is_empty()
                            {
                                st.latest_game_time
                                    .fetch_max(st_pkt.game_time, Ordering::Relaxed);
                            }
                        }
                        lux_data::packets::play::clientbound::DISCONNECT => {
                            return Ok(());
                        }
                        _ => {}
                    }
                    if out.capacity() > 4096 {
                        out = BytesMut::new();
                    }
                }
            }
        }
    }

    Ok(())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 12)]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--rung") {
        let mode = args.get(pos + 1).map(String::as_str).unwrap_or("reg");
        let players: usize = args
            .get(pos + 2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(10_000);
        let seq = mode == "seq";
        let res = run_inproc_players(
            players,
            if seq { 1 } else { 12 },
            if seq { 0 } else { 6 },
            seq,
            40,
        )?;
        println!(
            "RUNG_JSON\t{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}",
            res.label,
            res.join_ms,
            res.sprint_ms,
            res.tps,
            res.mspt,
            res.rss_mb,
            res.kb_per_player,
            res.frames_sent
        );
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--crowd") {
        let mode = args.get(pos + 1).map(String::as_str).unwrap_or("reg");
        let players: usize = args
            .get(pos + 2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(1_000);
        let seq = mode == "seq";
        let res = run_crowded_chunk_rung(
            players,
            if seq { 1 } else { 12 },
            if seq { 0 } else { 6 },
            seq,
            40,
        )?;
        println!(
            "CROWD_JSON\t{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}",
            res.label,
            res.join_ms,
            res.p50_ms,
            res.p95_ms,
            res.p99_ms,
            res.tps,
            res.rss_mb,
            res.frames_sent
        );
        return Ok(());
    }

    let only_inproc = args.iter().any(|a| a == "--only-inproc");
    let only_crowded = args.iter().any(|a| a == "--only-crowded");
    let only_tcp = args.iter().any(|a| a == "--only-tcp");
    let run_all = !only_inproc && !only_crowded && !only_tcp;

    println!("==========================================================================");
    println!(" LUXURY CORE 26.3 — EXTREME 10k..50k + CROWDED-CHUNK CONGESTION SUITE");
    println!("==========================================================================");

    if run_all || only_inproc {
        println!(
            "\n[Suite 1/3] Multi-Core Engine Uncapped TPS Ladder (256 Regions, Isolated Subprocesses for Exact RSS)"
        );
        let self_exe = std::env::current_exe().context("current_exe")?;
        for players in RUNGS {
            let seq = spawn_isolated_rung(&self_exe, "seq", players)?;
            let reg = spawn_isolated_rung(&self_exe, "reg", players)?;
            let speedup = reg.tps / seq.tps.max(0.01);
            println!(
                "  -> {:28} | join {:>7.1}ms | sprint {:>7.1}ms | {:>7.1} TPS | {:>6.2} mspt | {:>7.1} MB ({:>5.2} KB/pl)",
                seq.label,
                seq.join_ms,
                seq.sprint_ms,
                seq.tps,
                seq.mspt,
                seq.rss_mb,
                seq.kb_per_player
            );
            println!(
                "  -> {:28} | join {:>7.1}ms | sprint {:>7.1}ms | {:>7.1} TPS | {:>6.2} mspt ({speedup:.2}x vs 1t) | {:>7.1} MB ({:>5.2} KB/pl) | {}pkts",
                reg.label,
                reg.join_ms,
                reg.sprint_ms,
                reg.tps,
                reg.mspt,
                reg.rss_mb,
                reg.kb_per_player,
                reg.frames_sent
            );
        }
    }

    if run_all || only_crowded {
        println!(
            "\n[Suite 2/3] Crowded-Chunk Congestion (1 Single Region (0,0), 2x2 Chunks, view=4, All Moving+Swinging)"
        );
        let self_exe = std::env::current_exe().context("current_exe")?;
        for &players in &CROWD_RUNGS {
            if players == 1_000 {
                let seq_c = spawn_isolated_crowd_rung(&self_exe, "seq", players)?;
                println!(
                    "  -> {:28} | join {:>7.1}ms | P50 {:>5.2} P95 {:>5.2} P99 {:>5.2} mspt | {:>6.1} TPS | {:>7.1} MB | {}pkts",
                    seq_c.label,
                    seq_c.join_ms,
                    seq_c.p50_ms,
                    seq_c.p95_ms,
                    seq_c.p99_ms,
                    seq_c.tps,
                    seq_c.rss_mb,
                    seq_c.frames_sent
                );
            }
            let reg_c = spawn_isolated_crowd_rung(&self_exe, "reg", players)?;
            println!(
                "  -> {:28} | join {:>7.1}ms | P50 {:>5.2} P95 {:>5.2} P99 {:>5.2} mspt | {:>6.1} TPS | {:>7.1} MB | {}pkts",
                reg_c.label,
                reg_c.join_ms,
                reg_c.p50_ms,
                reg_c.p95_ms,
                reg_c.p99_ms,
                reg_c.tps,
                reg_c.rss_mb,
                reg_c.frames_sent
            );
        }
    }

    if run_all || only_tcp {
        run_tcp_50k_ladder().await?;
    }

    Ok(())
}

fn spawn_isolated_rung(exe: &Path, mode: &str, players: usize) -> Result<InprocStepResult> {
    let out = Command::new(exe)
        .args(["--rung", mode, &players.to_string()])
        .output()
        .context("spawn isolated rung")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout
        .lines()
        .find(|l| l.starts_with("RUNG_JSON\t"))
        .with_context(|| {
            let err = String::from_utf8_lossy(&out.stderr);
            format!(
                "missing RUNG_JSON from child ({}):\nstdout:\n{stdout}\nstderr:\n{err}",
                out.status
            )
        })?;
    let p: Vec<&str> = line.split('\t').collect();
    Ok(InprocStepResult {
        label: p[1].to_string(),
        join_ms: p[2].parse()?,
        sprint_ms: p[3].parse()?,
        tps: p[4].parse()?,
        mspt: p[5].parse()?,
        rss_mb: p[6].parse()?,
        kb_per_player: p[7].parse()?,
        frames_sent: p[8].parse()?,
    })
}

fn spawn_isolated_crowd_rung(exe: &Path, mode: &str, players: usize) -> Result<CrowdedStepResult> {
    let out = Command::new(exe)
        .args(["--crowd", mode, &players.to_string()])
        .output()
        .context("spawn isolated crowd rung")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout
        .lines()
        .find(|l| l.starts_with("CROWD_JSON\t"))
        .with_context(|| {
            let err = String::from_utf8_lossy(&out.stderr);
            format!(
                "missing CROWD_JSON from child ({}):\nstdout:\n{stdout}\nstderr:\n{err}",
                out.status
            )
        })?;
    let p: Vec<&str> = line.split('\t').collect();
    Ok(CrowdedStepResult {
        label: p[1].to_string(),
        join_ms: p[2].parse()?,
        p50_ms: p[3].parse()?,
        p95_ms: p[4].parse()?,
        p99_ms: p[5].parse()?,
        tps: p[6].parse()?,
        rss_mb: p[7].parse()?,
        frames_sent: p[8].parse()?,
    })
}

struct CrowdedStepResult {
    label: String,
    join_ms: f64,
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    tps: f64,
    rss_mb: f64,
    frames_sent: usize,
}

fn run_crowded_chunk_rung(
    player_count: usize,
    tick_threads: usize,
    compute_threads: usize,
    sequential: bool,
    measure_ticks: usize,
) -> Result<CrowdedStepResult> {
    let mut cfg = if sequential {
        ScenarioConfig::sequential()
    } else {
        ScenarioConfig::regional(tick_threads, compute_threads)
    };
    cfg.server.world_dir = None;
    cfg.server.online_mode = false;
    cfg.server.max_players = (player_count as i32).saturating_add(500);
    cfg.server.view_distance = 4;
    cfg.server.simulation_distance = 4;
    cfg.server.rate_limit = 0;

    let sc = Scenario::start(cfg)?;
    let frames_sent = Arc::new(AtomicUsize::new(0));
    let bytes_sent = Arc::new(AtomicUsize::new(0));
    let pack = Arc::new(VanillaPack::builtin_minimal());

    let join_t0 = Instant::now();
    let (jtx, jrx) = std::sync::mpsc::channel();
    let fs_ref = Arc::clone(&frames_sent);
    let bs_ref = Arc::clone(&bytes_sent);
    let pack_ref = Arc::clone(&pack);
    sc.tasks.execute(move |srv| {
        let ci = lux_client::default_client_info();
        for i in 0..player_count {
            let cid = (i as u64) + 1;
            let conn: ConnRef = Arc::new(SinkConn {
                id: cid,
                addr: SocketAddr::new(
                    IpAddr::V4(Ipv4Addr::new(127, 0, ((i >> 8) & 0x7f) as u8, 1)),
                    (10_000 + (i % 50_000)) as u16,
                ),
                common: CommonShared::new(0, 0),
                frames_sent: Arc::clone(&fs_ref),
                bytes_sent: Arc::clone(&bs_ref),
            });
            let name = format!("Crowd{i:05}");
            let profile = GameProfile::new(uuid_util::create_offline_player_uuid(&name), name);
            let lx = 2.0 + ((i % 28) as f64);
            let lz = 2.0 + (((i / 28) % 28) as f64);
            place_new_player(
                &mut srv.player_list,
                &srv.scheduler,
                srv.config.threading.region_shift,
                conn,
                profile,
                ci.clone(),
                false,
                Vec3::new(lx, -60.0, lz),
                GameType::Survival,
                srv.config.difficulty,
                false,
                srv.config.world_seed,
                &srv.config.operators,
                &srv.commands,
                &srv.overworld.clock,
                &srv.overworld.border,
                &srv.tick_rate,
                &srv.scoreboard,
                &srv.bossbars,
                &srv.gamerules,
                &pack_ref,
                None,
                None,
            );
        }
        let _ = jtx.send(());
    });
    jrx.recv()?;
    let wait_deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < wait_deadline {
        let (tx, rx) = std::sync::mpsc::channel();
        sc.tasks.execute(move |srv| {
            let _ = tx.send(srv.entity_dir.player_count());
        });
        if rx.recv()? >= player_count {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let join_ms = join_t0.elapsed().as_secs_f64() * 1000.0;

    let mut tick_samples_ms: Vec<f64> = Vec::with_capacity(measure_ticks);
    let sprint_start = Instant::now();
    for step in 0..measure_ticks {
        let (mtx, mrx) = std::sync::mpsc::channel();
        sc.tasks.execute(move |srv| {
            let pre_routed = srv.metrics.packets_routed.load(Ordering::Relaxed);
            if sequential {
                srv.tick_rate.request_sprint(1);
            } else {
                srv.scheduler.set_sprint_mode(true);
            }
            let mut batch_pkts = 0u64;
            let off = ((step % 4) as f64) * 0.25;
            for i in 0..player_count {
                let cid = (i as u64) + 1;
                let lx = 2.0 + ((i % 28) as f64) + off;
                let lz = 2.0 + (((i / 28) % 28) as f64) + off;
                srv.scheduler.send_to_region(
                    RegionCoord::overworld(0, 0),
                    RegionMsg::Packet {
                        conn_id: cid,
                        seq: 0,
                        packet: lux_game::server::network::connection::ServerboundPacket::Play(
                            Box::new(play::Serverbound::MovePlayerPosRot(
                                play::MovePlayerPosRot {
                                    pos: [lx, -60.0, lz],
                                    y_rot: (step * 10) as f32,
                                    x_rot: 0.0,
                                    flags: MoveFlags {
                                        on_ground: true,
                                        horizontal_collision: false,
                                    },
                                },
                            )),
                        ),
                    },
                );
                batch_pkts += 1;
            }
            for i in 0..player_count {
                if (i + step) % 8 == 0 {
                    let cid = (i as u64) + 1;
                    srv.scheduler.send_to_region(
                        RegionCoord::overworld(0, 0),
                        RegionMsg::Packet {
                            conn_id: cid,
                            seq: 0,
                            packet: lux_game::server::network::connection::ServerboundPacket::Play(
                                Box::new(play::Serverbound::Punch(play::Punch)),
                            ),
                        },
                    );
                    batch_pkts += 1;
                }
            }
            let _ = mtx.send(pre_routed + batch_pkts);
        });
        let target_routed = mrx.recv()?;
        let t0 = Instant::now();
        while sc.metrics.packets_routed.load(Ordering::Relaxed) < target_routed
            && t0.elapsed() < Duration::from_secs(15)
        {
            std::thread::sleep(Duration::from_micros(200));
        }
        tick_samples_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let total_secs = sprint_start.elapsed().as_secs_f64().max(0.0001);
    let (stx, srx) = std::sync::mpsc::channel();
    sc.tasks.execute(move |srv| {
        srv.scheduler.set_sprint_mode(false);
        srv.tick_rate.stop_sprint();
        let _ = stx.send(());
    });
    let _ = srx.recv();

    tick_samples_ms.sort_by(f64::total_cmp);
    let rss_mb = read_process_rss_mb(std::process::id()).unwrap_or(0.0);
    let label = if sequential {
        format!("Crowd Sequential | {player_count:>5} pl")
    } else {
        format!("Crowd Reg({tick_threads}t/{compute_threads}c) | {player_count:>5} pl")
    };
    Ok(CrowdedStepResult {
        label,
        join_ms,
        p50_ms: percentile_ms(&tick_samples_ms, 0.50),
        p95_ms: percentile_ms(&tick_samples_ms, 0.95),
        p99_ms: percentile_ms(&tick_samples_ms, 0.99),
        tps: (measure_ticks as f64) / total_secs,
        rss_mb,
        frames_sent: frames_sent.load(Ordering::Relaxed),
    })
}
