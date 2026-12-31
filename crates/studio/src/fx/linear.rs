//! The parametric EQ without its phase: every frequency late by the same time, for a master or a parallel strip.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner};

use super::convolve::{Plays, SHORT, Spectra, Stage, Transform};
use super::eq::{HEARS, OUTPUT, PARAM_EQ_BAND, PARAM_EQ_BANDS, PARAM_EQ_PARAMS, Tuned};
use super::kit::{Glide, Late};
use super::{Block, Effect, MOST, store};
use crate::dsp::{db_to_gain, fast_sin};

/// The filter's length, in frames, and in the parts it is run in.
const LENGTH: usize = 4096;
const PARTS: usize = LENGTH / SHORT;
/// Frequencies worked out in one block.
const AT_ONCE: usize = 96;

/// How far a new filter has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Making {
    /// Nothing to make.
    Idle,
    /// The curve's level at each frequency, from this one on.
    Curve(usize),
    /// The curve as sound.
    Sound,
    /// That sound's parts as spectra, from this one on.
    Parts(usize),
    /// Whole, and coming in over the next part.
    Done,
}

/// [`super::ParamEq`]'s bands, knobs and curve with no phase shift: a filter 4096 frames long, 48 ms late at 48 kHz.
pub struct LinearEq {
    rate: f32,
    p: [f32; 30],
    /// The sound in parts; what is not filtered passes a filter that only waits.
    stage: Stage,
    fill: usize,
    /// The filter that plays and the one being made, side after side.
    filters: [Spectra; 2],
    making: Making,
    stale: bool,
    tuned: Tuned,
    /// The sound as late as the filtered one, for the parts that are not to be filtered.
    dry: Late,
    curve: Vec<Complex32>,
    sound: Vec<f32>,
    scratch: Vec<Complex32>,
    back: Arc<dyn ComplexToReal<f32>>,
    there: Transform,
    out: Glide,
}

impl std::fmt::Debug for LinearEq {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinearEq").field("p", &self.p).field("making", &self.making).finish_non_exhaustive()
    }
}

impl LinearEq {
    pub fn new(rate: f32) -> Self {
        let back = RealFftPlanner::<f32>::new().plan_fft_inverse(LENGTH);
        Self {
            rate,
            p: PARAM_EQ_PARAMS.map(|d| d.default),
            stage: Stage::new(SHORT, PARTS),
            fill: 0,
            filters: [0, 1].map(|_| Spectra::new(2 * PARTS, SHORT + 1)),
            making: Making::Idle,
            stale: true,
            tuned: Tuned::default(),
            dry: Late::new(LENGTH / 2 + SHORT),
            curve: back.make_input_vec(),
            sound: back.make_output_vec(),
            scratch: back.make_scratch_vec(),
            back,
            there: Transform::new(SHORT),
            out: Glide::default(),
        }
    }

    /// One step of the next filter, small enough for any block.
    fn make(&mut self) {
        self.making = match self.making {
            Making::Idle if std::mem::take(&mut self.stale) => {
                self.tuned = Tuned::new(&self.p, self.rate);
                Making::Curve(0)
            }
            Making::Curve(from) => {
                let to = (from + AT_ONCE).min(self.curve.len());
                for (k, c) in self.curve.iter_mut().enumerate().take(to).skip(from) {
                    let level = self.tuned.level(std::f64::consts::TAU * k as f64 / LENGTH as f64);
                    // Every other one turned over puts the middle of the filter in the middle of its length.
                    *c = Complex32::new(if k % 2 == 0 { level } else { -level }, 0.0);
                }
                if to == self.curve.len() { Making::Sound } else { Making::Curve(to) }
            }
            Making::Sound => {
                let _ = self.back.process_with_scratch(&mut self.curve, &mut self.sound, &mut self.scratch);
                Making::Parts(0)
            }
            Making::Parts(p) => {
                for ch in 0..2 {
                    for (i, t) in self.there.time[..SHORT].iter_mut().enumerate() {
                        let at = p * SHORT + i;
                        // A window shuts the ends; the scale is that of all three transforms.
                        let window = 0.5 + 0.5 * fast_sin(at as f32 / LENGTH as f32 - 0.25);
                        *t = self.sound[at] * window / (LENGTH * 2 * SHORT) as f32;
                    }
                    self.there.time[SHORT..].fill(0.0);
                    self.there.forward(&mut self.filters[1], 2 * p + ch);
                }
                if p + 1 == PARTS { Making::Done } else { Making::Parts(p + 1) }
            }
            now => now,
        };
    }

    /// The new filter in the old one's place.
    fn take(&mut self) {
        self.filters.swap(0, 1);
        self.making = Making::Idle;
    }

    fn part(&mut self) {
        let plays = if self.making == Making::Done { Plays::Both } else { Plays::Old };
        self.stage.hear(0);
        self.stage.hear(1);
        self.stage.multiply(0, &self.filters[0], 0..2 * PARTS);
        if plays == Plays::Both {
            self.stage.multiply(1, &self.filters[1], 0..2 * PARTS);
        }
        self.stage.sound(0, plays);
        self.stage.sound(1, plays);
        if plays == Plays::Both {
            self.take();
        }
    }
}

impl Effect for LinearEq {
    fn set(&mut self, i: usize, v: f32) {
        let before = self.p.get(i).copied();
        if store(&mut self.p, &PARAM_EQ_PARAMS, i, v) && i < PARAM_EQ_BANDS * PARAM_EQ_BAND {
            self.stale |= before != Some(self.p[i]);
        }
    }

    fn prepare(&mut self) {
        while self.stale || self.making != Making::Idle {
            self.make();
            if self.making == Making::Done {
                self.take();
            }
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        self.make();
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        let mut from = 0;
        while from < n {
            let m = (n - from).min(SHORT - self.fill);
            for (ch, x) in [&mut *b.left, &mut *b.right].into_iter().enumerate() {
                let x = &mut x[from..from + m];
                self.stage.past[ch][SHORT + self.fill..][..m].copy_from_slice(x);
                x.copy_from_slice(&self.stage.out[ch][self.fill..][..m]);
            }
            self.fill += m;
            from += m;
            if self.fill == SHORT {
                self.fill = 0;
                self.part();
            }
        }
        let gain = self.out.to(db_to_gain(self.p[OUTPUT]), n);
        let hears = self.p[HEARS].round() as u32;
        for i in 0..n {
            let (l, r, dl, dr) = (b.left[i], b.right[i], dry[0][i], dry[1][i]);
            let (m, s, dm, ds) = (0.5 * (l + r), 0.5 * (l - r), 0.5 * (dl + dr), 0.5 * (dl - dr));
            let (x, y) = match hears {
                1 => (l, dr),
                2 => (dl, r),
                3 => (m + ds, m - ds),
                4 => (dm + s, dm - s),
                _ => (l, r),
            };
            (b.left[i], b.right[i]) = (x * gain.at(i), y * gain.at(i));
        }
    }

    fn reset(&mut self) {
        self.stage.clear();
        self.dry.clear();
    }

    fn latency(&self) -> usize {
        LENGTH / 2 + SHORT
    }

    fn tail(&self) -> usize {
        LENGTH + 2 * SHORT
    }
}

#[cfg(test)]
mod tests {
    use super::super::eq::param_eq_curve;
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn it_sounds_as_drawn_and_every_frequency_is_as_late() {
        // A low cut at 90, a bell at 1 kHz, a shelf from 8 kHz up.
        let knobs = [(0, 5.0), (1, 90.0), (12, 1.0), (13, 1000.0), (14, 9.0), (25, 8000.0), (26, -6.0)];
        let mut p = PARAM_EQ_PARAMS.map(|d| d.default);
        knobs.iter().for_each(|&(i, v)| p[i] = v);
        for hz in [150.0, 1000.0, 1500.0, 12_000.0] {
            let mut fx = made(EffectKind::LinearEq, &knobs);
            let x = sine(hz, 0.25, 19_200);
            let out = through(fx.as_mut(), &x).0;
            let mut drawn = [0.0];
            param_eq_curve(&p, None, &[hz], &mut drawn);
            let gain = db_to_gain(drawn[0]);
            let late = fx.latency();
            let off = out[late + 6000..].iter().zip(&x[6000..]).fold(0.0f32, |m, (o, x)| m.max((o - x * gain).abs()));
            assert!(off < 0.25 * gain * 0.03, "{hz}: {off}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_turned_knob_comes_in_smoothly_and_the_other_side_is_left_alone() {
        let mut fx = made(EffectKind::LinearEq, &[(12, 1.0), (13, 300.0), (HEARS, 1.0)]);
        let x = sine(300.0, 0.2, 24_000);
        let _ = through(fx.as_mut(), &x);
        fx.set(14, 12.0);
        let (l, r) = through(fx.as_mut(), &x);
        assert!((level_at(&l[14_400..], 300.0) / 0.2 - db_to_gain(12.0)).abs() < 0.1);
        assert!((level_at(&r[14_400..], 300.0) / 0.2 - 1.0).abs() < 0.01);
        let step = l[2400..].windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.8 * std::f32::consts::TAU * 300.0 / RATE * 1.3, "{step}");
    }
}
