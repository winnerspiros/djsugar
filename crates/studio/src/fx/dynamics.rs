//! Effects that follow the level: compressor, multiband compressor, de-esser, limiter, ducker, gate and transient
//! shaper. Levels, then gains, then the sound: each a loop of its own over the block, so they run several at once.

use super::kit::{Glide, Late, Pole, Split, follow, mix};
use super::{Block, Effect, MOST, store};
use crate::dsp::{coef, db_to_gain, fast_db_to_gain, fast_gain_to_db};
use crate::param::{Desc, desc};

pub const COMP_PARAMS: [Desc; 10] = [
    desc("Threshold", -60.0, 0.0, -18.0),
    desc("Ratio", 1.0, 20.0, 4.0),
    desc("Attack", 0.05, 200.0, 10.0),
    desc("Release", 5.0, 2000.0, 120.0),
    desc("Makeup", 0.0, 24.0, 0.0),
    desc("Knee", 0.0, 24.0, 6.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Deaf below", 20.0, 500.0, 20.0),
    desc("Follows", 0.0, 1.0, 0.0),
    desc("Auto release", 0.0, 1.0, 0.0),
];

/// What a [`Compressor`] follows.
pub const FOLLOWS: [&str; 2] = ["Peaks", "Average"];

/// A level this low tells nothing of what was heard before it.
const GONE: f32 = 1e-4;

/// The gain a compressor curve gives a level (both dB), with a soft knee.
#[inline]
fn curve(level: f32, threshold: f32, slope: f32, knee: f32) -> f32 {
    let (over, knee) = (level - threshold, knee.max(0.01));
    let x = (over + knee * 0.5).max(0.0);
    slope * if over > knee * 0.5 { over } else { x * x / (2.0 * knee) }
}

/// The level in dB out of the compressor with knobs `p` (of [`COMP_PARAMS`]) for a steady level in.
pub fn comp_out(p: &[f32], level: f32) -> f32 {
    let at = |i: usize| p.get(i).copied().unwrap_or(COMP_PARAMS[i].default);
    let (threshold, ratio, makeup, knee) = (at(0), at(1).max(1.0), at(4), at(5));
    level + curve(level, threshold, 1.0 / ratio - 1.0, knee) + makeup
}

/// The louder side of each frame.
fn levels(l: &[f32], r: &[f32], out: &mut [f32]) {
    for ((o, l), r) in out.iter_mut().zip(l).zip(r) {
        *o = l.abs().max(r.abs());
    }
}

/// Follows `levels` and turns them into gains by `gain` (dB in, dB out). Gives the lowest gain, in dB.
#[inline]
fn gains(levels: &mut [f32], env: &mut f32, (attack, release): (f32, f32), gain: impl Fn(f32) -> f32) -> f32 {
    let mut e = *env;
    for v in levels.iter_mut() {
        e = follow(e, *v, attack, release);
        *v = e;
    }
    *env = e;
    for v in levels.iter_mut() {
        *v = gain(fast_gain_to_db(*v));
    }
    let least = levels.iter().copied().fold(0.0, f32::min);
    for v in levels.iter_mut() {
        *v = fast_db_to_gain(*v);
    }
    least
}

/// A feed-forward compressor; with a sidechain it listens to the key instead of its own input.
#[derive(Debug)]
pub struct Compressor {
    rate: f32,
    p: [f32; 10],
    env: f32,
    power: f32,
    /// What has gone on for a while, which an automatic release lets go of slowly.
    slow: f32,
    low: Pole,
    makeup: Glide,
    wet: Glide,
    reduction: f32,
}

impl Compressor {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: COMP_PARAMS.map(|d| d.default),
            env: 0.0,
            power: 0.0,
            slow: 0.0,
            low: Pole::default(),
            makeup: Glide::default(),
            wet: Glide::default(),
            reduction: 0.0,
        }
    }
}

impl Effect for Compressor {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &COMP_PARAMS, i, v) && i == 7 {
            self.low.set(self.p[7], self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [threshold, ratio, attack, release, makeup, knee, wet, deaf, follows, auto] = self.p;
        let n = b.left.len();
        let mut g = [0.0; MOST];
        let g = &mut g[..n];
        let (kl, kr) = b.key.unwrap_or((b.left, b.right));
        if deaf > COMP_PARAMS[7].min {
            for ((g, l), r) in g.iter_mut().zip(kl).zip(kr) {
                let h = self.low.high([*l, *r]);
                *g = h[0].abs().max(h[1].abs());
            }
        } else {
            levels(kl, kr, g);
        }
        if follows >= 0.5 {
            // The average power over 10 ms, times two so a sine reads the same as its peak does.
            let k = coef(10.0, self.rate);
            for g in g.iter_mut() {
                let x = 2.0 * *g * *g;
                self.power = x + (self.power - x) * k;
                *g = self.power.sqrt();
            }
        }
        let mut release = release;
        if auto >= 0.5 {
            // A short peak is let go of in half the time, what lasted in four times as long.
            let (up, down) = (coef(350.0, self.rate), coef(release * 4.0, self.rate));
            for g in g.iter_mut() {
                self.slow = follow(self.slow, *g, up, down);
                *g = g.max(self.slow);
            }
            release *= 0.5;
        }
        let (times, slope) = ((coef(attack, self.rate), coef(release, self.rate)), 1.0 / ratio - 1.0);
        self.reduction = gains(g, &mut self.env, times, |l| curve(l, threshold, slope, knee));
        let (makeup, wet) = (self.makeup.to(db_to_gain(makeup), n), self.wet.to(wet, n));
        for (i, ((l, r), g)) in b.left.iter_mut().zip(b.right).zip(g).enumerate() {
            let w = mix(1.0, *g * makeup.at(i), wet.at(i));
            *l *= w;
            *r *= w;
        }
    }

    fn reset(&mut self) {
        (self.env, self.power, self.slow, self.reduction) = (0.0, 0.0, 0.0, 0.0);
        self.low.clear();
    }

    fn settled(&self) -> bool {
        self.env.max(self.slow) < GONE
    }

    fn tail(&self) -> usize {
        0
    }

    fn reduction(&self) -> f32 {
        self.reduction
    }
}

pub const MULTI_PARAMS: [Desc; 22] = [
    desc("Low split", 40.0, 1000.0, 150.0),
    desc("High split", 1000.0, 12_000.0, 3000.0),
    desc("1 Threshold", -60.0, 0.0, -24.0),
    desc("1 Ratio", 1.0, 20.0, 3.0),
    desc("1 Attack", 0.1, 200.0, 20.0),
    desc("1 Release", 5.0, 1000.0, 150.0),
    desc("1 Gain", -24.0, 24.0, 0.0),
    desc("2 Threshold", -60.0, 0.0, -24.0),
    desc("2 Ratio", 1.0, 20.0, 3.0),
    desc("2 Attack", 0.1, 200.0, 10.0),
    desc("2 Release", 5.0, 1000.0, 120.0),
    desc("2 Gain", -24.0, 24.0, 0.0),
    desc("3 Threshold", -60.0, 0.0, -24.0),
    desc("3 Ratio", 1.0, 20.0, 3.0),
    desc("3 Attack", 0.1, 200.0, 3.0),
    desc("3 Release", 5.0, 1000.0, 80.0),
    desc("3 Gain", -24.0, 24.0, 0.0),
    desc("Lift", 0.0, 1.0, 0.0),
    desc("Knee", 0.0, 24.0, 6.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 24.0, 0.0),
    desc("Solo", 0.0, 3.0, 0.0),
];

/// Which band a [`Multiband`] plays alone.
pub const SOLOS: [&str; 4] = ["Off", "Low", "Mid", "High"];

/// The most a quiet band is lifted by, in dB.
const LIFT: f32 = 24.0;

/// The gain in dB a band gives a level: down over the threshold, and up under it by `lift`, but not down where only
/// noise is left.
#[inline]
fn band_gain(level: f32, threshold: f32, slope: f32, knee: f32, lift: f32) -> f32 {
    let under = (threshold - level).max(0.0);
    let heard = ((level + 80.0) * 0.05).clamp(0.0, 1.0);
    curve(level, threshold, slope, knee) + lift * heard * (under * 0.75).min(LIFT)
}

/// The level in dB out of band `band` (0 low, 1 mid, 2 high) of the multiband compressor with knobs `p` (of
/// [`MULTI_PARAMS`]) for a steady level in.
pub fn multi_out(p: &[f32], band: usize, level: f32) -> f32 {
    let at = |i: usize| p.get(i).copied().unwrap_or(MULTI_PARAMS[i].default);
    let k = 2 + band.min(2) * 5;
    level + band_gain(level, at(k), 1.0 / at(k + 1).max(1.0) - 1.0, at(18), at(17)) + at(k + 4)
}

/// Three bands, each with its own compressor, that add back up flat; Lift raises what is quiet as well.
#[derive(Debug)]
pub struct Multiband {
    rate: f32,
    p: [f32; 22],
    low: Split,
    high: Split,
    /// Turns the low band as the upper split turns the other two.
    turn: Split,
    env: [f32; 3],
    gain: [Glide; 3],
    wet: Glide,
    reduction: f32,
}

impl Multiband {
    pub fn new(rate: f32) -> Self {
        let mut m = Self {
            rate,
            p: MULTI_PARAMS.map(|d| d.default),
            low: Split::default(),
            high: Split::default(),
            turn: Split::default(),
            env: [0.0; 3],
            gain: [Glide::default(); 3],
            wet: Glide::default(),
            reduction: 0.0,
        };
        m.tune();
        m
    }

    fn tune(&mut self) {
        self.low.set(self.p[0], self.rate);
        self.high.set(self.p[1], self.rate);
        self.turn.set(self.p[1], self.rate);
    }
}

impl Effect for Multiband {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &MULTI_PARAMS, i, v) && i < 2 {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let mut bands = [[[0.0f32; MOST]; 2]; 3];
        for i in 0..n {
            let (low, rest) = self.low.run([b.left[i], b.right[i]]);
            let (mid, high) = self.high.run(rest);
            for (band, v) in bands.iter_mut().zip([self.turn.turn(low), mid, high]) {
                (band[0][i], band[1][i]) = (v[0], v[1]);
            }
        }
        let [lift, knee, wet, output, solo] = [self.p[17], self.p[18], self.p[19], self.p[20], self.p[21]];
        let wet = self.wet.to(wet, n);
        b.left.fill(0.0);
        b.right.fill(0.0);
        self.reduction = 0.0;
        for (k, [l, r]) in bands.iter().enumerate() {
            let [threshold, ratio, attack, release, gain] = std::array::from_fn(|i| self.p[2 + k * 5 + i]);
            let times = (coef(attack, self.rate), coef(release, self.rate));
            let mut g = [0.0; MOST];
            let g = &mut g[..n];
            levels(l, r, g);
            let slope = 1.0 / ratio - 1.0;
            let least = gains(g, &mut self.env[k], times, |v| band_gain(v, threshold, slope, knee, lift));
            self.reduction = self.reduction.min(least);
            let heard = solo < 0.5 || solo.round() as usize == k + 1;
            let gain = self.gain[k].to(if heard { db_to_gain(gain + output) } else { 0.0 }, n);
            for (i, g) in g.iter().enumerate() {
                let w = mix(1.0, *g, wet.at(i)) * gain.at(i);
                b.left[i] += l[i] * w;
                b.right[i] += r[i] * w;
            }
        }
    }

    fn reset(&mut self) {
        [&mut self.low, &mut self.high, &mut self.turn].into_iter().for_each(Split::clear);
        self.env = [0.0; 3];
        self.reduction = 0.0;
    }

    fn settled(&self) -> bool {
        self.env.iter().all(|e| *e < GONE)
    }

    fn tail(&self) -> usize {
        4800
    }

    fn reduction(&self) -> f32 {
        self.reduction
    }
}

pub const DEESS_PARAMS: [Desc; 6] = [
    desc("Freq", 2000.0, 12_000.0, 5500.0),
    desc("Threshold", -30.0, 0.0, -9.0),
    desc("Range", 0.0, 24.0, 9.0),
    desc("Release", 5.0, 300.0, 50.0),
    desc("Turns down", 0.0, 1.0, 0.0),
    desc("Listen", 0.0, 1.0, 0.0),
];

/// What a [`DeEss`] turns down: the band over its frequency, or the whole voice.
pub const DEESS_WHAT: [&str; 2] = ["Highs", "All"];

/// Turns the hiss of an S down. It weighs the highs against the whole voice, so it works the same on a whisper and
/// a shout.
#[derive(Debug)]
pub struct DeEss {
    rate: f32,
    p: [f32; 6],
    split: Split,
    /// The whole's level and the highs'.
    env: [f32; 2],
    gain: f32,
    reduction: f32,
}

impl DeEss {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: DEESS_PARAMS.map(|d| d.default),
            split: Split::default(),
            env: [0.0; 2],
            gain: 0.0,
            reduction: 0.0,
        }
    }
}

impl Effect for DeEss {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &DEESS_PARAMS, i, v) && i == 0 {
            self.split.set(self.p[0], self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [_, threshold, range, release, all, listen] = self.p;
        let (all, listen) = (all >= 0.5, listen >= 0.5);
        let level = (coef(1.0, self.rate), coef(15.0, self.rate));
        let (down, up) = (coef(0.7, self.rate), coef(release, self.rate));
        let n = b.left.len();
        let (mut low, mut high, mut g, mut whole) = ([[0.0; 2]; MOST], [[0.0; 2]; MOST], [0.0; MOST], [0.0; MOST]);
        for i in 0..n {
            (low[i], high[i]) = self.split.run([b.left[i], b.right[i]]);
            let hiss = high[i][0].abs().max(high[i][1].abs());
            self.env[0] = follow(self.env[0], b.left[i].abs().max(b.right[i].abs()), level.0, level.1);
            self.env[1] = follow(self.env[1], hiss, level.0, level.1);
            (whole[i], g[i]) = (self.env[0].max(1e-4), self.env[1]);
        }
        for (g, whole) in g[..n].iter_mut().zip(&whole) {
            // Two down for each one over, so the range is soon reached.
            let share = fast_gain_to_db(*g) - fast_gain_to_db(*whole);
            *g = (2.0 * (threshold - share)).clamp(-range, 0.0);
        }
        for want in &mut g[..n] {
            self.gain = *want + (self.gain - *want) * if *want < self.gain { down } else { up };
            *want = self.gain;
        }
        self.reduction = g[..n].iter().copied().fold(0.0, f32::min);
        g[..n].iter_mut().for_each(|g| *g = fast_db_to_gain(*g));
        for i in 0..n {
            let ([ll, lr], [hl, hr], g) = (low[i], high[i], g[i]);
            (b.left[i], b.right[i]) = if listen {
                (hl, hr)
            } else {
                let lows = if all { g } else { 1.0 };
                (ll * lows + hl * g, lr * lows + hr * g)
            };
        }
    }

    fn reset(&mut self) {
        self.split.clear();
        (self.env, self.gain, self.reduction) = ([0.0; 2], 0.0, 0.0);
    }

    fn tail(&self) -> usize {
        4800
    }

    fn reduction(&self) -> f32 {
        self.reduction
    }
}

pub const LIMIT_PARAMS: [Desc; 4] = [
    desc("Ceiling", -24.0, 0.0, -0.3),
    desc("Release", 1.0, 1000.0, 80.0),
    desc("Gain", 0.0, 24.0, 0.0),
    desc("Between samples", 0.0, 1.0, 1.0),
];

pub const SWITCH: [&str; 2] = ["Off", "On"];

/// Taps of the filter that reads between samples, and the places it reads: quarters of the way.
const PEAK_TAPS: usize = 12;
const PEAK_PLACES: usize = 3;

/// The lowest of the last `reach` values, in a few steps a value however long the reach.
#[derive(Debug)]
struct Lowest {
    /// Values still to matter, rising, with when each came.
    queue: Vec<(u32, f32)>,
    first: usize,
    count: usize,
    now: u32,
    reach: u32,
}

impl Lowest {
    fn new(reach: usize) -> Self {
        let queue = vec![(0, 0.0); (reach + 1).next_power_of_two()];
        Self { queue, first: 0, count: 0, now: 0, reach: reach as u32 }
    }

    fn push(&mut self, v: f32) -> f32 {
        let mask = self.queue.len() - 1;
        self.now = self.now.wrapping_add(1);
        while self.count > 0 && self.queue[(self.first + self.count - 1) & mask].1 >= v {
            self.count -= 1;
        }
        self.queue[(self.first + self.count) & mask] = (self.now, v);
        self.count += 1;
        if self.now.wrapping_sub(self.queue[self.first].0) >= self.reach {
            self.first = (self.first + 1) & mask;
            self.count -= 1;
        }
        self.queue[self.first].1
    }
}

/// The average of the last few values.
#[derive(Debug)]
struct Average {
    buf: Vec<f32>,
    at: usize,
    sum: f64,
}

impl Average {
    fn new(over: usize) -> Self {
        Self { buf: vec![1.0; over], at: 0, sum: over as f64 }
    }

    fn push(&mut self, v: f32) -> f32 {
        self.sum += f64::from(v) - f64::from(std::mem::replace(&mut self.buf[self.at], v));
        self.at = if self.at + 1 == self.buf.len() { 0 } else { self.at + 1 };
        (self.sum / self.buf.len() as f64) as f32
    }
}

/// A look-ahead limiter: the lowest gain any coming peak needs, averaged twice over the look-ahead, is there on
/// time by construction, so nothing passes the ceiling and the gain never turns a corner. It reads between the
/// samples too, where a converter would overshoot.
#[derive(Debug)]
pub struct Limiter {
    rate: f32,
    p: [f32; 4],
    late: Late,
    /// Each side's last samples, then the block in hand.
    past: [[f32; PEAK_TAPS - 1 + MOST]; 2],
    taps: [[f32; PEAK_TAPS]; PEAK_PLACES],
    env: f32,
    lowest: Lowest,
    smooth: [Average; 2],
    /// Frames until the gain is surely back at one.
    busy: usize,
    drive: Glide,
    ahead: usize,
    reduction: f32,
}

impl Limiter {
    pub fn new(rate: f32) -> Self {
        let half = ((rate * 0.000_75) as usize).max(2);
        // Between the taps' fifth and sixth: windowed sinc reads at a quarter, a half and three quarters.
        let taps = std::array::from_fn(|p| {
            let row: [f64; PEAK_TAPS] = std::array::from_fn(|t| {
                let x = t as f64 - (PEAK_TAPS / 2 - 1) as f64 - (p + 1) as f64 / 4.0;
                let w = (std::f64::consts::PI * x / (PEAK_TAPS as f64 + 1.0)).cos().powi(2);
                (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) * w
            });
            let sum: f64 = row.iter().sum();
            row.map(|v| (v / sum) as f32)
        });
        let ahead = 2 * half - 2;
        Self {
            rate,
            p: LIMIT_PARAMS.map(|d| d.default),
            late: Late::new(ahead + PEAK_TAPS / 2),
            past: [[0.0; PEAK_TAPS - 1 + MOST]; 2],
            taps,
            env: 1.0,
            lowest: Lowest::new(ahead + 1),
            smooth: [Average::new(half), Average::new(half)],
            busy: 0,
            drive: Glide::default(),
            ahead,
            reduction: 0.0,
        }
    }

    /// The loudest either side gets from each sample up to the next, `PEAK_TAPS / 2` frames back.
    fn peaks(&mut self, sides: [&[f32]; 2], out: &mut [f32]) {
        let n = out.len();
        let between = self.p[3] >= 0.5;
        out.fill(0.0);
        for (past, x) in self.past.iter_mut().zip(sides) {
            past[PEAK_TAPS - 1..][..n].copy_from_slice(x);
            for (o, v) in out.iter_mut().zip(&past[PEAK_TAPS / 2 - 1..]) {
                *o = o.max(v.abs());
            }
            if between {
                for taps in &self.taps {
                    let mut read = [0.0; MOST];
                    for (t, c) in taps.iter().enumerate() {
                        for (o, v) in read[..n].iter_mut().zip(&past[t..]) {
                            *o += c * v;
                        }
                    }
                    for (o, v) in out.iter_mut().zip(&read) {
                        *o = o.max(v.abs());
                    }
                }
            }
            past.copy_within(n..n + PEAK_TAPS - 1, 0);
        }
    }
}

impl Effect for Limiter {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &LIMIT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let ceiling = db_to_gain(self.p[0]);
        let drive = self.drive.to(db_to_gain(self.p[2]), n);
        for x in [&mut *b.left, &mut *b.right] {
            x.iter_mut().enumerate().for_each(|(i, v)| *v *= drive.at(i));
        }
        let mut g = [0.0; MOST];
        let g = &mut g[..n];
        self.peaks([b.left, b.right], g);
        for (ch, x) in [&mut *b.left, &mut *b.right].into_iter().enumerate() {
            let mut out = [0.0; MOST];
            self.late.run(ch, x, &mut out);
            x.copy_from_slice(&out[..n]);
        }
        let loud = g.iter().any(|v| *v > ceiling);
        self.reduction = 0.0;
        if !loud && self.busy == 0 {
            return;
        }
        let release = coef(self.p[1], self.rate);
        for g in g.iter_mut() {
            let need = (ceiling / g.max(1e-9)).min(1.0);
            self.env = need.min(1.0 + (self.env - 1.0) * release);
            let low = self.lowest.push(self.env);
            let [a, b] = &mut self.smooth;
            *g = b.push(a.push(low)).min(1.0);
        }
        // Back at one and staying there once the release is done and the windows have passed it.
        if loud || self.env < 0.999_99 {
            self.busy = 2 * self.ahead + 2;
        } else {
            self.busy = self.busy.saturating_sub(n);
        }
        let least = g.iter().copied().fold(1.0, f32::min);
        self.reduction = fast_gain_to_db(least).min(0.0);
        for ((l, r), g) in b.left.iter_mut().zip(b.right).zip(g) {
            *l = (*l * *g).clamp(-ceiling, ceiling);
            *r = (*r * *g).clamp(-ceiling, ceiling);
        }
    }

    fn reset(&mut self) {
        self.late.clear();
        self.past = [[0.0; PEAK_TAPS - 1 + MOST]; 2];
        for _ in 0..=self.ahead {
            let v = self.lowest.push(1.0);
            self.smooth.iter_mut().for_each(|s| _ = s.push(v));
        }
        (self.env, self.busy, self.reduction) = (1.0, 0, 0.0);
    }

    fn latency(&self) -> usize {
        self.ahead + PEAK_TAPS / 2
    }

    fn tail(&self) -> usize {
        self.latency()
    }

    fn reduction(&self) -> f32 {
        self.reduction
    }
}

pub const LOUD_PARAMS: [Desc; 5] = [
    desc("Amount", 0.0, 1.0, 0.4),
    desc("Style", 0.0, 3.0, 0.0),
    desc("Ceiling", -6.0, 0.0, -0.5),
    desc("Low gain", -6.0, 6.0, 0.0),
    desc("High gain", -6.0, 6.0, 0.0),
];

pub const LOUD_STYLES: [&str; 4] = ["Balanced", "Warm", "Bright", "Hard"];

/// A style at its fullest: every band's threshold and what it is lifted by after, low to high; the ratio, the lift of
/// what is quiet, and the push into the limiter, in dB.
struct Style {
    thresholds: [f32; 3],
    gains: [f32; 3],
    ratio: f32,
    lift: f32,
    push: f32,
}

const STYLES: [Style; 4] = [
    Style { thresholds: [-26.0, -26.0, -28.0], gains: [7.0, 6.5, 8.0], ratio: 2.5, lift: 0.25, push: 6.0 },
    Style { thresholds: [-28.0, -26.0, -30.0], gains: [9.0, 6.0, 5.0], ratio: 2.5, lift: 0.2, push: 5.0 },
    Style { thresholds: [-24.0, -26.0, -34.0], gains: [5.0, 6.5, 12.0], ratio: 3.0, lift: 0.4, push: 5.0 },
    Style { thresholds: [-32.0, -32.0, -34.0], gains: [12.0, 12.0, 14.0], ratio: 5.0, lift: 0.6, push: 9.0 },
];

/// Louder and fuller with one knob: three bands squeezed and lifted by a style, then a limiter that never passes the
/// ceiling.
#[derive(Debug)]
pub struct Loud {
    p: [f32; 5],
    bands: Multiband,
    limit: Limiter,
}

impl Loud {
    pub fn new(rate: f32) -> Self {
        Self { p: LOUD_PARAMS.map(|d| d.default), bands: Multiband::new(rate), limit: Limiter::new(rate) }
    }
}

impl Effect for Loud {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &LOUD_PARAMS, i, v) {
            return;
        }
        let [amount, style, ceiling, low, high] = self.p;
        let Style { thresholds, gains, ratio, lift, push } = STYLES[style.round() as usize];
        for k in 0..3 {
            self.bands.set(2 + 5 * k, thresholds[k] * amount);
            self.bands.set(3 + 5 * k, mix(1.0, ratio, amount));
            self.bands.set(6 + 5 * k, gains[k] * amount + [low, 0.0, high][k]);
        }
        self.bands.set(17, lift * amount);
        self.limit.set(0, ceiling);
        self.limit.set(2, push * amount);
    }

    fn process(&mut self, b: Block<'_>) {
        self.bands.process(Block { left: &mut *b.left, right: &mut *b.right, key: None, transport: b.transport });
        self.limit.process(b);
    }

    fn reset(&mut self) {
        self.bands.reset();
        self.limit.reset();
    }

    fn latency(&self) -> usize {
        self.limit.latency()
    }

    fn tail(&self) -> usize {
        self.bands.tail() + self.limit.tail()
    }

    fn reduction(&self) -> f32 {
        self.bands.reduction() + self.limit.reduction()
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
        let mut g = [0.0f32; MOST];
        let g = &mut g[..b.left.len()];
        if let Some((kl, kr)) = b.key {
            let floor = db_to_gain(threshold);
            levels(kl, kr, g);
            g.iter_mut().for_each(|g| *g = f32::from(*g > floor));
        } else if b.transport.playing && b.transport.bpm > 0.0 {
            let beat = f64::from(self.rate) * 60.0 / b.transport.bpm;
            let hit = f64::from(attack) * 0.001 * f64::from(self.rate);
            let at = b.transport.beat.rem_euclid(1.0) * beat;
            for (i, g) in g.iter_mut().enumerate() {
                let at = at + i as f64;
                *g = f32::from((if at >= beat { at - beat } else { at }) < hit);
            }
        }
        for g in g.iter_mut() {
            self.env = follow(self.env, *g, a, r);
            *g = -depth * self.env;
        }
        for ((l, r), g) in b.left.iter_mut().zip(b.right).zip(g) {
            let g = fast_db_to_gain(*g);
            *l *= g;
            *r *= g;
        }
    }

    fn reset(&mut self) {
        self.env = 0.0;
    }

    fn settled(&self) -> bool {
        self.env < GONE
    }

    fn tail(&self) -> usize {
        0
    }

    fn reduction(&self) -> f32 {
        -self.p[0] * self.env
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
    reduction: f32,
}

impl Gate {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: GATE_PARAMS.map(|d| d.default), gain: 0.0, held: 0.0, reduction: 0.0 }
    }
}

impl Effect for Gate {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &GATE_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [threshold, attack, hold, release, floor] = self.p;
        let (open, a, r) = (db_to_gain(threshold), coef(attack, self.rate), coef(release, self.rate));
        // The lowest floor is silence.
        let floor = if floor > GATE_PARAMS[4].min { db_to_gain(floor) } else { 0.0 };
        let hold = hold * 0.001 * self.rate;
        let mut g = [0.0; MOST];
        let g = &mut g[..b.left.len()];
        let (kl, kr) = b.key.unwrap_or((b.left, b.right));
        levels(kl, kr, g);
        for g in g.iter_mut() {
            self.held = if *g >= open { hold.max(1.0) } else { (self.held - 1.0).max(0.0) };
            let (to, k) = if self.held > 0.0 { (1.0, a) } else { (0.0, r) };
            self.gain = to + (self.gain - to) * k;
            *g = mix(floor, 1.0, self.gain);
        }
        self.reduction = fast_gain_to_db(g.iter().copied().fold(1.0, f32::min)).clamp(GATE_PARAMS[4].min, 0.0);
        for ((l, r), g) in b.left.iter_mut().zip(b.right).zip(g) {
            *l *= *g;
            *r *= *g;
        }
    }

    fn reset(&mut self) {
        (self.gain, self.held, self.reduction) = (0.0, 0.0, 0.0);
    }

    fn tail(&self) -> usize {
        0
    }

    fn reduction(&self) -> f32 {
        self.reduction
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
        let (mut g, mut slow) = ([0.0; MOST], [0.0; MOST]);
        let n = b.left.len();
        let (g, slow) = (&mut g[..n], &mut slow[..n]);
        levels(b.left, b.right, g);
        for (g, s) in g.iter_mut().zip(slow.iter_mut()) {
            self.fast = *g + (self.fast - *g) * kf;
            self.slow = *g + (self.slow - *g) * ks;
            (*g, *s) = (self.fast, self.slow);
        }
        for (i, (g, s)) in g.iter().zip(slow.iter()).enumerate() {
            // Over 0 while a hit rises, under 0 while it falls away.
            let d = (fast_gain_to_db(*g) - fast_gain_to_db(*s)).clamp(-24.0, 24.0);
            let db = if d > 0.0 { attack * d } else { -sustain * d };
            let g = fast_db_to_gain(db.clamp(-24.0, 12.0)) * out;
            b.left[i] *= g;
            b.right[i] *= g;
        }
    }

    fn reset(&mut self) {
        (self.fast, self.slow) = (0.0, 0.0);
    }

    fn tail(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::gain_to_db;
    use crate::fx::testkit::*;
    use crate::fx::{EffectKind, EffectSpec};

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_transient_shaper_lifts_the_hit_not_the_tail() {
        let mut fx = EffectSpec::new(EffectKind::Transient).build(RATE).unwrap();
        fx.set(0, 1.0);
        let mut l: Vec<f32> = (0..48_000).map(|i| if i >= 4800 { 0.3 } else { 0.0 }).collect();
        let mut r = l.clone();
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(peak(&l[4800..5200]) > 0.45 && (l[47_999] - 0.3).abs() < 0.03);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_limiter_holds_its_ceiling() {
        let mut lim = Limiter::new(RATE);
        lim.set(0, -6.0);
        let (mut l, mut r) = (sine(100.0, 2.0, 48_000), sine(100.0, 2.0, 48_000));
        run(&mut lim, &mut l, &mut r, None);
        assert!(peak(&l) <= db_to_gain(-6.0) + 1e-6);
        assert!(peak(&l[24_000..]) > db_to_gain(-6.5));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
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
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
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
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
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
    fn the_drawn_compressor_curve_matches_its_knobs() {
        let c = COMP_PARAMS.map(|d| d.default);
        assert_eq!(comp_out(&c, -40.0), -40.0, "under the knee nothing changes");
        assert!((comp_out(&c, 0.0) - (-18.0 + 18.0 / 4.0)).abs() < 1e-3, "above it the ratio holds");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_limiter_lets_no_burst_over_even_between_samples() {
        // A sine at a quarter of the rate, sampled 45 degrees off its peaks, is 3 dB louder than its samples.
        let x: Vec<f32> =
            (0..9600)
                .map(|i| {
                    if (i / 1200) % 2 == 0 {
                        0.0
                    } else {
                        (std::f32::consts::TAU * (i as f32 / 4.0 + 0.125)).sin() * 1.3
                    }
                })
                .collect();
        let mut lim = made(EffectKind::Limiter, &[(0, -1.0)]);
        let (l, _) = through(lim.as_mut(), &x);
        let top = db_to_gain(-1.0);
        assert!(peak(&l) <= top);
        assert!(peak(&l[2000..2300]) < top * 0.75, "between samples it is at the ceiling: {}", peak(&l[2000..2300]));
        assert!(lim.reduction() < 0.0);
        lim.set(3, 0.0);
        lim.reset();
        let (l, _) = through(lim.as_mut(), &x);
        assert!(peak(&l[2000..2300]) > top * 0.98, "off, only the samples count: {}", peak(&l[2000..2300]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_limiter_only_delays_what_is_under_its_ceiling() {
        let mut lim = Limiter::new(RATE);
        let x = sine(500.0, 0.5, 4800);
        let (l, _) = through(&mut lim, &x);
        let by = lim.latency();
        assert!(l[by..].iter().zip(&x).all(|(a, b)| a == b));
        assert_eq!(lim.reduction(), 0.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_compressor_can_turn_a_deaf_ear_to_the_lows_and_follow_the_average() {
        let mut c = made(EffectKind::Compressor, &[(0, -30.0), (7, 500.0)]);
        let bass = through(c.as_mut(), &sine(40.0, 0.5, 24_000)).0;
        assert!(peak(&bass[12_000..]) > 0.4, "a bass alone is let by: {}", peak(&bass[12_000..]));
        for follows in [0.0, 1.0] {
            let mut c = made(EffectKind::Compressor, &[(0, -20.0), (5, 0.0), (8, follows)]);
            let out = through(c.as_mut(), &sine(1000.0, 1.0, 24_000)).0;
            assert!((20.0 * peak(&out[20_000..]).log10() + 15.0).abs() < 1.0, "a sine reads the same both ways");
            assert!((c.reduction() + 15.0).abs() < 1.0, "{}", c.reduction());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_bands_of_the_multiband_add_up_flat_and_squeeze_apart() {
        let even: Vec<(usize, f32)> = [3, 8, 13].map(|i| (i, 1.0)).to_vec();
        for hz in [60.0, 150.0, 1000.0, 3000.0, 9000.0] {
            let mut m = made(EffectKind::Multiband, &even);
            let out = through(m.as_mut(), &sine(hz, 0.5, 14_400)).0;
            assert!((level_at(&out[4800..], hz) - 0.5).abs() < 0.01, "{hz}");
        }
        // A loud bass is squeezed; the mids beside it are not.
        let mut m = made(EffectKind::Multiband, &[(2, -30.0), (3, 10.0)]);
        let x: Vec<f32> = sine(60.0, 0.7, 48_000).iter().zip(sine(1000.0, 0.05, 48_000)).map(|(a, b)| a + b).collect();
        let out = through(m.as_mut(), &x).0;
        assert!(level_at(&out[24_000..], 60.0) < 0.1 && (level_at(&out[24_000..], 1000.0) - 0.05).abs() < 0.004);
        assert!(m.reduction() < -20.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn lift_raises_what_is_quiet_as_drawn() {
        let mut m = made(EffectKind::Multiband, &[(17, 1.0)]);
        let out = through(m.as_mut(), &sine(1000.0, 0.01, 24_000)).0;
        let got = 20.0 * level_at(&out[12_000..], 1000.0).log10();
        let mut p = MULTI_PARAMS.map(|d| d.default);
        p[17] = 1.0;
        assert!((got - multi_out(&p, 1, -40.0)).abs() < 1.0 && got > -30.0, "{got}");
        assert!((multi_out(&p, 1, 0.0) - (-24.0 + 8.0)).abs() < 0.01);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_de_esser_turns_down_an_s_at_any_level_and_nothing_else() {
        for amp in [0.5, 0.05] {
            let mut d = made(EffectKind::DeEss, &[]);
            let s = through(d.as_mut(), &sine(12_000.0, amp, 9600)).0;
            assert!((level_at(&s[4800..], 12_000.0) / amp - db_to_gain(-9.0)).abs() < 0.05, "an S at {amp}");
            assert!((d.reduction() + 9.0).abs() < 0.5);
            let vowel = through(d.as_mut(), &sine(400.0, amp, 24_000)).0;
            assert!((level_at(&vowel[19_200..], 400.0) / amp - 1.0).abs() < 0.02, "a vowel at {amp}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn an_automatic_release_is_quick_after_a_hit_and_slow_after_a_loud_passage() {
        // The time to come back within a decibel after `long` frames of a loud tone.
        let back = |long: usize| {
            let mut c = made(EffectKind::Compressor, &[(0, -30.0), (2, 1.0), (3, 200.0), (9, 1.0)]);
            let mut x = sine(1000.0, 0.9, long);
            x.extend(sine(1000.0, 0.02, 96_000));
            let out = through(c.as_mut(), &x).0;
            let quiet = out[long..].chunks(480).map(peak).position(|p| p > 0.02 * 0.89);
            quiet.unwrap_or(200)
        };
        let (hit, passage) = (back(960), back(96_000));
        assert!(hit * 2 < passage && hit < 60, "{hit} {passage}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn one_knob_makes_it_louder_under_the_ceiling_in_every_style() {
        let tones = [(80.0, 0.12), (700.0, 0.08), (6000.0, 0.04)].map(|(hz, amp)| sine(hz, amp, 48_000));
        let x: Vec<f32> = (0..48_000).map(|i| tones.iter().map(|t| t[i]).sum()).collect();
        let loud = |style: usize, amount: f32| {
            let mut fx = made(EffectKind::Loud, &[(0, amount), (1, style as f32)]);
            let out = through(fx.as_mut(), &x).0;
            assert!(peak(&out) <= db_to_gain(-0.5) + 1e-6);
            let power = |x: &[f32]| x[24_000..].iter().map(|v| v * v).sum::<f32>();
            10.0 * (power(&out) / power(&x)).log10()
        };
        for (style, name) in LOUD_STYLES.iter().enumerate() {
            let (none, some, all) = (loud(style, 0.0), loud(style, 0.4), loud(style, 1.0));
            assert!(none.abs() < 0.2 && some > 1.5 && all > some + 1.0, "{name}: {none} {some} {all}");
        }
    }
}
