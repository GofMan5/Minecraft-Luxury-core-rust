//! M3 unit & concurrency tests: Anvil `.mca` (zlib/gzip/raw/lz4), `.mcc` external chunks,
//! `ChunkSerializer`, `level.dat`, `playerdata`, and region-border `ThreadedLevelLightEngine`.

use std::fs;
use std::sync::Arc;

use lux_core::{BlockPos, ChunkPos, GameType, Vec3};
use lux_data::version;
use lux_game::runtime::chunk_store::ShardedChunkStore;
use lux_game::runtime::compute_pool::ComputePool;
use lux_game::world::level::block_state_props::{
    decode_state_nbt, default_state_by_name, encode_state_nbt,
};
use lux_game::world::level::chunk::level_chunk::LevelChunk;
use lux_game::world::level::chunk::storage::chunk_serializer::{
    deserialize_chunk, serialize_chunk,
};
use lux_game::world::level::chunk::storage::region_file::{
    CompressionMode, RegionFile, RegionFileStorage,
};
use lux_game::world::level::levelgen::flat::flat_level_generator_settings::FlatLevelGeneratorSettings;
use lux_game::world::level::levelgen::flat_level_source::FlatLevelSource;
use lux_game::world::level::lighting::threaded_level_light_engine::init_chunk_light;
use lux_game::world::level::storage::level_storage_source::{LevelStorageSource, PrimaryLevelData};
use lux_game::world::level::storage::player_data_storage::{PlayerDataStorage, PlayerSavedData};
use lux_jcompat::JavaString;
use lux_nbt::{ListTag, Tag};
use lux_protocol::packets::play::Difficulty;
use uuid::Uuid;

#[test]
fn anvil_region_file_roundtrips_all_compression_modes_and_external_mcc() {
    let tmp = std::env::temp_dir().join(format!("lux_mca_modes_{}", Uuid::new_v4()));
    let modes = [
        CompressionMode::Gzip,
        CompressionMode::Zlib,
        CompressionMode::None,
        CompressionMode::Lz4,
    ];

    for mode in modes {
        let dir = tmp.join(format!("mode_{}", mode as u8));
        let path = dir.join("r.0.0.mca");
        let mut rf = RegionFile::open(&path, &dir, mode).unwrap();

        let mut chunk = LevelChunk::new(3, 5, 41);
        let stone = default_state_by_name("minecraft:stone").unwrap();
        let glowstone = default_state_by_name("minecraft:glowstone").unwrap();
        chunk.set_block_state(4, -60, 7, stone);
        chunk.set_block_state(4, -59, 7, glowstone);
        init_chunk_light(&mut chunk);

        let biome_names: Vec<String> = (0..67).map(|i| format!("minecraft:biome_{i}")).collect();
        let tag = serialize_chunk(&chunk, 1234, &biome_names);
        rf.write_chunk_nbt(ChunkPos::new(3, 5), &tag).unwrap();
        rf.flush().unwrap();
        drop(rf);

        let mut rf2 = RegionFile::open(&path, &dir, mode).unwrap();
        assert!(rf2.has_chunk(ChunkPos::new(3, 5)));
        let loaded_tag = rf2.read_chunk_nbt(ChunkPos::new(3, 5)).unwrap().unwrap();
        assert_eq!(
            loaded_tag.get("DataVersion"),
            Some(&Tag::Int(version::DATA_VERSION))
        );
        let loaded = deserialize_chunk(&loaded_tag, 41, 67, &|_| 41).unwrap();
        assert_eq!(loaded.get_block_state(4, -60, 7), stone);
        assert_eq!(loaded.get_block_state(4, -59, 7), glowstone);
        assert_eq!(loaded.light.get_block(loaded.min_y, 4, -59, 7), 15);
        assert_eq!(loaded.light.get_block(loaded.min_y, 5, -59, 7), 14);
    }

    // External `.mcc` stream test for payload exceeding 256 sectors (>1 MiB compressed with None mode)
    let ext_dir = tmp.join("ext");
    let ext_path = ext_dir.join("r.0.0.mca");
    let mut rf_ext = RegionFile::open(&ext_path, &ext_dir, CompressionMode::None).unwrap();
    let big_bytes: Vec<i8> = vec![42i8; 1_200_000];
    let mut big_tag = lux_nbt::CompoundTag::new();
    big_tag.insert("DataVersion", Tag::Int(version::DATA_VERSION));
    big_tag.insert("BigBlob", Tag::ByteArray(big_bytes));
    rf_ext
        .write_chunk_nbt(ChunkPos::new(1, 2), &big_tag)
        .unwrap();
    rf_ext.flush().unwrap();
    assert!(ext_dir.join("c.1.2.mcc").is_file());
    let read_back = rf_ext.read_chunk_nbt(ChunkPos::new(1, 2)).unwrap().unwrap();
    assert_eq!(
        read_back.get("DataVersion"),
        Some(&Tag::Int(version::DATA_VERSION))
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn block_state_nbt_roundtrip_preserves_properties() {
    let mut c = lux_nbt::CompoundTag::new();
    c.insert("Name", Tag::String(JavaString::from("minecraft:furnace")));
    let mut props = lux_nbt::CompoundTag::new();
    props.insert("facing", Tag::String(JavaString::from("east")));
    props.insert("lit", Tag::String(JavaString::from("true")));
    c.insert("Properties", Tag::Compound(props));

    let st = decode_state_nbt(&c).expect("furnace state");
    let back = encode_state_nbt(st);
    assert_eq!(
        back.get("Name"),
        Some(&Tag::String(JavaString::from("minecraft:furnace")))
    );
    let Some(Tag::Compound(bprops)) = back.get("Properties") else {
        panic!("missing Properties");
    };
    assert_eq!(
        bprops.get("facing"),
        Some(&Tag::String(JavaString::from("east")))
    );
    assert_eq!(
        bprops.get("lit"),
        Some(&Tag::String(JavaString::from("true")))
    );
}

#[test]
fn level_dat_and_playerdata_atomic_persistence() {
    let tmp = std::env::temp_dir().join(format!("lux_world_dat_{}", Uuid::new_v4()));
    let src = LevelStorageSource::new(&tmp);
    let access = src.create_access("world");

    let meta = PrimaryLevelData {
        level_name: "CustomWorld".into(),
        seed: 987_654_321,
        spawn_pos: Vec3::new(10.5, 64.0, -20.5),
        spawn_yaw: 90.0,
        spawn_pitch: 5.0,
        game_time: 5000,
        day_time: 1200,
        game_type: GameType::Survival,
        difficulty: Difficulty::Hard,
    };
    access.save_level_data(&meta).unwrap();
    let loaded = access.load_level_data().unwrap().expect("level.dat");
    assert_eq!(loaded.level_name, "CustomWorld");
    assert_eq!(loaded.seed, 987_654_321);
    assert_eq!(loaded.game_time, 5000);
    assert_eq!(loaded.game_type, GameType::Survival);
    assert_eq!(loaded.difficulty, Difficulty::Hard);

    let pstore = PlayerDataStorage::new(access.playerdata_dir());
    let pid = Uuid::new_v4();
    let pdata = PlayerSavedData {
        pos: Vec3::new(128.25, -60.0, -45.75),
        y_rot: 45.0,
        x_rot: -10.0,
        game_mode: GameType::Adventure,
        dimension: "minecraft:overworld".into(),
        health: 16.5,
        food_level: 14,
        selected_slot: 3,
        inventory: ListTag::new(),
    };
    pstore.save(pid, &pdata).unwrap();
    let ploaded = pstore.load(pid).unwrap().expect("playerdata");
    assert_eq!(ploaded.pos, pdata.pos);
    assert_eq!(ploaded.game_mode, GameType::Adventure);
    assert_eq!(ploaded.selected_slot, 3);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn threaded_light_engine_torch_roof_and_cross_region_propagation() {
    let settings = FlatLevelGeneratorSettings::default_superflat(41, 67);
    let generator = Arc::new(FlatLevelSource::new(settings));
    let store = Arc::new(ShardedChunkStore::new(generator, false));
    let pool = ComputePool::new(2);

    // Ensure two chunks straddling a `region_shift = 4` boundary: chunk (15, 0) in region (0, 0),
    // and chunk (16, 0) in region (1, 0) -> x = 255 vs x = 256!
    let c15 = ChunkPos::new(15, 0);
    let c16 = ChunkPos::new(16, 0);
    store.ensure_scheduled(&[c15, c16], &pool);
    while !store.is_ready(c15) || !store.is_ready(c16) {
        std::thread::yield_now();
    }

    // 1. Place glowstone at (255, -60, 0) right on region boundary -> must illuminate (256, -60, 0) at 14!
    let glowstone = default_state_by_name("minecraft:glowstone").unwrap();
    let updates = store.set_block_and_relight(BlockPos::new(255, -60, 0), glowstone);
    assert!(updates.iter().any(|u| u.chunk_pos == c15));
    assert!(updates.iter().any(|u| u.chunk_pos == c16));

    let rc15 = store.get_ready(c15).unwrap();
    let rc16 = store.get_ready(c16).unwrap();
    assert_eq!(rc15.chunk.light.get_block(-64, 15, -60, 0), 15);
    assert_eq!(rc16.chunk.light.get_block(-64, 0, -60, 0), 14);
    assert_eq!(rc16.chunk.light.get_block(-64, 1, -60, 0), 13);

    // 2. Remove glowstone -> block light across region boundary returns to 0!
    let air = default_state_by_name("minecraft:air").unwrap();
    store.set_block_and_relight(BlockPos::new(255, -60, 0), air);
    let rc16_after = store.get_ready(c16).unwrap();
    assert_eq!(rc16_after.chunk.light.get_block(-64, 0, -60, 0), 0);

    // 3. Place solid stone roof above (255, -60, 0) at y = -50 -> sky light beneath roof drops < 15
    let stone = default_state_by_name("minecraft:stone").unwrap();
    store.set_block_and_relight(BlockPos::new(255, -50, 0), stone);
    let rc15_roof = store.get_ready(c15).unwrap();
    assert!(rc15_roof.chunk.light.get_sky(-64, 15, -51, 0) < 15);

    // Remove stone roof -> sky light restores to 15
    store.set_block_and_relight(BlockPos::new(255, -50, 0), air);
    let rc15_clear = store.get_ready(c15).unwrap();
    assert_eq!(rc15_clear.chunk.light.get_sky(-64, 15, -51, 0), 15);
}

#[test]
fn region_file_storage_parallel_flush_writes_all_dirty_chunks() {
    let tmp = std::env::temp_dir().join(format!("lux_flush_{}", Uuid::new_v4()));
    let reg_dir = tmp.join("region");
    let storage = Arc::new(RegionFileStorage::new(
        reg_dir.clone(),
        CompressionMode::Lz4,
    ));
    let settings = FlatLevelGeneratorSettings::default_superflat(41, 67);
    let generator = Arc::new(FlatLevelSource::new(settings));
    let biome_names: Vec<String> = (0..67).map(|i| format!("minecraft:biome_{i}")).collect();
    let store = ShardedChunkStore::new_with_storage(
        generator,
        false,
        Some(Arc::clone(&storage)),
        biome_names,
    );
    let pool = ComputePool::new(4);

    let emerald = default_state_by_name("minecraft:emerald_block").unwrap();
    for cx in [0, 32, -1] {
        store.set_block_and_relight(BlockPos::new(cx * 16 + 2, -60, 2), emerald);
    }

    let flushed = store.flush_dirty_chunks(100, &pool);
    assert_eq!(flushed, 3);
    assert!(reg_dir.join("r.0.0.mca").is_file());
    assert!(reg_dir.join("r.1.0.mca").is_file());
    assert!(reg_dir.join("r.-1.0.mca").is_file());

    let _ = fs::remove_dir_all(&tmp);
}
