//! A hand on the fader: the level is ridden to where it should be, without squeezing the sound.

use super::kit::Pole;
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::{coef, db_to_gain, fast_db_to_gain, fast_log2};
use crate::param::{Desc, desc};

pub const RIDER_PARAMS: [Desc; 4] = [
    desc("Target output", -40.0, 0.0, -18.0),
    desc("Range", 0.0, 24.0, 9.0),
    desc("Speed", 20.0, 2000.0, 300.0),
    desc("Floor", -80.0, -20.0, -50.0),
];

pub(super) const RIDER_PRESETS: &[Preset] = &[
    Preset { name: "Voice", knobs: &[] },
    Preset { name: "Podcast", knobs: &[(0, -16.0), (1, 12.0), (2, 500.0), (3, -45.0)] },
    Preset { name: "Gentle", knobs: &[(1, 4.0), (2, 800.0)] },
    Preset { name: "Even bass", knobs: &[(0, -14.0), (1, 6.0), (2, 150.0)] },
    Preset { name: "Quick", knobs: &[(1, 6.0), (2, 60.0)] },
];

/// How long the loudness is taken over, in ms: a syllable, not a single wave.
const LISTENS_MS: f32 = 50.0;

/// What an engineer does with a vocal before any compressor: turns it up where it is quiet and down where it is loud,
/// slowly, so every word sits at the same level and none of them is squeezed. It moves by Range at most, and under
/// Floor, between the words, it holds still instead of turning the room's noise up.
#[derive(Debug)]
pub struct Rider {
    rate: f32,
    p: [f32; 4],
    /// Rumble is not what a voice is heard by.
    hears: Pole,
    /// The mean square of what it hears, over a syllable and over a moment, and where the fader is, in dB.
    power: f32,
    quick: f32,
    gain: f32,
}

impl Rider {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            rate,
            p: RIDER_PARAMS.map(|d| d.default),
            hears: Pole::default(),
            power: 0.0,
            quick: 0.0,
            gain: 0.0,
        };
        fx.hears.set(90.0, rate);
        fx
    }
}

impl Effect for Rider {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &RIDER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [target, range, speed, floor] = self.p;
        let (listens, rides) = (1.0 - coef(LISTENS_MS, self.rate), 1.0 - coef(speed, self.rate));
        let glances = 1.0 - coef(0.1 * LISTENS_MS, self.rate);
        let floor = db_to_gain(floor).powi(2);
        // A power's logarithm to base two, to dB.
        const DB: f32 = 10.0 * std::f32::consts::LOG10_2;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let x = self.hears.high([*l, *r]);
            let now = 0.5 * (x[0] * x[0] + x[1] * x[1]);
            self.power += (now - self.power) * listens;
            self.quick += (now - self.quick) * glances;
            // A word dying away is not a quiet word: while the sound falls off the fader waits.
            if self.power > floor && self.quick > 0.25 * self.power {
                let want = (target - DB * fast_log2(self.power)).clamp(-range, range);
                self.gain += (want - self.gain) * rides;
            }
            // The knob may have been turned in since.
            self.gain = self.gain.clamp(-range, range);
            let g = fast_db_to_gain(self.gain);
            (*l, *r) = (*l * g, *r * g);
        }
    }

    fn reset(&mut self) {
        self.hears.clear();
        (self.power, self.quick, self.gain) = (0.0, 0.0, 0.0);
    }

    fn tail(&self) -> usize {
        0
    }

    fn reduction(&self) -> f32 {
        self.gain.min(0.0)
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// The level a sine comes out at once the fader has settled, for one that went in at `amp`.
    fn settled(amp: f32, knobs: &[(usize, f32)]) -> f32 {
        let out = through(made(EffectKind::Rider, knobs).as_mut(), &sine(440.0, amp, 144_000)).0;
        level_at(&out[120_000..], 440.0)
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn quiet_and_loud_come_out_at_the_target_as_far_as_the_range_goes() {
        // -18 dB is a sine of 0.178.
        let want = 10f32.powf(-18.0 / 20.0) * std::f32::consts::SQRT_2;
        for amp in [0.08, 0.178, 0.4] {
            assert!((settled(amp, &[]) / want - 1.0).abs() < 0.04, "{amp}: {}", settled(amp, &[]));
        }
        // 0.9 is 14 dB over and 0.01 is 25 dB under: each is moved by the 9 dB of the range and no more.
        let nine = 10f32.powf(9.0 / 20.0);
        assert!(
            (settled(0.9, &[]) / (0.9 / nine) - 1.0).abs() < 0.01
                && (settled(0.01, &[]) / (0.01 * nine) - 1.0).abs() < 0.01
        );
        assert!((settled(0.4, &[(1, 0.0)]) - 0.4).abs() < 1e-3, "no range, no riding");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn it_rides_at_its_speed_and_holds_still_under_the_floor() {
        let mut fx = made(EffectKind::Rider, &[(1, 12.0), (2, 100.0)]);
        // A loud word: 10 dB over the target. After three times the speed nearly all of it is taken back.
        let out = through(fx.as_mut(), &sine(440.0, 0.56, 24_000)).0;
        assert!(peak(&out[..960]) > 0.5 && (peak(&out[19_200..]) - 0.178).abs() < 0.02, "{}", peak(&out[19_200..]));
        assert!((fx.reduction() + 10.0).abs() < 0.5, "{}", fx.reduction());
        // Then only the room, far under the floor: the fader stays where the word left it.
        let room = through(fx.as_mut(), &sine(440.0, 0.0005, 96_000)).0;
        assert!(
            (peak(&room[90_000..]) / 0.0005 - 0.33).abs() < 0.04 && (fx.reduction() + 10.0).abs() < 1.0,
            "{}",
            fx.reduction()
        );
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_shape_of_the_sound_is_left_alone() {
        // A steady note comes out a steady note: nothing is squeezed wave by wave.
        let out = through(made(EffectKind::Rider, &[]).as_mut(), &sine(110.0, 0.5, 144_000)).0;
        let end = &out[120_000..];
        let (first, third) = (level_at(end, 110.0), level_at(end, 330.0));
        assert!(third < 0.002 * first, "{first} {third}");
    }
}
