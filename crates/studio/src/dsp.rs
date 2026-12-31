//! Building blocks the instruments and effects share: filters, envelopes, delay lines, noise.

use std::f32::consts::{PI, TAU};

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn gain_to_db(g: f32) -> f32 {
    20.0 * g.max(1e-9).log10()
}

pub fn key_to_hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

/// 2 to the `x`, within 3 parts in ten million; loops of it run on several numbers at once.
#[inline]
pub fn fast_exp2(x: f32) -> f32 {
    // Adding 1.5 x 2^23 leaves the nearest whole number in the low bits.
    const WHOLE: f32 = 12_582_912.0;
    let x = x.clamp(-126.0, 126.0);
    let t = x + WHOLE;
    let f = x - (t - WHOLE);
    let p = 0.001_333_355_8 + f * 0.000_154_035_3;
    let p = 0.055_504_11 + f * (0.009_618_129 + f * p);
    let p = 1.0 + f * (std::f32::consts::LN_2 + f * (0.240_226_5 + f * p));
    p * f32::from_bits((t.to_bits() << 23).wrapping_add(0x3F80_0000))
}

/// The base-2 logarithm of a positive number, within a millionth.
#[inline]
pub fn fast_log2(x: f32) -> f32 {
    // Split at the square root of a half, so the mantissa sits around 1.
    let bits = x.max(f32::MIN_POSITIVE).to_bits() as i32;
    let e = (bits - 0x3F35_04F3) >> 23;
    let m = f32::from_bits((bits - (e << 23)) as u32);
    let s = (m - 1.0) / (m + 1.0);
    let q = s * s;
    e as f32 + s * (2.885_39 + q * (0.961_796_7 + q * (0.577_078 + q * 0.412_198_6)))
}

/// The sine of a phase in turns (1 is the whole circle), within a millionth.
#[inline]
pub fn fast_sin(turns: f32) -> f32 {
    const WHOLE: f32 = 12_582_912.0;
    let x = turns - ((turns + WHOLE) - WHOLE);
    let a = x.abs();
    let w = a.min(0.5 - a) * TAU;
    let q = w * w;
    let p = 2.755_731_9e-6 - q * 2.505_210_8e-8;
    let p = 1.0 - q * (1.0 / 6.0 - q * (1.0 / 120.0 - q * (1.0 / 5040.0 - q * p)));
    (w * p).copysign(x)
}

/// The hyperbolic tangent, the usual soft clip, within a millionth.
#[inline]
pub fn fast_tanh(x: f32) -> f32 {
    // Past 9 it is 1 to the last bit.
    let e = fast_exp2(x.clamp(-9.0, 9.0) * (2.0 * std::f32::consts::LOG2_E));
    (e - 1.0) / (e + 1.0)
}

/// What a note's modulation adds to a sound with no filter of its own to open: overtones, by a soft clip driven
/// harder, brought back so that it is hardly louder. At 0 the sound is left as it is.
#[derive(Clone, Copy, Debug)]
pub struct Bite {
    push: f32,
    back: f32,
    /// How much of the driven sound stands in for the plain one: all of it but for the faintest touch, so that
    /// brightness coming and going never jumps.
    share: f32,
}

impl Bite {
    /// `amount` is 0 to 1.
    pub fn new(amount: f32) -> Self {
        let amount = amount.clamp(0.0, 1.0);
        let push = 1.0 + 9.0 * amount;
        Self { push, back: push.powf(-0.6), share: (amount * 8.0).min(1.0) }
    }

    #[inline]
    pub fn run(self, x: f32) -> f32 {
        if self.share == 0.0 {
            return x;
        }
        x + (fast_tanh(x * self.push) * self.back - x) * self.share
    }
}

/// A phase in turns that moved on by less than one, back in 0 to 1. `fract` calls into the system's library on
/// processors without a rounding instruction.
#[inline]
pub fn wrapped(phase: f32) -> f32 {
    phase - f32::from(phase >= 1.0)
}

/// [`db_to_gain`] for every sample of a level.
#[inline]
pub fn fast_db_to_gain(db: f32) -> f32 {
    fast_exp2(db * (std::f32::consts::LOG2_10 / 20.0))
}

/// [`gain_to_db`] for every sample of a level.
#[inline]
pub fn fast_gain_to_db(g: f32) -> f32 {
    fast_log2(g.max(1e-9)) * (20.0 * std::f32::consts::LOG10_2)
}

/// While it lives, this thread's arithmetic takes numbers too small to hear (denormals) as zero: many processors
/// count with them slowly, so a fading tail could cost many times its usual share.
#[derive(Debug)]
pub struct NoDenormals(#[cfg_attr(miri, allow(dead_code))] u64, std::marker::PhantomData<*const ()>);

#[allow(unsafe_code, reason = "reads and sets the calling thread's floating-point control register")]
mod control {
    #[cfg(all(target_arch = "x86_64", not(miri)))]
    pub(super) const FLUSH: u64 = 0x8040;
    #[cfg(all(target_arch = "aarch64", not(miri)))]
    pub(super) const FLUSH: u64 = 1 << 24;
    #[cfg(any(miri, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
    pub(super) const FLUSH: u64 = 0;

    pub(super) fn get() -> u64 {
        #[cfg(all(target_arch = "x86_64", not(miri)))]
        {
            let mut csr = 0u32;
            // SAFETY: stores this thread's MXCSR in our own variable.
            unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &mut csr, options(nostack)) };
            u64::from(csr)
        }
        #[cfg(all(target_arch = "aarch64", not(miri)))]
        {
            let fpcr: u64;
            // SAFETY: only reads this thread's FPCR.
            unsafe { std::arch::asm!("mrs {}, fpcr", out(reg) fpcr, options(nomem, nostack)) };
            fpcr
        }
        #[cfg(any(miri, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
        0
    }

    pub(super) fn set(_v: u64) {
        #[cfg(all(target_arch = "x86_64", not(miri)))]
        {
            let csr = _v as u32;
            // SAFETY: `_v` came from `get`, with at most the two flush bits added; no other state changes.
            unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &csr, options(nostack, readonly)) };
        }
        #[cfg(all(target_arch = "aarch64", not(miri)))]
        // SAFETY: as above, with the one flush bit.
        unsafe {
            std::arch::asm!("msr fpcr, {}", in(reg) _v, options(nomem, nostack));
        }
    }
}

impl NoDenormals {
    #[must_use]
    pub fn on() -> Self {
        let was = control::get();
        control::set(was | control::FLUSH);
        Self(was, std::marker::PhantomData)
    }
}

impl Drop for NoDenormals {
    fn drop(&mut self) {
        control::set(self.0);
    }
}

/// A one-pole coefficient that settles to 63% in `ms`.
pub fn coef(ms: f32, rate: f32) -> f32 {
    if ms <= 0.0 { 0.0 } else { (-1.0 / (ms * 0.001 * rate)).exp() }
}

/// Equal-power pan gains for -1 (left) .. 1 (right).
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * PI * 0.25;
    (a.cos(), a.sin())
}

/// What a [`Biquad`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    LowPass,
    HighPass,
    BandPass,
    Notch,
    Peak,
    LowShelf,
    HighShelf,
}

/// A stereo second-order filter (transposed direct form II).
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

impl Default for Biquad {
    fn default() -> Self {
        Self { b: [1.0, 0.0, 0.0], a: [0.0; 2], z: [[0.0; 2]; 2] }
    }
}

impl Biquad {
    pub fn set(&mut self, shape: Shape, freq: f32, q: f32, gain_db: f32, rate: f32) {
        let w = TAU * (freq / rate).clamp(1e-5, 0.49);
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q.max(0.05));
        let a = 10f32.powf(gain_db / 40.0);
        let (b, d) = match shape {
            Shape::LowPass => ([(1.0 - c) * 0.5, 1.0 - c, (1.0 - c) * 0.5], [1.0 + alpha, -2.0 * c, 1.0 - alpha]),
            Shape::HighPass => ([(1.0 + c) * 0.5, -(1.0 + c), (1.0 + c) * 0.5], [1.0 + alpha, -2.0 * c, 1.0 - alpha]),
            Shape::BandPass => ([alpha, 0.0, -alpha], [1.0 + alpha, -2.0 * c, 1.0 - alpha]),
            Shape::Notch => ([1.0, -2.0 * c, 1.0], [1.0 + alpha, -2.0 * c, 1.0 - alpha]),
            Shape::Peak => ([1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a], [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a]),
            Shape::LowShelf | Shape::HighShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                let sign = if shape == Shape::LowShelf { 1.0 } else { -1.0 };
                let (p, m) = (a + 1.0, a - 1.0);
                (
                    [a * (p - sign * m * c + k), sign * 2.0 * a * (m - sign * p * c), a * (p - sign * m * c - k)],
                    [p + sign * m * c + k, -sign * 2.0 * (m + sign * p * c), p + sign * m * c - k],
                )
            }
        };
        let n = d[0].recip();
        self.b = b.map(|v| v * n);
        self.a = [d[1] * n, d[2] * n];
    }

    #[inline]
    pub fn run(&mut self, ch: usize, x: f32) -> f32 {
        let z = &mut self.z[ch];
        let y = self.b[0] * x + z[0];
        z[0] = self.b[1] * x - self.a[0] * y + z[1];
        z[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    /// Filters both sides in place.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let ([b0, b1, b2], [a1, a2]) = (self.b, self.a);
        let [[mut l1, mut l2], [mut r1, mut r2]] = self.z;
        for (l, r) in left.iter_mut().zip(right) {
            let (x, y) = (*l, *r);
            *l = b0 * x + l1;
            *r = b0 * y + r1;
            l1 = b1 * x - a1 * *l + l2;
            r1 = b1 * y - a1 * *r + r2;
            l2 = b2 * x - a2 * *l;
            r2 = b2 * y - a2 * *r;
        }
        self.z = [[l1, l2], [r1, r2]];
    }

    /// Set so that sound passes unchanged, as a bell or shelf at 0 dB: running it can be skipped.
    pub fn passes(&self) -> bool {
        (self.b[0] - 1.0).abs() < 1e-6 && self.b[1..] == self.a
    }

    pub fn reset(&mut self) {
        self.z = [[0.0; 2]; 2];
    }

    /// The gain in dB this filter gives a sine at `freq`, for drawing its curve.
    pub fn response(&self, freq: f32, rate: f32) -> f32 {
        let w = TAU * (freq / rate).clamp(1e-5, 0.5);
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let (nr, ni) = (self.b[0] + self.b[1] * c1 + self.b[2] * c2, -(self.b[1] * s1 + self.b[2] * s2));
        let (dr, di) = (1.0 + self.a[0] * c1 + self.a[1] * c2, -(self.a[0] * s1 + self.a[1] * s2));
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-20)).max(1e-20).log10()
    }
}

/// A state-variable filter that stays stable while its cutoff moves every sample.
#[derive(Clone, Copy, Debug, Default)]
pub struct Svf {
    g: f32,
    k: f32,
    /// 1 / (1 + g (g + k)).
    d: f32,
    s: [[f32; 2]; 2],
}

/// The three outputs of one [`Svf`] step.
#[derive(Clone, Copy, Debug)]
pub struct SvfOut {
    pub low: f32,
    pub band: f32,
    pub high: f32,
}

impl Svf {
    /// `res` from 0 (gentle) to 1 (near self-oscillation).
    pub fn set(&mut self, freq: f32, res: f32, rate: f32) {
        let half = 0.5 * (freq / rate).clamp(1e-5, 0.49);
        self.g = fast_sin(half) / fast_sin(half + 0.25);
        self.k = 2.0 - 1.98 * res.clamp(0.0, 1.0);
        self.d = (1.0 + self.g * (self.g + self.k)).recip();
    }

    #[inline]
    pub fn run(&mut self, ch: usize, x: f32) -> SvfOut {
        let [s1, s2] = &mut self.s[ch];
        let h = (x - (self.g + self.k) * *s1 - *s2) * self.d;
        let b = self.g * h + *s1;
        let l = self.g * b + *s2;
        *s1 = self.g * h + b;
        *s2 = self.g * b + l;
        SvfOut { low: l, band: b, high: h }
    }

    /// Filters both sides in place, keeping what `take` picks or mixes of the three outputs.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], take: impl Fn(SvfOut) -> f32) {
        let mut f = *self;
        for (l, r) in left.iter_mut().zip(right) {
            *l = take(f.run(0, *l));
            *r = take(f.run(1, *r));
        }
        *self = f;
    }

    pub fn reset(&mut self) {
        self.s = [[0.0; 2]; 2];
    }
}

/// Attack, decay, sustain, release.
#[derive(Clone, Copy, Debug, Default)]
pub struct Adsr {
    stage: Stage,
    level: f32,
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
    /// What the note let go falls by: the release, hurried or held back for this note alone.
    fall: f32,
    hurry: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    Attack,
    Decay,
    Release,
}

impl Adsr {
    /// Times in ms, sustain 0..1.
    pub fn set(&mut self, a: f32, d: f32, s: f32, r: f32, rate: f32) {
        self.attack = 1.0 / (a.max(0.1) * 0.001 * rate);
        self.decay = coef(d.max(0.1) / 4.6, rate);
        self.sustain = s.clamp(0.0, 1.0);
        self.release = coef(r.max(0.1) / 4.6, rate);
        self.fall = self.release;
    }

    /// The next release goes `1 + by` times as fast.
    pub fn hurry(&mut self, by: f32) {
        self.hurry = by;
    }

    pub fn gate(&mut self, on: bool) {
        if on {
            self.hurry = 0.0;
        }
        self.fall = if self.hurry == 0.0 { self.release } else { self.release.powf(1.0 + self.hurry) };
        self.stage = match (on, self.stage) {
            (true, _) => Stage::Attack,
            (false, Stage::Idle) => Stage::Idle,
            (false, _) => Stage::Release,
        };
    }

    /// Silent at once, keeping the settings.
    pub fn stop(&mut self) {
        self.stage = Stage::Idle;
        self.level = 0.0;
    }

    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }

    pub fn is_released(&self) -> bool {
        matches!(self.stage, Stage::Release | Stage::Idle)
    }

    #[inline]
    pub fn tick(&mut self) -> f32 {
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                self.level += self.attack;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => self.level = self.sustain + (self.level - self.sustain) * self.decay,
            Stage::Release => {
                self.level *= self.fall;
                if self.level < 1e-4 {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }
}

/// A stereo delay line with fractional reads, sized once.
#[derive(Clone, Debug)]
pub struct DelayLine {
    buf: [Vec<f32>; 2],
    at: usize,
}

impl DelayLine {
    pub fn new(frames: usize) -> Self {
        let n = frames.max(4).next_power_of_two();
        Self { buf: [vec![0.0; n], vec![0.0; n]], at: 0 }
    }

    fn len(&self) -> usize {
        self.buf[0].len()
    }

    pub fn write(&mut self, l: f32, r: f32) {
        self.at = (self.at + 1) & (self.len() - 1);
        self.buf[0][self.at] = l;
        self.buf[1][self.at] = r;
    }

    /// The value `delay` frames back (0 is the newest).
    #[inline]
    pub fn read(&self, ch: usize, delay: f32) -> f32 {
        let mask = self.len() - 1;
        let d = delay.clamp(0.0, (mask - 1) as f32);
        let i = d.floor();
        let f = d - i;
        let a = (self.at + self.len() - i as usize) & mask;
        let b = (a + mask) & mask;
        let buf = &self.buf[ch];
        buf[a] + (buf[b] - buf[a]) * f
    }

    /// Both sides `delay` whole frames back (0 is the newest).
    #[inline]
    pub fn tap(&self, delay: usize) -> (f32, f32) {
        let i = self.at.wrapping_sub(delay) & (self.len() - 1);
        (self.buf[0][i], self.buf[1][i])
    }

    pub fn clear(&mut self) {
        for b in &mut self.buf {
            b.fill(0.0);
        }
    }
}

/// A cheap white noise source.
#[derive(Clone, Copy, Debug)]
pub struct Noise(u32);

impl Default for Noise {
    fn default() -> Self {
        Self(0x9E37_79B9)
    }
}

impl Noise {
    /// A row of its own for each `seed`.
    pub fn seeded(seed: u32) -> Self {
        Self((seed.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995).max(1))
    }

    #[inline]
    pub fn white(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// The band-limiting step correction for a jump at phase 0 (`t` in 0..1, `dt` the phase step).
#[inline]
pub fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_gain(f: &mut Biquad, hz: f32, rate: f32) -> f32 {
        let mut peak = 0.0f32;
        for i in 0..(rate as usize) {
            let y = f.run(0, (TAU * hz * i as f32 / rate).sin());
            if i > rate as usize / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn filters_pass_and_stop_where_they_should() {
        let rate = 48_000.0;
        let mut lp = Biquad::default();
        lp.set(Shape::LowPass, 1000.0, 0.707, 0.0, rate);
        assert!((sine_gain(&mut lp, 100.0, rate) - 1.0).abs() < 0.02);
        lp.reset();
        assert!(sine_gain(&mut lp, 10_000.0, rate) < 0.02);
        let mut peak = Biquad::default();
        peak.set(Shape::Peak, 1000.0, 1.0, 6.0, rate);
        assert!((gain_to_db(sine_gain(&mut peak, 1000.0, rate)) - 6.0).abs() < 0.2);
        let mut shelf = Biquad::default();
        shelf.set(Shape::LowShelf, 200.0, 0.707, -12.0, rate);
        assert!((gain_to_db(sine_gain(&mut shelf, 30.0, rate)) + 12.0).abs() < 0.5);
        shelf.set(Shape::HighShelf, 2000.0, 0.707, 6.0, rate);
        shelf.reset();
        assert!((gain_to_db(sine_gain(&mut shelf, 15_000.0, rate)) - 6.0).abs() < 0.5);
    }

    #[test]
    fn the_fast_curves_follow_the_exact_ones() {
        for i in -4000..4000 {
            let x = i as f32 * 0.01;
            assert!((fast_exp2(x) / x.exp2() - 1.0).abs() < 1e-6, "2^{x}");
            assert!((fast_sin(x) - (f64::from(x) * std::f64::consts::TAU).sin() as f32).abs() < 2e-6, "sin {x}");
            assert!((fast_tanh(x) - x.tanh()).abs() < 1e-6, "tanh {x}");
            let y = x.exp2();
            assert!((fast_log2(y) - y.log2()).abs() < 1e-6 * x.abs().max(4.0), "log2 {y}");
            let db = x * 2.0;
            assert!((fast_gain_to_db(fast_db_to_gain(db)) - db).abs() < 2e-5 * db.abs().max(1.0), "{db} dB");
        }
        assert!((fast_gain_to_db(0.0) + 180.0).abs() < 1e-3);
        assert_eq!([0.25, 1.0, 1.25].map(wrapped), [0.25, 0.0, 0.25]);
    }

    #[test]
    fn whole_blocks_filter_as_single_samples_do() {
        let (mut n, mut m) = (Noise::default(), Noise(77));
        let (l, r): (Vec<f32>, Vec<f32>) = (0..500).map(|_| (n.white(), m.white())).unzip();
        let (mut a, mut c) = (Biquad::default(), Svf::default());
        a.set(Shape::Peak, 900.0, 2.0, 5.0, 48_000.0);
        c.set(3000.0, 0.6, 48_000.0);
        let (mut b, mut d) = (a, c);
        let (mut x, mut y) = (l.clone(), r.clone());
        a.process(&mut x, &mut y);
        c.process(&mut x, &mut y, |o| o.low - o.high);
        for i in 0..l.len() {
            let (p, q) = (b.run(0, l[i]), b.run(1, r[i]));
            let (p, q) = (d.run(0, p), d.run(1, q));
            assert_eq!((x[i], y[i]), (p.low - p.high, q.low - q.high), "frame {i}");
        }
        assert!(!b.passes());
        b.set(Shape::Peak, 900.0, 2.0, 0.0, 48_000.0);
        assert!(b.passes() && Biquad::default().passes());
    }

    #[test]
    #[cfg_attr(miri, ignore = "sets the CPU's flush-to-zero mode, which Miri does not model")]
    fn denormals_count_as_zero_only_while_asked() {
        let half = || std::hint::black_box(f32::MIN_POSITIVE) * std::hint::black_box(0.5f32);
        assert!(half() > 0.0);
        {
            let _quiet = NoDenormals::on();
            assert_eq!(half(), 0.0);
        }
        assert!(half() > 0.0);
    }

    #[test]
    fn svf_low_pass_passes_dc() {
        let mut f = Svf::default();
        f.set(500.0, 0.0, 48_000.0);
        let mut y = 0.0;
        for _ in 0..10_000 {
            y = f.run(0, 1.0).low;
        }
        assert!((y - 1.0).abs() < 1e-3);
    }

    #[test]
    fn envelope_rises_holds_and_falls() {
        let mut e = Adsr::default();
        e.set(1.0, 10.0, 0.5, 10.0, 48_000.0);
        e.gate(true);
        let peak = (0..48).map(|_| e.tick()).fold(0.0, f32::max);
        assert!(peak > 0.99);
        for _ in 0..4800 {
            e.tick();
        }
        assert!((e.tick() - 0.5).abs() < 0.01);
        e.gate(false);
        for _ in 0..4800 {
            e.tick();
        }
        assert!(e.is_idle());
    }

    #[test]
    fn delay_line_returns_an_impulse_on_time() {
        let mut d = DelayLine::new(64);
        d.write(1.0, -1.0);
        for _ in 0..9 {
            d.write(0.0, 0.0);
        }
        assert_eq!(d.read(0, 9.0), 1.0);
        assert_eq!(d.tap(9), (1.0, -1.0));
        assert_eq!(d.read(1, 9.0), -1.0);
        assert_eq!(d.read(0, 8.0), 0.0);
        assert!((d.read(0, 8.5) - 0.5).abs() < 1e-6);
    }
}
