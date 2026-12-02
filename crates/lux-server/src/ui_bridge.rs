//! Shared telemetry, structured log ring buffer, Brigadier autocomplete, and control plane
//! powering all `luxd` interfaces (Standard Console, Ratatui TUI, and Windows GPUI-CE GUI).

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use lux_core::chat::{Component, ComponentContents, TranslationArg};
use lux_game::commands::command_source_stack::CommandSourceStack;
use lux_game::runtime::region::{ServerMetrics, ThreadingMode};
use lux_game::runtime::scheduler::RegionSummary;
use lux_game::server::network::connection::TaskQueue;
use lux_nbt::Tag;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, get_current_pid};

use crate::dedicated::dedicated_server_properties::DedicatedServerProperties;
use crate::main_loop::{RunningServer, ServerObserveHandles};

const MAX_LOG_ENTRIES: usize = 4000;
const HISTORY_CAP: usize = 90;

/// Formats a Minecraft chat `Component` into clean plain text without `Debug` syntax.
pub fn component_plain_text(c: &Component) -> String {
    let mut out = match &c.contents {
        ComponentContents::Text(s) => s.clone(),
        ComponentContents::Translatable {
            key,
            fallback,
            args,
        } => format_translatable(key, fallback.as_deref(), args),
        ComponentContents::Keybind(k) => k.clone(),
        ComponentContents::Score { name, objective } => format!("{name}:{objective}"),
        ComponentContents::Selector { selector, .. } => selector.clone(),
        ComponentContents::Nbt { path, .. } => path.clone(),
        ComponentContents::Object { fallback, .. } => fallback
            .as_deref()
            .map(component_plain_text)
            .unwrap_or_default(),
    };
    for sibling in &c.siblings {
        out.push_str(&component_plain_text(sibling));
    }
    out
}

fn format_translation_arg(arg: &TranslationArg) -> String {
    match arg {
        TranslationArg::Str(s) => s.clone(),
        TranslationArg::Bool(b) => b.to_string(),
        TranslationArg::Number(tag) => match tag {
            Tag::Byte(v) => v.to_string(),
            Tag::Short(v) => v.to_string(),
            Tag::Int(v) => v.to_string(),
            Tag::Long(v) => v.to_string(),
            Tag::Float(v) => v.to_string(),
            Tag::Double(v) => v.to_string(),
            other => format!("{other:?}"),
        },
        TranslationArg::Component(inner) => component_plain_text(inner),
    }
}

fn format_translatable(key: &str, fallback: Option<&str>, args: &[TranslationArg]) -> String {
    let template = fallback.unwrap_or(key);
    if args.is_empty() {
        return template.to_string();
    }
    let rendered_args: Vec<String> = args.iter().map(format_translation_arg).collect();
    if !template.contains('%') {
        return format!("{template} ({})", rendered_args.join(", "));
    }
    let mut out = String::with_capacity(template.len() + 32);
    let bytes = template.as_bytes();
    let mut i = 0;
    let mut next_arg = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'%' {
                out.push('%');
                i += 2;
                continue;
            }
            if bytes[i + 1] == b's' {
                if let Some(val) = rendered_args.get(next_arg) {
                    out.push_str(val);
                    next_arg += 1;
                }
                i += 2;
                continue;
            }
            // Positional %1$s .. %9$s
            if i + 3 < bytes.len()
                && bytes[i + 1].is_ascii_digit()
                && bytes[i + 2] == b'$'
                && bytes[i + 3] == b's'
            {
                let idx = usize::from(bytes[i + 1] - b'1');
                if let Some(val) = rendered_args.get(idx) {
                    out.push_str(val);
                }
                i += 4;
                continue;
            }
        }
        let ch = template[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Severity / category of a server log or console entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Console,
}

impl LogLevel {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Trace => "TRCE",
            Self::Debug => "DBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERR ",
            Self::Console => "CMD ",
        }
    }
}

/// One structured log line stored in [`SharedLogBuffer`].
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub seq: u64,
    pub epoch_ms: i64,
    pub time_hms: String,
    pub level: LogLevel,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdoutEcho {
    None,
    Plain,
    Styled,
}

struct LogBufferInner {
    entries: VecDeque<LogEntry>,
    file: Option<File>,
    stdout_echo: StdoutEcho,
    pending_prompt: bool,
}

/// Thread-safe bounded ring buffer + optional `latest.log` sink + optional styled stdout echo.
pub struct SharedLogBuffer {
    inner: Mutex<LogBufferInner>,
    next_seq: AtomicU64,
    version: AtomicU64,
}

impl SharedLogBuffer {
    pub fn new(file: Option<File>, stdout_echo: StdoutEcho) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(LogBufferInner {
                entries: VecDeque::with_capacity(512),
                file,
                stdout_echo,
                pending_prompt: false,
            }),
            next_seq: AtomicU64::new(1),
            version: AtomicU64::new(0),
        })
    }

    pub fn set_stdout_echo(&self, mode: StdoutEcho) {
        if let Ok(mut g) = self.inner.lock() {
            g.stdout_echo = mode;
        }
    }

    pub fn replay_to_styled_stdout_and_enable(&self) {
        if let Ok(mut g) = self.inner.lock() {
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            for entry in &g.entries {
                let _ = writeln!(lock, "{}", format_styled_stdout_line(entry));
            }
            let _ = lock.flush();
            g.stdout_echo = StdoutEcho::Styled;
            g.pending_prompt = true;
        }
    }

    pub fn mark_prompt_visible(&self, visible: bool) {
        if let Ok(mut g) = self.inner.lock() {
            g.pending_prompt = visible;
        }
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    pub fn push(&self, level: LogLevel, target: impl Into<String>, message: impl Into<String>) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let epoch_ms = now.as_millis() as i64;
        let secs = now.as_secs();
        let hh = (secs / 3600) % 24;
        let mm = (secs / 60) % 60;
        let ss = secs % 60;
        let time_hms = format!("{hh:02}:{mm:02}:{ss:02}");
        let target = simplify_target(target.into());
        let message = message.into();
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let entry = LogEntry {
            seq,
            epoch_ms,
            time_hms,
            level,
            target,
            message,
        };

        if let Ok(mut g) = self.inner.lock() {
            if let Some(ref mut f) = g.file {
                let _ = writeln!(
                    f,
                    "[{}] [{} / {}]: {}",
                    entry.time_hms,
                    entry.level.badge().trim(),
                    entry.target,
                    entry.message
                );
            }
            match g.stdout_echo {
                StdoutEcho::None => {}
                StdoutEcho::Plain => {
                    let stdout = std::io::stdout();
                    let mut lock = stdout.lock();
                    let _ = writeln!(
                        lock,
                        "{} {} [{}]: {}",
                        entry.time_hms,
                        entry.level.badge().trim(),
                        entry.target,
                        entry.message
                    );
                }
                StdoutEcho::Styled => {
                    let stdout = std::io::stdout();
                    let mut lock = stdout.lock();
                    if g.pending_prompt {
                        let _ = write!(lock, "\r\x1b[2K");
                    }
                    let line = format_styled_stdout_line(&entry);
                    let _ = writeln!(lock, "{line}");
                    if g.pending_prompt {
                        let _ = write!(lock, "\x1b[38;2;217;119;87m›\x1b[0m ");
                    }
                    let _ = lock.flush();
                }
            }
            if g.entries.len() >= MAX_LOG_ENTRIES {
                g.entries.pop_front();
            }
            g.entries.push_back(entry);
        }
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn snapshot_since(&self, after_seq: u64, out: &mut Vec<LogEntry>) -> u64 {
        let Ok(g) = self.inner.lock() else {
            return after_seq;
        };
        let mut latest = after_seq;
        for e in &g.entries {
            if e.seq > after_seq {
                latest = latest.max(e.seq);
                out.push(e.clone());
            }
        }
        latest
    }

    pub fn snapshot_all(&self) -> Vec<LogEntry> {
        self.inner
            .lock()
            .map(|g| g.entries.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.entries.clear();
        }
        self.version.fetch_add(1, Ordering::Release);
    }
}

fn simplify_target(raw: String) -> String {
    if raw.is_empty() {
        return "server".to_string();
    }
    if let Some(tail) = raw.rsplit("::").next()
        && !tail.is_empty()
    {
        return tail.to_string();
    }
    raw
}

fn format_styled_stdout_line(e: &LogEntry) -> String {
    // Warm Claude-Code palette via ANSI 24-bit colors (no harsh neon).
    let (lvl_color, msg_color) = match e.level {
        LogLevel::Trace => ("\x1b[38;2;110;106;97m", "\x1b[38;2;158;154;144m"),
        LogLevel::Debug => ("\x1b[38;2;123;149;176m", "\x1b[38;2;196;192;182m"),
        LogLevel::Info => ("\x1b[38;2;110;159;117m", "\x1b[38;2;236;234;228m"),
        LogLevel::Warn => ("\x1b[38;2;201;151;79m", "\x1b[38;2;238;223;190m"),
        LogLevel::Error => ("\x1b[38;2;201;104;99m", "\x1b[38;2;242;206;204m"),
        LogLevel::Console => ("\x1b[38;2;217;119;87m", "\x1b[38;2;236;234;228m"),
    };
    format!(
        "\x1b[38;2;110;106;97m{}\x1b[0m {}[{}]\x1b[0m \x1b[38;2;140;135;126m{}\x1b[0m {}{}\x1b[0m",
        e.time_hms,
        lvl_color,
        e.level.badge(),
        e.target,
        msg_color,
        e.message
    )
}

/// Brigadier command autocomplete candidate.
#[derive(Debug, Clone)]
pub struct CommandSuggestion {
    pub text: String,
    pub tooltip: Option<String>,
    pub start: usize,
    pub end: usize,
}

/// Live online player info snapshot for TUI & GUI tables.
#[derive(Debug, Clone)]
pub struct PlayerSnapshot {
    pub name: String,
    pub uuid: String,
    pub entity_id: i32,
    pub ping_ms: i32,
    pub dim: String,
    pub game_mode: String,
    pub health: f32,
    pub level: i32,
    pub pos: [f64; 3],
    pub ip: Option<String>,
}

/// Live rolling telemetry snapshot sampled at ~2–4 Hz.
#[derive(Debug, Clone)]
pub struct ServerTelemetrySnapshot {
    pub uptime_secs: u64,
    pub tps: f64,
    pub target_tps: f32,
    pub mspt: f64,
    pub region_mspt_avg: f64,
    pub region_mspt_last: f64,
    pub online_players: usize,
    pub max_players: i32,
    pub loaded_chunks: usize,
    pub ticketed_chunks: usize,
    pub region_count: usize,
    pub active_regions: usize,
    pub parked_regions: usize,
    pub ticking_regions: usize,
    pub tick_workers: usize,
    pub active_tick_workers: usize,
    pub compute_workers: usize,
    pub active_compute_workers: usize,
    pub compute_completed_jobs: u64,
    pub packets_routed: u64,
    pub packets_per_sec: f64,
    pub region_ticks_total: u64,
    pub region_ticks_per_sec: f64,
    pub cross_region_handoffs: u64,
    pub game_time: i64,
    pub day_time: i64,
    pub frozen: bool,
    pub sprinting: bool,
    pub autosave_enabled: bool,
    pub stopping: bool,
    pub process_rss_mb: f64,
    pub process_cpu_pct: f32,
    pub total_mem_mb: f64,
    pub cpu_cores: usize,
    pub players: Vec<PlayerSnapshot>,
    pub regions: Vec<RegionSummary>,
    pub ops_count: usize,
    pub whitelist_count: usize,
    pub banned_players_count: usize,
    pub banned_ips_count: usize,
    pub whitelist_enabled: bool,
    pub tps_history: Vec<f32>,
    pub mspt_history: Vec<f32>,
    pub ram_history: Vec<f32>,
    pub chunks_history: Vec<f32>,
    pub packets_history: Vec<f32>,
}

struct TelemetryTrackerState {
    last_sample_at: Instant,
    last_coord_ticks: u64,
    last_region_ticks: u64,
    last_region_nanos: u64,
    last_packets: u64,
    ema_tps: f64,
    ema_mspt: f64,
    ema_region_mspt: f64,
    sys: Option<System>,
    pid: Option<sysinfo::Pid>,
    total_mem_mb: f64,
    cpu_cores: usize,
    tps_history: VecDeque<f32>,
    mspt_history: VecDeque<f32>,
    ram_history: VecDeque<f32>,
    chunks_history: VecDeque<f32>,
    packets_history: VecDeque<f32>,
}

impl TelemetryTrackerState {
    fn new() -> Self {
        Self {
            last_sample_at: Instant::now(),
            last_coord_ticks: 0,
            last_region_ticks: 0,
            last_region_nanos: 0,
            last_packets: 0,
            ema_tps: 20.0,
            ema_mspt: 0.5,
            ema_region_mspt: 0.0,
            sys: None,
            pid: get_current_pid().ok(),
            total_mem_mb: 0.0,
            cpu_cores: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4),
            tps_history: VecDeque::with_capacity(HISTORY_CAP),
            mspt_history: VecDeque::with_capacity(HISTORY_CAP),
            ram_history: VecDeque::with_capacity(HISTORY_CAP),
            chunks_history: VecDeque::with_capacity(HISTORY_CAP),
            packets_history: VecDeque::with_capacity(HISTORY_CAP),
        }
    }
}

fn push_hist(q: &mut VecDeque<f32>, val: f32) {
    if q.len() >= HISTORY_CAP {
        q.pop_front();
    }
    q.push_back(val);
}

/// Static server runtime metadata displayed in headers and settings views.
#[derive(Debug, Clone)]
pub struct ServerEndpointsInfo {
    pub bind_addr: SocketAddr,
    pub rcon_addr: Option<SocketAddr>,
    pub query_addr: Option<SocketAddr>,
    pub jsonrpc_addr: Option<SocketAddr>,
    pub tick_workers: usize,
    pub compute_workers: usize,
    pub io_threads: usize,
    pub threading_mode: ThreadingMode,
    pub level_name: String,
    pub level_type: String,
    pub motd: String,
    pub online_mode: bool,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub difficulty: String,
    pub gamemode: String,
    pub compression_threshold: i32,
    pub max_players: i32,
}

/// Unified, thread-safe controller used by Standard Console, TUI, and Windows GPUI-CE GUI.
pub struct ServerController {
    pub info: ServerEndpointsInfo,
    pub tasks: TaskQueue,
    pub stop_flag: Arc<AtomicBool>,
    pub metrics: Arc<ServerMetrics>,
    pub observe: ServerObserveHandles,
    pub logs: Arc<SharedLogBuffer>,
    started_at: Instant,
    tracker: Mutex<TelemetryTrackerState>,
}

impl ServerController {
    pub fn new(
        running: &RunningServer,
        props: &DedicatedServerProperties,
        logs: Arc<SharedLogBuffer>,
    ) -> Arc<Self> {
        let info = ServerEndpointsInfo {
            bind_addr: running.local_addr,
            rcon_addr: running.rcon_addr,
            query_addr: running.query_addr,
            jsonrpc_addr: running.jsonrpc_addr,
            tick_workers: running.tick_workers,
            compute_workers: running.compute_workers,
            io_threads: props.io_threads,
            threading_mode: props.threading_mode,
            level_name: props.level_name.clone(),
            level_type: props.level_type.clone(),
            motd: props.motd.clone(),
            online_mode: props.online_mode,
            view_distance: props.view_distance,
            simulation_distance: props.simulation_distance,
            difficulty: format!("{:?}", props.difficulty),
            gamemode: format!("{:?}", props.gamemode),
            compression_threshold: props.network_compression_threshold,
            max_players: props.max_players,
        };
        Arc::new(Self {
            info,
            tasks: running.tasks.clone(),
            stop_flag: Arc::clone(&running.stop_flag),
            metrics: Arc::clone(&running.metrics),
            observe: running.observe.clone(),
            logs,
            started_at: Instant::now(),
            tracker: Mutex::new(TelemetryTrackerState::new()),
        })
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn is_stopping(&self) -> bool {
        self.stop_flag.load(Ordering::Acquire)
    }

    /// Executes a console command (empty/whitespace ignored), logging both echo and clean replies.
    pub fn execute_command(&self, raw: &str) {
        let cmd = raw.trim().to_string();
        if cmd.is_empty() {
            return;
        }
        self.logs
            .push(LogLevel::Console, "console", format!("> {cmd}"));

        if cmd.eq_ignore_ascii_case("tps")
            || cmd.eq_ignore_ascii_case("threads")
            || cmd.eq_ignore_ascii_case("status")
        {
            let snap = self.sample_telemetry();
            self.logs.push(
                LogLevel::Console,
                "telemetry",
                format!(
                    "TPS {:.1}/{:.0} · MSPT {:.2}ms (region avg {:.2}ms) · Regions {} ({} active, {} parked) · Workers {}t/{}c · Chunks {} ({} ticketed) · Players {}/{} · RAM {:.1} MB",
                    snap.tps,
                    snap.target_tps,
                    snap.mspt,
                    snap.region_mspt_avg,
                    snap.region_count,
                    snap.active_regions,
                    snap.parked_regions,
                    snap.tick_workers,
                    snap.compute_workers,
                    snap.loaded_chunks,
                    snap.ticketed_chunks,
                    snap.online_players,
                    snap.max_players,
                    snap.process_rss_mb,
                ),
            );
            return;
        }

        let logs = Arc::clone(&self.logs);
        let cmd_owned = cmd.clone();
        self.tasks.execute(move |srv| {
            let msgs = srv.execute_console_command(&cmd_owned);
            for m in msgs {
                let text = component_plain_text(&m);
                if !text.is_empty() {
                    logs.push(LogLevel::Console, "console", text);
                }
            }
        });
    }

    /// Runs Brigadier command suggestions synchronously against the read-only `Commands` tree.
    pub fn suggest(&self, raw: &str) -> Vec<CommandSuggestion> {
        let src = CommandSourceStack::for_console(Arc::clone(&self.observe.command_runtime));
        let suggs = self.observe.commands.suggestions(&src, raw);
        let rng = suggs.get_range();
        suggs
            .get_list()
            .iter()
            .take(12)
            .map(|s| CommandSuggestion {
                text: s.get_text().to_string(),
                tooltip: s.get_tooltip().map(|t| t.get_string().to_string()),
                start: rng.get_start(),
                end: rng.get_end(),
            })
            .collect()
    }

    /// Applies a selected suggestion onto the current command input string.
    pub fn apply_suggestion(input: &str, sug: &CommandSuggestion) -> String {
        let start = sug.start.min(input.len());
        let end = sug.end.min(input.len()).max(start);
        let mut out = String::with_capacity(input.len() + sug.text.len() + 1);
        out.push_str(&input[..start]);
        out.push_str(&sug.text);
        if end < input.len() {
            out.push_str(&input[end..]);
        } else {
            out.push(' ');
        }
        out
    }

    pub fn request_stop(&self) {
        self.logs.push(
            LogLevel::Warn,
            "server",
            "Stopping server and flushing worlds...",
        );
        self.stop_flag.store(true, Ordering::Release);
        self.tasks.execute(|srv| srv.halt());
    }

    pub fn save_all(&self) {
        self.execute_command("save-all");
    }

    pub fn reload_datapacks(&self) {
        self.execute_command("reload");
    }

    pub fn toggle_autosave(&self) {
        let currently = self.observe.autosave_enabled.load(Ordering::Acquire);
        self.execute_command(if currently { "save-off" } else { "save-on" });
    }

    pub fn toggle_freeze(&self) {
        let frozen = self.observe.tick_rate.snapshot().frozen;
        self.execute_command(if frozen {
            "tick unfreeze"
        } else {
            "tick freeze"
        });
    }

    pub fn set_tick_rate(&self, rate: f32) {
        self.execute_command(&format!("tick rate {rate:.1}"));
    }

    pub fn kick_player(&self, name: &str, reason: Option<&str>) {
        if let Some(r) = reason {
            self.execute_command(&format!("kick {name} {r}"));
        } else {
            self.execute_command(&format!("kick {name}"));
        }
    }

    pub fn ban_player(&self, name: &str, reason: Option<&str>) {
        if let Some(r) = reason {
            self.execute_command(&format!("ban {name} {r}"));
        } else {
            self.execute_command(&format!("ban {name}"));
        }
    }

    pub fn op_player(&self, name: &str, grant: bool) {
        self.execute_command(&format!("{} {name}", if grant { "op" } else { "deop" }));
    }

    pub fn set_player_gamemode(&self, name: &str, mode: &str) {
        self.execute_command(&format!("gamemode {mode} {name}"));
    }

    pub fn tp_player_spawn(&self, name: &str) {
        self.execute_command(&format!("tp {name} 0 80 0"));
    }

    /// Samples live server & process telemetry (safe to call from UI threads at 2–4 Hz).
    pub fn sample_telemetry(&self) -> ServerTelemetrySnapshot {
        let coord_ticks = self.metrics.coordinator_ticks_total.load(Ordering::Relaxed);
        let coord_nanos = self.metrics.coordinator_tick_nanos.load(Ordering::Relaxed);
        let region_ticks = self.metrics.region_ticks_total.load(Ordering::Relaxed);
        let region_nanos = self.metrics.region_tick_nanos_total.load(Ordering::Relaxed);
        let last_region_nanos = self.metrics.last_tick_nanos.load(Ordering::Relaxed);
        let packets_routed = self.metrics.packets_routed.load(Ordering::Relaxed);
        let handoffs = self.metrics.cross_region_handoffs.load(Ordering::Relaxed);
        let active_tick_workers = self.metrics.active_tick_workers.load(Ordering::Relaxed);

        let tick_state = self.observe.tick_rate.snapshot();
        let loaded_chunks = self.observe.chunk_store.count_ready();
        let ticketed_chunks = self.observe.chunk_store.total_ticketed_chunks();
        let active_compute_workers = self.observe.compute_pool.active_workers();
        let compute_completed_jobs = self.observe.compute_pool.completed_jobs();
        let game_time = self.observe.game_time.load(Ordering::Relaxed);
        let day_time = self.observe.day_time.load(Ordering::Relaxed);
        let autosave_enabled = self.observe.autosave_enabled.load(Ordering::Acquire);
        let regions = self.observe.scheduler.region_summaries();

        let active_regions = regions.iter().filter(|r| !r.parked).count();
        let parked_regions = regions.iter().filter(|r| r.parked).count();
        let ticking_regions = regions.iter().filter(|r| r.ticking_now).count();

        let players_raw = self.observe.entity_dir.all_players();
        let mut players = Vec::with_capacity(players_raw.len());
        for p in &players_raw {
            let (ping_ms, ip) = p
                .conn
                .as_ref()
                .map(|c| {
                    (
                        c.common().latency(),
                        Some(c.remote_address().ip().to_string()),
                    )
                })
                .unwrap_or((0, None));
            let dim = match p.dim_id {
                0 => "overworld",
                1 => "the_nether",
                2 => "the_end",
                _ => "custom",
            }
            .to_string();
            players.push(PlayerSnapshot {
                name: p.name.to_string(),
                uuid: p.uuid.to_string(),
                entity_id: p.entity_id,
                ping_ms,
                dim,
                game_mode: format!("{:?}", p.game_mode),
                health: p.health,
                level: p.experience_level,
                pos: [p.pos.x, p.pos.y, p.pos.z],
                ip,
            });
        }
        players.sort_by(|a, b| a.name.cmp(&b.name));

        let (ops_count, whitelist_count, banned_players_count, banned_ips_count, whitelist_enabled) = {
            let adm = self.observe.admin.read();
            (
                adm.ops.len(),
                adm.whitelist.len(),
                adm.user_bans.len(),
                adm.ip_bans.len(),
                adm.whitelist_enabled,
            )
        };

        let mut st = self.tracker.lock().expect("telemetry tracker lock");
        let dt_secs = st.last_sample_at.elapsed().as_secs_f64();
        let (tps, mspt, region_mspt_avg, pkts_sec, rticks_sec) = if dt_secs >= 0.08 {
            let d_coord = coord_ticks.saturating_sub(st.last_coord_ticks);
            let d_reg = region_ticks.saturating_sub(st.last_region_ticks);
            let d_reg_ns = region_nanos.saturating_sub(st.last_region_nanos);
            let d_pkts = packets_routed.saturating_sub(st.last_packets);

            let max_tps = if tick_state.sprint_ticks_remaining > 0 {
                f64::from(tick_state.tick_rate) * 2.0
            } else {
                f64::from(tick_state.tick_rate)
            };
            let inst_tps = if d_coord > 0 {
                (d_coord as f64 / dt_secs).min(max_tps)
            } else if tick_state.frozen {
                0.0
            } else {
                st.ema_tps.min(max_tps)
            };
            let inst_mspt = coord_nanos as f64 / 1_000_000.0;
            let inst_reg_mspt = if d_reg > 0 {
                (d_reg_ns as f64 / d_reg as f64) / 1_000_000.0
            } else {
                last_region_nanos as f64 / 1_000_000.0
            };

            st.ema_tps = st.ema_tps * 0.55 + inst_tps * 0.45;
            st.ema_mspt = st.ema_mspt * 0.55 + inst_mspt * 0.45;
            st.ema_region_mspt = st.ema_region_mspt * 0.55 + inst_reg_mspt * 0.45;
            st.last_sample_at = Instant::now();
            st.last_coord_ticks = coord_ticks;
            st.last_region_ticks = region_ticks;
            st.last_region_nanos = region_nanos;
            st.last_packets = packets_routed;

            (
                st.ema_tps,
                st.ema_mspt,
                st.ema_region_mspt,
                d_pkts as f64 / dt_secs,
                d_reg as f64 / dt_secs,
            )
        } else {
            (st.ema_tps, st.ema_mspt, st.ema_region_mspt, 0.0, 0.0)
        };

        let (rss_mb, cpu_pct, total_mem_mb, cpu_cores) = {
            if st.sys.is_none()
                && let Ok(mut sys) = System::new()
            {
                sys.refresh_memory();
                st.total_mem_mb = sys.total_memory() as f64 / (1024.0 * 1024.0);
                st.sys = Some(sys);
            }
            let pid = st.pid;
            let cores = st.cpu_cores.max(1) as f32;
            let mut rss = 0.0;
            let mut cpu = 0.0;
            if let (Some(sys), Some(pid)) = (st.sys.as_mut(), pid) {
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&[pid]),
                    false,
                    ProcessRefreshKind::nothing().with_memory().with_cpu(),
                );
                if let Some(proc_info) = sys.process(pid) {
                    rss = proc_info.memory() as f64 / (1024.0 * 1024.0);
                    cpu = (proc_info.cpu_usage() / cores).clamp(0.0, 100.0);
                }
            }
            (rss, cpu, st.total_mem_mb, st.cpu_cores)
        };

        if dt_secs >= 0.08 || st.tps_history.is_empty() {
            push_hist(&mut st.tps_history, tps as f32);
            push_hist(&mut st.mspt_history, mspt.max(region_mspt_avg) as f32);
            push_hist(&mut st.ram_history, rss_mb as f32);
            push_hist(&mut st.chunks_history, loaded_chunks as f32);
            push_hist(&mut st.packets_history, pkts_sec as f32);
        }

        ServerTelemetrySnapshot {
            uptime_secs: self.uptime_secs(),
            tps,
            target_tps: tick_state.tick_rate,
            mspt,
            region_mspt_avg,
            region_mspt_last: last_region_nanos as f64 / 1_000_000.0,
            online_players: players.len(),
            max_players: self.info.max_players,
            loaded_chunks,
            ticketed_chunks,
            region_count: regions.len(),
            active_regions,
            parked_regions,
            ticking_regions,
            tick_workers: self.info.tick_workers,
            active_tick_workers,
            compute_workers: self.info.compute_workers,
            active_compute_workers,
            compute_completed_jobs,
            packets_routed,
            packets_per_sec: pkts_sec,
            region_ticks_total: region_ticks,
            region_ticks_per_sec: rticks_sec,
            cross_region_handoffs: handoffs,
            game_time,
            day_time,
            frozen: tick_state.frozen,
            sprinting: tick_state.sprint_ticks_remaining > 0,
            autosave_enabled,
            stopping: self.is_stopping(),
            process_rss_mb: rss_mb,
            process_cpu_pct: cpu_pct,
            total_mem_mb,
            cpu_cores,
            players,
            regions,
            ops_count,
            whitelist_count,
            banned_players_count,
            banned_ips_count,
            whitelist_enabled,
            tps_history: st.tps_history.iter().copied().collect(),
            mspt_history: st.mspt_history.iter().copied().collect(),
            ram_history: st.ram_history.iter().copied().collect(),
            chunks_history: st.chunks_history.iter().copied().collect(),
            packets_history: st.packets_history.iter().copied().collect(),
        }
    }
}

/// Formats `day_time` ticks (`24000` ticks/day, tick `0` = `06:00`) as `(day_number, "HH:MM")`.
pub fn format_mc_day_time(day_time: i64) -> (i64, String) {
    let day = day_time.div_euclid(24_000) + 1;
    let tod = day_time.rem_euclid(24_000);
    let total_mins = ((tod + 6000).rem_euclid(24_000) * 1440) / 24_000;
    let hh = total_mins / 60;
    let mm = total_mins % 60;
    (day, format!("{hh:02}:{mm:02}"))
}

/// Formats seconds as `HH:MM:SS`.
pub fn format_uptime(secs: u64) -> String {
    let hh = secs / 3600;
    let mm = (secs / 60) % 60;
    let ss = secs % 60;
    format!("{hh:02}:{mm:02}:{ss:02}")
}
