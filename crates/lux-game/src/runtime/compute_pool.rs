//! CPU worker pool (`ComputePool`) for off-tick parallel work across all CPU cores:
//! chunk generation, wire serialization, zlib-rs precompression, and async pack prep.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

type Job = Box<dyn FnOnce() + Send + 'static>;

struct PoolShared {
    queue: Mutex<VecDeque<Job>>,
    cv: Condvar,
    idle_cv: Condvar,
    shutdown: AtomicBool,
    completed_jobs: AtomicU64,
    active_workers: AtomicUsize,
    idle_waiters: AtomicUsize,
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
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            idle_cv: Condvar::new(),
            shutdown: AtomicBool::new(false),
            completed_jobs: AtomicU64::new(0),
            active_workers: AtomicUsize::new(0),
            idle_waiters: AtomicUsize::new(0),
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
        (cpus / 2).clamp(2, 16)
    }

    pub fn worker_count(&self) -> usize {
        self.num_workers
    }

    pub fn completed_jobs(&self) -> u64 {
        self.shared.completed_jobs.load(Ordering::Relaxed)
    }

    pub fn active_workers(&self) -> usize {
        self.shared.active_workers.load(Ordering::Relaxed)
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
            self.shared.idle_waiters.fetch_add(1, Ordering::SeqCst);
            WaiterGuard(&self.shared.idle_waiters)
        };
        let mut q = self.shared.queue.lock().expect("compute queue poisoned");
        while !q.is_empty() || self.shared.active_workers.load(Ordering::SeqCst) > 0 {
            q = self.shared.idle_cv.wait(q).expect("compute queue poisoned");
        }
    }

    pub fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        if self.num_workers == 0 {
            job();
            self.shared.completed_jobs.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut q = self.shared.queue.lock().expect("compute queue poisoned");
        q.push_back(Box::new(job));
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
                self.shared.completed_jobs.fetch_add(1, Ordering::Relaxed);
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
        if self.num_workers == 0 {
            for job in jobs {
                job();
                self.shared.completed_jobs.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        let done_pair = Arc::new((Mutex::new(0usize), Condvar::new()));
        let mut count = 0usize;
        {
            let mut q = self.shared.queue.lock().expect("compute queue poisoned");
            for job in jobs {
                count += 1;
                let dp = Arc::clone(&done_pair);
                q.push_back(Box::new(move || {
                    job();
                    let (lk, cv) = &*dp;
                    let mut done = lk.lock().expect("batch lock");
                    *done += 1;
                    cv.notify_one();
                }));
            }
            self.shared.cv.notify_all();
        }
        if count == 0 {
            return;
        }
        let (lk, cv) = &*done_pair;
        let mut done = lk.lock().expect("batch lock");
        while *done < count {
            done = cv.wait(done).expect("batch lock");
        }
    }
}

impl Drop for ComputePool {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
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
        let prev = self.0.active_workers.fetch_sub(1, Ordering::SeqCst);
        if prev == 1 && self.0.idle_waiters.load(Ordering::SeqCst) > 0 {
            let q = self.0.queue.lock().expect("compute queue poisoned");
            if q.is_empty() {
                self.0.idle_cv.notify_all();
            }
        }
    }
}

fn worker_loop(shared: &PoolShared) {
    loop {
        let job = {
            let mut q = shared.queue.lock().expect("compute queue poisoned");
            while q.is_empty() {
                if shared.shutdown.load(Ordering::Acquire) {
                    return;
                }
                q = shared.cv.wait(q).expect("compute queue poisoned");
            }
            let next = q.pop_front();
            if next.is_some() {
                shared.active_workers.fetch_add(1, Ordering::AcqRel);
            }
            next
        };
        if let Some(job) = job {
            let _guard = ActiveGuard(shared);
            job();
            shared.completed_jobs.fetch_add(1, Ordering::Relaxed);
        }
    }
}
