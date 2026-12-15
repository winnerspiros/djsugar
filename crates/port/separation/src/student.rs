//! The stems student: a small network taught by a large separator, run on a Snapdragon NPU. It takes a 3 s piece of
//! the mix's spectrum (PyTorch's centred STFT: periodic Hann, 4096 samples, hop 1024) and gives each stem's complex
//! mask; pieces overlap by a quarter and are joined with a triangular cross-fade. The network itself is run by the
//! caller ([`Masks`]), so this crate stays free of any runtime.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::spleeter::STEMS;

const NFFT: usize = 4096;
const HOP: usize = 1024;
/// Bins the network sees: all but the top one, which comes back silent.
pub const BINS: usize = NFFT / 2;
/// STFT frames in a piece.
pub const FRAMES: usize = 129;
/// Samples in a piece.
pub const SEG: usize = HOP * (FRAMES - 1);
const STRIDE: usize = SEG * 3 / 4;
/// What the network takes: L re, L im, R re, R im, each `[BINS][FRAMES]`.
pub const INPUT: usize = 4 * BINS * FRAMES;
/// What it gives: per stem in its own order (drums, bass, other, vocals), per channel, re then im, `[BINS][FRAMES]`.
pub const OUTPUT: usize = 4 * INPUT;
/// Its stems in [`STEMS`] order.
const FROM_STEMS: [usize; 4] = [3, 0, 1, 2];

/// Runs the network on one piece: [`INPUT`] values to [`OUTPUT`], None where it failed.
pub trait Masks {
    fn masks(&self, input: &[f32]) -> Option<Vec<f32>>;
}

struct Fft {
    window: Vec<f32>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
}

impl Fft {
    fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        Fft {
            window: (0..NFFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / NFFT as f32).cos()).collect(),
            forward: planner.plan_fft_forward(NFFT),
            inverse: planner.plan_fft_inverse(NFFT),
        }
    }

    /// One piece (up to [`SEG`] samples a channel, zero past the end) through the network: its stems,
    /// `[stem][channel][sample]` in [`STEMS`] order, [`SEG`] samples each.
    fn piece(&self, net: &impl Masks, channels: [&[f32]; 2]) -> Option<Vec<[Vec<f32>; 2]>> {
        let at = |c: usize, i: isize| {
            // Reflected at both ends of the piece, as PyTorch pads a centred STFT.
            let n = SEG as isize;
            let i = if i < 0 {
                -i
            } else if i >= n {
                2 * (n - 1) - i
            } else {
                i
            };
            channels[c].get(i as usize).copied().unwrap_or(0.0)
        };
        let mut spec = vec![Complex32::default(); 2 * FRAMES * (BINS + 1)];
        let mut buf = vec![0.0f32; NFFT];
        for c in 0..2 {
            for f in 0..FRAMES {
                for (i, b) in buf.iter_mut().enumerate() {
                    *b = at(c, (f * HOP + i) as isize - (NFFT / 2) as isize) * self.window[i];
                }
                let out = &mut spec[(c * FRAMES + f) * (BINS + 1)..][..BINS + 1];
                self.forward.process(&mut buf, out).ok()?;
            }
        }
        let mut input = vec![0.0f32; INPUT];
        for c in 0..2 {
            for f in 0..FRAMES {
                for b in 0..BINS {
                    let z = spec[(c * FRAMES + f) * (BINS + 1) + b];
                    input[((c * 2) * BINS + b) * FRAMES + f] = z.re;
                    input[((c * 2 + 1) * BINS + b) * FRAMES + f] = z.im;
                }
            }
        }
        let n = INPUT as f64;
        let mean = input.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
        let var = input.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum::<f64>() / (n - 1.0);
        let scale = (var.sqrt() as f32).max(1e-5);
        input.iter_mut().for_each(|v| *v /= scale);
        let m = net.masks(&input)?;
        if m.len() != OUTPUT {
            return None;
        }
        let len = SEG + NFFT;
        let mut env = vec![0.0f32; len];
        for f in 0..FRAMES {
            for (i, w) in self.window.iter().enumerate() {
                env[f * HOP + i] += w * w;
            }
        }
        let mut stems: Vec<[Vec<f32>; 2]> = (0..STEMS.len()).map(|_| [vec![0.0; SEG], vec![0.0; SEG]]).collect();
        let mut est = vec![Complex32::default(); BINS + 1];
        let mut time = vec![0.0f32; NFFT];
        let mut sum = vec![0.0f32; len];
        for (s, stem) in stems.iter_mut().enumerate() {
            let theirs = FROM_STEMS[s];
            for (c, out) in stem.iter_mut().enumerate() {
                sum.iter_mut().for_each(|v| *v = 0.0);
                let plane = |ri: usize, b: usize, f: usize| m[(((theirs * 2 + c) * 2 + ri) * BINS + b) * FRAMES + f];
                for f in 0..FRAMES {
                    let z = &spec[(c * FRAMES + f) * (BINS + 1)..][..BINS + 1];
                    for b in 0..BINS {
                        est[b] = Complex32::new(plane(0, b, f), plane(1, b, f)) * z[b];
                    }
                    est[0].im = 0.0;
                    est[BINS] = Complex32::default();
                    self.inverse.process(&mut est, &mut time).ok()?;
                    for (i, t) in time.iter().enumerate() {
                        sum[f * HOP + i] += t * self.window[i] / NFFT as f32;
                    }
                }
                for (i, o) in out.iter_mut().enumerate() {
                    let e = env[i + NFFT / 2];
                    *o = if e > 1e-11 { sum[i + NFFT / 2] / e } else { 0.0 };
                }
            }
        }
        Some(stems)
    }
}

/// The cross-fade a piece is weighed with, at sample `i` of it.
fn weight(i: usize) -> f32 {
    let half = SEG / 2;
    if i < half {
        (i + 1) as f32 / half as f32
    } else {
        (SEG - i) as f32 / half as f32
    }
}

/// Separates a stereo track at 44.1 kHz as [`crate::spleeter::separate_in_chunks`] does, with the same `ready`
/// (stems in [`STEMS`] order, `lead` samples before each chunk). Pieces go from the one holding `from` to the end, then
/// back to the start. Returns false where `ready` stopped it, or where the network failed.
pub fn separate_in_chunks(
    net: &impl Masks,
    channels: [&[f32]; 2],
    from: usize,
    chunk: usize,
    lead: usize,
    mut ready: impl FnMut(usize, Vec<[&[f32]; 2]>) -> bool,
) -> bool {
    let len = channels[0].len();
    if len == 0 {
        return true;
    }
    let fft = Fft::new();
    let pieces = len.div_ceil(STRIDE);
    let first = (from / STRIDE).min(pieces - 1);
    let span = |p: usize| (p * STRIDE, (p * STRIDE + SEG).min(len));
    let overlaps = |p: usize, (a, b): (usize, usize)| {
        let (s, e) = span(p);
        s < b && e > a
    };
    let chunks = len.div_ceil(chunk);
    let range = |k: usize| (k * chunk, ((k + 1) * chunk).min(len));
    let mut local: Vec<Option<Vec<[Vec<f32>; 2]>>> = (0..pieces).map(|_| None).collect();
    let mut finished = vec![false; pieces];
    let mut sent = vec![false; chunks];
    for p in (first..pieces).chain((0..first).rev()) {
        let (s, e) = span(p);
        let Some(stems) = fft.piece(net, [&channels[0][s..e], &channels[1][s..e]]) else { return false };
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
                (0..STEMS.len()).map(|_| [vec![0.0; b - a], vec![0.0; b - a]]).collect();
            let mut weights = vec![0.0f32; b - a];
            for (q, l) in local.iter().enumerate() {
                let Some(l) = l else { continue };
                let (qs, qe) = span(q);
                let (lo, hi) = (a.max(qs), b.min(qe));
                for i in lo..hi.max(lo) {
                    let w = weight(i - qs);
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
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives all of the mix to one stem (its index in the network's order) and none to the rest.
    struct All(usize);

    impl Masks for All {
        fn masks(&self, input: &[f32]) -> Option<Vec<f32>> {
            assert_eq!(input.len(), INPUT);
            let mut m = vec![0.0; OUTPUT];
            for c in 0..2 {
                let re = ((self.0 * 2 + c) * 2) * BINS * FRAMES;
                m[re..re + BINS * FRAMES].iter_mut().for_each(|v| *v = 1.0);
            }
            Some(m)
        }
    }

    #[test]
    fn a_whole_mask_gives_the_mix_back_in_that_stem() {
        let len = 2 * SEG + 54_321;
        let channels: [Vec<f32>; 2] = [0.013f32, 0.021]
            .map(|w| (0..len).map(|i| (i as f32 * w).sin() * 0.4 + ((i * 7919) % 97) as f32 / 1000.0).collect());
        let mut got: Vec<[Vec<f32>; 2]> = (0..4).map(|_| [vec![0.0; len], vec![0.0; len]]).collect();
        let chunk = 100_000;
        let done = separate_in_chunks(&All(3), [&channels[0], &channels[1]], 150_000, chunk, 0, |k, parts| {
            for (g, p) in got.iter_mut().zip(&parts) {
                for c in 0..2 {
                    g[c][k * chunk..k * chunk + p[c].len()].copy_from_slice(p[c]);
                }
            }
            true
        });
        assert!(done);
        // The network's vocals are ours first; the top bin it never sees is all that is lost.
        for c in 0..2 {
            let err = got[0][c].iter().zip(&channels[c]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(err < 1e-3, "{err}");
            assert!(got[1][c].iter().all(|v| v.abs() < 1e-6));
        }
    }

    /// Writes the network's input for the first piece of a test signal to `DJS_STUDENT_INPUT`, to check by hand
    /// against PyTorch's `stft` of the same signal (matched to 1e-5 of the largest value when written).
    #[test]
    #[ignore = "a check against PyTorch, by hand"]
    fn writes_the_first_input() {
        struct Dump;
        impl Masks for Dump {
            fn masks(&self, input: &[f32]) -> Option<Vec<f32>> {
                let bytes: Vec<u8> = input.iter().flat_map(|v| v.to_le_bytes()).collect();
                std::fs::write(std::env::var("DJS_STUDENT_INPUT").ok()?, bytes).ok()?;
                None
            }
        }
        let channels: [Vec<f32>; 2] = [0.013f32, 0.021]
            .map(|w| (0..SEG).map(|i| (i as f32 * w).sin() * 0.4 + ((i * 7919) % 97) as f32 / 1000.0).collect());
        separate_in_chunks(&Dump, [&channels[0], &channels[1]], 0, SEG, 0, |_, _| true);
    }
}
