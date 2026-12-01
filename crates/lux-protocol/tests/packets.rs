//! Packet round-trips, dispatch and byte vectors from docs/protocol.

use std::fmt::Debug;

use bytes::{Bytes, BytesMut};
use lux_core::chat::Component;
use lux_core::item::{ComponentValue, DataComponentPatch};
use lux_core::{
    BlockPos, ChunkPos, Direction, GameProfile, GameType, Identifier, ItemStack, Property,
    PropertyMap, SectionPos,
};
use lux_data::entity_data::serializers as ser;
use lux_nbt::{CompoundTag, Tag};
use lux_protocol::codec::nbt::{OptionalCompound, Trusted};
use lux_protocol::codec::{
    Angle, BitSet, LpVec3, OptionalVarInt, VarInt, VarLong, decode_exact, read_varint, write_varint,
};
use lux_protocol::packets::common::{
    ChatVisibility, ClickPayload, ClientInformation as Info, HumanoidArm, ParticleStatus,
    ResourcePackAction,
};
use lux_protocol::packets::play::*;
use lux_protocol::packets::{Rest, configuration as cfg, handshake, login, status};
use lux_protocol::types::item_stack::{ItemStackTemplate, read_non_empty, write_non_empty};
use lux_protocol::types::{
    ArgumentProps, BlockEntityInfo, BlockHitResult, Bounds, ChatSessionData, ChunkData,
    CommandNode, ContainerInput, HashedPatchMap, HashedStack, HeightmapType, LightData, LongArray,
    NodeStub, Particle, ParticleOptions, PlayerInfoEntry, PlayerInfoUpdate, PositionSource,
    StringType,
};
use lux_protocol::{Decode, DecodeError, Encode, EncodeError};
use uuid::Uuid;

fn enc<T: Encode>(v: &T) -> Vec<u8> {
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    w.to_vec()
}

/// Hex with cosmetic whitespace; `"text"` inserts the raw ASCII.
fn unhex(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut it = s.split('"');
    while let Some(h) = it.next() {
        let h: Vec<u8> = h.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        out.extend(
            h.chunks(2)
                .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()),
        );
        if let Some(text) = it.next() {
            out.extend_from_slice(text.as_bytes());
        }
    }
    out
}

fn rt<T: Encode + Decode + PartialEq + Debug>(v: &T) -> Vec<u8> {
    let b = enc(v);
    assert_eq!(&decode_exact::<T>(&b).unwrap(), v);
    b
}

/// Round-trips `$p` alone and through dispatch enum `$d`; yields the body bytes.
macro_rules! via {
    ($d:ty, $p:expr) => {{
        let p = $p;
        let body = rt(&p);
        let d = <$d>::from(p);
        let mut w = BytesMut::new();
        d.encode_with_id(&mut w).unwrap();
        let mut r = &w[..];
        let id = read_varint(&mut r).unwrap();
        assert_eq!(id, d.id());
        assert_eq!(r, &body[..]);
        assert_eq!(<$d>::decode(id, r).unwrap(), d);
        dump_frame(stringify!($d), &w);
        body
    }};
}

/// `LUX_DUMP_FRAMES=<file>` appends every `via!` frame as `<dispatch>|<hex>` for the vanilla
/// replay in `tests/jvm.rs` (`regen_vanilla_packets`).
fn dump_frame(dispatch: &str, frame: &[u8]) {
    if let Some(path) = std::env::var_os("LUX_DUMP_FRAMES") {
        use std::io::Write;
        let hex: String = frame.iter().map(|b| format!("{b:02x}")).collect();
        let line = format!("{}|{hex}\n", dispatch.replace(' ', ""));
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .unwrap();
    }
}

fn id(s: &str) -> Identifier {
    Identifier::parse(s).unwrap()
}

fn text(s: &str) -> Component {
    Component::literal(s)
}

const NOTCH: Uuid = Uuid::from_u128(0x069a79f4_44e9_4726_a5be_fca90e38aaf5);

fn bits(words: u64) -> BitSet {
    BitSet::from_words(vec![words])
}

// ---------------------------------------------------------------- handshake / status

#[test]
fn handshake_vector_and_bad_intent() {
    let b = via!(
        handshake::Serverbound,
        handshake::Intention {
            protocol_version: 777,
            host_name: "localhost".into(),
            port: 25565,
            intention: handshake::ClientIntent::Login,
        }
    );
    assert_eq!(b, unhex(r#"8906 09"localhost" 63dd 02"#));
    for bad in ["00", "04"] {
        let b = unhex(&format!(r#"8906 09"localhost" 63dd {bad}"#));
        assert!(matches!(
            decode_exact::<handshake::Intention>(&b),
            Err(DecodeError::Invalid(_))
        ));
    }
    for i in [
        handshake::ClientIntent::Status,
        handshake::ClientIntent::Transfer,
    ] {
        rt(&i);
    }
}

#[test]
fn status_packets() {
    via!(status::Serverbound, status::StatusRequest);
    via!(status::Serverbound, status::PingRequest { time: -5 });
    via!(status::Clientbound, status::PongResponse { time: 1 << 40 });
    via!(
        status::Clientbound,
        status::StatusResponse {
            status: serde_json::json!({"players": {"max": 20, "online": 0}, "version": {"name": "26.3", "protocol": 777}}),
        }
    );
    // Gson escapes the line/paragraph separators; HTML characters stay raw.
    let b = via!(
        status::Clientbound,
        status::StatusResponse {
            status: serde_json::json!({"description": "a\u{2028}b\u{2029}<'>"}),
        }
    );
    assert_eq!(b, json_body(r#"{"description":"a\u2028b\u2029<'>"}"#));
}

fn json_body(s: &str) -> Vec<u8> {
    let mut w = BytesMut::new();
    write_varint(&mut w, s.len() as i32);
    w.extend_from_slice(s.as_bytes());
    w.to_vec()
}

#[test]
fn status_json_depth_matches_gson() {
    let nest = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    assert!(decode_exact::<status::StatusResponse>(&json_body(&nest(255))).is_ok());
    assert!(matches!(
        decode_exact::<status::StatusResponse>(&json_body(&nest(256))),
        Err(DecodeError::Invalid(_))
    ));
    let quoted = format!(r#"{{"a":"{}"}}"#, "[".repeat(300));
    assert!(decode_exact::<status::StatusResponse>(&json_body(&quoted)).is_ok());
}

// ---------------------------------------------------------------- login

fn notch_profile() -> GameProfile {
    let mut p = GameProfile::new(NOTCH, "Notch");
    let mut props = PropertyMap::default();
    props.put(Property::new("a", "b"));
    p.properties = props;
    p
}

#[test]
fn login_packets() {
    let b = via!(
        login::Clientbound,
        login::LoginFinished {
            game_profile: notch_profile(),
            session_id: NOTCH,
        }
    );
    assert_eq!(
        b,
        unhex(
            r#"069a79f444e94726a5befca90e38aaf5 05"Notch" 01 01"a" 01"b" 00 069a79f444e94726a5befca90e38aaf5"#
        )
    );
    let mut signed = notch_profile();
    signed.properties = PropertyMap::default();
    signed.properties.put(Property {
        signature: Some("sig".into()),
        ..Property::new("textures", "v")
    });
    via!(
        login::Clientbound,
        login::LoginFinished {
            game_profile: signed,
            session_id: Uuid::nil(),
        }
    );
    via!(
        login::Clientbound,
        login::LoginDisconnect {
            reason: text("bye")
        }
    );
    via!(
        login::Clientbound,
        login::ClientboundHello {
            server_id: String::new(),
            public_key: Bytes::from_static(&[1, 2, 3]),
            challenge: Bytes::from_static(&[4, 5, 6, 7]),
            should_authenticate: true,
        }
    );
    // server_id: written with the default 32767 limit, read with 20
    let long_id = login::ClientboundHello {
        server_id: "x".repeat(21),
        public_key: Bytes::new(),
        challenge: Bytes::new(),
        should_authenticate: false,
    };
    let b = enc(&long_id);
    assert!(matches!(
        decode_exact::<login::ClientboundHello>(&b),
        Err(DecodeError::TooLarge { .. })
    ));
    via!(
        login::Clientbound,
        login::LoginCompression {
            compression_threshold: 256
        }
    );
    via!(
        login::Clientbound,
        login::CustomQuery {
            transaction_id: 3,
            id: id("velocity:player_info"),
            data: Rest(Bytes::from_static(b"xyz")),
        }
    );
    via!(login::Clientbound, login::CookieRequest { key: id("a:b") });
    via!(
        login::Serverbound,
        login::ServerboundHello {
            name: "Notch".into(),
            profile_id: NOTCH
        }
    );
    via!(
        login::Serverbound,
        login::Key {
            key_bytes: Bytes::from_static(&[9; 128]),
            encrypted_challenge: Bytes::from_static(&[8; 128]),
        }
    );
    via!(
        login::Serverbound,
        login::CustomQueryAnswer {
            transaction_id: 3,
            data: Rest(Bytes::from_static(&[0x00]))
        }
    );
    via!(login::Serverbound, login::LoginAcknowledged);
    via!(
        login::Serverbound,
        login::CookieResponse {
            key: id("a:b"),
            payload: None
        }
    );
    via!(
        login::Serverbound,
        login::CookieResponse {
            key: id("a:b"),
            payload: Some(Bytes::from_static(b"c"))
        }
    );
}

#[test]
fn rest_limit() {
    let big = vec![0u8; 32768];
    let mut b = enc(&id("a:b"));
    b.extend_from_slice(&big);
    assert!(matches!(
        decode_exact::<ServerboundCustomPayload>(&b),
        Err(DecodeError::TooLarge { .. })
    ));
}

// ---------------------------------------------------------------- configuration

fn info() -> Info {
    Info {
        language: "en_us".into(),
        view_distance: 10,
        chat_visibility: ChatVisibility::System,
        chat_colors: true,
        model_customisation: 0x7f,
        main_hand: HumanoidArm::Left,
        text_filtering_enabled: false,
        allows_listing: true,
        particle_status: ParticleStatus::Decreased,
    }
}

#[test]
fn configuration_vectors() {
    let b = via!(
        cfg::Clientbound,
        cfg::ClientboundCustomPayload {
            id: id("minecraft:brand"),
            data: Rest(Bytes::from_static(b"\x07vanilla")),
        }
    );
    assert_eq!(b, unhex(r#"0f"minecraft:brand" 07"vanilla""#));
    let b = via!(
        cfg::Clientbound,
        cfg::UpdateEnabledFeatures {
            features: vec![id("minecraft:vanilla")]
        }
    );
    assert_eq!(b, unhex(r#"01 11"minecraft:vanilla""#));
    let pack = cfg::KnownPack {
        namespace: "minecraft".into(),
        id: "core".into(),
        version: "26.3".into(),
    };
    let b = via!(
        cfg::Clientbound,
        cfg::ClientboundSelectKnownPacks {
            known_packs: vec![pack.clone()]
        }
    );
    assert_eq!(b, unhex(r#"01 09"minecraft" 04"core" 04"26.3""#));
    via!(
        cfg::Serverbound,
        cfg::ServerboundSelectKnownPacks {
            known_packs: vec![pack]
        }
    );
    let names = ["overworld", "overworld_caves", "the_end", "the_nether"];
    let b = via!(
        cfg::Clientbound,
        cfg::RegistryData {
            registry: id("minecraft:dimension_type"),
            entries: names
                .iter()
                .map(|n| (id(&format!("minecraft:{n}")), None))
                .collect(),
        }
    );
    assert_eq!(
        b,
        unhex(
            r#"18"minecraft:dimension_type" 04 13"minecraft:overworld" 00 19"minecraft:overworld_caves" 00
               11"minecraft:the_end" 00 14"minecraft:the_nether" 00"#
        )
    );
}

#[test]
fn configuration_packets() {
    let mut c = CompoundTag::new();
    c.insert("height", Tag::Int(384));
    via!(
        cfg::Clientbound,
        cfg::RegistryData {
            registry: id("minecraft:dimension_type"),
            entries: vec![(id("minecraft:overworld"), Some(Tag::Compound(c)))],
        }
    );
    via!(cfg::Clientbound, cfg::ClientboundFinishConfiguration);
    via!(cfg::Clientbound, cfg::ResetChat);
    via!(
        cfg::Clientbound,
        cfg::CodeOfConduct {
            code_of_conduct: "be nice".into()
        }
    );
    via!(cfg::Clientbound, cfg::CookieRequest { key: id("a:b") });
    via!(
        cfg::Clientbound,
        cfg::Disconnect {
            reason: text("bye")
        }
    );
    via!(cfg::Clientbound, cfg::ClientboundKeepAlive { id: i64::MIN });
    via!(cfg::Clientbound, cfg::Ping { id: -1 });
    via!(
        cfg::Clientbound,
        cfg::PostEffects {
            effects: vec![id("a:b")]
        }
    );
    via!(
        cfg::Clientbound,
        cfg::UpdateTags {
            tags: vec![(
                id("minecraft:block"),
                vec![(id("minecraft:logs"), vec![VarInt(1), VarInt(300)])],
            )],
        }
    );
    via!(
        cfg::Serverbound,
        cfg::ClientInformation {
            information: info()
        }
    );
    via!(
        cfg::Serverbound,
        cfg::CookieResponse {
            key: id("a:b"),
            payload: None
        }
    );
    via!(
        cfg::Serverbound,
        cfg::ServerboundCustomPayload {
            id: id("minecraft:brand"),
            data: Rest(Bytes::from_static(b"\x07vanilla"))
        }
    );
    via!(cfg::Serverbound, cfg::ServerboundFinishConfiguration);
    via!(cfg::Serverbound, cfg::ServerboundKeepAlive { id: 7 });
    via!(cfg::Serverbound, cfg::Pong { id: 7 });
    for action in ResourcePackAction::ALL_TEST {
        via!(cfg::Serverbound, cfg::ResourcePack { id: NOTCH, action });
    }
    via!(
        cfg::Serverbound,
        cfg::CustomClickAction {
            id: id("a:b"),
            payload: ClickPayload(None)
        }
    );
    via!(
        cfg::Serverbound,
        cfg::CustomClickAction {
            id: id("a:b"),
            payload: ClickPayload(Some(Tag::Int(1)))
        }
    );
    via!(cfg::Serverbound, cfg::AcceptCodeOfConduct);
}

trait AllActions {
    const ALL_TEST: [ResourcePackAction; 8];
}

impl AllActions for ResourcePackAction {
    const ALL_TEST: [ResourcePackAction; 8] = [
        ResourcePackAction::SuccessfullyLoaded,
        ResourcePackAction::Declined,
        ResourcePackAction::FailedDownload,
        ResourcePackAction::Accepted,
        ResourcePackAction::Downloaded,
        ResourcePackAction::InvalidUrl,
        ResourcePackAction::FailedReload,
        ResourcePackAction::Discarded,
    ];
}

#[test]
fn resource_pack_action_out_of_range() {
    let mut b = enc(&NOTCH);
    b.push(8);
    assert!(decode_exact::<cfg::ResourcePack>(&b).is_err());
}

#[test]
fn client_information_enums_wrap_or_zero() {
    let mut b = enc(&info());
    // chat_visibility at offset 7 ("en_us" + view distance), main hand at 10, particles last
    b[7] = 4; // wraps to System
    b[10] = 9; // out of range -> Left
    *b.last_mut().unwrap() = 5; // wraps to Minimal
    let i = decode_exact::<Info>(&b).unwrap();
    assert_eq!(i.chat_visibility, ChatVisibility::System);
    assert_eq!(i.main_hand, HumanoidArm::Left);
    assert_eq!(i.particle_status, ParticleStatus::Minimal);
}

// ---------------------------------------------------------------- dispatch

#[test]
fn dispatch_unhandled_and_bad_ids() {
    // M13: Every single one of the 144 Clientbound & 69 Serverbound Play packets is modeled (zero Unhandled!)
    let cb_count = lux_data::packets::play::clientbound::COUNT as i32;
    for id in 0..cb_count {
        let res = Clientbound::decode(id, &[]);
        assert!(
            !matches!(res, Ok(Clientbound::Unhandled { .. })),
            "clientbound play id {id} ({}) decoded as Unhandled!",
            lux_data::packets::play::clientbound::NAMES[id as usize]
        );
    }
    let sb_count = lux_data::packets::play::serverbound::COUNT as i32;
    for id in 0..sb_count {
        let res = Serverbound::decode(id, &[]);
        assert!(
            !matches!(res, Ok(Serverbound::Unhandled { .. })),
            "serverbound play id {id} ({}) decoded as Unhandled!",
            lux_data::packets::play::serverbound::NAMES[id as usize]
        );
    }
    for bad in [cb_count, -1] {
        assert!(matches!(Clientbound::decode(bad, &[]), Err(DecodeError::BadEnum(x)) if x == bad));
    }
    assert!(matches!(
        handshake::Serverbound::decode(1, &[]),
        Err(DecodeError::BadEnum(1))
    ));
    // a modelled id with trailing bytes is rejected
    assert!(matches!(
        Serverbound::decode(lux_data::packets::play::serverbound::CLIENT_TICK_END, &[0]),
        Err(DecodeError::Trailing(1))
    ));
}

#[test]
fn terminal_packets() {
    let intention = handshake::Intention {
        protocol_version: 777,
        host_name: String::new(),
        port: 0,
        intention: handshake::ClientIntent::Status,
    };
    assert!(handshake::Serverbound::from(intention).is_terminal());
    assert!(
        login::Clientbound::from(login::LoginFinished {
            game_profile: notch_profile(),
            session_id: NOTCH,
        })
        .is_terminal()
    );
    assert!(login::Serverbound::from(login::LoginAcknowledged).is_terminal());
    assert!(cfg::Clientbound::from(cfg::ClientboundFinishConfiguration).is_terminal());
    assert!(cfg::Serverbound::from(cfg::ServerboundFinishConfiguration).is_terminal());
    assert!(Serverbound::from(ConfigurationAcknowledged).is_terminal());
    assert!(Clientbound::from(StartConfiguration).is_terminal());
    assert!(!Clientbound::from(BundleDelimiter).is_terminal());
    // The resource_pack packet is never terminal; only its action ends the pack task.
    use ResourcePackAction as A;
    for (action, ends_task) in [
        (A::SuccessfullyLoaded, true),
        (A::Declined, true),
        (A::FailedDownload, true),
        (A::Accepted, false),
        (A::Downloaded, false),
        (A::InvalidUrl, true),
        (A::FailedReload, true),
        (A::Discarded, true),
    ] {
        assert_eq!(action.is_terminal(), ends_task, "{action:?}");
        assert!(!cfg::Serverbound::from(cfg::ResourcePack { id: NOTCH, action }).is_terminal());
        assert!(!Serverbound::from(ResourcePack { id: NOTCH, action }).is_terminal());
    }
}

#[test]
fn skippable_packets() {
    assert!(
        Clientbound::from(SystemChat {
            content: text("x"),
            overlay: false
        })
        .is_skippable()
    );
    assert!(!Clientbound::from(ClientboundKeepAlive { id: 1 }).is_skippable());
    assert!(!Serverbound::from(ConfigurationAcknowledged).is_skippable());
    assert!(!login::Serverbound::from(login::LoginAcknowledged).is_skippable());
}

// ---------------------------------------------------------------- play: vectors

fn overworld() -> Identifier {
    id("minecraft:overworld")
}

fn spawn_info() -> CommonPlayerSpawnInfo {
    CommonPlayerSpawnInfo {
        dimension_type: 0,
        dimension: overworld(),
        seed: 0,
        game_type: GameType::Creative,
        previous_game_type: OptionalVarInt(None),
        is_debug: false,
        is_flat: true,
        last_death_location: None,
        portal_cooldown: 0,
        sea_level: -63,
    }
}

fn login_packet() -> Login {
    Login {
        player_id: 1,
        hardcore: false,
        levels: vec![overworld()],
        max_players: 20,
        chunk_radius: 10,
        simulation_distance: 10,
        reduced_debug_info: false,
        show_death_screen: true,
        do_limited_crafting: false,
        spawn_info: spawn_info(),
        online_mode: false,
        enforces_secure_chat: false,
    }
}

#[test]
fn login_vector() {
    let b = via!(Clientbound, login_packet());
    assert_eq!(
        b,
        unhex(
            r#"00000001 00 01 13"minecraft:overworld" 14 0a 0a 00 01 00 00 13"minecraft:overworld"
               0000000000000000 01 00 00 01 00 00 c1ffffff0f 00 00"#
        )
    );
}

#[test]
fn simple_play_vectors() {
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (
            via!(
                Clientbound,
                ChangeDifficulty {
                    difficulty: Difficulty::Normal,
                    locked: false
                }
            ),
            "0200",
        ),
        (
            via!(
                Clientbound,
                ClientboundPlayerAbilities {
                    invulnerable: false,
                    flying: false,
                    can_fly: false,
                    instabuild: false,
                    flying_speed: 0.05,
                    walking_speed: 0.1,
                }
            ),
            "00 3d4ccccd 3dcccccd",
        ),
        (via!(Clientbound, UpdateRecipes), "0000"),
        (
            via!(
                Clientbound,
                EntityEvent {
                    entity_id: 1,
                    event_id: 24
                }
            ),
            "0000000118",
        ),
        (
            via!(
                Clientbound,
                GameEvent {
                    event: 13,
                    param: 0.0
                }
            ),
            "0d00000000",
        ),
        (
            via!(
                Clientbound,
                TickingState {
                    tick_rate: 20.0,
                    is_frozen: false
                }
            ),
            "41a0000000",
        ),
        (via!(Clientbound, TickingStep { tick_steps: 0 }), "00"),
        (via!(Clientbound, SetHeldSlot { slot: 0 }), "00"),
        (
            via!(
                Clientbound,
                ForgetLevelChunk {
                    pos: ChunkPos::new(1, -2)
                }
            ),
            "fffffffe00000001",
        ),
        (
            via!(
                Clientbound,
                SetDefaultSpawnPosition {
                    pos: GlobalPos {
                        dimension: overworld(),
                        pos: BlockPos::new(0, -60, 0)
                    },
                    yaw: 0.0,
                    pitch: 0.0,
                }
            ),
            r#"13"minecraft:overworld" 0000000000000fc4 00000000 00000000"#,
        ),
        (
            via!(
                Clientbound,
                SetTime {
                    game_time: 6000,
                    clocks: vec![(
                        VarInt(0),
                        ClockNetworkState {
                            total_ticks: 6000,
                            partial_tick: 0.0,
                            rate: 1.0
                        },
                    )],
                }
            ),
            "0000000000001770 01 00 f02e 00000000 3f800000",
        ),
    ];
    for (got, want) in cases {
        assert_eq!(got, unhex(want), "{want}");
    }
    let b = via!(
        Clientbound,
        InitializeBorder {
            new_center_x: 0.0,
            new_center_z: 0.0,
            old_size: 59999968.0,
            new_size: 59999968.0,
            lerp_time: 0,
            new_absolute_max_size: 29999984,
            warning_blocks: 5,
            warning_time: 15,
        }
    );
    assert_eq!(b[16..24], unhex("418c9c3700000000"));
}

fn literal(flags: i8, children: Vec<i32>, s: &str) -> CommandNode {
    CommandNode {
        flags,
        children,
        redirect: 0,
        stub: NodeStub::Literal(s.into()),
    }
}

#[test]
fn commands_vector() {
    let entries = vec![
        CommandNode {
            flags: 0,
            children: vec![1, 2],
            redirect: 0,
            stub: NodeStub::None,
        },
        literal(5, vec![], "help"),
        literal(1, vec![3], "msg"),
        CommandNode {
            flags: 6,
            children: vec![],
            redirect: 0,
            stub: NodeStub::Argument {
                name: "message".into(),
                parser: 20,
                props: ArgumentProps::None,
                suggestions: None,
            },
        },
    ];
    let b = via!(
        Clientbound,
        Commands {
            entries,
            root_index: 0
        }
    );
    assert_eq!(
        b,
        unhex(r#"04 00020102 0500 04"help" 010103 03"msg" 0600 07"message" 14 00"#)
    );
}

fn arg(parser: &str, props: ArgumentProps, suggestions: Option<Identifier>) -> CommandNode {
    let parser = (0..)
        .find(|&i| lux_data::builtin_registries::COMMAND_ARGUMENT_TYPE.name(i) == Some(parser))
        .unwrap();
    let flags = 2 | if suggestions.is_some() { 0x10 } else { 0 };
    CommandNode {
        flags,
        children: vec![],
        redirect: 0,
        stub: NodeStub::Argument {
            name: "x".into(),
            parser,
            props,
            suggestions,
        },
    }
}

#[test]
fn command_node_props() {
    // Codec coverage only: vanilla rejects this tree as impossible (the root is a literal that
    // redirects to itself), so never use it as a server fixture.
    let nodes = vec![
        CommandNode {
            flags: 0x08 | 1,
            children: vec![],
            redirect: 0,
            stub: NodeStub::Literal("tp".into()),
        },
        CommandNode {
            flags: 0x08 | 1 | 0x20,
            children: vec![2],
            redirect: 7,
            stub: NodeStub::Literal("r".into()),
        },
        arg(
            "brigadier:float",
            ArgumentProps::Float(Bounds {
                min: Some(-1.5),
                max: None,
            }),
            None,
        ),
        arg(
            "brigadier:double",
            ArgumentProps::Double(Bounds {
                min: None,
                max: Some(2.0),
            }),
            None,
        ),
        arg(
            "brigadier:integer",
            ArgumentProps::Integer(Bounds {
                min: Some(0),
                max: Some(9),
            }),
            None,
        ),
        arg(
            "brigadier:long",
            ArgumentProps::Long(Bounds::default()),
            None,
        ),
        arg(
            "brigadier:string",
            ArgumentProps::String(StringType::GreedyPhrase),
            None,
        ),
        arg("minecraft:entity", ArgumentProps::Flags(3), None),
        arg("minecraft:time", ArgumentProps::Time(1), None),
        arg(
            "minecraft:resource",
            ArgumentProps::Registry(id("minecraft:item")),
            Some(id("minecraft:ask_server")),
        ),
        arg("minecraft:message", ArgumentProps::None, None),
    ];
    for n in &nodes {
        rt(n);
    }
    via!(
        Clientbound,
        Commands {
            entries: nodes,
            root_index: 0
        }
    );
    // unknown parser id: vanilla's null stub; the suggestion id is left unread
    let mut b = enc(&arg(
        "minecraft:message",
        ArgumentProps::None,
        Some(id("minecraft:ask_server")),
    ));
    let at = b.len() - "minecraft:ask_server".len() - 2;
    b[at] = 0x7f;
    let mut r = &b[..];
    let n = CommandNode::decode(&mut r).unwrap();
    assert_eq!(n.stub, NodeStub::None);
    assert_eq!(r.len(), "minecraft:ask_server".len() + 1);
    // re-encoded as vanilla writes a null stub: flags and children only
    assert_eq!(enc(&n), b[..2]);
    // flags must agree with a literal/argument stub
    let bad = |flags| {
        let mut n = arg("minecraft:message", ArgumentProps::None, None);
        n.flags = flags;
        matches!(n.encode(&mut BytesMut::new()), Err(EncodeError::Invalid(_)))
    };
    assert!(bad(2 | 0x10));
    assert!(bad(1));
    assert!(!bad(2));
    let mut lit = arg("minecraft:message", ArgumentProps::None, Some(id("a:b")));
    lit.flags = 2;
    assert!(lit.encode(&mut BytesMut::new()).is_err());
}

/// A throwaway 2048-bit RSA X.509 SubjectPublicKeyInfo: vanilla parses the key while decoding,
/// so chat-session frames need a real one to replay on the JVM.
const RSA2048_SPKI: &[u8] = include_bytes!("fixtures/rsa2048_spki.der");

fn steve(actions: u64) -> PlayerInfoUpdate {
    PlayerInfoUpdate {
        actions: bits(actions),
        entries: vec![PlayerInfoEntry {
            profile_id: NOTCH,
            name: "Steve".into(),
            game_mode: 1,
            listed: true,
            show_hat: true,
            ..Default::default()
        }],
    }
}

#[test]
fn player_info_vectors() {
    let notch = PlayerInfoUpdate {
        actions: bits(0b1001),
        entries: vec![PlayerInfoEntry {
            profile_id: NOTCH,
            name: "Notch".into(),
            listed: true,
            ..Default::default()
        }],
    };
    let b = via!(Clientbound, notch);
    assert_eq!(
        b,
        unhex(r#"09 01 069a79f444e94726a5befca90e38aaf5 05"Notch" 00 01"#)
    );
    let b = via!(Clientbound, steve(0xff));
    assert_eq!(
        b,
        unhex(r#"ff 01 069a79f444e94726a5befca90e38aaf5 05"Steve" 00 00 01 01 00 00 00 01"#)
    );
    let mut full = steve(0xff);
    let e = &mut full.entries[0];
    e.properties = notch_profile().properties;
    e.chat_session = Some(ChatSessionData {
        session_id: NOTCH,
        expires_at: 123,
        public_key: Bytes::from_static(RSA2048_SPKI),
        key_signature: Bytes::from_static(&[2; 4]),
    });
    e.latency = 42;
    e.display_name = Some(text("S"));
    e.list_order = -3;
    via!(Clientbound, full);
    via!(
        Clientbound,
        PlayerInfoRemove {
            profile_ids: vec![NOTCH, Uuid::nil()]
        }
    );
}

// ---------------------------------------------------------------- chunk (docs/protocol/04 §12)

fn pack9(n_values: usize, v: i64) -> Vec<i64> {
    let per = 7;
    (0..n_values.div_ceil(per))
        .map(|i| (0..per.min(n_values - i * per)).map(|j| v << (9 * j)).sum())
        .collect()
}

fn chunk_packet() -> LevelChunkWithLight {
    let heights = LongArray(pack9(256, 4));
    assert_eq!(heights.0.len(), 37);
    let mut buf = unhex("0400 0000 04 04 00580a09");
    for (n, v) in [
        (16, 0x1111_1111_1111_1111u64),
        (32, 0x2222_2222_2222_2222),
        (16, 0x3333_3333_3333_3333),
        (192, 0),
    ] {
        for _ in 0..n {
            buf.extend_from_slice(&v.to_be_bytes());
        }
    }
    buf.extend_from_slice(&unhex("00 29"));
    assert_eq!(buf.len(), 2060);
    for _ in 0..23 {
        buf.extend_from_slice(&unhex("00000000 00 00 00 29"));
    }
    let mut first = vec![0u8; 512];
    first.extend(std::iter::repeat_n(0xff, 1536));
    let mut sky = vec![Bytes::from(first)];
    sky.extend(std::iter::repeat_n(Bytes::from(vec![0xff; 2048]), 24));
    LevelChunkWithLight {
        x: 0,
        z: 0,
        chunk: ChunkData {
            heightmaps: [
                HeightmapType::WorldSurface,
                HeightmapType::MotionBlocking,
                HeightmapType::MotionBlockingNoLeaves,
            ]
            .into_iter()
            .map(|t| (t, heights.clone()))
            .collect(),
            buffer: Bytes::from(buf),
            block_entities: vec![],
        },
        light: LightData {
            sky_y_mask: bits(0x3ff_fffe),
            block_y_mask: BitSet::default(),
            empty_sky_y_mask: bits(1),
            empty_block_y_mask: bits(0x3ff_ffff),
            sky_updates: sky,
            block_updates: vec![],
        },
    }
}

#[test]
fn chunk_vector() {
    let p = chunk_packet();
    let light_len = enc(&p.light).len();
    let b = via!(Clientbound, p);
    assert_eq!(light_len, 51265);
    assert_eq!(b.len() - light_len, 3150);
    assert_eq!(b.len() + 1, 54416);
    assert_eq!(b[..19], unhex("0000000000000000 03 01 25 0100804020100804"));
    assert_eq!(b[896..912], unhex("000000201008 04 c411 04000000 0404 00"));
    assert_eq!(
        b[3146..3162],
        unhex("00 00 29 00 04 fe ff ff 03 00 01 01 04 ff ff ff")
    );
}

#[test]
fn chunk_types() {
    let mut tag = CompoundTag::new();
    tag.insert("id", Tag::String("minecraft:chest".into()));
    let data = ChunkData {
        heightmaps: vec![(HeightmapType::OceanFloor, LongArray(vec![-1, 2]))],
        buffer: Bytes::from_static(&[1, 2]),
        block_entities: vec![
            BlockEntityInfo {
                packed_xz: 0x12,
                y: -60,
                type_id: 3,
                tag: OptionalCompound(Some(tag)),
            },
            BlockEntityInfo {
                packed_xz: -1,
                y: 300,
                type_id: 0,
                tag: OptionalCompound(None),
            },
        ],
    };
    rt(&data);
    rt(&ChunkData::default());
    via!(
        Clientbound,
        LightUpdate {
            x: -3,
            z: 9,
            light: LightData::default()
        }
    );
}

// ---------------------------------------------------------------- play: round-trips

fn chat_type_bound() -> ChatTypeBound {
    ChatTypeBound {
        chat_type: Holder::Reference(0),
        name: text("Steve"),
        target_name: None,
    }
}

fn decoration() -> ChatTypeDecoration {
    let mut style = CompoundTag::new();
    style.insert("color", Tag::String("gray".into()));
    ChatTypeDecoration {
        translation_key: "chat.type.text".into(),
        parameters: vec![ChatParameter::Sender, ChatParameter::Content],
        style: Trusted(Tag::Compound(style)),
    }
}

#[test]
fn chat_packets() {
    via!(
        Clientbound,
        SystemChat {
            content: text("hi"),
            overlay: true
        }
    );
    via!(
        Clientbound,
        DisguisedChat {
            message: text("hi"),
            chat_type: chat_type_bound()
        }
    );
    via!(
        Clientbound,
        DisguisedChat {
            message: text("hi"),
            chat_type: ChatTypeBound {
                chat_type: Holder::Direct(ChatType {
                    chat: decoration(),
                    narration: decoration()
                }),
                name: text("a"),
                target_name: Some(text("b")),
            },
        }
    );
    for filter_mask in [
        FilterMask::PassThrough,
        FilterMask::FullyFiltered,
        FilterMask::PartiallyFiltered(bits(0b101)),
    ] {
        via!(
            Clientbound,
            PlayerChat {
                global_index: 0,
                sender: NOTCH,
                index: 1,
                signature: Some([7; 256]),
                content: "hello".into(),
                timestamp: 1_700_000_000_000,
                salt: -1,
                last_seen: vec![
                    MessageSignaturePacked::Id(4),
                    MessageSignaturePacked::Full([1; 256])
                ],
                unsigned_content: Some(text("x")),
                filter_mask,
                chat_type: chat_type_bound(),
            }
        );
    }
    assert_eq!(
        decode_exact::<FilterMask>(&[5]).unwrap(),
        FilterMask::PassThrough
    );
    let last_seen = LastSeenUpdate {
        offset: 2,
        acknowledged: bits(0b11),
        checksum: -4,
    };
    assert_eq!(enc(&last_seen), [2, 3, 0, 0, 0xfc]);
    via!(
        Serverbound,
        Chat {
            message: "hi".into(),
            time_stamp: 1,
            salt: 2,
            signature: None,
            last_seen: last_seen.clone()
        }
    );
    via!(
        Serverbound,
        Chat {
            message: "hi".into(),
            time_stamp: 1,
            salt: 2,
            signature: Some([3; 256]),
            last_seen: last_seen.clone()
        }
    );
    via!(Serverbound, ChatAck { offset: 5 });
    via!(
        Serverbound,
        ChatCommand {
            command: "help".into()
        }
    );
    via!(
        Serverbound,
        ChatCommandSigned {
            command: "msg a b".into(),
            time_stamp: 1,
            salt: 2,
            argument_signatures: vec![ArgumentSignature {
                name: "message".into(),
                signature: [9; 256]
            }],
            last_seen,
        }
    );
    via!(
        Serverbound,
        ChatSessionUpdate {
            session: ChatSessionData {
                session_id: NOTCH,
                expires_at: 5,
                public_key: Bytes::from_static(RSA2048_SPKI),
                key_signature: Bytes::from_static(&[3]),
            },
        }
    );
}

#[test]
fn entity_packets() {
    via!(
        Clientbound,
        AddEntity {
            id: 5,
            uuid: NOTCH,
            entity_type: 150,
            x: 1.5,
            y: -60.0,
            z: 2.25,
            movement: LpVec3([0.0; 3]),
            x_rot: Angle(10),
            y_rot: Angle(-20),
            y_head_rot: Angle(30),
            data: 0,
        }
    );
    via!(
        Clientbound,
        RotateHead {
            entity_id: 5,
            y_head_rot: Angle(-128)
        }
    );
    via!(
        Clientbound,
        RemoveEntities {
            entity_ids: vec![VarInt(1), VarInt(-1)]
        }
    );
    via!(
        Clientbound,
        SetEntityMotion {
            id: 5,
            movement: LpVec3([0.0; 3])
        }
    );
    via!(Clientbound, Animate { id: 5, action: 0 });
    via!(
        Clientbound,
        SwingAnimationPacket {
            entity_id: 5,
            hand: InteractionHand::OffHand,
            animation: SwingAnimation {
                kind: SwingAnimationType::Stab,
                duration: 6
            },
        }
    );
    via!(
        Clientbound,
        UpdateAttributes {
            entity_id: 5,
            attributes: vec![AttributeSnapshot {
                attribute: 3,
                base: 0.1,
                modifiers: vec![AttributeModifier {
                    id: id("minecraft:sprinting"),
                    amount: 0.3,
                    operation: AttributeOperation::AddMultipliedTotal,
                }],
            }],
        }
    );
    for path in [
        PositionPath::Linear([1.0, 2.0, 3.0]),
        PositionPath::Stepped(vec![([1.0; 3], VarInt(2)), ([0.5; 3], VarInt(1))]),
    ] {
        via!(
            Clientbound,
            EntityPositionSync {
                id: 5,
                path,
                y_rot: 90.0,
                x_rot: 0.0,
                on_ground: true
            }
        );
    }
    // path type 1 with no steps
    assert!(matches!(
        decode_exact::<EntityPositionSync>(&unhex("05 01 00 00000000 00000000 00")),
        Err(DecodeError::Invalid(_))
    ));
    via!(
        Clientbound,
        MoveEntityRot {
            entity_id: 5,
            on_ground: false,
            y_rot: 1,
            x_rot: -1
        }
    );
}

#[test]
fn move_entity_deltas() {
    let step = DeltaStep {
        ticks: 2,
        xa: 1,
        ya: -1,
        za: 300,
    };
    let b = via!(
        Clientbound,
        MoveEntityPos {
            entity_id: 5,
            delta: VecDelta::Stepped(vec![step, step]),
            on_ground: true
        }
    );
    assert_eq!(b[..2], [5, 0b101]);
    let b = via!(
        Clientbound,
        MoveEntityPos {
            entity_id: 5,
            delta: VecDelta::Linear {
                xa: 1,
                ya: 2,
                za: 3
            },
            on_ground: false
        }
    );
    assert_eq!(b, unhex("05 00 0001 0002 0003"));
    via!(
        Clientbound,
        MoveEntityPosRot {
            entity_id: 5,
            delta: VecDelta::Stepped(vec![step]),
            y_rot: 3,
            x_rot: 4,
            on_ground: true
        }
    );
    via!(
        Clientbound,
        MoveEntityPosRot {
            entity_id: 5,
            delta: VecDelta::Linear {
                xa: 0,
                ya: 0,
                za: 0
            },
            y_rot: 3,
            x_rot: 4,
            on_ground: false
        }
    );
    // a step count larger than the remaining bytes allow
    let mut b = vec![5];
    let mut w = BytesMut::new();
    write_varint(&mut w, 1000 << 1);
    b.extend_from_slice(&w);
    b.extend_from_slice(&[0; 14]);
    assert!(matches!(
        decode_exact::<MoveEntityPos>(&b),
        Err(DecodeError::TooLarge {
            what: "VecDelta",
            ..
        })
    ));
}

#[test]
fn entity_data() {
    let entry = |index, serializer, value| EntityDataEntry {
        index,
        serializer,
        value,
    };
    let items = vec![
        entry(0, ser::BYTE, EntityDataValue::Byte(1)),
        entry(1, ser::INT, EntityDataValue::VarInt(300)),
        entry(2, ser::FLOAT, EntityDataValue::Float(1.5)),
        entry(
            3,
            ser::OPTIONAL_COMPONENT,
            EntityDataValue::OptionalComponent(Some(text("n"))),
        ),
        entry(4, ser::BOOLEAN, EntityDataValue::Boolean(true)),
        entry(5, ser::OPTIONAL_UNSIGNED_INT, EntityDataValue::VarInt(0)),
        entry(6, ser::VECTOR3, EntityDataValue::Vec3([1.0, 2.0, 3.0])),
        entry(7, ser::LONG, EntityDataValue::Long(-1)),
        entry(8, ser::STRING, EntityDataValue::String("s".into())),
        entry(9, ser::COMPONENT, EntityDataValue::Component(text("c"))),
        entry(
            10,
            ser::QUATERNION,
            EntityDataValue::Quaternion([0.0, 0.0, 0.0, 1.0]),
        ),
        entry(
            11,
            ser::BLOCK_POS,
            EntityDataValue::BlockPos(BlockPos::new(1, 2, 3)),
        ),
        entry(
            12,
            ser::OPTIONAL_BLOCK_POS,
            EntityDataValue::OptionalBlockPos(None),
        ),
        entry(
            13,
            ser::OPTIONAL_LIVING_ENTITY_REFERENCE,
            EntityDataValue::OptionalUuid(Some(NOTCH)),
        ),
        entry(
            14,
            ser::OPTIONAL_GLOBAL_POS,
            EntityDataValue::OptionalGlobalPos(Some(GlobalPos {
                dimension: overworld(),
                pos: BlockPos::new(0, 0, 0),
            })),
        ),
    ];
    let b = via!(Clientbound, SetEntityData { id: 5, items });
    assert_eq!(b.last(), Some(&0xff));
    assert_eq!(
        enc(&SetEntityData {
            id: 5,
            items: vec![]
        }),
        [5, 0xff]
    );
    assert_eq!(
        enc(&SetEntityData {
            id: 5,
            items: vec![entry(0, ser::BYTE, EntityDataValue::Byte(1))]
        }),
        [5, 0, ser::BYTE as u8, 1, 0xff]
    );
    assert_eq!(
        decode_exact::<SetEntityData>(&[5, 0, ser::ITEM_STACK as u8, 0, 0xff])
            .unwrap()
            .items[0]
            .value,
        EntityDataValue::ItemStack(Box::new(ItemStack::empty()))
    );
}

fn particle_id(name: &str) -> i32 {
    lux_data::builtin_registries::PARTICLE_TYPE
        .id(name)
        .unwrap()
}

fn data_value(serializer: i32, v: EntityDataValue) -> Vec<u8> {
    let b = via!(
        Clientbound,
        SetEntityData {
            id: 1,
            items: vec![EntityDataEntry {
                index: 0,
                serializer,
                value: v
            }]
        }
    );
    // id, index, serializer ... EOF
    b[3..b.len() - 1].to_vec()
}

#[test]
fn entity_data_particles() {
    let dust = particle_id("minecraft:dust");
    let p = |type_id, options| Particle { type_id, options };
    let mut want = vec![dust as u8];
    want.extend(0x00ff_0000i32.to_be_bytes());
    want.extend(1.5f32.to_be_bytes());
    let dust_p = p(
        dust,
        ParticleOptions::Dust {
            color: 0x00ff_0000,
            scale: 1.5,
        },
    );
    assert_eq!(
        data_value(ser::PARTICLE, EntityDataValue::Particle(dust_p.clone())),
        want
    );

    // The vanilla constructor clamps the scale into [0.01, 4.0].
    let mut big = vec![dust as u8];
    big.extend(7i32.to_be_bytes());
    big.extend(10.0f32.to_be_bytes());
    assert_eq!(
        decode_exact::<Particle>(&big).unwrap(),
        p(
            dust,
            ParticleOptions::Dust {
                color: 7,
                scale: 4.0
            }
        )
    );

    let flame = particle_id("minecraft:flame");
    assert_eq!(enc(&p(flame, ParticleOptions::Simple)), [flame as u8]);
    let block = particle_id("minecraft:block");
    assert_eq!(
        enc(&p(block, ParticleOptions::Block(300))),
        [block as u8, 0xac, 0x02]
    );

    let vib = particle_id("minecraft:vibration");
    let v = p(
        vib,
        ParticleOptions::Vibration {
            destination: PositionSource::Entity {
                id: 9,
                y_offset: 0.5,
            },
            arrival_in_ticks: 20,
        },
    );
    let mut want = vec![vib as u8, 1, 9];
    want.extend(0.5f32.to_be_bytes());
    want.push(20);
    assert_eq!(rt(&v), want);
    let trail = particle_id("minecraft:trail");
    rt(&p(
        trail,
        ParticleOptions::Trail {
            target: [1.0, -2.0, 3.5],
            color: -1,
            duration: 40,
        },
    ));
    rt(&p(
        vib,
        ParticleOptions::Vibration {
            destination: PositionSource::Block(BlockPos::new(1, 2, 3)),
            arrival_in_ticks: 0,
        },
    ));

    let list = vec![dust_p, p(flame, ParticleOptions::Simple)];
    let b = data_value(ser::PARTICLES, EntityDataValue::Particles(list));
    assert_eq!((b[0], b[1], b[b.len() - 1]), (2, dust as u8, flame as u8));

    let item = particle_id("minecraft:item");
    let stone = item_id("minecraft:stone");
    let template = ItemStackTemplate {
        item: id("minecraft:stone"),
        count: -2,
        components: DataComponentPatch::default(),
    };
    let b = data_value(
        ser::PARTICLE,
        EntityDataValue::Particle(p(item, ParticleOptions::Item(template))),
    );
    let mut want = vec![item as u8, stone as u8];
    want.extend(enc(&VarInt(-2)));
    want.extend([0, 0]);
    assert_eq!(b, want);
    // `ItemStackTemplate` rejects count 0 and air
    for bad in [[item as u8, stone as u8, 0, 0, 0], [item as u8, 0, 1, 0, 0]] {
        assert!(matches!(
            decode_exact::<Particle>(&bad),
            Err(DecodeError::Invalid("Item must be non-empty"))
        ));
    }
    assert!(matches!(
        decode_exact::<Particle>(&[0x90, 0x4e]),
        Err(DecodeError::Invalid(_))
    ));
}

#[test]
fn entity_data_villager_painting_profile() {
    let vd = VillagerData {
        villager_type: 1,
        profession: 2,
        level: 3,
    };
    assert_eq!(
        data_value(ser::VILLAGER_DATA, EntityDataValue::VillagerData(vd)),
        [1, 2, 3]
    );

    assert_eq!(
        data_value(
            ser::PAINTING_VARIANT,
            EntityDataValue::PaintingVariant(Box::new(Holder::Reference(4)))
        ),
        [5]
    );
    let direct = PaintingVariant {
        width: 2,
        height: 1,
        asset_id: id("minecraft:kebab"),
        title: Some(text("t")),
        author: None,
    };
    let b = data_value(
        ser::PAINTING_VARIANT,
        EntityDataValue::PaintingVariant(Box::new(Holder::Direct(direct))),
    );
    assert_eq!(&b[..4], [0, 2, 1, 15]);
    assert_eq!(b.last(), Some(&0));

    let partial = ResolvableProfile {
        contents: ProfileContents::Partial {
            name: Some("Notch".into()),
            id: None,
            properties: PropertyMap::default(),
        },
        skin_patch: SkinPatch::default(),
    };
    assert_eq!(
        data_value(
            ser::RESOLVABLE_PROFILE,
            EntityDataValue::ResolvableProfile(Box::new(partial))
        ),
        unhex(r#"00 01 05"Notch" 00 00 00 00 00 00"#)
    );
    let full = ResolvableProfile {
        contents: ProfileContents::Full(notch_profile()),
        skin_patch: SkinPatch {
            body: Some(id("minecraft:entity/player/slim/alex")),
            cape: None,
            elytra: None,
            slim_model: Some(true),
        },
    };
    let b = data_value(
        ser::RESOLVABLE_PROFILE,
        EntityDataValue::ResolvableProfile(Box::new(full)),
    );
    assert_eq!((b[0], &b[b.len() - 4..]), (1, &[0, 0, 1, 1][..]));
    let too_long = ResolvableProfile {
        contents: ProfileContents::Partial {
            name: Some("x".repeat(17)),
            id: None,
            properties: PropertyMap::default(),
        },
        skin_patch: SkinPatch::default(),
    };
    assert!(matches!(
        too_long.encode(&mut BytesMut::new()),
        Err(EncodeError::TooLarge {
            what: "string",
            len: 17,
            max: 16
        })
    ));
}

#[test]
fn other_clientbound_packets() {
    via!(
        Clientbound,
        Respawn {
            spawn_info: spawn_info(),
            data_to_keep: 3
        }
    );
    let mut si = spawn_info();
    si.previous_game_type = OptionalVarInt(Some(0));
    si.last_death_location = Some(GlobalPos {
        dimension: overworld(),
        pos: BlockPos::new(-1, 2, -3),
    });
    via!(
        Clientbound,
        Login {
            spawn_info: si,
            hardcore: true,
            ..login_packet()
        }
    );
    via!(Clientbound, SetChunkCacheCenter { x: -1, z: 1 });
    let change = PositionMoveRotation {
        position: [1.0, 2.0, 3.0],
        delta_movement: [0.0; 3],
        y_rot: 5.0,
        x_rot: -5.0,
    };
    via!(
        Clientbound,
        PlayerPosition {
            id: 1,
            change: change.clone(),
            relatives: 0x18
        }
    );
    via!(
        Clientbound,
        TeleportEntity {
            id: 1,
            change,
            relatives: 0,
            on_ground: true
        }
    );
    via!(Clientbound, StartConfiguration);
    via!(Clientbound, BundleDelimiter);
    via!(Clientbound, ChunkBatchStart);
    via!(Clientbound, ChunkBatchFinished { batch_size: 49 });
    via!(
        Clientbound,
        ServerData {
            motd: text("A server"),
            icon_bytes: None
        }
    );
    via!(
        Clientbound,
        ServerData {
            motd: text("A server"),
            icon_bytes: Some(Bytes::from_static(b"\x89PNG"))
        }
    );
    via!(Clientbound, CookieRequest { key: id("a:b") });
    via!(
        Clientbound,
        ClientboundCustomPayload {
            id: id("a:b"),
            data: Rest(Bytes::new())
        }
    );
    via!(
        Clientbound,
        Disconnect {
            reason: text("bye")
        }
    );
    via!(Clientbound, ClientboundKeepAlive { id: 1 });
    via!(Clientbound, Ping { id: 1 });
    via!(Clientbound, PongResponse { time: 1 });
    via!(Clientbound, PostEffects { effects: vec![] });
    via!(Clientbound, UpdateTags { tags: vec![] });
}

#[test]
fn serverbound_packets() {
    let flags = MoveFlags {
        on_ground: true,
        horizontal_collision: true,
    };
    assert_eq!(enc(&flags), [3]);
    let b = via!(
        Serverbound,
        AcceptTeleportation {
            id: 1,
            x: 1.5,
            y: -2.0,
            z: 3.0,
            y_rot: 90.0,
            x_rot: -45.0,
        }
    );
    assert_eq!(
        b,
        unhex("01 3ff8000000000000 c000000000000000 4008000000000000 42b40000 c2340000")
    );
    via!(
        Serverbound,
        ChunkBatchReceived {
            desired_chunks_per_tick: 9.5
        }
    );
    via!(
        Serverbound,
        ClientInformation {
            information: info()
        }
    );
    via!(Serverbound, ClientTickEnd);
    via!(Serverbound, ConfigurationAcknowledged);
    via!(
        Serverbound,
        CookieResponse {
            key: id("a:b"),
            payload: None
        }
    );
    via!(
        Serverbound,
        CustomClickAction {
            id: id("a:b"),
            payload: ClickPayload(None)
        }
    );
    via!(
        Serverbound,
        ServerboundCustomPayload {
            id: id("a:b"),
            data: Rest(Bytes::from_static(b"x"))
        }
    );
    via!(Serverbound, ServerboundKeepAlive { id: 1 });
    via!(
        Serverbound,
        MovePlayerPos {
            pos: [1.0, 2.0, 3.0],
            flags
        }
    );
    via!(
        Serverbound,
        MovePlayerPosRot {
            pos: [1.0, 2.0, 3.0],
            y_rot: 1.0,
            x_rot: 2.0,
            flags: MoveFlags::default()
        }
    );
    via!(
        Serverbound,
        MovePlayerRot {
            y_rot: 1.0,
            x_rot: 2.0,
            flags
        }
    );
    via!(Serverbound, MovePlayerStatusOnly { flags });
    via!(Serverbound, PingRequest { time: 1 });
    let b = via!(Serverbound, ServerboundPlayerAbilities { flying: true });
    assert_eq!(b, [2]);
    for action in [
        PlayerActionKind::StartDestroyBlock,
        PlayerActionKind::ChangeDestroyDirection,
        PlayerActionKind::Stab,
    ] {
        via!(
            Serverbound,
            PlayerAction {
                action,
                pos: BlockPos::new(1, -64, 1),
                direction: 1,
                sequence: 7
            }
        );
    }
    via!(
        Serverbound,
        PlayerCommand {
            id: 1,
            action: PlayerCommandAction::StartFallFlying,
            data: 0
        }
    );
    via!(Serverbound, PlayerInput { input: 0x7f });
    via!(Serverbound, PlayerLoaded);
    via!(Serverbound, Pong { id: 1 });
    via!(Serverbound, Punch);
    via!(
        Serverbound,
        ResourcePack {
            id: NOTCH,
            action: ResourcePackAction::Accepted
        }
    );
    via!(Serverbound, SetCarriedItem { slot: 8 });
}

#[test]
fn encode_errors() {
    // entity data: the end-marker index and a value/serializer mismatch are EncoderExceptions
    let data = |index, serializer| SetEntityData {
        id: 1,
        items: vec![EntityDataEntry {
            index,
            serializer,
            value: EntityDataValue::Byte(1),
        }],
    };
    let invalid =
        |p: SetEntityData| matches!(p.encode(&mut BytesMut::new()), Err(EncodeError::Invalid(_)));
    assert!(invalid(data(0xFF, ser::BYTE)));
    assert!(invalid(data(0, ser::INT)));
    assert!(!invalid(data(0xFE, ser::BYTE)));
    // villager level decodes clamped to 1
    let mut b = BytesMut::new();
    for v in [1, 2, -5] {
        write_varint(&mut b, v);
    }
    assert_eq!(decode_exact::<VillagerData>(&b).unwrap().level, 1);
    // Holder and packed signature ids wrap at the i32 bounds like Java's `+ 1` / `- 1`
    for n in [i32::MIN, i32::MAX] {
        rt(&Holder::<VillagerData>::Reference(n));
        rt(&MessageSignaturePacked::Id(n));
    }
    let mut b = BytesMut::new();
    write_varint(&mut b, i32::MIN);
    assert_eq!(
        decode_exact::<Holder<VillagerData>>(&b).unwrap(),
        Holder::Reference(i32::MAX)
    );
    assert_eq!(enc(&Holder::<VillagerData>::Reference(i32::MAX)), &b[..]);
    // component NBT carrying a string over 65535 bytes: EncoderException, not a panic
    let big = text(&"a".repeat(65536));
    assert!(matches!(
        big.encode(&mut BytesMut::new()),
        Err(EncodeError::Nbt(lux_nbt::NbtError::StringTooLong { .. }))
    ));
    // nesting deeper than the NBT read limit (512) still encodes: vanilla only fails here on a
    // JVM StackOverflowError, which has no deterministic depth to match
    let mut deep = text("x");
    for _ in 0..1_000 {
        deep = text("").append(deep);
    }
    assert!(deep.encode(&mut BytesMut::new()).is_ok());
    // login disconnect JSON is capped at 262144 UTF-16 units
    let p = login::LoginDisconnect {
        reason: text(&"a".repeat(262144)),
    };
    assert!(matches!(
        p.encode(&mut BytesMut::new()),
        Err(EncodeError::TooLarge {
            what: "string",
            max: 262144,
            ..
        })
    ));
    // a payload over its Rest cap
    assert!(matches!(
        Rest::<4>(Bytes::from_static(b"abcde")).encode(&mut BytesMut::new()),
        Err(EncodeError::TooLarge {
            what: "payload",
            len: 5,
            max: 4
        })
    ));
}

fn item_id(name: &str) -> i32 {
    lux_data::builtin_registries::ITEM.id(name).unwrap()
}

fn component_id(name: &str) -> i32 {
    lux_data::builtin_registries::DATA_COMPONENT_TYPE
        .id(name)
        .unwrap()
}

fn stack(name: &str, count: i32) -> ItemStack {
    ItemStack::new(id(name), count)
}

#[test]
fn item_stack_codec() {
    // empty stack and empty patch
    assert_eq!(rt(&ItemStack::empty()), [0]);
    assert_eq!(rt(&DataComponentPatch::default()), [0, 0]);
    assert_eq!(
        decode_exact::<ItemStack>(&[0xff, 0xff, 0xff, 0xff, 0x0f]).unwrap(),
        ItemStack::empty()
    );
    let stone = item_id("minecraft:stone") as u8;
    assert_eq!(rt(&stack("minecraft:stone", 3)), [3, stone, 0, 0]);

    // simple components in map order, then the removed ones
    let mut s = stack("minecraft:diamond_sword", 1);
    let damage = component_id("minecraft:damage");
    let unbreakable = component_id("minecraft:unbreakable");
    let rarity = component_id("minecraft:rarity");
    let name = component_id("minecraft:custom_name");
    let lore = component_id("minecraft:lore");
    let model = component_id("minecraft:item_model");
    let color = component_id("minecraft:dyed_color");
    let glint = component_id("minecraft:enchantment_glint_override");
    let charge = component_id("minecraft:minimum_attack_charge");
    s.components.put(damage, Some(ComponentValue::Int(300)));
    s.components.put(rarity, None);
    s.components.put(unbreakable, Some(ComponentValue::Unit));
    s.components
        .put(name, Some(ComponentValue::Component(Box::new(text("n")))));
    s.components
        .put(lore, Some(ComponentValue::Lines(vec![text("l")])));
    s.components
        .put(model, Some(ComponentValue::Identifier(id("a:b"))));
    s.components
        .put(color, Some(ComponentValue::Rgb(0x0102_0304)));
    s.components.put(glint, Some(ComponentValue::Bool(true)));
    s.components.put(charge, Some(ComponentValue::Float(1.0)));
    let sword = item_id("minecraft:diamond_sword");
    let mut want = vec![1];
    want.extend(enc(&VarInt(sword)));
    want.extend([8, 1]);
    want.extend(enc(&VarInt(damage)));
    want.extend([0xac, 0x02]);
    want.extend(enc(&VarInt(unbreakable)));
    want.extend(enc(&VarInt(name)));
    want.extend(unhex(r#"08 0001 "n""#));
    want.extend(enc(&VarInt(lore)));
    want.extend(unhex(r#"01 08 0001 "l""#));
    want.extend(enc(&VarInt(model)));
    want.extend(unhex(r#"03 "a:b""#));
    want.extend(enc(&VarInt(color)));
    want.extend([1, 2, 3, 4]);
    want.extend(enc(&VarInt(glint)));
    want.push(1);
    want.extend(enc(&VarInt(charge)));
    want.extend([0x3f, 0x80, 0, 0]);
    want.extend(enc(&VarInt(rarity)));
    assert_eq!(rt(&s), want);

    // out-of-range enum ids fall back to 0 (`OutOfBoundsStrategy.ZERO`)
    let mut b = vec![1, stone, 1, 0];
    b.extend(enc(&VarInt(rarity)));
    b.push(9);
    let d = decode_exact::<ItemStack>(&b).unwrap();
    assert_eq!(
        d.components.get(rarity),
        Some(&Some(ComponentValue::Ordinal(0)))
    );

    // a repeated type replaces the earlier entry
    let mut b = vec![1, stone, 1, 1];
    b.extend(enc(&VarInt(damage)));
    b.push(5);
    b.extend(enc(&VarInt(damage)));
    let d = decode_exact::<ItemStack>(&b).unwrap();
    assert_eq!(d.components.entries(), &[(damage, None)]);

    // unknown item / component ids, an unported component, too many lore lines
    assert!(decode_exact::<ItemStack>(&[1, 0xff, 0x7f, 0, 0]).is_err());
    assert!(decode_exact::<ItemStack>(&[1, stone, 1, 0, 0xff, 0x7f]).is_err());
    let mut b = vec![1, stone, 1, 0];
    b.extend(enc(&VarInt(component_id("minecraft:attribute_modifiers"))));
    b.push(0);
    assert!(matches!(
        decode_exact::<ItemStack>(&b),
        Err(DecodeError::Invalid("Unsupported data component"))
    ));
    let mut b = vec![1, stone, 1, 0];
    b.extend(enc(&VarInt(lore)));
    b.extend([0x81, 0x02]);
    assert!(decode_exact::<ItemStack>(&b).is_err());

    // encode rejects a value of the wrong shape and an out-of-range ordinal
    for v in [ComponentValue::Float(1.0), ComponentValue::Ordinal(4)] {
        let mut s = stack("minecraft:stone", 1);
        s.components.put(rarity, Some(v));
        assert!(matches!(
            s.encode(&mut BytesMut::new()),
            Err(EncodeError::Invalid(_))
        ));
    }

    // `STREAM_CODEC` rejects the empty stack both ways
    assert!(read_non_empty(&mut &[0u8][..]).is_err());
    assert!(write_non_empty(&mut BytesMut::new(), &ItemStack::empty()).is_err());
    assert_eq!(
        read_non_empty(&mut &[2, stone, 0, 0][..]).unwrap(),
        stack("minecraft:stone", 2)
    );
}

#[test]
fn container_and_equipment_packets() {
    let stone = item_id("minecraft:stone") as u8;
    let b = via!(
        Clientbound,
        ContainerSetContent {
            container_id: 0,
            state_id: 7,
            items: vec![ItemStack::empty(), stack("minecraft:stone", 64)],
            carried_item: ItemStack::empty(),
        }
    );
    assert_eq!(b, [0, 7, 2, 0, 64, stone, 0, 0, 0]);
    // the list has no upper bound, but a negative count fails (`initialArraySize cannot be negative`)
    assert!(matches!(
        decode_exact::<ContainerSetContent>(&[1, 2, 0xff, 0xff, 0xff, 0xff, 0x0f, 0]),
        Err(DecodeError::Invalid(_))
    ));

    let b = via!(
        Clientbound,
        ContainerSetSlot {
            container_id: 1,
            state_id: 2,
            slot: -1,
            item_stack: stack("minecraft:stone", 1),
        }
    );
    assert_eq!(b, [1, 2, 0xff, 0xff, 1, stone, 0, 0]);

    let b = via!(
        Clientbound,
        SetEquipment {
            entity: 9,
            slots: vec![
                (EquipmentSlot::MainHand, stack("minecraft:stone", 1)),
                (EquipmentSlot::Saddle, ItemStack::empty()),
            ],
        }
    );
    assert_eq!(b, [9, 0x80, 1, stone, 0, 0, 7, 0]);
    // ordinal 8 is out of range
    assert!(decode_exact::<SetEquipment>(&[9, 8, 0]).is_err());
    // an empty list writes only the entity id, which vanilla then fails to read back
    let empty = SetEquipment {
        entity: 9,
        slots: vec![],
    };
    assert_eq!(enc(&empty), [9]);
    assert!(decode_exact::<SetEquipment>(&[9]).is_err());
}

#[test]
fn m4_and_m5_play_packets_roundtrip() {
    via!(
        Clientbound,
        BlockUpdate {
            pos: BlockPos::new(10, -60, -5),
            block_state: 42,
        }
    );
    via!(
        Clientbound,
        SectionBlocksUpdate {
            section_pos: SectionPos::of(1, -4, -1),
            states: vec![VarLong((42i64 << 12) | 0x123)],
        }
    );
    via!(Clientbound, BlockChangedAck { sequence: 19 });
    via!(
        Clientbound,
        BlockDestruction {
            id: 7,
            pos: BlockPos::new(1, -60, 1),
            progress: 5,
        }
    );
    via!(
        Clientbound,
        OpenScreen {
            container_id: 2,
            menu_type: 2,
            title: text("Chest"),
        }
    );
    via!(
        Clientbound,
        ContainerSetData {
            container_id: 2,
            id: 0,
            value: 150,
        }
    );
    via!(Clientbound, ContainerClose { container_id: 2 });
    via!(
        Clientbound,
        SetCursorItem {
            contents: stack("minecraft:stone", 3),
        }
    );
    via!(
        Clientbound,
        SetPlayerInventory {
            slot: 0,
            contents: stack("minecraft:dirt", 5),
        }
    );
    via!(
        Clientbound,
        OpenSignEditor {
            pos: BlockPos::new(0, -60, 0),
            slot: SignTextSlot::Front,
        }
    );
    via!(
        Clientbound,
        LevelEvent {
            event_type: 2001,
            pos: BlockPos::new(0, -60, 0),
            data: 1,
            global_event: false,
        }
    );
    via!(
        Clientbound,
        Sound {
            sound: Holder::Reference(0),
            source: SoundSource::Blocks,
            x: 8,
            y: -480,
            z: 8,
            volume: 1.0,
            pitch: 1.0,
            seed: 42,
        }
    );
    via!(Clientbound, HurtAnimation { id: 3, yaw: 90.0 });
    via!(
        Clientbound,
        DamageEvent {
            entity_id: 3,
            source_type: 1,
            source_cause_id: OptionalVarInt(Some(2)),
            source_direct_id: OptionalVarInt(None),
            source_position: Some([1.0, 2.0, 3.0]),
        }
    );
    via!(
        Clientbound,
        SetHealth {
            health: 18.0,
            food: 20,
            saturation: 5.0,
        }
    );
    via!(
        Clientbound,
        PlayerCombatKill {
            player_id: 3,
            message: text("fell"),
        }
    );
    via!(
        Clientbound,
        SetExperience {
            experience_progress: 0.5,
            experience_level: 3,
            total_experience: 25,
        }
    );
    via!(
        Clientbound,
        UpdateMobEffect {
            entity_id: 3,
            effect: 0,
            amplifier: 1,
            duration_ticks: 200,
            flags: 2,
        }
    );
    via!(
        Clientbound,
        RemoveMobEffect {
            entity_id: 3,
            effect: 0,
        }
    );
    via!(
        Clientbound,
        TakeItemEntity {
            item_id: 10,
            player_id: 3,
            amount: 4,
        }
    );
    via!(
        Clientbound,
        Explode {
            center: [0.5, -59.5, 0.5],
            radius: 4.0,
            block_count: 12,
            player_knockback: Some([0.1, 0.5, 0.0]),
            explosion_particle: Particle {
                type_id: 0,
                options: ParticleOptions::Simple,
            },
            explosion_sound: Holder::Reference(0),
            block_particles: vec![WeightedExplosionParticle {
                value: ExplosionParticleInfo {
                    particle: Particle {
                        type_id: 0,
                        options: ParticleOptions::Simple,
                    },
                    scaling: 1.0,
                    speed: 1.0,
                },
                weight: 1,
            }],
            play_sound: true,
        }
    );

    via!(
        Serverbound,
        UseItemOn {
            hand: InteractionHand::MainHand,
            hit_result: BlockHitResult::on_face(BlockPos::new(1, -61, 1), Direction::Up),
            sequence: 1,
        }
    );
    via!(
        Serverbound,
        UseItem {
            hand: InteractionHand::MainHand,
            sequence: 2,
            y_rot: 45.0,
            x_rot: 0.0,
        }
    );
    let stone_stack = stack("minecraft:stone", 2);
    via!(
        Serverbound,
        ContainerClick {
            container_id: 0,
            state_id: 1,
            slot_num: 9,
            button_num: 0,
            container_input: ContainerInput::Pickup,
            changed_slots: vec![(9, HashedStack::empty())],
            carried_item: HashedStack::from_stack(&stone_stack),
        }
    );
    via!(Serverbound, ServerboundContainerClose { container_id: 1 });
    via!(
        Serverbound,
        SetCreativeModeSlot {
            slot_num: 36,
            item_stack: stone_stack.clone(),
        }
    );
    via!(
        Serverbound,
        PickItemFromBlock {
            pos: BlockPos::new(0, -61, 0),
            include_data: false,
        }
    );
    via!(
        Serverbound,
        SignUpdate {
            pos: BlockPos::new(0, -60, 0),
            lines: ["a".into(), "b".into(), "".into(), "d".into()],
            slot: SignTextSlot::Front,
        }
    );
    via!(Serverbound, Attack { entity_id: 5 });
    via!(
        Serverbound,
        Interact {
            entity_id: 5,
            hand: InteractionHand::MainHand,
            location: LpVec3([0.0, 1.0, 0.0]),
            using_secondary_action: false,
        }
    );
    via!(
        Serverbound,
        ClientCommand {
            action: ClientCommandAction::PerformRespawn,
        }
    );
    via!(
        Clientbound,
        BlockEvent {
            pos: BlockPos::new(1, 64, 2),
            b0: 0,
            b1: 4,
            block: 99,
        }
    );
    via!(
        Serverbound,
        CommandSuggestion {
            id: 7,
            command: "/tp @".into(),
        }
    );
    via!(
        Clientbound,
        CommandSuggestions {
            id: 7,
            start: 4,
            length: 1,
            suggestions: vec![SuggestionEntry {
                text: "@p".into(),
                tooltip: Some(Component::literal("Nearest player")),
            }],
        }
    );
    via!(
        Clientbound,
        SetObjective {
            objective_name: "kills".into(),
            method: 0,
            display_name: Component::literal("Kills"),
            render_type: ObjectiveRenderType::Integer,
            number_format: Some(NumberFormat::Blank),
        }
    );
    via!(
        Clientbound,
        SetScore {
            owner: "Steve".into(),
            objective_name: "kills".into(),
            score: 42,
            display: None,
            number_format: Some(NumberFormat::Fixed(Component::literal("42"))),
        }
    );
    via!(
        Clientbound,
        ResetScore {
            owner: "Steve".into(),
            objective_name: Some("kills".into()),
        }
    );
    via!(
        Clientbound,
        SetDisplayObjective {
            slot: DisplaySlot::Sidebar,
            objective_name: "kills".into(),
        }
    );
    via!(
        Clientbound,
        SetPlayerTeam {
            name: "red".into(),
            method: 0,
            parameters: Some(TeamParameters {
                display_name: Component::literal("Red"),
                player_prefix: Component::literal("[R] "),
                player_suffix: Component::empty(),
                nametag_visibility: TeamVisibility::Always,
                collision_rule: TeamCollisionRule::Always,
                color: Some(TeamColor::Red),
                options: 1,
            }),
            players: vec!["Steve".into()],
        }
    );
    via!(
        Clientbound,
        BossEvent {
            id: NOTCH,
            operation: BossBarOperation::Add {
                name: Component::literal("Boss"),
                progress: 0.75,
                color: BossBarColor::Purple,
                overlay: BossBarOverlay::Notched10,
                flags: 3,
            },
        }
    );
    via!(
        Clientbound,
        SetTitleText {
            text: Component::literal("Hello"),
        }
    );
    via!(
        Clientbound,
        SetTitlesAnimation {
            fade_in: 10,
            stay: 70,
            fade_out: 20,
        }
    );
    via!(Clientbound, ClearTitles { reset_times: true });
    via!(
        Clientbound,
        GameRuleValues {
            values: vec![(id("minecraft:keep_inventory"), "true".into())],
        }
    );
    via!(
        Clientbound,
        AwardStats {
            stats: vec![StatValue {
                stat_type: 8,
                value_id: 3,
                count: 42,
            }],
        }
    );
    via!(
        Clientbound,
        SelectAdvancementsTab {
            tab: Some(id("minecraft:story/root")),
        }
    );
    via!(
        Clientbound,
        UpdateAdvancements {
            should_reset: true,
            added: vec![PositionedAdvancement {
                id: id("minecraft:story/root"),
                value: AdvancementWire {
                    parent: None,
                    display: Some(AdvancementDisplayWire {
                        title: Component::literal("Minecraft"),
                        description: Component::literal("Story"),
                        icon: lux_protocol::types::item_stack::ItemStackTemplate {
                            item: id("minecraft:grass_block"),
                            count: 1,
                            components: DataComponentPatch::default(),
                        },
                        frame: AdvancementFrame::Task,
                        background: Some(id("minecraft:block/stone")),
                        show_toast: true,
                        hidden: false,
                    }),
                    requirements: vec![vec!["crafting_table".into()]],
                    sends_telemetry_event: false,
                },
                x: 0.0,
                y: 0.0,
            }],
            removed: vec![id("minecraft:old/root")],
            progress: vec![(
                id("minecraft:story/root"),
                vec![("crafting_table".into(), Some(1_700_000_000_000))],
            )],
            show_advancements: true,
        }
    );
    via!(
        Clientbound,
        MerchantOffers {
            container_id: 2,
            offers: vec![MerchantOfferWire {
                buy_a: ItemCostWire {
                    item_id: 1,
                    count: 3,
                    components: vec![],
                },
                sell: ItemStack::new(id("minecraft:bread"), 6),
                buy_b: None,
                out_of_stock: false,
                uses: 1,
                max_uses: 16,
                xp: 2,
                special_price_diff: -1,
                price_multiplier: 0.05,
                demand: 0,
            }],
            villager_level: 2,
            villager_xp: 12,
            show_progress: true,
            can_restock: true,
        }
    );
    via!(
        Clientbound,
        RecipeBookSettings {
            crafting_open: true,
            crafting_filtering: false,
            furnace_open: false,
            furnace_filtering: true,
            blast_open: false,
            blast_filtering: false,
            smoker_open: false,
            smoker_filtering: false,
        }
    );
    via!(
        Clientbound,
        RecipeBookAdd {
            entries: vec![RecipeBookEntryWire {
                id: 7,
                display: RecipeDisplayWire::Shapeless {
                    ingredients: vec![SlotDisplayWire::Item(1)],
                    result: SlotDisplayWire::ItemStack(
                        lux_protocol::types::item_stack::ItemStackTemplate {
                            item: id("minecraft:oak_planks"),
                            count: 4,
                            components: DataComponentPatch::default(),
                        },
                    ),
                    crafting_station: SlotDisplayWire::Item(1),
                },
                group: OptionalVarInt(Some(1)),
                category: 0,
                crafting_requirements: Some(vec![HolderSetWire::Ids(vec![1])]),
                flags: 3,
            }],
            replace: true,
        }
    );
    via!(
        Clientbound,
        RecipeBookRemove {
            recipes: vec![7, 9],
        }
    );
    via!(
        Clientbound,
        PlaceGhostRecipe {
            container_id: 1,
            recipe_display: RecipeDisplayWire::Stonecutter {
                input: SlotDisplayWire::Empty,
                result: SlotDisplayWire::AnyFuel,
                crafting_station: SlotDisplayWire::Empty,
            },
        }
    );
    via!(
        Clientbound,
        MapItemData {
            map_id: 5,
            scale: 1,
            locked: false,
            decorations: Some(vec![MapDecorationWire {
                decoration_type: 0,
                x: -10,
                y: 20,
                rot: 4,
                name: Some(Component::literal("Home")),
            }]),
            color_patch: Some(MapPatch {
                width: 2,
                height: 2,
                start_x: 10,
                start_y: 12,
                map_colors: vec![4, 5, 6, 7],
            }),
        }
    );
    via!(Serverbound, SelectTrade { item: 3 });
    via!(
        Serverbound,
        PlaceRecipe {
            container_id: 1,
            recipe: 42,
            use_max_items: true,
        }
    );
    via!(
        Serverbound,
        RecipeBookChangeSettings {
            book_type: 0,
            is_open: true,
            is_filtering: false,
        }
    );
    via!(Serverbound, RecipeBookSeenRecipe { recipe: 42 });
    via!(
        Serverbound,
        RenameItem {
            name: "Excalibur".into(),
        }
    );
    via!(
        Serverbound,
        SeenAdvancements {
            action: 0,
            tab: Some(id("minecraft:adventure/root")),
        }
    );
    assert_ne!(
        HashedPatchMap::from_patch(&DataComponentPatch::default()),
        HashedPatchMap {
            added: vec![(0, 1)],
            removed: vec![],
        }
    );
}
