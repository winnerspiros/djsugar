//! A voice's sharp esses softened: the hiss of an S brought down towards how loud the voice itself is, only while it
//! lasts and only where it lies.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use djsugar_studio::Sample;
use realfft::num_complex::Complex32;

use super::spectrum::{rework, sides, window};

/// The pitches of a voice's body and of its esses, in Hz.
const BODY: Range<f32> = 200.0..3_500.0;
const ESS: Range<f32> = 4_500.0..24_000.0;
/// The share of the voice's own power an ess may have with nothing asked, and the least when all is.
const ROOM: (f32, f32) = (0.12, 0.012);
/// The most it is lowered, as a level, with nothing asked and with all.
const LEAST: (f32, f32) = (0.4, 0.04);
/// How far its power must stand over the body sounding with it to be one.
const OVER: f32 = 0.5;
/// A moment this far under the loudest one, in power, says nothing of how loud the voice is.
const QUIET: f32 = 0.03;

fn power(spec: &[Complex32], bins: &Range<usize>) -> f32 {
    spec.get(bins.clone()).unwrap_or_default().iter().map(Complex32::norm_sqr).sum()
}

/// `s` with its esses brought down `share` of the way (0 to 1); none when there are none.
pub fn soften(s: &Sample, share: f32) -> Option<Sample> {
    let n = window(s.rate);
    let bins = |r: &Range<f32>| {
        let bin = |hz: f32| ((hz * n as f32 / s.rate).round() as usize).min(n / 2);
        bin(r.start)..bin(r.end) + 1
    };
    let (own, body) = (bins(&ESS), bins(&BODY));
    let of = |(some, all): (f32, f32)| some + (all - some) * share.clamp(0.0, 1.0);
    let (room, least) = (of(ROOM), of(LEAST));
    let found = AtomicBool::new(false);
    let out = sides(s, |x, _| {
        let mut all = Vec::with_capacity(x.len() * 4 / n + 8);
        rework(x, n, |_, spec| all.push(power(spec, &body)));
        let top = all.iter().copied().fold(0.0, f32::max);
        let (sum, count) = all.iter().filter(|p| **p > top * QUIET).fold((0.0, 0.0f32), |(s, c), p| (s + p, c + 1.0));
        let most = room * sum / count.max(1.0);
        if most <= 1e-9 {
            return x.to_vec();
        }
        let mut now = 1.0f32;
        rework(x, n, |_, spec| {
            let (p, voice) = (power(spec, &own), power(spec, &body));
            let is = p > most && p > voice * OVER;
            let want = if is { (most / p).sqrt().max(least) } else { 1.0 };
            if is {
                found.store(true, Ordering::Relaxed);
            }
            // Down at once, back over a few looks.
            now = if want < now { want } else { now + (want - now) * 0.5 };
            if now > 0.999 {
                return;
            }
            // It begins as a slope of a few bins, so it does not ring.
            for (k, c) in spec.iter_mut().enumerate().skip(own.start.saturating_sub(4)) {
                *c *= 1.0 + (now - 1.0) * (1.0 - own.start.saturating_sub(k) as f32 / 5.0);
            }
        })
    });
    found.into_inner().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    fn power_of(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
    }

    #[test]
    fn a_sharp_ess_is_softened_and_the_vowels_are_left_alone() {
        let mut noise = djsugar_studio::dsp::Noise::default();
        let mut last = 0.0;
        let x = (0..96_000).map(|i| {
            if (44_000..52_000).contains(&i) {
                // Noise with the lows taken off it.
                let w = noise.white() * 0.4;
                return w - std::mem::replace(&mut last, w);
            }
            let t = i as f32 / RATE * TAU;
            (1..12).map(|k| (t * 140.0 * k as f32).sin() / k as f32).sum::<f32>() * 0.2
        });
        let s = Sample::mono(RATE, x.collect());
        let fell = |share: f32, r: Range<usize>| {
            let out = soften(&s, share).expect("there is one");
            10.0 * (power_of(&s.left[r.clone()]) / power_of(&out.left[r])).log10()
        };
        let (some, all) = (fell(0.5, 46_000..50_000), fell(1.0, 46_000..50_000));
        assert!(some > 5.0 && all > some + 2.0, "{some} dB, {all} dB");
        assert!(fell(1.0, 4_000..40_000).abs() < 0.05 && fell(1.0, 56_000..90_000).abs() < 0.05);
        let vowel = Sample::mono(RATE, s.left[..40_000].to_vec());
        assert!(soften(&vowel, 1.0).is_none() && soften(&Sample::mono(RATE, vec![0.0; 9_000]), 1.0).is_none());
    }
}
