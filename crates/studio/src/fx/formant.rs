//! The size of a voice: its vowels moved up or down while the notes it sings stay where they are.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use super::kit::{Glide, Late, blend};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::dsp::{fast_exp2, fast_sin};
use crate::param::{Desc, desc};

pub const FORMANT_PARAMS: [Desc; 2] = [desc("Formant", -12.0, 12.0, 0.0), desc("Mix", 0.0, 1.0, 1.0)];

pub(super) const FORMANT_PRESETS: &[Preset] = &[
    Preset { name: "Deeper", knobs: &[(0, -3.0)] },
    Preset { name: "Giant", knobs: &[(0, -8.0)] },
    Preset { name: "Smaller", knobs: &[(0, 3.0)] },
    Preset { name: "Helium", knobs: &[(0, 8.0)] },
    Preset { name: "Two of them", knobs: &[(0, 5.0), (1, 0.5)] },
];

/// Frames looked at together, and between two looks.
const SIZE: usize = 1024;
const HOP: usize = SIZE / 4;
const BINS: usize = SIZE / 2 + 1;
/// How wide the hills of a voice's spectrum are taken to be, in Hz: wider than the gap between a low voice's
/// overtones, narrower than a vowel's formants.
const HILL: f32 = 200.0;
/// The most a frequency is turned up or down, as a ratio.
const MOST_GAIN: f32 = 16.0;

/// A voice's character lies in the outline of its spectrum, the formants, and its notes in the fine lines under
/// that outline. This moves the outline alone: up for a smaller, younger voice, down for a larger, deeper one, with
/// the melody, the timing and the words left as they were.
pub struct Formant {
    p: [f32; 2],
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    /// Each side's last sound, and what is made of it, still adding up.
    heard: [Vec<f32>; 2],
    made: [Vec<f32>; 2],
    /// Frames into the hop in hand.
    fill: usize,
    time: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    /// How loud each frequency is, running sums of that, and the outline they give.
    level: Vec<f32>,
    sums: Vec<f32>,
    outline: Vec<f32>,
    /// What each side's frequencies were last turned by.
    gains: [Vec<f32>; 2],
    /// Frequencies each side of one that count towards its outline.
    reach: usize,
    dry: Late,
    wet: Glide,
}

impl std::fmt::Debug for Formant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Formant").field("p", &self.p).finish_non_exhaustive()
    }
}

impl Formant {
    pub fn new(rate: f32) -> Self {
        let mut plan = RealFftPlanner::<f32>::new();
        let (there, back) = (plan.plan_fft_forward(SIZE), plan.plan_fft_inverse(SIZE));
        let scratch = vec![Complex32::default(); there.get_scratch_len().max(back.get_scratch_len())];
        Self {
            p: FORMANT_PARAMS.map(|d| d.default),
            // The root of a raised cosine, there and back; four of them over each other add up to two.
            window: (0..SIZE).map(|i| fast_sin(0.5 * (i as f32 + 0.5) / SIZE as f32)).collect(),
            heard: [0, 1].map(|_| vec![0.0; SIZE]),
            made: [0, 1].map(|_| vec![0.0; SIZE]),
            fill: 0,
            time: there.make_input_vec(),
            spectrum: there.make_output_vec(),
            scratch,
            level: vec![0.0; BINS],
            sums: vec![0.0; BINS + 1],
            outline: vec![0.0; BINS],
            gains: [0, 1].map(|_| vec![1.0; BINS]),
            reach: ((0.5 * HILL * SIZE as f32 / rate).round() as usize).clamp(1, BINS / 8),
            dry: Late::new(SIZE),
            wet: Glide::default(),
            there,
            back,
        }
    }

    /// Each value of `from` becomes the mean of those up to [`Self::reach`] each side of it, in `to`.
    fn spread(&mut self, back: bool) {
        let (from, to) = if back { (&self.outline, &mut self.level) } else { (&self.level, &mut self.outline) };
        self.sums[0] = 0.0;
        for (k, v) in from.iter().enumerate() {
            self.sums[k + 1] = self.sums[k] + v;
        }
        for (k, o) in to.iter_mut().enumerate() {
            let (a, b) = (k.saturating_sub(self.reach), (k + self.reach + 1).min(BINS));
            *o = (self.sums[b] - self.sums[a]) / (b - a) as f32;
        }
    }

    /// A hop of new sound is in: one look at the last [`SIZE`] frames.
    fn look(&mut self) {
        // Where each frequency's new loudness is read from on the old outline.
        let from = fast_exp2(-self.p[0] / 12.0);
        let scale = 0.5 / SIZE as f32;
        for side in 0..2 {
            for ((t, x), w) in self.time.iter_mut().zip(&self.heard[side]).zip(&self.window) {
                *t = x * w;
            }
            // The lengths are the plan's own, which is all it could fail on.
            let _ = self.there.process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.scratch);
            for (level, x) in self.level.iter_mut().zip(&self.spectrum) {
                *level = x.norm_sqr().sqrt();
            }
            // Twice over, the mean is a soft hill instead of a box.
            self.spread(false);
            self.spread(true);
            self.spread(false);
            // Far under the loudest of it, the outline is taken to be flat: nothing is made of silence.
            let floor = self.outline.iter().fold(0.0f32, |m, v| m.max(*v)) * 1e-4 + 1e-12;
            for (k, (x, gain)) in self.spectrum.iter_mut().zip(&mut self.gains[side]).enumerate() {
                let at = (k as f32 * from).min((BINS - 1) as f32);
                let (i, f) = (at as usize, at - at.floor());
                let there = self.outline[i] + (self.outline[(i + 1).min(BINS - 1)] - self.outline[i]) * f;
                let want = ((there + floor) / (self.outline[k] + floor)).clamp(1.0 / MOST_GAIN, MOST_GAIN);
                // Evened out over two looks, so the outline does not flutter with every wave.
                *gain = 0.5 * (*gain + want);
                *x *= *gain * scale;
            }
            (self.spectrum[0].im, self.spectrum[BINS - 1].im) = (0.0, 0.0);
            let _ = self.back.process_with_scratch(&mut self.spectrum, &mut self.time, &mut self.scratch);
            let (made, heard) = (&mut self.made[side], &mut self.heard[side]);
            made.copy_within(HOP.., 0);
            made[SIZE - HOP..].fill(0.0);
            for ((m, t), w) in made.iter_mut().zip(&self.time).zip(&self.window) {
                *m += t * w;
            }
            heard.copy_within(HOP.., 0);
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
        let mut from = 0;
        while from < n {
            let m = (n - from).min(HOP - self.fill);
            for ((x, heard), made) in [&mut *b.left, &mut *b.right].into_iter().zip(&mut self.heard).zip(&self.made) {
                let x = &mut x[from..from + m];
                heard[SIZE - HOP + self.fill..][..m].copy_from_slice(x);
                x.copy_from_slice(&made[self.fill..][..m]);
            }
            self.fill += m;
            from += m;
            if self.fill == HOP {
                self.fill = 0;
                self.look();
            }
        }
        let wet = self.wet.to(self.p[1], n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
    }

    fn reset(&mut self) {
        self.heard.iter_mut().chain(&mut self.made).for_each(|v| v.fill(0.0));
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
