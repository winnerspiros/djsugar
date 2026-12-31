//! The size of a voice: its vowels moved up or down while the notes it sings stay where they are.

use super::frames::{Frames, Outline};
use super::kit::{Glide, Late, blend};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::dsp::fast_exp2;
use crate::param::{Desc, desc};

pub const FORMANT_PARAMS: [Desc; 2] = [desc("Formant", -12.0, 12.0, 0.0), desc("Mix", 0.0, 1.0, 1.0)];

pub(super) const FORMANT_PRESETS: &[Preset] = &[
    Preset { name: "Deeper", knobs: &[(0, -3.0)] },
    Preset { name: "Giant", knobs: &[(0, -8.0)] },
    Preset { name: "Smaller", knobs: &[(0, 3.0)] },
    Preset { name: "Helium", knobs: &[(0, 8.0)] },
    Preset { name: "Two of them", knobs: &[(0, 5.0), (1, 0.5)] },
];

/// Frames looked at together.
const SIZE: usize = 1024;
const BINS: usize = SIZE / 2 + 1;
/// How wide the hills of a voice's spectrum are taken to be, in Hz: wider than the gap between a low voice's
/// overtones, narrower than a vowel's formants.
const HILL: f32 = 200.0;
/// The most a frequency is turned up or down, as a ratio.
const MOST_GAIN: f32 = 16.0;

/// A voice's character lies in the outline of its spectrum, the formants, and its notes in the fine lines under
/// that outline. This moves the outline alone: up for a smaller, younger voice, down for a larger, deeper one, with
/// the melody, the timing and the words left as they were.
#[derive(Debug)]
pub struct Formant {
    p: [f32; 2],
    frames: Frames,
    outline: Outline,
    /// What each side's frequencies were last turned by.
    gains: [Vec<f32>; 2],
    dry: Late,
    wet: Glide,
}

impl Formant {
    pub fn new(rate: f32) -> Self {
        let reach = ((0.5 * HILL * SIZE as f32 / rate).round() as usize).clamp(1, BINS / 8);
        Self {
            p: FORMANT_PARAMS.map(|d| d.default),
            frames: Frames::new(SIZE, false),
            outline: Outline::new(BINS, reach),
            gains: [0, 1].map(|_| vec![1.0; BINS]),
            dry: Late::new(SIZE),
            wet: Glide::default(),
        }
    }
}

impl Effect for Formant {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &FORMANT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        // Where each frequency's new loudness is read from on the old outline.
        let from = fast_exp2(-self.p[0] / 12.0);
        let (outline, gains) = (&mut self.outline, &mut self.gains);
        self.frames.run(b.left, b.right, None, |side, spectrum, _| {
            let (_, outline) = outline.of(spectrum);
            // Far under the loudest of it, the outline is taken to be flat: nothing is made of silence.
            let floor = outline.iter().fold(0.0f32, |m, v| m.max(*v)) * 1e-4 + 1e-12;
            for (k, (x, gain)) in spectrum.iter_mut().zip(&mut gains[side]).enumerate() {
                let at = (k as f32 * from).min((BINS - 1) as f32);
                let (i, f) = (at as usize, at - at.floor());
                let there = outline[i] + (outline[(i + 1).min(BINS - 1)] - outline[i]) * f;
                let want = ((there + floor) / (outline[k] + floor)).clamp(1.0 / MOST_GAIN, MOST_GAIN);
                // Evened out over two looks, so the outline does not flutter with every wave.
                *gain = 0.5 * (*gain + want);
                *x *= *gain;
            }
        });
        let wet = self.wet.to(self.p[1], n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
    }

    fn reset(&mut self) {
        self.frames.clear();
        self.gains.iter_mut().for_each(|g| g.fill(1.0));
        self.dry.clear();
    }

    fn latency(&self) -> usize {
        SIZE
    }

    fn tail(&self) -> usize {
        2 * SIZE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A sung vowel: a note of 150 Hz with all its overtones, loudest around 1 kHz.
    fn vowel() -> Vec<f32> {
        let mut x = vec![0.0; 48_000];
        for h in 1..=40 {
            let hz = 150.0 * h as f32;
            let amp = 0.2 / (1.0 + ((hz - 1000.0) / 200.0).powi(2)) + 0.004;
            x.iter_mut().zip(sine(hz, amp, 48_000)).for_each(|(x, s)| *x += s);
        }
        x
    }

    /// How loud the overtones around `hz` are in `x`.
    fn around(x: &[f32], hz: f32) -> f32 {
        (1..=40).map(|h| 150.0 * h as f32).filter(|f| (f - hz).abs() < 240.0).map(|f| level_at(&x[24_000..], f)).sum()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_vowel_moves_and_the_note_stays() {
        let x = vowel();
        let (was_at, was_above, was_below) = (around(&x, 1000.0), around(&x, 2000.0), around(&x, 500.0));
        let up = through(made(EffectKind::Formant, &[(0, 12.0)]).as_mut(), &x).0;
        let down = through(made(EffectKind::Formant, &[(0, -12.0)]).as_mut(), &x).0;
        assert!(around(&up, 2000.0) > 5.0 * was_above && around(&up, 1000.0) < 0.5 * was_at, "{}", around(&up, 2000.0));
        assert!(
            around(&down, 500.0) > 2.5 * was_below && around(&down, 1000.0) < 0.5 * was_at,
            "{}",
            around(&down, 500.0)
        );
        // Still the same note: its overtones are where they were, and nothing sounds between them.
        for out in [&up, &down] {
            let between: f32 = (3..12).map(|h| level_at(&out[24_000..], 150.0 * h as f32 + 75.0)).sum();
            assert!(between < 0.05 * (around(out, 500.0) + around(out, 1000.0) + around(out, 2000.0)), "{between}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn at_nothing_it_only_delays() {
        let x = vowel();
        let mut fx = made(EffectKind::Formant, &[]);
        let out = through(fx.as_mut(), &x).0;
        let late = fx.latency();
        let off = out[late + SIZE..].iter().zip(&x[SIZE..]).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-4, "{off}");
    }
}
