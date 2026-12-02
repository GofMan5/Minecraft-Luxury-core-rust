//! Remaining Play Clientbound & Serverbound packets completing full 144 + 69 coverage (protocol 777).

use bytes::BytesMut;
use lux_core::chat::Component;
use lux_core::{BlockPos, ChunkPos, GameType, Identifier};
use lux_nbt::CompoundTag;
use uuid::Uuid;

use super::{Difficulty, InteractionHand};
use crate::EncodeError;
use crate::codec::nbt::Trusted;
use crate::codec::{Decode, DecodeError, Encode, read_varint, write_varint};
use crate::packets::Rest;

// ─── Clientbound (remaining 32 packets) ───────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::COOLDOWN, name = "minecraft:cooldown", state = Play, flow = Clientbound)]
pub struct Cooldown {
    pub cooldown_group: Identifier,
    #[varint]
    pub duration: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::DELETE_CHAT, name = "minecraft:delete_chat", state = Play, flow = Clientbound)]
pub struct DeleteChat {
    pub signature: Rest<512>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::LEVEL_PARTICLES, name = "minecraft:level_particles", state = Play, flow = Clientbound)]
pub struct LevelParticles {
    pub override_limiter: bool,
    pub always_show: bool,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub x_dist: f32,
    pub y_dist: f32,
    pub z_dist: f32,
    pub max_speed: f32,
    pub count: i32,
    pub particle_payload: Rest<16384>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CHUNKS_BIOMES, name = "minecraft:chunks_biomes", state = Play, flow = Clientbound)]
pub struct ChunksBiomes {
    pub data: Vec<(ChunkPos, bytes::Bytes)>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CUSTOM_CHAT_COMPLETIONS, name = "minecraft:custom_chat_completions", state = Play, flow = Clientbound)]
pub struct CustomChatCompletions {
    #[varint]
    pub action: i32,
    pub entries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::DEBUG_BLOCK_VALUE, name = "minecraft:debug/block_value", state = Play, flow = Clientbound)]
pub struct DebugBlockValue {
    pub pos: BlockPos,
    pub payload: Rest<65536>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::DEBUG_CHUNK_VALUE, name = "minecraft:debug/chunk_value", state = Play, flow = Clientbound)]
pub struct DebugChunkValue {
    pub pos: ChunkPos,
    pub payload: Rest<65536>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::DEBUG_ENTITY_VALUE, name = "minecraft:debug/entity_value", state = Play, flow = Clientbound)]
pub struct DebugEntityValue {
    #[varint]
    pub entity_id: i32,
    pub payload: Rest<65536>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::DEBUG_EVENT, name = "minecraft:debug/event", state = Play, flow = Clientbound)]
pub struct DebugEvent {
    pub payload: Rest<65536>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::DEBUG_SAMPLE, name = "minecraft:debug_sample", state = Play, flow = Clientbound)]
pub struct DebugSample {
    pub sample: Vec<i64>,
    #[varint]
    pub debug_sample_type: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::ADD_TRANSIENT_BLOCK, name = "minecraft:add_transient_block", state = Play, flow = Clientbound)]
pub struct AddTransientBlock {
    pub pos: BlockPos,
    #[varint]
    pub block_state: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::GAME_TEST_HIGHLIGHT_POS, name = "minecraft:game_test_highlight_pos", state = Play, flow = Clientbound)]
pub struct GameTestHighlightPos {
    pub absolute_pos: BlockPos,
    pub relative_pos: BlockPos,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::MOUNT_SCREEN_OPEN, name = "minecraft:mount_screen_open", state = Play, flow = Clientbound)]
pub struct MountScreenOpen {
    #[varint]
    pub container_id: i32,
    #[varint]
    pub inventory_columns: i32,
    pub entity_id: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::LOW_DISK_SPACE_WARNING, name = "minecraft:low_disk_space_warning", state = Play, flow = Clientbound)]
pub struct LowDiskSpaceWarning;

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::MOVE_MINECART_ALONG_TRACK, name = "minecraft:move_minecart_along_track", state = Play, flow = Clientbound)]
pub struct MoveMinecartAlongTrack {
    #[varint]
    pub entity_id: i32,
    pub steps_payload: Rest<65536>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::MOVE_VEHICLE, name = "minecraft:move_vehicle", state = Play, flow = Clientbound)]
pub struct ClientboundMoveVehicle {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub y_rot: f32,
    pub x_rot: f32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::OPEN_BOOK, name = "minecraft:open_book", state = Play, flow = Clientbound)]
pub struct OpenBook {
    pub hand: InteractionHand,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_COMBAT_END, name = "minecraft:player_combat_end", state = Play, flow = Clientbound)]
pub struct PlayerCombatEnd {
    #[varint]
    pub duration: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_COMBAT_ENTER, name = "minecraft:player_combat_enter", state = Play, flow = Clientbound)]
pub struct PlayerCombatEnter;

#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_LOOK_AT, name = "minecraft:player_look_at", state = Play, flow = Clientbound)]
pub struct PlayerLookAt {
    pub from_anchor: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub entity: Option<(i32, i32)>,
}

impl Encode for PlayerLookAt {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.from_anchor);
        self.x.encode(w)?;
        self.y.encode(w)?;
        self.z.encode(w)?;
        match self.entity {
            Some((eid, to_anchor)) => {
                true.encode(w)?;
                write_varint(w, eid);
                write_varint(w, to_anchor);
            }
            None => false.encode(w)?,
        }
        Ok(())
    }
}

impl Decode for PlayerLookAt {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let from_anchor = read_varint(r)?;
        let x = f64::decode(r)?;
        let y = f64::decode(r)?;
        let z = f64::decode(r)?;
        let entity = if bool::decode(r)? {
            Some((read_varint(r)?, read_varint(r)?))
        } else {
            None
        };
        Ok(Self {
            from_anchor,
            x,
            y,
            z,
            entity,
        })
    }
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_ROTATION, name = "minecraft:player_rotation", state = Play, flow = Clientbound)]
pub struct PlayerRotation {
    pub y_rot: f32,
    pub relative_y: bool,
    pub x_rot: f32,
    pub relative_x: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_BORDER_WARNING_DELAY, name = "minecraft:set_border_warning_delay", state = Play, flow = Clientbound)]
pub struct SetBorderWarningDelay {
    #[varint]
    pub warning_delay: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_BORDER_WARNING_DISTANCE, name = "minecraft:set_border_warning_distance", state = Play, flow = Clientbound)]
pub struct SetBorderWarningDistance {
    #[varint]
    pub warning_blocks: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_CAMERA, name = "minecraft:set_camera", state = Play, flow = Clientbound)]
pub struct SetCamera {
    #[varint]
    pub camera_id: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_CHUNK_CACHE_RADIUS, name = "minecraft:set_chunk_cache_radius", state = Play, flow = Clientbound)]
pub struct SetChunkCacheRadius {
    #[varint]
    pub radius: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_ENTITY_LINK, name = "minecraft:set_entity_link", state = Play, flow = Clientbound)]
pub struct SetEntityLink {
    pub source_id: i32,
    pub dest_id: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_PASSENGERS, name = "minecraft:set_passengers", state = Play, flow = Clientbound)]
pub struct SetPassengers {
    #[varint]
    pub vehicle: i32,
    pub passengers: Vec<crate::codec::VarInt>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_SIMULATION_DISTANCE, name = "minecraft:set_simulation_distance", state = Play, flow = Clientbound)]
pub struct SetSimulationDistance {
    #[varint]
    pub simulation_distance: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SOUND_ENTITY, name = "minecraft:sound_entity", state = Play, flow = Clientbound)]
pub struct SoundEntity {
    #[varint]
    pub sound_id: i32,
    #[varint]
    pub source: i32,
    #[varint]
    pub entity_id: i32,
    pub volume: f32,
    pub pitch: f32,
    pub seed: i64,
}

#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::STOP_SOUND, name = "minecraft:stop_sound", state = Play, flow = Clientbound)]
pub struct StopSound {
    pub source: Option<i32>,
    pub name: Option<Identifier>,
}

impl Encode for StopSound {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let flags = u8::from(self.source.is_some()) | (u8::from(self.name.is_some()) << 1);
        flags.encode(w)?;
        if let Some(s) = self.source {
            write_varint(w, s);
        }
        if let Some(n) = &self.name {
            n.encode(w)?;
        }
        Ok(())
    }
}

impl Decode for StopSound {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let flags = u8::decode(r)?;
        let source = if (flags & 1) != 0 {
            Some(read_varint(r)?)
        } else {
            None
        };
        let name = if (flags & 2) != 0 {
            Some(Identifier::decode(r)?)
        } else {
            None
        };
        Ok(Self { source, name })
    }
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::TAB_LIST, name = "minecraft:tab_list", state = Play, flow = Clientbound)]
pub struct TabList {
    pub header: Component,
    pub footer: Component,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::TAG_QUERY, name = "minecraft:tag_query", state = Play, flow = Clientbound)]
pub struct TagQuery {
    #[varint]
    pub transaction_id: i32,
    pub tag: Option<Trusted<CompoundTag>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode)]
pub struct Vec3iWire {
    #[varint]
    pub x: i32,
    #[varint]
    pub y: i32,
    #[varint]
    pub z: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::TEST_INSTANCE_BLOCK_STATUS, name = "minecraft:test_instance_block_status", state = Play, flow = Clientbound)]
pub struct TestInstanceBlockStatus {
    pub status: Component,
    pub size: Option<Vec3iWire>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PROJECTILE_POWER, name = "minecraft:projectile_power", state = Play, flow = Clientbound)]
pub struct ProjectilePower {
    #[varint]
    pub id: i32,
    pub acceleration_power: f64,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::WAYPOINT, name = "minecraft:waypoint", state = Play, flow = Clientbound)]
pub struct Waypoint {
    #[varint]
    pub operation: i32,
    pub payload: Rest<65536>,
}

// ─── Serverbound (remaining 22 packets) ───────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::BLOCK_ENTITY_TAG_QUERY, name = "minecraft:block_entity_tag_query", state = Play, flow = Serverbound)]
pub struct BlockEntityTagQuery {
    #[varint]
    pub transaction_id: i32,
    pub pos: BlockPos,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::BUNDLE_ITEM_SELECTED, name = "minecraft:bundle_item_selected", state = Play, flow = Serverbound)]
pub struct BundleItemSelected {
    #[varint]
    pub slot_id: i32,
    #[varint]
    pub selected_item_index: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CHANGE_DIFFICULTY, name = "minecraft:change_difficulty", state = Play, flow = Serverbound)]
pub struct ServerboundChangeDifficulty {
    pub difficulty: Difficulty,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CHANGE_GAME_MODE, name = "minecraft:change_game_mode", state = Play, flow = Serverbound)]
pub struct ChangeGameMode {
    pub mode: GameType,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::CONTAINER_SLOT_STATE_CHANGED, name = "minecraft:container_slot_state_changed", state = Play, flow = Serverbound)]
pub struct ContainerSlotStateChanged {
    #[varint]
    pub slot_id: i32,
    #[varint]
    pub container_id: i32,
    pub new_state: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::DEBUG_SUBSCRIPTION_REQUEST, name = "minecraft:debug_subscription_request", state = Play, flow = Serverbound)]
pub struct DebugSubscriptionRequest {
    #[max_len = 256]
    pub subscriptions: Vec<crate::codec::VarInt>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::EDIT_BOOK, name = "minecraft:edit_book", state = Play, flow = Serverbound)]
pub struct EditBook {
    #[varint]
    pub slot: i32,
    #[max_len = 100]
    pub pages: Vec<String>,
    #[max_len = 32]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::ENTITY_TAG_QUERY, name = "minecraft:entity_tag_query", state = Play, flow = Serverbound)]
pub struct EntityTagQuery {
    #[varint]
    pub transaction_id: i32,
    #[varint]
    pub entity_id: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::JIGSAW_GENERATE, name = "minecraft:jigsaw_generate", state = Play, flow = Serverbound)]
pub struct JigsawGenerate {
    pub pos: BlockPos,
    #[varint]
    pub levels: i32,
    pub keep_jigsaws: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::LOCK_DIFFICULTY, name = "minecraft:lock_difficulty", state = Play, flow = Serverbound)]
pub struct LockDifficulty {
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::MOVE_VEHICLE, name = "minecraft:move_vehicle", state = Play, flow = Serverbound)]
pub struct ServerboundMoveVehicle {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub y_rot: f32,
    pub x_rot: f32,
    pub on_ground: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PADDLE_BOAT, name = "minecraft:paddle_boat", state = Play, flow = Serverbound)]
pub struct PaddleBoat {
    pub left: bool,
    pub right: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::PICK_ITEM_FROM_ENTITY, name = "minecraft:pick_item_from_entity", state = Play, flow = Serverbound)]
pub struct PickItemFromEntity {
    #[varint]
    pub id: i32,
    pub include_data: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_BEACON, name = "minecraft:set_beacon", state = Play, flow = Serverbound)]
pub struct SetBeacon {
    pub primary: Option<crate::codec::VarInt>,
    pub secondary: Option<crate::codec::VarInt>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_COMMAND_BLOCK, name = "minecraft:set_command_block", state = Play, flow = Serverbound)]
pub struct SetCommandBlock {
    pub pos: BlockPos,
    pub command: String,
    #[varint]
    pub mode: i32,
    pub flags: u8,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_COMMAND_MINECART, name = "minecraft:set_command_minecart", state = Play, flow = Serverbound)]
pub struct SetCommandMinecart {
    #[varint]
    pub entity: i32,
    pub command: String,
    pub track_output: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_JIGSAW_BLOCK, name = "minecraft:set_jigsaw_block", state = Play, flow = Serverbound)]
pub struct SetJigsawBlock {
    pub pos: BlockPos,
    pub name: Identifier,
    pub target: Identifier,
    pub pool: Identifier,
    pub final_state: String,
    pub joint: String,
    #[varint]
    pub selection_priority: i32,
    #[varint]
    pub placement_priority: i32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_STRUCTURE_BLOCK, name = "minecraft:set_structure_block", state = Play, flow = Serverbound)]
pub struct SetStructureBlock {
    pub pos: BlockPos,
    pub payload: Rest<4096>,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SET_TEST_BLOCK, name = "minecraft:set_test_block", state = Play, flow = Serverbound)]
pub struct SetTestBlock {
    pub pos: BlockPos,
    #[varint]
    pub mode: i32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::SPECTATOR_ACTION, name = "minecraft:spectator_action", state = Play, flow = Serverbound)]
pub struct SpectatorAction {
    pub spectate_entity_id: crate::codec::OptionalVarInt,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::TELEPORT_TO_ENTITY, name = "minecraft:teleport_to_entity", state = Play, flow = Serverbound)]
pub struct TeleportToEntity {
    pub uuid: Uuid,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::serverbound::TEST_INSTANCE_BLOCK_ACTION, name = "minecraft:test_instance_block_action", state = Play, flow = Serverbound)]
pub struct TestInstanceBlockAction {
    pub pos: BlockPos,
    #[varint]
    pub action: i32,
    pub payload: Rest<4096>,
}
