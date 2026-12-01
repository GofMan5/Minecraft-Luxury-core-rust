//! Authentication mode and client automation behaviour flags.

use lux_protocol::packets::common::{
    ChatVisibility, ClientInformation, HumanoidArm, ParticleStatus,
};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum Auth {
    Offline(String),
    Online {
        username: String,
        uuid: Uuid,
        access_token: String,
        session_join_url: String,
    },
}

impl Auth {
    pub fn username(&self) -> &str {
        match self {
            Self::Offline(name) => name,
            Self::Online { username, .. } => username,
        }
    }
}

/// Controls which automatic responses [`crate::Bot`] sends while pumping Play packets.
#[derive(Debug, Clone)]
pub struct Behaviour {
    pub auto_ack_teleport: bool,
    pub auto_send_player_loaded: bool,
    pub auto_keep_alive: bool,
    pub auto_chunk_batch_ack: bool,
    pub desired_chunks_per_tick: f32,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self::standard()
    }
}

impl Behaviour {
    pub fn standard() -> Self {
        Self {
            auto_ack_teleport: true,
            auto_send_player_loaded: true,
            auto_keep_alive: true,
            auto_chunk_batch_ack: true,
            desired_chunks_per_tick: 20.0,
        }
    }

    /// Passive mode for protocol-level tests (no automatic teleport confirm, keepalive, or
    /// `player_loaded`).
    pub fn passive() -> Self {
        Self {
            auto_ack_teleport: false,
            auto_send_player_loaded: false,
            auto_keep_alive: false,
            auto_chunk_batch_ack: true,
            desired_chunks_per_tick: 20.0,
        }
    }
}

pub fn default_client_info() -> ClientInformation {
    ClientInformation {
        language: "en_us".into(),
        view_distance: 10,
        chat_visibility: ChatVisibility::Full,
        chat_colors: true,
        model_customisation: 0x7F,
        main_hand: HumanoidArm::Right,
        text_filtering_enabled: false,
        allows_listing: true,
        particle_status: ParticleStatus::All,
    }
}
