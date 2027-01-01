//! The sampler: plays regions of samples across the keys, one a key (slices, pads) or as a multi-sample, with
//! band-limited pitch, loops, two envelopes, a filter, an LFO, and a live stretch that keeps a sound's length
//! whatever its key, follows the song's tempo or freezes it into grains.

use std::ops::Range;
use std::sync::Arc;

use super::Instrument;
use super::knobs::{Group, Shown, groups};
use super::region::{Envelope, Looping, Motion, Pass, Region, Tone, Zone};
use crate::dsp::{Bite, Noise, Svf, coef, db_to_gain};
use crate::fx::Transport;
use crate::mixer::Stereo;
use crate::param::{Desc, desc};
use crate::sample::{Bank, Sample};
use crate::sinc;

/// The places of the knobs in [`SAMPLER_PARAMS`].
pub mod knob {
    pub const SLICES: usize = 0;
    pub const ROOT: usize = 1;
    pub const ATTACK: usize = 2;
    pub const RELEASE: usize = 3;
    pub const VOLUME: usize = 4;
    pub const START: usize = 5;
    pub const END: usize = 6;
    pub const LOOP: usize = 7;
    pub const TUNE: usize = 8;
    pub const HOLD: usize = 9;
    pub const DECAY: usize = 10;
    pub const SUSTAIN: usize = 11;
    pub const LOOP_START: usize = 12;
    pub const LOOP_END: usize = 13;
    pub const LOOP_FADE: usize = 14;
    pub const FILTER: usize = 15;
    pub const CUTOFF: usize = 16;
    pub const RESONANCE: usize = 17;
    pub const MOD_ATTACK: usize = 18;
    pub const MOD_DECAY: usize = 19;
    pub const MOD_SUSTAIN: usize = 20;
    pub const MOD_RELEASE: usize = 21;
    pub const MOD_CUTOFF: usize = 22;
    pub const MOD_PITCH: usize = 23;
    pub const KEY_CUTOFF: usize = 24;
    pub const VELOCITY_VOLUME: usize = 25;
    pub const VELOCITY_CUTOFF: usize = 26;
    pub const LFO_RATE: usize = 27;
    pub const LFO_FADE: usize = 28;
    pub const LFO_PITCH: usize = 29;
    pub const LFO_CUTOFF: usize = 30;
    pub const LFO_VOLUME: usize = 31;
    pub const GLIDE: usize = 32;
    pub const VOICES: usize = 33;
    pub const ONE_SHOT: usize = 34;
    pub const REVERSE: usize = 35;
    pub const STRETCH: usize = 36;
    pub const SPEED: usize = 37;
    pub const GRAIN: usize = 38;
    pub const SCATTER: usize = 39;
    pub const SPREAD: usize = 40;
}

/// Pitches are in semitones, times in milliseconds.
pub const SAMPLER_PARAMS: [Desc; 41] = [
    desc("Slices", 0.0, 1.0, 1.0),
    desc("Root key", 0.0, 127.0, 60.0),
    desc("Attack", 0.0, 2000.0, 1.0),
    desc("Release", 1.0, 5000.0, 30.0),
    desc("Volume", -60.0, 6.0, 0.0),
    desc("Start", 0.0, 1.0, 0.0),
    desc("End", 0.0, 1.0, 1.0),
    desc("Loop", 0.0, 3.0, 0.0),
    desc("Tune", -24.0, 24.0, 0.0),
    desc("Hold", 0.0, 5000.0, 0.0),
    desc("Decay", 1.0, 10_000.0, 300.0),
    desc("Sustain", 0.0, 1.0, 1.0),
    desc("Loop start", 0.0, 1.0, 0.0),
    desc("Loop end", 0.0, 1.0, 1.0),
    desc("Loop fade", 0.0, 500.0, 0.0),
    desc("Filter", 0.0, 4.0, 0.0),
    desc("Cutoff", 20.0, 20_000.0, 20_000.0),
    desc("Resonance", 0.0, 1.0, 0.0),
    desc("Mod attack", 0.0, 2000.0, 1.0),
    desc("Mod decay", 1.0, 10_000.0, 300.0),
    desc("Mod sustain", 0.0, 1.0, 0.0),
    desc("Mod release", 1.0, 5000.0, 100.0),
    desc("Mod to cutoff", -96.0, 96.0, 0.0),
    desc("Mod to pitch", -48.0, 48.0, 0.0),
    desc("Key to cutoff", 0.0, 1.0, 0.0),
    desc("Velocity to volume", 0.0, 1.0, 1.0),
    desc("Velocity to cutoff", 0.0, 96.0, 0.0),
    desc("LFO rate", 0.05, 20.0, 5.0),
    desc("LFO fade", 0.0, 5000.0, 0.0),
    desc("LFO to pitch", 0.0, 12.0, 0.0),
    desc("LFO to cutoff", 0.0, 48.0, 0.0),
    desc("LFO to volume", 0.0, 1.0, 0.0),
    desc("Glide", 0.0, 2000.0, 0.0),
    desc("Voices", 1.0, 32.0, 32.0),
    desc("One shot", 0.0, 1.0, 0.0),
    desc("Reverse", 0.0, 1.0, 0.0),
    desc("Stretch", 0.0, 1.0, 0.0),
    desc("Speed", 0.0, 4.0, 1.0),
    desc("Grain", 10.0, 250.0, 60.0),
    desc("Scatter", 0.0, 1.0, 0.0),
    desc("Spread", 0.0, 1.0, 0.0),
];

const OFF_ON: &[&str] = &["Off", "On"];
/// How the knobs read.
pub(super) const SHOWN: [Shown; SAMPLER_PARAMS.len()] = [
    Shown::Choice(OFF_ON),
    Shown::Whole,
    Shown::Milliseconds,
    Shown::Milliseconds,
    Shown::Decibels,
    Shown::Percent,
    Shown::Percent,
    Shown::Choice(&["Off", "Forward", "There and back", "While held"]),
    Shown::Semitones,
    Shown::Milliseconds,
    Shown::Milliseconds,
    Shown::Percent,
    Shown::Percent,
    Shown::Percent,
    Shown::Milliseconds,
    Shown::Choice(&["Off", "Low", "High", "Band", "Notch"]),
    Shown::Hz,
    Shown::Percent,
    Shown::Milliseconds,
    Shown::Milliseconds,
    Shown::Percent,
    Shown::Milliseconds,
    Shown::Semitones,
    Shown::Semitones,
    Shown::Percent,
    Shown::Percent,
    Shown::Semitones,
    Shown::Hz,
    Shown::Milliseconds,
    Shown::Semitones,
    Shown::Semitones,
    Shown::Percent,
    Shown::Milliseconds,
    Shown::Whole,
    Shown::Choice(OFF_ON),
    Shown::Choice(OFF_ON),
    Shown::Choice(OFF_ON),
    Shown::Times,
    Shown::Milliseconds,
    Shown::Percent,
    Shown::Percent,
];

/// The knobs by section.
pub(super) const GROUPS: [Group; 9] = groups([
    ("Main", 9),
    ("Volume envelope", 3),
    ("Loop", 3),
    ("Filter", 3),
    ("Second envelope", 6),
    ("Keys and touch", 3),
    ("LFO", 5),
    ("Voice", 4),
    ("Stretch", 5),
]);

const KNOBS: usize = SAMPLER_PARAMS.len();
/// The first key of the slices.
pub const FIRST_SLICE_KEY: u8 = 36;
/// Voices kept: the most the Voices knob gives, and room for those fading as others take their place.
const SLOTS: usize = 40;
/// Frames between two looks at the envelopes', LFO's and glide's effect on pitch and filter.
const CHUNK: usize = 16;
/// Milliseconds a voice fades in when it is cut.
const CUT: f32 = 4.0;
/// Milliseconds a region that stops inside its sample fades over at its end.
const EDGE: f32 = 1.5;
/// Frames the window onto a sample holds: a chunk at the fastest reading, or a stretch search.
const WINDOW: usize = 2048;

/// A knob's times as steps a frame.
#[derive(Clone, Copy, Debug, Default)]
struct Shape {
    delay: u32,
    attack: f32,
    hold: u32,
    decay: f32,
    sustain: f32,
    release: f32,
}

impl Shape {
    fn new(e: &Envelope, rate: f32) -> Self {
        let frames = |ms: f32| (ms.max(0.0) * 0.001 * rate) as u32;
        Self {
            delay: frames(e.delay),
            attack: 1.0 / (e.attack.max(0.0) * 0.001 * rate).max(1.0),
            hold: frames(e.hold),
            decay: coef(e.decay.max(0.1) / 4.6, rate),
            sustain: e.sustain.clamp(0.0, 1.0),
            release: coef(e.release.max(0.1) / 4.6, rate),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    Delay(u32),
    Attack,
    Hold(u32),
    Decay,
    Release,
    /// On its way out in a few milliseconds: cut by another.
    Cut,
}

#[derive(Clone, Copy, Debug, Default)]
struct Env {
    stage: Stage,
    level: f32,
    /// The release goes this much faster than set: 0 as set, 1 twice as fast.
    hurry: f32,
}

impl Env {
    fn start(shape: &Shape) -> Self {
        Self { stage: if shape.delay > 0 { Stage::Delay(shape.delay) } else { Stage::Attack }, ..Self::default() }
    }

    fn release(&mut self) {
        if !matches!(self.stage, Stage::Idle | Stage::Cut) {
            self.stage = Stage::Release;
        }
    }

    /// Whether its key is up, or it is on its way out.
    fn let_go(&self) -> bool {
        matches!(self.stage, Stage::Release | Stage::Cut | Stage::Idle)
    }

    /// The level at each of `out`'s frames.
    fn fill(&mut self, s: &Shape, cut: f32, out: &mut [f32]) {
        if self.stage == Stage::Decay && (self.level - s.sustain).abs() < 1e-5 {
            self.level = s.sustain;
            out.fill(self.level);
            if self.level == 0.0 {
                self.stage = Stage::Idle;
            }
            return;
        }
        let fall = if self.hurry == 0.0 { s.release } else { s.release.powf(1.0 + self.hurry) };
        for o in out {
            match self.stage {
                Stage::Idle | Stage::Delay(_) => self.level = 0.0,
                Stage::Attack => {
                    self.level += s.attack;
                    if self.level >= 1.0 {
                        self.level = 1.0;
                        self.stage = if s.hold > 0 { Stage::Hold(s.hold) } else { Stage::Decay };
                    }
                }
                Stage::Hold(n) => self.stage = if n > 1 { Stage::Hold(n - 1) } else { Stage::Decay },
                Stage::Decay => {
                    self.level = s.sustain + (self.level - s.sustain) * s.decay;
                }
                Stage::Release => {
                    self.level *= fall;
                    if self.level < 1e-4 {
                        *self = Self::default();
                    }
                }
                Stage::Cut => {
                    self.level -= cut;
                    if self.level <= 0.0 {
                        *self = Self::default();
                    }
                }
            }
            *o = self.level;
        }
    }
}

/// The part of a sample a voice reads, in frames counted the way it plays: 0 is where it starts.
#[derive(Clone, Copy, Debug, Default)]
struct Track {
    /// The sample's frame that is frame 0 (played backwards, the last one).
    base: usize,
    len: usize,
    back: bool,
    looping: Looping,
    /// The frames repeated, and how many before the end fade into those before the start.
    a: usize,
    b: usize,
    fade: usize,
}

/// Frames copied out of a sample when they do not lie in a row there.
#[derive(Clone, Debug)]
struct Window {
    l: [f32; WINDOW],
    r: [f32; WINDOW],
}

impl Track {
    fn repeats(&self) -> bool {
        self.looping != Looping::Off
    }

    /// The sample's frame that frame `i` of the track is, in its loop.
    fn wrapped(&self, i: usize) -> usize {
        if !self.repeats() || i < self.b {
            return i;
        }
        let span = self.b - self.a;
        let into = i - self.a;
        match self.looping {
            Looping::PingPong if into / span % 2 == 1 => self.b - 1 - into % span,
            _ => self.a + into % span,
        }
    }

    fn frame(&self, s: &Sample, i: i64) -> (f32, f32) {
        let get = |i: usize| {
            if i >= self.len {
                return (0.0, 0.0);
            }
            let at = if self.back { self.base - i } else { self.base + i };
            (s.left[at], s.right[at])
        };
        let Ok(i) = usize::try_from(i) else { return (0.0, 0.0) };
        let i = self.wrapped(i);
        let now = get(i);
        if self.fade == 0 || i + self.fade < self.b || i >= self.b {
            return now;
        }
        let over = get(i - (self.b - self.a));
        let g = (i + self.fade - self.b + 1) as f32 / (self.fade + 1) as f32;
        (now.0 + (over.0 - now.0) * g, now.1 + (over.1 - now.1) * g)
    }

    /// Where `n` frames from `first` lie in a row in the sample, if they do.
    fn row(&self, first: i64, n: usize) -> Option<usize> {
        if self.back {
            return None;
        }
        let i = usize::try_from(first).ok()?;
        if !self.repeats() {
            return (i + n <= self.len).then_some(self.base + i);
        }
        let clear = self.b - self.fade;
        if i + n <= clear {
            return Some(self.base + i);
        }
        if self.looping == Looping::PingPong || i < self.b {
            return None;
        }
        let i = self.wrapped(i);
        (i + n <= clear).then_some(self.base + i)
    }

    /// `n` frames from `first`: the sample's own where they lie in a row, else copied into `w`.
    fn window<'a>(&self, s: &'a Sample, first: i64, n: usize, w: &'a mut Window) -> [&'a [f32]; 2] {
        if let Some(at) = self.row(first, n) {
            return [&s.left[at..at + n], &s.right[at..at + n]];
        }
        for (k, (l, r)) in w.l[..n].iter_mut().zip(&mut w.r[..n]).enumerate() {
            (*l, *r) = self.frame(s, first + k as i64);
        }
        [&w.l[..n], &w.r[..n]]
    }

    /// Reads `out` from frame `pos` on, `step` frames at a time.
    fn read(&self, s: &Sample, pos: f64, step: f64, w: &mut Window, out: [&mut [f32]; 2]) {
        let n = out[0].len();
        let first = pos.floor();
        if step == 1.0 && first == pos {
            let from = self.window(s, first as i64, n, w);
            out[0].copy_from_slice(from[0]);
            out[1].copy_from_slice(from[1]);
            return;
        }
        let k = sinc::voice(step);
        let start = pos - first;
        let from = self.window(s, first as i64 - k.lead() as i64, k.span(start, step, n), w);
        k.read(from, start, step, out);
    }
}

/// Two grains crossfaded without end: the one playing on, and one from near where the sound should be by now,
/// placed where its wave runs on from the first's.
#[derive(Clone, Copy, Debug, Default)]
struct Grains {
    on: f64,
    new: f64,
    /// Frames into the crossfade, and how long it is.
    at: usize,
    hop: usize,
}

/// Every how many frames a coarse search listens.
const COARSE: usize = 4;

/// Where near `want` the sound best runs on from `on`.
fn join(t: &Track, s: &Sample, on: f64, want: f64, w: &mut Window) -> f64 {
    if (want - on).abs() < 1.0 {
        return on;
    }
    // 8 ms either way, over 10 ms of sound.
    let reach = ((s.rate * 0.008) as usize / COARSE).clamp(8, 128);
    let long = ((s.rate * 0.01) as usize / COARSE).clamp(8, 128);
    let mut heard = [0.0f32; 128 * COARSE];
    let mut near = [0.0f32; (3 * 128 + 4) * COARSE];
    let mut take = |first: i64, out: &mut [f32]| {
        let [l, r] = t.window(s, first, out.len(), w);
        for ((o, l), r) in out.iter_mut().zip(l).zip(r) {
            *o = l + r;
        }
    };
    let heard = &mut heard[..long * COARSE];
    take(on as i64, heard);
    let near = &mut near[..(2 * reach + long) * COARSE];
    let from = want as i64 - (reach * COARSE) as i64;
    take(from, near);
    let mut few = [0.0f32; 128];
    let mut wide = [0.0f32; 3 * 128 + 4];
    let thin = |x: &[f32], out: &mut [f32]| {
        for (o, x) in out.iter_mut().zip(x.as_chunks::<COARSE>().0) {
            *o = x.iter().sum();
        }
    };
    thin(heard, &mut few);
    thin(near, &mut wide);
    let place = best(&few[..long], &wide[..2 * reach + long], reach) * COARSE;
    // Then to the frame, about the best of those.
    let lo = place.saturating_sub(COARSE - 1);
    let hi = (place + COARSE - 1 + heard.len()).min(near.len());
    let fine = lo + best(heard, &near[lo..hi], place - lo);
    (from + fine as i64) as f64 + on.fract()
}

/// The offset into `wide` where it is most like `x`, `middle` when nothing is.
fn best(x: &[f32], wide: &[f32], middle: usize) -> usize {
    let mut top = (0.0, middle);
    for (k, y) in wide.windows(x.len()).enumerate() {
        let (mut both, mut own) = ([0.0f32; 8], [0.0f32; 8]);
        for (x, y) in x.as_chunks::<8>().0.iter().zip(y.as_chunks::<8>().0) {
            for i in 0..8 {
                both[i] += x[i] * y[i];
                own[i] += y[i] * y[i];
            }
        }
        let (both, own) = (both.iter().sum::<f32>(), own.iter().sum::<f32>());
        let like = both / (own + 1e-9).sqrt();
        if like > top.0 {
            top = (like, k);
        }
    }
    top.1
}

#[derive(Clone, Copy, Debug, Default)]
struct Voice {
    zone: usize,
    key: u8,
    /// Its key is up, and it plays to its end all the same.
    up: bool,
    velocity: f32,
    started: u64,
    track: Track,
    /// The next frame read, or where the stretch has come to.
    pos: f64,
    grains: Option<Grains>,
    env: Env,
    modulation: Env,
    filter: Svf,
    /// What the filter was last set to.
    tuned: (f32, f32),
    lfo: f32,
    age: u32,
    /// Semitones still to glide.
    glide: f32,
    /// Joined on to the note before and not heard since: its own bend is glided to from the pitch heard.
    joined: bool,
    bend: f32,
    pressure: f32,
    slide: f32,
    pan: f32,
    /// The gains its last frame had.
    gains: Option<(f32, f32)>,
}

#[derive(Debug)]
pub struct Sampler {
    rate: f32,
    p: [f32; KNOBS],
    zones: Vec<Zone>,
    /// Each zone's own envelope and that of its movement, where it has them.
    shapes: Vec<Option<Shape>>,
    moves: Vec<Option<Shape>>,
    sliced: bool,
    shape: Shape,
    modulation: Shape,
    voices: [Voice; SLOTS],
    window: Box<Window>,
    turns: [u32; 128],
    noise: Noise,
    count: u64,
    last_key: Option<u8>,
    bpm: f64,
}

impl Sampler {
    /// One sample across the keys, or cut into `slices` (frame ranges) from [`FIRST_SLICE_KEY`] up.
    pub fn new(sample: Option<Arc<Sample>>, slices: &[(usize, usize)], rate: f32) -> Self {
        let mut zones = Vec::with_capacity(slices.len() + 1);
        if let Some(s) = sample {
            zones.extend(Zone::new(s.clone(), Region::new(0)));
            for (&(from, to), key) in slices.iter().zip(FIRST_SLICE_KEY..=127) {
                let region = Region { from, to: Some(to), ..Region::on_key(0, key) };
                zones.extend(Zone::new(s.clone(), region).map(|z| Zone { slice: true, ..z }));
            }
        }
        Self::with(zones, rate)
    }

    /// The regions of a multi-sample, a set of pads or a slicer.
    pub fn of(regions: &[Region], bank: &Bank, rate: f32) -> Self {
        Self::with(Zone::all(regions, bank), rate)
    }

    fn with(zones: Vec<Zone>, rate: f32) -> Self {
        // Made here, so the audio thread finds the kernels ready.
        sinc::voice(1.0);
        let mut s = Self {
            rate,
            p: SAMPLER_PARAMS.map(|d| d.default),
            shapes: zones.iter().map(|z| z.region.envelope.map(|e| Shape::new(&e, rate))).collect(),
            moves: zones.iter().map(|z| z.region.motion.map(|m| Shape::new(&m.envelope, rate))).collect(),
            sliced: zones.iter().any(|z| z.slice),
            zones,
            shape: Shape::default(),
            modulation: Shape::default(),
            voices: [Voice::default(); SLOTS],
            window: Box::new(Window { l: [0.0; WINDOW], r: [0.0; WINDOW] }),
            turns: [0; 128],
            noise: Noise::default(),
            count: 0,
            last_key: None,
            bpm: 0.0,
        };
        s.envelopes();
        s
    }

    fn on(&self, k: usize) -> bool {
        self.p[k] >= 0.5
    }

    fn envelopes(&mut self) {
        use knob::*;
        let make = |[attack, hold, decay, sustain, release]: [f32; 5]| {
            Shape::new(&Envelope { delay: 0.0, attack, hold, decay, sustain, release }, self.rate)
        };
        let p = &self.p;
        self.shape = make([p[ATTACK], p[HOLD], p[DECAY], p[SUSTAIN], p[RELEASE]]);
        self.modulation = make([p[MOD_ATTACK], 0.0, p[MOD_DECAY], p[MOD_SUSTAIN], p[MOD_RELEASE]]);
    }

    /// The way a new voice reads zone `z`, as the knobs are now.
    fn track(&self, z: &Zone) -> Option<Track> {
        use knob::*;
        let long = (z.to - z.from) as f32;
        let (u, v) = ((self.p[START] * long) as usize, (self.p[END] * long).ceil() as usize);
        let (from, to) = (z.from + u.min(v), z.from + u.max(v));
        if to <= from {
            return None;
        }
        let looping = z.region.looping.unwrap_or(Looping::ALL[(self.p[LOOP].round() as usize).min(3)]);
        let (a, b) = z.loop_frames.unwrap_or_else(|| {
            let (a, b) = ((self.p[LOOP_START] * long) as usize, (self.p[LOOP_END] * long).ceil() as usize);
            (z.from + a.min(b), z.from + a.max(b))
        });
        let (a, b) = (a.clamp(from, to), b.clamp(from, to));
        let back = z.region.reverse != self.on(REVERSE);
        let (a, b) = if back { (to - b, to - a) } else { (a - from, b - from) };
        // Shorter than this a loop is a buzz of its own, not the sound's.
        let looping = if b - a < 8 { Looping::Off } else { looping };
        let fade = match looping {
            Looping::Forward | Looping::Held => {
                let fade = if z.region.loop_fade > 0.0 { z.region.loop_fade } else { self.p[LOOP_FADE] };
                ((fade * 0.001 * z.sample.rate) as usize).min(a).min((b - a) / 2)
            }
            _ => 0,
        };
        Some(Track { base: if back { to - 1 } else { from }, len: to - from, back, looping, a, b, fade })
    }

    /// Room for a new note: past the limit the oldest (one let go first) fades out, all of its layers.
    fn make_room(&mut self) {
        let most = self.p[knob::VOICES].round() as usize;
        let sounding = |v: &Voice| !matches!(v.env.stage, Stage::Idle | Stage::Cut);
        loop {
            let v = &self.voices;
            let first = |i: usize| sounding(&v[i]) && !v[..i].iter().any(|u| sounding(u) && u.started == v[i].started);
            if (0..SLOTS).filter(|&i| first(i)).count() < most {
                return;
            }
            let oldest = v.iter().filter(|v| sounding(v)).min_by_key(|v| (!v.env.let_go(), v.started));
            let Some(oldest) = oldest.map(|v| v.started) else { return };
            for v in self.voices.iter_mut().filter(|v| v.started == oldest && v.env.stage != Stage::Idle) {
                v.env.stage = Stage::Cut;
            }
        }
    }

    /// Where a new voice goes: an idle place, or else that of the one furthest on its way out.
    fn place(&self) -> usize {
        let idle = self.voices.iter().position(|v| v.env.stage == Stage::Idle);
        idle.unwrap_or_else(|| {
            let quiet = |v: &Voice| if v.env.stage == Stage::Cut { v.env.level } else { 2.0 };
            let least = (0..SLOTS).min_by(|&a, &b| quiet(&self.voices[a]).total_cmp(&quiet(&self.voices[b])));
            least.unwrap_or(0)
        })
    }

    /// With one voice, a key pressed while another is held slides it over: true when it did.
    fn slide_over(&mut self, key: u8) -> bool {
        if self.p[knob::VOICES] >= 1.5 || self.p[knob::GLIDE] <= 0.0 {
            return false;
        }
        let zones = &self.zones;
        let reaches = |v: &Voice| {
            let r = &zones[v.zone].region;
            r.track != 0.0 && (r.keys.0..=r.keys.1).contains(&key)
        };
        let mut held = self.voices.iter().filter(|v| !v.env.let_go() && !v.up).peekable();
        if held.peek().is_none() || !held.all(reaches) {
            return false;
        }
        for v in self.voices.iter_mut().filter(|v| !v.env.let_go() && !v.up) {
            // On from the pitch heard, with nothing else of the note before.
            let region = &self.zones[v.zone].region;
            v.glide += (f32::from(v.key) - f32::from(key)) * region.track + v.bend;
            (v.key, v.bend, v.pressure, v.slide, v.pan) = (key, 0.0, 0.0, 0.0, region.pan);
            v.joined = true;
        }
        true
    }

    fn render_voice(&mut self, i: usize, left: &mut [f32], right: &mut [f32], volume: f32) {
        use knob::*;
        let (p, rate) = (&self.p, self.rate);
        let v = &mut self.voices[i];
        v.joined = false;
        let z = &self.zones[v.zone];
        let (r, s) = (&z.region, &*z.sample);
        let shape = self.shapes[v.zone].unwrap_or(self.shape);
        let motion = self.moves[v.zone].unwrap_or(self.modulation);
        let moves = r.motion.unwrap_or(Motion {
            envelope: Envelope::default(),
            pitch: p[MOD_PITCH],
            cutoff: p[MOD_CUTOFF],
            rate: p[LFO_RATE],
            fade: p[LFO_FADE],
            wobble: p[LFO_PITCH],
            sweep: p[LFO_CUTOFF],
            tremble: p[LFO_VOLUME],
        });
        let tone = r.tone.unwrap_or(Tone {
            pass: Pass::ALL[(p[FILTER].round() as usize).min(4)],
            cutoff: p[CUTOFF],
            resonance: p[RESONANCE],
        });
        let touch = r.touch;
        let own = f64::from(s.rate / rate);
        let root = r.root.map_or(p[ROOT], f32::from);
        let key = (f32::from(v.key) - root) * r.track + r.tune + p[TUNE];
        let cut = 1000.0 / (CUT * rate);
        let slide = (CHUNK as f32 * -4.6 / (p[GLIDE] * 0.001 * rate).max(1.0)).exp();
        let edge = if v.track.repeats() || z.to >= s.len() { 0.0 } else { EDGE * 0.001 * s.rate };
        // Stretched, the sound's own time goes by at this many of its frames for each of ours.
        let speed = match r.bpm {
            Some(bpm) if self.bpm > 0.0 => self.bpm / f64::from(bpm.max(1.0)),
            _ => 1.0,
        } * f64::from(p[SPEED] * r.speed);
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            let n = left.len();
            // Its delay is over at the start of a chunk: a third of a millisecond at most from where it was asked.
            if let Stage::Delay(wait) = v.env.stage {
                v.env.stage = if wait as usize > n { Stage::Delay(wait - n as u32) } else { Stage::Attack };
                continue;
            }
            let (mut env, mut moving) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
            v.env.fill(&shape, cut, &mut env[..n]);
            v.modulation.fill(&motion, cut, &mut moving[..n]);
            let moving = moving[n - 1];
            v.age = v.age.saturating_add(n as u32);
            let risen = (v.age as f32 / (moves.fade * 0.001 * rate).max(1.0)).min(1.0);
            let wave = (std::f32::consts::TAU * v.lfo).sin() * risen;
            v.lfo = (v.lfo + moves.rate * n as f32 / rate).fract();

            let pitch = key + v.bend + v.glide + moving * moves.pitch + wave * (moves.wobble + 0.5 * v.pressure);
            v.glide *= slide;
            let step = if pitch == 0.0 { own } else { own * f64::from(pitch / 12.0).exp2() }.min(sinc::FASTEST);

            let (mut l, mut r) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
            let at = v.pos;
            if let Some(g) = &mut v.grains {
                let mut done = 0;
                while done < n {
                    if g.at >= g.hop {
                        g.on = g.new + g.hop as f64 * step;
                        g.hop = ((p[GRAIN] * 0.0005 * rate) as usize).max(CHUNK);
                        g.at = 0;
                        g.new = if p[SCATTER] > 0.0 {
                            let far = p[SCATTER] * p[GRAIN] * 0.002 * s.rate;
                            (v.pos + f64::from(self.noise.white() * far)).max(0.0)
                        } else {
                            join(&v.track, s, g.on, v.pos, &mut self.window)
                        };
                    }
                    let m = (n - done).min(g.hop - g.at);
                    let (mut nl, mut nr) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
                    let (l, r) = (&mut l[done..done + m], &mut r[done..done + m]);
                    v.track.read(s, g.on + g.at as f64 * step, step, &mut self.window, [l, r]);
                    if g.new != g.on {
                        let from = g.new + g.at as f64 * step;
                        v.track.read(s, from, step, &mut self.window, [&mut nl[..m], &mut nr[..m]]);
                        let per = 1.0 / g.hop as f32;
                        for k in 0..m {
                            let x = (g.at + k) as f32 * per;
                            let x = x * x * (3.0 - 2.0 * x);
                            l[k] += (nl[k] - l[k]) * x;
                            r[k] += (nr[k] - r[k]) * x;
                        }
                    }
                    g.at += m;
                    done += m;
                    v.pos += m as f64 * own * speed;
                }
            } else {
                v.track.read(s, v.pos, step, &mut self.window, [&mut l[..n], &mut r[..n]]);
                v.pos += n as f64 * step;
            }

            if tone.pass != Pass::All {
                let bend = moving * moves.cutoff
                    + wave * moves.sweep
                    + (f32::from(v.key) - 60.0) * p[KEY_CUTOFF]
                    + (v.velocity - 1.0) * p[VELOCITY_CUTOFF]
                    + v.slide * 48.0;
                let hz = (tone.cutoff * (bend / 12.0).exp2()).clamp(16.0, rate * 0.45);
                if (hz - v.tuned.0).abs() > v.tuned.0 * 1e-3 || tone.resonance != v.tuned.1 {
                    v.tuned = (hz, tone.resonance);
                    v.filter.set(hz, tone.resonance, rate);
                }
                for (ch, x) in [&mut l[..n], &mut r[..n]].into_iter().enumerate() {
                    for x in x {
                        let y = v.filter.run(ch, *x);
                        *x = match tone.pass {
                            Pass::Low => y.low,
                            Pass::High => y.high,
                            Pass::Band => y.band,
                            _ => y.low + y.high,
                        };
                    }
                }
            } else if v.slide > 0.0 {
                // With no filter to open, brightness is made.
                let bite = Bite::new(v.slide);
                l[..n].iter_mut().chain(&mut r[..n]).for_each(|x| *x = bite.run(*x));
            }

            // Cut off inside its sample, it fades over its last moment instead of clicking.
            if edge > 0.0 && v.track.len as f64 - v.pos < f64::from(edge) {
                let per = (v.pos - at) / n as f64;
                for (k, e) in env[..n].iter_mut().enumerate() {
                    let left = v.track.len as f64 - at - per * k as f64;
                    *e *= (left as f32 / edge).clamp(0.0, 1.0);
                }
            }
            let level = volume
                * z.gain
                * (1.0 - p[VELOCITY_VOLUME] * touch * (1.0 - v.velocity))
                * (1.0 - moves.tremble * (0.5 - 0.5 * wave));
            // The side it leans to stays as it is, the other falls; both ride straight to where they go.
            let to = (level * (1.0 - v.pan).min(1.0), level * (1.0 + v.pan).min(1.0));
            let from = v.gains.replace(to).unwrap_or(to);
            let per = 1.0 / n as f32;
            for k in 0..n {
                let x = (k + 1) as f32 * per;
                left[k] += l[k] * env[k] * (from.0 + (to.0 - from.0) * x);
                right[k] += r[k] * env[k] * (from.1 + (to.1 - from.1) * x);
            }

            if v.env.stage == Stage::Idle {
                return;
            }
            if !v.track.repeats() && v.pos >= v.track.len as f64 {
                v.env = Env::default();
                return;
            }
        }
    }
}

impl Instrument for Sampler {
    fn note_on(&mut self, key: u8, velocity: f32) {
        let key = key.min(127);
        let hard = (velocity * 127.0).round().clamp(1.0, 127.0) as u8;
        if self.slide_over(key) {
            self.last_key = Some(key);
            return;
        }
        let turn = self.turns[usize::from(key)];
        self.turns[usize::from(key)] = turn.wrapping_add(1);
        let luck = (self.noise.white() * 0.5 + 0.5).clamp(0.0, 0.999_999);
        let sliced = self.sliced && self.on(knob::SLICES);
        self.count += 1;
        let (now, mut roomy) = (self.count, false);
        for zi in 0..self.zones.len() {
            let z = &self.zones[zi];
            if z.slice != sliced || !z.takes(key, hard, turn, luck) {
                continue;
            }
            let Some(track) = self.track(z) else { continue };
            let (choke, cuts, pan, follow) = (z.region.choke, z.region.cuts, z.region.pan, z.region.track);
            let stretched = self.on(knob::STRETCH) || z.region.bpm.is_some() || z.region.speed != 1.0;
            if choke > 0 || cuts > 0 {
                for v in &mut self.voices {
                    let group = self.zones[v.zone].region.choke;
                    let hit = group > 0 && (group == choke || group == cuts);
                    if hit && v.started != now && v.env.stage != Stage::Idle {
                        v.env.stage = Stage::Cut;
                    }
                }
            }
            if !std::mem::replace(&mut roomy, true) {
                self.make_room();
            }
            let i = self.place();
            let glide = match self.last_key {
                // One voice slides from a held key alone, which `slide_over` has done: struck, a note starts in tune.
                Some(last) if self.p[knob::GLIDE] > 0.0 && self.p[knob::VOICES] >= 1.5 => {
                    (f32::from(last) - f32::from(key)) * follow
                }
                _ => 0.0,
            };
            let spread = self.noise.white() * self.p[knob::SPREAD];
            self.voices[i] = Voice {
                zone: zi,
                key,
                up: false,
                velocity,
                started: now,
                track,
                grains: stretched.then(Grains::default),
                env: Env::start(self.shapes[zi].as_ref().unwrap_or(&self.shape)),
                modulation: Env::start(self.moves[zi].as_ref().unwrap_or(&self.modulation)),
                glide,
                pan: (pan + spread).clamp(-1.0, 1.0),
                ..Voice::default()
            };
        }
        self.last_key = Some(key);
    }

    fn hurry(&mut self, key: u8, by: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && !v.env.let_go()) {
            (v.env.hurry, v.modulation.hurry) = (by, by);
        }
    }

    fn note_off(&mut self, key: u8) {
        let shot = self.on(knob::ONE_SHOT);
        let frozen = self.p[knob::SPEED] < 0.01;
        for v in self.voices.iter_mut().filter(|v| v.key == key && !v.env.let_go()) {
            // One that repeats would never end by itself.
            if (shot || self.zones[v.zone].region.one_shot) && !v.track.repeats() && !(frozen && v.grains.is_some()) {
                v.up = true;
                continue;
            }
            v.env.release();
            v.modulation.release();
            if v.track.looping == Looping::Held {
                // On from where in the loop it is, to the sound's end.
                let track = v.track;
                let there = |pos: f64| pos + track.wrapped(pos as usize) as f64 - pos.floor();
                v.pos = there(v.pos);
                v.grains = v.grains.map(|g| Grains { on: there(g.on), new: there(g.new), ..g });
                v.track.looping = Looping::Off;
                v.track.fade = 0;
            }
        }
    }

    fn beside(&mut self, key: u8, velocity: f32) {
        let key = key.min(127);
        let hard = (velocity * 127.0).round().clamp(1.0, 127.0) as u8;
        let turn = self.turns[usize::from(key)];
        self.turns[usize::from(key)] = turn.wrapping_add(1);
        for z in self.zones.iter().filter(|z| z.region.choke > 0 && z.takes(key, hard, turn, 0.0)) {
            for v in self.voices.iter_mut().filter(|v| v.env.stage != Stage::Idle) {
                if self.zones[v.zone].region.choke == z.region.choke {
                    v.env.stage = Stage::Cut;
                }
            }
        }
    }

    fn all_off(&mut self) {
        for v in &mut self.voices {
            v.env.release();
            v.modulation.release();
        }
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && !v.env.let_go()) {
            if v.joined {
                v.glide -= bend - v.bend;
            }
            (v.bend, v.pressure, v.slide) = (bend, pressure, slide);
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && !v.env.let_go()) {
            v.pan = (self.zones[v.zone].region.pan + pan).clamp(-1.0, 1.0);
        }
    }

    fn transport(&mut self, t: Transport) {
        self.bpm = t.bpm;
    }

    fn idle(&self) -> bool {
        self.voices.iter().all(|v| v.env.stage == Stage::Idle)
    }

    fn voices(&self) -> usize {
        self.voices.iter().filter(|v| v.env.stage != Stage::Idle).count()
    }

    fn set(&mut self, index: usize, value: f32) {
        if let Some(d) = SAMPLER_PARAMS.get(index) {
            self.p[index] = value.clamp(d.min, d.max);
            self.envelopes();
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let volume = db_to_gain(self.p[knob::VOLUME]);
        for i in 0..SLOTS {
            if self.voices[i].env.stage != Stage::Idle {
                self.render_voice(i, left, right, volume);
            }
        }
    }

    /// Each voice into the output its region names, or the first where the track has no such one.
    fn render_split(&mut self, out: &mut Stereo, extras: &mut [Stereo], at: Range<usize>) {
        let volume = db_to_gain(self.p[knob::VOLUME]);
        for i in 0..SLOTS {
            if self.voices[i].env.stage != Stage::Idle {
                let n = usize::from(self.zones[self.voices[i].zone].region.output);
                let to = match n.checked_sub(1).and_then(|n| extras.get_mut(n)) {
                    Some(extra) => extra,
                    None => &mut *out,
                };
                self.render_voice(i, &mut to.l[at.clone()], &mut to.r[at.clone()], volume);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;

    fn sine(hz: f64, n: usize) -> Arc<Sample> {
        let at = |i: usize| (std::f64::consts::TAU * hz * i as f64 / f64::from(RATE)).sin() as f32 * 0.5;
        Arc::new(Sample::mono(RATE, (0..n).map(at).collect()))
    }

    fn whole(s: Arc<Sample>) -> Sampler {
        let mut sm = Sampler::new(Some(s), &[], RATE);
        sm.set(knob::ATTACK, 0.0);
        sm
    }

    fn of(samples: Vec<Sample>, regions: &[Region]) -> Sampler {
        let mut bank = Bank::default();
        for (i, s) in samples.into_iter().enumerate() {
            bank.insert(i as u32, s);
        }
        let mut sm = Sampler::of(regions, &bank, RATE);
        sm.set(knob::ATTACK, 0.0);
        sm
    }

    /// Plays `n` frames in the engine's steps, checked not to allocate.
    fn play(sm: &mut Sampler, n: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        assert_no_alloc(|| {
            for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                sm.render(a, b);
            }
        });
        (l, r)
    }

    fn hz(x: &[f32]) -> f32 {
        let up: Vec<usize> = (1..x.len()).filter(|&i| x[i - 1] <= 0.0 && x[i] > 0.0).collect();
        (up.len() - 1) as f32 * RATE / (up[up.len() - 1] - up[0]) as f32
    }

    /// The most the sound jumps from one frame to the next.
    fn jump(x: &[f32]) -> f32 {
        x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn a_region_moves_cuts_and_stretches_by_itself() {
        let n = 24_000;
        let pad = |key, r: Region| Region {
            envelope: Some(Envelope::default()),
            one_shot: true,
            ..Region { keys: (key, key), ..r }
        };
        let on = |key| Region::on_key(0, key);
        let falls = Motion {
            envelope: Envelope { decay: 60.0, sustain: 0.0, ..Envelope::default() },
            pitch: 12.0,
            ..Motion::default()
        };
        let regions = [
            pad(36, Region { motion: Some(falls), ..on(36) }),
            pad(37, Region { choke: 1, ..on(37) }),
            pad(38, Region { cuts: 1, touch: 0.0, ..on(38) }),
            pad(39, Region { speed: 0.5, ..on(39) }),
        ];
        let tone = Sample::mono(RATE, sine(480.0, n).left.clone());
        let mut sm = of(vec![tone.clone()], &regions);
        // It falls an octave to its own pitch.
        sm.note_on(36, 1.0);
        let l = play(&mut sm, n / 2).0;
        assert!(
            hz(&l[..480]) > 700.0 && (hz(&l[9_600..]) - 480.0).abs() < 3.0,
            "{} then {}",
            hz(&l[..480]),
            hz(&l[9_600..])
        );
        // The one that cuts is not cut back, and plays as loud however soft it is hit.
        let mut sm = of(vec![tone.clone()], &regions);
        sm.note_on(38, 0.1);
        let alone = play(&mut sm, 960).0;
        assert!(alone.iter().fold(0.0f32, |m, v| m.max(v.abs())) > 0.45);
        sm.note_on(37, 1.0);
        play(&mut sm, 960);
        assert_eq!(sm.voices.iter().filter(|v| v.env.stage != Stage::Idle).count(), 2);
        sm.note_on(38, 0.1);
        play(&mut sm, 960);
        assert!(sm.voices.iter().all(|v| v.env.stage == Stage::Idle || v.key == 38));
        // Half as fast, it lasts twice as long at the same pitch.
        let mut sm = of(vec![tone], &regions);
        sm.note_on(39, 1.0);
        let l = play(&mut sm, 2 * n - 2_400).0;
        assert!((hz(&l[2_400..]) - 480.0).abs() < 4.0, "{}", hz(&l[2_400..]));
        assert!(!sm.idle());
        play(&mut sm, 7_200);
        assert!(sm.idle());
    }

    #[test]
    fn slices_play_on_their_keys() {
        let data: Vec<f32> = (0..4800).map(|i| if i < 2400 { 0.25 } else { 0.75 }).collect();
        let s = Arc::new(Sample::mono(RATE, data));
        let mut sm = Sampler::new(Some(s.clone()), &s.even_slices(2), RATE);
        sm.set(knob::ATTACK, 0.0);
        sm.note_on(FIRST_SLICE_KEY + 1, 1.0);
        let (l, _) = play(&mut sm, 3000);
        assert_eq!(l[100], 0.75);
        assert_eq!(l[2500], 0.0, "the slice ends after 2400 frames");
        assert!(sm.idle());
        sm.note_on(FIRST_SLICE_KEY, 1.0);
        let (l, _) = play(&mut sm, 3000);
        assert!((l[2399] - l[2400]).abs() < 0.01 && l[100] == 0.25, "cut mid-sound, it fades: {}", l[2399]);
        sm.set(knob::SLICES, 0.0);
        sm.note_on(60, 1.0);
        assert_eq!(play(&mut sm, 3000).0[2500], 0.75, "with the slices off the whole sample plays");
    }

    #[test]
    fn an_octave_up_plays_twice_as_fast() {
        let mut sm = whole(Arc::new(Sample::mono(RATE, (0..4800).map(|i| i as f32 / 4800.0).collect())));
        sm.note_on(72, 1.0);
        let (l, _) = play(&mut sm, 2000);
        assert!((l[1000] - 2000.0 / 4800.0).abs() < 0.01, "{}", l[1000]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn loops_run_on_without_a_seam() {
        // 100 frames a wave, so a loop of whole waves joins.
        let s = sine(480.0, 6000);
        for (looping, from, to) in [(1.0, 1000, 3000), (2.0, 1025, 3025), (3.0, 1000, 3000)] {
            let mut sm = whole(s.clone());
            sm.set(knob::LOOP, looping);
            sm.set(knob::LOOP_START, from as f32 / 6000.0);
            sm.set(knob::LOOP_END, to as f32 / 6000.0);
            sm.note_on(64, 1.0);
            let (l, _) = play(&mut sm, 30_000);
            assert!((hz(&l) - 604.8).abs() < 1.0, "loop {looping}: {} Hz", hz(&l));
            assert!(jump(&l) < 0.05, "loop {looping} jumps by {}", jump(&l));
            assert!(l[29_000..].iter().any(|v| v.abs() > 0.4));
        }
        // Held: once let go it plays on from where it is to the end, and stops.
        let mut sm = whole(s);
        sm.set(knob::LOOP, 3.0);
        sm.set(knob::LOOP_END, 0.5);
        sm.set(knob::RELEASE, 5000.0);
        sm.note_on(60, 1.0);
        play(&mut sm, 10_000);
        sm.note_off(60);
        let (l, _) = play(&mut sm, 6000);
        assert!(jump(&l[..4000]) < 0.05 && l[3000].abs() + l[3025].abs() > 0.1);
        assert!(sm.idle(), "it ends with the sample");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_loop_fade_smooths_a_loop_that_does_not_join() {
        let seam = |fade: f32| {
            let mut sm = whole(sine(480.0, 6000));
            sm.set(knob::LOOP, 1.0);
            sm.set(knob::LOOP_START, 0.5);
            sm.set(knob::LOOP_END, 0.754);
            sm.set(knob::LOOP_FADE, fade);
            sm.note_on(60, 1.0);
            jump(&play(&mut sm, 20_000).0)
        };
        assert!(seam(0.0) > 0.3 && seam(20.0) < 0.05, "{} then {}", seam(0.0), seam(20.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn stretched_keys_keep_the_length_and_speed_keeps_the_pitch() {
        let length = |key: u8, speed: f32| {
            let mut sm = whole(sine(300.0, 24_000));
            sm.set(knob::STRETCH, 1.0);
            sm.set(knob::SPEED, speed);
            sm.note_on(key, 1.0);
            let (l, _) = play(&mut sm, 60_000);
            let end = l.iter().rposition(|v| v.abs() > 0.05).unwrap();
            assert!(jump(&l[..end - 1500]) < 0.06, "key {key} at {speed}: jumps by {}", jump(&l[..end - 1500]));
            (end, hz(&l[1000..end - 2000]))
        };
        for (key, speed, frames, pitch) in
            [(72, 1.0, 24_000, 600.0), (53, 1.0, 24_000, 200.2), (60, 0.5, 48_000, 300.0)]
        {
            let (end, got) = length(key, speed);
            assert!(end.abs_diff(frames) < 2000, "key {key} at {speed}: {end} frames");
            assert!((got - pitch).abs() < pitch * 0.02, "key {key} at {speed}: {got} Hz");
        }
        // Nothing to change: the sample itself.
        let s = sine(300.0, 24_000);
        let mut sm = whole(s.clone());
        sm.set(knob::STRETCH, 1.0);
        sm.note_on(60, 1.0);
        assert_eq!(play(&mut sm, 20_000).0, s.left[..20_000]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_region_with_a_tempo_follows_the_songs() {
        let s = Sample::mono(RATE, sine(300.0, 24_000).left.clone());
        let mut sm = of(vec![s], &[Region { bpm: Some(120.0), one_shot: true, ..Region::on_key(0, 36) }]);
        sm.transport(Transport { bpm: 90.0, beat: 0.0, playing: true });
        sm.note_on(36, 1.0);
        let (l, _) = play(&mut sm, 48_000);
        let end = l.iter().rposition(|v| v.abs() > 0.05).unwrap();
        assert!(end.abs_diff(32_000) < 1500, "{end}");
        assert!((hz(&l[1000..30_000]) - 300.0).abs() < 5.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn frozen_grains_hold_a_moment_until_the_key_is_up() {
        let mut sm = whole(sine(300.0, 24_000));
        sm.set(knob::STRETCH, 1.0);
        sm.set(knob::SPEED, 0.0);
        sm.set(knob::SCATTER, 0.5);
        sm.set(knob::ONE_SHOT, 1.0);
        sm.note_on(60, 1.0);
        let (l, _) = play(&mut sm, 96_000);
        assert!(l[90_000..].iter().any(|v| v.abs() > 0.1));
        assert!(jump(&l) < 0.06, "{}", jump(&l));
        sm.note_off(60);
        play(&mut sm, 9600);
        assert!(sm.idle());
    }

    #[test]
    fn layers_answer_to_velocity_turns_and_groups() {
        let flat = |v: f32| Sample::mono(RATE, vec![v; 9600]);
        let r = |sample, key| Region { one_shot: true, ..Region::on_key(sample, key) };
        let mut sm = of(
            vec![flat(0.1), flat(0.2), flat(0.4)],
            &[
                Region { velocities: (1, 63), ..r(0, 36) },
                Region { velocities: (64, 127), ..r(1, 36) },
                Region { turn: Some((0, 2)), ..r(0, 38) },
                Region { turn: Some((1, 2)), ..r(1, 38) },
                Region { choke: 1, ..r(2, 42) },
                Region { choke: 1, ..r(1, 46) },
            ],
        );
        sm.set(knob::VELOCITY_VOLUME, 0.0);
        let mut hit = |key: u8, velocity: f32| {
            sm.note_on(key, velocity);
            sm.note_off(key);
            let l = play(&mut sm, 480).0;
            sm.voices.iter_mut().for_each(|v| v.env = Env::default());
            l[400]
        };
        assert_eq!([hit(36, 0.3), hit(36, 0.9)], [0.1, 0.2], "by velocity");
        assert_eq!([hit(38, 1.0), hit(38, 1.0), hit(38, 1.0)], [0.1, 0.2, 0.1], "by turns");
        assert_eq!(hit(40, 1.0), 0.0, "no region on the key");
        sm.note_on(46, 1.0);
        play(&mut sm, 480);
        sm.note_on(42, 1.0);
        assert_eq!(play(&mut sm, 480).0[400], 0.4, "the open hat is cut by the closed one");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn envelope_filter_and_lfo_shape_the_sound() {
        let loud = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let make = |knobs: &[(usize, f32)]| {
            let mut sm = whole(sine(3000.0, 48_000));
            knobs.iter().for_each(|&(k, v)| sm.set(k, v));
            sm.note_on(60, 1.0);
            play(&mut sm, 40_000).0
        };
        let l = make(&[(knob::HOLD, 100.0), (knob::DECAY, 200.0), (knob::SUSTAIN, 0.25)]);
        assert!((loud(&l[2000..4000]) - 0.3535).abs() < 0.01 && (loud(&l[30_000..]) - 0.0884).abs() < 0.01);
        let low = make(&[(knob::FILTER, 1.0), (knob::CUTOFF, 300.0)]);
        assert!(loud(&low[4000..]) < 0.01, "{}", loud(&low[4000..]));
        let open =
            make(&[(knob::FILTER, 1.0), (knob::CUTOFF, 300.0), (knob::MOD_CUTOFF, 72.0), (knob::MOD_SUSTAIN, 1.0)]);
        assert!(loud(&open[4000..]) > 0.3, "the envelope opens it: {}", loud(&open[4000..]));
        let shaken = make(&[(knob::LFO_VOLUME, 1.0), (knob::LFO_RATE, 2.0)]);
        assert!(loud(&shaken[5500..6500]) > 5.0 * loud(&shaken[17_500..18_500]));
        assert!(jump(&shaken) < 0.25, "and moves without steps");
        let bent = make(&[(knob::MOD_PITCH, 12.0), (knob::MOD_SUSTAIN, 1.0)]);
        assert!((hz(&bent[2000..20_000]) - 6000.0).abs() < 5.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn one_voice_with_glide_slides_between_held_keys() {
        let mut sm = whole(sine(200.0, 96_000));
        sm.set(knob::VOICES, 1.0);
        sm.set(knob::GLIDE, 50.0);
        sm.note_on(60, 1.0);
        play(&mut sm, 4800);
        sm.note_on(72, 1.0);
        sm.note_off(60);
        let (l, _) = play(&mut sm, 24_000);
        assert!((hz(&l[12_000..]) - 400.0).abs() < 2.0, "{}", hz(&l[12_000..]));
        assert!(jump(&l) < 0.05);
        assert_eq!(sm.voices.iter().filter(|v| v.env.stage != Stage::Idle).count(), 1);
        // Struck with nothing held, a note is in tune from its start.
        sm.note_off(72);
        play(&mut sm, 9600);
        sm.note_on(60, 1.0);
        let (l, _) = play(&mut sm, 2400);
        assert!((hz(&l) - 200.0).abs() < 25.0, "{}", hz(&l));
        sm.set(knob::GLIDE, 0.0);
        sm.note_on(48, 1.0);
        assert!(jump(&play(&mut sm, 4800).0) < 0.05, "a voice taken over fades out");
    }

    #[test]
    fn a_one_shot_whose_key_is_up_is_struck_again_not_slid() {
        let mut sm = whole(sine(200.0, 48_000));
        [(knob::VOICES, 1.0), (knob::GLIDE, 80.0), (knob::ONE_SHOT, 1.0)].into_iter().for_each(|(k, v)| sm.set(k, v));
        let struck = |sm: &Sampler| sm.count;
        sm.note_on(60, 1.0);
        play(&mut sm, 480);
        sm.note_on(62, 1.0);
        assert_eq!(struck(&sm), 1, "over a held key it slides");
        sm.note_off(62);
        play(&mut sm, 480);
        sm.note_on(60, 1.0);
        assert_eq!(struck(&sm), 2, "still ringing, but with nothing held");
    }

    #[test]
    fn a_note_past_the_limit_takes_the_oldest_with_all_its_layers() {
        let tone = Sample::mono(RATE, vec![0.1; 48_000]);
        let mut sm = of(vec![tone], &[Region::new(0), Region::new(0)]);
        sm.set(knob::VOICES, 2.0);
        for key in [60, 60, 60, 60] {
            sm.note_on(key, 1.0);
            play(&mut sm, 640);
        }
        assert_eq!(sm.voices.iter().filter(|v| v.env.stage != Stage::Idle).count(), 4, "two notes of two layers");
    }

    #[test]
    fn a_note_is_panned_bent_and_reversed() {
        let mut sm = whole(Arc::new(Sample::mono(RATE, (0..4800).map(|i| i as f32 / 4800.0).collect())));
        sm.set(knob::REVERSE, 1.0);
        sm.note_on(60, 1.0);
        sm.pan(60, 1.0);
        let (l, r) = play(&mut sm, 480);
        assert!(l.iter().all(|v| *v == 0.0) && r[0] > 0.99 && r[400] < r[0]);
        sm.expression(60, 12.0, 0.0, 0.0);
        let (_, r) = play(&mut sm, 480);
        assert!((r[100] - r[200] - 200.0 / 4800.0).abs() < 1e-3, "bent an octave up");
    }
}
