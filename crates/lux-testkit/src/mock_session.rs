//! Minimal in-process HTTP mock of Mojang's `sessionserver` (`join` & `hasJoined`).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use indexmap::IndexMap;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct MockAccount {
    pub username: String,
    pub uuid: Uuid,
    pub access_token: String,
    pub active_server_id: Option<String>,
    pub expected_ip: Option<String>,
}

#[derive(Clone, Default)]
pub struct MockSessionState {
    pub accounts_by_uuid_simple: Arc<Mutex<IndexMap<String, MockAccount>>>,
    pub down: Arc<AtomicBool>,
    pub last_has_joined_query: Arc<Mutex<Option<String>>>,
}

pub struct MockSessionServer {
    pub addr: SocketAddr,
    pub state: MockSessionState,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl MockSessionServer {
    pub async fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let state = MockSessionState::default();
        let st_clone = state.clone();
        let (tx, mut rx) = oneshot::channel::<()>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    res = listener.accept() => {
                        if let Ok((sock, _)) = res {
                            let s = st_clone.clone();
                            tokio::spawn(async move {
                                let _ = handle_http(sock, s).await;
                            });
                        }
                    }
                    _ = &mut rx => break,
                }
            }
        });

        Ok(Self {
            addr,
            state,
            shutdown_tx: Some(tx),
        })
    }

    pub fn join_url(&self) -> String {
        format!("http://{}/session/minecraft/join", self.addr)
    }

    pub fn has_joined_url(&self) -> String {
        format!("http://{}/session/minecraft/hasJoined", self.addr)
    }

    pub fn register_account(&self, username: &str, uuid: Uuid, access_token: &str) {
        self.state
            .accounts_by_uuid_simple
            .lock()
            .expect("accounts lock poisoned")
            .insert(
                uuid.simple().to_string(),
                MockAccount {
                    username: username.to_string(),
                    uuid,
                    access_token: access_token.to_string(),
                    active_server_id: None,
                    expected_ip: None,
                },
            );
    }

    pub fn set_down(&self, down: bool) {
        self.state.down.store(down, Ordering::Release);
    }
}

impl Drop for MockSessionServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn handle_http(mut sock: TcpStream, state: MockSessionState) -> Result<()> {
    let mut raw = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = sock.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if raw.len() > 65536 {
            return Ok(());
        }
    };

    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_len = v.trim().parse().unwrap_or(0);
        }
    }

    while raw.len() < header_end + content_len {
        let n = sock.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&tmp[..n]);
    }

    if state.down.load(Ordering::Acquire) {
        sock.write_all(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await?;
        return Ok(());
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match (method, path) {
        ("POST", "/session/minecraft/join") => {
            let body = &raw[header_end..raw.len().min(header_end + content_len)];
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) else {
                sock.write_all(
                    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await?;
                return Ok(());
            };
            let token = v.get("accessToken").and_then(|x| x.as_str()).unwrap_or("");
            let prof = v
                .get("selectedProfile")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let srv = v.get("serverId").and_then(|x| x.as_str()).unwrap_or("");

            let ok = {
                let mut guard = state.accounts_by_uuid_simple.lock().expect("lock poisoned");
                if let Some(acc) = guard.get_mut(prof)
                    && acc.access_token == token
                {
                    acc.active_server_id = Some(srv.to_string());
                    true
                } else {
                    false
                }
            };
            if ok {
                sock.write_all(
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await?;
            } else {
                sock.write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await?;
            }
        }
        ("GET", "/session/minecraft/hasJoined") => {
            *state.last_has_joined_query.lock().expect("query lock") = Some(query.to_string());
            let mut username = "";
            let mut server_id = "";
            let mut ip = None;
            for pair in query.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    match k {
                        "username" => username = v,
                        "serverId" => server_id = v,
                        "ip" => ip = Some(v),
                        _ => {}
                    }
                }
            }
            let _ = ip;
            let found = {
                let guard = state.accounts_by_uuid_simple.lock().expect("lock poisoned");
                guard
                    .values()
                    .find(|a| {
                        a.username == username && a.active_server_id.as_deref() == Some(server_id)
                    })
                    .cloned()
            };
            if let Some(acc) = found {
                let payload = json!({
                    "id": acc.uuid.simple().to_string(),
                    "name": acc.username,
                    "properties": [],
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                sock.write_all(resp.as_bytes()).await?;
            } else {
                sock.write_all(
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await?;
            }
        }
        _ => {
            sock.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await?;
        }
    }
    Ok(())
}
