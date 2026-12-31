//! What the effects' tests share: test sounds, a run through an effect, and measures of what came out.

use std::f32::consts::TAU;

use super::{Block, Effect, Transport};
use crate::rt_guard::assert_no_alloc;

pub const RATE: f32 = 48_000.0;

/// Plays `l` and `r` through `fx` in the engine's steps, at 120 BPM from the first beat.
pub fn run(fx: &mut dyn Effect, l: &mut [f32], r: &mut [f32], key: Option<(&[f32], &[f32])>) {
    assert_no_alloc(|| {
        for start in (0..l.len()).step_by(super::MOST) {
            let t = Transport { bpm: 120.0, beat: start as f64 / 24_000.0, playing: true };
            let end = (start + super::MOST).min(l.len());
            let key = key.map(|(a, b)| (&a[start..end], &b[start..end]));
            fx.process(Block { left: &mut l[start..end], right: &mut r[start..end], key, transport: t });
        }
    });
}

pub fn sine(hz: f32, amp: f32, n: usize) -> Vec<f32> {
    (0..n).map(|i| (TAU * hz * i as f32 / RATE).sin() * amp).collect()
}

pub fn impulse(n: usize) -> Vec<f32> {
    let mut v = vec![0.0; n];
    v[0] = 1.0;
    v
}

pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// The level of the sine at `hz` in `x`.
pub fn level_at(x: &[f32], hz: f32) -> f32 {
    let step = std::f64::consts::TAU * f64::from(hz) / f64::from(RATE);
    let n = x.len() as f64;
    let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let (s, c) = (step * i as f64).sin_cos();
        // A Hann window, so tones beside it do not leak in.
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
        re += f64::from(*v) * w * c;
        im += f64::from(*v) * w * s;
        sum += w;
    }
    (2.0 * re.hypot(im) / sum) as f32
}

/// An effect of `kind` with these knobs turned.
pub fn made(kind: super::EffectKind, knobs: &[(usize, f32)]) -> Box<dyn Effect> {
    let mut fx = super::EffectSpec::new(kind).build(RATE).unwrap();
    for &(i, v) in knobs {
        fx.set(i, v);
    }
    fx.prepare();
    fx
}

/// `x` on both sides through `fx`: what comes out left and right.
pub fn through(fx: &mut dyn Effect, x: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (x.to_vec(), x.to_vec());
    run(fx, &mut l, &mut r, None);
    (l, r)
}
