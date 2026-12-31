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

/// Seconds of sound a noise that changes is taken to be the same over, and one look at how quiet it gets.
const SAME: f32 = 1.2;
const LOOK: f32 = 0.2;
/// How far the quietest of a noise, smoothed, lies under its mean, as power.
const UNDER: f32 = 1.9;

/// A noise that changes as the sound goes on: how quiet each pitch gets, by the [`LOOK`].
struct Along {
    /// Windows to a look.
    per: usize,
    looks: Vec<Vec<f32>>,
}

impl Along {
    fn of(x: &[f32], rate: f32) -> Along {
        let n = window(rate);
        let per = ((LOOK * rate / (n / DEEP) as f32) as usize).max(1);
        let mut looks: Vec<Vec<f32>> = Vec::new();
        let (mut smooth, mut count) = (vec![0.0f32; n / 2 + 1], 0);
        rework(x, n, |_, spec| {
            if count % per == 0 {
                looks.push(vec![f32::MAX; n / 2 + 1]);
            }
            let low = looks.last_mut();
            for ((s, c), low) in smooth.iter_mut().zip(spec.iter()).zip(low.into_iter().flatten()) {
                let p = c.norm_sqr();
                *s = if count < DEEP { p.max(*s) } else { *s * 0.8 + p * 0.2 };
                *low = low.min(*s);
            }
            count += 1;
        });
        // Each look takes the quietest of those about it.
        let reach = ((SAME * 0.5 / LOOK) as usize).max(1);
        let near = |k: usize| k.saturating_sub(reach)..(k + reach + 1).min(looks.len());
        let least = |k: usize, bin: usize| looks[near(k)].iter().map(|l| l[bin]).fold(f32::MAX, f32::min) * UNDER;
        let looks = (0..looks.len()).map(|k| (0..=n / 2).map(|bin| least(k, bin)).collect()).collect();
        Along { per, looks }
    }

    /// The noise at each pitch of window `w`.
    fn at(&self, w: usize) -> &[f32] {
        self.looks.get(w / self.per).or(self.looks.last()).map_or(&[], Vec::as_slice)
    }
}

/// What is taken for the noise.
#[derive(Clone, Debug, PartialEq)]
pub enum Hiss {
    /// A print taken of it.
    Learnt(Box<Print>),
    /// What the sound's quietest moments are like.
    Quietest,
    /// The quietest each pitch has been lately, for a noise that comes and goes.
    Changing,
}

/// How much of the last frame's answer the next one leans on: less lets the noise's leavings twinkle.
const LEAN: f32 = 0.97;
/// The noise is taken to be this much louder than its print, for the moments it is above its mean.
const OVER: f32 = 1.6;

/// `s` with its noise lowered by up to `db`, all of it that is under `over` decibels more than it was found to be.
pub fn denoise(s: &Sample, hiss: &Hiss, db: f32, over: f32) -> Sample {
    let n = window(s.rate);
    let floor = 10f32.powf(-db.abs() / 20.0);
    let louder = OVER * 10f32.powf(over / 10.0);
    let own;
    let print = match hiss {
        Hiss::Learnt(p) => Some(&**p),
        Hiss::Quietest => {
            own = Print::of(s, false);
            Some(&own)
        }
        Hiss::Changing => None,
    };
    sides(s, |x, side| {
        let along = print.is_none().then(|| Along::of(x, s.rate));
        let mut noise: Vec<f32> = match print {
            Some(p) => (0..=n / 2).map(|k| (p.at(side, k, n, s.rate) * louder).max(1e-12)).collect(),
            None => vec![1e-12; n / 2 + 1],
        };
        // How far each bin's sound stood over the noise in the frame before, as it was let through.
        let mut stood = vec![0.0f32; n / 2 + 1];
        let mut count = 0;
        rework(x, n, |_, spec| {
            if let Some(a) = &along {
                // Eased from look to look, so no step is heard.
                let ease = if count == 0 { 1.0 } else { 0.1 };
                noise.iter_mut().zip(a.at(count)).for_each(|(v, to)| *v += ((to * louder).max(1e-12) - *v) * ease);
            }
            count += 1;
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

/// Seconds after a sound its room is heard by itself, and how long the room takes to fall by 60 dB at most.
const LATE: f32 = 0.045;

/// `s` with the ring of its room lowered by `share` (0 to 1), a room that dies away in `secs`: what is heard at each
/// pitch a moment after a sound, no louder than that sound leaves behind, is taken to be the room's.
pub fn deroom(s: &Sample, share: f32, secs: f32) -> Sample {
    let n = window(s.rate) / 2;
    let hop = n as f32 / DEEP as f32 / s.rate;
    let late = ((LATE / hop).round() as usize).max(1);
    let fall = 10f32.powf(-6.0 * hop / secs.max(0.05));
    // What of a sound's power is still there when only the room is left.
    let left = 10f32.powf(-6.0 * LATE / secs.max(0.05));
    let floor = 0.06f32;
    sides(s, |x, _| {
        let mut past = std::collections::VecDeque::from(vec![vec![0.0f32; n / 2 + 1]; late]);
        let mut room = vec![0.0f32; n / 2 + 1];
        let mut gains = vec![1.0f32; n / 2 + 1];
        rework(x, n, |_, spec| {
            let mut now = past.pop_front().unwrap_or_default();
            for (((r, was), c), g) in room.iter_mut().zip(&mut now).zip(spec.iter_mut()).zip(&mut gains) {
                *r = (*r * fall).max(*was * left);
                let p = c.norm_sqr();
                *was = p;
                let own = (1.0 - (share * 1.5 * *r / p.max(1e-12)).min(1.0)).sqrt().max(floor);
                // Down at once but not in a jump, up as a new sound comes.
                *g += (own - *g) * if own > *g { 0.8 } else { 0.5 };
                *c *= *g;
            }
            past.push_back(now);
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

/// How long a new pitch must hold to be a new note, in seconds, and how far off it must be in semitones.
const HOLDS: f64 = 0.05;
const APART: f32 = 0.6;

/// The frames where each note of a tune starts, sung or played one note at a time.
pub fn notes(s: &Sample) -> Vec<usize> {
    use djsugar_engine::karaoke::pitch::{frame_seconds, track};
    let mono: Vec<f32> = s.left.iter().zip(&s.right).map(|(l, r)| (l + r) * 0.5).collect();
    let heard = track(&mono, s.rate as u32);
    let holds = (HOLDS / (frame_seconds(1) - frame_seconds(0))).round() as usize;
    let mut out = Vec::new();
    // The note sounding, and how long something else has been heard in its place.
    let (mut now, mut other): (Option<f32>, usize) = (None, 0);
    for (i, p) in heard.iter().enumerate() {
        let same = match (now, p) {
            (Some(n), Some(p)) => (n - p).abs() <= APART,
            (None, None) => true,
            _ => false,
        };
        if same {
            // The voice wanders: the note is where it is on the whole.
            now = now.zip(*p).map(|(n, p)| n + (p - n) * 0.1);
            other = 0;
            continue;
        }
        other += 1;
        if other < holds {
            continue;
        }
        let mut since: Vec<f32> = heard[i + 1 - other..=i].iter().flatten().copied().collect();
        since.sort_by(f32::total_cmp);
        now = since.get(since.len() / 2).copied().filter(|_| since.len() * 2 > other);
        if now.is_some() {
            out.push((frame_seconds((i + 1 - other) as u64) * f64::from(s.rate)) as usize);
        }
        other = 0;
    }
    out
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
            let hiss = if picked { Hiss::Learnt(Box::new(Print::of(&of, true))) } else { Hiss::Quietest };
            let out = denoise(&s, &hiss, 30.0, 0.0);
            let (before, after) = (power(&s.left[4_000..40_000]), power(&out.left[4_000..40_000]));
            assert!(before - after > 18.0, "hiss {before} to {after} dB, picked {picked}");
            let (tone, kept) = (power(&tone(440.0, 48_000, 0.4)), power(&out.left[60_000..90_000]));
            assert!((tone - kept).abs() < 0.5, "tone {tone} to {kept} dB");
        }
    }

    #[test]
    fn a_noise_that_grows_is_followed() {
        let n = 240_000;
        // Hiss that comes up by 20 dB half way, under a tone that comes and goes.
        let hiss: Vec<f32> =
            noise(n, 0.05).iter().enumerate().map(|(i, x)| if i < n / 2 { x * 0.1 } else { *x }).collect();
        let on = |i: usize| (i / 24_000) % 2 == 1;
        let x = hiss.iter().zip(tone(440.0, n, 0.4)).enumerate().map(|(i, (h, t))| if on(i) { h + t } else { *h });
        let s = Sample::mono(RATE, x.collect());
        let out = denoise(&s, &Hiss::Changing, 30.0, 0.0);
        for at in [50_000..70_000, 194_000..214_000] {
            let (before, after) = (power(&s.left[at.clone()]), power(&out.left[at.clone()]));
            assert!(before - after > 14.0, "{at:?}: {before} to {after} dB");
        }
        let (tone, kept) = (power(&tone(440.0, 48_000, 0.4)), power(&out.left[220_000..238_000]));
        assert!((tone - kept).abs() < 1.0, "tone {tone} to {kept} dB");
        let fixed = denoise(&s, &Hiss::Quietest, 30.0, 0.0);
        let late = 194_000..214_000;
        assert!(power(&fixed.left[late.clone()]) > power(&out.left[late]) + 6.0, "one print does not do for both");
    }

    #[test]
    fn the_ring_of_a_room_is_lowered_and_the_sound_in_it_kept() {
        // Short bursts, and what a room of half a second makes of them.
        let mut dry = vec![0.0f32; 96_000];
        for at in (4_800..90_000).step_by(24_000) {
            for (i, v) in noise(2_400, 0.5).iter().enumerate() {
                dry[at + i] += v;
            }
        }
        let tail: Vec<f32> = noise(24_000, 1.0)
            .iter()
            .enumerate()
            .map(|(i, v)| v * 0.02 * 10f32.powf(-3.0 * i as f32 / 24_000.0))
            .collect();
        let mut wet = dry.clone();
        for (at, d) in dry.iter().enumerate().filter(|d| *d.1 != 0.0) {
            wet[at..].iter_mut().zip(&tail).for_each(|(w, t)| *w += d * t);
        }
        let s = Sample::mono(RATE, wet);
        let out = deroom(&s, 1.0, 0.5);
        let ring = 4_800 + 2_400 + 4_800..4_800 + 2_400 + 14_400;
        let (before, after) = (power(&s.left[ring.clone()]), power(&out.left[ring]));
        assert!(before - after > 9.0, "the ring {before} to {after} dB");
        let own = 28_800..31_000;
        let (before, after) = (power(&s.left[own.clone()]), power(&out.left[own]));
        assert!(before - after < 1.5, "the sound {before} to {after} dB");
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
    fn a_tune_is_cut_where_its_notes_change() {
        // Four notes of 0.4 s, a rest after the second, the last two joined.
        let mut x = Vec::new();
        for hz in [220.0, 330.0, 0.0, 262.0, 294.0] {
            x.extend(tone(hz, 19_200, 0.4));
        }
        let got = notes(&Sample::mono(RATE, x));
        assert_eq!(got.len(), 4, "{got:?}");
        for (g, w) in got.iter().zip([0, 19_200, 57_600, 76_800]) {
            assert!(g.abs_diff(w) < 2_000, "{got:?}");
        }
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
