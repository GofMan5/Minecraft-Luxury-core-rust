//! Login protocol (docs/protocol/03).

use crate::EncodeError;
use bytes::{Bytes, BytesMut};
use lux_core::chat::{self, Component};
use lux_core::{GameProfile, Identifier};
use uuid::Uuid;

use super::Rest;
use super::status::{read_json, write_json};
use crate::codec::{Decode, DecodeError, Encode};

super::common::cookie_packets!(Login, login);

// port: net.minecraft.network.protocol.login.ClientboundLoginDisconnectPacket h=be71d553
/// The reason travels as JSON text (max 262144), not NBT.
// deviation: vanilla reads the reason with `lenientJson(262144)` (lenient GSON); this parses strict
// JSON.
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::login::clientbound::LOGIN_DISCONNECT, name = "minecraft:login_disconnect", state = Login, flow = Clientbound)]
pub struct LoginDisconnect {
    pub reason: Component,
}

const DISCONNECT_MAX: usize = 262144;

impl Encode for LoginDisconnect {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let json = chat::to_json(&self.reason).map_err(EncodeError::Component)?;
        write_json(w, &json, DISCONNECT_MAX)?;
        Ok(())
    }
}

impl Decode for LoginDisconnect {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let reason = chat::from_json(&read_json(r, DISCONNECT_MAX)?)
            .map_err(|_| DecodeError::Invalid("Failed to decode component"))?;
        Ok(Self { reason })
    }
}

// port: net.minecraft.network.protocol.login.ClientboundHelloPacket h=9961079c
/// `server_id` is read with a 20-char limit but written with the default 32767, like vanilla.
#[derive(Debug, Clone, PartialEq, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::login::clientbound::HELLO, name = "minecraft:hello", state = Login, flow = Clientbound)]
pub struct ClientboundHello {
    #[max_len = 20]
    pub server_id: String,
    pub public_key: Bytes,
    pub challenge: Bytes,
    pub should_authenticate: bool,
}

impl Encode for ClientboundHello {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.server_id.encode(w)?;
        self.public_key.encode(w)?;
        self.challenge.encode(w)?;
        self.should_authenticate.encode(w)
    }
}

// port: net.minecraft.network.protocol.login.ClientboundLoginFinishedPacket h=f94422d5
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::login::clientbound::LOGIN_FINISHED, name = "minecraft:login_finished", state = Login, flow = Clientbound, terminal)]
pub struct LoginFinished {
    pub game_profile: GameProfile,
    pub session_id: Uuid,
}

// port: net.minecraft.network.protocol.login.ClientboundLoginCompressionPacket h=5906dfbb
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::login::clientbound::LOGIN_COMPRESSION, name = "minecraft:login_compression", state = Login, flow = Clientbound)]
pub struct LoginCompression {
    #[varint]
    pub compression_threshold: i32,
}

// port: net.minecraft.network.protocol.login.ClientboundCustomQueryPacket h=2d86c09c
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::login::clientbound::CUSTOM_QUERY, name = "minecraft:custom_query", state = Login, flow = Clientbound)]
pub struct CustomQuery {
    #[varint]
    pub transaction_id: i32,
    pub id: Identifier,
    pub data: Rest<1048576>,
}

// port: net.minecraft.network.protocol.login.ServerboundHelloPacket h=7e038f93
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::login::serverbound::HELLO, name = "minecraft:hello", state = Login, flow = Serverbound)]
pub struct ServerboundHello {
    #[max_len = 16]
    pub name: String,
    pub profile_id: Uuid,
}

// port: net.minecraft.network.protocol.login.ServerboundKeyPacket h=bf26fddf
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::login::serverbound::KEY, name = "minecraft:key", state = Login, flow = Serverbound)]
pub struct Key {
    pub key_bytes: Bytes,
    pub encrypted_challenge: Bytes,
}

// port: net.minecraft.network.protocol.login.ServerboundCustomQueryAnswerPacket h=8fc5ac0f
/// `data` is everything after the transaction id. Vanilla writes the nullable answer with a bool
/// prefix, so an absent answer is `data == [0x00]`.
// deviation: the answer body is kept raw (vanilla reads and discards unknown answers).
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::login::serverbound::CUSTOM_QUERY_ANSWER, name = "minecraft:custom_query_answer", state = Login, flow = Serverbound)]
pub struct CustomQueryAnswer {
    #[varint]
    pub transaction_id: i32,
    pub data: Rest<1048576>,
}

// port: net.minecraft.network.protocol.login.ServerboundLoginAcknowledgedPacket h=631ee6e8
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::login::serverbound::LOGIN_ACKNOWLEDGED, name = "minecraft:login_acknowledged", state = Login, flow = Serverbound, terminal)]
pub struct LoginAcknowledged;

super::dispatch!(Serverbound, lux_data::packets::login::serverbound::COUNT {
    Hello(ServerboundHello),
    Key(Key),
    CustomQueryAnswer(CustomQueryAnswer),
    LoginAcknowledged(LoginAcknowledged),
    CookieResponse(CookieResponse),
});

super::dispatch!(Clientbound, lux_data::packets::login::clientbound::COUNT {
    LoginDisconnect(LoginDisconnect),
    Hello(ClientboundHello),
    LoginFinished(LoginFinished),
    LoginCompression(LoginCompression),
    CustomQuery(CustomQuery),
    CookieRequest(CookieRequest),
});
