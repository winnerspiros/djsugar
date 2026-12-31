//! What the mixer shows while it plays: every strip's level, what each slot turns down or hears, the master's loudness
//! and the newest samples of one strip for scopes and spectra. The audio thread writes and any thread reads, without
//! waiting on either side.

use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};

use crate::loudness::Live;
use crate::mixer::{Level, StripNode};

/// Strips whose levels are kept, by id, and the slots of each.
pub const STRIPS: usize = 1024;
pub const SLOTS: usize = 10;

/// Samples kept for the scope; a reader sees up to half of them without the writer catching up.
const RING: usize = 16_384;

/// An `f32` shared as its bits.
#[derive(Debug, Default)]
struct Cell(AtomicU32);

impl Cell {
    fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }

    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    /// Keeps the higher of two levels: from 0 up, floats order as their bits do.
    fn raise(&self, v: f32) {
        self.0.fetch_max(v.to_bits(), Ordering::Relaxed);
    }

    fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }
}

#[derive(Debug, Default)]
struct Strip {
    peak: [Cell; 2],
    rms: [Cell; 2],
    reduction: [Cell; SLOTS],
    pitch: [Cell; SLOTS],
    /// Frames its slots hold it back by, and frames late what it hears is.
    held: AtomicU32,
    late: AtomicU32,
}

/// The mixer's readings, shared by the engine and the app.
#[derive(Debug)]
pub struct Meters {
    strips: Box<[Strip]>,
    loudness: [Cell; 6],
    reset: AtomicBool,
    watched: AtomicU16,
    /// The watched strip's newest samples, and the master's.
    rings: [Ring; 2],
}

/// The newest samples of one strip by side, and how many were ever written.
#[derive(Debug)]
struct Ring {
    sides: [Box<[Cell]>; 2],
    written: AtomicU64,
}

impl Ring {
    fn new() -> Self {
        let side = || (0..RING).map(|_| Cell::default()).collect();
        Self { sides: [side(), side()], written: AtomicU64::new(0) }
    }

    fn read(&self, left: &mut [f32], right: &mut [f32]) -> u64 {
        let written = self.written.load(Ordering::Acquire);
        let from = written.wrapping_sub(left.len().min(RING / 2) as u64);
        for (ring, out) in self.sides.iter().zip([left, right]) {
            for (i, v) in out.iter_mut().enumerate() {
                *v = ring[(from.wrapping_add(i as u64) % RING as u64) as usize].get();
            }
        }
        written
    }

    fn write(&self, left: &[f32], right: &[f32]) {
        let at = self.written.load(Ordering::Relaxed);
        for (ring, x) in self.sides.iter().zip([left, right]) {
            for (i, v) in x.iter().enumerate() {
                ring[((at + i as u64) % RING as u64) as usize].set(*v);
            }
        }
        self.written.store(at + left.len() as u64, Ordering::Release);
    }
}

impl Default for Meters {
    fn default() -> Self {
        let m = Self {
            strips: (0..STRIPS).map(|_| Strip::default()).collect(),
            loudness: Default::default(),
            reset: AtomicBool::new(false),
            watched: AtomicU16::new(0),
            rings: [Ring::new(), Ring::new()],
        };
        m.put_loudness(Live::default());
        m
    }
}

impl Meters {
    /// Strip `id`'s peaks since the last call, by side, and its RMS now.
    pub fn take(&self, id: u16) -> Level {
        self.strips.get(usize::from(id)).map_or_else(Level::default, |s| Level {
            peak: [s.peak[0].take(), s.peak[1].take()],
            rms: [s.rms[0].get(), s.rms[1].get()],
        })
    }

    /// What slot `slot` of strip `id` turns the sound down by now, in dB (0 or less).
    pub fn reduction(&self, id: u16, slot: usize) -> f32 {
        self.strips.get(usize::from(id)).and_then(|s| s.reduction.get(slot)).map_or(0.0, Cell::get)
    }

    /// The note slot `slot` of strip `id` hears, in MIDI keys with cents as the fraction; 0 for none.
    pub fn pitch(&self, id: u16, slot: usize) -> f32 {
        self.strips.get(usize::from(id)).and_then(|s| s.pitch.get(slot)).map_or(0.0, Cell::get)
    }

    /// The frames strip `id`'s own effects hold its sound back by, and how many late what it hears already is.
    pub fn delay(&self, id: u16) -> (u32, u32) {
        let read = |s: &Strip| (s.held.load(Ordering::Relaxed), s.late.load(Ordering::Relaxed));
        self.strips.get(usize::from(id)).map_or((0, 0), read)
    }

    /// The master's loudness now.
    pub fn loudness(&self) -> Live {
        let [momentary, short, integrated, range, true_peak, correlation] =
            [0, 1, 2, 3, 4, 5].map(|i| self.loudness[i].get());
        Live { momentary, short, integrated, range, true_peak, correlation }
    }

    /// Starts the integrated loudness, the range and the true peak anew.
    pub fn reset_loudness(&self) {
        self.reset.store(true, Ordering::Relaxed);
    }

    /// Picks the strip [`Meters::scope`] hears (0 the master, as at first).
    pub fn watch(&self, id: u16) {
        self.watched.store(id, Ordering::Relaxed);
    }

    pub fn watched(&self) -> u16 {
        self.watched.load(Ordering::Relaxed)
    }

    /// Fills `left` and `right`, of one length up to 8192, with the watched strip's newest samples, oldest first.
    /// Returns how many have been played in all, so a reader can tell whether anything is new.
    pub fn scope(&self, left: &mut [f32], right: &mut [f32]) -> u64 {
        self.rings[0].read(left, right)
    }

    /// [`Meters::scope`] of the master, whichever strip is watched.
    pub fn master_scope(&self, left: &mut [f32], right: &mut [f32]) -> u64 {
        self.rings[1].read(left, right)
    }

    pub(crate) fn put_strip(&self, strip: &mut StripNode, late: usize) {
        let Some(cells) = self.strips.get(usize::from(strip.id)) else { return };
        cells.held.store(strip.held() as u32, Ordering::Relaxed);
        cells.late.store(late as u32, Ordering::Relaxed);
        let level = strip.take_level();
        for side in 0..2 {
            cells.peak[side].raise(level.peak[side]);
            cells.rms[side].set(level.rms[side]);
        }
        for (slot, (reduction, pitch)) in strip.readings().take(SLOTS).enumerate() {
            cells.reduction[slot].set(reduction);
            cells.pitch[slot].set(pitch);
        }
    }

    pub(crate) fn put_loudness(&self, l: Live) {
        let all = [l.momentary, l.short, l.integrated, l.range, l.true_peak, l.correlation];
        self.loudness.iter().zip(all).for_each(|(c, v)| c.set(v));
    }

    /// Whether [`Meters::reset_loudness`] was called since this last asked.
    pub(crate) fn asked_to_reset(&self) -> bool {
        self.reset.load(Ordering::Relaxed) && self.reset.swap(false, Ordering::Relaxed)
    }

    pub(crate) fn put_scope(&self, left: &[f32], right: &[f32]) {
        self.rings[0].write(left, right);
    }

    pub(crate) fn put_master(&self, left: &[f32], right: &[f32]) {
        self.rings[1].write(left, right);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scope_gives_the_newest_samples_across_the_rings_end() {
        let m = Meters::default();
        let mut next = 0.0;
        for _ in 0..RING / 64 + 3 {
            let x: Vec<f32> = (0..64)
                .map(|_| {
                    next += 1.0;
                    next
                })
                .collect();
            let y: Vec<f32> = x.iter().map(|v| -v).collect();
            m.put_scope(&x, &y);
        }
        let (mut l, mut r) = ([0.0; 500], [0.0; 500]);
        assert_eq!(m.scope(&mut l, &mut r), next as u64);
        assert_eq!((l[0], l[499], r[499]), (next - 499.0, next, -next));
        assert_eq!(m.master_scope(&mut l, &mut r), 0, "the master's is its own");
        m.put_master(&[0.25; 500], &[0.5; 500]);
        assert_eq!((m.master_scope(&mut l, &mut r), l[499], r[0]), (500, 0.25, 0.5));
    }

    #[test]
    fn a_peak_is_kept_until_it_is_taken() {
        let c = Cell::default();
        c.raise(0.7);
        c.raise(0.2);
        assert_eq!((c.take(), c.take()), (0.7, 0.0));
    }
}
