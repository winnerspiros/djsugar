//! The width and balance of the stereo picture.

use super::{Block, Effect, store};
use crate::dsp::{Biquad, Shape, db_to_gain};
use crate::param::{Desc, desc};

pub const WIDTH_PARAMS: [Desc; 4] = [
    desc("Width", 0.0, 2.0, 1.0),
    desc("Bass mono", 20.0, 500.0, 20.0),
    desc("Balance", -1.0, 1.0, 0.0),
    desc("Gain", -24.0, 12.0, 0.0),
];

/// Mid/side width, with the lows kept mono under a crossover, then balance and gain.
#[derive(Debug)]
pub struct Width {
    rate: f32,
    p: [f32; 4],
    low: Biquad,
}

impl Width {
    pub fn new(rate: f32) -> Self {
        let mut w = Self { rate, p: WIDTH_PARAMS.map(|d| d.default), low: Biquad::default() };
        w.low.set(Shape::LowPass, w.p[1], 0.707, 0.0, rate);
        w
    }
}

impl Effect for Width {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &WIDTH_PARAMS, i, v) && i == 1 {
            self.low.set(Shape::LowPass, self.p[1], 0.707, 0.0, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [width, mono, balance, gain] = self.p;
        let g = db_to_gain(gain);
        let (gl, gr) = ((1.0 - balance).min(1.0) * g, (1.0 + balance).min(1.0) * g);
        let cut = mono > 21.0;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (m, s) = ((*l + *r) * 0.5, (*l - *r) * 0.5);
            // The side's lows are taken out so the bass stays centred.
            let s = if cut { s - self.low.run(0, s) } else { s };
            let s = s * width;
            (*l, *r) = ((m + s) * gl, (m - s) * gr);
        }
    }

    fn reset(&mut self) {
        self.low.reset();
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::testkit::*;
    use crate::fx::{EffectKind, EffectSpec};

    #[test]
    fn zero_width_folds_to_mono() {
        let mut fx = EffectSpec::new(EffectKind::Width).build(RATE).unwrap();
        fx.set(0, 0.0);
        let (mut l, mut r) = (sine(220.0, 0.5, 4800), sine(330.0, 0.5, 4800));
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(l.iter().zip(&r).all(|(a, b)| (a - b).abs() < 1e-6));
    }
}
