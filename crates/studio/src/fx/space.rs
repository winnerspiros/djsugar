//! Reverbs built on one tank of eight delay lines that feed each other.

use super::kit::{Glide, Line, Pole, Ring, bend, mix};
use super::{Block, Effect, MOST, store};
use crate::dsp::{coef, fast_sin};
use crate::param::{Desc, desc};

/// One number for each delay line.
type Eight = [f32; 8];

/// A block of stereo sound.
type Wide = [[f32; MOST]; 2];

/// Smears a sound over time without colouring it: four all-passes in a row on each side.
#[derive(Debug)]
struct Smear {
    /// Each pass's past, then the block in hand, by pass and side.
    buf: [[Vec<f32>; 2]; 4],
}

impl Smear {
    fn new(rate: f32, by: [f32; 4]) -> Self {
        // The right side a little longer, so the two part; never shorter than a block, so a pass runs whole ones.
        let frames = |ms: f32| ((ms * 0.001 * rate) as usize).max(MOST);
        Self { buf: by.map(|ms| [ms, ms * 1.07].map(|ms| vec![0.0; frames(ms) + MOST])) }
    }

    fn run(&mut self, x: &mut Wide, n: usize, amount: f32) {
        for pass in &mut self.buf {
            for (buf, x) in pass.iter_mut().zip(x.iter_mut()) {
                let by = buf.len() - MOST;
                let (old, new) = buf.split_at_mut(by);
                for ((x, old), new) in x[..n].iter_mut().zip(&*old).zip(new) {
                    *new = *x - amount * old;
                    *x = old + amount * *new;
                }
                buf.copy_within(n..n + by, 0);
            }
        }
    }

    fn clear(&mut self) {
        self.buf.iter_mut().flatten().for_each(|b| b.fill(0.0));
    }
}

/// How a [`Tank`] is to ring.
#[derive(Clone, Copy, Debug)]
struct Tail {
    /// Seconds to fall 60 dB.
    decay: f32,
    /// How much sooner the highs fall, 0 to 1.
    damping: f32,
    /// The lines' lengths against their longest.
    size: f32,
    /// How far the lines' lengths wander, 0 to 1.
    movement: f32,
    /// Nothing in and nothing lost.
    hold: bool,
}

/// Eight delay lines, each into all of them again; every line is longer than a block, so it runs whole ones.
#[derive(Debug)]
struct Tank {
    rate: f32,
    lines: [Ring; 8],
    /// Each line's longest length in frames.
    base: Eight,
    far: [Glide; 8],
    low: Eight,
    phase: f32,
    feed: Glide,
}

impl Tank {
    /// The most frames a line's length wanders.
    const WANDER: f32 = 14.0;

    fn new(rate: f32, ms: Eight) -> Self {
        let base = ms.map(|ms| ms * 0.001 * rate);
        Self {
            rate,
            lines: base.map(|b| Ring::new((b + 2.0 * Self::WANDER) as usize + 2)),
            base,
            far: [Glide::default(); 8],
            low: [0.0; 8],
            phase: 0.0,
            feed: Glide::default(),
        }
    }

    /// A block of `x` in, what rings out in its place.
    fn run(&mut self, t: Tail, x: &mut Wide, n: usize) {
        self.phase = (self.phase + 0.6 * n as f32 / self.rate).fract();
        let (mut gain, mut pole, mut power) = ([1.0; 8], [0.0; 8], 0.0);
        let mut y = [[0.0; MOST]; 8];
        for k in 0..8 {
            let len = self.base[k] * t.size;
            let sway = fast_sin(self.phase + k as f32 * 0.137) + 1.0;
            let far = self.far[k].to((len + sway * t.movement * Self::WANDER).max(MOST as f32 + 2.0), n);
            self.lines[k].read(far, &mut y[k][..n]);
            // Each pass takes off what the decay takes in the time the line lasts; the highs' share sets the pole.
            let fall = |decay: f32| 10f32.powf(-3.0 * len / (decay * self.rate));
            let (all, high) = (fall(t.decay), fall(t.decay * (1.0 - 0.92 * t.damping)));
            if !t.hold {
                (gain[k], pole[k]) = (all, (all - high) / (all + high));
            }
            power += all * all / 8.0;
        }
        // A longer decay piles up more sound: most of that is taken back.
        let power = power.min(0.9999);
        let feed = self.feed.to(if t.hold { 0.0 } else { ((1.0 - power) / power).powf(0.4).min(1.0) }, n);
        let [mut l, mut r] = *x;
        for i in 0..n {
            (l[i], r[i]) = (l[i] * feed.at(i), r[i] * feed.at(i));
            x[0][i] = y[0][i] - y[2][i] + y[4][i] - y[6][i];
            x[1][i] = y[1][i] - y[3][i] + y[5][i] - y[7][i];
        }
        // An eighth of every line's power into every other: a Hadamard matrix, its scale in the gains.
        let gain = gain.map(|g| g * std::f32::consts::FRAC_1_SQRT_2 * 0.5);
        #[allow(clippy::needless_range_loop, reason = "a frame of all eight lines at a time, side by side")]
        for i in 0..n {
            for k in 0..8 {
                self.low[k] = y[k][i] + (self.low[k] - y[k][i]) * pole[k];
                y[k][i] = self.low[k] * gain[k];
            }
        }
        for half in [4, 2, 1] {
            for k in (0..8).filter(|k| k & half == 0) {
                let (a, b) = y.split_at_mut(k + half);
                for (a, b) in a[k][..n].iter_mut().zip(&mut b[0][..n]) {
                    (*a, *b) = (*a + *b, *a - *b);
                }
            }
        }
        for (k, (line, y)) in self.lines.iter_mut().zip(&mut y).enumerate() {
            let (x, sign) = (if k % 2 == 0 { &l } else { &r }, if k < 4 { 1.0 } else { -1.0 });
            y[..n].iter_mut().zip(x).for_each(|(y, x)| *y += x * sign);
            line.put(&y[..n]);
        }
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(Ring::clear);
        self.low = [0.0; 8];
    }
}

/// The time before a reverb answers.
#[derive(Debug)]
struct Before {
    lines: [Ring; 2],
    by: Glide,
}

impl Before {
    fn new(frames: f32) -> Self {
        Self { lines: [Ring::new(frames as usize + 8), Ring::new(frames as usize + 8)], by: Glide::default() }
    }

    /// Takes the dry block and gives the one `frames` before.
    fn run(&mut self, b: &Block<'_>, frames: f32) -> Wide {
        let n = b.left.len();
        let by = self.by.to(frames, n).past(n);
        let mut out = [[0.0; MOST]; 2];
        for ((line, x), out) in self.lines.iter_mut().zip([&*b.left, &*b.right]).zip(&mut out) {
            line.put(x);
            line.read(by, &mut out[..n]);
        }
        out
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(Ring::clear);
    }
}

/// Puts the wet sound beside the dry: its lows cut, its width set, and ducked under the dry when asked.
#[derive(Debug, Default)]
struct Finish {
    cut: Pole,
    wet: Glide,
    /// How loud the dry sound lately was.
    heard: f32,
}

/// How quickly a ducked tail steps back when the dry sound comes, and how slowly it returns, in ms.
const DUCKS: (f32, f32) = (8.0, 280.0);
/// How many times over a full-level dry sound turns the tail down at Duck's most: 20 dB.
const DUCK: f32 = 9.0;

impl Finish {
    /// Blends a block of `wet` into `b`; `duck` of the way, the wet steps back while the dry sound plays.
    fn run(&mut self, b: &mut Block<'_>, wet: &Wide, [width, blend, duck]: [f32; 3], level: f32, rate: f32) {
        let n = b.left.len();
        let blend = self.wet.to(blend, n);
        let (comes, goes) = (1.0 - coef(DUCKS.0, rate), 1.0 - coef(DUCKS.1, rate));
        for i in 0..n {
            let x = self.cut.high([wet[0][i], wet[1][i]]);
            let mut level = level;
            if duck > 0.0 {
                let dry = b.left[i].abs().max(b.right[i].abs());
                self.heard += (dry - self.heard) * if dry > self.heard { comes } else { goes };
                level /= 1.0 + duck * DUCK * self.heard;
            }
            let (m, s) = ((x[0] + x[1]) * 0.5 * level, (x[0] - x[1]) * 0.5 * level * width);
            b.left[i] = mix(b.left[i], m + s, blend.at(i));
            b.right[i] = mix(b.right[i], m - s, blend.at(i));
        }
    }
}

pub const REVERB_PARAMS: [Desc; 9] = [
    desc("Size", 0.0, 1.0, 0.6),
    desc("Damping", 0.0, 1.0, 0.4),
    desc("Width", 0.0, 1.0, 1.0),
    desc("Mix", 0.0, 1.0, 0.25),
    desc("Pre-delay", 0.0, 200.0, 10.0),
    desc("Low cut", 20.0, 1000.0, 60.0),
    desc("Movement", 0.0, 1.0, 0.3),
    desc("Hold", 0.0, 1.0, 0.0),
    desc("Duck", 0.0, 1.0, 0.0),
];

/// The first echoes off a room's walls: when (as a share of the longest) and how loud, left and right.
const WALLS: [(f32, f32, f32, f32); 6] = [
    (0.13, 0.80, 0.19, -0.74),
    (0.29, -0.62, 0.34, 0.66),
    (0.41, 0.55, 0.47, -0.49),
    (0.58, 0.42, 0.63, 0.45),
    (0.77, -0.35, 0.71, 0.31),
    (0.96, 0.24, 0.90, -0.26),
];

/// A room from a booth to a cathedral: its walls' first echoes, then a dense tail.
#[derive(Debug)]
pub struct Reverb {
    rate: f32,
    p: [f32; 9],
    before: Before,
    smear: Smear,
    tank: Tank,
    finish: Finish,
}

impl Reverb {
    /// The walls' last echo in a room of full size, in ms.
    const WALLS_MS: f32 = 70.0;

    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: REVERB_PARAMS.map(|d| d.default),
            before: Before::new(rate * (0.2 + 0.001 * Self::WALLS_MS)),
            smear: Smear::new(rate, [3.1, 4.7, 7.9, 11.3]),
            tank: Tank::new(rate, [42.1, 47.9, 53.3, 59.9, 66.1, 72.7, 80.3, 88.7]),
            finish: Finish::default(),
        }
    }

    /// Seconds until the room is 60 dB down.
    fn decay(&self) -> f32 {
        let back = 0.7 + 0.28 * self.p[0];
        -0.092 / back.log10()
    }
}

impl Effect for Reverb {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &REVERB_PARAMS, i, v) && i == 5 {
            self.finish.cut.set(self.p[5], self.rate);
        }
    }

    fn process(&mut self, mut b: Block<'_>) {
        let [size, damping, width, blend, pre, _, movement, hold, duck] = self.p;
        let n = b.left.len();
        let room = 0.35 + 0.65 * size;
        let tail = Tail { decay: self.decay(), damping, size: room, movement, hold: hold >= 0.5 };
        let before = pre * 0.001 * self.rate;
        let mut wet = self.before.run(&b, before);
        let wall = Self::WALLS_MS * 0.001 * self.rate * room;
        let mut walls = [[0.0; MOST]; 2];
        for (tl, gl, tr, gr) in WALLS {
            for ((walls, line), (t, g)) in walls.iter_mut().zip(&self.before.lines).zip([(tl, gl), (tr, gr)]) {
                let echo = line.from((before + t * wall) as usize + n, n);
                walls.iter_mut().zip(echo).for_each(|(w, e)| *w += e * g * 0.5);
            }
        }
        self.smear.run(&mut wet, n, 0.62);
        self.tank.run(tail, &mut wet, n);
        for (w, walls) in wet.iter_mut().zip(&walls) {
            w.iter_mut().zip(walls).for_each(|(w, e)| *w += e);
        }
        self.finish.run(&mut b, &wet, [width, blend, duck], 0.22, self.rate);
    }

    fn reset(&mut self) {
        self.before.clear();
        self.smear.clear();
        self.tank.clear();
        self.finish.cut.clear();
    }

    fn tail(&self) -> usize {
        if self.p[7] >= 0.5 { usize::MAX } else { ((self.decay() + 0.3) * self.rate) as usize }
    }
}

pub const PLATE_PARAMS: [Desc; 9] = [
    desc("Decay", 0.2, 20.0, 2.0),
    desc("Damping", 0.0, 1.0, 0.25),
    desc("Width", 0.0, 1.0, 1.0),
    desc("Mix", 0.0, 1.0, 0.25),
    desc("Pre-delay", 0.0, 200.0, 0.0),
    desc("Low cut", 20.0, 1000.0, 120.0),
    desc("Movement", 0.0, 1.0, 0.5),
    desc("Hold", 0.0, 1.0, 0.0),
    desc("Duck", 0.0, 1.0, 0.0),
];

/// A steel plate: thick from the first moment, bright, with no walls to hear.
#[derive(Debug)]
pub struct Plate {
    rate: f32,
    p: [f32; 9],
    before: Before,
    smear: [Smear; 2],
    tank: Tank,
    finish: Finish,
}

impl Plate {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: PLATE_PARAMS.map(|d| d.default),
            before: Before::new(rate * 0.2),
            smear: [Smear::new(rate, [1.3, 2.3, 3.7, 5.3]), Smear::new(rate, [6.7, 8.3, 9.7, 12.1])],
            tank: Tank::new(rate, [17.3, 20.9, 23.9, 28.1, 31.7, 35.9, 40.1, 45.7]),
            finish: Finish::default(),
        }
    }
}

impl Effect for Plate {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &PLATE_PARAMS, i, v) && i == 5 {
            self.finish.cut.set(self.p[5], self.rate);
        }
    }

    fn process(&mut self, mut b: Block<'_>) {
        let [decay, damping, width, blend, pre, _, movement, hold, duck] = self.p;
        let n = b.left.len();
        let mut wet = self.before.run(&b, pre * 0.001 * self.rate);
        self.smear[0].run(&mut wet, n, 0.7);
        self.smear[1].run(&mut wet, n, 0.6);
        let smeared = wet;
        self.tank.run(Tail { decay, damping, size: 1.0, movement, hold: hold >= 0.5 }, &mut wet, n);
        // The smeared sound itself fills the time before the tank answers.
        for (w, s) in wet.iter_mut().zip(&smeared) {
            w.iter_mut().zip(s).for_each(|(w, s)| *w += s * 0.8);
        }
        self.finish.run(&mut b, &wet, [width, blend, duck], 0.26, self.rate);
    }

    fn reset(&mut self) {
        self.before.clear();
        self.smear.iter_mut().for_each(Smear::clear);
        self.tank.clear();
        self.finish.cut.clear();
    }

    fn tail(&self) -> usize {
        if self.p[7] >= 0.5 { usize::MAX } else { ((self.p[0] + 0.3) * self.rate) as usize }
    }
}

pub const SHIMMER_PARAMS: [Desc; 10] = [
    desc("Decay", 0.5, 20.0, 5.0),
    desc("Shimmer", 0.0, 1.0, 0.5),
    desc("Pitch", 0.0, 4.0, 2.0),
    desc("Damping", 0.0, 1.0, 0.3),
    desc("Width", 0.0, 1.0, 1.0),
    desc("Mix", 0.0, 1.0, 0.35),
    desc("Pre-delay", 0.0, 200.0, 20.0),
    desc("Low cut", 20.0, 1000.0, 150.0),
    desc("Movement", 0.0, 1.0, 0.6),
    desc("Duck", 0.0, 1.0, 0.0),
];

pub const SHIMMER_STEPS: [&str; 5] = ["Octave down", "Fifth", "Octave", "Octave and fifth", "Two octaves"];
const STEPS: [f32; 5] = [0.5, 1.498_307, 2.0, 2.996_614, 4.0];

/// A hall whose tail climbs: what comes out goes back in at another pitch, over and over.
#[derive(Debug)]
pub struct Shimmer {
    rate: f32,
    p: [f32; 10],
    before: Before,
    smear: Smear,
    tank: Tank,
    /// The tail on its way back in, read by two heads that take turns while the other jumps back.
    back: Line,
    head: f32,
    last: Wide,
    soft: Pole,
    finish: Finish,
}

impl Shimmer {
    /// The stretch of sound each head reads before it jumps, in seconds.
    const GRAIN: f32 = 0.08;

    pub fn new(rate: f32) -> Self {
        let mut s = Self {
            rate,
            p: SHIMMER_PARAMS.map(|d| d.default),
            before: Before::new(rate * 0.2),
            smear: Smear::new(rate, [4.3, 6.1, 9.7, 14.9]),
            tank: Tank::new(rate, [45.7, 52.1, 58.7, 64.3, 71.9, 78.1, 86.3, 95.9]),
            back: Line::new((rate * Self::GRAIN * 1.1) as usize + 8),
            head: 0.0,
            last: [[0.0; MOST]; 2],
            soft: Pole::default(),
            finish: Finish::default(),
        };
        s.soft.set(7000.0, rate);
        s
    }
}

impl Effect for Shimmer {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &SHIMMER_PARAMS, i, v) && i == 7 {
            self.finish.cut.set(self.p[7], self.rate);
        }
    }

    fn process(&mut self, mut b: Block<'_>) {
        let [decay, shimmer, pitch, damping, width, blend, pre, _, movement, duck] = self.p;
        let n = b.left.len();
        let mut wet = self.before.run(&b, pre * 0.001 * self.rate);
        let grain = Self::GRAIN * self.rate;
        let step = (1.0 - STEPS[pitch.round() as usize]) / grain;
        for i in 0..n {
            self.back.push([self.last[0][i], self.last[1][i]]);
            self.head += step;
            self.head -= self.head.floor();
            let other = if self.head < 0.5 { self.head + 0.5 } else { self.head - 0.5 };
            // Each head is silent as it jumps, and the two add up to one.
            let fade = 1.0 - (2.0 * self.head - 1.0).abs();
            for (c, w) in wet.iter_mut().enumerate() {
                let up = self.back.read(c, 1.0 + self.head * grain) * fade
                    + self.back.read(c, 1.0 + other * grain) * (1.0 - fade);
                w[i] += up * shimmer;
            }
        }
        self.smear.run(&mut wet, n, 0.62);
        self.tank.run(Tail { decay, damping, size: 1.0, movement, hold: false }, &mut wet, n);
        for i in 0..n {
            // Bounded, so no setting can run away; the sides change over each time round.
            let soft = self.soft.low([wet[0][i], wet[1][i]]);
            (self.last[0][i], self.last[1][i]) = (bend(soft[1] * 0.25) * 0.9, bend(soft[0] * 0.25) * 0.9);
        }
        self.finish.run(&mut b, &wet, [width, blend, duck], 0.22, self.rate);
    }

    fn reset(&mut self) {
        self.before.clear();
        self.smear.clear();
        self.tank.clear();
        self.back.clear();
        self.last = [[0.0; MOST]; 2];
        self.soft.clear();
        self.finish.cut.clear();
    }

    fn tail(&self) -> usize {
        ((self.p[0] * (1.0 + 2.0 * self.p[1]) + 0.3) * self.rate) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    const REVERBS: [EffectKind; 3] = [EffectKind::Reverb, EffectKind::Plate, EffectKind::Shimmer];

    /// `kind` all wet, the knobs named set as well.
    fn wet(kind: &EffectKind, knobs: &[(usize, f32)]) -> Box<dyn Effect> {
        let mut fx = made(kind.clone(), &[(if *kind == EffectKind::Shimmer { 5 } else { 3 }, 1.0)]);
        knobs.iter().for_each(|&(i, v)| fx.set(i, v));
        fx
    }

    fn power(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_tail_falls_sixty_decibels_in_its_decay() {
        for (kind, seconds) in [(EffectKind::Plate, 2.0), (EffectKind::Plate, 0.6), (EffectKind::Shimmer, 3.0)] {
            // With no damping and nothing fed back, the whole sound falls together.
            let knobs: &[(usize, f32)] =
                if kind == EffectKind::Plate { &[(0, seconds), (1, 0.0)] } else { &[(0, seconds), (1, 0.0), (3, 0.0)] };
            let mut fx = wet(&kind, knobs);
            let out = through(fx.as_mut(), &impulse((RATE * seconds * 1.2) as usize)).0;
            let at = |s: f32| 10.0 * power(&out[(s * RATE) as usize..][..4800]).log10();
            let slope = (at(seconds * 0.8) - at(seconds * 0.2)) / (seconds * 0.6);
            assert!((slope * seconds + 60.0).abs() < 7.0, "{kind:?} {seconds}: {}", slope * seconds);
            assert!(fx.tail() as f32 > seconds * RATE);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_reverb_tail_decays_and_a_held_one_does_not() {
        let mut rv = wet(&EffectKind::Reverb, &[]);
        let (l, r) = through(rv.as_mut(), &impulse(RATE as usize * 6));
        let (early, late) = (peak(&l[4800..24_000]), peak(&l[l.len() - 4800..]));
        assert!(early > 1e-3 && late < early * 0.05, "{early} {late}");
        let same = l.iter().zip(&r).map(|(a, b)| a * b).sum::<f32>() / l.iter().map(|v| v * v).sum::<f32>();
        assert!(same.abs() < 0.3, "the sides are apart: {same}");
        rv.reset();
        let _ = through(rv.as_mut(), &sine(300.0, 0.5, 24_000));
        rv.set(7, 1.0);
        let held = through(rv.as_mut(), &vec![0.0; RATE as usize * 8]).0;
        let (a, b) = (power(&held[24_000..72_000]), power(&held[held.len() - 48_000..]));
        assert!(b > a * 0.3 && b < a * 2.0, "{a} {b}");
        assert_eq!(rv.tail(), usize::MAX);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn every_reverb_is_as_loud_as_the_next_and_none_runs_away() {
        for kind in REVERBS {
            for decay in [0.0, 1.0] {
                let descs = crate::fx::EffectSpec::new(kind.clone()).descs();
                let mut fx = wet(&kind, &[(0, descs[0].from_unit(decay)), (1, 1.0)]);
                let mut noise = crate::dsp::Noise::default();
                let x: Vec<f32> = (0..RATE as usize * 6).map(|_| noise.white() * 0.3).collect();
                let out = through(fx.as_mut(), &x).0;
                let level = 10.0 * (power(&out[out.len() - 48_000..]) / power(&x)).log10();
                assert!((-14.0..-6.0).contains(&level), "{kind:?} at {decay}: {level} dB");
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_shimmer_climbs_by_its_step() {
        let mut fx = wet(&EffectKind::Shimmer, &[(1, 1.0), (2, 2.0), (3, 0.0)]);
        let mut x = sine(440.0, 0.5, RATE as usize * 3);
        x[24_000..].fill(0.0);
        let out = through(fx.as_mut(), &x).0;
        let tail = &out[72_000..];
        // The grains blur the note a little, so its neighbourhood is measured.
        let near = |hz: f32| (-6..=6).map(|k| level_at(tail, hz + k as f32 * 3.0)).fold(0.0, f32::max);
        assert!(near(880.0) > near(660.0) * 4.0 && near(880.0) > 1e-3, "{} {}", near(880.0), near(660.0));
    }
    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_ducked_tail_stays_under_the_sound_and_comes_up_after_it() {
        // A second of a note, then silence, with nothing heard but the wet: Duck is each reverb's last knob.
        let mut x = vec![0.0; 96_000];
        x[..48_000].copy_from_slice(&sine(440.0, 0.5, 48_000));
        let power = |x: &[f32]| 10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).log10();
        for (kind, mix, duck) in [(EffectKind::Reverb, 3, 8), (EffectKind::Plate, 3, 8), (EffectKind::Shimmer, 5, 9)] {
            let play = |amount: f32| through(made(kind.clone(), &[(mix, 1.0), (duck, amount)]).as_mut(), &x).0;
            let (plain, ducked) = (play(0.0), play(1.0));
            let under = power(&ducked[24_000..48_000]) - power(&plain[24_000..48_000]);
            // Three quarters of a second on, the tail is back.
            let after = power(&ducked[84_000..]) - power(&plain[84_000..]);
            assert!(under < -12.0 && after > -3.0, "{kind:?}: {under} {after}");
        }
    }
}
