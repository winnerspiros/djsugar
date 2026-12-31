//! How the sound stands about its middle line and between its sides, and where it is silent: a DC offset found and
//! taken out, one that wanders followed; both sides brought to one loudness; long silences found, to be closed.

use std::ops::Range;

use djsugar_studio::Sample;

/// The offset taken for none, as a share of full level.
pub const LEAN: f32 = 0.0005;
/// How far the offset may move about its mean before it is followed, and the seconds it is averaged over then: long
/// enough that no note is in it.
const WANDERS: f64 = 0.004;
const WINDOW: f32 = 0.5;
/// The parts a window is averaged in.
const PARTS: usize = 50;

fn mean(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v)).sum::<f64>() / x.len().max(1) as f64
}

/// The DC offset of both sides: the one that leans further, 1 being full level.
pub fn lean(s: &Sample) -> f32 {
    let [l, r] = [&s.left, &s.right].map(|x| mean(x) as f32);
    if l.abs() >= r.abs() { l } else { r }
}

/// The mean about each part over a window of them, fewer at the ends.
fn smoothed(x: &[f64]) -> Vec<f64> {
    let mut sums = Vec::with_capacity(x.len() + 1);
    let mut sum = 0.0;
    sums.push(0.0);
    sums.extend(x.iter().map(|v| {
        sum += v;
        sum
    }));
    let near = |i: usize| i.saturating_sub(PARTS / 2)..(i + PARTS / 2).min(x.len());
    (0..x.len()).map(near).map(|r| (sums[r.end] - sums[r.start]) / r.len() as f64).collect()
}

/// `s` about its middle line, and how it leant before: how far, and whether that wandered. None when it did not.
pub fn centred(mut s: Sample) -> Option<(Sample, f32, bool)> {
    let was = lean(&s);
    let w = (s.rate * WINDOW) as usize;
    let mut wandered = false;
    for side in [&mut s.left, &mut s.right] {
        let all = mean(side);
        let moves = |c: &[f32]| c.len() == w * 2 && (mean(c) - all).abs() > WANDERS;
        if side.len() >= w * 6 && side.chunks(w * 2).any(moves) {
            wandered = true;
            // Averaged twice more, so what is left of the lowest note in it is under a thousandth; straight between
            // the middles of the parts.
            let per = (w / PARTS).max(1);
            let slow = smoothed(&smoothed(&side.chunks(per).map(mean).collect::<Vec<_>>()));
            let at = |k: usize| slow[k.min(slow.len() - 1)] as f32;
            for (i, x) in side.iter_mut().enumerate() {
                let half = per / 2;
                let (k, t) = ((i + half) / per, ((i + half) % per) as f32 / per as f32);
                let (a, b) = (at(k.saturating_sub(1)), at(k));
                *x -= a + (b - a) * t;
            }
        } else {
            side.iter_mut().for_each(|x| *x -= all as f32);
        }
    }
    (wandered || was.abs() >= LEAN).then_some((s, was, wandered))
}

/// `s` with its quieter side brought up to the louder, by their power, and how many decibels that took: positive
/// when the right was the quieter. Both are turned down together where the louder would clip.
pub fn evened(mut s: Sample) -> Result<(Sample, f32), &'static str> {
    let power = |x: &[f32]| x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>().sqrt() as f32;
    let (l, r) = (power(&s.left), power(&s.right));
    if l.min(r) < 1e-4 * l.max(r).max(1e-3) {
        return Err("One side is silent: Mono puts the sound on both");
    }
    let (a, b) = ((r / l).max(1.0), (l / r).max(1.0));
    let top = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let was = top(&s.left).max(top(&s.right)).max(1.0);
    let now = (top(&s.left) * a).max(top(&s.right) * b);
    let down = (was / now).min(1.0);
    s.left.iter_mut().for_each(|x| *x *= a * down);
    s.right.iter_mut().for_each(|x| *x *= b * down);
    Ok((s, 20.0 * (l / r).log10()))
}

/// The least of a silence left on either side of what sounds, in seconds.
const BREATH: f32 = 0.02;

/// What to take out of `s` for no part of it to stay under `over` longer than `most` seconds: the middle of each
/// silence, so what sounds keeps the air about it.
pub fn gaps(s: &Sample, over: f32, most: f32) -> Vec<Range<usize>> {
    let n = s.len();
    let (least, breath) = ((s.rate * most) as usize, (s.rate * BREATH.max(most * 0.5)) as usize);
    let quiet = |i: usize| s.left[i].abs().max(s.right[i].abs()) <= over;
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if !quiet(i) {
            i += 1;
            continue;
        }
        let from = i;
        while i < n && quiet(i) {
            i += 1;
        }
        let part = if from == 0 { 0 } else { from + breath }..if i == n { n } else { i.saturating_sub(breath) };
        if i - from > least.max(1) && part.start < part.end {
            out.push(part);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 8_000.0;

    fn tone(n: usize, hz: f32) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * hz * std::f32::consts::TAU / RATE).sin() * 0.4).collect()
    }

    #[test]
    fn an_offset_is_told_and_gone_and_none_is_left_alone() {
        let clean = tone(8_000, 100.0);
        let s = Sample::stereo(RATE, clean.iter().map(|x| x + 0.01).collect(), clean.iter().map(|x| x - 0.1).collect());
        let (out, was, wandered) = centred(s).expect("it leans");
        assert!((was + 0.1).abs() < 1e-3 && !wandered && lean(&out).abs() < 1e-6);
        let off = out.right.iter().zip(&clean).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 1e-4, "{off}");
        assert!(centred(Sample::mono(RATE, clean)).is_none());
    }

    #[test]
    fn an_offset_that_wanders_is_followed_and_the_bass_stays() {
        let n = 8_000 * 8;
        let clean = tone(n, 40.0);
        let drift = |i: usize| 0.1 * (i as f32 / n as f32 * std::f32::consts::TAU).sin();
        let s = Sample::mono(RATE, clean.iter().enumerate().map(|(i, x)| x + drift(i)).collect());
        let (out, _, wandered) = centred(s).expect("it leans here and there");
        assert!(wandered);
        let inside = 8_000..n - 8_000;
        let off = inside.map(|i| (out.left[i] - clean[i]).abs()).fold(0.0, f32::max);
        assert!(off < 0.006, "{off} of a drift of 0.1");
    }

    #[test]
    fn the_quieter_side_is_brought_up_and_nothing_clips() {
        let x = tone(4_000, 200.0);
        let s = Sample::stereo(RATE, x.clone(), x.iter().map(|v| v * 0.5).collect());
        let (out, by) = evened(s).unwrap();
        assert!((by - 6.02).abs() < 0.01 && (out.right[700] - x[700]).abs() < 1e-5);
        // The quieter side has the higher peak.
        let mut spiky = vec![0.001; 4_000];
        spiky[9] = 0.9;
        let (out, by) = evened(Sample::stereo(RATE, spiky, vec![0.5; 4_000])).unwrap();
        assert!(by < 0.0 && out.left.iter().chain(&out.right).all(|v| v.abs() <= 1.0));
        assert!(evened(Sample::stereo(RATE, vec![0.0; 9], vec![0.5; 9])).is_err());
    }

    #[test]
    fn long_silences_are_found_and_short_ones_left() {
        let mut x = vec![0.5; 40_000];
        x[..2_000].fill(0.0);
        x[10_000..10_800].fill(0.0);
        x[20_000..30_000].fill(0.001);
        x[39_000..].fill(0.0);
        let s = Sample::mono(RATE, x);
        assert_eq!(gaps(&s, 0.01, 0.12), [0..1_520, 20_480..29_520, 39_480..40_000]);
        assert_eq!(gaps(&s, 0.01, 1.0).first(), Some(&(24_000..26_000)), "a second is left of it");
        assert!(gaps(&s, 0.0001, 5.0).is_empty());
    }
}
