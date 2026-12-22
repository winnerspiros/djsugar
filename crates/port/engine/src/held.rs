//! How much memory the big whole-song buffers hold, counted as they fill and drop, so the log can say which part
//! holds the heap. Counting is a relaxed atomic add when a chunk is set and a subtract when its owner drops: nothing
//! that blocks or allocates, and nothing on the audio thread.

use std::sync::atomic::{AtomicUsize, Ordering};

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

/// Megabytes held now by songs, stems and the restorer.
pub fn megabytes() -> [usize; 3] {
    [&SONGS, &STEMS, &RESTORER].map(|t| t.load(Ordering::Relaxed) >> 20)
}
