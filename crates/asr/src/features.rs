//! The log-mel picture the encoder reads: Whisper's recipe (16 kHz, 25 ms
//! Hann window, 10 ms hop, Slaney mel bands, log10, an 8-decade floor under
//! the loudest point, scaled to about -1..1).

use realfft::RealFftPlanner;

pub const RATE: usize = 16_000;
pub const HOP: usize = 160;
const WINDOW: usize = 400;
const BINS: usize = WINDOW / 2 + 1;

/// The mel filter bank, stored sparse: each band's first bin and weights.
pub struct Mel {
    bands: Vec<(usize, Vec<f32>)>,
    window: Vec<f32>,
}

impl std::fmt::Debug for Mel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Mel({} bands)", self.bands.len())
    }
}

fn hz_to_mel(hz: f64) -> f64 {
    if hz < 1000.0 { hz * 3.0 / 200.0 } else { 15.0 + (hz / 1000.0).ln() * 27.0 / 6.4f64.ln() }
}

fn mel_to_hz(mel: f64) -> f64 {
    if mel < 15.0 { mel * 200.0 / 3.0 } else { 1000.0 * ((mel - 15.0) * 6.4f64.ln() / 27.0).exp() }
}

impl Mel {
    pub fn new(bands: usize) -> Self {
        let top = hz_to_mel(RATE as f64 / 2.0);
        let edges: Vec<f64> = (0..bands + 2).map(|i| mel_to_hz(top * i as f64 / (bands + 1) as f64)).collect();
        let bin_hz = |b: usize| b as f64 * (RATE as f64 / 2.0) / (BINS - 1) as f64;
        let bands = (0..bands)
            .map(|m| {
                let (lo, mid, hi) = (edges[m], edges[m + 1], edges[m + 2]);
                let norm = 2.0 / (hi - lo);
                let weights: Vec<(usize, f32)> = (0..BINS)
                    .filter_map(|b| {
                        let f = bin_hz(b);
                        let w = ((f - lo) / (mid - lo)).min((hi - f) / (hi - mid)).max(0.0) * norm;
                        (w > 0.0).then_some((b, w as f32))
                    })
                    .collect();
                let first = weights.first().map_or(0, |w| w.0);
                let mut dense = vec![0.0; weights.last().map_or(0, |w| w.0 + 1 - first)];
                for (b, w) in weights {
                    dense[b - first] = w;
                }
                (first, dense)
            })
            .collect();
        let window = (0..WINDOW)
            .map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / WINDOW as f64).cos()) as f32)
            .collect();
        Mel { bands, window }
    }

    pub fn bands(&self) -> usize {
        self.bands.len()
    }

    /// Frames for `samples` of sound: one per hop.
    pub fn frames(samples: usize) -> usize {
        samples / HOP
    }

    /// The log-mel picture of 16 kHz mono sound, band-major
    /// (`[bands][frames]`), `samples / 160` frames wide.
    pub fn picture(&self, sound: &[f32]) -> Vec<f32> {
        let frames = Self::frames(sound.len());
        let n_bands = self.bands.len();
        let mut out = vec![0.0f32; n_bands * frames];
        if frames == 0 {
            return out;
        }
        let half = WINDOW / 2;
        // Reflect-padded, as numpy's `pad(mode="reflect")`.
        let at = |i: isize| -> f32 {
            let n = sound.len() as isize;
            let mut j = i;
            if n == 1 {
                return sound[0];
            }
            while j < 0 || j >= n {
                j = if j < 0 { -j } else { 2 * (n - 1) - j };
            }
            sound[j as usize]
        };
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
        let mut frame = fft.make_input_vec();
        let mut spectrum = fft.make_output_vec();
        let mut scratch = fft.make_scratch_vec();
        let mut power = vec![0.0f32; BINS];
        let mut top = f32::NEG_INFINITY;
        for t in 0..frames {
            let start = (t * HOP) as isize - half as isize;
            if start >= 0 && start as usize + WINDOW <= sound.len() {
                let s = &sound[start as usize..start as usize + WINDOW];
                for ((f, &x), &w) in frame.iter_mut().zip(s).zip(&self.window) {
                    *f = x * w;
                }
            } else {
                for (i, (f, &w)) in frame.iter_mut().zip(&self.window).enumerate() {
                    *f = at(start + i as isize) * w;
                }
            }
            if fft.process_with_scratch(&mut frame, &mut spectrum, &mut scratch).is_err() {
                return out;
            }
            for (p, c) in power.iter_mut().zip(&spectrum) {
                *p = c.re * c.re + c.im * c.im;
            }
            for (m, (first, w)) in self.bands.iter().enumerate() {
                let e: f32 = w.iter().zip(&power[*first..]).map(|(a, b)| a * b).sum();
                let v = e.max(1e-10).log10();
                top = top.max(v);
                out[m * frames + t] = v;
            }
        }
        let floor = top - 8.0;
        for v in &mut out {
            *v = (v.max(floor) + 4.0) / 4.0;
        }
        out
    }
}
