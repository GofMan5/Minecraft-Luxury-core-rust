# Luxury Core (`luxd`) — Multi-Core Minecraft 26.3 Server in Rust

> **Multi-core region-parallel Minecraft: Java Edition 26.3 (`protocol = 777`, `DataVersion = 5023`) dedicated server engineered in pure safe Rust (`unsafe_code = "deny"`), verified head-to-head against Mojang's official `server-26.3.jar`.**

[![Minecraft 26.3](https://img.shields.io/badge/Minecraft-26.3%20(Protocol%20777)-10b981?style=for-the-badge)](docs/ARCHITECTURE.md)
[![Rust 1.99.0](https://img.shields.io/badge/Rust-1.99.0%20%7C%20Edition%202024-f59e0b?style=for-the-badge)](Cargo.toml)
[![Safe Rust](https://img.shields.io/badge/unsafe__code-deny-3b82f6?style=for-the-badge)](Cargo.toml)
[![Play Protocol](https://img.shields.io/badge/Play%20Packets-144%20C2P%20%2F%2069%20S2P-8b5cf6?style=for-the-badge)](PROGRESS.md)
[![Showcase Page](https://img.shields.io/badge/Web%20Showcase-docs%2Findex.html-ec4899?style=for-the-badge)](docs/index.html)

---

## Highlights

- **True Multi-Core Region Engine (`RegionScheduler` + `ComputePool`):** Ownership-as-synchronization spatial regions (Folia-style, zero global tick lock) paired with a multi-worker Tokio IO layer, 64-way `ShardedChunkStore` & `ShardedEntityDirectory`, and parallel off-tick chunk worldgen + compression.
- **Strict Sequential Diff-Test Mode (`ThreadingMode::Sequential`):** Toggleable runtime execution mode for deterministic tick-order & RNG comparison against Mojang `server-26.3.jar`.
- **Full 26.3 Feature Set (Milestones M0–M14):**
  - Complete handshake, offline & RSA/AES/Yggdrasil login, configuration (32 synced registries, `KnownPacks`, tags, `.zip` datapacks & off-tick `/reload`), and full `144/69` Play packet set with zero `Unhandled` packets.
  - Custom pure-Rust math (`lux-jcompat::StrictMath` bit-identical to JDK 25), NBT/SNBT/DFU codecs (`lux-codec`), `RegionFileStorage` (Anvil `.mca` + `.mcc`), and multi-core `ThreadedLevelLightEngine`.
  - Complete worldgen (`lux-worldgen`: noises, density functions, 6D biome climate, carvers, structures, features), dimensions/portals, Ender Dragon fight, redstone & pistons (quasiconnectivity, slime/honey, zero-tick drops), fluids, vibrations/sculk, survival crafting/loot/enchanting/brewing/trading/advancements/stats/maps, 31 mob species with A* pathfinding/AI/raids, Brigadier commands + selectors + `.mcfunction` macros + scoreboard/bossbars, RCON/Query/JSON-RPC WebSocket, signed chat, and `lux-datafix` (`--force-upgrade`).

---

## Benchmarks vs Mojang Vanilla 26.3 (`--release`)

Measured on Windows 11 (12 logical CPUs), `cargo build --release -p luxd` + `cargo run --release -p lux-testkit --example stress_vs_vanilla`, comparing **`luxd Regional (12t/6c/4io)`**, **`luxd Sequential (1t/0c/2io)`**, and **`Mojang Vanilla 26.3 (java -Xms512M -Xmx2G)`** with identical Mojang 26.3 datapacks loaded:

### 1. 64-Bot Simultaneous Join & Cross-Region Stampede (`view-distance=6`, flat)

| Engine | Cold Boot | RAM (Idle → Peak) | 64-Bot Join Total | Median Join (`p50`) | Chunks Streamed | Throughput | Survived |
|---|---:|---:|---:|---:|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c/4io`)** | **607.3 ms** | **34.4 → 143.0 MB** | **1,394.8 ms** | **839.3 ms** | **12,591** | **5,412.0 chunks/s** | **64 / 64** |
| `luxd` Sequential (`1t/0c/2io`) | 625.9 ms | 33.8 → 100.0 MB | 1,304.6 ms | 1,297.4 ms | 12,364 | 5,636.3 chunks/s | 64 / 64 |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`)* | 8,659.5 ms | 742.9 → 849.0 MB | 14,101.2 ms | 14,086.8 ms | 1,600 | 105.4 chunks/s | 64 / 64 |

> **14.3x faster boot · 5.9x lower RAM (`143.0 MB` Regional / `100.0 MB` Sequential) · 16.8x faster median login · 51.3x higher chunk throughput.**

*(32 bots post-opt: `luxd Regional` joins `32/32` in `769.8 ms`, `p50 = 522.5 ms`, `3,824.7 chunks/s`, `122.8 MB`; `luxd Sequential` `92.9 MB`, `3,932.2 chunks/s`. \*Mojang Vanilla 64-bot figures above are from the completed baseline run `14.10 s / 849.0 MB / 105.4 chunks/s`; under repeated 30s stampede timeouts in later runs, Vanilla timed out joining.)*

---

### 2. 16-Bot Diverging Noise Worldgen Storm (`minecraft:normal`, 4 waves × 512 blocks)

| Engine | Cold Boot | Storm Wall Time | Noise Chunks Delivered | Throughput | Peak RAM |
|---|---:|---:|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c/4io`)** | **650.0 ms** | **14.49 s** | **7,937** | **547.6 chunks/s** | **568.8 MB** |
| `luxd` Sequential (`1t/0c/2io`) | 629.9 ms | 27.77 s | 3,984 | 143.5 chunks/s | 243.8 MB |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 9,761.9 ms | 80.59 s | 1,518 | 18.8 chunks/s | 2,425.3 MB |

> **29.1x higher noise worldgen delivery throughput than Mojang Vanilla (3.82x vs 1-core Rust), using 4.26x less RAM than JVM (`568.8 MB` vs `2,425.3 MB`, and `243.8 MB` in Sequential).**

---

### 3. AI Simulation Throughput: 600 Mobs Parity Sprint & 1,080-Mob Scaling Matrix

**Direct 600 AI Mobs Sprint (200 uncapped ticks across 4 regions):**

| Engine | Sustained TPS | Avg MSPT | Peak RAM |
|---|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c`)** | **689.8 TPS** | **1.450 ms** | — |
| **`luxd` 1-Core Sequential** | **178.4 TPS** | **5.606 ms** | — |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 55.0 TPS | 18.170 ms | 821.6 MB |

**Multi-Core `RegionScheduler` Scaling Matrix (9 Spatial Regions × 120 AI Mobs = 1,080 Mobs + Redstone + Water, 200 ticks/region):**

| Worker Configuration | Wall Time | World TPS | Avg MSPT | Speedup vs 1-Core |
|---|---:|---:|---:|---:|
| Sequential (`1` core) | 2,087.9 ms | 95.8 TPS | 10.440 ms | 1.00x |
| Regional (`2` tick / `2` compute) | 1,137.8 ms | 176.0 TPS | 5.683 ms | **1.84x** |
| Regional (`4` tick / `2` compute) | 618.2 ms | 323.5 TPS | 3.091 ms | **3.38x** |
| Regional (`8` tick / `4` compute) | 404.7 ms | 494.7 TPS | 2.021 ms | **5.16x** |
| Regional (`12` tick / `6` compute) | 353.7 ms | **567.9 TPS** | **1.761 ms** | **5.93x** |

---

## Architecture

```
                         ┌──────────────────────────────┐
                         │    Tokio Multi-Worker IO     │
                         │  (TCP / AES-128 / Zlib / MC) │
                         └──────────────┬───────────────┘
                                        │ Lock-free Route by Atomic (rx, rz)
                                        ▼
 ┌───────────────────────────────────────────────────────────────────────────┐
 │                   RegionScheduler (Ownership-as-Sync)                     │
 │                                                                           │
 │   [Region (-1,-1)]    [Region (0,0)]    [Region (+1,0)]   ... N regions   │
 │   • Owned Players     • Mobs & AI A*    • Redstone/Ticks  (RegionMsg)     │
 │   └───────┬───────────────────┬──────────────────┬────────────────────────┘
 └───────────┼───────────────────┼──────────────────┼────────────────────────┘
             ▼                   ▼                  ▼
 ┌───────────────────────────────────────────────────────────────────────────┐
 │               64-Shard Stores + Lock-Free Off-Tick ComputePool            │
 │   ShardedChunkStore │ ShardedEntityDirectory │ lux-worldgen │ Anvil .mca  │
 └───────────────────────────────────────────────────────────────────────────┘
```

### Workspace Crates

| Crate | Responsibility |
|---|---|
| [`luxd`](crates/luxd) | Dedicated server binary (`install --jar`, `run`, CLI flags, `latest.log`, `mimalloc`) |
| [`lux-server`](crates/lux-server) | Tokio network listener, `PacketProcessor`, RCON, UDP Query, JSON-RPC WebSocket, `DedicatedServerProperties` |
| [`lux-game`](crates/lux-game) | `MinecraftServer`, `RegionScheduler`, `ComputePool`, blocks/fluids/redstone, mobs/AI/raids, survival, commands, Anvil |
| [`lux-worldgen`](crates/lux-worldgen) | Pure-Rust noises, density functions, splines, 6D biome climate, noise chunk interpolator & surface builder |
| [`lux-protocol`](crates/lux-protocol) | Minecraft 26.3 (`protocol = 777`) codecs & packets across Handshake, Status, Login, Configuration, and Play (`144/69`) |
| [`lux-protocol-derive`](crates/lux-protocol-derive) | Zero-boilerplate derive macros for `Encode`, `Decode`, and `Packet` |
| [`lux-core`](crates/lux-core) | `BlockPos`, `ChunkPos`, `PalettedContainer`, `BitStorage`, `ItemStack`, `DataComponentPatch`, `Component` chat |
| [`lux-codec`](crates/lux-codec) | DFU-compatible `DynamicOps`, `JsonOps`, `NbtOps`, and SNBT parser/formatter |
| [`lux-nbt`](crates/lux-nbt) | Iterative Java-exact file & network NBT reader/writer + MUTF-8 |
| [`lux-jcompat`](crates/lux-jcompat) | JDK 25 bit-exact `StrictMath`, Java RNGs (`Xoroshiro`, `LegacyRandom`), Java string hashing, `Mth` |
| [`lux-brigadier`](crates/lux-brigadier) | Full Brigadier command dispatcher, suggestions, redirects, and exceptions |
| [`lux-data`](crates/lux-data) | Build/codegen tables generated from Mojang 26.3 reports (`blocks`, `items`, `registries`, `packets`) |
| [`lux-datafix`](crates/lux-datafix) | World/player/chunk schema upgrades toward `DataVersion = 5023` (`--force-upgrade`) |
| [`lux-client`](crates/lux-client) | Headless protocol `Bot` & `lux-bot` CLI used for multi-bot tests and differential runs |
| [`lux-testkit`](crates/lux-testkit) | Multi-core scenarios, `golden_vs_vanilla` runner, and `stress_vs_vanilla` benchmark harness |

---

## Quick Start

### 1. Build & Extract Vanilla 26.3 Assets (EULA-safe)

No Mojang JAR or proprietary assets are stored in this repository. Point `luxd install` at your own official Minecraft 26.3 server jar once:

```powershell
cargo build --release -p luxd
.\target\release\luxd.exe install --jar D:\Path\To\server-26.3.jar --dir .\run-server
```

### 2. Run the Multi-Core Server

```powershell
# Multi-core mode (auto-scaled tick/compute/IO workers; --offline for local dev without Mojang auth)
.\target\release\luxd.exe run --dir .\run-server --agree-eula --offline

# Optional custom thread topology or strict single-core sequential parity mode:
.\target\release\luxd.exe run --dir .\run-server --agree-eula --tick-threads 8 --compute-threads 4 --io-threads 4
.\target\release\luxd.exe run --dir .\run-server --agree-eula --sequential
```

---

## Verification & Reproducing Benchmarks

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo xtask codegen --check
cargo xtask port-check
cargo test --workspace
cargo test -p lux-testkit --features vanilla-diff

# Release stress suite vs Mojang 26.3 server.jar:
cargo build --release -p luxd
cargo run --release -p lux-testkit --example stress_vs_vanilla
```
