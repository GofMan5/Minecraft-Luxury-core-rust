//! port: net.minecraft.server.MinecraftServer @26.3

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, mpsc};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use lux_core::chat::Component;
use lux_core::{BlockPos, ChunkPos, GameProfile, GameType, ItemStack, Vec3};
use lux_protocol::codec::BitSet;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::common::ClientInformation;
use lux_protocol::packets::play::{self, Difficulty, ServerData, SetTime, SystemChat};
use lux_protocol::types::player_info::action as pi_action;
use lux_protocol::types::{PlayerInfoEntry, PlayerInfoUpdate};
use serde_json::json;
use uuid::Uuid;

use crate::commands::command_source_stack::{AdvancementMode, CommandRuntime, CommandSourceStack};
use crate::commands::commands::Commands;
use crate::commands::functions::SharedFunctionManager;
use crate::commands::tick_rate::SharedTickRateManager;
use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;
use crate::runtime::entity_dir::ShardedEntityDirectory;
use crate::runtime::region::{
    GlobalEvent, RegionConfig, RegionCoord, RegionMsg, ServerMetrics, ThreadingMode,
};
use crate::runtime::scheduler::RegionScheduler;
use crate::server::level::server_level::ServerLevel;
use crate::server::network::connection::{
    ConnId, ConnRef, NetworkTick, ServerboundPacket, TaskQueue,
};
use crate::server::network::server_configuration_packet_listener_impl::{
    ConfigSession, ResourcePackConfig,
};
use crate::server::network::server_game_packet_listener_impl::monotonic_millis;
use crate::server::network::signed_chat::SharedSignedChat;
use crate::server::packs::vanilla_pack::{PackError, VanillaPack};
use crate::server::players::admin_lists::SharedAdminState;
use crate::server::players::player_list::{PlayerList, place_new_player_in_dimensions};
use crate::world::level::block::block_entities::BlockEntityDataModel;
use crate::world::level::chunk::storage::region_file::CompressionMode;
use crate::world::level::gamerules::SharedGameRules;
use crate::world::level::saveddata::maps::SharedMapStorage;
use crate::world::level::storage::command_storage::SharedCommandStorage;
use crate::world::scores::bossbar::SharedBossBars;
use crate::world::scores::scoreboard::SharedScoreboard;

const TICK_DURATION: Duration = Duration::from_millis(50);

/// What the game needs from `server.properties` (`DedicatedServerProperties`, M1 subset).
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub motd: String,
    pub max_players: i32,
    pub online_mode: bool,
    pub network_compression_threshold: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub accepts_transfers: bool,
    pub gamemode: GameType,
    pub difficulty: Difficulty,
    pub hide_online_players: bool,
    pub rate_limit: i32,
    pub operators: Vec<Uuid>,
    pub enable_status: bool,
    pub prevent_proxy_connections: bool,
    pub entity_broadcast_range_percentage: i32,
    pub level_name: String,
    pub world_dir: Option<PathBuf>,
    pub region_compression: CompressionMode,
    pub autosave_interval_ticks: u64,
    pub world_seed: i64,
    pub use_noise_worldgen: bool,
    pub status_favicon: Option<String>,
    pub status_favicon_bytes: Option<bytes::Bytes>,
    pub white_list: bool,
    pub enforce_whitelist: bool,
    pub enforce_secure_profile: bool,
    pub resource_pack: Option<ResourcePackConfig>,
    pub code_of_conduct: Option<String>,
    pub custom_report_details: Vec<(String, String)>,
    pub max_tick_time_ms: i64,
    pub pvp: bool,
    pub allow_nether: bool,
    pub enable_command_block: bool,
    pub spawn_protection: i32,
    pub op_permission_level: u8,
    pub function_permission_level: u8,
    pub require_resource_pack: bool,
    pub threading: RegionConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            motd: "A Minecraft Server".to_string(),
            max_players: 20,
            online_mode: false,
            network_compression_threshold: 256,
            view_distance: 10,
            simulation_distance: 10,
            accepts_transfers: false,
            gamemode: GameType::Creative,
            difficulty: Difficulty::Normal,
            hide_online_players: false,
            rate_limit: 0,
            operators: Vec::new(),
            enable_status: true,
            prevent_proxy_connections: false,
            entity_broadcast_range_percentage: 100,
            level_name: "world".to_string(),
            world_dir: None,
            region_compression: CompressionMode::Zlib,
            autosave_interval_ticks: 6000,
            world_seed: 0,
            use_noise_worldgen: false,
            status_favicon: None,
            status_favicon_bytes: None,
            white_list: false,
            enforce_whitelist: false,
            enforce_secure_profile: false,
            resource_pack: None,
            code_of_conduct: None,
            custom_report_details: Vec::new(),
            max_tick_time_ms: 60_000,
            pvp: true,
            allow_nether: true,
            enable_command_block: false,
            spawn_protection: 0,
            op_permission_level: 4,
            function_permission_level: 2,
            require_resource_pack: false,
            threading: RegionConfig::default(),
        }
    }
}

// port: net.minecraft.server.network.CommonListenerCookie h=1e0863ed
#[derive(Debug, Clone)]
pub struct CommonListenerCookie {
    pub game_profile: GameProfile,
    pub latency: i32,
    pub client_information: ClientInformation,
    pub transferred: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerState {
    Starting,
    Running,
    Stopping,
    Stopped,
}

/// Lock-free read snapshot for SLP status pings on Tokio IO threads.
#[derive(Debug, Clone)]
pub struct StatusSnapshot {
    pub status_json: serde_json::Value,
    pub online_players: i32,
    pub max_players: i32,
    pub motd: String,
}

struct RuntimeBridge {
    chunks: Arc<ShardedChunkStore>,
    entity_dir: Arc<ShardedEntityDirectory>,
    commands: Arc<Commands>,
    scoreboard: Arc<SharedScoreboard>,
    bossbars: Arc<SharedBossBars>,
    gamerules: Arc<SharedGameRules>,
    storage: Arc<SharedCommandStorage>,
    tick_manager: Arc<SharedTickRateManager>,
    functions: Arc<SharedFunctionManager>,
    pack: Arc<RwLock<Arc<VanillaPack>>>,
    world_seed: i64,
    game_time: Arc<AtomicI64>,
    day_time: Arc<AtomicI64>,
    weather: Arc<Mutex<(bool, bool, i32)>>,
    weather_state: Arc<Mutex<crate::world::level::weather::WeatherState>>,
    world_border: Arc<Mutex<crate::world::level::border::world_border::WorldBorder>>,
    player_dimensions: Arc<Mutex<IndexMap<Uuid, lux_core::Identifier>>>,
    dimensions: Arc<RwLock<IndexMap<lux_core::Identifier, Arc<ShardedChunkStore>>>>,
    dragon_fight:
        Arc<Mutex<Option<crate::world::level::dimension::end_dragon_fight::EndDragonFight>>>,
    global_tx: mpsc::Sender<GlobalEvent>,
    scheduler: OnceLock<Arc<RegionScheduler>>,
    stop_flag: Arc<AtomicBool>,
    admin: SharedAdminState,
    chat_sessions: SharedSignedChat,
    autosave_enabled: Arc<AtomicBool>,
    difficulty_locked: Arc<AtomicBool>,
    world_dir: Option<std::path::PathBuf>,
    region_compression: CompressionMode,
    precompress_chunks: bool,
    network_compression_threshold: i32,
    world_spawn_pos: Vec3,
    operators: Vec<Uuid>,
    pvp_enabled: bool,
    allow_nether: bool,
    enable_command_block: bool,
    spawn_protection: i32,
    op_permission_level: u8,
    function_permission_level: u8,
    require_resource_pack: bool,
    max_players: i32,
    view_distance: i32,
    region_shift: u8,
}

impl CommandRuntime for RuntimeBridge {
    fn entity_dir(&self) -> &ShardedEntityDirectory {
        &self.entity_dir
    }

    fn chunks(&self) -> &ShardedChunkStore {
        &self.chunks
    }

    fn scoreboard(&self) -> &SharedScoreboard {
        &self.scoreboard
    }

    fn bossbars(&self) -> &SharedBossBars {
        &self.bossbars
    }

    fn gamerules(&self) -> &SharedGameRules {
        &self.gamerules
    }

    fn storage(&self) -> &SharedCommandStorage {
        &self.storage
    }

    fn tick_manager(&self) -> &SharedTickRateManager {
        &self.tick_manager
    }

    fn functions(&self) -> &SharedFunctionManager {
        &self.functions
    }

    fn dispatcher(&self) -> Option<&Commands> {
        Some(&self.commands)
    }

    fn world_seed(&self) -> i64 {
        self.world_seed
    }

    fn world_time(&self) -> (i64, i64) {
        (
            self.game_time.load(Ordering::Relaxed),
            self.day_time.load(Ordering::Relaxed),
        )
    }

    fn set_world_time(&self, day_time: Option<i64>, add_time: Option<i64>) {
        if let Some(d) = day_time {
            self.day_time.store(d, Ordering::Relaxed);
        }
        if let Some(a) = add_time {
            self.day_time.fetch_add(a, Ordering::Relaxed);
        }
    }

    fn set_weather(&self, rain: bool, thunder: bool, clear_ticks: i32) {
        *self.weather.lock().expect("weather lock") = (rain, thunder, clear_ticks);
        self.weather_state
            .lock()
            .expect("weather_state lock")
            .set(rain, thunder, clear_ticks);
        if let Ok(f) = PreparedFrame::new(&play::GameEvent {
            event: if rain { 2 } else { 1 },
            param: 0.0,
        }) {
            self.broadcast_global_packet(f);
        }
        if let Ok(f) = PreparedFrame::new(&play::GameEvent {
            event: 7,
            param: if rain { 1.0 } else { 0.0 },
        }) {
            self.broadcast_global_packet(f);
        }
        if let Ok(f) = PreparedFrame::new(&play::GameEvent {
            event: 8,
            param: if thunder { 1.0 } else { 0.0 },
        }) {
            self.broadcast_global_packet(f);
        }
    }

    fn broadcast_system_chat(&self, msg: Component) {
        let _ = self
            .global_tx
            .send(GlobalEvent::BroadcastSystemChat(Box::new(msg)));
    }

    fn broadcast_global_packet(&self, frame: PreparedFrame) {
        let _ = self.global_tx.send(GlobalEvent::BroadcastPacket(frame));
    }

    fn send_packet_to_uuid(&self, uuid: Uuid, frame: PreparedFrame) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(uuid)
            && let Some(conn) = &snap.conn
        {
            conn.send(frame);
        } else {
            let _ = self
                .global_tx
                .send(GlobalEvent::SendPacketToUuid { uuid, frame });
        }
    }

    fn send_to_conn(&self, conn_id: ConnId, msg: Component) {
        if let Some(snap) = self.entity_dir.find_player_by_conn(conn_id)
            && let Some(conn) = &snap.conn
            && let Ok(f) = PreparedFrame::new(&SystemChat {
                content: msg,
                overlay: false,
            })
        {
            conn.send(f);
        }
    }

    fn kick_player(&self, uuid: Uuid, reason: Component) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(uuid)
            && let Some(conn) = &snap.conn
        {
            conn.disconnect(reason);
        }
    }

    fn set_player_game_mode(&self, uuid: Uuid, mode: GameType) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(uuid) {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            if let Some(sched) = self.scheduler.get() {
                sched.send_to_region(coord, RegionMsg::SetGameMode { uuid, mode });
            }
        }
    }

    fn teleport_player(&self, uuid: Uuid, pos: Vec3, y_rot: f32, x_rot: f32) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(uuid) {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            if let Some(sched) = self.scheduler.get() {
                sched.send_to_region(
                    coord,
                    RegionMsg::TeleportPlayer {
                        uuid,
                        pos,
                        y_rot,
                        x_rot,
                    },
                );
            }
        }
    }

    fn give_item(&self, target_uuid: Uuid, stack: ItemStack) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid) {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            if let Some(sched) = self.scheduler.get() {
                sched.send_to_region(
                    coord,
                    RegionMsg::GiveItem {
                        uuid: target_uuid,
                        stack,
                    },
                );
            }
        }
    }

    fn clear_inventory(
        &self,
        target_uuid: Uuid,
        item_filter: Option<String>,
        max_count: Option<i32>,
        requester_conn: Option<ConnId>,
    ) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid) {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            if let Some(sched) = self.scheduler.get() {
                sched.send_to_region(
                    coord,
                    RegionMsg::ClearInventory {
                        uuid: target_uuid,
                        item_filter,
                        max_count,
                        requester_conn,
                    },
                );
            }
        }
    }

    fn replace_entity_slot(&self, target_uuid: Uuid, slot_name: String, stack: ItemStack) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid) {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            if let Some(sched) = self.scheduler.get() {
                sched.send_to_region(
                    coord,
                    RegionMsg::ReplaceEntitySlot {
                        uuid: target_uuid,
                        slot_name,
                        stack,
                    },
                );
            }
        }
    }

    fn broadcast_chunk_frame(&self, chunk_pos: ChunkPos, frame: PreparedFrame) {
        let Some(sched) = self.scheduler.get() else {
            return;
        };
        let min_rx = (chunk_pos.x - self.view_distance) >> self.region_shift;
        let max_rx = (chunk_pos.x + self.view_distance) >> self.region_shift;
        let min_rz = (chunk_pos.z - self.view_distance) >> self.region_shift;
        let max_rz = (chunk_pos.z + self.view_distance) >> self.region_shift;
        for rx in min_rx..=max_rx {
            for rz in min_rz..=max_rz {
                sched.send_if_exists(
                    RegionCoord::overworld(rx, rz),
                    RegionMsg::BroadcastChunkPacket {
                        chunk_pos,
                        frame: frame.clone(),
                    },
                );
            }
        }
    }

    fn broadcast_light_updates(
        &self,
        updates: Vec<crate::world::level::lighting::threaded_level_light_engine::ChunkLightUpdate>,
    ) {
        for u in updates {
            if let Ok(frame) = PreparedFrame::new(&play::LightUpdate {
                x: u.chunk_pos.x,
                z: u.chunk_pos.z,
                light: u.light_data,
            }) {
                self.broadcast_chunk_frame(u.chunk_pos, frame);
            }
        }
    }

    fn schedule_neighbor_updates(&self, updates: Vec<(BlockPos, BlockPos)>) {
        let Some(sched) = self.scheduler.get() else {
            return;
        };
        for (pos, from_pos) in updates {
            let coord =
                RegionCoord::from_chunk(ChunkPos::new(pos.x >> 4, pos.z >> 4), self.region_shift);
            sched.send_to_region(coord, RegionMsg::NeighborChanged { pos, from_pos });
        }
    }

    fn notify_block_placed(&self, pos: BlockPos, state: u16) {
        let Some(sched) = self.scheduler.get() else {
            return;
        };
        let coord =
            RegionCoord::from_chunk(ChunkPos::new(pos.x >> 4, pos.z >> 4), self.region_shift);
        sched.send_to_region(coord, RegionMsg::BlockPlaced { pos, state });
    }

    fn set_block_nbt(&self, pos: BlockPos, nbt: lux_nbt::CompoundTag) {
        if let Some(model) = BlockEntityDataModel::from_anvil_nbt(&nbt) {
            self.chunks.put_block_entity_model(&model);
            if let Ok(f) = PreparedFrame::new(&play::BlockEntityData {
                pos,
                block_entity_type: model.registry_id(),
                tag: lux_protocol::codec::nbt::Trusted(model.to_anvil_nbt()),
            }) {
                self.broadcast_chunk_frame(ChunkPos::new(pos.x >> 4, pos.z >> 4), f);
            }
        }
    }

    fn set_entity_tag(&self, entity_id: i32, tag: String, add: bool) {
        if let Some(snap) = self.entity_dir.get(entity_id)
            && let Some(sched) = self.scheduler.get()
        {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            sched.send_to_region(
                coord,
                RegionMsg::ModifyEntityTag {
                    entity_id,
                    tag,
                    add,
                },
            );
        }
    }

    fn merge_entity_nbt(&self, entity_id: i32, nbt: lux_nbt::CompoundTag) {
        if let Some(snap) = self.entity_dir.get(entity_id)
            && let Some(sched) = self.scheduler.get()
        {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            sched.send_to_region(coord, RegionMsg::MergeEntityNbt { entity_id, nbt });
        }
    }

    fn add_experience(&self, target_uuid: Uuid, amount: i32, levels: bool, set: bool) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid)
            && let Some(sched) = self.scheduler.get()
        {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            sched.send_to_region(
                coord,
                RegionMsg::ModifyExperience {
                    target_uuid,
                    amount,
                    levels,
                    set,
                },
            );
        }
    }

    fn request_stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        let _ = self.global_tx.send(GlobalEvent::RequestStop);
    }

    fn request_reload(&self, requester_conn: Option<ConnId>) {
        let _ = self
            .global_tx
            .send(GlobalEvent::RequestReload { requester_conn });
    }

    fn max_players(&self) -> i32 {
        self.max_players
    }

    fn spawn_sim_entity(&self, entity: crate::world::entity::sim_entity::SimEntity) {
        let coord =
            RegionCoord::from_chunk_dim(entity.dim_id, entity.chunk_pos(), self.region_shift);
        if let Some(sched) = self.scheduler.get() {
            sched.send_to_region(coord, RegionMsg::SpawnSimEntity(Box::new(entity)));
        }
    }

    fn kill_entity(&self, snapshot: &crate::runtime::entity_dir::EntitySnapshot) {
        let coord = RegionCoord::from_chunk_dim(snapshot.dim_id, snapshot.chunk, self.region_shift);
        if let Some(sched) = self.scheduler.get() {
            if snapshot.is_player {
                sched.send_to_region(
                    coord,
                    RegionMsg::DamagePlayer {
                        target_uuid: snapshot.uuid,
                        source: crate::world::entity::damage_source::DamageSource::simple(
                            crate::world::entity::damage_source::DamageKind::GenericKill,
                        ),
                        amount: f32::MAX / 2.0,
                        knockback: Vec3::ZERO,
                    },
                );
            } else {
                sched.send_to_region(
                    coord,
                    RegionMsg::KillSimEntity {
                        entity_id: snapshot.entity_id,
                    },
                );
            }
        }
    }

    fn damage_entity(
        &self,
        snapshot: &crate::runtime::entity_dir::EntitySnapshot,
        kind: crate::world::entity::damage_source::DamageKind,
        amount: f32,
    ) {
        let coord = RegionCoord::from_chunk_dim(snapshot.dim_id, snapshot.chunk, self.region_shift);
        if let Some(sched) = self.scheduler.get()
            && snapshot.is_player
        {
            sched.send_to_region(
                coord,
                RegionMsg::DamagePlayer {
                    target_uuid: snapshot.uuid,
                    source: crate::world::entity::damage_source::DamageSource::simple(kind),
                    amount,
                    knockback: Vec3::ZERO,
                },
            );
        }
    }

    fn apply_effect(
        &self,
        target_uuid: Uuid,
        effect_name: Option<String>,
        duration_ticks: i32,
        amplifier: i32,
        clear: bool,
    ) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid) {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            if let Some(sched) = self.scheduler.get() {
                sched.send_to_region(
                    coord,
                    RegionMsg::ApplyEffect {
                        target_uuid,
                        effect_name,
                        duration_ticks,
                        amplifier,
                        clear,
                    },
                );
            }
        }
    }

    fn modify_attribute(
        &self,
        target_uuid: Uuid,
        attr_name: String,
        action: crate::commands::command_source_stack::AttributeAction,
    ) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid) {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            if let Some(sched) = self.scheduler.get() {
                sched.send_to_region(
                    coord,
                    RegionMsg::ModifyAttribute {
                        target_uuid,
                        attr_name,
                        action,
                    },
                );
            }
        }
    }

    fn pack(&self) -> Arc<VanillaPack> {
        Arc::clone(&self.pack.read().expect("pack lock poisoned"))
    }

    fn enchant_item(&self, target_uuid: Uuid, ench_id: i32, level: i32) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid)
            && let Some(sched) = self.scheduler.get()
        {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            sched.send_to_region(
                coord,
                RegionMsg::EnchantHeldItem {
                    target_uuid,
                    ench_id,
                    level,
                },
            );
        }
    }

    fn advancement_op(
        &self,
        target_uuid: Uuid,
        grant: bool,
        mode: AdvancementMode,
        adv_id: Option<String>,
        crit: Option<String>,
    ) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid)
            && let Some(sched) = self.scheduler.get()
        {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            sched.send_to_region(
                coord,
                RegionMsg::AdvancementOp {
                    target_uuid,
                    grant,
                    mode,
                    adv_id,
                    crit,
                },
            );
        }
    }

    fn recipe_op(&self, target_uuid: Uuid, give: bool, recipe_id: Option<String>) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid)
            && let Some(sched) = self.scheduler.get()
        {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            sched.send_to_region(
                coord,
                RegionMsg::RecipeOp {
                    target_uuid,
                    give,
                    recipe_id,
                },
            );
        }
    }

    fn world_border_get(&self) -> f64 {
        self.world_border
            .lock()
            .expect("border lock")
            .current_size()
    }

    fn world_border_set(&self, size: f64, lerp_ms: i64) {
        let mut b = self.world_border.lock().expect("border lock");
        let old = b.current_size();
        b.set_size(size, lerp_ms);
        let new = b.new_size;
        drop(b);
        let frame = if lerp_ms > 0 {
            PreparedFrame::new(&play::SetBorderLerpSize {
                old_size: old,
                new_size: new,
                lerp_time: lerp_ms,
            })
        } else {
            PreparedFrame::new(&play::SetBorderSize { size: new })
        };
        if let Ok(f) = frame {
            self.broadcast_global_packet(f);
        }
    }

    fn world_border_center(&self, x: f64, z: f64) {
        {
            let mut b = self.world_border.lock().expect("border lock");
            b.center_x = x;
            b.center_z = z;
        }
        if let Ok(f) = PreparedFrame::new(&play::SetBorderCenter {
            new_center_x: x,
            new_center_z: z,
        }) {
            self.broadcast_global_packet(f);
        }
    }

    fn player_dimension(&self, target_uuid: Uuid) -> lux_core::Identifier {
        self.player_dimensions
            .lock()
            .expect("dim lock")
            .get(&target_uuid)
            .cloned()
            .unwrap_or_else(|| lux_core::Identifier::vanilla("overworld"))
    }

    fn set_player_dimension(&self, target_uuid: Uuid, dim: lux_core::Identifier) {
        let mut dims = self.player_dimensions.lock().expect("dim lock");
        if dim.path() == "overworld" {
            dims.shift_remove(&target_uuid);
        } else {
            dims.insert(target_uuid, dim);
        }
    }

    fn teleport_dimension(&self, target_uuid: Uuid, dim: lux_core::Identifier, pos: Vec3) {
        let (target_dim_id, store) = {
            let store = if dim.path() == "overworld" {
                Arc::clone(&self.chunks)
            } else {
                let mut dims = self.dimensions.write().expect("dims lock");
                if let Some(existing) = dims.get(&dim) {
                    Arc::clone(existing)
                } else {
                    let pack_guard = self.pack.read().expect("pack lock");
                    let biome_names: Vec<String> = pack_guard
                        .synced_registries
                        .iter()
                        .find(|r| r.name.path() == "worldgen/biome")
                        .map(|r| r.entries.iter().map(|e| e.name.to_string()).collect())
                        .unwrap_or_default();
                    let biome_count = biome_names.len().max(1) as i32;
                    let (dkind, def_biome) = match dim.path() {
                        "the_nether" => (
                            lux_worldgen::DimensionKind::Nether,
                            pack_guard
                                .registry_id("minecraft:worldgen/biome", "minecraft:nether_wastes")
                                .unwrap_or(0),
                        ),
                        "the_end" => (
                            lux_worldgen::DimensionKind::End,
                            pack_guard
                                .registry_id("minecraft:worldgen/biome", "minecraft:the_end")
                                .unwrap_or(0),
                        ),
                        _ => (
                            lux_worldgen::DimensionKind::Overworld,
                            pack_guard
                                .registry_id("minecraft:worldgen/biome", "minecraft:plains")
                                .unwrap_or(41),
                        ),
                    };
                    let ng = Arc::new(
                        crate::world::level::levelgen::noise_level_source::NoiseLevelSource::new(
                            self.world_seed,
                            dkind,
                            def_biome,
                            biome_count,
                        ),
                    );
                    let dim_storage = self.world_dir.as_ref().map(|wd| {
                        let sub = match dim.path() {
                            "the_nether" => wd.join("DIM-1").join("region"),
                            "the_end" => wd.join("DIM1").join("region"),
                            other => wd
                                .join("dimensions")
                                .join("minecraft")
                                .join(other)
                                .join("region"),
                        };
                        let _ = std::fs::create_dir_all(&sub);
                        Arc::new(
                            crate::world::level::chunk::storage::region_file::RegionFileStorage::new(
                                sub,
                                self.region_compression,
                            ),
                        )
                    });
                    let s = Arc::new(ShardedChunkStore::new_noise(
                        ng,
                        self.precompress_chunks,
                        dim_storage,
                        biome_names,
                    ));
                    s.set_network_compression_threshold(self.network_compression_threshold);
                    dims.insert(dim.clone(), Arc::clone(&s));
                    s
                }
            };
            let dim_id = self
                .scheduler
                .get()
                .map(|sched| sched.register_dimension(dim.clone(), Arc::clone(&store)))
                .unwrap_or(0);
            (dim_id, store)
        };

        let mut bossbar_frame = None;
        if dim.path() == "the_end" {
            crate::world::level::portal::build_end_obsidian_platform(&store);
            let mut df = self.dragon_fight.lock().expect("dragon lock");
            if df.is_none() {
                let fight = crate::world::level::dimension::end_dragon_fight::EndDragonFight::new(
                    &self.bossbars,
                );
                for sp in &fight.spikes {
                    sp.build(&store);
                }
                *df = Some(fight);
            }
            drop(df);
            let pkt = {
                let mut guard = self.bossbars.inner.write().expect("bossbar lock");
                guard.get_mut("minecraft:ender_dragon").map(|bar| {
                    bar.players.insert(target_uuid);
                    bar.add_packet()
                })
            };
            if let Some(boss_pkt) = pkt
                && let Ok(frame) = PreparedFrame::new(&boss_pkt)
            {
                bossbar_frame = Some(frame);
            }
        } else if dim.path() == "the_nether" {
            let bp = lux_core::BlockPos::new(
                lux_jcompat::mth::floor(pos.x),
                lux_jcompat::mth::floor(pos.y),
                lux_jcompat::mth::floor(pos.z),
            );
            crate::world::level::portal::build_nether_portal_frame(&store, bp);
        }

        self.set_player_dimension(target_uuid, dim.clone());

        let dim_type = self
            .pack
            .read()
            .expect("pack lock")
            .registry_id("minecraft:dimension_type", &dim.to_string())
            .unwrap_or(0);
        let sea_level = if dim.path() == "the_nether" { 32 } else { 63 };
        let obfuscated_seed = crate::server::players::player_list::obfuscate_seed(self.world_seed);
        let center_chunk = ChunkPos::new(
            lux_jcompat::mth::floor(pos.x) >> 4,
            lux_jcompat::mth::floor(pos.z) >> 4,
        );
        let precompress = store.precompress_chunks();
        let thr = store.compression_threshold();
        let mut pre_chunks = Vec::with_capacity(9);
        for dx in -1..=1 {
            for dz in -1..=1 {
                let cp = ChunkPos::new(center_chunk.x + dx, center_chunk.z + dz);
                let pc = store.get_or_build_sync(cp);
                pre_chunks.push((cp, pc.frame_with_threshold(precompress, thr).clone()));
            }
        }
        let border_pkt = self
            .world_border
            .lock()
            .expect("border lock")
            .to_initialize_packet();
        let border_frame = PreparedFrame::new(&border_pkt).ok();

        if let Some(snap) = self.entity_dir.find_player_by_uuid(target_uuid)
            && let Some(sched) = self.scheduler.get()
        {
            let old_coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            sched.send_to_region(
                old_coord,
                RegionMsg::SwitchDimension {
                    uuid: target_uuid,
                    target_dim_id,
                    target_dim: dim,
                    dim_type,
                    obfuscated_seed,
                    sea_level,
                    pos,
                    bossbar_frame,
                    pre_chunks,
                    border_frame,
                },
            );
        }
    }

    fn emit_game_event(&self, pos: Vec3, kind: crate::world::level::gameevent::GameEventKind) {
        let triggered =
            crate::world::level::gameevent::dispatch_game_event(&self.chunks, pos, kind);
        for (bp, _) in triggered {
            let st = self.chunks.get_block_state_at(bp);
            if let Ok(f) = PreparedFrame::new(&play::BlockUpdate {
                pos: bp,
                block_state: i32::from(st),
            }) {
                self.broadcast_global_packet(f);
            }
        }
    }

    fn admin(&self) -> Option<SharedAdminState> {
        Some(self.admin.clone())
    }

    fn signed_chat(&self) -> Option<SharedSignedChat> {
        Some(self.chat_sessions.clone())
    }

    fn save_all(&self, flush: bool) {
        let _ = self.global_tx.send(GlobalEvent::SaveAll { flush });
    }

    fn set_autosave(&self, enabled: bool) {
        self.autosave_enabled.store(enabled, Ordering::Release);
    }

    fn set_player_permission(&self, uuid: Uuid, level: u8) {
        if let Some(snap) = self.entity_dir.find_player_by_uuid(uuid) {
            let coord = RegionCoord::from_chunk_dim(snap.dim_id, snap.chunk, self.region_shift);
            if let Some(sched) = self.scheduler.get() {
                sched.send_to_region(coord, RegionMsg::SetPermissionLevel { uuid, level });
            }
        }
    }

    fn kick_non_whitelisted(&self) {
        let _ = self.global_tx.send(GlobalEvent::KickNonWhitelisted);
    }

    fn pvp_enabled(&self) -> bool {
        self.pvp_enabled
    }

    fn allow_nether(&self) -> bool {
        self.allow_nether
    }

    fn spawn_protection(&self) -> i32 {
        self.spawn_protection
    }

    fn enable_command_block(&self) -> bool {
        self.enable_command_block
    }

    fn op_permission_level(&self) -> u8 {
        self.op_permission_level
    }

    fn function_permission_level(&self) -> u8 {
        self.function_permission_level
    }

    fn require_resource_pack(&self) -> bool {
        self.require_resource_pack
    }

    fn world_spawn_pos(&self) -> Vec3 {
        self.world_spawn_pos
    }

    fn is_difficulty_locked(&self) -> bool {
        self.difficulty_locked.load(Ordering::Acquire)
    }

    fn set_difficulty_locked(&self, locked: bool) {
        self.difficulty_locked.store(locked, Ordering::Release);
    }

    fn has_any_operators(&self) -> bool {
        !self.operators.is_empty() || !self.admin.read().ops.is_empty()
    }

    fn reconfigure_player(&self, conn_id: ConnId) {
        let _ = self.global_tx.send(GlobalEvent::ReconfigurePlayer(conn_id));
    }
}

type PendingReload = (
    mpsc::Receiver<Result<VanillaPack, PackError>>,
    Option<ConnId>,
);

pub struct MinecraftServer {
    pub config: ServerConfig,
    pub pack: Arc<VanillaPack>,
    pub state: ServerState,
    pub tick_count: u64,
    pub tick_rate: Arc<SharedTickRateManager>,
    pub scoreboard: Arc<SharedScoreboard>,
    pub bossbars: Arc<SharedBossBars>,
    pub gamerules: Arc<SharedGameRules>,
    pub storage: Arc<SharedCommandStorage>,
    pub functions: Arc<SharedFunctionManager>,
    pub game_time_atomic: Arc<AtomicI64>,
    pub day_time_atomic: Arc<AtomicI64>,
    pub weather: Arc<Mutex<(bool, bool, i32)>>,
    pub overworld: ServerLevel,
    pub player_list: PlayerList,
    pub commands: Arc<Commands>,
    pub compute_pool: Arc<ComputePool>,
    pub entity_dir: Arc<ShardedEntityDirectory>,
    pub scheduler: Arc<RegionScheduler>,
    pub metrics: Arc<ServerMetrics>,
    pub status_cache: Arc<RwLock<StatusSnapshot>>,
    pub stop_flag: Arc<AtomicBool>,
    pub admin: SharedAdminState,
    pub chat_sessions: SharedSignedChat,
    pub autosave_enabled: Arc<AtomicBool>,
    pub last_tick_epoch_ms: Arc<AtomicI64>,
    configuring: IndexMap<ConnId, ConfigSession>,
    global_rx: mpsc::Receiver<GlobalEvent>,
    command_runtime: Arc<RuntimeBridge>,
    last_status_rebuild: Instant,
    tasks: TaskQueue,
    pending_reload: Option<PendingReload>,
    last_scheduler_sprint: bool,
    unload_in_flight: Arc<AtomicBool>,
    has_tick_functions: bool,
}

impl MinecraftServer {
    pub fn new(config: ServerConfig, pack: VanillaPack) -> Self {
        let pack = Arc::new(pack);
        let biome_id = pack
            .registry_id("minecraft:worldgen/biome", "minecraft:plains")
            .unwrap_or(41);
        let biome_count = pack.biome_count();
        let precompress = config.network_compression_threshold >= 0;
        let overworld = if let Some(world_dir) = &config.world_dir {
            let biome_names: Vec<String> = pack
                .synced_registries
                .iter()
                .find(|r| r.name.path() == "worldgen/biome")
                .map(|r| r.entries.iter().map(|e| e.name.to_string()).collect())
                .unwrap_or_default();
            ServerLevel::open_or_create_with_worldgen(
                world_dir,
                &config.level_name,
                config.region_compression,
                biome_id,
                biome_names,
                config.world_seed,
                config.gamemode,
                config.difficulty,
                precompress,
                config.use_noise_worldgen,
            )
        } else if config.use_noise_worldgen {
            let biome_names: Vec<String> = pack
                .synced_registries
                .iter()
                .find(|r| r.name.path() == "worldgen/biome")
                .map(|r| r.entries.iter().map(|e| e.name.to_string()).collect())
                .unwrap_or_default();
            ServerLevel::new_noise(config.world_seed, biome_id, biome_names, precompress)
        } else {
            ServerLevel::new_flat(biome_id, biome_count, precompress)
        };
        overworld
            .chunk_source
            .store
            .set_network_compression_threshold(config.network_compression_threshold);

        let compute_threads = match config.threading.mode {
            ThreadingMode::Regional => config.threading.compute_threads.max(1),
            ThreadingMode::Sequential => 0,
        };
        let compute_pool = Arc::new(ComputePool::new(compute_threads));
        let entity_dir = Arc::new(ShardedEntityDirectory::new());
        let commands = Arc::new(Commands::new());
        let metrics = Arc::new(ServerMetrics::new());
        let stop_flag = Arc::new(AtomicBool::new(false));
        let (global_tx, global_rx) = mpsc::channel();
        let scoreboard = Arc::new(SharedScoreboard::new());
        let bossbars = Arc::new(SharedBossBars::default());
        let gamerules = Arc::new(SharedGameRules::new());
        let storage = Arc::new(SharedCommandStorage::new());
        let tick_rate = Arc::new(SharedTickRateManager::new());
        let functions = Arc::new(SharedFunctionManager::default());
        let has_tick_functions = {
            let src_fn = &pack.functions;
            let mut lib = functions.library.write().expect("fn lib lock");
            lib.functions = src_fn.functions.clone();
            lib.tags = src_fn.tags.clone();
            lib.tags.contains_key("minecraft:tick")
        };
        let game_time_atomic = Arc::new(AtomicI64::new(overworld.clock.game_time));
        let day_time_atomic = Arc::new(AtomicI64::new(overworld.clock.total_ticks));
        let weather = Arc::new(Mutex::new((false, false, 0)));
        let weather_state = Arc::new(Mutex::new(crate::world::level::weather::WeatherState::new(
            config.world_seed,
        )));
        let world_border = Arc::new(Mutex::new(
            crate::world::level::border::world_border::WorldBorder::default(),
        ));
        let player_dimensions = Arc::new(Mutex::new(IndexMap::new()));
        let mut init_dims = IndexMap::new();
        init_dims.insert(
            lux_core::Identifier::vanilla("overworld"),
            Arc::clone(&overworld.chunk_source.store),
        );
        let dimensions = Arc::new(RwLock::new(init_dims));
        let dragon_fight = Arc::new(Mutex::new(None));

        let shared_pack = Arc::new(RwLock::new(Arc::clone(&pack)));
        let maps = Arc::new(SharedMapStorage::default());
        let admin = SharedAdminState::new(
            config
                .world_dir
                .as_ref()
                .and_then(|d| d.parent().map(|p| p.to_path_buf())),
            &config.operators,
            config.white_list,
            config.enforce_whitelist,
        );
        let chat_sessions = SharedSignedChat::new(config.enforce_secure_profile);
        let autosave_enabled = Arc::new(AtomicBool::new(true));
        let difficulty_locked = Arc::new(AtomicBool::new(false));
        let last_tick_epoch_ms = Arc::new(AtomicI64::new(epoch_millis_now()));
        let bridge = Arc::new(RuntimeBridge {
            chunks: Arc::clone(&overworld.chunk_source.store),
            entity_dir: Arc::clone(&entity_dir),
            commands: Arc::clone(&commands),
            scoreboard: Arc::clone(&scoreboard),
            bossbars: Arc::clone(&bossbars),
            gamerules: Arc::clone(&gamerules),
            storage: Arc::clone(&storage),
            tick_manager: Arc::clone(&tick_rate),
            functions: Arc::clone(&functions),
            pack: Arc::clone(&shared_pack),
            world_seed: config.world_seed,
            game_time: Arc::clone(&game_time_atomic),
            day_time: Arc::clone(&day_time_atomic),
            weather: Arc::clone(&weather),
            weather_state,
            world_border,
            player_dimensions,
            dimensions,
            dragon_fight,
            global_tx: global_tx.clone(),
            scheduler: OnceLock::new(),
            stop_flag: Arc::clone(&stop_flag),
            admin: admin.clone(),
            chat_sessions: chat_sessions.clone(),
            autosave_enabled: Arc::clone(&autosave_enabled),
            difficulty_locked,
            world_dir: config.world_dir.clone(),
            region_compression: config.region_compression,
            precompress_chunks: precompress,
            network_compression_threshold: config.network_compression_threshold,
            world_spawn_pos: overworld.spawn_pos,
            operators: config.operators.clone(),
            pvp_enabled: config.pvp,
            allow_nether: config.allow_nether,
            enable_command_block: config.enable_command_block,
            spawn_protection: config.spawn_protection,
            op_permission_level: config.op_permission_level,
            function_permission_level: config.function_permission_level,
            require_resource_pack: config.require_resource_pack,
            max_players: config.max_players,
            view_distance: config.view_distance,
            region_shift: config.threading.region_shift,
        });
        let cmd_rt: Arc<dyn CommandRuntime> = bridge.clone();

        let scheduler = Arc::new(RegionScheduler::new(
            config.threading,
            config.view_distance,
            config.entity_broadcast_range_percentage,
            Arc::clone(&overworld.chunk_source.store),
            Arc::clone(&entity_dir),
            Arc::clone(&compute_pool),
            Arc::clone(&commands),
            Arc::clone(&cmd_rt),
            Arc::clone(&pack),
            Arc::clone(&maps),
            config.world_seed,
            overworld.spawn_pos,
            global_tx,
            Arc::clone(&metrics),
            Arc::clone(&stop_flag),
        ));
        let _ = bridge.scheduler.set(Arc::clone(&scheduler));

        // Run `#minecraft:load` datapack functions on startup
        {
            let load_fns = functions
                .library
                .read()
                .expect("fn lock")
                .get_tag(&lux_core::Identifier::vanilla("load"));
            if !load_fns.is_empty() {
                let src = CommandSourceStack::for_console(Arc::clone(&cmd_rt));
                crate::server::commands::function_command::execute_function_list(
                    &src, &load_fns, None,
                );
            }
        }

        let player_list = PlayerList::new(
            config.max_players,
            config.view_distance,
            config.simulation_distance,
        );
        let initial_status = build_status_snapshot(&config, &player_list);

        Self {
            config,
            pack,
            state: ServerState::Starting,
            tick_count: 0,
            tick_rate,
            scoreboard,
            bossbars,
            gamerules,
            storage,
            functions,
            game_time_atomic,
            day_time_atomic,
            weather,
            overworld,
            player_list,
            commands,
            compute_pool,
            entity_dir,
            scheduler,
            metrics,
            status_cache: Arc::new(RwLock::new(initial_status)),
            stop_flag,
            admin,
            chat_sessions,
            autosave_enabled,
            last_tick_epoch_ms,
            configuring: IndexMap::new(),
            global_rx,
            command_runtime: bridge,
            last_status_rebuild: Instant::now(),
            tasks: TaskQueue::new(),
            pending_reload: None,
            last_scheduler_sprint: false,
            unload_in_flight: Arc::new(AtomicBool::new(false)),
            has_tick_functions,
        }
    }

    pub fn chunk_store(&self) -> &Arc<ShardedChunkStore> {
        &self.overworld.chunk_source.store
    }

    pub fn status_handle(&self) -> Arc<RwLock<StatusSnapshot>> {
        Arc::clone(&self.status_cache)
    }

    pub fn command_source_console(&self) -> CommandSourceStack {
        let rt: Arc<dyn CommandRuntime> = self.command_runtime.clone();
        CommandSourceStack::for_console(rt)
    }

    pub fn execute_console_command(&self, cmd: &str) -> Vec<Component> {
        let src = self.command_source_console();
        let feedback = Arc::clone(&src.feedback);
        self.commands.perform_command(src, cmd);
        feedback.lock().expect("feedback lock").clone()
    }

    /// Handle other threads post work through (`BlockableEventLoop#execute`).
    pub fn task_queue(&self) -> TaskQueue {
        self.tasks.clone()
    }

    pub fn execute(&self, task: impl FnOnce(&mut MinecraftServer) + Send + 'static) {
        self.tasks.execute(task);
    }

    // port: net.minecraft.server.MinecraftServer#runServer h=c13d0a15
    /// Exposes the lock-free multi-region `CommandRuntime` handle for embedded/GameTest runners.
    pub fn command_runtime_arc(&self) -> Arc<dyn CommandRuntime> {
        Arc::clone(&self.command_runtime) as Arc<dyn CommandRuntime>
    }

    pub fn commands_arc(&self) -> Arc<Commands> {
        Arc::clone(&self.commands)
    }

    pub fn scheduler_arc(&self) -> Arc<RegionScheduler> {
        Arc::clone(&self.scheduler)
    }

    pub fn entity_dir_arc(&self) -> Arc<ShardedEntityDirectory> {
        Arc::clone(&self.entity_dir)
    }

    pub fn compute_pool_arc(&self) -> Arc<ComputePool> {
        Arc::clone(&self.compute_pool)
    }

    pub fn tick_rate_arc(&self) -> Arc<SharedTickRateManager> {
        Arc::clone(&self.tick_rate)
    }

    pub fn autosave_enabled_arc(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.autosave_enabled)
    }

    pub fn game_time_arc(&self) -> Arc<AtomicI64> {
        Arc::clone(&self.game_time_atomic)
    }

    pub fn day_time_arc(&self) -> Arc<AtomicI64> {
        Arc::clone(&self.day_time_atomic)
    }

    pub fn admin_handle(&self) -> SharedAdminState {
        self.admin.clone()
    }

    // port: net.minecraft.server.MinecraftServer#runServer h=c13d0a15
    pub fn run_server(&mut self, net: &mut dyn NetworkTick) {
        self.state = ServerState::Running;
        let mut next_tick = Instant::now();
        while self.is_running() && !self.stop_flag.load(Ordering::Acquire) {
            let now = Instant::now();
            if now < next_tick {
                let tasks = self.tasks.clone();
                tasks.run_until(self, next_tick);
            } else {
                let tasks = self.tasks.clone();
                tasks.run_all(self);
            }
            if !self.is_running() || self.stop_flag.load(Ordering::Acquire) {
                break;
            }
            net.process_queued_packets(self);
            let tick_snap = self.tick_rate.snapshot();
            let tick_dur = if tick_snap.sprint_ticks_remaining > 0
                && self.config.threading.mode == ThreadingMode::Sequential
            {
                Duration::ZERO
            } else {
                Duration::from_nanos(tick_snap.nanoseconds_per_tick().max(100_000))
            };
            let deadline = next_tick + tick_dur;
            self.tick_server(net, &|| Instant::now() < deadline);
            if tick_snap.sprint_ticks_remaining > 0
                && self.config.threading.mode == ThreadingMode::Sequential
            {
                next_tick = Instant::now();
            } else {
                next_tick += tick_dur;
                let after = Instant::now();
                if after > next_tick + TICK_DURATION * 10 {
                    // Catch up cleanly after long stall without infinite debt
                    next_tick = after;
                }
            }
        }
        self.save_and_close();
        self.state = ServerState::Stopped;
    }

    pub fn save_and_close(&mut self) {
        let player_snaps = self.scheduler.shutdown_and_snapshot_players();
        // Wait for any already-queued off-tick playerdata/chunk jobs and drain unread
        // `GlobalEvent::SavePlayerData` emitted between the last tick and shutdown.
        self.compute_pool.wait_idle();
        while let Ok(ev) = self.global_rx.try_recv() {
            if let GlobalEvent::SavePlayerData { uuid, data } = ev
                && let Some(ps) = &self.overworld.player_storage
                && let Err(err) = ps.save(uuid, &data)
            {
                tracing::warn!(%uuid, %err, "failed to save queued playerdata on shutdown");
            }
        }
        if let Some(ps) = &self.overworld.player_storage {
            for (uuid, data) in player_snaps {
                if let Err(err) = ps.save(uuid, &data) {
                    tracing::warn!(%uuid, %err, "failed to save playerdata on shutdown");
                }
            }
        }
        let flushed = self.overworld.save_chunks_and_metadata(
            &self.compute_pool,
            self.config.gamemode,
            self.config.difficulty,
        );
        let extra_stores: Vec<_> = self
            .command_runtime
            .dimensions
            .read()
            .expect("dims lock")
            .iter()
            .filter(|(id, _)| id.path() != "overworld")
            .map(|(_, s)| Arc::clone(s))
            .collect();
        let mut total_flushed = flushed;
        for store in extra_stores {
            total_flushed +=
                store.flush_dirty_chunks(self.overworld.clock.game_time, &self.compute_pool);
            if let Some(rs) = &store.storage {
                let _ = rs.close_all();
            }
        }
        if total_flushed > 0 {
            tracing::info!(flushed_chunks = total_flushed, "flushed dirty Anvil chunks");
        }
        if let Some(rs) = &self.overworld.region_storage {
            let _ = rs.close_all();
        }
        self.admin.write().save_usercache_if_dirty();
    }

    // port: net.minecraft.server.MinecraftServer#tickServer h=c1cabee3
    pub fn tick_server(&mut self, net: &mut dyn NetworkTick, _have_time: &dyn Fn() -> bool) {
        let tick_start = Instant::now();
        if self.stop_flag.load(Ordering::Acquire) {
            self.state = ServerState::Stopping;
        }
        self.tick_count = self.tick_count.wrapping_add(1);
        let (runs_world, sprinting, _rem_steps) = self.tick_rate.consume_tick_slot();
        if self.config.threading.mode == ThreadingMode::Regional {
            let want_sprint = sprinting && runs_world;
            if want_sprint != self.last_scheduler_sprint {
                self.last_scheduler_sprint = want_sprint;
                self.scheduler.set_sprint_mode(want_sprint);
            }
        }

        self.drain_global_events();
        self.poll_pending_reload();

        // Tick configuring sessions (zero-alloc disjoint field borrow)
        let now_ms = monotonic_millis();
        for sess in self.configuring.values_mut() {
            sess.tick(
                now_ms,
                &self.overworld.chunk_source.store,
                &self.compute_pool,
            );
        }

        // Sync clocks (respecting `advance_time` gamerule and `/time set`/`add`) & broadcast every 20 ticks
        let advance_time = self.gamerules.get_bool("advance_time");
        self.overworld.clock.total_ticks = self.day_time_atomic.load(Ordering::Relaxed);
        self.overworld.clock.paused = !advance_time;
        self.overworld.tick_clock(runs_world);
        self.game_time_atomic
            .store(self.overworld.clock.game_time, Ordering::Relaxed);
        self.day_time_atomic
            .store(self.overworld.clock.total_ticks, Ordering::Relaxed);
        if self.tick_count.is_multiple_of(20)
            && let Ok(frame) = PreparedFrame::new(&SetTime {
                game_time: self.overworld.clock.game_time,
                clocks: Vec::new(),
            })
        {
            self.player_list.broadcast_all(&frame);
        }

        // In Sequential mode, tick all regions deterministically inline on this thread.
        // In Regional mode, dedicated multi-core RegionScheduler workers tick regions concurrently!
        if self.config.threading.mode == ThreadingMode::Sequential && runs_world {
            self.scheduler.tick_all_sequential();
        }

        if runs_world {
            // Tick weather cycle & world border
            let do_weather = self.gamerules.get_bool("advance_weather");
            if let Some((rain, thunder)) = self
                .command_runtime
                .weather_state
                .lock()
                .expect("weather_state lock")
                .tick(do_weather)
            {
                self.command_runtime.set_weather(rain, thunder, 6000);
            }
            self.command_runtime
                .world_border
                .lock()
                .expect("border lock")
                .tick_ms(50);

            // Border damage check every 20 ticks (players only)
            if self.tick_count.is_multiple_of(20) {
                let border = self
                    .command_runtime
                    .world_border
                    .lock()
                    .expect("border lock")
                    .clone();
                if border.damage_per_block > 0.0 && border.current_size() < 59_000_000.0 {
                    let snaps = self.entity_dir.all_players();
                    for s in &snaps {
                        let dmg = border.damage_at(s.pos.x, s.pos.z);
                        if dmg > 0.0 {
                            self.command_runtime.damage_entity(
                                s,
                                crate::world::entity::damage_source::DamageKind::OutOfWorld,
                                dmg,
                            );
                        }
                    }
                }
            }

            // Tick EnderDragonFight if active
            if let Some(fight) = self
                .command_runtime
                .dragon_fight
                .lock()
                .expect("dragon lock")
                .as_mut()
            {
                let end_players: Vec<Vec3> = {
                    let dims = self
                        .command_runtime
                        .player_dimensions
                        .lock()
                        .expect("dim lock");
                    self.entity_dir
                        .all_players()
                        .into_iter()
                        .filter(|s| dims.get(&s.uuid).is_some_and(|d| d.path() == "the_end"))
                        .map(|s| s.pos)
                        .collect()
                };
                fight.tick(&end_players, &self.bossbars);
            }

            let cur_tick = self.overworld.clock.game_time.max(0) as u64;
            let due_sched = self
                .functions
                .schedule
                .lock()
                .expect("sched lock")
                .pop_due(cur_tick);
            if !due_sched.is_empty() {
                let console = self.command_source_console();
                for ev in due_sched {
                    if let Ok(id) = lux_core::Identifier::parse(&ev.target) {
                        let funcs = {
                            let lib = self.functions.library.read().expect("fn lock");
                            if ev.is_tag {
                                lib.get_tag(&id)
                            } else {
                                lib.get_function(&id).into_iter().collect()
                            }
                        };
                        crate::server::commands::function_command::execute_function_list(
                            &console, &funcs, None,
                        );
                    }
                }
            }
            if self.has_tick_functions {
                let tick_fns = self
                    .functions
                    .library
                    .read()
                    .expect("fn lock")
                    .get_tag(&lux_core::Identifier::vanilla("tick"));
                if !tick_fns.is_empty() {
                    let console = self.command_source_console();
                    crate::server::commands::function_command::execute_function_list(
                        &console, &tick_fns, None,
                    );
                }
            }
        }

        // Drain events produced by sequential or concurrent region ticks
        self.drain_global_events();

        // Off-tick periodic autosave
        self.last_tick_epoch_ms
            .store(epoch_millis_now(), Ordering::Relaxed);
        if self.autosave_enabled.load(Ordering::Acquire)
            && self.config.autosave_interval_ticks > 0
            && self
                .tick_count
                .is_multiple_of(self.config.autosave_interval_ticks)
        {
            self.overworld.save_chunks_and_metadata(
                &self.compute_pool,
                self.config.gamemode,
                self.config.difficulty,
            );
            let extra_stores: Vec<_> = self
                .command_runtime
                .dimensions
                .read()
                .expect("dims lock")
                .iter()
                .filter(|(id, _)| id.path() != "overworld")
                .map(|(_, s)| Arc::clone(s))
                .collect();
            for s in extra_stores {
                s.flush_dirty_chunks(self.overworld.clock.game_time, &self.compute_pool);
            }
        }

        // Periodic unticketed chunk eviction every ~1s to keep long-flight/worldgen RAM flat.
        if self.tick_count.is_multiple_of(20) {
            let mut stores = vec![Arc::clone(&self.overworld.chunk_source.store)];
            {
                let dims = self.command_runtime.dimensions.read().expect("dims lock");
                for (id, st) in dims.iter() {
                    if id.path() != "overworld" {
                        stores.push(Arc::clone(st));
                    }
                }
            }
            let game_time = self.overworld.clock.game_time;
            if self.config.threading.mode == ThreadingMode::Regional {
                if self
                    .unload_in_flight
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    let guard = Arc::clone(&self.unload_in_flight);
                    let pool = Arc::clone(&self.compute_pool);
                    self.compute_pool.spawn_priority(move || {
                        let batch_pool = if pool.worker_count() <= 1 {
                            None
                        } else {
                            Some(pool.as_ref())
                        };
                        for store in stores {
                            let _ = store.unload_unticketed_with_pool(game_time, batch_pool);
                        }
                        guard.store(false, Ordering::Release);
                    });
                }
            } else {
                for store in stores {
                    let _ = store.unload_unticketed(game_time);
                }
            }
        }

        // Network connection tick
        net.tick_connections(self);

        // PlayerList periodic latency broadcast (every 600 ticks)
        self.player_list.tick_latency();

        // Status snapshot & dirty usercache flush every 5 seconds
        if self.last_status_rebuild.elapsed() >= Duration::from_secs(5) {
            self.refresh_status_snapshot();
            if let Some((path, items)) = self.admin.write().take_dirty_usercache_snapshot() {
                if self.config.threading.mode == ThreadingMode::Regional {
                    self.compute_pool.spawn(move || {
                        let _ =
                            crate::server::players::admin_lists::flush_json_array(&path, &items);
                    });
                } else {
                    let _ = crate::server::players::admin_lists::flush_json_array(&path, &items);
                }
            }
        }
        self.metrics
            .coordinator_ticks_total
            .fetch_add(1, Ordering::Relaxed);
        self.metrics
            .coordinator_tick_nanos
            .store(tick_start.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }

    fn drain_global_events(&mut self) {
        let mut status_dirty = false;
        while let Ok(ev) = self.global_rx.try_recv() {
            match ev {
                GlobalEvent::BroadcastChat {
                    sender_name,
                    message,
                } => {
                    tracing::info!(target: "chat", "<{sender_name}> {message}");
                    if let Ok(frame) = PreparedFrame::new(&SystemChat {
                        content: Component::literal(format!("<{sender_name}> {message}")),
                        overlay: false,
                    }) {
                        self.player_list.broadcast_all(&frame);
                    }
                }
                GlobalEvent::BroadcastSystemChat(msg) => {
                    if let Ok(frame) = PreparedFrame::new(&SystemChat {
                        content: *msg,
                        overlay: false,
                    }) {
                        self.player_list.broadcast_all(&frame);
                    }
                }
                GlobalEvent::PlayerLeft {
                    conn_id,
                    uuid,
                    entity_id,
                    name,
                } => {
                    if self.player_list.count() <= 256 {
                        tracing::info!(player = %name, entity_id, "Player left the game");
                    }
                    self.player_list
                        .remove_for_conn(Some(conn_id), uuid, entity_id, &name);
                    if !self.player_list.players.contains_key(&uuid) {
                        self.chat_sessions.write().remove_session(&uuid);
                        self.command_runtime
                            .player_dimensions
                            .lock()
                            .expect("dims lock")
                            .swap_remove(&uuid);
                    }
                    status_dirty = true;
                }
                GlobalEvent::SavePlayerData { uuid, data } => {
                    if let Some(ps) = &self.overworld.player_storage {
                        let ps = Arc::clone(ps);
                        self.compute_pool.spawn(move || {
                            let _ = ps.save(uuid, &data);
                        });
                    }
                }
                GlobalEvent::PlayerGameModeChanged { uuid, mode } => {
                    if let Some(listed) = self.player_list.players.get_mut(&uuid) {
                        listed.game_mode = mode;
                        let mut actions = BitSet::default();
                        actions.set(pi_action::UPDATE_GAME_MODE, true);
                        if let Ok(frame) = PreparedFrame::new(&PlayerInfoUpdate {
                            actions,
                            entries: vec![PlayerInfoEntry {
                                profile_id: uuid,
                                game_mode: mode.get_id(),
                                ..Default::default()
                            }],
                        }) {
                            self.player_list.broadcast_all(&frame);
                        }
                    }
                }
                GlobalEvent::RouteToRegion { target, msg } => {
                    self.scheduler.send_to_region(target, msg);
                }
                GlobalEvent::BroadcastPacket(frame) => {
                    self.player_list.broadcast_all(&frame);
                }
                GlobalEvent::SendPacketToUuid { uuid, frame } => {
                    if let Some(p) = self.player_list.players.get(&uuid) {
                        p.conn.send(frame);
                    }
                }
                GlobalEvent::RequestReload { requester_conn } => {
                    if self.pending_reload.is_none() {
                        let cur_pack = Arc::clone(&self.pack);
                        let (tx, rx) = mpsc::channel();
                        self.compute_pool.spawn(move || {
                            let _ = tx.send(cur_pack.reload());
                        });
                        self.pending_reload = Some((rx, requester_conn));
                    }
                }
                GlobalEvent::SaveAll { flush: _ } => {
                    self.overworld.save_chunks_and_metadata(
                        &self.compute_pool,
                        self.config.gamemode,
                        self.config.difficulty,
                    );
                    let extra_stores: Vec<_> = self
                        .command_runtime
                        .dimensions
                        .read()
                        .expect("dims lock")
                        .iter()
                        .filter(|(id, _)| id.path() != "overworld")
                        .map(|(_, s)| Arc::clone(s))
                        .collect();
                    for s in extra_stores {
                        s.flush_dirty_chunks(self.overworld.clock.game_time, &self.compute_pool);
                    }
                    self.admin.write().save_usercache_if_dirty();
                    tracing::info!("Saved the game");
                }
                GlobalEvent::ReconfigurePlayer(conn_id) => {
                    if let Some((uuid, entity_id, profile, conn, allows_listing)) = self
                        .player_list
                        .players
                        .values()
                        .find(|p| p.conn.id() == conn_id)
                        .map(|p| {
                            (
                                p.profile.id,
                                p.entity_id,
                                p.profile.clone(),
                                p.conn.clone(),
                                p.allows_listing,
                            )
                        })
                    {
                        if let Some((dim_id, rx, rz)) = conn.common().region_dim() {
                            self.scheduler.send_to_region(
                                RegionCoord::new(dim_id, rx, rz),
                                RegionMsg::RemovePlayerForReconfigure(conn_id),
                            );
                            conn.common().clear_region();
                        }
                        self.player_list.remove_for_conn(
                            Some(conn_id),
                            uuid,
                            entity_id,
                            &profile.name,
                        );
                        conn.setup_outbound_protocol(
                            lux_protocol::ConnectionProtocol::Configuration,
                        );
                        conn.setup_inbound_protocol(
                            lux_protocol::ConnectionProtocol::Configuration,
                        );
                        let cookie = CommonListenerCookie {
                            game_profile: profile,
                            latency: 0,
                            client_information: lux_protocol::packets::common::ClientInformation {
                                language: "en_us".into(),
                                view_distance: 10,
                                chat_visibility:
                                    lux_protocol::packets::common::ChatVisibility::Full,
                                chat_colors: true,
                                model_customisation: 0,
                                main_hand: lux_protocol::packets::common::HumanoidArm::Right,
                                text_filtering_enabled: false,
                                allows_listing,
                                particle_status: lux_protocol::packets::common::ParticleStatus::All,
                            },
                            transferred: false,
                        };
                        self.start_configuration(conn, cookie);
                    }
                }
                GlobalEvent::KickNonWhitelisted => {
                    let admin = self.admin.read();
                    if admin.whitelist_enabled && admin.enforce_whitelist {
                        let to_kick: Vec<(ConnRef, Uuid)> = self
                            .player_list
                            .players
                            .values()
                            .filter(|p| {
                                !self.config.operators.contains(&p.profile.id)
                                    && admin.op_level(&p.profile.id) == 0
                                    && !admin.whitelist.contains_key(&p.profile.id)
                            })
                            .map(|p| (p.conn.clone(), p.profile.id))
                            .collect();
                        drop(admin);
                        for (conn, _) in to_kick {
                            conn.disconnect(Component::translatable(
                                "multiplayer.disconnect.not_whitelisted",
                                None,
                                vec![],
                            ));
                        }
                    }
                }
                GlobalEvent::RequestStop => {
                    self.stop_flag.store(true, Ordering::Release);
                    self.state = ServerState::Stopping;
                }
            }
        }
        if status_dirty
            && (self.player_list.count() <= 64
                || self.last_status_rebuild.elapsed() >= Duration::from_millis(250))
        {
            self.refresh_status_snapshot();
        }
    }

    fn poll_pending_reload(&mut self) {
        let Some((rx, requester_conn)) = self.pending_reload.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(new_pack)) => {
                let new_arc = Arc::new(new_pack);
                self.scheduler.set_pack(Arc::clone(&new_arc));
                *self
                    .command_runtime
                    .pack
                    .write()
                    .expect("pack lock poisoned") = Arc::clone(&new_arc);
                {
                    let mut lib = self.functions.library.write().expect("fn lock");
                    lib.functions = new_arc.functions.functions.clone();
                    lib.tags = new_arc.functions.tags.clone();
                    self.has_tick_functions = lib.tags.contains_key("minecraft:tick");
                }
                let load_fns = self
                    .functions
                    .library
                    .read()
                    .expect("fn lock")
                    .get_tag(&lux_core::Identifier::vanilla("load"));
                if !load_fns.is_empty() {
                    let console = self.command_source_console();
                    crate::server::commands::function_command::execute_function_list(
                        &console, &load_fns, None,
                    );
                }
                if let Ok(frame) = PreparedFrame::new(&play::UpdateTags {
                    tags: new_arc.tags.clone(),
                }) {
                    self.player_list.broadcast_all(&frame);
                }
                self.player_list
                    .broadcast_all(&new_arc.play_frames.recipe_book_add);
                self.pack = new_arc;
                tracing::info!("Reloaded datapacks");
            }
            Ok(Err(err)) => {
                tracing::warn!(%err, "failed to reload datapacks");
                let msg = Component::translatable(
                    "commands.reload.failure",
                    Some("Reload failed!".to_string()),
                    Vec::new(),
                )
                .with_color(lux_core::chat::TextColor::RED);
                if let Some(cid) = requester_conn
                    && let Some(listed) = self.player_list.get_by_conn(cid)
                    && let Ok(frame) = PreparedFrame::new(&SystemChat {
                        content: msg,
                        overlay: false,
                    })
                {
                    listed.conn.send(frame);
                }
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.pending_reload = Some((rx, requester_conn));
            }
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
    }

    pub fn refresh_status_snapshot(&mut self) {
        self.last_status_rebuild = Instant::now();
        let snap = build_status_snapshot(&self.config, &self.player_list);
        *self.status_cache.write().expect("status lock poisoned") = snap;
    }

    /// Login finished: create the configuration listener.
    pub fn start_configuration(&mut self, conn: ConnRef, cookie: CommonListenerCookie) {
        let sess = ConfigSession::start_with_extras(
            conn.clone(),
            cookie,
            &self.pack,
            self.config.resource_pack.as_ref(),
            self.config.code_of_conduct.as_deref(),
            &self.config.custom_report_details,
        );
        self.configuring.insert(conn.id(), sess);
    }

    /// `PlayerList#canPlayerLogin`, run for the login listener.
    pub fn verify_login(
        &mut self,
        profile: &GameProfile,
        addr: SocketAddr,
    ) -> Result<(), Box<Component>> {
        let need_cache_update = {
            let admin = self.admin.read();
            self.player_list.can_player_login_with_admin(
                addr,
                profile,
                &self.config.operators,
                &admin,
            )?;
            admin.needs_usercache_update(profile.id, &profile.name)
        };
        if need_cache_update {
            self.admin
                .write()
                .record_user_cache(profile.id, &profile.name);
        }
        let _ = self.player_list.kick_duplicates(profile.id);
        Ok(())
    }

    /// Routes configuration or play packets:
    /// - Configuration packets execute in `self.configuring`
    /// - Play packets are pushed straight to the owning `RegionInbox`!
    pub fn handle_packet(
        &mut self,
        conn: &ConnRef,
        packet: ServerboundPacket,
        _received_millis: i64,
    ) {
        match packet {
            ServerboundPacket::Configuration(cfg_pkt) => {
                let cid = conn.id();
                let finished = if let Some(sess) = self.configuring.get_mut(&cid) {
                    sess.handle_packet(
                        cfg_pkt,
                        &self.pack,
                        &self.overworld.chunk_source.store,
                        &self.compute_pool,
                        monotonic_millis(),
                    )
                } else {
                    false
                };
                if finished && let Some(sess) = self.configuring.swap_remove(&cid) {
                    self.finish_configuration_into_play(sess);
                }
            }
            ServerboundPacket::Play(play_pkt) => {
                if let Some((dim_id, rx, rz)) = conn.common().region_dim() {
                    self.scheduler.send_to_region(
                        RegionCoord::new(dim_id, rx, rz),
                        RegionMsg::Packet {
                            conn_id: conn.id(),
                            seq: 0,
                            packet: ServerboundPacket::Play(play_pkt),
                        },
                    );
                }
            }
        }
    }

    pub fn handle_play_packet(
        &mut self,
        conn: &ConnRef,
        seq: u64,
        packet: ServerboundPacket,
        _received_millis: i64,
    ) {
        if let Some((dim_id, rx, rz)) = conn.common().region_dim() {
            self.scheduler.send_to_region(
                RegionCoord::new(dim_id, rx, rz),
                RegionMsg::Packet {
                    conn_id: conn.id(),
                    seq,
                    packet,
                },
            );
        }
    }

    fn finish_configuration_into_play(&mut self, sess: ConfigSession) {
        let profile = sess.cookie.game_profile;
        let (need_cache_update, combined_ops) = {
            let admin = self.admin.read();
            if let Err(reason) = self.player_list.can_player_login_with_admin(
                sess.conn.remote_address(),
                &profile,
                &self.config.operators,
                &admin,
            ) {
                sess.conn.disconnect(*reason);
                return;
            }
            let need_cache = admin.needs_usercache_update(profile.id, &profile.name);
            let mut ops = self.config.operators.clone();
            if !admin.ops.is_empty() {
                for u in admin.ops.keys() {
                    if !ops.contains(u) {
                        ops.push(*u);
                    }
                }
            }
            (need_cache, ops)
        };
        if need_cache_update {
            self.admin
                .write()
                .record_user_cache(profile.id, &profile.name);
        }
        self.player_list.kick_duplicates(profile.id);
        let server_data = ServerData {
            motd: Component::literal(&self.config.motd),
            icon_bytes: self.config.status_favicon_bytes.clone(),
        };
        let rt = &self.command_runtime;
        let sched_ref = &self.scheduler;
        let profile_id = profile.id;
        let resolve_join_dim = |raw_dim: &str| {
            let dim = lux_core::Identifier::parse(raw_dim)
                .unwrap_or_else(|_| lux_core::Identifier::vanilla("overworld"));
            if dim.path() == "overworld" {
                rt.set_player_dimension(profile_id, dim.clone());
                return (0u16, dim, 0, -63, true);
            }
            let store = {
                let mut dims = rt.dimensions.write().expect("dims lock");
                if let Some(existing) = dims.get(&dim) {
                    Arc::clone(existing)
                } else {
                    let pack_guard = rt.pack.read().expect("pack lock");
                    let biome_names: Vec<String> = pack_guard
                        .synced_registries
                        .iter()
                        .find(|r| r.name.path() == "worldgen/biome")
                        .map(|r| r.entries.iter().map(|e| e.name.to_string()).collect())
                        .unwrap_or_default();
                    let biome_count = biome_names.len().max(1) as i32;
                    let (dkind, def_biome) = match dim.path() {
                        "the_nether" => (
                            lux_worldgen::DimensionKind::Nether,
                            pack_guard
                                .registry_id("minecraft:worldgen/biome", "minecraft:nether_wastes")
                                .unwrap_or(0),
                        ),
                        "the_end" => (
                            lux_worldgen::DimensionKind::End,
                            pack_guard
                                .registry_id("minecraft:worldgen/biome", "minecraft:the_end")
                                .unwrap_or(0),
                        ),
                        _ => (
                            lux_worldgen::DimensionKind::Overworld,
                            pack_guard
                                .registry_id("minecraft:worldgen/biome", "minecraft:plains")
                                .unwrap_or(41),
                        ),
                    };
                    let ng = Arc::new(
                        crate::world::level::levelgen::noise_level_source::NoiseLevelSource::new(
                            rt.world_seed,
                            dkind,
                            def_biome,
                            biome_count,
                        ),
                    );
                    let dim_storage = rt.world_dir.as_ref().map(|wd| {
                        let sub = match dim.path() {
                            "the_nether" => wd.join("DIM-1").join("region"),
                            "the_end" => wd.join("DIM1").join("region"),
                            other => wd
                                .join("dimensions")
                                .join("minecraft")
                                .join(other)
                                .join("region"),
                        };
                        let _ = std::fs::create_dir_all(&sub);
                        Arc::new(
                            crate::world::level::chunk::storage::region_file::RegionFileStorage::new(
                                sub,
                                rt.region_compression,
                            ),
                        )
                    });
                    let s = Arc::new(ShardedChunkStore::new_noise(
                        ng,
                        rt.precompress_chunks,
                        dim_storage,
                        biome_names,
                    ));
                    s.set_network_compression_threshold(rt.network_compression_threshold);
                    dims.insert(dim.clone(), Arc::clone(&s));
                    s
                }
            };
            let dim_id = sched_ref.register_dimension(dim.clone(), Arc::clone(&store));
            let dim_type = rt
                .pack
                .read()
                .expect("pack lock")
                .registry_id("minecraft:dimension_type", &dim.to_string())
                .unwrap_or(0);
            let sea_level = if dim.path() == "the_nether" { 32 } else { 63 };
            rt.set_player_dimension(profile_id, dim.clone());
            (dim_id, dim, dim_type, sea_level, false)
        };
        place_new_player_in_dimensions(
            &mut self.player_list,
            &self.scheduler,
            self.config.threading.region_shift,
            sess.conn,
            profile,
            sess.cookie.client_information,
            sess.cookie.transferred,
            self.overworld.spawn_pos,
            self.config.gamemode,
            self.config.difficulty,
            self.config.online_mode,
            self.config.world_seed,
            &combined_ops,
            &self.commands,
            &self.overworld.clock,
            &self.overworld.border,
            &self.tick_rate,
            &self.scoreboard,
            &self.bossbars,
            &self.gamerules,
            &self.pack,
            Some(&server_data),
            self.overworld.player_storage.as_deref(),
            Some(&resolve_join_dim),
        );
        if self.player_list.count() <= 64
            || self.last_status_rebuild.elapsed() >= Duration::from_millis(250)
        {
            self.refresh_status_snapshot();
        }
    }

    /// `Connection#tick` → `PacketListener#tick` for one connection.
    pub fn tick_listener(&mut self, conn: &ConnRef) {
        let now_ms = monotonic_millis();
        if let Some((dim_id, rx, rz)) = conn.common().region_dim() {
            crate::server::network::server_common_packet_listener_impl::keep_connection_alive(
                conn, now_ms, true,
            );
            let _ = (dim_id, rx, rz);
        }
    }

    /// `PacketListener#onDisconnect`, delivered through the FIFO.
    pub fn handle_disconnection(&mut self, conn: &ConnRef, _reason: Component) {
        let cid = conn.id();
        self.configuring.swap_remove(&cid);
        if let Some((dim_id, rx, rz)) = conn.common().region_dim() {
            conn.common().clear_region();
            self.scheduler.send_to_region(
                RegionCoord::new(dim_id, rx, rz),
                RegionMsg::RemovePlayer(cid),
            );
        } else if let Some(listed) = self.player_list.get_by_conn(cid).cloned() {
            self.player_list.remove_for_conn(
                Some(cid),
                listed.profile.id,
                listed.entity_id,
                &listed.profile.name,
            );
            if !self.player_list.players.contains_key(&listed.profile.id) {
                self.chat_sessions
                    .write()
                    .remove_session(&listed.profile.id);
                self.command_runtime
                    .player_dimensions
                    .lock()
                    .expect("dims lock")
                    .swap_remove(&listed.profile.id);
            }
            if self.player_list.count() <= 64
                || self.last_status_rebuild.elapsed() >= Duration::from_millis(250)
            {
                self.refresh_status_snapshot();
            }
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, ServerState::Starting | ServerState::Running)
    }

    // port: net.minecraft.server.MinecraftServer#halt h=f9bf9852
    pub fn halt(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        self.state = ServerState::Stopping;
    }
}

pub fn build_status_snapshot(config: &ServerConfig, player_list: &PlayerList) -> StatusSnapshot {
    let online = player_list.count() as i32;
    let mut sample = Vec::new();
    if !config.hide_online_players {
        for p in player_list.players.values().take(12) {
            if p.allows_listing {
                sample.push(json!({
                    "id": p.profile.id.to_string(),
                    "name": p.profile.name,
                }));
            } else {
                sample.push(json!({
                    "id": "00000000-0000-0000-0000-000000000000",
                    "name": "Anonymous Player",
                }));
            }
        }
    }

    let mut players_obj = serde_json::Map::new();
    players_obj.insert("max".into(), json!(config.max_players));
    players_obj.insert("online".into(), json!(online));
    if !sample.is_empty() {
        players_obj.insert("sample".into(), serde_json::Value::Array(sample));
    }

    let mut root = serde_json::Map::new();
    root.insert("description".into(), json!({ "text": config.motd }));
    root.insert("players".into(), serde_json::Value::Object(players_obj));
    root.insert(
        "version".into(),
        json!({
            "name": lux_data::version::NAME,
            "protocol": lux_data::version::PROTOCOL,
        }),
    );
    if let Some(fav) = &config.status_favicon {
        root.insert("favicon".into(), json!(fav));
    }
    root.insert(
        "enforcesSecureChat".into(),
        json!(config.enforce_secure_profile),
    );

    StatusSnapshot {
        status_json: serde_json::Value::Object(root),
        online_players: online,
        max_players: config.max_players,
        motd: config.motd.clone(),
    }
}

pub fn epoch_millis_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// Keep unused play import clean if needed
#[allow(dead_code)]
fn _keep_play_ref(_: play::Clientbound) {}
