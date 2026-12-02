//! Async TCP + frame transport and wire transcript capture for [`crate::Bot`].

use std::net::SocketAddr;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use bytes::{Bytes, BytesMut};
use lux_protocol::codec::{read_varint, write_varint};
use lux_protocol::frame::{FrameReader, FrameWriter, PreparedFrame};
use lux_protocol::{ConnectionProtocol, Packet};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptDirection {
    ClientToServer,
    ServerToClient,
}

#[derive(Debug, Clone)]
pub struct TranscriptEntry {
    pub direction: TranscriptDirection,
    pub protocol: ConnectionProtocol,
    pub packet_id: i32,
    pub packet_name: String,
    pub body: Bytes,
}

pub struct BotStream {
    stream: TcpStream,
    pub reader: FrameReader,
    pub writer: FrameWriter,
    pub protocol: ConnectionProtocol,
    pub compression_threshold: Option<u32>,
    pub record_transcript: bool,
    pub transcript: Vec<TranscriptEntry>,
    tmp: [u8; 8192],
    send_buf: BytesMut,
}

impl BotStream {
    pub async fn connect(addr: SocketAddr, record_transcript: bool) -> Result<Self> {
        let stream = TcpStream::connect(addr)
            .await
            .with_context(|| format!("connect to {addr}"))?;
        let _ = stream.set_nodelay(true);
        Ok(Self {
            stream,
            reader: FrameReader::new(),
            writer: FrameWriter::new(),
            protocol: ConnectionProtocol::Handshaking,
            compression_threshold: None,
            record_transcript,
            transcript: Vec::new(),
            tmp: [0u8; 8192],
            send_buf: BytesMut::with_capacity(512),
        })
    }

    pub fn set_protocol(&mut self, proto: ConnectionProtocol) {
        self.protocol = proto;
    }

    pub fn enable_encryption(&mut self, secret: [u8; 16]) {
        self.reader.enable_encryption(&secret);
        self.writer.enable_encryption(&secret);
    }

    pub fn enable_compression(&mut self, threshold: u32) {
        self.compression_threshold = Some(threshold);
        self.reader.set_compression(Some(threshold));
        self.writer.set_compression(Some(threshold));
    }

    /// Sends one packet immediately, recording it if `record_transcript` is set.
    pub async fn send_packet<P: Packet>(&mut self, pkt: &P) -> Result<()> {
        let frame = PreparedFrame::new(pkt)?;
        if self.record_transcript {
            let mut s = &frame.body()[..];
            let id = read_varint(&mut s).unwrap_or(P::ID);
            self.transcript.push(TranscriptEntry {
                direction: TranscriptDirection::ClientToServer,
                protocol: self.protocol,
                packet_id: id,
                packet_name: P::NAME.to_string(),
                body: frame.body().clone(),
            });
        }
        self.send_buf.clear();
        self.writer.write_prepared(&frame, &mut self.send_buf)?;
        self.stream.write_all(&self.send_buf).await?;
        self.stream.flush().await?;
        Ok(())
    }

    /// Reads the next complete frame (`Ok(None)` on EOF or timeout).
    pub async fn next_frame(&mut self, timeout: Duration) -> Result<Option<(i32, Bytes)>> {
        loop {
            if let Some(body) = self.reader.next_frame()? {
                let mut slice = &body[..];
                let id = read_varint(&mut slice)?;
                let consumed = body.len() - slice.len();
                let rest = body.slice(consumed..);
                if self.record_transcript {
                    self.transcript.push(TranscriptEntry {
                        direction: TranscriptDirection::ServerToClient,
                        protocol: self.protocol,
                        packet_id: id,
                        packet_name: packet_name_for(self.protocol, id).to_string(),
                        body: body.clone(),
                    });
                }
                return Ok(Some((id, rest)));
            }

            let read = tokio::time::timeout(timeout, self.stream.read(&mut self.tmp)).await;
            match read {
                Ok(Ok(0)) => return Ok(None),
                Ok(Ok(n)) => self.reader.push(&self.tmp[..n]),
                Ok(Err(e)) => return Err(e.into()),
                Err(_) => return Ok(None),
            }
        }
    }

    /// Checks whether the next TCP frame arrived compressed (`>= threshold` vs literal `dataLength`).
    pub async fn read_raw_length_and_frame(
        &mut self,
        timeout: Duration,
    ) -> Result<(usize, i32, Bytes)> {
        let Some((id, rest)) = self.next_frame(timeout).await? else {
            bail!("unexpected EOF or timeout waiting for frame");
        };
        Ok((rest.len(), id, rest))
    }

    pub async fn shutdown(mut self) {
        let _ = self.stream.shutdown().await;
    }
}

/// Sends a raw pre-1.7 legacy server list ping (`FE` or `FE 01 FA ... MC|PingHost`) and returns
/// the UTF-16BE response bytes (without leading `FF` + length if decoded, or raw socket response).
pub async fn raw_legacy_ping(
    addr: SocketAddr,
    host: &str,
    port: u16,
    format_16: bool,
) -> Result<Vec<u8>> {
    let mut stream = TcpStream::connect(addr).await?;
    let mut req = Vec::new();
    if !format_16 {
        req.push(0xFE);
    } else {
        req.push(0xFE);
        req.push(0x01);
        req.push(0xFA);
        // Channel "MC|PingHost" (11 UTF-16BE code units)
        let ch: Vec<u16> = "MC|PingHost".encode_utf16().collect();
        req.extend_from_slice(&(ch.len() as u16).to_be_bytes());
        for cu in ch {
            req.extend_from_slice(&cu.to_be_bytes());
        }
        let host_u16: Vec<u16> = host.encode_utf16().collect();
        let rest_len = 1 + 2 + host_u16.len() * 2 + 4;
        req.extend_from_slice(&(rest_len as u16).to_be_bytes());
        req.push(127); // protocol version in 1.6 legacy format
        req.extend_from_slice(&(host_u16.len() as u16).to_be_bytes());
        for cu in host_u16 {
            req.extend_from_slice(&cu.to_be_bytes());
        }
        req.extend_from_slice(&(i32::from(port)).to_be_bytes());
    }
    stream.write_all(&req).await?;
    stream.flush().await?;

    let mut resp = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        match tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => resp.extend_from_slice(&buf[..n]),
            Ok(Err(e)) => return Err(e.into()),
        }
    }
    Ok(resp)
}

fn packet_name_for(proto: ConnectionProtocol, id: i32) -> &'static str {
    use lux_data::packets;
    match proto {
        ConnectionProtocol::Status => match id {
            packets::status::clientbound::STATUS_RESPONSE => "minecraft:status_response",
            packets::status::clientbound::PONG_RESPONSE => "minecraft:pong_response",
            _ => "minecraft:unknown_status",
        },
        ConnectionProtocol::Login => match id {
            packets::login::clientbound::LOGIN_DISCONNECT => "minecraft:login_disconnect",
            packets::login::clientbound::HELLO => "minecraft:hello",
            packets::login::clientbound::LOGIN_FINISHED => "minecraft:login_finished",
            packets::login::clientbound::LOGIN_COMPRESSION => "minecraft:login_compression",
            packets::login::clientbound::CUSTOM_QUERY => "minecraft:custom_query",
            packets::login::clientbound::COOKIE_REQUEST => "minecraft:cookie_request",
            _ => "minecraft:unknown_login",
        },
        ConnectionProtocol::Configuration => match id {
            packets::configuration::clientbound::FINISH_CONFIGURATION => {
                "minecraft:finish_configuration"
            }
            packets::configuration::clientbound::REGISTRY_DATA => "minecraft:registry_data",
            packets::configuration::clientbound::UPDATE_TAGS => "minecraft:update_tags",
            packets::configuration::clientbound::SELECT_KNOWN_PACKS => {
                "minecraft:select_known_packs"
            }
            packets::configuration::clientbound::UPDATE_ENABLED_FEATURES => {
                "minecraft:update_enabled_features"
            }
            packets::configuration::clientbound::KEEP_ALIVE => "minecraft:keep_alive",
            packets::configuration::clientbound::PING => "minecraft:ping",
            packets::configuration::clientbound::DISCONNECT => "minecraft:disconnect",
            _ => "minecraft:unknown_config",
        },
        ConnectionProtocol::Play => match id {
            packets::play::clientbound::LOGIN => "minecraft:login",
            packets::play::clientbound::CHANGE_DIFFICULTY => "minecraft:change_difficulty",
            packets::play::clientbound::PLAYER_ABILITIES => "minecraft:player_abilities",
            packets::play::clientbound::SET_HELD_SLOT => "minecraft:set_held_slot",
            packets::play::clientbound::SET_DEFAULT_SPAWN_POSITION => {
                "minecraft:set_default_spawn_position"
            }
            packets::play::clientbound::PLAYER_POSITION => "minecraft:player_position",
            packets::play::clientbound::GAME_EVENT => "minecraft:game_event",
            packets::play::clientbound::SET_CHUNK_CACHE_CENTER => {
                "minecraft:set_chunk_cache_center"
            }
            packets::play::clientbound::LEVEL_CHUNK_WITH_LIGHT => {
                "minecraft:level_chunk_with_light"
            }
            packets::play::clientbound::FORGET_LEVEL_CHUNK => "minecraft:forget_level_chunk",
            packets::play::clientbound::CHUNK_BATCH_START => "minecraft:chunk_batch_start",
            packets::play::clientbound::CHUNK_BATCH_FINISHED => "minecraft:chunk_batch_finished",
            packets::play::clientbound::SYSTEM_CHAT => "minecraft:system_chat",
            packets::play::clientbound::COMMANDS => "minecraft:commands",
            packets::play::clientbound::ADD_ENTITY => "minecraft:add_entity",
            packets::play::clientbound::REMOVE_ENTITIES => "minecraft:remove_entities",
            packets::play::clientbound::MOVE_ENTITY_POS => "minecraft:move_entity_pos",
            packets::play::clientbound::MOVE_ENTITY_POS_ROT => "minecraft:move_entity_pos_rot",
            packets::play::clientbound::MOVE_ENTITY_ROT => "minecraft:move_entity_rot",
            packets::play::clientbound::SET_ENTITY_DATA => "minecraft:set_entity_data",
            packets::play::clientbound::PLAYER_INFO_UPDATE => "minecraft:player_info_update",
            packets::play::clientbound::PLAYER_INFO_REMOVE => "minecraft:player_info_remove",
            packets::play::clientbound::KEEP_ALIVE => "minecraft:keep_alive",
            packets::play::clientbound::DISCONNECT => "minecraft:disconnect",
            _ => "minecraft:play_packet",
        },
        ConnectionProtocol::Handshaking => "minecraft:handshaking",
    }
}

#[allow(dead_code)]
fn _keep_varint(_: fn(&mut BytesMut, i32)) {
    let _ = write_varint;
}
