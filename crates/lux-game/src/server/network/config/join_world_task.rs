//! port: net.minecraft.server.network.config.JoinWorldTask @26.3

use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::configuration::ClientboundFinishConfiguration;

use crate::server::network::connection::ConnRef;

#[derive(Debug, Default)]
pub struct JoinWorldTask;

impl JoinWorldTask {
    pub fn start(&self, conn: &ConnRef) {
        if let Ok(frame) = PreparedFrame::new(&ClientboundFinishConfiguration) {
            conn.send(frame);
        }
    }
}
