# Changelog

Все заметные изменения, исправления и оптимизации производительности **Luxury Core** фиксируются в этом файле (правило ведения релизов — [AGENTS.md](AGENTS.md)).

## [Unreleased]

### Added
- `AGENTS.md` — правила обязательной фиксации фиксов для релизов, единые команды верификации и полная компактная карта проекта.
- `README.md` и витрина GitHub Pages (`docs/index.html`, `docs/.nojekyll`).
- `luxd` многопоточный `--release`-бенчмарк против Vanilla (`crates/lux-testkit/examples/stress_vs_vanilla.rs`).

### Changed & Performance
- **Итоговый прирост производительности и экономии ОЗУ (3-й аудит, свежий замер `--release`)**:
  - `64-Bot Stampede (flat)`: `Regional` **`64/64`** выживших за **`256.7 мс`** (`p50 248.4 мс`, `p95 252.7 мс` — **5.4×** быстрее 2-й волны `1 394.8 мс`), поток чанков **`11 130.7 чанк/с`** (`12 699` чанков — **2.06×** быстрее `5 412.0/с` и **105.6×** быстрее Vanilla `105.4/с`), ОЗУ **`35.4 → 124.7 МБ`** (против `143.0 МБ` во 2-й волне и `849.0 МБ` у Vanilla); `Sequential` за **`213.9 мс`** (`p50 204.8 мс`), `10 998.9 чанк/с`, ОЗУ **`34.7 → 98.4 МБ`**.
  - `32-Bot Stampede (flat)`: `Regional` за **`223.0 мс`** (`p50 219.3 мс`), `5 812.2 чанк/с`, ОЗУ `35.4 → 109.4 МБ` (против `122.8 МБ`); `Sequential` за **`195.2 мс`**, `5 854.2 чанк/с`, ОЗУ **`34.7 → 87.4 МБ`**.
  - `16-Bot Noise Worldgen (minecraft:normal)`: `Regional` **`9 975` чанков за `17.65 с`** (**`565.0 чанк/с`** против `1 471 / 18.1 с⁻¹` у Vanilla — **31.2×** выше пропускная способность), пик ОЗУ снижен с `568.8 → 538.9 МБ` (в **4.45×** меньше Vanilla `2 399.8 МБ`); `Sequential` `147.5 чанк/с` (`3 984` чанков) в **`242.4 МБ` ОЗУ**.
  - `600 AI Mobs (200 тиков)`: **12 потоков** **`641.2 TPS`** (`1.560 mspt`, **10.34×** быстрее Vanilla `62.0 TPS / 15.960 mspt / 813.0 МБ`), **1 поток (`Sequential`)** **`173.6 TPS`** (`5.759 mspt`, **2.80×** быстрее Vanilla).
  - `1 080 AI Mobs (9 регионов × 120 мобов)`: **1 поток** `95.3 TPS` (`10.489 mspt`), **2t/2c** `191.7 TPS` (`2.01×`), **4t/2c** `332.4 TPS` (`3.49×`), **8t/4c** `515.4 TPS` (`5.41×`), **12t/6c** **`564.1 TPS`** (`1.773 mspt`, **`5.92×`**).
- **Ускорение входа, отказ от синхронного I/O, гигиена буферов сети и тиков (3-й аудит)**:
  - `VanillaPack::PrebuiltPlayFrames` + `Commands::packet_frame` (`0..=4` `OnceLock<PreparedFrame>`) + `PlayerAdvancements::is_empty/mark_initial_sent`: предкомпрессия и шаринг `UpdateRecipes`, `RecipeBookAdd` (~1 400 рецептов), `UpdateAdvancements` (~1 200 достижений) и дерева команд Brigadier через нуль-аллокационный `PreparedFrame::clone()` вместо пересборки, сериализации и Zlib-сжатия на каждый логин и `/reload`/`/op`.
  - `AdminListsState` и `MinecraftServer`: убрана двойная синхронная запись JSON `usercache.json` на диск внутри `verify_login` / `finish_configuration_into_play` (ленивый dirty-сброс раз в 5 сек через `ComputePool`, синхронизация на `SaveAll`/`save_and_close` и первая запись при отсутствии файла), объединены блокировки чтения `admin` и пропущена повторная блокировка `record_user_cache`.
  - `PrepareSpawnTask::poll_ready`: убрана потиковая аллокация `Vec::with_capacity(49)` и 49 лишних shard-локов на каждого конфигурирующегося клиента (монотонный стековый курсор `0..49`).
  - `lux-protocol::frame::PreparedFrame::write_into`: прямая запись VarInt-заголовков через `varint_size` в целевой буфер без промежуточного `BytesMut` и двойного `memcpy` для каждого отправляемого пакета (`Compact` и `Raw`); авто-сброс раздувшихся буферов `>64 КБ` в `FrameReader::next_frame` и `connection::writer_loop`.
  - `block_state_props::FLAG_RANDOM_TICKING` + `random_tick`: пропуск ~99% обычных блоков (`stone`, `deepslate`, `dirt`, `water`) одной битовой маской без поиска имени блока и строкового сравнения.
  - `LevelChunk::recompute_heightmaps`: послойный обход сверху вниз с пропуском `has_only_air()`-секций и ранним выходом при закрытии всех 256 столбцов.
  - `MinecraftServer::tick_server`, `ViewerTracker`, `list_players_command`: fast-gate `has_tick_functions` для `#minecraft:tick` без чтения `RwLock`/`Identifier`, прямая итерация `configuring.values_mut()`, `retain` без второго `Vec` в `ViewerTracker` и использование `all_players()` в `/list` и `set_player_permission`.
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
