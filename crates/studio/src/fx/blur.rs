//! Sound held in the air: every frequency rings on after it was played, for a moment or for good.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use super::kit::{Glide, Late, mix};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::dsp::{Noise, db_to_gain, fast_exp2, fast_sin};
use crate::param::{Desc, desc};

pub const BLUR_PARAMS: [Desc; 6] = [
    desc("Blur time", 10.0, 20_000.0, 1500.0),
    desc("Damping", 0.0, 1.0, 0.3),
    desc("Whisper", 0.0, 1.0, 0.0),
    desc("Freeze", 0.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 0.5),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const BLUR_PRESETS: &[Preset] = &[
    Preset { name: "Afterglow", knobs: &[] },
    Preset { name: "Long hold", knobs: &[(0, 9000.0), (1, 0.15), (4, 0.6)] },
    Preset { name: "Dark wash", knobs: &[(0, 4000.0), (1, 0.9), (4, 0.7)] },
    Preset { name: "Breath", knobs: &[(0, 2500.0), (2, 0.8), (4, 0.5)] },
    Preset { name: "Ghost only", knobs: &[(0, 3000.0), (2, 0.25), (4, 1.0)] },
    Preset { name: "Short smear", knobs: &[(0, 250.0), (1, 0.0), (4, 1.0)] },
];

/// Frames looked at together, and between two looks.
const SIZE: usize = 2048;
const HOP: usize = SIZE / 4;
const BINS: usize = SIZE / 2 + 1;
/// How many times sooner the highest frequency dies than the lowest, at Damping's most.
const DAMPS: f32 = 6.0;

/// One side's sound as it is held: how loud each frequency still is, where it is in its turn, and how far it turns
/// between two looks.
#[derive(Debug)]
struct Held {
    level: Vec<f32>,
    turn: Vec<Complex32>,
    step: Vec<Complex32>,
    /// The look before this one and how loud it was, to tell how far each frequency turned since.
    before: Vec<Complex32>,
    was: Vec<f32>,
}

impl Held {
    fn new() -> Self {
        let one = Complex32::new(1.0, 0.0);
        Self {
            level: vec![0.0; BINS],
            turn: vec![one; BINS],
            step: vec![one; BINS],
            before: vec![Complex32::default(); BINS],
            was: vec![0.0; BINS],
        }
    }

    fn clear(&mut self) {
        self.level.fill(0.0);
        self.before.fill(Complex32::default());
        self.was.fill(0.0);
    }
}

/// Holds on to every frequency after it has sounded and lets it die away over Blur time, the highs sooner with
/// Damping: a wash that follows the music without any echo or room in it. Freeze stops listening and keeps what is
/// there for good; Whisper scatters the held sound's phases until notes turn to breath.
pub struct Blur {
    rate: f32,
    p: [f32; 6],
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    /// Each side's last sound, and what is made of it, still adding up.
    heard: [Vec<f32>; 2],
    made: [Vec<f32>; 2],
    /// Frames into the hop in hand.
    fill: usize,
    time: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    held: [Held; 2],
    /// Which frequencies are held on to in this look, not taken over.
    kept: Vec<bool>,
    noise: Noise,
    dry: Late,
    wet: Glide,
    out: Glide,
}

impl std::fmt::Debug for Blur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Blur").field("p", &self.p).finish_non_exhaustive()
    }
}

impl Blur {
    pub fn new(rate: f32) -> Self {
        let mut plan = RealFftPlanner::<f32>::new();
        let (there, back) = (plan.plan_fft_forward(SIZE), plan.plan_fft_inverse(SIZE));
        let scratch = vec![Complex32::default(); there.get_scratch_len().max(back.get_scratch_len())];
        Self {
            rate,
            p: BLUR_PARAMS.map(|d| d.default),
            // The root of a raised cosine, there and back; four of them over each other add up to two.
            window: (0..SIZE).map(|i| fast_sin(0.5 * (i as f32 + 0.5) / SIZE as f32)).collect(),
            heard: [0, 1].map(|_| vec![0.0; SIZE]),
            made: [0, 1].map(|_| vec![0.0; SIZE]),
            fill: 0,
            time: there.make_input_vec(),
            spectrum: there.make_output_vec(),
            scratch,
            held: [Held::new(), Held::new()],
            kept: vec![false; BINS],
            noise: Noise::default(),
            dry: Late::new(SIZE),
            wet: Glide::default(),
            out: Glide::default(),
            there,
            back,
        }
    }

    /// A hop of new sound is in: one look at the last [`SIZE`] frames.
    fn look(&mut self) {
        let [time, damping, whisper, freeze, ..] = self.p;
        let frozen = freeze >= 0.5;
        // What is left of a frequency a look later, as a power of two: 60 dB down after Blur time.
        let falls = -(1000f32.log2()) * HOP as f32 / (time * 0.001 * self.rate);
        let damps = damping * (DAMPS - 1.0) / BINS as f32;
        let scale = 0.5 / SIZE as f32;
        for ((heard, made), held) in self.heard.iter_mut().zip(&mut self.made).zip(&mut self.held) {
            for ((t, x), w) in self.time.iter_mut().zip(&*heard).zip(&self.window) {
                *t = x * w;
            }
            // The lengths are the plan's own, which is all it could fail on.
            let _ = self.there.process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.scratch);
            for (k, x) in self.spectrum.iter().enumerate() {
                // The library's own length takes care of numbers no sound has, at ten times the cost.
                let now = x.norm_sqr().sqrt();
                let level = &mut held.level[k];
                let left = if frozen { *level } else { *level * fast_exp2(falls * (1.0 + damps * k as f32)) };
                self.kept[k] = frozen || now < left;
                if self.kept[k] {
                    *level = left;
                } else {
                    // Louder than what is held: it is taken over, with the way it turns. The turn is evened out over
                    // two looks, so the last one before a note ends, which sees its end, does not set it alone.
                    let size = now * held.was[k];
                    if size > 1e-30 {
                        let step = held.step[k] * size + *x * held.before[k].conj();
                        held.step[k] = step * (1.0 / step.norm_sqr().sqrt().max(1e-30));
                        held.turn[k] = *x * (1.0 / now);
                    }
                    *level = now;
                }
                (held.before[k], held.was[k]) = (*x, now);
            }
            // What is held turns on as it last did, each hill of the spectrum as one with its top: a note's
            // frequencies stay in step and it rings as a note, not as a beating cluster.
            let mut start = 0;
            while start < BINS {
                let mut end = start + 1;
                while end < BINS && held.level[end] >= held.level[end - 1] {
                    end += 1;
                }
                let step = held.step[end - 1];
                while end < BINS && held.level[end] < held.level[end - 1] {
                    end += 1;
                }
                for k in (start..end).filter(|k| self.kept[*k]) {
                    let mut next = held.turn[k] * step;
                    if whisper > 0.0 {
                        // A little astray each time, until the note is breath.
                        let stray = Complex32::new(self.noise.white(), self.noise.white());
                        next = next + (stray * next - next) * whisper;
                        next /= next.norm_sqr().sqrt().max(1e-9);
                    }
                    // Kept at length one without a root: it never strays far in one step.
                    held.turn[k] = next * (1.5 - 0.5 * next.norm_sqr());
                }
                start = end;
            }
            for ((x, turn), level) in self.spectrum.iter_mut().zip(&held.turn).zip(&held.level) {
                *x = *turn * (*level * scale);
            }
            (self.spectrum[0].im, self.spectrum[BINS - 1].im) = (0.0, 0.0);
            let _ = self.back.process_with_scratch(&mut self.spectrum, &mut self.time, &mut self.scratch);
            made.copy_within(HOP.., 0);
            made[SIZE - HOP..].fill(0.0);
            for ((m, t), w) in made.iter_mut().zip(&self.time).zip(&self.window) {
                *m += t * w;
            }
            heard.copy_within(HOP.., 0);
        }
    }
}

impl Effect for Blur {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &BLUR_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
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
        let (wet, out) = (self.wet.to(self.p[4], n), self.out.to(db_to_gain(self.p[5]), n));
        for (x, dry) in [b.left, b.right].into_iter().zip(&dry) {
            for (i, x) in x.iter_mut().enumerate() {
                *x = mix(dry[i], *x, wet.at(i)) * out.at(i);
            }
        }
    }

    fn reset(&mut self) {
        self.heard.iter_mut().chain(&mut self.made).for_each(|v| v.fill(0.0));
        self.held.iter_mut().for_each(Held::clear);
        self.dry.clear();
    }

    fn latency(&self) -> usize {
        SIZE
    }

    fn tail(&self) -> usize {
        if self.p[3] >= 0.5 { usize::MAX } else { 2 * SIZE + (self.p[0] * 0.001 * self.rate) as usize }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A note of 0.4 s and then silence, through a blur with these knobs and nothing but the blur heard.
    fn note(hz: &[f32], knobs: &[(usize, f32)]) -> Vec<f32> {
        let mut x = vec![0.0; 96_000];
        for hz in hz {
            x[..19_200].iter_mut().zip(sine(*hz, 0.5, 19_200)).for_each(|(x, s)| *x += s);
        }
        through(made(EffectKind::Blur, &[&[(1, 0.0), (4, 1.0)], knobs].concat()).as_mut(), &x).0
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_no_time_to_ring_it_only_delays() {
        let mut noise = crate::dsp::Noise::default();
        let x: Vec<f32> = (0..24_000).map(|_| noise.white() * 0.3).collect();
        let mut fx = made(EffectKind::Blur, &[(0, 10.0), (4, 1.0)]);
        let out = through(fx.as_mut(), &x).0;
        let late = fx.latency();
        let off = out[late + SIZE..].iter().zip(&x[SIZE..]).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
        assert!(off < 1e-3 * x.iter().map(|v| v * v).sum::<f32>(), "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_note_rings_on_at_its_own_pitch_for_the_time_set() {
        let (long, short) = (note(&[440.0], &[(0, 4000.0)]), note(&[440.0], &[(0, 100.0)]));
        // Half a second and a whole one after the note's end.
        let at = 19_200 + SIZE + 24_000;
        let level = |at: usize, hz: f32| level_at(&long[at - 4800..at + 4800], hz);
        let (first, second, beside) = (level(at, 440.0), level(at + 24_000, 440.0), level(at, 470.0));
        // With four seconds to ring, half a second takes 7.5 dB off; a tenth of a second leaves nothing.
        assert!(
            (0.17..0.26).contains(&first) && (second / first - 0.42).abs() < 0.05 && beside < 0.01,
            "{first} {second} {beside}"
        );
        assert!(peak(&short[at..]) < 1e-3);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn damping_lets_the_highs_go_first() {
        let ratio = |damping: f32| {
            let out = note(&[300.0, 6000.0], &[(0, 4000.0), (1, damping)]);
            let after = &out[19_200 + SIZE + 14_400..][..9600];
            level_at(after, 6000.0) / level_at(after, 300.0)
        };
        assert!(ratio(1.0) < 0.5 * ratio(0.0), "{} {}", ratio(0.0), ratio(1.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn frozen_it_holds_the_note_and_whisper_turns_it_to_breath() {
        let play = |whisper: f32| {
            let mut fx = made(EffectKind::Blur, &[(2, whisper), (4, 1.0)]);
            let _ = through(fx.as_mut(), &sine(440.0, 0.5, 24_000));
            fx.set(3, 1.0);
            assert_eq!(fx.tail(), usize::MAX);
            through(fx.as_mut(), &vec![0.0; 144_000]).0
        };
        let (held, breath) = (play(0.0), play(1.0));
        let power = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let end = &held[120_000..];
        assert!(
            (level_at(end, 440.0) - 0.5).abs() < 0.03 && (power(end) - 0.3536).abs() < 0.02,
            "{}",
            level_at(end, 440.0)
        );
        let end = &breath[120_000..];
        assert!(level_at(end, 440.0) < 0.1 && power(end) > 0.05, "{} {}", level_at(end, 440.0), power(end));
    }
}
