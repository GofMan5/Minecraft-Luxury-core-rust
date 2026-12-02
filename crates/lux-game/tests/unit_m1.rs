//! Multi-core and M1 unit tests for `lux-game`.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use lux_core::chat::Component;
use lux_core::{ChunkPos, GameType, Vec3};
use lux_data::version;
use lux_game::commands::command_source_stack::CommandSourceStack;
use lux_game::commands::commands::Commands;
use lux_game::runtime::chunk_store::ShardedChunkStore;
use lux_game::runtime::compute_pool::ComputePool;
use lux_game::runtime::entity_dir::{EntitySnapshot, ShardedEntityDirectory};
use lux_game::runtime::region::RegionCoord;
use lux_game::server::level::chunk_tracking_view::ChunkTrackingView;
use lux_game::server::network::connection::{CommonShared, ConnId, ConnRef, Connection};
use lux_game::server::network::server_common_packet_listener_impl::{
    KEEP_ALIVE_INTERVAL_MS, handle_keep_alive, keep_connection_alive,
};
use lux_game::server::packs::vanilla_pack::VanillaPack;
use lux_game::world::level::chunk::level_chunk::LevelChunk;
use lux_game::world::level::levelgen::flat_level_source::FlatLevelSource;
use lux_protocol::packets::common::HumanoidArm;
use lux_protocol::types::command_node::flags;
use uuid::Uuid;

#[test]
fn vanilla_pack_builtin_minimal_has_all_32_synced_registries() {
    let pack = VanillaPack::builtin_minimal();
    assert_eq!(pack.synced_registries.len(), 32);
    assert_eq!(pack.offered_packs.len(), 1);
    assert_eq!(pack.offered_packs[0].namespace, "minecraft");
    assert_eq!(pack.offered_packs[0].id, "core");
    assert_eq!(pack.offered_packs[0].version, version::ID);
    assert!(pack.registry_id("worldgen/biome", "plains").is_some());
    assert_eq!(pack.registry_id("dimension_type", "overworld"), Some(0));
    assert_eq!(pack.config_frames.registry_data.len(), 32);
}

#[test]
fn vanilla_pack_loads_from_synthetic_directory() {
    let tmp = std::env::temp_dir().join(format!("lux_pack_test_{}", Uuid::new_v4()));
    let mc = tmp
        .join("vanilla")
        .join(version::ID)
        .join("data")
        .join("minecraft");

    for reg in lux_data::synced_registries::ALL {
        let rel = reg.name.strip_prefix("minecraft:").unwrap();
        let dir = mc.join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        if rel == "worldgen/biome" {
            std::fs::write(dir.join("plains.json"), "{}").unwrap();
            std::fs::write(dir.join("desert.json"), "{}").unwrap();
        } else {
            let entry_rel = reg.entries[0].strip_prefix("minecraft:").unwrap();
            let entry_path = dir.join(format!("{entry_rel}.json"));
            if let Some(parent) = entry_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(entry_path, "{}").unwrap();
        }
    }

    let pack = VanillaPack::load(&tmp).unwrap();
    assert_eq!(pack.synced_registries.len(), 32);
    // File ordering must sort `desert` (0) before `plains` (1)
    assert_eq!(pack.registry_id("worldgen/biome", "desert"), Some(0));
    assert_eq!(pack.registry_id("worldgen/biome", "plains"), Some(1));
    assert_eq!(pack.registry_id("dimension_type", "overworld"), Some(0));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn chunk_tracking_view_difference_moves_cleanly() {
    let prev = ChunkTrackingView::new(ChunkPos::new(0, 0), 10);
    let next = ChunkTrackingView::new(ChunkPos::new(1, 0), 10);

    let mut entered = Vec::new();
    let mut dropped = Vec::new();
    ChunkTrackingView::difference(
        Some(prev),
        Some(next),
        |p| entered.push(p),
        |p| dropped.push(p),
    );

    assert!(!entered.is_empty());
    assert_eq!(entered.len(), dropped.len());

    let mut all_prev = BTreeSet::new();
    prev.for_each(|p| {
        all_prev.insert((p.x, p.z));
    });
    for p in dropped {
        assert!(all_prev.remove(&(p.x, p.z)));
    }
    for p in entered {
        assert!(all_prev.insert((p.x, p.z)));
    }

    let mut all_next = BTreeSet::new();
    next.for_each(|p| {
        all_next.insert((p.x, p.z));
    });
    assert_eq!(all_prev, all_next);
}

#[test]
fn commands_dispatch_and_restricted_flags() {
    let cmds = Commands::new();
    let packet = cmds.to_packet(0);
    let op_packet = cmds.to_packet(4);

    let has_restricted_stop = |pkt: &lux_protocol::packets::play::Commands| {
        pkt.entries.iter().any(|n| match &n.stub {
            lux_protocol::types::command_node::NodeStub::Literal(name) if name == "stop" => {
                (n.flags & flags::RESTRICTED) != 0
            }
            _ => false,
        })
    };
    assert!(has_restricted_stop(&packet));
    assert!(!has_restricted_stop(&op_packet));

    let src_low = CommandSourceStack::dummy_for_permission(0);
    let _ = cmds.perform_command(src_low.clone(), "stop");
    let fb = src_low.feedback.lock().unwrap();
    assert!(!fb.is_empty());
}

#[test]
fn sharded_store_and_entity_dir_multithread_safety() {
    let generator = Arc::new(FlatLevelSource::default());
    let store = Arc::new(ShardedChunkStore::new(generator, true));
    let pool = Arc::new(ComputePool::new(4));
    let dir = Arc::new(ShardedEntityDirectory::new());

    let mut handles = Vec::new();
    for tid in 0..8 {
        let st = Arc::clone(&store);
        let d = Arc::clone(&dir);
        handles.push(thread::spawn(move || {
            for i in 0..16 {
                let cx = tid * 4 + (i % 4);
                let cz = i / 4;
                let ready = st.get_or_build_sync(ChunkPos::new(cx, cz));
                assert_eq!((ready.chunk.x, ready.chunk.z), (cx, cz));

                let eid = tid * 100 + i + 1;
                d.upsert(EntitySnapshot {
                    entity_id: eid,
                    conn_id: eid as u64,
                    uuid: Uuid::from_u128(eid as u128),
                    name: std::borrow::Cow::Owned(format!("P{eid}")),
                    is_player: true,
                    entity_type_id: 0,
                    extra_data: 0,
                    dim_id: 0,
                    chunk: ChunkPos::new(cx, cz),
                    pos: Vec3::new(f64::from(cx * 16), -60.0, f64::from(cz * 16)),
                    delta_movement: Vec3::ZERO,
                    y_rot: 0.0,
                    x_rot: 0.0,
                    y_head_rot: 0.0,
                    on_ground: true,
                    shared_flags: 0,
                    pose: 0,
                    skin_parts: 0x7F,
                    main_hand: HumanoidArm::Right,
                    game_mode: GameType::Creative,
                    health: 20.0,
                    experience_level: 0,
                    tags: Vec::new(),
                    custom_name: None,
                    sim_data: std::sync::Arc::from([]),
                    sim_data_version: 0,
                    conn: Some(Arc::new(DummyConn::new(eid as u64, 0))),
                    pairing_packets: std::sync::OnceLock::new(),
                });
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    let all = dir.all_sorted();
    assert_eq!(all.len(), 128);
    assert!(all.windows(2).all(|w| w[0].entity_id < w[1].entity_id));

    let pkt = store.get_or_build_sync(ChunkPos::new(0, 0));
    let raw = pkt.frame(false).body();
    assert!(!raw.is_empty());
    let flat_pkt = LevelChunk::with_biome_count(0, 0, 41, 67).to_packet();
    assert_eq!(flat_pkt.x, 0);
    let _ = pool;

    // Region coordinate boundaries
    assert_eq!(
        RegionCoord::from_chunk(ChunkPos::new(15, 0), 4),
        RegionCoord::overworld(0, 0)
    );
    assert_eq!(
        RegionCoord::from_chunk(ChunkPos::new(16, 0), 4),
        RegionCoord::overworld(1, 0)
    );
    assert_eq!(
        RegionCoord::from_chunk(ChunkPos::new(-1, 0), 4),
        RegionCoord::overworld(-1, 0)
    );
}

#[test]
fn keepalive_interval_and_timeout_contract() {
    assert_eq!(KEEP_ALIVE_INTERVAL_MS, 15_000);
    let dummy = Arc::new(DummyConn::new(1, 0));
    let cref: ConnRef = Arc::clone(&dummy) as ConnRef;

    // Before 15s: no packet, no disconnect
    keep_connection_alive(&cref, 14_999, true);
    assert_eq!(dummy.sent_count(), 0);
    assert!(dummy.disconnected.lock().unwrap().is_none());

    // At 15s: sends challenge and marks pending
    keep_connection_alive(&cref, 15_000, true);
    assert_eq!(dummy.sent_count(), 1);
    assert!(dummy.common.keep_alive_pending.load(Ordering::Relaxed));

    // Answer challenge -> clears pending and updates latency
    handle_keep_alive(&cref, 15_000, 15_020);
    assert!(!dummy.common.keep_alive_pending.load(Ordering::Relaxed));

    // Wait another 15s without answering -> timeout triggers disconnect
    keep_connection_alive(&cref, 30_000, true);
    assert_eq!(dummy.sent_count(), 2);
    keep_connection_alive(&cref, 45_000, true);
    assert!(dummy.disconnected.lock().unwrap().is_some());
}

struct DummyConn {
    id: u64,
    common: CommonShared,
    sent: std::sync::atomic::AtomicUsize,
    disconnected: std::sync::Mutex<Option<Component>>,
}

impl DummyConn {
    fn new(id: u64, now_ms: i64) -> Self {
        Self {
            id,
            common: CommonShared::new(0, now_ms),
            sent: std::sync::atomic::AtomicUsize::new(0),
            disconnected: std::sync::Mutex::new(None),
        }
    }

    fn sent_count(&self) -> usize {
        self.sent.load(Ordering::Relaxed)
    }
}

impl Connection for DummyConn {
    fn id(&self) -> ConnId {
        self.id
    }
    fn common(&self) -> &CommonShared {
        &self.common
    }
    fn send(&self, _frame: lux_protocol::frame::PreparedFrame) {
        self.sent.fetch_add(1, Ordering::Relaxed);
    }
    fn setup_inbound_protocol(&self, _protocol: lux_protocol::ConnectionProtocol) {}
    fn setup_outbound_protocol(&self, _protocol: lux_protocol::ConnectionProtocol) {}
    fn disconnect(&self, reason: Component) {
        *self.disconnected.lock().unwrap() = Some(reason);
    }
    fn is_connected(&self) -> bool {
        self.disconnected.lock().unwrap().is_none()
    }
    fn remote_address(&self) -> std::net::SocketAddr {
        "127.0.0.1:25565".parse().unwrap()
    }
    fn suspend_flushing(&self) {}
    fn resume_flushing(&self) {}
}
