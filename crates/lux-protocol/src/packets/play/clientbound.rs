//! Clientbound play packets of M1 (docs/protocol/05).

use crate::EncodeError;
use bytes::{BufMut, Bytes, BytesMut};
use lux_core::chat::Component;
use lux_core::{
    BlockPos, ChunkPos, GameProfile, GameType, Identifier, ItemStack, PropertyMap, SectionPos,
};
use lux_data::entity_data::serializers as ser;
use lux_nbt::{CompoundTag, Tag};
use uuid::Uuid;

use super::{Difficulty, GlobalPos, Holder, InteractionHand};
use crate::codec::nbt::Trusted;
use crate::codec::{
    Angle, BitSet, Decode, DecodeError, DecodeLimited, Encode, EncodeLimited, LpVec3,
    OptionalVarInt, VarInt, VarLong, read_varint, write_varint,
};
use crate::packets::id_enum;
use crate::types::{ChunkData, CommandNode, LightData, Particle, PlayerInfoUpdate};

// port: net.minecraft.network.protocol.game.CommonPlayerSpawnInfo h=2e1f57b9
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct CommonPlayerSpawnInfo {
    /// `minecraft:dimension_type` registry id.
    #[varint]
    pub dimension_type: i32,
    pub dimension: Identifier,
    pub seed: i64,
    pub game_type: GameType,
    pub previous_game_type: OptionalVarInt,
    pub is_debug: bool,
    pub is_flat: bool,
    pub last_death_location: Option<GlobalPos>,
    #[varint]
    pub portal_cooldown: i32,
    #[varint]
    pub sea_level: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundLoginPacket h=55a19d05
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::LOGIN, name = "minecraft:login", state = Play, flow = Clientbound)]
pub struct Login {
    pub player_id: i32,
    pub hardcore: bool,
    pub levels: Vec<Identifier>,
    #[varint]
    pub max_players: i32,
    #[varint]
    pub chunk_radius: i32,
    #[varint]
    pub simulation_distance: i32,
    pub reduced_debug_info: bool,
    pub show_death_screen: bool,
    pub do_limited_crafting: bool,
    pub spawn_info: CommonPlayerSpawnInfo,
    pub online_mode: bool,
    pub enforces_secure_chat: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundRespawnPacket h=4e0b4573
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::RESPAWN, name = "minecraft:respawn", state = Play, flow = Clientbound)]
pub struct Respawn {
    pub spawn_info: CommonPlayerSpawnInfo,
    /// Bit set: 1 = keep attributes, 2 = keep entity data.
    pub data_to_keep: i8,
}

// port: net.minecraft.network.protocol.game.ClientboundChangeDifficultyPacket h=2b47434b
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CHANGE_DIFFICULTY, name = "minecraft:change_difficulty", state = Play, flow = Clientbound)]
pub struct ChangeDifficulty {
    pub difficulty: Difficulty,
    pub locked: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundPlayerAbilitiesPacket h=8308fa03
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_ABILITIES, name = "minecraft:player_abilities", state = Play, flow = Clientbound)]
pub struct ClientboundPlayerAbilities {
    pub invulnerable: bool,
    pub flying: bool,
    pub can_fly: bool,
    pub instabuild: bool,
    pub flying_speed: f32,
    pub walking_speed: f32,
}

impl Encode for ClientboundPlayerAbilities {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let bits = [
            self.invulnerable,
            self.flying,
            self.can_fly,
            self.instabuild,
        ];
        let flags = bits
            .iter()
            .enumerate()
            .fold(0u8, |f, (i, &b)| f | u8::from(b) << i);
        w.put_u8(flags);
        self.flying_speed.encode(w)?;
        self.walking_speed.encode(w)?;
        Ok(())
    }
}

impl Decode for ClientboundPlayerAbilities {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let f = u8::decode(r)?;
        Ok(Self {
            invulnerable: f & 1 != 0,
            flying: f & 2 != 0,
            can_fly: f & 4 != 0,
            instabuild: f & 8 != 0,
            flying_speed: f32::decode(r)?,
            walking_speed: f32::decode(r)?,
        })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundSetHeldSlotPacket h=e4eafea5
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_HELD_SLOT, name = "minecraft:set_held_slot", state = Play, flow = Clientbound)]
pub struct SetHeldSlot {
    #[varint]
    pub slot: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundContainerSetContentPacket h=48f49211
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CONTAINER_SET_CONTENT, name = "minecraft:container_set_content", state = Play, flow = Clientbound)]
pub struct ContainerSetContent {
    pub container_id: i32,
    pub state_id: i32,
    pub items: Vec<ItemStack>,
    pub carried_item: ItemStack,
}

impl Encode for ContainerSetContent {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.container_id);
        write_varint(w, self.state_id);
        crate::codec::write_count(w, self.items.len(), i32::MAX as usize)?;
        self.items.iter().try_for_each(|i| i.encode(w))?;
        self.carried_item.encode(w)
    }
}

impl Decode for ContainerSetContent {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let container_id = read_varint(r)?;
        let state_id = read_varint(r)?;
        // `OPTIONAL_LIST_STREAM_CODEC` has no upper limit; a negative count fails like vanilla's
        // `NonNullList` allocation.
        let n = usize::try_from(read_varint(r)?)
            .map_err(|_| DecodeError::Invalid("initialArraySize cannot be negative"))?;
        let mut items = Vec::with_capacity(n.min(crate::codec::PREALLOC_CAP).min(r.len()));
        for _ in 0..n {
            items.push(ItemStack::decode(r)?);
        }
        Ok(Self {
            container_id,
            state_id,
            items,
            carried_item: ItemStack::decode(r)?,
        })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundContainerSetSlotPacket h=7827f4a9
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CONTAINER_SET_SLOT, name = "minecraft:container_set_slot", state = Play, flow = Clientbound)]
pub struct ContainerSetSlot {
    #[varint]
    pub container_id: i32,
    #[varint]
    pub state_id: i32,
    pub slot: i16,
    pub item_stack: ItemStack,
}

// port: net.minecraft.world.entity.EquipmentSlot h=ab5cf15a
/// In declaration order; [`SetEquipment`] sends the ordinal, not `EquipmentSlot.STREAM_CODEC`'s id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquipmentSlot {
    MainHand,
    OffHand,
    Feet,
    Legs,
    Chest,
    Head,
    Body,
    Saddle,
}

impl EquipmentSlot {
    pub const VALUES: [Self; 8] = [
        Self::MainHand,
        Self::OffHand,
        Self::Feet,
        Self::Legs,
        Self::Chest,
        Self::Head,
        Self::Body,
        Self::Saddle,
    ];
}

// port: net.minecraft.network.protocol.game.ClientboundSetEquipmentPacket h=84e92a44
/// Each slot byte has bit 7 set while another entry follows.
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_EQUIPMENT, name = "minecraft:set_equipment", state = Play, flow = Clientbound)]
pub struct SetEquipment {
    pub entity: i32,
    pub slots: Vec<(EquipmentSlot, ItemStack)>,
}

const CONTINUE_MASK: i8 = -128;

impl Encode for SetEquipment {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.entity);
        for (i, (slot, item)) in self.slots.iter().enumerate() {
            let more = i != self.slots.len() - 1;
            let b = *slot as i8 | if more { CONTINUE_MASK } else { 0 };
            b.encode(w)?;
            item.encode(w)?;
        }
        Ok(())
    }
}

impl Decode for SetEquipment {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let entity = read_varint(r)?;
        let mut slots = Vec::new();
        loop {
            let b = i8::decode(r)?;
            let slot = *EquipmentSlot::VALUES
                .get((b & 127) as usize)
                .ok_or(DecodeError::Invalid("Index out of bounds"))?;
            slots.push((slot, ItemStack::decode(r)?));
            if b & CONTINUE_MASK == 0 {
                break;
            }
        }
        Ok(Self { entity, slots })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundUpdateRecipesPacket h=b214ced9
/// Always empty.
// deviation: recipe property sets and stonecutter recipes are not modeled; both lists must be
// empty on decode and are written empty.
#[derive(Debug, Clone, PartialEq, Default, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::UPDATE_RECIPES, name = "minecraft:update_recipes", state = Play, flow = Clientbound)]
pub struct UpdateRecipes;

impl Encode for UpdateRecipes {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        w.put_slice(&[0, 0]);
        Ok(())
    }
}

impl Decode for UpdateRecipes {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        if read_varint(r)? != 0 || read_varint(r)? != 0 {
            return Err(DecodeError::Invalid("Recipe data is not supported"));
        }
        Ok(Self)
    }
}

// port: net.minecraft.network.protocol.game.ClientboundEntityEventPacket h=365043a6
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::ENTITY_EVENT, name = "minecraft:entity_event", state = Play, flow = Clientbound)]
pub struct EntityEvent {
    pub entity_id: i32,
    pub event_id: i8,
}

// port: net.minecraft.network.protocol.game.ClientboundGameEventPacket h=485e1c42
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::GAME_EVENT, name = "minecraft:game_event", state = Play, flow = Clientbound)]
pub struct GameEvent {
    pub event: u8,
    pub param: f32,
}

// port: net.minecraft.network.protocol.game.ClientboundTickingStatePacket h=59730b46
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::TICKING_STATE, name = "minecraft:ticking_state", state = Play, flow = Clientbound)]
pub struct TickingState {
    pub tick_rate: f32,
    pub is_frozen: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundTickingStepPacket h=45ae5abc
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::TICKING_STEP, name = "minecraft:ticking_step", state = Play, flow = Clientbound)]
pub struct TickingStep {
    #[varint]
    pub tick_steps: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundSetChunkCacheCenterPacket h=d81a5c85
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_CHUNK_CACHE_CENTER, name = "minecraft:set_chunk_cache_center", state = Play, flow = Clientbound)]
pub struct SetChunkCacheCenter {
    #[varint]
    pub x: i32,
    #[varint]
    pub z: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundSystemChatPacket h=866c319d
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SYSTEM_CHAT, name = "minecraft:system_chat", state = Play, flow = Clientbound, skippable)]
pub struct SystemChat {
    pub content: Component,
    pub overlay: bool,
}

/// `PositionMoveRotation` + `Relative` set (packed int).
// port: net.minecraft.world.entity.PositionMoveRotation h=a2aa70c2
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct PositionMoveRotation {
    pub position: [f64; 3],
    pub delta_movement: [f64; 3],
    pub y_rot: f32,
    pub x_rot: f32,
}

// port: net.minecraft.network.protocol.game.ClientboundPlayerPositionPacket h=d83b9d7f
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_POSITION, name = "minecraft:player_position", state = Play, flow = Clientbound)]
pub struct PlayerPosition {
    #[varint]
    pub id: i32,
    pub change: PositionMoveRotation,
    /// `Relative.pack` bit set.
    pub relatives: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundTeleportEntityPacket h=e23f4b5c
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::TELEPORT_ENTITY, name = "minecraft:teleport_entity", state = Play, flow = Clientbound)]
pub struct TeleportEntity {
    #[varint]
    pub id: i32,
    pub change: PositionMoveRotation,
    pub relatives: i32,
    pub on_ground: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundSetDefaultSpawnPositionPacket h=3315ab97
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_DEFAULT_SPAWN_POSITION, name = "minecraft:set_default_spawn_position", state = Play, flow = Clientbound)]
pub struct SetDefaultSpawnPosition {
    pub pos: GlobalPos,
    pub yaw: f32,
    pub pitch: f32,
}

// port: net.minecraft.network.protocol.game.ClientboundInitializeBorderPacket h=54531cae
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::INITIALIZE_BORDER, name = "minecraft:initialize_border", state = Play, flow = Clientbound)]
pub struct InitializeBorder {
    pub new_center_x: f64,
    pub new_center_z: f64,
    pub old_size: f64,
    pub new_size: f64,
    #[varlong]
    pub lerp_time: i64,
    #[varint]
    pub new_absolute_max_size: i32,
    #[varint]
    pub warning_blocks: i32,
    #[varint]
    pub warning_time: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundSetBorderCenterPacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_BORDER_CENTER, name = "minecraft:set_border_center", state = Play, flow = Clientbound)]
pub struct SetBorderCenter {
    pub new_center_x: f64,
    pub new_center_z: f64,
}

// port: net.minecraft.network.protocol.game.ClientboundSetBorderLerpSizePacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_BORDER_LERP_SIZE, name = "minecraft:set_border_lerp_size", state = Play, flow = Clientbound)]
pub struct SetBorderLerpSize {
    pub old_size: f64,
    pub new_size: f64,
    #[varlong]
    pub lerp_time: i64,
}

// port: net.minecraft.network.protocol.game.ClientboundSetBorderSizePacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_BORDER_SIZE, name = "minecraft:set_border_size", state = Play, flow = Clientbound)]
pub struct SetBorderSize {
    pub size: f64,
}

// port: net.minecraft.world.item.SwingAnimationType h=2166b007
id_enum! { pub enum SwingAnimationType(zero) { None, Whack, Stab } }

// port: net.minecraft.world.item.component.SwingAnimation h=c8935ce9
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode)]
pub struct SwingAnimation {
    pub kind: SwingAnimationType,
    #[varint]
    pub duration: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundSwingAnimationPacket h=61e95b52
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SWING_ANIMATION, name = "minecraft:swing_animation", state = Play, flow = Clientbound)]
pub struct SwingAnimationPacket {
    #[varint]
    pub entity_id: i32,
    pub hand: InteractionHand,
    pub animation: SwingAnimation,
}

// port: net.minecraft.network.protocol.game.ClientboundAnimatePacket h=5c6d72a8
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::ANIMATE, name = "minecraft:animate", state = Play, flow = Clientbound)]
pub struct Animate {
    #[varint]
    pub id: i32,
    pub action: u8,
}

// port: net.minecraft.network.protocol.game.ClientboundStartConfigurationPacket h=80d5a8fe
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::START_CONFIGURATION, name = "minecraft:start_configuration", state = Play, flow = Clientbound, terminal)]
pub struct StartConfiguration;

// port: net.minecraft.network.protocol.game.ClientboundBundleDelimiterPacket h=d001b30a
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::BUNDLE_DELIMITER, name = "minecraft:bundle_delimiter", state = Play, flow = Clientbound)]
pub struct BundleDelimiter;

// port: net.minecraft.network.protocol.game.ClientboundChunkBatchStartPacket h=1533b1fd
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CHUNK_BATCH_START, name = "minecraft:chunk_batch_start", state = Play, flow = Clientbound)]
pub struct ChunkBatchStart;

// port: net.minecraft.network.protocol.game.ClientboundChunkBatchFinishedPacket h=a6e6589c
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CHUNK_BATCH_FINISHED, name = "minecraft:chunk_batch_finished", state = Play, flow = Clientbound)]
pub struct ChunkBatchFinished {
    #[varint]
    pub batch_size: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundForgetLevelChunkPacket h=68e7c25f
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::FORGET_LEVEL_CHUNK, name = "minecraft:forget_level_chunk", state = Play, flow = Clientbound)]
pub struct ForgetLevelChunk {
    pub pos: ChunkPos,
}

// port: net.minecraft.network.protocol.game.ClientboundLightUpdatePacket h=33ae95db
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::LIGHT_UPDATE, name = "minecraft:light_update", state = Play, flow = Clientbound)]
pub struct LightUpdate {
    #[varint]
    pub x: i32,
    #[varint]
    pub z: i32,
    pub light: LightData,
}

// port: net.minecraft.network.protocol.game.ClientboundLevelChunkWithLightPacket h=11d2392a
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::LEVEL_CHUNK_WITH_LIGHT, name = "minecraft:level_chunk_with_light", state = Play, flow = Clientbound)]
pub struct LevelChunkWithLight {
    pub x: i32,
    pub z: i32,
    pub chunk: ChunkData,
    pub light: LightData,
}

// port: net.minecraft.network.chat.ChatTypeDecoration$Parameter h=fc8dd020
id_enum! { pub enum ChatParameter(zero) { Sender, Target, Content } }

// port: net.minecraft.network.chat.ChatTypeDecoration h=52c88299
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct ChatTypeDecoration {
    pub translation_key: String,
    pub parameters: Vec<ChatParameter>,
    /// `Style` in its NBT form.
    pub style: Trusted<Tag>,
}

// port: net.minecraft.network.chat.ChatType h=b6cef8fe
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct ChatType {
    pub chat: ChatTypeDecoration,
    pub narration: ChatTypeDecoration,
}

// port: net.minecraft.network.chat.ChatType$Bound h=63f38ef1
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct ChatTypeBound {
    /// `minecraft:chat_type` holder.
    pub chat_type: Holder<ChatType>,
    pub name: Component,
    pub target_name: Option<Component>,
}

// port: net.minecraft.network.protocol.game.ClientboundDisguisedChatPacket h=d69a4817
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::DISGUISED_CHAT, name = "minecraft:disguised_chat", state = Play, flow = Clientbound, skippable)]
pub struct DisguisedChat {
    pub message: Component,
    pub chat_type: ChatTypeBound,
}

// port: net.minecraft.network.chat.MessageSignature$Packed h=dde7c504
/// A signature by its id in the client's cache (`Id`), or in full.
#[derive(Debug, Clone, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "at most 20 per packet, mirrors the wire form"
)]
pub enum MessageSignaturePacked {
    Id(i32),
    Full([u8; 256]),
}

impl Encode for MessageSignaturePacked {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::Id(id) => write_varint(w, id.wrapping_add(1)),
            Self::Full(s) => {
                write_varint(w, 0);
                w.put_slice(&s[..]);
            }
        }
        Ok(())
    }
}

impl Decode for MessageSignaturePacked {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(match read_varint(r)?.wrapping_sub(1) {
            -1 => Self::Full(Decode::decode(r)?),
            id => Self::Id(id),
        })
    }
}

// port: net.minecraft.network.chat.FilterMask h=ff398a3b
#[derive(Debug, Clone, PartialEq)]
pub enum FilterMask {
    PassThrough,
    FullyFiltered,
    PartiallyFiltered(BitSet),
}

impl Encode for FilterMask {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::PassThrough => write_varint(w, 0),
            Self::FullyFiltered => write_varint(w, 1),
            Self::PartiallyFiltered(m) => {
                write_varint(w, 2);
                m.encode_bytes(w)?;
            }
        }
        Ok(())
    }
}

impl Decode for FilterMask {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        // `ByIdMap` ZERO: unknown type ids read as pass-through
        Ok(match read_varint(r)? {
            1 => Self::FullyFiltered,
            2 => Self::PartiallyFiltered(BitSet::decode_bytes(r)?),
            _ => Self::PassThrough,
        })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundPlayerChatPacket h=abbfa0c2
/// `SignedMessageBody.Packed` is inlined after `signature`.
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_CHAT, name = "minecraft:player_chat", state = Play, flow = Clientbound, skippable)]
pub struct PlayerChat {
    #[varint]
    pub global_index: i32,
    pub sender: Uuid,
    #[varint]
    pub index: i32,
    pub signature: Option<[u8; 256]>,
    #[max_len = 256]
    pub content: String,
    pub timestamp: i64,
    pub salt: i64,
    #[max_len = 20]
    pub last_seen: Vec<MessageSignaturePacked>,
    pub unsigned_content: Option<Component>,
    pub filter_mask: FilterMask,
    pub chat_type: ChatTypeBound,
}

// port: net.minecraft.network.protocol.game.ClientboundAddEntityPacket h=24ad0a31
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::ADD_ENTITY, name = "minecraft:add_entity", state = Play, flow = Clientbound)]
pub struct AddEntity {
    #[varint]
    pub id: i32,
    pub uuid: Uuid,
    /// `minecraft:entity_type` registry id.
    #[varint]
    pub entity_type: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub movement: LpVec3,
    pub x_rot: Angle,
    pub y_rot: Angle,
    pub y_head_rot: Angle,
    #[varint]
    pub data: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundRotateHeadPacket h=f815c63d
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::ROTATE_HEAD, name = "minecraft:rotate_head", state = Play, flow = Clientbound)]
pub struct RotateHead {
    #[varint]
    pub entity_id: i32,
    pub y_head_rot: Angle,
}

// port: net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket h=24cdb9f2
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::REMOVE_ENTITIES, name = "minecraft:remove_entities", state = Play, flow = Clientbound)]
pub struct RemoveEntities {
    pub entity_ids: Vec<VarInt>,
}

// port: net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket h=b0e33dcb
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_ENTITY_MOTION, name = "minecraft:set_entity_motion", state = Play, flow = Clientbound)]
pub struct SetEntityMotion {
    #[varint]
    pub id: i32,
    pub movement: LpVec3,
}

// port: net.minecraft.network.protocol.game.ClientboundServerDataPacket h=46855043
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SERVER_DATA, name = "minecraft:server_data", state = Play, flow = Clientbound)]
pub struct ServerData {
    pub motd: Component,
    pub icon_bytes: Option<Bytes>,
}

// port: net.minecraft.world.clock.ClockNetworkState h=036fefe8
#[derive(Debug, Clone, Copy, PartialEq, crate::Encode, crate::Decode)]
pub struct ClockNetworkState {
    #[varlong]
    pub total_ticks: i64,
    pub partial_tick: f32,
    pub rate: f32,
}

// port: net.minecraft.network.protocol.game.ClientboundSetTimePacket h=bea44c1d
/// `clocks`: `minecraft:world_clock` registry id → state.
// deviation: the map is an ordered list; duplicate keys are kept instead of the last one winning.
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_TIME, name = "minecraft:set_time", state = Play, flow = Clientbound)]
pub struct SetTime {
    pub game_time: i64,
    pub clocks: Vec<(VarInt, ClockNetworkState)>,
}

// port: net.minecraft.world.entity.ai.attributes.AttributeModifier$Operation h=5771b6ec
id_enum! { pub enum AttributeOperation(zero) { AddValue, AddMultipliedBase, AddMultipliedTotal } }

// port: net.minecraft.world.entity.ai.attributes.AttributeModifier h=bdb15d4e
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct AttributeModifier {
    pub id: Identifier,
    pub amount: f64,
    pub operation: AttributeOperation,
}

// port: net.minecraft.network.protocol.game.ClientboundUpdateAttributesPacket$AttributeSnapshot h=1ab9d51a
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct AttributeSnapshot {
    /// `minecraft:attribute` registry id.
    #[varint]
    pub attribute: i32,
    pub base: f64,
    pub modifiers: Vec<AttributeModifier>,
}

// port: net.minecraft.network.protocol.game.ClientboundUpdateAttributesPacket h=7f4c8550
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::UPDATE_ATTRIBUTES, name = "minecraft:update_attributes", state = Play, flow = Clientbound)]
pub struct UpdateAttributes {
    #[varint]
    pub entity_id: i32,
    #[max_len = 128]
    pub attributes: Vec<AttributeSnapshot>,
}

// port: net.minecraft.network.protocol.game.ClientboundCommandsPacket h=b2260349
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::COMMANDS, name = "minecraft:commands", state = Play, flow = Clientbound)]
pub struct Commands {
    pub entries: Vec<CommandNode>,
    #[varint]
    pub root_index: i32,
}

// port: net.minecraft.world.entity.PositionPath h=4878bc06
#[derive(Debug, Clone, PartialEq)]
pub enum PositionPath {
    Linear([f64; 3]),
    /// Positions with the ticks to reach each; never empty.
    Stepped(Vec<([f64; 3], VarInt)>),
}

impl Encode for PositionPath {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::Linear(p) => {
                write_varint(w, 0);
                p.encode(w)?;
            }
            Self::Stepped(s) => {
                write_varint(w, 1);
                s.encode(w)?;
            }
        }
        Ok(())
    }
}

impl Decode for PositionPath {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        // `ByIdMap` ZERO: unknown type ids read as linear
        Ok(match read_varint(r)? {
            1 => {
                let s: Vec<_> = Decode::decode(r)?;
                if s.is_empty() {
                    return Err(DecodeError::Invalid("Empty position path"));
                }
                Self::Stepped(s)
            }
            _ => Self::Linear(Decode::decode(r)?),
        })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket h=840854cd
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::ENTITY_POSITION_SYNC, name = "minecraft:entity_position_sync", state = Play, flow = Clientbound)]
pub struct EntityPositionSync {
    #[varint]
    pub id: i32,
    pub path: PositionPath,
    pub y_rot: f32,
    pub x_rot: f32,
    pub on_ground: bool,
}

/// One step of a [`VecDelta::Stepped`]: ticks to take and the delta in 1/4096 blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode)]
pub struct DeltaStep {
    #[varint]
    pub ticks: i32,
    pub xa: i16,
    pub ya: i16,
    pub za: i16,
}

// port: net.minecraft.network.protocol.game.VecDelta h=0b7f1d20
/// Its step count travels in the packet's properties VarInt, so it has no `Encode`/`Decode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VecDelta {
    Linear { xa: i16, ya: i16, za: i16 },
    Stepped(Vec<DeltaStep>),
}

impl VecDelta {
    fn step_count(&self) -> i32 {
        match self {
            Self::Linear { .. } => 0,
            Self::Stepped(s) => s.len() as i32,
        }
    }

    fn write(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::Linear { xa, ya, za } => [*xa, *ya, *za].encode(w),
            Self::Stepped(s) => s.iter().try_for_each(|s| s.encode(w)),
        }
    }

    fn read(r: &mut &[u8], steps: i32) -> Result<Self, DecodeError> {
        if steps <= 0 {
            let [xa, ya, za] = <[i16; 3]>::decode(r)?;
            return Ok(Self::Linear { xa, ya, za });
        }
        let n = steps as usize;
        if n > r.len() / 7 {
            return Err(DecodeError::TooLarge {
                what: "VecDelta",
                len: n,
            });
        }
        (0..n)
            .map(|_| DeltaStep::decode(r))
            .collect::<Result<_, _>>()
            .map(Self::Stepped)
    }
}

/// `ClientboundMoveEntityPacket` properties VarInt: on-ground bit, step count above it.
fn write_move_head(
    w: &mut BytesMut,
    id: i32,
    on_ground: bool,
    delta: &VecDelta,
) -> Result<(), EncodeError> {
    write_varint(w, id);
    write_varint(w, i32::from(on_ground) | delta.step_count() << 1);
    delta.write(w)?;
    Ok(())
}

fn read_move_head(r: &mut &[u8]) -> Result<(i32, bool, VecDelta), DecodeError> {
    let id = read_varint(r)?;
    let props = read_varint(r)?;
    let delta = VecDelta::read(r, (props as u32 >> 1) as i32)?;
    Ok((id, props & 1 != 0, delta))
}

// port: net.minecraft.network.protocol.game.ClientboundMoveEntityPacket$Pos h=b96e5b14
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::MOVE_ENTITY_POS, name = "minecraft:move_entity_pos", state = Play, flow = Clientbound)]
pub struct MoveEntityPos {
    pub entity_id: i32,
    pub delta: VecDelta,
    pub on_ground: bool,
}

impl Encode for MoveEntityPos {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_move_head(w, self.entity_id, self.on_ground, &self.delta)?;
        Ok(())
    }
}

impl Decode for MoveEntityPos {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let (entity_id, on_ground, delta) = read_move_head(r)?;
        Ok(Self {
            entity_id,
            delta,
            on_ground,
        })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundMoveEntityPacket$PosRot h=191e5e43
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::MOVE_ENTITY_POS_ROT, name = "minecraft:move_entity_pos_rot", state = Play, flow = Clientbound)]
pub struct MoveEntityPosRot {
    pub entity_id: i32,
    pub delta: VecDelta,
    pub y_rot: i8,
    pub x_rot: i8,
    pub on_ground: bool,
}

impl Encode for MoveEntityPosRot {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_move_head(w, self.entity_id, self.on_ground, &self.delta)?;
        self.y_rot.encode(w)?;
        self.x_rot.encode(w)?;
        Ok(())
    }
}

impl Decode for MoveEntityPosRot {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let (entity_id, on_ground, delta) = read_move_head(r)?;
        Ok(Self {
            entity_id,
            delta,
            y_rot: i8::decode(r)?,
            x_rot: i8::decode(r)?,
            on_ground,
        })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundMoveEntityPacket$Rot h=acf77340
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::MOVE_ENTITY_ROT, name = "minecraft:move_entity_rot", state = Play, flow = Clientbound)]
pub struct MoveEntityRot {
    #[varint]
    pub entity_id: i32,
    pub on_ground: bool,
    pub y_rot: i8,
    pub x_rot: i8,
}

/// Value of one synched entity data item; the serializer id travels in [`EntityDataEntry`].
#[derive(Debug, Clone, PartialEq)]
pub enum EntityDataValue {
    Byte(i8),
    /// `INT`, `DIRECTION`, registry/id-mapped values and `OPTIONAL_UNSIGNED_INT` (value + 1).
    VarInt(i32),
    Long(i64),
    Float(f32),
    String(String),
    Component(Component),
    OptionalComponent(Option<Component>),
    Boolean(bool),
    /// `ROTATIONS` and `VECTOR3`.
    Vec3([f32; 3]),
    Quaternion([f32; 4]),
    BlockPos(BlockPos),
    OptionalBlockPos(Option<BlockPos>),
    OptionalUuid(Option<Uuid>),
    OptionalGlobalPos(Option<GlobalPos>),
    Particle(Particle),
    Particles(Vec<Particle>),
    VillagerData(VillagerData),
    PaintingVariant(Box<Holder<PaintingVariant>>),
    ResolvableProfile(Box<ResolvableProfile>),
    /// `ITEM_STACK`: the optional codec, empty allowed.
    ItemStack(Box<ItemStack>),
}

// port: net.minecraft.world.entity.npc.villager.VillagerData h=bb906880
/// Decode clamps `level` to at least 1, like the vanilla constructor.
#[derive(Debug, Clone, PartialEq, crate::Encode)]
pub struct VillagerData {
    /// `minecraft:villager_type` registry id.
    #[varint]
    pub villager_type: i32,
    /// `minecraft:villager_profession` registry id.
    #[varint]
    pub profession: i32,
    #[varint]
    pub level: i32,
}

impl Decode for VillagerData {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(Self {
            villager_type: read_varint(r)?,
            profession: read_varint(r)?,
            level: read_varint(r)?.max(1),
        })
    }
}

// port: net.minecraft.world.entity.decoration.painting.PaintingVariant#DIRECT_STREAM_CODEC h=fb4978aa
/// Inline painting variant; a registry reference travels as [`Holder::Reference`].
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct PaintingVariant {
    #[varint]
    pub width: i32,
    #[varint]
    pub height: i32,
    pub asset_id: Identifier,
    pub title: Option<Component>,
    pub author: Option<Component>,
}

// port: net.minecraft.world.item.component.ResolvableProfile#STREAM_CODEC h=7b5b71a0
/// Vanilla normalises a decoded partial profile into `Static`/`Dynamic`, but both `unpack` back to
/// the same `Either`, so the wire form round-trips unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvableProfile {
    pub contents: ProfileContents,
    pub skin_patch: SkinPatch,
}

/// `Either<GameProfile, Partial>`: a boolean, `true` for the full profile.
#[derive(Debug, Clone, PartialEq)]
pub enum ProfileContents {
    Full(GameProfile),
    // port: net.minecraft.world.item.component.ResolvableProfile$Partial#STREAM_CODEC h=659d55ee
    Partial {
        name: Option<String>,
        id: Option<Uuid>,
        properties: PropertyMap,
    },
}

// port: net.minecraft.world.entity.player.PlayerSkin$Patch#STREAM_CODEC h=b726aefb
/// Texture ids (`ClientAsset.ResourceTexture` sends only the id); `model` is `true` for slim.
#[derive(Debug, Clone, PartialEq, Default, crate::Encode, crate::Decode)]
pub struct SkinPatch {
    pub body: Option<Identifier>,
    pub cape: Option<Identifier>,
    pub elytra: Option<Identifier>,
    pub slim_model: Option<bool>,
}

impl Encode for ResolvableProfile {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match &self.contents {
            ProfileContents::Full(p) => {
                true.encode(w)?;
                p.encode(w)?;
            }
            ProfileContents::Partial {
                name,
                id,
                properties,
            } => {
                false.encode(w)?;
                name.encode_limited(w, 16)?;
                id.encode(w)?;
                properties.encode(w)?;
            }
        }
        self.skin_patch.encode(w)
    }
}

impl Decode for ResolvableProfile {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let contents = if bool::decode(r)? {
            ProfileContents::Full(GameProfile::decode(r)?)
        } else {
            ProfileContents::Partial {
                name: Option::decode_limited(r, 16)?,
                id: Decode::decode(r)?,
                properties: Decode::decode(r)?,
            }
        };
        Ok(Self {
            contents,
            skin_patch: SkinPatch::decode(r)?,
        })
    }
}

// port: net.minecraft.network.syncher.SynchedEntityData$DataValue h=a927f68d
#[derive(Debug, Clone, PartialEq)]
pub struct EntityDataEntry {
    pub index: u8,
    /// `lux_data::entity_data::serializers` id.
    pub serializer: i32,
    pub value: EntityDataValue,
}

/// Serializers whose payload is a single VarInt.
fn is_varint_serializer(serializer: i32) -> bool {
    matches!(
        serializer,
        ser::INT
            | ser::DIRECTION
            | ser::BLOCK_STATE
            | ser::OPTIONAL_BLOCK_STATE
            | ser::OPTIONAL_UNSIGNED_INT
            | ser::POSE
            | 21..=32
            | 35..=38
            | ser::HUMANOID_ARM
            | ser::DYE_COLOR
    )
}

impl EntityDataValue {
    /// Whether this value is what `serializer` writes; vanilla's typed `DataValue` cannot mismatch.
    fn fits(&self, serializer: i32) -> bool {
        match self {
            Self::Byte(_) => serializer == ser::BYTE,
            Self::VarInt(_) => is_varint_serializer(serializer),
            Self::Long(_) => serializer == ser::LONG,
            Self::Float(_) => serializer == ser::FLOAT,
            Self::String(_) => serializer == ser::STRING,
            Self::Component(_) => serializer == ser::COMPONENT,
            Self::OptionalComponent(_) => serializer == ser::OPTIONAL_COMPONENT,
            Self::Boolean(_) => serializer == ser::BOOLEAN,
            Self::Vec3(_) => matches!(serializer, ser::ROTATIONS | ser::VECTOR3),
            Self::Quaternion(_) => serializer == ser::QUATERNION,
            Self::BlockPos(_) => serializer == ser::BLOCK_POS,
            Self::OptionalBlockPos(_) => serializer == ser::OPTIONAL_BLOCK_POS,
            Self::OptionalUuid(_) => serializer == ser::OPTIONAL_LIVING_ENTITY_REFERENCE,
            Self::OptionalGlobalPos(_) => serializer == ser::OPTIONAL_GLOBAL_POS,
            Self::Particle(_) => serializer == ser::PARTICLE,
            Self::Particles(_) => serializer == ser::PARTICLES,
            Self::VillagerData(_) => serializer == ser::VILLAGER_DATA,
            Self::PaintingVariant(_) => serializer == ser::PAINTING_VARIANT,
            Self::ResolvableProfile(_) => serializer == ser::RESOLVABLE_PROFILE,
            Self::ItemStack(_) => serializer == ser::ITEM_STACK,
        }
    }

    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::Byte(v) => v.encode(w)?,
            Self::VarInt(v) => write_varint(w, *v),
            Self::Long(v) => crate::codec::write_varlong(w, *v),
            Self::Float(v) => v.encode(w)?,
            Self::String(v) => v.encode(w)?,
            Self::Component(v) => v.encode(w)?,
            Self::OptionalComponent(v) => v.encode(w)?,
            Self::Boolean(v) => v.encode(w)?,
            Self::Vec3(v) => v.encode(w)?,
            Self::Quaternion(v) => v.encode(w)?,
            Self::BlockPos(v) => v.encode(w)?,
            Self::OptionalBlockPos(v) => v.encode(w)?,
            Self::OptionalUuid(v) => v.encode(w)?,
            Self::OptionalGlobalPos(v) => v.encode(w)?,
            Self::Particle(v) => v.encode(w)?,
            Self::Particles(v) => v.encode(w)?,
            Self::VillagerData(v) => v.encode(w)?,
            Self::PaintingVariant(v) => v.encode(w)?,
            Self::ResolvableProfile(v) => v.encode(w)?,
            Self::ItemStack(v) => v.encode(w)?,
        }
        Ok(())
    }

    /// Unknown ids fail like vanilla's `getSerializer` null check.
    fn decode(serializer: i32, r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(match serializer {
            ser::BYTE => Self::Byte(Decode::decode(r)?),
            ser::LONG => Self::Long(crate::codec::read_varlong(r)?),
            ser::FLOAT => Self::Float(Decode::decode(r)?),
            ser::STRING => Self::String(Decode::decode(r)?),
            ser::COMPONENT => Self::Component(Decode::decode(r)?),
            ser::OPTIONAL_COMPONENT => Self::OptionalComponent(Decode::decode(r)?),
            ser::BOOLEAN => Self::Boolean(Decode::decode(r)?),
            ser::ROTATIONS | ser::VECTOR3 => Self::Vec3(Decode::decode(r)?),
            ser::QUATERNION => Self::Quaternion(Decode::decode(r)?),
            ser::BLOCK_POS => Self::BlockPos(Decode::decode(r)?),
            ser::OPTIONAL_BLOCK_POS => Self::OptionalBlockPos(Decode::decode(r)?),
            ser::OPTIONAL_LIVING_ENTITY_REFERENCE => Self::OptionalUuid(Decode::decode(r)?),
            ser::OPTIONAL_GLOBAL_POS => Self::OptionalGlobalPos(Decode::decode(r)?),
            ser::PARTICLE => Self::Particle(Decode::decode(r)?),
            ser::PARTICLES => Self::Particles(Decode::decode(r)?),
            ser::VILLAGER_DATA => Self::VillagerData(Decode::decode(r)?),
            ser::PAINTING_VARIANT => Self::PaintingVariant(Box::new(Decode::decode(r)?)),
            ser::RESOLVABLE_PROFILE => Self::ResolvableProfile(Box::new(Decode::decode(r)?)),
            ser::ITEM_STACK => Self::ItemStack(Box::new(Decode::decode(r)?)),
            s if is_varint_serializer(s) => Self::VarInt(read_varint(r)?),
            _ => return Err(DecodeError::Invalid("Unsupported entity data serializer")),
        })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket h=80a793ff
/// Items end with index `0xFF`.
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_ENTITY_DATA, name = "minecraft:set_entity_data", state = Play, flow = Clientbound)]
pub struct SetEntityData {
    pub id: i32,
    pub items: Vec<EntityDataEntry>,
}

const EOF_MARKER: u8 = 0xFF;

impl Encode for SetEntityData {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.id);
        for e in &self.items {
            // vanilla's `EncoderException`s: the end marker as an index, a serializer the value
            // does not belong to
            if e.index == EOF_MARKER {
                return Err(EncodeError::Invalid(
                    "Data value id is too big (Max is 254)",
                ));
            }
            if !e.value.fits(e.serializer) {
                return Err(EncodeError::Invalid("Unknown serializer type"));
            }
            w.put_u8(e.index);
            write_varint(w, e.serializer);
            e.value.encode(w)?;
        }
        w.put_u8(EOF_MARKER);
        Ok(())
    }
}

impl Decode for SetEntityData {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let id = read_varint(r)?;
        let mut items = Vec::new();
        loop {
            let index = u8::decode(r)?;
            if index == EOF_MARKER {
                break;
            }
            let serializer = read_varint(r)?;
            let value = EntityDataValue::decode(serializer, r)?;
            items.push(EntityDataEntry {
                index,
                serializer,
                value,
            });
        }
        Ok(Self { id, items })
    }
}

impl crate::Packet for PlayerInfoUpdate {
    const ID: i32 = lux_data::packets::play::clientbound::PLAYER_INFO_UPDATE;
    const NAME: &'static str = "minecraft:player_info_update";
    const PROTOCOL: crate::ConnectionProtocol = crate::ConnectionProtocol::Play;
    const FLOW: crate::PacketFlow = crate::PacketFlow::Clientbound;
}

// port: net.minecraft.network.protocol.game.ClientboundPlayerInfoRemovePacket h=daf70a05
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_INFO_REMOVE, name = "minecraft:player_info_remove", state = Play, flow = Clientbound)]
pub struct PlayerInfoRemove {
    pub profile_ids: Vec<Uuid>,
}

// ================================= M4 BLOCK & CONTAINER PACKETS =================================

// port: net.minecraft.network.protocol.game.ClientboundBlockUpdatePacket h=f6f35a62
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::BLOCK_UPDATE, name = "minecraft:block_update", state = Play, flow = Clientbound)]
pub struct BlockUpdate {
    pub pos: BlockPos,
    #[varint]
    pub block_state: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundSectionBlocksUpdatePacket h=c937c386
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SECTION_BLOCKS_UPDATE, name = "minecraft:section_blocks_update", state = Play, flow = Clientbound)]
pub struct SectionBlocksUpdate {
    pub section_pos: SectionPos,
    /// `(block_state_id << 12) | section_relative_pos`.
    pub states: Vec<VarLong>,
}

// port: net.minecraft.network.protocol.game.ClientboundBlockChangedAckPacket h=4a50af1e
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::BLOCK_CHANGED_ACK, name = "minecraft:block_changed_ack", state = Play, flow = Clientbound)]
pub struct BlockChangedAck {
    #[varint]
    pub sequence: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundBlockDestructionPacket h=e865d09a
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::BLOCK_DESTRUCTION, name = "minecraft:block_destruction", state = Play, flow = Clientbound)]
pub struct BlockDestruction {
    #[varint]
    pub id: i32,
    pub pos: BlockPos,
    pub progress: u8,
}

// port: net.minecraft.network.protocol.game.ClientboundBlockEntityDataPacket h=bf7afbe2
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::BLOCK_ENTITY_DATA, name = "minecraft:block_entity_data", state = Play, flow = Clientbound)]
pub struct BlockEntityData {
    pub pos: BlockPos,
    /// `minecraft:block_entity_type` registry id.
    #[varint]
    pub block_entity_type: i32,
    pub tag: Trusted<CompoundTag>,
}

// port: net.minecraft.network.protocol.game.ClientboundOpenScreenPacket h=65eb4e6c
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::OPEN_SCREEN, name = "minecraft:open_screen", state = Play, flow = Clientbound)]
pub struct OpenScreen {
    #[varint]
    pub container_id: i32,
    /// `minecraft:menu` registry id.
    #[varint]
    pub menu_type: i32,
    pub title: Component,
}

// port: net.minecraft.network.protocol.game.ClientboundContainerSetDataPacket h=135be37e
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CONTAINER_SET_DATA, name = "minecraft:container_set_data", state = Play, flow = Clientbound)]
pub struct ContainerSetData {
    #[varint]
    pub container_id: i32,
    pub id: i16,
    pub value: i16,
}

// port: net.minecraft.network.protocol.game.ClientboundContainerClosePacket h=b79f9f93
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CONTAINER_CLOSE, name = "minecraft:container_close", state = Play, flow = Clientbound)]
pub struct ContainerClose {
    #[varint]
    pub container_id: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundSetCursorItemPacket h=1d7c4b4e
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_CURSOR_ITEM, name = "minecraft:set_cursor_item", state = Play, flow = Clientbound)]
pub struct SetCursorItem {
    pub contents: ItemStack,
}

// port: net.minecraft.network.protocol.game.ClientboundSetPlayerInventoryPacket h=f0bde7c7
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_PLAYER_INVENTORY, name = "minecraft:set_player_inventory", state = Play, flow = Clientbound)]
pub struct SetPlayerInventory {
    #[varint]
    pub slot: i32,
    pub contents: ItemStack,
}

// port: net.minecraft.world.level.block.entity.SignTextSlot h=8dad4aba
id_enum! { pub enum SignTextSlot(zero) { Back, Front } }

// port: net.minecraft.network.protocol.game.ClientboundOpenSignEditorPacket h=15200986
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::OPEN_SIGN_EDITOR, name = "minecraft:open_sign_editor", state = Play, flow = Clientbound)]
pub struct OpenSignEditor {
    pub pos: BlockPos,
    pub slot: SignTextSlot,
}

// port: net.minecraft.network.protocol.game.ClientboundLevelEventPacket h=f8200737
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::LEVEL_EVENT, name = "minecraft:level_event", state = Play, flow = Clientbound)]
pub struct LevelEvent {
    pub event_type: i32,
    pub pos: BlockPos,
    pub data: i32,
    pub global_event: bool,
}

// port: net.minecraft.sounds.SoundEvent h=51c8a3d6
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct SoundEventData {
    pub location: Identifier,
    pub fixed_range: Option<f32>,
}

// port: net.minecraft.sounds.SoundSource h=087b74e3
id_enum! {
    pub enum SoundSource(zero) {
        Master, Music, Records, Weather, Blocks, Hostile, Neutral, Players, Ambient, Voice, Ui,
    }
}

// port: net.minecraft.network.protocol.game.ClientboundSoundPacket h=5adc84de
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SOUND, name = "minecraft:sound", state = Play, flow = Clientbound)]
pub struct Sound {
    pub sound: Holder<SoundEventData>,
    pub source: SoundSource,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub volume: f32,
    pub pitch: f32,
    pub seed: i64,
}

// ================================= M5 ENTITY, COMBAT, EFFECTS, EXPLOSION PACKETS =================================

// port: net.minecraft.network.protocol.game.ClientboundHurtAnimationPacket h=1dc0e43b
#[derive(Debug, Clone, Copy, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::HURT_ANIMATION, name = "minecraft:hurt_animation", state = Play, flow = Clientbound)]
pub struct HurtAnimation {
    #[varint]
    pub id: i32,
    pub yaw: f32,
}

// port: net.minecraft.network.protocol.game.ClientboundDamageEventPacket h=56abafcc
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::DAMAGE_EVENT, name = "minecraft:damage_event", state = Play, flow = Clientbound)]
pub struct DamageEvent {
    #[varint]
    pub entity_id: i32,
    /// `minecraft:damage_type` registry id.
    #[varint]
    pub source_type: i32,
    pub source_cause_id: OptionalVarInt,
    pub source_direct_id: OptionalVarInt,
    pub source_position: Option<[f64; 3]>,
}

// port: net.minecraft.network.protocol.game.ClientboundSetHealthPacket h=75dd590e
#[derive(Debug, Clone, Copy, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_HEALTH, name = "minecraft:set_health", state = Play, flow = Clientbound)]
pub struct SetHealth {
    pub health: f32,
    #[varint]
    pub food: i32,
    pub saturation: f32,
}

// port: net.minecraft.network.protocol.game.ClientboundPlayerCombatKillPacket h=6aab663c
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLAYER_COMBAT_KILL, name = "minecraft:player_combat_kill", state = Play, flow = Clientbound, skippable)]
pub struct PlayerCombatKill {
    #[varint]
    pub player_id: i32,
    pub message: Component,
}

// port: net.minecraft.network.protocol.game.ClientboundSetExperiencePacket h=fd003312
#[derive(Debug, Clone, Copy, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_EXPERIENCE, name = "minecraft:set_experience", state = Play, flow = Clientbound)]
pub struct SetExperience {
    pub experience_progress: f32,
    #[varint]
    pub experience_level: i32,
    #[varint]
    pub total_experience: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundUpdateMobEffectPacket h=011ea65d
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::UPDATE_MOB_EFFECT, name = "minecraft:update_mob_effect", state = Play, flow = Clientbound)]
pub struct UpdateMobEffect {
    #[varint]
    pub entity_id: i32,
    /// `minecraft:mob_effect` registry id.
    #[varint]
    pub effect: i32,
    #[varint]
    pub amplifier: i32,
    #[varint]
    pub duration_ticks: i32,
    pub flags: i8,
}

// port: net.minecraft.network.protocol.game.ClientboundRemoveMobEffectPacket h=cbc70d16
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::REMOVE_MOB_EFFECT, name = "minecraft:remove_mob_effect", state = Play, flow = Clientbound)]
pub struct RemoveMobEffect {
    #[varint]
    pub entity_id: i32,
    /// `minecraft:mob_effect` registry id.
    #[varint]
    pub effect: i32,
}

// port: net.minecraft.core.particles.ExplosionParticleInfo h=cf09289b
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct ExplosionParticleInfo {
    pub particle: Particle,
    pub scaling: f32,
    pub speed: f32,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct WeightedExplosionParticle {
    pub value: ExplosionParticleInfo,
    #[varint]
    pub weight: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundExplodePacket h=f6d5e423
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::EXPLODE, name = "minecraft:explode", state = Play, flow = Clientbound)]
pub struct Explode {
    pub center: [f64; 3],
    pub radius: f32,
    pub block_count: i32,
    pub player_knockback: Option<[f64; 3]>,
    pub explosion_particle: Particle,
    pub explosion_sound: Holder<SoundEventData>,
    pub block_particles: Vec<WeightedExplosionParticle>,
    pub play_sound: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundTakeItemEntityPacket h=5349180f
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::TAKE_ITEM_ENTITY, name = "minecraft:take_item_entity", state = Play, flow = Clientbound)]
pub struct TakeItemEntity {
    #[varint]
    pub item_id: i32,
    #[varint]
    pub player_id: i32,
    #[varint]
    pub amount: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundBlockEventPacket
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::BLOCK_EVENT, name = "minecraft:block_event", state = Play, flow = Clientbound)]
pub struct BlockEvent {
    pub pos: BlockPos,
    pub b0: u8,
    pub b1: u8,
    #[varint]
    pub block: i32,
}

// ================================= M7 COMMANDS, SCOREBOARD, BOSSBAR, TITLES, GAMERULES =================================

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct SuggestionEntry {
    pub text: String,
    pub tooltip: Option<Component>,
}

// port: net.minecraft.network.protocol.game.ClientboundCommandSuggestionsPacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::COMMAND_SUGGESTIONS, name = "minecraft:command_suggestions", state = Play, flow = Clientbound)]
pub struct CommandSuggestions {
    #[varint]
    pub id: i32,
    #[varint]
    pub start: i32,
    #[varint]
    pub length: i32,
    pub suggestions: Vec<SuggestionEntry>,
}

// port: net.minecraft.network.chat.numbers.NumberFormatTypes
#[derive(Debug, Clone, PartialEq)]
pub enum NumberFormat {
    Blank,
    Styled(lux_core::chat::Style),
    Fixed(Component),
}

impl Encode for NumberFormat {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::Blank => write_varint(w, 0),
            Self::Styled(style) => {
                write_varint(w, 1);
                let tag = lux_core::chat::style_to_nbt(style)
                    .map_err(|_| EncodeError::Invalid("failed to encode style nbt"))?;
                Trusted(tag).encode(w)?;
            }
            Self::Fixed(comp) => {
                write_varint(w, 2);
                comp.encode(w)?;
            }
        }
        Ok(())
    }
}

impl Decode for NumberFormat {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        match read_varint(r)? {
            0 => Ok(Self::Blank),
            1 => {
                let tag = Trusted::<lux_nbt::Tag>::decode(r)?.0;
                let style = lux_core::chat::style_from_nbt(&tag)
                    .map_err(|_| DecodeError::Invalid("failed to decode style nbt"))?;
                Ok(Self::Styled(style))
            }
            2 => Ok(Self::Fixed(Component::decode(r)?)),
            _ => Err(DecodeError::Invalid("unknown number format id")),
        }
    }
}

id_enum! { pub enum ObjectiveRenderType(zero) { Integer, Hearts } }

// port: net.minecraft.network.protocol.game.ClientboundSetObjectivePacket
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_OBJECTIVE, name = "minecraft:set_objective", state = Play, flow = Clientbound)]
pub struct SetObjective {
    pub objective_name: String,
    pub method: i8,
    pub display_name: Component,
    pub render_type: ObjectiveRenderType,
    pub number_format: Option<NumberFormat>,
}

impl Encode for SetObjective {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.objective_name.encode(w)?;
        self.method.encode(w)?;
        if self.method == 0 || self.method == 2 {
            self.display_name.encode(w)?;
            self.render_type.encode(w)?;
            self.number_format.encode(w)?;
        }
        Ok(())
    }
}

impl Decode for SetObjective {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let objective_name = String::decode(r)?;
        let method = i8::decode(r)?;
        if method == 0 || method == 2 {
            let display_name = Component::decode(r)?;
            let render_type = ObjectiveRenderType::decode(r)?;
            let number_format = Option::<NumberFormat>::decode(r)?;
            Ok(Self {
                objective_name,
                method,
                display_name,
                render_type,
                number_format,
            })
        } else {
            Ok(Self {
                objective_name,
                method,
                display_name: Component::empty(),
                render_type: ObjectiveRenderType::Integer,
                number_format: None,
            })
        }
    }
}

// port: net.minecraft.network.protocol.game.ClientboundSetScorePacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_SCORE, name = "minecraft:set_score", state = Play, flow = Clientbound)]
pub struct SetScore {
    pub owner: String,
    pub objective_name: String,
    #[varint]
    pub score: i32,
    pub display: Option<Component>,
    pub number_format: Option<NumberFormat>,
}

// port: net.minecraft.network.protocol.game.ClientboundResetScorePacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::RESET_SCORE, name = "minecraft:reset_score", state = Play, flow = Clientbound)]
pub struct ResetScore {
    pub owner: String,
    pub objective_name: Option<String>,
}

// port: net.minecraft.world.scores.DisplaySlot
id_enum! {
    pub enum DisplaySlot(zero) {
        List,
        Sidebar,
        BelowName,
        TeamBlack,
        TeamDarkBlue,
        TeamDarkGreen,
        TeamDarkAqua,
        TeamDarkRed,
        TeamDarkPurple,
        TeamGold,
        TeamGray,
        TeamDarkGray,
        TeamBlue,
        TeamGreen,
        TeamAqua,
        TeamRed,
        TeamLightPurple,
        TeamYellow,
        TeamWhite
    }
}

// port: net.minecraft.network.protocol.game.ClientboundSetDisplayObjectivePacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_DISPLAY_OBJECTIVE, name = "minecraft:set_display_objective", state = Play, flow = Clientbound)]
pub struct SetDisplayObjective {
    pub slot: DisplaySlot,
    pub objective_name: String,
}

id_enum! { pub enum TeamVisibility(zero) { Always, Never, HideForOtherTeams, HideForOwnTeam } }
id_enum! { pub enum TeamCollisionRule(zero) { Always, Never, PushOtherTeams, PushOwnTeam } }
id_enum! {
    pub enum TeamColor(zero) {
        Black, DarkBlue, DarkGreen, DarkAqua, DarkRed, DarkPurple, Gold, Gray,
        DarkGray, Blue, Green, Aqua, Red, LightPurple, Yellow, White
    }
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct TeamParameters {
    pub display_name: Component,
    pub player_prefix: Component,
    pub player_suffix: Component,
    pub nametag_visibility: TeamVisibility,
    pub collision_rule: TeamCollisionRule,
    pub color: Option<TeamColor>,
    pub options: i8,
}

// port: net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_PLAYER_TEAM, name = "minecraft:set_player_team", state = Play, flow = Clientbound)]
pub struct SetPlayerTeam {
    pub name: String,
    pub method: i8,
    pub parameters: Option<TeamParameters>,
    pub players: Vec<String>,
}

impl Encode for SetPlayerTeam {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.name.encode(w)?;
        self.method.encode(w)?;
        if self.method == 0 || self.method == 2 {
            let p = self
                .parameters
                .as_ref()
                .ok_or(EncodeError::Invalid("team method requires parameters"))?;
            p.encode(w)?;
        }
        if self.method == 0 || self.method == 3 || self.method == 4 {
            self.players.encode(w)?;
        }
        Ok(())
    }
}

impl Decode for SetPlayerTeam {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let name = String::decode(r)?;
        let method = i8::decode(r)?;
        let parameters = if method == 0 || method == 2 {
            Some(TeamParameters::decode(r)?)
        } else {
            None
        };
        let players = if method == 0 || method == 3 || method == 4 {
            Vec::<String>::decode(r)?
        } else {
            Vec::new()
        };
        Ok(Self {
            name,
            method,
            parameters,
            players,
        })
    }
}

id_enum! { pub enum BossBarColor(wrap) { Pink, Blue, Red, Green, Yellow, Purple, White } }
id_enum! { pub enum BossBarOverlay(wrap) { Progress, Notched6, Notched10, Notched12, Notched20 } }

#[derive(Debug, Clone, PartialEq)]
pub enum BossBarOperation {
    Add {
        name: Component,
        progress: f32,
        color: BossBarColor,
        overlay: BossBarOverlay,
        flags: u8,
    },
    Remove,
    UpdateProgress(f32),
    UpdateName(Component),
    UpdateStyle {
        color: BossBarColor,
        overlay: BossBarOverlay,
    },
    UpdateProperties(u8),
}

// port: net.minecraft.network.protocol.game.ClientboundBossEventPacket
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::BOSS_EVENT, name = "minecraft:boss_event", state = Play, flow = Clientbound)]
pub struct BossEvent {
    pub id: Uuid,
    pub operation: BossBarOperation,
}

impl Encode for BossEvent {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.id.encode(w)?;
        match &self.operation {
            BossBarOperation::Add {
                name,
                progress,
                color,
                overlay,
                flags,
            } => {
                write_varint(w, 0);
                name.encode(w)?;
                progress.encode(w)?;
                color.encode(w)?;
                overlay.encode(w)?;
                flags.encode(w)?;
            }
            BossBarOperation::Remove => write_varint(w, 1),
            BossBarOperation::UpdateProgress(p) => {
                write_varint(w, 2);
                p.encode(w)?;
            }
            BossBarOperation::UpdateName(n) => {
                write_varint(w, 3);
                n.encode(w)?;
            }
            BossBarOperation::UpdateStyle { color, overlay } => {
                write_varint(w, 4);
                color.encode(w)?;
                overlay.encode(w)?;
            }
            BossBarOperation::UpdateProperties(f) => {
                write_varint(w, 5);
                f.encode(w)?;
            }
        }
        Ok(())
    }
}

impl Decode for BossEvent {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let id = Uuid::decode(r)?;
        let operation = match read_varint(r)? {
            0 => BossBarOperation::Add {
                name: Component::decode(r)?,
                progress: f32::decode(r)?,
                color: BossBarColor::decode(r)?,
                overlay: BossBarOverlay::decode(r)?,
                flags: u8::decode(r)?,
            },
            1 => BossBarOperation::Remove,
            2 => BossBarOperation::UpdateProgress(f32::decode(r)?),
            3 => BossBarOperation::UpdateName(Component::decode(r)?),
            4 => BossBarOperation::UpdateStyle {
                color: BossBarColor::decode(r)?,
                overlay: BossBarOverlay::decode(r)?,
            },
            5 => BossBarOperation::UpdateProperties(u8::decode(r)?),
            _ => return Err(DecodeError::Invalid("unknown boss event operation")),
        };
        Ok(Self { id, operation })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundSetTitleTextPacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_TITLE_TEXT, name = "minecraft:set_title_text", state = Play, flow = Clientbound)]
pub struct SetTitleText {
    pub text: Component,
}

// port: net.minecraft.network.protocol.game.ClientboundSetSubtitleTextPacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_SUBTITLE_TEXT, name = "minecraft:set_subtitle_text", state = Play, flow = Clientbound)]
pub struct SetSubtitleText {
    pub text: Component,
}

// port: net.minecraft.network.protocol.game.ClientboundSetActionBarTextPacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_ACTION_BAR_TEXT, name = "minecraft:set_action_bar_text", state = Play, flow = Clientbound)]
pub struct SetActionBarText {
    pub text: Component,
}

// port: net.minecraft.network.protocol.game.ClientboundSetTitlesAnimationPacket
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SET_TITLES_ANIMATION, name = "minecraft:set_titles_animation", state = Play, flow = Clientbound)]
pub struct SetTitlesAnimation {
    pub fade_in: i32,
    pub stay: i32,
    pub fade_out: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundClearTitlesPacket
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::CLEAR_TITLES, name = "minecraft:clear_titles", state = Play, flow = Clientbound)]
pub struct ClearTitles {
    pub reset_times: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundGameRuleValuesPacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::GAME_RULE_VALUES, name = "minecraft:game_rule_values", state = Play, flow = Clientbound)]
pub struct GameRuleValues {
    pub values: Vec<(lux_core::Identifier, String)>,
}

// ================================= M8 SURVIVAL CLIENTBOUND =================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode)]
pub struct StatValue {
    #[varint]
    pub stat_type: i32,
    #[varint]
    pub value_id: i32,
    #[varint]
    pub count: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundAwardStatsPacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::AWARD_STATS, name = "minecraft:award_stats", state = Play, flow = Clientbound)]
pub struct AwardStats {
    pub stats: Vec<StatValue>,
}

// port: net.minecraft.advancements.AdvancementType
id_enum! { pub enum AdvancementFrame(zero) { Task, Challenge, Goal } }

// port: net.minecraft.advancements.DisplayInfo
#[derive(Debug, Clone, PartialEq)]
pub struct AdvancementDisplayWire {
    pub title: Component,
    pub description: Component,
    pub icon: crate::types::item_stack::ItemStackTemplate,
    pub frame: AdvancementFrame,
    pub background: Option<Identifier>,
    pub show_toast: bool,
    pub hidden: bool,
}

impl Encode for AdvancementDisplayWire {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.title.encode(w)?;
        self.description.encode(w)?;
        self.icon.encode(w)?;
        self.frame.encode(w)?;
        let mut mask = 0i32;
        if self.background.is_some() {
            mask |= 1;
        }
        if self.show_toast {
            mask |= 2;
        }
        if self.hidden {
            mask |= 4;
        }
        mask.encode(w)?;
        if let Some(bg) = &self.background {
            bg.encode(w)?;
        }
        Ok(())
    }
}

impl Decode for AdvancementDisplayWire {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let title = Component::decode(r)?;
        let description = Component::decode(r)?;
        let icon = crate::types::item_stack::ItemStackTemplate::decode(r)?;
        let frame = AdvancementFrame::decode(r)?;
        let mask = i32::decode(r)?;
        let background = if (mask & 1) != 0 {
            Some(Identifier::decode(r)?)
        } else {
            None
        };
        Ok(Self {
            title,
            description,
            icon,
            frame,
            background,
            show_toast: (mask & 2) != 0,
            hidden: (mask & 4) != 0,
        })
    }
}

// port: net.minecraft.advancements.Advancement
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct AdvancementWire {
    pub parent: Option<Identifier>,
    pub display: Option<AdvancementDisplayWire>,
    pub requirements: Vec<Vec<String>>,
    pub sends_telemetry_event: bool,
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct PositionedAdvancement {
    pub id: Identifier,
    pub value: AdvancementWire,
    pub x: f32,
    pub y: f32,
}

pub type CriterionProgressEntry = (String, Option<i64>);
pub type AdvancementProgressEntry = (Identifier, Vec<CriterionProgressEntry>);

// port: net.minecraft.network.protocol.game.ClientboundUpdateAdvancementsPacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::UPDATE_ADVANCEMENTS, name = "minecraft:update_advancements", state = Play, flow = Clientbound)]
pub struct UpdateAdvancements {
    pub should_reset: bool,
    pub added: Vec<PositionedAdvancement>,
    pub removed: Vec<Identifier>,
    pub progress: Vec<AdvancementProgressEntry>,
    pub show_advancements: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundSelectAdvancementsTabPacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::SELECT_ADVANCEMENTS_TAB, name = "minecraft:select_advancements_tab", state = Play, flow = Clientbound)]
pub struct SelectAdvancementsTab {
    pub tab: Option<Identifier>,
}

// port: net.minecraft.world.item.trading.ItemCost
#[derive(Debug, Clone, PartialEq)]
pub struct ItemCostWire {
    pub item_id: i32,
    pub count: i32,
    pub components: Vec<(i32, lux_core::item::ComponentValue)>,
}

impl Encode for ItemCostWire {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.item_id);
        write_varint(w, self.count);
        // `DataComponentExactPredicate.STREAM_CODEC` is a list of `TypedDataComponent`
        let mut patch = lux_core::item::DataComponentPatch::default();
        for (k, v) in &self.components {
            patch.put(*k, Some(v.clone()));
        }
        // When empty, encode VarInt 0 directly (standard empty predicate list).
        if self.components.is_empty() {
            write_varint(w, 0);
            return Ok(());
        }
        // Encode list count then each positive entry using `DataComponentPatch` helper via dummy ItemStack
        let name = lux_data::builtin_registries::ITEM
            .name(self.item_id)
            .ok_or(EncodeError::Invalid("unknown item id"))?;
        let mut st = ItemStack::new(
            Identifier::parse(name).map_err(|_| EncodeError::Invalid("id"))?,
            1,
        );
        st.components = patch;
        // Write length prefix, then steal encoded components after positive+negative headers
        let mut tmp = BytesMut::new();
        st.components.encode(&mut tmp)?;
        let mut slice = &tmp[..];
        let pos = read_varint(&mut slice).map_err(|_| EncodeError::Invalid("patch"))?;
        let _neg = read_varint(&mut slice).map_err(|_| EncodeError::Invalid("patch"))?;
        write_varint(w, pos);
        w.extend_from_slice(slice);
        Ok(())
    }
}

impl Decode for ItemCostWire {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let item_id = read_varint(r)?;
        let count = read_varint(r)?;
        let n = read_varint(r)?;
        let mut components = Vec::with_capacity(n.max(0) as usize);
        if n > 0 {
            // Re-frame as DataComponentPatch with `n` positive and `0` negative
            let mut framed = BytesMut::with_capacity(r.len() + 8);
            write_varint(&mut framed, n);
            write_varint(&mut framed, 0);
            framed.extend_from_slice(r);
            let mut slice = &framed[..];
            let patch = lux_core::item::DataComponentPatch::decode(&mut slice)?;
            let consumed = framed.len() - slice.len() - (framed.len() - r.len());
            *r = &r[consumed..];
            for (k, v_opt) in patch.entries() {
                if let Some(v) = v_opt {
                    components.push((*k, v.clone()));
                }
            }
        }
        Ok(Self {
            item_id,
            count,
            components,
        })
    }
}

// port: net.minecraft.world.item.trading.MerchantOffer
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct MerchantOfferWire {
    pub buy_a: ItemCostWire,
    pub sell: ItemStack,
    pub buy_b: Option<ItemCostWire>,
    pub out_of_stock: bool,
    pub uses: i32,
    pub max_uses: i32,
    pub xp: i32,
    pub special_price_diff: i32,
    pub price_multiplier: f32,
    pub demand: i32,
}

// port: net.minecraft.network.protocol.game.ClientboundMerchantOffersPacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::MERCHANT_OFFERS, name = "minecraft:merchant_offers", state = Play, flow = Clientbound)]
pub struct MerchantOffers {
    #[varint]
    pub container_id: i32,
    pub offers: Vec<MerchantOfferWire>,
    #[varint]
    pub villager_level: i32,
    #[varint]
    pub villager_xp: i32,
    pub show_progress: bool,
    pub can_restock: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundRecipeBookSettingsPacket
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::RECIPE_BOOK_SETTINGS, name = "minecraft:recipe_book_settings", state = Play, flow = Clientbound)]
pub struct RecipeBookSettings {
    pub crafting_open: bool,
    pub crafting_filtering: bool,
    pub furnace_open: bool,
    pub furnace_filtering: bool,
    pub blast_open: bool,
    pub blast_filtering: bool,
    pub smoker_open: bool,
    pub smoker_filtering: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HolderSetWire {
    Tag(Identifier),
    Ids(Vec<i32>),
}

impl Encode for HolderSetWire {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::Tag(id) => {
                write_varint(w, 0);
                id.encode(w)?;
            }
            Self::Ids(ids) => {
                write_varint(w, (ids.len() as i32).saturating_add(1));
                for &id in ids {
                    write_varint(w, id);
                }
            }
        }
        Ok(())
    }
}

impl Decode for HolderSetWire {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let raw = read_varint(r)?;
        if raw == 0 {
            Ok(Self::Tag(Identifier::decode(r)?))
        } else {
            let count = (raw - 1).max(0) as usize;
            let mut ids = Vec::with_capacity(count.min(r.len()));
            for _ in 0..count {
                ids.push(read_varint(r)?);
            }
            Ok(Self::Ids(ids))
        }
    }
}

// port: net.minecraft.world.item.crafting.display.SlotDisplay
#[derive(Debug, Clone, PartialEq)]
pub enum SlotDisplayWire {
    Empty,
    AnyFuel,
    WithAnyPotion(Box<SlotDisplayWire>),
    OnlyWithComponent {
        contents: Box<SlotDisplayWire>,
        component_type: i32,
    },
    Item(i32),
    ItemStack(crate::types::item_stack::ItemStackTemplate),
    Tag(HolderSetWire),
    Dyed {
        dye: Box<SlotDisplayWire>,
        target: Box<SlotDisplayWire>,
    },
    SmithingTrim {
        base: Box<SlotDisplayWire>,
        material: Box<SlotDisplayWire>,
        pattern_id: i32,
    },
    WithRemainder {
        input: Box<SlotDisplayWire>,
        remainder: Box<SlotDisplayWire>,
    },
    Composite(Vec<SlotDisplayWire>),
}

impl Encode for SlotDisplayWire {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let key = match self {
            Self::Empty => "minecraft:empty",
            Self::AnyFuel => "minecraft:any_fuel",
            Self::WithAnyPotion(_) => "minecraft:with_any_potion",
            Self::OnlyWithComponent { .. } => "minecraft:only_with_component",
            Self::Item(_) => "minecraft:item",
            Self::ItemStack(_) => "minecraft:item_stack",
            Self::Tag(_) => "minecraft:tag",
            Self::Dyed { .. } => "minecraft:dyed",
            Self::SmithingTrim { .. } => "minecraft:smithing_trim",
            Self::WithRemainder { .. } => "minecraft:with_remainder",
            Self::Composite(_) => "minecraft:composite",
        };
        let type_id = lux_data::builtin_registries::SLOT_DISPLAY
            .id(key)
            .ok_or(EncodeError::Invalid("unknown slot_display"))?;
        write_varint(w, type_id);
        match self {
            Self::Empty | Self::AnyFuel => {}
            Self::WithAnyPotion(inner) => inner.encode(w)?,
            Self::OnlyWithComponent {
                contents,
                component_type,
            } => {
                contents.encode(w)?;
                write_varint(w, *component_type);
            }
            Self::Item(item_id) => write_varint(w, *item_id),
            Self::ItemStack(st) => st.encode(w)?,
            Self::Tag(hs) => hs.encode(w)?,
            Self::Dyed { dye, target } => {
                dye.encode(w)?;
                target.encode(w)?;
            }
            Self::SmithingTrim {
                base,
                material,
                pattern_id,
            } => {
                base.encode(w)?;
                material.encode(w)?;
                write_varint(w, pattern_id.wrapping_add(1));
            }
            Self::WithRemainder { input, remainder } => {
                input.encode(w)?;
                remainder.encode(w)?;
            }
            Self::Composite(list) => list.encode(w)?,
        }
        Ok(())
    }
}

impl Decode for SlotDisplayWire {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let type_id = read_varint(r)?;
        let name = lux_data::builtin_registries::SLOT_DISPLAY
            .name(type_id)
            .ok_or(DecodeError::Invalid("unknown slot_display"))?;
        Ok(match name {
            "minecraft:empty" => Self::Empty,
            "minecraft:any_fuel" => Self::AnyFuel,
            "minecraft:with_any_potion" => Self::WithAnyPotion(Box::new(Self::decode(r)?)),
            "minecraft:only_with_component" => Self::OnlyWithComponent {
                contents: Box::new(Self::decode(r)?),
                component_type: read_varint(r)?,
            },
            "minecraft:item" => Self::Item(read_varint(r)?),
            "minecraft:item_stack" => {
                Self::ItemStack(crate::types::item_stack::ItemStackTemplate::decode(r)?)
            }
            "minecraft:tag" => Self::Tag(HolderSetWire::decode(r)?),
            "minecraft:dyed" => Self::Dyed {
                dye: Box::new(Self::decode(r)?),
                target: Box::new(Self::decode(r)?),
            },
            "minecraft:smithing_trim" => Self::SmithingTrim {
                base: Box::new(Self::decode(r)?),
                material: Box::new(Self::decode(r)?),
                pattern_id: read_varint(r)?.saturating_sub(1),
            },
            "minecraft:with_remainder" => Self::WithRemainder {
                input: Box::new(Self::decode(r)?),
                remainder: Box::new(Self::decode(r)?),
            },
            "minecraft:composite" => Self::Composite(Vec::<Self>::decode(r)?),
            _ => return Err(DecodeError::Invalid("unsupported slot_display")),
        })
    }
}

// port: net.minecraft.world.item.crafting.display.RecipeDisplay
#[derive(Debug, Clone, PartialEq)]
pub enum RecipeDisplayWire {
    Shapeless {
        ingredients: Vec<SlotDisplayWire>,
        result: SlotDisplayWire,
        crafting_station: SlotDisplayWire,
    },
    Shaped {
        width: i32,
        height: i32,
        ingredients: Vec<SlotDisplayWire>,
        result: SlotDisplayWire,
        crafting_station: SlotDisplayWire,
    },
    Furnace {
        ingredient: SlotDisplayWire,
        fuel: SlotDisplayWire,
        result: SlotDisplayWire,
        crafting_station: SlotDisplayWire,
        duration: i32,
        experience: f32,
    },
    Stonecutter {
        input: SlotDisplayWire,
        result: SlotDisplayWire,
        crafting_station: SlotDisplayWire,
    },
    Smithing {
        template: SlotDisplayWire,
        base: SlotDisplayWire,
        addition: SlotDisplayWire,
        result: SlotDisplayWire,
        crafting_station: SlotDisplayWire,
    },
}

impl Encode for RecipeDisplayWire {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let key = match self {
            Self::Shapeless { .. } => "minecraft:crafting_shapeless",
            Self::Shaped { .. } => "minecraft:crafting_shaped",
            Self::Furnace { .. } => "minecraft:furnace",
            Self::Stonecutter { .. } => "minecraft:stonecutter",
            Self::Smithing { .. } => "minecraft:smithing",
        };
        let type_id = lux_data::builtin_registries::RECIPE_DISPLAY
            .id(key)
            .ok_or(EncodeError::Invalid("unknown recipe_display"))?;
        write_varint(w, type_id);
        match self {
            Self::Shapeless {
                ingredients,
                result,
                crafting_station,
            } => {
                ingredients.encode(w)?;
                result.encode(w)?;
                crafting_station.encode(w)?;
            }
            Self::Shaped {
                width,
                height,
                ingredients,
                result,
                crafting_station,
            } => {
                write_varint(w, *width);
                write_varint(w, *height);
                ingredients.encode(w)?;
                result.encode(w)?;
                crafting_station.encode(w)?;
            }
            Self::Furnace {
                ingredient,
                fuel,
                result,
                crafting_station,
                duration,
                experience,
            } => {
                ingredient.encode(w)?;
                fuel.encode(w)?;
                result.encode(w)?;
                crafting_station.encode(w)?;
                write_varint(w, *duration);
                experience.encode(w)?;
            }
            Self::Stonecutter {
                input,
                result,
                crafting_station,
            } => {
                input.encode(w)?;
                result.encode(w)?;
                crafting_station.encode(w)?;
            }
            Self::Smithing {
                template,
                base,
                addition,
                result,
                crafting_station,
            } => {
                template.encode(w)?;
                base.encode(w)?;
                addition.encode(w)?;
                result.encode(w)?;
                crafting_station.encode(w)?;
            }
        }
        Ok(())
    }
}

impl Decode for RecipeDisplayWire {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let type_id = read_varint(r)?;
        let name = lux_data::builtin_registries::RECIPE_DISPLAY
            .name(type_id)
            .ok_or(DecodeError::Invalid("unknown recipe_display"))?;
        Ok(match name {
            "minecraft:crafting_shapeless" => Self::Shapeless {
                ingredients: Vec::<SlotDisplayWire>::decode(r)?,
                result: SlotDisplayWire::decode(r)?,
                crafting_station: SlotDisplayWire::decode(r)?,
            },
            "minecraft:crafting_shaped" => Self::Shaped {
                width: read_varint(r)?,
                height: read_varint(r)?,
                ingredients: Vec::<SlotDisplayWire>::decode(r)?,
                result: SlotDisplayWire::decode(r)?,
                crafting_station: SlotDisplayWire::decode(r)?,
            },
            "minecraft:furnace" => Self::Furnace {
                ingredient: SlotDisplayWire::decode(r)?,
                fuel: SlotDisplayWire::decode(r)?,
                result: SlotDisplayWire::decode(r)?,
                crafting_station: SlotDisplayWire::decode(r)?,
                duration: read_varint(r)?,
                experience: f32::decode(r)?,
            },
            "minecraft:stonecutter" => Self::Stonecutter {
                input: SlotDisplayWire::decode(r)?,
                result: SlotDisplayWire::decode(r)?,
                crafting_station: SlotDisplayWire::decode(r)?,
            },
            "minecraft:smithing" => Self::Smithing {
                template: SlotDisplayWire::decode(r)?,
                base: SlotDisplayWire::decode(r)?,
                addition: SlotDisplayWire::decode(r)?,
                result: SlotDisplayWire::decode(r)?,
                crafting_station: SlotDisplayWire::decode(r)?,
            },
            _ => return Err(DecodeError::Invalid("unsupported recipe_display")),
        })
    }
}

#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct RecipeBookEntryWire {
    #[varint]
    pub id: i32,
    pub display: RecipeDisplayWire,
    pub group: OptionalVarInt,
    #[varint]
    pub category: i32,
    pub crafting_requirements: Option<Vec<HolderSetWire>>,
    pub flags: u8,
}

// port: net.minecraft.network.protocol.game.ClientboundRecipeBookAddPacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::RECIPE_BOOK_ADD, name = "minecraft:recipe_book_add", state = Play, flow = Clientbound)]
pub struct RecipeBookAdd {
    pub entries: Vec<RecipeBookEntryWire>,
    pub replace: bool,
}

// port: net.minecraft.network.protocol.game.ClientboundRecipeBookRemovePacket
#[derive(Debug, Clone, PartialEq, Eq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::RECIPE_BOOK_REMOVE, name = "minecraft:recipe_book_remove", state = Play, flow = Clientbound)]
pub struct RecipeBookRemove {
    pub recipes: Vec<i32>,
}

impl Encode for RecipeBookRemove {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.recipes.len() as i32);
        for &id in &self.recipes {
            write_varint(w, id);
        }
        Ok(())
    }
}

impl Decode for RecipeBookRemove {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let n = read_varint(r)?.max(0) as usize;
        let mut recipes = Vec::with_capacity(n.min(r.len()));
        for _ in 0..n {
            recipes.push(read_varint(r)?);
        }
        Ok(Self { recipes })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundPlaceGhostRecipePacket
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::PLACE_GHOST_RECIPE, name = "minecraft:place_ghost_recipe", state = Play, flow = Clientbound)]
pub struct PlaceGhostRecipe {
    #[varint]
    pub container_id: i32,
    pub recipe_display: RecipeDisplayWire,
}

// port: net.minecraft.world.level.saveddata.maps.MapDecoration
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode)]
pub struct MapDecorationWire {
    #[varint]
    pub decoration_type: i32,
    pub x: i8,
    pub y: i8,
    pub rot: i8,
    pub name: Option<Component>,
}

// port: net.minecraft.world.level.saveddata.maps.MapItemSavedData$MapPatch
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapPatch {
    pub width: u8,
    pub height: u8,
    pub start_x: u8,
    pub start_y: u8,
    pub map_colors: Vec<u8>,
}

// port: net.minecraft.network.protocol.game.ClientboundMapItemDataPacket
#[derive(Debug, Clone, PartialEq, crate::Packet)]
#[packet(id = lux_data::packets::play::clientbound::MAP_ITEM_DATA, name = "minecraft:map_item_data", state = Play, flow = Clientbound)]
pub struct MapItemData {
    pub map_id: i32,
    pub scale: i8,
    pub locked: bool,
    pub decorations: Option<Vec<MapDecorationWire>>,
    pub color_patch: Option<MapPatch>,
}

impl Encode for MapItemData {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.map_id);
        self.scale.encode(w)?;
        self.locked.encode(w)?;
        self.decorations.encode(w)?;
        if let Some(p) = &self.color_patch {
            p.width.encode(w)?;
            p.height.encode(w)?;
            p.start_x.encode(w)?;
            p.start_y.encode(w)?;
            write_varint(w, p.map_colors.len() as i32);
            w.extend_from_slice(&p.map_colors);
        } else {
            0u8.encode(w)?;
        }
        Ok(())
    }
}

impl Decode for MapItemData {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let map_id = read_varint(r)?;
        let scale = i8::decode(r)?;
        let locked = bool::decode(r)?;
        let decorations = Option::<Vec<MapDecorationWire>>::decode(r)?;
        let width = u8::decode(r)?;
        let color_patch = if width > 0 {
            let height = u8::decode(r)?;
            let start_x = u8::decode(r)?;
            let start_y = u8::decode(r)?;
            let len = read_varint(r)?.max(0) as usize;
            if r.len() < len {
                return Err(DecodeError::Eof);
            }
            let (bytes, rest) = r.split_at(len);
            *r = rest;
            Some(MapPatch {
                width,
                height,
                start_x,
                start_y,
                map_colors: bytes.to_vec(),
            })
        } else {
            None
        };
        Ok(Self {
            map_id,
            scale,
            locked,
            decorations,
            color_patch,
        })
    }
}
