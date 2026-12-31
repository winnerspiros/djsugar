//! Insert effects: EQ, compressor, limiter, reverb, delay, distortion, filter, sidechain ducker, chorus, phaser,
//! flanger, gate, soft clipper, stereo width and transient shaper.
//! Each sizes its memory when built and then runs without allocating.

use std::f32::consts::TAU;

use serde::{Deserialize, Serialize};

use crate::dsp::{Biquad, DelayLine, Shape, Svf, coef, db_to_gain, gain_to_db};
use crate::param::{Desc, desc};

/// Where the music is, for effects that follow the beat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transport {
    pub bpm: f64,
    pub beat: f64,
    pub playing: bool,
}

/// One block: the strip's audio in place, and the sidechain's when the insert has one.
#[derive(Debug)]
pub struct Block<'a> {
    pub left: &'a mut [f32],
    pub right: &'a mut [f32],
    pub key: Option<(&'a [f32], &'a [f32])>,
    pub transport: Transport,
}

pub trait Effect: Send + std::fmt::Debug {
    fn set(&mut self, index: usize, value: f32);
    fn process(&mut self, block: Block<'_>);
    fn reset(&mut self) {}
    /// Frames the sound comes out late by; fixed while it runs. Every other path is delayed to match.
    fn latency(&self) -> usize {
        0
    }
    /// Frames it may go on sounding, or be silent before an echo, after its input stops: not run after that.
    fn tail(&self) -> usize {
        48_000
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EffectKind {
    Eq,
    Compressor,
    Limiter,
    Reverb,
    Delay,
    Distortion,
    Filter,
    Duck,
    Chorus,
    Phaser,
    Flanger,
    Gate,
    Clipper,
    Width,
    Transient,
    /// An outside plugin (desktop only; elsewhere it passes the sound through).
    Plugin(PluginRef),
}

/// Which plugin, and the state it last saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRef {
    pub format: PluginFormat,
    pub file: std::path::PathBuf,
    pub id: String,
    #[serde(default)]
    pub state: Option<Vec<u8>>,
    /// The plugin's own parameter ids shown as this insert's knobs, in order.
    #[serde(default)]
    pub knobs: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginFormat {
    Clap,
    Vst3,
    AudioUnit,
}

/// An insert as the project keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectSpec {
    pub kind: EffectKind,
    #[serde(default)]
    pub params: Vec<f32>,
    #[serde(default)]
    pub bypass: bool,
    /// The track whose sound keys the compressor or ducker.
    #[serde(default)]
    pub sidechain: Option<u16>,
}

const PLUGIN_KNOB: Desc = desc("Knob", 0.0, 1.0, 0.5);
const PLUGIN_KNOBS: [Desc; 16] = [PLUGIN_KNOB; 16];

impl EffectSpec {
    pub fn new(kind: EffectKind) -> Self {
        Self { kind, params: Vec::new(), bypass: false, sidechain: None }
    }

    pub fn descs(&self) -> &'static [Desc] {
        match &self.kind {
            EffectKind::Eq => &EQ_PARAMS,
            EffectKind::Compressor => &COMP_PARAMS,
            EffectKind::Limiter => &LIMIT_PARAMS,
            EffectKind::Reverb => &REVERB_PARAMS,
            EffectKind::Delay => &DELAY_PARAMS,
            EffectKind::Distortion => &DRIVE_PARAMS,
            EffectKind::Filter => &FILTER_PARAMS,
            EffectKind::Duck => &DUCK_PARAMS,
            EffectKind::Chorus => &CHORUS_PARAMS,
            EffectKind::Phaser => &PHASER_PARAMS,
            EffectKind::Flanger => &FLANGER_PARAMS,
            EffectKind::Gate => &GATE_PARAMS,
            EffectKind::Clipper => &CLIP_PARAMS,
            EffectKind::Width => &WIDTH_PARAMS,
            EffectKind::Transient => &TRANSIENT_PARAMS,
            EffectKind::Plugin(p) => &PLUGIN_KNOBS[..p.knobs.len().min(16)],
        }
    }

    pub fn value(&self, i: usize) -> f32 {
        self.params.get(i).copied().unwrap_or_else(|| self.descs().get(i).map_or(0.0, |d| d.default))
    }

    /// The running effect; `None` for a plugin, which [`crate::mixer`] starts itself.
    pub fn build(&self, rate: f32) -> Option<Box<dyn Effect>> {
        let mut fx: Box<dyn Effect> = match self.kind {
            EffectKind::Eq => Box::new(Eq::new(rate)),
            EffectKind::Compressor => Box::new(Compressor::new(rate)),
            EffectKind::Limiter => Box::new(Limiter::new(rate)),
            EffectKind::Reverb => Box::new(Reverb::new(rate)),
            EffectKind::Delay => Box::new(Delay::new(rate)),
            EffectKind::Distortion => Box::new(Distortion::new(rate)),
            EffectKind::Filter => Box::new(Filter::new(rate)),
            EffectKind::Duck => Box::new(Duck::new(rate)),
            EffectKind::Chorus => Box::new(Chorus::new(rate)),
            EffectKind::Phaser => Box::new(Phaser::new(rate)),
            EffectKind::Flanger => Box::new(Flanger::new(rate)),
            EffectKind::Gate => Box::new(Gate::new(rate)),
            EffectKind::Clipper => Box::new(Clipper::new()),
            EffectKind::Width => Box::new(Width::new(rate)),
            EffectKind::Transient => Box::new(Transient::new(rate)),
            EffectKind::Plugin(_) => return None,
        };
        for i in 0..self.descs().len() {
            fx.set(i, self.value(i));
        }
        Some(fx)
    }
}

fn store(p: &mut [f32], descs: &[Desc], i: usize, v: f32) -> bool {
    let Some(d) = descs.get(i) else { return false };
    p[i] = v.clamp(d.min, d.max);
    true
}

pub const EQ_PARAMS: [Desc; 11] = [
    desc("Low cut", 10.0, 1000.0, 10.0),
    desc("Low freq", 20.0, 1000.0, 100.0),
    desc("Low gain", -24.0, 24.0, 0.0),
    desc("Mid 1 freq", 40.0, 16_000.0, 500.0),
    desc("Mid 1 gain", -24.0, 24.0, 0.0),
    desc("Mid 1 Q", 0.1, 10.0, 1.0),
    desc("Mid 2 freq", 40.0, 16_000.0, 3000.0),
    desc("Mid 2 gain", -24.0, 24.0, 0.0),
    desc("Mid 2 Q", 0.1, 10.0, 1.0),
    desc("High freq", 1000.0, 20_000.0, 8000.0),
    desc("High gain", -24.0, 24.0, 0.0),
];

/// A low cut, two shelves and two bells.
#[derive(Debug)]
pub struct Eq {
    rate: f32,
    p: [f32; 11],
    bands: [Biquad; 5],
}

impl Eq {
    pub fn new(rate: f32) -> Self {
        let mut e = Self { rate, p: EQ_PARAMS.map(|d| d.default), bands: [Biquad::default(); 5] };
        e.tune();
        e
    }

    fn tune(&mut self) {
        let (p, r) = (self.p, self.rate);
        self.bands[0].set(Shape::HighPass, p[0], 0.707, 0.0, r);
        self.bands[1].set(Shape::LowShelf, p[1], 0.707, p[2], r);
        self.bands[2].set(Shape::Peak, p[3], p[5], p[4], r);
        self.bands[3].set(Shape::Peak, p[6], p[8], p[7], r);
        self.bands[4].set(Shape::HighShelf, p[9], 0.707, p[10], r);
    }
}

/// The gain in dB the EQ with knobs `p` (of [`EQ_PARAMS`]) gives at each of `freqs`, as it will sound.
pub fn eq_curve(p: &[f32], freqs: &[f32], out: &mut [f32]) {
    const RATE: f32 = 48_000.0;
    let mut e = Eq::new(RATE);
    for (i, &v) in p.iter().enumerate() {
        store(&mut e.p, &EQ_PARAMS, i, v);
    }
    e.tune();
    for (o, &f) in out.iter_mut().zip(freqs) {
        *o = e.bands.iter().map(|b| b.response(f, RATE)).sum();
    }
}

impl Effect for Eq {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &EQ_PARAMS, i, v) {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            for f in &mut self.bands {
                *l = f.run(0, *l);
                *r = f.run(1, *r);
            }
        }
    }

    fn reset(&mut self) {
        self.bands.iter_mut().for_each(Biquad::reset);
    }
}

pub const COMP_PARAMS: [Desc; 7] = [
    desc("Threshold", -60.0, 0.0, -18.0),
    desc("Ratio", 1.0, 20.0, 4.0),
    desc("Attack", 0.05, 200.0, 10.0),
    desc("Release", 5.0, 2000.0, 120.0),
    desc("Makeup", 0.0, 24.0, 0.0),
    desc("Knee", 0.0, 24.0, 6.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// The gain a compressor curve gives a level (both dB), with a soft knee.
fn curve(level: f32, threshold: f32, ratio: f32, knee: f32) -> f32 {
    let over = level - threshold;
    if 2.0 * over < -knee {
        0.0
    } else if 2.0 * over.abs() <= knee && knee > 0.0 {
        (1.0 / ratio - 1.0) * (over + knee / 2.0).powi(2) / (2.0 * knee)
    } else {
        over * (1.0 / ratio - 1.0)
    }
}

/// The level in dB out of the compressor with knobs `p` (of [`COMP_PARAMS`]) for a steady level in.
pub fn comp_out(p: &[f32], level: f32) -> f32 {
    let at = |i: usize| p.get(i).copied().unwrap_or(COMP_PARAMS[i].default);
    let (threshold, ratio, makeup, knee) = (at(0), at(1).max(1.0), at(4), at(5));
    level + curve(level, threshold, ratio, knee) + makeup
}

/// A feed-forward compressor; with a sidechain it listens to the key instead of its own input.
#[derive(Debug)]
pub struct Compressor {
    rate: f32,
    p: [f32; 7],
    env: f32,
}

impl Compressor {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: COMP_PARAMS.map(|d| d.default), env: 0.0 }
    }
}

impl Effect for Compressor {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &COMP_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [threshold, ratio, attack, release, makeup, knee, mix] = self.p;
        let (a, r) = (coef(attack, self.rate), coef(release, self.rate));
        let makeup = db_to_gain(makeup);
        for i in 0..b.left.len() {
            let (kl, kr) = b.key.map_or((b.left[i], b.right[i]), |(l, r)| (l[i], r[i]));
            let level = kl.abs().max(kr.abs());
            let k = if level > self.env { a } else { r };
            self.env = level + (self.env - level) * k;
            let g = db_to_gain(curve(gain_to_db(self.env), threshold, ratio, knee)) * makeup;
            let w = 1.0 - mix + mix * g;
            b.left[i] *= w;
            b.right[i] *= w;
        }
    }

    fn reset(&mut self) {
        self.env = 0.0;
    }
}

pub const LIMIT_PARAMS: [Desc; 3] =
    [desc("Ceiling", -24.0, 0.0, -0.3), desc("Release", 1.0, 1000.0, 80.0), desc("Gain", 0.0, 24.0, 0.0)];

/// A look-ahead brickwall limiter: gain falls over the look-ahead before a peak arrives, so nothing passes the ceiling.
#[derive(Debug)]
pub struct Limiter {
    rate: f32,
    p: [f32; 3],
    line: DelayLine,
    ahead: usize,
    gain: f32,
    step: f32,
    left: usize,
    floor: f32,
    hold: usize,
}

impl Limiter {
    pub fn new(rate: f32) -> Self {
        let ahead = (rate * 0.0015) as usize;
        Self {
            rate,
            p: LIMIT_PARAMS.map(|d| d.default),
            line: DelayLine::new(ahead + 2),
            ahead,
            gain: 1.0,
            step: 0.0,
            left: 0,
            floor: 1.0,
            hold: 0,
        }
    }
}

impl Effect for Limiter {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &LIMIT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let ceiling = db_to_gain(self.p[0]);
        let drive = db_to_gain(self.p[2]);
        let rel = coef(self.p[1], self.rate);
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (x, y) = (*l * drive, *r * drive);
            let peak = x.abs().max(y.abs());
            let need = if peak > ceiling { ceiling / peak } else { 1.0 };
            // Plan a ramp that reaches the new floor when this sample leaves the line.
            if need < self.floor.min(self.gain) {
                self.floor = need;
                self.left = self.ahead.max(1);
                self.step = (need - self.gain) / self.left as f32;
            }
            if need < 1.0 && need <= self.floor * 1.05 {
                self.hold = 2 * self.ahead;
            }
            if self.left > 0 {
                self.gain += self.step;
                self.left -= 1;
                if self.left == 0 {
                    self.gain = self.floor;
                }
            } else if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.gain = 1.0 + (self.gain - 1.0) * rel;
                self.floor = self.gain;
            }
            self.line.write(x, y);
            let g = self.gain.min(1.0);
            *l = (self.line.read(0, self.ahead as f32) * g).clamp(-ceiling, ceiling);
            *r = (self.line.read(1, self.ahead as f32) * g).clamp(-ceiling, ceiling);
        }
    }

    fn reset(&mut self) {
        self.line.clear();
        self.gain = 1.0;
        self.floor = 1.0;
        self.left = 0;
        self.hold = 0;
    }
}

pub const REVERB_PARAMS: [Desc; 5] = [
    desc("Size", 0.0, 1.0, 0.6),
    desc("Damping", 0.0, 1.0, 0.4),
    desc("Width", 0.0, 1.0, 1.0),
    desc("Mix", 0.0, 1.0, 0.25),
    desc("Pre-delay", 0.0, 200.0, 10.0),
];

const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;

#[derive(Debug)]
struct Comb {
    buf: Vec<f32>,
    at: usize,
    low: f32,
}

impl Comb {
    #[inline]
    fn run(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let y = self.buf[self.at];
        self.low = y * (1.0 - damp) + self.low * damp;
        self.buf[self.at] = x + self.low * feedback;
        self.at = (self.at + 1) % self.buf.len();
        y
    }
}

#[derive(Debug)]
struct Allpass {
    buf: Vec<f32>,
    at: usize,
}

impl Allpass {
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let b = self.buf[self.at];
        self.buf[self.at] = x + b * 0.5;
        self.at = (self.at + 1) % self.buf.len();
        b - x
    }
}

/// A room of parallel damped combs into series allpasses, one set per side.
#[derive(Debug)]
pub struct Reverb {
    rate: f32,
    p: [f32; 5],
    combs: [Vec<Comb>; 2],
    passes: [Vec<Allpass>; 2],
    pre: DelayLine,
}

impl Reverb {
    pub fn new(rate: f32) -> Self {
        let scale = rate / 44_100.0;
        let len = |n: usize, side: usize| ((n + side * SPREAD) as f32 * scale) as usize;
        let combs =
            [0, 1].map(|s| COMBS.iter().map(|&n| Comb { buf: vec![0.0; len(n, s)], at: 0, low: 0.0 }).collect());
        let passes = [0, 1].map(|s| ALLPASSES.iter().map(|&n| Allpass { buf: vec![0.0; len(n, s)], at: 0 }).collect());
        Self { rate, p: REVERB_PARAMS.map(|d| d.default), combs, passes, pre: DelayLine::new((rate * 0.21) as usize) }
    }
}

impl Effect for Reverb {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &REVERB_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [size, damp, width, mix, pre] = self.p;
        let feedback = 0.7 + 0.28 * size;
        let damp = damp * 0.4;
        let pre = pre * 0.001 * self.rate;
        let (w1, w2) = ((1.0 + width) * 0.5, (1.0 - width) * 0.5);
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            self.pre.write(*l, *r);
            let input = (self.pre.read(0, pre) + self.pre.read(1, pre)) * 0.015;
            let mut wet = [0.0f32; 2];
            for side in 0..2 {
                let mut s: f32 = self.combs[side].iter_mut().map(|c| c.run(input, feedback, damp)).sum();
                for a in &mut self.passes[side] {
                    s = a.run(s);
                }
                wet[side] = s;
            }
            *l = *l * (1.0 - mix) + (wet[0] * w1 + wet[1] * w2) * mix;
            *r = *r * (1.0 - mix) + (wet[1] * w1 + wet[0] * w2) * mix;
        }
    }

    fn reset(&mut self) {
        for c in self.combs.iter_mut().flatten() {
            c.buf.fill(0.0);
            c.low = 0.0;
        }
        for a in self.passes.iter_mut().flatten() {
            a.buf.fill(0.0);
        }
        self.pre.clear();
    }
}

pub const DELAY_PARAMS: [Desc; 6] = [
    desc("Time", 1.0, 2000.0, 375.0),
    desc("Beats", 0.0, 4.0, 0.75),
    desc("Feedback", 0.0, 0.95, 0.35),
    desc("Ping-pong", 0.0, 1.0, 0.0),
    desc("Tone", 200.0, 20_000.0, 6000.0),
    desc("Mix", 0.0, 1.0, 0.3),
];

/// An echo; with Beats above 0 its time follows the tempo, else Time (ms) sets it.
#[derive(Debug)]
pub struct Delay {
    rate: f32,
    p: [f32; 6],
    line: DelayLine,
    tone: Biquad,
}

impl Delay {
    pub fn new(rate: f32) -> Self {
        let mut d = Self {
            rate,
            p: DELAY_PARAMS.map(|d| d.default),
            line: DelayLine::new(rate as usize * 4),
            tone: Biquad::default(),
        };
        d.set(4, d.p[4]);
        d
    }

    fn frames(&self, t: &Transport) -> f32 {
        let f = if self.p[1] > 0.0 && t.bpm > 0.0 {
            (f64::from(self.p[1]) * 60.0 / t.bpm) as f32 * self.rate
        } else {
            self.p[0] * 0.001 * self.rate
        };
        f.clamp(1.0, self.rate * 4.0 - 4.0)
    }
}

impl Effect for Delay {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &DELAY_PARAMS, i, v) && i == 4 {
            self.tone.set(Shape::LowPass, self.p[4], 0.707, 0.0, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let d = self.frames(&b.transport) - 1.0;
        let [_, _, fb, ping, _, mix] = self.p;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (el, er) = (self.line.read(0, d), self.line.read(1, d));
            let (fl, fr) = (self.tone.run(0, el) * fb, self.tone.run(1, er) * fb);
            // Ping-pong crosses the feedback and feeds the input to one side.
            let (il, ir) = (*l * (1.0 - ping) + (*l + *r) * 0.5 * ping, *r * (1.0 - ping));
            let (nl, nr) = (il + fl * (1.0 - ping) + fr * ping, ir + fr * (1.0 - ping) + fl * ping);
            self.line.write(nl, nr);
            *l = *l * (1.0 - mix) + el * mix;
            *r = *r * (1.0 - mix) + er * mix;
        }
    }

    fn reset(&mut self) {
        self.line.clear();
        self.tone.reset();
    }
}

pub const DRIVE_PARAMS: [Desc; 5] = [
    desc("Drive", 0.0, 48.0, 12.0),
    desc("Shape", 0.0, 3.0, 0.0),
    desc("Tone", 200.0, 20_000.0, 8000.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 6.0, -6.0),
];

/// Soft clip, hard clip, wave folding or bit crushing, then a tone filter.
#[derive(Debug)]
pub struct Distortion {
    rate: f32,
    p: [f32; 5],
    tone: Biquad,
}

impl Distortion {
    pub fn new(rate: f32) -> Self {
        let mut d = Self { rate, p: DRIVE_PARAMS.map(|d| d.default), tone: Biquad::default() };
        d.set(2, d.p[2]);
        d
    }
}

impl Effect for Distortion {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &DRIVE_PARAMS, i, v) && i == 2 {
            self.tone.set(Shape::LowPass, self.p[2], 0.707, 0.0, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [drive, shape, _, mix, out] = self.p;
        let (k, out) = (db_to_gain(drive), db_to_gain(out));
        let steps = (12.0 - drive / 4.8).exp2();
        let shaper = |x: f32| match shape.round() as u32 {
            1 => (x * k).clamp(-1.0, 1.0),
            2 => (x * k * std::f32::consts::FRAC_PI_2).sin(),
            3 => (x * steps).round() / steps,
            _ => (x * k).tanh(),
        };
        for (ch, buf) in [b.left, b.right].into_iter().enumerate() {
            for v in buf.iter_mut() {
                let wet = self.tone.run(ch, shaper(*v));
                *v = (*v * (1.0 - mix) + wet * mix) * out;
            }
        }
    }

    fn reset(&mut self) {
        self.tone.reset();
    }
}

pub const FILTER_PARAMS: [Desc; 6] = [
    desc("Mode", 0.0, 2.0, 0.0),
    desc("Cutoff", 20.0, 20_000.0, 2000.0),
    desc("Resonance", 0.0, 1.0, 0.3),
    desc("LFO beats", 0.0, 16.0, 0.0),
    desc("LFO depth", 0.0, 6.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// A resonant low, high or band pass whose cutoff can sweep with the beat.
#[derive(Debug)]
pub struct Filter {
    rate: f32,
    p: [f32; 6],
    svf: Svf,
}

impl Filter {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: FILTER_PARAMS.map(|d| d.default), svf: Svf::default() }
    }
}

impl Effect for Filter {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &FILTER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [mode, cut, res, period, depth, mix] = self.p;
        let lfo = if period > 0.0 {
            (TAU * (b.transport.beat / f64::from(period)).fract() as f32).sin() * depth
        } else {
            0.0
        };
        self.svf.set((cut * lfo.exp2()).min(20_000.0), res, self.rate);
        for (ch, buf) in [b.left, b.right].into_iter().enumerate() {
            for v in buf.iter_mut() {
                let o = self.svf.run(ch, *v);
                let y = match mode.round() as u32 {
                    1 => o.high,
                    2 => o.band,
                    _ => o.low,
                };
                *v = *v * (1.0 - mix) + y * mix;
            }
        }
    }

    fn reset(&mut self) {
        self.svf.reset();
    }
}

pub const DUCK_PARAMS: [Desc; 4] = [
    desc("Depth", 0.0, 60.0, 12.0),
    desc("Attack", 0.1, 100.0, 2.0),
    desc("Release", 10.0, 1000.0, 180.0),
    desc("Threshold", -60.0, 0.0, -30.0),
];

/// Sidechain pumping: the key's hits push the level down by Depth; with no key it pumps on every beat.
#[derive(Debug)]
pub struct Duck {
    rate: f32,
    p: [f32; 4],
    env: f32,
}

impl Duck {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: DUCK_PARAMS.map(|d| d.default), env: 0.0 }
    }
}

impl Effect for Duck {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &DUCK_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [depth, attack, release, threshold] = self.p;
        let (a, r) = (coef(attack, self.rate), coef(release, self.rate));
        let floor = db_to_gain(threshold);
        let beat_frames = if b.transport.bpm > 0.0 { self.rate as f64 * 60.0 / b.transport.bpm } else { 0.0 };
        for i in 0..b.left.len() {
            let hit = match b.key {
                Some((l, rr)) => f32::from(l[i].abs().max(rr[i].abs()) > floor),
                None if b.transport.playing && beat_frames > 0.0 => {
                    let at = (b.transport.beat.fract() * beat_frames) as usize + i;
                    f32::from((at as f64 % beat_frames) < f64::from(attack) * 0.001 * f64::from(self.rate))
                }
                None => 0.0,
            };
            let k = if hit > self.env { a } else { r };
            self.env = hit + (self.env - hit) * k;
            let g = db_to_gain(-depth * self.env);
            b.left[i] *= g;
            b.right[i] *= g;
        }
    }

    fn reset(&mut self) {
        self.env = 0.0;
    }
}

pub const CHORUS_PARAMS: [Desc; 5] = [
    desc("Rate", 0.01, 10.0, 0.8),
    desc("Depth", 0.0, 10.0, 3.0),
    desc("Delay", 1.0, 30.0, 12.0),
    desc("Feedback", 0.0, 0.9, 0.1),
    desc("Mix", 0.0, 1.0, 0.5),
];

/// Two delays swept in opposite phase, one per side.
#[derive(Debug)]
pub struct Chorus {
    rate: f32,
    p: [f32; 5],
    line: DelayLine,
    phase: f32,
}

impl Chorus {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: CHORUS_PARAMS.map(|d| d.default), line: DelayLine::new((rate * 0.05) as usize), phase: 0.0 }
    }
}

impl Effect for Chorus {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &CHORUS_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, delay, fb, mix] = self.p;
        let ms = 0.001 * self.rate;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let s = (TAU * self.phase).sin();
            self.phase = (self.phase + hz / self.rate).fract();
            let (dl, dr) = ((delay + depth * s) * ms, (delay - depth * s) * ms);
            let (wl, wr) = (self.line.read(0, dl), self.line.read(1, dr));
            self.line.write(*l + wl * fb, *r + wr * fb);
            *l = *l * (1.0 - mix * 0.5) + wl * mix * 0.5;
            *r = *r * (1.0 - mix * 0.5) + wr * mix * 0.5;
        }
    }

    fn reset(&mut self) {
        self.line.clear();
    }
}

pub const PHASER_PARAMS: [Desc; 5] = [
    desc("Rate", 0.02, 8.0, 0.4),
    desc("Depth", 0.0, 1.0, 0.7),
    desc("Centre", 200.0, 4000.0, 900.0),
    desc("Feedback", 0.0, 0.9, 0.5),
    desc("Mix", 0.0, 1.0, 0.5),
];

/// Stages of first-order all-passes the phaser sweeps.
const PHASER_STAGES: usize = 6;

/// Six all-pass stages swept by a sine, one side a quarter turn behind the other.
#[derive(Debug)]
pub struct Phaser {
    rate: f32,
    p: [f32; 5],
    /// Each stage's last input and output, per side.
    stages: [[(f32, f32); PHASER_STAGES]; 2],
    last: [f32; 2],
    phase: f32,
}

impl Phaser {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: PHASER_PARAMS.map(|d| d.default),
            stages: [[(0.0, 0.0); PHASER_STAGES]; 2],
            last: [0.0; 2],
            phase: 0.0,
        }
    }

    fn side(&mut self, ch: usize, x: f32, a: f32, fb: f32) -> f32 {
        let mut y = x + self.last[ch] * fb;
        for (xi, yi) in &mut self.stages[ch] {
            let out = a * y + *xi - a * *yi;
            (*xi, *yi) = (y, out);
            y = out;
        }
        self.last[ch] = y;
        y
    }
}

impl Effect for Phaser {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &PHASER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, centre, fb, mix] = self.p;
        let rate = self.rate;
        // Each stage's coefficient for the sweep at phase `ph`, two octaves either side of the centre.
        let coef = |ph: f32| {
            let f = (centre * (depth * 2.0 * (TAU * ph).sin()).exp2()).min(rate * 0.45);
            let t = (std::f32::consts::PI * f / rate).tan();
            (t - 1.0) / (t + 1.0)
        };
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (al, ar) = (coef(self.phase), coef(self.phase + 0.25));
            self.phase = (self.phase + hz / rate).fract();
            let (wl, wr) = (self.side(0, *l, al, fb), self.side(1, *r, ar, fb));
            *l = *l * (1.0 - mix * 0.5) + wl * mix * 0.5;
            *r = *r * (1.0 - mix * 0.5) + wr * mix * 0.5;
        }
    }

    fn reset(&mut self) {
        self.stages = [[(0.0, 0.0); PHASER_STAGES]; 2];
        self.last = [0.0; 2];
    }
}

pub const FLANGER_PARAMS: [Desc; 5] = [
    desc("Rate", 0.02, 5.0, 0.25),
    desc("Depth", 0.0, 1.0, 0.8),
    desc("Delay", 0.1, 10.0, 1.0),
    desc("Feedback", -0.95, 0.95, 0.6),
    desc("Mix", 0.0, 1.0, 0.5),
];

/// A short delay swept from near nothing, its feedback ringing the comb.
#[derive(Debug)]
pub struct Flanger {
    rate: f32,
    p: [f32; 5],
    line: DelayLine,
    phase: f32,
}

impl Flanger {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: FLANGER_PARAMS.map(|d| d.default), line: DelayLine::new((rate * 0.025) as usize), phase: 0.0 }
    }
}

impl Effect for Flanger {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &FLANGER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, delay, fb, mix] = self.p;
        let ms = 0.001 * self.rate;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let s = 0.5 + 0.5 * (TAU * self.phase).sin();
            self.phase = (self.phase + hz / self.rate).fract();
            let d = (delay * (1.0 - depth) + delay * depth * s).max(0.05) * ms + 1.0;
            let (wl, wr) = (self.line.read(0, d), self.line.read(1, d));
            self.line.write(*l + wl * fb, *r + wr * fb);
            *l = *l * (1.0 - mix * 0.5) + wl * mix * 0.5;
            *r = *r * (1.0 - mix * 0.5) + wr * mix * 0.5;
        }
    }

    fn reset(&mut self) {
        self.line.clear();
    }
}

pub const GATE_PARAMS: [Desc; 5] = [
    desc("Threshold", -80.0, 0.0, -40.0),
    desc("Attack", 0.05, 50.0, 0.5),
    desc("Hold", 0.0, 500.0, 20.0),
    desc("Release", 5.0, 2000.0, 100.0),
    desc("Floor", -80.0, 0.0, -80.0),
];

/// Lets sound through only while it is over the threshold: opened at once, held, then closed slowly.
#[derive(Debug)]
pub struct Gate {
    rate: f32,
    p: [f32; 5],
    gain: f32,
    /// Samples left open after the level fell under.
    held: f32,
}

impl Gate {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: GATE_PARAMS.map(|d| d.default), gain: 0.0, held: 0.0 }
    }
}

impl Effect for Gate {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &GATE_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [threshold, attack, hold, release, floor] = self.p;
        let (open, a, r) = (db_to_gain(threshold), coef(attack, self.rate), coef(release, self.rate));
        let floor = db_to_gain(floor);
        for i in 0..b.left.len() {
            let (kl, kr) = b.key.map_or((b.left[i], b.right[i]), |(l, r)| (l[i], r[i]));
            if kl.abs().max(kr.abs()) >= open {
                self.held = hold * 0.001 * self.rate;
            } else {
                self.held -= 1.0;
            }
            let (to, k) = if self.held > 0.0 { (1.0, a) } else { (0.0, r) };
            self.gain = to + (self.gain - to) * k;
            let g = floor + (1.0 - floor) * self.gain;
            b.left[i] *= g;
            b.right[i] *= g;
        }
    }

    fn reset(&mut self) {
        (self.gain, self.held) = (0.0, 0.0);
    }
}

pub const CLIP_PARAMS: [Desc; 4] = [
    desc("Drive", 0.0, 24.0, 0.0),
    desc("Ceiling", -12.0, 0.0, -0.3),
    desc("Knee", 0.0, 1.0, 0.5),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// Rounds peaks into a ceiling: linear below the knee, a smooth curve above it, never over the ceiling.
#[derive(Debug)]
pub struct Clipper {
    p: [f32; 4],
}

impl Clipper {
    pub fn new() -> Self {
        Self { p: CLIP_PARAMS.map(|d| d.default) }
    }
}

impl Default for Clipper {
    fn default() -> Self {
        Self::new()
    }
}

/// `x` bent into +-1, straight up to `1 - knee`.
fn soft_clip(x: f32, knee: f32) -> f32 {
    let (a, k) = (x.abs(), knee.max(1e-3));
    let t = 1.0 - k;
    if a <= t { x } else { x.signum() * (t + k * ((a - t) / k).tanh()) }
}

impl Effect for Clipper {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &CLIP_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [drive, ceiling, knee, mix] = self.p;
        let (g, c) = (db_to_gain(drive), db_to_gain(ceiling));
        for x in b.left.iter_mut().chain(b.right.iter_mut()) {
            let y = c * soft_clip(*x * g / c, knee);
            *x = (*x * (1.0 - mix) + y * mix).clamp(-c, c);
        }
    }
}

pub const WIDTH_PARAMS: [Desc; 4] = [
    desc("Width", 0.0, 2.0, 1.0),
    desc("Bass mono", 20.0, 500.0, 20.0),
    desc("Balance", -1.0, 1.0, 0.0),
    desc("Gain", -24.0, 12.0, 0.0),
];

/// Mid/side width, with the lows kept mono under a crossover, then balance and gain.
#[derive(Debug)]
pub struct Width {
    rate: f32,
    p: [f32; 4],
    low: Biquad,
}

impl Width {
    pub fn new(rate: f32) -> Self {
        let mut w = Self { rate, p: WIDTH_PARAMS.map(|d| d.default), low: Biquad::default() };
        w.low.set(Shape::LowPass, w.p[1], 0.707, 0.0, rate);
        w
    }
}

impl Effect for Width {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &WIDTH_PARAMS, i, v) && i == 1 {
            self.low.set(Shape::LowPass, self.p[1], 0.707, 0.0, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [width, mono, balance, gain] = self.p;
        let g = db_to_gain(gain);
        let (gl, gr) = ((1.0 - balance).min(1.0) * g, (1.0 + balance).min(1.0) * g);
        let cut = mono > 21.0;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (m, s) = ((*l + *r) * 0.5, (*l - *r) * 0.5);
            // The side's lows are taken out so the bass stays centred.
            let s = if cut { s - self.low.run(0, s) } else { s };
            let s = s * width;
            (*l, *r) = ((m + s) * gl, (m - s) * gr);
        }
    }

    fn reset(&mut self) {
        self.low.reset();
    }
}

pub const TRANSIENT_PARAMS: [Desc; 4] = [
    desc("Attack", -1.0, 1.0, 0.0),
    desc("Sustain", -1.0, 1.0, 0.0),
    desc("Speed", 1.0, 50.0, 10.0),
    desc("Output", -24.0, 12.0, 0.0),
];

/// Boosts or tames hits and tails from the gap between a fast and a slow envelope; level-independent.
#[derive(Debug)]
pub struct Transient {
    rate: f32,
    p: [f32; 4],
    fast: f32,
    slow: f32,
}

impl Transient {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: TRANSIENT_PARAMS.map(|d| d.default), fast: 0.0, slow: 0.0 }
    }
}

impl Effect for Transient {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &TRANSIENT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [attack, sustain, speed, out] = self.p;
        let (kf, ks) = (coef(speed * 0.1, self.rate), coef(speed * 10.0, self.rate));
        let out = db_to_gain(out);
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let x = l.abs().max(r.abs());
            self.fast = x + (self.fast - x) * kf;
            self.slow = x + (self.slow - x) * ks;
            // Over 0 while a hit rises, under 0 while it falls away.
            let d = (gain_to_db(self.fast) - gain_to_db(self.slow)).clamp(-24.0, 24.0);
            let db = if d > 0.0 { attack * d } else { -sustain * d };
            let g = db_to_gain(db.clamp(-24.0, 12.0)) * out;
            *l *= g;
            *r *= g;
        }
    }

    fn reset(&mut self) {
        (self.fast, self.slow) = (0.0, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drawn_curves_match_the_knobs() {
        let mut p = EQ_PARAMS.map(|d| d.default);
        p[0] = 10.0;
        p[3] = 1000.0;
        p[4] = 9.0;
        let freqs = [1000.0, 50.0, 15_000.0];
        let mut out = [0.0; 3];
        eq_curve(&p, &freqs, &mut out);
        assert!((out[0] - 9.0).abs() < 0.3, "the bell's top is its gain: {}", out[0]);
        assert!(out[1].abs() < 0.5 && out[2].abs() < 0.5, "flat away from it: {out:?}");
        let c = COMP_PARAMS.map(|d| d.default);
        assert_eq!(comp_out(&c, -40.0), -40.0, "under the knee nothing changes");
        assert!((comp_out(&c, 0.0) - (-18.0 + 18.0 / 4.0)).abs() < 1e-3, "above it the ratio holds");
    }
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;

    fn run(fx: &mut dyn Effect, l: &mut [f32], r: &mut [f32], key: Option<(&[f32], &[f32])>) {
        let t = Transport { bpm: 120.0, beat: 0.0, playing: true };
        assert_no_alloc(|| {
            for start in (0..l.len()).step_by(64) {
                let end = (start + 64).min(l.len());
                let key = key.map(|(a, b)| (&a[start..end], &b[start..end]));
                fx.process(Block { left: &mut l[start..end], right: &mut r[start..end], key, transport: t });
            }
        });
    }

    fn sine(hz: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (TAU * hz * i as f32 / RATE).sin() * amp).collect()
    }

    fn impulse(n: usize) -> Vec<f32> {
        let mut v = vec![0.0; n];
        v[0] = 1.0;
        v
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    #[test]
    fn every_effect_runs_finite_and_allocation_free() {
        let kinds = [
            EffectKind::Eq,
            EffectKind::Compressor,
            EffectKind::Limiter,
            EffectKind::Reverb,
            EffectKind::Delay,
            EffectKind::Distortion,
            EffectKind::Filter,
            EffectKind::Duck,
            EffectKind::Chorus,
            EffectKind::Phaser,
            EffectKind::Flanger,
            EffectKind::Gate,
            EffectKind::Clipper,
            EffectKind::Width,
            EffectKind::Transient,
        ];
        for k in kinds {
            let mut fx = EffectSpec::new(k.clone()).build(RATE).unwrap();
            let (mut l, mut r) = (sine(220.0, 0.5, 9600), sine(330.0, 0.5, 9600));
            run(fx.as_mut(), &mut l, &mut r, None);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{k:?}");
            assert!(peak(&l) > 0.01, "{k:?} went silent");
        }
    }

    #[test]
    fn the_clipper_never_passes_its_ceiling() {
        let mut fx = EffectSpec::new(EffectKind::Clipper).build(RATE).unwrap();
        fx.set(0, 18.0);
        let (mut l, mut r) = (sine(100.0, 1.0, 4800), sine(100.0, 1.0, 4800));
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(peak(&l) <= db_to_gain(-0.3) + 1e-6 && peak(&l) > 0.9);
    }

    #[test]
    fn zero_width_folds_to_mono() {
        let mut fx = EffectSpec::new(EffectKind::Width).build(RATE).unwrap();
        fx.set(0, 0.0);
        let (mut l, mut r) = (sine(220.0, 0.5, 4800), sine(330.0, 0.5, 4800));
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(l.iter().zip(&r).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn the_transient_shaper_lifts_the_hit_not_the_tail() {
        let mut fx = EffectSpec::new(EffectKind::Transient).build(RATE).unwrap();
        fx.set(0, 1.0);
        let mut l: Vec<f32> = (0..48_000).map(|i| if i >= 4800 { 0.3 } else { 0.0 }).collect();
        let mut r = l.clone();
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(peak(&l[4800..5200]) > 0.45 && (l[47_999] - 0.3).abs() < 0.03);
    }

    #[test]
    fn the_delay_echoes_an_impulse_on_time() {
        let mut d = Delay::new(RATE);
        d.set(1, 0.0);
        d.set(0, 100.0);
        d.set(5, 1.0);
        d.set(2, 0.0);
        let (mut l, mut r) = (impulse(9600), impulse(9600));
        run(&mut d, &mut l, &mut r, None);
        let at = l.iter().position(|v| v.abs() > 0.1).unwrap();
        assert_eq!(at, 4800);
    }

    #[test]
    fn a_synced_delay_follows_the_tempo() {
        let mut d = Delay::new(RATE);
        d.set(1, 0.5);
        d.set(5, 1.0);
        d.set(2, 0.0);
        let (mut l, mut r) = (impulse(24_000), impulse(24_000));
        run(&mut d, &mut l, &mut r, None);
        // Half a beat at 120 BPM is 250 ms.
        assert_eq!(l.iter().position(|v| v.abs() > 0.1), Some(12_000));
    }

    #[test]
    fn the_limiter_holds_its_ceiling() {
        let mut lim = Limiter::new(RATE);
        lim.set(0, -6.0);
        let (mut l, mut r) = (sine(100.0, 2.0, 48_000), sine(100.0, 2.0, 48_000));
        run(&mut lim, &mut l, &mut r, None);
        assert!(peak(&l) <= db_to_gain(-6.0) + 1e-6);
        assert!(peak(&l[24_000..]) > db_to_gain(-6.5));
    }

    #[test]
    fn the_compressor_follows_its_ratio() {
        let mut c = Compressor::new(RATE);
        c.set(0, -20.0);
        c.set(1, 4.0);
        c.set(5, 0.0);
        let (mut l, mut r) = (sine(1000.0, 1.0, 48_000), sine(1000.0, 1.0, 48_000));
        run(&mut c, &mut l, &mut r, None);
        // 20 dB over at 4:1 leaves 5 dB over, -15 dBFS peaks.
        let got = gain_to_db(peak(&l[40_000..]));
        assert!((got + 15.0).abs() < 1.0, "{got}");
    }

    #[test]
    fn a_keyed_duck_dips_on_the_key_only() {
        let mut d = Duck::new(RATE);
        let mut key = vec![0.0; 48_000];
        key[24_000..24_100].fill(1.0);
        let (mut l, mut r) = (vec![0.5; 48_000], vec![0.5; 48_000]);
        run(&mut d, &mut l, &mut r, Some((&key, &key)));
        assert!((l[20_000] - 0.5).abs() < 1e-3);
        assert!(l[24_200] < 0.3, "{}", l[24_200]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_reverb_tail_decays() {
        let mut rv = Reverb::new(RATE);
        rv.set(3, 1.0);
        let (mut l, mut r) = (impulse(RATE as usize * 6), impulse(RATE as usize * 6));
        run(&mut rv, &mut l, &mut r, None);
        let early = peak(&l[4800..24_000]);
        let late = peak(&l[l.len() - 4800..]);
        assert!(early > 1e-3 && late < early * 0.05, "{early} {late}");
    }

    #[test]
    fn the_gate_shuts_quiet_sound_and_opens_on_loud() {
        let mut g = Gate::new(RATE);
        let mut l: Vec<f32> = sine(440.0, 0.001, 48_000);
        l[24_000..].copy_from_slice(&sine(440.0, 0.5, 24_000));
        let mut r = l.clone();
        run(&mut g, &mut l, &mut r, None);
        assert!(peak(&l[12_000..24_000]) < 1e-5, "under the threshold it is shut");
        assert!(peak(&l[30_000..]) > 0.45, "over it, open");
    }

    #[test]
    fn the_phaser_and_flanger_notch_a_sweep_but_keep_their_level() {
        for kind in [EffectKind::Phaser, EffectKind::Flanger] {
            let mut fx = EffectSpec::new(kind.clone()).build(RATE).unwrap();
            fx.set(4, 1.0);
            let (mut l, mut r) = (sine(1000.0, 0.5, 96_000), sine(1000.0, 0.5, 96_000));
            run(fx.as_mut(), &mut l, &mut r, None);
            let levels: Vec<f32> = l[9600..].chunks(4800).map(peak).collect();
            let (lo, hi) = levels.iter().fold((1.0f32, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
            assert!(hi < 2.0 && hi - lo > 0.05, "{kind:?} sweeps: {lo}..{hi}");
        }
    }

    #[test]
    fn the_eq_at_zero_gain_passes_the_band_unchanged() {
        let mut e = Eq::new(RATE);
        let (mut l, mut r) = (sine(1000.0, 0.5, 48_000), sine(1000.0, 0.5, 48_000));
        run(&mut e, &mut l, &mut r, None);
        assert!((peak(&l[24_000..]) - 0.5).abs() < 0.01);
    }
}
