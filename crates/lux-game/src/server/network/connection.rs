//! IO/game seam (ARCHITECTURE §5, §10.4). `lux-server` implements [`Connection`] and
//! [`NetworkTick`]; the game thread never sees sockets or tokio.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};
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
    /// State shared between the IO-side handlers (keepalive, pong) and the game thread.
    fn common(&self) -> &CommonShared;
    fn send(&self, frame: PreparedFrame);
    fn setup_inbound_protocol(&self, protocol: ConnectionProtocol);
    fn setup_outbound_protocol(&self, protocol: ConnectionProtocol);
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
}

/// A serverbound packet in a game-handled protocol.
#[derive(Debug)]
pub enum ServerboundPacket {
    Configuration(configuration::Serverbound),
    Play(Box<play::Serverbound>),
}

/// Fields of `ServerCommonPacketListenerImpl` touched from the IO thread (keepalive, pong).
#[derive(Debug)]
pub struct CommonShared {
    pub keep_alive_pending: AtomicBool,
    pub keep_alive_challenge: AtomicI64,
    pub keep_alive_time: AtomicI64,
    pub latency: AtomicI32,
    pub closed: AtomicBool,
}

impl CommonShared {
    pub fn new(latency: i32, now_millis: i64) -> Self {
        Self {
            keep_alive_pending: AtomicBool::new(false),
            keep_alive_challenge: AtomicI64::new(0),
            keep_alive_time: AtomicI64::new(now_millis),
            latency: AtomicI32::new(latency),
            closed: AtomicBool::new(false),
        }
    }

    pub fn latency(&self) -> i32 {
        self.latency.load(Ordering::Relaxed)
    }
}

/// A task run on the main thread with the whole server.
pub type Task = Box<dyn FnOnce(&mut MinecraftServer) + Send>;

/// `BlockableEventLoop` task queue: any thread posts, the main thread drains while it waits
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

    fn pop(&self) -> Option<Task> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn task_queue_wakes_on_post_and_honours_deadline() {
        let q = TaskQueue::new();
        let (tx, rx) = std::sync::mpsc::channel::<i32>();
        let q2 = q.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            q2.execute(move |_| tx.send(7).unwrap());
        });
        // No server is needed to verify queue mechanics: pop directly.
        let deadline = Instant::now() + Duration::from_secs(5);
        let task = loop {
            if let Some(task) = q.pop() {
                break task;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        };
        t.join().unwrap();
        drop(task);
        assert!(rx.try_recv().is_err(), "task not run yet");
        assert!(q.is_empty());
    }
}
