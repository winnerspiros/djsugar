//! The stereo picture of the lows, the middle and the highs, each set apart.

use super::kit::{Glide, Split};
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const IMAGER_PARAMS: [Desc; 7] = [
    desc("Low split", 30.0, 1200.0, 200.0),
    desc("High split", 400.0, 16_000.0, 4000.0),
    desc("Low width", 0.0, 2.0, 1.0),
    desc("Mid width", 0.0, 2.0, 1.0),
    desc("High width", 0.0, 2.0, 1.0),
    desc("Solo", 0.0, 3.0, 0.0),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const IMAGER_PRESETS: &[Preset] = &[
    Preset { name: "Mono bass", knobs: &[(0, 150.0), (2, 0.0)] },
    Preset { name: "Master wide", knobs: &[(0, 180.0), (1, 5000.0), (2, 0.0), (3, 1.15), (4, 1.5)] },
    Preset { name: "Airy top", knobs: &[(1, 7000.0), (4, 1.8)] },
    Preset { name: "Tight centre", knobs: &[(2, 0.0), (3, 0.7), (4, 1.0)] },
    Preset { name: "Club safe", knobs: &[(0, 250.0), (2, 0.0), (3, 0.9), (4, 1.2)] },
];

/// Width for three bands apart: lows to the centre so they play the same on any system, highs opened up, or one band
/// alone to hear where the splits lie. Only the difference between the sides is touched, so the sound in mono stays
/// what it was.
#[derive(Debug)]
pub struct Imager {
    rate: f32,
    p: [f32; 7],
    /// The low split, the high split on what is over it, and the same turn of phase for what is under.
    low: Split,
    high: Split,
    turn: Split,
    /// What each band's middle and sides are heard at.
    gains: [Glide; 6],
    out: Glide,
}

impl Imager {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            rate,
            p: IMAGER_PARAMS.map(|d| d.default),
            low: Split::default(),
            high: Split::default(),
            turn: Split::default(),
            gains: [Glide::default(); 6],
            out: Glide::default(),
        };
        fx.tune();
        fx
    }

    fn tune(&mut self) {
        let low = self.p[0];
        // The bands keep their order however the knobs stand.
        let high = self.p[1].max(low * 1.5);
        self.low.set(low, self.rate);
        self.high.set(high, self.rate);
        self.turn.set(high, self.rate);
    }
}

impl Effect for Imager {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &IMAGER_PARAMS, i, v) && i < 2 {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let solo = self.p[5].round() as usize;
        let heard = |band: usize| if solo == 0 || solo == band + 1 { 1.0 } else { 0.0 };
        let ramps: [_; 6] = std::array::from_fn(|k| {
            let (band, sides) = (k / 2, k % 2 == 1);
            self.gains[k].to(if sides { heard(band) * self.p[2 + band] } else { heard(band) }, n)
        });
        let out = self.out.to(db_to_gain(self.p[6]), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            // The middle goes the same way as the sides, to stay in step with them.
            let (under, over) = self.low.run([0.5 * (*l + *r), 0.5 * (*l - *r)]);
            let (mid, top) = self.high.run(over);
            let bands = [self.turn.turn(under), mid, top];
            let (mut m, mut s) = (0.0, 0.0);
            for (band, x) in bands.iter().enumerate() {
                m += x[0] * ramps[2 * band].at(i);
                s += x[1] * ramps[2 * band + 1].at(i);
            }
            (*l, *r) = ((m + s) * out.at(i), (m - s) * out.at(i));
        }
    }

    fn reset(&mut self) {
        for s in [&mut self.low, &mut self.high, &mut self.turn] {
            s.clear();
        }
    }

    fn tail(&self) -> usize {
        (self.rate * 0.1) as usize
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A sine on the left only: what comes out on each side.
    fn left_only(hz: f32, knobs: &[(usize, f32)]) -> (f32, f32) {
        let mut fx = made(EffectKind::Imager, knobs);
        let (mut l, mut r) = (sine(hz, 0.5, 24_000), vec![0.0; 24_000]);
        run(fx.as_mut(), &mut l, &mut r, None);
        (level_at(&l[12_000..], hz), level_at(&r[12_000..], hz))
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn untouched_every_frequency_keeps_its_level_and_its_side() {
        for hz in [50.0, 200.0, 900.0, 4000.0, 12_000.0] {
            let (l, r) = left_only(hz, &[]);
            assert!((l - 0.5).abs() < 0.005 && r < 0.005, "{hz}: {l} {r}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn each_band_has_its_own_width() {
        let knobs = [(2, 0.0), (4, 2.0)];
        let (l, r) = left_only(50.0, &knobs);
        assert!((l - 0.25).abs() < 0.005 && (r - 0.25).abs() < 0.005, "lows in the centre: {l} {r}");
        let (l, r) = left_only(900.0, &knobs);
        assert!((l - 0.5).abs() < 0.005 && r < 0.005, "the middle as it was: {l} {r}");
        let (l, r) = left_only(12_000.0, &knobs);
        assert!((l - 0.75).abs() < 0.01 && (r - 0.25).abs() < 0.01, "highs twice as wide: {l} {r}");
        // The splits follow their knobs, and the high one never goes under the low one.
        let (l, r) = left_only(300.0, &[(0, 1200.0), (1, 400.0), (2, 0.0)]);
        assert!((l - r).abs() < 0.03, "{l} {r}");
        let (l, r) = left_only(9000.0, &[(0, 1200.0), (1, 400.0), (4, 0.0)]);
        assert!((l - r).abs() < 0.03, "{l} {r}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn solo_plays_one_band_and_mono_is_never_changed() {
        let (low, _) = left_only(50.0, &[(5, 3.0)]);
        let (high, _) = left_only(12_000.0, &[(5, 3.0)]);
        assert!(low < 0.001 && (high - 0.5).abs() < 0.005, "{low} {high}");
        let (mut plain, mut wide) =
            (made(EffectKind::Imager, &[]), made(EffectKind::Imager, &[(2, 0.0), (3, 2.0), (4, 0.3)]));
        let x: Vec<f32> = sine(90.0, 0.3, 9600).iter().zip(sine(2500.0, 0.3, 9600)).map(|(a, b)| a + b).collect();
        let (a, b) = (through(plain.as_mut(), &x), through(wide.as_mut(), &x));
        assert!(a == b && a.0 == a.1);
    }
}
