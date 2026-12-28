//! Ideas to start from: chord progressions and melodies that keep to the song's scale, drum beats by style,
//! humanizing by feel, and the last phrase played on a keyboard caught back as notes.

use super::{Note, PPQ, SCALES, STEP};
use std::time::{Duration, Instant};

/// Progressions as scale degrees from 0, one chord a bar.
pub const PROGRESSIONS: [(&str, [u8; 4]); 6] = [
    ("I V vi IV", [0, 4, 5, 3]),
    ("vi IV I V", [5, 3, 0, 4]),
    ("I vi IV V", [0, 5, 3, 4]),
    ("ii V I I", [1, 4, 0, 0]),
    ("i VII VI VII", [0, 6, 5, 6]),
    ("i iv v i", [0, 3, 4, 0]),
];

/// The pitch `degree` steps up the scale from `base`, wrapping into higher octaves.
fn degree(base: u8, scale: &[u8], degree: usize) -> u8 {
    let oct = (degree / scale.len()) as u8;
    (base + oct * 12 + scale[degree % scale.len()]).min(127)
}

/// A seven-note scale to stack chords in: the song's, or major when it has fewer notes.
fn heptatonic(scale: usize) -> &'static [u8] {
    let s = SCALES[scale.min(SCALES.len() - 1)].1;
    if s.len() == 7 { s } else { SCALES[1].1 }
}

/// Four bars of a progression in the key, as triads stacked in thirds of the scale around C4, voiced
/// so each chord moves as little as it can from the one before.
pub fn progression(root: u8, scale: usize, which: usize, sig: u8) -> Vec<Note> {
    let s = heptatonic(scale);
    let base = 48 + root % 12;
    let bar = PPQ * u32::from(sig.max(1));
    let mut out = Vec::new();
    let mut last: Vec<u8> = Vec::new();
    for (b, &d) in PROGRESSIONS[which % PROGRESSIONS.len()].1.iter().enumerate() {
        let d = usize::from(d);
        let mut chord: Vec<u8> = [d, d + 2, d + 4].iter().map(|&k| degree(base, s, k)).collect();
        if let Some(&low) = last.first() {
            // Turn the chord over until its lowest note is nearest the last one's.
            for _ in 0..3 {
                let mut up = chord.clone();
                let n = up.remove(0) + 12;
                up.push(n);
                if (i32::from(up[0]) - i32::from(low)).abs() < (i32::from(chord[0]) - i32::from(low)).abs() {
                    chord = up;
                }
            }
        }
        let at = b as u32 * bar;
        out.extend(chord.iter().map(|&p| Note::new(at, bar, p, 92)));
        out.push(Note::new(at, bar, degree(base, s, d).saturating_sub(12), 100));
        last = chord;
    }
    out
}

/// A small, repeatable random number from a seed.
fn mix(seed: u32) -> u32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ 0x7F4A_7C15;
    x ^= x >> 16;
    x = x.wrapping_mul(0x85EB_CA6B);
    x ^ (x >> 13)
}

/// A bar or more of melody in the scale from `seed`: mostly steps with some leaps, rests and longer notes,
/// landing on the root at the end.
pub fn melody(root: u8, scale: usize, seed: u32, ticks: u32) -> Vec<Note> {
    let s = SCALES[scale.min(SCALES.len() - 1)].1;
    let base = 60 + root % 12;
    let mut deg: i32 = s.len() as i32;
    let (mut at, mut out, mut k) = (0, Vec::new(), seed);
    while at < ticks {
        k = mix(k.wrapping_add(1));
        let len = [STEP, STEP, STEP * 2, STEP * 2, STEP * 3, STEP * 4][(k % 6) as usize].min(ticks - at);
        if k % 7 != 0 {
            deg += [-2, -1, -1, 1, 1, 2, 0, 3][((k >> 4) % 8) as usize];
            deg = deg.clamp(0, 2 * s.len() as i32);
            let pitch = degree(base - 12, s, deg as usize + s.len());
            out.push(Note::new(at, len, pitch, 84 + ((k >> 8) % 32) as u8));
        }
        at += len;
    }
    if let Some(n) = out.last_mut() {
        n.pitch = base;
    }
    out
}

/// Beats by style for the first four channels of a new project (kick, snare, hat, clap), as velocities
/// across sixteen steps; 0 is off.
pub const BEATS: [(&str, [[u8; 16]; 4]); 5] = [
    (
        "HOUSE",
        [
            [110, 0, 0, 0, 110, 0, 0, 0, 110, 0, 0, 0, 110, 0, 0, 0],
            [0; 16],
            [0, 0, 90, 0, 0, 0, 90, 0, 0, 0, 90, 0, 0, 0, 90, 30],
            [0, 0, 0, 0, 100, 0, 0, 0, 0, 0, 0, 0, 100, 0, 0, 0],
        ],
    ),
    (
        "TRAP",
        [
            [120, 0, 0, 0, 0, 0, 0, 90, 0, 0, 110, 0, 0, 0, 0, 0],
            [0, 0, 0, 0, 0, 0, 0, 0, 110, 0, 0, 0, 0, 0, 0, 0],
            [80, 40, 80, 40, 80, 40, 80, 60, 80, 40, 80, 40, 70, 50, 60, 80],
            [0; 16],
        ],
    ),
    (
        "BREAKS",
        [
            [115, 0, 0, 0, 0, 0, 0, 0, 0, 0, 100, 0, 0, 0, 0, 0],
            [0, 0, 0, 0, 110, 0, 0, 40, 0, 50, 0, 0, 110, 0, 0, 0],
            [80, 0, 70, 0, 80, 0, 70, 0, 80, 0, 70, 0, 80, 0, 70, 0],
            [0; 16],
        ],
    ),
    (
        "GARAGE",
        [
            [115, 0, 0, 0, 0, 0, 0, 0, 0, 0, 110, 0, 0, 0, 0, 0],
            [0, 0, 0, 0, 105, 0, 0, 0, 0, 0, 0, 0, 105, 0, 0, 0],
            [0, 0, 85, 50, 0, 0, 85, 50, 0, 0, 85, 50, 0, 0, 85, 50],
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 70],
        ],
    ),
    (
        "DEMBOW",
        [
            [115, 0, 0, 0, 110, 0, 0, 0, 115, 0, 0, 0, 110, 0, 0, 0],
            [0, 0, 0, 100, 0, 0, 100, 0, 0, 0, 0, 100, 0, 0, 100, 0],
            [70, 0, 70, 0, 70, 0, 70, 0, 70, 0, 70, 0, 70, 0, 70, 0],
            [0; 16],
        ],
    ),
];

/// Humanizing by feel: how far notes drift in time (ticks), lean late (+) or early (-), and how much
/// velocity spreads.
pub const FEELS: [(&str, u32, i32, u8); 4] =
    [("TIGHT", 1, 0, 6), ("LOOSE", 4, 0, 18), ("LAID BACK", 2, 4, 10), ("PUSHED", 2, -3, 12)];

/// Gives `notes` the feel `which`, the same each time for the same notes.
pub fn feel(notes: &mut [Note], which: usize) {
    let (_, drift, lean, spread) = FEELS[which % FEELS.len()];
    for (i, n) in notes.iter_mut().enumerate() {
        let k = mix(n.at ^ (u32::from(n.pitch) << 20) ^ i as u32);
        let d = (k % (2 * drift + 1)) as i32 - drift as i32 + lean;
        n.at = (n.at as i32 + d).max(0) as u32;
        let v = (k >> 8) % (2 * u32::from(spread) + 1);
        n.vel = (i32::from(n.vel) + v as i32 - i32::from(spread)).clamp(1, 127) as u8;
    }
}

/// A silence this long ends a phrase.
const GAP: Duration = Duration::from_secs(3);
const KEEP: usize = 256;

/// Every key played lately, recording or not, so the last idea can be caught after the fact.
#[derive(Debug, Default)]
pub struct Capture {
    heard: Vec<(Instant, u8, u8)>,
}

impl Capture {
    pub fn hear(&mut self, at: Instant, key: u8, vel: u8) {
        if self.heard.last().is_some_and(|&(t, ..)| at.duration_since(t) > GAP) {
            self.heard.clear();
        }
        if self.heard.len() == KEEP {
            self.heard.remove(0);
        }
        self.heard.push((at, key, vel));
    }

    pub fn is_empty(&self) -> bool {
        self.heard.is_empty()
    }

    /// The last phrase as notes at `bpm`, snapped to `snap` ticks from its first note; each lasts until the
    /// next one starts, at most a beat.
    pub fn take(&mut self, bpm: f32, snap: u32) -> Vec<Note> {
        let Some(&(first, ..)) = self.heard.first() else { return Vec::new() };
        let snap = snap.max(1);
        let per_sec = bpm.max(1.0) / 60.0 * PPQ as f32;
        let mut out: Vec<Note> = self
            .heard
            .drain(..)
            .map(|(t, k, v)| {
                let at = (t.duration_since(first).as_secs_f32() * per_sec / snap as f32).round() as u32 * snap;
                Note::new(at, snap, k, v)
            })
            .collect();
        let starts: Vec<u32> = out.iter().map(|n| n.at).collect();
        for n in &mut out {
            let next = starts.iter().copied().filter(|&s| s > n.at).min().unwrap_or(n.at + PPQ);
            n.len = (next - n.at).clamp(snap, PPQ);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progressions_keep_to_the_scale_and_move_little() {
        let v = progression(9, 2, 1, 4);
        assert_eq!(v.len(), 16);
        assert!(v.iter().all(|n| super::super::in_scale(n.pitch, 9, 2)));
        assert_eq!(v.iter().map(|n| n.at).max(), Some(3 * PPQ * 4));
    }

    #[test]
    fn melodies_are_in_scale_repeatable_and_end_on_the_root() {
        let a = melody(2, 1, 7, PPQ * 4);
        assert_eq!(a, melody(2, 1, 7, PPQ * 4));
        assert!(a.iter().all(|n| super::super::in_scale(n.pitch, 2, 1) && n.at + n.len <= PPQ * 4));
        assert_eq!(a.last().map(|n| n.pitch % 12), Some(2));
    }

    #[test]
    fn feel_leans_late_when_laid_back() {
        let mut v: Vec<Note> = (0..8).map(|i| Note::new(i * 48 + 10, 24, 60, 100)).collect();
        feel(&mut v, 2);
        let mean: i32 = v.iter().enumerate().map(|(i, n)| n.at as i32 - (i as i32 * 48 + 10)).sum();
        assert!(mean > 0);
    }

    #[test]
    fn the_last_phrase_comes_back_in_time() {
        let mut c = Capture::default();
        let t = Instant::now();
        c.hear(t, 60, 100);
        c.hear(t + Duration::from_millis(500), 62, 90);
        c.hear(t + Duration::from_millis(1000), 64, 80);
        let v = c.take(120.0, STEP);
        assert_eq!(v.iter().map(|n| n.at).collect::<Vec<_>>(), [0, PPQ, 2 * PPQ]);
        assert!(c.is_empty());
    }
}
