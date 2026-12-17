//! Pump, Sweep, Shimmer, Tape Stop, White Noise, Gain, Key Comparison and Auto Filter: the DJ effects of the desktop app,
//! with its parameters, ranges and sound. Every knob arrives as 0..1 and is mapped here onto the original range.

use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

use super::extra::Sweep;
use super::{beats, soft, Ctx, MAX_PARAMETERS};

type Knobs = [f32; MAX_PARAMETERS];

/// A knob's 0..1 as a value from `lo` to `hi`.
fn lin(v: f32, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * v.clamp(0.0, 1.0)
}

/// The same with even steps in ratio, for times and frequencies.
fn log(v: f32, lo: f32, hi: f32) -> f32 {
    lo * (hi / lo).powf(v.clamp(0.0, 1.0))
}

/// A stepped knob: which of `n` steps it is on.
fn step(v: f32, n: usize) -> usize {
    ((v.clamp(0.0, 1.0) * (n - 1) as f32).round() as usize).min(n - 1)
}

fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}

/// Clears values too small to matter, which would otherwise slow feedback paths on some CPUs.
#[inline]
fn flush(x: f32) -> f32 {
    if x.abs() < 1e-15 {
        0.0
    } else {
        x
    }
}

#[inline]
fn sanitize(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

/// What a one-pole smoother keeps each frame to reach 63% of a step in `seconds`.
fn pole(seconds: f32, sample_rate: f32) -> f32 {
    if seconds <= 0.0 {
        0.0
    } else {
        (-1.0 / (seconds * sample_rate)).exp()
    }
}

/// tan(pi f / fs), the bilinear transform's prewarped cutoff.
fn prewarp(hz: f32, sample_rate: f32) -> f32 {
    (PI * hz / sample_rate).clamp(1e-6, 1.5).tan()
}

/// A knob position as a frequency, evenly spread in octaves.
fn knob_hz(v: f32, lo: f32, hi: f32) -> f32 {
    log(v, lo, hi)
}

/// A one-pole glide of a parameter.
#[derive(Clone, Copy, Default)]
struct Smooth {
    coeff: f32,
    value: f32,
    target: f32,
}

impl Smooth {
    fn time(seconds: f32, sample_rate: f32) -> Self {
        Self { coeff: pole(seconds, sample_rate), value: 0.0, target: 0.0 }
    }

    fn reset(&mut self, v: f32) {
        self.value = v;
        self.target = v;
    }

    #[inline]
    fn next(&mut self) -> f32 {
        self.value = self.target + self.coeff * (self.value - self.target);
        self.value
    }
}

/// A one-pole filter in zero-delay-feedback form; low-pass and high-pass share the state, so one per output.
#[derive(Clone, Copy, Default)]
struct OnePole {
    g: f32,
    s: f32,
}

impl OnePole {
    fn cutoff(hz: f32, sample_rate: f32) -> Self {
        let g = prewarp(hz, sample_rate);
        Self { g: g / (1.0 + g), s: 0.0 }
    }

    #[inline]
    fn lowpass(&mut self, x: f32) -> f32 {
        let v = (x - self.s) * self.g;
        let y = v + self.s;
        self.s = flush(y + v);
        y
    }

    #[inline]
    fn highpass(&mut self, x: f32) -> f32 {
        x - self.lowpass(x)
    }
}

/// The coefficients of a trapezoidal state-variable filter (Simper), shared by both channels.
#[derive(Clone, Copy)]
struct SvfCoeffs {
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
}

impl SvfCoeffs {
    fn new(hz: f32, q: f32, sample_rate: f32) -> Self {
        let g = prewarp(hz, sample_rate);
        let k = 1.0 / q.max(0.05);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        Self { k, a1, a2, a3: g * a2 }
    }
}

/// One channel of that filter: its low-pass, band-pass and high-pass outputs.
#[derive(Clone, Copy, Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    #[inline]
    fn process(&mut self, c: &SvfCoeffs, v0: f32) -> [f32; 3] {
        let v3 = v0 - self.ic2;
        let v1 = c.a1 * self.ic1 + c.a2 * v3;
        let v2 = self.ic2 + c.a2 * self.ic1 + c.a3 * v3;
        self.ic1 = flush(2.0 * v1 - self.ic1);
        self.ic2 = flush(2.0 * v2 - self.ic2);
        [v2, v1, v0 - c.k * v1 - v2]
    }
}

/// A peak follower with its own attack and release.
#[derive(Clone, Copy, Default)]
struct Follower {
    attack: f32,
    release: f32,
    env: f32,
}

impl Follower {
    fn new(attack: f32, release: f32, sample_rate: f32) -> Self {
        Self { attack: pole(attack, sample_rate), release: pole(release, sample_rate), env: 0.0 }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let a = x.abs();
        let c = if a > self.env { self.attack } else { self.release };
        self.env = flush(a + c * (self.env - a));
        self.env
    }
}

/// A small xorshift generator: cheap and the same every run.
#[derive(Clone, Copy)]
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// Uniform in -1..1.
    fn bipolar(&mut self) -> f32 {
        self.next() as i32 as f32 * 4.656_613e-10
    }

    /// Uniform in 0..1.
    fn unipolar(&mut self) -> f32 {
        (self.next() >> 8) as f32 * 5.960_464_5e-8
    }
}

// ---------------------------------------------------------------------------
// Pump

/// Beat-locked sidechain pumping: the track ducks on every beat and swells back, like a compressor keyed by a kick.
/// Rate is 1/8 to 8 beats, Depth down to -30 dB, Release how much of the cycle the swell takes (0.1 to 1), Band the
/// full track, everything above the bass or only the bass (split at 160 Hz).
pub(super) struct Pump {
    sweep: Sweep,
    crossover: [OnePole; 2],
    depth: Smooth,
    gain: Smooth,
    release: f32,
    band: usize,
    fresh: bool,
}

impl Pump {
    pub(super) fn new(sample_rate: f32) -> Self {
        Self {
            sweep: Sweep::default(),
            crossover: [OnePole::cutoff(160.0, sample_rate); 2],
            depth: Smooth::time(0.02, sample_rate),
            // The duck's attack: fast but not a click.
            gain: Smooth::time(0.003, sample_rate),
            release: 0.6,
            band: 0,
            fresh: true,
        }
    }

    pub(super) fn reset(&mut self) {
        self.sweep = Sweep::default();
        self.crossover.iter_mut().for_each(|f| f.s = 0.0);
        self.fresh = true;
    }

    pub(super) fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        self.sweep.prepare(beats(p[0], -3, 3), ctx);
        if self.fresh {
            self.fresh = false;
            self.depth.reset(p[1]);
            self.gain.reset(1.0);
        }
        self.depth.target = p[1].clamp(0.0, 1.0);
        self.release = lin(p[2], 0.1, 1.0);
        self.band = step(p[3], 3);
    }

    #[inline]
    pub(super) fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let phase = self.sweep.tick();
        // Held down briefly after the beat, then a recovery that completes `release` of the way through.
        let t = ((phase - 0.02) / self.release).clamp(0.0, 1.0);
        let shaped = 1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t);
        let depth = self.depth.next();
        self.gain.target = db(-30.0 * depth * (1.0 - shaped));
        let g = self.gain.next();
        let mut y = [0.0; 2];
        for c in 0..2 {
            let low = self.crossover[c].lowpass(x[c]);
            let high = x[c] - low;
            y[c] = match self.band {
                1 => low + high * g,
                2 => low * g + high,
                _ => x[c] * g,
            };
        }
        y
    }
}

// ---------------------------------------------------------------------------
// Sweep

/// Around the centre the knob does nothing.
const DEAD_ZONE: f32 = 0.02;

/// Right of centre a resonant band-pass sweeps up through the track (80 Hz to 5 kHz); left of it a transient gate
/// cuts the tails and leaves only the hits. Resonance narrows the band.
pub(super) struct BandSweep {
    sample_rate: f32,
    band: [Svf; 2],
    /// The band-pass's last setting, which keeps running on the gate side.
    coeffs: SvfCoeffs,
    fast: Follower,
    slow: Follower,
    position: Smooth,
    gate: Smooth,
    resonance: f32,
    fresh: bool,
}

impl BandSweep {
    pub(super) fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            band: [Svf::default(); 2],
            coeffs: SvfCoeffs::new(80.0, 0.5, sample_rate),
            fast: Follower::new(0.0005, 0.02, sample_rate),
            slow: Follower::new(0.02, 0.25, sample_rate),
            position: Smooth::time(0.012, sample_rate),
            gate: Smooth::time(0.003, sample_rate),
            resonance: 0.5,
            fresh: true,
        }
    }

    pub(super) fn reset(&mut self) {
        self.band = [Svf::default(); 2];
        self.fast.env = 0.0;
        self.slow.env = 0.0;
        self.fresh = true;
    }

    pub(super) fn prepare(&mut self, p: &Knobs) {
        if self.fresh {
            self.fresh = false;
            self.position.reset(p[0]);
            self.gate.reset(1.0);
        }
        self.position.target = p[0].clamp(0.0, 1.0);
        self.resonance = p[1].clamp(0.0, 1.0);
    }

    #[inline]
    pub(super) fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let offset = self.position.next() - 0.5;
        let amount = ((offset.abs() - DEAD_ZONE) / (0.5 - DEAD_ZONE)).clamp(0.0, 1.0);
        let mono = 0.5 * (x[0].abs() + x[1].abs());
        let fast = self.fast.process(mono);
        let slow = self.slow.process(mono);
        if offset >= 0.0 {
            // Wide to narrow as the knob turns; blended in from dry so leaving the centre is smooth.
            let hz = knob_hz(amount, 80.0, 5000.0);
            let q = 0.5 + amount * (0.8 + 2.5 * self.resonance);
            let c = SvfCoeffs::new(hz, q, self.sample_rate);
            self.coeffs = c;
            let blend = (amount * 6.0).min(1.0);
            self.gate.target = 1.0;
            self.gate.next();
            std::array::from_fn(|ch| {
                // The band output times k has unity gain at its peak.
                let y = self.band[ch].process(&c, x[ch])[1] * c.k;
                x[ch] + (y - x[ch]) * blend
            })
        } else {
            let c = self.coeffs;
            self.band[0].process(&c, x[0]);
            self.band[1].process(&c, x[1]);
            // Open while the fast envelope is above the slow one (a hit), closed on the sustain.
            let ratio = fast / (slow + 1e-6);
            let threshold = 1.0 + 0.4 * amount;
            let open = ((ratio - threshold + 0.25) * 4.0).clamp(0.0, 1.0);
            let floor = 1.0 - amount;
            self.gate.target = floor + (1.0 - floor) * open;
            let g = self.gate.next();
            [x[0] * g, x[1] * g]
        }
    }
}

// ---------------------------------------------------------------------------
// Shimmer

/// A mono delay line in a stretch of the instance's delay memory.
#[derive(Clone, Copy, Default)]
struct Ring {
    start: usize,
    len: usize,
    write: usize,
}

impl Ring {
    /// The next `len` floats from `*at`.
    fn place(at: &mut usize, len: usize) -> Self {
        let r = Self { start: *at, len, write: 0 };
        *at += len;
        r
    }

    #[inline]
    fn push(&mut self, mem: &mut [f32], x: f32) {
        self.write += 1;
        if self.write == self.len {
            self.write = 0;
        }
        mem[self.start + self.write] = x;
    }

    /// The sample written `d` pushes ago (0 is the newest).
    #[inline]
    fn tap(&self, mem: &[f32], d: usize) -> f32 {
        let i = if d <= self.write { self.write - d } else { self.write + self.len - d };
        mem[self.start + i]
    }

    fn capacity(&self) -> f32 {
        (self.len - 4) as f32
    }

    #[inline]
    fn linear(&self, mem: &[f32], delay: f32) -> f32 {
        let d = delay.clamp(0.0, self.capacity());
        let i = d as usize;
        let f = d - i as f32;
        let a = self.tap(mem, i);
        a + (self.tap(mem, i + 1) - a) * f
    }

    /// Four-point Hermite interpolation: flat to about 0.8 of Nyquist and no zipper while the delay glides.
    #[inline]
    fn hermite(&self, mem: &[f32], delay: f32) -> f32 {
        let d = delay.clamp(1.0, self.capacity() - 1.0);
        let i = d as usize;
        let f = d - i as f32;
        let (xm1, x0, x1, x2) = (self.tap(mem, i - 1), self.tap(mem, i), self.tap(mem, i + 1), self.tap(mem, i + 2));
        let c1 = 0.5 * (x1 - xm1);
        let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
        let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
        ((c3 * f + c2) * f + c1) * f + x0
    }
}

/// A pitch shifter with two read heads half a window apart and a raised-cosine crossfade. Latency is one window.
#[derive(Clone, Copy, Default)]
struct Shifter {
    line: Ring,
    window: f32,
    phase: f32,
}

impl Shifter {
    #[inline]
    fn process(&mut self, mem: &mut [f32], x: f32, ratio: f32) -> f32 {
        self.line.push(mem, x);
        // The heads move at `ratio` and the write head at 1, so the delay changes by 1 - ratio a sample.
        self.phase += (1.0 - ratio) / self.window;
        self.phase -= self.phase.floor();
        let p2 = if self.phase + 0.5 >= 1.0 { self.phase - 0.5 } else { self.phase + 0.5 };
        let w1 = 0.5 - 0.5 * (TAU * self.phase).cos();
        w1 * self.line.hermite(mem, 2.0 + self.phase * self.window)
            + (1.0 - w1) * self.line.hermite(mem, 2.0 + p2 * self.window)
    }
}

const LINES: usize = 8;
const STEPS: usize = 4;
const MOD_RATES: [f32; LINES] = [0.13, 0.17, 0.21, 0.27, 0.31, 0.37, 0.41, 0.47];
/// The tank's size (0..1, small room to large hall), fixed for the shimmer.
const SHIMMER_SIZE: f32 = 0.85;
/// Each interval in semitones: an octave, a fifth, an octave and a fifth, an octave down.
const INTERVALS: [f32; 4] = [12.0, 7.0, 19.0, -12.0];
const PRE_DELAY: f32 = 0.03;
const MOD_MS: f32 = 1.4;
const SHIFT_WINDOW: f32 = 0.08;

/// A reverb whose tail is pitch-shifted back into itself, blooming into a rising pad. The reverb is a stereo feedback
/// delay network after Geraint Luff (ADC 2021) and Jot: a four-step Hadamard diffuser into eight lines mixed by a
/// Householder matrix, each with an RT60 decay, damping and a slow chorus. Amount is the shimmer's level, Decay 1 to
/// 30 s, Shimmer how much pitched tail is fed back, Interval its pitch, Tone the tail's brightness (2 to 16 kHz), and
/// Freeze holds the tail and closes the input.
pub(super) struct Shimmer {
    sample_rate: f32,
    diffuse: [[Ring; LINES]; STEPS],
    diffuse_len: [[usize; LINES]; STEPS],
    flip: [[bool; LINES]; STEPS],
    lines: [Ring; LINES],
    damp: [OnePole; LINES],
    low_cut: [OnePole; LINES],
    length: [Smooth; LINES],
    gain: [f32; LINES],
    mod_phase: [f32; LINES],
    pre: [Ring; 2],
    input_cut: [OnePole; 2],
    pre_delay: f32,
    mod_depth: f32,
    rt60: f32,
    freeze: bool,
    shift: [Shifter; 2],
    shimmer_cut: [OnePole; 2],
    amount: Smooth,
    shimmer: Smooth,
    feedback: [f32; 2],
    ratio: f32,
    last_decay: f32,
    last_tone: f32,
    /// Floats of delay memory used.
    size: usize,
    fresh: bool,
}

impl Shimmer {
    pub(super) fn new(sample_rate: f32) -> Self {
        let mut at = 0;
        let mut rnd = Rng(0x5EED_1234);
        let ms = sample_rate * 0.001;
        let mut diffuse = [[Ring::default(); LINES]; STEPS];
        let mut diffuse_len = [[0; LINES]; STEPS];
        let mut flip = [[false; LINES]; STEPS];
        // Diffuser step k spans about 10, 20, 40 and 80 ms: dense early echoes without a flam.
        for s in 0..STEPS {
            let range = 10.0 * (1 << s) as f32;
            for c in 0..LINES {
                let lo = range * c as f32 / LINES as f32;
                let hi = range * (c + 1) as f32 / LINES as f32;
                let len = ((lo + (hi - lo) * rnd.unipolar()) * ms).max(1.0) as usize;
                diffuse_len[s][c] = len;
                diffuse[s][c] = Ring::place(&mut at, len + 2);
                flip[s][c] = rnd.next() & 1 != 0;
            }
        }
        let scale = 0.35 + 1.25 * SHIMMER_SIZE;
        let longest = (200.0 * scale + 2.0 * MOD_MS) * ms;
        let lines = std::array::from_fn(|_| Ring::place(&mut at, longest as usize + 8));
        let pre = std::array::from_fn(|_| Ring::place(&mut at, (PRE_DELAY * sample_rate) as usize + 8));
        let window = SHIFT_WINDOW * sample_rate;
        let shift =
            std::array::from_fn(|_| Shifter { line: Ring::place(&mut at, window as usize + 12), window, phase: 0.0 });
        // Base lengths between 100 and 200 ms, spread in ratio so no two lines share a factor.
        let length = std::array::from_fn(|c| {
            let mut s = Smooth::time(0.25, sample_rate);
            s.reset(100.0 * 2f32.powf(c as f32 / (LINES - 1) as f32) * scale * ms);
            s
        });
        let mut fx = Self {
            sample_rate,
            diffuse,
            diffuse_len,
            flip,
            lines,
            damp: [OnePole::cutoff(8000.0, sample_rate); LINES],
            low_cut: [OnePole::cutoff(180.0, sample_rate); LINES],
            length,
            gain: [0.0; LINES],
            mod_phase: std::array::from_fn(|c| c as f32 / LINES as f32),
            pre,
            input_cut: [OnePole::cutoff(180.0, sample_rate); 2],
            pre_delay: (PRE_DELAY * sample_rate).max(1.0),
            mod_depth: MOD_MS * ms,
            rt60: 6.0,
            freeze: false,
            shift,
            shimmer_cut: [OnePole::cutoff(400.0, sample_rate); 2],
            amount: Smooth::time(0.02, sample_rate),
            shimmer: Smooth::time(0.1, sample_rate),
            feedback: [0.0; 2],
            ratio: 2.0,
            last_decay: -1.0,
            last_tone: -1.0,
            size: at,
            fresh: true,
        };
        fx.update_gains();
        fx
    }

    /// Floats of delay memory it needs at `sample_rate`.
    pub(super) fn size(sample_rate: f32) -> usize {
        Self::new(sample_rate).size
    }

    pub(super) fn reset(&mut self, mem: &mut [f32]) {
        mem[..self.size].fill(0.0);
        let clear = |f: &mut OnePole| f.s = 0.0;
        self.damp
            .iter_mut()
            .chain(&mut self.low_cut)
            .chain(&mut self.input_cut)
            .chain(&mut self.shimmer_cut)
            .for_each(clear);
        self.shift.iter_mut().for_each(|s| s.phase = 0.0);
        self.feedback = [0.0; 2];
        self.fresh = true;
    }

    fn update_gains(&mut self) {
        for c in 0..LINES {
            self.gain[c] =
                if self.freeze { 1.0 } else { 10f32.powf(-3.0 * self.length[c].target / self.sample_rate / self.rt60) };
        }
    }

    pub(super) fn prepare(&mut self, p: &Knobs) {
        if self.fresh {
            self.fresh = false;
            self.amount.reset(p[0]);
            self.shimmer.reset(p[2]);
        }
        let decay = log(p[1], 1.0, 30.0);
        if decay != self.last_decay {
            self.last_decay = decay;
            self.rt60 = decay.max(0.05);
            self.update_gains();
        }
        if p[4] != self.last_tone {
            self.last_tone = p[4];
            let hz = knob_hz(p[4], 2000.0, 16_000.0);
            self.damp.iter_mut().for_each(|f| *f = OnePole { s: f.s, ..OnePole::cutoff(hz, self.sample_rate) });
        }
        let freeze = p[5] >= 0.5;
        if freeze != self.freeze {
            self.freeze = freeze;
            self.update_gains();
        }
        self.amount.target = p[0].clamp(0.0, 1.0);
        self.shimmer.target = p[2].clamp(0.0, 1.0);
        self.ratio = 2f32.powf(INTERVALS[step(p[3], INTERVALS.len())] / 12.0);
    }

    fn hadamard(v: &mut [f32; LINES]) {
        let mut h = 1;
        while h < LINES {
            for i in (0..LINES).step_by(h << 1) {
                for j in i..i + h {
                    let (a, b) = (v[j], v[j + h]);
                    v[j] = a + b;
                    v[j + h] = a - b;
                }
            }
            h <<= 1;
        }
        v.iter_mut().for_each(|x| *x *= 0.353_553_4);
    }

    /// One frame through the tank; returns the wet signal.
    #[inline]
    fn tank(&mut self, mem: &mut [f32], input: [f32; 2]) -> [f32; 2] {
        let input = if self.freeze { [0.0; 2] } else { input };
        let mut d = [0.0; 2];
        for c in 0..2 {
            let x = self.input_cut[c].highpass(input[c]);
            self.pre[c].push(mem, x);
            d[c] = self.pre[c].linear(mem, self.pre_delay);
        }
        let mut v: [f32; LINES] = std::array::from_fn(|c| d[c & 1]);
        for s in 0..STEPS {
            for c in 0..LINES {
                let line = &mut self.diffuse[s][c];
                line.push(mem, v[c]);
                let t = line.tap(mem, self.diffuse_len[s][c]);
                v[c] = if self.flip[s][c] { -t } else { t };
            }
            Self::hadamard(&mut v);
        }
        let mut fb = [0.0; LINES];
        let mut sum = 0.0;
        for c in 0..LINES {
            self.mod_phase[c] += MOD_RATES[c] / self.sample_rate;
            if self.mod_phase[c] >= 1.0 {
                self.mod_phase[c] -= 1.0;
            }
            let wobble = self.mod_depth * (1.0 + (TAU * self.mod_phase[c]).sin());
            let mut y = self.lines[c].hermite(mem, self.length[c].next() + wobble);
            if !self.freeze {
                y = self.damp[c].lowpass(y);
                y = self.low_cut[c].highpass(y);
            }
            fb[c] = y * self.gain[c];
            sum += fb[c];
        }
        // A Householder reflection: energy-preserving, every line feeds every other.
        let h = sum * (2.0 / LINES as f32);
        for c in 0..LINES {
            let x = sanitize(fb[c] - h + v[c]);
            self.lines[c].push(mem, flush(x));
        }
        [
            0.5 * (fb[0] - fb[2] + fb[4] - fb[6] + fb[1] + fb[5]) * 0.6,
            0.5 * (fb[1] - fb[3] + fb[5] - fb[7] + fb[2] + fb[6]) * 0.6,
        ]
    }

    #[inline]
    pub(super) fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        // Under 0.55 the pitched feedback stays clearly below unity.
        let shimmer = 0.55 * self.shimmer.next();
        let wet = self.tank(mem, [x[0] + self.feedback[0] * shimmer, x[1] + self.feedback[1] * shimmer]);
        for c in 0..2 {
            // Pitch the tail and keep the mud out of the feedback.
            let pitched = self.shift[c].process(mem, wet[c], self.ratio);
            self.feedback[c] = sanitize(self.shimmer_cut[c].highpass(pitched));
        }
        let gain = self.amount.next();
        [x[0] + wet[0] * gain, x[1] + wet[1] * gain]
    }
}

// ---------------------------------------------------------------------------
// Tape Stop

/// Longest stop, in seconds.
const TAPE_STOP_MAX_SECONDS: f32 = 8.0;

/// Winds the deck down to a stop like a turntable with the motor off or a tape losing power, synced to the beat.
/// Time is 1/4 to 16 beats, Mix the stop against the live track, Curve from tape (slows evenly) to turntable (holds
/// speed, then drops off), and Quantize starts it on the next beat.
pub(super) struct TapeStop {
    len: usize,
    sweep: Sweep,
    /// Frames recorded since the stop started, and where playback is among them.
    written: usize,
    read: f64,
    elapsed: f64,
    started: bool,
    last_phase: f32,
    stop_frames: f64,
    mix: f32,
    power: f64,
    quantize: bool,
    fresh: bool,
}

impl TapeStop {
    pub(super) fn new(echo_len: usize) -> Self {
        Self {
            len: echo_len,
            sweep: Sweep::default(),
            written: 0,
            read: 0.0,
            elapsed: 0.0,
            started: false,
            last_phase: 0.0,
            stop_frames: 0.0,
            mix: 1.0,
            power: 1.0,
            quantize: true,
            fresh: true,
        }
    }

    pub(super) fn reset(&mut self, mem: &mut [f32]) {
        mem[..2 * self.len].fill(0.0);
        self.sweep = Sweep::default();
        self.written = 0;
        self.read = 0.0;
        self.elapsed = 0.0;
        self.last_phase = 0.0;
        self.fresh = true;
    }

    pub(super) fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        self.sweep.prepare(1.0, ctx);
        self.quantize = p[3] >= 0.5;
        if self.fresh {
            self.fresh = false;
            self.started = !self.quantize;
        }
        self.mix = p[1].clamp(0.0, 1.0);
        self.power = 1.0 + 3.0 * f64::from(p[2].clamp(0.0, 1.0));
        // The ring holds two seconds; playback falls behind by stop / (power + 1), which has to fit.
        let fits = ((self.len - 4) as f64 * (1.0 + self.power)).min(f64::from(TAPE_STOP_MAX_SECONDS * ctx.sample_rate));
        let want = f64::from(beats(p[0], -2, 4) * ctx.beat_seconds * ctx.sample_rate);
        self.stop_frames = want.clamp(256.0, fits);
    }

    #[inline]
    pub(super) fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        let phase = self.sweep.tick();
        if !self.started {
            if phase < self.last_phase {
                self.started = true;
            }
            self.last_phase = phase;
            if !self.started {
                return x;
            }
        }
        let (l, r) = mem[..2 * self.len].split_at_mut(self.len);
        let at = self.written % self.len;
        l[at] = x[0];
        r[at] = x[1];
        self.written += 1;
        let t = (self.elapsed / self.stop_frames).min(1.0);
        // Tape slows evenly; a turntable keeps its inertia, then drops off.
        let speed = (1.0 - t.powf(self.power)).max(0.0);
        // The last stretch fades, so the stop lands on silence and not a frozen value.
        let tail = ((1.0 - t) * 12.0).min(1.0) as f32;
        let last = self.written - 1;
        let index = self.read as usize;
        let frac = (self.read - index as f64) as f32;
        let next = (index + 1).min(last);
        let (a, b) = (index % self.len, next % self.len);
        let y = [(l[a] + (l[b] - l[a]) * frac) * tail, (r[a] + (r[b] - r[a]) * frac) * tail];
        self.read = (self.read + speed).min(last as f64);
        self.elapsed += 1.0;
        [x[0] + (y[0] - x[0]) * self.mix, x[1] + (y[1] - x[1]) * self.mix]
    }
}

// ---------------------------------------------------------------------------
// White Noise

/// Filtered stereo noise for risers and transitions, which can breathe with the track. Amount is its level, Color
/// a low-pass from rumble up (left) or a high-pass to a thin hiss (right), Resonance a whistle at the filter's
/// frequency, Follow how much it follows the track's loudness.
pub(super) struct WhiteNoise {
    sample_rate: f32,
    random: [Rng; 2],
    pink: [[f32; 3]; 2],
    filter: [Svf; 2],
    envelope: Follower,
    amount: Smooth,
    color: Smooth,
    q: f32,
    follow: f32,
    fresh: bool,
}

impl WhiteNoise {
    pub(super) fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            random: [Rng(0x123_4567), Rng(0x765_4321)],
            pink: [[0.0; 3]; 2],
            filter: [Svf::default(); 2],
            envelope: Follower::new(0.002, 0.12, sample_rate),
            amount: Smooth::time(0.02, sample_rate),
            color: Smooth::time(0.03, sample_rate),
            q: 0.707,
            follow: 0.5,
            fresh: true,
        }
    }

    pub(super) fn reset(&mut self) {
        self.pink = [[0.0; 3]; 2];
        self.filter = [Svf::default(); 2];
        self.envelope.env = 0.0;
        self.fresh = true;
    }

    pub(super) fn prepare(&mut self, p: &Knobs) {
        if self.fresh {
            self.fresh = false;
            self.amount.reset(p[0]);
            self.color.reset(p[1]);
        }
        self.amount.target = p[0].clamp(0.0, 1.0);
        self.color.target = p[1].clamp(0.0, 1.0);
        let res = p[2].clamp(0.0, 1.0);
        self.q = 0.707 + 8.0 * res * res;
        self.follow = p[3].clamp(0.0, 1.0);
    }

    #[inline]
    pub(super) fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let amount = self.amount.next();
        let color = self.color.next();
        let env = self.envelope.process(0.5 * (x[0] + x[1]));
        // Scaled so a loud track gives about full level.
        let level = amount * amount * 0.5 * (1.0 + ((env * 2.0).clamp(0.0, 1.0) - 1.0) * self.follow);
        let low_pass = color < 0.5;
        let hz =
            if low_pass { knob_hz(color * 2.0, 80.0, 20_000.0) } else { knob_hz((color - 0.5) * 2.0, 20.0, 12_000.0) };
        let c = SvfCoeffs::new(hz, self.q, self.sample_rate);
        // Resonance raises the peak; this keeps the level usable.
        let norm = 1.0 / (self.q / 0.707).sqrt();
        std::array::from_fn(|ch| {
            // Pink-ish noise (Paul Kellet's economy filter) sounds fuller than white for risers.
            let white = self.random[ch].bipolar();
            let p = &mut self.pink[ch];
            p[0] = 0.99765 * p[0] + white * 0.099_046;
            p[1] = 0.963 * p[1] + white * 0.296_516_4;
            p[2] = 0.57 * p[2] + white * 1.052_691_3;
            let noise = 0.25 * (p[0] + p[1] + p[2] + white * 0.1848);
            let out = self.filter[ch].process(&c, noise);
            x[ch] + if low_pass { out[0] } else { out[2] } * norm * level
        })
    }
}

// ---------------------------------------------------------------------------
// Gain

/// Amplifies by -24 to +24 dB; Clip keeps the result within -1 to 1 with a soft knee.
#[derive(Default)]
pub(super) struct Gain {
    gain: f32,
    target: f32,
    clip: bool,
}

impl Gain {
    /// Turned on, it ramps up from unity.
    pub(super) fn reset(&mut self) {
        self.gain = 1.0;
    }

    pub(super) fn prepare(&mut self, p: &Knobs) {
        self.target = db(lin(p[0], -24.0, 24.0));
        self.clip = p[1] >= 0.5;
    }

    #[inline]
    pub(super) fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        super::glide(&mut self.gain, self.target);
        let y = [x[0] * self.gain, x[1] * self.gain];
        if self.clip {
            [soft(y[0]), soft(y[1])]
        } else {
            y
        }
    }
}

// ---------------------------------------------------------------------------
// Key Comparison

/// The piano note's rate, length and pitch (A4).
const PIANO_RATE: f32 = 48_000.0;
const PIANO_SECONDS: f32 = 1.5;
const PIANO_HZ: f64 = 440.0;
/// The harmonics' levels and how fast each dies away: bright, then mellow.
const HARMONICS: [(f64, f64); 9] = [
    (1.0, 3.0),
    (0.6, 4.5),
    (0.4, 6.0),
    (0.22, 8.0),
    (0.14, 10.0),
    (0.08, 12.0),
    (0.05, 15.0),
    (0.03, 18.0),
    (0.02, 22.0),
];

/// A synthesized piano note at A4, made once and shared by every instance.
fn piano() -> &'static [f32] {
    static PIANO: OnceLock<Box<[f32]>> = OnceLock::new();
    PIANO.get_or_init(|| {
        let n = (PIANO_RATE * PIANO_SECONDS) as usize;
        let fs = f64::from(PIANO_RATE);
        let wave: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 / fs;
                HARMONICS
                    .iter()
                    .enumerate()
                    .map(|(h, (amp, decay))| {
                        amp * (std::f64::consts::TAU * PIANO_HZ * (h + 1) as f64 * t).sin() * (-decay * t).exp()
                    })
                    .sum()
            })
            .collect();
        let peak = wave.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        // Headroom under 1 for the overshoot of pitching.
        let scale = if peak > 1e-9 { 0.88 / peak } else { 1.0 };
        wave.iter().map(|v| (v * scale) as f32).collect()
    })
}

/// Semitones from A for each key, C to the C above.
const KEY_OFFSETS: [i32; 13] = [-9, -8, -7, -6, -5, -4, -3, -2, -1, 0, 1, 2, 3];
/// A single note, a major chord or a minor chord.
const CHORDS: [&[i32]; 3] = [&[0], &[0, 4, 7], &[0, 3, 7]];

/// Plays a piano note every few beats to match by ear against the track's key. Key is C to C, Tuning the A4 it is
/// tuned to (415 to 466 Hz), BPM its rate when Sync is off (60 to 200), Measure how many beats between notes (1 to
/// 8), Sync locks it to the beat grid, Gain is -24 to +3 dB and Chord plays a major or minor triad instead.
pub(super) struct KeyComparison {
    sample: &'static [f32],
    sample_rate: f32,
    /// Where each chord note is in the sample.
    pos: [f64; 3],
    pitch: [f64; 3],
    notes: usize,
    gain: f32,
    measure: u32,
    /// Beats since the last note, and where the beat grid is, when synced.
    beat_count: u32,
    beat: Option<f64>,
    beat_step: f64,
    period: usize,
    since: usize,
    fire: bool,
    fresh: bool,
}

impl KeyComparison {
    pub(super) fn new(sample_rate: f32) -> Self {
        let sample = piano();
        let end = sample.len() as f64;
        Self {
            sample,
            sample_rate,
            pos: [end; 3],
            pitch: [1.0; 3],
            notes: 1,
            gain: 0.0,
            measure: 4,
            beat_count: 0,
            beat: None,
            beat_step: 0.0,
            period: 0,
            since: 0,
            fire: false,
            fresh: true,
        }
    }

    pub(super) fn reset(&mut self) {
        self.pos = [self.sample.len() as f64; 3];
        self.fresh = true;
    }

    pub(super) fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        let key = KEY_OFFSETS[step(p[0], KEY_OFFSETS.len())];
        let tuning = f64::from(lin(p[1], 415.0, 466.0));
        let bpm = f64::from(lin(p[2], 60.0, 200.0));
        self.measure = step(p[3], 8) as u32 + 1;
        let sync = p[4] >= 0.5;
        self.gain = db(lin(p[5], -24.0, 3.0));
        let chord = CHORDS[step(p[6], CHORDS.len())];
        self.notes = chord.len();
        // A chord plays at about the loudness of one note.
        self.gain /= chord.len() as f32;
        let ratio = 2f64.powf(f64::from(key) / 12.0) * tuning / 440.0 * f64::from(PIANO_RATE / self.sample_rate);
        for (k, iv) in chord.iter().enumerate() {
            self.pitch[k] = ratio * 2f64.powf(f64::from(*iv) / 12.0);
        }
        self.beat = if sync { ctx.beat } else { None };
        self.beat_step = 1.0 / f64::from(ctx.beat_seconds * ctx.sample_rate);
        self.period = (f64::from(self.sample_rate) * 60.0 / bpm * f64::from(self.measure)) as usize;
        if self.fresh {
            self.fresh = false;
            match self.beat {
                // Turned on within a quarter beat after one: play at once, as if on it. Else wait for the next.
                Some(b) => {
                    self.fire = b.rem_euclid(1.0) < 0.25;
                    self.beat_count = self.measure - 1;
                }
                None => {
                    self.fire = true;
                    self.since = 0;
                }
            }
        }
    }

    #[inline]
    pub(super) fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut start = std::mem::take(&mut self.fire);
        if let Some(b) = self.beat {
            let next = b + self.beat_step;
            if next.floor() > b.floor() {
                self.beat_count += 1;
                if self.beat_count >= self.measure {
                    self.beat_count = 0;
                    start = true;
                }
            }
            self.beat = Some(next);
        } else {
            self.since += 1;
            if self.period > 0 && self.since >= self.period {
                start = true;
            }
        }
        if start {
            self.pos = [0.0; 3];
            self.since = 0;
        }
        let mut y = 0.0;
        for k in 0..self.notes {
            let at = self.pos[k];
            let i = at as usize;
            if i + 1 < self.sample.len() {
                let f = (at - i as f64) as f32;
                y += self.sample[i] + (self.sample[i + 1] - self.sample[i]) * f;
                self.pos[k] = at + self.pitch[k];
            }
        }
        [x[0] + y * self.gain, x[1] + y * self.gain]
    }
}

// ---------------------------------------------------------------------------
// Auto Filter

/// A rational (Pade 7/6) tanh, within 2e-4 and bounded to -1..1.
#[inline]
fn fast_tanh(x: f32) -> f32 {
    if x <= -4.97 {
        return -1.0;
    }
    if x >= 4.97 {
        return 1.0;
    }
    let x2 = x * x;
    let a = x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2)));
    let b = 135_135.0 + x2 * (62_370.0 + x2 * (3150.0 + x2 * 28.0));
    (a / b).clamp(-1.0, 1.0)
}

/// A four-pole transistor ladder (Zavalishin, "The Art of VA Filter Design", ch. 5): the feedback solved linearly and
/// a tanh in the input stage. Resonance 0..1 is k 0..4; the passband is lifted so bass does not vanish as it rises.
#[derive(Clone, Copy, Default)]
struct MoogLadder {
    s: [f32; 4],
}

impl MoogLadder {
    #[inline]
    fn process(&mut self, x: f32, big_g: f32, k: f32, drive: f32) -> f32 {
        let one_minus = 1.0 - big_g;
        let b = self.s.map(|s| one_minus * s);
        let g2 = big_g * big_g;
        let sigma = g2 * big_g * b[0] + g2 * b[1] + big_g * b[2] + b[3];
        let g4 = g2 * g2;
        let xin = x * (1.0 + 0.5 * k);
        let y4 = (g4 * xin + sigma) / (1.0 + k * g4);
        let mut u = fast_tanh(drive * (xin - k * y4)) / drive;
        for s in &mut self.s {
            let v = (u - *s) * big_g;
            let y = v + *s;
            *s = flush(y + v);
            u = y;
        }
        u
    }
}

/// An analog ladder low-pass that sweeps by itself in time with the beat, or opens with the track's dynamics like an
/// auto-wah. Rate is 1/8 to 32 beats a sweep, Amount its depth, Cutoff the lowest point, Resonance the peak, Shape
/// sine, triangle, ramp up, ramp down, square or envelope, Drive how hard the ladder saturates.
pub(super) struct AutoFilter {
    sample_rate: f32,
    sweep: Sweep,
    ladder: [MoogLadder; 2],
    envelope: Follower,
    amount: Smooth,
    cutoff: Smooth,
    base: f32,
    resonance: f32,
    shape: usize,
    drive: f32,
    fresh: bool,
}

impl AutoFilter {
    pub(super) fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            sweep: Sweep::default(),
            ladder: [MoogLadder::default(); 2],
            envelope: Follower::new(0.004, 0.15, sample_rate),
            amount: Smooth::time(0.02, sample_rate),
            // Rounds square steps and ramp resets.
            cutoff: Smooth::time(0.004, sample_rate),
            base: 0.25,
            resonance: 0.55,
            shape: 0,
            drive: 0.3,
            fresh: true,
        }
    }

    pub(super) fn reset(&mut self) {
        self.sweep = Sweep::default();
        self.ladder = [MoogLadder::default(); 2];
        self.envelope.env = 0.0;
        self.fresh = true;
    }

    pub(super) fn prepare(&mut self, p: &Knobs, ctx: Ctx) {
        self.sweep.prepare(beats(p[0], -3, 5), ctx);
        self.base = p[2].clamp(0.0, 1.0);
        if self.fresh {
            self.fresh = false;
            self.amount.reset(p[1]);
            self.cutoff.reset(self.base);
        }
        self.amount.target = p[1].clamp(0.0, 1.0);
        self.resonance = p[3].clamp(0.0, 1.0);
        self.shape = step(p[4], 6);
        self.drive = p[5].clamp(0.0, 1.0);
    }

    #[inline]
    pub(super) fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let phase = self.sweep.tick();
        let env = self.envelope.process(0.5 * (x[0] + x[1]));
        let m = match self.shape {
            1 => {
                if phase < 0.5 {
                    2.0 * phase
                } else {
                    2.0 - 2.0 * phase
                }
            }
            2 => phase,
            3 => 1.0 - phase,
            4 => smooth_square(phase, 0.02),
            5 => (env * 3.0).clamp(0.0, 1.0),
            _ => 0.5 - 0.5 * (TAU * phase).cos(),
        };
        let amount = self.amount.next();
        // At no amount it rests fully open; amount pulls it down to the cutoff knob and adds the sweep.
        let position = 1.0 + (self.base + (1.0 - self.base) * m - 1.0) * amount;
        self.cutoff.target = position;
        let hz = knob_hz(self.cutoff.next(), 60.0, 0.47 * self.sample_rate);
        let g = prewarp(hz, self.sample_rate);
        let big_g = g / (1.0 + g);
        let k = 4.0 * (self.resonance * (amount * 3.0).min(1.0)) * 0.985;
        // 0.3 is nearly clean, up to 3.3 saturates hard; it follows amount so a closed effect is clean.
        let drive = 0.3 + 3.0 * self.drive * amount;
        let y = [self.ladder[0].process(x[0], big_g, k, drive), self.ladder[1].process(x[1], big_g, k, drive)];
        // A four-pole low-pass dulls the top octave even fully open, so the first stretch fades in from dry.
        let wet = (amount * 5.0).min(1.0);
        [x[0] + (y[0] - x[0]) * wet, x[1] + (y[1] - x[1]) * wet]
    }
}

/// A square wave 0..1 with raised-cosine edges `edge` of a cycle long, so it never clicks.
fn smooth_square(phase: f32, edge: f32) -> f32 {
    let e = edge.clamp(0.002, 0.25);
    if phase < e {
        0.5 - 0.5 * (PI * phase / e).cos()
    } else if phase < 0.5 {
        1.0
    } else if phase < 0.5 + e {
        0.5 + 0.5 * (PI * (phase - 0.5) / e).cos()
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;
    const CTX: Ctx = Ctx { sample_rate: SR, beat_seconds: 0.5, beat: None };

    fn knobs(v: &[f32]) -> Knobs {
        let mut k = [0.0; MAX_PARAMETERS];
        k[..v.len()].copy_from_slice(v);
        k
    }

    fn sine(i: usize, hz: f32) -> [f32; 2] {
        let v = 0.5 * (TAU * hz * i as f32 / SR).sin();
        [v, v]
    }

    fn impulse(i: usize) -> [f32; 2] {
        if i == 0 {
            [1.0, 1.0]
        } else {
            [0.0; 2]
        }
    }

    /// Runs `n` frames, checking every output is finite and sane, and returns them.
    fn run(n: usize, mut fx: impl FnMut(usize) -> [f32; 2]) -> Vec<[f32; 2]> {
        (0..n)
            .map(|i| {
                let y = fx(i);
                assert!(y.iter().all(|v| v.is_finite() && v.abs() < 16.0), "frame {i}: {y:?}");
                y
            })
            .collect()
    }

    fn rms(y: &[[f32; 2]]) -> f32 {
        (y.iter().map(|f| f[0] * f[0]).sum::<f32>() / y.len() as f32).sqrt()
    }

    #[test]
    fn gain_scales_and_clips() {
        let mut g = Gain::default();
        g.reset();
        g.prepare(&knobs(&[1.0, 0.0]));
        let y = run(48_000, |i| g.process(if i < 47_999 { [0.0; 2] } else { [0.01, 0.01] }));
        assert!((y[47_999][0] / 0.01 - db(24.0)).abs() < 0.01);
        g.prepare(&knobs(&[1.0, 1.0]));
        let y = run(1000, |i| g.process(sine(i, 440.0)));
        assert!(y.iter().all(|f| f[0].abs() <= 1.0));
        // Unity at the centre: no latency, no change.
        g.prepare(&knobs(&[0.5, 0.0]));
        run(48_000, |_| g.process([0.0; 2]));
        let y = g.process([0.3, -0.2]);
        assert!((y[0] - 0.3).abs() < 1e-4 && (y[1] + 0.2).abs() < 1e-4, "{y:?}");
    }

    #[test]
    fn pump_ducks_on_the_beat() {
        let mut p = Pump::new(SR);
        p.prepare(&knobs(&[0.5, 1.0, 0.5556, 0.0]), CTX);
        let y = run(48_000, |i| p.process(sine(i, 200.0)));
        // A beat is 24000 frames: just after it the level is far down, late in the beat back near full.
        let early = rms(&y[24_400..25_400]);
        let late = rms(&y[45_000..47_000]);
        assert!(early < late * 0.2, "early {early} late {late}");
        let mut p = Pump::new(SR);
        p.prepare(&knobs(&[0.5, 0.0, 0.5, 0.0]), CTX);
        let y = run(4800, |i| p.process(sine(i, 200.0)));
        assert!((rms(&y) - 0.5 / 2f32.sqrt()).abs() < 0.01);
    }

    #[test]
    fn sweep_is_transparent_in_the_middle_and_filters_off_it() {
        let mut s = BandSweep::new(SR);
        s.prepare(&knobs(&[0.5, 0.5]));
        let y = run(4800, |i| s.process(impulse(i)));
        assert_eq!(y[0], [1.0, 1.0]);
        assert!(y[1..].iter().all(|f| f[0] == 0.0));
        // Fully right the band sits at 5 kHz: a 100 Hz tone all but goes.
        let mut s = BandSweep::new(SR);
        s.prepare(&knobs(&[1.0, 0.5]));
        let y = run(9600, |i| s.process(sine(i, 100.0)));
        assert!(rms(&y[4800..]) < 0.05, "{}", rms(&y[4800..]));
    }

    #[test]
    fn shimmer_rings_on_and_freezes() {
        let mut mem = vec![0.0; Shimmer::size(SR)];
        let mut s = Box::new(Shimmer::new(SR));
        s.reset(&mut mem);
        s.prepare(&knobs(&[1.0, 0.5268, 0.5, 0.0, 0.6, 0.0]));
        let y = run(48_000, |i| s.process(&mut mem, impulse(i)));
        // The dry impulse comes straight through: no latency on the dry path.
        assert_eq!(y[0][0], 1.0);
        let tail = rms(&y[24_000..]);
        assert!(tail > 1e-4, "tail {tail}");
        // Frozen, the tail holds instead of decaying.
        s.prepare(&knobs(&[1.0, 0.5268, 0.0, 0.0, 0.6, 1.0]));
        let a = rms(&run(24_000, |_| s.process(&mut mem, [0.0; 2])));
        let b = rms(&run(24_000, |_| s.process(&mut mem, [0.0; 2])));
        assert!(b > a * 0.7, "frozen {a} then {b}");
    }

    #[test]
    fn tape_stop_slows_to_silence() {
        let len = 96_000;
        let mut mem = vec![0.0; 2 * len];
        let mut t = TapeStop::new(len);
        t.reset(&mut mem);
        // A quarter beat, unquantized: stops within 6000 frames.
        t.prepare(&knobs(&[0.0, 1.0, 0.6, 0.0]), CTX);
        let y = run(12_000, |i| t.process(&mut mem, sine(i, 440.0)));
        assert!(rms(&y[..600]) > 0.2);
        assert!(rms(&y[7000..]) < 1e-6);
        // Mix at 0 is the live track.
        let mut t = TapeStop::new(len);
        t.reset(&mut mem);
        t.prepare(&knobs(&[0.0, 0.0, 0.6, 0.0]), CTX);
        assert_eq!(t.process(&mut mem, [0.25, 0.5]), [0.25, 0.5]);
    }

    #[test]
    fn white_noise_adds_only_noise() {
        let mut w = WhiteNoise::new(SR);
        w.prepare(&knobs(&[0.0, 0.5, 0.3, 0.5]));
        let y = run(4800, |i| w.process(sine(i, 440.0)));
        assert!(y.iter().enumerate().all(|(i, f)| *f == sine(i, 440.0)));
        let mut w = WhiteNoise::new(SR);
        w.prepare(&knobs(&[1.0, 0.5, 1.0, 0.0]));
        let y = run(48_000, |_| w.process([0.0; 2]));
        let r = rms(&y);
        assert!(r > 0.01 && r < 1.0, "{r}");
        assert!(y.iter().any(|f| f[0] != f[1]), "left and right are separate noise");
    }

    #[test]
    fn key_comparison_plays_a_note_at_its_pitch() {
        let mut k = KeyComparison::new(SR);
        // A (offset 0), 440 Hz, single note, 0 dB.
        k.prepare(&knobs(&[0.75, (440.0 - 415.0) / 51.0, 0.5, 0.0, 0.0, 24.0 / 27.0, 0.0]), CTX);
        let y = run(24_000, |_| k.process([0.0; 2]));
        assert!(y[100][0].abs() > 0.0, "sounds at once");
        // Count zero crossings over a quarter second: about 110 for 440 Hz.
        let crossings = y[1000..13_000].windows(2).filter(|w| (w[0][0] < 0.0) != (w[1][0] < 0.0)).count();
        assert!((crossings as i32 - 220).abs() <= 6, "{crossings} crossings");
    }

    #[test]
    fn auto_filter_rests_open_and_closes_with_amount() {
        let mut a = AutoFilter::new(SR);
        a.prepare(&knobs(&[0.625, 0.0, 0.25, 0.55, 0.0, 0.3]), CTX);
        let y = run(4800, |i| a.process(sine(i, 5000.0)));
        assert!(y.iter().enumerate().all(|(i, f)| *f == sine(i, 5000.0)));
        // A slow ramp up starts low: the cutoff sits near the cutoff knob, about 200 Hz.
        let mut a = AutoFilter::new(SR);
        a.prepare(&knobs(&[1.0, 1.0, 0.25, 0.0, 0.4, 0.0]), CTX);
        let y = run(48_000, |i| a.process(sine(i, 5000.0)));
        assert!(rms(&y[30_000..40_000]) < 0.01, "{}", rms(&y[30_000..40_000]));
    }
}
