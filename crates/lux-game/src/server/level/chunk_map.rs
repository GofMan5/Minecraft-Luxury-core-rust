//! port: net.minecraft.server.level.ChunkMap @26.3

use lux_core::{ChunkPos, GameType};
use lux_jcompat::IntOpenHashMap;

use crate::runtime::entity_dir::ShardedEntityDirectory;
use crate::server::level::chunk_tracking_view::ChunkTrackingView;
use crate::server::level::server_entity::ServerEntity;
use crate::server::level::server_player::ServerPlayer;
use crate::server::network::connection::ConnRef;

pub const PLAYER_TRACKING_RANGE_BLOCKS: i32 = 32 * 16; // 512 blocks

/// Per-viewer entity tracker (`ServerPlayer` owns one inside its region, allowing lock-free
/// parallel cross-region visibility checks via `ShardedEntityDirectory`).
#[derive(Debug, Default)]
pub struct ViewerTracker {
    seen_entities: IntOpenHashMap<ServerEntity>,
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
        let vd =
            Self::effective_view_distance(viewer.client_info.view_distance, server_view_distance);
        let eff_range = (PLAYER_TRACKING_RANGE_BLOCKS * entity_broadcast_pct) / 100;
        let range = f64::from(eff_range.min(vd * 16));
        let range_sq = range * range;

        let self_id = viewer.entity_id();
        let v_pos = viewer.position();
        let viewer_spectator = viewer.game_mode == GameType::Spectator;

        let candidates = dir.query_range_sorted_arc(self_id, v_pos.x, v_pos.z, range_sq);

        let mut visible_snaps = Vec::with_capacity(candidates.len());
        for snap in candidates {
            let broadcast = viewer_spectator || snap.game_mode != GameType::Spectator;
            if !broadcast || !viewer.chunk_sender.has_sent_chunk(snap.chunk) {
                continue;
            }
            visible_snaps.push(snap);
        }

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
            for id in to_remove {
                self.seen_entities.remove(&id);
                pkt_ids.push(lux_protocol::codec::VarInt(id));
            }
            if let Ok(f) = lux_protocol::frame::PreparedFrame::new(
                &lux_protocol::packets::play::RemoveEntities {
                    entity_ids: pkt_ids,
                },
            ) {
                viewer.conn.send(f);
            }
        }

        // Pair new entities or send movement/data updates
        for snap in &visible_snaps {
            if let Some(tracked) = self.seen_entities.get_mut(&snap.entity_id) {
                tracked.send_changes(&viewer.conn, snap);
            } else {
                ServerEntity::send_pairing(&viewer.conn, snap);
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
        && let Ok(f) = lux_protocol::frame::PreparedFrame::new(
            &lux_protocol::packets::play::SetChunkCacheCenter {
                x: center.x,
                z: center.z,
            },
        )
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
    let prev = player.tracking_view;
    update_player_chunk_view(player, server_view_distance);
    let next = player.tracking_view;
    if prev != next {
        ChunkTrackingView::difference(
            prev,
            next,
            |pos| chunks.add_ticket(pos),
            |pos| {
                chunks.remove_ticket(pos);
            },
        );
    }
}
