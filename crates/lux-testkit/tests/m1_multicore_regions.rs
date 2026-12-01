//! Multi-core spatial `RegionScheduler` + parallel `ComputePool` integration tests.

use std::sync::atomic::Ordering;
use std::time::Duration;

use lux_core::ChunkPos;
use lux_testkit::{RegionCoord, Scenario, ScenarioConfig, component_summary};

#[tokio::test]
async fn m1_multicore_concurrent_regions() {
    let cfg = ScenarioConfig::regional(4, 2);
    let sc = Scenario::start(cfg).unwrap();

    let mut b0 = sc.join_ready_bot("Reg0").await.unwrap();
    let mut b1 = sc.join_ready_bot("Reg1").await.unwrap();
    let mut b2 = sc.join_ready_bot("Reg2").await.unwrap();
    let mut b3 = sc.join_ready_bot("Reg3").await.unwrap();

    // Spread bots into 4 completely separate spatial regions (shift = 4 -> 256 blocks per region)
    b1.move_to([600.0, -60.0, 0.0], true).await.unwrap();
    b2.move_to([0.0, -60.0, 600.0], true).await.unwrap();
    b3.move_to([600.0, -60.0, 600.0], true).await.unwrap();

    // Pump until each distant bot loads chunks around its new region center!
    b1.pump_until(Duration::from_secs(10), |w| {
        w.chunk_center.is_some_and(|(x, _)| x >= 35) && w.chunks.contains_key(&(37, 0))
    })
    .await
    .unwrap();
    b2.pump_until(Duration::from_secs(10), |w| {
        w.chunk_center.is_some_and(|(_, z)| z >= 35) && w.chunks.contains_key(&(0, 37))
    })
    .await
    .unwrap();
    b3.pump_until(Duration::from_secs(10), |w| {
        w.chunk_center.is_some_and(|(x, z)| x >= 35 && z >= 35) && w.chunks.contains_key(&(37, 37))
    })
    .await
    .unwrap();

    // Verify multiple handoffs happened into distinct spatial regions and global chat/commands work!
    assert!(sc.metrics.cross_region_handoffs.load(Ordering::Acquire) >= 3);
    assert!(sc.metrics.region_ticks_total.load(Ordering::Acquire) >= 4);

    b0.send_chat("hello from region 0").await.unwrap();
    b3.pump_until(Duration::from_secs(5), |w| {
        w.chat_log
            .iter()
            .any(|c| component_summary(c).contains("<Reg0> hello from region 0"))
    })
    .await
    .unwrap();

    b0.send_command("list").await.unwrap();
    b0.pump_until(Duration::from_secs(5), |w| {
        w.chat_log
            .iter()
            .any(|c| component_summary(c).contains("players online:"))
    })
    .await
    .unwrap();

    b0.disconnect().await;
    b1.disconnect().await;
    b2.disconnect().await;
    b3.disconnect().await;
}

#[tokio::test]
async fn m1_cross_region_border_visibility() {
    // With region_shift=4, region (0,0) ends at chunk x=15 (block x=255.99)
    // and region (1,0) starts at chunk x=16 (block x=256.0).
    let sc = Scenario::start(ScenarioConfig::regional(4, 2)).unwrap();

    let mut west = sc.join_ready_bot("West").await.unwrap();
    let mut east = sc.join_ready_bot("East").await.unwrap();

    // Move West right up to the eastern edge of region (0, 0)
    west.move_to([250.0, -60.0, 8.0], true).await.unwrap();
    // Move East right across the boundary into region (1, 0)
    east.move_to([262.0, -60.0, 8.0], true).await.unwrap();

    // Confirm East is in RegionCoord(1, 0) while West stays in RegionCoord(0, 0)
    assert_eq!(
        RegionCoord::from_chunk(ChunkPos::new(15, 0), 4),
        RegionCoord { rx: 0, rz: 0 }
    );
    assert_eq!(
        RegionCoord::from_chunk(ChunkPos::new(16, 0), 4),
        RegionCoord { rx: 1, rz: 0 }
    );

    // Wait for East handoff + cross-region entity tracking to show East in West's world and vice-versa!
    west.pump_until(Duration::from_secs(10), |w| {
        w.entities.values().any(|e| (e.x - 262.0).abs() < 0.5)
    })
    .await
    .unwrap();
    east.pump_until(Duration::from_secs(10), |w| {
        w.entities.values().any(|e| (e.x - 250.0).abs() < 0.5)
    })
    .await
    .unwrap();

    // East moves slightly inside Region(1,0) and West sees updated coordinates across threads
    east.move_to([263.5, -60.0, 8.0], true).await.unwrap();
    west.pump_until(Duration::from_secs(10), |w| {
        w.entities.values().any(|e| (e.x - 263.5).abs() < 0.5)
    })
    .await
    .unwrap();

    west.disconnect().await;
    east.disconnect().await;
}

#[tokio::test]
async fn m1_region_handoff_preserves_state() {
    let sc = Scenario::start(ScenarioConfig::regional(4, 2)).unwrap();
    let mut bot = sc.join_ready_bot("Walker").await.unwrap();
    let initial_eid = bot.world.player_id;

    // Cross into Region(1, 0), then walk back into Region(0, 0)
    bot.move_to([264.0, -60.0, 8.0], true).await.unwrap();
    bot.pump_until(Duration::from_secs(8), |w| {
        w.chunk_center.is_some_and(|(x, _)| x == 16)
    })
    .await
    .unwrap();
    assert!(sc.metrics.cross_region_handoffs.load(Ordering::Acquire) >= 1);

    bot.move_to([248.0, -60.0, 8.0], true).await.unwrap();
    bot.pump_until(Duration::from_secs(8), |w| {
        w.chunk_center.is_some_and(|(x, _)| x == 15)
    })
    .await
    .unwrap();
    assert!(sc.metrics.cross_region_handoffs.load(Ordering::Acquire) >= 2);
    assert_eq!(bot.world.player_id, initial_eid);

    bot.disconnect().await;
}
