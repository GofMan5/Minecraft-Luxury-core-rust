//! Wild multi-core stress tests and head-to-head benchmarks:
//! - `luxd` Multi-Core (`ThreadingMode::Regional`)
//! - `luxd` Single-Core (`ThreadingMode::Sequential`)
//! - Official Mojang 26.3 Java Server (`server-26.3.jar`)
//!
//! Run in release mode:
//!   cargo build --release -p luxd
//!   cargo run --release -p lux-testkit --example stress_vs_vanilla

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use lux_client::{Bot, BotConfig};
use lux_core::GameType;
use lux_game::commands::command_source_stack::CommandSourceStack;
use lux_testkit::{Scenario, ScenarioConfig};
use tokio::task::JoinSet;
use uuid::Uuid;

const VANILLA_JAR: &str = r"D:\Projects\mc-reference\vanilla\server-26.3.jar";
const VANILLA_GENERATED_DIR: &str = r"D:\Projects\mc-reference\vanilla";

#[derive(Debug, Clone, Copy)]
enum EngineKind {
    LuxRegional {
        tick_threads: usize,
        compute_threads: usize,
        io_threads: usize,
    },
    LuxSequential,
    VanillaJava,
}

impl EngineKind {
    fn label(self) -> String {
        match self {
            Self::LuxRegional {
                tick_threads,
                compute_threads,
                io_threads,
            } => format!("luxd Regional ({tick_threads}t/{compute_threads}c/{io_threads}io)"),
            Self::LuxSequential => "luxd Sequential (1t/0c/2io)".to_string(),
            Self::VanillaJava => "Mojang Vanilla 26.3 (JVM -Xmx2G)".to_string(),
        }
    }
}

struct ServerProc {
    child: Child,
    stdin: Option<ChildStdin>,
    logs: Arc<Mutex<Vec<String>>>,
    addr: SocketAddr,
    work_dir: PathBuf,
}

impl ServerProc {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn memory_mb(&self) -> f64 {
        read_process_rss_mb(self.pid()).unwrap_or(0.0)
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

impl Drop for ServerProc {
    fn drop(&mut self) {
        let _ = self.send_command("stop");
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.work_dir);
    }
}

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
    // target/release/examples/stress_vs_vanilla.exe -> target/release/luxd.exe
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

fn write_common_properties(
    work_dir: &Path,
    port: u16,
    level_type: &str,
    view_distance: i32,
    sim_distance: i32,
    ops_line: &str,
) -> Result<()> {
    fs::create_dir_all(work_dir)?;
    fs::write(work_dir.join("eula.txt"), "eula=true\n")?;
    let mut props = format!(
        "server-ip=127.0.0.1\n\
         server-port={port}\n\
         online-mode=false\n\
         white-list=false\n\
         enforce-whitelist=false\n\
         enforce-secure-profile=false\n\
         level-name=world\n\
         level-seed=424242\n\
         level-type={level_type}\n\
         spawn-protection=0\n\
         max-players=128\n\
         view-distance={view_distance}\n\
         simulation-distance={sim_distance}\n\
         max-tick-time=-1\n\
         network-compression-threshold=256\n"
    );
    if !ops_line.is_empty() {
        props.push_str(ops_line);
    }
    fs::write(work_dir.join("server.properties"), props)?;
    Ok(())
}

async fn spawn_engine(
    kind: EngineKind,
    level_type: &str,
    view_distance: i32,
    sim_distance: i32,
) -> Result<(ServerProc, Duration)> {
    let port = find_free_port()?;
    let work_dir = std::env::temp_dir().join(format!("lux_stress_{}", Uuid::new_v4()));
    let escaped_type = level_type.replace(':', "\\:");
    let ops = match kind {
        EngineKind::VanillaJava => "",
        EngineKind::LuxRegional { .. } | EngineKind::LuxSequential => "",
    };
    write_common_properties(
        &work_dir,
        port,
        &escaped_type,
        view_distance,
        sim_distance,
        ops,
    )?;

    let boot_start = Instant::now();
    let mut cmd = match kind {
        EngineKind::LuxRegional {
            tick_threads,
            compute_threads,
            io_threads,
        } => {
            let luxd = find_luxd_release_exe();
            let mut c = Command::new(luxd);
            c.env("LUX_VANILLA_DIR", VANILLA_GENERATED_DIR)
                .arg("run")
                .arg("--dir")
                .arg(&work_dir)
                .arg("--port")
                .arg(port.to_string())
                .arg("--offline")
                .arg("--agree-eula")
                .arg("--tick-threads")
                .arg(tick_threads.to_string())
                .arg("--compute-threads")
                .arg(compute_threads.to_string())
                .arg("--io-threads")
                .arg(io_threads.to_string())
                .arg("--nogui");
            c
        }
        EngineKind::LuxSequential => {
            let luxd = find_luxd_release_exe();
            let mut c = Command::new(luxd);
            c.env("LUX_VANILLA_DIR", VANILLA_GENERATED_DIR)
                .arg("run")
                .arg("--dir")
                .arg(&work_dir)
                .arg("--port")
                .arg(port.to_string())
                .arg("--offline")
                .arg("--sequential")
                .arg("--agree-eula")
                .arg("--tick-threads")
                .arg("1")
                .arg("--compute-threads")
                .arg("0")
                .arg("--io-threads")
                .arg("2")
                .arg("--nogui");
            c
        }
        EngineKind::VanillaJava => {
            let mut c = Command::new("java");
            c.arg("-Xms512M")
                .arg("-Xmx2G")
                .arg("-jar")
                .arg(VANILLA_JAR)
                .arg("nogui")
                .current_dir(&work_dir);
            c
        }
    };

    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawn {}", kind.label()))?;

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
    let need_done_log = matches!(kind, EngineKind::VanillaJava);
    while boot_start.elapsed() < Duration::from_secs(90) {
        if let Some(status) = child.try_wait()? {
            let tail = logs.lock().map(|g| g.join("\n")).unwrap_or_default();
            bail!("{} exited early ({status}):\n{tail}", kind.label());
        }
        if need_done_log {
            let done = logs
                .lock()
                .map(|g| g.iter().any(|l| l.contains("Done (")))
                .unwrap_or(false);
            if !done {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        }
        if TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok()
            && Bot::status(addr, "127.0.0.1", port).await.is_ok()
        {
            let boot_time = boot_start.elapsed();
            return Ok((
                ServerProc {
                    child,
                    stdin,
                    logs,
                    addr,
                    work_dir,
                },
                boot_time,
            ));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    let tail = logs.lock().map(|g| g.join("\n")).unwrap_or_default();
    bail!(
        "{} failed to open port {port} within 90s:\n{tail}",
        kind.label()
    );
}

fn percentile_ms(sorted_ms: &[f64], p: f64) -> f64 {
    if sorted_ms.is_empty() {
        return 0.0;
    }
    let idx = ((sorted_ms.len() as f64 - 1.0) * p).round() as usize;
    sorted_ms[idx.min(sorted_ms.len() - 1)]
}

#[derive(Debug, Clone)]
struct StampedeResult {
    engine: String,
    boot_ms: f64,
    idle_ram_mb: f64,
    peak_ram_mb: f64,
    joined_count: usize,
    total_join_ms: f64,
    p50_join_ms: f64,
    p95_join_ms: f64,
    total_chunks_delivered: usize,
    chunks_per_sec: f64,
    active_after_storm: usize,
}

async fn run_bot_stampede(kind: EngineKind, bot_count: usize) -> Result<StampedeResult> {
    let is_vanilla = matches!(kind, EngineKind::VanillaJava);
    let (mut proc_h, boot_dur) = spawn_engine(kind, "minecraft:flat", 6, 6).await?;
    let boot_ms = boot_dur.as_secs_f64() * 1000.0;

    let idle_ram_mb = proc_h.memory_mb();

    let mut join_set = JoinSet::new();
    let stampede_start = Instant::now();

    for i in 0..bot_count {
        let addr = proc_h.addr;
        join_set.spawn(async move {
            let name = format!("Stress{i:02}");
            let mut cfg = BotConfig::offline(&name);
            cfg.port = addr.port();
            cfg.connect_timeout = Duration::from_secs(30);
            cfg.allow_vanilla_recipes = is_vanilla;
            cfg.behaviour.desired_chunks_per_tick = 16.0;
            let t0 = Instant::now();
            let mut bot = Bot::join(addr, cfg).await?;
            bot.pump_until(Duration::from_secs(30), |w| {
                w.start_waiting_chunks_seen && w.player_loaded_sent && w.chunks.len() >= 9
            })
            .await?;
            let join_ms = t0.elapsed().as_secs_f64() * 1000.0;
            Ok::<(usize, Bot, f64), anyhow::Error>((i, bot, join_ms))
        });
    }

    let mut bots: Vec<(usize, Bot)> = Vec::with_capacity(bot_count);
    let mut latencies_ms = Vec::with_capacity(bot_count);
    let mut err_logged = 0usize;
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok(Ok((idx, bot, ms))) => {
                latencies_ms.push(ms);
                bots.push((idx, bot));
            }
            Ok(Err(e)) => {
                if err_logged < 3 {
                    eprintln!("[{}] bot join error: {e:#}", kind.label());
                    err_logged += 1;
                }
            }
            Err(e) => {
                eprintln!("[{}] task panic: {e}", kind.label());
            }
        }
    }
    let total_join_dur = stampede_start.elapsed();
    latencies_ms.sort_by(f64::total_cmp);

    // Promote & fan bots across a 4x4 grid of 256-block regions
    bots.sort_by_key(|(idx, _)| *idx);
    let mut expected_coords = Vec::with_capacity(bots.len());
    for (idx, _) in &bots {
        let rx = (*idx as i32 % 4) - 1;
        let rz = (*idx as i32 / 4 % 4) - 1;
        let x = rx * 256 + 4 + (*idx as i32 % 8);
        let z = rz * 256 + 4 + ((*idx as i32 / 8) % 8);
        proc_h.send_command(&format!("tp Stress{idx:02} {x}.5 -60 {z}.5"))?;
        expected_coords.push((f64::from(x) + 0.5, f64::from(z) + 0.5));
    }

    // Pump + move all connected bots across borders and send burst chat concurrently
    let storm_start = Instant::now();
    let mut storm_set = JoinSet::new();
    for ((idx, mut bot), (tx, tz)) in bots.into_iter().zip(expected_coords) {
        storm_set.spawn(async move {
            let _ = bot
                .pump_until(Duration::from_secs(8), |w| {
                    (w.position[0] - tx).abs() < 4.0 && (w.position[2] - tz).abs() < 4.0
                })
                .await;
            let base = bot.world.position;
            let mut ok = true;
            for step in 0..8 {
                let target = [
                    base[0] + (step as f64) * 1.2,
                    base[1],
                    base[2] + (step as f64) * 1.2,
                ];
                if bot.move_to(target, true).await.is_err() {
                    ok = false;
                    break;
                }
                if step == 3 && idx % 4 == 0 {
                    let _ = bot.send_chat(&format!("storm-{idx}")).await;
                }
                if bot.pump_for(Duration::from_millis(75)).await.is_err() {
                    ok = false;
                    break;
                }
            }
            let chunks = bot.world.total_chunks_received;
            let dc = bot.world.disconnected.clone();
            let alive = ok && dc.is_none();
            if !alive {
                eprintln!(
                    "[storm drop] idx={idx} ok={ok} dc={dc:?} pos={:?} target=({tx},{tz})",
                    bot.world.position
                );
            }
            bot.disconnect().await;
            (alive, chunks)
        });
    }

    let mut active_after_storm = 0usize;
    let mut total_chunks_delivered = 0usize;
    while let Some(res) = storm_set.join_next().await {
        if let Ok((alive, chunks)) = res {
            if alive {
                active_after_storm += 1;
            }
            total_chunks_delivered += chunks;
        }
    }
    let peak_ram_mb = proc_h.memory_mb().max(idle_ram_mb);
    let total_elapsed = (total_join_dur + storm_start.elapsed()).as_secs_f64();

    Ok(StampedeResult {
        engine: kind.label(),
        boot_ms,
        idle_ram_mb,
        peak_ram_mb,
        joined_count: latencies_ms.len(),
        total_join_ms: total_join_dur.as_secs_f64() * 1000.0,
        p50_join_ms: percentile_ms(&latencies_ms, 0.50),
        p95_join_ms: percentile_ms(&latencies_ms, 0.95),
        total_chunks_delivered,
        chunks_per_sec: total_chunks_delivered as f64 / total_elapsed.max(0.001),
        active_after_storm,
    })
}

#[derive(Debug, Clone)]
struct WorldgenStormResult {
    engine: String,
    boot_ms: f64,
    total_ms: f64,
    total_chunks: usize,
    chunks_per_sec: f64,
    peak_ram_mb: f64,
}

async fn run_noise_worldgen_storm(kind: EngineKind) -> Result<WorldgenStormResult> {
    let is_vanilla = matches!(kind, EngineKind::VanillaJava);
    let (mut proc_h, boot_dur) = spawn_engine(kind, "minecraft:normal", 6, 6).await?;
    let boot_ms = boot_dur.as_secs_f64() * 1000.0;

    let explorer_count = 16usize;
    let mut explorers = Vec::with_capacity(explorer_count);
    for i in 0..explorer_count {
        let mut cfg = BotConfig::offline(&format!("Geo{i:02}"));
        cfg.port = proc_h.addr.port();
        cfg.connect_timeout = Duration::from_secs(30);
        cfg.allow_vanilla_recipes = is_vanilla;
        cfg.behaviour.desired_chunks_per_tick = 16.0;
        let mut bot = Bot::join(proc_h.addr, cfg).await?;
        bot.pump_until(Duration::from_secs(30), |w| {
            w.start_waiting_chunks_seen && w.player_loaded_sent
        })
        .await?;
        explorers.push(bot);
    }

    // 4 waves x 16 bots spread into fresh noise-worldgen regions (512 blocks apart each wave!)
    let storm_t0 = Instant::now();
    for wave in 0..4i32 {
        for i in 0..explorer_count {
            let angle_i = i as i32;
            let dx = ((angle_i % 4) - 2) * 512 + wave * 384;
            let dz = ((angle_i / 4) - 2) * 512 - wave * 384;
            proc_h.send_command(&format!("tp Geo{i:02} {dx} 110 {dz}"))?;
        }
        let mut wave_set = JoinSet::new();
        for mut bot in explorers {
            wave_set.spawn(async move {
                let prev = bot.world.total_chunks_received;
                let _ = bot
                    .pump_until(Duration::from_secs(20), |w| {
                        w.total_chunks_received >= prev + 49
                    })
                    .await;
                let _ = bot.pump_for(Duration::from_millis(300)).await;
                bot
            });
        }
        explorers = Vec::with_capacity(explorer_count);
        while let Some(res) = wave_set.join_next().await {
            if let Ok(b) = res {
                explorers.push(b);
            }
        }
    }
    let total_ms = storm_t0.elapsed().as_secs_f64() * 1000.0;
    let peak_ram_mb = proc_h.memory_mb();
    let total_chunks: usize = explorers
        .iter()
        .map(|b| b.world.total_chunks_received)
        .sum();
    for b in explorers {
        b.disconnect().await;
    }

    Ok(WorldgenStormResult {
        engine: kind.label(),
        boot_ms,
        total_ms,
        total_chunks,
        chunks_per_sec: total_chunks as f64 / (total_ms / 1000.0).max(0.001),
        peak_ram_mb,
    })
}

#[derive(Debug, Clone)]
struct SimSprintResult {
    label: String,
    elapsed_ms: f64,
    tps: f64,
    mspt: f64,
    ram_mb: f64,
}

async fn run_vanilla_sim_sprint(mob_count: usize, sprint_ticks: i32) -> Result<SimSprintResult> {
    let (mut proc_h, _) = spawn_engine(EngineKind::VanillaJava, "minecraft:flat", 6, 6).await?;
    let mut cfg = BotConfig::offline("BenchAnchor");
    cfg.port = proc_h.addr.port();
    cfg.allow_vanilla_recipes = true;
    cfg.connect_timeout = Duration::from_secs(30);
    let mut bot = Bot::join(proc_h.addr, cfg).await?;
    bot.pump_until(Duration::from_secs(20), |w| w.chunks.len() >= 25)
        .await?;

    // Build active mobs across 4 quadrants around spawn
    let mut mobs_per_type = mob_count / 4;
    if mobs_per_type == 0 {
        mobs_per_type = 1;
    }
    let offsets = [(-32, -32), (32, -32), (-32, 32), (32, 32)];
    for (q_idx, &(ox, oz)) in offsets.iter().enumerate() {
        for m in 0..mobs_per_type {
            let x = ox + ((m % 8) as i32) * 2;
            let z = oz + ((m / 8) as i32) * 2;
            let species = match (q_idx + m) % 4 {
                0 => "minecraft:zombie",
                1 => "minecraft:skeleton",
                2 => "minecraft:creeper",
                _ => "minecraft:sheep",
            };
            proc_h.send_command(&format!("summon {species} {x} -60 {z}"))?;
        }
    }
    bot.pump_for(Duration::from_millis(800)).await?;
    proc_h.send_command(&format!("tick sprint {sprint_ticks}"))?;

    let t0 = Instant::now();
    let mut sprint_tps = 0.0f64;
    let mut sprint_mspt = 0.0f64;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        let _ = bot.pump_for(Duration::from_millis(50)).await;
        for line in proc_h.recent_lines() {
            if line.contains("Sprint completed") || line.contains("ticks per second") {
                // Example Vanilla stdout:
                // "Sprint completed with 1524 ticks per second, or 0.65 ms per tick"
                if let Some(tps_val) = parse_number_before(&line, " ticks per second") {
                    sprint_tps = tps_val;
                }
                if let Some(mspt_val) = parse_number_before(&line, " ms per tick") {
                    sprint_mspt = mspt_val;
                }
            }
        }
        if sprint_tps > 0.0 || sprint_mspt > 0.0 {
            break;
        }
    }
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let ram_mb = proc_h.memory_mb();
    bot.disconnect().await;
    Ok(SimSprintResult {
        label: EngineKind::VanillaJava.label(),
        elapsed_ms,
        tps: sprint_tps,
        mspt: sprint_mspt,
        ram_mb,
    })
}

fn parse_number_before(line: &str, marker: &str) -> Option<f64> {
    let idx = line.find(marker)?;
    let prefix = &line[..idx];
    let token = prefix.split_whitespace().last()?;
    token.replace(',', ".").parse::<f64>().ok()
}

fn run_lux_multicore_scaling(
    tick_threads: usize,
    compute_threads: usize,
    sequential: bool,
    regions_side: i32,
    mobs_per_region: usize,
    sprint_ticks: i64,
) -> Result<SimSprintResult> {
    let mut cfg = if sequential {
        ScenarioConfig::sequential()
    } else {
        ScenarioConfig::regional(tick_threads, compute_threads)
    };
    cfg.pack_dir = Some(Path::new(VANILLA_GENERATED_DIR).join("generated"));
    cfg.server.gamemode = GameType::Survival;
    cfg.server.view_distance = 4;
    let sc = Scenario::start(cfg)?;

    let rt_handle = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    let mut anchors = Vec::new();
    let half = regions_side / 2;
    let total_regions = (regions_side * regions_side) as usize;
    let total_mobs = total_regions * mobs_per_region;

    rt_handle.block_on(async {
        for rz in -half..(-half + regions_side) {
            for rx in -half..(-half + regions_side) {
                let bot_name = format!("Reg_{rx}_{rz}");
                let mut bot = sc.join_ready_bot(&bot_name).await.unwrap();
                let wx = rx * 256 + 128;
                let wz = rz * 256 + 128;
                let tp_cmd = format!("tp {bot_name} {wx}.5 -60 {wz}.5");
                sc.tasks.execute(move |srv| {
                    let src = CommandSourceStack::for_console(srv.command_runtime_arc())
                        .with_suppressed_output();
                    srv.commands.perform_command(src.clone(), &tp_cmd);
                });
                let _ = bot.pump_for(Duration::from_millis(80)).await;
                anchors.push((bot, wx, wz));
            }
        }
    });

    // Populate AI mobs + running redstone + flowing water inside EVERY spatial region
    sc.tasks.execute(move |srv| {
        let rt = srv.command_runtime_arc();
        let src = CommandSourceStack::for_console(Arc::clone(&rt)).with_suppressed_output();
        for rz in -half..(-half + regions_side) {
            for rx in -half..(-half + regions_side) {
                let wx = rx * 256 + 128;
                let wz = rz * 256 + 128;
                for m in 0..mobs_per_region {
                    let sx = wx + ((m % 10) as i32) * 2 - 10;
                    let sz = wz + ((m / 10) as i32) * 2 - 10;
                    let species = match m % 4 {
                        0 => "minecraft:zombie",
                        1 => "minecraft:skeleton",
                        2 => "minecraft:creeper",
                        _ => "minecraft:sheep",
                    };
                    srv.commands
                        .perform_command(src.clone(), &format!("summon {species} {sx} -60 {sz}"));
                }
                // Place water + redstone + pistons in each region
                for cmd in [
                    format!("setblock {} -60 {} minecraft:water", wx + 20, wz),
                    format!("setblock {} -60 {} minecraft:redstone_block", wx + 24, wz),
                    format!("setblock {} -60 {} minecraft:repeater", wx + 25, wz),
                    format!("setblock {} -60 {} minecraft:sticky_piston", wx + 26, wz),
                ] {
                    srv.commands.perform_command(src.clone(), &cmd);
                }
            }
        }
    });

    // Let entities register into their respective RegionWorlds
    for _ in 0..50 {
        let (tx, rx) = std::sync::mpsc::channel();
        sc.tasks.execute(move |srv| {
            let cnt = srv.entity_dir.all_sorted().len();
            let reg_cnt = srv.scheduler.region_count();
            let _ = tx.send((cnt, reg_cnt));
        });
        let (cnt, reg_cnt) = rx.recv()?;
        if cnt >= total_mobs + total_regions && reg_cnt >= total_regions {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let target_reg_ticks = (total_regions as u64) * (sprint_ticks as u64);
    let (start_tx, start_rx) = std::sync::mpsc::channel();
    sc.tasks.execute(move |srv| {
        let base_reg_ticks = srv.metrics.region_ticks_total.load(Ordering::Relaxed);
        if sequential {
            srv.tick_rate.request_sprint(sprint_ticks);
        } else {
            srv.scheduler.set_sprint_mode(true);
        }
        let _ = start_tx.send(base_reg_ticks);
    });
    let base_reg_ticks = start_rx.recv()?;

    let bench_start = Instant::now();
    let executed_reg_ticks = loop {
        let cur_reg_ticks = sc.metrics.region_ticks_total.load(Ordering::Relaxed);
        let delta = cur_reg_ticks.saturating_sub(base_reg_ticks);
        if delta >= target_reg_ticks || bench_start.elapsed() > Duration::from_secs(45) {
            break delta;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let elapsed = bench_start.elapsed();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel();
    sc.tasks.execute(move |srv| {
        srv.scheduler.set_sprint_mode(false);
        srv.tick_rate.stop_sprint();
        let _ = stop_tx.send(());
    });
    let _ = stop_rx.recv();
    let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
    let world_ticks_done = executed_reg_ticks as f64 / total_regions as f64;
    let tps = world_ticks_done / elapsed.as_secs_f64().max(0.0001);
    let mspt = elapsed_ms / world_ticks_done.max(1.0);

    rt_handle.block_on(async {
        for (b, _, _) in anchors {
            b.disconnect().await;
        }
    });

    let label = if sequential {
        format!("Sequential (1t) | {total_regions} reg, {total_mobs} AI mobs")
    } else {
        format!(
            "Regional ({tick_threads}t/{compute_threads}c) | {total_regions} reg, {total_mobs} AI mobs"
        )
    };
    Ok(SimSprintResult {
        label,
        elapsed_ms,
        tps,
        mspt,
        ram_mb: read_process_rss_mb(std::process::id()).unwrap_or(0.0),
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    let only_scaling = std::env::args().any(|a| a == "--only-scaling");
    assert!(
        Path::new(VANILLA_JAR).is_file(),
        "Missing Mojang 26.3 jar at {VANILLA_JAR}"
    );
    let luxd_exe = find_luxd_release_exe();
    assert!(
        luxd_exe.is_file(),
        "Build `cargo build --release -p luxd` first (not found: {})",
        luxd_exe.display()
    );

    println!("=========================================================================");
    println!(" LUXURY CORE 26.3 vs SEQUENTIAL vs MOJANG VANILLA 26.3 — STRESS SUITE");
    println!("=========================================================================");

    let engines = [
        EngineKind::LuxRegional {
            tick_threads: 12,
            compute_threads: 6,
            io_threads: 4,
        },
        EngineKind::LuxSequential,
        EngineKind::VanillaJava,
    ];

    let mut stampede_rows = Vec::new();
    let mut worldgen_rows = Vec::new();
    let mut van_sim = SimSprintResult {
        label: EngineKind::VanillaJava.label(),
        elapsed_ms: 0.0,
        tps: 0.0,
        mspt: 0.0,
        ram_mb: 0.0,
    };

    if !only_scaling {
        // 1. 32-Bot Simultaneous Join + Cross-Region Stampede
        println!("\n[1/5] 32-Bot Simultaneous Join + Cross-Region Stampede (view=6, flat)...");
        for eng in engines {
            let res = run_bot_stampede(eng, 32).await?;
            println!(
                "  -> {:36} | boot {:7.1}ms | ram {:6.1}->{:6.1}MB | join {}/32 in {:7.1}ms (p50 {:5.1}ms, p95 {:6.1}ms) | {:5} chunks ({:7.1}/s) | alive {}/32",
                res.engine,
                res.boot_ms,
                res.idle_ram_mb,
                res.peak_ram_mb,
                res.joined_count,
                res.total_join_ms,
                res.p50_join_ms,
                res.p95_join_ms,
                res.total_chunks_delivered,
                res.chunks_per_sec,
                res.active_after_storm,
            );
        }

        // 2. Wild 64-Bot Simultaneous Join + Cross-Region Storm
        println!("\n[2/5] 64-Bot Simultaneous Join + Cross-Region Stampede (view=6, flat)...");
        for eng in engines {
            let res = run_bot_stampede(eng, 64).await?;
            println!(
                "  -> {:36} | boot {:7.1}ms | ram {:6.1}->{:6.1}MB | join {}/64 in {:7.1}ms (p50 {:5.1}ms, p95 {:6.1}ms) | {:5} chunks ({:7.1}/s) | alive {}/64",
                res.engine,
                res.boot_ms,
                res.idle_ram_mb,
                res.peak_ram_mb,
                res.joined_count,
                res.total_join_ms,
                res.p50_join_ms,
                res.p95_join_ms,
                res.total_chunks_delivered,
                res.chunks_per_sec,
                res.active_after_storm,
            );
            stampede_rows.push(res);
        }

        // 3. Wild 16-Bot Diverging Noise Worldgen Storm
        println!(
            "\n[3/5] 16-Bot Diverging Noise Worldgen Storm (minecraft:normal, 4 waves x 512 blk)..."
        );
        for eng in engines {
            let res = run_noise_worldgen_storm(eng).await?;
            println!(
                "  -> {:36} | boot {:7.1}ms | storm {:7.1}ms | {:5} chunks ({:7.1}/s) | ram {:6.1}MB",
                res.engine,
                res.boot_ms,
                res.total_ms,
                res.total_chunks,
                res.chunks_per_sec,
                res.peak_ram_mb,
            );
            worldgen_rows.push(res);
        }

        // 4. Vanilla 26.3 Simulation Sprint: 600 AI Mobs
        println!(
            "\n[4/5] 600 AI Mobs Simulation Sprint (200 ticks uncapped): Vanilla vs Sequential vs Regional..."
        );
        van_sim = run_vanilla_sim_sprint(600, 200).await?;
        println!(
            "  -> {:46} | {:7.1}ms wall | {:7.1} TPS | {:6.3} mspt | ram {:6.1}MB",
            van_sim.label, van_sim.elapsed_ms, van_sim.tps, van_sim.mspt, van_sim.ram_mb
        );
    }

    // 5. Multi-Core RegionScheduler Scaling Matrix: 9 Regions x 120 Mobs = 1,080 AI Mobs + Redstone + Water
    println!(
        "\n[5/5] Multi-Core Scaling Matrix (9 Regions x 120 Mobs = 1,080 AI Mobs, 200 ticks/region)..."
    );
    let seq_scale =
        tokio::task::spawn_blocking(|| run_lux_multicore_scaling(1, 0, true, 3, 120, 200))
            .await??;
    println!(
        "  -> {:50} | {:7.1}ms | {:8.1} TPS | {:6.3} mspt",
        seq_scale.label, seq_scale.elapsed_ms, seq_scale.tps, seq_scale.mspt
    );
    for threads in [2usize, 4, 8, 12] {
        let reg_scale = tokio::task::spawn_blocking(move || {
            run_lux_multicore_scaling(threads, (threads / 2).max(2), false, 3, 120, 200)
        })
        .await??;
        let speedup = reg_scale.tps / seq_scale.tps.max(0.01);
        println!(
            "  -> {:50} | {:7.1}ms | {:8.1} TPS | {:6.3} mspt ({speedup:.2}x vs 1-core)",
            reg_scale.label, reg_scale.elapsed_ms, reg_scale.tps, reg_scale.mspt
        );
    }

    // Also run direct 600-mob sprint for Regional vs Sequential to compare cleanly against Vanilla 600-mob sprint
    let seq_600 =
        tokio::task::spawn_blocking(|| run_lux_multicore_scaling(1, 0, true, 2, 150, 200))
            .await??;
    let reg_600 =
        tokio::task::spawn_blocking(|| run_lux_multicore_scaling(12, 6, false, 2, 150, 200))
            .await??;
    println!("\n=== 600 AI Mobs Direct Parity Sprint (200 ticks) ===");
    println!(
        "  Vanilla 26.3 : {:8.1} TPS | {:6.3} mspt | {:6.1} MB",
        van_sim.tps, van_sim.mspt, van_sim.ram_mb
    );
    println!(
        "  luxd 1-Core  : {:8.1} TPS | {:6.3} mspt",
        seq_600.tps, seq_600.mspt
    );
    println!(
        "  luxd 12-Core : {:8.1} TPS | {:6.3} mspt",
        reg_600.tps, reg_600.mspt
    );

    let _ = stampede_rows.len() + worldgen_rows.len();
    Ok(())
}
