//! Handshaking protocol (docs/protocol/01).

use crate::EncodeError;
use bytes::BytesMut;

use crate::codec::{Decode, DecodeError, Encode, read_varint, write_varint};

// port: net.minecraft.network.protocol.handshake.ClientIntent h=034267ea
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientIntent {
    Status,
    Login,
    Transfer,
}

impl Encode for ClientIntent {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, *self as i32 + 1);
        Ok(())
    }
}

impl Decode for ClientIntent {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        match read_varint(r)? {
            1 => Ok(Self::Status),
            2 => Ok(Self::Login),
            3 => Ok(Self::Transfer),
            _ => Err(DecodeError::Invalid("Unknown connection intent")),
        }
    }
}

// port: net.minecraft.network.protocol.handshake.ClientIntentionPacket h=a18d234e
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::handshake::serverbound::INTENTION, name = "minecraft:intention", state = Handshaking, flow = Serverbound, terminal)]
pub struct Intention {
    #[varint]
    pub protocol_version: i32,
    #[max_len = 255]
    pub host_name: String,
    pub port: u16,
    pub intention: ClientIntent,
}

super::dispatch!(Serverbound, lux_data::packets::handshake::serverbound::COUNT {
    Intention(Intention),
});
