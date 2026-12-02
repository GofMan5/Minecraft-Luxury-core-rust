//! CPU worker pool (`ComputePool`) for off-tick parallel work across all CPU cores:
//! chunk generation, wire serialization, zlib-rs precompression, and async pack prep.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

#[repr(align(64))]
struct CacheAligned<T>(T);

struct BatchSync {
    remaining: AtomicUsize,
    lock: Mutex<()>,
    cv: Condvar,
}

type Job = Box<dyn FnOnce() + Send + 'static>;

struct PoolShared {
    hi_queue: Mutex<VecDeque<Job>>,
    queue: Mutex<VecDeque<Job>>,
    cv: Condvar,
    idle_cv: Condvar,
    hi_pending: CacheAligned<AtomicUsize>,
    shutdown: CacheAligned<AtomicBool>,
    completed_jobs: CacheAligned<AtomicU64>,
    active_workers: CacheAligned<AtomicUsize>,
    idle_waiters: CacheAligned<AtomicUsize>,
}

/// Multi-core worker pool with explicit stack size (`2 MiB`) and graceful shutdown.
/// When `workers == 0` (used by `ThreadingMode::Sequential`), jobs run inline synchronously.
pub struct ComputePool {
    shared: Arc<PoolShared>,
    handles: Vec<JoinHandle<()>>,
    num_workers: usize,
}

impl ComputePool {
    pub fn new(num_workers: usize) -> Self {
        let shared = Arc::new(PoolShared {
            hi_queue: Mutex::new(VecDeque::new()),
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            idle_cv: Condvar::new(),
            hi_pending: CacheAligned(AtomicUsize::new(0)),
            shutdown: CacheAligned(AtomicBool::new(false)),
            completed_jobs: CacheAligned(AtomicU64::new(0)),
            active_workers: CacheAligned(AtomicUsize::new(0)),
            idle_waiters: CacheAligned(AtomicUsize::new(0)),
        });

        let mut handles = Vec::with_capacity(num_workers);
        for i in 0..num_workers {
            let s = Arc::clone(&shared);
            let h = thread::Builder::new()
                .name(format!("lux-compute-{i}"))
                .stack_size(2 * 1024 * 1024)
                .spawn(move || worker_loop(&s))
                .expect("spawn lux-compute worker");
            handles.push(h);
        }

        Self {
            shared,
            handles,
            num_workers,
        }
    }

    /// Optimal worker count for parallel CPU compute (chunks, compression, worldgen).
    pub fn default_worker_count() -> usize {
        let cpus = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        (cpus / 2).clamp(2, 64)
    }

    pub fn worker_count(&self) -> usize {
        self.num_workers
    }

    pub fn completed_jobs(&self) -> u64 {
        self.shared.completed_jobs.0.load(Ordering::Relaxed)
    }

    pub fn active_workers(&self) -> usize {
        self.shared.active_workers.0.load(Ordering::Relaxed)
    }

    /// Blocks cleanly until every previously spawned job finishes executing.
    pub fn wait_idle(&self) {
        if self.num_workers == 0 {
            return;
        }
        struct WaiterGuard<'a>(&'a AtomicUsize);
        impl Drop for WaiterGuard<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let _waiter = {
            self.shared.idle_waiters.0.fetch_add(1, Ordering::SeqCst);
            WaiterGuard(&self.shared.idle_waiters.0)
        };
        let mut q = self.shared.queue.lock().expect("compute queue poisoned");
        while !q.is_empty()
            || self.shared.hi_pending.0.load(Ordering::SeqCst) > 0
            || self.shared.active_workers.0.load(Ordering::SeqCst) > 0
        {
            q = self.shared.idle_cv.wait(q).expect("compute queue poisoned");
        }
    }

    pub fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        if self.num_workers == 0 {
            job();
            self.shared.completed_jobs.0.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut q = self.shared.queue.lock().expect("compute queue poisoned");
        q.push_back(Box::new(job));
        self.shared.cv.notify_one();
    }

    /// Spawns a maintenance/eviction job onto the high-priority lane so it runs ahead of
    /// speculative chunk generation backlogs.
    pub fn spawn_priority(&self, job: impl FnOnce() + Send + 'static) {
        if self.num_workers == 0 {
            job();
            self.shared.completed_jobs.0.fetch_add(1, Ordering::Relaxed);
            return;
        }
        {
            let mut hq = self
                .shared
                .hi_queue
                .lock()
                .expect("compute hi_queue poisoned");
            hq.push_back(Box::new(job));
            self.shared.hi_pending.0.fetch_add(1, Ordering::Release);
        }
        let _g = self.shared.queue.lock().expect("compute queue poisoned");
        self.shared.cv.notify_one();
    }

    /// Enqueues a batch of jobs while acquiring the queue mutex only once.
    pub fn spawn_batch<I>(&self, jobs: I)
    where
        I: IntoIterator,
        I::Item: FnOnce() + Send + 'static,
    {
        if self.num_workers == 0 {
            for job in jobs {
                job();
                self.shared.completed_jobs.0.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        let mut count = 0usize;
        let mut q = self.shared.queue.lock().expect("compute queue poisoned");
        for job in jobs {
            q.push_back(Box::new(job));
            count += 1;
        }
        if count == 1 {
            self.shared.cv.notify_one();
        } else if count > 1 {
            self.shared.cv.notify_all();
        }
    }

    /// Runs a batch of jobs in parallel on the pool (or inline if sequential) and waits for all.
    pub fn scope_batch<I>(&self, jobs: I)
    where
        I: IntoIterator,
        I::Item: FnOnce() + Send + 'static,
    {
        self.scope_batch_inner(jobs, false);
    }

    /// Runs a batch of high-priority maintenance jobs (e.g. parallel chunk unload/compression)
    /// ahead of queued speculative generation work and waits for all to finish.
    pub fn scope_batch_priority<I>(&self, jobs: I)
    where
        I: IntoIterator,
        I::Item: FnOnce() + Send + 'static,
    {
        self.scope_batch_inner(jobs, true);
    }

    fn scope_batch_inner<I>(&self, jobs: I, priority: bool)
    where
        I: IntoIterator,
        I::Item: FnOnce() + Send + 'static,
    {
        if self.num_workers <= 1 || IN_COMPUTE_WORKER.with(std::cell::Cell::get) {
            for job in jobs {
                job();
                self.shared.completed_jobs.0.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        let sync = Arc::new(BatchSync {
            remaining: AtomicUsize::new(1),
            lock: Mutex::new(()),
            cv: Condvar::new(),
        });
        let mut count = 0usize;
        if priority {
            let mut hq = self
                .shared
                .hi_queue
                .lock()
                .expect("compute hi_queue poisoned");
            for job in jobs {
                count += 1;
                sync.remaining.fetch_add(1, Ordering::Relaxed);
                let s = Arc::clone(&sync);
                hq.push_back(Box::new(move || {
                    job();
                    if s.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                        let _g = s.lock.lock().expect("batch lock");
                        s.cv.notify_one();
                    }
                }));
            }
            if count > 0 {
                self.shared.hi_pending.0.fetch_add(count, Ordering::Release);
            }
        } else {
            let mut q = self.shared.queue.lock().expect("compute queue poisoned");
            for job in jobs {
                count += 1;
                sync.remaining.fetch_add(1, Ordering::Relaxed);
                let s = Arc::clone(&sync);
                q.push_back(Box::new(move || {
                    job();
                    if s.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                        let _g = s.lock.lock().expect("batch lock");
                        s.cv.notify_one();
                    }
                }));
            }
            if count == 1 {
                self.shared.cv.notify_one();
            } else if count > 1 {
                self.shared.cv.notify_all();
            }
        }
        if count == 0 {
            return;
        }
        if priority {
            let _q = self.shared.queue.lock().expect("compute queue poisoned");
            if count == 1 {
                self.shared.cv.notify_one();
            } else {
                self.shared.cv.notify_all();
            }
        }
        if sync.remaining.fetch_sub(1, Ordering::AcqRel) > 1 {
            let mut g = sync.lock.lock().expect("batch lock");
            while sync.remaining.load(Ordering::Acquire) > 0 {
                g = sync.cv.wait(g).expect("batch lock");
            }
        }
    }
}

impl Drop for ComputePool {
    fn drop(&mut self) {
        self.shared.shutdown.0.store(true, Ordering::Release);
        {
            let _g = self.shared.queue.lock().expect("compute queue poisoned");
            self.shared.cv.notify_all();
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

struct ActiveGuard<'a>(&'a PoolShared);

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        let prev = self.0.active_workers.0.fetch_sub(1, Ordering::SeqCst);
        if prev == 1 && self.0.idle_waiters.0.load(Ordering::SeqCst) > 0 {
            let q = self.0.queue.lock().expect("compute queue poisoned");
            if q.is_empty() && self.0.hi_pending.0.load(Ordering::SeqCst) == 0 {
                self.0.idle_cv.notify_all();
            }
        }
    }
}

std::thread_local! {
    static IN_COMPUTE_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn worker_loop(shared: &PoolShared) {
    struct WorkerFlagGuard;
    impl Drop for WorkerFlagGuard {
        fn drop(&mut self) {
            IN_COMPUTE_WORKER.with(|flag| flag.set(false));
        }
    }
    IN_COMPUTE_WORKER.with(|flag| flag.set(true));
    let _worker_flag_guard = WorkerFlagGuard;

    loop {
        let job = {
            let mut q = shared.queue.lock().expect("compute queue poisoned");
            loop {
                if shared.hi_pending.0.load(Ordering::Acquire) > 0
                    && let Some(hi) = shared
                        .hi_queue
                        .lock()
                        .expect("compute hi_queue poisoned")
                        .pop_front()
                {
                    shared.hi_pending.0.fetch_sub(1, Ordering::AcqRel);
                    shared.active_workers.0.fetch_add(1, Ordering::AcqRel);
                    break hi;
                }
                if let Some(next) = q.pop_front() {
                    shared.active_workers.0.fetch_add(1, Ordering::AcqRel);
                    break next;
                }
                if shared.shutdown.0.load(Ordering::Acquire) {
                    return;
                }
                q = shared.cv.wait(q).expect("compute queue poisoned");
            }
        };
        let _guard = ActiveGuard(shared);
        job();
        shared.completed_jobs.0.fetch_add(1, Ordering::Relaxed);
    }
}
