//! What the effects are built from: smoothed knobs, four-times oversampling, band
//! splits, delay lines with smooth reads and the pair of phase shifters behind frequency shifting.

use std::f32::consts::{PI, SQRT_2, TAU};

use super::{MOST, Transport};
use crate::dsp::fast_sin;

/// The soft knee of a valve: near `x` when small, exactly +-1 from +-3 on, within 3% of tanh between.
#[inline]
pub fn bend(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    let q = x * x;
    x * (27.0 + q) / (27.0 + 9.0 * q)
}

/// The resonance at which a state-variable filter is as flat in its pass band as can be. The low and high passes a
/// knob tunes are of that kind: they take a jump of the knob in their stride, where a plain second-order filter
/// rings out of it at many times the level.
pub const FLAT: f32 = 0.296;

/// `a` to `b` by `t`.
#[inline]
pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A knob that moves in a straight line over each block instead of jumping.
#[derive(Clone, Copy, Debug)]
pub struct Glide(f32);

impl Default for Glide {
    fn default() -> Self {
        Self(f32::NAN)
    }
}

impl Glide {
    /// The way from where the knob was to `target` over `n` frames; the first call starts there.
    pub fn to(&mut self, target: f32, n: usize) -> Ramp {
        let from = if self.0.is_nan() { target } else { self.0 };
        self.0 = target;
        Ramp { from, step: (target - from) / n.max(1) as f32 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Ramp {
    from: f32,
    step: f32,
}

impl Ramp {
    /// Its value at frame `i`.
    #[inline]
    pub fn at(&self, i: usize) -> f32 {
        self.from + self.step * (i + 1) as f32
    }

    /// Nothing from end to end.
    pub fn is_silent(&self) -> bool {
        self.from == 0.0 && self.step == 0.0
    }

    /// The way from frame `i` on.
    pub fn after(&self, i: usize) -> Ramp {
        Ramp { from: self.from + self.step * i as f32, step: self.step }
    }

    pub fn plus(&self, other: Ramp) -> Ramp {
        Ramp { from: self.from + other.from, step: self.step + other.step }
    }

    /// The same way, `by` further on: a delay read after a block of `by` frames has gone in.
    pub fn past(&self, by: usize) -> Ramp {
        Ramp { from: self.from + by as f32, step: self.step }
    }

    /// The same way `by` times as far.
    pub fn times(&self, by: f32) -> Ramp {
        Ramp { from: self.from * by, step: self.step * by }
    }
}

/// Blends the dry sound back over the wet: `out` holds the wet and takes the blend.
pub fn blend(out: &mut [f32], dry: &[f32], wet: Ramp) {
    for (i, (o, d)) in out.iter_mut().zip(dry).enumerate() {
        *o = mix(*d, *o, wet.at(i));
    }
}

/// A level follower: up over the attack, down over the release, each a one-pole coefficient.
#[inline]
pub fn follow(env: f32, level: f32, attack: f32, release: f32) -> f32 {
    level + (env - level) * if level > env { attack } else { release }
}

/// Holds stereo sound back by a whole number of frames, a block at a time: the dry path beside a late wet one.
#[derive(Debug)]
pub struct Late {
    buf: [Vec<f32>; 2],
    by: usize,
}

impl Late {
    pub fn new(by: usize) -> Self {
        Self { buf: [vec![0.0; by + MOST], vec![0.0; by + MOST]], by }
    }

    /// Takes side `ch`'s next block and gives the one `by` frames before it.
    pub fn run(&mut self, ch: usize, x: &[f32], out: &mut [f32]) {
        let (n, b) = (x.len(), &mut self.buf[ch]);
        b[self.by..self.by + n].copy_from_slice(x);
        out[..n].copy_from_slice(&b[..n]);
        b.copy_within(n..n + self.by, 0);
    }

    pub fn clear(&mut self) {
        self.buf.iter_mut().for_each(|b| b.fill(0.0));
    }
}

/// Coefficients each side of the middle in the filters between one and two, and two and four, times the rate.
const OUTER: usize = 16;
const INNER: usize = 6;

/// A linear-phase half-band filter's side taps: a sinc under a Kaiser window, 75 dB down in the stop band.
fn half_band<const K: usize>() -> [f32; K] {
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..30 {
            term *= (x / 2.0 / f64::from(k)).powi(2);
            sum += term;
        }
        sum
    };
    let beta = 7.3;
    let mut c = [0.0; K];
    for (j, c) in c.iter_mut().enumerate() {
        let k = (2 * j + 1) as f64;
        let w = bessel(beta * (1.0 - (k / (2 * K) as f64).powi(2)).sqrt()) / bessel(beta);
        let sign = if j % 2 == 0 { 1.0 } else { -1.0 };
        *c = (2.0 * sign / (std::f64::consts::PI * k) * w) as f32;
    }
    // Unity gain at 0 Hz: the pairs add up to one.
    let sum: f32 = c.iter().sum::<f32>() * 2.0;
    c.map(|v| v / sum)
}

/// The most frames a filter takes in one go: a block at twice the rate.
const WIDE: usize = 2 * MOST;

/// One half-band filter's memory, then the block in hand.
#[derive(Debug)]
struct Lane<const K: usize>(Vec<f32>);

impl<const K: usize> Lane<K> {
    const PAST: usize = 2 * K - 1;

    fn new() -> Self {
        Self(vec![0.0; Self::PAST + WIDE])
    }

    fn take(&mut self, x: &[f32]) {
        self.0[Self::PAST..Self::PAST + x.len()].copy_from_slice(x);
    }

    /// The side taps over the block in hand.
    fn sides(&self, c: &[f32; K], out: &mut [f32]) {
        let n = out.len();
        out.fill(0.0);
        let pair = |j: usize| (&self.0[K - 1 - j..][..n], &self.0[K + j..][..n]);
        // Two taps a pass, so the sums stay in registers longer.
        for (j, c) in c.as_chunks::<2>().0.iter().enumerate() {
            let ((a0, b0), (a1, b1)) = (pair(2 * j), pair(2 * j + 1));
            for i in 0..n {
                out[i] += c[0] * (a0[i] + b0[i]) + c[1] * (a1[i] + b1[i]);
            }
        }
    }

    fn done(&mut self, n: usize) {
        self.0.copy_within(n..n + Self::PAST, 0);
    }
}

/// Up to twice the rate and back.
#[derive(Debug)]
struct Double<const K: usize> {
    c: [f32; K],
    up: Lane<K>,
    even: Lane<K>,
    odd: Lane<K>,
}

impl<const K: usize> Double<K> {
    fn new() -> Self {
        Self { c: half_band(), up: Lane::new(), even: Lane::new(), odd: Lane::new() }
    }

    fn up(&mut self, x: &[f32], out: &mut [f32]) {
        let n = x.len();
        let mut side = [0.0; WIDE];
        self.up.take(x);
        self.up.sides(&self.c, &mut side[..n]);
        for (i, o) in out.as_chunks_mut::<2>().0.iter_mut().enumerate().take(n) {
            *o = [side[i], self.up.0[i + K]];
        }
        self.up.done(n);
    }

    fn down(&mut self, x: &[f32], out: &mut [f32]) {
        let n = out.len();
        let (mut e, mut o) = ([0.0; WIDE], [0.0; WIDE]);
        for (i, p) in x.as_chunks::<2>().0.iter().enumerate().take(n) {
            (e[i], o[i]) = (p[0], p[1]);
        }
        self.even.take(&e[..n]);
        self.odd.take(&o[..n]);
        self.even.sides(&self.c, out);
        for (i, y) in out.iter_mut().enumerate() {
            *y = 0.5 * (*y + self.odd.0[i + K - 1]);
        }
        self.even.done(n);
        self.odd.done(n);
    }

    fn clear(&mut self) {
        for l in [&mut self.up, &mut self.even, &mut self.odd] {
            l.0.fill(0.0);
        }
    }
}

/// Runs a shaper at four times the rate, so the overtones it makes do not fold back down. Linear phase.
#[derive(Debug)]
pub struct Over {
    outer: [Double<OUTER>; 2],
    inner: [Double<INNER>; 2],
    /// One sample at twice the rate, which makes the whole delay a whole number of frames.
    last: [f32; 2],
}

impl Over {
    /// The frames the sound comes out late by.
    pub const LATENCY: usize = 2 * OUTER - 1 + INNER;

    pub fn new() -> Self {
        Self { outer: [Double::new(), Double::new()], inner: [Double::new(), Double::new()], last: [0.0; 2] }
    }

    /// Side `ch`'s block in place through `f`, which shapes four samples for each.
    #[inline]
    pub fn run(&mut self, ch: usize, x: &mut [f32], f: impl FnOnce(&mut [f32])) {
        let n = x.len();
        let (mut two, mut four) = ([0.0; 2 * MOST], [0.0; 4 * MOST]);
        let (two, four) = (&mut two[..2 * n], &mut four[..4 * n]);
        self.outer[ch].up(x, two);
        self.inner[ch].up(two, four);
        f(four);
        self.inner[ch].down(four, two);
        two.rotate_right(1);
        std::mem::swap(&mut two[0], &mut self.last[ch]);
        self.outer[ch].down(two, x);
    }

    pub fn clear(&mut self) {
        self.outer.iter_mut().for_each(Double::clear);
        self.inner.iter_mut().for_each(Double::clear);
        self.last = [0.0; 2];
    }
}

/// Left and right.
pub type Pair = [f32; 2];

/// Splits stereo sound at a frequency into two bands that add back up flat (Linkwitz-Riley, 24 dB an octave).
#[derive(Clone, Copy, Debug, Default)]
pub struct Split {
    g: f32,
    d: f32,
    s: [Pair; 4],
}

impl Split {
    pub fn set(&mut self, freq: f32, rate: f32) {
        self.g = (PI * (freq / rate).clamp(1e-5, 0.49)).tan();
        self.d = 1.0 / (1.0 + self.g * (self.g + SQRT_2));
    }

    /// The low band and the high band.
    #[inline]
    pub fn run(&mut self, x: Pair) -> (Pair, Pair) {
        let (g, d) = (self.g, self.d);
        let [s1, s2, s3, s4] = &mut self.s;
        let (mut low, mut high) = ([0.0; 2], [0.0; 2]);
        for c in 0..2 {
            let h = (x[c] - (g + SQRT_2) * s1[c] - s2[c]) * d;
            let b = g * h + s1[c];
            let l = g * b + s2[c];
            s1[c] = g * h + b;
            s2[c] = g * b + l;
            let h2 = (l - (g + SQRT_2) * s3[c] - s4[c]) * d;
            let b2 = g * h2 + s3[c];
            low[c] = g * b2 + s4[c];
            s3[c] = g * h2 + b2;
            s4[c] = g * b2 + low[c];
            // Both bands together are an all-pass of the input, which the first stage has at hand.
            high[c] = x[c] - 2.0 * SQRT_2 * b - low[c];
        }
        (low, high)
    }

    /// The input turned as [`Self::run`]'s bands are, for a band split off elsewhere to stay in step.
    #[inline]
    pub fn turn(&mut self, x: Pair) -> Pair {
        let (g, d) = (self.g, self.d);
        let [s1, s2, ..] = &mut self.s;
        let mut out = [0.0; 2];
        for c in 0..2 {
            let h = (x[c] - (g + SQRT_2) * s1[c] - s2[c]) * d;
            let b = g * h + s1[c];
            let l = g * b + s2[c];
            s1[c] = g * h + b;
            s2[c] = g * b + l;
            out[c] = x[c] - 2.0 * SQRT_2 * b;
        }
        out
    }

    pub fn clear(&mut self) {
        self.s = [[0.0; 2]; 4];
    }
}

/// A one-pole low pass on both sides; the input less it is the high pass.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pole {
    a: f32,
    y: Pair,
}

impl Pole {
    pub fn set(&mut self, freq: f32, rate: f32) {
        self.a = 1.0 - (-TAU * (freq / rate).min(0.49)).exp();
    }

    #[inline]
    pub fn low(&mut self, x: Pair) -> Pair {
        for (y, x) in self.y.iter_mut().zip(x) {
            *y += (x - *y) * self.a;
        }
        self.y
    }

    #[inline]
    pub fn high(&mut self, x: Pair) -> Pair {
        let l = self.low(x);
        [x[0] - l[0], x[1] - l[1]]
    }

    pub fn clear(&mut self) {
        self.y = [0.0; 2];
    }
}

/// A stereo delay line read between its samples on a smooth curve.
#[derive(Debug)]
pub struct Line {
    buf: Vec<Pair>,
    at: usize,
}

impl Line {
    pub fn new(frames: usize) -> Self {
        Self { buf: vec![[0.0; 2]; (frames + 4).next_power_of_two()], at: 0 }
    }

    #[inline]
    pub fn push(&mut self, x: Pair) {
        self.at = (self.at + 1) & (self.buf.len() - 1);
        self.buf[self.at] = x;
    }

    /// The frame `back` frames before the newest.
    #[inline]
    pub fn whole(&self, back: usize) -> Pair {
        self.buf[self.at.wrapping_sub(back) & (self.buf.len() - 1)]
    }

    /// Side `ch`, `delay` frames (1 or more) before the newest.
    #[inline]
    pub fn read(&self, ch: usize, delay: f32) -> f32 {
        let d = delay.clamp(1.0, (self.buf.len() - 3) as f32);
        let i = d as usize;
        let f = d - i as f32;
        hermite([i - 1, i, i + 1, i + 2].map(|k| self.whole(k)[ch]), f)
    }

    pub fn clear(&mut self) {
        self.buf.fill([0.0; 2]);
    }
}

/// One side of a delay read and written a block at a time: any [`MOST`] frames of it lie in a row.
#[derive(Debug)]
pub struct Ring {
    buf: Vec<f32>,
    /// A power of two; past it lies a copy of the first frames.
    len: usize,
    at: usize,
}

impl Ring {
    const GUARD: usize = MOST + 4;

    pub fn new(frames: usize) -> Self {
        let len = (frames + 2 * Self::GUARD).next_power_of_two();
        Self { buf: vec![0.0; len + Self::GUARD], len, at: 0 }
    }

    pub fn put(&mut self, x: &[f32]) {
        let first = x.len().min(self.len - self.at);
        self.buf[self.at..self.at + first].copy_from_slice(&x[..first]);
        self.buf[..x.len() - first].copy_from_slice(&x[first..]);
        if self.at < Self::GUARD || first < x.len() {
            self.buf.copy_within(..Self::GUARD, self.len);
        }
        self.at = (self.at + x.len()) & (self.len - 1);
    }

    /// `n` frames in a row, the first of them `back` frames before the next to be put.
    #[inline]
    pub fn from(&self, back: usize, n: usize) -> &[f32] {
        &self.buf[self.at.wrapping_sub(back) & (self.len - 1)..][..n]
    }

    /// Fills `out` with the frames `delay` before each of the next to be put, the delay moving in a line.
    pub fn read(&self, delay: Ramp, out: &mut [f32]) {
        let n = out.len();
        let whole = delay.at(0) as usize;
        if delay.at(n - 1) as usize == whole {
            let x = self.from(whole + 1, n + 1);
            for (i, (o, x)) in out.iter_mut().zip(x.windows(2)).enumerate() {
                *o = mix(x[1], x[0], delay.at(i) - whole as f32);
            }
        } else {
            for (i, o) in out.iter_mut().enumerate() {
                let d = delay.at(i);
                let whole = d as usize;
                let x = self.from(whole + 1 - i.min(whole), 2);
                *o = mix(x[1], x[0], d - whole as f32);
            }
        }
    }

    /// As [`Self::read`], on a smooth curve through the frames each side, for a delay that is always on the move.
    /// The delay is 2 or more past the frames asked for.
    pub fn sweep(&self, delay: Ramp, out: &mut [f32]) {
        let mut i = 0;
        while i < out.len() {
            // A stretch over which the whole part of the delay stays the same reads frames in a row.
            let whole = delay.at(i) as usize;
            let mut end = i + 1;
            while end < out.len() && delay.at(end) as usize == whole {
                end += 1;
            }
            let x = self.from(whole + 2 - i.min(whole), end - i + 3);
            for ((k, o), x) in out[i..end].iter_mut().enumerate().zip(x.windows(4)) {
                *o = hermite([x[3], x[2], x[1], x[0]], delay.at(i + k) - whole as f32);
            }
            i = end;
        }
    }

    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

/// Between the middle two of four frames at `f` of the way, through both at the slope of their neighbours.
#[inline]
pub fn hermite([a, b, c, d]: [f32; 4], f: f32) -> f32 {
    let (c1, c3) = (0.5 * (c - a), 1.5 * (b - c) + 0.5 * (d - a));
    let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    ((c3 * f + c2) * f + c1) * f + b
}

/// Two chains of all-passes a quarter turn apart over almost the whole band (after Olli Niemitalo's design), so a
/// sound can be moved in frequency one way only.
#[derive(Clone, Copy, Debug, Default)]
pub struct Quadrature {
    /// Each stage's last two inputs and outputs.
    z: [[[f32; 4]; 4]; 2],
    late: f32,
}

const TURN: [[f32; 4]; 2] =
    [[0.479_400_86, 0.876_218_5, 0.976_597_6, 0.997_499_3], [0.161_758_5, 0.733_028_94, 0.945_349_7, 0.990_599_2]];

impl Quadrature {
    /// The input and its quarter turn, in step with each other.
    #[inline]
    pub fn run(&mut self, x: f32) -> (f32, f32) {
        let mut out = [x; 2];
        for ((v, chain), z) in out.iter_mut().zip(&TURN).zip(&mut self.z) {
            for (a, z) in chain.iter().zip(z) {
                let y = a * (*v + z[3]) - z[1];
                *z = [*v, z[0], y, z[2]];
                *v = y;
            }
        }
        (std::mem::replace(&mut self.late, out[0]), out[1])
    }
}

/// The phase of a slow wave, in turns: free at a rate, or tied to the beat.
#[derive(Clone, Copy, Debug, Default)]
pub struct Turn(f32);

impl Turn {
    /// Where the wave stands at each frame of a block (not wrapped); with `beats` over 0 it takes that many a turn
    /// and starts where the song has it.
    pub fn over(&mut self, hz: f32, beats: f32, t: &Transport, n: usize, rate: f32) -> Ramp {
        let mut hz = hz;
        if beats > 0.0 && t.bpm > 0.0 {
            hz = (t.bpm / 60.0) as f32 / beats;
            if t.playing {
                self.0 = (t.beat / f64::from(beats)).rem_euclid(1.0) as f32;
            }
        }
        let (from, step) = (self.0, hz / rate);
        self.0 = (from + step * n as f32).fract();
        Ramp { from, step }
    }
}

/// The names of [`wave`]'s shapes.
pub const WAVES: [&str; 5] = ["Sine", "Triangle", "Square", "Saw up", "Saw down"];

/// A slow wave of `shape` (of [`WAVES`]) at `phase` turns, 0 to 1, rounded so its jumps do not click.
#[inline]
pub fn wave(shape: usize, phase: f32) -> f32 {
    const EDGE: f32 = 0.02;
    let p = phase - phase.floor();
    match shape {
        0 => 0.5 + 0.5 * fast_sin(p),
        1 => 1.0 - (2.0 * p - 1.0).abs(),
        2 => (p / EDGE).min((0.5 - p) / EDGE + 1.0).clamp(0.0, 1.0),
        3 => {
            if p < 1.0 - EDGE {
                p / (1.0 - EDGE)
            } else {
                (1.0 - p) / EDGE
            }
        }
        _ => {
            if p < EDGE {
                p / EDGE
            } else {
                (1.0 - p) / (1.0 - EDGE)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::*;

    #[test]
    fn the_knee_follows_tanh_and_ends_at_one() {
        for k in -1000..1000 {
            let x = k as f32 * 0.013;
            assert!((bend(x) - x.tanh()).abs() < 0.03 && bend(x).abs() <= 1.000_001, "{x}");
        }
        assert_eq!(bend(3.0), 1.0);
    }

    /// Runs `x` through `f` a block at a time.
    fn blocks(x: &[f32], mut f: impl FnMut(&mut [f32])) -> Vec<f32> {
        let mut y = x.to_vec();
        y.chunks_mut(MOST).for_each(&mut f);
        y
    }

    #[test]
    fn oversampling_alone_only_delays() {
        let mut o = Over::new();
        let x = sine(9_000.0, 0.5, 4000);
        let y = blocks(&x, |b| o.run(0, b, |_| {}));
        for i in 500..4000 {
            assert!((y[i] - x[i - Over::LATENCY]).abs() < 1e-3, "{i}: {} {}", y[i], x[i - Over::LATENCY]);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn oversampling_keeps_a_shaper_from_folding() {
        // The third overtone of 11 kHz lands at 33 kHz, which folds to 15 kHz.
        let x = sine(11_000.0, 1.0, 9600);
        let shape = |b: &mut [f32]| b.iter_mut().for_each(|v| *v = bend(*v * 3.0));
        let plain = blocks(&x, shape);
        let mut o = Over::new();
        let over = blocks(&x, |b| o.run(0, b, shape));
        let (a, b) = (level_at(&plain[1000..], 15_000.0), level_at(&over[1000..], 15_000.0));
        assert!(a > 0.1 && b < a * 0.003, "{a} {b}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_split_bands_add_up_flat_and_part_the_sound() {
        for hz in [100.0, 1000.0, 5000.0] {
            let mut s = Split::default();
            s.set(1000.0, RATE);
            let (low, both): (Vec<f32>, Vec<f32>) =
                sine(hz, 0.5, 9600).into_iter().map(|v| s.run([v, v])).map(|(l, h)| (l[0], l[0] + h[0])).unzip();
            assert!((peak(&both[4800..]) - 0.5).abs() < 0.01, "{hz} is flat: {}", peak(&both[4800..]));
            let want = if hz < 500.0 {
                0.5
            } else if hz > 2000.0 {
                0.0
            } else {
                0.25
            };
            assert!((peak(&low[4800..]) - want).abs() < 0.01, "{hz}");
        }
    }

    #[test]
    fn a_curved_read_lands_between_samples() {
        let mut l = Line::new(64);
        for v in sine(1000.0, 1.0, 60) {
            l.push([v, -v]);
        }
        let want = (TAU * 1000.0 * (59.0 - 10.5) / RATE).sin();
        assert!((l.read(0, 10.5) - want).abs() < 1e-4 && (l.read(1, 10.5) + want).abs() < 1e-4);
        assert_eq!(l.read(0, 10.0), l.whole(10)[0]);
    }

    #[test]
    fn a_block_delay_reads_whole_split_and_moving_delays_across_its_seam() {
        let mut r = Ring::new(100);
        let x = sine(300.0, 1.0, 4000);
        let at = |t: f32| (TAU * 300.0 * t / RATE).sin();
        for (k, c) in x.as_chunks::<50>().0.iter().enumerate() {
            let now = (k * 50) as f32;
            if k > 4 {
                let mut out = [0.0; 50];
                for (from, step) in [(80.0, 0.0), (80.25, 0.0), (90.0, 0.13)] {
                    let mut g = Glide::default();
                    let _ = g.to(from, 50);
                    let ramp = g.to(from + step * 50.0, 50);
                    r.read(ramp, &mut out);
                    for (i, o) in out.iter().enumerate() {
                        assert!((o - at(now + i as f32 - ramp.at(i))).abs() < 1e-3, "{k} {from} {i}");
                    }
                    r.sweep(ramp, &mut out);
                    for (i, o) in out.iter().enumerate() {
                        assert!((o - at(now + i as f32 - ramp.at(i))).abs() < 1e-4, "sweep {k} {from} {i}");
                    }
                }
            }
            r.put(c);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_quadrature_pair_is_a_quarter_turn_apart() {
        for hz in [50.0, 1000.0, 15_000.0] {
            let mut q = Quadrature::default();
            let out: Vec<_> = sine(hz, 1.0, 9600).into_iter().map(|v| q.run(v)).collect();
            assert!(out[4800..].iter().all(|(a, b)| (a.hypot(*b) - 1.0).abs() < 0.02), "{hz}");
        }
    }

    #[test]
    fn slow_waves_stay_in_range_without_jumps() {
        for s in 0..WAVES.len() {
            let v: Vec<f32> = (0..=2000).map(|i| wave(s, i as f32 / 1000.0)).collect();
            assert!(v.iter().all(|v| (-1e-6..=1.0 + 1e-6).contains(v)), "{s}");
            assert!(v.windows(2).all(|w| (w[0] - w[1]).abs() < 0.06), "{s}");
            assert!(peak(&v) > 0.99);
        }
    }
}
