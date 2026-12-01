//! port: net.minecraft.server.network.ServerStatusPacketListenerImpl @26.3

use std::sync::{Arc, RwLock};

use lux_game::server::minecraft_server::StatusSnapshot;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::status::{PongResponse, Serverbound, StatusResponse};

use crate::network::connection::ConnHandle;

#[derive(Default)]
pub struct StatusHandler {
    has_requested_status: bool,
}

impl StatusHandler {
    pub fn handle(
        &mut self,
        pkt: Serverbound,
        conn: &ConnHandle,
        status: &Arc<RwLock<StatusSnapshot>>,
    ) -> bool {
        match pkt {
            Serverbound::StatusRequest(_) => {
                if self.has_requested_status {
                    conn.close_silent();
                    return false;
                }
                self.has_requested_status = true;
                let json = status.read().expect("status lock").status_json.clone();
                if let Ok(f) = PreparedFrame::new(&StatusResponse { status: json }) {
                    conn.send_frame(f);
                }
                true
            }
            Serverbound::PingRequest(p) => {
                if let Ok(f) = PreparedFrame::new(&PongResponse { time: p.time }) {
                    conn.send_raw_and_close(f);
                } else {
                    conn.close_silent();
                }
                false
            }
            Serverbound::Unhandled { .. } => {
                conn.close_silent();
                false
            }
        }
    }
}
