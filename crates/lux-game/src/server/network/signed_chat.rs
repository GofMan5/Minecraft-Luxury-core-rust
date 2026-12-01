//! port: net.minecraft.network.chat.SignedMessageChain @26.3
//! Chat session tracking, `LastSeenMessages` acknowledgement, and `enforce-secure-profile` checks.

use std::sync::{Arc, RwLock};

use indexmap::IndexMap;
use lux_protocol::packets::play::ChatSessionUpdate;
use lux_protocol::types::ChatSessionData;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct PlayerChatSession {
    pub session: ChatSessionData,
    pub last_message_index: i32,
    pub last_acknowledged_offset: i32,
}

impl PlayerChatSession {
    pub fn to_wire(&self) -> ChatSessionData {
        self.session.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatValidationResult {
    /// Accepted (either valid session/signature or `enforce-secure-profile = false`).
    Accepted { signed: bool },
    /// Rejected because `enforce-secure-profile = true` and message/session is missing/invalid.
    Rejected(&'static str),
}

#[derive(Debug, Default)]
pub struct SignedChatState {
    pub sessions: IndexMap<Uuid, PlayerChatSession>,
    pub enforce_secure_profile: bool,
}

impl SignedChatState {
    pub fn new(enforce_secure_profile: bool) -> Self {
        Self {
            sessions: IndexMap::new(),
            enforce_secure_profile,
        }
    }

    pub fn update_session(&mut self, player_uuid: Uuid, pkt: &ChatSessionUpdate) {
        self.sessions.insert(
            player_uuid,
            PlayerChatSession {
                session: pkt.session.clone(),
                last_message_index: -1,
                last_acknowledged_offset: 0,
            },
        );
    }

    pub fn remove_session(&mut self, player_uuid: &Uuid) {
        self.sessions.shift_remove(player_uuid);
    }

    pub fn ack_offset(&mut self, player_uuid: &Uuid, offset: i32) {
        if let Some(s) = self.sessions.get_mut(player_uuid) {
            s.last_acknowledged_offset = s.last_acknowledged_offset.saturating_add(offset);
        }
    }

    pub fn validate_chat_packet(
        &mut self,
        player_uuid: &Uuid,
        has_signature: bool,
        last_seen_offset: i32,
    ) -> ChatValidationResult {
        if let Some(s) = self.sessions.get_mut(player_uuid) {
            if self.enforce_secure_profile && (!has_signature || s.session.public_key.is_empty()) {
                return ChatValidationResult::Rejected("multiplayer.disconnect.unsigned_chat");
            }
            if has_signature {
                s.last_message_index = s.last_message_index.wrapping_add(1);
            }
            if last_seen_offset < 0 {
                return ChatValidationResult::Rejected(
                    "multiplayer.disconnect.chat_validation_failed",
                );
            }
            return ChatValidationResult::Accepted {
                signed: has_signature,
            };
        }
        if self.enforce_secure_profile && !has_signature {
            return ChatValidationResult::Rejected("multiplayer.disconnect.unsigned_chat");
        }
        ChatValidationResult::Accepted {
            signed: has_signature,
        }
    }
}

#[derive(Clone, Default)]
pub struct SharedSignedChat {
    inner: Arc<RwLock<SignedChatState>>,
}

impl SharedSignedChat {
    pub fn new(enforce_secure_profile: bool) -> Self {
        Self {
            inner: Arc::new(RwLock::new(SignedChatState::new(enforce_secure_profile))),
        }
    }

    pub fn read(&self) -> std::sync::RwLockReadGuard<'_, SignedChatState> {
        self.inner.read().expect("signed chat lock")
    }

    pub fn write(&self) -> std::sync::RwLockWriteGuard<'_, SignedChatState> {
        self.inner.write().expect("signed chat lock")
    }
}
