//! Distortion of every kind.

use super::{Block, Effect, store};
use crate::dsp::{Biquad, Shape, db_to_gain};
use crate::param::{Desc, desc};

pub const DRIVE_PARAMS: [Desc; 5] = [
    desc("Drive", 0.0, 48.0, 12.0),
    desc("Shape", 0.0, 3.0, 0.0),
    desc("Tone", 200.0, 20_000.0, 8000.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 6.0, -6.0),
];

/// Soft clip, hard clip, wave folding or bit crushing, then a tone filter.
#[derive(Debug)]
pub struct Distortion {
    rate: f32,
    p: [f32; 5],
    tone: Biquad,
}

impl Distortion {
    pub fn new(rate: f32) -> Self {
        let mut d = Self { rate, p: DRIVE_PARAMS.map(|d| d.default), tone: Biquad::default() };
        d.set(2, d.p[2]);
        d
    }
}

impl Effect for Distortion {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &DRIVE_PARAMS, i, v) && i == 2 {
            self.tone.set(Shape::LowPass, self.p[2], 0.707, 0.0, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [drive, shape, _, mix, out] = self.p;
        let (k, out) = (db_to_gain(drive), db_to_gain(out));
        let steps = (12.0 - drive / 4.8).exp2();
        let shaper = |x: f32| match shape.round() as u32 {
            1 => (x * k).clamp(-1.0, 1.0),
            2 => (x * k * std::f32::consts::FRAC_PI_2).sin(),
            3 => (x * steps).round() / steps,
            _ => (x * k).tanh(),
        };
        for (ch, buf) in [b.left, b.right].into_iter().enumerate() {
            for v in buf.iter_mut() {
                let wet = self.tone.run(ch, shaper(*v));
                *v = (*v * (1.0 - mix) + wet * mix) * out;
            }
        }
    }

    fn reset(&mut self) {
        self.tone.reset();
    }
}

pub const CLIP_PARAMS: [Desc; 4] = [
    desc("Drive", 0.0, 24.0, 0.0),
    desc("Ceiling", -12.0, 0.0, -0.3),
    desc("Knee", 0.0, 1.0, 0.5),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// Rounds peaks into a ceiling: linear below the knee, a smooth curve above it, never over the ceiling.
#[derive(Debug)]
pub struct Clipper {
    p: [f32; 4],
}

impl Clipper {
    pub fn new(_rate: f32) -> Self {
        Self { p: CLIP_PARAMS.map(|d| d.default) }
    }
}

/// `x` bent into +-1, straight up to `1 - knee`.
fn soft_clip(x: f32, knee: f32) -> f32 {
    let (a, k) = (x.abs(), knee.max(1e-3));
    let t = 1.0 - k;
    if a <= t { x } else { x.signum() * (t + k * ((a - t) / k).tanh()) }
}

impl Effect for Clipper {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &CLIP_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [drive, ceiling, knee, mix] = self.p;
        let (g, c) = (db_to_gain(drive), db_to_gain(ceiling));
        for x in b.left.iter_mut().chain(b.right.iter_mut()) {
            let y = c * soft_clip(*x * g / c, knee);
            *x = (*x * (1.0 - mix) + y * mix).clamp(-c, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::testkit::*;
    use crate::fx::{EffectKind, EffectSpec};

    #[test]
    fn the_clipper_never_passes_its_ceiling() {
        let mut fx = EffectSpec::new(EffectKind::Clipper).build(RATE).unwrap();
        fx.set(0, 18.0);
        let (mut l, mut r) = (sine(100.0, 1.0, 4800), sine(100.0, 1.0, 4800));
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(peak(&l) <= db_to_gain(-0.3) + 1e-6 && peak(&l) > 0.9);
    }
}
