# 00 — Wire primitives (Java Edition 26.3, protocol 777)

Status: Milestone 1 reference. Target: game version 26.3, protocol `777`, world_version `5023`, data pack format `121`.

Source of truth: the decompiled 26.3 client/server source in `mc-reference/vanilla/src/net/minecraft/` and the datagen reports in `generated/reports/` (`packets.json`, `registries.json`). Every layout below cites the class (and, where useful, the member and approximate line) it was derived from. The text describes behaviour in our own words. It does not reproduce Java source.

Anything not proven from source is marked **UNVERIFIED:**.

Paths are relative to `net/minecraft/` unless they say otherwise.

---

## 0. Conventions

| item | rule | source |
|---|---|---|
| Byte order | Big-endian for every fixed-width integer and float. | Netty `ByteBuf` defaults, used by `network/codec/ByteBufCodecs` |
| Field order | `StreamCodec.composite(...)` writes and reads fields in the order they are declared. Packet records are read field-by-field with no padding and no alignment. | `network/codec/StreamCodec.composite` |
| Registry context | Codecs typed on `RegistryFriendlyByteBuf` need the synced registries; codecs typed on `ByteBuf` / `FriendlyByteBuf` are context-free. | `network/RegistryFriendlyByteBuf` |
| "Codec over NBT" | Several values (text components, some item components) are encoded as a DFU `Codec` run through `NbtOps` (or `RegistryOps` wrapping `NbtOps`), and the resulting tag is written as network NBT (§14). | `ByteBufCodecs.fromCodec`, `fromCodecWithRegistries`, `fromCodecTrusted` (≈ lines 361–410) |
| Trusted vs untrusted | `*TRUSTED*` codecs decode NBT with an unlimited accounter (no byte quota); the normal ones use the 2 MiB default quota (§14.5). | `ByteBufCodecs.TRUSTED_TAG`, `NbtAccounter.unlimitedHeap` |
| Optional DFU fields | `optionalFieldOf(name, default)` **omits** the key when the value equals the default. `optionalFieldOf(name)` omits it when empty. A `lenientOptionalFieldOf` field also treats an unparsable value as absent when decoding. | DFU `MapCodec` |

Hex examples are written as space-separated lowercase bytes.

---

## 1. VarInt / VarLong

Sources: `network/VarInt`, `network/VarLong`, `ByteBufCodecs.VAR_INT` / `VAR_LONG`.

Both are little-endian base-128 (LEB128) **without** zigzag. Each byte carries 7 data bits, least-significant group first. Bit 7 (`0x80`) means another byte follows. Negative numbers are encoded as their two's-complement unsigned bit pattern, so they always use the maximum length.

| type | Rust | max bytes | decode error |
|---|---|---|---|
| VarInt | `i32` (encode as `u32`) | 5 | more than 5 bytes → "VarInt too big" |
| VarLong | `i64` (encode as `u64`) | 10 | more than 10 bytes → "VarLong too big" |

Decoding: accumulate `(b & 0x7f) << (7*i)`. Stop at the first byte whose `0x80` bit is clear. Reject if the byte index would reach the maximum. The 5th byte of a VarInt may carry up to 4 extra bits (`0x0f` for -1). Vanilla does not reject them; the high bits are simply shifted out.

Encoding: while `v & !0x7f != 0`, emit `(v & 0x7f) | 0x80` and do `v >>>= 7` (logical shift). Then emit `v`.

Size helper (`VarInt.getByteSize`): 1..=5 bytes, by the highest set bit.

### Examples (VarInt)

| value | bytes |
|---|---|
| 0 | `00` |
| 1 | `01` |
| 127 | `7f` |
| 128 | `80 01` |
| 255 | `ff 01` |
| 300 | `ac 02` |
| 25565 | `dd c7 01` |
| 2097151 | `ff ff 7f` |
| 2147483647 | `ff ff ff ff 07` |
| -1 | `ff ff ff ff 0f` |
| -2147483648 | `80 80 80 80 08` |

### Examples (VarLong)

| value | bytes |
|---|---|
| 0 | `00` |
| -1 | `ff ff ff ff ff ff ff ff ff 01` |
| `i64::MAX` | `ff ff ff ff ff ff ff ff 7f` |
| `i64::MIN` | `80 80 80 80 80 80 80 80 80 01` |

---

## 2. String (UTF-8, VarInt-prefixed)

Sources: `network/Utf8String.read` / `write`, `ByteBufCodecs.stringUtf8(max)`, `ByteBufCodecs.STRING_UTF8` (≈ line 184), `FriendlyByteBuf.readUtf` / `writeUtf`.

| field | type | notes |
|---|---|---|
| length | VarInt | Byte length of the UTF-8 payload, **not** the char count. |
| data | `u8[length]` | Standard UTF-8. Vanilla encodes with Java's UTF-8 encoder, so lone surrogates become `?`. |

`max` is a limit in **UTF-16 code units** (Java `char`s). Both directions check it.

Decode, in order:
1. Read VarInt `L`.
2. If `L > max * 3` → error ("The received encoded string buffer length is longer than maximum allowed (L > 3*max)").
3. If `L < 0` → error ("…is less than zero!").
4. If `L > readable` → error (not enough bytes).
5. Decode the UTF-8.
6. If the UTF-16 length of the result is `> max` → error ("The received string length is longer than maximum allowed").

Encode:
1. If the UTF-16 length is `> max` → error.
2. Encode to UTF-8. If the byte length is `> max * 3` → error.
3. Write VarInt length, then the bytes.

**Rust note:** the limit is on UTF-16 units. Compute it as `s.encode_utf16().count()` (or the sum of `c.len_utf16()`), not `s.chars().count()`. A non-BMP character such as 😀 counts as 2.

### Common limits

| constant / codec | max (UTF-16 units) | source |
|---|---|---|
| `STRING_UTF8` (default `readUtf()`) | 32767 | `ByteBufCodecs.STRING_UTF8`, `Utf8String` / `FriendlyByteBuf.MAX_STRING_LENGTH` |
| `PLAYER_NAME` | 16 | `ByteBufCodecs.PLAYER_NAME` (≈ line 251) |
| Profile property name | 64 | `ByteBufCodecs.GAME_PROFILE_PROPERTIES` |
| Profile property signature | 1024 | same |
| Component JSON (login disconnect) | 262144 | `FriendlyByteBuf.MAX_COMPONENT_STRING_LENGTH` |
| Status JSON | 32767 | `ClientboundStatusResponsePacket` |

### Examples

| value | bytes | notes |
|---|---|---|
| `"hello"` | `05 68 65 6c 6c 6f` | |
| `"é"` | `02 c3 a9` | 1 UTF-16 unit, 2 bytes |
| `"😀"` | `04 f0 9f 98 80` | 2 UTF-16 units, 4 bytes |
| `"minecraft:stone"` | `0f 6d 69 6e 65 63 72 61 66 74 3a 73 74 6f 6e 65` | 15 bytes |
| `""` | `00` | |

---

## 3. Identifier (`ResourceLocation` → `Identifier` in 26.x)

Sources: `resources/Identifier` (parse / validate), `Identifier.STREAM_CODEC`, `FriendlyByteBuf.readIdentifier`.

| field | type | notes |
|---|---|---|
| id | String (max 32767) | Text form `namespace:path`. |

- If there is no `:`, the namespace defaults to `minecraft`. Vanilla always **writes** the full `namespace:path` form, including `minecraft:`.
- Namespace charset: `[a-z0-9_.-]`.
- Path charset: `[a-z0-9_.-/]`.
- Anything else fails `Identifier.parse`, which is a decode error on the wire.
- In NBT and JSON, an Identifier is a String tag / JSON string with the same text.

Example: `minecraft:stone` → `0f 6d 69 6e 65 63 72 61 66 74 3a 73 74 6f 6e 65`.

---

## 4. UUID

Source: `core/UUIDUtil`.

### 4.1 Stream form (`UUIDUtil.STREAM_CODEC`, ≈ line 42)

| field | type | notes |
|---|---|---|
| most_sig_bits | i64 | Big-endian. |
| least_sig_bits | i64 | Big-endian. |

That is 16 raw bytes, identical to the canonical byte order of the hex string.

Example: `069a79f4-44e9-4726-a5be-fca90e38aaf5` → `06 9a 79 f4 44 e9 47 26 a5 be fc a9 0e 38 aa f5`.

### 4.2 Codec (NBT / JSON) forms

| codec | form | source |
|---|---|---|
| `UUIDUtil.CODEC` | `int[4]`: msb-hi, msb-lo, lsb-hi, lsb-lo (signed i32). In NBT this is an IntArray tag (id 11). | ≈ line 23 |
| `UUIDUtil.STRING_CODEC` | Hyphenated string. | ≈ line 27 |
| `UUIDUtil.LENIENT_CODEC` | Decodes either form; encodes as `int[4]`. | ≈ line 41 |
| `UUIDUtil.AUTHLIB_CODEC` | Accepts the int array, or the hyphenated / unhyphenated string. | ≈ line 34 |

Example: `069a79f4-…` as `int[4]` = `[110787060, 1156138790, -1514210135, 238594805]`.

Its NBT payload (an IntArray inside a compound) is `00 00 00 04  06 9a 79 f4  44 e9 47 26  a5 be fc a9  0e 38 aa f5`.

---

## 5. Positions

### 5.1 BlockPos (packed i64)

Sources: `core/BlockPos.asLong` / `of(long)` / `getX/Y/Z(long)`, `BlockPos.STREAM_CODEC`, `FriendlyByteBuf.readBlockPos`.

| bits (MSB → LSB) | field | width | signed |
|---|---|---|---|
| 63..38 | X | 26 | yes |
| 37..12 | Z | 26 | yes |
| 11..0 | Y | 12 | yes |

- Pack: `((x & 0x3FFFFFF) << 38) | ((z & 0x3FFFFFF) << 12) | (y & 0xFFF)`, written as a big-endian i64.
- Unpack (sign-extending arithmetic shifts):
  - `x = v >> 38`
  - `y = (v << 52) >> 52`
  - `z = (v << 26) >> 38`
- Range: X/Z ∈ [-33554432, 33554431]; Y ∈ [-2048, 2047].

| (x, y, z) | bytes |
|---|---|
| (0, 64, 0) | `00 00 00 00 00 00 00 40` |
| (1, 2, 3) | `00 00 00 40 00 00 30 02` |
| (-1, -1, -1) | `ff ff ff ff ff ff ff ff` |
| (18357644, 831, -20882616) | `46 07 63 2c 15 b4 83 3f` |

In NBT/JSON, `BlockPos.CODEC` is an `int[3]` `[x, y, z]` (IntArray tag).

### 5.2 ChunkPos

Source: `world/level/ChunkPos.STREAM_CODEC` / `pack`.

| field | type | notes |
|---|---|---|
| packed | i64 | `(x & 0xFFFFFFFF) \| ((z & 0xFFFFFFFF) << 32)`, so X sits in the **low** half. |

Example: (x=5, z=-3) → `ff ff ff fd 00 00 00 05`.

Used by `forget_level_chunk` (play clientbound 38).

**Not** used by `set_chunk_cache_center` (play clientbound 96), which writes VarInt x then VarInt z.

`level_chunk_with_light` (46) writes chunk X then Z as two plain big-endian i32s (not ChunkPos), followed by the chunk data and then the light data (§8.1). Verified against `ClientboundLevelChunkWithLightPacket`.

### 5.3 GlobalPos

Source: `core/GlobalPos.STREAM_CODEC`.

| field | type | notes |
|---|---|---|
| dimension | Identifier | `ResourceKey<Level>` location, e.g. `minecraft:overworld`. |
| pos | BlockPos | Packed i64. |

### 5.4 RespawnData

Source: `world/level/storage/LevelData.RespawnData.STREAM_CODEC`. Used by `set_default_spawn_position` (play clientbound 99).

| field | type | notes |
|---|---|---|
| global_pos | GlobalPos | §5.3. |
| yaw | f32 | |
| pitch | f32 | |

---

## 6. Angle (rotation byte)

Sources: `util/Mth.packDegrees` / `unpackDegrees`, `ByteBufCodecs.ROTATION_BYTE` (≈ line 81).

| field | type | notes |
|---|---|---|
| angle | i8 | 1/256 of a full turn. |

- Pack: `floor(deg * 256 / 360)`, truncated to the low 8 bits.
- Unpack: `(signed byte) * 360 / 256`, which gives the range [-180, 178.59375].

| degrees in | byte | degrees out |
|---|---|---|
| 0 | `00` | 0 |
| 45.5 | `20` | 45 |
| 90 | `40` | 90 |
| -90 | `c0` | -90 |
| 180 | `80` | -180 |
| 359 | `ff` | -1.40625 |

Example packet `rotate_head` (play clientbound 85): VarInt entity id, then the head-yaw angle byte. Entity 5, yaw 90° → `05 40`.

---

## 7. Fixed-width primitives and small composites

Source: `network/codec/ByteBufCodecs`.

| codec | wire | notes |
|---|---|---|
| `BOOL` | u8 | `00` / `01`. Decode treats any non-zero as true (Netty `readBoolean`). |
| `BYTE` | i8 | |
| `SHORT` | i16 BE | |
| `UNSIGNED_SHORT` | u16 BE | |
| `INT` | i32 BE | |
| `LONG` | i64 BE | |
| `FLOAT` | f32 BE | IEEE-754 bits. |
| `DOUBLE` | f64 BE | |
| `VAR_INT` / `VAR_LONG` | §1 | |
| `OPTIONAL_VAR_INT` (≈ line 118) | VarInt | `0` = empty, otherwise `value + 1`. Example: empty → `00`; 5 → `06`. |
| `CONTAINER_ID` (≈ line 216) | VarInt | Container / window id. |
| `RGB_COLOR` (≈ line 255) | 3 × u8 | r, g, b. |
| `VECTOR3F` (≈ line 198) | 3 × f32 | x, y, z. |
| `QUATERNIONF` (≈ line 207) | 4 × f32 | x, y, z, w. |
| `BYTE_ARRAY` | VarInt n + `u8[n]` | `byteArray(max)` (≈ line 278) rejects `n > max` with "ByteArray with size N is bigger than allowed M". |
| `LONG_ARRAY` | VarInt n + `i64[n]` | |
| `INSTANT` (≈ line 266) | i64 BE | Epoch milliseconds. |
| `PUBLIC_KEY` (≈ line 270) | `byteArray(512)` | X.509-encoded RSA public key bytes; decode fails if the bytes are not a valid key. |

---

## 8. Bit sets

There are three distinct encodings. Do not mix them up.

### 8.1 `ByteBufCodecs.BIT_SET` (variable, byte-oriented)

Source: `ByteBufCodecs.BIT_SET` (≈ line 175). It is `BitSet.toByteArray()` / `BitSet.valueOf(byte[])` wrapped in `BYTE_ARRAY`.

| field | type | notes |
|---|---|---|
| len | VarInt | Number of bytes. |
| bytes | `u8[len]` | Little-endian bit order: bit `i` is in byte `i/8`, mask `1 << (i%8)`. Trailing zero bytes are trimmed. |

| set | bytes |
|---|---|
| ∅ | `00` |
| {0} | `01 01` |
| {0, 9} | `02 01 02` |
| {7, 8} | `02 80 01` |

Used by `ClientboundLightUpdatePacketData.STREAM_CODEC`, which is the light update (play clientbound 49) and is also embedded in `level_chunk_with_light` (46). That codec writes, in order:

1. sky mask (BIT_SET)
2. block mask (BIT_SET)
3. empty sky mask (BIT_SET)
4. empty block mask (BIT_SET)
5. sky light arrays: `list(byteArray(2048))`
6. block light arrays: `list(byteArray(2048))`

### 8.2 `FriendlyByteBuf.readBitSet` / `writeBitSet` (variable, long-oriented)

Source: `FriendlyByteBuf.readBitSet` / `writeBitSet` (≈ lines 517 / 521).

| field | type | notes |
|---|---|---|
| len | VarInt | Number of longs. |
| words | `i64[len]` | `BitSet.toLongArray()`: bit `i` is in word `i/64`, mask `1 << (i%64)`. Each word is written big-endian. |

Example {0, 9} → `01 00 00 00 00 00 00 02 01`.

No 26.3 packet uses it (grep of all `network/protocol` packets). Light masks and `FilterMask` use `BIT_SET` (§8.1); `LastSeenMessages` uses a fixed bit set of size 20 (§8.3). It is kept for completeness only.

### 8.3 Fixed bit set (no length prefix)

Source: `FriendlyByteBuf.readFixedBitSet` / `writeFixedBitSet` (≈ lines 533–546).

| field | type | notes |
|---|---|---|
| bytes | `u8[ceil(size/8)]` | Same bit order as §8.1, padded with zeros to exactly `ceil(size/8)` bytes. `size` is known to both sides from context. |

Writing throws if the set's highest bit is `>= size`.

Example: size 20, {0, 19} → `01 00 08`.

### 8.4 EnumSet

Source: `FriendlyByteBuf.readEnumSet` / `writeEnumSet` (≈ lines 106–117).

This is a fixed bit set (§8.3) of `size = Enum.values().length`. Bit `i` is set when the constant with ordinal `i` is present.

#### Worked example: `player_info_update` (play clientbound 71)

Source: `network/protocol/game/ClientboundPlayerInfoUpdatePacket`.

| field | type | notes |
|---|---|---|
| actions | EnumSet\<Action\> | 8 actions → 1 byte. |
| entries | VarInt count + Entry[] | |

Each Entry is:

| field | type | notes |
|---|---|---|
| profile_id | UUID | §4.1. |
| per action | see table below | Written for each action present in `actions`, in ordinal order. |

| ordinal | Action | payload written per entry |
|---|---|---|
| 0 | ADD_PLAYER | `PLAYER_NAME` (String ≤ 16) + `GAME_PROFILE_PROPERTIES` (§17.1) |
| 1 | INITIALIZE_CHAT | nullable `RemoteChatSession.Data`: bool present; if present: UUID session id, then `ProfilePublicKey.Data` = i64 expiry (`INSTANT`, epoch ms), `PUBLIC_KEY` (VarInt n ≤ 512 + X.509 bytes), VarInt n ≤ 4096 + key-signature bytes. |
| 2 | UPDATE_GAME_MODE | VarInt GameType: SURVIVAL 0, CREATIVE 1, ADVENTURE 2, SPECTATOR 3 (`ByIdMap` ZERO fallback) |
| 3 | UPDATE_LISTED | bool |
| 4 | UPDATE_LATENCY | VarInt (ms) |
| 5 | UPDATE_DISPLAY_NAME | nullable component: bool + `ComponentSerialization.TRUSTED_STREAM_CODEC` (§15) |
| 6 | UPDATE_LIST_ORDER | VarInt |
| 7 | UPDATE_HAT | bool |

Example: add the player `Notch`, uuid `069a79f4-…`, listed, with no properties.

```
09                                               actions = {ADD_PLAYER, UPDATE_LISTED} = 0b0000_1001
01                                               1 entry
06 9a 79 f4 44 e9 47 26 a5 be fc a9 0e 38 aa f5  uuid
05 4e 6f 74 63 68                                name "Notch"
00                                               0 properties
01                                               listed = true
```

---

## 9. Optional, nullable, Either

Source: `ByteBufCodecs.optional`, `FriendlyByteBuf.writeNullable` / `readNullable`, `ByteBufCodecs.either` (≈ line 564).

| shape | wire |
|---|---|
| `Optional<T>` / nullable `T` | bool `present`, then `T` only if present. |
| `Either<L, R>` | bool `is_left` (`01` = left, `00` = right), then L or R. |

Examples:
- `Optional<VarInt>` empty → `00`.
- `Optional<VarInt>` 300 → `01 ac 02`.

`OPTIONAL_VAR_INT` (§7) is a different, bool-less encoding. Check which one a field uses.

---

## 10. Collections

Sources: `ByteBufCodecs.list`, `collection(factory, codec, max)`, `map(…)` (≈ lines 531 / 537), `readCount` / `writeCount` (≈ lines 429 / 438), `lengthPrefixed` (≈ line 582), `registryFriendlyLengthPrefixed` (≈ line 619).

| shape | wire | limits |
|---|---|---|
| List / collection | VarInt count + elements | With a `max`, `count > max` errors both ways ("N elements exceeded max size of: M", note the colon). Pre-allocation is capped at 65536 (`Math.min(count, 65536)`), so a hostile count cannot force a huge allocation. |
| Map | VarInt count + (key, value) pairs | Same `max` rule. Order is the map's iteration order. |
| Length-prefixed blob | VarInt byte size + exactly that many bytes, decoded with the inner codec | `size > max` → "Buffer size N is larger than allowed limit of M". Used as a delimiter (e.g. item components, §16.3). |

Rust: always bound count-driven allocations. Never call `Vec::with_capacity(count)` on an unvalidated count.

---

## 11. Enums and id maps

| shape | wire | source |
|---|---|---|
| `writeEnum` / `readEnum` | VarInt **ordinal** | `FriendlyByteBuf.writeEnum` |
| `ByteBufCodecs.idMapper(...)` | VarInt id from an explicit int↔value map | `ByteBufCodecs.idMapper` (≈ line 623) |
| `ByIdMap.continuous(id, values, strategy)` | ids `0..n-1`; out-of-range ids map by strategy | `util/ByIdMap` |
| `ByIdMap.sparse(id, values, default)` | arbitrary ids, unknown → default | `util/ByIdMap` |

`ByIdMap` out-of-range strategies:

- `ZERO`: use element 0.
- `WRAP`: `id mod n`.
- `CLAMP`: clamp into `[0, n-1]`.

Out-of-range ids do **not** error. Our decoder should mirror the strategy of each enum.

Example enum `ContainerInput` (serverbound `container_click`): PICKUP 0, QUICK_MOVE 1, SWAP 2, CLONE 3, THROW 4, QUICK_CRAFT 5, PICKUP_ALL 6.

---

## 12. Registry references

### 12.1 Raw registry id

Source: `ByteBufCodecs.registry(key)`, `holderRegistry(key)`.

| field | type | notes |
|---|---|---|
| id | VarInt | Network id in the synced registry. **No offset.** |

For built-in (static) registries, ids follow the order in `generated/reports/registries.json` (`protocol_id`). For data-driven registries, ids follow the order of entries sent in `registry_data` during configuration (§19).

Example item ids (from `registries.json`, 1658 items total): `air` 0, `stone` 1, `diamond` 1012, `diamond_sword` 1050.

### 12.2 Holder (ID-or-inline)

Source: `ByteBufCodecs.holder(registryKey, directCodec)` (≈ line 669).

| case | wire |
|---|---|
| Reference holder | VarInt `id + 1` (≥ 1). |
| Direct (inline) value | VarInt `0`, then the value via `directCodec`. |

Example with SoundEvent (`SoundEvent.DIRECT_STREAM_CODEC` = Identifier + `Optional<f32>` fixed range):

| value | bytes |
|---|---|
| registry sound id 5 | `06` |
| inline `a:b`, no range | `00 03 61 3a 62 00` |
| inline `a:b`, range 16.0 | `00 03 61 3a 62 01 41 80 00 00` |

### 12.3 HolderSet (tag or list)

Source: `ByteBufCodecs.holderSet(registryKey)` (≈ line 698).

| case | wire |
|---|---|
| Named tag | VarInt `0`, then Identifier (tag id, without `#`). |
| Explicit list of n holders | VarInt `n + 1`, then n × VarInt raw registry id (no +1; they are `holderRegistry` ids). |

Examples:
- Tag `minecraft:logs` → `00 0e 6d 69 6e 65 63 72 61 66 74 3a 6c 6f 67 73`.
- List [3, 7] → `03 03 07`.
- Empty list → `01`.

---

## 13. Text in JSON contexts (pre-configuration)

Only these packets carry components as **JSON strings**:

| packet | encoding | source |
|---|---|---|
| login `login_disconnect` (login clientbound 0) | String (max 262144) holding component JSON | `ClientboundLoginDisconnectPacket`, `ByteBufCodecs.lenientJson(262144)` + `ComponentSerialization.CODEC` via `JsonOps` |
| status `status_response` (status clientbound 0) | String (max 32767) holding `ServerStatus` JSON | `ClientboundStatusResponsePacket`, `network/protocol/status/ServerStatus.CODEC` |

JSON is produced by Gson with HTML escaping disabled. Parsing is lenient.

`ServerStatus` JSON fields (all optional except as noted):

| key | type | notes |
|---|---|---|
| `description` | component JSON | Same component grammar as §15, in JSON form. |
| `players` | `{max: int, online: int, sample?: [{id: uuid-string, name: string}]}` | |
| `version` | `{name: string, protocol: int}` | protocol = 777. |
| `favicon` | string | `data:image/png;base64,<…>`. |
| `enforcesSecureChat` | bool | |

Everything from configuration onward uses **network NBT** for components (§15).

---

## 14. Network NBT

Sources: `nbt/Tag`, `nbt/TagTypes`, `nbt/NbtIo.readAnyTag` / `writeAnyTag`, `nbt/NbtAccounter`, `FriendlyByteBuf.writeNbt` / `readNbt`, `ByteBufCodecs.tagCodec` (≈ line 330), `compoundTagCodec` (≈ line 351).

### 14.1 Framing (nameless root)

Network NBT is **nameless**: a root is one type byte followed directly by the payload. The empty name string that file NBT carries is absent.

| field | type | notes |
|---|---|---|
| type | u8 | Tag id (table below). `00` = End = "no tag" / null. |
| payload | per type | Omitted when type is `00`. |

Codec variants:

| codec | line | accepts | quota | on End |
|---|---|---|---|---|
| `TAG` | ≈185 | any tag | default | decode error "Expected non-null compound tag"; encoding an EndTag throws |
| `TRUSTED_TAG` | ≈186 | any tag | unlimited | same |
| `COMPOUND_TAG` | ≈187 | compound only ("Not a compound tag: …") | default | error |
| `TRUSTED_COMPOUND_TAG` | ≈188 | compound only | unlimited | error |
| `OPTIONAL_COMPOUND_TAG` | ≈189 | compound or End | default | End = `Optional.empty()` |

### 14.2 Tag ids and payloads

| id | tag | payload |
|---|---|---|
| 0 | End | none |
| 1 | Byte | i8 |
| 2 | Short | i16 BE |
| 3 | Int | i32 BE |
| 4 | Long | i64 BE |
| 5 | Float | f32 BE |
| 6 | Double | f64 BE |
| 7 | ByteArray | i32 BE length + `i8[len]` |
| 8 | String | u16 BE length + **modified UTF-8** bytes (§14.3) |
| 9 | List | u8 element type + i32 BE count + count × payload (no per-element type byte) |
| 10 | Compound | repeated (u8 type, String name, payload), terminated by `00` |
| 11 | IntArray | i32 BE length + `i32[len]` BE |
| 12 | LongArray | i32 BE length + `i64[len]` BE |

### 14.3 NBT strings (modified UTF-8, `DataOutput.writeUTF`)

| field | type | notes |
|---|---|---|
| len | u16 BE | Byte length, at most 65535. Exceeding it throws an EncoderException on the network path (no fallback). |
| data | bytes | Java modified UTF-8. |

Modified UTF-8 differs from standard UTF-8 in two ways:

- U+0000 is encoded as `c0 80`.
- Characters outside the BMP are encoded as a UTF-16 surrogate pair, each surrogate as its own 3-byte sequence (CESU-8).

| text | bytes (len + data) |
|---|---|
| `"hi"` | `00 02 68 69` |
| `"\0"` | `00 02 c0 80` |
| `"😀"` | `00 06 ed a0 bd ed b8 80` |

Rust: write a dedicated `mutf8` encoder/decoder. Do not use `String::from_utf8`.

### 14.4 List and Compound details

- **List element type:**
  - All elements share a type → that type id.
  - Empty → `00` with count 0.
  - Heterogeneous → `0a` (Compound). Each non-compound element is wrapped as `{"": value}`; a compound element that itself looks like a wrapper (exactly one key, `""`) is wrapped again so it survives the round trip.
- **Unwrapping on read:** `ListTag.addAndUnwrap` turns a compound with exactly one key `""` back into its value. Our decoder must do this too.
- **List read errors:** element type `00` with count > 0 → "Missing type on ListTag"; negative count → "ListTag length cannot be negative: N".
- **Compound order:** `CompoundTag` is backed by a `HashMap`, so vanilla emits keys in Java `HashMap` iteration order. Readers must accept any order. Byte-exact reproduction of that order is deliberately not attempted: golden tests compare decoded trees, or use single-key compounds where bytes must match.
- Duplicate keys within a compound: last one wins (map put).

### 14.5 Limits (`NbtAccounter`)

| quota | bytes | used by |
|---|---|---|
| `defaultQuota()` | 2097152 (2 MiB) | `TAG`, `COMPOUND_TAG`, `fromCodec*` |
| `uncompressedQuota()` | 104857600 | file IO |
| `unlimitedHeap()` | `Long.MAX_VALUE` | `TRUSTED_*` |

Maximum nesting depth is **512** for every quota. Going deeper fails with "Tried to read NBT tag with too high complexity, depth > 512".

Size accounting charged while reading (estimated heap bytes, not wire bytes):

| tag | charge |
|---|---|
| End | 8 |
| Byte | 9 |
| Short | 10 |
| Int | 12 |
| Float | 12 |
| Long | 16 |
| Double | 16 |
| String | 36 + 2·len (UTF-16 units) |
| ByteArray | 24 + n |
| IntArray | 24 + 4n |
| LongArray | 24 + 8n |
| List | 36 + 4·count, plus its elements |
| Compound | 48, plus per entry: 28 + 2·keylen, then the value's charge, then +36 only if the key was not already present (a duplicate key is not charged the 36 again) |

Over quota → "Tried to read NBT tag that was too big; tried to allocate: N + M bytes where max allowed: Q".

### 14.6 Examples

| value | bytes |
|---|---|
| String `"hi"` (root) | `08 00 02 68 69` |
| `{a: 1b}` | `0a 01 00 01 61 01 00` |
| `{text:"hi", color:"red"}` | `0a 08 00 04 74 65 78 74 00 02 68 69 08 00 05 63 6f 6c 6f 72 00 03 72 65 64 00` |
| `{text:"A", bold:1b}` | `0a 08 00 04 74 65 78 74 00 01 41 01 00 04 62 6f 6c 64 01 00` |
| Mixed list `["a", {text:"b", bold:1b}]` | `09 0a 00 00 00 02 08 00 00 00 01 61 00 08 00 04 74 65 78 74 00 01 62 01 00 04 62 6f 6c 64 01 00` |
| Absent (`OPTIONAL_COMPOUND_TAG` empty) | `00` |

The mixed list breaks down as: type `0a`, count `00 00 00 02`, then two entries:

1. `{"": "a"}`, i.e. `08 00 00 00 01 61 00`
2. `{text:"b", bold:1b}`, i.e. `08 00 04 74 65 78 74 00 01 62 01 00 04 62 6f 6c 64 01 00`

### 14.7 Codec-over-NBT errors

Source: `ByteBufCodecs.fromCodec` family (≈ lines 361–410).

- Decode failure → DecoderException "Failed to decode: {message} {tag}".
- Encode failure → EncoderException "Failed to encode: {message} {value}".

`fromCodecWithRegistries` uses `RegistryOps` over `NbtOps` with the connection's registry access. Registry-backed fields are then written as **Identifier strings** (not numeric ids) inside the NBT.

---

## 15. Text Component (network NBT form)

Sources: `network/chat/ComponentSerialization` (createCodec ≈ line 94, bootstrap ≈ lines 118–125), `network/chat/Component.tryCollapseToString` (≈ line 57), `network/chat/Style.Serializer` (MAP_CODEC ≈ lines 633–647), `network/chat/contents/*`, `network/chat/ClickEvent`, `network/chat/HoverEvent`, `network/chat/TextColor`.

### 15.1 Stream codecs

| codec | line | definition | used by |
|---|---|---|---|
| `STREAM_CODEC` | ≈38 | `fromCodecWithRegistries(CODEC)`, default quota | generic |
| `OPTIONAL_STREAM_CODEC` | ≈39 | `optional(STREAM_CODEC)` (bool prefix) | |
| `TRUSTED_STREAM_CODEC` | ≈40 | registries, unlimited quota | `system_chat` (124), `set_title_text` (116), action bar, tab list, player list display name |
| `TRUSTED_OPTIONAL_STREAM_CODEC` | ≈41 | `optional(TRUSTED_STREAM_CODEC)` | |
| `TRUSTED_CONTEXT_FREE_STREAM_CODEC` | ≈44 | `fromCodecTrusted(CODEC)`, no registries | common `disconnect` (configuration clientbound 2, play clientbound 32) |

All of them write one network-NBT root tag (§14.1).

### 15.2 Top-level shape

`CODEC` is roughly `either(either(String, nonEmptyList(CODEC)), FULL)`.

**Encoding:**
- If the component is plain-text content, has **no** siblings, and has an **empty** style (`Component.tryCollapseToString`), it is written as a bare **String tag**. Example: `"hi"` → `08 00 02 68 69`.
- Otherwise it is written as a **Compound tag** (FULL).
- The list form is never produced by the encoder.

**Decoding:** accept all three forms.
- String → text content.
- List → the first element is the parent and the remaining elements become its siblings (appended to `extra`). The list must be non-empty.
- Compound → FULL.

### 15.3 FULL compound

The FULL compound is the content fields + `extra` + style fields, all flattened into one compound.

| key | NBT type | notes |
|---|---|---|
| *content fields* | see §15.4 | Exactly one content type's fields. |
| `type` | String | **Decode only.** It names the content type (`text`, `translatable`, `keybind`, `score`, `selector`, `nbt`, `object`). The encoder never writes it: content is encoded with the instance's own codec. When `type` is present, decoding dispatches on it. When absent, the decoder tries each content map codec in registration order (text, translatable, keybind, score, selector, nbt, object; the id mapper preserves insertion order) and returns the first that **decodes successfully**; if none does → "No matching codec found". So an input carrying both `text` and `translate` decodes as text. |
| `extra` | List (any of the 3 component forms) | Siblings. Omitted when empty; must be non-empty when present. |
| *style fields* | see §15.5 | Each omitted when unset. |

### 15.4 Content types

The "required key" column is the field whose presence makes that content codec succeed when `type` is absent.

| type | required key | fields | source |
|---|---|---|---|
| `text` | `text` | `text`: String | `contents/PlainTextContents` |
| `translatable` | `translate` | `translate`: String; `fallback`?: String (lenient); `with`?: List of args | `contents/TranslatableContents` |
| `keybind` | `keybind` | `keybind`: String (e.g. `key.jump`) | `contents/KeybindContents` |
| `score` | `score` | `score`: Compound `{name: String (selector or literal name), objective: String}` | `contents/ScoreContents` |
| `selector` | `selector` | `selector`: String; `separator`?: component | `contents/SelectorContents` |
| `nbt` | `nbt` | `nbt`: String (NBT path); `interpret`?: Byte (lenient, default 0); `plain`?: Byte (lenient, default 0); `separator`?: component (lenient); plus a source (below). Both flags set → "'interpret' and 'plain' flags can't be both on". | `contents/NbtContents` |
| `object` | `sprite` or `player` | Object info (below); `fallback`?: component | `contents/ObjectContents` |

**`with` arguments** (`TranslatableContents` ARG_CODEC):
- A plain Number, Boolean or String argument is written as a primitive tag via `ExtraCodecs.JAVA`.
- Anything else is a component, which collapses to a String when plain.
- The list is omitted when empty.
- Primitive args go through a Java-object converter that picks the tag by boxed type: Byte → Byte tag, Short → Short, Integer → Int, Long → Long, Float → Float, Double → Double, Boolean → Byte 0/1, String → String. On decode, a numeric tag becomes the matching boxed number. Only Number/Boolean/String are accepted as primitives.

**nbt sources** (selected by the key `source`, or inferred from which key is present):

| source | key | type |
|---|---|---|
| `entity` | `entity` | String selector |
| `block` | `block` | String coordinates |
| `storage` | `storage` | Identifier |

**object infos**: the optional key `object` (`atlas` / `player`) selects the type; when absent the decoder tries atlas (needs `sprite`), then player (needs `player`). The encoder never writes `object`.

| object | fields |
|---|---|
| `atlas` | `atlas`?: Identifier (default `minecraft:blocks`, omitted when default); `sprite`: Identifier |
| `player` | `player`: ResolvableProfile (§17.2, NBT form); `hat`?: Byte (default true) |

### 15.5 Style fields (encoding order)

| key | NBT type | notes |
|---|---|---|
| `color` | String | A named `ChatFormatting` color (`black`, `dark_blue`, `dark_green`, `dark_aqua`, `dark_red`, `dark_purple`, `gold`, `gray`, `dark_gray`, `blue`, `green`, `aqua`, `red`, `light_purple`, `yellow`, `white`) or `#RRGGBB` (uppercase hex, `%06X`). Parsing accepts 0..=0xFFFFFF. |
| `shadow_color` | Int (ARGB) | Decode also accepts a list of 4 floats `[r, g, b, a]`, each 0..1. |
| `bold` | Byte | 0/1. Present only if explicitly set (an explicit `false` is written). |
| `italic` | Byte | same |
| `underlined` | Byte | same |
| `strikethrough` | Byte | same |
| `obfuscated` | Byte | same |
| `click_event` | Compound | §15.6 |
| `hover_event` | Compound | §15.7 |
| `insertion` | String | Shift-click insertion text. |
| `font` | String (Identifier) | Only the resource-font variant is serializable. Omitted only when unset; an explicitly set `minecraft:default` **is** written. |

The keys are snake_case in 26.3 (`click_event`, `hover_event`, `shadow_color`).

### 15.6 ClickEvent

Dispatch key `action`.

| action | fields |
|---|---|
| `open_url` | `url`: String; must parse as a URI with an allowed scheme (`http`/`https`), else decode fails |
| `open_file` | `path`: String. **Never sent by servers**: client-local; network encode/decode fails with "Click event type not allowed". |
| `run_command` | `command`: String; rejected if it contains characters disallowed in chat |
| `suggest_command` | `command`: String; same chat-character check |
| `show_dialog` | `dialog`: Dialog holder: an Identifier string (registry reference) or an inline compound dispatched on `type` ∈ {`notice`, `server_links`, `dialog_list`, `multi_action`, `confirmation`}. Per-type fields belong to the dialog doc. |
| `change_page` | `page`: Int (> 0) |
| `copy_to_clipboard` | `value`: String |
| `custom` | `id`: Identifier; `payload`?: any NBT |

### 15.7 HoverEvent

Dispatch key `action`.

| action | fields |
|---|---|
| `show_text` | `value`: component |
| `show_item` | Inlined `ItemStackTemplate.MAP_CODEC`: `id` (Identifier, item); `count`? Int 1..=99 (default 1, omitted); `components`? DataComponentPatch NBT form (§16.2) |
| `show_entity` | `id`: Identifier (entity type); `uuid`: UUID (lenient: int[4] or string); `name`?: component |

### 15.8 Worked examples (network NBT)

| component | bytes |
|---|---|
| `"hi"` | `08 00 02 68 69` |
| `{text:"hi", color:"red"}` | `0a 08 00 04 74 65 78 74 00 02 68 69 08 00 05 63 6f 6c 6f 72 00 03 72 65 64 00` |
| `{text:"A", bold:1b}` | `0a 08 00 04 74 65 78 74 00 01 41 01 00 04 62 6f 6c 64 01 00` |

The key order in the compound examples is illustrative. Decoders must be order-independent (§14.4).

For `system_chat` (play clientbound 124) the body is component (`TRUSTED_STREAM_CODEC`) followed by bool `overlay`. Example "hi", not overlay: `08 00 02 68 69 00`.

---

## 16. ItemStack / Slot

Sources: `world/item/ItemStack` (OPTIONAL_STREAM_CODEC ≈ line 125, OPTIONAL_UNTRUSTED_STREAM_CODEC ≈ line 126, STREAM_CODEC ≈ line 129, OPTIONAL_LIST_STREAM_CODEC ≈ line 147, createOptionalStreamCodec ≈ line 171), `core/component/DataComponentPatch`, `core/component/DataComponents`.

### 16.1 Optional ItemStack (a "slot")

| field | type | notes |
|---|---|---|
| count | VarInt | `0` (or ≤ 0 on read) = **empty stack**, and nothing else follows. |
| item | VarInt | Present only if count > 0. Raw `Registries.ITEM` id (`holderRegistry`, **no +1**). |
| components | DataComponentPatch | Present only if count > 0. §16.2 (or §16.3 for the untrusted variant). |

| codec | empty allowed | patch codec |
|---|---|---|
| `OPTIONAL_STREAM_CODEC` | yes | `DataComponentPatch.STREAM_CODEC` |
| `OPTIONAL_UNTRUSTED_STREAM_CODEC` | yes | `DELIMITED_STREAM_CODEC` (§16.3) |
| `STREAM_CODEC` | no ("Empty ItemStack not allowed") | normal |
| `OPTIONAL_LIST_STREAM_CODEC` | yes | `list` of OPTIONAL (VarInt count + slots) |

`OPTIONAL_UNTRUSTED_STREAM_CODEC` is used by serverbound `set_creative_mode_slot` (57), whose body is SHORT slot + the item wrapped in `validatedStreamCodec`: after stream-decoding, the stack is re-encoded through its persistent (NBT) codec and the packet fails if that encode errors.

### 16.2 DataComponentPatch (stream form)

Source: `DataComponentPatch.STREAM_CODEC` / `createStreamCodec`.

| field | type | notes |
|---|---|---|
| added_count | VarInt | Number of set/overridden components. |
| removed_count | VarInt | Number of removed components. `00 00` = `EMPTY`. |
| added | added_count × (VarInt type id, value) | The value uses that component type's `streamCodec`. All added entries are written before any removed id. |
| removed | removed_count × VarInt type id | |

Decoding pre-allocates `min(count, 65536)`.

Type ids come from `Registries.DATA_COMPONENT_TYPE` order (`registries.json` → `minecraft:data_component_type`, 122 entries). The first ones:

| id | type | id | type |
|---|---|---|---|
| 0 | custom_data | 8 | damage_type |
| 1 | max_stack_size | 9 | item_name |
| 2 | max_damage | 10 | item_model |
| 3 | damage (VarInt) | 11 | lore |
| 4 | unbreakable | 12 | rarity |
| 5 | use_effects | 13 | enchantments |
| 6 | custom_name | 14 | can_place_on |
| 7 | minimum_attack_charge | 15 | can_break |

Components with no `networkSynchronized` codec fall back to NBT encoding of their persistent codec: custom_data, intangible_projectile, map_decorations, debug_stick_state, recipes, lock, container_loot. Their value on the wire is one network-NBT root (§14).

NBT/JSON form (`DataComponentPatch.CODEC`):
- A map whose key is `"ns:id"` for an added component (value = the component's codec output).
- Key `"!ns:id"` for a removed component; the value is written as an empty compound `{}` and any value is accepted on decode.
- Unknown id → "No component with type: 'ns:id'"; a non-persistent (transient) type → "'ns:id' is not a persistent component".

### 16.3 DELIMITED patch (untrusted)

Source: `DataComponentPatch.DELIMITED_STREAM_CODEC` (≈ line 58).

Same as §16.2, except each **added value** is wrapped in `registryFriendlyLengthPrefixed(Integer.MAX_VALUE)`: VarInt byte length, then the value. This lets the server skip a malformed value safely.

### 16.4 Examples

Item ids: stone = 1, diamond = 1012 (`f4 07`), diamond_sword = 1050 (`9a 08`).

| stack | codec | bytes |
|---|---|---|
| empty | optional | `00` |
| 1 × stone, no components | optional | `01 01 00 00` |
| 64 × diamond | optional | `40 f4 07 00 00` |
| 1 × diamond_sword, damage = 5 | optional | `01 9a 08 01 00 03 05` |
| 1 × diamond_sword, damage = 5 | untrusted (delimited) | `01 9a 08 01 00 03 01 05` |
| 1 × stone, max_stack_size removed | optional | `01 01 00 01 01` |

### 16.5 HashedStack (serverbound container_click)

Sources: `network/HashedStack`, `network/HashedPatchMap`, `util/HashOps`.

HashedStack is `optional(ActualItem)`: a bool, then if true:

| field | type | notes |
|---|---|---|
| item | VarInt | Raw item id (`holderRegistry`). |
| count | VarInt | |
| components | HashedPatchMap | Table below. |

HashedPatchMap:

| field | type | notes |
|---|---|---|
| added | map, max 256: VarInt type id → i32 | The i32 is a CRC32C hash of the component value, computed with `HashOps`. |
| removed | collection, max 256: VarInt type id | |

The server compares these hashes against its own view of the slot. It never needs to decode the values, only to compute the same hash.

`HashOps` hashes the value as a stream of tagged primitives:

| tag byte | value |
|---|---|
| `01` | empty |
| `02` … `03` | map; entries sorted by (key hash, value hash) |
| `04` … `05` | list |
| `06` | byte |
| `07` | short |
| `08` | int |
| `09` | long |
| `0a` | float |
| `0b` | double |
| `0c` | string: int length + UTF-16 chars |
| `0d` | bool |
| `0e` … `0f` | byte array (raw bytes) |
| `10` … `11` | int array (each i32) |
| `12` … `13` | long array (each i64) |

Byte-exact rules (verified with `javap` on Guava 33.6.0):
- Hash function is CRC32C (Castagnoli); the 32-bit result is sent as the i32.
- Every multi-byte primitive fed to the hasher is **little-endian** (short, int, long, UTF-16 chars). Floats/doubles feed their raw IEEE bits, little-endian.
- Bool hashes the bytes `0d 00` / `0d 01`; empty = `01`; empty map = `02 03`; empty list = `04 05`.
- Map and list entries feed each child's 4-byte hash (little-endian) in place of the child's bytes.
- Map entries are sorted by key hash, then value hash, each compared as an **unsigned** 32-bit integer.

A mismatch only means "resync the slot", so a bug here costs bandwidth, not correctness.

Serverbound `container_click` (play serverbound 18):

| field | type | notes |
|---|---|---|
| container_id | VarInt (`CONTAINER_ID`) | |
| state_id | VarInt | |
| slot | i16 | |
| button | i8 | |
| input | VarInt ContainerInput | §11 |
| changed_slots | map, max 128: i16 slot → HashedStack | |
| carried | HashedStack | |

---

## 17. Profiles

Sources: `ByteBufCodecs.GAME_PROFILE_PROPERTIES` (≈ line 225), `GAME_PROFILE` (≈ line 252), `world/item/component/ResolvableProfile.STREAM_CODEC` (≈ line 36), `world/entity/player/PlayerSkin.Patch` (≈ lines 49–59), `util/StringUtil.isValidPlayerName`, `core/UUIDUtil`, `util/ExtraCodecs.PROPERTY_MAP`.

### 17.1 GameProfile

| field | type | notes |
|---|---|---|
| id | UUID | §4.1 |
| name | String ≤ 16 | `PLAYER_NAME` |
| properties | VarInt count (≤ 16) + Property[] | |

Each Property:

| field | type | notes |
|---|---|---|
| name | String ≤ 64 | e.g. `textures`. |
| value | String ≤ 32767 | Base64 JSON for textures. |
| signature | nullable String ≤ 1024 | bool + string. |

A valid player name (`StringUtil.isValidPlayerName`) is at most 16 chars, and every char is > 32 and < 127. The stream codec only enforces the length; the NBT/JSON codec also rejects bad chars ("Player name contained disallowed characters"). Validate the charset ourselves at login.

`login_finished` (login clientbound 2) is exactly one GameProfile.

Example: uuid `069a79f4-…`, name `Notch`, one unsigned property `a`=`b`:

```
06 9a 79 f4 44 e9 47 26 a5 be fc a9 0e 38 aa f5  id
05 4e 6f 74 63 68                                name
01                                               1 property
01 61                                            name "a"
01 62                                            value "b"
00                                               no signature
```

### 17.2 ResolvableProfile

Stream form: `either(GameProfile, Partial)` + skin patch.

| field | type | notes |
|---|---|---|
| is_full | bool | `01` = full GameProfile (Either left), `00` = Partial. |
| profile | GameProfile (§17.1) or Partial | |
| skin_patch | PlayerSkin.Patch | Always present. |

Partial:

| field | type |
|---|---|
| name | Optional\<String ≤ 16\> |
| id | Optional\<UUID\> |
| properties | VarInt count (≤ 16) + Property[] |

PlayerSkin.Patch:

| field | type | notes |
|---|---|---|
| body | Optional\<Identifier\> | Texture asset id. |
| cape | Optional\<Identifier\> | |
| elytra | Optional\<Identifier\> | |
| model | Optional\<bool\> | `true` = SLIM, `false` = WIDE. |

Example: partial with name `Steve` only, no skin overrides →
`00 01 05 53 74 65 76 65 00 00 00 00 00 00`

(= partial, name present, "Steve", no id, 0 properties, 4 × absent patch fields).

NBT/JSON form (used inside components, e.g. the `player` object info and the `profile` item component):

- Full: `{id: int[4], name: String, properties?: list}`.
- Partial: `{name?: String, id?: int[4], properties?: list}`.
- A bare String is also accepted as a partial with that name.
- Patch keys are merged into the same compound: `texture?`, `cape?`, `elytra?` (Identifiers) and `model?` (`"slim"` / `"wide"`).

`properties` (`ExtraCodecs.PROPERTY_MAP`):
- Decodes either the legacy map `{name: [value, …]}` or a list of `{name ≤ 64, value ≤ 32767, signature? ≤ 1024}`, at most 16 entries ("Cannot have more than 16 properties").
- `properties` is omitted from the compound when empty.
- Always **encodes** the list form.

---

## 18. LpVec3 (low-precision velocity vector)

Source: `network/LpVec3`. Used by `set_entity_motion` (play clientbound 103: VarInt entity id + LpVec3) and `add_entity` (play clientbound 1).

### 18.1 Constants

| name | value |
|---|---|
| DATA_BITS | 15 |
| DATA_MASK | 32767 |
| MAX_QUANTIZED | 32766 |
| SCALE_BITS | 2 (mask 3) |
| CONTINUATION_FLAG | 4 |
| X / Y / Z bit offsets | 3 / 18 / 33 |
| ABS_MAX | 1.7179869183E10 |
| ABS_MIN | 3.051944088384301E-5 |

### 18.2 Layout

| field | type | notes |
|---|---|---|
| b0 | u8 | Bits 0..1: low scale bits. Bit 2: continuation flag. Bits 3..7: start of X. `00` alone = zero vector (nothing follows). |
| b1 | u8 | Next 8 bits of the 48-bit buffer. |
| b2_5 | u32 BE | Upper 32 bits of the 48-bit buffer (`buf >> 16`). |
| scale_hi | VarInt | Present only if the continuation flag is set: `scale >> 2`. |

The 48-bit buffer is `markers | qx << 3 | qy << 18 | qz << 33`.

### 18.3 Encode

1. Sanitize each component: NaN → 0; clamp to ±ABS_MAX.
2. `m = max(|x|, |y|, |z|)`. If `m < ABS_MIN`, write `00` and stop.
3. `scale = ceil(m)` as i64.
4. `partial = (scale & 3) != scale`. `markers = partial ? (scale & 3) | 4 : scale`.
5. Per component: `q = round((c / scale) * 0.5 + 0.5) * 32766)` (Java `Math.round`, half-up).
6. Emit `buf & 0xff`, `(buf >> 8) & 0xff`, i32 BE `(buf >> 16)`, then VarInt `scale >> 2` if partial.

### 18.4 Decode

1. `lo = u8`. If 0 → (0, 0, 0).
2. `mid = u8`, `hi = u32 BE`. `buf = hi << 16 | mid << 8 | lo`.
3. `scale = lo & 3`. If `lo & 4`, `scale |= VarInt << 2`.
4. Per component: `q = (buf >> off) & 32767`, then `v = (min(q, 32766) * 2 / 32766 - 1) * scale`.

### 18.5 Examples

| input (blocks/tick) | bytes | decodes to |
|---|---|---|
| (0, 0, 0) | `00` | (0, 0, 0) |
| (1, 0, -0.5) | `f1 ff 40 00 ff ff` | (1, 0, -0.49997) |
| (0, -0.0784, 0) | `f9 ff 7f fe eb ed` | ≈ (0, -0.0784, 0) |
| (10, 0, 0) | `f6 ff 7f fe ff ff 02` | (10, 0, 0) |

### 18.6 `add_entity` (play clientbound 1)

| field | type | notes |
|---|---|---|
| entity_id | VarInt | |
| uuid | UUID | |
| entity_type | VarInt | `entity_type` registry id |
| x | f64 | |
| y | f64 | |
| z | f64 | |
| velocity | LpVec3 | |
| pitch | angle byte | |
| yaw | angle byte | |
| head_yaw | angle byte | |
| data | VarInt | Type-specific. |

---

## 19. Packet-id appendix (from `generated/reports/packets.json`)

Only the packets referenced by this doc and Milestone 1 are listed. `packets.json` is authoritative.

### Handshake

| direction | id | packet |
|---|---|---|
| serverbound | 0 | `intention` |

### Status

| direction | id | packet |
|---|---|---|
| clientbound | 0 | `status_response` |
| clientbound | 1 | `pong_response` |
| serverbound | 0 | `status_request` |
| serverbound | 1 | `ping_request` |

### Login

| direction | id | packet |
|---|---|---|
| clientbound | 0 | `login_disconnect` |
| clientbound | 1 | `hello` |
| clientbound | 2 | `login_finished` |
| clientbound | 3 | `login_compression` |
| clientbound | 4 | `custom_query` |
| clientbound | 5 | `cookie_request` |
| serverbound | 0 | `hello` |
| serverbound | 1 | `key` |
| serverbound | 2 | `custom_query_answer` |
| serverbound | 3 | `login_acknowledged` |
| serverbound | 4 | `cookie_response` |

### Configuration — clientbound

| id | packet |
|---|---|
| 0 | `cookie_request` |
| 1 | `custom_payload` |
| 2 | `disconnect` |
| 3 | `finish_configuration` |
| 4 | `keep_alive` |
| 5 | `ping` |
| 6 | `reset_chat` |
| 7 | `registry_data` |
| 8 | `resource_pack_pop` |
| 9 | `resource_pack_push` |
| 10 | `post_effects` |
| 11 | `store_cookie` |
| 12 | `transfer` |
| 13 | `update_enabled_features` |
| 14 | `update_tags` |
| 15 | `select_known_packs` |
| 16 | `custom_report_details` |
| 17 | `server_links` |
| 18 | `clear_dialog` |
| 19 | `show_dialog` |
| 20 | `code_of_conduct` |

### Configuration — serverbound

| id | packet |
|---|---|
| 0 | `client_information` |
| 1 | `cookie_response` |
| 2 | `custom_payload` |
| 3 | `finish_configuration` |
| 4 | `keep_alive` |
| 5 | `pong` |
| 6 | `resource_pack` |
| 7 | `select_known_packs` |
| 8 | `custom_click_action` |
| 9 | `accept_code_of_conduct` |

### Play — clientbound (subset)

| id | packet |
|---|---|
| 1 | `add_entity` |
| 4 | `block_changed_ack` |
| 8 | `block_update` |
| 18 | `container_set_content` |
| 20 | `container_set_slot` |
| 32 | `disconnect` |
| 38 | `forget_level_chunk` |
| 45 | `keep_alive` |
| 46 | `level_chunk_with_light` |
| 49 | `light_update` |
| 50 | `login` |
| 57 | `move_entity_rot` |
| 60 | `open_screen` |
| 70 | `player_info_remove` |
| 71 | `player_info_update` |
| 73 | `player_position` |
| 85 | `rotate_head` |
| 89 | `set_action_bar_text` |
| 96 | `set_chunk_cache_center` |
| 99 | `set_default_spawn_position` |
| 101 | `set_entity_data` |
| 103 | `set_entity_motion` |
| 104 | `set_equipment` |
| 116 | `set_title_text` |
| 124 | `system_chat` |
| 125 | `tab_list` |

### Play — serverbound (subset)

| id | packet |
|---|---|
| 9 | `chat` |
| 18 | `container_click` |
| 26 | `interact` |
| 28 | `keep_alive` |
| 57 | `set_creative_mode_slot` |

---

## 20. Former open questions (all resolved)

1. FuzzyCodec order → §15.3: registration order, first successful decode wins.
2. HashOps byte order / sort key → §16.5: little-endian puts, unsigned hash order.
3. Inline Dialog → §15.6: Identifier or compound dispatched on `type`; fields in the dialog doc.
4. NBT path / selector / coordinate grammars → plain strings on the wire; parsed by the command layer, out of scope here.
5. Numeric tag for `with` args → §15.4: chosen by boxed type.
6. `!ns:id` value → §16.2: `{}`.
7. HashMap key order → §14.4: not reproduced; golden tests compare trees or use single-key compounds.
8. `shadow_color` float order → §15.5: `[r, g, b, a]`.
9. `ProfilePublicKey.Data` → §8.4: i64 expiry ms, key ≤ 512 bytes, signature ≤ 4096 bytes.
10. `level_chunk_with_light` X/Z → §5.2: two i32s.
11. Long-array bit set → §8.2: unused in 26.3.

## Verification log

Adversarial pass against the 26.3 decompiled source and generated reports (2026-10-28).

- Grepped every cited codec/packet in `net/minecraft` (ByteBufCodecs, FriendlyByteBuf, NbtIo/ListTag/CompoundTag/NbtAccounter, ComponentSerialization + contents, Style, ClickEvent/HoverEvent, ItemStack, DataComponentPatch, HashedPatchMap, HashOps, ResolvableProfile, PlayerSkin, LpVec3, chunk/player-info/add-entity packets).
- Recomputed VarInt, angle, LpVec3, mutf8 and NBT examples in Python.
- Inspected Guava 33.6.0 (`AbstractStreamingHasher`, `Crc32cHasher`, `HashCode`) and DFU 10.0.21 (`JavaOps`) with `javap`.
- Fixed: §5.2 chunk X/Z, §7 INSTANT/PUBLIC_KEY, §8.2, §8.4 key layout, §10 error text, §14.4 list wrapping/errors, §14.5 compound charge, §15.3 fuzzy order, §15.4 object keys/nbt flags/`with` tags, §15.5 shadow_color/font, §15.6 validation/dialog, §16.1 validated codec, §16.2 encode order/`!` form/errors, §16.5 hash rules, §17 name charset/properties.
- Not re-checked this pass: §3 Identifier charset, §4 UUIDUtil (unchanged from the previous review).
