//! port: net.minecraft.server.dedicated.ServerWatchdog @26.3

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lux_game::server::crash_report::CrashReport;
use lux_game::server::minecraft_server::epoch_millis_now;

pub fn spawn_watchdog(
    max_tick_time_ms: i64,
    last_tick_epoch_ms: Arc<AtomicI64>,
    stop_flag: Arc<AtomicBool>,
    server_dir: PathBuf,
) -> Option<JoinHandle<()>> {
    if max_tick_time_ms <= 0 {
        return None;
    }
    let poll = Duration::from_millis((max_tick_time_ms / 4).clamp(250, 2000) as u64);
    thread::Builder::new()
        .name("lux-watchdog".into())
        .spawn(move || {
            while !stop_flag.load(Ordering::Acquire) {
                thread::sleep(poll);
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                let last = last_tick_epoch_ms.load(Ordering::Relaxed);
                let elapsed = epoch_millis_now().saturating_sub(last);
                if elapsed > max_tick_time_ms {
                    let mut report = CrashReport::new(
                        "Watching Server",
                        format!(
                            "A single server tick took {elapsed} ms (limit: {max_tick_time_ms} ms)"
                        ),
                    );
                    report.add_section(
                        "Server Watchdog",
                        format!("Last tick timestamp: {last} ms; stalled for {elapsed} ms"),
                    );
                    if let Ok(path) = report.save_to_dir(&server_dir) {
                        tracing::error!(
                            path = %path.display(),
                            elapsed_ms = elapsed,
                            "ServerWatchdog detected tick stall and wrote crash report"
                        );
                    }
                    stop_flag.store(true, Ordering::Release);
                    break;
                }
            }
        })
        .ok()
}
