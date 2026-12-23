//! Better sound's second layer: a model restores the top and the codec damage a song lacks, in the background,
//! and what it adds is kept apart as a [`Layer`] the deck sums onto the song, never baked into it.

use std::f32::consts::FRAC_PI_2;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::separation::Resampler;
use crate::track::Audio;

/// The rate every restorer works at.
pub const MODEL_RATE: u32 = 48_000;

/// A model that restores audio: the border every candidate network is fitted to. Its STFT, magnitude compression,
/// mid/side and sampler steps all live behind it.
pub trait Restorer: Send + Sync {
    /// Names the model and its version: a layer kept under another marker is made again.
    fn marker(&self) -> &str;
    /// Frames of stereo audio at [`MODEL_RATE`] in every piece it restores.
    fn piece_frames(&self) -> usize;
    /// Restores one piece of `piece_frames` frames into `out`, of the same length, for a song whose band ends at
    /// `cut_hz` (see [`Band::cut`]).
    fn restore(&self, input: &[[f32; 2]], cut_hz: f32, out: &mut [[f32; 2]]) -> Result<(), String>;
    /// Lets its NPU context go if it holds one no piece has used for `idle`, to open again on the next piece:
    /// true if it did.
    fn let_go_npu(&self, _idle: Duration) -> bool {
        false
    }
}

pub mod net;
#[cfg(test)]
mod probes;

static RESTORER: Mutex<Option<Arc<dyn Restorer>>> = Mutex::new(None);

/// Sets the model songs are restored with (none: the filters alone serve).
pub fn set_restorer(restorer: Option<Arc<dyn Restorer>>) {
    *RESTORER.lock().unwrap_or_else(PoisonError::into_inner) = restorer;
}

/// The model songs are restored with, once one is set up.
pub fn restorer() -> Option<Arc<dyn Restorer>> {
    RESTORER.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// How loud the added layer plays against the song by default.
pub const LAYER_GAIN: f32 = 1.0;

static GAIN: AtomicU32 = AtomicU32::new(LAYER_GAIN.to_bits());

/// Sets how loud the added layer plays on every deck.
pub fn set_layer_gain(gain: f32) {
    GAIN.store(gain.max(0.0).to_bits(), Ordering::Relaxed);
}

/// How loud the added layer plays.
pub fn layer_gain() -> f32 {
    f32::from_bits(GAIN.load(Ordering::Relaxed))
}

/// Where each deck plays, for its job to restore that piece first: the song's address and its frame, written by
/// the audio thread once a buffer (two plain stores, nothing allocated or locked there).
static PLAYHEADS: [[AtomicUsize; 2]; 8] = [const { [const { AtomicUsize::new(0) }; 2] }; 8];

/// Says that `deck` plays `audio` at `frame`.
#[inline]
pub fn set_playhead(deck: usize, audio: &Audio, frame: usize) {
    if let Some([song, at]) = PLAYHEADS.get(deck) {
        song.store(std::ptr::from_ref(audio) as usize, Ordering::Relaxed);
        at.store(frame, Ordering::Relaxed);
    }
}

/// Where `deck` plays `audio`, if it is the song the deck last played.
pub fn playhead(deck: usize, audio: &Audio) -> Option<usize> {
    let [song, at] = PLAYHEADS.get(deck)?;
    (song.load(Ordering::Relaxed) == std::ptr::from_ref(audio) as usize).then(|| at.load(Ordering::Relaxed))
}

/// How much of the layer plays with the stems at `gains`: the layer is the whole mix's top, so it follows the
/// quietest stem that has a top of its own (every one but the bass); solo bass leaves none.
pub fn top_share(gains: &[f32], info: &[crate::stems::StemInfo]) -> f32 {
    let bass = |name: &str| name.as_bytes().windows(4).any(|w| w.eq_ignore_ascii_case(b"bass"));
    info.iter().zip(gains).filter(|(s, _)| !bass(&s.name)).fold(1.0f32, |m, (_, &g)| m.min(g)).max(0.0)
}

/// How long the layer fades in as a piece arrives under the playhead (and out where there is none).
pub const LAYER_FADE_SECONDS: f64 = 0.05;

/// Song frames either side of the playhead a layer must cover for it to play: as far as the deck moves while it
/// fades out and over the next buffer, so it is silent before it meets a piece not made.
pub fn reach(frames: usize, rate: f64, song_per_frame: f64) -> usize {
    ((LAYER_FADE_SECONDS * rate + 2.0 * frames as f64) * song_per_frame.abs()).ceil() as usize
}

/// How far a deck's layer has faded in after `frames` more frames at `rate`, from `was`.
pub fn cover_step(was: f32, covered: bool, frames: usize, rate: f64) -> f32 {
    let step = (frames as f64 / (LAYER_FADE_SECONDS * rate).max(1.0)) as f32;
    if covered {
        (was + step).min(1.0)
    } else {
        (was - step).max(0.0)
    }
}

/// The gate's transform: about 43 ms frames at 48 kHz, a quarter of one apart.
pub const GATE_FFT: usize = 2048;
pub const GATE_HOP: usize = GATE_FFT / 4;
/// The gate weighs bands this wide over this many frames.
pub const GATE_BAND_HZ: f32 = 1000.0;
pub const GATE_FRAMES: usize = 5;
/// The model's estimate must lie this far over the song before anything is added ...
pub const GATE_FROM_DB: f32 = 10.0;
/// ... and this much further for all of it to be.
pub const GATE_SPAN_DB: f32 = 10.0;
/// Nothing under this is ever added: the song's own lows and mids pass as they are, whatever the model says.
pub const PASS_HZ: f32 = 6_000.0;
const QUIET: f32 = 1e-12;
/// The first frame starts this far before the piece, so its first samples lie under as many frames as any.
const LEAD: usize = GATE_FFT - GATE_HOP;

/// Time spent in each Rust-side stage around the network.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spent {
    pub resample: Duration,
    pub model: Duration,
    pub stft: Duration,
    pub gate: Duration,
    pub istft: Duration,
}

/// The deficit gate: adds the model's estimate only where the song lies measurably under it, so an intact song
/// passes untouched, sample for sample.
pub struct Gate {
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    frame: Vec<f32>,
    scratch: [Vec<Complex32>; 2],
    input: Vec<Complex32>,
    restored: Vec<Complex32>,
    power: Vec<[f32; 2]>,
    live: Vec<bool>,
    pub spent: Spent,
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

impl Gate {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        let forward = planner.plan_fft_forward(GATE_FFT);
        let inverse = planner.plan_fft_inverse(GATE_FFT);
        let n = GATE_FFT as f32;
        let window = (0..GATE_FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n).cos()).collect();
        let scratch = [forward.make_scratch_vec(), inverse.make_scratch_vec()];
        Gate {
            forward,
            inverse,
            window,
            frame: vec![0.0; GATE_FFT],
            scratch,
            input: Vec::new(),
            restored: Vec::new(),
            power: Vec::new(),
            live: Vec::new(),
            spent: Spent::default(),
        }
    }

    /// What the gate lets through of `restored` over `input` (both at [`MODEL_RATE`]), into `out`: exactly zero
    /// wherever it lets nothing through.
    pub fn added(&mut self, input: &[[f32; 2]], restored: &[[f32; 2]], out: &mut [[f32; 2]]) {
        assert!(input.len() == restored.len() && input.len() == out.len());
        let bins = GATE_FFT / 2 + 1;
        // Frames run on until one starts past the end, so the last samples are as whole as any.
        let frames = (input.len() + LEAD) / GATE_HOP + 1;
        let band = ((GATE_BAND_HZ * GATE_FFT as f32 / MODEL_RATE as f32).round() as usize).max(1);
        let bands = bins.div_ceil(band);
        let pass = (PASS_HZ * GATE_FFT as f32 / MODEL_RATE as f32).ceil() as usize;
        for c in 0..2 {
            let t0 = Instant::now();
            self.input.resize(frames * bins, Complex32::default());
            self.restored.resize(frames * bins, Complex32::default());
            let mut spectra = std::mem::take(&mut self.input);
            self.analyse(input, c, &mut spectra);
            self.input = spectra;
            let mut spectra = std::mem::take(&mut self.restored);
            self.analyse(restored, c, &mut spectra);
            self.restored = spectra;
            let t1 = Instant::now();
            self.gate(frames, bins, band, bands, pass);
            let t2 = Instant::now();
            self.synthesise(c, out);
            self.spent.stft += t1 - t0;
            self.spent.gate += t2 - t1;
            self.spent.istft += t2.elapsed();
        }
    }

    /// Frame `t` of channel `c` starts [`LEAD`] before `t * GATE_HOP`.
    fn analyse(&mut self, x: &[[f32; 2]], c: usize, spectra: &mut [Complex32]) {
        let bins = GATE_FFT / 2 + 1;
        for (t, spectrum) in spectra.chunks_exact_mut(bins).enumerate() {
            let start = (t * GATE_HOP) as isize - LEAD as isize;
            for (j, (v, w)) in self.frame.iter_mut().zip(&self.window).enumerate() {
                let at = start + j as isize;
                *v = if at >= 0 && (at as usize) < x.len() { x[at as usize][c] * w } else { 0.0 };
            }
            let _ = self.forward.process_with_scratch(&mut self.frame, spectrum, &mut self.scratch[0]);
        }
    }

    /// Leaves in `self.restored` what is added per bin, and in `self.live` which frames add anything.
    fn gate(&mut self, frames: usize, bins: usize, band: usize, bands: usize, pass: usize) {
        self.power.clear();
        for t in 0..frames {
            let (x, r) = (&self.input[t * bins..(t + 1) * bins], &self.restored[t * bins..(t + 1) * bins]);
            for b in 0..bands {
                let k = b * band..((b + 1) * band).min(bins);
                let px = x[k.clone()].iter().map(Complex32::norm_sqr).sum();
                let pr = r[k].iter().map(Complex32::norm_sqr).sum();
                self.power.push([px, pr]);
            }
        }
        self.live.clear();
        let reach = GATE_FRAMES / 2;
        for t in 0..frames {
            let near = t.saturating_sub(reach)..(t + reach + 1).min(frames);
            let mut live = false;
            for b in 0..bands {
                let [px, pr] = near.clone().fold([0.0f32; 2], |s, u| {
                    let p = self.power[u * bands + b];
                    [s[0] + p[0], s[1] + p[1]]
                });
                let d = 10.0 * ((pr + QUIET) / (px + QUIET)).log10();
                let lambda = ((d - GATE_FROM_DB) / GATE_SPAN_DB).clamp(0.0, 1.0);
                let k = t * bins + b * band..t * bins + ((b + 1) * band).min(bins);
                let (xs, rs) = (&self.input[k.clone()], &mut self.restored[k]);
                // NaN from a broken model counts as nothing to add; nor is anything under the pass frequency.
                if lambda.is_nan() || lambda <= 0.0 || (b + 1) * band <= pass {
                    rs.fill(Complex32::default());
                    continue;
                }
                live = true;
                for (x, r) in xs.iter().zip(rs.iter_mut()) {
                    let (mx, mr) = (x.norm(), r.norm());
                    let m = (1.0 - lambda) * mx + lambda * mx.max(mr);
                    let unit = if mr > mx {
                        *r / mr
                    } else if mx > 0.0 {
                        *x / mx
                    } else {
                        Complex32::default()
                    };
                    *r = unit * m - x;
                }
            }
            let row = &mut self.restored[t * bins..(t + 1) * bins];
            row[..pass.min(bins)].fill(Complex32::default());
            row[0].im = 0.0;
            row[bins - 1].im = 0.0;
            self.live.push(live);
        }
    }

    fn synthesise(&mut self, c: usize, out: &mut [[f32; 2]]) {
        let bins = GATE_FFT / 2 + 1;
        out.iter_mut().for_each(|f| f[c] = 0.0);
        let mut norm = vec![0.0f32; out.len()];
        for (t, live) in self.live.iter().enumerate() {
            let start = (t * GATE_HOP) as isize - LEAD as isize;
            for (j, w) in self.window.iter().enumerate() {
                let at = start + j as isize;
                if at >= 0 && (at as usize) < out.len() {
                    norm[at as usize] += w * w;
                }
            }
            if !live {
                continue;
            }
            let spectrum = &mut self.restored[t * bins..(t + 1) * bins];
            let _ = self.inverse.process_with_scratch(spectrum, &mut self.frame, &mut self.scratch[1]);
            for (j, (v, w)) in self.frame.iter().zip(&self.window).enumerate() {
                let at = start + j as isize;
                if at >= 0 && (at as usize) < out.len() {
                    out[at as usize][c] += v * w / GATE_FFT as f32;
                }
            }
        }
        for (f, n) in out.iter_mut().zip(&norm) {
            if f[c] != 0.0 {
                f[c] /= n.max(1e-6);
            }
        }
    }
}

/// From this top up a song counts as whole: the network keeps all of it, as it was trained to.
pub const WHOLE_TOP_HZ: f32 = net::FULL_TOP_HZ;
/// The band measure the training masks were made with (sound_common.py `spectral_top`).
const LOOK_FFT: usize = 4096;
const LOOK_HOP: usize = 2048;
const MOST_LOOKS: usize = 3000;
const LOOK_BAND_HZ: f64 = 100.0;
/// The top is the highest band within this much of the 2-6 kHz level ...
const TOP_DB: f64 = 70.0;
/// ... and a shelf a drop of at least this much above 9 kHz ...
pub const SHELF_DB: f64 = 25.0;
/// ... with every band over it this far under that level, so codec noise fill above a cut does not hide it.
const OVER_SHELF_DB: f64 = 45.0;

/// What the long-term spectrum says of where a song's band ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// The highest 100 Hz band within `TOP_DB` of the song's middle.
    pub top_hz: f32,
    /// The steepest codec low-pass shelf, if there is one.
    pub shelf_hz: Option<f32>,
}

impl Band {
    /// Where the network is told the band ends, by the trainer's rule: the lowest of the shelf, the top and just
    /// under the file's own Nyquist frequency.
    pub fn cut(&self, rate: f32) -> f32 {
        self.shelf_hz.unwrap_or(f32::MAX).min(self.top_hz).min(0.48 * rate)
    }
}

/// The band of a mono signal of `n` samples at `rate` read through `x`, as the trainer measured it; None when too
/// short or silent to tell.
pub fn band(x: impl Fn(usize) -> f64, n: usize, rate: f32) -> Option<Band> {
    if n < LOOK_FFT * 8 || rate <= 0.0 {
        return None;
    }
    let all = (n - LOOK_FFT) / LOOK_HOP;
    let starts: Vec<usize> = if all > MOST_LOOKS {
        let step = (all - 1) as f64 / (MOST_LOOKS - 1) as f64;
        (0..MOST_LOOKS).map(|j| if j + 1 == MOST_LOOKS { all - 1 } else { (j as f64 * step) as usize }).collect()
    } else {
        (0..all).collect()
    };
    let window: Vec<f64> =
        (0..LOOK_FFT).map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (LOOK_FFT - 1) as f64).cos()).collect();
    let windowed = |start: usize, frame: &mut [f64]| {
        for (i, (v, w)) in frame.iter_mut().zip(&window).enumerate() {
            *v = x(start + i) * w;
        }
    };
    // Only the louder half of the looks count: energies first, the spectra of the loud ones after.
    let mut frame = vec![0.0f64; LOOK_FFT];
    let energies: Vec<f64> = starts
        .iter()
        .map(|&k| {
            windowed(k * LOOK_HOP, &mut frame);
            frame.iter().map(|v| v * v).sum::<f64>() / LOOK_FFT as f64
        })
        .collect();
    let mut sorted = energies.clone();
    sorted.sort_by(f64::total_cmp);
    let middle = median(&sorted);
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(LOOK_FFT);
    let mut spectrum = fft.make_output_vec();
    let mut power = vec![0.0f64; spectrum.len()];
    let mut loud = 0usize;
    for (&k, _) in starts.iter().zip(&energies).filter(|(_, e)| **e >= middle) {
        windowed(k * LOOK_HOP, &mut frame);
        let _ = fft.process(&mut frame, &mut spectrum);
        for (p, s) in power.iter_mut().zip(&spectrum) {
            *p += s.norm_sqr();
        }
        loud += 1;
    }
    power.iter_mut().for_each(|p| *p = *p / loud.max(1) as f64 + 1e-20);
    // Bin frequencies made as numpy's rfftfreq makes them, so a bin on a band's edge falls on the same side.
    let per_bin = 1.0 / (LOOK_FFT as f64 * (1.0 / f64::from(rate)));
    let edges: Vec<f64> = (0..).map(|j| j as f64 * LOOK_BAND_HZ).take_while(|&e| e < f64::from(rate) / 2.0).collect();
    let db: Vec<f64> = edges
        .iter()
        .map(|&a| {
            let inside: Vec<f64> = (0..power.len())
                .filter(|&k| (a..a + LOOK_BAND_HZ).contains(&(k as f64 * per_bin)))
                .map(|k| power[k])
                .collect();
            let mean = if inside.is_empty() { 1e-20 } else { inside.iter().sum::<f64>() / inside.len() as f64 };
            10.0 * mean.log10()
        })
        .collect();
    if power.iter().all(|&p| p < 1e-18) {
        return None;
    }
    let mut middle_db: Vec<f64> =
        edges.iter().zip(&db).filter(|(e, _)| (2000.0..6000.0).contains(*e)).map(|(_, d)| *d).collect();
    middle_db.sort_by(f64::total_cmp);
    let reference = median(&middle_db);
    let top = db.iter().rposition(|&d| d > reference - TOP_DB).map_or(0.0, |i| edges[i] + LOOK_BAND_HZ);
    let mean = |r: std::ops::Range<usize>| db[r.clone()].iter().sum::<f64>() / r.len() as f64;
    let (mut best, mut shelf) = (0.0, None);
    for i in (9000.0 / LOOK_BAND_HZ) as usize..edges.len().saturating_sub(7) {
        let drop = mean(i - 6..i - 1) - mean(i + 1..i + 6);
        if drop > best && db[i + 1..].iter().all(|&d| d < reference - OVER_SHELF_DB) {
            (best, shelf) = (drop, Some(edges[i] as f32));
        }
    }
    Some(Band { top_hz: top as f32, shelf_hz: shelf.filter(|_| best >= SHELF_DB) })
}

/// The median of sorted values, halfway between the middle two of an even count.
fn median(sorted: &[f64]) -> f64 {
    match sorted.len() {
        0 => 0.0,
        n if n % 2 == 1 => sorted[n / 2],
        n => (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0,
    }
}

/// Where the decoded song's band ends for the network, in Hz, by the rule the training masks were made with.
/// None when it is too short or silent to tell.
pub fn top_end(audio: &Audio) -> Option<f32> {
    let rate = audio.sample_rate as f32;
    let mono = |i: usize| {
        let f = audio.frame(i);
        // The trainer took the mean of the two channels in single precision.
        f64::from((f[0] + f[1]) / 2.0)
    };
    band(mono, audio.decoded(), rate).map(|b| b.cut(rate))
}

/// One piece of a layer, kept as 16-bit samples under one scale.
struct Piece {
    scale: f32,
    frames: Box<[[i16; 2]]>,
}

impl Piece {
    fn new(frames: &[[f32; 2]]) -> Self {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        let peak = frames.iter().flatten().fold(0.0f32, |m, &v| m.max(clean(v).abs()));
        let scale = peak / f32::from(i16::MAX);
        let q = |v: f32| if scale > 0.0 { (clean(v) / scale).round() as i16 } else { 0 };
        Piece { scale, frames: frames.iter().map(|f| [q(f[0]), q(f[1])]).collect() }
    }

    #[inline]
    fn at(&self, i: usize) -> [f32; 2] {
        let f = self.frames[i];
        [f32::from(f[0]) * self.scale, f32::from(f[1]) * self.scale]
    }
}

/// What the model adds to one song, at the song's own rate: restored minus the song, filled a piece at a time
/// while it may already play. Piece `k` covers `k * hop - fade / 2 .. (k + 1) * hop + fade / 2`; neighbours
/// cross-fade over the `fade` frames they share, so no seam is heard. Frames not there yet read as silence.
pub struct Layer {
    marker: String,
    sample_rate: u32,
    frames: usize,
    hop: usize,
    fade: usize,
    pieces: Box<[OnceLock<Piece>]>,
    ready: AtomicUsize,
    rise: Box<[f32]>,
    /// The pieces' bytes, in [`crate::held::RESTORER`].
    held: crate::held::Held,
}

impl std::fmt::Debug for Layer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Layer({} of {} pieces by {})", self.ready(), self.pieces(), self.marker)
    }
}

impl Layer {
    pub fn new(marker: &str, sample_rate: u32, frames: usize, hop: usize, fade: usize) -> Self {
        let hop = hop.max(1);
        let fade = (fade & !1).min(hop);
        Layer {
            marker: marker.to_owned(),
            sample_rate,
            frames,
            hop,
            fade,
            pieces: (0..frames.div_ceil(hop).max(1)).map(|_| OnceLock::new()).collect(),
            ready: AtomicUsize::new(0),
            // Sine squared: the two sides of a cross-fade always add to one.
            rise: (0..fade).map(|t| ((t as f32 + 0.5) / fade as f32 * FRAC_PI_2).sin().powi(2)).collect(),
            held: crate::held::Held::new(&crate::held::RESTORER),
        }
    }

    pub fn marker(&self) -> &str {
        &self.marker
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn len(&self) -> usize {
        self.frames
    }

    pub fn is_empty(&self) -> bool {
        self.frames == 0
    }

    pub fn pieces(&self) -> usize {
        self.pieces.len()
    }

    pub fn ready(&self) -> usize {
        self.ready.load(Ordering::Acquire)
    }

    pub fn is_complete(&self) -> bool {
        self.ready() == self.pieces()
    }

    /// Frames in each piece kept: its own `hop` and the cross-fades either side.
    fn piece_len(&self) -> usize {
        self.hop + self.fade
    }

    /// The bytes each piece holds.
    fn piece_bytes(&self) -> usize {
        self.piece_len() * std::mem::size_of::<[i16; 2]>()
    }

    fn fill(&self, k: usize, piece: Piece) {
        let n = piece.frames.len();
        if n == self.piece_len() && self.pieces.get(k).is_some_and(|slot| slot.set(piece).is_ok()) {
            self.held.add::<u8>(self.piece_bytes());
            self.ready.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Whether the piece holding frame `i` is there.
    #[inline]
    pub fn ready_at(&self, i: usize) -> bool {
        i < self.frames && self.pieces[i / self.hop].get().is_some()
    }

    /// Whether the pieces from `reach` frames before `i` to as far after it are there (pieces are far longer).
    #[inline]
    pub fn covers(&self, i: usize, reach: usize) -> bool {
        let last = self.frames.saturating_sub(1);
        [i.saturating_sub(reach), i, i.saturating_add(reach).min(last)].into_iter().all(|j| self.ready_at(j))
    }

    /// The layer's frame `i`, or silence where it has none yet.
    #[inline]
    pub fn frame(&self, i: usize) -> [f32; 2] {
        if i >= self.frames {
            return [0.0; 2];
        }
        let (k, o, half) = (i / self.hop, i % self.hop, self.fade / 2);
        let get = |k: usize, at: usize| self.pieces[k].get().map(|p| p.at(at));
        let (earlier, later, w) = if o < half && k > 0 {
            (get(k - 1, o + self.hop + half), get(k, o + half), self.rise[o + half])
        } else if o + half >= self.hop && k + 1 < self.pieces.len() {
            (get(k, o + half), get(k + 1, o + half - self.hop), self.rise[o + half - self.hop])
        } else {
            return get(k, o + half).unwrap_or([0.0; 2]);
        };
        match (earlier, later) {
            (Some(e), Some(l)) => [e[0] + (l[0] - e[0]) * w, e[1] + (l[1] - e[1]) * w],
            (Some(f), None) | (None, Some(f)) => f,
            (None, None) => [0.0; 2],
        }
    }

    /// The piece to make next: the one at `at`, else the nearest missing, ahead before behind.
    fn next_missing(&self, at: usize) -> Option<usize> {
        let n = self.pieces.len();
        let at = at.min(n - 1);
        (0..n)
            .flat_map(|d| [at.checked_add(d), at.checked_sub(d)])
            .flatten()
            .find(|&k| k < n && self.pieces[k].get().is_none())
    }

    /// The whole layer as bytes to keep, once complete.
    pub fn encode(&self) -> Option<Vec<u8>> {
        if !self.is_complete() {
            return None;
        }
        let mut out = Vec::with_capacity(32 + self.marker.len() + self.pieces() * (4 + 4 * self.piece_len()));
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.marker.len() as u32).to_le_bytes());
        out.extend_from_slice(self.marker.as_bytes());
        for v in [self.sample_rate as u64, self.frames as u64, self.hop as u64, self.fade as u64] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for p in self.pieces.iter().filter_map(OnceLock::get) {
            out.extend_from_slice(&p.scale.to_le_bytes());
            for v in p.frames.iter().flatten() {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        Some(out)
    }

    /// A layer kept by [`Layer::encode`]; None if the bytes are not one.
    pub fn decode(data: &[u8]) -> Option<Layer> {
        let rest = data.strip_prefix(MAGIC)?;
        let (len, rest) = rest.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        let marker = std::str::from_utf8(rest.get(..len)?).ok()?;
        let mut rest = &rest[len..];
        let mut word = || {
            let (v, r) = rest.split_first_chunk::<8>()?;
            rest = r;
            usize::try_from(u64::from_le_bytes(*v)).ok()
        };
        let (rate, frames, hop, fade) = (u32::try_from(word()?).ok()?, word()?, word()?, word()?);
        if hop == 0 || fade > hop || fade % 2 == 1 || frames > 1 << 34 {
            return None;
        }
        let layer = Layer::new(marker, rate, frames, hop, fade);
        let each = 4 + 4 * layer.piece_len();
        if rest.len() != each * layer.pieces() {
            return None;
        }
        for (k, chunk) in rest.chunks_exact(each).enumerate() {
            let scale = f32::from_le_bytes(chunk[..4].try_into().ok()?);
            let frames = chunk[4..]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|f| [i16::from_le_bytes([f[0], f[1]]), i16::from_le_bytes([f[2], f[3]])])
                .collect();
            layer.fill(k, Piece { scale, frames });
        }
        Some(layer)
    }
}

const MAGIC: &[u8; 8] = b"DJSLAY01";

/// How a song is cut into the pieces a restorer takes, at the song's rate.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    /// Frames in each piece at [`MODEL_RATE`].
    pub piece: usize,
    /// Song frames to model frames, as the least whole numbers: `orig` song frames are `new` model frames.
    orig: usize,
    new: usize,
    /// Song frames thrown away at each end of a restored piece, where the model and the resampler see an edge.
    pub edge: usize,
    pub fade: usize,
    pub hop: usize,
    /// Song frames read past each end only for the resampler.
    margin: usize,
}

impl Shape {
    pub fn new(piece: usize, rate: u32) -> Result<Shape, String> {
        let g = gcd(rate, MODEL_RATE).max(1);
        let (orig, new) = ((rate / g) as usize, (MODEL_RATE / g) as usize);
        let take = piece / new.max(1) * orig;
        let edge = take / 16;
        let fade = (take / 8) & !1;
        let hop = take.saturating_sub(2 * edge + fade);
        if rate == 0 || hop < GATE_FFT {
            return Err(format!("pieces of {piece} frames are too short to restore a song at {rate} Hz in"));
        }
        let margin = if orig == new { 0 } else { orig * 16usize.div_ceil(orig) };
        Ok(Shape { piece, orig, new, edge, fade, hop, margin })
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

fn song(audio: &Audio, k: isize) -> [f32; 2] {
    usize::try_from(k).map_or([0.0; 2], |k| audio.frame(k))
}

/// Why filling a layer stopped short.
#[derive(Debug, PartialEq)]
pub enum Stop {
    /// The song left its deck.
    Left,
    /// The model failed on a piece.
    Refused(String),
    /// The restorer holds [`crate::held::RESTORER_BUDGET`]: pieces further from the playhead are not made.
    Full,
}

/// One piece made by [`Worker::fill`].
pub struct Made {
    /// Pieces done so far.
    pub ready: usize,
    pub took: Duration,
    /// The deck already played where it lies: the song went on there without it.
    pub behind: bool,
}

/// Restores a song's pieces into its layer.
pub struct Worker<'a> {
    audio: &'a Audio,
    restorer: &'a dyn Restorer,
    /// Where the song's band ends, as the model is told.
    cut_hz: f32,
    pub shape: Shape,
    gate: Gate,
    input: Vec<[f32; 2]>,
    restored: Vec<[f32; 2]>,
    added: Vec<[f32; 2]>,
    /// To and from the model's rate, with one channel at a time and the resampler's working room, kept from
    /// piece to piece.
    to_model: Resampler,
    back: Resampler,
    channel: Vec<f32>,
    padded: Vec<f32>,
    resampled: Vec<f32>,
    /// A piece's frames back at the song's rate.
    kept: Vec<[f32; 2]>,
    pub spent: Spent,
    /// The buffers' bytes, in [`crate::held::RESTORER`], given back when the worker drops.
    held: crate::held::Held,
    /// Of them, those counted so far: they grow to their size over the first piece.
    counted: usize,
}

impl<'a> Worker<'a> {
    pub fn new(audio: &'a Audio, restorer: &'a dyn Restorer, cut_hz: f32) -> Result<Self, String> {
        let shape = Shape::new(restorer.piece_frames(), audio.sample_rate)?;
        let n = shape.piece;
        let mut worker = Worker {
            audio,
            restorer,
            cut_hz,
            shape,
            gate: Gate::new(),
            input: vec![[0.0; 2]; n],
            restored: vec![[0.0; 2]; n],
            added: vec![[0.0; 2]; n],
            to_model: Resampler::new(audio.sample_rate, MODEL_RATE),
            back: Resampler::new(MODEL_RATE, audio.sample_rate),
            channel: Vec::new(),
            padded: Vec::new(),
            resampled: Vec::new(),
            kept: Vec::new(),
            spent: Spent::default(),
            held: crate::held::Held::new(&crate::held::RESTORER),
            counted: 0,
        };
        worker.count();
        Ok(worker)
    }

    /// Counts what the buffers have grown by into [`crate::held::RESTORER`].
    fn count(&mut self) {
        let floats = self.channel.capacity() + self.padded.capacity() + self.resampled.capacity();
        let frames = self.input.capacity() + self.restored.capacity() + self.added.capacity() + self.kept.capacity();
        let bytes = floats * std::mem::size_of::<f32>() + frames * std::mem::size_of::<[f32; 2]>();
        self.held.add::<u8>(bytes.saturating_sub(self.counted));
        self.counted = self.counted.max(bytes);
    }

    /// An empty layer for the song, shaped for this worker's pieces.
    pub fn layer(&self) -> Layer {
        Layer::new(self.restorer.marker(), self.audio.sample_rate, self.audio.len(), self.shape.hop, self.shape.fade)
    }

    fn piece(&mut self, k: usize) -> Result<Piece, String> {
        let s = self.shape;
        // The model's first frame is the song's frame `a`.
        let a = (k * s.hop) as isize - (s.fade / 2 + s.edge) as isize;
        let t0 = Instant::now();
        if s.orig == s.new {
            for (j, f) in self.input.iter_mut().enumerate() {
                *f = song(self.audio, a + j as isize);
            }
        } else {
            let len = (s.piece * s.orig).div_ceil(s.new) + 2 * s.margin;
            let from = a - s.margin as isize;
            let skip = s.margin * s.new / s.orig;
            for c in 0..2 {
                self.channel.clear();
                self.channel.extend((0..len).map(|j| song(self.audio, from + j as isize)[c]));
                self.to_model.run_into(&self.channel, &mut self.padded, &mut self.resampled);
                for (j, f) in self.input.iter_mut().enumerate() {
                    f[c] = self.resampled.get(skip + j).copied().unwrap_or(0.0);
                }
            }
        }
        let t1 = Instant::now();
        self.restorer.restore(&self.input, self.cut_hz, &mut self.restored)?;
        if self.restored.iter().flatten().any(|v| !v.is_finite()) {
            return Err("it gave samples that are not numbers".into());
        }
        let t2 = Instant::now();
        self.gate.added(&self.input, &self.restored, &mut self.added);
        let t3 = Instant::now();
        let keep = s.edge..s.edge + s.hop + s.fade;
        let piece = if s.orig == s.new {
            Piece::new(&self.added[keep])
        } else {
            self.kept.clear();
            self.kept.resize(keep.len(), [0.0; 2]);
            for c in 0..2 {
                self.channel.clear();
                self.channel.extend(self.added.iter().map(|f| f[c]));
                self.back.run_into(&self.channel, &mut self.padded, &mut self.resampled);
                for (q, f) in keep.clone().zip(self.kept.iter_mut()) {
                    f[c] = self.resampled.get(q).copied().unwrap_or(0.0);
                }
            }
            Piece::new(&self.kept)
        };
        self.count();
        let t4 = Instant::now();
        self.spent.resample += (t1 - t0) + (t4 - t3);
        self.spent.model += t2 - t1;
        Ok(piece)
    }

    /// Fills `layer` a piece at a time, the one under `near()` first and then outward, each in a turn from `turn`
    /// (None: the song left). `made` hears of each piece done.
    pub fn fill<T>(
        &mut self,
        layer: &Layer,
        near: impl Fn() -> usize,
        mut turn: impl FnMut() -> Option<T>,
        mut made: impl FnMut(&Made),
    ) -> Result<(), Stop> {
        loop {
            let at = near() / layer.hop;
            let Some(k) = layer.next_missing(at) else { return Ok(()) };
            if !crate::held::has_room(&crate::held::RESTORER, crate::held::RESTORER_BUDGET, layer.piece_bytes()) {
                return Err(Stop::Full);
            }
            let Some(_turn) = turn() else {
                return Err(Stop::Left);
            };
            let began = Instant::now();
            let piece = self.piece(k).map_err(Stop::Refused)?;
            layer.fill(k, piece);
            made(&Made { ready: layer.ready(), took: began.elapsed(), behind: k == at && layer.ready() > 1 });
        }
    }

    /// The gate's own split of its time.
    pub fn gate_spent(&self) -> Spent {
        Spent { stft: self.gate.spent.stft, gate: self.gate.spent.gate, istft: self.gate.spent.istft, ..self.spent }
    }
}

/// A song to restore on a deck.
pub struct Song<'a> {
    pub deck: usize,
    pub audio: &'a Arc<Audio>,
    /// Its file, by which a deck loading the same song finds the layer being made.
    pub key: Option<&'a Path>,
    /// Where its layer is kept, if anywhere.
    pub kept: Option<&'a Path>,
    /// Where the deck plays from.
    pub near: &'a dyn Fn() -> usize,
}

/// Restores `song` with `restorer` into a layer the deck plays, or takes it from where it was kept; says what it
/// did at every stage. `turn` gives a turn at the cores per piece, None once the song left.
pub fn restore_song<T>(song: &Song<'_>, restorer: &dyn Restorer, turn: impl FnMut() -> Option<T>) {
    let deck = song.deck + 1;
    let say = |what: &str| crate::note(&format!("better sound on deck {deck}: {what}"));
    let audio = song.audio;
    if audio.layer().is_some() {
        return;
    }
    if let Some(file) = song.kept {
        match std::fs::read(file).ok().as_deref().map(Layer::decode) {
            Some(Some(l)) if l.marker() == restorer.marker() && l.len() == audio.len() => {
                // Read, it is counted: whether it fits is whether the total stays within the budget.
                if !crate::held::has_room(&crate::held::RESTORER, crate::held::RESTORER_BUDGET, 0) {
                    say("the layer kept for it is let go: the restorer holds all the memory it may");
                } else if audio.set_layer(Arc::new(l)) {
                    say("the added layer was reused from the cache");
                }
                return;
            }
            Some(Some(l)) => say(&format!("the layer kept from {} is made again by {}", l.marker(), restorer.marker())),
            Some(None) => say("the layer kept for it could not be read, so it is made again"),
            None => {}
        }
    }
    let top = match top_end(audio) {
        None => return say("too short or quiet to judge its top, nothing restored"),
        Some(hz) if hz >= WHOLE_TOP_HZ => {
            return say(&format!("its top is whole ({:.1} kHz), nothing to restore", hz / 1e3));
        }
        Some(hz) => hz,
    };
    let mut worker = match Worker::new(audio, restorer, top) {
        Ok(w) => w,
        Err(e) => return say(&format!("refused: {e}")),
    };
    let layer = match song.key.and_then(|k| live_layer(k, restorer.marker(), audio.len())) {
        Some(l) => {
            say(&format!(
                "its layer is shared with the deck that has this song too ({} of {} made)",
                l.ready(),
                l.pieces()
            ));
            l
        }
        None => {
            let l = Arc::new(worker.layer());
            if let Some(k) = song.key {
                let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
                live.retain(|(_, w)| w.strong_count() > 0);
                live.push((k.to_owned(), Arc::downgrade(&l)));
            }
            l
        }
    };
    let from = (song.near)() as f64 / f64::from(audio.sample_rate.max(1));
    say(&format!(
        "asked, its top ends at {:.1} kHz; restoring {} pieces by {} from {from:.1} s in",
        top / 1e3,
        layer.pieces(),
        restorer.marker()
    ));
    if !audio.set_layer(layer.clone()) {
        return say("refused: the song already has a layer");
    }
    let started = Instant::now();
    let (mut pace, mut recent) = (Pace::default(), String::new());
    let filled = worker.fill(&layer, song.near, turn, |made| {
        if made.ready == 1 {
            say(&format!("first restored piece ready after {} ms", started.elapsed().as_millis()));
        }
        pace.add(made);
        recent.push_str(&format!(" {}", made.took.as_millis()));
        if pace.pieces % 10 == 0 {
            say(&format!("pieces took{recent} ms; behind the deck {} times", pace.behind));
            recent.clear();
        }
    });
    say(&pace.to_string());
    match filled {
        Ok(()) => {
            let took = started.elapsed();
            let times = audio.duration() / took.as_secs_f64().max(1e-6);
            say(&format!("whole song restored after {} ms at {times:.1} times real time", took.as_millis()));
        }
        Err(Stop::Left) => {
            return say(&format!(
                "stopped after {} of {} pieces: the song left its deck",
                layer.ready(),
                layer.pieces()
            ))
        }
        Err(Stop::Refused(e)) => return say(&format!("the model refused a piece ({e}); the filters alone serve")),
        Err(Stop::Full) => {
            return say(&format!(
                "stopped after {} of {} pieces: the restorer holds all the memory it may",
                layer.ready(),
                layer.pieces()
            ))
        }
    }
    let (Some(file), Some(bytes)) = (song.kept, layer.encode()) else { return };
    let kept = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| crate::cache::replace(file, &bytes, |d| d.len() == bytes.len()));
    match kept {
        Ok(()) => say(&format!("the added layer is kept ({:.1} MB)", bytes.len() as f64 / 1e6)),
        Err(e) => say(&format!("the added layer could not be kept: {e}")),
    }
}

/// How a job kept up: its pieces, their time and how often the deck got to one first.
#[derive(Default)]
pub struct Pace {
    pub pieces: usize,
    pub behind: usize,
    took: Duration,
    slowest: Duration,
}

impl Pace {
    pub fn add(&mut self, made: &Made) {
        self.pieces += 1;
        self.behind += usize::from(made.behind);
        self.took += made.took;
        self.slowest = self.slowest.max(made.took);
    }
}

impl std::fmt::Display for Pace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let each = self.took.as_millis() / self.pieces.max(1) as u128;
        let slowest = self.slowest.as_millis();
        write!(
            f,
            "{} pieces at {each} ms each (slowest {slowest} ms), behind the deck {} times",
            self.pieces, self.behind
        )
    }
}

/// Layers being made or played, by song: a deck that loads a song another has finds its layer here, and both
/// decks' jobs fill it, so it is made once and goes on if either deck lets go.
static LIVE: Mutex<Vec<(std::path::PathBuf, std::sync::Weak<Layer>)>> = Mutex::new(Vec::new());

fn live_layer(key: &Path, marker: &str, len: usize) -> Option<Arc<Layer>> {
    let live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    live.iter()
        .filter(|(k, _)| k == key)
        .filter_map(|(_, w)| w.upgrade())
        .find(|l| l.marker() == marker && l.len() == len)
}

/// Where the layer of the song at `path` is kept: with its stems, so it is trimmed with them.
pub fn kept_file(path: &Path) -> Option<std::path::PathBuf> {
    crate::cache::stems_dir(path).map(|d| d.join("better-sound.layer"))
}

#[cfg(test)]
mod tests;
