//! port: net.minecraft.server.level.ChunkMap @26.3

use lux_core::{ChunkPos, GameType, Vec3};
use lux_jcompat::IntOpenHashMap;
use lux_protocol::codec::BitSet;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{PlayerInfoRemove, SetChunkCacheCenter};
use lux_protocol::types::player_info::action as pi_action;
use lux_protocol::types::{PlayerInfoEntry, PlayerInfoUpdate};
use uuid::Uuid;

use crate::runtime::entity_dir::ShardedEntityDirectory;
use crate::server::level::chunk_tracking_view::ChunkTrackingView;
use crate::server::level::server_entity::ServerEntity;
use crate::server::level::server_player::ServerPlayer;
use crate::server::network::connection::ConnRef;
use crate::server::network::player_chunk_sender::PlayerChunkSender;
use crate::server::players::player_list::{GLOBAL_TAB_BROADCAST_LIMIT, PLAYER_INFO_BATCH_SIZE};

pub const PLAYER_TRACKING_RANGE_BLOCKS: i32 = 32 * 16; // 512 blocks
const MAX_VIEWED_ENTITIES: usize = 96;
const MAX_VIEWED_ENTITIES_MEGA: usize = 64;

/// Per-viewer entity tracker (`ServerPlayer` owns one inside its region, allowing lock-free
/// parallel cross-region visibility checks via `ShardedEntityDirectory`).
#[derive(Debug, Default)]
pub struct ViewerTracker {
    seen_entities: IntOpenHashMap<ServerEntity>,
    local_tab_uuids: Option<IntOpenHashMap<Uuid>>,
}

impl ViewerTracker {
    pub fn new() -> Self {
        Self::default()
    }

    // port: net.minecraft.server.level.ChunkMap#getPlayerViewDistance h=204d8d4f
    pub fn effective_view_distance(requested: i8, server_view_distance: i32) -> i32 {
        i32::from(requested).clamp(2, server_view_distance.clamp(2, 32))
    }

    pub fn update_for_player(
        &mut self,
        viewer: &ServerPlayer,
        server_view_distance: i32,
        entity_broadcast_pct: i32,
        dir: &ShardedEntityDirectory,
    ) {
        self.update_for_viewer_parts(
            viewer.entity_id(),
            viewer.dim_id,
            viewer.position(),
            viewer.client_info.view_distance,
            viewer.game_mode,
            &viewer.chunk_sender,
            &viewer.conn,
            server_view_distance,
            entity_broadcast_pct,
            dir,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_for_viewer_parts(
        &mut self,
        self_id: i32,
        viewer_dim_id: u16,
        v_pos: Vec3,
        requested_view_distance: i8,
        game_mode: GameType,
        chunk_sender: &PlayerChunkSender,
        conn: &ConnRef,
        server_view_distance: i32,
        entity_broadcast_pct: i32,
        dir: &ShardedEntityDirectory,
    ) {
        self.update_for_viewer_parts_capped(
            self_id,
            viewer_dim_id,
            v_pos,
            requested_view_distance,
            game_mode,
            chunk_sender,
            conn,
            server_view_distance,
            entity_broadcast_pct,
            dir,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_for_viewer_parts_capped(
        &mut self,
        self_id: i32,
        viewer_dim_id: u16,
        v_pos: Vec3,
        requested_view_distance: i8,
        game_mode: GameType,
        chunk_sender: &PlayerChunkSender,
        conn: &ConnRef,
        server_view_distance: i32,
        entity_broadcast_pct: i32,
        dir: &ShardedEntityDirectory,
        max_viewed_override: Option<usize>,
    ) {
        let vd = Self::effective_view_distance(requested_view_distance, server_view_distance);
        let eff_range = (PLAYER_TRACKING_RANGE_BLOCKS * entity_broadcast_pct) / 100;
        let range = f64::from(eff_range.min(vd * 16));
        let range_sq = range * range;

        let viewer_spectator = game_mode == GameType::Spectator;
        let global_players = dir.player_count();
        let max_viewed = if let Some(cap) = max_viewed_override {
            cap
        } else if global_players > 1000 {
            MAX_VIEWED_ENTITIES_MEGA
        } else {
            MAX_VIEWED_ENTITIES
        };

        let visible_snaps = dir.query_range_nearest_capped_arc(
            self_id,
            viewer_dim_id,
            v_pos.x,
            v_pos.z,
            range_sq,
            max_viewed,
            |snap| {
                let broadcast = viewer_spectator || snap.game_mode != GameType::Spectator;
                broadcast && chunk_sender.has_sent_chunk(snap.chunk)
            },
        );

        // Remove entities that left visibility or disconnected (binary search on sorted IDs)
        let mut to_remove = Vec::new();
        for (&id, _) in self.seen_entities.iter() {
            if visible_snaps
                .binary_search_by_key(&id, |s| s.entity_id)
                .is_err()
            {
                to_remove.push(id);
            }
        }
        if !to_remove.is_empty() {
            let mut pkt_ids = Vec::with_capacity(to_remove.len());
            let mut removed_uuids = Vec::new();
            for id in to_remove {
                self.seen_entities.remove(&id);
                pkt_ids.push(lux_protocol::codec::VarInt(id));
                if let Some(tab_map) = &mut self.local_tab_uuids
                    && let Some(uuid) = tab_map.remove(&id)
                {
                    removed_uuids.push(uuid);
                }
            }
            if let Ok(f) = lux_protocol::frame::PreparedFrame::new(
                &lux_protocol::packets::play::RemoveEntities {
                    entity_ids: pkt_ids,
                },
            ) {
                conn.send(f);
            }
            if !removed_uuids.is_empty()
                && let Ok(f) = PreparedFrame::new(&PlayerInfoRemove {
                    profile_ids: removed_uuids,
                })
            {
                conn.send(f);
            }
        }

        let local_player_tab = global_players > GLOBAL_TAB_BROADCAST_LIMIT;
        let mut new_tab_entries = Vec::new();
        if local_player_tab {
            for snap in &visible_snaps {
                if snap.is_player && !self.seen_entities.contains_key(&snap.entity_id) {
                    new_tab_entries.push(PlayerInfoEntry {
                        profile_id: snap.uuid,
                        name: snap.name.to_string(),
                        game_mode: snap.game_mode.get_id(),
                        listed: true,
                        ..Default::default()
                    });
                    self.local_tab_uuids
                        .get_or_insert_with(IntOpenHashMap::new)
                        .insert(snap.entity_id, snap.uuid);
                }
            }
            if !new_tab_entries.is_empty() {
                let mut actions = BitSet::default();
                actions.set(pi_action::ADD_PLAYER, true);
                actions.set(pi_action::UPDATE_GAME_MODE, true);
                actions.set(pi_action::UPDATE_LISTED, true);
                for chunk in new_tab_entries.chunks(PLAYER_INFO_BATCH_SIZE) {
                    if let Ok(f) = PreparedFrame::new(&PlayerInfoUpdate {
                        actions: actions.clone(),
                        entries: chunk.to_vec(),
                    }) {
                        conn.send(f);
                    }
                }
            }
        }
        // Pair new entities or send movement/data updates
        for snap in &visible_snaps {
            if let Some(tracked) = self.seen_entities.get_mut(&snap.entity_id) {
                tracked.send_changes(conn, snap);
            } else {
                ServerEntity::send_pairing(conn, snap);
                self.seen_entities
                    .insert(snap.entity_id, ServerEntity::from_snapshot(snap));
            }
        }
    }

    pub fn clear_all(&mut self, conn: &ConnRef) {
        if self.seen_entities.is_empty() {
            return;
        }
        let ids: Vec<lux_protocol::codec::VarInt> = self
            .seen_entities
            .keys()
            .copied()
            .map(lux_protocol::codec::VarInt)
            .collect();
        self.seen_entities.clear();
        if let Ok(f) =
            lux_protocol::frame::PreparedFrame::new(&lux_protocol::packets::play::RemoveEntities {
                entity_ids: ids,
            })
        {
            conn.send(f);
        }
        if let Some(tab_map) = self.local_tab_uuids.take()
            && !tab_map.is_empty()
        {
            let mut uuids = Vec::with_capacity(tab_map.len());
            for (_, &u) in tab_map.iter() {
                uuids.push(u);
            }
            if let Ok(f) = PreparedFrame::new(&PlayerInfoRemove { profile_ids: uuids }) {
                conn.send(f);
            }
        }
    }
}

/// Updates `player`'s chunk tracking view and emits `set_chunk_cache_center` + `forget_level_chunk`
/// when center or view distance changes (`docs/protocol/04` §10.2).
// port: net.minecraft.server.level.ChunkMap#updateChunkTracking h=8b19804e
pub fn update_player_chunk_view(player: &mut ServerPlayer, server_view_distance: i32) {
    let vd = ViewerTracker::effective_view_distance(
        player.client_info.view_distance,
        server_view_distance,
    );
    let center = player.player.living.entity.chunk_pos();
    let next = ChunkTrackingView::new(center, vd);
    if player.tracking_view == Some(next) {
        return;
    }
    let send_center = player
        .tracking_view
        .is_none_or(|prev| prev.center != center);
    if send_center
        && let Ok(f) = PreparedFrame::new(&SetChunkCacheCenter {
            x: center.x,
            z: center.z,
        })
    {
        player.conn.send(f);
    }
    let prev = player.tracking_view;
    let mut entered = Vec::new();
    let mut dropped = Vec::new();
    ChunkTrackingView::difference(
        prev,
        Some(next),
        |pos: ChunkPos| entered.push(pos),
        |pos: ChunkPos| dropped.push(pos),
    );
    let alive = !player.player.living.entity.removed;
    for pos in entered {
        player.chunk_sender.mark_chunk_pending(pos);
    }
    for pos in dropped {
        player.chunk_sender.drop_chunk(&player.conn, pos, alive);
    }
    player.tracking_view = Some(next);
}

pub fn update_player_chunk_view_with_tickets(
    player: &mut ServerPlayer,
    server_view_distance: i32,
    chunks: &crate::runtime::chunk_store::ShardedChunkStore,
) {
    let vd = ViewerTracker::effective_view_distance(
        player.client_info.view_distance,
        server_view_distance,
    );
    let center = player.player.living.entity.chunk_pos();
    let next = ChunkTrackingView::new(center, vd);
    if player.tracking_view == Some(next) {
        return;
    }
    let send_center = player
        .tracking_view
        .is_none_or(|prev| prev.center != center);
    if send_center
        && let Ok(f) = PreparedFrame::new(&SetChunkCacheCenter {
            x: center.x,
            z: center.z,
        })
    {
        player.conn.send(f);
    }
    let prev = player.tracking_view;
    let mut entered = Vec::new();
    let mut dropped = Vec::new();
    ChunkTrackingView::difference(
        prev,
        Some(next),
        |pos: ChunkPos| entered.push(pos),
        |pos: ChunkPos| dropped.push(pos),
    );
    chunks.update_tickets_batch(&entered, &dropped);
    let alive = !player.player.living.entity.removed;
    for pos in entered {
        player.chunk_sender.mark_chunk_pending(pos);
    }
    for pos in dropped {
        player.chunk_sender.drop_chunk(&player.conn, pos, alive);
    }
    player.tracking_view = Some(next);
}
