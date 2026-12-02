//! Serverbound play packets of M1 (docs/protocol/05).

use crate::EncodeError;
use bytes::{BufMut, BytesMut};
use lux_core::{BlockPos, ItemStack};

use super::{InteractionHand, SignTextSlot};
use crate::codec::{BitSet, Decode, DecodeError, Encode, LpVec3, read_string, write_string};
use crate::packets::id_enum;
use crate::types::{BlockHitResult, ChatSessionData, ContainerInput, HashedStack};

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

// ================================= M4 BLOCK & CONTAINER SERVERBOUND =================================

// port: net.minecraft.network.protocol.game.ServerboundUseItemOnPacket h=4fe8c241
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::USE_ITEM_ON, name = "minecraft:use_item_on", state = Play, flow = Serverbound)]
pub struct UseItemOn {
    pub hand: InteractionHand,
    pub hit_result: BlockHitResult,
    #[varint]
    pub sequence: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundUseItemPacket h=61515e54
#[derive(Debug, Clone, Copy, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::USE_ITEM, name = "minecraft:use_item", state = Play, flow = Serverbound)]
pub struct UseItem {
    pub hand: InteractionHand,
    #[varint]
    pub sequence: i32,
    pub y_rot: f32,
    pub x_rot: f32,
}

// port: net.minecraft.network.protocol.game.ServerboundContainerClickPacket h=b608e755
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CONTAINER_CLICK, name = "minecraft:container_click", state = Play, flow = Serverbound)]
pub struct ContainerClick {
    #[varint]
    pub container_id: i32,
    #[varint]
    pub state_id: i32,
    pub slot_num: i16,
    pub button_num: i8,
    pub container_input: ContainerInput,
    #[max_len = 128]
    pub changed_slots: Vec<(i16, HashedStack)>,
    pub carried_item: HashedStack,
}

// port: net.minecraft.network.protocol.game.ServerboundContainerButtonClickPacket h=0ef132b1
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CONTAINER_BUTTON_CLICK, name = "minecraft:container_button_click", state = Play, flow = Serverbound)]
pub struct ContainerButtonClick {
    #[varint]
    pub container_id: i32,
    #[varint]
    pub button_id: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundContainerClosePacket h=54e83ffa
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CONTAINER_CLOSE, name = "minecraft:container_close", state = Play, flow = Serverbound)]
pub struct ServerboundContainerClose {
    #[varint]
    pub container_id: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundSetCreativeModeSlotPacket h=f56ae46c
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_CREATIVE_MODE_SLOT, name = "minecraft:set_creative_mode_slot", state = Play, flow = Serverbound)]
pub struct SetCreativeModeSlot {
    pub slot_num: i16,
    pub item_stack: ItemStack,
}

// port: net.minecraft.network.protocol.game.ServerboundPickItemFromBlockPacket h=fa1859ea
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PICK_ITEM_FROM_BLOCK, name = "minecraft:pick_item_from_block", state = Play, flow = Serverbound)]
pub struct PickItemFromBlock {
    pub pos: BlockPos,
    pub include_data: bool,
}

// port: net.minecraft.network.protocol.game.ServerboundSignUpdatePacket h=138b1c93
#[derive(Debug, Clone, PartialEq, Eq, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SIGN_UPDATE, name = "minecraft:sign_update", state = Play, flow = Serverbound)]
pub struct SignUpdate {
    pub pos: BlockPos,
    pub lines: [String; 4],
    pub slot: SignTextSlot,
}

impl Encode for SignUpdate {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.pos.encode(w)?;
        for line in &self.lines {
            write_string(w, line, 384)?;
        }
        self.slot.encode(w)
    }
}

impl Decode for SignUpdate {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let pos = BlockPos::decode(r)?;
        let lines = [
            read_string(r, 384)?,
            read_string(r, 384)?,
            read_string(r, 384)?,
            read_string(r, 384)?,
        ];
        let slot = SignTextSlot::decode(r)?;
        Ok(Self { pos, lines, slot })
    }
}

// ================================= M5 COMBAT & RESPAWN SERVERBOUND =================================

// port: net.minecraft.network.protocol.game.ServerboundAttackPacket h=73529bef
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::ATTACK, name = "minecraft:attack", state = Play, flow = Serverbound)]
pub struct Attack {
    #[varint]
    pub entity_id: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundInteractPacket h=dcd1ce04
#[derive(Debug, Clone, Copy, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::INTERACT, name = "minecraft:interact", state = Play, flow = Serverbound)]
pub struct Interact {
    #[varint]
    pub entity_id: i32,
    pub hand: InteractionHand,
    pub location: LpVec3,
    pub using_secondary_action: bool,
}

// port: net.minecraft.network.protocol.game.ServerboundClientCommandPacket$Action h=15a6fc8d
id_enum! { pub enum ClientCommandAction(zero) { PerformRespawn, RequestStats, RequestGameruleValues } }

// port: net.minecraft.network.protocol.game.ServerboundClientCommandPacket h=5c9b4dad
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CLIENT_COMMAND, name = "minecraft:client_command", state = Play, flow = Serverbound)]
pub struct ClientCommand {
    pub action: ClientCommandAction,
}

// ================================= M7 COMMANDS & GAMERULES SERVERBOUND =================================

// port: net.minecraft.network.protocol.game.ServerboundCommandSuggestionPacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::COMMAND_SUGGESTION, name = "minecraft:command_suggestion", state = Play, flow = Serverbound)]
pub struct CommandSuggestion {
    #[varint]
    pub id: i32,
    #[max_len = 32500]
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode)]
pub struct GameRuleEntry {
    pub key: lux_core::Identifier,
    pub value: String,
}

// port: net.minecraft.network.protocol.game.ServerboundSetGameRulePacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_GAME_RULE, name = "minecraft:set_game_rule", state = Play, flow = Serverbound)]
pub struct SetGameRule {
    #[max_len = 256]
    pub entries: Vec<GameRuleEntry>,
}

// ================================= M8 SURVIVAL SERVERBOUND =================================

// port: net.minecraft.network.protocol.game.ServerboundSelectTradePacket
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SELECT_TRADE, name = "minecraft:select_trade", state = Play, flow = Serverbound)]
pub struct SelectTrade {
    #[varint]
    pub item: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundPlaceRecipePacket
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PLACE_RECIPE, name = "minecraft:place_recipe", state = Play, flow = Serverbound)]
pub struct PlaceRecipe {
    #[varint]
    pub container_id: i32,
    #[varint]
    pub recipe: i32,
    pub use_max_items: bool,
}

// port: net.minecraft.network.protocol.game.ServerboundRecipeBookChangeSettingsPacket
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::RECIPE_BOOK_CHANGE_SETTINGS, name = "minecraft:recipe_book_change_settings", state = Play, flow = Serverbound)]
pub struct RecipeBookChangeSettings {
    #[varint]
    pub book_type: i32,
    pub is_open: bool,
    pub is_filtering: bool,
}

// port: net.minecraft.network.protocol.game.ServerboundRecipeBookSeenRecipePacket
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::RECIPE_BOOK_SEEN_RECIPE, name = "minecraft:recipe_book_seen_recipe", state = Play, flow = Serverbound)]
pub struct RecipeBookSeenRecipe {
    #[varint]
    pub recipe: i32,
}

// port: net.minecraft.network.protocol.game.ServerboundRenameItemPacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::RENAME_ITEM, name = "minecraft:rename_item", state = Play, flow = Serverbound)]
pub struct RenameItem {
    pub name: String,
}

// port: net.minecraft.network.protocol.game.ServerboundSeenAdvancementsPacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SEEN_ADVANCEMENTS, name = "minecraft:seen_advancements", state = Play, flow = Serverbound)]
pub struct SeenAdvancements {
    pub action: i32,
    pub tab: Option<lux_core::Identifier>,
}

impl Encode for SeenAdvancements {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        crate::codec::write_varint(w, self.action);
        if self.action == 0
            && let Some(tab) = &self.tab
        {
            tab.encode(w)?;
        }
        Ok(())
    }
}

impl Decode for SeenAdvancements {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let action = crate::codec::read_varint(r)?;
        let tab = if action == 0 {
            Some(lux_core::Identifier::decode(r)?)
        } else {
            None
        };
        Ok(Self { action, tab })
    }
}
