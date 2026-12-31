//! The pump of a kick on the sidechain, without the kick: the level dips on every beat and comes back.

use super::kit::{Glide, Split, Turn};
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::{fast_exp2, fast_gain_to_db, fast_log2, fast_sin};
use crate::param::{Desc, desc};

pub const PUMP_PARAMS: [Desc; 7] = [
    desc("Beats", 0.125, 4.0, 1.0),
    desc("Depth", 0.0, 1.0, 0.8),
    desc("Fall", 0.0, 0.3, 0.03),
    desc("Hold", 0.0, 0.5, 0.05),
    desc("Curve", -1.0, 1.0, -0.3),
    desc("Offset", -0.5, 0.5, 0.0),
    desc("Below", 40.0, 20_000.0, 20_000.0),
];

pub(super) const PUMP_PRESETS: &[Preset] = &[
    Preset { name: "Every beat", knobs: &[] },
    Preset { name: "Subtle", knobs: &[(1, 0.35), (4, 0.0)] },
    Preset { name: "Eighths", knobs: &[(0, 0.5), (1, 0.7)] },
    Preset { name: "Bass only", knobs: &[(1, 1.0), (6, 180.0)] },
    Preset { name: "Slow swell", knobs: &[(0, 2.0), (1, 1.0), (3, 0.0), (4, 0.7)] },
    Preset { name: "Chopped", knobs: &[(0, 0.5), (1, 1.0), (2, 0.01), (3, 0.45), (4, -0.8)] },
    Preset { name: "Off the beat", knobs: &[(1, 0.9), (5, 0.5)] },
];

/// The least time the level takes to fall, in ms, so the dip never clicks.
const QUICKEST: f32 = 1.5;

/// What a compressor keyed by the kick does to a pad or a bass, drawn instead of keyed: on every beat the level
/// falls by Depth, is held, and comes back along a curve. It follows the song's beat, so it needs no kick and no
/// routing, and with Below it dips only the lows and leaves the top alone.
#[derive(Debug)]
pub struct Pump {
    rate: f32,
    p: [f32; 7],
    turn: Turn,
    split: Split,
    depth: Glide,
    /// The lowest the level was in the last block.
    least: f32,
}

impl Pump {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            rate,
            p: PUMP_PARAMS.map(|d| d.default),
            turn: Turn::default(),
            split: Split::default(),
            depth: Glide::default(),
            least: 1.0,
        };
        fx.split.set(fx.p[6], rate);
        fx
    }
}

/// How far down the level is at `at` of a cycle, 0 to 1: falling over `fall`, held for `hold`, then back along
/// `power` (1 a straight line, more stays down longer, less comes back at once).
#[inline]
fn dip(at: f32, fall: f32, hold: f32, power: f32) -> f32 {
    if at < fall {
        // A quarter turn of a sine: it sets off at full speed and lands softly.
        fast_sin(0.25 * at / fall)
    } else if at < fall + hold {
        1.0
    } else {
        let back = (at - fall - hold) / (1.0 - fall - hold);
        1.0 - fast_exp2(power * fast_log2(back.max(1e-6)))
    }
}

impl Effect for Pump {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &PUMP_PARAMS, i, v) && i == 6 {
            self.split.set(self.p[6], self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [beats, depth, fall, hold, curve, offset, below] = self.p;
        let n = b.left.len();
        // With no tempo to follow it pumps as at 120.
        let phase = self.turn.over(2.0 / beats, beats, &b.transport, n, self.rate);
        let depth = self.depth.to(depth, n);
        let cycle = if b.transport.bpm > 0.0 { beats * 60.0 / b.transport.bpm as f32 } else { beats * 0.5 };
        let fall = fall.max(QUICKEST * 0.001 / cycle).min(0.5);
        let (power, whole) = (fast_exp2(2.0 * curve), below >= PUMP_PARAMS[6].max);
        let mut least = 1.0f32;
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            let at = phase.at(i) + offset + 1.0;
            let gain = 1.0 - depth.at(i) * dip(at - at.floor(), fall, hold, power);
            least = least.min(gain);
            if whole {
                (*l, *r) = (*l * gain, *r * gain);
            } else {
                let (low, high) = self.split.run([*l, *r]);
                (*l, *r) = (low[0] * gain + high[0], low[1] * gain + high[1]);
            }
        }
        self.least = least;
    }

    fn reset(&mut self) {
        self.split.clear();
    }

    fn tail(&self) -> usize {
        (self.rate * 0.05) as usize
    }

    fn reduction(&self) -> f32 {
        fast_gain_to_db(self.least.max(1e-3)).min(0.0)
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A steady level through a pump: at 120 BPM a beat is 24000 frames.
    fn steady(knobs: &[(usize, f32)]) -> Vec<f32> {
        through(made(EffectKind::Pump, knobs).as_mut(), &vec![1.0; 72_000]).0
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_level_dips_on_every_beat_and_is_back_before_the_next() {
        let out = steady(&[]);
        for beat in [24_000, 48_000] {
            // Down by Depth once it has fallen (3% of the beat) and while it is held (5% more), whole again at the end.
            assert!(
                (out[beat + 1000] - 0.2).abs() < 1e-3 && (out[beat - 1] - 1.0).abs() < 1e-3,
                "{}",
                out[beat + 1000]
            );
            assert!(out[beat + 6000] > 0.3 && out[beat + 6000] < out[beat + 12_000]);
        }
        let step = out.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.004, "no click: {step}");
        let eighths = steady(&[(0, 0.5), (5, 0.5)]);
        assert!((eighths[6000 + 600] - 0.2).abs() < 1e-3 && (eighths[5990] - 1.0).abs() < 2e-3, "{}", eighths[6600]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn curve_and_hold_shape_the_way_back_and_the_meter_shows_the_dip() {
        let (soon, late) = (steady(&[(4, -1.0)]), steady(&[(4, 1.0)]));
        assert!(soon[36_000] > 0.8 && late[36_000] < 0.3, "{} {}", soon[36_000], late[36_000]);
        let held = steady(&[(1, 1.0), (3, 0.5)]);
        assert!(held[24_000 + 12_000] == 0.0 && held[47_999] > 0.99);
        let mut fx = made(EffectKind::Pump, &[(1, 0.9)]);
        let _ = through(fx.as_mut(), &vec![1.0; 1920]);
        assert!((fx.reduction() + 20.0).abs() < 0.2, "{}", fx.reduction());
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn below_dips_only_the_lows() {
        let level = |hz: f32| {
            let knobs = [(1, 1.0), (3, 0.5), (6, 300.0)];
            let out = through(made(EffectKind::Pump, &knobs).as_mut(), &sine(hz, 0.5, 48_000)).0;
            level_at(&out[26_000..35_000], hz)
        };
        assert!(level(50.0) < 0.01 && (level(4000.0) - 0.5).abs() < 0.01, "{} {}", level(50.0), level(4000.0));
    }
}
