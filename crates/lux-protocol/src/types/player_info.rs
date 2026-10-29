//! Tab-list entries of `player_info_update` (docs/protocol/05).

use crate::EncodeError;
use bytes::{Bytes, BytesMut};
use lux_core::PropertyMap;
use lux_core::chat::Component;
use uuid::Uuid;

use crate::codec::{BitSet, Decode, DecodeError, Encode, read_string, write_string};

// port: net.minecraft.network.chat.RemoteChatSession$Data h=035ee07b
/// Session id + `ProfilePublicKey.Data` (expiry in epoch millis, X.509 key ≤ 512, signature ≤ 4096).
// deviation: the public key stays raw DER; vanilla parses it into an RSA key while decoding.
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode)]
pub struct ChatSessionData {
    pub session_id: Uuid,
    pub expires_at: i64,
    #[max_len = 512]
    pub public_key: Bytes,
    #[max_len = 4096]
    pub key_signature: Bytes,
}

/// `ClientboundPlayerInfoUpdatePacket.Action` bit indices.
pub mod action {
    pub const ADD_PLAYER: usize = 0;
    pub const INITIALIZE_CHAT: usize = 1;
    pub const UPDATE_GAME_MODE: usize = 2;
    pub const UPDATE_LISTED: usize = 3;
    pub const UPDATE_LATENCY: usize = 4;
    pub const UPDATE_DISPLAY_NAME: usize = 5;
    pub const UPDATE_LIST_ORDER: usize = 6;
    pub const UPDATE_HAT: usize = 7;
    pub const COUNT: usize = 8;
}

/// One entry. Only the fields of the packet's actions travel; the rest keep their defaults.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayerInfoEntry {
    pub profile_id: Uuid,
    /// `ADD_PLAYER`: name (≤ 16) and properties.
    pub name: String,
    pub properties: PropertyMap,
    pub chat_session: Option<ChatSessionData>,
    /// Game type id (`GameType.byId` on use).
    pub game_mode: i32,
    pub listed: bool,
    pub latency: i32,
    pub display_name: Option<Component>,
    pub list_order: i32,
    pub show_hat: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundPlayerInfoUpdatePacket h=d571c154
/// `actions` is the `EnumSet` (fixed bit set of 8 bits); each entry carries one payload per set
/// action, in ascending action order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayerInfoUpdate {
    pub actions: BitSet,
    pub entries: Vec<PlayerInfoEntry>,
}

impl PlayerInfoEntry {
    fn encode(&self, w: &mut BytesMut, actions: &BitSet) -> Result<(), EncodeError> {
        self.profile_id.encode(w)?;
        for a in (0..action::COUNT).filter(|&a| actions.get(a)) {
            match a {
                action::ADD_PLAYER => {
                    write_string(w, &self.name, 16)?;
                    self.properties.encode(w)?;
                }
                action::INITIALIZE_CHAT => self.chat_session.encode(w)?,
                action::UPDATE_GAME_MODE => crate::codec::write_varint(w, self.game_mode),
                action::UPDATE_LISTED => self.listed.encode(w)?,
                action::UPDATE_LATENCY => crate::codec::write_varint(w, self.latency),
                action::UPDATE_DISPLAY_NAME => self.display_name.encode(w)?,
                action::UPDATE_LIST_ORDER => crate::codec::write_varint(w, self.list_order),
                _ => self.show_hat.encode(w)?,
            }
        }
        Ok(())
    }

    fn decode(r: &mut &[u8], actions: &BitSet) -> Result<Self, DecodeError> {
        let mut e = PlayerInfoEntry {
            profile_id: Uuid::decode(r)?,
            ..Default::default()
        };
        for a in (0..action::COUNT).filter(|&a| actions.get(a)) {
            match a {
                action::ADD_PLAYER => {
                    e.name = read_string(r, 16)?;
                    e.properties = PropertyMap::decode(r)?;
                }
                action::INITIALIZE_CHAT => e.chat_session = Decode::decode(r)?,
                action::UPDATE_GAME_MODE => e.game_mode = crate::codec::read_varint(r)?,
                action::UPDATE_LISTED => e.listed = bool::decode(r)?,
                action::UPDATE_LATENCY => e.latency = crate::codec::read_varint(r)?,
                action::UPDATE_DISPLAY_NAME => e.display_name = Decode::decode(r)?,
                action::UPDATE_LIST_ORDER => e.list_order = crate::codec::read_varint(r)?,
                _ => e.show_hat = bool::decode(r)?,
            }
        }
        Ok(e)
    }
}

impl Encode for PlayerInfoUpdate {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.actions.encode_fixed(w, action::COUNT)?;
        crate::codec::write_count(w, self.entries.len(), i32::MAX as usize)?;
        for e in &self.entries {
            e.encode(w, &self.actions)?;
        }
        Ok(())
    }
}

impl Decode for PlayerInfoUpdate {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let actions = BitSet::decode_fixed(r, action::COUNT)?;
        let n = crate::codec::read_count(r, i32::MAX as usize)?;
        // every entry starts with a 16-byte UUID
        let mut entries = Vec::with_capacity(n.min(r.len() / 16));
        for _ in 0..n {
            entries.push(PlayerInfoEntry::decode(r, &actions)?);
        }
        Ok(Self { actions, entries })
    }
}
