//! A polyphonic synth with three engines: band-limited analog shapes, morphing wavetables, two-operator FM.
//! Every voice runs a resonant filter with its own envelope. With glide on it plays one voice at a time,
//! a note pressed while another is held sliding to its pitch.

use std::f32::consts::TAU;

use super::knobs::Shown;
use super::wavetable::Table;
use super::{Instrument, VOICES, pick_voice};
use crate::dsp::{Adsr, Svf, coef, db_to_gain, fast_sin, key_to_hz, poly_blep, wrapped};
use crate::param::{Desc, desc};

pub const SYNTH_PARAMS: [Desc; 17] = [
    desc("Engine", 0.0, 2.0, 0.0),
    desc("Wave", 0.0, 3.0, 0.0),
    desc("Detune", 0.0, 50.0, 0.0),
    desc("Table", 0.0, 1.0, 0.5),
    desc("FM ratio", 0.25, 16.0, 2.0),
    desc("FM depth", 0.0, 10.0, 2.0),
    desc("FM decay", 1.0, 5000.0, 400.0),
    desc("Cutoff", 20.0, 20_000.0, 4000.0),
    desc("Resonance", 0.0, 1.0, 0.2),
    desc("Filter env", 0.0, 8.0, 2.0),
    desc("Attack", 0.0, 5000.0, 3.0),
    desc("Decay", 1.0, 5000.0, 300.0),
    desc("Sustain", 0.0, 1.0, 0.7),
    desc("Release", 1.0, 10_000.0, 250.0),
    desc("Filter decay", 1.0, 5000.0, 250.0),
    desc("Volume", -60.0, 6.0, -6.0),
    desc("Glide", 0.0, 2000.0, 0.0),
];
pub(super) const GLIDE: usize = 16;

/// How the knobs read.
pub(super) const SHOWN: [Shown; 17] = [
    Shown::Choice(&["Analog", "Wavetable", "FM"]),
    Shown::Choice(&["Saw", "Square", "Triangle", "Sine"]),
    Shown::Cents,
    Shown::Percent,
    Shown::Times,
    Shown::Plain,
    Shown::Milliseconds,
    Shown::Hz,
    Shown::Percent,
    Shown::Octaves,
    Shown::Milliseconds,
    Shown::Milliseconds,
    Shown::Percent,
    Shown::Milliseconds,
    Shown::Milliseconds,
    Shown::Decibels,
    Shown::Milliseconds,
];

/// The triangle's frame in [`Table::basic`].
const TRIANGLE: usize = 1;

/// A cycle's value at `phase` 0 to 1.
#[inline]
fn read(cycle: &[f32], phase: f32) -> f32 {
    let len = cycle.len() - 1;
    let p = phase * len as f32;
    let i = (p as usize).min(len - 1);
    cycle[i] + (cycle[i + 1] - cycle[i]) * (p - i as f32)
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Voice {
    pub(super) key: u8,
    /// The key sounding, sliding towards `key` with glide on.
    pitch: f32,
    velocity: f32,
    /// Per-note expression: bend in semitones, pressure and slide 0 to 1.
    pub(super) bend: f32,
    pub(super) pressure: f32,
    slide: f32,
    /// Joined on to the note before and not heard since: its own bend is glided to from the pitch heard.
    joined: bool,
    /// -1 left to 1 right, and where it is on its way there.
    pan: f32,
    place: Option<f32>,
    started: u64,
    phase: [f32; 2],
    mod_phase: f32,
    mod_env: f32,
    pub(super) amp: Adsr,
    filt_env: Adsr,
    filter: Svf,
}

#[derive(Debug)]
pub struct Synth {
    rate: f32,
    p: [f32; 17],
    pub(super) voices: [Voice; VOICES],
    count: u64,
    /// What the FM envelope falls by each frame.
    mod_fall: f32,
}

impl Synth {
    pub fn new(rate: f32) -> Self {
        // Made here, not on the first note.
        Table::basic();
        let p = SYNTH_PARAMS.map(|d| d.default);
        let mut s = Self { rate, p, voices: [Voice::default(); VOICES], count: 0, mod_fall: coef(p[6], rate) };
        s.envelopes();
        s
    }

    fn envelopes(&mut self) {
        let p = self.p;
        for v in &mut self.voices {
            v.amp.set(p[10], p[11], p[12], p[13], self.rate);
            v.filt_env.set(1.0, p[14], 0.0, p[13], self.rate);
        }
    }

    /// The next sample at `hz` of the engine and wave picked, `level` being the wavetable level for it and `spread`
    /// the second oscillator's pitch beside the first.
    #[inline]
    fn oscillator(&self, v: &mut Voice, hz: f32, level: usize, (engine, wave, spread): (u32, u32, f32)) -> f32 {
        let p = &self.p;
        let dt = hz / self.rate;
        match engine {
            1 => {
                // Sine, triangle, saw and square, one easing into the next.
                let (t, place) = (Table::basic(), p[3] * 3.0);
                let a = (place as usize).min(t.frames() - 2);
                let (one, two) = (read(t.cycle(a, level), v.phase[0]), read(t.cycle(a + 1, level), v.phase[0]));
                let x = one + (two - one) * (place - a as f32);
                v.phase[0] = wrapped(v.phase[0] + dt);
                x
            }
            2 => {
                let m = fast_sin(v.mod_phase) * p[5] * v.mod_env;
                // A modulator far above its note may pass several turns at once.
                let ahead = v.mod_phase + dt * p[4];
                v.mod_phase = ahead - (ahead as i32) as f32;
                v.mod_env *= self.mod_fall;
                let x = fast_sin(v.phase[0] + m * (1.0 / TAU));
                v.phase[0] = wrapped(v.phase[0] + dt);
                x
            }
            _ => {
                let mut sum = 0.0;
                let osc = if p[2] > 0.0 { 2 } else { 1 };
                for (o, ph) in v.phase.iter_mut().take(osc).enumerate() {
                    let d = if o == 0 { dt } else { dt * spread };
                    let t = *ph;
                    sum += match wave {
                        1 => {
                            let sq = if t < 0.5 { 1.0 } else { -1.0 };
                            sq + poly_blep(t, d) - poly_blep(wrapped(t + 0.5), d)
                        }
                        2 => read(Table::basic().cycle(TRIANGLE, level), t),
                        3 => fast_sin(t),
                        _ => 2.0 * t - 1.0 - poly_blep(t, d),
                    };
                    *ph = wrapped(t + d);
                }
                sum / osc as f32
            }
        }
    }
}

impl Instrument for Synth {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.count += 1;
        if self.p[GLIDE] > 0.0
            && let Some(v) = self.voices.iter_mut().find(|v| !v.amp.is_idle() && !v.amp.is_released())
        {
            // On from the pitch heard, with nothing else of the note before.
            v.pitch += v.bend;
            (v.key, v.velocity, v.started) = (key, velocity, self.count);
            (v.bend, v.pressure, v.slide, v.pan, v.joined) = (0.0, 0.0, 0.0, 0.0, true);
            return;
        }
        let i = pick_voice(self.voices.iter().map(|v| (v.amp.is_idle(), v.started)));
        let v = &mut self.voices[i];
        *v = Voice {
            key,
            pitch: f32::from(key),
            velocity,
            bend: 0.0,
            pressure: 0.0,
            slide: 0.0,
            pan: 0.0,
            place: None,
            joined: false,
            started: self.count,
            mod_env: 1.0,
            filter: v.filter,
            ..*v
        };
        v.amp.gate(true);
        v.filt_env.gate(true);
    }

    fn hurry(&mut self, key: u8, by: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && !v.amp.is_released()) {
            v.amp.hurry(by);
            v.filt_env.hurry(by);
        }
    }

    fn note_off(&mut self, key: u8) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && !v.amp.is_released()) {
            v.amp.gate(false);
            v.filt_env.gate(false);
        }
    }

    fn all_off(&mut self) {
        for v in &mut self.voices {
            v.amp.gate(false);
            v.filt_env.gate(false);
        }
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && !v.amp.is_released()) {
            if v.joined {
                v.pitch -= bend - v.bend;
            }
            (v.bend, v.pressure, v.slide) = (bend, pressure.clamp(0.0, 1.0), slide.clamp(0.0, 1.0));
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && !v.amp.is_released()) {
            v.pan = pan.clamp(-1.0, 1.0);
        }
    }

    fn idle(&self) -> bool {
        self.voices.iter().all(|v| v.amp.is_idle())
    }

    fn voices(&self) -> usize {
        self.voices.iter().filter(|v| !v.amp.is_idle()).count()
    }

    fn set(&mut self, index: usize, value: f32) {
        if let Some(d) = SYNTH_PARAMS.get(index) {
            self.p[index] = value.clamp(d.min, d.max);
            if index == 6 {
                self.mod_fall = coef(self.p[6], self.rate);
            }
            if (10..=14).contains(&index) {
                self.envelopes();
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let gain = db_to_gain(self.p[15]);
        let (cut, res, depth) = (self.p[7], self.p[8], self.p[9]);
        let glide = coef(self.p[GLIDE].max(1.0), self.rate / 16.0);
        let picked = (self.p[0].round() as u32, self.p[1].round() as u32, (self.p[2] / 1200.0).exp2());
        let ease = coef(2.0, self.rate);
        let mut voices = self.voices;
        for v in voices.iter_mut().filter(|v| !v.amp.is_idle()) {
            let mut hz = key_to_hz(v.pitch + v.bend);
            let fits = |hz: f32| Table::level(0.5 * self.rate / hz);
            let mut harmonics = fits(hz);
            let level = v.velocity + v.pressure * (1.0 - v.velocity);
            v.joined = false;
            let mut place = v.place.unwrap_or(v.pan);
            for (n, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                let fe = v.filt_env.tick();
                if n % 16 == 0 {
                    v.filter.set((cut * (fe * depth + v.slide * 3.0).exp2()).min(20_000.0), res, self.rate);
                    let to = f32::from(v.key);
                    if v.pitch != to {
                        v.pitch = to + (v.pitch - to) * glide;
                        if (v.pitch - to).abs() < 1e-3 {
                            v.pitch = to;
                        }
                        hz = key_to_hz(v.pitch + v.bend);
                        harmonics = fits(hz);
                    }
                }
                let x = self.oscillator(v, hz, harmonics, picked);
                let y = v.filter.run(0, x).low * v.amp.tick() * level * gain;
                *l += y * (1.0 - place).min(1.0);
                *r += y * (1.0 + place).min(1.0);
                place = v.pan + (place - v.pan) * ease;
            }
            v.place = Some(place);
        }
        self.voices = voices;
    }
}
