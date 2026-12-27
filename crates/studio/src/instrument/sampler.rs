//! Plays a sample pitched across the keys, or its slices one per key from 36 (C1) up.

use std::sync::Arc;

use super::{Instrument, VOICES, pick_voice};
use crate::dsp::{Adsr, db_to_gain};
use crate::param::{Desc, desc};
use crate::sample::Sample;

pub const SAMPLER_PARAMS: [Desc; 9] = [
    desc("Mode", 0.0, 1.0, 0.0),
    desc("Root key", 0.0, 127.0, 60.0),
    desc("Attack", 0.0, 2000.0, 1.0),
    desc("Release", 1.0, 5000.0, 30.0),
    desc("Volume", -60.0, 6.0, 0.0),
    desc("Start", 0.0, 1.0, 0.0),
    desc("End", 0.0, 1.0, 1.0),
    desc("Loop", 0.0, 1.0, 0.0),
    desc("Tune", -24.0, 24.0, 0.0),
];

/// The first key of the slices.
pub const FIRST_SLICE_KEY: u8 = 36;

#[derive(Clone, Copy, Debug, Default)]
struct Voice {
    key: u8,
    velocity: f32,
    started: u64,
    pos: f64,
    step: f64,
    from: usize,
    to: usize,
    env: Adsr,
}

#[derive(Debug)]
pub struct Sampler {
    rate: f32,
    p: [f32; 9],
    sample: Option<Arc<Sample>>,
    slices: Vec<(usize, usize)>,
    voices: [Voice; VOICES],
    count: u64,
}

impl Sampler {
    pub fn new(sample: Option<Arc<Sample>>, slices: Vec<(usize, usize)>, rate: f32) -> Self {
        let mut s = Self {
            rate,
            p: SAMPLER_PARAMS.map(|d| d.default),
            sample,
            slices,
            voices: [Voice::default(); VOICES],
            count: 0,
        };
        s.envelopes();
        s
    }

    fn envelopes(&mut self) {
        for v in &mut self.voices {
            v.env.set(self.p[2], 1.0, 1.0, self.p[3], self.rate);
        }
    }
}

impl Instrument for Sampler {
    fn note_on(&mut self, key: u8, velocity: f32) {
        let Some(s) = &self.sample else { return };
        let n = s.len();
        let base = f64::from(s.rate / self.rate) * f64::from(self.p[8] / 12.0).exp2();
        let (from, to, step) = if self.p[0] >= 0.5 {
            let Some(&(a, b)) = self.slices.get(usize::from(key.wrapping_sub(FIRST_SLICE_KEY))) else { return };
            (a.min(n), b.min(n), base)
        } else {
            let (a, b) = ((self.p[5] * n as f32) as usize, (self.p[6] * n as f32) as usize);
            (a.min(b), b.max(a).min(n), base * f64::from((f32::from(key) - self.p[1]) / 12.0).exp2())
        };
        if to <= from {
            return;
        }
        self.count += 1;
        let i = pick_voice(self.voices.iter().map(|v| (v.env.is_idle(), v.started)));
        let v = &mut self.voices[i];
        *v = Voice { key, velocity, started: self.count, pos: from as f64, step, from, to, env: v.env };
        v.env.gate(true);
    }

    fn note_off(&mut self, key: u8) {
        for v in self.voices.iter_mut().filter(|v| v.key == key) {
            v.env.gate(false);
        }
    }

    fn all_off(&mut self) {
        for v in &mut self.voices {
            v.env.gate(false);
        }
    }

    fn set(&mut self, index: usize, value: f32) {
        if let Some(d) = SAMPLER_PARAMS.get(index) {
            self.p[index] = value.clamp(d.min, d.max);
            if index == 2 || index == 3 {
                self.envelopes();
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let Some(s) = &self.sample else { return };
        let gain = db_to_gain(self.p[4]);
        let looped = self.p[7] >= 0.5;
        for v in self.voices.iter_mut().filter(|v| !v.env.is_idle()) {
            for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                if v.pos >= v.to as f64 {
                    if !looped {
                        v.env.stop();
                        break;
                    }
                    v.pos -= (v.to - v.from) as f64;
                }
                let i = v.pos as usize;
                let f = (v.pos - i as f64) as f32;
                let j = (i + 1).min(v.to - 1);
                let g = v.env.tick() * v.velocity * gain;
                *l += (s.left[i] + (s.left[j] - s.left[i]) * f) * g;
                *r += (s.right[i] + (s.right[j] - s.right[i]) * f) * g;
                v.pos += v.step;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_play_on_their_keys() {
        let rate = 48_000.0;
        let data: Vec<f32> = (0..4800).map(|i| if i < 2400 { 0.25 } else { 0.75 }).collect();
        let s = Arc::new(Sample::mono(rate, data));
        let mut sm = Sampler::new(Some(s.clone()), s.even_slices(2), rate);
        sm.set(0, 1.0);
        sm.set(2, 0.0);
        sm.note_on(FIRST_SLICE_KEY + 1, 1.0);
        let (mut l, mut r) = (vec![0.0; 3000], vec![0.0; 3000]);
        sm.render(&mut l, &mut r);
        assert!((l[100] - 0.75).abs() < 0.02, "{}", l[100]);
        // The slice ends after 2400 frames.
        assert_eq!(l[2500], 0.0);
    }

    #[test]
    fn an_octave_up_plays_twice_as_fast() {
        let rate = 48_000.0;
        let s = Arc::new(Sample::mono(rate, (0..4800).map(|i| i as f32 / 4800.0).collect()));
        let mut sm = Sampler::new(Some(s), Vec::new(), rate);
        sm.set(2, 0.0);
        sm.note_on(72, 1.0);
        let (mut l, mut r) = (vec![0.0; 2000], vec![0.0; 2000]);
        sm.render(&mut l, &mut r);
        assert!((l[1000] - 2000.0 / 4800.0).abs() < 0.01, "{}", l[1000]);
    }
}
