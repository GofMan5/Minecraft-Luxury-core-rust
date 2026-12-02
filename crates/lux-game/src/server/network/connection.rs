//! IO/game seam (ARCHITECTURE §5, §10.4). `lux-server` implements [`Connection`] and
//! [`NetworkTick`]; the game thread never sees sockets or tokio.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use lux_core::chat::Component;
use lux_protocol::ConnectionProtocol;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::{configuration, play};

use crate::server::minecraft_server::MinecraftServer;

pub type ConnId = u64;

/// One client connection as the game thread sees it. All methods are non-blocking: they queue
/// work for the connection's IO task, which applies it in call order.
pub trait Connection: Send + Sync {
    fn id(&self) -> ConnId;
    /// State shared between the IO-side handlers (keepalive, pong, region routing) and the game engine.
    fn common(&self) -> &CommonShared;
    fn send(&self, frame: PreparedFrame);
    fn setup_inbound_protocol(&self, protocol: ConnectionProtocol);
    fn setup_outbound_protocol(&self, protocol: ConnectionProtocol);
    fn is_outbound_play(&self) -> bool {
        true
    }
    /// Flushes what is queued, sends the protocol's disconnect packet and closes.
    fn disconnect(&self, reason: Component);
    fn is_connected(&self) -> bool;
    fn remote_address(&self) -> SocketAddr;
    fn suspend_flushing(&self);
    fn resume_flushing(&self);
}

pub type ConnRef = Arc<dyn Connection>;

/// The network half of the main loop (`ServerConnectionListener` + `Connection#tick`).
pub trait NetworkTick {
    /// Drains the inbound FIFO in arrival order (`PacketProcessor#processQueuedPackets`).
    fn process_queued_packets(&mut self, server: &mut MinecraftServer);
    /// `ServerConnectionListener#tick`: ticks every connection's listener, then reaps closed ones.
    fn tick_connections(&mut self, server: &mut MinecraftServer);
    /// Approximate queued outbound bytes across active network connections (diagnostic).
    fn outbound_backlog_bytes(&self) -> usize {
        0
    }
}

/// A serverbound packet in a game-handled protocol.
#[derive(Debug)]
pub enum ServerboundPacket {
    Configuration(configuration::Serverbound),
    Play(Box<play::Serverbound>),
}

/// Fields of `ServerCommonPacketListenerImpl` touched from the IO thread (keepalive, pong)
/// plus lock-free region routing coordinates for multi-core packet dispatch.
#[derive(Debug)]
pub struct CommonShared {
    pub keep_alive_pending: AtomicBool,
    pub keep_alive_challenge: AtomicI64,
    pub keep_alive_time: AtomicI64,
    pub latency: AtomicI32,
    pub closed: AtomicBool,
    /// Single packed `(in_play << 63) | ((rx as u32) << 32) | (rz as u32)` to avoid torn reads
    /// across concurrent diagonal region handoffs.
    region_packed: AtomicU64,
    play_seq: AtomicU64,
}

impl CommonShared {
    pub fn new(latency: i32, now_millis: i64) -> Self {
        Self {
            keep_alive_pending: AtomicBool::new(false),
            keep_alive_challenge: AtomicI64::new(0),
            keep_alive_time: AtomicI64::new(now_millis),
            latency: AtomicI32::new(latency),
            closed: AtomicBool::new(false),
            region_packed: AtomicU64::new(0),
            play_seq: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn next_play_seq(&self) -> u64 {
        self.play_seq.fetch_add(1, Ordering::Relaxed) + 1
    }

    #[inline]
    pub fn current_play_seq(&self) -> u64 {
        self.play_seq.load(Ordering::Acquire)
    }

    pub fn latency(&self) -> i32 {
        self.latency.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn set_region(&self, rx: i32, rz: i32) {
        self.set_region_dim(0, rx, rz);
    }

    /// Packs `valid=1` (bit 63), `dim_id` (bits 48..63), and signed 24-bit `rx`/`rz` (`±8M` regions).
    #[inline]
    pub fn set_region_dim(&self, dim_id: u16, rx: i32, rz: i32) {
        let d = u64::from(dim_id & 0x7FFF) << 48;
        let hi = u64::from((rx as u32) & 0x00FF_FFFF) << 24;
        let lo = u64::from((rz as u32) & 0x00FF_FFFF);
        let packed = (1u64 << 63) | d | hi | lo;
        self.region_packed.store(packed, Ordering::Release);
    }

    #[inline]
    pub fn region(&self) -> Option<(i32, i32)> {
        self.region_dim().map(|(_, rx, rz)| (rx, rz))
    }

    #[inline]
    pub fn region_dim(&self) -> Option<(u16, i32, i32)> {
        let packed = self.region_packed.load(Ordering::Acquire);
        if (packed >> 63) != 0 {
            let dim_id = ((packed >> 48) & 0x7FFF) as u16;
            let rx = (((packed << 16) as i64) >> 40) as i32;
            let rz = (((packed << 40) as i64) >> 40) as i32;
            Some((dim_id, rx, rz))
        } else {
            None
        }
    }

    #[inline]
    pub fn clear_region(&self) {
        self.region_packed.store(0, Ordering::Release);
    }
}

/// A task run on the coordinator with the whole server.
pub type Task = Box<dyn FnOnce(&mut MinecraftServer) + Send>;

/// `BlockableEventLoop` task queue: any thread posts, the coordinator drains while it waits
/// for the next tick.
#[derive(Clone, Default)]
pub struct TaskQueue(Arc<(Mutex<VecDeque<Task>>, Condvar)>);

impl TaskQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn execute(&self, task: impl FnOnce(&mut MinecraftServer) + Send + 'static) {
        let (q, cv) = &*self.0;
        q.lock()
            .expect("task queue poisoned")
            .push_back(Box::new(task));
        cv.notify_one();
    }

    pub fn pop(&self) -> Option<Task> {
        self.0.0.lock().expect("task queue poisoned").pop_front()
    }

    /// Runs queued tasks until the queue is empty, including tasks they post.
    pub fn run_all(&self, server: &mut MinecraftServer) {
        while let Some(task) = self.pop() {
            task(server);
        }
    }

    /// Runs tasks as they arrive until `deadline` (`MinecraftServer#waitUntilNextTick`).
    pub fn run_until(&self, server: &mut MinecraftServer, deadline: Instant) {
        loop {
            if let Some(task) = self.pop() {
                task(server);
                continue;
            }
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            let (q, cv) = &*self.0;
            let guard = q.lock().expect("task queue poisoned");
            if guard.is_empty() {
                drop(
                    cv.wait_timeout(guard, deadline - now)
                        .expect("task queue poisoned"),
                );
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.0.lock().expect("task queue poisoned").is_empty()
    }
}
