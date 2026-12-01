use std::sync::Arc;

use indexmap::IndexMap;
use lux_core::{BlockPos, ChunkPos};
use lux_game::runtime::chunk_store::ShardedChunkStore;
use lux_game::world::level::block_state_props::default_state_by_name;
use lux_game::world::level::chunk::level_chunk::LevelChunk;
use lux_game::world::level::levelgen::noise_level_source::NoiseLevelSource;
use lux_game::world::level::levelgen::structure::{
    StructureKind, locate_nearest_biome, locate_nearest_structure, stronghold_chunks,
};
use lux_worldgen::DimensionKind;

#[test]
fn full_noise_chunk_is_deterministic_with_ores_and_carvers() {
    let mut biome_map = IndexMap::new();
    biome_map.insert("minecraft:plains".to_string(), 41);
    biome_map.insert("minecraft:forest".to_string(), 19);
    biome_map.insert("minecraft:desert".to_string(), 13);

    let ng = NoiseLevelSource::new(1337, DimensionKind::Overworld, 41, 67);
    let mut c1 = LevelChunk::with_biome_count(2, -3, 41, 67);
    let mut c2 = LevelChunk::with_biome_count(2, -3, 41, 67);
    ng.build_terrain(&mut c1, &biome_map);
    ng.build_terrain(&mut c2, &biome_map);

    assert_eq!(c1.encode_sections(), c2.encode_sections());

    let store =
        ShardedChunkStore::new_noise(Arc::new(ng), false, None, vec!["minecraft:plains".into()]);
    let prepared = store.get_or_build_sync(ChunkPos::new(0, 0));
    let bedrock = default_state_by_name("minecraft:bedrock").unwrap();
    assert_eq!(prepared.chunk.get_block_state(0, -64, 0), bedrock);
}

#[test]
fn locate_structures_strongholds_and_biomes() {
    let rings = stronghold_chunks(42);
    assert_eq!(rings.len(), 128);

    let v1 = locate_nearest_structure(42, StructureKind::Village, BlockPos::ZERO).unwrap();
    let v2 = locate_nearest_structure(42, StructureKind::Village, BlockPos::ZERO).unwrap();
    assert_eq!(v1, v2);

    let sh = locate_nearest_structure(42, StructureKind::Stronghold, BlockPos::ZERO).unwrap();
    assert!(sh.x.abs() > 100 || sh.z.abs() > 100);

    let plains = locate_nearest_biome(
        42,
        DimensionKind::Overworld,
        "minecraft:plains",
        BlockPos::ZERO,
        3200,
    );
    assert!(plains.is_some());
}
