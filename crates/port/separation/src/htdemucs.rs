//! HTDemucs (MIT, facebookresearch/demucs) around its network, which runs on the NPU: the spectrum it is given and the
//! stems made from what it gives back. Its pieces are `SEGMENT` frames of 44.1 kHz stereo.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

pub const NFFT: usize = 4096;
pub const HOP: usize = NFFT / 4;
/// Bins the network sees: the transform's, less the top one.
pub const BINS: usize = NFFT / 2;
/// Frames in a piece: 7.8 s, the length HTDemucs was trained on (shorter pieces lose up to 2 dB on bass).
pub const SEGMENT: usize = 336 * HOP;
pub const SOURCES: [&str; 4] = ["drums", "bass", "other", "vocals"];
/// The padding HTDemucs puts around a piece, so it splits into whole hops.
const PAD: usize = HOP / 2 * 3;

/// `x` with `l` and `r` samples mirrored onto its ends, the edge sample not repeated (torch's "reflect").
fn reflect(x: &[f32], l: usize, r: usize) -> Vec<f32> {
    let n = x.len();
    assert!(l < n && r < n, "{n} samples cannot mirror {l} and {r}");
    let mut v = Vec::with_capacity(n + l + r);
    v.extend((1..=l).rev().map(|i| x[i]));
    v.extend_from_slice(x);
    v.extend((0..r).map(|i| x[n - 2 - i]));
    v
}

pub struct Transform {
    window: Vec<f32>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
}

impl Default for Transform {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        Transform {
            window: (0..NFFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / NFFT as f32).cos()).collect(),
            forward: planner.plan_fft_forward(NFFT),
            inverse: planner.plan_fft_inverse(NFFT),
        }
    }

    /// Hops in `n` frames: the time steps of the spectrum.
    pub fn steps(n: usize) -> usize {
        n.div_ceil(HOP)
    }

    /// The network's spectrum input for a piece: `[left re, left im, right re, right im][BINS][steps]`.
    pub fn spectrum(&self, piece: [&[f32]; 2]) -> Vec<f32> {
        let n = piece[0].len();
        let le = Self::steps(n);
        let mut out = vec![0.0; 4 * BINS * le];
        let mut buf = vec![0.0; NFFT];
        let mut bins = vec![Complex32::default(); NFFT / 2 + 1];
        let scale = 1.0 / (NFFT as f32).sqrt();
        for (c, x) in piece.iter().enumerate() {
            // HTDemucs pads, then torch's centred transform pads again; the first 2 and last 2 steps are dropped.
            let x = reflect(&reflect(x, PAD, PAD + le * HOP - n), NFFT / 2, NFFT / 2);
            for t in 0..le {
                let start = (t + 2) * HOP;
                for (b, (s, w)) in buf.iter_mut().zip(x[start..start + NFFT].iter().zip(&self.window)) {
                    *b = s * w;
                }
                self.forward.process(&mut buf, &mut bins).expect("FFT sizes are fixed");
                for (f, z) in bins[..BINS].iter().enumerate() {
                    out[(2 * c * BINS + f) * le + t] = z.re * scale;
                    out[((2 * c + 1) * BINS + f) * le + t] = z.im * scale;
                }
            }
        }
        out
    }

    /// The stems of an `n`-frame piece from the network's spectra (`[16][BINS][steps]`, 4 per stem as in
    /// [`Self::spectrum`]) and waveforms (`[8][n]`, left and right per stem): `[stem][channel][frame]`.
    pub fn stems(&self, spec: &[f32], wave: &[f32], n: usize) -> [[Vec<f32>; 2]; 4] {
        let le = Self::steps(n);
        assert_eq!(spec.len(), 16 * BINS * le);
        assert_eq!(wave.len(), 8 * n);
        // Two silent steps each side, as HTDemucs pads before its inverse transform.
        let steps = le + 4;
        let span = (steps - 1) * HOP + NFFT;
        let mut envelope = vec![0.0f32; span];
        for k in 0..steps {
            for (e, w) in envelope[k * HOP..k * HOP + NFFT].iter_mut().zip(&self.window) {
                *e += w * w;
            }
        }
        let mut bins = vec![Complex32::default(); NFFT / 2 + 1];
        let mut time = vec![0.0; NFFT];
        let mut sum = vec![0.0f32; span];
        // Undoes the forward transform's 1/sqrt(NFFT) and the inverse FFT's missing 1/NFFT.
        let scale = 1.0 / (NFFT as f32).sqrt();
        std::array::from_fn(|s| {
            std::array::from_fn(|c| {
                sum.fill(0.0);
                let (re, im) = (4 * s + 2 * c, 4 * s + 2 * c + 1);
                for t in 0..le {
                    for (f, z) in bins[..BINS].iter_mut().enumerate() {
                        *z = Complex32::new(spec[(re * BINS + f) * le + t], spec[(im * BINS + f) * le + t]);
                    }
                    bins[0].im = 0.0;
                    bins[BINS] = Complex32::default();
                    self.inverse.process(&mut bins, &mut time).expect("FFT sizes are fixed");
                    let start = (t + 2) * HOP;
                    for (o, (v, w)) in sum[start..start + NFFT].iter_mut().zip(time.iter().zip(&self.window)) {
                        *o += v * w * scale;
                    }
                }
                let first = NFFT / 2 + PAD;
                (0..n).map(|i| sum[first + i] / envelope[first + i] + wave[(2 * s + c) * n + i]).collect()
            })
        })
    }
}

/// HTDemucs's network on one piece of [`SEGMENT`] frames: the mix
/// (`[2][n]`) and its [`Transform::spectrum`] to the stems' spectra and waveforms, as [`Transform::stems`] takes them.
pub trait Network {
    fn run(&self, mix: &[f32], spectrum: &[f32]) -> Option<(Vec<f32>, Vec<f32>)>;

    /// Whether the network makes its stems as waveforms alone (m8w): no spectrum is made for it, its spectra are
    /// empty and its waveforms are the stems.
    fn waveform_only(&self) -> bool {
        false
    }
}

/// Pieces start this far apart: a quarter of each overlaps the next, as Demucs splits a track.
const STRIDE: usize = SEGMENT * 3 / 4;

/// How much frame `i` of a piece counts where pieces overlap: a triangle, its edges least.
fn weight(i: usize) -> f32 {
    let half = SEGMENT / 2;
    if i < half {
        (i + 1) as f32 / half as f32
    } else {
        (SEGMENT - i) as f32 / half as f32
    }
}

/// One piece ready for the network: its frames (silence before frame 0 counted in `skip`), the mix laid out
/// channel after channel, zero-padded to [`SEGMENT`], and its spectrum.
struct Prepared {
    p: usize,
    skip: usize,
    channels: [Vec<f32>; 2],
    mix: Vec<f32>,
    spectrum: Vec<f32>,
}

fn prepare(tf: Option<&Transform>, p: usize, skip: usize, channels: [Vec<f32>; 2]) -> Prepared {
    let n = channels[0].len();
    let mut mix = vec![0.0; 2 * SEGMENT];
    mix[..n].copy_from_slice(&channels[0]);
    mix[SEGMENT..SEGMENT + n].copy_from_slice(&channels[1]);
    let spectrum = tf.map_or_else(Vec::new, |tf| tf.spectrum([&mix[..SEGMENT], &mix[SEGMENT..]]));
    Prepared { p, skip, channels, mix, spectrum }
}

/// A piece's stems from the network's two outputs, in [`SOURCES`] order, its silence before frame 0 dropped.
fn finish(
    tf: Option<&Transform>,
    channels: &[Vec<f32>; 2],
    skip: usize,
    spec: &[f32],
    wave: &[f32],
) -> Vec<[Vec<f32>; 2]> {
    let n = channels[0].len();
    let mut stems = match tf {
        Some(tf) => tf.stems(spec, wave, SEGMENT),
        None => std::array::from_fn(|s| std::array::from_fn(|c| wave[(2 * s + c) * SEGMENT..][..SEGMENT].to_vec())),
    };
    // "Other" is what the rest leave: the stems add up to the mix exactly, its highs above the model's included.
    for c in 0..2 {
        for i in 0..n {
            stems[2][c][i] = channels[c][i] - stems[0][c][i] - stems[1][c][i] - stems[3][c][i];
        }
    }
    stems
        .map(|s| {
            s.map(|mut c| {
                c.truncate(n);
                c.drain(..skip);
                c
            })
        })
        .into()
}

/// Separates a 44.1 kHz stereo track (`len` frames, got by `read(start, end)`) in pieces from frame `from`: that one,
/// the one before, then on and back. `ready` has each `chunk` of stems, `lead` frames before it, once its pieces are
/// done. False if `ready` stopped it or the network failed.
pub fn separate_in_chunks(
    net: &(impl Network + Sync),
    len: usize,
    read: impl Fn(usize, usize) -> [Vec<f32>; 2] + Sync,
    from: usize,
    chunk: usize,
    lead: usize,
    mut ready: impl FnMut(usize, Vec<[&[f32]; 2]>) -> bool,
) -> bool {
    if len == 0 {
        return true;
    }
    // A waveform-only network has no spectra to make or bring back to sound.
    let tf = (!net.waveform_only()).then(Transform::new);
    let from = from.min(len - 1);
    // Pieces start at `from` plus whole strides, the first reaching back to frame 0.
    let before = from.div_ceil(STRIDE);
    let origin = from as isize - (before * STRIDE) as isize;
    let pieces = (len as isize - origin).max(1) as usize;
    let pieces = pieces.saturating_sub(SEGMENT - STRIDE).div_ceil(STRIDE).max(1);
    let start = |p: usize| origin + (p * STRIDE) as isize;
    let span = |p: usize| (start(p).max(0) as usize, ((start(p) + SEGMENT as isize).max(0) as usize).min(len));
    let overlaps = |p: usize, (a, b): (usize, usize)| {
        let (s, e) = span(p);
        s < b && e > a
    };
    let chunks = len.div_ceil(chunk);
    let range = |k: usize| (k * chunk, ((k + 1) * chunk).min(len));
    let mut local: Vec<Option<Vec<[Vec<f32>; 2]>>> = (0..pieces).map(|_| None).collect();
    let mut finished = vec![false; pieces];
    let mut sent = vec![false; chunks];
    let here = before.min(pieces - 1);
    let order = std::iter::once(here)
        .chain(here.checked_sub(1))
        .chain(here + 1..pieces)
        .chain((0..here.saturating_sub(1)).rev());
    let steps = Transform::steps(SEGMENT);
    // A piece's stems laid in, and every chunk they complete handed over.
    let mut take = |p: usize, stems: Vec<[Vec<f32>; 2]>| -> bool {
        local[p] = Some(stems);
        finished[p] = true;
        for (k, sent) in sent.iter_mut().enumerate() {
            let (a, b) = range(k);
            if *sent || !(0..pieces).filter(|&q| overlaps(q, (a, b))).all(|q| finished[q]) {
                continue;
            }
            *sent = true;
            let a = a.saturating_sub(lead);
            let mut parts: Vec<[Vec<f32>; 2]> =
                (0..SOURCES.len()).map(|_| [vec![0.0; b - a], vec![0.0; b - a]]).collect();
            let mut weights = vec![0.0f32; b - a];
            for (q, l) in local.iter().enumerate() {
                let Some(l) = l else { continue };
                let (qs, qe) = span(q);
                let edge = (qs as isize - start(q)) as usize;
                let (lo, hi) = (a.max(qs), b.min(qe));
                for i in lo..hi.max(lo) {
                    let w = weight(i - qs + edge);
                    weights[i - a] += w;
                    for (part, stem) in parts.iter_mut().zip(l) {
                        for (dst, src) in part.iter_mut().zip(stem) {
                            dst[i - a] += w * src[i - qs];
                        }
                    }
                }
            }
            for part in &mut parts {
                for ch in part.iter_mut() {
                    for (d, w) in ch.iter_mut().zip(&weights) {
                        *d /= w.max(1e-8);
                    }
                }
            }
            let view = parts.iter().map(|[l, r]| [&l[..], &r[..]]).collect();
            if !ready(k, view) {
                return false;
            }
        }
        for (q, l) in local.iter_mut().enumerate() {
            if l.is_some() && (0..chunks).all(|k| sent[k] || !overlaps(q, range(k))) {
                *l = None;
            }
        }
        true
    };
    let failed = std::sync::atomic::AtomicBool::new(false);
    let failed = &failed;
    // The NPU runs one piece while one thread readies the next and another brings the last back to sound.
    std::thread::scope(|scope| {
        let (to_net, prepared) = std::sync::mpsc::sync_channel::<Prepared>(1);
        let (to_back, ran) = std::sync::mpsc::sync_channel::<(Prepared, Vec<f32>, Vec<f32>)>(1);
        let (to_take, back) = std::sync::mpsc::sync_channel::<(usize, Vec<[Vec<f32>; 2]>)>(pieces);
        let (tf, read) = (tf.as_ref(), &read);
        scope.spawn(move || {
            for p in order {
                let (s, e) = span(p);
                let [l, r] = read(s, e);
                // A piece reaching before frame 0 has silence there.
                let skip = (-start(p)).max(0) as usize;
                let pad = |x: Vec<f32>| if skip == 0 { x } else { std::iter::repeat_n(0.0, skip).chain(x).collect() };
                if to_net.send(prepare(tf, p, skip, [pad(l), pad(r)])).is_err() {
                    return;
                }
            }
        });
        scope.spawn(move || {
            for (x, spec, wave) in ran {
                let stems = finish(tf, &x.channels, x.skip, &spec, &wave);
                if to_take.send((x.p, stems)).is_err() {
                    return;
                }
            }
        });
        scope.spawn(move || {
            for x in prepared {
                let ok = net.run(&x.mix, &x.spectrum).filter(|(spec, wave)| {
                    spec.len() == if tf.is_some() { 16 * BINS * steps } else { 0 } && wave.len() == 8 * SEGMENT
                });
                let Some((spec, wave)) = ok else {
                    failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    return;
                };
                if to_back.send((x, spec, wave)).is_err() {
                    return;
                }
            }
        });
        // Each piece's stems are laid in the moment they are back, so the playhead's chunk waits on nothing else.
        let mut n = 0;
        for (p, stems) in back {
            if !take(p, stems) {
                return false;
            }
            n += 1;
        }
        n == pieces && !failed.load(std::sync::atomic::Ordering::Relaxed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(dir: &str, name: &str) -> Vec<f32> {
        let b = std::fs::read(format!("{dir}/{name}.f32")).unwrap();
        b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
    }

    fn snr(want: &[f32], got: &[f32]) -> f32 {
        let p: f32 = want.iter().map(|v| v * v).sum();
        let e: f32 = want.iter().zip(got).map(|(a, b)| (a - b) * (a - b)).sum();
        10.0 * (p / e).log10()
    }

    #[test]
    fn reflect_mirrors_without_the_edge() {
        assert_eq!(reflect(&[1.0, 2.0, 3.0, 4.0], 2, 2), [3.0, 2.0, 1.0, 2.0, 3.0, 4.0, 3.0, 2.0]);
    }

    /// Against PyTorch on a piece of a song: `DJSUGAR_HTDEMUCS_FIXTURE=<dir> cargo test -p djsugar-separation --
    /// --ignored htdemucs`, the dir written by an export of `mix`, `mag`, `spec`, `wave` and `full` as raw f32.
    #[test]
    #[ignore = "needs PyTorch's numbers for a piece"]
    fn htdemucs_spectrum_and_stems_match_pytorch() {
        let Ok(dir) = std::env::var("DJSUGAR_HTDEMUCS_FIXTURE") else { return };
        let mix = read(&dir, "mix");
        let n = mix.len() / 2;
        let tf = Transform::new();
        let mag = tf.spectrum([&mix[..n], &mix[n..]]);
        let in_db = snr(&read(&dir, "mag"), &mag);
        let stems = tf.stems(&read(&dir, "spec"), &read(&dir, "wave"), n);
        let ours: Vec<f32> = stems.iter().flatten().flatten().copied().collect();
        let out_db = snr(&read(&dir, "full"), &ours);
        println!("spectrum {in_db:.1} dB, stems {out_db:.1} dB over the difference");
        assert!(in_db > 80.0 && out_db > 80.0);
    }

    /// Gives all of the mix to the vocals, by the waveform branch alone.
    struct Vocals;

    impl Network for Vocals {
        fn run(&self, mix: &[f32], _: &[f32]) -> Option<(Vec<f32>, Vec<f32>)> {
            let n = mix.len() / 2;
            let mut wave = vec![0.0; 8 * n];
            wave[6 * n..].copy_from_slice(mix);
            Some((vec![0.0; 16 * BINS * Transform::steps(n)], wave))
        }
    }

    #[test]
    fn chunks_from_anywhere_put_the_track_back_together() {
        together(&Vocals);
    }

    fn together(net: &(impl Network + Sync)) {
        let len = 2 * SEGMENT + 12_345;
        let l: Vec<f32> = (0..len).map(|i| (i as f32 * 0.031).sin() * 0.5).collect();
        let r: Vec<f32> = (0..len).map(|i| (i as f32 * 0.0021).sin() * 0.3).collect();
        let chunk = 40_000;
        let mut got = vec![[vec![0.0f32; len], vec![0.0f32; len]]; 4];
        let mut seen = vec![false; len.div_ceil(chunk)];
        assert!(separate_in_chunks(
            net,
            len,
            |s, e| [l[s..e].to_vec(), r[s..e].to_vec()],
            SEGMENT + 777,
            chunk,
            100,
            |k, parts| {
                let lead = (k * chunk).min(100);
                for (g, p) in got.iter_mut().zip(&parts) {
                    for c in 0..2 {
                        g[c][k * chunk..k * chunk + p[c].len() - lead].copy_from_slice(&p[c][lead..]);
                    }
                }
                seen[k] = true;
                true
            }
        ));
        assert!(seen.iter().all(|&s| s));
        let worst = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
        // Vocals come last, as in SOURCES; "other" is what is left, nothing here.
        assert!(worst(&got[3][0], &l) < 1e-5 && worst(&got[3][1], &r) < 1e-5);
        assert!(worst(&got[2][0], &vec![0.0; len]) < 1e-5);
    }
}
