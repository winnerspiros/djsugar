//! Work under way by key, so a second ask for the same thing waits for the first and takes what it left
//! instead of asking the site again.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The keys under way, and a wake for those waiting on them.
#[derive(Debug)]
pub struct Flights {
    on: Mutex<Vec<String>>,
    done: Condvar,
}

impl Flights {
    pub const fn new() -> Self {
        Self { on: Mutex::new(Vec::new()), done: Condvar::new() }
    }

    /// Whether `key` is under way.
    pub fn under_way(&self, key: &str) -> bool {
        self.on.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|k| k == key)
    }

    /// Marks `key` under way until the guard goes; none if it is under way already.
    pub fn start(&self, key: &str) -> Option<Flight<'_>> {
        let mut on = self.on.lock().unwrap_or_else(PoisonError::into_inner);
        if on.iter().any(|k| k == key) {
            return None;
        }
        on.push(key.to_owned());
        Some(Flight { flights: self, key: key.to_owned() })
    }

    /// Waits up to `most` for `key` to be done, then marks it under way. The guard comes either way: after the
    /// wait the work is done again by whoever waited, from what the first left. Whether it was waited for.
    pub fn join(&self, key: &str, most: Duration) -> (Flight<'_>, bool) {
        let until = Instant::now() + most;
        let mut on = self.on.lock().unwrap_or_else(PoisonError::into_inner);
        let mut waited = false;
        while on.iter().any(|k| k == key) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            waited = true;
            on = self.done.wait_timeout(on, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        on.push(key.to_owned());
        (Flight { flights: self, key: key.to_owned() }, waited)
    }
}

impl Default for Flights {
    fn default() -> Self {
        Self::new()
    }
}

/// A key under way; done when dropped.
#[derive(Debug)]
pub struct Flight<'a> {
    flights: &'a Flights,
    key: String,
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        let mut on = self.flights.on.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = on.iter().position(|k| *k == self.key) {
            on.remove(i);
        }
        drop(on);
        self.flights.done.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_second_ask_waits_for_the_first() {
        static F: Flights = Flights::new();
        let asked = Arc::new(AtomicUsize::new(0));
        let first = F.start("song").expect("free");
        assert!(F.start("song").is_none(), "under way already");
        assert!(F.under_way("song"));
        let a = asked.clone();
        let second = std::thread::spawn(move || {
            let _f = F.join("song", Duration::from_secs(5));
            a.load(Ordering::SeqCst)
        });
        std::thread::sleep(Duration::from_millis(50));
        asked.store(1, Ordering::SeqCst);
        drop(first);
        assert_eq!(second.join().unwrap(), 1, "it went on only once the first was done");
        assert!(!F.under_way("song"));
    }

    #[test]
    fn the_wait_is_bounded() {
        static F: Flights = Flights::new();
        let _first = F.start("slow").expect("free");
        let began = Instant::now();
        let (_f, waited) = F.join("slow", Duration::from_millis(30));
        assert!(waited);
        assert!(began.elapsed() < Duration::from_secs(2));
        let (_g, waited) = F.join("other", Duration::from_secs(5));
        assert!(!waited, "another key goes at once");
    }
}
