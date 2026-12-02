# Changelog

Все заметные изменения, исправления и оптимизации производительности **Luxury Core** фиксируются в этом файле (правило ведения релизов — [AGENTS.md](AGENTS.md)).

## [Unreleased]

### Added
- `AGENTS.md` — правила обязательной фиксации фиксов для релизов, единые команды верификации и полная компактная карта проекта.
- `README.md` и витрина GitHub Pages (`docs/index.html`, `docs/.nojekyll`).
- `luxd` многопоточный `--release`-бенчмарк против Vanilla (`crates/lux-testkit/examples/stress_vs_vanilla.rs`).

### Changed & Performance
- **Итоговый прирост производительности и экономии ОЗУ (4-й аудит, свежий замер `--release`)**:
  - `16-Bot Noise Worldgen (minecraft:normal)`: `Regional` **`7 934` чанков за `10.82 с`** (**`733.6 чанк/с`** против `565.0/с` в 3-й волне, `217.9/с` на старте и `21.8 чанк/с` у Vanilla — **33.7×** быстрее Vanilla!), пик ОЗУ снижен до **`533.6 МБ`** (в **4.55×** меньше Vanilla `2 426.6 МБ`); `Sequential` `20.41 с` (`195.2 чанк/с`), ОЗУ **`217.7 МБ`** (**11.15×** меньше Vanilla!).
  - `600 AI Mobs (200 тиков)`: **12 потоков** **`740.0 TPS`** (`1.351 mspt` — **11.56×** быстрее Vanilla `64.0 TPS / 15.390 mspt / 804.5 МБ`), **1 поток (`Sequential`)** **`187.4 TPS`** (`5.337 mspt`, **2.93×** быстрее Vanilla).
  - `1 080 AI Mobs (9 регионов × 120 мобов)`: **1 поток** `93.5 TPS` (`10.690 mspt`), **2t/2c** `183.1 TPS` (`1.96×`), **4t/2c** `332.6 TPS` (`3.56×`), **8t/4c** **`533.4 TPS`** (`1.875 mspt`, **`5.70×`**), **12t/6c** **`565.6 TPS`** (`1.768 mspt`, **`6.05×`**).
  - `64-Bot Stampede (flat)`: `Regional` `64/64` за **`275.0 мс`** (`p50 266.8 мс`), **`10 851.8 чанк/с`** (`12 454` чанков), ОЗУ **`35.4 → 122.5 МБ`** (против `849.0 МБ` у Vanilla — **6.93×** меньше); `Sequential` **`168.4 мс`** (`p50 160.8 мс`), **`11 702.5 чанк/с`** (**111.0×** быстрее базовой Vanilla `105.4/с`), ОЗУ **`34.8 → 96.5 МБ`**.
  - `32-Bot Stampede (flat)`: `Regional` `252.8 мс` (`p50 248.6 мс`), `5 616.2 чанк/с`, ОЗУ **`35.5 → 105.2 МБ`**; `Sequential` `161.8 мс` (`p50 148.8 мс`), `6 265.2 чанк/с`, ОЗУ **`34.8 → 85.5 МБ`**.
- **Оптимизация worldgen, сериализации чанков, памяти секций и `PacketProcessor` (4-й аудит)**:
  - `lux-worldgen::NoiseWorldGenerator`: ячеечная трилинейная интерполяция (4×8×4) с консервативным отсечением сплошного воздуха выше уровня моря и сплошного глубинного сланца/камня без ~65–80% вызовов `lerp3_f64`, плюс обрезание поверхностного прохода на границе `sea_level - 2` (-32 тыс. холостых итераций на чанк).
  - `LevelChunkSection` и `NoiseLevelSource`: кэш `biome_strategy(67)` (убрано ~480 тыс. аллокаций `Arc<BiomeIdMap>` при генерации шторма), `fill_blocks_uniform` / `fill_biomes_uniform` с сохранением `Single`-палитр (`0` байт `BitStorage`) и посекционное заполнение `build_terrain` без кросс-секционных проверок границ.
  - `carver`, `feature`, `structure`: отсечение геометрически недостижимых туннелей/каньонов после выборки RNG без единого вызова тригонометрии и пропуск совпадающих состояний в `carve_ellipsoid`; `OnceLock`-кэш состояний руд/жеод/деревьев и послойный поиск поверхности по `!sec.has_only_air()` в `find_surface_y` / `find_chunk_center_y`.
  - `chunk_serializer`: `O(1)`-сериализация и десериализация `Single`-секций блоков и биомов и прямой ремап линейного `storage.get(i)` без `IndexMap`-хеширования на 4 096/64 элементов.
  - `PacketProcessor`: переиспользование `tick_scratch: Mutex<Vec<_>>` без потиковых heap-аллокаций, ранний выход при пустой очереди и пакетный поиск соединений под одним локом.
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
- `ShardedChunkStore::build_one`: сброс `chunk.dirty = false` сразу после детерминированной генерации при отсутствии дискового хранилища (`storage.is_none()`), чтобы эфемерные/бенчмарк-миры выгружали неиспользуемые чанки через `unload_unticketed`, сохраняя в памяти чанки с рантайм-изменениями.
- `lux-game::world::level::block_state_props`: добавлен битовый флаг `FLAG_RANDOM_TICKING`, ноль-строковый путь `random_tick`.
- `crates/lux-game/src/runtime/region.rs`: исправлен доступ к `target_stack.count()`.
