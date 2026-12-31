//! Mains hum taken out: a narrow notch on the mains frequency and on each of its overtones.

use super::kit::Pair;
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const DEHUM_PARAMS: [Desc; 5] = [
    desc("Mains", 0.0, 1.0, 0.0),
    desc("Fine cents", -50.0, 50.0, 0.0),
    desc("Notches below", 60.0, 960.0, 360.0),
    desc("Range", 6.0, 60.0, 40.0),
    desc("Notch Q", 5.0, 80.0, 30.0),
];

pub(super) const DEHUM_PRESETS: &[Preset] = &[
    Preset { name: "50 Hz mains", knobs: &[] },
    Preset { name: "60 Hz mains", knobs: &[(0, 1.0), (2, 430.0)] },
    Preset { name: "Buzz, 50 Hz", knobs: &[(2, 960.0), (3, 50.0)] },
    Preset { name: "Buzz, 60 Hz", knobs: &[(0, 1.0), (2, 960.0), (3, 50.0)] },
    Preset { name: "Gentle", knobs: &[(2, 160.0), (3, 18.0), (4, 15.0)] },
];

/// The most notches: sixteen overtones reach 800 Hz on 50 Hz mains and 960 Hz on 60.
const NOTCHES: usize = 16;

/// One notch on both sides: a state-variable filter, which stays exact at a few tens of Hz where a notch as narrow
/// as this is beyond what a plain second-order one can hold.
#[derive(Clone, Copy, Debug, Default)]
struct Notch {
    g: f32,
    k: f32,
    d: f32,
    s: [Pair; 2],
}

impl Notch {
    fn set(&mut self, hz: f32, q: f32, rate: f32) {
        self.g = (std::f32::consts::PI * hz / rate).tan();
        self.k = 1.0 / q;
        self.d = 1.0 / (1.0 + self.g * (self.g + self.k));
    }

    /// Takes `share` of what rings at its frequency out of `x`.
    #[inline]
    fn run(&mut self, x: &mut Pair, share: f32) {
        for ch in 0..2 {
            let [s1, s2] = [self.s[0][ch], self.s[1][ch]];
            let high = (x[ch] - (self.g + self.k) * s1 - s2) * self.d;
            let band = self.g * high + s1;
            let low = self.g * band + s2;
            (self.s[0][ch], self.s[1][ch]) = (self.g * high + band, self.g * band + low);
            x[ch] -= share * self.k * band;
        }
    }
}

/// The hum of a guitar pickup, a ground loop or a cheap power supply sits on the mains frequency and its overtones
/// and nowhere else, so a notch on each takes it out and leaves the music between them. Every notch is as many Hz
/// wide; Fine follows a mains that runs a little off.
#[derive(Debug)]
pub struct Dehum {
    rate: f32,
    p: [f32; 5],
    notches: [Notch; NOTCHES],
    /// How many of them lie under the knob and under what the rate can carry.
    used: usize,
}

impl Dehum {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self { rate, p: DEHUM_PARAMS.map(|d| d.default), notches: [Notch::default(); NOTCHES], used: 0 };
        fx.tune();
        fx
    }

    fn tune(&mut self) {
        let [mains, cents, below, _, q] = self.p;
        let hum = if mains < 0.5 { 50.0 } else { 60.0 } * (cents / 1200.0).exp2();
        self.used = 0;
        for (k, notch) in self.notches.iter_mut().enumerate() {
            let (times, hz) = ((k + 1) as f32, hum * (k + 1) as f32);
            // The mains itself is always taken; an overtone if it lies under the knob.
            if (k > 0 && hz > below) || hz > 0.45 * self.rate {
                break;
            }
            notch.set(hz, q * times, self.rate);
            self.used = k + 1;
        }
        // One that is let back in starts from silence, not from what it last held.
        self.notches[self.used..].iter_mut().for_each(|n| n.s = [[0.0; 2]; 2]);
    }
}

impl Effect for Dehum {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &DEHUM_PARAMS, i, v) && i != 3 {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        // A notch all the way down, and as much of it as Range asks for: what lies beside it is hardly touched.
        let share = 1.0 - db_to_gain(-self.p[3]);
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let mut x = [*l, *r];
            for notch in &mut self.notches[..self.used] {
                notch.run(&mut x, share);
            }
            (*l, *r) = (x[0], x[1]);
        }
    }

    fn reset(&mut self) {
        self.notches.iter_mut().for_each(|n| n.s = [[0.0; 2]; 2]);
    }

    fn tail(&self) -> usize {
        // The narrowest notch rings for about Q turns of the mains.
        (self.rate * self.p[4] / 50.0) as usize
    }
}

#[cfg(test)]
mod tests {
    use crate::dsp::gain_to_db;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// What a sine at `hz` gains through it, in dB.
    fn gain(hz: f32, knobs: &[(usize, f32)]) -> f32 {
        let out = through(made(EffectKind::Dehum, knobs).as_mut(), &sine(hz, 0.25, 96_000)).0;
        gain_to_db(level_at(&out[48_000..], hz) / 0.25)
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_hum_and_its_overtones_go_and_the_notes_between_stay() {
        for hum in [50.0, 150.0, 350.0] {
            assert!(gain(hum, &[]) < -35.0, "{hum}: {}", gain(hum, &[]));
        }
        // An overtone over the knob is left, and so is everything between the notches.
        for note in [82.4, 110.0, 400.0, 440.0, 2000.0] {
            assert!(gain(note, &[]).abs() < 0.25, "{note}: {}", gain(note, &[]));
        }
        assert!(gain(60.0, &[]).abs() < 0.5 && gain(60.0, &[(0, 1.0)]) < -35.0 && gain(50.0, &[(0, 1.0)]).abs() < 0.5);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_knobs_set_how_far_how_deep_and_where() {
        assert!(gain(800.0, &[(2, 960.0)]) < -35.0 && gain(800.0, &[(2, 700.0)]).abs() < 0.25);
        assert!((gain(100.0, &[(3, 12.0)]) + 12.0).abs() < 0.5);
        // 30 cents sharp, 50 Hz mains hums at 50.87 Hz.
        let fine = [(1, 30.0)];
        assert!(
            gain(50.874, &fine) < -35.0 && gain(50.0, &fine) > -6.0,
            "{} {}",
            gain(50.874, &fine),
            gain(50.0, &fine)
        );
        // A wider notch takes more of what lies beside the hum.
        assert!(gain(52.0, &[(4, 5.0)]) < gain(52.0, &[(4, 80.0)]) - 3.0);
    }
}
