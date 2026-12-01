//! Integration tests for Handshaking, Status, Legacy Ping, Offline/Online Login, and Compression.

use std::time::Duration;

use lux_client::connection::TranscriptDirection;
use lux_client::{Auth, Bot, BotConfig};
use lux_core::uuid_util;
use lux_testkit::{MockSessionServer, Scenario, ScenarioConfig, component_summary};
use uuid::Uuid;

#[tokio::test]
async fn m1_status() {
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.motd = "Lux MultiCore Server".into();
    cfg.server.max_players = 42;
    let sc = Scenario::start(cfg).unwrap();

    let (json, pong) = Bot::status(sc.addr, "127.0.0.1", sc.addr.port())
        .await
        .unwrap();
    assert_eq!(pong, 0x1234_5678_9ABC_DEF0i64);
    assert_eq!(json["version"]["protocol"], 777);
    assert_eq!(json["version"]["name"], "26.3");
    assert_eq!(json["players"]["max"], 42);
    assert_eq!(json["players"]["online"], 0);
    assert_eq!(json["description"]["text"], "Lux MultiCore Server");
    assert_eq!(json["enforcesSecureChat"], false);
}

#[tokio::test]
async fn m1_legacy_ping() {
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.motd = "LegacyPingTest".into();
    cfg.server.max_players = 25;
    let sc = Scenario::start(cfg).unwrap();

    // Beta 1.8 / 1.4 (`FE`)
    let (raw_old, decoded_old) = Bot::legacy_ping(sc.addr, "127.0.0.1", sc.addr.port(), false)
        .await
        .unwrap();
    assert_eq!(raw_old.first().copied(), Some(0xFF));
    assert!(decoded_old.contains("LegacyPingTest"));
    assert!(decoded_old.contains("\u{00A7}"));

    // 1.6 (`FE 01 FA MC|PingHost`)
    let (raw_16, decoded_16) = Bot::legacy_ping(sc.addr, "127.0.0.1", sc.addr.port(), true)
        .await
        .unwrap();
    assert_eq!(raw_16.first().copied(), Some(0xFF));
    assert!(decoded_16.starts_with("\u{00A7}1\0"));
    assert!(decoded_16.contains("26.3"));
    assert!(decoded_16.contains("LegacyPingTest"));
}

#[tokio::test]
async fn m1_login_offline_and_full_and_duplicate() {
    let alice_uuid = uuid_util::create_offline_profile("OpBypass").id;
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.max_players = 1;
    cfg.server.operators = vec![alice_uuid];
    let sc = Scenario::start(cfg).unwrap();

    // First player fills slot
    let bot1 = sc.join_ready_bot("One").await.unwrap();
    assert_eq!(bot1.profile.name, "One");

    // Non-OP second player rejected with server_full
    let mut two_cfg = BotConfig::offline("Two");
    two_cfg.port = sc.addr.port();
    let err = Bot::join(sc.addr, two_cfg).await.err().unwrap().to_string();
    assert!(
        err.contains("server_full"),
        "expected server_full error, got {err}"
    );

    // OP bypasses max-players cap
    let op_bot = sc.join_ready_bot("OpBypass").await.unwrap();
    assert_eq!(op_bot.profile.name, "OpBypass");

    bot1.disconnect().await;
    op_bot.disconnect().await;
    drop(sc);

    // Duplicate login on a free slot kicks older session cleanly
    let mut cfg2 = ScenarioConfig::regional(2, 2);
    cfg2.server.max_players = 4;
    let sc2 = Scenario::start(cfg2).unwrap();
    let mut dup1 = sc2.join_ready_bot("One").await.unwrap();
    let dup2 = sc2.join_ready_bot("One").await.unwrap();
    let _ = dup1.pump_for(Duration::from_millis(300)).await;
    assert!(dup1.world.disconnected.is_some());
    assert!(
        component_summary(dup1.world.disconnected.as_ref().unwrap()).contains("duplicate_login")
    );
    dup2.disconnect().await;
}

#[tokio::test]
async fn m1_login_online_with_mock_yggdrasil() {
    let mock = MockSessionServer::start().await.unwrap();
    let uuid = Uuid::from_u128(0x11223344_5566_7788_99AA_BBCCDDEEFF00);
    mock.register_account("RealUser", uuid, "secret-token");

    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.online_mode = true;
    cfg.server.prevent_proxy_connections = true;
    cfg.yggdrasil_url = mock.has_joined_url();
    let sc = Scenario::start(cfg).unwrap();

    let bot_cfg = BotConfig {
        host: "127.0.0.1".into(),
        port: sc.addr.port(),
        auth: Auth::Online {
            username: "RealUser".into(),
            uuid,
            access_token: "secret-token".into(),
            session_join_url: mock.join_url(),
        },
        ..BotConfig::offline("RealUser")
    };
    let mut bot = sc.join_bot_with(bot_cfg).await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && !w.chunks.is_empty()
    })
    .await
    .unwrap();
    assert_eq!(bot.profile.id, uuid);
    assert_eq!(bot.profile.name, "RealUser");
    let query = mock
        .state
        .last_has_joined_query
        .lock()
        .unwrap()
        .clone()
        .unwrap();
    assert!(
        query.contains("ip="),
        "expected prevent-proxy ip= param in {query}"
    );
    bot.disconnect().await;

    // Auth server down => authservers_down kick
    mock.set_down(true);
    let bad_cfg = BotConfig {
        host: "127.0.0.1".into(),
        port: sc.addr.port(),
        auth: Auth::Online {
            username: "RealUser".into(),
            uuid,
            access_token: "secret-token".into(),
            session_join_url: mock.join_url(),
        },
        ..BotConfig::offline("RealUser")
    };
    let err = Bot::join(sc.addr, bad_cfg).await.err().unwrap().to_string();
    assert!(
        err.contains("authservers_down") || err.contains("session join failed"),
        "unexpected error {err}"
    );
}

#[tokio::test]
async fn m1_compression_order() {
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.network_compression_threshold = 64;
    let sc = Scenario::start(cfg).unwrap();

    let mut bot_cfg = BotConfig::offline("CompUser");
    bot_cfg.record_transcript = true;
    let mut bot = sc.join_bot_with(bot_cfg).await.unwrap();
    bot.pump_until(Duration::from_secs(5), |w| w.player_id != 0)
        .await
        .unwrap();

    assert!(bot.world.compression_packet_seen);
    assert_eq!(bot.world.compression_threshold, Some(64));

    let login_packets: Vec<&str> = bot
        .transcript()
        .iter()
        .filter(|e| e.direction == TranscriptDirection::ServerToClient)
        .map(|e| e.packet_name.as_str())
        .collect();
    let comp_idx = login_packets
        .iter()
        .position(|&n| n == "minecraft:login_compression")
        .unwrap();
    let fin_idx = login_packets
        .iter()
        .position(|&n| n == "minecraft:login_finished")
        .unwrap();
    assert!(comp_idx < fin_idx);
    bot.disconnect().await;
}
