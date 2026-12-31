//! The editor's work on the spectrum: the picture of it, taking noise out by a print of it, lowering or keeping a
//! box of time and pitch, and hearing where the hits are.

use std::f32::consts::TAU;

use djsugar_studio::Sample;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;

/// A window's length at `rate`: the power of two nearest 43 ms, four windows deep.
pub fn window(rate: f32) -> usize {
    ((rate / 23.4) as usize).max(128).next_power_of_two()
}

const DEEP: usize = 4;

fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).collect()
}

/// `x` taken apart into overlapping spectra, each handed to `work` in order with the frame at its middle (before
/// the start for the first ones), and put together again.
fn rework(x: &[f32], n: usize, mut work: impl FnMut(isize, &mut [Complex32])) -> Vec<f32> {
    let hop = n / DEEP;
    let mut plan = RealFftPlanner::<f32>::new();
    let (fwd, inv) = (plan.plan_fft_forward(n), plan.plan_fft_inverse(n));
    let shape = hann(n);
    // Hann in and out four deep sums to one and a half.
    let scale = 1.0 / (1.5 * n as f32);
    let (mut time, mut spec) = (fwd.make_input_vec(), fwd.make_output_vec());
    let mut scratch = vec![Complex32::default(); fwd.get_scratch_len().max(inv.get_scratch_len())];
    let mut out = vec![0.0; x.len()];
    let lead = n - hop;
    let mut start = -(lead as isize);
    while start < x.len() as isize {
        let from = start.max(0) as usize;
        let to = ((start + n as isize) as usize).min(x.len());
        let skip = (from as isize - start) as usize;
        time.fill(0.0);
        for ((t, v), w) in time[skip..].iter_mut().zip(&x[from..to]).zip(&shape[skip..]) {
            *t = v * w;
        }
        // Neither can fail: every buffer is the plan's own length.
        let _ = fwd.process_with_scratch(&mut time, &mut spec, &mut scratch);
        work(start + (n / 2) as isize, &mut spec);
        (spec[0].im, spec[n / 2].im) = (0.0, 0.0);
        let _ = inv.process_with_scratch(&mut spec, &mut time, &mut scratch);
        for ((o, t), w) in out[from..to].iter_mut().zip(&time[skip..]).zip(&shape[skip..]) {
            *o += t * w * scale;
        }
        start += hop as isize;
    }
    out
}

/// Both sides worked at once, each on a thread of its own.
pub fn sides(s: &Sample, f: impl Fn(&[f32], usize) -> Vec<f32> + Sync) -> Sample {
    let (left, right) = std::thread::scope(|t| {
        // One channel twice is worked once.
        let right = (s.left != s.right).then(|| t.spawn(|| f(&s.right, 1)));
        let left = f(&s.left, 0);
        let right = right.map_or_else(|| left.clone(), |r| r.join().unwrap_or_else(|_| s.right.clone()));
        (left, right)
    });
    Sample { rate: s.rate, left, right }
}

/// How loud a noise is at each pitch: its mean power by bin, for each side.
#[derive(Clone, Debug, PartialEq)]
pub struct Print {
    rate: f32,
    power: [Vec<f32>; 2],
}

/// The share of the quietest frames a print is made of when no part was picked, the very quietest left out.
const QUIETEST: std::ops::Range<f32> = 0.01..0.1;

impl Print {
    /// Of `s`, all noise when `picked`, else of its quietest moments.
    pub fn of(s: &Sample, picked: bool) -> Print {
        let n = window(s.rate);
        let side = |x: &[f32]| {
            let mut frames: Vec<(f32, Vec<f32>)> = Vec::new();
            let len = x.len() as isize;
            rework(x, n, |at, spec| {
                // Only windows wholly inside: part of one is quieter than the noise is.
                if at >= (n / 2) as isize && at + (n / 2) as isize <= len {
                    let p: Vec<f32> = spec.iter().map(Complex32::norm_sqr).collect();
                    let all: f32 = p.iter().sum();
                    if all > 1e-9 {
                        frames.push((all, p));
                    }
                }
            });
            if !picked {
                frames.sort_by(|a, b| a.0.total_cmp(&b.0));
                let at = |share: f32| (frames.len() as f32 * share) as usize;
                let (from, to) = (at(QUIETEST.start), at(QUIETEST.end).max(at(QUIETEST.start) + 1));
                frames = frames.drain(from.min(frames.len())..to.min(frames.len())).collect();
            }
            let mut mean = vec![0.0; n / 2 + 1];
            for (_, p) in &frames {
                mean.iter_mut().zip(p).for_each(|(m, v)| *m += v / frames.len() as f32);
            }
            mean
        };
        Print { rate: s.rate, power: [side(&s.left), side(&s.right)] }
    }

    /// Its power at bin `k` of windows of `n` at `rate`, which may not be the print's own.
    fn at(&self, side: usize, k: usize, n: usize, rate: f32) -> f32 {
        let own = window(self.rate);
        let p = &self.power[side];
        let bin = k as f32 * rate / n as f32 * own as f32 / self.rate;
        p.get(bin.round() as usize).copied().unwrap_or(0.0)
    }
}

/// How much of the last frame's answer the next one leans on: less lets the noise's leavings twinkle.
const LEAN: f32 = 0.97;
/// The noise is taken to be this much louder than its print, for the moments it is above its mean.
const OVER: f32 = 1.6;

/// `s` with the noise of `print` lowered by up to `db`.
pub fn denoise(s: &Sample, print: &Print, db: f32) -> Sample {
    let n = window(s.rate);
    let floor = 10f32.powf(-db.abs() / 20.0);
    sides(s, |x, side| {
        let noise: Vec<f32> = (0..=n / 2).map(|k| (print.at(side, k, n, s.rate) * OVER).max(1e-12)).collect();
        // How far each bin's sound stood over the noise in the frame before, as it was let through.
        let mut stood = vec![0.0f32; n / 2 + 1];
        rework(x, n, |_, spec| {
            for ((c, &v), before) in spec.iter_mut().zip(&noise).zip(&mut stood) {
                let now = c.norm_sqr() / v;
                let over = LEAN * *before + (1.0 - LEAN) * (now - 1.0).max(0.0);
                let gain = over / (1.0 + over);
                *before = gain * gain * now;
                *c *= gain.max(floor);
            }
        })
    })
}

/// `s` with the pitches `lo..hi` (in Hz) at `inside` gain and all others at `outside`.
pub fn band(s: &Sample, (lo, hi): (f32, f32), inside: f32, outside: f32) -> Sample {
    let n = window(s.rate);
    let bin = s.rate / n as f32;
    // Two bins of slope each side, so the edge does not ring.
    let gains: Vec<f32> = (0..=n / 2)
        .map(|k| {
            let hz = k as f32 * bin;
            let t = ((hz - lo) / (2.0 * bin) + 1.0).min((hi - hz) / (2.0 * bin) + 1.0).clamp(0.0, 1.0);
            outside + (inside - outside) * t
        })
        .collect();
    sides(s, |x, _| rework(x, n, |_, spec| spec.iter_mut().zip(&gains).for_each(|(c, g)| *c *= *g)))
}

/// The lowest and highest pitch the picture shows.
pub const LOW: f32 = 30.0;
pub const HIGH: f32 = 20_000.0;

/// The pitch at height `u` of the picture, 0 its bottom and 1 its top; and the way back.
pub fn pitch_at(u: f32) -> f32 {
    LOW * (HIGH / LOW).powf(u)
}

pub fn height_of(hz: f32) -> f32 {
    (hz.max(1.0) / LOW).ln() / (HIGH / LOW).ln()
}

/// A colour of the picture for a level 0 to 1: dark, blue, amber, white.
fn heat(v: f32) -> [u8; 4] {
    const STOPS: [[f32; 3]; 5] =
        [[10.0, 11.0, 14.0], [24.0, 48.0, 92.0], [60.0, 160.0, 190.0], [255.0, 179.0, 92.0], [255.0, 246.0, 230.0]];
    let at = v.clamp(0.0, 1.0) * (STOPS.len() - 1) as f32;
    let i = (at as usize).min(STOPS.len() - 2);
    let mix = |c: usize| (STOPS[i][c] + (STOPS[i + 1][c] - STOPS[i][c]) * (at - i as f32)) as u8;
    [mix(0), mix(1), mix(2), 255]
}

/// Decibels under full scale the picture's darkest stands for.
const DARK: f32 = 96.0;

/// A picture `w` by `h` of the spectrum of `read(from, len)`'s sound (both sides summed), its first column at frame
/// `from` and each `per` frames on. High pitches on top.
pub fn picture(
    read: impl Fn(i64, usize) -> Vec<f32>,
    rate: f32,
    (from, per): (f64, f64),
    w: usize,
    h: usize,
) -> Vec<u8> {
    let n = window(rate);
    let fwd = RealFftPlanner::<f32>::new().plan_fft_forward(n);
    let (mut time, mut spec, mut scratch) = (fwd.make_input_vec(), fwd.make_output_vec(), fwd.make_scratch_vec());
    let shape = hann(n);
    // Each row's bins: between two when it is narrower than one, the loudest of them when wider.
    let bin = |row: f32| pitch_at(1.0 - row / h as f32) * n as f32 / rate;
    let rows: Vec<(f32, f32)> = (0..h).map(|y| (bin(y as f32 + 1.0), bin(y as f32))).collect();
    let mut out = vec![0; w * h * 4];
    let looks = ((per / n as f64).ceil() as usize).clamp(1, 3);
    let mut db = vec![0.0f32; n / 2 + 2];
    for x in 0..w {
        db.fill(0.0);
        for k in 0..looks {
            let mid = from + (x as f64 + (k as f64 + 0.5) / looks as f64) * per;
            let got = read(mid as i64 - n as i64 / 2, n);
            time.iter_mut().zip(&got).zip(&shape).for_each(|((t, v), w)| *t = v * w);
            let _ = fwd.process_with_scratch(&mut time, &mut spec, &mut scratch);
            db.iter_mut().zip(&spec).for_each(|(d, c)| *d = d.max(c.norm_sqr()));
        }
        for d in &mut db {
            // A full-scale sine reads 0 dB through the window.
            *d = 1.0 + 10.0 * (*d * 16.0 / (n * n) as f32).max(1e-12).log10() / DARK;
        }
        for (y, &(a, b)) in rows.iter().enumerate() {
            let last = (n / 2) as f32;
            let v = if b - a < 1.0 {
                let m = ((a + b) * 0.5).min(last);
                let i = m as usize;
                db[i] + (db[i + 1] - db[i]) * (m - i as f32)
            } else {
                db[(a.min(last) as usize)..=(b.min(last) as usize)].iter().copied().fold(0.0, f32::max)
            };
            let v = if a > last { 0.0 } else { v };
            out[(y * w + x) * 4..][..4].copy_from_slice(&heat(v));
        }
    }
    out
}

/// Frames where something is struck, by how suddenly the spectrum grows: `sense` 0 only the hardest, 1 every touch.
pub fn hits(s: &Sample, sense: f32) -> Vec<usize> {
    let n = (window(s.rate) / 2).max(64);
    let hop = n / 4;
    if s.len() < n {
        return Vec::new();
    }
    let fwd = RealFftPlanner::<f32>::new().plan_fft_forward(n);
    let (mut time, mut spec, mut scratch) = (fwd.make_input_vec(), fwd.make_output_vec(), fwd.make_scratch_vec());
    let shape = hann(n);
    let mono: Vec<f32> = s.left.iter().zip(&s.right).map(|(l, r)| (l + r) * 0.5).collect();
    let loudest = mono.iter().fold(0.0f32, |m, x| m.max(x.abs())).max(1e-6);
    let mut last = vec![0.0f32; n / 2 + 1];
    // Silence ahead, so a hit on the first frame grows out of something.
    let lead = n - hop;
    let grown: Vec<f32> = (0..(mono.len() + lead - n) / hop + 1)
        .map(|i| {
            let skip = lead.saturating_sub(i * hop);
            time[..skip].fill(0.0);
            let x = &mono[(i * hop).saturating_sub(lead)..];
            time[skip..].iter_mut().zip(x).zip(&shape[skip..]).for_each(|((t, v), w)| *t = v / loudest * w);
            let _ = fwd.process_with_scratch(&mut time, &mut spec, &mut scratch);
            let mut sum = 0.0;
            for (c, l) in spec.iter().zip(&mut last) {
                let v = (1.0 + 20.0 * c.norm() / (n as f32).sqrt()).ln();
                sum += (v - *l).max(0.0);
                *l = v;
            }
            sum / last.len() as f32
        })
        .collect();
    let least = 0.02 + 0.25 * (1.0 - sense.clamp(0.0, 1.0)).powi(2);
    let gap = (s.rate * 0.05) as usize;
    let mut near: Vec<f32> = Vec::new();
    let mut out: Vec<usize> = Vec::new();
    for (i, &v) in grown.iter().enumerate() {
        let (a, b) = (i.saturating_sub(3), (i + 4).min(grown.len()));
        if v < least || grown[a..b].iter().any(|&o| o > v) {
            continue;
        }
        near.clear();
        near.extend(&grown[i.saturating_sub(24)..(i + 24).min(grown.len())]);
        near.sort_by(f32::total_cmp);
        if v < near[near.len() / 2] * 1.8 + least {
            continue;
        }
        let at = rise(&mono, (i * hop).saturating_sub(lead), n);
        if out.last().is_none_or(|&l| at >= l + gap) {
            out.push(at);
        }
    }
    out
}

/// The frame in `x[from..from + n]` just before its level jumps the most.
fn rise(x: &[f32], from: usize, n: usize) -> usize {
    const STEP: usize = 32;
    let level = |at: usize| {
        let b = &x[at.min(x.len())..(at + STEP).min(x.len())];
        b.iter().map(|v| v * v).sum::<f32>() + 1e-7
    };
    let from = from.saturating_sub(STEP * 4);
    let grows = |at: usize| {
        (level(at) + level(at + STEP)) / (level(at.saturating_sub(STEP)) + level(at.saturating_sub(STEP * 2)))
    };
    let steps = (from..(from + n + STEP * 4).min(x.len())).step_by(STEP);
    // The first frames rise out of nothing at all.
    if from == 0 && level(0) > 1e-5 {
        return 0;
    }
    steps.filter(|&a| a >= STEP * 2).max_by(|&a, &b| grows(a).total_cmp(&grows(b))).unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, n: usize, level: f32) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * hz * TAU / RATE).sin() * level).collect()
    }

    fn noise(n: usize, level: f32) -> Vec<f32> {
        let mut x = djsugar_studio::dsp::Noise::default();
        (0..n).map(|_| x.white() * level).collect()
    }

    fn power(x: &[f32]) -> f32 {
        10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).max(1e-12).log10()
    }

    #[test]
    fn taken_apart_and_put_together_it_is_the_same() {
        let x = noise(10_000, 0.5);
        let y = rework(&x, window(RATE), |_, _| {});
        let worst = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-5, "{worst}");
    }

    #[test]
    fn denoise_takes_the_hiss_and_leaves_the_tone() {
        let n = 96_000;
        let hiss = noise(n, 0.05);
        let mut x: Vec<f32> = hiss.clone();
        // A second of hiss alone, then the tone in it.
        x[48_000..].iter_mut().zip(tone(440.0, 48_000, 0.4)).for_each(|(a, b)| *a += b);
        let s = Sample::mono(RATE, x);
        for picked in [true, false] {
            let of = if picked { s.trimmed(0, 40_000) } else { s.clone() };
            let out = denoise(&s, &Print::of(&of, picked), 30.0);
            let (before, after) = (power(&s.left[4_000..40_000]), power(&out.left[4_000..40_000]));
            assert!(before - after > 18.0, "hiss {before} to {after} dB, picked {picked}");
            let (tone, kept) = (power(&tone(440.0, 48_000, 0.4)), power(&out.left[60_000..90_000]));
            assert!((tone - kept).abs() < 0.5, "tone {tone} to {kept} dB");
        }
    }

    #[test]
    fn a_band_is_erased_or_kept_alone() {
        let n = 48_000;
        let both: Vec<f32> = tone(300.0, n, 0.3).iter().zip(tone(3000.0, n, 0.3)).map(|(a, b)| a + b).collect();
        let s = Sample::mono(RATE, both);
        let mid = 8_000..40_000;
        let without = band(&s, (2000.0, 4000.0), 0.0, 1.0);
        let left: Vec<f32> =
            without.left[mid.clone()].iter().zip(&tone(300.0, n, 0.3)[mid.clone()]).map(|(a, b)| a - b).collect();
        assert!(power(&left) < -60.0, "only the low tone stays: {}", power(&left));
        let only = band(&s, (2000.0, 4000.0), 1.0, 0.0);
        assert!((power(&only.left[mid]) - power(&tone(3000.0, n, 0.3))).abs() < 0.1);
    }

    #[test]
    fn hits_are_found_where_they_are_struck() {
        let struck = [0usize, 12_000, 24_300, 30_000, 41_111];
        let mut x = noise(60_000, 0.002);
        for (k, &at) in struck.iter().enumerate() {
            let hz = [80.0, 900.0, 200.0, 4000.0, 120.0][k];
            for i in 0..6_000 {
                x[at + i] += (i as f32 * hz * TAU / RATE).cos() * 0.6 * (-(i as f32) / 1500.0).exp();
            }
        }
        let got = hits(&Sample::mono(RATE, x), 0.6);
        assert_eq!(got.len(), struck.len(), "{got:?}");
        for (g, w) in got.iter().zip(struck) {
            assert!(g.abs_diff(w) <= 96, "{got:?}");
        }
        assert!(hits(&Sample::mono(RATE, vec![0.0; 9_000]), 1.0).is_empty(), "silence has none");
    }

    #[test]
    fn the_picture_is_brightest_at_the_pitch_that_sounds() {
        let x = tone(1000.0, 48_000, 0.8);
        let (w, h) = (16, 100);
        let read = |at: i64, n: usize| (at..at + n as i64).map(|i| x.get(i as usize).copied().unwrap_or(0.0)).collect();
        let px = picture(read, RATE, (0.0, 3000.0), w, h);
        let bright = |y: usize| px[(y * w + 8) * 4..][..3].iter().map(|&v| u32::from(v)).sum::<u32>();
        let top = (0..h).max_by_key(|&y| bright(y)).unwrap();
        let want = ((1.0 - height_of(1000.0)) * h as f32) as usize;
        assert!(top.abs_diff(want) <= 2, "row {top}, wanted {want}");
        assert!((pitch_at(height_of(440.0)) - 440.0).abs() < 0.1);
    }
}
