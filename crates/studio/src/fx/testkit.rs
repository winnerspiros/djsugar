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
