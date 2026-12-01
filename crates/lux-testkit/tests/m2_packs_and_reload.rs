//! M2 integration tests: full-NBT `KnownPack` negotiation, folder & ZIP datapacks, lenient JSON,
//! tag overrides, and off-tick `/reload` under `RegionScheduler + ComputePool`.

use std::fs;
use std::path::Path;
use std::time::Duration;

use lux_client::{Bot, BotConfig};
use lux_core::uuid_util;
use lux_data::version;
use lux_nbt::Tag;
use lux_testkit::{Scenario, ScenarioConfig};
use uuid::Uuid;

fn write_synthetic_vanilla_pack(base: &Path) {
    let mc = base
        .join("vanilla")
        .join(version::ID)
        .join("data")
        .join("minecraft");
    for reg in lux_data::synced_registries::ALL {
        let rel = reg.name.strip_prefix("minecraft:").unwrap();
        let dir = mc.join(rel);
        fs::create_dir_all(&dir).unwrap();
        let entry_rel = reg.entries[0].strip_prefix("minecraft:").unwrap();
        let entry_path = dir.join(format!("{entry_rel}.json"));
        if let Some(parent) = entry_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let body = if rel == "worldgen/biome" {
            r#"{
                // lenient comment
                "has_precipitation": true,
                "temperature": 0.8,
                "downfall": 0.4,
                "carvers": [],
                "features": [],
                "effects": { "fog_color": 12638463 },
            }"#
        } else if rel == "wolf_variant" {
            r#"{
                "assets": { "wild": "minecraft:entity/wolf/wolf", "tame": "minecraft:entity/wolf/wolf_tame", "angry": "minecraft:entity/wolf/wolf_angry" },
                "baby_assets": { "wild": "minecraft:entity/wolf/wolf_baby", "tame": "minecraft:entity/wolf/wolf_tame_baby", "angry": "minecraft:entity/wolf/wolf_angry_baby" },
                "spawn_conditions": [{ "priority": 0 }]
            }"#
        } else {
            "{}"
        };
        fs::write(entry_path, body).unwrap();
    }
    let tag_dir = mc.join("tags").join("block");
    fs::create_dir_all(&tag_dir).unwrap();
    fs::write(
        tag_dir.join("base_test.json"),
        r#"{ "values": ["minecraft:stone", "minecraft:dirt"] }"#,
    )
    .unwrap();
}

fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let size = data.len() as u32;

        // Local file header (method 0 = stored)
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);

    // End of central directory
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[tokio::test]
async fn m2_client_without_known_packs_receives_full_nbt_and_network_stripped_payloads() {
    let tmp = std::env::temp_dir().join(format!("lux_m2_nbt_{}", Uuid::new_v4()));
    write_synthetic_vanilla_pack(&tmp);

    let mut cfg = ScenarioConfig::sequential();
    cfg.pack_dir = Some(tmp.clone());
    let sc = Scenario::start(cfg).unwrap();

    let mut bot_cfg = BotConfig::offline("NoPacksBot");
    bot_cfg.port = sc.addr.port();
    bot_cfg.known_packs_response = Some(Vec::new());
    let bot = Bot::join(sc.addr, bot_cfg).await.unwrap();

    assert_eq!(bot.world.config_registry_entries.len(), 32);
    for (reg, entries) in &bot.world.config_registry_entries {
        assert!(!entries.is_empty(), "registry {reg} empty");
        for (id, payload) in entries {
            assert!(
                payload.is_some(),
                "expected full NBT for {id} in {reg} when known_packs=[]"
            );
        }
    }

    let biome_reg =
        &bot.world.config_registry_entries[&lux_core::Identifier::vanilla("worldgen/biome")];
    let (_, biome_nbt) = &biome_reg[0];
    let Some(Tag::Compound(map)) = biome_nbt else {
        panic!("expected CompoundTag biome payload");
    };
    assert!(map.get("temperature").is_some());
    assert!(map.get("carvers").is_none(), "NETWORK_CODEC drops carvers");
    assert!(
        map.get("features").is_none(),
        "NETWORK_CODEC drops features"
    );

    let wolf_reg =
        &bot.world.config_registry_entries[&lux_core::Identifier::vanilla("wolf_variant")];
    let (_, wolf_nbt) = &wolf_reg[0];
    let Some(Tag::Compound(wmap)) = wolf_nbt else {
        panic!("expected CompoundTag wolf_variant payload");
    };
    assert!(wmap.get("assets").is_some());
    assert!(wmap.get("spawn_conditions").is_none());

    bot.disconnect().await;
    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn m2_folder_zip_datapacks_and_multicore_reload() {
    let tmp = std::env::temp_dir().join(format!("lux_m2_reload_{}", Uuid::new_v4()));
    write_synthetic_vanilla_pack(&tmp);

    // 1. Directory datapack under world/datapacks/dir_pack
    let dir_pack = tmp.join("world").join("datapacks").join("dir_pack");
    fs::create_dir_all(
        dir_pack
            .join("data")
            .join("custom")
            .join("worldgen")
            .join("biome"),
    )
    .unwrap();
    fs::create_dir_all(
        dir_pack
            .join("data")
            .join("minecraft")
            .join("tags")
            .join("block"),
    )
    .unwrap();
    fs::write(
        dir_pack.join("pack.mcmeta"),
        r#"{ "pack": { "description": "Dir test pack", "pack_format": 61 } }"#,
    )
    .unwrap();
    fs::write(
        dir_pack
            .join("data")
            .join("custom")
            .join("worldgen")
            .join("biome")
            .join("custom_glade.json"),
        r#"{ "has_precipitation": false, "temperature": 1.2, "downfall": 0.0, "effects": {} }"#,
    )
    .unwrap();
    fs::write(
        dir_pack
            .join("data")
            .join("minecraft")
            .join("tags")
            .join("block")
            .join("base_test.json"),
        r#"{ "replace": true, "values": ["minecraft:oak_planks"] }"#,
    )
    .unwrap();

    // 2. ZIP datapack under world/datapacks/zip_pack.zip
    let zip_bytes = build_stored_zip(&[
        (
            "pack.mcmeta",
            br#"{ "pack": { "description": "Zip test pack", "pack_format": 61 } }"#,
        ),
        (
            "data/custom/worldgen/biome/zip_meadow.json",
            br#"{ "has_precipitation": true, "temperature": 0.6, "downfall": 0.8, "effects": {} }"#,
        ),
    ]);
    fs::write(
        tmp.join("world").join("datapacks").join("zip_pack.zip"),
        zip_bytes,
    )
    .unwrap();

    let op_uuid = uuid_util::create_offline_profile("Admin").id;
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.pack_dir = Some(tmp.clone());
    cfg.server.operators = vec![op_uuid];
    let sc = Scenario::start(cfg).unwrap();

    let mut admin = sc.join_ready_bot("Admin").await.unwrap();

    // Even when client accepts minecraft:core known pack, custom datapack biomes must arrive with NBT!
    let biome_entries =
        &admin.world.config_registry_entries[&lux_core::Identifier::vanilla("worldgen/biome")];
    let glade = biome_entries
        .iter()
        .find(|(id, _)| id.to_string() == "custom:custom_glade")
        .expect("custom:custom_glade present");
    assert!(glade.1.is_some(), "custom datapack biome must carry NBT");
    assert!(
        biome_entries
            .iter()
            .any(|(id, nbt)| id.to_string() == "custom:zip_meadow" && nbt.is_some()),
        "ZIP datapack biome must be present with NBT"
    );

    // Check replaced block tag initially has 1 entry (`oak_planks`)
    let block_tags = admin
        .world
        .config_tags
        .iter()
        .find(|(id, _)| id.to_string() == "minecraft:block")
        .map(|(_, payload)| payload)
        .expect("block tags synced");
    let (_, base_ids_before) = block_tags
        .iter()
        .find(|(id, _)| id.to_string() == "minecraft:base_test")
        .expect("base_test tag present");
    assert_eq!(base_ids_before.len(), 1);

    // Modify tag on disk and trigger `/reload` off-tick on ComputePool -> Play receives UpdateTags!
    fs::write(
        dir_pack
            .join("data")
            .join("minecraft")
            .join("tags")
            .join("block")
            .join("base_test.json"),
        r#"{ "replace": true, "values": ["minecraft:oak_planks", "minecraft:cobblestone"] }"#,
    )
    .unwrap();

    admin.send_command("reload").await.unwrap();
    admin
        .pump_until(Duration::from_secs(5), |w| w.play_tags_updates >= 1)
        .await
        .unwrap();

    let reloaded_block_tags = admin
        .world
        .play_tags
        .iter()
        .find(|(id, _)| id.to_string() == "minecraft:block")
        .map(|(_, payload)| payload)
        .expect("reloaded block tags");
    let (_, base_ids_after) = reloaded_block_tags
        .iter()
        .find(|(id, _)| id.to_string() == "minecraft:base_test")
        .unwrap();
    assert_eq!(base_ids_after.len(), 2);

    admin.disconnect().await;
    let _ = fs::remove_dir_all(&tmp);
}
