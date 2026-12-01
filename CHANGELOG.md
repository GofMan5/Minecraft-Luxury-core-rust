# Changelog

Все заметные изменения, исправления и оптимизации производительности **Luxury Core** фиксируются в этом файле (правило ведения релизов — [AGENTS.md](AGENTS.md)).

## [Unreleased]

### Added
- `AGENTS.md` — правила обязательной фиксации фиксов для релизов, единые команды верификации и полная компактная карта проекта.
- `README.md` и витрина GitHub Pages (`docs/index.html`, `docs/.nojekyll`).
- `luxd` многопоточный `--release`-бенчмарк против Vanilla (`crates/lux-testkit/examples/stress_vs_vanilla.rs`).

### Changed & Performance
- **Итоговый прирост производительности и экономии ОЗУ (пост-оптимизационный замер `--release`)**:
  - `600 AI Mobs (200 тиков)`: **12 потоков** `169.7 → 475.5 TPS` (`2.103 mspt`, **2.80×** прирост и **8.06×** быстрее Vanilla `59.0 TPS / 16.680 mspt`), **1 поток (`Sequential`)** `51.0 → 140.6 TPS` (`7.113 mspt`, **2.76×** прирост и **2.38×** быстрее Vanilla).
  - `1 080 AI Mobs (9 регионов × 120 мобов)`: **1 поток** `27.6 → 72.8 TPS` (`13.731 mspt`), **8t/4c** `387.7 TPS` (`2.579 mspt`, **5.32×**), **12t/6c** `375.9 TPS` (`2.661 mspt`, **5.16×**).
  - `16-Bot Noise Worldgen (minecraft:normal)`: `Regional` `30.45 → 15.98 с`, `217.9 → 454.5 чанк/с` (`7 262` чанка против `1 244 / 15.3 с⁻¹` у Vanilla), пик ОЗУ **`1 277.0 → 606.9 МБ`** (-52.5%, в **4.0×** меньше Vanilla `2 429.1 МБ`); `Sequential` `89.6 → 138.1 чанк/с`, пик ОЗУ `448.3 → 239.1 МБ`.
  - `64-Bot Stampede (flat)`: `Regional` `1 498.0 → 1 378.9 мс` (`p50 823.8 мс`), `5 183.0 → 5 486.1 чанк/с` (`12 435` чанков), ОЗУ `174.2 → 139.5 МБ`; `Sequential` ОЗУ `130.7 → 97.1 МБ`.
  - `32-Bot Stampede (flat)`: `Regional` ОЗУ `161.9 → 120.0 МБ` (`825.9 мс`, `3 633.9 чанк/с`); `Sequential` ОЗУ `122.0 → 90.0 МБ` (`723.4 мс`, `3 841.0 чанк/с`).
- **Ускорение физики сущностей и пути ИИ (`lux-game`)**:
  - `block_state_props::StateMeta`: упакован в 8 байт с предвычисленными битовыми флагами (`air`, `can_occlude`, `water`, `lava`) и статической 32-элементной таблицей `&'static [[f64; 6]]` коллизий (`collision_boxes`), полностью убрав строковые сопоставления, парсинг свойств и аллокации `Vec` внутри `Entity::collide_movement`, `has_line_of_sight` и `PathFinder::find_path`.
  - `block_state_props::default_state_by_name`: убрана обязательная аллокация `String` при наличии префикса и добавлен стековый буфер `[u8; 128]`.
  - `ShardedChunkStore::ChunkBlockReader`: стековый кэш последнего чанка по `(bx, bz)` для коллизий, DDA-лучей и A*-поиска пути — сокращает число `RwLock::read` + `Arc::clone` на ~80× на моба/тик.
  - `Entity::collide_movement` и `voxel_shape::raycast_boxes`: стековый буфер на 64 блока без heap-аллокаций.
  - `MobState::tick`, `GoalKind` (`Copy`) и `RegionWorld::tick`: переиспользование `in_water`, исключение двойного вызова `find_best_target` за тик, сортировка кандидатов по расстоянию перед дорогой трассировкой лучей, разделение `ai_targets` без мирных мобов, пропуск лишних аллокаций `NaturalSpawner` (19 из 20 тиков / без игроков) и `tick_raids` при отсутствии рейдов, батчинг `RemoveEntities`.
- **Пространственный индекс сущностей и снимки без аллокаций (`entity_dir.rs`, `sim_entity.rs`, `chunk_map.rs`)**:
  - `ShardedEntityDirectory`: хранение `Arc<EntitySnapshot>`, 64-шардная пространственная макро-сетка (`64x64` блоков) для `O(local)` выборок видимости в `ViewerTracker`, и отдельный индекс `players` для `all_players()` (убран глобальный скан всех мобов в `MinecraftServer` при проверке `WorldBorder` и `EndDragonFight`).
  - `SimEntity::publish_snapshot`: пропуск сериализации и `upsert` при неизменных координатах/метаданных.
  - `ViewerTracker::update_for_player`: замена квадратичного `Vec::contains` на `binary_search_by_key` и батчинг пакетов `RemoveEntities`.
- **Сжатие потребления ОЗУ и ускорение worldgen (`lux-protocol`, `lux-worldgen`, `lux-game`)**:
  - `PreparedFrame::new_compact`: освобождение несжатого буфера пакета (~50 КБ/чанк) сразу после Zlib-сжатия на `ComputePool` для `ShardedChunkStore`.
  - `DataLayer`: переход с `Vec<u8>` (24 Б) на `Option<Box<[u8; 2048]>>` (8 Б), коллапс однородных секций при загрузке и кэширование `UNIFORM_BYTES` (нулевые аллокации в `to_light_data()`).
  - `NoiseWorldGenerator::generate_chunk_base_cols` + `NoiseLevelSource::build_terrain` + `LevelChunk::set_block_state_raw` + `LevelChunkSection::fill_biomes_2d`: стековые колонки биомов `[&'static str; 16]`, кэш 14 `OnceLock`-состояний блоков, сохранение `Single`-палитры для однородных биомов, и отказ от ~90 тыс. лишних обновлений карты высот до финального `recompute_heightmaps()`.
  - `ShardedChunkStore::tick_chunk_blocks_and_entities`: пропуск дорогого `clone_chunk_for_relight` на чанках с нетиковыми `BlockEntity` (сундуки, таблички, спавнеры).
  - `ShardedChunkStore::unload_unticketed` и `MinecraftServer::tick_server`: исправлен порядок блокировок (`distance_manager -> shards`), добавлена периодическая асинхронная выгрузка неиспользуемых чанков каждые 100 тиков.
- **Сетевой транспорт (`lux-server::network::connection`)**:
  - Замена `outbound_protocol: RwLock` на `AtomicU8`, объединение `OutMsg::Flush` в `OutMsg::Frame` и дренирование пакетов в батчи до 64 сообщений в `writer_loop` перед системным вызовом `write_all`.

### Fixed
- `lux-game::runtime::scheduler` (`set_sprint_mode`) и `MinecraftServer`: устранён busy-loop координатора в многопоточном спринте.
- `ComputePool::wait_idle()` и `MinecraftServer::save_and_close`: закрыта гонка потери `SavePlayerData` при остановке сервера.
- `DedicatedServerProperties::level_type`: корректное снятие экранирования `\\:` (`minecraft\:flat` → `minecraft:flat`).
- `crates/lux-game/src/runtime/region.rs`: исправлен доступ к `target_stack.count()`.
