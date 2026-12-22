//! The short-time Fourier transform the engine's models were trained with.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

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
