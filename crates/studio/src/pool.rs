//! Runs a graph's tasks on several cores, each as soon as the ones it waits for are done. The audio thread works
//! too and never locks or allocates: tasks are handed out through atomics, and helpers with nothing to do sleep.
//!
//! Every run has a number that is part of each queued task and of the queue's ends, so a helper held up since an
//! earlier run can neither take a task of this one by mistake nor keep this one waiting.

use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

/// How long a helper looks for more before it sleeps: a buffer's next block comes at once, the next buffer later.
const LINGER: Duration = Duration::from_micros(30);
/// The longest a helper runs without giving up its core for a moment: systems end a real-time thread that never does.
const STINT: Duration = Duration::from_millis(20);
/// Looks between two readings of the clock.
const LOOKS: u32 = 64;

/// Which tasks wait for which.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// The tasks that wait for each one.
    after: Vec<Vec<u32>>,
    /// How many each one waits for, and how many of them are left in this run.
    needs: Vec<u32>,
    left: Vec<AtomicU32>,
    /// Those that wait for nothing.
    first: Vec<u32>,
    /// All of them, each after what it waits for.
    order: Vec<u32>,
}

impl Plan {
    /// `tasks` tasks where `(a, b)` in `edges` means b waits for a. The edges must not loop.
    pub(crate) fn new(tasks: usize, edges: &[(usize, usize)]) -> Self {
        let mut after = vec![Vec::new(); tasks];
        let mut needs = vec![0u32; tasks];
        for &(a, b) in edges {
            after[a].push(b as u32);
            needs[b] += 1;
        }
        let first: Vec<u32> = (0..tasks as u32).filter(|&t| needs[t as usize] == 0).collect();
        let mut order = first.clone();
        let mut left = needs.clone();
        let mut i = 0;
        while i < order.len() {
            for &t in &after[order[i] as usize] {
                left[t as usize] -= 1;
                if left[t as usize] == 0 {
                    order.push(t);
                }
            }
            i += 1;
        }
        debug_assert_eq!(order.len(), tasks, "the edges loop");
        Self { after, left: needs.iter().map(|_| AtomicU32::new(0)).collect(), needs, first, order }
    }

    pub(crate) fn len(&self) -> usize {
        self.order.len()
    }

    /// Every task in an order that suits one thread.
    pub(crate) fn order(&self) -> impl Iterator<Item = usize> + '_ {
        self.order.iter().map(|&t| t as usize)
    }

    /// Starts the longest of the free tasks first.
    pub(crate) fn longest_first(&mut self, cost: impl Fn(usize) -> u32) {
        self.first.sort_unstable_by_key(|&t| std::cmp::Reverse(cost(t as usize)));
    }
}

/// What a run does, on the stack of the thread that asked for it.
struct Job<'a> {
    plan: &'a Plan,
    task: &'a (dyn Fn(usize) + Sync),
}

/// Held while a task runs. One that panics can neither be waited for nor left behind with others still on its
/// job, so it ends the program, as every panic does in a release.
struct Whole;

impl Drop for Whole {
    fn drop(&mut self) {
        if std::thread::panicking() {
            std::process::abort();
        }
    }
}

struct Shared {
    /// Tasks ready to run, as `run << 32 | task`.
    ready: Box<[AtomicU64]>,
    /// The next to take and the next free place in `ready`, as `run << 32 | place`.
    head: AtomicU64,
    tail: AtomicU64,
    done: AtomicUsize,
    job: AtomicPtr<Job<'static>>,
    asleep: Box<[AtomicBool]>,
    sleepers: AtomicUsize,
    threads: OnceLock<Box<[Thread]>>,
    quit: AtomicBool,
}

/// The helpers' threads, joined when dropped: kept off the audio thread.
#[derive(Debug)]
pub(crate) struct Helpers {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

/// The audio thread's end.
#[derive(Debug)]
pub(crate) struct Pool {
    shared: Arc<Shared>,
    helpers: usize,
    run: u32,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared").field("helpers", &self.asleep.len()).finish_non_exhaustive()
    }
}

/// `helpers` threads beside the caller's, for plans of up to `most` tasks. Each calls `start` once, for its priority.
pub(crate) fn pool(helpers: usize, most: usize, start: Option<fn()>) -> (Pool, Helpers) {
    let shared = Arc::new(Shared {
        ready: (0..most).map(|_| AtomicU64::new(0)).collect(),
        head: AtomicU64::new(0),
        tail: AtomicU64::new(0),
        done: AtomicUsize::new(0),
        job: AtomicPtr::new(ptr::null_mut()),
        asleep: (0..helpers).map(|_| AtomicBool::new(false)).collect(),
        sleepers: AtomicUsize::new(0),
        threads: OnceLock::new(),
        quit: AtomicBool::new(false),
    });
    let spawn = |me: usize| {
        let shared = shared.clone();
        let body = move || {
            if let Some(start) = start {
                start();
            }
            let _quiet = crate::dsp::NoDenormals::on();
            shared.help(me);
        };
        std::thread::Builder::new().name(format!("studio {me}")).spawn(body).ok()
    };
    let threads: Vec<JoinHandle<()>> = (0..helpers).map_while(spawn).collect();
    let _ = shared.threads.set(threads.iter().map(|t| t.thread().clone()).collect());
    let pool = Pool { shared: shared.clone(), helpers: threads.len(), run: 0 };
    (pool, Helpers { shared, threads })
}

impl Drop for Helpers {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

fn split(v: u64) -> (u32, usize) {
    ((v >> 32) as u32, v as u32 as usize)
}

fn joined(run: u32, low: u32) -> u64 {
    u64::from(run) << 32 | u64::from(low)
}

impl Shared {
    /// Takes the next ready task, if there is one.
    fn take(&self) -> Option<usize> {
        let mut head = self.head.load(Ordering::SeqCst);
        loop {
            let (run, at) = split(head);
            let (of, task) = split(self.ready.get(at)?.load(Ordering::Acquire));
            // The place still holds an earlier run's task: this run has put nothing there yet.
            if of != run || run == 0 {
                return None;
            }
            match self.head.compare_exchange_weak(head, head + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return Some(task),
                Err(now) => head = now,
            }
        }
    }

    /// Wakes one helper, if any sleeps.
    fn wake(&self) {
        if self.sleepers.load(Ordering::SeqCst) == 0 {
            return;
        }
        for (asleep, t) in self.asleep.iter().zip(self.threads.get().into_iter().flatten()) {
            if asleep.swap(false, Ordering::SeqCst) {
                t.unpark();
                return;
            }
        }
    }

    fn waiting(&self) -> bool {
        let (run, at) = split(self.head.load(Ordering::SeqCst));
        run != 0 && self.ready.get(at).is_some_and(|t| split(t.load(Ordering::SeqCst)).0 == run)
    }

    /// Runs `task`, then what only waited for it, one after the other; more than one of those go to the queue.
    /// The job must be the one `task` was taken from.
    #[allow(unsafe_code, reason = "reads the job from the stack of the thread that waits for this task")]
    fn work(&self, mut task: usize) {
        let _whole = Whole;
        let job = self.job.load(Ordering::Acquire);
        loop {
            let mut next = None;
            {
                // SAFETY: `Pool::run` keeps the job alive until `done` counts every task, this one included, and
                // it is counted only after this borrow ends.
                let job = unsafe { &*job };
                (job.task)(task);
                for &t in &job.plan.after[task] {
                    if job.plan.left[t as usize].fetch_sub(1, Ordering::AcqRel) != 1 {
                        continue;
                    }
                    if next.is_none() {
                        next = Some(t as usize);
                        continue;
                    }
                    let (run, at) = split(self.tail.fetch_add(1, Ordering::AcqRel));
                    self.ready[at].store(joined(run, t), Ordering::SeqCst);
                    self.wake();
                }
            }
            self.done.fetch_add(1, Ordering::Release);
            match next {
                Some(t) => task = t,
                None => return,
            }
        }
    }

    fn help(&self, me: usize) {
        let mut since: Option<Instant> = None;
        let mut rested = Instant::now();
        let mut looks = 0u32;
        while !self.quit.load(Ordering::Relaxed) {
            if let Some(task) = self.take() {
                self.work(task);
                since = None;
                looks = 0;
                if rested.elapsed() > STINT {
                    std::thread::sleep(Duration::from_micros(1));
                    rested = Instant::now();
                }
                continue;
            }
            looks += 1;
            if !looks.is_multiple_of(LOOKS) {
                std::hint::spin_loop();
                continue;
            }
            let now = Instant::now();
            if now - *since.get_or_insert(now) < LINGER {
                continue;
            }
            self.asleep[me].store(true, Ordering::SeqCst);
            self.sleepers.fetch_add(1, Ordering::SeqCst);
            // Looked at once more after saying so: a task queued since then finds us asleep and wakes us.
            while self.asleep[me].load(Ordering::SeqCst) && !self.waiting() && !self.quit.load(Ordering::SeqCst) {
                std::thread::park();
            }
            self.asleep[me].store(false, Ordering::SeqCst);
            self.sleepers.fetch_sub(1, Ordering::SeqCst);
            since = None;
            rested = Instant::now();
        }
    }
}

impl Pool {
    pub(crate) fn helpers(&self) -> usize {
        self.helpers
    }

    /// The most tasks a plan may have.
    pub(crate) fn most(&self) -> usize {
        self.shared.ready.len()
    }

    /// Runs every task of `plan` once, on this thread and the helpers', each after the ones it waits for; returns
    /// when all are done.
    pub(crate) fn run(&mut self, plan: &Plan, task: &(dyn Fn(usize) + Sync)) {
        let total = plan.len();
        if self.helpers == 0 || total > self.most() || total < 2 || self.shared.quit.load(Ordering::Relaxed) {
            plan.order().for_each(task);
            return;
        }
        let s = &*self.shared;
        for (left, needs) in plan.left.iter().zip(&plan.needs) {
            left.store(*needs, Ordering::Relaxed);
        }
        self.run = self.run.wrapping_add(1).max(1);
        let job = Job { plan, task };
        s.job.store(ptr::from_ref(&job).cast_mut().cast(), Ordering::Release);
        s.done.store(0, Ordering::Relaxed);
        s.tail.store(joined(self.run, plan.first.len() as u32), Ordering::Release);
        for (place, &t) in s.ready.iter().zip(&plan.first) {
            place.store(joined(self.run, t), Ordering::Release);
        }
        // From here on helpers can take them.
        s.head.store(joined(self.run, 0), Ordering::SeqCst);
        for _ in 1..plan.first.len().min(self.helpers + 1) {
            s.wake();
        }
        let mut idle = 0u32;
        while s.done.load(Ordering::Acquire) < total {
            if let Some(t) = s.take() {
                s.work(t);
                idle = 0;
                continue;
            }
            idle += 1;
            // Helpers are on the last tasks. Should the system have put one aside, ours may be the core it needs.
            if !idle.is_multiple_of(4096) {
                std::hint::spin_loop();
            } else if idle < 16 * 4096 {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_micros(20));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    /// Layers of tasks where each waits for some of the layer before.
    fn layered(layers: usize, wide: usize) -> (usize, Vec<(usize, usize)>) {
        let mut edges = Vec::new();
        for l in 1..layers {
            for i in 0..wide {
                for j in 0..=i % 3 {
                    edges.push(((l - 1) * wide + (i + j) % wide, l * wide + i));
                }
            }
        }
        (layers * wide, edges)
    }

    fn check(helpers: usize, runs: usize) {
        let (n, edges) = layered(5, 7);
        let plan = Plan::new(n, &edges);
        let (mut pool, threads) = pool(helpers, 64, None);
        let stamps: Vec<AtomicUsize> = (0..n).map(|_| AtomicUsize::new(0)).collect();
        let clock = AtomicUsize::new(1);
        for r in 0..runs {
            stamps.iter().for_each(|s| s.store(0, Ordering::Relaxed));
            assert_no_alloc(|| {
                pool.run(&plan, &|t| {
                    let was = stamps[t].swap(clock.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
                    assert_eq!(was, 0, "task {t} ran twice in run {r}");
                });
            });
            let at = |t: usize| stamps[t].load(Ordering::Relaxed);
            assert!((0..n).all(|t| at(t) > 0), "every task ran in run {r}");
            assert!(edges.iter().all(|&(a, b)| at(a) < at(b)), "each after what it waits for");
            if r % 16 == 0 {
                // Long enough for the helpers to fall asleep.
                std::thread::sleep(Duration::from_micros(200));
            }
        }
        drop(threads);
        // With its helpers gone, the pool goes on alone.
        pool.run(&plan, &|t| stamps[t].store(0, Ordering::Relaxed));
        assert!(stamps.iter().all(|s| s.load(Ordering::Relaxed) == 0));
    }

    #[test]
    fn tasks_run_once_and_in_order_on_one_thread_or_several() {
        let runs = if cfg!(miri) { 12 } else { 3000 };
        for helpers in [0, 1, 3] {
            check(helpers, runs);
        }
    }

    #[test]
    fn the_longest_free_task_starts_first() {
        let mut p = Plan::new(4, &[(0, 3), (1, 3)]);
        p.longest_first(|t| [1, 5, 3, 9][t]);
        assert_eq!(p.first, [1, 2, 0]);
        assert_eq!(p.order().last(), Some(3));
    }
}
