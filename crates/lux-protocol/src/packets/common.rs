//! Packets vanilla registers in more than one protocol (`common`, `cookie`, `ping` packages) and
//! the value types they carry.
//!
//! The packet structs are stamped into each state module by [`cookie_packets!`],
//! [`ping_packets!`] and [`common_packets!`], because `Packet::ID`/`PROTOCOL` differ per state.
// deviation: vanilla has one class per shared packet; here each state gets its own struct.

use crate::EncodeError;
use bytes::BytesMut;
use lux_core::Identifier;
use lux_nbt::{NbtAccounter, Tag};

use super::id_enum;
use crate::codec::nbt::{read_nbt, write_nbt};
use crate::codec::{Decode, DecodeError, Encode, read_byte_array, write_byte_array};

// port: net.minecraft.world.entity.player.ChatVisiblity h=bb1be9de
id_enum! { pub enum ChatVisibility(wrap) { Full, System, Hidden } }

// port: net.minecraft.world.entity.HumanoidArm h=8441deb5
id_enum! { pub enum HumanoidArm(zero) { Left, Right } }

// port: net.minecraft.server.level.ParticleStatus h=eab3723e
id_enum! { pub enum ParticleStatus(wrap) { All, Decreased, Minimal } }

// port: net.minecraft.server.level.ClientInformation h=15867ccf
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct ClientInformation {
    #[max_len = 16]
    pub language: String,
    pub view_distance: i8,
    pub chat_visibility: ChatVisibility,
    pub chat_colors: bool,
    pub model_customisation: u8,
    pub main_hand: HumanoidArm,
    pub text_filtering_enabled: bool,
    pub allows_listing: bool,
    pub particle_status: ParticleStatus,
}

/// `ServerboundResourcePackPacket.Action`; out-of-range ids are an error (plain `idMapper`
/// over `values()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, crate::Encode, crate::Decode)]
pub enum ResourcePackAction {
    SuccessfullyLoaded,
    Declined,
    FailedDownload,
    Accepted,
    Downloaded,
    InvalidUrl,
    FailedReload,
    Discarded,
}

impl ResourcePackAction {
    /// Every action but the two intermediate ones ends the pack exchange
    /// (`handleResourcePackResponse` → `finishCurrentTask`). The packet itself is not terminal.
    // port: net.minecraft.network.protocol.common.ServerboundResourcePackPacket$Action#isTerminal h=d2d0cdab
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Accepted | Self::Downloaded)
    }
}

/// `ServerboundCustomClickActionPacket` payload: optional NBT inside a VarInt-length slice of at
/// most 65536 bytes, read with a 32 KiB / depth-16 quota. Bytes left in the slice are ignored.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClickPayload(pub Option<Tag>);

const CLICK_PAYLOAD_MAX: usize = 65536;

impl Encode for ClickPayload {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let mut scratch = BytesMut::new();
        write_nbt(&mut scratch, self.0.as_ref())?;
        write_byte_array(w, &scratch, CLICK_PAYLOAD_MAX)?;
        Ok(())
    }
}

impl Decode for ClickPayload {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let mut slice = read_byte_array(r, CLICK_PAYLOAD_MAX)?;
        read_nbt(&mut slice, &mut NbtAccounter::new(32768, 16)).map(ClickPayload)
    }
}

/// `TagNetworkSerialization.NetworkPayload` per registry: tag name → registry ids.
pub type TagPayload = Vec<(Identifier, Vec<crate::codec::VarInt>)>;

/// Cookie packets (login, configuration, play).
macro_rules! cookie_packets {
    ($state:ident, $m:ident) => {
        // port: net.minecraft.network.protocol.cookie.ClientboundCookieRequestPacket h=9dac0688
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::COOKIE_REQUEST, name = "minecraft:cookie_request", state = $state, flow = Clientbound)]
        pub struct CookieRequest {
            pub key: ::lux_core::Identifier,
        }

        // port: net.minecraft.network.protocol.cookie.ServerboundCookieResponsePacket h=2f50aa13
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::serverbound::COOKIE_RESPONSE, name = "minecraft:cookie_response", state = $state, flow = Serverbound)]
        pub struct CookieResponse {
            pub key: ::lux_core::Identifier,
            #[max_len = 5120]
            pub payload: Option<::bytes::Bytes>,
        }
    };
}
pub(crate) use cookie_packets;

/// Ping request / pong response (status, play).
macro_rules! ping_packets {
    ($state:ident, $m:ident) => {
        // port: net.minecraft.network.protocol.ping.ServerboundPingRequestPacket h=3ce664aa
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::serverbound::PING_REQUEST, name = "minecraft:ping_request", state = $state, flow = Serverbound)]
        pub struct PingRequest {
            pub time: i64,
        }

        // port: net.minecraft.network.protocol.ping.ClientboundPongResponsePacket h=df6c72b1
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::PONG_RESPONSE, name = "minecraft:pong_response", state = $state, flow = Clientbound)]
        pub struct PongResponse {
            pub time: i64,
        }
    };
}
pub(crate) use ping_packets;

/// `common` package packets (configuration, play).
macro_rules! common_packets {
    ($state:ident, $m:ident) => {
        // port: net.minecraft.network.protocol.common.ClientboundCustomPayloadPacket h=31d93a6d
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::CUSTOM_PAYLOAD, name = "minecraft:custom_payload", state = $state, flow = Clientbound)]
        pub struct ClientboundCustomPayload {
            pub id: ::lux_core::Identifier,
            pub data: $crate::packets::Rest<1048576>,
        }

        // port: net.minecraft.network.protocol.common.ClientboundDisconnectPacket h=83e56089
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::DISCONNECT, name = "minecraft:disconnect", state = $state, flow = Clientbound)]
        pub struct Disconnect {
            pub reason: ::lux_core::chat::Component,
        }

        // port: net.minecraft.network.protocol.common.ClientboundKeepAlivePacket h=3681da0a
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::KEEP_ALIVE, name = "minecraft:keep_alive", state = $state, flow = Clientbound)]
        pub struct ClientboundKeepAlive {
            pub id: i64,
        }

        // port: net.minecraft.network.protocol.common.ClientboundPingPacket h=3178bbe4
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::PING, name = "minecraft:ping", state = $state, flow = Clientbound)]
        pub struct Ping {
            pub id: i32,
        }

        // port: net.minecraft.network.protocol.common.ClientboundPostEffectsPacket h=2319839e
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::POST_EFFECTS, name = "minecraft:post_effects", state = $state, flow = Clientbound)]
        pub struct PostEffects {
            pub effects: Vec<::lux_core::Identifier>,
        }

        // port: net.minecraft.network.protocol.common.ClientboundUpdateTagsPacket h=dbcb3348
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::UPDATE_TAGS, name = "minecraft:update_tags", state = $state, flow = Clientbound)]
        pub struct UpdateTags {
            pub tags: Vec<(::lux_core::Identifier, $crate::packets::common::TagPayload)>,
        }

        // port: net.minecraft.network.protocol.common.ServerboundClientInformationPacket h=01040ea8
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::serverbound::CLIENT_INFORMATION, name = "minecraft:client_information", state = $state, flow = Serverbound)]
        pub struct ClientInformation {
            pub information: $crate::packets::common::ClientInformation,
        }

        // port: net.minecraft.network.protocol.common.ServerboundCustomClickActionPacket h=e8cce396
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::serverbound::CUSTOM_CLICK_ACTION, name = "minecraft:custom_click_action", state = $state, flow = Serverbound)]
        pub struct CustomClickAction {
            pub id: ::lux_core::Identifier,
            pub payload: $crate::packets::common::ClickPayload,
        }

        // port: net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket h=0113170a
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::serverbound::CUSTOM_PAYLOAD, name = "minecraft:custom_payload", state = $state, flow = Serverbound)]
        pub struct ServerboundCustomPayload {
            pub id: ::lux_core::Identifier,
            pub data: $crate::packets::Rest<32767>,
        }

        // port: net.minecraft.network.protocol.common.ServerboundKeepAlivePacket h=3b848e47
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::serverbound::KEEP_ALIVE, name = "minecraft:keep_alive", state = $state, flow = Serverbound)]
        pub struct ServerboundKeepAlive {
            pub id: i64,
        }

        // port: net.minecraft.network.protocol.common.ServerboundPongPacket h=27a80cb4
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::serverbound::PONG, name = "minecraft:pong", state = $state, flow = Serverbound)]
        pub struct Pong {
            pub id: i32,
        }

        // port: net.minecraft.network.protocol.common.ServerboundResourcePackPacket h=ab0fb2fc
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::serverbound::RESOURCE_PACK, name = "minecraft:resource_pack", state = $state, flow = Serverbound)]
        pub struct ResourcePack {
            pub id: ::uuid::Uuid,
            pub action: $crate::packets::common::ResourcePackAction,
        }

        // port: net.minecraft.network.protocol.common.ClientboundResourcePackPopPacket
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::RESOURCE_PACK_POP, name = "minecraft:resource_pack_pop", state = $state, flow = Clientbound)]
        pub struct ResourcePackPop {
            pub id: Option<::uuid::Uuid>,
        }

        // port: net.minecraft.network.protocol.common.ClientboundResourcePackPushPacket
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::RESOURCE_PACK_PUSH, name = "minecraft:resource_pack_push", state = $state, flow = Clientbound)]
        pub struct ResourcePackPush {
            pub id: ::uuid::Uuid,
            pub url: String,
            #[max_len = 40]
            pub hash: String,
            pub required: bool,
            pub prompt: Option<::lux_core::chat::Component>,
        }

        // port: net.minecraft.network.protocol.common.ClientboundStoreCookiePacket
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::STORE_COOKIE, name = "minecraft:store_cookie", state = $state, flow = Clientbound)]
        pub struct StoreCookie {
            pub key: ::lux_core::Identifier,
            #[max_len = 5120]
            pub payload: ::bytes::Bytes,
        }

        // port: net.minecraft.network.protocol.common.ClientboundTransferPacket
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::TRANSFER, name = "minecraft:transfer", state = $state, flow = Clientbound)]
        pub struct Transfer {
            pub host: String,
            #[varint]
            pub port: i32,
        }

        // port: net.minecraft.network.protocol.common.ClientboundCustomReportDetailsPacket
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::CUSTOM_REPORT_DETAILS, name = "minecraft:custom_report_details", state = $state, flow = Clientbound)]
        pub struct CustomReportDetails {
            #[max_len = 32]
            pub details: Vec<(String, String)>,
        }

        // port: net.minecraft.network.protocol.common.ClientboundServerLinksPacket
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::SERVER_LINKS, name = "minecraft:server_links", state = $state, flow = Clientbound)]
        pub struct ServerLinks {
            pub payload: $crate::packets::Rest<65536>,
        }

        // port: net.minecraft.network.protocol.common.ClientboundClearDialogPacket
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::CLEAR_DIALOG, name = "minecraft:clear_dialog", state = $state, flow = Clientbound)]
        pub struct ClearDialog;

        // port: net.minecraft.network.protocol.common.ClientboundShowDialogPacket
        #[derive(Debug, Clone, PartialEq, $crate::Encode, $crate::Decode, $crate::Packet)]
        #[packet(id = ::lux_data::packets::$m::clientbound::SHOW_DIALOG, name = "minecraft:show_dialog", state = $state, flow = Clientbound)]
        pub struct ShowDialog {
            pub payload: $crate::packets::Rest<262144>,
        }
    };
}
pub(crate) use common_packets;
