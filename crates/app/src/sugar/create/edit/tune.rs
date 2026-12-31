//! A tune's notes moved to other keys, all in one pass of the studio's stretcher, so no seam is heard.

use djsugar_studio::Sample;
use djsugar_studio::warp::{Kind, Warp};

/// A note's frames and how far it is moved, in semitones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shift {
    pub from: usize,
    pub to: usize,
    pub by: f32,
}

/// Seconds a note glides to its new key out of the one before.
const GLIDE: f32 = 0.03;

/// `s` with each of `notes` on its new key and all between them as it was.
pub fn tuned(s: &Sample, notes: &[Shift], vowels: bool) -> Sample {
    let glide = f64::from(GLIDE * s.rate);
    let mut pitch: Vec<(f64, f32)> = Vec::with_capacity(notes.len() * 4);
    for n in notes {
        let from = n.from as f64;
        match pitch.last().copied() {
            // Joined to the note before, it glides from that one's key.
            Some((at, _)) if at + glide >= from => {
                pitch.pop();
                pitch.push((from + glide.min((n.to - n.from) as f64 * 0.5), n.by));
            }
            _ => pitch.extend([(from - 1.0, 0.0), (from, n.by)]),
        }
        pitch.extend([(n.to as f64, n.by), (n.to as f64 + 1.0, 0.0)]);
    }
    let map = vec![(0.0, 0.0), (s.len() as f64, s.len() as f64)];
    Warp { kind: Kind::Voice, map, pitch, vowels: vowels.then_some(0.0) }.run(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * hz * std::f32::consts::TAU / RATE).sin() * 0.4).collect()
    }

    /// Waves a second in `x`, by its crossings.
    fn pitch(x: &[f32]) -> f32 {
        let up = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        up as f32 * RATE / x.len() as f32
    }

    #[test]
    fn a_note_is_moved_and_the_ones_beside_it_stay() {
        let mut x = tone(220.0, 24_000);
        x.extend(tone(330.0, 24_000));
        x.extend(tone(220.0, 24_000));
        let s = Sample::mono(RATE, x);
        for vowels in [false, true] {
            let out = tuned(&s, &[Shift { from: 24_000, to: 48_000, by: 2.0 }], vowels);
            assert!(out.len().abs_diff(s.len()) <= 1);
            let at = |a: usize| pitch(&out.left[a..a + 14_400]);
            assert!((at(5_000) - 220.0).abs() < 3.0 && (at(53_000) - 220.0).abs() < 3.0);
            assert!((at(29_000) - 330.0 * 2f32.powf(2.0 / 12.0)).abs() < 4.0, "{}", at(29_000));
        }
    }
}
