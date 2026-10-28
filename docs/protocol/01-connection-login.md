# 01 — Connection, framing, handshake, status and login (Java Edition 26.3, protocol 777)

| Item | Value |
|---|---|
| Game version (`version.name` in status, arg of version-mismatch messages) | `26.3` |
| Protocol version | `777` |
| World version | `5023` |
| Resource pack format | `97.1` |
| Data pack format | `121` |
| Runtime of the reference server | Java 25 |

This document covers everything from the TCP accept up to the switch to the **configuration** state (see `02-configuration.md`). It specifies:

- the frame format;
- compression;
- encryption;
- the handshake, including transfer;
- the legacy `0xFE` ping;
- status and ping/pong;
- every login packet;
- the login state machine;
- Mojang session authentication;
- offline-mode UUIDs.

Sources of truth:

- decompiled 26.3 server source in `mc-reference/vanilla/src/net/minecraft/...`. Paths below are relative to `net/minecraft/` unless stated.
- datagen report `mc-reference/vanilla/generated/reports/packets.json`, for packet ids.
- the bundled authlib jar (`com/mojang/authlib/...`, version 10.0.77), inspected as bytecode, for the session server.

The text describes behaviour in our own words and pseudo-code. It does not reproduce Java source. Anything not proven from source is marked **UNVERIFIED:**. Wire primitives (VarInt, String, UUID, Identifier, …) are specified fully in `00-primitives.md`. §1 here only repeats the parts and error strings that matter before configuration.

---

## 0. Packet id table (from `generated/reports/packets.json`)

| state | direction | id | name | §  |
|---|---|---|---|---|
| handshake | serverbound | `0x00` | `intention` | 5 |
| status | clientbound | `0x00` | `status_response` | 7.2 |
| status | clientbound | `0x01` | `pong_response` | 7.4 |
| status | serverbound | `0x00` | `status_request` | 7.1 |
| status | serverbound | `0x01` | `ping_request` | 7.3 |
| login | clientbound | `0x00` | `login_disconnect` | 8.1 |
| login | clientbound | `0x01` | `hello` | 8.2 |
| login | clientbound | `0x02` | `login_finished` | 8.3 |
| login | clientbound | `0x03` | `login_compression` | 8.4 |
| login | clientbound | `0x04` | `custom_query` | 8.5 |
| login | clientbound | `0x05` | `cookie_request` | 8.6 |
| login | serverbound | `0x00` | `hello` | 8.7 |
| login | serverbound | `0x01` | `key` | 8.8 |
| login | serverbound | `0x02` | `custom_query_answer` | 8.9 |
| login | serverbound | `0x03` | `login_acknowledged` | 8.10 |
| login | serverbound | `0x04` | `cookie_response` | 8.11 |

A packet id is a VarInt at the start of the (decompressed) frame body. An id that does not exist in the current state fails decoding with "Received unknown packet id N" (`network/codec/IdDispatchCodec.decode`). That error becomes a generic disconnect (§9.4).

---

## 1. Primitives used here (summary of `00-primitives.md`)

| type | wire form | limits / errors (source) |
|---|---|---|
| VarInt | LEB128, 7 bits per byte, low group first, `0x80` = continue, no zigzag | more than 5 bytes → `RuntimeException` "VarInt too big" (`network/VarInt.read`) |
| i64 / u16 / i32 | big-endian fixed width | — |
| bool | 1 byte; `0x00` false, anything else true on read | — |
| String(max) | VarInt **byte** length + UTF-8 bytes | `network/Utf8String.read`, all `DecoderException`. Byte length > `max*3` → "The received encoded string buffer length is longer than maximum allowed (L > M)". Byte length < 0 → "The received encoded string buffer length is less than zero! Weird string!". Byte length > readable bytes → "Not enough bytes in buffer, expected L, but got A". Decoded UTF-16 length > `max` → "The received string length is longer than maximum allowed (n > max)". On write (`EncoderException`): "String too big (was N characters, max M)" / "String too big (was B bytes encoded, max M)". Default `max` = 32767. |
| UUID | two big-endian i64, most significant first | `core/UUIDUtil.STREAM_CODEC` |
| Identifier | String(32767) `namespace:path`; namespace defaults to `minecraft` | namespace `[a-z0-9_.-]`, path `[a-z0-9/._-]`; violation → decode failure |
| byte[] (unbounded) | VarInt length + bytes | `FriendlyByteBuf.readByteArray()` caps the length at `readableBytes()`. A larger length fails with "ByteArray with size N is bigger than allowed M". A **negative length** passes that comparison but then fails on array allocation (`NegativeArraySizeException`), so it still ends in a generic disconnect (§9.4). Rust must reject it explicitly. |
| byte[] (max) | VarInt length + bytes | length > max → `DecoderException` "ByteArray with size N is bigger than allowed M" |
| Nullable<T> / Optional<T> | bool present + T | — |
| Component (JSON form) | String carrying a JSON text component | see each packet for its max |

Leftover bytes after a packet decodes trigger an `IOException` in `network/PacketDecoder.decode`: "Packet <state>/<type> (<Class>) was larger than I expected, found N bytes extra whilst reading packet <type>". That ends in a generic disconnect (§9.4). **A Rust decoder must reject any trailing bytes in every packet in this document.**

---

## 2. Framing

Sources: `network/Varint21FrameDecoder`, `network/Varint21LengthFieldPrepender`.

```
frame = VarInt(body_len) body[body_len]
```

`body` is either the packet (`VarInt id + fields`) or, once compression is on, the compressed envelope (§3).

Decode rules (`Varint21FrameDecoder.decode`):

| rule | behaviour |
|---|---|
| Header width | At most **3** VarInt bytes, which gives a 21-bit length. If all 3 bytes have `0x80` set → `CorruptedFrameException` "length wider than 21-bit". |
| Incomplete header | Fewer bytes than needed to finish the VarInt: wait for more data (reader index restored). |
| Zero length | `body_len == 0` → `CorruptedFrameException` "Frame length cannot be zero". |
| Incomplete body | Fewer than `body_len` bytes buffered: wait (reader index restored). |
| Max body | 2 097 151 bytes (`2^21 − 1`), implied by the header width. |

Encode rule (`Varint21LengthFieldPrepender.encode`): a length whose VarInt needs more than 3 bytes → `EncoderException` "Packet too large: size N is over 8". The server cannot send a frame body larger than 2 097 151 bytes.

Negative lengths cannot appear, because 3 VarInt bytes only encode 0..2^21−1.

---

## 3. Compression

Sources: `network/CompressionDecoder`, `network/CompressionEncoder`, `network/Connection.setupCompression`.

### 3.1 Envelope (after `login_compression`)

```
body = VarInt(data_len) payload
  data_len == 0  → payload is the raw packet (id + fields), uncompressed
  data_len  > 0  → payload is a zlib stream (RFC 1950, with header/adler32) that inflates to exactly data_len bytes
```

| constant | value | source |
|---|---|---|
| `MAXIMUM_UNCOMPRESSED_LENGTH` | 8 388 608 (8 MiB) | `CompressionDecoder` |
| `MAXIMUM_COMPRESSED_LENGTH` | 2 097 152, declared but **never used** (the frame limit already caps it at 2 097 151) | `CompressionDecoder` |
| default threshold | 256 (`network-compression-threshold`) | `server/dedicated/DedicatedServerProperties` |

### 3.2 Decoding (server reading client data), `CompressionDecoder.decode`

Pseudo-code:

```
data_len = read VarInt
if data_len == 0:
    pass the rest through unchanged        # no "should have been compressed" check
    return
if validateDecompressed:                   # true for the server (setupCompression(t, true))
    if data_len < threshold: fail "Badly compressed packet - size of <data_len> is below server threshold of <threshold>"
    if data_len > 8388608:   fail "Badly compressed packet - size of <data_len> is larger than protocol maximum of 8388608"
inflate rest into a buffer with capacity exactly data_len (inflater reset per packet)
if inflated size != data_len: fail "Badly compressed packet - actual length of uncompressed payload <n> is does not match declared size <data_len>"
```

The output buffer holds exactly `data_len` bytes, so the size check can only fire when the stream inflates to **fewer** bytes. A stream that would inflate to **more** than `data_len` is cut off silently at `data_len`, and the rest of the compressed input is discarded when the inflater resets. A corrupt zlib stream (a `DataFormatException`) also ends in a generic disconnect. Rust may reject over-long streams instead (stricter, and harmless to vanilla clients).

All failures are `DecoderException`, which becomes a generic disconnect (§9.4). Note the original typo "is does not match" in that message. Note also that a client may send a packet **below** the threshold with `data_len = 0`, and a packet **at or above** the threshold uncompressed with `data_len = 0`. Vanilla accepts both.

### 3.3 Encoding (server writing), `CompressionEncoder.encode`

```
n = uncompressed length (id + fields)
if n > 8388608: IllegalArgumentException "Packet too big (is <n>, should be less than 8388608)"
if n < threshold: write VarInt(0) + raw bytes
else:             write VarInt(n) + zlib deflate(raw)  (java.util.zip.Deflater default level, reset per packet)
```

The compressed result must still fit the 21-bit frame (§2).

### 3.4 When compression switches on

Source: `server/network/ServerLoginPacketListenerImpl.verifyLoginAndFinishConnectionSetup`.

1. It runs on the server thread during login `tick()`, in state `VERIFYING`, **after** the ban/whitelist/full checks (§10.3) pass.
2. If `threshold >= 0` and the connection is not in-memory (singleplayer), the server sends `login_compression(threshold)` **uncompressed**. That packet goes inside the encryption layer if encryption is on.
3. The send carries a completion action that calls `setupCompression(threshold, validate = true)`. The action runs on the Netty event loop right after that packet is written, so **every later packet in both directions uses the envelope** (§3.1).
4. Then comes the duplicate-login check and, eventually, `login_finished`. `login_finished` is the first compressed packet.

`setupCompression(t, v)` (`Connection`):

- if `t >= 0`, it reconfigures the existing `decompress`/`compress` handlers, or inserts them after `splitter` and after `prepender`;
- if `t < 0`, it removes both.

Threshold `0` compresses every packet. A negative threshold means "never send `login_compression`".

**UNVERIFIED:** whether the vanilla client checks the threshold value it receives. The client source is not in the reference tree.

---

## 4. Encryption

Sources:

- `util/Crypt`;
- `network/CipherDecoder`, `network/CipherEncoder`, `network/CipherBase`;
- `network/Connection.setEncryptionKey`;
- `ServerLoginPacketListenerImpl.handleHello` / `handleKey`;
- `server/MinecraftServer` (key pair creation).

### 4.1 Algorithms

| item | value | source |
|---|---|---|
| Server key pair | RSA, 1024-bit, generated once at server start | `Crypt.generateKeyPair` |
| Public key on the wire | X.509 `SubjectPublicKeyInfo`, DER bytes (`PublicKey.getEncoded()`) | `ClientboundHelloPacket` |
| RSA padding | `"RSA"` transformation = RSA/ECB/PKCS1Padding (PKCS#1 v1.5, type 2). Each ciphertext is 128 bytes. | `Crypt.decryptUsingKey` / `cipherData` |
| Shared secret | the RSA-decrypted bytes, used directly as an AES key (`SecretKeySpec(bytes, "AES")`) | `Crypt.decryptByteToSecretKey` |
| Stream cipher | `"AES/CFB8/NoPadding"`. **IV = the key bytes.** One cipher per direction, never reset, fed with `update()` as a continuous stream. | `Crypt.getCipher`, `CipherBase` |
| Verify token ("challenge") | 4 bytes: a random `int` from `RandomSource.create()` as big-endian bytes, made once per login listener (in its constructor) | `ServerLoginPacketListenerImpl.<init>` |

**Secret length.** The vanilla client sends 16 bytes (AES-128). The server does not check the length itself, but the IV must be 16 bytes. Checked against the bundled JDK 25:

- a secret that is not 16 bytes makes cipher init throw `InvalidAlgorithmParameterException` "Wrong IV length: must be 16 bytes long";
- an empty secret throws `IllegalArgumentException` "Empty key".

`Crypt` wraps both in `CryptException`. `handleKey` then raises `IllegalStateException("Protocol error")`, which leads to the generic disconnect `disconnect.genericReason` / "Internal Exception: java.lang.IllegalStateException: Protocol error" (§9.4). **Rust: require exactly 16 bytes.**

### 4.2 Exactly when it turns on

1. In online mode, the server sends clientbound `hello` **in plaintext** (§8.2) and moves to state `KEY`.
2. The client sends serverbound `key` **in plaintext** (§8.8).
3. `handleKey` runs on the Netty thread:
   1. The state must be `KEY`, otherwise "Unexpected key packet".
   2. RSA-decrypt the challenge and compare it with the stored 4 bytes. A decryption failure counts as a mismatch. Mismatch → `IllegalStateException` "Protocol error".
   3. RSA-decrypt the secret into an AES key. Failure → "Protocol error".
   4. Compute the server-hash digest (§11.2).
   5. Set the state to `AUTHENTICATING`.
   6. Build both ciphers and call `Connection.setEncryptionKey`. That inserts `decrypt` before `splitter` and `encrypt` before `prepender`.
   7. Start the authenticator thread (§11).
4. From step 3.6 on, **every byte in both directions is AES/CFB8-encrypted**, including frame headers. The first encrypted server packet is a `login_disconnect` (on failure) or `login_compression` / `login_finished` (on success).

Offline mode skips this section completely; no encryption is ever set up.

---

## 5. Handshake (`intention`, handshake SB `0x00`)

Source: `network/protocol/handshake/ClientIntentionPacket`, `ClientIntent`, `server/network/ServerHandshakePacketListenerImpl`.

| field | type | notes |
|---|---|---|
| protocol_version | VarInt | client's protocol; must equal 777 for login/transfer |
| host | String(255) | server address the client typed. The server never uses it. |
| port | u16 (unsigned short) | ignored by the server |
| intent | VarInt | `1` STATUS, `2` LOGIN, `3` TRANSFER. Any other value → `IllegalArgumentException` "Unknown connection intent: N" → generic disconnect. |

`intention` is a **terminal** packet. After it decodes, the inbound pipeline is unconfigured until the listener installs the next protocol. If a second packet arrives before that, it fails with "Pipeline has no inbound protocol configured, can't process packet X" (`network/UnconfiguredPipelineHandler`). In practice the switch is immediate.

Handling (`handleIntention`):

| intent | behaviour |
|---|---|
| STATUS | Outbound protocol becomes status. If `enable-status` is true and the server has a status object → install the status listener (§7). Otherwise disconnect with `disconnect.ignoring_status_request` **without sending a packet**, because status has no disconnect packet. **The protocol version is not checked for status.** |
| LOGIN | `beginLogin(packet, transferred = false)` |
| TRANSFER | If `accepts-transfers` is false: outbound protocol becomes login, send `login_disconnect` with `multiplayer.disconnect.transfers_disabled`, then close. Otherwise `beginLogin(packet, transferred = true)`. |

`beginLogin`:

1. Outbound protocol becomes login.
2. If `protocol_version != 777`:
   - `< 754` → reason `multiplayer.disconnect.outdated_client` with arg `"26.3"`;
   - otherwise → `multiplayer.disconnect.incompatible` with arg `"26.3"`.

   Send `login_disconnect`, then close.
3. Otherwise install the login listener, remembering the `transferred` flag (it is passed to configuration through `CommonListenerCookie`).

---

## 6. Legacy server-list ping (`0xFE`)

Source: `server/network/LegacyQueryHandler`, `LegacyProtocolUtils`. The handler is installed only when `enable-status` is true. It sits before `splitter`, so it sees the raw first bytes of the connection.

Detection, on the **first** read of a connection:

| bytes received | result |
|---|---|
| first byte ≠ `0xFE` | not legacy: remove the handler and pass the bytes on to the modern pipeline |
| `FE` and nothing more | legacy v0 (Beta 1.8–1.3) |
| `FE 01` and nothing more | legacy v1 (1.4–1.5) |
| `FE 01 FA` + legacy string `"MC|PingHost"` + u16 `rest_len` + u8 `proto` + legacy string `host` + i32 `port` | legacy v1 (1.6). `rest_len` must equal the remaining readable bytes (checked right after reading it), `proto >= 73`, `port <= 65535`. Bytes left after `port` are **not** checked; vanilla still answers. |
| anything else, or any parse exception | not legacy: reset, remove the handler, pass the bytes on |

A legacy string is an i16 char count followed by UTF-16BE code units.

Response: byte `0xFF` + u16 char count + UTF-16BE chars, written straight to the socket, unframed and unencrypted. The connection then closes.

| version | payload string |
|---|---|
| v0 | `<motd>§<online>§<max>` |
| v1 | `§1` NUL `127` NUL `<version name>` NUL `<motd>` NUL `<online>` NUL `<max>` (NUL = U+0000) |

Note that v1 always advertises protocol `127`, not 777.

---

## 7. Status state

Sources:

- `server/network/ServerStatusPacketListenerImpl`;
- `network/protocol/status/*`;
- `network/protocol/ping/*`;
- `network/protocol/status/ServerStatus`;
- `server/MinecraftServer` (status rebuild).

### 7.1 `status_request` (status SB `0x00`)

| field | type | notes |
|---|---|---|
| — | — | empty body |

The first request is answered with `status_response`. A **second** request closes the connection with `multiplayer.status.request_handled`; status has no disconnect packet, so nothing is sent.

### 7.2 `status_response` (status CB `0x00`)

| field | type | notes |
|---|---|---|
| json | String(32767) | `ServerStatus` serialized with Gson (`lenientJson`, HTML escaping disabled). Decoding (either side) parses with the same codec; a parse failure → `DecoderException` "Failed to parse JSON". |

JSON shape (`ServerStatus.CODEC`). Every top-level field is optional and lenient: an invalid value is treated as absent.

```json
{
  "description": <text component>,          // server sends its motd; default motd = "A Minecraft Server"
  "players": {
    "max": <int>,
    "online": <int>,
    "sample": [ { "id": "<dashed uuid>", "name": "<string>" } ]   // optional, default []
  },
  "version": { "name": "26.3", "protocol": 777 },
  "favicon": "data:image/png;base64,<base64>",                     // optional
  "enforcesSecureChat": <bool>                                     // optional, default false
}
```

Server details:

| item | rule | source |
|---|---|---|
| Rebuild | The status object is rebuilt at most every 5 s (5 000 000 000 ns) on the server tick. | `MinecraftServer.tickServer` / `buildServerStatus` |
| Player sample | At most 12 entries. Take a contiguous slice of the online list starting at a random offset, then shuffle it. A player whose client options disallow listing becomes `{"id":"00000000-0000-0000-0000-000000000000","name":"Anonymous Player"}`. With `hide-online-players=true`, the sample is empty. | `MinecraftServer.buildPlayerStatus` |
| Favicon | Bytes of `server-icon.png`, which must be 64×64 PNG, base64-encoded with prefix `data:image/png;base64,`. When decoding, `"\n"` is stripped first. A wrong prefix → "Unknown format", bad base64 → "Malformed base64 server icon". | `ServerStatus.Favicon` |
| enforcesSecureChat | `enforce-secure-profile && online-mode && services can validate profile keys` (`DedicatedServer.enforceSecureProfile`) | `MinecraftServer.buildServerStatus` |

### 7.3 `ping_request` (status SB `0x01`)

| field | type | notes |
|---|---|---|
| time | i64 | opaque; the client uses a millisecond timestamp |

### 7.4 `pong_response` (status CB `0x01`)

| field | type | notes |
|---|---|---|
| time | i64 | echo of `ping_request.time` |

After sending the pong, the server closes the connection with reason `multiplayer.status.request_handled` (no packet). The ping is answered even if no `status_request` came first.

---

## 8. Login packets

Sources: `network/protocol/login/*`, `network/protocol/cookie/*`.

### 8.1 `login_disconnect` (login CB `0x00`)

| field | type | notes |
|---|---|---|
| reason | String(262144) carrying a JSON text component | Encoded through `ComponentSerialization` as lenient JSON (`ClientboundLoginDisconnectPacket`). This is JSON, **not** NBT; play/configuration disconnects use NBT. |

The vanilla server sends it in these places:

- from `ServerLoginPacketListenerImpl.disconnect`;
- from `ServerHandshakePacketListenerImpl` (version mismatch, transfers disabled);
- from `Connection.exceptionCaught`, while the outbound protocol is login.

### 8.2 `hello` (login CB `0x01`), "encryption request"

| field | type | notes |
|---|---|---|
| server_id | String(20) | Vanilla always sends `""` (empty). Written with the default max 32767, read with max 20. The client feeds it into the digest (§11.2). |
| public_key | byte[] | RSA public key, X.509 DER (162 bytes for 1024-bit) |
| challenge | byte[] | verify token, 4 bytes (§4.1) |
| should_authenticate | bool | `true` when the server will call `hasJoined`. Vanilla sends this packet only when it authenticates, so the value is always `true`. |

**UNVERIFIED:** what the vanilla client does with `should_authenticate = false`. Presumably it skips the session `join` POST but still enables encryption. The client source is absent.

### 8.3 `login_finished` (login CB `0x02`), "login success"

| field | type | notes |
|---|---|---|
| uuid | UUID | profile id (Mojang id, or offline v3 UUID §12) |
| name | String(16) | profile name. In online mode this is the **requested** name (§11.4), not the one in the session JSON. |
| property_count | VarInt | ≤ 16. More → "N elements exceeded max size of: 16" (`ByteBufCodecs.readCount`). |
| properties[i].name | String(64) | e.g. `textures` |
| properties[i].value | String(32767) | base64 |
| properties[i].has_signature | bool | — |
| properties[i].signature | String(1024) | present only if `has_signature` |
| session_id | UUID | `ServerConnectionListener.getSessionId()`. A random UUID, created lazily and shared by all live connections, then reset to null when no connections remain. |

**UNVERIFIED:** what the client uses `session_id` for. It is not consumed by the server side. Rust can generate one random UUID per "busy period" like vanilla does, or just a random UUID per server start.

`login_finished` is terminal. After writing it, the outbound pipeline is unconfigured until `login_acknowledged` arrives and switches to configuration (§10.5).

### 8.4 `login_compression` (login CB `0x03`), "set compression"

| field | type | notes |
|---|---|---|
| threshold | VarInt | compression threshold. Timing and semantics are in §3.4. |

### 8.5 `custom_query` (login CB `0x04`), "login plugin request"

| field | type | notes |
|---|---|---|
| transaction_id | VarInt | echoed in the answer |
| channel | Identifier | — |
| data | remaining bytes | raw, no length prefix. At most 1 048 576 bytes, else "Payload may not be larger than 1048576 bytes". |

Vanilla never sends this packet.

### 8.6 `cookie_request` (login CB `0x05`)

| field | type | notes |
|---|---|---|
| key | Identifier | cookie name |

Same packet type as in configuration/play (`network/protocol/cookie/ClientboundCookieRequestPacket`). Vanilla never sends it during login; the transfer/cookie API is for plugins and proxies.

### 8.7 `hello` (login SB `0x00`), "login start"

| field | type | notes |
|---|---|---|
| name | String(16) | requested username |
| profile_id | UUID | client's profile id. Read and **ignored** by the server. |

### 8.8 `key` (login SB `0x01`), "encryption response"

| field | type | notes |
|---|---|---|
| encrypted_secret | byte[] | RSA/PKCS#1 v1.5 ciphertext of the 16-byte AES secret (128 bytes for RSA-1024) |
| encrypted_challenge | byte[] | RSA ciphertext of the 4-byte verify token |

Both arrays are read with the "rest of buffer" bound (§1). Rust should require exactly 128 bytes each (the RSA modulus size) and reject anything else.

### 8.9 `custom_query_answer` (login SB `0x02`), "login plugin response"

| field | type | notes |
|---|---|---|
| transaction_id | VarInt | from the matching `custom_query` |
| payload | rest of packet | Written by the client as Nullable(bytes): a bool, then the raw rest. The vanilla **server decoder skips every remaining byte** (no structure check) and keeps a fixed "payload discarded" marker (not null). More than 1 048 576 remaining bytes → `IllegalArgumentException` "Payload may not be larger than 1048576 bytes". |

Since vanilla never sends `custom_query`, any `custom_query_answer` closes the connection (§10.4).

### 8.10 `login_acknowledged` (login SB `0x03`)

| field | type | notes |
|---|---|---|
| — | — | empty body. Terminal packet: the client switches to configuration after sending it. |

### 8.11 `cookie_response` (login SB `0x04`)

| field | type | notes |
|---|---|---|
| key | Identifier | — |
| has_payload | bool | — |
| payload | byte[] (max 5120) | present only if `has_payload`. Over 5120 → "ByteArray with size N is bigger than allowed 5120". |

Unsolicited in vanilla, so it closes the connection (§10.4).

---

## 9. Pipeline and connection lifecycle

### 9.1 Handler order

Sources: `server/network/ServerConnectionListener.startTcpServerListener` (`initChannel`), `network/Connection.configureSerialization`, `Connection.configurePacketHandler`.

At accept time, from the socket inwards:

| # | name | role |
|---|---|---|
| 1 | (socket option) | `TCP_NODELAY` set to true; failures ignored |
| 2 | `timeout` | `ReadTimeoutHandler(30)`: **30 s** without any inbound byte → `disconnect.timeout` |
| 3 | `legacy_query` | §6. Present only if `enable-status`; removes itself after the first read. |
| 4 | `splitter` | frame decoder (§2) |
| 5 | (flow control) | Netty `FlowControlHandler` |
| 6 | `decoder` | packet decoder for the current inbound protocol (starts at handshake). While unconfigured, the slot holds `inbound_config`. |
| 7 | `prepender` | frame encoder (§2) |
| 8 | `encoder` | packet encoder for the current outbound protocol. At accept time the slot holds the unconfigured `outbound_config` handler; `encoder` replaces it when the handshake listener sets the outbound protocol. |
| 9 | `hackfix` | outbound protocol hand-off helper |
| 10 | `packet_handler` | the `Connection`. If `rate-limit > 0` it is a `RateKickingConnection` (§9.5). |

Inserted later:

- `decrypt` before `splitter` and `encrypt` before `prepender` (§4.2);
- `decompress` after `splitter` and `compress` after `prepender` (§3.4).

Resulting data flow:

```
inbound : socket → decrypt → splitter → decompress → decoder → packet_handler
outbound: packet → encoder → compress → prepender → encrypt → socket
```

### 9.2 Protocol switching

- Terminal packets: handshake `intention`, login `login_finished` (CB) and `login_acknowledged` (SB).
- After one of them, the matching direction is replaced by an "unconfigured" handler until the listener sets the next protocol (`network/ProtocolSwapHandler`, `UnconfiguredPipelineHandler`).
- An inbound terminal packet also turns channel auto-read **off**; the next inbound protocol setup turns it back on. No further client bytes are decoded until the listener has picked the next protocol.
- Traffic in that window fails with "Pipeline has no inbound protocol configured, can't process packet X" / "Pipeline has no outbound protocol configured, can't process packet X".
- Setting the outbound protocol also sets `sendLoginDisconnect = (protocol == LOGIN)`. It decides which disconnect packet `exceptionCaught` uses.

### 9.3 Sending

`Connection.send`:

- If the channel is open: flush the queued packets, then write.
- Otherwise: queue the send in `pendingActions`.
- Writes happen on the event loop.
- A send may carry a completion action. It **always** runs once the write completes, whether it succeeded or failed. On failure, `exceptionCaught` is also fired with the write error.
- `login_compression` → `setupCompression` uses such an action, and so do "send disconnect packet, then close" flows.

### 9.4 Error handling (`Connection.exceptionCaught`)

| cause | result |
|---|---|
| any `SkipPacketException` (decoder or encoder variant) | logged; the packet is dropped; the connection stays open. The encoder throws the skip variant only for packets marked skippable; any other encode failure is a normal fault. |
| Netty `TimeoutException` (the 30 s read timeout) | reason `disconnect.timeout`. The channel closes **directly**: no disconnect packet, no read-only step. |
| anything else | reason `disconnect.genericReason` with arg `"Internal Exception: " + <exception toString>` |

Nothing happens if the channel is already closed. For a non-timeout fault:

- **First fault, server side** (the connection's sending direction is clientbound):
  1. send `login_disconnect` (when `sendLoginDisconnect`) or the common `disconnect` packet, with a completion action that closes the channel with the reason;
  2. mark the connection read-only.
- **First fault, client side**: close with the reason, then mark the connection read-only.
- **Second fault** while handling the first: close with the reason only.

Other lifecycle reasons:

| event | reason |
|---|---|
| socket closed by the peer (`channelInactive`) | `disconnect.endOfStream` |
| a packet arrives before a listener exists | `IllegalStateException` "Received a packet before the packet listener was initialized" |
| server executor rejected the task (shutting down) | `multiplayer.disconnect.server_shutdown` |
| packet type does not match the listener (`ClassCastException`) | `multiplayer.disconnect.invalid_packet` |
| `connection.tick()` threw on the server thread (`ServerConnectionListener.tick`) | the common `disconnect` packet with the literal text `Internal server error`, then close and mark read-only |

### 9.5 Rate limiting (`network/RateKickingConnection`, `Connection.tickSecond`)

- Enabled when `rate-limit > 0` (default 0, off).
- Every 20 ticks the received-packet average updates as `avg = count + 0.75 * (avg − count)`, i.e. `lerp(0.75, count, avg)`, and the counters reset.
- If `avg > rate-limit`:
  1. send the **common** `disconnect` packet (not `login_disconnect`, even during login) with `disconnect.exceeded_packet_rate`;
  2. close and mark read-only.

---

## 10. Login state machine

Source: `server/network/ServerLoginPacketListenerImpl`.

States: `HELLO` → (`KEY` → `AUTHENTICATING`) → `VERIFYING` → (`WAITING_FOR_DUPE_DISCONNECT`) → `PROTOCOL_SWITCHING` → `ACCEPTED`. A `NEGOTIATING` state exists but is never entered.

### 10.1 `handleHello` (Netty thread)

1. The state must be `HELLO`, otherwise `IllegalStateException` "Unexpected hello packet".
2. Check the name with `StringUtil.isValidPlayerName`:
   - length ≤ 16;
   - no char with code ≤ 32 (space, controls) or ≥ 127 (DEL and all non-ASCII).

   Failure → `IllegalStateException` "Invalid characters in username" → generic disconnect. **An empty name passes this check.**
3. Choose the next step:

   | case | next state | packet sent / profile |
   |---|---|---|
   | integrated server, name equals the singleplayer owner ignoring case | `VERIFYING` | the server's own singleplayer profile, used as-is (its id and name, not §12) |
   | `online-mode` and not in-memory | `KEY` | clientbound `hello("", publicKeyDER, challenge, true)` |
   | otherwise (offline mode) | `VERIFYING` | profile `(OfflineUUID(name), name)` (§12) |

### 10.2 `handleKey` (Netty thread)

See §4.2. Afterwards the state is `AUTHENTICATING` and the thread "User Authenticator #N" runs §11:

| result of `hasJoinedServer` | action |
|---|---|
| profile returned | profile = result, state → `VERIFYING` |
| null (not authenticated) | integrated server: offline profile and `VERIFYING`. Dedicated: disconnect `multiplayer.disconnect.unverified_username`. |
| `AuthenticationUnavailableException` | integrated server: offline profile and `VERIFYING`. Dedicated: disconnect `multiplayer.disconnect.authservers_down`. |

### 10.3 `tick()` (server thread, once per server tick)

```
if state == VERIFYING:          verifyLoginAndFinishConnectionSetup(profile)
if state == WAITING_FOR_DUPE_DISCONNECT and no online player has this profile id:
                                finishLoginAndWaitForClient(profile)
if tick++ == 600:               disconnect("multiplayer.disconnect.slow_login")      # 30 s at 20 TPS
```

`verifyLoginAndFinishConnectionSetup(profile)`:

1. `PlayerList.canPlayerLogin(address, nameAndId)`. The first match is the reason:
   1. name/UUID ban → `multiplayer.disconnect.banned.reason` (arg: ban reason). If the ban has an expiry, `multiplayer.disconnect.banned.expiration` (arg: date) is appended.
   2. whitelist on and the profile is neither op nor whitelisted → `multiplayer.disconnect.not_whitelisted`.
   3. IP ban → `multiplayer.disconnect.banned_ip.reason`, plus `multiplayer.disconnect.banned_ip.expiration` if it expires.
   4. online count ≥ `max-players` and the profile cannot bypass the limit → `multiplayer.disconnect.server_full`.

   A non-null reason → `disconnect(reason)`, stop.
2. Compression (§3.4).
3. `PlayerList.disconnectAllPlayersWithProfile(id)`: every online player with the same UUID is kicked with `multiplayer.disconnect.duplicate_login`.
   - If any were kicked → state `WAITING_FOR_DUPE_DISCONNECT`.
   - Otherwise → `finishLoginAndWaitForClient(profile)`.

`finishLoginAndWaitForClient(profile)`: state → `PROTOCOL_SWITCHING`, then send `login_finished(profile, sessionId)`.

`disconnect(reason)`: send `login_disconnect(reason)`, then close the connection. Exceptions are logged and swallowed.

### 10.4 Unexpected packets

| packet | handling |
|---|---|
| `custom_query_answer` | `disconnect(multiplayer.disconnect.unexpected_query_response)` |
| `cookie_response` | `disconnect(multiplayer.disconnect.unexpected_query_response)` |
| `hello` not in `HELLO` | "Unexpected hello packet" → generic disconnect |
| `key` not in `KEY` | "Unexpected key packet" → generic disconnect |
| `login_acknowledged` not in `PROTOCOL_SWITCHING` | "Unexpected login acknowledgement packet" → generic disconnect |

### 10.5 `handleLoginAcknowledgement`

1. The state must be `PROTOCOL_SWITCHING`.
2. Set the outbound protocol to configuration.
3. Build `CommonListenerCookie.createInitial(profile, transferred)`.
4. Install the configuration listener as the inbound protocol (see `02-configuration.md`).
5. Call `startConfiguration()` on it.
6. Set the state to `ACCEPTED`.

### 10.6 Sequence diagrams

Online mode (threshold 256):

```
C → S  [plain] handshake/intention(777, host, port, 2)
C → S  [plain] login/hello(name, uuid)
S → C  [plain] login/hello("", pubkeyDER, token4, true)
       client: secret16 = random; hash = mcHexDigest("" + secret16 + pubkeyDER); POST session join(hash)
C → S  [plain] login/key(RSA(secret16), RSA(token4))
       ---- AES/CFB8 on, both directions, from here ----
       server thread: GET hasJoined(username, serverId=hash[, ip])
S → C  [enc]   login/login_compression(256)
       ---- zlib envelope on, both directions, from here ----
S → C  [enc+z] login/login_finished(uuid, name, properties, sessionId)
C → S  [enc+z] login/login_acknowledged
       → configuration state
```

Offline mode: the same, minus the clientbound `hello`, the `key` packet and encryption. After `login/hello` the server goes straight to `login_compression` and then `login_finished`.

---

## 11. Mojang session authentication

Sources (authlib 10.0.77):

- `com/mojang/authlib/services/MinecraftServicesSessionService.hasJoinedServer`;
- `MinecraftServicesEnvironment`, `HttpDiscoveryService`, `minecraft/client/MinecraftClient`;
- `services/response/HasJoinedMinecraftServerResponse`, `ProfileAction`, `ProfileActionType`;
- `services/request/JoinMinecraftServerRequest`.

Also `util/Crypt.digestData` and `ServerLoginPacketListenerImpl.handleKey`.

### 11.1 Endpoint

The session URL is resolved through a discovery service:

| environment | discovery URL |
|---|---|
| `prod` (default) | `https://discovery.minecraftservices.com/minecraft/client` |
| `staging` | `https://discovery-staging.minecraftservices.com/minecraft/client` |

The environment is overridable with the JVM properties `minecraft.api.env` and `minecraft.api.discovery.host`. In production the "session"/"verify" endpoint resolves to:

```
GET https://sessionserver.mojang.com/session/minecraft/hasJoined?username=<name>&serverId=<hash>[&ip=<addr>]
```

**UNVERIFIED:** the discovery document itself is fetched at runtime and not in the reference tree. The concrete URL above is the well-known live value. Rust should hardcode it (configurable) rather than implement discovery. If discovery reports the services offline, or has no `session`/`verify` endpoint, authlib treats that as "service unavailable" (→ `authservers_down`).

Query parameters:

- built from a hash map;
- each key and value is `URLEncoder`-encoded as UTF-8 (`application/x-www-form-urlencoded`, space → `+`);
- joined as `k=v` with `&`;
- appended to the URL with `?`, or with `&` if the endpoint URL already has a query (`HttpDiscoveryService.buildQuery` / `concatenateURL`);
- parameter order is unspecified, since the server must not depend on it.

| param | value |
|---|---|
| `username` | the name from login `hello` |
| `serverId` | the digest string (§11.2) |
| `ip` | client IP as a textual address (`InetAddress.getHostAddress`, no port, IPv6 in full form). Sent **only** when `prevent-proxy-connections=true` and the remote address is an IP socket address. |

HTTP details (`MinecraftClient`): GET, 5000 ms connect timeout and 5000 ms read timeout. The request runs on a dedicated thread per login. Status ≥ 400 becomes an HTTP error. Otherwise the body is read as UTF-8; an empty body gives null, anything else is parsed with Gson.

### 11.2 Server hash ("serverId" digest)

```
sha1 = SHA-1( ISO_8859_1(server_id) || shared_secret || public_key_DER )   # server_id is "" in vanilla
hex  = signed_big_endian_bigint(sha1).to_string(radix 16)                 # Java BigInteger(byte[]).toString(16)
```

Rendering rules:

- read the 20 bytes as a **two's-complement signed** big-endian integer;
- if negative, print `-` followed by the hex of its absolute value;
- lowercase;
- **no leading zeros** (the output may be shorter than 40 digits).

Test vectors (SHA-1 of the ASCII name only, checked with Java `BigInteger`):

| input | hex |
|---|---|
| `Notch` | `4ed1f46bbe04bc756bcb17c0c7ce3e4632f06a48` |
| `jeb_` | `-7c9d5b0044c130109a5d7b5fb5c317c02b4e28c1` |
| `simon` | `88e16a1019277b15d58faf0541e11910eb756f6` |

### 11.3 Response JSON (`HasJoinedMinecraftServerResponse`)

HTTP 200 with:

```json
{
  "id": "<32 hex chars, undashed UUID>",
  "name": "<string>",
  "properties": [ { "name": "textures", "value": "<base64>", "signature": "<base64, optional>" } ],
  "profileActions": [ { "updateType": "FORCED_NAME_CHANGE" } ]
}
```

| field | notes |
|---|---|
| `id` | undashed UUID; the dashed form is also parsed by authlib's UUID adapter. Missing → treated as "not joined". |
| `name` | **ignored**. The resulting profile takes the name from the request. |
| `properties` | list of `{name, value, signature?}`. The legacy object/map form `{name: [values]}` is also accepted. Missing → empty. |
| `profileActions` | list of `{ "updateType": <ProfileActionType> }`, values `FORCED_NAME_CHANGE`, `USING_BANNED_SKIN`. The JSON key is `updateType`; the Java field `type` is renamed with `@SerializedName`. Returned to the caller; the vanilla login path does not act on it. |

Signatures are **not** verified by `hasJoinedServer`. They are forwarded verbatim in `login_finished`.

### 11.4 Result mapping

| HTTP outcome | `hasJoinedServer` returns | login result (§10.2) |
|---|---|---|
| 200 with `id` | `ProfileResult(GameProfile(id, requested_name, properties), actions)` | success |
| 2xx/3xx with an empty body (e.g. 204), or a body without `id` | null | `multiplayer.disconnect.unverified_username` |
| 4xx, or a body that is not valid JSON | null | `multiplayer.disconnect.unverified_username` |
| connect/read I/O error, timeout, HTTP ≥ 500, or discovery unavailable | throws `AuthenticationUnavailableException` | `multiplayer.disconnect.authservers_down` |

### 11.5 Client side (context only)

The client posts `JoinMinecraftServerRequest {accessToken, selectedProfile, serverId}` to the "session"/"join" endpoint before it sends `key`. The live endpoint is `POST https://sessionserver.mojang.com/session/minecraft/join`.

**UNVERIFIED:**

- the exact JSON field encoding (for example, whether `selectedProfile` is undashed);
- the live join URL, which is the well-known value and is not in the source.

The server never makes this call.

---

## 12. Offline-mode UUID

Source: `core/UUIDUtil.createOfflinePlayerUUID` / `createOfflineProfile`.

```
uuid = UUID.nameUUIDFromBytes(UTF-8("OfflinePlayer:" + name))
     = MD5(bytes) with byte[6] = (byte[6] & 0x0f) | 0x30    # version 3
                       byte[8] = (byte[8] & 0x3f) | 0x80    # IETF variant
```

There is no namespace UUID; this is Java's `nameUUIDFromBytes`, not RFC 4122 §4.3 with a namespace. The name is case-sensitive as received. The offline profile has no properties.

| name | UUID |
|---|---|
| `Notch` | `b50ad385-829d-3141-a216-7e7d7539ba7f` |
| `jeb_` | `a762f560-4fce-3236-812a-b80efff0b62b` |
| `Steve` | `5627dd98-e6be-3c21-b8a8-e92344183641` |

---

## 13. Reject list (what a conforming server closes the connection for)

| # | condition | vanilla error / reason |
|---|---|---|
| 1 | frame header has 3 continuation bytes | "length wider than 21-bit" |
| 2 | frame length 0 | "Frame length cannot be zero" |
| 3 | VarInt over 5 bytes anywhere | "VarInt too big" |
| 4 | unknown packet id for the state | "Received unknown packet id N" |
| 5 | trailing bytes after a packet | "…was larger than I expected, found N bytes extra…" |
| 6 | string too long / bad length | `Utf8String` messages (§1) |
| 7 | compressed `data_len` < threshold or > 8 MiB | "Badly compressed packet - …" |
| 8 | inflated size ≠ `data_len`, or a zlib error | "Badly compressed packet - actual length…" / `DataFormatException` |
| 9 | unknown handshake intent | "Unknown connection intent: N" |
| 10 | protocol ≠ 777 on login/transfer | `multiplayer.disconnect.outdated_client` / `multiplayer.disconnect.incompatible` |
| 11 | transfer intent with `accepts-transfers=false` | `multiplayer.disconnect.transfers_disabled` |
| 12 | second `status_request` | `multiplayer.status.request_handled` |
| 13 | invalid username | "Invalid characters in username" |
| 14 | packet out of order in login | "Unexpected hello/key/login acknowledgement packet" |
| 15 | wrong verify token, RSA failure, secret length ≠ 16 | "Protocol error" |
| 16 | session server: not joined / down | `multiplayer.disconnect.unverified_username` / `multiplayer.disconnect.authservers_down` |
| 17 | ban, whitelist, IP ban, full | §10.3 keys |
| 18 | any `custom_query_answer` / `cookie_response` not requested | `multiplayer.disconnect.unexpected_query_response` |
| 19 | login not finished within 600 ticks | `multiplayer.disconnect.slow_login` |
| 20 | no bytes for 30 s | `disconnect.timeout` |
| 21 | packet rate over `rate-limit` | `disconnect.exceeded_packet_rate` |
| 22 | `cookie_response` payload > 5120 | "ByteArray with size N is bigger than allowed 5120" |
| 23 | `custom_query_answer` body > 1 MiB | "Payload may not be larger than 1048576 bytes" |
| 24 | negative byte-array length | vanilla fails on allocation (`NegativeArraySizeException`), which gives a generic disconnect; Rust must reject it explicitly |

Generic-reason rows reach the client as `disconnect.genericReason` with "Internal Exception: <exception>". This applies to rows 1–9, 13–15 and 22–24. It is wrapped in `login_disconnect` during login, and no packet is sent during handshake/status.

---

## 14. Relevant server properties (`server/dedicated/DedicatedServerProperties` defaults)

| property | default | used in |
|---|---|---|
| `server-port` | 25565 | listener |
| `online-mode` | true | §10.1, §11 |
| `prevent-proxy-connections` | false | §11.1 `ip` param |
| `network-compression-threshold` | 256 | §3 |
| `enable-status` | true | §5, §6, §7 |
| `hide-online-players` | false | §7.2 |
| `motd` | `A Minecraft Server` | §6, §7.2 |
| `max-players` | 20 | §7.2, §10.3 |
| `rate-limit` | 0 (off) | §9.5 |
| `enforce-secure-profile` | true | §7.2 |
| `accepts-transfers` | false | §5 |

---

## 15. UNVERIFIED items

1. Whether the vanilla client validates the `login_compression` threshold (negative values, or values bigger than the server's own frame limit).
2. Client behaviour on clientbound `hello` with `should_authenticate = false`.
3. What the client does with `login_finished.session_id`.
4. The exact JSON encoding of the client's session `join` POST, and the live join URL.
5. The discovery-resolved `hasJoined` URL. The well-known live value is given; the discovery document is not in the reference tree.

---

## Verification log

Re-derived against the decompiled 26.3 server source, `generated/reports`, and authlib 10.0.77 (decompiled locally, outside the repo). All packet ids, field orders, types, max lengths, enum values, handshake intents and property defaults matched. Corrections:

- §1 / §13 row 24: negative byte-array lengths **are** rejected by vanilla (array allocation fails, generic disconnect). They are not unchecked.
- §3.2: inflated output longer than `data_len` is silently truncated. Only a short payload triggers the "does not match" error.
- §6: leftover bytes after `port` in a 1.6 legacy ping are not checked. Only `rest_len == readable` is.
- §7.2: "Failed to parse JSON" is the codec's `DecoderException` on any decode, not client-only.
- §8.2: `server_id` is written with max 32767 and read with max 20.
- §8.9: the server keeps a "payload discarded" marker, not null.
- §9.1: the outbound slot starts as `outbound_config` (unconfigured), and `encoder` replaces it. An unconfigured inbound slot is `inbound_config`.
- §9.2: an inbound terminal packet disables auto-read until the next inbound protocol is set.
- §9.3: a send's completion action always runs after the write completes. On failure, `exceptionCaught` fires as well (not "instead").
- §9.4: rewrote the fault handling:
  - a timeout closes directly, with no packet;
  - the disconnect-packet path is gated on the connection being server-side, not on "outbound set up";
  - client side: close, then read-only;
  - double fault: close only;
  - any `SkipPacketException` is dropped.
- §10.1: the integrated-server owner gets the server's own singleplayer profile, not an offline profile.
- §11:
  - the query is joined with `?` (or `&` if the endpoint already has one);
  - empty body → null, invalid JSON → null (`unverified_username`);
  - a discovery outage counts as `authservers_down`;
  - no retries.
  
  Confirmed: `ip` only when given, 5 s/5 s timeouts, ≥ 500 → unavailable, 4xx → null, `updateType` key, both `ProfileActionType` values, discovery URLs, and the `minecraft.api.env` / `minecraft.api.discovery.host` properties.

Open questions (§15), resolved as implementation decisions:

- Items 1–4 stay UNVERIFIED, because the client source is absent. They don't affect the server, which only sends `login_compression` with threshold ≥ 0, always sends `should_authenticate = true`, and a random `session_id`.
- Item 3: use one random UUID per server start (vanilla regenerates it after the server goes idle; the server never reads it back).
- Item 5: hardcode `https://sessionserver.mojang.com/session/minecraft/hasJoined` as a config value. No discovery.
- Rate-limit kick during login: vanilla sends the play-state `disconnect`, which a login-state client cannot decode. Rust should send `login_disconnect` instead.
- `prevent-proxy-connections`: opt-in, adds the `ip` param. Transfer/cookie/custom_query: vanilla rejects them all; expose them only as a proxy/plugin hook. Usernames: keep the vanilla rules (≤ 16 chars, chars 33–126, empty allowed), with an optional strict mode.
