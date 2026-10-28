# 05 — Entities, player list & chat (play state)

Target: Java Edition **26.3**, protocol **777**, world_version 5023, data pack format 121.

Source of truth: decompiled server at `mc-reference/vanilla/src/net/minecraft/...` (paths below are relative to that root)
and `mc-reference/vanilla/generated/reports/packets.json`. No client sources exist; anything describing client behaviour is
marked **UNVERIFIED**. Line numbers (`l.N`) refer to the decompiled files and are only hints.

No Java is reproduced here; algorithms are given as pseudo-code.

---

## 0. Conventions

### 0.1 Primitive types

| type | encoding | source |
|---|---|---|
| `bool` | 1 byte, 0/1 | `FriendlyByteBuf` |
| `byte` / `ubyte` | 1 byte | |
| `short` | 2 bytes big-endian signed | |
| `int` | 4 bytes BE | |
| `long` | 8 bytes BE | |
| `float` / `double` | IEEE-754 BE | |
| `VarInt` / `VarLong` | LEB128-style 7-bit groups, LSB first, two's complement (no zig-zag) | `network/VarInt`, `VarLong` |
| `String(n)` | VarInt **byte** length + UTF-8; `n` is the max length in **chars** (UTF-16 units); reader rejects byte length > n*3 and char length > n | `network/Utf8String` |
| `UUID` | two `long`s (most-significant first) | `FriendlyByteBuf.writeUUID` |
| `Instant` | `long`, epoch milliseconds | `FriendlyByteBuf.writeInstant` |
| `byte[](n)` | VarInt length + bytes, max n | `FriendlyByteBuf.writeByteArray` |
| `fixed byte[N]` | exactly N bytes, no prefix | e.g. `MessageSignature` (256) |
| `Optional<T>` / `Nullable<T>` | `bool` present + `T` if present | `ByteBufCodecs.optional`, `FriendlyByteBuf.writeNullable` |
| `List<T>` / `Collection<T>` | VarInt count + elements | `ByteBufCodecs.list`, `FriendlyByteBuf.writeCollection` |
| `EnumSet<E>` (`writeEnumSet`) | fixed bitset of `ceil(len(E)/8)` bytes; bit *i* = ordinal *i*; bit 0 = LSB of byte 0 | `FriendlyByteBuf.writeEnumSet` → `writeFixedBitSet` |
| `FixedBitSet(n)` | `ceil(n/8)` bytes, same bit order as above | `FriendlyByteBuf.writeFixedBitSet` |
| `BitSet` | VarInt count of longs + that many `long` (java `BitSet.toLongArray`) | `FriendlyByteBuf.writeBitSet` |
| `BlockPos` | `long`: `(x & 0x3FFFFFF) << 38 \| (z & 0x3FFFFFF) << 12 \| (y & 0xFFF)` | `core/BlockPos.asLong` |
| `Holder<T>` (registry-or-inline) | VarInt `registryId + 1`; `0` means an inline value follows | `ByteBufCodecs.holder` |
| `Angle` | 1 signed byte = `floor(deg * 256 / 360)` truncated to 8 bits | `util/Mth.packDegrees` |

### 0.2 Text components (`Component`)

Components on the wire are **network NBT** (`NbtIo.writeAnyTag`): 1 tag-type byte followed by the payload, **no root name**.
Codec: `network/chat/ComponentSerialization` (`STREAM_CODEC` l.38, `TRUSTED_STREAM_CODEC` l.40,
`TRUSTED_OPTIONAL_STREAM_CODEC` l.41, `TRUSTED_CONTEXT_FREE_STREAM_CODEC` l.44).

* A plain literal with no style and no siblings is encoded as a bare **String tag** (`0x08` + u16 length + modified UTF-8).
* Anything else is a **Compound tag** with keys such as `text`, `translate`, `with`, `fallback`, `extra`, and the style keys
  `color`, `bold`, `italic`, `underlined`, `strikethrough`, `obfuscated`, `font`, `insertion`, `click_event`, `hover_event`, `shadow_color`.
* VERIFIED: the server never needs to emit a `type` key. The content codec dispatches on `type` only when that key is
  present; otherwise it infers the content kind from which keys exist (`text`, `translate`, `keybind`, `score`, `selector`,
  `nbt`, `object`). The vanilla encoder never writes `type`. A bare String tag and a list tag are also accepted on decode.
* `TRUSTED` vs non-trusted only affects what the *decoder* accepts (e.g. click events); a server writing components can treat them the same.
* `Optional<Component>` = `bool` + component.

A minimal M1 implementation can always send `{"text": "..."}` as a compound or a bare string tag.

### 0.3 `LpVec3` — low-precision velocity vector (`network/LpVec3`)

Used for velocities in `add_entity` and `set_entity_motion`.

```
write(v):
  x,y,z = sanitize(v)              # NaN -> 0, clamp to ±1.7179869183E10
  m = max(|x|,|y|,|z|)
  if m < 3.051944088384301E-5: write ubyte 0x00; return
  scale   = ceil(m) as long
  partial = (scale & 3) != scale
  markers = partial ? ((scale & 3) | 4) : scale
  pack(c) = round((c / scale * 0.5 + 0.5) * 32766)        # 15 bits, 0..32766
  buf     = markers | pack(x) << 3 | pack(y) << 18 | pack(z) << 33   # 48-bit value
  write ubyte (buf & 0xFF)
  write ubyte ((buf >> 8) & 0xFF)
  write int   (buf >> 16)          # 32-bit big-endian
  if partial: write VarInt(scale >> 2)

read:
  b0 = ubyte; if b0 == 0 -> (0,0,0)
  b1 = ubyte; hi = uint32
  buf = hi << 16 | b1 << 8 | b0
  scale = buf & 3; if (buf & 4) != 0: scale |= (VarInt as long) << 2
  unpack(p) = (min(p & 32767, 32766) * 2 / 32766 - 1) * scale
  x = unpack(buf >> 3), y = unpack(buf >> 18), z = unpack(buf >> 33)
```

Units are blocks/tick.

### 0.4 `VecDelta` relative movement (`network/protocol/game/VecDelta`, `VecDeltaCodec`)

Positions are quantised as `encode(v) = round(v * 4096)` (Java `Math.round`, i.e. round half up). A delta is
`encode(new) - encode(base)` and must fit in a signed 16-bit `short`; otherwise it cannot be expressed (fall back to
`entity_position_sync`, §2.7). When decoding, a component whose delta is 0 keeps the base value **exactly**
(no requantisation).

A `VecDelta` is either **Linear** (one delta) or **Stepped** (a list of per-step deltas, each relative to the previous step).
Wire format, preceded by a `props` VarInt carried in the packet:

| field | type | notes |
|---|---|---|
| props | VarInt | `onGround (bit 0) \| stepCount << 1` — written by the containing packet |
| — if stepCount == 0 (Linear): | | |
| xa | short | |
| ya | short | |
| za | short | |
| — if stepCount > 0 (Stepped), repeated stepCount times: | | |
| ticks | VarInt | tick offset of this step |
| xa | short | delta from the previous step (first: from the base) |
| ya | short | |
| za | short | |

The reader rejects `stepCount > readableBytes / 7`.

**Rule:** never encode an *empty* Stepped delta (it would be written as stepCount 0 and read back as Linear with 3 shorts
that were never written). Send Linear instead. (Decompiler output in `VecDelta.write` repeats one temp variable for the three
shorts; it is xa, ya, za.)

### 0.5 `PositionPath` (`world/entity/PositionPath`, `PositionStep`)

| field | type | notes |
|---|---|---|
| kind | VarInt | ordinal: 0 = LINEAR, 1 = STEPPED |
| — LINEAR: x, y, z | double ×3 | absolute position |
| — STEPPED: steps | List of {x, y, z: double ×3, tickOffset: VarInt} | absolute positions |

### 0.6 Bundles (`network/protocol/BundlerInfo`)

A bundle is `bundle_delimiter (0x00)`, then the packets, then another `bundle_delimiter`. The client applies the inner packets
in one tick. Max 4096 packets per bundle. `bundle_delimiter` has an empty body.

---

## 1. Packet id table (play state, from `packets.json`)

### Clientbound

| name | id |
|---|---|
| `bundle_delimiter` | 0x00 |
| `add_entity` | 0x01 |
| `animate` | 0x02 |
| `delete_chat` | 0x1F |
| `disguised_chat` | 0x21 |
| `entity_event` | 0x22 |
| `entity_position_sync` | 0x23 |
| `hurt_animation` | 0x2B |
| `login` | 0x32 |
| `move_entity_pos` | 0x36 |
| `move_entity_pos_rot` | 0x37 |
| `move_entity_rot` | 0x39 |
| `player_chat` | 0x42 |
| `player_info_remove` | 0x46 |
| `player_info_update` | 0x47 |
| `remove_entities` | 0x4E |
| `rotate_head` | 0x55 |
| `server_data` | 0x58 |
| `set_entity_data` | 0x65 |
| `set_entity_link` | 0x66 |
| `set_entity_motion` | 0x67 |
| `set_equipment` | 0x68 |
| `set_passengers` | 0x6D |
| `swing_animation` | 0x7B |
| `system_chat` | 0x7C |
| `tab_list` | 0x7D |
| `teleport_entity` | 0x80 |
| `update_attributes` | 0x86 |

### Serverbound

| name | id |
|---|---|
| `accept_teleportation` | 0x00 |
| `attack` | 0x01 |
| `chat_ack` | 0x06 |
| `chat_command` | 0x07 |
| `chat_command_signed` | 0x08 |
| `chat` | 0x09 |
| `chat_session_update` | 0x0A |
| `client_tick_end` | 0x0D |
| `client_information` | 0x0E (configuration state: 0x00) |
| `interact` | 0x1A |
| `keep_alive` | 0x1C |
| `move_player_pos` | 0x1E |
| `move_player_pos_rot` | 0x1F |
| `move_player_rot` | 0x20 |
| `move_player_status_only` | 0x21 |
| `player_action` | 0x29 |
| `player_command` | 0x2A |
| `player_input` | 0x2B |
| `player_loaded` | 0x2C |
| `punch` | 0x2E |
| `use_item_on` | 0x42 |
| `use_item` | 0x43 |

**Note:** there is no serverbound "swing" packet in 26.3. See §2.10.

---

## 2. Entities

### 2.1 `player_info_update` — clientbound 0x47

Source: `network/protocol/game/ClientboundPlayerInfoUpdatePacket` (`write`, `entryCodec`, `Action` enum).

| field | type | notes |
|---|---|---|
| actions | EnumSet\<Action\> (1 byte) | bit *i* = action ordinal *i* (table below) |
| entries | List\<Entry\> | VarInt count |

Each entry:

| field | type | notes |
|---|---|---|
| profileId | UUID | |
| *per action* | … | for each **set** bit in ascending ordinal order, that action's fields |

| ordinal | Action | fields written |
|---|---|---|
| 0 | `ADD_PLAYER` | `name: String(16)`; `properties: List(max 16) of { name: String(64), value: String(32767), signature: Nullable String(1024) }` (`ByteBufCodecs.GAME_PROFILE_PROPERTIES`) |
| 1 | `INITIALIZE_CHAT` | `Nullable { sessionId: UUID, expiresAt: Instant(long), publicKey: byte[](512), keySignature: byte[](4096) }` (`RemoteChatSession.Data`) |
| 2 | `UPDATE_GAME_MODE` | `VarInt` game mode id (0 survival, 1 creative, 2 adventure, 3 spectator) |
| 3 | `UPDATE_LISTED` | `bool` (shown in tab list) |
| 4 | `UPDATE_LATENCY` | `VarInt` ms |
| 5 | `UPDATE_DISPLAY_NAME` | `Nullable Component` (TRUSTED) — tab list name; null = use profile name |
| 6 | `UPDATE_LIST_ORDER` | `VarInt` (higher sorts first — UNVERIFIED client ordering direction) |
| 7 | `UPDATE_HAT` | `bool` (show hat layer in tab list) |

Every entry in one packet carries exactly the same set of actions. The client needs `ADD_PLAYER` for a UUID before
any other action on it, and before it can render that player entity's skin. Vanilla always sends `player_info_update`
(in `placeNewPlayer`) before the player joins the level and can be paired, so `ADD_PLAYER` always precedes `add_entity`.
UNVERIFIED (no client source in the reference tree): what the client does if that order is violated — always keep it.

Vanilla constructs:
* `createPlayerInitializing(players)` (l.46): all 8 actions set. Entry built by `Entry(ServerPlayer)` (l.178):
  listed = true, latency, gameMode, tabListDisplayName (usually null), showHat = model-customisation HAT bit,
  listOrder = tabListOrder, chatSession = player's session data (null if none).
* Single-action packets (e.g. `UPDATE_LATENCY` periodically, `UPDATE_GAME_MODE` on gamemode change).

Recommended M1 join packet: actions = `ADD_PLAYER | UPDATE_GAME_MODE | UPDATE_LISTED | UPDATE_LATENCY` (byte `0b0001_1101` = 0x1D),
or all 8 with `INITIALIZE_CHAT` = null (byte 0xFF). Properties should include the `textures` property (with signature in
online mode) for skins.

### 2.2 `player_info_remove` — clientbound 0x46

Source: `ClientboundPlayerInfoRemovePacket`.

| field | type | notes |
|---|---|---|
| profileIds | List\<UUID\> | VarInt count |

Removes the tab-list entries. Does **not** despawn the entity (send `remove_entities` too).

### 2.3 `add_entity` — clientbound 0x01

Source: `ClientboundAddEntityPacket` (`write`); constructed in `ServerEntity` / `Entity.getAddEntityPacket`.

| field | type | notes |
|---|---|---|
| id | VarInt | network entity id (unique per server run) |
| uuid | UUID | |
| type | VarInt | `minecraft:entity_type` registry id (PLAYER = 159, from `EntityTypes` registration order / registries report) |
| x | double | |
| y | double | |
| z | double | |
| movement | LpVec3 | velocity (§0.3) |
| xRot | Angle | pitch — note: **xRot before yRot** |
| yRot | Angle | body yaw |
| yHeadRot | Angle | head yaw |
| data | VarInt | type-specific (0 for players) |

PLAYER entity type (`world/entity/EntityTypes`): size 0.6 × 1.8, eye height 1.62, client tracking range 32 chunks,
update interval 2 ticks, no velocity-delta tracking.

### 2.4 `move_entity_pos` (0x36), `move_entity_pos_rot` (0x37), `move_entity_rot` (0x39)

Source: `ClientboundMoveEntityPacket` and its `Pos` / `PosRot` / `Rot` subclasses.

`move_entity_pos` (0x36):

| field | type | notes |
|---|---|---|
| id | VarInt | |
| props | VarInt | `onGround \| stepCount << 1` (§0.4) |
| delta | VecDelta body | Linear: 3 shorts; Stepped: per step VarInt + 3 shorts |

`move_entity_pos_rot` (0x37):

| field | type | notes |
|---|---|---|
| id | VarInt | |
| props | VarInt | as above |
| delta | VecDelta body | |
| yRot | Angle | |
| xRot | Angle | |

`move_entity_rot` (0x39):

| field | type | notes |
|---|---|---|
| id | VarInt | |
| onGround | bool | |
| yRot | Angle | |
| xRot | Angle | |

Stepped deltas are produced only for `LivingEntity` (the server uses `SteppedInterpolationTracker`, created at `LivingEntity`
l.3308); all other entities use a no-op tracker that always yields Linear. An M1 server can always send Linear.

### 2.5 `entity_position_sync` — clientbound 0x23

Source: `ClientboundEntityPositionSyncPacket`.

| field | type | notes |
|---|---|---|
| id | VarInt | |
| path | PositionPath | §0.5 (absolute) |
| yRot | float | degrees |
| xRot | float | degrees |
| onGround | bool | |

Absolute position "resync". Used instead of a relative move when the delta does not fit (§2.7).

### 2.6 `teleport_entity` — clientbound 0x80

Source: `ClientboundTeleportEntityPacket`, `world/entity/PositionMoveRotation`, `world/entity/Relative`.

| field | type | notes |
|---|---|---|
| id | VarInt | |
| x, y, z | double ×3 | position |
| dx, dy, dz | double ×3 | velocity |
| yRot | float | |
| xRot | float | |
| relatives | int | `Relative` bitmask: X 0, Y 1, Z 2, Y_ROT 3, X_ROT 4, DELTA_X 5, DELTA_Y 6, DELTA_Z 7, ROTATE_DELTA 8 (bit = 1 << ordinal; set = value is relative) |
| onGround | bool | |

Used by teleport logic (`/tp`, minecart new behaviour). For ordinary sync prefer §2.7.

### 2.7 Movement sync algorithm (`server/level/ServerEntity.sendChanges` l.99, `createMovePacket` l.219)

Per tracked entity, called every server tick:

```
sendChanges():
  entity.updateDataBeforeSync()
  if passengers changed: broadcast set_passengers
  (item-frame map data handling)
  interpolationTracker.updateTracking()          # living: ticksSinceLastStep++, add step if syncPosition requested
  if entity.syncPosition requested: tickCount = updateInterval.next(tickCount)
  if needsSync or updateInterval.test(tickCount) or entityData.isDirty():
     rotChanged = |packDeg(yRot) - lastSentYRot| >= 1 or |packDeg(xRot) - lastSentXRot| >= 1
     if entity.isPassenger():
        if rotChanged: send move_entity_rot (onGround)
        interpolationTracker.clear(); setBase(current pos); send dirty entity data; wasRiding = true
     else if minecart with new behaviour: (special branch, see source)
     else:
        teleportDelay++
        path = interpolationTracker.getPositionPath(); interpolationTracker.clear()
        posChanged = isArrow or lenSqr(pos - base) >= 7.6293945E-6 or tickCount % 60 == 0
        rotSend    = isArrow or rotChanged
        packet = createMovePacket(path, posChanged, rotSend)
        if (needsSync or trackDelta or fallFlying) and velocity changed (dist² > 1e-7, or > 0 when velocity is now 0):
           send set_entity_motion (hurting projectiles: bundled with projectile_power)
        if packet: send packet
        send dirty entity data
        # base/rotation bookkeeping happens only when a packet was sent, keyed on what that packet carries:
        if packet and packet.hasPosition(): setBase(pos)                 # move_entity_pos*, entity_position_sync
        if packet and packet.hasRotation(): lastSent{Y,X}Rot = packed    # move_entity_*rot, entity_position_sync
        wasRiding = false
     if |packDeg(headYRot) - lastSentHead| >= 1: send rotate_head
     needsSync = false
  tickCount++
  if entity.syncVelocity: clear the flag; send set_entity_motion to trackers AND the entity itself (if player)

createMovePacket(path, pos, rot):
  if requiresPrecisePosition or teleportDelay > 400 or wasRiding or onGround != wasOnGround:
     wasOnGround = onGround; teleportDelay = 0
     return entity_position_sync
  if pos:
     delta = VecDeltaCodec.tryEncode(path)       # null if any component outside i16
     if delta == null or needsFullPrecision:      # full precision only for ItemEntity with collision
        return entity_position_sync
     return rot ? move_entity_pos_rot : move_entity_pos
  if rot: return move_entity_rot
  return none
```

Players: interval 2 ticks, no delta tracking. Note the player being tracked does **not** receive its own move packets.

### 2.8 `rotate_head` — clientbound 0x55

Source: `ClientboundRotateHeadPacket`.

| field | type | notes |
|---|---|---|
| id | VarInt | |
| headYRot | Angle | |

### 2.9 `remove_entities` — clientbound 0x4E

Source: `ClientboundRemoveEntitiesPacket`.

| field | type | notes |
|---|---|---|
| ids | List\<VarInt\> | VarInt count + VarInt ids |

### 2.10 Swing and animations

**`swing_animation` — clientbound 0x7B** (`ClientboundSwingAnimationPacket`; `world/item/component/SwingAnimation`,
`world/item/SwingAnimationType`, `world/InteractionHand`)

| field | type | notes |
|---|---|---|
| id | VarInt | swinging entity |
| hand | VarInt | `InteractionHand`: 0 MAIN_HAND, 1 OFF_HAND |
| type | VarInt | `SwingAnimationType`: 0 NONE, 1 WHACK, 2 STAB |
| duration | VarInt | ticks; default item swing = WHACK, 6 |

Server side (VERIFIED): the server gates swings with the *modified* duration (Haste shortens, Mining Fatigue lengthens):
a new swing is refused while `0 < swingTicks <= duration / 2`. The packet carries the item's **unmodified** swing
animation. UNVERIFIED (no client source): whether the client honours `duration` for other players' swings.

Server triggers (`LivingEntity.swing` l.2043 → `sendToTrackingPlayers` or `…AndSelf`):
* serverbound **`punch` 0x2E** (empty body) → `ServerGamePacketListenerImpl.handlePunch` l.1772: swing MAIN_HAND with the
  held item's swing animation, broadcast to trackers **not** to self, then reset attack strength.
* interact / use_item / use_item_on / attack handlers (l.1447, 1457, 1495, 1925) call `swingAndResetAttackStrength`; sent to
  self as well unless the swing source is client-PREDICTED.
* `/swing` command (`commands/SwingCommand` l.94).

M1 recommendation: on `punch` broadcast `swing_animation(id, 0, 1, 6)` to every tracker except the sender.

**`animate` — clientbound 0x02** (`ClientboundAnimatePacket`)

| field | type | notes |
|---|---|---|
| id | VarInt | |
| action | ubyte | 0 WAKE_UP, 1 CRITICAL_HIT, 2 MAGIC_CRITICAL_HIT (`ServerPlayer` l.1350, 1810, 1815) |

Swinging is **not** done via `animate` in 26.3.

### 2.11 `set_entity_motion` — clientbound 0x67

Source: `ClientboundSetEntityMotionPacket`.

| field | type | notes |
|---|---|---|
| id | VarInt | |
| movement | LpVec3 | blocks/tick |

### 2.12 `set_entity_data` — clientbound 0x65

Source: `ClientboundSetEntityDataPacket` (`pack`), `network/syncher/SynchedEntityData`, `EntityDataSerializers`.

| field | type | notes |
|---|---|---|
| id | VarInt | |
| entries | repeated | until terminator |
| terminator | ubyte | 0xFF |

Each entry:

| field | type | notes |
|---|---|---|
| index | ubyte | data slot (0..254) |
| serializer | VarInt | serializer id (table below) |
| value | per serializer | |

Serializer ids (registration order in `EntityDataSerializers`):

| id | serializer | value encoding |
|---|---|---|
| 0 | BYTE | byte |
| 1 | INT | VarInt |
| 2 | LONG | VarLong |
| 3 | FLOAT | float |
| 4 | STRING | String(32767) |
| 5 | COMPONENT | Component |
| 6 | OPTIONAL_COMPONENT | Optional Component |
| 7 | ITEM_STACK | ItemStack (optional stack codec) |
| 8 | BOOLEAN | bool |
| 9 | ROTATIONS | 3 floats |
| 10 | BLOCK_POS | BlockPos long |
| 11 | OPTIONAL_BLOCK_POS | Optional BlockPos |
| 12 | DIRECTION | VarInt |
| 13 | OPTIONAL_LIVING_ENTITY_REFERENCE | Optional UUID |
| 14 | BLOCK_STATE | VarInt block-state id |
| 15 | OPTIONAL_BLOCK_STATE | VarInt (0 = absent) |
| 16 | PARTICLE | particle |
| 17 | PARTICLES | List of particle |
| 18 | VILLAGER_DATA | |
| 19 | OPTIONAL_UNSIGNED_INT | VarInt `value + 1`, 0 = empty |
| 20 | POSE | VarInt ordinal |
| 21 | CAT_VARIANT | Holder |
| 22 | CAT_SOUND_VARIANT | Holder |
| 23 | COW_VARIANT | |
| 24 | COW_SOUND_VARIANT | |
| 25 | WOLF_VARIANT | |
| 26 | WOLF_SOUND_VARIANT | |
| 27 | FROG_VARIANT | |
| 28 | PIG_VARIANT | |
| 29 | PIG_SOUND_VARIANT | |
| 30 | CHICKEN_VARIANT | |
| 31 | CHICKEN_SOUND_VARIANT | |
| 32 | ZOMBIE_NAUTILUS_VARIANT | |
| 33 | OPTIONAL_GLOBAL_POS | |
| 34 | PAINTING_VARIANT | |
| 35 | SNIFFER_STATE | |
| 36 | ARMADILLO_STATE | |
| 37 | COPPER_GOLEM_STATE | |
| 38 | WEATHERING_COPPER_STATE | |
| 39 | VECTOR3 | 3 floats |
| 40 | QUATERNION | 4 floats |
| 41 | RESOLVABLE_PROFILE | |
| 42 | HUMANOID_ARM | VarInt: 0 LEFT, 1 RIGHT |
| 43 | DYE_COLOR | VarInt |

Only ids 0–20 and 42 are needed for players. Encodings left blank are out of M1 scope; consult the codec in
`EntityDataSerializers` before using them.

**Player data slots** (`world/entity/Entity` l.265–281, 328–335; `LivingEntity` l.181–192, 334–340; `Avatar` l.38–49;
`player/Player` l.136–141, 224–227):

| index | owner | meaning | serializer | default |
|---|---|---|---|---|
| 0 | Entity | shared flags | BYTE (0) | 0 |
| 1 | Entity | air supply | INT (1) | 300 |
| 2 | Entity | custom name | OPTIONAL_COMPONENT (6) | empty |
| 3 | Entity | custom name visible | BOOLEAN (8) | false |
| 4 | Entity | silent | BOOLEAN (8) | false |
| 5 | Entity | no gravity | BOOLEAN (8) | false |
| 6 | Entity | pose | POSE (20) | STANDING (0) |
| 7 | Entity | ticks frozen | INT (1) | 0 |
| 8 | LivingEntity | living flags | BYTE (0) | 0 |
| 9 | LivingEntity | health | FLOAT (3) | 1.0 (set to max health on spawn) |
| 10 | LivingEntity | effect particles | PARTICLES (17) | empty list |
| 11 | LivingEntity | effect ambience | BOOLEAN (8) | false |
| 12 | LivingEntity | arrows stuck | INT (1) | 0 |
| 13 | LivingEntity | stingers stuck | INT (1) | 0 |
| 14 | LivingEntity | sleeping pos | OPTIONAL_BLOCK_POS (11) | empty |
| 15 | Avatar | main hand | HUMANOID_ARM (42) | RIGHT (1) |
| 16 | Avatar | model customisation (skin parts) | BYTE (0) | 0 |
| 17 | Player | absorption | FLOAT (3) | 0 |
| 18 | Player | score | INT (1) | 0 |
| 19 | Player | left-shoulder parrot | OPTIONAL_UNSIGNED_INT (19) | empty |
| 20 | Player | right-shoulder parrot | OPTIONAL_UNSIGNED_INT (19) | empty |

On pairing, vanilla sends only slots that differ from their defaults (`SynchedEntityData.getNonDefaultValues`).

Shared flags (index 0) bit numbers (mask = `1 << bit`): ON_FIRE 0, SHIFT_KEY_DOWN 1, SPRINTING 3, SWIMMING 4,
INVISIBLE 5, GLOWING 6, FALL_FLYING 7. (Bit 2 unused.)

Living flags (index 8) masks: 0x01 using item, 0x02 off-hand active, 0x04 spin attack.

Pose ids (`world/entity/Pose` ordinal): 0 STANDING, 1 FALL_FLYING, 2 SLEEPING, 3 SWIMMING, 4 SPIN_ATTACK, 5 CROUCHING,
6 LONG_JUMPING, 7 DYING, 8 CROAKING, 9 USING_TONGUE, 10 SITTING, 11 ROARING, 12 SNIFFING, 13 EMERGING, 14 DIGGING,
15 SLIDING, 16 SHOOTING, 17 INHALING.

Player pose selection (`Player.updatePlayerPose` l.343), first match wins: SLEEPING > SWIMMING > FALL_FLYING >
SPIN_ATTACK > CROUCHING (shift held and not flying) > STANDING. Fit check: if the player's box does not even fit the
SWIMMING pose, the pose is left unchanged. Spectators and passengers always take the desired pose; otherwise, if the
desired pose does not fit, CROUCHING is used when it fits, else SWIMMING. M1 (no block collision) can skip the fit check.

Skin parts (index 16, `player/PlayerModelPart`, mask = `1 << bit`): CAPE 0, JACKET 1, LEFT_SLEEVE 2, RIGHT_SLEEVE 3,
LEFT_PANTS_LEG 4, RIGHT_PANTS_LEG 5, HAT 6.

### 2.13 Pairing (spawning an entity for a viewer)

`ServerEntity.sendPairingData` l.303 produces, in order:

1. `add_entity`
2. `set_entity_data` with non-default values (if any)
3. `update_attributes` (living entities whose syncable-attribute set is non-empty) — VERIFIED that vanilla always sends it
   for players (e.g. movement speed, max health are syncable). Send it; client strictness is UNVERIFIED (no client source)
4. `set_equipment` (living entities with non-empty equipment)
5. `set_passengers` (if it has passengers)
6. `set_passengers` for its vehicle (if riding)
7. `set_entity_link` (leashed mobs)

`ServerEntity.addPairing` wraps all of these in **one bundle** (§0.6). `removePairing` sends `remove_entities` with the single id.

For a player entity the viewer must already have that player's `player_info_update` `ADD_PLAYER` entry.

### 2.14 Tracking range & visibility (`server/level/ChunkMap`)

* `ChunkMap.addEntity` l.1154: tracking range = `entityType.clientTrackingRange() * 16` blocks (PLAYER: 32 × 16 = 512).
* Effective range is scaled by `entity-broadcast-range-percentage` (server.properties, default 100;
  `DedicatedServer` l.738) and for an entity with passengers is the max over the passenger stack.
* `TrackedEntity.updatePlayer` l.1416, for each viewer ≠ the entity itself:

```
dx, dz = viewer.pos - entity.pos (horizontal only)
viewDist = clamp(viewer.requestedViewDistance, 2, serverViewDistance)   # ChunkMap.getPlayerViewDistance
range = min(effectiveRange, viewDist * 16)
visible = dx*dx + dz*dz <= range*range
          and entity.broadcastToPlayer(viewer)
          and viewer is tracking the entity's chunk
if visible and not yet seen: addPairing
if !visible and seen: removePairing
```

* `ServerPlayer.broadcastToPlayer` l.1247 (VERIFIED): if the **viewer** is a spectator, the player is visible only when the
  viewer's camera is the viewer itself (a spectator looking through another entity sees no players); else, if the
  **tracked** player is a spectator, it is hidden; else visible. Net effect: non-spectators never see spectators; spectators
  see everyone unless camera-attached. M1 without spectator mode can treat all as visible.
* The viewer's own entity is never paired to itself (the client uses `login`'s entity id).

### 2.15 Related serverbound packets

**`client_information`** — play 0x0E / configuration 0x00 (`ServerboundClientInformationPacket`, `server/level/ClientInformation`)

| field | type | notes |
|---|---|---|
| language | String(16) | e.g. `en_us` |
| viewDistance | byte | chunks |
| chatVisibility | VarInt | 0 FULL, 1 SYSTEM, 2 HIDDEN |
| chatColors | bool | |
| modelCustomisation | ubyte | skin parts mask (§2.12) |
| mainHand | VarInt | 0 LEFT, 1 RIGHT |
| textFilteringEnabled | bool | |
| allowsListing | bool | |
| particleStatus | VarInt | 0 ALL, 1 DECREASED, 2 MINIMAL |

`ServerPlayer.updateOptions` l.1920 copies modelCustomisation → data slot 16 and mainHand → slot 15 (then the next sync
broadcasts them).

**`player_input`** 0x2B (`ServerboundPlayerInputPacket`, `player/Input`)

| field | type | notes |
|---|---|---|
| flags | ubyte | FORWARD 0x01, BACKWARD 0x02, LEFT 0x04, RIGHT 0x08, JUMP 0x10, SHIFT 0x20, SPRINT 0x40 |

SHIFT drives the shared-flag sneak bit and the CROUCHING pose.

**`player_command`** 0x2A (`ServerboundPlayerCommandPacket`)

| field | type | notes |
|---|---|---|
| entityId | VarInt | sender's id |
| action | VarInt | 0 STOP_SLEEPING, 1 START_SPRINTING, 2 STOP_SPRINTING, 3 START_RIDING_JUMP, 4 STOP_RIDING_JUMP, 5 OPEN_INVENTORY, 6 START_FALL_FLYING |
| data | VarInt | jump boost for riding jump, else 0 |

**`attack`** 0x01 (`ServerboundAttackPacket`)

| field | type | notes |
|---|---|---|
| entityId | VarInt | target |

### 2.16 Join / leave ordering (`server/players/PlayerList`)

`placeNewPlayer` l.148, relevant order:

1. `login` (0x32), §3.8
2. difficulty, abilities, held slot, recipes, permission level, recipe book, scoreboard
3. broadcast `system_chat` "multiplayer.player.joined" (yellow, `with` = display name) to everyone
4. teleport (`player_position`)
5. `server_data` (§3.7) via `ServerPlayer.sendServerStatus` l.1967 — only when the server has a status object and the
   connection did not arrive via a transfer
6. `player_info_update` (all actions, `createPlayerInitializing` l.46) containing **all** online players → new player;
   then a `player_info_update` with just the new player → **all** players (including the new one)
7. level info (time, world border, spawn, weather), chunks, entity pairing via tracking, effects, inventory

Leave: broadcast `system_chat` "multiplayer.player.left", then `PlayerList.remove` l.309 → tracking removes the entity
(`remove_entities` to viewers) and `player_info_remove` l.341 to everyone.

---

## 3. Chat

### 3.1 Shared chat types

**`LastSeenMessages.Update`** (`network/chat/LastSeenMessages`)

| field | type | notes |
|---|---|---|
| offset | VarInt | number of messages acknowledged since the last update |
| acknowledged | FixedBitSet(20) = 3 bytes | which of the last 20 tracked messages were seen |
| checksum | byte | `LastSeenMessages.computeChecksum`; 0 = "don't check" |

Checksum: `c = 1; for each seen signature: c = 31*c + javaArraysHashCode(signatureBytes)`; take the low byte; if 0 then 1.

**`MessageSignature`**: fixed 256 bytes. **`MessageSignature.Packed`**: VarInt `id + 1`; if 0, 256 signature bytes follow
(`id` refers to the client's signature cache).

**`FilterMask`** (`network/chat/FilterMask`)

| field | type | notes |
|---|---|---|
| type | VarInt | 0 PASS_THROUGH, 1 FULLY_FILTERED, 2 PARTIALLY_FILTERED |
| mask | BitSet | only when PARTIALLY_FILTERED: VarInt byte count + bytes of the bit set, little-endian (bit 0 = LSB of byte 0) |

**`ChatType.Bound`** (`network/chat/ChatType`, `ChatTypeDecoration`)

| field | type | notes |
|---|---|---|
| chatType | Holder\<ChatType\> | VarInt `registryId + 1`, or 0 + inline ChatType |
| name | Component (TRUSTED) | sender name (`%s` sender param) |
| targetName | Optional Component (TRUSTED) | for msg/team types |

Inline ChatType = two `ChatTypeDecoration` (chat, then narration), each:
`translationKey: String`, `parameters: List<VarInt>` (0 SENDER, 1 TARGET, 2 CONTENT), `style: Style (TRUSTED NBT)`.

Vanilla `chat_type` registry (data pack): `chat`, `emote_command`, `msg_command_incoming`, `msg_command_outgoing`,
`say_command`, `team_msg_command_incoming`, `team_msg_command_outgoing`. `minecraft:chat` = translation `chat.type.text`,
params `[sender, content]` → "\<name\> message".
VERIFIED: the client assigns registry ids in the order entries appear in `registry_data`. Vanilla loads data-pack
registries sorted by identifier (path first, then namespace) and syncs them in id order, so vanilla's ids are the
alphabetical order above: `minecraft:chat` = 0 → wire holder value **1**, `emote_command` = 1, … `team_msg_command_outgoing` = 6.
Our server's ids are whatever order *we* send.

### 3.2 Serverbound

**`chat`** 0x09 (`ServerboundChatPacket`)

| field | type | notes |
|---|---|---|
| message | String(256) | |
| timeStamp | Instant (long) | |
| salt | long | |
| signature | Optional fixed byte[256] | absent when the client has no chat session |
| lastSeenMessages | LastSeenMessages.Update | §3.1 |

**`chat_command`** 0x07 (`ServerboundChatCommandPacket`)

| field | type | notes |
|---|---|---|
| command | String(32767) | without the leading `/` |

**`chat_command_signed`** 0x08 (`ServerboundChatCommandSignedPacket`, `commands/arguments/ArgumentSignatures`)

| field | type | notes |
|---|---|---|
| command | String(32767) | |
| timeStamp | Instant (long) | |
| salt | long | |
| argumentSignatures | List (max 8) of { name: String(16), signature: fixed byte[256] } | |
| lastSeenMessages | LastSeenMessages.Update | |

**`chat_session_update`** 0x0A (`ServerboundChatSessionUpdatePacket`, `RemoteChatSession.Data`)

| field | type | notes |
|---|---|---|
| sessionId | UUID | |
| expiresAt | Instant (long) | key expiry |
| publicKey | byte[](512) | X.509 encoded RSA key |
| keySignature | byte[](4096) | Mojang signature over the key |

**`chat_ack`** 0x06 (`ServerboundChatAckPacket`)

| field | type | notes |
|---|---|---|
| offset | VarInt | messages acknowledged |

### 3.3 Clientbound

**`system_chat`** 0x7C (`ClientboundSystemChatPacket`)

| field | type | notes |
|---|---|---|
| content | Component (TRUSTED) | |
| overlay | bool | true = action bar |

**`disguised_chat`** 0x21 (`ClientboundDisguisedChatPacket`)

| field | type | notes |
|---|---|---|
| message | Component (TRUSTED) | the content |
| chatType | ChatType.Bound | decoration + sender name |

**`player_chat`** 0x42 (`ClientboundPlayerChatPacket`, `SignedMessageBody.Packed`)

| field | type | notes |
|---|---|---|
| globalIndex | VarInt | per-receiver counter (`ServerGamePacketListenerImpl.sendPlayerChatMessage` l.1827, `nextChatIndex++`) |
| sender | UUID | |
| index | VarInt | sender's chain index (0 for unsigned) |
| signature | Optional fixed byte[256] | |
| body.content | String(256) | |
| body.timeStamp | Instant (long) | |
| body.salt | long | |
| body.lastSeen | List (max 20) of MessageSignature.Packed | |
| unsignedContent | Optional Component (TRUSTED) | decorated/replacement content |
| filterMask | FilterMask | |
| chatType | ChatType.Bound | |

**`delete_chat`** 0x1F (`ClientboundDeleteChatPacket`)

| field | type | notes |
|---|---|---|
| messageSignature | MessageSignature.Packed | |

### 3.4 Vanilla server behaviour (`server/network/ServerGamePacketListenerImpl`)

* `tryHandleChat`: message with illegal characters (`StringUtil.isAllowedChatCharacter` false: `§` U+00A7, < 0x20, 0x7F)
  → **disconnect** `multiplayer.disconnect.illegal_characters`. Non-command chat while client chatVisibility = HIDDEN →
  red `system_chat` `chat.disabled.options`.
* Last-seen update fails validation (`unpackAndApplyLastSeen`) → **disconnect** `CHAT_VALIDATION_FAILED`;
  same for a failing `chat_ack` offset. Validator (`LastSeenMessagesValidator`): tracks 20 entries; `applyOffset` requires
  `0 ≤ offset ≤ pending − 20`; `applyUpdate` fails on > 20 ack bits, acking an empty slot, un-acking a non-pending entry,
  or checksum mismatch (checksum 0 skips the check).
* Unsigned message (no signature) when secure profile is enforced → `MISSING_PROFILE_KEY` red system message, no kick.
  Otherwise accepted as `PlayerChatMessage.unsigned(sender, content)` (l.299): link (sender, NIL session, index 0),
  body (content, now, salt 0, empty last-seen), no signature.
* Broadcast (`broadcastChatMessage` l.1737 → `PlayerList.broadcastChatMessage` l.745): `OutgoingChatMessage.create` —
  system-sender messages (NIL UUID) go out as `disguised_chat`; player messages go out as `player_chat` even when unsigned.
* More than 4096 tracked (unacknowledged) signed messages → disconnect `multiplayer.disconnect.too_many_pending_chats`.
* Spam: `TickThrottler(20, 20 * threshold)`, default threshold 10 s → limit 200; +20 per message, −1 per tick; exceeded
  → disconnect `disconnect.spam`. Ops and the singleplayer owner are exempt. Commands have a separate throttler of the
  same shape (`command-spam-threshold-seconds`, default 10).
* `performUnsignedChatCommand` l.1595: if enforced and the command has signable arguments → system message refusing it;
  otherwise executes.
* `handleChatSessionUpdate` l.2193: same key → no-op; new key expires earlier than current → disconnect; no profile-key
  validator (offline) → ignored; invalid signature → disconnect; otherwise reset the chat state and broadcast
  `INITIALIZE_CHAT`.

### 3.5 Recommended M1 approach: no secure chat (offline and online)

Goal: vanilla clients can chat with no warnings that block input and no kicks.

1. `login.enforcesSecureChat = false` (§3.8) and status JSON `enforcesSecureChat` = false or absent (§3.6).
2. Never send `INITIALIZE_CHAT` with data (omit the action, or send it as null).
3. Ignore `chat_session_update` (do not disconnect).
4. Accept `chat` regardless of signature; ignore `salt`, `signature`, and `lastSeenMessages`. Accept `chat_command` and
   `chat_command_signed` the same way (ignore signatures).
5. Treat `chat_ack` as a no-op. Never kick on last-seen / checksum issues.
6. Keep the illegal-character check (disconnect, or just drop the message) and optionally the spam throttle above.
7. Broadcast player messages as **`disguised_chat`** with `chatType = minecraft:chat` holder and `name` = sender display
   name, or as `system_chat` with a pre-formatted `<name> msg` component. **Do not send `player_chat`.**
   - Alternative matching vanilla (enforcement off): unsigned `player_chat` with sender = player UUID, index 0, no
     signature, salt 0, empty last-seen, `globalIndex` incremented per receiver. This is exactly what vanilla sends with
     `enforce-secure-profile=false` / offline mode. UNVERIFIED (no client source): whether the client marks these "Not Secure".
8. Commands' feedback and join/leave messages: `system_chat` (overlay = false).

UNVERIFIED (no client source in the reference tree): client UI with `enforcesSecureChat = false` (e.g. a "chat messages
can't be verified" toast). Vanilla offline-mode servers always run with it false, so it does not block chatting.

### 3.6 Status JSON (`network/protocol/status/ServerStatus`)

The status-ping response JSON has keys: `description` (Component JSON), `players` {`max`, `online`, `sample`?},
`version` {`name`, `protocol` = 777}, `favicon` (`data:image/png;base64,<...>`, 64×64 PNG), `enforcesSecureChat`
(bool, default false). This is the status-state location of the secure-chat flag. All top-level keys are optional on
decode; inside `players`, `max` and `online` are required and `sample` (list of `{name, id}`) defaults to empty.

### 3.7 `server_data` — clientbound 0x58

Source: `ClientboundServerDataPacket`; sent by `ServerPlayer.sendServerStatus` l.1967.

| field | type | notes |
|---|---|---|
| motd | Component (TRUSTED_CONTEXT_FREE) | |
| iconBytes | Optional byte[] | VarInt length + raw PNG bytes (not base64) |

Note: unlike older versions, `server_data` carries **no** enforces-secure-chat field; that lives in `login` and the status JSON.

### 3.8 `login` — clientbound 0x32 (fields relevant here)

Source: `ClientboundLoginPacket`; built in `PlayerList.placeNewPlayer` l.183.

| field | type | notes |
|---|---|---|
| playerId | int | entity id of the joining player |
| hardcore | bool | |
| levels | List\<ResourceKey\> | dimension identifiers |
| maxPlayers | VarInt | |
| chunkRadius | VarInt | view distance |
| simulationDistance | VarInt | |
| reducedDebugInfo | bool | |
| showDeathScreen | bool | |
| doLimitedCrafting | bool | |
| commonPlayerSpawnInfo | CommonPlayerSpawnInfo | see the world/login spec |
| onlineMode | bool | `server.usesAuthentication()` (online-mode); how the client uses it is unknown (no client source) |
| enforcesSecureChat | bool | `server.enforceSecureProfile()`: base `MinecraftServer` l.1497 = false; `DedicatedServer` l.628 = `enforce-secure-profile && online-mode && canValidateProfileKeys` |

---

## 4. Open questions / UNVERIFIED summary

Resolved from server source: `chat_type` id order (§3.1), component `type` key (§0.2), spectator visibility (§2.14),
`update_attributes` at pairing — vanilla sends it (§2.13), `login.onlineMode` source (§3.8).

Still UNVERIFIED — each needs client code, which the server-only reference tree does not contain:
* Client UI with `enforcesSecureChat = false` (toast/indicator), and whether unsigned `player_chat` shows a "Not Secure" marker.
* Visual difference between Linear and Stepped deltas for living entities.
* Whether the client strictly requires `update_attributes` for players (vanilla always sends it).
* Whether the client uses `swing_animation.duration` for remote players.
* `UPDATE_LIST_ORDER` sort direction on the client.
* Client behaviour if `add_entity` for a player precedes its `ADD_PLAYER` (vanilla never does this).

---

## Verification log

Re-checked against the 26.3 (protocol 777) server source and `generated/reports/packets.json` / `registries.json`.

* Confirmed unchanged: all packet ids; `player_info_update`/`_remove` actions and layouts; `add_entity`, LpVec3, delta /
  teleport / `entity_position_sync`; `rotate_head`, `remove_entities`, `animate`, `swing_animation`, `set_entity_motion`;
  entity-data serializer ids 0–43, player slots 0–20, flags, poses, skin parts; `client_information`, `player_input`,
  `player_command`, `attack`; all chat packet layouts (§3.1–§3.3, `ArgumentSignatures` max 8, names String(16)),
  `ChatTypeDecoration`, `server_data`, `login` field order, status JSON keys, `enforceSecureProfile`, last-seen validation.
* Corrected:
  - §2.7 tracker: base position / last-sent rotation are updated only when a packet was sent, by what it carries
    (not by `posChanged`/`rotSend`); the forced-motion flag is `syncVelocity` (cleared after sending).
  - §2.10 swing: server gating uses the Haste/Fatigue-modified duration; packet carries the unmodified value.
  - §2.12 player pose: fit/fallback rule spelled out.
  - §2.13 pairing: `update_attributes` is always sent for players (was "safe to omit").
  - §2.14 range: viewer view distance is clamped to [2, server view distance]; spectator visibility rule corrected.
  - §2.16 join: `server_data` is skipped for transferred connections / no status.
  - §3.1 FilterMask bitset encoding; `chat_type` id order resolved (alphabetical by path, `chat` = 0).
  - §3.4 4096 limit reason key, separate command throttler, singleplayer-owner exemption.
  - §3.6 optionality of status keys; §3.8 `onlineMode` source; §0.2 component `type` key resolved.
