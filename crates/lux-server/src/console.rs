//! Dedicated server console command reader thread.

use std::io::BufRead;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lux_game::server::network::connection::TaskQueue;

pub fn spawn_console_reader(tasks: TaskQueue, stop_flag: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new()
        .name("lux-console".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            let mut line = String::new();
            let mut lock = stdin.lock();
            while !stop_flag.load(Ordering::Acquire) {
                line.clear();
                match lock.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let cmd = line.trim().to_string();
                        if cmd.is_empty() {
                            continue;
                        }
                        if cmd == "threads" || cmd == "tps" {
                            tasks.execute(|srv| {
                                let regions = srv.scheduler.region_count();
                                let tick_workers = srv.scheduler.worker_count();
                                let compute_workers = srv.compute_pool.worker_count();
                                let ticks = srv.metrics.region_ticks_total.load(Ordering::Relaxed);
                                let handoffs =
                                    srv.metrics.cross_region_handoffs.load(Ordering::Relaxed);
                                let chunks = srv.chunk_store().count_ready();
                                tracing::info!(
                                    regions,
                                    tick_workers,
                                    compute_workers,
                                    region_ticks = ticks,
                                    handoffs,
                                    cached_chunks = chunks,
                                    players = srv.player_list.count(),
                                    "multi-core telemetry"
                                );
                            });
                            continue;
                        }
                        tasks.execute(move |srv| {
                            let msgs = srv.execute_console_command(&cmd);
                            for m in msgs {
                                let text = crate::ui_bridge::component_plain_text(&m);
                                if !text.is_empty() {
                                    tracing::info!(target: "console", "{text}");
                                }
                            }
                        });
                    }
                }
            }
        });
}
