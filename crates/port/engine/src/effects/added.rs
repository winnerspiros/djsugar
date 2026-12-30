//! The pro effects DJSugar lacked next to the DJM-A9/V10, rekordbox, Serato and Traktor (see each type). Knobs arrive
//! 0..1. Delay memory is the pool's buffer read as two planar channels of `mem.len() / 2` frames.

use std::f32::consts::{PI, TAU};

use super::{Ctx, Kind, MAX_PARAMETERS, beats, cubic, lock_to_beat, soft};

type Knobs = [f32; MAX_PARAMETERS];

/// Triplet effects run at two thirds of the beat switch's length: three in the time of two.
const TRIPLET: f32 = 2.0 / 3.0;

fn lin(v: f32, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * v.clamp(0.0, 1.0)
}

fn log(v: f32, lo: f32, hi: f32) -> f32 {
    lo * (hi / lo).powf(v.clamp(0.0, 1.0))
}

#[inline]
fn flush(x: f32) -> f32 {
    if x.abs() < 1e-12 { 0.0 } else { x }
}

/// Leaves a feedback path alone below 0.9 and bends it softly into a ceiling of 1 above, so held loops keep their level.
#[inline]
fn limit(v: f32) -> f32 {
    let a = v.abs();
    if a <= 0.9 { v } else { (0.9 + 0.1 * soft((a - 0.9) * 10.0)).copysign(v) }
}

/// A knob's one-pole glide, about `seconds` to settle; snaps on the first value after a reset.
#[derive(Clone, Copy)]
struct Smooth {
    v: f32,
    target: f32,
    k: f32,
    fresh: bool,
}

impl Smooth {
    fn new(seconds: f32, sample_rate: f32) -> Self {
        Self { v: 0.0, target: 0.0, k: 1.0 - (-1.0 / (seconds * sample_rate)).exp(), fresh: true }
    }

    fn set(&mut self, target: f32) {
        self.target = target;
        if self.fresh {
            self.fresh = false;
            self.v = target;
        }
    }

    fn reset(&mut self) {
        self.fresh = true;
    }

    #[inline]
    fn next(&mut self) -> f32 {
        let d = self.target - self.v;
        self.v = if d.abs() < 1e-7 { self.target } else { self.v + d * self.k };
        self.v
    }
}

/// Trapezoidal state-variable filter coefficients (Zavalishin, The Art of VA Filter Design; Simper's form).
#[derive(Clone, Copy)]
struct Coef {
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Coef {
    fn new(hz: f32, q: f32, sample_rate: f32) -> Self {
        let g = (PI * hz.clamp(10.0, 0.45 * sample_rate) / sample_rate).tan();
        let k = 1.0 / q.max(0.05);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        Self { k, a1, a2, a3: g * a2 }
    }
}

#[derive(Clone, Copy, Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// Low-pass, band-pass (unity peak) and high-pass outputs.
    #[inline]
    fn run(&mut self, c: &Coef, x: f32) -> (f32, f32, f32) {
        let v3 = x - self.ic2;
        let v1 = c.a1 * self.ic1 + c.a2 * v3;
        let v2 = self.ic2 + c.a2 * self.ic1 + c.a3 * v3;
        self.ic1 = flush(2.0 * v1 - self.ic1);
        self.ic2 = flush(2.0 * v2 - self.ic2);
        (v2, c.k * v1, x - c.k * v1 - v2)
    }
}

/// Frames per channel of a planar stereo buffer.
#[inline]
fn frames(mem: &[f32]) -> usize {
    mem.len() / 2
}

/// A stereo delay line over the lent memory; `pos` is the next frame written.
#[derive(Clone, Copy, Default)]
struct Line {
    pos: usize,
}

impl Line {
    #[inline]
    fn push(&mut self, mem: &mut [f32], x: [f32; 2]) {
        let n = frames(mem);
        mem[self.pos] = x[0];
        mem[n + self.pos] = x[1];
        self.pos = if self.pos + 1 == n { 0 } else { self.pos + 1 };
    }

    /// Channel `ch`, `delay` frames behind the next write (1 is the newest), with cubic interpolation.
    #[inline]
    fn read(&self, mem: &[f32], ch: usize, delay: f32) -> f32 {
        let n = frames(mem);
        let buf = &mem[ch * n..(ch + 1) * n];
        let delay = delay.clamp(1.0, n as f32 - 4.0);
        let mut p = self.pos as f32 - delay;
        if p < 0.0 {
            p += n as f32;
        }
        let i = (p as usize).min(n - 1);
        let t = p - i as f32;
        let at = |k: usize| buf[(i + n + k - 1) % n];
        cubic(at(0), at(1), at(2), at(3), t)
    }

    fn clear(&mut self, mem: &mut [f32]) {
        mem.fill(0.0);
        self.pos = 0;
    }
}

/// A delay time that cross-fades to a new value over 40 ms instead of sweeping the pitch, and glides small tempo nudges.
#[derive(Clone, Copy)]
struct Time {
    cur: f32,
    next: f32,
    want: f32,
    x: f32,
    step: f32,
    fresh: bool,
}

impl Time {
    fn new(sample_rate: f32) -> Self {
        Self { cur: 1.0, next: 1.0, want: 1.0, x: 0.0, step: 1.0 / (0.04 * sample_rate), fresh: true }
    }

    fn set(&mut self, d: f32) {
        self.want = d;
        if self.fresh {
            self.fresh = false;
            self.cur = d;
            self.next = d;
        }
    }

    #[inline]
    fn tick(&mut self) {
        if self.x > 0.0 {
            self.x += self.step;
            if self.x >= 1.0 {
                self.cur = self.next;
                self.x = 0.0;
            }
        } else if self.want != self.cur {
            let d = self.want - self.cur;
            if d.abs() < 0.005 * self.cur {
                self.cur += d.clamp(-0.002, 0.002);
            } else {
                self.next = self.want;
                self.x = self.step;
            }
        }
    }

    #[inline]
    fn read(&self, line: &Line, mem: &[f32], ch: usize) -> f32 {
        let a = line.read(mem, ch, self.cur);
        if self.x > 0.0 { a + (line.read(mem, ch, self.next) - a) * self.x } else { a }
    }
}

/// A tilt for repeats: below the middle a low-pass closes, above it a high-pass opens; 32-frame control rate.
#[derive(Clone, Copy)]
struct Tone {
    knob: Smooth,
    lp: [Svf; 2],
    hp: [Svf; 2],
    lc: Coef,
    hc: Coef,
    count: u32,
    sample_rate: f32,
}

impl Tone {
    fn new(sample_rate: f32) -> Self {
        Self {
            knob: Smooth::new(0.03, sample_rate),
            lp: [Svf::default(); 2],
            hp: [Svf::default(); 2],
            lc: Coef::new(18_000.0, 0.707, sample_rate),
            hc: Coef::new(30.0, 0.707, sample_rate),
            count: 0,
            sample_rate,
        }
    }

    fn reset(&mut self) {
        self.lp = [Svf::default(); 2];
        self.hp = [Svf::default(); 2];
        self.knob.reset();
        self.count = 0;
    }

    #[inline]
    fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let t = self.knob.next();
        if self.count == 0 {
            let low = if t < 0.5 { log(t * 2.0, 600.0, 18_000.0) } else { 18_000.0 };
            let high = if t > 0.5 { log(t * 2.0 - 1.0, 30.0, 2_500.0) } else { 30.0 };
            self.lc = Coef::new(low, 0.707, self.sample_rate);
            self.hc = Coef::new(high, 0.707, self.sample_rate);
        }
        self.count = (self.count + 1) % 32;
        std::array::from_fn(|c| {
            let y = self.lp[c].run(&self.lc, x[c]).0;
            self.hp[c].run(&self.hc, y).2
        })
    }
}

/// A slow level matcher: scales the wet to the dry's loudness (power followers over about 300 ms, up to 18 dB).
#[derive(Clone, Copy)]
struct Match {
    dry: f32,
    wet: f32,
    k: f32,
    gain: f32,
}

impl Match {
    fn new(sample_rate: f32) -> Self {
        Self { dry: 0.0, wet: 0.0, k: 1.0 - (-1.0 / (0.3 * sample_rate)).exp(), gain: 1.0 }
    }

    fn reset(&mut self) {
        self.dry = 0.0;
        self.wet = 0.0;
        self.gain = 1.0;
    }

    #[inline]
    fn run(&mut self, dry: [f32; 2], wet: [f32; 2]) -> [f32; 2] {
        self.dry = flush(self.dry + (dry[0] * dry[0] + dry[1] * dry[1] - self.dry) * self.k);
        self.wet = flush(self.wet + (wet[0] * wet[0] + wet[1] * wet[1] - self.wet) * self.k);
        if self.wet > 1e-9 && self.dry > 1e-9 {
            let want = (self.dry / self.wet).sqrt().clamp(0.25, 8.0);
            self.gain += (want - self.gain) * 0.001;
        }
        [wet[0] * self.gain, wet[1] * self.gain]
    }
}

/// Raised-cosine window, 0 at both ends of 0..1.
#[inline]
fn hann(t: f32) -> f32 {
    0.5 - 0.5 * (TAU * t).cos()
}

/// Rounds a beat fraction to a sample count, at least `min`.
fn samples(beats: f32, ctx: Ctx, min: f32) -> f32 {
    (beats * ctx.beat_seconds * ctx.sample_rate).max(min)
}

/// Delay, after the DJM's: one beat-synced repeat on top of the dry, no feedback, toned.
struct Delay {
    line: Line,
    time: Time,
    tone: Tone,
    send: Smooth,
    level: Smooth,
}

impl Delay {
    fn new(sample_rate: f32) -> Self {
        Self {
            line: Line::default(),
            time: Time::new(sample_rate),
            tone: Tone::new(sample_rate),
            send: Smooth::new(0.02, sample_rate),
            level: Smooth::new(0.02, sample_rate),
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.line.clear(mem);
        self.time.fresh = true;
        self.tone.reset();
        self.send.reset();
        self.level.reset();
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        self.time.set(samples(beats(p[0], -4, 2), ctx, 16.0));
        self.level.set(p[1]);
        self.tone.knob.set(p[2]);
        self.send.set(p[3]);
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        let send = self.send.next();
        let level = self.level.next();
        self.line.push(mem, [x[0] * send, x[1] * send]);
        self.time.tick();
        let wet = self.tone.run([self.time.read(&self.line, mem, 0), self.time.read(&self.line, mem, 1)]);
        [x[0] + wet[0] * level, x[1] + wet[1] * level]
    }
}

/// Ping Pong: repeats bounce left, right, left on the beat, each pass toned and softly saturated.
struct PingPong {
    line: Line,
    time: Time,
    tone: Tone,
    feedback: Smooth,
    width: Smooth,
    send: Smooth,
}

impl PingPong {
    fn new(sample_rate: f32) -> Self {
        Self {
            line: Line::default(),
            time: Time::new(sample_rate),
            tone: Tone::new(sample_rate),
            feedback: Smooth::new(0.02, sample_rate),
            width: Smooth::new(0.02, sample_rate),
            send: Smooth::new(0.02, sample_rate),
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.line.clear(mem);
        self.time.fresh = true;
        self.tone.reset();
        self.tone.knob.set(0.55);
        self.feedback.reset();
        self.width.reset();
        self.send.reset();
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        self.time.set(samples(beats(p[0], -4, 2), ctx, 16.0));
        self.feedback.set(0.92 * p[1]);
        self.width.set(p[2]);
        self.send.set(p[3]);
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        let fb = self.feedback.next();
        let w = self.width.next();
        let send = self.send.next();
        self.time.tick();
        let y = [self.time.read(&self.line, mem, 0), self.time.read(&self.line, mem, 1)];
        let back = self.tone.run([y[1] * fb, y[0] * fb]);
        let mid = 0.5 * (x[0] + x[1]) * send;
        self.line.push(mem, [limit(mid + back[0]), limit(back[1])]);
        let (a, b) = (0.5 + 0.5 * w, 0.5 - 0.5 * w);
        [x[0] + a * y[0] + b * y[1], x[1] + b * y[0] + a * y[1]]
    }
}

/// Helix, after the DJM's: catches the sound and keeps repeating it on the beat. Hold at the top freezes the loop
/// (new sound stops entering); lower, it is an echo whose repeats turn round the stereo field a little each pass.
struct Helix {
    line: Line,
    time: Time,
    tone: Tone,
    hold: Smooth,
    spin: Smooth,
    send: Smooth,
    /// Frames caught since it was switched on: the first pass always records, whatever Hold says.
    caught: f32,
}

impl Helix {
    fn new(sample_rate: f32) -> Self {
        Self {
            line: Line::default(),
            time: Time::new(sample_rate),
            tone: Tone::new(sample_rate),
            hold: Smooth::new(0.05, sample_rate),
            spin: Smooth::new(0.05, sample_rate),
            send: Smooth::new(0.02, sample_rate),
            caught: 0.0,
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.line.clear(mem);
        self.time.fresh = true;
        self.tone.reset();
        self.hold.reset();
        self.spin.reset();
        self.send.reset();
        self.caught = 0.0;
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        self.time.set(samples(beats(p[0], -4, 0), ctx, 16.0));
        self.hold.set(p[1]);
        self.spin.set(p[2]);
        self.send.set(p[3]);
        // Frozen loops stay bright; open ones darken a touch each pass.
        self.tone.knob.set(lin(p[1], 0.42, 0.5));
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        let h = self.hold.next();
        let fb = lin(h, 0.6, 1.0);
        let first = self.caught < self.time.cur;
        self.caught += 1.0;
        let gain_in = if first { 1.0 } else { (2.5 * (1.0 - fb)).min(1.0) } * self.send.next();
        let (s, c) = (self.spin.next() * 0.25 * PI * (1.0 - h * 0.8)).sin_cos();
        self.time.tick();
        let y = [self.time.read(&self.line, mem, 0), self.time.read(&self.line, mem, 1)];
        let turned = [c * y[0] - s * y[1], s * y[0] + c * y[1]];
        let back = if h > 0.999 { turned } else { self.tone.run(turned) };
        self.line.push(mem, [limit(x[0] * gain_in + back[0] * fb), limit(x[1] * gain_in + back[1] * fb)]);
        [x[0] + y[0], x[1] + y[1]]
    }
}

/// Triplet Filter, after the DJM-A9's: a resonant low-pass swept down and back up on triplet beats, locked to the grid.
struct TripletFilter {
    svf: [Svf; 2],
    coef: Coef,
    phase: f32,
    step: f32,
    fresh: bool,
    depth: Smooth,
    res: Smooth,
    shape: f32,
    count: u32,
    sample_rate: f32,
}

impl TripletFilter {
    fn new(sample_rate: f32) -> Self {
        Self {
            svf: [Svf::default(); 2],
            coef: Coef::new(18_000.0, 0.707, sample_rate),
            phase: 0.0,
            step: 0.0,
            fresh: true,
            depth: Smooth::new(0.03, sample_rate),
            res: Smooth::new(0.03, sample_rate),
            shape: 0.0,
            count: 0,
            sample_rate,
        }
    }

    fn reset(&mut self) {
        self.svf = [Svf::default(); 2];
        self.phase = 0.0;
        self.fresh = true;
        self.depth.reset();
        self.res.reset();
        self.count = 0;
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        let cycle = beats(p[0], -2, 4) * TRIPLET;
        self.step = 1.0 / samples(cycle, ctx, 64.0);
        lock_to_beat(&mut self.phase, &mut self.step, &mut self.fresh, ctx.beat, cycle);
        self.depth.set(p[1]);
        self.res.set(p[2]);
        self.shape = p[3];
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let depth = self.depth.next();
        let res = self.res.next();
        if self.count == 0 {
            // Sine at 0, a falling saw at 1.
            let sine = 0.5 - 0.5 * (TAU * self.phase).cos();
            let u = sine + (self.phase - sine) * self.shape;
            let hz = 18_000.0 * (120.0f32 / 18_000.0).powf(depth * u);
            self.coef = Coef::new(hz, lin(res, 0.707, 6.0), self.sample_rate);
        }
        self.count = (self.count + 1) % 16;
        self.phase = (self.phase + self.step).fract();
        let makeup = 1.0 / (1.0 + 0.12 * lin(res, 0.0, 5.3));
        std::array::from_fn(|c| self.svf[c].run(&self.coef, x[c]).0 * makeup)
    }
}

/// Triplet Roll, after the DJM-A9's: repeats a slice two thirds of the beat switch long (1/24 to 2/3 beat), starting on
/// the next triplet of the grid, its seams faded over 3 ms.
struct TripletRoll {
    recorded: usize,
    slice: usize,
    pos: usize,
    fade: f32,
    wait: usize,
    waiting_set: bool,
}

impl TripletRoll {
    fn new() -> Self {
        Self { recorded: 0, slice: 1, pos: 0, fade: 1.0, wait: 0, waiting_set: false }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx, len: usize) {
        let b = beats(1.0 - p[0], -4, 0) * TRIPLET;
        self.slice = (samples(b, ctx, 64.0) as usize).min(len.saturating_sub(1).max(64));
        self.fade = 0.003 * ctx.sample_rate;
        if !self.waiting_set {
            self.waiting_set = true;
            if let Some(beat) = ctx.beat {
                let grid = f64::from(b.min(TRIPLET / 2.0));
                let to_next = (grid - beat.rem_euclid(grid)) % grid;
                self.wait = (to_next as f32 * ctx.beat_seconds * ctx.sample_rate) as usize;
            }
        }
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        if self.wait > 0 {
            self.wait -= 1;
            return x;
        }
        let n = frames(mem);
        if self.recorded < n {
            mem[self.recorded] = x[0];
            mem[n + self.recorded] = x[1];
            self.recorded += 1;
        }
        // The first pass plays as it records, so the seam is faded from the start.
        if self.pos >= self.slice {
            self.pos = 0;
        }
        let p = self.pos.min(self.recorded - 1);
        self.pos += 1;
        let env = (p as f32 / self.fade).min((self.slice - p) as f32 / self.fade).min(1.0);
        [mem[p] * env, mem[n + p] * env]
    }
}

/// Reverse, after rekordbox's Sliprev and Serato's: the music played backwards in slices of the beat switch's length,
/// locked to the grid. Two read heads half a slice apart, each under a raised-cosine window, sum to a seamless whole.
struct Reverse {
    line: Line,
    phase: f32,
    step: f32,
    fresh: bool,
    len: f32,
    mix: Smooth,
}

impl Reverse {
    fn new(sample_rate: f32) -> Self {
        Self {
            line: Line::default(),
            phase: 0.0,
            step: 0.0,
            fresh: true,
            len: 1.0,
            mix: Smooth::new(0.02, sample_rate),
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.line.clear(mem);
        self.phase = 0.0;
        self.fresh = true;
        self.mix.reset();
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx, n: usize) {
        let b = beats(p[0], -3, 1);
        self.len = samples(b, ctx, 256.0).min(n as f32 / 2.0 - 8.0);
        self.step = 1.0 / self.len;
        lock_to_beat(&mut self.phase, &mut self.step, &mut self.fresh, ctx.beat, b);
        self.mix.set(p[1]);
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        self.line.push(mem, x);
        let mix = self.mix.next();
        let mut y = [0.0; 2];
        for h in [self.phase, (self.phase + 0.5).fract()] {
            let w = hann(h);
            let d = 1.0 + 2.0 * h * self.len;
            for (c, v) in y.iter_mut().enumerate() {
                *v += w * self.line.read(mem, c, d);
            }
        }
        self.phase = (self.phase + self.step).fract();
        [x[0] + (y[0] - x[0]) * mix, x[1] + (y[1] - x[1]) * mix]
    }
}

/// Voices of the endless effects, an octave apart.
const VOICES: usize = 7;

/// Where an endless sweep is: `phase` 0..1 of one octave's climb, rising, falling or (triangle) up then down.
#[derive(Clone, Copy)]
struct Endless {
    phase: f32,
    step: f32,
    fresh: bool,
    mode: usize,
}

impl Endless {
    fn new() -> Self {
        Self { phase: 0.0, step: 0.0, fresh: true, mode: 0 }
    }

    /// One climb per `cycle` beats (the triangle climbs and falls in the same time).
    fn prepare(&mut self, cycle: f32, mode: usize, ctx: Ctx) {
        self.step = 1.0 / samples(cycle, ctx, 64.0);
        self.mode = mode;
        lock_to_beat(&mut self.phase, &mut self.step, &mut self.fresh, ctx.beat, cycle);
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        self.phase = (self.phase + self.step).fract();
        match self.mode {
            0 => self.phase,
            1 => 1.0 - self.phase,
            _ => 1.0 - (2.0 * self.phase - 1.0).abs(),
        }
    }

    /// Voice `i`'s place in the stack, 0..1 bottom to top, for a sweep position `u`.
    #[inline]
    fn place(u: f32, i: usize) -> f32 {
        ((i as f32 + u) / VOICES as f32).fract()
    }
}

/// Mobius, after the DJM-A9's: a Shepard tone, saw or triangle, that climbs (or falls) for ever in time with the beat:
/// octave-spaced voices under a raised-cosine window over the stack, so the top fades out as the bottom fades in. Its
/// level follows the music's, so it rides the mix and stops with it.
struct Mobius {
    sweep: Endless,
    osc: [f32; VOICES],
    level: Smooth,
    tri: Smooth,
    env: f32,
    attack: f32,
    release: f32,
    sample_rate: f32,
}

/// The Shepard tone's lowest voice, Hz.
const MOBIUS_LOW: f32 = 40.0;

/// PolyBLEP correction of a saw at phase `t` with step `dt` (Valimaki and Huovilainen, IEEE SPM 2007).
#[inline]
fn blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let t = t / dt;
        2.0 * t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}

impl Mobius {
    fn new(sample_rate: f32) -> Self {
        Self {
            sweep: Endless::new(),
            osc: std::array::from_fn(|i| i as f32 * 0.37 % 1.0),
            level: Smooth::new(0.03, sample_rate),
            tri: Smooth::new(0.03, sample_rate),
            env: 0.0,
            attack: 1.0 - (-1.0 / (0.01 * sample_rate)).exp(),
            release: 1.0 - (-1.0 / (0.25 * sample_rate)).exp(),
            sample_rate,
        }
    }

    fn reset(&mut self) {
        self.sweep.fresh = true;
        self.env = 0.0;
        self.level.reset();
        self.tri.reset();
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        let mode = if p[3] > 0.5 { 1 } else { 0 };
        self.sweep.prepare(beats(p[0], 0, 5), mode, ctx);
        self.level.set(p[1]);
        self.tri.set(if p[2] > 0.5 { 1.0 } else { 0.0 });
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let a = 0.5 * (x[0].abs() + x[1].abs());
        let k = if a > self.env { self.attack } else { self.release };
        self.env = flush(self.env + (a - self.env) * k);
        let u = self.sweep.tick();
        let tri = self.tri.next();
        let mut sum = 0.0;
        for (i, ph) in self.osc.iter_mut().enumerate() {
            let q = Endless::place(u, i);
            let dt = MOBIUS_LOW * (VOICES as f32 * q).exp2() / self.sample_rate;
            *ph = (*ph + dt).fract();
            let saw = 2.0 * *ph - 1.0 - blep(*ph, dt);
            let triangle = 1.0 - 4.0 * (*ph - 0.5).abs();
            sum += hann(q) * (saw + (triangle * 1.3 - saw) * tri);
        }
        let g = self.env * self.level.next() * 0.9 * 2.0 / VOICES as f32;
        [x[0] + sum * g, x[1] + sum * g]
    }
}

/// Barber Pole, after Serato's: an endless flanger whose notches climb (or fall) for ever on the beat, from
/// octave-spaced delay taps that cross-fade as each leaves the top of the range.
struct BarberPole {
    line: Line,
    sweep: Endless,
    depth: Smooth,
    feedback: Smooth,
    back: [f32; 2],
}

/// The barber pole's delay range: 16 ms at the bottom of the stack, an eighth of a millisecond at the top.
const POLE_LONGEST: f32 = 0.016;

impl BarberPole {
    fn new(sample_rate: f32) -> Self {
        Self {
            line: Line::default(),
            sweep: Endless::new(),
            depth: Smooth::new(0.03, sample_rate),
            feedback: Smooth::new(0.03, sample_rate),
            back: [0.0; 2],
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.line.clear(mem);
        self.sweep.fresh = true;
        self.depth.reset();
        self.feedback.reset();
        self.back = [0.0; 2];
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        let mode = if p[3] > 0.5 { 1 } else { 0 };
        self.sweep.prepare(beats(p[0], 0, 5), mode, ctx);
        self.depth.set(p[1]);
        self.feedback.set(0.75 * p[2]);
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2], sample_rate: f32) -> [f32; 2] {
        let fb = self.feedback.next();
        let depth = self.depth.next();
        self.line.push(mem, [soft(x[0] + self.back[0] * fb), soft(x[1] + self.back[1] * fb)]);
        let u = self.sweep.tick();
        let longest = POLE_LONGEST * sample_rate;
        let mut wet = [0.0; 2];
        for i in 0..VOICES {
            let q = Endless::place(u, i);
            let d = longest * (-(VOICES as f32) * q).exp2() + 1.0;
            let w = hann(q) * 2.0 / VOICES as f32;
            for (c, v) in wet.iter_mut().enumerate() {
                *v += w * self.line.read(mem, c, d);
            }
        }
        self.back = [flush(wet[0]), flush(wet[1])];
        let dry = 1.0 - 0.5 * depth;
        [x[0] * dry + wet[0] * 0.5 * depth, x[1] * dry + wet[1] * 0.5 * depth]
    }
}

/// Grains a granular effect overlaps.
const GRAINS: usize = 4;

#[derive(Clone, Copy, Default)]
struct Grain {
    /// Absolute frame it reads from, how far through it is, its length and speed, and its pan (-1..1).
    start: f64,
    t: f32,
    len: f32,
    speed: f32,
    pan: f32,
}

/// A tiny xorshift generator for grain placement.
#[derive(Clone, Copy)]
struct Rng(u32);

impl Rng {
    #[inline]
    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// Stretch, after rekordbox's Stretch and Traktor's Strrretch and Transpose Stretch: from the moment it is on, the
/// music slows down by up to eight times, granular so its pitch holds (or follows the Pitch knob for the tape sound).
struct Stretch {
    line: Line,
    written: f64,
    read: f64,
    grains: [Grain; 2],
    next_grain: f32,
    rate: Smooth,
    pitch: Smooth,
    grain: f32,
    mix: Smooth,
    fresh: bool,
}

impl Stretch {
    fn new(sample_rate: f32) -> Self {
        Self {
            line: Line::default(),
            written: 0.0,
            read: 0.0,
            grains: [Grain::default(); 2],
            next_grain: 0.0,
            rate: Smooth::new(0.1, sample_rate),
            pitch: Smooth::new(0.05, sample_rate),
            grain: 2048.0,
            mix: Smooth::new(0.02, sample_rate),
            fresh: true,
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.line.clear(mem);
        self.written = 0.0;
        self.read = 0.0;
        self.grains = [Grain::default(); 2];
        self.next_grain = 0.0;
        self.fresh = true;
        self.rate.reset();
        self.pitch.reset();
        self.mix.reset();
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        self.rate.set((-3.0 * p[0]).exp2());
        self.pitch.set(((p[1] - 0.5) * 24.0 / 12.0).exp2());
        self.grain = lin(p[2], 0.02, 0.15) * ctx.sample_rate;
        self.mix.set(p[3]);
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        self.line.push(mem, x);
        self.written += 1.0;
        let n = frames(mem) as f64;
        let rate = self.rate.next();
        let pitch = self.pitch.next();
        let mix = self.mix.next();
        if self.fresh {
            self.fresh = false;
            self.read = self.written;
        }
        self.read += f64::from(rate);
        self.next_grain -= 1.0;
        if self.next_grain <= 0.0 {
            self.next_grain = 0.5 * self.grain;
            let span = f64::from(self.grain * pitch.max(1.0)) + 8.0;
            // Too far behind the writing to read safely: jump back up to it.
            if self.written - self.read > n - span - 64.0 {
                self.read = self.written - span;
            }
            let start = self.read.min(self.written - span);
            let g = if self.grains[0].t >= self.grains[0].len { 0 } else { 1 };
            self.grains[g] = Grain { start, t: 0.0, len: self.grain, speed: pitch, pan: 0.0 };
        }
        let mut y = [0.0; 2];
        for g in &mut self.grains {
            if g.t >= g.len {
                continue;
            }
            let w = hann(g.t / g.len);
            let d = (self.written - (g.start + f64::from(g.t * g.speed))) as f32;
            for (c, v) in y.iter_mut().enumerate() {
                *v += w * self.line.read(mem, c, d);
            }
            g.t += 1.0;
        }
        [x[0] + (y[0] - x[0]) * mix, x[1] + (y[1] - x[1]) * mix]
    }
}

/// Freeze, after Traktor's Iceverb and Granu Phase: catches a slice of the beat switch's length once on, then holds it
/// as a cloud of overlapping grains at random places in it, spread in pitch and across the stereo field.
struct Freeze {
    line: Line,
    written: usize,
    window: usize,
    grains: [Grain; GRAINS],
    rng: Rng,
    grain: f32,
    spread: f32,
    mix: Smooth,
}

impl Freeze {
    fn new(sample_rate: f32) -> Self {
        Self {
            line: Line::default(),
            written: 0,
            window: 1,
            grains: [Grain::default(); GRAINS],
            rng: Rng(0x9e37_79b9),
            grain: 4096.0,
            spread: 0.3,
            mix: Smooth::new(0.02, sample_rate),
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.line.clear(mem);
        self.written = 0;
        self.grains = [Grain::default(); GRAINS];
        self.mix.reset();
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx, n: usize) {
        self.window = (samples(beats(p[0], -2, 1), ctx, 2048.0) as usize).min(n - 16);
        self.grain = lin(p[1], 0.03, 0.25) * ctx.sample_rate;
        self.spread = p[2];
        self.mix.set(p[3]);
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        if self.written < self.window {
            self.line.push(mem, x);
            self.written += 1;
        }
        let have = self.written as f32;
        let mix = self.mix.next() * (have / self.window as f32).min(1.0);
        let mut y = [0.0; 2];
        for (k, g) in self.grains.iter_mut().enumerate() {
            if g.t >= g.len {
                let len = self.grain.min(have / 2.0);
                if len < 64.0 {
                    continue;
                }
                let cents = (self.rng.next() - 0.5) * 2.0 * 30.0 * self.spread;
                let speed = (cents / 1200.0).exp2();
                let room = (have - len * speed - 4.0).max(0.0);
                // Each grain starts a quarter grain after the last so they overlap evenly.
                let t = if g.len == 0.0 { -(k as f32) * len / GRAINS as f32 } else { 0.0 };
                let pan = (self.rng.next() - 0.5) * 2.0 * self.spread;
                *g = Grain { start: f64::from(self.rng.next() * room), t, len, speed, pan };
            }
            if g.t >= 0.0 {
                let w = hann(g.t / g.len);
                let d = have - g.start as f32 - g.t * g.speed;
                let gains = [w * (1.0 - g.pan).min(1.0), w * (1.0 + g.pan).min(1.0)];
                for (c, v) in y.iter_mut().enumerate() {
                    *v += gains[c] * self.line.read(mem, c, d);
                }
            }
            g.t += 1.0;
        }
        // Four grains with raised-cosine windows: their sum averages about 1.22 times one.
        let y = [y[0] / 1.22, y[1] / 1.22];
        [x[0] + (y[0] - x[0]) * mix, x[1] + (y[1] - x[1]) * mix]
    }
}

/// Ring Mod, after Serato's and Traktor's: the music times a sine carrier from 20 Hz to 5 kHz, the right carrier up
/// to a quarter turn ahead for width, scaled back up to the dry's level.
struct RingMod {
    osc: [f32; 2],
    rot: [f32; 2],
    freq: Smooth,
    width: Smooth,
    mix: Smooth,
    count: u32,
    sample_rate: f32,
}

impl RingMod {
    fn new(sample_rate: f32) -> Self {
        Self {
            osc: [1.0, 0.0],
            rot: [1.0, 0.0],
            freq: Smooth::new(0.05, sample_rate),
            width: Smooth::new(0.05, sample_rate),
            mix: Smooth::new(0.02, sample_rate),
            count: 0,
            sample_rate,
        }
    }

    fn reset(&mut self) {
        self.osc = [1.0, 0.0];
        self.count = 0;
        self.freq.reset();
        self.width.reset();
        self.mix.reset();
    }

    fn prepare(&mut self, p: &Knobs) {
        self.freq.set(p[0]);
        self.mix.set(p[1]);
        self.width.set(p[2]);
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let f = self.freq.next();
        if self.count == 0 {
            let (s, c) = (TAU * log(f, 20.0, 5_000.0) / self.sample_rate).sin_cos();
            self.rot = [c, s];
            // Keep the carrier on the unit circle.
            let m = (self.osc[0] * self.osc[0] + self.osc[1] * self.osc[1]).sqrt().max(1e-6);
            self.osc = [self.osc[0] / m, self.osc[1] / m];
        }
        self.count = (self.count + 1) % 16;
        let [c, s] = self.osc;
        self.osc = [c * self.rot[0] - s * self.rot[1], c * self.rot[1] + s * self.rot[0]];
        let (ws, wc) = (self.width.next() * 0.5 * PI).sin_cos();
        let right = c * wc - s * ws;
        let mix = self.mix.next();
        let k = std::f32::consts::SQRT_2;
        [x[0] + (x[0] * c * k - x[0]) * mix, x[1] + (x[1] * right * k - x[1]) * mix]
    }
}

/// Vowel formants (F1, F2, F3 in Hz and their levels): a, e, i, o, u, after Peterson and Barney (JASA 1952).
const VOWELS: [[f32; 6]; 5] = [
    [730.0, 1090.0, 2440.0, 1.0, 0.5, 0.25],
    [530.0, 1840.0, 2480.0, 1.0, 0.45, 0.3],
    [270.0, 2290.0, 3010.0, 1.0, 0.3, 0.25],
    [570.0, 840.0, 2410.0, 1.0, 0.6, 0.15],
    [300.0, 870.0, 2240.0, 1.0, 0.4, 0.1],
];

/// Formant, after Traktor's Formant Filter: three resonant bands that speak a-e-i-o-u, swept by a beat-synced LFO
/// around the Vowel knob, level-matched to the dry.
struct Formant {
    bands: [[Svf; 3]; 2],
    coefs: [Coef; 3],
    gains: [f32; 3],
    phase: f32,
    step: f32,
    fresh: bool,
    vowel: Smooth,
    depth: Smooth,
    q: Smooth,
    mix: Smooth,
    matcher: Match,
    count: u32,
    sample_rate: f32,
}

impl Formant {
    fn new(sample_rate: f32) -> Self {
        Self {
            bands: [[Svf::default(); 3]; 2],
            coefs: [Coef::new(1000.0, 5.0, sample_rate); 3],
            gains: [1.0; 3],
            phase: 0.0,
            step: 0.0,
            fresh: true,
            vowel: Smooth::new(0.05, sample_rate),
            depth: Smooth::new(0.05, sample_rate),
            q: Smooth::new(0.05, sample_rate),
            mix: Smooth::new(0.02, sample_rate),
            matcher: Match::new(sample_rate),
            count: 0,
            sample_rate,
        }
    }

    fn reset(&mut self) {
        self.bands = [[Svf::default(); 3]; 2];
        self.phase = 0.0;
        self.fresh = true;
        self.count = 0;
        self.matcher.reset();
        for s in [&mut self.vowel, &mut self.depth, &mut self.q, &mut self.mix] {
            s.reset();
        }
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        let cycle = beats(p[0], -1, 4);
        self.step = 1.0 / samples(cycle, ctx, 64.0);
        lock_to_beat(&mut self.phase, &mut self.step, &mut self.fresh, ctx.beat, cycle);
        self.vowel.set(p[1]);
        self.depth.set(p[2]);
        self.q.set(lin(p[3], 3.0, 14.0));
        self.mix.set(p[4]);
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let vowel = self.vowel.next();
        let depth = self.depth.next();
        let q = self.q.next();
        let mix = self.mix.next();
        if self.count == 0 {
            let lfo = -(TAU * self.phase).cos();
            let v = ((vowel + 0.5 * depth * lfo).clamp(0.0, 1.0)) * 4.0;
            let i = (v as usize).min(3);
            let t = v - i as f32;
            let (a, b) = (&VOWELS[i], &VOWELS[i + 1]);
            for k in 0..3 {
                let hz = a[k] * (b[k] / a[k]).powf(t);
                self.coefs[k] = Coef::new(hz, q, self.sample_rate);
                self.gains[k] = a[k + 3] + (b[k + 3] - a[k + 3]) * t;
            }
        }
        self.count = (self.count + 1) % 16;
        self.phase = (self.phase + self.step).fract();
        let wet: [f32; 2] = std::array::from_fn(|c| {
            // Narrow bands pass less: about Q times less power, made up before the matcher trims the rest.
            q * (0..3).map(|k| self.bands[c][k].run(&self.coefs[k], x[c]).1 * self.gains[k]).sum::<f32>()
        });
        let wet = self.matcher.run(x, wet);
        [x[0] + (wet[0] - x[0]) * mix, x[1] + (wet[1] - x[1]) * mix]
    }
}

/// Peak Filter, after Traktor's: a resonant band boosted up to 18 dB over the dry and driven into a soft clipper, the
/// whole held at the dry's loudness so sweeping it never jumps out of the mix.
struct PeakFilter {
    bands: [Svf; 2],
    coef: Coef,
    freq: Smooth,
    res: Smooth,
    drive: Smooth,
    matcher: Match,
    count: u32,
    sample_rate: f32,
}

impl PeakFilter {
    fn new(sample_rate: f32) -> Self {
        Self {
            bands: [Svf::default(); 2],
            coef: Coef::new(1000.0, 1.0, sample_rate),
            freq: Smooth::new(0.03, sample_rate),
            res: Smooth::new(0.03, sample_rate),
            drive: Smooth::new(0.03, sample_rate),
            matcher: Match::new(sample_rate),
            count: 0,
            sample_rate,
        }
    }

    fn reset(&mut self) {
        self.bands = [Svf::default(); 2];
        self.matcher.reset();
        self.count = 0;
        self.freq.reset();
        self.res.reset();
        self.drive.reset();
    }

    fn prepare(&mut self, p: &Knobs) {
        self.freq.set(p[0]);
        self.res.set(p[1]);
        self.drive.set(p[2]);
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let f = self.freq.next();
        let res = self.res.next();
        let drive = self.drive.next();
        if self.count == 0 {
            self.coef = Coef::new(log(f, 40.0, 12_000.0), lin(res, 0.8, 10.0), self.sample_rate);
        }
        self.count = (self.count + 1) % 16;
        let boost = lin(res, 1.0, 7.0);
        let pre = lin(drive, 0.5, 4.0);
        let wet: [f32; 2] = std::array::from_fn(|c| {
            let band = self.bands[c].run(&self.coef, x[c]).1;
            soft((x[c] + boost * band) * pre / boost.sqrt())
        });
        self.matcher.run(x, wet)
    }
}

/// A bouncer's read head: frames into the slice (negative when idle), its level, and frames into its fade-out (negative
/// while it plays on).
#[derive(Clone, Copy)]
struct Head {
    t: f32,
    gain: f32,
    fading: f32,
}

impl Head {
    const OFF: Self = Self { t: -1.0, gain: 0.0, fading: -1.0 };
}

/// Bouncer, after Traktor's: catches the beat as it is switched on and plays its start again and again, closer and
/// closer like a ball coming to rest, each bounce quieter, the repeats cross-faded over 2 ms.
struct Bouncer {
    recorded: usize,
    interval: f32,
    first: f32,
    shortest: f32,
    curve: f32,
    decay: f32,
    gain: f32,
    until: f32,
    heads: [Head; 2],
    fade: f32,
    mix: Smooth,
}

impl Bouncer {
    fn new(sample_rate: f32) -> Self {
        Self {
            recorded: 0,
            interval: 0.0,
            first: 1.0,
            shortest: 64.0,
            curve: 0.8,
            decay: 1.0,
            gain: 1.0,
            until: 0.0,
            heads: [Head::OFF; 2],
            fade: 96.0,
            mix: Smooth::new(0.02, sample_rate),
        }
    }

    fn reset(&mut self) {
        self.recorded = 0;
        self.interval = 0.0;
        self.until = 0.0;
        self.gain = 1.0;
        self.heads = [Head::OFF; 2];
        self.mix.reset();
    }

    fn prepare(&mut self, p: &Knobs, ctx: Ctx, n: usize) {
        self.first = samples(beats(p[0], -3, 0), ctx, 256.0).min(n as f32 - 16.0);
        self.shortest = samples(1.0 / 64.0, ctx, 64.0);
        self.curve = lin(p[1], 0.55, 0.95);
        self.decay = lin(p[2], 0.6, 1.0);
        self.fade = 0.002 * ctx.sample_rate;
        self.mix.set(p[3]);
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        let n = frames(mem);
        if self.recorded < n.min((self.first + self.fade) as usize + 8) {
            mem[self.recorded] = x[0];
            mem[n + self.recorded] = x[1];
            self.recorded += 1;
        }
        let mix = self.mix.next();
        if self.interval == 0.0 {
            // The first beat plays live while it is caught.
            if (self.recorded as f32) < self.first {
                return x;
            }
            // The live sound carries on in a head that fades out under the first bounce.
            self.heads[0] = Head { t: (self.recorded - 1) as f32, gain: 1.0, fading: -1.0 };
            self.interval = self.first;
            self.until = 0.0;
        }
        self.until -= 1.0;
        if self.until <= 0.0 {
            self.interval = (self.interval * self.curve).max(self.shortest);
            self.until = self.interval;
            self.gain = (self.gain * self.decay).max(0.05);
            self.heads[1] = Head { fading: 0.0, ..self.heads[0] };
            self.heads[0] = Head { t: 0.0, gain: self.gain, fading: -1.0 };
        }
        let mut y = [0.0; 2];
        for h in &mut self.heads {
            if h.t < 0.0 {
                continue;
            }
            let i = (h.t as usize).min(self.recorded - 1);
            let fade_in = (h.t / self.fade).min(1.0);
            let fade_out = if h.fading < 0.0 { 1.0 } else { (1.0 - h.fading / self.fade).max(0.0) };
            let g = fade_in * fade_out * h.gain;
            y[0] += mem[i] * g;
            y[1] += mem[n + i] * g;
            h.t += 1.0;
            if h.fading >= 0.0 {
                h.fading += 1.0;
                if h.fading >= self.fade {
                    *h = Head::OFF;
                }
            }
        }
        [x[0] + (y[0] - x[0]) * mix, x[1] + (y[1] - x[1]) * mix]
    }
}

/// Wormhole, after Traktor's macro of that name: one Amount knob sends the music down a tunnel, high- (or low-) passed
/// ever harder into a dark, diffuse, near-endless space (two cross-coupled loops, each behind two Schroeder allpasses, as
/// in Dattorro's tank, AES 1997), the dry thinning out as the tunnel opens.
struct Wormhole {
    filters: [Svf; 2],
    coef: Coef,
    segs: [[Seg; 3]; 2],
    damp: [f32; 2],
    amount: Smooth,
    down: bool,
    count: u32,
    sample_rate: f32,
}

/// The tunnel's loop and allpass delays, in milliseconds, per channel.
const HOLE_DELAYS: [[f32; 3]; 2] = [[149.6, 4.77, 12.73], [125.0, 3.59, 9.31]];

/// A fixed delay in its own stretch of the lent memory.
#[derive(Clone, Copy, Default)]
struct Seg {
    start: usize,
    len: usize,
    pos: usize,
}

impl Seg {
    /// The oldest sample, `len` frames back.
    #[inline]
    fn out(&self, mem: &[f32]) -> f32 {
        mem[self.start + self.pos]
    }

    #[inline]
    fn put(&mut self, mem: &mut [f32], v: f32) {
        mem[self.start + self.pos] = v;
        self.pos = if self.pos + 1 == self.len { 0 } else { self.pos + 1 };
    }

    /// A Schroeder allpass through this delay.
    #[inline]
    fn allpass(&mut self, mem: &mut [f32], v: f32, g: f32) -> f32 {
        let z = self.out(mem);
        let w = v + g * z;
        self.put(mem, flush(w));
        z - g * w
    }
}

impl Wormhole {
    fn new(sample_rate: f32) -> Self {
        let mut start = 0;
        let segs = HOLE_DELAYS.map(|ch| {
            ch.map(|ms| {
                let len = (ms * sample_rate / 1000.0) as usize;
                let s = Seg { start, len, pos: 0 };
                start += len;
                s
            })
        });
        Self {
            filters: [Svf::default(); 2],
            coef: Coef::new(20.0, 0.707, sample_rate),
            segs,
            damp: [0.0; 2],
            amount: Smooth::new(0.05, sample_rate),
            down: false,
            count: 0,
            sample_rate,
        }
    }

    /// Frames of memory the tunnel takes.
    fn size(&self) -> usize {
        let last = self.segs[1][2];
        last.start + last.len
    }

    fn reset(&mut self, mem: &mut [f32]) {
        let n = self.size().min(mem.len());
        mem[..n].fill(0.0);
        for s in self.segs.iter_mut().flatten() {
            s.pos = 0;
        }
        self.filters = [Svf::default(); 2];
        self.damp = [0.0; 2];
        self.amount.reset();
        self.count = 0;
    }

    fn prepare(&mut self, p: &Knobs) {
        self.amount.set(p[0]);
        self.down = p[1] > 0.5;
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        if mem.len() < self.size() {
            return x;
        }
        let a = self.amount.next();
        if self.count == 0 {
            let hz = if self.down { log(a, 18_000.0, 300.0) } else { log(a, 20.0, 3_000.0) };
            self.coef = Coef::new(hz, lin(a, 0.707, 2.5), self.sample_rate);
        }
        self.count = (self.count + 1) % 16;
        let filtered: [f32; 2] = std::array::from_fn(|c| {
            let (lp, _, hp) = self.filters[c].run(&self.coef, x[c]);
            if self.down { lp } else { hp }
        });
        let fb = lin(a.sqrt(), 0.8, 0.97);
        let tank = [self.segs[0][0].out(mem), self.segs[1][0].out(mem)];
        for c in 0..2 {
            self.damp[c] = flush(self.damp[c] + (tank[1 - c] - self.damp[c]) * 0.4);
            let mut v = filtered[c] * a * 2.0 + self.damp[c] * fb;
            v = self.segs[c][1].allpass(mem, v, 0.6);
            v = self.segs[c][2].allpass(mem, v, 0.5);
            self.segs[c][0].put(mem, limit(v));
        }
        let dry = 1.0 - 0.85 * a;
        let wet = 0.3 * a;
        [x[0] * dry + filtered[0] * wet + tank[0] * a, x[1] * dry + filtered[1] * wet + tank[1] * a]
    }
}

/// Every added effect's state; one is in use at a time.
pub(super) struct Added {
    delay: Delay,
    ping_pong: PingPong,
    helix: Helix,
    triplet_filter: TripletFilter,
    triplet_roll: TripletRoll,
    reverse: Reverse,
    mobius: Mobius,
    barber_pole: BarberPole,
    stretch: Stretch,
    freeze: Freeze,
    ring_mod: RingMod,
    formant: Formant,
    peak_filter: PeakFilter,
    bouncer: Bouncer,
    wormhole: Wormhole,
    sample_rate: f32,
}

impl Added {
    pub(super) fn new(sample_rate: f32) -> Self {
        Self {
            delay: Delay::new(sample_rate),
            ping_pong: PingPong::new(sample_rate),
            helix: Helix::new(sample_rate),
            triplet_filter: TripletFilter::new(sample_rate),
            triplet_roll: TripletRoll::new(),
            reverse: Reverse::new(sample_rate),
            mobius: Mobius::new(sample_rate),
            barber_pole: BarberPole::new(sample_rate),
            stretch: Stretch::new(sample_rate),
            freeze: Freeze::new(sample_rate),
            ring_mod: RingMod::new(sample_rate),
            formant: Formant::new(sample_rate),
            peak_filter: PeakFilter::new(sample_rate),
            bouncer: Bouncer::new(sample_rate),
            wormhole: Wormhole::new(sample_rate),
            sample_rate,
        }
    }

    pub(super) fn reset(&mut self, kind: Kind, mem: &mut [f32]) {
        match kind {
            Kind::Delay => self.delay.reset(mem),
            Kind::PingPong => self.ping_pong.reset(mem),
            Kind::Helix => self.helix.reset(mem),
            Kind::TripletFilter => self.triplet_filter.reset(),
            Kind::TripletRoll => self.triplet_roll.reset(),
            Kind::Reverse => self.reverse.reset(mem),
            Kind::Mobius => self.mobius.reset(),
            Kind::BarberPole => self.barber_pole.reset(mem),
            Kind::Stretch => self.stretch.reset(mem),
            Kind::Freeze => self.freeze.reset(mem),
            Kind::RingMod => self.ring_mod.reset(),
            Kind::Formant => self.formant.reset(),
            Kind::PeakFilter => self.peak_filter.reset(),
            Kind::Bouncer => self.bouncer.reset(),
            Kind::Wormhole => self.wormhole.reset(mem),
            _ => {}
        }
    }

    pub(super) fn prepare(&mut self, kind: Kind, p: &Knobs, ctx: Ctx, mem: &[f32]) {
        let n = frames(mem).max(1024);
        match kind {
            Kind::Delay => self.delay.prepare(p, ctx),
            Kind::PingPong => self.ping_pong.prepare(p, ctx),
            Kind::Helix => self.helix.prepare(p, ctx),
            Kind::TripletFilter => self.triplet_filter.prepare(p, ctx),
            Kind::TripletRoll => self.triplet_roll.prepare(p, ctx, n),
            Kind::Reverse => self.reverse.prepare(p, ctx, n),
            Kind::Mobius => self.mobius.prepare(p, ctx),
            Kind::BarberPole => self.barber_pole.prepare(p, ctx),
            Kind::Stretch => self.stretch.prepare(p, ctx),
            Kind::Freeze => self.freeze.prepare(p, ctx, n),
            Kind::RingMod => self.ring_mod.prepare(p),
            Kind::Formant => self.formant.prepare(p, ctx),
            Kind::PeakFilter => self.peak_filter.prepare(p),
            Kind::Bouncer => self.bouncer.prepare(p, ctx, n),
            Kind::Wormhole => self.wormhole.prepare(p),
            _ => {}
        }
    }

    #[inline]
    pub(super) fn process(&mut self, kind: Kind, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        // With no memory lent the memory-bound effects play dry.
        if mem.len() < 2048 && memory(kind) {
            return x;
        }
        match kind {
            Kind::Delay => self.delay.process(mem, x),
            Kind::PingPong => self.ping_pong.process(mem, x),
            Kind::Helix => self.helix.process(mem, x),
            Kind::TripletFilter => self.triplet_filter.process(x),
            Kind::TripletRoll => self.triplet_roll.process(mem, x),
            Kind::Reverse => self.reverse.process(mem, x),
            Kind::Mobius => self.mobius.process(x),
            Kind::BarberPole => self.barber_pole.process(mem, x, self.sample_rate),
            Kind::Stretch => self.stretch.process(mem, x),
            Kind::Freeze => self.freeze.process(mem, x),
            Kind::RingMod => self.ring_mod.process(x),
            Kind::Formant => self.formant.process(x),
            Kind::PeakFilter => self.peak_filter.process(x),
            Kind::Bouncer => self.bouncer.process(mem, x),
            Kind::Wormhole => self.wormhole.process(mem, x),
            _ => x,
        }
    }
}

/// Whether an added effect needs the pool's long buffer.
pub(super) fn memory(kind: Kind) -> bool {
    !matches!(kind, Kind::TripletFilter | Kind::Mobius | Kind::RingMod | Kind::Formant | Kind::PeakFilter)
}

/// An added effect's beat-synced time knob, as `super::time_parameter` gives it.
pub(super) fn time_parameter(kind: Kind) -> Option<(usize, i32, i32, bool)> {
    match kind {
        Kind::Delay | Kind::PingPong => Some((0, -4, 2, false)),
        Kind::Helix => Some((0, -4, 0, false)),
        Kind::TripletFilter => Some((0, -2, 4, false)),
        Kind::TripletRoll => Some((0, -4, 0, true)),
        Kind::Reverse => Some((0, -3, 1, false)),
        Kind::Mobius | Kind::BarberPole => Some((0, 0, 5, false)),
        Kind::Formant => Some((0, -1, 4, false)),
        Kind::Freeze => Some((0, -2, 1, false)),
        Kind::Bouncer => Some((0, -3, 0, false)),
        _ => None,
    }
}

/// What the meta knob drives on an added effect: subtle at 0, strong at 1.
pub(super) fn link(kind: Kind, meta: f64) -> [Option<f64>; MAX_PARAMETERS] {
    let mut p = [None; MAX_PARAMETERS];
    let k = match kind {
        Kind::PingPong => 3,
        Kind::Delay | Kind::Helix | Kind::TripletFilter | Kind::Reverse | Kind::Mobius | Kind::BarberPole => 1,
        Kind::RingMod | Kind::PeakFilter => 1,
        Kind::Stretch | Kind::Wormhole => 0,
        Kind::Freeze => 3,
        Kind::Formant => 4,
        _ => return p,
    };
    p[k] = Some(meta);
    p
}

#[cfg(test)]
mod tests;
