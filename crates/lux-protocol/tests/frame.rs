//! Framing, compression envelope and encryption, end to end through `FrameWriter` → `FrameReader`.

use bytes::{Bytes, BytesMut};
use lux_protocol::codec::{decode_exact, read_varint, write_varint};
use lux_protocol::compression::deflate;
use lux_protocol::frame::{FrameError, FrameReader, FrameWriter, MAX_FRAME_BODY, PreparedFrame};
use lux_protocol::{Decode, Encode, Packet};
use proptest::prelude::*;

#[derive(Debug, Clone, PartialEq, Encode, Decode, Packet)]
#[packet(id = 0x2A, name = "test", state = Play, flow = Clientbound)]
struct Blob {
    #[varint]
    n: i32,
    data: Bytes,
}

fn blob(n: i32, len: usize) -> Blob {
    Blob {
        n,
        data: (0..len)
            .map(|i| (i * 31 % 251) as u8)
            .collect::<Vec<_>>()
            .into(),
    }
}

/// Frame body → packet.
fn unpack(body: &[u8]) -> Blob {
    let mut r = body;
    assert_eq!(read_varint(&mut r).unwrap(), Blob::ID);
    decode_exact(r).unwrap()
}

fn drain(r: &mut FrameReader) -> Vec<Blob> {
    let mut out = vec![];
    while let Some(b) = r.next_frame().unwrap() {
        out.push(unpack(&b));
    }
    out
}

#[test]
fn plain_frame_bytes() {
    let f = PreparedFrame::new(&Blob {
        n: 1,
        data: Bytes::from_static(b"hi"),
    })
    .unwrap();
    assert_eq!(
        &f.frame_for(None).unwrap()[..],
        &[5, 0x2A, 1, 2, b'h', b'i']
    );
    // below the threshold: VarInt(0) + raw
    assert_eq!(
        &f.frame_for(Some(256)).unwrap()[..],
        &[6, 0, 0x2A, 1, 2, b'h', b'i']
    );
    // at/above the threshold: VarInt(raw len) + zlib
    let c = f.frame_for(Some(5)).unwrap();
    let mut r = &c[..];
    let len = read_varint(&mut r).unwrap() as usize;
    assert_eq!(len, r.len());
    assert_eq!(read_varint(&mut r).unwrap(), 5);
    assert_eq!(r, &deflate(f.body())[..]);
}

#[test]
fn end_to_end_all_modes() {
    let secret: [u8; 16] = *b"0123456789abcdef";
    for threshold in [None, Some(0), Some(256)] {
        for encrypt in [false, true] {
            let (mut w, mut r) = (FrameWriter::new(), FrameReader::new());
            w.set_compression(threshold);
            r.set_compression(threshold);
            if encrypt {
                w.enable_encryption(&secret);
                r.enable_encryption(&secret);
            }
            let packets: Vec<Blob> = [0, 1, 255, 256, 3000, 70_000]
                .iter()
                .enumerate()
                .map(|(i, &l)| blob(i as i32, l))
                .collect();
            let mut wire = BytesMut::new();
            packets.iter().for_each(|p| w.write(p, &mut wire).unwrap());
            // feed in odd-sized chunks so headers and bodies split
            for c in wire.chunks(777) {
                r.push(c);
            }
            assert_eq!(
                drain(&mut r),
                packets,
                "threshold {threshold:?} encrypt {encrypt}"
            );
            assert!(r.next_frame().unwrap().is_none());
        }
    }
}

#[test]
fn encrypted_stream_is_continuous() {
    // the cipher is not reset between frames: two frames = one CFB8 stream over the concatenation
    let secret: [u8; 16] = core::array::from_fn(|i| i as u8);
    let (mut w, mut plain) = (FrameWriter::new(), BytesMut::new());
    w.enable_encryption(&secret);
    let mut enc = BytesMut::new();
    for p in [blob(1, 10), blob(2, 20)] {
        w.write(&p, &mut enc).unwrap();
        plain.extend_from_slice(&PreparedFrame::new(&p).unwrap().frame_for(None).unwrap());
    }
    let (mut whole, _) = lux_protocol::crypto::cipher_pair(&secret);
    whole.encrypt(&mut plain);
    assert_eq!(enc, plain);
}

#[test]
fn prepared_frame_reuse() {
    let p = blob(7, 1000);
    let f = PreparedFrame::new(&p).unwrap();
    let a = f.frame_for(Some(64)).unwrap();
    assert_eq!(a, f.frame_for(Some(64)).unwrap());
    // a different threshold reuses the same deflated stream
    assert_eq!(a, f.frame_for(Some(0)).unwrap());
    let (mut w1, mut w2) = (FrameWriter::new(), FrameWriter::new());
    w1.set_compression(Some(64));
    w2.enable_encryption(&[9; 16]);
    let (mut o1, mut o2) = (BytesMut::new(), BytesMut::new());
    w1.write_prepared(&f, &mut o1).unwrap();
    w2.write_prepared(&f, &mut o2).unwrap();
    assert_eq!(&o1[..], &a[..]);
    let mut r = FrameReader::new();
    r.enable_encryption(&[9; 16]);
    r.push(&o2);
    assert_eq!(drain(&mut r), vec![p]);
}

fn read_one(threshold: Option<u32>, wire: &[u8]) -> Result<Option<Bytes>, FrameError> {
    let mut r = FrameReader::new();
    r.set_compression(threshold);
    r.push(wire);
    r.next_frame()
}

fn frame(body: &[u8]) -> Vec<u8> {
    let mut w = BytesMut::new();
    write_varint(&mut w, body.len() as i32);
    w.extend_from_slice(body);
    w.to_vec()
}

fn envelope(declared: i32, payload: &[u8]) -> Vec<u8> {
    let mut w = BytesMut::new();
    write_varint(&mut w, declared);
    w.extend_from_slice(payload);
    frame(&w)
}

#[test]
fn reader_errors_and_waiting() {
    assert!(matches!(
        read_one(None, &[0x80, 0x80, 0x80]),
        Err(FrameError::HeaderTooWide)
    ));
    assert!(matches!(read_one(None, &[0x80, 0x80]), Ok(None)));
    assert!(matches!(
        read_one(None, &[0x00]),
        Err(FrameError::ZeroLength)
    ));
    assert!(matches!(read_one(None, &[]), Ok(None)));
    assert!(matches!(read_one(None, &[3, 1, 2]), Ok(None)));
    // the widest (3-byte) header is accepted
    assert!(matches!(read_one(None, &[0xff, 0xff, 0x7f, 1]), Ok(None)));

    let raw = vec![42u8; 300];
    let z = deflate(&raw);
    assert_eq!(
        &read_one(Some(256), &envelope(300, &z)).unwrap().unwrap()[..],
        &raw[..]
    );
    assert!(matches!(
        read_one(Some(256), &envelope(255, &deflate(&raw[..255]))),
        Err(FrameError::BelowThreshold {
            size: 255,
            threshold: 256
        })
    ));
    assert!(matches!(
        read_one(Some(256), &envelope(-1, &z)),
        Err(FrameError::BelowThreshold { size: -1, .. })
    ));
    assert!(matches!(
        read_one(Some(256), &envelope(8_388_609, &z)),
        Err(FrameError::TooLarge(8_388_609))
    ));
    assert!(matches!(
        read_one(Some(256), &envelope(301, &z)),
        Err(FrameError::SizeMismatch {
            actual: 300,
            declared: 301
        })
    ));
    // An over-long stream is truncated to the declared size, like vanilla.
    assert_eq!(
        &read_one(Some(256), &envelope(299, &z)).unwrap().unwrap()[..],
        &raw[..299]
    );
    assert!(matches!(
        read_one(Some(256), &envelope(300, b"garbage")),
        Err(FrameError::Inflate(_))
    ));
    // uncompressed envelope (declared 0) passes through regardless of size
    assert_eq!(
        &read_one(Some(1), &envelope(0, &raw)).unwrap().unwrap()[..],
        &raw[..]
    );
}

#[test]
fn jvm_zlib_vector() {
    // `java.util.zip.Deflater` (default level) over 600 bytes of i*7%13, from tests/jvm
    let h = "789c636067e460e264e662e166e5616318e58c72a8c3010074ab0e0c";
    let z: Vec<u8> = (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
        .collect();
    let raw: Vec<u8> = (0..600).map(|i| (i * 7 % 13) as u8).collect();
    assert_eq!(
        &read_one(Some(256), &envelope(600, &z)).unwrap().unwrap()[..],
        &raw[..]
    );
    // zlib-rs is not byte-identical to the JDK's zlib; any valid stream is accepted by the client
    let ours = deflate(&raw);
    assert_eq!(
        &read_one(Some(256), &envelope(600, &ours)).unwrap().unwrap()[..],
        &raw[..]
    );
    assert!(
        ours.len() <= z.len() + 8,
        "level 6 should not be much worse than Deflater"
    );
}

#[test]
fn writer_size_limits() {
    // uncompressed body over the 21-bit header limit
    let big = PreparedFrame::new(&blob(0, MAX_FRAME_BODY)).unwrap();
    assert!(matches!(
        big.frame_for(None),
        Err(FrameError::FrameTooLarge(_))
    ));
    // the same packet fits once compressed
    assert!(big.frame_for(Some(256)).is_ok());
    // over 8 MiB uncompressed is refused by the compressor
    let huge = PreparedFrame::new(&Blob {
        n: 0,
        data: vec![0; 8_388_608].into(),
    })
    .unwrap();
    assert!(matches!(
        huge.frame_for(Some(256)),
        Err(FrameError::PacketTooBig(_))
    ));
    // a failed write appends nothing and leaves the cipher untouched
    let mut w = FrameWriter::new();
    w.enable_encryption(&[1; 16]);
    let mut out = BytesMut::new();
    assert!(w.write_prepared(&big, &mut out).is_err());
    assert!(out.is_empty());
    w.write(&blob(3, 3), &mut out).unwrap();
    let mut r = FrameReader::new();
    r.enable_encryption(&[1; 16]);
    r.push(&out);
    assert_eq!(drain(&mut r), vec![blob(3, 3)]);
}

proptest! {
    #[test]
    fn prop_arbitrary_chunking(
        lens in proptest::collection::vec(0usize..600, 1..12),
        cuts in proptest::collection::vec(1usize..64, 1..200),
        threshold in proptest::option::of(0u32..400),
        key in proptest::option::of(any::<[u8; 16]>()),
    ) {
        let (mut w, mut r) = (FrameWriter::new(), FrameReader::new());
        w.set_compression(threshold);
        r.set_compression(threshold);
        if let Some(k) = &key {
            w.enable_encryption(k);
            r.enable_encryption(k);
        }
        let packets: Vec<Blob> = lens.iter().enumerate().map(|(i, &l)| blob(i as i32 - 3, l)).collect();
        let mut wire = BytesMut::new();
        packets.iter().for_each(|p| w.write(p, &mut wire).unwrap());
        let mut got = vec![];
        let (mut pos, mut i) = (0, 0);
        while pos < wire.len() {
            let n = cuts[i % cuts.len()].min(wire.len() - pos);
            r.push(&wire[pos..pos + n]);
            pos += n;
            i += 1;
            got.extend(drain(&mut r));
        }
        prop_assert_eq!(got, packets);
    }

    #[test]
    fn prop_reader_never_panics(wire: Vec<u8>, threshold in proptest::option::of(0u32..300)) {
        let mut r = FrameReader::new();
        r.set_compression(threshold);
        r.push(&wire);
        while let Ok(Some(_)) = r.next_frame() {}
    }

    #[test]
    fn prop_encrypted_reader_never_panics(wire: Vec<u8>, key: [u8; 16], threshold in proptest::option::of(0u32..300)) {
        let mut r = FrameReader::new();
        r.set_compression(threshold);
        r.enable_encryption(&key);
        r.push(&wire);
        while let Ok(Some(_)) = r.next_frame() {}
    }
}
