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
        self.g = (PI * (freq / rate).clamp(1e-5, 0.49)).tan();
        self.k = 2.0 - 1.98 * res.clamp(0.0, 1.0);
    }

    #[inline]
    pub fn run(&mut self, ch: usize, x: f32) -> SvfOut {
        let [s1, s2] = &mut self.s[ch];
        let h = (x - (self.g + self.k) * *s1 - *s2) / (1.0 + self.g * (self.g + self.k));
        let b = self.g * h + *s1;
        let l = self.g * b + *s2;
        *s1 = self.g * h + b;
        *s2 = self.g * b + l;
        SvfOut { low: l, band: b, high: h }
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
    }

    pub fn gate(&mut self, on: bool) {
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
                self.level *= self.release;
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
        assert_eq!(d.read(1, 9.0), -1.0);
        assert_eq!(d.read(0, 8.0), 0.0);
        assert!((d.read(0, 8.5) - 0.5).abs() < 1e-6);
    }
}
