//! port: net.minecraft.server.network.ServerConfigurationPacketListenerImpl @26.3

use std::sync::Arc;

use lux_core::ChunkPos;
use lux_core::chat::Component;
use lux_protocol::ConnectionProtocol;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::common::ResourcePackAction;
use lux_protocol::packets::configuration::{
    self, CodeOfConduct, CustomReportDetails, KnownPack, ResourcePackPush,
};
use uuid::Uuid;

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;
use crate::server::minecraft_server::CommonListenerCookie;
use crate::server::network::config::join_world_task::JoinWorldTask;
use crate::server::network::config::prepare_spawn_task::PrepareSpawnTask;
use crate::server::network::config::synchronize_registries_task::SynchronizeRegistriesTask;
use crate::server::network::connection::ConnRef;
use crate::server::network::server_common_packet_listener_impl::{
    handle_keep_alive, keep_connection_alive,
};
use crate::server::packs::vanilla_pack::VanillaPack;

#[derive(Debug)]
pub enum ConfigStage {
    SynchronizeRegistries(SynchronizeRegistriesTask),
    PrepareSpawn(PrepareSpawnTask),
    JoinWorld(JoinWorldTask),
    Finished,
}

#[derive(Debug, Clone)]
pub struct ResourcePackConfig {
    pub id: Uuid,
    pub url: String,
    pub hash: String,
    pub required: bool,
    pub prompt: Option<String>,
}

pub struct ConfigSession {
    pub conn: ConnRef,
    pub cookie: CommonListenerCookie,
    pub stage: ConfigStage,
    pub pending_resource_pack: Option<(Uuid, bool)>,
    pub pending_code_of_conduct: bool,
}

impl std::fmt::Debug for ConfigSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigSession")
            .field("conn_id", &self.conn.id())
            .field("stage", &self.stage)
            .finish()
    }
}

impl ConfigSession {
    // port: net.minecraft.server.network.ServerConfigurationPacketListenerImpl#startConfiguration h=04d7f19d
    pub fn start(conn: ConnRef, cookie: CommonListenerCookie, pack: &VanillaPack) -> Self {
        Self::start_with_extras(conn, cookie, pack, None, None, &[])
    }

    pub fn start_with_extras(
        conn: ConnRef,
        cookie: CommonListenerCookie,
        pack: &VanillaPack,
        resource_pack: Option<&ResourcePackConfig>,
        code_of_conduct: Option<&str>,
        custom_report_details: &[(String, String)],
    ) -> Self {
        conn.suspend_flushing();
        conn.send(pack.config_frames.brand.clone());
        if !custom_report_details.is_empty()
            && let Ok(f) = PreparedFrame::new(&CustomReportDetails {
                details: custom_report_details.to_vec(),
            })
        {
            conn.send(f);
        }
        let mut pending_code_of_conduct = false;
        if let Some(coc) = code_of_conduct
            && !coc.is_empty()
            && let Ok(f) = PreparedFrame::new(&CodeOfConduct {
                code_of_conduct: coc.to_string(),
            })
        {
            conn.send(f);
            pending_code_of_conduct = true;
        }
        let mut pending_resource_pack = None;
        if let Some(rp) = resource_pack
            && !rp.url.is_empty()
            && let Ok(f) = PreparedFrame::new(&ResourcePackPush {
                id: rp.id,
                url: rp.url.clone(),
                hash: rp.hash.clone(),
                required: rp.required,
                prompt: rp.prompt.as_deref().map(Component::literal),
            })
        {
            conn.send(f);
            pending_resource_pack = Some((rp.id, rp.required));
        }
        conn.send(pack.config_frames.enabled_features.clone());
        let task = SynchronizeRegistriesTask {
            requested_packs: pack.offered_packs.clone(),
        };
        task.start(&conn, pack);
        conn.resume_flushing();

        Self {
            conn,
            cookie,
            stage: ConfigStage::SynchronizeRegistries(task),
            pending_resource_pack,
            pending_code_of_conduct,
        }
    }

    pub fn tick(&mut self, now_millis: i64, chunks: &Arc<ShardedChunkStore>, pool: &ComputePool) {
        keep_connection_alive(&self.conn, now_millis, false);
        if let ConfigStage::PrepareSpawn(prep) = &mut self.stage
            && prep.poll_ready(chunks, pool)
        {
            let join = JoinWorldTask;
            join.start(&self.conn);
            self.stage = ConfigStage::JoinWorld(join);
        }
    }

    /// Returns `true` when configuration finished and the player is ready to enter Play.
    pub fn handle_packet(
        &mut self,
        pkt: configuration::Serverbound,
        pack: &VanillaPack,
        chunks: &Arc<ShardedChunkStore>,
        pool: &ComputePool,
        now_millis: i64,
    ) -> bool {
        match pkt {
            configuration::Serverbound::ClientInformation(info) => {
                self.cookie.client_information = info.information;
            }
            configuration::Serverbound::KeepAlive(ka) => {
                handle_keep_alive(&self.conn, ka.id, now_millis);
            }
            configuration::Serverbound::Pong(_) => {}
            configuration::Serverbound::CustomPayload(_) => {}
            configuration::Serverbound::CustomClickAction(_) => {}
            configuration::Serverbound::CookieResponse(_) => {
                self.conn.disconnect(Component::translatable(
                    "multiplayer.disconnect.unexpected_query_response",
                    None,
                    vec![],
                ));
            }
            configuration::Serverbound::SelectKnownPacks(reply) => {
                self.handle_known_packs(reply.known_packs, pack, chunks, pool);
            }
            configuration::Serverbound::FinishConfiguration(_) => {
                if self.pending_code_of_conduct {
                    self.conn.disconnect(Component::translatable(
                        "multiplayer.disconnect.code_of_conduct",
                        None,
                        vec![],
                    ));
                    return false;
                }
                if let Some((_, true)) = self.pending_resource_pack {
                    self.conn.disconnect(Component::translatable(
                        "multiplayer.disconnect.required_texture_pack",
                        None,
                        vec![],
                    ));
                    return false;
                }
                if matches!(self.stage, ConfigStage::JoinWorld(_)) {
                    self.stage = ConfigStage::Finished;
                    self.conn.setup_outbound_protocol(ConnectionProtocol::Play);
                    self.conn.setup_inbound_protocol(ConnectionProtocol::Play);
                    return true;
                }
                self.conn.disconnect(Component::translatable(
                    "multiplayer.disconnect.configuration_error",
                    None,
                    vec![],
                ));
            }
            configuration::Serverbound::ResourcePack(rp) => {
                if let Some((expected_id, required)) = self.pending_resource_pack
                    && rp.id == expected_id
                    && rp.action.is_terminal()
                {
                    if required
                        && matches!(
                            rp.action,
                            ResourcePackAction::Declined
                                | ResourcePackAction::FailedDownload
                                | ResourcePackAction::InvalidUrl
                                | ResourcePackAction::FailedReload
                                | ResourcePackAction::Discarded
                        )
                    {
                        self.conn.disconnect(Component::translatable(
                            "multiplayer.disconnect.required_texture_pack",
                            None,
                            vec![],
                        ));
                    } else {
                        self.pending_resource_pack = None;
                    }
                }
            }
            configuration::Serverbound::AcceptCodeOfConduct(_) => {
                self.pending_code_of_conduct = false;
            }
            configuration::Serverbound::Unhandled { id, .. } => {
                tracing::debug!(packet_id = id, "unhandled configuration packet");
            }
        }
        false
    }

    fn handle_known_packs(
        &mut self,
        selected: Vec<KnownPack>,
        pack: &VanillaPack,
        chunks: &Arc<ShardedChunkStore>,
        pool: &ComputePool,
    ) {
        let ConfigStage::SynchronizeRegistries(sync) = &self.stage else {
            self.conn.disconnect(Component::translatable(
                "multiplayer.disconnect.configuration_error",
                None,
                vec![],
            ));
            return;
        };
        if !sync.handle_response(&self.conn, pack, &selected) {
            return;
        }
        let mut prep = PrepareSpawnTask::new(ChunkPos::ZERO);
        if prep.poll_ready(chunks, pool) {
            let join = JoinWorldTask;
            join.start(&self.conn);
            self.stage = ConfigStage::JoinWorld(join);
        } else {
            self.stage = ConfigStage::PrepareSpawn(prep);
        }
    }
}
