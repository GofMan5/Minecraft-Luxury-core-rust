//! port: net.minecraft.commands.CommandSourceStack @26.3

use std::sync::Arc;

use lux_core::chat::Component;
use lux_core::{BlockPos, ChunkPos, GameType, Identifier, ItemStack, Vec3};
use lux_nbt::CompoundTag;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::SystemChat;
use uuid::Uuid;

use crate::commands::arguments::extra_arguments::EntityAnchor;
use crate::commands::commands::Commands;
use crate::commands::functions::SharedFunctionManager;
use crate::commands::tick_rate::SharedTickRateManager;
use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::entity_dir::{EntitySnapshot, ShardedEntityDirectory};
use crate::server::network::connection::{ConnId, ConnRef};
use crate::world::entity::damage_source::DamageKind;
use crate::world::entity::sim_entity::SimEntity;
use crate::world::level::gamerules::SharedGameRules;
use crate::world::level::lighting::threaded_level_light_engine::ChunkLightUpdate;
use crate::world::level::storage::command_storage::SharedCommandStorage;
use crate::world::scores::bossbar::SharedBossBars;
use crate::world::scores::scoreboard::SharedScoreboard;
/// Operations a command execution needs against the multi-core server without taking a global
/// lock over regions.
use lux_protocol::packets::play::AttributeOperation as AttrOp;

#[derive(Debug, Clone)]
pub enum AttributeAction {
    BaseSet(f64),
    AddModifier(lux_core::Identifier, f64, AttrOp),
    RemoveModifier(lux_core::Identifier),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdvancementMode {
    Everything,
    Only,
    From,
    Through,
    Until,
}

pub type CompletionCallback = Arc<dyn Fn(bool, i32) + Send + Sync>;

pub trait CommandRuntime: Send + Sync {
    fn entity_dir(&self) -> &ShardedEntityDirectory;
    fn chunks(&self) -> &ShardedChunkStore;
    fn scoreboard(&self) -> &SharedScoreboard;
    fn bossbars(&self) -> &SharedBossBars;
    fn gamerules(&self) -> &SharedGameRules;
    fn storage(&self) -> &SharedCommandStorage;
    fn tick_manager(&self) -> &SharedTickRateManager;
    fn functions(&self) -> &SharedFunctionManager;
    fn dispatcher(&self) -> Option<&Commands>;
    fn world_seed(&self) -> i64;
    fn world_time(&self) -> (i64, i64);
    fn set_world_time(&self, day_time: Option<i64>, add_time: Option<i64>);
    fn set_weather(&self, rain: bool, thunder: bool, clear_ticks: i32);
    fn broadcast_system_chat(&self, msg: Component);
    fn broadcast_global_packet(&self, frame: PreparedFrame);
    fn send_packet_to_uuid(&self, uuid: Uuid, frame: PreparedFrame);
    fn send_to_conn(&self, conn_id: ConnId, msg: Component);
    fn kick_player(&self, uuid: Uuid, reason: Component);
    fn set_player_game_mode(&self, uuid: Uuid, mode: GameType);
    fn teleport_player(&self, uuid: Uuid, pos: Vec3, y_rot: f32, x_rot: f32);
    fn give_item(&self, target_uuid: Uuid, stack: ItemStack);
    fn clear_inventory(
        &self,
        target_uuid: Uuid,
        item_filter: Option<String>,
        max_count: Option<i32>,
        requester_conn: Option<ConnId>,
    );
    fn replace_entity_slot(&self, target_uuid: Uuid, slot_name: String, stack: ItemStack);
    fn broadcast_chunk_frame(&self, chunk_pos: ChunkPos, frame: PreparedFrame);
    fn broadcast_light_updates(&self, updates: Vec<ChunkLightUpdate>);
    fn schedule_neighbor_updates(&self, updates: Vec<(BlockPos, BlockPos)>);
    fn notify_block_placed(&self, pos: BlockPos, state: u16);
    fn set_block_nbt(&self, pos: BlockPos, nbt: CompoundTag);
    fn set_entity_tag(&self, entity_id: i32, tag: String, add: bool);
    fn merge_entity_nbt(&self, entity_id: i32, nbt: CompoundTag);
    fn add_experience(&self, target_uuid: Uuid, amount: i32, levels: bool, set: bool);
    fn request_stop(&self);
    fn request_reload(&self, requester_conn: Option<ConnId>);
    fn max_players(&self) -> i32;
    fn spawn_sim_entity(&self, entity: SimEntity);
    fn kill_entity(&self, snapshot: &EntitySnapshot);
    fn damage_entity(&self, snapshot: &EntitySnapshot, kind: DamageKind, amount: f32);
    fn apply_effect(
        &self,
        target_uuid: Uuid,
        effect_name: Option<String>,
        duration_ticks: i32,
        amplifier: i32,
        clear: bool,
    );
    fn modify_attribute(&self, target_uuid: Uuid, attr_name: String, action: AttributeAction);
    fn pack(&self) -> Arc<crate::server::packs::vanilla_pack::VanillaPack>;
    fn enchant_item(&self, target_uuid: Uuid, ench_id: i32, level: i32);
    fn advancement_op(
        &self,
        target_uuid: Uuid,
        grant: bool,
        mode: AdvancementMode,
        adv_id: Option<String>,
        crit: Option<String>,
    );
    fn recipe_op(&self, target_uuid: Uuid, give: bool, recipe_id: Option<String>);
    fn world_border_get(&self) -> f64;
    fn world_border_set(&self, size: f64, lerp_ms: i64);
    fn world_border_center(&self, x: f64, z: f64);
    fn teleport_dimension(&self, target_uuid: Uuid, dim: Identifier, pos: Vec3);
    fn player_dimension(&self, target_uuid: Uuid) -> Identifier;
    fn set_player_dimension(&self, _target_uuid: Uuid, _dim: Identifier) {}
    fn emit_game_event(&self, pos: Vec3, kind: crate::world::level::gameevent::GameEventKind);
    fn admin(&self) -> Option<crate::server::players::admin_lists::SharedAdminState> {
        None
    }
    fn signed_chat(&self) -> Option<crate::server::network::signed_chat::SharedSignedChat> {
        None
    }
    fn save_all(&self, _flush: bool) {}
    fn set_autosave(&self, _enabled: bool) {}
    fn set_player_permission(&self, _uuid: Uuid, _level: u8) {}
    fn kick_non_whitelisted(&self) {}
    fn pvp_enabled(&self) -> bool {
        true
    }
    fn allow_nether(&self) -> bool {
        true
    }
    fn spawn_protection(&self) -> i32 {
        0
    }
    fn enable_command_block(&self) -> bool {
        false
    }
    fn op_permission_level(&self) -> u8 {
        4
    }
    fn function_permission_level(&self) -> u8 {
        2
    }
    fn require_resource_pack(&self) -> bool {
        false
    }
    fn world_spawn_pos(&self) -> Vec3 {
        Vec3::ZERO
    }
    fn is_difficulty_locked(&self) -> bool {
        false
    }
    fn set_difficulty_locked(&self, _locked: bool) {}
    fn has_any_operators(&self) -> bool {
        false
    }
    fn reconfigure_player(&self, _conn_id: ConnId) {}
}

#[derive(Clone)]
pub struct CommandSourceStack {
    pub entity_id: Option<i32>,
    pub uuid: Option<Uuid>,
    pub conn_id: Option<ConnId>,
    pub conn: Option<ConnRef>,
    pub name: String,
    pub pos: Vec3,
    pub dimension: Identifier,
    pub y_rot: f32,
    pub x_rot: f32,
    pub permission_level: u8,
    pub anchor: EntityAnchor,
    pub silent: bool,
    pub on_complete: Option<CompletionCallback>,
    pub runtime: Option<Arc<dyn CommandRuntime>>,
    pub feedback: Arc<std::sync::Mutex<Vec<Component>>>,
}

impl CommandSourceStack {
    pub fn for_console(runtime: Arc<dyn CommandRuntime>) -> Self {
        Self {
            entity_id: None,
            uuid: None,
            conn_id: None,
            conn: None,
            name: "Server".to_string(),
            pos: Vec3::ZERO,
            dimension: Identifier::vanilla("overworld"),
            y_rot: 0.0,
            x_rot: 0.0,
            permission_level: 4,
            anchor: EntityAnchor::Feet,
            silent: false,
            on_complete: None,
            runtime: Some(runtime),
            feedback: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    pub fn for_player(
        snap: &EntitySnapshot,
        conn: ConnRef,
        permission_level: u8,
        runtime: Arc<dyn CommandRuntime>,
    ) -> Self {
        let dimension = runtime.player_dimension(snap.uuid);
        Self {
            entity_id: Some(snap.entity_id),
            uuid: Some(snap.uuid),
            conn_id: Some(snap.conn_id),
            conn: Some(conn),
            name: snap.name.to_string(),
            pos: snap.pos,
            dimension,
            y_rot: snap.y_rot,
            x_rot: snap.x_rot,
            permission_level,
            anchor: EntityAnchor::Feet,
            silent: false,
            on_complete: None,
            runtime: Some(runtime),
            feedback: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    pub fn dummy_for_permission(permission_level: u8) -> Self {
        Self {
            entity_id: None,
            uuid: None,
            conn_id: None,
            conn: None,
            name: String::new(),
            pos: Vec3::ZERO,
            dimension: Identifier::vanilla("overworld"),
            y_rot: 0.0,
            x_rot: 0.0,
            permission_level,
            anchor: EntityAnchor::Feet,
            silent: false,
            on_complete: None,
            runtime: None,
            feedback: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    pub fn with_pos(mut self, pos: Vec3) -> Self {
        self.pos = pos;
        self
    }

    pub fn with_dimension(mut self, dim: Identifier) -> Self {
        self.dimension = dim;
        self
    }

    pub fn with_rot(mut self, y_rot: f32, x_rot: f32) -> Self {
        self.y_rot = y_rot;
        self.x_rot = x_rot;
        self
    }

    pub fn with_anchor(mut self, anchor: EntityAnchor) -> Self {
        self.anchor = anchor;
        self
    }

    pub fn with_entity(mut self, snap: &EntitySnapshot) -> Self {
        self.entity_id = Some(snap.entity_id);
        self.uuid = Some(snap.uuid);
        self.conn_id = if snap.is_player {
            Some(snap.conn_id)
        } else {
            None
        };
        self.conn = snap.conn.clone();
        self.name = snap.name.to_string();
        self
    }

    pub fn with_suppressed_output(mut self) -> Self {
        self.silent = true;
        self
    }

    pub fn with_callback(mut self, cb: CompletionCallback) -> Self {
        let prev = self.on_complete.take();
        self.on_complete = Some(Arc::new(move |ok, val| {
            if let Some(p) = &prev {
                p(ok, val);
            }
            cb(ok, val);
        }));
        self
    }

    pub fn notify_complete(&self, ok: bool, val: i32) {
        if let Some(cb) = &self.on_complete {
            cb(ok, val);
        }
    }

    pub fn eye_pos(&self) -> Vec3 {
        self.anchor.apply(self.pos)
    }

    pub fn has_permission(&self, level: u8) -> bool {
        self.permission_level >= level
    }

    pub fn send_success(&self, msg: Component) {
        if self.silent {
            return;
        }
        if let Some(conn) = &self.conn
            && let Ok(f) = PreparedFrame::new(&SystemChat {
                content: msg.clone(),
                overlay: false,
            })
        {
            conn.send(f);
        }
        self.feedback.lock().expect("feedback lock").push(msg);
    }

    pub fn send_failure(&self, msg: Component) {
        if self.silent {
            return;
        }
        let red = msg.with_color(lux_core::chat::TextColor::RED);
        self.send_success(red);
    }

    pub fn runtime(&self) -> Option<&dyn CommandRuntime> {
        self.runtime.as_deref()
    }
}
