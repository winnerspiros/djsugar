//! A hit smeared into a chirp: every frequency kept as loud, the ones around a centre let through late.

use std::f32::consts::TAU;

use super::kit::{Glide, Pair};
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::param::{Desc, desc};

pub const SMEAR_PARAMS: [Desc; 4] = [
    desc("Freq", 20.0, 16_000.0, 300.0),
    desc("Amount", 0.0, 1.0, 0.5),
    desc("Pinch Q", 0.2, 8.0, 0.7),
    desc("Mix", 0.0, 1.0, 1.0),
];

pub(super) const SMEAR_PRESETS: &[Preset] = &[
    Preset { name: "Laser kick", knobs: &[(0, 220.0), (1, 1.0), (2, 0.6)] },
    Preset { name: "Thump", knobs: &[(0, 70.0), (1, 0.4), (2, 0.5)] },
    Preset { name: "Zap", knobs: &[(0, 2400.0), (1, 0.8), (2, 2.0)] },
    Preset { name: "Wet bass", knobs: &[(0, 500.0), (1, 0.65), (2, 1.2)] },
    Preset { name: "Bloom", knobs: &[(0, 900.0), (1, 0.25), (2, 0.3)] },
    Preset { name: "Hollow", knobs: &[(0, 1200.0), (1, 0.15), (2, 1.5), (3, 0.5)] },
];

/// The passes in the chain at Amount's most.
const STAGES: usize = 48;
/// How long Freq and Q take to follow their knobs, in frames at 48 kHz.
const SLEW: f32 = 1440.0;

/// A chain of all-passes tuned alike. Each holds the sound near Freq back a little; many of them turn a drum hit
/// into a falling chirp and give a bass a wet, vowel-like start, without making anything louder or quieter. Mixed
/// with the sound going in, the turned phase cuts notches instead.
#[derive(Debug)]
pub struct Smear {
    rate: f32,
    p: [f32; 4],
    /// Each pass's two memories, for both sides.
    z: [[Pair; 2]; STAGES],
    /// Where Freq and Q stand on their way to the knobs, and the pass's two coefficients, moving over each block.
    at: [f32; 2],
    c: [Glide; 2],
    /// Passes in use, the last of them in part; not a number before the first block.
    passes: f32,
    mix: Glide,
}

/// One all-pass on both sides.
#[inline]
fn pass(z: &mut [Pair; 2], x: Pair, c1: f32, c2: f32) -> Pair {
    let mut y = [0.0; 2];
    for ch in 0..2 {
        y[ch] = c2 * x[ch] + z[0][ch];
        z[0][ch] = c1 * (x[ch] - y[ch]) + z[1][ch];
        z[1][ch] = x[ch] - c2 * y[ch];
    }
    y
}

impl Smear {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: SMEAR_PARAMS.map(|d| d.default),
            z: [[[0.0; 2]; 2]; STAGES],
            at: [f32::NAN; 2],
            c: [Glide::default(); 2],
            passes: f32::NAN,
            mix: Glide::default(),
        }
    }

    /// Moves the count of passes towards the knob for up to `most` frames, never past a whole pass: the frames
    /// taken, the pass that is in part, and how much of it is heard at their start and end.
    fn step(&mut self, most: usize) -> (usize, usize, f32, f32) {
        let [freq, amount, q, _] = self.p;
        let want = amount * STAGES as f32;
        let from = if self.passes.is_nan() { want } else { self.passes };
        // A pass comes in from silence and rings for Q turns of Freq: it fades in over four times that, so what
        // it has not yet settled to is not heard.
        let fade = (4.0 * q / (std::f32::consts::PI * freq)).clamp(0.002, 0.02) * self.rate;
        let (stage, to) = if want > from {
            (from.floor(), want.min(from.floor() + 1.0))
        } else {
            let stage = (from.ceil() - 1.0).max(0.0);
            (stage, want.max(stage))
        };
        let frames = (((to - from).abs() * fade).ceil() as usize).clamp(1, most);
        let reach = frames as f32 / fade;
        self.passes = if (to - from).abs() <= reach { to } else { from + reach.copysign(to - from) };
        let stage = (stage as usize).min(STAGES - 1);
        if self.passes == stage as f32 && from > self.passes {
            // Faded out: it starts from silence when it is next let in.
            self.z[stage] = [[0.0; 2]; 2];
        }
        let frames = if self.passes == want { most } else { frames };
        (frames, stage, from - stage as f32, self.passes - stage as f32)
    }
}

impl Effect for Smear {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &SMEAR_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [freq, _, q, mix] = self.p;
        let n = b.left.len();
        // Freq and Q go to their knobs over a few tens of ms, by ratio: a chain this long rings out if they jump.
        let follows = 1.0 - (-(n as f32) * 48_000.0 / (SLEW * self.rate)).exp();
        let (hz, q) = if self.at[0].is_nan() {
            (freq, q)
        } else {
            (self.at[0] * (freq / self.at[0]).powf(follows), self.at[1] * (q / self.at[1]).powf(follows))
        };
        self.at = [hz, q];
        let (sin, cos) = (TAU * (hz / self.rate).min(0.45)).sin_cos();
        let alpha = sin / (2.0 * q);
        let [c1, c2] = &mut self.c;
        let (c1, c2) = (c1.to(-2.0 * cos / (1.0 + alpha), n), c2.to((1.0 - alpha) / (1.0 + alpha), n));
        let wet = self.mix.to(mix, n);
        let mut at = 0;
        while at < n {
            let (frames, stage, from, to) = self.step(n - at);
            let (whole, last) = self.z.split_at_mut(stage);
            let (last, grows) = (&mut last[0], (to - from) / frames as f32);
            // Frame by frame through the chain: a pass waits only on the one before it, not on its own last frame.
            for i in at..at + frames {
                let (c1, c2) = (c1.at(i), c2.at(i));
                let dry = [b.left[i], b.right[i]];
                let mut x = dry;
                for z in whole.iter_mut() {
                    x = pass(z, x, c1, c2);
                }
                let part = from + grows * (i + 1 - at) as f32;
                if part > 0.0 {
                    let y = pass(last, x, c1, c2);
                    x = [x[0] + (y[0] - x[0]) * part, x[1] + (y[1] - x[1]) * part];
                }
                b.left[i] = dry[0] + (x[0] - dry[0]) * wet.at(i);
                b.right[i] = dry[1] + (x[1] - dry[1]) * wet.at(i);
            }
            at += frames;
        }
    }

    fn reset(&mut self) {
        self.z = [[[0.0; 2]; 2]; STAGES];
    }

    fn tail(&self) -> usize {
        // Each pass rings for about Q turns of Freq, a low one for longest.
        (self.rate * (0.05 + self.p[1] * STAGES as f32 * self.p[2] / self.p[0])) as usize
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::MOST;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn every_frequency_stays_as_loud() {
        for hz in [40.0, 300.0, 1000.0, 9000.0] {
            let mut fx = made(EffectKind::Smear, &[(1, 1.0)]);
            let out = through(fx.as_mut(), &sine(hz, 0.5, 48_000)).0;
            assert!((level_at(&out[24_000..], hz) - 0.5).abs() < 0.002, "{hz}: {}", level_at(&out[24_000..], hz));
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_click_is_spread_out_with_all_of_its_energy() {
        let spread = |amount: f32| {
            let mut fx = made(EffectKind::Smear, &[(1, amount)]);
            let out = through(fx.as_mut(), &impulse(48_000)).0;
            (peak(&out), out.iter().map(|v| v * v).sum::<f32>())
        };
        assert_eq!(spread(0.0), (1.0, 1.0));
        let (half, full) = (spread(0.5), spread(1.0));
        assert!(half.0 < 0.75 && full.0 < half.0 && (full.1 - 1.0).abs() < 1e-3, "{half:?} {full:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_sound_at_its_frequency_comes_late() {
        // A short note at 300 Hz: where the middle of its energy lies, in ms.
        let note: Vec<f32> = sine(300.0, 0.5, 2400).iter().zip(sine(10.0, 1.0, 2400)).map(|(a, b)| a * b).collect();
        let middle = |amount: f32| {
            let mut x = vec![0.0; 24_000];
            x[..2400].copy_from_slice(&note);
            let out = through(made(EffectKind::Smear, &[(1, amount)]).as_mut(), &x).0;
            let energy: f32 = out.iter().map(|v| v * v).sum();
            out.iter().enumerate().map(|(i, v)| i as f32 * v * v).sum::<f32>() / energy / RATE * 1000.0
        };
        let (dry, half, full) = (middle(0.0), middle(0.5), middle(1.0));
        // Each pass holds its own frequency back by 4 Q over the frequency in turns: 1.5 ms here, 71 ms in all.
        assert!(
            (full - dry - 60.0).abs() < 15.0 && ((full - dry) / (half - dry) - 2.0).abs() < 0.05,
            "{dry} {half} {full}"
        );
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn amount_moves_without_a_click() {
        let mut fx = made(EffectKind::Smear, &[(0, 2000.0), (1, 0.0)]);
        let (mut l, mut r) = (sine(100.0, 0.5, 48_000), sine(100.0, 0.5, 48_000));
        for (k, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
            fx.set(1, (k as f32 / 300.0).min(1.0));
            run(fx.as_mut(), l, r, None);
        }
        // A 100 Hz sine moves by 0.0065 a frame at its steepest; a click would be a larger step.
        let step = l.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.009, "{step}");
    }
}
