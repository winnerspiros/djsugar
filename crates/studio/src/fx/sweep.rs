//! The DJ's filter: one knob that takes the highs away to one side and the lows to the other.

use super::kit::Glide;
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::Svf;
use crate::param::{Desc, desc};

pub const SWEEP_PARAMS: [Desc; 3] =
    [desc("Sweep", -1.0, 1.0, 0.0), desc("Resonance", 0.0, 1.0, 0.35), desc("Slope", 0.0, 1.0, 1.0)];

pub(super) const SWEEP_PRESETS: &[Preset] = &[
    Preset { name: "Under water", knobs: &[(0, -0.7)] },
    Preset { name: "Thin air", knobs: &[(0, 0.6)] },
    Preset { name: "Whistling", knobs: &[(0, -0.5), (1, 0.85)] },
    Preset { name: "Gentle", knobs: &[(0, -0.4), (1, 0.1), (2, 0.0)] },
];

/// Where the low pass ends up with the knob all the way left, and the high pass all the way right, in Hz.
const LOWEST: f32 = 80.0;
const HIGHEST: f32 = 8000.0;
/// The part of the knob's travel round the middle over which the filter comes in.
const REST: f32 = 0.04;
/// Frames between two settings of the filter while the knob moves: short enough that a sweep is one glide.
const STEP: usize = 16;

/// In the middle it does nothing. To the left a low pass closes from the top of hearing down to a rumble, to the
/// right a high pass opens from the bottom up to a hiss, each with a resonance that sings as it goes: the move every
/// DJ mixer has under one knob, for a build, a break, or a way out of a part.
#[derive(Debug)]
pub struct Sweep {
    rate: f32,
    p: [f32; 3],
    filters: [Svf; 2],
    /// Which side of the middle the knob was on.
    low: bool,
    knob: Glide,
}

impl Sweep {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: SWEEP_PARAMS.map(|d| d.default),
            filters: [Svf::default(); 2],
            low: false,
            knob: Glide::default(),
        }
    }
}

impl Effect for Sweep {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &SWEEP_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [sweep, resonance, slope] = self.p;
        let n = b.left.len();
        let knob = self.knob.to(sweep, n);
        if sweep == 0.0 && knob.is_silent() {
            return;
        }
        let steep = slope >= 0.5;
        // Two in a row each ring half as much, so the peak is the same either way.
        let rings = 0.3 + 0.63 * resonance * if steep { 0.8 } else { 1.0 };
        let mut from = 0;
        while from < n {
            let to = (from + STEP).min(n);
            let at = knob.at(to - 1);
            let (far, low) = (at.abs(), at < 0.0);
            if low != self.low {
                // Through the middle the other filter takes over, from rest: what one held is no use to the other.
                self.low = low;
                self.filters.iter_mut().for_each(Svf::reset);
            }
            let hz = if low { 20_000.0 * (LOWEST / 20_000.0).powf(far) } else { 20.0 * (HIGHEST / 20.0).powf(far) };
            let share = (far / REST).min(1.0);
            for f in &mut self.filters {
                f.set(hz, rings, self.rate);
            }
            for (ch, x) in [&mut *b.left, &mut *b.right].into_iter().enumerate() {
                for x in &mut x[from..to] {
                    let pick = |f: &mut Svf, x: f32| {
                        let out = f.run(ch, x);
                        if low { out.low } else { out.high }
                    };
                    let [first, second] = &mut self.filters;
                    let once = pick(first, *x);
                    // The second runs either way, so it is ready when Slope is turned.
                    let twice = pick(second, once);
                    *x += (if steep { twice } else { once } - *x) * share;
                }
            }
            from = to;
        }
    }

    fn reset(&mut self) {
        self.filters.iter_mut().for_each(Svf::reset);
    }

    fn tail(&self) -> usize {
        (self.rate * 0.2) as usize
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::MOST;
    use crate::fx::testkit::*;

    /// What a sine at `hz` comes out at, for one that went in at 0.5.
    fn level(hz: f32, knobs: &[(usize, f32)]) -> f32 {
        let out = through(made(EffectKind::Sweep, knobs).as_mut(), &sine(hz, 0.5, 24_000)).0;
        level_at(&out[12_000..], hz)
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn left_takes_the_highs_and_right_the_lows_and_the_middle_nothing() {
        let x = sine(1000.0, 0.5, 4800);
        assert_eq!(through(made(EffectKind::Sweep, &[]).as_mut(), &x).0, x);
        let (low, high) = (level(20.0, &[(0, -1.0), (1, 0.0)]), level(5000.0, &[(0, -1.0), (1, 0.0)]));
        assert!((low - 0.5).abs() < 0.05 && high < 1e-4, "{low} {high}");
        let (low, high) = (level(200.0, &[(0, 1.0), (1, 0.0)]), level(15_000.0, &[(0, 1.0), (1, 0.0)]));
        assert!(low < 1e-4 && (high - 0.5).abs() < 0.05, "{low} {high}");
        // Half way left the low pass stands at 1265 Hz: an octave over it, 24 dB down, or 12 with the gentle slope.
        let (steep, gentle) = (level(2530.0, &[(0, -0.5), (1, 0.0)]), level(2530.0, &[(0, -0.5), (1, 0.0), (2, 0.0)]));
        assert!((steep / 0.5 - 0.063).abs() < 0.03 && (gentle / 0.5 - 0.25).abs() < 0.08, "{steep} {gentle}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn resonance_sings_at_the_edge_as_loud_on_either_slope() {
        for slope in [0.0, 1.0] {
            let (plain, sung) =
                (level(1265.0, &[(0, -0.5), (1, 0.0), (2, slope)]), level(1265.0, &[(0, -0.5), (1, 1.0), (2, slope)]));
            assert!(sung > 3.0 * plain && sung < 6.0, "{slope}: {plain} {sung}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_whole_sweep_is_one_glide() {
        let mut fx = made(EffectKind::Sweep, &[(1, 0.0)]);
        let (mut l, mut r) = (sine(300.0, 0.5, 48_000), sine(300.0, 0.5, 48_000));
        for (k, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
            fx.set(0, k as f32 / 375.0 - 1.0);
            run(fx.as_mut(), l, r, None);
        }
        // A 300 Hz sine at 0.5 moves by 0.02 a frame at its steepest.
        let step = l.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.03 && peak(&l[20_000..28_000]) > 0.4 && peak(&l[..2000]) < 0.1, "{step}");
    }
}
