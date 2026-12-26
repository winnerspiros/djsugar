//! The offline scorer's inputs heard from a song's decoded sound, as its FEATURES.md reads them: mono at
//! 11025 Hz, 2048-point Hann frames every 512, 40 log-spaced bands from 30 to 5400 Hz, chroma, centroid and
//! a fine onset envelope; read once a song on a background thread and kept for the few songs about to mix.

use std::path::Path;
use std::sync::{Arc, Mutex};

const SR: f64 = 11025.0;
const N: usize = 2048;
const HOP: usize = 512;
const FINE: usize = 64;
const BANDS: usize = 40;

/// A song's frames as the scorer was trained on them.
#[derive(Debug, Default)]
pub struct Spectra {
    /// Band power in dB per frame.
    bands: Vec<[f32; BANDS]>,
    /// Pitch classes (A first) per frame, summing to 1.
    chroma: Vec<[f32; 12]>,
    /// Spectral centroid per frame, Hz.
    cen: Vec<f32>,
    /// Onset strength per fine frame, and the song's 90th percentile of it.
    onset: Vec<f32>,
    dense: f32,
    /// The critic's reading of the same sound.
    pub heard: super::critic::Heard,
}

/// One window's summary (FEATURES.md "per-window stats").
#[derive(Clone, Copy, Debug, Default)]
pub struct Window {
    pub loud: f32,
    pub low: f32,
    pub mid: f32,
    pub hi: f32,
    pub prof: [f32; 8],
    pub chroma: [f32; 12],
    pub cen: f32,
    pub dens: f32,
    pub dyn_range: f32,
}

fn edge(k: usize) -> f64 {
    30.0 * (5400.0f64 / 30.0).powf(k as f64 / BANDS as f64)
}

/// numpy's linear-interpolated percentile of sorted values.
fn percentile(sorted: &[f32], q: f64) -> f32 {
    let Some(&last) = sorted.last() else { return 0.0 };
    let at = (sorted.len() - 1) as f64 * q / 100.0;
    let (i, t) = (at.floor() as usize, (at - at.floor()) as f32);
    sorted.get(i + 1).map_or(last, |&n| sorted[i] + (n - sorted[i]) * t)
}

/// Total power in dB of some bands of a frame.
fn power(db: &[f32; BANDS], keep: impl Fn(usize) -> bool) -> f32 {
    let s: f64 = (0..BANDS).filter(|&k| keep(k)).map(|k| 10f64.powf(f64::from(db[k]) / 10.0)).sum();
    (10.0 * s.max(1e-10).log10()) as f32
}

/// An in-place radix-2 FFT of `re`/`im` (length a power of two).
pub(super) fn fft(re: &mut [f64], im: &mut [f64], cos: &[f64], sin: &[f64]) {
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
        let step = n / len;
        for s in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (c, si) = (cos[k * step], -sin[k * step]);
                let (a, b) = (s + k, s + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * si, re[b] * si + im[b] * c);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// A biquad low-pass at `hz` with quality `q`, prewarped as scipy's Butterworth sections are.
fn lowpass(x: &[f32], hz: f64, q: f64) -> Vec<f32> {
    let w = std::f64::consts::TAU * hz / SR;
    let alpha = w.sin() / (2.0 * q);
    let a0 = 1.0 + alpha;
    let (b0, b1, a1, a2) = ((1.0 - w.cos()) / 2.0 / a0, (1.0 - w.cos()) / a0, -2.0 * w.cos() / a0, (1.0 - alpha) / a0);
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    x.iter()
        .map(|&v| {
            let v = f64::from(v);
            let y = b0 * v + b1 * x1 + b0 * x2 - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, v, y1, y);
            y as f32
        })
        .collect()
}

/// Log-RMS per fine frame, dB.
fn envelope(x: &[f32]) -> Vec<f32> {
    x.as_chunks::<FINE>()
        .0
        .iter()
        .map(|c| (10.0 * (c.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / FINE as f64 + 1e-10).log10()) as f32)
        .collect()
}

impl Spectra {
    /// Reads mono samples already at 11025 Hz.
    pub fn read(x: &[f32]) -> Self {
        let bin_hz = SR / N as f64;
        let band_of: Vec<Option<usize>> = (0..=N / 2)
            .map(|b| {
                let f = b as f64 * bin_hz;
                (0..BANDS).find(|&k| f >= edge(k) && f < edge(k + 1))
            })
            .collect();
        let pc: Vec<Option<usize>> = (0..=N / 2)
            .map(|b| {
                let f = b as f64 * bin_hz;
                (110.0..2000.0).contains(&f).then(|| (12.0 * (f / 440.0).log2()).round().rem_euclid(12.0) as usize)
            })
            .collect();
        let hann: Vec<f64> =
            (0..N).map(|n| 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / (N - 1) as f64).cos()).collect();
        let cos: Vec<f64> = (0..N / 2).map(|k| (std::f64::consts::TAU * k as f64 / N as f64).cos()).collect();
        let sin: Vec<f64> = (0..N / 2).map(|k| (std::f64::consts::TAU * k as f64 / N as f64).sin()).collect();
        let frames = x.len().saturating_sub(N) / HOP;
        let mut s = Self { bands: Vec::with_capacity(frames), chroma: Vec::with_capacity(frames), ..Self::default() };
        let (mut re, mut im) = (vec![0.0; N], vec![0.0; N]);
        for i in 0..frames {
            for (n, v) in re.iter_mut().enumerate() {
                *v = f64::from(x[i * HOP + n]) * hann[n];
            }
            im.fill(0.0);
            fft(&mut re, &mut im, &cos, &sin);
            let (mut band, mut ch, mut tot, mut moment) = ([0f64; BANDS], [0f64; 12], 0.0, 0.0);
            for (b, ((r, m), (k, c))) in re.iter().zip(&im).zip(band_of.iter().zip(&pc)).enumerate() {
                let p = r * r + m * m;
                if let Some(k) = *k {
                    band[k] += p;
                }
                if let Some(c) = *c {
                    ch[c] += p;
                }
                if b > 0 {
                    tot += p;
                    moment += p * b as f64 * bin_hz;
                }
            }
            s.bands.push(band.map(|p| (10.0 * (p + 1e-10).log10()) as f32));
            let sum: f64 = ch.iter().sum::<f64>() + 1e-12;
            s.chroma.push(ch.map(|c| (c / sum) as f32));
            s.cen.push((moment / (tot + 1e-12)) as f32);
        }
        // Onsets: rises of the whole and the sub-150 Hz envelopes (a 4th-order Butterworth in two sections).
        let low = lowpass(&lowpass(x, 150.0, 0.541_196_1), 150.0, 1.306_563);
        let (ef, el) = (envelope(x), envelope(&low));
        let rise = |e: &[f32], i: usize| (e[i] - e[i.saturating_sub(1)]).max(0.0);
        s.onset = (0..ef.len()).map(|i| rise(&ef, i) + rise(&el, i)).collect();
        let mut sorted = s.onset.clone();
        sorted.sort_by(f32::total_cmp);
        s.dense = percentile(&sorted, 90.0);
        s.heard = super::critic::Heard::read(x);
        s
    }

    /// Reads a decoded song: both channels to mono, brought to 11025 Hz by linear interpolation.
    pub fn of_audio(a: &djsugar_engine::Audio) -> Self {
        let len = a.len();
        let mono = |i: usize| {
            let f = a.frame(i.min(len.saturating_sub(1)));
            (f[0] + f[1]) * 0.5
        };
        let step = f64::from(a.sample_rate) / SR;
        let out = if len == 0 { 0 } else { ((len - 1) as f64 / step) as usize };
        let x: Vec<f32> = (0..out)
            .map(|i| {
                let t = i as f64 * step;
                let (j, w) = (t as usize, (t - t.floor()) as f32);
                mono(j) + (mono(j + 1) - mono(j)) * w
            })
            .collect();
        Self::read(&x)
    }

    /// The summary of seconds `from` to `to`; None for less than 5 s of frames there.
    pub fn window(&self, from: f64, to: f64) -> Option<Window> {
        let fps = SR / HOP as f64;
        let (i, j) = (((from * fps) as usize).min(self.bands.len()), ((to * fps) as usize).min(self.bands.len()));
        if from < 0.0 || (j as f64) < i as f64 + fps * 5.0 {
            return None;
        }
        let bb = &self.bands[i..j];
        let ctr = |k: usize| (edge(k) * edge(k + 1)).sqrt();
        let median = |mut v: Vec<f32>| {
            v.sort_by(f32::total_cmp);
            let n = v.len();
            if n & 1 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) * 0.5 }
        };
        let tot: Vec<f32> = bb.iter().map(|b| power(b, |_| true)).collect();
        let loud = median(tot.clone());
        let part = |keep: &dyn Fn(f64) -> bool| median(bb.iter().map(|b| power(b, |k| keep(ctr(k)))).collect()) - loud;
        let (low, mid, hi) = (part(&|c| c < 150.0), part(&|c| (150.0..2000.0).contains(&c)), part(&|c| c >= 2000.0));
        let mut prof = [0f64; BANDS];
        for b in bb {
            for (p, &v) in prof.iter_mut().zip(b) {
                *p += 10f64.powf(f64::from(v) / 10.0) / bb.len() as f64;
            }
        }
        let prof = prof.map(|p| 10.0 * (p + 1e-10).log10());
        let mean = prof.iter().sum::<f64>() / BANDS as f64;
        let prof8 = std::array::from_fn(|g| (prof[g * 5..g * 5 + 5].iter().sum::<f64>() / 5.0 - mean) as f32);
        let mut chroma = [0f32; 12];
        for c in &self.chroma[i..j] {
            for (m, v) in chroma.iter_mut().zip(c) {
                *m += v / (j - i) as f32;
            }
        }
        let norm = chroma.iter().map(|v| v * v).sum::<f32>().sqrt() + 1e-9;
        let chroma = chroma.map(|v| v / norm);
        let cen = (median(self.cen[i..j].to_vec()) + 50.0).log2();
        let ffps = SR / FINE as f64;
        let (fi, fj) = (((from * ffps) as usize).min(self.onset.len()), ((to * ffps) as usize).min(self.onset.len()));
        let o = &self.onset[fi..fj];
        let dens = o.iter().filter(|&&v| v > self.dense).count() as f32 / o.len().max(1) as f32;
        let mut sorted = tot;
        sorted.sort_by(f32::total_cmp);
        let dyn_range = percentile(&sorted, 90.0) - percentile(&sorted, 10.0);
        Some(Window { loud, low, mid, hi, prof: prof8, chroma, cen, dens, dyn_range })
    }
}

/// The scorer's 18 inputs for an outgoing window `a` and an incoming `b`, with each song's tempo and the
/// beat grids' confidence (0 to 1, mapped to the contract's 0 to 0.5).
pub fn pair(a: &Window, b: &Window, bpm: (f64, f64), confidence: (f32, f32)) -> [f32; 18] {
    let tempo = if bpm.0 > 0.0 && bpm.1 > 0.0 {
        [1.0, 2.0, 0.5].iter().map(|k| (bpm.1 * k / bpm.0).log2().abs()).fold(f64::MAX, f64::min) as f32
    } else {
        1.0
    };
    let shifted = |s: usize| (0..12).map(|i| a.chroma[i] * b.chroma[(i + 12 - s) % 12]).sum::<f32>();
    let corr = shifted(0);
    let best = (0..12).map(shifted).fold(f32::MIN, f32::max);
    let timbre = (a.prof.iter().zip(&b.prof).map(|(x, y)| (x - y).powi(2)).sum::<f32>() / 8.0).sqrt();
    [
        tempo,
        confidence.0.min(confidence.1) * 0.5,
        corr,
        best - corr,
        b.loud - a.loud,
        b.low - a.low,
        b.mid - a.mid,
        b.hi - a.hi,
        b.cen - a.cen,
        timbre,
        b.dens - a.dens,
        b.dyn_range - a.dyn_range,
        a.low,
        a.hi,
        a.cen,
        b.low,
        b.hi,
        b.cen,
    ]
}

/// Songs whose spectra are kept: the few about to mix.
const KEPT: usize = 6;

type Kept = Vec<(Arc<Path>, Option<Arc<Spectra>>)>;

fn kept() -> &'static Mutex<Kept> {
    static K: Mutex<Kept> = Mutex::new(Vec::new());
    &K
}

/// A song's spectra once read; None while being read or never asked.
pub fn of(song: &Path) -> Option<Arc<Spectra>> {
    kept().lock().ok()?.iter().find(|(p, _)| &**p == song).and_then(|(_, s)| s.clone())
}

/// Reads a decoded song's spectra on a thread of its own, once; a song still decoding waits for a later ask.
pub fn prepare(song: Arc<Path>, audio: Arc<djsugar_engine::Audio>) {
    if cfg!(test) || !audio.is_complete() {
        return;
    }
    {
        let Ok(mut k) = kept().lock() else { return };
        if k.iter().any(|(p, _)| *p == song) {
            return;
        }
        if k.len() >= KEPT {
            k.remove(0);
        }
        k.push((song.clone(), None));
    }
    let _ = std::thread::Builder::new().name("flow-spectra".into()).spawn(move || {
        let s = Arc::new(Spectra::of_audio(&audio));
        if let Ok(mut k) = kept().lock()
            && let Some(slot) = k.iter_mut().find(|(p, _)| *p == song)
        {
            slot.1 = Some(s);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_reads_as_its_pitch_class_and_band() {
        // Half a minute of 440 Hz with a click each half second.
        let x: Vec<f32> = (0..(SR as usize * 30))
            .map(|i| {
                let t = i as f64 / SR;
                let click = if i % 5512 < 32 { 0.5 } else { 0.0 };
                ((std::f64::consts::TAU * 440.0 * t).sin() * 0.3 + click) as f32
            })
            .collect();
        let s = Spectra::read(&x);
        let w = s.window(2.0, 22.0).expect("window");
        let top = (0..12).max_by(|&i, &j| w.chroma[i].total_cmp(&w.chroma[j])).unwrap_or(99);
        assert_eq!(top, 0, "A is pitch class 0: {:?}", w.chroma);
        assert!(w.mid > w.low && w.mid > w.hi, "{w:?}");
        assert!(w.dens > 0.0 && w.dens < 0.5, "{}", w.dens);
        let f = pair(&w, &w, (120.0, 120.0), (1.0, 1.0));
        assert!(f[0].abs() < 1e-6 && (f[2] - 1.0).abs() < 1e-3 && f[3].abs() < 1e-3 && f[9].abs() < 1e-6);
        assert!(s.window(25.0, 28.0).is_none());
    }

    #[test]
    fn percentiles_interpolate_as_numpy_does() {
        assert!((percentile(&[1.0, 2.0, 3.0, 4.0], 90.0) - 3.7).abs() < 1e-6);
        assert_eq!(percentile(&[], 50.0), 0.0);
    }
}
