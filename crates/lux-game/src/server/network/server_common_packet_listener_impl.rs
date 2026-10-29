//! port: net.minecraft.server.network.ServerCommonPacketListenerImpl @26.3

use crate::server::network::connection::{ConnRef, ServerboundPacket, TaskQueue};

/// IO-thread half of packet handling (`PacketUtils#ensureRunningOnSameThread` split): keepalive
/// replies, pongs and anything vanilla answers without the main thread are handled here; the rest
/// is returned for the main-thread FIFO.
pub fn handle_io(
    _conn: &ConnRef,
    _packet: ServerboundPacket,
    _exec: &TaskQueue,
) -> Option<ServerboundPacket> {
    crate::todo_port!("ServerCommonPacketListenerImpl#handleKeepAlive")
}
