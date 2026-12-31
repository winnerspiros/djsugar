//! Loudness after ITU-R BS.1770 and EBU Tech 3341/3342: momentary, short-term and gated integrated LUFS, loudness
//! range, true peak from four-times oversampling and the stereo correlation. [`measure`] takes a whole render and adds
//! a third-octave spectrum with the EQ moves it suggests; [`Meter`] follows the master as it plays, on the audio
//! thread without allocating; [`Analyser`] turns the newest samples into a spectrum to draw.

use std::f64::consts::PI;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::fx::{EffectKind, EffectSpec, PARAM_EQ_BAND, PARAM_EQ_BANDS, param_eq_curve};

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
    pub momentary_max: f32,
    pub short_max: f32,
    /// Loudness range in LU: how far the quiet and the loud parts are apart.
    pub range: f32,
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

/// A second-order filter over both channels at once.
#[derive(Clone, Copy, Debug)]
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    z: [[f64; 2]; 2],
}

impl Filter {
    #[inline]
    fn run(&mut self, x: [f64; 2]) -> [f64; 2] {
        let mut y = [0.0; 2];
        for c in 0..2 {
            y[c] = self.b[0] * x[c] + self.z[0][c];
            // The terms without `y` first: the next sample waits for as little as can be.
            self.z[0][c] = (self.b[1] * x[c] + self.z[1][c]) - self.a[0] * y[c];
            self.z[1][c] = self.b[2] * x[c] - self.a[1] * y[c];
        }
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
        z: [[0.0; 2]; 2],
    };
    let (f0, q) = (38.135_470_876_024, 0.500_327_037_323_877);
    let k = (PI * f0 / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    let low_cut =
        Filter { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], z: [[0.0; 2]; 2] };
    [shelf, low_cut]
}

fn lufs(power: f64) -> f32 {
    if power <= 0.0 { f32::NEG_INFINITY } else { (-0.691 + 10.0 * power.log10()) as f32 }
}

/// What 100 ms of sound measured: K-weighted power, and the channels' products for the correlation.
#[derive(Clone, Copy, Debug, Default)]
struct Hop {
    power: f64,
    lr: f64,
    ll: f64,
    rr: f64,
}

/// Hops in a momentary (400 ms) and a short-term (3 s) window.
const MOMENTARY: usize = 4;
const SHORT: usize = 30;

/// Cuts a stream into [`Hop`]s; windows are sums of them.
#[derive(Debug)]
struct Hops {
    filters: [Filter; 2],
    len: usize,
    at: usize,
    sum: Hop,
}

impl Hops {
    fn new(rate: f64) -> Self {
        let len = (rate * 0.1).round().max(1.0) as usize;
        Self { filters: k_weighting(rate), len, at: 0, sum: Hop::default() }
    }

    /// Runs `left` and `right` through and hands each finished hop to `done`.
    fn push(&mut self, mut left: &[f32], mut right: &[f32], mut done: impl FnMut(Hop)) {
        while !left.is_empty() {
            let n = (self.len - self.at).min(left.len());
            let (l, r);
            (l, left) = left.split_at(n);
            (r, right) = right.split_at(n);
            let (mut f, mut s) = (self.filters, self.sum);
            for (&l, &r) in l.iter().zip(r) {
                let (l, r) = (f64::from(l), f64::from(r));
                let [a, b] = f[0].run([l, r]);
                let [a, b] = f[1].run([a, b]);
                s.power += a * a + b * b;
                s.lr += l * r;
                s.ll += l * l;
                s.rr += r * r;
            }
            (self.filters, self.sum) = (f, s);
            self.at += n;
            if self.at == self.len {
                let mut hop = std::mem::take(&mut self.sum);
                hop.power /= self.len as f64;
                self.at = 0;
                done(hop);
            }
        }
    }
}

fn correlation(h: Hop) -> f32 {
    if h.ll > 0.0 && h.rr > 0.0 { (h.lr / (h.ll * h.rr).sqrt()) as f32 } else { 0.0 }
}

/// Quietest loudness that counts, in LUFS, and the histogram's bins a LU.
const FLOOR: f32 = -70.0;
const FINE: f32 = 10.0;
const BINS: usize = 900;

/// Block powers by loudness, so gates move without keeping every block.
#[derive(Debug)]
struct Histogram {
    count: Box<[u32; BINS]>,
    power: Box<[f64; BINS]>,
}

impl Histogram {
    fn new() -> Self {
        Self { count: Box::new([0; BINS]), power: Box::new([0.0; BINS]) }
    }

    fn clear(&mut self) {
        self.count.fill(0);
        self.power.fill(0.0);
    }

    fn put(&mut self, power: f64) {
        let l = lufs(power);
        if l > FLOOR {
            let i = (((l - FLOOR) * FINE) as usize).min(BINS - 1);
            self.count[i] += 1;
            self.power[i] += power;
        }
    }

    /// Mean power of the blocks from bin `from` up.
    fn mean(&self, from: usize) -> f64 {
        let n: u64 = self.count[from..].iter().map(|&c| u64::from(c)).sum();
        if n == 0 { 0.0 } else { self.power[from..].iter().sum::<f64>() / n as f64 }
    }

    /// The first bin within `below` LU of the mean loudness.
    fn gate(&self, below: f32) -> usize {
        ((lufs(self.mean(0)) - below - FLOOR) * FINE).clamp(0.0, (BINS - 1) as f32) as usize
    }

    fn integrated(&self) -> f32 {
        lufs(self.mean(self.gate(10.0)))
    }

    /// Between the 10th and the 95th percentile of the blocks no more than 20 LU under the mean.
    fn range(&self) -> f32 {
        let from = self.gate(20.0);
        let total: u32 = self.count[from..].iter().sum();
        if total < 2 {
            return 0.0;
        }
        let at = |share: f32| {
            let want = ((total - 1) as f32 * share).round() as u32;
            let mut seen = 0;
            (from..BINS)
                .find(|&i| {
                    seen += self.count[i];
                    seen > want
                })
                .unwrap_or(from)
        };
        (at(0.95) - at(0.10)) as f32 / FINE
    }
}

/// Measures a stereo render at `rate`.
pub fn measure(left: &[f32], right: &[f32], rate: f32) -> Report {
    let n = left.len().min(right.len());
    let (left, right) = (&left[..n], &right[..n]);
    let mut hops = Hops::new(f64::from(rate));
    let mut powers = Vec::with_capacity(n / hops.len + 1);
    let mut whole = Hop::default();
    let mut add = |h: Hop| {
        powers.push(h.power);
        whole.lr += h.lr;
        whole.ll += h.ll;
        whole.rr += h.rr;
    };
    hops.push(left, right, &mut add);
    add(Hop { power: 0.0, ..hops.sum });
    powers.pop();
    let window = |len: usize| -> Vec<f64> { powers.windows(len).map(|w| w.iter().sum::<f64>() / len as f64).collect() };
    let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    let top = |v: &[f64]| lufs(v.iter().copied().fold(0.0, f64::max));
    let (blocks, shorts) = (window(MOMENTARY), window(SHORT));
    let loud: Vec<f64> = blocks.iter().copied().filter(|&p| lufs(p) > FLOOR).collect();
    let gate = lufs(mean(&loud)) - 10.0;
    let kept: Vec<f64> = loud.into_iter().filter(|&p| lufs(p) > gate).collect();
    let mut spread = Histogram::new();
    shorts.iter().for_each(|&p| spread.put(p));
    let mut peak = TruePeak::new();
    peak.push(0, left);
    peak.push(1, right);
    Report {
        integrated: lufs(mean(&kept)),
        momentary_max: top(&blocks),
        short_max: top(&shorts),
        range: spread.range(),
        true_peak: to_db(peak.top),
        correlation: correlation(whole),
        spectrum: spectrum(left, right, rate),
    }
}

/// A linear level in dB, no lower than -180.
fn to_db(level: f32) -> f32 {
    20.0 * level.max(1e-9).log10()
}

/// Taps either side of a point the oversampler reads between samples.
const TAPS: usize = 8;
/// Samples it works on at once.
const RUN: usize = 64;

/// The highest level between samples, read at four points per sample through a windowed sinc.
#[derive(Debug)]
struct TruePeak {
    table: [[f32; 2 * TAPS]; 3],
    /// How much louder than its samples a point between them can be.
    most: f32,
    tail: [[f32; 2 * TAPS - 1]; 2],
    top: f32,
}

impl TruePeak {
    fn new() -> Self {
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
        let most = table.iter().map(|r| r.iter().map(|w| w.abs()).sum::<f32>()).fold(1.0, f32::max);
        Self { table, most, tail: [[0.0; 2 * TAPS - 1]; 2], top: 0.0 }
    }

    /// Reads the next samples of channel `ch`, raising `top`.
    fn push(&mut self, ch: usize, x: &[f32]) {
        const KEPT: usize = 2 * TAPS - 1;
        let mut line = [0.0f32; KEPT + RUN];
        for x in x.chunks(RUN) {
            let n = x.len();
            line[..KEPT].copy_from_slice(&self.tail[ch]);
            line[KEPT..KEPT + n].copy_from_slice(x);
            self.tail[ch].copy_from_slice(&line[n..n + KEPT]);
            let peak = peak_of(&line[..KEPT + n]);
            self.top = self.top.max(peak);
            // Nothing between these samples can pass the peak already found: most of a song stops here.
            if peak * self.most <= self.top {
                continue;
            }
            for row in &self.table {
                let mut out = [0.0f32; RUN];
                // Four taps a pass, for fewer trips to memory.
                for (k, w) in row.as_chunks::<4>().0.iter().enumerate() {
                    let from = |tap: usize| &line[4 * k + tap..][..n];
                    let (a, b, c, d) = (from(0), from(1), from(2), from(3));
                    for (i, o) in out[..n].iter_mut().enumerate() {
                        *o += a[i] * w[0] + b[i] * w[1] + c[i] * w[2] + d[i] * w[3];
                    }
                }
                self.top = self.top.max(peak_of(&out[..n]));
            }
        }
    }
}

/// The loudest sample.
pub(crate) fn peak_of(x: &[f32]) -> f32 {
    let mut lanes = [0.0f32; 8];
    let (chunks, rest) = x.as_chunks::<8>();
    for c in chunks {
        for (m, v) in lanes.iter_mut().zip(c) {
            let v = v.abs();
            *m = if v > *m { v } else { *m };
        }
    }
    rest.iter().chain(&lanes).fold(0.0, |m, v| m.max(v.abs()))
}

/// What [`Meter`] reads right now. Loudness is `f32::NEG_INFINITY` in silence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Live {
    pub momentary: f32,
    pub short: f32,
    pub integrated: f32,
    pub range: f32,
    /// The highest since the last reset, in dBTP.
    pub true_peak: f32,
    /// Over the last 3 s.
    pub correlation: f32,
}

impl Default for Live {
    fn default() -> Self {
        let none = f32::NEG_INFINITY;
        Self { momentary: none, short: none, integrated: none, range: 0.0, true_peak: none, correlation: 0.0 }
    }
}

/// Follows loudness as it plays. [`Meter::push`] neither allocates nor waits; a reading is ready every 100 ms.
#[derive(Debug)]
pub struct Meter {
    hops: Hops,
    last: [Hop; SHORT],
    at: usize,
    seen: usize,
    blocks: Histogram,
    shorts: Histogram,
    peak: TruePeak,
}

impl Meter {
    pub fn new(rate: f32) -> Self {
        Self {
            hops: Hops::new(f64::from(rate)),
            last: [Hop::default(); SHORT],
            at: 0,
            seen: 0,
            blocks: Histogram::new(),
            shorts: Histogram::new(),
            peak: TruePeak::new(),
        }
    }

    /// Starts the integrated loudness, the range and the true peak anew.
    pub fn reset(&mut self) {
        self.hops.filters.iter_mut().for_each(|f| f.z = [[0.0; 2]; 2]);
        self.hops.sum = Hop::default();
        self.hops.at = 0;
        self.last = [Hop::default(); SHORT];
        self.seen = 0;
        self.blocks.clear();
        self.shorts.clear();
        self.peak.top = 0.0;
    }

    /// Takes the next samples; a reading when these finished 100 ms.
    pub fn push(&mut self, left: &[f32], right: &[f32]) -> Option<Live> {
        self.peak.push(0, left);
        self.peak.push(1, right);
        let Self { hops, last, at, seen, blocks, shorts, peak } = self;
        let mut out = None;
        hops.push(left, right, |h| {
            last[*at] = h;
            *at = (*at + 1) % SHORT;
            *seen = (*seen + 1).min(SHORT);
            let window =
                |len: usize| (1..=len).map(|k| last[(*at + SHORT - k) % SHORT].power).sum::<f64>() / len as f64;
            let (momentary, short) = (window(MOMENTARY), window(SHORT));
            if *seen >= MOMENTARY {
                blocks.put(momentary);
            }
            if *seen >= SHORT {
                shorts.put(short);
            }
            let sum = last.iter().fold(Hop::default(), |s, h| Hop {
                power: 0.0,
                lr: s.lr + h.lr,
                ll: s.ll + h.ll,
                rr: s.rr + h.rr,
            });
            out = Some(Live {
                momentary: lufs(momentary),
                short: lufs(short),
                integrated: blocks.integrated(),
                range: shorts.range(),
                true_peak: to_db(peak.top),
                correlation: correlation(sum),
            });
        });
        out
    }
}

const FFT: usize = 4096;
/// The most frames averaged, spread over the song, so long songs cost the same.
const FRAMES: usize = 96;

/// The channels' mean power in each bin of one [`FFT`]-long look.
struct Power {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    time: Vec<f32>,
    freq: Vec<Complex<f32>>,
    work: Vec<Complex<f32>>,
    bins: Vec<f32>,
}

impl std::fmt::Debug for Power {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Power").finish_non_exhaustive()
    }
}

impl Power {
    fn new() -> Self {
        let fft = RealFftPlanner::new().plan_fft_forward(FFT);
        let hann = |i: usize| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos();
        Self {
            window: (0..FFT).map(hann).collect(),
            time: fft.make_input_vec(),
            freq: fft.make_output_vec(),
            work: fft.make_scratch_vec(),
            bins: vec![0.0; FFT / 2 + 1],
            fft,
        }
    }

    fn look(&mut self, left: &[f32], right: &[f32]) -> &[f32] {
        self.bins.fill(0.0);
        for side in [left, right] {
            for ((t, x), w) in self.time.iter_mut().zip(side).zip(&self.window) {
                *t = x * w;
            }
            // It only fails on buffers of the wrong length, and these are its own.
            let _ = self.fft.process_with_scratch(&mut self.time, &mut self.freq, &mut self.work);
            for (b, c) in self.bins.iter_mut().zip(&self.freq) {
                *b += 0.5 * c.norm_sqr();
            }
        }
        &self.bins
    }
}

fn spectrum(left: &[f32], right: &[f32], rate: f32) -> [f32; BANDS.len()] {
    let n = left.len();
    let mut power = [0.0f64; BANDS.len()];
    if n >= FFT {
        let frames = ((n - FFT) / FFT + 1).min(FRAMES);
        let stride = if frames > 1 { (n - FFT) / (frames - 1) } else { 0 };
        let mut fft = Power::new();
        let (below, above) = (2f32.powf(-1.0 / 6.0), 2f32.powf(1.0 / 6.0));
        let bin = |hz: f32| ((hz * FFT as f32 / rate).ceil() as usize).clamp(1, FFT / 2);
        for at in (0..frames).map(|f| f * stride) {
            let bins = fft.look(&left[at..at + FFT], &right[at..at + FFT]);
            for (sum, centre) in power.iter_mut().zip(BANDS) {
                *sum += f64::from(bins[bin(centre * below)..bin(centre * above)].iter().sum::<f32>());
            }
        }
    }
    let top = power.iter().copied().fold(1e-30, f64::max);
    power.map(|p| (10.0 * (p.max(1e-30) / top).log10()).max(-90.0) as f32)
}

/// Lowest and highest frequency [`Analyser`] shows, in Hz.
pub const SPAN: (f32, f32) = (20.0, 20_000.0);

/// A live spectrum on a logarithmic scale, for drawing. Bars rise at once and fall smoothly.
#[derive(Debug)]
pub struct Analyser {
    power: Power,
    /// Each point's bins: the first (fractional) and how many it spans.
    points: Vec<(f32, usize)>,
    levels: Vec<f32>,
}

impl Analyser {
    /// Samples it looks at each time.
    pub const FRAMES: usize = FFT;

    pub fn new(rate: f32, points: usize) -> Self {
        let last = points.max(2) - 1;
        let bin = |p: f32| {
            let hz = SPAN.0 * (SPAN.1 / SPAN.0).powf(p / last as f32);
            (hz * FFT as f32 / rate).clamp(1.0, (FFT / 2 - 1) as f32)
        };
        let points = (0..=last)
            .map(|p| {
                let (a, b) = (bin(p as f32 - 0.5), bin(p as f32 + 0.5));
                if b - a > 1.0 { (a.ceil(), (b.ceil() - a.ceil()) as usize) } else { (bin(p as f32), 0) }
            })
            .collect::<Vec<_>>();
        Self { power: Power::new(), levels: vec![-120.0; points.len()], points }
    }

    /// The frequency of each point, in Hz.
    pub fn freq(&self, point: usize) -> f32 {
        SPAN.0 * (SPAN.1 / SPAN.0).powf(point as f32 / (self.points.len() - 1) as f32)
    }

    /// The level at each point in dB (a full-scale sine reads 0) from the newest [`Analyser::FRAMES`] samples of
    /// both channels; `fall` is how far a point may drop since the last call, in dB.
    pub fn read(&mut self, left: &[f32], right: &[f32], fall: f32) -> &[f32] {
        let bins = self.power.look(&left[left.len() - FFT..], &right[right.len() - FFT..]);
        // A Hann window halves a sine's bin, which is FFT / 2 high to begin with.
        let scale = (4.0 / FFT as f32).powi(2);
        for (level, &(at, span)) in self.levels.iter_mut().zip(&self.points) {
            let k = at as usize;
            let p = if span > 0 {
                bins[k..k + span].iter().copied().fold(0.0, f32::max)
            } else {
                let (a, b) = (bins[k], bins[k + 1]);
                a + (b - a) * at.fract()
            };
            let db = 10.0 * (p * scale).max(1e-12).log10();
            *level = db.max(*level - fall);
        }
        &self.levels
    }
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

/// Where [`match_eq`] puts its bells, in Hz, and how wide they are.
const BELLS: [f32; PARAM_EQ_BANDS] = [60.0, 150.0, 400.0, 1000.0, 2500.0, 6000.0, 12_000.0];
const BELL_Q: f32 = 0.9;
/// The most a bell lifts or cuts, in dB.
const REACH: f32 = 9.0;

/// An EQ that brings one spectrum (of a [`Report`]) to another's shape, `strength` of the way (0 to 1).
pub fn match_eq(from: &[f32; BANDS.len()], to: &[f32; BANDS.len()], strength: f32) -> EffectSpec {
    // Bands either song has nothing in say nothing about its sound; level is not the EQ's to change.
    let heard: Vec<usize> = (0..BANDS.len()).filter(|&b| from[b] > -60.0 && to[b] > -60.0).collect();
    let mean = heard.iter().map(|&b| to[b] - from[b]).sum::<f32>() / heard.len().max(1) as f32;
    let mut left = [0.0f32; BANDS.len()];
    for &b in &heard {
        left[b] = (to[b] - from[b] - mean) * strength.clamp(0.0, 1.0);
    }
    let mut eq = EffectSpec::new(EffectKind::ParamEq);
    eq.params = (0..eq.descs().len()).map(|i| eq.value(i)).collect();
    for (band, freq) in eq.params.as_chunks_mut::<PARAM_EQ_BAND>().0.iter_mut().zip(BELLS) {
        band.copy_from_slice(&[1.0, freq, 0.0, BELL_Q]);
    }
    // What a decibel of each bell does to each band; decibels of bells in a row add up, near enough.
    let does: [[f32; BANDS.len()]; PARAM_EQ_BANDS] = std::array::from_fn(|k| {
        let mut p = eq.params.clone();
        p[k * PARAM_EQ_BAND + 2] = 6.0;
        let mut db = [0.0; BANDS.len()];
        param_eq_curve(&p, Some(k), &BANDS, &mut db);
        db.map(|v| v / 6.0)
    });
    let mut gains = [0.0f32; PARAM_EQ_BANDS];
    for _ in 0..60 {
        for (gain, does) in gains.iter_mut().zip(&does) {
            let (mut fits, mut size) = (0.0, 0.05);
            for &b in &heard {
                fits += does[b] * left[b];
                size += does[b] * does[b];
            }
            let to = (*gain + fits / size).clamp(-REACH, REACH);
            let by = to - std::mem::replace(gain, to);
            for (l, d) in left.iter_mut().zip(does) {
                *l -= by * d;
            }
        }
    }
    for (band, gain) in eq.params.as_chunks_mut::<PARAM_EQ_BAND>().0.iter_mut().zip(gains) {
        band[2] = gain;
    }
    eq
}

/// What auto-master puts on the master strip: its slots in order, and its fader.
#[derive(Clone, Debug, PartialEq)]
pub struct Mastering {
    pub inserts: Vec<EffectSpec>,
    pub gain_db: f32,
}

impl Mastering {
    /// A chain for the mix `report` measured, without anything on its master: an EQ toward the sound of `reference`
    /// (another song's report; without one, toward an even balance), a compressor when loud and quiet are far apart,
    /// and a limiter that holds the true peak under [`CEILING`] at `target` LUFS.
    pub fn new(report: &Report, reference: Option<&Report>, target: f32) -> Self {
        let mut inserts = Vec::new();
        let eq = match reference {
            Some(r) => match_eq(&report.spectrum, &r.spectrum, 0.8),
            None => match_eq(&report.spectrum, &even(&report.spectrum), 0.4),
        };
        if eq.params.as_chunks::<PARAM_EQ_BAND>().0.iter().take(PARAM_EQ_BANDS).any(|band| band[2].abs() > 0.5) {
            inserts.push(eq);
        }
        let wanted = reference.map_or(8.0, |r| r.range.max(4.0));
        if report.range > wanted + 1.0 {
            let mut comp = EffectSpec::new(EffectKind::Compressor);
            // From about the middle of the loud parts up, slowly enough to leave the hits alone.
            let ratio = (1.0 + (report.range - wanted) / 6.0).min(3.0);
            comp.params = vec![(report.short_max + 3.0).clamp(-60.0, 0.0), ratio, 30.0, 200.0, 0.0, 12.0];
            inserts.push(comp);
        }
        let mut limiter = EffectSpec::new(EffectKind::Limiter);
        limiter.params = vec![CEILING - 0.2];
        inserts.push(limiter);
        let mut m = Self { inserts, gain_db: 0.0 };
        m.settle(report, target);
        m
    }

    /// Corrects the level after `report`, a measurement through this chain, came out off `target`. Twice is enough.
    pub fn settle(&mut self, report: &Report, target: f32) {
        let Some(limiter) = self.inserts.last_mut() else { return };
        const DRIVE: usize = 2;
        let total = limiter.value(DRIVE) + self.gain_db + gain_to(report, target);
        let release = limiter.value(1);
        limiter.params.resize(DRIVE + 1, release);
        limiter.params[DRIVE] = total.clamp(0.0, 24.0);
        self.gain_db = total.clamp(-24.0, 0.0);
    }
}

/// The even balance nearest to `spectrum`: a straight fall of 3 to 5 dB an octave.
fn even(spectrum: &[f32; BANDS.len()]) -> [f32; BANDS.len()] {
    let used = || BANDS.iter().zip(spectrum).filter(|(_, db)| **db > -60.0).map(|(f, db)| (f.log2(), *db));
    let n = used().count().max(1) as f32;
    let (mx, my) = used().fold((0.0, 0.0), |(x, y), u| (x + u.0 / n, y + u.1 / n));
    let (xy, xx) = used().fold((0.0, 1e-6), |(a, b), (x, y)| (a + (x - mx) * (y - my), b + (x - mx).powi(2)));
    let slope = (xy / xx).clamp(-5.0, -3.0);
    BANDS.map(|f| my + slope * (f.log2() - mx))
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
        let flipped: Vec<f32> = tone.iter().map(|v| -v).collect();
        assert_eq!(measure(&tone, &flipped, rate).spectrum[at], 0.0, "out of phase is still heard");
        // An even tilt with a 12 dB hump around 100 Hz.
        let mut spec = BANDS.map(|f| -3.0 * (f / 1000.0).log2());
        for (s, f) in spec.iter_mut().zip(BANDS) {
            *s += 12.0 * (-(f / 100.0).log2().powi(2) * 4.0).exp();
        }
        let moves = suggest(&spec);
        assert!(!moves.is_empty() && (moves[0].freq - 100.0).abs() < 30.0 && moves[0].gain < -2.0, "{moves:?}");
        assert!(suggest(&BANDS.map(|f| -3.0 * (f / 1000.0).log2())).is_empty(), "an even tilt needs nothing");
    }

    /// Programme with quiet and loud parts, no two channels the same.
    fn programme(secs: f32, rate: f32) -> [Vec<f32>; 2] {
        let mut noise = crate::dsp::Noise::default();
        let n = (secs * rate) as usize;
        let mut make = |hz: f32| -> Vec<f32> {
            (0..n)
                .map(|i| {
                    let t = i as f32 / rate;
                    let level = if (t / 5.0) as usize % 2 == 0 { 0.5 } else { 0.1 };
                    level * (0.7 * (std::f32::consts::TAU * hz * t).sin() + 0.3 * noise.white())
                })
                .collect()
        };
        [make(180.0), make(230.0)]
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_live_meter_agrees_with_a_whole_measurement_whatever_the_blocks() {
        let rate = 44_100.0;
        let [l, r] = programme(30.0, rate);
        let want = measure(&l, &r, rate);
        for block in [64, 441, 1000] {
            let mut m = Meter::new(rate);
            let mut last = Live::default();
            crate::rt_guard::assert_no_alloc(|| {
                for (l, r) in l.chunks(block).zip(r.chunks(block)) {
                    last = m.push(l, r).unwrap_or(last);
                }
            });
            assert!((last.integrated - want.integrated).abs() < 0.1, "{last:?} {want:?}");
            assert!((last.range - want.range).abs() < 0.2, "{last:?} {want:?}");
            assert!((last.true_peak - want.true_peak).abs() < 0.05, "{last:?} {want:?}");
            m.reset();
            let after = m.push(&vec![0.0; 44_100], &vec![0.0; 44_100]).unwrap();
            assert_eq!(after.integrated, f32::NEG_INFINITY);
            assert_eq!(after.momentary, f32::NEG_INFINITY);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn loudness_range_is_the_gap_between_quiet_and_loud() {
        // EBU Tech 3342 case 1: 20 s at -20 dBFS, then 20 s at -30 dBFS, reads 10 LU.
        let rate = 48_000.0;
        let mut s = sine(1000.0, 0.1, 20.0, rate);
        s.extend(sine(1000.0, 0.1 * 10f32.powf(-0.5), 20.0, rate));
        let r = measure(&s, &s, rate);
        assert!((r.range - 10.0).abs() < 1.0, "{}", r.range);
        assert!((r.momentary_max + 20.0).abs() < 0.1, "{}", r.momentary_max);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_analyser_reads_a_full_scale_tone_as_zero_db_and_lets_it_fall() {
        let rate = 48_000.0;
        let tone = sine(1000.0, 1.0, 0.2, rate);
        let mut a = Analyser::new(rate, 200);
        let levels = a.read(&tone, &tone, 6.0).to_vec();
        let top = (0..levels.len()).max_by(|&x, &y| levels[x].total_cmp(&levels[y])).unwrap();
        assert!((a.freq(top) / 1000.0 - 1.0).abs() < 0.04, "{}", a.freq(top));
        assert!(levels[top].abs() < 1.5, "{}", levels[top]);
        assert!(levels[10] < -60.0);
        let quiet = vec![0.0; Analyser::FRAMES];
        assert!((a.read(&quiet, &quiet, 6.0)[top] - (levels[top] - 6.0)).abs() < 1e-3);
    }

    /// `x` through a master strip with `chain` on it.
    fn mastered(x: &[Vec<f32>; 2], chain: &Mastering, rate: f32) -> [Vec<f32>; 2] {
        use crate::{Bank, Clip, Project, Sample, Setup, Target, TrackSource, render};
        let mut bank = Bank::default();
        bank.insert(1, Sample::stereo(rate, x[0].clone(), x[1].clone()));
        let mut p = Project::new("M");
        let t = p.add_track("Mix", TrackSource::Audio);
        let len = p.tempo.tick_at(x[0].len() as f64) as i64;
        p.track_mut(t).unwrap().clips.push(Clip::audio(0, len, 1));
        p.master.inserts.clone_from(&chain.inserts);
        p.master.gain_db = chain.gain_db;
        let out = render(&p, &bank, &Setup::new(rate), Target::Master, (0, len), 0.0);
        [out.left, out.right]
    }

    /// How far two spectra are apart in shape, in dB (their mean difference is level, not shape).
    fn apart(a: &Report, b: &Report) -> f32 {
        let d: Vec<f32> = (3..26).map(|i| a.spectrum[i] - b.spectrum[i]).collect();
        let mean = d.iter().sum::<f32>() / d.len() as f32;
        (d.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / d.len() as f32).sqrt()
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn mastering_brings_a_mix_to_a_reference_songs_sound_and_loudness() {
        let rate = 48_000.0;
        // The same noise, once dull and boomy, once bright.
        let mut noise = crate::dsp::Noise::default();
        let mut make = |shapes: &[(f32, f32)], level: f32| -> [Vec<f32>; 2] {
            [0, 1].map(|_| {
                let mut x: Vec<f32> = (0..480_000).map(|_| noise.white() * level).collect();
                for &(hz, db) in shapes {
                    let mut f = crate::dsp::Biquad::default();
                    f.set(crate::dsp::Shape::Peak, hz, 0.7, db, rate);
                    x.iter_mut().for_each(|v| *v = f.run(0, *v));
                }
                x
            })
        };
        let mix = make(&[(120.0, 8.0), (5000.0, -6.0)], 0.05);
        let song = make(&[(3000.0, 4.0)], 0.2);
        let (before, reference) = (measure(&mix[0], &mix[1], rate), measure(&song[0], &song[1], rate));
        for target in [STREAMING, -30.0] {
            let mut chain = Mastering::new(&before, Some(&reference), target);
            let mut after = before.clone();
            for _ in 0..3 {
                let [l, r] = mastered(&mix, &chain, rate);
                after = measure(&l, &r, rate);
                chain.settle(&after, target);
            }
            assert!((after.integrated - target).abs() < 0.3, "{} for {target}", after.integrated);
            assert!(after.true_peak <= CEILING + 0.1, "{}", after.true_peak);
            let (was, is) = (apart(&before, &reference), apart(&after, &reference));
            assert!(is < was * 0.4, "{was} dB apart, then {is}");
        }
    }

    #[test]
    fn matching_a_song_to_itself_changes_nothing() {
        let spectrum = BANDS.map(|f| -3.0 * (f / 100.0).log2().abs());
        let eq = match_eq(&spectrum, &spectrum, 1.0);
        assert!(eq.params.as_chunks::<PARAM_EQ_BAND>().0.iter().take(PARAM_EQ_BANDS).all(|band| band[2] == 0.0));
    }
}
