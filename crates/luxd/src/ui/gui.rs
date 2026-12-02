//! Mode 3: Native Windows GPUI-CE Desktop Control Center (`--gui`).
//! Refined warm charcoal & parchment aesthetic inspired by Claude Desktop / Claude Code:
//! custom Windows 11-compatible integrated titlebar, live telemetry charts, virtualized
//! console with Brigadier autocomplete, player inspector, 2D spatial region map, and
//! graceful world-flushing shutdown.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use gpui::{
    Animation, AnimationExt, App, Bounds, ClipboardItem, Context, Div, ElementId, Entity,
    Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, PaintQuad, ParentElement,
    PathBuilder, Pixels, Point, QuitMode, Render, Rgba, ScrollStrategy, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, TextAlign, TextRun, TitlebarOptions,
    UniformListScrollHandle, Window, WindowBounds, WindowControlArea, WindowOptions, canvas, div,
    font, millis, point, prelude::*, pulsating_between, px, relative, rgb_to_hsla, size,
    uniform_list,
};
use gpui_ce_elements::editable_text::{
    EditableTextState, StringStorage, TextChanged,
    actions::{DEFAULT_INPUT_CONTEXT, Enter, NavDown, NavUp, Tab, default_bindings},
    text_input,
};
use lux_server::ThreadingMode;
use lux_server::main_loop::RunningServer;
use lux_server::ui_bridge::{
    CommandSuggestion, LogEntry, LogLevel, PlayerSnapshot, ServerController,
    ServerTelemetrySnapshot, format_mc_day_time, format_uptime,
};

use super::theme::{ThemePalette, gpui_rgb, gpui_rgba};

const MAX_LOCAL_LOGS: usize = 4000;
const MAX_CMD_HISTORY: usize = 200;
const MAX_SUGGESTIONS_SHOWN: usize = 8;
const RECENT_LOG_PREVIEW_COUNT: usize = 10;
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);
const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(60);
const COPY_FEEDBACK_DURATION: Duration = Duration::from_secs(2);
const STOP_CONFIRM_TIMEOUT: Duration = Duration::from_secs(5);
const BAN_CONFIRM_TIMEOUT: Duration = Duration::from_secs(5);

const MONO_FONT_CANDIDATES: [&str; 6] = [
    "Cascadia Mono",
    "Cascadia Code",
    "JetBrains Mono",
    "Consolas",
    "Lilex",
    "Courier New",
];

const UI_FONT_CANDIDATES: [&str; 4] = ["Segoe UI Variable", "Segoe UI", "Inter", "Arial"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuiTab {
    Overview,
    Console,
    Players,
    Regions,
    Settings,
}

impl GuiTab {
    const ALL: [Self; 5] = [
        Self::Overview,
        Self::Console,
        Self::Players,
        Self::Regions,
        Self::Settings,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Console => "Console",
            Self::Players => "Players",
            Self::Regions => "Regions & Engine",
            Self::Settings => "Settings",
        }
    }

    const fn glyph(self) -> &'static str {
        match self {
            Self::Overview => "◆",
            Self::Console => "›",
            Self::Players => "●",
            Self::Regions => "□",
            Self::Settings => "○",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogFilter {
    All,
    InfoPlus,
    WarnPlus,
    Cmd,
}

impl LogFilter {
    const ALL_FILTERS: [Self; 4] = [Self::All, Self::InfoPlus, Self::WarnPlus, Self::Cmd];

    const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::InfoPlus => "Info+",
            Self::WarnPlus => "Warn+",
            Self::Cmd => "Cmd",
        }
    }

    const fn matches(self, level: LogLevel) -> bool {
        match self {
            Self::All => true,
            Self::InfoPlus => matches!(
                level,
                LogLevel::Info | LogLevel::Warn | LogLevel::Error | LogLevel::Console
            ),
            Self::WarnPlus => matches!(level, LogLevel::Warn | LogLevel::Error),
            Self::Cmd => matches!(level, LogLevel::Console),
        }
    }
}

/// Pre-converted GPUI colors derived strictly from [`ThemePalette`].
#[derive(Clone, Copy)]
struct GuiColors {
    palette: ThemePalette,
    bg_canvas: Rgba,
    bg_sidebar: Rgba,
    bg_surface: Rgba,
    bg_elevated: Rgba,
    bg_hover: Rgba,
    bg_selected: Rgba,
    border_subtle: Rgba,
    border_strong: Rgba,
    text_primary: Rgba,
    text_secondary: Rgba,
    text_muted: Rgba,
    accent: Rgba,
    accent_hover: Rgba,
    accent_on_fill: Rgba,
    success: Rgba,
    warning: Rgba,
    danger: Rgba,
    info: Rgba,
    text_primary_hsla: Hsla,
    text_muted_hsla: Hsla,
    accent_hsla: Hsla,
    selection_hsla: Hsla,
}

impl GuiColors {
    fn from_palette(p: ThemePalette) -> Self {
        let accent = gpui_rgb(p.accent);
        let text_primary = gpui_rgb(p.text_primary);
        let text_muted = gpui_rgb(p.text_muted);
        Self {
            palette: p,
            bg_canvas: gpui_rgb(p.bg_canvas),
            bg_sidebar: gpui_rgb(p.bg_sidebar),
            bg_surface: gpui_rgb(p.bg_surface),
            bg_elevated: gpui_rgb(p.bg_elevated),
            bg_hover: gpui_rgb(p.bg_hover),
            bg_selected: gpui_rgb(p.bg_selected),
            border_subtle: gpui_rgb(p.border_subtle),
            border_strong: gpui_rgb(p.border_strong),
            text_primary,
            text_secondary: gpui_rgb(p.text_secondary),
            text_muted,
            accent,
            accent_hover: gpui_rgb(p.accent_hover),
            accent_on_fill: gpui_rgb(p.accent_on_fill),
            success: gpui_rgb(p.success),
            warning: gpui_rgb(p.warning),
            danger: gpui_rgb(p.danger),
            info: gpui_rgb(p.info),
            text_primary_hsla: rgb_to_hsla(text_primary),
            text_muted_hsla: rgb_to_hsla(text_muted),
            accent_hsla: rgb_to_hsla(accent),
            selection_hsla: rgb_to_hsla(gpui_rgba(p.accent, if p.is_dark { 0x48 } else { 0x34 })),
        }
    }

    fn tint(hex: u32, alpha: u8) -> Rgba {
        gpui_rgba(hex, alpha)
    }

    fn tps_hex(&self, tps: f64, frozen: bool) -> u32 {
        if frozen {
            self.palette.info
        } else if tps >= 19.0 {
            self.palette.success
        } else if tps >= 15.0 {
            self.palette.warning
        } else {
            self.palette.danger
        }
    }

    fn mspt_hex(&self, mspt: f64) -> u32 {
        if mspt <= 20.0 {
            self.palette.success
        } else if mspt <= 45.0 {
            self.palette.warning
        } else {
            self.palette.danger
        }
    }

    fn ping_hex(&self, ping_ms: i32) -> u32 {
        if ping_ms < 80 {
            self.palette.success
        } else if ping_ms < 180 {
            self.palette.warning
        } else {
            self.palette.danger
        }
    }

    fn level_hex(&self, level: LogLevel) -> u32 {
        match level {
            LogLevel::Trace => self.palette.text_muted,
            LogLevel::Debug => self.palette.info,
            LogLevel::Info => self.palette.success,
            LogLevel::Warn => self.palette.warning,
            LogLevel::Error => self.palette.danger,
            LogLevel::Console => self.palette.accent,
        }
    }
}

const SHUTDOWN_MIN_OVERLAY_VISIBLE: Duration = Duration::from_millis(280);

/// Coordinates graceful server stop + world flush across window close, UI Stop, and `stop` CLI command.
struct ShutdownCoordinator {
    controller: Arc<ServerController>,
    running_slot: Mutex<Option<RunningServer>>,
    wait_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    initiated_at: Mutex<Option<Instant>>,
    started: AtomicBool,
    wait_done: AtomicBool,
}

impl ShutdownCoordinator {
    fn new(controller: Arc<ServerController>, running: RunningServer) -> Arc<Self> {
        Arc::new(Self {
            controller,
            running_slot: Mutex::new(Some(running)),
            wait_thread: Mutex::new(None),
            initiated_at: Mutex::new(None),
            started: AtomicBool::new(false),
            wait_done: AtomicBool::new(false),
        })
    }

    fn is_stopping(&self) -> bool {
        self.started.load(Ordering::Acquire) || self.controller.is_stopping()
    }

    fn is_wait_done(&self) -> bool {
        self.wait_done.load(Ordering::Acquire)
    }

    fn is_ready_to_close_window(&self) -> bool {
        if !self.is_wait_done() {
            return false;
        }
        self.initiated_at
            .lock()
            .ok()
            .and_then(|g| *g)
            .is_none_or(|t| t.elapsed() >= SHUTDOWN_MIN_OVERLAY_VISIBLE)
    }

    /// Idempotently triggers `request_stop()` and moves `RunningServer::wait()` onto a background thread.
    fn initiate(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(mut at) = self.initiated_at.lock() {
            *at = Some(Instant::now());
        }
        if !self.controller.is_stopping() {
            self.controller.request_stop();
        }
        let has_running = self
            .running_slot
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false);
        if !has_running {
            self.wait_done.store(true, Ordering::Release);
            return;
        }

        let me = Arc::clone(self);
        match std::thread::Builder::new()
            .name("lux-gui-wait".into())
            .spawn(move || {
                let taken = me
                    .running_slot
                    .lock()
                    .ok()
                    .and_then(|mut guard| guard.take());
                if let Some(running) = taken {
                    running.wait();
                }
                me.wait_done.store(true, Ordering::Release);
            }) {
            Ok(handle) => {
                if let Ok(mut wt) = self.wait_thread.lock() {
                    *wt = Some(handle);
                }
            }
            Err(_) => {
                // Fallback if thread creation ever fails: stop synchronously rather than leaking.
                if let Some(mut r) = self
                    .running_slot
                    .lock()
                    .ok()
                    .and_then(|mut guard| guard.take())
                {
                    r.stop();
                }
                self.wait_done.store(true, Ordering::Release);
            }
        }
    }

    /// Guarantees no server thread remains running if the GPUI event loop exits early.
    fn finish_or_cleanup(&self) {
        if let Ok(mut guard) = self.running_slot.lock()
            && let Some(mut running) = guard.take()
        {
            if !self.controller.is_stopping() {
                self.controller.request_stop();
            }
            running.stop();
            self.wait_done.store(true, Ordering::Release);
        }
        if let Ok(mut wt) = self.wait_thread.lock()
            && let Some(handle) = wt.take()
        {
            let _ = handle.join();
        }
    }
}

struct AdminSummarySnapshot {
    ops: Vec<(String, u8)>,
    whitelist: Vec<String>,
    banned_players: Vec<(String, String)>,
    banned_ips: Vec<(String, String)>,
}

struct ChartSeries<'a> {
    values: &'a [f32],
    color_hex: u32,
    fixed_max: Option<f32>,
}

struct ChartSpec<'a> {
    title: &'static str,
    subtitle: &'static str,
    legend_a: (&'static str, String, u32),
    legend_b: (&'static str, String, u32),
    series_a: ChartSeries<'a>,
    series_b: ChartSeries<'a>,
    unit_a: &'static str,
}

#[derive(Clone, Copy)]
struct MapRegionTile {
    dim_id: u16,
    rx: i32,
    rz: i32,
    parked: bool,
    ticking_now: bool,
}

#[derive(Clone)]
struct RegionRowData {
    dim_id: u16,
    rx: i32,
    rz: i32,
    dim_short: String,
    state_label: &'static str,
    state_hex: u32,
    player_count: usize,
    entity_count: usize,
    tick_count: u64,
    idle_ticks: u64,
}

struct LuxGui {
    shutdown: Arc<ShutdownCoordinator>,
    controller: Arc<ServerController>,
    telemetry: ServerTelemetrySnapshot,
    is_dark: bool,
    mono_font: SharedString,
    ui_font: Option<SharedString>,
    active_tab: GuiTab,

    // Transient UI confirmations & clipboard feedback
    stop_confirm_until: Option<Instant>,
    ban_confirm_until: Option<(String, Instant)>,
    addr_copied_until: Option<Instant>,
    copy_toast: Option<(String, Instant)>,

    // Console log stream & filtering
    logs: Vec<LogEntry>,
    last_log_seq: u64,
    last_log_version: u64,
    log_filter: LogFilter,
    search_state: Entity<EditableTextState>,
    search_query_lower: String,
    filtered_indices: Vec<usize>,
    follow_tail: bool,
    scroll_to_bottom_pending: bool,
    skip_auto_unfollow_frames: u8,
    log_scroll: UniformListScrollHandle,
    selected_log_seq: Option<u64>,

    // Command composer & Brigadier autocomplete
    composer_state: Entity<EditableTextState>,
    history: Vec<String>,
    history_idx: Option<usize>,
    history_draft: String,
    suggestions: Vec<CommandSuggestion>,
    suggestion_idx: usize,
    programmatic_input_edit: bool,

    // Players & Regions views
    selected_player_uuid: Option<String>,
    selected_region: Option<(u16, i32, i32)>,
    region_dim_filter: Option<u16>,
    regions_scroll: UniformListScrollHandle,

    _subscriptions: Vec<Subscription>,
}

impl LuxGui {
    fn new(
        shutdown: Arc<ShutdownCoordinator>,
        controller: Arc<ServerController>,
        mono_font: SharedString,
        ui_font: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let telemetry = controller.sample_telemetry();
        let composer_state = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));
        let search_state = cx.new(|cx| EditableTextState::new(StringStorage::default(), cx));

        let composer_sub = cx.subscribe(&composer_state, |this, state, _: &TextChanged, cx| {
            let text = state.read(cx).as_str().to_string();
            if this.programmatic_input_edit {
                this.programmatic_input_edit = false;
            } else {
                this.history_idx = None;
            }
            this.refresh_suggestions(&text);
            cx.notify();
        });

        let search_sub = cx.subscribe(&search_state, |this, state, _: &TextChanged, cx| {
            this.search_query_lower = state.read(cx).as_str().trim().to_ascii_lowercase();
            this.rebuild_filtered_indices();
            if this.follow_tail {
                this.scroll_to_bottom_pending = true;
            }
            cx.notify();
        });

        // Close button / Alt+F4 triggers graceful server shutdown before closing window.
        let close_shutdown = Arc::clone(&shutdown);
        let view_weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_window, cx| {
            if close_shutdown.is_ready_to_close_window() {
                return true;
            }
            close_shutdown.initiate();
            let view = view_weak.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| {
                    this.stop_confirm_until = None;
                    this.refresh_state(cx);
                });
            });
            false
        });

        // Background telemetry & log polling loop (250ms steady, 60ms during shutdown).
        cx.spawn(async move |this, cx| {
            loop {
                let delay = this
                    .read_with(cx, |view, _| {
                        if view.shutdown.is_stopping() || view.telemetry.stopping {
                            SHUTDOWN_POLL_INTERVAL
                        } else {
                            REFRESH_INTERVAL
                        }
                    })
                    .unwrap_or(REFRESH_INTERVAL);
                cx.background_executor().timer(delay).await;
                if this.update(cx, |view, cx| view.refresh_state(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let default_dim_filter = telemetry
            .regions
            .iter()
            .find(|r| r.coord.dim_id == 0)
            .or_else(|| telemetry.regions.first())
            .map(|r| r.coord.dim_id);

        let mut gui = Self {
            shutdown,
            controller,
            telemetry,
            is_dark: true,
            mono_font,
            ui_font,
            active_tab: GuiTab::Overview,
            stop_confirm_until: None,
            ban_confirm_until: None,
            addr_copied_until: None,
            copy_toast: None,
            logs: Vec::with_capacity(512),
            last_log_seq: 0,
            last_log_version: u64::MAX,
            log_filter: LogFilter::All,
            search_state,
            search_query_lower: String::new(),
            filtered_indices: Vec::with_capacity(512),
            follow_tail: true,
            scroll_to_bottom_pending: true,
            skip_auto_unfollow_frames: 0,
            log_scroll: UniformListScrollHandle::new(),
            selected_log_seq: None,
            composer_state,
            history: Vec::new(),
            history_idx: None,
            history_draft: String::new(),
            suggestions: Vec::new(),
            suggestion_idx: 0,
            programmatic_input_edit: false,
            selected_player_uuid: None,
            selected_region: None,
            region_dim_filter: default_dim_filter,
            regions_scroll: UniformListScrollHandle::new(),
            _subscriptions: vec![composer_sub, search_sub],
        };
        gui.sync_logs();
        gui.reconcile_selections();
        gui
    }

    fn colors(&self) -> GuiColors {
        let palette = if self.is_dark {
            ThemePalette::dark()
        } else {
            ThemePalette::light()
        };
        GuiColors::from_palette(palette)
    }

    fn refresh_state(&mut self, cx: &mut Context<Self>) {
        self.sync_logs();
        self.telemetry = self.controller.sample_telemetry();
        if self.telemetry.stopping && !self.shutdown.is_stopping() {
            self.shutdown.initiate();
        }
        self.reconcile_selections();

        let now = Instant::now();
        if self.stop_confirm_until.is_some_and(|t| now >= t) {
            self.stop_confirm_until = None;
        }
        if self
            .ban_confirm_until
            .as_ref()
            .is_some_and(|(_, t)| now >= *t)
        {
            self.ban_confirm_until = None;
        }
        if self.addr_copied_until.is_some_and(|t| now >= t) {
            self.addr_copied_until = None;
        }
        if self.copy_toast.as_ref().is_some_and(|(_, t)| now >= *t) {
            self.copy_toast = None;
        }

        if self.shutdown.is_ready_to_close_window() {
            cx.quit();
            return;
        }
        cx.notify();
    }

    fn sync_logs(&mut self) {
        let ver = self.controller.logs.version();
        if ver == self.last_log_version {
            return;
        }
        self.last_log_version = ver;
        let prev_len = self.logs.len();
        let prev_seq = self.last_log_seq;
        self.last_log_seq = self
            .controller
            .logs
            .snapshot_since(prev_seq, &mut self.logs);

        if self.logs.len() > MAX_LOCAL_LOGS {
            let excess = self.logs.len() - MAX_LOCAL_LOGS;
            self.logs.drain(..excess);
            self.rebuild_filtered_indices();
            if self.follow_tail {
                self.scroll_to_bottom_pending = true;
            }
            return;
        }

        let mut added_match = false;
        for idx in prev_len..self.logs.len() {
            if self.entry_matches(&self.logs[idx]) {
                self.filtered_indices.push(idx);
                added_match = true;
            }
        }
        if added_match && self.follow_tail {
            self.scroll_to_bottom_pending = true;
        }
    }

    fn entry_matches(&self, entry: &LogEntry) -> bool {
        if !self.log_filter.matches(entry.level) {
            return false;
        }
        if self.search_query_lower.is_empty() {
            return true;
        }
        entry
            .message
            .to_ascii_lowercase()
            .contains(&self.search_query_lower)
            || entry
                .target
                .to_ascii_lowercase()
                .contains(&self.search_query_lower)
            || entry
                .level
                .badge()
                .to_ascii_lowercase()
                .contains(&self.search_query_lower)
    }

    fn rebuild_filtered_indices(&mut self) {
        self.filtered_indices.clear();
        for (idx, entry) in self.logs.iter().enumerate() {
            if self.entry_matches(entry) {
                self.filtered_indices.push(idx);
            }
        }
    }

    fn reconcile_selections(&mut self) {
        if self.telemetry.players.is_empty() {
            self.selected_player_uuid = None;
        } else if let Some(ref uuid) = self.selected_player_uuid
            && self.telemetry.players.iter().any(|p| &p.uuid == uuid)
        {
            // Keep existing selection.
        } else {
            self.selected_player_uuid = Some(self.telemetry.players[0].uuid.clone());
        }

        if self.telemetry.regions.is_empty() {
            self.selected_region = None;
        } else if let Some((dim_id, rx, rz)) = self.selected_region
            && self
                .telemetry
                .regions
                .iter()
                .any(|r| r.coord.dim_id == dim_id && r.coord.rx == rx && r.coord.rz == rz)
        {
            // Keep existing region selection.
        } else if let Some(first) = self.telemetry.regions.first() {
            self.selected_region = Some((first.coord.dim_id, first.coord.rx, first.coord.rz));
        }

        if self.region_dim_filter.is_none() && !self.telemetry.regions.is_empty() {
            // Leave `None` when user explicitly picked "All", so only initialize once if empty.
        }
    }

    fn selected_player(&self) -> Option<&PlayerSnapshot> {
        let uuid = self.selected_player_uuid.as_ref()?;
        self.telemetry.players.iter().find(|p| &p.uuid == uuid)
    }

    fn is_player_op(&self, player: &PlayerSnapshot) -> bool {
        let adm = self.controller.observe.admin.read();
        adm.ops.values().any(|op| {
            op.uuid.to_string().eq_ignore_ascii_case(&player.uuid)
                || op.name.eq_ignore_ascii_case(&player.name)
        })
    }

    fn admin_summary_snapshot(&self) -> AdminSummarySnapshot {
        let adm = self.controller.observe.admin.read();
        let mut ops: Vec<(String, u8)> = adm
            .ops
            .values()
            .map(|o| (o.name.clone(), o.level))
            .collect();
        ops.sort_by(|a, b| a.0.cmp(&b.0));

        let mut whitelist: Vec<String> = adm.whitelist.values().map(|w| w.name.clone()).collect();
        whitelist.sort();

        let mut banned_players: Vec<(String, String)> = adm
            .user_bans
            .values()
            .map(|b| (b.name.clone(), b.reason.clone()))
            .collect();
        banned_players.sort_by(|a, b| a.0.cmp(&b.0));

        let mut banned_ips: Vec<(String, String)> = adm
            .ip_bans
            .values()
            .map(|b| (b.ip.clone(), b.reason.clone()))
            .collect();
        banned_ips.sort_by(|a, b| a.0.cmp(&b.0));

        AdminSummarySnapshot {
            ops,
            whitelist,
            banned_players,
            banned_ips,
        }
    }

    fn copy_with_toast(&mut self, text: String, label: impl Into<String>, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copy_toast = Some((label.into(), Instant::now() + COPY_FEEDBACK_DURATION));
        cx.notify();
    }

    fn copy_server_address(&mut self, cx: &mut Context<Self>) {
        let port = self.controller.info.bind_addr.port();
        let addr = format!("127.0.0.1:{port}");
        self.addr_copied_until = Some(Instant::now() + COPY_FEEDBACK_DURATION);
        self.copy_with_toast(addr.clone(), format!("Copied {addr}"), cx);
    }

    fn refresh_suggestions(&mut self, input: &str) {
        if input.is_empty() {
            self.suggestions.clear();
            self.suggestion_idx = 0;
            return;
        }
        self.suggestions = self.controller.suggest(input);
        if self.suggestions.is_empty() {
            self.suggestion_idx = 0;
        } else {
            let shown = self.suggestions.len().min(MAX_SUGGESTIONS_SHOWN);
            self.suggestion_idx %= shown;
        }
    }

    fn apply_suggestion_at(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(sug) = self.suggestions.get(idx).cloned() else {
            return;
        };
        let current = self.composer_state.read(cx).as_str().to_string();
        let next = safe_apply_suggestion(&current, &sug);
        self.history_idx = None;
        self.programmatic_input_edit = false;
        self.composer_state.update(cx, |s, cx| s.emplace(&next, cx));
        self.refresh_suggestions(&next);
        cx.notify();
    }

    fn submit_command(&mut self, cx: &mut Context<Self>) {
        let raw = self.composer_state.read(cx).as_str().to_string();
        let cmd = raw.trim().to_string();

        self.history_idx = None;
        self.history_draft.clear();
        self.suggestions.clear();
        self.suggestion_idx = 0;
        self.programmatic_input_edit = true;
        self.composer_state.update(cx, |s, cx| s.emplace("", cx));

        if cmd.is_empty() {
            cx.notify();
            return;
        }

        if self.history.last() != Some(&cmd) {
            self.history.push(cmd.clone());
            if self.history.len() > MAX_CMD_HISTORY {
                self.history.remove(0);
            }
        }

        if cmd.eq_ignore_ascii_case("clear") {
            self.clear_console_view(cx);
            return;
        }

        self.follow_tail = true;
        self.scroll_to_bottom_pending = true;
        self.controller.execute_command(&cmd);
        self.sync_logs();
        if self.controller.is_stopping() && !self.shutdown.is_stopping() {
            self.shutdown.initiate();
        }
        cx.notify();
    }

    fn browse_history_prev(&mut self, cx: &mut Context<Self>) {
        if self.history.is_empty() {
            return;
        }
        let target = match self.history_idx {
            None => {
                self.history_draft = self.composer_state.read(cx).as_str().to_string();
                let idx = self.history.len() - 1;
                self.history_idx = Some(idx);
                self.history[idx].clone()
            }
            Some(0) => return,
            Some(idx) => {
                let prev = idx - 1;
                self.history_idx = Some(prev);
                self.history[prev].clone()
            }
        };
        self.programmatic_input_edit = true;
        self.composer_state
            .update(cx, |s, cx| s.emplace(&target, cx));
        self.refresh_suggestions(&target);
        cx.notify();
    }

    fn browse_history_next(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.history_idx else {
            return;
        };
        let target = if idx + 1 < self.history.len() {
            let next = idx + 1;
            self.history_idx = Some(next);
            self.history[next].clone()
        } else {
            self.history_idx = None;
            std::mem::take(&mut self.history_draft)
        };
        self.programmatic_input_edit = true;
        self.composer_state
            .update(cx, |s, cx| s.emplace(&target, cx));
        self.refresh_suggestions(&target);
        cx.notify();
    }

    fn clear_console_view(&mut self, cx: &mut Context<Self>) {
        self.logs.clear();
        self.filtered_indices.clear();
        self.selected_log_seq = None;
        self.follow_tail = true;
        self.scroll_to_bottom_pending = true;
        cx.notify();
    }

    fn handle_stop_button(&mut self, cx: &mut Context<Self>) {
        if self.shutdown.is_stopping() {
            return;
        }
        if self.stop_confirm_until.is_some() {
            self.stop_confirm_until = None;
            self.shutdown.initiate();
            self.refresh_state(cx);
        } else {
            self.stop_confirm_until = Some(Instant::now() + STOP_CONFIRM_TIMEOUT);
            cx.notify();
        }
    }

    fn switch_tab(&mut self, tab: GuiTab, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab = tab;
        self.stop_confirm_until = None;
        if tab == GuiTab::Console {
            if self.follow_tail {
                self.scroll_to_bottom_pending = true;
            }
            let focus = self.composer_state.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn render_titlebar(&self, colors: &GuiColors, cx: &mut Context<Self>) -> impl IntoElement {
        let stopping = self.shutdown.is_stopping() || self.telemetry.stopping;
        let port = self.controller.info.bind_addr.port();
        let addr_label = if self.addr_copied_until.is_some() {
            format!("Copied 127.0.0.1:{port}!")
        } else {
            self.controller.info.bind_addr.to_string()
        };

        let status_pill = if stopping {
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded_full()
                .bg(GuiColors::tint(colors.palette.danger, 0x26))
                .border_1()
                .border_color(GuiColors::tint(colors.palette.danger, 0x60))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.danger)
                .child("■")
                .child("Stopping")
        } else if self.telemetry.frozen {
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded_full()
                .bg(GuiColors::tint(colors.palette.info, 0x24))
                .border_1()
                .border_color(GuiColors::tint(colors.palette.info, 0x55))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.info)
                .child("❄")
                .child("Frozen")
        } else {
            let dot = div()
                .size(px(7.))
                .rounded_full()
                .bg(colors.success)
                .with_animation(
                    "live-status-dot",
                    Animation::new(millis(1800))
                        .repeat()
                        .with_easing(pulsating_between(0.4, 1.0)),
                    |el, alpha| el.opacity(alpha),
                );
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded_full()
                .bg(GuiColors::tint(colors.palette.success, 0x22))
                .border_1()
                .border_color(GuiColors::tint(colors.palette.success, 0x52))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.success)
                .child(dot)
                .child("Running")
        };

        let stop_confirm_active = self.stop_confirm_until.is_some();

        div()
            .h(px(40.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .bg(colors.bg_sidebar)
            .border_b_1()
            .border_color(colors.border_subtle)
            // Left draggable brand title (kept separate from interactive pills so clicks always work).
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_3p5()
                    .pr_2()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(colors.accent)
                            .child("◆"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.text_primary)
                            .child("Luxury Core"),
                    )
                    .child(
                        div()
                            .font_family(self.mono_font.clone())
                            .text_xs()
                            .text_color(colors.text_muted)
                            .child("· 26.3 (777)"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(status_pill)
                    .child(
                        div()
                            .id("titlebar-copy-addr")
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(if self.addr_copied_until.is_some() {
                                GuiColors::tint(colors.palette.success, 0x24)
                            } else {
                                colors.bg_elevated
                            })
                            .border_1()
                            .border_color(if self.addr_copied_until.is_some() {
                                colors.success
                            } else {
                                colors.border_subtle
                            })
                            .font_family(self.mono_font.clone())
                            .text_xs()
                            .text_color(if self.addr_copied_until.is_some() {
                                colors.success
                            } else {
                                colors.text_secondary
                            })
                            .cursor_pointer()
                            .hover(|s| s.bg(colors.bg_hover).border_color(colors.border_strong))
                            .child(addr_label)
                            .on_click(cx.listener(|this, _, _, cx| this.copy_server_address(cx))),
                    ),
            )
            // Center flexible drag spacer
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w(px(24.))
                    .window_control_area(WindowControlArea::Drag),
            )
            // Optional transient toast feedback
            .when_some(self.copy_toast.as_ref(), |row, (msg, _)| {
                row.child(
                    div()
                        .mr_2()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(GuiColors::tint(colors.palette.success, 0x22))
                        .text_xs()
                        .text_color(colors.success)
                        .child(msg.clone()),
                )
            })
            // Quick server controls & theme toggle
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .pr_2()
                    .child(
                        titlebar_action_btn("tb-save", "Save All", colors, false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.controller.save_all();
                                this.refresh_state(cx);
                            }),
                        ),
                    )
                    .child(
                        titlebar_action_btn("tb-reload", "Reload", colors, false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.controller.reload_datapacks();
                                this.refresh_state(cx);
                            }),
                        ),
                    )
                    .child(
                        titlebar_action_btn(
                            "tb-freeze",
                            if self.telemetry.frozen {
                                "Resume"
                            } else {
                                "Freeze"
                            },
                            colors,
                            self.telemetry.frozen,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.controller.toggle_freeze();
                            this.refresh_state(cx);
                        })),
                    )
                    .child(
                        div()
                            .id("tb-stop")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .border_1()
                            .cursor_pointer()
                            .bg(if stop_confirm_active || stopping {
                                colors.danger
                            } else {
                                colors.bg_elevated
                            })
                            .border_color(if stop_confirm_active || stopping {
                                colors.danger
                            } else {
                                colors.border_subtle
                            })
                            .text_color(if stop_confirm_active || stopping {
                                colors.accent_on_fill
                            } else {
                                colors.danger
                            })
                            .hover(|s| {
                                if stop_confirm_active || stopping {
                                    s.opacity(0.9)
                                } else {
                                    s.bg(GuiColors::tint(colors.palette.danger, 0x20))
                                        .border_color(colors.danger)
                                }
                            })
                            .child(if stopping {
                                "Stopping..."
                            } else if stop_confirm_active {
                                "Confirm Stop?"
                            } else {
                                "Stop Server"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.handle_stop_button(cx);
                            })),
                    )
                    .when(stop_confirm_active && !stopping, |row| {
                        row.child(
                            div()
                                .id("tb-stop-cancel")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(colors.bg_elevated)
                                .border_1()
                                .border_color(colors.border_subtle)
                                .text_xs()
                                .text_color(colors.text_secondary)
                                .cursor_pointer()
                                .hover(|s| s.bg(colors.bg_hover))
                                .child("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.stop_confirm_until = None;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().w(px(1.)).h(px(18.)).mx_1().bg(colors.border_subtle))
                    .child(
                        titlebar_action_btn(
                            "tb-theme",
                            if colors.palette.is_dark {
                                "Paper"
                            } else {
                                "Dark"
                            },
                            colors,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.is_dark = !this.is_dark;
                            cx.notify();
                        })),
                    ),
            )
            // Native Windows 11 caption controls (Min / Max / Close with Snap Layouts & safe close)
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("win-min")
                            .w(px(44.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(colors.bg_hover))
                            .window_control_area(WindowControlArea::Min)
                            .on_click(|_, window, _| window.minimize_window())
                            .child(div().w(px(10.)).h(px(1.5)).bg(colors.text_secondary)),
                    )
                    .child(
                        div()
                            .id("win-max")
                            .w(px(44.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(colors.bg_hover))
                            .window_control_area(WindowControlArea::Max)
                            .on_click(|_, window, _| window.zoom_window())
                            .child(
                                div()
                                    .w(px(9.))
                                    .h(px(9.))
                                    .border_1()
                                    .border_color(colors.text_secondary),
                            ),
                    )
                    .child(
                        div()
                            .id("win-close")
                            .w(px(46.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_base()
                            .text_color(colors.text_secondary)
                            .hover(|s| s.bg(colors.danger).text_color(colors.accent_on_fill))
                            .window_control_area(WindowControlArea::Close)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.shutdown.is_ready_to_close_window() {
                                    cx.quit();
                                } else {
                                    this.stop_confirm_until = None;
                                    this.shutdown.initiate();
                                    this.refresh_state(cx);
                                }
                            }))
                            .child("×"),
                    ),
            )
    }

    fn render_sidebar(&self, colors: &GuiColors, cx: &mut Context<Self>) -> impl IntoElement {
        let info = &self.controller.info;
        let (day, time_str) = format_mc_day_time(self.telemetry.day_time);
        let engine_label = match info.threading_mode {
            ThreadingMode::Regional => format!(
                "Regional {}t/{}c/{}io",
                info.tick_workers, info.compute_workers, info.io_threads
            ),
            ThreadingMode::Sequential => "Sequential 1t".to_string(),
        };

        let ram_pct = if self.telemetry.total_mem_mb > 1.0 {
            (self.telemetry.process_rss_mb / self.telemetry.total_mem_mb).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        div()
            .w(px(224.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .bg(colors.bg_sidebar)
            .border_r_1()
            .border_color(colors.border_subtle)
            .p_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    // Workspace summary card
                    .child(
                        div()
                            .p_3()
                            .rounded_lg()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(colors.text_primary)
                                            .truncate()
                                            .child(info.level_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(colors.bg_elevated)
                                            .font_family(self.mono_font.clone())
                                            .text_xs()
                                            .text_color(colors.text_muted)
                                            .child(info.level_type.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(self.mono_font.clone())
                                    .text_xs()
                                    .text_color(colors.accent)
                                    .child(engine_label),
                            )
                            .child(
                                div()
                                    .font_family(self.mono_font.clone())
                                    .text_xs()
                                    .text_color(colors.text_secondary)
                                    .child(format!("Day {day} · {time_str}")),
                            ),
                    )
                    // 5 Navigation Items
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(GuiTab::ALL.into_iter().map(|tab| {
                                let active = self.active_tab == tab;
                                let badge = match tab {
                                    GuiTab::Players => {
                                        Some(self.telemetry.online_players.to_string())
                                    }
                                    GuiTab::Regions => {
                                        Some(self.telemetry.region_count.to_string())
                                    }
                                    _ => None,
                                };
                                div()
                                    .id(("nav-tab", tab as usize))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_2p5()
                                    .py_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(if active {
                                        colors.bg_selected
                                    } else {
                                        colors.bg_sidebar
                                    })
                                    .text_color(if active {
                                        colors.text_primary
                                    } else {
                                        colors.text_secondary
                                    })
                                    .hover(|s| {
                                        if active {
                                            s
                                        } else {
                                            s.bg(colors.bg_hover).text_color(colors.text_primary)
                                        }
                                    })
                                    .transitions(|t| t.bg(millis(120)))
                                    .when(active, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .left(px(0.))
                                                .top(px(6.))
                                                .bottom(px(6.))
                                                .w(px(3.))
                                                .rounded_r_sm()
                                                .bg(colors.accent),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .pl_1()
                                            .child(
                                                div()
                                                    .w(px(14.))
                                                    .text_xs()
                                                    .text_color(if active {
                                                        colors.accent
                                                    } else {
                                                        colors.text_muted
                                                    })
                                                    .child(tab.glyph()),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(if active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .child(tab.label()),
                                            ),
                                    )
                                    .when_some(badge, |row, b| {
                                        row.child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(if active {
                                                    GuiColors::tint(colors.palette.accent, 0x30)
                                                } else {
                                                    colors.bg_elevated
                                                })
                                                .font_family(self.mono_font.clone())
                                                .text_xs()
                                                .text_color(if active {
                                                    colors.accent
                                                } else {
                                                    colors.text_secondary
                                                })
                                                .child(b),
                                        )
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.switch_tab(tab, window, cx);
                                    }))
                            })),
                    ),
            )
            // Compact live host metrics + online-mode pill footer
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .p_3()
                            .rounded_lg()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(div().text_color(colors.text_muted).child("RAM"))
                                    .child(
                                        div()
                                            .font_family(self.mono_font.clone())
                                            .text_color(colors.text_primary)
                                            .child(format!(
                                                "{:.0} MB",
                                                self.telemetry.process_rss_mb
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(colors.bg_elevated)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(ram_pct.max(0.03)))
                                            .rounded_full()
                                            .bg(colors.info),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(div().text_color(colors.text_muted).child("CPU"))
                                            .child(
                                                div()
                                                    .font_family(self.mono_font.clone())
                                                    .text_color(colors.text_secondary)
                                                    .child(format!(
                                                        "{:.1}%",
                                                        self.telemetry.process_cpu_pct
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(self.mono_font.clone())
                                            .text_color(colors.text_secondary)
                                            .child(format_uptime(self.telemetry.uptime_secs)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(if info.online_mode {
                                GuiColors::tint(colors.palette.success, 0x1E)
                            } else {
                                GuiColors::tint(colors.palette.warning, 0x1E)
                            })
                            .border_1()
                            .border_color(if info.online_mode {
                                GuiColors::tint(colors.palette.success, 0x45)
                            } else {
                                GuiColors::tint(colors.palette.warning, 0x45)
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if info.online_mode {
                                        colors.success
                                    } else {
                                        colors.warning
                                    })
                                    .child(if info.online_mode {
                                        "Online Mode"
                                    } else {
                                        "Offline Mode"
                                    }),
                            )
                            .child(
                                div()
                                    .font_family(self.mono_font.clone())
                                    .text_color(colors.text_muted)
                                    .child(if info.online_mode {
                                        "Yggdrasil"
                                    } else {
                                        "Local"
                                    }),
                            ),
                    ),
            )
    }

    fn render_overview(&self, colors: &GuiColors, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.telemetry;
        let tps_hex = colors.tps_hex(t.tps, t.frozen);
        let mspt_hex = colors.mspt_hex(t.mspt);

        let tps_sub = if t.frozen {
            "Ticking paused".to_string()
        } else if t.sprinting {
            format!("Sprinting · target {:.0}", t.target_tps)
        } else {
            format!("Target {:.0} TPS", t.target_tps)
        };

        let recent_logs: Vec<&LogEntry> = self
            .logs
            .iter()
            .rev()
            .take(RECENT_LOG_PREVIEW_COUNT)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();

        let last_tps = t.tps_history.last().copied().unwrap_or(t.tps as f32);
        let last_mspt = t.mspt_history.last().copied().unwrap_or(t.mspt as f32);
        let last_ram = t
            .ram_history
            .last()
            .copied()
            .unwrap_or(t.process_rss_mb as f32);
        let last_chunks = t
            .chunks_history
            .last()
            .copied()
            .unwrap_or(t.loaded_chunks as f32);

        let max_tps_scale = (t.target_tps * 1.15).max(24.0);
        let chart_tps_mspt = self.render_dual_chart_card(
            colors,
            ChartSpec {
                title: "Tick Rate & Latency",
                subtitle: "Rolling coordinator samples (TPS vs MSPT)",
                legend_a: ("TPS", format!("{last_tps:.1}"), colors.palette.success),
                legend_b: ("MSPT", format!("{last_mspt:.2} ms"), colors.palette.accent),
                series_a: ChartSeries {
                    values: &t.tps_history,
                    color_hex: colors.palette.success,
                    fixed_max: Some(max_tps_scale),
                },
                series_b: ChartSeries {
                    values: &t.mspt_history,
                    color_hex: colors.palette.accent,
                    fixed_max: None,
                },
                unit_a: "TPS",
            },
        );

        let chart_mem_chunks = self.render_dual_chart_card(
            colors,
            ChartSpec {
                title: "Memory & Chunk Cache",
                subtitle: "Process RSS footprint & ready chunks",
                legend_a: ("RAM", format!("{last_ram:.0} MB"), colors.palette.info),
                legend_b: (
                    "Chunks",
                    format!("{last_chunks:.0}"),
                    colors.palette.warning,
                ),
                series_a: ChartSeries {
                    values: &t.ram_history,
                    color_hex: colors.palette.info,
                    fixed_max: None,
                },
                series_b: ChartSeries {
                    values: &t.chunks_history,
                    color_hex: colors.palette.warning,
                    fixed_max: None,
                },
                unit_a: "MB",
            },
        );

        let tick_ratio = if t.tick_workers > 0 {
            (t.active_tick_workers as f32 / t.tick_workers as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let compute_ratio = if t.compute_workers > 0 {
            (t.active_compute_workers as f32 / t.compute_workers as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };

        div()
            .id("overview-scroll")
            .size_full()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            // 4 KPI Cards
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap_3()
                    .child(self.kpi_card(
                        colors,
                        "Tick Rate",
                        format!("{:.1} TPS", t.tps),
                        tps_sub,
                        tps_hex,
                    ))
                    .child(self.kpi_card(
                        colors,
                        "Tick Latency",
                        format!("{:.2} ms", t.mspt),
                        format!("Region avg {:.2} ms", t.region_mspt_avg),
                        mspt_hex,
                    ))
                    .child(self.kpi_card(
                        colors,
                        "Loaded Chunks",
                        t.loaded_chunks.to_string(),
                        format!("{} ticketed chunks", t.ticketed_chunks),
                        colors.palette.text_primary,
                    ))
                    .child(self.kpi_card(
                        colors,
                        "Online Players",
                        format!("{} / {}", t.online_players, t.max_players),
                        format!("{:.0} pkt/s routed", t.packets_per_sec),
                        if t.online_players > 0 {
                            colors.palette.accent
                        } else {
                            colors.palette.text_primary
                        },
                    )),
            )
            // 2 Custom Canvas Charts
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap_3()
                    .child(chart_tps_mspt)
                    .child(chart_mem_chunks),
            )
            // Bottom Split: Recent Console Activity + Engine & Endpoints
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(230.))
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .rounded_lg()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(colors.text_primary)
                                            .child("Recent Console Activity"),
                                    )
                                    .child(
                                        div()
                                            .id("overview-open-console")
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(colors.bg_elevated)
                                            .border_1()
                                            .border_color(colors.border_subtle)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(colors.accent)
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(colors.bg_hover)
                                                    .border_color(colors.border_strong)
                                            })
                                            .child("Open Console ›")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.switch_tab(GuiTab::Console, window, cx);
                                            })),
                                    ),
                            )
                            .child(if recent_logs.is_empty() {
                                div()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child("Waiting for server log output...")
                                    .into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(recent_logs.into_iter().enumerate().map(
                                        |(ix, entry)| {
                                            let copy_line = format_log_copy_line(entry);
                                            let lvl_hex = colors.level_hex(entry.level);
                                            div()
                                                .id(("ov-log", ix))
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(colors.bg_hover))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.copy_with_toast(
                                                        copy_line.clone(),
                                                        "Copied log line",
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .font_family(self.mono_font.clone())
                                                        .text_xs()
                                                        .text_color(colors.text_muted)
                                                        .child(entry.time_hms.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .px_1()
                                                        .rounded_sm()
                                                        .bg(GuiColors::tint(lvl_hex, 0x24))
                                                        .font_family(self.mono_font.clone())
                                                        .text_xs()
                                                        .text_color(gpui_rgb(lvl_hex))
                                                        .child(entry.level.badge()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .font_family(self.mono_font.clone())
                                                        .text_xs()
                                                        .text_color(colors.text_primary)
                                                        .truncate()
                                                        .child(entry.message.clone()),
                                                )
                                        },
                                    ))
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .w(px(330.))
                            .flex_none()
                            .rounded_lg()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text_primary)
                                    .child("Engine & Endpoints"),
                            )
                            .child(self.pool_bar(
                                colors,
                                "Tick Workers",
                                format!("{} / {} active", t.active_tick_workers, t.tick_workers),
                                tick_ratio,
                                colors.accent,
                            ))
                            .child(self.pool_bar(
                                colors,
                                "Compute Pool",
                                format!(
                                    "{} / {} active · {} jobs",
                                    t.active_compute_workers,
                                    t.compute_workers,
                                    t.compute_completed_jobs
                                ),
                                compute_ratio,
                                colors.info,
                            ))
                            .child(div().h(px(1.)).w_full().bg(colors.border_subtle))
                            .child(self.endpoint_row(
                                colors,
                                "ep-game",
                                "Game TCP",
                                Some(self.controller.info.bind_addr),
                                cx,
                            ))
                            .child(self.endpoint_row(
                                colors,
                                "ep-rcon",
                                "RCON",
                                self.controller.info.rcon_addr,
                                cx,
                            ))
                            .child(self.endpoint_row(
                                colors,
                                "ep-query",
                                "UDP Query",
                                self.controller.info.query_addr,
                                cx,
                            ))
                            .child(self.endpoint_row(
                                colors,
                                "ep-msmp",
                                "MSMP RPC",
                                self.controller.info.jsonrpc_addr,
                                cx,
                            )),
                    ),
            )
    }

    fn kpi_card(
        &self,
        colors: &GuiColors,
        label: &'static str,
        value: String,
        sub: String,
        value_hex: u32,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_w_0()
            .p_3p5()
            .rounded_lg()
            .bg(colors.bg_surface)
            .border_1()
            .border_color(colors.border_subtle)
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text_muted)
                    .child(label),
            )
            .child(
                div()
                    .font_family(self.mono_font.clone())
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(gpui_rgb(value_hex))
                    .truncate()
                    .child(value),
            )
            .child(
                div()
                    .font_family(self.mono_font.clone())
                    .text_xs()
                    .text_color(colors.text_secondary)
                    .truncate()
                    .child(sub),
            )
    }

    fn pool_bar(
        &self,
        colors: &GuiColors,
        title: &'static str,
        detail: String,
        ratio: f32,
        fill: Rgba,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .child(div().text_color(colors.text_secondary).child(title))
                    .child(
                        div()
                            .font_family(self.mono_font.clone())
                            .text_color(colors.text_primary)
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(5.))
                    .rounded_full()
                    .bg(colors.bg_elevated)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio.max(0.02)))
                            .rounded_full()
                            .bg(fill),
                    ),
            )
    }

    fn endpoint_row(
        &self,
        colors: &GuiColors,
        id: &'static str,
        label: &'static str,
        addr: Option<std::net::SocketAddr>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let addr_text = addr
            .map(|a| a.to_string())
            .unwrap_or_else(|| "Disabled".to_string());
        let enabled = addr.is_some();
        let row = div()
            .id(id)
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .py_1()
            .rounded_sm()
            .text_xs()
            .child(div().text_color(colors.text_muted).child(label))
            .child(
                div()
                    .font_family(self.mono_font.clone())
                    .text_color(if enabled {
                        colors.text_primary
                    } else {
                        colors.text_muted
                    })
                    .child(addr_text.clone()),
            );

        if enabled {
            row.cursor_pointer()
                .hover(|s| s.bg(colors.bg_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_with_toast(addr_text.clone(), format!("Copied {label}"), cx);
                }))
        } else {
            row
        }
    }

    fn render_dual_chart_card(&self, colors: &GuiColors, spec: ChartSpec<'_>) -> impl IntoElement {
        let vals_a = spec.series_a.values.to_vec();
        let vals_b = spec.series_b.values.to_vec();
        let color_a_hex = spec.series_a.color_hex;
        let color_b_hex = spec.series_b.color_hex;
        let fixed_max_a = spec.series_a.fixed_max;
        let fixed_max_b = spec.series_b.fixed_max;
        let mono_font = self.mono_font.clone();
        let grid_color = colors.border_subtle;
        let label_hsla = colors.text_muted_hsla;
        let bg_surface = colors.bg_surface;
        let unit_a = spec.unit_a;

        div()
            .flex_1()
            .min_w_0()
            .h(px(214.))
            .p_4()
            .rounded_lg()
            .bg(colors.bg_surface)
            .border_1()
            .border_color(colors.border_subtle)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text_primary)
                                    .child(spec.title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child(spec.subtitle),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(legend_chip(
                                spec.legend_a.0,
                                spec.legend_a.1,
                                spec.legend_a.2,
                                &self.mono_font,
                                colors,
                            ))
                            .child(legend_chip(
                                spec.legend_b.0,
                                spec.legend_b.1,
                                spec.legend_b.2,
                                &self.mono_font,
                                colors,
                            )),
                    ),
            )
            .child(
                div().flex_1().min_h_0().w_full().child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            paint_dual_series_chart(
                                bounds,
                                &vals_a,
                                color_a_hex,
                                fixed_max_a,
                                &vals_b,
                                color_b_hex,
                                fixed_max_b,
                                unit_a,
                                grid_color,
                                label_hsla,
                                bg_surface,
                                &mono_font,
                                window,
                                cx,
                            );
                        },
                    )
                    .size_full(),
                ),
            )
    }

    fn render_console(
        &mut self,
        colors: &GuiColors,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let filtered_len = self.filtered_indices.len();
        if self.scroll_to_bottom_pending {
            if filtered_len > 0 {
                self.log_scroll
                    .scroll_to_item(filtered_len - 1, ScrollStrategy::Bottom);
            }
            self.scroll_to_bottom_pending = false;
            self.skip_auto_unfollow_frames = 2;
        } else if self.follow_tail {
            if self.skip_auto_unfollow_frames > 0 {
                self.skip_auto_unfollow_frames -= 1;
            } else if self.log_scroll.is_scrolled_to_end() == Some(false) {
                self.follow_tail = false;
            }
        }

        let search_non_empty = !self.search_query_lower.is_empty();
        let composer_text = self.composer_state.read(cx).as_str().to_string();
        let selected_log = self
            .selected_log_seq
            .and_then(|seq| self.logs.iter().find(|e| e.seq == seq))
            .cloned();

        // Snapshot visible row slice data references via entity weak pointer for `uniform_list`.
        let view = cx.weak_entity();
        let mono_font = self.mono_font.clone();
        let palette = colors.palette;
        let selected_seq = self.selected_log_seq;

        let log_rows = uniform_list("console-log-list", filtered_len, move |range, _, cx| {
            let colors = GuiColors::from_palette(palette);
            let mut items = Vec::with_capacity(range.len());
            let _ = view.read_with(cx, |this, _| {
                for row_ix in range {
                    let Some(&log_idx) = this.filtered_indices.get(row_ix) else {
                        continue;
                    };
                    let Some(entry) = this.logs.get(log_idx) else {
                        continue;
                    };
                    let is_selected = selected_seq == Some(entry.seq);
                    let lvl_hex = colors.level_hex(entry.level);
                    let is_cmd =
                        entry.level == LogLevel::Console && entry.message.starts_with("> ");
                    let msg_color = if is_cmd {
                        colors.accent
                    } else {
                        match entry.level {
                            LogLevel::Trace => colors.text_muted,
                            LogLevel::Debug => colors.text_secondary,
                            LogLevel::Warn => colors.warning,
                            LogLevel::Error => colors.danger,
                            LogLevel::Info | LogLevel::Console => colors.text_primary,
                        }
                    };
                    let copy_line = format_log_copy_line(entry);
                    let seq = entry.seq;
                    let view_click = view.clone();

                    items.push(
                        div()
                            .id(("log-row", row_ix))
                            .w_full()
                            .h(px(24.))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .bg(if is_selected {
                                colors.bg_selected
                            } else {
                                colors.bg_surface
                            })
                            .hover(|s| {
                                if is_selected {
                                    s
                                } else {
                                    s.bg(colors.bg_hover)
                                }
                            })
                            .cursor_pointer()
                            .on_click(move |_, _, cx| {
                                let line = copy_line.clone();
                                let _ = view_click.update(cx, |this, cx| {
                                    this.selected_log_seq = Some(seq);
                                    this.copy_with_toast(line, "Copied log line", cx);
                                });
                            })
                            .child(
                                div()
                                    .w(px(62.))
                                    .flex_none()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child(entry.time_hms.clone()),
                            )
                            .child(
                                div()
                                    .w(px(46.))
                                    .flex_none()
                                    .px_1()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(GuiColors::tint(lvl_hex, 0x24))
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_center()
                                    .text_color(gpui_rgb(lvl_hex))
                                    .child(entry.level.badge()),
                            )
                            .child(
                                div()
                                    .w(px(96.))
                                    .flex_none()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(colors.text_secondary)
                                    .truncate()
                                    .child(entry.target.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(msg_color)
                                    .truncate()
                                    .child(entry.message.clone()),
                            ),
                    );
                }
            });
            items
        })
        .track_scroll(&self.log_scroll)
        .size_full();

        let shown_suggestions: Vec<CommandSuggestion> = self
            .suggestions
            .iter()
            .take(MAX_SUGGESTIONS_SHOWN)
            .cloned()
            .collect();

        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            // Filter & Search Toolbar
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .children(LogFilter::ALL_FILTERS.into_iter().map(|filter| {
                                let active = self.log_filter == filter;
                                div()
                                    .id(("log-filter", filter as usize))
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .bg(if active {
                                        colors.bg_selected
                                    } else {
                                        colors.bg_surface
                                    })
                                    .border_color(if active {
                                        colors.accent
                                    } else {
                                        colors.border_subtle
                                    })
                                    .text_color(if active {
                                        colors.accent
                                    } else {
                                        colors.text_secondary
                                    })
                                    .hover(|s| {
                                        if active {
                                            s
                                        } else {
                                            s.bg(colors.bg_hover).text_color(colors.text_primary)
                                        }
                                    })
                                    .child(filter.label())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.log_filter = filter;
                                        this.rebuild_filtered_indices();
                                        if this.follow_tail {
                                            this.scroll_to_bottom_pending = true;
                                        }
                                        cx.notify();
                                    }))
                            }))
                            .child(
                                div()
                                    .ml_1()
                                    .font_family(self.mono_font.clone())
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child(format!("{filtered_len} / {}", self.logs.len())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            // Search input box
                            .child(
                                div()
                                    .w(px(240.))
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(colors.bg_surface)
                                    .border_1()
                                    .border_color(colors.border_subtle)
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(colors.text_muted)
                                            .child("○"),
                                    )
                                    .child(
                                        text_input("console-search")
                                            .state(self.search_state.downgrade())
                                            .placeholder("Filter logs...")
                                            .placeholder_color(colors.text_muted_hsla)
                                            .caret_color(colors.text_primary_hsla)
                                            .selection_color(colors.selection_hsla)
                                            .caret_blink_interval_500ms()
                                            .text_color(colors.text_primary)
                                            .font_family(self.mono_font.clone())
                                            .text_xs()
                                            .flex_1()
                                            .min_w_0()
                                            .min_h_auto()
                                            .max_h_auto()
                                            .whitespace_nowrap()
                                            .overflow_x_scroll(),
                                    )
                                    .when(search_non_empty, |box_el| {
                                        box_el.child(
                                            div()
                                                .id("console-search-clear")
                                                .px_1()
                                                .rounded_sm()
                                                .text_xs()
                                                .text_color(colors.text_muted)
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(colors.bg_hover)
                                                        .text_color(colors.text_primary)
                                                })
                                                .child("✕")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.search_state
                                                        .update(cx, |s, cx| s.emplace("", cx));
                                                })),
                                        )
                                    }),
                            )
                            // Follow Tail toggle
                            .child(
                                div()
                                    .id("console-follow-tail")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .bg(if self.follow_tail {
                                        GuiColors::tint(colors.palette.success, 0x22)
                                    } else {
                                        colors.bg_surface
                                    })
                                    .border_color(if self.follow_tail {
                                        GuiColors::tint(colors.palette.success, 0x55)
                                    } else {
                                        colors.border_subtle
                                    })
                                    .text_color(if self.follow_tail {
                                        colors.success
                                    } else {
                                        colors.text_secondary
                                    })
                                    .hover(|s| s.bg(colors.bg_hover))
                                    .child(if self.follow_tail { "●" } else { "○" })
                                    .child("Follow Tail")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.follow_tail = !this.follow_tail;
                                        if this.follow_tail {
                                            this.scroll_to_bottom_pending = true;
                                        }
                                        cx.notify();
                                    })),
                            )
                            // Clear view button
                            .child(
                                div()
                                    .id("console-clear")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(colors.bg_surface)
                                    .border_1()
                                    .border_color(colors.border_subtle)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.text_secondary)
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(colors.bg_hover).text_color(colors.text_primary)
                                    })
                                    .child("Clear")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_console_view(cx);
                                    })),
                            ),
                    ),
            )
            // Virtualized Log Stream
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .rounded_lg()
                    .bg(colors.bg_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(if filtered_len == 0 {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(colors.text_muted)
                            .child(if self.logs.is_empty() {
                                "Console output will appear here."
                            } else {
                                "No log entries match the active level or search filter."
                            })
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .py_1()
                            .child(log_rows)
                            .into_any_element()
                    })
                    // Full-line preview bar when a log row is selected (preserves fixed virtualized row height)
                    .when_some(selected_log, |card, entry| {
                        let copy_text = format_log_copy_line(&entry);
                        card.child(
                            div()
                                .w_full()
                                .flex_none()
                                .px_3()
                                .py_1p5()
                                .bg(colors.bg_elevated)
                                .border_t_1()
                                .border_color(colors.border_subtle)
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .font_family(self.mono_font.clone())
                                        .text_xs()
                                        .text_color(colors.text_secondary)
                                        .child(format!(
                                            "{} [{}] {}: {}",
                                            entry.time_hms,
                                            entry.level.badge().trim(),
                                            entry.target,
                                            entry.message
                                        )),
                                )
                                .child(
                                    div()
                                        .id("console-copy-selected")
                                        .flex_none()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(colors.bg_surface)
                                        .border_1()
                                        .border_color(colors.border_subtle)
                                        .text_xs()
                                        .text_color(colors.text_secondary)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(colors.bg_hover))
                                        .child("Copy")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_with_toast(
                                                copy_text.clone(),
                                                "Copied log line",
                                                cx,
                                            );
                                        })),
                                ),
                        )
                    }),
            )
            // Live Brigadier Autocomplete Bar
            .when(!shown_suggestions.is_empty(), |col| {
                let selected_idx = self.suggestion_idx.min(shown_suggestions.len() - 1);
                col.child(
                    div()
                        .w_full()
                        .flex_none()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(colors.bg_elevated)
                        .border_1()
                        .border_color(colors.border_strong)
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .text_color(colors.text_muted)
                                .mr_1()
                                .child("Suggestions:"),
                        )
                        .children(shown_suggestions.into_iter().enumerate().map(|(ix, sug)| {
                            let active = ix == selected_idx;
                            div()
                                .id(("sug-pill", ix))
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .cursor_pointer()
                                .bg(if active {
                                    colors.bg_selected
                                } else {
                                    colors.bg_surface
                                })
                                .border_color(if active {
                                    colors.accent
                                } else {
                                    colors.border_subtle
                                })
                                .hover(|s| s.bg(colors.bg_hover).border_color(colors.border_strong))
                                .child(
                                    div()
                                        .font_family(self.mono_font.clone())
                                        .text_xs()
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if active {
                                            colors.accent
                                        } else {
                                            colors.text_primary
                                        })
                                        .child(sug.text),
                                )
                                .when_some(sug.tooltip, |pill, tip| {
                                    pill.child(
                                        div()
                                            .text_xs()
                                            .text_color(colors.text_muted)
                                            .child(format!("· {tip}")),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_suggestion_at(ix, cx);
                                    let fh = this.composer_state.read(cx).focus_handle(cx);
                                    window.focus(&fh, cx);
                                }))
                        })),
                )
            })
            // Claude-Desktop-style Bottom Composer Card
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .rounded_lg()
                    .bg(colors.bg_surface)
                    .border_1()
                    .border_color(colors.border_strong)
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .capture_action::<Enter>(cx.listener(|this, _: &Enter, _window, cx| {
                        this.submit_command(cx);
                        cx.stop_propagation();
                    }))
                    .capture_action::<Tab>(cx.listener(|this, _: &Tab, _window, cx| {
                        if !this.suggestions.is_empty() {
                            let idx = this
                                .suggestion_idx
                                .min(this.suggestions.len().saturating_sub(1));
                            this.apply_suggestion_at(idx, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action::<NavUp>(cx.listener(|this, _: &NavUp, _window, cx| {
                        if this.history_idx.is_none() && !this.suggestions.is_empty() {
                            let shown = this.suggestions.len().min(MAX_SUGGESTIONS_SHOWN);
                            this.suggestion_idx = if this.suggestion_idx == 0 {
                                shown - 1
                            } else {
                                this.suggestion_idx - 1
                            };
                            cx.notify();
                            cx.stop_propagation();
                        } else if !this.history.is_empty() {
                            this.browse_history_prev(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action::<NavDown>(cx.listener(|this, _: &NavDown, _window, cx| {
                        if this.history_idx.is_none() && !this.suggestions.is_empty() {
                            let shown = this.suggestions.len().min(MAX_SUGGESTIONS_SHOWN);
                            this.suggestion_idx = (this.suggestion_idx + 1) % shown;
                            cx.notify();
                            cx.stop_propagation();
                        } else if this.history_idx.is_some() {
                            this.browse_history_next(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .pl_1()
                                    .font_family(self.mono_font.clone())
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(colors.accent)
                                    .child("›"),
                            )
                            .child(
                                text_input("console-composer")
                                    .state(self.composer_state.downgrade())
                                    .placeholder(
                                        "Run a server command (e.g. say hello, tick query, save-all)...",
                                    )
                                    .placeholder_color(colors.text_muted_hsla)
                                    .caret_color(colors.accent_hsla)
                                    .selection_color(colors.selection_hsla)
                                    .caret_blink_interval_500ms()
                                    .text_color(colors.text_primary)
                                    .font_family(self.mono_font.clone())
                                    .text_sm()
                                    .flex_1()
                                    .min_w_0()
                                    .py_1()
                                    .min_h_auto()
                                    .max_h_auto()
                                    .whitespace_nowrap()
                                    .overflow_x_scroll(),
                            )
                            .child(
                                div()
                                    .id("composer-send")
                                    .flex_none()
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(if composer_text.trim().is_empty() {
                                        colors.bg_elevated
                                    } else {
                                        colors.accent
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if composer_text.trim().is_empty() {
                                        colors.text_muted
                                    } else {
                                        colors.accent_on_fill
                                    })
                                    .cursor_pointer()
                                    .hover(|s| {
                                        if composer_text.trim().is_empty() {
                                            s.bg(colors.bg_hover)
                                        } else {
                                            s.bg(colors.accent_hover)
                                        }
                                    })
                                    .child("Send")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_command(cx);
                                        let fh = this.composer_state.read(cx).focus_handle(cx);
                                        window.focus(&fh, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_1()
                            .text_xs()
                            .text_color(colors.text_muted)
                            .child("Enter run · Tab complete · ↑↓ history / suggestions")
                            .child("Click any log row to inspect & copy"),
                    ),
            )
    }

    fn render_players(&self, colors: &GuiColors, cx: &mut Context<Self>) -> impl IntoElement {
        let players = &self.telemetry.players;
        let selected = self.selected_player().cloned();
        let port = self.controller.info.bind_addr.port();

        div()
            .size_full()
            .p_5()
            .flex()
            .gap_4()
            // Left: Online Player Table or Empty State
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .rounded_lg()
                    .bg(colors.bg_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .bg(colors.bg_elevated)
                            .border_b_1()
                            .border_color(colors.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text_primary)
                                    .child(format!(
                                        "Online Players ({} / {})",
                                        self.telemetry.online_players,
                                        self.telemetry.max_players
                                    )),
                            )
                            .child(
                                div()
                                    .font_family(self.mono_font.clone())
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child(if self.telemetry.whitelist_enabled {
                                        "Whitelist ON"
                                    } else {
                                        "Whitelist OFF"
                                    }),
                            ),
                    )
                    .child(if players.is_empty() {
                        div()
                            .flex_1()
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text_primary)
                                    .child("No players currently online"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.text_secondary)
                                    .child(format!(
                                        "Connect from Minecraft Java Edition 26.3 to 127.0.0.1:{port} ({}).",
                                        if self.controller.info.online_mode {
                                            "Mojang Auth enabled"
                                        } else {
                                            "Offline mode"
                                        }
                                    )),
                            )
                            .child(
                                div()
                                    .id("players-copy-connect")
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(colors.accent)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.accent_on_fill)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(colors.accent_hover))
                                    .child(format!("Copy 127.0.0.1:{port}"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.copy_server_address(cx);
                                    })),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px_4()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(colors.border_subtle)
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.text_muted)
                                    .child(div().flex_1().child("Player"))
                                    .child(div().w(px(64.)).child("Ping"))
                                    .child(div().w(px(82.)).child("Dimension"))
                                    .child(div().w(px(88.)).child("Mode"))
                                    .child(div().w(px(140.)).child("Coordinates"))
                                    .child(div().w(px(64.)).text_right().child("Health")),
                            )
                            .child(
                                div()
                                    .id("players-list-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .children(players.iter().enumerate().map(|(ix, p)| {
                                        let is_sel = self.selected_player_uuid.as_ref() == Some(&p.uuid);
                                        let uuid = p.uuid.clone();
                                        let ping_hex = colors.ping_hex(p.ping_ms);
                                        div()
                                            .id(("player-row", ix))
                                            .relative()
                                            .px_4()
                                            .py_2p5()
                                            .border_b_1()
                                            .border_color(colors.border_subtle)
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .cursor_pointer()
                                            .bg(if is_sel {
                                                colors.bg_selected
                                            } else {
                                                colors.bg_surface
                                            })
                                            .hover(|s| {
                                                if is_sel {
                                                    s
                                                } else {
                                                    s.bg(colors.bg_hover)
                                                }
                                            })
                                            .when(is_sel, |row| {
                                                row.child(
                                                    div()
                                                        .absolute()
                                                        .left(px(0.))
                                                        .top(px(0.))
                                                        .bottom(px(0.))
                                                        .w(px(3.))
                                                        .bg(colors.accent),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(colors.text_primary)
                                                    .truncate()
                                                    .child(p.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .w(px(64.))
                                                    .font_family(self.mono_font.clone())
                                                    .text_xs()
                                                    .text_color(gpui_rgb(ping_hex))
                                                    .child(format!("{} ms", p.ping_ms)),
                                            )
                                            .child(
                                                div()
                                                    .w(px(82.))
                                                    .font_family(self.mono_font.clone())
                                                    .text_xs()
                                                    .text_color(colors.text_secondary)
                                                    .child(short_dim(&p.dim)),
                                            )
                                            .child(
                                                div()
                                                    .w(px(88.))
                                                    .text_xs()
                                                    .text_color(colors.text_secondary)
                                                    .child(p.game_mode.clone()),
                                            )
                                            .child(
                                                div()
                                                    .w(px(140.))
                                                    .font_family(self.mono_font.clone())
                                                    .text_xs()
                                                    .text_color(colors.text_secondary)
                                                    .child(format!(
                                                        "{:.0}, {:.0}, {:.0}",
                                                        p.pos[0], p.pos[1], p.pos[2]
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w(px(64.))
                                                    .font_family(self.mono_font.clone())
                                                    .text_xs()
                                                    .text_right()
                                                    .text_color(colors.success)
                                                    .child(format!("{:.1} ♥", p.health)),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_player_uuid = Some(uuid.clone());
                                                this.ban_confirm_until = None;
                                                cx.notify();
                                            }))
                                    })),
                            )
                            .into_any_element()
                    }),
            )
            // Right: Selected Player Inspector
            .child(self.render_player_inspector(colors, selected.as_ref(), cx))
    }

    fn render_player_inspector(
        &self,
        colors: &GuiColors,
        player: Option<&PlayerSnapshot>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let card = div()
            .w(px(340.))
            .h_full()
            .flex_none()
            .rounded_lg()
            .bg(colors.bg_surface)
            .border_1()
            .border_color(colors.border_subtle)
            .p_4()
            .flex()
            .flex_col()
            .gap_3();

        let Some(p) = player else {
            return card.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.text_secondary)
                            .child("Player Inspector"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors.text_muted)
                            .child("Select an online player to inspect & manage."),
                    ),
            );
        };

        let is_op = self.is_player_op(p);
        let name = p.name.clone();
        let uuid = p.uuid.clone();
        let ban_confirm = self
            .ban_confirm_until
            .as_ref()
            .is_some_and(|(u, _)| u == &p.uuid);

        card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(colors.text_primary)
                        .truncate()
                        .child(p.name.clone()),
                )
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(if is_op {
                            GuiColors::tint(colors.palette.accent, 0x28)
                        } else {
                            colors.bg_elevated
                        })
                        .border_1()
                        .border_color(if is_op {
                            colors.accent
                        } else {
                            colors.border_subtle
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_op {
                            colors.accent
                        } else {
                            colors.text_muted
                        })
                        .child(if is_op { "OP" } else { "Player" }),
                ),
        )
        .child(
            div()
                .id("insp-copy-uuid")
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .bg(colors.bg_elevated)
                .border_1()
                .border_color(colors.border_subtle)
                .font_family(self.mono_font.clone())
                .text_xs()
                .text_color(colors.text_secondary)
                .cursor_pointer()
                .hover(|s| s.bg(colors.bg_hover))
                .truncate()
                .child(p.uuid.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_with_toast(uuid.clone(), "Copied player UUID", cx);
                })),
        )
        .child(
            div()
                .p_3()
                .rounded_md()
                .bg(colors.bg_elevated)
                .border_1()
                .border_color(colors.border_subtle)
                .flex()
                .flex_col()
                .gap_1p5()
                .child(kv_row(
                    "IP Address",
                    p.ip.clone().unwrap_or_else(|| "local".to_string()),
                    &self.mono_font,
                    colors,
                ))
                .child(kv_row(
                    "Entity ID",
                    p.entity_id.to_string(),
                    &self.mono_font,
                    colors,
                ))
                .child(kv_row(
                    "Ping",
                    format!("{} ms", p.ping_ms),
                    &self.mono_font,
                    colors,
                ))
                .child(kv_row("Dimension", p.dim.clone(), &self.mono_font, colors))
                .child(kv_row(
                    "Gamemode",
                    p.game_mode.clone(),
                    &self.mono_font,
                    colors,
                ))
                .child(kv_row(
                    "Health / XP",
                    format!("{:.1} HP · Lv {}", p.health, p.level),
                    &self.mono_font,
                    colors,
                ))
                .child(kv_row(
                    "Position",
                    format!("{:.1}, {:.1}, {:.1}", p.pos[0], p.pos[1], p.pos[2]),
                    &self.mono_font,
                    colors,
                )),
        )
        .child(div().h(px(1.)).w_full().bg(colors.border_subtle))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text_muted)
                .child("Gamemode"),
        )
        .child(
            div().flex().gap_1p5().children(
                ["Survival", "Creative", "Spectator"]
                    .into_iter()
                    .enumerate()
                    .map(|(ix, mode)| {
                        let active = p.game_mode.eq_ignore_ascii_case(mode);
                        let p_name = name.clone();
                        let mode_lower = mode.to_ascii_lowercase();
                        div()
                            .id(("gm-btn", ix))
                            .flex_1()
                            .py_1p5()
                            .rounded_md()
                            .border_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_center()
                            .cursor_pointer()
                            .bg(if active {
                                colors.bg_selected
                            } else {
                                colors.bg_elevated
                            })
                            .border_color(if active {
                                colors.accent
                            } else {
                                colors.border_subtle
                            })
                            .text_color(if active {
                                colors.accent
                            } else {
                                colors.text_primary
                            })
                            .hover(|s| s.bg(colors.bg_hover))
                            .child(mode)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.controller.set_player_gamemode(&p_name, &mode_lower);
                                this.refresh_state(cx);
                            }))
                    }),
            ),
        )
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text_muted)
                .child("Actions"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child({
                            let p_name = name.clone();
                            inspector_action_btn(
                                "insp-op",
                                if is_op { "Deop" } else { "Grant Op" },
                                colors,
                                false,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.controller.op_player(&p_name, !is_op);
                                    this.refresh_state(cx);
                                },
                            ))
                        })
                        .child({
                            let p_name = name.clone();
                            inspector_action_btn("insp-tp", "TP Spawn", colors, false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.controller.tp_player_spawn(&p_name);
                                    this.refresh_state(cx);
                                }),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child({
                            let p_name = name.clone();
                            inspector_action_btn("insp-kick", "Kick", colors, true).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.controller
                                        .kick_player(&p_name, Some("Kicked by server admin"));
                                    this.refresh_state(cx);
                                }),
                            )
                        })
                        .child({
                            let p_name = name.clone();
                            let p_uuid = p.uuid.clone();
                            div()
                                .id("insp-ban")
                                .flex_1()
                                .py_1p5()
                                .rounded_md()
                                .border_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_center()
                                .cursor_pointer()
                                .bg(if ban_confirm {
                                    colors.danger
                                } else {
                                    GuiColors::tint(colors.palette.danger, 0x1E)
                                })
                                .border_color(colors.danger)
                                .text_color(if ban_confirm {
                                    colors.accent_on_fill
                                } else {
                                    colors.danger
                                })
                                .hover(|s| s.opacity(0.9))
                                .child(if ban_confirm { "Confirm Ban?" } else { "Ban" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this
                                        .ban_confirm_until
                                        .as_ref()
                                        .is_some_and(|(u, _)| u == &p_uuid)
                                    {
                                        this.ban_confirm_until = None;
                                        this.controller
                                            .ban_player(&p_name, Some("Banned by server admin"));
                                        this.refresh_state(cx);
                                    } else {
                                        this.ban_confirm_until = Some((
                                            p_uuid.clone(),
                                            Instant::now() + BAN_CONFIRM_TIMEOUT,
                                        ));
                                        cx.notify();
                                    }
                                }))
                        }),
                ),
        )
    }

    fn render_regions(&self, colors: &GuiColors, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.telemetry;

        // Collect distinct dimension IDs in registration order for map filter pills.
        let mut dims: Vec<(u16, String)> = Vec::new();
        for r in &t.regions {
            if !dims.iter().any(|(id, _)| *id == r.coord.dim_id) {
                let short = r
                    .dimension
                    .strip_prefix("minecraft:")
                    .unwrap_or(&r.dimension)
                    .to_string();
                dims.push((r.coord.dim_id, short));
            }
        }
        dims.sort_by_key(|(id, _)| *id);

        let dim_filter = self.region_dim_filter;
        let region_blocks = f64::from(
            16_i32
                << self
                    .controller
                    .observe
                    .config
                    .threading
                    .region_shift
                    .min(10),
        );
        let map_regions: Vec<MapRegionTile> = t
            .regions
            .iter()
            .filter(|r| dim_filter.is_none_or(|d| r.coord.dim_id == d))
            .map(|r| MapRegionTile {
                dim_id: r.coord.dim_id,
                rx: r.coord.rx,
                rz: r.coord.rz,
                parked: r.parked,
                ticking_now: r.ticking_now,
            })
            .collect();
        let map_players: Vec<PlayerSnapshot> = t
            .players
            .iter()
            .filter(|p| {
                let p_dim = dim_name_to_id(&p.dim);
                dim_filter.is_none_or(|d| p_dim == Some(d))
            })
            .cloned()
            .collect();
        let selected_region = self.selected_region;
        let mono_font = self.mono_font.clone();
        let palette = colors.palette;

        // Virtualized region table
        let reg_list_data: Vec<RegionRowData> = t
            .regions
            .iter()
            .filter(|r| dim_filter.is_none_or(|d| r.coord.dim_id == d))
            .map(|r| {
                let (state_label, state_hex) = if r.ticking_now {
                    ("TICKING", colors.palette.accent)
                } else if r.parked {
                    ("PARKED", colors.palette.text_muted)
                } else {
                    ("ACTIVE", colors.palette.success)
                };
                let dim_short = r
                    .dimension
                    .strip_prefix("minecraft:")
                    .unwrap_or(&r.dimension)
                    .to_string();
                RegionRowData {
                    dim_id: r.coord.dim_id,
                    rx: r.coord.rx,
                    rz: r.coord.rz,
                    dim_short,
                    state_label,
                    state_hex,
                    player_count: r.player_count,
                    entity_count: r.entity_count,
                    tick_count: r.tick_count,
                    idle_ticks: r.idle_ticks,
                }
            })
            .collect();
        let reg_count = reg_list_data.len();
        let reg_view = cx.weak_entity();
        let reg_mono = self.mono_font.clone();
        let region_rows = uniform_list("regions-table-list", reg_count, move |range, _, _| {
            let colors = GuiColors::from_palette(palette);
            range
                .filter_map(|ix| reg_list_data.get(ix).map(|r| (ix, r)))
                .map(|(ix, r)| {
                    let is_sel = selected_region == Some((r.dim_id, r.rx, r.rz));
                    let coord_tuple = (r.dim_id, r.rx, r.rz);
                    let reg_view_click = reg_view.clone();

                    div()
                        .id(("reg-row", ix))
                        .w_full()
                        .h(px(28.))
                        .px_3()
                        .border_b_1()
                        .border_color(colors.border_subtle)
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .bg(if is_sel {
                            colors.bg_selected
                        } else {
                            colors.bg_surface
                        })
                        .hover(|s| if is_sel { s } else { s.bg(colors.bg_hover) })
                        .on_click(move |_, _, cx| {
                            let _ = reg_view_click.update(cx, |this, cx| {
                                this.selected_region = Some(coord_tuple);
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .w(px(148.))
                                .flex_none()
                                .font_family(reg_mono.clone())
                                .text_xs()
                                .text_color(colors.text_primary)
                                .truncate()
                                .child(format!("{} ({}, {})", r.dim_short, r.rx, r.rz)),
                        )
                        .child(
                            div()
                                .w(px(74.))
                                .flex_none()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(GuiColors::tint(r.state_hex, 0x24))
                                .font_family(reg_mono.clone())
                                .text_xs()
                                .text_center()
                                .text_color(gpui_rgb(r.state_hex))
                                .child(r.state_label),
                        )
                        .child(
                            div()
                                .w(px(56.))
                                .flex_none()
                                .font_family(reg_mono.clone())
                                .text_xs()
                                .text_right()
                                .text_color(if r.player_count > 0 {
                                    colors.accent
                                } else {
                                    colors.text_secondary
                                })
                                .child(r.player_count.to_string()),
                        )
                        .child(
                            div()
                                .w(px(64.))
                                .flex_none()
                                .font_family(reg_mono.clone())
                                .text_xs()
                                .text_right()
                                .text_color(colors.text_secondary)
                                .child(r.entity_count.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(reg_mono.clone())
                                .text_xs()
                                .text_right()
                                .text_color(colors.text_secondary)
                                .child(r.tick_count.to_string()),
                        )
                        .child(
                            div()
                                .w(px(64.))
                                .flex_none()
                                .font_family(reg_mono.clone())
                                .text_xs()
                                .text_right()
                                .text_color(colors.text_muted)
                                .child(format!("{}t", r.idle_ticks)),
                        )
                })
                .collect()
        })
        .track_scroll(&self.regions_scroll)
        .size_full();

        div()
            .size_full()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            // Top 7 Engine KPIs
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap_2p5()
                    .child(self.compact_stat(
                        colors,
                        "Total Regions",
                        t.region_count.to_string(),
                        colors.palette.text_primary,
                    ))
                    .child(self.compact_stat(
                        colors,
                        "Active",
                        t.active_regions.to_string(),
                        colors.palette.success,
                    ))
                    .child(self.compact_stat(
                        colors,
                        "Parked",
                        t.parked_regions.to_string(),
                        colors.palette.text_secondary,
                    ))
                    .child(self.compact_stat(
                        colors,
                        "Ticking Now",
                        t.ticking_regions.to_string(),
                        colors.palette.accent,
                    ))
                    .child(self.compact_stat(
                        colors,
                        "Region Ticks/s",
                        format!("{:.1}", t.region_ticks_per_sec),
                        colors.palette.info,
                    ))
                    .child(self.compact_stat(
                        colors,
                        "Handoffs",
                        t.cross_region_handoffs.to_string(),
                        colors.palette.text_primary,
                    ))
                    .child(self.compact_stat(
                        colors,
                        "Compute Jobs",
                        t.compute_completed_jobs.to_string(),
                        colors.palette.text_primary,
                    )),
            )
            // Main split: 2D Spatial Map + Virtualized Region Table
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_4()
                    // Left: Spatial 2D Region Map
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .rounded_lg()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(colors.text_primary)
                                                    .child("Spatial Region Map"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(colors.text_muted)
                                                    .child(format!(
                                                        "1 tile = {}×{} blocks · Origin (0,0)",
                                                        region_blocks as i32, region_blocks as i32
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .id("dim-all")
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_md()
                                                    .border_1()
                                                    .text_xs()
                                                    .cursor_pointer()
                                                    .bg(if dim_filter.is_none() {
                                                        colors.bg_selected
                                                    } else {
                                                        colors.bg_elevated
                                                    })
                                                    .border_color(if dim_filter.is_none() {
                                                        colors.accent
                                                    } else {
                                                        colors.border_subtle
                                                    })
                                                    .text_color(if dim_filter.is_none() {
                                                        colors.accent
                                                    } else {
                                                        colors.text_secondary
                                                    })
                                                    .child("All")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.region_dim_filter = None;
                                                        cx.notify();
                                                    })),
                                            )
                                            .children(dims.into_iter().map(|(id, name)| {
                                                let active = dim_filter == Some(id);
                                                div()
                                                    .id(("dim-pill", usize::from(id)))
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_md()
                                                    .border_1()
                                                    .text_xs()
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        colors.bg_selected
                                                    } else {
                                                        colors.bg_elevated
                                                    })
                                                    .border_color(if active {
                                                        colors.accent
                                                    } else {
                                                        colors.border_subtle
                                                    })
                                                    .text_color(if active {
                                                        colors.accent
                                                    } else {
                                                        colors.text_secondary
                                                    })
                                                    .child(name)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.region_dim_filter = Some(id);
                                                        cx.notify();
                                                    }))
                                            })),
                                    ),
                            )
                            .child(
                                div().flex_1().min_h_0().w_full().child(
                                    canvas(
                                        |_, _, _| {},
                                        move |bounds, _, window, cx| {
                                            paint_region_map(
                                                bounds,
                                                &map_regions,
                                                &map_players,
                                                selected_region,
                                                region_blocks,
                                                palette,
                                                &mono_font,
                                                window,
                                                cx,
                                            );
                                        },
                                    )
                                    .size_full(),
                                ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_4()
                                    .text_xs()
                                    .text_color(colors.text_secondary)
                                    .child(map_legend_dot("Active", colors.success))
                                    .child(map_legend_dot("Ticking", colors.accent))
                                    .child(map_legend_dot("Parked", colors.text_muted))
                                    .child(map_legend_dot("Player Marker", colors.text_primary)),
                            ),
                    )
                    // Right: Region Table
                    .child(
                        div()
                            .w(px(500.))
                            .flex_none()
                            .h_full()
                            .rounded_lg()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px_3()
                                    .py_2p5()
                                    .bg(colors.bg_elevated)
                                    .border_b_1()
                                    .border_color(colors.border_subtle)
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.text_muted)
                                    .child(div().w(px(148.)).flex_none().child("Region (rx, rz)"))
                                    .child(div().w(px(74.)).flex_none().child("State"))
                                    .child(
                                        div().w(px(56.)).flex_none().text_right().child("Players"),
                                    )
                                    .child(
                                        div().w(px(64.)).flex_none().text_right().child("Entities"),
                                    )
                                    .child(div().flex_1().text_right().child("Ticks"))
                                    .child(div().w(px(64.)).flex_none().text_right().child("Idle")),
                            )
                            .child(if reg_count == 0 {
                                div()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child("No spatial regions registered.")
                                    .into_any_element()
                            } else {
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .child(region_rows)
                                    .into_any_element()
                            }),
                    ),
            )
    }

    fn compact_stat(
        &self,
        colors: &GuiColors,
        label: &'static str,
        value: String,
        value_hex: u32,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_w_0()
            .p_3()
            .rounded_lg()
            .bg(colors.bg_surface)
            .border_1()
            .border_color(colors.border_subtle)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .truncate()
                    .child(label),
            )
            .child(
                div()
                    .font_family(self.mono_font.clone())
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .text_color(gpui_rgb(value_hex))
                    .truncate()
                    .child(value),
            )
    }

    fn render_settings(&self, colors: &GuiColors, cx: &mut Context<Self>) -> impl IntoElement {
        let info = &self.controller.info;
        let t = &self.telemetry;
        let admin = self.admin_summary_snapshot();
        let threading_str = match info.threading_mode {
            ThreadingMode::Regional => format!(
                "Regional ({} tick / {} compute / {} IO)",
                info.tick_workers, info.compute_workers, info.io_threads
            ),
            ThreadingMode::Sequential => "Sequential (1 tick thread)".to_string(),
        };
        let stop_confirm_active = self.stop_confirm_until.is_some();
        let stopping = self.shutdown.is_stopping() || t.stopping;

        div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            // Top Runtime Controls Card
            .child(
                div()
                    .w_full()
                    .p_4()
                    .rounded_lg()
                    .bg(colors.bg_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text_primary)
                                    .child("Runtime Controls"),
                            )
                            .child(
                                div()
                                    .font_family(self.mono_font.clone())
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child(format!(
                                        "Target {:.0} TPS · Autosave {}",
                                        t.target_tps,
                                        if t.autosave_enabled { "ON" } else { "OFF" }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                settings_toggle_btn(
                                    "set-autosave",
                                    if t.autosave_enabled {
                                        "Autosave: ON"
                                    } else {
                                        "Autosave: OFF"
                                    },
                                    t.autosave_enabled,
                                    colors,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.controller.toggle_autosave();
                                        this.refresh_state(cx);
                                    },
                                )),
                            )
                            .child(
                                settings_toggle_btn(
                                    "set-freeze",
                                    if t.frozen {
                                        "Ticks: Frozen (Resume)"
                                    } else {
                                        "Ticks: Running (Freeze)"
                                    },
                                    t.frozen,
                                    colors,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.controller.toggle_freeze();
                                        this.refresh_state(cx);
                                    },
                                )),
                            )
                            .child(div().w(px(1.)).h(px(22.)).mx_1().bg(colors.border_subtle))
                            .children([20.0_f32, 40.0_f32, 100.0_f32].into_iter().map(|rate| {
                                let active = (t.target_tps - rate).abs() < 0.25;
                                div()
                                    .id(("set-tps", rate as usize))
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .border_1()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .bg(if active {
                                        colors.bg_selected
                                    } else {
                                        colors.bg_elevated
                                    })
                                    .border_color(if active {
                                        colors.accent
                                    } else {
                                        colors.border_subtle
                                    })
                                    .text_color(if active {
                                        colors.accent
                                    } else {
                                        colors.text_primary
                                    })
                                    .hover(|s| s.bg(colors.bg_hover))
                                    .child(format!("{rate:.0} TPS"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.controller.set_tick_rate(rate);
                                        this.refresh_state(cx);
                                    }))
                            }))
                            .child(div().w(px(1.)).h(px(22.)).mx_1().bg(colors.border_subtle))
                            .child(
                                titlebar_action_btn(
                                    "set-save-now",
                                    "Save World Now",
                                    colors,
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.controller.save_all();
                                        this.refresh_state(cx);
                                    },
                                )),
                            )
                            .child(
                                titlebar_action_btn(
                                    "set-reload-dp",
                                    "Reload Datapacks",
                                    colors,
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.controller.reload_datapacks();
                                        this.refresh_state(cx);
                                    },
                                )),
                            )
                            .child(
                                div()
                                    .id("set-stop")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .border_1()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .bg(if stop_confirm_active || stopping {
                                        colors.danger
                                    } else {
                                        GuiColors::tint(colors.palette.danger, 0x1E)
                                    })
                                    .border_color(colors.danger)
                                    .text_color(if stop_confirm_active || stopping {
                                        colors.accent_on_fill
                                    } else {
                                        colors.danger
                                    })
                                    .child(if stopping {
                                        "Stopping..."
                                    } else if stop_confirm_active {
                                        "Confirm Stop?"
                                    } else {
                                        "Stop Server"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.handle_stop_button(cx);
                                    })),
                            ),
                    ),
            )
            // Split: server.properties + Admin Lists
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p_4()
                            .rounded_lg()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text_primary)
                                    .child("server.properties"),
                            )
                            .child(kv_row("MOTD", info.motd.clone(), &self.mono_font, colors))
                            .child(kv_row(
                                "Listen Port",
                                info.bind_addr.to_string(),
                                &self.mono_font,
                                colors,
                            ))
                            .child(kv_row(
                                "Online Mode",
                                if info.online_mode {
                                    "Enabled (Mojang)".to_string()
                                } else {
                                    "Disabled (Offline)".to_string()
                                },
                                &self.mono_font,
                                colors,
                            ))
                            .child(kv_row(
                                "View / Sim Distance",
                                format!(
                                    "{} / {} chunks",
                                    info.view_distance, info.simulation_distance
                                ),
                                &self.mono_font,
                                colors,
                            ))
                            .child(kv_row(
                                "Difficulty",
                                info.difficulty.clone(),
                                &self.mono_font,
                                colors,
                            ))
                            .child(kv_row(
                                "Default Gamemode",
                                info.gamemode.clone(),
                                &self.mono_font,
                                colors,
                            ))
                            .child(kv_row(
                                "Max Players",
                                info.max_players.to_string(),
                                &self.mono_font,
                                colors,
                            ))
                            .child(kv_row(
                                "Network Compression",
                                format!("{} bytes", info.compression_threshold),
                                &self.mono_font,
                                colors,
                            ))
                            .child(kv_row("Threading", threading_str, &self.mono_font, colors)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p_4()
                            .rounded_lg()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text_primary)
                                    .child("Admin Lists"),
                            )
                            .child(
                                self.admin_section(
                                    colors,
                                    "Operators",
                                    t.ops_count,
                                    admin
                                        .ops
                                        .into_iter()
                                        .map(|(n, lvl)| format!("{n} (L{lvl})"))
                                        .collect(),
                                    "No operators configured",
                                ),
                            )
                            .child(self.admin_section(
                                colors,
                                if t.whitelist_enabled {
                                    "Whitelist (Enforced)"
                                } else {
                                    "Whitelist (Disabled)"
                                },
                                t.whitelist_count,
                                admin.whitelist,
                                "Whitelist empty",
                            ))
                            .child(
                                self.admin_section(
                                    colors,
                                    "Banned Players",
                                    t.banned_players_count,
                                    admin
                                        .banned_players
                                        .into_iter()
                                        .map(|(n, r)| format!("{n} — {r}"))
                                        .collect(),
                                    "No banned players",
                                ),
                            )
                            .child(
                                self.admin_section(
                                    colors,
                                    "Banned IPs",
                                    t.banned_ips_count,
                                    admin
                                        .banned_ips
                                        .into_iter()
                                        .map(|(ip, r)| format!("{ip} — {r}"))
                                        .collect(),
                                    "No banned IPs",
                                ),
                            ),
                    ),
            )
    }

    fn admin_section(
        &self,
        colors: &GuiColors,
        title: &'static str,
        count: usize,
        items: Vec<String>,
        empty_label: &'static str,
    ) -> impl IntoElement {
        div()
            .p_3()
            .rounded_md()
            .bg(colors.bg_elevated)
            .border_1()
            .border_color(colors.border_subtle)
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.text_secondary)
                            .child(title),
                    )
                    .child(
                        div()
                            .font_family(self.mono_font.clone())
                            .text_xs()
                            .text_color(colors.text_muted)
                            .child(count.to_string()),
                    ),
            )
            .child(if items.is_empty() {
                div()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(empty_label)
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(items.into_iter().take(12).map(|item| {
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(colors.bg_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .font_family(self.mono_font.clone())
                            .text_xs()
                            .text_color(colors.text_primary)
                            .child(item)
                    }))
                    .into_any_element()
            })
    }

    fn render_shutdown_overlay(&self, colors: &GuiColors) -> impl IntoElement {
        let last_line = self
            .logs
            .last()
            .map(|e| format!("{} · {}", e.time_hms, e.message))
            .unwrap_or_else(|| "Flushing worlds and disconnecting clients...".to_string());

        div()
            .absolute()
            .inset_0()
            .top(px(40.))
            .bg(GuiColors::tint(colors.palette.bg_canvas, 0xCC))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(460.))
                    .p_6()
                    .rounded_xl()
                    .bg(colors.bg_surface)
                    .border_1()
                    .border_color(colors.border_strong)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .size(px(10.))
                                    .rounded_full()
                                    .bg(colors.accent)
                                    .with_animation(
                                        "shutdown-pulse",
                                        Animation::new(millis(1000))
                                            .repeat()
                                            .with_easing(pulsating_between(0.35, 1.0)),
                                        |dot, alpha| dot.opacity(alpha),
                                    ),
                            )
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text_primary)
                                    .child("Saving world & flushing Anvil chunks..."),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors.text_secondary)
                            .child(format!(
                                "Waiting for {} loaded chunks across {} spatial regions to flush cleanly.",
                                self.telemetry.loaded_chunks, self.telemetry.region_count
                            )),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(colors.bg_elevated)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .font_family(self.mono_font.clone())
                            .text_xs()
                            .text_color(colors.text_muted)
                            .truncate()
                            .child(last_line),
                    ),
            )
    }
}

impl Render for LuxGui {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors();
        let stopping = self.shutdown.is_stopping() || self.telemetry.stopping;

        let body = match self.active_tab {
            GuiTab::Overview => self.render_overview(&colors, cx).into_any_element(),
            GuiTab::Console => self.render_console(&colors, window, cx).into_any_element(),
            GuiTab::Players => self.render_players(&colors, cx).into_any_element(),
            GuiTab::Regions => self.render_regions(&colors, cx).into_any_element(),
            GuiTab::Settings => self.render_settings(&colors, cx).into_any_element(),
        };

        let mut root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(colors.bg_canvas)
            .text_color(colors.text_primary);

        if let Some(ref ui_font) = self.ui_font {
            root = root.font_family(ui_font.clone());
        }

        root.child(self.render_titlebar(&colors, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .child(self.render_sidebar(&colors, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(body),
                    ),
            )
            .when(stopping, |root| {
                root.child(self.render_shutdown_overlay(&colors))
            })
    }
}

type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync + 'static>;

struct PanicHookGuard {
    prev: Option<PanicHook>,
}

impl Drop for PanicHookGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.prev.take() {
            std::panic::set_hook(prev);
        }
    }
}

/// Launches the native Windows GPUI-CE desktop control center and ensures clean shutdown.
pub fn run_gui(controller: Arc<ServerController>, running: RunningServer) -> Result<()> {
    let shutdown = ShutdownCoordinator::new(Arc::clone(&controller), running);
    let shutdown_app = Arc::clone(&shutdown);
    let controller_app = Arc::clone(&controller);
    let open_err: Arc<Mutex<Option<anyhow::Error>>> = Arc::new(Mutex::new(None));
    let open_err_app = Arc::clone(&open_err);

    // Ensure panics in GPUI / DirectX never vanish silently or skip server world flush.
    let panic_stop = Arc::clone(&controller.stop_flag);
    let panic_tasks = controller.tasks.clone();
    let prev_hook = std::panic::take_hook();
    let prev_shared = Arc::new(prev_hook);
    let prev_call = Arc::clone(&prev_shared);
    std::panic::set_hook(Box::new(move |info| {
        eprintln!("[luxd GUI panic] {info}");
        tracing::error!("GPUI-CE desktop interface panicked: {info}");
        if !panic_stop.swap(true, Ordering::AcqRel) {
            panic_tasks.execute(|srv| srv.halt());
        }
        prev_call(info);
    }));
    let _panic_guard = PanicHookGuard {
        prev: Some(Box::new(move |info| prev_shared(info))),
    };

    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            let default_binds = default_bindings();
            cx.bind_keys(default_binds.as_keybindings(Some(DEFAULT_INPUT_CONTEXT)));

            let close_guard_shutdown = Arc::clone(&shutdown_app);
            cx.on_window_closed(move |cx, _id| {
                if cx.windows().is_empty() {
                    if close_guard_shutdown.is_wait_done() {
                        cx.quit();
                        return;
                    }
                    close_guard_shutdown.initiate();
                    let wait_shutdown = Arc::clone(&close_guard_shutdown);
                    cx.spawn(async move |cx| {
                        while !wait_shutdown.is_wait_done() {
                            cx.background_executor().timer(SHUTDOWN_POLL_INTERVAL).await;
                        }
                        cx.update(|cx| cx.quit());
                    })
                    .detach();
                }
            })
            .detach();

            let (mono_font, ui_font) = detect_fonts(cx);
            let bounds = Bounds::centered(None, size(px(1260.), px(820.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(940.), px(640.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Luxury Core — Minecraft 26.3".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            };

            let shutdown_win = Arc::clone(&shutdown_app);
            let ctrl_win = Arc::clone(&controller_app);
            if let Err(err) = cx.open_window(options, move |window, cx| {
                cx.new(|cx| LuxGui::new(shutdown_win, ctrl_win, mono_font, ui_font, window, cx))
            }) {
                eprintln!("[luxd GUI] Failed to open desktop window: {err:#}");
                tracing::error!(error = %err, "Failed to open GPUI-CE desktop window");
                if let Ok(mut slot) = open_err_app.lock() {
                    *slot = Some(err);
                }
                shutdown_app.initiate();
                cx.quit();
                return;
            }
            cx.activate(true);
        });

    shutdown.finish_or_cleanup();
    if let Ok(mut slot) = open_err.lock()
        && let Some(err) = slot.take()
    {
        return Err(err);
    }
    Ok(())
}

fn detect_fonts(cx: &App) -> (SharedString, Option<SharedString>) {
    let available = cx.text_system().all_font_names();
    let mono = MONO_FONT_CANDIDATES
        .iter()
        .find(|&&cand| available.iter().any(|name| name.eq_ignore_ascii_case(cand)))
        .copied()
        .unwrap_or("Consolas");
    let ui = UI_FONT_CANDIDATES
        .iter()
        .find(|&&cand| available.iter().any(|name| name.eq_ignore_ascii_case(cand)))
        .copied()
        .map(SharedString::from);
    (SharedString::from(mono), ui)
}

fn titlebar_action_btn(
    id: impl Into<ElementId>,
    label: &'static str,
    colors: &GuiColors,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_2p5()
        .py_1()
        .rounded_md()
        .border_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .bg(if active {
            GuiColors::tint(colors.palette.info, 0x26)
        } else {
            colors.bg_elevated
        })
        .border_color(if active {
            colors.info
        } else {
            colors.border_subtle
        })
        .text_color(if active {
            colors.info
        } else {
            colors.text_primary
        })
        .hover(|s| s.bg(colors.bg_hover).border_color(colors.border_strong))
        .child(label)
}

fn settings_toggle_btn(
    id: &'static str,
    label: &'static str,
    active: bool,
    colors: &GuiColors,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1p5()
        .rounded_md()
        .border_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .bg(if active {
            GuiColors::tint(colors.palette.success, 0x24)
        } else {
            colors.bg_elevated
        })
        .border_color(if active {
            colors.success
        } else {
            colors.border_subtle
        })
        .text_color(if active {
            colors.success
        } else {
            colors.text_secondary
        })
        .hover(|s| s.bg(colors.bg_hover))
        .child(label)
}

fn inspector_action_btn(
    id: &'static str,
    label: &'static str,
    colors: &GuiColors,
    is_warn: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .py_1p5()
        .rounded_md()
        .border_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_center()
        .cursor_pointer()
        .bg(if is_warn {
            GuiColors::tint(colors.palette.warning, 0x1E)
        } else {
            colors.bg_elevated
        })
        .border_color(if is_warn {
            colors.warning
        } else {
            colors.border_subtle
        })
        .text_color(if is_warn {
            colors.warning
        } else {
            colors.text_primary
        })
        .hover(|s| s.bg(colors.bg_hover))
        .child(label)
}

fn kv_row(label: &'static str, value: String, mono_font: &SharedString, colors: &GuiColors) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .text_xs()
        .child(div().flex_none().text_color(colors.text_muted).child(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_right()
                .font_family(mono_font.clone())
                .text_color(colors.text_primary)
                .truncate()
                .child(value),
        )
}

fn legend_chip(
    label: &'static str,
    value: String,
    color_hex: u32,
    mono_font: &SharedString,
    colors: &GuiColors,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(colors.bg_elevated)
        .border_1()
        .border_color(colors.border_subtle)
        .text_xs()
        .child(div().size(px(7.)).rounded_full().bg(gpui_rgb(color_hex)))
        .child(div().text_color(colors.text_muted).child(label))
        .child(
            div()
                .font_family(mono_font.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text_primary)
                .child(value),
        )
}

fn map_legend_dot(label: &'static str, color: Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .child(div().size(px(8.)).rounded_full().bg(color))
        .child(label)
}

fn format_log_copy_line(entry: &LogEntry) -> String {
    format!(
        "[{}] [{} / {}]: {}",
        entry.time_hms,
        entry.level.badge().trim(),
        entry.target,
        entry.message
    )
}

fn short_dim(dim: &str) -> String {
    match dim {
        "overworld" => "Overworld".to_string(),
        "the_nether" => "Nether".to_string(),
        "the_end" => "End".to_string(),
        other => other.to_string(),
    }
}

fn dim_name_to_id(dim: &str) -> Option<u16> {
    match dim {
        "overworld" => Some(0),
        "the_nether" => Some(1),
        "the_end" => Some(2),
        _ => None,
    }
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn safe_apply_suggestion(input: &str, sug: &CommandSuggestion) -> String {
    let start = sug.start.min(input.len());
    let end = sug.end.min(input.len()).max(start);
    if input.is_char_boundary(start) && input.is_char_boundary(end) {
        ServerController::apply_suggestion(input, sug)
    } else {
        let safe_start = floor_char_boundary(input, start);
        let safe_end = ceil_char_boundary(input, end).max(safe_start);
        let mut out = String::with_capacity(input.len() + sug.text.len() + 1);
        out.push_str(&input[..safe_start]);
        out.push_str(&sug.text);
        if safe_end < input.len() {
            out.push_str(&input[safe_end..]);
        } else {
            out.push(' ');
        }
        out
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_canvas_label(
    text: String,
    origin: Point<Pixels>,
    font_size: Pixels,
    align: TextAlign,
    align_width: Option<Pixels>,
    color: Hsla,
    mono_font: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() {
        return;
    }
    let run = TextRun {
        len: text.len(),
        font: font(mono_font.clone()),
        color,
        ..Default::default()
    };
    let shaped = window
        .text_system()
        .shape_line(text.into(), font_size, &[run]);
    let _ = shaped.paint(origin, font_size + px(2.), align, align_width, window, cx);
}

#[allow(clippy::too_many_arguments)]
fn paint_dual_series_chart(
    bounds: Bounds<Pixels>,
    vals_a: &[f32],
    color_a_hex: u32,
    fixed_max_a: Option<f32>,
    vals_b: &[f32],
    color_b_hex: u32,
    fixed_max_b: Option<f32>,
    unit_a: &str,
    grid_color: Rgba,
    label_hsla: Hsla,
    bg_surface: Rgba,
    mono_font: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let plot = Bounds::new(
        point(bounds.origin.x + px(4.), bounds.origin.y + px(8.)),
        size(
            (bounds.size.width - px(8.)).max(px(16.)),
            (bounds.size.height - px(16.)).max(px(16.)),
        ),
    );

    // 4 subtle horizontal gridlines
    for i in 0..=3 {
        let frac = i as f32 / 3.0;
        let y = plot.origin.y + plot.size.height * frac;
        window.paint_quad(
            PaintQuad::new(Bounds::new(
                point(plot.origin.x, y),
                size(plot.size.width, px(1.)),
            ))
            .background(grid_color),
        );
    }

    let max_a = fixed_max_a
        .unwrap_or_else(|| vals_a.iter().copied().fold(0.0_f32, f32::max) * 1.15)
        .max(1.0);
    let max_b = fixed_max_b
        .unwrap_or_else(|| vals_b.iter().copied().fold(0.0_f32, f32::max) * 1.15)
        .max(1.0);

    paint_canvas_label(
        format!("{max_a:.0} {unit_a}"),
        point(plot.origin.x + px(2.), plot.origin.y + px(2.)),
        px(10.),
        TextAlign::Left,
        None,
        label_hsla,
        mono_font,
        window,
        cx,
    );
    paint_canvas_label(
        "0".to_string(),
        point(
            plot.origin.x + px(2.),
            plot.origin.y + plot.size.height - px(13.),
        ),
        px(10.),
        TextAlign::Left,
        None,
        label_hsla,
        mono_font,
        window,
        cx,
    );

    paint_series_path(
        plot,
        vals_a,
        max_a,
        color_a_hex,
        0x26,
        px(2.0),
        bg_surface,
        window,
    );
    paint_series_path(
        plot,
        vals_b,
        max_b,
        color_b_hex,
        0x1A,
        px(1.6),
        bg_surface,
        window,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_series_path(
    plot: Bounds<Pixels>,
    values: &[f32],
    max_val: f32,
    color_hex: u32,
    fill_alpha: u8,
    stroke_w: Pixels,
    bg_surface: Rgba,
    window: &mut Window,
) {
    if values.is_empty() {
        return;
    }
    let points: Vec<Point<Pixels>> = if values.len() == 1 {
        let norm = (values[0] / max_val).clamp(0.0, 1.0);
        let y = plot.origin.y + plot.size.height * (1.0 - norm);
        vec![
            point(plot.origin.x, y),
            point(plot.origin.x + plot.size.width, y),
        ]
    } else {
        let step = plot.size.width / (values.len() - 1) as f32;
        values
            .iter()
            .copied()
            .enumerate()
            .map(|(i, v)| {
                let norm = (v / max_val).clamp(0.0, 1.0);
                point(
                    plot.origin.x + step * i as f32,
                    plot.origin.y + plot.size.height * (1.0 - norm),
                )
            })
            .collect()
    };

    let first = points[0];
    let last = points[points.len() - 1];
    let baseline = plot.origin.y + plot.size.height;

    let mut area = PathBuilder::fill();
    area.move_to(point(first.x, baseline));
    for p in &points {
        area.line_to(*p);
    }
    area.line_to(point(last.x, baseline));
    area.close();
    if let Ok(path) = area.build() {
        window.paint_path(path, gpui_rgba(color_hex, fill_alpha));
    }

    let mut line = PathBuilder::stroke(stroke_w);
    line.move_to(first);
    for p in &points[1..] {
        line.line_to(*p);
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, gpui_rgb(color_hex));
    }

    let radius = px(3.5);
    window.paint_quad(
        PaintQuad::new(Bounds::centered_at(last, size(radius * 2., radius * 2.)))
            .background(gpui_rgb(color_hex))
            .corner_radii(radius)
            .border_widths(px(1.5))
            .border_color(bg_surface),
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_region_map(
    bounds: Bounds<Pixels>,
    regions: &[MapRegionTile],
    players: &[PlayerSnapshot],
    selected_region: Option<(u16, i32, i32)>,
    region_blocks: f64,
    palette: ThemePalette,
    mono_font: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let colors = GuiColors::from_palette(palette);
    let plot = bounds.inset(px(8.));
    if plot.size.width < px(40.) || plot.size.height < px(40.) {
        return;
    }

    let mut min_rx = -2_i32;
    let mut max_rx = 2_i32;
    let mut min_rz = -2_i32;
    let mut max_rz = 2_i32;
    for r in regions {
        min_rx = min_rx.min(r.rx - 1);
        max_rx = max_rx.max(r.rx + 1);
        min_rz = min_rz.min(r.rz - 1);
        max_rz = max_rz.max(r.rz + 1);
    }

    let cols = (max_rx - min_rx + 1).max(1) as f32;
    let rows = (max_rz - min_rz + 1).max(1) as f32;
    let cell = (plot.size.width / cols)
        .min(plot.size.height / rows)
        .max(px(16.));
    let grid_w = cell * cols;
    let grid_h = cell * rows;
    let origin_x = plot.origin.x + (plot.size.width - grid_w) * 0.5;
    let origin_y = plot.origin.y + (plot.size.height - grid_h) * 0.5;

    // Subtle background grid
    let total_cols = max_rx - min_rx + 1;
    let total_rows = max_rz - min_rz + 1;
    for c in 0..=total_cols {
        let rx_line = min_rx + c;
        let x = origin_x + cell * c as f32;
        let col = if rx_line == 0 {
            colors.border_strong
        } else {
            colors.border_subtle
        };
        window.paint_quad(
            PaintQuad::new(Bounds::new(point(x, origin_y), size(px(1.), grid_h))).background(col),
        );
    }
    for r in 0..=total_rows {
        let rz_line = min_rz + r;
        let y = origin_y + cell * r as f32;
        let col = if rz_line == 0 {
            colors.border_strong
        } else {
            colors.border_subtle
        };
        window.paint_quad(
            PaintQuad::new(Bounds::new(point(origin_x, y), size(grid_w, px(1.)))).background(col),
        );
    }

    // Paint each spatial region tile
    for reg in regions {
        let gx = (reg.rx - min_rx) as f32;
        let gz = (reg.rz - min_rz) as f32;
        let tile = Bounds::new(
            point(origin_x + cell * gx, origin_y + cell * gz),
            size(cell, cell),
        )
        .inset(px(2.5));

        let is_sel = selected_region == Some((reg.dim_id, reg.rx, reg.rz));
        let (fill, border) = if reg.ticking_now {
            (GuiColors::tint(palette.accent, 0x42), colors.accent)
        } else if !reg.parked {
            (GuiColors::tint(palette.success, 0x2E), colors.success)
        } else {
            (colors.bg_elevated, colors.border_subtle)
        };

        window.paint_quad(
            PaintQuad::new(tile)
                .background(fill)
                .corner_radii(px(5.))
                .border_widths(if is_sel { px(2.) } else { px(1.) })
                .border_color(if is_sel { colors.text_primary } else { border }),
        );

        if cell >= px(34.) {
            paint_canvas_label(
                format!("{},{}", reg.rx, reg.rz),
                point(tile.origin.x + px(4.), tile.origin.y + px(4.)),
                px(10.),
                TextAlign::Left,
                None,
                colors.text_primary_hsla,
                mono_font,
                window,
                cx,
            );
        }
    }

    // Paint live player coordinates over spatial tiles
    for p in players {
        let rfx = (p.pos[0] / region_blocks) as f32;
        let rfz = (p.pos[2] / region_blocks) as f32;
        let px_x = origin_x + cell * (rfx - min_rx as f32);
        let px_y = origin_y + cell * (rfz - min_rz as f32);
        if px_x >= origin_x
            && px_x <= origin_x + grid_w
            && px_y >= origin_y
            && px_y <= origin_y + grid_h
        {
            let radius = px(4.5);
            window.paint_quad(
                PaintQuad::new(Bounds::centered_at(
                    point(px_x, px_y),
                    size(radius * 2., radius * 2.),
                ))
                .background(colors.accent)
                .corner_radii(radius)
                .border_widths(px(1.5))
                .border_color(colors.accent_on_fill),
            );
            paint_canvas_label(
                p.name.clone(),
                point(px_x + px(7.), px_y - px(6.)),
                px(10.),
                TextAlign::Left,
                None,
                colors.text_primary_hsla,
                mono_font,
                window,
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_filter_matches_expected_levels() {
        assert!(LogFilter::All.matches(LogLevel::Trace));
        assert!(!LogFilter::InfoPlus.matches(LogLevel::Debug));
        assert!(LogFilter::InfoPlus.matches(LogLevel::Info));
        assert!(LogFilter::InfoPlus.matches(LogLevel::Console));
        assert!(!LogFilter::WarnPlus.matches(LogLevel::Info));
        assert!(LogFilter::WarnPlus.matches(LogLevel::Error));
        assert!(LogFilter::Cmd.matches(LogLevel::Console));
        assert!(!LogFilter::Cmd.matches(LogLevel::Warn));
    }

    #[test]
    fn safe_apply_suggestion_preserves_utf8_boundaries() {
        let sug = CommandSuggestion {
            text: "creative".to_string(),
            tooltip: None,
            start: 10,
            end: 13,
        };
        assert_eq!(
            safe_apply_suggestion("/gamemode cre", &sug),
            "/gamemode creative "
        );
        let utf8_sug = CommandSuggestion {
            text: "world".to_string(),
            tooltip: None,
            start: 5,
            end: 6,
        };
        let res = safe_apply_suggestion("say П", &utf8_sug);
        assert!(res.starts_with("say "));
        assert!(res.contains("world"));
    }

    #[test]
    fn gui_colors_read_dark_and_light_palettes() {
        let dark = GuiColors::from_palette(ThemePalette::dark());
        let light = GuiColors::from_palette(ThemePalette::light());
        assert!(dark.palette.is_dark);
        assert!(!light.palette.is_dark);
        assert_eq!(dark.tps_hex(20.0, false), ThemePalette::dark().success);
        assert_eq!(light.tps_hex(12.0, false), ThemePalette::light().danger);
        assert_eq!(dark.tps_hex(0.0, true), ThemePalette::dark().info);
    }

    #[test]
    fn dim_helpers_map_vanilla_dimensions() {
        assert_eq!(short_dim("overworld"), "Overworld");
        assert_eq!(short_dim("the_nether"), "Nether");
        assert_eq!(short_dim("the_end"), "End");
        assert_eq!(dim_name_to_id("overworld"), Some(0));
        assert_eq!(dim_name_to_id("the_nether"), Some(1));
        assert_eq!(dim_name_to_id("the_end"), Some(2));
        assert_eq!(dim_name_to_id("custom"), None);
    }
}
