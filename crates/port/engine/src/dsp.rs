//! Filters used by the mixer and the analyser.

use std::f64::consts::PI;

/// A stereo biquad (RBJ cookbook), transposed direct form II.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl Default for Biquad {
    fn default() -> Self {
        Self::FLAT
    }
}

impl Biquad {
    /// Passes everything unchanged.
    pub const FLAT: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: [0.0; 2], z2: [0.0; 2] };

    pub fn lowpass(sample_rate: f64, freq: f64, q: f64) -> Self {
        let mut f = Self::default();
        f.set_lowpass(sample_rate, freq, q);
        f
    }

    pub fn highpass(sample_rate: f64, freq: f64, q: f64) -> Self {
        let mut f = Self::default();
        f.set_highpass(sample_rate, freq, q);
        f
    }

    /// Changes the coefficients, keeping the state so a sweep does not click.
    pub fn set_lowpass(&mut self, sample_rate: f64, freq: f64, q: f64) {
        let (cos, alpha) = Self::prewarp(sample_rate, freq, q);
        self.set((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha);
    }

    pub fn set_highpass(&mut self, sample_rate: f64, freq: f64, q: f64) {
        let (cos, alpha) = Self::prewarp(sample_rate, freq, q);
        self.set((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha);
    }

    /// Passes every frequency at full level, turning the phase by half a turn at `freq`.
    pub fn allpass(sample_rate: f64, freq: f64, q: f64) -> Self {
        let (cos, alpha) = Self::prewarp(sample_rate, freq, q);
        let mut f = Self::default();
        f.set(1.0 - alpha, -2.0 * cos, 1.0 + alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha);
        f
    }

    /// A bell boosting or cutting `db` around `freq`.
    pub fn set_peaking(&mut self, sample_rate: f64, freq: f64, q: f64, db: f64) {
        let (cos, alpha) = Self::prewarp(sample_rate, freq, q);
        let a = 10f64.powf(db / 40.0);
        self.set(1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a);
    }

    /// Everything under `freq` lifted or cut by `db`.
    pub fn set_low_shelf(&mut self, sample_rate: f64, freq: f64, q: f64, db: f64) {
        let (cos, alpha) = Self::prewarp(sample_rate, freq, q);
        let a = 10f64.powf(db / 40.0);
        let (up, down, s) = (a + 1.0, a - 1.0, 2.0 * a.sqrt() * alpha);
        self.set(
            a * (up - down * cos + s),
            2.0 * a * (down - up * cos),
            a * (up - down * cos - s),
            up + down * cos + s,
            -2.0 * (down + up * cos),
            up + down * cos - s,
        );
    }

    /// Everything over `freq` lifted or cut by `db`.
    pub fn set_high_shelf(&mut self, sample_rate: f64, freq: f64, q: f64, db: f64) {
        let (cos, alpha) = Self::prewarp(sample_rate, freq, q);
        let a = 10f64.powf(db / 40.0);
        let (up, down, s) = (a + 1.0, a - 1.0, 2.0 * a.sqrt() * alpha);
        self.set(
            a * (up + down * cos + s),
            -2.0 * a * (down + up * cos),
            a * (up + down * cos - s),
            up - down * cos + s,
            2.0 * (down - up * cos),
            up - down * cos - s,
        );
    }

    fn prewarp(sample_rate: f64, freq: f64, q: f64) -> (f64, f64) {
        let w = 2.0 * PI * freq.clamp(10.0, sample_rate * 0.45) / sample_rate;
        (w.cos(), w.sin() / (2.0 * q))
    }

    fn set(&mut self, b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) {
        self.b0 = (b0 / a0) as f32;
        self.b1 = (b1 / a0) as f32;
        self.b2 = (b2 / a0) as f32;
        self.a1 = (a1 / a0) as f32;
        self.a2 = (a2 / a0) as f32;
    }

    #[inline]
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut y = [0.0; 2];
        for c in 0..2 {
            y[c] = self.b0 * x[c] + self.z1[c];
            self.z1[c] = self.b1 * x[c] - self.a1 * y[c] + self.z2[c];
            self.z2[c] = self.b2 * x[c] - self.a2 * y[c];
        }
        y
    }
}

/// Two stereo biquads side by side, each with its own input: the four channels are worked out together,
/// each exactly as `Biquad::process` would.
#[derive(Clone, Copy, Debug)]
struct BiquadPair {
    b0: [f32; 4],
    b1: [f32; 4],
    b2: [f32; 4],
    a1: [f32; 4],
    a2: [f32; 4],
    z1: [f32; 4],
    z2: [f32; 4],
}

impl BiquadPair {
    fn new(first: Biquad, second: Biquad) -> Self {
        let both = |f: fn(&Biquad) -> f32| [f(&first), f(&first), f(&second), f(&second)];
        Self {
            b0: both(|f| f.b0),
            b1: both(|f| f.b1),
            b2: both(|f| f.b2),
            a1: both(|f| f.a1),
            a2: both(|f| f.a2),
            z1: [first.z1[0], first.z1[1], second.z1[0], second.z1[1]],
            z2: [first.z2[0], first.z2[1], second.z2[0], second.z2[1]],
        }
    }

    /// The first filter's frame in the lower half of `x` and of the result, the second's in the upper.
    #[inline(always)]
    fn process(&mut self, x: [f32; 4]) -> [f32; 4] {
        let mut y = [0.0; 4];
        for c in 0..4 {
            y[c] = self.b0[c] * x[c] + self.z1[c];
        }
        for c in 0..4 {
            self.z1[c] = self.b1[c] * x[c] - self.a1[c] * y[c] + self.z2[c];
        }
        for c in 0..4 {
            self.z2[c] = self.b2[c] * x[c] - self.a2[c] * y[c];
        }
        y
    }
}

/// Fourth-order Linkwitz-Riley filter: two cascaded Butterworth biquads.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lr4([Biquad; 2]);

impl Lr4 {
    pub fn lowpass(sample_rate: f64, freq: f64) -> Self {
        let f = Biquad::lowpass(sample_rate, freq, std::f64::consts::FRAC_1_SQRT_2);
        Self([f, f])
    }

    pub fn highpass(sample_rate: f64, freq: f64) -> Self {
        let f = Biquad::highpass(sample_rate, freq, std::f64::consts::FRAC_1_SQRT_2);
        Self([f, f])
    }

    /// Changes the cutoff, keeping the state so a sweep does not click.
    pub fn set_lowpass(&mut self, sample_rate: f64, freq: f64) {
        for b in &mut self.0 {
            b.set_lowpass(sample_rate, freq, std::f64::consts::FRAC_1_SQRT_2);
        }
    }

    pub fn set_highpass(&mut self, sample_rate: f64, freq: f64) {
        for b in &mut self.0 {
            b.set_highpass(sample_rate, freq, std::f64::consts::FRAC_1_SQRT_2);
        }
    }

    #[inline]
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let y = self.0[0].process(x);
        self.0[1].process(y)
    }
}

/// Crossover frequencies of the 3-band EQ.
pub const EQ_LOW_HZ: f64 = 246.0;
pub const EQ_HIGH_HZ: f64 = 2484.0;

/// Three-band isolator EQ built from two Linkwitz-Riley crossovers. With every
/// gain at 1 the bands sum to a flat magnitude response, and a gain of 0 kills
/// a band completely.
#[derive(Clone, Copy, Debug)]
pub struct Isolator {
    // A crossover's high-pass is its low-pass taken from the second-order allpass its two halves sum to; the low band
    // goes through the upper allpass too, to stay in phase. Filters fed at the same moment are paired: seven cost about four.
    /// The lower crossover's first low-pass half, and its allpass.
    low_first: BiquadPair,
    /// The lower crossover's second low-pass half.
    low_second: Biquad,
    /// The upper crossover's first low-pass half, and its allpass.
    mid_first: BiquadPair,
    /// The upper crossover's second low-pass half, and the upper allpass for the low band.
    mid_second: BiquadPair,
}

impl Isolator {
    pub fn new(sample_rate: f64) -> Self {
        let all = |hz| Biquad::allpass(sample_rate, hz, std::f64::consts::FRAC_1_SQRT_2);
        let half = |hz| Biquad::lowpass(sample_rate, hz, std::f64::consts::FRAC_1_SQRT_2);
        Self {
            low_first: BiquadPair::new(half(EQ_LOW_HZ), all(EQ_LOW_HZ)),
            low_second: half(EQ_LOW_HZ),
            mid_first: BiquadPair::new(half(EQ_HIGH_HZ), all(EQ_HIGH_HZ)),
            mid_second: BiquadPair::new(half(EQ_HIGH_HZ), all(EQ_HIGH_HZ)),
        }
    }

    /// Splits a frame into (low, mid, high).
    #[inline]
    pub fn split(&mut self, x: [f32; 2]) -> [[f32; 2]; 3] {
        let [l, r, all_l, all_r] = self.low_first.process([x[0], x[1], x[0], x[1]]);
        let below = self.low_second.process([l, r]);
        let rest = [all_l - below[0], all_r - below[1]];
        let [l, r, all_l, all_r] = self.mid_first.process([rest[0], rest[1], rest[0], rest[1]]);
        let [mid_l, mid_r, low_l, low_r] = self.mid_second.process([l, r, below[0], below[1]]);
        [[low_l, low_r], [mid_l, mid_r], [all_l - mid_l, all_r - mid_r]]
    }

    #[inline]
    pub fn process(&mut self, x: [f32; 2], gains: [f32; 3]) -> [f32; 2] {
        let [lo, mid, hi] = self.split(x);
        let mut y = [0.0; 2];
        for c in 0..2 {
            y[c] = lo[c] * gains[0] + mid[c] * gains[1] + hi[c] * gains[2];
        }
        y
    }
}

/// A stereo state-variable filter in Andrew Simper's trapezoidal form: it
/// stays stable and smooth however fast its cutoff moves, so the cutoff can
/// glide every sample.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Svf {
    /// tan(pi * cutoff / rate), gliding towards `target`.
    g: f32,
    target: f32,
    /// 1/Q, gliding towards `k_target`.
    pub(crate) k: f32,
    k_target: f32,
    ic1: [f32; 2],
    ic2: [f32; 2],
}

impl Svf {
    pub(crate) fn set(&mut self, sample_rate: f32, freq: f32, q: f32) {
        let f = freq.clamp(10.0, 0.45 * sample_rate);
        self.target = (std::f32::consts::PI * f / sample_rate).tan();
        self.k_target = 1.0 / q;
        if self.g == 0.0 {
            self.g = self.target;
            self.k = self.k_target;
        }
    }

    /// Low-pass, band-pass and high-pass outputs for one frame.
    #[inline]
    pub(crate) fn process(&mut self, x: [f32; 2]) -> [[f32; 2]; 3] {
        // About 5 ms to glide to a new cutoff, but never more than about a sixtieth of an octave
        // per sample: a jump across the whole range (a MIDI knob slammed from end to end) then
        // sweeps over about 12 ms instead of leaping several octaves in the first samples.
        let step = (self.target - self.g) * 0.004;
        let most = self.g * 0.012;
        self.g += step.clamp(-most, most);
        if self.k != self.k_target {
            let d = self.k_target - self.k;
            self.k = if d.abs() < 1e-6 { self.k_target } else { self.k + d * 0.004 };
        }
        let (g, k) = (self.g, self.k);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let mut out = [[0.0; 2]; 3];
        for c in 0..2 {
            let v3 = x[c] - self.ic2[c];
            let v1 = a1 * self.ic1[c] + a2 * v3;
            let v2 = self.ic2[c] + a2 * self.ic1[c] + a3 * v3;
            self.ic1[c] = 2.0 * v1 - self.ic1[c];
            self.ic2[c] = 2.0 * v2 - self.ic2[c];
            out[0][c] = v2;
            out[1][c] = v1;
            out[2][c] = x[c] - k * v1 - v2;
        }
        out
    }
}

/// Where [`BandSplit`] parts the low, mid and high bands, in Hz: about where a DJM's FX Frequency buttons split them,
/// the kick and bass under the first, the hats and air over the second.
pub(crate) const BAND_EDGES: [f32; 2] = [250.0, 3_000.0];

/// A three-way Linkwitz-Riley crossover (4th order, 24 dB per octave) on a stereo signal: the lows split off at the
/// first edge, the rest split at the second, and the lows passed through the second edge's all-pass so the three stay
/// in phase. Together they add up to the input through two all-passes ([`BandSplit::process`] returns that sum too),
/// with no dip or bump anywhere. A plain subtraction (input minus a low-pass) would leak about -5 dB of the lows into
/// the band above at 50 Hz, as the low-pass's phase lags, so sending only the mids and highs through an echo would
/// still echo the kick.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BandSplit {
    /// Each crossover: a first Butterworth stage, then a second one each for the low-pass and the high-pass.
    lo: [Svf; 3],
    hi: [Svf; 3],
    /// The upper edge's all-pass, for the lows.
    ap: Svf,
}

impl BandSplit {
    pub(crate) fn new(sample_rate: f32) -> Self {
        let mut s = Self::default();
        for (f, edge) in [(&mut s.lo, BAND_EDGES[0]), (&mut s.hi, BAND_EDGES[1])] {
            for svf in f.iter_mut() {
                svf.set(sample_rate, edge, std::f32::consts::FRAC_1_SQRT_2);
            }
        }
        s.ap.set(sample_rate, BAND_EDGES[1], std::f32::consts::FRAC_1_SQRT_2);
        s
    }

    /// The low, mid and high bands of one frame, and their sum.
    #[inline]
    pub(crate) fn process(&mut self, x: [f32; 2]) -> ([[f32; 2]; 3], [f32; 2]) {
        let cross = |f: &mut [Svf; 3], x: [f32; 2]| {
            let [first, lp, hp] = f;
            let a = first.process(x);
            (lp.process(a[0])[0], hp.process(a[2])[2])
        };
        let (low, rest) = cross(&mut self.lo, x);
        let (mid, high) = cross(&mut self.hi, rest);
        // All-pass: low + high - k * band = input - 2k * band.
        let k = self.ap.k;
        let a = self.ap.process(low);
        let low = [a[0][0] + a[2][0] - k * a[1][0], a[0][1] + a[2][1] - k * a[1][1]];
        let sum = [low[0] + mid[0] + high[0], low[1] + mid[1] + high[1]];
        ([low, mid, high], sum)
    }
}

/// The deck's quick filter knob: low-pass below the centre, high-pass above it. Both halves are gliding
/// state-variable filters, so turning the knob, even fast or by big MIDI steps, sweeps smoothly instead
/// of zipping, and each half fades in and out around the centre instead of switching on with a click.
#[derive(Clone, Copy, Debug)]
pub struct SweepFilter {
    sample_rate: f32,
    knob: f64,
    lp: Svf,
    hp: Svf,
    /// How much of the low-pass and of the high-pass is heard, gliding
    /// towards `target`.
    mix: [f32; 2],
    target: [f32; 2],
}

/// Per-sample glide of [`SweepFilter`]'s mix: about 5 ms, like [`Svf`]'s cutoff.
const SWEEP_GLIDE: f32 = 0.004;

impl SweepFilter {
    pub fn new(sample_rate: f64) -> Self {
        let mut f = Self {
            sample_rate: sample_rate as f32,
            knob: -1.0,
            lp: Svf::default(),
            hp: Svf::default(),
            mix: [0.0; 2],
            target: [0.0; 2],
        };
        f.set(0.5);
        f
    }

    /// `knob` is 0..1 with 0.5 meaning off.
    pub fn set(&mut self, knob: f64) {
        if (knob - self.knob).abs() < 1e-6 {
            return;
        }
        self.knob = knob;
        // Exponential sweeps: 20 kHz down to 60 Hz, and 20 Hz up to 10 kHz.
        let lp = 60.0 * (20_000.0f64 / 60.0).powf((knob * 2.0).min(1.0));
        let hp = 20.0 * (10_000.0f64 / 20.0).powf(((knob - 0.5) * 2.0).max(0.0));
        let q = 0.85;
        self.lp.set(self.sample_rate, lp as f32, q);
        self.hp.set(self.sample_rate, hp as f32, q);
        // Each half fades in over the first 1.5% of its travel.
        let amount = |x: f64| ((x - 0.005) / 0.015).clamp(0.0, 1.0) as f32;
        self.target = [amount(0.5 - knob), amount(knob - 0.5)];
    }

    pub fn active(&self) -> bool {
        self.mix != [0.0; 2] || self.target != [0.0; 2]
    }

    #[inline]
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        if !self.active() {
            return x;
        }
        let mut y = x;
        for (k, (svf, out)) in [(&mut self.lp, 0), (&mut self.hp, 2)].into_iter().enumerate() {
            let m = &mut self.mix[k];
            let t = self.target[k];
            *m += (t - *m) * SWEEP_GLIDE;
            if (t - *m).abs() < 1e-5 {
                *m = t;
            }
            if *m == 0.0 && t == 0.0 {
                // Off: start afresh, at its cutoff, when it next fades in.
                *svf = Svf::default();
                continue;
            }
            let f = svf.process(x)[out];
            for c in 0..2 {
                y[c] += (f[c] - x[c]) * *m;
            }
        }
        y
    }
}

/// Whether decks clear up what they play (see [`Enhancer`]).
static AIR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Turns [`Enhancer`] on or off on every deck, at once; each fades over a few tens of ms.
pub fn set_air(on: bool) {
    AIR.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether decks clear up what they play, and so play the songs' added layers (see [`crate::restore`]).
pub fn air_on() -> bool {
    AIR.load(std::sync::atomic::Ordering::Relaxed)
}

/// A stereo biquad's bandpass, its peak at 0 dB.
fn bandpass(sample_rate: f64, freq: f64, q: f64) -> Biquad {
    let (cos, alpha) = Biquad::prewarp(sample_rate, freq, q);
    let mut f = Biquad::default();
    f.set(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha);
    f
}

/// The shelf of EBU R128's weighting, which weighs a level as ears do.
fn ears(sample_rate: f64) -> Biquad {
    let mut f = Biquad::default();
    f.set_high_shelf(sample_rate, 1_500.0, std::f64::consts::FRAC_1_SQRT_2, 4.0);
    f
}

/// Mono biquads side by side, each with its own coefficients and input, worked out together.
#[derive(Clone, Copy, Debug)]
struct Bank<const N: usize> {
    b0: [f32; N],
    b1: [f32; N],
    b2: [f32; N],
    a1: [f32; N],
    a2: [f32; N],
    z1: [f32; N],
    z2: [f32; N],
}

impl<const N: usize> Bank<N> {
    fn new(f: [Biquad; N]) -> Self {
        Self {
            b0: f.map(|f| f.b0),
            b1: f.map(|f| f.b1),
            b2: f.map(|f| f.b2),
            a1: f.map(|f| f.a1),
            a2: f.map(|f| f.a2),
            z1: [0.0; N],
            z2: [0.0; N],
        }
    }

    #[inline(always)]
    fn process(&mut self, x: [f32; N]) -> [f32; N] {
        let mut y = [0.0; N];
        for k in 0..N {
            y[k] = self.b0[k] * x[k] + self.z1[k];
            self.z1[k] = self.b1[k] * x[k] - self.a1[k] * y[k] + self.z2[k];
            self.z2[k] = self.b2[k] * x[k] - self.a2[k] * y[k];
        }
        y
    }

    fn clear(&mut self) {
        self.z1 = [0.0; N];
        self.z2 = [0.0; N];
    }
}

/// What [`Enhancer`] heard in a song and gives it, for one line in the log a few seconds in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    /// Where the song's top ends, in Hz; 0 when it reaches past 19 kHz.
    pub top_hz: f32,
    /// The bass, low mids, presence, highs and the sides' top, in dB against the mids (the sides' against the
    /// middle's top).
    pub levels: [f32; 5],
    /// dB given to the bass, low mids, presence, highs and the sides' top.
    pub given: [f32; 5],
    /// The made top's level under the band below the cut, in dB, when one is made.
    pub top_db: Option<f32>,
    /// The whole song's level change, in dB, to stay as loud as it came.
    pub level_db: f32,
}

impl std::fmt::Display for Heard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [bass, mud, presence, highs, sides] = self.given;
        match (self.top_hz > 0.0, self.top_db) {
            (true, Some(db)) => {
                write!(f, "its top ends at {:.1} kHz, a top is made above it {db:.1} dB", self.top_hz / 1e3)?
            }
            (true, None) => write!(f, "its top ends at {:.1} kHz, too high to make one", self.top_hz / 1e3)?,
            _ => write!(f, "its top is whole")?,
        }
        let [lb, lm, lp, lh, ls] = self.levels;
        write!(
            f,
            "; heard bass {lb:+.1}, low mids {lm:+.1}, presence {lp:+.1}, highs {lh:+.1} dB against the mids, \
             sides' top {ls:+.1} dB; given bass {bass:+.1}, low mids {mud:+.1}, presence {presence:+.1}, \
             highs {highs:+.1}, sides' top {sides:+.1}, level {:+.1} dB",
            self.level_db
        )
    }
}

/// Where the measurements of a control block are summed (see [`Enhancer`]).
const BASS: usize = 0;
const MUD: usize = 1;
const PRESENCE: usize = 2;
const HIGHS: usize = 3;
const SIDES: usize = 4;
const MIDS: usize = 5;
const MID_TOP: usize = 6;
const IN: usize = 7;
const OUT: usize = 8;
const SOURCE: usize = 9;
const MADE: usize = 10;
const SUMS: usize = 11;
/// Samples between two looks at what was measured: gains move, filters are set anew.
const BLOCK: u32 = 64;
/// Where the top's end is looked for, Hz: a codec's cut lies between two of them (11, 13, 16 or 19 kHz).
const PROBES: [f64; 5] = [10_000.0, 12_000.0, 14_500.0, 17_500.0, 20_000.0];

/// Makes every song fuller and clearer by what it lacks, measured as it plays: a top made over where a stream cut it,
/// wide slow bands steered toward a preferred balance, the sides' top lifted, its loudness held. All of
/// it is minimum phase and sample by sample, so nothing is delayed.
pub struct Enhancer {
    rate: f64,
    /// Bass (a wide band round 60 Hz), low mids and presence (bands), highs (a high pass), left and right side by
    /// side: each is added by its `k`, so a gain moves sample by sample through fixed filters, never in a step.
    tone: Bank<8>,
    db: [f32; 4],
    k: [f32; 4],
    k_step: [f32; 4],
    /// Presence, highs, the sides' top (also lifted) and the middle's top.
    fast: Bank<4>,
    /// Bass, low mids and mids, a quarter of the samples (summed four by four).
    slow: Bank<3>,
    quarter: f32,
    /// Two cascades of narrow bands at the [`PROBES`], run in a song's first seconds only.
    probes: [Bank<5>; 2],
    probed: [f64; 5],
    /// The level going in and coming out, weighed as R128 weighs it.
    weigh: [Bank<2>; 2],
    /// The band under the cut (high and low pass), then the high pass its rectified overtones go through.
    made: [Biquad; 4],
    /// How much of the made top a song's added layer stands in for, 0 to 1.
    made_cover: f32,
    top_hz: f32,
    top_gain: f32,
    sums: [f32; SUMS],
    avg: [f32; SUMS],
    n: u32,
    /// Seconds of sound learnt from in this song.
    heard: f32,
    width: f32,
    makeup: f32,
    /// What `makeup` moves by each sample, so a block's change is a ramp, not a step.
    makeup_step: f32,
    mix: f32,
    mix_step: f32,
    report: Option<Heard>,
    reported: bool,
    /// Samples of exact silence in a row, as when a deck stops: the bass lift's tail is faded, then let go.
    still: u32,
    tail: f32,
    fade: f32,
}

impl Enhancer {
    /// The mids' neighbours and the sides' top of a full, well made song, in dB against the mids
    /// (bands of the same width, so pink noise reads 0 in each); what lacks past [`Self::SPARE`] dB is given.
    const REFERENCE: [f32; 5] = [8.0, 5.0, -3.5, -9.0, -8.0];
    const SPARE: f32 = 2.5;
    /// dB under its place past which a band counts as absent.
    const ABSENT: f32 = 20.0;
    /// dB given per dB lacking, and the most given, per band (the low mids are eased, not lifted).
    const BY: [f32; 5] = [0.6, 0.6, 0.6, 0.6, 0.5];
    const MOST: [f32; 5] = [6.0, -3.0, 3.0, 5.0, 3.0];
    /// The bass and highs every song is steered toward when balanced, dB: the owner's taste, turn these.
    pub const BASS_DB: f32 = 2.5;
    pub const TREBLE_DB: f32 = 2.0;
    /// The made top against the band under the cut, linear: a spectrum falling on as it fell.
    const TOP: f32 = 0.45;
    /// Seconds a song is learnt from quickly, then the seconds its measurements average over.
    const LEARN: f32 = 1.5;
    const SLOW: f32 = 6.0;
    /// When the one line about a song is ready, seconds of sound in.
    const REPORT: f32 = 5.0;

    pub fn new(sample_rate: f64) -> Self {
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = sample_rate / 4.0;
        let probe = Bank::new(PROBES.map(|f| bandpass(sample_rate, f, 6.0)));
        Self {
            rate: sample_rate,
            tone: Bank::new({
                let bands = [
                    bandpass(sample_rate, 60.0, 0.5),
                    bandpass(sample_rate, 300.0, 0.8),
                    bandpass(sample_rate, 3_200.0, 0.8),
                    Biquad::highpass(sample_rate, 8_000.0, q),
                ];
                std::array::from_fn(|i| bands[i / 2])
            }),
            db: [0.0; 4],
            k: [0.0; 4],
            k_step: [0.0; 4],
            fast: Bank::new([
                bandpass(sample_rate, 3_200.0, q),
                bandpass(sample_rate, 10_000.0, q),
                Biquad::highpass(sample_rate, 3_000.0, q),
                Biquad::highpass(sample_rate, 3_000.0, q),
            ]),
            slow: Bank::new([bandpass(quarter, 70.0, q), bandpass(quarter, 300.0, q), bandpass(quarter, 1_000.0, q)]),
            quarter: 0.0,
            probes: [probe, probe],
            probed: [0.0; 5],
            weigh: [Bank::new([ears(sample_rate); 2]), Bank::new([Biquad::highpass(sample_rate, 38.0, 0.5); 2])],
            made: [Biquad::FLAT; 4],
            made_cover: 0.0,
            top_hz: 0.0,
            top_gain: 0.0,
            sums: [0.0; SUMS],
            avg: [0.0; SUMS],
            n: 0,
            heard: 0.0,
            width: 0.0,
            makeup: 1.0,
            makeup_step: 0.0,
            mix: 1.0,
            mix_step: (1.0 / (0.03 * sample_rate)) as f32,
            report: None,
            reported: false,
            still: 0,
            tail: 1.0,
            fade: (-1.0 / (0.002 * sample_rate)).exp() as f32,
        }
    }

    /// Starts learning a new song from nothing; what is given now moves on from where it is, without a step.
    pub fn reset(&mut self) {
        self.sums = [0.0; SUMS];
        self.avg = [0.0; SUMS];
        self.probed = [0.0; 5];
        self.probes.iter_mut().for_each(Bank::clear);
        self.heard = 0.0;
        self.report = None;
        self.reported = false;
    }

    /// Fades the made top out by `layer`, how far a song's added layer plays in its place, so the two never stack.
    #[inline]
    pub fn cover_made(&mut self, layer: f32) {
        self.made_cover = layer.clamp(0.0, 1.0);
    }

    /// The one line about the song, once, a few seconds in.
    pub fn take_report(&mut self) -> Option<Heard> {
        self.report.take()
    }

    fn clear_states(&mut self) {
        for f in &mut self.made {
            f.z1 = [0.0; 2];
            f.z2 = [0.0; 2];
        }
        self.fast.clear();
        self.tone.clear();
        self.slow.clear();
        self.weigh.iter_mut().for_each(Bank::clear);
        self.probes.iter_mut().for_each(Bank::clear);
    }

    #[inline]
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.process_as(x, AIR.load(std::sync::atomic::Ordering::Relaxed))
    }

    #[inline]
    fn process_as(&mut self, x: [f32; 2], on: bool) -> [f32; 2] {
        if !on && self.mix <= 0.0 {
            return x;
        }
        if on && self.mix <= 0.0 {
            // Back on: what the filters held is from long ago.
            self.clear_states();
        }
        self.mix = (self.mix + if on { self.mix_step } else { -self.mix_step }).clamp(0.0, 1.0);
        let m = 0.5 * (x[0] + x[1]);
        let side = 0.5 * (x[0] - x[1]);
        let mut y = x;
        let [presence, highs, side_top, mid_top] = self.fast.process([m, m, side, m]);
        let s = &mut self.sums;
        s[PRESENCE] += presence * presence;
        s[HIGHS] += highs * highs;
        s[SIDES] += side_top * side_top;
        s[MID_TOP] += mid_top * mid_top;
        self.quarter += m;
        if self.n % 4 == 3 {
            let q = self.quarter * 0.25;
            self.quarter = 0.0;
            let [bass, mud, mids] = self.slow.process([q; 3]);
            s[BASS] += bass * bass;
            s[MUD] += mud * mud;
            s[MIDS] += mids * mids;
        }
        if self.heard < 3.0 && self.rate >= 44_000.0 {
            let p = self.probes[0].process([m; 5]);
            let p = self.probes[1].process(p);
            for (sum, v) in self.probed.iter_mut().zip(p) {
                *sum += f64::from(v * v);
            }
        }

        let bands = self.tone.process([y[0], y[1], y[0], y[1], y[0], y[1], y[0], y[1]]);
        let mut toned = y;
        for b in 0..4 {
            self.k[b] += self.k_step[b];
            toned[0] += bands[2 * b] * self.k[b];
            toned[1] += bands[2 * b + 1] * self.k[b];
        }
        y = toned;
        if self.top_hz > 0.0 {
            let b = self.made[0].process(x);
            let b = self.made[1].process(b);
            s[SOURCE] += b[0] * b[0];
            let t = self.made[2].process([b[0].abs(), b[1].abs()]);
            let t = self.made[3].process(t);
            s[MADE] += t[0] * t[0];
            let g = self.top_gain * (1.0 - self.made_cover);
            y = [y[0] + t[0] * g, y[1] + t[1] * g];
        }
        let lift = self.width * side_top;
        y = [y[0] + lift, y[1] - lift];
        let w = self.weigh[0].process([m, 0.5 * (y[0] + y[1])]);
        let [heard_in, heard_out] = self.weigh[1].process(w);
        let s = &mut self.sums;
        s[IN] += heard_in * heard_in;
        s[OUT] += heard_out * heard_out;
        self.makeup += self.makeup_step;
        if x == [0.0; 2] {
            self.still += 1;
            if self.still > 48 {
                self.tail *= self.fade;
            }
            if self.still == 480 {
                self.clear_states();
            }
            y = [y[0] * self.tail, y[1] * self.tail];
        } else {
            self.still = 0;
            self.tail = 1.0;
        }
        let out = [x[0] + (y[0] * self.makeup - x[0]) * self.mix, x[1] + (y[1] * self.makeup - x[1]) * self.mix];
        self.n += 1;
        if self.n == BLOCK {
            self.n = 0;
            self.learn();
        }
        out
    }

    /// Takes in a block's measurements and moves every gain a step toward what the song lacks.
    fn learn(&mut self) {
        let sums = std::mem::replace(&mut self.sums, [0.0; SUMS]);
        let block = BLOCK as f32;
        // In a silence nothing is learnt.
        if sums[IN] < 1e-9 * block {
            self.makeup_step = 0.0;
            self.k_step = [0.0; 4];
            return;
        }
        let seconds = block / self.rate as f32;
        let first = self.heard < Self::LEARN;
        // The first block heard seeds the averages: from zero they read a song's start as lacking every band.
        let seed = self.heard == 0.0;
        self.heard += seconds;
        let k = if seed { 1.0 } else { 1.0 - (-seconds / if first { 0.4 } else { Self::SLOW }).exp() };
        for (avg, sum) in self.avg.iter_mut().zip(sums) {
            *avg += (sum / block - *avg) * k;
        }
        let db = |a: f32, b: f32| 10.0 * ((a + 1e-12) / (b + 1e-12)).log10();
        let v = self.avg;
        // The quarter-rate bands are summed a quarter as often.
        let mids = v[MIDS] * 4.0;
        let sides = db(v[SIDES], v[MID_TOP]);
        let levels =
            [db(v[BASS] * 4.0, mids), db(v[MUD] * 4.0, mids), db(v[PRESENCE], mids), db(v[HIGHS], mids), sides];
        let mut want = [0.0f32; 5];
        for b in 0..5 {
            let lack = if b == 1 { levels[b] - Self::REFERENCE[b] } else { Self::REFERENCE[b] - levels[b] };
            let most = Self::MOST[b];
            let spare = Self::SPARE;
            let prefer = match b {
                0 => Self::BASS_DB,
                3 => Self::TREBLE_DB,
                _ => 0.0,
            };
            // Past the spare either way: lacking adds, too much takes back the preferred lift (never below none).
            let past = (lack.abs() - spare).max(0.0) * lack.signum() * Self::BY[b] * most.signum();
            want[b] = (prefer + if prefer > 0.0 && past < 0.0 { past * 2.5 } else { past })
                .clamp(most.min(0.0), most.max(0.0));
            // A band far under its place holds no music, only noise or nothing: lifting it adds hiss and edges.
            if lack > Self::ABSENT {
                want[b] = 0.0;
            }
        }
        // A mono song has no sides to lift.
        if sides < -40.0 {
            want[4] = 0.0;
        }
        let step = seconds * if first { 6.0 } else { 0.5 };
        for b in 0..4 {
            self.db[b] += (want[b] - self.db[b]).clamp(-step, step);
            let k = 10f32.powf(self.db[b] / 20.0) - 1.0;
            self.k_step[b] = (k - self.k[b]) / block;
        }
        let width_db = 20.0 * (1.0 + self.width).log10();
        self.width = 10f32.powf((width_db + (want[4] - width_db).clamp(-step, step)) / 20.0) - 1.0;
        if self.heard >= 1.0 && self.heard - seconds < 3.0 {
            self.find_top();
        }
        if self.top_hz > 0.0 && v[MADE] > 0.0 {
            let want = (Self::TOP * (v[SOURCE] / v[MADE]).sqrt()).min(4.0);
            self.top_gain += (want - self.top_gain) * if first { 0.1 } else { 0.01 };
        }
        // As loud as it came: the level heard in over the level going out, both weighed as ears weigh them.
        let makeup = (v[IN] / (v[OUT] + 1e-12)).sqrt().clamp(0.6, 1.1);
        self.makeup_step = (makeup - self.makeup) * if first { 0.1 } else { 0.01 } / block;
        if !self.reported && self.heard >= Self::REPORT {
            self.reported = true;
            self.report = Some(Heard {
                top_hz: self.top_hz,
                levels,
                given: [self.db[0], self.db[1], self.db[2], self.db[3], width_db],
                top_db: (self.top_hz > 0.0 && v[MADE] > 0.0)
                    .then(|| 20.0 * (self.top_gain * (v[MADE] / (v[SOURCE] + 1e-12)).sqrt()).log10()),
                level_db: 20.0 * self.makeup.log10(),
            });
        }
    }

    /// Finds where the song's top ends from the probes, and sets the made top above it.
    fn find_top(&mut self) {
        let level = self.probed.map(|p| 10.0 * (p + 1e-20).log10());
        let mids = 10.0 * (f64::from(self.avg[MIDS]) * 4.0 + 1e-20).log10();
        let mut top = 0.0;
        for i in 1..PROBES.len() {
            // A drop far steeper than music falls, under a band that has something.
            if level[i] < level[i - 1] - 12.0
                && level[i - 1] - 10.0 * (self.heard as f64 * self.rate).log10() > mids - 70.0
            {
                top = (PROBES[i - 1] * PROBES[i]).sqrt();
                break;
            }
        }
        let top = top as f32;
        if top == self.top_hz {
            return;
        }
        let sr = self.rate;
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let cut = f64::from(top);
        self.top_hz = if cut > 0.0 && cut < sr * 0.42 { top } else { 0.0 };
        if self.top_hz > 0.0 {
            self.made = [
                Biquad::highpass(sr, cut * 0.6, q),
                Biquad::lowpass(sr, cut * 0.9, q),
                Biquad::highpass(sr, cut, q),
                Biquad::highpass(sr, cut, q),
            ];
            self.top_gain = 0.0;
            self.avg[SOURCE] = 0.0;
            self.avg[MADE] = 0.0;
        }
    }
}

/// The channel of PlayDifferently's Model 1 mixer, in place of a three-band EQ (see notes/model1-sculpt.md in the project
/// files): "contour" high- and low-pass filters that only cut, with no resonance, and a wide swept bell between them. The
/// filters are 4th-order Linkwitz-Riley, steep enough that both fully closed leave almost nothing, as on the Model 1.
pub struct Sculpt {
    sample_rate: f64,
    knobs: [f64; 4],
    hp: Lr4,
    lp: Lr4,
    bell: Biquad,
    hp_on: bool,
    lp_on: bool,
    bell_on: bool,
}

/// The sculpt frequency at `knob` (0..1): exponential between the Model 1's
/// markings.
pub fn sculpt_freq(knob: f64) -> f64 {
    const MARKS: [(f64, f64); 5] =
        [(0.0, 70.0), (1.0 / 6.0, 100.0), (0.5, 500.0), (5.0 / 6.0, 2_500.0), (1.0, 7_000.0)];
    let k = knob.clamp(0.0, 1.0);
    let i = MARKS.iter().rposition(|m| m.0 <= k).unwrap_or(0).min(3);
    let ((k0, f0), (k1, f1)) = (MARKS[i], MARKS[i + 1]);
    f0 * (f1 / f0).powf((k - k0) / (k1 - k0))
}

impl Sculpt {
    pub fn new(sample_rate: f64) -> Self {
        let mut s = Self {
            sample_rate,
            knobs: [f64::NAN; 4],
            hp: Lr4::default(),
            lp: Lr4::default(),
            bell: Biquad::default(),
            hp_on: false,
            lp_on: false,
            bell_on: false,
        };
        s.set(0.0, 0.5, 0.5, 1.0);
        s
    }

    /// The knobs, all 0..1, calibrated to the Model 1's panel markings: `hpf` (0 flat, up to 1 kHz), the sculpt
    /// band's `freq` (70 Hz, 100 Hz at a sixth, 500 Hz at the centre, 2.5 kHz at five sixths, 7 kHz) and `gain`
    /// (−20 dB to +8 dB, evenly spaced each side of 0 at the centre), and `lpf` (1 flat, down to 500 Hz).
    pub fn set(&mut self, hpf: f64, freq: f64, gain: f64, lpf: f64) {
        let knobs = [hpf, freq, gain, lpf];
        if knobs == self.knobs {
            return;
        }
        self.knobs = knobs;
        let sr = self.sample_rate;
        self.hp_on = hpf > 0.005;
        if self.hp_on {
            self.hp.set_highpass(sr, 20.0 * 50f64.powf(hpf));
        }
        self.lp_on = lpf < 0.995;
        if self.lp_on {
            self.lp.set_lowpass(sr, 500.0 * 40f64.powf(lpf));
        }
        let db = if gain < 0.5 { -20.0 * (1.0 - gain * 2.0) } else { 8.0 * (gain * 2.0 - 1.0) };
        self.bell_on = db.abs() > 0.05;
        if self.bell_on {
            // A wide bell (Q 0.5, as DJ TechTools' Model 1 recipe uses).
            self.bell.set_peaking(sr, sculpt_freq(freq), 0.5, db);
        }
    }

    #[inline]
    pub fn process(&mut self, mut x: [f32; 2]) -> [f32; 2] {
        if self.hp_on {
            x = self.hp.process(x);
        }
        if self.bell_on {
            x = self.bell.process(x);
        }
        if self.lp_on {
            x = self.lp.process(x);
        }
        x
    }
}

/// Triangular dither for a conversion to 16 bits: the sum of two uniform draws, a step of the output wide in all,
/// added before rounding so fades and quiet tails turn into a little steady hiss instead of a distortion that
/// follows the music.
pub struct Dither(u32);

impl Dither {
    pub fn new() -> Self {
        Self(0x9E37_79B9)
    }

    /// The next offset, in steps of the output: -1 to 1, peaking at 0.
    #[inline]
    pub fn offset(&mut self) -> f32 {
        let mut draw = || {
            // xorshift32.
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            (self.0 >> 8) as f32 / (1 << 24) as f32
        };
        draw() - draw()
    }
}

impl Default for Dither {
    fn default() -> Self {
        Self::new()
    }
}

/// Where [`soft_clip`] starts to bend: -1.5 dBFS.
pub const SOFT_CLIP_KNEE: f32 = 0.841;
/// What [`soft_clip`] never reaches: -0.1 dBFS.
pub const SOFT_CLIP_CEILING: f32 = 0.9886;

/// A zero-latency safety clipper for outputs without the master's limiter (headphones, booth, the deck outputs to
/// an external mixer): untouched up to [`SOFT_CLIP_KNEE`], then bent smoothly towards [`SOFT_CLIP_CEILING`] instead
/// of squaring off at full scale. The bend starts with a slope of one, so there is no kink where it begins.
#[inline]
pub fn soft_clip(v: f32) -> f32 {
    let a = v.abs();
    if a <= SOFT_CLIP_KNEE {
        return v;
    }
    let room = SOFT_CLIP_CEILING - SOFT_CLIP_KNEE;
    let bent = SOFT_CLIP_KNEE + room * (1.0 - (-(a - SOFT_CLIP_KNEE) / room).exp());
    // NaN stays out of the outputs.
    if bent.is_nan() {
        return 0.0;
    }
    bent.copysign(v)
}

/// A look-ahead true-peak limiter for the master mix, with both channels linked. The audio is delayed by the look-ahead, so the gain can come
/// down before a peak arrives: every sample, and the wave between samples as a DAC or an MP3 encoder rebuilds it, leaves at or below the
/// ceiling, with no clipping and no waveshaping distortion. The gain dips smoothly over the look-ahead and recovers over [`Limiter::RELEASE`].
pub struct Limiter {
    ceiling: f32,
    /// Finds the peaks between samples, a few frames late; the audio is
    /// delayed by as much more.
    true_peak: crate::loudness::TruePeak,
    /// The gain each of the last `look` samples needs, for the minimum.
    needed: Vec<f32>,
    /// The released gain of the last `look` samples, averaged for the output.
    released: Vec<f32>,
    sum: f64,
    /// The input, `look - 1` samples back.
    delay: Vec<[f32; 2]>,
    at: usize,
    delay_at: usize,
    gain: f32,
    release: f32,
    /// How many of `needed` ask for less than full gain.
    asking: usize,
    /// See [`crate::loudness::TruePeak::reach`], with a hair over for rounding.
    reach: f32,
    /// Frames until no sample a true peak is found from could reach the ceiling.
    loud: usize,
    /// Frames the gain still holds before recovering, and how many a peak sets.
    hold: usize,
    hold_frames: usize,
}

impl Limiter {
    /// How far ahead the limiter looks, in seconds.
    pub const LOOK_AHEAD: f64 = 0.0015;
    /// Time constant for the gain to recover after a peak, in seconds.
    pub const RELEASE: f64 = 0.08;
    /// How long the gain holds after a peak before recovering: past half a 25 Hz wave, so a bass note gets one
    /// steady gain rather than a dip on every crest (heard as distortion).
    pub const HOLD: f64 = 0.02;
    /// Headroom kept under the ceiling for true peaks: about 0.1 dB.
    const MARGIN: f32 = 0.988;

    pub fn new(sample_rate: f64, ceiling: f32) -> Self {
        let look = ((Self::LOOK_AHEAD * sample_rate).round() as usize).max(2);
        let true_peak = crate::loudness::TruePeak::new();
        Self {
            ceiling,
            asking: 0,
            reach: true_peak.reach() * 1.001,
            loud: 0,
            hold: 0,
            hold_frames: (Self::HOLD * sample_rate) as usize,
            true_peak,
            needed: vec![1.0; look],
            released: vec![1.0; look],
            sum: look as f64,
            delay: vec![[0.0; 2]; look - 1 + crate::loudness::TruePeak::LATENCY],
            at: 0,
            delay_at: 0,
            gain: 1.0,
            release: (1.0 - (-1.0 / (Self::RELEASE * sample_rate)).exp()) as f32,
        }
    }

    /// Frames between a sample going in and coming out.
    pub fn latency(&self) -> usize {
        self.delay.len()
    }

    /// Changes the ceiling (a linear level); takes effect as peaks arrive.
    pub fn set_ceiling(&mut self, ceiling: f32) {
        self.ceiling = ceiling;
        // What was quiet under the old ceiling may not be under this one.
        self.loud = crate::loudness::TruePeak::SPAN;
    }

    pub fn ceiling(&self) -> f32 {
        self.ceiling
    }

    /// The gain applied to the sample leaving now, 1 when nothing is limited.
    pub fn gain(&self) -> f32 {
        (self.sum / self.released.len() as f64) as f32
    }

    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        // A little under the ceiling: the gain moving over a peak can lift
        // the wave between samples by a hair.
        let quiet = self.ceiling * Self::MARGIN;
        if x[0].abs().max(x[1].abs()) * self.reach >= quiet {
            self.loud = crate::loudness::TruePeak::SPAN;
        }
        // Samples that quiet cannot peak over the ceiling between them: the peak is not worked out.
        let need = if self.loud == 0 {
            self.true_peak.keep(x);
            1.0
        } else {
            self.loud -= 1;
            let peak = self.true_peak.push(x) / Self::MARGIN;
            if peak > self.ceiling { self.ceiling / peak } else { 1.0 }
        };
        self.asking = self.asking + usize::from(need < 1.0) - usize::from(self.needed[self.at] < 1.0);
        self.needed[self.at] = need;
        let held = if self.asking == 0 { 1.0 } else { self.needed.iter().copied().fold(1.0f32, f32::min) };
        // Down at once, back up slowly.
        self.gain = if held <= self.gain && held < 1.0 {
            self.hold = self.hold_frames;
            held
        } else if self.hold > 0 {
            self.hold -= 1;
            self.gain
        } else {
            self.gain + (held - self.gain) * self.release
        };
        self.sum += (self.gain - self.released[self.at]) as f64;
        self.released[self.at] = self.gain;
        self.at = (self.at + 1) % self.needed.len();
        if self.at == 0 {
            // Keep the running sum from drifting.
            self.sum = self.released.iter().map(|&g| g as f64).sum();
        }
        let out = std::mem::replace(&mut self.delay[self.delay_at], x);
        self.delay_at = (self.delay_at + 1) % self.delay.len();
        let g = self.gain();
        // The average can sit a rounding error above the gain needed.
        out.map(|v| (v * g).clamp(-self.ceiling, self.ceiling))
    }
}

#[cfg(test)]
mod tests {
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_limiter_holds_a_steady_gain_without_clicks_or_pumping() {
        let (sr, ceiling) = (48_000.0, 0.891_250_9f32);
        for (amp, hz) in [(1.6f32, 440.0f32), (4.0, 440.0), (2.0, 50.0), (1.2, 5_000.0)] {
            let s = |i: usize| amp * (std::f64::consts::TAU * f64::from(hz) * i as f64 / sr).sin() as f32;
            let mut l = super::Limiter::new(sr, ceiling);
            let mut tp = crate::loudness::TruePeak::new();
            let mut gains = Vec::new();
            let mut peak = 0.0f32;
            let out: Vec<f32> = (0..48_000)
                .map(|i| {
                    let o = l.process([s(i); 2]);
                    gains.push(l.gain());
                    let p = tp.push(o);
                    if i > 4_800 {
                        peak = peak.max(p);
                    }
                    o[0]
                })
                .collect();
            assert!(peak <= ceiling * 1.002 && peak > ceiling * 0.95, "{amp} {hz}: {peak}");
            // Once on a sustained tone, the gain stays put (no pumping), so the wave comes out a clean sine (no clicks).
            let held = &gains[24_000..];
            let (lo, hi) = held.iter().fold((f32::MAX, 0.0f32), |m, &g| (m.0.min(g), m.1.max(g)));
            assert!(20.0 * (hi / lo).log10() < 0.05, "{amp} {hz}: gain {lo}..{hi}");
            let bend = out[24_000..].windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs()).fold(0.0f32, f32::max);
            assert!(bend < ceiling * (std::f32::consts::TAU * hz / sr as f32).powi(2) * 1.05, "{amp} {hz}: {bend}");
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn dither_is_triangular_a_step_wide_and_lets_a_level_under_a_step_through() {
        let mut d = super::Dither::new();
        let n = 1_000_000;
        let draws: Vec<f64> = (0..n).map(|_| f64::from(d.offset())).collect();
        let mean = draws.iter().sum::<f64>() / n as f64;
        let var = draws.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64;
        assert!(mean.abs() < 2e-3, "mean {mean}");
        // Two uniform draws a step wide: a variance of a sixth of a step squared.
        assert!((var - 1.0 / 6.0).abs() < 2e-3, "variance {var}");
        assert!(draws.iter().all(|v| v.abs() < 1.0));
        let near = draws.iter().filter(|v| v.abs() < 0.5).count() as f64 / n as f64;
        assert!((near - 0.75).abs() < 5e-3, "a triangle holds three quarters within half a step, this {near}");
        // A quarter of a step rounds to nothing undithered and averages back to a quarter dithered.
        let held = draws.iter().map(|v| (0.25 + v).round()).sum::<f64>() / n as f64;
        assert!((held - 0.25).abs() < 5e-3, "{held}");
        let lag = draws.windows(2).map(|w| w[0] * w[1]).sum::<f64>() / n as f64 / var;
        assert!(lag.abs() < 5e-3, "successive draws correlate by {lag}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_isolator_splits_to_the_bit_as_seven_plain_biquads_would() {
        use super::{Biquad, EQ_HIGH_HZ, EQ_LOW_HZ, Isolator, Lr4};
        let sr = 44_100.0;
        let all = |hz| Biquad::allpass(sr, hz, std::f64::consts::FRAC_1_SQRT_2);
        let mut eq = Isolator::new(sr);
        let (mut low, mut mid) = (Lr4::lowpass(sr, EQ_LOW_HZ), Lr4::lowpass(sr, EQ_HIGH_HZ));
        let (mut low_all, mut high_all, mut low_ap) = (all(EQ_LOW_HZ), all(EQ_HIGH_HZ), all(EQ_HIGH_HZ));
        let mut seed = 11u32;
        for _ in 0..44_100 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = (seed >> 8) as f32 / (1 << 23) as f32 - 1.0;
            let x = [v, v * -0.37 + 0.01];
            let below = low.process(x);
            let whole = low_all.process(x);
            let rest = [whole[0] - below[0], whole[1] - below[1]];
            let middle = mid.process(rest);
            let whole = high_all.process(rest);
            let plain = [low_ap.process(below), middle, [whole[0] - middle[0], whole[1] - middle[1]]];
            assert_eq!(eq.split(x).map(|band| band.map(f32::to_bits)), plain.map(|band| band.map(f32::to_bits)));
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_isolator_splits_as_two_plain_crossovers_would() {
        let sr = 48_000.0;
        let mut eq = Isolator::new(sr);
        let (mut low, mut rest) = (Lr4::lowpass(sr, EQ_LOW_HZ), Lr4::highpass(sr, EQ_LOW_HZ));
        let (mut mid, mut high) = (Lr4::lowpass(sr, EQ_HIGH_HZ), Lr4::highpass(sr, EQ_HIGH_HZ));
        let (mut ap_lo, mut ap_hi) = (Lr4::lowpass(sr, EQ_HIGH_HZ), Lr4::highpass(sr, EQ_HIGH_HZ));
        let mut seed = 7u32;
        for _ in 0..48_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = (seed >> 8) as f32 / (1 << 23) as f32 - 1.0;
            let x = [v, v * 0.25];
            let lo = low.process(x);
            let (a, b) = (ap_lo.process(lo), ap_hi.process(lo));
            let r = rest.process(x);
            let want = [[a[0] + b[0], a[1] + b[1]], mid.process(r), high.process(r)];
            let got = eq.split(x);
            for (w, g) in want.iter().zip(got) {
                for c in 0..2 {
                    assert!((w[c] - g[c]).abs() < 2e-4, "{want:?} {got:?}");
                }
            }
        }
    }

    #[test]
    fn one_allpass_turns_the_phase_as_a_crossovers_two_halves_summed() {
        let sr = 48_000.0;
        let (mut lp, mut hp) = (Lr4::lowpass(sr, EQ_HIGH_HZ), Lr4::highpass(sr, EQ_HIGH_HZ));
        let mut ap = Biquad::allpass(sr, EQ_HIGH_HZ, std::f64::consts::FRAC_1_SQRT_2);
        let mut seed = 1u32;
        for _ in 0..48_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = (seed >> 8) as f32 / (1 << 23) as f32 - 1.0;
            let x = [v, -v * 0.5];
            let (a, b) = (lp.process(x), hp.process(x));
            let y = ap.process(x);
            for c in 0..2 {
                assert!((a[c] + b[c] - y[c]).abs() < 1e-4, "{} {}", a[c] + b[c], y[c]);
            }
        }
    }

    use super::*;

    /// The limiter as it is without its short cuts: every peak worked out, every held gain searched for.
    fn plain_limit(sr: f64, ceilings: &[(usize, f32)], input: &[[f32; 2]]) -> Vec<[f32; 2]> {
        let mut l = Limiter::new(sr, ceilings[0].1);
        input
            .iter()
            .enumerate()
            .map(|(i, &x)| {
                if let Some(c) = ceilings.iter().find(|c| c.0 == i) {
                    l.ceiling = c.1;
                }
                let peak = l.true_peak.push(x) / Limiter::MARGIN;
                l.needed[l.at] = if peak > l.ceiling { l.ceiling / peak } else { 1.0 };
                let held = l.needed.iter().copied().fold(1.0f32, f32::min);
                l.gain = if held <= l.gain && held < 1.0 {
                    l.hold = l.hold_frames;
                    held
                } else if l.hold > 0 {
                    l.hold -= 1;
                    l.gain
                } else {
                    l.gain + (held - l.gain) * l.release
                };
                l.sum += (l.gain - l.released[l.at]) as f64;
                l.released[l.at] = l.gain;
                l.at = (l.at + 1) % l.needed.len();
                if l.at == 0 {
                    l.sum = l.released.iter().map(|&g| g as f64).sum();
                }
                let out = std::mem::replace(&mut l.delay[l.delay_at], x);
                l.delay_at = (l.delay_at + 1) % l.delay.len();
                let g = l.gain();
                out.map(|v| (v * g).clamp(-l.ceiling, l.ceiling))
            })
            .collect()
    }

    /// Quiet, loud, silent and mixed sound, and a ceiling that moves, come out bit for bit as without the short cuts.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn limiter_short_cuts_change_no_sample() {
        let mut seed = 0x2545_f491u32;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        let input: Vec<[f32; 2]> = (0..60_000)
            .map(|i| {
                let level = match i / 5_000 {
                    0 | 6 => 0.05,
                    1 | 7 => 1.6,
                    2 => 0.0,
                    3 | 9 => 0.55,
                    4 => f32::NAN,
                    5 => 0.9,
                    _ => {
                        if i % 700 < 3 {
                            2.5
                        } else {
                            0.3
                        }
                    }
                };
                if level.is_nan() {
                    [if i % 900 == 0 { 3.0 } else { 0.0 }, rnd() * 0.5]
                } else {
                    [rnd() * level, rnd() * level]
                }
            })
            .collect();
        let ceilings = [(0, 0.89f32), (17_000, 0.5), (26_000, 0.25), (41_000, 0.97), (55_500, 0.6)];
        let mut l = Limiter::new(48_000.0, ceilings[0].1);
        let plain = plain_limit(48_000.0, &ceilings, &input);
        for (i, (&x, want)) in input.iter().zip(plain).enumerate() {
            if let Some(c) = ceilings.iter().find(|c| c.0 == i) {
                l.set_ceiling(c.1);
            }
            let got = l.process(x);
            assert_eq!(got.map(f32::to_bits), want.map(f32::to_bits), "frame {i}");
        }
    }

    #[cfg_attr(miri, ignore = "matches the library's floats to the bit, which Miri varies on purpose")]
    #[test]
    fn soft_clip_leaves_quiet_audio_alone_and_bends_peaks_under_the_ceiling() {
        for v in [0.0, 0.1, -0.5, 0.84, -0.84] {
            assert_eq!(soft_clip(v), v);
        }
        let mut last = 0.0;
        for i in 0..4000 {
            let v = i as f32 * 0.001;
            let y = soft_clip(v);
            assert!(y <= SOFT_CLIP_CEILING, "{v} -> {y}");
            assert!(y >= last, "rises steadily at {v}");
            assert_eq!(soft_clip(-v), -y);
            last = y;
        }
        // No kink at the knee: just over it, it still moves one for one.
        let (a, b) = (SOFT_CLIP_KNEE + 1e-4, SOFT_CLIP_KNEE + 2e-4);
        assert!(((soft_clip(b) - soft_clip(a)) / 1e-4 - 1.0).abs() < 0.01);
        assert!(soft_clip(100.0) > 0.98);
        assert_eq!(soft_clip(f32::NAN), 0.0);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn limiter_holds_peaks_under_the_ceiling_and_leaves_quiet_audio_alone() {
        const SR: f64 = 48_000.0;
        let ceiling = 0.944;
        let mut lim = Limiter::new(SR, ceiling);
        let look = lim.latency() + 1;
        let tone = |i: usize, amp: f32| {
            let v = amp * (2.0 * PI * 220.0 * i as f64 / SR).sin() as f32;
            [v, -v]
        };
        // Quiet audio passes unchanged, only delayed.
        let quiet: Vec<[f32; 2]> = (0..4800).map(|i| tone(i, 0.5)).collect();
        let out: Vec<[f32; 2]> = quiet.iter().map(|&x| lim.process(x)).collect();
        for i in look..out.len() {
            assert!((out[i][0] - quiet[i + 1 - look][0]).abs() < 1e-6);
        }
        // A burst at +6 dB over full scale comes out at the ceiling at most.
        let mut max = 0.0f32;
        for i in 0..9600 {
            let y = lim.process(tone(i, 2.0));
            max = max.max(y[0].abs()).max(y[1].abs());
        }
        assert!(max <= ceiling + 1e-6 && max > ceiling * 0.95, "{max}");
        // And the gain recovers once the burst is over.
        for i in 0..48_000 {
            lim.process(tone(i, 0.5));
        }
        assert!(lim.gain() > 0.99, "{}", lim.gain());
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn limiter_holds_true_peaks_under_the_ceiling() {
        // A loud tone at a quarter of the sample rate, 45 degrees off its
        // crests: its samples sit 3 dB under its true peak.
        const SR: f64 = 48_000.0;
        let ceiling = 10f32.powf(-1.0 / 20.0);
        let mut lim = Limiter::new(SR, ceiling);
        let mut meter = crate::loudness::TruePeak::new();
        let mut max = 0.0f32;
        for i in 0..48_000 {
            let v = 1.2 * (2.0 * PI * 12_000.0 * i as f64 / SR + PI / 4.0).sin() as f32;
            let y = lim.process([v, v]);
            if i > 4800 {
                max = max.max(meter.push(y));
            }
        }
        assert!(max <= ceiling * 1.002, "true peak {max} over {ceiling}");
        assert!(max > ceiling * 0.9, "{max}");
    }

    /// RMS of a sine at `freq` after the sculpt, skipping the first 0.1 s.
    fn sculpted(freq: f32, knobs: [f64; 4]) -> f32 {
        let sr = 44_100.0;
        let mut s = Sculpt::new(sr as f64);
        s.set(knobs[0], knobs[1], knobs[2], knobs[3]);
        let mut energy = 0.0f32;
        for i in 0..44_100 {
            let x = (i as f32 / sr * freq * std::f32::consts::TAU).sin();
            let y = s.process([x, x]);
            if i >= 4_410 {
                energy += y[0] * y[0];
            }
        }
        (energy / 39_690.0).sqrt()
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn sculpt_filters_and_band() {
        let flat = std::f32::consts::FRAC_1_SQRT_2;
        // Flat at rest.
        for f in [50.0, 1_000.0, 10_000.0] {
            assert!((sculpted(f, [0.0, 0.5, 0.5, 1.0]) - flat).abs() < 0.01);
        }
        // Half-way high-pass (about 141 Hz) takes out the sub, keeps the rest.
        assert!(sculpted(30.0, [0.5, 0.5, 0.5, 1.0]) < flat * 0.05);
        assert!((sculpted(2_000.0, [0.5, 0.5, 0.5, 1.0]) - flat).abs() < 0.05);
        // Half-way low-pass (about 3.2 kHz) the other way round.
        assert!(sculpted(15_000.0, [0.0, 0.5, 0.5, 0.5]) < flat * 0.05);
        assert!((sculpted(300.0, [0.0, 0.5, 0.5, 0.5]) - flat).abs() < 0.05);
        // Both closed leave almost nothing.
        assert!(sculpted(700.0, [1.0, 0.5, 0.5, 0.0]) < flat * 0.25);
        // The band at 500 Hz: a 20 dB cut, an 8 dB boost, and little effect
        // far away.
        let cut = sculpted(500.0, [0.0, 0.5, 0.0, 1.0]) / flat;
        assert!((cut - 0.1).abs() < 0.01, "{cut}");
        let boost = sculpted(500.0, [0.0, 0.5, 1.0, 1.0]) / flat;
        assert!((boost - 10f32.powf(8.0 / 20.0)).abs() < 0.05, "{boost}");
        assert!((sculpted(10_000.0, [0.0, 0.5, 0.0, 1.0]) - flat).abs() < 0.05);
        // The frequency knob's markings.
        for (k, f) in [(0.0, 70.0), (1.0 / 6.0, 100.0), (0.5, 500.0), (5.0 / 6.0, 2_500.0), (1.0, 7_000.0)] {
            assert!((sculpt_freq(k) - f).abs() < 1e-6, "{k}");
        }
    }

    /// RMS of a sine at `freq` after the EQ, skipping the first 0.1 s.
    fn rms_after(freq: f32, gains: [f32; 3]) -> f32 {
        let sr = 44_100.0;
        let mut eq = Isolator::new(sr as f64);
        let mut energy = 0.0f32;
        for i in 0..44_100 {
            let x = (i as f32 / sr * freq * std::f32::consts::TAU).sin();
            let y = eq.process([x, x], gains);
            if i >= 4_410 {
                energy += y[0] * y[0];
            }
        }
        (energy / 39_690.0).sqrt()
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn isolator_at_unity_is_flat() {
        for freq in [40.0, 150.0, 246.0, 600.0, 2484.0, 6000.0, 12000.0] {
            let db = 20.0 * (rms_after(freq, [1.0; 3]) / std::f32::consts::FRAC_1_SQRT_2).log10();
            assert!(db.abs() < 0.25, "{freq} Hz: {db} dB");
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn kills_remove_their_band() {
        assert!(rms_after(50.0, [0.0, 1.0, 1.0]) < 0.02);
        assert!(rms_after(800.0, [1.0, 0.0, 1.0]) < 0.08);
        assert!(rms_after(10_000.0, [1.0, 1.0, 0.0]) < 0.02);
    }

    /// Pink noise (Paul Kellet's filter) shaped by `shape`, stereo with sides `wide` of the middle.
    fn music(seconds: f64, seed: u32, wide: f32, mut shape: Vec<Biquad>) -> Vec<[f32; 2]> {
        let mut seed = seed;
        let mut b = [0.0f32; 7];
        let mut side = Biquad::highpass(48_000.0, 200.0, 0.7);
        let mut white = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
        };
        (0..(seconds * 48_000.0) as usize)
            .map(|_| {
                let w = white();
                b[0] = 0.99886 * b[0] + w * 0.055_517_9;
                b[1] = 0.99332 * b[1] + w * 0.075_075_9;
                b[2] = 0.96900 * b[2] + w * 0.153_852;
                b[3] = 0.86650 * b[3] + w * 0.310_485_6;
                b[4] = 0.55000 * b[4] + w * 0.532_952_2;
                b[5] = -0.7616 * b[5] - w * 0.016_898;
                let p = (b[..6].iter().sum::<f32>() + b[6] + w * 0.5362) * 0.03;
                b[6] = w * 0.115_926;
                let s = side.process([white() * 0.03 * wide, 0.0])[0];
                let mut x = [p + s, p - s];
                for f in &mut shape {
                    x = f.process(x);
                }
                x
            })
            .collect()
    }

    /// A song like most: pink noise falling under 4 kHz and weighted in the bass, as music's long spectrum is.
    fn balanced() -> Vec<Biquad> {
        let mut bass = Biquad::default();
        bass.set_low_shelf(48_000.0, 120.0, 0.7, 6.0);
        let mut top = Biquad::default();
        top.set_high_shelf(48_000.0, 5_000.0, 0.5, -12.0);
        vec![bass, top]
    }

    /// `x` through a fresh enhancer, and the dB it gave around each of [`BANDS`] over the last half, against 1 kHz.
    fn enhanced(x: &[[f32; 2]], freqs: &[f64]) -> (Vec<[f32; 2]>, Vec<f64>, Heard) {
        let mut e = Enhancer::new(48_000.0);
        let y: Vec<[f32; 2]> = x.iter().map(|f| e.process(*f)).collect();
        let half = x.len() / 2;
        let gains = freqs
            .iter()
            .map(|&f| {
                let power = |s: &[[f32; 2]]| {
                    let mut bp = [bandpass(48_000.0, f, 4.0), bandpass(48_000.0, f, 4.0)];
                    let mut sum = 0.0f64;
                    for (n, v) in s.iter().enumerate() {
                        let o = bp[0].process(*v);
                        let o = bp[1].process(o);
                        if n >= half {
                            sum += f64::from(o[0] * o[0] + o[1] * o[1]);
                        }
                    }
                    sum
                };
                10.0 * (power(&y) / power(x)).log10()
            })
            .collect::<Vec<f64>>();
        // Against 1 kHz: the level as a whole is held, so a lift shows as the rest dipping a little.
        let gains = gains.iter().map(|g| g - gains[3]).collect();
        let mut e = Enhancer::new(48_000.0);
        let heard = x.iter().find_map(|f| {
            e.process(*f);
            e.take_report()
        });
        (y, gains, heard.unwrap_or_default())
    }

    const BANDS: [f64; 8] = [50.0, 100.0, 300.0, 1_000.0, 3_200.0, 8_000.0, 12_000.0, 16_000.0];

    fn level(x: &[[f32; 2]]) -> (f32, f32) {
        let mut m = crate::loudness::LoudnessMeter::new(48_000.0);
        x.iter().for_each(|f| m.push(*f));
        let l = m.finish().expect("a level");
        (l.lufs, l.peak)
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_balanced_song_gets_the_gentle_curve_and_keeps_its_loudness() {
        let x = music(8.0, 3, 1.0, balanced());
        let (y, g, heard) = enhanced(&x, &BANDS);
        println!("{g:?} {heard}");
        assert!(g[0] > 1.5 && g[0] <= 6.0 && g[1] > 0.5, "the bass is given {g:?}");
        assert!(g[6] > 1.0 && g[7] <= 5.5, "the top is given {g:?}");
        assert!(g[2].abs() < 1.0 && g[4].abs() < 1.0, "the mids are moved {g:?}");
        let (before, after) = (level(&x), level(&y));
        assert!((before.0 - after.0).abs() < 0.5, "loudness {before:?} to {after:?}");
        assert!(after.1 < before.1 * 1.12, "peaks {before:?} to {after:?}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_heavy_or_bright_song_gets_little_more() {
        let mut heavy = balanced();
        heavy[0].set_low_shelf(48_000.0, 120.0, 0.7, 14.0);
        let (_, g, heard) = enhanced(&music(8.0, 4, 1.0, heavy), &BANDS);
        println!("{g:?} {heard}");
        assert!(g[0] < 1.0 && g[1] < 1.0, "a heavy bass is given {g:?}");
        let mut bright = balanced();
        bright[1].set_high_shelf(48_000.0, 5_000.0, 0.5, -3.0);
        let (_, g, heard) = enhanced(&music(8.0, 5, 1.0, bright), &BANDS);
        println!("{g:?} {heard}");
        assert!(g[6] < 1.0 && g[7] < 1.0 && g[4] < 0.5, "a bright top is given {g:?}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_thin_dull_cut_song_gets_clearly_more_within_bounds() {
        let mut thin = balanced();
        thin[0].set_low_shelf(48_000.0, 120.0, 0.7, -4.0);
        thin[1].set_high_shelf(48_000.0, 5_000.0, 0.5, -24.0);
        thin.push(Biquad::lowpass(48_000.0, 13_000.0, 0.7));
        thin.push(Biquad::lowpass(48_000.0, 13_000.0, 0.7));
        thin.push(Biquad::lowpass(48_000.0, 13_000.0, 0.7));
        thin.push(Biquad::lowpass(48_000.0, 13_000.0, 0.7));
        let x = music(8.0, 6, 0.2, thin);
        let (y, g, heard) = enhanced(&x, &BANDS);
        println!("{g:?} {heard}");
        assert!(heard.top_hz > 12_000.0 && heard.top_hz < 15_000.0, "{heard}");
        assert!(g[0] > 4.0 && g[0] < 6.5, "the bass is given {g:?}");
        assert!(g[6] > 3.0 && g[6] < 5.5, "the highs are given {g:?}");
        assert!(g[7] > 6.0, "no top is made over the cut: {g:?}");
        let (before, after) = (level(&x), level(&y));
        assert!((before.0 - after.0).abs() < 0.5, "loudness {before:?} to {after:?}");
        assert!(after.1 < before.1 * 1.2, "peaks {before:?} to {after:?}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_bass_lift_does_not_ring_after_a_kick() {
        let mut thin = balanced();
        thin[0].set_low_shelf(48_000.0, 120.0, 0.7, -4.0);
        let mut e = Enhancer::new(48_000.0);
        music(6.0, 9, 1.0, thin).iter().for_each(|f| _ = e.process(*f));
        assert!(e.db[0] > 5.0, "{:?}", e.db);
        // A kick: 60 Hz falling away over 80 ms, then silence; 40 ms on, what rings is far under the kick.
        let kick: Vec<f32> = (0..4_800)
            .map(|n| {
                let s = n as f32 / 48_000.0;
                (std::f32::consts::TAU * 60.0 * s).sin() * (-s / 0.03).exp() * 0.8
            })
            .collect();
        let out: Vec<f32> = kick.iter().chain(&[0.0; 9_600]).map(|v| e.process([*v, *v])[0]).collect();
        let peak = out[..4_800].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let tail = out[4_800 + 1_920..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(tail < peak * 0.01, "rings at {tail} after a kick of {peak}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_enhancer_leaves_the_mono_sum_and_a_whole_tops_alone() {
        // A wide but narrow-topped song: its sides' top is lifted, its middle is not.
        let x = music(6.0, 7, 0.1, balanced());
        let mut e = Enhancer::new(48_000.0);
        let mut diff = 0.0f64;
        let mut whole = 0.0f64;
        for (n, f) in x.iter().enumerate() {
            let y = e.process(*f);
            if n > x.len() / 2 {
                diff += f64::from((y[0] - y[1]) - (f[0] - f[1])).powi(2);
                whole += f64::from(f[0] - f[1]).powi(2);
            }
        }
        assert!(diff / whole > 0.05, "the sides are not lifted");
        assert!(e.top_hz == 0.0, "a whole top is cut at {}", e.top_hz);
        assert!(e.width > 0.0);
        // The sum is untouched by the width: the sides' lift adds to one side what it takes from the other.
        let mut e = Enhancer::new(48_000.0);
        e.width = 0.5;
        let a = e.process([0.3, -0.1]);
        let mut f = Enhancer::new(48_000.0);
        let b = f.process([0.3, -0.1]);
        assert!(((a[0] + a[1]) - (b[0] + b[1])).abs() < 1e-6);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_enhancer_adds_no_delay_and_fades_without_a_step() {
        let mut e = Enhancer::new(48_000.0);
        let first = e.process([0.5, -0.5]);
        assert!((first[0] - 0.5).abs() < 0.01 && (first[1] + 0.5).abs() < 0.01, "{first:?}");
        let x = music(4.0, 8, 1.0, balanced());
        let mut e = Enhancer::new(48_000.0);
        let mut step = 0.0f32;
        let mut last = [0.0f32; 2];
        for (n, f) in x.iter().enumerate() {
            let y = e.process_as(*f, n < 96_000);
            if n > 1 {
                step = step.max((y[0] - f[0] - last[0]).abs());
            }
            last = [y[0] - f[0], y[1] - f[1]];
        }
        assert_eq!(e.mix, 0.0);
        assert!(step < 0.02, "a step of {step} in what is changed");
        assert_eq!(e.process_as([0.25, 0.125], false), [0.25, 0.125]);
    }

    /// Third-octave balance of real music against its original: set `ENHANCE_DIR` to a folder of raw 48 kHz
    /// stereo f32 files, `orig44.f32` and lossy copies of it.
    #[test]
    #[ignore = "needs real music files"]
    fn enhancer_on_real_music() {
        let dir = std::env::var("ENHANCE_DIR").expect("ENHANCE_DIR");
        let read = |name: &str| -> Vec<[f32; 2]> {
            let b = std::fs::read(format!("{dir}/{name}.f32")).expect("a file");
            b.as_chunks::<8>()
                .0
                .iter()
                .map(|c| {
                    let v = |k: usize| f32::from_le_bytes([c[k], c[k + 1], c[k + 2], c[k + 3]]);
                    [v(0), v(4)]
                })
                .collect()
        };
        let thirds: Vec<f64> =
            (0..31).map(|k| 20.0 * 2f64.powf(f64::from(k) / 3.0)).filter(|f| *f < 21_000.0).collect();
        let spectrum = |x: &[[f32; 2]]| -> Vec<f64> {
            thirds
                .iter()
                .map(|&f| {
                    let mut bp = [bandpass(48_000.0, f, 4.3), bandpass(48_000.0, f, 4.3)];
                    let mut sum = 1e-20;
                    for v in &x[x.len() / 4..] {
                        let o = bp[0].process(*v);
                        let o = bp[1].process(o);
                        sum += f64::from(o[0] * o[0] + o[1] * o[1]);
                    }
                    10.0 * sum.log10()
                })
                .collect()
        };
        let orig = read("orig44");
        let reference = spectrum(&orig);
        println!("Hz: {}", thirds.iter().map(|f| format!("{f:6.0}")).collect::<String>());
        for name in ["orig44", "opus128", "aac128", "aac64"] {
            let x = read(name);
            let mut e = Enhancer::new(48_000.0);
            let mut heard = None;
            let y: Vec<[f32; 2]> = x
                .iter()
                .map(|f| {
                    let o = e.process(*f);
                    heard = heard.or(e.take_report());
                    o
                })
                .collect();
            for (what, s) in [("plain", &x), ("enhanced", &y)] {
                let sp = spectrum(s);
                let (lufs, peak) = level(s);
                let row: String = sp.iter().zip(&reference).map(|(a, b)| format!("{:6.1}", a - b)).collect();
                println!("{name:>8} {what:>8} {lufs:6.1} LUFS peak {:5.1} dB |{row}", 20.0 * peak.log10());
            }
            println!("{name}: {}", heard.unwrap_or_default());
        }
    }

    #[test]
    #[ignore = "a timing, for the build box"]
    fn enhancer_cost_per_frame() {
        let mut air = Enhancer::new(48_000.0);
        let mut seed = 5u32;
        let x: Vec<[f32; 2]> = (0..480_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let v = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                [v, v * 0.7]
            })
            .collect();
        let mut sink = 0.0;
        let start = std::time::Instant::now();
        for f in &x {
            sink += air.process(*f)[0];
        }
        let ns = start.elapsed().as_nanos() as f64 / x.len() as f64;
        println!("enhancer: {ns:.1} ns per stereo frame ({sink})");
    }
}

/// Makes the current thread's floating point treat denormal numbers as zero. Feedback effects (reverb, echo,
/// phaser) decay towards zero through denormals, which many CPUs handle very slowly: a fading tail could then
/// cost many times its usual CPU. Called at the start of every audio buffer, as is usual on an audio thread.
pub fn flush_denormals() {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: only sets the MXCSR flush-to-zero (bit 15) and
    // denormals-are-zero (bit 6) flags of this thread.
    unsafe {
        let mut csr: u32 = 0;
        std::arch::asm!("stmxcsr [{}]", in(reg) &mut csr, options(nostack));
        csr |= 0x8040;
        std::arch::asm!("ldmxcsr [{}]", in(reg) &csr, options(nostack, readonly));
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: only sets the FPCR flush-to-zero flag (bit 24) of this thread.
    unsafe {
        let mut fpcr: u64;
        std::arch::asm!("mrs {}, fpcr", out(reg) fpcr, options(nomem, nostack));
        fpcr |= 1 << 24;
        std::arch::asm!("msr fpcr, {}", in(reg) fpcr, options(nomem, nostack));
    }
}

#[cfg(test)]
mod denormal_tests {
    #[cfg_attr(miri, ignore = "sets the CPU's flush-to-zero mode, which Miri does not model")]
    #[test]
    fn denormals_flush_to_zero() {
        super::flush_denormals();
        let tiny = std::hint::black_box(f32::MIN_POSITIVE);
        let half = std::hint::black_box(0.5f32);
        assert_eq!(tiny * half, 0.0);
    }
}
