//! port: net.minecraft.server.rcon.thread.QueryThreadGs4 @26.3
//! UDP Minecraft Query server (`FE FD` Handshake=9 / Stat=0).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use indexmap::IndexMap;
use lux_game::server::minecraft_server::StatusSnapshot;
use tokio::net::UdpSocket;

const QUERY_HANDSHAKE: u8 = 9;
const QUERY_STAT: u8 = 0;

pub async fn run_query_listener(
    socket: UdpSocket,
    server_port: u16,
    world_name: String,
    status_cache: Arc<RwLock<StatusSnapshot>>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut challenges: IndexMap<SocketAddr, i32> = IndexMap::new();
    let mut seed: u32 = 0x1337_cafe;
    let mut buf = [0u8; 2048];
    while !stop_flag.load(Ordering::Acquire) {
        let Ok((n, peer)) = socket.recv_from(&mut buf).await else {
            break;
        };
        if n < 7 || buf[0] != 0xFE || buf[1] != 0xFD {
            continue;
        }
        let kind = buf[2];
        let session_id = &buf[3..7];
        match kind {
            QUERY_HANDSHAKE => {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let token = ((seed & 0x00FF_FFFF) as i32).max(1);
                challenges.insert(peer, token);
                if challenges.len() > 256 {
                    challenges.shift_remove_index(0);
                }
                let mut resp = Vec::with_capacity(20);
                resp.push(QUERY_HANDSHAKE);
                resp.extend_from_slice(session_id);
                resp.extend_from_slice(token.to_string().as_bytes());
                resp.push(0);
                let _ = socket.send_to(&resp, peer).await;
            }
            QUERY_STAT if n >= 11 => {
                let token = i32::from_be_bytes([buf[7], buf[8], buf[9], buf[10]]);
                if challenges.get(&peer).copied() != Some(token) {
                    continue;
                }
                let snap = status_cache.read().expect("status lock").clone();
                let is_full = n >= 15;
                let mut resp = Vec::with_capacity(256);
                resp.push(QUERY_STAT);
                resp.extend_from_slice(session_id);
                if !is_full {
                    // Basic stat
                    push_cstr(&mut resp, &snap.motd);
                    push_cstr(&mut resp, "SMP");
                    push_cstr(&mut resp, &world_name);
                    push_cstr(&mut resp, &snap.online_players.to_string());
                    push_cstr(&mut resp, &snap.max_players.to_string());
                    resp.extend_from_slice(&server_port.to_le_bytes());
                    push_cstr(&mut resp, "0.0.0.0");
                } else {
                    // Full stat
                    resp.extend_from_slice(b"splitnum\0\x80\0");
                    let kvs = [
                        ("hostname", snap.motd.as_str()),
                        ("gametype", "SMP"),
                        ("game_id", "MINECRAFT"),
                        ("version", lux_data::version::NAME),
                        ("plugins", ""),
                        ("map", world_name.as_str()),
                        ("numplayers", &snap.online_players.to_string()),
                        ("maxplayers", &snap.max_players.to_string()),
                        ("hostport", &server_port.to_string()),
                        ("hostip", "0.0.0.0"),
                    ];
                    for (k, v) in kvs {
                        push_cstr(&mut resp, k);
                        push_cstr(&mut resp, v);
                    }
                    resp.push(0);
                    resp.extend_from_slice(b"\x01player_\0\0");
                    if let Some(arr) = snap
                        .status_json
                        .get("players")
                        .and_then(|p| p.get("sample"))
                        .and_then(|s| s.as_array())
                    {
                        for entry in arr {
                            if let Some(name) = entry.get("name").and_then(|v| v.as_str()) {
                                push_cstr(&mut resp, name);
                            }
                        }
                    }
                    resp.push(0);
                }
                let _ = socket.send_to(&resp, peer).await;
            }
            _ => {}
        }
    }
}

fn push_cstr(dst: &mut Vec<u8>, s: &str) {
    dst.extend_from_slice(s.as_bytes());
    dst.push(0);
}
