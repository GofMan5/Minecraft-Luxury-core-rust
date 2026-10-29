//! Status protocol (docs/protocol/02).

use crate::EncodeError;
use bytes::BytesMut;

use crate::codec::{Decode, DecodeError, Encode, read_string, write_string};

super::common::ping_packets!(Status, status);

// port: net.minecraft.network.protocol.status.ClientboundStatusResponsePacket h=f4108472
/// `ServerStatus` JSON (`lenientJson(32767)`), kept as a tree. Objects keep insertion order, so
/// build it in `ServerStatus.CODEC` field order (description, players, version, favicon,
/// enforcesSecureChat) to match vanilla bytes.
// deviation: vanilla maps the JSON onto `ServerStatus` with lenient GSON; this parses strict JSON
// into a `serde_json::Value` and leaves the schema to the caller.
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::status::clientbound::STATUS_RESPONSE, name = "minecraft:status_response", state = Status, flow = Clientbound)]
pub struct StatusResponse {
    pub status: serde_json::Value,
}

impl Encode for StatusResponse {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_json(w, &self.status, 32767)?;
        Ok(())
    }
}

impl Decode for StatusResponse {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        read_json(r, 32767).map(|status| Self { status })
    }
}

// port: net.minecraft.network.codec.ByteBufCodecs#lenientJson h=0f7a5eed
pub(crate) fn read_json(r: &mut &[u8], max: usize) -> Result<serde_json::Value, DecodeError> {
    let s = read_string(r, max)?;
    let bad = || DecodeError::Invalid("Failed to parse JSON");
    if json_depth(&s) > GSON_NESTING_LIMIT {
        return Err(bad());
    }
    // serde_json's own cap (128) is below Gson's, so it is lifted; depth is bounded above and
    // the recursion gets a guaranteed stack via `stacker`.
    stacker::maybe_grow(1 << 20, 2 << 20, || {
        let mut de = serde_json::Deserializer::from_str(&s);
        de.disable_recursion_limit();
        let v =
            <serde_json::Value as serde::Deserialize>::deserialize(&mut de).map_err(|_| bad())?;
        de.end().map_err(|_| bad())?;
        Ok(v)
    })
}

/// `JsonReader.DEFAULT_NESTING_LIMIT`: 255 open arrays/objects pass, the 256th fails.
const GSON_NESTING_LIMIT: usize = 255;

/// Deepest `[`/`{` nesting outside string literals.
fn json_depth(s: &str) -> usize {
    let (mut depth, mut max, mut in_str, mut esc) = (0usize, 0, false, false);
    for b in s.bytes() {
        match (in_str, b) {
            (true, _) if esc => esc = false,
            (true, b'\\') => esc = true,
            (_, b'"') => in_str = !in_str,
            (false, b'[' | b'{') => {
                depth += 1;
                max = max.max(depth);
            }
            (false, b']' | b'}') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

pub(crate) fn write_json(
    w: &mut BytesMut,
    v: &serde_json::Value,
    max: usize,
) -> Result<(), EncodeError> {
    // Gson escapes U+2028/U+2029 even with HTML escaping off; they can only occur inside strings.
    let s = v
        .to_string()
        .replace('\u{2028}', r"\u2028")
        .replace('\u{2029}', r"\u2029");
    write_string(w, &s, max)?;
    Ok(())
}

// port: net.minecraft.network.protocol.status.ServerboundStatusRequestPacket h=948341d1
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::status::serverbound::STATUS_REQUEST, name = "minecraft:status_request", state = Status, flow = Serverbound)]
pub struct StatusRequest;

super::dispatch!(Serverbound, lux_data::packets::status::serverbound::COUNT {
    StatusRequest(StatusRequest),
    PingRequest(PingRequest),
});

super::dispatch!(Clientbound, lux_data::packets::status::clientbound::COUNT {
    StatusResponse(StatusResponse),
    PongResponse(PongResponse),
});
