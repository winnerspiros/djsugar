//! Loudness of a rendered mix after ITU-R BS.1770: integrated and short-term LUFS with gating, true peak from
//! four-times oversampling, the stereo correlation, a third-octave spectrum and the EQ moves it suggests.
//! Runs off the audio thread on whole renders.

use std::f64::consts::PI;

/// Third-octave band centres from 25 Hz to 16 kHz.
pub const BANDS: [f32; 29] = [
    25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0, 1000.0,
    1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10_000.0, 12_500.0, 16_000.0,
];

/// Where streaming services play music, in LUFS, and the true peak left under full scale.
pub const STREAMING: f32 = -14.0;
pub const CEILING: f32 = -1.0;

/// The measures of one render. Silence reads as `f32::NEG_INFINITY` loudness.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub integrated: f32,
    pub short_max: f32,
    pub true_peak: f32,
    /// From -1 (out of phase) through 0 (unrelated) to 1 (mono).
    pub correlation: f32,
    /// Level of each of [`BANDS`] in dB, relative to the loudest band.
    pub spectrum: [f32; BANDS.len()],
}

/// One EQ move: a band centre in Hz and the gain in dB that would even the spectrum out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub freq: f32,
    pub gain: f32,
}

#[derive(Clone, Copy)]
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Filter {
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The two K-weighting stages for `rate`: the head's high shelf, then the low cut.
fn k_weighting(rate: f64) -> [Filter; 2] {
    let (f0, gain, q) = (1_681.974_450_955_533, 3.999_843_853_973_347, 0.707_175_236_955_42);
    let k = (PI * f0 / rate).tan();
    let vh = 10f64.powf(gain / 20.0);
    let vb = vh.powf(0.499_666_774_154_542);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Filter {
        b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        z: [0.0; 2],
    };
    let (f0, q) = (38.135_470_876_024, 0.500_327_037_323_877);
    let k = (PI * f0 / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    let low_cut =
        Filter { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], z: [0.0; 2] };
    [shelf, low_cut]
}

fn lufs(power: f64) -> f32 {
    if power <= 0.0 { f32::NEG_INFINITY } else { (-0.691 + 10.0 * power.log10()) as f32 }
}

/// Measures a stereo render at `rate`.
pub fn measure(left: &[f32], right: &[f32], rate: f32) -> Report {
    let rate64 = f64::from(rate);
    let n = left.len().min(right.len());
    // Power of each 100 ms hop after K-weighting; blocks and windows are sums of hops.
    let hop = (rate64 * 0.1).round().max(1.0) as usize;
    let (mut kl, mut kr) = (k_weighting(rate64), k_weighting(rate64));
    let mut hops = Vec::with_capacity(n / hop + 1);
    let (mut acc, mut lr, mut ll, mut rr) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for i in 0..n {
        let (l, r) = (f64::from(left[i]), f64::from(right[i]));
        let (a, b) = (kl[0].run(l), kr[0].run(r));
        let (a, b) = (kl[1].run(a), kr[1].run(b));
        acc += a * a + b * b;
        lr += l * r;
        ll += l * l;
        rr += r * r;
        if (i + 1) % hop == 0 {
            hops.push(acc / hop as f64);
            acc = 0.0;
        }
    }
    let window = |len: usize| -> Vec<f64> { hops.windows(len).map(|w| w.iter().sum::<f64>() / len as f64).collect() };
    let blocks = window(4);
    let loud: Vec<f64> = blocks.iter().copied().filter(|&p| lufs(p) > -70.0).collect();
    let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    let gate = lufs(mean(&loud)) - 10.0;
    let kept: Vec<f64> = loud.into_iter().filter(|&p| lufs(p) > gate).collect();
    let short_max = window(30).into_iter().map(lufs).fold(f32::NEG_INFINITY, f32::max);
    let correlation = if ll > 0.0 && rr > 0.0 { (lr / (ll * rr).sqrt()) as f32 } else { 0.0 };
    Report {
        integrated: lufs(mean(&kept)),
        short_max,
        true_peak: true_peak(left).max(true_peak(right)),
        correlation,
        spectrum: spectrum(left, right, rate),
    }
}

/// Taps either side of a point the oversampler reads between samples.
const TAPS: usize = 8;

/// The highest level between samples, in dBTP, read at four points per sample through a windowed sinc.
fn true_peak(x: &[f32]) -> f32 {
    let mut table = [[0.0f32; 2 * TAPS]; 3];
    for (ph, row) in table.iter_mut().enumerate() {
        let frac = (ph + 1) as f64 / 4.0;
        for (k, w) in row.iter_mut().enumerate() {
            let t = k as f64 - (TAPS as f64 - 1.0) - frac;
            let sinc = if t.abs() < 1e-9 { 1.0 } else { (PI * t).sin() / (PI * t) };
            let hann = 0.5 + 0.5 * (PI * t / (TAPS as f64 + 1.0)).cos();
            *w = (sinc * hann) as f32;
        }
    }
    let mut peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    for i in TAPS - 1..x.len().saturating_sub(TAPS) {
        let near = &x[i + 1 - TAPS..=i + TAPS];
        for row in &table {
            let v: f32 = near.iter().zip(row).map(|(a, b)| a * b).sum();
            peak = peak.max(v.abs());
        }
    }
    20.0 * peak.max(1e-9).log10()
}

const FFT: usize = 4096;
/// The most frames averaged, spread over the song, so long songs cost the same.
const FRAMES: usize = 96;

/// An in-place radix-2 FFT of `re` and `im`, both [`FFT`] long.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

fn spectrum(left: &[f32], right: &[f32], rate: f32) -> [f32; BANDS.len()] {
    let n = left.len().min(right.len());
    let mut power = [0.0f64; BANDS.len()];
    if n >= FFT {
        let frames = ((n - FFT) / FFT + 1).min(FRAMES);
        let stride = if frames > 1 { (n - FFT) / (frames - 1) } else { 0 };
        let (mut re, mut im) = (vec![0.0f32; FFT], vec![0.0f32; FFT]);
        let edge = |i: usize| BANDS[i] * 2f32.powf(-1.0 / 6.0);
        for f in 0..frames {
            let at = f * stride;
            for i in 0..FFT {
                let hann = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos();
                re[i] = (left[at + i] + right[at + i]) * 0.5 * hann;
                im[i] = 0.0;
            }
            fft(&mut re, &mut im);
            for bin in 1..FFT / 2 {
                let hz = bin as f32 * rate / FFT as f32;
                let band = (0..BANDS.len()).rev().find(|&b| hz >= edge(b));
                if let Some(b) = band.filter(|&b| hz < BANDS[b] * 2f32.powf(1.0 / 6.0)) {
                    power[b] += f64::from(re[bin] * re[bin] + im[bin] * im[bin]);
                }
            }
        }
    }
    let top = power.iter().copied().fold(1e-30, f64::max);
    power.map(|p| (10.0 * (p.max(1e-30) / top).log10()).max(-90.0) as f32)
}

/// Up to three EQ moves that bring the spectrum toward its own even tilt (clamped to a musical slope).
pub fn suggest(spectrum: &[f32; BANDS.len()]) -> Vec<Move> {
    let used: Vec<(f32, f32)> =
        BANDS.iter().zip(spectrum).filter(|&(_, &db)| db > -80.0).map(|(&f, &db)| (f.log2(), db)).collect();
    if used.len() < 6 {
        return Vec::new();
    }
    let n = used.len() as f32;
    let (mx, my) = (used.iter().map(|u| u.0).sum::<f32>() / n, used.iter().map(|u| u.1).sum::<f32>() / n);
    let sxy: f32 = used.iter().map(|&(x, y)| (x - mx) * (y - my)).sum();
    let sxx: f32 = used.iter().map(|&(x, _)| (x - mx).powi(2)).sum();
    let slope = (sxy / sxx.max(1e-6)).clamp(-5.0, -2.0);
    let fit = |x: f32| my + slope * (x - mx);
    // Residuals smoothed over neighbours, so one narrow band does not count as a problem.
    let off: Vec<f32> = used.iter().map(|&(x, y)| y - fit(x)).collect();
    let smooth: Vec<f32> = (0..off.len())
        .map(|i| {
            let s = &off[i.saturating_sub(1)..(i + 2).min(off.len())];
            s.iter().sum::<f32>() / s.len() as f32
        })
        .collect();
    let mut order: Vec<usize> = (0..smooth.len()).filter(|&i| smooth[i].abs() >= 3.0).collect();
    order.sort_by(|&a, &b| smooth[b].abs().total_cmp(&smooth[a].abs()));
    let mut moves: Vec<Move> = Vec::new();
    for i in order {
        let freq = used[i].0.exp2();
        if moves.len() < 3 && moves.iter().all(|m| (m.freq.log2() - freq.log2()).abs() > 1.0) {
            moves.push(Move { freq, gain: (-smooth[i] * 0.5).clamp(-6.0, 6.0) });
        }
    }
    moves
}

/// The gain in dB that brings `report` to `target` LUFS; the limiter after it holds the true peak.
pub fn gain_to(report: &Report, target: f32) -> f32 {
    if report.integrated.is_finite() { (target - report.integrated).clamp(-24.0, 24.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, amp: f32, secs: f32, rate: f32) -> Vec<f32> {
        (0..(secs * rate) as usize).map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / rate + 0.3).sin()).collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_full_scale_sine_in_both_channels_reads_zero_lufs_and_zero_true_peak() {
        let rate = 48_000.0;
        let s = sine(997.0, 1.0, 5.0, rate);
        let r = measure(&s, &s, rate);
        assert!((r.integrated - 0.0).abs() < 0.2, "{}", r.integrated);
        assert!((r.short_max - 0.0).abs() < 0.2, "{}", r.short_max);
        assert!(r.true_peak.abs() < 0.2, "{}", r.true_peak);
        assert!((r.correlation - 1.0).abs() < 1e-3);
        let quiet: Vec<f32> = s.iter().map(|v| v * 0.1).collect();
        assert!((measure(&quiet, &quiet, rate).integrated + 20.0).abs() < 0.2, "ten times quieter is 20 dB down");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_true_peak_sees_what_falls_between_samples() {
        // A quarter-rate sine sampled at 45 degrees never lands on its crest.
        let rate = 48_000.0;
        let s: Vec<f32> = (0..48_000).map(|i| (std::f32::consts::FRAC_PI_2 * i as f32 + 0.785).sin()).collect();
        let sample_peak = 20.0 * s.iter().fold(0.0f32, |m, v| m.max(v.abs())).log10();
        let r = measure(&s, &s, rate);
        assert!(sample_peak < -2.5 && r.true_peak > -0.5, "{sample_peak} {}", r.true_peak);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn silence_and_out_of_phase_channels_read_as_such_and_gain_meets_the_target() {
        let rate = 44_100.0;
        let quiet = vec![0.0; 44_100 * 2];
        assert_eq!(measure(&quiet, &quiet, rate).integrated, f32::NEG_INFINITY);
        let s = sine(440.0, 0.5, 3.0, rate);
        let flipped: Vec<f32> = s.iter().map(|v| -v).collect();
        let r = measure(&s, &flipped, rate);
        assert!(r.correlation < -0.99);
        let g = gain_to(&r, STREAMING);
        let louder: Vec<f32> = s.iter().map(|v| v * 10f32.powf(g / 20.0)).collect();
        let back: Vec<f32> = louder.iter().map(|v| -v).collect();
        assert!((measure(&louder, &back, rate).integrated - STREAMING).abs() < 0.1);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_spectrum_finds_a_tone_and_suggests_cutting_a_boomy_low_end() {
        let rate = 48_000.0;
        let tone = sine(1000.0, 0.5, 2.0, rate);
        let r = measure(&tone, &tone, rate);
        let at = BANDS.iter().position(|&b| b == 1000.0).unwrap();
        assert_eq!(r.spectrum[at], 0.0, "1 kHz is the loudest band");
        assert!(r.spectrum[at + 3] < -30.0);
        // An even tilt with a 12 dB hump around 100 Hz.
        let mut spec = BANDS.map(|f| -3.0 * (f / 1000.0).log2());
        for (s, f) in spec.iter_mut().zip(BANDS) {
            *s += 12.0 * (-(f / 100.0).log2().powi(2) * 4.0).exp();
        }
        let moves = suggest(&spec);
        assert!(!moves.is_empty() && (moves[0].freq - 100.0).abs() < 30.0 && moves[0].gain < -2.0, "{moves:?}");
        assert!(suggest(&BANDS.map(|f| -3.0 * (f / 1000.0).log2())).is_empty(), "an even tilt needs nothing");
    }
}
