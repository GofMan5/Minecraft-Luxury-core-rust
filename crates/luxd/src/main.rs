//! Luxury Core (`luxd`) multi-core Minecraft 26.3 dedicated server binary.
//! Supports three launch interfaces: Standard Console (`--console`), Ratatui TUI (`--tui`),
//! and Windows GPUI-CE Desktop App (`--gui`).

mod logging;
mod ui;

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use lux_server::ThreadingMode;
use lux_server::dedicated::dedicated_server::DedicatedServer;
use lux_server::dedicated::dedicated_server_properties::DedicatedServerProperties;
use lux_server::install::install_from_jar;
use lux_server::ui_bridge::{ServerController, StdoutEcho};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum UiMode {
    /// Classic terminal console (rich styled TTY output, clean plain logs when piped).
    Console,
    /// Full-screen interactive terminal dashboard (Ratatui).
    Tui,
    /// Native Windows GPU-accelerated desktop interface (GPUI-CE).
    Gui,
}

fn ensure_eula(base_dir: &Path, agree_eula: bool) -> Result<bool> {
    let eula_path = base_dir.join("eula.txt");
    if agree_eula {
        std::fs::write(
            &eula_path,
            "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\neula=true\n",
        )?;
        return Ok(true);
    }
    if let Ok(txt) = std::fs::read_to_string(&eula_path) {
        let accepted = txt.lines().any(|line| {
            let t = line.trim();
            !t.starts_with('#') && t.eq_ignore_ascii_case("eula=true")
        });
        if accepted {
            return Ok(true);
        }
    } else {
        let _ = std::fs::write(
            &eula_path,
            "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\neula=false\n",
        );
    }
    Ok(false)
}

#[derive(Debug, Parser)]
#[command(
    name = "luxd",
    version,
    about = "Luxury Core Minecraft 26.3 multi-core server (Console / TUI / Windows GPUI-CE GUI)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Start the dedicated server from `--dir`.
    Run {
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        world: Option<String>,
        #[arg(long)]
        universe: Option<PathBuf>,
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        sequential: bool,
        #[arg(long)]
        tick_threads: Option<usize>,
        #[arg(long)]
        compute_threads: Option<usize>,
        #[arg(long)]
        io_threads: Option<usize>,
        #[arg(long)]
        force_upgrade: bool,
        #[arg(long)]
        erase_cache: bool,
        #[arg(long)]
        init_settings: bool,
        #[arg(long)]
        agree_eula: bool,
        /// Interface mode (`console`, `tui`, or `gui`).
        #[arg(long, value_enum, alias = "ui")]
        mode: Option<UiMode>,
        /// Launch in Standard Console mode (default).
        #[arg(long, conflicts_with_all = ["tui", "gui", "mode"])]
        console: bool,
        /// Launch in interactive Ratatui TUI dashboard mode.
        #[arg(long, conflicts_with_all = ["console", "gui", "nogui", "mode"])]
        tui: bool,
        /// Launch in native Windows GPUI-CE desktop GUI mode.
        #[arg(long, conflicts_with_all = ["console", "tui", "nogui", "mode"])]
        gui: bool,
        /// Force headless/standard console mode (Minecraft CLI compatibility).
        #[arg(long, conflicts_with_all = ["tui", "gui"])]
        nogui: bool,
        /// Disable ANSI styling in Standard Console mode.
        #[arg(long)]
        no_color: bool,
        #[arg(long)]
        bonus_chest: bool,
        #[arg(long)]
        demo: bool,
        #[arg(long)]
        safe_mode: bool,
    },
    /// Verify and extract `data/minecraft/**` assets from a vanilla 26.3 bundler jar.
    Install {
        #[arg(long)]
        jar: PathBuf,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
}

fn resolve_ui_mode(
    mode: Option<UiMode>,
    console: bool,
    tui: bool,
    gui: bool,
    nogui: bool,
) -> UiMode {
    if nogui || console {
        UiMode::Console
    } else if tui {
        UiMode::Tui
    } else if gui {
        UiMode::Gui
    } else {
        mode.unwrap_or(UiMode::Console)
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Install { jar, dir } => {
            let _logs = logging::init_log_bus(None, StdoutEcho::Plain);
            let count = install_from_jar(&jar, &dir)?;
            println!("Installed {count} vanilla assets into {}", dir.display());
            Ok(())
        }
        Commands::Run {
            dir,
            port,
            world,
            universe,
            offline,
            sequential,
            tick_threads,
            compute_threads,
            io_threads,
            force_upgrade,
            erase_cache,
            init_settings,
            agree_eula,
            mode,
            console,
            tui,
            gui,
            nogui,
            no_color,
            bonus_chest: _,
            demo: _,
            safe_mode: _,
        } => {
            let ui_mode = resolve_ui_mode(mode, console, tui, gui, nogui);
            if ui_mode == UiMode::Tui
                && (!std::io::stdin().is_terminal() || !std::io::stdout().is_terminal())
            {
                bail!(
                    "TUI mode requires an interactive terminal (pass --console or --nogui when stdin/stdout are redirected)."
                );
            }
            #[cfg(not(target_os = "windows"))]
            if ui_mode == UiMode::Gui {
                bail!("GPUI-CE GUI mode is supported on Windows targets.");
            }

            let base_dir = universe.unwrap_or(dir);
            std::fs::create_dir_all(&base_dir)?;

            let styled_console = ui::console::should_use_styled_console(no_color);
            let initial_echo = match ui_mode {
                UiMode::Console if !styled_console => StdoutEcho::Plain,
                UiMode::Console | UiMode::Tui | UiMode::Gui => StdoutEcho::None,
            };
            let logs = logging::init_log_bus(Some(&base_dir.join("logs")), initial_echo);

            let mut props = DedicatedServerProperties::load_or_create(&base_dir)?;
            if let Some(w) = world {
                props.level_name = w;
            }
            if init_settings {
                let _ = ensure_eula(&base_dir, agree_eula);
                tracing::info!(
                    path = %base_dir.join("server.properties").display(),
                    "Initialized default settings"
                );
                return Ok(());
            }
            if !ensure_eula(&base_dir, agree_eula)? {
                let eula_path = base_dir.join("eula.txt");
                let msg = format!(
                    "You need to agree to the EULA in order to run the server. Edit {} or pass --agree-eula.",
                    eula_path.display()
                );
                tracing::error!("{msg}");
                bail!("{msg}");
            }
            if force_upgrade {
                let world_dir = base_dir.join(&props.level_name);
                if world_dir.is_dir() {
                    let report = lux_datafix::upgrade_world(
                        &world_dir,
                        lux_data::version::DATA_VERSION,
                        erase_cache,
                    )?;
                    tracing::info!(?report, "Completed --force-upgrade world migration");
                }
            }
            if let Some(p) = port {
                props.server_port = p;
            }
            if offline {
                props.online_mode = false;
            }
            if sequential {
                props.threading_mode = ThreadingMode::Sequential;
            }
            if let Some(n) = tick_threads {
                props.tick_threads = n;
            }
            if let Some(n) = compute_threads {
                props.compute_threads = n;
            }
            if let Some(n) = io_threads {
                props.io_threads = n;
            }

            let running = DedicatedServer::boot(&base_dir, props.clone())?;
            let controller = ServerController::new(&running, &props, Arc::clone(&logs));

            tracing::info!(
                addr = %running.local_addr,
                tick_workers = running.tick_workers,
                compute_workers = running.compute_workers,
                "Luxury Core multi-core server listening"
            );
            if !props.online_mode {
                tracing::warn!("Server is running in offline/insecure mode (online-mode=false)");
            }

            match ui_mode {
                UiMode::Console => {
                    ui::console::run_standard_console(controller, running, styled_console);
                    Ok(())
                }
                UiMode::Tui => ui::tui::run_tui(controller, running),
                UiMode::Gui => {
                    #[cfg(target_os = "windows")]
                    {
                        ui::gui::run_gui(controller, running)
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        unreachable!("checked above")
                    }
                }
            }
        }
    }
}
