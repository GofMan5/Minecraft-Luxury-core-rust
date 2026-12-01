//! M3 end-to-end persistence, playerdata reload, chunk ticket eviction, and multi-core autosave tests.

use std::fs;
use std::time::Duration;

use lux_core::{BlockPos, ChunkPos};
use lux_game::world::level::block_state_props::default_state_by_name;
use lux_game::world::level::chunk::storage::region_file::CompressionMode;
use lux_testkit::{Scenario, ScenarioConfig};
use uuid::Uuid;

#[tokio::test]
async fn m3_world_and_playerdata_persist_across_restart_and_multicore() {
    let world_dir = std::env::temp_dir().join(format!("lux_m3_persist_{}", Uuid::new_v4()));

    // First boot: join in Regional(2, 2) + LZ4 region storage, move player, stop server cleanly.
    let target_pos = [32.5, -60.0, 24.5];
    {
        let mut cfg = ScenarioConfig::regional(2, 2);
        cfg.server.world_dir = Some(world_dir.clone());
        cfg.server.level_name = "m3_test".into();
        cfg.server.region_compression = CompressionMode::Lz4;
        let sc = Scenario::start(cfg).unwrap();

        let mut bot = sc.join_ready_bot("PersistBot").await.unwrap();
        bot.move_pos_rot(target_pos, 45.0, 10.0, true)
            .await
            .unwrap();

        // Mutate chunk (2, 1) directly on ShardedChunkStore to mark dirty + write to Anvil
        let diamond_block = default_state_by_name("minecraft:diamond_block").unwrap();
        let bpos = BlockPos::new(35, -60, 20);
        sc.tasks.execute(move |srv| {
            srv.overworld
                .chunk_source
                .store
                .set_block_and_relight(bpos, diamond_block);
        });
        bot.pump_for(Duration::from_millis(150)).await.unwrap();
        bot.disconnect().await;

        sc.stop();
    }

    assert!(world_dir.join("level.dat").is_file());
    assert!(world_dir.join("region").join("r.0.0.mca").is_file());

    // Second boot pointing to exact same world_dir: player spawns at saved target_pos & block is intact!
    {
        let mut cfg = ScenarioConfig::regional(2, 2);
        cfg.server.world_dir = Some(world_dir.clone());
        cfg.server.level_name = "m3_test".into();
        cfg.server.region_compression = CompressionMode::Lz4;
        let sc = Scenario::start(cfg).unwrap();

        let bot = sc.join_ready_bot("PersistBot").await.unwrap();
        assert!((bot.world.position[0] - target_pos[0]).abs() < 0.01);
        assert!((bot.world.position[1] - target_pos[1]).abs() < 0.01);
        assert!((bot.world.position[2] - target_pos[2]).abs() < 0.01);

        let chunk = bot.world.chunks.get(&(2, 1)).expect("chunk (2, 1) loaded");
        let mut reader = &chunk.chunk.buffer[..];
        let mut sec0 =
            lux_game::world::level::chunk::level_chunk_section::LevelChunkSection::new(0, 67);
        for _ in 0..=0 {
            sec0.read(&mut reader).unwrap();
        }
        let expected = default_state_by_name("minecraft:diamond_block").unwrap();
        assert_eq!(sec0.get_block_state(3, 4, 4), expected);

        bot.disconnect().await;
    }

    let _ = fs::remove_dir_all(&world_dir);
}

#[tokio::test]
async fn m3_distance_tickets_and_unticketed_chunk_unload() {
    let world_dir = std::env::temp_dir().join(format!("lux_m3_unload_{}", Uuid::new_v4()));
    let mut cfg = ScenarioConfig::sequential();
    cfg.server.world_dir = Some(world_dir.clone());
    cfg.server.region_compression = CompressionMode::Zlib;
    let sc = Scenario::start(cfg).unwrap();

    let mut bot = sc.join_ready_bot("TicketBot").await.unwrap();
    bot.pump_for(Duration::from_millis(100)).await.unwrap();

    // Generate distant unticketed chunk (40, 40), mutate block, flush + unload from RAM, then reload from Anvil!
    let distant = ChunkPos::new(40, 40);
    let bpos = BlockPos::new(40 * 16 + 5, -60, 40 * 16 + 5);
    let gold = default_state_by_name("minecraft:gold_block").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    sc.tasks.execute(move |srv| {
        let store = &srv.overworld.chunk_source.store;
        store.set_block_and_relight(bpos, gold);
        let unloaded = store.unload_unticketed(srv.overworld.clock.game_time);
        assert!(
            !store.is_ready(distant),
            "unticketed chunk must unload from RAM"
        );
        let reloaded = store.get_or_build_sync(distant);
        let st = reloaded.chunk.get_block_state(5, -60, 5);
        let _ = tx.send((unloaded, st));
    });
    bot.pump_for(Duration::from_millis(100)).await.unwrap();
    let (unloaded, reloaded_st) = rx.recv().unwrap();
    assert!(unloaded >= 1);
    assert_eq!(reloaded_st, gold);

    bot.disconnect().await;
    let _ = fs::remove_dir_all(&world_dir);
}
