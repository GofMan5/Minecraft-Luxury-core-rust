//! Headless protocol client (`Bot`) for tests, automation, and CLI bots.

pub mod behaviour;
pub mod connection;
pub mod world;

use std::net::SocketAddr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn shared_bot_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(reqwest::Client::new)
}

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use lux_core::{GameProfile, uuid_util};
use lux_data::version;
use lux_protocol::codec::{BitSet, decode_exact};
use lux_protocol::crypto::server_hash;
use lux_protocol::packets::common::ClientInformation;
use lux_protocol::packets::handshake::{ClientIntent, Intention};
use lux_protocol::packets::login::{Key, LoginAcknowledged, ServerboundHello};
use lux_protocol::packets::play::{
    self, AcceptTeleportation, Chat, ChatCommand, ChunkBatchReceived, LastSeenUpdate, MoveFlags,
    MovePlayerPos, MovePlayerPosRot, PlayerLoaded, Punch, ServerboundKeepAlive,
};
use lux_protocol::packets::{configuration, login, status};
use lux_protocol::{ConnectionProtocol, Packet};
use rsa::pkcs8::DecodePublicKey;
use rsa::rand_core::{OsRng, RngCore};
use rsa::{Pkcs1v15Encrypt, RsaPublicKey};
use uuid::Uuid;

pub use behaviour::{Auth, Behaviour, default_client_info};
use connection::{BotStream, raw_legacy_ping};
pub use connection::{TranscriptDirection, TranscriptEntry};
pub use world::{ClientWorld, RemoteEntity};

#[derive(Debug, Clone)]
pub struct BotConfig {
    pub host: String,
    pub port: u16,
    pub auth: Auth,
    pub client_info: ClientInformation,
    pub behaviour: Behaviour,
    pub record_transcript: bool,
    pub allow_vanilla_recipes: bool,
    /// When `Some(packs)`, overrides the `SelectKnownPacks` reply instead of echoing the server's
    /// offered packs (e.g. `Some(vec![])` forces full-NBT `RegistryData`).
    pub known_packs_response: Option<Vec<configuration::KnownPack>>,
    pub connect_timeout: Duration,
}

impl BotConfig {
    pub fn offline(name: &str) -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 25565,
            auth: Auth::Offline(name.into()),
            client_info: default_client_info(),
            behaviour: Behaviour::standard(),
            record_transcript: false,
            allow_vanilla_recipes: false,
            known_packs_response: None,
            connect_timeout: Duration::from_secs(10),
        }
    }
}

pub struct Bot {
    stream: BotStream,
    pub config: BotConfig,
    pub profile: GameProfile,
    pub session_id: Uuid,
    pub world: ClientWorld,
}

impl Bot {
    /// Queries Server List Ping status (`status_response` JSON + `ping_request`/`pong_response` roundtrip).
    pub async fn status(
        addr: SocketAddr,
        host: &str,
        port: u16,
    ) -> Result<(serde_json::Value, i64)> {
        let mut stream = BotStream::connect(addr, false).await?;
        stream
            .send_packet(&Intention {
                protocol_version: version::PROTOCOL,
                host_name: host.into(),
                port,
                intention: ClientIntent::Status,
            })
            .await?;
        stream.set_protocol(ConnectionProtocol::Status);
        stream.send_packet(&status::StatusRequest).await?;

        let json = loop {
            let Some((id, body)) = stream.next_frame(Duration::from_secs(5)).await? else {
                bail!("EOF waiting for status_response");
            };
            match status::Clientbound::decode(id, &body[..])? {
                status::Clientbound::StatusResponse(sr) => break sr.status,
                status::Clientbound::PongResponse(_) | status::Clientbound::Unhandled { .. } => {}
            }
        };

        let cookie = 0x1234_5678_9ABC_DEF0i64;
        stream
            .send_packet(&status::PingRequest { time: cookie })
            .await?;
        let pong_time = loop {
            let Some((id, body)) = stream.next_frame(Duration::from_secs(5)).await? else {
                bail!("EOF waiting for pong_response");
            };
            if let status::Clientbound::PongResponse(pr) =
                status::Clientbound::decode(id, &body[..])?
            {
                break pr.time;
            }
        };
        stream.shutdown().await;
        Ok((json, pong_time))
    }

    /// Sends a legacy pre-1.7 ping (`FE` or `FE 01 FA MC|PingHost`) and returns raw bytes + decoded UTF-16BE string.
    pub async fn legacy_ping(
        addr: SocketAddr,
        host: &str,
        port: u16,
        format_16: bool,
    ) -> Result<(Vec<u8>, String)> {
        let raw = raw_legacy_ping(addr, host, port, format_16).await?;
        let decoded = if raw.len() >= 3 && raw[0] == 0xFF {
            let char_count = u16::from_be_bytes([raw[1], raw[2]]) as usize;
            let payload = &raw[3..raw.len().min(3 + char_count * 2)];
            let units: Vec<u16> = payload
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        } else {
            String::new()
        };
        Ok((raw, decoded))
    }

    /// Connects through Handshake, Login, and Configuration up to entering the Play protocol.
    pub async fn join(addr: SocketAddr, cfg: BotConfig) -> Result<Self> {
        let timeout = cfg.connect_timeout;
        let mut stream = BotStream::connect(addr, cfg.record_transcript).await?;
        let mut world = ClientWorld::default();

        // 1. Handshake
        stream
            .send_packet(&Intention {
                protocol_version: version::PROTOCOL,
                host_name: cfg.host.clone(),
                port: cfg.port,
                intention: ClientIntent::Login,
            })
            .await?;
        stream.set_protocol(ConnectionProtocol::Login);

        // 2. Login Hello
        let profile_id = match &cfg.auth {
            Auth::Offline(name) => uuid_util::create_offline_profile(name).id,
            Auth::Online { uuid, .. } => *uuid,
        };
        stream
            .send_packet(&ServerboundHello {
                name: cfg.auth.username().into(),
                profile_id,
            })
            .await?;

        let (profile, session_id) = loop {
            let Some((id, body)) = stream.next_frame(timeout).await? else {
                bail!("EOF or timeout during login");
            };
            match login::Clientbound::decode(id, &body[..])? {
                login::Clientbound::LoginDisconnect(dc) => {
                    bail!("Login rejected: {:?}", dc.reason);
                }
                login::Clientbound::Hello(hello) => {
                    let mut secret = [0u8; 16];
                    OsRng.fill_bytes(&mut secret);

                    if hello.should_authenticate {
                        match &cfg.auth {
                            Auth::Online {
                                access_token,
                                uuid,
                                session_join_url,
                                ..
                            } => {
                                let hash =
                                    server_hash(&hello.server_id, &secret, &hello.public_key);
                                let client = shared_bot_http_client();
                                let body_json = serde_json::json!({
                                    "accessToken": access_token,
                                    "selectedProfile": uuid.simple().to_string(),
                                    "serverId": hash,
                                });
                                let resp = client
                                    .post(session_join_url)
                                    .json(&body_json)
                                    .send()
                                    .await
                                    .context("session/minecraft/join HTTP error")?;
                                if !resp.status().is_success() {
                                    bail!("session join failed with HTTP {}", resp.status());
                                }
                            }
                            Auth::Offline(_) => {
                                bail!(
                                    "Server requested authentication but BotConfig uses Offline auth"
                                );
                            }
                        }
                    }

                    let pub_key = RsaPublicKey::from_public_key_der(&hello.public_key)
                        .context("invalid server SPKI public key")?;
                    let key_bytes = pub_key
                        .encrypt(&mut OsRng, Pkcs1v15Encrypt, &secret)
                        .context("RSA encrypt shared secret")?;
                    let enc_challenge = pub_key
                        .encrypt(&mut OsRng, Pkcs1v15Encrypt, &hello.challenge)
                        .context("RSA encrypt challenge")?;

                    stream
                        .send_packet(&Key {
                            key_bytes: Bytes::from(key_bytes),
                            encrypted_challenge: Bytes::from(enc_challenge),
                        })
                        .await?;
                    stream.enable_encryption(secret);
                }
                login::Clientbound::LoginCompression(lc) => {
                    world.compression_packet_seen = true;
                    world.compression_threshold = Some(lc.compression_threshold);
                    if lc.compression_threshold >= 0 {
                        stream.enable_compression(lc.compression_threshold as u32);
                    }
                }
                login::Clientbound::LoginFinished(lf) => {
                    stream.send_packet(&LoginAcknowledged).await?;
                    stream.set_protocol(ConnectionProtocol::Configuration);
                    break (lf.game_profile, lf.session_id);
                }
                login::Clientbound::CookieRequest(_)
                | login::Clientbound::CustomQuery(_)
                | login::Clientbound::Unhandled { .. } => {}
            }
        };

        // 3. Configuration phase
        stream
            .send_packet(&configuration::ClientInformation {
                information: cfg.client_info.clone(),
            })
            .await?;

        loop {
            let Some((id, body)) = stream.next_frame(timeout).await? else {
                bail!("EOF or timeout during configuration");
            };
            match configuration::Clientbound::decode(id, &body[..])? {
                configuration::Clientbound::SelectKnownPacks(skp) => {
                    world.known_packs_exchanged = true;
                    let reply = cfg.known_packs_response.clone().unwrap_or(skp.known_packs);
                    stream
                        .send_packet(&configuration::ServerboundSelectKnownPacks {
                            known_packs: reply,
                        })
                        .await?;
                }
                configuration::Clientbound::RegistryData(rd) => {
                    world
                        .config_registries
                        .insert(rd.registry.clone(), rd.entries.len());
                    world
                        .config_registry_entries
                        .insert(rd.registry, rd.entries);
                }
                configuration::Clientbound::UpdateTags(ut) => {
                    world.config_tags_count += ut.tags.len();
                    world.config_tags = ut.tags;
                }
                configuration::Clientbound::KeepAlive(ka) => {
                    stream
                        .send_packet(&configuration::ServerboundKeepAlive { id: ka.id })
                        .await?;
                }
                configuration::Clientbound::Ping(p) => {
                    stream
                        .send_packet(&configuration::Pong { id: p.id })
                        .await?;
                }
                configuration::Clientbound::Disconnect(dc) => {
                    bail!("Disconnected during configuration: {:?}", dc.reason);
                }
                configuration::Clientbound::FinishConfiguration(_) => {
                    stream
                        .send_packet(&configuration::ServerboundFinishConfiguration)
                        .await?;
                    stream.set_protocol(ConnectionProtocol::Play);
                    break;
                }
                _ => {}
            }
        }

        Ok(Self {
            stream,
            config: cfg,
            profile,
            session_id,
            world,
        })
    }

    pub async fn pump_once(&mut self, timeout: Duration) -> Result<Option<play::Clientbound>> {
        self.pump_once_inner(timeout, true).await
    }

    async fn pump_once_inner(
        &mut self,
        timeout: Duration,
        return_pkt: bool,
    ) -> Result<Option<play::Clientbound>> {
        let Some((id, body)) = self.stream.next_frame(timeout).await? else {
            return Ok(None);
        };
        let pkt = match play::Clientbound::decode(id, &body[..]) {
            Ok(p) => p,
            Err(_)
                if self.config.allow_vanilla_recipes
                    && id == lux_data::packets::play::clientbound::UPDATE_RECIPES =>
            {
                play::Clientbound::UpdateRecipes(play::UpdateRecipes)
            }
            Err(e) => return Err(e.into()),
        };

        enum AckAction {
            None,
            KeepAlive(i64),
            Teleport(i32, [f64; 3], f32, f32),
            Loaded,
            ChunkBatch,
            Ping(i32),
        }
        let ack = match &pkt {
            play::Clientbound::KeepAlive(ka) if self.config.behaviour.auto_keep_alive => {
                AckAction::KeepAlive(ka.id)
            }
            play::Clientbound::PlayerPosition(pp) if self.config.behaviour.auto_ack_teleport => {
                AckAction::Teleport(pp.id, pp.change.position, pp.change.y_rot, pp.change.x_rot)
            }
            play::Clientbound::GameEvent(ge)
                if ge.event == 13
                    && self.config.behaviour.auto_send_player_loaded
                    && !self.world.player_loaded_sent =>
            {
                AckAction::Loaded
            }
            play::Clientbound::ChunkBatchFinished(_)
                if self.config.behaviour.auto_chunk_batch_ack =>
            {
                AckAction::ChunkBatch
            }
            play::Clientbound::Ping(p) => AckAction::Ping(p.id),
            _ => AckAction::None,
        };
        let ret = if return_pkt {
            self.world.apply_play(&pkt);
            Some(pkt)
        } else {
            self.world.apply_play_owned(pkt);
            Some(play::Clientbound::ChunkBatchStart(play::ChunkBatchStart))
        };

        match ack {
            AckAction::KeepAlive(id) => self.send_keep_alive(id).await?,
            AckAction::Teleport(id, pos, yr, xr) => self.confirm_teleport(id, pos, yr, xr).await?,
            AckAction::Loaded => self.send_player_loaded().await?,
            AckAction::ChunkBatch => {
                self.stream
                    .send_packet(&ChunkBatchReceived {
                        desired_chunks_per_tick: self.config.behaviour.desired_chunks_per_tick,
                    })
                    .await?;
            }
            AckAction::Ping(id) => self.stream.send_packet(&play::Pong { id }).await?,
            AckAction::None => {}
        }

        Ok(ret)
    }

    pub async fn pump_until<F>(&mut self, timeout: Duration, mut pred: F) -> Result<()>
    where
        F: FnMut(&ClientWorld) -> bool,
    {
        if pred(&self.world) {
            return Ok(());
        }
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            let step = rem.min(Duration::from_millis(50));
            if self.pump_once_inner(step, false).await?.is_some() {
                if let Some(reason) = &self.world.disconnected {
                    bail!("Disconnected while waiting: {reason:?}");
                }
                if pred(&self.world) {
                    return Ok(());
                }
            } else if pred(&self.world) {
                return Ok(());
            } else if let Some(reason) = &self.world.disconnected {
                bail!("Disconnected while waiting: {reason:?}");
            }
        }
        bail!("Timed out after {timeout:?} waiting for condition");
    }

    pub async fn pump_for(&mut self, duration: Duration) -> Result<()> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            let _ = self
                .pump_once_inner(rem.min(Duration::from_millis(25)), false)
                .await?;
        }
        Ok(())
    }

    pub async fn send_keep_alive(&mut self, id: i64) -> Result<()> {
        self.world.keep_alives_answered += 1;
        self.stream.send_packet(&ServerboundKeepAlive { id }).await
    }

    pub async fn confirm_teleport(
        &mut self,
        id: i32,
        pos: [f64; 3],
        y_rot: f32,
        x_rot: f32,
    ) -> Result<()> {
        self.world.teleports_confirmed += 1;
        self.stream
            .send_packet(&AcceptTeleportation {
                id,
                x: pos[0],
                y: pos[1],
                z: pos[2],
                y_rot,
                x_rot,
            })
            .await
    }

    pub async fn send_player_loaded(&mut self) -> Result<()> {
        self.world.player_loaded_sent = true;
        self.stream.send_packet(&PlayerLoaded).await
    }

    pub async fn send_chat(&mut self, message: &str) -> Result<()> {
        self.stream
            .send_packet(&Chat {
                message: message.into(),
                time_stamp: 0,
                salt: 0,
                signature: None,
                last_seen: LastSeenUpdate {
                    offset: 0,
                    acknowledged: BitSet::default(),
                    checksum: 0,
                },
            })
            .await
    }

    pub async fn send_command(&mut self, command: &str) -> Result<()> {
        let cmd = command.strip_prefix('/').unwrap_or(command);
        self.stream
            .send_packet(&ChatCommand {
                command: cmd.into(),
            })
            .await
    }

    pub async fn move_to(&mut self, pos: [f64; 3], on_ground: bool) -> Result<()> {
        self.world.position = pos;
        self.stream
            .send_packet(&MovePlayerPos {
                pos,
                flags: MoveFlags {
                    on_ground,
                    horizontal_collision: false,
                },
            })
            .await?;
        self.stream.send_packet(&play::ClientTickEnd).await
    }

    pub async fn move_pos_rot(
        &mut self,
        pos: [f64; 3],
        y_rot: f32,
        x_rot: f32,
        on_ground: bool,
    ) -> Result<()> {
        self.world.position = pos;
        self.world.y_rot = y_rot;
        self.world.x_rot = x_rot;
        self.stream
            .send_packet(&MovePlayerPosRot {
                pos,
                y_rot,
                x_rot,
                flags: MoveFlags {
                    on_ground,
                    horizontal_collision: false,
                },
            })
            .await?;
        self.stream.send_packet(&play::ClientTickEnd).await
    }

    pub async fn send_punch(&mut self) -> Result<()> {
        self.stream.send_packet(&Punch).await
    }

    pub async fn use_item_on(
        &mut self,
        pos: lux_core::BlockPos,
        direction: lux_core::Direction,
        hand: play::InteractionHand,
        sequence: i32,
    ) -> Result<()> {
        self.stream
            .send_packet(&play::UseItemOn {
                hand,
                hit_result: lux_protocol::types::BlockHitResult::on_face(pos, direction),
                sequence,
            })
            .await
    }

    pub async fn player_action(
        &mut self,
        action: play::PlayerActionKind,
        pos: lux_core::BlockPos,
        direction: lux_core::Direction,
        sequence: i32,
    ) -> Result<()> {
        self.stream
            .send_packet(&play::PlayerAction {
                action,
                pos,
                direction: direction.get_3d_data_value() as u8,
                sequence,
            })
            .await
    }

    pub async fn set_carried_item(&mut self, slot: i16) -> Result<()> {
        self.world.selected_slot = i32::from(slot);
        self.stream
            .send_packet(&play::SetCarriedItem { slot })
            .await
    }

    pub async fn set_creative_slot(
        &mut self,
        slot_num: i16,
        item_stack: lux_core::ItemStack,
    ) -> Result<()> {
        self.stream
            .send_packet(&play::SetCreativeModeSlot {
                slot_num,
                item_stack,
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn container_click(
        &mut self,
        container_id: i32,
        state_id: i32,
        slot_num: i16,
        button_num: i8,
        container_input: lux_protocol::types::ContainerInput,
        changed_slots: Vec<(i16, lux_protocol::types::HashedStack)>,
        carried_item: lux_protocol::types::HashedStack,
    ) -> Result<()> {
        self.stream
            .send_packet(&play::ContainerClick {
                container_id,
                state_id,
                slot_num,
                button_num,
                container_input,
                changed_slots,
                carried_item,
            })
            .await
    }

    pub async fn container_close(&mut self, container_id: i32) -> Result<()> {
        self.stream
            .send_packet(&play::ServerboundContainerClose { container_id })
            .await
    }

    pub async fn attack_entity(&mut self, entity_id: i32) -> Result<()> {
        self.stream.send_packet(&play::Attack { entity_id }).await
    }

    pub async fn use_item(
        &mut self,
        hand: play::InteractionHand,
        sequence: i32,
        y_rot: f32,
        x_rot: f32,
    ) -> Result<()> {
        self.stream
            .send_packet(&play::UseItem {
                hand,
                sequence,
                y_rot,
                x_rot,
            })
            .await
    }

    pub async fn perform_respawn(&mut self) -> Result<()> {
        self.stream
            .send_packet(&play::ClientCommand {
                action: play::ClientCommandAction::PerformRespawn,
            })
            .await
    }

    pub async fn send_raw_play<P: Packet>(&mut self, pkt: &P) -> Result<()> {
        self.stream.send_packet(pkt).await
    }

    pub fn transcript(&self) -> &[TranscriptEntry] {
        &self.stream.transcript
    }

    pub async fn disconnect(self) {
        self.stream.shutdown().await;
    }
}

#[allow(dead_code)]
fn _keep_decode_exact() {
    let _ = decode_exact::<play::Login>;
}
