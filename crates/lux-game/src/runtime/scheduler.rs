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

use crate::commands::command_source_stack::CommandRuntime;
use crate::commands::commands::Commands;
use crate::runtime::chunk_store::ShardedChunkStore;
use crate::runtime::compute_pool::ComputePool;
use crate::runtime::entity_dir::ShardedEntityDirectory;
use crate::runtime::region::{
    GlobalEvent, RegionConfig, RegionCoord, RegionInbox, RegionMsg, RegionRouter, RegionWorld,
    ServerMetrics, ThreadingMode,
};
use crate::server::packs::vanilla_pack::VanillaPack;
use crate::world::item::crafting::RecipeBook;
use crate::world::level::saveddata::maps::SharedMapStorage;

const TICK_INTERVAL: Duration = Duration::from_millis(50);

struct SlotEntry {
    coord: RegionCoord,
    inbox: Arc<RegionInbox>,
    world: Option<Box<RegionWorld>>,
    parked: bool,
}

struct SchedulerState {
    /// Regions keyed by coordinate for O(log R) deterministic lookup & route creation.
    coords: BTreeMap<RegionCoord, usize>,
    slots: Vec<SlotEntry>,
    /// Min-heap of `(next_tick_deadline, slot_index)` for regions currently idle (not ticking).
    due: BinaryHeap<Reverse<(Instant, usize)>>,
}

struct SharedScheduler {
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
    let mut guard = shared.state.lock().expect("scheduler state poisoned");
    if let Some(&idx) = guard.coords.get(&coord) {
        guard.slots[idx].inbox.push(msg);
        if guard.slots[idx].parked {
            guard.slots[idx].parked = false;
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
    let world = Box::new(RegionWorld {
        coord,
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
            shared.world_seed ^ (i64::from(coord.rx) << 32) ^ i64::from(coord.rz),
        ),
        raids: Vec::new(),
        next_raid_id: 1,
        chunks: Arc::clone(&shared.chunks),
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
        maps: Arc::clone(&shared.maps),
        router,
        metrics: Arc::clone(&shared.metrics),
        stop_flag: Arc::clone(&shared.stop_flag),
    });

    let idx = guard.slots.len();
    guard.coords.insert(coord, idx);
    guard.slots.push(SlotEntry {
        coord,
        inbox,
        world: Some(world),
        parked: false,
    });
    guard.due.push(Reverse((Instant::now(), idx)));
    idx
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
        let shared = Arc::new(SharedScheduler {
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

        // Pre-seed origin region (0, 0)
        let _ = ensure_region_inner(&shared, RegionCoord { rx: 0, rz: 0 });

        Self { shared, workers }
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

    pub fn send_to_region(&self, coord: RegionCoord, msg: RegionMsg) {
        dispatch_to_region(&self.shared, coord, msg, true);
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
            guard.slots[idx].parked = true;
        } else {
            guard.due.push(Reverse((next_deadline, idx)));
            if next_deadline <= now && guard.due.len() > 1 {
                shared.cv.notify_one();
            }
        }
    }
}
