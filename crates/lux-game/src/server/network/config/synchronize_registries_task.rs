//! port: net.minecraft.server.network.config.SynchronizeRegistriesTask @26.3

use lux_protocol::packets::configuration::KnownPack;

use crate::server::network::connection::ConnRef;
use crate::server::packs::vanilla_pack::VanillaPack;

#[derive(Debug, Clone)]
pub struct SynchronizeRegistriesTask {
    pub requested_packs: Vec<KnownPack>,
}

impl SynchronizeRegistriesTask {
    pub fn start(&self, conn: &ConnRef, pack: &VanillaPack) {
        conn.send(pack.config_frames.select_known_packs.clone());
    }

    // port: net.minecraft.server.network.config.SynchronizeRegistriesTask#handleResponse h=6b526618
    pub fn handle_response(
        &self,
        conn: &ConnRef,
        pack: &VanillaPack,
        selected: &[KnownPack],
    ) -> bool {
        let frames = pack.registry_frames_for(selected);
        conn.suspend_flushing();
        for frame in frames {
            conn.send(frame);
        }
        conn.send(pack.config_frames.update_tags.clone());
        conn.resume_flushing();
        true
    }
}
