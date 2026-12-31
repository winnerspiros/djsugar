//! What each part of a song sounds like by itself, for the mix to be worked out from: its level in every band as the
//! song goes on, its peaks and which side it leans to.

use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;

use djsugar_studio::Sample;
use djsugar_studio::dsp::{Biquad, Shape};

/// Frames a look at the sound takes, and how far the next one is.
const FFT: usize = 4096;
const HOP: usize = 2048;
/// The middles of the bands heard, in Hz, a third of an octave apart; the first reaches down to 20.
pub const BANDS: [f32; 27] = [
    40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0, 1000.0, 1250.0,
    1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10_000.0, 12_500.0, 16_000.0,
];
/// Something in each band: its power, or a gain.
pub type Bands = [f32; BANDS.len()];

/// Looks a block of loudness is measured over (0.4 s), and how many on the next one starts.
const BLOCK: usize = 9;
const NEXT: usize = 3;
/// Blocks under this many LUFS are silence; so are those this far under the mean of the rest.
const SILENT: f32 = -70.0;
const GATE: f32 = 10.0;

pub fn db(power: f32) -> f32 {
    10.0 * power.max(1e-12).log10()
}

pub fn power(db: f32) -> f32 {
    10f32.powf(db / 10.0)
}

/// How much of each band's power the ear takes for loudness (ITU-R BS.1770's weighting).
pub fn ear(rate: f32) -> Bands {
    let (mut head, mut low) = (Biquad::default(), Biquad::default());
    head.set(Shape::HighShelf, 1682.0, 0.707, 4.0, rate);
    low.set(Shape::HighPass, 38.1, 0.5, 0.0, rate);
    BANDS.map(|f| power(head.response(f, rate) + low.response(f, rate)))
}

/// Loudness in LUFS of what has the weighted power `heard` at each look, its pauses left out.
pub fn loudness(heard: &[f32]) -> f32 {
    let lufs = |p: f32| if p > 0.0 { db(p) - 0.691 } else { f32::NEG_INFINITY };
    let mean = |v: &[f32]| if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
    let blocks: Vec<f32> = match heard.len() {
        0..=BLOCK => vec![mean(heard)],
        _ => heard.windows(BLOCK).step_by(NEXT).map(mean).collect(),
    };
    let loud: Vec<f32> = blocks.into_iter().filter(|&p| lufs(p) > SILENT).collect();
    let gate = lufs(mean(&loud)) - GATE;
    lufs(mean(&loud.into_iter().filter(|&p| lufs(p) > gate).collect::<Vec<_>>()))
}

/// One part of the song alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    /// At each look: every band's power, both sides together, and the highest sample.
    pub looks: Vec<Bands>,
    pub peaks: Vec<f32>,
    /// Power of the left and the right.
    pub sides: [f32; 2],
}

impl Sound {
    /// The mean power of each band while it plays: over the looks within 20 dB of its loudest.
    pub fn mean(&self) -> Bands {
        let whole = |b: &Bands| b.iter().sum::<f32>();
        let least = self.looks.iter().map(whole).fold(0.0, f32::max) * 0.01;
        let mut sum = [0.0; BANDS.len()];
        let mut n = 0;
        for b in self.looks.iter().filter(|b| whole(b) > least) {
            sum.iter_mut().zip(b).for_each(|(s, v)| *s += v);
            n += 1;
        }
        sum.map(|s| s / n.max(1) as f32)
    }

    /// The share of its power under `hz`.
    pub fn under(&self, hz: f32) -> f32 {
        let mean = self.mean();
        let low: f32 = mean.iter().zip(BANDS).filter(|(_, f)| *f < hz).map(|(p, _)| p).sum();
        low / mean.iter().sum::<f32>().max(1e-20)
    }

    /// Its highest sample.
    pub fn top(&self) -> f32 {
        self.peaks.iter().copied().fold(0.0, f32::max)
    }

    /// How many dB more there is on the right than on the left.
    pub fn leans(&self) -> f32 {
        db(self.sides[1]) - db(self.sides[0])
    }
}

/// Listens to stretches of sound one after another.
pub struct Listener {
    fft: std::sync::Arc<dyn realfft::RealToComplex<f32>>,
    window: Vec<f32>,
    /// Makes the bins' sum the mean square of the sound.
    scale: f32,
    bins: [std::ops::Range<usize>; BANDS.len()],
    time: Vec<f32>,
    freq: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl Listener {
    pub fn new(rate: f32) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
        let window: Vec<f32> =
            (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
        let scale = 2.0 / (FFT as f32 * window.iter().map(|w| w * w).sum::<f32>());
        let bin = |hz: f32| ((hz * FFT as f32 / rate).round() as usize).clamp(1, FFT / 2);
        let edge = 2f32.powf(1.0 / 6.0);
        let bins = std::array::from_fn(|b| {
            let from = if b == 0 { 20.0 } else { BANDS[b - 1] * edge };
            bin(from)..bin(BANDS[b] * edge).max(bin(from) + 1)
        });
        let (time, freq, scratch) = (fft.make_input_vec(), fft.make_output_vec(), fft.make_scratch_vec());
        Self { fft, window, scale, bins, time, freq, scratch }
    }

    /// Adds what `s` sounds like to `to`, at `gain`.
    pub fn hear(&mut self, s: &Sample, gain: f32, to: &mut Sound) {
        let scale = self.scale * gain * gain;
        for at in (0..s.left.len()).step_by(HOP) {
            let mut bands = [0.0; BANDS.len()];
            for (x, side) in [&s.left, &s.right].into_iter().zip(&mut to.sides) {
                let part = &x[at..(at + FFT).min(x.len())];
                let hop = &part[..part.len().min(HOP)];
                *side += hop.iter().map(|v| v * v).sum::<f32>() * gain * gain;
                self.time.fill(0.0);
                self.time.iter_mut().zip(part).zip(&self.window).for_each(|((t, v), w)| *t = v * w);
                if self.fft.process_with_scratch(&mut self.time, &mut self.freq, &mut self.scratch).is_err() {
                    continue;
                }
                for (band, bins) in bands.iter_mut().zip(&self.bins) {
                    *band += self.freq[bins.clone()].iter().map(Complex32::norm_sqr).sum::<f32>() * scale;
                }
            }
            to.looks.push(bands);
            let hop = at..(at + HOP).min(s.left.len());
            let top = s.left[hop.clone()].iter().chain(&s.right[hop]).fold(0.0f32, |m, v| m.max(v.abs()));
            to.peaks.push(top * gain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_studio::loudness::measure;

    fn tone(hz: f32, amp: f32, secs: f32) -> Sample {
        let wave = |i: usize| amp * (std::f32::consts::TAU * hz * i as f32 / 44_100.0).sin();
        let x: Vec<f32> = (0..(secs * 44_100.0) as usize).map(wave).collect();
        Sample::stereo(44_100.0, x.clone(), x)
    }

    fn heard(s: &Sample) -> Sound {
        let mut out = Sound::default();
        Listener::new(s.rate).hear(s, 1.0, &mut out);
        out
    }

    #[test]
    fn loudness_by_bands_agrees_with_the_meter() {
        let ear = ear(44_100.0);
        for (hz, amp) in [(60.0, 0.8), (440.0, 0.25), (3000.0, 0.1), (9000.0, 0.3)] {
            let s = tone(hz, amp, 3.0);
            let h = heard(&s);
            let weighed: Vec<f32> = h.looks.iter().map(|b| b.iter().zip(&ear).map(|(p, e)| p * e).sum()).collect();
            let (mine, meter) = (loudness(&weighed), measure(&s.left, &s.right, s.rate).integrated);
            assert!((mine - meter).abs() < 0.8, "{hz} Hz: {mine} against {meter}");
        }
        assert_eq!(loudness(&[0.0; 40]), f32::NEG_INFINITY);
    }

    #[test]
    fn a_sound_is_heard_in_its_band_with_its_peak_and_side() {
        let mut s = tone(1000.0, 0.5, 1.0);
        s.right.iter_mut().for_each(|v| *v *= 0.5);
        let h = heard(&s);
        let mean = h.mean();
        let top = (0..BANDS.len()).max_by(|&a, &b| mean[a].total_cmp(&mean[b])).unwrap();
        assert_eq!(BANDS[top], 1000.0);
        assert!((h.leans() + 6.02).abs() < 0.1 && (h.peaks[3] - 0.5).abs() < 0.01);
        assert!(h.under(500.0) < 0.01 && h.under(2000.0) > 0.99);
    }
}
