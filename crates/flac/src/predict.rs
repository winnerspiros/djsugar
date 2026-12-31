//! Guessing each sample from the ones before it, so that only what the guess missed has to be told.

/// The most samples a guess looks back at: what every player takes at 48 kHz and under.
pub(crate) const MOST: usize = 12;
/// Bits a weight is told in, its sign with them.
pub(crate) const PRECISION: u32 = 15;

/// Weights for the samples before, the nearest first, all shifted up by `shift`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Weights {
    pub(crate) of: Vec<i32>,
    pub(crate) shift: u32,
}

/// The window laid over a block before it is measured, its first and last quarters eased in and out.
pub(crate) fn window(n: usize) -> Vec<f64> {
    let edge = (n / 4).max(1) as f64;
    let ease = |i: usize| {
        let near = (i.min(n - 1 - i) as f64 + 0.5) / edge;
        if near >= 1.0 { 1.0 } else { 0.5 - 0.5 * (std::f64::consts::PI * near).cos() }
    };
    (0..n).map(ease).collect()
}

/// The weights that guess `x` best, and about how many bits a sample then takes; none when nothing can be guessed.
pub(crate) fn weights(x: &[i32], window: &[f64], depth: u32, eased: &mut Vec<f64>) -> Option<Weights> {
    let n = x.len();
    if n <= 2 * MOST {
        return None;
    }
    eased.clear();
    eased.extend(x.iter().zip(window).map(|(x, w)| f64::from(*x) * w));
    let mut alike = [0.0f64; MOST + 1];
    for (lag, a) in alike.iter_mut().enumerate() {
        // In lanes of four, which the compiler sums at once.
        let mut sum = [0.0f64; 4];
        let (late, early) = (&eased[lag..], &eased[..n - lag]);
        for (l, e) in late.as_chunks::<4>().0.iter().zip(early.as_chunks::<4>().0) {
            for k in 0..4 {
                sum[k] += l[k] * e[k];
            }
        }
        *a = sum.iter().sum();
    }
    if alike[0] <= 0.0 {
        return None;
    }
    // A trace of noise keeps the pure tones from asking for weights too fine to be told.
    alike[0] *= 1.0 + 1e-9;
    // Levinson's recursion: each order's weights from the one before.
    let (mut now, mut missed) = ([0.0f64; MOST], alike[0]);
    let mut best = (f64::INFINITY, [0.0f64; MOST], 0);
    for order in 0..MOST {
        let turn = (0..order).fold(alike[order + 1], |s, k| s - now[k] * alike[order - k]) / missed;
        let was = now;
        now[order] = turn;
        for k in 0..order {
            now[k] = was[k] - turn * was[order - 1 - k];
        }
        missed *= 1.0 - turn * turn;
        if missed.is_nan() || missed <= 0.0 {
            break;
        }
        // The bits a sample spreads over when that much is missed, and what telling the weights costs.
        let each = (0.5 * (missed / n as f64 * 0.24).log2()).max(0.0);
        let all = each * n as f64 + ((order + 1) as u32 * (depth + PRECISION)) as f64;
        if all < best.0 {
            best = (all, now, order + 1);
        }
    }
    whole(&best.1[..best.2])
}

/// Weights as whole numbers of [`PRECISION`] bits, each taking on the rounding of the one before.
fn whole(w: &[f64]) -> Option<Weights> {
    let top = w.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if top <= 0.0 || !top.is_finite() {
        return None;
    }
    let most = f64::from((1 << (PRECISION - 1)) - 1);
    let shift = (most / top).log2().floor().clamp(0.0, 15.0);
    let scale = shift.exp2();
    let mut left = 0.0;
    let of = w.iter().map(|v| {
        let want = v * scale + left;
        let got = want.round().clamp(-most - 1.0, most);
        left = want - got;
        got as i32
    });
    Some(Weights { of: of.collect(), shift: shift as u32 })
}

/// What the guess with `w` missed at every sample past the first ones; false when some of it is past 32 bits.
pub(crate) fn missed(x: &[i32], w: &Weights, out: &mut Vec<i32>) -> bool {
    let order = w.of.len();
    out.clear();
    let mut far = false;
    // Oldest first, as the samples lie.
    let mut back = [0i64; MOST];
    for (b, w) in back.iter_mut().zip(w.of.iter().rev()) {
        *b = i64::from(*w);
    }
    let back = &back[..order];
    out.extend(x.windows(order + 1).map(|s| {
        let guess: i64 = s.iter().zip(back).map(|(x, w)| i64::from(*x) * w).sum();
        let d = i64::from(s[order]) - (guess >> w.shift);
        far |= d.unsigned_abs() >= 1 << 30;
        d as i32
    }));
    !far
}

/// The best of the five fixed guesses, which go on in a straight or an evenly bent line: how far back it looks, with
/// what it missed left in `out`.
pub(crate) fn fixed(x: &[i32], out: &mut Vec<i32>) -> usize {
    let mut sums = [0u64; 5];
    for s in x.windows(5) {
        let [a, b, c, d, e] = [s[4], s[3], s[2], s[1], s[0]].map(i64::from);
        let of = [a, a - b, a - 2 * b + c, a - 3 * b + 3 * c - d, a - 4 * b + 6 * c - 4 * d + e];
        for (sum, v) in sums.iter_mut().zip(of) {
            *sum += v.unsigned_abs();
        }
    }
    let order = if x.len() < 5 { 0 } else { (0..5).min_by_key(|&k| sums[k]).unwrap_or(0) };
    out.clear();
    out.extend_from_slice(x);
    for k in 0..order {
        for i in (k + 1..x.len()).rev() {
            out[i] -= out[i - 1];
        }
    }
    out.drain(..order);
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_guessed_almost_whole_and_comes_back_from_what_was_missed() {
        let x: Vec<i32> = (0..4096).map(|i| ((f64::from(i) * 0.05).sin() * 8e6) as i32).collect();
        let w = weights(&x, &window(x.len()), 24, &mut Vec::new()).unwrap();
        let mut d = Vec::new();
        assert!(missed(&x, &w, &mut d));
        let mean = d.iter().map(|v| f64::from(v.abs())).sum::<f64>() / d.len() as f64;
        assert!(mean < 3000.0, "{mean}");
        let mut back = x[..w.of.len()].to_vec();
        for v in &d {
            let guess: i64 = w.of.iter().zip(back.iter().rev()).map(|(w, x)| i64::from(*w) * i64::from(*x)).sum();
            back.push((guess >> w.shift) as i32 + v);
        }
        assert_eq!(back, x);
    }

    #[test]
    fn a_line_bent_evenly_leaves_nothing_to_tell() {
        let x: Vec<i32> = (0..500).map(|i| i * i - 40 * i + 7).collect();
        let mut d = Vec::new();
        assert_eq!(fixed(&x, &mut d), 3);
        assert!(d.len() == 497 && d.iter().all(|v| *v == 0));
    }
}
