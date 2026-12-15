//! HTDemucs (MIT, facebookresearch/demucs) around its network, which runs on the NPU: the spectrum it is given and the
//! stems made from what it gives back. Its pieces are `SEGMENT` frames of 44.1 kHz stereo.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

pub const NFFT: usize = 4096;
pub const HOP: usize = NFFT / 4;
/// Bins the network sees: the transform's, less the top one.
pub const BINS: usize = NFFT / 2;
/// Frames in a piece: 2.6 s, the longest the NPU takes.
pub const SEGMENT: usize = 112 * HOP;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn read(dir: &str, name: &str) -> Vec<f32> {
        let b = std::fs::read(format!("{dir}/{name}.f32")).unwrap();
        b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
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
}
