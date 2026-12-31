//! Reverbs.

use super::{Block, Effect, store};
use crate::dsp::DelayLine;
use crate::param::{Desc, desc};

pub const REVERB_PARAMS: [Desc; 5] = [
    desc("Size", 0.0, 1.0, 0.6),
    desc("Damping", 0.0, 1.0, 0.4),
    desc("Width", 0.0, 1.0, 1.0),
    desc("Mix", 0.0, 1.0, 0.25),
    desc("Pre-delay", 0.0, 200.0, 10.0),
];

const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;

#[derive(Debug)]
struct Comb {
    buf: Vec<f32>,
    at: usize,
    low: f32,
}

impl Comb {
    #[inline]
    fn run(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let y = self.buf[self.at];
        self.low = y * (1.0 - damp) + self.low * damp;
        self.buf[self.at] = x + self.low * feedback;
        self.at = (self.at + 1) % self.buf.len();
        y
    }
}

#[derive(Debug)]
struct Allpass {
    buf: Vec<f32>,
    at: usize,
}

impl Allpass {
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let b = self.buf[self.at];
        self.buf[self.at] = x + b * 0.5;
        self.at = (self.at + 1) % self.buf.len();
        b - x
    }
}

/// A room of parallel damped combs into series allpasses, one set per side.
#[derive(Debug)]
pub struct Reverb {
    rate: f32,
    p: [f32; 5],
    combs: [Vec<Comb>; 2],
    passes: [Vec<Allpass>; 2],
    pre: DelayLine,
}

impl Reverb {
    pub fn new(rate: f32) -> Self {
        let scale = rate / 44_100.0;
        let len = |n: usize, side: usize| ((n + side * SPREAD) as f32 * scale) as usize;
        let combs =
            [0, 1].map(|s| COMBS.iter().map(|&n| Comb { buf: vec![0.0; len(n, s)], at: 0, low: 0.0 }).collect());
        let passes = [0, 1].map(|s| ALLPASSES.iter().map(|&n| Allpass { buf: vec![0.0; len(n, s)], at: 0 }).collect());
        Self { rate, p: REVERB_PARAMS.map(|d| d.default), combs, passes, pre: DelayLine::new((rate * 0.21) as usize) }
    }
}

impl Effect for Reverb {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &REVERB_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [size, damp, width, mix, pre] = self.p;
        let feedback = 0.7 + 0.28 * size;
        let damp = damp * 0.4;
        let pre = pre * 0.001 * self.rate;
        let (w1, w2) = ((1.0 + width) * 0.5, (1.0 - width) * 0.5);
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            self.pre.write(*l, *r);
            let input = (self.pre.read(0, pre) + self.pre.read(1, pre)) * 0.015;
            let mut wet = [0.0f32; 2];
            for side in 0..2 {
                let mut s: f32 = self.combs[side].iter_mut().map(|c| c.run(input, feedback, damp)).sum();
                for a in &mut self.passes[side] {
                    s = a.run(s);
                }
                wet[side] = s;
            }
            *l = *l * (1.0 - mix) + (wet[0] * w1 + wet[1] * w2) * mix;
            *r = *r * (1.0 - mix) + (wet[1] * w1 + wet[0] * w2) * mix;
        }
    }

    fn reset(&mut self) {
        for c in self.combs.iter_mut().flatten() {
            c.buf.fill(0.0);
            c.low = 0.0;
        }
        for a in self.passes.iter_mut().flatten() {
            a.buf.fill(0.0);
        }
        self.pre.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_reverb_tail_decays() {
        let mut rv = Reverb::new(RATE);
        rv.set(3, 1.0);
        let (mut l, mut r) = (impulse(RATE as usize * 6), impulse(RATE as usize * 6));
        run(&mut rv, &mut l, &mut r, None);
        let early = peak(&l[4800..24_000]);
        let late = peak(&l[l.len() - 4800..]);
        assert!(early > 1e-3 && late < early * 0.05, "{early} {late}");
    }
}
