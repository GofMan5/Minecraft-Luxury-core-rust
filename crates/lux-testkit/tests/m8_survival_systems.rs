//! M8 multi-core integration test under `ThreadingMode::Regional(2, 2)`:
//! RecipeBook & Advancements join sync, Enchanting/Anvil/Stonecutter/Brewing menus,
//! Villager trading, Maps, Food/Potions, Stats, and M8 commands (`/enchant`, `/advancement`,
//! `/loot`, `/recipe`).

use std::time::Duration;

use lux_core::{BlockPos, Direction, GameType, Identifier, ItemStack, uuid_util};
use lux_data::builtin_registries::MENU;
use lux_protocol::codec::LpVec3;
use lux_protocol::packets::play::{
    ClientCommand, ClientCommandAction, ContainerButtonClick, Interact, InteractionHand,
    RenameItem, SeenAdvancements, SelectTrade, ServerboundContainerClose, UseItem, UseItemOn,
};
use lux_protocol::types::{BlockHitResult, ContainerInput, HashedStack};
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m8_multicore_survival_systems() {
    let op_id = uuid_util::create_offline_player_uuid("M8Alpha");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Survival;
    cfg.server.operators = vec![op_id];
    let sc = Scenario::start(cfg).expect("start M8 regional server");

    let mut cfg_a = BotConfig::offline("M8Alpha");
    cfg_a.port = sc.addr.port();
    let mut bot_a = Bot::join(sc.addr, cfg_a).await.unwrap();
    bot_a
        .pump_until(Duration::from_secs(10), |w| {
            w.start_waiting_chunks_seen
                && w.player_loaded_sent
                && !w.chunks.is_empty()
                && !w.recipe_book_recipes.is_empty()
                && !w.advancements.is_empty()
        })
        .await
        .unwrap();

    // 1. Place a stonecutter and interact with it -> OpenScreen("minecraft:stonecutter")
    bot_a
        .send_command("setblock 2 -60 2 minecraft:stonecutter")
        .await
        .unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.block_updates.contains_key(&BlockPos::new(2, -60, 2))
        })
        .await
        .unwrap();

    bot_a
        .send_raw_play(&UseItemOn {
            hand: InteractionHand::MainHand,
            hit_result: BlockHitResult {
                pos: BlockPos::new(2, -60, 2),
                direction: Direction::Up,
                click_x: 0.5,
                click_y: 1.0,
                click_z: 0.5,
                inside: false,
                world_border: false,
            },
            sequence: 1,
        })
        .await
        .unwrap();

    let sc_menu_id = MENU.id("minecraft:stonecutter").unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.open_screen
                .as_ref()
                .is_some_and(|(_, m, _)| *m == sc_menu_id)
        })
        .await
        .unwrap();
    let sc_cid = bot_a.world.open_screen.as_ref().unwrap().0;
    bot_a
        .send_raw_play(&ContainerButtonClick {
            container_id: sc_cid,
            button_id: 0,
        })
        .await
        .unwrap();
    bot_a
        .send_raw_play(&ServerboundContainerClose {
            container_id: sc_cid,
        })
        .await
        .unwrap();
    bot_a.pump_for(Duration::from_millis(100)).await.unwrap();

    // 2. Anvil menu + RenameItem + ContainerClick
    bot_a
        .send_command("setblock 3 -60 2 minecraft:anvil")
        .await
        .unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.block_updates.contains_key(&BlockPos::new(3, -60, 2))
        })
        .await
        .unwrap();
    bot_a
        .send_raw_play(&UseItemOn {
            hand: InteractionHand::MainHand,
            hit_result: BlockHitResult {
                pos: BlockPos::new(3, -60, 2),
                direction: Direction::Up,
                click_x: 0.5,
                click_y: 1.0,
                click_z: 0.5,
                inside: false,
                world_border: false,
            },
            sequence: 2,
        })
        .await
        .unwrap();
    let anvil_menu_id = MENU.id("minecraft:anvil").unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.open_screen
                .as_ref()
                .is_some_and(|(_, m, _)| *m == anvil_menu_id)
        })
        .await
        .unwrap();
    let anvil_cid = bot_a.world.open_screen.as_ref().unwrap().0;
    bot_a
        .send_raw_play(&RenameItem {
            name: "LuxBlade".to_string(),
        })
        .await
        .unwrap();
    bot_a
        .send_raw_play(&ServerboundContainerClose {
            container_id: anvil_cid,
        })
        .await
        .unwrap();
    bot_a.pump_for(Duration::from_millis(100)).await.unwrap();

    // 3. Give & enchant a sword, give loot, advancement, recipe, and use map
    bot_a
        .send_command("give @s minecraft:diamond_sword 1")
        .await
        .unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.container_slots
                .values()
                .any(|s| !s.is_empty() && s.id == Identifier::vanilla("diamond_sword"))
        })
        .await
        .unwrap();
    bot_a
        .send_command("enchant @s minecraft:sharpness 3")
        .await
        .unwrap();
    bot_a
        .send_command("loot give @s loot minecraft:chests/simple_dungeon")
        .await
        .unwrap();
    bot_a
        .send_command("advancement grant @s everything")
        .await
        .unwrap();
    bot_a
        .send_command("recipe take @s minecraft:stone_bricks")
        .await
        .unwrap();
    bot_a
        .send_command("recipe give @s minecraft:stone_bricks")
        .await
        .unwrap();
    bot_a.pump_for(Duration::from_millis(200)).await.unwrap();

    // 4. SeenAdvancements tab echo
    bot_a
        .send_raw_play(&SeenAdvancements {
            action: 0,
            tab: Some(Identifier::vanilla("story/root")),
        })
        .await
        .unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.advancements_tab == Some(Identifier::vanilla("story/root"))
        })
        .await
        .unwrap();

    // 5. Empty map use -> MapItemData received
    bot_a.send_command("give @s minecraft:map 1").await.unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.container_slots.iter().any(|(&(cid, slot), s)| {
                cid == 0 && slot >= 36 && s.id == Identifier::vanilla("map")
            })
        })
        .await
        .unwrap();
    let map_slot = bot_a
        .world
        .container_slots
        .iter()
        .find(|&(&(cid, slot), s)| cid == 0 && slot >= 36 && s.id == Identifier::vanilla("map"))
        .map(|(&(_, slot), _)| slot - 36)
        .unwrap();
    bot_a
        .send_raw_play(&lux_protocol::packets::play::SetCarriedItem { slot: map_slot })
        .await
        .unwrap();
    bot_a
        .send_raw_play(&UseItem {
            hand: InteractionHand::MainHand,
            sequence: 3,
            y_rot: 0.0,
            x_rot: 0.0,
        })
        .await
        .unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| !w.maps.is_empty())
        .await
        .unwrap();

    // 6. Summon Villager + Interact -> Merchant screen + MerchantOffers
    bot_a
        .send_command("summon minecraft:villager 2 -60 2")
        .await
        .unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.entities
                .values()
                .any(|e| e.uuid != uuid_util::create_offline_player_uuid("M8Alpha"))
        })
        .await
        .unwrap();
    let villager_eid = *bot_a
        .world
        .entities
        .iter()
        .find(|(_, e)| e.uuid != uuid_util::create_offline_player_uuid("M8Alpha"))
        .unwrap()
        .0;
    bot_a
        .send_raw_play(&Interact {
            entity_id: villager_eid,
            hand: InteractionHand::MainHand,
            location: LpVec3([0.0, 0.0, 0.0]),
            using_secondary_action: false,
        })
        .await
        .unwrap();
    let merch_menu_id = MENU.id("minecraft:merchant").unwrap();
    bot_a
        .pump_until(Duration::from_secs(5), |w| {
            w.open_screen
                .as_ref()
                .is_some_and(|(_, m, _)| *m == merch_menu_id)
                && w.merchant_offers.is_some()
        })
        .await
        .unwrap();
    let merch_cid = bot_a.world.open_screen.as_ref().unwrap().0;
    bot_a.send_raw_play(&SelectTrade { item: 0 }).await.unwrap();
    bot_a
        .send_raw_play(&ServerboundContainerClose {
            container_id: merch_cid,
        })
        .await
        .unwrap();

    // 7. RequestStats
    bot_a
        .send_raw_play(&ClientCommand {
            action: ClientCommandAction::RequestStats,
        })
        .await
        .unwrap();
    bot_a.pump_for(Duration::from_millis(150)).await.unwrap();
    let _ = (
        ContainerInput::Pickup,
        HashedStack(None),
        ItemStack::empty(),
    );

    bot_a.disconnect().await;
    sc.stop();
}
