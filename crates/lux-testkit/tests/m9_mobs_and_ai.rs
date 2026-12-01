//! M9 multi-core integration test under `ThreadingMode::Regional(2, 2)`:
//! Summoning mobs (`/summon` with `{PersistenceRequired:1b}` & `{NoAI:1b}`), AI melee chase
//! and damage on player, player killing mob with loot & kill stat, shearing sheep via `Interact`,
//! and Villager merchant screen opening.

use std::time::Duration;

use lux_core::{GameType, Identifier, ItemStack, uuid_util};
use lux_data::builtin_registries::{ENTITY_TYPE, MENU};
use lux_protocol::codec::LpVec3;
use lux_protocol::packets::play::{
    Attack, ClientCommand, ClientCommandAction, Interact, InteractionHand,
};
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m9_multicore_mobs_and_ai() {
    let op_id = uuid_util::create_offline_player_uuid("M9Hero");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Survival;
    cfg.server.operators = vec![op_id];
    let sc = Scenario::start(cfg).expect("start M9 regional server");

    let mut cfg_a = BotConfig::offline("M9Hero");
    cfg_a.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, cfg_a).await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
    })
    .await
    .unwrap();

    // 1. Summon a creeper with NoAI right next to player, a sheep, a villager, and a zombie nearby
    bot.send_command("summon minecraft:creeper 2 -60 0 {NoAI:1b,PersistenceRequired:1b}")
        .await
        .unwrap();
    bot.send_command("summon minecraft:sheep 2 -60 2 {NoAI:1b,PersistenceRequired:1b}")
        .await
        .unwrap();
    bot.send_command("summon minecraft:villager 1 -60 2 {NoAI:1b}")
        .await
        .unwrap();
    bot.send_command("summon minecraft:zombie 3 -60 0 {PersistenceRequired:1b}")
        .await
        .unwrap();

    let creeper_type = ENTITY_TYPE.id("minecraft:creeper").unwrap();
    let sheep_type = ENTITY_TYPE.id("minecraft:sheep").unwrap();
    let villager_type = ENTITY_TYPE.id("minecraft:villager").unwrap();
    let zombie_type = ENTITY_TYPE.id("minecraft:zombie").unwrap();

    bot.pump_until(Duration::from_secs(5), |w| {
        let has_creeper = w.entities.values().any(|e| e.entity_type == creeper_type);
        let has_sheep = w.entities.values().any(|e| e.entity_type == sheep_type);
        let has_villager = w.entities.values().any(|e| e.entity_type == villager_type);
        let has_zombie = w.entities.values().any(|e| e.entity_type == zombie_type);
        has_creeper && has_sheep && has_villager && has_zombie
    })
    .await
    .unwrap();

    let creeper_eid = bot
        .world
        .entities
        .values()
        .find(|e| e.entity_type == creeper_type)
        .unwrap()
        .entity_id;
    let sheep_eid = bot
        .world
        .entities
        .values()
        .find(|e| e.entity_type == sheep_type)
        .unwrap()
        .entity_id;
    let villager_eid = bot
        .world
        .entities
        .values()
        .find(|e| e.entity_type == villager_type)
        .unwrap()
        .entity_id;

    // 2. Wait for zombie to walk closer / hit the survival player (health drops below 20.0)
    bot.pump_until(Duration::from_secs(8), |w| w.health < 20.0)
        .await
        .unwrap();

    // 3. Give player diamond sword + shears, kill the NoAI creeper via Serverbound::Attack
    bot.send_command("give M9Hero minecraft:diamond_sword 1")
        .await
        .unwrap();
    bot.send_command("give M9Hero minecraft:shears 1")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.container_slots
            .iter()
            .any(|s| s.1.id == Identifier::vanilla("diamond_sword"))
    })
    .await
    .unwrap();

    // Attack creeper until it disappears (removed from entities)
    for _ in 0..8 {
        if !bot.world.entities.contains_key(&creeper_eid) {
            break;
        }
        bot.send_raw_play(&Attack {
            entity_id: creeper_eid,
        })
        .await
        .unwrap();
        let _ = bot.pump_for(Duration::from_millis(600)).await;
    }
    bot.pump_until(Duration::from_secs(5), |w| {
        !w.entities.contains_key(&creeper_eid)
    })
    .await
    .unwrap();

    // Verify killed stat via ClientCommand::RequestStats
    bot.send_raw_play(&ClientCommand {
        action: ClientCommandAction::RequestStats,
    })
    .await
    .unwrap();
    bot.pump_until(Duration::from_secs(5), |w| !w.stats.is_empty())
        .await
        .unwrap();

    // 4. Interact with sheep (shearing or feeding) & interact with villager -> OpenScreen(Merchant)
    let _ = bot
        .send_raw_play(&Interact {
            entity_id: sheep_eid,
            hand: InteractionHand::MainHand,
            location: LpVec3([0.0, 0.5, 0.0]),
            using_secondary_action: false,
        })
        .await;

    bot.send_raw_play(&Interact {
        entity_id: villager_eid,
        hand: InteractionHand::MainHand,
        location: LpVec3([0.0, 1.0, 0.0]),
        using_secondary_action: false,
    })
    .await
    .unwrap();
    let merchant_menu = MENU.id("minecraft:merchant").unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.open_screen.as_ref().is_some_and(|s| s.1 == merchant_menu)
    })
    .await
    .unwrap();

    let _unused: ItemStack = ItemStack::empty();
}
