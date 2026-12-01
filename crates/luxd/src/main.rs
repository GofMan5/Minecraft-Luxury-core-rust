//! Luxury Core (`luxd`) multi-core Minecraft 26.3 dedicated server binary.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use clap::{Parser, Subcommand};
use lux_server::ThreadingMode;
use lux_server::dedicated::dedicated_server_properties::DedicatedServerProperties;
use lux_server::install::install_from_jar;
use lux_server::main_loop::run_server;
use tracing_subscriber::fmt::MakeWriter;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Clone)]
struct TeeLogWriter {
    file: Arc<Mutex<File>>,
}

struct TeeGuard {
    file: Arc<Mutex<File>>,
}

impl Write for TeeGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stdout().write_all(buf);
        if let Ok(mut f) = self.file.lock() {
            let _ = f.write_all(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stdout().flush();
        if let Ok(mut f) = self.file.lock() {
            let _ = f.flush();
        }
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for TeeLogWriter {
    type Writer = TeeGuard;

    fn make_writer(&'a self) -> Self::Writer {
        TeeGuard {
            file: Arc::clone(&self.file),
        }
    }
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
#[command(name = "luxd", version, about = "Luxury Core Minecraft 26.3 server")]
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
        #[arg(long)]
        nogui: bool,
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

fn init_logging(logs_dir: Option<&Path>) {
    if let Some(ld) = logs_dir
        && std::fs::create_dir_all(ld).is_ok()
        && let Ok(file) = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(ld.join("latest.log"))
    {
        let writer = TeeLogWriter {
            file: Arc::new(Mutex::new(file)),
        };
        let _ = tracing_subscriber::fmt()
            .with_writer(writer)
            .with_ansi(false)
            .try_init();
        return;
    }
    let _ = tracing_subscriber::fmt().try_init();
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Install { jar, dir } => {
            init_logging(None);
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
            nogui: _,
            bonus_chest: _,
            demo: _,
            safe_mode: _,
        } => {
            let base_dir = universe.unwrap_or(dir);
            std::fs::create_dir_all(&base_dir)?;
            init_logging(Some(&base_dir.join("logs")));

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
                tracing::error!(
                    path = %base_dir.join("eula.txt").display(),
                    "You need to agree to the EULA in order to run the server. Go to eula.txt or pass --agree-eula."
                );
                return Ok(());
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
            run_server(props, &base_dir)
        }
    }
}
