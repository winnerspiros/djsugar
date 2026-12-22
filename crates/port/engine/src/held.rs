//! How much memory the big whole-song buffers hold, counted as they fill and drop, so the log can say which part
//! holds the heap. Counting is a relaxed atomic add when a chunk is set and a subtract when its owner drops: nothing
//! that blocks or allocates, and nothing on the audio thread.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Decoded songs ([`crate::track::Audio`]): every deck's, and any other loaded copy such as a preview.
pub static SONGS: AtomicUsize = AtomicUsize::new(0);
/// Stems ([`crate::stems::Stems`]), including better ones waiting to replace them.
pub static STEMS: AtomicUsize = AtomicUsize::new(0);
/// What the sound restorer adds to each song ([`crate::restore::Layer`]), and its workers' buffers.
pub static RESTORER: AtomicUsize = AtomicUsize::new(0);

/// The most bytes [`STEMS`] may hold: two decks of five-minute songs with their stems and better ones on the way,
/// with room to spare. Past it no more stems are made or decoded; those made first, around where the deck plays,
/// stay and the rest of the song plays as it is.
pub const STEMS_BUDGET: usize = 1 << 30;

/// The most bytes [`RESTORER`] may hold: the added layers of three five-minute songs at 44.1 kHz. Past it a layer
/// is made no further from the playhead, and a song plays as it is where it has none.
pub const RESTORER_BUDGET: usize = 160 << 20;

/// Whether `total` can take `bytes` more and stay within `budget`.
pub(crate) fn has_room(total: &AtomicUsize, budget: usize, bytes: usize) -> bool {
    total.load(Ordering::Relaxed).saturating_add(bytes) <= budget
}

/// Bytes one owner adds to a total, taken back off when the owner drops.
#[derive(Debug)]
pub(crate) struct Held {
    total: &'static AtomicUsize,
    bytes: AtomicUsize,
}

impl Held {
    pub(crate) fn new(total: &'static AtomicUsize) -> Self {
        Held { total, bytes: AtomicUsize::new(0) }
    }

    /// Adds the bytes of `n` items of type `T`.
    pub(crate) fn add<T>(&self, n: usize) {
        let bytes = n * std::mem::size_of::<T>();
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        self.total.fetch_add(bytes, Ordering::Relaxed);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.total.fetch_sub(*self.bytes.get_mut(), Ordering::Relaxed);
    }
}

/// What a trim may let go of, and how: true if it was held.
type Kept = (&'static str, fn() -> bool);

/// Lets go of what is made again on demand when the system runs short of memory: models no work uses now and the
/// last song read for its words. A user holding one keeps it until done; playing songs and their stems stay.
pub fn trim(level: i32) {
    let kept: [Kept; 4] = [
        ("Spleeter", crate::separation::let_go),
        ("the CTC aligner", crate::aligner::let_go),
        ("Whisper", crate::whisper::let_go),
        ("the last song listened to", crate::word_timing::let_go),
    ];
    let gone: Vec<&str> = kept.into_iter().filter(|(_, go)| go()).map(|(what, _)| what).collect();
    give_back();
    let [songs, stems, restorer] = megabytes();
    let gone = if gone.is_empty() { "nothing kept".to_owned() } else { gone.join(", ") };
    crate::note(&format!(
        "memory short (level {level}): let go of {gone}; songs {songs} MB, stems {stems} MB, restorer {restorer} MB stay"
    ));
}

/// Megabytes held now by songs, stems and the restorer.
pub fn megabytes() -> [usize; 3] {
    [&SONGS, &STEMS, &RESTORER].map(|t| t.load(Ordering::Relaxed) >> 20)
}

/// The models loaded now: an id, the model's name, the chip it runs on and the bytes of the files it was read from
/// (its weights, or the NPU's compiled context).
static LOADED: Mutex<Vec<(u64, &'static str, String, u64)>> = Mutex::new(Vec::new());

/// One loaded model, listed in the log's memory line until its owner drops.
#[derive(Debug)]
pub(crate) struct Loaded(u64);

impl Loaded {
    pub(crate) fn new(name: &'static str, chip: impl ToString, bytes: u64) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        LOADED.lock().unwrap_or_else(PoisonError::into_inner).push((id, name, chip.to_string(), bytes));
        Loaded(id)
    }
}

impl Drop for Loaded {
    fn drop(&mut self) {
        LOADED.lock().unwrap_or_else(PoisonError::into_inner).retain(|m| m.0 != self.0);
    }
}

/// Bytes of the files at `paths` that exist.
pub(crate) fn file_bytes<P: AsRef<std::path::Path>>(paths: impl IntoIterator<Item = P>) -> u64 {
    paths.into_iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum()
}

/// The models loaded now, as the log names them: \"Whisper on the CPU 290 MB, ...\", or \"none\".
pub fn models() -> String {
    let loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let said: Vec<String> =
        loaded.iter().map(|(_, name, chip, b)| format!("{name} on {chip} {} MB", b >> 20)).collect();
    if said.is_empty() {
        "none".to_owned()
    } else {
        said.join(", ")
    }
}

/// Hands the pages that freed memory leaves behind back to the system, after a heavy job: the allocator keeps
/// them otherwise, and they count against the app as if still in use.
pub fn give_back() {
    #[cfg(target_os = "android")]
    {
        extern "C" {
            fn mallopt(param: i32, value: i32) -> i32;
        }
        // M_PURGE_ALL (API 34) also empties the threads' caches; older systems know only M_PURGE.
        const M_PURGE: i32 = -101;
        const M_PURGE_ALL: i32 = -104;
        // SAFETY: mallopt takes plain integers and only changes the allocator's own state.
        if unsafe { mallopt(M_PURGE_ALL, 0) } == 0 {
            unsafe { mallopt(M_PURGE, 0) };
        }
    }
}

/// What the allocator holds, as the log says it: mapped, in use and kept free. None where it cannot tell.
pub fn allocator() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        /// Bionic's `struct mallinfo`, ten size_t (bionic has no mallinfo2 on every version): arena is 0, hblkhd 4,
        /// uordblks 7 and fordblks 8.
        #[repr(C)]
        struct MallInfo([usize; 10]);
        extern "C" {
            fn mallinfo() -> MallInfo;
        }
        // SAFETY: mallinfo only reads the allocator's counters and returns them by value.
        let MallInfo(m) = unsafe { mallinfo() };
        let mb = |b: usize| b >> 20;
        Some(format!("malloc {} MB mapped, {} MB in use, {} MB free", mb(m[0] + m[4]), mb(m[7]), mb(m[8])))
    }
    #[cfg(not(target_os = "android"))]
    None
}
