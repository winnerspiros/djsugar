//! The hits and the notes of a sound told apart, each with its own level: the drums of a loop down, or alone.

use realfft::num_complex::Complex32;

use super::frames::{Frames, Outline, level};
use super::kit::Glide;
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::{db_to_gain, fast_exp2};
use crate::param::{Desc, desc};

pub const SIFT_PARAMS: [Desc; 4] = [
    desc("Hits", 0.0, 2.0, 1.0),
    desc("Notes", 0.0, 2.0, 1.0),
    desc("Divide", 0.0, 1.0, 0.5),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const SIFT_PRESETS: &[Preset] = &[
    Preset { name: "Drums down", knobs: &[(0, 0.35)] },
    Preset { name: "Only the drums", knobs: &[(1, 0.0), (2, 0.6)] },
    Preset { name: "Only the notes", knobs: &[(0, 0.0), (2, 0.4)] },
    Preset { name: "More punch", knobs: &[(0, 1.6)] },
    Preset { name: "Softer, longer", knobs: &[(0, 0.6), (1, 1.3)] },
];

/// Frames looked at together: few enough to tell when a hit falls.
const SIZE: usize = 1024;
const BINS: usize = SIZE / 2 + 1;
/// Looks before and after the one played that are kept: a note is what sounds at both ends of them, and a hit,
/// which is over within a few looks, at neither.
const AROUND: usize = 5;
const SPAN: usize = 2 * AROUND + 1;
/// Looks at each end that are asked.
const ENDS: usize = 3;
/// How wide a hit is taken to be across the spectrum, in Hz.
const WIDE: f32 = 700.0;

/// One side's last looks: how loud each frequency was in each, and the spectra still to be played.
#[derive(Debug)]
struct Past {
    loud: Vec<[f32; SPAN]>,
    spectra: Vec<Complex32>,
    /// The place of the newest look in both.
    at: usize,
}

/// A note lasts and keeps to its frequencies; a hit is over at once and fills the spectrum. Each frequency of each
/// moment is weighed between the two and each part given its own level; with both as they were the sound comes out
/// as it went in. It looks a little ahead to know what lasts, so it is late by a twentieth of a second.
#[derive(Debug)]
pub struct Sift {
    rate: f32,
    p: [f32; 4],
    frames: Frames,
    outline: Outline,
    past: [Past; 2],
    out: Glide,
}

impl Sift {
    pub fn new(rate: f32) -> Self {
        let reach = ((0.5 * WIDE * SIZE as f32 / rate).round() as usize).clamp(2, BINS / 8);
        Self {
            rate,
            p: SIFT_PARAMS.map(|d| d.default),
            frames: Frames::new(SIZE, false),
            outline: Outline::new(BINS, reach),
            past: [0, 1].map(|_| Past {
                loud: vec![[0.0; SPAN]; BINS],
                spectra: vec![Complex32::default(); AROUND * BINS],
                at: 0,
            }),
            out: Glide::default(),
        }
    }
}

impl Effect for Sift {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &SIFT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hits, notes, divide, out] = self.p;
        let n = b.left.len();
        // How much louder than its neighbours a frequency must stay to be a note: from a quarter to four times.
        let weight = fast_exp2(4.0 * (0.5 - divide));
        let (outline, past) = (&mut self.outline, &mut self.past);
        self.frames.run(b.left, b.right, None, |side, spectrum, _| {
            let past = &mut past[side];
            past.at += 1;
            let (slot, column) = (past.at % AROUND, past.at % SPAN);
            // The look in hand waits its turn; the one from a few looks back is weighed and played.
            let kept = &mut past.spectra[slot * BINS..][..BINS];
            for ((x, kept), loud) in spectrum.iter_mut().zip(kept).zip(&mut past.loud) {
                loud[column] = level(*x);
                std::mem::swap(x, kept);
            }
            let (_, wide) = outline.of(spectrum);
            for ((x, loud), wide) in spectrum.iter_mut().zip(&past.loud).zip(wide) {
                // The newest looks and the oldest, each as one: what lasts is in both.
                let end = |from: usize| (0..ENDS).map(|k| loud[(column + from + k) % SPAN]).sum::<f32>() / ENDS as f32;
                let lasts = end(1).min(end(SPAN + 1 - ENDS)).powi(2);
                let fills = (wide * weight).powi(2);
                let note = lasts / (lasts + fills + 1e-20);
                *x *= hits + (notes - hits) * note;
            }
        });
        let gain = self.out.to(db_to_gain(out), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            (*l, *r) = (*l * gain.at(i), *r * gain.at(i));
        }
    }

    fn reset(&mut self) {
        self.frames.clear();
        for past in &mut self.past {
            past.loud.fill([0.0; SPAN]);
            past.spectra.fill(Complex32::default());
        }
    }

    fn latency(&self) -> usize {
        SIZE + AROUND * SIZE / 4
    }

    fn tail(&self) -> usize {
        2 * self.latency() + (self.rate * 0.05) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A chord held for two seconds with a short burst of hiss every quarter of a second.
    fn loop_of(chord: f32, hit: f32) -> Vec<f32> {
        let mut noise = crate::dsp::Noise::default();
        let notes = [220.0, 330.0, 550.0].map(|hz| sine(hz, chord, 96_000));
        (0..96_000)
            .map(|i| {
                let burst = if i % 12_000 < 300 { hit * noise.white() } else { 0.0 };
                notes[0][i] + notes[1][i] + notes[2][i] + burst
            })
            .collect()
    }

    /// The chord's level, and how rough a hit is, in what a sift with these knobs makes of the loop.
    fn sifted(knobs: &[(usize, f32)]) -> (f32, f32) {
        let mut fx = made(EffectKind::Sift, knobs);
        let out = through(fx.as_mut(), &loop_of(0.1, 0.5)).0;
        let late = fx.latency();
        // The sixth hit by how far each frame is from the last, which the chord's slow waves hardly are; and the
        // chord in the stretch between the hits before it.
        let hit = &out[60_000 + late..60_000 + late + 300];
        let rough = (hit.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / 300.0).sqrt();
        let chord = level_at(&out[50_000 + late..58_000 + late], 330.0);
        (chord, rough)
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn as_they_were_the_sound_is_only_late() {
        let x = loop_of(0.1, 0.5);
        let mut fx = made(EffectKind::Sift, &[]);
        let out = through(fx.as_mut(), &x).0;
        let late = fx.latency();
        let off = out[late + SIZE..].iter().zip(&x[SIZE..]).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-4 && late == 2304, "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_hits_or_the_notes_can_be_taken_out() {
        let (chord, hit) = sifted(&[]);
        assert!((chord - 0.1).abs() < 0.005 && hit > 0.3, "{chord} {hit}");
        // Without the hits most of the chord is there and a hit is a third or less of what it was.
        let (kept, gone) = sifted(&[(0, 0.0)]);
        assert!(kept > 0.8 * chord && gone < 0.35 * hit, "{kept} {gone}");
        // Without the notes the chord is a third or less, and the hit still most of itself.
        let (gone, kept) = sifted(&[(1, 0.0)]);
        assert!(gone < 0.3 * chord && kept > 0.6 * hit, "{gone} {kept}");
        // Each can be made more of, and Divide moves the line between them.
        let (_, more) = sifted(&[(0, 2.0)]);
        assert!(more > 1.5 * hit, "{more}");
        // With the hits out: the less a frequency must stand over its neighbours to be a note, the more is left.
        let ((strict, _), (even, _), (easy, _)) =
            (sifted(&[(0, 0.0), (2, 0.0)]), sifted(&[(0, 0.0)]), sifted(&[(0, 0.0), (2, 1.0)]));
        assert!(strict < 0.5 * chord && strict < even && even < easy && easy > 0.95 * chord, "{strict} {even} {easy}");
    }
}
