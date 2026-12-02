//! Multi-core spatial `RegionScheduler` (`ThreadingMode::Regional` and `ThreadingMode::Sequential`).
//!
//! Uses ownership-as-synchronization (`Option<Box<RegionWorld>>` slots + deadline min-heap):
//! worker threads take exclusive ownership of due regions, tick with zero mutex contention, and
//! return them with `next_tick += 50 ms`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use lux_core::Identifier;

use crate::commands::command_source_stack::CommandRuntime;
use crate::commands::commands::Commands;
use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;
use crate::runtime::entity_dir::ShardedEntityDirectory;
use crate::runtime::region::{
    GlobalEvent, RegionConfig, RegionCoord, RegionInbox, RegionMsg, RegionRouter,
    RegionTickScratch, RegionWorld, ServerMetrics, ThreadingMode,
};
use crate::server::packs::vanilla_pack::VanillaPack;
use crate::world::item::crafting::RecipeBook;
use crate::world::level::saveddata::maps::SharedMapStorage;

const TICK_INTERVAL: Duration = Duration::from_millis(50);
const ROUTE_SHARDS: usize = 256;

#[inline]
fn route_shard_idx(coord: RegionCoord) -> usize {
    let mut x = (u64::from(coord.dim_id) << 48)
        ^ (u64::from(coord.rx as u32) << 24)
        ^ u64::from(coord.rz as u32);
    x = x.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (x >> 56) as usize & (ROUTE_SHARDS - 1)
}

#[repr(align(64))]
struct RouteSlot {
    inbox: Arc<RegionInbox>,
    parked: AtomicBool,
}

#[repr(align(64))]
struct RouteShard(RwLock<IndexMap<RegionCoord, Arc<RouteSlot>>>);

struct SlotEntry {
    coord: RegionCoord,
    inbox: Arc<RegionInbox>,
    route: Arc<RouteSlot>,
    world: Option<Box<RegionWorld>>,
    parked: bool,
}

struct SchedulerState {
    /// Regions keyed by coordinate for deterministic iteration & route creation.
    coords: BTreeMap<RegionCoord, usize>,
    slots: Vec<SlotEntry>,
    /// Min-heap of `(next_tick_deadline, slot_index)` for regions currently idle (not ticking).
    due: BinaryHeap<Reverse<(Instant, usize)>>,
}

struct SharedScheduler {
    routes: Box<[RouteShard]>,
    state: Mutex<SchedulerState>,
    cv: Condvar,
    shutdown: AtomicBool,
    sprint_mode: AtomicBool,
    finished_workers: AtomicUsize,
    worker_total: usize,
    cfg: RegionConfig,
    server_view_distance: i32,
    entity_broadcast_pct: i32,
    chunks: Arc<ShardedChunkStore>,
    dimensions: RwLock<Vec<(Identifier, Arc<ShardedChunkStore>)>>,
    entity_dir: Arc<ShardedEntityDirectory>,
    compute_pool: Arc<ComputePool>,
    commands: Arc<Commands>,
    command_runtime: Arc<dyn CommandRuntime>,
    recipes: Arc<RwLock<Arc<RecipeBook>>>,
    pack: Arc<RwLock<Arc<VanillaPack>>>,
    pack_epoch: Arc<AtomicU64>,
    maps: Arc<SharedMapStorage>,
    world_seed: i64,
    spawn_pos: lux_core::Vec3,
    global_tx: mpsc::Sender<GlobalEvent>,
    metrics: Arc<ServerMetrics>,
    stop_flag: Arc<AtomicBool>,
}

struct HubRouter {
    sched: std::sync::Weak<SharedScheduler>,
    global_tx: mpsc::Sender<GlobalEvent>,
}

impl RegionRouter for HubRouter {
    fn send_to_region(&self, coord: RegionCoord, msg: RegionMsg) {
        if let Some(s) = self.sched.upgrade() {
            dispatch_to_region(&s, coord, msg, true);
        }
    }

    fn send_if_exists(&self, coord: RegionCoord, msg: RegionMsg) {
        if let Some(s) = self.sched.upgrade() {
            dispatch_to_region(&s, coord, msg, false);
        }
    }

    fn emit_global(&self, event: GlobalEvent) {
        let _ = self.global_tx.send(event);
    }
}

fn dispatch_to_region(
    shared: &Arc<SharedScheduler>,
    coord: RegionCoord,
    msg: RegionMsg,
    create_if_missing: bool,
) {
    // Lock-free / 256-sharded active region fast path: push directly to region inbox without
    // touching any global lock whenever the target region is already running.
    let shard_idx = route_shard_idx(coord);
    {
        let routes = shared.routes[shard_idx]
            .0
            .read()
            .expect("scheduler routes poisoned");
        if let Some(route) = routes.get(&coord) {
            route.inbox.push(msg);
            std::sync::atomic::fence(Ordering::SeqCst);
            if !route.parked.load(Ordering::SeqCst) {
                return;
            }
            drop(routes);
            let mut guard = shared.state.lock().expect("scheduler state poisoned");
            if let Some(&idx) = guard.coords.get(&coord)
                && guard.slots[idx].parked
            {
                guard.slots[idx].parked = false;
                guard.slots[idx]
                    .route
                    .parked
                    .store(false, Ordering::Release);
                guard.due.push(Reverse((Instant::now(), idx)));
                shared.cv.notify_one();
            }
            return;
        }
    }

    let mut guard = shared.state.lock().expect("scheduler state poisoned");
    if let Some(&idx) = guard.coords.get(&coord) {
        guard.slots[idx].inbox.push(msg);
        if guard.slots[idx].parked {
            guard.slots[idx].parked = false;
            guard.slots[idx]
                .route
                .parked
                .store(false, Ordering::Release);
            guard.due.push(Reverse((Instant::now(), idx)));
            shared.cv.notify_one();
        }
        return;
    }
    if !create_if_missing {
        return;
    }
    let idx = insert_region_slot_locked(&mut guard, shared, coord);
    guard.slots[idx].inbox.push(msg);
    shared.cv.notify_one();
}

fn ensure_region_inner(shared: &Arc<SharedScheduler>, coord: RegionCoord) -> Arc<RegionInbox> {
    let shard_idx = route_shard_idx(coord);
    {
        let routes = shared.routes[shard_idx]
            .0
            .read()
            .expect("scheduler routes poisoned");
        if let Some(route) = routes.get(&coord) {
            return Arc::clone(&route.inbox);
        }
    }
    let mut guard = shared.state.lock().expect("scheduler state poisoned");
    if let Some(&idx) = guard.coords.get(&coord) {
        return Arc::clone(&guard.slots[idx].inbox);
    }
    let idx = insert_region_slot_locked(&mut guard, shared, coord);
    shared.cv.notify_one();
    Arc::clone(&guard.slots[idx].inbox)
}

fn insert_region_slot_locked(
    guard: &mut SchedulerState,
    shared: &Arc<SharedScheduler>,
    coord: RegionCoord,
) -> usize {
    let inbox = Arc::new(RegionInbox::new());
    let router: Arc<dyn RegionRouter> = Arc::new(HubRouter {
        sched: Arc::downgrade(shared),
        global_tx: shared.global_tx.clone(),
    });
    let (dimension, chunks) = {
        let dims = shared.dimensions.read().expect("scheduler dims poisoned");
        if let Some((dim_name, store)) = dims.get(usize::from(coord.dim_id)) {
            (dim_name.clone(), Arc::clone(store))
        } else {
            (Identifier::vanilla("overworld"), Arc::clone(&shared.chunks))
        }
    };
    let world = Box::new(RegionWorld {
        coord,
        dimension,
        inbox: Arc::clone(&inbox),
        players: indexmap::IndexMap::new(),
        entities: indexmap::IndexMap::new(),
        region_shift: shared.cfg.region_shift,
        server_view_distance: shared.server_view_distance,
        entity_broadcast_pct: shared.entity_broadcast_pct,
        world_seed: shared.world_seed,
        spawn_pos: shared.spawn_pos,
        tick_count: 0,
        idle_ticks: 0,
        ticks: crate::world::ticks::level_ticks::RegionTickAccess::new(),
        torch_toggles: std::collections::VecDeque::new(),
        active_moving_pistons: indexmap::IndexSet::new(),
        poi: crate::world::level::poi::PoiManager::default(),
        spawner: crate::world::level::natural_spawner::NaturalSpawner::new(
            shared.world_seed
                ^ (i64::from(coord.dim_id) << 48)
                ^ (i64::from(coord.rx) << 32)
                ^ i64::from(coord.rz),
        ),
        raids: Vec::new(),
        next_raid_id: 1,
        chunks,
        entity_dir: Arc::clone(&shared.entity_dir),
        compute_pool: Arc::clone(&shared.compute_pool),
        commands: Arc::clone(&shared.commands),
        command_runtime: Arc::clone(&shared.command_runtime),
        recipes: Arc::clone(&shared.recipes),
        pack: Arc::clone(&shared.pack),
        pack_epoch: Arc::clone(&shared.pack_epoch),
        cached_pack_epoch: 0,
        cached_pack: None,
        cached_recipes: None,
        cached_rules_epoch: 0,
        cached_natural_regen: true,
        cached_spawn_mobs: true,
        routed_this_tick: 0,
        scratch: RegionTickScratch::default(),
        maps: Arc::clone(&shared.maps),
        router,
        metrics: Arc::clone(&shared.metrics),
        stop_flag: Arc::clone(&shared.stop_flag),
    });

    let idx = guard.slots.len();
    let route = Arc::new(RouteSlot {
        inbox: Arc::clone(&inbox),
        parked: AtomicBool::new(false),
    });
    guard.coords.insert(coord, idx);
    guard.slots.push(SlotEntry {
        coord,
        inbox,
        route: Arc::clone(&route),
        world: Some(world),
        parked: false,
    });
    shared.routes[route_shard_idx(coord)]
        .0
        .write()
        .expect("scheduler routes poisoned")
        .insert(coord, route);
    guard.due.push(Reverse((Instant::now(), idx)));
    idx
}

/// Lightweight telemetry summary of one spatial region slot (read off-tick by UI/status observers).
#[derive(Debug, Clone)]
pub struct RegionSummary {
    pub coord: RegionCoord,
    pub dimension: String,
    pub parked: bool,
    pub ticking_now: bool,
    pub tick_count: u64,
    pub player_count: usize,
    pub entity_count: usize,
    pub idle_ticks: u64,
}

/// Multi-core region scheduler managing all spatial `RegionWorld` instances.
pub struct RegionScheduler {
    shared: Arc<SharedScheduler>,
    workers: Vec<JoinHandle<()>>,
}

impl RegionScheduler {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cfg: RegionConfig,
        server_view_distance: i32,
        entity_broadcast_pct: i32,
        chunks: Arc<ShardedChunkStore>,
        entity_dir: Arc<ShardedEntityDirectory>,
        compute_pool: Arc<ComputePool>,
        commands: Arc<Commands>,
        command_runtime: Arc<dyn CommandRuntime>,
        pack: Arc<VanillaPack>,
        maps: Arc<SharedMapStorage>,
        world_seed: i64,
        spawn_pos: lux_core::Vec3,
        global_tx: mpsc::Sender<GlobalEvent>,
        metrics: Arc<ServerMetrics>,
        stop_flag: Arc<AtomicBool>,
    ) -> Self {
        let recipes_lock = Arc::new(RwLock::new(Arc::clone(&pack.recipes)));
        let pack_lock = Arc::new(RwLock::new(pack));
        let worker_total = if cfg.mode == ThreadingMode::Regional {
            cfg.tick_threads.max(1)
        } else {
            0
        };
        let init_dims = vec![(Identifier::vanilla("overworld"), Arc::clone(&chunks))];
        let shared = Arc::new(SharedScheduler {
            routes: (0..ROUTE_SHARDS)
                .map(|_| RouteShard(RwLock::new(IndexMap::new())))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            state: Mutex::new(SchedulerState {
                coords: BTreeMap::new(),
                slots: Vec::new(),
                due: BinaryHeap::new(),
            }),
            cv: Condvar::new(),
            shutdown: AtomicBool::new(false),
            sprint_mode: AtomicBool::new(false),
            finished_workers: AtomicUsize::new(0),
            worker_total,
            cfg,
            server_view_distance,
            entity_broadcast_pct,
            chunks,
            dimensions: RwLock::new(init_dims),
            entity_dir,
            compute_pool,
            commands,
            command_runtime,
            recipes: Arc::clone(&recipes_lock),
            pack: Arc::clone(&pack_lock),
            pack_epoch: Arc::new(AtomicU64::new(1)),
            maps,
            world_seed,
            spawn_pos,
            global_tx,
            metrics,
            stop_flag,
        });

        let mut workers = Vec::new();
        if cfg.mode == ThreadingMode::Regional {
            for i in 0..worker_total {
                let s = Arc::clone(&shared);
                let h = thread::Builder::new()
                    .name(format!("lux-tick-{i}"))
                    .stack_size(2 * 1024 * 1024)
                    .spawn(move || tick_worker_loop(&s))
                    .expect("spawn lux-tick worker");
                workers.push(h);
            }
        }

        // Pre-seed origin region (overworld: 0, 0)
        let _ = ensure_region_inner(&shared, RegionCoord::overworld(0, 0));

        Self { shared, workers }
    }

    /// Registers (or resolves an existing) dimension id (`0..=32767`) for `RegionWorld` chunk routing.
    pub fn register_dimension(&self, dim: Identifier, store: Arc<ShardedChunkStore>) -> u16 {
        let mut dims = self
            .shared
            .dimensions
            .write()
            .expect("scheduler dims poisoned");
        if let Some(pos) = dims.iter().position(|(id, _)| id == &dim) {
            return pos as u16;
        }
        let idx = dims.len();
        assert!(idx <= 0x7FFF, "too many registered dimensions");
        dims.push((dim, store));
        idx as u16
    }

    pub fn dimension_id(&self, dim: &Identifier) -> Option<u16> {
        self.shared
            .dimensions
            .read()
            .expect("scheduler dims poisoned")
            .iter()
            .position(|(id, _)| id == dim)
            .map(|idx| idx as u16)
    }

    pub fn worker_count(&self) -> usize {
        self.workers.len()
    }

    pub fn set_sprint_mode(&self, enabled: bool) {
        let prev = self.shared.sprint_mode.swap(enabled, Ordering::AcqRel);
        if prev != enabled {
            if enabled {
                let mut guard = self.shared.state.lock().expect("scheduler state poisoned");
                let now = Instant::now();
                let entries: Vec<usize> = guard.due.drain().map(|Reverse((_, idx))| idx).collect();
                for idx in entries {
                    guard.due.push(Reverse((now, idx)));
                }
                for idx in 0..guard.slots.len() {
                    if guard.slots[idx].parked {
                        guard.slots[idx].parked = false;
                        guard.due.push(Reverse((now, idx)));
                    }
                }
            }
            self.shared.cv.notify_all();
        }
    }

    pub fn set_recipes(&self, recipes: Arc<RecipeBook>) {
        *self.shared.recipes.write().expect("recipes lock poisoned") = recipes;
        self.shared.pack_epoch.fetch_add(1, Ordering::Release);
    }

    pub fn set_pack(&self, pack: Arc<VanillaPack>) {
        *self.shared.recipes.write().expect("recipes lock poisoned") = Arc::clone(&pack.recipes);
        *self.shared.pack.write().expect("pack lock poisoned") = pack;
        self.shared.pack_epoch.fetch_add(1, Ordering::Release);
    }

    pub fn region_count(&self) -> usize {
        self.shared
            .state
            .lock()
            .expect("scheduler state poisoned")
            .slots
            .len()
    }

    /// Snapshot `(entity_ticks, connection_do_ticks)` and current region coord for a player UUID.
    pub fn inspect_player(
        &self,
        uuid: uuid::Uuid,
    ) -> Option<(RegionCoord, u64, u64, lux_core::Vec3)> {
        let guard = self.shared.state.lock().expect("scheduler state poisoned");
        for slot in &guard.slots {
            if let Some(world) = slot.world.as_deref()
                && let Some((_, p)) = world.players.iter().find(|(_, p)| p.uuid() == uuid)
            {
                return Some((
                    slot.coord,
                    p.entity_ticks,
                    p.connection_do_ticks,
                    p.player.living.entity.pos,
                ));
            }
        }
        None
    }

    /// Snapshot of all currently registered spatial region coordinates.
    pub fn region_coords(&self) -> Vec<RegionCoord> {
        self.shared
            .state
            .lock()
            .expect("scheduler state poisoned")
            .coords
            .keys()
            .copied()
            .collect()
    }

    /// Snapshot of per-region telemetry for admin dashboards (non-blocking relative to tick math;
    /// skips inspecting the `RegionWorld` body if a worker currently owns it for this tick).
    pub fn region_summaries(&self) -> Vec<RegionSummary> {
        let guard = self.shared.state.lock().expect("scheduler state poisoned");
        guard
            .coords
            .values()
            .map(|&idx| {
                let slot = &guard.slots[idx];
                if let Some(world) = slot.world.as_deref() {
                    RegionSummary {
                        coord: slot.coord,
                        dimension: world.dimension.to_string(),
                        parked: slot.parked,
                        ticking_now: false,
                        tick_count: world.tick_count,
                        player_count: world.players.len(),
                        entity_count: world.entities.len(),
                        idle_ticks: world.idle_ticks,
                    }
                } else {
                    let dim = match slot.coord.dim_id {
                        0 => "minecraft:overworld".to_string(),
                        1 => "minecraft:the_nether".to_string(),
                        2 => "minecraft:the_end".to_string(),
                        id => format!("dim:{id}"),
                    };
                    RegionSummary {
                        coord: slot.coord,
                        dimension: dim,
                        parked: false,
                        ticking_now: true,
                        tick_count: 0,
                        player_count: 0,
                        entity_count: 0,
                        idle_ticks: 0,
                    }
                }
            })
            .collect()
    }

    pub fn send_to_region(&self, coord: RegionCoord, msg: RegionMsg) {
        dispatch_to_region(&self.shared, coord, msg, true);
    }

    pub fn send_if_exists(&self, coord: RegionCoord, msg: RegionMsg) {
        dispatch_to_region(&self.shared, coord, msg, false);
    }

    /// Runs one tick across all regions synchronously on the caller's thread (`ThreadingMode::Sequential`
    /// or single-step unit/difftest execution).
    pub fn tick_all_sequential(&self) {
        let coords: Vec<RegionCoord> = {
            let guard = self.shared.state.lock().expect("scheduler state poisoned");
            guard.coords.keys().copied().collect()
        };
        for coord in coords {
            let mut world_opt = {
                let mut guard = self.shared.state.lock().expect("scheduler state poisoned");
                guard
                    .coords
                    .get(&coord)
                    .copied()
                    .and_then(|idx| guard.slots[idx].world.take())
            };
            if let Some(ref mut world) = world_opt {
                world.tick();
                let mut guard = self.shared.state.lock().expect("scheduler state poisoned");
                if let Some(&idx) = guard.coords.get(&coord) {
                    guard.slots[idx].world = world_opt;
                }
            }
        }
    }

    /// Signals tick workers to stop, waits for any in-flight region tick to return its world,
    /// and collects a deterministic `PlayerSavedData` snapshot for every currently loaded player.
    pub fn shutdown_and_snapshot_players(
        &self,
    ) -> Vec<(
        uuid::Uuid,
        crate::world::level::storage::player_data_storage::PlayerSavedData,
    )> {
        self.shared.shutdown.store(true, Ordering::Release);
        {
            let _g = self.shared.state.lock().expect("scheduler state poisoned");
            self.shared.cv.notify_all();
        }
        // Wait until no worker holds any slot's `RegionWorld` (or all workers have exited)
        loop {
            let busy = {
                let guard = self.shared.state.lock().expect("scheduler state poisoned");
                guard.slots.iter().any(|s| s.world.is_none())
            };
            if !busy
                || (self.shared.worker_total > 0
                    && self.shared.finished_workers.load(Ordering::Acquire)
                        >= self.shared.worker_total)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        let guard = self.shared.state.lock().expect("scheduler state poisoned");
        let mut out = Vec::new();
        for slot in &guard.slots {
            if let Some(w) = &slot.world {
                out.extend(w.snapshot_all_players());
            }
        }
        out
    }
}

impl Drop for RegionScheduler {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        {
            let _g = self.shared.state.lock().expect("scheduler state poisoned");
            self.shared.cv.notify_all();
        }
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}

fn tick_worker_loop(shared: &SharedScheduler) {
    struct WorkerExitGuard<'a>(&'a SharedScheduler);
    impl Drop for WorkerExitGuard<'_> {
        fn drop(&mut self) {
            self.0.finished_workers.fetch_add(1, Ordering::AcqRel);
        }
    }
    let _exit_guard = WorkerExitGuard(shared);

    loop {
        let popped = {
            let mut guard = shared.state.lock().expect("scheduler state poisoned");
            loop {
                if shared.shutdown.load(Ordering::Acquire) {
                    return;
                }
                if let Some(&Reverse((deadline, idx))) = guard.due.peek() {
                    let now = Instant::now();
                    if now >= deadline {
                        guard.due.pop();
                        if let Some(world) = guard.slots[idx].world.take() {
                            break (idx, deadline, world);
                        }
                        continue;
                    }
                    let wait = deadline - now;
                    let (g, _) = shared
                        .cv
                        .wait_timeout(guard, wait)
                        .expect("scheduler state poisoned");
                    guard = g;
                } else {
                    guard = shared.cv.wait(guard).expect("scheduler state poisoned");
                }
            }
        };

        let (idx, deadline, mut world) = popped;
        let t0 = Instant::now();
        shared
            .metrics
            .active_tick_workers
            .fetch_add(1, Ordering::Relaxed);
        world.tick();
        shared
            .metrics
            .active_tick_workers
            .fetch_sub(1, Ordering::Relaxed);
        let elapsed_ns = t0.elapsed().as_nanos() as u64;
        shared
            .metrics
            .last_tick_nanos
            .store(elapsed_ns, Ordering::Relaxed);
        shared
            .metrics
            .region_tick_nanos_total
            .fetch_add(elapsed_ns, Ordering::Relaxed);

        let now = Instant::now();
        let next_deadline = if shared.sprint_mode.load(Ordering::Acquire) {
            now
        } else {
            (deadline + TICK_INTERVAL).max(now)
        };

        let mut guard = shared.state.lock().expect("scheduler state poisoned");
        let idle_for_park = !shared.sprint_mode.load(Ordering::Acquire)
            && world.idle_ticks >= 20
            && guard.slots[idx].inbox.is_empty();
        guard.slots[idx].world = Some(world);
        if idle_for_park {
            guard.slots[idx].route.parked.store(true, Ordering::SeqCst);
            if !guard.slots[idx].inbox.is_empty() {
                guard.slots[idx]
                    .route
                    .parked
                    .store(false, Ordering::Release);
                guard.slots[idx].parked = false;
                guard.due.push(Reverse((now, idx)));
                if guard.due.len() > 1 {
                    shared.cv.notify_one();
                }
            } else {
                guard.slots[idx].parked = true;
            }
        } else {
            guard.slots[idx]
                .route
                .parked
                .store(false, Ordering::Release);
            guard.due.push(Reverse((next_deadline, idx)));
            if next_deadline <= now && guard.due.len() > 1 {
                shared.cv.notify_one();
            }
        }
    }
}
