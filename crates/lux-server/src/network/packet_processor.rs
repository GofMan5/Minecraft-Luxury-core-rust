//! port: net.minecraft.network.PacketProcessor @26.3

use std::collections::VecDeque;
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

pub struct PacketProcessor {
    queue: Mutex<VecDeque<(ConnId, Inbound)>>,
    connections: Mutex<IndexMap<ConnId, Arc<ConnHandle>>>,
    tick_scratch: Mutex<Vec<Arc<ConnHandle>>>,
    rate_limit: i32,
    tick_second_counter: Mutex<i32>,
}

impl PacketProcessor {
    pub fn new(rate_limit: i32) -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            connections: Mutex::new(IndexMap::new()),
            tick_scratch: Mutex::new(Vec::new()),
            rate_limit,
            tick_second_counter: Mutex::new(0),
        }
    }

    pub fn register(&self, conn: Arc<ConnHandle>) {
        self.connections
            .lock()
            .expect("connections lock poisoned")
            .insert(conn.id(), conn);
    }

    pub fn get(&self, id: ConnId) -> Option<Arc<ConnHandle>> {
        self.connections
            .lock()
            .expect("connections lock poisoned")
            .get(&id)
            .cloned()
    }

    pub fn push(&self, conn_id: ConnId, msg: Inbound) {
        self.queue
            .lock()
            .expect("packet queue poisoned")
            .push_back((conn_id, msg));
    }

    pub fn clear_inbound_pause(&self, _conn: &ConnHandle) {}

    pub fn drain_and_process(&self, server: &mut MinecraftServer, now: i64) {
        let items: Vec<(ConnId, Inbound)> = {
            let mut q = self.queue.lock().expect("packet queue poisoned");
            if q.is_empty() {
                return;
            }
            q.drain(..).collect()
        };
        let handles: Vec<Option<Arc<ConnHandle>>> = {
            let map = self.connections.lock().expect("connections lock poisoned");
            items
                .iter()
                .map(|(conn_id, _)| map.get(conn_id).cloned())
                .collect()
        };
        for ((conn_id, msg), handle_opt) in items.into_iter().zip(handles) {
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
                    self.connections
                        .lock()
                        .expect("connections lock poisoned")
                        .shift_remove(&conn_id);
                }
            }
        }
    }

    pub fn tick_all(&self, server: &mut MinecraftServer) {
        let mut handles = self
            .tick_scratch
            .lock()
            .expect("tick scratch lock poisoned");
        handles.clear();
        {
            let map = self.connections.lock().expect("connections lock poisoned");
            handles.extend(map.values().cloned());
        }
        let mut tick_sec = false;
        {
            let mut cnt = self
                .tick_second_counter
                .lock()
                .expect("tick_second poisoned");
            *cnt += 1;
            if *cnt >= 20 {
                *cnt = 0;
                tick_sec = true;
            }
        }

        let mut closed = Vec::new();
        for handle in handles.iter() {
            if !handle.is_connected() {
                closed.push(Arc::clone(handle));
                continue;
            }
            if tick_sec {
                handle.tick_second(self.rate_limit);
            }
            let cref: ConnRef = handle.clone();
            server.tick_listener(&cref);
        }
        handles.clear();
        drop(handles);

        for handle in closed {
            let cref: ConnRef = handle.clone();
            server.handle_disconnection(
                &cref,
                Component::translatable("disconnect.endOfStream", None, vec![]),
            );
            self.connections
                .lock()
                .expect("connections lock poisoned")
                .shift_remove(&handle.id());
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
