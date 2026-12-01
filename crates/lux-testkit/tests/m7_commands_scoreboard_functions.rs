//! M7 multi-core integration test under `ThreadingMode::Regional(2, 2)`:
//! Scoreboards, teams, bossbars, gamerules, tags, execute chains, data storage,
//! titles, xp, tick rate, and live tab completion across separate region workers.

use std::time::Duration;

use lux_core::{GameType, Identifier, uuid_util};
use lux_protocol::packets::play::{
    BossBarColor, ClientCommand, ClientCommandAction, CommandSuggestion,
};
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m7_multicore_commands_scoreboard_teams_bossbars_execute() {
    let op_id = uuid_util::create_offline_player_uuid("Alpha");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Creative;
    cfg.server.operators = vec![op_id];
    let sc = Scenario::start(cfg).expect("start M7 regional server");

    let mut cfg_a = BotConfig::offline("Alpha");
    cfg_a.port = sc.addr.port();
    let mut bot_a = Bot::join(sc.addr, cfg_a).await.unwrap();
    bot_a
        .pump_until(Duration::from_secs(10), |w| {
            w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
        })
        .await
        .unwrap();

    let mut bot_b = sc.join_ready_bot("Beta").await.unwrap();
    // Place Beta across the region boundary in region (1, 0) while Alpha stays in region (0, 0)
    bot_a.send_command("tp Beta 270.5 -60 8.5").await.unwrap();
    bot_b
        .pump_until(Duration::from_secs(10), |w| w.position[0] > 265.0)
        .await
        .unwrap();

    // Verify join synced default gamerules
    assert_eq!(
        bot_a
            .world
            .game_rules
            .get(&Identifier::vanilla("random_tick_speed"))
            .map(String::as_str),
        Some("3")
    );

    // 1. Scoreboard + cross-region player score sync + execute store
    for cmd in [
        "scoreboard objectives add kills dummy \"Total Kills\"",
        "scoreboard objectives setdisplay sidebar kills",
        "scoreboard players set Alpha kills 10",
        "scoreboard players set Beta kills 4",
        "scoreboard players operation Alpha kills += Beta kills",
    ] {
        bot_a.send_command(cmd).await.unwrap();
    }

    for bot in [&mut bot_a, &mut bot_b] {
        bot.pump_until(Duration::from_secs(10), |w| {
            w.objectives.contains_key("kills")
                && w.display_slots.get(&1).map(String::as_str) == Some("kills")
                && w.scores.get(&("Alpha".into(), "kills".into())) == Some(&14)
                && w.scores.get(&("Beta".into(), "kills".into())) == Some(&4)
        })
        .await
        .unwrap();
    }

    // 2. Teams + Bossbars + Titles + Gamerules
    for cmd in [
        "team add blue \"Blue Team\"",
        "team modify blue color aqua",
        "team join blue Beta",
        "bossbar add lux:raid \"Boss Fight\"",
        "bossbar set lux:raid max 200",
        "bossbar set lux:raid value 50",
        "bossbar set lux:raid color purple",
        "bossbar set lux:raid players @a",
        "gamerule random_tick_speed 7",
        "title Beta title \"Welcome\"",
        "title Beta times 5 20 5",
    ] {
        bot_a.send_command(cmd).await.unwrap();
    }

    bot_b
        .pump_until(Duration::from_secs(10), |w| {
            w.teams
                .get("blue")
                .is_some_and(|(_, members)| members.iter().any(|m| m == "Beta"))
                && w.boss_bars.values().any(|(_, prog, color, _, _)| {
                    (*prog - 0.25).abs() < 1e-4 && *color == BossBarColor::Purple
                })
                && w.game_rules
                    .get(&Identifier::vanilla("random_tick_speed"))
                    .map(String::as_str)
                    == Some("7")
                && w.title.is_some()
                && w.title_times == Some((5, 20, 5))
        })
        .await
        .unwrap();

    // 3. Tag + Selector options + Cross-region Execute + XP + Data Storage + Tick Rate
    bot_a.send_command("tag Beta add vip").await.unwrap();
    // Wait for cross-region `ModifyEntityTag` inbox delivery and snapshot publish
    bot_b.pump_for(Duration::from_millis(200)).await.unwrap();

    for cmd in [
        "execute as @a[tag=vip] at @s if score Alpha kills matches 14 store result storage lux:run total int 2 run xp add @s 4 levels",
        "tick rate 40",
    ] {
        bot_a.send_command(cmd).await.unwrap();
    }

    bot_b
        .pump_until(Duration::from_secs(10), |w| {
            w.experience_level >= 4 && (w.tick_rate - 40.0).abs() < 0.1
        })
        .await
        .unwrap();

    // 4. RequestGameruleValues + CommandSuggestion roundtrip over the wire
    bot_a
        .send_raw_play(&ClientCommand {
            action: ClientCommandAction::RequestGameruleValues,
        })
        .await
        .unwrap();
    bot_a
        .send_raw_play(&CommandSuggestion {
            id: 42,
            command: "/scoreboard ".into(),
        })
        .await
        .unwrap();
    bot_a
        .pump_until(Duration::from_secs(10), |w| {
            w.last_suggestions
                .as_ref()
                .is_some_and(|s| s.id == 42 && !s.suggestions.is_empty())
        })
        .await
        .unwrap();

    let sugg = bot_a.world.last_suggestions.as_ref().unwrap();
    assert!(
        sugg.suggestions
            .iter()
            .any(|s| s.text == "objectives" || s.text == "players"),
        "expected scoreboard subcommands, got {:?}",
        sugg.suggestions
    );

    bot_a.disconnect().await;
    bot_b.disconnect().await;
}
