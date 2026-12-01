# AGENTS.md — Правила разработки, релизов и карта проекта **Luxury Core**

## 1. Правила фиксации изменений и релизов (ОБЯЗАТЕЛЬНО)
Любой фикс, оптимизация, новая фича или изменение поведения **перед коммитом и релизом** обязаны быть зафиксированы по следующему регламенту:

1. **`CHANGELOG.md` (корень репозитория)** — основной журнал релизов (формат *Keep a Changelog*):
   - Все изменения до тега вносятся в секцию `## [Unreleased]` в нужную категорию: `Added`, `Changed`, `Fixed`, `Performance`, `Security`, `Removed`.
   - Формулировка каждой записи должна кратко указывать: *что изменено*, *затронутый модуль/крейт*, и (для фиксов/оптимизаций) *какой симптом или узкое место устранено* + измеренные числа (TPS, mspt, RAM, МБ/чанки), если они проверялись.
   - При выпуске релиза `vX.Y.Z`: перенести записи из `[Unreleased]` под заголовок `## [X.Y.Z] — YYYY-MM-DD`, выставить git-тег `vX.Y.Z` и приложить summary из этой секции к GitHub Release (`gh release create`).
2. **`PROGRESS.md`** — обновляется при закрытии вехи или крупного этапа работ (фактический статус, пройденные тесты и свежие замеры производительности).
3. **`README.md` и `docs/index.html`** — при изменении публичных возможностей, поддерживаемых команд/пакетов или бенчмарков обновляются синхронно, чтобы витрина/GitHub Pages не расходились с реальным кодом. Никогда не вписывать неподтверждённые или устаревшие цифры без повторного прогона `--release`.
4. **Обязательные 6 проверок перед каждым коммитом/релизом:**
   ```powershell
   $env:PATH = "C:\Users\GofMan3\.rustup\toolchains\1.99.0-x86_64-pc-windows-msvc\bin;C:\Program Files\Eclipse Adoptium\jdk-25.0.1.8-hotspot\bin;" + $env:PATH
   $env:LUX_VANILLA_DIR = "D:\Projects\mc-reference\vanilla"
   cargo fmt --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo xtask codegen --check
   cargo xtask port-check
   cargo test --workspace
   cargo test -p lux-testkit --features vanilla-diff
   ```
5. **Технические инварианты кода:**
   - `unsafe_code = "deny"` по всему workspace.
   - Портирование и якоря: сохранять и обновлять `//! port:` / `// port:` (сверять через `cargo xtask port-check`), `0` заглушек `todo_port!`. Никогда не коммитить исходники/jar/decompiled код Mojang.
   - `clippy.toml` запрещает std `HashMap`/`HashSet` итераторы и std `sin/cos/atan2/exp/ln/powf/mul_add`: использовать `IndexMap`/`IndexSet`/`IntOpenHashMap`/`LongOpenHashMap` и `lux_jcompat::mth` (`strict`).
   - Все игровые системы обязаны работать в `ThreadingMode::Regional` (без глобальных блокировок на тик, кросс-регионно через `RegionMsg` и `ShardedChunkStore`/`ShardedEntityDirectory`) и детерминированно в `ThreadingMode::Sequential` для дифф-тестов `golden_vs_vanilla`.

---

## 2. Полная компактная карта проекта (`d:\Projects\minecraft_server_rust`)

### Корень репозитория
- `Cargo.toml`, `rust-toolchain.toml` (`1.99.0`), `clippy.toml` — конфигурация workspace и статических запретов.
- `AGENTS.md`, `CLAUDE.md` — правила работы, карта проекта и инструкции для агентов.
- `CHANGELOG.md`, `PROGRESS.md`, `README.md` — журнал релизных фиксов/оптимизаций, история вех и витрина проекта.
- `docs/` — документация архитектуры (`ARCHITECTURE.md`), дорожной карты (`ROADMAP.md`), спеки протокола (`docs/protocol/*`) и GitHub Pages сайт (`docs/index.html`, `docs/.nojekyll`).
- `tools/` — генераторы JVM-векторов и экстрактор реестров/пакетов Mojang (`tools/vectors/*`, `tools/extractor/*`).
- `xtask/` — CLI автоматизации (`codegen --check`, `port-check`, `fetch`, `extract`).

### Цепочка крейтов (`crates/`)
```text
lux-jcompat -> lux-nbt -> lux-core -> lux-protocol -> lux-game -> lux-server -> luxd
     ^            ^           ^             ^
  lux-data   lux-codec   lux-worldgen  lux-datafix   (+ lux-brigadier, lux-protocol-derive, lux-client, lux-testkit)
```
- **`crates/lux-jcompat`** — JVM-совместимая математика (`mth`, `strict`), RNG (`Legacy`/`Xoroshiro`), fastutil-карты (`IntOpenHashMap`/`LongOpenHashMap`), UTF-16/String утилиты.
- **`crates/lux-nbt`** — потоковый и итеративный SNBT/бинарный NBT кодек с Java-совместимым порядком полей.
- **`crates/lux-codec`** — JSON/NBT DFU-подобные кодеки и парсеры датапаков.
- **`crates/lux-data`** — автогенерированные ванильные ID, реестры (`BLOCK`, `ITEM`, `ENTITY_TYPE`), состояния блоков, метаданные сущностей (`codegen`).
- **`crates/lux-core`** — базовые типы (`BlockPos`, `ChunkPos`, `Vec3`, `AABB`, `PalettedContainer`, `Component` JSON/NBT, `ItemStack` и data-components).
- **`crates/lux-protocol-derive`** — proc-macro `#[derive(Packet)]` и генерация кодеков пакетов.
- **`crates/lux-protocol`** — sans-IO фрейминг (`FrameReader`/`FrameWriter`/`PreparedFrame` + Zlib + AES/CFB8), все состояния 26.3 (`Handshaking`, `Status`, `Login`, `Configuration`, `Play` 144/69).
- **`crates/lux-brigadier`** — парсер и дерево команд Brigadier + подсказки и автодополнение.
- **`crates/lux-worldgen`** — чистая параллельная математика генерации мира (`synth` шумы, `density`/`CubicSpline`/`NoiseRouter`, `biome` 6D-климат, `noise_chunk` Overworld/Nether/End).
- **`crates/lux-datafix`** — DFU-схемы и апгрейд миров (`level.dat`, `playerdata`, `.mca` флаттенинг и компонентизация предметов, `--force-upgrade`).
- **`crates/lux-game`** — ядро сервера и симуляции:
  - `runtime/`: `scheduler.rs` (`RegionScheduler`), `region.rs` (`RegionWorld`, `RegionMsg`), `compute_pool.rs`, `chunk_store.rs` (`ShardedChunkStore`, `ChunkBlockReader`), `entity_dir.rs` (`ShardedEntityDirectory` с пространственной сеткой).
  - `server/`: `minecraft_server.rs`, `player_list.rs`, `tick_rate_manager.rs`, `admin_lists.rs`, `commands/` (`execute`, `scoreboard`, `team`, `bossbar`, `data`, `mcfunction`, `gametest`, селекторы), `level/` (`ServerLevel`, `ViewerTracker`, `ServerEntity`, `DistanceManager`), `network/` (`PlayerChunkSender`, `ServerGamePacketListener`).
  - `world/`: `entity/` (`Entity`, `LivingEntity`, `MobState`, AI `GoalSelector`/`BrainState`/`PathNavigation`, `SimEntity`, `Raid`), `level/` (`LevelChunk`, `LevelChunkSection`, `DataLayer`/`ThreadedLevelLightEngine`, `block_state_props`, `RegionFile`/`ChunkSerializer`, `fluid`/`redstone`/`piston`, `NaturalSpawner`, `portal`, `EndDragonFight`, `carver`/`feature`/`structure`), `item/` (крафт, лут-таблицы, зачарования, зельеварение, торговля).
- **`crates/lux-server`** — Tokio multi-worker TCP-транспорт (`connection.rs`), шифрование/сжатие, Mojang Yggdrasil auth, RCON (`rcon.rs`), UDP Query (`query.rs`), MSMP JSON-RPC (`jsonrpc.rs`), watchdog.
- **`crates/luxd`** — бинарный сервер (`run`, `install --jar`, `--force-upgrade`, `--init-settings`).
- **`crates/lux-client`** — безголовый бот-клиент для протокола 777 (используется в интеграционных и стресс-тестах).
- **`crates/lux-testkit`** — интеграционные тесты M1–M14, дифф-тесты `golden_vs_vanilla` (`--features vanilla-diff`) и бенчмарк `examples/stress_vs_vanilla.rs`.

### Внешние референсы (вне git)
- `D:\Projects\mc-reference\vanilla` (`LUX_VANILLA_DIR`) — декомпиляция Mojang 26.3 + `--reports` + `server-26.3.jar`.
- `D:\Projects\mc-reference\jdk25` — JDK 25 для сверочных векторов и запуска эталонного `server-26.3.jar`.
