//! M12 integration test: upgrades a legacy world directory (`DataVersion = 2586`) with
//! `--force-upgrade` semantics, boots a `Regional(2, 2)` server against it, and verifies
//! migrated spawn coordinates & world state via live bot connection.

use std::fs::{self, File};
use std::io::BufWriter;
use std::time::Duration;

use lux_data::version;
use lux_datafix::upgrade_world;
use lux_nbt::io::write_compressed;
use lux_nbt::{CompoundTag, Tag};
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};
use uuid::Uuid;

#[tokio::test]
async fn m12_legacy_world_upgrades_and_boots_in_regional() {
    let root_dir = std::env::temp_dir().join(format!("lux_m12_e2e_{}", Uuid::new_v4()));
    let world_dir = root_dir.join("world");
    fs::create_dir_all(&world_dir).unwrap();

    let mut data = CompoundTag::new();
    data.insert("DataVersion", Tag::Int(2586));
    data.insert("LevelName", Tag::String("world".into()));
    data.insert("SpawnX", Tag::Int(14));
    data.insert("SpawnY", Tag::Int(-60));
    data.insert("SpawnZ", Tag::Int(-10));
    let mut root = CompoundTag::new();
    root.insert("Data", Tag::Compound(data));
    write_compressed(
        &root,
        &mut BufWriter::new(File::create(world_dir.join("level.dat")).unwrap()),
    )
    .unwrap();

    let report = upgrade_world(&world_dir, version::DATA_VERSION, false).unwrap();
    assert!(report.level_upgraded);

    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.world_dir = Some(world_dir.clone());
    cfg.server.level_name = "world".to_string();
    let sc = Scenario::start(cfg).expect("start server on upgraded world");

    let mut bcfg = BotConfig::offline("M12Migrator");
    bcfg.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, bcfg).await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
    })
    .await
    .unwrap();

    assert!(
        (bot.world.position[0] - 14.5).abs() < 1.0 && (bot.world.position[2] - -9.5).abs() < 1.0,
        "migrated SpawnX/SpawnZ should place player at (14.5, -9.5), got {:?}",
        bot.world.position
    );

    drop(bot);
    drop(sc);
    let _ = fs::remove_dir_all(&root_dir);
}
