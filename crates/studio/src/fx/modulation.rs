//! Swept delays and phases: chorus, phaser and flanger.

use std::f32::consts::TAU;

use super::{Block, Effect, store};
use crate::dsp::DelayLine;
use crate::param::{Desc, desc};

pub const CHORUS_PARAMS: [Desc; 5] = [
    desc("Rate", 0.01, 10.0, 0.8),
    desc("Depth", 0.0, 10.0, 3.0),
    desc("Delay", 1.0, 30.0, 12.0),
    desc("Feedback", 0.0, 0.9, 0.1),
    desc("Mix", 0.0, 1.0, 0.5),
];

/// Two delays swept in opposite phase, one per side.
#[derive(Debug)]
pub struct Chorus {
    rate: f32,
    p: [f32; 5],
    line: DelayLine,
    phase: f32,
}

impl Chorus {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: CHORUS_PARAMS.map(|d| d.default), line: DelayLine::new((rate * 0.05) as usize), phase: 0.0 }
    }
}

impl Effect for Chorus {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &CHORUS_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, delay, fb, mix] = self.p;
        let ms = 0.001 * self.rate;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let s = (TAU * self.phase).sin();
            self.phase = (self.phase + hz / self.rate).fract();
            let (dl, dr) = ((delay + depth * s) * ms, (delay - depth * s) * ms);
            let (wl, wr) = (self.line.read(0, dl), self.line.read(1, dr));
            self.line.write(*l + wl * fb, *r + wr * fb);
            *l = *l * (1.0 - mix * 0.5) + wl * mix * 0.5;
            *r = *r * (1.0 - mix * 0.5) + wr * mix * 0.5;
        }
    }

    fn reset(&mut self) {
        self.line.clear();
    }
}

pub const PHASER_PARAMS: [Desc; 5] = [
    desc("Rate", 0.02, 8.0, 0.4),
    desc("Depth", 0.0, 1.0, 0.7),
    desc("Centre", 200.0, 4000.0, 900.0),
    desc("Feedback", 0.0, 0.9, 0.5),
    desc("Mix", 0.0, 1.0, 0.5),
];

/// Stages of first-order all-passes the phaser sweeps.
const PHASER_STAGES: usize = 6;

/// Six all-pass stages swept by a sine, one side a quarter turn behind the other.
#[derive(Debug)]
pub struct Phaser {
    rate: f32,
    p: [f32; 5],
    /// Each stage's last input and output, per side.
    stages: [[(f32, f32); PHASER_STAGES]; 2],
    last: [f32; 2],
    phase: f32,
}

impl Phaser {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: PHASER_PARAMS.map(|d| d.default),
            stages: [[(0.0, 0.0); PHASER_STAGES]; 2],
            last: [0.0; 2],
            phase: 0.0,
        }
    }

    fn side(&mut self, ch: usize, x: f32, a: f32, fb: f32) -> f32 {
        let mut y = x + self.last[ch] * fb;
        for (xi, yi) in &mut self.stages[ch] {
            let out = a * y + *xi - a * *yi;
            (*xi, *yi) = (y, out);
            y = out;
        }
        self.last[ch] = y;
        y
    }
}

impl Effect for Phaser {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &PHASER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, centre, fb, mix] = self.p;
        let rate = self.rate;
        // Each stage's coefficient for the sweep at phase `ph`, two octaves either side of the centre.
        let coef = |ph: f32| {
            let f = (centre * (depth * 2.0 * (TAU * ph).sin()).exp2()).min(rate * 0.45);
            let t = (std::f32::consts::PI * f / rate).tan();
            (t - 1.0) / (t + 1.0)
        };
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (al, ar) = (coef(self.phase), coef(self.phase + 0.25));
            self.phase = (self.phase + hz / rate).fract();
            let (wl, wr) = (self.side(0, *l, al, fb), self.side(1, *r, ar, fb));
            *l = *l * (1.0 - mix * 0.5) + wl * mix * 0.5;
            *r = *r * (1.0 - mix * 0.5) + wr * mix * 0.5;
        }
    }

    fn reset(&mut self) {
        self.stages = [[(0.0, 0.0); PHASER_STAGES]; 2];
        self.last = [0.0; 2];
    }
}

pub const FLANGER_PARAMS: [Desc; 5] = [
    desc("Rate", 0.02, 5.0, 0.25),
    desc("Depth", 0.0, 1.0, 0.8),
    desc("Delay", 0.1, 10.0, 1.0),
    desc("Feedback", -0.95, 0.95, 0.6),
    desc("Mix", 0.0, 1.0, 0.5),
];

/// A short delay swept from near nothing, its feedback ringing the comb.
#[derive(Debug)]
pub struct Flanger {
    rate: f32,
    p: [f32; 5],
    line: DelayLine,
    phase: f32,
}

impl Flanger {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: FLANGER_PARAMS.map(|d| d.default), line: DelayLine::new((rate * 0.025) as usize), phase: 0.0 }
    }
}

impl Effect for Flanger {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &FLANGER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, delay, fb, mix] = self.p;
        let ms = 0.001 * self.rate;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let s = 0.5 + 0.5 * (TAU * self.phase).sin();
            self.phase = (self.phase + hz / self.rate).fract();
            let d = (delay * (1.0 - depth) + delay * depth * s).max(0.05) * ms + 1.0;
            let (wl, wr) = (self.line.read(0, d), self.line.read(1, d));
            self.line.write(*l + wl * fb, *r + wr * fb);
            *l = *l * (1.0 - mix * 0.5) + wl * mix * 0.5;
            *r = *r * (1.0 - mix * 0.5) + wr * mix * 0.5;
        }
    }

    fn reset(&mut self) {
        self.line.clear();
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::testkit::*;
    use crate::fx::{EffectKind, EffectSpec};

    #[test]
    fn the_phaser_and_flanger_notch_a_sweep_but_keep_their_level() {
        for kind in [EffectKind::Phaser, EffectKind::Flanger] {
            let mut fx = EffectSpec::new(kind.clone()).build(RATE).unwrap();
            fx.set(4, 1.0);
            let (mut l, mut r) = (sine(1000.0, 0.5, 96_000), sine(1000.0, 0.5, 96_000));
            run(fx.as_mut(), &mut l, &mut r, None);
            let levels: Vec<f32> = l[9600..].chunks(4800).map(peak).collect();
            let (lo, hi) = levels.iter().fold((1.0f32, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
            assert!(hi < 2.0 && hi - lo > 0.05, "{kind:?} sweeps: {lo}..{hi}");
        }
    }
}
