# Luxury Core: architecture

Status: **final (rev 2 — Multi-Core Engine).** The crate boundaries are fixed from M1 on; later milestones add crates and modules but never move one. Vanilla 26.3 behavioural parity remains the gameplay specification, while the runtime execution model is reworked into a **full multi-core engine**: multi-worker Tokio IO, spatial regionized parallel ticking (Folia-style owned regions across CPU cores), and a parallel off-tick compute pool for chunk generation and frame compression, with an optional sequential mode for strict differential testing. §14 records every decision.

| Target | Value |
|---|---|
| Game version | Minecraft Java Edition **26.3** |
| Protocol | **777** |
| World DataVersion | **5023** |
| Data pack format | **121** |
| Toolchain | rustc **1.99.0**, pinned in `rust-toolchain.toml` |
| Reference (read-only, outside repo) | `D:\Projects\mc-reference\vanilla\` holds `src/net/minecraft` (vineflower), `generated/{reports,data}`, `server-26.3.jar`, `server-inner-26.3.jar`, `jdk25`, `vineflower.jar` |
| Scope to port | ~4200 Java files / ~455k lines, out of 5027 / 550k in total. Datagen (`data/`, 38k) and `gametest/` are skipped. |

Companion docs: `docs/protocol/00..05` (wire-level notes) and `docs/ROADMAP.md` (milestones, in Russian).

---

## 1. Goals and non-goals

**Goal.** A server that a vanilla 26.3 client cannot tell apart from vanilla. That means the same packets, in the same order, with the same values, every tick: blocks, items, entities and AI, worldgen, lighting, physics, redstone, inventory, crafting, loot, commands, Anvil storage and survival. Parity is measured, not assumed (§9).

**On top, never instead.** Minigames, custom 3D models with per-bone hitboxes, 1.8 PvP, plugins, a server network with transfer, and a launcher. Each of these is a *policy* chosen at named hook points (§12). With every policy at default, the server is vanilla.

**Later.** A Rust wgpu client that reuses `lux-protocol`, `lux-core`, `lux-data` and, for prediction, `lux-game` (§11).

**Every Mojang release is followed.** The version pipeline (§8) is a first-class tool, not a chore.

**Non-goals.**
- Bedrock.
- Paper/Spigot plugin API compatibility.
- Copying any Java text into this repo.
- Committing any vanilla data. It is extracted from the user's own jar at install time (EULA).

---

## 2. Model: a faithful port, not a re-imagining

Vanilla is the specification. Each Java class has exactly one Rust home. The name is kept (snake_case module, CamelCase type), and its methods keep vanilla's names, control flow, and order of side effects. Order of side effects includes:

- RNG draws;
- iteration order;
- float operation order;
- packet emission order.

Rewrites "for speed" are allowed only behind a differential test that proves equivalence, and they are marked `// deviation:` if any observable trace can change (§7).

Why not a clean-room design: every clean-room server (Minestom, Valence, Feather, early Pumpkin) stalls at "mostly works". Their divergences are emergent: redstone timing, mob spawning, light, entity tracking. The only scalable way to reach parity on 455k lines is a line-traceable port, with a drift check that says *which* Rust function is stale when Mojang changes *which* Java method.

---

## 3. Workspace and crates

Dependency graph (arrow = "depends on"):

```
lux-jcompat ◄── lux-nbt ◄── lux-codec (M2) ◄── lux-core ◄── lux-protocol ◄── lux-game ◄── lux-server ◄── luxd
                                                    ▲              ▲               ▲
                                                lux-data   lux-protocol-derive  lux-brigadier
lux-worldgen (M10) ──► lux-core;  lux-game ──► lux-worldgen
lux-datafix (M12) ──► lux-codec, lux-nbt;  lux-game, lux-server ──► lux-datafix
(until M2, lux-core depends on lux-nbt directly)
lux-client ──► lux-protocol, lux-core, lux-data           (later also lux-game, for prediction)
lux-testkit (dev) ──► lux-client, lux-server
xtask: standalone; tools/extractor: Java, outside the Cargo workspace
```

| Crate | Mirrors (vanilla) | Holds | From |
|---|---|---|---|
| `lux-jcompat` | `java.lang`, `java.util`, fastutil, `util/Mth`, `util/RandomSource` | Java-exact hashing, hash maps with Java iteration order, `Mth`, `LegacyRandomSource`/`Xoroshiro128PlusPlus`, UTF-16 helpers. M3: fdlibm `StrictMath`. | M1 |
| `lux-nbt` | `nbt` | `Tag`, `CompoundTag` (Java `HashMap` order), `ListTag`, network/file IO, `NbtAccounter`, modified UTF-8. SNBT arrives at M2 (with `lux-codec`). | M1 |
| `lux-data` | `--reports` + extractor output | **Generated, committed** ids and numbers only: packet ids, built-in static registries, blocks and states, synchronized-registry order, entity-data serializers and accessors. **No data pack content.** | M1 |
| `lux-core` | `core`, `network/chat`, `world/phys`, `world/item` (data side), `com.mojang.authlib` (types) | All value types that cross the wire: `Identifier`, `BlockPos`/`ChunkPos`/`SectionPos`, `Vec3`/`AABB`, `Component`/`Style`, `GameProfile`, `GameType`, `ItemStack` + component *data*, scalar JOML ports, `PalettedContainer`/palettes/`BitStorage` (pure, shared with the client). Behaviour stays in `lux-game`. | M1 |
| `lux-protocol-derive` | — | `#[derive(Encode, Decode, Packet)]` | M1 |
| `lux-protocol` | `network`, `network/protocol/**` | Codec traits, framing, compression, CFB8/RSA/server hash, every packet struct in every state, wire sub-types (chunk data, light data, player info, command nodes). **Sans-IO.** | M1 |
| `lux-brigadier` | `com.mojang.brigadier` | Port of Brigadier (MIT, so its *structure* may be mirrored freely). | M1 |
| `lux-game` | `world/**`, `server/level`, `server/players`, `server/commands`, `server/network` (config/common/game listeners), the game half of `MinecraftServer`, `commands`, `advancements`, `tags`, `resources`, `server/packs`, `stats`, `sounds` | The game. Everything above IO. | M1 (grows every milestone) |
| `lux-server` | `server/network` (connection, handshake, status, login), `server/dedicated`, `MinecraftServer#runServer`, authlib/yggdrasil, `server/jsonrpc` (M13), rcon/query | Tokio IO, the main loop, auth, properties, console, `install`. | M1 |
| `luxd` | `server/Main` | The binary: `luxd run`, `luxd install --jar`. | M1 |
| `lux-client` | (client net code, our own) | Headless bot client: login (offline/online), configuration, play basics, transcripts. Also the base of the future wgpu client. | M1 |
| `lux-testkit` | — | Vanilla-jar runner, golden recording, normaliser, scenarios, mock session server. Dev only. | M1 |
| `xtask` | — | `fetch`, `extract`, `codegen`, `diff`, `port-check`. | M1 |
| `lux-codec` | `com.mojang.serialization` (DFU codecs), `util/ExtraCodecs`, `RegistryOps`, `resources/RegistryDataLoader` support | The `Codec`/`MapCodec`/`DynamicOps` port, plus a gson-compatible lenient JSON reader. Sits between `lux-nbt` and `lux-core`. | M2 |
| `lux-datafix` | `util/datafix/**` + DFU `TypeRewriteRule` | Schemas and fixes. | M12 |
| `lux-worldgen` | `world/level/levelgen` noise, density functions, `NoiseRouter`, `world/level/biome` sources, `synth` | The pure-maths leaf (no `Level` access), split out for compile time. Features and structures stay in `lux-game`, because they touch `WorldGenLevel`. | M10 |

**Rule: no empty crates.** A crate is created at the milestone that first needs it. The table above is the final shape, so nothing will move.

`tools/extractor/` is **our own** Java program. It loads the user's server jar, reflects over registries and `EntityDataSerializers`, and writes JSON for `xtask codegen`. It contains no vanilla text and is committed.

---

## 4. Dependencies (pinned)

All pins are exact (`=x.y.z`) in `[workspace.dependencies]`, and `Cargo.lock` is committed. Version bumps are their own PRs.

| Crate | Version | Use | Why this one |
|---|---|---|---|
| tokio | 1.54.1 (`rt-multi-thread, net, io-util, macros, time, sync`) | IO tasks, accept loop | The standard. IO only; game logic never awaits. |
| bytes | 1.12.1 | `BytesMut` buffers | Zero-copy frame slicing |
| aes | 0.9.3 | AES-128 | RustCrypto |
| cfb8 | 0.9.1 | CFB8 mode (key = IV = shared secret) | RustCrypto |
| rsa | 0.9.10 | RSA-1024 key pair, PKCS#1 v1.5 decrypt | RustCrypto. Its re-exported `rand_core::OsRng` replaces the `rand` crate. |
| sha1 | 0.11.0 | Server hash, jar verification | RustCrypto |
| flate2 | 1.1.10 (`zlib-rs`) | Packet compression, Anvil zlib | Pure-Rust zlib-rs backend, no C toolchain |
| reqwest | 0.13.5 (`default-features = false`, `rustls`, `json`) | Session server (`hasJoined`), later skins | Configurable base URL, which doubles as the test mock |
| serde / serde_json | 1.0.229 / 1.0.154 (`preserve_order`, `arbitrary_precision`) | Reports, extractor output, status JSON, auth replies, component JSON | `preserve_order` keeps JSON object order, which parity needs; `arbitrary_precision` keeps a number's decimal text, which `JsonOps` narrows via `BigDecimal` and Gson prints verbatim |
| stacker | 0.1.25 | Recursive component codec (`lux-core` `chat::serial`) | Grows the stack on demand, so nesting is bounded only by the input limits (NBT depth 512), as in vanilla; a fixed depth cap would reject legal input |
| uuid | 1.29.0 (`v4`) | UUID type, session ids | Standard |
| md-5 | 0.11.0 | Offline UUID: `Builder::from_md5_bytes(md5("OfflinePlayer:"+name))` | Java `nameUUIDFromBytes` is namespace-less MD5; `uuid`'s v3 prepends a namespace, so it cannot produce vanilla ids |
| indexmap | 2.14.2 | `LinkedHashMap`/`LinkedHashSet` ports (`shift_remove`) | Insertion order |
| tracing / tracing-subscriber | 0.1.44 / 0.3.23 | Logs | Standard |
| thiserror / anyhow | 2.0.21 / 1.0.104 | Library errors / binary and test errors | Standard |
| clap | 4.6.7 | `luxd`, `lux-bot`, `xtask` CLIs | Standard |
| mimalloc | 0.1.52 | Global allocator in `luxd` | Fragmentation under chunk churn |
| base64 | 0.23.1 | Status favicon, skin textures | Standard |
| syn / quote / proc-macro2 | 3.0.9 / 1.0.47 / 1.0.107 | `lux-protocol-derive` | Standard |
| proptest | 1.12.0 | Codec and jcompat properties | |
| insta | 1.49.0 | Snapshot tests of generated tables and normalised transcripts | |
| libfuzzer-sys | 0.4.13 (tool: cargo-fuzz 0.13.2) | `fuzz/` | |

**Added later, at their milestones:**

| Crate | Version | Milestone | Use |
|---|---|---|---|
| lz4_flex | 0.14.0 | M3 | Anvil LZ4 chunks |
| criterion | 0.8.2 | M3 | Benches |
| tokio-tungstenite | 0.30.0 | M13 | `server/jsonrpc` WebSocket management protocol |
| wasmtime | 50.0.0 | Layer: plugins | WIT plugins |
| wgpu | 30.0.1 | Client C2 | Renderer |
| glam | 0.34.1 | Client C2 | **Client only** |

**Deliberately not used:**

| Crate | Reason |
|---|---|
| hashbrown | std `HashMap` suffices where order is irrelevant. Where order matters, `lux-jcompat` maps are required anyway. |
| slab | Entities live in jcompat id-keyed maps that reproduce fastutil order |
| crossbeam-channel | std `mpsc` + tokio `mpsc` |
| arc-swap | `RwLock<Arc<T>>` is enough for status and config snapshots |
| tokio-util codec | Our framing is sans-IO in `lux-protocol`, so the client, fuzzers and tests reuse it |
| rand | `rsa`'s `OsRng`. Game randomness is `lux-jcompat::random`, never `rand`. |
| num-bigint | Java's signed-hex SHA-1 is ~15 hand-written lines |
| libdeflater | zlib-rs is fast enough and has no C |
| glam on the server | SIMD and FMA change float operation order versus JOML, which breaks parity. The JOML operations vanilla uses are ported scalar-only into `lux-core::math`. |
| bevy_ecs / hecs / specs | See §6 |

---

## 5. Threading and multi-core tick model

### 5.1 Four-layer multi-core architecture

Instead of bottlenecking an entire server on one CPU core, Luxury Core distributes work across all available cores with **ownership-based isolation** (zero `unsafe`, zero global `Mutex<World>` during ticks):

| Pool / Component | Implementation | Owns / runs |
|---|---|---|
| **Tokio multi-thread IO pool** | `tokio` runtime (`max(2, cpus/4)` workers) | TCP accept, per-connection reader & writer tasks, framing, AES-128/CFB8, legacy `0xFE` ping, handshake, status (`RwLock<Arc<StatusSnapshot>>`), login + RSA-1024 + async `hasJoined`, configuration (using startup pre-encoded shared `Arc<PreparedFrame>` registry/tag caches), and off-tick play packets (`keep_alive`, `ping_request`, `client_information`, `chat_ack`, `custom_payload`, `cookie_response`). |
| **Multi-core region tick pool (`RegionScheduler`)** | Dedicated `std::thread` workers (`lux-tick-n`, `max(2, cpus - io_workers)`, stack ≥ 8 MiB) | Spatial **Regions** (`RegionGrid`, default `region_shift = 4` ⇒ 16×16 chunks per region) and world/minigame instances. Workers pop due `Box<RegionWorld>` instances, tick with exclusive `&mut` ownership (no locks held during tick!), and exchange cross-region player handoffs and broadcasts via per-region lock-free/fine-grained mailboxes and sharded spatial indices. |
| **Parallel compute pool (`ComputePool`)** | Dedicated `std::thread` CPU worker pool (`lux-compute-n`) | Parallel chunk generation (`FlatLevelSource`, later noise/worldgen), off-tick `LevelChunkWithLight` wire serialization + zlib-rs pre-compression (`PreparedFrame::frame_for`), parallel startup pack loading, and (M3+) `ThreadedLevelLightEngine` + Anvil region compression/IO. |
| **Global coordinator (`ServerState` / `GlobalCoordinator`)** | Sharded & atomic shared state | Global `AtomicI32` entity IDs, `PlayerList` metadata & tab list (`ADD_PLAYER`, latency updates), `WorldClock` sync, Brigadier command dispatch, cross-region `RegionRouter` with connection epoch tokens, and lock-free `StatusSnapshot` rebuilds. |

**Dual scheduler mode (`ThreadingMode`):**
- `ThreadingMode::Regional` (**default**): Regions within each `ServerLevel` and independent instances tick concurrently across all worker cores at 20 TPS.
- `ThreadingMode::Sequential`: Single deterministic tick loop for strict vanilla global-order `golden_vs_vanilla` differential tests.

### 5.2 Region tick lifecycle & main loop (`lux-server::main_loop`)

```
Coordinator (20 TPS cadence):
    drain global server.execute() tasks
    tick global clocks & PlayerList latency/status rebuild (every 20 / 100 / 600 ticks)
    dispatch due Regions to RegionScheduler worker pool (or tick sequentially in Sequential mode)
    tick network connections (`net.tick_connections`)

RegionWorker (on each core in parallel):
    pop due Box<RegionWorld> (exclusive ownership, no world locks)
    1. drain RegionInbox (routed player packets + incoming cross-region player handoffs)
    2. tick entities in RegionWorld (preserving EntityTickList order locally)
    3. update ChunkTrackingView & submit missing chunks to ComputePool (parallel chunk gen + deflate)
    4. drain ready pre-compressed chunks into PlayerChunkSender batches (suspend/resume flush per conn)
    5. update sharded EntityDirectory & broadcast movement/swings/bundles to nearby viewers
    6. migrate any player whose chunk crossed region borders to target RegionInbox + rebind ConnRoute
    return RegionWorld with next_tick += 50 ms
```

`tick_server` in `Sequential` mode preserves vanilla's exact tick ordering (pause when empty, `tickCount++`, tick rate manager, `tick_children`, status refresh every 5 s, autosave, tick-time ring) and preserves the **Double-tick trap** (`ServerPlayer::tick` in entity loop + `ServerPlayer::do_tick` in connection tick).

### 5.3 The IO/game seam (inversion traits in `lux-game`)

`lux-game` must not depend on tokio. It defines the seam, and `lux-server` implements it:

```rust
// lux-game::server::network::connection
pub trait Connection: Send + Sync {
    fn send(&self, frame: PreparedFrame);                 // never blocks
    fn setup_inbound_protocol(&self, p: ConnectionProtocol);
    fn setup_outbound_protocol(&self, p: ConnectionProtocol);
    fn disconnect(&self, reason: Component);
    fn is_connected(&self) -> bool;
    fn remote_address(&self) -> SocketAddr;
    fn suspend_flushing(&self);
    fn resume_flushing(&self);
}
pub type ConnRef = Arc<dyn Connection>;

pub trait NetworkTick {
    /// port: ServerConnectionListener#tick (called from MinecraftServer#tickChildren)
    fn tick_connections(&mut self, server: &mut MinecraftServer);
}
```

`ServerPlayer` and `PlayerList` both hold `ConnRef`, so broadcasting never needs a player borrowed. Vanilla calls `connection.send` from game code in 115 places, and ~12 other connection methods, and every one maps to `&self` here.

### 5.4 Outbound path

- `PreparedFrame::new(&packet)` encodes **once**. It caches the uncompressed body and, lazily, the compressed frame per threshold. Broadcast to N players costs one encode and at most one deflate.
- Encryption is per connection, on its IO task.
- Flush suspension batches a whole tick's output per connection into one write.
- Pending outbound bytes are capped at 64 MiB; going over disconnects the client with the timeout reason. *Deviation:* vanilla has no cap, so this only affects clients that would have OOMed the JVM.

### 5.5 Inbound path

- The IO task decodes a frame into a typed packet for the current inbound protocol.
- The packet's thread affinity is a generated table taken from which handlers call `PacketUtils.ensureRunningOnSameThread`. Main-thread packets go to the `PacketProcessor` FIFO; netty-thread packets are handled on the IO task.
- After a **terminal packet**, the IO task stops decoding until the listener calls `setup_inbound_protocol`. Terminal packets: `intention`, `login_finished`, `login_acknowledged`, `finish_configuration` (both directions), `start_configuration`, `configuration_acknowledged`. This is exactly vanilla. `resource_pack` is not terminal; only its action is (`ResourcePackAction::is_terminal`, everything but `ACCEPTED`/`DOWNLOADED`), and that just finishes the configuration task.
- Unknown play packets decode to `Unhandled { id, body }` until their milestone, and are logged once per id.

---

## 6. Object model: vanilla-like objects, not ECS

**Decision: no ECS.**

**Parity is about order.** Vanilla iterates entities in `EntityTickList` order (`Int2ObjectLinkedOpenHashMap`), tracks them in `ChunkMap.entityMap` order (`Int2ObjectOpenHashMap`, by id), and lets each entity mutate neighbours mid-tick. ECS schedulers own iteration order and forbid exactly those re-entrant mutations. A port onto an ECS would need a second translation layer on every one of ~727 entity classes, and that layer is where parity dies.

**Inheritance is deep and virtual.** `Entity` (4350 lines) ⊂ `LivingEntity` (4177) ⊂ `Mob` ⊂ … and `Player` (2050) ⊂ `ServerPlayer` (2407). Its overrides call `super`. A trait object models this directly:

```rust
// lux-game::world::entity::entity
pub struct Entity { pub id: i32, pub uuid: Uuid, pub pos: Vec3, /* … vanilla fields, vanilla names … */ }

pub trait EntityImpl: Any {
    fn base(&self) -> &Entity;
    fn base_mut(&mut self) -> &mut Entity;
    // Java virtuals → trait methods with defaults that call the "super" free fn
    fn tick(&mut self, cx: &mut LevelCursor) { entity::tick(self, cx) }
    fn as_living(&self) -> Option<&LivingEntity> { None }      // replaces instanceof
    fn as_living_mut(&mut self) -> Option<&mut LivingEntity> { None }
    fn as_player(&self) -> Option<&Player> { None }
    /* … */
}
// `super.tick()` inside LivingEntity's override → `entity::tick(self, cx)`
```

- **Class levels compose by embedding.** `LivingEntity { entity: Entity, … }`, `Player { living: LivingEntity, … }`, `ServerPlayer { player: Player, connection: ServerGamePacketListener, … }`.
- **Storage.** `Box<dyn EntityImpl>` in `lux-jcompat` id-keyed maps whose iteration order equals fastutil's.
- **Re-entrancy.** While an entity ticks, it is *taken out of its slot*. A `LevelCursor { current, level }` hands queries back that entity at its original slot position, so "all entities in AABB" returns the same set in the same order vanilla would.
- **Blocks and items.** `&'static dyn BlockBehaviour` / `&'static dyn ItemBehaviour` tables indexed by id. A `BlockState` is a `u16` state id (35 723 states in 26.3); properties come from generated tables.
- **Block entities** use the same trait pattern. The ticker list keeps insertion order.
- **Free functions over `&mut` triples.** Packet handlers are `fn handle_x(player: &mut ServerPlayer, level: &mut ServerLevel, state: &mut ServerState, p: X)`. This is how a single Java `this` that reaches the whole server via `getServer()` (50 world files do) is split without `RefCell` soup.
- **`MinecraftServer { levels: Vec<ServerLevel>, state: ServerState }`.** `ServerState` holds the player list, tick count, tick rate manager, registries, commands, configuring listeners, task queue and status cache. Everything a level needs from "the server" comes from `&mut ServerState`, borrowed disjointly from `levels`.

Data components on `ItemStack` are a typed map keyed by component type id (`lux-core`). Behaviour that reads them lives in `lux-game`.

---

## 7. Porting conventions

### 7.1 One class, one module

`net/minecraft/server/level/ChunkMap.java` → `crates/lux-game/src/server/level/chunk_map.rs`. The package path is mirrored below the crate that owns the subsystem. Inner classes become items in the same module, or a submodule if large. Vanilla names are kept: fields, methods, constants, and argument order.

### 7.2 Anchors and drift check

```rust
//! port: net.minecraft.server.level.ChunkMap @26.3 h=3f9a1c02

// port: net.minecraft.server.level.ChunkMap#tick h=a17e44b9
pub fn tick(&mut self, /* … */) { … }

// port: net.minecraft.server.level.ChunkMap#move h=0c55d1e3
// deviation: seenBy is an IndexSet (insertion order); vanilla's identity set order is unspecified, normaliser sorts.
```

- `h=` is the first 8 hex digits of SHA-256 over the **normalised decompiled body**: whitespace collapsed, comments removed, and vineflower-renamed locals (`var1…`) canonicalised (`xtask java_norm`).
- `xtask port-check` recomputes every anchored hash against the current reference tree. A mismatch fails CI with the class, method, old/new hash, and a unified diff of the *Java* body, shown on the terminal and never written to the repo.
- `todo_port!("Class#method")` panics with the anchor and is counted by `port-check` (ported / todo / unanchored per package).
- `// deviation: <reason>` marks every intentional difference. `xtask port-check --deviations` lists them, and each needs a test or a stated reason.
- `// hook: <name>` marks policy points (§12).

### 7.3 Java semantics (`lux-jcompat`)

| Java thing | Rust | Rule |
|---|---|---|
| `String.hashCode`, `Object.hashCode` for records | `JavaHash` trait | Over UTF-16 code units, with wrapping `i32` |
| `HashMap`/`HashSet` | `JavaHashMap`/`JavaHashSet` | Same bucket count, resize, treeify threshold and iteration order. Required: `CompoundTag` is HashMap-backed, so NBT bytes depend on it. |
| fastutil `Int2ObjectOpenHashMap`, `Long2ObjectOpenHashMap`, `Object2BooleanOpenHashMap`, linked variants | `IntOpenHashMap`, `LongOpenHashMap`, `ObjOpenHashMap`, `Linked*` | Same `HashCommon.mix`, linear probe, backward-shift remove, load factor and iteration order |
| `LinkedHashMap` | `IndexMap` + `shift_remove` | Never `swap_remove` |
| `ArrayList` | `Vec` | `remove(i)` shifts |
| `Mth` | `mth` | `floor`, `wrapDegrees`, `packDegrees`, the 65 536-entry sin table, `fastInvSqrt`, … bit-exact |
| `Math`/`StrictMath` | `mth::strict` (fdlibm port, M3) | Pinned by JVM-generated vectors |
| `float`/`double` | `f32`/`f64` | No `mul_add`, no fast-math, no reassociation |
| `RandomSource` | `random` | `LegacyRandomSource`, `Xoroshiro128PlusPlus`, `RandomSupport` seed uniquifier, bit-exact `nextGaussian` |
| `String.length()` | `string::utf16_len` | Every vanilla length cap is in UTF-16 units |

`clippy.toml` `disallowed-methods` forbids, in `lux-game`/`lux-worldgen`: iterating std `HashMap`/`HashSet`, `f32::mul_add`/`f64::mul_add`, and std `sin`/`cos`/`atan2`/`exp`/`ln`/`pow` (use `mth`).

NBT strings are `jcompat::JavaString`, so Modified UTF-8 with an unpaired surrogate round-trips exactly, as in Java.

### 7.4 What is never committed

- Java source text, including as comments.
- Vanilla data files or registry contents.
- Golden transcripts recorded against the vanilla jar.

The committed generated code in `lux-data` is ids, names and numbers derived from `--reports` and the extractor. These are facts about the protocol, not expressive text.

---

## 8. Data-driven pipeline and version updates

### 8.1 Install time

```
luxd install --jar <path/to/server-26.3.jar>
  1. SHA-1 of the jar == lux_data::version::SERVER_JAR_SHA1, else refuse
  2. open the bundled inner jar (META-INF/versions/26.3/server-26.3.jar)
  3. extract data/minecraft/** to <server>/vanilla/26.3/
     (recipes 2044, advancements 1882, structure templates 1511 .nbt, loot tables 1476,
      worldgen 1234, tags 926, villager trades 472, built-in datapacks 132, trade sets 83)
  4. write <server>/vanilla/26.3/.lux-installed (sha1, timestamp)
```

### 8.2 Runtime

- A ported `PackRepository` presents `vanilla` (from the extracted dir), the built-in feature packs, and `world/datapacks/*`.
- `RegistryDataLoader` loads all dynamic registries through `lux-codec`. In M1, only the subset that configuration needs is loaded, and it is loaded by name.
- Configuration offers the known pack `minecraft:core 26.3`. If the client has it, `registry_data` entries are **id-only**; full NBT is sent only for entries that come from non-known packs, as vanilla does.
- The 32 synchronized registries are sent in the extractor-recorded order (`lux-data::gen::synced_registries`).
- `/reload` re-runs the pipeline (M2).

### 8.3 Version-update pipeline (`next` branch)

```
xtask fetch <ver>        download server jar (+ client jar for the client track), verify the manifest SHA-1
xtask extract <ver>      vineflower decompile → mc-reference/<ver>/src; java -DbundlerMainClass=net.minecraft.data.Main --reports --server;
                         run tools/extractor
xtask diff <old> <new>   1) reports diff (packets, registries, blocks, states)
                         2) per-method normalised-hash diff ∩ Rust anchors → docs/PORT-CHECKLIST.md
                            (stale anchors, new classes, deleted classes, packet id shifts)
xtask codegen            regenerate lux-data (and the packet id tables)
port                     work the checklist; port-check fails until every anchor is updated or marked todo
xtask golden --record    re-record goldens against the new jar (local, LUX_VANILLA_DIR)
merge                    when unit + difftests + port-check are green
```

Each bump adds that version's new datafixes to `lux-datafix` (after M12).

---

## 9. Testing

Tests are mandatory for every behaviour change. Layers, from cheapest up:

1. **Unit + property tests.** `lux-jcompat` checked against JVM-generated vectors (hash codes, map iteration orders, RNG streams, `Mth`, fdlibm). Codec round-trips with proptest.
2. **Codec coverage.**
   - Every packet type round-trips.
   - All 1511 `.nbt` files in the jar round-trip byte-exactly (jar-gated).
   - Every data pack file parses through `lux-codec` (M2, jar-gated).
3. **In-process integration (no jar).** `lux-testkit` starts `lux-server` on an ephemeral port with the mock session server, then drives N `lux-client` bots through scenarios. This always runs in CI.
4. **Differential tests (jar-gated: `--features vanilla-diff` + `LUX_VANILLA_DIR`).**
   - **How.** `lux-testkit::vanilla` launches the real `server-26.3.jar` (bundled JDK 25) with fixed `server.properties` (`online-mode=false`, flat world, fixed seed, `spawn-radius=0`). The same bot scenario runs against vanilla and against Luxury.
   - **Recording.** Transcripts of every packet in both directions are recorded and normalised. The normaliser masks entity ids, UUIDs, timestamps, keepalive challenges and session ids, sorts the identity-set-ordered sequences (`seenBy` broadcasts), and canonicalises floats only where vanilla is itself nondeterministic.
   - **Byte-equal subsystems:** login, `registry_data`, `update_tags`, `commands`, chunk sections, light arrays (M3+). Compared on **decompressed** payloads: zlib-rs and Java's zlib produce different deflate bytes for the same input.
   - **Behavioural difftests per subsystem.**
     - Freeze and step time with `/tick freeze` and `/tick step N`.
     - Probe with `/data get`, `/execute if block`, saved chunk NBT and the `level.dat` diff.
     - Worldgen: per-chunk hashes over N seeds × 3 dimensions.
     - Mobs: deterministic AI traces with a fixed seed and frozen spawning.
   - **Storage.** Goldens live under `LUX_VANILLA_DIR/goldens/`, are **never committed**, and are re-recorded by `xtask golden --record`.
   - **Where.** These run on a self-hosted runner that has the jar.
5. **Gametest harness (M7+).** Vanilla's `gametest` framework is ported test-only, so structure-based tests can run against both servers.
6. **Fuzzing.** `fuzz/` targets: frame decoder, every-state packet decode, network NBT, SNBT, command parser.
7. **Live client checklist.** `docs/LIVE-CHECKLIST.md` lists, per milestone, what a human checks with the real 26.3 client. It is run before a milestone closes.

---

## 10. M1 module contracts

### 10.1 Definition of done

A vanilla 26.3 client can:

1. see the server in the list, with MOTD, players, favicon and version (also the legacy `0xFE` ping, v0/v1/1.6, when `enable-status`; protocol 01 §6);
2. log in **offline**, and **online** with encryption, Mojang `hasJoined` and skins;
3. use compression (threshold 256). Login order (01 §3.4, §4.2, §10): `hello` → encryption on `key`, before `hasJoined` → `login_compression` only if threshold ≥ 0, written uncompressed, then compression on in both directions → `login_finished` (the first compressed packet) → `login_acknowledged`. Intent `3` (transfer) is refused with `transfers_disabled` unless `accepts-transfers`; a wrong protocol version gets `outdated_client`/`incompatible`;
4. complete configuration (02 §3): brand → `update_enabled_features` → `select_known_packs` → 32 `registry_data` in extractor order → `update_tags` → prepare spawn (radius 3, polled every tick) → `finish_configuration`. Keepalive runs in configuration too; `client_information`, brand and keepalive are accepted at any point in configuration and play;
5. spawn in a flat world, getting the join packets in 03 §4 order, with chunks streamed by view distance through `PlayerChunkSender` (9.0 chunks/tick, clamped [0.01, 64], ≤10 unacked batches; `chunk_batch_received` updates the rate). Teleport confirm per 03 §10: ids pre-incremented from 1, resent after 20 ticks, rotation-only while awaiting, a stale id is ignored. The `player_loaded` gate per 03 §17.1: movement, `player_action`, `player_command` and `player_input` are ignored until it arrives or 60 ticks pass. A second position packet within one client tick (between `client_tick_end`s) disconnects;
6. see other players: tab list, skins, movement, head rotation, swing. Entity pairing (`add_entity`, `set_entity_data`, `update_attributes`, `set_equipment`, …) is sent inside `bundle_delimiter` bundles (05 §2.13);
7. use chat (unsigned, see below) and the commands `help`, `list`, `say`, `me`, `msg`, `kick`, `stop`, `gamemode`, `tp`. Selectors without `[options]`.
8. stay within `rate-limit` (default 0 = off; kick `disconnect.exceeded_packet_rate`, 01 §9.5);
9. keep alive (15 000 ms; a still-pending challenge when the next is due is a timeout kick; `latency = (latency*3 + rtt)/4`) and disconnect cleanly.

The headless `lux-client` does all of the above (behaviour list in §10.4), and every item has an in-process test and a golden difftest.

### 10.2 M1 deviations (each marked in code)

| Area | Deviation | Removed in |
|---|---|---|
| Light | Flat skylight 15, block light 0, computed per section and sent as full arrays. Not the light engine. | M3 |
| Chat | `enforces_secure_chat = false`; `chat_session_update` is accepted and ignored (the public key stays raw DER, so a malformed key does not kick at decode); `player_chat` is sent unsigned. **Offline this is vanilla behaviour.** Online, vanilla validates the session and relays signed chat, so online is a deviation; online difftests do not send a chat session. Vanilla's validation is kept from M1: illegal characters kick, the 200-tick spam counter, `chat_ack`/last-seen checks (05 §3.4). | M13 |
| Component serial | Hand-written `Component` JSON/NBT serial in `lux-core::chat::serial`, pinned by goldens | M2 (`lux-codec`) |
| Movement | No "moved wrongly" re-simulation (03 §17.2); NaN/range, "moved too quickly", teleport-pending and flying kick are kept | M5 |
| Worlds | Not saved (flat, in memory) | M3 |
| Recipes / recipe book | Empty `update_recipes`, empty book | M8 |
| Unhandled play packets | Decoded as `Unhandled { id, body }` and ignored | Their milestone |
| Item data components on the wire | `lux-protocol` decodes only the simple component values (numbers, flags, unit markers, names/lore, identifiers, rarity and dye colors); any other component type fails with `DecodeError::Invalid`. Stacks are not sanitized against item prototypes | Items/inventory milestone |
| Decode error text | `DecodeError`/`EncodeError` carry fixed messages, not Java exception texts, so an `Internal Exception: …` kick reason differs in the detail text. The kick itself and its timing match | Not planned (diagnostic text only) |

### 10.3 M1 file tree

```
Cargo.toml                       workspace, [workspace.dependencies] pinned
Cargo.lock
rust-toolchain.toml              1.99.0
clippy.toml                      disallowed-methods (§7.3)
.cargo/config.toml               alias xtask = "run -p xtask --"
crates/
  lux-jcompat/src/
    lib.rs  java_hash.rs  java_util.rs  fastutil.rs  mth.rs  random.rs  string.rs
  lux-nbt/src/
    lib.rs  tag.rs  io.rs  accounter.rs  mutf8.rs
  lux-data/src/
    lib.rs
    gen/ version.rs  packets.rs  builtin_registries.rs  blocks.rs  synced_registries.rs  entity_data.rs
  lux-core/src/
    lib.rs  identifier.rs  pos.rs  phys.rs  game_profile.rs  game_type.rs  uuid_util.rs
    chat/ component.rs  style.rs  serial.rs
    item/ item_stack.rs  data_component_patch.rs
    chunk/ paletted_container.rs  palette.rs  bit_storage.rs
  lux-protocol-derive/src/
    lib.rs
  lux-protocol/src/
    lib.rs  frame.rs  compression.rs  crypto.rs  state.rs
    codec/ mod.rs  primitives.rs  nbt.rs  bitset.rs
    packets/ handshake.rs  status.rs  login.rs  common.rs  configuration.rs
             play/ mod.rs  clientbound.rs  serverbound.rs
    types/ chunk_data.rs  light_data.rs  player_info.rs  command_node.rs
  lux-brigadier/src/
    lib.rs  command_dispatcher.rs  string_reader.rs  tree/  arguments/  context/  suggestion/  exceptions/
  lux-game/src/
    lib.rs
    server/
      minecraft_server.rs  server_tick_rate_manager.rs
      players/ player_list.rs
      level/ server_level.rs  server_chunk_cache.rs  chunk_map.rs  chunk_tracking_view.rs
             server_entity.rs  server_player.rs  player_map.rs
      network/ connection.rs  server_common_packet_listener_impl.rs
               server_configuration_packet_listener_impl.rs  server_game_packet_listener_impl.rs
               player_chunk_sender.rs
               config/ synchronize_registries_task.rs  prepare_spawn_task.rs  join_world_task.rs
      commands/ help_command.rs  list_players_command.rs  say_command.rs  emote_commands.rs  msg_command.rs
                kick_command.rs  stop_command.rs  game_mode_command.rs  teleport_command.rs
      packs/ vanilla_pack.rs  registry_names.rs  tags.rs
    world/
      entity/ entity.rs  living_entity.rs  player/player.rs
      level/ entity/entity_tick_list.rs
             chunk/ level_chunk.rs  level_chunk_section.rs
             levelgen/ flat_level_source.rs  heightmap.rs  flat/
             border/ world_border.rs
      clock/
    commands/ commands.rs  command_source_stack.rs
              arguments/ entity_argument.rs  game_mode_argument.rs  message_argument.rs
                         selector/ entity_selector_parser.rs
  lux-server/src/
    lib.rs  main_loop.rs  console.rs  install.rs
    dedicated/ dedicated_server.rs  dedicated_server_properties.rs
    network/ server_connection_listener.rs  connection.rs  packet_processor.rs
             server_handshake_packet_listener_impl.rs  server_status_packet_listener_impl.rs
             server_login_packet_listener_impl.rs
    authlib/ yggdrasil.rs
  luxd/src/main.rs
  lux-client/src/
    lib.rs  connection.rs  behaviour.rs  world.rs
    bin/lux-bot.rs
  lux-testkit/src/
    lib.rs  vanilla.rs  golden.rs  normalize.rs  scenario.rs  mock_session.rs
  lux-testkit/tests/
    m1_status.rs  m1_login_offline.rs  m1_login_online.rs  m1_config.rs  m1_spawn_chunks.rs
    m1_players.rs  m1_chat_commands.rs  m1_keepalive.rs  golden_vs_vanilla.rs
xtask/src/
  main.rs  fetch.rs  extract.rs  codegen.rs  diff.rs  port_check.rs  java_norm.rs
tools/extractor/Extractor.java
fuzz/fuzz_targets/ frame.rs  packets.rs  nbt.rs
docs/ ARCHITECTURE.md  ROADMAP.md  LIVE-CHECKLIST.md  protocol/
```

### 10.4 Key signatures

**lux-jcompat**
```rust
pub trait JavaHash { fn java_hash(&self) -> i32; }
pub struct JavaHashMap<K: JavaHash + Eq, V> { /* table: Vec<Option<Box<Node<K,V>>>>, size, threshold */ }
impl<K: JavaHash + Eq, V> JavaHashMap<K, V> {
    pub fn insert(&mut self, k: K, v: V) -> Option<V>;
    pub fn get(&self, k: &K) -> Option<&V>;
    pub fn remove(&mut self, k: &K) -> Option<V>;
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)>;   // Java HashMap order
}
pub struct IntOpenHashMap<V> { /* keys: Vec<i32>, values: Vec<Option<V>>, contains_null_key, mask, … */ }
pub mod mth { pub fn floor(x: f64) -> i32; pub fn wrap_degrees(d: f32) -> f32; pub fn pack_degrees(d: f32) -> u8; pub fn sin(x: f32) -> f32; }
pub mod random { pub struct LegacyRandomSource { seed: i64 } pub trait RandomSource { fn next_int(&mut self) -> i32; fn next_int_bounded(&mut self, b: i32) -> i32; fn next_double(&mut self) -> f64; /* … */ } }
```

**lux-nbt**
```rust
pub enum Tag { End, Byte(i8), Short(i16), Int(i32), Long(i64), Float(f32), Double(f64),
               ByteArray(Vec<i8>), String(String), List(ListTag), Compound(CompoundTag),
               IntArray(Vec<i32>), LongArray(Vec<i64>) }
pub struct CompoundTag(JavaHashMap<String, Tag>);
pub struct NbtAccounter { quota: u64, used: u64, depth: u32, max_depth: u32 }
pub fn write_network(tag: &Tag, out: &mut Vec<u8>);                     // nameless root
pub fn read_network(r: &mut &[u8], acc: &mut NbtAccounter) -> Result<Tag, NbtError>;
```

**lux-protocol**
```rust
pub trait Encode { fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError>; }   // EncodeError = vanilla EncoderException
pub trait Decode: Sized { fn decode(r: &mut &[u8]) -> Result<Self, DecodeError>; }
#[derive(Debug, thiserror::Error)]
pub enum DecodeError { Eof, VarIntTooLong, TooLarge { what: &'static str, len: usize }, BadUtf8,
                       BadEnum(i32), Trailing(usize), Nbt(NbtError), Invalid(&'static str) }
pub trait Packet: Encode + Decode {
    const ID: i32; const NAME: &'static str;
    const PROTOCOL: ConnectionProtocol; const FLOW: PacketFlow;
    fn is_terminal(&self) -> bool { false }
    fn is_skippable(&self) -> bool { false }   // encode error drops the packet instead of disconnecting
}
pub enum ConnectionProtocol { Handshaking, Status, Login, Configuration, Play }
pub enum PacketFlow { Serverbound, Clientbound }

pub struct FrameReader { /* buf, cipher: Option<Cfb8Dec>, threshold: Option<u32> */ }
impl FrameReader {
    pub fn push(&mut self, data: &[u8]);                       // decrypts in place
    pub fn next(&mut self) -> Result<Option<Bytes>, FrameError>; // ≤3-byte VarInt length, 2 MiB/8 MiB caps,
                                                                 // rejects compressed packets below the threshold
    pub fn enable_encryption(&mut self, secret: &[u8; 16]);
    pub fn set_compression(&mut self, threshold: Option<u32>);
}
pub struct PreparedFrame { body: Bytes, compressed: OnceLock<(u32, Bytes)> }
impl PreparedFrame { pub fn new<P: Packet>(p: &P) -> Self; pub fn frame_for(&self, threshold: Option<u32>) -> Bytes; }
pub struct FrameWriter { /* cipher: Option<Cfb8Enc>, threshold */ }
impl FrameWriter { pub fn write<P: Packet>(&mut self, p: &P, out: &mut BytesMut); pub fn write_prepared(&mut self, f: &PreparedFrame, out: &mut BytesMut); }

pub struct ServerKeyPair { /* RsaPrivateKey, der: Vec<u8> */ }
impl ServerKeyPair { pub fn generate() -> Self; pub fn public_der(&self) -> &[u8]; pub fn decrypt(&self, data: &[u8]) -> Result<Vec<u8>, CryptoError>; }
pub fn server_hash(server_id: &str, secret: &[u8], public_der: &[u8]) -> String; // Java signed-hex SHA-1
```

**lux-game**
```rust
pub struct MinecraftServer { pub levels: Vec<ServerLevel>, pub state: ServerState }
impl MinecraftServer {
    // port: MinecraftServer#tickServer
    pub fn tick_server(&mut self, net: &mut dyn NetworkTick, have_time: &dyn Fn() -> bool);
    // port: MinecraftServer#execute (task queue, drained between ticks)
    pub fn execute(&self, task: Box<dyn FnOnce(&mut MinecraftServer) + Send>);
}
pub struct PlayerList { players: Vec<PlayerRef>, by_uuid: HashMap<Uuid, PlayerRef>, /* view distance, max players … */ }
// port: PlayerList#placeNewPlayer — join order per docs/protocol/03 §4.
// Free fn: PlayerList lives in server.state, so a `&mut self` method could not also take `&mut MinecraftServer`.
pub fn place_new_player(server: &mut MinecraftServer, conn: ConnRef, profile: GameProfile, cookie: CommonListenerCookie);
impl PlayerList { pub fn broadcast_all(&self, frame: &PreparedFrame); }
pub struct ChunkMap { entity_map: IntOpenHashMap<TrackedEntity>, player_map: PlayerMap, /* … */ }
pub struct TrackedEntity { server_entity: ServerEntity, range: i32, last_section_pos: SectionPos, seen_by: IndexSet<ConnId> }
pub struct PlayerChunkSender { desired_chunks_per_tick: f32, batch_quota: f32, unacknowledged_batches: i32, max_unacknowledged_batches: i32 }
// The sender lives in player.connection, so send_next_chunks is a free fn that splits the borrow itself.
pub fn send_next_chunks(player: &mut ServerPlayer, level: &ServerLevel);
impl PlayerChunkSender { pub fn on_chunk_batch_received_by_client(&mut self, desired: f32); }
pub struct PalettedContainer<T> {   // lux-core::chunk /* data: Data<T> (strategy, palette, BitStorage) */ }
impl<T: Copy + Eq> PalettedContainer<T> { pub fn get(&self, x: u32, y: u32, z: u32) -> T; pub fn set(&mut self, x: u32, y: u32, z: u32, v: T) -> T; pub fn write(&self, w: &mut BytesMut); }
impl FlatLevelSource { pub fn fill_from_noise(&self, chunk: &mut LevelChunk); }
pub fn handle_chat(player: &mut ServerPlayer, level: &mut ServerLevel, state: &mut ServerState, p: ServerboundChatPacket);
pub fn handle_punch(player: &mut ServerPlayer, level: &mut ServerLevel, state: &mut ServerState, p: ServerboundPunchPacket); // swing
```

**lux-server**
```rust
pub enum OutMsg { Frame(PreparedFrame), Flush, SetOutbound(ConnectionProtocol), SetInbound(ConnectionProtocol),
                  EnableCompression(u32), EnableEncryption([u8; 16]), Close(Component) }
// Applied strictly in queue order by the IO task: `Frame(login_compression)` is written uncompressed, then
// `EnableCompression` switches both directions (vanilla's send-completion `setupCompression`), so `login_finished`
// is the first compressed frame. Encryption is enabled in the key handler, before the `hasJoined` call.
// `Close` flushes queued frames first (vanilla's disconnect packet + close-on-complete).
pub enum Inbound { Status(status::Serverbound), Login(login::Serverbound), Configuration(configuration::Serverbound), Play(play::Serverbound), Disconnected(Component) }
pub struct IoConnection { tx: mpsc::UnboundedSender<OutMsg>, state: Arc<ConnShared> }   // impl lux_game::Connection
pub struct PacketProcessor { queue: Mutex<VecDeque<(ConnId, Inbound)>> }
impl PacketProcessor { pub fn process_queued_packets(&self, server: &mut MinecraftServer); }
pub struct Yggdrasil { http: reqwest::Client, base_url: Url }
impl Yggdrasil { pub async fn has_joined(&self, name: &str, server_hash: &str, ip: Option<IpAddr>) -> Result<Option<GameProfile>, AuthError>; }
pub fn run_server(props: DedicatedServerProperties) -> anyhow::Result<()>;
```

**lux-client**
```rust
pub enum Auth { Offline, Online { access_token: String, uuid: Uuid } }
pub struct BotConfig { pub addr: SocketAddr, pub name: String, pub auth: Auth, pub view_distance: u8, pub behaviour: Behaviour }
pub struct Bot { /* conn, world: ClientWorld, transcript: Vec<TranscriptEntry> */ }
impl Bot {
    pub async fn status(addr: SocketAddr) -> anyhow::Result<StatusResponse>;
    pub async fn join(cfg: BotConfig) -> anyhow::Result<Bot>;     // through configuration into play
    pub async fn send<P: Packet>(&mut self, p: P) -> anyhow::Result<()>;
    pub async fn next(&mut self) -> anyhow::Result<play::Clientbound>;
    pub async fn wait_for<T>(&mut self, timeout: Duration, f: impl FnMut(&play::Clientbound) -> Option<T>) -> anyhow::Result<T>;
    pub fn world(&self) -> &ClientWorld;
    pub async fn chat(&mut self, msg: &str) -> anyhow::Result<()>;
    pub async fn command(&mut self, cmd: &str) -> anyhow::Result<()>;
    pub fn transcript(&self) -> &[TranscriptEntry];
}
```

Default `Behaviour` is the vanilla-client minimum:

- on `player_position`: `accept_teleportation`, then `move_player_pos_rot`;
- on `chunk_batch_finished`: `chunk_batch_received(9.0)`;
- echo `keep_alive`;
- send `player_loaded` after the first chunks;
- send `client_tick_end` every 50 ms.

---

## 11. Rust client (later track)

- **Shared crates:** `lux-protocol` (the same packet structs, decoded in the other direction), `lux-core`, `lux-data`, `lux-nbt`, `lux-jcompat`.
- **Later shared crates:** `lux-game::world` for prediction (movement, collision, block shapes), so client prediction cannot drift from the server. This needs `lux-game` to keep its world code free of server-only state, which the `ServerState` split already enforces.
- **Client-only crates:** wgpu 30.0.1, glam 0.34.1, and a new `lux-render` / `lux-app` pair added at C2.
- **Reference material.** Client parity needs the decompiled *client* jar from the user's own copy (`xtask fetch --client`). The reference tree today holds only the server.

---

## 12. Policy layer (on top of vanilla)

**Principle:** vanilla code with named hook points. A hook is a `// hook: <name>` comment plus a field on `ServerState.policy` whose default is vanilla behaviour. The policy does *not* fork modules.

| Feature | Mechanism | Vanilla client? |
|---|---|---|
| **1.8 PvP** | A `CombatRules` policy at the hooks in `Player#attack`, `LivingEntity#hurtServer`, knockback, and the attack-strength ticker. To render no-cooldown and block-hitting, the server rewrites the item data components that 26.3 clients already understand: `attack_animation`, `attack_range`, `blocks_attacks`, `minimum_attack_charge`, `weapon`, `kinetic_weapon`, `piercing_weapon`, plus attribute modifiers (attack speed). | Yes, no mod |
| **Custom models + per-bone hitboxes** | Each bone is a block/item display entity, with interaction entities as coarse hitboxes. Precise per-bone hit tests run server-side against the model's oriented boxes. Clients with the extension (below) send precise ray hits on `luxury:input`. | Yes (coarse), extension (precise) |
| **Minigames** | Many `MinecraftServer` instances per process, each a full vanilla server with policies; template worlds copied in memory. | Yes |
| **Plugins** | Phase 1: first-party Rust crates against a hooks API (events + commands + policies). Phase 2: wasmtime 50 + WIT for third parties. No Bukkit API. | Yes |
| **Network / transfer** | Vanilla `transfer` packet + cookies (`store_cookie`/`cookie_request`) signed with HMAC-SHA256 (key per network). No proxy needed. | Yes |
| **Launcher** | Separate binary: MSA auth, installs vanilla or the Luxury client. | — |

**Extension channel `luxury:*`.**
- A `LuxuryHelloTask` runs after `SynchronizeRegistriesTask` and sends `luxury:hello { ext_version, features }`.
- Clients without the extension ignore it.
- Messages: `luxury:input`, `luxury:model_anim`, `luxury:hitbox_debug`, `luxury:transfer`.
- Payload caps: 1 MiB clientbound, 32 767 B serverbound (vanilla's custom payload limits).
- **Never required:** a vanilla client must always be able to play.

---

## 13. Security notes

- Every length and count read from the network is checked before allocation: frame caps, `NbtAccounter` quota/depth, string UTF-16 caps, and the collection caps vanilla uses (via `ByteBufCodecs` limits).
- Login: verify token compare, RSA PKCS#1 v1.5. A failed `hasJoined` disconnects with vanilla's message.
- `rsa` 0.9 carries RUSTSEC-2023-0071 (Marvin timing side channel, no fixed release). Mitigation: a fresh key pair per process (as vanilla), decrypt only in `key` handling, and per-IP login throttling. Revisit when 0.10 is stable.
- Online difftests point vanilla at the mock with `-Dminecraft.api.discovery.host=<mock>` (protocol 01 §11.1), so the mock serves the discovery document as well as `hasJoined`; no real Mojang traffic in CI.
- Offline mode logs a startup warning, as vanilla does.
- `/security-review` is run before any release that handles auth tokens, the HMAC transfer key, or plugin sandboxing.

---

## 14. Decisions log

One line each. "Judges" = the earlier verdict picking the minigame-first "product" proposal.

| # | Decision | Reason |
|---|---|---|
| D1 | **Parity is the spine** (differs from judges) | The owner requires a full faithful port. Product-first would bake non-vanilla structure into the core and pay for it forever. |
| D2 | Product's **policy layering** kept, but only as hook points over vanilla code (from judges) | Minigames and 1.8 PvP stay possible without forking subsystems |
| D3 | Throughput's **encode-once frames, flush batching and many-instances-per-process** kept (from judges) | Invisible to parity and cheap |
| D4 | **Multi-core regionized ticking (`ThreadingMode::Regional`) + parallel `ComputePool`** (replaces earlier single-core lock-step) | Owner prioritizes full multi-core Rust server scalability across CPU cores; `ThreadingMode::Sequential` remains available for strict byte-for-byte `vanilla-diff` tests |
| D5 | **No ECS**: trait objects + embedded structs + free-function "super" inside owned `RegionWorld`s | Vanilla order and re-entrancy map 1:1 per region without `Arc<Mutex>` soup |
| D6 | Multi-core `RegionScheduler` + `ComputePool` + multi-thread Tokio IO; `AtomicI32` global entity IDs | Zero lock contention inside region ticks, off-tick parallel chunk generation & deflate, seamless cross-region player handoffs |
| D7 | Netty-thread handlers run on the IO task; the rest go through the `PacketProcessor` FIFO | Exactly vanilla's affinity, generated from `ensureRunningOnSameThread` |
| D8 | `lux-game` defines `Connection`/`NetworkTick`; `lux-server` implements them | The game stays tokio-free and reusable by the client and by tests |
| D9 | `ServerState` split from `levels` in `MinecraftServer` | Disjoint borrows replace Java's `getServer()` back-pointer (50 call-site files) |
| D10 | All wire value types in `lux-core`, behaviour in `lux-game` | Client and protocol share types without pulling in the game |
| D11 | `lux-data` holds only committed ids/numbers; content is loaded at runtime from the user's jar | EULA, and `/reload` and data packs work like vanilla |
| D12 | Own `lux-jcompat` maps (Java HashMap, fastutil) instead of std/hashbrown | Iteration order and NBT byte order are observable |
| D13 | `seenBy` as `IndexSet` + normaliser sorts | Vanilla's identity-set order is itself unspecified, so any order is parity |
| D14 | Scalar JOML port, no glam on the server | SIMD/FMA changes float results |
| D15 | Anchors with normalised-body hashes + `port-check` | Every Mojang update yields an exact stale-method list |
| D16 | Goldens recorded locally against the real jar, never committed | EULA; parity is measured, not guessed |
| D17 | `lux-client` built in M1 as a crate, not a test helper | It is the test driver now and the base of the wgpu client later |
| D18 | Sans-IO framing in `lux-protocol` (no tokio-util) | Shared by server, client, fuzzers and tests |
| D19 | Crates created only when their milestone needs them | No empty scaffolds; the boundaries are still fixed in §3 |
| D20 | `lux-worldgen` split as a pure leaf; features/structures stay in `lux-game` | Compile time, without inventing a `WorldGenLevel` seam |
| D21 | M1 flat light, unsigned chat and empty recipes as recorded deviations | Lean M1 without touching final boundaries; each has a removal milestone |
| D22 | Exact dependency pins + committed lock | Reproducible difftests |
| D23 | Plugins: Rust first, wasm later; no Bukkit API | Keeps the hooks API small until it is proven |
| D24 | Transfer via vanilla `transfer` + HMAC cookies, no proxy | Vanilla clients, one fewer moving part |
| D25 | NBT strings are `JavaString` (UTF-16 when a surrogate is unpaired) | Vanilla-exact keys, hashes and bytes |
| D26 | 64 MiB outbound cap per connection | Recorded deviation; vanilla would OOM instead |

---

## Review notes

Completeness and consistency pass over this file, `ROADMAP.md`, `docs/protocol/00..05` and `mc-reference/design/vanilla-inventory.md`.

- **Offline UUID.** Java `nameUUIDFromBytes` is MD5 with no namespace. `uuid` v3 prepends one, so it would give every offline player a wrong UUID. Now `md-5` 0.11.0 + `Builder::from_md5_bytes`; vectors in protocol 01 §12.
- **Milestones unified with the roadmap.** SNBT is M2 (was M7), fdlibm is M3 (was "later" / M5). The §3 graph now shows `lux-codec`, `lux-worldgen` and `lux-datafix`.
- **`PalettedContainer`/palettes/`BitStorage` moved to `lux-core`.** They are pure and the client needs them; this matches the inventory. Moving them after M1 would have meant a rewrite.
- **Signatures that could not borrow-check.** `place_new_player` took `&mut PlayerList` and `&mut MinecraftServer`, but `PlayerList` lives inside the server. `send_next_chunks` took `&mut self` and `&mut ServerPlayer`, but the sender lives inside the player. Both are now free functions.
- **Tick order.** Added `debugSubscribers.tick` and the GameTest ticker between `playerList.tick` and the tickables, and noted the `runsNormally()` gate on clocks.
- **Netty-thread handlers.** Added chat ack, command suggestions, edit book and cookie response.
- **Compression switch.** `OutMsg` queue order now defines that `login_compression` goes out uncompressed and `login_finished` is the first compressed frame.
- **M1 definition of done made explicit:**
  - login order, configuration order, keepalive in configuration, `client_information` at any time;
  - teleport confirm, `player_loaded` gate, one position per client tick;
  - entity bundles, legacy `0xFE` ping, transfer refusal, `rate-limit`.
- **Chat deviation.** The row said it matched vanilla; that is true only offline. Vanilla's chat validation is now kept in M1.
- **New deviation rows.** The hand-written component serial (until M2) and the skipped movement re-simulation (until M5).
- **Difftests compare decompressed payloads.** zlib-rs output differs from Java's zlib.
- **Security.** `rsa` RUSTSEC-2023-0071 mitigation. The mock session server is wired in through `minecraft.api.discovery.host`.
- **Smaller fixes.**
  - The structure count was "1710 + 1511": there are 1511 templates. The inventory's 1,710 structures is the jigsaw-pool count, so that figure is wrong in the inventory itself. It is read-only and was not edited.
  - The join-order anchor pointed at protocol 03 §21; it is §4.
- **Roadmap:**
  - subsystems with no home now have one: random ticks, dispenser/cauldron, `HashedStack`, explosions, death/respawn, display transforms, brewing/trims, maps, environment attributes, watchdog/crash reports/usercache/properties/CLI/logs, text filter, debug subscriptions;
  - M10's dependencies are split, because features need blocks;
  - L2 now lists `kinetic_weapon`/`piercing_weapon`;
  - four new M1 tests.
