# Changelog

Все заметные изменения, исправления и оптимизации производительности **Luxury Core** фиксируются в этом файле (правило ведения релизов — [AGENTS.md](AGENTS.md)).

## [Unreleased]

### Added
- `AGENTS.md` — правила обязательной фиксации фиксов для релизов, единые команды верификации и полная компактная карта проекта.
- `README.md` и витрина GitHub Pages (`docs/index.html`, `docs/.nojekyll`).
- `luxd` многопоточный `--release`-бенчмарк против Vanilla (`crates/lux-testkit/examples/stress_vs_vanilla.rs`).

### Changed & Performance
- **Итоговый прирост производительности и экономии ОЗУ (финальный замер `--release`)**:
  - `600 AI Mobs (200 тиков)`: **12 потоков** `169.7 → 689.8 TPS` (`1.450 mspt`, **4.06×** ускорение и **12.54×** быстрее Vanilla `55.0 TPS / 18.170 mspt / 821.6 MB`), **1 поток (`Sequential`)** `51.0 → 178.4 TPS` (`5.606 mspt`, **3.50×** ускорение и **3.24×** быстрее Vanilla).
  - `1 080 AI Mobs (9 регионов × 120 мобов)`: **1 поток** `27.6 → 95.8 TPS` (`10.440 mspt`), **8t/4c** `494.7 TPS` (`2.021 mspt`, **5.16×**), **12t/6c** **`567.9 TPS`** (`1.761 mspt`, **5.93×**).
  - `16-Bot Noise Worldgen (minecraft:normal)`: `Regional` `30.45 → 14.49 с`, `217.9 → 547.6 чанк/с` (`7 937` чанков против `1 518 / 18.8 с⁻¹` у Vanilla), пик ОЗУ **`1 277.0 → 568.8 МБ`** (-55.5%, в **4.26×** меньше Vanilla `2 425.3 МБ`); `Sequential` `89.6 → 143.5 чанк/с`, пик ОЗУ `448.3 → 243.8 МБ`.
  - `64-Bot Stampede (flat)`: `Regional` **`64/64`** выживших за `1 394.8 мс` (`p50 839.3 мс`), `5 412.0 чанк/с` (`12 591` чанков), ОЗУ `174.2 → 143.0 МБ`; `Sequential` `1 304.6 мс`, `5 636.3 чанк/с` (`12 364` чанков), ОЗУ `130.7 → 100.0 МБ`.
  - `32-Bot Stampede (flat)`: `Regional` ОЗУ `161.9 → 122.8 МБ` (`769.8 мс`, `3 824.7 чанк/с`); `Sequential` ОЗУ `122.0 → 92.9 МБ` (`692.8 мс`, `3 932.2 чанк/с`).
- **Надёжность, устранение гонок и тонкая многопоточность (2-й аудит)**:
  - `ShardedChunkStore`: дедупликация генерации чанков (`ChunkSlot::Generating(Arc<GeneratingSlot>)` + `GeneratingGuard`), запрет перезаписи `Ready`-чанков после правок и ленивая упаковка/сжатие (`PreparedChunk::lazy` для тиковых правок редстоуна/воды/поршней без синхронной Zlib-компрессии на тик-тредах).
  - `RegionFileStorage`: LRU-ограничение открытых `.mca` дескрипторов (`MAX_OPEN_REGION_FILES = 64`) и приоритетный поиск в кэше до syscall `is_file()`.
  - `RegionScheduler` и `ComputePool`: парковка полностью пустых регионов (`idle_ticks >= 20`) с мгновенным пробуждением в `send_to_region`, `std::mem::take` в `RegionInbox::drain_all`, замена polling `sleep(1ms)` в `ComputePool::wait_idle` на `Condvar` + `ActiveGuard`.
  - `PlayerChunkSender`: ближне-первая сортировка и кэш `scheduled: LongOpenHashSet` для исключения лишних shard-локов на уже генерируемых чанках.
  - `ChunkLightData` / `carver` / `feature` / `structure`: коллапс однородных `DataLayer` без аллокаций `[u8; 2048]`, ускоренный `set_sky` для однородных верхних секций и `set_block_state_raw` в декораторах/карверах/структурах до финального `recompute_heightmaps()`.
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
- `lux-game::runtime::region`: устранён кик `invalid_player_movement` и гонка перестановки `ClientTickEnd` при кросс-регионном хэндоффе игроков (`HandoffPlayer` отправляется строго до `conn.common().set_region(...)` со сбросом `received_position_this_client_tick`), добавлена немедленная очистка тикетов/сущностей при отключении в полёте и пересылка `RemovePlayer` / `Packet` через `entity_dir.all_players()` без скана мобов.
- `lux-game::runtime::scheduler` (`set_sprint_mode`) и `MinecraftServer`: устранён busy-loop координатора в многопоточном спринте.
- `ComputePool::wait_idle()` и `MinecraftServer::save_and_close`: закрыта гонка потери `SavePlayerData` при остановке сервера.
- `DedicatedServerProperties::level_type`: корректное снятие экранирования `\\:` (`minecraft\:flat` → `minecraft:flat`).
- `crates/lux-game/src/runtime/region.rs`: исправлен доступ к `target_stack.count()`.
