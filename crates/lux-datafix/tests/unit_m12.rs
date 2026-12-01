//! M12 unit tests: DFU DataFix pipeline, ItemStack componentization,
//! chunk section height/palette flattening, legacy `level.dat` -> 26.3 migration,
//! and `WorldUpgrader` (`--forceUpgrade`) over compressed `level.dat`, `playerdata/*.dat`, and `.mca`.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use lux_data::version;
use lux_datafix::fixes::fix_item_stack_compound;
use lux_datafix::{DataFixType, DataFixer, upgrade_world};
use lux_jcompat::JavaString;
use lux_nbt::io::{read_compressed, write as write_nbt, write_compressed};
use lux_nbt::{CompoundTag, ListTag, NbtAccounter, Tag};

#[test]
fn item_stack_componentization_upgrades_legacy_nbt() {
    let mut stack = CompoundTag::new();
    stack.insert(
        "id",
        Tag::String(JavaString::from("minecraft:diamond_sword")),
    );
    stack.insert("Count", Tag::Byte(1));
    let mut tag = CompoundTag::new();
    tag.insert("Damage", Tag::Int(42));
    tag.insert("RepairCost", Tag::Int(3));
    tag.insert("Unbreakable", Tag::Byte(1));
    let mut disp = CompoundTag::new();
    disp.insert("Name", Tag::String(JavaString::from("Excalibur")));
    tag.insert("display", Tag::Compound(disp));
    let mut ench = CompoundTag::new();
    ench.insert("id", Tag::String(JavaString::from("minecraft:sharpness")));
    ench.insert("lvl", Tag::Short(5));
    let mut ench_list = ListTag::new();
    ench_list.push_and_unwrap(Tag::Compound(ench));
    tag.insert("Enchantments", Tag::List(ench_list));
    stack.insert("tag", Tag::Compound(tag));

    fix_item_stack_compound(&mut stack);
    assert!(stack.get("Count").is_none());
    assert!(stack.get("tag").is_none());
    assert_eq!(stack.get("count"), Some(&Tag::Int(1)));
    let Some(Tag::Compound(comps)) = stack.get("components") else {
        panic!("expected components compound");
    };
    assert_eq!(comps.get("minecraft:damage"), Some(&Tag::Int(42)));
    assert_eq!(comps.get("minecraft:repair_cost"), Some(&Tag::Int(3)));
    assert!(comps.contains_key("minecraft:unbreakable"));
    assert_eq!(
        comps.get("minecraft:custom_name"),
        Some(&Tag::String(JavaString::from("Excalibur")))
    );
    let Some(Tag::Compound(enchs)) = comps.get("minecraft:enchantments") else {
        panic!("expected enchantments");
    };
    assert_eq!(enchs.get("minecraft:sharpness"), Some(&Tag::Int(5)));
}

#[test]
fn level_chunk_and_player_fixes_migrate_to_26_3() {
    let fixer = DataFixer::new_vanilla();

    // Legacy 1.12/1.16 level.dat
    let mut data = CompoundTag::new();
    data.insert("DataVersion", Tag::Int(1343));
    data.insert("SpawnX", Tag::Int(12));
    data.insert("SpawnY", Tag::Int(70));
    data.insert("SpawnZ", Tag::Int(-8));
    let mut gr = CompoundTag::new();
    gr.insert("doDaylightCycle", Tag::String(JavaString::from("false")));
    gr.insert("keepInventory", Tag::String(JavaString::from("true")));
    data.insert("GameRules", Tag::Compound(gr));
    let mut lvl_root = CompoundTag::new();
    lvl_root.insert("Data", Tag::Compound(data));

    fixer.update(
        DataFixType::Level,
        &mut lvl_root,
        1343,
        version::DATA_VERSION,
    );
    let Some(Tag::Compound(d)) = lvl_root.get("Data") else {
        panic!("missing Data");
    };
    assert_eq!(d.get("DataVersion"), Some(&Tag::Int(version::DATA_VERSION)));
    let Some(Tag::Compound(sp)) = d.get("spawn") else {
        panic!("missing 26.3 spawn");
    };
    assert_eq!(sp.get("pos"), Some(&Tag::IntArray(vec![12, 70, -8])));
    let Some(Tag::Compound(new_gr)) = d.get("GameRules") else {
        panic!("missing GameRules");
    };
    assert_eq!(
        new_gr.get("minecraft:advance_time"),
        Some(&Tag::String(JavaString::from("false")))
    );
    assert_eq!(
        new_gr.get("minecraft:keep_inventory"),
        Some(&Tag::String(JavaString::from("true")))
    );

    // Legacy 1.16 chunk with Level wrapper + `minecraft:grass`
    let mut entry = CompoundTag::new();
    entry.insert("Name", Tag::String(JavaString::from("minecraft:grass")));
    let mut sec = CompoundTag::new();
    sec.insert("Y", Tag::Byte(0));
    let mut pal_list = ListTag::new();
    pal_list.push_and_unwrap(Tag::Compound(entry));
    sec.insert("Palette", Tag::List(pal_list));
    let mut lvl_c = CompoundTag::new();
    lvl_c.insert("xPos", Tag::Int(0));
    lvl_c.insert("zPos", Tag::Int(0));
    let mut sec_list = ListTag::new();
    sec_list.push_and_unwrap(Tag::Compound(sec));
    lvl_c.insert("Sections", Tag::List(sec_list));
    let mut chunk = CompoundTag::new();
    chunk.insert("DataVersion", Tag::Int(2566));
    chunk.insert("Level", Tag::Compound(lvl_c));

    fixer.update(DataFixType::Chunk, &mut chunk, 2566, version::DATA_VERSION);
    assert_eq!(
        chunk.get("DataVersion"),
        Some(&Tag::Int(version::DATA_VERSION))
    );
    assert!(chunk.get("Level").is_none());
    let Some(Tag::List(secs)) = chunk.get("sections") else {
        panic!("missing sections");
    };
    let Tag::Compound(s0) = &secs.0[0] else {
        panic!("sec0");
    };
    let Some(Tag::Compound(bs)) = s0.get("block_states") else {
        panic!("block_states");
    };
    let Some(Tag::List(pal)) = bs.get("palette") else {
        panic!("palette");
    };
    let Tag::Compound(p0) = &pal.0[0] else {
        panic!("p0");
    };
    assert_eq!(
        p0.get("Name"),
        Some(&Tag::String(JavaString::from("minecraft:short_grass")))
    );
}

#[test]
fn world_upgrader_upgrades_level_player_and_region_mca() {
    let dir = std::env::temp_dir().join(format!(
        "lux_m12_upgrade_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(dir.join("playerdata")).unwrap();
    fs::create_dir_all(dir.join("region")).unwrap();

    // Write legacy level.dat (version 2586)
    let mut d = CompoundTag::new();
    d.insert("DataVersion", Tag::Int(2586));
    d.insert("LevelName", Tag::String(JavaString::from("LegacyWorld")));
    d.insert("SpawnX", Tag::Int(5));
    d.insert("SpawnY", Tag::Int(64));
    d.insert("SpawnZ", Tag::Int(9));
    let mut root = CompoundTag::new();
    root.insert("Data", Tag::Compound(d));
    write_compressed(
        &root,
        &mut BufWriter::new(File::create(dir.join("level.dat")).unwrap()),
    )
    .unwrap();

    // Write legacy playerdata
    let mut p = CompoundTag::new();
    p.insert("DataVersion", Tag::Int(3700));
    let mut item = CompoundTag::new();
    item.insert("id", Tag::String(JavaString::from("minecraft:scute")));
    item.insert("Count", Tag::Byte(4));
    let mut inv_list = ListTag::new();
    inv_list.push_and_unwrap(Tag::Compound(item));
    p.insert("Inventory", Tag::List(inv_list));
    write_compressed(
        &p,
        &mut BufWriter::new(
            File::create(dir.join("playerdata/00000000-0000-0000-0000-000000000001.dat")).unwrap(),
        ),
    )
    .unwrap();

    // Write minimal legacy r.0.0.mca with 1 zlib chunk at sector 2
    let mut chunk = CompoundTag::new();
    chunk.insert("DataVersion", Tag::Int(2730));
    chunk.insert("xPos", Tag::Int(0));
    chunk.insert("zPos", Tag::Int(0));
    let mut raw_nbt = Vec::new();
    write_nbt(&chunk, &mut raw_nbt).unwrap();
    let mut comp = Vec::new();
    {
        let mut enc = ZlibEncoder::new(&mut comp, Compression::default());
        enc.write_all(&raw_nbt).unwrap();
        enc.finish().unwrap();
    }
    let mut mca = vec![0u8; 8192 + 4096];
    let packed: u32 = (2 << 8) | 1;
    mca[0..4].copy_from_slice(&packed.to_be_bytes());
    let total_len = (1 + comp.len()) as u32;
    mca[8192..8196].copy_from_slice(&total_len.to_be_bytes());
    mca[8196] = 2;
    mca[8197..8197 + comp.len()].copy_from_slice(&comp);
    fs::write(dir.join("region/r.0.0.mca"), mca).unwrap();

    let report = upgrade_world(&dir, version::DATA_VERSION, true).unwrap();
    assert!(report.level_upgraded);
    assert_eq!(report.players_upgraded, 1);
    assert_eq!(report.regions_scanned, 1);
    assert_eq!(report.chunks_upgraded, 1);

    let upgraded_lvl = read_compressed(
        &mut BufReader::new(File::open(dir.join("level.dat")).unwrap()),
        &mut NbtAccounter::unlimited_heap(),
    )
    .unwrap();
    assert_eq!(
        DataFixer::read_data_version(&upgraded_lvl),
        version::DATA_VERSION
    );

    let upgraded_player = read_compressed(
        &mut BufReader::new(
            File::open(dir.join("playerdata/00000000-0000-0000-0000-000000000001.dat")).unwrap(),
        ),
        &mut NbtAccounter::unlimited_heap(),
    )
    .unwrap();
    assert_eq!(
        DataFixer::read_data_version(&upgraded_player),
        version::DATA_VERSION
    );
    let Some(Tag::List(inv)) = upgraded_player.get("Inventory") else {
        panic!("missing Inventory");
    };
    let Tag::Compound(first) = &inv.0[0] else {
        panic!("first item");
    };
    assert_eq!(
        first.get("id"),
        Some(&Tag::String(JavaString::from("minecraft:turtle_scute")))
    );
    assert_eq!(first.get("count"), Some(&Tag::Int(4)));

    let _ = fs::remove_dir_all(&dir);
}
