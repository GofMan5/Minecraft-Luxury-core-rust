//! Integration tests for Play entities, chat/commands, keep-alive, teleport confirm,
//! `player_loaded` gating, and double-tick parity.

use std::sync::atomic::Ordering;
use std::time::Duration;

use lux_client::{Behaviour, BotConfig};
use lux_core::{GameType, uuid_util};
use lux_game::server::network::server_common_packet_listener_impl::KEEP_ALIVE_INTERVAL_MS;
use lux_testkit::{Scenario, ScenarioConfig, component_summary};

#[tokio::test]
async fn m1_players_spawn_move_punch_and_leave() {
    let sc = Scenario::start(ScenarioConfig::regional(2, 2)).unwrap();

    let mut alice = sc.join_ready_bot("Alice").await.unwrap();
    let mut bob = sc.join_ready_bot("Bob").await.unwrap();

    // Both appear in each other's player_list & entity tracker
    alice
        .pump_until(Duration::from_secs(10), |w| {
            w.player_list.contains_key(&bob.profile.id)
                && w.entities.contains_key(&bob.world.player_id)
        })
        .await
        .unwrap();
    bob.pump_until(Duration::from_secs(10), |w| {
        w.player_list.contains_key(&alice.profile.id)
            && w.entities.contains_key(&alice.world.player_id)
    })
    .await
    .unwrap();

    // Bob moves 2.0 blocks on X and punches -> Alice receives MoveEntityPos & Animate
    let bx = bob.world.position[0] + 2.0;
    let by = bob.world.position[1];
    let bz = bob.world.position[2];
    bob.move_to([bx, by, bz], true).await.unwrap();
    bob.send_punch().await.unwrap();

    alice
        .pump_until(Duration::from_secs(10), |w| {
            w.entities
                .get(&bob.world.player_id)
                .is_some_and(|e| (e.x - bx).abs() < 0.25 && e.swung > 0)
        })
        .await
        .unwrap();

    // Bob disconnects -> Alice receives RemoveEntities & PlayerInfoRemove
    let bob_eid = bob.world.player_id;
    let bob_uuid = bob.profile.id;
    bob.disconnect().await;

    alice
        .pump_until(Duration::from_secs(10), |w| {
            !w.entities.contains_key(&bob_eid) && !w.player_list.contains_key(&bob_uuid)
        })
        .await
        .unwrap();

    alice.disconnect().await;
}

#[tokio::test]
async fn m1_chat_and_all_commands() {
    let op_uuid = uuid_util::create_offline_profile("Admin").id;
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.operators = vec![op_uuid];
    let sc = Scenario::start(cfg).unwrap();

    let mut admin = sc.join_ready_bot("Admin").await.unwrap();
    let mut user = sc.join_ready_bot("Plebeian").await.unwrap();

    // Wait for both to be visible in tablist & commands tree received
    admin
        .pump_until(Duration::from_secs(5), |w| !w.command_nodes.is_empty())
        .await
        .unwrap();
    user.pump_until(Duration::from_secs(5), |w| !w.command_nodes.is_empty())
        .await
        .unwrap();

    // Plain chat broadcast
    user.send_chat("hi everyone").await.unwrap();
    admin
        .pump_until(Duration::from_secs(5), |w| {
            w.chat_log
                .iter()
                .any(|c| component_summary(c).contains("<Plebeian> hi everyone"))
        })
        .await
        .unwrap();

    // /help, /say (OP level >= 2), /me, /msg
    admin.send_command("help").await.unwrap();
    admin.send_command("say public notice").await.unwrap();
    user.send_command("me waves").await.unwrap();
    user.send_command("msg Admin secret whisper").await.unwrap();

    admin
        .pump_until(Duration::from_secs(5), |w| {
            let logs: Vec<String> = w.chat_log.iter().map(component_summary).collect();
            logs.iter().any(|s| s.contains("/help"))
                && logs.iter().any(|s| s.contains("public notice"))
                && logs.iter().any(|s| s.contains("waves"))
                && logs.iter().any(|s| s.contains("secret whisper"))
        })
        .await
        .unwrap();

    // Non-OP fails /stop (Brigadier hides restricted nodes -> Unknown command error)
    user.send_command("stop").await.unwrap();
    user.pump_until(Duration::from_secs(5), |w| {
        w.chat_log
            .iter()
            .any(|c| component_summary(c).contains("Unknown command"))
    })
    .await
    .unwrap();
    assert!(!sc.stop_flag.load(Ordering::Acquire));

    // OP changes own gamemode and teleports
    admin.send_command("gamemode survival @s").await.unwrap();
    admin
        .pump_until(Duration::from_secs(5), |w| {
            w.game_mode == Some(GameType::Survival)
        })
        .await
        .unwrap();

    admin.send_command("tp @s 32.5 -60 32.5").await.unwrap();
    admin
        .pump_until(Duration::from_secs(5), |w| {
            (w.position[0] - 32.5).abs() < 0.1
        })
        .await
        .unwrap();

    // OP kicks Plebeian
    admin.send_command("kick Plebeian goodbye").await.unwrap();
    let _ = user.pump_for(Duration::from_millis(500)).await;
    assert!(
        user.world.disconnected.is_some(),
        "expected kicked user to see disconnect packet"
    );

    // OP executes /stop
    admin.send_command("stop").await.unwrap();
    let mut stopped = false;
    for _ in 0..40 {
        if sc.stop_flag.load(Ordering::Acquire) {
            stopped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(stopped, "server did not enter Stopping on OP /stop");
    admin.disconnect().await;
}

#[tokio::test]
async fn m1_keepalive_contract_and_live_stay_connected() {
    assert_eq!(KEEP_ALIVE_INTERVAL_MS, 15_000);
    let sc = Scenario::start(ScenarioConfig::regional(2, 2)).unwrap();
    let mut bot = sc.join_ready_bot("KeepAliveBot").await.unwrap();
    bot.pump_for(Duration::from_millis(300)).await.unwrap();
    assert!(bot.world.disconnected.is_none());
    bot.disconnect().await;
}

#[tokio::test]
async fn m1_teleport_confirm_blocks_movement_and_retransmits() {
    let sc = Scenario::start(ScenarioConfig::sequential()).unwrap();
    let mut cfg = BotConfig::offline("NoAck");
    cfg.behaviour = Behaviour::passive();
    let mut bot = sc.join_bot_with(cfg).await.unwrap();

    // Wait for initial teleport id = 1 without acknowledging it
    bot.pump_until(Duration::from_secs(5), |w| w.last_teleport_id == Some(1))
        .await
        .unwrap();

    // Attempt movement while unacknowledged -> server ignores it and after >20 ticks re-sends id = 2
    bot.move_to([25.0, -60.0, 25.0], true).await.unwrap();
    bot.pump_until(Duration::from_secs(5), |w| w.last_teleport_id == Some(2))
        .await
        .unwrap();
    assert!((bot.world.position[0] - 0.5).abs() < 1.0);

    // Now confirm teleport 2 and move cleanly!
    let pos = bot.world.position;
    bot.confirm_teleport(2, pos, bot.world.y_rot, bot.world.x_rot)
        .await
        .unwrap();
    bot.send_player_loaded().await.unwrap();
    bot.move_to([4.0, -60.0, 4.0], true).await.unwrap();
    bot.pump_for(Duration::from_millis(200)).await.unwrap();

    bot.disconnect().await;
}

#[tokio::test]
async fn m1_player_loaded_gate_and_double_tick() {
    let sc = Scenario::start(ScenarioConfig::sequential()).unwrap();
    let mut cfg = BotConfig::offline("DoubleTick");
    cfg.behaviour = Behaviour::passive();
    let mut bot = sc.join_bot_with(cfg).await.unwrap();

    bot.pump_until(Duration::from_secs(5), |w| w.last_teleport_id.is_some())
        .await
        .unwrap();
    let tp_id = bot.world.last_teleport_id.unwrap();
    let pos = bot.world.position;
    bot.confirm_teleport(tp_id, pos, 0.0, 0.0).await.unwrap();
    assert!(!bot.world.player_loaded_sent);

    // Explicitly send PlayerLoaded now
    bot.send_player_loaded().await.unwrap();
    assert!(bot.world.player_loaded_sent);

    // Let ~600ms of 20 TPS ticks run, then inspect both entity_ticks & connection_do_ticks
    bot.pump_for(Duration::from_millis(600)).await.unwrap();

    let uuid = bot.profile.id;
    let (tx, rx) = tokio::sync::oneshot::channel();
    sc.tasks.execute(move |srv| {
        let _ = tx.send(srv.scheduler.inspect_player(uuid));
    });
    let (_, eticks, dticks, _) = rx.await.unwrap().expect("player in region");
    assert!(eticks >= 5, "expected entity_ticks >= 5, got {eticks}");
    assert!(
        dticks >= 5,
        "expected connection_do_ticks >= 5, got {dticks}"
    );
    assert_eq!(eticks, dticks);

    bot.disconnect().await;
}
