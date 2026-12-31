//! Filters that move.

use std::f32::consts::TAU;

use super::{Block, Effect, store};
use crate::dsp::Svf;
use crate::param::{Desc, desc};

pub const FILTER_PARAMS: [Desc; 6] = [
    desc("Mode", 0.0, 2.0, 0.0),
    desc("Cutoff", 20.0, 20_000.0, 2000.0),
    desc("Resonance", 0.0, 1.0, 0.3),
    desc("LFO beats", 0.0, 16.0, 0.0),
    desc("LFO depth", 0.0, 6.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// A resonant low, high or band pass whose cutoff can sweep with the beat.
#[derive(Debug)]
pub struct Filter {
    rate: f32,
    p: [f32; 6],
    svf: Svf,
}

impl Filter {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: FILTER_PARAMS.map(|d| d.default), svf: Svf::default() }
    }
}

impl Effect for Filter {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &FILTER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [mode, cut, res, period, depth, mix] = self.p;
        let lfo = if period > 0.0 {
            (TAU * (b.transport.beat / f64::from(period)).fract() as f32).sin() * depth
        } else {
            0.0
        };
        self.svf.set((cut * lfo.exp2()).min(20_000.0), res, self.rate);
        for (ch, buf) in [b.left, b.right].into_iter().enumerate() {
            for v in buf.iter_mut() {
                let o = self.svf.run(ch, *v);
                let y = match mode.round() as u32 {
                    1 => o.high,
                    2 => o.band,
                    _ => o.low,
                };
                *v = *v * (1.0 - mix) + y * mix;
            }
        }
    }

    fn reset(&mut self) {
        self.svf.reset();
    }
}
