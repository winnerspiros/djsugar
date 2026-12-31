//! A leveler in the manner of the old optical ones: two knobs, a soft grip, and a release that remembers.

use super::kit::{Glide, mix};
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::{coef, db_to_gain, fast_db_to_gain, fast_gain_to_db};
use crate::param::{Desc, desc};

pub const OPTO_PARAMS: [Desc; 4] = [
    desc("Peak reduction", 0.0, 1.0, 0.4),
    desc("Gain", 0.0, 24.0, 4.0),
    desc("Limit", 0.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

pub(super) const OPTO_PRESETS: &[Preset] = &[
    Preset { name: "Vocal level", knobs: &[(0, 0.45), (1, 6.0)] },
    Preset { name: "Gentle", knobs: &[(0, 0.25), (1, 2.5)] },
    Preset { name: "Bass glue", knobs: &[(0, 0.55), (1, 7.0)] },
    Preset { name: "Limit", knobs: &[(0, 0.5), (1, 6.0), (2, 1.0)] },
    Preset { name: "Beside the take", knobs: &[(0, 0.75), (1, 10.0), (3, 0.5)] },
];

/// The level Peak reduction at its most starts at, in dB under full; at nothing it starts over full, knee and all.
const DEEPEST: f32 = 48.0;
/// The knee, in dB: the grip comes on over this much.
const KNEE: f32 = 10.0;
/// How quickly the light comes on and goes out, in ms, and how slowly the cell behind it fills and empties.
const LIGHT: (f32, f32) = (10.0, 60.0);
const CELL: (f32, f32) = (1500.0, 3000.0);
/// How much of a long reduction the cell holds on to once the sound has gone quiet.
const HOLDS: f32 = 0.6;
/// A reduction too small to hear, in dB.
const QUIET: f32 = 1e-4;

/// Turn Peak reduction until the meter moves and Gain until it is as loud as before: that is all of it. The grip is
/// gentle, three to one, or ten to one with Limit. A short peak is over at once; after a long loud stretch part of the
/// reduction lets go over seconds, so a voice is evened out without the breaths between its lines coming up.
#[derive(Debug)]
pub struct Opto {
    rate: f32,
    p: [f32; 4],
    /// The level as the light sees it: each peak, falling off until the next.
    level: f32,
    /// The reduction the light asks for and the one the cell remembers, in dB.
    light: f32,
    cell: f32,
    gain: Glide,
    wet: Glide,
    reduction: f32,
}

impl Opto {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: OPTO_PARAMS.map(|d| d.default),
            level: 0.0,
            light: 0.0,
            cell: 0.0,
            gain: Glide::default(),
            wet: Glide::default(),
            reduction: 0.0,
        }
    }
}

impl Effect for Opto {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &OPTO_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [amount, gain, limit, wet] = self.p;
        let n = b.left.len();
        let (threshold, keeps) = (0.5 * KNEE - DEEPEST * amount, if limit >= 0.5 { 0.9 } else { 2.0 / 3.0 });
        let light = (1.0 - coef(LIGHT.0, self.rate), 1.0 - coef(LIGHT.1, self.rate));
        let cell = (1.0 - coef(CELL.0, self.rate), 1.0 - coef(CELL.1, self.rate));
        // Long enough to see a bass note as one level, not as each of its waves.
        let falls = coef(20.0, self.rate);
        let (gain, wet) = (self.gain.to(db_to_gain(gain), n), self.wet.to(wet, n));
        // The foot of the knee: under it nothing comes off, and nothing is worked out.
        let foot = db_to_gain(threshold - 0.5 * KNEE);
        let mut most = 0.0f32;
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            self.level = l.abs().max(r.abs()).max(self.level * falls);
            let want = if self.level > foot {
                let over = fast_gain_to_db(self.level) - threshold;
                // All of it above the knee, and a curve up to there.
                keeps * if over >= 0.5 * KNEE { over } else { (over + 0.5 * KNEE).powi(2) / (2.0 * KNEE) }
            } else {
                0.0
            };
            self.light += (want - self.light) * if want > self.light { light.0 } else { light.1 };
            let fills = HOLDS * self.light;
            self.cell += (fills - self.cell) * if fills > self.cell { cell.0 } else { cell.1 };
            let down = self.light.max(self.cell);
            most = most.max(down);
            let mut g = gain.at(i);
            if down > QUIET {
                g *= fast_db_to_gain(-down);
            } else {
                // Let go of for good, so silence is not worked on in numbers too small to hear.
                (self.light, self.cell, self.level) = (0.0, 0.0, self.level.max(1e-9));
            }
            (*l, *r) = (mix(*l, *l * g, wet.at(i)), mix(*r, *r * g, wet.at(i)));
        }
        self.reduction = -most;
    }

    fn reset(&mut self) {
        (self.level, self.light, self.cell, self.reduction) = (0.0, 0.0, 0.0, 0.0);
    }

    fn tail(&self) -> usize {
        0
    }

    fn reduction(&self) -> f32 {
        self.reduction
    }
}

#[cfg(test)]
mod tests {
    use crate::dsp::gain_to_db;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// No gain after it, so what comes out shows the reduction alone.
    const BARE: (usize, f32) = (1, 0.0);

    /// What a full-scale sine comes out at once the leveler has settled, in dB.
    fn settled(knobs: &[(usize, f32)]) -> f32 {
        let out = through(made(EffectKind::Opto, &[&[BARE], knobs].concat()).as_mut(), &sine(1000.0, 1.0, 480_000)).0;
        gain_to_db(peak(&out[470_000..]))
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_grip_is_three_to_one_or_ten_with_limit() {
        // Half way round starts 19 dB under full: two thirds of that comes off, or nine tenths.
        assert!((settled(&[(0, 0.5)]) + 12.67).abs() < 0.5, "{}", settled(&[(0, 0.5)]));
        assert!((settled(&[(0, 0.5), (2, 1.0)]) + 17.1).abs() < 0.5);
        assert!(settled(&[(0, 0.0)]).abs() < 0.01, "with no reduction nothing comes off");
        // Gain is added after, and half Mix is half of each.
        assert!((settled(&[(0, 0.5), (1, 6.0)]) + 6.67).abs() < 0.5);
        let beside = 20.0 * (0.5 * (1.0 + 10f32.powf(-12.67 / 20.0))).log10();
        assert!((settled(&[(0, 0.5), (3, 0.5)]) - beside).abs() < 0.3);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn after_a_peak_it_is_back_at_once_and_after_a_long_stretch_only_in_part() {
        // A loud stretch of `loud` frames, then a quiet tone: how far down that tone is 0.25 s and 8 s on, in dB.
        let after = |loud: usize| {
            let mut x = sine(1000.0, 0.01, 720_000);
            x[..loud].copy_from_slice(&sine(1000.0, 1.0, loud));
            let mut fx = made(EffectKind::Opto, &[BARE, (0, 0.5)]);
            let out = through(fx.as_mut(), &x).0;
            let at = |frames: usize| gain_to_db(peak(&out[loud + frames..][..960]) / 0.01);
            (at(12_000), at(384_000))
        };
        let (peak_soon, _) = after(2400);
        let (long_soon, long_late) = after(240_000);
        assert!(peak_soon > -1.5, "a peak of 50 ms is forgotten: {peak_soon}");
        // Of 12.7 dB, about six tenths are still held a quarter of a second on, and let go over the seconds after.
        assert!((-8.5..-5.0).contains(&long_soon) && long_late > -1.0, "{long_soon} {long_late}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_meter_shows_what_comes_off() {
        let mut fx = made(EffectKind::Opto, &[(0, 0.5)]);
        let _ = through(fx.as_mut(), &sine(1000.0, 1.0, 96_000));
        assert!((fx.reduction() + 12.67).abs() < 0.5, "{}", fx.reduction());
    }
}
