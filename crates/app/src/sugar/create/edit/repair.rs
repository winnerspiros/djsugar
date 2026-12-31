//! Mending damaged sound: clicks and clipped tops are drawn anew from the sound around them, and mains hum is
//! notched out where it is found.

use std::f64::consts::TAU;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

use djsugar_studio::Sample;
use djsugar_studio::dsp::{Biquad, Shape};

use super::spectrum::sides;

/// How many samples back the sound's model looks, the frames it is made of, and the longest gap it fills.
const ORDER: usize = 32;
const SPAN: usize = 2048;
const GAP: usize = 400;

/// The linear predictor of `x`: each sample as a sum of the [`ORDER`] before it, by the autocorrelation method on
/// a rounded span, which keeps steady tones sharp.
/// The first of the coefficients is 1, the error's.
fn model(x: &[f32]) -> Option<[f64; ORDER + 1]> {
    let n = x.len() as f64;
    let x: Vec<f64> = x
        .iter()
        .enumerate()
        .map(|(i, v)| f64::from(*v) * (std::f64::consts::PI * (i as f64 + 0.5) / n).sin())
        .collect();
    let mut r = [0.0f64; ORDER + 1];
    for (lag, r) in r.iter_mut().enumerate() {
        *r = x.iter().zip(x.get(lag..)?).map(|(a, b)| a * b).sum();
    }
    if r[0] < 1e-9 {
        return None;
    }
    r[0] *= 1.0 + 1e-9;
    let mut a = [0.0f64; ORDER + 1];
    a[0] = 1.0;
    let mut err = r[0];
    for i in 1..=ORDER {
        let k = -(0..i).map(|j| a[j] * r[i - j]).sum::<f64>() / err;
        let was = a;
        for j in 1..=i {
            a[j] = was[j] + k * was[i - j];
        }
        err *= 1.0 - k * k;
        if err <= 0.0 {
            return None;
        }
    }
    Some(a)
}

/// Solves `m x = y` for a symmetric positive `m` (row by row, `n` wide) whose entries further than [`ORDER`] off
/// the middle are nothing; false when it has no answer.
fn solve(m: &mut [f64], y: &mut [f64]) -> bool {
    let n = y.len();
    let near = |i: usize| i.saturating_sub(ORDER);
    for i in 0..n {
        for j in near(i)..=i {
            let mut v = m[i * n + j];
            for k in near(i)..j {
                v -= m[i * n + k] * m[j * n + k];
            }
            if i == j {
                if v <= 1e-12 {
                    return false;
                }
                m[i * n + i] = v.sqrt();
            } else {
                m[i * n + j] = v / m[j * n + j];
            }
        }
    }
    for i in 0..n {
        let s: f64 = (near(i)..i).map(|k| m[i * n + k] * y[k]).sum();
        y[i] = (y[i] - s) / m[i * n + i];
    }
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n.min(i + ORDER + 1)).map(|k| m[k * n + i] * y[k]).sum();
        y[i] = (y[i] - s) / m[i * n + i];
    }
    true
}

/// Draws `x[from..to]` anew as the model `a` of the sound around would have gone on through it: the values that
/// leave the model the least error on both sides.
fn fill(x: &mut [f32], from: usize, to: usize, a: &[f64; ORDER + 1]) {
    let n = to - from;
    if n == 0 || from < ORDER || to + ORDER > x.len() {
        return;
    }
    let mut b = [0.0f64; ORDER + 1];
    for (lag, b) in b.iter_mut().enumerate() {
        *b = a.iter().zip(&a[lag..]).map(|(p, q)| p * q).sum();
    }
    let mut m = vec![0.0; n * n];
    let mut y = vec![0.0; n];
    for i in 0..n {
        for j in i.saturating_sub(ORDER)..n.min(i + ORDER + 1) {
            m[i * n + j] = b[i.abs_diff(j)];
        }
        let at = from + i;
        let known = (at - ORDER..=at + ORDER).filter(|k| !(from..to).contains(k));
        y[i] = -known.map(|k| b[k.abs_diff(at)] * f64::from(x[k])).sum::<f64>();
    }
    if solve(&mut m, &mut y) {
        x[from..to].iter_mut().zip(&y).for_each(|(x, y)| *x = *y as f32);
    }
}

/// How often a span's gaps are drawn: the model learns from the damage at first, and from what mends it after.
const ROUNDS: usize = 3;

/// Works `x` a span at a time: `find` gives the gaps inside a span, told by its model, and each is drawn anew;
/// `after` has the last word on what was drawn, given what was there.
fn mend(
    x: &mut [f32],
    find: impl Fn(&[f32], Range<usize>, &[f64; ORDER + 1]) -> Vec<Range<usize>>,
    after: impl Fn(&mut [f32], &[f32]),
) {
    let mut at = 0;
    while at < x.len() {
        let (from, to) = (at.saturating_sub(SPAN / 2), (at + SPAN + SPAN / 2).min(x.len()));
        let inside = at - from..(at + SPAN).min(x.len()) - from;
        at += SPAN;
        let x = &mut x[from..to];
        let Some(mut a) = (x.len() > ORDER * 4).then(|| model(x)).flatten() else { continue };
        let gaps = find(x, inside, &a);
        if gaps.is_empty() {
            continue;
        }
        let was: Vec<Vec<f32>> = gaps.iter().map(|g| x[g.clone()].to_vec()).collect();
        for _ in 0..ROUNDS {
            for g in &gaps {
                fill(x, g.start, g.end, &a);
            }
            a = model(x).unwrap_or(a);
        }
        gaps.iter().zip(&was).for_each(|(g, was)| after(&mut x[g.clone()], was));
    }
}

/// `s` without the clicks that stand `sense` (0 the worst alone, 1 all) out of what the sound around foretells.
pub fn declick(s: &Sample, sense: f32) -> Sample {
    let over = 40.0 - 30.0 * sense.clamp(0.0, 1.0);
    let clicks = |x: &[f32], inside: Range<usize>, a: &[f64; ORDER + 1]| {
        let error = |i: usize| a.iter().enumerate().map(|(k, c)| c * f64::from(x[i - k])).sum::<f64>().abs() as f32;
        let all: Vec<f32> = (ORDER..x.len()).map(error).collect();
        let mut sorted = all.clone();
        let mid = sorted.len() / 2;
        let usual = *sorted.select_nth_unstable_by(mid, f32::total_cmp).1;
        let most = (usual * over).max(1e-4);
        let mut gaps = Vec::new();
        let mut i = inside.start.max(ORDER);
        while i < inside.end {
            if all[i - ORDER] < most {
                i += 1;
                continue;
            }
            // Up to where the sound is as foretold again.
            let mut to = i + 1;
            let mut quiet = 0;
            while to < x.len() && quiet < 16 {
                quiet = if all[to - ORDER] < most * 0.5 { quiet + 1 } else { 0 };
                to += 1;
            }
            let to = to - quiet;
            // A drum's hit is loud for long; a click is over in a few samples.
            if to - i <= 96 {
                gaps.push(i.saturating_sub(2)..(to + 2).min(x.len()));
            }
            i = to + 1;
        }
        gaps
    };
    sides(s, |x, _| {
        let mut out = x.to_vec();
        mend(&mut out, clicks, |_, _| {});
        out
    })
}

/// `s` with its clipped tops drawn on past where they were cut, and how many there were.
pub fn declip(s: &Sample) -> (Sample, usize) {
    let count = AtomicUsize::new(0);
    let out = sides(s, |x, _| {
        let top = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let cut = top * 0.995;
        let mut out = x.to_vec();
        if top < 0.05 {
            return out;
        }
        let tops = |x: &[f32], inside: Range<usize>, _: &[f64; ORDER + 1]| {
            let step = |i: usize| (x[i] - x[i - 1]).abs();
            let mut gaps = Vec::new();
            let mut i = inside.start.max(1);
            while i < inside.end {
                let sign = x[i].signum();
                let to = i + x[i..].iter().take_while(|v| **v * sign >= cut).count();
                if (3..=GAP).contains(&(to - i)) && to < x.len() {
                    // Cut, it runs into a flat; a true peak turns as slowly inside as it came.
                    let flat = (i + 1..to).map(step).fold(0.0, f32::max);
                    if flat * 4.0 < step(i).max(step(to)) {
                        gaps.push(i..to);
                    }
                }
                i = to.max(i + 1);
            }
            gaps
        };
        mend(&mut out, tops, |now, was| {
            // It was at least as loud as where it was cut, and not without bound.
            for (v, w) in now.iter_mut().zip(was) {
                *v = w.signum() * (*v * w.signum()).clamp(w.abs(), top * 4.0);
            }
            count.fetch_add(1, Ordering::Relaxed);
        });
        out
    });
    (out, count.into_inner())
}

/// How much of `x` is at `hz`: its mean power there.
fn strength(x: &[f32], hz: f64, rate: f64) -> f64 {
    let c = 2.0 * (TAU * hz / rate).cos();
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for &v in x {
        (a, b) = (f64::from(v) + c * a - b, a);
    }
    (a * a + b * b - c * a * b) / (x.len() as f64 * x.len() as f64)
}

/// The mains hum in `s`: its pitch (50 or 60 Hz) and which of its overtones stand out.
pub fn hum(s: &Sample) -> Option<(f64, Vec<f64>)> {
    let rate = f64::from(s.rate);
    let mono: Vec<f32> = s.left.iter().zip(&s.right).take((rate * 20.0) as usize).map(|(l, r)| l + r).collect();
    if (mono.len() as f64) < rate * 0.5 {
        return None;
    }
    let found = [50.0, 60.0].map(|base| {
        let stands = |k: &f64| {
            let hz = base * k;
            // Against the sound a little to either side.
            let beside = [-7.0, -4.0, 4.0, 7.0].map(|d| strength(&mono, hz + d, rate)).iter().sum::<f64>() / 4.0;
            strength(&mono, hz, rate) > (beside * 8.0).max(1e-10)
        };
        (base, (1..=12).map(f64::from).filter(stands).map(|k| base * k).collect::<Vec<_>>())
    });
    found.into_iter().max_by_key(|f| f.1.len()).filter(|f| f.1.len() >= 2)
}

/// `s` with each of `tones` notched out.
pub fn notch(s: &Sample, tones: &[f64]) -> Sample {
    sides(s, |x, _| {
        let mut out = x.to_vec();
        for &hz in tones {
            let mut f = Biquad::default();
            // As narrow for the overtones as for the hum itself: 3 Hz.
            f.set(Shape::Notch, hz as f32, hz as f32 / 3.0, 0.0, s.rate);
            out.iter_mut().for_each(|v| *v = f.run(0, *v));
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn music(n: usize) -> Vec<f32> {
        let t = |i: usize, hz: f32| (i as f32 * hz * std::f32::consts::TAU / RATE).sin();
        (0..n).map(|i| t(i, 220.0) * 0.3 + t(i, 554.4) * 0.2 + t(i, 1318.5) * 0.1).collect()
    }

    fn worst(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn clicks_go_and_the_sound_under_them_comes_back() {
        let clean = music(48_000);
        let mut x = clean.clone();
        for (k, at) in (3_000..45_000).step_by(3_777).enumerate() {
            for i in 0..=k % 7 {
                x[at + i] += if i % 2 == 0 { 0.7 } else { -0.5 };
            }
        }
        let out = declick(&Sample::mono(RATE, x.clone()), 0.5);
        assert!(worst(&x, &clean) > 0.6);
        assert!(worst(&out.left, &clean) < 0.02, "{}", worst(&out.left, &clean));
        let same = declick(&Sample::mono(RATE, clean.clone()), 0.5);
        assert_eq!(same.left, clean, "clean sound is left alone");
    }

    #[test]
    fn clipped_tops_are_drawn_on() {
        let clean = music(48_000);
        let x: Vec<f32> = clean.iter().map(|v| v.clamp(-0.4, 0.4)).collect();
        let (out, n) = declip(&Sample::mono(RATE, x.clone()));
        assert!(n > 50, "{n}");
        let (before, after) = (worst(&x, &clean), worst(&out.left, &clean));
        assert!(after < before * 0.4, "{before} to {after}");
        assert_eq!(declip(&Sample::mono(RATE, clean.clone())).1, 0, "nothing was cut");
    }

    #[test]
    fn hum_is_found_and_taken_out_of_the_music() {
        let n = 96_000;
        let clean = music(n);
        let t = |i: usize, hz: f64| (i as f64 * hz * TAU / f64::from(RATE)).sin() as f32;
        let x: Vec<f32> = clean
            .iter()
            .enumerate()
            .map(|(i, v)| v + 0.05 * t(i, 50.0) + 0.03 * t(i, 150.0) + 0.02 * t(i, 250.0))
            .collect();
        let s = Sample::mono(RATE, x);
        let (base, tones) = hum(&s).expect("there is hum");
        assert_eq!((base, tones.clone()), (50.0, vec![50.0, 150.0, 250.0]));
        let out = notch(&s, &tones);
        assert!(
            strength(&out.left[24_000..], 50.0, f64::from(RATE))
                < strength(&s.left[24_000..], 50.0, f64::from(RATE)) * 0.01
        );
        assert!(worst(&out.left[60_000..], &clean[60_000..]) < 0.02);
        assert_eq!(hum(&Sample::mono(RATE, clean)), None);
    }
}
