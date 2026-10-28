# 04 — Chunks and light (MC Java 26.3)

| Item | Value |
|---|---|
| Game version | 26.3 |
| Protocol version | 777 |
| World version | 5023 |
| Data pack format | 121 |
| Block-state registry size | 35 723 (`generated/reports/blocks.json`) |
| Biome registry size (vanilla data only) | 67 (`data/minecraft/worldgen/biome/*.json`) |

This is the M1 spec for sending terrain to a client in the **play** state:

- `level_chunk_with_light`: section data, heightmaps, block entities and light;
- `forget_level_chunk`, the chunk-batch flow-control packets, and the cache center/radius packets;
- the order in which vanilla sends all of them.

The sources are the decompiled 26.3 server tree (`mc-reference/vanilla/src/net/minecraft/...`) and the datagen reports (`mc-reference/vanilla/generated/{reports,data}`). Class and method names are cited so each claim can be re-checked.

The reference tree has **no client sources**. Client behaviour is derived from classes the client shares with the server, such as `PalettedContainer`, `DataLayer`, `LevelChunkSection.read` and `LevelChunk.replaceWithPacketData`. Anything that depends on client-only code is marked **UNVERIFIED**.

> Framing, compression and encryption are as in the handshake/login doc. Each packet is `VarInt packet_id` + body, and the tables describe the body. A full chunk is far above any sane compression threshold, so it is normally sent compressed.

---

## 1. Packet ids (play state)

Ids come from `generated/reports/packets.json` (`play.clientbound` / `play.serverbound` → `protocol_id`).

| Dir | Name | Id | Hex | Source class |
|---|---|---|---|---|
| CB | `minecraft:level_chunk_with_light` | 46 | 0x2E | `ClientboundLevelChunkWithLightPacket` |
| CB | `minecraft:light_update` | 49 | 0x31 | `ClientboundLightUpdatePacket` |
| CB | `minecraft:forget_level_chunk` | 38 | 0x26 | `ClientboundForgetLevelChunkPacket` |
| CB | `minecraft:chunks_biomes` | 13 | 0x0D | `ClientboundChunksBiomesPacket` |
| CB | `minecraft:chunk_batch_start` | 12 | 0x0C | `ClientboundChunkBatchStartPacket` |
| CB | `minecraft:chunk_batch_finished` | 11 | 0x0B | `ClientboundChunkBatchFinishedPacket` |
| SB | `minecraft:chunk_batch_received` | 11 | 0x0B | `ServerboundChunkBatchReceivedPacket` |
| CB | `minecraft:set_chunk_cache_center` | 96 | 0x60 | `ClientboundSetChunkCacheCenterPacket` |
| CB | `minecraft:set_chunk_cache_radius` | 97 | 0x61 | `ClientboundSetChunkCacheRadiusPacket` |
| CB | `minecraft:game_event` | 39 | 0x27 | `ClientboundGameEventPacket` (event 13 = "level chunks load start") |
| CB | `minecraft:block_update` | 8 | 0x08 | (later milestone; listed for completeness) |
| CB | `minecraft:section_blocks_update` | 86 | 0x56 | (later milestone) |
| CB | `minecraft:block_entity_data` | 6 | 0x06 | (later milestone) |

---

## 2. Wire primitives used here

| Name | Encoding | Source |
|---|---|---|
| `i8` / `u8` | 1 byte | `ByteBufCodecs.BYTE`, `FriendlyByteBuf.writeByte` |
| `i16` | 2 bytes, big-endian | `ByteBufCodecs.SHORT`, `writeShort` |
| `i32` | 4 bytes, big-endian | `ByteBufCodecs.INT` |
| `i64` | 8 bytes, big-endian | `writeLong` |
| `f32` | IEEE-754, big-endian | `writeFloat` |
| `VarInt` | LEB128-style, at most 5 bytes | `VarInt` |
| `ByteArray(max)` | `VarInt len` + `len` bytes; decoder rejects `len > max` | `ByteBufCodecs.byteArray(max)` |
| `LongArray` | `VarInt count` + `count × i64` BE. Decoder rejects `count > readable/8`. | `ByteBufCodecs.LONG_ARRAY` → `FriendlyByteBuf.writeLongArray` |
| `FixedLongArray` | `n × i64` BE, **no length prefix**. The reader knows `n` from context. | `FriendlyByteBuf.writeFixedSizeLongArray` / `readFixedSizeLongArray` |
| `BitSet` | `VarInt len` + `len` bytes = `java.util.BitSet.toByteArray()`: **little-endian bytes**, bit *i* = byte `i/8`, bit `i%8`; trailing zero bytes trimmed (empty set = `00`). **Not** the long-array form. | `ByteBufCodecs.BIT_SET` |
| `ChunkPos` (packed) | `i64` BE of `(x & 0xFFFFFFFF) \| ((z & 0xFFFFFFFF) << 32)` | `ChunkPos.pack`, `FriendlyByteBuf.writeChunkPos`, `ChunkPos.STREAM_CODEC` |
| `List<T>` | `VarInt count` + items | `ByteBufCodecs.list()` |
| `Map<K,V>` | `VarInt count` + (key, value) pairs | `ByteBufCodecs.map` |
| `OptionalNbt` | `00` (TAG_End) = absent; else type byte `0x0A` + **nameless** compound payload. Default quota: 2 097 152 bytes, depth 512. Decoding a non-compound non-End tag fails ("Not a compound tag"). | `ByteBufCodecs.OPTIONAL_COMPOUND_TAG` → `FriendlyByteBuf.writeNbt/readNbt` |
| `Registry<T>` id | `VarInt` numeric id in that registry | `ByteBufCodecs.registry(...)` |

---

## 3. `level_chunk_with_light` (0x2E)

Source: `ClientboundLevelChunkWithLightPacket.STREAM_CODEC`, a composite in this field order:

| # | field | type | notes |
|---|---|---|---|
| 1 | `x` | `i32` | chunk X. **Plain BE int, not VarInt.** |
| 2 | `z` | `i32` | chunk Z |
| 3 | `chunkData` | `ChunkData` (§3.1) | `ClientboundLevelChunkPacketData.STREAM_CODEC` |
| 4 | `lightData` | `LightData` (§8) | `ClientboundLightUpdatePacketData.STREAM_CODEC` |

Vanilla builds it as `new ClientboundLevelChunkWithLightPacket(chunk, lightEngine, null, null)` (`PlayerChunkSender.sendChunk`). The two `null`s mean "no sky/block section filter", so light data is emitted for **every** light section.

### 3.1 `ChunkData` (`ClientboundLevelChunkPacketData`)

| # | field | type | notes |
|---|---|---|---|
| 1 | `heightmaps` | `Map<VarInt typeId, LongArray>` | §4 |
| 2 | `buffer` | `ByteArray(2 097 152)` | concatenated section data, bottom section first (§5) |
| 3 | `blockEntities` | `List<BlockEntityInfo>` | §7 |

Buffer construction (`ClientboundLevelChunkPacketData(LevelChunk)`, `calculateChunkSize`, `extractChunkData`):

```
size   = sum(section.serialized_size() for section in chunk.sections)   // bottom → top
buffer = byte[size]
for section in chunk.sections: section.write(buffer)
assert written == size      // else IllegalStateException "Didn't fill chunk buffer: expected N bytes, got M"
```

The client reads the buffer section by section in the same order (`LevelChunk.replaceWithPacketData` → `LevelChunkSection.read`). The number of sections is **not** on the wire; the client derives it from the current dimension type (§6). A buffer that is too short or too long desyncs or throws on the client. **UNVERIFIED:** the exact client error text.

The client applies the data in this order (`LevelChunk.replaceWithPacketData`):

1. clear its block entities;
2. read every section;
3. set every received heightmap (`Heightmap.setRawData`);
4. initialise light sources;
5. apply block-entity tags.

---

## 4. Heightmaps

Sources: `Heightmap`, `Heightmap.Types`, `ClientboundLevelChunkPacketData.HEIGHTMAPS_STREAM_CODEC`.

### 4.1 Wire form

```
VarInt count
repeat count:
    VarInt typeId          // Heightmap.Types.STREAM_CODEC (idMapper; an unknown id decodes as 0 = WORLD_SURFACE_WG, OutOfBoundsStrategy.ZERO)
    VarInt nLongs
    nLongs × i64 BE        // Heightmap raw SimpleBitStorage
```

### 4.2 Type ids

| id | name | usage | sent to client | "opaque" predicate |
|---|---|---|---|---|
| 0 | `WORLD_SURFACE_WG` | WORLDGEN | no | not air |
| 1 | `WORLD_SURFACE` | CLIENT | **yes** | not air (`!isAir()`) |
| 2 | `OCEAN_FLOOR_WG` | WORLDGEN | no | in `#blocks_motion_in_heightmap` |
| 3 | `OCEAN_FLOOR` | LIVE_WORLD | no | in `#blocks_motion_in_heightmap` |
| 4 | `MOTION_BLOCKING` | CLIENT | **yes** | in `#blocks_motion_in_heightmap` **or** has a non-empty fluid |
| 5 | `MOTION_BLOCKING_NO_LEAVES` | CLIENT | **yes** | in `#blocks_motion_in_heightmap_no_leaves` **or** has a non-empty fluid |

Vanilla sends exactly the types where `Types.sendToClient()` is true (`usage == CLIENT`): **1, 4, 5**. The order of entries on the wire does not matter. Vanilla collects them with `Collectors.toMap`, a hash map, so its order is not guaranteed; the decoder builds an `EnumMap`.

**Recommendation:** send all three, in ascending id order `1, 4, 5`.

### 4.3 Packing

Sources: the `Heightmap` constructor, `setHeight`, `getFirstAvailable`, `getIndex`.

| property | value |
|---|---|
| bits per entry | `ceillog2(dimension.height + 1)`; overworld (height 384) → `ceillog2(385)` = **9**; height 256 → `ceillog2(257)` = 9 |
| entry count | 256, column index = `x + z*16` (x, z local 0..15) |
| stored value | `firstAvailableY − minY`, i.e. (Y of the highest block matching the predicate) + 1 − `minY`. An empty column stores 0. |
| storage | `SimpleBitStorage` (§5.4): values per long = `floor(64 / bits)`; longs = `ceil(256 / vpl)` |
| overworld | 9 bits, 7 values per long, **37 longs** (the last long holds 4 values) |

The client checks the long count (`Heightmap.setRawData`). If `nLongs` differs from the expected count, the client logs "Ignoring heightmap data for chunk …, size does not match" and recomputes that heightmap from the blocks. So a wrong length is not fatal, but avoid it.

---

## 5. Section layout (`LevelChunkSection.write` / `read` / `getSerializedSize`)

| # | field | type | notes |
|---|---|---|---|
| 1 | `nonEmptyBlockCount` | `i16` | number of block states that are not air. `isAir()` is true for `air`, `cave_air` and `void_air`. |
| 2 | `fluidCount` | `i16` | number of block states whose `getFluidState()` is non-empty, e.g. water, lava, waterlogged blocks |
| 3 | `states` | `PalettedContainer<BlockState>` | 16×16×16 = 4096 entries, block strategy |
| 4 | `biomes` | `PalettedContainer<Holder<Biome>>` | 4×4×4 = 64 entries, biome strategy |

`serialized_size = 4 + states.serialized_size + biomes.serialized_size`.

Both counts are what `LevelChunkSection.setBlockState` and `recalcBlockCounts` maintain. A ticking-fluid count also exists, but it is server-only and is not written.

### 5.1 `PalettedContainer` wire form (`PalettedContainer.write` → `PalettedContainer.Data.write`)

| # | field | type | notes |
|---|---|---|---|
| 1 | `bits` | `u8` | `storage.getBits()`, the **in-memory** bits per entry (see §5.2) |
| 2 | `palette` | depends on the palette kind (§5.3) | |
| 3 | `data` | `FixedLongArray` | **no length prefix.** `n = ceil(entries / floor(64 / bitsInMemory))`; 0 longs when bits = 0. |

`serialized_size = 1 + palette.serialized_size + n*8` (`Data.getSerializedSize`).

Reading (`PalettedContainer.read`), which the client runs in the same shared class:

```
wireBits = readByte()
cfg      = strategy.configurationForBitCount(wireBits)
storage  = cfg.bitsInMemory == 0 ? ZeroBitStorage : SimpleBitStorage(cfg.bitsInMemory, entryCount)
palette  = cfg.createPalette(); palette.read(buf)
readFixedSizeLongArray(storage.raw)         // count = storage.raw.length, derived from bitsInMemory
```

**The long count and the packing width come from the configuration's `bitsInMemory`, not from the raw wire byte.** The encoder must pack at the width in the tables below.

### 5.2 Strategy: wire bits → configuration (`Strategy.createForBlockStates` / `createForBiomes`, `Configuration`)

`Strategy.getConfigurationForPaletteSize(n)` = `getConfigurationForBitCount(ceillog2(n))`.

**Block states** (bitsPerAxis 4, 4096 entries):

| `ceillog2(distinct)` / wire bits | configuration | palette | bits in memory = byte vanilla writes | longs |
|---|---|---|---|---|
| 0 | `Simple(single, 0)` | SingleValue | 0 | 0 |
| 1, 2, 3, 4 | `Simple(linear, 4)` | Linear (capacity 16) | **4** | 256 |
| 5 | `Simple(hashmap, 5)` | HashMap | 5 | 342 |
| 6 | `Simple(hashmap, 6)` | HashMap | 6 | 410 |
| 7 | `Simple(hashmap, 7)` | HashMap | 7 | 456 |
| 8 | `Simple(hashmap, 8)` | HashMap | 8 | 512 |
| ≥ 9 | `Global(16, wireBits)` | Global (direct) | **16** = `ceillog2(35723)` | 1024 |

**Biomes** (bitsPerAxis 2, 64 entries):

| wire bits | configuration | palette | bits in memory | longs |
|---|---|---|---|---|
| 0 | `Simple(single, 0)` | SingleValue | 0 | 0 |
| 1 | `Simple(linear, 1)` | Linear | 1 | 1 |
| 2 | `Simple(linear, 2)` | Linear | 2 | 2 |
| 3 | `Simple(linear, 3)` | Linear | 3 | 4 |
| ≥ 4 | `Global(7, wireBits)` | Global (direct) | **7** = `ceillog2(67)` with vanilla data | 8 |

Consequences:

- A block section with 2..16 distinct states is **always** sent as `bits=4` and packed at 4 bits. Sending `bits=2` with 2-bit packing desyncs the reader, which would expect 4-bit storage and 256 longs.
- For the direct form, vanilla writes `bits = bitsInMemory` (16 for blocks, 7 for biomes), because `Data.write` writes `storage.getBits()`. Any wire value ≥ 9 (blocks) or ≥ 4 (biomes) would read the same way, but **send exactly 16 / 7**.
- The biome direct width depends on the size of the **synced** biome registry (`ceillog2(size)`). 67 → 7 bits. A datapack with more than 128 biomes → 8 bits, still 8 longs (`ceil(64/8)` = 8). With 129–256 biomes the width is 8; recompute it from the registry you actually send.

### 5.3 Palette encodings

| kind | wire | source |
|---|---|---|
| SingleValue | `VarInt globalId` | `SingleValuePalette.write` (throws if uninitialised) |
| Linear | `VarInt n` + `n × VarInt globalId` | `LinearPalette.write` / `read` |
| HashMap | `VarInt n` + `n × VarInt globalId` (in palette-index order) | `HashMapPalette.write` / `read` |
| Global | *nothing* (0 bytes) | `GlobalPalette` (serialized size 0) |

The data array stores **palette indices** for Linear/HashMap and **global ids** for Global. Vanilla never compacts on write (`PalettedContainer.write` delegates straight to `Data.write`). A palette can therefore contain entries no longer used, and the client accepts that.

The client rejects unknown global ids (`IdMap.byIdOrThrow`): the shared implementation throws `IllegalArgumentException("No value with id N")`. That the client surfaces this text unchanged is not checked in client-only code.

### 5.4 Bit storage (`SimpleBitStorage`), shared by heightmaps and containers

```
vpl            = 64 / bits                 // integer division
longs          = ceil(count / vpl)
long index     = i / vpl
bit offset     = (i % vpl) * bits          // LSB first
value          = (raw[i / vpl] >> offset) & ((1 << bits) - 1)
```

Values **never span two longs**. The unused high bits of each long are 0. A long count other than `ceil(count/vpl)` throws `InitializationException("Invalid length given for storage …")`.

Entry index inside a container (`Strategy.getIndex`):

```
blocks: i = ((y << 4) | z) << 4 | x        // y,z,x local 0..15
biomes: i = ((y << 2) | z) << 2 | x        // quart coords 0..3 (block >> 2)
```

So entries 0..255 of a block container form the bottom layer (y = 0), with x varying fastest.

---

## 6. Global palette sizes and section counts

### 6.1 Global ids

| registry | size | ids come from | M1 values |
|---|---|---|---|
| block state | **35 723** | `reports/blocks.json` → `states[].id` (static and built-in, not datapack-dependent) | `air` 0 · `grass_block[snowy=true]` 8 · `grass_block[snowy=false]` **9** (default) · `dirt` 10 · `bedrock` 88 · `water[level=0]` 89 · `void_air` 18649 · `cave_air` 18650 |
| biome | **67** (vanilla) | index in the `worldgen/biome` `registry_data` list sent during configuration. The list is sorted by Identifier, path first, then namespace (see 02-configuration.md §8). | `plains` = **41** · `the_void` = 59 · `badlands` = 0 |
| block_entity_type | 49 | `reports/registries.json` → `protocol_id` | `furnace` 0, `chest` 1, … |

The full biome id table (vanilla data):

| id | biome | id | biome | id | biome |
|---|---|---|---|---|---|
| 0 | badlands | 23 | frozen_ocean | 46 | snowy_beach |
| 1 | bamboo_jungle | 24 | frozen_peaks | 47 | snowy_plains |
| 2 | basalt_deltas | 25 | frozen_river | 48 | snowy_slopes |
| 3 | beach | 26 | grove | 49 | snowy_taiga |
| 4 | birch_forest | 27 | ice_spikes | 50 | soul_sand_valley |
| 5 | cherry_grove | 28 | jagged_peaks | 51 | sparse_jungle |
| 6 | cold_ocean | 29 | jungle | 52 | stony_peaks |
| 7 | crimson_forest | 30 | lukewarm_ocean | 53 | stony_shore |
| 8 | dappled_forest | 31 | lush_caves | 54 | sulfur_caves |
| 9 | dark_forest | 32 | mangrove_swamp | 55 | sunflower_plains |
| 10 | deep_cold_ocean | 33 | meadow | 56 | swamp |
| 11 | deep_dark | 34 | mushroom_fields | 57 | taiga |
| 12 | deep_frozen_ocean | 35 | nether_wastes | 58 | the_end |
| 13 | deep_lukewarm_ocean | 36 | ocean | 59 | the_void |
| 14 | deep_ocean | 37 | old_growth_birch_forest | 60 | warm_ocean |
| 15 | desert | 38 | old_growth_pine_taiga | 61 | warped_forest |
| 16 | dripstone_caves | 39 | old_growth_spruce_taiga | 62 | windswept_forest |
| 17 | end_barrens | 40 | pale_garden | 63 | windswept_gravelly_hills |
| 18 | end_highlands | **41** | **plains** | 64 | windswept_hills |
| 19 | end_midlands | 42 | river | 65 | windswept_savanna |
| 20 | eroded_badlands | 43 | savanna | 66 | wooded_badlands |
| 21 | flower_forest | 44 | savanna_plateau | | |
| 22 | forest | 45 | small_end_islands | | |

Biome ids are **dynamic**. Do not hard-code 41: derive it from the same sorted list you send in `registry_data`.

### 6.2 Sections per dimension type

Sources: `DimensionType` (JSON in `generated/data/minecraft/dimension_type/*.json`), `LevelHeightAccessor.getSectionsCount` / `getMinSectionY`.

```
sectionsCount = height / 16
minSectionY   = min_y >> 4           // floor division
sections are sent for sectionY in minSectionY .. minSectionY + sectionsCount - 1, bottom first
```

| dimension type | min_y | height | logical_height | has_skylight | has_ceiling | sections | minSectionY | light sections |
|---|---|---|---|---|---|---|---|---|
| `minecraft:overworld` | −64 | 384 | 384 | yes | no | **24** | −4 | 26 |
| `minecraft:overworld_caves` | −64 | 384 | 384 | yes | yes | 24 | −4 | 26 |
| `minecraft:the_end` | 0 | 256 | 256 | yes | no | 16 | 0 | 18 |
| `minecraft:the_nether` | 0 | 256 | 128 | **no** | yes | 16 | 0 | 18 |

Constraints that apply to a custom dimension type (`DimensionType` codec validation):

- codec ranges: `min_y` ∈ [−2032, 2031], `height` ∈ [16, 4064], `logical_height` ∈ [0, 4064];
- `height` is a multiple of 16 ("height has to be multiple of 16");
- `min_y` is a multiple of 16 ("min_y has to be a multiple of 16");
- `min_y + height` ≤ 2032 (`MAX_Y + 1`; "min_y + height cannot be higher than: 2032");
- `logical_height` ≤ `height` ("logical_height cannot be higher than height");
- the overall build-limit constants are `Y_SIZE` = 4064, `MIN_Y` = −2032 and `MAX_Y` = 2031.

The section count the client uses is the one for the dimension type named in the play `login` / `respawn` packet. Sending a buffer for a different count desyncs.

---

## 7. Block entities (`ClientboundLevelChunkPacketData.BlockEntityInfo`)

| # | field | type | notes |
|---|---|---|---|
| 1 | `packedXZ` | `i8` | `(x & 15) << 4 \| (z & 15)` (local coords). Client unpacks `x = packed >> 4 & 15`, `z = packed & 15`. |
| 2 | `y` | `i16` | **absolute** block Y |
| 3 | `type` | `VarInt` | `block_entity_type` registry id (`ByteBufCodecs.registry(Registries.BLOCK_ENTITY_TYPE)`) |
| 4 | `tag` | `OptionalNbt` | `BlockEntity.getUpdateTag(registryAccess)`. An **empty** compound is sent as absent (`00`). |

On the client (`LevelChunk.replaceWithPacketData` → block-entity pass), a tag is applied only if:

- a block entity of that position exists after the sections are loaded (it is created from the block state);
- the tag is non-null;
- the type matches.

So a block-entity entry alone does not create a block. M1 flat chunks send an empty list (`00`).

---

## 8. Light data (`ClientboundLightUpdatePacketData`)

### 8.1 Wire form

| # | field | type | notes |
|---|---|---|---|
| 1 | `skyYMask` | `BitSet` | bit *i* set → a sky array for light section *i* follows in field 5 |
| 2 | `blockYMask` | `BitSet` | bit *i* set → a block array for light section *i* follows in field 6 |
| 3 | `emptySkyYMask` | `BitSet` | bit *i* set → sky section *i* is present and all zero |
| 4 | `emptyBlockYMask` | `BitSet` | bit *i* set → block section *i* is present and all zero |
| 5 | `skyUpdates` | `List<ByteArray(2048)>` | one array per set bit of `skyYMask`, ascending *i* |
| 6 | `blockUpdates` | `List<ByteArray(2048)>` | one array per set bit of `blockYMask`, ascending *i* |

Each array is `VarInt 2048` (`80 10`) + 2048 bytes. The decoder allows ≤ 2048, but the client's `DataLayer(byte[])` constructor requires **exactly 2048** ("DataLayer should be 2048 bytes not: N"). **UNVERIFIED:** that the client builds its DataLayer through that constructor; this is inferred from the shared class.

### 8.2 Light section index

Source: `LevelLightEngine.getLightSectionCount` / `getMinLightSection`.

```
lightSectionCount = sectionsCount + 2          // one extra below, one extra above
minLightSection   = minSectionY - 1
light index i     ↔ sectionY = minLightSection + i
```

Overworld: 26 light sections. Index 0 = section −5 (below the world), index 1 = section −4 (y −64..−49), index 24 = section 19 (y 304..319), index 25 = section 20 (above the world).

### 8.3 How vanilla fills it

Source: the `ClientboundLightUpdatePacketData(ChunkPos, LevelLightEngine, BitSet skyFilter, BitSet blockFilter)` constructor and `prepareSectionData`.

```
for i in 0 .. lightSectionCount-1:
    if skyFilter   == null || skyFilter[i]:   prepare(SKY,   i, skyYMask,   emptySkyYMask,   skyUpdates)
    if blockFilter == null || blockFilter[i]: prepare(BLOCK, i, blockYMask, emptyBlockYMask, blockUpdates)

prepare(layer, i, mask, emptyMask, out):
    d = engine(layer).dataLayer(SectionPos(chunk, minLightSection + i))
    if d == null:      nothing                      // neither bit set
    elif d.isEmpty():  emptyMask.set(i)             // isEmpty = no array allocated AND default value 0
    else:              mask.set(i); out.add(copy of d.getData())   // a lazily-filled layer is expanded to 2048 bytes
```

A section has at most one of the two bits (`mask` or `emptyMask`) per layer. Setting both is undefined. **UNVERIFIED** client behaviour; never do it.

For a dimension with `has_skylight = false` (the nether) the sky engine is absent, so vanilla sends all sky masks empty and no sky arrays. Verified: with a null sky engine, `LevelLightEngine.getLayerListener(SKY)` returns the dummy listener, whose data-layer lookup returns `null` for every section, so neither sky bit is ever set.

### 8.4 `DataLayer` layout (`DataLayer`)

| property | value |
|---|---|
| size | 2048 bytes = 4096 nibbles |
| index | `i = y << 8 \| z << 4 \| x` (local 0..15) |
| byte / nibble | byte `i >> 1`; **even `i` → low nibble**, odd `i` → high nibble |
| value range | 0..15 |
| "filled" layer | `getData()` on a layer without an array returns 2048 bytes, each `packFilled(default)` = `default \| default << 4` |

### 8.5 What the client does with each state

Derived from the shared `SkyLightSectionStorage.getLightValue` and `BlockLightSectionStorage.getLightValue`; the client-side ingestion itself is **UNVERIFIED**.

| layer | mask bit | empty bit | neither |
|---|---|---|---|
| sky | stores the array | stores an all-zero layer | no layer. A lookup walks **up** through sections until it finds a stored layer, and returns **15** once it reaches the column's top section (`topSections`). |
| block | stores the array | stores an all-zero layer | no layer → reads 0 |

The "walk up / 15 above top" rule makes a compact encoding possible: omit fully lit sky sections above the terrain. It depends on the client's notion of the column's top section. **Recommendation for M1:** be explicit (variant A′ in §12.6).

---

## 9. Other chunk-related packets

### 9.1 `light_update` (0x31) — `ClientboundLightUpdatePacket`

| # | field | type | notes |
|---|---|---|---|
| 1 | `x` | `VarInt` | **VarInt**, unlike the chunk packet |
| 2 | `z` | `VarInt` | |
| 3 | `lightData` | `LightData` (§8.1) | usually built with filters, so only changed sections are included |

Not needed for M1 static terrain.

### 9.2 `forget_level_chunk` (0x26) — `ClientboundForgetLevelChunkPacket.write`

| # | field | type | notes |
|---|---|---|---|
| 1 | `pos` | `i64` | `ChunkPos.pack(x, z)` = `(x & 0xFFFFFFFF) \| ((z & 0xFFFFFFFF) << 32)` |

Because the value is written BE, **z comes first on the wire, then x**. Example: x = 1, z = −2 → `ff ff ff fe 00 00 00 01`.

Vanilla sends it only from `PlayerChunkSender.dropChunk`. If the chunk was still **pending** (queued but not yet sent), vanilla just removes it from the queue and sends nothing. The packet is also skipped when the player is dead (`player.isAlive()` false).

### 9.3 `chunks_biomes` (0x0D) — `ClientboundChunksBiomesPacket`

```
List<ChunkBiomeData>:
    i64      pos       // ChunkPos.pack, as in §9.2
    ByteArray(2 097 152) buffer   // every section's biome PalettedContainer (§5.1), bottom → top, nothing else
```

The server-side writer checks that it filled exactly the computed size; otherwise it fails with "Didn't fill biome buffer: expected N bytes, got M".

Used to re-send biomes after `/fillbiome`. Not needed for M1.

### 9.4 Batch packets

| packet | body | source |
|---|---|---|
| CB `chunk_batch_start` (0x0C) | empty | `ClientboundChunkBatchStartPacket.INSTANCE` |
| CB `chunk_batch_finished` (0x0B) | `VarInt batchSize` (number of chunk packets since the start) | `ClientboundChunkBatchFinishedPacket` |
| SB `chunk_batch_received` (0x0B) | `f32 desiredChunksPerTick` | `ServerboundChunkBatchReceivedPacket`, handled by `ServerGamePacketListenerImpl` → `PlayerChunkSender.onChunkBatchReceivedByClient` |

### 9.5 Center / radius

| packet | body | source |
|---|---|---|
| CB `set_chunk_cache_center` (0x60) | `VarInt x`, `VarInt z` (chunk coords) | `ClientboundSetChunkCacheCenterPacket` |
| CB `set_chunk_cache_radius` (0x61) | `VarInt radius` | `ClientboundSetChunkCacheRadiusPacket` |
| CB `game_event` (0x27) | `u8 event`, `f32 param`. Event **13** = `LEVEL_CHUNKS_LOAD_START`, param 0.0. | `ClientboundGameEventPacket` |

On join, the radius is carried by the play `login` packet's `chunkRadius` (= server view distance). `set_chunk_cache_radius` is sent only when the view distance changes later. **UNVERIFIED:** the client discards chunks outside `center ± radius`. That is why `set_chunk_cache_center` must precede chunks for a non-origin spawn.

`game_event 13` is the event that, on the client, ends the "loading terrain" screen once the chunk under the player has arrived. **UNVERIFIED** client logic.

---

## 10. Send order and flow control

### 10.1 Join sequence (chunk-relevant part)

Source: `PlayerList.placeNewPlayer`, `PlayerList.sendLevelInfo`, `ChunkMap`.

```
CB login                         (dimension type, chunkRadius = server view distance, …)
… abilities, recipes, etc. (see the join doc)
sendLevelInfo:
    CB initialize_border, CB set_time / clock, CB set_default_spawn_position
    [CB game_event rain start/levels if raining]
    CB game_event(13 LEVEL_CHUNKS_LOAD_START, 0.0)
level.addNewPlayer → ChunkMap tracking update:
    CB set_chunk_cache_center(cx, cz)      // sent when the center differs from the previous view (always on first join)
    every chunk in the new view → pending set
each server tick (MinecraftServer tick, "send chunks" step):
    PlayerChunkSender.sendNextChunks(player)
```

### 10.2 Tracking view (`ChunkTrackingView`, `ChunkMap.getPlayerViewDistance`)

```
playerVd = clamp(requestedViewDistance, 2, serverViewDistance)   // requestedViewDistance comes from client_information; default 2
serverViewDistance is clamped to 2..32

contains(cx, cz):            // includeNeighbors = true, buffer 2
    dx = max(0, |cx - centerX| - 2)
    dz = max(0, |cz - centerZ| - 2)
    return dx*dx + dz*dz < vd*vd
iteration box: center ± (vd + 1), x outer loop, z inner loop
```

Chunks tracked per view distance:

| vd | 2 | 3 | 8 | 10 | 12 | 16 | 32 |
|---|---|---|---|---|---|---|---|
| chunks | 49 | 81 | 329 | 473 | 637 | 1057 | 3725 |

When the view changes (`ChunkMap.applyChunkTrackingView`):

1. send `set_chunk_cache_center` if the center changed;
2. run `ChunkTrackingView.difference(prev, next)`:
   - overlapping boxes: scan the union box (x outer, z inner) and mark entering chunks pending / drop leaving ones;
   - otherwise: drop everything in `prev`, then mark everything in `next`.

So `forget_level_chunk` packets go out in that scan order, interleaved with no chunk packets (chunks only go out in `sendNextChunks`).

### 10.3 `PlayerChunkSender` (pseudo-code)

```
const MIN = 0.01, MAX = 64.0, START = 9.0, MAX_UNACKED = 10
state: pending: set<ChunkPos>, desired = 9.0, quota = 0.0, unacked = 0, maxUnacked = 1

every tick (sendNextChunks):
    if unacked >= maxUnacked: return
    quota = min(quota + desired, max(1.0, desired))
    if quota < 1.0 or pending.empty: return
    n = floor(quota)
    if !memoryConnection and pending.size > n:
        batch = the n pending chunks with the smallest distanceSquared(playerChunk)   // Guava Comparators.least
    else:
        batch = all pending chunks, sorted by distanceSquared ascending
    (chunks not yet loaded are skipped and stay pending)
    remove batch from pending
    if batch.empty: return
    unacked += 1
    send chunk_batch_start
    for c in batch: send level_chunk_with_light(c)
    send chunk_batch_finished(batch.size)
    quota -= batch.size

on chunk_batch_received(f):
    unacked = max(0, unacked - 1)
    desired = isNaN(f) ? 0.01 : clamp(f, 0.01, 64.0)
    if unacked == 0: quota = 1.0
    maxUnacked = 10
```

`distanceSquared` = `dx² + dz²` in chunk coordinates from the player's current chunk.

Effect on join: the first tick sends **one batch of 9 nearest chunks**. Then nothing more is sent until the client acks (maxUnacked = 1). After the first ack, up to 10 batches can be in flight, at the client-requested rate.

Within a batch, `Comparators.least` returns the k smallest elements in **ascending** order. Verified against the bundled Guava 33.6.0: its collector finishes with `TopKSelector.topK`, which sorts the selected elements. Ties are in unspecified order, because the selection's partitioning is unstable. The client does not depend on the order.

---

## 11. Encoder rules (summary for the Rust implementation)

1. **Section bits**: `k = distinct states in the section`.
   - Blocks: `k == 1` → `00` + VarInt id, no longs. `k ≤ 16` → `04`, Linear palette, 256 longs at 4 bits. `k ≤ 256` → `ceillog2(k)` (5..8), palette, HashMap-style longs. Otherwise `10` (16), no palette, 1024 longs at 16 bits, global ids.
   - Biomes: `k == 1` → `00` + id. `k ≤ 8` → `ceillog2(k)` (1..3), Linear palette. Otherwise `07`, direct, 8 longs at 7 bits (more if the registry has over 128 biomes; recompute).
2. **No length prefix** on container long arrays. Heightmap long arrays **do** have a VarInt length.
3. **Pre-compute the buffer size** and write `VarInt size` before the sections. Sizes are deterministic (§5.1); our encoder can write into a `Vec` and prefix afterwards.
4. **Counts**: `nonEmptyBlockCount` excludes all three air variants. `fluidCount` counts states with a fluid.
5. **Heightmaps**: send types 1, 4, 5. For each, use `ceillog2(height+1)` bits and `ceil(256 / (64 / bits))` longs, and store `topY + 1 − minY`.
6. **Light**: iterate `0..sectionsCount+2`, sky before block per index, and use BitSet bytes LE with trailing zeros trimmed. Arrays are exactly 2048 bytes.
7. **Biome ids** come from the registry list we sent in configuration. Block-state ids come from `blocks.json`.
8. Send `set_chunk_cache_center` before the first chunk, and wrap chunks in `chunk_batch_start` / `chunk_batch_finished(n)`. Honour `chunk_batch_received`, or at least do not flood: vanilla clients compute their desired rate from batch timings.

---

## 12. Worked example — superflat chunk (0, 0), overworld

World:

| y | block | global id |
|---|---|---|
| −64 | `bedrock` | 88 (`0x58`) |
| −63, −62 | `dirt` | 10 (`0x0A`) |
| −61 | `grass_block[snowy=false]` | 9 (`0x09`) |
| −60 .. 319 | `air` | 0 |

The biome everywhere is `plains` = 41 (`0x29`). The chunk has no block entities and no block light. Sky light is full (15) above the grass.

All bytes below were produced by an independent scratch generator (§12.8) and cross-checked.

### 12.1 Heightmaps

- Highest non-air block: y −61 → stored `−61 + 1 − (−64) = 4`.
- The tags `#blocks_motion_in_heightmap` and `#blocks_motion_in_heightmap_no_leaves` resolve through `#blocks_motion` / `#blocks_motion_no_leaves`, with 1000 and 986 blocks respectively. Both include `bedrock`, `dirt` and `grass_block`, and neither includes `air`. So all three sent heightmaps hold **4** in every column.
- Packing: 9 bits, 7 per long, 37 longs.
  - Longs 0..35 = `Σ 4 << 9k (k = 0..6)` = **`0x0100804020100804`** (72 198 606 942 111 748).
  - Long 36 (4 values) = **`0x0000000020100804`** (537 921 540).
- One map entry = `VarInt type` (1) + `VarInt 37` = `25` (1) + 296 = **298 bytes**. Whole map = `03` + 3 × 298 = **895 bytes**.

### 12.2 Section 0 (sectionY −4, y −64..−49)

| bytes | meaning |
|---|---|
| `04 00` | nonEmptyBlockCount = 1024 (256 bedrock + 512 dirt + 256 grass) |
| `00 00` | fluidCount = 0 |
| `04` | bits = 4 (4 distinct states → Linear, 4 bits) |
| `04` | palette length 4 |
| `00 58 0a 09` | palette: air(0), bedrock(88), dirt(10), grass(9) → indices 0, 1, 2, 3 |
| 256 × i64 | entry `i = y<<8 \| z<<4 \| x`, 16 entries per long |
| `00 29` | biomes: bits 0, single value 41 |

The 256 longs:

| longs | value | layers |
|---|---|---|
| 0..15 | `0x1111111111111111` | y=0 → index 1 (bedrock) |
| 16..47 | `0x2222222222222222` | y=1,2 → index 2 (dirt) |
| 48..63 | `0x3333333333333333` | y=3 → index 3 (grass) |
| 64..255 | `0x0000000000000000` | y=4..15 → index 0 (air) |

Size: 4 + (1 + 5 + 2048) + 2 = **2060 bytes**.

The palette order matches the order in which a flat generator first places each state. Vanilla's actual order is **UNVERIFIED**; any order is valid if the indices match.

### 12.3 Sections 1..23 (all air, plains)

`00 00  00 00  00 00  00 29` (8 bytes each): count 0, fluid 0, block bits 0 + air id 0, biome bits 0 + id 41. 23 × 8 = 184 bytes.

Buffer = 2060 + 184 = **2244 bytes**, so the length prefix is VarInt 2244 = **`c4 11`**.

### 12.4 Chunk part offsets

Offsets are into the packet body, after the packet-id byte `2e`.

| offset | bytes | field |
|---|---|---|
| 0–3 | `00 00 00 00` | x = 0 (`i32`) |
| 4–7 | `00 00 00 00` | z = 0 (`i32`) |
| 8 | `03` | heightmap count |
| 9 | `01` | type WORLD_SURFACE |
| 10 | `25` | 37 longs |
| 11–306 | 296 bytes | longs |
| 307–604 | 298 bytes | type `04` MOTION_BLOCKING, `25`, longs |
| 605–902 | 298 bytes | type `05` MOTION_BLOCKING_NO_LEAVES, `25`, longs |
| 903–904 | `c4 11` | buffer length 2244 |
| 905–908 | `04 00 00 00` | section 0 counts |
| 909 | `04` | bits |
| 910 | `04` | palette length |
| 911–914 | `00 58 0a 09` | palette |
| 915–2962 | 2048 bytes | 256 longs |
| 2963–2964 | `00 29` | section 0 biomes |
| 2965–3148 | 23 × 8 bytes | empty sections |
| 3149 | `00` | block-entity count |
| 3150… | | light data (§12.6) |

The chunk part (x, z, heightmaps, buffer, block entities) is **3150 bytes**.

### 12.5 Hex excerpts

These cover the packet start (id included) and the body.

```
packet  2e 00 00 00 00 00 00 00 00 03 01 25 01 00 80 40   ← id, x, z, count, type 1, 37, long0 starts
body    00000  00 00 00 00 00 00 00 00 03 01 25 01 00 80 40 20
        00016  10 08 04 01 00 80 40 20 10 08 04 01 00 80 40 20
        00290  04 01 00 80 40 20 10 08 04 00 00 00 00 20 10 08   ← long 35, long 36 of map 1
        00306  04 04 25 01 00 80 40 20 10 08 04 01 00 80         ← type 4 at 307
        00896  00 00 00 20 10 08 04 c4 11 04 00 00 00 04 04 00   ← end of map 3, buffer len, section 0
        00912  58 0a 09 11 11 11 11 11 11 11 11 11 11 11 11 11
        03130  00 00 29 00 00 00 00 00 00 00 29 00 00 00 00 00
        03146  00 00 29 00 04 fe ff ff 03 00 01 01 04 ff ff ff   ← BE count at 3149, light at 3150 (variant A′)
        03162  03 19 80 10 00 00 00 00 00 00 00 00 00
```

### 12.6 Light variants

Sky arrays used:

- `L1` = light index 1 (section −4). Layers y=0..3 are solid, so sky = 0: nibbles 0..1023 → **512 × `00`**. Layers y=4..15 have sky 15 → **1536 × `ff`**.
- `FULL` = 2048 × `ff`.
- `ZERO` = 2048 × `00`.

| variant | skyYMask | blockYMask | emptySky | emptyBlock | sky arrays | light bytes | packet bytes (id + body, uncompressed) | zlib (default level) |
|---|---|---|---|---|---|---|---|---|
| **A′ (recommended)** | bits 1..25 → `04 fe ff ff 03` | `00` | {0} → `01 01` | bits 0..25 → `04 ff ff ff 03` | 25: `L1`, then 24 × `FULL` | 51 265 | **54 416** | 227 |
| A | bits 1..25 | `00` | {0} | `00` (block left absent → reads 0) | as A′ | 51 261 | 54 412 | 221 |
| B (guess at vanilla) | {0,1,2} → `01 07` | `00` | `00` | {0,1,2} → `01 07` | 3: `ZERO`, `L1`, `FULL` | 6 158 | 9 309 | — |
| Compact | {1,2} | `00` | {0} | `00` | 2: `L1`, `FULL` | 4 108 | 7 259 | 113 |

Light-data head bytes:

```
A′: 04 fe ff ff 03 | 00 | 01 01 | 04 ff ff ff 03 | 19 | 80 10 | 00 × 512, ff × 1536 | 80 10 ff × 2048 … (×24) | 00
B : 01 07 | 00 | 00 | 01 07 | 03 | 80 10 00 × 2048 | 80 10 L1 | 80 10 FULL | 00
```

The final `00` of each line is the empty `blockUpdates` list.

Notes:

- Index 0 (section −5, below the world) in A/A′ is sent as *empty sky*. It sits under solid ground, so 0 is the physically correct value.
- Index 25 (section 20, above the world) is fully lit.
- **UNVERIFIED:** which of these vanilla 26.3 actually emits for a freshly generated superflat chunk. That depends on which sky `DataLayer`s the server light engine keeps after initial lighting; `SkyLightSectionStorage` only allocates layers near non-empty sections. A section gets a layer once it, or any of its 26 neighbours, holds data; below the top, a new sky layer copies the first stored layer above it, and at or above the top it starts as all-15. That supports B's mask shape {0, 1, 2}, but not its exact contents. Capture with a real `server-26.3.jar` to settle it. All variants render identically if the §8.5 semantics hold. A′ does not rely on the "walk up" rule at all.

### 12.7 Totals

- Packet (variant A′), uncompressed: `2e` + 3150 + 51 265 = **54 416 bytes**.
- With compression on, the frame is `VarInt packetLength` + `VarInt dataLength = 54416` (`90 a9 03`) + the zlib stream.

### 12.8 Generator pseudo-code (how the bytes above were produced)

```
fn pack(values, bits) -> Vec<u64>:
    vpl = 64 / bits; out = zeros(ceil(len(values)/vpl))
    for i, v in values: out[i / vpl] |= v << ((i % vpl) * bits)

fn bitset(bits) -> bytes:
    n = big integer with those bits set
    b = n as little-endian bytes, minimal length (0 bytes if n == 0)
    return varint(len(b)) ++ b

heightmaps = varint(3) ++ for t in [1,4,5]: varint(t) ++ varint(37) ++ be64s(pack([4]*256, 9))
s0 = be16(1024) ++ be16(0) ++ u8(4) ++ varint(4) ++ varints([0,88,10,9])
     ++ be64s(pack([1]*256 ++ [2]*512 ++ [3]*256 ++ [0]*3072, 4))
     ++ u8(0) ++ varint(41)
empty = be16(0) ++ be16(0) ++ u8(0) ++ varint(0) ++ u8(0) ++ varint(41)
buf = s0 ++ empty*23
chunk = be32(0) ++ be32(0) ++ heightmaps ++ varint(len(buf)) ++ buf ++ varint(0)
light = bitset(1..=25) ++ bitset({}) ++ bitset({0}) ++ bitset(0..=25)
        ++ varint(25) ++ (varint(2048) ++ L1) ++ 24 × (varint(2048) ++ FULL)
        ++ varint(0)
packet = varint(0x2E) ++ chunk ++ light
```

Rust unit tests should assert the sizes (895 / 2060 / 2244 / 3150 / 54 416) and the hex excerpts above.

---

## 13. UNVERIFIED items

1. Which sky/block `DataLayer`s vanilla holds, and therefore sends, for a freshly generated superflat chunk (§12.6 variant A vs B vs other). Needs a packet capture from a real 26.3 server.
2. Client semantics of light sections with **neither** bit set (sky: walk up, then 15 above the top section; block: 0). Derived from the shared `*LightSectionStorage` classes only.
3. ~~Direct-palette wire bits other than 16/7.~~ Resolved at the shared-class level: `PalettedContainer.read` maps any wire bits ≥ 9 / ≥ 4 to `Global(bitsInMemory, wireBits)` and sizes the long array from `bitsInMemory`, so the value read is 16 / 7 bits. Still send exactly 16 / 7.
4. The order of Linear/HashMap palette entries vanilla produces; it depends on insertion order. The client does not care.
5. ~~`Comparators.least` order.~~ Resolved: ascending (bundled Guava 33.6.0 sorts the top-k result). Tie order remains unspecified; the client does not depend on it.
6. Biome id stability with custom datapacks. Ids are recomputed from the sorted synced registry, and the direct biome width is `ceillog2(size)`.
7. Client error texts. Partially resolved from shared classes: unknown palette id → "No value with id N"; light array → "DataLayer should be 2048 bytes not: N"; a heightmap of the wrong length only logs a warning and is recomputed. Whether the client shows these unchanged, and the text for a truncated section buffer, are unverified.
8. Client discarding chunks outside `center ± radius`, and client handling of `game_event 13` (loading-screen exit).
9. ~~Sky light for dimensions without skylight.~~ Resolved (§8.3): all sky masks empty, no sky arrays.

## Verification log

Re-derived against the 26.3 decompiled sources and `generated/` reports (protocol 777). Every packet id, field layout, block-state id, block-entity-type id, biome id (67 entries), dimension-type value, `PlayerChunkSender` / `ChunkTrackingView` rule and size constant in this file matched. No factual errors were found. Changes:

- §5.3: the unknown-palette-id error text is now stated ("No value with id N", shared `IdMap.byIdOrThrow`).
- §6.2: added the missing `logical_height ≤ height` rule, the codec ranges, and the exact validation messages.
- §8.3: the sky-less dimension behaviour is now verified (the dummy layer listener returns `null`).
- §9.3: added the biome-buffer size-check error text.
- §10.3: `Comparators.least` ascending order is now verified against the bundled Guava 33.6.0.
- §12.6: added the sky-layer allocation rule, which supports variant B's mask shape.
- §13: items 3, 5 and 9 are resolved; item 7 is partially resolved; items 1, 2, 4, 6 and 8 stay open (they need a client-side check or a packet capture).
