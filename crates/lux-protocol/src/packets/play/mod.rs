//! Play protocol (docs/protocol/05): complete 144 Clientbound + 69 Serverbound packets (protocol 777).

use crate::EncodeError;
use bytes::BytesMut;
use lux_core::{BlockPos, Identifier};

use super::id_enum;
use crate::codec::{Decode, DecodeError, Encode, read_varint, write_varint};

mod clientbound;
mod extra_packets;
mod serverbound;

pub use clientbound::*;
pub use extra_packets::*;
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
    AddTransientBlock(AddTransientBlock),
    Animate(Animate),
    AwardStats(AwardStats),
    BlockChangedAck(BlockChangedAck),
    BlockDestruction(BlockDestruction),
    BlockEntityData(BlockEntityData),
    BlockEvent(BlockEvent),
    BlockUpdate(BlockUpdate),
    BossEvent(BossEvent),
    BundleDelimiter(BundleDelimiter),
    ChangeDifficulty(ChangeDifficulty),
    ChunkBatchFinished(ChunkBatchFinished),
    ChunkBatchStart(ChunkBatchStart),
    ChunksBiomes(ChunksBiomes),
    ClearDialog(ClearDialog),
    ClearTitles(ClearTitles),
    CommandSuggestions(CommandSuggestions),
    Commands(Commands),
    ContainerClose(ContainerClose),
    ContainerSetContent(ContainerSetContent),
    ContainerSetData(ContainerSetData),
    ContainerSetSlot(ContainerSetSlot),
    CookieRequest(CookieRequest),
    Cooldown(Cooldown),
    CustomChatCompletions(CustomChatCompletions),
    CustomPayload(ClientboundCustomPayload),
    CustomReportDetails(CustomReportDetails),
    DamageEvent(DamageEvent),
    DebugBlockValue(DebugBlockValue),
    DebugChunkValue(DebugChunkValue),
    DebugEntityValue(DebugEntityValue),
    DebugEvent(DebugEvent),
    DebugSample(DebugSample),
    DeleteChat(DeleteChat),
    Disconnect(Disconnect),
    DisguisedChat(DisguisedChat),
    EntityEvent(EntityEvent),
    EntityPositionSync(EntityPositionSync),
    Explode(Explode),
    ForgetLevelChunk(ForgetLevelChunk),
    GameEvent(GameEvent),
    GameRuleValues(GameRuleValues),
    GameTestHighlightPos(GameTestHighlightPos),
    HurtAnimation(HurtAnimation),
    InitializeBorder(InitializeBorder),
    KeepAlive(ClientboundKeepAlive),
    LevelChunkWithLight(LevelChunkWithLight),
    LevelEvent(LevelEvent),
    LevelParticles(LevelParticles),
    LightUpdate(LightUpdate),
    Login(Login),
    LowDiskSpaceWarning(LowDiskSpaceWarning),
    MapItemData(MapItemData),
    MerchantOffers(MerchantOffers),
    MountScreenOpen(MountScreenOpen),
    MoveEntityPos(MoveEntityPos),
    MoveEntityPosRot(MoveEntityPosRot),
    MoveEntityRot(MoveEntityRot),
    MoveMinecartAlongTrack(MoveMinecartAlongTrack),
    MoveVehicle(ClientboundMoveVehicle),
    OpenBook(OpenBook),
    OpenScreen(OpenScreen),
    OpenSignEditor(OpenSignEditor),
    Ping(Ping),
    PlaceGhostRecipe(PlaceGhostRecipe),
    PlayerAbilities(ClientboundPlayerAbilities),
    PlayerChat(PlayerChat),
    PlayerCombatEnd(PlayerCombatEnd),
    PlayerCombatEnter(PlayerCombatEnter),
    PlayerCombatKill(PlayerCombatKill),
    PlayerInfoRemove(PlayerInfoRemove),
    PlayerInfoUpdate(crate::types::PlayerInfoUpdate),
    PlayerLookAt(PlayerLookAt),
    PlayerPosition(PlayerPosition),
    PlayerRotation(PlayerRotation),
    PongResponse(PongResponse),
    PostEffects(PostEffects),
    ProjectilePower(ProjectilePower),
    RecipeBookAdd(RecipeBookAdd),
    RecipeBookRemove(RecipeBookRemove),
    RecipeBookSettings(RecipeBookSettings),
    RemoveEntities(RemoveEntities),
    RemoveMobEffect(RemoveMobEffect),
    ResetScore(ResetScore),
    ResourcePackPop(ResourcePackPop),
    ResourcePackPush(ResourcePackPush),
    Respawn(Respawn),
    RotateHead(RotateHead),
    SectionBlocksUpdate(SectionBlocksUpdate),
    SelectAdvancementsTab(SelectAdvancementsTab),
    ServerData(ServerData),
    ServerLinks(ServerLinks),
    SetActionBarText(SetActionBarText),
    SetBorderCenter(SetBorderCenter),
    SetBorderLerpSize(SetBorderLerpSize),
    SetBorderSize(SetBorderSize),
    SetBorderWarningDelay(SetBorderWarningDelay),
    SetBorderWarningDistance(SetBorderWarningDistance),
    SetCamera(SetCamera),
    SetChunkCacheCenter(SetChunkCacheCenter),
    SetChunkCacheRadius(SetChunkCacheRadius),
    SetCursorItem(SetCursorItem),
    SetDefaultSpawnPosition(SetDefaultSpawnPosition),
    SetDisplayObjective(SetDisplayObjective),
    SetEntityData(SetEntityData),
    SetEntityLink(SetEntityLink),
    SetEntityMotion(SetEntityMotion),
    SetEquipment(SetEquipment),
    SetExperience(SetExperience),
    SetHealth(SetHealth),
    SetHeldSlot(SetHeldSlot),
    SetObjective(SetObjective),
    SetPassengers(SetPassengers),
    SetPlayerInventory(SetPlayerInventory),
    SetPlayerTeam(SetPlayerTeam),
    SetScore(SetScore),
    SetSimulationDistance(SetSimulationDistance),
    SetSubtitleText(SetSubtitleText),
    SetTime(SetTime),
    SetTitleText(SetTitleText),
    SetTitlesAnimation(SetTitlesAnimation),
    ShowDialog(ShowDialog),
    Sound(Sound),
    SoundEntity(SoundEntity),
    StartConfiguration(StartConfiguration),
    StopSound(StopSound),
    StoreCookie(StoreCookie),
    SwingAnimation(SwingAnimationPacket),
    SystemChat(SystemChat),
    TabList(TabList),
    TagQuery(TagQuery),
    TakeItemEntity(TakeItemEntity),
    TeleportEntity(TeleportEntity),
    TestInstanceBlockStatus(TestInstanceBlockStatus),
    TickingState(TickingState),
    TickingStep(TickingStep),
    Transfer(Transfer),
    UpdateAdvancements(UpdateAdvancements),
    UpdateAttributes(UpdateAttributes),
    UpdateMobEffect(UpdateMobEffect),
    UpdateRecipes(UpdateRecipes),
    UpdateTags(UpdateTags),
    Waypoint(Waypoint),
});

super::dispatch!(Serverbound, lux_data::packets::play::serverbound::COUNT {
    AcceptTeleportation(AcceptTeleportation),
    Attack(Attack),
    BlockEntityTagQuery(BlockEntityTagQuery),
    BundleItemSelected(BundleItemSelected),
    ChangeDifficulty(ServerboundChangeDifficulty),
    ChangeGameMode(ChangeGameMode),
    Chat(Chat),
    ChatAck(ChatAck),
    ChatCommand(ChatCommand),
    ChatCommandSigned(ChatCommandSigned),
    ChatSessionUpdate(ChatSessionUpdate),
    ChunkBatchReceived(ChunkBatchReceived),
    ClientCommand(ClientCommand),
    ClientInformation(ClientInformation),
    ClientTickEnd(ClientTickEnd),
    CommandSuggestion(CommandSuggestion),
    ConfigurationAcknowledged(ConfigurationAcknowledged),
    ContainerButtonClick(ContainerButtonClick),
    ContainerClick(ContainerClick),
    ContainerClose(ServerboundContainerClose),
    ContainerSlotStateChanged(ContainerSlotStateChanged),
    CookieResponse(CookieResponse),
    CustomClickAction(CustomClickAction),
    CustomPayload(ServerboundCustomPayload),
    DebugSubscriptionRequest(DebugSubscriptionRequest),
    EditBook(EditBook),
    EntityTagQuery(EntityTagQuery),
    Interact(Interact),
    JigsawGenerate(JigsawGenerate),
    KeepAlive(ServerboundKeepAlive),
    LockDifficulty(LockDifficulty),
    MovePlayerPos(MovePlayerPos),
    MovePlayerPosRot(MovePlayerPosRot),
    MovePlayerRot(MovePlayerRot),
    MovePlayerStatusOnly(MovePlayerStatusOnly),
    MoveVehicle(ServerboundMoveVehicle),
    PaddleBoat(PaddleBoat),
    PickItemFromBlock(PickItemFromBlock),
    PickItemFromEntity(PickItemFromEntity),
    PingRequest(PingRequest),
    PlaceRecipe(PlaceRecipe),
    PlayerAbilities(ServerboundPlayerAbilities),
    PlayerAction(PlayerAction),
    PlayerCommand(PlayerCommand),
    PlayerInput(PlayerInput),
    PlayerLoaded(PlayerLoaded),
    Pong(Pong),
    Punch(Punch),
    RecipeBookChangeSettings(RecipeBookChangeSettings),
    RecipeBookSeenRecipe(RecipeBookSeenRecipe),
    RenameItem(RenameItem),
    ResourcePack(ResourcePack),
    SeenAdvancements(SeenAdvancements),
    SelectTrade(SelectTrade),
    SetBeacon(SetBeacon),
    SetCarriedItem(SetCarriedItem),
    SetCommandBlock(SetCommandBlock),
    SetCommandMinecart(SetCommandMinecart),
    SetCreativeModeSlot(SetCreativeModeSlot),
    SetGameRule(SetGameRule),
    SetJigsawBlock(SetJigsawBlock),
    SetStructureBlock(SetStructureBlock),
    SetTestBlock(SetTestBlock),
    SignUpdate(SignUpdate),
    SpectatorAction(SpectatorAction),
    TeleportToEntity(TeleportToEntity),
    TestInstanceBlockAction(TestInstanceBlockAction),
    UseItem(UseItem),
    UseItemOn(UseItemOn),
});
