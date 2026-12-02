//! port: net.minecraft.server.level.ServerPlayer @26.3

use indexmap::IndexSet;
use lux_core::chat::{Component, TextColor};
use lux_core::{ChunkPos, GameProfile, GameType, Identifier, ItemStack, Vec3};
use lux_data::builtin_registries::ENTITY_TYPE;
use lux_jcompat::mth;
use lux_protocol::codec::OptionalVarInt;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::common::ClientInformation;
use lux_protocol::packets::play::{
    self, AcceptTeleportation, CommonPlayerSpawnInfo, ContainerSetSlot, DamageEvent, GameEvent,
    HurtAnimation, PlayerCombatKill, PlayerPosition, PositionMoveRotation, RecipeBookAdd,
    RecipeBookRemove, RemoveMobEffect, Respawn, SetDefaultSpawnPosition, SetExperience, SetHealth,
    UpdateAttributes, UpdateMobEffect,
};

use crate::advancements::{AdvancementRewards, AdvancementTree, PlayerAdvancements};
use crate::runtime::chunk_store::{ChunkBlockReader, ShardedChunkStore};
use crate::runtime::entity_dir::EntitySnapshot;
use crate::server::level::chunk_map::ViewerTracker;
use crate::server::level::chunk_tracking_view::ChunkTrackingView;
use crate::server::level::server_player_game_mode::{BlockActionEffects, ServerPlayerGameMode};
use crate::server::network::connection::ConnRef;
use crate::server::network::player_chunk_sender::PlayerChunkSender;
use crate::stats::StatsCounter;
use crate::world::entity::damage_source::{DamageKind, DamageSource};
use crate::world::entity::entity::{Entity, flags as entity_flags};
use crate::world::entity::living_entity::HurtOutcome;
use crate::world::entity::mob_effect::MobEffectInstance;
use crate::world::entity::player::player::Player;
use crate::world::inventory::container_menu::ContainerState;
use crate::world::item::crafting::RecipeBook;
use crate::world::level::storage::loot::{LootLibrary, LootParams, LootRng};

const MAX_HORIZONTAL_COORD: f64 = 3.0E7;
const MAX_VERTICAL_COORD: f64 = 2.0E7;

#[derive(Debug)]
pub struct TickThrottler {
    pub increment: i32,
    pub threshold: i32,
    pub count: i32,
}

impl TickThrottler {
    pub fn new(increment: i32, threshold: i32) -> Self {
        Self {
            increment,
            threshold,
            count: 0,
        }
    }

    pub fn tick(&mut self) {
        if self.count > 0 {
            self.count -= 1;
        }
    }

    pub fn check_and_increment(&mut self) -> bool {
        self.count += self.increment;
        self.count > self.threshold
    }
}

/// Connected player entity & network state (`ServerPlayer` + `ServerGamePacketListenerImpl` state).
pub struct ServerPlayer {
    pub player: Player,
    pub conn: ConnRef,
    pub game_mode: GameType,
    pub previous_game_mode: Option<GameType>,
    pub permission_level: u8,
    pub client_info: ClientInformation,
    pub chunk_sender: PlayerChunkSender,
    pub tracking_view: Option<ChunkTrackingView>,
    pub viewer_tracker: ViewerTracker,
    pub container_state_id: i32,
    pub containers: ContainerState,
    pub game_mode_ctrl: ServerPlayerGameMode,
    pub dim_id: u16,
    pub dimension: Identifier,

    // Client-loaded gate (03 §17.1)
    pub client_loaded_timeout_timer: i32,
    pub waiting_for_respawn: bool,

    // Teleport confirmation (03 §10)
    pub awaiting_teleport: i32,
    pub awaiting_teleport_time: i32,
    pub awaiting_position_from_client: Option<Vec3>,
    pub last_good_pos: Vec3,
    pub first_good_pos: Vec3,

    // Movement checks (03 §17.2)
    pub tick_count_conn: i32,
    pub received_move_packet_count: i32,
    pub known_move_packet_count: i32,
    pub received_position_this_client_tick: bool,
    pub client_is_floating: bool,
    pub above_ground_tick_count: i32,

    // Spam throttlers (05 §3.4)
    pub chat_spam_throttler: TickThrottler,
    pub command_spam_throttler: TickThrottler,

    // Double-tick verification counters (ARCHITECTURE §5.2)
    pub entity_ticks: u64,
    pub connection_do_ticks: u64,

    // M8 Survival progression
    pub enchantment_seed: i64,
    pub stats: StatsCounter,
    pub advancements: PlayerAdvancements,
    pub unlocked_recipes: IndexSet<Identifier>,
    pub seen_advancement_tab: Option<Identifier>,
    pub portal_cooldown: i32,
    pub ping_ms: i32,
    pub recipe_book_settings: [bool; 8],
    pub spawn_point: Option<lux_core::BlockPos>,
    pub pending_reconfigure: bool,
    pub next_play_seq: u64,
    pub reordered_packets: std::collections::BTreeMap<u64, play::Serverbound>,
    pub last_pub_snapshot: Option<std::sync::Arc<crate::runtime::entity_dir::EntitySnapshot>>,
}

impl std::fmt::Debug for ServerPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerPlayer")
            .field("entity_id", &self.entity_id())
            .field("name", &self.name())
            .field("game_mode", &self.game_mode)
            .finish()
    }
}

impl ServerPlayer {
    pub fn new(
        entity_id: i32,
        profile: GameProfile,
        pos: Vec3,
        mode: GameType,
        permission_level: u8,
        client_info: ClientInformation,
        conn: ConnRef,
    ) -> Self {
        let uuid_seed = (profile.id.as_u128() as i64) ^ ((profile.id.as_u128() >> 64) as i64);
        Self {
            player: Player::new(entity_id, profile, pos, mode),
            conn,
            game_mode: mode,
            previous_game_mode: None,
            permission_level,
            client_info,
            chunk_sender: PlayerChunkSender::new(),
            tracking_view: None,
            viewer_tracker: ViewerTracker::new(),
            container_state_id: 1,
            containers: ContainerState::new(),
            game_mode_ctrl: ServerPlayerGameMode::default(),
            dim_id: 0,
            dimension: Identifier::vanilla("overworld"),
            client_loaded_timeout_timer: 60,
            waiting_for_respawn: false,
            awaiting_teleport: 0,
            awaiting_teleport_time: 0,
            awaiting_position_from_client: None,
            last_good_pos: pos,
            first_good_pos: pos,
            tick_count_conn: 0,
            received_move_packet_count: 0,
            known_move_packet_count: 0,
            received_position_this_client_tick: false,
            client_is_floating: false,
            above_ground_tick_count: 0,
            chat_spam_throttler: TickThrottler::new(20, 200),
            command_spam_throttler: TickThrottler::new(20, 200),
            entity_ticks: 0,
            connection_do_ticks: 0,
            enchantment_seed: uuid_seed,
            stats: StatsCounter::default(),
            advancements: PlayerAdvancements::default(),
            unlocked_recipes: IndexSet::new(),
            seen_advancement_tab: None,
            portal_cooldown: 0,
            ping_ms: 0,
            recipe_book_settings: [false; 8],
            spawn_point: None,
            pending_reconfigure: false,
            next_play_seq: 1,
            reordered_packets: std::collections::BTreeMap::new(),
            last_pub_snapshot: None,
        }
    }

    pub fn entity_id(&self) -> i32 {
        self.player.living.entity.id
    }

    pub fn uuid(&self) -> uuid::Uuid {
        self.player.profile.id
    }

    pub fn name(&self) -> &str {
        &self.player.profile.name
    }

    pub fn position(&self) -> Vec3 {
        self.player.living.entity.pos
    }

    pub fn has_client_loaded(&self) -> bool {
        !self.waiting_for_respawn && self.client_loaded_timeout_timer <= 0
    }

    pub fn set_client_loaded(&mut self) {
        self.client_loaded_timeout_timer = 0;
        self.waiting_for_respawn = false;
    }

    pub fn snapshot(&self) -> EntitySnapshot {
        let e = &self.player.living.entity;
        EntitySnapshot {
            entity_id: e.id,
            uuid: self.player.profile.id,
            name: std::borrow::Cow::Owned(self.player.profile.name.clone()),
            is_player: true,
            entity_type_id: ENTITY_TYPE.id("minecraft:player").unwrap_or(0),
            extra_data: 0,
            dim_id: self.dim_id,
            pos: e.pos,
            delta_movement: e.delta_movement,
            y_rot: e.y_rot,
            x_rot: e.x_rot,
            y_head_rot: self.player.living.y_head_rot,
            on_ground: e.on_ground,
            shared_flags: e.shared_flags,
            pose: e.pose,
            skin_parts: self.player.skin_parts,
            main_hand: self.player.main_hand,
            game_mode: self.game_mode,
            health: self.player.living.health,
            experience_level: self.player.experience_level,
            tags: e.tags.clone(),
            custom_name: e.custom_name.clone(),
            sim_data: std::sync::Arc::from([]),
            sim_data_version: 0,
            chunk: e.chunk_pos(),
            conn_id: self.conn.id(),
            conn: Some(self.conn.clone()),
            pairing_packets: std::sync::OnceLock::new(),
        }
    }

    pub fn update_viewers(
        &mut self,
        server_view_distance: i32,
        entity_broadcast_pct: i32,
        dir: &crate::runtime::entity_dir::ShardedEntityDirectory,
    ) {
        self.update_viewers_capped(server_view_distance, entity_broadcast_pct, dir, None);
    }

    pub fn update_viewers_capped(
        &mut self,
        server_view_distance: i32,
        entity_broadcast_pct: i32,
        dir: &crate::runtime::entity_dir::ShardedEntityDirectory,
        max_viewed_override: Option<usize>,
    ) {
        self.viewer_tracker.update_for_viewer_parts_capped(
            self.player.living.entity.id,
            self.dim_id,
            self.player.living.entity.pos,
            self.client_info.view_distance,
            self.game_mode,
            &self.chunk_sender,
            &self.conn,
            server_view_distance,
            entity_broadcast_pct,
            dir,
            max_viewed_override,
        );
    }

    pub fn tick_game_mode(&mut self, chunks: &ShardedChunkStore) -> BlockActionEffects {
        let held = self.player.held_item();
        self.game_mode_ctrl.tick_state(
            self.player.living.entity.id,
            held,
            self.player.living.entity.on_ground,
            chunks,
        )
    }

    /// Publishes an updated snapshot to `dir` ONLY when pose, flags, health, mode, or chunk
    /// actually changed, eliminating per-tick shard & player directory writes for idle players.
    pub fn publish_snapshot(&mut self, dir: &crate::runtime::entity_dir::ShardedEntityDirectory) {
        let e = &self.player.living.entity;
        if let Some(prev) = &self.last_pub_snapshot
            && prev.dim_id == self.dim_id
            && prev.pos == e.pos
            && prev.delta_movement == e.delta_movement
            && prev.y_rot == e.y_rot
            && prev.x_rot == e.x_rot
            && prev.y_head_rot == self.player.living.y_head_rot
            && prev.on_ground == e.on_ground
            && prev.shared_flags == e.shared_flags
            && prev.pose == e.pose
            && prev.skin_parts == self.player.skin_parts
            && prev.main_hand == self.player.main_hand
            && prev.game_mode == self.game_mode
            && (prev.health - self.player.living.health).abs() <= 1.0e-5
            && prev.experience_level == self.player.experience_level
            && prev.custom_name == e.custom_name
            && prev.tags == e.tags
        {
            return;
        }
        let arc = std::sync::Arc::new(self.snapshot());
        dir.upsert_arc(std::sync::Arc::clone(&arc));
        self.last_pub_snapshot = Some(arc);
    }

    // port: net.minecraft.server.level.ServerPlayer#tick h=ba306b27
    pub fn tick(&mut self) -> (Vec<i32>, bool, bool) {
        let out = self.player.tick_player();
        self.entity_ticks += 1;
        if self.client_loaded_timeout_timer > 0 {
            self.client_loaded_timeout_timer -= 1;
        }
        out
    }

    // port: net.minecraft.server.level.ServerPlayer#doTick h=3ffb7606
    pub fn do_tick(&mut self) {
        self.tick_count_conn = self.tick_count_conn.wrapping_add(1);
        self.connection_do_ticks += 1;
        self.known_move_packet_count = self.received_move_packet_count;
        self.chat_spam_throttler.tick();
        self.command_spam_throttler.tick();

        if let Some(target) = self.awaiting_position_from_client
            && self
                .tick_count_conn
                .wrapping_sub(self.awaiting_teleport_time)
                > 20
        {
            self.teleport(
                target,
                self.player.living.entity.y_rot,
                self.player.living.entity.x_rot,
            );
        }

        if self.client_is_floating
            && !self.player.abilities.mayfly
            && self.game_mode != GameType::Spectator
        {
            self.above_ground_tick_count += 1;
            if self.above_ground_tick_count > 80 {
                self.conn.disconnect(Component::translatable(
                    "multiplayer.disconnect.flying",
                    None,
                    vec![],
                ));
            }
        } else {
            self.above_ground_tick_count = 0;
        }
    }

    pub fn send_system_message(&self, msg: Component, overlay: bool) {
        if let Ok(f) = PreparedFrame::new(&lux_protocol::packets::play::SystemChat {
            content: msg,
            overlay,
        }) {
            self.conn.send(f);
        }
    }

    pub fn set_game_mode(&mut self, mode: GameType) {
        if self.game_mode == mode {
            return;
        }
        self.previous_game_mode = Some(self.game_mode);
        self.game_mode = mode;
        self.player.abilities.apply_game_mode(mode);
        if let Ok(f) = PreparedFrame::new(&GameEvent {
            event: 3,
            param: mode.get_id() as f32,
        }) {
            self.conn.send(f);
        }
        if let Ok(f) = PreparedFrame::new(&self.player.abilities.to_packet()) {
            self.conn.send(f);
        }
    }

    // port: net.minecraft.server.network.ServerGamePacketListenerImpl#teleport(double,double,double,float,float) h=98a1096e
    pub fn teleport(&mut self, pos: Vec3, y_rot: f32, x_rot: f32) {
        self.awaiting_teleport_time = self.tick_count_conn;
        self.awaiting_teleport = if self.awaiting_teleport == i32::MAX {
            0
        } else {
            self.awaiting_teleport + 1
        };
        if self.awaiting_teleport == 0 {
            self.awaiting_teleport = 1;
        }
        self.awaiting_position_from_client = Some(pos);
        self.player.living.entity.pos = pos;
        self.player.living.entity.y_rot = y_rot;
        self.player.living.entity.x_rot = x_rot;
        self.player.living.y_head_rot = y_rot;
        self.last_good_pos = pos;
        self.first_good_pos = pos;
        self.send_teleport_packet(pos, y_rot, x_rot, 0);
    }

    fn send_teleport_packet(&self, pos: Vec3, y_rot: f32, x_rot: f32, relatives: i32) {
        if let Ok(f) = PreparedFrame::new(&PlayerPosition {
            id: self.awaiting_teleport,
            change: PositionMoveRotation {
                position: [pos.x, pos.y, pos.z],
                delta_movement: [0.0, 0.0, 0.0],
                y_rot,
                x_rot,
            },
            relatives,
        }) {
            self.conn.send(f);
        }
    }

    // port: net.minecraft.server.network.ServerGamePacketListenerImpl#handleAcceptTeleportPacket h=50b599b5
    pub fn handle_accept_teleportation(&mut self, pkt: AcceptTeleportation) {
        if pkt.id != self.awaiting_teleport {
            return;
        }
        let Some(target) = self.awaiting_position_from_client else {
            self.conn.disconnect(Component::translatable(
                "multiplayer.disconnect.invalid_player_movement",
                None,
                vec![],
            ));
            return;
        };
        if !Self::is_valid_pos([pkt.x, pkt.y, pkt.z], pkt.y_rot, pkt.x_rot) {
            self.conn.disconnect(Component::translatable(
                "multiplayer.disconnect.invalid_player_movement",
                None,
                vec![],
            ));
            return;
        }
        self.player.living.entity.pos = target;
        self.player.living.entity.on_ground = false;
        self.last_good_pos = target;
        self.first_good_pos = target;
        self.awaiting_position_from_client = None;
    }

    pub fn is_valid_pos(pos: [f64; 3], y_rot: f32, x_rot: f32) -> bool {
        pos.iter().all(|v| v.is_finite()) && y_rot.is_finite() && x_rot.is_finite()
    }

    pub fn clamp_pos(pos: [f64; 3]) -> Vec3 {
        Vec3::new(
            pos[0].clamp(-MAX_HORIZONTAL_COORD, MAX_HORIZONTAL_COORD),
            pos[1].clamp(-MAX_VERTICAL_COORD, MAX_VERTICAL_COORD),
            pos[2].clamp(-MAX_HORIZONTAL_COORD, MAX_HORIZONTAL_COORD),
        )
    }

    /// Processes `move_player_*` packet (`03-play-join` §17.2) + Mojang `"moved wrongly"`
    /// collision re-simulation and landing fall damage calculation (`Option<f32>`).
    pub fn handle_move(
        &mut self,
        new_pos: Option<[f64; 3]>,
        new_rot: Option<(f32, f32)>,
        on_ground: bool,
        horizontal_collision: bool,
        chunks: Option<&ShardedChunkStore>,
    ) -> Option<f32> {
        if let Some(store) = chunks {
            let mut reader = ChunkBlockReader::new(store);
            self.handle_move_with_reader(
                new_pos,
                new_rot,
                on_ground,
                horizontal_collision,
                Some(&mut reader),
            )
        } else {
            self.handle_move_with_reader(new_pos, new_rot, on_ground, horizontal_collision, None)
        }
    }

    /// Processes `move_player_*` using a pre-warmed `ChunkBlockReader` cache.
    pub fn handle_move_with_reader(
        &mut self,
        new_pos: Option<[f64; 3]>,
        new_rot: Option<(f32, f32)>,
        on_ground: bool,
        horizontal_collision: bool,
        reader: Option<&mut ChunkBlockReader<'_>>,
    ) -> Option<f32> {
        if !self.has_client_loaded() || self.player.living.dead {
            return None;
        }
        if let Some(p) = new_pos {
            let (yr, xr) = new_rot.unwrap_or((0.0, 0.0));
            if !Self::is_valid_pos(p, yr, xr) {
                self.conn.disconnect(Component::translatable(
                    "multiplayer.disconnect.invalid_player_movement",
                    None,
                    vec![],
                ));
                return None;
            }
            if self.received_position_this_client_tick {
                self.conn.disconnect(Component::translatable(
                    "multiplayer.disconnect.invalid_player_movement",
                    None,
                    vec![],
                ));
                return None;
            }
            self.received_position_this_client_tick = true;
            self.received_move_packet_count += 1;
        } else if let Some((yr, xr)) = new_rot
            && (!yr.is_finite() || !xr.is_finite())
        {
            self.conn.disconnect(Component::translatable(
                "multiplayer.disconnect.invalid_player_movement",
                None,
                vec![],
            ));
            return None;
        }

        // First server tick reset
        if self.tick_count_conn == 0 {
            let pos = self.player.living.entity.pos;
            self.last_good_pos = pos;
            self.first_good_pos = pos;
        }

        if let Some((yr, xr)) = new_rot {
            self.player.living.entity.y_rot = yr;
            self.player.living.entity.x_rot = xr;
            self.player.living.y_head_rot = yr;
        }

        if self.awaiting_position_from_client.is_some() {
            // While awaiting teleport confirmation, only rotation applies (03 §10).
            return None;
        }

        let mut fall_damage: Option<f32> = None;
        let was_on_ground = self.player.living.entity.on_ground;

        if let Some(p) = new_pos {
            let target = Self::clamp_pos(p);
            let prev = self.player.living.entity.pos;
            let dx = target.x - prev.x;
            let dy = target.y - prev.y;
            let dz = target.z - prev.z;
            let dist_sq = dx * dx + dy * dy + dz * dz;
            let mut packets = self.received_move_packet_count - self.known_move_packet_count;
            if !(1..=5).contains(&packets) {
                packets = 1;
            }
            let limit = if self
                .player
                .living
                .entity
                .get_shared_flag(entity_flags::FALL_FLYING)
            {
                300.0
            } else {
                100.0
            };
            if !self.player.abilities.instabuild
                && self.game_mode != GameType::Spectator
                && dist_sq > limit * f64::from(packets)
            {
                let back = self.last_good_pos;
                self.teleport(
                    back,
                    self.player.living.entity.y_rot,
                    self.player.living.entity.x_rot,
                );
                return None;
            }

            // Mojang "moved wrongly" voxel re-simulation check (0.0625 = 0.25^2)
            let mut accepted = target;
            if !self.player.abilities.instabuild
                && !self.player.abilities.mayfly
                && self.game_mode != GameType::Spectator
                && let Some(r) = reader
            {
                let start_bb = self.player.living.entity.bounding_box();
                let delta_vec = Vec3::new(dx, dy, dz);
                let store = r.store();
                if store.has_noise_generator() {
                    let sweep = start_bb.expand_towards_vec(&delta_vec).inflate(1.0e-3);
                    let min_cx = mth::floor(sweep.min_x) >> 4;
                    let max_cx = mth::floor(sweep.max_x) >> 4;
                    let min_cz = mth::floor(sweep.min_z) >> 4;
                    let max_cz = mth::floor(sweep.max_z) >> 4;
                    for cx in min_cx..=max_cx {
                        for cz in min_cz..=max_cz {
                            if store.is_generating(ChunkPos::new(cx, cz)) {
                                // Destination chunk is actively generating off-tick: hold position for
                                // this tick instead of stalling the region thread on GeneratingSlot::wait().
                                return None;
                            }
                        }
                    }
                }
                let step_h = self
                    .player
                    .living
                    .attributes
                    .get_value("minecraft:step_height");
                let resolved = Entity::collide_movement_with_reader(
                    start_bb,
                    delta_vec,
                    step_h,
                    was_on_ground,
                    r,
                );
                let rem_x = dx - resolved.x;
                let rem_y = dy - resolved.y;
                let rem_z = dz - resolved.z;
                let err_sq = rem_x * rem_x + rem_y * rem_y + rem_z * rem_z;
                if err_sq > 0.0625 {
                    let back = self.last_good_pos;
                    self.teleport(
                        back,
                        self.player.living.entity.y_rot,
                        self.player.living.entity.x_rot,
                    );
                    return None;
                }
                accepted = Vec3::new(
                    prev.x + resolved.x,
                    prev.y + resolved.y,
                    prev.z + resolved.z,
                );
            }

            let step_dy = accepted.y - prev.y;
            if step_dy < 0.0 && !self.player.abilities.flying {
                self.player.living.entity.fall_distance -= step_dy;
            }
            self.player.living.entity.pos = accepted;
            self.last_good_pos = accepted;
            self.client_is_floating = dy >= -0.03125
                && !on_ground
                && self.game_mode != GameType::Creative
                && self.game_mode != GameType::Spectator
                && !self.player.abilities.mayfly;
        }

        self.player.living.entity.on_ground = on_ground;
        self.player.living.entity.horizontal_collision = horizontal_collision;
        if on_ground {
            let fall = self.player.living.entity.fall_distance;
            self.player.living.entity.fall_distance = 0.0;
            if fall > 0.0
                && !self.player.abilities.invulnerable
                && self.game_mode != GameType::Creative
                && self.game_mode != GameType::Spectator
            {
                let safe = self
                    .player
                    .living
                    .attributes
                    .get_value("minecraft:safe_fall_distance");
                let mult = self
                    .player
                    .living
                    .attributes
                    .get_value("minecraft:fall_damage_multiplier");
                let raw = mth::ceil((fall - safe) * mult);
                if raw > 0 {
                    fall_damage = Some(raw as f32);
                }
            }
        } else if self.player.abilities.flying {
            self.player.living.entity.fall_distance = 0.0;
        }
        fall_damage
    }

    pub fn update_options(&mut self, info: ClientInformation) {
        self.client_info = info.clone();
        self.player.skin_parts = info.model_customisation;
        self.player.main_hand = info.main_hand;
    }

    pub fn display_name_component(&self) -> Component {
        Component::literal(self.name())
    }

    pub fn sync_inventory_slots(&mut self, win0_slots: &[usize]) {
        for &s in win0_slots {
            if self.containers.container_id == 0 {
                self.containers.state_id = (self.containers.state_id % 32767) + 1;
                let stack = self.containers.get_slot(&self.player.inventory, s);
                if self.containers.last_sent_slots.is_empty() && !stack.is_empty() {
                    self.containers.last_sent_slots = vec![ItemStack::empty(); 46];
                }
                if s < self.containers.last_sent_slots.len() {
                    self.containers.last_sent_slots[s] = stack.clone();
                }
                if let Ok(f) = PreparedFrame::new(&ContainerSetSlot {
                    container_id: 0,
                    state_id: self.containers.state_id,
                    slot: s as i16,
                    item_stack: stack,
                }) {
                    self.conn.send(f);
                }
            }
        }
        if self.containers.container_id != 0 {
            self.containers
                .broadcast_changes(&self.player.inventory, &self.conn);
        }
    }

    pub fn sync_health(&self) {
        if let Ok(f) = PreparedFrame::new(&SetHealth {
            health: self.player.living.health,
            food: self.player.food_level,
            saturation: self.player.saturation,
        }) {
            self.conn.send(f);
        }
    }

    pub fn sync_experience(&self) {
        if let Ok(f) = PreparedFrame::new(&SetExperience {
            experience_progress: self.player.experience_progress,
            experience_level: self.player.experience_level,
            total_experience: self.player.total_experience,
        }) {
            self.conn.send(f);
        }
    }

    pub fn sync_attributes(&mut self) {
        let dirty = self.player.living.attributes.take_dirty_snapshots();
        if !dirty.is_empty()
            && let Ok(f) = PreparedFrame::new(&UpdateAttributes {
                entity_id: self.entity_id(),
                attributes: dirty,
            })
        {
            self.conn.send(f);
        }
    }

    pub fn send_effect_add(&self, inst: &MobEffectInstance) {
        if let Ok(f) = PreparedFrame::new(&UpdateMobEffect {
            entity_id: self.entity_id(),
            effect: inst.effect_id,
            amplifier: inst.amplifier,
            duration_ticks: inst.duration,
            flags: inst.flags_byte(),
        }) {
            self.conn.send(f);
        }
    }

    pub fn send_effect_remove(&self, effect_id: i32) {
        if let Ok(f) = PreparedFrame::new(&RemoveMobEffect {
            entity_id: self.entity_id(),
            effect: effect_id,
        }) {
            self.conn.send(f);
        }
    }

    /// Applies typed `DamageSource` to this player, emitting `HurtAnimation`, `DamageEvent`,
    /// `SetHealth`, and (when fatal) `PlayerCombatKill`. Returns `(outcome, dropped_items)`.
    pub fn apply_damage_and_notify(
        &mut self,
        source: &DamageSource,
        amount: f32,
        entity_dir: &crate::runtime::entity_dir::ShardedEntityDirectory,
        view_distance: i32,
    ) -> (HurtOutcome, Vec<ItemStack>) {
        let invuln = self.player.abilities.invulnerable
            || self.game_mode == GameType::Creative
            || self.game_mode == GameType::Spectator;
        let outcome = self.player.living.apply_damage(source, amount, invuln);
        if !outcome.applied {
            return (outcome, Vec::new());
        }

        self.sync_health();

        let eid = self.entity_id();
        let pos = self.position();
        let range = f64::from(view_distance.clamp(2, 32) * 16);
        let hurt_frame = if outcome.send_hurt_anim {
            PreparedFrame::new(&HurtAnimation {
                id: eid,
                yaw: self.player.living.entity.y_rot,
            })
            .ok()
        } else {
            None
        };
        if let Some(f) = &hurt_frame {
            self.conn.send(f.clone());
        }
        let dmg_frame = PreparedFrame::new(&DamageEvent {
            entity_id: eid,
            source_type: source.kind.fallback_wire_id(),
            source_cause_id: OptionalVarInt(source.causing_entity_id),
            source_direct_id: OptionalVarInt(source.direct_entity_id),
            source_position: source.source_pos.map(|p| [p.x, p.y, p.z]),
        })
        .ok();
        if let Some(f) = &dmg_frame {
            self.conn.send(f.clone());
        }
        if hurt_frame.is_some() || dmg_frame.is_some() {
            entity_dir.for_each_in_range(eid, self.dim_id, pos.x, pos.z, range * range, |v| {
                if let Some(c) = &v.conn {
                    if let Some(f) = &hurt_frame {
                        c.send(f.clone());
                    }
                    if let Some(f) = &dmg_frame {
                        c.send(f.clone());
                    }
                }
            });
        }

        let mut drops = Vec::new();
        if outcome.fatal {
            drops = self.player.inventory.drop_all();
            self.containers
                .send_full_state(&self.player.inventory, &self.conn);
            let msg = match &source.attacker_name {
                Some(att) => Component::literal(format!("{} was slain by {att}", self.name())),
                None => match source.kind {
                    DamageKind::Fall => {
                        Component::literal(format!("{} fell from a high place", self.name()))
                    }
                    DamageKind::Explosion | DamageKind::PlayerExplosion => {
                        Component::literal(format!("{} blew up", self.name()))
                    }
                    DamageKind::GenericKill => {
                        Component::literal(format!("{} was killed", self.name()))
                    }
                    _ => Component::literal(format!("{} died", self.name())),
                },
            };
            if let Ok(f) = PreparedFrame::new(&PlayerCombatKill {
                player_id: eid,
                message: msg.clone(),
            }) {
                self.conn.send(f);
            }
        }
        (outcome, drops)
    }

    pub fn perform_respawn(&mut self, spawn_pos: Vec3, world_seed: i64) {
        self.player.living.dead = false;
        self.player.living.health = self.player.living.max_health;
        self.player.living.invulnerable_time = 20;
        self.player.living.entity.fall_distance = 0.0;
        self.player.living.entity.delta_movement = Vec3::ZERO;
        let cleared = self.player.living.clear_effects();
        for id in cleared {
            self.send_effect_remove(id);
        }
        self.player.food_level = 20;
        self.player.saturation = 5.0;
        self.player.exhaustion = 0.0;
        self.waiting_for_respawn = false;

        if let Ok(f) = PreparedFrame::new(&Respawn {
            spawn_info: CommonPlayerSpawnInfo {
                dimension_type: 0,
                dimension: Identifier::vanilla("overworld"),
                seed: world_seed,
                game_type: self.game_mode,
                previous_game_type: OptionalVarInt(self.previous_game_mode.map(GameType::get_id)),
                is_debug: false,
                is_flat: true,
                last_death_location: None,
                portal_cooldown: 0,
                sea_level: -63,
            },
            data_to_keep: 0,
        }) {
            self.conn.send(f);
        }

        self.teleport(spawn_pos, 0.0, 0.0);
        if let Ok(f) = PreparedFrame::new(&SetDefaultSpawnPosition {
            pos: lux_protocol::packets::play::GlobalPos {
                dimension: Identifier::vanilla("overworld"),
                pos: lux_core::BlockPos::new(
                    mth::floor(spawn_pos.x),
                    mth::floor(spawn_pos.y),
                    mth::floor(spawn_pos.z),
                ),
            },
            yaw: 0.0,
            pitch: 0.0,
        }) {
            self.conn.send(f);
        }
        if let Ok(f) = PreparedFrame::new(&GameEvent {
            event: 13,
            param: 0.0,
        }) {
            self.conn.send(f);
        }
        self.sync_health();
        self.sync_experience();
        self.containers
            .send_full_state(&self.player.inventory, &self.conn);
    }

    pub fn yellow_message(key: &str, args: Vec<Component>) -> Component {
        let t_args = args
            .into_iter()
            .map(|c| lux_core::chat::TranslationArg::Component(Box::new(c)))
            .collect();
        Component::translatable(key, None, t_args).with_color(TextColor::YELLOW)
    }

    pub fn sync_dirty_stats(&mut self) {
        if let Some(pkt) = self.stats.drain_dirty_packet()
            && let Ok(f) = PreparedFrame::new(&pkt)
        {
            self.conn.send(f);
        }
    }

    pub fn sync_advancements_delta(&mut self, tree: &AdvancementTree) {
        if let Some(pkt) = self.advancements.drain_delta_packet(tree)
            && let Ok(f) = PreparedFrame::new(&pkt)
        {
            self.conn.send(f);
        }
    }

    pub fn grant_recipes(&mut self, recipes: &RecipeBook, ids: &[Identifier]) -> usize {
        let full = recipes.to_recipe_book_add_packet(false);
        let all_ids = recipes.all_recipe_ids();
        let mut added_entries = Vec::new();
        let mut count = 0usize;
        for id in ids {
            if self.unlocked_recipes.insert(id.clone()) {
                count += 1;
                if let Some(idx) = all_ids.iter().position(|r| r == id)
                    && let Some(entry) = full.entries.iter().find(|e| e.id == idx as i32)
                {
                    added_entries.push(entry.clone());
                }
            }
        }
        if !added_entries.is_empty()
            && let Ok(f) = PreparedFrame::new(&RecipeBookAdd {
                entries: added_entries,
                replace: false,
            })
        {
            self.conn.send(f);
        }
        count
    }

    pub fn revoke_recipes(&mut self, recipes: &RecipeBook, ids: &[Identifier]) -> usize {
        let all_ids = recipes.all_recipe_ids();
        let mut removed = Vec::new();
        let mut count = 0usize;
        for id in ids {
            if self.unlocked_recipes.shift_remove(id) {
                count += 1;
                if let Some(idx) = all_ids.iter().position(|r| r == id) {
                    removed.push(idx as i32);
                }
            }
        }
        if !removed.is_empty()
            && let Ok(f) = PreparedFrame::new(&RecipeBookRemove { recipes: removed })
        {
            self.conn.send(f);
        }
        count
    }

    pub fn apply_advancement_rewards(
        &mut self,
        completed: Vec<(String, AdvancementRewards)>,
        tree: &AdvancementTree,
        recipes: &RecipeBook,
        loot: &LootLibrary,
    ) {
        if completed.is_empty() {
            return;
        }
        let mut xp_added = false;
        let mut rng = LootRng::seeded(
            self.enchantment_seed,
            lux_core::BlockPos::ZERO,
            self.entity_ticks + 1,
        );
        for (_adv_id, rew) in completed {
            if rew.experience > 0 {
                self.player.add_experience(rew.experience);
                xp_added = true;
            }
            if !rew.recipes.is_empty() {
                self.grant_recipes(recipes, &rew.recipes);
            }
            for loot_id in rew.loot {
                let drops = loot.roll_table(&loot_id.to_string(), &LootParams::default(), &mut rng);
                for mut d in drops {
                    self.player.inventory.add(&mut d);
                }
            }
        }
        if xp_added {
            self.sync_experience();
        }
        self.sync_advancements_delta(tree);
    }

    pub fn check_inventory_advancements(
        &mut self,
        tree: &AdvancementTree,
        recipes: &RecipeBook,
        loot: &LootLibrary,
    ) {
        let mut completed = Vec::new();
        for i in 0..36 {
            let st = self.player.inventory.get_inv_slot(i).clone();
            if !st.is_empty() {
                completed.extend(self.advancements.on_inventory_changed(tree, &st));
            }
        }
        self.apply_advancement_rewards(completed, tree, recipes, loot);
    }
}
