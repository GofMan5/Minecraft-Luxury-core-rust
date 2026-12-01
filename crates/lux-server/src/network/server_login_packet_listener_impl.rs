//! port: net.minecraft.server.network.ServerLoginPacketListenerImpl @26.3

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lux_core::chat::Component;
use lux_core::{GameProfile, uuid_util};
use lux_game::server::minecraft_server::{CommonListenerCookie, MinecraftServer};
use lux_game::server::network::connection::{ConnRef, Connection, TaskQueue};
use lux_protocol::ConnectionProtocol;
use lux_protocol::crypto::{ServerKeyPair, server_hash};
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::common::ClientInformation;
use lux_protocol::packets::login::{
    ClientboundHello, LoginCompression, LoginDisconnect, LoginFinished, Serverbound,
};
use rsa::rand_core::{OsRng, RngCore};
use uuid::Uuid;

use crate::authlib::yggdrasil::{AuthError, Yggdrasil};
use crate::network::connection::ConnHandle;
use crate::network::packet_processor::{Inbound, PacketProcessor};
use crate::network::server_connection_listener::LoginThrottle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStep {
    Continue,
    EnterConfig,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Hello,
    Key,
    Authenticating,
    ProtocolSwitching,
    Accepted,
}

pub struct LoginContext {
    pub online_mode: bool,
    pub prevent_proxy_connections: bool,
    pub compression_threshold: i32,
    pub key_pair: Arc<ServerKeyPair>,
    pub session_id: Uuid,
    pub yggdrasil: Yggdrasil,
    pub throttle: Arc<LoginThrottle>,
    pub processor: Arc<PacketProcessor>,
    pub tasks: TaskQueue,
}

pub struct LoginHandler {
    state: State,
    transferred: bool,
    requested_name: String,
    challenge: [u8; 4],
    online_mode: bool,
    prevent_proxy_connections: bool,
    compression_threshold: i32,
    ready_for_ack: Arc<AtomicBool>,
    verified_profile: Arc<Mutex<Option<GameProfile>>>,
}

impl LoginHandler {
    pub fn new(
        online_mode: bool,
        prevent_proxy_connections: bool,
        compression_threshold: i32,
        transferred: bool,
    ) -> Self {
        let mut challenge = [0u8; 4];
        OsRng.fill_bytes(&mut challenge);
        Self {
            state: State::Hello,
            transferred,
            requested_name: String::new(),
            challenge,
            online_mode,
            prevent_proxy_connections,
            compression_threshold,
            ready_for_ack: Arc::new(AtomicBool::new(false)),
            verified_profile: Arc::new(Mutex::new(None)),
        }
    }

    pub fn handle(
        &mut self,
        pkt: Serverbound,
        conn: &Arc<ConnHandle>,
        ctx: &LoginContext,
    ) -> LoginStep {
        match pkt {
            Serverbound::Hello(hello) => {
                if self.state != State::Hello {
                    fail_generic(conn, "Unexpected hello packet");
                    return LoginStep::Failed;
                }
                if !is_valid_player_name(&hello.name) {
                    fail_generic(conn, "Invalid characters in username");
                    return LoginStep::Failed;
                }
                self.requested_name = hello.name;

                if self.online_mode {
                    if !ctx.throttle.allow(conn.remote_address().ip()) {
                        conn.disconnect(Component::literal(
                            "Too many login attempts, try again soon",
                        ));
                        return LoginStep::Failed;
                    }
                    self.state = State::Key;
                    if let Ok(f) = PreparedFrame::new(&ClientboundHello {
                        server_id: String::new(),
                        public_key: bytes::Bytes::copy_from_slice(ctx.key_pair.public_der()),
                        challenge: bytes::Bytes::copy_from_slice(&self.challenge),
                        should_authenticate: true,
                    }) {
                        conn.send_frame(f);
                    }
                    LoginStep::Continue
                } else {
                    let profile = uuid_util::create_offline_profile(&self.requested_name);
                    self.finish_verification(conn, profile, ctx)
                }
            }
            Serverbound::Key(key_pkt) => {
                if self.state != State::Key {
                    fail_generic(conn, "Unexpected key packet");
                    return LoginStep::Failed;
                }
                if key_pkt.key_bytes.len() != 128 || key_pkt.encrypted_challenge.len() != 128 {
                    fail_generic(conn, "Protocol error");
                    return LoginStep::Failed;
                }
                let Ok(chal) = ctx.key_pair.decrypt(&key_pkt.encrypted_challenge) else {
                    fail_generic(conn, "Protocol error");
                    return LoginStep::Failed;
                };
                if chal.as_slice() != self.challenge {
                    fail_generic(conn, "Protocol error");
                    return LoginStep::Failed;
                }
                let Ok(secret_vec) = ctx.key_pair.decrypt(&key_pkt.key_bytes) else {
                    fail_generic(conn, "Protocol error");
                    return LoginStep::Failed;
                };
                let Ok(secret): Result<[u8; 16], _> = secret_vec.try_into() else {
                    fail_generic(conn, "Protocol error");
                    return LoginStep::Failed;
                };

                let hash = server_hash("", &secret, ctx.key_pair.public_der());
                conn.enable_encryption(secret);
                self.state = State::Authenticating;

                let yggdrasil = ctx.yggdrasil.clone();
                let name = self.requested_name.clone();
                let ip = self
                    .prevent_proxy_connections
                    .then(|| conn.remote_address().ip());
                let conn_clone = Arc::clone(conn);
                let threshold = self.compression_threshold;
                let session_id = ctx.session_id;
                let tasks = ctx.tasks.clone();
                let ready = Arc::clone(&self.ready_for_ack);
                let verified = Arc::clone(&self.verified_profile);

                tokio::spawn(async move {
                    match yggdrasil.has_joined(&name, &hash, ip).await {
                        Ok(Some(profile)) => {
                            let addr = conn_clone.remote_address();
                            tasks.execute(move |srv: &mut MinecraftServer| {
                                match srv.verify_login(&profile, addr) {
                                    Ok(()) => send_compression_and_finish(
                                        &conn_clone,
                                        profile,
                                        threshold,
                                        session_id,
                                        &ready,
                                        &verified,
                                    ),
                                    Err(reason) => conn_clone.disconnect(*reason),
                                }
                            });
                        }
                        Ok(None) => {
                            conn_clone.disconnect(Component::translatable(
                                "multiplayer.disconnect.unverified_username",
                                None,
                                vec![],
                            ));
                        }
                        Err(AuthError::Unavailable(_)) => {
                            conn_clone.disconnect(Component::translatable(
                                "multiplayer.disconnect.authservers_down",
                                None,
                                vec![],
                            ));
                        }
                    }
                });

                self.state = State::ProtocolSwitching;
                LoginStep::Continue
            }
            Serverbound::LoginAcknowledged(_) => {
                if self.state != State::ProtocolSwitching
                    || !self.ready_for_ack.load(Ordering::Acquire)
                {
                    fail_generic(conn, "Unexpected login acknowledgement packet");
                    return LoginStep::Failed;
                }
                let profile = self
                    .verified_profile
                    .lock()
                    .expect("verified profile poisoned")
                    .take();
                let Some(profile) = profile else {
                    fail_generic(conn, "Unexpected login acknowledgement packet");
                    return LoginStep::Failed;
                };
                self.state = State::Accepted;
                conn.setup_outbound_protocol(ConnectionProtocol::Configuration);
                conn.setup_inbound_protocol(ConnectionProtocol::Configuration);
                ctx.processor.push(
                    conn.id(),
                    Inbound::StartConfiguration {
                        profile,
                        transferred: self.transferred,
                    },
                );
                LoginStep::EnterConfig
            }
            Serverbound::CustomQueryAnswer(_) | Serverbound::CookieResponse(_) => {
                conn.disconnect(Component::translatable(
                    "multiplayer.disconnect.unexpected_query_response",
                    None,
                    vec![],
                ));
                LoginStep::Failed
            }
            Serverbound::Unhandled { .. } => {
                fail_generic(conn, "Unexpected login packet");
                LoginStep::Failed
            }
        }
    }

    fn finish_verification(
        &mut self,
        conn: &Arc<ConnHandle>,
        profile: GameProfile,
        ctx: &LoginContext,
    ) -> LoginStep {
        self.state = State::ProtocolSwitching;
        let conn_clone = Arc::clone(conn);
        let threshold = self.compression_threshold;
        let session_id = ctx.session_id;
        let ready = Arc::clone(&self.ready_for_ack);
        let verified = Arc::clone(&self.verified_profile);
        let addr = conn.remote_address();
        ctx.tasks.execute(move |srv: &mut MinecraftServer| {
            match srv.verify_login(&profile, addr) {
                Ok(()) => send_compression_and_finish(
                    &conn_clone,
                    profile,
                    threshold,
                    session_id,
                    &ready,
                    &verified,
                ),
                Err(reason) => conn_clone.disconnect(*reason),
            }
        });
        LoginStep::Continue
    }
}

/// Sends `login_compression` (uncompressed if threshold >= 0), enables compression, and sends
/// `login_finished` (first compressed packet), storing the verified profile until
/// `login_acknowledged` completes.
pub fn send_compression_and_finish(
    conn: &Arc<ConnHandle>,
    profile: GameProfile,
    threshold: i32,
    session_id: Uuid,
    ready: &AtomicBool,
    verified: &Mutex<Option<GameProfile>>,
) {
    *verified.lock().expect("verified profile poisoned") = Some(profile.clone());
    ready.store(true, Ordering::Release);
    if threshold >= 0 {
        if let Ok(f) = PreparedFrame::new(&LoginCompression {
            compression_threshold: threshold,
        }) {
            conn.send_frame(f);
        }
        conn.enable_compression(threshold as u32);
    }
    if let Ok(f) = PreparedFrame::new(&LoginFinished {
        game_profile: profile,
        session_id,
    }) {
        conn.send_frame(f);
    }
}

pub fn make_initial_cookie(profile: GameProfile, transferred: bool) -> CommonListenerCookie {
    CommonListenerCookie {
        game_profile: profile,
        latency: 0,
        client_information: ClientInformation {
            language: "en_us".into(),
            view_distance: 2,
            chat_visibility: lux_protocol::packets::common::ChatVisibility::Full,
            chat_colors: true,
            model_customisation: 0,
            main_hand: lux_protocol::packets::common::HumanoidArm::Right,
            text_filtering_enabled: false,
            allows_listing: false,
            particle_status: lux_protocol::packets::common::ParticleStatus::All,
        },
        transferred,
    }
}

pub fn is_valid_player_name(name: &str) -> bool {
    name.len() <= 16 && name.bytes().all(|b| (33..=126).contains(&b))
}

fn fail_generic(conn: &ConnHandle, msg: &str) {
    if let Ok(f) = PreparedFrame::new(&LoginDisconnect {
        reason: Component::literal(format!("Internal Exception: {msg}")),
    }) {
        conn.send_raw_and_close(f);
    } else {
        conn.close_silent();
    }
}

// Keep unused ConnRef import clean if needed
#[allow(dead_code)]
fn _keep_conn_ref(_: ConnRef) {}
