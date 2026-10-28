//! Pre-Netty server-list ping (`0xFE`), sans-IO (docs/protocol/01-connection-login.md §1).
//! The server answers once and closes; anything not recognised goes to the modern pipeline.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegacyPing {
    /// Beta 1.8 – 1.3: a lone `0xFE`.
    V0,
    /// 1.4 – 1.5: `0xFE 0x01`.
    V1,
    /// 1.6: `0xFE 0x01 0xFA "MC|PingHost" …`. Answered like `V1`.
    V1_6 {
        protocol: u8,
        host: String,
        port: i32,
    },
}

// port: net.minecraft.server.network.LegacyQueryHandler#channelRead h=2e60265a
/// Classifies the first bytes of a connection. `None` = not a legacy ping: hand the same
/// bytes to `FrameReader`.
pub fn decode(buf: &[u8]) -> Option<LegacyPing> {
    let r = &mut &buf[..];
    if u8_(r)? != 0xFE {
        return None;
    }
    if r.is_empty() {
        return Some(LegacyPing::V0);
    }
    if u8_(r)? != 0x01 {
        return None;
    }
    if r.is_empty() {
        return Some(LegacyPing::V1);
    }
    custom_payload(r)
}

// port: net.minecraft.server.network.LegacyQueryHandler#readCustomPayloadPacket h=91138e74
fn custom_payload(r: &mut &[u8]) -> Option<LegacyPing> {
    if u8_(r)? != 0xFA || string(r)? != "MC|PingHost" {
        return None;
    }
    let size = u16::from_be_bytes(n(r)?) as usize;
    if size != r.len() {
        return None;
    }
    let protocol = u8_(r)?;
    if protocol < 73 {
        return None;
    }
    let host = string(r)?;
    let port = i32::from_be_bytes(n(r)?);
    // trailing bytes after the port are not checked, as vanilla
    (port <= 65535).then_some(LegacyPing::V1_6 {
        protocol,
        host,
        port,
    })
}

fn n<const N: usize>(r: &mut &[u8]) -> Option<[u8; N]> {
    let (h, t) = r.split_first_chunk::<N>()?;
    *r = t;
    Some(*h)
}

fn u8_(r: &mut &[u8]) -> Option<u8> {
    n::<1>(r).map(|[b]| b)
}

/// i16 UTF-16 unit count + UTF-16BE. A negative count fails, as Java's out-of-bounds read.
fn string(r: &mut &[u8]) -> Option<String> {
    let len = usize::try_from(i16::from_be_bytes(n(r)?)).ok()?;
    let bytes = r.get(..len * 2)?;
    *r = &r[len * 2..];
    Some(
        char::decode_utf16(bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])))
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect(),
    )
}

// port: net.minecraft.server.network.LegacyQueryHandler#sendFlushAndClose h=88d7f84f
/// The kick packet to send before closing: `0xFF`, u16 UTF-16 length, UTF-16BE text.
pub fn encode_response(
    ping: &LegacyPing,
    version: &str,
    motd: &str,
    online: i32,
    max: i32,
) -> Vec<u8> {
    let text = match ping {
        LegacyPing::V0 => format!("{motd}\u{a7}{online}\u{a7}{max}"),
        LegacyPing::V1 | LegacyPing::V1_6 { .. } => {
            format!("\u{a7}1\u{0}127\u{0}{version}\u{0}{motd}\u{0}{online}\u{0}{max}")
        }
    };
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = vec![0xFF];
    out.extend((units.len() as u16).to_be_bytes()); // writeShort truncates, as vanilla
    out.extend(units.iter().flat_map(|u| u.to_be_bytes()));
    out
}
