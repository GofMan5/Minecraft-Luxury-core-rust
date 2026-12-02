# Luxury Core (`luxd`) — Multi-Core Minecraft 26.3 Server in Rust

> **Multi-core region-parallel Minecraft: Java Edition 26.3 (`protocol = 777`, `DataVersion = 5023`) dedicated server engineered in pure safe Rust (`unsafe_code = "deny"`), verified head-to-head against Mojang's official `server-26.3.jar`.**

[![Minecraft 26.3](https://img.shields.io/badge/Minecraft-26.3%20(Protocol%20777)-10b981?style=for-the-badge)](docs/ARCHITECTURE.md)
[![Rust 1.99.0](https://img.shields.io/badge/Rust-1.99.0%20%7C%20Edition%202024-f59e0b?style=for-the-badge)](Cargo.toml)
[![Safe Rust](https://img.shields.io/badge/unsafe__code-deny-3b82f6?style=for-the-badge)](Cargo.toml)
[![Play Protocol](https://img.shields.io/badge/Play%20Packets-144%20C2P%20%2F%2069%20S2P-8b5cf6?style=for-the-badge)](PROGRESS.md)
[![Showcase Page](https://img.shields.io/badge/Web%20Showcase-docs%2Findex.html-ec4899?style=for-the-badge)](docs/index.html)

---

## Highlights

- **True Multi-Core Region Engine (`RegionScheduler` + `ComputePool`):** Ownership-as-synchronization spatial regions (Folia-style, zero global tick lock) paired with a multi-worker Tokio IO layer, 256-shard `ShardedChunkStore` & 512-lane `ShardedEntityDirectory`, and parallel off-tick chunk worldgen + compression.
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
| **`luxd` Multi-Core (`12t/6c/4io`)** | **880.6 ms** | **40.0 → 90.7 MB** | **228.6 ms** | **223.5 ms** | **12,931** | **11,391.5 chunks/s** | **64 / 64** |
| `luxd` Sequential (`1t/0c/2io`) | 747.9 ms | 39.1 → 64.6 MB | 201.2 ms | 168.0 ms | 8,703 | 7,857.3 chunks/s | 64 / 64 |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 9,606.2 ms | 736.8 → 832.0 MB | 14,898.9 ms | 14,877.7 ms | 1,600 | 99.7 chunks/s | 64 / 64 |

> **10.91x–12.84x faster boot · 9.17x–12.88x lower RAM (`90.7 MB` Regional / `64.6 MB` Seq vs `832.0 MB` Vanilla) · `65.2x–74.1x` faster 64-bot join (`201–229 ms` vs `14,899 ms`) · `114.3x` higher chunk delivery throughput (`11,391.5/s` vs `99.7/s`).**

*(32-Bot Stampede: `luxd Regional` boots in `1,541.4 ms`, joins `32/32` in `225.5 ms`, `p50 = 223.0 ms`, `6,466` chunks / `5,251.3 chunks/s`, `40.2 → 84.3 MB`; `luxd Sequential` joins `32/32` in `168.5 ms`, `p50 = 155.5 ms`, `5,136` chunks / `5,111.9 chunks/s`, `39.2 → 63.8 MB`; Mojang Vanilla 26.3 took `10,218.0 ms` boot, `10,235.8 ms` join, `800` chunks / `71.3 chunks/s`, `703.4 → 817.4 MB`.)*

---

### 2. 16-Bot Diverging Noise Worldgen Storm (`minecraft:normal`, 4 waves × 512 blocks)

| Engine | Cold Boot | Storm Wall Time | Noise Chunks Delivered | Throughput | Peak RAM |
|---|---:|---:|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c/4io`)** | **867.7 ms** | **3.45 s** | **6,321** | **1,831.2 chunks/s** | **316.5 MB** |
| `luxd` Sequential (`1t/0c/2io`) | 712.8 ms | 8.11 s | 3,984 | 491.2 chunks/s | 165.1 MB |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 11,216.3 ms | 81.23 s | 1,123 | 13.8 chunks/s | 2,407.7 MB |

> **132.7x higher noise worldgen delivery throughput than Mojang Vanilla (`35.6x` even on 1 core, `3.73x` multi-core scaling), using 7.61x less RAM than JVM in Regional (`316.5 MB` vs `2,407.7 MB`) and 14.58x less RAM in Sequential (`165.1 MB`).**

---

### 3. AI Simulation Throughput: 600 Mobs Parity Sprint & 1,080-Mob Scaling Matrix

**Direct 600 AI Mobs Parity Sprint (200 uncapped ticks):**

| Engine | Sustained TPS | Avg MSPT | Peak RAM |
|---|---:|---:|---:|
| **`luxd` Multi-Core (`12t/6c`)** | **941.6 TPS** | **1.062 ms** | — |
| **`luxd` 1-Core Sequential** | **225.7 TPS** | **4.431 ms** | — |
| Mojang Vanilla 26.3 (`JVM -Xmx2G`) | 38.0 TPS | 26.230 ms | 809.0 MB |

> **24.78x higher tick throughput than Mojang Vanilla in multi-core mode (`5.94x` on 1 core).**

**Multi-Core `RegionScheduler` Scaling Matrix (9 Spatial Regions × 120 AI Mobs = 1,080 AI Mobs, 200 ticks/region):**

| Worker Configuration | Wall Time | World TPS | Avg MSPT | Speedup vs 1-Core |
|---|---:|---:|---:|---:|
| Sequential (`1` core) | 2,580.7 ms | 77.5 TPS | 12.896 ms | 1.00x |
| Regional (`2` tick / `2` compute) | 608.9 ms | 329.0 TPS | 3.039 ms | **4.24x** |
| Regional (`4` tick / `2` compute) | 401.4 ms | 500.5 TPS | 1.998 ms | **6.45x** |
| Regional (`8` tick / `4` compute) | 236.9 ms | **846.5 TPS** | **1.181 ms** | **10.92x** |
| Regional (`12` tick / `6` compute) | 491.0 ms | 409.6 TPS | 2.441 ms | 5.28x |

---

### 4. Extreme 10k–50k Player Scale & Crowded-Chunk Congestion (`stress_50k_players`)

**Live TCP Socket Ladder (`--only-tcp`, `view=2`, `sim=2`, `12t/6c/8io`, cold boot `778.1 ms`, idle RSS `40.3 MB`):**

| Target Players | Alive Bots | Wave Wall Time (`p50` / `p95` Join) | Process RSS | Memory / Player | Wire TPS |
|---:|---:|---:|---:|---:|---:|
| `10,000` | **10,000 / 10,000** | `13.34 s` (`749 join/s`, `667.8` / `1,161.8 ms`) | **863.1 MB** | 88.38 KB/pl | **20.1 TPS** |
| `20,000` | **20,000 / 20,000** | `40.08 s` (`249 join/s`, `1,665.1` / `3,861.0 ms`) | **1,288.6 MB** | 65.98 KB/pl | **20.0 TPS** |
| `30,000` | **30,000 / 30,000** | `83.33 s` (`120 join/s`, `3,450.5` / `8,276.8 ms`) | **1,664.5 MB** | 56.82 KB/pl | **19.9 TPS** |
| `40,000` | **40,000 / 40,000** | `107.31 s` (`9,988/10k` wave, `errs=0`) | **2,193.0 MB** | 56.14 KB/pl | **19.7 TPS** |
| `50,000` | **49,003 / 50,000** | `194.00 s` (`9,965/10k` wave, `errs=0`) | **2,631.8 MB** | **55.00 KB/pl** | **20.1 TPS** |

**In-Process 256-Region TPS Ladder (`--only-inproc`, isolated subprocesses) & Crowded-Chunk Pit (`--only-crowded`, 2×2 chunks, `view=4`):**

- **In-Process Engine (`10k..50k`):** `10k` → **`113.8 TPS`** (`8.79 mspt`, `3.83x` vs 1t, `448.3 MB`); `20k` → **`66.7 TPS`** (`14.98 mspt`, `5.34x`, `863.0 MB`); `30k` → **`39.8 TPS`** (`25.15 mspt`, `5.63x`, `1,201.8 MB`); **`40k` → `26.0 TPS`** (`38.52 mspt`, `5.11x`, `1,545.9 MB`); **`50k` → `12.3 TPS`** (`81.19 mspt`, `3.31x`, **`1,883.7 MB` / `38.58 KB/pl`**, vs `3.7 TPS` Sequential).
- **Single-Region Crowded Pit (`(0,0)`, 2×2 chunks, all moving+swinging):** `1,000` pl → `P50 55.73 / P99 79.22 mspt` (`Sequential`) & `P50 79.10 / P99 113.75 mspt` (`Regional`); `2,500` pl → `P50 202.59 / P99 347.48 mspt` (`123.7 MB`); `5,000` pl → `P50 722.41 / P99 895.98 mspt` (`189.7 MB`, `126.18M` packets) with zero multi-second stalls.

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
| [`luxd`](crates/luxd) | Dedicated server binary (`install --jar`, `run`, `--mode console\|tui\|gui`, Ratatui TUI, Windows `gpui-ce` GUI, `latest.log`, `mimalloc`) |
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
# 1. Standard Console (default, rich TTY output or clean plain logs when piped / --nogui / --no-color)
.\target\release\luxd.exe run --dir .\run-server --agree-eula --offline

# 2. Interactive Ratatui Terminal Dashboard (--mode tui)
.\target\release\luxd.exe run --dir .\run-server --agree-eula --offline --tui

# 3. Native Windows GPUI-CE Desktop Control Center (--mode gui)
.\target\release\luxd.exe run --dir .\run-server --agree-eula --offline --gui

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

# Release stress suites (extreme 10k-50k TCP/inproc/crowded & vs Mojang 26.3 server.jar):
cargo build --release -p luxd
cargo run --release -p lux-testkit --example stress_vs_vanilla
cargo run --release -p lux-testkit --example stress_50k_players -- --only-tcp
cargo run --release -p lux-testkit --example stress_50k_players -- --only-inproc
cargo run --release -p lux-testkit --example stress_50k_players -- --only-crowded
```
