//! `#[derive(Encode, Decode, Packet)]`.

use bytes::BytesMut;
use lux_protocol::codec::decode_exact;
use lux_protocol::{
    ConnectionProtocol, Decode, DecodeError, Encode, EncodeError, Packet, PacketFlow,
};

fn hex<T: Encode>(v: &T) -> String {
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    w.iter().map(|b| format!("{b:02x}")).collect()
}

fn rt<T: Encode + Decode + PartialEq + std::fmt::Debug>(v: T) {
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    assert_eq!(decode_exact::<T>(&w).unwrap(), v);
}

#[derive(Debug, PartialEq, Encode, Decode, Packet)]
#[packet(id = 0x00, name = "intention", state = Handshaking, flow = Serverbound)]
struct Intention {
    #[varint]
    protocol: i32,
    #[max_len = 255]
    host: String,
    port: u16,
    #[varint]
    intent: i32,
}

#[derive(Debug, PartialEq, Encode, Decode)]
struct Tuple(#[varlong] i64, u8, #[max_len = 2] Vec<bool>);

#[derive(Debug, PartialEq, Encode, Decode, Packet)]
#[packet(id = 3, name = "login_finished", state = Login, flow = Clientbound, terminal)]
struct Unit;

#[derive(Debug, PartialEq, Encode, Decode)]
enum Action {
    Add {
        #[varint]
        id: i32,
        name: String,
    },
    Remove(#[varint] i32),
    Clear,
}

#[derive(Debug, PartialEq, Encode, Decode)]
struct Wrap<T> {
    inner: Option<T>,
}

#[test]
fn struct_layouts() {
    let p = Intention {
        protocol: 777,
        host: "localhost".into(),
        port: 25565,
        intent: 2,
    };
    assert_eq!(hex(&p), "8906096c6f63616c686f737463dd02");
    rt(p);
    let t = Tuple(-1, 7, vec![true, false]);
    assert_eq!(hex(&t), "ffffffffffffffffff0107020100");
    rt(t);
    assert_eq!(hex(&Unit), "");
    rt(Unit);
    rt(Wrap {
        inner: Some(Action::Clear),
    });
    assert_eq!(hex(&Wrap::<u8> { inner: None }), "00");
}

#[test]
fn limits_apply() {
    // host of 256 UTF-16 units > 255
    let mut w = BytesMut::new();
    w.extend_from_slice(&[0x89, 0x06]);
    lux_protocol::codec::write_string(&mut w, &"a".repeat(256), 32767).unwrap();
    assert!(matches!(
        Intention::decode(&mut &w[..]),
        Err(DecodeError::TooLarge { .. })
    ));
    assert!(matches!(
        decode_exact::<Tuple>(&[0, 0, 3, 1, 1, 1]),
        Err(DecodeError::TooLarge {
            what: "collection",
            len: 3
        })
    ));
}

#[test]
fn limit_on_encode_fails() {
    assert!(matches!(
        Tuple(0, 0, vec![true; 3]).encode(&mut BytesMut::new()),
        Err(EncodeError::TooLarge {
            what: "collection",
            len: 3,
            max: 2
        })
    ));
}

#[test]
fn enums_by_ordinal() {
    assert_eq!(
        hex(&Action::Add {
            id: 1,
            name: "a".into()
        }),
        "00010161"
    );
    assert_eq!(hex(&Action::Remove(300)), "01ac02");
    assert_eq!(hex(&Action::Clear), "02");
    rt(Action::Add {
        id: -5,
        name: "xyz".into(),
    });
    rt(Action::Remove(0));
    rt(Action::Clear);
    assert!(matches!(
        decode_exact::<Action>(&[3]),
        Err(DecodeError::BadEnum(3))
    ));
    assert!(matches!(
        decode_exact::<Action>(&[0xff, 0xff, 0xff, 0xff, 0x0f]),
        Err(DecodeError::BadEnum(-1))
    ));
}

#[test]
fn packet_consts() {
    assert_eq!(Intention::ID, 0);
    assert_eq!(Intention::NAME, "intention");
    assert_eq!(Intention::PROTOCOL, ConnectionProtocol::Handshaking);
    assert_eq!(Intention::FLOW, PacketFlow::Serverbound);
    assert!(
        !Intention {
            protocol: 0,
            host: String::new(),
            port: 0,
            intent: 0
        }
        .is_terminal()
    );
    assert_eq!(
        (Unit::ID, Unit::NAME, Unit::PROTOCOL, Unit::FLOW),
        (
            3,
            "login_finished",
            ConnectionProtocol::Login,
            PacketFlow::Clientbound
        )
    );
    assert!(Unit.is_terminal());
}

#[test]
fn zero_sized_elements_are_capped_by_input() {
    // `Vec<Unit>` with a huge count costs no bytes per element: refused instead of looping 2^31 times
    let mut w = BytesMut::new();
    lux_protocol::codec::write_varint(&mut w, i32::MAX);
    assert!(matches!(
        decode_exact::<Vec<Unit>>(&w),
        Err(DecodeError::TooLarge { .. })
    ));
    assert_eq!(decode_exact::<Vec<Unit>>(&[0]).unwrap(), vec![]);
}
