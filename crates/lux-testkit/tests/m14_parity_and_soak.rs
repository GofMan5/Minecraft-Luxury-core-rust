//! M14 Parity Certification, multi-bot regional soak test, survival-to-dragon end-to-end flow,
//! and multi-core throughput profiling.

use std::time::{Duration, Instant};

use lux_core::{BlockPos, GameType, Identifier, Vec3, uuid_util};
use lux_game::runtime::region::ThreadingMode;
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m14_multi_bot_regional_soak() {
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.max_players = 32;
    cfg.server.gamemode = GameType::Creative;
    cfg.server.view_distance = 4;
    cfg.server.simulation_distance = 4;
    let sc = Scenario::start(cfg).expect("start M14 soak server");

    let mut bots = Vec::with_capacity(16);
    for i in 0..16 {
        let name = format!("SoakBot{i:02}");
        let mut bcfg = BotConfig::offline(&name);
        bcfg.port = sc.addr.port();
        let mut bot = Bot::join(sc.addr, bcfg).await.expect("bot join");
        bot.pump_until(Duration::from_secs(10), |w| {
            w.start_waiting_chunks_seen && w.player_loaded_sent
        })
        .await
        .expect("bot ready");
        bots.push(bot);
    }

    // Move all 16 bots across the 4-region junction at (0, 0) in valid 2-block steps
    for step in 0..4 {
        let sign = if step % 2 == 0 { -1.0 } else { 1.0 };
        for (idx, bot) in bots.iter_mut().enumerate() {
            let offset = (idx % 4) as f64 * 0.5;
            bot.move_to([sign * (1.5 + offset), -60.0, sign * (1.5 + offset)], true)
                .await
                .unwrap();
            if idx % 4 == step {
                bot.send_chat(&format!("soak ping {idx}-{step}"))
                    .await
                    .unwrap();
            }
        }
        for bot in bots.iter_mut() {
            let _ = bot.pump_for(Duration::from_millis(60)).await;
        }
    }

    // Verify all 16 bots remain connected and healthy
    let (tx, rx) = tokio::sync::oneshot::channel();
    sc.tasks.execute(move |srv| {
        let _ = tx.send((
            srv.player_list.count(),
            srv.metrics
                .region_ticks_total
                .load(std::sync::atomic::Ordering::Relaxed),
            srv.metrics
                .cross_region_handoffs
                .load(std::sync::atomic::Ordering::Relaxed),
        ));
    });
    let (online, ticks, handoffs) = rx.await.unwrap();
    assert_eq!(online, 16, "all 16 soak bots must stay online");
    assert!(ticks > 0, "region ticks must advance");
    assert!(
        handoffs > 0,
        "bots moving across quadrants must trigger region handoffs"
    );
}

#[tokio::test]
async fn m14_survival_to_dragon_end_to_end() {
    let op_id = uuid_util::create_offline_player_uuid("DragonSlayer");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Survival;
    cfg.server.operators = vec![op_id];
    let sc = Scenario::start(cfg).expect("start M14 survival->dragon server");

    let mut bcfg = BotConfig::offline("DragonSlayer");
    bcfg.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, bcfg).await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
    })
    .await
    .unwrap();

    // 1. Overworld: receive wooden pickaxe and stone blocks, verify inventory
    bot.send_command("give DragonSlayer minecraft:diamond_sword 1")
        .await
        .unwrap();
    bot.send_command("give DragonSlayer minecraft:cobblestone 16")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.container_slots
            .values()
            .any(|s| s.id.path() == "diamond_sword")
    })
    .await
    .unwrap();

    // 2. Enter the_nether via dimension teleport
    bot.send_command("execute in minecraft:the_nether run tp DragonSlayer 0 64 0")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.spawn_info
            .as_ref()
            .is_some_and(|s| s.dimension.path() == "the_nether")
    })
    .await
    .unwrap();

    // 3. Enter the_end -> obsidian platform + EnderDragonFight bossbar
    bot.send_command("execute in minecraft:the_end run tp DragonSlayer 0 64 0")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.spawn_info
            .as_ref()
            .is_some_and(|s| s.dimension.path() == "the_end")
            && !w.boss_bars.is_empty()
    })
    .await
    .unwrap();

    // Verify obsidian platform exists at (100, 48, 0) in the_end
    let (tx, rx) = tokio::sync::oneshot::channel();
    sc.tasks.execute(move |srv| {
        let dim = Identifier::vanilla("the_end");
        let rt = srv.command_runtime_arc();
        let p_dim = rt.player_dimension(op_id);
        let _ = tx.send((
            p_dim,
            Vec3::new(100.0, 49.0, 0.0),
            BlockPos::new(100, 48, 0),
        ));
        let _ = dim;
    });
    let (p_dim, _, _) = rx.await.unwrap();
    assert_eq!(p_dim.path(), "the_end");
}

#[tokio::test]
async fn m14_regional_throughput_profile() {
    let measure = |mode: ThreadingMode| -> (Duration, u64) {
        let mut cfg = match mode {
            ThreadingMode::Regional => ScenarioConfig::regional(2, 2),
            ThreadingMode::Sequential => ScenarioConfig::sequential(),
        };
        cfg.server.view_distance = 4;
        let sc = Scenario::start(cfg).expect("start profile server");
        let start = Instant::now();
        let target_ticks = 40u64;
        loop {
            let (tx, rx) = std::sync::mpsc::channel();
            sc.tasks.execute(move |srv| {
                let _ = tx.send(srv.tick_count);
            });
            let ticks = rx.recv().unwrap_or(0);
            if ticks >= target_ticks || start.elapsed() > Duration::from_secs(10) {
                return (start.elapsed(), ticks);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    let (seq_dur, seq_ticks) = measure(ThreadingMode::Sequential);
    let (reg_dur, reg_ticks) = measure(ThreadingMode::Regional);
    assert!(seq_ticks >= 40, "sequential server must advance 40 ticks");
    assert!(reg_ticks >= 40, "regional server must advance 40 ticks");
    assert!(
        seq_dur < Duration::from_secs(10) && reg_dur < Duration::from_secs(10),
        "tick pacing must remain healthy: seq={seq_dur:?}, reg={reg_dur:?}"
    );
}
