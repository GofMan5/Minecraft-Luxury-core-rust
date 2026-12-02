//! port: net.minecraft.network.PacketProcessor @26.3

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use lux_core::GameProfile;
use lux_core::chat::Component;
use lux_game::server::minecraft_server::MinecraftServer;
use lux_game::server::network::connection::{
    ConnId, ConnRef, Connection, NetworkTick, ServerboundPacket,
};
use lux_game::server::network::server_game_packet_listener_impl::monotonic_millis;

use crate::network::connection::ConnHandle;
use crate::network::server_login_packet_listener_impl::make_initial_cookie;

const SHARDS: usize = 64;
const SMALL_SERVER_SCAN_THRESHOLD: usize = 256;
const MEDIUM_SERVER_SCAN_THRESHOLD: usize = 1024;
const SHARDS_PER_TICK_MEDIUM: usize = 16;
const SHARDS_PER_TICK_AT_SCALE: usize = 8;

pub enum Inbound {
    StartConfiguration {
        profile: GameProfile,
        transferred: bool,
    },
    Packet(ServerboundPacket),
    PlayPacket {
        seq: u64,
        packet: Box<lux_protocol::packets::play::Serverbound>,
    },
    Disconnected(Box<Component>),
}

#[repr(align(64))]
struct QueueSlot {
    queued: AtomicUsize,
    queue: Mutex<VecDeque<(ConnId, Inbound)>>,
}

pub struct PacketProcessor {
    queues: [QueueSlot; SHARDS],
    connections: [Mutex<IndexMap<ConnId, Arc<ConnHandle>>>; SHARDS],
    conn_count: AtomicUsize,
    drain_scratch: Mutex<VecDeque<(ConnId, Inbound)>>,
    lookup_scratch: Mutex<Vec<Option<Arc<ConnHandle>>>>,
    tick_scratch: Mutex<Vec<Arc<ConnHandle>>>,
    rate_limit: i32,
    tick_second_counter: AtomicUsize,
    tick_cursor: AtomicUsize,
}

impl PacketProcessor {
    #[inline]
    fn shard_idx(conn_id: ConnId) -> usize {
        (conn_id as usize) & (SHARDS - 1)
    }

    pub fn new(rate_limit: i32) -> Self {
        Self {
            queues: std::array::from_fn(|_| QueueSlot {
                queued: AtomicUsize::new(0),
                queue: Mutex::new(VecDeque::new()),
            }),
            connections: std::array::from_fn(|_| Mutex::new(IndexMap::new())),
            conn_count: AtomicUsize::new(0),
            drain_scratch: Mutex::new(VecDeque::new()),
            lookup_scratch: Mutex::new(Vec::new()),
            tick_scratch: Mutex::new(Vec::new()),
            rate_limit,
            tick_second_counter: AtomicUsize::new(0),
            tick_cursor: AtomicUsize::new(0),
        }
    }

    pub fn register(&self, conn: Arc<ConnHandle>) {
        let id = conn.id();
        let shard = Self::shard_idx(id);
        let prev = self.connections[shard]
            .lock()
            .expect("connections lock poisoned")
            .insert(id, conn);
        if prev.is_none() {
            self.conn_count.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn get(&self, id: ConnId) -> Option<Arc<ConnHandle>> {
        let shard = Self::shard_idx(id);
        self.connections[shard]
            .lock()
            .expect("connections lock poisoned")
            .get(&id)
            .cloned()
    }

    pub fn push(&self, conn_id: ConnId, msg: Inbound) {
        let shard = Self::shard_idx(conn_id);
        let slot = &self.queues[shard];
        slot.queue
            .lock()
            .expect("packet queue poisoned")
            .push_back((conn_id, msg));
        slot.queued.fetch_add(1, Ordering::Release);
    }

    pub fn clear_inbound_pause(&self, _conn: &ConnHandle) {}

    fn remove_conn(&self, shard: usize, conn_id: ConnId) {
        if self.connections[shard]
            .lock()
            .expect("connections lock poisoned")
            .swap_remove(&conn_id)
            .is_some()
        {
            self.conn_count.fetch_sub(1, Ordering::Relaxed);
        }
    }

    pub fn drain_and_process(&self, server: &mut MinecraftServer, now: i64) {
        let mut items = self
            .drain_scratch
            .lock()
            .expect("drain scratch lock poisoned");
        let mut handles = self
            .lookup_scratch
            .lock()
            .expect("lookup scratch lock poisoned");
        for shard in 0..SHARDS {
            let slot = &self.queues[shard];
            if slot.queued.load(Ordering::Acquire) == 0 {
                continue;
            }
            items.clear();
            {
                let mut q = slot.queue.lock().expect("packet queue poisoned");
                slot.queued.store(0, Ordering::Release);
                if q.is_empty() {
                    continue;
                }
                std::mem::swap(&mut *items, &mut *q);
            }
            handles.clear();
            {
                let map = self.connections[shard]
                    .lock()
                    .expect("connections lock poisoned");
                for (conn_id, _) in items.iter() {
                    handles.push(map.get(conn_id).cloned());
                }
            }
            for ((conn_id, msg), handle_opt) in items.drain(..).zip(handles.drain(..)) {
                let Some(handle) = handle_opt else {
                    continue;
                };
                let cref: ConnRef = handle;
                match msg {
                    Inbound::StartConfiguration {
                        profile,
                        transferred,
                    } => {
                        server.start_configuration(cref, make_initial_cookie(profile, transferred));
                    }
                    Inbound::Packet(pkt) => server.handle_packet(&cref, pkt, now),
                    Inbound::PlayPacket { seq, packet } => {
                        server.handle_play_packet(&cref, seq, ServerboundPacket::Play(packet), now)
                    }
                    Inbound::Disconnected(reason) => {
                        server.handle_disconnection(&cref, *reason);
                        self.remove_conn(shard, conn_id);
                    }
                }
            }
        }
    }

    pub fn outbound_backlog_bytes(&self) -> usize {
        let mut sum = 0usize;
        for shard in &self.connections {
            let map = shard.lock().expect("connections lock poisoned");
            for h in map.values() {
                sum = sum.saturating_add(h.pending_outbound_bytes());
            }
        }
        sum
    }

    pub fn tick_all(&self, server: &mut MinecraftServer) {
        let total = self.conn_count.load(Ordering::Relaxed);
        let (scan_count, tick_sec) = if total <= SMALL_SERVER_SCAN_THRESHOLD {
            let cnt = self.tick_second_counter.fetch_add(1, Ordering::Relaxed) + 1;
            let sec = if cnt >= 20 {
                self.tick_second_counter.store(0, Ordering::Relaxed);
                true
            } else {
                false
            };
            (SHARDS, sec)
        } else if total <= MEDIUM_SERVER_SCAN_THRESHOLD {
            (SHARDS_PER_TICK_MEDIUM, true)
        } else {
            (SHARDS_PER_TICK_AT_SCALE, true)
        };
        let start_shard = self.tick_cursor.fetch_add(scan_count, Ordering::Relaxed) & (SHARDS - 1);

        let mut handles = self
            .tick_scratch
            .lock()
            .expect("tick scratch lock poisoned");
        let mut closed: Vec<(usize, Arc<ConnHandle>)> = Vec::new();
        for offset in 0..scan_count {
            let shard = (start_shard + offset) & (SHARDS - 1);
            handles.clear();
            {
                let map = self.connections[shard]
                    .lock()
                    .expect("connections lock poisoned");
                if map.is_empty() {
                    continue;
                }
                handles.extend(map.values().cloned());
            }
            for handle in handles.iter() {
                if !handle.is_connected() {
                    closed.push((shard, Arc::clone(handle)));
                    continue;
                }
                if tick_sec {
                    handle.tick_second(self.rate_limit);
                }
                let cref: ConnRef = handle.clone();
                server.tick_listener(&cref);
            }
        }
        handles.clear();
        drop(handles);

        for (shard, handle) in closed {
            let cref: ConnRef = handle.clone();
            server.handle_disconnection(
                &cref,
                Component::translatable("disconnect.endOfStream", None, vec![]),
            );
            self.remove_conn(shard, handle.id());
        }
    }
}

impl NetworkTick for PacketProcessor {
    fn process_queued_packets(&mut self, server: &mut MinecraftServer) {
        self.drain_and_process(server, monotonic_millis());
    }

    fn tick_connections(&mut self, server: &mut MinecraftServer) {
        self.tick_all(server);
    }
}
