//! The deck's Color FX filter knob, built like a club mixer's: 24 dB/octave halves whose resonance grows as the knob
//! travels out from the middle (DJM-900NXS2 / V10 Sound Color FILTER, Xone:92's VCF), with a dead zone at the centre.

/// Per-sample glide of each half's mix (about 5 ms, like [`Svf`](crate::dsp::Svf)'s cutoff).
const GLIDE: f32 = 0.004;

/// The damped stage's 1/Q (Q 0.54, the first stage of a 4th-order Butterworth).
const K_DAMPED: f32 = 1.0 / 0.54;

/// Two trapezoidal state-variable filters in series (Simper's form, as [`Svf`](crate::dsp::Svf)) sharing one gliding
/// cutoff: the damped stage sits `spread` times its tan further out, the resonant one at the cutoff with 1/Q `k`.
#[derive(Clone, Copy, Debug, Default)]
struct Pair {
    g: f32,
    target: f32,
    k: f32,
    k_target: f32,
    spread: f32,
    ic: [[f32; 2]; 4],
}

impl Pair {
    fn set(&mut self, sample_rate: f32, freq: f32, q: f32, spread: f32) {
        let f = freq.clamp(10.0, 0.45 * sample_rate);
        self.target = (std::f32::consts::PI * f / sample_rate).tan();
        self.k_target = 1.0 / q;
        self.spread = spread;
        if self.g == 0.0 {
            self.g = self.target;
            self.k = self.k_target;
        }
    }

    /// The low-pass (`high` false) or high-pass of both stages, the resonant stage's input scaled by `trim`.
    #[inline]
    fn process(&mut self, x: [f32; 2], trim: f32, high: bool) -> [f32; 2] {
        // The same glide as `Svf`: about 5 ms, never more than a sixtieth of an octave a sample.
        let step = (self.target - self.g) * 0.004;
        let most = self.g * 0.012;
        self.g += step.clamp(-most, most);
        if self.k != self.k_target {
            let d = self.k_target - self.k;
            self.k = if d.abs() < 1e-6 { self.k_target } else { self.k + d * 0.004 };
        }
        let mut v = x;
        for (stage, (g, k)) in [(self.g * self.spread, K_DAMPED), (self.g, self.k)].into_iter().enumerate() {
            let a1 = 1.0 / (1.0 + g * (g + k));
            let (a2, a3) = (g * a1, g * g * a1);
            let scale = if stage == 1 { trim } else { 1.0 };
            for c in 0..2 {
                let (ic1, ic2) = (self.ic[2 * stage][c], self.ic[2 * stage + 1][c]);
                let x = v[c] * scale;
                let v3 = x - ic2;
                let v1 = a1 * ic1 + a2 * v3;
                let v2 = ic2 + a2 * ic1 + a3 * v3;
                self.ic[2 * stage][c] = 2.0 * v1 - ic1;
                self.ic[2 * stage + 1][c] = 2.0 * v2 - ic2;
                v[c] = if high { x - k * v1 - v2 } else { v2 };
            }
        }
        v
    }
}

/// Low-pass to the left of the centre, high-pass to the right. Each half is two state-variable filters in series, a
/// damped one (Q 0.54, set 1.4 times further out so it only steepens the slope) and a resonant one whose Q rises from
/// 0.75 near the centre to 4.2 at the end of the travel, so a sweep starts as a clean roll-off and sings as it goes
/// deep; the resonant stage's input is trimmed by `Q^-0.3` so the peak stays 3..6 dB over the passband.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ColorFilter {
    sample_rate: f32,
    knob: f64,
    lp: Pair,
    hp: Pair,
    /// How much of the low-pass and of the high-pass is heard, gliding towards `target`.
    mix: [f32; 2],
    target: [f32; 2],
    /// The resonant stage's input trim per half, gliding towards `trim_target`.
    trim: [f32; 2],
    trim_target: [f32; 2],
}

impl ColorFilter {
    pub(crate) fn new(sample_rate: f64) -> Self {
        let mut f = Self {
            sample_rate: sample_rate as f32,
            knob: -1.0,
            lp: Pair::default(),
            hp: Pair::default(),
            mix: [0.0; 2],
            target: [0.0; 2],
            trim: [1.0; 2],
            trim_target: [1.0; 2],
        };
        f.set(0.5);
        f
    }

    /// `knob` is 0..1 with 0.5 meaning off.
    pub(crate) fn set(&mut self, knob: f64) {
        if (knob - self.knob).abs() < 1e-6 {
            return;
        }
        self.knob = knob;
        // Travel out from the dead zone, 0..1 each way.
        let travel = |x: f64| ((x * 2.0 - 0.01) / 0.99).clamp(0.0, 1.0) as f32;
        let (u_lp, u_hp) = (travel(0.5 - knob), travel(knob - 0.5));
        // Exponential sweeps: 20 kHz down to 45 Hz, 20 Hz up to 9 kHz.
        let lp = 20_000.0 * (45.0f32 / 20_000.0).powf(u_lp);
        let hp = 20.0 * (9_000.0f32 / 20.0).powf(u_hp);
        let q = |u: f32| 0.75 + 3.45 * u * u.sqrt();
        let sr = self.sample_rate;
        // The damped stage 1.4 times further out, so it only steepens the slope (tan stretched, near enough).
        self.lp.set(sr, lp, q(u_lp), 1.4);
        self.hp.set(sr, hp, q(u_hp), 1.0 / 1.4);
        let trim = |u: f32| q(u).max(1.0).powf(-0.3);
        self.trim_target = [trim(u_lp), trim(u_hp)];
        // Each half fades in over the first 1.5% of its travel, past a 0.5% dead zone.
        let amount = |x: f64| ((x - 0.005) / 0.015).clamp(0.0, 1.0) as f32;
        self.target = [amount(0.5 - knob), amount(knob - 0.5)];
    }

    pub(crate) fn active(&self) -> bool {
        self.mix != [0.0; 2] || self.target != [0.0; 2]
    }

    #[inline]
    pub(crate) fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        if !self.active() {
            return x;
        }
        let mut y = x;
        for (k, (pair, high)) in [(&mut self.lp, false), (&mut self.hp, true)].into_iter().enumerate() {
            let m = &mut self.mix[k];
            let t = self.target[k];
            *m += (t - *m) * GLIDE;
            if (t - *m).abs() < 1e-5 {
                *m = t;
            }
            if *m == 0.0 && t == 0.0 {
                // Off: start afresh, at its cutoff, when it next fades in.
                *pair = Pair::default();
                continue;
            }
            let trim = &mut self.trim[k];
            *trim += (self.trim_target[k] - *trim) * GLIDE;
            let f = pair.process(x, *trim, high);
            for c in 0..2 {
                y[c] += (f[c] - x[c]) * *m;
            }
        }
        y
    }
}
