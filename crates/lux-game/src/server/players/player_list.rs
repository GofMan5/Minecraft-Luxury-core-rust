//! port: net.minecraft.server.players.PlayerList @26.3

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use indexmap::IndexMap;
use lux_core::chat::{Component, TranslationArg};
use lux_core::{BlockPos, ChunkPos, GameProfile, GameType, Identifier, ItemStack, Vec3};
use lux_protocol::codec::{BitSet, OptionalVarInt, VarInt};
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{
    ChangeDifficulty, CommonPlayerSpawnInfo, ContainerSetContent, EntityEvent, GameEvent, Login,
    PlayerInfoRemove, PostEffects, SetChunkCacheCenter, SetDefaultSpawnPosition, SetHeldSlot,
    SetTime, SystemChat,
};
use lux_protocol::types::player_info::action as pi_action;
use lux_protocol::types::{PlayerInfoEntry, PlayerInfoUpdate};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::commands::commands::Commands;
use crate::runtime::region::{RegionCoord, RegionMsg, RegionWorld};
use crate::runtime::scheduler::RegionScheduler;
use crate::server::level::server_player::ServerPlayer;
use crate::server::network::connection::{ConnId, ConnRef};
use crate::server::packs::vanilla_pack::VanillaPack;
use crate::world::clock::world_clock::WorldClock;
use crate::world::inventory::player_inventory::PlayerInventory;
use crate::world::level::border::world_border::WorldBorder;
use crate::world::level::storage::player_data_storage::{PlayerDataStorage, PlayerSavedData};

pub const GLOBAL_TAB_BROADCAST_LIMIT: usize = 256;
pub const PLAYER_INFO_BATCH_SIZE: usize = 128;

static NEXT_ENTITY_ID: AtomicI32 = AtomicI32::new(1);

pub fn next_entity_id() -> i32 {
    NEXT_ENTITY_ID.fetch_add(1, Ordering::Relaxed)
}

/// Global metadata for a connected player tracked by `PlayerList` for tab list, chat, status,
/// and duplicate-login checks.
#[derive(Clone)]
pub struct ListedPlayer {
    pub conn_id: ConnId,
    pub entity_id: i32,
    pub profile: GameProfile,
    pub conn: ConnRef,
    pub game_mode: GameType,
    pub permission_level: u8,
    pub allows_listing: bool,
    pub show_hat: bool,
    pub last_sent_latency: i32,
    pub was_globally_listed: bool,
}

impl ListedPlayer {
    pub fn to_info_entry(&self) -> PlayerInfoEntry {
        PlayerInfoEntry {
            profile_id: self.profile.id,
            name: self.profile.name.clone(),
            properties: self.profile.properties.clone(),
            chat_session: None,
            game_mode: self.game_mode.get_id(),
            listed: true,
            latency: self.conn.common().latency(),
            display_name: None,
            list_order: 0,
            show_hat: self.show_hat,
        }
    }
}

/// Global player list (`net.minecraft.server.players.PlayerList`).
#[derive(Default)]
pub struct PlayerList {
    pub players: IndexMap<Uuid, ListedPlayer>,
    pub by_conn: IndexMap<ConnId, Uuid>,
    pub max_players: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub latency_tick_counter: i32,
}

impl PlayerList {
    pub fn new(max_players: i32, view_distance: i32, simulation_distance: i32) -> Self {
        Self {
            players: IndexMap::new(),
            by_conn: IndexMap::new(),
            max_players,
            view_distance,
            simulation_distance,
            latency_tick_counter: 0,
        }
    }

    pub fn count(&self) -> usize {
        self.players.len()
    }

    pub fn get_by_uuid(&self, uuid: &Uuid) -> Option<&ListedPlayer> {
        self.players.get(uuid)
    }

    pub fn get_by_conn(&self, conn_id: ConnId) -> Option<&ListedPlayer> {
        let uuid = self.by_conn.get(&conn_id)?;
        self.players.get(uuid)
    }

    // port: net.minecraft.server.players.PlayerList#canPlayerLogin h=6652d6c8
    pub fn can_player_login(
        &self,
        _addr: SocketAddr,
        profile: &GameProfile,
        operators: &[Uuid],
    ) -> Result<(), Box<Component>> {
        let is_op = operators.contains(&profile.id);
        if !is_op && self.players.len() as i32 >= self.max_players {
            return Err(Box::new(Component::translatable(
                "multiplayer.disconnect.server_full",
                None,
                vec![],
            )));
        }
        Ok(())
    }

    pub fn can_player_login_with_admin(
        &self,
        addr: SocketAddr,
        profile: &GameProfile,
        operators: &[Uuid],
        admin: &crate::server::players::admin_lists::AdminListsState,
    ) -> Result<(), Box<Component>> {
        if let Some(ban) = admin.user_bans.get(&profile.id) {
            return Err(Box::new(Component::literal(format!(
                "You are banned from this server.\nReason: {}",
                ban.reason
            ))));
        }
        if let Some(ip_ban) = admin.is_ip_banned(addr.ip()) {
            return Err(Box::new(Component::literal(format!(
                "Your IP address is banned from this server.\nReason: {}",
                ip_ban.reason
            ))));
        }
        let is_op = operators.contains(&profile.id) || admin.op_level(&profile.id) > 0;
        if admin.whitelist_enabled && !is_op && !admin.whitelist.contains_key(&profile.id) {
            return Err(Box::new(Component::translatable(
                "multiplayer.disconnect.not_whitelisted",
                None,
                vec![],
            )));
        }
        let bypasses = is_op || admin.bypasses_player_limit(&profile.id);
        if !bypasses && self.players.len() as i32 >= self.max_players {
            return Err(Box::new(Component::translatable(
                "multiplayer.disconnect.server_full",
                None,
                vec![],
            )));
        }
        Ok(())
    }

    pub fn kick_duplicates(&mut self, uuid: Uuid) -> usize {
        let mut kicked = 0;
        if let Some(existing) = self.players.get(&uuid) {
            existing.conn.disconnect(Component::translatable(
                "multiplayer.disconnect.duplicate_login",
                None,
                vec![],
            ));
            kicked += 1;
        }
        kicked
    }

    pub fn broadcast_all(&self, frame: &PreparedFrame) {
        for p in self.players.values() {
            p.conn.send(frame.clone());
        }
    }

    pub fn broadcast_others(&self, exclude_uuid: Uuid, frame: &PreparedFrame) {
        for (uuid, p) in &self.players {
            if *uuid != exclude_uuid {
                p.conn.send(frame.clone());
            }
        }
    }

    pub fn tick_latency(&mut self) {
        self.latency_tick_counter += 1;
        if self.latency_tick_counter < 600 {
            return;
        }
        self.latency_tick_counter = 0;
        if self.players.is_empty() || self.players.len() > GLOBAL_TAB_BROADCAST_LIMIT {
            return;
        }
        let mut actions = BitSet::default();
        actions.set(pi_action::UPDATE_LATENCY, true);
        let mut entries = Vec::with_capacity(self.players.len());
        for p in self.players.values_mut() {
            let lat = p.conn.common().latency();
            p.last_sent_latency = lat;
            entries.push(PlayerInfoEntry {
                profile_id: p.profile.id,
                latency: lat,
                ..Default::default()
            });
        }
        for chunk in entries.chunks(PLAYER_INFO_BATCH_SIZE) {
            if let Ok(frame) = PreparedFrame::new(&PlayerInfoUpdate {
                actions: actions.clone(),
                entries: chunk.to_vec(),
            }) {
                self.broadcast_all(&frame);
            }
        }
    }

    pub fn remove(&mut self, uuid: Uuid, entity_id: i32, name: &str) {
        self.remove_for_conn(None, uuid, entity_id, name);
    }

    /// Removes `uuid` from `PlayerList`, ignoring stale disconnect events whose `conn_id`
    /// no longer matches an active duplicate reconnect.
    pub fn remove_for_conn(
        &mut self,
        expected_conn_id: Option<ConnId>,
        uuid: Uuid,
        entity_id: i32,
        name: &str,
    ) {
        if let Some(cid) = expected_conn_id {
            self.by_conn.swap_remove(&cid);
            if let Some(cur) = self.players.get(&uuid)
                && cur.conn_id != cid
            {
                return;
            }
        }
        if let Some(removed) = self.players.swap_remove(&uuid) {
            self.by_conn.swap_remove(&removed.conn_id);
            if self.players.len() > GLOBAL_TAB_BROADCAST_LIMIT {
                if removed.was_globally_listed {
                    let rm_ent = PreparedFrame::new(&lux_protocol::packets::play::RemoveEntities {
                        entity_ids: vec![VarInt(entity_id)],
                    })
                    .ok();
                    let rm_info = PreparedFrame::new(&PlayerInfoRemove {
                        profile_ids: vec![uuid],
                    })
                    .ok();
                    for p in self.players.values() {
                        if p.was_globally_listed {
                            if let Some(ref f) = rm_ent {
                                p.conn.send(f.clone());
                            }
                            if let Some(ref f) = rm_info {
                                p.conn.send(f.clone());
                            }
                        }
                    }
                }
                return;
            }

            if removed.was_globally_listed {
                let left_msg = ServerPlayer::yellow_message(
                    "multiplayer.player.left",
                    vec![Component::literal(name)],
                );
                if let Ok(f) = PreparedFrame::new(&SystemChat {
                    content: left_msg,
                    overlay: false,
                }) {
                    self.broadcast_all(&f);
                }
            }
            if let Ok(f) = PreparedFrame::new(&lux_protocol::packets::play::RemoveEntities {
                entity_ids: vec![VarInt(entity_id)],
            }) {
                self.broadcast_all(&f);
            }
            if let Ok(f) = PreparedFrame::new(&PlayerInfoRemove {
                profile_ids: vec![uuid],
            }) {
                self.broadcast_all(&f);
            }
        }
    }
}

/// `BiomeManager.obfuscateSeed`: Guava SHA-256 over 8 LE bytes -> first 8 bytes LE as i64.
pub fn obfuscate_seed(seed: i64) -> i64 {
    let digest = Sha256::digest(seed.to_le_bytes());
    let mut first8 = [0u8; 8];
    first8.copy_from_slice(&digest[..8]);
    i64::from_le_bytes(first8)
}

fn all_player_info_actions() -> BitSet {
    let mut bs = BitSet::default();
    for i in 0..pi_action::COUNT {
        bs.set(i, true);
    }
    bs
}

/// Places a newly configured player into the world, emitting the exact 24-step join sequence
/// (`docs/protocol/03-play-join.md` §4 & §21) and handing ownership to the spawn `RegionWorld`.
#[allow(clippy::too_many_arguments)]
// port: net.minecraft.server.players.PlayerList#placeNewPlayer h=4cf929c6
/// (dim_id, dimension_identifier, dimension_type_id, sea_level, is_flat)
pub type DimensionJoinInfo = (u16, Identifier, i32, i32, bool);

#[allow(clippy::too_many_arguments)]
pub fn place_new_player(
    player_list: &mut PlayerList,
    scheduler: &RegionScheduler,
    region_shift: u8,
    conn: ConnRef,
    profile: GameProfile,
    client_info: lux_protocol::packets::common::ClientInformation,
    transferred: bool,
    spawn_pos: Vec3,
    default_mode: GameType,
    difficulty: lux_protocol::packets::play::Difficulty,
    online_mode: bool,
    world_seed: i64,
    operators: &[Uuid],
    commands: &Commands,
    clock: &WorldClock,
    border: &WorldBorder,
    tick_rate: &crate::commands::tick_rate::SharedTickRateManager,
    scoreboard: &crate::world::scores::scoreboard::SharedScoreboard,
    bossbars: &crate::world::scores::bossbar::SharedBossBars,
    gamerules: &crate::world::level::gamerules::SharedGameRules,
    pack: &VanillaPack,
    server_data_packet: Option<&lux_protocol::packets::play::ServerData>,
    player_storage: Option<&PlayerDataStorage>,
) {
    place_new_player_in_dimensions(
        player_list,
        scheduler,
        region_shift,
        conn,
        profile,
        client_info,
        transferred,
        spawn_pos,
        default_mode,
        difficulty,
        online_mode,
        world_seed,
        operators,
        commands,
        clock,
        border,
        tick_rate,
        scoreboard,
        bossbars,
        gamerules,
        pack,
        server_data_packet,
        player_storage,
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn place_new_player_in_dimensions(
    player_list: &mut PlayerList,
    scheduler: &RegionScheduler,
    region_shift: u8,
    conn: ConnRef,
    profile: GameProfile,
    client_info: lux_protocol::packets::common::ClientInformation,
    transferred: bool,
    spawn_pos: Vec3,
    default_mode: GameType,
    difficulty: lux_protocol::packets::play::Difficulty,
    online_mode: bool,
    world_seed: i64,
    operators: &[Uuid],
    commands: &Commands,
    clock: &WorldClock,
    border: &WorldBorder,
    tick_rate: &crate::commands::tick_rate::SharedTickRateManager,
    scoreboard: &crate::world::scores::scoreboard::SharedScoreboard,
    bossbars: &crate::world::scores::bossbar::SharedBossBars,
    gamerules: &crate::world::level::gamerules::SharedGameRules,
    pack: &VanillaPack,
    server_data_packet: Option<&lux_protocol::packets::play::ServerData>,
    player_storage: Option<&PlayerDataStorage>,
    dim_resolver: Option<&dyn Fn(&str) -> DimensionJoinInfo>,
) {
    let eid = next_entity_id();
    let saved_data: Option<PlayerSavedData> =
        player_storage.and_then(|st| st.load(profile.id).ok().flatten());
    let initial_pos = saved_data.as_ref().map_or(spawn_pos, |d| d.pos);
    let initial_yaw = saved_data.as_ref().map_or(0.0, |d| d.y_rot);
    let initial_pitch = saved_data.as_ref().map_or(0.0, |d| d.x_rot);
    let initial_mode = saved_data.as_ref().map_or(default_mode, |d| d.game_mode);
    let (dim_id, spawn_dim, dim_type, sea_level, is_flat) = match (&saved_data, dim_resolver) {
        (Some(d), Some(resolve)) if d.dimension != "minecraft:overworld" => resolve(&d.dimension),
        _ => (0, Identifier::vanilla("overworld"), 0, -63, true),
    };

    let perm_level = if operators.contains(&profile.id) {
        4
    } else {
        0
    };
    let show_hat = (client_info.model_customisation & (1 << 6)) != 0;
    let allows_listing = client_info.allows_listing;
    let uuid = profile.id;
    let name = profile.name.clone();

    let mut sp = ServerPlayer::new(
        eid,
        profile.clone(),
        initial_pos,
        initial_mode,
        perm_level,
        client_info,
        conn.clone(),
    );
    sp.dim_id = dim_id;
    sp.dimension = spawn_dim.clone();
    sp.player.living.entity.y_rot = initial_yaw;
    sp.player.living.entity.x_rot = initial_pitch;
    sp.player.skin_parts = sp.client_info.model_customisation;
    sp.player.main_hand = sp.client_info.main_hand;
    if let Some(ref d) = saved_data {
        sp.player.living.health = d.health;
        sp.player.food_level = d.food_level;
        sp.player.inventory = PlayerInventory::from_nbt(&d.inventory, d.selected_slot);
        sp.player.selected_slot = sp.player.inventory.selected;
    }

    let player_uuid = profile.id;
    let global_broadcast = player_list.players.len() < GLOBAL_TAB_BROADCAST_LIMIT;
    let listed = ListedPlayer {
        conn_id: conn.id(),
        entity_id: eid,
        profile,
        conn: conn.clone(),
        game_mode: initial_mode,
        permission_level: perm_level,
        allows_listing,
        show_hat,
        last_sent_latency: conn.common().latency(),
        was_globally_listed: global_broadcast,
    };

    let existing_entries: Vec<PlayerInfoEntry> = if global_broadcast {
        player_list
            .players
            .values()
            .filter(|p| p.was_globally_listed)
            .map(ListedPlayer::to_info_entry)
            .collect()
    } else {
        Vec::new()
    };
    let joiner_entry = listed.to_info_entry();

    conn.suspend_flushing();

    let send = |pkt_res: Result<PreparedFrame, _>| {
        if let Ok(f) = pkt_res {
            conn.send(f);
        }
    };

    // 1. login
    send(PreparedFrame::new(&Login {
        player_id: eid,
        hardcore: false,
        levels: vec![
            Identifier::vanilla("overworld"),
            Identifier::vanilla("the_nether"),
            Identifier::vanilla("the_end"),
        ],
        max_players: player_list.max_players,
        chunk_radius: player_list.view_distance,
        simulation_distance: player_list.simulation_distance,
        reduced_debug_info: false,
        show_death_screen: true,
        do_limited_crafting: false,
        spawn_info: CommonPlayerSpawnInfo {
            dimension_type: dim_type,
            dimension: spawn_dim,
            seed: obfuscate_seed(world_seed),
            game_type: initial_mode,
            previous_game_type: OptionalVarInt(None),
            is_debug: false,
            is_flat,
            last_death_location: None,
            portal_cooldown: 0,
            sea_level,
        },
        online_mode,
        enforces_secure_chat: false,
    }));

    // 2. change_difficulty
    send(PreparedFrame::new(&ChangeDifficulty {
        difficulty,
        locked: false,
    }));

    // 3. player_abilities
    send(PreparedFrame::new(&sp.player.abilities.to_packet()));

    // 4. set_held_slot
    send(PreparedFrame::new(&SetHeldSlot {
        slot: i32::from(sp.player.selected_slot),
    }));

    // 5. update_recipes + recipe_book_add + advancements
    conn.send(pack.play_frames.update_recipes.clone());
    conn.send(pack.play_frames.recipe_book_add.clone());
    if sp.advancements.is_empty() {
        sp.advancements.mark_initial_sent();
        conn.send(pack.play_frames.advancements_full.clone());
    } else {
        send(PreparedFrame::new(
            &sp.advancements.full_sync_packet(&pack.advancements),
        ));
    }

    // 6. entity_event (op level)
    send(PreparedFrame::new(&EntityEvent {
        entity_id: eid,
        event_id: 24 + perm_level as i8,
    }));

    // 7. commands
    conn.send(commands.packet_frame(perm_level));

    // 10. system_chat joined -> existing players BEFORE inserting joiner
    if global_broadcast {
        let joined_msg = ServerPlayer::yellow_message(
            "multiplayer.player.joined",
            vec![Component::literal(&name)],
        );
        if let Ok(joined_frame) = PreparedFrame::new(&SystemChat {
            content: joined_msg,
            overlay: false,
        }) {
            player_list.broadcast_all(&joined_frame);
        }
    }

    // 11. player_position (initial teleport id = 1)
    sp.teleport(initial_pos, initial_yaw, initial_pitch);

    // 12. server_data (if not transferred)
    if !transferred && let Some(sd) = server_data_packet {
        send(PreparedFrame::new(sd));
    }

    // Insert into global PlayerList
    player_list.by_conn.insert(conn.id(), uuid);
    player_list.players.insert(uuid, listed);

    let all_actions = all_player_info_actions();
    // 13. existing players -> joiner (batched so tab lists stay below `MAX_FRAME_BODY`)
    for batch in existing_entries.chunks(PLAYER_INFO_BATCH_SIZE) {
        send(PreparedFrame::new(&PlayerInfoUpdate {
            actions: all_actions.clone(),
            entries: batch.to_vec(),
        }));
    }
    // 14. joiner -> everyone (or joiner self-entry only above global broadcast cap)
    if let Ok(joiner_info) = PreparedFrame::new(&PlayerInfoUpdate {
        actions: all_actions,
        entries: vec![joiner_entry],
    }) {
        if global_broadcast {
            player_list.broadcast_all(&joiner_info);
        } else {
            conn.send(joiner_info);
        }
    }

    // 15. initialize_border
    send(PreparedFrame::new(&border.to_initialize_packet()));

    // 16. set_time (full sync)
    send(PreparedFrame::new(&SetTime {
        game_time: clock.game_time,
        clocks: vec![(VarInt(0), clock.network_state())],
    }));

    // 17. set_default_spawn_position
    send(PreparedFrame::new(&SetDefaultSpawnPosition {
        pos: lux_protocol::packets::play::GlobalPos {
            dimension: Identifier::vanilla("overworld"),
            pos: BlockPos::new(
                lux_jcompat::mth::floor(spawn_pos.x),
                lux_jcompat::mth::floor(spawn_pos.y),
                lux_jcompat::mth::floor(spawn_pos.z),
            ),
        },
        yaw: 0.0,
        pitch: 0.0,
    }));

    // 19. game_event 13 (LEVEL_CHUNKS_LOAD_START)
    send(PreparedFrame::new(&GameEvent {
        event: 13,
        param: 0.0,
    }));

    // 20-21. ticking_state / ticking_step
    let tr = tick_rate.snapshot();
    send(PreparedFrame::new(
        &lux_protocol::packets::play::TickingState {
            tick_rate: tr.tick_rate,
            is_frozen: tr.frozen,
        },
    ));
    send(PreparedFrame::new(
        &lux_protocol::packets::play::TickingStep {
            tick_steps: tr.frozen_ticks_to_run.max(0) as i32,
        },
    ));

    // Scoreboard, bossbars & gamerules join sync (M7)
    {
        let sb = scoreboard.inner.read().expect("sb join lock");
        for pkt in sb.sync_packets_for_join() {
            match pkt {
                lux_protocol::packets::play::Clientbound::SetPlayerTeam(t) => {
                    send(PreparedFrame::new(&t));
                }
                lux_protocol::packets::play::Clientbound::SetObjective(o) => {
                    send(PreparedFrame::new(&o));
                }
                lux_protocol::packets::play::Clientbound::SetDisplayObjective(d) => {
                    send(PreparedFrame::new(&d));
                }
                lux_protocol::packets::play::Clientbound::SetScore(s) => {
                    send(PreparedFrame::new(&s));
                }
                _ => {}
            }
        }
    }
    {
        let bb = bossbars.inner.read().expect("bb join lock");
        for bar in bb.bars.values() {
            if bar.visible && bar.players.contains(&player_uuid) {
                send(PreparedFrame::new(&bar.add_packet()));
            }
        }
    }
    send(PreparedFrame::new(
        &lux_protocol::packets::play::GameRuleValues {
            values: gamerules.wire_entries(),
        },
    ));

    // 22. set_chunk_cache_center
    let spawn_chunk = ChunkPos::new(
        lux_jcompat::mth::floor(initial_pos.x) >> 4,
        lux_jcompat::mth::floor(initial_pos.z) >> 4,
    );
    send(PreparedFrame::new(&SetChunkCacheCenter {
        x: spawn_chunk.x,
        z: spawn_chunk.z,
    }));

    // 23. post_effects
    send(PreparedFrame::new(&PostEffects {
        effects: Vec::new(),
    }));

    // 24. container_set_content (window 0, 46 slots)
    let win0_items = sp.containers.snapshot_slots(&sp.player.inventory);
    if win0_items.iter().any(|s| !s.is_empty()) {
        sp.containers.last_sent_slots = win0_items.clone();
    }
    send(PreparedFrame::new(&ContainerSetContent {
        container_id: 0,
        state_id: sp.containers.state_id,
        items: win0_items,
        carried_item: ItemStack::empty(),
    }));
    sp.sync_health();
    sp.sync_experience();

    conn.resume_flushing();

    // Transfer player ownership to its spawn RegionWorld BEFORE switching IO thread's route.
    let mut sp = sp;
    sp.next_play_seq = conn.common().current_play_seq() + 1;
    let coord = RegionCoord::from_chunk_dim(dim_id, spawn_chunk, region_shift);
    if global_broadcast {
        tracing::info!(
            player = %sp.name(),
            entity_id = eid,
            dim = %sp.dimension,
            x = lux_jcompat::mth::floor(initial_pos.x),
            y = lux_jcompat::mth::floor(initial_pos.y),
            z = lux_jcompat::mth::floor(initial_pos.z),
            "Player joined the game"
        );
    }
    scheduler.send_to_region(coord, RegionMsg::SpawnPlayer(Box::new(sp)));
    conn.common()
        .set_region_dim(coord.dim_id, coord.rx, coord.rz);

    // Keep reference to RegionWorld type clean
    let _ = std::mem::size_of::<Arc<RegionWorld>>();
    let _ = TranslationArg::Str(String::new());
}
