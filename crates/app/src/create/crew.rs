//! Slow work on sounds done off the screen's thread: files read, listened to and stretched for the studio that plays
//! live. A build asks for what it lacks and plays without it; what no later build wants any more is never begun.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

type Work<T> = Box<dyn FnOnce() -> T + Send>;

/// One thread at work on things named by a key; it ends with the crew.
pub struct Crew<T> {
    ask: Sender<(String, Work<T>)>,
    done: Receiver<(String, Option<T>)>,
    /// What the last build wanted, read before each piece of work is begun.
    wanted: Arc<Mutex<HashSet<String>>>,
    /// Asked for and not come back, and what the build going on wants.
    asked: HashSet<String>,
    want: HashSet<String>,
}

impl<T> std::fmt::Debug for Crew<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Crew").field("asked", &self.asked).finish_non_exhaustive()
    }
}

impl<T: Send + 'static> Crew<T> {
    /// None where no thread can be had: the work is then done where it is asked for.
    pub fn new(name: &str) -> Option<Self> {
        let (ask, asks) = channel::<(String, Work<T>)>();
        let (tell, done) = channel();
        let wanted: Arc<Mutex<HashSet<String>>> = Arc::default();
        let still = wanted.clone();
        let run = move || {
            for (key, work) in asks {
                let on = still.lock().unwrap_or_else(PoisonError::into_inner).contains(&key);
                if tell.send((key, on.then(work))).is_err() {
                    return;
                }
            }
        };
        std::thread::Builder::new().name(name.into()).spawn(run).ok()?;
        Some(Crew { ask, done, wanted, asked: HashSet::new(), want: HashSet::new() })
    }

    /// Wants `key`, made by `work`, which is asked for once however many builds want it.
    pub fn want(&mut self, key: &str, work: impl FnOnce() -> T + Send + 'static) {
        if self.want.insert(key.to_owned()) && !self.asked.contains(key) {
            self.wanted.lock().unwrap_or_else(PoisonError::into_inner).insert(key.to_owned());
            if self.ask.send((key.to_owned(), Box::new(work))).is_ok() {
                self.asked.insert(key.to_owned());
            }
        }
    }

    /// Whether `key` is on its way, wanting it still when it is.
    pub fn waits(&mut self, key: &str) -> bool {
        self.asked.contains(key) && {
            self.want.insert(key.to_owned());
            true
        }
    }

    /// A build is over: only what it wanted is still worth beginning.
    pub fn settle(&mut self) {
        let want = std::mem::take(&mut self.want);
        *self.wanted.lock().unwrap_or_else(PoisonError::into_inner) = want;
    }

    /// What came back since the last look, and whether something left undone is wanted after all, so that a build
    /// must ask for it again.
    pub fn collect(&mut self) -> (Vec<T>, bool) {
        let (mut out, mut again) = (Vec::new(), false);
        for (key, got) in self.done.try_iter() {
            self.asked.remove(&key);
            again |= got.is_none() && self.wanted.lock().unwrap_or_else(PoisonError::into_inner).contains(&key);
            out.extend(got);
        }
        (out, again)
    }

    pub fn busy(&self) -> bool {
        !self.asked.is_empty()
    }
}

/// Things kept by a key with the build that used each last, so what has gone out of use can be let go.
#[derive(Debug)]
pub struct Kept<K, V>(HashMap<K, (V, u64)>);

impl<K, V> Default for Kept<K, V> {
    fn default() -> Self {
        Kept(HashMap::new())
    }
}

impl<K: Eq + Hash + Clone, V> Kept<K, V> {
    pub fn put(&mut self, k: K, v: V, build: u64) {
        self.0.insert(k, (v, build));
    }

    /// `k`, used by build `build`.
    pub fn get<Q: ?Sized + Eq + Hash>(&mut self, k: &Q, build: u64) -> Option<&V>
    where
        K: std::borrow::Borrow<Q>,
    {
        self.0.get_mut(k).map(|(v, at)| {
            *at = build;
            &*v
        })
    }

    pub fn forget<Q: ?Sized + Eq + Hash>(&mut self, k: &Q)
    where
        K: std::borrow::Borrow<Q>,
    {
        self.0.remove(k);
    }

    /// The first that `is` right, used by build `build`.
    pub fn find(&mut self, build: u64, is: impl Fn(&V) -> bool) -> Option<&V> {
        self.0.values_mut().find(|(v, _)| is(v)).map(|(v, at)| {
            *at = build;
            &*v
        })
    }

    /// Lets go of what build `build` did not use, the longest unused first, until those left are `room` in all by
    /// `size`.
    pub fn tidy(&mut self, build: u64, room: usize, size: impl Fn(&V) -> usize) {
        let mut idle: Vec<(u64, usize, K)> =
            self.0.iter().filter(|(_, (_, at))| *at < build).map(|(k, (v, at))| (*at, size(v), k.clone())).collect();
        let mut all: usize = idle.iter().map(|x| x.1).sum();
        if all <= room {
            return;
        }
        idle.sort_by_key(|x| x.0);
        for (_, n, k) in idle {
            if all <= room {
                return;
            }
            self.0.remove(&k);
            all -= n;
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    #[test]
    fn work_nobody_wants_any_more_is_never_begun() {
        let mut c: Crew<u32> = Crew::new("test-crew").unwrap();
        let (go, wait) = sync_channel::<()>(0);
        let (begin, begun) = sync_channel::<()>(0);
        c.want("first", move || {
            begin.send(()).unwrap();
            wait.recv().unwrap();
            1
        });
        begun.recv().unwrap();
        // A knob turned through four places while the first is at work.
        for k in 2..=5u32 {
            c.want(&k.to_string(), move || k);
            c.settle();
        }
        c.want("5", || unreachable!("asked for once"));
        c.settle();
        go.send(()).unwrap();
        let mut got = Vec::new();
        while c.busy() {
            got.extend(c.collect().0);
            std::thread::yield_now();
        }
        assert_eq!(got, [1, 5], "the one begun, and the last");
    }

    #[test]
    fn what_is_out_of_use_goes_the_oldest_first() {
        let mut k: Kept<&str, usize> = Kept::default();
        for (n, name) in ["a", "b", "c"].into_iter().enumerate() {
            k.put(name, 10, n as u64);
        }
        assert!(k.get("a", 5).is_some());
        k.tidy(5, 10, |v| *v);
        assert_eq!((k.len(), k.get("b", 6).is_some(), k.get("c", 6).is_some()), (2, false, true));
    }
}
