//! Equalizers.

use std::f64::consts::PI;

use super::kit::{Glide, follow};
use super::{Block, Effect, MOST, store};
use crate::dsp::{Biquad, Shape, Svf, coef, db_to_gain, fast_db_to_gain, fast_gain_to_db};
use crate::param::{Desc, desc};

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

/// How long a band takes to follow its knobs, in frames at 48 kHz: a jump across the band rings out of the filters,
/// far over the level of what went in, so they are walked there instead.
const WALK: f32 = 1200.0;

/// A low cut, two shelves and two bells.
#[derive(Debug)]
pub struct Eq {
    rate: f32,
    p: [f32; 11],
    /// Where each knob stands on its way to `p`; there from the first block on.
    now: [f32; 11],
    began: bool,
    bands: [Biquad; 5],
}

impl Eq {
    pub fn new(rate: f32) -> Self {
        let p = EQ_PARAMS.map(|d| d.default);
        let mut e = Self { rate, p, now: p, began: false, bands: [Biquad::default(); 5] };
        e.tune();
        e
    }

    /// Moves every knob on its way for `n` frames: frequencies and Qs by ratio, gains in dB.
    fn walk(&mut self, n: usize) {
        let follows = 1.0 - (-(n as f32) * 48_000.0 / (WALK * self.rate)).exp();
        for ((now, to), d) in self.now.iter_mut().zip(self.p).zip(&EQ_PARAMS) {
            let gain = d.min < 0.0;
            let next = if gain { *now + (to - *now) * follows } else { *now * (to / *now).powf(follows) };
            // Near enough is there: the cut is off only at its very end.
            let near = if gain { (to - next).abs() < 0.01 } else { (to / next - 1.0).abs() < 1e-3 };
            *now = if near { to } else { next };
        }
        self.tune();
    }

    fn tune(&mut self) {
        let (p, r) = (self.now, self.rate);
        // At its lowest the cut is off.
        let cut = if p[0] > EQ_PARAMS[0].min { Shape::HighPass } else { Shape::Peak };
        self.bands[0].set(cut, p[0], 0.707, 0.0, r);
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
        store(&mut e.now, &EQ_PARAMS, i, v);
    }
    e.tune();
    for (o, &f) in out.iter_mut().zip(freqs) {
        *o = e.bands.iter().map(|b| b.response(f, RATE)).sum();
    }
}

impl Effect for Eq {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &EQ_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        if !self.began {
            // As it is set when the sound starts, it is: only a knob turned while it plays is walked.
            (self.began, self.now) = (true, self.p);
            self.tune();
        } else if self.now != self.p {
            self.walk(b.left.len());
        }
        for f in &mut self.bands {
            if f.passes() {
                f.reset();
            } else {
                f.process(b.left, b.right);
            }
        }
    }

    fn reset(&mut self) {
        self.bands.iter_mut().for_each(Biquad::reset);
    }
}

/// The bands of a [`ParamEq`], and each one's knobs: shape, frequency, gain, Q.
pub const PARAM_EQ_BANDS: usize = 7;
pub const PARAM_EQ_BAND: usize = 4;
pub(super) const OUTPUT: usize = PARAM_EQ_BANDS * PARAM_EQ_BAND;
pub(super) const HEARS: usize = OUTPUT + 1;

/// What a [`ParamEq`] band's Shape knob steps through; a cut's number is its slope in dB an octave.
pub const BAND_SHAPES: [&str; 12] = [
    "Off",
    "Bell",
    "Low shelf",
    "High shelf",
    "Low cut 12",
    "Low cut 24",
    "Low cut 48",
    "High cut 12",
    "High cut 24",
    "High cut 48",
    "Notch",
    "Band pass",
];

/// What a [`ParamEq`] works on.
pub const EQ_SIDES: [&str; 5] = ["Stereo", "Left", "Right", "Middle", "Sides"];

pub const PARAM_EQ_PARAMS: [Desc; 30] = {
    let mut p = [desc("Output", -24.0, 24.0, 0.0); 30];
    let start = [(2.0, 80.0), (1.0, 160.0), (1.0, 400.0), (1.0, 1000.0), (1.0, 2500.0), (1.0, 6000.0), (3.0, 10_000.0)];
    let names = [
        ["1 Shape", "1 Freq", "1 Gain", "1 Q"],
        ["2 Shape", "2 Freq", "2 Gain", "2 Q"],
        ["3 Shape", "3 Freq", "3 Gain", "3 Q"],
        ["4 Shape", "4 Freq", "4 Gain", "4 Q"],
        ["5 Shape", "5 Freq", "5 Gain", "5 Q"],
        ["6 Shape", "6 Freq", "6 Gain", "6 Q"],
        ["7 Shape", "7 Freq", "7 Gain", "7 Q"],
    ];
    let mut b = 0;
    while b < PARAM_EQ_BANDS {
        let at = b * PARAM_EQ_BAND;
        p[at] = desc(names[b][0], 0.0, 11.0, start[b].0);
        p[at + 1] = desc(names[b][1], 20.0, 20_000.0, start[b].1);
        p[at + 2] = desc(names[b][2], -24.0, 24.0, 0.0);
        p[at + 3] = desc(names[b][3], 0.1, 20.0, 1.0);
        b += 1;
    }
    p[HEARS] = desc("Hears", 0.0, 4.0, 0.0);
    p
};

/// A second-order filter's coefficients: `b0 b1 b2 a1 a2`.
type Coefs = [f64; 5];
const FLAT: Coefs = [1.0, 0.0, 0.0, 0.0, 0.0];
/// The most second-order filters in a band: a cut of 48 dB an octave.
const STAGES: usize = 4;

/// Poles where the analog filter's would ring, `q` being half its inverse Q, for zeros matched to its curve.
fn poles(w: f64, q: f64) -> (f64, f64) {
    let e = (-q * w).exp();
    let a1 = if q <= 1.0 { ((1.0 - q * q).sqrt() * w).cos() } else { ((q * q - 1.0).sqrt() * w).cosh() };
    (-2.0 * e * a1, e * e)
}

/// The analog curve matched up to the top of the band, so a bell or a cut near 20 kHz keeps its shape instead of being
/// squeezed (after Martin Vicanek's matched second-order filters).
fn matched(shape: &str, w: f64, q: f64, gain: f64) -> Coefs {
    let bell = shape == "Bell";
    let (a1, a2) = poles(w, 0.5 / if bell { gain.sqrt() * q } else { q });
    let (a, b) = ((1.0 + a1 + a2).powi(2), (1.0 - a1 + a2).powi(2));
    let c = -4.0 * a2;
    let p1 = (w / 2.0).sin().powi(2);
    let p0 = 1.0 - p1;
    let p2 = 4.0 * p0 * p1;
    let at = a * p0 + b * p1 + c * p2;
    match shape {
        "Bell" => {
            let r1 = at * gain * gain;
            let r2 = (b - a + 4.0 * (p0 - p1) * c) * gain * gain;
            let n2 = (r1 - r2 * p1 - a) / (4.0 * p1 * p1);
            let n1 = (r2 + a + 4.0 * (p1 - p0) * n2).max(0.0);
            let half = 0.5 * (a.sqrt() + n1.sqrt());
            let b0 = 0.5 * (half + (half * half + n2).max(0.0).sqrt());
            [b0, 0.5 * (a.sqrt() - n1.sqrt()), -n2 / (4.0 * b0), a1, a2]
        }
        "Low cut" => {
            let b0 = at.max(0.0).sqrt() * q / (4.0 * p1);
            [b0, -2.0 * b0, b0, a1, a2]
        }
        "High cut" => {
            let n1 = ((at * q * q - a * p0) / p1).max(0.0);
            let b0 = 0.5 * (a.sqrt() + n1.sqrt());
            [b0, a.sqrt() - b0, 0.0, a1, a2]
        }
        _ => {
            let r2 = b - a + 4.0 * (p0 - p1) * c;
            let n2 = (at - r2 * p1) / (4.0 * p1 * p1);
            let n1 = (r2 + 4.0 * (p1 - p0) * n2).max(0.0);
            let b1 = -0.5 * n1.sqrt();
            let b0 = 0.5 * ((n2 + b1 * b1).max(0.0).sqrt() - b1);
            [b0, b1, -b0 - b1, a1, a2]
        }
    }
}

/// A shelf or a notch by the bilinear transform.
fn bilinear(shape: &str, w: f64, q: f64, gain: f64) -> Coefs {
    let (s, c) = w.sin_cos();
    let alpha = s / (2.0 * q);
    if shape == "Notch" {
        let n = 1.0 / (1.0 + alpha);
        return [n, -2.0 * c * n, n, -2.0 * c * n, (1.0 - alpha) * n];
    }
    let a = gain.sqrt();
    let k = 2.0 * a.sqrt() * alpha;
    let c = if shape == "Low shelf" { c } else { -c };
    let (p, m) = (a + 1.0, a - 1.0);
    let n = 1.0 / (p + m * c + k);
    let flip = if shape == "Low shelf" { 1.0 } else { -1.0 };
    [
        a * (p - m * c + k) * n,
        flip * 2.0 * a * (m - p * c) * n,
        a * (p - m * c - k) * n,
        flip * -2.0 * (m + p * c) * n,
        (p + m * c - k) * n,
    ]
}

/// The filters band knobs `p` (shape, frequency, gain, Q) make at `rate`, and how many of them.
fn band(p: &[f32], rate: f32) -> ([Coefs; STAGES], usize) {
    let w = 2.0 * PI * f64::from(p[1] / rate).clamp(1e-5, 0.49);
    let (gain, q) = (10f64.powf(f64::from(p[2]) / 20.0), f64::from(p[3]));
    let mut out = [FLAT; STAGES];
    let shape = p[0].round() as usize;
    let still = p[2].abs() < 0.01;
    let mut cut = |shape: &str, n: usize| {
        for (k, o) in out.iter_mut().enumerate().take(n) {
            // Butterworth's Qs, the sharpest one turned by the knob.
            let own = 0.5 / (PI * (2 * k + 1) as f64 / (4 * n) as f64).sin();
            *o = matched(shape, w, if k == 0 { own * q } else { own }, 1.0);
        }
        n
    };
    let n = match shape {
        4..=6 => cut("Low cut", 1 << (shape - 4)),
        7..=9 => cut("High cut", 1 << (shape - 7)),
        1..=3 if still => 0,
        1 => {
            out[0] = matched("Bell", w, q, gain);
            1
        }
        2 | 3 => {
            out[0] = bilinear(BAND_SHAPES[shape], w, q * std::f64::consts::FRAC_1_SQRT_2, gain);
            1
        }
        10 => {
            out[0] = bilinear("Notch", w, q, 1.0);
            1
        }
        11 => {
            out[0] = matched("Band pass", w, q, 1.0);
            1
        }
        _ => 0,
    };
    (out, n)
}

/// The gain in dB `c` gives a sine at `w` radians a frame.
fn response(c: &Coefs, w: f64) -> f64 {
    10.0 * power_at(c, w.sin_cos(), (2.0 * w).sin_cos()).max(1e-12).log10()
}

/// Every filter the parametric EQ's knobs make, for [`super::linear`] to read the curve of.
#[derive(Debug, Default)]
pub(super) struct Tuned([([Coefs; STAGES], usize); PARAM_EQ_BANDS]);

impl Tuned {
    pub(super) fn new(p: &[f32; 30], rate: f32) -> Self {
        Self(std::array::from_fn(|b| band(&p[b * PARAM_EQ_BAND..][..PARAM_EQ_BAND], rate)))
    }

    /// The gain a sine at `w` radians a frame gets.
    pub(super) fn level(&self, w: f64) -> f32 {
        let ((s1, c1), (s2, c2)) = (w.sin_cos(), (2.0 * w).sin_cos());
        let mut power = 1.0;
        for c in self.0.iter().flat_map(|(stages, n)| &stages[..*n]) {
            power *= power_at(c, (s1, c1), (s2, c2));
        }
        power.sqrt() as f32
    }
}

/// The power gain `c` gives a sine, by the sine and cosine of its step and of twice it.
fn power_at(c: &Coefs, (s1, c1): (f64, f64), (s2, c2): (f64, f64)) -> f64 {
    let n = (c[0] + c[1] * c1 + c[2] * c2).powi(2) + (c[1] * s1 + c[2] * s2).powi(2);
    let d = (1.0 + c[3] * c1 + c[4] * c2).powi(2) + (c[3] * s1 + c[4] * s2).powi(2);
    n / d.max(1e-30)
}

/// The gain in dB the parametric EQ with knobs `p` (of [`PARAM_EQ_PARAMS`]) gives at each of `freqs`, for its
/// picture; with `only` just that band's.
pub fn param_eq_curve(p: &[f32], only: Option<usize>, freqs: &[f32], out: &mut [f32]) {
    const RATE: f32 = 48_000.0;
    out.fill(if only.is_none() { p.get(OUTPUT).copied().unwrap_or(0.0) } else { 0.0 });
    for (_, knobs) in p
        .as_chunks::<PARAM_EQ_BAND>()
        .0
        .iter()
        .enumerate()
        .take(PARAM_EQ_BANDS)
        .filter(|(b, _)| only.is_none_or(|o| o == *b))
    {
        let (stages, n) = band(knobs, RATE);
        for (o, f) in out.iter_mut().zip(freqs) {
            let w = 2.0 * PI * f64::from(f / RATE).min(0.4999);
            *o += stages[..n].iter().map(|c| response(c, w)).sum::<f64>() as f32;
        }
    }
}

type Wide = [f64; 2];

/// One second-order filter on both sides, in double precision so a low cut at 20 Hz stays clean, whose coefficients
/// slide to new ones over a block.
#[derive(Clone, Copy, Debug)]
struct Stage {
    now: Coefs,
    to: Coefs,
    z: [Wide; 2],
}

impl Stage {
    const IDLE: Stage = Stage { now: FLAT, to: FLAT, z: [[0.0; 2]; 2] };

    fn run(&mut self, x: &mut [Wide]) {
        let [mut z1, mut z2] = self.z;
        let mut c = self.now;
        if c == self.to {
            for v in x {
                let mut y = [0.0; 2];
                for k in 0..2 {
                    y[k] = c[0] * v[k] + z1[k];
                    z1[k] = c[1] * v[k] - c[3] * y[k] + z2[k];
                    z2[k] = c[2] * v[k] - c[4] * y[k];
                }
                *v = y;
            }
        } else {
            // Every point between two stable filters' coefficients is a stable filter.
            let n = 1.0 / x.len().max(1) as f64;
            let step: Coefs = std::array::from_fn(|i| (self.to[i] - c[i]) * n);
            for v in x {
                c.iter_mut().zip(step).for_each(|(c, s)| *c += s);
                for k in 0..2 {
                    let y = c[0] * v[k] + z1[k];
                    z1[k] = c[1] * v[k] - c[3] * y + z2[k];
                    z2[k] = c[2] * v[k] - c[4] * y;
                    v[k] = y;
                }
            }
            self.now = self.to;
        }
        self.z = [z1, z2];
    }
}

/// Seven bands, each any shape anywhere, true to the analog curve up to 20 kHz, on the stereo sound or one part of it.
#[derive(Debug)]
pub struct ParamEq {
    rate: f32,
    p: [f32; 30],
    /// Where each knob stands on its way to `p`; there from the first block on.
    now: [f32; 30],
    began: bool,
    stages: [[Stage; STAGES]; PARAM_EQ_BANDS],
    /// Filters running in each band; one more block after they turn flat.
    runs: [usize; PARAM_EQ_BANDS],
    stale: [bool; PARAM_EQ_BANDS],
    out: Glide,
}

impl ParamEq {
    pub fn new(rate: f32) -> Self {
        let p = PARAM_EQ_PARAMS.map(|d| d.default);
        Self {
            rate,
            p,
            now: p,
            began: false,
            stages: [[Stage::IDLE; STAGES]; PARAM_EQ_BANDS],
            runs: [0; PARAM_EQ_BANDS],
            stale: [true; PARAM_EQ_BANDS],
            out: Glide::default(),
        }
    }

    /// Moves each band's frequency, gain and Q on their way for `n` frames, as [`Eq::walk`] does; a shape is taken
    /// at once.
    fn walk(&mut self, n: usize) {
        let follows = 1.0 - (-(n as f32) * 48_000.0 / (WALK * self.rate)).exp();
        for (i, (now, to)) in self.now[..OUTPUT].iter_mut().zip(self.p).enumerate() {
            if *now == to {
                continue;
            }
            let next = match i % PARAM_EQ_BAND {
                0 => to,
                2 => *now + (to - *now) * follows,
                _ => *now * (to / *now).powf(follows),
            };
            let near = if i % PARAM_EQ_BAND == 2 { (to - next).abs() < 0.01 } else { (to / next - 1.0).abs() < 1e-3 };
            *now = if near { to } else { next };
            self.stale[i / PARAM_EQ_BAND] = true;
        }
    }

    /// Band `b`'s filters for where its knobs stand now.
    fn tune(&mut self, b: usize) {
        let (to, n) = band(&self.now[b * PARAM_EQ_BAND..][..PARAM_EQ_BAND], self.rate);
        for (s, to) in self.stages[b].iter_mut().zip(to) {
            s.to = to;
        }
        self.runs[b] = self.runs[b].max(n);
    }
}

impl Effect for ParamEq {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &PARAM_EQ_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        if !self.began {
            // As it is set when the sound starts, it is: only a knob turned while it plays is walked.
            (self.began, self.now) = (true, self.p);
        } else {
            self.walk(b.left.len());
        }
        for k in 0..PARAM_EQ_BANDS {
            if std::mem::take(&mut self.stale[k]) {
                self.tune(k);
            }
        }
        let n = b.left.len();
        let mut wide = [[0.0f64; 2]; MOST];
        let wide = &mut wide[..n];
        let hears = self.p[HEARS].round() as u32;
        let split = hears >= 3;
        for (w, (l, r)) in wide.iter_mut().zip(b.left.iter().zip(b.right.iter())) {
            let (l, r) = (f64::from(*l), f64::from(*r));
            *w = if split { [0.5 * (l + r), 0.5 * (l - r)] } else { [l, r] };
        }
        for (stages, runs) in self.stages.iter_mut().zip(&mut self.runs) {
            for s in &mut stages[..*runs] {
                s.run(wide);
            }
            while *runs > 0 && stages[*runs - 1].now == FLAT {
                *runs -= 1;
                stages[*runs] = Stage::IDLE;
            }
        }
        let gain = self.out.to(db_to_gain(self.p[OUTPUT]), n);
        for (i, w) in wide.iter().enumerate() {
            let (a, c) = (w[0] as f32, w[1] as f32);
            let (l, r) = (&mut b.left[i], &mut b.right[i]);
            let (m, s) = (0.5 * (*l + *r), 0.5 * (*l - *r));
            let (x, y) = match hears {
                1 => (a, *r),
                2 => (*l, c),
                3 => (a + s, a - s),
                4 => (m + c, m - c),
                _ => (a, c),
            };
            let g = gain.at(i);
            (*l, *r) = (x * g, y * g);
        }
    }

    fn reset(&mut self) {
        self.stages.iter_mut().flatten().for_each(|s| s.z = [[0.0; 2]; 2]);
    }
}

/// Runs `filters` over both sides, in double precision.
fn filtered<'a>(l: &mut [f32], r: &mut [f32], filters: impl Iterator<Item = &'a mut Stage>) {
    let mut wide = [[0.0f64; 2]; MOST];
    let wide = &mut wide[..l.len()];
    for (w, (l, r)) in wide.iter_mut().zip(l.iter().zip(r.iter())) {
        *w = [f64::from(*l), f64::from(*r)];
    }
    filters.for_each(|f| f.run(wide));
    for (w, (l, r)) in wide.iter().zip(l.iter_mut().zip(r)) {
        (*l, *r) = (w[0] as f32, w[1] as f32);
    }
}

pub const GRAPHIC_PARAMS: [Desc; 11] = [
    desc("31 Hz", -15.0, 15.0, 0.0),
    desc("63 Hz", -15.0, 15.0, 0.0),
    desc("125 Hz", -15.0, 15.0, 0.0),
    desc("250 Hz", -15.0, 15.0, 0.0),
    desc("500 Hz", -15.0, 15.0, 0.0),
    desc("1 kHz", -15.0, 15.0, 0.0),
    desc("2 kHz", -15.0, 15.0, 0.0),
    desc("4 kHz", -15.0, 15.0, 0.0),
    desc("8 kHz", -15.0, 15.0, 0.0),
    desc("16 kHz", -15.0, 15.0, 0.0),
    desc("Output", -15.0, 15.0, 0.0),
];

/// The middles of a [`Graphic`]'s bands, an octave apart.
pub const GRAPHIC_BANDS: [f32; 10] = [31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0];

fn slider(i: usize, gain: f32, rate: f32) -> Coefs {
    let w = 2.0 * PI * f64::from(GRAPHIC_BANDS[i] / rate).min(0.49);
    if gain.abs() < 0.01 { FLAT } else { matched("Bell", w, 1.2, 10f64.powf(f64::from(gain) / 20.0)) }
}

/// The gain in dB the graphic EQ with knobs `p` (of [`GRAPHIC_PARAMS`]) gives at each of `freqs`.
pub fn graphic_curve(p: &[f32], freqs: &[f32], out: &mut [f32]) {
    const RATE: f32 = 48_000.0;
    out.fill(p.get(GRAPHIC_BANDS.len()).copied().unwrap_or(0.0));
    for (i, &gain) in p.iter().enumerate().take(GRAPHIC_BANDS.len()) {
        let c = slider(i, gain, RATE);
        for (o, f) in out.iter_mut().zip(freqs) {
            *o += response(&c, 2.0 * PI * f64::from(f / RATE).min(0.4999)) as f32;
        }
    }
}

/// Ten sliders an octave apart.
#[derive(Debug)]
pub struct Graphic {
    rate: f32,
    p: [f32; 11],
    stages: [Stage; 10],
    out: Glide,
}

impl Graphic {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: GRAPHIC_PARAMS.map(|d| d.default), stages: [Stage::IDLE; 10], out: Glide::default() }
    }
}

impl Effect for Graphic {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &GRAPHIC_PARAMS, i, v) && i < self.stages.len() {
            self.stages[i].to = slider(i, self.p[i], self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        filtered(b.left, b.right, self.stages.iter_mut().filter(|s| s.now != FLAT || s.to != FLAT));
        for s in self.stages.iter_mut().filter(|s| s.now == FLAT) {
            s.z = [[0.0; 2]; 2];
        }
        let gain = self.out.to(db_to_gain(self.p[10]), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right).enumerate() {
            *l *= gain.at(i);
            *r *= gain.at(i);
        }
    }

    fn reset(&mut self) {
        self.stages.iter_mut().for_each(|s| s.z = [[0.0; 2]; 2]);
    }
}

/// The bands of a [`LiveEq`] and each one's knobs: frequency, gain, Q, threshold.
pub const LIVE_BANDS: usize = 4;

pub const LIVE_PARAMS: [Desc; 4 * LIVE_BANDS + 3] = [
    desc("1 Freq", 20.0, 20_000.0, 120.0),
    desc("1 Gain", -24.0, 24.0, 0.0),
    desc("1 Q", 0.5, 10.0, 1.0),
    desc("1 Threshold", -70.0, 0.0, -30.0),
    desc("2 Freq", 20.0, 20_000.0, 350.0),
    desc("2 Gain", -24.0, 24.0, 0.0),
    desc("2 Q", 0.5, 10.0, 1.0),
    desc("2 Threshold", -70.0, 0.0, -30.0),
    desc("3 Freq", 20.0, 20_000.0, 3000.0),
    desc("3 Gain", -24.0, 24.0, 0.0),
    desc("3 Q", 0.5, 10.0, 1.0),
    desc("3 Threshold", -70.0, 0.0, -35.0),
    desc("4 Freq", 20.0, 20_000.0, 8000.0),
    desc("4 Gain", -24.0, 24.0, 0.0),
    desc("4 Q", 0.5, 10.0, 1.0),
    desc("4 Threshold", -70.0, 0.0, -40.0),
    desc("Attack", 0.5, 200.0, 8.0),
    desc("Release", 10.0, 2000.0, 120.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// The decibels over its threshold at which a band has its whole gain.
const WHOLE: f32 = 12.0;

/// The gain in dB each of `freqs` gets when every band of the live EQ with knobs `p` (of [`LIVE_PARAMS`]) is `open`
/// (0 not at all, 1 wholly).
pub fn live_curve(p: &[f32], open: [f32; LIVE_BANDS], freqs: &[f32], out: &mut [f32]) {
    out.fill(0.0);
    for (band, open) in p.as_chunks::<4>().0.iter().zip(open) {
        let more = db_to_gain(band[1] * open) - 1.0;
        for (o, f) in out.iter_mut().zip(freqs) {
            // One plus a band pass: x over (1 - x2 + ix) with x the bandwidth's share of the way off the middle.
            let (off, x) = (1.0 - (f / band[0]).powi(2), f / band[0] / band[2]);
            let power = |x: f32| off * off + x * x;
            *o += 10.0 * (power(x * (1.0 + more)) / power(x).max(1e-20)).max(1e-12).log10();
        }
    }
}

/// An EQ that listens: each band goes to its gain only as its part of the sound, or of the sidechain, gets loud, so
/// a harsh note is tamed and the rest left alone.
#[derive(Debug)]
pub struct LiveEq {
    rate: f32,
    p: [f32; 4 * LIVE_BANDS + 3],
    bands: [Svf; LIVE_BANDS],
    keys: [Svf; LIVE_BANDS],
    env: [f32; LIVE_BANDS],
    wet: Glide,
    reduction: f32,
}

impl LiveEq {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: LIVE_PARAMS.map(|d| d.default),
            bands: [Svf::default(); LIVE_BANDS],
            keys: [Svf::default(); LIVE_BANDS],
            env: [0.0; LIVE_BANDS],
            wet: Glide::default(),
            reduction: 0.0,
        }
    }
}

impl Effect for LiveEq {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &LIVE_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [attack, release, wet] = std::array::from_fn(|i| self.p[4 * LIVE_BANDS + i]);
        let (up, down) = (coef(attack, self.rate), coef(release, self.rate));
        let wet = self.wet.to(wet, n);
        self.reduction = 0.0;
        for k in 0..LIVE_BANDS {
            let [freq, gain, q, threshold] = std::array::from_fn(|i| self.p[4 * k + i]);
            if gain == 0.0 {
                self.env[k] = 0.0;
                continue;
            }
            // A band as wide as its Q says: the filter's damping is 2 - 1.98 times its resonance.
            let damp = 1.0 / q;
            let resonance = (2.0 - damp) / 1.98;
            let part = |f: &mut Svf, l: &[f32], r: &[f32]| {
                let (mut x, mut y) = ([0.0; MOST], [0.0; MOST]);
                x[..n].copy_from_slice(l);
                y[..n].copy_from_slice(r);
                f.set(freq, resonance, self.rate);
                f.process(&mut x[..n], &mut y[..n], |o| o.band * damp);
                (x, y)
            };
            let (l, r) = part(&mut self.bands[k], b.left, b.right);
            let mut level = [0.0; MOST];
            let level = &mut level[..n];
            let loud = |x: &[f32], y: &[f32], level: &mut [f32]| {
                level.iter_mut().zip(x.iter().zip(y)).for_each(|(o, (x, y))| *o = x.abs().max(y.abs()));
            };
            if let Some((kl, kr)) = b.key {
                let (x, y) = part(&mut self.keys[k], kl, kr);
                loud(&x, &y, level);
            } else {
                loud(&l, &r, level);
            }
            for v in level.iter_mut() {
                self.env[k] = follow(self.env[k], *v, up, down);
                *v = self.env[k];
            }
            for v in level.iter_mut() {
                *v = gain * ((fast_gain_to_db(*v) - threshold) * (1.0 / WHOLE)).clamp(0.0, 1.0);
            }
            self.reduction = level.iter().copied().fold(self.reduction, f32::min);
            for (i, v) in level.iter().enumerate() {
                let more = (fast_db_to_gain(*v) - 1.0) * wet.at(i);
                b.left[i] += l[i] * more;
                b.right[i] += r[i] * more;
            }
        }
    }

    fn reset(&mut self) {
        self.bands.iter_mut().chain(&mut self.keys).for_each(Svf::reset);
        (self.env, self.reduction) = ([0.0; LIVE_BANDS], 0.0);
    }

    fn tail(&self) -> usize {
        9600
    }

    fn reduction(&self) -> f32 {
        self.reduction
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    #[test]
    fn the_drawn_curve_matches_the_knobs() {
        let mut p = EQ_PARAMS.map(|d| d.default);
        p[0] = 10.0;
        p[3] = 1000.0;
        p[4] = 9.0;
        let freqs = [1000.0, 50.0, 15_000.0];
        let mut out = [0.0; 3];
        eq_curve(&p, &freqs, &mut out);
        assert!((out[0] - 9.0).abs() < 0.3, "the bell's top is its gain: {}", out[0]);
        assert!(out[1].abs() < 0.5 && out[2].abs() < 0.5, "flat away from it: {out:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_eq_at_zero_gain_passes_the_band_unchanged() {
        let mut e = Eq::new(RATE);
        let (mut l, mut r) = (sine(1000.0, 0.5, 48_000), sine(1000.0, 0.5, 48_000));
        run(&mut e, &mut l, &mut r, None);
        assert!((peak(&l[24_000..]) - 0.5).abs() < 0.01);
    }

    /// The level in dB a sine at `hz` comes out of `fx` at, against how it went in.
    fn gain_at(fx: &mut dyn Effect, hz: f32) -> f32 {
        fx.reset();
        let (l, _) = through(fx, &sine(hz, 0.25, 24_000));
        20.0 * (level_at(&l[12_000..], hz) / 0.25).log10()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn every_parametric_shape_sounds_as_it_is_drawn() {
        for (shape, name) in BAND_SHAPES.iter().enumerate().skip(1) {
            for f in [60.0, 1000.0, 12_000.0] {
                let mut p = PARAM_EQ_PARAMS.map(|d| d.default);
                p[..4].copy_from_slice(&[shape as f32, f, 9.0, 1.0]);
                let mut eq = ParamEq::new(RATE);
                p.iter().enumerate().for_each(|(i, v)| eq.set(i, *v));
                let freqs = [f / 2.0, f, (f * 1.5).min(20_000.0)];
                let mut drawn = [0.0; 3];
                param_eq_curve(&p, None, &freqs, &mut drawn);
                for (hz, want) in freqs.into_iter().zip(drawn).filter(|x| x.1 > -40.0) {
                    let got = gain_at(&mut eq, hz);
                    assert!((got - want).abs() < 0.3, "{name} {f}: at {hz} {got} drawn {want}");
                }
            }
        }
    }

    #[test]
    fn a_bell_near_the_top_keeps_the_analog_shape() {
        let mut p = PARAM_EQ_PARAMS.map(|d| d.default);
        p[..4].copy_from_slice(&[1.0, 16_000.0, 12.0, 1.0]);
        let analog = |f: f64| {
            // (s2 + s A/Q + 1) / (s2 + s/(A Q) + 1), A the square root of the gain.
            let (x, a) = (f / 16_000.0, 10f64.powf(12.0 / 40.0));
            let d = (1.0 - x * x).powi(2);
            (10.0 * ((d + (x * a).powi(2)) / (d + (x / a).powi(2))).log10()) as f32
        };
        let freqs = [4000.0, 8000.0, 16_000.0, 20_000.0];
        let mut got = [0.0; 4];
        param_eq_curve(&p, None, &freqs, &mut got);
        for (f, g) in freqs.into_iter().zip(got) {
            assert!((g - analog(f64::from(f))).abs() < 1.0, "{f}: {g} against {}", analog(f64::from(f)));
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_steepest_cuts_and_the_side_filter_leave_the_rest_alone() {
        // 48 dB an octave: an octave under is almost gone, two over untouched.
        let mut cut = made(EffectKind::ParamEq, &[(0, 6.0), (1, 200.0)]);
        assert!(gain_at(cut.as_mut(), 100.0) < -45.0 && gain_at(cut.as_mut(), 800.0).abs() < 0.05);
        // A bell on the sides leaves a mono sound as it was.
        let mut side = made(EffectKind::ParamEq, &[(4, 1.0), (5, 1000.0), (6, 12.0), (HEARS, 4.0)]);
        assert!(gain_at(side.as_mut(), 1000.0).abs() < 0.01);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_swept_band_makes_no_clicks_and_a_flat_one_costs_nothing() {
        let mut eq = ParamEq::new(RATE);
        eq.set(4, 1.0);
        eq.set(6, 18.0);
        let mut x = sine(200.0, 0.1, 19_200);
        let mut last = 0.0;
        let mut jump = 0.0f32;
        for (k, c) in x.chunks_mut(MOST).enumerate() {
            eq.set(5, 100.0 + 40.0 * k as f32);
            let mut r = c.to_vec();
            run(&mut eq, c, &mut r, None);
            for v in c.iter() {
                jump = jump.max((v - last).abs());
                last = *v;
            }
        }
        assert!(jump < 0.1 * 8.0 * std::f32::consts::TAU * 200.0 / RATE * 1.5, "{jump}");
        // Turned flat, it walks there, runs one block more, and then costs nothing.
        eq.set(6, 0.0);
        let _ = through(&mut eq, &sine(200.0, 0.1, 14_400));
        assert_eq!(eq.runs, [0; PARAM_EQ_BANDS]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_sliders_sound_as_they_are_drawn() {
        let mut p = [0.0; 11];
        (p[2], p[6], p[10]) = (9.0, -12.0, 1.0);
        let mut fx = Graphic::new(RATE);
        p.iter().enumerate().for_each(|(i, v)| fx.set(i, *v));
        let freqs = [125.0, 500.0, 2000.0, 8000.0];
        let mut drawn = [0.0; 4];
        graphic_curve(&p, &freqs, &mut drawn);
        assert!((drawn[0] - 10.0).abs() < 0.5 && (drawn[2] + 11.0).abs() < 0.5, "{drawn:?}");
        for (hz, want) in freqs.into_iter().zip(drawn) {
            let got = gain_at(&mut fx, hz);
            assert!((got - want).abs() < 0.1, "{hz}: {got} drawn {want}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_live_eq_acts_on_what_is_loud_and_only_there() {
        let knobs = [(8, 3000.0), (9, -12.0), (11, -30.0)];
        let level = |hz: f32, amp: f32, key: Option<&[f32]>| {
            let mut fx = made(EffectKind::LiveEq, &knobs);
            let (mut l, mut r) = (sine(hz, amp, 24_000), sine(hz, amp, 24_000));
            run(fx.as_mut(), &mut l, &mut r, key.map(|k| (k, k)));
            20.0 * (level_at(&l[12_000..], hz) / amp).log10()
        };
        assert!((level(3000.0, 0.5, None) + 12.0).abs() < 0.3, "loud: {}", level(3000.0, 0.5, None));
        assert!(level(3000.0, 0.01, None).abs() < 0.1, "quiet is left alone");
        assert!(level(200.0, 0.5, None).abs() < 0.3, "so is the rest");
        let key = sine(3000.0, 0.5, 24_000);
        assert!((level(3000.0, 0.01, Some(&key)) + 12.0).abs() < 0.3, "the sidechain can tell it");
        let mut p = LIVE_PARAMS.map(|d| d.default);
        knobs.iter().for_each(|&(i, v)| p[i] = v);
        let mut drawn = [0.0; 2];
        live_curve(&p, [1.0; 4], &[3000.0, 4200.0], &mut drawn);
        assert!((drawn[0] + 12.0).abs() < 0.01 && (level(4200.0, 0.9, None) - drawn[1]).abs() < 0.4, "{drawn:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn bands_thrown_about_the_spectrum_do_not_ring_out() {
        // Every band 6 dB up, and their frequencies thrown anywhere three blocks in four: the filters, low ones
        // most of all, would ring out at a thousand times the level if they jumped there.
        let mut noise = crate::dsp::Noise::default();
        let x: Vec<f32> = (0..48_000).map(|i| 0.3 * (-((i % 6000) as f32) / 500.0).exp() * noise.white()).collect();
        let lifted: [(EffectKind, &[usize], &[usize]); 2] =
            [(EffectKind::Eq, &[2, 4, 7, 10], &[1, 3, 6, 9]), (EffectKind::ParamEq, &[2, 6, 10, 14], &[1, 5, 9, 13])];
        for (kind, gains, freqs) in lifted {
            let knobs: Vec<(usize, f32)> = gains.iter().map(|&i| (i, 6.0)).collect();
            let descs = crate::fx::EffectSpec::new(kind.clone()).descs();
            let mut fx = made(kind.clone(), &knobs);
            let (mut l, mut r) = (x.clone(), x.clone());
            for (n, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
                if n % 4 != 0 {
                    let d = descs[freqs[n % freqs.len()]];
                    fx.set(freqs[n % freqs.len()], if noise.white() > 0.0 { d.max } else { d.min });
                }
                run(fx.as_mut(), l, r, None);
            }
            // Four bands of 6 dB over each other are 24 dB at the very most: 16 times 0.3.
            assert!(peak(&l) < 5.0, "{kind:?}: {}", peak(&l));
        }
    }
}
