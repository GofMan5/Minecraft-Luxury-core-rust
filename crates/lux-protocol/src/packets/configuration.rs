//! Configuration protocol (docs/protocol/04 §1–§10).

use lux_core::Identifier;
use lux_nbt::Tag;

super::common::cookie_packets!(Configuration, configuration);
super::common::common_packets!(Configuration, configuration);

// port: net.minecraft.network.protocol.configuration.ClientboundFinishConfigurationPacket h=e5976104
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::clientbound::FINISH_CONFIGURATION, name = "minecraft:finish_configuration", state = Configuration, flow = Clientbound, terminal)]
pub struct ClientboundFinishConfiguration;

// port: net.minecraft.network.protocol.configuration.ServerboundFinishConfigurationPacket h=292b5290
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::serverbound::FINISH_CONFIGURATION, name = "minecraft:finish_configuration", state = Configuration, flow = Serverbound, terminal)]
pub struct ServerboundFinishConfiguration;

// port: net.minecraft.network.protocol.configuration.ClientboundResetChatPacket h=3cfc705e
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::clientbound::RESET_CHAT, name = "minecraft:reset_chat", state = Configuration, flow = Clientbound)]
pub struct ResetChat;

// port: net.minecraft.network.protocol.configuration.ClientboundRegistryDataPacket h=952898ca
/// Entries carry their element NBT only when the client lacks the known pack.
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::clientbound::REGISTRY_DATA, name = "minecraft:registry_data", state = Configuration, flow = Clientbound)]
pub struct RegistryData {
    pub registry: Identifier,
    pub entries: Vec<(Identifier, Option<Tag>)>,
}

/// `KnownPack.STREAM_CODEC`: namespace, id, version.
#[derive(Debug, Clone, PartialEq, Eq, Hash, crate::Encode, crate::Decode)]
pub struct KnownPack {
    pub namespace: String,
    pub id: String,
    pub version: String,
}

// port: net.minecraft.network.protocol.configuration.ClientboundSelectKnownPacks h=575b85fe
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::clientbound::SELECT_KNOWN_PACKS, name = "minecraft:select_known_packs", state = Configuration, flow = Clientbound)]
pub struct ClientboundSelectKnownPacks {
    pub known_packs: Vec<KnownPack>,
}

// port: net.minecraft.network.protocol.configuration.ServerboundSelectKnownPacks h=2b950d06
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::serverbound::SELECT_KNOWN_PACKS, name = "minecraft:select_known_packs", state = Configuration, flow = Serverbound)]
pub struct ServerboundSelectKnownPacks {
    #[max_len = 64]
    pub known_packs: Vec<KnownPack>,
}

// port: net.minecraft.network.protocol.configuration.ClientboundUpdateEnabledFeaturesPacket h=1ab24419
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::clientbound::UPDATE_ENABLED_FEATURES, name = "minecraft:update_enabled_features", state = Configuration, flow = Clientbound)]
pub struct UpdateEnabledFeatures {
    pub features: Vec<Identifier>,
}

// port: net.minecraft.network.protocol.configuration.ClientboundCodeOfConductPacket h=7eb4d239
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::clientbound::CODE_OF_CONDUCT, name = "minecraft:code_of_conduct", state = Configuration, flow = Clientbound)]
pub struct CodeOfConduct {
    pub code_of_conduct: String,
}

// port: net.minecraft.network.protocol.configuration.ServerboundAcceptCodeOfConductPacket h=955096c1
#[derive(Debug, Clone, PartialEq, crate::Encode, crate::Decode, crate::Packet)]
#[packet(id = lux_data::packets::configuration::serverbound::ACCEPT_CODE_OF_CONDUCT, name = "minecraft:accept_code_of_conduct", state = Configuration, flow = Serverbound)]
pub struct AcceptCodeOfConduct;

super::dispatch!(Serverbound, lux_data::packets::configuration::serverbound::COUNT {
    ClientInformation(ClientInformation),
    CookieResponse(CookieResponse),
    CustomPayload(ServerboundCustomPayload),
    FinishConfiguration(ServerboundFinishConfiguration),
    KeepAlive(ServerboundKeepAlive),
    Pong(Pong),
    ResourcePack(ResourcePack),
    SelectKnownPacks(ServerboundSelectKnownPacks),
    CustomClickAction(CustomClickAction),
    AcceptCodeOfConduct(AcceptCodeOfConduct),
});

super::dispatch!(Clientbound, lux_data::packets::configuration::clientbound::COUNT {
    ClearDialog(ClearDialog),
    CookieRequest(CookieRequest),
    CustomPayload(ClientboundCustomPayload),
    CustomReportDetails(CustomReportDetails),
    Disconnect(Disconnect),
    FinishConfiguration(ClientboundFinishConfiguration),
    KeepAlive(ClientboundKeepAlive),
    Ping(Ping),
    ResetChat(ResetChat),
    RegistryData(RegistryData),
    ResourcePackPop(ResourcePackPop),
    ResourcePackPush(ResourcePackPush),
    PostEffects(PostEffects),
    ServerLinks(ServerLinks),
    ShowDialog(ShowDialog),
    StoreCookie(StoreCookie),
    Transfer(Transfer),
    UpdateEnabledFeatures(UpdateEnabledFeatures),
    UpdateTags(UpdateTags),
    SelectKnownPacks(ClientboundSelectKnownPacks),
    CodeOfConduct(CodeOfConduct),
});
