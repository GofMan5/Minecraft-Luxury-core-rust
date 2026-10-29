//! Network NBT codecs (docs/protocol/00 §14.6).

use bytes::BytesMut;
use lux_nbt::{CompoundTag, NbtAccounter, Tag};
use lux_protocol::codec::decode_exact;
use lux_protocol::codec::nbt::{OptionalCompound, Trusted, read_nbt, write_nbt};
use lux_protocol::{Decode, DecodeError, Encode, EncodeError};

fn bytes<T: Encode>(v: &T) -> Vec<u8> {
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    w.to_vec()
}

fn compound() -> CompoundTag {
    let mut c = CompoundTag::new();
    c.insert("a", Tag::Int(7));
    c.insert("s", Tag::String("hi".into()));
    c
}

#[test]
fn nameless_root_vector() {
    // compound id, then entries (no root name), then End
    let mut c = CompoundTag::new();
    c.insert("a", Tag::Byte(1));
    assert_eq!(bytes(&c), [0x0a, 0x01, 0x00, 0x01, b'a', 0x01, 0x00]);
    assert_eq!(bytes(&Tag::Int(5)), [0x03, 0, 0, 0, 5]);
}

#[test]
fn round_trips() {
    let c = compound();
    let t = Tag::Compound(c.clone());
    assert_eq!(decode_exact::<Tag>(&bytes(&t)).unwrap(), t);
    assert_eq!(decode_exact::<CompoundTag>(&bytes(&c)).unwrap(), c);
    assert_eq!(
        decode_exact::<Trusted<Tag>>(&bytes(&Trusted(t.clone()))).unwrap(),
        Trusted(t)
    );
    let tc = Trusted(c.clone());
    assert_eq!(
        decode_exact::<Trusted<CompoundTag>>(&bytes(&tc)).unwrap(),
        tc
    );
    for o in [OptionalCompound(None), OptionalCompound(Some(c))] {
        assert_eq!(decode_exact::<OptionalCompound>(&bytes(&o)).unwrap(), o);
    }
    assert_eq!(bytes(&OptionalCompound(None)), [0]);
}

#[test]
fn end_and_wrong_type() {
    assert!(matches!(
        decode_exact::<Tag>(&[0]),
        Err(DecodeError::Invalid(_))
    ));
    assert!(matches!(
        decode_exact::<CompoundTag>(&bytes(&Tag::Int(1))),
        Err(DecodeError::Invalid(_))
    ));
    assert!(matches!(
        decode_exact::<OptionalCompound>(&bytes(&Tag::Int(1))),
        Err(DecodeError::Invalid(_))
    ));
    let mut w = BytesMut::new();
    write_nbt(&mut w, None).unwrap();
    assert_eq!(&w[..], [0]);
    assert_eq!(
        read_nbt(&mut &w[..], &mut NbtAccounter::default_quota()).unwrap(),
        None
    );
}

#[test]
fn accounter_limit() {
    let b = bytes(&compound());
    let r = read_nbt(&mut &b[..], &mut NbtAccounter::new(16, 512));
    assert!(matches!(r, Err(DecodeError::Nbt(_))), "{r:?}");
    // the unlimited trusted codec reads the same bytes
    assert!(Trusted::<Tag>::decode(&mut &b[..]).is_ok());
}

#[test]
fn encode_errors() {
    // vanilla `writeNbt` throws on a string over 65535 modified-UTF-8 bytes
    let long = Tag::String("a".repeat(65536).as_str().into());
    let mut w = BytesMut::from(&b"x"[..]);
    assert!(matches!(
        write_nbt(&mut w, Some(&long)),
        Err(EncodeError::Nbt(lux_nbt::NbtError::StringTooLong { .. }))
    ));
    assert_eq!(&w[..], b"x", "nothing is appended on failure");
    assert!(
        write_nbt(
            &mut w,
            Some(&Tag::String("a".repeat(65535).as_str().into()))
        )
        .is_ok()
    );
    // the TAG codec refuses End on write as on read
    assert!(matches!(
        Tag::End.encode(&mut BytesMut::new()),
        Err(EncodeError::Invalid(_))
    ));
}
