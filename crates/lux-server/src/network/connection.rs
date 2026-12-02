//! port: net.minecraft.network.Connection @26.3

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use bytes::BytesMut;
use lux_core::chat::Component;
use lux_data::version;
use lux_game::runtime::region::{RegionCoord, RegionMsg, ThreadingMode};
use lux_game::runtime::scheduler::RegionScheduler;
use lux_game::server::minecraft_server::StatusSnapshot;
use lux_game::server::network::connection::{
    CommonShared, ConnId, ConnRef, Connection, ServerboundPacket, TaskQueue,
};
use lux_game::server::network::server_game_packet_listener_impl::monotonic_millis;
use lux_protocol::codec::{decode_exact, read_varint};
use lux_protocol::frame::{FrameReader, FrameWriter, PreparedFrame};
use lux_protocol::legacy_ping;
use lux_protocol::packets::{configuration, handshake, login, play, status};
use lux_protocol::{ConnectionProtocol, DecodeError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{mpsc, watch};

use crate::authlib::yggdrasil::Yggdrasil;
use crate::network::packet_processor::{Inbound, PacketProcessor};
use crate::network::server_connection_listener::LoginThrottle;
use crate::network::server_handshake_packet_listener_impl::{HandshakeOutcome, handle_intention};
use crate::network::server_login_packet_listener_impl::{LoginContext, LoginHandler, LoginStep};
use crate::network::server_status_packet_listener_impl::StatusHandler;

/// 64 MiB outbound cap per connection (ARCHITECTURE §5.4 / D26).
pub const MAX_OUTBOUND_BYTES: usize = 64 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(30);

#[inline]
fn proto_to_u8(p: ConnectionProtocol) -> u8 {
    match p {
        ConnectionProtocol::Handshaking => 0,
        ConnectionProtocol::Status => 1,
        ConnectionProtocol::Login => 2,
        ConnectionProtocol::Configuration => 3,
        ConnectionProtocol::Play => 4,
    }
}

#[inline]
fn proto_from_u8(v: u8) -> ConnectionProtocol {
    match v {
        1 => ConnectionProtocol::Status,
        2 => ConnectionProtocol::Login,
        3 => ConnectionProtocol::Configuration,
        4 => ConnectionProtocol::Play,
        _ => ConnectionProtocol::Handshaking,
    }
}

pub enum OutMsg {
    Frame {
        frame: PreparedFrame,
        approx_len: usize,
        flush: bool,
    },
    RawBytes(Vec<u8>),
    Flush,
    SetOutbound(ConnectionProtocol),
    EnableCompression(u32),
    EnableEncryption([u8; 16]),
    Close(Box<Component>),
}

pub struct ConnHandle {
    id: ConnId,
    addr: SocketAddr,
    common: CommonShared,
    out_tx: mpsc::UnboundedSender<OutMsg>,
    outbound_protocol: AtomicU8,
    inbound_tx: watch::Sender<Option<ConnectionProtocol>>,
    pending_bytes: AtomicUsize,
    flush_suspended: AtomicBool,
    inbound_count_window: AtomicUsize,
    rate_avg: Mutex<f64>,
    disconnect_sent: AtomicBool,
    reader_frame: Mutex<FrameReader>,
    last_packet_ms: AtomicI64,
}

impl ConnHandle {
    pub fn new(
        id: ConnId,
        addr: SocketAddr,
        out_tx: mpsc::UnboundedSender<OutMsg>,
        inbound_tx: watch::Sender<Option<ConnectionProtocol>>,
    ) -> Arc<Self> {
        let now = monotonic_millis();
        Arc::new(Self {
            id,
            addr,
            common: CommonShared::new(0, now),
            out_tx,
            outbound_protocol: AtomicU8::new(proto_to_u8(ConnectionProtocol::Handshaking)),
            inbound_tx,
            pending_bytes: AtomicUsize::new(0),
            flush_suspended: AtomicBool::new(false),
            inbound_count_window: AtomicUsize::new(0),
            rate_avg: Mutex::new(0.0),
            disconnect_sent: AtomicBool::new(false),
            reader_frame: Mutex::new(FrameReader::new()),
            last_packet_ms: AtomicI64::new(now),
        })
    }

    pub fn send_frame(&self, frame: PreparedFrame) {
        if self.common.closed.load(Ordering::Acquire) {
            return;
        }
        let approx_len = frame.approx_wire_len();
        let prev = self.pending_bytes.fetch_add(approx_len, Ordering::Relaxed);
        if prev + approx_len > MAX_OUTBOUND_BYTES {
            self.pending_bytes.fetch_sub(approx_len, Ordering::Relaxed);
            self.disconnect(Component::translatable("disconnect.timeout", None, vec![]));
            return;
        }
        let flush = !self.flush_suspended.load(Ordering::Acquire);
        let _ = self.out_tx.send(OutMsg::Frame {
            frame,
            approx_len,
            flush,
        });
    }

    pub fn send_raw_and_close(&self, frame: PreparedFrame) {
        if self.disconnect_sent.swap(true, Ordering::AcqRel) {
            return;
        }
        let approx_len = frame.approx_wire_len();
        self.pending_bytes.fetch_add(approx_len, Ordering::Relaxed);
        let _ = self.out_tx.send(OutMsg::Frame {
            frame,
            approx_len,
            flush: true,
        });
        let _ = self
            .out_tx
            .send(OutMsg::Close(Box::new(Component::literal("closed"))));
        self.common.closed.store(true, Ordering::Release);
        let _ = self.inbound_tx.send(None);
    }

    pub fn send_legacy_and_close(&self, bytes: Vec<u8>) {
        self.common.closed.store(true, Ordering::Release);
        let _ = self.inbound_tx.send(None);
        let _ = self.out_tx.send(OutMsg::RawBytes(bytes));
        let _ = self.out_tx.send(OutMsg::Flush);
        let _ = self
            .out_tx
            .send(OutMsg::Close(Box::new(Component::literal("legacy ping"))));
    }

    pub fn close_silent(&self) {
        self.common.closed.store(true, Ordering::Release);
        let _ = self.inbound_tx.send(None);
        let _ = self
            .out_tx
            .send(OutMsg::Close(Box::new(Component::literal("closed"))));
    }

    pub fn enable_encryption(&self, secret: [u8; 16]) {
        self.reader_frame
            .lock()
            .expect("reader frame poisoned")
            .enable_encryption(&secret);
        let _ = self.out_tx.send(OutMsg::EnableEncryption(secret));
    }

    pub fn enable_compression(&self, threshold: u32) {
        self.reader_frame
            .lock()
            .expect("reader frame poisoned")
            .set_compression(Some(threshold));
        let _ = self.out_tx.send(OutMsg::EnableCompression(threshold));
    }

    pub fn setup_inbound_protocol(&self, protocol: ConnectionProtocol) {
        let _ = self.inbound_tx.send(Some(protocol));
    }

    pub fn setup_outbound_protocol(&self, protocol: ConnectionProtocol) {
        self.outbound_protocol
            .store(proto_to_u8(protocol), Ordering::Release);
        let _ = self.out_tx.send(OutMsg::SetOutbound(protocol));
    }

    /// Per-second rate-limit check (`01-connection-login.md` §9.5).
    pub fn tick_second(&self, rate_limit: i32) {
        if rate_limit <= 0 || !self.is_connected() {
            return;
        }
        let count = self.inbound_count_window.swap(0, Ordering::Relaxed) as f64;
        let mut avg = self.rate_avg.lock().expect("rate_avg poisoned");
        *avg = count + 0.75 * (*avg - count);
        if *avg > f64::from(rate_limit) {
            drop(avg);
            self.disconnect(Component::translatable(
                "disconnect.exceeded_packet_rate",
                None,
                vec![],
            ));
        }
    }

    fn disconnect_with_protocol(&self, reason: Component) {
        if self.disconnect_sent.swap(true, Ordering::AcqRel) {
            return;
        }
        self.common.closed.store(true, Ordering::Release);
        let _ = self.inbound_tx.send(None);
        let proto = proto_from_u8(self.outbound_protocol.load(Ordering::Acquire));
        let pkt = match proto {
            ConnectionProtocol::Login => PreparedFrame::new(&login::LoginDisconnect {
                reason: reason.clone(),
            })
            .ok(),
            ConnectionProtocol::Configuration => PreparedFrame::new(&configuration::Disconnect {
                reason: reason.clone(),
            })
            .ok(),
            ConnectionProtocol::Play => PreparedFrame::new(&play::Disconnect {
                reason: reason.clone(),
            })
            .ok(),
            ConnectionProtocol::Handshaking | ConnectionProtocol::Status => None,
        };
        if let Some(frame) = pkt {
            let len = frame.approx_wire_len();
            self.pending_bytes.fetch_add(len, Ordering::Relaxed);
            let _ = self.out_tx.send(OutMsg::Frame {
                frame,
                approx_len: len,
                flush: true,
            });
        }
        let _ = self.out_tx.send(OutMsg::Close(Box::new(reason)));
    }
}

impl Connection for ConnHandle {
    fn id(&self) -> ConnId {
        self.id
    }

    fn common(&self) -> &CommonShared {
        &self.common
    }

    fn send(&self, frame: PreparedFrame) {
        self.send_frame(frame);
    }

    fn setup_inbound_protocol(&self, protocol: ConnectionProtocol) {
        ConnHandle::setup_inbound_protocol(self, protocol);
    }

    fn setup_outbound_protocol(&self, protocol: ConnectionProtocol) {
        ConnHandle::setup_outbound_protocol(self, protocol);
    }

    fn disconnect(&self, reason: Component) {
        self.disconnect_with_protocol(reason);
    }

    fn is_connected(&self) -> bool {
        !self.common.closed.load(Ordering::Acquire)
    }

    fn remote_address(&self) -> SocketAddr {
        self.addr
    }

    fn suspend_flushing(&self) {
        self.flush_suspended.store(true, Ordering::Release);
    }

    fn resume_flushing(&self) {
        if self.flush_suspended.swap(false, Ordering::AcqRel) {
            let _ = self.out_tx.send(OutMsg::Flush);
        }
    }
}

pub struct IoSpawnParams {
    pub conn_id: ConnId,
    pub addr: SocketAddr,
    pub processor: Arc<PacketProcessor>,
    pub scheduler: Arc<RegionScheduler>,
    pub region_shift: u8,
    pub threading_mode: ThreadingMode,
    pub status_cache: Arc<RwLock<StatusSnapshot>>,
    pub tasks: TaskQueue,
    pub key_pair: Arc<lux_protocol::crypto::ServerKeyPair>,
    pub session_id: uuid::Uuid,
    pub yggdrasil: Yggdrasil,
    pub login_throttle: Arc<LoginThrottle>,
    pub enable_status: bool,
    pub accepts_transfers: bool,
    pub online_mode: bool,
    pub prevent_proxy_connections: bool,
    pub compression_threshold: i32,
    pub motd: String,
    pub max_players: i32,
}

pub fn spawn_io_tasks(stream: TcpStream, params: IoSpawnParams) -> Arc<ConnHandle> {
    let _ = stream.set_nodelay(true);
    let (read_half, write_half) = stream.into_split();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (inbound_tx, inbound_rx) = watch::channel(Some(ConnectionProtocol::Handshaking));
    let conn = ConnHandle::new(params.conn_id, params.addr, out_tx, inbound_tx);

    let w_conn = Arc::clone(&conn);
    tokio::spawn(writer_loop(write_half, out_rx, w_conn));

    let r_conn = Arc::clone(&conn);
    tokio::spawn(reader_loop(read_half, r_conn, inbound_rx, params));

    conn
}

async fn writer_loop(
    mut write_half: OwnedWriteHalf,
    mut out_rx: mpsc::UnboundedReceiver<OutMsg>,
    conn: Arc<ConnHandle>,
) {
    let mut writer = FrameWriter::new();
    let mut buf = BytesMut::with_capacity(8192);
    let mut raw_buf: Vec<u8> = Vec::new();

    'writer: while let Some(first) = out_rx.recv().await {
        let mut msg = first;
        let mut want_flush = false;
        let mut want_close = false;
        let mut batch = 0usize;

        loop {
            match msg {
                OutMsg::Frame {
                    frame,
                    approx_len,
                    flush,
                } => {
                    let _ = conn.pending_bytes.try_update(
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                        |cur| Some(cur.saturating_sub(approx_len)),
                    );
                    if let Err(e) = writer.write_prepared(&frame, &mut buf) {
                        tracing::debug!(
                            conn_id = conn.id(),
                            error = %e,
                            "outbound frame encode error"
                        );
                        break 'writer;
                    }
                    want_flush |= flush;
                }
                OutMsg::RawBytes(bytes) => {
                    raw_buf.extend_from_slice(&bytes);
                }
                OutMsg::Flush => {
                    want_flush = true;
                }
                OutMsg::SetOutbound(_) => {}
                OutMsg::EnableCompression(threshold) => {
                    writer.set_compression(Some(threshold));
                }
                OutMsg::EnableEncryption(secret) => {
                    writer.enable_encryption(&secret);
                }
                OutMsg::Close(_) => {
                    want_flush = true;
                    want_close = true;
                    break;
                }
            }
            batch += 1;
            if batch >= 64 {
                break;
            }
            match out_rx.try_recv() {
                Ok(next) => msg = next,
                Err(_) => break,
            }
        }

        if want_flush {
            if !raw_buf.is_empty() {
                if write_half.write_all(&raw_buf).await.is_err() {
                    break;
                }
                raw_buf.clear();
                if raw_buf.capacity() > 65_536 {
                    raw_buf = Vec::new();
                }
            }
            if !buf.is_empty() {
                if write_half.write_all(&buf).await.is_err() {
                    break;
                }
                buf.clear();
                if buf.capacity() > 65_536 {
                    buf = BytesMut::with_capacity(8192);
                }
            }
        }
        if want_close {
            let _ = write_half.shutdown().await;
            break;
        }
    }
    conn.common.closed.store(true, Ordering::Release);
}

enum ConnPhase {
    Handshake,
    Status(StatusHandler),
    Login(LoginHandler),
    Game,
}

async fn reader_loop(
    mut read_half: OwnedReadHalf,
    conn: Arc<ConnHandle>,
    mut inbound_rx: watch::Receiver<Option<ConnectionProtocol>>,
    params: IoSpawnParams,
) {
    let mut phase = ConnPhase::Handshake;
    let mut first_read = true;
    let mut tmp = [0u8; 8192];

    let login_ctx = LoginContext {
        online_mode: params.online_mode,
        prevent_proxy_connections: params.prevent_proxy_connections,
        compression_threshold: params.compression_threshold,
        key_pair: params.key_pair,
        session_id: params.session_id,
        yggdrasil: params.yggdrasil,
        throttle: params.login_throttle,
        processor: Arc::clone(&params.processor),
        tasks: params.tasks,
    };

    'outer: loop {
        if !conn.is_connected() {
            break;
        }

        // Wait if terminal packet cleared the inbound protocol until the listener installs the next one
        // or the connection closes.
        loop {
            if !conn.is_connected() {
                break 'outer;
            }
            if inbound_rx.borrow().is_some() {
                break;
            }
            if inbound_rx.changed().await.is_err() {
                break 'outer;
            }
        }

        // Drain any buffered complete frames before waiting for more socket bytes.
        loop {
            let Some(proto) = *inbound_rx.borrow() else {
                break;
            };
            let next_res = conn
                .reader_frame
                .lock()
                .expect("reader frame poisoned")
                .next_frame();
            let body = match next_res {
                Ok(Some(b)) => b,
                Ok(None) => break,
                Err(e) => {
                    conn.disconnect(Component::literal(format!("Internal Exception: {e}")));
                    break 'outer;
                }
            };

            conn.inbound_count_window.fetch_add(1, Ordering::Relaxed);
            conn.last_packet_ms
                .store(monotonic_millis(), Ordering::Relaxed);

            let mut slice = &body[..];
            let id = match read_varint(&mut slice) {
                Ok(id) => id,
                Err(e) => {
                    conn.disconnect(Component::literal(format!("Internal Exception: {e}")));
                    break 'outer;
                }
            };

            match proto {
                ConnectionProtocol::Handshaking => {
                    let pkt = match handshake::Serverbound::decode(id, slice) {
                        Ok(p) => p,
                        Err(e) => {
                            disconnect_decode(&conn, e);
                            break 'outer;
                        }
                    };
                    if pkt.is_terminal() {
                        params.processor.clear_inbound_pause(&conn);
                        let _ = conn.inbound_tx.send(None);
                    }
                    match handle_intention(
                        pkt,
                        &conn,
                        params.enable_status,
                        params.accepts_transfers,
                        params.online_mode,
                        params.prevent_proxy_connections,
                        params.compression_threshold,
                    ) {
                        HandshakeOutcome::Status(s) => phase = ConnPhase::Status(s),
                        HandshakeOutcome::Login(l) => phase = ConnPhase::Login(l),
                        HandshakeOutcome::Close => break 'outer,
                    }
                }
                ConnectionProtocol::Status => {
                    let pkt = match status::Serverbound::decode(id, slice) {
                        Ok(p) => p,
                        Err(e) => {
                            disconnect_decode(&conn, e);
                            break 'outer;
                        }
                    };
                    if let ConnPhase::Status(ref mut h) = phase
                        && !h.handle(pkt, &conn, &params.status_cache)
                    {
                        break 'outer;
                    }
                }
                ConnectionProtocol::Login => {
                    let pkt = match login::Serverbound::decode(id, slice) {
                        Ok(p) => p,
                        Err(e) => {
                            disconnect_decode(&conn, e);
                            break 'outer;
                        }
                    };
                    if pkt.is_terminal() {
                        let _ = conn.inbound_tx.send(None);
                    }
                    if let ConnPhase::Login(ref mut h) = phase {
                        match h.handle(pkt, &conn, &login_ctx) {
                            LoginStep::EnterConfig => phase = ConnPhase::Game,
                            LoginStep::Continue => {}
                            LoginStep::Failed => break 'outer,
                        }
                    }
                }
                ConnectionProtocol::Configuration => {
                    let pkt = match configuration::Serverbound::decode(id, slice) {
                        Ok(p) => p,
                        Err(e) => {
                            disconnect_decode(&conn, e);
                            break 'outer;
                        }
                    };
                    if pkt.is_terminal() {
                        let _ = conn.inbound_tx.send(None);
                    }
                    params.processor.push(
                        conn.id(),
                        Inbound::Packet(ServerboundPacket::Configuration(pkt)),
                    );
                }
                ConnectionProtocol::Play => {
                    let pkt = match play::Serverbound::decode(id, slice) {
                        Ok(p) => p,
                        Err(e) => {
                            disconnect_decode(&conn, e);
                            break 'outer;
                        }
                    };
                    if pkt.is_terminal() {
                        let _ = conn.inbound_tx.send(None);
                    }
                    // Assign a strict per-connection Play sequence so cross-region packet
                    // forwarding can never overtake directly routed packets out of order.
                    let seq = conn.common().next_play_seq();
                    if params.threading_mode == ThreadingMode::Regional
                        && let Some((rx, rz)) = conn.common().region()
                    {
                        params.scheduler.send_to_region(
                            RegionCoord { rx, rz },
                            RegionMsg::Packet {
                                conn_id: conn.id(),
                                seq,
                                packet: ServerboundPacket::Play(Box::new(pkt)),
                            },
                        );
                        continue;
                    }
                    params.processor.push(
                        conn.id(),
                        Inbound::PlayPacket {
                            seq,
                            packet: Box::new(pkt),
                        },
                    );
                }
            }
        }

        // Read from TCP socket with 30s idle timeout.
        let read_res = tokio::time::timeout(READ_TIMEOUT, read_half.read(&mut tmp)).await;
        let n = match read_res {
            Ok(Ok(0)) => {
                // EOF
                conn.close_silent();
                break;
            }
            Ok(Ok(n)) => n,
            Ok(Err(_)) => {
                conn.close_silent();
                break;
            }
            Err(_) => {
                // 30s timeout closes directly without disconnect packet (`01` §9.4)
                conn.close_silent();
                break;
            }
        };

        if first_read {
            first_read = false;
            if params.enable_status
                && let Some(ping) = legacy_ping::decode(&tmp[..n])
            {
                let snap = params.status_cache.read().expect("status lock").clone();
                let resp = legacy_ping::encode_response(
                    &ping,
                    version::NAME,
                    &snap.motd,
                    snap.online_players,
                    snap.max_players,
                );
                conn.send_legacy_and_close(resp);
                break;
            }
        }

        conn.reader_frame
            .lock()
            .expect("reader frame poisoned")
            .push(&tmp[..n]);
    }

    let cref: ConnRef = conn.clone();
    params.processor.push(
        cref.id(),
        Inbound::Disconnected(Box::new(Component::translatable(
            "disconnect.endOfStream",
            None,
            vec![],
        ))),
    );
}

fn disconnect_decode(conn: &ConnHandle, err: DecodeError) {
    conn.disconnect(Component::literal(format!("Internal Exception: {err}")));
}

// Keep decode_exact reference if needed
#[allow(dead_code)]
fn _keep_decode_exact_ref() {
    let _ = decode_exact::<handshake::Intention>;
}
