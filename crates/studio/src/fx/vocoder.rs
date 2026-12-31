//! A voice laid over another sound.

use std::f32::consts::PI;

use super::kit::{Glide, follow, mix};
use super::{Block, Effect, MOST, store};
use crate::dsp::{Biquad, Noise, Shape, coef, db_to_gain, key_to_hz, poly_blep};
use crate::param::{Desc, desc};

pub const VOCODER_PARAMS: [Desc; 11] = [
    desc("Plays", 0.0, 2.0, 0.0),
    desc("Note", 24.0, 84.0, 48.0),
    desc("Chord", 0.0, 7.0, 0.0),
    desc("Bands", 0.0, 3.0, 2.0),
    desc("Formant", -12.0, 12.0, 0.0),
    desc("Attack", 0.5, 100.0, 4.0),
    desc("Release", 5.0, 500.0, 35.0),
    desc("Hiss", 0.0, 1.0, 0.35),
    desc("Width", 0.0, 1.0, 0.4),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 24.0, 0.0),
];

/// What a [`Vocoder`] gives the voice to: the sidechain, or its own saws or hiss.
pub const CARRIERS: [&str; 3] = ["Sidechain", "Saws", "Hiss"];
pub const BANDS_OF: [&str; 4] = ["8", "16", "24", "32"];

pub const CHORDS: [&str; 8] = ["One note", "Octaves", "Fifth", "Major", "Minor", "Sus 4", "Major 7", "Minor 7"];

/// Each chord's notes over its root, in semitones.
pub(super) const CHORD: [[f32; 4]; 8] = [
    [0.0, 0.0, 0.0, 0.0],
    [0.0, 12.0, 24.0, -12.0],
    [0.0, 7.0, 12.0, 19.0],
    [0.0, 4.0, 7.0, 12.0],
    [0.0, 3.0, 7.0, 12.0],
    [0.0, 5.0, 7.0, 12.0],
    [0.0, 4.0, 7.0, 11.0],
    [0.0, 3.0, 7.0, 10.0],
];

/// The most bands.
const MOST_BANDS: usize = 32;
/// Eight bands filtered at once.
type Lanes = [f32; 8];
const GROUPS: usize = MOST_BANDS / 8;

/// Eight band passes of 24 dB an octave side by side.
#[derive(Clone, Copy, Debug, Default)]
struct Bank {
    g: Lanes,
    k: Lanes,
    d: Lanes,
    s: [Lanes; 4],
}

impl Bank {
    fn set(&mut self, lane: usize, hz: f32, q: f32, rate: f32) {
        let (g, k) = ((PI * (hz / rate).min(0.45)).tan(), 1.0 / q);
        (self.g[lane], self.k[lane], self.d[lane]) = (g, k, 1.0 / (1.0 + g * (g + k)));
    }

    #[inline]
    fn run(&mut self, x: f32) -> Lanes {
        let [s1, s2, s3, s4] = &mut self.s;
        let mut out = [0.0; 8];
        for i in 0..8 {
            let (g, k, d) = (self.g[i], self.k[i], self.d[i]);
            let h = (x - (g + k) * s1[i] - s2[i]) * d;
            let b = g * h + s1[i];
            let l = g * b + s2[i];
            s1[i] = g * h + b;
            s2[i] = g * b + l;
            let x = b * k;
            let h = (x - (g + k) * s3[i] - s4[i]) * d;
            let b = g * h + s3[i];
            let l = g * b + s4[i];
            s3[i] = g * h + b;
            s4[i] = g * b + l;
            out[i] = b * k;
        }
        out
    }
}

/// Makes the sidechain, or a chord of its own, speak with the voice it is on: the voice's level in each of up to 32
/// bands sets the other sound's.
#[derive(Debug)]
pub struct Vocoder {
    rate: f32,
    p: [f32; 11],
    voice: [Bank; GROUPS],
    other: [Bank; GROUPS],
    env: [Lanes; GROUPS],
    /// Each band's level left and right.
    pan: [[Lanes; 2]; GROUPS],
    phase: [f32; 8],
    noise: Noise,
    hiss: Biquad,
    wet: Glide,
    out: Glide,
}

impl Vocoder {
    pub fn new(rate: f32) -> Self {
        let mut v = Self {
            rate,
            p: VOCODER_PARAMS.map(|d| d.default),
            voice: [Bank::default(); GROUPS],
            other: [Bank::default(); GROUPS],
            env: [[0.0; 8]; GROUPS],
            pan: [[[0.0; 8]; 2]; GROUPS],
            // Apart, so the saws do not start as one click.
            phase: std::array::from_fn(|i| i as f32 * 0.37 % 1.0),
            noise: Noise::default(),
            hiss: Biquad::default(),
            wet: Glide::default(),
            out: Glide::default(),
        };
        v.hiss.set(Shape::HighPass, 5500.0, 0.707, 0.0, rate);
        v.tune();
        v
    }

    fn groups(&self) -> usize {
        self.p[3].round() as usize + 1
    }

    fn tune(&mut self) {
        const LOW: f32 = 90.0;
        const HIGH: f32 = 9000.0;
        let n = self.groups() * 8;
        let step = (HIGH / LOW).powf(1.0 / (n - 1) as f32);
        let q = 1.1 * step.sqrt() / (step - 1.0);
        let moved = (self.p[4] / 12.0).exp2();
        for i in 0..n {
            let hz = LOW * step.powi(i as i32);
            let (group, lane) = (i / 8, i % 8);
            self.voice[group].set(lane, hz, q, self.rate);
            self.other[group].set(lane, hz * moved, q, self.rate);
            // Every other band leans the other way; the lows stay in the middle.
            let lean = if i < n / 6 { 0.0 } else { self.p[8] * if i % 2 == 0 { 0.9 } else { -0.9 } };
            self.pan[group][0][lane] = 1.0 - lean.max(0.0);
            self.pan[group][1][lane] = 1.0 + lean.min(0.0);
        }
    }

    /// The sound the voice is given to.
    fn carrier(&mut self, b: &Block<'_>, out: &mut [f32]) {
        let mut plays = self.p[0].round() as u32;
        if let (0, Some((l, r))) = (plays, b.key) {
            out.iter_mut().zip(l.iter().zip(r)).for_each(|(o, (l, r))| *o = (l + r) * 0.5);
            return;
        }
        // With no sidechain picked it plays its own.
        plays = plays.max(1);
        if plays == 2 {
            out.iter_mut().for_each(|o| *o = self.noise.white() * 0.5);
            return;
        }
        out.fill(0.0);
        let chord = CHORD[self.p[2].round() as usize];
        let voices = if self.p[2] < 0.5 { 1 } else { 4 };
        for v in 0..2 * voices {
            // Two saws a note, a little apart.
            let apart = if v % 2 == 0 { 0.04 } else { -0.04 };
            let step = key_to_hz(self.p[1].round() + chord[v / 2] + apart) / self.rate;
            let phase = &mut self.phase[v];
            for o in out.iter_mut() {
                *phase += step;
                if *phase >= 1.0 {
                    *phase -= 1.0;
                }
                *o += (2.0 * *phase - 1.0 - poly_blep(*phase, step)) * 0.35;
            }
        }
    }
}

impl Effect for Vocoder {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &VOCODER_PARAMS, i, v) && matches!(i, 3 | 4 | 8) {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let mut carrier = [0.0; MOST];
        self.carrier(&b, &mut carrier[..n]);
        let (attack, release) = (coef(self.p[5], self.rate), coef(self.p[6], self.rate));
        let (hiss, wet) = (self.p[7], self.wet.to(self.p[9], n));
        // More bands each hold less of both sounds.
        let groups = self.groups();
        let out = self.out.to(db_to_gain(self.p[10]) * 17.0 * (groups as f32).sqrt(), n);
        for i in 0..n {
            let voice = 0.5 * (b.left[i] + b.right[i]);
            let (mut l, mut r) = (0.0, 0.0);
            for g in 0..groups {
                let (x, y) = (self.voice[g].run(voice), self.other[g].run(carrier[i]));
                let env = &mut self.env[g];
                let (mut sl, mut sr) = ([0.0; 8], [0.0; 8]);
                for k in 0..8 {
                    env[k] = follow(env[k], x[k].abs(), attack, release);
                    let v = y[k] * env[k];
                    sl[k] = v * self.pan[g][0][k];
                    sr[k] = v * self.pan[g][1][k];
                }
                l += sl.iter().sum::<f32>();
                r += sr.iter().sum::<f32>();
            }
            // The S and T of the voice itself, which no chord can say.
            let s = self.hiss.run(0, voice) * hiss;
            b.left[i] = mix(b.left[i], l * out.at(i) + s, wet.at(i));
            b.right[i] = mix(b.right[i], r * out.at(i) + s, wet.at(i));
        }
    }

    fn reset(&mut self) {
        for b in self.voice.iter_mut().chain(&mut self.other) {
            b.s = [[0.0; 8]; 4];
        }
        self.env = [[0.0; 8]; GROUPS];
        self.hiss.reset();
    }

    fn tail(&self) -> usize {
        (self.p[6] * 0.01 * self.rate) as usize + 4800
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_carrier_speaks_only_where_the_voice_does() {
        // A voice at 1 kHz lets the carrier's highs near 1 kHz through and not those near 4 kHz.
        let key: Vec<f32> =
            sine(1000.0, 0.3, 24_000).iter().zip(sine(4000.0, 0.3, 24_000)).map(|(a, b)| a + b).collect();
        let mut fx = made(EffectKind::Vocoder, &[(7, 0.0), (8, 0.0)]);
        let (mut l, mut r) = (sine(1020.0, 0.3, 24_000), sine(1020.0, 0.3, 24_000));
        run(fx.as_mut(), &mut l, &mut r, Some((&key, &key)));
        let (near, far) = (level_at(&l[12_000..], 1000.0), level_at(&l[12_000..], 4000.0));
        assert!(near > 0.1 && far < near * 0.02, "{near} {far}");
        let mut quiet = vec![0.0; 24_000];
        let mut quiet2 = quiet.clone();
        run(fx.as_mut(), &mut quiet, &mut quiet2, Some((&key, &key)));
        assert!(peak(&quiet[20_000..]) < 1e-3, "no voice, no sound");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn its_own_chord_is_as_loud_as_the_voice_with_any_number_of_bands() {
        let mut noise = Noise::default();
        let voice: Vec<f32> = (0..48_000).map(|_| noise.white() * 0.25).collect();
        let power = |x: &[f32]| 10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).log10();
        for (bands, count) in BANDS_OF.iter().enumerate() {
            for plays in [1.0, 2.0] {
                let mut fx = made(EffectKind::Vocoder, &[(0, plays), (2, 3.0), (3, bands as f32), (7, 0.0)]);
                let out = through(fx.as_mut(), &voice).0;
                let gap = power(&out[24_000..]) - power(&voice);
                assert!(gap.abs() < 6.0, "{} bands of {}: {gap} dB", count, CARRIERS[plays as usize]);
            }
        }
    }
}
