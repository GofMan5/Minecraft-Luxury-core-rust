//! Integration tests for Configuration phase, RegistryData, Tags, KnownPacks, and Superflat Chunks.

use std::time::Duration;

use lux_core::Identifier;
use lux_protocol::Packet;
use lux_protocol::codec::Encode;
use lux_testkit::{Scenario, ScenarioConfig};

#[tokio::test]
async fn m1_config_registries_tags_and_known_packs() {
    let sc = Scenario::start(ScenarioConfig::regional(2, 2)).unwrap();
    let mut bot = sc.join_bot("ConfigBot").await.unwrap();

    assert!(bot.world.known_packs_exchanged);
    assert_eq!(bot.world.config_registries.len(), 32);
    assert!(
        bot.world
            .config_registries
            .contains_key(&Identifier::vanilla("worldgen/biome"))
    );
    assert!(
        bot.world
            .config_registries
            .contains_key(&Identifier::vanilla("dimension_type"))
    );

    bot.pump_until(Duration::from_secs(5), |w| w.player_id != 0)
        .await
        .unwrap();
    assert!(bot.world.spawn_info.as_ref().unwrap().is_flat);
    bot.disconnect().await;
}

#[tokio::test]
async fn m1_spawn_chunks_exact_superflat_bytes_and_movement_unload() {
    let mut cfg = ScenarioConfig::regional(4, 2);
    cfg.server.view_distance = 4;
    let sc = Scenario::start(cfg).unwrap();

    let mut bot = sc.join_ready_bot("ChunkBot").await.unwrap();
    assert_eq!(bot.world.chunk_center, Some((0, 0)));
    assert!(bot.world.start_waiting_chunks_seen);

    // Wait for initial chunk grid (for view_distance=4, 169 chunks around (0,0)? Let's wait for >= 81)
    bot.pump_until(Duration::from_secs(10), |w| w.chunks.contains_key(&(0, 0)))
        .await
        .unwrap();

    let c0 = bot.world.chunks.get(&(0, 0)).unwrap().clone();
    // Classic superflat sections buffer is always 2244 bytes (docs/protocol/04 §12)
    assert_eq!(c0.chunk.buffer.len(), 2244);

    // Check heightmaps wire size == 895 bytes
    let mut hm_buf = bytes::BytesMut::new();
    c0.chunk.heightmaps.encode(&mut hm_buf).unwrap();
    assert_eq!(hm_buf.len(), 895);

    // Check ChunkData (+ x, z = 8 bytes) == 3150 bytes
    let mut cd_buf = bytes::BytesMut::new();
    c0.chunk.encode(&mut cd_buf).unwrap();
    assert_eq!(cd_buf.len() + 8, 3150);

    // Check full uncompressed LevelChunkWithLight wire packet matches vanilla 26.3 M3 layout:
    // 1 byte packet id + 3149 body + 4110 LightData (sky_y_mask=[6], empty_sky=[1], empty_block=[7], 2x2048 sky layers) = 7,260 bytes.
    assert_eq!(c0.light.sky_y_mask.words(), &[6]);
    assert_eq!(c0.light.empty_sky_y_mask.words(), &[1]);
    assert_eq!(c0.light.empty_block_y_mask.words(), &[7]);
    assert_eq!(c0.light.sky_updates.len(), 2);
    let mut full_pkt = bytes::BytesMut::new();
    lux_protocol::codec::write_varint(
        &mut full_pkt,
        lux_protocol::packets::play::LevelChunkWithLight::ID,
    );
    c0.encode(&mut full_pkt).unwrap();
    assert_eq!(full_pkt.len(), 7260);

    // Walk far away -> chunk center shifts, (0, 0) forgotten, (12, 0) received!
    bot.move_to([192.0, -60.0, 0.0], true).await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.chunk_center == Some((12, 0))
            && w.chunks.contains_key(&(12, 0))
            && !w.chunks.contains_key(&(0, 0))
    })
    .await
    .unwrap();

    bot.disconnect().await;
}
