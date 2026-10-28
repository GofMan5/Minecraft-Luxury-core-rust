# 02 — Configuration phase (MC Java 26.3)

| Item | Value |
|---|---|
| Game version | 26.3 |
| Protocol version | 777 |
| World version | 5023 |
| Data pack format | 121 |
| Resource pack format | 97.1 |
| KnownPack version string | `"26.3"` |

This is the M1 spec for the **configuration** connection state. That state sits between `login_acknowledged` (login, SB) and the first play packet. Everything here comes from two places:

- the decompiled 26.3 server sources at `mc-reference/vanilla/src/net/minecraft/...`;
- the datagen output at `mc-reference/vanilla/generated/{reports,data}`.

Class and method names are cited so each claim can be re-checked. The reference tree has no client sources, so anything that depends on the client is marked **UNVERIFIED**.

> Framing, compression and encryption work the same as in login (see the handshake/login doc). Each packet below is `VarInt packet_id` + body, where the body is described by its table.

---

## 1. Wire primitives used in this phase

| Name | Encoding | Source / notes |
|---|---|---|
| `VarInt` | LEB128-style, 7 bits per byte, at most 5 bytes, two's complement i32 | `VarInt` |
| `i8` / `u8` / `bool` | 1 byte (`bool`: 0 = false, anything else = true) | `FriendlyByteBuf` |
| `i32` / `i64` | big-endian | |
| `UUID` | two `i64` big-endian (most significant first) | `UUIDUtil.STREAM_CODEC` |
| `String(n)` | `VarInt` byte length, then UTF-8 bytes. Decoder rejects byte length > `n*3` and decoded UTF-16 length > `n`. | `ByteBufCodecs.stringUtf8(n)` |
| `STRING_UTF8` | `String(32767)` | `ByteBufCodecs.STRING_UTF8` |
| `Identifier` | `STRING_UTF8` holding `namespace:path`. Always written with the namespace. On read, a missing namespace defaults to `minecraft`. Allowed chars: namespace `[a-z0-9_.-]`, path `[a-z0-9_.-/]`. A bad id is a decode error. | `Identifier.STREAM_CODEC`, `Identifier.isAllowedInIdentifier` |
| `List<T>` / `Set<T>` / `Map<K,V>` | `VarInt` count, then items (maps: key then value). A count above the codec's limit fails with `"<N> elements exceeded max size of: <M>"`. | `ByteBufCodecs.list / collection / map / readCount` |
| `Optional<T>` | `bool present`, then `T` if present | `ByteBufCodecs.optional` |
| `NBT` (network) | 1 type byte, then the payload; **no root name**. NBT strings are modified-UTF-8 with a `u16` length. Type `0` (END) in a non-optional slot fails with "Expected non-null compound tag". | `ByteBufCodecs.TAG`, `NbtIo` |
| NBT quotas | `TAG`: 2 097 152 bytes, depth 512 (`NbtAccounter.defaultQuota`). Trusted component codecs: unlimited heap, depth 512. | `NbtAccounter` |
| `Component` | anonymous NBT (a string tag or a compound), as above | `ComponentSerialization.TRUSTED_CONTEXT_FREE_STREAM_CODEC` |

---

## 2. Packet ids (configuration state)

Source: `generated/reports/packets.json` → `configuration`.

### Clientbound

| id | hex | name | M1 sends? |
|---|---|---|---|
| 0 | 0x00 | `cookie_request` | no |
| 1 | 0x01 | `custom_payload` | **yes** (brand) |
| 2 | 0x02 | `disconnect` | on error |
| 3 | 0x03 | `finish_configuration` | **yes** |
| 4 | 0x04 | `keep_alive` | **yes** (timer) |
| 5 | 0x05 | `ping` | no (vanilla never sends it in config) |
| 6 | 0x06 | `reset_chat` | no |
| 7 | 0x07 | `registry_data` | **yes** (×32) |
| 8 | 0x08 | `resource_pack_pop` | no |
| 9 | 0x09 | `resource_pack_push` | optional |
| 10 | 0x0A | `post_effects` | no |
| 11 | 0x0B | `store_cookie` | no |
| 12 | 0x0C | `transfer` | no |
| 13 | 0x0D | `update_enabled_features` | **yes** |
| 14 | 0x0E | `update_tags` | **yes** |
| 15 | 0x0F | `select_known_packs` | **yes** |
| 16 | 0x10 | `custom_report_details` | no |
| 17 | 0x11 | `server_links` | optional |
| 18 | 0x12 | `clear_dialog` | no |
| 19 | 0x13 | `show_dialog` | no |
| 20 | 0x14 | `code_of_conduct` | optional |

### Serverbound

| id | hex | name |
|---|---|---|
| 0 | 0x00 | `client_information` |
| 1 | 0x01 | `cookie_response` |
| 2 | 0x02 | `custom_payload` |
| 3 | 0x03 | `finish_configuration` |
| 4 | 0x04 | `keep_alive` |
| 5 | 0x05 | `pong` |
| 6 | 0x06 | `resource_pack` |
| 7 | 0x07 | `select_known_packs` |
| 8 | 0x08 | `custom_click_action` |
| 9 | 0x09 | `accept_code_of_conduct` |

**Terminal packets:** CB `finish_configuration` and SB `finish_configuration`. Once a terminal packet passes through the pipeline, that direction's codec is removed (see §12).

---

## 3. Exact vanilla sequence

Source: `ServerConfigurationPacketListenerImpl.startConfiguration`, `addOptionalTasks`, `returnToWorld`, plus the `server/network/config/*Task` classes.

On entering configuration, the server immediately sends these three packets **without waiting** for anything:

1. **CB `custom_payload`**, channel `minecraft:brand`, brand `"vanilla"` (`MinecraftServer.getServerModName`).
2. **CB `server_links`**, only if the server's link list is non-empty. The base `MinecraftServer` default is empty. A dedicated server builds the list from the `bug-report-link` property.
3. **CB `update_enabled_features`**.

It then builds a FIFO **task queue** and starts the first task:

| # | Task type id | On start (packets sent) | Finishes when |
|---|---|---|---|
| 1 | `synchronize_registries` | CB `select_known_packs` | SB `select_known_packs` arrives. The handler then sends **32× CB `registry_data`** and **1× CB `update_tags`** synchronously, then finishes the task. |
| 2 | `server_code_of_conduct` (only if the server has CoC texts) | CB `code_of_conduct` | SB `accept_code_of_conduct` |
| 3 | `server_resource_pack` (only if a server resource pack is configured) | CB `resource_pack_push` | SB `resource_pack` with a *terminal* action (§5.10) |
| 4 | `prepare_spawn` | *nothing*. It loads the player's save, resolves the spawn position, and loads spawn chunks in radius 3 (`PrepareSpawnTask.PREPARE_CHUNK_RADIUS`). | Polled each server tick; done when the spawn chunks are loaded |
| 5 | `join_world` | CB `finish_configuration` | SB `finish_configuration`. The server then switches outbound to play and spawns the player (§5.11). |

Resulting wire order for a default dedicated server (no links, no CoC, no pack):

```
S→C custom_payload(minecraft:brand, "vanilla")
S→C update_enabled_features([minecraft:vanilla])
S→C select_known_packs([minecraft:core:26.3])
C→S select_known_packs(...)                        -- client reply
S→C registry_data × 32    (order of §7)
S→C update_tags
      ... (spawn chunks load; no packets) ...
S→C finish_configuration
C→S finish_configuration                           -- switch both directions to play
```

SB `client_information`, SB `custom_payload` (client brand) and SB `keep_alive` may arrive at any point. Vanilla does not gate on them. **UNVERIFIED** (client side): the vanilla client sends `client_information` and its brand `custom_payload` right after entering configuration.

### Task queue rules (`startNextTask` / `finishCurrentTask`)

- Starting a task while one is current is an internal error ("Task … has not finished yet").
- A task only starts while the connection is open.
- Finishing a task whose type ≠ the current task's type throws `IllegalStateException` ("Unexpected request for task finish, current task: X, requested: Y"). What happens next depends on the thread (§12).
- If a task's start or tick throws, the server disconnects with `multiplayer.disconnect.configuration_error`.
- Every server tick, `tick()` runs the keep-alive logic (§11), then polls the current task.

Pseudo-code (our model; M1 may simplify):

```text
on_enter_config():
    send brand; maybe send server_links; send enabled_features
    queue = [SyncRegistries, CoC?, ResourcePack?, PrepareSpawn, JoinWorld]
    start_next()

start_next():
    assert current is None
    if !connected: return
    current = queue.pop_front()
    if current: current.start()        // may send packets

finish(kind):
    if current.kind != kind: error(...)
    current = None; start_next()
```

---

## 4. Known-pack negotiation and NBT omission

Source: `SynchronizeRegistriesTask`, `RegistrySynchronization.packRegistry`, `ServerPacksSource`, `BuiltInPackSource.CORE_PACK_INFO`, `FolderRepositorySource`.

### What vanilla offers

The offered list is the known-pack info of every **selected** data pack, in resource-manager pack order. A pack without known-pack info (user datapacks under `file/…`) contributes nothing.

| Selected pack | KnownPack offered |
|---|---|
| `vanilla` (built-in) | `minecraft` / `core` / `26.3` |
| built-in feature pack `<id>` (`trade_rebalance`, `redstone_experiments`, `minecart_improvements`), if enabled | `minecraft` / `<id>` / `26.3` |
| `file/<name>` (world or user datapack) | — |

For the default world the offer is exactly `[minecraft:core:26.3]`.

### Negotiation rule (`SynchronizeRegistriesTask.handleResponse`)

```text
negotiated = if client_reply == offered   // whole-list equality, ORDER MATTERS
             then set(offered)
             else {}                        // any difference → send everything in full
```

There is no partial intersection. Vanilla is all or nothing.

### Per-entry NBT omission (`RegistrySynchronization.packRegistry`)

Every registry entry remembers which known pack it came from (`RegistrationInfo.knownPackInfo`). A registry file that came from a pack with known-pack info gets that info; a file from a `file/…` pack gets none.

- If the entry's pack ∈ `negotiated` → write `hasData = false` and **omit NBT**. The client takes the value from its own built-in copy of that pack.
- Otherwise → write `hasData = true` and NBT encoded with the registry's network codec (§7). If encoding fails, the server raises an internal error ("Failed to serialize <key>: …").

**Answer for M1:** yes, NBT may be omitted for every entry when (a) all our registry data is byte-for-byte vanilla 26.3 core data, (b) we offer `[minecraft:core:26.3]`, and (c) the client echoes exactly that list. If the client replies with anything else (e.g. an empty list from a modified client), vanilla would send full NBT. M1 cannot do that without porting all network codecs.

**Recommended M1 behaviour:** if the reply ≠ offer, disconnect with a clear message. That is an M1 limitation; vanilla does not do this.

**UNVERIFIED** (client): a vanilla 26.3 client replies with the subset of offered packs it has locally, in offer order. For a vanilla client that is the identical list `[minecraft:core:26.3]`.

---

## 5. Packet layouts

### 5.1 CB `custom_payload` (0x01) — brand

Source: `ClientboundCustomPayloadPacket.CONFIG_STREAM_CODEC`, `BrandPayload`.

| field | type | notes |
|---|---|---|
| channel | Identifier | `minecraft:brand` |
| brand | String(32767) | `"vanilla"` in vanilla. Any string is fine; the client shows it in F3. |

For other channels, the body after the identifier is raw bytes up to the end of the frame (CB limit 1 048 576 bytes).

Example (body after packet id):

```
0F 6D 69 6E 65 63 72 61 66 74 3A 62 72 61 6E 64   ("minecraft:brand", len 15)
07 76 61 6E 69 6C 6C 61                            ("vanilla", len 7)
```

### 5.2 CB `server_links` (0x11) — optional

Source: `ClientboundServerLinksPacket`, `ServerLinks.UNTRUSTED_LINKS_STREAM_CODEC`.

| field | type | notes |
|---|---|---|
| count | VarInt | number of links |
| ┗ isKnown | bool | true = built-in label, false = custom label |
| ┗ knownType | VarInt | if `isKnown` (out-of-range id decodes as 0, `ByIdMap` ZERO): 0 `report_bug`, 1 `community_guidelines`, 2 `support`, 3 `status`, 4 `feedback`, 5 `community`, 6 `website`, 7 `forums`, 8 `news`, 9 `announcements` |
| ┗ label | Component (NBT) | if `!isKnown` |
| ┗ url | STRING_UTF8 | |

### 5.3 CB `update_enabled_features` (0x0D)

Source: `ClientboundUpdateEnabledFeaturesPacket`, `FeatureFlags.REGISTRY.toNames`.

| field | type | notes |
|---|---|---|
| count | VarInt | |
| features | Identifier × count | Set; vanilla iteration order is arbitrary (hash set). Default world: `minecraft:vanilla`. Other flags: `minecraft:trade_rebalance`, `minecraft:redstone_experiments`, `minecraft:minecart_improvements`. |

Example (default): `01 11 "minecraft:vanilla"`.

### 5.4 CB `select_known_packs` (0x0F)

Source: `ClientboundSelectKnownPacks`, `KnownPack.STREAM_CODEC`.

| field | type | notes |
|---|---|---|
| count | VarInt | no limit on the CB side |
| ┗ namespace | STRING_UTF8 | `minecraft` |
| ┗ id | STRING_UTF8 | `core` |
| ┗ version | STRING_UTF8 | `26.3` |

Example (body): `01 09 "minecraft" 04 "core" 04 "26.3"`.

### 5.5 SB `select_known_packs` (0x07)

Source: `ServerboundSelectKnownPacks`.

| field | type | notes |
|---|---|---|
| count | VarInt | **max 64**; more is a decode error |
| ┗ namespace / id / version | STRING_UTF8 ×3 | same as 5.4 |

Handler: main thread. If no registry sync task exists, it is an internal error. Otherwise the server runs §4, emits `registry_data` ×32 + `update_tags`, then finishes `synchronize_registries`.

### 5.6 CB `registry_data` (0x07)

Source: `ClientboundRegistryDataPacket`, `RegistrySynchronization.PackedRegistryEntry`.

| field | type | notes |
|---|---|---|
| registry | Identifier | e.g. `minecraft:worldgen/biome` |
| count | VarInt | number of entries (no limit) |
| ┗ id | Identifier | entry id, e.g. `minecraft:plains` |
| ┗ hasData | bool | false = taken from a negotiated known pack |
| ┗ data | NBT | only if `hasData`; the element encoded with the registry's network codec |

One packet per registry, in the order of §7. **Every** entry of the registry is listed, including those with `hasData = false`. The list defines the client's numeric ids (§8).

Example — `dimension_type`, all entries known (body):

```
18 "minecraft:dimension_type"      (24 bytes)
04
13 "minecraft:overworld"        00
19 "minecraft:overworld_caves"  00
11 "minecraft:the_end"          00
14 "minecraft:the_nether"       00
```

### 5.7 CB `update_tags` (0x0E)

Source: `ClientboundUpdateTagsPacket`, `TagNetworkSerialization.NetworkPayload`.

| field | type | notes |
|---|---|---|
| registryCount | VarInt | |
| ┗ registry | Identifier | e.g. `minecraft:block` |
| ┗ tagCount | VarInt | |
| ┗┗ tag | Identifier | tag id **without** `#`, e.g. `minecraft:mineable/pickaxe` |
| ┗┗ n | VarInt | |
| ┗┗ ids | VarInt × n | numeric element ids in that registry (§9.4) |

Both levels are hash maps in vanilla, so order is arbitrary and the client must not depend on it. Content is described in §9. The same packet type is also sent in play after `/reload`.

### 5.8 CB `code_of_conduct` (0x14) / SB `accept_code_of_conduct` (0x09) — optional

Source: `ClientboundCodeOfConductPacket`, `ServerboundAcceptCodeOfConductPacket`, `ServerCodeOfConductConfigurationTask`.

| packet | field | type | notes |
|---|---|---|---|
| CB `code_of_conduct` | text | STRING_UTF8 | plain text shown to the user |
| SB `accept_code_of_conduct` | — | — | empty body |

How vanilla picks the text: a dedicated server with `enable-code-of-conduct` loads `codeofconduct/<lang>.txt` into a language → text map. The task looks up, in order:

1. the client's language, lowercased;
2. `en_us`;
3. the first entry.

The language is read when the task starts, from whatever `client_information` the server has stored by then.

**UNVERIFIED** (client): if the user declines, the client disconnects itself; the server gets no packet.

### 5.9 CB `resource_pack_push` (0x09) — optional

Source: `ClientboundResourcePackPushPacket`, `ServerResourcePackConfigurationTask`.

| field | type | notes |
|---|---|---|
| id | UUID | pack id (`resource-pack-id`, or derived from the URL) |
| url | STRING_UTF8 | `resource-pack` |
| hash | String(40) | hex SHA-1 (`resource-pack-sha1`), may be empty |
| required | bool | `require-resource-pack` |
| prompt | Optional\<Component NBT\> | `resource-pack-prompt` |

### 5.10 SB `resource_pack` (0x06)

Source: `ServerboundResourcePackPacket`, `ServerCommonPacketListenerImpl.handleResourcePackResponse`.

| field | type | notes |
|---|---|---|
| id | UUID | |
| action | VarInt enum | 0 `SUCCESSFULLY_LOADED`, 1 `DECLINED`, 2 `FAILED_DOWNLOAD`, 3 `ACCEPTED`, 4 `DOWNLOADED`, 5 `INVALID_URL`, 6 `FAILED_RELOAD`, 7 `DISCARDED`. Out of range → decode error. |

Terminal actions are all except `ACCEPTED`(3) and `DOWNLOADED`(4). A terminal action finishes the `server_resource_pack` task. `DECLINED` while the server pack is required → disconnect `multiplayer.requiredTexturePrompt.disconnect`.

### 5.11 CB `finish_configuration` (0x03) / SB `finish_configuration` (0x03)

Both have an empty body and both are terminal. The SB handler (main thread, `handleConfigurationFinished`) does, in order:

1. Finish task `join_world`. A mismatch is an internal error (see §12).
2. Switch outbound to the play protocol.
3. If a player with the same UUID is online → disconnect `multiplayer.disconnect.duplicate_login`.
4. If the login check (ban, whitelist, full) fails → disconnect with that reason.
5. Spawn the player; play begins. If this step throws → disconnect `multiplayer.disconnect.invalid_player_data`.

### 5.12 Keep-alive and ping

| packet | id | field | type |
|---|---|---|---|
| CB `keep_alive` | 0x04 | challenge | i64 |
| SB `keep_alive` | 0x04 | challenge | i64 |
| CB `ping` | 0x05 | id | i32 |
| SB `pong` | 0x05 | id | i32 |

Vanilla never sends `ping` in configuration and ignores `pong`. Keep-alive rules are in §11.

### 5.13 SB `client_information` (0x00)

Source: `ServerboundClientInformationPacket`, `ClientInformation`. Handled on the network thread and stored; it can arrive any number of times.

| field | type | notes |
|---|---|---|
| language | String(16) | e.g. `en_us` |
| viewDistance | i8 | chunks |
| chatVisibility | VarInt | 0 FULL, 1 SYSTEM, 2 HIDDEN; out of range **wraps** (modulo) |
| chatColors | bool | |
| modelCustomisation | u8 | bitmask: 0 cape, 1 jacket, 2 left sleeve, 3 right sleeve, 4 left pants, 5 right pants, 6 hat |
| mainHand | VarInt | 0 LEFT, 1 RIGHT; out of range → LEFT |
| textFilteringEnabled | bool | |
| allowsListing | bool | |
| particleStatus | VarInt | 0 ALL, 1 DECREASED, 2 MINIMAL; out of range **wraps** |

Default before any packet arrives: `en_us`, 2, FULL, true, 0, RIGHT, false, false, ALL (`ClientInformation.createDefault`).

### 5.14 Other serverbound packets

| packet | id | layout | vanilla behaviour |
|---|---|---|---|
| `custom_payload` | 0x02 | Identifier channel + raw bytes (≤ 32 767) | ignored (the client brand arrives here as `minecraft:brand` + String) |
| `cookie_response` | 0x01 | Identifier key, Optional\<VarInt-length byte array, max 5120\> | no cookie was requested → disconnect `multiplayer.disconnect.unexpected_query_response` |
| `custom_click_action` | 0x08 | Identifier id, then length-prefixed (max 65 536) optional NBT (quota 32 768 bytes, depth 16) | passed to the server's click-action hook; M1: ignore |

### 5.15 CB `disconnect` (0x02)

| field | type | notes |
|---|---|---|
| reason | Component (anonymous NBT) | e.g. a `{"translate": "disconnect.timeout"}` compound, or a plain string tag |

---

## 6. Data files → registries

Source: `FileToIdConverter.registry`, `Registries.elementsDirPath`, `Registries.tagsDirPath`.

- **Element** `<ns>:<name>` of registry `minecraft:<reg>` comes from `data/<ns>/<reg>/<name>.json`. For `worldgen/biome` that is `data/minecraft/worldgen/biome/plains.json`. Only the `.json` suffix is stripped; subdirectories become part of the name. In vanilla 26.3 no synced registry has subdirectories.
- **Tag** `<ns>:<name>` of registry `minecraft:<reg>` comes from `data/<ns>/tags/<reg>/<name>.json`. Subdirectories are kept: `tags/block/mineable/pickaxe.json` → `minecraft:mineable/pickaxe`.
- With several packs, the highest-priority pack's file wins for an element. Tags **merge** across packs (§9.2).
- Our copy of the data is `mc-reference/vanilla/generated/data/minecraft/**`. It matches the `vanilla` (core) pack.

---

## 7. Synced registries — exact order

Source: `RegistryDataLoader.SYNCHRONIZED_REGISTRIES` (list order = send order), iterated by `RegistrySynchronization.packRegistries`. A registry missing from the world-layer access is skipped. In vanilla all 32 are present. The codec column says which field set the full-NBT path would need (`NETWORK_CODEC` = reduced client-side form; `DIRECT_CODEC`/`CODEC` = full form). The M1 known-pack path does not need it.

| # | registry | network codec | nonEmpty validator | entries (vanilla) |
|---|---|---|---|---|
| 1 | `minecraft:worldgen/biome` | NETWORK | | 67 |
| 2 | `minecraft:chat_type` | DIRECT | | 7 |
| 3 | `minecraft:trim_pattern` | DIRECT | | 18 |
| 4 | `minecraft:trim_material` | DIRECT | | 11 |
| 5 | `minecraft:wolf_variant` | NETWORK | yes | 9 |
| 6 | `minecraft:wolf_sound_variant` | NETWORK | yes | 7 |
| 7 | `minecraft:pig_variant` | NETWORK | yes | 3 |
| 8 | `minecraft:pig_sound_variant` | NETWORK | yes | 3 |
| 9 | `minecraft:frog_variant` | NETWORK | yes | 3 |
| 10 | `minecraft:cat_variant` | NETWORK | yes | 11 |
| 11 | `minecraft:cat_sound_variant` | NETWORK | yes | 2 |
| 12 | `minecraft:cow_sound_variant` | DIRECT | yes | 2 |
| 13 | `minecraft:cow_variant` | NETWORK | yes | 3 |
| 14 | `minecraft:chicken_sound_variant` | DIRECT | yes | 2 |
| 15 | `minecraft:chicken_variant` | NETWORK | yes | 3 |
| 16 | `minecraft:zombie_nautilus_variant` | NETWORK | yes | 2 |
| 17 | `minecraft:painting_variant` | DIRECT | yes | 51 |
| 18 | `minecraft:sulfur_cube_archetype` | DIRECT | | 12 |
| 19 | `minecraft:dimension_type` | NETWORK | | 4 |
| 20 | `minecraft:damage_type` | DIRECT | | 51 |
| 21 | `minecraft:banner_pattern` | DIRECT | | 43 |
| 22 | `minecraft:enchantment` | DIRECT | | 43 |
| 23 | `minecraft:jukebox_song` | DIRECT | | 22 |
| 24 | `minecraft:instrument` | DIRECT | | 8 |
| 25 | `minecraft:test_environment` | DIRECT | | 1 |
| 26 | `minecraft:test_instance` | DIRECT | | 1 |
| 27 | `minecraft:dialog` | DIRECT | | 3 |
| 28 | `minecraft:world_clock` | DIRECT | | 2 |
| 29 | `minecraft:timeline` | NETWORK | | 4 |
| 30 | `minecraft:decorated_pot_pattern` | CODEC | | 23 |
| 31 | `minecraft:block_transformer` | DIRECT | | 3 |
| 32 | `minecraft:worldgen/block_state_provider` | DIRECT | | 8 |

Total: 432 entries in 32 packets.

**Server-only data registries.** These are loaded from data and never sent:

- worldgen: carver, configured/placed feature, structure, structure_set, processor_list, template_pool, noise_settings, noise, density_function, world_preset, flat_level_generator_preset, multi_noise_biome_source_parameter_list;
- other: trial_spawner, enchantment_provider, villager_trade, trade_set, `dimension` (level stem);
- reloadable: loot_table, predicate, item_modifier, advancement, recipe, and the rest of the reloadable set.

---

## 8. Entry order within a registry (defines dynamic ids)

Source: `ResourceManagerRegistryLoadTask.load` (sorts the parsed map by key before registering), `Identifier.compareTo`, `RegistrySynchronization.packRegistry` (iterates in registration order).

**Rule:** entries are sent in ascending order of their **resource file identifier** (`<ns>:<registry_dir>/<name>.json`, e.g. `minecraft:worldgen/biome/plains.json`), compared **path first, then namespace**, each as a plain string compare. The sort runs on the file-identifier map before the `.json` suffix and directory prefix are stripped. Within one registry the prefix is shared, so this equals sorting by `<name>.json`. It differs from sorting bare names only when a name contains a char below `.` (e.g. `-`): `a-b.json` < `a.json`, but `a` < `a-b`. No vanilla 26.3 synced entry contains `-` or `.`, so for vanilla the result equals a bare-name sort. The client registers entries in the order received, so

> dynamic numeric id of an entry = its 0-based index in that registry's `registry_data` list.

For an all-`minecraft` registry this is just the sorted file names, e.g. `worldgen/biome`:

| id | entry | id | entry |
|---|---|---|---|
| 0 | badlands | 10 | deep_cold_ocean |
| 1 | bamboo_jungle | 12 | deep_frozen_ocean |
| 2 | basalt_deltas | 13 | deep_lukewarm_ocean |
| 3 | beach | 14 | deep_ocean |
| 4 | birch_forest | 23 | frozen_ocean |
| 5 | cherry_grove | 30 | lukewarm_ocean |
| 6 | cold_ocean | 36 | ocean |
| 9 | dark_forest | 60 | warm_ocean |

Other examples:

- `dimension_type` = [overworld, overworld_caves, the_end, the_nether];
- `chat_type` = [chat, emote_command, msg_command_incoming, msg_command_outgoing, say_command, team_msg_command_incoming, team_msg_command_outgoing].

With custom namespaces, `foo:<dir>/aaa.json` sorts **after** `minecraft:<dir>/a.json` (path `…/aaa.json` > `…/a.json`) and **before** `minecraft:<dir>/b.json`. Namespace only breaks ties on equal paths.

---

## 9. `update_tags` content and tag resolution

### 9.1 Which registries are included

Source: `TagNetworkSerialization.serializeTagsToNetwork`, `RegistrySynchronization.networkSafeRegistries`.

A registry is included iff it has **at least one tag** and is either:

- one of the 32 synced registries of §7 (from the world layer), or
- any **static** (built-in, hard-coded) registry.

Registries with tags in the world layer that are *not* synced are excluded: `villager_trade`, `worldgen/structure`, `worldgen/feature` (configured), `worldgen/world_preset`, `worldgen/flat_level_generator_preset`.

Vanilla 26.3 result (tag files under `generated/data/minecraft/tags`):

| registry | kind | id source | tags |
|---|---|---|---|
| `minecraft:worldgen/biome` | synced | registry_data index | 86 |
| `minecraft:damage_type` | synced | registry_data index | 36 |
| `minecraft:enchantment` | synced | registry_data index | 22 |
| `minecraft:banner_pattern` | synced | registry_data index | 11 |
| `minecraft:painting_variant` | synced | registry_data index | 1 |
| `minecraft:instrument` | synced | registry_data index | 3 |
| `minecraft:dialog` | synced | registry_data index | 2 |
| `minecraft:timeline` | synced | registry_data index | 4 |
| `minecraft:block` | static | `registries.json` | 300 |
| `minecraft:item` | static | `registries.json` | 236 |
| `minecraft:entity_type` | static | `registries.json` | 49 |
| `minecraft:fluid` | static | `registries.json` | 10 |
| `minecraft:game_event` | static | `registries.json` | 5 |
| `minecraft:potion` | static | `registries.json` | 5 |
| `minecraft:point_of_interest_type` | static | `registries.json` | 3 |

That is 15 registries and 773 tags. A static registry with no tag files is left out entirely.

**UNVERIFIED** (client): sending fewer registries than vanilla is tolerated. The client keeps no tags for a missing registry, and gameplay that checks those tags (e.g. `mineable/*`, which drives break speed) then misbehaves. M1 should send all 15.

### 9.2 Tag file format and merging

Source: `TagFile`, `TagEntry`, `TagLoader.load`.

```jsonc
{ "replace": false,            // optional, default false
  "values": [
    "minecraft:stone",          // element, required
    "#minecraft:logs",          // tag reference, required
    { "id": "minecraft:foo", "required": false },   // optional element
    { "id": "#minecraft:bar", "required": false }   // optional tag ref
  ] }
```

- A leading `#` marks a tag reference. A bare string means `required = true`.
- For one tag id, the files from **all** packs are visited in pack order (lowest priority first). `replace: true` drops the entries gathered so far, then that file's entries are appended.
- A file that fails to parse is logged ("Couldn't read tag list …") and skipped; the other files still count.
- No vanilla 26.3 tag file uses the object form or `replace: true`. Our parser should still accept both.

### 9.3 Resolution algorithm

Source: `TagLoader.build`, `TagLoader.tryBuildTag`, `TagEntry.build`, `DependencySorter`.

```text
resolve_tags(raw: Map<TagId, Vec<Entry>>, lookup_element) -> Map<TagId, Vec<Element>>:
    // 1. order tags so referenced tags are built first
    //    edges: every tag reference (required AND optional); an edge that would
    //    close a cycle is skipped. DFS, dependencies emitted before dependents.
    built = {}
    for tag in dependency_order(raw):
        out = ordered_set()                 // insertion order, no duplicates
        missing = []
        for e in raw[tag]:
            if e.is_tag:
                if built has e.id:  out.extend(built[e.id])
                elif e.required:    missing.push("#" + e.id)
                // optional & absent → contributes nothing
            else:
                if element e.id exists:  out.insert(e.id)
                elif e.required:         missing.push(e.id)
        if missing.empty(): built[tag] = out.to_vec()
        else: log "Couldn't load tag <tag> as it is missing following references: …"
              // the tag is DROPPED entirely (not sent); tags referencing it
              // then see it as absent
    return built
```

Notes:

- Element order inside a tag = first-occurrence order after inlining referenced tags in place. Duplicates are removed. This order is what goes on the wire. The client treats tags as sets, but matching vanilla keeps packet diffs clean.
- A required element missing from a **static** registry drops only that tag. In a **synced (data-driven)** registry vanilla fails harder: the required lookup creates a placeholder holder, and the registry freeze then aborts the whole data load ("Unbound values in registry"). For our server, treat a missing required element in any registry as a **startup error**.
- Cycles: vanilla skips the back-edge and builds anyway. A tag in a cycle that needs an unbuilt tag ends up "missing" and is dropped. Vanilla data has no cycles.

### 9.4 Mapping elements to numeric ids

| registry kind | id of element | data source |
|---|---|---|
| static (block, item, fluid, entity_type, game_event, potion, point_of_interest_type) | `protocol_id` of the entry | `generated/reports/registries.json` → `minecraft:<reg>.entries.<id>.protocol_id` |
| synced (biome, damage_type, …) | index in our `registry_data` list (§8) | computed at startup |

Static registry facts (`registries.json`):

| registry | registry protocol_id | entries | default |
|---|---|---|---|
| `minecraft:block` | 4 | 1286 | `minecraft:air` |
| `minecraft:item` | 7 | 1658 | `minecraft:air` |
| `minecraft:fluid` | 2 | 5 | `minecraft:empty` |
| `minecraft:entity_type` | 6 | 161 | `minecraft:pig` |
| `minecraft:game_event` | 0 | 61 | `minecraft:step` |
| `minecraft:potion` | 8 | 46 | — |
| `minecraft:point_of_interest_type` | 25 | 21 | — |

(The registry-level `protocol_id` is not used in `update_tags`. The registry is identified by its Identifier.)

### 9.5 Worked examples

- `minecraft:worldgen/biome` / `minecraft:is_deep_ocean` has values `[deep_frozen_ocean, deep_cold_ocean, deep_ocean, deep_lukewarm_ocean]`, so it goes on the wire as **[12, 10, 14, 13]**.
- `minecraft:worldgen/biome` / `minecraft:is_ocean` has values `[#is_deep_ocean, frozen_ocean, ocean, cold_ocean, lukewarm_ocean, warm_ocean]`, so it goes on the wire as **[12, 10, 14, 13, 23, 36, 6, 30, 60]**. The referenced tag is inlined at its position.
- `minecraft:fluid` / `minecraft:water` has values `[water, flowing_water]`. Fluid ids are empty 0, flowing_water 1, water 2, flowing_lava 3, lava 4, so it goes on the wire as **[2, 1]**.
- `minecraft:block` / `minecraft:logs` has values `[#logs_that_burn, #crimson_stems, #warped_stems]`. It resolves recursively and is sent as block protocol ids.

The client drops unknown ids silently (`TagNetworkSerialization.deserializeTagsFromNetwork` skips ids that don't resolve). Wrong ids corrupt gameplay without any error, so test these mappings.

---

## 10. Feature flags and feature packs

Known flags: `minecraft:vanilla`, `minecraft:trade_rebalance`, `minecraft:redstone_experiments`, `minecraft:minecart_improvements`. The default world enables `{vanilla}` only.

Enabling a feature pack would:

- add a flag to §5.3;
- add a KnownPack to the §5.4 offer;
- possibly add data. `trade_rebalance` ships loot tables, enchantment tags and villager trades, which changes enchantment tag contents.

**M1: vanilla flag only.**

---

## 11. Keep-alive in configuration

Source: `ServerCommonPacketListenerImpl` (constructor, `keepConnectionAlive`, `checkIfClosed`, `handleKeepAlive`, `send`). The same logic is used in play.

State: `last` (ms, monotonic), `pending` (bool), `challenge` (i64), `closed` / `closed_at`.

```text
on listener created:   last = now_ms()
every server tick (50 ms):
    if !singleplayer_owner && now - last >= 15000:
        if pending:            disconnect("disconnect.timeout")
        elif closed:           if now - closed_at >= 15000: disconnect("disconnect.timeout")
                               // a closed listener never sends a keep-alive
        else:                  pending = true; last = now; challenge = now
                               send CB keep_alive(challenge)
on SB keep_alive(id):
    if pending && id == challenge:
        rtt = now - last; latency = (latency*3 + rtt) / 4; pending = false
    else:
        disconnect("disconnect.timeout")       // unsolicited or wrong id
on sending a terminal packet (CB finish_configuration): closed = true, closed_at = now
```

- The clock is monotonic (`Util.getMillis` uses nanoTime / 1e6). The challenge is that clock value, not wall time. Any i64 works, because the client just echoes it.
- The first keep-alive goes out ≈15 s after the listener is created. A config phase that finishes within 15 s sends none.
- The client must answer within the next 15 s, or the next check disconnects it.
- `singleplayer_owner` (integrated-server host) is exempt from keep-alive entirely. A dedicated server never has one.
- After CB `finish_configuration` (closed), the timeout fires at the first tick where both `now - last >= 15000` and `now - closed_at >= 15000` hold.
- The netty pipeline also has a 30 s read timeout (`ReadTimeoutHandler`) → `disconnect.timeout`.

---

## 12. Errors, unknown and out-of-order packets

Sources: `Connection.exceptionCaught / channelRead0 / channelInactive`, `PacketDecoder`, `PacketUtils.ensureRunningOnSameThread`, `PacketProcessor`, `ServerCommonPacketListenerImpl.onPacketError`, `UnconfiguredPipelineHandler`.

| Situation | Vanilla result |
|---|---|
| Unknown packet id | Decode error "Received unknown packet id N" → disconnect (see next row) |
| Body too short / malformed / limit exceeded / bad Identifier / enum out of range | Decode error → `Connection.exceptionCaught` → CB `disconnect` with `disconnect.genericReason` ("Internal Exception: …"), then close. Only the first fault sends a disconnect. |
| Leftover bytes after the body | Decode error ("… larger than I expected …") → same as above |
| Handler throws on the **main** thread (`select_known_packs`, `finish_configuration`, `resource_pack`, `custom_click_action`) | **No disconnect.** Logged "Failed to handle packet …, suppressing error" and counted. Out-of-memory is rethrown. |
| Handler throws on the **network** thread (`client_information`, `accept_code_of_conduct`, `keep_alive`, `pong`, `custom_payload`, `cookie_response`) | Propagates → `disconnect.genericReason` |
| Any vanilla `disconnect(reason)` from a listener | Sends CB `disconnect`, closes the channel, marks the connection read-only (no further inbound packets handled) |
| SB `select_known_packs` with no negotiation in progress | Internal error on the main thread → suppressed (no disconnect) |
| SB `select_known_packs` **twice** (derived) | The second one re-runs §4 and re-sends all registry_data + update_tags, then fails to finish the (already finished) task → suppressed. **UNVERIFIED** what the client does with a duplicate set. |
| SB `accept_code_of_conduct` when CoC is not the current task | Task-mismatch error on the network thread → `disconnect.genericReason` |
| SB `cookie_response` (never requested) | `multiplayer.disconnect.unexpected_query_response` |
| SB `keep_alive` unsolicited or with a wrong id | `disconnect.timeout` |
| SB `resource_pack` DECLINED while required | `multiplayer.requiredTexturePrompt.disconnect` |
| SB `finish_configuration` **too early** (derived, **UNVERIFIED** end-to-end) | It is terminal, so the inbound codec is removed and auto-read is turned off on arrival. The main-thread handler fails the task-mismatch check (suppressed), so play is never entered. The connection stalls until the keep-alive or 30 s read timeout fires → `disconnect.timeout`. |
| Any bytes after SB `finish_configuration` but before the play codec is installed | Decode error "Pipeline has no inbound protocol configured, can't process packet …" |
| Duplicate player at finish | `multiplayer.disconnect.duplicate_login` |
| Login refused at finish (`PlayerList.canPlayerLogin`: ban, whitelist, server full) | disconnect with that reason |
| Exception while spawning at finish | `multiplayer.disconnect.invalid_player_data` |
| Exception starting or ticking a config task | `multiplayer.disconnect.configuration_error` |
| Peer closes the socket | `disconnect.endOfStream` (no packet) |

**Recommended M1 policy** (simpler than vanilla, and safe):

- Any decode error, unknown id, or packet that is invalid for the current step → send CB `disconnect` with a translatable reason, then close.
- Do not reproduce vanilla's "suppress and stall".
- Accept `client_information`, `custom_payload`, `keep_alive` and `pong` at any time.

---

## 13. Rust implementation notes (M1)

1. **Build time / startup:**
   - Walk `data/minecraft/<reg>/*.json` for the 32 registries of §7.
   - Sort entries by (`<name>.json`, namespace) — see §8 — and store `Vec<Identifier>` per registry, plus a `HashMap<Identifier, u32>` index.
   - Assert the counts of §7 (432 total) in a unit test.
2. **Pre-encode** the 32 `registry_data` bodies (all `hasData = false`) and the single `update_tags` body once at startup. Write them per connection; they never change in M1.
3. **Tags:**
   - Parse every `data/minecraft/tags/<reg>/**.json` for the 15 registries of §9.1.
   - Resolve with §9.3 using an insertion-ordered set (`indexmap::IndexSet` or Vec + HashSet).
   - Map ids with §9.4: static ids from `registries.json`, dynamic ids from step 1.
   - Treat any missing required reference as a startup error.
4. **Tests that pin the behaviour:**
   - `is_deep_ocean` → [12, 10, 14, 13];
   - `is_ocean` → [12, 10, 14, 13, 23, 36, 6, 30, 60];
   - `fluid:water` → [2, 1];
   - biome index of `plains`;
   - packet-id constants vs `packets.json`;
   - a byte-exact golden for the brand, `update_enabled_features`, `select_known_packs` and `dimension_type` `registry_data` bodies (§5).
5. **State machine:**
   - `AwaitKnownPacks` → (reply == offer ? send registries : disconnect) → `PrepareSpawn` → send finish → `AwaitFinishAck` → play.
   - CoC and resource-pack states are skipped in M1.
6. **Keep-alive:** use a monotonic `Instant`. Send at 15 s, time out at 15 s pending. Close on a mismatched id.

---

## 14. UNVERIFIED items

1. Exact client reply to `select_known_packs`. Assumed: the offered packs it has locally, in offer order. For vanilla that is the identical `[minecraft:core:26.3]`.
2. Client order and timing of SB `client_information` and brand `custom_payload` after entering configuration.
3. Client tolerance for `update_tags` that omits some registries, or for non-vanilla map order. Order should be irrelevant, since both levels are maps.
4. Whether the client needs the `server_links`, CoC or resource-pack steps. Vanilla skips them by default, so M1 skipping them should be safe.
5. End-to-end behaviour of an early SB `finish_configuration` (stall then timeout) and the client's reaction to a duplicate registry set. **Server side resolved:** `synchronizeRegistriesTask` is never cleared, so a second `select_known_packs` re-runs §4, re-sends all registries + tags, then the task-finish mismatch is suppressed. Client side still unverified.
6. Client behaviour when the user declines a code of conduct.
7. ~~`ResourceKey.compareTo` details.~~ **Resolved:** the loader sorts the map of resource *file* identifiers with `Map.Entry.comparingByKey` (`Identifier.compareTo`: path, then namespace). See §8 for the `-` nuance.

---

## Verification log

Adversarial re-check on 2026-10-28 against the decompiled 26.3 sources (`mc-reference/vanilla/src/net/minecraft`), `generated/reports/packets.json`, `generated/reports/registries.json`, `generated/data`, and the nested server jar (`META-INF/versions/26.3/server-26.3.jar`, `version.json`: protocol 777). No source text was copied.

**Confirmed unchanged:**

| Area | Checked against | Result |
|---|---|---|
| §2 packet ids (CB 0–20, SB 0–9) | `packets.json` | all match |
| §3 start order (brand → server_links if non-empty → features → tasks), task queue, CoC language fallback | `ServerConfigurationPacketListenerImpl`, `config/*Task` | match. `PREPARE_CHUNK_RADIUS` = 3. `JoinWorldTask` sends finish. |
| §4 known packs (all-or-nothing list equality; per-entry skip on `knownPackInfo`) | `SynchronizeRegistriesTask`, `RegistrySynchronization`, `KnownPack.vanilla`, `BuiltInPackSource.CORE_PACK_INFO`, `ServerPacksSource` | match. Version string = `SharedConstants` version id `26.3`. Feature packs are `minecraft:<id>:26.3`. |
| §5 codecs: brand/custom_payload limits, server_links, enabled features, known packs (CB unbounded, SB ≤ 64), registry_data, code_of_conduct, resource_pack_push (hash ≤ 40), resource_pack action order + terminality, finish, client_information field order + enum strategies, cookie (5120), custom_click_action (65536 / 32768 / depth 16), disconnect (trusted context-free component) | packet classes, `ServerLinks`, `ClientInformation`, `ClientboundStoreCookiePacket`, `NbtAccounter` | match |
| §7 32 synced registries: order, codecs, `nonEmpty`, entry counts (432) | `RegistryDataLoader.SYNCHRONIZED_REGISTRIES`, jar data | match |
| §8 biome / dimension_type / chat_type indices | sorted jar file names | match |
| §9 tag registries (15, 773 tags), serialization (filters empty, `getId`), examples `is_deep_ocean`, `is_ocean`, `fluid:water` | `TagNetworkSerialization`, tag JSONs, `registries.json` static ids | match |
| §10 flag names | `FeatureFlags` | match |
| §11 constants (15 s interval, 15 s closed timeout, latency EMA, 30 s read timeout) | `ServerCommonPacketListenerImpl`, `Connection`, `ServerConnectionListener` | match |
| §12 thread split, suppression message, OOM rethrow, terminal-packet pipeline swap, "no inbound protocol" error | `PacketUtils`, `PacketProcessor`, `ServerPacketListener`, `ProtocolSwapHandler`, `UnconfiguredPipelineHandler` | match |

**Fixed:**

1. §8: the sort key is the resource **file** identifier (`<dir>/<name>.json`), not the bare element id. Added the `-` nuance. Vanilla results are unchanged. Fixed the namespace example and the §13 sorting note to match.
2. §11: added the singleplayer-owner exemption and the note that a closed listener never sends a keep-alive. Clarified when the post-finish timeout fires.
3. §12: added the `canPlayerLogin` refusal at finish (ban/whitelist/full) and the read-only effect of a vanilla disconnect.
4. §5.2: noted that an out-of-range known link type decodes as 0 (`ByIdMap` ZERO).
5. §14: #7 resolved; #5 resolved on the server side.

**Still UNVERIFIED (client behaviour, no client sources):** §14 #1–#4, #6, the client half of #5.
