//! M10 multi-core integration test under `ThreadingMode::Regional(2, 2)`:
//! Parallel NoiseWorldGenerator + carvers + features + structures across multiple worker threads,
//! plus `/locate structure` and `/locate biome`.

use std::time::Duration;

use lux_core::{GameType, uuid_util};
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m10_parallel_worldgen_and_locate() {
    let op_id = uuid_util::create_offline_player_uuid("M10Explorer");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Creative;
    cfg.server.operators = vec![op_id];
    cfg.server.world_seed = 20263;
    cfg.server.use_noise_worldgen = true;
    cfg.server.view_distance = 4;
    let sc = Scenario::start(cfg).expect("start M10 noise regional server");

    let mut bcfg = BotConfig::offline("M10Explorer");
    bcfg.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, bcfg).await.unwrap();
    bot.pump_until(Duration::from_secs(15), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent && w.chunks.len() >= 9
    })
    .await
    .unwrap();

    // Run `/locate structure` and `/locate biome`
    bot.send_command("locate structure minecraft:village")
        .await
        .unwrap();
    bot.send_command("locate biome minecraft:plains")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        let has_struct = w
            .chat_log
            .iter()
            .any(|c| format!("{c:?}").contains("minecraft:village"));
        let has_biome = w
            .chat_log
            .iter()
            .any(|c| format!("{c:?}").contains("minecraft:plains"));
        has_struct && has_biome
    })
    .await
    .unwrap();
}
