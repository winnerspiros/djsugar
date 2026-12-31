//! What a mouth does to a microphone, taken back: the hiss of an S and the thump of a P, each brought down to how
//! loud the voice itself is, and only while it lasts.

use std::ops::Range;

use djsugar_studio::Sample;
use realfft::num_complex::Complex32;

use super::spectrum::{rework, sides, window};

/// The pitches of a voice's body, of its esses and of its pops, in Hz.
const BODY: Range<f32> = 200.0..3_500.0;
const ESS: Range<f32> = 4_500.0..24_000.0;
const POP: Range<f32> = 0.0..150.0;
/// How much of the voice's own power each may have, the most it is lowered, and how far it must stand over the body
/// sounding with it to be one at all.
const ESS_ROOM: (f32, f32, f32) = (0.06, 0.2, 0.5);
const POP_ROOM: (f32, f32, f32) = (0.25, 0.06, 4.0);

fn power(spec: &[Complex32], bins: &Range<usize>) -> f32 {
    spec.get(bins.clone()).unwrap_or_default().iter().map(Complex32::norm_sqr).sum()
}

/// `s` with what is louder in `band` than `room` allows brought down to it; and whether anything was.
fn tamed(s: &Sample, band: &Range<f32>, (share, least, over): (f32, f32, f32)) -> (Sample, bool) {
    let n = window(s.rate);
    let bins = |r: &Range<f32>| {
        let bin = |hz: f32| ((hz * n as f32 / s.rate).round() as usize).min(n / 2);
        bin(r.start)..bin(r.end) + 1
    };
    let (own, body) = (bins(band), bins(&BODY));
    let found = std::sync::atomic::AtomicBool::new(false);
    let out = sides(s, |x, _| {
        // How loud the voice is: the mean of the moments that are not quiet beside its loudest.
        let mut all = Vec::with_capacity(x.len() * 4 / n + 8);
        rework(x, n, |_, spec| all.push(power(spec, &body)));
        let top = all.iter().copied().fold(0.0, f32::max);
        let loud = all.iter().filter(|p| **p > top * 0.03);
        let (sum, count) = loud.fold((0.0, 0.0f32), |(s, c), p| (s + p, c + 1.0));
        let most = share * sum / count.max(1.0);
        if most <= 1e-9 {
            return x.to_vec();
        }
        let mut now = 1.0f32;
        rework(x, n, |_, spec| {
            let (p, voice) = (power(spec, &own), power(spec, &body));
            let is = p > most && p > voice * over;
            let want = if is { (most / p).sqrt().max(least) } else { 1.0 };
            if is {
                found.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            // Down at once, back over a few looks.
            now = if want < now { want } else { now + (want - now) * 0.5 };
            if now > 0.999 {
                return;
            }
            // The band's edges are slopes of a few bins, so they do not ring.
            for (k, c) in spec.iter_mut().enumerate().take(own.end + 4).skip(own.start.saturating_sub(4)) {
                let off = own.start.saturating_sub(k).max((k + 1).saturating_sub(own.end)) as f32;
                *c *= 1.0 + (now - 1.0) * (1.0 - off / 5.0);
            }
        })
    });
    (out, found.into_inner())
}

pub fn esses(s: &Sample) -> Option<Sample> {
    let (out, found) = tamed(s, &ESS, ESS_ROOM);
    found.then_some(out)
}

pub fn pops(s: &Sample) -> Option<Sample> {
    let (out, found) = tamed(s, &POP, POP_ROOM);
    found.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    /// Two seconds of a voice's vowel with a rest of it in the middle, where `f` sounds in its place.
    fn said(mut f: impl FnMut(usize) -> f32) -> Sample {
        let vowel = |i: usize| {
            let t = i as f32 / RATE * TAU;
            (1..12).map(|k| (t * 140.0 * k as f32).sin() / k as f32).sum::<f32>() * 0.2
        };
        let x = (0..96_000).map(|i| if (44_000..52_000).contains(&i) { f(i) } else { vowel(i) });
        Sample::mono(RATE, x.collect())
    }

    fn level(x: &[f32]) -> f32 {
        10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).max(1e-12).log10()
    }

    fn fell(a: &Sample, b: &Sample, r: Range<usize>) -> f32 {
        level(&a.left[r.clone()]) - level(&b.left[r])
    }

    #[test]
    fn a_sharp_ess_is_softened_and_the_vowels_are_left_alone() {
        let mut noise = djsugar_studio::dsp::Noise::default();
        let mut last = 0.0;
        // Noise with the lows taken off it.
        let s = said(|_| {
            let w = noise.white() * 0.4;
            w - std::mem::replace(&mut last, w)
        });
        let out = esses(&s).expect("there is one");
        assert!(fell(&s, &out, 46_000..50_000) > 5.0, "{} dB", fell(&s, &out, 46_000..50_000));
        assert!(fell(&s, &out, 4_000..40_000).abs() < 0.05 && fell(&s, &out, 56_000..90_000).abs() < 0.05);
        assert!(pops(&s).is_none(), "an S is no P");
    }

    #[test]
    fn a_pops_thump_goes_and_the_vowels_are_left_alone() {
        let s = said(|i| ((i - 44_000) as f32 * 45.0 * TAU / RATE).sin() * 0.9);
        let out = pops(&s).expect("there is one");
        assert!(fell(&s, &out, 46_000..50_000) > 8.0, "{} dB", fell(&s, &out, 46_000..50_000));
        assert!(fell(&s, &out, 4_000..40_000).abs() < 0.05);
        assert!(esses(&s).is_none());
        assert!(pops(&said(|_| 0.0)).is_none() && esses(&Sample::mono(RATE, vec![0.0; 9_000])).is_none());
    }
}
