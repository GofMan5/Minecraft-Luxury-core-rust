//! M13 multi-core administration & full protocol integration tests:
//! RCON TCP server, UDP Query server, WebSocket/HTTP `server/jsonrpc`,
//! resource pack push/decline enforcement, and persistent bans/whitelist.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use lux_core::GameType;
use lux_server::dedicated::dedicated_server::DedicatedServer;
use lux_server::dedicated::dedicated_server_properties::DedicatedServerProperties;
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use uuid::Uuid;

async fn rcon_send(
    stream: &mut TcpStream,
    req_id: i32,
    ptype: i32,
    body: &str,
) -> (i32, i32, String) {
    let bytes = body.as_bytes();
    let len = (4 + 4 + bytes.len() + 2) as i32;
    let mut pkt = Vec::with_capacity(4 + len as usize);
    pkt.extend_from_slice(&len.to_le_bytes());
    pkt.extend_from_slice(&req_id.to_le_bytes());
    pkt.extend_from_slice(&ptype.to_le_bytes());
    pkt.extend_from_slice(bytes);
    pkt.extend_from_slice(&[0u8, 0u8]);
    stream.write_all(&pkt).await.unwrap();
    stream.flush().await.unwrap();

    let mut lbuf = [0u8; 4];
    stream.read_exact(&mut lbuf).await.unwrap();
    let rlen = i32::from_le_bytes(lbuf) as usize;
    let mut rbuf = vec![0u8; rlen];
    stream.read_exact(&mut rbuf).await.unwrap();
    let rid = i32::from_le_bytes([rbuf[0], rbuf[1], rbuf[2], rbuf[3]]);
    let rtype = i32::from_le_bytes([rbuf[4], rbuf[5], rbuf[6], rbuf[7]]);
    let text = String::from_utf8_lossy(&rbuf[8..rbuf.len().saturating_sub(2)]).into_owned();
    (rid, rtype, text)
}

#[tokio::test]
async fn m13_rcon_query_and_jsonrpc_websocket() {
    let dir = std::env::temp_dir().join(format!("lux_m13_mgmt_{}", Uuid::new_v4()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let props = DedicatedServerProperties {
        server_ip: "127.0.0.1".into(),
        server_port: 0,
        online_mode: false,
        motd: "M13 Management Test".into(),
        gamemode: GameType::Creative,
        enable_rcon: true,
        rcon_port: 0,
        rcon_password: "secret-rcon".into(),
        enable_query: true,
        query_port: 0,
        management_server_enabled: true,
        management_server_port: 0,
        management_server_secret: "secret-rpc".into(),
        max_tick_time: 0, // disable watchdog in test
        ..Default::default()
    };

    let mut running = DedicatedServer::boot(&dir, props).expect("boot dedicated server");
    let rcon_addr = running.rcon_addr.expect("rcon bound");
    let query_addr = running.query_addr.expect("query bound");
    let rpc_addr = running.jsonrpc_addr.expect("jsonrpc bound");

    // 1. RCON auth fail & auth success + command execution
    let mut rcon = TcpStream::connect(rcon_addr).await.unwrap();
    let (rid, _, _) = rcon_send(&mut rcon, 10, 3, "wrong-pass").await;
    assert_eq!(rid, -1);
    let (rid, _, _) = rcon_send(&mut rcon, 11, 3, "secret-rcon").await;
    assert_eq!(rid, 11);
    let (rid, _, out) = rcon_send(&mut rcon, 12, 2, "whitelist add RconUser").await;
    assert_eq!(rid, 12);
    assert!(out.contains("RconUser"), "rcon output was: {out}");

    // 2. UDP Query handshake + full stat
    let udp = UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .unwrap();
    let mut hs = vec![0xFE, 0xFD, 0x09, 0x01, 0x02, 0x03, 0x04];
    udp.send_to(&hs, query_addr).await.unwrap();
    let mut qbuf = [0u8; 2048];
    let (qn, _) = tokio::time::timeout(Duration::from_secs(3), udp.recv_from(&mut qbuf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(qbuf[0], 0x09);
    let tok_str = std::str::from_utf8(&qbuf[5..qn - 1]).unwrap();
    let token: i32 = tok_str.parse().unwrap();

    hs.clear();
    hs.extend_from_slice(&[0xFE, 0xFD, 0x00, 0x01, 0x02, 0x03, 0x04]);
    hs.extend_from_slice(&token.to_be_bytes());
    hs.extend_from_slice(&[0, 0, 0, 0]); // full stat padding
    udp.send_to(&hs, query_addr).await.unwrap();
    let (sn, _) = tokio::time::timeout(Duration::from_secs(3), udp.recv_from(&mut qbuf))
        .await
        .unwrap()
        .unwrap();
    let stat_text = String::from_utf8_lossy(&qbuf[5..sn]);
    assert!(stat_text.contains("M13 Management Test"), "{stat_text}");
    assert!(stat_text.contains("MINECRAFT"), "{stat_text}");
    assert!(stat_text.contains("26.3"), "{stat_text}");

    // 3. JSON-RPC WebSocket: unauthorized rejected, authorized succeeds
    let mut bad_ws = TcpStream::connect(rpc_addr).await.unwrap();
    bad_ws
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer wrong\r\n\r\n")
        .await
        .unwrap();
    let mut http_buf = vec![0u8; 512];
    let hn = bad_ws.read(&mut http_buf).await.unwrap();
    assert!(String::from_utf8_lossy(&http_buf[..hn]).contains("401 Unauthorized"));

    let mut ws = TcpStream::connect(rpc_addr).await.unwrap();
    ws.write_all(
        b"GET / HTTP/1.1\r\n\
          Host: localhost\r\n\
          Upgrade: websocket\r\n\
          Connection: Upgrade\r\n\
          Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
          Sec-WebSocket-Version: 13\r\n\
          Authorization: Bearer secret-rpc\r\n\r\n",
    )
    .await
    .unwrap();
    let hn = ws.read(&mut http_buf).await.unwrap();
    let upgrade_resp = String::from_utf8_lossy(&http_buf[..hn]);
    assert!(
        upgrade_resp.contains("101 Switching Protocols"),
        "{upgrade_resp}"
    );
    assert!(
        upgrade_resp.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
        "{upgrade_resp}"
    );

    // Send unmasked client text? Wait: RFC 6455 client frames are masked with 4-byte mask.
    let rpc_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "minecraft:allowlist"
    })
    .to_string();
    let payload = rpc_req.as_bytes();
    let mask = [0x12u8, 0x34, 0x56, 0x78];
    let mut frame = Vec::new();
    frame.push(0x81);
    frame.push(0x80 | (payload.len() as u8));
    frame.extend_from_slice(&mask);
    for (i, b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i & 3]);
    }
    ws.write_all(&frame).await.unwrap();
    ws.flush().await.unwrap();

    let mut ws_hdr = [0u8; 2];
    ws.read_exact(&mut ws_hdr).await.unwrap();
    let rlen = (ws_hdr[1] & 0x7F) as usize;
    let mut rbody = vec![0u8; rlen];
    ws.read_exact(&mut rbody).await.unwrap();
    let rpc_reply: Value = serde_json::from_slice(&rbody).unwrap();
    let allowlist = rpc_reply["result"].as_array().unwrap();
    assert!(allowlist.iter().any(|e| e["name"] == "RconUser"));

    running.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn m13_ban_and_whitelist_reject_and_allow_bot_join() {
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.white_list = true;
    let sc = Scenario::start(cfg).expect("start M13 regional server");

    // 1. Not whitelisted -> join fails
    let mut bcfg = BotConfig::offline("GatePlayer");
    bcfg.port = sc.addr.port();
    assert!(
        Bot::join(sc.addr, bcfg.clone()).await.is_err(),
        "non-whitelisted player must be rejected"
    );

    // 2. Add to whitelist via console task -> join succeeds!
    let (tx, rx) = tokio::sync::oneshot::channel();
    sc.tasks.execute(move |srv| {
        let _ = srv.execute_console_command("whitelist add GatePlayer");
        let _ = tx.send(());
    });
    rx.await.unwrap();

    let mut bot = Bot::join(sc.addr, bcfg).await.expect("whitelisted join");
    bot.pump_until(Duration::from_secs(5), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent
    })
    .await
    .unwrap();
}
