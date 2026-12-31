//! Distortion of every kind. What bends the sound runs at four times the rate, so its overtones do not fold back.

use super::kit::{Glide, Late, Line, Over, Pole, Split, bend, blend, follow, mix};
use super::{Block, Effect, MOST, store};
use crate::dsp::{Biquad, Noise, Shape, Svf, coef, db_to_gain, fast_sin};
use crate::param::{Desc, desc};

/// Both sides through their own gain.
fn scale(l: &mut [f32], r: &mut [f32], gain: f32, glide: &mut Glide) {
    let g = glide.to(gain, l.len());
    for (i, (l, r)) in l.iter_mut().zip(r).enumerate() {
        *l *= g.at(i);
        *r *= g.at(i);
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
    over: Over,
    dry: Late,
    tone: Biquad,
    drive: Glide,
    wet: Glide,
    out: Glide,
}

impl Distortion {
    pub fn new(rate: f32) -> Self {
        let mut d = Self {
            rate,
            p: DRIVE_PARAMS.map(|d| d.default),
            over: Over::new(),
            dry: Late::new(Over::LATENCY),
            tone: Biquad::default(),
            drive: Glide::default(),
            wet: Glide::default(),
            out: Glide::default(),
        };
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
        let [drive, shape, _, wet, out] = self.p;
        let (n, shape) = (b.left.len(), shape.round() as u32);
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        if shape == 3 {
            // Steps are meant to be rough: at the sound's own rate.
            let steps = (12.0 - drive / 4.8).exp2();
            for x in b.left.iter_mut().chain(b.right.iter_mut()) {
                *x = (*x * steps).round() / steps;
            }
        } else {
            scale(b.left, b.right, db_to_gain(drive), &mut self.drive);
        }
        for (ch, x) in [&mut *b.left, &mut *b.right].into_iter().enumerate() {
            self.over.run(ch, x, |x| match shape {
                1 => x.iter_mut().for_each(|x| *x = x.clamp(-1.0, 1.0)),
                2 => x.iter_mut().for_each(|x| *x = fast_sin(*x * 0.25)),
                // The steps go by as they are, but for what another shape left on its way through, far over full
                // level: turned to this one with the drive up, that would come out as it stands.
                3 => x.iter_mut().for_each(|x| *x = x.clamp(-1.0, 1.0)),
                _ => x.iter_mut().for_each(|x| *x = bend(*x)),
            });
        }
        self.tone.process(b.left, b.right);
        let wet = self.wet.to(wet, n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
        scale(b.left, b.right, db_to_gain(out), &mut self.out);
    }

    fn reset(&mut self) {
        self.over.clear();
        self.dry.clear();
        self.tone.reset();
    }

    fn latency(&self) -> usize {
        Over::LATENCY
    }

    fn tail(&self) -> usize {
        1000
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
    over: Over,
    dry: Late,
    drive: Glide,
    wet: Glide,
}

impl Clipper {
    pub fn new(_rate: f32) -> Self {
        Self {
            p: CLIP_PARAMS.map(|d| d.default),
            over: Over::new(),
            dry: Late::new(Over::LATENCY),
            drive: Glide::default(),
            wet: Glide::default(),
        }
    }
}

/// `x` bent into +-1, straight up to `1 - knee`.
#[inline]
fn soft_clip(x: f32, knee: f32) -> f32 {
    let (a, k) = (x.abs(), knee.max(1e-3));
    let t = 1.0 - k;
    let bent = t + k * bend((a - t).max(0.0) / k);
    if a <= t { x } else { bent.copysign(x) }
}

impl Effect for Clipper {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &CLIP_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [drive, ceiling, knee, wet] = self.p;
        let (n, c) = (b.left.len(), db_to_gain(ceiling));
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        scale(b.left, b.right, db_to_gain(drive) / c, &mut self.drive);
        let wet = self.wet.to(wet, n);
        for (ch, x) in [b.left, b.right].into_iter().enumerate() {
            self.over.run(ch, x, |x| x.iter_mut().for_each(|x| *x = soft_clip(*x, knee) * c));
            blend(x, &dry[ch], wet);
            // Coming back down the rate rounds corners up a little; the ceiling holds all the same.
            x.iter_mut().for_each(|x| *x = x.clamp(-c, c));
        }
    }

    fn reset(&mut self) {
        self.over.clear();
        self.dry.clear();
    }

    fn latency(&self) -> usize {
        Over::LATENCY
    }

    fn tail(&self) -> usize {
        2 * Over::LATENCY
    }
}

pub const AIR_PARAMS: [Desc; 5] = [
    desc("Freq", 2000.0, 16_000.0, 6000.0),
    desc("Shine", 0.0, 1.0, 0.4),
    desc("Even", 0.0, 1.0, 0.5),
    desc("High gain", 0.0, 12.0, 2.0),
    desc("Output", -24.0, 6.0, 0.0),
];

/// Air on top: new overtones made from the highs, as much from a quiet sound as from a loud one, and a high shelf.
#[derive(Debug)]
pub struct Air {
    rate: f32,
    p: [f32; 5],
    high: Svf,
    /// Keeps only what is new and over the frequency.
    after: Svf,
    shelf: Biquad,
    env: f32,
    over: Over,
    dry: Late,
    shine: Glide,
    out: Glide,
}

impl Air {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: AIR_PARAMS.map(|d| d.default),
            high: Svf::default(),
            after: Svf::default(),
            shelf: Biquad::default(),
            env: 0.0,
            over: Over::new(),
            dry: Late::new(Over::LATENCY),
            shine: Glide::default(),
            out: Glide::default(),
        }
    }
}

impl Effect for Air {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &AIR_PARAMS, i, v) {
            match i {
                0 => {
                    self.high.set(self.p[0], 0.3, self.rate);
                    self.after.set(self.p[0], 0.3, self.rate);
                    self.shelf.set(Shape::HighShelf, self.p[0], 0.707, self.p[3], self.rate);
                }
                3 => self.shelf.set(Shape::HighShelf, self.p[0], 0.707, self.p[3], self.rate),
                _ => {}
            }
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [_, shine, even, _, out] = self.p;
        let n = b.left.len();
        let (mut hl, mut hr, mut env) = ([0.0; MOST], [0.0; MOST], [0.0; MOST]);
        hl[..n].copy_from_slice(b.left);
        hr[..n].copy_from_slice(b.right);
        self.high.process(&mut hl[..n], &mut hr[..n], |o| o.high);
        let fall = coef(40.0, self.rate);
        for i in 0..n {
            // Up at once, so nothing below is over full level.
            self.env = follow(self.env, hl[i].abs().max(hr[i].abs()), 0.0, fall);
            env[i] = self.env + 1e-5;
        }
        // Brought to full level, so the shape bends it the same however quiet it was.
        for (ch, h) in [&mut hl[..n], &mut hr[..n]].into_iter().enumerate() {
            h.iter_mut().zip(&env).for_each(|(h, e)| *h /= e);
            self.over.run(ch, h, |x| {
                for x in x.iter_mut() {
                    let odd = bend(3.0 * *x) - *x;
                    *x = mix(odd, *x * *x - 0.5, even);
                }
            });
            h.iter_mut().zip(&env).for_each(|(h, e)| *h *= e);
        }
        self.after.process(&mut hl[..n], &mut hr[..n], |o| o.high);
        let shine = self.shine.to(shine, n);
        for (ch, (x, h)) in [&mut *b.left, &mut *b.right].into_iter().zip([&hl, &hr]).enumerate() {
            let mut dry = [0.0; MOST];
            self.dry.run(ch, x, &mut dry);
            for (i, x) in x.iter_mut().enumerate() {
                *x = dry[i] + h[i] * shine.at(i);
            }
        }
        if !self.shelf.passes() {
            self.shelf.process(b.left, b.right);
        }
        scale(b.left, b.right, db_to_gain(out), &mut self.out);
    }

    fn reset(&mut self) {
        self.high.reset();
        self.after.reset();
        self.shelf.reset();
        self.over.clear();
        self.dry.clear();
        self.env = 0.0;
    }

    fn latency(&self) -> usize {
        Over::LATENCY
    }

    fn tail(&self) -> usize {
        2000
    }
}

pub const BASS_PARAMS: [Desc; 6] = [
    desc("Freq", 40.0, 250.0, 90.0),
    desc("Low gain", 0.0, 18.0, 4.0),
    desc("Sub", 0.0, 1.0, 0.0),
    desc("Overtones", 0.0, 1.0, 0.25),
    desc("Bass in the middle", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 6.0, 0.0),
];

/// More bass three ways: louder lows, a note an octave under them, and overtones that let small speakers tell the
/// bass is there.
#[derive(Debug)]
pub struct Bass {
    rate: f32,
    p: [f32; 6],
    split: Split,
    shelf: Biquad,
    /// Whether the octave-down wave is on its upper or lower half, turned over once a cycle of the bass.
    flip: f32,
    last: f32,
    sub: Split,
    env: f32,
    band: [Svf; 2],
    out: Glide,
}

impl Bass {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: BASS_PARAMS.map(|d| d.default),
            split: Split::default(),
            shelf: Biquad::default(),
            flip: 1.0,
            last: 0.0,
            sub: Split::default(),
            env: 0.0,
            band: [Svf::default(); 2],
            out: Glide::default(),
        }
    }
}

impl Effect for Bass {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &BASS_PARAMS, i, v) && i < 2 {
            let f = self.p[0];
            self.split.set(f * 1.5, self.rate);
            self.sub.set(f, self.rate);
            self.shelf.set(Shape::LowShelf, f, 0.707, self.p[1], self.rate);
            self.band[0].set(f * 1.5, 0.3, self.rate);
            self.band[1].set(f * 10.0, 0.3, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [_, _, sub, overtones, middle, out] = self.p;
        let n = b.left.len();
        let mut more = [0.0; MOST];
        let (a, r) = (coef(3.0, self.rate), coef(80.0, self.rate));
        for i in 0..n {
            let (low, high) = self.split.run([b.left[i], b.right[i]]);
            let m = 0.5 * (low[0] + low[1]);
            // Turned over at every other rise through zero: half the frequency, as loud as the bass itself.
            if self.last <= 0.0 && m > 0.0 {
                self.flip = -self.flip;
            }
            self.last = m;
            let under = self.sub.run([m * self.flip, 0.0]).0[0] * sub * 1.5;
            self.env = follow(self.env, m.abs(), a, r);
            let u = m / (self.env + 1e-4);
            // Bent both ways for overtones of every number, at the bass's own level.
            let bent = (u.abs() - 0.6 + 0.6 * bend(4.0 * u)) * self.env;
            let [low_cut, high_cut] = &mut self.band;
            let h = high_cut.run(0, low_cut.run(0, bent).high).low * overtones * 1.5;
            more[i] = under + h;
            if middle >= 0.5 {
                (b.left[i], b.right[i]) = (m + high[0], m + high[1]);
            } else {
                (b.left[i], b.right[i]) = (low[0] + high[0], low[1] + high[1]);
            }
        }
        if !self.shelf.passes() {
            self.shelf.process(b.left, b.right);
        }
        for ((l, r), m) in b.left.iter_mut().zip(b.right.iter_mut()).zip(more) {
            *l += m;
            *r += m;
        }
        scale(b.left, b.right, db_to_gain(out), &mut self.out);
    }

    fn reset(&mut self) {
        self.split.clear();
        self.sub.clear();
        self.shelf.reset();
        self.band.iter_mut().for_each(Svf::reset);
        (self.flip, self.last, self.env) = (1.0, 0.0, 0.0);
    }

    fn tail(&self) -> usize {
        9600
    }
}

pub const CRUSH_PARAMS: [Desc; 6] = [
    desc("Bits", 1.0, 16.0, 8.0),
    desc("Rate", 200.0, 48_000.0, 11_025.0),
    desc("Jitter", 0.0, 1.0, 0.0),
    desc("Dither", 0.0, 1.0, 0.0),
    desc("Smooth", 0.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// An old sampler's sound: few bits and a low rate, with an unsteady clock if wanted.
#[derive(Debug)]
pub struct Crush {
    rate: f32,
    p: [f32; 6],
    phase: f32,
    step: f32,
    held: [f32; 2],
    noise: Noise,
    before: Svf,
    after: Svf,
    wet: Glide,
}

impl Crush {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: CRUSH_PARAMS.map(|d| d.default),
            phase: 1.0,
            step: 1.0,
            held: [0.0; 2],
            noise: Noise::default(),
            before: Svf::default(),
            after: Svf::default(),
            wet: Glide::default(),
        }
    }
}

impl Effect for Crush {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &CRUSH_PARAMS, i, v) && i == 1 {
            let top = (self.p[1] * 0.45).min(self.rate * 0.45);
            // Filters that take a jump of Rate in their stride, as flat in their pass band as can be.
            self.before.set(top, 0.296, self.rate);
            self.after.set(top, 0.296, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [bits, rate, jitter, dither, smooth, wet] = self.p;
        let n = b.left.len();
        let mut dry = [[0.0; MOST]; 2];
        dry[0][..n].copy_from_slice(b.left);
        dry[1][..n].copy_from_slice(b.right);
        let smooth = smooth >= 0.5;
        if smooth {
            self.before.process(b.left, b.right, |o| o.low);
        }
        let (steps, step) = ((bits - 1.0).exp2(), (rate / self.rate).min(1.0));
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            self.phase += self.step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
                self.step = (step * (1.0 + jitter * 0.9 * self.noise.white())).min(1.0);
                let d = if dither >= 0.5 { 0.5 * (self.noise.white() + self.noise.white()) } else { 0.0 };
                self.held = [*l, *r].map(|x| ((x * steps + d).round() / steps).clamp(-1.0, 1.0));
            }
            [*l, *r] = self.held;
        }
        if smooth {
            self.after.process(b.left, b.right, |o| o.low);
        }
        let wet = self.wet.to(wet, n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
    }

    fn reset(&mut self) {
        (self.phase, self.step, self.held) = (1.0, 1.0, [0.0; 2]);
        self.before.reset();
        self.after.reset();
    }

    fn tail(&self) -> usize {
        // Dither is a sound of its own.
        if self.p[3] >= 0.5 { usize::MAX } else { 1000 }
    }
}

pub const TAPE_PARAMS: [Desc; 8] = [
    desc("Drive", 0.0, 24.0, 6.0),
    desc("Low gain", 0.0, 6.0, 1.5),
    desc("Age", 0.0, 1.0, 0.25),
    desc("Wow", 0.0, 1.0, 0.15),
    desc("Flutter", 0.0, 1.0, 0.1),
    desc("Hiss", 0.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 6.0, -1.0),
];

/// How far wow and flutter move the tape at most, in seconds, and the room left for both.
const WOW: f32 = 0.004;
const FLUTTER: f32 = 0.000_25;

/// A tape machine: highs saturate first, the head lifts the lows, speed drifts, age dulls it and adds hiss.
#[derive(Debug)]
pub struct Tape {
    rate: f32,
    p: [f32; 8],
    /// Highs lifted into the tape and put back after it.
    lift: Biquad,
    lower: Biquad,
    over: Over,
    direct: Pole,
    bump: Biquad,
    dull: Biquad,
    line: Line,
    /// The frames the tape runs behind when its speed is steady.
    behind: usize,
    dry: Late,
    phase: [f32; 3],
    drift: Glide,
    noise: Noise,
    hiss: Pole,
    drive: Glide,
    wet: Glide,
    out: Glide,
}

impl Tape {
    pub fn new(rate: f32) -> Self {
        let behind = ((WOW + FLUTTER) * rate).ceil() as usize + 2;
        let mut t = Self {
            rate,
            p: TAPE_PARAMS.map(|d| d.default),
            lift: Biquad::default(),
            lower: Biquad::default(),
            over: Over::new(),
            direct: Pole::default(),
            bump: Biquad::default(),
            dull: Biquad::default(),
            line: Line::new(2 * behind + 4),
            behind,
            dry: Late::new(behind + Over::LATENCY),
            phase: [0.0; 3],
            drift: Glide::default(),
            noise: Noise::default(),
            hiss: Pole::default(),
            drive: Glide::default(),
            wet: Glide::default(),
            out: Glide::default(),
        };
        t.lift.set(Shape::HighShelf, 4000.0, 0.6, 6.0, rate);
        t.lower.set(Shape::HighShelf, 4000.0, 0.6, -6.0, rate);
        t.direct.set(12.0, rate);
        t.hiss.set(6000.0, rate);
        t
    }
}

impl Effect for Tape {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &TAPE_PARAMS, i, v) {
            match i {
                1 => self.bump.set(Shape::Peak, 80.0, 0.8, self.p[1], self.rate),
                2 => self.dull.set(Shape::LowPass, 20_000.0 * 0.2f32.powf(self.p[2]), 0.6, 0.0, self.rate),
                _ => {}
            }
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [drive, _, _, wow, flutter, hiss, wet, out] = self.p;
        let n = b.left.len();
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        self.lift.process(b.left, b.right);
        // Louder in, and half of that taken back out, so Drive adds more grit than level.
        let k = db_to_gain(drive);
        scale(b.left, b.right, k, &mut self.drive);
        let (bias, back) = (0.12, k.powf(-0.6));
        for (ch, x) in [&mut *b.left, &mut *b.right].into_iter().enumerate() {
            self.over.run(ch, x, |x| x.iter_mut().for_each(|x| *x = bend(*x * 0.8 + bias) * 1.25 * back));
        }
        self.lower.process(b.left, b.right);
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            [*l, *r] = self.direct.high([*l, *r]);
        }
        self.bump.process(b.left, b.right);
        self.dull.process(b.left, b.right);
        let (wow, flutter) = (wow * WOW * self.rate * 0.5, flutter * FLUTTER * self.rate);
        // Two slow waves that never line up the same way twice, and a quick one, all slow beside a block.
        for (p, hz) in self.phase.iter_mut().zip([0.55, 0.83, 7.3]) {
            *p = (*p + hz * n as f32 / self.rate).fract();
        }
        let [a, c, e] = self.phase.map(fast_sin);
        let d = self.drift.to(self.behind as f32 + wow * (a + c) + flutter * e, n);
        for i in 0..n {
            self.line.push([b.left[i], b.right[i]]);
            (b.left[i], b.right[i]) = (self.line.read(0, d.at(i)), self.line.read(1, d.at(i)));
        }
        if hiss > 0.0 {
            let level = hiss * hiss * 0.02;
            for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
                let h = self.hiss.high([self.noise.white(), self.noise.white()]);
                *l += h[0] * level;
                *r += h[1] * level;
            }
        }
        let wet = self.wet.to(wet, n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
        scale(b.left, b.right, db_to_gain(out), &mut self.out);
    }

    fn reset(&mut self) {
        for f in [&mut self.lift, &mut self.lower, &mut self.bump, &mut self.dull] {
            f.reset();
        }
        self.over.clear();
        self.direct.clear();
        self.line.clear();
        self.dry.clear();
    }

    fn latency(&self) -> usize {
        self.behind + Over::LATENCY
    }

    fn tail(&self) -> usize {
        if self.p[5] > 0.0 { usize::MAX } else { 6000 }
    }
}

pub const AMP_PARAMS: [Desc; 9] = [
    desc("Voice", 0.0, 3.0, 1.0),
    desc("Gain", 0.0, 1.0, 0.5),
    desc("Low gain", -12.0, 12.0, 0.0),
    desc("Mid gain", -12.0, 12.0, 0.0),
    desc("High gain", -12.0, 12.0, 0.0),
    desc("Presence", 0.0, 1.0, 0.3),
    desc("Speaker", 0.0, 4.0, 3.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 12.0, 0.0),
];

pub const AMP_VOICES: [&str; 4] = ["Clean", "Crunch", "Lead", "Bass"];
pub const SPEAKERS: [&str; 5] = ["None", "Small", "Open", "Stack", "Bass"];

/// Each voice: the lows cut before it, its first and second stage's gain in dB at full Gain, and how lopsided it is.
const VOICES: [(f32, f32, f32, f32); 4] =
    [(60.0, 18.0, 0.0, 0.1), (110.0, 34.0, 8.0, 0.25), (160.0, 46.0, 18.0, 0.3), (30.0, 26.0, 4.0, 0.15)];

/// Each speaker: where its lows end, a bump and a dip (frequency, gain, Q), its bite, and where its highs end.
type Cone = (f32, (f32, f32, f32), (f32, f32, f32), (f32, f32, f32), f32);
const CONES: [Cone; 4] = [
    (140.0, (260.0, 4.0, 1.2), (700.0, -3.0, 1.0), (2800.0, 5.0, 1.5), 5200.0),
    (85.0, (120.0, 3.0, 1.0), (450.0, -4.0, 0.9), (2600.0, 4.0, 1.3), 5600.0),
    (75.0, (110.0, 5.0, 1.1), (500.0, -5.0, 0.8), (3100.0, 6.0, 1.4), 4700.0),
    (40.0, (75.0, 4.0, 1.0), (650.0, -4.0, 0.8), (1900.0, 3.0, 1.2), 3600.0),
];

/// A guitar or bass amplifier: two valve stages, a tone stack and a speaker.
#[derive(Debug)]
pub struct Amp {
    rate: f32,
    p: [f32; 9],
    tight: Biquad,
    over: Over,
    /// Between the stages: takes the first one's lean back out, at the oversampled rate.
    centre: [f32; 2],
    tone: [Biquad; 4],
    cone: [Biquad; 6],
    dry: Late,
    drive: Glide,
    wet: Glide,
    out: Glide,
}

impl Amp {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: AMP_PARAMS.map(|d| d.default),
            tight: Biquad::default(),
            over: Over::new(),
            centre: [0.0; 2],
            tone: [Biquad::default(); 4],
            cone: [Biquad::default(); 6],
            dry: Late::new(Over::LATENCY),
            drive: Glide::default(),
            wet: Glide::default(),
            out: Glide::default(),
        }
    }

    fn tune(&mut self) {
        let (p, r) = (self.p, self.rate);
        let bass = p[0].round() as usize == 3;
        self.tight.set(Shape::HighPass, VOICES[p[0].round() as usize].0, 0.707, 0.0, r);
        self.tone[0].set(Shape::LowShelf, if bass { 80.0 } else { 140.0 }, 0.7, p[2], r);
        self.tone[1].set(Shape::Peak, if bass { 500.0 } else { 700.0 }, 0.7, p[3], r);
        self.tone[2].set(Shape::HighShelf, if bass { 1800.0 } else { 2400.0 }, 0.7, p[4], r);
        self.tone[3].set(Shape::Peak, 3800.0, 0.9, p[5] * 9.0, r);
        if let Some(&(low, bump, dip, bite, high)) = (p[6].round() as usize).checked_sub(1).map(|k| &CONES[k]) {
            self.cone[0].set(Shape::HighPass, low, 0.9, 0.0, r);
            for (c, (f, g, q)) in self.cone[1..4].iter_mut().zip([bump, dip, bite]) {
                c.set(Shape::Peak, f, q, g, r);
            }
            self.cone[4].set(Shape::LowPass, high, 1.1, 0.0, r);
            self.cone[5].set(Shape::LowPass, high * 1.15, 0.6, 0.0, r);
        }
    }
}

impl Effect for Amp {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &AMP_PARAMS, i, v) {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let (_, first, second, lean) = VOICES[self.p[0].round() as usize];
        let (gain, wet, out) = (self.p[1], self.p[7], self.p[8]);
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        self.tight.process(b.left, b.right);
        scale(b.left, b.right, db_to_gain(first * gain), &mut self.drive);
        // More gain is more level: most of that is taken back.
        let (back, second, rest, at_rest) =
            (db_to_gain(-18.0 * gain), db_to_gain(second * gain), coef(8.0, 4.0 * self.rate), bend(lean));
        for (ch, x) in [&mut *b.left, &mut *b.right].into_iter().enumerate() {
            let centre = &mut self.centre[ch];
            self.over.run(ch, x, |x| {
                x.iter_mut().for_each(|x| *x = bend(*x + lean) - at_rest);
                for x in x.iter_mut() {
                    *centre = *x + (*centre - *x) * rest;
                    *x -= *centre;
                }
                x.iter_mut().for_each(|x| *x = bend(*x * second) * back);
            });
        }
        let speaker = if self.p[6] >= 0.5 { &mut self.cone[..] } else { &mut [] };
        for f in self.tone.iter_mut().filter(|f| !f.passes()).chain(speaker) {
            f.process(b.left, b.right);
        }
        let wet = self.wet.to(wet, n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
        scale(b.left, b.right, db_to_gain(out), &mut self.out);
    }

    fn reset(&mut self) {
        self.tight.reset();
        self.tone.iter_mut().chain(&mut self.cone).for_each(Biquad::reset);
        self.over.clear();
        self.dry.clear();
        self.centre = [0.0; 2];
    }

    fn latency(&self) -> usize {
        Over::LATENCY
    }

    fn tail(&self) -> usize {
        4800
    }
}

/// The points a [`Shaper`]'s curve goes through, evenly over a sound's level from nothing to full.
pub const SHAPER_POINTS: usize = 8;

pub const SHAPER_PARAMS: [Desc; SHAPER_POINTS + 4] = [
    desc("Level 1", -1.0, 1.0, 0.125),
    desc("Level 2", -1.0, 1.0, 0.25),
    desc("Level 3", -1.0, 1.0, 0.375),
    desc("Level 4", -1.0, 1.0, 0.5),
    desc("Level 5", -1.0, 1.0, 0.625),
    desc("Level 6", -1.0, 1.0, 0.75),
    desc("Level 7", -1.0, 1.0, 0.875),
    desc("Level 8", -1.0, 1.0, 1.0),
    desc("Lean", -1.0, 1.0, 0.0),
    desc("Drive", 0.0, 36.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 6.0, 0.0),
];

/// Where a curve drawn through `points`, from nothing up, stands at `x` from 0 to 1; smooth and through every point.
fn drawn(points: &[f32], x: f32) -> f32 {
    let at = |i: isize| match i {
        // The other half is this one turned over.
        i if i < 0 => -points[(-i) as usize - 1],
        0 => 0.0,
        i => points[(i as usize).min(points.len()) - 1],
    };
    let x = x.clamp(0.0, 1.0) * points.len() as f32;
    let i = (x as usize).min(points.len() - 1);
    let (f, i) = (x - i as f32, i as isize);
    let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
    let (c1, c3) = (0.5 * (c - a), 1.5 * (b - c) + 0.5 * (d - a));
    (((c3 * f + a - 2.5 * b + 2.0 * c - 0.5 * d) * f + c1) * f + b).clamp(-1.0, 1.0)
}

/// What the shaper with knobs `p` (of [`SHAPER_PARAMS`]) makes of a sample `x`, -1 to 1, for its picture.
pub fn shaper_curve(p: &[f32], x: f32) -> f32 {
    let mut points = [0.0; SHAPER_POINTS];
    for (i, v) in points.iter_mut().enumerate() {
        *v = p.get(i).copied().unwrap_or(SHAPER_PARAMS[i].default);
    }
    drawn(&points, x.abs()) * if x < 0.0 { -1.0 } else { 1.0 }
}

/// Steps the curve is kept in.
const CURVE: usize = 256;

/// A distortion drawn by hand: eight points say how loud each level comes out.
#[derive(Debug)]
pub struct Shaper {
    p: [f32; SHAPER_POINTS + 4],
    curve: [f32; CURVE + 2],
    over: Over,
    direct: Pole,
    dry: Late,
    drive: Glide,
    wet: Glide,
    out: Glide,
}

impl Shaper {
    pub fn new(rate: f32) -> Self {
        let mut s = Self {
            p: SHAPER_PARAMS.map(|d| d.default),
            curve: [0.0; CURVE + 2],
            over: Over::new(),
            direct: Pole::default(),
            dry: Late::new(Over::LATENCY),
            drive: Glide::default(),
            wet: Glide::default(),
            out: Glide::default(),
        };
        s.direct.set(10.0, rate);
        s
    }
}

impl Effect for Shaper {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &SHAPER_PARAMS, i, v) && i < SHAPER_POINTS {
            for (k, c) in self.curve.iter_mut().enumerate() {
                *c = drawn(&self.p[..SHAPER_POINTS], k as f32 / CURVE as f32);
            }
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [lean, drive, wet, out] = std::array::from_fn(|i| self.p[SHAPER_POINTS + i]);
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        scale(b.left, b.right, db_to_gain(drive), &mut self.drive);
        let curve = &self.curve;
        for (ch, x) in [&mut *b.left, &mut *b.right].into_iter().enumerate() {
            self.over.run(ch, x, |x| {
                for x in x.iter_mut() {
                    let v = *x + lean * 0.5;
                    let a = v.abs().min(1.0) * CURVE as f32;
                    let i = a as usize;
                    *x = mix(curve[i], curve[i + 1], a - i as f32) * if v < 0.0 { -1.0 } else { 1.0 };
                }
            });
        }
        if lean != 0.0 {
            for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
                [*l, *r] = self.direct.high([*l, *r]);
            }
        }
        let wet = self.wet.to(wet, n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
        scale(b.left, b.right, db_to_gain(out), &mut self.out);
    }

    fn reset(&mut self) {
        self.over.clear();
        self.direct.clear();
        self.dry.clear();
    }

    fn latency(&self) -> usize {
        Over::LATENCY
    }

    fn tail(&self) -> usize {
        4800
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::EffectSpec;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_clipper_never_passes_its_ceiling() {
        let mut fx = EffectSpec::new(EffectKind::Clipper).build(RATE).unwrap();
        fx.set(0, 18.0);
        let (mut l, mut r) = (sine(100.0, 1.0, 4800), sine(100.0, 1.0, 4800));
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(peak(&l) <= db_to_gain(-0.3) + 1e-6 && peak(&l) > 0.9);
    }

    /// How much of `x` is at none of the overtones of `hz`: what folded back.
    fn folded(x: &[f32], hz: f32) -> f32 {
        // 7 kHz's fifth and seventh overtones fold to 13 and 1 kHz at 48 kHz.
        [5.0f32, 7.0].map(|k| level_at(x, (hz * k + 24_000.0).rem_euclid(48_000.0) - 24_000.0)).iter().sum()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn hard_shapes_do_not_fold_back() {
        for kind in [EffectKind::Distortion, EffectKind::Clipper] {
            let knobs: &[(usize, f32)] =
                if kind == EffectKind::Clipper { &[(0, 6.0), (2, 1.0)] } else { &[(0, 24.0), (1, 1.0), (2, 20_000.0)] };
            let mut fx = made(kind.clone(), knobs);
            let out = through(fx.as_mut(), &sine(7000.0, 0.5, 9600)).0;
            let most = if kind == EffectKind::Clipper { 0.01 } else { 0.004 };
            assert!(folded(&out[1000..], 7000.0) < most, "{kind:?}: {}", folded(&out[1000..], 7000.0));
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_dry_part_lines_up_with_the_wet() {
        for (kind, wet) in [
            (EffectKind::Distortion, 3),
            (EffectKind::Clipper, 3),
            (EffectKind::Tape, 6),
            (EffectKind::Amp, 7),
            (EffectKind::Shaper, 10),
        ] {
            let mut fx = made(kind.clone(), &[(wet, 0.0)]);
            let x = sine(440.0, 0.25, 4800);
            let out = through(fx.as_mut(), &x).0;
            let at = fx.latency();
            let gain = peak(&out[2400..]) / 0.25;
            let off = out[at + 100..].iter().zip(&x[100..]).fold(0.0f32, |m, (a, b)| m.max((a - b * gain).abs()));
            assert!(off < 1e-4, "{kind:?} is {off} off");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_straight_curve_and_an_idle_tape_change_little() {
        let mut fx = made(EffectKind::Shaper, &[]);
        let x = sine(440.0, 0.5, 4800);
        let out = through(fx.as_mut(), &x).0;
        assert!(out[Over::LATENCY + 200..].iter().zip(&x[200..]).all(|(a, b)| (a - b).abs() < 2e-3));
        assert!((shaper_curve(&[], -0.4) + 0.4).abs() < 1e-3);
        let mut fx = made(EffectKind::Tape, &[(0, 0.0), (1, 0.0), (2, 0.0), (3, 0.0), (4, 0.0), (7, 0.0)]);
        let out = through(fx.as_mut(), &sine(440.0, 0.1, 9600)).0;
        assert!((level_at(&out[4800..], 440.0) - 0.1).abs() < 0.005, "{}", level_at(&out[4800..], 440.0));
    }

    #[test]
    fn a_drawn_curve_goes_through_its_points() {
        let p = [0.5, 0.2, -0.3, 0.9, 0.1, 0.0, 1.0, -1.0];
        for (i, v) in p.iter().enumerate() {
            assert!((shaper_curve(&p, (i + 1) as f32 / 8.0) - v).abs() < 1e-5);
            assert!((shaper_curve(&p, -((i + 1) as f32) / 8.0) + v).abs() < 1e-5);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn air_adds_overtones_at_any_level_and_leaves_the_lows() {
        for amp in [0.5, 0.02] {
            let mut fx = made(EffectKind::Air, &[(1, 1.0), (2, 1.0), (3, 0.0)]);
            let out = through(fx.as_mut(), &sine(7000.0, amp, 9600)).0;
            assert!(level_at(&out[4800..], 14_000.0) > amp * 0.1, "{amp}: {}", level_at(&out[4800..], 14_000.0));
        }
        let mut fx = made(EffectKind::Air, &[(1, 1.0)]);
        let out = through(fx.as_mut(), &sine(200.0, 0.5, 9600)).0;
        assert!((level_at(&out[4800..], 200.0) - 0.5).abs() < 0.01);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn bass_adds_the_octave_under_and_overtones_over() {
        let mut fx = made(EffectKind::Bass, &[(0, 90.0), (1, 0.0), (2, 1.0), (3, 0.0)]);
        let out = through(fx.as_mut(), &sine(80.0, 0.4, 48_000)).0;
        assert!(level_at(&out[24_000..], 40.0) > 0.15, "{}", level_at(&out[24_000..], 40.0));
        let mut fx = made(EffectKind::Bass, &[(1, 0.0), (3, 1.0)]);
        let out = through(fx.as_mut(), &sine(50.0, 0.4, 48_000)).0;
        assert!(level_at(&out[24_000..], 150.0) > 0.03 && level_at(&out[24_000..], 200.0) > 0.02);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn crush_holds_samples_and_rounds_to_its_bits() {
        let mut fx = made(EffectKind::Crush, &[(0, 3.0), (1, 6000.0)]);
        let out = through(fx.as_mut(), &sine(200.0, 0.9, 4800)).0;
        assert!(out.iter().all(|v| (v * 4.0 - (v * 4.0).round()).abs() < 1e-5), "three bits are steps of a quarter");
        let changes = out.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes < 4800 / 8, "{changes}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_amp_speaker_ends_the_highs_and_more_gain_more_overtones() {
        let top = |speaker: f32, gain: f32, hz: f32| {
            let mut fx = made(EffectKind::Amp, &[(1, gain), (6, speaker)]);
            let out = through(fx.as_mut(), &sine(500.0, 0.2, 9600)).0;
            level_at(&out[4800..], hz) / level_at(&out[4800..], 500.0)
        };
        assert!(top(3.0, 1.0, 9500.0) < top(0.0, 1.0, 9500.0) * 0.1);
        assert!(top(0.0, 1.0, 1500.0) > 4.0 * top(0.0, 0.1, 1500.0));
    }
}
