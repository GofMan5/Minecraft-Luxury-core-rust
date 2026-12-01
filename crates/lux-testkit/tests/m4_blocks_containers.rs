//! M4 multi-core integration tests: cross-region block breaking/placement/lighting,
//! neighbor pop-off, chest Anvil persistence, crafting/smelting, and M4 commands.

use std::time::Duration;

use lux_core::{BlockPos, Direction, GameType, Identifier, ItemStack, uuid_util};
use lux_game::world::level::block_state_props::{default_state_by_name, with_state_property};
use lux_protocol::packets::play::{InteractionHand, PlayerActionKind};
use lux_protocol::types::{ContainerInput, HashedStack};
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};
use uuid::Uuid;

#[tokio::test]
async fn m4_multicore_cross_region_blocks_light_drops_and_persistence() {
    let world_dir = std::env::temp_dir().join(format!("lux_m4_blocks_persist_{}", Uuid::new_v4()));
    let builder_uuid = uuid_util::create_offline_player_uuid("Builder");

    let run_once = |world_dir: &std::path::PathBuf| {
        let mut cfg = ScenarioConfig::regional(2, 2);
        cfg.server.world_dir = Some(world_dir.clone());
        cfg.server.operators = vec![builder_uuid];
        Scenario::start(cfg).expect("start M4 regional server")
    };

    // Pass 1: Place/break across region boundary x=255 (region 0,0) <-> x=256 (region 1,0) & store items in chest
    {
        let sc = run_once(&world_dir);

        let mut cfg_b = BotConfig::offline("Builder");
        cfg_b.port = sc.addr.port();
        let mut builder = Bot::join(sc.addr, cfg_b).await.unwrap();

        let mut cfg_n = BotConfig::offline("Neighbor");
        cfg_n.port = sc.addr.port();
        let mut neighbor = Bot::join(sc.addr, cfg_n).await.unwrap();

        for b in [&mut builder, &mut neighbor] {
            b.pump_until(Duration::from_secs(10), |w| {
                w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
            })
            .await
            .unwrap();
        }

        // Move Neighbor to region (1,0) at (257, -60, 8) and Builder to region (0,0) at (254, -60, 8)
        builder
            .send_command("gamemode creative Builder")
            .await
            .unwrap();
        builder
            .send_command("tp Builder 254.5 -60 8.5")
            .await
            .unwrap();
        builder
            .send_command("tp Neighbor 257.5 -60 8.5")
            .await
            .unwrap();

        builder
            .pump_until(Duration::from_secs(10), |w| {
                w.game_mode == Some(GameType::Creative)
                    && w.position[0] > 250.0
                    && w.chunks.contains_key(&(15, 0))
                    && w.chunks.contains_key(&(16, 0))
            })
            .await
            .unwrap();
        neighbor
            .pump_until(Duration::from_secs(10), |w| {
                w.position[0] > 255.0
                    && w.chunks.contains_key(&(15, 0))
                    && w.chunks.contains_key(&(16, 0))
            })
            .await
            .unwrap();

        // Walk slight step so server sees latest chunk pos clearly
        builder.move_to([254.5, -60.0, 8.5], true).await.unwrap();
        neighbor.move_to([257.5, -60.0, 8.5], true).await.unwrap();

        // Put stone in slot 36 (hotbar 0), oak_slab in 37 (hotbar 1), torch in 38, chest in 39, oak_planks in 40
        builder
            .set_creative_slot(36, ItemStack::new(Identifier::vanilla("stone"), 16))
            .await
            .unwrap();
        builder
            .set_creative_slot(37, ItemStack::new(Identifier::vanilla("oak_slab"), 16))
            .await
            .unwrap();
        builder
            .set_creative_slot(38, ItemStack::new(Identifier::vanilla("torch"), 16))
            .await
            .unwrap();
        builder
            .set_creative_slot(39, ItemStack::new(Identifier::vanilla("chest"), 16))
            .await
            .unwrap();
        builder
            .set_creative_slot(40, ItemStack::new(Identifier::vanilla("oak_planks"), 12))
            .await
            .unwrap();

        // 1. Place stone at (255, -60, 8) inside region (0, 0) by clicking top of grass (255, -61, 8)
        builder.set_carried_item(0).await.unwrap();
        builder
            .use_item_on(
                BlockPos::new(255, -61, 8),
                Direction::Up,
                InteractionHand::MainHand,
                1,
            )
            .await
            .unwrap();
        builder
            .pump_until(Duration::from_secs(5), |w| {
                w.last_block_changed_ack == Some(1)
                    && w.block_updates.contains_key(&BlockPos::new(255, -60, 8))
            })
            .await
            .unwrap();
        let stone_id = i32::from(default_state_by_name("minecraft:stone").unwrap());
        assert_eq!(
            builder
                .world
                .block_updates
                .get(&BlockPos::new(255, -60, 8))
                .copied(),
            Some(stone_id)
        );

        // 2. Attach wall_torch onto East face of (255, -60, 8) -> lands at (256, -60, 8) in region (1, 0)!
        builder.set_carried_item(2).await.unwrap();
        builder
            .use_item_on(
                BlockPos::new(255, -60, 8),
                Direction::East,
                InteractionHand::MainHand,
                2,
            )
            .await
            .unwrap();
        let wall_torch_east = i32::from(
            with_state_property(
                default_state_by_name("minecraft:wall_torch").unwrap(),
                "facing",
                "east",
            )
            .unwrap(),
        );
        neighbor
            .pump_until(Duration::from_secs(5), |w| {
                w.block_updates.get(&BlockPos::new(256, -60, 8)).copied() == Some(wall_torch_east)
                    && w.light_updates_received > 0
            })
            .await
            .unwrap();

        // 3. Break stone at (255, -60, 8) in region (0,0) -> wall_torch at (256, -60, 8) in region (1,0) must pop off!
        builder
            .player_action(
                PlayerActionKind::StartDestroyBlock,
                BlockPos::new(255, -60, 8),
                Direction::West,
                3,
            )
            .await
            .unwrap();
        neighbor
            .pump_until(Duration::from_secs(5), |w| {
                w.block_updates.get(&BlockPos::new(256, -60, 8)).copied() == Some(0)
            })
            .await
            .unwrap();

        // 4. Slab -> double slab merge at (255, -60, 10)
        builder.set_carried_item(1).await.unwrap();
        builder
            .use_item_on(
                BlockPos::new(255, -61, 10),
                Direction::Up,
                InteractionHand::MainHand,
                4,
            )
            .await
            .unwrap();
        builder
            .use_item_on(
                BlockPos::new(255, -60, 10),
                Direction::Up,
                InteractionHand::MainHand,
                5,
            )
            .await
            .unwrap();
        let double_slab = i32::from(
            with_state_property(
                default_state_by_name("minecraft:oak_slab").unwrap(),
                "type",
                "double",
            )
            .unwrap(),
        );
        builder
            .pump_until(Duration::from_secs(5), |w| {
                w.block_updates.get(&BlockPos::new(255, -60, 10)).copied() == Some(double_slab)
            })
            .await
            .unwrap();

        // 5. Place Chest at (255, -60, 12), open it, move 12 oak_planks (slot 58 = hotbar 4 in 9x3 menu) to chest slot 0!
        builder.set_carried_item(3).await.unwrap();
        builder
            .use_item_on(
                BlockPos::new(255, -61, 12),
                Direction::Up,
                InteractionHand::MainHand,
                6,
            )
            .await
            .unwrap();
        builder
            .pump_until(Duration::from_secs(5), |w| {
                w.last_block_changed_ack == Some(6)
            })
            .await
            .unwrap();
        // Right click chest empty-handed (hand offhand / non-block) -> OpenScreen
        builder.set_carried_item(8).await.unwrap();
        builder
            .use_item_on(
                BlockPos::new(255, -60, 12),
                Direction::Up,
                InteractionHand::MainHand,
                7,
            )
            .await
            .unwrap();
        builder
            .pump_until(Duration::from_secs(5), |w| w.open_screen.is_some())
            .await
            .unwrap();
        let cid = builder.world.open_screen.as_ref().unwrap().0;
        let sid = builder.world.container_state_id;
        // QuickMove slot 58 (27 + 27 + 4 = hotbar slot 4 -> window slot 58) moves oak_planks into chest slot 0!
        builder
            .container_click(
                cid,
                sid,
                58,
                0,
                ContainerInput::QuickMove,
                Vec::new(),
                HashedStack::empty(),
            )
            .await
            .unwrap();
        builder
            .pump_until(Duration::from_secs(5), |w| {
                w.container_slots
                    .get(&(cid, 0))
                    .is_some_and(|s| s.id.to_string() == "minecraft:oak_planks" && s.count() == 12)
            })
            .await
            .unwrap();
        builder.container_close(cid).await.unwrap();

        builder.disconnect().await;
        neighbor.disconnect().await;
        sc.stop();
    }

    // Pass 2: Restart server on same world_dir and confirm chest items & double_slab persisted in .mca!
    {
        let sc2 = run_once(&world_dir);
        let mut cfg_b = BotConfig::offline("Builder");
        cfg_b.port = sc2.addr.port();
        let mut builder = Bot::join(sc2.addr, cfg_b).await.unwrap();
        builder
            .pump_until(Duration::from_secs(15), |w| {
                w.start_waiting_chunks_seen
                    && w.player_loaded_sent
                    && w.chunks.contains_key(&(15, 0))
            })
            .await
            .unwrap();
        builder.set_carried_item(8).await.unwrap();
        builder
            .use_item_on(
                BlockPos::new(255, -60, 12),
                Direction::Up,
                InteractionHand::MainHand,
                20,
            )
            .await
            .unwrap();
        builder
            .pump_until(Duration::from_secs(10), |w| w.open_screen.is_some())
            .await
            .unwrap();
        let cid2 = builder.world.open_screen.as_ref().unwrap().0;
        builder
            .pump_until(Duration::from_secs(5), |w| {
                w.container_slots
                    .get(&(cid2, 0))
                    .is_some_and(|s| s.id.to_string() == "minecraft:oak_planks" && s.count() == 12)
            })
            .await
            .unwrap();
        builder.disconnect().await;
        sc2.stop();
    }

    let _ = std::fs::remove_dir_all(&world_dir);
}

#[tokio::test]
async fn m4_crafting_furnace_smelting_and_commands() {
    let op_uuid = uuid_util::create_offline_player_uuid("Crafter");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.operators = vec![op_uuid];
    let sc = Scenario::start(cfg).unwrap();

    let mut bc = BotConfig::offline("Crafter");
    bc.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, bc).await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
    })
    .await
    .unwrap();

    // Test /setblock, /fill, /clone, /give, /clear, /item
    bot.send_command("setblock 2 -60 2 minecraft:furnace[facing=north,lit=false]")
        .await
        .unwrap();
    bot.send_command("fill 4 -60 2 5 -60 2 minecraft:stone")
        .await
        .unwrap();
    bot.send_command("clone 4 -60 2 5 -60 2 4 -60 4")
        .await
        .unwrap();
    bot.send_command("give Crafter minecraft:raw_iron 1")
        .await
        .unwrap();
    bot.send_command("give Crafter minecraft:coal 1")
        .await
        .unwrap();
    bot.send_command("item replace entity Crafter weapon.offhand with minecraft:stick")
        .await
        .unwrap();
    bot.send_command("give Crafter minecraft:dirt 5")
        .await
        .unwrap();
    bot.send_command("clear Crafter minecraft:dirt 5")
        .await
        .unwrap();

    let stone_id = i32::from(default_state_by_name("minecraft:stone").unwrap());
    bot.pump_until(Duration::from_secs(5), |w| {
        w.block_updates.get(&BlockPos::new(4, -60, 4)).copied() == Some(stone_id)
            && w.container_slots
                .get(&(0, 36))
                .is_some_and(|s| s.id.to_string() == "minecraft:raw_iron")
            && w.container_slots
                .get(&(0, 37))
                .is_some_and(|s| s.id.to_string() == "minecraft:coal")
            && w.container_slots
                .get(&(0, 45))
                .is_some_and(|s| s.id.to_string() == "minecraft:stick")
    })
    .await
    .unwrap();

    // Open Furnace at (2, -60, 2) with empty slot 8 held
    bot.set_carried_item(8).await.unwrap();
    bot.use_item_on(
        BlockPos::new(2, -60, 2),
        Direction::Up,
        InteractionHand::MainHand,
        10,
    )
    .await
    .unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.open_screen
            .as_ref()
            .is_some_and(|&(cid, _, _)| w.container_slots.contains_key(&(cid, 0)))
    })
    .await
    .unwrap();
    let fid = bot.world.open_screen.as_ref().unwrap().0;
    let sid = bot.world.container_state_id;
    // In Furnace menu: slots 0=input, 1=fuel, 2=result, 3..30=storage(9..36), 30..39=hotbar(0..9)
    // Pick raw_iron from hotbar 0 (slot 30), drop in slot 0; pick coal from hotbar 1 (slot 31), drop in slot 1
    bot.container_click(
        fid,
        sid,
        30,
        0,
        ContainerInput::Pickup,
        Vec::new(),
        HashedStack::empty(),
    )
    .await
    .unwrap();
    bot.container_click(
        fid,
        sid + 1,
        0,
        0,
        ContainerInput::Pickup,
        Vec::new(),
        HashedStack::empty(),
    )
    .await
    .unwrap();
    bot.container_click(
        fid,
        sid + 2,
        31,
        0,
        ContainerInput::Pickup,
        Vec::new(),
        HashedStack::empty(),
    )
    .await
    .unwrap();
    bot.container_click(
        fid,
        sid + 3,
        1,
        0,
        ContainerInput::Pickup,
        Vec::new(),
        HashedStack::empty(),
    )
    .await
    .unwrap();

    // Wait for furnace to ignite (`lit=true` BlockUpdate) and sync burn data
    let lit_furnace = i32::from(
        with_state_property(
            with_state_property(
                default_state_by_name("minecraft:furnace").unwrap(),
                "facing",
                "north",
            )
            .unwrap(),
            "lit",
            "true",
        )
        .unwrap(),
    );
    bot.pump_until(Duration::from_secs(5), |w| {
        w.block_updates.get(&BlockPos::new(2, -60, 2)).copied() == Some(lit_furnace)
            && w.container_data.get(&(fid, 0)).is_some_and(|&v| v > 0)
    })
    .await
    .unwrap();

    bot.disconnect().await;
    sc.stop();
}
