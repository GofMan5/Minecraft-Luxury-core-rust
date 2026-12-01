//! M2 unit tests for `PackRepository`, lenient-JSON/ZIP pack loading, `TagLoader`, and `NETWORK_CODEC`.

use std::fs;
use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use lux_data::version;
use lux_game::server::packs::pack_repository::PackRepository;
use lux_game::server::packs::registry_names::to_network_nbt;
use lux_game::server::packs::vanilla_pack::VanillaPack;
use lux_nbt::{CompoundTag, Tag};
use uuid::Uuid;

fn build_deflated_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, raw) in entries {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(raw).unwrap();
        let compressed = enc.finish().unwrap();

        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let comp_sz = compressed.len() as u32;
        let uncomp_sz = raw.len() as u32;

        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&comp_sz.to_le_bytes());
        out.extend_from_slice(&uncomp_sz.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&compressed);

        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&comp_sz.to_le_bytes());
        central.extend_from_slice(&uncomp_sz.to_le_bytes());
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

fn create_base_pack(base: &Path) {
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
        fs::write(entry_path, "{}").unwrap();
    }
}

#[test]
fn network_nbt_filters_non_syncable_attributes_and_server_fields() {
    let mut attrs = CompoundTag::new();
    attrs.insert("minecraft:visual/sky_color", Tag::Int(0x112233));
    attrs.insert(
        "minecraft:gameplay/natural_mob_spawns",
        Tag::Compound(CompoundTag::new()),
    );

    let mut biome = CompoundTag::new();
    biome.insert("temperature", Tag::Float(0.8));
    biome.insert("features", Tag::Compound(CompoundTag::new()));
    biome.insert("carvers", Tag::Compound(CompoundTag::new()));
    biome.insert("attributes", Tag::Compound(attrs));

    let Tag::Compound(stripped) = to_network_nbt("minecraft:worldgen/biome", Tag::Compound(biome))
    else {
        panic!("expected compound");
    };
    assert!(stripped.get("features").is_none());
    assert!(stripped.get("carvers").is_none());
    let Some(Tag::Compound(net_attrs)) = stripped.get("attributes") else {
        panic!("expected filtered attributes");
    };
    assert!(net_attrs.get("minecraft:visual/sky_color").is_some());
    assert!(
        net_attrs
            .get("minecraft:gameplay/natural_mob_spawns")
            .is_none()
    );
}

#[test]
fn pack_repository_loads_deflated_zip_datapack_and_reloads() {
    let tmp = std::env::temp_dir().join(format!("lux_unit_m2_{}", Uuid::new_v4()));
    create_base_pack(&tmp);

    let dp_dir = tmp.join("world").join("datapacks");
    fs::create_dir_all(&dp_dir).unwrap();
    let zip = build_deflated_zip(&[
        (
            "pack.mcmeta",
            br#"{ "pack": { "description": "Deflated zip", "pack_format": 61 } }"#,
        ),
        (
            "data/demo/worldgen/biome/deflated.json",
            br#"{ /* block comment */ "temperature": 0.5, }"#,
        ),
    ]);
    fs::write(dp_dir.join("deflated.zip"), zip).unwrap();

    let repo = PackRepository::discover(&tmp, None, &[])
        .unwrap()
        .expect("repo");
    assert_eq!(
        repo.selected,
        vec!["vanilla".to_string(), "file/deflated.zip".to_string()]
    );

    let pack = VanillaPack::load(&tmp).unwrap();
    assert!(
        pack.registry_id("worldgen/biome", "demo:deflated")
            .is_some()
    );
    assert!(pack.reload().is_ok());

    let _ = fs::remove_dir_all(&tmp);
}
