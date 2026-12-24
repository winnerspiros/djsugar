//! A download still under way, told to whoever wants to read its front while the rest comes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

const RUNNING: u8 = 0;
const DONE: u8 = 1;
/// This try stopped short: whether another follows is the song's to say.
const DROPPED: u8 = 2;
/// The length of a file whose length is not known until it is all in, such as a stream of pieces joined: its
/// reader takes the end of what came for the end of the file once the download is done.
pub const UNKNOWN: u64 = u64::MAX;
/// No piece wished for.
const NO_WISH: u64 = u64::MAX;

/// How a file being read while it comes stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// More of it is coming.
    Coming,
    /// This download was abandoned and another try for the song is under way: what is in stays, wait.
    Retrying,
    /// The whole song is in, at this path: this file's, or the one another try brought.
    Whole(PathBuf),
    /// The song cannot be fetched.
    Lost,
}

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
    /// Whether its front was got ahead of the tap.
    ahead: std::sync::atomic::AtomicBool,
    /// The piece a reader that jumped past what is in waits on, asked before the rest; [`NO_WISH`] for none.
    wish: AtomicU64,
    /// Whether each piece is taken by one of the download's threads.
    claimed: Box<[std::sync::atomic::AtomicBool]>,
    /// The fetch of the whole song this download is one try of, when someone said it began.
    song: Option<Arc<Song>>,
}

impl Growing {
    pub fn new(part: PathBuf, to: PathBuf, total: u64, piece: u64) -> Self {
        let pieces = total.div_ceil(piece.max(1)) as usize;
        let filled = (0..pieces).map(|_| AtomicU64::new(0)).collect();
        let claimed = (0..pieces).map(|_| std::sync::atomic::AtomicBool::new(false)).collect();
        // A song asked for by one name may be fetched under another, as a Deezer track is by its YouTube video:
        // the fetch on this thread is the one the try belongs to.
        let song = song(&to).or_else(|| FETCHING.with(|f| f.borrow().clone()));
        let (piece, ended) = (piece.max(1), AtomicU8::new(RUNNING));
        let ahead = std::sync::atomic::AtomicBool::new(false);
        let wish = AtomicU64::new(NO_WISH);
        Self { part, to, total, began: Instant::now(), piece, filled, ended, ahead, wish, claimed, song }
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

    /// Says a reader waits on the byte at `at`, past what is in, as after a seek: its piece is asked next, before
    /// those in order, unless a thread has it already.
    pub fn wish(&self, at: u64) {
        let i = at / self.piece;
        if self.claimed.get(i as usize).is_some_and(|c| !c.load(Ordering::Acquire)) {
            self.wish.store(i, Ordering::Release);
        }
    }

    /// The piece wished for, for a download's thread to take, the wish moving on to the piece after it; none once
    /// it runs into a piece taken already, the order going on from there.
    pub fn wished(&self) -> Option<u64> {
        loop {
            let w = self.wish.load(Ordering::Acquire);
            if w == NO_WISH {
                return None;
            }
            let free = self.claimed.get(w as usize).is_some_and(|c| !c.load(Ordering::Acquire));
            let then = if free { w + 1 } else { NO_WISH };
            if self.wish.compare_exchange(w, then, Ordering::AcqRel, Ordering::Acquire).is_ok() && free {
                return Some(w);
            }
            if !free {
                return None;
            }
        }
    }

    /// Takes piece `i` for the thread asking: false when another has it already.
    pub fn claim(&self, i: u64) -> bool {
        self.claimed.get(i as usize).is_some_and(|c| !c.swap(true, Ordering::AcqRel))
    }

    pub fn finished(&self, ok: bool) {
        self.ended.store(if ok { DONE } else { DROPPED }, Ordering::Release);
    }

    /// Whether more of this file or of the song may still come: a reader waits while it is so.
    pub fn awaited(&self) -> bool {
        matches!(self.outcome(), Outcome::Coming | Outcome::Retrying)
    }

    /// Whether this download is one try of a song whose fetch says itself how it ended, and why it failed.
    pub fn followed(&self) -> bool {
        self.song.is_some()
    }

    /// A download that stopped short is the song's end only when no other try follows.
    pub fn outcome(&self) -> Outcome {
        match self.ended.load(Ordering::Acquire) {
            RUNNING => Outcome::Coming,
            DONE => Outcome::Whole(self.to.clone()),
            _ => match self.song.as_ref().map(|s| s.outcome()) {
                Some(Outcome::Coming) => Outcome::Retrying,
                other => other.unwrap_or(Outcome::Lost),
            },
        }
    }

    /// Says its front was got ahead of the tap.
    pub fn front_ahead(&self) {
        self.ahead.store(true, Ordering::Release);
    }

    /// How its start was had, for the time to sound: its front ahead, its link kept, its match remembered, or
    /// asked for afresh.
    pub fn how(&self) -> &'static str {
        let stem = self.to.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if self.ahead.load(Ordering::Acquire) {
            "prefetched"
        } else if crate::youtube::kept_link_taken(stem) {
            "link cached"
        } else if crate::youtube::match_known(stem) {
            "match cached"
        } else {
            "cold"
        }
    }

    pub fn done(&self) -> bool {
        self.ended.load(Ordering::Acquire) == DONE
    }
}

/// One song being fetched, by whatever route each try takes, named by its folder and file stem.
#[derive(Debug)]
pub struct Song {
    dir: PathBuf,
    stem: String,
    end: Mutex<Option<Option<PathBuf>>>,
}

impl Song {
    pub fn outcome(&self) -> Outcome {
        match &*self.end.lock().unwrap_or_else(PoisonError::into_inner) {
            None => Outcome::Coming,
            Some(Some(p)) => Outcome::Whole(p.clone()),
            Some(None) => Outcome::Lost,
        }
    }

    /// Says how the fetch ended: the whole file, or none.
    pub fn ended(&self, whole: Option<PathBuf>) {
        self.end.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(whole);
    }
}

static SONGS: Mutex<Vec<Arc<Song>>> = Mutex::new(Vec::new());

thread_local! {
    /// The song this thread is fetching, for the tries it makes under a name of their own.
    static FETCHING: std::cell::RefCell<Option<Arc<Song>>> = const { std::cell::RefCell::new(None) };
}

/// Says the song `stem` in `dir` is being fetched until the guard goes; one never said to have ended is lost.
pub fn fetching(dir: &Path, stem: &str) -> SongGuard {
    let s = Arc::new(Song { dir: dir.to_owned(), stem: stem.to_owned(), end: Mutex::new(None) });
    let mut all = SONGS.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|o| o.dir != s.dir || o.stem != s.stem);
    all.push(s.clone());
    FETCHING.with(|f| *f.borrow_mut() = Some(s.clone()));
    SongGuard(s)
}

/// The song this thread fetches, for a thread it starts to make a try of it.
pub fn current() -> Option<Arc<Song>> {
    FETCHING.with(|f| f.borrow().clone())
}

/// Says this thread makes tries of `song`: a try under a name of its own waits on it, not lost when it drops.
pub fn joins(song: Option<Arc<Song>>) {
    FETCHING.with(|f| *f.borrow_mut() = song);
}

#[derive(Debug)]
pub struct SongGuard(pub Arc<Song>);

impl Drop for SongGuard {
    fn drop(&mut self) {
        self.0.ended(None);
        FETCHING.with(|f| {
            let mut f = f.borrow_mut();
            if f.as_ref().is_some_and(|s| Arc::ptr_eq(s, &self.0)) {
                *f = None;
            }
        });
        SONGS.lock().unwrap_or_else(PoisonError::into_inner).retain(|o| !Arc::ptr_eq(o, &self.0));
    }
}

/// Whether the song `stem` in `dir` is being fetched now, so that it is not asked for twice at once.
pub fn under_way(dir: &Path, stem: &str) -> bool {
    SONGS.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|s| s.dir == dir && s.stem == stem)
}

/// The fetch under way of the song a file at `to` is a try of.
fn song(to: &Path) -> Option<Arc<Song>> {
    let (dir, stem) = (to.parent()?, to.file_stem()?.to_str()?);
    SONGS.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|s| s.dir == dir && s.stem == stem).cloned()
}

static UNDER_WAY: Mutex<Vec<Arc<Growing>>> = Mutex::new(Vec::new());

/// Says a download is under way until the guard goes.
pub fn start(g: Arc<Growing>) -> Guard {
    let mut all = UNDER_WAY.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|o| o.to != g.to);
    all.push(g.clone());
    Guard(g)
}

#[derive(Debug)]
pub struct Guard(pub Arc<Growing>);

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
    fn a_song_is_under_way_while_its_fetch_lasts() {
        let dir = Path::new("/under-way-test");
        assert!(!under_way(dir, "s1"));
        let guard = fetching(dir, "s1");
        assert!(under_way(dir, "s1"));
        assert!(!under_way(dir, "s2"));
        drop(guard);
        assert!(!under_way(dir, "s1"));
    }

    #[test]
    fn a_try_under_another_name_waits_on_the_song_its_thread_fetches() {
        // As in the owner's log: a Deezer track fetched as its YouTube video, whose first try stopped short while
        // another client's answer was still coming. The deck was told the song was lost.
        let dir = Path::new("/another-name-test");
        let song = fetching(dir, "3452034091");
        let g = Growing::new(dir.join("zOTS_IPPCs8.webm.part"), dir.join("zOTS_IPPCs8.webm"), 10, 10);
        assert!(g.followed());
        g.finished(false);
        assert_eq!(g.outcome(), Outcome::Retrying);
        song.0.ended(Some(dir.join("zOTS_IPPCs8.webm")));
        assert_eq!(g.outcome(), Outcome::Whole(dir.join("zOTS_IPPCs8.webm")));
        drop(song);
        let alone = Growing::new(dir.join("b.part"), dir.join("b"), 10, 10);
        assert!(!alone.followed(), "nothing fetched on this thread now");
    }

    #[test]
    fn a_try_on_a_thread_the_fetch_started_waits_on_the_song() {
        // The fetch is made on a thread of its own: its try was taken for the song's end, though answers waited.
        let dir = Path::new("/thread-try-test");
        let song = fetching(dir, "684076362");
        let theirs = current();
        let g = std::thread::spawn(move || {
            joins(theirs);
            Growing::new(dir.join("v.webm.part"), dir.join("v.webm"), 10, 10)
        })
        .join()
        .unwrap();
        g.finished(false);
        assert_eq!(g.outcome(), Outcome::Retrying);
        drop(song);
        assert_eq!(g.outcome(), Outcome::Lost);
    }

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
        assert_eq!(g.outcome(), Outcome::Lost);
    }

    #[test]
    fn a_seek_past_what_is_in_is_asked_first_and_then_on_from_there() {
        let g = Growing::new("w.part".into(), "w".into(), 50, 10);
        assert_eq!(g.wished(), None);
        assert!(g.claim(0));
        g.wish(31);
        assert_eq!(g.wished(), Some(3));
        assert!(g.claim(3));
        assert!(g.claim(4));
        assert_eq!(g.wished(), None, "the piece after it was taken in order: the wish ends");
        assert!(g.claim(1));
        assert!(!g.claim(1), "a piece is taken once");
        g.wish(15);
        assert_eq!(g.wished(), None, "a piece under way is not wished for");
    }

    #[test]
    fn a_dropped_try_waits_for_the_next() {
        let dir = Path::new("tries");
        let song = fetching(dir, "s");
        let g = Arc::new(Growing::new("s.webm.part".into(), dir.join("s.webm"), 10, 10));
        assert_eq!(g.outcome(), Outcome::Coming);
        drop(start(g.clone()));
        assert_eq!(g.outcome(), Outcome::Retrying);
        assert!(g.awaited());
        song.0.ended(Some(dir.join("s.m4a")));
        assert_eq!(g.outcome(), Outcome::Whole(dir.join("s.m4a")));
        assert!(!g.awaited());
        let lost = fetching(dir, "t");
        let g = Growing::new("t.part".into(), dir.join("t.webm"), 10, 10);
        g.finished(false);
        drop(lost);
        assert_eq!(g.outcome(), Outcome::Lost);
        let g = Growing::new("u.part".into(), dir.join("u.webm"), 10, 10);
        g.finished(true);
        assert_eq!(g.outcome(), Outcome::Whole(dir.join("u.webm")));
    }
}
