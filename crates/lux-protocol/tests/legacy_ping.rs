//! Pre-Netty `0xFE` ping: request classification and response bytes.

use lux_protocol::legacy_ping::{LegacyPing, decode, encode_response};

fn utf16be(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn str16(s: &str) -> Vec<u8> {
    let mut v = (s.encode_utf16().count() as i16).to_be_bytes().to_vec();
    v.extend(utf16be(s));
    v
}

/// What a 1.6 client sends: FE 01 FA "MC|PingHost", u16 size, u8 protocol, host, i32 port.
fn ping16(protocol: u8, host: &str, port: i32) -> Vec<u8> {
    let mut body = vec![protocol];
    body.extend(str16(host));
    body.extend(port.to_be_bytes());
    let mut v = vec![0xFE, 0x01, 0xFA];
    v.extend(str16("MC|PingHost"));
    v.extend((body.len() as u16).to_be_bytes());
    v.extend(body);
    v
}

#[test]
fn requests() {
    assert_eq!(decode(&[0xFE]), Some(LegacyPing::V0));
    assert_eq!(decode(&[0xFE, 0x01]), Some(LegacyPing::V1));
    let p = ping16(78, "localhost", 25565);
    #[rustfmt::skip]
    let head = [
        0xFE, 0x01, 0xFA, 0x00, 0x0B,
        0x00, 0x4D, 0x00, 0x43, 0x00, 0x7C, 0x00, 0x50, 0x00, 0x69, 0x00, 0x6E, 0x00, 0x67,
        0x00, 0x48, 0x00, 0x6F, 0x00, 0x73, 0x00, 0x74, // "MC|PingHost"
        0x00, 0x19, 0x4E, 0x00, 0x09, // size 25, protocol 78, host length 9
    ];
    assert_eq!(&p[..head.len()], &head);
    assert_eq!(&p[p.len() - 4..], &[0x00, 0x00, 0x63, 0xDD]);
    assert_eq!(
        decode(&p),
        Some(LegacyPing::V1_6 {
            protocol: 78,
            host: "localhost".into(),
            port: 25565
        })
    );
    // bytes after the port are ignored as long as the size covers them
    let mut t = p.clone();
    t[28] += 2;
    t.extend([1, 2]);
    assert!(matches!(decode(&t), Some(LegacyPing::V1_6 { .. })));
}

#[test]
fn not_legacy() {
    assert_eq!(decode(&[]), None);
    assert_eq!(decode(&[0x10, 0x00]), None); // a modern handshake frame
    assert_eq!(decode(&[0xFE, 0x02]), None);
    assert_eq!(decode(&[0xFE, 0x01, 0xFB]), None);
    assert_eq!(decode(&ping16(72, "h", 1)), None); // protocol < 73
    assert_eq!(decode(&ping16(78, "h", 65536)), None); // port out of range
    let mut p = ping16(78, "h", 1);
    p.pop(); // size no longer matches
    assert_eq!(decode(&p), None);
    let mut p = ping16(78, "h", 1);
    p[6] = b'X'; // channel name differs
    assert_eq!(decode(&p), None);
    let mut p = vec![0xFE, 0x01, 0xFA];
    p.extend((-1i16).to_be_bytes());
    assert_eq!(decode(&p), None);
}

#[test]
fn responses() {
    let v0 = encode_response(&LegacyPing::V0, "26.3", "A Minecraft Server", 3, 20);
    let mut expect = vec![0xFF, 0x00, 0x17];
    expect.extend(utf16be("A Minecraft Server\u{a7}3\u{a7}20"));
    assert_eq!(v0, expect);

    let v1 = encode_response(&LegacyPing::V1, "26.3", "motd", 0, 20);
    let mut expect = vec![0xFF, 0x00, 0x15];
    expect.extend(utf16be("\u{a7}1\u{0}127\u{0}26.3\u{0}motd\u{0}0\u{0}20"));
    assert_eq!(v1, expect);
    let v16 = LegacyPing::V1_6 {
        protocol: 78,
        host: "x".into(),
        port: 1,
    };
    assert_eq!(encode_response(&v16, "26.3", "motd", 0, 20), v1);
}

proptest::proptest! {
    #[test]
    fn prop_decode_never_panics(tail: Vec<u8>, prefix in 0usize..4) {
        let mut b = [0xFE, 0x01, 0xFA][..prefix].to_vec();
        b.extend(tail);
        let _ = decode(&b);
    }
}
