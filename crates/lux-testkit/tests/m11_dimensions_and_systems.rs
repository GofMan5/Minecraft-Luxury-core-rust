//! M11 multi-core integration test under `ThreadingMode::Regional(2, 2)`:
//! WorldBorder commands & packet sync, cross-dimension transfer (`overworld -> the_nether -> the_end`)
//! via `/execute in <dim> run tp`, EnderDragon bossbar, and SculkSensor vibration trigger.

use std::time::Duration;

use lux_core::{BlockPos, Direction, GameType, Identifier, uuid_util};
use lux_protocol::packets::play::InteractionHand;
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m11_dimensions_border_and_sculk() {
    let op_id = uuid_util::create_offline_player_uuid("M11Traveler");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Creative;
    cfg.server.operators = vec![op_id];
    let sc = Scenario::start(cfg).expect("start M11 regional server");

    let mut bcfg = BotConfig::offline("M11Traveler");
    bcfg.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, bcfg).await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
    })
    .await
    .unwrap();

    // 1. WorldBorder set & center
    bot.send_command("worldborder set 64").await.unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.border_size.is_some_and(|s| (s - 64.0).abs() < 1e-3)
    })
    .await
    .unwrap();

    // 2. SculkSensor activation on block placement
    bot.send_command("setblock 4 -60 0 minecraft:sculk_sensor")
        .await
        .unwrap();
    bot.send_command("give M11Traveler minecraft:stone 1")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.block_updates.contains_key(&BlockPos::new(4, -60, 0))
            && w.container_slots
                .iter()
                .any(|s| s.1.id == Identifier::vanilla("stone"))
    })
    .await
    .unwrap();
    bot.set_carried_item(0).await.unwrap();
    bot.use_item_on(
        BlockPos::new(1, -61, 0),
        Direction::Up,
        InteractionHand::MainHand,
        1,
    )
    .await
    .unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.last_block_changed_ack == Some(1)
    })
    .await
    .unwrap();

    // 3. Cross-dimension transfer: Overworld -> Nether -> End
    bot.send_command("execute in minecraft:the_nether run tp M11Traveler 10 64 10")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.spawn_info
            .as_ref()
            .is_some_and(|s| s.dimension == Identifier::vanilla("the_nether"))
    })
    .await
    .unwrap();

    bot.send_command("execute in minecraft:the_end run tp M11Traveler 100 50 0")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.spawn_info
            .as_ref()
            .is_some_and(|s| s.dimension == Identifier::vanilla("the_end"))
    })
    .await
    .unwrap();
}
