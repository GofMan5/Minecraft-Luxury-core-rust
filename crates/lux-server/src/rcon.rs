//! port: net.minecraft.server.rcon.thread.RconThread @26.3
//! Source RCON TCP server (`SERVERDATA_AUTH = 3`, `SERVERDATA_EXECCOMMAND = 2`).

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lux_core::chat::Component;
use lux_game::server::network::connection::TaskQueue;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PKT_RESPONSE_VALUE: i32 = 0;
const PKT_EXEC_COMMAND: i32 = 2;
const PKT_AUTH_RESPONSE: i32 = 2;
const PKT_AUTH: i32 = 3;
const MAX_RCON_PACKET: usize = 4096;
const MAX_RCON_CHUNK: usize = 3900;
const RCON_READ_TIMEOUT: Duration = Duration::from_secs(30);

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

pub fn component_plain_text(c: &Component) -> String {
    crate::ui_bridge::component_plain_text(c)
}

pub async fn run_rcon_listener(
    listener: TcpListener,
    password: String,
    tasks: TaskQueue,
    stop_flag: Arc<AtomicBool>,
) {
    while !stop_flag.load(Ordering::Acquire) {
        let Ok((stream, _peer)) = listener.accept().await else {
            break;
        };
        let pw = password.clone();
        let tq = tasks.clone();
        let stop = Arc::clone(&stop_flag);
        tokio::spawn(async move {
            let _ = handle_rcon_client(stream, pw, tq, stop).await;
        });
    }
}

async fn handle_rcon_client(
    mut stream: TcpStream,
    password: String,
    tasks: TaskQueue,
    stop_flag: Arc<AtomicBool>,
) -> std::io::Result<()> {
    let mut authed = false;
    let mut failed_auths = 0u32;
    while !stop_flag.load(Ordering::Acquire) {
        let Ok(pkt_res) =
            tokio::time::timeout(RCON_READ_TIMEOUT, read_rcon_packet(&mut stream)).await
        else {
            break;
        };
        let Some((req_id, ptype, payload)) = pkt_res? else {
            break;
        };
        match ptype {
            PKT_AUTH => {
                if !password.is_empty() && const_time_eq(payload.as_bytes(), password.as_bytes()) {
                    authed = true;
                    failed_auths = 0;
                    write_rcon_packet(&mut stream, req_id, PKT_AUTH_RESPONSE, "").await?;
                } else {
                    authed = false;
                    failed_auths += 1;
                    write_rcon_packet(&mut stream, -1, PKT_AUTH_RESPONSE, "").await?;
                    if failed_auths >= 5 {
                        break;
                    }
                }
            }
            PKT_EXEC_COMMAND => {
                if !authed {
                    write_rcon_packet(&mut stream, -1, PKT_AUTH_RESPONSE, "").await?;
                    continue;
                }
                let (tx, rx) = tokio::sync::oneshot::channel::<String>();
                let cmd = payload;
                tasks.execute(move |srv| {
                    let msgs = srv.execute_console_command(&cmd);
                    let joined: Vec<String> = msgs.iter().map(component_plain_text).collect();
                    let _ = tx.send(joined.join("\n"));
                });
                let reply = rx.await.unwrap_or_default();
                write_rcon_chunked(&mut stream, req_id, PKT_RESPONSE_VALUE, &reply).await?;
            }
            _ => {
                write_rcon_packet(&mut stream, req_id, PKT_RESPONSE_VALUE, "").await?;
            }
        }
    }
    Ok(())
}

async fn read_rcon_packet(stream: &mut TcpStream) -> std::io::Result<Option<(i32, i32, String)>> {
    let mut len_buf = [0u8; 4];
    match stream.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = i32::from_le_bytes(len_buf);
    if len < 10 || len as usize > MAX_RCON_PACKET {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid rcon packet length",
        ));
    }
    let mut body = vec![0u8; len as usize];
    stream.read_exact(&mut body).await?;
    let req_id = i32::from_le_bytes([body[0], body[1], body[2], body[3]]);
    let ptype = i32::from_le_bytes([body[4], body[5], body[6], body[7]]);
    let raw_str = &body[8..body.len().saturating_sub(2)];
    let payload = String::from_utf8_lossy(raw_str).into_owned();
    Ok(Some((req_id, ptype, payload)))
}

async fn write_rcon_chunked(
    stream: &mut TcpStream,
    req_id: i32,
    ptype: i32,
    payload: &str,
) -> std::io::Result<()> {
    if payload.is_empty() {
        return write_rcon_packet(stream, req_id, ptype, "").await;
    }
    let mut start = 0;
    while start < payload.len() {
        let mut end = (start + MAX_RCON_CHUNK).min(payload.len());
        while end > start && !payload.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            end = payload.ceil_char_boundary(start + 1);
        }
        write_rcon_packet(stream, req_id, ptype, &payload[start..end]).await?;
        start = end;
    }
    Ok(())
}

async fn write_rcon_packet(
    stream: &mut TcpStream,
    req_id: i32,
    ptype: i32,
    payload: &str,
) -> std::io::Result<()> {
    let bytes = payload.as_bytes();
    let len = (4 + 4 + bytes.len() + 2) as i32;
    let mut buf = Vec::with_capacity(4 + len as usize);
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&req_id.to_le_bytes());
    buf.extend_from_slice(&ptype.to_le_bytes());
    buf.extend_from_slice(bytes);
    buf.extend_from_slice(&[0u8, 0u8]);
    stream.write_all(&buf).await?;
    stream.flush().await
}

pub async fn bind_rcon(addr: SocketAddr) -> std::io::Result<TcpListener> {
    TcpListener::bind(addr).await
}
