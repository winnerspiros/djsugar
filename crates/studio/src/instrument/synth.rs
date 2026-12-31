//! A polyphonic synth with three engines: band-limited analog shapes, morphing wavetables, two-operator FM.
//! Every voice runs a resonant filter with its own envelope. With glide on it plays one voice at a time,
//! a note pressed while another is held sliding to its pitch.

use std::f32::consts::TAU;
use std::sync::OnceLock;

use super::{Instrument, VOICES, pick_voice};
use crate::dsp::{Adsr, Svf, coef, db_to_gain, key_to_hz, poly_blep};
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
const GLIDE: usize = 16;

const TABLE: usize = 2048;
const LEVELS: usize = 11;
const SHAPES: usize = 4;

/// Sine, triangle, saw and square, each at [`LEVELS`] harmonic limits (1024, 512, .. 1).
struct Tables(Vec<f32>);

impl Tables {
    fn get() -> &'static Tables {
        static T: OnceLock<Tables> = OnceLock::new();
        T.get_or_init(|| {
            let sin: Vec<f32> = (0..TABLE).map(|i| (TAU * i as f32 / TABLE as f32).sin()).collect();
            let mut out = vec![0.0; SHAPES * LEVELS * (TABLE + 1)];
            for shape in 0..SHAPES {
                for level in 0..LEVELS {
                    let top = (TABLE / 2) >> level;
                    let t = &mut out[(shape * LEVELS + level) * (TABLE + 1)..][..TABLE + 1];
                    for n in 1..top.max(2) {
                        let a = match shape {
                            0 => f32::from(n == 1),
                            1 if n % 2 == 1 => {
                                (if n % 4 == 1 { 1.0 } else { -1.0 }) * 8.0
                                    / (std::f32::consts::PI * std::f32::consts::PI * (n * n) as f32)
                            }
                            2 => 2.0 / (std::f32::consts::PI * n as f32),
                            3 if n % 2 == 1 => 4.0 / (std::f32::consts::PI * n as f32),
                            _ => 0.0,
                        };
                        if a != 0.0 {
                            for (i, v) in t[..TABLE].iter_mut().enumerate() {
                                *v += a * sin[(n * i) % TABLE];
                            }
                        }
                    }
                    t[TABLE] = t[0];
                }
            }
            Tables(out)
        })
    }

    /// `shape` (0..3, fractional morphs) at `phase` 0..1 for a tone of `harmonics` below the top.
    #[inline]
    fn read(&self, shape: f32, phase: f32, harmonics: f32) -> f32 {
        let level = (((TABLE / 2) as f32 / harmonics.max(1.0)).log2().ceil().max(0.0) as usize).min(LEVELS - 1);
        let s = shape.clamp(0.0, (SHAPES - 1) as f32);
        let a = (s as usize).min(SHAPES - 2);
        let f = s - a as f32;
        let p = phase * TABLE as f32;
        let i = p as usize % TABLE;
        let fr = p - p.floor();
        let at = |sh: usize| {
            let t = &self.0[(sh * LEVELS + level) * (TABLE + 1)..];
            t[i] + (t[i + 1] - t[i]) * fr
        };
        at(a) + (at(a + 1) - at(a)) * f
    }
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
    /// -1 left to 1 right.
    pan: f32,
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
    tables: &'static Tables,
}

impl std::fmt::Debug for Tables {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("wavetables")
    }
}

impl Synth {
    pub fn new(rate: f32) -> Self {
        let tables = Tables::get();
        let mut s =
            Self { rate, p: SYNTH_PARAMS.map(|d| d.default), voices: [Voice::default(); VOICES], count: 0, tables };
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

    fn oscillator(&self, v: &mut Voice, hz: f32) -> f32 {
        let p = &self.p;
        let dt = hz / self.rate;
        let harmonics = 0.5 / dt.max(1e-6);
        match p[0].round() as u32 {
            1 => {
                let x = self.tables.read(p[3] * 3.0, v.phase[0], harmonics);
                v.phase[0] = (v.phase[0] + dt).fract();
                x
            }
            2 => {
                let m = (TAU * v.mod_phase).sin() * p[5] * v.mod_env;
                v.mod_phase = (v.mod_phase + dt * p[4]).fract();
                v.mod_env *= coef(p[6], self.rate);
                let x = (TAU * v.phase[0] + m).sin();
                v.phase[0] = (v.phase[0] + dt).fract();
                x
            }
            _ => {
                let mut sum = 0.0;
                let spread = (p[2] / 1200.0).exp2();
                let osc = if p[2] > 0.0 { 2 } else { 1 };
                for (o, ph) in v.phase.iter_mut().take(osc).enumerate() {
                    let d = if o == 0 { dt } else { dt * spread };
                    let t = *ph;
                    sum += match p[1].round() as u32 {
                        1 => {
                            let sq = if t < 0.5 { 1.0 } else { -1.0 };
                            sq + poly_blep(t, d) - poly_blep((t + 0.5).fract(), d)
                        }
                        2 => self.tables.read(1.0, t, 0.5 / d),
                        3 => (TAU * t).sin(),
                        _ => 2.0 * t - 1.0 - poly_blep(t, d),
                    };
                    *ph = (t + d).fract();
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
            (v.key, v.velocity, v.started) = (key, velocity, self.count);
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
            started: self.count,
            mod_env: 1.0,
            filter: v.filter,
            ..*v
        };
        v.amp.gate(true);
        v.filt_env.gate(true);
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

    fn set(&mut self, index: usize, value: f32) {
        if let Some(d) = SYNTH_PARAMS.get(index) {
            self.p[index] = value.clamp(d.min, d.max);
            if (10..=14).contains(&index) {
                self.envelopes();
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let gain = db_to_gain(self.p[15]);
        let (cut, res, depth) = (self.p[7], self.p[8], self.p[9]);
        let glide = coef(self.p[GLIDE].max(1.0), self.rate / 16.0);
        let mut voices = self.voices;
        for v in voices.iter_mut().filter(|v| !v.amp.is_idle()) {
            let mut hz = key_to_hz(v.pitch + v.bend);
            let level = v.velocity + v.pressure * (1.0 - v.velocity);
            let (pl, pr) = ((1.0 - v.pan).min(1.0), (1.0 + v.pan).min(1.0));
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
                    }
                }
                let x = self.oscillator(v, hz);
                let y = v.filter.run(0, x).low * v.amp.tick() * level * gain;
                *l += y * pl;
                *r += y * pr;
            }
        }
        self.voices = voices;
    }
}
