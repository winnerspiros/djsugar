//! The short-time Fourier transform Spleeter was trained with: a periodic Hann
//! window of 4096 samples, hop 1024, frames starting at sample 0 and the end
//! padded with zeros (TensorFlow's `stft` with `pad_end`).

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

pub const FRAME: usize = 4096;
pub const HOP: usize = 1024;
pub const BINS: usize = FRAME / 2 + 1;

/// Overlap-adding the window twice (analysis and synthesis) at a quarter hop
/// sums to 1.5; Spleeter scales by 2/3 to undo it.
const WINDOW_GAIN: f32 = 2.0 / 3.0;

pub struct Stft {
    window: Vec<f32>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
}

impl Default for Stft {
    fn default() -> Self {
        Self::new()
    }
}

impl Stft {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        Stft {
            window: (0..FRAME).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAME as f32).cos()).collect(),
            forward: planner.plan_fft_forward(FRAME),
            inverse: planner.plan_fft_inverse(FRAME),
        }
    }

    /// Frames needed to cover `len` samples.
    pub fn frames(len: usize) -> usize {
        len.div_ceil(HOP)
    }

    /// Frame `k` of `x`: `BINS` complex values.
    pub fn frame(&self, x: &[f32], k: usize, out: &mut [Complex32]) {
        let start = k * HOP;
        let mut buf: Vec<f32> = (0..FRAME).map(|i| x.get(start + i).copied().unwrap_or(0.0) * self.window[i]).collect();
        self.forward.process(&mut buf, out).expect("FFT sizes are fixed");
    }

    /// The whole spectrogram of `x`, frame-major: `frames(len) * BINS` values.
    pub fn analyse(&self, x: &[f32]) -> Vec<Complex32> {
        let frames = Self::frames(x.len());
        let mut out = vec![Complex32::default(); frames * BINS];
        for (k, f) in out.chunks_mut(BINS).enumerate() {
            self.frame(x, k, f);
        }
        out
    }

    /// Overlap-adds frames `first..first + n` of `spec` (frame-major, `BINS`
    /// per frame) into `out`, where `out[0]` is sample 0 of the signal.
    /// Adding every frame once gives the signal back.
    pub fn synthesise(&self, spec: &[Complex32], first: usize, out: &mut [f32]) {
        let mut buf = vec![Complex32::default(); BINS];
        let mut time = vec![0.0f32; FRAME];
        for (j, f) in spec.chunks(BINS).enumerate() {
            buf.copy_from_slice(f);
            // A real signal's DC and Nyquist bins are real.
            buf[0].im = 0.0;
            buf[BINS - 1].im = 0.0;
            self.inverse.process(&mut buf, &mut time).expect("FFT sizes are fixed");
            let start = (first + j) * HOP;
            for (i, t) in time.iter().enumerate() {
                if let Some(o) = out.get_mut(start + i) {
                    *o += t * self.window[i] * WINDOW_GAIN / FRAME as f32;
                }
            }
        }
    }
}

/// The transform of `torch.stft` and `torch.istft` with `center=True`: a periodic Hann window, the signal padded
/// by reflection half a frame at each end, frame `t` centred on sample `t * hop`, unnormalised. The restoring
/// model was trained on exactly this, at any frame size.
pub struct Centered {
    pub size: usize,
    pub hop: usize,
    window: Vec<f32>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
}

impl Centered {
    pub fn new(size: usize, hop: usize) -> Self {
        let mut planner = RealFftPlanner::new();
        Centered {
            size,
            hop,
            window: (0..size).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos()).collect(),
            forward: planner.plan_fft_forward(size),
            inverse: planner.plan_fft_inverse(size),
        }
    }

    pub fn bins(&self) -> usize {
        self.size / 2 + 1
    }

    /// Frames torch gives for `len` samples.
    pub fn frames(&self, len: usize) -> usize {
        1 + len / self.hop
    }

    /// The spectrogram of `x` (longer than half a frame), frame-major: `frames(len) * bins()` values into `out`.
    pub fn analyse(&self, x: &[f32], out: &mut [Complex32]) {
        let (half, len) = (self.size / 2, x.len() as isize);
        assert!(x.len() > half && out.len() == self.frames(x.len()) * self.bins());
        let mut buf = vec![0.0f32; self.size];
        let mut scratch = self.forward.make_scratch_vec();
        for (t, spectrum) in out.chunks_exact_mut(self.bins()).enumerate() {
            for (i, (v, w)) in buf.iter_mut().zip(&self.window).enumerate() {
                let j = (t * self.hop + i) as isize - half as isize;
                let j = if j < 0 {
                    -j
                } else if j >= len {
                    2 * (len - 1) - j
                } else {
                    j
                };
                *v = x[j as usize] * w;
            }
            self.forward.process_with_scratch(&mut buf, spectrum, &mut scratch).expect("FFT sizes are fixed");
        }
    }

    /// The signal of `out.len()` samples back from `spec` (frame-major, `bins()` per frame): overlap-added and
    /// divided by the summed squared window, as `torch.istft` with `length` does.
    pub fn synthesise(&self, spec: &[Complex32], out: &mut [f32]) {
        let (bins, half) = (self.bins(), self.size / 2);
        let mut buf = vec![Complex32::default(); bins];
        let mut time = vec![0.0f32; self.size];
        let mut scratch = self.inverse.make_scratch_vec();
        let mut norm = vec![0.0f32; out.len()];
        out.fill(0.0);
        for (t, f) in spec.chunks_exact(bins).enumerate() {
            buf.copy_from_slice(f);
            // A real signal's DC and Nyquist bins are real: torch's inverse ignores their imaginary parts.
            buf[0].im = 0.0;
            buf[bins - 1].im = 0.0;
            self.inverse.process_with_scratch(&mut buf, &mut time, &mut scratch).expect("FFT sizes are fixed");
            for (i, (v, w)) in time.iter().zip(&self.window).enumerate() {
                let at = (t * self.hop + i) as isize - half as isize;
                if let Some(at) = usize::try_from(at).ok().filter(|&a| a < out.len()) {
                    out[at] += v * w / self.size as f32;
                    norm[at] += w * w;
                }
            }
        }
        for (o, n) in out.iter_mut().zip(&norm) {
            *o = if *n > 1e-11 { *o / n } else { 0.0 };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_then_synthesis_gives_the_signal_back() {
        let x: Vec<f32> =
            (0..50_000).map(|i| (i as f32 * 0.013).sin() * 0.5 + ((i * 7919) % 101) as f32 / 404.0).collect();
        let stft = Stft::new();
        let spec = stft.analyse(&x);
        let mut y = vec![0.0; x.len()];
        stft.synthesise(&spec, 0, &mut y);
        // The first and last 3 hops lack overlapping frames; Spleeter pads
        // the front with a frame of zeros for that reason.
        let worst = x[FRAME..x.len() - FRAME]
            .iter()
            .zip(&y[FRAME..x.len() - FRAME])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 1e-4, "worst error {worst}");
    }

    #[test]
    fn the_centred_transform_gives_the_whole_signal_back() {
        let x: Vec<f32> =
            (0..20_000).map(|i| (i as f32 * 0.021).sin() * 0.4 + ((i * 7919) % 97) as f32 / 400.0).collect();
        let stft = Centered::new(1024, 256);
        let mut spec = vec![Complex32::default(); stft.frames(x.len()) * stft.bins()];
        stft.analyse(&x, &mut spec);
        let mut y = vec![0.0; x.len()];
        stft.synthesise(&spec, &mut y);
        let worst = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-5, "worst error {worst}");
    }
}
