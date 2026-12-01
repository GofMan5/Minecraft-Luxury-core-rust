//! port: net.minecraft.server.level.ServerLevel @26.3

use std::path::Path;
use std::sync::Arc;

use lux_core::{ChunkPos, GameType, Vec3};
use lux_jcompat::mth;
use lux_protocol::packets::play::Difficulty;

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;
use crate::server::level::server_chunk_cache::ServerChunkCache;
use crate::world::clock::world_clock::WorldClock;
use crate::world::level::block_state_props::is_air;
use crate::world::level::border::world_border::WorldBorder;
use crate::world::level::chunk::storage::region_file::{CompressionMode, RegionFileStorage};
use crate::world::level::levelgen::flat::flat_level_generator_settings::FlatLevelGeneratorSettings;
use crate::world::level::levelgen::flat_level_source::FlatLevelSource;
use crate::world::level::levelgen::noise_level_source::NoiseLevelSource;
use crate::world::level::storage::level_storage_source::{LevelStorageAccess, PrimaryLevelData};
use crate::world::level::storage::player_data_storage::PlayerDataStorage;

/// Overworld state (`ServerLevel`) backed by multi-core `ShardedChunkStore` + Anvil persistence.
pub struct ServerLevel {
    pub chunk_source: ServerChunkCache,
    pub clock: WorldClock,
    pub border: WorldBorder,
    pub spawn_pos: Vec3,
    pub level_name: String,
    pub seed: i64,
    pub world_access: Option<Arc<LevelStorageAccess>>,
    pub region_storage: Option<Arc<RegionFileStorage>>,
    pub player_storage: Option<Arc<PlayerDataStorage>>,
}

impl ServerLevel {
    pub fn new_flat(biome_id: i32, biome_count: i32, precompress_chunks: bool) -> Self {
        let settings = FlatLevelGeneratorSettings::default_superflat(biome_id, biome_count);
        let spawn_y = settings.spawn_y();
        let generator = Arc::new(FlatLevelSource::new(settings));
        let store = Arc::new(ShardedChunkStore::new(generator, precompress_chunks));
        let spawn_pos = Vec3::new(0.5, spawn_y, 0.5);
        store.add_spawn_tickets(ChunkPos::ZERO, 2);
        Self {
            chunk_source: ServerChunkCache::new(store),
            clock: WorldClock::default(),
            border: WorldBorder::default(),
            spawn_pos,
            level_name: "world".into(),
            seed: 0,
            world_access: None,
            region_storage: None,
            player_storage: None,
        }
    }

    pub fn new_noise(
        seed: i64,
        biome_id: i32,
        biome_names: Vec<String>,
        precompress_chunks: bool,
    ) -> Self {
        let biome_count = biome_names.len().max(1) as i32;
        let ng = Arc::new(NoiseLevelSource::new(
            seed,
            lux_worldgen::DimensionKind::Overworld,
            biome_id,
            biome_count,
        ));
        let store = Arc::new(ShardedChunkStore::new_noise(
            ng,
            precompress_chunks,
            None,
            biome_names,
        ));
        store.add_spawn_tickets(ChunkPos::ZERO, 2);
        let c0 = store.get_or_build_sync(ChunkPos::ZERO);
        let mut spawn_y = 64.0f64;
        for y in (c0.chunk.min_y + 1..c0.chunk.min_y + c0.chunk.height - 2).rev() {
            if !is_air(c0.chunk.get_block_state(0, y, 0)) {
                spawn_y = f64::from(y + 1);
                break;
            }
        }
        Self {
            chunk_source: ServerChunkCache::new(store),
            clock: WorldClock::default(),
            border: WorldBorder::default(),
            spawn_pos: Vec3::new(0.5, spawn_y, 0.5),
            level_name: "world".into(),
            seed,
            world_access: None,
            region_storage: None,
            player_storage: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_or_create(
        world_dir: &Path,
        level_name: &str,
        compression: CompressionMode,
        biome_id: i32,
        biome_names: Vec<String>,
        seed: i64,
        default_mode: GameType,
        difficulty: Difficulty,
        precompress_chunks: bool,
    ) -> Self {
        Self::open_or_create_with_worldgen(
            world_dir,
            level_name,
            compression,
            biome_id,
            biome_names,
            seed,
            default_mode,
            difficulty,
            precompress_chunks,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_or_create_with_worldgen(
        world_dir: &Path,
        level_name: &str,
        compression: CompressionMode,
        biome_id: i32,
        biome_names: Vec<String>,
        seed: i64,
        default_mode: GameType,
        difficulty: Difficulty,
        precompress_chunks: bool,
        use_noise: bool,
    ) -> Self {
        let access = Arc::new(LevelStorageAccess::new(world_dir.to_path_buf()));
        let _ = access.ensure_dirs();
        let loaded_meta = access.load_level_data().ok().flatten();

        let eff_seed = loaded_meta.as_ref().map_or(seed, |m| m.seed);
        let eff_name = loaded_meta
            .as_ref()
            .map_or_else(|| level_name.to_string(), |m| m.level_name.clone());

        let biome_count = biome_names.len().max(1) as i32;
        let region_storage = Arc::new(RegionFileStorage::new(access.region_dir(), compression));
        let player_storage = Arc::new(PlayerDataStorage::new(access.playerdata_dir()));

        let (store, default_spawn_y) = if use_noise {
            let ng = Arc::new(NoiseLevelSource::new(
                eff_seed,
                lux_worldgen::DimensionKind::Overworld,
                biome_id,
                biome_count,
            ));
            let s = Arc::new(ShardedChunkStore::new_noise(
                ng,
                precompress_chunks,
                Some(Arc::clone(&region_storage)),
                biome_names,
            ));
            let c0 = s.get_or_build_sync(ChunkPos::ZERO);
            let mut sy = 64.0f64;
            for y in (c0.chunk.min_y + 1..c0.chunk.min_y + c0.chunk.height - 2).rev() {
                if !is_air(c0.chunk.get_block_state(0, y, 0)) {
                    sy = f64::from(y + 1);
                    break;
                }
            }
            (s, sy)
        } else {
            let settings = FlatLevelGeneratorSettings::default_superflat(biome_id, biome_count);
            let sy = settings.spawn_y();
            let generator = Arc::new(FlatLevelSource::new(settings));
            let s = Arc::new(ShardedChunkStore::new_with_storage(
                generator,
                precompress_chunks,
                Some(Arc::clone(&region_storage)),
                biome_names,
            ));
            (s, sy)
        };

        let mut clock = WorldClock::default();
        let mut spawn_pos = Vec3::new(0.5, default_spawn_y, 0.5);

        if let Some(meta) = loaded_meta {
            clock.game_time = meta.game_time;
            spawn_pos = meta.spawn_pos;
        } else {
            let initial = PrimaryLevelData {
                level_name: eff_name.clone(),
                seed: eff_seed,
                spawn_pos,
                game_time: clock.game_time,
                day_time: clock.game_time,
                game_type: default_mode,
                difficulty,
                ..PrimaryLevelData::default()
            };
            let _ = access.save_level_data(&initial);
        }

        let spawn_chunk = ChunkPos::new(mth::floor(spawn_pos.x) >> 4, mth::floor(spawn_pos.z) >> 4);
        store.add_spawn_tickets(spawn_chunk, 2);

        Self {
            chunk_source: ServerChunkCache::new(store),
            clock,
            border: WorldBorder::default(),
            spawn_pos,
            level_name: eff_name,
            seed: eff_seed,
            world_access: Some(access),
            region_storage: Some(region_storage),
            player_storage: Some(player_storage),
        }
    }

    pub fn tick_clock(&mut self, runs_normally: bool) {
        if runs_normally {
            self.clock.tick();
        }
    }

    pub fn save_level_data(&self, game_type: GameType, difficulty: Difficulty) {
        let Some(access) = &self.world_access else {
            return;
        };
        let data = PrimaryLevelData {
            level_name: self.level_name.clone(),
            seed: self.seed,
            spawn_pos: self.spawn_pos,
            spawn_yaw: 0.0,
            spawn_pitch: 0.0,
            game_time: self.clock.game_time,
            day_time: self.clock.game_time,
            game_type,
            difficulty,
        };
        if let Err(err) = access.save_level_data(&data) {
            tracing::warn!(%err, "failed to save level.dat");
        }
    }

    pub fn save_chunks_and_metadata(
        &self,
        pool: &ComputePool,
        game_type: GameType,
        difficulty: Difficulty,
    ) -> usize {
        let flushed = self
            .chunk_source
            .store
            .flush_dirty_chunks(self.clock.game_time, pool);
        self.save_level_data(game_type, difficulty);
        flushed
    }
}
