//! Mode 2: Interactive Ratatui TUI (`--tui`).
//! Warm charcoal & terracotta Claude Code aesthetic, zero acid/neon hues,
//! full keyboard + mouse ergonomics, live Brigadier autocomplete, and safe terminal restoration.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use lux_server::ThreadingMode;
use lux_server::main_loop::RunningServer;
use lux_server::ui_bridge::{
    CommandSuggestion, LogEntry, LogLevel, PlayerSnapshot, ServerController,
    ServerTelemetrySnapshot, format_mc_day_time, format_uptime,
};
use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Clear, HighlightSpacing, List, ListItem, ListState,
    Paragraph, Row, Scrollbar, ScrollbarOrientation, ScrollbarState, Table, TableState,
};

use super::theme::{ThemePalette, tui_rgb};

const MAX_LOCAL_LOGS: usize = 4000;
const MAX_CMD_HISTORY: usize = 200;
const MAX_SUGGESTIONS_SHOWN: usize = 8;
const TELEMETRY_INTERVAL: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(40);

/// RAII guard restoring mouse capture, raw mode, and alternate screen on exit or panic.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(io::stdout(), DisableMouseCapture);
        ratatui::restore();
    }
}

/// Pre-converted Ratatui RGB colors derived exclusively from `ThemePalette::dark()`.
#[derive(Clone, Copy)]
struct Colors {
    bg_canvas: Color,
    bg_sidebar: Color,
    bg_surface: Color,
    bg_elevated: Color,
    bg_hover: Color,
    bg_selected: Color,
    border_subtle: Color,
    border_strong: Color,
    text_primary: Color,
    text_secondary: Color,
    text_muted: Color,
    accent: Color,
    accent_on_fill: Color,
    success: Color,
    warning: Color,
    danger: Color,
    info: Color,
}

impl Colors {
    const fn from_dark_palette() -> Self {
        let p = ThemePalette::dark();
        Self {
            bg_canvas: tui_rgb(p.bg_canvas),
            bg_sidebar: tui_rgb(p.bg_sidebar),
            bg_surface: tui_rgb(p.bg_surface),
            bg_elevated: tui_rgb(p.bg_elevated),
            bg_hover: tui_rgb(p.bg_hover),
            // Stronger warm terracotta & border contrast so legacy Windows conhost renders panels crisply.
            bg_selected: tui_rgb(0x47332A),
            border_subtle: tui_rgb(0x48443E),
            border_strong: tui_rgb(0x6C665C),
            text_primary: tui_rgb(p.text_primary),
            text_secondary: tui_rgb(p.text_secondary),
            text_muted: tui_rgb(p.text_muted),
            accent: tui_rgb(p.accent),
            accent_on_fill: tui_rgb(p.accent_on_fill),
            success: tui_rgb(p.success),
            warning: tui_rgb(p.warning),
            danger: tui_rgb(p.danger),
            info: tui_rgb(p.info),
        }
    }

    fn tps_color(&self, tps: f64, frozen: bool) -> Color {
        if frozen {
            self.info
        } else if tps >= 19.0 {
            self.success
        } else if tps >= 15.0 {
            self.warning
        } else {
            self.danger
        }
    }

    fn mspt_color(&self, mspt: f64) -> Color {
        if mspt <= 20.0 {
            self.success
        } else if mspt <= 45.0 {
            self.warning
        } else {
            self.danger
        }
    }

    fn ping_color(&self, ping: i32) -> Color {
        if ping < 80 {
            self.success
        } else if ping < 180 {
            self.warning
        } else {
            self.danger
        }
    }

    fn level_color(&self, level: LogLevel) -> Color {
        match level {
            LogLevel::Trace => self.text_muted,
            LogLevel::Debug => self.info,
            LogLevel::Info => self.success,
            LogLevel::Warn => self.warning,
            LogLevel::Error => self.danger,
            LogLevel::Console => self.accent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Console,
    Players,
    Regions,
    Config,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Console, Self::Players, Self::Regions, Self::Config];

    const fn label(self) -> &'static str {
        match self {
            Self::Console => "[1] Console",
            Self::Players => "[2] Players",
            Self::Regions => "[3] Regions",
            Self::Config => "[4] Config & Keys",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Console => 0,
            Self::Players => 1,
            Self::Regions => 2,
            Self::Config => 3,
        }
    }

    const fn from_index(idx: usize) -> Self {
        match idx % 4 {
            0 => Self::Console,
            1 => Self::Players,
            2 => Self::Regions,
            _ => Self::Config,
        }
    }

    const fn prev(self) -> Self {
        Self::from_index((self.index() + 3) % 4)
    }

    const fn next(self) -> Self {
        Self::from_index((self.index() + 1) % 4)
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

    const fn next(self) -> Self {
        match self {
            Self::All => Self::InfoPlus,
            Self::InfoPlus => Self::WarnPlus,
            Self::WarnPlus => Self::Cmd,
            Self::Cmd => Self::All,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GlobalAction {
    SaveAll,
    Reload,
    ToggleAutosave,
    ToggleFreeze,
    RequestStop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayerAction {
    ToggleOp,
    ToggleMode,
    TpSpawn,
    Kick,
}

#[derive(Default)]
struct Hitboxes {
    tabs: Vec<(Rect, Tab)>,
    header_actions: Vec<(Rect, GlobalAction)>,
    log_filters: Vec<(Rect, LogFilter)>,
    log_search_btn: Option<Rect>,
    log_live_btn: Option<Rect>,
    log_area: Option<Rect>,
    sidebar_players: Vec<(Rect, String)>,
    sidebar_autosave: Option<Rect>,
    players_rows: Option<(Rect, usize)>,
    player_actions: Vec<(Rect, PlayerAction)>,
    regions_rows: Option<(Rect, usize)>,
    config_controls: Vec<(Rect, GlobalAction)>,
    autocomplete_items: Vec<(Rect, usize)>,
    stop_confirm_yes: Option<Rect>,
    stop_confirm_no: Option<Rect>,
    composer_area: Option<Rect>,
}

impl Hitboxes {
    fn clear(&mut self) {
        self.tabs.clear();
        self.header_actions.clear();
        self.log_filters.clear();
        self.log_search_btn = None;
        self.log_live_btn = None;
        self.log_area = None;
        self.sidebar_players.clear();
        self.sidebar_autosave = None;
        self.players_rows = None;
        self.player_actions.clear();
        self.regions_rows = None;
        self.config_controls.clear();
        self.autocomplete_items.clear();
        self.stop_confirm_yes = None;
        self.stop_confirm_no = None;
        self.composer_area = None;
    }
}

#[derive(Clone, PartialEq, Eq)]
struct WrappedCacheKey {
    width: usize,
    filter: LogFilter,
    query_lower: String,
    generation: u64,
}

#[derive(Default)]
struct WrappedLogCache {
    key: Option<WrappedCacheKey>,
    lines: Vec<Line<'static>>,
    matched_entries: usize,
}

struct TuiApp {
    controller: Arc<ServerController>,
    colors: Colors,
    tab: Tab,
    telemetry: ServerTelemetrySnapshot,
    last_telemetry_at: Instant,
    was_stopping: bool,

    // Log stream state
    logs: Vec<LogEntry>,
    last_log_seq: u64,
    last_log_version: u64,
    logs_generation: u64,
    log_filter: LogFilter,
    search_active: bool,
    search_query: String,
    search_cursor: usize,
    follow_tail: bool,
    log_scroll: usize,
    log_viewport_height: usize,
    wrapped_cache: WrappedLogCache,

    // Command composer & Brigadier autocomplete
    input: String,
    cursor_byte: usize,
    input_scroll_cols: usize,
    history: Vec<String>,
    history_idx: Option<usize>,
    history_draft: String,
    suggestions: Vec<CommandSuggestion>,
    suggestion_idx: usize,

    // Interactive table state
    players_state: TableState,
    selected_player_uuid: Option<String>,
    regions_state: TableState,

    // Shutdown confirmation modal
    stop_confirm_open: bool,

    // Mouse hitboxes & render flag
    hitboxes: Hitboxes,
    dirty: bool,
}

impl TuiApp {
    fn new(controller: Arc<ServerController>) -> Self {
        let telemetry = controller.sample_telemetry();
        let was_stopping = telemetry.stopping;
        let mut app = Self {
            controller,
            colors: Colors::from_dark_palette(),
            tab: Tab::Console,
            telemetry,
            last_telemetry_at: Instant::now(),
            was_stopping,
            logs: Vec::with_capacity(512),
            last_log_seq: 0,
            last_log_version: u64::MAX,
            logs_generation: 0,
            log_filter: LogFilter::All,
            search_active: false,
            search_query: String::new(),
            search_cursor: 0,
            follow_tail: true,
            log_scroll: 0,
            log_viewport_height: 16,
            wrapped_cache: WrappedLogCache::default(),
            input: String::new(),
            cursor_byte: 0,
            input_scroll_cols: 0,
            history: Vec::new(),
            history_idx: None,
            history_draft: String::new(),
            suggestions: Vec::new(),
            suggestion_idx: 0,
            players_state: TableState::default(),
            selected_player_uuid: None,
            regions_state: TableState::default(),
            stop_confirm_open: false,
            hitboxes: Hitboxes::default(),
            dirty: true,
        };
        app.sync_logs();
        app.reconcile_table_selections();
        app
    }

    fn sync_logs(&mut self) {
        let ver = self.controller.logs.version();
        if ver == self.last_log_version {
            return;
        }
        self.last_log_version = ver;
        let prev_seq = self.last_log_seq;
        let new_seq = self
            .controller
            .logs
            .snapshot_since(prev_seq, &mut self.logs);
        self.last_log_seq = new_seq;
        if self.logs.len() > MAX_LOCAL_LOGS {
            let excess = self.logs.len() - MAX_LOCAL_LOGS;
            self.logs.drain(..excess);
        }
        if new_seq != prev_seq {
            self.logs_generation = self.logs_generation.wrapping_add(1);
            self.dirty = true;
        }
    }

    fn refresh_telemetry(&mut self, force: bool) {
        let now = Instant::now();
        if !force && now.duration_since(self.last_telemetry_at) < TELEMETRY_INTERVAL {
            return;
        }
        self.telemetry = self.controller.sample_telemetry();
        self.last_telemetry_at = now;
        if self.telemetry.stopping != self.was_stopping {
            self.was_stopping = self.telemetry.stopping;
        }
        self.reconcile_table_selections();
        self.dirty = true;
    }

    fn reconcile_table_selections(&mut self) {
        if self.telemetry.players.is_empty() {
            self.players_state.select(None);
            self.selected_player_uuid = None;
        } else if let Some(ref uuid) = self.selected_player_uuid
            && let Some(pos) = self.telemetry.players.iter().position(|p| &p.uuid == uuid)
        {
            self.players_state.select(Some(pos));
        } else {
            let idx = self
                .players_state
                .selected()
                .map(|i| i.min(self.telemetry.players.len() - 1))
                .unwrap_or(0);
            self.players_state.select(Some(idx));
            self.selected_player_uuid = Some(self.telemetry.players[idx].uuid.clone());
        }

        if self.telemetry.regions.is_empty() {
            self.regions_state.select(None);
        } else {
            let idx = self
                .regions_state
                .selected()
                .map(|i| i.min(self.telemetry.regions.len() - 1))
                .unwrap_or(0);
            self.regions_state.select(Some(idx));
        }
    }

    fn selected_player(&self) -> Option<&PlayerSnapshot> {
        let idx = self.players_state.selected()?;
        self.telemetry.players.get(idx)
    }

    fn is_player_op(&self, player: &PlayerSnapshot) -> bool {
        let adm = self.controller.observe.admin.read();
        adm.ops.values().any(|op| {
            op.uuid.to_string().eq_ignore_ascii_case(&player.uuid)
                || op.name.eq_ignore_ascii_case(&player.name)
        })
    }

    fn refresh_suggestions(&mut self) {
        if self.input.is_empty() {
            self.suggestions.clear();
            self.suggestion_idx = 0;
            return;
        }
        self.suggestions = self.controller.suggest(&self.input);
        if self.suggestions.is_empty() {
            self.suggestion_idx = 0;
        } else {
            let shown = self.suggestions.len().min(MAX_SUGGESTIONS_SHOWN);
            self.suggestion_idx %= shown;
        }
    }

    fn apply_selected_suggestion(&mut self, idx: usize) {
        let Some(sug) = self.suggestions.get(idx).cloned() else {
            return;
        };
        let next = safe_apply_suggestion(&self.input, &sug);
        self.input = next;
        self.cursor_byte = self.input.len();
        self.history_idx = None;
        self.refresh_suggestions();
        self.dirty = true;
    }

    fn submit_command(&mut self) {
        let cmd = self.input.trim().to_string();
        self.input.clear();
        self.cursor_byte = 0;
        self.input_scroll_cols = 0;
        self.history_idx = None;
        self.history_draft.clear();
        self.suggestions.clear();
        self.suggestion_idx = 0;
        self.dirty = true;

        if cmd.is_empty() {
            return;
        }
        if self.history.last() != Some(&cmd) {
            self.history.push(cmd.clone());
            if self.history.len() > MAX_CMD_HISTORY {
                self.history.remove(0);
            }
        }
        if cmd.eq_ignore_ascii_case("clear") {
            self.logs.clear();
            self.logs_generation = self.logs_generation.wrapping_add(1);
            self.wrapped_cache.key = None;
            self.follow_tail = true;
            self.log_scroll = 0;
            return;
        }
        self.follow_tail = true;
        self.controller.execute_command(&cmd);
        self.sync_logs();
    }

    fn trigger_global_action(&mut self, action: GlobalAction) {
        match action {
            GlobalAction::SaveAll => self.controller.save_all(),
            GlobalAction::Reload => self.controller.reload_datapacks(),
            GlobalAction::ToggleAutosave => self.controller.toggle_autosave(),
            GlobalAction::ToggleFreeze => self.controller.toggle_freeze(),
            GlobalAction::RequestStop => {
                if !self.controller.is_stopping() {
                    self.stop_confirm_open = true;
                }
            }
        }
        self.sync_logs();
        self.refresh_telemetry(true);
    }

    fn trigger_player_action(&mut self, action: PlayerAction) {
        let Some(player) = self.selected_player().cloned() else {
            return;
        };
        match action {
            PlayerAction::ToggleOp => {
                let currently_op = self.is_player_op(&player);
                self.controller.op_player(&player.name, !currently_op);
            }
            PlayerAction::ToggleMode => {
                let next_mode = if player.game_mode.eq_ignore_ascii_case("creative") {
                    "survival"
                } else {
                    "creative"
                };
                self.controller.set_player_gamemode(&player.name, next_mode);
            }
            PlayerAction::TpSpawn => {
                self.controller.tp_player_spawn(&player.name);
            }
            PlayerAction::Kick => {
                self.controller
                    .kick_player(&player.name, Some("Kicked from server TUI"));
            }
        }
        self.sync_logs();
        self.refresh_telemetry(true);
    }

    fn scroll_logs_up(&mut self, lines: usize) {
        let max_scroll = self
            .wrapped_cache
            .lines
            .len()
            .saturating_sub(self.log_viewport_height.max(1));
        if self.follow_tail {
            self.log_scroll = max_scroll;
            self.follow_tail = false;
        }
        self.log_scroll = self.log_scroll.saturating_sub(lines);
        self.dirty = true;
    }

    fn scroll_logs_down(&mut self, lines: usize) {
        let max_scroll = self
            .wrapped_cache
            .lines
            .len()
            .saturating_sub(self.log_viewport_height.max(1));
        if self.follow_tail {
            self.log_scroll = max_scroll;
            return;
        }
        self.log_scroll = self.log_scroll.saturating_add(lines).min(max_scroll);
        if self.log_scroll >= max_scroll {
            self.follow_tail = true;
        }
        self.dirty = true;
    }

    fn resume_live_tail(&mut self) {
        self.follow_tail = true;
        let max_scroll = self
            .wrapped_cache
            .lines
            .len()
            .saturating_sub(self.log_viewport_height.max(1));
        self.log_scroll = max_scroll;
        self.dirty = true;
    }

    fn move_player_selection(&mut self, delta: isize) {
        let len = self.telemetry.players.len();
        if len == 0 {
            return;
        }
        let cur = self.players_state.selected().unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, (len - 1) as isize) as usize;
        self.players_state.select(Some(next));
        self.selected_player_uuid = Some(self.telemetry.players[next].uuid.clone());
        self.dirty = true;
    }

    fn move_region_selection(&mut self, delta: isize) {
        let len = self.telemetry.regions.len();
        if len == 0 {
            return;
        }
        let cur = self.regions_state.selected().unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, (len - 1) as isize) as usize;
        self.regions_state.select(Some(next));
        self.dirty = true;
    }

    fn browse_history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        match self.history_idx {
            None => {
                self.history_draft = self.input.clone();
                let idx = self.history.len() - 1;
                self.history_idx = Some(idx);
                self.input = self.history[idx].clone();
            }
            Some(0) => {}
            Some(idx) => {
                let prev = idx - 1;
                self.history_idx = Some(prev);
                self.input = self.history[prev].clone();
            }
        }
        self.cursor_byte = self.input.len();
        self.refresh_suggestions();
        self.dirty = true;
    }

    fn browse_history_next(&mut self) {
        let Some(idx) = self.history_idx else {
            return;
        };
        if idx + 1 < self.history.len() {
            let next = idx + 1;
            self.history_idx = Some(next);
            self.input = self.history[next].clone();
        } else {
            self.history_idx = None;
            self.input = std::mem::take(&mut self.history_draft);
        }
        self.cursor_byte = self.input.len();
        self.refresh_suggestions();
        self.dirty = true;
    }

    /// Handles a key event. Returns `Ok(true)` if the TUI loop should exit immediately.
    fn handle_key(&mut self, key: KeyEvent) -> Result<bool> {
        if key.kind == KeyEventKind::Release {
            return Ok(false);
        }

        let has_ctrl = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        let has_alt = key.modifiers.contains(KeyModifiers::ALT)
            && !key.modifiers.contains(KeyModifiers::CONTROL);

        // Ctrl+C and F10 handle 2-step graceful shutdown or early exit while stopping.
        if (has_ctrl && matches!(key.code, KeyCode::Char('c' | 'C'))) || key.code == KeyCode::F(10)
        {
            if self.controller.is_stopping() {
                if has_ctrl {
                    return Ok(true);
                }
                return Ok(false);
            }
            if self.stop_confirm_open {
                self.stop_confirm_open = false;
                self.controller.request_stop();
                self.sync_logs();
                self.refresh_telemetry(true);
            } else {
                self.stop_confirm_open = true;
                self.dirty = true;
            }
            return Ok(false);
        }

        if self.stop_confirm_open {
            if key.code == KeyCode::Esc {
                self.stop_confirm_open = false;
                self.dirty = true;
            }
            return Ok(false);
        }

        // Global Alt+1..4 tab switches always take priority.
        if has_alt {
            match key.code {
                KeyCode::Char('1') => {
                    self.tab = Tab::Console;
                    self.dirty = true;
                    return Ok(false);
                }
                KeyCode::Char('2') => {
                    self.tab = Tab::Players;
                    self.dirty = true;
                    return Ok(false);
                }
                KeyCode::Char('3') => {
                    self.tab = Tab::Regions;
                    self.dirty = true;
                    return Ok(false);
                }
                KeyCode::Char('4') => {
                    self.tab = Tab::Config;
                    self.dirty = true;
                    return Ok(false);
                }
                _ => {}
            }
        }

        // Global server controls & view keys.
        match key.code {
            KeyCode::F(1) => {
                self.tab = Tab::Console;
                self.dirty = true;
                return Ok(false);
            }
            KeyCode::F(2) => {
                if self.tab == Tab::Players && self.selected_player().is_some() {
                    self.trigger_player_action(PlayerAction::ToggleOp);
                } else {
                    self.tab = Tab::Players;
                    self.dirty = true;
                }
                return Ok(false);
            }
            KeyCode::F(3) => {
                if self.tab == Tab::Players && self.selected_player().is_some() {
                    self.trigger_player_action(PlayerAction::ToggleMode);
                } else {
                    self.tab = Tab::Regions;
                    self.dirty = true;
                }
                return Ok(false);
            }
            KeyCode::F(4) => {
                if self.tab == Tab::Players && self.selected_player().is_some() {
                    self.trigger_player_action(PlayerAction::TpSpawn);
                } else {
                    self.tab = Tab::Config;
                    self.dirty = true;
                }
                return Ok(false);
            }
            KeyCode::F(5) => {
                self.trigger_global_action(GlobalAction::SaveAll);
                return Ok(false);
            }
            KeyCode::F(6) => {
                self.trigger_global_action(GlobalAction::Reload);
                return Ok(false);
            }
            KeyCode::F(7) => {
                self.trigger_global_action(GlobalAction::ToggleAutosave);
                return Ok(false);
            }
            KeyCode::F(8) => {
                self.trigger_global_action(GlobalAction::ToggleFreeze);
                return Ok(false);
            }
            KeyCode::F(9) if self.tab == Tab::Players => {
                self.trigger_player_action(PlayerAction::Kick);
                return Ok(false);
            }
            _ => {}
        }

        // Log search toggle & log level cycle.
        if has_ctrl && matches!(key.code, KeyCode::Char('f' | 'F')) {
            self.tab = Tab::Console;
            self.search_active = !self.search_active;
            self.search_cursor = self.search_query.len();
            self.dirty = true;
            return Ok(false);
        }
        if has_ctrl && matches!(key.code, KeyCode::Char('l' | 'L')) {
            self.log_filter = self.log_filter.next();
            self.dirty = true;
            return Ok(false);
        }

        // Route input to search bar when live log search is active.
        if self.search_active && self.tab == Tab::Console {
            return self.handle_search_key(key, has_ctrl);
        }

        // View scrolling / table navigation shortcuts.
        match key.code {
            KeyCode::PageUp => {
                let step = self.log_viewport_height.saturating_sub(2).max(1);
                match self.tab {
                    Tab::Console => self.scroll_logs_up(step),
                    Tab::Players => self.move_player_selection(-5),
                    Tab::Regions => self.move_region_selection(-8),
                    Tab::Config => {}
                }
                return Ok(false);
            }
            KeyCode::PageDown => {
                let step = self.log_viewport_height.saturating_sub(2).max(1);
                match self.tab {
                    Tab::Console => self.scroll_logs_down(step),
                    Tab::Players => self.move_player_selection(5),
                    Tab::Regions => self.move_region_selection(8),
                    Tab::Config => {}
                }
                return Ok(false);
            }
            KeyCode::Up if has_ctrl => {
                match self.tab {
                    Tab::Console => self.scroll_logs_up(3),
                    Tab::Players => self.move_player_selection(-1),
                    Tab::Regions => self.move_region_selection(-1),
                    Tab::Config => {}
                }
                return Ok(false);
            }
            KeyCode::Down if has_ctrl => {
                match self.tab {
                    Tab::Console => self.scroll_logs_down(3),
                    Tab::Players => self.move_player_selection(1),
                    Tab::Regions => self.move_region_selection(1),
                    Tab::Config => {}
                }
                return Ok(false);
            }
            KeyCode::End if has_ctrl || (self.input.is_empty() && self.tab == Tab::Console) => {
                if self.tab == Tab::Console {
                    self.resume_live_tail();
                }
                return Ok(false);
            }
            _ => {}
        }

        // Autocomplete popup interactions.
        let popup_len = self.suggestions.len().min(MAX_SUGGESTIONS_SHOWN);
        if popup_len > 0 {
            if key.code == KeyCode::BackTab
                || (has_ctrl && matches!(key.code, KeyCode::Char('p' | 'P')))
            {
                self.suggestion_idx = (self.suggestion_idx + popup_len - 1) % popup_len;
                self.dirty = true;
                return Ok(false);
            }
            if has_ctrl && matches!(key.code, KeyCode::Char('n' | 'N')) {
                self.suggestion_idx = (self.suggestion_idx + 1) % popup_len;
                self.dirty = true;
                return Ok(false);
            }
            if key.code == KeyCode::Tab {
                self.apply_selected_suggestion(self.suggestion_idx);
                return Ok(false);
            }
            if key.code == KeyCode::Esc {
                self.suggestions.clear();
                self.suggestion_idx = 0;
                self.dirty = true;
                return Ok(false);
            }
        } else if key.code == KeyCode::Tab {
            self.suggestions = self.controller.suggest(&self.input);
            self.suggestion_idx = 0;
            self.dirty = true;
            return Ok(false);
        } else if key.code == KeyCode::Esc && !self.search_query.is_empty() {
            self.search_query.clear();
            self.search_cursor = 0;
            self.dirty = true;
            return Ok(false);
        }

        // Tab switching with Ctrl+Left / Ctrl+Right when input is empty; otherwise word jump.
        if has_ctrl && key.code == KeyCode::Left {
            if self.input.is_empty() {
                self.tab = self.tab.prev();
            } else {
                self.cursor_byte = prev_word_boundary(&self.input, self.cursor_byte);
            }
            self.dirty = true;
            return Ok(false);
        }
        if has_ctrl && key.code == KeyCode::Right {
            if self.input.is_empty() {
                self.tab = self.tab.next();
            } else {
                self.cursor_byte = next_word_boundary(&self.input, self.cursor_byte);
            }
            self.dirty = true;
            return Ok(false);
        }

        // Composer line editing, cursor movement, and history / table Up-Down.
        match key.code {
            KeyCode::Left => {
                self.cursor_byte = prev_char_boundary(&self.input, self.cursor_byte);
                self.dirty = true;
            }
            KeyCode::Right => {
                self.cursor_byte = next_char_boundary(&self.input, self.cursor_byte);
                self.dirty = true;
            }
            KeyCode::Home => {
                self.cursor_byte = 0;
                self.dirty = true;
            }
            KeyCode::End => {
                self.cursor_byte = self.input.len();
                self.dirty = true;
            }
            KeyCode::Up => {
                let table_nav = self.input.is_empty() && self.history_idx.is_none();
                if table_nav && self.tab == Tab::Players && !self.telemetry.players.is_empty() {
                    self.move_player_selection(-1);
                } else if table_nav
                    && self.tab == Tab::Regions
                    && !self.telemetry.regions.is_empty()
                {
                    self.move_region_selection(-1);
                } else {
                    self.browse_history_prev();
                }
            }
            KeyCode::Down => {
                let table_nav = self.input.is_empty() && self.history_idx.is_none();
                if table_nav && self.tab == Tab::Players && !self.telemetry.players.is_empty() {
                    self.move_player_selection(1);
                } else if table_nav
                    && self.tab == Tab::Regions
                    && !self.telemetry.regions.is_empty()
                {
                    self.move_region_selection(1);
                } else {
                    self.browse_history_next();
                }
            }
            KeyCode::Char('u' | 'U') if has_ctrl => {
                self.input.clear();
                self.cursor_byte = 0;
                self.input_scroll_cols = 0;
                self.history_idx = None;
                self.refresh_suggestions();
                self.dirty = true;
            }
            KeyCode::Char('w' | 'W') if has_ctrl => {
                if self.cursor_byte > 0 {
                    let prev = prev_word_boundary(&self.input, self.cursor_byte);
                    self.input.drain(prev..self.cursor_byte);
                    self.cursor_byte = prev;
                    self.history_idx = None;
                    self.refresh_suggestions();
                    self.dirty = true;
                }
            }
            KeyCode::Backspace => {
                if self.cursor_byte > 0 {
                    let prev = prev_char_boundary(&self.input, self.cursor_byte);
                    self.input.drain(prev..self.cursor_byte);
                    self.cursor_byte = prev;
                    self.history_idx = None;
                    self.refresh_suggestions();
                    self.dirty = true;
                }
            }
            KeyCode::Delete => {
                if self.cursor_byte < self.input.len() {
                    let next = next_char_boundary(&self.input, self.cursor_byte);
                    self.input.drain(self.cursor_byte..next);
                    self.history_idx = None;
                    self.refresh_suggestions();
                    self.dirty = true;
                }
            }
            KeyCode::Enter => {
                self.submit_command();
            }
            KeyCode::Char(ch) if !has_ctrl && !has_alt => {
                self.input.insert(self.cursor_byte, ch);
                self.cursor_byte += ch.len_utf8();
                self.history_idx = None;
                self.refresh_suggestions();
                self.dirty = true;
            }
            _ => {}
        }

        Ok(false)
    }

    fn handle_search_key(&mut self, key: KeyEvent, has_ctrl: bool) -> Result<bool> {
        let has_alt = key.modifiers.contains(KeyModifiers::ALT)
            && !key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                self.search_active = false;
                self.search_query.clear();
                self.search_cursor = 0;
                self.dirty = true;
            }
            KeyCode::Enter => {
                self.search_active = false;
                self.dirty = true;
            }
            KeyCode::Left => {
                self.search_cursor = prev_char_boundary(&self.search_query, self.search_cursor);
                self.dirty = true;
            }
            KeyCode::Right => {
                self.search_cursor = next_char_boundary(&self.search_query, self.search_cursor);
                self.dirty = true;
            }
            KeyCode::Home => {
                self.search_cursor = 0;
                self.dirty = true;
            }
            KeyCode::End => {
                self.search_cursor = self.search_query.len();
                self.dirty = true;
            }
            KeyCode::Char('u' | 'U') if has_ctrl => {
                self.search_query.clear();
                self.search_cursor = 0;
                self.dirty = true;
            }
            KeyCode::Backspace => {
                if self.search_cursor > 0 {
                    let prev = prev_char_boundary(&self.search_query, self.search_cursor);
                    self.search_query.drain(prev..self.search_cursor);
                    self.search_cursor = prev;
                    self.dirty = true;
                }
            }
            KeyCode::Delete => {
                if self.search_cursor < self.search_query.len() {
                    let next = next_char_boundary(&self.search_query, self.search_cursor);
                    self.search_query.drain(self.search_cursor..next);
                    self.dirty = true;
                }
            }
            KeyCode::Char(ch) if !has_ctrl && !has_alt => {
                self.search_query.insert(self.search_cursor, ch);
                self.search_cursor += ch.len_utf8();
                self.dirty = true;
            }
            _ => {}
        }
        Ok(false)
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        let pos = Position::new(mouse.column, mouse.row);

        match mouse.kind {
            MouseEventKind::ScrollUp => {
                if self.stop_confirm_open {
                    return;
                }
                match self.tab {
                    Tab::Console => {
                        if self.hitboxes.log_area.is_some_and(|r| r.contains(pos)) {
                            self.scroll_logs_up(3);
                        }
                    }
                    Tab::Players => {
                        self.move_player_selection(-1);
                    }
                    Tab::Regions => {
                        self.move_region_selection(-1);
                    }
                    Tab::Config => {}
                }
            }
            MouseEventKind::ScrollDown => {
                if self.stop_confirm_open {
                    return;
                }
                match self.tab {
                    Tab::Console => {
                        if self.hitboxes.log_area.is_some_and(|r| r.contains(pos)) {
                            self.scroll_logs_down(3);
                        }
                    }
                    Tab::Players => {
                        self.move_player_selection(1);
                    }
                    Tab::Regions => {
                        self.move_region_selection(1);
                    }
                    Tab::Config => {}
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if self.stop_confirm_open {
                    if self
                        .hitboxes
                        .stop_confirm_yes
                        .is_some_and(|r| r.contains(pos))
                    {
                        self.stop_confirm_open = false;
                        self.controller.request_stop();
                        self.sync_logs();
                        self.refresh_telemetry(true);
                    } else if self
                        .hitboxes
                        .stop_confirm_no
                        .is_some_and(|r| r.contains(pos))
                    {
                        self.stop_confirm_open = false;
                        self.dirty = true;
                    }
                    return;
                }

                // Autocomplete popup click takes priority over background widgets.
                for &(rect, idx) in &self.hitboxes.autocomplete_items {
                    if rect.contains(pos) {
                        self.apply_selected_suggestion(idx);
                        return;
                    }
                }

                // Composer click returns focus from search bar.
                if self.hitboxes.composer_area.is_some_and(|r| r.contains(pos)) {
                    if self.search_active {
                        self.search_active = false;
                        self.dirty = true;
                    }
                    return;
                }

                // Header tabs.
                for &(rect, tab) in &self.hitboxes.tabs {
                    if rect.contains(pos) {
                        self.tab = tab;
                        self.dirty = true;
                        return;
                    }
                }

                // Header quick action hints.
                for &(rect, action) in &self.hitboxes.header_actions {
                    if rect.contains(pos) {
                        self.trigger_global_action(action);
                        return;
                    }
                }

                // View-specific hitboxes.
                match self.tab {
                    Tab::Console => self.handle_console_mouse_click(pos),
                    Tab::Players => self.handle_players_mouse_click(pos),
                    Tab::Regions => self.handle_regions_mouse_click(pos),
                    Tab::Config => self.handle_config_mouse_click(pos),
                }
            }
            _ => {}
        }
    }

    fn handle_console_mouse_click(&mut self, pos: Position) {
        for &(rect, filter) in &self.hitboxes.log_filters {
            if rect.contains(pos) {
                self.log_filter = filter;
                self.dirty = true;
                return;
            }
        }
        if self
            .hitboxes
            .log_search_btn
            .is_some_and(|r| r.contains(pos))
        {
            self.search_active = !self.search_active;
            self.search_cursor = self.search_query.len();
            self.dirty = true;
            return;
        }
        if self.hitboxes.log_live_btn.is_some_and(|r| r.contains(pos)) {
            self.resume_live_tail();
            return;
        }
        if self
            .hitboxes
            .sidebar_autosave
            .is_some_and(|r| r.contains(pos))
        {
            self.trigger_global_action(GlobalAction::ToggleAutosave);
            return;
        }
        for (rect, uuid) in &self.hitboxes.sidebar_players {
            if rect.contains(pos) {
                self.selected_player_uuid = Some(uuid.clone());
                self.tab = Tab::Players;
                self.reconcile_table_selections();
                self.dirty = true;
                return;
            }
        }
    }

    fn handle_players_mouse_click(&mut self, pos: Position) {
        if let Some((rows_rect, offset)) = self.hitboxes.players_rows
            && rows_rect.contains(pos)
        {
            let rel = usize::from(pos.y.saturating_sub(rows_rect.y));
            let idx = offset + rel;
            if idx < self.telemetry.players.len() {
                self.players_state.select(Some(idx));
                self.selected_player_uuid = Some(self.telemetry.players[idx].uuid.clone());
                self.dirty = true;
            }
            return;
        }
        for &(rect, action) in &self.hitboxes.player_actions {
            if rect.contains(pos) {
                self.trigger_player_action(action);
                return;
            }
        }
    }

    fn handle_regions_mouse_click(&mut self, pos: Position) {
        if let Some((rows_rect, offset)) = self.hitboxes.regions_rows
            && rows_rect.contains(pos)
        {
            let rel = usize::from(pos.y.saturating_sub(rows_rect.y));
            let idx = offset + rel;
            if idx < self.telemetry.regions.len() {
                self.regions_state.select(Some(idx));
                self.dirty = true;
            }
        }
    }

    fn handle_config_mouse_click(&mut self, pos: Position) {
        for &(rect, action) in &self.hitboxes.config_controls {
            if rect.contains(pos) {
                self.trigger_global_action(action);
                return;
            }
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        self.hitboxes.clear();
        let area = frame.area();
        if area.width == 0 || area.height == 0 {
            return;
        }

        // Fill base warm charcoal backdrop cleanly.
        frame.render_widget(
            Block::default().style(Style::default().bg(self.colors.bg_canvas)),
            area,
        );

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(4),
                Constraint::Min(5),
                Constraint::Length(3),
            ])
            .split(area);

        self.render_header(frame, chunks[0]);

        match self.tab {
            Tab::Console => self.render_console_view(frame, chunks[1]),
            Tab::Players => self.render_players_view(frame, chunks[1]),
            Tab::Regions => self.render_regions_view(frame, chunks[1]),
            Tab::Config => self.render_config_view(frame, chunks[1]),
        }

        self.render_composer(frame, chunks[2]);

        if !self.suggestions.is_empty() && !self.stop_confirm_open {
            self.render_autocomplete_popup(frame, area, chunks[2]);
        }

        if self.stop_confirm_open {
            self.render_stop_confirm_modal(frame, area);
        }
    }

    fn render_header(&mut self, frame: &mut Frame, area: Rect) {
        let c = self.colors;
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(area);

        // --- Line 1: Identity, state pill, engine, listen addr | right-aligned uptime & MC clock ---
        frame.render_widget(
            Block::default().style(Style::default().bg(c.bg_surface)),
            rows[0],
        );
        let (day, tod) = format_mc_day_time(self.telemetry.day_time);
        let uptime = format_uptime(self.telemetry.uptime_secs);
        let right_text = format!(" Up {uptime} · Day {day} · {tod} ");
        let right_w = Span::raw(&right_text).width() as u16;
        let line1_cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Min(10),
                Constraint::Length(right_w.min(rows[0].width)),
            ])
            .split(rows[0]);

        let (state_text, state_color) = if self.telemetry.stopping || self.controller.is_stopping()
        {
            (" ■ STOPPING ", c.warning)
        } else if self.telemetry.frozen {
            (" ❄ FROZEN ", c.info)
        } else {
            (" ● RUNNING ", c.success)
        };

        let engine_label = match self.controller.info.threading_mode {
            ThreadingMode::Regional => format!(
                "Regional {}t/{}c",
                self.controller.info.tick_workers, self.controller.info.compute_workers
            ),
            ThreadingMode::Sequential => "Sequential".to_string(),
        };

        let left_line = Line::from(vec![
            Span::styled(
                " ◆ ",
                Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "LUXURY CORE",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" · 26.3 (777) ", Style::default().fg(c.text_secondary)),
            Span::styled(
                state_text,
                Style::default()
                    .fg(state_color)
                    .bg(c.bg_elevated)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" │ ", Style::default().fg(c.border_strong)),
            Span::styled(engine_label, Style::default().fg(c.text_secondary)),
            Span::styled(" │ ", Style::default().fg(c.border_strong)),
            Span::styled(
                self.controller.info.bind_addr.to_string(),
                Style::default().fg(c.text_primary),
            ),
        ]);
        frame.render_widget(Paragraph::new(left_line), line1_cols[0]);

        let right_line = Line::from(vec![
            Span::styled("Up ", Style::default().fg(c.text_muted)),
            Span::styled(uptime, Style::default().fg(c.text_primary)),
            Span::styled(" · ", Style::default().fg(c.text_muted)),
            Span::styled(
                format!("Day {day} · {tod} "),
                Style::default().fg(c.text_secondary),
            ),
        ]);
        frame.render_widget(
            Paragraph::new(right_line).alignment(Alignment::Right),
            line1_cols[1],
        );

        // --- Line 2: Compact metric badges ---
        frame.render_widget(
            Block::default().style(Style::default().bg(c.bg_surface)),
            rows[1],
        );
        let tps_col = c.tps_color(self.telemetry.tps, self.telemetry.frozen);
        let mspt_col = c.mspt_color(self.telemetry.mspt);
        let players_col = if self.telemetry.online_players > 0 {
            c.accent
        } else {
            c.text_primary
        };
        let sep = if rows[1].width >= 108 { " " } else { "·" };
        let pad = if rows[1].width >= 108 { " " } else { "" };

        let mut line2_spans = Vec::with_capacity(24);
        line2_spans.push(Span::raw(" "));
        push_metric_badge(
            &mut line2_spans,
            "TPS ",
            format!("{:.1}", self.telemetry.tps),
            tps_col,
            pad,
            c,
        );
        line2_spans.push(Span::styled(sep, Style::default().fg(c.border_strong)));
        push_metric_badge(
            &mut line2_spans,
            "MSPT ",
            format!("{:.1}ms", self.telemetry.mspt),
            mspt_col,
            pad,
            c,
        );
        line2_spans.push(Span::styled(sep, Style::default().fg(c.border_strong)));
        push_metric_badge(
            &mut line2_spans,
            "Players ",
            format!(
                "{}/{}",
                self.telemetry.online_players, self.telemetry.max_players
            ),
            players_col,
            pad,
            c,
        );
        line2_spans.push(Span::styled(sep, Style::default().fg(c.border_strong)));
        push_metric_badge(
            &mut line2_spans,
            "Chunks ",
            self.telemetry.loaded_chunks.to_string(),
            c.text_primary,
            pad,
            c,
        );
        line2_spans.push(Span::styled(sep, Style::default().fg(c.border_strong)));
        push_metric_badge(
            &mut line2_spans,
            "Regions ",
            format!(
                "{} ({} active)",
                self.telemetry.region_count, self.telemetry.active_regions
            ),
            c.text_primary,
            pad,
            c,
        );
        line2_spans.push(Span::styled(sep, Style::default().fg(c.border_strong)));
        push_metric_badge(
            &mut line2_spans,
            "RAM ",
            format!("{:.1} MB", self.telemetry.process_rss_mb),
            c.text_primary,
            pad,
            c,
        );
        line2_spans.push(Span::styled(sep, Style::default().fg(c.border_strong)));
        push_metric_badge(
            &mut line2_spans,
            "CPU ",
            format!("{:.1}%", self.telemetry.process_cpu_pct),
            c.text_primary,
            pad,
            c,
        );
        frame.render_widget(Paragraph::new(Line::from(line2_spans)), rows[1]);

        // --- Line 3: Sleek clickable tab bar + right-aligned quick action hints ---
        frame.render_widget(
            Block::default().style(Style::default().bg(c.bg_sidebar)),
            rows[2],
        );

        let mut x_cursor = rows[2].x + 1;
        for (i, tab) in Tab::ALL.iter().copied().enumerate() {
            if i > 0 && x_cursor < rows[2].x + rows[2].width {
                let sep_rect = Rect::new(
                    x_cursor,
                    rows[2].y,
                    3.min(rows[2].x + rows[2].width - x_cursor),
                    1,
                );
                frame.render_widget(
                    Span::styled(" · ", Style::default().fg(c.border_strong).bg(c.bg_sidebar)),
                    sep_rect,
                );
                x_cursor = x_cursor.saturating_add(3);
            }
            let text = format!(" {} ", tab.label());
            let w = Span::raw(&text).width() as u16;
            if x_cursor + w <= rows[2].x + rows[2].width {
                let rect = Rect::new(x_cursor, rows[2].y, w, 1);
                let active = self.tab == tab;
                let style = if active {
                    Style::default()
                        .fg(c.accent_on_fill)
                        .bg(c.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(c.text_secondary).bg(c.bg_sidebar)
                };
                frame.render_widget(Span::styled(text, style), rect);
                self.hitboxes.tabs.push((rect, tab));
                x_cursor = x_cursor.saturating_add(w);
            }
        }

        // Right-aligned quick action hints (only if enough space remains past tabs).
        let freeze_label = if self.telemetry.frozen {
            "F8 Unfreeze"
        } else {
            "F8 Freeze"
        };
        let actions = [
            ("F5 Save", GlobalAction::SaveAll, c.text_secondary),
            ("F6 Reload", GlobalAction::Reload, c.text_secondary),
            (
                freeze_label,
                GlobalAction::ToggleFreeze,
                if self.telemetry.frozen {
                    c.info
                } else {
                    c.text_secondary
                },
            ),
            (
                "F10 Stop",
                GlobalAction::RequestStop,
                if self.telemetry.stopping || self.controller.is_stopping() {
                    c.warning
                } else {
                    c.danger
                },
            ),
        ];
        let mut right_x = rows[2].x + rows[2].width.saturating_sub(1);
        for (idx, &(label, action, fg_col)) in actions.iter().rev().enumerate() {
            let w = Span::raw(label).width() as u16;
            let sep_w = if idx > 0 { 3 } else { 0 };
            if right_x < x_cursor + w + sep_w + 2 {
                break;
            }
            if sep_w > 0 {
                right_x -= sep_w;
                frame.render_widget(
                    Span::styled(" · ", Style::default().fg(c.border_strong).bg(c.bg_sidebar)),
                    Rect::new(right_x, rows[2].y, sep_w, 1),
                );
            }
            right_x -= w;
            let rect = Rect::new(right_x, rows[2].y, w, 1);
            frame.render_widget(
                Span::styled(label, Style::default().fg(fg_col).bg(c.bg_sidebar)),
                rect,
            );
            self.hitboxes.header_actions.push((rect, action));
        }

        // --- Line 4: Clean hairline separator between header bar and workspace panels ---
        if rows.len() > 3 && rows[3].width > 0 {
            let rule = "─".repeat(usize::from(rows[3].width));
            frame.render_widget(
                Span::styled(rule, Style::default().fg(c.border_subtle).bg(c.bg_canvas)),
                rows[3],
            );
        }
    }

    fn render_console_view(&mut self, frame: &mut Frame, area: Rect) {
        if area.width >= 104 {
            let rail_w = ((area.width * 30) / 100).clamp(34, 42);
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Min(44),
                    Constraint::Length(1),
                    Constraint::Length(rail_w),
                ])
                .split(area);
            self.render_log_panel(frame, cols[0]);
            self.render_telemetry_rail(frame, cols[2]);
        } else {
            self.render_log_panel(frame, area);
        }
    }

    fn render_log_panel(&mut self, frame: &mut Frame, area: Rect) {
        let c = self.colors;
        let border_col = if self.search_active {
            c.accent
        } else {
            c.border_subtle
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(border_col))
            .style(Style::default().bg(c.bg_canvas))
            .title(Span::styled(
                " Console Logs ",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.width < 8 || inner.height < 3 {
            return;
        }

        let show_search_row = self.search_active || !self.search_query.is_empty();
        let layout = if show_search_row && inner.height >= 4 {
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(1),
                ])
                .split(inner)
        } else {
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(1)])
                .split(inner)
        };

        // Toolbar row: filter pills + search button + [LIVE]/[PAUSED] badge.
        let toolbar_rect = layout[0];
        frame.render_widget(
            Block::default().style(Style::default().bg(c.bg_surface)),
            toolbar_rect,
        );
        let mut x = toolbar_rect.x + 1;
        for (idx, filter) in LogFilter::ALL_FILTERS.iter().copied().enumerate() {
            if idx > 0 && x < toolbar_rect.x + toolbar_rect.width {
                x = x.saturating_add(1);
            }
            let txt = format!(" {} ", filter.label());
            let w = Span::raw(&txt).width() as u16;
            if x + w <= toolbar_rect.x + toolbar_rect.width {
                let rect = Rect::new(x, toolbar_rect.y, w, 1);
                let active = self.log_filter == filter;
                let style = if active {
                    Style::default()
                        .fg(c.accent)
                        .bg(c.bg_selected)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(c.text_secondary).bg(c.bg_elevated)
                };
                frame.render_widget(Span::styled(txt, style), rect);
                self.hitboxes.log_filters.push((rect, filter));
                x = x.saturating_add(w);
            }
        }
        let ctrl_l_hint = " Ctrl+L";
        let hint_w = Span::raw(ctrl_l_hint).width() as u16;
        if x + hint_w + 14 < toolbar_rect.x + toolbar_rect.width {
            frame.render_widget(
                Span::styled(
                    ctrl_l_hint,
                    Style::default().fg(c.text_muted).bg(c.bg_surface),
                ),
                Rect::new(x, toolbar_rect.y, hint_w, 1),
            );
            x += hint_w;
        }

        // Right side of toolbar: [LIVE]/[PAUSED] badge and Search toggle button.
        let live_txt = if self.follow_tail {
            " [LIVE] "
        } else {
            " [PAUSED · End] "
        };
        let live_style = if self.follow_tail {
            Style::default()
                .fg(c.success)
                .bg(c.bg_elevated)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(c.warning)
                .bg(c.bg_elevated)
                .add_modifier(Modifier::BOLD)
        };
        let live_w = Span::raw(live_txt).width() as u16;
        let mut rx = toolbar_rect.x + toolbar_rect.width.saturating_sub(1);
        if rx >= x + live_w {
            rx -= live_w;
            let live_rect = Rect::new(rx, toolbar_rect.y, live_w, 1);
            frame.render_widget(Span::styled(live_txt, live_style), live_rect);
            self.hitboxes.log_live_btn = Some(live_rect);
        }

        let search_btn_txt = if self.search_active {
            " [Ctrl+F Search*] "
        } else {
            " Ctrl+F Search "
        };
        let search_btn_w = Span::raw(search_btn_txt).width() as u16;
        if rx > x + search_btn_w {
            rx -= search_btn_w + 1;
            let btn_rect = Rect::new(rx, toolbar_rect.y, search_btn_w, 1);
            let btn_style = if self.search_active || !self.search_query.is_empty() {
                Style::default().fg(c.accent).bg(c.bg_selected)
            } else {
                Style::default().fg(c.text_secondary).bg(c.bg_elevated)
            };
            frame.render_widget(Span::styled(search_btn_txt, btn_style), btn_rect);
            self.hitboxes.log_search_btn = Some(btn_rect);
        }

        // Rebuild wrapped log lines cache BEFORE rendering search bar (so match count is exact)
        // and BEFORE rendering log list.
        let logs_area = if show_search_row && layout.len() == 3 {
            layout[2]
        } else {
            layout[1]
        };
        self.hitboxes.log_area = Some(logs_area);
        let content_width = logs_area.width.saturating_sub(3).max(12) as usize;
        self.ensure_wrapped_logs(content_width);

        if show_search_row && layout.len() == 3 {
            self.render_search_bar(frame, layout[1]);
        }

        let viewport_h = usize::from(logs_area.height);
        self.log_viewport_height = viewport_h.max(1);
        let total_lines = self.wrapped_cache.lines.len();
        let max_scroll = total_lines.saturating_sub(self.log_viewport_height);
        if self.follow_tail {
            self.log_scroll = max_scroll;
        } else {
            self.log_scroll = self.log_scroll.min(max_scroll);
            if self.log_scroll >= max_scroll && total_lines > 0 {
                self.follow_tail = true;
            }
        }

        let content_area = Rect::new(
            logs_area.x.saturating_add(1),
            logs_area.y,
            logs_area.width.saturating_sub(2).max(1),
            logs_area.height,
        );
        if total_lines == 0 {
            let empty_msg = if self.logs.is_empty() {
                "Waiting for server logs..."
            } else {
                "No log lines match the current filter/search."
            };
            let p = Paragraph::new(Line::from(Span::styled(
                empty_msg,
                Style::default().fg(c.text_muted),
            )))
            .alignment(Alignment::Center);
            let y_mid = content_area.y + content_area.height / 2;
            frame.render_widget(p, Rect::new(content_area.x, y_mid, content_area.width, 1));
        } else {
            let end = (self.log_scroll + viewport_h).min(total_lines);
            let slice = &self.wrapped_cache.lines[self.log_scroll..end];
            let p = Paragraph::new(slice.to_vec()).style(Style::default().bg(c.bg_canvas));
            frame.render_widget(p, content_area);
        }

        if logs_area.width >= 4 && total_lines > viewport_h {
            let sb_area = Rect::new(
                logs_area.x + logs_area.width - 1,
                logs_area.y,
                1,
                logs_area.height,
            );
            let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
                .position(self.log_scroll)
                .viewport_content_length(viewport_h);
            let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .track_style(Style::default().fg(c.border_subtle))
                .thumb_symbol("█")
                .thumb_style(Style::default().fg(if self.follow_tail {
                    c.border_strong
                } else {
                    c.accent
                }));
            frame.render_stateful_widget(sb, sb_area, &mut sb_state);
        }
    }

    fn render_search_bar(&self, frame: &mut Frame, area: Rect) {
        let c = self.colors;
        frame.render_widget(
            Block::default().style(Style::default().bg(c.bg_elevated)),
            area,
        );
        let prefix = " Search: ";
        let status = if self.search_active {
            format!(
                " ({} matches · Enter keep · Esc clear) ",
                self.wrapped_cache.matched_entries
            )
        } else {
            format!(
                " ({} matches · Ctrl+F edit · Esc clear) ",
                self.wrapped_cache.matched_entries
            )
        };
        let prefix_w = Span::raw(prefix).width() as u16;
        let status_w = Span::raw(&status).width() as u16;
        let avail_query_w = area.width.saturating_sub(prefix_w + status_w) as usize;
        let (vis_query, cursor_rel) =
            visible_slice_for_cursor(&self.search_query, self.search_cursor, avail_query_w);

        let line = Line::from(vec![
            Span::styled(
                prefix,
                Style::default()
                    .fg(if self.search_active {
                        c.accent
                    } else {
                        c.text_secondary
                    })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(vis_query.to_string(), Style::default().fg(c.text_primary)),
        ]);
        frame.render_widget(Paragraph::new(line), area);

        if area.width > prefix_w + status_w {
            let status_rect = Rect::new(area.x + area.width - status_w, area.y, status_w, 1);
            frame.render_widget(
                Span::styled(status, Style::default().fg(c.text_muted).bg(c.bg_elevated)),
                status_rect,
            );
        }

        if self.search_active && avail_query_w > 0 {
            let cx = (area.x + prefix_w + cursor_rel as u16).min(area.x + area.width - 1);
            frame.set_cursor_position(Position::new(cx, area.y));
        }
    }

    fn ensure_wrapped_logs(&mut self, content_width: usize) {
        let query_lower = self.search_query.to_ascii_lowercase();
        let next_key = WrappedCacheKey {
            width: content_width,
            filter: self.log_filter,
            query_lower: query_lower.clone(),
            generation: self.logs_generation,
        };
        if self.wrapped_cache.key.as_ref() == Some(&next_key) {
            return;
        }

        let mut lines = Vec::with_capacity(self.logs.len().min(MAX_LOCAL_LOGS));
        let mut matched_entries = 0usize;
        for entry in &self.logs {
            if !self.log_filter.matches(entry.level) {
                continue;
            }
            if !query_lower.is_empty() && !entry_matches_query(entry, &query_lower) {
                continue;
            }
            matched_entries += 1;
            wrap_log_entry(entry, content_width, &query_lower, self.colors, &mut lines);
        }

        self.wrapped_cache.key = Some(next_key);
        self.wrapped_cache.lines = lines;
        self.wrapped_cache.matched_entries = matched_entries;
    }

    fn render_telemetry_rail(&mut self, frame: &mut Frame, area: Rect) {
        let c = self.colors;
        let cards = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(10),
                Constraint::Length(7),
                Constraint::Min(5),
            ])
            .split(area);

        // --- Card 1: Performance ---
        let perf_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_sidebar))
            .title(Span::styled(
                " Performance ",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let perf_inner = perf_block.inner(cards[0]);
        frame.render_widget(perf_block, cards[0]);

        if perf_inner.width >= 6 && perf_inner.height >= 7 {
            let perf_padded = Rect::new(
                perf_inner.x.saturating_add(1),
                perf_inner.y,
                perf_inner.width.saturating_sub(2).max(1),
                perf_inner.height,
            );
            let perf_rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(2), Constraint::Min(5)])
                .split(perf_padded);

            let tps_col = c.tps_color(self.telemetry.tps, self.telemetry.frozen);
            let max_tps_scale = (self.telemetry.target_tps * 1.25).max(25.0);
            render_trace_sparkline(
                frame,
                perf_rows[0],
                &self.telemetry.tps_history,
                Some(max_tps_scale),
                tps_col,
                c,
            );

            let mspt_col = c.mspt_color(self.telemetry.mspt);
            let info_lines = vec![
                Line::from(vec![
                    Span::styled("TPS      ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!("{:.1}", self.telemetry.tps),
                        Style::default().fg(tps_col).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(" / {:.0}", self.telemetry.target_tps),
                        Style::default().fg(c.text_secondary),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("MSPT     ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!("{:.2}ms", self.telemetry.mspt),
                        Style::default().fg(mspt_col),
                    ),
                    Span::styled(
                        format!(" · reg {:.2}ms", self.telemetry.region_mspt_avg),
                        Style::default().fg(c.text_secondary),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("Workers  ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!(
                            "{}/{} tick · {}/{} comp",
                            self.telemetry.active_tick_workers,
                            self.telemetry.tick_workers,
                            self.telemetry.active_compute_workers,
                            self.telemetry.compute_workers
                        ),
                        Style::default().fg(c.text_primary),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("Memory   ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!("{:.1} MB", self.telemetry.process_rss_mb),
                        Style::default().fg(c.text_primary),
                    ),
                    Span::styled(
                        format!(" · CPU {:.1}%", self.telemetry.process_cpu_pct),
                        Style::default().fg(c.text_secondary),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("Net      ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!("{:.1} pkt/s", self.telemetry.packets_per_sec),
                        Style::default().fg(c.text_primary),
                    ),
                ]),
            ];
            frame.render_widget(Paragraph::new(info_lines), perf_rows[1]);
        }

        // --- Card 2: World ---
        let world_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_sidebar))
            .title(Span::styled(
                " World ",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let world_inner = world_block.inner(cards[1]);
        frame.render_widget(world_block, cards[1]);

        if world_inner.height >= 4 && world_inner.width >= 8 {
            let world_padded = Rect::new(
                world_inner.x.saturating_add(1),
                world_inner.y,
                world_inner.width.saturating_sub(2).max(1),
                world_inner.height,
            );
            let w_rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(0),
                ])
                .split(world_padded);

            let world_name = format!(
                "{} ({})",
                self.controller.info.level_name, self.controller.info.level_type
            );
            frame.render_widget(
                Line::from(vec![
                    Span::styled("Level    ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        truncate_display(
                            &world_name,
                            usize::from(w_rows[0].width.saturating_sub(9)),
                        ),
                        Style::default().fg(c.text_primary),
                    ),
                ]),
                w_rows[0],
            );
            frame.render_widget(
                Line::from(vec![
                    Span::styled("Chunks   ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!(
                            "{} loaded / {} ticketed",
                            self.telemetry.loaded_chunks, self.telemetry.ticketed_chunks
                        ),
                        Style::default().fg(c.text_primary),
                    ),
                ]),
                w_rows[1],
            );
            frame.render_widget(
                Line::from(vec![
                    Span::styled("Regions  ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!(
                            "{} active / {} parked",
                            self.telemetry.active_regions, self.telemetry.parked_regions
                        ),
                        Style::default().fg(c.text_primary),
                    ),
                ]),
                w_rows[2],
            );
            let autosave_txt = if self.telemetry.autosave_enabled {
                "ON"
            } else {
                "OFF"
            };
            let autosave_col = if self.telemetry.autosave_enabled {
                c.success
            } else {
                c.warning
            };
            frame.render_widget(
                Line::from(vec![
                    Span::styled("Autosave ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        autosave_txt,
                        Style::default()
                            .fg(autosave_col)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("  (click/F7)", Style::default().fg(c.text_muted)),
                ]),
                w_rows[3],
            );
            self.hitboxes.sidebar_autosave = Some(w_rows[3]);
        }

        // --- Card 3: Online Players ---
        let players_title = format!(
            " Online Players ({}/{}) ",
            self.telemetry.online_players, self.telemetry.max_players
        );
        let players_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_sidebar))
            .title(Span::styled(
                players_title,
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let players_inner = players_block.inner(cards[2]);
        frame.render_widget(players_block, cards[2]);

        if players_inner.height >= 1 && players_inner.width >= 6 {
            let players_padded = Rect::new(
                players_inner.x.saturating_add(1),
                players_inner.y,
                players_inner.width.saturating_sub(2).max(1),
                players_inner.height,
            );
            if self.telemetry.players.is_empty() {
                let y = players_padded.y + players_padded.height / 2;
                let port = self.controller.info.bind_addr.port();
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        "No players online",
                        Style::default().fg(c.text_muted),
                    )))
                    .alignment(Alignment::Center),
                    Rect::new(
                        players_padded.x,
                        y.saturating_sub(1).max(players_padded.y),
                        players_padded.width,
                        1,
                    ),
                );
                if players_padded.height >= 3 {
                    let hint_y = (y.saturating_sub(1).max(players_padded.y) + 1)
                        .min(players_padded.y + players_padded.height - 1);
                    frame.render_widget(
                        Paragraph::new(Line::from(Span::styled(
                            format!("Connect: 127.0.0.1:{port}"),
                            Style::default().fg(c.text_secondary),
                        )))
                        .alignment(Alignment::Center),
                        Rect::new(players_padded.x, hint_y, players_padded.width, 1),
                    );
                }
            } else {
                let max_rows = usize::from(players_padded.height);
                for (i, p) in self.telemetry.players.iter().take(max_rows).enumerate() {
                    let row_rect = Rect::new(
                        players_padded.x,
                        players_padded.y + i as u16,
                        players_padded.width,
                        1,
                    );
                    let dim_short = short_dim(&p.dim);
                    let ping_txt = format!("{}ms", p.ping_ms);
                    let right_txt = format!(" {ping_txt} · {dim_short}");
                    let right_w = Span::raw(&right_txt).width() as u16;
                    let name_w = row_rect.width.saturating_sub(right_w);
                    let name_disp = truncate_display(&p.name, usize::from(name_w));
                    let row_line = Line::from(vec![Span::styled(
                        name_disp,
                        Style::default().fg(c.text_primary),
                    )]);
                    frame.render_widget(Paragraph::new(row_line), row_rect);

                    if row_rect.width > right_w {
                        let rx = row_rect.x + row_rect.width - right_w;
                        let right_line = Line::from(vec![
                            Span::raw(" "),
                            Span::styled(ping_txt, Style::default().fg(c.ping_color(p.ping_ms))),
                            Span::styled(
                                format!(" · {dim_short}"),
                                Style::default().fg(c.text_muted),
                            ),
                        ]);
                        frame.render_widget(
                            Paragraph::new(right_line),
                            Rect::new(rx, row_rect.y, right_w, 1),
                        );
                    }
                    self.hitboxes
                        .sidebar_players
                        .push((row_rect, p.uuid.clone()));
                }
            }
        }
    }

    fn render_players_view(&mut self, frame: &mut Frame, area: Rect) {
        let c = self.colors;
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(5), Constraint::Length(3)])
            .split(area);

        let title = format!(
            " Online Players ({}/{}) ",
            self.telemetry.online_players, self.telemetry.max_players
        );
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_canvas))
            .title(Span::styled(
                title,
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(layout[0]);

        if self.telemetry.players.is_empty() {
            frame.render_widget(block, layout[0]);
            if inner.height >= 2 && inner.width >= 10 {
                let y = inner.y + inner.height / 2;
                frame.render_widget(
                    Paragraph::new(vec![
                        Line::from(Span::styled(
                            "No players currently connected",
                            Style::default().fg(c.text_secondary),
                        )),
                        Line::from(Span::styled(
                            format!("Listening on {}", self.controller.info.bind_addr),
                            Style::default().fg(c.text_muted),
                        )),
                    ])
                    .alignment(Alignment::Center),
                    Rect::new(inner.x, y.saturating_sub(1), inner.width, 2),
                );
            }
        } else {
            let header = Row::new([
                "Name",
                "Ping",
                "Dim",
                "Mode",
                "HP",
                "Lvl",
                "Coordinates (X, Y, Z)",
                "IP",
                "UUID",
            ])
            .style(
                Style::default()
                    .fg(c.text_secondary)
                    .bg(c.bg_surface)
                    .add_modifier(Modifier::BOLD),
            )
            .height(1);

            let rows: Vec<Row<'static>> = self
                .telemetry
                .players
                .iter()
                .map(|p| {
                    let is_op = self.is_player_op(p);
                    let name_cell = if is_op {
                        Cell::from(Line::from(vec![
                            Span::styled("★ ", Style::default().fg(c.accent)),
                            Span::styled(p.name.clone(), Style::default().fg(c.text_primary)),
                        ]))
                    } else {
                        Cell::from(Span::styled(
                            p.name.clone(),
                            Style::default().fg(c.text_primary),
                        ))
                    };
                    let ping_cell = Cell::from(Span::styled(
                        format!("{}ms", p.ping_ms),
                        Style::default().fg(c.ping_color(p.ping_ms)),
                    ));
                    let coords = format!("{:.1}, {:.1}, {:.1}", p.pos[0], p.pos[1], p.pos[2]);
                    let ip = p.ip.clone().unwrap_or_else(|| "-".to_string());
                    Row::new([
                        name_cell,
                        ping_cell,
                        Cell::from(Span::styled(
                            p.dim.clone(),
                            Style::default().fg(c.text_secondary),
                        )),
                        Cell::from(Span::styled(
                            p.game_mode.clone(),
                            Style::default().fg(c.text_primary),
                        )),
                        Cell::from(Span::styled(
                            format!("{:.1}", p.health),
                            Style::default().fg(c.success),
                        )),
                        Cell::from(Span::styled(
                            p.level.to_string(),
                            Style::default().fg(c.text_secondary),
                        )),
                        Cell::from(Span::styled(coords, Style::default().fg(c.text_primary))),
                        Cell::from(Span::styled(ip, Style::default().fg(c.text_secondary))),
                        Cell::from(Span::styled(
                            p.uuid.clone(),
                            Style::default().fg(c.text_muted),
                        )),
                    ])
                })
                .collect();

            let widths = [
                Constraint::Min(14),
                Constraint::Length(7),
                Constraint::Length(11),
                Constraint::Length(10),
                Constraint::Length(6),
                Constraint::Length(5),
                Constraint::Length(22),
                Constraint::Length(16),
                Constraint::Min(18),
            ];

            let table = Table::new(rows, widths)
                .header(header)
                .block(block)
                .row_highlight_style(
                    Style::default()
                        .bg(c.bg_selected)
                        .fg(c.text_primary)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("▸ ")
                .highlight_spacing(HighlightSpacing::Always);

            frame.render_stateful_widget(table, layout[0], &mut self.players_state);

            if inner.height > 1 {
                let rows_rect = Rect::new(
                    inner.x,
                    inner.y + 1,
                    inner.width,
                    inner.height.saturating_sub(1),
                );
                self.hitboxes.players_rows = Some((rows_rect, self.players_state.offset()));
            }
        }

        // Quick Action bar at bottom of Players view.
        let action_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_surface))
            .title(Span::styled(
                " Quick Actions ",
                Style::default().fg(c.text_secondary),
            ));
        let action_inner = action_block.inner(layout[1]);
        frame.render_widget(action_block, layout[1]);

        if action_inner.width >= 20 && action_inner.height >= 1 {
            let selected_info = if let Some(p) = self.selected_player() {
                let op_label = if self.is_player_op(p) {
                    " [F2] Revoke OP "
                } else {
                    " [F2] Grant OP "
                };
                let mode_label = if p.game_mode.eq_ignore_ascii_case("creative") {
                    " [F3] Survival "
                } else {
                    " [F3] Creative "
                };
                Some((p.name.clone(), op_label, mode_label))
            } else {
                None
            };

            let mut x = action_inner.x + 1;
            let max_x = action_inner.x + action_inner.width;
            let (sel_label, op_txt, mode_txt) = match selected_info {
                Some((name, op, mode)) => (format!("Selected: {name} "), op, mode),
                None => (
                    "No player selected ".to_string(),
                    " [F2] Toggle OP ",
                    " [F3] Surv/Crea ",
                ),
            };
            let sel_w = Span::raw(&sel_label).width() as u16;
            if x + sel_w <= max_x {
                frame.render_widget(
                    Span::styled(
                        sel_label,
                        Style::default().fg(if self.selected_player().is_some() {
                            c.accent
                        } else {
                            c.text_muted
                        }),
                    ),
                    Rect::new(x, action_inner.y, sel_w, 1),
                );
                x += sel_w + 1;
            }

            let buttons = [
                (op_txt, PlayerAction::ToggleOp, c.text_primary),
                (mode_txt, PlayerAction::ToggleMode, c.text_primary),
                (" [F4] TP Spawn ", PlayerAction::TpSpawn, c.text_primary),
                (" [F9] Kick ", PlayerAction::Kick, c.danger),
            ];
            let enabled = self.selected_player().is_some();
            for (label, act, fg) in buttons {
                let w = Span::raw(label).width() as u16;
                if x + w > max_x {
                    break;
                }
                let rect = Rect::new(x, action_inner.y, w, 1);
                let style = if enabled {
                    Style::default().fg(fg).bg(c.bg_elevated)
                } else {
                    Style::default().fg(c.text_muted).bg(c.bg_surface)
                };
                frame.render_widget(Span::styled(label, style), rect);
                if enabled {
                    self.hitboxes.player_actions.push((rect, act));
                }
                x += w + 1;
            }
        }
    }

    fn render_regions_view(&mut self, frame: &mut Frame, area: Rect) {
        let c = self.colors;
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(9), Constraint::Min(6)])
            .split(area);

        // Top row: KPIs | Sparklines (MSPT / Chunks) | Endpoints
        let top_cols = if layout[0].width >= 84 {
            Layout::default()
                .direction(Direction::Horizontal)
                .spacing(1)
                .constraints([
                    Constraint::Percentage(38),
                    Constraint::Percentage(34),
                    Constraint::Percentage(28),
                ])
                .split(layout[0])
        } else {
            Layout::default()
                .direction(Direction::Horizontal)
                .spacing(1)
                .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(layout[0])
        };

        // Card 1: Region KPIs
        let kpi_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_sidebar))
            .title(Span::styled(
                " Spatial Engine KPIs ",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let kpi_inner = kpi_block.inner(top_cols[0]);
        frame.render_widget(kpi_block, top_cols[0]);

        if kpi_inner.width >= 10 && kpi_inner.height >= 6 {
            let kpi_lines = vec![
                Line::from(vec![
                    Span::styled("Total Regions   ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        self.telemetry.region_count.to_string(),
                        Style::default()
                            .fg(c.text_primary)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(
                            " ({} active · {} parked)",
                            self.telemetry.active_regions, self.telemetry.parked_regions
                        ),
                        Style::default().fg(c.text_secondary),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("Ticking Now     ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        self.telemetry.ticking_regions.to_string(),
                        Style::default().fg(c.accent),
                    ),
                    Span::styled(
                        format!(
                            " · workers {}/{}",
                            self.telemetry.active_tick_workers, self.telemetry.tick_workers
                        ),
                        Style::default().fg(c.text_secondary),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("Region Ticks/s  ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!("{:.1}/s", self.telemetry.region_ticks_per_sec),
                        Style::default().fg(c.success),
                    ),
                    Span::styled(
                        format!(" (total {})", self.telemetry.region_ticks_total),
                        Style::default().fg(c.text_muted),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("Handoffs        ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        self.telemetry.cross_region_handoffs.to_string(),
                        Style::default().fg(c.text_primary),
                    ),
                ]),
                Line::from(vec![
                    Span::styled("Compute Jobs    ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        self.telemetry.compute_completed_jobs.to_string(),
                        Style::default().fg(c.text_primary),
                    ),
                    Span::styled(
                        format!(
                            " ({}/{} active)",
                            self.telemetry.active_compute_workers, self.telemetry.compute_workers
                        ),
                        Style::default().fg(c.text_secondary),
                    ),
                ]),
            ];
            frame.render_widget(Paragraph::new(kpi_lines), kpi_inner);
        }

        // Card 2: Trace charts for MSPT and Chunks
        let spark_col_idx = 1;
        let spark_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_sidebar))
            .title(Span::styled(
                " MSPT & Chunks History ",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let spark_inner = spark_block.inner(top_cols[spark_col_idx]);
        frame.render_widget(spark_block, top_cols[spark_col_idx]);

        if spark_inner.width >= 8 && spark_inner.height >= 6 {
            let spark_padded = Rect::new(
                spark_inner.x.saturating_add(1),
                spark_inner.y,
                spark_inner.width.saturating_sub(2).max(1),
                spark_inner.height,
            );
            let s_rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Length(2),
                    Constraint::Length(1),
                    Constraint::Length(2),
                    Constraint::Min(0),
                ])
                .split(spark_padded);

            frame.render_widget(
                Line::from(vec![
                    Span::styled("MSPT ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        format!("{:.2}ms", self.telemetry.mspt),
                        Style::default().fg(c.mspt_color(self.telemetry.mspt)),
                    ),
                    Span::styled(
                        format!(" (last reg {:.2}ms)", self.telemetry.region_mspt_last),
                        Style::default().fg(c.text_secondary),
                    ),
                ]),
                s_rows[0],
            );
            render_trace_sparkline(
                frame,
                s_rows[1],
                &self.telemetry.mspt_history,
                None,
                c.info,
                c,
            );

            frame.render_widget(
                Line::from(vec![
                    Span::styled("Chunks ", Style::default().fg(c.text_muted)),
                    Span::styled(
                        self.telemetry.loaded_chunks.to_string(),
                        Style::default().fg(c.success),
                    ),
                    Span::styled(
                        format!(" loaded · {} ticketed", self.telemetry.ticketed_chunks),
                        Style::default().fg(c.text_secondary),
                    ),
                ]),
                s_rows[2],
            );
            render_trace_sparkline(
                frame,
                s_rows[3],
                &self.telemetry.chunks_history,
                None,
                c.success,
                c,
            );
        }

        // Card 3: Endpoints (when 3 columns fit)
        if top_cols.len() == 3 {
            let ep_block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(c.border_subtle))
                .style(Style::default().bg(c.bg_sidebar))
                .title(Span::styled(
                    " Endpoints ",
                    Style::default()
                        .fg(c.text_primary)
                        .add_modifier(Modifier::BOLD),
                ));
            let ep_inner = ep_block.inner(top_cols[2]);
            frame.render_widget(ep_block, top_cols[2]);
            if ep_inner.width >= 10 && ep_inner.height >= 4 {
                let fmt_opt = |addr: Option<std::net::SocketAddr>| -> (String, Color) {
                    match addr {
                        Some(a) => (a.to_string(), c.text_primary),
                        None => ("Disabled".to_string(), c.text_muted),
                    }
                };
                let (rcon_s, rcon_c) = fmt_opt(self.controller.info.rcon_addr);
                let (query_s, query_c) = fmt_opt(self.controller.info.query_addr);
                let (rpc_s, rpc_c) = fmt_opt(self.controller.info.jsonrpc_addr);
                let ep_lines = vec![
                    Line::from(vec![
                        Span::styled("Game   ", Style::default().fg(c.text_muted)),
                        Span::styled(
                            self.controller.info.bind_addr.to_string(),
                            Style::default().fg(c.success),
                        ),
                    ]),
                    Line::from(vec![
                        Span::styled("RCON   ", Style::default().fg(c.text_muted)),
                        Span::styled(rcon_s, Style::default().fg(rcon_c)),
                    ]),
                    Line::from(vec![
                        Span::styled("Query  ", Style::default().fg(c.text_muted)),
                        Span::styled(query_s, Style::default().fg(query_c)),
                    ]),
                    Line::from(vec![
                        Span::styled("MSMP   ", Style::default().fg(c.text_muted)),
                        Span::styled(rpc_s, Style::default().fg(rpc_c)),
                    ]),
                ];
                frame.render_widget(Paragraph::new(ep_lines), ep_inner);
            }
        }

        // Bottom: Scrollable Regions Table
        let reg_title = format!(" Spatial Regions ({}) ", self.telemetry.regions.len());
        let reg_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_canvas))
            .title(Span::styled(
                reg_title,
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let reg_inner = reg_block.inner(layout[1]);

        if self.telemetry.regions.is_empty() {
            frame.render_widget(reg_block, layout[1]);
            if reg_inner.height >= 1 && reg_inner.width >= 10 {
                let y = reg_inner.y + reg_inner.height / 2;
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        "No spatial regions registered",
                        Style::default().fg(c.text_muted),
                    )))
                    .alignment(Alignment::Center),
                    Rect::new(reg_inner.x, y, reg_inner.width, 1),
                );
            }
            return;
        }

        let header = Row::new([
            "Coord (rx, rz)",
            "Dimension",
            "State",
            "Players",
            "Entities",
            "Ticks",
            "Idle",
        ])
        .style(
            Style::default()
                .fg(c.text_secondary)
                .bg(c.bg_surface)
                .add_modifier(Modifier::BOLD),
        )
        .height(1);

        let rows: Vec<Row<'static>> = self
            .telemetry
            .regions
            .iter()
            .map(|r| {
                let (state_lbl, state_col) = if r.ticking_now {
                    ("TICKING", c.accent)
                } else if r.parked {
                    ("PARKED", c.text_muted)
                } else {
                    ("ACTIVE", c.success)
                };
                let dim = r
                    .dimension
                    .strip_prefix("minecraft:")
                    .unwrap_or(&r.dimension)
                    .to_string();
                Row::new([
                    Cell::from(Span::styled(
                        format!("({}, {})", r.coord.rx, r.coord.rz),
                        Style::default().fg(c.text_primary),
                    )),
                    Cell::from(Span::styled(dim, Style::default().fg(c.text_secondary))),
                    Cell::from(Span::styled(
                        state_lbl,
                        Style::default().fg(state_col).add_modifier(Modifier::BOLD),
                    )),
                    Cell::from(Span::styled(
                        r.player_count.to_string(),
                        Style::default().fg(if r.player_count > 0 {
                            c.accent
                        } else {
                            c.text_primary
                        }),
                    )),
                    Cell::from(Span::styled(
                        r.entity_count.to_string(),
                        Style::default().fg(c.text_primary),
                    )),
                    Cell::from(Span::styled(
                        r.tick_count.to_string(),
                        Style::default().fg(c.text_secondary),
                    )),
                    Cell::from(Span::styled(
                        format!("{}t", r.idle_ticks),
                        Style::default().fg(c.text_muted),
                    )),
                ])
            })
            .collect();

        let widths = [
            Constraint::Length(16),
            Constraint::Min(14),
            Constraint::Length(10),
            Constraint::Length(9),
            Constraint::Length(10),
            Constraint::Length(12),
            Constraint::Length(10),
        ];

        let table = Table::new(rows, widths)
            .header(header)
            .block(reg_block)
            .row_highlight_style(
                Style::default()
                    .bg(c.bg_selected)
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ")
            .highlight_spacing(HighlightSpacing::Always);

        frame.render_stateful_widget(table, layout[1], &mut self.regions_state);

        if reg_inner.height > 1 {
            let rows_rect = Rect::new(
                reg_inner.x,
                reg_inner.y + 1,
                reg_inner.width.saturating_sub(1),
                reg_inner.height.saturating_sub(1),
            );
            self.hitboxes.regions_rows = Some((rows_rect, self.regions_state.offset()));

            let total_rows = self.telemetry.regions.len();
            let visible_rows = usize::from(rows_rect.height);
            if total_rows > visible_rows && reg_inner.width >= 4 {
                let sb_area = Rect::new(
                    reg_inner.x + reg_inner.width - 1,
                    reg_inner.y + 1,
                    1,
                    reg_inner.height - 1,
                );
                let mut sb_state = ScrollbarState::new(total_rows)
                    .position(self.regions_state.offset())
                    .viewport_content_length(visible_rows);
                let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .begin_symbol(None)
                    .end_symbol(None)
                    .track_symbol(Some("│"))
                    .track_style(Style::default().fg(c.border_subtle))
                    .thumb_symbol("█")
                    .thumb_style(Style::default().fg(c.border_strong));
                frame.render_stateful_widget(sb, sb_area, &mut sb_state);
            }
        }
    }

    fn render_config_view(&mut self, frame: &mut Frame, area: Rect) {
        let c = self.colors;
        let cols = if area.width >= 88 {
            Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(area)
        } else {
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(area)
        };

        // --- Left Column: Live server.properties & Admin Summary ---
        let props_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_sidebar))
            .title(Span::styled(
                " server.properties & Admin Summary ",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let props_inner = props_block.inner(cols[0]);
        frame.render_widget(props_block, cols[0]);

        if props_inner.width >= 16 && props_inner.height >= 4 {
            let info = &self.controller.info;
            let threading_val = match info.threading_mode {
                ThreadingMode::Regional => format!(
                    "Regional ({}t / {}c / {}io)",
                    info.tick_workers, info.compute_workers, info.io_threads
                ),
                ThreadingMode::Sequential => "Sequential (1t)".to_string(),
            };
            let online_txt = if info.online_mode {
                ("Enabled (Mojang)", c.success)
            } else {
                ("Disabled (Offline)", c.warning)
            };
            let wl_txt = if self.telemetry.whitelist_enabled {
                format!("{} (ON)", self.telemetry.whitelist_count)
            } else {
                format!("{} (OFF)", self.telemetry.whitelist_count)
            };
            let props_lines = vec![
                kv_line("MOTD", &info.motd, c.text_primary, c),
                kv_line(
                    "Listen Port",
                    &info.bind_addr.to_string(),
                    c.text_primary,
                    c,
                ),
                kv_line("Online Mode", online_txt.0, online_txt.1, c),
                kv_line(
                    "View / Sim Dist",
                    &format!(
                        "{} / {} chunks",
                        info.view_distance, info.simulation_distance
                    ),
                    c.text_primary,
                    c,
                ),
                kv_line("Difficulty", &info.difficulty, c.text_primary, c),
                kv_line("Gamemode", &info.gamemode, c.text_primary, c),
                kv_line(
                    "Max Players",
                    &info.max_players.to_string(),
                    c.text_primary,
                    c,
                ),
                kv_line(
                    "Compression",
                    &format!("{} bytes", info.compression_threshold),
                    c.text_primary,
                    c,
                ),
                kv_line("Threading", &threading_val, c.accent, c),
                Line::from(Span::styled(
                    " ── Admin Lists ──────────────────────────────────────",
                    Style::default().fg(c.border_strong),
                )),
                kv_line(
                    "Operators",
                    &self.telemetry.ops_count.to_string(),
                    c.text_primary,
                    c,
                ),
                kv_line("Whitelist", &wl_txt, c.text_primary, c),
                kv_line(
                    "Banned Players",
                    &self.telemetry.banned_players_count.to_string(),
                    c.text_primary,
                    c,
                ),
                kv_line(
                    "Banned IPs",
                    &self.telemetry.banned_ips_count.to_string(),
                    c.text_primary,
                    c,
                ),
            ];
            frame.render_widget(Paragraph::new(props_lines), props_inner);
        }

        // --- Right Column: Quick Controls + Keyboard & Mouse Reference ---
        let right_split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(8), Constraint::Min(6)])
            .split(cols[1]);

        let ctrl_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_sidebar))
            .title(Span::styled(
                " Quick Controls (Click or Shortcut) ",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let ctrl_inner = ctrl_block.inner(right_split[0]);
        frame.render_widget(ctrl_block, right_split[0]);

        if ctrl_inner.width >= 16 && ctrl_inner.height >= 1 {
            let autosave_badge = if self.telemetry.autosave_enabled {
                ("ON", c.success)
            } else {
                ("OFF", c.warning)
            };
            let freeze_badge = if self.telemetry.frozen {
                ("FROZEN", c.info)
            } else {
                ("ACTIVE", c.success)
            };
            let controls = [
                (
                    "[F5] Save All",
                    "Flush chunks & player data",
                    None,
                    GlobalAction::SaveAll,
                    c.text_primary,
                ),
                (
                    "[F6] Reload Datapacks",
                    "Reload recipes & tags",
                    None,
                    GlobalAction::Reload,
                    c.text_primary,
                ),
                (
                    "[F7] Toggle Autosave",
                    "Periodic world save",
                    Some(autosave_badge),
                    GlobalAction::ToggleAutosave,
                    c.text_primary,
                ),
                (
                    "[F8] Freeze / Unfreeze",
                    "Pause or resume ticks",
                    Some(freeze_badge),
                    GlobalAction::ToggleFreeze,
                    c.text_primary,
                ),
                (
                    "[F10] Graceful Stop",
                    "2-step shutdown",
                    None,
                    GlobalAction::RequestStop,
                    c.danger,
                ),
            ];
            for (idx, &(btn, desc, badge, action, fg)) in controls.iter().enumerate() {
                if idx >= usize::from(ctrl_inner.height) {
                    break;
                }
                let row_rect =
                    Rect::new(ctrl_inner.x, ctrl_inner.y + idx as u16, ctrl_inner.width, 1);
                let mut spans = vec![
                    Span::styled(
                        format!(" {btn} "),
                        Style::default()
                            .fg(fg)
                            .bg(c.bg_elevated)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!("  {desc}"), Style::default().fg(c.text_secondary)),
                ];
                if let Some((b_txt, b_col)) = badge {
                    spans.push(Span::raw("  "));
                    spans.push(Span::styled(
                        format!("[{b_txt}]"),
                        Style::default().fg(b_col).add_modifier(Modifier::BOLD),
                    ));
                }
                frame.render_widget(Paragraph::new(Line::from(spans)), row_rect);
                self.hitboxes.config_controls.push((row_rect, action));
            }
        }

        let keys_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_subtle))
            .style(Style::default().bg(c.bg_sidebar))
            .title(Span::styled(
                " Keyboard & Mouse Reference ",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        let keys_inner = keys_block.inner(right_split[1]);
        frame.render_widget(keys_block, right_split[1]);

        if keys_inner.width >= 20 && keys_inner.height >= 2 {
            let bindings = [
                (
                    "F1..F4 / Alt+1..4",
                    "Switch view tabs (Console/Players/Regions/Config)",
                ),
                ("Ctrl+← / Ctrl+→", "Switch tabs (input empty) or jump word"),
                (
                    "F5 / F6 / F7 / F8",
                    "Save All / Reload / Toggle Autosave / Freeze Ticks",
                ),
                (
                    "F10 or Ctrl+C (×2)",
                    "Graceful server shutdown (2-step confirmation)",
                ),
                (
                    "Ctrl+F / Ctrl+L",
                    "Toggle live log search (Esc exit) / Cycle filter",
                ),
                (
                    "PgUp / PgDn / Wheel",
                    "Scroll logs or tables (End resumes [LIVE])",
                ),
                (
                    "Tab / Shift+Tab",
                    "Apply or cycle Brigadier suggestions (Ctrl+N/P)",
                ),
                ("Up / Down", "Command history (or table row if input empty)"),
                (
                    "Ctrl+U / Ctrl+W",
                    "Clear command input / Delete previous word",
                ),
                (
                    "Mouse Click",
                    "Tabs, log filters, sidebar players, quick actions",
                ),
            ];
            let rows: Vec<Row<'static>> = bindings
                .iter()
                .map(|&(k, d)| {
                    Row::new([
                        Cell::from(Span::styled(
                            k,
                            Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
                        )),
                        Cell::from(Span::styled(d, Style::default().fg(c.text_secondary))),
                    ])
                })
                .collect();
            let table = Table::new(rows, [Constraint::Length(20), Constraint::Min(12)]);
            frame.render_widget(table, keys_inner);
        }
    }

    fn render_composer(&mut self, frame: &mut Frame, area: Rect) {
        let c = self.colors;
        let composer_focused = !self.search_active && !self.stop_confirm_open;
        let border_col = if composer_focused {
            c.accent
        } else {
            c.border_subtle
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(border_col))
            .style(Style::default().bg(c.bg_surface));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.hitboxes.composer_area = Some(area);

        if inner.width < 4 || inner.height == 0 {
            return;
        }

        let prompt = "› ";
        let text_w = usize::from(inner.width.saturating_sub(2));
        let cursor_col = Span::raw(&self.input[..self.cursor_byte]).width();
        if cursor_col < self.input_scroll_cols {
            self.input_scroll_cols = cursor_col;
        } else if text_w > 0 && cursor_col >= self.input_scroll_cols + text_w {
            self.input_scroll_cols = cursor_col - text_w + 1;
        }

        let line = if self.input.is_empty() {
            let hint = if self.controller.is_stopping() {
                "Server stopping · Ctrl+C again to exit TUI early"
            } else {
                "Type server command or /help · Tab autocomplete · Ctrl+F search logs"
            };
            Line::from(vec![
                Span::styled(
                    prompt,
                    Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    truncate_display(hint, text_w),
                    Style::default().fg(c.text_muted),
                ),
            ])
        } else {
            let visible = slice_from_display_col(&self.input, self.input_scroll_cols, text_w);
            Line::from(vec![
                Span::styled(
                    prompt,
                    Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(visible, Style::default().fg(c.text_primary)),
            ])
        };
        frame.render_widget(Paragraph::new(line), inner);

        if composer_focused && text_w > 0 {
            let vis_cursor = cursor_col.saturating_sub(self.input_scroll_cols);
            let cx = (inner.x + 2 + vis_cursor as u16).min(inner.x + inner.width - 1);
            frame.set_cursor_position(Position::new(cx, inner.y));
        }
    }

    fn render_autocomplete_popup(&mut self, frame: &mut Frame, root: Rect, composer_area: Rect) {
        let c = self.colors;
        let shown: Vec<CommandSuggestion> = self
            .suggestions
            .iter()
            .take(MAX_SUGGESTIONS_SHOWN)
            .cloned()
            .collect();
        if shown.is_empty() || composer_area.y < 4 || root.width < 20 {
            return;
        }

        let max_line_w = shown
            .iter()
            .map(|s| {
                let tw = Span::raw(&s.text).width();
                let tip_w = s
                    .tooltip
                    .as_ref()
                    .map(|t| Span::raw(t).width() + 3)
                    .unwrap_or(0);
                tw + tip_w + 4
            })
            .max()
            .unwrap_or(28);
        let popup_w = (max_line_w as u16)
            .clamp(28, 72)
            .min(root.width.saturating_sub(2));
        let popup_h = (shown.len() as u16 + 2).min(composer_area.y);
        if popup_h < 3 {
            return;
        }

        let anchor_byte = shown[0].start.min(self.input.len());
        let safe_anchor = floor_char_boundary(&self.input, anchor_byte);
        let anchor_col = Span::raw(&self.input[..safe_anchor])
            .width()
            .saturating_sub(self.input_scroll_cols);
        let desired_x = composer_area.x + 3 + anchor_col as u16;
        let popup_x = desired_x.min(root.x + root.width.saturating_sub(popup_w));
        let popup_y = composer_area.y - popup_h;
        let popup_rect = Rect::new(popup_x, popup_y, popup_w, popup_h);

        frame.render_widget(Clear, popup_rect);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.border_strong))
            .style(Style::default().bg(c.bg_elevated))
            .title(Span::styled(
                " Suggestions · Tab apply · Ctrl+N/P ",
                Style::default().fg(c.text_muted),
            ));
        let inner = block.inner(popup_rect);

        let items: Vec<ListItem<'static>> = shown
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                let mut spans = vec![Span::styled(
                    format!(" {}", s.text),
                    Style::default().fg(if idx == self.suggestion_idx {
                        c.accent
                    } else {
                        c.text_primary
                    }),
                )];
                if let Some(ref tip) = s.tooltip {
                    spans.push(Span::styled(
                        format!("  — {tip}"),
                        Style::default().fg(c.text_muted),
                    ));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();

        let mut list_state = ListState::default();
        list_state.select(Some(self.suggestion_idx.min(shown.len() - 1)));
        let list = List::new(items).block(block).highlight_style(
            Style::default()
                .bg(c.bg_selected)
                .fg(c.accent)
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, popup_rect, &mut list_state);

        let max_vis = usize::from(inner.height);
        for (i, _) in shown.iter().take(max_vis).enumerate() {
            let item_rect = Rect::new(inner.x, inner.y + i as u16, inner.width, 1);
            self.hitboxes.autocomplete_items.push((item_rect, i));
        }
    }

    fn render_stop_confirm_modal(&mut self, frame: &mut Frame, root: Rect) {
        let c = self.colors;
        let modal_w = 58u16.min(root.width.saturating_sub(4)).max(24);
        let modal_h = 7u16.min(root.height.saturating_sub(2)).max(5);
        let modal_x = root.x + (root.width.saturating_sub(modal_w)) / 2;
        let modal_y = root.y + (root.height.saturating_sub(modal_h)) / 2;
        let modal_rect = Rect::new(modal_x, modal_y, modal_w, modal_h);

        frame.render_widget(Clear, modal_rect);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(c.warning))
            .style(Style::default().bg(c.bg_elevated))
            .title(Span::styled(
                " Confirm Server Shutdown ",
                Style::default().fg(c.warning).add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(modal_rect);
        frame.render_widget(block, modal_rect);

        if inner.height < 3 || inner.width < 16 {
            return;
        }
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
            ])
            .split(inner);

        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "Press F10 or Ctrl+C again to stop server, Esc to cancel",
                Style::default()
                    .fg(c.text_primary)
                    .add_modifier(Modifier::BOLD),
            )))
            .alignment(Alignment::Center),
            rows[0],
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "Worlds will be flushed and players disconnected cleanly.",
                Style::default().fg(c.text_secondary),
            )))
            .alignment(Alignment::Center),
            rows[1],
        );

        let btn_row = rows[rows.len() - 1];
        let yes_txt = " [F10 / Ctrl+C] Stop Server ";
        let no_txt = " [Esc] Cancel ";
        let yes_w = Span::raw(yes_txt).width() as u16;
        let no_w = Span::raw(no_txt).width() as u16;
        let total_w = yes_w + 2 + no_w;
        if total_w <= btn_row.width {
            let start_x = btn_row.x + (btn_row.width - total_w) / 2;
            let yes_rect = Rect::new(start_x, btn_row.y, yes_w, 1);
            let no_rect = Rect::new(start_x + yes_w + 2, btn_row.y, no_w, 1);
            frame.render_widget(
                Span::styled(
                    yes_txt,
                    Style::default()
                        .fg(c.accent_on_fill)
                        .bg(c.danger)
                        .add_modifier(Modifier::BOLD),
                ),
                yes_rect,
            );
            frame.render_widget(
                Span::styled(no_txt, Style::default().fg(c.text_primary).bg(c.bg_hover)),
                no_rect,
            );
            self.hitboxes.stop_confirm_yes = Some(yes_rect);
            self.hitboxes.stop_confirm_no = Some(no_rect);
        }
    }
}

/// Runs the interactive Ratatui TUI until the server shuts down cleanly or user exits early after stop.
pub fn run_tui(controller: Arc<ServerController>, running: RunningServer) -> Result<()> {
    let wait_done = Arc::new(AtomicBool::new(false));
    let wait_done_bg = Arc::clone(&wait_done);
    let wait_thread = std::thread::Builder::new()
        .name("lux-tui-wait".into())
        .spawn(move || {
            running.wait();
            wait_done_bg.store(true, Ordering::Release);
        })?;

    let loop_res = {
        let mut terminal = ratatui::init();
        let _guard = TerminalGuard;
        crossterm::execute!(io::stdout(), EnableMouseCapture)?;
        let mut app = TuiApp::new(Arc::clone(&controller));
        run_event_loop(&mut terminal, &mut app, &wait_done)
    };

    if loop_res.is_err() && !wait_done.load(Ordering::Acquire) {
        controller.request_stop();
    }
    let _ = wait_thread.join();
    loop_res
}

fn run_event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut TuiApp,
    wait_done: &AtomicBool,
) -> Result<()> {
    loop {
        app.sync_logs();
        app.refresh_telemetry(false);

        if app.dirty {
            terminal.draw(|frame| app.render(frame))?;
            app.dirty = false;
        }

        if wait_done.load(Ordering::Acquire) {
            app.sync_logs();
            app.refresh_telemetry(true);
            terminal.draw(|frame| app.render(frame))?;
            break;
        }

        if event::poll(POLL_INTERVAL)? {
            loop {
                match event::read()? {
                    Event::Key(key) => {
                        if app.handle_key(key)? {
                            return Ok(());
                        }
                    }
                    Event::Mouse(mouse) => {
                        app.handle_mouse(mouse);
                    }
                    Event::Resize(_, _) => {
                        app.dirty = true;
                    }
                    _ => {}
                }
                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn push_metric_badge(
    spans: &mut Vec<Span<'static>>,
    label: &'static str,
    value: String,
    val_color: Color,
    pad: &'static str,
    c: Colors,
) {
    if !pad.is_empty() {
        spans.push(Span::styled(pad, Style::default().bg(c.bg_elevated)));
    }
    spans.push(Span::styled(
        label,
        Style::default().fg(c.text_muted).bg(c.bg_elevated),
    ));
    spans.push(Span::styled(
        value,
        Style::default()
            .fg(val_color)
            .bg(c.bg_elevated)
            .add_modifier(Modifier::BOLD),
    ));
    if !pad.is_empty() {
        spans.push(Span::styled(pad, Style::default().bg(c.bg_elevated)));
    }
}

fn kv_line(label: &str, value: &str, val_color: Color, c: Colors) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label:<16} "), Style::default().fg(c.text_muted)),
        Span::styled(value.to_string(), Style::default().fg(val_color)),
    ])
}

fn short_dim(dim: &str) -> &str {
    match dim {
        "overworld" => "OW",
        "the_nether" => "Nether",
        "the_end" => "End",
        other => other,
    }
}

fn entry_matches_query(entry: &LogEntry, query_lower: &str) -> bool {
    entry.message.to_ascii_lowercase().contains(query_lower)
        || entry.target.to_ascii_lowercase().contains(query_lower)
        || entry
            .level
            .badge()
            .to_ascii_lowercase()
            .contains(query_lower)
}

fn wrap_log_entry(
    entry: &LogEntry,
    width: usize,
    query_lower: &str,
    c: Colors,
    out: &mut Vec<Line<'static>>,
) {
    let target_col_w = if width >= 72 { 12 } else { 8 };
    let target_disp = format!(
        "{:<width$}",
        truncate_display(&entry.target, target_col_w),
        width = target_col_w
    );
    let prefix_w = 8 + 1 + 6 + 1 + target_col_w + 1;
    let first_msg_w = width.saturating_sub(prefix_w).max(8);
    let cont_indent = if width >= 72 {
        prefix_w
    } else if width >= 50 {
        16
    } else {
        2
    };
    let cont_msg_w = width.saturating_sub(cont_indent).max(8);

    let is_cmd_echo = entry.level == LogLevel::Console && entry.message.starts_with("> ");
    let msg_style = if is_cmd_echo {
        Style::default().fg(c.accent).add_modifier(Modifier::BOLD)
    } else {
        match entry.level {
            LogLevel::Trace => Style::default().fg(c.text_muted),
            LogLevel::Debug => Style::default().fg(c.text_secondary),
            LogLevel::Warn => Style::default().fg(c.warning),
            LogLevel::Error => Style::default().fg(c.danger),
            LogLevel::Info | LogLevel::Console => Style::default().fg(c.text_primary),
        }
    };

    let lvl_style = Style::default()
        .fg(c.level_color(entry.level))
        .add_modifier(Modifier::BOLD);
    let chunks = split_wrapped_chunks(&entry.message, first_msg_w, cont_msg_w);

    for (line_idx, chunk) in chunks.into_iter().enumerate() {
        let mut spans = Vec::with_capacity(8);
        if line_idx == 0 {
            spans.push(Span::styled(
                entry.time_hms.clone(),
                Style::default().fg(c.text_muted),
            ));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                format!("[{}]", entry.level.badge()),
                lvl_style,
            ));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                target_disp.clone(),
                Style::default().fg(c.text_secondary),
            ));
            spans.push(Span::raw(" "));
        } else {
            spans.push(Span::raw(" ".repeat(cont_indent)));
        }
        append_highlighted_spans(chunk, msg_style, query_lower, c, &mut spans);
        out.push(Line::from(spans));
    }
}

fn append_highlighted_spans(
    text: &str,
    base_style: Style,
    query_lower: &str,
    c: Colors,
    out: &mut Vec<Span<'static>>,
) {
    if query_lower.is_empty() {
        out.push(Span::styled(text.to_string(), base_style));
        return;
    }
    let text_lower = text.to_ascii_lowercase();
    let mut byte_pos = 0usize;
    while byte_pos < text.len() {
        if let Some(rel) = text_lower[byte_pos..].find(query_lower) {
            let match_start = byte_pos + rel;
            let match_end = (match_start + query_lower.len()).min(text.len());
            if !text.is_char_boundary(match_start) || !text.is_char_boundary(match_end) {
                out.push(Span::styled(text[byte_pos..].to_string(), base_style));
                break;
            }
            if match_start > byte_pos {
                out.push(Span::styled(
                    text[byte_pos..match_start].to_string(),
                    base_style,
                ));
            }
            out.push(Span::styled(
                text[match_start..match_end].to_string(),
                Style::default()
                    .fg(c.accent_on_fill)
                    .bg(c.accent)
                    .add_modifier(Modifier::BOLD),
            ));
            byte_pos = match_end;
        } else {
            out.push(Span::styled(text[byte_pos..].to_string(), base_style));
            break;
        }
    }
}

fn split_wrapped_chunks(text: &str, first_w: usize, cont_w: usize) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let mut rest = raw_line.trim_end_matches('\r');
        let mut max_w = if out.is_empty() { first_w } else { cont_w };
        if rest.is_empty() {
            out.push("");
            continue;
        }
        while !rest.is_empty() {
            let split_at = find_wrap_split(rest, max_w);
            let (head, tail) = rest.split_at(split_at);
            out.push(head.trim_end());
            rest = tail.trim_start();
            max_w = cont_w;
        }
    }
    if out.is_empty() {
        out.push("");
    }
    out
}

fn find_wrap_split(s: &str, max_cols: usize) -> usize {
    let mut cols = 0usize;
    let mut last_space_end = None;
    let mut last_fit_end = 0usize;

    for (idx, ch) in s.char_indices() {
        let w = char_display_width(ch);
        if cols + w > max_cols && last_fit_end > 0 {
            if let Some(sp) = last_space_end
                && !s[..sp].trim().is_empty()
            {
                return sp;
            }
            return last_fit_end;
        }
        cols += w;
        let end = idx + ch.len_utf8();
        last_fit_end = end;
        if ch == ' ' || ch == '\t' {
            last_space_end = Some(end);
        }
    }
    s.len()
}

fn char_display_width(ch: char) -> usize {
    if ch.is_ascii() {
        if ch.is_ascii_control() { 0 } else { 1 }
    } else {
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        Span::raw(&*s).width()
    }
}

fn truncate_display(s: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    let total_w = Span::raw(s).width();
    if total_w <= max_cols {
        return s.to_string();
    }
    let target = max_cols.saturating_sub(1);
    let mut cols = 0usize;
    let mut end_byte = 0usize;
    for (idx, ch) in s.char_indices() {
        let w = char_display_width(ch);
        if cols + w > target {
            break;
        }
        cols += w;
        end_byte = idx + ch.len_utf8();
    }
    let mut out = s[..end_byte].to_string();
    out.push('…');
    out
}

fn slice_from_display_col(s: &str, skip_cols: usize, max_cols: usize) -> String {
    let mut cols = 0usize;
    let mut start_byte = s.len();
    for (idx, ch) in s.char_indices() {
        if cols >= skip_cols {
            start_byte = idx;
            break;
        }
        cols += char_display_width(ch);
    }
    if start_byte >= s.len() {
        return String::new();
    }
    let mut out_cols = 0usize;
    let mut end_byte = start_byte;
    for (rel_idx, ch) in s[start_byte..].char_indices() {
        let w = char_display_width(ch);
        if out_cols + w > max_cols {
            break;
        }
        out_cols += w;
        end_byte = start_byte + rel_idx + ch.len_utf8();
    }
    s[start_byte..end_byte].to_string()
}

fn visible_slice_for_cursor(s: &str, cursor_byte: usize, max_cols: usize) -> (String, usize) {
    let safe_cursor = floor_char_boundary(s, cursor_byte.min(s.len()));
    let cursor_col = Span::raw(&s[..safe_cursor]).width();
    let skip_cols = if max_cols > 0 && cursor_col >= max_cols {
        cursor_col - max_cols + 1
    } else {
        0
    };
    let slice = slice_from_display_col(s, skip_cols, max_cols);
    (slice, cursor_col.saturating_sub(skip_cols))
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

fn prev_char_boundary(s: &str, byte_idx: usize) -> usize {
    let idx = floor_char_boundary(s, byte_idx);
    if idx == 0 {
        return 0;
    }
    floor_char_boundary(s, idx - 1)
}

fn next_char_boundary(s: &str, byte_idx: usize) -> usize {
    let idx = floor_char_boundary(s, byte_idx);
    if idx >= s.len() {
        return s.len();
    }
    let ch = s[idx..].chars().next().unwrap_or('\0');
    idx + ch.len_utf8()
}

fn prev_word_boundary(s: &str, byte_idx: usize) -> usize {
    let mut idx = floor_char_boundary(s, byte_idx);
    while idx > 0 {
        let prev = prev_char_boundary(s, idx);
        let ch = s[prev..idx].chars().next().unwrap_or(' ');
        if !ch.is_whitespace() {
            break;
        }
        idx = prev;
    }
    while idx > 0 {
        let prev = prev_char_boundary(s, idx);
        let ch = s[prev..idx].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            break;
        }
        idx = prev;
    }
    idx
}

fn next_word_boundary(s: &str, byte_idx: usize) -> usize {
    let mut idx = floor_char_boundary(s, byte_idx);
    while idx < s.len() {
        let ch = s[idx..].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            break;
        }
        idx += ch.len_utf8();
    }
    while idx < s.len() {
        let ch = s[idx..].chars().next().unwrap_or(' ');
        if !ch.is_whitespace() {
            break;
        }
        idx += ch.len_utf8();
    }
    idx
}

type TraceCell = (char, bool);

struct TraceRows {
    top: Vec<TraceCell>,
    bottom: Vec<TraceCell>,
}

fn build_trace_rows(width: usize, values: &[f32], fixed_max: Option<f32>) -> TraceRows {
    let max_val = fixed_max
        .unwrap_or_else(|| values.iter().copied().fold(0.0_f32, f32::max) * 1.2)
        .max(1.0);
    let pad_left = width.saturating_sub(values.len());
    let sample_slice = if values.len() > width {
        &values[values.len() - width..]
    } else {
        values
    };

    let mut top = Vec::with_capacity(width);
    let mut bottom = Vec::with_capacity(width);
    for _ in 0..pad_left {
        top.push((' ', false));
        bottom.push(('·', false));
    }
    for &raw in sample_slice {
        let v = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
        let norm = (v / max_val).clamp(0.0, 1.0);
        if norm <= 0.02 {
            top.push((' ', false));
            bottom.push(('─', false));
        } else if norm < 0.28 {
            top.push((' ', false));
            bottom.push(('▄', true));
        } else if norm < 0.55 {
            top.push((' ', false));
            bottom.push(('▀', true));
        } else if norm < 0.82 {
            top.push(('▄', true));
            bottom.push(('·', false));
        } else {
            top.push(('▀', true));
            bottom.push(('·', false));
        }
    }
    TraceRows { top, bottom }
}

/// Renders a CP437-universal 2-row oscilloscope trace (`▀`/`▄`/`─`/`·`) that never emits tofu boxes in Windows conhost.
fn render_trace_sparkline(
    frame: &mut Frame,
    area: Rect,
    values: &[f32],
    fixed_max: Option<f32>,
    line_color: Color,
    c: Colors,
) {
    let width = usize::from(area.width);
    if width == 0 || area.height == 0 {
        return;
    }

    let rows = build_trace_rows(width, values, fixed_max);
    let to_line = |cells: &[TraceCell]| -> Line<'static> {
        let spans = cells
            .iter()
            .map(|&(ch, active)| {
                let fg = if active {
                    line_color
                } else if ch == '─' {
                    c.border_strong
                } else {
                    c.border_subtle
                };
                Span::styled(ch.to_string(), Style::default().fg(fg).bg(c.bg_sidebar))
            })
            .collect::<Vec<_>>();
        Line::from(spans)
    };

    if area.height == 1 {
        let compact: Vec<TraceCell> = rows
            .top
            .iter()
            .zip(rows.bottom.iter())
            .map(|(&t, &b)| if t.1 { t } else { b })
            .collect();
        frame.render_widget(Paragraph::new(to_line(&compact)), area);
    } else {
        frame.render_widget(
            Paragraph::new(to_line(&rows.top)),
            Rect::new(area.x, area.y, area.width, 1),
        );
        frame.render_widget(
            Paragraph::new(to_line(&rows.bottom)),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_sparkline_uses_only_conhost_safe_glyphs() {
        let rows = build_trace_rows(12, &[0.0, 5.0, 12.0, 20.0, 24.0], Some(25.0));
        assert_eq!(rows.top.len(), 12);
        assert_eq!(rows.bottom.len(), 12);
        for &(ch, _) in rows.top.iter().chain(rows.bottom.iter()) {
            assert!(
                matches!(ch, ' ' | '·' | '─' | '▄' | '▀'),
                "unexpected sparkline glyph {ch:?}"
            );
        }
    }

    #[test]
    fn utf8_cursor_and_word_boundaries_never_split_multibyte() {
        let s = "say Привет мир 👋 test";
        let end = s.len();
        let b1 = prev_char_boundary(s, end);
        assert_eq!(&s[b1..], "t");
        let w1 = prev_word_boundary(s, end);
        assert_eq!(&s[w1..], "test");
        let w2 = prev_word_boundary(s, w1);
        assert_eq!(&s[w2..w1], "👋 ");
        let w3 = prev_word_boundary(s, w2);
        assert_eq!(&s[w3..w2], "мир ");
        let w4 = prev_word_boundary(s, w3);
        assert_eq!(&s[w4..w3], "Привет ");
        assert_eq!(next_word_boundary(s, 0), 4);
    }

    #[test]
    fn display_width_scroll_tracks_wide_unicode_cursor() {
        let s = "say 日本語テスト command";
        let cursor = "say 日本語".len();
        let (vis, rel_col) = visible_slice_for_cursor(s, cursor, 10);
        assert!(rel_col < 10);
        assert!(Span::raw(&vis).width() <= 10);
    }

    #[test]
    fn wrap_log_entry_splits_and_highlights_search() {
        let entry = LogEntry {
            seq: 1,
            epoch_ms: 0,
            time_hms: "12:00:00".to_string(),
            level: LogLevel::Info,
            target: "server".to_string(),
            message: "Loaded 25 spawn chunks cleanly for region (0, 0)".to_string(),
        };
        let mut lines = Vec::new();
        wrap_log_entry(&entry, 44, "spawn", Colors::from_dark_palette(), &mut lines);
        assert!(lines.len() >= 2);
        let first_str: String = lines[0]
            .spans
            .iter()
            .map(|sp| sp.content.as_ref())
            .collect();
        assert!(first_str.starts_with("12:00:00 [INFO]"));
    }

    #[test]
    fn safe_apply_suggestion_handles_utf8_and_trailing_space() {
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
        assert_eq!(
            safe_apply_suggestion("/gamemode cre Steve", &sug),
            "/gamemode creative Steve"
        );
    }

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
}
