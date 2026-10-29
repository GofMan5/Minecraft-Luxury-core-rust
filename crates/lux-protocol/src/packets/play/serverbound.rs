//! Serverbound play packets of M1 (docs/protocol/05).

use crate::EncodeError;
use bytes::{BufMut, BytesMut};
use lux_core::BlockPos;

use crate::codec::{BitSet, Decode, DecodeError, Encode};
use crate::types::ChatSessionData;

// port: net.minecraft.network.protocol.game.ServerboundAcceptTeleportationPacket h=9e5dae46
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::ACCEPT_TELEPORTATION, name = "minecraft:accept_teleportation", state = Play, flow = Serverbound)]
pub struct AcceptTeleportation {
    #[varint]
    pub id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub y_rot: f32,
    pub x_rot: f32,
}

// port: net.minecraft.network.chat.LastSeenMessages$Update h=373ba7d7
/// `acknowledged` is a fixed 20-bit set (3 bytes).
#[derive(Debug, Clone, PartialEq)]
pub struct LastSeenUpdate {
    pub offset: i32,
    pub acknowledged: BitSet,
    pub checksum: i8,
}

/// `LastSeenMessages.LAST_SEEN_MESSAGES_MAX_LENGTH`.
const LAST_SEEN_MAX: usize = 20;

impl Encode for LastSeenUpdate {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        crate::codec::write_varint(w, self.offset);
        self.acknowledged.encode_fixed(w, LAST_SEEN_MAX)?;
        self.checksum.encode(w)?;
        Ok(())
    }
}

impl Decode for LastSeenUpdate {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(Self {
            offset: crate::codec::read_varint(r)?,
            acknowledged: BitSet::decode_fixed(r, LAST_SEEN_MAX)?,
            checksum: i8::decode(r)?,
        })
    }
}

// port: net.minecraft.network.protocol.game.ServerboundChatPacket h=a89a479d
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CHAT, name = "minecraft:chat", state = Play, flow = Serverbound)]
pub struct Chat {
    #[max_len = 256]
    pub message: String,
    pub time_stamp: i64,
    pub salt: i64,
    pub signature: Option<[u8; 256]>,
    pub last_seen: LastSeenUpdate,
}

// port: net.minecraft.network.protocol.game.ServerboundChatAckPacket h=88a6e9ec
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CHAT_ACK, name = "minecraft:chat_ack", state = Play, flow = Serverbound)]
pub struct ChatAck {
    #[varint]
    pub offset: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundChatCommandPacket h=35e01db1
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CHAT_COMMAND, name = "minecraft:chat_command", state = Play, flow = Serverbound)]
pub struct ChatCommand {
    pub command: String,
}

// port: net.minecraft.commands.arguments.ArgumentSignatures$Entry h=b7dc561f
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct ArgumentSignature {
    #[max_len = 16]
    pub name: String,
    pub signature: [u8; 256],
}

// port: net.minecraft.network.protocol.game.ServerboundChatCommandSignedPacket h=b5c4c05f
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CHAT_COMMAND_SIGNED, name = "minecraft:chat_command_signed", state = Play, flow = Serverbound)]
pub struct ChatCommandSigned {
    pub command: String,
    pub time_stamp: i64,
    pub salt: i64,
    #[max_len = 8]
    pub argument_signatures: Vec<ArgumentSignature>,
    pub last_seen: LastSeenUpdate,
}

// port: net.minecraft.network.protocol.game.ServerboundChatSessionUpdatePacket h=4d6b6562
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CHAT_SESSION_UPDATE, name = "minecraft:chat_session_update", state = Play, flow = Serverbound)]
pub struct ChatSessionUpdate {
    pub session: ChatSessionData,
}

// port: net.minecraft.network.protocol.game.ServerboundChunkBatchReceivedPacket h=846302d7
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CHUNK_BATCH_RECEIVED, name = "minecraft:chunk_batch_received", state = Play, flow = Serverbound)]
pub struct ChunkBatchReceived {
    pub desired_chunks_per_tick: f32,
}

// port: net.minecraft.network.protocol.game.ServerboundClientTickEndPacket h=a3adb0d0
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CLIENT_TICK_END, name = "minecraft:client_tick_end", state = Play, flow = Serverbound)]
pub struct ClientTickEnd;

// port: net.minecraft.network.protocol.game.ServerboundConfigurationAcknowledgedPacket h=1232e1a6
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CONFIGURATION_ACKNOWLEDGED, name = "minecraft:configuration_acknowledged", state = Play, flow = Serverbound, terminal)]
pub struct ConfigurationAcknowledged;

// port: net.minecraft.network.protocol.game.ServerboundPlayerLoadedPacket h=d41592fd
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PLAYER_LOADED, name = "minecraft:player_loaded", state = Play, flow = Serverbound)]
pub struct PlayerLoaded;

// port: net.minecraft.network.protocol.game.ServerboundPunchPacket h=10944a12
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PUNCH, name = "minecraft:punch", state = Play, flow = Serverbound)]
pub struct Punch;

/// `ServerboundMovePlayerPacket` flags byte: bit 0 on ground, bit 1 horizontal collision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MoveFlags {
    pub on_ground: bool,
    pub horizontal_collision: bool,
}

impl Encode for MoveFlags {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        w.put_u8(u8::from(self.on_ground) | u8::from(self.horizontal_collision) << 1);
        Ok(())
    }
}

impl Decode for MoveFlags {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let f = u8::decode(r)?;
        Ok(Self {
            on_ground: f & 1 != 0,
            horizontal_collision: f & 2 != 0,
        })
    }
}

// port: net.minecraft.network.protocol.game.ServerboundMovePlayerPacket$Pos h=f5a78da0
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::MOVE_PLAYER_POS, name = "minecraft:move_player_pos", state = Play, flow = Serverbound)]
pub struct MovePlayerPos {
    pub pos: [f64; 3],
    pub flags: MoveFlags,
}

// port: net.minecraft.network.protocol.game.ServerboundMovePlayerPacket$PosRot h=d719a95f
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::MOVE_PLAYER_POS_ROT, name = "minecraft:move_player_pos_rot", state = Play, flow = Serverbound)]
pub struct MovePlayerPosRot {
    pub pos: [f64; 3],
    pub y_rot: f32,
    pub x_rot: f32,
    pub flags: MoveFlags,
}

// port: net.minecraft.network.protocol.game.ServerboundMovePlayerPacket$Rot h=5554f583
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::MOVE_PLAYER_ROT, name = "minecraft:move_player_rot", state = Play, flow = Serverbound)]
pub struct MovePlayerRot {
    pub y_rot: f32,
    pub x_rot: f32,
    pub flags: MoveFlags,
}

// port: net.minecraft.network.protocol.game.ServerboundMovePlayerPacket$StatusOnly h=63bd6d7a
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::MOVE_PLAYER_STATUS_ONLY, name = "minecraft:move_player_status_only", state = Play, flow = Serverbound)]
pub struct MovePlayerStatusOnly {
    pub flags: MoveFlags,
}

// port: net.minecraft.network.protocol.game.ServerboundPlayerAbilitiesPacket h=776e1d69
/// Only the flying bit (2) is read.
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PLAYER_ABILITIES, name = "minecraft:player_abilities", state = Play, flow = Serverbound)]
pub struct ServerboundPlayerAbilities {
    pub flying: bool,
}

impl Encode for ServerboundPlayerAbilities {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        w.put_u8(u8::from(self.flying) << 1);
        Ok(())
    }
}

impl Decode for ServerboundPlayerAbilities {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(Self {
            flying: u8::decode(r)? & 2 != 0,
        })
    }
}

// port: net.minecraft.network.protocol.game.ServerboundPlayerActionPacket$Action h=fcafe93c
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode)]
pub enum PlayerActionKind {
    StartDestroyBlock,
    ChangeDestroyDirection,
    AbortDestroyBlock,
    StopDestroyBlock,
    DropAllItems,
    DropItem,
    ReleaseUseItem,
    SwapItemWithOffhand,
    Stab,
}

// port: net.minecraft.network.protocol.game.ServerboundPlayerActionPacket h=66cb6caf
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PLAYER_ACTION, name = "minecraft:player_action", state = Play, flow = Serverbound)]
pub struct PlayerAction {
    pub action: PlayerActionKind,
    pub pos: BlockPos,
    /// `Direction` 3D data value.
    pub direction: u8,
    #[varint]
    pub sequence: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundPlayerCommandPacket$Action h=79f47230
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode)]
pub enum PlayerCommandAction {
    StopSleeping,
    StartSprinting,
    StopSprinting,
    StartRidingJump,
    StopRidingJump,
    OpenInventory,
    StartFallFlying,
}

// port: net.minecraft.network.protocol.game.ServerboundPlayerCommandPacket h=26d05524
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PLAYER_COMMAND, name = "minecraft:player_command", state = Play, flow = Serverbound)]
pub struct PlayerCommand {
    #[varint]
    pub id: i32,
    pub action: PlayerCommandAction,
    #[varint]
    pub data: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundPlayerInputPacket h=9fe74f4b
/// `Input` flags: forward, backward, left, right, jump, shift, sprint (bits 0..6).
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PLAYER_INPUT, name = "minecraft:player_input", state = Play, flow = Serverbound)]
pub struct PlayerInput {
    pub input: u8,
}

// port: net.minecraft.network.protocol.game.ServerboundSetCarriedItemPacket h=660e81b7
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_CARRIED_ITEM, name = "minecraft:set_carried_item", state = Play, flow = Serverbound)]
pub struct SetCarriedItem {
    pub slot: i16,
}
