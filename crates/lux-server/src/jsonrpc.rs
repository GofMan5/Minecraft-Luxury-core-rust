//! port: net.minecraft.server.jsonrpc.ManagementServer @26.3
//! Minecraft Server Management Protocol (JSON-RPC 2.0 over WebSocket RFC 6455 & HTTP POST).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine;
use lux_game::server::network::connection::TaskQueue;
use lux_game::server::players::admin_lists::{OpEntry, UserBanEntry, WhiteListEntry};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_HTTP_REQUEST_BYTES: usize = 1024 * 1024;
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(15);

fn const_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff = a.len() ^ b.len();
    for i in 0..max_len {
        let ba = if i < a.len() { a[i] } else { 0 };
        let bb = if i < b.len() { b[i] } else { 0 };
        diff |= usize::from(ba ^ bb);
    }
    std::hint::black_box(diff) == 0
}

pub async fn run_jsonrpc_listener(
    listener: TcpListener,
    secret: String,
    tasks: TaskQueue,
    stop_flag: Arc<AtomicBool>,
) {
    while !stop_flag.load(Ordering::Acquire) {
        let Ok((stream, _peer)) = listener.accept().await else {
            break;
        };
        let sec = secret.clone();
        let tq = tasks.clone();
        let stop = Arc::clone(&stop_flag);
        tokio::spawn(async move {
            let _ = handle_connection(stream, sec, tq, stop).await;
        });
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    secret: String,
    tasks: TaskQueue,
    stop_flag: Arc<AtomicBool>,
) -> std::io::Result<()> {
    let mut raw_buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = raw_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if raw_buf.len() >= 16_384 {
            return Ok(());
        }
        let Ok(Ok(n)) = tokio::time::timeout(HTTP_READ_TIMEOUT, stream.read(&mut tmp)).await else {
            return Ok(());
        };
        if n == 0 {
            return Ok(());
        }
        raw_buf.extend_from_slice(&tmp[..n]);
    };
    let headers_part = String::from_utf8_lossy(&raw_buf[..header_end - 4]).into_owned();
    let content_len = headers_part
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0)
        .min(MAX_HTTP_REQUEST_BYTES);
    while raw_buf.len() < header_end + content_len {
        let Ok(Ok(n)) = tokio::time::timeout(HTTP_READ_TIMEOUT, stream.read(&mut tmp)).await else {
            return Ok(());
        };
        if n == 0 {
            break;
        }
        raw_buf.extend_from_slice(&tmp[..n]);
        if raw_buf.len() > header_end + MAX_HTTP_REQUEST_BYTES {
            return Ok(());
        }
    }
    let body_end = (header_end + content_len).min(raw_buf.len());
    let body_part = String::from_utf8_lossy(&raw_buf[header_end..body_end]).into_owned();

    // Bearer auth check when secret is non-empty
    if !secret.is_empty() {
        let expected = format!("Bearer {secret}");
        let authorized = headers_part.lines().any(|line| {
            let Some((k, v)) = line.split_once(':') else {
                return false;
            };
            k.trim().eq_ignore_ascii_case("authorization")
                && const_time_eq(v.trim().as_bytes(), expected.as_bytes())
        });
        if !authorized {
            stream
                .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
                .await?;
            return Ok(());
        }
    }

    // WebSocket upgrade check
    let ws_key = headers_part.lines().find_map(|line| {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("sec-websocket-key:") {
            Some(line.split_once(':')?.1.trim().to_string())
        } else {
            None
        }
    });

    if let Some(key) = ws_key {
        let mut hasher = Sha1::new();
        hasher.update(key.as_bytes());
        hasher.update(WS_GUID.as_bytes());
        let accept = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        stream.write_all(resp.as_bytes()).await?;
        stream.flush().await?;

        while !stop_flag.load(Ordering::Acquire) {
            let Some((opcode, payload)) = read_ws_frame(&mut stream).await? else {
                break;
            };
            match opcode {
                0x8 => break,
                0x9 => {
                    write_ws_frame(&mut stream, 0xA, &payload).await?;
                }
                0x1 => {
                    let text = String::from_utf8_lossy(&payload);
                    let reply = dispatch_rpc_json(&text, &tasks).await;
                    write_ws_frame(&mut stream, 0x1, reply.as_bytes()).await?;
                }
                _ => {}
            }
        }
        return Ok(());
    }

    // Fallback HTTP POST JSON-RPC 2.0
    let reply = dispatch_rpc_json(body_part.trim(), &tasks).await;
    let http_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        reply.len(),
        reply
    );
    stream.write_all(http_resp.as_bytes()).await?;
    stream.flush().await
}

pub async fn dispatch_rpc_json(raw: &str, tasks: &TaskQueue) -> String {
    let Ok(req) = serde_json::from_str::<Value>(raw) else {
        return json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32700, "message": "Parse error" }
        })
        .to_string();
    };
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    let (tx, rx) = tokio::sync::oneshot::channel::<Value>();
    tasks.execute(move |srv| {
        let res = match method.as_str() {
            "minecraft:server/status" => {
                let snap = srv.status_cache.read().expect("status lock").clone();
                Ok(json!({
                    "started": srv.is_running(),
                    "players": snap.status_json.get("players").cloned().unwrap_or(json!({})),
                    "version": {
                        "name": lux_data::version::NAME,
                        "protocol": lux_data::version::PROTOCOL,
                    },
                    "motd": snap.motd,
                }))
            }
            "minecraft:players" => {
                let players: Vec<Value> = srv
                    .player_list
                    .players
                    .values()
                    .map(|p| {
                        json!({
                            "id": p.profile.id.to_string(),
                            "name": p.profile.name,
                        })
                    })
                    .collect();
                Ok(Value::Array(players))
            }
            "minecraft:allowlist" => {
                let g = srv.admin.read();
                let list: Vec<Value> = g.whitelist.values().map(WhiteListEntry::to_json).collect();
                Ok(Value::Array(list))
            }
            "minecraft:allowlist/set" => {
                if let Some(arr) = params.as_array() {
                    let mut g = srv.admin.write();
                    g.whitelist.clear();
                    for item in arr {
                        if let Some(e) = WhiteListEntry::from_json(item) {
                            g.whitelist.insert(e.uuid, e);
                        } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                            let uuid = lux_core::uuid_util::create_offline_player_uuid(name);
                            g.whitelist.insert(
                                uuid,
                                WhiteListEntry {
                                    uuid,
                                    name: name.to_string(),
                                },
                            );
                        }
                    }
                    g.save_whitelist();
                    let list: Vec<Value> =
                        g.whitelist.values().map(WhiteListEntry::to_json).collect();
                    Ok(Value::Array(list))
                } else {
                    Err((-32602, "Expected array param"))
                }
            }
            "minecraft:bans" => {
                let g = srv.admin.read();
                let list: Vec<Value> = g.user_bans.values().map(UserBanEntry::to_json).collect();
                Ok(Value::Array(list))
            }
            "minecraft:bans/set" => {
                if let Some(arr) = params.as_array() {
                    let mut g = srv.admin.write();
                    g.user_bans.clear();
                    for item in arr {
                        if let Some(e) = UserBanEntry::from_json(item) {
                            g.user_bans.insert(e.uuid, e);
                        }
                    }
                    g.save_banned_players();
                    let list: Vec<Value> =
                        g.user_bans.values().map(UserBanEntry::to_json).collect();
                    Ok(Value::Array(list))
                } else {
                    Err((-32602, "Expected array param"))
                }
            }
            "minecraft:operators" => {
                let g = srv.admin.read();
                let list: Vec<Value> = g.ops.values().map(OpEntry::to_json).collect();
                Ok(Value::Array(list))
            }
            "minecraft:operators/set" => {
                if let Some(arr) = params.as_array() {
                    let mut g = srv.admin.write();
                    g.ops.clear();
                    for item in arr {
                        if let Some(e) = OpEntry::from_json(item) {
                            g.ops.insert(e.uuid, e);
                        }
                    }
                    g.save_ops();
                    let list: Vec<Value> = g.ops.values().map(OpEntry::to_json).collect();
                    Ok(Value::Array(list))
                } else {
                    Err((-32602, "Expected array param"))
                }
            }
            "minecraft:gamerules" => {
                let list: Vec<Value> = srv
                    .gamerules
                    .wire_entries()
                    .into_iter()
                    .map(|(k, v)| json!({ "key": k.to_string(), "value": v }))
                    .collect();
                Ok(Value::Array(list))
            }
            "minecraft:gamerules/update" => {
                if let Some(key) = params.get("key").and_then(Value::as_str)
                    && let Some(val) = params.get("value").and_then(Value::as_str)
                {
                    let _ = srv.execute_console_command(&format!("gamerule {key} {val}"));
                    Ok(json!({ "key": key, "value": val }))
                } else {
                    Err((-32602, "Expected {key, value}"))
                }
            }
            "minecraft:server/save" => {
                srv.overworld.save_chunks_and_metadata(
                    &srv.compute_pool,
                    srv.config.gamemode,
                    srv.config.difficulty,
                );
                Ok(json!(true))
            }
            "minecraft:server/stop" => {
                srv.halt();
                Ok(json!(true))
            }
            _ => Err((-32601, "Method not found")),
        };
        let payload = match res {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, msg)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } })
            }
        };
        let _ = tx.send(payload);
    });

    rx.await
        .unwrap_or_else(|_| json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32000, "message": "Server closed" } }))
        .to_string()
}

async fn read_ws_frame(stream: &mut TcpStream) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut hdr = [0u8; 2];
    match stream.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as u64;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).await?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext).await?;
        len = u64::from_be_bytes(ext);
    }
    if len > 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "ws frame too large",
        ));
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        stream.read_exact(&mut m).await?;
        Some(m)
    } else {
        None
    };
    let mut payload = vec![0u8; len as usize];
    stream.read_exact(&mut payload).await?;
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    Ok(Some((opcode, payload)))
}

async fn write_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut hdr = Vec::with_capacity(10);
    hdr.push(0x80 | (opcode & 0x0F));
    if payload.len() < 126 {
        hdr.push(payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        hdr.push(126);
        hdr.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        hdr.push(127);
        hdr.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    stream.write_all(&hdr).await?;
    stream.write_all(payload).await?;
    stream.flush().await
}

// Keep Uuid import tidy if only used by future handlers
#[allow(dead_code)]
fn _keep_uuid(_: Uuid) {}
