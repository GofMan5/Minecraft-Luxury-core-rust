//! Optional differential comparison against Mojang's official 26.3 server jar.
//! Run explicitly with: `cargo test -p lux-testkit --features vanilla-diff`

#[cfg(feature = "vanilla-diff")]
mod diff {
    use std::path::Path;
    use std::time::Duration;

    use lux_client::{Bot, BotConfig};
    use lux_core::{BlockPos, Direction, GameType, ItemStack, uuid_util};
    use lux_data::version;
    use lux_protocol::packets::play::{InteractionHand, PlayerActionKind};
    use lux_testkit::vanilla::runner::VanillaProcess;
    use lux_testkit::{Scenario, ScenarioConfig, ordered_packet_names};
    use uuid::Uuid;

    #[tokio::test]
    async fn golden_vs_vanilla() {
        let jar = Path::new(r"D:\Projects\mc-reference\vanilla\server-26.3.jar");
        assert!(
            jar.is_file(),
            "Missing vanilla server jar at {}",
            jar.display()
        );

        let work = std::env::temp_dir().join(format!("lux_vanilla_diff_{}", Uuid::new_v4()));
        let van = VanillaProcess::spawn(jar, &work).unwrap();

        let mut sc_cfg = ScenarioConfig::sequential();
        sc_cfg.pack_dir =
            Some(Path::new(r"D:\Projects\mc-reference\vanilla\generated").to_path_buf());
        let sc = Scenario::start(sc_cfg).unwrap();

        let mut cfg_v = BotConfig::offline("DiffBot");
        cfg_v.port = van.addr.port();
        cfg_v.record_transcript = true;
        cfg_v.allow_vanilla_recipes = true;
        let mut bot_v = Bot::join(van.addr, cfg_v).await.unwrap();
        bot_v
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        let mut cfg_l = BotConfig::offline("DiffBot");
        cfg_l.port = sc.addr.port();
        cfg_l.record_transcript = true;
        let mut bot_l = Bot::join(sc.addr, cfg_l).await.unwrap();
        bot_l
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        // Exact registry counts & keys, heightmaps, and semantic section parity with Mojang 26.3!
        assert_eq!(bot_v.world.config_registries, bot_l.world.config_registries);
        assert_eq!(version::PROTOCOL, 777);

        let cv = &bot_v.world.chunks[&(0, 0)].chunk;
        let cl = &bot_l.world.chunks[&(0, 0)].chunk;
        assert_eq!(cv.buffer.len(), cl.buffer.len());
        assert_eq!(cv.heightmaps.len(), cl.heightmaps.len());
        let hm_l: indexmap::IndexMap<_, _> = cl.heightmaps.iter().cloned().collect();
        for (k, v) in &cv.heightmaps {
            assert_eq!(hm_l.get(k), Some(v), "heightmap mismatch for {k:?}");
        }

        let mut rv = &cv.buffer[..];
        let mut rl = &cl.buffer[..];
        let biome_count = *bot_l
            .world
            .config_registries
            .get(&lux_core::Identifier::vanilla("worldgen/biome"))
            .unwrap() as i32;
        for sec_idx in 0..24 {
            let mut sv = lux_game::world::level::chunk::level_chunk_section::LevelChunkSection::new(
                0,
                biome_count,
            );
            let mut sl = lux_game::world::level::chunk::level_chunk_section::LevelChunkSection::new(
                0,
                biome_count,
            );
            sv.read(&mut rv).unwrap();
            sl.read(&mut rl).unwrap();
            assert_eq!(
                sv.non_empty_blocks(),
                sl.non_empty_blocks(),
                "section {sec_idx} blocks"
            );
            assert_eq!(sv.fluids(), sl.fluids(), "section {sec_idx} fluids");
            for y in 0..16 {
                for z in 0..16 {
                    for x in 0..16 {
                        assert_eq!(
                            sv.get_block_state(x, y, z),
                            sl.get_block_state(x, y, z),
                            "mismatch at sec {sec_idx} ({x},{y},{z})"
                        );
                    }
                }
            }
            for y in 0..4 {
                for z in 0..4 {
                    for x in 0..4 {
                        assert_eq!(
                            sv.get_biome(x, y, z),
                            sl.get_biome(x, y, z),
                            "biome mismatch at sec {sec_idx} ({x},{y},{z})"
                        );
                    }
                }
            }
        }
        assert!(rv.is_empty() && rl.is_empty());

        // M3 light parity: dynamically computed ThreadedLevelLightEngine layers vs Mojang 26.3
        assert_eq!(
            cv_light_check(&bot_v.world.chunks[&(0, 0)]),
            cv_light_check(&bot_l.world.chunks[&(0, 0)])
        );

        let _names_v = ordered_packet_names(bot_v.transcript());
        let _names_l = ordered_packet_names(bot_l.transcript());

        bot_v.disconnect().await;
        bot_l.disconnect().await;
        drop(van);

        // M12 DataFix / level.dat schema parity against Mojang 26.3
        let van_level_dat = work.join("world").join("level.dat");
        if van_level_dat.is_file() {
            let van_nbt = lux_nbt::io::read_compressed(
                &mut std::io::BufReader::new(std::fs::File::open(&van_level_dat).unwrap()),
                &mut lux_nbt::NbtAccounter::unlimited_heap(),
            )
            .unwrap();
            assert_eq!(lux_datafix::DataFixer::read_data_version(&van_nbt), 5023);
            let mut leg = lux_nbt::CompoundTag::new();
            let mut leg_d = lux_nbt::CompoundTag::new();
            leg_d.insert("DataVersion", lux_nbt::Tag::Int(2586));
            leg_d.insert("SpawnX", lux_nbt::Tag::Int(0));
            leg_d.insert("SpawnY", lux_nbt::Tag::Int(64));
            leg_d.insert("SpawnZ", lux_nbt::Tag::Int(0));
            leg.insert("Data", lux_nbt::Tag::Compound(leg_d));
            lux_datafix::DataFixer::new_vanilla().update(
                lux_datafix::DataFixType::Level,
                &mut leg,
                2586,
                5023,
            );
            assert_eq!(
                lux_datafix::DataFixer::read_data_version(&leg),
                lux_datafix::DataFixer::read_data_version(&van_nbt)
            );
            if let (Some(lux_nbt::Tag::Compound(vd)), Some(lux_nbt::Tag::Compound(ld))) =
                (van_nbt.get("Data"), leg.get("Data"))
            {
                assert_eq!(vd.contains_key("spawn"), ld.contains_key("spawn"));
                assert_eq!(vd.contains_key("Version"), ld.contains_key("Version"));
            }
        }
        let _ = std::fs::remove_dir_all(&work);
    }

    fn canonicalize_light_channel(
        mask: &lux_protocol::codec::BitSet,
        empty_mask: &lux_protocol::codec::BitSet,
        updates: &[bytes::Bytes],
    ) -> Vec<(usize, Option<bytes::Bytes>)> {
        let max_sec = mask.len().max(empty_mask.len());
        let mut upd_iter = updates.iter();
        let mut out = Vec::new();
        for sec in 0..max_sec {
            if mask.get(sec) {
                let data = upd_iter.next().expect("matching light update layer");
                if data.iter().all(|&b| b == 0) {
                    out.push((sec, None));
                } else {
                    out.push((sec, Some(data.clone())));
                }
            } else if empty_mask.get(sec) {
                out.push((sec, None));
            }
        }
        assert!(upd_iter.next().is_none(), "unexpected trailing light layer");
        out
    }

    fn cv_light_check(
        c: &lux_protocol::packets::play::LevelChunkWithLight,
    ) -> (
        Vec<(usize, Option<bytes::Bytes>)>,
        Vec<(usize, Option<bytes::Bytes>)>,
    ) {
        (
            canonicalize_light_channel(
                &c.light.sky_y_mask,
                &c.light.empty_sky_y_mask,
                &c.light.sky_updates,
            ),
            canonicalize_light_channel(
                &c.light.block_y_mask,
                &c.light.empty_block_y_mask,
                &c.light.block_updates,
            ),
        )
    }

    #[tokio::test]
    async fn m2_full_nbt_registry_data_matches_vanilla() {
        let jar = Path::new(r"D:\Projects\mc-reference\vanilla\server-26.3.jar");
        assert!(
            jar.is_file(),
            "Missing vanilla server jar at {}",
            jar.display()
        );

        let work = std::env::temp_dir().join(format!("lux_vanilla_diff_m2_{}", Uuid::new_v4()));
        let van = VanillaProcess::spawn(jar, &work).unwrap();

        let mut sc_cfg = ScenarioConfig::sequential();
        sc_cfg.pack_dir =
            Some(Path::new(r"D:\Projects\mc-reference\vanilla\generated").to_path_buf());
        let sc = Scenario::start(sc_cfg).unwrap();

        // Force both servers to send FULL NBT RegistryData by advertising empty KnownPacks.
        let mut cfg_v = BotConfig::offline("DiffM2V");
        cfg_v.port = van.addr.port();
        cfg_v.allow_vanilla_recipes = true;
        cfg_v.known_packs_response = Some(Vec::new());
        let bot_v = Bot::join(van.addr, cfg_v).await.unwrap();

        let mut cfg_l = BotConfig::offline("DiffM2L");
        cfg_l.port = sc.addr.port();
        cfg_l.known_packs_response = Some(Vec::new());
        let bot_l = Bot::join(sc.addr, cfg_l).await.unwrap();

        assert_eq!(
            bot_v.world.config_registry_entries.len(),
            bot_l.world.config_registry_entries.len()
        );
        for (reg, van_entries) in &bot_v.world.config_registry_entries {
            let lux_entries = bot_l
                .world
                .config_registry_entries
                .get(reg)
                .unwrap_or_else(|| panic!("missing registry {reg}"));
            assert_eq!(
                van_entries.len(),
                lux_entries.len(),
                "entry count mismatch for {reg}"
            );
            for (vi, li) in van_entries.iter().zip(lux_entries.iter()) {
                assert_eq!(vi.0, li.0, "entry id mismatch in {reg}");
                assert!(
                    vi.1.is_some() && li.1.is_some(),
                    "expected Some(NBT) for {} in {reg} when known_packs=[]",
                    vi.0
                );
            }
            // Spot-check critical synced registries for expected keys & stripped server fields
            if reg.path() == "worldgen/biome" {
                let (_, v_plains) = van_entries
                    .iter()
                    .find(|(id, _)| id.to_string() == "minecraft:plains")
                    .unwrap();
                let (_, l_plains) = lux_entries
                    .iter()
                    .find(|(id, _)| id.to_string() == "minecraft:plains")
                    .unwrap();
                if let (Some(lux_nbt::Tag::Compound(vc)), Some(lux_nbt::Tag::Compound(lc))) =
                    (v_plains, l_plains)
                {
                    assert_eq!(vc.get("temperature"), lc.get("temperature"));
                    assert_eq!(vc.get("downfall"), lc.get("downfall"));
                    assert_eq!(vc.get("has_precipitation"), lc.get("has_precipitation"));
                    assert!(lc.get("features").is_none());
                    assert!(lc.get("spawners").is_none());
                    assert!(lc.get("carvers").is_none());
                } else {
                    panic!("plains biome NBT must be a CompoundTag");
                }
            }
        }
        assert_eq!(bot_v.world.config_tags.len(), bot_l.world.config_tags.len());

        bot_v.disconnect().await;
        bot_l.disconnect().await;
        let _ = std::fs::remove_dir_all(&work);
    }

    #[tokio::test]
    async fn m4_commands_and_block_interactions_match_vanilla() {
        let jar = Path::new(r"D:\Projects\mc-reference\vanilla\server-26.3.jar");
        assert!(
            jar.is_file(),
            "Missing vanilla server jar at {}",
            jar.display()
        );

        let work = std::env::temp_dir().join(format!("lux_vanilla_m4_{}", Uuid::new_v4()));
        let mut van = VanillaProcess::spawn(jar, &work).unwrap();

        let mut sc_cfg = ScenarioConfig::sequential();
        sc_cfg.pack_dir =
            Some(Path::new(r"D:\Projects\mc-reference\vanilla\generated").to_path_buf());
        sc_cfg.server.operators = vec![uuid_util::create_offline_player_uuid("DiffM4")];
        let sc = Scenario::start(sc_cfg).unwrap();

        let mut cfg_v = BotConfig::offline("DiffM4");
        cfg_v.port = van.addr.port();
        cfg_v.allow_vanilla_recipes = true;
        let mut bot_v = Bot::join(van.addr, cfg_v).await.unwrap();
        bot_v
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        let mut cfg_l = BotConfig::offline("DiffM4");
        cfg_l.port = sc.addr.port();
        let mut bot_l = Bot::join(sc.addr, cfg_l).await.unwrap();
        bot_l
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        van.send_command("op DiffM4").unwrap();
        van.send_command("gamemode creative DiffM4").unwrap();
        van.send_command("tp DiffM4 3.5 -60 4.5").unwrap();
        bot_l
            .send_command("gamemode creative DiffM4")
            .await
            .unwrap();
        bot_l.send_command("tp DiffM4 3.5 -60 4.5").await.unwrap();

        bot_v
            .pump_until(Duration::from_secs(10), |w| {
                w.game_mode == Some(GameType::Creative)
                    && (w.position[0] - 3.5).abs() < 0.05
                    && (w.position[2] - 4.5).abs() < 0.05
            })
            .await
            .unwrap();
        bot_l
            .pump_until(Duration::from_secs(10), |w| {
                w.game_mode == Some(GameType::Creative)
                    && (w.position[0] - 3.5).abs() < 0.05
                    && (w.position[2] - 4.5).abs() < 0.05
            })
            .await
            .unwrap();
        bot_v.pump_for(Duration::from_millis(150)).await.unwrap();
        bot_l.pump_for(Duration::from_millis(150)).await.unwrap();

        // /setblock oak_slab[type=bottom] & /fill stone must yield bit-identical state IDs
        van.send_command("setblock 5 -60 4 minecraft:oak_slab[type=bottom]")
            .unwrap();
        van.send_command("fill 7 -60 4 8 -60 4 minecraft:stone")
            .unwrap();
        bot_l
            .send_command("setblock 5 -60 4 minecraft:oak_slab[type=bottom]")
            .await
            .unwrap();
        bot_l
            .send_command("fill 7 -60 4 8 -60 4 minecraft:stone")
            .await
            .unwrap();

        let slab_pos = BlockPos::new(5, -60, 4);
        let stone_pos = BlockPos::new(7, -60, 4);
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.block_updates.contains_key(&slab_pos) && w.block_updates.contains_key(&stone_pos)
            })
            .await
            .unwrap();
        }
        assert_eq!(
            bot_v.world.block_updates.get(&slab_pos),
            bot_l.world.block_updates.get(&slab_pos)
        );
        assert_eq!(
            bot_v.world.block_updates.get(&stone_pos),
            bot_l.world.block_updates.get(&stone_pos)
        );

        // /give oak_slab + Slab merge + destroy ack parity
        van.send_command("give DiffM4 minecraft:oak_slab 2")
            .unwrap();
        bot_l
            .send_command("give DiffM4 minecraft:oak_slab 2")
            .await
            .unwrap();
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.container_slots
                    .get(&(0, 36))
                    .is_some_and(|s| s.id.to_string() == "minecraft:oak_slab")
            })
            .await
            .unwrap();
            bot.set_carried_item(0).await.unwrap();
            bot.move_to([3.5, -60.0, 4.5], true).await.unwrap();
            bot.pump_for(Duration::from_millis(100)).await.unwrap();
        }
        let _ = ItemStack::empty();

        bot_v
            .use_item_on(slab_pos, Direction::Up, InteractionHand::MainHand, 11)
            .await
            .unwrap();
        bot_l
            .use_item_on(slab_pos, Direction::Up, InteractionHand::MainHand, 11)
            .await
            .unwrap();

        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.last_block_changed_ack == Some(11)
            })
            .await
            .unwrap();
            bot.pump_for(Duration::from_millis(100)).await.unwrap();
        }
        assert_eq!(
            bot_v.world.block_updates.get(&slab_pos),
            bot_l.world.block_updates.get(&slab_pos),
            "slab merge mismatch (van={:?}, lux={:?})",
            bot_v.world.block_updates.get(&slab_pos),
            bot_l.world.block_updates.get(&slab_pos),
        );

        bot_v
            .player_action(
                PlayerActionKind::StartDestroyBlock,
                stone_pos,
                Direction::West,
                12,
            )
            .await
            .unwrap();
        bot_l
            .player_action(
                PlayerActionKind::StartDestroyBlock,
                stone_pos,
                Direction::West,
                12,
            )
            .await
            .unwrap();

        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.last_block_changed_ack == Some(12)
                    && w.block_updates.get(&stone_pos).copied() == Some(0)
            })
            .await
            .unwrap();
        }

        bot_v.disconnect().await;
        bot_l.disconnect().await;
        let _ = std::fs::remove_dir_all(&work);
    }

    #[tokio::test]
    async fn m5_damage_effects_and_respawn_match_vanilla() {
        let jar = Path::new(r"D:\Projects\mc-reference\vanilla\server-26.3.jar");
        assert!(
            jar.is_file(),
            "Missing vanilla server jar at {}",
            jar.display()
        );

        let work = std::env::temp_dir().join(format!("lux_vanilla_m5_{}", Uuid::new_v4()));
        let mut van = VanillaProcess::spawn(jar, &work).unwrap();

        let mut sc_cfg = ScenarioConfig::sequential();
        sc_cfg.pack_dir =
            Some(Path::new(r"D:\Projects\mc-reference\vanilla\generated").to_path_buf());
        sc_cfg.server.gamemode = lux_core::GameType::Survival;
        sc_cfg.server.operators = vec![uuid_util::create_offline_player_uuid("DiffM5")];
        let sc = Scenario::start(sc_cfg).unwrap();

        let mut cfg_v = BotConfig::offline("DiffM5");
        cfg_v.port = van.addr.port();
        cfg_v.allow_vanilla_recipes = true;
        let mut bot_v = Bot::join(van.addr, cfg_v).await.unwrap();
        bot_v
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        let mut cfg_l = BotConfig::offline("DiffM5");
        cfg_l.port = sc.addr.port();
        let mut bot_l = Bot::join(sc.addr, cfg_l).await.unwrap();
        bot_l
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        van.send_command("op DiffM5").unwrap();
        van.send_command("effect give DiffM5 minecraft:speed 15 1")
            .unwrap();
        van.send_command("damage DiffM5 6 minecraft:generic")
            .unwrap();

        bot_l
            .send_command("effect give DiffM5 minecraft:speed 15 1")
            .await
            .unwrap();
        bot_l
            .send_command("damage DiffM5 6 minecraft:generic")
            .await
            .unwrap();

        let speed_id = lux_data::builtin_registries::MOB_EFFECT
            .id("minecraft:speed")
            .unwrap();
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                (w.health - 14.0).abs() < 0.01
                    && w.active_effects
                        .get(&speed_id)
                        .is_some_and(|&(amp, _)| amp == 1)
            })
            .await
            .unwrap();
        }
        assert_eq!(bot_v.world.health, bot_l.world.health);
        assert_eq!(
            bot_v.world.active_effects.get(&speed_id).map(|e| e.0),
            bot_l.world.active_effects.get(&speed_id).map(|e| e.0)
        );

        // /kill + PerformRespawn must reset health=20.0 & clear dead state identically
        van.send_command("kill DiffM5").unwrap();
        bot_l.send_command("kill DiffM5").await.unwrap();
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| w.dead && w.health <= 0.0)
                .await
                .unwrap();
            bot.perform_respawn().await.unwrap();
            bot.pump_until(Duration::from_secs(10), |w| {
                w.respawn_count >= 1 && !w.dead && (w.health - 20.0).abs() < 0.01
            })
            .await
            .unwrap();
        }
        assert_eq!(bot_v.world.health, bot_l.world.health);
        assert_eq!(bot_v.world.dead, bot_l.world.dead);

        bot_v.disconnect().await;
        bot_l.disconnect().await;
        let _ = std::fs::remove_dir_all(&work);
    }

    #[tokio::test]
    async fn m6_fluid_and_redstone_match_vanilla() {
        let jar = Path::new(r"D:\Projects\mc-reference\vanilla\server-26.3.jar");
        assert!(
            jar.is_file(),
            "Missing vanilla server jar at {}",
            jar.display()
        );

        let work = std::env::temp_dir().join(format!("lux_vanilla_m6_{}", Uuid::new_v4()));
        let mut van = VanillaProcess::spawn(jar, &work).unwrap();

        let mut sc_cfg = ScenarioConfig::sequential();
        sc_cfg.pack_dir =
            Some(Path::new(r"D:\Projects\mc-reference\vanilla\generated").to_path_buf());
        sc_cfg.server.operators = vec![uuid_util::create_offline_player_uuid("DiffM6")];
        let sc = Scenario::start(sc_cfg).unwrap();

        let mut cfg_v = BotConfig::offline("DiffM6");
        cfg_v.port = van.addr.port();
        cfg_v.allow_vanilla_recipes = true;
        let mut bot_v = Bot::join(van.addr, cfg_v).await.unwrap();
        bot_v
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        let mut cfg_l = BotConfig::offline("DiffM6");
        cfg_l.port = sc.addr.port();
        let mut bot_l = Bot::join(sc.addr, cfg_l).await.unwrap();
        bot_l
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        van.send_command("op DiffM6").unwrap();
        van.send_command("gamemode creative DiffM6").unwrap();
        van.send_command("tp DiffM6 4.5 -60 8.5").unwrap();
        bot_l
            .send_command("gamemode creative DiffM6")
            .await
            .unwrap();
        bot_l.send_command("tp DiffM6 4.5 -60 8.5").await.unwrap();

        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.game_mode == Some(GameType::Creative) && (w.position[0] - 4.5).abs() < 0.05
            })
            .await
            .unwrap();
        }
        bot_v.pump_for(Duration::from_millis(150)).await.unwrap();
        bot_l.pump_for(Duration::from_millis(150)).await.unwrap();

        // 1. Wire -> Repeater -> Sticky Piston -> Stone push parity + BlockEvent parity
        for cmd in [
            "setblock 2 -60 4 minecraft:redstone_wire",
            "setblock 3 -60 4 minecraft:repeater[facing=west,delay=1]",
            "setblock 4 -60 4 minecraft:sticky_piston[facing=east]",
            "setblock 5 -60 4 minecraft:stone",
        ] {
            van.send_command(cmd).unwrap();
            bot_l.send_command(cmd).await.unwrap();
        }
        bot_v.pump_for(Duration::from_millis(200)).await.unwrap();
        bot_l.pump_for(Duration::from_millis(200)).await.unwrap();

        van.send_command("setblock 1 -60 4 minecraft:redstone_block")
            .unwrap();
        bot_l
            .send_command("setblock 1 -60 4 minecraft:redstone_block")
            .await
            .unwrap();

        let piston_pos = BlockPos::new(4, -60, 4);
        let stone_dest = BlockPos::new(6, -60, 4);
        let head_pos = BlockPos::new(5, -60, 4);
        let stone_id = i32::from(
            lux_game::world::level::block_state_props::default_state_by_name("minecraft:stone")
                .unwrap(),
        );
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.block_events
                    .iter()
                    .any(|e| e.pos == piston_pos && e.b0 == 0)
                    && w.block_updates.get(&stone_dest) == Some(&stone_id)
                    && w.block_updates.get(&head_pos).is_some_and(|&st| {
                        lux_game::world::level::block_state_props::block_name(st as u16)
                            == "minecraft:piston_head"
                    })
            })
            .await
            .unwrap();
        }
        assert_eq!(
            bot_v.world.block_updates.get(&stone_dest),
            bot_l.world.block_updates.get(&stone_dest)
        );
        assert_eq!(
            bot_v.world.block_updates.get(&head_pos),
            bot_l.world.block_updates.get(&head_pos)
        );

        // 2. Water spread parity: flowing water level=1 at (2,-60,12) & level=2 at (3,-60,12)
        van.send_command("setblock 1 -60 12 minecraft:water")
            .unwrap();
        bot_l
            .send_command("setblock 1 -60 12 minecraft:water")
            .await
            .unwrap();
        let w1 = BlockPos::new(2, -60, 12);
        let w2 = BlockPos::new(3, -60, 12);
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.block_updates.contains_key(&w1) && w.block_updates.contains_key(&w2)
            })
            .await
            .unwrap();
        }
        assert_eq!(
            bot_v.world.block_updates.get(&w1),
            bot_l.world.block_updates.get(&w1)
        );
        assert_eq!(
            bot_v.world.block_updates.get(&w2),
            bot_l.world.block_updates.get(&w2)
        );

        bot_v.disconnect().await;
        bot_l.disconnect().await;
        let _ = std::fs::remove_dir_all(&work);
    }

    /// M7 command execution parity: Mojang 26.3 vs `ThreadingMode::Sequential` across
    /// scoreboard, teams, bossbars, gamerules, execute store/if, tags, xp, and error commands.
    #[tokio::test]
    async fn m7_commands_and_scoreboard_match_vanilla() {
        let jar = Path::new(r"D:\Projects\mc-reference\vanilla\server-26.3.jar");
        assert!(
            jar.is_file(),
            "Missing vanilla server jar at {}",
            jar.display()
        );

        let work = std::env::temp_dir().join(format!("lux_vanilla_diff_m7_{}", Uuid::new_v4()));
        let mut van = VanillaProcess::spawn(jar, &work).unwrap();

        let mut sc_cfg = ScenarioConfig::sequential();
        sc_cfg.server.gamemode = GameType::Creative;
        sc_cfg.server.operators = vec![uuid_util::create_offline_player_uuid("CmdBot")];
        sc_cfg.pack_dir =
            Some(Path::new(r"D:\Projects\mc-reference\vanilla\generated").to_path_buf());
        let sc = Scenario::start(sc_cfg).unwrap();

        let mut cfg_v = BotConfig::offline("CmdBot");
        cfg_v.port = van.addr.port();
        cfg_v.allow_vanilla_recipes = true;
        let mut bot_v = Bot::join(van.addr, cfg_v).await.unwrap();
        bot_v
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        let mut cfg_l = BotConfig::offline("CmdBot");
        cfg_l.port = sc.addr.port();
        let mut bot_l = Bot::join(sc.addr, cfg_l).await.unwrap();
        bot_l
            .pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
            .await
            .unwrap();

        // Grant OP to CmdBot on vanilla so its synced `Commands` packet includes level 2-4 nodes
        bot_v.world.command_nodes.clear();
        van.send_command("op CmdBot").unwrap();
        bot_v
            .pump_until(Duration::from_secs(10), |w| !w.command_nodes.is_empty())
            .await
            .unwrap();

        // Check command tree exposes all M7 command roots present in vanilla
        let collect_roots = |nodes: &[lux_protocol::types::command_node::CommandNode]| {
            let mut set = indexmap::IndexSet::new();
            if let Some(root) = nodes.first() {
                for &idx in &root.children {
                    if let Some(lux_protocol::types::command_node::NodeStub::Literal(name)) =
                        nodes.get(idx as usize).map(|n| &n.stub)
                    {
                        set.insert(name.clone());
                    }
                }
            }
            set
        };
        let van_roots = collect_roots(&bot_v.world.command_nodes);
        let lux_roots = collect_roots(&bot_l.world.command_nodes);
        for cmd_name in [
            "scoreboard",
            "team",
            "bossbar",
            "gamerule",
            "data",
            "tick",
            "function",
            "return",
            "schedule",
            "execute",
            "tag",
            "random",
            "time",
            "weather",
            "seed",
            "tellraw",
            "title",
            "playsound",
            "xp",
            "experience",
        ] {
            assert!(
                van_roots.contains(cmd_name),
                "vanilla should contain root '{cmd_name}'"
            );
            assert!(
                lux_roots.contains(cmd_name),
                "lux should expose M7 command root '{cmd_name}'"
            );
        }

        // Execute M7 command corpus (including intentionally invalid error commands)
        let corpus = [
            "scoreboard objectives add m7 dummy",
            "scoreboard objectives setdisplay sidebar m7",
            "scoreboard players set CmdBot m7 6",
            "scoreboard players set Dummy m7 9",
            "scoreboard players operation CmdBot m7 += Dummy m7",
            "scoreboard players set", // invalid syntax
            "team add redteam",
            "team join redteam CmdBot",
            "bossbar add lux:m7 \"M7 Bar\"",
            "bossbar set lux:m7 max 100",
            "bossbar set lux:m7 value 40",
            "bossbar set lux:m7 players CmdBot",
            "tag CmdBot add winner",
        ];
        for cmd in corpus {
            van.send_command(cmd).unwrap();
            bot_l.send_command(cmd).await.unwrap();
        }
        // Wait until both servers finish processing the first corpus batch (including `tag`)
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(15), |w| {
                w.scores.get(&("CmdBot".into(), "m7".into())) == Some(&15)
                    && w.teams
                        .get("redteam")
                        .is_some_and(|(_, ps)| ps.iter().any(|p| p == "CmdBot"))
                    && !w.boss_bars.is_empty()
            })
            .await
            .unwrap();
        }

        let corpus_after_tag = [
            "execute if entity @a[tag=winner] if score CmdBot m7 matches 15 run xp add CmdBot 5 levels",
            "gamerule keep_inventory true",
            "gamerule invalid_rule_xyz true", // invalid gamerule
        ];
        for cmd in corpus_after_tag {
            van.send_command(cmd).unwrap();
            bot_l.send_command(cmd).await.unwrap();
        }
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(15), |w| w.experience_level == 5)
                .await
                .unwrap();
        }
        bot_v
            .send_raw_play(&lux_protocol::packets::play::ClientCommand {
                action: lux_protocol::packets::play::ClientCommandAction::RequestGameruleValues,
            })
            .await
            .unwrap();
        bot_l
            .send_raw_play(&lux_protocol::packets::play::ClientCommand {
                action: lux_protocol::packets::play::ClientCommandAction::RequestGameruleValues,
            })
            .await
            .unwrap();

        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(15), |w| {
                w.game_rules
                    .get(&lux_core::Identifier::vanilla("keep_inventory"))
                    .map(String::as_str)
                    == Some("true")
            })
            .await
            .unwrap();
        }

        assert_eq!(bot_v.world.scores, bot_l.world.scores);
        assert_eq!(bot_v.world.display_slots, bot_l.world.display_slots);
        assert_eq!(bot_v.world.experience_level, bot_l.world.experience_level);
        assert_eq!(
            bot_v.world.teams.get("redteam").map(|(_, m)| m),
            bot_l.world.teams.get("redteam").map(|(_, m)| m)
        );
        assert_eq!(bot_v.world.boss_bars.len(), bot_l.world.boss_bars.len());
        assert_eq!(
            bot_v
                .world
                .game_rules
                .get(&lux_core::Identifier::vanilla("keep_inventory")),
            bot_l
                .world
                .game_rules
                .get(&lux_core::Identifier::vanilla("keep_inventory"))
        );

        // M8 parity checks against Mojang 26.3: command roots, recipe book, advancements, stats,
        // and M8 survival commands (`/enchant`, `/advancement`, `/loot`, `/recipe`).
        let m8_roots: indexmap::IndexSet<&str> = ["enchant", "advancement", "loot", "recipe"]
            .into_iter()
            .collect();
        for cmd_name in &m8_roots {
            assert!(
                van_roots.contains(*cmd_name),
                "vanilla should contain M8 root '{cmd_name}'"
            );
            assert!(
                lux_roots.contains(*cmd_name),
                "lux should expose M8 command root '{cmd_name}'"
            );
        }
        assert!(
            !bot_v.world.recipe_book_recipes.is_empty()
                && !bot_l.world.recipe_book_recipes.is_empty(),
            "both servers should sync recipes via RecipeBookAdd on join"
        );
        assert!(
            !bot_v.world.advancements.is_empty() && !bot_l.world.advancements.is_empty(),
            "both servers should sync advancements via UpdateAdvancements on join"
        );
        let m8_corpus = [
            "give CmdBot minecraft:diamond_sword 1",
            "enchant CmdBot minecraft:sharpness 2",
            "loot give CmdBot loot minecraft:chests/simple_dungeon",
            "advancement grant CmdBot only minecraft:story/root",
            "recipe take CmdBot minecraft:stone_bricks",
            "recipe give CmdBot minecraft:stone_bricks",
        ];
        for cmd in m8_corpus {
            van.send_command(cmd).unwrap();
            bot_l.send_command(cmd).await.unwrap();
        }
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(15), |w| {
                w.advancements
                    .get(&lux_core::Identifier::vanilla("story/root"))
                    .is_some_and(|crits| !crits.is_empty())
            })
            .await
            .unwrap();
        }

        // M9 parity checks against Mojang 26.3: summoning mobs with {NoAI:1b} & verifying
        // identical ENTITY_TYPE registry IDs across AddEntity on both servers.
        let m9_summons = [
            "summon minecraft:zombie 3 -60 0 {NoAI:1b,PersistenceRequired:1b}",
            "summon minecraft:creeper -3 -60 0 {NoAI:1b}",
            "summon minecraft:sheep 0 -60 3 {NoAI:1b}",
        ];
        for cmd in m9_summons {
            van.send_command(cmd).unwrap();
            bot_l.send_command(cmd).await.unwrap();
        }
        let zom_id = lux_data::builtin_registries::ENTITY_TYPE
            .id("minecraft:zombie")
            .unwrap();
        let crp_id = lux_data::builtin_registries::ENTITY_TYPE
            .id("minecraft:creeper")
            .unwrap();
        let shp_id = lux_data::builtin_registries::ENTITY_TYPE
            .id("minecraft:sheep")
            .unwrap();
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(15), |w| {
                w.entities.values().any(|e| e.entity_type == zom_id)
                    && w.entities.values().any(|e| e.entity_type == crp_id)
                    && w.entities.values().any(|e| e.entity_type == shp_id)
            })
            .await
            .unwrap();
        }

        // M10 parity checks against Mojang 26.3: `/locate` command root & biome locate
        assert!(van_roots.contains("locate"));
        assert!(lux_roots.contains("locate"));
        bot_v
            .send_command("locate biome minecraft:plains")
            .await
            .unwrap();
        bot_l
            .send_command("locate biome minecraft:plains")
            .await
            .unwrap();
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.chat_log.iter().any(|c| {
                    format!("{c:?}").contains("plains") || format!("{c:?}").contains("The nearest")
                })
            })
            .await
            .unwrap();
        }

        // M11 parity checks against Mojang 26.3: `/worldborder` command root & `SetBorderSize` sync
        assert!(van_roots.contains("worldborder"));
        assert!(lux_roots.contains("worldborder"));
        bot_v.send_command("worldborder set 500").await.unwrap();
        bot_l.send_command("worldborder set 500").await.unwrap();
        for bot in [&mut bot_v, &mut bot_l] {
            bot.pump_until(Duration::from_secs(10), |w| {
                w.border_size.is_some_and(|s| (s - 500.0).abs() < 1e-3)
            })
            .await
            .unwrap();
        }

        bot_v.disconnect().await;
        bot_l.disconnect().await;
        let _ = std::fs::remove_dir_all(&work);
    }
}
