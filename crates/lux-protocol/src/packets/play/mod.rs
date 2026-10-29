//! Play protocol (docs/protocol/05): the M1 subset of packets and the value types they share.

use crate::EncodeError;
use bytes::BytesMut;
use lux_core::{BlockPos, Identifier};

use super::id_enum;
use crate::codec::{Decode, DecodeError, Encode, read_varint, write_varint};

mod clientbound;
mod serverbound;

pub use clientbound::*;
pub use serverbound::*;

super::common::cookie_packets!(Play, play);
super::common::ping_packets!(Play, play);
super::common::common_packets!(Play, play);

// port: net.minecraft.core.GlobalPos h=f6c37b19
#[derive(Debug, Clone, PartialEq, Eq, crate::Encode, crate::Decode)]
pub struct GlobalPos {
    pub dimension: Identifier,
    pub pos: BlockPos,
}

// port: net.minecraft.world.Difficulty h=a2d40420
id_enum! { pub enum Difficulty(wrap) { Peaceful, Easy, Normal, Hard } }

// port: net.minecraft.world.InteractionHand h=32bfa3a8
id_enum! { pub enum InteractionHand(zero) { MainHand, OffHand } }

/// `ByteBufCodecs.holder`: a registry id + 1, or 0 followed by an inline value.
#[derive(Debug, Clone, PartialEq)]
pub enum Holder<T> {
    Reference(i32),
    Direct(T),
}

impl<T: Encode> Encode for Holder<T> {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::Reference(id) => write_varint(w, id.wrapping_add(1)),
            Self::Direct(v) => {
                write_varint(w, 0);
                v.encode(w)?;
            }
        }
        Ok(())
    }
}

impl<T: Decode> Decode for Holder<T> {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(match read_varint(r)? {
            0 => Self::Direct(T::decode(r)?),
            n => Self::Reference(n.wrapping_sub(1)),
        })
    }
}

super::dispatch!(Clientbound, lux_data::packets::play::clientbound::COUNT {
    AddEntity(AddEntity),
    Animate(Animate),
    BundleDelimiter(BundleDelimiter),
    ChangeDifficulty(ChangeDifficulty),
    ChunkBatchFinished(ChunkBatchFinished),
    ChunkBatchStart(ChunkBatchStart),
    Commands(Commands),
    ContainerSetContent(ContainerSetContent),
    ContainerSetSlot(ContainerSetSlot),
    CookieRequest(CookieRequest),
    CustomPayload(ClientboundCustomPayload),
    Disconnect(Disconnect),
    DisguisedChat(DisguisedChat),
    EntityEvent(EntityEvent),
    EntityPositionSync(EntityPositionSync),
    ForgetLevelChunk(ForgetLevelChunk),
    GameEvent(GameEvent),
    InitializeBorder(InitializeBorder),
    KeepAlive(ClientboundKeepAlive),
    LevelChunkWithLight(LevelChunkWithLight),
    LightUpdate(LightUpdate),
    Login(Login),
    MoveEntityPos(MoveEntityPos),
    MoveEntityPosRot(MoveEntityPosRot),
    MoveEntityRot(MoveEntityRot),
    Ping(Ping),
    PongResponse(PongResponse),
    PlayerAbilities(ClientboundPlayerAbilities),
    PlayerChat(PlayerChat),
    PlayerInfoRemove(PlayerInfoRemove),
    PlayerInfoUpdate(crate::types::PlayerInfoUpdate),
    PlayerPosition(PlayerPosition),
    PostEffects(PostEffects),
    RemoveEntities(RemoveEntities),
    Respawn(Respawn),
    RotateHead(RotateHead),
    ServerData(ServerData),
    SetChunkCacheCenter(SetChunkCacheCenter),
    SetDefaultSpawnPosition(SetDefaultSpawnPosition),
    SetEntityData(SetEntityData),
    SetEquipment(SetEquipment),
    SetEntityMotion(SetEntityMotion),
    SetHeldSlot(SetHeldSlot),
    SetTime(SetTime),
    StartConfiguration(StartConfiguration),
    SwingAnimation(SwingAnimationPacket),
    SystemChat(SystemChat),
    TeleportEntity(TeleportEntity),
    TickingState(TickingState),
    TickingStep(TickingStep),
    UpdateAttributes(UpdateAttributes),
    UpdateRecipes(UpdateRecipes),
    UpdateTags(UpdateTags),
});

super::dispatch!(Serverbound, lux_data::packets::play::serverbound::COUNT {
    AcceptTeleportation(AcceptTeleportation),
    Chat(Chat),
    ChatAck(ChatAck),
    ChatCommand(ChatCommand),
    ChatCommandSigned(ChatCommandSigned),
    ChatSessionUpdate(ChatSessionUpdate),
    ChunkBatchReceived(ChunkBatchReceived),
    ClientInformation(ClientInformation),
    ClientTickEnd(ClientTickEnd),
    ConfigurationAcknowledged(ConfigurationAcknowledged),
    CookieResponse(CookieResponse),
    CustomClickAction(CustomClickAction),
    CustomPayload(ServerboundCustomPayload),
    KeepAlive(ServerboundKeepAlive),
    MovePlayerPos(MovePlayerPos),
    MovePlayerPosRot(MovePlayerPosRot),
    MovePlayerRot(MovePlayerRot),
    MovePlayerStatusOnly(MovePlayerStatusOnly),
    PingRequest(PingRequest),
    PlayerAbilities(ServerboundPlayerAbilities),
    PlayerAction(PlayerAction),
    PlayerCommand(PlayerCommand),
    PlayerInput(PlayerInput),
    PlayerLoaded(PlayerLoaded),
    Pong(Pong),
    Punch(Punch),
    ResourcePack(ResourcePack),
    SetCarriedItem(SetCarriedItem),
});
