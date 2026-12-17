//! A download still under way, told to whoever wants to read its front while the rest comes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

const RUNNING: u8 = 0;
const DONE: u8 = 1;
const FAILED: u8 = 2;

/// A file being downloaded in pieces, several at once: how much of its front is in, unbroken.
#[derive(Debug)]
pub struct Growing {
    /// Where the bytes go while they come; moved to `to` once all are in.
    pub part: PathBuf,
    pub to: PathBuf,
    /// The whole file's length, as the server said.
    pub total: u64,
    /// When the download began, for the time to sound.
    pub began: Instant,
    piece: u64,
    /// Bytes in so far of each piece, each from its start.
    filled: Box<[AtomicU64]>,
    ended: AtomicU8,
}

impl Growing {
    pub fn new(part: PathBuf, to: PathBuf, total: u64, piece: u64) -> Self {
        let pieces = total.div_ceil(piece.max(1)) as usize;
        let filled = (0..pieces).map(|_| AtomicU64::new(0)).collect();
        Self { part, to, total, began: Instant::now(), piece: piece.max(1), filled, ended: AtomicU8::new(RUNNING) }
    }

    /// Says `n` more bytes of piece `i` are written, in order from where it was.
    pub fn wrote(&self, i: u64, n: u64) {
        if let Some(f) = self.filled.get(i as usize) {
            f.fetch_add(n, Ordering::Release);
        }
    }

    /// Bytes from the start of the file that are all in.
    pub fn ready(&self) -> u64 {
        if self.ended.load(Ordering::Acquire) == DONE {
            return self.total;
        }
        let mut at = 0;
        for (i, f) in self.filled.iter().enumerate() {
            let len = self.piece.min(self.total - i as u64 * self.piece);
            let got = f.load(Ordering::Acquire).min(len);
            at += got;
            if got < len {
                break;
            }
        }
        at
    }

    /// Where the bytes in from `at` on, unbroken, end: `at` itself when the byte there has not come.
    pub fn ready_from(&self, at: u64) -> u64 {
        if self.ended.load(Ordering::Acquire) == DONE || at >= self.total {
            return self.total.max(at);
        }
        let mut i = (at / self.piece) as usize;
        let mut end = at;
        while let Some(f) = self.filled.get(i) {
            let start = i as u64 * self.piece;
            let len = self.piece.min(self.total - start);
            let got = f.load(Ordering::Acquire).min(len);
            if start + got <= end {
                break;
            }
            end = start + got;
            if got < len {
                break;
            }
            i += 1;
        }
        end
    }

    pub fn finished(&self, ok: bool) {
        self.ended.store(if ok { DONE } else { FAILED }, Ordering::Release);
    }

    /// Whether the download failed: what is not in will not come.
    pub fn failed(&self) -> bool {
        self.ended.load(Ordering::Acquire) == FAILED
    }

    pub fn done(&self) -> bool {
        self.ended.load(Ordering::Acquire) == DONE
    }
}

static UNDER_WAY: Mutex<Vec<Arc<Growing>>> = Mutex::new(Vec::new());

/// Says a download is under way until the guard goes.
pub(crate) fn start(g: Arc<Growing>) -> Guard {
    let mut all = UNDER_WAY.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|o| o.to != g.to);
    all.push(g.clone());
    Guard(g)
}

pub(crate) struct Guard(pub Arc<Growing>);

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.0.done() {
            self.0.finished(false);
        }
        UNDER_WAY.lock().unwrap_or_else(PoisonError::into_inner).retain(|o| !Arc::ptr_eq(o, &self.0));
    }
}

/// The download under way to `to`, if there is one.
pub fn to(to: &Path) -> Option<Arc<Growing>> {
    UNDER_WAY.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|g| g.to == to).cloned()
}

/// The download under way to a file in `dir` named `stem` with any extension.
pub fn named(dir: &Path, stem: &str) -> Option<Arc<Growing>> {
    UNDER_WAY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|g| g.to.parent() == Some(dir) && g.to.file_stem().is_some_and(|s| s == stem))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_counts_only_unbroken_pieces() {
        let g = Growing::new("a.part".into(), "a".into(), 25, 10);
        g.wrote(1, 10);
        assert_eq!(g.ready(), 0);
        assert_eq!(g.ready_from(12), 20);
        g.wrote(0, 4);
        assert_eq!(g.ready(), 4);
        g.wrote(0, 6);
        assert_eq!(g.ready(), 20);
        assert_eq!(g.ready_from(3), 20);
        assert_eq!(g.ready_from(22), 22);
        g.wrote(2, 3);
        assert_eq!(g.ready_from(21), 23);
        g.wrote(2, 2);
        assert_eq!(g.ready(), 25);
        let g = Arc::new(Growing::new("b.part".into(), "d/b.webm".into(), 5, 10));
        {
            let _on = start(g.clone());
            assert!(named(Path::new("d"), "b").is_some());
        }
        assert!(to(Path::new("d/b.webm")).is_none());
        assert!(g.failed());
    }
}
