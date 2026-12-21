//! One bounded set of worker threads for the app's short asks of the net: searches, suggestions, related
//! songs and pictures. A burst waits its turn instead of starting a thread per ask.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

type Job = Box<dyn FnOnce() + Send + 'static>;

/// How many asks run at once.
const WORKERS: usize = 4;
/// How many asks may wait; past that a new ask is refused and said so.
const BOUND: usize = 64;

struct Queue {
    jobs: VecDeque<(&'static str, Job)>,
    bound: usize,
}

pub struct Pool {
    queue: Arc<(Mutex<Queue>, Condvar)>,
}

impl Pool {
    pub fn new(workers: usize, bound: usize) -> Self {
        let queue = Arc::new((Mutex::new(Queue { jobs: VecDeque::new(), bound }), Condvar::new()));
        for n in 0..workers {
            let queue = queue.clone();
            let work = move || work(&queue);
            if let Err(e) = std::thread::Builder::new().name(format!("asks {n}")).spawn(work) {
                crate::log::note(&format!("asks: a worker could not be started: {e}"));
            }
        }
        Self { queue }
    }

    /// Queues `job`, of `kind` for the log; false, with a log line, when too many wait already.
    pub fn run(&self, kind: &'static str, job: impl FnOnce() + Send + 'static) -> bool {
        let (lock, cv) = &*self.queue;
        let Ok(mut q) = lock.lock() else { return false };
        if q.jobs.len() >= q.bound {
            drop(q);
            crate::log::note(&format!("asks: {BOUND} asks wait already, so a {kind} ask was refused"));
            return false;
        }
        // A search or other ask the user waits on goes ahead of the pictures queued before it.
        let at = if kind == "picture" {
            q.jobs.len()
        } else {
            q.jobs.iter().position(|j| j.0 == "picture").unwrap_or(q.jobs.len())
        };
        q.jobs.insert(at, (kind, Box::new(job)));
        cv.notify_one();
        true
    }

    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.queue.0.lock().map_or(0, |q| q.jobs.len())
    }
}

fn work(queue: &(Mutex<Queue>, Condvar)) {
    let (lock, cv) = queue;
    loop {
        let (kind, job) = {
            let Ok(mut q) = lock.lock() else { return };
            loop {
                if let Some(j) = q.jobs.pop_front() {
                    break j;
                }
                let Ok(woken) = cv.wait(q) else { return };
                q = woken;
            }
        };
        // A job that panics must not take its worker with it.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
            crate::log::note(&format!("asks: a {kind} ask failed with a panic; its worker goes on"));
        }
    }
}

/// Runs `job` on the app's one pool of asks; false when refused.
pub fn run(kind: &'static str, job: impl FnOnce() + Send + 'static) -> bool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new(WORKERS, BOUND)).run(kind, job)
}

/// How many of a search's asks run at once: every source of one search together, and the artists and albums.
pub const SEARCHERS: usize = crate::listen::online::SOURCES.len() + 2;

/// Runs one of a search's asks on threads of their own: on the shared four, the ten sources of one search went in
/// three rounds, each as slow as its slowest, behind the pictures and the asks of the words typed before.
pub fn search(kind: &'static str, job: impl FnOnce() + Send + 'static) -> bool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool::new(SEARCHERS, BOUND)).run(kind, job)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_burst_is_held_to_the_bound_and_every_ask_taken_is_done() {
        let pool = Pool::new(2, 8);
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (tx, rx) = channel();
        let mut taken = 0;
        for i in 0..100 {
            let (gate, tx) = (gate.clone(), tx.clone());
            let job = move || {
                let (open, cv) = &*gate;
                let mut o = open.lock().unwrap();
                while !*o {
                    o = cv.wait(o).unwrap();
                }
                drop(o);
                tx.send(i).unwrap();
            };
            taken += usize::from(pool.run("test", job));
            assert!(pool.waiting() <= 8);
        }
        assert!((8..=10).contains(&taken), "two run and eight wait, {taken} were taken");
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        let done: Vec<i32> = (0..taken).map(|_| rx.recv().unwrap()).collect();
        assert_eq!(done.len(), taken, "nothing taken is lost");
    }

    #[test]
    fn a_job_that_panics_leaves_its_worker_working() {
        let pool = Pool::new(1, 4);
        let (tx, rx) = channel();
        assert!(pool.run("test", || panic!("a test panic")));
        assert!(pool.run("test", move || tx.send(7).unwrap()));
        assert_eq!(rx.recv().unwrap(), 7);
    }

    #[test]
    fn a_search_goes_ahead_of_pictures_waiting() {
        let pool = Pool::new(1, 64);
        let (hold, held) = channel::<()>();
        let (tx, rx) = channel();
        assert!(pool.run("picture", move || held.recv().unwrap()));
        for i in 0..30 {
            let tx = tx.clone();
            assert!(pool.run("picture", move || tx.send(i).unwrap()));
        }
        assert!(pool.run("search", move || tx.send(99).unwrap()));
        hold.send(()).unwrap();
        assert_eq!(rx.recv().unwrap(), 99, "the search is answered before the pictures");
        assert_eq!(rx.recv().unwrap(), 0, "the pictures keep their order");
    }
}
