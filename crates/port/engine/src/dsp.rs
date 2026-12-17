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

/// Whether decks give back the top a lossy stream has lost (see [`Air`]).
static AIR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Turns [`Air`] on or off on every deck, at once.
pub fn set_air(on: bool) {
    AIR.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Gives a song cut off at about 16 kHz, as streams are, a top again: the band under the cut is squared into
/// overtones and what lands above the cut is added. The song passes undelayed; one with its own top gains none.
pub struct Air {
    /// The band the overtones are made of, 7 to 11 kHz: its doubles stay under half of any output rate.
    band: [Biquad; 2],
    /// Keeps of the overtones only what is above the cut.
    above: Lr4,
    /// Narrow ears at 13 kHz, where every song has something, and at 18.5 kHz, where only a whole one has.
    ears: [[Biquad; 2]; 2],
    heard: [f32; 2],
    level: f32,
    /// How much is added, 0..1, moving slowly.
    need: f32,
    slow: f32,
    quick: f32,
    idle: bool,
}

impl Air {
    /// What the made top is to the band it is made of, and how a top of the song's own compares to its 13 kHz
    /// when it is whole and when it is cut.
    const AMOUNT: f32 = 0.7;
    const WHOLE: f32 = 0.25;
    const CUT: f32 = 0.11;

    pub fn new(sample_rate: f64) -> Self {
        let narrow = |freq: f64| {
            let mut f = Biquad::default();
            let (cos, alpha) = Biquad::prewarp(sample_rate, freq, 8.0);
            f.set(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha);
            [f; 2]
        };
        let q = std::f64::consts::FRAC_1_SQRT_2;
        // An output too slow to carry a top is left alone.
        let idle = sample_rate < 44_000.0;
        let top = (sample_rate * 0.42).min(18_500.0);
        Self {
            band: [Biquad::highpass(sample_rate, 7_000.0, q), Biquad::lowpass(sample_rate, 11_000.0, q)],
            above: Lr4::highpass(sample_rate, 16_000.0),
            ears: [narrow(13_000.0), narrow(top)],
            heard: [0.0; 2],
            level: 0.0,
            need: 0.0,
            slow: (1.0 - (-1.0 / (0.25 * sample_rate)).exp()) as f32,
            quick: (1.0 - (-1.0 / (0.004 * sample_rate)).exp()) as f32,
            idle,
        }
    }

    #[inline]
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        if self.idle || !AIR.load(std::sync::atomic::Ordering::Relaxed) {
            return x;
        }
        for (ear, heard) in self.ears.iter_mut().zip(&mut self.heard) {
            let y = ear[0].process(x);
            let y = ear[1].process(y);
            *heard += (y[0].abs().max(y[1].abs()) - *heard) * self.slow;
        }
        // In a silence nothing is learnt.
        if self.heard[0] > 1e-4 {
            let own = self.heard[1] / self.heard[0];
            let want = ((Self::WHOLE - own) / (Self::WHOLE - Self::CUT)).clamp(0.0, 1.0);
            self.need += (want - self.need) * self.slow;
        }
        let b = self.band[0].process(x);
        let b = self.band[1].process(b);
        // Its level is taken at once when it rises and let fall slowly: squared and set against it, the band's
        // overtones are as loud as it is, loud or soft, and never louder.
        let now = b[0].abs().max(b[1].abs());
        self.level = now.max(self.level - self.level * self.quick);
        let by = 1.0 / (self.level + 1e-4);
        let made = self.above.process([b[0] * b[0] * by, b[1] * b[1] * by]);
        let g = Self::AMOUNT * self.need;
        [x[0] + made[0] * g, x[1] + made[1] * g]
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
}

impl Limiter {
    /// How far ahead the limiter looks, in seconds.
    pub const LOOK_AHEAD: f64 = 0.0015;
    /// Time constant for the gain to recover after a peak, in seconds.
    pub const RELEASE: f64 = 0.08;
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
            if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            }
        };
        self.asking = self.asking + usize::from(need < 1.0) - usize::from(self.needed[self.at] < 1.0);
        self.needed[self.at] = need;
        let held = if self.asking == 0 { 1.0 } else { self.needed.iter().copied().fold(1.0f32, f32::min) };
        // Down at once, back up slowly.
        self.gain = if held < self.gain { held } else { self.gain + (held - self.gain) * self.release };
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
    #[test]
    fn the_isolator_splits_to_the_bit_as_seven_plain_biquads_would() {
        use super::{Biquad, Isolator, Lr4, EQ_HIGH_HZ, EQ_LOW_HZ};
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
                l.gain = if held < l.gain { held } else { l.gain + (held - l.gain) * l.release };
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

    #[test]
    fn isolator_at_unity_is_flat() {
        for freq in [40.0, 150.0, 246.0, 600.0, 2484.0, 6000.0, 12000.0] {
            let db = 20.0 * (rms_after(freq, [1.0; 3]) / std::f32::consts::FRAC_1_SQRT_2).log10();
            assert!(db.abs() < 0.25, "{freq} Hz: {db} dB");
        }
    }

    #[test]
    fn kills_remove_their_band() {
        assert!(rms_after(50.0, [0.0, 1.0, 1.0]) < 0.02);
        assert!(rms_after(800.0, [1.0, 0.0, 1.0]) < 0.08);
        assert!(rms_after(10_000.0, [1.0, 1.0, 0.0]) < 0.02);
    }

    /// How loud `freq` is in `x`.
    fn tone_in(x: &[f32], freq: f64, rate: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, v) in x.iter().enumerate() {
            let a = std::f64::consts::TAU * freq * n as f64 / rate;
            re += f64::from(*v) * a.cos();
            im += f64::from(*v) * a.sin();
        }
        2.0 * re.hypot(im) / x.len() as f64
    }

    /// A second of `tones` through [`Air`], and what came out less what went in, both without the first half.
    fn aired(tones: &[(f64, f64)]) -> (Vec<f32>, Vec<f32>) {
        let mut air = Air::new(48_000.0);
        let (mut out, mut added) = (Vec::new(), Vec::new());
        for n in 0..96_000 {
            let t = n as f64 / 48_000.0;
            let v = tones.iter().map(|(f, a)| a * (std::f64::consts::TAU * f * t).sin()).sum::<f64>() as f32;
            let y = air.process([v, v]);
            if n >= 48_000 {
                out.push(y[0]);
                added.push(y[0] - v);
            }
        }
        (out, added)
    }

    #[test]
    fn air_tops_a_cut_song_and_leaves_a_whole_one() {
        // Cut at 16 kHz: 9 kHz gains its double, and nothing under the cut is touched.
        let cut = [(440.0, 0.3), (9_000.0, 0.05), (13_000.0, 0.03)];
        let (out, added) = aired(&cut);
        let top = tone_in(&out, 18_000.0, 48_000.0);
        assert!(top > 0.003 && top < 0.03, "the made top is {top}");
        for f in [440.0, 9_000.0, 13_000.0] {
            assert!(tone_in(&added, f, 48_000.0) < 0.0015, "{f} Hz is changed");
        }
        // With a top of its own, it is given none.
        let whole = [(440.0, 0.3), (9_000.0, 0.05), (13_000.0, 0.03), (18_500.0, 0.015)];
        let (_, added) = aired(&whole);
        assert!(tone_in(&added, 18_000.0, 48_000.0) < 0.001, "a whole song is added to");
    }

    #[test]
    fn air_adds_no_delay_and_stands_aside_when_off() {
        let mut air = Air::new(48_000.0);
        let first = air.process([0.5, -0.5]);
        assert!((first[0] - 0.5).abs() < 0.01 && (first[1] + 0.5).abs() < 0.01, "{first:?}");
        set_air(false);
        assert_eq!(air.process([0.25, 0.125]), [0.25, 0.125]);
        set_air(true);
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
    #[test]
    fn denormals_flush_to_zero() {
        super::flush_denormals();
        let tiny = std::hint::black_box(f32::MIN_POSITIVE);
        let half = std::hint::black_box(0.5f32);
        assert_eq!(tiny * half, 0.0);
    }
}
