//! Equalizers.

use super::{Block, Effect, store};
use crate::dsp::{Biquad, Shape};
use crate::param::{Desc, desc};

pub const EQ_PARAMS: [Desc; 11] = [
    desc("Low cut", 10.0, 1000.0, 10.0),
    desc("Low freq", 20.0, 1000.0, 100.0),
    desc("Low gain", -24.0, 24.0, 0.0),
    desc("Mid 1 freq", 40.0, 16_000.0, 500.0),
    desc("Mid 1 gain", -24.0, 24.0, 0.0),
    desc("Mid 1 Q", 0.1, 10.0, 1.0),
    desc("Mid 2 freq", 40.0, 16_000.0, 3000.0),
    desc("Mid 2 gain", -24.0, 24.0, 0.0),
    desc("Mid 2 Q", 0.1, 10.0, 1.0),
    desc("High freq", 1000.0, 20_000.0, 8000.0),
    desc("High gain", -24.0, 24.0, 0.0),
];

/// A low cut, two shelves and two bells.
#[derive(Debug)]
pub struct Eq {
    rate: f32,
    p: [f32; 11],
    bands: [Biquad; 5],
}

impl Eq {
    pub fn new(rate: f32) -> Self {
        let mut e = Self { rate, p: EQ_PARAMS.map(|d| d.default), bands: [Biquad::default(); 5] };
        e.tune();
        e
    }

    fn tune(&mut self) {
        let (p, r) = (self.p, self.rate);
        self.bands[0].set(Shape::HighPass, p[0], 0.707, 0.0, r);
        self.bands[1].set(Shape::LowShelf, p[1], 0.707, p[2], r);
        self.bands[2].set(Shape::Peak, p[3], p[5], p[4], r);
        self.bands[3].set(Shape::Peak, p[6], p[8], p[7], r);
        self.bands[4].set(Shape::HighShelf, p[9], 0.707, p[10], r);
    }
}

/// The gain in dB the EQ with knobs `p` (of [`EQ_PARAMS`]) gives at each of `freqs`, as it will sound.
pub fn eq_curve(p: &[f32], freqs: &[f32], out: &mut [f32]) {
    const RATE: f32 = 48_000.0;
    let mut e = Eq::new(RATE);
    for (i, &v) in p.iter().enumerate() {
        store(&mut e.p, &EQ_PARAMS, i, v);
    }
    e.tune();
    for (o, &f) in out.iter_mut().zip(freqs) {
        *o = e.bands.iter().map(|b| b.response(f, RATE)).sum();
    }
}

impl Effect for Eq {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &EQ_PARAMS, i, v) {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            for f in &mut self.bands {
                *l = f.run(0, *l);
                *r = f.run(1, *r);
            }
        }
    }

    fn reset(&mut self) {
        self.bands.iter_mut().for_each(Biquad::reset);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::testkit::*;

    #[test]
    fn the_drawn_curve_matches_the_knobs() {
        let mut p = EQ_PARAMS.map(|d| d.default);
        p[0] = 10.0;
        p[3] = 1000.0;
        p[4] = 9.0;
        let freqs = [1000.0, 50.0, 15_000.0];
        let mut out = [0.0; 3];
        eq_curve(&p, &freqs, &mut out);
        assert!((out[0] - 9.0).abs() < 0.3, "the bell's top is its gain: {}", out[0]);
        assert!(out[1].abs() < 0.5 && out[2].abs() < 0.5, "flat away from it: {out:?}");
    }

    #[test]
    fn the_eq_at_zero_gain_passes_the_band_unchanged() {
        let mut e = Eq::new(RATE);
        let (mut l, mut r) = (sine(1000.0, 0.5, 48_000), sine(1000.0, 0.5, 48_000));
        run(&mut e, &mut l, &mut r, None);
        assert!((peak(&l[24_000..]) - 0.5).abs() < 0.01);
    }
}
