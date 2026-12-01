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
| **`luxd` Multi-Core (`12t/6c/4io`)** | **649.6 ms** | **34.4 → 139.5 MB** | **1,378.9 ms** | **823.8 ms** | **12,435** | **5,486.1 chunks/s** | **64 / 64** |
| `luxd` Sequential (`1t/0c/2io`) | 611.1 ms | 33.7 → 97.1 MB | 1,427.5 ms | 1,420.0 ms | 11,170 | 4,756.9 chunks/s | 64 / 64 |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`)* | 8,659.5 ms | 742.9 → 849.0 MB | 14,101.2 ms | 14,086.8 ms | 1,600 | 105.4 chunks/s | 64 / 64 |

> **13.3x faster boot · 6.1x lower RAM (`139.5 MB` Regional / `97.1 MB` Sequential) · 17.1x faster median login · 52.1x higher chunk throughput.**

*(32 bots post-opt: `luxd Regional` joins `32/32` in `825.9 ms`, `p50 = 524.8 ms`, `3,633.9 chunks/s`, `120.0 MB`; `luxd Sequential` `90.0 MB`, `3,841.0 chunks/s`. \*Mojang Vanilla 64-bot figures above are from the completed baseline run `14.10 s / 849.0 MB / 105.4 chunks/s`; under repeated 30s stampede timeout in the second pass, Vanilla timed out joining.)*

---

### 2. 16-Bot Diverging Noise Worldgen Storm (`minecraft:normal`, 4 waves × 512 blocks)

| Engine | Cold Boot | Storm Wall Time | Noise Chunks Delivered | Throughput | Peak RAM |
|---|---:|---:|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c/4io`)** | **693.7 ms** | **15.98 s** | **7,262** | **454.5 chunks/s** | **606.9 MB** |
| `luxd` Sequential (`1t/0c/2io`) | 632.3 ms | 28.85 s | 3,984 | 138.1 chunks/s | 239.1 MB |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 10,705.1 ms | 81.22 s | 1,244 | 15.3 chunks/s | 2,429.1 MB |

> **29.7x higher noise worldgen delivery throughput than Mojang Vanilla (3.29x vs 1-core Rust), using 4.0x less RAM than JVM (`606.9 MB` vs `2,429.1 MB`, and `239.1 MB` in Sequential).**

---

### 3. AI Simulation Throughput: 600 Mobs Parity Sprint & 1,080-Mob Scaling Matrix

**Direct 600 AI Mobs Sprint (200 uncapped ticks across 4 regions):**

| Engine | Sustained TPS | Avg MSPT | Peak RAM |
|---|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c`)** | **475.5 TPS** | **2.103 ms** | — |
| **`luxd` 1-Core Sequential** | **140.6 TPS** | **7.113 ms** | — |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 59.0 TPS | 16.680 ms | 808.1 MB |

**Multi-Core `RegionScheduler` Scaling Matrix (9 Spatial Regions × 120 AI Mobs = 1,080 Mobs + Redstone + Water, 200 ticks/region):**

| Worker Configuration | Wall Time | World TPS | Avg MSPT | Speedup vs 1-Core |
|---|---:|---:|---:|---:|
| Sequential (`1` core) | 2,746.3 ms | 72.8 TPS | 13.731 ms | 1.00x |
| Regional (`2` tick / `2` compute) | 1,535.0 ms | 130.4 TPS | 7.671 ms | **1.79x** |
| Regional (`4` tick / `2` compute) | 809.3 ms | 247.6 TPS | 4.040 ms | **3.40x** |
| Regional (`8` tick / `4` compute) | 517.3 ms | **387.7 TPS** | **2.579 ms** | **5.32x** |
| Regional (`12` tick / `6` compute) | 533.0 ms | 375.9 TPS | 2.661 ms | **5.16x** |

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
