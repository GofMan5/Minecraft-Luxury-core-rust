//! M6 multi-core integration tests under `ThreadingMode::Regional(2, 2)`:
//! Cross-region redstone wire -> repeater -> sticky piston (`BlockEvent` + block push)
//! and cross-region flowing water across `x = 255 -> 256`.

use std::time::Duration;

use lux_core::{BlockPos, GameType, uuid_util};
use lux_game::world::level::block_state_props::block_name;
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m6_multicore_cross_region_redstone_piston_and_water_flow() {
    let op_id = uuid_util::create_offline_player_uuid("Engi");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Creative;
    cfg.server.operators = vec![op_id];
    let sc = Scenario::start(cfg).expect("start M6 regional server");

    let mut cfg_b = BotConfig::offline("Engi");
    cfg_b.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, cfg_b).await.unwrap();

    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
    })
    .await
    .unwrap();

    // Teleport right to region seam x = 255 | 256
    bot.send_command("tp Engi 255.5 -60 8.5").await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.position[0] > 250.0 && w.chunks.contains_key(&(16, 0)) && w.chunks.contains_key(&(15, 0))
    })
    .await
    .unwrap();

    // Cross-region redstone circuit:
    // (254,-60,8) redstone_wire [region 0,0]
    // (255,-60,8) redstone_wire [region 0,0]
    // (256,-60,8) repeater[facing=west,delay=1] [region 1,0] (reads West x=255, outputs East x=257)
    // (257,-60,8) sticky_piston[facing=east] [region 1,0]
    // (258,-60,8) gold_block [region 1,0] -> pushed to (259,-60,8)!
    for cmd in [
        "setblock 254 -60 8 minecraft:redstone_wire",
        "setblock 255 -60 8 minecraft:redstone_wire",
        "setblock 256 -60 8 minecraft:repeater[facing=west,delay=1]",
        "setblock 257 -60 8 minecraft:sticky_piston[facing=east]",
        "setblock 258 -60 8 minecraft:gold_block",
        "setblock 253 -60 8 minecraft:redstone_block",
    ] {
        bot.send_command(cmd).await.unwrap();
    }

    // Expect piston BlockEvent + gold_block pushed to (259, -60, 8) across region boundary!
    let pushed_pos = BlockPos::new(259, -60, 8);
    let piston_pos = BlockPos::new(257, -60, 8);
    bot.pump_until(Duration::from_secs(10), |w| {
        let has_ev = w
            .block_events
            .iter()
            .any(|e| e.pos == piston_pos && e.b0 == 0);
        let gold_arrived = w
            .block_updates
            .get(&pushed_pos)
            .is_some_and(|&st| block_name(st as u16) == "minecraft:gold_block");
        has_ev && gold_arrived
    })
    .await
    .unwrap();

    // Cross-region water flow from (255, -60, 14) [region 0,0] into (256, -60, 14) [region 1,0]
    bot.send_command("setblock 255 -60 14 minecraft:water")
        .await
        .unwrap();
    let east_water = BlockPos::new(256, -60, 14);
    bot.pump_until(Duration::from_secs(10), |w| {
        w.block_updates
            .get(&east_water)
            .is_some_and(|&st| block_name(st as u16) == "minecraft:water")
    })
    .await
    .unwrap();

    bot.disconnect().await;
    drop(sc);
}
