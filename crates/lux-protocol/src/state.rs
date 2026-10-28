// port: net.minecraft.network.ConnectionProtocol h=ab6af317
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionProtocol {
    Handshaking,
    Status,
    Login,
    Configuration,
    Play,
}

// port: net.minecraft.network.protocol.PacketFlow h=51b5a10d
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PacketFlow {
    Serverbound,
    Clientbound,
}
