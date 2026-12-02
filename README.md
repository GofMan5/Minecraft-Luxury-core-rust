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
| **`luxd` Multi-Core (`12t/6c/4io`)** | **615.3 ms** | **36.3 → 124.3 MB** | **230.6 ms** | **226.0 ms** | **12,449** | **11,364.1 chunks/s** | **64 / 64** |
| `luxd` Sequential (`1t/0c/2io`) | 632.2 ms | 35.4 → 97.1 MB | 200.2 ms | 194.1 ms | 12,160 | 11,356.6 chunks/s | 64 / 64 |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 8,429.3 ms | 743.5 → 815.4 MB | 31,082.8 ms *(timeout)* | — | 0 | 0.0 chunks/s | 0 / 64 *(W5 ref: 64/64 @ 19.6 s)* |

> **13.3x–13.7x faster boot · 6.56x–8.40x lower RAM (`124.3 MB` Regional / `97.1 MB` Seq vs `815.4 MB` Vanilla) · `64/64` alive in `200–231 ms` (`11,364 chunks/s`) while Mojang Vanilla 26.3 hit the 30s join timeout (Wave 5 live Vanilla baseline: `19,573.0 ms` join, `77.5 chunks/s`, `818.4 MB`).**

*(32-Bot Stampede: `luxd Regional` joins `32/32` in `245.6 ms`, `p50 = 242.9 ms`, `6,260` chunks / `5,735.7 chunks/s`, `36.0 → 109.5 MB`; `luxd Sequential` joins `32/32` in `195.6 ms`, `p50 = 179.8 ms`, `6,048` chunks / `5,994.8 chunks/s`, `35.4 → 86.1 MB`; Mojang Vanilla 26.3 timed out `0/32` at `31,025.2 ms` / `796.0 MB`.)*

---

### 2. 16-Bot Diverging Noise Worldgen Storm (`minecraft:normal`, 4 waves × 512 blocks)

| Engine | Cold Boot | Storm Wall Time | Noise Chunks Delivered | Throughput | Peak RAM |
|---|---:|---:|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c/4io`)** | **629.4 ms** | **6.65 s** | **8,487** | **1,277.2 chunks/s** | **518.4 MB** |
| `luxd` Sequential (`1t/0c/2io`) | 612.3 ms | 9.63 s | 3,984 | 413.6 chunks/s | 160.9 MB |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 10,506.1 ms | 81.24 s | 1,267 | 15.6 chunks/s | 2,406.9 MB |

> **81.9x higher noise worldgen delivery throughput than Mojang Vanilla (`26.5x` even on 1 core, `3.09x` multi-core scaling), using 4.64x less RAM than JVM in Regional (`518.4 MB` vs `2,406.9 MB`) and 14.96x less RAM in Sequential (`160.9 MB`).**

---

### 3. AI Simulation Throughput: 600 Mobs Parity Sprint & 1,080-Mob Scaling Matrix

**Direct 600 AI Mobs Parity Sprint (200 uncapped ticks):**

| Engine | Sustained TPS | Avg MSPT | Peak RAM |
|---|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c`)** | **1,144.5 TPS** | **0.874 ms** | — |
| **`luxd` 1-Core Sequential** | **314.1 TPS** | **3.184 ms** | — |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 56.0 TPS | 17.590 ms | 815.4 MB |

> **20.44x higher tick throughput than Mojang Vanilla in multi-core mode (`5.61x` on 1 core).**

**Multi-Core `RegionScheduler` Scaling Matrix (9 Spatial Regions × 120 AI Mobs = 1,080 AI Mobs, 200 ticks/region):**

| Worker Configuration | Wall Time | World TPS | Avg MSPT | Speedup vs 1-Core |
|---|---:|---:|---:|---:|
| Sequential (`1` core) | 1,404.5 ms | 142.5 TPS | 7.018 ms | 1.00x |
| Regional (`2` tick / `2` compute) | 665.1 ms | 300.9 TPS | 3.324 ms | **2.11x** |
| Regional (`4` tick / `2` compute) | 323.1 ms | 622.7 TPS | 1.606 ms | **4.37x** |
| Regional (`8` tick / `4` compute) | 275.2 ms | 726.9 TPS | 1.376 ms | **5.10x** |
| Regional (`12` tick / `6` compute) | 228.8 ms | **882.2 TPS** | **1.134 ms** | **6.19x** |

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
