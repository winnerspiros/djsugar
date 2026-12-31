//! Finds where a held note can be looped without its join being heard: two moments alike, as far apart as may be.

use crate::sample::Sample;

/// Seconds compared about each end, and the shortest loop.
const ABOUT: f32 = 0.05;
const LEAST: f32 = 0.1;
/// The rate the first look is made at.
const COARSE: f32 = 6000.0;
/// How alike the ends must be, 0 to 1.
const ALIKE: f32 = 0.6;

/// How alike two stretches of sound are: 1 the same, less for another shape or another level.
fn alike(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [[0.0f32; 8]; 3];
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for k in 0..8 {
            sums[0][k] += a[k] * b[k];
            sums[1][k] += a[k] * a[k];
            sums[2][k] += b[k] * b[k];
        }
    }
    let [both, x, y] = sums.map(|s| s.iter().sum::<f32>());
    // Twice what they share over what they have together, so a quieter copy is less alike; at half the power, not at
    // all.
    if x + y < 1e-9 || x.min(y) < 0.5 * x.max(y) { 0.0 } else { 2.0 * both / (x + y) }
}

/// The best loop within frames `from..to`, its first frame and the one after its last; none when no two moments are
/// alike, as in a sound that keeps falling.
pub fn find(s: &Sample, from: usize, to: usize) -> Option<(usize, usize)> {
    let to = to.min(s.len());
    let every = ((s.rate / COARSE) as usize).max(1);
    let frames = |seconds: f32| (seconds * s.rate) as usize;
    let half = (frames(ABOUT) / every / 2).next_multiple_of(8);
    // A rate too low to have a stretch to compare has no loop to find.
    if half == 0 {
        return None;
    }
    let mix = |i: usize| s.left[i] + s.right[i];
    let thin: Vec<f32> =
        (from..to).step_by(every).map(|i| (i..(i + every).min(to)).map(mix).sum::<f32>() / every as f32).collect();
    let (n, least) = (thin.len(), frames(LEAST) / every);
    // Past the attack, with the compared stretch inside the range at both ends.
    let first = (n * 15 / 100).max(half);
    if n < first + least + 2 * half {
        return None;
    }
    let about = |i: usize| &thin[i - half..i + half];
    let power = |i: usize| about(i).iter().map(|v| v * v).sum::<f32>();
    let loudest = (half..n - half).step_by(half).map(power).fold(0.0, f32::max);
    let mut top = (ALIKE, 0, 0);
    for share in [98, 90, 80, 70] {
        let end = (n * share / 100).min(n - half);
        // What has all but died away is not held.
        if end < first + least || power(end) < 1e-3 * loudest {
            continue;
        }
        let ending = about(end);
        for start in first..end - least {
            // Of two as alike the longer is less heard to repeat.
            let long = (end - start) as f32 / n as f32;
            let score = alike(about(start), ending) + 0.05 * long;
            if score > top.0 {
                top = (score, start, end);
            }
        }
    }
    let (_, start, end) = top;
    if end == 0 {
        return None;
    }
    // To the frame, at the full rate.
    let half = half * every;
    let (start, end) = (from + start * every, from + end * every);
    let whole = |i: usize| (i - half..i + half).map(mix).collect::<Vec<f32>>();
    let ending = whole(end.min(to - half));
    let end = end.min(to - half);
    let near = start.saturating_sub(every).max(from + half)..=(start + every).min(end - 1);
    let best = near.map(|i| (alike(&whole(i), &ending), i)).max_by(|a, b| a.0.total_cmp(&b.0))?;
    Some((best.1, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::Noise;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_held_note_loops_where_its_wave_joins() {
        let wave = |i: usize| {
            let t = i as f32 / 48_000.0;
            let rise = (t / 0.1).min(1.0);
            rise * ((t * 1382.3).sin() * 0.4 + (t * 2764.6 + (t * 6.0).sin()).sin() * 0.2)
        };
        let s = Sample::mono(48_000.0, (0..96_000).map(wave).collect());
        let (a, b) = find(&s, 0, 96_000).expect("a loop");
        assert!(a > 10_000 && b - a >= 4800, "{a} to {b}");
        let step = (0..100).map(|k| (s.left[a + k] - s.left[b + k]).abs()).fold(0.0, f32::max);
        assert!(step < 0.08, "the join is off by {step}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_falling_sound_and_noise_have_none() {
        let fall = |i: usize| (-(i as f32) / 6000.0).exp() * (i as f32 * 0.03).sin();
        assert_eq!(find(&Sample::mono(48_000.0, (0..96_000).map(fall).collect()), 0, 96_000), None);
        let mut n = Noise::default();
        assert_eq!(find(&Sample::mono(48_000.0, (0..48_000).map(|_| n.white()).collect()), 0, 48_000), None);
        assert_eq!(find(&Sample::mono(48_000.0, vec![0.1; 100]), 0, 100), None);
        assert_eq!(find(&Sample::mono(30.0, vec![0.1; 1000]), 0, 1000), None, "a rate no sound has");
    }
}
