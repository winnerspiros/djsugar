//! The deck EQ's filter designs, picked in settings for every deck at once. Each takes the three band gains as linear
//! factors (1 flat, 0 kill, up to 4) and keeps its own character: steep isolator crossovers, phase-linear Bessel
//! mixes, or bell and shelf biquads that colour like an analog mixer.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::dsp::{Biquad, EQ_HIGH_HZ, EQ_LOW_HZ, Isolator};

/// The designs, in the order of their index.
pub const DECK_EQS: [&str; 6] = [
    "Isolator (Linkwitz-Riley 4)",
    "Bessel 4 (phase-linear)",
    "Bessel 8 (phase-linear)",
    "Linkwitz-Riley 8",
    "Biquad full kill",
    "Biquad",
];

static DECK_EQ: AtomicU8 = AtomicU8::new(0);

/// Picks the EQ design every deck uses, by index in [`DECK_EQS`].
pub fn set_deck_eq(index: usize) {
    DECK_EQ.store(index.min(DECK_EQS.len() - 1) as u8, Ordering::Relaxed);
}

fn design(index: u8) -> Design {
    match index {
        1 => Design::Bessel4,
        2 => Design::Bessel8,
        3 => Design::LinkwitzRiley8,
        4 => Design::BiquadFullKill,
        5 => Design::Biquad,
        _ => Design::Isolator,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Design {
    Isolator,
    Bessel4,
    Bessel8,
    LinkwitzRiley8,
    BiquadFullKill,
    Biquad,
}

impl Design {
    /// Flat, the design is the input delayed by whole samples (the phase-linear mixes): it keeps running, so the
    /// deck's timing never moves with the knobs. The rest are bypassed at flat, being allpasses there.
    fn delays(self) -> bool {
        matches!(self, Design::Bessel4 | Design::Bessel8)
    }
}

/// Seconds the EQ fades in over when a band leaves unity, and out over once all are back.
const BYPASS_FADE_SECONDS: f64 = 0.01;

/// The Bessel polynomial's roots of order `n`: the analog prototype's poles, normalised to -3 dB at 1 rad/s.
fn bessel_poles(n: usize) -> Vec<(f64, f64)> {
    // Coefficients of the reverse Bessel polynomial, highest power first: a_k = (2n-k)! / (2^(n-k) k! (n-k)!).
    let fact = |k: usize| (1..=k).fold(1.0f64, |a, b| a * b as f64);
    let coef: Vec<f64> =
        (0..=n).rev().map(|k| fact(2 * n - k) / (2f64.powi((n - k) as i32) * fact(k) * fact(n - k))).collect();
    // Durand-Kerner on the monic polynomial.
    let lead = coef[0];
    let eval = |z: (f64, f64)| {
        let mut acc = (1.0, 0.0);
        for c in &coef[1..] {
            acc = (acc.0 * z.0 - acc.1 * z.1 + c / lead, acc.0 * z.1 + acc.1 * z.0);
        }
        acc
    };
    let mut roots: Vec<(f64, f64)> = (1..=n as i32).map(|k| cpow((0.4, 0.9), k)).collect();
    for _ in 0..500 {
        for i in 0..n {
            let num = eval(roots[i]);
            let mut den = (1.0, 0.0);
            for j in 0..n {
                if i != j {
                    den = cmul(den, (roots[i].0 - roots[j].0, roots[i].1 - roots[j].1));
                }
            }
            let d = cdiv(num, den);
            roots[i] = (roots[i].0 - d.0, roots[i].1 - d.1);
        }
    }
    // |H(jw)|^2 = 1/2 at the -3 dB point; find it by bisection and scale the poles to it.
    let gain = |w: f64| {
        roots.iter().fold(1.0, |g, p| {
            let m0 = p.0 * p.0 + p.1 * p.1;
            let m = p.0 * p.0 + (w - p.1) * (w - p.1);
            g * m0 / m
        })
    };
    let (mut lo, mut hi) = (0.01, 10.0);
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if gain(mid) > 0.5 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    roots.iter().map(|p| (p.0 / lo, p.1 / lo)).collect()
}

fn cmul(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

fn cdiv(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let m = b.0 * b.0 + b.1 * b.1;
    ((a.0 * b.0 + a.1 * b.1) / m, (a.1 * b.0 - a.0 * b.1) / m)
}

fn cpow(z: (f64, f64), k: i32) -> (f64, f64) {
    (0..k).fold((1.0, 0.0), |a, _| cmul(a, z))
}

/// A section's coefficients (b0, b1, b2, a1, a2), a0 being 1.
type Coeffs = [f64; 5];

/// The low-pass sections of a Bessel filter: each conjugate pole pair through the bilinear transform, prewarped at
/// the corner.
fn bessel_lowpass(poles: &[(f64, f64)], sample_rate: f64, hz: f64) -> Vec<Coeffs> {
    let wc = 2.0 * sample_rate * (PI * hz / sample_rate).tan();
    let k = 2.0 * sample_rate;
    poles
        .iter()
        .filter(|p| p.1 > 0.0)
        .map(|p| {
            // s^2 - 2 re s + |p|^2, scaled by wc.
            let (re, m2) = (p.0 * wc, (p.0 * p.0 + p.1 * p.1) * wc * wc);
            let a0 = k * k - 2.0 * re * k + m2;
            let a1 = 2.0 * m2 - 2.0 * k * k;
            let a2 = k * k + 2.0 * re * k + m2;
            [m2 / a0, 2.0 * m2 / a0, m2 / a0, a1 / a0, a2 / a0]
        })
        .collect()
}

/// A cascade's group delay at DC, in samples.
fn dc_delay(sections: &[Coeffs]) -> f64 {
    sections
        .iter()
        .map(|c| {
            let (bs, bk) = (c[0] + c[1] + c[2], c[1] + 2.0 * c[2]);
            let (as_, ak) = (1.0 + c[3] + c[4], c[3] + 2.0 * c[4]);
            bk / bs - ak / as_
        })
        .sum()
}

/// The corner nearest `hz` at which the filter delays by a whole number of samples, so the dry path can be delayed
/// to match exactly, and that delay.
fn int_delay_corner(poles: &[(f64, f64)], sample_rate: f64, hz: f64) -> (Vec<Coeffs>, usize) {
    let delay = dc_delay(&bessel_lowpass(poles, sample_rate, hz));
    let want = delay.round().max(1.0);
    // The delay falls about as 1/corner; a few steps settle it.
    let mut f = hz * delay / want;
    for _ in 0..8 {
        let d = dc_delay(&bessel_lowpass(poles, sample_rate, f));
        f *= d / want;
    }
    (bessel_lowpass(poles, sample_rate, f), want as usize)
}

/// A cascade of up to four sections, stereo.
#[derive(Clone, Copy, Default)]
struct Cascade {
    sections: [[f32; 5]; 4],
    state: [[[f32; 2]; 2]; 4],
    len: usize,
}

impl Cascade {
    fn new(coeffs: &[Coeffs]) -> Self {
        let mut c = Self { len: coeffs.len().min(4), ..Self::default() };
        for (s, k) in c.sections.iter_mut().zip(coeffs) {
            *s = k.map(|v| v as f32);
        }
        c
    }

    #[inline]
    fn process(&mut self, mut x: [f32; 2]) -> [f32; 2] {
        for (k, z) in self.sections[..self.len].iter().zip(&mut self.state) {
            for c in 0..2 {
                let y = k[0] * x[c] + z[0][c];
                z[0][c] = k[1] * x[c] - k[3] * y + z[1][c];
                z[1][c] = k[2] * x[c] - k[4] * y;
                x[c] = y;
            }
        }
        x
    }
}

/// The longest delay a Bessel mix needs, in frames: a power of two, so the line wraps by a mask.
const MAX_DELAY: usize = 512;
const _: () = assert!(MAX_DELAY.is_power_of_two());

/// A whole-sample stereo delay.
struct Delay {
    line: Box<[[f32; 2]; MAX_DELAY]>,
    at: usize,
    len: usize,
}

impl Delay {
    fn new() -> Self {
        Self { line: Box::new([[0.0; 2]; MAX_DELAY]), at: 0, len: 0 }
    }

    fn set(&mut self, len: usize) {
        self.len = len.min(MAX_DELAY - 1);
        self.clear();
    }

    fn clear(&mut self) {
        self.line.fill([0.0; 2]);
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        if self.len == 0 {
            return x;
        }
        self.line[self.at] = x;
        let out = self.line[(self.at + MAX_DELAY - self.len) & (MAX_DELAY - 1)];
        self.at = (self.at + 1) & (MAX_DELAY - 1);
        out
    }
}

/// The phase-linear Bessel mix: the low band is a Bessel low-pass at the low corner, the band below the high corner
/// another, delayed to line up, and the full signal delayed by the low filter's delay; the bands are their
/// differences, so with flat gains the sum is just the delayed input.
struct LvMix {
    low1: Cascade,
    low2: Cascade,
    delay2: Delay,
    delay3: Delay,
}

impl LvMix {
    fn new(order: usize, sample_rate: f64) -> Self {
        let poles = bessel_poles(order);
        let (c1, d1) = int_delay_corner(&poles, sample_rate, EQ_LOW_HZ);
        let (c2, d2) = int_delay_corner(&poles, sample_rate, EQ_HIGH_HZ);
        let mut s =
            Self { low1: Cascade::new(&c1), low2: Cascade::new(&c2), delay2: Delay::new(), delay3: Delay::new() };
        s.delay2.set(d1.saturating_sub(d2));
        s.delay3.set(d1);
        s
    }

    fn clear(&mut self) {
        self.low1.state = Default::default();
        self.low2.state = Default::default();
        self.delay2.clear();
        self.delay3.clear();
    }

    #[inline]
    fn process(&mut self, x: [f32; 2], g: [f32; 3]) -> [f32; 2] {
        let (low_gain, mid_gain, high_gain) = (g[0] - g[1], g[1] - g[2], g[2]);
        let high = self.delay3.process(x);
        let band = self.low2.process(self.delay2.process(x));
        let low = self.low1.process(x);
        std::array::from_fn(|c| low[c] * low_gain + band[c] * mid_gain + high[c] * high_gain)
    }
}

/// Butterworth sections' Q for order 4.
const BUTTERWORTH4_Q: [f64; 2] = [0.541_196_1, 1.306_563];

fn lr8(sample_rate: f64, hz: f64, high: bool) -> [Biquad; 4] {
    std::array::from_fn(|k| {
        let q = BUTTERWORTH4_Q[k % 2];
        if high { Biquad::highpass(sample_rate, hz, q) } else { Biquad::lowpass(sample_rate, hz, q) }
    })
}

#[inline]
fn run(chain: &mut [Biquad; 4], x: [f32; 2]) -> [f32; 2] {
    chain.iter_mut().fold(x, |s, f| f.process(s))
}

/// Eighth-order Linkwitz-Riley crossovers (two fourth-order Butterworths each): 48 dB an octave.
struct LinkwitzRiley8 {
    low1: [Biquad; 4],
    high1: [Biquad; 4],
    low2: [Biquad; 4],
    high2: [Biquad; 4],
}

impl LinkwitzRiley8 {
    fn new(sample_rate: f64) -> Self {
        Self {
            low1: lr8(sample_rate, EQ_LOW_HZ, false),
            high1: lr8(sample_rate, EQ_LOW_HZ, true),
            low2: lr8(sample_rate, EQ_HIGH_HZ, false),
            high2: lr8(sample_rate, EQ_HIGH_HZ, true),
        }
    }

    #[inline]
    fn process(&mut self, x: [f32; 2], g: [f32; 3]) -> [f32; 2] {
        let high = run(&mut self.high2, x);
        let below = run(&mut self.low2, x);
        let upper = std::array::from_fn(|c| high[c] * g[2] + below[c] * g[1]);
        let upper = run(&mut self.high1, upper);
        let low = run(&mut self.low1, below);
        std::array::from_fn(|c| low[c] * g[0] + upper[c])
    }
}

const MIN_HZ: f64 = 10.0;
const MAX_HZ: f64 = 22_050.0;
const Q_BOOST: f64 = 0.3;
const Q_KILL: f64 = 0.9;
const Q_SHELF: f64 = 0.4;
const BOOST_DB: f64 = 12.0;
/// The kill depth of the plain biquad EQ, and of the full-kill one's bells before the Bessel mix takes over.
const BIQUAD_KILL_DB: f64 = -26.0;
const FULL_KILL_DB: f64 = -23.0;
/// Below this gain the full-kill EQ hands the cut to the Bessel mix, which reaches silence.
const BESSEL_START: f64 = 0.25;

/// The geometric middle of two frequencies.
fn centre(low: f64, high: f64) -> f64 {
    (low * high).sqrt()
}

/// A band's three filters: a bell to boost, and a bell or shelf to cut. Only one of a pair is ever not flat, and a
/// flat filter is skipped.
#[derive(Clone, Copy)]
struct Band {
    boost: Biquad,
    cut: Biquad,
    boost_db: f64,
    cut_db: f64,
}

impl Band {
    const FLAT: Self = Self { boost: Biquad::FLAT, cut: Biquad::FLAT, boost_db: 0.0, cut_db: 0.0 };
}

/// What a cut filter is.
#[derive(Clone, Copy)]
enum Cut {
    Bell(f64),
    LowShelf(f64),
    HighShelf(f64),
}

struct BiquadEq {
    sample_rate: f64,
    bands: [Band; 3],
    boost_hz: [f64; 3],
    cuts: [Cut; 3],
    /// The full-kill version's Bessel mix for the last stretch to silence.
    kill: Option<LvMix>,
    last: [f32; 3],
}

impl BiquadEq {
    fn new(sample_rate: f64, full_kill: bool) -> Self {
        let lo = centre(MIN_HZ, EQ_LOW_HZ);
        let mid = centre(EQ_LOW_HZ, EQ_HIGH_HZ);
        let hi = centre(EQ_HIGH_HZ, MAX_HZ);
        let cuts = if full_kill {
            [Cut::LowShelf(lo * 2.0), Cut::Bell(mid), Cut::HighShelf(hi / 2.0)]
        } else {
            [Cut::Bell(lo), Cut::Bell(mid), Cut::HighShelf(hi / 2.0)]
        };
        Self {
            sample_rate,
            bands: [Band::FLAT; 3],
            boost_hz: [lo, mid, hi],
            cuts,
            kill: full_kill.then(|| LvMix::new(4, sample_rate)),
            last: [f32::NAN; 3],
        }
    }

    fn clear(&mut self) {
        self.bands = [Band::FLAT; 3];
        self.last = [f32::NAN; 3];
        if let Some(mix) = &mut self.kill {
            mix.clear();
        }
    }

    /// A knob's gain as the biquads' boost or cut in dB.
    fn db(&self, g: f64) -> f64 {
        if self.kill.is_some() {
            if g > BESSEL_START {
                20.0 * g.log10()
            } else {
                let start = 20.0 * BESSEL_START.log10();
                (FULL_KILL_DB - start) * (1.0 - g / BESSEL_START) + start
            }
        } else if g >= 1.0 {
            (20.0 * g.log10()).min(BOOST_DB)
        } else {
            (g - 1.0) * -BIQUAD_KILL_DB
        }
    }

    fn update(&mut self, g: [f32; 3]) {
        if g == self.last {
            return;
        }
        self.last = g;
        for k in 0..3 {
            let db = self.db(f64::from(g[k]));
            let b = &mut self.bands[k];
            let boost = db.max(0.0);
            if boost != b.boost_db {
                b.boost_db = boost;
                b.boost.set_peaking(self.sample_rate, self.boost_hz[k], Q_BOOST, boost);
            }
            let cut = db.min(0.0);
            if cut != b.cut_db {
                b.cut_db = cut;
                match self.cuts[k] {
                    Cut::Bell(hz) => b.cut.set_peaking(self.sample_rate, hz, Q_KILL, cut),
                    Cut::LowShelf(hz) => b.cut.set_low_shelf(self.sample_rate, hz, Q_SHELF, cut),
                    Cut::HighShelf(hz) => b.cut.set_high_shelf(self.sample_rate, hz, Q_SHELF, cut),
                }
            }
        }
    }

    #[inline]
    fn process(&mut self, mut x: [f32; 2], g: [f32; 3]) -> [f32; 2] {
        self.update(g);
        for b in &mut self.bands {
            if b.boost_db != 0.0 {
                x = b.boost.process(x);
            }
            if b.cut_db != 0.0 {
                x = b.cut.process(x);
            }
        }
        if let Some(mix) = &mut self.kill {
            let ratio = g.map(|v| (v / BESSEL_START as f32).min(1.0));
            x = mix.process(x, ratio);
        }
        x
    }
}

/// A deck's EQ in whichever design is picked; a change of design starts the new one from silence.
pub struct DeckEq {
    sample_rate: f64,
    design: Design,
    /// The setting it last took up.
    seen: u8,
    isolator: Isolator,
    bessel4: LvMix,
    bessel8: LvMix,
    lr8: LinkwitzRiley8,
    full_kill: BiquadEq,
    biquad: BiquadEq,
    /// How much of the filtered sound is heard, 0 (bypassed: the input itself) to 1.
    wet: f32,
    wet_step: f32,
}

impl DeckEq {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            sample_rate,
            design: Design::Isolator,
            seen: u8::MAX,
            isolator: Isolator::new(sample_rate),
            bessel4: LvMix::new(4, sample_rate),
            bessel8: LvMix::new(8, sample_rate),
            lr8: LinkwitzRiley8::new(sample_rate),
            full_kill: BiquadEq::new(sample_rate, true),
            biquad: BiquadEq::new(sample_rate, false),
            wet: 0.0,
            wet_step: (1.0 / (BYPASS_FADE_SECONDS * sample_rate)) as f32,
        }
    }

    /// Starts the current design from silence.
    fn restart(&mut self) {
        match self.design {
            Design::Isolator => self.isolator = Isolator::new(self.sample_rate),
            Design::Bessel4 => self.bessel4.clear(),
            Design::Bessel8 => self.bessel8.clear(),
            Design::LinkwitzRiley8 => self.lr8 = LinkwitzRiley8::new(self.sample_rate),
            Design::BiquadFullKill => self.full_kill.clear(),
            Design::Biquad => self.biquad.clear(),
        }
    }

    /// Takes up the design picked in settings. Every design is built up front, so a change only clears the new one's
    /// state and allocates nothing.
    #[inline]
    fn follow_setting(&mut self) {
        let index = DECK_EQ.load(Ordering::Relaxed);
        if index == self.seen {
            return;
        }
        self.seen = index;
        let want = design(index);
        if want != self.design {
            self.design = want;
            self.restart();
            // The new one fades in from the input, but a delaying one is always heard (its delay is its timing).
            self.wet = if want.delays() { 1.0 } else { 0.0 };
        }
    }

    /// The EQ at `gains`. With every band at unity it is a true bypass (the input, sample for sample), fading over
    /// `BYPASS_FADE_SECONDS` to and from the filtered sound; a design that delays keeps running instead.
    #[inline]
    pub fn process(&mut self, x: [f32; 2], gains: [f32; 3]) -> [f32; 2] {
        self.follow_setting();
        let bypass = gains == [1.0; 3] && !self.design.delays();
        if bypass && self.wet == 0.0 {
            return x;
        }
        let y = self.filtered(x, gains);
        if bypass {
            self.wet = (self.wet - self.wet_step).max(0.0);
            if self.wet == 0.0 {
                // What it holds is stale by the time a band moves again.
                self.restart();
                return x;
            }
        } else if self.wet < 1.0 {
            self.wet = (self.wet + self.wet_step).min(1.0);
        } else {
            return y;
        }
        [x[0] + (y[0] - x[0]) * self.wet, x[1] + (y[1] - x[1]) * self.wet]
    }

    #[inline]
    fn filtered(&mut self, x: [f32; 2], gains: [f32; 3]) -> [f32; 2] {
        match self.design {
            Design::Isolator => self.isolator.process(x, gains),
            Design::Bessel4 => self.bessel4.process(x, gains),
            Design::Bessel8 => self.bessel8.process(x, gains),
            Design::LinkwitzRiley8 => self.lr8.process(x, gains),
            Design::BiquadFullKill => self.full_kill.process(x, gains),
            Design::Biquad => self.biquad.process(x, gains),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    fn tone(eq: &mut DeckEq, hz: f32, gains: [f32; 3]) -> f32 {
        let n = 48_000;
        let mut sum = 0.0;
        for i in 0..n {
            let x = (std::f32::consts::TAU * hz * i as f32 / SR as f32).sin();
            let y = eq.process([x, x], gains);
            assert!(y[0].is_finite());
            if i >= n / 2 {
                sum += y[0] * y[0];
            }
        }
        (sum / (n / 2) as f32 * 2.0).sqrt()
    }

    fn with(design: Design) -> DeckEq {
        let mut eq = DeckEq::new(SR);
        eq.seen = DECK_EQ.load(Ordering::Relaxed);
        eq.design = design;
        eq.wet = if design.delays() { 1.0 } else { 0.0 };
        eq
    }

    /// Flat, the EQ hands back its input exactly: a click comes out a click, not an allpass's ring.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn flat_is_a_true_bypass_and_a_move_fades_in_and_out() {
        let click = |i: usize| if i == 100 { 1.0 } else { 0.0 };
        for d in [Design::Isolator, Design::LinkwitzRiley8, Design::BiquadFullKill, Design::Biquad] {
            let mut eq = with(d);
            for i in 0..2_000 {
                assert_eq!(eq.process([click(i); 2], [1.0; 3]), [click(i); 2], "{d:?}");
            }
            // A cut fades in over the bypass fade, then all of it is heard.
            let fade = (BYPASS_FADE_SECONDS * SR) as usize;
            let tone = |i: usize| (i as f32 * 0.05).sin();
            let cut: Vec<f32> = (0..4 * fade).map(|i| eq.process([tone(i); 2], [0.3, 1.0, 1.0])[0]).collect();
            assert!(eq.wet == 1.0 && cut.iter().all(|v| v.is_finite()), "{d:?}");
            // Back at flat it fades out, then is the input again, with nothing left ringing.
            for i in 0..fade + 1 {
                eq.process([tone(i); 2], [1.0; 3]);
            }
            assert_eq!(eq.wet, 0.0, "{d:?}");
            for i in 0..2_000 {
                assert_eq!(eq.process([click(i); 2], [1.0; 3]), [click(i); 2], "{d:?} after a move");
            }
        }
        // The phase-linear mixes keep their whole-sample delay at flat.
        let mut eq = with(Design::Bessel4);
        let out: Vec<f32> = (0..400).map(|i| eq.process([click(i); 2], [1.0; 3])[0]).collect();
        assert!(out[100] != 1.0 && out.iter().any(|v| (v - 1.0).abs() < 1e-4));
    }

    #[test]
    fn bessel_poles_match_the_tables() {
        // Order 4, -3 dB normalised: -1.3701 +- 0.4103j and -0.9952 +- 1.2571j.
        let mut p = bessel_poles(4);
        p.sort_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
        assert!((p[0].0 + 1.3701).abs() < 1e-3 && (p[0].1.abs() - 0.4103).abs() < 1e-3, "{p:?}");
        assert!((p[3].0 + 0.9952).abs() < 1e-3 && (p[3].1.abs() - 1.2571).abs() < 1e-3, "{p:?}");
        assert_eq!(bessel_poles(8).len(), 8);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_design_is_flat_at_unity_and_kills() {
        for d in [
            Design::Isolator,
            Design::Bessel4,
            Design::Bessel8,
            Design::LinkwitzRiley8,
            Design::BiquadFullKill,
            Design::Biquad,
        ] {
            for hz in [60.0, 1000.0, 8000.0] {
                let level = tone(&mut with(d), hz, [1.0; 3]);
                assert!((level - 1.0).abs() < 0.03, "{d:?} {hz} Hz flat: {level}");
            }
            let full = matches!(d, Design::Biquad);
            let low = tone(&mut with(d), 50.0, [0.0, 1.0, 1.0]);
            let high = tone(&mut with(d), 12_000.0, [1.0, 1.0, 0.0]);
            // The plain biquad cuts 26 dB, less up in the high shelf's slope; the rest kill outright.
            let floor = if full { 0.1 } else { 0.02 };
            assert!(low < floor && high < floor, "{d:?} kills: low {low} high {high}");
        }
    }

    #[test]
    fn bessel_delay_is_whole_and_lines_up() {
        let poles = bessel_poles(4);
        let (c, d) = int_delay_corner(&poles, SR, EQ_LOW_HZ);
        assert!((dc_delay(&c) - d as f64).abs() < 1e-3);
        // The mix at unity is the input, delayed: an impulse comes out as one sample.
        let mut eq = with(Design::Bessel4);
        let out: Vec<f32> = (0..1000).map(|i| eq.process([if i == 0 { 1.0 } else { 0.0 }; 2], [1.0; 3])[0]).collect();
        let peak = out.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).map(|(i, _)| i);
        assert_eq!(peak, Some(d));
        assert!((out[d] - 1.0).abs() < 1e-4);
    }
}
