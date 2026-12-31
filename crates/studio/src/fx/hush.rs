//! Noise taken away while the music plays.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use super::{Block, Effect, store};
use crate::dsp::{coef, db_to_gain, fast_sin};
use crate::param::{Desc, desc};

pub const HUSH_PARAMS: [Desc; 4] = [
    desc("Range", 0.0, 40.0, 14.0),
    desc("Over noise gain", 0.0, 24.0, 8.0),
    desc("Release", 10.0, 500.0, 90.0),
    desc("Learns", 0.0, 1.0, 1.0),
];

/// Frames looked at together, and between two looks.
const SIZE: usize = 1024;
const HOP: usize = SIZE / 4;
const BINS: usize = SIZE / 2 + 1;
/// Looks that learn the noise from what there is at first: a fifth of a second.
const START: u32 = 40;
/// How far the quietest of a noise lies under its average, as power.
const UNDER: f32 = 1.8;

/// Turns hiss and hum down at every frequency where nothing else plays. It learns the noise as the quietest each
/// frequency has lately been; with Learns off it keeps what it knows.
pub struct Hush {
    rate: f32,
    p: [f32; 4],
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    /// Each side's last sound, and what is made of it, still adding up.
    heard: [Vec<f32>; 2],
    made: [Vec<f32>; 2],
    /// Frames into the hop in hand.
    fill: usize,
    time: Vec<f32>,
    spectra: [Vec<Complex32>; 2],
    scratch: Vec<Complex32>,
    /// Each frequency's power now and over a while, the noise's, and what it is turned to.
    power: Vec<f32>,
    slow: Vec<f32>,
    noise: Vec<f32>,
    gain: Vec<f32>,
    raw: Vec<f32>,
    /// Looks so far, counted while the first of them learn the noise.
    looks: u32,
    reduction: f32,
}

impl std::fmt::Debug for Hush {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hush").field("p", &self.p).finish_non_exhaustive()
    }
}

impl Hush {
    pub fn new(rate: f32) -> Self {
        let mut plan = RealFftPlanner::<f32>::new();
        let (there, back) = (plan.plan_fft_forward(SIZE), plan.plan_fft_inverse(SIZE));
        let scratch = vec![Complex32::default(); there.get_scratch_len().max(back.get_scratch_len())];
        Self {
            rate,
            p: HUSH_PARAMS.map(|d| d.default),
            // The root of a raised cosine, there and back; four of them over each other add up to two.
            window: (0..SIZE).map(|i| fast_sin(0.5 * (i as f32 + 0.5) / SIZE as f32)).collect(),
            heard: [0, 1].map(|_| vec![0.0; SIZE]),
            made: [0, 1].map(|_| vec![0.0; SIZE]),
            fill: 0,
            time: there.make_input_vec(),
            spectra: [there.make_output_vec(), there.make_output_vec()],
            scratch,
            power: vec![0.0; BINS],
            slow: vec![0.0; BINS],
            noise: vec![0.0; BINS],
            gain: vec![1.0; BINS],
            raw: vec![1.0; BINS],
            looks: 0,
            reduction: 0.0,
            there,
            back,
        }
    }

    /// A hop of new sound is in: one look at the last [`SIZE`] frames.
    fn look(&mut self) {
        for (heard, spectrum) in self.heard.iter().zip(&mut self.spectra) {
            for ((t, x), w) in self.time.iter_mut().zip(heard).zip(&self.window) {
                *t = x * w;
            }
            // The lengths are the plan's own, which is all it could fail on.
            let _ = self.there.process_with_scratch(&mut self.time, spectrum, &mut self.scratch);
        }
        let [range, over, release, learns] = self.p;
        let (floor, over) = (db_to_gain(-range), db_to_gain(over).powi(2));
        let hop = self.rate / HOP as f32;
        // The noise it knows rises 3 dB a second at most, so a held note is long in being taken for it.
        let rise = 10f32.powf(0.3 / hop);
        let (quick, even, fall) = (coef(10.0, hop), coef(150.0, hop), coef(release, hop));
        let [left, right] = &self.spectra;
        for (k, now) in self.raw.iter_mut().enumerate() {
            *now = 0.5 * (left[k].norm_sqr() + right[k].norm_sqr()) + 1e-12;
        }
        for k in 0..BINS {
            // Neighbours together: one frequency of a hiss jumps about, five of them hardly do.
            let at = |d: isize| self.raw[k.saturating_add_signed(d).min(BINS - 1)];
            let now = (at(-2) + at(2)) * 0.111 + (at(-1) + at(1)) * 0.222 + at(0) * 0.334;
            self.power[k] = now + (self.power[k] - now) * quick;
            self.slow[k] = now + (self.slow[k] - now) * even;
        }
        self.looks = self.looks.saturating_add(1);
        if self.looks <= START {
            // The first moments are taken for the noise, unless they are too loud to be one.
            const LOUD: f32 = SIZE as f32 * 0.5 * 0.02 * 0.02;
            if self.looks == 4 {
                self.slow.copy_from_slice(&self.power);
            }
            for (n, s) in self.noise.iter_mut().zip(&self.slow) {
                *n = s.min(LOUD);
            }
        } else if learns >= 0.5 {
            for (n, s) in self.noise.iter_mut().zip(&self.slow) {
                *n = s.min(*n * rise);
            }
        }
        for ((g, p), n) in self.raw.iter_mut().zip(&self.power).zip(&self.noise) {
            // Shut at the noise, open at Over noise above it, and in between by how far.
            *g = ((p / (n * UNDER) - 1.0) / (over - 1.0).max(0.01)).clamp(0.0, 1.0);
        }
        let mut least = 1.0f32;
        for k in 0..BINS {
            // Neighbours together, so no lone bin is left to chirp.
            let (a, b) = (k.saturating_sub(1), (k + 1).min(BINS - 1));
            let want = floor + (1.0 - floor) * (0.25 * self.raw[a] + 0.5 * self.raw[k] + 0.25 * self.raw[b]);
            let g = &mut self.gain[k];
            *g = want.max(want + (*g - want) * fall);
            least = least.min(*g);
        }
        self.reduction = 20.0 * least.max(1e-3).log10();
        let scale = 0.5 / SIZE as f32;
        for (made, spectrum) in self.made.iter_mut().zip(&mut self.spectra) {
            for (x, g) in spectrum.iter_mut().zip(&self.gain) {
                *x *= g * scale;
            }
            (spectrum[0].im, spectrum[BINS - 1].im) = (0.0, 0.0);
            let _ = self.back.process_with_scratch(spectrum, &mut self.time, &mut self.scratch);
            made.copy_within(HOP.., 0);
            made[SIZE - HOP..].fill(0.0);
            for ((m, t), w) in made.iter_mut().zip(&self.time).zip(&self.window) {
                *m += t * w;
            }
        }
        for heard in &mut self.heard {
            heard.copy_within(HOP.., 0);
        }
    }
}

impl Effect for Hush {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &HUSH_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let mut from = 0;
        while from < n {
            let m = (n - from).min(HOP - self.fill);
            for ((x, heard), made) in [&mut *b.left, &mut *b.right].into_iter().zip(&mut self.heard).zip(&self.made) {
                let x = &mut x[from..from + m];
                heard[SIZE - HOP + self.fill..][..m].copy_from_slice(x);
                x.copy_from_slice(&made[self.fill..][..m]);
            }
            self.fill += m;
            from += m;
            if self.fill == HOP {
                self.fill = 0;
                self.look();
            }
        }
    }

    fn reset(&mut self) {
        // The noise it has learnt stays: the room is the same.
        self.heard.iter_mut().chain(&mut self.made).for_each(|v| v.fill(0.0));
        self.power.fill(0.0);
        self.slow.copy_from_slice(&self.noise);
    }

    fn latency(&self) -> usize {
        SIZE
    }

    fn tail(&self) -> usize {
        2 * SIZE
    }

    fn reduction(&self) -> f32 {
        self.reduction
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    fn hiss(n: usize, level: f32) -> Vec<f32> {
        let mut noise = crate::dsp::Noise::default();
        (0..n).map(|_| noise.white() * level).collect()
    }

    fn power(x: &[f32]) -> f32 {
        10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).log10()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn hiss_goes_and_the_note_in_it_stays() {
        let mut fx = made(EffectKind::Hush, &[(0, 20.0)]);
        let mut x = hiss(144_000, 0.01);
        x[96_000..].iter_mut().zip(sine(1000.0, 0.3, 48_000)).for_each(|(x, s)| *x += s);
        let out = through(fx.as_mut(), &x).0;
        let less = power(&out[60_000..90_000]) - power(&x[60_000..90_000]);
        assert!((-21.0..-14.0).contains(&less), "{less} dB");
        assert!((level_at(&out[120_000..], 1000.0) - 0.3).abs() < 0.01, "{}", level_at(&out[120_000..], 1000.0));
        // The note is all there from its start.
        assert!(peak(&out[96_000 + SIZE..96_000 + SIZE + 960]) > 0.27);
        assert!(fx.reduction() < -14.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_no_range_it_only_delays() {
        let mut fx = made(EffectKind::Hush, &[(0, 0.0)]);
        let x = hiss(9600, 0.3);
        let out = through(fx.as_mut(), &x).0;
        let late = fx.latency();
        let off = out[late + SIZE..].iter().zip(&x[SIZE..]).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-4, "{off}");
    }
}
