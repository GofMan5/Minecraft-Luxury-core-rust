# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Luxury Core is a line-traceable port of the vanilla Minecraft Java server (26.3, protocol 777, DataVersion 5023) to Rust. Vanilla is the specification: parity first. The full design is in `docs/ARCHITECTURE.md`; the current state and next steps are in `PROGRESS.md`.

## Commands

The toolchain is pinned in `rust-toolchain.toml` (1.99.0, edition 2024). `cargo xtask` is an alias for `run --package xtask --`.

```sh
cargo test                                  # everything
cargo test -p lux-nbt                       # one crate
cargo test -p lux-nbt --test <file> <name>  # one test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo xtask codegen --check   # lux-data/src/gen matches the extracted reports
cargo xtask port-check        # anchor hashes vs the Java reference; --update rewrites h=, --deviations lists them
cargo xtask fetch | extract   # download the server jar; decompile + --reports + tools/extractor
```

All five checks (test, clippy, fmt, codegen --check, port-check) must pass before a commit.

## Reference tree (outside the repo)

`LUX_VANILLA_DIR`, by default `D:\Projects\mc-reference\vanilla`:
- `src`: decompiled vanilla.
- `generated`: `--reports` output plus `extractor.json`.
- `libs\*-src`: decompiled brigadier and fastutil, plus their jars.

JDK 25 is at `D:\Projects\mc-reference\jdk25`.

port-check searches `src` first, then each `libs/*-src`. Anchors on `java.*` classes have no source and are skipped (`h=????????`).

JVM test vectors come from our own Java drivers:
- `tools/vectors/jcompat/Vectors.java` and `tools/vectors/brigadier/Driver.java`. The run command is in each file's header.
- Their output goes to `crates/*/tests/fixtures`, which is committed.

## Architecture

Crate chain: `lux-jcompat ◄ lux-nbt ◄ lux-core ◄ lux-protocol ◄ lux-game ◄ lux-server ◄ luxd`. Side crates:
- `lux-data`: generated ids and numbers only, never data-pack content.
- `lux-protocol-derive`.
- `lux-brigadier`.
- `lux-client`: headless bot, later the base of the wgpu client.
- `lux-testkit`.

The final crate table is in ARCHITECTURE §3. A crate is created only at the milestone that needs it, so there are no empty crates.

Key decisions:
- **Threading (Multi-Core).** `ThreadingMode::Regional` (default) partitions each level into owned spatial regions ticked concurrently across a dedicated `RegionScheduler` worker pool (`>= 8 MiB` stack per worker), paired with a `ComputePool` for parallel chunk generation & frame compression and a multi-worker Tokio IO runtime. `ThreadingMode::Sequential` provides a single-loop deterministic mode for vanilla differential tests.
- **IO/game seam.** The seam is a pair of traits in `lux-game` (`Connection`, `NetworkTick`). `lux-protocol` is sans-IO.
- **Object model.** Vanilla-like objects, no ECS. `BlockState` is a `u16` id.
- **Java semantics live in `lux-jcompat`:**
  - Java-ordered `HashMap` and fastutil maps;
  - `Mth`;
  - Java RNGs;
  - UTF-16 lengths.

  NBT bytes depend on Java `HashMap` iteration order, so never substitute std maps.

## Porting rules

- **Location.** One Java class maps to one Rust module: `net/minecraft/server/level/ChunkMap.java` becomes `crates/lux-game/src/server/level/chunk_map.rs`. Keep vanilla names, argument order, control flow and side-effect order: RNG draws, iteration order, float operation order, packet order.
- **Anchors.**
  - Module header: `//! port: <fqcn> @26.3`.
  - Each item: `// port: <fqcn>#method h=<8hex>`. Overloads need the signature, e.g. `#execute(ParseResults)`. Fields can be anchored too.
  - After porting or moving code, run `cargo xtask port-check --update`.
- **Markers.**
  - `todo_port!("Class#method")`: code not ported yet.
  - `// deviation: <reason>`: any observable difference from vanilla. Each one needs a test or a stated reason.
  - `// hook: <name>`: policy points.
  - `ponytail:` marks a known simplification.
- **Clippy bans.** `clippy.toml` forbids `mul_add`, std `sin`/`cos`/`atan2`/`exp`/`ln`/`powf`, and iterating std `HashMap`/`HashSet`. Use `lux_jcompat::mth` or the Java maps instead. Java `int` arithmetic is wrapping (`wrapping_*`).
- **M1 deviations.** The allowed list for M1 is ARCHITECTURE §10.2. The definition of done is §10.1.
- **Never commit:**
  - Java source text, including as comments;
  - jars;
  - decompiled code;
  - vanilla data files or assets;
  - golden transcripts.

  Committed generated code is limited to ids, names, numbers and JVM-produced fixtures. Diffs of Java bodies are shown only in the terminal.
