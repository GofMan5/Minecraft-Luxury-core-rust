//! Mode 1: Standard Console (`--console` / default / `--nogui`).
//! Clean, structured Claude-Code-inspired TTY output when interactive, and plain deterministic
//! text when stdout/stdin are piped or `--no-color` / `NO_COLOR` is set.

use std::io::{self, BufRead, IsTerminal, Write};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lux_server::ThreadingMode;
use lux_server::main_loop::RunningServer;
use lux_server::ui_bridge::{ServerController, StdoutEcho};

pub fn should_use_styled_console(no_color_flag: bool) -> bool {
    if no_color_flag || std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    io::stdout().is_terminal() && io::stdin().is_terminal()
}

pub fn run_standard_console(
    controller: Arc<ServerController>,
    running: RunningServer,
    styled: bool,
) {
    if styled {
        // Ensure Windows Console Host enables Virtual Terminal escape sequences.
        let _ = crossterm::execute!(io::stdout(), crossterm::style::ResetColor);
        print_styled_banner(&controller);
        controller.logs.replay_to_styled_stdout_and_enable();
        print_prompt();
    } else {
        controller.logs.set_stdout_echo(StdoutEcho::Plain);
    }

    let ctrl_reader = Arc::clone(&controller);
    let stop_reader = Arc::clone(&controller.stop_flag);
    let _ = std::thread::Builder::new()
        .name("lux-console".into())
        .spawn(move || {
            let stdin = io::stdin();
            let mut lock = stdin.lock();
            let mut line = String::new();
            while !stop_reader.load(Ordering::Acquire) {
                line.clear();
                match lock.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let cmd = line.trim();
                        if cmd.is_empty() {
                            if styled {
                                print_prompt();
                            }
                            continue;
                        }
                        if styled && cmd.eq_ignore_ascii_case("clear") {
                            let _ = crossterm::execute!(
                                io::stdout(),
                                crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
                                crossterm::cursor::MoveTo(0, 0)
                            );
                            print_styled_banner(&ctrl_reader);
                            print_prompt();
                            continue;
                        }
                        if styled && cmd.eq_ignore_ascii_case("status") {
                            print_inline_status(&ctrl_reader);
                            print_prompt();
                            continue;
                        }
                        ctrl_reader.execute_command(cmd);
                        if styled && !stop_reader.load(Ordering::Acquire) {
                            print_prompt();
                        }
                    }
                }
            }
        });

    running.wait();
    if styled {
        controller.logs.mark_prompt_visible(false);
        let _ = writeln!(io::stdout());
    }
}

fn print_prompt() {
    let mut out = io::stdout().lock();
    let _ = write!(out, "\x1b[38;2;217;119;87m›\x1b[0m ");
    let _ = out.flush();
}

fn print_styled_banner(controller: &ServerController) {
    let info = &controller.info;
    let mode_label = match info.threading_mode {
        ThreadingMode::Regional => format!(
            "Regional · {}t / {}c / {}io",
            info.tick_workers, info.compute_workers, info.io_threads
        ),
        ThreadingMode::Sequential => "Sequential · 1t / 0c".to_string(),
    };
    let auth_label = if info.online_mode {
        "Online (Mojang)"
    } else {
        "Offline (Dev)"
    };
    let mut extras = Vec::new();
    if let Some(a) = info.rcon_addr {
        extras.push(format!("RCON {a}"));
    }
    if let Some(a) = info.query_addr {
        extras.push(format!("Query {a}"));
    }
    if let Some(a) = info.jsonrpc_addr {
        extras.push(format!("MSMP {a}"));
    }
    let extras_line = if extras.is_empty() {
        "None".to_string()
    } else {
        extras.join(" · ")
    };

    let mut out = io::stdout().lock();
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "\x1b[38;2;71;68;62m╭─────────────────────────────────────────────────────────────────────────╮\x1b[0m"
    );
    let _ = writeln!(
        out,
        "\x1b[38;2;71;68;62m│\x1b[0m \x1b[38;2;217;119;87m◆\x1b[0m \x1b[1;38;2;236;234;228mLuxury Core\x1b[0m \x1b[38;2;158;154;144m· Minecraft 26.3 (proto 777)\x1b[0m   \x1b[38;2;110;159;117m● READY\x1b[0m            \x1b[38;2;71;68;62m│\x1b[0m"
    );
    let _ = writeln!(
        out,
        "\x1b[38;2;71;68;62m├─────────────────────────────────────────────────────────────────────────┤\x1b[0m"
    );
    let _ = writeln!(
        out,
        "\x1b[38;2;71;68;62m│\x1b[0m  \x1b[38;2;158;154;144mListen:\x1b[0m  \x1b[38;2;236;234;228m{:<26}\x1b[0m  \x1b[38;2;158;154;144mEngine:\x1b[0m  \x1b[38;2;236;234;228m{:<23}\x1b[0m \x1b[38;2;71;68;62m│\x1b[0m",
        info.bind_addr.to_string(),
        mode_label
    );
    let _ = writeln!(
        out,
        "\x1b[38;2;71;68;62m│\x1b[0m  \x1b[38;2;158;154;144mWorld:\x1b[0m   \x1b[38;2;236;234;228m{:<26}\x1b[0m  \x1b[38;2;158;154;144mAuth:\x1b[0m    \x1b[38;2;236;234;228m{:<23}\x1b[0m \x1b[38;2;71;68;62m│\x1b[0m",
        info.level_name, auth_label
    );
    let _ = writeln!(
        out,
        "\x1b[38;2;71;68;62m│\x1b[0m  \x1b[38;2;158;154;144mMgmt:\x1b[0m    \x1b[38;2;173;168;158m{:<62}\x1b[0m \x1b[38;2;71;68;62m│\x1b[0m",
        extras_line
    );
    let _ = writeln!(
        out,
        "\x1b[38;2;71;68;62m╰─────────────────────────────────────────────────────────────────────────╯\x1b[0m"
    );
    let _ = writeln!(
        out,
        "\x1b[38;2;115;110;101m  Commands: help · tps · status · list · clear · stop   |   Modes: --tui · --gui\x1b[0m"
    );
    let _ = writeln!(out);
    let _ = out.flush();
}

fn print_inline_status(controller: &ServerController) {
    let snap = controller.sample_telemetry();
    let mut out = io::stdout().lock();
    let _ = writeln!(
        out,
        "\r\x1b[2K\x1b[38;2;217;119;87m◆\x1b[0m \x1b[38;2;236;234;228mTPS {:.1}/{:.0}\x1b[0m \x1b[38;2;158;154;144m· MSPT {:.2}ms · Players {}/{} · Chunks {} · Regions {} ({} active) · RAM {:.1} MB\x1b[0m",
        snap.tps,
        snap.target_tps,
        snap.mspt,
        snap.online_players,
        snap.max_players,
        snap.loaded_chunks,
        snap.region_count,
        snap.active_regions,
        snap.process_rss_mb
    );
    let _ = out.flush();
}
