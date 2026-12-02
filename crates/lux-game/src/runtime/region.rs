//! Spatial region state (`RegionWorld`), lock-free/fine-grained `RegionInbox`, global event
//! channel, and server-wide multi-core telemetry (`ServerMetrics`).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};

use indexmap::{IndexMap, IndexSet};
use lux_core::chat::{Component, TextColor};
use lux_core::item::ComponentValue;
use lux_core::{BlockPos, ChunkPos, GameType, Identifier, ItemStack, Vec3};
use lux_data::builtin_registries::{DATA_COMPONENT_TYPE, PARTICLE_TYPE, SOUND_EVENT};
use lux_jcompat::mth;
use lux_protocol::codec::{VarInt, nbt::Trusted};
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{
    self, BlockChangedAck, BlockEntityData, Explode, ExplosionParticleInfo, Holder,
    InteractionHand, OpenScreen, RemoveEntities, SelectAdvancementsTab, SetEquipment, SetHeldSlot,
    SwingAnimation, SwingAnimationPacket, SwingAnimationType, TakeItemEntity,
    WeightedExplosionParticle,
};
use lux_protocol::types::{Particle, ParticleOptions};
use uuid::Uuid;

use crate::commands::command_source_stack::{
    AdvancementMode, AttributeAction, CommandRuntime, CommandSourceStack,
};
use crate::commands::commands::Commands;
use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;
use crate::runtime::entity_dir::ShardedEntityDirectory;
use crate::server::level::chunk_map::{
    update_player_chunk_view, update_player_chunk_view_with_tickets,
};
use crate::server::level::chunk_tracking_view::ChunkTrackingView;
use crate::server::level::server_player::ServerPlayer;
use crate::server::level::server_player_game_mode::{
    BlockActionEffects, ServerPlayerGameMode, push_block_update,
};
use crate::server::network::connection::{ConnId, ServerboundPacket};
use crate::server::network::server_game_packet_listener_impl;
use crate::server::packs::vanilla_pack::VanillaPack;
use crate::server::players::player_list::next_entity_id;
use crate::world::entity::ai::{AiBreedCandidate, AiTargetCandidate};
use crate::world::entity::damage_source::{DamageKind, DamageSource};
use crate::world::entity::entity::flags as entity_flags;
use crate::world::entity::mob::MobCategory;
use crate::world::entity::mob_effect::MobEffectInstance;
use crate::world::entity::raid::{Raid, RaidStatus};
use crate::world::entity::sim_entity::{SimEntity, SimEntityKind, SimHitTarget, SimTickEffects};
use crate::world::inventory::container_menu::{MenuEvalContext, OpenMenuKind};
use crate::world::inventory::player_inventory::PlayerInventory;
use crate::world::item::alchemy::potion_effects;
use crate::world::item::crafting::RecipeBook;
use crate::world::item::enchantment::apply_enchantments_to_stack;
use crate::world::item::item_props::{attack_damage, food_properties, hurt_item};
use crate::world::level::block::block_entities::BlockEntityDataModel;
use crate::world::level::block_state_props::{
    block_name, block_registry_id, default_state_by_name,
};
use crate::world::level::explosion::{ExplosionEntityTarget, run_explosion};
use crate::world::level::lighting::threaded_level_light_engine::ChunkLightUpdate;
use crate::world::level::material::flowing_fluid::{FluidKind, FluidWorld, tick_fluid};
use crate::world::level::natural_spawner::{NaturalSpawner, should_despawn};
use crate::world::level::poi::PoiManager;
use crate::world::level::redstone::components::on_comparator_neighbor_changed;
use crate::world::level::redstone::neighbor_updater::{
    CollectingNeighborUpdater, RedstoneWorld, execute_neighbor_change, notify_neighbors_around,
    on_block_placed, run_scheduled_block_tick,
};
use crate::world::level::redstone::piston::{tick_moving_piston, trigger_piston_event};
use crate::world::level::redstone::signals::lever_attached_direction;
use crate::world::level::saveddata::maps::SharedMapStorage;
use crate::world::level::storage::player_data_storage::PlayerSavedData;
use crate::world::ticks::level_ticks::{
    BlockEventData, RegionTickAccess, ScheduledTick, TickKind, TickPriority,
};

/// Scheduler execution mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThreadingMode {
    /// Full multi-core regionized ticking across a `RegionScheduler` thread pool + parallel `ComputePool`.
    #[default]
    Regional,
    /// Single-loop deterministic execution for strict vanilla `golden_vs_vanilla` differential tests.
    Sequential,
}

#[derive(Debug, Clone, Copy)]
pub struct RegionConfig {
    /// Power-of-two chunk width of one spatial region (`shift = 4` => 16×16 chunks).
    pub region_shift: u8,
    pub mode: ThreadingMode,
    pub tick_threads: usize,
    pub compute_threads: usize,
}

impl Default for RegionConfig {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let io_reserve = (cpus / 4).max(1);
        let tick_threads = cpus.saturating_sub(io_reserve).clamp(2, 32);
        Self {
            region_shift: 4,
            mode: ThreadingMode::Regional,
            tick_threads,
            compute_threads: ComputePool::default_worker_count(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegionCoord {
    pub rx: i32,
    pub rz: i32,
}

impl RegionCoord {
    pub fn from_chunk(chunk: ChunkPos, shift: u8) -> Self {
        Self {
            rx: chunk.x >> shift,
            rz: chunk.z >> shift,
        }
    }
}

#[derive(Debug, Default)]
#[repr(align(64))]
struct CachePad;

/// Atomic telemetry counters updated by IO, compute, and region tick threads.
/// Each hot atomic occupies its own 64-byte cache line to avoid cross-core false sharing.
#[derive(Debug, Default)]
#[repr(C)]
pub struct ServerMetrics {
    pub region_ticks_total: AtomicU64,
    _pad0: CachePad,
    pub cross_region_handoffs: AtomicU64,
    _pad1: CachePad,
    pub active_tick_workers: AtomicUsize,
    _pad2: CachePad,
    pub packets_routed: AtomicU64,
    _pad3: CachePad,
    pub last_tick_nanos: AtomicU64,
}

impl ServerMetrics {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Messages delivered to a specific region's mailbox.
pub enum RegionMsg {
    Packet {
        conn_id: ConnId,
        seq: u64,
        packet: ServerboundPacket,
    },
    SpawnPlayer(Box<ServerPlayer>),
    HandoffPlayer(Box<ServerPlayer>),
    RemovePlayer(ConnId),
    TeleportPlayer {
        uuid: Uuid,
        pos: Vec3,
        y_rot: f32,
        x_rot: f32,
    },
    TeleportAndDamage {
        uuid: Uuid,
        pos: Vec3,
        y_rot: f32,
        x_rot: f32,
        kind: DamageKind,
        amount: f32,
    },
    SetGameMode {
        uuid: Uuid,
        mode: GameType,
    },
    KickPlayer {
        uuid: Uuid,
        reason: Box<Component>,
    },
    ApplyLightUpdate {
        chunk_pos: ChunkPos,
        light_data: Box<lux_protocol::types::LightData>,
    },
    BroadcastChunkPacket {
        chunk_pos: ChunkPos,
        frame: PreparedFrame,
    },
    NeighborChanged {
        pos: BlockPos,
        from_pos: BlockPos,
    },
    BlockPlaced {
        pos: BlockPos,
        state: u16,
    },
    ScheduleTick(ScheduledTick),
    QueueBlockEvent(BlockEventData),
    TrackMovingPiston(BlockPos),
    GiveItem {
        uuid: Uuid,
        stack: ItemStack,
    },
    ClearInventory {
        uuid: Uuid,
        item_filter: Option<String>,
        max_count: Option<i32>,
        requester_conn: Option<ConnId>,
    },
    ReplaceEntitySlot {
        uuid: Uuid,
        slot_name: String,
        stack: ItemStack,
    },
    SyncBlockContainerViewers {
        pos: BlockPos,
    },
    SpawnSimEntity(Box<SimEntity>),
    HandoffSimEntity(Box<SimEntity>),
    KillSimEntity {
        entity_id: i32,
    },
    DamagePlayer {
        target_uuid: Uuid,
        source: DamageSource,
        amount: f32,
        knockback: Vec3,
    },
    ApplyEffect {
        target_uuid: Uuid,
        effect_name: Option<String>,
        duration_ticks: i32,
        amplifier: i32,
        clear: bool,
    },
    ModifyAttribute {
        target_uuid: Uuid,
        attr_name: String,
        action: AttributeAction,
    },
    TriggerExplosion {
        source_id: Option<i32>,
        center: Vec3,
        radius: f32,
    },
    ModifyEntityTag {
        entity_id: i32,
        tag: String,
        add: bool,
    },
    ModifyExperience {
        target_uuid: Uuid,
        amount: i32,
        levels: bool,
        set: bool,
    },
    MergeEntityNbt {
        entity_id: i32,
        nbt: lux_nbt::CompoundTag,
    },
    EnchantHeldItem {
        target_uuid: Uuid,
        ench_id: i32,
        level: i32,
    },
    AdvancementOp {
        target_uuid: Uuid,
        grant: bool,
        mode: AdvancementMode,
        adv_id: Option<String>,
        crit: Option<String>,
    },
    RecipeOp {
        target_uuid: Uuid,
        give: bool,
        recipe_id: Option<String>,
    },
    SetPermissionLevel {
        uuid: Uuid,
        level: u8,
    },
}

/// Thread-safe per-region inbox drained at the beginning of each region tick.
#[derive(Default)]
pub struct RegionInbox {
    queue: Mutex<VecDeque<RegionMsg>>,
}

impl RegionInbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, msg: RegionMsg) {
        self.queue
            .lock()
            .expect("region inbox poisoned")
            .push_back(msg);
    }

    pub fn is_empty(&self) -> bool {
        self.queue.lock().expect("region inbox poisoned").is_empty()
    }

    pub fn drain_all(&self) -> Vec<RegionMsg> {
        let mut q = self.queue.lock().expect("region inbox poisoned");
        if q.is_empty() {
            return Vec::new();
        }
        std::mem::take(&mut *q).into()
    }
}

/// Events sent from regions to the global coordinator (`PlayerList` / chat / leave / routing).
pub enum GlobalEvent {
    BroadcastChat {
        sender_name: String,
        message: String,
    },
    BroadcastSystemChat(Box<Component>),
    PlayerLeft {
        conn_id: ConnId,
        uuid: Uuid,
        entity_id: i32,
        name: String,
    },
    SavePlayerData {
        uuid: Uuid,
        data: Box<PlayerSavedData>,
    },
    PlayerGameModeChanged {
        uuid: Uuid,
        mode: GameType,
    },
    RouteToRegion {
        target: RegionCoord,
        msg: RegionMsg,
    },
    BroadcastPacket(PreparedFrame),
    SendPacketToUuid {
        uuid: Uuid,
        frame: PreparedFrame,
    },
    RequestReload {
        requester_conn: Option<ConnId>,
    },
    SaveAll {
        flush: bool,
    },
    KickNonWhitelisted,
    ReconfigurePlayer(ConnId),
    RequestStop,
}

/// Callback interface allowing a `RegionWorld` to forward cross-region migrations and global
/// events without holding any lock on other regions.
pub trait RegionRouter: Send + Sync {
    fn send_to_region(&self, coord: RegionCoord, msg: RegionMsg);
    /// Enqueues `msg` only if `coord` is already registered in the scheduler (avoids creating
    /// empty phantom `RegionWorld` instances during neighbor chunk/entity broadcasts).
    fn send_if_exists(&self, coord: RegionCoord, msg: RegionMsg);
    fn emit_global(&self, event: GlobalEvent);
}

/// Owned spatial region (`ServerLevel` slice) ticked exclusively by one worker thread at a time.
pub struct RegionWorld {
    pub coord: RegionCoord,
    pub inbox: Arc<RegionInbox>,
    pub players: IndexMap<ConnId, ServerPlayer>,
    pub entities: IndexMap<i32, SimEntity>,
    pub region_shift: u8,
    pub server_view_distance: i32,
    pub entity_broadcast_pct: i32,
    pub world_seed: i64,
    pub spawn_pos: Vec3,
    pub tick_count: u64,
    pub idle_ticks: u64,
    pub ticks: RegionTickAccess,
    pub torch_toggles: VecDeque<(BlockPos, u64)>,
    pub active_moving_pistons: IndexSet<BlockPos>,
    pub poi: PoiManager,
    pub spawner: NaturalSpawner,
    pub raids: Vec<Raid>,
    pub next_raid_id: i32,

    // Shared concurrent services (no locks over world tick)
    pub chunks: Arc<ShardedChunkStore>,
    pub entity_dir: Arc<ShardedEntityDirectory>,
    pub compute_pool: Arc<ComputePool>,
    pub commands: Arc<Commands>,
    pub command_runtime: Arc<dyn CommandRuntime>,
    pub recipes: Arc<RwLock<Arc<RecipeBook>>>,
    pub pack: Arc<RwLock<Arc<VanillaPack>>>,
    pub pack_epoch: Arc<AtomicU64>,
    pub cached_pack_epoch: u64,
    pub cached_pack: Option<Arc<VanillaPack>>,
    pub cached_recipes: Option<Arc<RecipeBook>>,
    pub maps: Arc<SharedMapStorage>,
    pub router: Arc<dyn RegionRouter>,
    pub metrics: Arc<ServerMetrics>,
    pub stop_flag: Arc<AtomicBool>,
}

impl RegionWorld {
    pub fn player_count(&self) -> usize {
        self.players.len()
    }

    #[inline]
    fn ensure_pack_cached(&mut self) -> (Arc<VanillaPack>, Arc<RecipeBook>) {
        let ep = self.pack_epoch.load(Ordering::Acquire);
        if ep != self.cached_pack_epoch
            || self.cached_pack.is_none()
            || self.cached_recipes.is_none()
        {
            self.cached_pack = Some(Arc::clone(&self.pack.read().expect("pack lock poisoned")));
            self.cached_recipes = Some(Arc::clone(
                &self.recipes.read().expect("recipes lock poisoned"),
            ));
            self.cached_pack_epoch = ep;
        }
        (
            Arc::clone(self.cached_pack.as_ref().expect("pack cached")),
            Arc::clone(self.cached_recipes.as_ref().expect("recipes cached")),
        )
    }

    /// Runs one 20 TPS tick for this spatial region with exclusive ownership (`&mut self`).
    pub fn tick(&mut self) {
        self.tick_count = self.tick_count.wrapping_add(1);
        self.metrics
            .region_ticks_total
            .fetch_add(1, Ordering::Relaxed);

        // 1. Drain inbound messages (packets, spawns, cross-region handoffs, removals)
        let messages = self.inbox.drain_all();
        for msg in messages {
            self.process_message(msg);
        }

        if self.players.is_empty()
            && self.entities.is_empty()
            && self.ticks.is_empty()
            && self.active_moving_pistons.is_empty()
        {
            self.idle_ticks += 1;
            return;
        }
        self.idle_ticks = 0;

        // 2. Entity & connection tick for every owned player (double-tick preserved: tick + do_tick)
        let conn_ids: Vec<ConnId> = self.players.keys().copied().collect();
        let mut status_deaths: Vec<(ConnId, DamageKind)> = Vec::new();
        let mut starve_hits: Vec<ConnId> = Vec::new();
        let mut portal_transfers: Vec<(Uuid, lux_core::Identifier, Vec3)> = Vec::new();
        let natural_regen = self
            .command_runtime
            .gamerules()
            .get_bool("natural_regeneration");
        let (pack_snap, recipes) = self.ensure_pack_cached();
        for cid in &conn_ids {
            if let Some(p) = self.players.get_mut(cid) {
                if p.portal_cooldown > 0 {
                    p.portal_cooldown -= 1;
                } else if let Some(portal_kind) = crate::world::level::portal::is_standing_in_portal(
                    &self.chunks,
                    p.player.living.entity.pos,
                ) {
                    p.portal_cooldown = 300;
                    let cur_dim = self.command_runtime.player_dimension(p.uuid());
                    let next_dim = if portal_kind == "minecraft:end_portal" {
                        if cur_dim.path() == "the_end" {
                            lux_core::Identifier::vanilla("overworld")
                        } else {
                            lux_core::Identifier::vanilla("the_end")
                        }
                    } else if cur_dim.path() == "the_nether" {
                        lux_core::Identifier::vanilla("overworld")
                    } else {
                        lux_core::Identifier::vanilla("the_nether")
                    };
                    if next_dim.path() != "the_nether" || self.command_runtime.allow_nether() {
                        let half_border = self.command_runtime.world_border_get() * 0.5;
                        let dest = crate::world::level::portal::compute_portal_destination(
                            &cur_dim,
                            p.player.living.entity.pos,
                            &next_dim,
                            half_border,
                        );
                        portal_transfers.push((p.uuid(), next_dim, dest));
                    }
                }
                let (expired, hp_changed, fatal_wither) = p.tick();
                for eff_id in expired {
                    p.send_effect_remove(eff_id);
                }
                let (food_sync, starve) =
                    if matches!(p.game_mode, GameType::Survival | GameType::Adventure) {
                        p.player.tick_food(natural_regen, 2)
                    } else {
                        (false, false)
                    };
                if (hp_changed || food_sync) && !fatal_wither {
                    p.sync_health();
                }
                if starve {
                    starve_hits.push(*cid);
                }
                p.sync_attributes();
                if fatal_wither {
                    status_deaths.push((*cid, DamageKind::Wither));
                }
                p.sync_dirty_stats();
                p.sync_advancements_delta(&pack_snap.advancements);
                p.do_tick();
                p.conn.suspend_flushing();
            }
        }
        for (uuid, next_dim, dest) in portal_transfers {
            self.command_runtime
                .teleport_dimension(uuid, next_dim, dest);
        }
        for (cid, kind) in status_deaths {
            self.apply_damage_local(cid, &DamageSource::simple(kind), f32::MAX / 4.0, Vec3::ZERO);
        }
        for cid in starve_hits {
            self.apply_damage_local(
                cid,
                &DamageSource::simple(DamageKind::Starve),
                1.0,
                Vec3::ZERO,
            );
        }

        // 3. Publish fresh snapshots to ShardedEntityDirectory + check cross-region migrations
        let mut migrating: Vec<(ConnId, RegionCoord)> = Vec::new();
        for cid in &conn_ids {
            if let Some(p) = self.players.get_mut(cid) {
                if !p.conn.is_connected() || p.player.living.entity.removed {
                    continue;
                }
                let snap = p.snapshot();
                self.entity_dir.upsert(snap);

                let target_region =
                    RegionCoord::from_chunk(p.player.living.entity.chunk_pos(), self.region_shift);
                if target_region != self.coord {
                    migrating.push((*cid, target_region));
                }
            }
        }

        for (cid, target) in migrating {
            if let Some(mut player) = self.players.shift_remove(&cid) {
                player.conn.resume_flushing();
                player.received_position_this_client_tick = false;
                self.metrics
                    .cross_region_handoffs
                    .fetch_add(1, Ordering::Relaxed);
                let conn = player.conn.clone();
                // Push HandoffPlayer into target's FIFO inbox BEFORE switching IO thread's
                // atomic region route so subsequent packets never overtake HandoffPlayer.
                self.router
                    .send_to_region(target, RegionMsg::HandoffPlayer(Box::new(player)));
                conn.common().set_region(target.rx, target.rz);
            }
        }

        // 3b. Tick simulated non-player entities, process interactions, & handoff across region borders
        let day_time = self.command_runtime.world_time().1;
        if !self.entities.is_empty() {
            let mut need_hit_targets = false;
            let mut need_monster_targets = false;
            for e in self.entities.values() {
                match &e.kind {
                    SimEntityKind::Mob(m) => {
                        if m.species.id == "iron_golem" || m.hurt_by_entity_id.is_some() {
                            need_monster_targets = true;
                        }
                    }
                    _ => {
                        need_hit_targets = true;
                    }
                }
                if need_hit_targets && need_monster_targets {
                    break;
                }
            }

            let mut hit_targets: Vec<SimHitTarget> = Vec::new();
            let mut ai_targets: Vec<AiTargetCandidate> = Vec::with_capacity(self.players.len());
            let mut breed_mates: Vec<AiBreedCandidate> = Vec::new();
            let mut player_positions: Vec<Vec3> = Vec::with_capacity(self.players.len());
            for p in self.players.values() {
                player_positions.push(p.position());
                if !p.player.living.dead {
                    if need_hit_targets {
                        hit_targets.push(SimHitTarget {
                            entity_id: p.entity_id(),
                            conn_id: Some(p.conn.id()),
                            is_player: true,
                            aabb: p.player.living.entity.bounding_box(),
                            pos: p.position(),
                        });
                    }
                    let held = p.player.held_item();
                    let holding_bare = if held.is_empty() {
                        None
                    } else if held.id.namespace() == lux_core::identifier::DEFAULT_NAMESPACE {
                        Some(held.id.path().to_string())
                    } else {
                        Some(String::new())
                    };
                    ai_targets.push(AiTargetCandidate {
                        entity_id: p.entity_id(),
                        conn_id: Some(p.conn.id()),
                        pos: p.position(),
                        is_player: true,
                        is_monster: false,
                        game_mode: p.game_mode,
                        holding_bare,
                        dead: false,
                    });
                }
            }
            if need_hit_targets || need_monster_targets {
                for e in self.entities.values() {
                    if need_hit_targets {
                        let (w, h) = e.dimensions();
                        if w > 0.0 {
                            hit_targets.push(SimHitTarget {
                                entity_id: e.entity.id,
                                conn_id: None,
                                is_player: false,
                                aabb: e.entity.bounding_box_with_size(w, h),
                                pos: e.entity.pos,
                            });
                        }
                    }
                    if let SimEntityKind::Mob(m) = &e.kind {
                        if need_monster_targets && m.species.category == MobCategory::Monster {
                            ai_targets.push(AiTargetCandidate {
                                entity_id: e.entity.id,
                                conn_id: None,
                                pos: e.entity.pos,
                                is_player: false,
                                is_monster: true,
                                game_mode: GameType::Survival,
                                holding_bare: None,
                                dead: m.living.dead,
                            });
                        }
                        if m.in_love > 0 && m.age == 0 {
                            breed_mates.push(AiBreedCandidate {
                                entity_id: e.entity.id,
                                pos: e.entity.pos,
                                species_id: m.species.id,
                                in_love: true,
                            });
                        }
                    }
                }
            } else {
                for e in self.entities.values() {
                    if let SimEntityKind::Mob(m) = &e.kind
                        && m.in_love > 0
                        && m.age == 0
                    {
                        breed_mates.push(AiBreedCandidate {
                            entity_id: e.entity.id,
                            pos: e.entity.pos,
                            species_id: m.species.id,
                            in_love: true,
                        });
                    }
                }
            }

            let mut sim_effects = SimTickEffects::default();
            let sim_ids: Vec<i32> = self.entities.keys().copied().collect();
            let mut removed_sim = Vec::new();
            let mut handoff_sim = Vec::new();
            let mut chunk_reader = crate::runtime::chunk_store::ChunkBlockReader::new(&self.chunks);

            for sid in sim_ids {
                if let Some(ent) = self.entities.get_mut(&sid) {
                    if matches!(ent.kind, SimEntityKind::Mob(_)) {
                        ent.tick_mob_with_reader(
                            &mut chunk_reader,
                            &mut self.poi,
                            day_time,
                            &ai_targets,
                            &breed_mates,
                            &mut sim_effects,
                            &mut next_entity_id,
                        );
                        if let SimEntityKind::Mob(m) = &ent.kind
                            && should_despawn(m, &player_positions)
                        {
                            ent.entity.removed = true;
                        }
                    } else {
                        ent.tick(&self.chunks, &hit_targets, &mut sim_effects);
                    }
                    if ent.entity.removed {
                        removed_sim.push(sid);
                    } else {
                        ent.publish_snapshot(&self.entity_dir);
                        let next_region =
                            RegionCoord::from_chunk(ent.chunk_pos(), self.region_shift);
                        if next_region != self.coord {
                            handoff_sim.push((sid, next_region));
                        }
                    }
                }
            }

            if !removed_sim.is_empty() {
                let mut pkt_ids = Vec::with_capacity(removed_sim.len());
                for rid in removed_sim {
                    self.entities.shift_remove(&rid);
                    self.entity_dir.remove(rid);
                    pkt_ids.push(VarInt(rid));
                }
                if !self.players.is_empty()
                    && let Ok(f) = PreparedFrame::new(&RemoveEntities {
                        entity_ids: pkt_ids,
                    })
                {
                    for p in self.players.values() {
                        p.conn.send(f.clone());
                    }
                }
            }

            for (sid, target) in handoff_sim {
                if let Some(ent) = self.entities.shift_remove(&sid) {
                    self.metrics
                        .cross_region_handoffs
                        .fetch_add(1, Ordering::Relaxed);
                    self.router
                        .send_to_region(target, RegionMsg::HandoffSimEntity(Box::new(ent)));
                }
            }

            self.apply_sim_effects(sim_effects);
        }

        // 4. Chunk tracking view updates, chunk batch sends, and cross-region entity tracking
        let active_ids: Vec<ConnId> = self.players.keys().copied().collect();
        let mut owned_active_chunks: IndexSet<ChunkPos> = IndexSet::new();
        let mut pending_tick_effects = Vec::new();
        for cid in active_ids {
            if let Some(p) = self.players.get_mut(&cid) {
                let mut gm = std::mem::take(&mut p.game_mode_ctrl);
                let eff = gm.tick(p, &self.chunks);
                p.game_mode_ctrl = gm;
                pending_tick_effects.push(eff);

                update_player_chunk_view_with_tickets(p, self.server_view_distance, &self.chunks);
                if let Some(view) = &p.tracking_view {
                    view.for_each(|cp| {
                        if RegionCoord::from_chunk(cp, self.region_shift) == self.coord {
                            owned_active_chunks.insert(cp);
                        }
                    });
                }
                let chunk_pos = p.player.living.entity.chunk_pos();
                p.chunk_sender.send_next_chunks(
                    &p.conn,
                    chunk_pos,
                    &self.chunks,
                    &self.compute_pool,
                );
                let mut tracker = std::mem::take(&mut p.viewer_tracker);
                tracker.update_for_player(
                    p,
                    self.server_view_distance,
                    self.entity_broadcast_pct,
                    &self.entity_dir,
                );
                p.viewer_tracker = tracker;
            }
        }
        for eff in pending_tick_effects {
            self.dispatch_block_effects(eff);
        }

        // 4.5. Scheduled ticks (redstone & fluids), piston BlockEvents, MovingPiston block entities
        self.tick_m6_systems();

        // 5. Region-local random block ticks & furnace block-entity smelting (zero global locks)
        if !owned_active_chunks.is_empty() {
            let active_chunk_vec: Vec<ChunkPos> = owned_active_chunks.iter().copied().collect();
            for cp in owned_active_chunks {
                let (changed_blocks, light_updates, ticked_furnaces) = self
                    .chunks
                    .tick_chunk_blocks_and_entities(cp, self.tick_count as i64, 3, &recipes);
                let mut eff = BlockActionEffects::default();
                for (bpos, st) in changed_blocks {
                    crate::server::level::server_player_game_mode::push_block_update(
                        bpos, st, &mut eff,
                    );
                }
                eff.light_updates = light_updates;
                self.dispatch_block_effects(eff);
                for fpos in ticked_furnaces {
                    self.broadcast_region_msg_to_chunk_viewers(
                        ChunkPos::new(fpos.x >> 4, fpos.z >> 4),
                        RegionMsg::SyncBlockContainerViewers { pos: fpos },
                    );
                }
                // Tick auto command blocks in this chunk when enabled
                if self.command_runtime.enable_command_block()
                    && let Some(ready) = self.chunks.get_ready(cp)
                {
                    let cmd_blocks: Vec<(BlockPos, String)> = ready
                        .chunk
                        .block_entities
                        .iter()
                        .filter_map(BlockEntityDataModel::from_anvil_nbt)
                        .filter_map(|m| match m {
                            BlockEntityDataModel::CommandBlock {
                                pos,
                                command,
                                auto: true,
                                ..
                            } if !command.is_empty() => Some((pos, command)),
                            _ => None,
                        })
                        .collect();
                    for (cb_pos, cmd) in cmd_blocks {
                        let src =
                            CommandSourceStack::for_console(Arc::clone(&self.command_runtime))
                                .with_pos(Vec3::new(
                                    f64::from(cb_pos.x) + 0.5,
                                    f64::from(cb_pos.y) + 0.5,
                                    f64::from(cb_pos.z) + 0.5,
                                ))
                                .with_suppressed_output();
                        self.commands.perform_command(src, &cmd);
                    }
                }
            }

            // 5b. Natural mob spawning & village Raid progression
            let do_mob_spawning = self.command_runtime.gamerules().get_bool("spawn_mobs");
            if do_mob_spawning && !self.players.is_empty() {
                if (self.spawner.tick_counter + 1).is_multiple_of(20) {
                    let player_positions: Vec<Vec3> =
                        self.players.values().map(|p| p.position()).collect();
                    let existing_mobs: Vec<(MobCategory, Vec3, bool)> = self
                        .entities
                        .values()
                        .filter_map(|e| match &e.kind {
                            SimEntityKind::Mob(m) => {
                                Some((m.species.category, e.entity.pos, m.persistent))
                            }
                            _ => None,
                        })
                        .collect();
                    let spawned = self.spawner.tick_spawn(
                        &self.chunks,
                        &active_chunk_vec,
                        &player_positions,
                        &existing_mobs,
                        day_time,
                        do_mob_spawning,
                        &mut next_entity_id,
                    );
                    for mob in spawned {
                        self.spawn_sim_entity_local(SimEntity::from_mob(mob));
                    }
                } else {
                    self.spawner.tick_counter += 1;
                }
            }

            self.tick_raids();
        }
        for p in self.players.values() {
            p.conn.resume_flushing();
        }
    }

    fn tick_raids(&mut self) {
        let bossbars = self.command_runtime.bossbars();
        // Check Bad Omen trigger near village POIs
        let mut trigger_center: Option<(ConnId, BlockPos, i32)> = None;
        for (&cid, p) in &mut self.players {
            if let Some(eff) = p
                .player
                .living
                .effects
                .iter()
                .find(|e| e.bare_name() == "bad_omen")
            {
                let amp = eff.amplifier;
                let pos = p.position();
                let bp = BlockPos::new(mth::floor(pos.x), mth::floor(pos.y), mth::floor(pos.z));
                if self.poi.count_in_range(bp, 48) > 0
                    && !self.raids.iter().any(|r| {
                        r.status == RaidStatus::Ongoing
                            && ((r.center.x - bp.x).pow(2) + (r.center.z - bp.z).pow(2)) <= 64 * 64
                    })
                {
                    trigger_center = Some((cid, bp, amp + 1));
                    break;
                }
            }
        }
        if let Some((cid, center, level)) = trigger_center {
            if let Some(p) = self.players.get_mut(&cid) {
                p.player
                    .living
                    .effects
                    .retain(|e| e.bare_name() != "bad_omen");
            }
            let rid = self.next_raid_id;
            self.next_raid_id += 1;
            self.raids.push(Raid::new(rid, center, level, bossbars));
        }

        if self.raids.is_empty() {
            return;
        }
        let alive_hp: Vec<(i32, f32)> = self
            .entities
            .values()
            .filter_map(|e| match &e.kind {
                SimEntityKind::Mob(m) if !m.living.dead => Some((e.entity.id, m.living.health)),
                _ => None,
            })
            .collect();
        let mut to_spawn = Vec::new();
        for raid in &mut self.raids {
            to_spawn.extend(raid.tick(&alive_hp, bossbars, &mut next_entity_id));
        }
        self.raids.retain(|r| r.status == RaidStatus::Ongoing);
        for mob in to_spawn {
            self.spawn_sim_entity_local(SimEntity::from_mob(mob));
        }
    }

    fn broadcast_chunk_frame(&self, chunk_pos: ChunkPos, frame: PreparedFrame) {
        let min_rx = (chunk_pos.x - self.server_view_distance) >> self.region_shift;
        let max_rx = (chunk_pos.x + self.server_view_distance) >> self.region_shift;
        let min_rz = (chunk_pos.z - self.server_view_distance) >> self.region_shift;
        let max_rz = (chunk_pos.z + self.server_view_distance) >> self.region_shift;
        for rx in min_rx..=max_rx {
            for rz in min_rz..=max_rz {
                let coord = RegionCoord { rx, rz };
                if coord == self.coord {
                    for p in self.players.values() {
                        if p.chunk_sender.has_sent_chunk(chunk_pos) {
                            p.conn.send(frame.clone());
                        }
                    }
                } else {
                    self.router.send_if_exists(
                        coord,
                        RegionMsg::BroadcastChunkPacket {
                            chunk_pos,
                            frame: frame.clone(),
                        },
                    );
                }
            }
        }
    }

    fn broadcast_region_msg_to_chunk_viewers(&self, chunk_pos: ChunkPos, msg: RegionMsg) {
        let min_rx = (chunk_pos.x - self.server_view_distance) >> self.region_shift;
        let max_rx = (chunk_pos.x + self.server_view_distance) >> self.region_shift;
        let min_rz = (chunk_pos.z - self.server_view_distance) >> self.region_shift;
        let max_rz = (chunk_pos.z + self.server_view_distance) >> self.region_shift;
        for rx in min_rx..=max_rx {
            for rz in min_rz..=max_rz {
                let coord = RegionCoord { rx, rz };
                let cloned = match &msg {
                    RegionMsg::SyncBlockContainerViewers { pos } => {
                        RegionMsg::SyncBlockContainerViewers { pos: *pos }
                    }
                    _ => return,
                };
                self.router.send_if_exists(coord, cloned);
            }
        }
    }

    fn dispatch_block_effects(&mut self, eff: BlockActionEffects) {
        for (cp, frame) in eff.chunk_broadcasts {
            self.broadcast_chunk_frame(cp, frame);
        }
        for ChunkLightUpdate {
            chunk_pos,
            light_data,
        } in eff.light_updates
        {
            if let Ok(frame) = PreparedFrame::new(&play::LightUpdate {
                x: chunk_pos.x,
                z: chunk_pos.z,
                light: light_data,
            }) {
                self.broadcast_chunk_frame(chunk_pos, frame);
            }
        }
        for (nb, from) in &eff.neighbor_updates {
            let nb = *nb;
            let from = *from;
            let target_coord =
                RegionCoord::from_chunk(ChunkPos::new(nb.x >> 4, nb.z >> 4), self.region_shift);
            if target_coord == self.coord {
                let mut sub = BlockActionEffects::default();
                ServerPlayerGameMode::handle_neighbor_change(nb, &self.chunks, &mut sub);
                if !sub.chunk_broadcasts.is_empty()
                    || !sub.light_updates.is_empty()
                    || !sub.world_drops.is_empty()
                {
                    self.dispatch_block_effects(sub);
                }
            } else {
                self.router.send_to_region(
                    target_coord,
                    RegionMsg::NeighborChanged {
                        pos: nb,
                        from_pos: from,
                    },
                );
            }
        }
        let actor_conn = eff.actor_conn;
        if let Some(cid) = actor_conn
            && (!eff.broken_blocks.is_empty() || !eff.placed_blocks.is_empty())
        {
            let pack_snap = self.ensure_pack_cached().0;
            if let Some(pl) = self.players.get_mut(&cid) {
                for (_, old_state) in &eff.broken_blocks {
                    let bname = block_name(*old_state);
                    pl.stats.increment_mined(bname, 1);
                    if pl.game_mode != GameType::Creative {
                        pl.player.exhaustion += 0.005;
                    }
                }
                for (_, new_state) in &eff.placed_blocks {
                    let bname = block_name(*new_state);
                    pl.stats.increment_used(bname, 1);
                    let comp = pl
                        .advancements
                        .on_placed_block(&pack_snap.advancements, bname);
                    pl.apply_advancement_rewards(
                        comp,
                        &pack_snap.advancements,
                        &pack_snap.recipes,
                        &pack_snap.loot_tables,
                    );
                }
            }
        }
        if !eff.placed_blocks.is_empty()
            || !eff.toggled_blocks.is_empty()
            || !eff.broken_blocks.is_empty()
        {
            for &(pos, state) in &eff.placed_blocks {
                self.poi.on_block_changed(pos, state);
                self.command_runtime.emit_game_event(
                    Vec3::new(
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.5,
                        f64::from(pos.z) + 0.5,
                    ),
                    crate::world::level::gameevent::GameEventKind::BlockPlace,
                );
            }
            for &(pos, _) in &eff.broken_blocks {
                self.poi.on_block_changed(pos, 0);
                self.command_runtime.emit_game_event(
                    Vec3::new(
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.5,
                        f64::from(pos.z) + 0.5,
                    ),
                    crate::world::level::gameevent::GameEventKind::BlockDestroy,
                );
            }
            let mut updater = CollectingNeighborUpdater::default();
            let mut ad = RegionRedstoneAdapter::new(self);
            for (pos, state) in eff.placed_blocks {
                on_block_placed(&mut ad, &mut updater, pos, state);
            }
            for (pos, new_state) in eff.toggled_blocks {
                let bname = block_name(new_state);
                let bare = bname.strip_prefix("minecraft:").unwrap_or("");
                if bare.ends_with("_button") {
                    let delay = if matches!(bare, "stone_button" | "polished_blackstone_button") {
                        20
                    } else {
                        30
                    };
                    ad.schedule_block_tick(
                        pos,
                        block_registry_id(new_state),
                        delay,
                        TickPriority::Normal,
                    );
                } else if bare == "comparator" {
                    on_comparator_neighbor_changed(&mut ad, &mut updater, pos, new_state);
                }
                notify_neighbors_around(&mut ad, &mut updater, pos, new_state);
                if bare == "lever" || bare.ends_with("_button") {
                    let attach = lever_attached_direction(new_state).get_opposite();
                    let support_pos = pos.relative(attach);
                    let support_state = ad.state_at(support_pos);
                    updater.update_neighbors_at(&mut ad, support_pos, support_state, None);
                }
            }
            for (pos, old_state) in eff.broken_blocks {
                ad.world.active_moving_pistons.shift_remove(&pos);
                notify_neighbors_around(&mut ad, &mut updater, pos, old_state);
            }
            ad.flush();
        } else if !eff.neighbor_updates.is_empty() {
            let mut updater = CollectingNeighborUpdater::default();
            let mut ad = RegionRedstoneAdapter::new(self);
            for (nb, from) in eff.neighbor_updates {
                let from_st = ad.state_at(from);
                execute_neighbor_change(&mut ad, &mut updater, nb, from, from_st, false);
            }
            ad.flush();
        }
        for pos in eff.spawn_tnt {
            let tnt_id = next_entity_id();
            let tnt = SimEntity::new(
                tnt_id,
                Vec3::new(
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y),
                    f64::from(pos.z) + 0.5,
                ),
                Vec3::new(0.0, 0.2, 0.0),
                SimEntityKind::PrimedTnt {
                    fuse: 80,
                    block_state: default_state_by_name("minecraft:tnt").unwrap_or(0),
                    power: 4.0,
                    owner_id: None,
                },
            );
            self.spawn_sim_entity_local(tnt);
        }
        if !eff.world_drops.is_empty() {
            for (drop_pos, stack) in eff.world_drops {
                if stack.is_empty() {
                    continue;
                }
                let id = next_entity_id();
                let item = SimEntity::new(
                    id,
                    drop_pos,
                    Vec3::new(0.0, 0.18, 0.0),
                    SimEntityKind::Item {
                        stack,
                        pickup_delay: 10,
                        age: 0,
                    },
                );
                self.spawn_sim_entity_local(item);
            }
        }
    }

    pub fn snapshot_all_players(&self) -> Vec<(Uuid, PlayerSavedData)> {
        self.players
            .values()
            .map(|p| (p.uuid(), snapshot_player_data(p)))
            .collect()
    }

    fn cleanup_removed_player(&mut self, mut player: Box<ServerPlayer>) {
        let conn_id = player.conn.id();
        player.conn.common().clear_region();
        let eid = player.entity_id();
        let uuid = player.uuid();
        let name = player.name().to_string();
        let saved = snapshot_player_data(&player);
        if let Some(view) = player.tracking_view.take() {
            ChunkTrackingView::difference(
                Some(view),
                None,
                |_| {},
                |pos| {
                    self.chunks.remove_ticket(pos);
                },
            );
        }
        player.viewer_tracker.clear_all(&player.conn);
        self.entity_dir.remove(eid);
        self.router.emit_global(GlobalEvent::SavePlayerData {
            uuid,
            data: Box::new(saved),
        });
        self.router.emit_global(GlobalEvent::PlayerLeft {
            conn_id,
            uuid,
            entity_id: eid,
            name,
        });
    }

    fn process_message(&mut self, msg: RegionMsg) {
        match msg {
            RegionMsg::SpawnPlayer(mut player) => {
                if !player.conn.is_connected() {
                    self.cleanup_removed_player(player);
                    return;
                }
                player
                    .conn
                    .common()
                    .set_region(self.coord.rx, self.coord.rz);
                self.entity_dir.upsert(player.snapshot());
                update_player_chunk_view_with_tickets(
                    &mut player,
                    self.server_view_distance,
                    &self.chunks,
                );
                self.players.insert(player.conn.id(), *player);
            }
            RegionMsg::HandoffPlayer(mut player) => {
                if !player.conn.is_connected() || player.player.living.entity.removed {
                    self.cleanup_removed_player(player);
                    return;
                }
                let conn_id = player.conn.id();
                player.received_position_this_client_tick = false;
                player
                    .conn
                    .common()
                    .set_region(self.coord.rx, self.coord.rz);
                self.entity_dir.upsert(player.snapshot());
                self.players.insert(conn_id, *player);
                while let Some(next_pkt) = self
                    .players
                    .get_mut(&conn_id)
                    .and_then(|p| p.reordered_packets.remove(&p.next_play_seq))
                {
                    if let Some(p) = self.players.get_mut(&conn_id) {
                        p.next_play_seq += 1;
                    }
                    self.execute_play_packet(conn_id, next_pkt);
                }
            }
            RegionMsg::RemovePlayer(conn_id) => {
                if let Some(player) = self.players.shift_remove(&conn_id) {
                    self.cleanup_removed_player(Box::new(player));
                } else if let Some(snap) = self.entity_dir.find_player_by_conn(conn_id) {
                    let target = RegionCoord::from_chunk(snap.chunk, self.region_shift);
                    if target != self.coord {
                        self.router
                            .send_to_region(target, RegionMsg::RemovePlayer(conn_id));
                    }
                }
            }
            RegionMsg::TeleportPlayer {
                uuid,
                pos,
                y_rot,
                x_rot,
            } => {
                self.teleport_and_damage_local(uuid, pos, y_rot, x_rot, None);
            }
            RegionMsg::TeleportAndDamage {
                uuid,
                pos,
                y_rot,
                x_rot,
                kind,
                amount,
            } => {
                self.teleport_and_damage_local(uuid, pos, y_rot, x_rot, Some((kind, amount)));
            }
            RegionMsg::SetGameMode { uuid, mode } => {
                if let Some((_, p)) = self.players.iter_mut().find(|(_, p)| p.uuid() == uuid) {
                    p.set_game_mode(mode);
                    self.entity_dir.upsert(p.snapshot());
                    self.router
                        .emit_global(GlobalEvent::PlayerGameModeChanged { uuid, mode });
                }
            }
            RegionMsg::SetPermissionLevel { uuid, level } => {
                if let Some((_, p)) = self.players.iter_mut().find(|(_, p)| p.uuid() == uuid) {
                    p.permission_level = level;
                    let status = if level >= 4 {
                        28
                    } else if level >= 3 {
                        27
                    } else if level >= 2 {
                        26
                    } else if level >= 1 {
                        25
                    } else {
                        24
                    };
                    if let Ok(f) = PreparedFrame::new(&play::EntityEvent {
                        entity_id: p.entity_id(),
                        event_id: status,
                    }) {
                        p.conn.send(f);
                    }
                    p.conn.send(self.commands.packet_frame(level));
                }
            }
            RegionMsg::KickPlayer { uuid, reason } => {
                if let Some((_, p)) = self.players.iter().find(|(_, p)| p.uuid() == uuid) {
                    p.conn.disconnect(*reason);
                }
            }
            RegionMsg::ApplyLightUpdate {
                chunk_pos,
                light_data,
            } => {
                if let Ok(frame) = PreparedFrame::new(&play::LightUpdate {
                    x: chunk_pos.x,
                    z: chunk_pos.z,
                    light: *light_data,
                }) {
                    for p in self.players.values() {
                        if p.chunk_sender.has_sent_chunk(chunk_pos) {
                            p.conn.send(frame.clone());
                        }
                    }
                }
            }
            RegionMsg::BroadcastChunkPacket { chunk_pos, frame } => {
                for p in self.players.values() {
                    if p.chunk_sender.has_sent_chunk(chunk_pos) {
                        p.conn.send(frame.clone());
                    }
                }
            }
            RegionMsg::NeighborChanged { pos, from_pos } => {
                let mut eff = BlockActionEffects::default();
                ServerPlayerGameMode::handle_neighbor_change(pos, &self.chunks, &mut eff);
                self.dispatch_block_effects(eff);
                let mut updater = CollectingNeighborUpdater::default();
                let mut ad = RegionRedstoneAdapter::new(self);
                let from_st = ad.state_at(from_pos);
                execute_neighbor_change(&mut ad, &mut updater, pos, from_pos, from_st, false);
                ad.flush();
            }
            RegionMsg::BlockPlaced { pos, state } => {
                let mut updater = CollectingNeighborUpdater::default();
                let mut ad = RegionRedstoneAdapter::new(self);
                on_block_placed(&mut ad, &mut updater, pos, state);
                ad.flush();
            }
            RegionMsg::ScheduleTick(st) => {
                self.ticks.schedule_tick(
                    st.kind,
                    st.pos,
                    st.target_id,
                    st.trigger_tick,
                    0,
                    st.priority,
                );
            }
            RegionMsg::QueueBlockEvent(ev) => {
                self.ticks.push_block_event(ev);
            }
            RegionMsg::TrackMovingPiston(pos) => {
                self.active_moving_pistons.insert(pos);
            }
            RegionMsg::GiveItem { uuid, mut stack } => {
                if let Some((_, p)) = self.players.iter_mut().find(|(_, p)| p.uuid() == uuid) {
                    p.player.inventory.add(&mut stack);
                    p.containers.send_full_state(&p.player.inventory, &p.conn);
                    send_equipment_updates(p, &self.entity_dir, self.server_view_distance);
                }
            }
            RegionMsg::ClearInventory {
                uuid,
                item_filter,
                max_count,
                requester_conn,
            } => {
                if let Some((_, p)) = self.players.iter_mut().find(|(_, p)| p.uuid() == uuid) {
                    let count = p
                        .player
                        .inventory
                        .clear_matching(item_filter.as_deref(), max_count);
                    p.containers.send_full_state(&p.player.inventory, &p.conn);
                    send_equipment_updates(p, &self.entity_dir, self.server_view_distance);
                    if let Some(rcid) = requester_conn {
                        self.command_runtime.send_to_conn(
                            rcid,
                            Component::literal(format!(
                                "Removed {count} item(s) from player {}",
                                p.name()
                            )),
                        );
                    }
                }
            }
            RegionMsg::ReplaceEntitySlot {
                uuid,
                slot_name,
                stack,
            } => {
                if let Some((_, p)) = self.players.iter_mut().find(|(_, p)| p.uuid() == uuid) {
                    let bare = slot_name.strip_prefix("minecraft:").unwrap_or(&slot_name);
                    if let Some(idx_str) = bare.strip_prefix("hotbar.") {
                        if let Ok(i) = idx_str.parse::<usize>()
                            && i < 9
                        {
                            p.player.inventory.items[i] = stack;
                        }
                    } else if let Some(idx_str) = bare.strip_prefix("inventory.") {
                        if let Ok(i) = idx_str.parse::<usize>()
                            && i < 27
                        {
                            p.player.inventory.items[9 + i] = stack;
                        }
                    } else {
                        match bare {
                            "weapon.mainhand" => {
                                *p.player.inventory.get_selected_mut() = stack;
                            }
                            "weapon.offhand" => {
                                p.player.inventory.offhand = stack;
                            }
                            "armor.feet" => p.player.inventory.armor[0] = stack,
                            "armor.legs" => p.player.inventory.armor[1] = stack,
                            "armor.chest" => p.player.inventory.armor[2] = stack,
                            "armor.head" => p.player.inventory.armor[3] = stack,
                            _ => {}
                        }
                    }
                    p.containers.send_full_state(&p.player.inventory, &p.conn);
                    send_equipment_updates(p, &self.entity_dir, self.server_view_distance);
                }
            }
            RegionMsg::SyncBlockContainerViewers { pos } => {
                for p in self.players.values_mut() {
                    let matches = match &p.containers.open_menu {
                        Some(OpenMenuKind::Chest { pos: mp, .. })
                        | Some(OpenMenuKind::Furnace { pos: mp, .. })
                        | Some(OpenMenuKind::Dispenser { pos: mp, .. })
                        | Some(OpenMenuKind::BrewingStand { pos: mp, .. }) => *mp == pos,
                        _ => false,
                    };
                    if matches {
                        p.containers.pull_from_chunk(&self.chunks);
                        p.containers.broadcast_changes(&p.player.inventory, &p.conn);
                        p.containers.sync_menu_data(&self.chunks, &p.conn);
                    }
                }
            }
            RegionMsg::Packet {
                conn_id,
                seq,
                packet,
            } => {
                self.handle_packet(conn_id, seq, packet);
            }
            RegionMsg::SpawnSimEntity(ent) => {
                self.spawn_sim_entity_local(*ent);
            }
            RegionMsg::HandoffSimEntity(ent) => {
                self.entity_dir.upsert(ent.to_snapshot());
                self.entities.insert(ent.entity.id, *ent);
            }
            RegionMsg::KillSimEntity { entity_id } => {
                if self.entities.shift_remove(&entity_id).is_some() {
                    self.entity_dir.remove(entity_id);
                    if let Ok(f) = PreparedFrame::new(&RemoveEntities {
                        entity_ids: vec![VarInt(entity_id)],
                    }) {
                        for p in self.players.values() {
                            p.conn.send(f.clone());
                        }
                    }
                }
            }
            RegionMsg::DamagePlayer {
                target_uuid,
                source,
                amount,
                knockback,
            } => {
                if let Some((&cid, _)) = self.players.iter().find(|(_, p)| p.uuid() == target_uuid)
                {
                    self.apply_damage_local(cid, &source, amount, knockback);
                }
            }
            RegionMsg::ApplyEffect {
                target_uuid,
                effect_name,
                duration_ticks,
                amplifier,
                clear,
            } => {
                if let Some((_, pl)) = self
                    .players
                    .iter_mut()
                    .find(|(_, p)| p.uuid() == target_uuid)
                {
                    if clear {
                        if let Some(name) = effect_name {
                            let norm = if name.contains(':') {
                                name
                            } else {
                                format!("minecraft:{name}")
                            };
                            if let Some(eid) = lux_data::builtin_registries::MOB_EFFECT.id(&norm)
                                && pl.player.living.remove_effect_by_id(eid)
                            {
                                pl.send_effect_remove(eid);
                            }
                        } else {
                            let removed = pl.player.living.clear_effects();
                            for eid in removed {
                                pl.send_effect_remove(eid);
                            }
                        }
                    } else if let Some(name) = effect_name
                        && let Some(inst) = MobEffectInstance::new(&name, duration_ticks, amplifier)
                    {
                        pl.player.living.add_or_replace_effect(inst.clone());
                        if !matches!(
                            inst.bare_name(),
                            "instant_health" | "instant_damage" | "saturation"
                        ) {
                            pl.send_effect_add(&inst);
                        } else {
                            pl.sync_health();
                        }
                    }
                    pl.player.living.recompute_attributes(&pl.player.inventory);
                    pl.sync_attributes();
                }
            }
            RegionMsg::ModifyAttribute {
                target_uuid,
                attr_name,
                action,
            } => {
                if let Some((_, pl)) = self
                    .players
                    .iter_mut()
                    .find(|(_, p)| p.uuid() == target_uuid)
                {
                    match action {
                        AttributeAction::BaseSet(val) => {
                            pl.player.living.attributes.set_base(&attr_name, val);
                        }
                        AttributeAction::AddModifier(id, val, op) => {
                            pl.player
                                .living
                                .attributes
                                .get_or_insert(&attr_name)
                                .add_or_replace_modifier(play::AttributeModifier {
                                    id,
                                    amount: val,
                                    operation: op,
                                });
                        }
                        AttributeAction::RemoveModifier(id) => {
                            pl.player
                                .living
                                .attributes
                                .get_or_insert(&attr_name)
                                .remove_modifier(&id.to_string());
                        }
                    }
                    pl.player.living.recompute_attributes(&pl.player.inventory);
                    pl.sync_attributes();
                }
            }
            RegionMsg::TriggerExplosion {
                source_id,
                center,
                radius,
            } => {
                self.trigger_explosion(source_id, center, radius);
            }
            RegionMsg::ModifyEntityTag {
                entity_id,
                tag,
                add,
            } => {
                for p in self.players.values_mut() {
                    if p.entity_id() == entity_id {
                        let tags = &mut p.player.living.entity.tags;
                        if add {
                            if !tags.contains(&tag) {
                                tags.push(tag.clone());
                            }
                        } else {
                            tags.retain(|t| t != &tag);
                        }
                        self.entity_dir.upsert(p.snapshot());
                        break;
                    }
                }
                if let Some(ent) = self.entities.get_mut(&entity_id) {
                    if add {
                        if !ent.entity.tags.contains(&tag) {
                            ent.entity.tags.push(tag);
                        }
                    } else {
                        ent.entity.tags.retain(|t| t != &tag);
                    }
                    self.entity_dir.upsert(ent.to_snapshot());
                }
            }
            RegionMsg::ModifyExperience {
                target_uuid,
                amount,
                levels,
                set,
            } => {
                if let Some((_, p)) = self
                    .players
                    .iter_mut()
                    .find(|(_, p)| p.uuid() == target_uuid)
                {
                    if set {
                        if levels {
                            p.player.experience_level = amount.max(0);
                        } else {
                            p.player.total_experience = amount.max(0);
                            p.player.experience_level = (amount.max(0) / 10).min(1000);
                        }
                    } else if levels {
                        p.player.experience_level = (p.player.experience_level + amount).max(0);
                    } else {
                        p.player.add_experience(amount);
                    }
                    p.sync_experience();
                }
            }
            RegionMsg::MergeEntityNbt { entity_id, nbt } => {
                if let Some(ent) = self.entities.get_mut(&entity_id) {
                    if let Some(lux_nbt::Tag::String(cn)) = nbt.get("CustomName") {
                        ent.entity.custom_name = Some(cn.to_string());
                    }
                    if let Some(lux_nbt::Tag::List(tags)) = nbt.get("Tags") {
                        ent.entity.tags = tags
                            .0
                            .iter()
                            .filter_map(|t| match t {
                                lux_nbt::Tag::String(s) => Some(s.to_string()),
                                _ => None,
                            })
                            .collect();
                    }
                    if let Some(lux_nbt::Tag::List(mot)) = nbt.get("Motion")
                        && mot.0.len() == 3
                        && let (
                            lux_nbt::Tag::Double(x),
                            lux_nbt::Tag::Double(y),
                            lux_nbt::Tag::Double(z),
                        ) = (&mot.0[0], &mot.0[1], &mot.0[2])
                    {
                        ent.entity.delta_movement = Vec3::new(*x, *y, *z);
                    }
                    if let SimEntityKind::Mob(m) = &mut ent.kind {
                        if let Some(lux_nbt::Tag::Byte(no_ai)) = nbt.get("NoAI") {
                            m.ai_enabled = *no_ai == 0;
                        }
                        if let Some(lux_nbt::Tag::Byte(pers)) = nbt.get("PersistenceRequired") {
                            m.persistent = *pers != 0;
                        }
                        if let Some(lux_nbt::Tag::Int(age)) = nbt.get("Age") {
                            m.age = *age;
                        }
                        if let Some(lux_nbt::Tag::Float(hp)) = nbt.get("Health")
                            && hp.is_finite()
                        {
                            m.living.health = (*hp).clamp(0.0, m.living.max_health);
                        }
                    }
                    let snap = Arc::new(ent.to_snapshot());
                    self.entity_dir.upsert_arc(Arc::clone(&snap));
                    ent.cached_snapshot = Some(snap);
                }
                for p in self.players.values_mut() {
                    if p.entity_id() == entity_id {
                        if let Some(lux_nbt::Tag::String(cn)) = nbt.get("CustomName") {
                            p.player.living.entity.custom_name = Some(cn.to_string());
                        }
                        if let Some(lux_nbt::Tag::List(tags)) = nbt.get("Tags") {
                            p.player.living.entity.tags = tags
                                .0
                                .iter()
                                .filter_map(|t| match t {
                                    lux_nbt::Tag::String(s) => Some(s.to_string()),
                                    _ => None,
                                })
                                .collect();
                        }
                        self.entity_dir.upsert(p.snapshot());
                        break;
                    }
                }
            }
            RegionMsg::EnchantHeldItem {
                target_uuid,
                ench_id,
                level,
            } => {
                if let Some((_, p)) = self
                    .players
                    .iter_mut()
                    .find(|(_, pl)| pl.uuid() == target_uuid)
                {
                    let held = p.player.inventory.get_selected_mut();
                    if !held.is_empty() {
                        apply_enchantments_to_stack(held, &[(ench_id, level)]);
                        let wslot =
                            PlayerInventory::inv_idx_to_window0(p.player.inventory.selected_idx());
                        p.sync_inventory_slots(&[wslot]);
                        let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                        let comp = p.advancements.on_enchanted(&pack_snap.advancements);
                        p.apply_advancement_rewards(
                            comp,
                            &pack_snap.advancements,
                            &pack_snap.recipes,
                            &pack_snap.loot_tables,
                        );
                    }
                }
            }
            RegionMsg::AdvancementOp {
                target_uuid,
                grant,
                mode,
                adv_id,
                crit,
            } => {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                if let Some((_, p)) = self
                    .players
                    .iter_mut()
                    .find(|(_, pl)| pl.uuid() == target_uuid)
                {
                    let targets: Vec<String> = match mode {
                        AdvancementMode::Everything => {
                            pack_snap.advancements.entries.keys().cloned().collect()
                        }
                        AdvancementMode::Only => adv_id.into_iter().collect(),
                        AdvancementMode::From | AdvancementMode::Through => {
                            let mut out = Vec::new();
                            if let Some(root) = adv_id {
                                out.push(root.clone());
                                if mode == AdvancementMode::Through
                                    && let Some(def) = pack_snap.advancements.entries.get(&root)
                                    && let Some(par) = &def.parent
                                {
                                    out.push(par.to_string());
                                }
                                let mut added = true;
                                while added {
                                    added = false;
                                    for (k, def) in &pack_snap.advancements.entries {
                                        if let Some(par) = &def.parent
                                            && out.contains(&par.to_string())
                                            && !out.contains(k)
                                        {
                                            out.push(k.clone());
                                            added = true;
                                        }
                                    }
                                }
                            }
                            out
                        }
                        AdvancementMode::Until => {
                            let mut out = Vec::new();
                            let mut cur = adv_id;
                            while let Some(id) = cur {
                                out.push(id.clone());
                                cur = pack_snap
                                    .advancements
                                    .entries
                                    .get(&id)
                                    .and_then(|d| d.parent.as_ref().map(ToString::to_string));
                            }
                            out
                        }
                    };
                    let mut rewards = Vec::new();
                    for id in targets {
                        if grant {
                            if mode == AdvancementMode::Only
                                && let Some(c) = &crit
                            {
                                if let Some(r) =
                                    p.advancements
                                        .award_criterion(&pack_snap.advancements, &id, c)
                                {
                                    rewards.push((id.clone(), r));
                                }
                            } else {
                                for r in p.advancements.grant_all(&pack_snap.advancements, &id) {
                                    rewards.push((id.clone(), r));
                                }
                            }
                        } else {
                            p.advancements.revoke_all(&id);
                        }
                    }
                    p.apply_advancement_rewards(
                        rewards,
                        &pack_snap.advancements,
                        &pack_snap.recipes,
                        &pack_snap.loot_tables,
                    );
                    p.sync_advancements_delta(&pack_snap.advancements);
                }
            }
            RegionMsg::RecipeOp {
                target_uuid,
                give,
                recipe_id,
            } => {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                if let Some((_, p)) = self
                    .players
                    .iter_mut()
                    .find(|(_, pl)| pl.uuid() == target_uuid)
                {
                    let ids: Vec<Identifier> = match recipe_id {
                        Some(s) => Identifier::parse(&s).into_iter().collect(),
                        None => pack_snap.recipes.all_recipe_ids(),
                    };
                    if give {
                        p.grant_recipes(&pack_snap.recipes, &ids);
                    } else {
                        p.revoke_recipes(&pack_snap.recipes, &ids);
                    }
                }
            }
        }
    }

    fn handle_packet(&mut self, conn_id: ConnId, seq: u64, packet: ServerboundPacket) {
        let ServerboundPacket::Play(pkt) = packet else {
            return;
        };
        let Some(player) = self.players.get_mut(&conn_id) else {
            // Player migrated while packet was in flight: forward to current owning region,
            // preserving `seq` so target region executes packets in exact client FIFO order.
            if let Some(snap) = self.entity_dir.find_player_by_conn(conn_id) {
                let target = RegionCoord::from_chunk(snap.chunk, self.region_shift);
                if target != self.coord {
                    self.router.send_to_region(
                        target,
                        RegionMsg::Packet {
                            conn_id,
                            seq,
                            packet: ServerboundPacket::Play(pkt),
                        },
                    );
                }
            }
            return;
        };

        if seq == 0 {
            self.execute_play_packet(conn_id, *pkt);
            return;
        }
        if seq < player.next_play_seq {
            return;
        }
        if seq > player.next_play_seq {
            player.reordered_packets.entry(seq).or_insert(*pkt);
            return;
        }

        let mut cur = Some(*pkt);
        while let Some(next_pkt) = cur {
            if let Some(p) = self.players.get_mut(&conn_id) {
                p.next_play_seq += 1;
            } else {
                break;
            }
            self.execute_play_packet(conn_id, next_pkt);
            cur = self
                .players
                .get_mut(&conn_id)
                .and_then(|p| p.reordered_packets.remove(&p.next_play_seq));
        }
    }

    fn execute_play_packet(&mut self, conn_id: ConnId, pkt: play::Serverbound) {
        let Some(player) = self.players.get_mut(&conn_id) else {
            return;
        };

        self.metrics.packets_routed.fetch_add(1, Ordering::Relaxed);

        match pkt {
            play::Serverbound::AcceptTeleportation(p) => player.handle_accept_teleportation(p),
            play::Serverbound::MovePlayerPos(p) => {
                let fall_dmg = player.handle_move(
                    Some(p.pos),
                    None,
                    p.flags.on_ground,
                    p.flags.horizontal_collision,
                    Some(&self.chunks),
                );
                if let Some(dmg) = fall_dmg {
                    self.apply_damage_local(
                        conn_id,
                        &DamageSource::simple(DamageKind::Fall),
                        dmg,
                        Vec3::ZERO,
                    );
                }
            }
            play::Serverbound::MovePlayerPosRot(p) => {
                let fall_dmg = player.handle_move(
                    Some(p.pos),
                    Some((p.y_rot, p.x_rot)),
                    p.flags.on_ground,
                    p.flags.horizontal_collision,
                    Some(&self.chunks),
                );
                if let Some(dmg) = fall_dmg {
                    self.apply_damage_local(
                        conn_id,
                        &DamageSource::simple(DamageKind::Fall),
                        dmg,
                        Vec3::ZERO,
                    );
                }
            }
            play::Serverbound::MovePlayerRot(p) => {
                let _ = player.handle_move(
                    None,
                    Some((p.y_rot, p.x_rot)),
                    p.flags.on_ground,
                    p.flags.horizontal_collision,
                    Some(&self.chunks),
                );
            }
            play::Serverbound::MovePlayerStatusOnly(p) => {
                let fall_dmg = player.handle_move(
                    None,
                    None,
                    p.flags.on_ground,
                    p.flags.horizontal_collision,
                    Some(&self.chunks),
                );
                if let Some(dmg) = fall_dmg {
                    self.apply_damage_local(
                        conn_id,
                        &DamageSource::simple(DamageKind::Fall),
                        dmg,
                        Vec3::ZERO,
                    );
                }
            }
            play::Serverbound::ClientTickEnd(_) => {
                player.received_position_this_client_tick = false;
            }
            play::Serverbound::PlayerLoaded(_) => {
                player.set_client_loaded();
            }
            play::Serverbound::ChunkBatchReceived(p) => {
                player
                    .chunk_sender
                    .on_chunk_batch_received_by_client(p.desired_chunks_per_tick);
            }
            play::Serverbound::ClientInformation(p) => {
                player.update_options(p.information);
            }
            play::Serverbound::SetCarriedItem(p) => {
                if (0..9).contains(&p.slot) {
                    player.player.set_selected_slot(p.slot);
                }
            }
            play::Serverbound::PlayerAbilities(p) => {
                if player.player.abilities.mayfly {
                    player.player.abilities.flying = p.flying;
                    player.player.update_player_pose();
                }
            }
            play::Serverbound::PlayerInput(p) => {
                let shift = (p.input & 0x20) != 0;
                player
                    .player
                    .living
                    .entity
                    .set_shared_flag(entity_flags::SHIFT_KEY_DOWN, shift);
                player.player.update_player_pose();
            }
            play::Serverbound::PlayerCommand(p) => {
                if player.has_client_loaded() {
                    match p.action {
                        play::PlayerCommandAction::StartSprinting => {
                            player
                                .player
                                .living
                                .entity
                                .set_shared_flag(entity_flags::SPRINTING, true);
                        }
                        play::PlayerCommandAction::StopSprinting => {
                            player
                                .player
                                .living
                                .entity
                                .set_shared_flag(entity_flags::SPRINTING, false);
                        }
                        _ => {}
                    }
                }
            }
            play::Serverbound::Punch(_) => {
                let eid = player.entity_id();
                let pos = player.position();
                let range = f64::from(self.server_view_distance.clamp(2, 32) * 16);
                if let Ok(frame) = PreparedFrame::new(&SwingAnimationPacket {
                    entity_id: eid,
                    hand: InteractionHand::MainHand,
                    animation: SwingAnimation {
                        kind: SwingAnimationType::Whack,
                        duration: 6,
                    },
                }) {
                    let viewers =
                        self.entity_dir
                            .query_range_sorted(eid, pos.x, pos.z, range * range);
                    for v in viewers {
                        if let Some(c) = &v.conn {
                            c.send(frame.clone());
                        }
                    }
                }
            }
            play::Serverbound::Chat(p) => {
                if !server_game_packet_listener_impl::is_allowed_chat(&p.message) {
                    player.conn.disconnect(Component::translatable(
                        "multiplayer.disconnect.illegal_characters",
                        None,
                        vec![],
                    ));
                    return;
                }
                if let Some(sc) = self.command_runtime.signed_chat() {
                    let res = sc.write().validate_chat_packet(
                        &player.uuid(),
                        p.signature.is_some(),
                        p.last_seen.offset,
                    );
                    if let crate::server::network::signed_chat::ChatValidationResult::Rejected(
                        key,
                    ) = res
                    {
                        player
                            .conn
                            .disconnect(Component::translatable(key, None, vec![]));
                        return;
                    }
                }
                if player.permission_level == 0 && player.chat_spam_throttler.check_and_increment()
                {
                    player.conn.disconnect(Component::translatable(
                        "disconnect.spam",
                        None,
                        vec![],
                    ));
                    return;
                }
                self.router.emit_global(GlobalEvent::BroadcastChat {
                    sender_name: player.name().to_string(),
                    message: p.message,
                });
            }
            play::Serverbound::ChatCommand(p) => {
                run_player_command(player, &p.command, &self.commands, &self.command_runtime);
            }
            play::Serverbound::ChatCommandSigned(p) => {
                run_player_command(player, &p.command, &self.commands, &self.command_runtime);
            }
            play::Serverbound::CommandSuggestion(p) => {
                let snap = player.snapshot();
                let src = CommandSourceStack::for_player(
                    &snap,
                    player.conn.clone(),
                    player.permission_level,
                    Arc::clone(&self.command_runtime),
                );
                let suggs = self.commands.suggestions(&src, &p.command);
                let rng = suggs.get_range();
                let entries = suggs
                    .get_list()
                    .iter()
                    .map(|s| play::SuggestionEntry {
                        text: s.get_text().to_string(),
                        tooltip: s.get_tooltip().map(|m| Component::literal(m.get_string())),
                    })
                    .collect();
                if let Ok(f) = PreparedFrame::new(&play::CommandSuggestions {
                    id: p.id,
                    start: rng.get_start() as i32,
                    length: rng.get_length() as i32,
                    suggestions: entries,
                }) {
                    player.conn.send(f);
                }
            }
            play::Serverbound::SetGameRule(p) => {
                if player.permission_level >= 2 {
                    let mut changed = Vec::new();
                    for entry in &p.entries {
                        if let Ok(rv) = self
                            .command_runtime
                            .gamerules()
                            .set(&entry.key.to_string(), &entry.value)
                        {
                            changed.push((entry.key.clone(), rv.as_wire_string()));
                        }
                    }
                    if !changed.is_empty()
                        && let Ok(f) = PreparedFrame::new(&play::GameRuleValues { values: changed })
                    {
                        self.command_runtime.broadcast_global_packet(f);
                    }
                }
            }
            play::Serverbound::KeepAlive(p) => {
                let now = server_game_packet_listener_impl::monotonic_millis();
                crate::server::network::server_common_packet_listener_impl::handle_keep_alive(
                    &player.conn,
                    p.id,
                    now,
                );
            }
            play::Serverbound::PingRequest(p) => {
                if let Ok(f) = PreparedFrame::new(&play::PongResponse { time: p.time }) {
                    player.conn.send(f);
                }
            }
            play::Serverbound::CookieResponse(_) => {
                player.conn.disconnect(Component::translatable(
                    "multiplayer.disconnect.unexpected_query_response",
                    None,
                    vec![],
                ));
            }
            play::Serverbound::PlayerAction(p) => {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                let sp_rad = self.command_runtime.spawn_protection();
                let sp_pos = self.command_runtime.world_spawn_pos();
                let has_ops = self.command_runtime.has_any_operators();
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let in_spawn_prot = pl.permission_level == 0
                        && sp_rad > 0
                        && has_ops
                        && (p.pos.x - mth::floor(sp_pos.x)).abs() <= sp_rad
                        && (p.pos.z - mth::floor(sp_pos.z)).abs() <= sp_rad;
                    if in_spawn_prot
                        && matches!(
                            p.action,
                            play::PlayerActionKind::StartDestroyBlock
                                | play::PlayerActionKind::StopDestroyBlock
                        )
                    {
                        let cur = self.chunks.get_block_state_at(p.pos);
                        if let Ok(f) = PreparedFrame::new(&play::BlockUpdate {
                            pos: p.pos,
                            block_state: i32::from(cur),
                        }) {
                            pl.conn.send(f);
                        }
                        return;
                    }
                    let mut gm = std::mem::take(&mut pl.game_mode_ctrl);
                    let eff = gm.handle_player_action_with_loot(
                        pl,
                        &p,
                        &self.chunks,
                        Some(&pack_snap.loot_tables),
                        Some(&pack_snap.enchantment_ids),
                        self.world_seed,
                    );
                    pl.game_mode_ctrl = gm;
                    self.dispatch_block_effects(eff);
                }
            }
            play::Serverbound::UseItemOn(p) => {
                let mut lit_blocks: Vec<BlockPos> = Vec::new();
                let mut slept_conn: Option<(ConnId, BlockPos)> = None;
                let sp_rad = self.command_runtime.spawn_protection();
                let sp_pos = self.command_runtime.world_spawn_pos();
                let has_ops = self.command_runtime.has_any_operators();
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let place_target = p.hit_result.pos.relative(p.hit_result.direction);
                    let in_spawn_prot = pl.permission_level == 0
                        && sp_rad > 0
                        && has_ops
                        && (place_target.x - mth::floor(sp_pos.x)).abs() <= sp_rad
                        && (place_target.z - mth::floor(sp_pos.z)).abs() <= sp_rad;
                    if in_spawn_prot {
                        let cur = self.chunks.get_block_state_at(place_target);
                        if let Ok(f) = PreparedFrame::new(&play::BlockUpdate {
                            pos: place_target,
                            block_state: i32::from(cur),
                        }) {
                            pl.conn.send(f);
                        }
                        return;
                    }
                    let clicked_name = block_name(self.chunks.get_block_state_at(p.hit_result.pos));
                    let held_name = pl.player.inventory.get_hand(p.hand).id.to_string();
                    if held_name == "minecraft:flint_and_steel"
                        && clicked_name == "minecraft:obsidian"
                    {
                        let interior = p.hit_result.pos.relative(p.hit_result.direction);
                        if let Some(shape) =
                            crate::world::level::portal::NetherPortalShape::find_empty_frame(
                                &self.chunks,
                                interior,
                            )
                        {
                            lit_blocks = shape.fill_portal_blocks(&self.chunks);
                        }
                    } else if clicked_name.ends_with("_bed") {
                        pl.spawn_point = Some(p.hit_result.pos);
                        if let Ok(f) = PreparedFrame::new(&play::SetDefaultSpawnPosition {
                            pos: play::GlobalPos {
                                dimension: self.command_runtime.player_dimension(pl.uuid()),
                                pos: p.hit_result.pos,
                            },
                            yaw: 0.0,
                            pitch: 0.0,
                        }) {
                            pl.conn.send(f);
                        }
                        slept_conn = Some((conn_id, p.hit_result.pos));
                    }
                    let mut gm = std::mem::take(&mut pl.game_mode_ctrl);
                    let eff = gm.handle_use_item_on(pl, &p, &self.chunks);
                    pl.game_mode_ctrl = gm;
                    self.dispatch_block_effects(eff);
                }
                for bp in lit_blocks {
                    let st = self.chunks.get_block_state_at(bp);
                    if let Ok(f) = PreparedFrame::new(&play::BlockUpdate {
                        pos: bp,
                        block_state: i32::from(st),
                    }) {
                        self.command_runtime.broadcast_global_packet(f);
                    }
                }
                if let Some((scid, _bed_pos)) = slept_conn {
                    let (_, day_time) = self.command_runtime.world_time();
                    let tod = day_time.rem_euclid(24_000);
                    if tod >= 12_541 {
                        let add = 24_000 - tod;
                        self.command_runtime.set_world_time(None, Some(add));
                        self.command_runtime.set_weather(false, false, 12_000);
                    }
                    self.command_runtime
                        .send_to_conn(scid, Component::literal("Respawn point set"));
                }
            }
            play::Serverbound::UseItem(p) => {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                let mut spawn_proj: Option<SimEntity> = None;
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let held = pl.player.inventory.get_hand(p.hand).clone();
                    let bare = held
                        .id
                        .to_string()
                        .strip_prefix("minecraft:")
                        .unwrap_or("")
                        .to_string();
                    let eye = Vec3::new(
                        pl.player.living.entity.pos.x,
                        pl.player.living.entity.pos.y + 1.52,
                        pl.player.living.entity.pos.z,
                    );
                    let yaw_rad = f64::from(p.y_rot * mth::DEG_TO_RAD);
                    let pitch_rad = f64::from(p.x_rot * mth::DEG_TO_RAD);
                    let vx = -f64::from(mth::sin(yaw_rad)) * f64::from(mth::cos(pitch_rad));
                    let vy = -f64::from(mth::sin(pitch_rad));
                    let vz = f64::from(mth::cos(yaw_rad)) * f64::from(mth::cos(pitch_rad));

                    let mut consume_one = false;
                    let mut replace_with: Option<ItemStack> = None;
                    if bare == "snowball" || bare == "ender_pearl" {
                        let kind = if bare == "ender_pearl" {
                            SimEntityKind::EnderPearl {
                                owner_id: Some(pl.entity_id()),
                                owner_uuid: Some(pl.uuid()),
                            }
                        } else {
                            SimEntityKind::Snowball {
                                owner_id: Some(pl.entity_id()),
                            }
                        };
                        spawn_proj = Some(SimEntity::new(
                            next_entity_id(),
                            eye,
                            Vec3::new(vx * 1.5, vy * 1.5, vz * 1.5),
                            kind,
                        ));
                        consume_one = true;
                    } else if bare == "bow" {
                        spawn_proj = Some(SimEntity::new(
                            next_entity_id(),
                            eye,
                            Vec3::new(vx * 2.5, vy * 2.5, vz * 2.5),
                            SimEntityKind::Arrow {
                                owner_id: Some(pl.entity_id()),
                                pickup_stack: ItemStack::new(Identifier::vanilla("arrow"), 1),
                                in_ground: false,
                                in_ground_ticks: 0,
                                base_damage: 2.0,
                            },
                        ));
                    } else if bare == "experience_bottle" {
                        pl.player.add_experience(5);
                        pl.sync_experience();
                        consume_one = true;
                    } else if bare == "map" {
                        let pos = pl.position();
                        let map_id =
                            self.maps
                                .create_map(pos.x.floor() as i32, pos.z.floor() as i32, 0);
                        {
                            let mut g = self.maps.inner.write().expect("map storage lock");
                            if let Some(m) = g.maps.get_mut(&map_id) {
                                m.update_from_world(
                                    &self.chunks,
                                    pos,
                                    pl.player.living.entity.y_rot,
                                );
                                if let Ok(f) = PreparedFrame::new(&m.to_full_packet()) {
                                    pl.conn.send(f);
                                }
                            }
                        }
                        let mut filled = ItemStack::new(Identifier::vanilla("filled_map"), 1);
                        if let Some(cid) = DATA_COMPONENT_TYPE.id("minecraft:map_id") {
                            filled
                                .components
                                .put(cid, Some(ComponentValue::Int(map_id)));
                        }
                        if pl.game_mode == GameType::Creative || held.count() == 1 {
                            replace_with = Some(filled);
                            consume_one = true;
                        } else {
                            let mut rem = filled;
                            pl.player.inventory.add(&mut rem);
                            consume_one = true;
                        }
                    } else if bare == "filled_map" {
                        if let Some(cid) = DATA_COMPONENT_TYPE.id("minecraft:map_id")
                            && let Some(Some(ComponentValue::Int(map_id))) =
                                held.components.get(cid)
                        {
                            let mut g = self.maps.inner.write().expect("map storage lock");
                            if let Some(m) = g.maps.get_mut(map_id) {
                                m.update_from_world(
                                    &self.chunks,
                                    pl.position(),
                                    pl.player.living.entity.y_rot,
                                );
                                if let Ok(f) = PreparedFrame::new(&m.to_full_packet()) {
                                    pl.conn.send(f);
                                }
                            }
                        }
                    } else if bare == "potion" {
                        for inst in potion_effects(&held) {
                            pl.player.living.add_or_replace_effect(inst.clone());
                            if !matches!(
                                inst.bare_name(),
                                "instant_health" | "instant_damage" | "saturation"
                            ) {
                                pl.send_effect_add(&inst);
                            }
                        }
                        pl.player.living.recompute_attributes(&pl.player.inventory);
                        pl.sync_health();
                        pl.sync_attributes();
                        let item_full = held.id.to_string();
                        pl.stats.increment_used(&item_full, 1);
                        let comp = pl
                            .advancements
                            .on_consume_item(&pack_snap.advancements, &item_full);
                        pl.apply_advancement_rewards(
                            comp,
                            &pack_snap.advancements,
                            &pack_snap.recipes,
                            &pack_snap.loot_tables,
                        );
                        replace_with = Some(ItemStack::new(Identifier::vanilla("glass_bottle"), 1));
                        consume_one = true;
                    } else if bare == "milk_bucket" {
                        let cleared = pl.player.living.clear_effects();
                        for eid in cleared {
                            pl.send_effect_remove(eid);
                        }
                        pl.player.living.recompute_attributes(&pl.player.inventory);
                        pl.sync_attributes();
                        let item_full = held.id.to_string();
                        pl.stats.increment_used(&item_full, 1);
                        let comp = pl
                            .advancements
                            .on_consume_item(&pack_snap.advancements, &item_full);
                        pl.apply_advancement_rewards(
                            comp,
                            &pack_snap.advancements,
                            &pack_snap.recipes,
                            &pack_snap.loot_tables,
                        );
                        replace_with = Some(ItemStack::new(Identifier::vanilla("bucket"), 1));
                        consume_one = true;
                    } else if let Some((nut, sat, always_eat)) = food_properties(&bare)
                        && (always_eat || pl.player.food_level < 20)
                    {
                        pl.player.eat_food(nut, sat);
                        match bare.as_str() {
                            "golden_apple" => {
                                for (ename, dur, amp) in
                                    [("regeneration", 100, 1), ("absorption", 2400, 0)]
                                {
                                    if let Some(inst) = MobEffectInstance::new(ename, dur, amp) {
                                        pl.player.living.add_or_replace_effect(inst.clone());
                                        pl.send_effect_add(&inst);
                                    }
                                }
                            }
                            "enchanted_golden_apple" => {
                                for (ename, dur, amp) in [
                                    ("regeneration", 400, 1),
                                    ("resistance", 6000, 0),
                                    ("fire_resistance", 6000, 0),
                                    ("absorption", 2400, 3),
                                ] {
                                    if let Some(inst) = MobEffectInstance::new(ename, dur, amp) {
                                        pl.player.living.add_or_replace_effect(inst.clone());
                                        pl.send_effect_add(&inst);
                                    }
                                }
                            }
                            "spider_eye" => {
                                if let Some(inst) = MobEffectInstance::new("poison", 100, 0) {
                                    pl.player.living.add_or_replace_effect(inst.clone());
                                    pl.send_effect_add(&inst);
                                }
                            }
                            "honey_bottle" => {
                                if let Some(pid) =
                                    lux_data::builtin_registries::MOB_EFFECT.id("minecraft:poison")
                                    && pl.player.living.remove_effect_by_id(pid)
                                {
                                    pl.send_effect_remove(pid);
                                }
                                replace_with =
                                    Some(ItemStack::new(Identifier::vanilla("glass_bottle"), 1));
                            }
                            _ => {}
                        }
                        pl.player.living.recompute_attributes(&pl.player.inventory);
                        pl.sync_health();
                        pl.sync_attributes();
                        let item_full = held.id.to_string();
                        pl.stats.increment_used(&item_full, 1);
                        let comp = pl
                            .advancements
                            .on_consume_item(&pack_snap.advancements, &item_full);
                        pl.apply_advancement_rewards(
                            comp,
                            &pack_snap.advancements,
                            &pack_snap.recipes,
                            &pack_snap.loot_tables,
                        );
                        consume_one = true;
                    }

                    if consume_one && pl.game_mode != GameType::Creative {
                        let mut updated = held;
                        updated.shrink(1);
                        if updated.is_empty() {
                            updated = replace_with.unwrap_or_else(ItemStack::empty);
                        } else if let Some(mut rep) = replace_with {
                            pl.player.inventory.add(&mut rep);
                        }
                        pl.player.inventory.set_hand(p.hand, updated);
                        pl.containers
                            .send_full_state(&pl.player.inventory, &pl.conn);
                    } else if consume_one
                        && pl.game_mode == GameType::Creative
                        && let Some(rep) = replace_with
                        && bare == "map"
                    {
                        pl.player.inventory.set_hand(p.hand, rep);
                        pl.containers
                            .send_full_state(&pl.player.inventory, &pl.conn);
                    }
                    if let Ok(f) = PreparedFrame::new(&BlockChangedAck {
                        sequence: p.sequence,
                    }) {
                        pl.conn.send(f);
                    }
                }
                if let Some(proj) = spawn_proj {
                    self.spawn_sim_entity_local(proj);
                }
            }
            play::Serverbound::ContainerClick(p) => {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                let mut open_block_pos = None;
                let mut drops = Vec::new();
                let mut drop_origin = Vec3::ZERO;
                let mut updated_villager: Option<(
                    i32,
                    i32,
                    Vec<crate::world::item::trading::MerchantOffer>,
                )> = None;
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    drop_origin =
                        Vec3::new(pl.position().x, pl.position().y + 1.3, pl.position().z);
                    open_block_pos = match &pl.containers.open_menu {
                        Some(OpenMenuKind::Chest { pos, .. })
                        | Some(OpenMenuKind::Furnace { pos, .. })
                        | Some(OpenMenuKind::Dispenser { pos, .. })
                        | Some(OpenMenuKind::BrewingStand { pos, .. }) => Some(*pos),
                        _ => None,
                    };
                    let ctx = MenuEvalContext {
                        recipes: &pack_snap.recipes,
                        chunks: Some(&self.chunks),
                        enchant_seed: pl.enchantment_seed,
                        enchant_ids: &pack_snap.enchantment_ids,
                        trim_materials: &pack_snap.trim_material_ids,
                        trim_patterns: &pack_snap.trim_pattern_ids,
                    };
                    let mut xp_lvl = pl.player.experience_level;
                    let out = pl.containers.handle_click_ext(
                        &p,
                        &mut pl.player.inventory,
                        pl.game_mode,
                        &ctx,
                        &self.chunks,
                        &mut xp_lvl,
                        &pl.conn,
                    );
                    if xp_lvl != pl.player.experience_level {
                        pl.player.experience_level = xp_lvl;
                        pl.sync_experience();
                    }
                    if out.traded_xp > 0 {
                        pl.player.add_experience(out.traded_xp);
                        pl.sync_experience();
                        pl.stats
                            .increment_custom("minecraft:traded_with_villager", 1);
                        let comp = pl.advancements.on_traded(&pack_snap.advancements);
                        pl.apply_advancement_rewards(
                            comp,
                            &pack_snap.advancements,
                            &pack_snap.recipes,
                            &pack_snap.loot_tables,
                        );
                        if let Some(OpenMenuKind::Merchant {
                            villager_id: Some(vid),
                            xp,
                            offers,
                            ..
                        }) = &pl.containers.open_menu
                        {
                            updated_villager = Some((*vid, *xp, offers.clone()));
                        }
                    }
                    for citem in &out.crafted_items {
                        pl.stats
                            .increment_crafted(&citem.id.to_string(), citem.count());
                    }
                    if !out.crafted_items.is_empty() {
                        pl.check_inventory_advancements(
                            &pack_snap.advancements,
                            &pack_snap.recipes,
                            &pack_snap.loot_tables,
                        );
                    }
                    drops = out.drops;
                    send_equipment_updates(pl, &self.entity_dir, self.server_view_distance);
                }
                if let Some((vid, new_xp, new_offers)) = updated_villager
                    && let Some(ent) = self.entities.get_mut(&vid)
                    && let SimEntityKind::Mob(m) = &mut ent.kind
                {
                    m.villager_xp = new_xp;
                    m.villager_offers = new_offers;
                }
                for stack in drops {
                    if !stack.is_empty() {
                        self.spawn_sim_entity_local(SimEntity::new(
                            next_entity_id(),
                            drop_origin,
                            Vec3::new(0.0, 0.15, 0.0),
                            SimEntityKind::Item {
                                stack,
                                pickup_delay: 20,
                                age: 0,
                            },
                        ));
                    }
                }
                if let Some(bpos) = open_block_pos {
                    self.broadcast_region_msg_to_chunk_viewers(
                        ChunkPos::new(bpos.x >> 4, bpos.z >> 4),
                        RegionMsg::SyncBlockContainerViewers { pos: bpos },
                    );
                }
            }
            play::Serverbound::ContainerClose(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id)
                    && p.container_id == pl.containers.container_id
                {
                    pl.containers.close_to_inventory(&mut pl.player.inventory);
                    pl.containers
                        .send_full_state(&pl.player.inventory, &pl.conn);
                }
            }
            play::Serverbound::SetCreativeModeSlot(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id)
                    && pl.game_mode == GameType::Creative
                    && p.slot_num >= 0
                    && (p.slot_num as usize) < 46
                    && let Some(inv_idx) = PlayerInventory::window0_to_inv_slot(p.slot_num as usize)
                {
                    pl.player.inventory.set_inv_slot(inv_idx, p.item_stack);
                    pl.sync_inventory_slots(&[p.slot_num as usize]);
                    send_equipment_updates(pl, &self.entity_dir, self.server_view_distance);
                }
            }
            play::Serverbound::PickItemFromBlock(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let st = self.chunks.get_block_state_at(p.pos);
                    let bname = crate::world::level::block_state_props::block_name(st);
                    if let Ok(item_id) = lux_core::Identifier::parse(bname) {
                        let pick_stack = ItemStack::new(item_id, 1);
                        if !pick_stack.is_empty() {
                            if pl.game_mode == GameType::Creative {
                                let hotbar_idx = pl.player.inventory.selected_idx();
                                pl.player.inventory.items[hotbar_idx] = pick_stack;
                                let win_slot = PlayerInventory::inv_idx_to_window0(hotbar_idx);
                                pl.sync_inventory_slots(&[win_slot]);
                            } else if let Some(found) = pl
                                .player
                                .inventory
                                .items
                                .iter()
                                .position(|s| s.id == pick_stack.id)
                            {
                                if found < 9 {
                                    pl.player.set_selected_slot(found as i16);
                                    if let Ok(f) = PreparedFrame::new(&SetHeldSlot {
                                        slot: i32::from(pl.player.selected_slot),
                                    }) {
                                        pl.conn.send(f);
                                    }
                                } else {
                                    let hot = pl.player.inventory.selected_idx();
                                    pl.player.inventory.items.swap(hot, found);
                                    pl.sync_inventory_slots(&[
                                        PlayerInventory::inv_idx_to_window0(hot),
                                        PlayerInventory::inv_idx_to_window0(found),
                                    ]);
                                }
                            }
                        }
                    }
                }
            }
            play::Serverbound::SignUpdate(p) => {
                if let Some(mut model) = self.chunks.get_block_entity_model(p.pos)
                    && let BlockEntityDataModel::Sign {
                        ref mut front,
                        ref mut back,
                        ..
                    } = model
                {
                    if p.slot == play::SignTextSlot::Front {
                        *front = p.lines;
                    } else {
                        *back = p.lines;
                    }
                    self.chunks.put_block_entity_model(&model);
                    if let Ok(f) = PreparedFrame::new(&BlockEntityData {
                        pos: p.pos,
                        block_entity_type: model.registry_id(),
                        tag: Trusted(model.to_anvil_nbt()),
                    }) {
                        self.broadcast_chunk_frame(ChunkPos::new(p.pos.x >> 4, p.pos.z >> 4), f);
                    }
                }
            }
            play::Serverbound::Attack(p) => {
                let Some(att) = self.players.get_mut(&conn_id) else {
                    return;
                };
                if att.player.living.dead {
                    return;
                }
                let att_id = att.entity_id();
                let att_name = att.name().to_string();
                let att_pos = att.position();
                let att_yaw = att.player.living.entity.y_rot;
                let base_dmg = (attack_damage(att.player.held_item())
                    + (att
                        .player
                        .living
                        .attributes
                        .get_value("minecraft:attack_damage") as f32
                        - 1.0))
                    .max(1.0);
                let is_crit = !att.player.living.entity.on_ground
                    && att.player.living.entity.fall_distance > 0.0;
                let final_dmg = if is_crit { base_dmg * 1.5 } else { base_dmg };
                let is_sprinting = att.player.living.entity.is_sprinting();
                if att.game_mode != GameType::Creative {
                    let mut held = att.player.held_item().clone();
                    if !held.is_empty() && hurt_item(&mut held, 1) {
                        *att.player.inventory.get_selected_mut() = held;
                        att.containers
                            .send_full_state(&att.player.inventory, &att.conn);
                    }
                }
                if let Some(target) = self.entity_dir.get(p.entity_id) {
                    let dx = target.pos.x - att_pos.x;
                    let dy = target.pos.y - att_pos.y;
                    let dz = target.pos.z - att_pos.z;
                    if dx * dx + dy * dy + dz * dz <= 36.0 {
                        let yaw_rad = f64::from(att_yaw * mth::DEG_TO_RAD);
                        let kb_strength = if is_sprinting { 0.8 } else { 0.4 };
                        let kb = Vec3::new(
                            -f64::from(mth::sin(yaw_rad)) * kb_strength,
                            0.36,
                            f64::from(mth::cos(yaw_rad)) * kb_strength,
                        );
                        let src = DamageSource::player_attack(att_id, att_name, att_pos);
                        let target_region =
                            RegionCoord::from_chunk(target.chunk, self.region_shift);
                        if target.is_player {
                            if !self.command_runtime.pvp_enabled()
                                || !self.command_runtime.gamerules().get_bool("pvp")
                            {
                                return;
                            }
                            if target_region == self.coord
                                && let Some(v_cid) = self
                                    .players
                                    .iter()
                                    .find(|(_, sp)| sp.entity_id() == target.entity_id)
                                    .map(|(&c, _)| c)
                            {
                                self.apply_damage_local(v_cid, &src, final_dmg, kb);
                            } else {
                                self.router.send_to_region(
                                    target_region,
                                    RegionMsg::DamagePlayer {
                                        target_uuid: target.uuid,
                                        source: src,
                                        amount: final_dmg,
                                        knockback: kb,
                                    },
                                );
                            }
                        } else if self.entities.contains_key(&target.entity_id) {
                            self.damage_mob_local(
                                target.entity_id,
                                &src,
                                final_dmg,
                                kb,
                                Some(conn_id),
                            );
                        }
                    }
                }
            }
            play::Serverbound::Interact(p) => {
                let mut open_villager = None;
                let mut mob_drops = Vec::new();
                let mut mob_drop_pos = Vec3::ZERO;
                let mut mob_updated = false;
                let mut consume_hand = false;

                if let Some(pl) = self.players.get(&conn_id)
                    && let Some(ent) = self.entities.get_mut(&p.entity_id)
                    && let SimEntityKind::Mob(m) = &mut ent.kind
                {
                    if m.species.id == "villager" {
                        open_villager = Some((
                            m.villager_profession.clone(),
                            m.villager_level,
                            m.villager_xp,
                            m.villager_offers.clone(),
                        ));
                    } else {
                        let held = pl.player.inventory.get_hand(p.hand).clone();
                        let (consumed, drops) = m.interact_with_item(&held, pl.uuid());
                        consume_hand = consumed && pl.game_mode != GameType::Creative;
                        mob_drops = drops;
                        mob_drop_pos = ent.entity.pos;
                        mob_updated = true;
                        if !held.is_empty()
                            && held.id.to_string().ends_with("shears")
                            && !mob_drops.is_empty()
                        {
                            // Shears durability tick could go here
                        }
                    }
                }
                if mob_updated && let Some(ent) = self.entities.get(&p.entity_id) {
                    self.entity_dir.upsert(ent.to_snapshot());
                }
                if consume_hand && let Some(pl) = self.players.get_mut(&conn_id) {
                    let mut held = pl.player.inventory.get_hand(p.hand).clone();
                    held.shrink(1);
                    pl.player.inventory.set_hand(p.hand, held);
                    pl.containers
                        .send_full_state(&pl.player.inventory, &pl.conn);
                }
                for stack in mob_drops {
                    self.spawn_sim_entity_local(SimEntity::new(
                        next_entity_id(),
                        mob_drop_pos,
                        Vec3::new(0.0, 0.2, 0.0),
                        SimEntityKind::Item {
                            stack,
                            pickup_delay: 10,
                            age: 0,
                        },
                    ));
                }
                if let Some((profession, level, xp, offers)) = open_villager
                    && let Some(pl) = self.players.get_mut(&conn_id)
                {
                    let menu = OpenMenuKind::Merchant {
                        villager_id: Some(p.entity_id),
                        profession,
                        level,
                        xp,
                        offers,
                        selected_trade: 0,
                        items: std::array::from_fn(|_| ItemStack::empty()),
                    };
                    let (cid, menu_id, title) = pl.containers.open_block_menu(menu);
                    if let Ok(f) = PreparedFrame::new(&OpenScreen {
                        container_id: cid,
                        menu_type: menu_id,
                        title: Component::literal(title),
                    }) {
                        pl.conn.send(f);
                    }
                    pl.containers
                        .send_full_state(&pl.player.inventory, &pl.conn);
                    pl.containers.sync_menu_data(&self.chunks, &pl.conn);
                }
            }
            play::Serverbound::ClientCommand(p) => {
                if p.action == play::ClientCommandAction::RequestStats {
                    if let Some(pl) = self.players.get(&conn_id)
                        && let Ok(f) = PreparedFrame::new(&pl.stats.full_packet())
                    {
                        pl.conn.send(f);
                    }
                } else if p.action == play::ClientCommandAction::RequestGameruleValues {
                    if let Some(pl) = self.players.get(&conn_id)
                        && let Ok(f) = PreparedFrame::new(&play::GameRuleValues {
                            values: self.command_runtime.gamerules().wire_entries(),
                        })
                    {
                        pl.conn.send(f);
                    }
                } else if p.action == play::ClientCommandAction::PerformRespawn
                    && let Some(pl) = self.players.get_mut(&conn_id)
                {
                    pl.perform_respawn(self.spawn_pos, self.world_seed);
                    self.entity_dir.upsert(pl.snapshot());
                    let target = RegionCoord::from_chunk(
                        pl.player.living.entity.chunk_pos(),
                        self.region_shift,
                    );
                    if target != self.coord
                        && let Some(moved) = self.players.shift_remove(&conn_id)
                    {
                        let conn = moved.conn.clone();
                        self.metrics
                            .cross_region_handoffs
                            .fetch_add(1, Ordering::Relaxed);
                        self.router
                            .send_to_region(target, RegionMsg::HandoffPlayer(Box::new(moved)));
                        conn.common().set_region(target.rx, target.rz);
                    }
                }
            }
            play::Serverbound::ContainerButtonClick(p) => {
                let pack_snap = self.ensure_pack_cached().0;
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let ctx = MenuEvalContext {
                        recipes: &pack_snap.recipes,
                        chunks: Some(&self.chunks),
                        enchant_seed: pl.enchantment_seed,
                        enchant_ids: &pack_snap.enchantment_ids,
                        trim_materials: &pack_snap.trim_material_ids,
                        trim_patterns: &pack_snap.trim_pattern_ids,
                    };
                    let mut xp_lvl = pl.player.experience_level;
                    let mut seed = pl.enchantment_seed;
                    let did_enchant = pl.containers.handle_button_click(
                        p.container_id,
                        p.button_id,
                        &mut pl.player.inventory,
                        pl.game_mode,
                        &ctx,
                        &self.chunks,
                        &mut xp_lvl,
                        &mut seed,
                        &pl.conn,
                    );
                    pl.enchantment_seed = seed;
                    if xp_lvl != pl.player.experience_level {
                        pl.player.experience_level = xp_lvl;
                        pl.sync_experience();
                    }
                    if did_enchant {
                        pl.stats.increment_custom("minecraft:enchant_item", 1);
                        let comp = pl.advancements.on_enchanted(&pack_snap.advancements);
                        pl.apply_advancement_rewards(
                            comp,
                            &pack_snap.advancements,
                            &pack_snap.recipes,
                            &pack_snap.loot_tables,
                        );
                    }
                }
            }
            play::Serverbound::RenameItem(p) => {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let ctx = MenuEvalContext {
                        recipes: &pack_snap.recipes,
                        chunks: Some(&self.chunks),
                        enchant_seed: pl.enchantment_seed,
                        enchant_ids: &pack_snap.enchantment_ids,
                        trim_materials: &pack_snap.trim_material_ids,
                        trim_patterns: &pack_snap.trim_pattern_ids,
                    };
                    pl.containers.handle_rename(
                        &p.name,
                        &mut pl.player.inventory,
                        &ctx,
                        &self.chunks,
                        &pl.conn,
                    );
                }
            }
            play::Serverbound::SelectTrade(p) => {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let ctx = MenuEvalContext {
                        recipes: &pack_snap.recipes,
                        chunks: Some(&self.chunks),
                        enchant_seed: pl.enchantment_seed,
                        enchant_ids: &pack_snap.enchantment_ids,
                        trim_materials: &pack_snap.trim_material_ids,
                        trim_patterns: &pack_snap.trim_pattern_ids,
                    };
                    if let Ok(idx) = usize::try_from(p.item) {
                        pl.containers.handle_select_trade(
                            idx,
                            &mut pl.player.inventory,
                            &ctx,
                            &self.chunks,
                            &pl.conn,
                        );
                    }
                }
            }
            play::Serverbound::PlaceRecipe(p) => {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                if let Some(pl) = self.players.get_mut(&conn_id)
                    && p.container_id == pl.containers.container_id
                {
                    let placed = match &mut pl.containers.open_menu {
                        None => pack_snap.recipes.place_recipe_grid(
                            p.recipe,
                            &mut pl.player.inventory,
                            2,
                            2,
                            &mut pl.containers.craft_2x2,
                            p.use_max_items,
                        ),
                        Some(OpenMenuKind::CraftingTable { craft, .. }) => {
                            pack_snap.recipes.place_recipe_grid(
                                p.recipe,
                                &mut pl.player.inventory,
                                3,
                                3,
                                craft,
                                p.use_max_items,
                            )
                        }
                        _ => false,
                    };
                    if placed {
                        let ctx = MenuEvalContext {
                            recipes: &pack_snap.recipes,
                            chunks: Some(&self.chunks),
                            enchant_seed: pl.enchantment_seed,
                            enchant_ids: &pack_snap.enchantment_ids,
                            trim_materials: &pack_snap.trim_material_ids,
                            trim_patterns: &pack_snap.trim_pattern_ids,
                        };
                        pl.containers.recompute_menu_outputs(&ctx);
                        pl.containers
                            .send_full_state(&pl.player.inventory, &pl.conn);
                    }
                }
            }
            play::Serverbound::SeenAdvancements(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    pl.seen_advancement_tab = if p.action == 0 { p.tab } else { None };
                    if let Ok(f) = PreparedFrame::new(&SelectAdvancementsTab {
                        tab: pl.seen_advancement_tab.clone(),
                    }) {
                        pl.conn.send(f);
                    }
                }
            }
            play::Serverbound::BlockEntityTagQuery(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.permission_level >= 2
                {
                    let tag = self
                        .chunks
                        .get_block_entity_model(p.pos)
                        .map(|m| m.to_anvil_nbt());
                    if let Ok(f) = PreparedFrame::new(&play::TagQuery {
                        transaction_id: p.transaction_id,
                        tag: tag.map(lux_protocol::codec::nbt::Trusted),
                    }) {
                        pl.conn.send(f);
                    }
                }
            }
            play::Serverbound::EntityTagQuery(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.permission_level >= 2
                    && let Ok(f) = PreparedFrame::new(&play::TagQuery {
                        transaction_id: p.transaction_id,
                        tag: None,
                    })
                {
                    pl.conn.send(f);
                }
            }
            play::Serverbound::ChangeGameMode(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id)
                    && pl.permission_level >= 2
                {
                    pl.set_game_mode(p.mode);
                }
            }
            play::Serverbound::ChangeDifficulty(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.permission_level >= 2
                    && let Ok(f) = PreparedFrame::new(&play::ChangeDifficulty {
                        difficulty: p.difficulty,
                        locked: false,
                    })
                {
                    self.command_runtime.broadcast_global_packet(f);
                }
            }
            play::Serverbound::TeleportToEntity(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.game_mode == GameType::Spectator
                    && let Some(target) = self
                        .entity_dir
                        .all_sorted()
                        .into_iter()
                        .find(|s| s.uuid == p.uuid)
                {
                    self.command_runtime.teleport_player(
                        pl.uuid(),
                        target.pos,
                        target.y_rot,
                        target.x_rot,
                    );
                }
            }
            play::Serverbound::PickItemFromEntity(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id)
                    && pl.game_mode == GameType::Creative
                    && let Some(sim) = self.entities.get(&p.id)
                {
                    let egg = format!("minecraft:{}_spawn_egg", sim.entity_type_name());
                    if let Ok(id) = Identifier::parse(&egg) {
                        let slot = pl.player.inventory.selected_idx();
                        pl.player.inventory.items[slot] = ItemStack::new(id, 1);
                        pl.sync_inventory_slots(&[36 + slot]);
                    }
                }
            }
            play::Serverbound::SetCommandBlock(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.permission_level >= 2
                {
                    let model = BlockEntityDataModel::CommandBlock {
                        pos: p.pos,
                        command: p.command,
                        auto: (p.flags & 0x04) != 0,
                        track_output: (p.flags & 0x01) != 0,
                    };
                    self.chunks.put_block_entity_model(&model);
                }
            }
            play::Serverbound::DebugSubscriptionRequest(_) => {
                // deviation: debug subscriptions are explicitly out of scope per docs/ROADMAP.md §M13.
            }
            play::Serverbound::ChatAck(ack) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && let Some(sc) = self.command_runtime.signed_chat()
                {
                    sc.write().ack_offset(&pl.uuid(), ack.offset);
                }
            }
            play::Serverbound::ChatSessionUpdate(sess) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && let Some(sc) = self.command_runtime.signed_chat()
                {
                    sc.write().update_session(pl.uuid(), &sess);
                }
            }
            play::Serverbound::EditBook(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let slot = if p.slot == 40 {
                        40usize
                    } else {
                        (p.slot.clamp(0, 8)) as usize
                    };
                    let target_stack = if slot == 40 {
                        &mut pl.player.inventory.offhand
                    } else {
                        &mut pl.player.inventory.items[slot]
                    };
                    if !target_stack.is_empty() {
                        let bare = target_stack.id.path();
                        if bare == "writable_book" || bare == "written_book" {
                            if p.title.is_some() {
                                *target_stack = ItemStack::new(
                                    Identifier::vanilla("written_book"),
                                    target_stack.count(),
                                );
                            }
                            let wire_slot = if slot == 40 { 45 } else { 36 + slot };
                            pl.sync_inventory_slots(&[wire_slot]);
                        }
                    }
                }
            }
            play::Serverbound::SetBeacon(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let center = BlockPos::new(
                        mth::floor(pl.position().x),
                        mth::floor(pl.position().y),
                        mth::floor(pl.position().z),
                    );
                    let mut beacon_pos = None;
                    'outer: for dx in -6..=6 {
                        for dy in -6..=6 {
                            for dz in -6..=6 {
                                let bp = BlockPos::new(center.x + dx, center.y + dy, center.z + dz);
                                if block_name(self.chunks.get_block_state_at(bp))
                                    == "minecraft:beacon"
                                {
                                    beacon_pos = Some(bp);
                                    break 'outer;
                                }
                            }
                        }
                    }
                    if let Some(bp) = beacon_pos {
                        let model = BlockEntityDataModel::Beacon {
                            pos: bp,
                            primary_effect: p.primary.map(|v| v.0),
                            secondary_effect: p.secondary.map(|v| v.0),
                            levels: 1,
                        };
                        self.chunks.put_block_entity_model(&model);
                    }
                    if let Some(eff_id) = p.primary.map(|v| v.0)
                        && let Some(eff_name) =
                            lux_data::builtin_registries::MOB_EFFECT.name(eff_id)
                        && let Some(inst) = crate::world::entity::mob_effect::MobEffectInstance::new(
                            eff_name, 180, 0,
                        )
                    {
                        pl.player.living.effects.push(inst.clone());
                        pl.send_effect_add(&inst);
                    }
                }
            }
            play::Serverbound::LockDifficulty(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.permission_level >= 2
                {
                    self.command_runtime.set_difficulty_locked(p.locked);
                    if let Ok(f) = PreparedFrame::new(&play::ChangeDifficulty {
                        difficulty: lux_protocol::packets::play::Difficulty::Normal,
                        locked: p.locked,
                    }) {
                        self.command_runtime.broadcast_global_packet(f);
                    }
                }
            }
            play::Serverbound::MoveVehicle(p) => {
                let Some(pl) = self.players.get_mut(&conn_id) else {
                    return;
                };
                if p.x.is_finite()
                    && p.y.is_finite()
                    && p.z.is_finite()
                    && p.x.abs() <= 3.0E7
                    && p.z.abs() <= 3.0E7
                {
                    let new_pos = Vec3::new(p.x, p.y, p.z);
                    let player_pos = pl.position();
                    pl.player.living.entity.pos = new_pos;
                    pl.player.living.entity.y_rot = p.y_rot;
                    pl.player.living.entity.x_rot = p.x_rot;
                    pl.player.living.entity.on_ground = p.on_ground;
                    self.entity_dir.upsert(pl.snapshot());
                    // Also move nearest Boat/Minecart within 4 blocks
                    if let Some(veh_id) = self
                        .entities
                        .values()
                        .find(|e| {
                            matches!(
                                e.kind,
                                SimEntityKind::Boat { .. } | SimEntityKind::Minecart { .. }
                            ) && e.entity.pos.distance_to_sqr(&player_pos) <= 16.0
                        })
                        .map(|e| e.entity.id)
                        && let Some(veh) = self.entities.get_mut(&veh_id)
                    {
                        veh.entity.pos = new_pos;
                        veh.entity.y_rot = p.y_rot;
                        veh.entity.x_rot = p.x_rot;
                        veh.entity.on_ground = p.on_ground;
                        self.entity_dir.upsert(veh.to_snapshot());
                    }
                }
            }
            play::Serverbound::PaddleBoat(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    let yaw_delta = match (p.left, p.right) {
                        (true, false) => -3.0,
                        (false, true) => 3.0,
                        _ => 0.0,
                    };
                    if yaw_delta != 0.0 {
                        pl.player.living.entity.y_rot += yaw_delta;
                    }
                }
            }
            play::Serverbound::SetJigsawBlock(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.permission_level >= 2
                {
                    let model = BlockEntityDataModel::Jigsaw {
                        pos: p.pos,
                        name: p.name.to_string(),
                        target: p.target.to_string(),
                        pool: p.pool.to_string(),
                        final_state: p.final_state,
                        joint: p.joint,
                    };
                    self.chunks.put_block_entity_model(&model);
                }
            }
            play::Serverbound::SetStructureBlock(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.permission_level >= 2
                {
                    let model = BlockEntityDataModel::Structure {
                        pos: p.pos,
                        name: String::new(),
                        author: pl.name().to_string(),
                        metadata: String::new(),
                        mode: 0,
                    };
                    self.chunks.put_block_entity_model(&model);
                }
            }
            play::Serverbound::SetCommandMinecart(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.permission_level >= 2
                    && let Some(sim) = self.entities.get_mut(&p.entity)
                {
                    sim.entity.custom_name = Some(p.command);
                    self.entity_dir.upsert(sim.to_snapshot());
                }
            }
            play::Serverbound::SpectatorAction(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.game_mode == GameType::Spectator
                    && let Some(eid) = p.spectate_entity_id.0
                    && let Some(target) = self.entity_dir.get(eid)
                    && let Some(pl_mut) = self.players.get_mut(&conn_id)
                {
                    pl_mut.teleport(target.pos, target.y_rot, target.x_rot);
                }
            }
            play::Serverbound::RecipeBookChangeSettings(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id)
                    && (0..4).contains(&p.book_type)
                {
                    let base = (p.book_type as usize) * 2;
                    pl.recipe_book_settings[base] = p.is_open;
                    pl.recipe_book_settings[base + 1] = p.is_filtering;
                }
            }
            play::Serverbound::RecipeBookSeenRecipe(_) => {
                // Recipe book entries are synced on join; client read-acknowledgment accepted.
            }
            play::Serverbound::BundleItemSelected(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id)
                    && (0..46).contains(&p.slot_id)
                {
                    pl.sync_inventory_slots(&[p.slot_id as usize]);
                }
            }
            play::Serverbound::ContainerSlotStateChanged(p) => {
                if let Some(pl) = self.players.get(&conn_id)
                    && pl.containers.container_id == p.container_id
                {
                    let _ = PreparedFrame::new(&play::ContainerSetData {
                        container_id: p.container_id,
                        id: p.slot_id as i16,
                        value: i16::from(p.new_state),
                    })
                    .map(|f| pl.conn.send(f));
                }
            }
            play::Serverbound::ResourcePack(p) => {
                if self.command_runtime.require_resource_pack()
                    && matches!(
                        p.action,
                        lux_protocol::packets::common::ResourcePackAction::Declined
                            | lux_protocol::packets::common::ResourcePackAction::FailedDownload
                            | lux_protocol::packets::common::ResourcePackAction::InvalidUrl
                            | lux_protocol::packets::common::ResourcePackAction::FailedReload
                    )
                    && let Some(pl) = self.players.get(&conn_id)
                {
                    pl.conn.disconnect(Component::translatable(
                        "multiplayer.requiredTexturePrompt.disconnect",
                        None,
                        vec![],
                    ));
                }
            }
            play::Serverbound::ConfigurationAcknowledged(_) => {
                self.command_runtime.reconfigure_player(conn_id);
            }
            play::Serverbound::Pong(p) => {
                if let Some(pl) = self.players.get_mut(&conn_id) {
                    pl.ping_ms = p.id.abs().min(5_000);
                }
            }
            play::Serverbound::JigsawGenerate(_)
            | play::Serverbound::SetTestBlock(_)
            | play::Serverbound::TestInstanceBlockAction(_)
            | play::Serverbound::CustomPayload(_)
            | play::Serverbound::CustomClickAction(_) => {}
            play::Serverbound::Unhandled { id, .. } => {
                server_game_packet_listener_impl::log_unhandled_once(id);
            }
        }
    }
}

fn run_player_command(
    player: &mut ServerPlayer,
    command: &str,
    commands: &Arc<Commands>,
    runtime: &Arc<dyn CommandRuntime>,
) {
    if !server_game_packet_listener_impl::is_allowed_chat(command) {
        player.conn.disconnect(Component::translatable(
            "multiplayer.disconnect.illegal_characters",
            None,
            vec![],
        ));
        return;
    }
    if player.permission_level == 0 && player.command_spam_throttler.check_and_increment() {
        player
            .conn
            .disconnect(Component::translatable("disconnect.spam", None, vec![]));
        return;
    }
    let snap = player.snapshot();
    let src = CommandSourceStack::for_player(
        &snap,
        player.conn.clone(),
        player.permission_level,
        Arc::clone(runtime),
    );
    commands.perform_command(src, command);
}

pub type GlobalSender = mpsc::Sender<GlobalEvent>;
pub type GlobalReceiver = mpsc::Receiver<GlobalEvent>;

pub fn yellow_chat(key: &str, args: Vec<Component>) -> Component {
    let t_args = args
        .into_iter()
        .map(|c| lux_core::chat::TranslationArg::Component(Box::new(c)))
        .collect();
    Component::translatable(key, None, t_args).with_color(TextColor::YELLOW)
}

fn snapshot_player_data(p: &ServerPlayer) -> PlayerSavedData {
    PlayerSavedData {
        pos: p.position(),
        y_rot: p.player.living.entity.y_rot,
        x_rot: p.player.living.entity.x_rot,
        game_mode: p.game_mode,
        dimension: "minecraft:overworld".to_string(),
        health: p.player.living.health,
        food_level: p.player.food_level,
        selected_slot: i32::from(p.player.selected_slot),
        inventory: p.player.inventory.to_nbt(),
    }
}

fn send_equipment_updates(
    p: &ServerPlayer,
    entity_dir: &ShardedEntityDirectory,
    view_distance: i32,
) {
    let range = f64::from(view_distance.clamp(2, 32) * 16);
    let pos = p.position();
    if let Ok(frame) = PreparedFrame::new(&SetEquipment {
        entity: p.entity_id(),
        slots: p.player.inventory.equipment_pairs(),
    }) {
        let viewers = entity_dir.query_range_sorted(p.entity_id(), pos.x, pos.z, range * range);
        for v in viewers {
            if let Some(c) = &v.conn {
                c.send(frame.clone());
            }
        }
    }
}

impl RegionWorld {
    fn spawn_sim_entity_local(&mut self, ent: SimEntity) {
        let target = RegionCoord::from_chunk(ent.chunk_pos(), self.region_shift);
        if target != self.coord {
            self.metrics
                .cross_region_handoffs
                .fetch_add(1, Ordering::Relaxed);
            self.router
                .send_to_region(target, RegionMsg::SpawnSimEntity(Box::new(ent)));
            return;
        }
        self.entity_dir.upsert(ent.to_snapshot());
        self.entities.insert(ent.entity.id, ent);
    }

    fn damage_mob_local(
        &mut self,
        entity_id: i32,
        source: &DamageSource,
        amount: f32,
        knockback: Vec3,
        killer_conn: Option<ConnId>,
    ) {
        let mut died: Option<(&'static str, &'static str, i32, Vec3)> = None;
        let mut send_hurt = false;
        let mut mob_pos = Vec3::ZERO;
        if let Some(ent) = self.entities.get_mut(&entity_id)
            && let SimEntityKind::Mob(m) = &mut ent.kind
        {
            let outcome = m.living.apply_damage(source, amount, false);
            if !outcome.applied {
                return;
            }
            send_hurt = outcome.send_hurt_anim;
            mob_pos = ent.entity.pos;
            m.hurt_by_entity_id = source.causing_entity_id;
            m.hurt_by_ticks = 100;
            if knockback.x != 0.0 || knockback.y != 0.0 || knockback.z != 0.0 {
                m.living.entity.delta_movement = Vec3::new(
                    m.living.entity.delta_movement.x + knockback.x,
                    (m.living.entity.delta_movement.y + knockback.y).min(0.5),
                    m.living.entity.delta_movement.z + knockback.z,
                );
                ent.entity.delta_movement = m.living.entity.delta_movement;
            }
            if outcome.fatal {
                ent.entity.removed = true;
                died = Some((
                    m.species.id,
                    m.species.full_id(),
                    m.species.xp_reward,
                    ent.entity.pos,
                ));
            } else {
                self.entity_dir.upsert(ent.to_snapshot());
            }
        }
        if send_hurt
            && let Ok(f) = PreparedFrame::new(&play::HurtAnimation {
                id: entity_id,
                yaw: 0.0,
            })
        {
            let range2 = f64::from(self.server_view_distance.clamp(2, 32) * 16).powi(2);
            for v in self
                .entity_dir
                .query_range_sorted(entity_id, mob_pos.x, mob_pos.z, range2)
            {
                if let Some(c) = &v.conn {
                    c.send(f.clone());
                }
            }
        }
        if let Some((bare, full_id, xp, pos)) = died {
            self.entities.shift_remove(&entity_id);
            self.entity_dir.remove(entity_id);
            if let Ok(f) = PreparedFrame::new(&RemoveEntities {
                entity_ids: vec![VarInt(entity_id)],
            }) {
                for p in self.players.values() {
                    p.conn.send(f.clone());
                }
            }
            let mob_drops = self.command_runtime.gamerules().get_bool("mob_drops");
            if mob_drops {
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                let mut rng = crate::world::level::storage::loot::LootRng::seeded(
                    self.world_seed ^ i64::from(entity_id),
                    BlockPos::new(mth::floor(pos.x), mth::floor(pos.y), mth::floor(pos.z)),
                    self.tick_count,
                );
                let lparams = crate::world::level::storage::loot::LootParams {
                    killed_by_player: killer_conn.is_some(),
                    ..Default::default()
                };
                let mut loot = pack_snap.loot_tables.roll_table(
                    &format!("minecraft:entities/{bare}"),
                    &lparams,
                    &mut rng,
                );
                if loot.is_empty() {
                    loot = fallback_mob_drops(bare);
                }
                for stack in loot {
                    if !stack.is_empty() {
                        self.spawn_sim_entity_local(SimEntity::new(
                            next_entity_id(),
                            pos,
                            Vec3::new(0.0, 0.2, 0.0),
                            SimEntityKind::Item {
                                stack,
                                pickup_delay: 10,
                                age: 0,
                            },
                        ));
                    }
                }
                if xp > 0 {
                    self.spawn_sim_entity_local(SimEntity::new(
                        next_entity_id(),
                        pos,
                        Vec3::new(0.0, 0.15, 0.0),
                        SimEntityKind::ExperienceOrb { value: xp, age: 0 },
                    ));
                }
            }
            if let Some(kcid) = killer_conn
                && let Some(pl) = self.players.get_mut(&kcid)
            {
                pl.stats.increment_killed(full_id, 1);
                let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
                let comp = pl
                    .advancements
                    .on_killed_entity(&pack_snap.advancements, full_id);
                pl.apply_advancement_rewards(
                    comp,
                    &pack_snap.advancements,
                    &pack_snap.recipes,
                    &pack_snap.loot_tables,
                );
            }
        }
    }

    fn apply_damage_local(
        &mut self,
        cid: ConnId,
        source: &DamageSource,
        amount: f32,
        knockback: Vec3,
    ) {
        let Some(p) = self.players.get_mut(&cid) else {
            return;
        };
        let pos = p.position();
        let (outcome, drops) =
            p.apply_damage_and_notify(source, amount, &self.entity_dir, self.server_view_distance);
        if outcome.applied && (knockback.x != 0.0 || knockback.y != 0.0 || knockback.z != 0.0) {
            p.player.living.entity.delta_movement = Vec3::new(
                p.player.living.entity.delta_movement.x + knockback.x,
                (p.player.living.entity.delta_movement.y + knockback.y).min(0.6),
                p.player.living.entity.delta_movement.z + knockback.z,
            );
            if let Ok(f) = PreparedFrame::new(&play::SetEntityMotion {
                id: p.entity_id(),
                movement: lux_protocol::codec::LpVec3([knockback.x, knockback.y, knockback.z]),
            }) {
                p.conn.send(f);
            }
        }
        if outcome.fatal {
            p.stats.increment_custom("minecraft:deaths", 1);
            for stack in drops {
                self.spawn_sim_entity_local(SimEntity::new(
                    next_entity_id(),
                    pos,
                    Vec3::new(0.0, 0.2, 0.0),
                    SimEntityKind::Item {
                        stack,
                        pickup_delay: 40,
                        age: 0,
                    },
                ));
            }
        }
    }

    fn apply_sim_effects(&mut self, eff: SimTickEffects) {
        let pack_snap = Arc::clone(&self.pack.read().expect("pack lock poisoned"));
        for (cid, item_eid, mut stack) in eff.pickups_item {
            if let Some(p) = self.players.get_mut(&cid) {
                let initial = stack.count();
                let item_name = stack.id.to_string();
                if p.player.inventory.add(&mut stack) {
                    let picked = initial - stack.count();
                    p.stats.increment_picked_up(&item_name, picked.max(1));
                    p.check_inventory_advancements(
                        &pack_snap.advancements,
                        &pack_snap.recipes,
                        &pack_snap.loot_tables,
                    );
                    p.containers.send_full_state(&p.player.inventory, &p.conn);
                    if let Ok(f) = PreparedFrame::new(&TakeItemEntity {
                        item_id: item_eid,
                        player_id: p.entity_id(),
                        amount: picked.max(1),
                    }) {
                        p.conn.send(f);
                    }
                }
                if !stack.is_empty() {
                    let drop_pos = p.position();
                    self.spawn_sim_entity_local(SimEntity::new(
                        next_entity_id(),
                        drop_pos,
                        Vec3::ZERO,
                        SimEntityKind::Item {
                            stack,
                            pickup_delay: 10,
                            age: 0,
                        },
                    ));
                }
            }
        }
        for (cid, _orb_eid, xp) in eff.pickups_xp {
            if let Some(p) = self.players.get_mut(&cid) {
                p.player.add_experience(xp);
                p.sync_experience();
            }
        }
        for hit in eff.projectile_hits {
            let kind = if hit.damage > 0.0 {
                DamageKind::Arrow
            } else {
                DamageKind::Thrown
            };
            let src = DamageSource {
                kind,
                causing_entity_id: hit.owner_id,
                direct_entity_id: hit.direct_id,
                source_pos: None,
                attacker_name: None,
            };
            let kb = Vec3::new(hit.velocity.x * 0.3, 0.3, hit.velocity.z * 0.3);
            if let Some(cid) = hit.conn_id {
                self.apply_damage_local(cid, &src, hit.damage, kb);
            } else if self.entities.contains_key(&hit.entity_id) {
                let killer_conn = hit.owner_id.and_then(|oid| {
                    self.players
                        .iter()
                        .find(|(_, p)| p.entity_id() == oid)
                        .map(|(&c, _)| c)
                });
                self.damage_mob_local(hit.entity_id, &src, hit.damage, kb, killer_conn);
            }
        }
        for (target_id, conn_opt, dmg, kb, attacker_id) in eff.mob_melee_hits {
            let src = DamageSource {
                kind: DamageKind::MobAttack,
                causing_entity_id: Some(attacker_id),
                direct_entity_id: Some(attacker_id),
                source_pos: None,
                attacker_name: None,
            };
            if let Some(cid) = conn_opt {
                self.apply_damage_local(cid, &src, dmg, kb);
            } else if self.entities.contains_key(&target_id) {
                self.damage_mob_local(target_id, &src, dmg, kb, None);
            }
        }
        for (shooter_id, origin, vel, base_damage) in eff.mob_shoot_arrows {
            self.spawn_sim_entity_local(SimEntity::new(
                next_entity_id(),
                origin,
                vel,
                SimEntityKind::Arrow {
                    owner_id: Some(shooter_id),
                    pickup_stack: ItemStack::new(Identifier::vanilla("arrow"), 1),
                    in_ground: false,
                    in_ground_ticks: 0,
                    base_damage,
                },
            ));
        }
        for pid in eff.consume_love {
            if let Some(ent) = self.entities.get_mut(&pid)
                && let SimEntityKind::Mob(m) = &mut ent.kind
            {
                m.in_love = 0;
                m.age = 6000;
            }
        }
        for baby in eff.spawn_mobs {
            self.spawn_sim_entity_local(SimEntity::from_mob(baby));
        }
        for (uuid, owner_id, land_pos) in eff.pearl_teleports {
            self.apply_damage_local_or_route_pearl(uuid, owner_id, land_pos);
        }
        for (bp, st) in eff.place_blocks {
            let mut b_eff = BlockActionEffects::default();
            let (_, _, _, lus) = self.chunks.apply_block_transaction(bp, st);
            b_eff.light_updates = lus;
            push_block_update(bp, st, &mut b_eff);
            self.dispatch_block_effects(b_eff);
        }
        for (pos, stack) in eff.drop_items {
            self.spawn_sim_entity_local(SimEntity::new(
                next_entity_id(),
                pos,
                Vec3::ZERO,
                SimEntityKind::Item {
                    stack,
                    pickup_delay: 10,
                    age: 0,
                },
            ));
        }
        for (src_id, center, radius) in eff.explosions {
            self.trigger_explosion(src_id, center, radius);
        }
    }

    fn teleport_and_damage_local(
        &mut self,
        uuid: Uuid,
        pos: Vec3,
        y_rot: f32,
        x_rot: f32,
        damage: Option<(DamageKind, f32)>,
    ) {
        if let Some((&cid, p)) = self.players.iter_mut().find(|(_, p)| p.uuid() == uuid) {
            p.teleport(pos, y_rot, x_rot);
            if let Some((kind, amount)) = damage {
                let src = DamageSource::simple(kind);
                self.apply_damage_local(cid, &src, amount, Vec3::ZERO);
            }
            if let Some(p) = self.players.get(&cid) {
                self.entity_dir.upsert(p.snapshot());
                let target =
                    RegionCoord::from_chunk(p.player.living.entity.chunk_pos(), self.region_shift);
                if target != self.coord
                    && let Some(moved) = self.players.shift_remove(&cid)
                {
                    let conn = moved.conn.clone();
                    self.metrics
                        .cross_region_handoffs
                        .fetch_add(1, Ordering::Relaxed);
                    self.router
                        .send_to_region(target, RegionMsg::HandoffPlayer(Box::new(moved)));
                    conn.common().set_region(target.rx, target.rz);
                }
            }
        } else if let Some(snap) = self.entity_dir.find_player_by_uuid(uuid) {
            let target = RegionCoord::from_chunk(snap.chunk, self.region_shift);
            if target != self.coord {
                let msg = match damage {
                    Some((kind, amount)) => RegionMsg::TeleportAndDamage {
                        uuid,
                        pos,
                        y_rot,
                        x_rot,
                        kind,
                        amount,
                    },
                    None => RegionMsg::TeleportPlayer {
                        uuid,
                        pos,
                        y_rot,
                        x_rot,
                    },
                };
                self.router.send_to_region(target, msg);
            }
        }
    }

    fn apply_damage_local_or_route_pearl(
        &mut self,
        uuid: Uuid,
        _owner_id: Option<i32>,
        land_pos: Vec3,
    ) {
        if self.players.values().any(|p| p.uuid() == uuid) {
            self.teleport_and_damage_local(uuid, land_pos, 0.0, 0.0, Some((DamageKind::Fall, 5.0)));
        } else if let Some(snap) = self.entity_dir.find_player_by_uuid(uuid) {
            let owner_region = RegionCoord::from_chunk(snap.chunk, self.region_shift);
            self.router.send_to_region(
                owner_region,
                RegionMsg::TeleportAndDamage {
                    uuid,
                    pos: land_pos,
                    y_rot: 0.0,
                    x_rot: 0.0,
                    kind: DamageKind::Fall,
                    amount: 5.0,
                },
            );
        }
    }

    fn trigger_explosion(&mut self, source_id: Option<i32>, center: Vec3, radius: f32) {
        let search_r = f64::from(radius) * 2.0 + 2.0;
        let snaps = self.entity_dir.query_range_sorted(
            source_id.unwrap_or(-1),
            center.x,
            center.z,
            search_r * search_r,
        );
        let targets: Vec<ExplosionEntityTarget> = snaps
            .iter()
            .filter(|s| s.is_player)
            .map(|s| ExplosionEntityTarget {
                entity_id: s.entity_id,
                conn_id: Some(s.conn_id),
                aabb: lux_core::AABB::new(
                    s.pos.x - 0.3,
                    s.pos.y,
                    s.pos.z - 0.3,
                    s.pos.x + 0.3,
                    s.pos.y + 1.8,
                    s.pos.z + 0.3,
                ),
                eye_pos: Vec3::new(s.pos.x, s.pos.y + 1.62, s.pos.z),
                ignore_explosion: false,
                knockback_resistance: 0.0,
            })
            .collect();

        let res = run_explosion(
            &self.chunks,
            &targets,
            center,
            radius,
            self.world_seed ^ (self.tick_count as i64),
            true,
        );

        crate::server::commands::fill_command::broadcast_batch_block_changes(
            self.command_runtime.as_ref(),
            &res.changed_blocks,
            res.light_updates,
        );

        for (drop_pos, stack) in res.spawned_drops {
            self.spawn_sim_entity_local(SimEntity::new(
                next_entity_id(),
                drop_pos,
                Vec3::new(0.0, 0.15, 0.0),
                SimEntityKind::Item {
                    stack,
                    pickup_delay: 10,
                    age: 0,
                },
            ));
        }

        let sound_id = SOUND_EVENT
            .id("minecraft:entity.generic.explode")
            .unwrap_or(0);
        let part_id = PARTICLE_TYPE.id("minecraft:explosion_emitter").unwrap_or(0);
        let small_part_id = PARTICLE_TYPE.id("minecraft:explosion").unwrap_or(0);

        let nearby = self
            .entity_dir
            .query_range_sorted(-1, center.x, center.z, 64.0 * 64.0);
        for v in nearby {
            if !v.is_player {
                continue;
            }
            let Some(conn) = &v.conn else {
                continue;
            };
            let hit = res.entity_hits.iter().find(|h| h.entity_id == v.entity_id);
            if let Ok(f) = PreparedFrame::new(&Explode {
                center: [center.x, center.y, center.z],
                radius,
                block_count: res.destroyed.len() as i32,
                player_knockback: hit.map(|h| [h.knockback.x, h.knockback.y, h.knockback.z]),
                explosion_particle: Particle {
                    type_id: part_id,
                    options: ParticleOptions::Simple,
                },
                explosion_sound: Holder::Reference(sound_id),
                block_particles: vec![WeightedExplosionParticle {
                    value: ExplosionParticleInfo {
                        particle: Particle {
                            type_id: small_part_id,
                            options: ParticleOptions::Simple,
                        },
                        scaling: 1.0,
                        speed: 1.0,
                    },
                    weight: 1,
                }],
                play_sound: true,
            }) {
                conn.send(f);
            }
        }

        for hit in res.entity_hits {
            if let Some(snap) = self.entity_dir.get(hit.entity_id) {
                let src = DamageSource {
                    kind: DamageKind::Explosion,
                    causing_entity_id: source_id,
                    direct_entity_id: source_id,
                    source_pos: Some(center),
                    attacker_name: None,
                };
                let target_region = RegionCoord::from_chunk(snap.chunk, self.region_shift);
                if target_region == self.coord
                    && let Some(cid) = hit.conn_id
                {
                    self.apply_damage_local(cid, &src, hit.damage, hit.knockback);
                } else {
                    self.router.send_to_region(
                        target_region,
                        RegionMsg::DamagePlayer {
                            target_uuid: snap.uuid,
                            source: src,
                            amount: hit.damage,
                            knockback: hit.knockback,
                        },
                    );
                }
            }
        }
    }

    fn tick_m6_systems(&mut self) {
        let due = self.ticks.collect_due_ticks(self.tick_count);
        if !due.is_empty() {
            let mut updater = CollectingNeighborUpdater::default();
            let mut ad = RegionRedstoneAdapter::new(self);
            for st in due {
                match st.kind {
                    TickKind::Block => {
                        run_scheduled_block_tick(&mut ad, &mut updater, st.pos, st.target_id);
                    }
                    TickKind::Fluid => {
                        let kind = FluidKind::from_tick_id(st.target_id);
                        if kind != FluidKind::Empty {
                            tick_fluid(&mut ad, st.pos, kind);
                        }
                    }
                }
            }
            ad.flush();
        }

        while let Some(ev) = self.ticks.block_events.pop_front() {
            let state = self.chunks.get_block_state_at(ev.pos);
            if block_registry_id(state) != ev.block_reg_id {
                continue;
            }
            let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
            let triggered = if matches!(bare, "piston" | "sticky_piston") {
                let mut updater = CollectingNeighborUpdater::default();
                let mut ad = RegionRedstoneAdapter::new(self);
                let ok = trigger_piston_event(&mut ad, &mut updater, ev.pos, state, ev.b0, ev.b1);
                ad.flush();
                ok
            } else {
                false
            };
            if triggered
                && let Ok(f) = PreparedFrame::new(&play::BlockEvent {
                    pos: ev.pos,
                    b0: ev.b0,
                    b1: ev.b1,
                    block: ev.block_reg_id,
                })
            {
                self.broadcast_chunk_frame(ChunkPos::new(ev.pos.x >> 4, ev.pos.z >> 4), f);
            }
        }

        if !self.active_moving_pistons.is_empty() {
            let pistons: Vec<BlockPos> = self.active_moving_pistons.iter().copied().collect();
            let mut updater = CollectingNeighborUpdater::default();
            let mut ad = RegionRedstoneAdapter::new(self);
            for ppos in pistons {
                let cur = ad.state_at(ppos);
                if block_name(cur) == "minecraft:moving_piston" {
                    tick_moving_piston(&mut ad, &mut updater, ppos);
                } else {
                    ad.world.active_moving_pistons.shift_remove(&ppos);
                }
            }
            ad.flush();
        }

        self.ticks.finish_tick();
    }
}

struct RegionRedstoneAdapter<'a> {
    world: &'a mut RegionWorld,
    pending_frames: Vec<(ChunkPos, PreparedFrame)>,
    pending_lights: Vec<ChunkLightUpdate>,
    pending_tnt: Vec<BlockPos>,
}

impl<'a> RegionRedstoneAdapter<'a> {
    fn new(world: &'a mut RegionWorld) -> Self {
        Self {
            world,
            pending_frames: Vec::new(),
            pending_lights: Vec::new(),
            pending_tnt: Vec::new(),
        }
    }

    fn state_at(&self, pos: BlockPos) -> u16 {
        self.world.chunks.get_block_state_at(pos)
    }

    fn flush(self) {
        let world = self.world;
        for (cp, f) in self.pending_frames {
            world.broadcast_chunk_frame(cp, f);
        }
        for ChunkLightUpdate {
            chunk_pos,
            light_data,
        } in self.pending_lights
        {
            if let Ok(frame) = PreparedFrame::new(&play::LightUpdate {
                x: chunk_pos.x,
                z: chunk_pos.z,
                light: light_data,
            }) {
                world.broadcast_chunk_frame(chunk_pos, frame);
            }
        }
        for pos in self.pending_tnt {
            let tnt_id = next_entity_id();
            let tnt = SimEntity::new(
                tnt_id,
                Vec3::new(
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y),
                    f64::from(pos.z) + 0.5,
                ),
                Vec3::new(0.0, 0.2, 0.0),
                SimEntityKind::PrimedTnt {
                    fuse: 80,
                    block_state: default_state_by_name("minecraft:tnt").unwrap_or(0),
                    power: 4.0,
                    owner_id: None,
                },
            );
            let coord =
                RegionCoord::from_chunk(ChunkPos::new(pos.x >> 4, pos.z >> 4), world.region_shift);
            if coord == world.coord {
                world.spawn_sim_entity_local(tnt);
            } else {
                world
                    .router
                    .send_to_region(coord, RegionMsg::SpawnSimEntity(Box::new(tnt)));
            }
        }
    }
}

impl RedstoneWorld for RegionRedstoneAdapter<'_> {
    fn game_time(&self) -> u64 {
        self.world.tick_count
    }

    fn get_block_state(&self, pos: BlockPos) -> u16 {
        self.world.chunks.get_block_state_at(pos)
    }

    fn set_block_state(
        &mut self,
        pos: BlockPos,
        new_state: u16,
        custom_be: Option<BlockEntityDataModel>,
    ) -> u16 {
        let is_moving = block_name(new_state) == "minecraft:moving_piston";
        let has_custom = custom_be.is_some();
        let (old_state, _removed_be, added_be, lus) = self
            .world
            .chunks
            .apply_block_transaction_with_be(pos, new_state, custom_be);
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        if (old_state != new_state || has_custom)
            && let Ok(f) = PreparedFrame::new(&play::BlockUpdate {
                pos,
                block_state: i32::from(new_state),
            })
        {
            self.pending_frames.push((cp, f));
        }
        if let Some(model) = added_be
            && let Ok(f) = PreparedFrame::new(&BlockEntityData {
                pos,
                block_entity_type: model.registry_id(),
                tag: Trusted(model.to_anvil_nbt()),
            })
        {
            self.pending_frames.push((cp, f));
        }
        self.pending_lights.extend(lus);
        if is_moving {
            let target = RegionCoord::from_chunk(cp, self.world.region_shift);
            if target == self.world.coord {
                self.world.active_moving_pistons.insert(pos);
            } else {
                self.world
                    .router
                    .send_to_region(target, RegionMsg::TrackMovingPiston(pos));
            }
        } else {
            self.world.active_moving_pistons.shift_remove(&pos);
        }
        old_state
    }

    fn get_block_entity(&self, pos: BlockPos) -> Option<BlockEntityDataModel> {
        self.world.chunks.get_block_entity_model(pos)
    }

    fn set_block_entity(&mut self, model: BlockEntityDataModel) {
        let pos = model.pos();
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        self.world.chunks.put_block_entity_model(&model);
        if let Ok(f) = PreparedFrame::new(&BlockEntityData {
            pos,
            block_entity_type: model.registry_id(),
            tag: Trusted(model.to_anvil_nbt()),
        }) {
            self.pending_frames.push((cp, f));
        }
    }

    fn schedule_block_tick(
        &mut self,
        pos: BlockPos,
        block_reg_id: i32,
        delay: u64,
        priority: TickPriority,
    ) {
        if self.is_pos_local(pos) {
            self.world.ticks.schedule_tick(
                TickKind::Block,
                pos,
                block_reg_id,
                self.world.tick_count,
                delay,
                priority,
            );
        } else {
            let target = RegionCoord::from_chunk(
                ChunkPos::new(pos.x >> 4, pos.z >> 4),
                self.world.region_shift,
            );
            self.world.router.send_to_region(
                target,
                RegionMsg::ScheduleTick(ScheduledTick {
                    trigger_tick: self.world.tick_count.saturating_add(delay),
                    priority,
                    sub_tick_order: 0,
                    pos,
                    kind: TickKind::Block,
                    target_id: block_reg_id,
                }),
            );
        }
    }

    fn has_scheduled_block_tick(&self, pos: BlockPos, block_reg_id: i32) -> bool {
        self.world
            .ticks
            .has_scheduled_tick(TickKind::Block, pos, block_reg_id)
    }

    fn will_tick_this_tick(&self, pos: BlockPos, block_reg_id: i32) -> bool {
        self.world
            .ticks
            .will_tick_this_tick(TickKind::Block, pos, block_reg_id)
    }

    fn schedule_fluid_tick(&mut self, pos: BlockPos, kind: FluidKind, delay: u64) {
        if kind == FluidKind::Empty {
            return;
        }
        if self.is_pos_local(pos) {
            self.world.ticks.schedule_tick(
                TickKind::Fluid,
                pos,
                kind.tick_id(),
                self.world.tick_count,
                delay,
                TickPriority::Normal,
            );
        } else {
            let target = RegionCoord::from_chunk(
                ChunkPos::new(pos.x >> 4, pos.z >> 4),
                self.world.region_shift,
            );
            self.world.router.send_to_region(
                target,
                RegionMsg::ScheduleTick(ScheduledTick {
                    trigger_tick: self.world.tick_count.saturating_add(delay),
                    priority: TickPriority::Normal,
                    sub_tick_order: 0,
                    pos,
                    kind: TickKind::Fluid,
                    target_id: kind.tick_id(),
                }),
            );
        }
    }

    fn queue_block_event(&mut self, pos: BlockPos, block_reg_id: i32, b0: u8, b1: u8) {
        let ev = BlockEventData {
            pos,
            block_reg_id,
            b0,
            b1,
        };
        if self.is_pos_local(pos) {
            self.world.ticks.push_block_event(ev);
        } else {
            let target = RegionCoord::from_chunk(
                ChunkPos::new(pos.x >> 4, pos.z >> 4),
                self.world.region_shift,
            );
            self.world
                .router
                .send_to_region(target, RegionMsg::QueueBlockEvent(ev));
        }
    }

    fn record_torch_toggle(&mut self, pos: BlockPos, when: u64) -> bool {
        self.world
            .torch_toggles
            .retain(|&(_, t)| when.saturating_sub(t) <= 60);
        self.world.torch_toggles.push_back((pos, when));
        let count = self
            .world
            .torch_toggles
            .iter()
            .filter(|&&(p, _)| p == pos)
            .count();
        count >= 8
    }

    fn ignite_tnt(&mut self, pos: BlockPos) {
        self.pending_tnt.push(pos);
    }

    fn has_entity_at(&self, pos: BlockPos) -> bool {
        let min_x = f64::from(pos.x);
        let max_x = min_x + 1.0;
        let min_y = f64::from(pos.y);
        let max_y = min_y + 1.0;
        let min_z = f64::from(pos.z);
        let max_z = min_z + 1.0;
        for p in self.world.players.values() {
            let bb = p.player.living.entity.bounding_box();
            if bb.max_x > min_x
                && bb.min_x < max_x
                && bb.max_y > min_y
                && bb.min_y < max_y
                && bb.max_z > min_z
                && bb.min_z < max_z
            {
                return true;
            }
        }
        for e in self.world.entities.values() {
            let ep = e.entity.pos;
            if ep.x >= min_x
                && ep.x <= max_x
                && ep.y >= min_y
                && ep.y <= max_y
                && ep.z >= min_z
                && ep.z <= max_z
            {
                return true;
            }
        }
        false
    }

    fn emit_level_event(&mut self, event_type: i32, pos: BlockPos, data: i32) {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        if let Ok(f) = PreparedFrame::new(&play::LevelEvent {
            event_type,
            pos,
            data,
            global_event: false,
        }) {
            self.pending_frames.push((cp, f));
        }
    }

    fn is_pos_local(&self, pos: BlockPos) -> bool {
        RegionCoord::from_chunk(
            ChunkPos::new(pos.x >> 4, pos.z >> 4),
            self.world.region_shift,
        ) == self.world.coord
    }

    fn enqueue_remote_neighbor(&mut self, pos: BlockPos, from_pos: BlockPos) {
        let target = RegionCoord::from_chunk(
            ChunkPos::new(pos.x >> 4, pos.z >> 4),
            self.world.region_shift,
        );
        self.world
            .router
            .send_to_region(target, RegionMsg::NeighborChanged { pos, from_pos });
    }
}

impl FluidWorld for RegionRedstoneAdapter<'_> {
    fn get_block_state(&self, pos: BlockPos) -> u16 {
        self.world.chunks.get_block_state_at(pos)
    }

    fn set_fluid_block(&mut self, pos: BlockPos, new_state: u16, _old_state: u16) {
        RedstoneWorld::set_block_state(self, pos, new_state, None);
    }

    fn schedule_fluid_tick(&mut self, pos: BlockPos, kind: FluidKind, delay: u64) {
        RedstoneWorld::schedule_fluid_tick(self, pos, kind, delay);
    }
}

#[allow(dead_code)]
fn _keep_chunk_view_ref() {
    let _ = update_player_chunk_view as fn(&mut ServerPlayer, i32);
}

fn fallback_mob_drops(bare: &str) -> Vec<ItemStack> {
    match bare {
        "zombie" | "husk" | "drowned" => {
            vec![ItemStack::new(Identifier::vanilla("rotten_flesh"), 1)]
        }
        "skeleton" | "stray" => vec![
            ItemStack::new(Identifier::vanilla("bone"), 1),
            ItemStack::new(Identifier::vanilla("arrow"), 1),
        ],
        "creeper" => vec![ItemStack::new(Identifier::vanilla("gunpowder"), 1)],
        "spider" | "cave_spider" => vec![ItemStack::new(Identifier::vanilla("string"), 1)],
        "enderman" => vec![ItemStack::new(Identifier::vanilla("ender_pearl"), 1)],
        "blaze" => vec![ItemStack::new(Identifier::vanilla("blaze_rod"), 1)],
        "slime" => vec![ItemStack::new(Identifier::vanilla("slime_ball"), 1)],
        "cow" => vec![
            ItemStack::new(Identifier::vanilla("beef"), 1),
            ItemStack::new(Identifier::vanilla("leather"), 1),
        ],
        "pig" => vec![ItemStack::new(Identifier::vanilla("porkchop"), 1)],
        "sheep" => vec![
            ItemStack::new(Identifier::vanilla("white_wool"), 1),
            ItemStack::new(Identifier::vanilla("mutton"), 1),
        ],
        "chicken" => vec![
            ItemStack::new(Identifier::vanilla("chicken"), 1),
            ItemStack::new(Identifier::vanilla("feather"), 1),
        ],
        "iron_golem" => vec![ItemStack::new(Identifier::vanilla("iron_ingot"), 3)],
        _ => Vec::new(),
    }
}
