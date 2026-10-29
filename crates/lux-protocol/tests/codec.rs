//! Primitive codecs: reference vectors (taken from the vanilla jar via `tests/jvm`), round-trips
//! and limits.

use bytes::{Bytes, BytesMut};
use lux_protocol::codec::*;
use lux_protocol::{Decode, DecodeError, Encode, EncodeError};
use proptest::prelude::*;
use uuid::Uuid;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn enc<T: Encode>(v: &T) -> String {
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    hex(&w)
}

fn roundtrip<T: Encode + Decode + PartialEq + std::fmt::Debug>(v: T) {
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    assert_eq!(decode_exact::<T>(&w).unwrap(), v);
}

#[test]
fn varint_vectors() {
    for (v, h) in [
        (0, "00"),
        (1, "01"),
        (2, "02"),
        (127, "7f"),
        (128, "8001"),
        (255, "ff01"),
        (25565, "ddc701"),
        (2097151, "ffff7f"),
        (2097152, "80808001"),
        (i32::MAX, "ffffffff07"),
        (-1, "ffffffff0f"),
        (i32::MIN, "8080808008"),
    ] {
        assert_eq!(enc(&VarInt(v)), h, "{v}");
        assert_eq!(decode_exact::<VarInt>(&unhex(h)).unwrap(), VarInt(v));
        assert_eq!(varint_size(v), h.len() / 2);
    }
}

#[test]
fn varlong_vectors() {
    for (v, h) in [
        (0, "00"),
        (1, "01"),
        (127, "7f"),
        (128, "8001"),
        (i32::MAX as i64, "ffffffff07"),
        (i64::MAX, "ffffffffffffffff7f"),
        (-1, "ffffffffffffffffff01"),
        (i32::MIN as i64, "80808080f8ffffffff01"),
        (i64::MIN, "80808080808080808001"),
    ] {
        assert_eq!(enc(&VarLong(v)), h, "{v}");
        assert_eq!(decode_exact::<VarLong>(&unhex(h)).unwrap(), VarLong(v));
    }
}

#[test]
fn varint_malformed() {
    // the 5th byte's high bits are shifted out, as vanilla does
    assert_eq!(
        decode_exact::<VarInt>(&unhex("ffffffff7f")).unwrap(),
        VarInt(-1)
    );
    assert_eq!(
        decode_exact::<VarInt>(&unhex("8080808070")).unwrap(),
        VarInt(0)
    );
    assert!(matches!(
        VarInt::decode(&mut &unhex("8080808080")[..]),
        Err(DecodeError::VarIntTooLong)
    ));
    assert!(matches!(
        VarLong::decode(&mut &unhex("80808080808080808080")[..]),
        Err(DecodeError::VarIntTooLong)
    ));
    assert!(matches!(
        VarInt::decode(&mut &unhex("80")[..]),
        Err(DecodeError::Eof)
    ));
    assert!(matches!(
        decode_exact::<VarInt>(&unhex("0000")),
        Err(DecodeError::Trailing(1))
    ));
}

#[test]
fn string_vectors() {
    for (s, h) in [
        ("", "00"),
        ("hello", "0568656c6c6f"),
        ("é€", "05c3a9e282ac"),
        ("😀x", "05f09f988078"),
    ] {
        assert_eq!(enc(&s.to_owned()), h);
        assert_eq!(decode_exact::<String>(&unhex(h)).unwrap(), s);
    }
}

#[test]
fn string_malformed_utf8_matches_jdk() {
    // (bytes, decoded UTF-16) from `new String(bytes, UTF_8)`
    for (b, u) in [
        ("ff", "fffd"),
        ("c3", "fffd"),
        ("e282", "fffd"),
        ("f09f98", "fffd"),
        ("eda080", "fffd"), // JDK: one replacement for an encoded surrogate (Rust's lossy gives three)
        ("c0af", "fffdfffd"),
        ("f4908080", "fffdfffdfffdfffd"),
        ("61ff62e2ff", "0061fffd0062fffdfffd"),
    ] {
        let mut w = BytesMut::new();
        write_varint(&mut w, b.len() as i32 / 2);
        w.extend_from_slice(&unhex(b));
        let s = decode_exact::<String>(&w).unwrap();
        let got: String = s.encode_utf16().map(|x| format!("{x:04x}")).collect();
        assert_eq!(got, u, "{b}");
    }
}

#[test]
fn string_limits_in_utf16_units() {
    // 3 supplementary chars = 6 UTF-16 units, 12 bytes
    let s = "😀😀😀".to_owned();
    let mut w = BytesMut::new();
    s.encode_limited(&mut w, 6).unwrap();
    assert_eq!(String::decode_limited(&mut &w[..], 6).unwrap(), s);
    assert!(matches!(
        String::decode_limited(&mut &w[..], 5),
        Err(DecodeError::TooLarge {
            what: "decoded string",
            len: 6
        })
    ));
    // byte length > max*3 is rejected before reading the body (the body is absent here)
    let mut w = BytesMut::new();
    write_varint(&mut w, 16);
    assert!(matches!(
        String::decode_limited(&mut &w[..], 5),
        Err(DecodeError::TooLarge {
            what: "encoded string buffer",
            len: 16
        })
    ));
    let mut w = BytesMut::new();
    write_varint(&mut w, -1);
    assert!(matches!(
        String::decode(&mut &w[..]),
        Err(DecodeError::Invalid(_))
    ));
    // a huge declared length with no body must not allocate or panic
    let mut w = BytesMut::new();
    write_varint(&mut w, 98301);
    assert!(matches!(String::decode(&mut &w[..]), Err(DecodeError::Eof)));
}

#[test]
fn string_encode_over_limit_fails() {
    assert!(matches!(
        "😀😀😀".to_owned().encode_limited(&mut BytesMut::new(), 5),
        Err(EncodeError::TooLarge {
            what: "string",
            len: 6,
            max: 5
        })
    ));
}

#[test]
fn collection_and_byte_array_limits() {
    let v = vec![1i32, 2, 3];
    let mut w = BytesMut::new();
    v.encode_limited(&mut w, 3).unwrap();
    assert_eq!(hex(&w), "03000000010000000200000003");
    assert_eq!(Vec::<i32>::decode_limited(&mut &w[..], 3).unwrap(), v);
    assert!(matches!(
        Vec::<i32>::decode_limited(&mut &w[..], 2),
        Err(DecodeError::TooLarge {
            what: "collection",
            len: 3
        })
    ));
    // huge count, no elements: Eof without a huge allocation
    let mut w = BytesMut::new();
    write_varint(&mut w, i32::MAX);
    assert!(matches!(
        Vec::<u8>::decode(&mut &w[..]),
        Err(DecodeError::Eof)
    ));

    let b = Bytes::from_static(b"abcd");
    let mut w = BytesMut::new();
    b.encode_limited(&mut w, 4).unwrap();
    assert_eq!(hex(&w), "0461626364");
    assert!(matches!(
        Bytes::decode_limited(&mut &w[..], 3),
        Err(DecodeError::TooLarge {
            what: "byte array",
            len: 4
        })
    ));
    assert_eq!(Bytes::decode(&mut &w[..]).unwrap(), b);
    let mut w = BytesMut::new();
    write_varint(&mut w, -5);
    assert!(matches!(
        Bytes::decode(&mut &w[..]),
        Err(DecodeError::Invalid(_))
    ));
}

#[test]
fn collection_and_byte_array_encode_over_limit_fail() {
    assert!(matches!(
        vec![0u32; 4].encode_limited(&mut BytesMut::new(), 3),
        Err(EncodeError::TooLarge {
            what: "collection",
            len: 4,
            max: 3
        })
    ));
    assert!(matches!(
        Bytes::from_static(b"abcd").encode_limited(&mut BytesMut::new(), 3),
        Err(EncodeError::TooLarge {
            what: "byte array",
            len: 4,
            max: 3
        })
    ));
}

#[test]
fn uuid_option_fixed() {
    let u = Uuid::from_u128(0x0011_2233_4455_6677_8899_aabb_ccdd_eeff);
    assert_eq!(enc(&u), "00112233445566778899aabbccddeeff");
    roundtrip(u);
    assert_eq!(enc(&Some(5u8)), "0105");
    assert_eq!(enc(&None::<u8>), "00");
    assert_eq!(decode_exact::<Option<u8>>(&unhex("0207")).unwrap(), Some(7)); // any non-zero is true
    assert_eq!(enc(&[1u8, 2, 3]), "010203");
    assert_eq!(enc(&[1.0f32, -2.0]), "3f800000c0000000");
    roundtrip([0.5f32, 1.0, -0.0, 3.25]);
}

#[test]
fn optional_varint() {
    assert_eq!(enc(&OptionalVarInt(None)), "00");
    assert_eq!(enc(&OptionalVarInt(Some(0))), "01");
    assert_eq!(enc(&OptionalVarInt(Some(-1))), "00"); // vanilla wraps -1 + 1 to "empty"
    assert_eq!(enc(&OptionalVarInt(Some(i32::MAX))), "8080808008");
    assert_eq!(
        decode_exact::<OptionalVarInt>(&unhex("8080808008")).unwrap(),
        OptionalVarInt(Some(i32::MAX))
    );
}

#[test]
fn angle_vectors() {
    // (float bits, packDegrees as unsigned byte)
    for (bits, b) in [
        (0x0u32, 0u8),
        (0x3fb40000, 1),
        (0x42b40000, 64),
        (0xc2b40000, 192),
        (0x43340000, 128),
        (0x43b3f333, 255),
        (0x43b40000, 0),
        (0xbdcccccd, 255),
        (0x44342000, 0),
        (0x501502f9, 255),
        (0xd01502f9, 0),
        (0x7fc00000, 0),
    ] {
        assert_eq!(
            Angle::from_degrees(f32::from_bits(bits)).0 as u8,
            b,
            "{bits:x}"
        );
    }
    for (b, bits) in [
        (-128i8, 0xc3340000u32),
        (-91, 0xc2fff000),
        (-54, 0xc297e000),
        (-17, 0xc1bf4000),
        (20, 0x41e10000),
        (57, 0x42a05000),
        (94, 0x43043000),
    ] {
        assert_eq!(Angle(b).degrees().to_bits(), bits);
    }
}

#[test]
fn lpvec3_vectors() {
    // (input bits, encoding, decoded bits) from LpVec3.write/read
    let cases = [
        ("0,0,0", "00", "0,0,0"),
        ("3eb0c6f7a0b5ed8d,0,0", "00", "0,0,0"),
        (
            "3fe0000000000000,bfd0000000000000,3ff0000000000000",
            "f9fffffcbffe",
            "3fe0004001000400,bfd0004001000400,3ff0000000000000",
        ),
        (
            "4008000000000000,c000000000000000,3ff8000000000000",
            "f3ffbffe5557",
            "4008000000000000,c000000000000000,3ff8006001800600",
        ),
        (
            "4010000000000000,0,0",
            "f4ff7ffeffff01",
            "4010000000000000,0,0",
        ),
        (
            "c0314ccccccccccd,405900a3d70a3d71,3f50624dd2f1a9fc",
            "4da87ffffd7519",
            "c0314c7d31f4c7d4,4059007a01e807a0,0",
        ),
        (
            "41cdcd6500000000,c1cdcd6500000000,4008000000000000",
            "f4ff7ffe000380e59a77",
            "41cdcd6500000000,c1cdcd6500000000,0",
        ),
        (
            "426d1a94a2000000,0,0",
            "f7ff7ffeffffffffffff0f",
            "420ffffffff80000,0,0",
        ),
        (
            "7ff8000000000000,3ff0000000000000,7ff0000000000000",
            "fffffffcfffdffffffff0f",
            "0,0,420ffffffff80000",
        ),
        (
            "3fbf9acffa7eb6bf,3fe4f0329802c0a5,bfeff7ced916872b",
            "313f0021a77e",
            "3fbf9c7e71f9c7e0,3fe4f053c14f053c,bfeff7ffdfff7ffe",
        ),
    ];
    let parse = |s: &str| -> [f64; 3] {
        let v: Vec<f64> = s
            .split(',')
            .map(|x| f64::from_bits(u64::from_str_radix(x, 16).unwrap()))
            .collect();
        [v[0], v[1], v[2]]
    };
    for (input, e, out) in cases {
        assert_eq!(enc(&LpVec3(parse(input))), e, "{input}");
        let back = decode_exact::<LpVec3>(&unhex(e)).unwrap().0;
        // compare bits but treat -0.0 == 0.0 (Java's toHexString prints "0" for +0.0 only)
        assert_eq!(
            back.map(|x| if x == 0.0 { 0 } else { x.to_bits() }),
            parse(out).map(|x| x.to_bits()),
            "{input}"
        );
    }
}

#[test]
fn bitset_forms() {
    // (bits, toByteArray, toLongArray as BE words)
    for (bits, bytes, longs) in [
        (&[][..], "", ""),
        (&[0][..], "01", "0000000000000001"),
        (&[7][..], "80", "0000000000000080"),
        (&[8][..], "0001", "0000000000000100"),
        (&[63][..], "0000000000000080", "8000000000000000"),
        (
            &[64][..],
            "000000000000000001",
            "00000000000000000000000000000001",
        ),
        (
            &[0, 5, 64, 130][..],
            "2100000000000000010000000000000004",
            "000000000000002100000000000000010000000000000004",
        ),
    ] {
        let mut s = BitSet::default();
        bits.iter().for_each(|&i| s.set(i, true));
        assert_eq!(hex(&s.to_bytes()), bytes);
        let mut w = BytesMut::new();
        s.encode_bytes(&mut w).unwrap();
        assert_eq!(BitSet::decode_bytes(&mut &w[..]).unwrap(), s);
        let words = longs.len() / 16;
        assert_eq!(enc(&s), format!("{words:02x}{longs}"));
        roundtrip(s.clone());
        assert_eq!(BitSet::from_bytes(&unhex(bytes)), s);
    }
    let mut s = BitSet::default();
    s.set(9, true);
    let mut w = BytesMut::new();
    s.encode_fixed(&mut w, 20).unwrap();
    assert_eq!(hex(&w), "000200");
    assert_eq!(BitSet::decode_fixed(&mut &w[..], 20).unwrap(), s);
    s.set(9, false);
    assert!(s.is_empty());
    // long-array count larger than the buffer is rejected up front
    let mut w = BytesMut::new();
    write_varint(&mut w, 1000);
    assert!(matches!(
        BitSet::decode(&mut &w[..]),
        Err(DecodeError::TooLarge { .. })
    ));
}

#[test]
fn bitset_fixed_overflow_fails() {
    let mut s = BitSet::default();
    s.set(20, true);
    assert!(matches!(
        s.encode_fixed(&mut BytesMut::new(), 20),
        Err(EncodeError::TooLarge {
            what: "BitSet",
            len: 21,
            max: 20
        })
    ));
}

proptest! {
    #[test]
    fn prop_varint(v: i32) {
        roundtrip(VarInt(v));
        prop_assert_eq!(enc(&VarInt(v)).len() / 2, varint_size(v));
    }

    #[test]
    fn prop_varlong(v: i64) { roundtrip(VarLong(v)); }

    #[test]
    fn prop_numbers(a: i8, b: u16, c: i32, d: i64, e: u64, f: bool, g in any::<f64>().prop_filter("NaN", |x| !x.is_nan())) {
        roundtrip(a); roundtrip(b); roundtrip(c); roundtrip(d); roundtrip(e); roundtrip(f); roundtrip(g);
    }

    #[test]
    fn prop_string(s in "\\PC{0,64}") { roundtrip(s); }

    #[test]
    fn prop_composites(v: Vec<Option<i16>>, b: Vec<u8>, u: u128, o: Option<i32>) {
        roundtrip(v);
        roundtrip(Bytes::from(b));
        roundtrip(Uuid::from_u128(u));
        roundtrip(OptionalVarInt(o.filter(|&x| x != -1)));
    }

    #[test]
    fn prop_bitset(bits in proptest::collection::vec(0usize..300, 0..20)) {
        let mut s = BitSet::default();
        bits.iter().for_each(|&i| s.set(i, true));
        roundtrip(s.clone());
        let mut w = BytesMut::new();
        s.encode_fixed(&mut w, 300).unwrap();
        prop_assert_eq!(w.len(), 38);
        prop_assert_eq!(BitSet::decode_fixed(&mut &w[..], 300).unwrap(), s);
    }

    #[test]
    fn prop_lpvec3_error(x in -1e6f64..1e6, y in -1e6f64..1e6, z in -1e6f64..1e6) {
        // each component is within half a quantisation step (scale / 32766) of the input
        let m = x.abs().max(y.abs()).max(z.abs());
        let mut w = BytesMut::new();
        LpVec3([x, y, z]).encode(&mut w).unwrap();
        let back = decode_exact::<LpVec3>(&w).unwrap().0;
        let step = m.ceil() * 2.0 / 32766.0;
        for (a, b) in [x, y, z].iter().zip(back) {
            prop_assert!(m < 3.1e-5 && b == 0.0 || (a - b).abs() <= step / 2.0 * 1.0001, "{a} -> {b}");
        }
    }

    #[test]
    fn prop_decode_never_panics(b: Vec<u8>) {
        let _ = String::decode(&mut &b[..]);
        let _ = Vec::<String>::decode(&mut &b[..]);
        let _ = BitSet::decode(&mut &b[..]);
        let _ = LpVec3::decode(&mut &b[..]);
        let _ = Option::<Bytes>::decode(&mut &b[..]);
    }
}
