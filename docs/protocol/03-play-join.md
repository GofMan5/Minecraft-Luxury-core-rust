# 03 — Play phase: join sequence and core loop (MC Java 26.3)

| key | value |
|---|---|
| game version | 26.3 |
| protocol version | 777 |
| world_version | 5023 |
| data pack version | 121 |

This document is the spec for the **play** phase that Milestone 1 needs: a vanilla client joins a flat world, walks, sees other players and chats.

**How it was verified.** Every layout below was checked against the decompiled 26.3 server sources:

- `net.minecraft.network.protocol.game.*` for the packet codecs
- `net.minecraft.server.players.PlayerList`
- `net.minecraft.server.network.ServerGamePacketListenerImpl`, `ServerCommonPacketListenerImpl` and `ServerConfigurationPacketListenerImpl`
- `net.minecraft.server.level.ServerPlayer`, `ChunkMap`, `ChunkTrackingView` and `PlayerChunkSender`
- the generated `reports/packets.json` and `reports/registries.json`

No Java text is reproduced. Logic is described in our own words and pseudo-code.

**Limits of verification.** The client source is **not** available, so anything about client-side tolerance is marked **UNVERIFIED:**. Do not use wiki.vg for anything here; it predates 26.x.

Previous phase: `02-configuration.md`. Its conventions (VarInt framing, sorted registry ids, Component NBT encoding) are assumed.

---

## 1. Conventions and primitives

| name | encoding |
|---|---|
| BOOL | 1 byte, `00` / `01` |
| BYTE / UBYTE | 1 byte |
| SHORT | 2 bytes, big-endian |
| INT | 4 bytes, big-endian |
| LONG | 8 bytes, big-endian |
| FLOAT / DOUBLE | IEEE-754, big-endian (4 / 8 bytes) |
| VarInt / VarLong | LEB128, 7 bits per byte, low group first, MSB = continue. Negative values are encoded as unsigned 32/64-bit, so a negative VarInt is always 5 bytes. Example: `-63` = `C1 FF FF FF 0F` |
| String | VarInt byte length + UTF-8. `stringUtf8(n)` caps the character count at n |
| Identifier / ResourceKey | String, e.g. `minecraft:overworld` |
| holder (registry ref) | VarInt = index of the entry in the order it was sent in `registry_data` (sorted order, see 02 §8). **No +1 offset** |
| OPTIONAL_VAR_INT | VarInt: `0` = empty, otherwise value + 1 |
| optional(X) / nullable(X) | BOOL present, then X if true |
| list / collection / map | VarInt count, then the elements (map: key, value pairs) |
| enum (idMapper / VarInt) | VarInt ordinal/id |
| UUID | 2 LONGs (most significant first) |
| BlockPos (packed) | LONG: `((x & 0x3FFFFFF) << 38) \| ((z & 0x3FFFFFF) << 12) \| (y & 0xFFF)` |
| ChunkPos (packed) | LONG: `(x as u32 as u64) \| ((z as u64) << 32)` (`ChunkPos.pack`) |
| GlobalPos | Identifier dimension + BlockPos LONG |
| Vec3 | 3 DOUBLE (x, y, z) |
| fixedBitSet(n) | `ceil(n/8)` bytes; bit i lives in byte `i/8`, bit `i%8` (little-endian bit order, `BitSet.toByteArray`) |
| enumSet(E) | fixedBitSet(E.values().length) over the ordinals |
| Component | anonymous network NBT: tag type byte + payload, no root name. A plain literal can be sent as a bare string tag: `08` + u16 length + modified-UTF-8 text |

For `StreamCodec.composite(...)`, the order of the arguments is the wire order. That rule is used for every table below.

Frequently used enums:

| enum | values |
|---|---|
| GameType | 0 survival, 1 creative, 2 adventure, 3 spectator |
| Difficulty | 0 peaceful, 1 easy, 2 normal, 3 hard |
| InteractionHand | 0 MAIN_HAND, 1 OFF_HAND |
| HumanoidArm | 0 LEFT, 1 RIGHT |
| ChatVisiblity | 0 FULL, 1 SYSTEM, 2 HIDDEN |
| ParticleStatus | 0 ALL, 1 DECREASED, 2 MINIMAL |

---

## 2. Packet ids

Source: `generated/reports/packets.json`, `play` section. **M1 sends?** means the M1 server must implement this direction. "opt" = useful but not required.

### 2.1 Clientbound (subset relevant to M1)

| id | hex | name | M1 sends? |
|---|---|---|---|
| 0 | 0x00 | bundle_delimiter | no |
| 1 | 0x01 | add_entity | **yes** (other players) |
| 2 | 0x02 | animate | opt |
| 4 | 0x04 | block_changed_ack | no (no block editing in M1) |
| 10 | 0x0A | change_difficulty | **yes** |
| 11 | 0x0B | chunk_batch_finished | **yes** |
| 12 | 0x0C | chunk_batch_start | **yes** |
| 16 | 0x10 | commands | **yes** |
| 18 | 0x12 | container_set_content | opt |
| 20 | 0x14 | container_set_slot | opt |
| 24 | 0x18 | custom_payload | no |
| 32 | 0x20 | disconnect | **yes** |
| 34 | 0x22 | entity_event | **yes** (op level) |
| 35 | 0x23 | entity_position_sync | opt |
| 38 | 0x26 | forget_level_chunk | **yes** |
| 39 | 0x27 | game_event | **yes** (event 13) |
| 44 | 0x2C | initialize_border | **yes** |
| 45 | 0x2D | keep_alive | **yes** |
| 46 | 0x2E | level_chunk_with_light | **yes** (see doc 04) |
| 50 | 0x32 | login | **yes** |
| 54 | 0x36 | move_entity_pos | **yes** |
| 55 | 0x37 | move_entity_pos_rot | **yes** |
| 57 | 0x39 | move_entity_rot | **yes** |
| 63 | 0x3F | pong_response | opt (reply to ping_request) |
| 65 | 0x41 | player_abilities | **yes** |
| 66 | 0x42 | player_chat | no (M1 uses system_chat) |
| 70 | 0x46 | player_info_remove | **yes** |
| 71 | 0x47 | player_info_update | **yes** |
| 73 | 0x49 | player_position | **yes** |
| 75 | 0x4B | recipe_book_add | opt |
| 77 | 0x4D | recipe_book_settings | opt |
| 78 | 0x4E | remove_entities | **yes** |
| 85 | 0x55 | rotate_head | **yes** |
| 88 | 0x58 | server_data | opt |
| 96 | 0x60 | set_chunk_cache_center | **yes** |
| 97 | 0x61 | set_chunk_cache_radius | no (runtime change only) |
| 99 | 0x63 | set_default_spawn_position | **yes** |
| 101 | 0x65 | set_entity_data | opt |
| 103 | 0x67 | set_entity_motion | no |
| 104 | 0x68 | set_equipment | no |
| 105 | 0x69 | set_experience | opt |
| 106 | 0x6A | set_health | opt |
| 107 | 0x6B | set_held_slot | **yes** |
| 113 | 0x71 | set_simulation_distance | no (runtime change only) |
| 115 | 0x73 | set_time | **yes** |
| 120 | 0x78 | start_configuration | no |
| 123 | 0x7B | swing_animation | **yes** (arm swing of others) |
| 124 | 0x7C | system_chat | **yes** |
| 128 | 0x80 | teleport_entity | opt |
| 130 | 0x82 | ticking_state | **yes** |
| 131 | 0x83 | ticking_step | **yes** |
| 134 | 0x86 | update_attributes | no |
| 136 | 0x88 | update_recipes | **yes** |
| 137 | 0x89 | update_tags | no (done in configuration) |

Other clientbound ids that may be useful later: 3 `award_stats`, 23 `custom_chat_completions`, 31 `delete_chat`, 33 `disguised_chat`, 49 `light_update`, 62 `ping`, 74 `player_rotation`, 84 `respawn`, 98 `set_cursor_item`, 110 `set_player_inventory`, 125 `tab_list`, 133 `update_advancements`, 143 `show_dialog`.

### 2.2 Serverbound (complete, 69 packets)

| id | hex | name | M1 handles? |
|---|---|---|---|
| 0 | 0x00 | accept_teleportation | **yes** |
| 1 | 0x01 | attack | ignore |
| 2 | 0x02 | block_entity_tag_query | ignore |
| 3 | 0x03 | bundle_item_selected | ignore |
| 4 | 0x04 | change_difficulty | ignore |
| 5 | 0x05 | change_game_mode | ignore |
| 6 | 0x06 | chat_ack | parse, ignore |
| 7 | 0x07 | chat_command | **yes** |
| 8 | 0x08 | chat_command_signed | **yes** (treat as unsigned) |
| 9 | 0x09 | chat | **yes** |
| 10 | 0x0A | chat_session_update | parse, ignore |
| 11 | 0x0B | chunk_batch_received | **yes** |
| 12 | 0x0C | client_command | ignore (respawn later) |
| 13 | 0x0D | client_tick_end | **yes** (tick boundary) |
| 14 | 0x0E | client_information | **yes** (view distance) |
| 15 | 0x0F | command_suggestion | ignore |
| 16 | 0x10 | configuration_acknowledged | ignore in M1 |
| 17 | 0x11 | container_button_click | ignore |
| 18 | 0x12 | container_click | ignore |
| 19 | 0x13 | container_close | ignore |
| 20 | 0x14 | container_slot_state_changed | ignore |
| 21 | 0x15 | cookie_response | ignore |
| 22 | 0x16 | custom_payload | ignore (vanilla is a no-op too) |
| 23 | 0x17 | debug_subscription_request | ignore |
| 24 | 0x18 | edit_book | ignore |
| 25 | 0x19 | entity_tag_query | ignore |
| 26 | 0x1A | interact | ignore |
| 27 | 0x1B | jigsaw_generate | ignore |
| 28 | 0x1C | keep_alive | **yes** |
| 29 | 0x1D | lock_difficulty | ignore |
| 30 | 0x1E | move_player_pos | **yes** |
| 31 | 0x1F | move_player_pos_rot | **yes** |
| 32 | 0x20 | move_player_rot | **yes** |
| 33 | 0x21 | move_player_status_only | **yes** |
| 34 | 0x22 | move_vehicle | ignore |
| 35 | 0x23 | paddle_boat | ignore |
| 36 | 0x24 | pick_item_from_block | ignore |
| 37 | 0x25 | pick_item_from_entity | ignore |
| 38 | 0x26 | ping_request | opt (reply pong_response) |
| 39 | 0x27 | place_recipe | ignore |
| 40 | 0x28 | player_abilities | opt (flying flag) |
| 41 | 0x29 | player_action | ignore (no digging in M1) |
| 42 | 0x2A | player_command | opt (sprint state) |
| 43 | 0x2B | player_input | opt (sneak state) |
| 44 | 0x2C | player_loaded | **yes** |
| 45 | 0x2D | pong | ignore |
| 46 | 0x2E | punch | **yes** (swing broadcast) |
| 47 | 0x2F | recipe_book_change_settings | ignore |
| 48 | 0x30 | recipe_book_seen_recipe | ignore |
| 49 | 0x31 | rename_item | ignore |
| 50 | 0x32 | resource_pack | ignore |
| 51 | 0x33 | seen_advancements | ignore |
| 52 | 0x34 | select_trade | ignore |
| 53 | 0x35 | set_beacon | ignore |
| 54 | 0x36 | set_carried_item | **yes** |
| 55 | 0x37 | set_command_block | ignore |
| 56 | 0x38 | set_command_minecart | ignore |
| 57 | 0x39 | set_creative_mode_slot | ignore |
| 58 | 0x3A | set_game_rule | ignore |
| 59 | 0x3B | set_jigsaw_block | ignore |
| 60 | 0x3C | set_structure_block | ignore |
| 61 | 0x3D | set_test_block | ignore |
| 62 | 0x3E | sign_update | ignore |
| 63 | 0x3F | spectator_action | ignore |
| 64 | 0x40 | teleport_to_entity | ignore |
| 65 | 0x41 | test_instance_block_action | ignore |
| 66 | 0x42 | use_item_on | ignore |
| 67 | 0x43 | use_item | ignore |
| 68 | 0x44 | custom_click_action | ignore |

"ignore" means: frame-skip the body without parsing. Because packets are length-prefixed, an unknown or unhandled id costs nothing (see §20).

---

## 3. Configuration → play handoff

Source: `ServerConfigurationPacketListenerImpl.handleConfigurationFinished` (≈ line 163), `PrepareSpawnTask`.

The trigger is the client's serverbound `finish_configuration` (configuration phase), sent after our clientbound `finish_configuration`. Then:

1. The server finishes its join-world configuration task and switches the **outbound** protocol to play. From this point every clientbound packet uses the play ids above.
2. It re-checks the login. A duplicate profile, ban or full server ends in a `disconnect` (play id 32), which is then a play packet.
3. Spawn preparation (`PrepareSpawnTask`):
   - Load the saved player data. If there is none, take the overworld's respawn data via `PlayerSpawnFinder.findSpawn`.
   - Add a `PLAYER_SPAWN` chunk ticket of radius 3 around the spawn chunk and wait until those chunks are loaded.
   - Construct the player with the `ClientInformation` received during configuration. If none was received, use the defaults: `en_us`, view distance 2, FULL, colors on, model parts 0, right hand, no text filtering, allow listing false, particles ALL.
   - Call `PlayerList.placeNewPlayer`.

For M1: switch the codec state to play when the client acks configuration, then immediately emit the §4 sequence. The flat world is generated up front, so there is nothing to wait for.

---

## 4. Exact clientbound join order

Source: `PlayerList.placeNewPlayer` (≈ lines 148–224), `PlayerList.sendLevelInfo` (≈ 659), `PlayerList.sendPlayerPermissionLevel` (≈ 571), `ChunkMap` tracking. Vanilla suspends flushing for the whole block, so all of it leaves in one TCP burst. We should batch the writes similarly.

| # | packet | id | M1 | notes |
|---|---|---|---|---|
| 1 | `login` | 0x32 | **must** | §5 |
| 2 | `change_difficulty` | 0x0A | send | §6.1 |
| 3 | `player_abilities` | 0x41 | **must** | §6.2 |
| 4 | `set_held_slot` | 0x6B | send | §6.3 |
| 5 | `update_recipes` | 0x88 | send (minimal) | §6.4 |
| 6 | `entity_event` (op level, own entity) | 0x22 | send | §7 |
| 7 | `commands` | 0x10 | send | §8 |
| — | (stats marked dirty — nothing sent at join) | | | |
| 8 | `recipe_book_settings` | 0x4D | optional | §6.5 |
| 9 | `recipe_book_add` (replace=true) | 0x4B | optional | §6.5 |
| — | scoreboard packets (teams/objectives) | | skip | empty scoreboard sends nothing |
| 10 | `system_chat` "X joined the game" → **other** players only | 0x7C | send | §9.4. The joiner is not in the list yet, so the joiner does not receive it |
| 11 | `player_position` (teleport to spawn) | 0x49 | **must** | §10 |
| 12 | `server_data` (MOTD + favicon) | 0x58 | optional | §9.3. Sent if a status exists and the player wasn't transferred |
| 13 | `player_info_update` (all actions, every **existing** player) → joiner | 0x47 | **must** if others online | §9.1 |
| 14 | `player_info_update` (all actions, [joiner]) → **everyone incl. joiner** | 0x47 | **must** | the joiner must see itself in the tab list / get its own profile |
| 15 | `initialize_border` | 0x2C | send | §13 |
| 16 | `set_time` (full sync) | 0x73 | send | §12.2 |
| 17 | `set_default_spawn_position` | 0x63 | send | §12.1 |
| 18 | `game_event` 1/7/8 | 0x27 | only if raining | §11 |
| 19 | `game_event` 13 `level_chunks_load_start`, param 0.0 | 0x27 | **must** | the client waits for this before it starts accepting chunks for the loading screen (UNVERIFIED: client detail) |
| 20 | `ticking_state` (20.0, frozen=false) | 0x82 | send | §14 |
| 21 | `ticking_step` (0) | 0x83 | send | §14 |
| 22 | `set_chunk_cache_center` | 0x60 | **must** | §15. From `level.addNewPlayer` → chunk tracking |
| — | (boss bars, mob effects — none in M1) | | | |
| 23 | `post_effects` | 0x53 | send | always sent right after the active mob effects. Body: list<Identifier> of post-processing shader ids; M1 sends the empty list `00` |
| 24 | `container_set_content` (window 0) | 0x12 | send | always sent by `initInventoryMenu` (full sync of the player inventory menu): VarInt containerId 0, VarInt stateId, list<ItemStack> (46 slots for the player menu), carried ItemStack. Empty slots = VarInt count `00` each (UNVERIFIED: whether the client tolerates its absence — vanilla never omits it) |
| 25… | chunk batches: `chunk_batch_start`, N × `level_chunk_with_light`, `chunk_batch_finished` | 0x0C / 0x2E / 0x0B | **must** | §15.3, paced by `PlayerChunkSender` on subsequent ticks |
| later | `add_entity` + metadata for other players already in range, and the joiner to them | 0x01 | **must** | entity tracker, once the chunk is tracked by the viewer |
| tick | `set_health` / `set_experience` | 0x6A / 0x69 | optional | sent by `ServerPlayer.doTick` when the values differ from the last sent |

Not in the vanilla join: `set_chunk_cache_radius` and `set_simulation_distance`. The client takes both from `login` and only receives these packets when the server changes the distance at runtime.

---

## 5. CB `login` (0x32)

Source: `ClientboundLoginPacket.STREAM_CODEC`; built in `PlayerList.placeNewPlayer`.

| field | type | notes |
|---|---|---|
| playerId | INT | entity id of the joining player (not a VarInt) |
| hardcore | BOOL | |
| levels | collection<ResourceKey<Level>> | VarInt count + Identifier each. Vanilla sends every loaded dimension. M1: `["minecraft:overworld"]` (UNVERIFIED: the client accepts a list without the nether/end) |
| maxPlayers | VarInt | informational |
| chunkRadius | VarInt | **server** view distance |
| simulationDistance | VarInt | server simulation distance |
| reducedDebugInfo | BOOL | gamerule `reducedDebugInfo` |
| showDeathScreen | BOOL | `!immediateRespawn` gamerule |
| doLimitedCrafting | BOOL | gamerule |
| spawnInfo | CommonPlayerSpawnInfo | table below |
| onlineMode | BOOL | true when the server authenticates with Mojang |
| enforcesSecureChat | BOOL | `enforce-secure-profile`. **M1: false** (we do not do chat signing) |

### 5.1 CommonPlayerSpawnInfo

Source: `CommonPlayerSpawnInfo.STREAM_CODEC`, `ServerPlayer.createCommonSpawnInfo`. It is reused verbatim by `respawn` (0x54).

| field | type | notes |
|---|---|---|
| dimensionType | VarInt (holder) | index into the `minecraft:dimension_type` registry as sent. Sorted: overworld 0, overworld_caves 1, the_end 2, the_nether 3 |
| dimension | Identifier | `minecraft:overworld` |
| hashedSeed | LONG | first 8 bytes of SHA-256 of the world seed (`BiomeManager.obfuscateSeed`). Only used client-side for biome noise blending, so any value works. Exact value: Guava `sha256().hashLong(seed).asLong()` — the seed is hashed as 8 little-endian bytes and the result is the first 8 digest bytes read little-endian |
| gameType | VarInt (UBYTE range) | GameType id |
| previousGameType | OPTIONAL_VAR_INT | `00` = none, else id + 1 |
| isDebug | BOOL | debug world |
| isFlat | BOOL | **true** for M1. Changes client sky/void fog rendering |
| lastDeathLocation | optional(GlobalPos) | `00` = none |
| portalCooldown | VarInt | 0 |
| seaLevel | VarInt | flat preset: **-63** (`C1 FF FF FF 0F`) |

### 5.2 Example body (no packet id / length)

Overworld only, creative, view distance 10, sim distance 10, flat, entity id 1:

```
00 00 00 01                                 playerId = 1
00                                          hardcore = false
01 13 "minecraft:overworld"                 levels: 1 entry (19 bytes)
14                                          maxPlayers = 20
0A                                          chunkRadius = 10
0A                                          simulationDistance = 10
00                                          reducedDebugInfo
01                                          showDeathScreen
00                                          doLimitedCrafting
00                                          dimensionType = holder 0 (overworld)
13 "minecraft:overworld"                    dimension
00 00 00 00 00 00 00 00                     hashedSeed
01                                          gameType = creative
00                                          previousGameType = none
00                                          isDebug
01                                          isFlat
00                                          lastDeath = none
00                                          portalCooldown
C1 FF FF FF 0F                              seaLevel = -63
00                                          onlineMode (offline-mode server)
00                                          enforcesSecureChat
```

---

## 6. Post-login state packets

### 6.1 CB `change_difficulty` (0x0A)

Source: `ClientboundChangeDifficultyPacket.STREAM_CODEC`.

| field | type | notes |
|---|---|---|
| difficulty | VarInt (idMapper) | Difficulty id |
| locked | BOOL | difficulty lock |

**Need:** low. The client shows the difficulty in the menu. Without it, the client keeps its default (UNVERIFIED: the default value). Cheap to send, so send it: `02 00` (normal, unlocked).

### 6.2 CB `player_abilities` (0x41)

Source: `ClientboundPlayerAbilitiesPacket.write`.

| field | type | notes |
|---|---|---|
| flags | BYTE | 0x01 invulnerable, 0x02 flying, 0x04 mayfly (can fly), 0x08 instabuild (creative) |
| flyingSpeed | FLOAT | default 0.05 (`3D 4C CC CD`) |
| walkingSpeed | FLOAT | default 0.1 (`3D CC CC CD`); feeds the FOV calculation |

**Need:** required. It decides whether the client may fly and its FOV/speed baseline.

- Survival: `00 3D4CCCCD 3DCCCCCD`.
- Creative: flags `0D` (invulnerable | mayfly | instabuild).

### 6.3 CB `set_held_slot` (0x6B)

| field | type | notes |
|---|---|---|
| slot | VarInt | hotbar slot 0..8 |

Source: `ClientboundSetHeldSlotPacket.STREAM_CODEC`.

**Need:** recommended. It keeps the client and server hotbar index in sync. Send `00`.

### 6.4 CB `update_recipes` (0x88)

Source: `ClientboundUpdateRecipesPacket.STREAM_CODEC`.

| field | type | notes |
|---|---|---|
| itemSets | map<ResourceKey<RecipePropertySet>, RecipePropertySet> | VarInt count. Key = Identifier. Value = list of VarInt item ids (holder set of `minecraft:item`) |
| stonecutterRecipes | SelectableRecipe.SingleInputSet | VarInt count of (Ingredient, SlotDisplay) entries |

Vanilla keys: `smithing_base`, `smithing_template`, `smithing_addition`, `furnace_input`, `blast_furnace_input`, `smoker_input`, `campfire_input`, `brewing_input`, `brewing_reagent` (all `minecraft:`).

**Need:** send the minimal body `00 00` (no property sets, no stonecutter recipes). These sets drive which items are accepted in furnace/smithing/brewing slots on the client. M1 has no containers.

UNVERIFIED: whether the client tolerates missing keys when a furnace UI is later opened. If it does not, send the nine keys with empty lists.

### 6.5 CB `recipe_book_settings` (0x4D) / `recipe_book_add` (0x4B)

`recipe_book_settings` source: `RecipeBookSettings.STREAM_CODEC`. Four `TypeSettings` in order crafting, furnace, blast_furnace, smoker. Each is (BOOL open, BOOL filtering), so 8 BOOLs in total:

| field | type |
|---|---|
| crafting.open | BOOL |
| crafting.filtering | BOOL |
| furnace.open | BOOL |
| furnace.filtering | BOOL |
| blastFurnace.open | BOOL |
| blastFurnace.filtering | BOOL |
| smoker.open | BOOL |
| smoker.filtering | BOOL |

Minimal: `00 00 00 00 00 00 00 00`.

`recipe_book_add` source: `ClientboundRecipeBookAddPacket.STREAM_CODEC`.

| field | type | notes |
|---|---|---|
| entries | list<Entry> | Entry = RecipeDisplayEntry + BYTE flags (notification / highlight) |
| replace | BOOL | true at join = clear the client book first |

Minimal: `00 01` (no entries, replace = true).

**Need:** optional for M1. Sending the minimal forms costs 10 bytes and keeps the client's recipe book in a defined empty state. Recommended.

---

## 7. CB `entity_event` (0x22) — operator level

Source: `ClientboundEntityEventPacket.write`, `PlayerList.sendPlayerPermissionLevel`.

| field | type | notes |
|---|---|---|
| entityId | INT | **INT, not VarInt** |
| eventId | BYTE | |

At join (and whenever the op level changes) vanilla sends an event to the player's **own** entity id, right before `commands`:

| eventId | meaning |
|---|---|
| 24 | permission level 0 (ALL / none) |
| 25 | level 1 (MODERATORS) |
| 26 | level 2 (GAMEMASTERS) |
| 27 | level 3 (ADMINS) |
| 28 | level 4 (OWNERS) |

The client uses it to enable F3+F4 / F3+N and to decide which commands it suggests (UNVERIFIED: client details). M1: send `24` for normal players, e.g. `00 00 00 01 18`.

---

## 8. CB `commands` (0x10)

Source: `ClientboundCommandsPacket` (Entry codec, node stubs), `Commands.isRestricted` (≈ 187), `reports/registries.json` → `minecraft:command_argument_type`.

### 8.1 Body

| field | type | notes |
|---|---|---|
| nodes | list<Entry> | VarInt count, then nodes in index order |
| rootIndex | VarInt | index of the root node in `nodes` |

### 8.2 Entry

| field | type | notes |
|---|---|---|
| flags | BYTE | see below |
| children | VarInt array | VarInt count + VarInt node indices |
| redirect | VarInt | **only if** flags & 0x08 |
| stub | depends on type | root: nothing. literal: String name. argument: String name + VarInt parser id + parser properties + (Identifier suggestion provider **only if** flags & 0x10) |

Flags:

| bit | meaning |
|---|---|
| `flags & 0x03` | node type: 0 root, 1 literal, 2 argument |
| 0x04 | executable (has a command at this node) |
| 0x08 | has redirect |
| 0x10 | has custom suggestions (argument only) |
| 0x20 | restricted: the node's requirement fails for a source with no permissions. The client uses it to grey out / reject commands in some contexts (UNVERIFIED: exact client use) |

Parser ids are the index in the `minecraft:command_argument_type` registry. Useful ones:

| id | parser | properties |
|---|---|---|
| 0 | brigadier:bool | none |
| 3 | brigadier:integer | BYTE flags (0x01 has min, 0x02 has max), then INT min if 0x01, INT max if 0x02 |
| 5 | brigadier:string | VarInt mode: 0 single word, 1 quotable phrase, 2 greedy phrase |
| 6 | minecraft:entity | BYTE flags: 0x01 single, 0x02 players only |
| 7 | minecraft:game_profile | none |
| 8 | minecraft:block_pos | none |
| 10 | minecraft:vec3 | none |
| 20 | minecraft:message | none |

Look up any other parser in `registries.json` at implementation time and re-derive its properties from its `ArgumentTypeInfo` serializer.

### 8.3 Minimal tree example

Tree: `/help` and `/msg <message…>`.

| idx | node | flags | children |
|---|---|---|---|
| 0 | root | 0x00 | [1, 2] |
| 1 | literal `help` | 0x05 (literal \| executable) | [] |
| 2 | literal `msg` | 0x01 | [3] |
| 3 | argument `message`, parser 20 | 0x06 (argument \| executable) | [] |

```
04                                  4 nodes
00 02 01 02                         #0 root, children [1,2]
05 00 04 68 65 6C 70                #1 literal "help", exec
01 01 03 03 6D 73 67                #2 literal "msg", children [3]
06 00 07 6D 65 73 73 61 67 65 14    #3 argument "message", parser 20 (minecraft:message), exec
00                                  root index = 0
```

UNVERIFIED: how strictly the client validates the graph (cycles, dangling indices). Always emit a well-formed tree.

The client sends typed commands back as `chat_command` (§17.7). Brigadier parsing on our side is our own business.

---

## 9. Tab list, server data, system chat

### 9.1 CB `player_info_update` (0x47)

Source: `ClientboundPlayerInfoUpdatePacket` (action enum + entry writer).

| field | type | notes |
|---|---|---|
| actions | enumSet(Action) | 8 actions, so exactly **1 byte** |
| entries | list<Entry> | VarInt count |

Each Entry is UUID profileId, followed by, for **each set action in ordinal order**:

| bit | action | payload |
|---|---|---|
| 0 (0x01) | ADD_PLAYER | stringUtf8(16) name; properties: VarInt count (≤ 16) of (String name ≤ 64, String value ≤ 32767, optional String signature ≤ 1024) |
| 1 (0x02) | INITIALIZE_CHAT | nullable(chat session: UUID sessionId, LONG expiresAt, byteArray publicKey ≤ 512, byteArray keySignature ≤ 4096). **M1: `00` (absent)** |
| 2 (0x04) | UPDATE_GAME_MODE | VarInt GameType id |
| 3 (0x08) | UPDATE_LISTED | BOOL (true = show in tab) |
| 4 (0x10) | UPDATE_LATENCY | VarInt ms |
| 5 (0x20) | UPDATE_DISPLAY_NAME | nullable(Component) |
| 6 (0x40) | UPDATE_LIST_ORDER | VarInt (higher first) |
| 7 (0x80) | UPDATE_HAT | BOOL (show hat layer) |

`byteArray` = VarInt length + bytes. The join packet (`createPlayerInitializing`) sets **all eight bits → `FF`**. The properties carry the `textures` value/signature from the configured GameProfile. An offline server sends 0 properties, and the client shows a default skin.

Vanilla also broadcasts UPDATE_LATENCY (`10`) for all players every 600 ticks.

Example of a joiner with no skin, creative, latency 0:

```
FF 01 <uuid 16 bytes> 05 "Steve" 00   00   01   01   00   00   00   01
     ^count           name   props chat mode listed ping dispname order hat
```

### 9.2 CB `player_info_remove` (0x46)

| field | type | notes |
|---|---|---|
| profileIds | list<UUID> | broadcast to all when a player leaves (`PlayerList.remove`) |

### 9.3 CB `server_data` (0x58)

| field | type | notes |
|---|---|---|
| motd | Component | context-free trusted codec (the same NBT encoding) |
| iconBytes | optional(byteArray) | PNG bytes |

Optional for M1.

### 9.4 CB `system_chat` (0x7C)

| field | type | notes |
|---|---|---|
| content | Component | |
| overlay | BOOL | true = action bar, false = chat |

Join message:

- Vanilla sends translatable `multiplayer.player.joined` with the display name as the argument, styled YELLOW, overlay = false.
- It uses `multiplayer.player.joined.renamed` (args: new name, old name) if the name changed.
- It goes to the players **already** online.

Leave message: `multiplayer.player.left`, YELLOW, broadcast from `ServerGamePacketListenerImpl.onDisconnect` (≈ 1535) before `PlayerList.remove`. Then `remove_entities` and `player_info_remove` follow.

The translatable Component in NBT is a compound `{translate: "multiplayer.player.joined", with: [<name component>], color: "yellow"}`. Exact NBT shapes are out of scope here (see 02 / UNVERIFIED).

M1 chat strategy: re-broadcast incoming `chat` as `system_chat` with text `<name> message`. This avoids `player_chat` and the signing machinery entirely.

---

## 10. CB `player_position` (0x49) and the teleport-confirm flow

Source: `ClientboundPlayerPositionPacket.STREAM_CODEC`, `PositionMoveRotation.STREAM_CODEC`, `Relative`, `ServerGamePacketListenerImpl.teleport` / `handleAcceptTeleportPacket` (≈ 555) / `updateAwaitingTeleport` (≈ 1285).

| field | type | notes |
|---|---|---|
| teleportId | VarInt | |
| position | Vec3 (3 DOUBLE) | |
| deltaMovement | Vec3 (3 DOUBLE) | velocity; 0,0,0 at join |
| yRot | FLOAT | yaw |
| xRot | FLOAT | pitch |
| relatives | INT | bit mask; set bit = the field is relative to the current value |

Relative bits:

| bit | field |
|---|---|
| 0 | X |
| 1 | Y |
| 2 | Z |
| 3 | Y_ROT |
| 4 | X_ROT |
| 5 | DELTA_X |
| 6 | DELTA_Y |
| 7 | DELTA_Z |
| 8 | ROTATE_DELTA |

Join uses mask 0 (all absolute).

Server state machine (per connection):

```
teleport(pos, rot):
    awaitingTeleportTime = tickCount
    awaitingTeleport += 1; if it reached i32::MAX wrap to 0   // pre-increment => first id is 1
    awaitingPositionFromClient = Some(pos)
    send player_position(awaitingTeleport, pos, delta, rot, relatives)

on accept_teleportation(id):
    if id != awaitingTeleport: ignore
    if awaitingPositionFromClient is None or packet values invalid: disconnect "multiplayer.disconnect.invalid_player_movement"
    else: snap player to awaitingPositionFromClient, set lastGood = it,
          clear awaitingPositionFromClient, treat as position update with onGround=false

each tick / each movement packet while awaiting:
    if tickCount - awaitingTeleportTime > 20: awaitingTeleportTime = tickCount; resend same teleport
    movement packets while awaiting: only rotation is applied; position is ignored
```

While a teleport is pending, the client's position packets are not trusted. That is the anti-desync mechanism. The client replies with `accept_teleportation` and then normally sends `move_player_pos_rot` with the same position.

---

## 11. CB `game_event` (0x27)

Source: `ClientboundGameEventPacket` (Type table + write).

| field | type |
|---|---|
| event | UBYTE |
| param | FLOAT |

| id | name | param |
|---|---|---|
| 0 | no_respawn_block_available | — |
| 1 | start_raining | — |
| 2 | stop_raining | — |
| 3 | change_game_mode | GameType id as float |
| 4 | win_game | 0 = credits seen / 1 = show credits |
| 5 | demo_event | demo param |
| 6 | play_arrow_hit_sound | — |
| 7 | rain_level_change | 0..1 |
| 8 | thunder_level_change | 0..1 |
| 9 | puffer_fish_sting | — |
| 10 | guardian_elder_effect | — |
| 11 | immediate_respawn | 0/1 |
| 12 | limited_crafting | 0/1 |
| 13 | level_chunks_load_start | 0 |

M1 sends **only event 13** at join: `0D 00 00 00 00`. If weather exists: 1, then 7, then 8 (`sendLevelInfo`, only when raining).

---

## 12. Spawn position and time

### 12.1 CB `set_default_spawn_position` (0x63)

Source: `ClientboundSetDefaultSpawnPositionPacket`, `LevelData.RespawnData` codec.

| field | type | notes |
|---|---|---|
| dimension | Identifier | GlobalPos part 1 |
| pos | LONG (packed BlockPos) | GlobalPos part 2 |
| yaw | FLOAT | |
| pitch | FLOAT | |

It drives the compass target and the respawn screen.

Flat-world example (0, -60, 0) in the overworld:

```
13 "minecraft:overworld" | pos long | 00000000 | 00000000
```

`pos` packs to `(0<<38)|(0<<12)|(-60 & 0xFFF)` = `0x0000000000000FC4`.

### 12.2 CB `set_time` (0x73) and world clocks

Source: `ClientboundSetTimePacket.STREAM_CODEC`, `ServerClockManager.createFullSyncPacket` (≈ 128), `packNetworkState` (≈ 201).

| field | type | notes |
|---|---|---|
| gameTime | LONG | total world ticks (not the day time) |
| clocks | map<holder world_clock, ClockNetworkState> | VarInt count; key = VarInt index into `minecraft:world_clock` (sorted: overworld 0, the_end 1) |

ClockNetworkState:

| field | type | notes |
|---|---|---|
| totalTicks | VarLong | clock's whole-tick value (day time lives here) |
| partialTick | FLOAT | fractional accumulator |
| rate | FLOAT | ticks advanced per game tick. **Sent as 0** when the clock is paused or gamerule `advance_time` is false |

Server clock tick: `partial += rate`, then move the integer part into `totalTicks`. The default rate is 1.0.

Sending rules:

- **Join:** a full sync containing every clock.
- **Every 20 ticks:** vanilla broadcasts `set_time` with only gameTime and an **empty map** (`00`). The client extrapolates the clocks itself from `rate`.

M1 join body, day time 6000 (noon), clock running:

```
<gameTime LONG> 01   00   F0 2E   00 00 00 00   3F 80 00 00
                cnt  key  6000    partial 0.0   rate 1.0
```

6000 = `F0 2E` as VarLong.

UNVERIFIED: whether the client breaks if the overworld clock entry is missing, and whether `world_clock` / `timeline` must have been sent in configuration (they are synced registries #28/#29, see 02 §7).

---

## 13. CB `initialize_border` (0x2C)

Source: `ClientboundInitializeBorderPacket.write`.

| field | type | default |
|---|---|---|
| centerX | DOUBLE | 0.0 |
| centerZ | DOUBLE | 0.0 |
| oldSize | DOUBLE | 59999968.0 (`41 8C 9C 37 00 00 00 00`) |
| newSize | DOUBLE | 59999968.0 |
| lerpTime | VarLong | 0 (remaining lerp **ticks**, decremented once per tick; not ms) |
| absoluteMaxSize | VarInt | 29999984 |
| warningBlocks | VarInt | 5 |
| warningTime | VarInt | 300 |

**Need:** send it with these defaults.

UNVERIFIED: the client's default border without this packet. It may be the same, but do not rely on it.

---

## 14. CB `ticking_state` (0x82) / `ticking_step` (0x83)

Source: `TickRateManager` → `ServerTickRateManager.updateJoiningPlayer`.

| packet | field | type | value |
|---|---|---|---|
| ticking_state | tickRate | FLOAT | 20.0 (`41 A0 00 00`) |
| ticking_state | isFrozen | BOOL | false |
| ticking_step | tickSteps | VarInt | 0 |

Send both at join. The client's interpolation assumes the tick rate.

---

## 15. Chunk view: center, radius, simulation distance, batching

Packets:

| packet | fields | notes |
|---|---|---|
| CB set_chunk_cache_center (0x60) | VarInt chunkX, VarInt chunkZ | |
| CB set_chunk_cache_radius (0x61) | VarInt radius | runtime change of the server view distance only |
| CB set_simulation_distance (0x71) | VarInt distance | runtime change only |
| CB chunk_batch_start (0x0C) | — | empty body |
| CB chunk_batch_finished (0x0B) | VarInt batchSize | number of chunk packets in the batch |
| CB forget_level_chunk (0x26) | LONG ChunkPos packed | unload on the client |
| SB chunk_batch_received (0x0B) | FLOAT desiredChunksPerTick | client's requested rate |

### 15.1 Effective view distance

Source: `ChunkMap` (≈ 826).

`playerViewDistance = clamp(client_information.viewDistance, 2, serverViewDistance)`. The client value is the BYTE in `client_information`, sent during configuration and possibly again in play.

### 15.2 Which chunks the player tracks

Source: `ChunkTrackingView`, `ChunkMap.updateChunkTracking` (≈ 1112), `applyChunkTrackingView`.

The view is a "cylinder" around the center chunk. A chunk `(x, z)` is in the **tracked set** iff:

```
dx = max(0, |x - cx| - 2);  dz = max(0, |z - cz| - 2)
dx*dx + dz*dz < vd*vd
```

The `- 2` buffer comes from `contains()` being called with `includeNeighbors = true` (buffer 2). `isInViewDistance` (used for entity visibility) uses buffer 1 instead.

- Iteration bounds: the square `cx ± (vd + 1)`, `cz ± (vd + 1)`.
- On movement (checked on join and every ChunkMap tick):
  - If the old and new squares intersect, iterate the union square: chunks only in the old set are dropped, chunks only in the new set are queued.
  - Otherwise every old chunk is dropped and every new chunk is queued.
- `set_chunk_cache_center` is sent **only when the center chunk changed**. At join it is always sent, because there is no previous view.
- Dropping a chunk:
  - If it is still pending (never sent), simply remove it from the queue.
  - Otherwise send `forget_level_chunk`, but only while the player is alive.

A chunk counts as tracked by a player only when it is in the set **and** has actually been sent (not pending). Entities in that chunk only become visible after that.

### 15.3 PlayerChunkSender (rate control)

Source: `PlayerChunkSender` (server/network).

```
state per player:
    pending: set of ChunkPos waiting to be sent
    desiredChunksPerTick: f32 = 9.0
    batchQuota: f32 = 0.0
    unacknowledgedBatches: i32 = 0
    maxUnacknowledgedBatches: i32 = 1        // only one batch in flight until the first ack

every server tick:
    if unacknowledgedBatches < maxUnacknowledgedBatches:
        batchQuota = min(batchQuota + desiredChunksPerTick, max(1.0, desiredChunksPerTick))
        if batchQuota >= 1.0:
            take up to floor(batchQuota) pending chunks, nearest to the player first, that are loaded/ready
            if any:
                unacknowledgedBatches += 1
                send chunk_batch_start
                for each: send level_chunk_with_light (+ any chunk-attached data)
                send chunk_batch_finished(count)
                batchQuota -= count

on SB chunk_batch_received(f):
    unacknowledgedBatches = max(0, unacknowledgedBatches - 1)
    desiredChunksPerTick = if f is NaN { 0.01 } else { clamp(f, 0.01, 64.0) }
    if unacknowledgedBatches == 0: batchQuota = 1.0
    maxUnacknowledgedBatches = 10
```

The first batch is therefore up to 9 chunks on the first tick after join (quota = min(0 + 9, max(1, 9)) = 9). The server then waits for the client's ack before sending more. After the first ack, the client's measured rate drives the pacing, with up to 10 batches in flight.

Nearest first: sort by squared chunk distance to the player's chunk.

UNVERIFIED: how the client computes `desiredChunksPerTick` (it measures how fast it decodes batches).

---

## 16. Keep-alive

Source: `ServerCommonPacketListenerImpl.keepConnectionAlive` and `handleKeepAlive` (≈ 81).

| packet | field | type |
|---|---|---|
| CB keep_alive (0x2D) | id | LONG |
| SB keep_alive (0x1C) | id | LONG |

```
every tick:
    now = monotonic millis
    if now - lastKeepAliveSent >= 15000:
        if keepAlivePending: disconnect("disconnect.timeout")
        else: keepAlivePending = true; lastKeepAliveSent = now; challenge = now; send keep_alive(challenge)

on SB keep_alive(id):
    if keepAlivePending and id == challenge:
        rtt = now - lastKeepAliveSent
        latency = (latency * 3 + rtt) / 4
        keepAlivePending = false
    else:
        disconnect("disconnect.timeout")
```

- Effective timeout: a client that does not answer is kicked at the next 15 s mark, so 15–30 s after the challenge.
- The singleplayer owner is exempt (not relevant to us).
- The latency feeds `UPDATE_LATENCY` in `player_info_update`.

`ping_request` (SB 0x26, LONG) is answered immediately with `pong_response` (CB 0x3F, same LONG). It is used by the client's debug ping display.

---

## 17. Serverbound packets used by M1

### 17.1 Client-loaded gate

Source: `ServerGamePacketListenerImpl` (≈ 294, 581, 2298), `ServerPlayer` (≈ 618).

```
on play start (and after respawn): clientLoadedTimeoutTimer = 60 ticks
every player tick: clientLoadedTimeoutTimer -= 1 (if > 0)
on SB player_loaded (0x2C, empty): clientLoadedTimeoutTimer = 0
hasClientLoaded = !waitingForRespawn && clientLoadedTimeoutTimer <= 0
```

So the player counts as loaded once `player_loaded` arrives, or 60 ticks (3 s) after join regardless.

- **Gated** handlers (ignored until loaded): movement packets, `player_action`, `player_command`, and most of `player_input`.
- **Not gated:** `punch`, chat, keep_alive.

### 17.2 Movement — SB move_player_* (0x1E–0x21)

Source: `ServerboundMovePlayerPacket` and its four subclasses.

| packet | fields |
|---|---|
| move_player_pos (0x1E) | DOUBLE x, DOUBLE y (feet), DOUBLE z, UBYTE flags |
| move_player_pos_rot (0x1F) | DOUBLE x, DOUBLE y, DOUBLE z, FLOAT yRot, FLOAT xRot, UBYTE flags |
| move_player_rot (0x20) | FLOAT yRot, FLOAT xRot, UBYTE flags |
| move_player_status_only (0x21) | UBYTE flags |

Flags: 0x01 onGround, 0x02 horizontalCollision.

Server handling (`handleMovePlayer` ≈ 1080, `handlePlayerPositionChange`, `containsInvalidValues` ≈ 443, `shouldCheckPlayerMovement` ≈ 1246). Validation and teleport handling:

- Any x/y/z is NaN, or a rotation is non-finite → disconnect `multiplayer.disconnect.invalid_player_movement`. Coordinates are clamped to ±3.0E7 horizontally and ±2.0E7 vertically.
- A second position-bearing packet in the same client tick (between two `client_tick_end`) → disconnect (same reason).
- On the server's first tick for this connection (`tickCount == 0`), the position is reset to the server's.
- If a teleport is awaited, apply the rotation only. See §10.

Movement checks:

- If more than 5 packets arrived since the last tick, the "packets" multiplier is clamped to 1.
- **Moved too quickly:** `distSq - velocitySq > (fallFlying ? 300 : 100) * packets` → teleport back.
- **Moved wrongly:** after the server simulates the move, if the error² is > 0.0625, teleport back. This is skipped in creative/spectator, while sleeping and during the post-teleport grace.
- Checks are skipped entirely when gamerule `player_movement_check` is false; elytra flight is also controlled by `elytra_movement_check`.
- **Flying kick:** after 80 consecutive ticks floating in the air without mayfly or server allow-flight → disconnect `multiplayer.disconnect.flying`. The threshold is `ceil(80 * max(0.08 / gravity, 1))` = 80 at default gravity.

**M1 recommendation:** accept the client position after the NaN/range checks. Skip the physics re-simulation (no "moved wrongly") and keep only the "moved too quickly" and teleport-pending logic. Then broadcast the move to viewers as `move_entity_pos` / `pos_rot` / `rot` (delta encoding in doc 05), plus `rotate_head` on yaw change.

### 17.3 SB client_tick_end (0x0D)

Empty body. It marks the end of a client tick; the server resets its per-tick flags here, such as "already received a position this tick" (`handleClientTickEnd` ≈ 2264).

### 17.4 SB player_loaded (0x2C)

Empty body. See §17.1.

### 17.5 SB player_input (0x2B)

| field | type | notes |
|---|---|---|
| flags | UBYTE | 0x01 forward, 0x02 backward, 0x04 left, 0x08 right, 0x10 jump, 0x20 shift, 0x40 sprint |

Handling (`handlePlayerInput` ≈ 434): the last input is always stored. If loaded, the idle timer is reset and the sneaking pose is set from the shift bit. M1: use the shift bit for the sneaking pose in entity metadata (optional).

### 17.6 SB player_command (0x2A)

| field | type | notes |
|---|---|---|
| entityId | VarInt | own id |
| action | VarInt | 0 STOP_SLEEPING, 1 START_SPRINTING, 2 STOP_SPRINTING, 3 START_RIDING_JUMP, 4 STOP_RIDING_JUMP, 5 OPEN_INVENTORY, 6 START_FALL_FLYING |
| data | VarInt | jump boost for riding; else 0 |

This handler is gated (§17.1). Sneaking is **not** here any more; it comes from `player_input`.

### 17.7 Chat — SB chat (0x09), chat_command (0x07), chat_command_signed (0x08), chat_ack (0x06), chat_session_update (0x0A)

`chat`:

| field | type | notes |
|---|---|---|
| message | stringUtf8(256) | |
| timeStamp | LONG | epoch millis |
| salt | LONG | |
| signature | optional(256 raw bytes) | BOOL + exactly 256 bytes, no length prefix |
| lastSeen | LastSeenMessages.Update | VarInt offset, fixedBitSet(20) = 3 bytes, BYTE checksum (0 = don't check) |

`chat_command`:

| field | type |
|---|---|
| command | String (no leading `/`) |

`chat_command_signed`:

| field | type | notes |
|---|---|---|
| command | String | |
| timeStamp | LONG | |
| salt | LONG | |
| argumentSignatures | list (≤ 8) of (String name ≤ 16, 256-byte signature) | |
| lastSeen | LastSeenMessages.Update | |

`chat_ack`:

| field | type |
|---|---|
| offset | VarInt |

`chat_session_update`:

| field | type |
|---|---|
| sessionId | UUID |
| expiresAt | LONG |
| publicKey | byteArray ≤ 512 |
| keySignature | byteArray ≤ 4096 |

M1 policy:

- Read `message` / `command` and parse the rest only to stay framed (or ignore it via the length).
- Never validate signatures.
- Respond with `system_chat`.
- `enforcesSecureChat=false` in `login` keeps the client from warning.

UNVERIFIED: the client still sends a `chat_session_update` if it has a Mojang key; ignoring it is safe server-side.

### 17.8 SB set_carried_item (0x36)

| field | type | notes |
|---|---|---|
| slot | SHORT | 0..8. Out of range → vanilla logs and ignores (`handleSetCarriedItem` ≈ 1550) |

### 17.9 SB punch (0x2E) — formerly "swing"

Empty body. `handlePunch` (≈ 1772) runs whether or not the client has loaded (§17.1): it swings the main hand with the held item's swing animation, broadcast to trackers **excluding self**, as CB `swing_animation`:

| field | type | notes |
|---|---|---|
| entityId | VarInt | |
| hand | VarInt | 0 main, 1 off |
| type | VarInt | SwingAnimationType: 0 NONE, 1 WHACK, 2 STAB |
| duration | VarInt | ticks; item default is (WHACK, 6) |

Empty hand / plain item: `type=1, duration=6`.

CB `animate` (0x02: VarInt entityId, UBYTE action — 0 WAKE_UP, 1 CRITICAL_HIT, 2 MAGIC_CRITICAL_HIT) is **not** used for arm swings in 26.3.

### 17.10 SB client_information (0x0E) in play

| field | type | notes |
|---|---|---|
| language | stringUtf8(16) | |
| viewDistance | BYTE | |
| chatVisibility | VarInt | |
| chatColors | BOOL | |
| modelCustomisation | UBYTE | skin layer bits → entity metadata |
| mainHand | VarInt | HumanoidArm |
| textFilteringEnabled | BOOL | |
| allowsListing | BOOL | |
| particleStatus | VarInt | |

The layout is identical to the configuration-phase packet. In play, `handleClientInformation` (≈ 2147) calls `updateOptions`; a changed view distance re-runs the chunk tracking on the next ChunkMap tick. M1: update the stored view distance and recompute the chunk view.

### 17.11 SB accept_teleportation (0x00)

| field | type | notes |
|---|---|---|
| teleportId | VarInt | |
| x | DOUBLE | |
| y | DOUBLE | |
| z | DOUBLE | |
| yRot | FLOAT | |
| xRot | FLOAT | |

See §10.

Verified against the 26.3 serverbound codec: VarInt id, then 3 DOUBLE and 2 FLOAT. Older versions sent only the VarInt; that layout is stale. The server rejects a non-finite or out-of-range position (`multiplayer.disconnect.invalid_player_movement`) before snapping to the teleport target.

### 17.12 SB player_abilities (0x28)

| field | type | notes |
|---|---|---|
| flags | BYTE | only 0x02 (flying) is read; accepted only if the server granted mayfly |

### 17.13 Other kicks to know about

- **Idle kick:** if `player-idle-timeout` (minutes) is greater than 0 and the player has not acted for that long → `multiplayer.disconnect.idling`. M1: disabled.
- **Too many packets / decode failures:** these are network-layer kicks; see doc 01.

---

## 18. Arm swing and animations summary

| situation | client sends | server broadcasts to trackers |
|---|---|---|
| left-click air / attack swing | SB punch (0x2E) | CB swing_animation (0x7B) |
| crit / magic crit particle | — | CB animate (0x02) action 1/2 |
| wake up | — | CB animate action 0 |

---

## 19. CB `disconnect` (0x20)

| field | type | notes |
|---|---|---|
| reason | Component | context-free trusted codec, anonymous NBT; a plain string tag is fine |

Write it, flush, then close the socket. Translatable keys used by vanilla in play:

- `disconnect.timeout`
- `multiplayer.disconnect.invalid_player_movement`
- `multiplayer.disconnect.flying`
- `multiplayer.disconnect.idling`
- `multiplayer.disconnect.duplicate_login`

---

## 20. Serverbound packets safe to ignore in M1

Everything that the §2.2 table marks "ignore". Because each packet is length-framed, the reader just skips `length - idLen` bytes. Notes on specific cases:

- `custom_payload` (0x16): vanilla itself does nothing with it in play (`handleCustomPayload` ≈ 2260). Brand info arrived in configuration.
- `chat_ack`, `chat_session_update`: only needed for signed chat.
- `player_action` (0x29): digging/dropping/swap-hands. With no block breaking in M1 the client still predicts the break locally. **Caveat:** in creative mode the client removes the block locally, and without a `block_changed_ack` / `block_update` the world desyncs until the chunk is resent. Acceptable for M1, or force survival/adventure (UNVERIFIED: the exact client prediction rules).
- `use_item_on`, `use_item`: same desync caveat for block placement.
- `container_*`, `set_creative_mode_slot`: inventory changes stay client-side only.
- `pong` (0x2D): the reply to CB `ping` (which we never send).
- `configuration_acknowledged` (0x10): only after we send `start_configuration`, which M1 never does.

Do **not** ignore: keep_alive, accept_teleportation, movement, client_tick_end, chunk_batch_received, player_loaded, chat/chat_command(_signed), client_information.

---

## 21. Milestone 1 checklist and Rust sketch

The join emits, in order:

```rust
// One function, one buffer, one flush: mirrors vanilla's suspendFlushing block.
fn send_join(conn: &mut Conn, me: &Player, world: &World, others: &[Player]) -> io::Result<()> {
    conn.send(Login { player_id: me.eid, levels: vec!["minecraft:overworld".into()],
        view_distance: world.vd, sim_distance: world.sd, show_death_screen: true,
        spawn: SpawnInfo { dim_type: 0, dim: "minecraft:overworld".into(), hashed_seed: 0,
            game_type: me.mode, prev_game_type: None, is_flat: true, sea_level: -63, ..Default::default() },
        enforces_secure_chat: false, ..Default::default() })?;
    conn.send(ChangeDifficulty { difficulty: 2, locked: false })?;
    conn.send(PlayerAbilities::for_mode(me.mode))?;
    conn.send(SetHeldSlot(0))?;
    conn.send_raw(0x88, &[0x00, 0x00])?;                         // update_recipes, empty
    conn.send(EntityEvent { eid: me.eid, event: 24 })?;           // op level 0
    conn.send(Commands::minimal())?;
    conn.send_raw(0x4D, &[0; 8])?;                                // recipe_book_settings
    conn.send_raw(0x4B, &[0x00, 0x01])?;                          // recipe_book_add, replace
    conn.send(me.teleport_to_spawn())?;                           // player_position, id 1
    conn.send(PlayerInfoUpdate::all_actions(others))?;
    broadcast_all(PlayerInfoUpdate::all_actions(&[me.clone()]));  // includes conn
    broadcast_others(SystemChat::yellow(format!("{} joined the game", me.name)));
    conn.send(InitializeBorder::default())?;
    conn.send(SetTime::full(world.game_time, world.day_time))?;
    conn.send(SetDefaultSpawnPosition::new(world.spawn))?;
    conn.send(GameEvent { id: 13, param: 0.0 })?;
    conn.send(TickingState { rate: 20.0, frozen: false })?;
    conn.send(TickingStep(0))?;
    conn.send(SetChunkCacheCenter::of(me.chunk()))?;
    conn.send_raw(0x53, &[0x00])?;                                // post_effects, empty list
    conn.send(ContainerSetContent::empty_player_menu(state_id))?; // window 0, 46 empty slots
    conn.flush()                                                  // chunks follow via PlayerChunkSender
}
```

The join message is sent as a literal string here; vanilla's exact form is the translatable `multiplayer.player.joined`. The send order differs slightly from §4 so that the tab entries go out first; see the UNVERIFIED list.

Per-tick loop per player:

1. Process inbound packets.
2. Keep-alive (§16).
3. Teleport resend (§10).
4. Chunk tracking diff (§15.2) and `PlayerChunkSender` tick (§15.3).
5. Entity tracker: `add_entity` / move / `remove_entities` for other players.
6. Every 20 ticks, `set_time` with an empty map.

Headless test client — the minimal correct client behaviour:

1. On `player_position`, reply `accept_teleportation`, then `move_player_pos_rot`.
2. On `chunk_batch_finished`, reply `chunk_batch_received(9.0)`.
3. On `keep_alive`, echo it.
4. After the first chunks, send `player_loaded`.
5. Send `client_tick_end` every 50 ms.

---

## 22. UNVERIFIED items

1. **Client tolerance of minimal data**
   - Whether the client tolerates an empty `update_recipes` (no property-set keys) when a furnace/smithing UI is opened later.
   - Whether it accepts a `login.levels` list containing only the overworld.
   - Whether it needs `set_health` or `set_experience` before leaving the loading screen (`container_set_content` is always sent by vanilla, so we send it too).
2. **Clock registries:** client behaviour if `set_time` lacks an entry for the overworld clock, or if the `world_clock` / `timeline` registries were not synced in configuration.
3. ~~`hashedSeed` byte order~~ — resolved, see §5.1.
4. **Client rate estimate:** how the client computes `desiredChunksPerTick`.
5. **Client loading screen:** the exact condition for leaving it (assumed: `game_event` 13 plus the chunk around the player received, then the client sends `player_loaded`).
6. **Signed chat:** client UX when `INITIALIZE_CHAT` is absent and `enforcesSecureChat=false`. Assumed: messages show as "not secure" or without a badge, with no disconnect.
7. **Command tree validation:** how strictly the client validates the tree, and how it uses the 0x20 "restricted" flag.
8. **Op-level effects:** exact client effects of entity_event 24–28.
9. **Component NBT shapes** for translatable / styled text (join/leave messages, disconnect reasons). Plain string tags are safe; compound shapes still need checking against the `ComponentSerialization` codecs.
10. **Join message ordering:** sending the "joined" message to others before vs. after the tab-list update (§21 reorders it slightly). Assumed harmless.
11. **Client-side block prediction** when `player_action` / `use_item_on` are ignored (creative mode desync).
12. ~~`accept_teleportation` layout~~ — resolved from the 26.3 serverbound codec, see §17.11.

---

## Verification log

Adversarial re-check against the decompiled 26.3 sources and `reports/packets.json` / `registries.json` (2026-10-28).

Corrections made:

1. **§4 / §21:** added `post_effects` (0x53). Vanilla always sends it after the active mob effects and before the inventory init. It was missing.
2. **§4 / §21 / §22:** `container_set_content` (0x12, window 0) is always sent at join via `initInventoryMenu`. It was wrongly listed as optional and skippable. It is now in the sequence and the sketch.
3. **§13:** the `initialize_border` lerpTime unit is ticks (remaining lerp progress, decremented per tick), not ms.
4. **§17.11 / §22 #12:** the `accept_teleportation` layout (VarInt + 3 DOUBLE + 2 FLOAT) is confirmed from the codec, so the UNVERIFIED note was removed.
5. **§5.1 / §22 #3:** the `hashedSeed` derivation is resolved (Guava SHA-256 of the long, first 8 bytes little-endian).

Confirmed unchanged:

- **Join order:** `placeNewPlayer` / `sendLevelInfo`.
- **Login and CommonPlayerSpawnInfo:** field order and types.
- **Packet ids:** every packet id used.
- **Small clientbound packets:** change_difficulty, player_abilities flags, set_held_slot, entity_event (INT + BYTE), set_default_spawn_position (GlobalPos + 2 FLOAT), set_time (LONG + clock map of VarLong/FLOAT/FLOAT), initialize_border field order and defaults, ticking_state / ticking_step, game_event types 0–13.
- **Chunk flow:** set_chunk_cache_center, chunk batch start/finished/received, forget_level_chunk packing.
- **Commands:** flag bits including 0x20 restricted (set server-side when the requirement fails for a permission-less source); brigadier parser registry ids and property layouts.
- **player_info_update:** action ordinals 0–7 and per-action layouts.
- **player_position:** Relative is an INT bitset with bits 0–8; teleport id wrap, the 20-tick resend and the rotation-only movement while awaiting.
- **Movement and input:** move_player flags, player_input bits, player_command ordinals.
- **Chat:** layout including LastSeenMessages.Update (VarInt offset + fixedBitSet(20) + BYTE checksum).
- **Other serverbound packets:** set_carried_item (SHORT), client_information field order (viewDistance BYTE, modelCustomisation UBYTE), player_abilities (only 0x02 read).
- **Swing:** swing_animation (VarInt entity, VarInt hand, VarInt type NONE/WHACK/STAB, VarInt duration). A punch is broadcast excluding the swinger.
- **Recipes:** recipe_book_settings (4 × 2 BOOL); update_recipes map + stonecutter set.
