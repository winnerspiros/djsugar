//! A voice's filters: state-variable low, high, band, notch and peak, a saturating ladder, a tuned comb and a mouth.
//! Knobs are read once a tick and glide across it, so sweeps make no steps.

use std::f32::consts::PI;

use super::TICK;
use crate::instrument::wavetable::vowel;

pub const TYPES: [&str; 12] =
    ["Off", "Low 12", "Low 24", "High 12", "High 24", "Band 12", "Band 24", "Notch", "Peak", "Ladder", "Comb", "Vowel"];
/// The ways a filter's drive bends what goes in.
pub const DRIVES: [&str; 4] = ["Soft", "Hard", "Fold", "Crush"];
const LADDER: u8 = 9;
const COMB: u8 = 10;
const VOWEL: u8 = 11;
/// The damping of a steep pair's second half.
const GENTLE: f32 = 1.848;
/// Frames a comb can look back, so its lowest note is under 24 Hz at 48 kHz.
const LINE: usize = 2048;

/// Two sides of up to a tick of sound.
pub type Pair = [[f32; TICK]; 2];

/// Where a filter's knobs stand at the end of a tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct Knobs {
    pub kind: u8,
    pub hz: f32,
    /// 0 to 1.
    pub res: f32,
    pub drive: f32,
    /// One of [`DRIVES`].
    pub shape: u8,
    pub mix: f32,
}

#[derive(Debug)]
pub struct Filter {
    kind: u8,
    /// Both sides were running, not the left alone.
    wide: bool,
    /// Coefficients at the end of the last tick; `None` before the first.
    last: Option<([f32; 3], f32)>,
    s: [[f32; 2]; 6],
    line: Vec<[f32; 2]>,
    at: usize,
    /// The last frame into the drive.
    into: [f32; 2],
}

/// A soft limit to -1..1 that is straight near zero.
#[inline]
pub fn soft(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

/// Bends `x`, `up` times as loud, by one of [`DRIVES`]. The first three give the mean of the bend between a frame
/// and the last (from its area), so the harmonics it makes hardly fold back as noise.
fn drive(shape: u8, up: f32, amount: f32, x: &mut [f32], last: &mut f32) {
    let down = up.powf(-0.4);
    match shape {
        1 => {
            mean(x, up, down, last, |x| x.clamp(-1.0, 1.0), |x| if x.abs() < 1.0 { x * x * 0.5 } else { x.abs() - 0.5 })
        }
        2 => mean(x, up, down.max(0.5), last, f32::sin, |x| -x.cos()),
        3 => {
            let steps = 2.0 + 120.0 * (1.0 - amount).powi(3);
            x.iter_mut().for_each(|x| *x = (*x * steps + 128.5) as i32 as f32 / steps - 128.0 / steps);
        }
        _ => mean(x, up, down, last, |x| x / (1.0 + x * x).sqrt(), |x| (1.0 + x * x).sqrt()),
    }
}

/// `bend` averaged between frames, `area` being what it adds up to from nought.
#[inline(always)]
fn mean(x: &mut [f32], up: f32, down: f32, last: &mut f32, bend: impl Fn(f32) -> f32, area: impl Fn(f32) -> f32) {
    let mut from = *last;
    for x in x {
        let to = *x * up;
        let step = to - from;
        let y = if step.abs() > 0.05 { (area(to) - area(from)) / step } else { bend((to + from) * 0.5) };
        (*x, from) = (y * down, to);
    }
    *last = from;
}

/// What a state-variable step multiplies by, for a bend `g` and a damping `k`.
fn factors(g: f32, k: f32) -> [f32; 3] {
    let a = 1.0 / (1.0 + g * (g + k));
    [a, g * a, g * g * a]
}

/// One state-variable step on side `c`: low and band. Written so that little of it waits for the step before.
#[inline(always)]
fn step(s: &mut [[f32; 2]], c: usize, a: &[f32; 3], x: f32) -> (f32, f32) {
    let (s1, s2) = (s[0][c], s[1][c]);
    let rest = x - s2;
    let b = a[0] * s1 + a[1] * rest;
    let l = s2 + (a[1] * s1 + a[2] * rest);
    s[0][c] = 2.0 * b - s1;
    s[1][c] = 2.0 * l - s2;
    (l, b)
}

/// Three factors on their way across a tick.
struct Ramp {
    at: [f32; 3],
    per: [f32; 3],
}

impl Ramp {
    fn new(from: [f32; 3], to: [f32; 3], part: f32) -> Self {
        Self { at: from, per: [0, 1, 2].map(|i| (to[i] - from[i]) * part) }
    }

    #[inline(always)]
    fn next(&mut self) -> [f32; 3] {
        for (at, per) in self.at.iter_mut().zip(self.per) {
            *at += per;
        }
        self.at
    }
}

impl Default for Filter {
    fn default() -> Self {
        Self::new()
    }
}

impl Filter {
    pub fn new() -> Self {
        Self { kind: 0, wide: false, last: None, s: [[0.0; 2]; 6], line: vec![[0.0; 2]; LINE], at: 0, into: [0.0; 2] }
    }

    /// Silent and still, for a new note.
    pub fn reset(&mut self) {
        self.last = None;
        self.s = [[0.0; 2]; 6];
        self.into = [0.0; 2];
        if self.kind == COMB {
            self.line.fill([0.0; 2]);
        }
    }

    /// Filters `n` frames of `x`; with `wide` off only its left side.
    pub fn run(&mut self, k: &Knobs, x: &mut Pair, n: usize, wide: bool, rate: f32) {
        if k.kind == 0 || k.mix <= 0.0 {
            return;
        }
        if k.kind != self.kind {
            // Cleared under its old type too, so a comb left and come back to does not ring on.
            self.reset();
            self.kind = k.kind;
        }
        if wide && !self.wide {
            self.s.iter_mut().for_each(|s| s[1] = s[0]);
            self.into[1] = self.into[0];
            if k.kind == COMB {
                self.line.iter_mut().for_each(|s| s[1] = s[0]);
            }
        }
        self.wide = wide;
        let dry = *x;
        let sides = if wide { 2 } else { 1 };
        if k.drive > 0.0 {
            let up = 1.0 + 23.0 * k.drive * k.drive;
            for (x, into) in x[..sides].iter_mut().zip(&mut self.into) {
                drive(k.shape, up, k.drive, &mut x[..n], into);
            }
        }
        if wide {
            self.shape::<2>(k, x, n, rate)
        } else {
            self.shape::<1>(k, x, n, rate)
        }
        if k.mix < 1.0 {
            for (x, d) in x[..sides].iter_mut().zip(&dry) {
                for (x, d) in x[..n].iter_mut().zip(d) {
                    *x = d + (*x - d) * k.mix;
                }
            }
        }
    }

    fn shape<const SIDES: usize>(&mut self, k: &Knobs, x: &mut Pair, n: usize, rate: f32) {
        let hz = k.hz.clamp(20.0, (rate * 0.45).min(20_000.0));
        let bend = |hz: f32| (PI * hz / rate).tan();
        let res = k.res.clamp(0.0, 1.0);
        let to = match k.kind {
            LADDER => ([bend(hz), 0.0, 0.0], 3.95 * res),
            COMB => ([rate / hz, 0.0, 0.0], 0.995 * (1.0 - (1.0 - res).powi(3))),
            VOWEL => {
                let v = vowel((hz / 80.0).log2() / 7.0);
                (v.map(|hz| bend(hz.min(rate * 0.45))), 0.25 - 0.2 * res)
            }
            // The low and high pairs' first halves are the sharper, flat with the second when there is no resonance.
            2 | 4 => ([bend(hz), 0.0, 0.0], 0.765 * (1.0 - res) + 0.05 * res),
            _ => ([bend(hz), 0.0, 0.0], std::f32::consts::SQRT_2 * (1.0 - res) + 0.05 * res),
        };
        let from = self.last.replace(to).unwrap_or(to);
        let part = 1.0 / n as f32;
        let (mut g, mut q) = (from.0[0], from.1);
        let (dg, dq) = ((to.0[0] - g) * part, (to.1 - q) * part);
        match k.kind {
            LADDER => {
                for i in 0..n {
                    (g, q) = (g + dg, q + dq);
                    let one = 1.0 / (1.0 + g);
                    let p = g * one;
                    let p2 = p * p;
                    let whole = 1.0 / (1.0 + q * p2 * p2);
                    for (c, x) in x.iter_mut().enumerate().take(SIDES) {
                        let s = &mut self.s;
                        let held = ((s[0][c] * p + s[1][c]) * p2 + s[2][c] * p + s[3][c]) * one;
                        let mut y = soft((x[i] * (1.0 + 0.5 * q) - q * held) * whole);
                        for s in &mut s[..4] {
                            let v = (y - s[c]) * p;
                            y = v + s[c];
                            s[c] = y + v;
                        }
                        x[i] = y;
                    }
                }
            }
            COMB => {
                // Eased highs in the loop, as a string loses them.
                for i in 0..n {
                    (g, q) = (g + dg, q + dq);
                    let back = (g - 0.5).clamp(1.0, (LINE - 2) as f32);
                    let whole = back as usize;
                    let part = back - whole as f32;
                    let a = self.line[(self.at + LINE - whole) % LINE];
                    let b = self.line[(self.at + LINE - whole - 1) % LINE];
                    for (c, x) in x.iter_mut().enumerate().take(SIDES) {
                        let y = a[c] + (b[c] - a[c]) * part;
                        self.s[0][c] += (y - self.s[0][c]) * 0.7;
                        let out = x[i] + self.s[0][c] * q;
                        self.line[self.at][c] = out;
                        x[i] = out * (1.0 - 0.6 * q);
                    }
                    self.at = (self.at + 1) % LINE;
                }
            }
            VOWEL => {
                let mut a: [Ramp; 3] =
                    [0, 1, 2].map(|f| Ramp::new(factors(from.0[f], from.1), factors(to.0[f], to.1), part));
                for i in 0..n {
                    q += dq;
                    let mut out = [0.0; SIDES];
                    for (f, a) in a.iter_mut().enumerate() {
                        let a = a.next();
                        for (c, out) in out.iter_mut().enumerate() {
                            let (_, b) = step(&mut self.s[f * 2..], c, &a, x[c][i]);
                            *out += b * q * [2.2, 1.5, 1.0][f];
                        }
                    }
                    for (x, out) in x.iter_mut().zip(out) {
                        x[i] = out;
                    }
                }
            }
            kind => {
                // How much of the low, band and high parts comes out.
                let steep = matches!(kind, 2 | 4 | 6);
                let pick = match kind {
                    1 | 2 => [1.0, 0.0, 0.0],
                    3 | 4 => [0.0, 0.0, 1.0],
                    5 | 6 => [0.0, 1.0, 0.0],
                    7 => [1.0, 0.0, 1.0],
                    _ => [-1.0, 0.0, 1.0],
                };
                // A band is brought to one at its middle, a sharp peak kept from blasting.
                let band = matches!(kind, 5 | 6);
                let trim = 1.0 / (1.0 + res * 0.7);
                let mut a = Ramp::new(factors(from.0[0], from.1), factors(to.0[0], to.1), part);
                let second = |g: f32, k: f32| factors(g, if band { k } else { GENTLE });
                let mut a2 = Ramp::new(second(from.0[0], from.1), second(to.0[0], to.1), part);
                for i in 0..n {
                    q += dq;
                    let a = a.next();
                    let [low, mid, high] = if band { [0.0, q, 0.0] } else { pick.map(|p| p * trim) };
                    for (c, x) in x.iter_mut().enumerate().take(SIDES) {
                        let (l, b) = step(&mut self.s, c, &a, x[i]);
                        x[i] = l * low + b * mid + (x[i] - q * b - l) * high;
                    }
                    if steep {
                        let a = a2.next();
                        for (c, x) in x.iter_mut().enumerate().take(SIDES) {
                            let (l, b) = step(&mut self.s[2..], c, &a, x[i]);
                            x[i] = l * pick[0] + b * pick[1] * q + (x[i] - GENTLE * b - l) * pick[2];
                        }
                    }
                }
            }
        }
    }
}

/// How loud a filter so set lets a quiet tone through at each of `hz`, in dB, for a picture of it.
pub fn response(k: &Knobs, hz: &[f32], rate: f32) -> Vec<f32> {
    // What a click leaves behind it, long enough for a comb's or a sharp peak's ring.
    const TICKS: usize = 128;
    const CLICK: f32 = 1e-3;
    let mut f = Filter::new();
    let mut ring = Vec::with_capacity(TICKS * TICK);
    for t in 0..=TICKS {
        // The first tick settles the knobs in silence.
        let mut x: Pair = [[0.0; TICK]; 2];
        x[0][0] = if t == 1 { CLICK } else { 0.0 };
        f.run(k, &mut x, TICK, false, rate);
        if t > 0 {
            ring.extend(x[0].map(|v| v / CLICK));
        }
    }
    let level = |hz: f32| {
        let (sin, cos) = (std::f32::consts::TAU * hz / rate).sin_cos();
        // Turned back step by step, summing as it goes.
        let (re, im) = ring.iter().rev().fold((0.0, 0.0), |(re, im), v| (v + re * cos - im * sin, re * sin + im * cos));
        20.0 * f32::hypot(re, im).max(1e-6).log10()
    };
    hz.iter().map(|&h| level(h)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_picture_of_a_filter_shows_what_it_does() {
        let low = Knobs { kind: 2, hz: 1000.0, mix: 1.0, ..Knobs::default() };
        let db = response(&low, &[100.0, 4000.0], 48_000.0);
        assert!(db[0].abs() < 1.0 && (-55.0..-40.0).contains(&db[1]), "two octaves at 24 dB: {db:?}");
        let off = response(&Knobs { mix: 1.0, ..Knobs::default() }, &[50.0, 9000.0], 48_000.0);
        assert!(off.iter().all(|v| v.abs() < 0.01), "{off:?}");
    }

    use std::f32::consts::TAU;

    #[test]
    fn a_drawn_filter_is_the_one_heard() {
        let at = [100.0, 1000.0, 4000.0];
        let drawn =
            |kind, res| response(&Knobs { kind, hz: 1000.0, res, drive: 0.0, shape: 0, mix: 1.0 }, &at, 48_000.0);
        let low = drawn(2, 0.0);
        assert!(low[0].abs() < 0.5 && (low[1] + 6.0).abs() < 4.0 && low[2] < -40.0, "{low:?}");
        let high = drawn(3, 0.0);
        assert!(high[0] < -35.0 && high[2].abs() < 0.5, "{high:?}");
        assert!(drawn(1, 0.9)[1] > low[1] + 6.0, "it rings at its corner");
        assert_eq!(drawn(0, 0.5).iter().map(|v| v.round()).collect::<Vec<_>>(), [0.0; 3]);
    }

    /// The level a tone at `tone` Hz comes out of a filter set to 1 kHz at.
    fn gain(kind: u8, res: f32, tone: f32) -> f32 {
        let rate = 48_000.0;
        let mut f = Filter::new();
        let k = Knobs { kind, hz: 1000.0, res, mix: 1.0, ..Knobs::default() };
        let mut peak = 0.0f32;
        for block in 0..1500 {
            let mut x: Pair = [[0.0; TICK]; 2];
            for (i, x) in x[0].iter_mut().enumerate() {
                *x = 0.1 * (TAU * ((block * TICK + i) as f32 * tone / rate).fract()).sin();
            }
            f.run(&k, &mut x, TICK, false, rate);
            if block > 1000 {
                peak = x[0].iter().fold(peak, |m, v| m.max(v.abs()));
            }
        }
        peak * 10.0
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn each_type_passes_and_stops_what_its_name_says() {
        let (low, mid, high) = (100.0, 1000.0, 10_000.0);
        for kind in [1, 2, LADDER] {
            assert!((gain(kind, 0.0, low) - 1.0).abs() < 0.06, "{kind}: {}", gain(kind, 0.0, low));
            assert!(gain(kind, 0.0, high) < 0.02, "{kind}: {}", gain(kind, 0.0, high));
        }
        assert!(gain(2, 0.0, 4000.0) < gain(1, 0.0, 4000.0) * 0.1, "24 dB is steeper");
        for kind in [3, 4] {
            assert!(gain(kind, 0.0, low) < 0.02 && gain(kind, 0.0, high) > 0.95, "{kind}");
        }
        for kind in [5, 6] {
            assert!(gain(kind, 0.5, low) < 0.15 && gain(kind, 0.5, high) < 0.15, "{kind}");
            assert!((gain(kind, 0.5, mid) - 1.0).abs() < 0.05, "{kind}: {}", gain(kind, 0.5, mid));
        }
        assert!(gain(7, 0.2, mid) < 0.02, "a notch");
        assert!(gain(8, 0.8, mid) > 1.5, "a peak");
        assert!(gain(COMB, 0.9, mid) > 3.0 * gain(COMB, 0.9, 1500.0), "a comb rings on its note");
        assert!(gain(VOWEL, 0.5, 60.0) < 0.3, "a mouth has no bass");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn resonance_and_jumping_knobs_stay_bounded() {
        for kind in 1..TYPES.len() as u8 {
            let mut f = Filter::new();
            for block in 0u32..3000 {
                let mut x: Pair = [[0.0; TICK]; 2];
                for i in 0..TICK {
                    x[0][i] = if (i / 8) % 2 == 0 { 0.8 } else { -0.8 };
                    x[1][i] = -x[0][i];
                }
                let hz = if block.is_multiple_of(3) { 30.0 } else { 19_000.0 };
                let k = Knobs { kind, hz, res: 1.0, drive: (block % 2) as f32, shape: (block % 4) as u8, mix: 1.0 };
                f.run(&k, &mut x, TICK, block % 5 > 1, 44_100.0);
                assert!(x.iter().flatten().all(|v| v.abs() < 60.0), "{kind} at {block}");
            }
        }
    }

    #[test]
    fn drives_keep_quiet_sound_and_hold_loud_sound() {
        for shape in 0..DRIVES.len() as u8 {
            for (level, amount) in [(0.01f32, 0.0), (0.9, 1.0)] {
                let mut x: Vec<f32> = (0..480).map(|i| level * (TAU * i as f32 / 480.0).sin()).collect();
                let quiet = x.clone();
                drive(shape, 1.0 + 23.0 * amount * amount, amount, &mut x, &mut 0.0);
                let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                assert!(peak <= 1.001, "{shape}: {peak}");
                if amount == 0.0 {
                    let far = x.iter().zip(&quiet).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
                    assert!(far < 0.005, "{shape}: {far}");
                }
            }
        }
    }
}
