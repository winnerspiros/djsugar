//! Effects on pitch: a shifter with a harmony, correction to a key, a frequency shifter and a tuner.

use djsugar_stretch::Stretch;

use super::kit::{Glide, Late, Line, Pair, Quadrature, bend, blend, mix};
use super::{Block, Effect, MOST, store};
use crate::dsp::{Biquad, Shape, coef, fast_sin};
use crate::param::{Desc, desc};

pub const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// How far `x`'s first `window` frames are from those `by` later, eight sums side by side.
fn differ(x: &[f32], window: usize, by: usize) -> f32 {
    let mut sums = [0.0f32; 8];
    for (a, b) in x[..window].as_chunks::<8>().0.iter().zip(x[by..].as_chunks::<8>().0) {
        for i in 0..8 {
            let d = a[i] - b[i];
            sums[i] += d * d;
        }
    }
    sums.iter().sum()
}

/// Hears the pitch of a single voice (after YIN: the shift at which a sound differs least from itself), at a quarter
/// of the rate first and then to a fraction of a frame.
#[derive(Debug)]
struct Ear {
    rate: f32,
    /// Frames to each one kept in `thin`.
    every: usize,
    low: Biquad,
    /// The newest sound at the full rate and thinned out, the oldest first.
    full: Vec<f32>,
    thin: Vec<f32>,
    /// Frames until the next one kept, and kept ones until the next look.
    skip: usize,
    wait: usize,
    /// Kept frames between two looks: more for a low voice, which changes slower and takes longer to hear.
    look: usize,
    /// The longest and shortest period in thinned frames.
    longest: usize,
    shortest: usize,
    window: usize,
    apart: Vec<f32>,
    /// The period in frames; 0 when no pitch is heard.
    period: f32,
    /// Looks so far, for one who wants to know when a new one came.
    looks: u32,
}

impl Ear {
    const FINE: usize = 1024;

    fn new(rate: f32, lowest: f32) -> Self {
        let every = (rate / 12_000.0).round().max(1.0) as usize;
        let thin = rate / every as f32;
        let longest = (thin / lowest).ceil() as usize + 2;
        let window = (longest * 3 / 2).next_multiple_of(8);
        let mut low = Biquad::default();
        low.set(Shape::LowPass, 2500.0, 0.707, 0.0, rate);
        Self {
            rate,
            every,
            low,
            full: vec![0.0; Self::FINE + (longest + 2) * every],
            thin: vec![0.0; window + longest + 1],
            skip: 0,
            wait: longest / 2,
            look: (longest / 2).max(64),
            longest,
            shortest: (thin / 1300.0) as usize,
            window,
            apart: vec![0.0; longest + 1],
            period: 0.0,
            looks: 0,
        }
    }

    /// Takes a block and gives the period now, in frames; 0 for no pitch.
    fn hear(&mut self, x: &[f32]) -> f32 {
        let n = x.len();
        self.full.copy_within(n.., 0);
        let at = self.full.len() - n;
        self.full[at..].copy_from_slice(x);
        let (mut kept, mut few) = ([0.0; MOST], 0);
        for v in x {
            let v = self.low.run(0, *v);
            if self.skip == 0 {
                (kept[few], self.skip) = (v, self.every);
                few += 1;
            }
            self.skip -= 1;
        }
        self.thin.copy_within(few.., 0);
        let at = self.thin.len() - few;
        self.thin[at..].copy_from_slice(&kept[..few]);
        self.wait = self.wait.saturating_sub(few);
        if self.wait == 0 {
            self.wait = self.look;
            self.period = self.look().unwrap_or(0.0);
            self.looks = self.looks.wrapping_add(1);
        }
        self.period
    }

    fn look(&mut self) -> Option<f32> {
        if self.thin.iter().map(|v| v * v).sum::<f32>() < 1e-6 * self.thin.len() as f32 {
            return None;
        }
        // How far the sound is from itself a period later, against the average over every shorter one.
        let mut sum = 0.0;
        self.apart[0] = 1.0;
        for t in 1..=self.longest {
            let d = differ(&self.thin, self.window, t);
            sum += d;
            self.apart[t] = d * t as f32 / sum.max(1e-12);
        }
        let first = (self.shortest..self.longest).find(|&t| self.apart[t] < 0.15)?;
        let coarse = (first..self.longest).find(|&t| self.apart[t + 1] >= self.apart[t])?;
        // The frames around it at the full rate, and the bottom of the curve through the lowest three.
        let from = (coarse * self.every).saturating_sub(self.every).max(2);
        let at = |t: usize| differ(&self.full[self.full.len() - Self::FINE - t..], Self::FINE, t);
        let best = (from..=coarse * self.every + self.every).map(|t| (t, at(t))).min_by(|a, b| a.1.total_cmp(&b.1))?;
        let (a, b, c) = (at(best.0 - 1), best.1, at(best.0 + 1));
        let bottom = a - 2.0 * b + c;
        Some(best.0 as f32 + if bottom > 0.0 { (0.5 * (a - c) / bottom).clamp(-1.0, 1.0) } else { 0.0 })
    }

    /// The MIDI key of the pitch heard, its cents as the fraction; 0 for none.
    fn key(&self, a4: f32) -> f32 {
        if self.period > 0.0 { 69.0 + 12.0 * (self.rate / self.period / a4).log2() } else { 0.0 }
    }

    fn clear(&mut self) {
        self.full.fill(0.0);
        self.thin.fill(0.0);
        self.low.reset();
        self.period = 0.0;
    }
}

pub const TUNER_PARAMS: [Desc; 2] = [desc("A is", 415.0, 466.0, 440.0), desc("Mute", 0.0, 1.0, 0.0)];

/// Tells the note played, down to 30 Hz, and lets the sound by.
#[derive(Debug)]
pub struct Tuner {
    p: [f32; 2],
    ear: Ear,
    level: Glide,
}

impl Tuner {
    pub fn new(rate: f32) -> Self {
        Self { p: TUNER_PARAMS.map(|d| d.default), ear: Ear::new(rate, 30.0), level: Glide::default() }
    }
}

/// Both sides as one.
fn middle(b: &Block<'_>) -> [f32; MOST] {
    let mut m = [0.0; MOST];
    for (m, (l, r)) in m.iter_mut().zip(b.left.iter().zip(b.right.iter())) {
        *m = 0.5 * (l + r);
    }
    m
}

impl Effect for Tuner {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &TUNER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        self.ear.hear(&middle(&b)[..n]);
        let level = self.level.to(if self.p[1] >= 0.5 { 0.0 } else { 1.0 }, n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right).enumerate() {
            *l *= level.at(i);
            *r *= level.at(i);
        }
    }

    fn reset(&mut self) {
        self.ear.clear();
    }

    fn pitch(&self) -> f32 {
        self.ear.key(self.p[0])
    }
}

pub const TUNE_PARAMS: [Desc; 7] = [
    desc("Key", 0.0, 11.0, 0.0),
    desc("Scale", 0.0, 9.0, 0.0),
    desc("Speed", 0.0, 400.0, 25.0),
    desc("Amount", 0.0, 1.0, 1.0),
    desc("Semitones", -12.0, 12.0, 0.0),
    desc("Formant", -6.0, 6.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

pub const TUNE_SCALES: [&str; 10] = [
    "Every note",
    "Major",
    "Minor",
    "Harmonic minor",
    "Dorian",
    "Mixolydian",
    "Phrygian",
    "Major pentatonic",
    "Minor pentatonic",
    "Blues",
];

/// The notes of each scale, a bit for each semitone over the key.
pub(super) const IN_SCALE: [u16; 10] = [
    0b1111_1111_1111,
    0b1010_1011_0101,
    0b0101_1010_1101,
    0b1001_1010_1101,
    0b0110_1010_1101,
    0b0110_1011_0101,
    0b0101_1010_1011,
    0b0010_1001_0101,
    0b0100_1010_1001,
    0b0100_1110_1001,
];

/// The note of the scale nearest `key`, staying on `held` until another is clearly nearer.
pub(super) fn nearest(key: f32, root: i32, scale: u16, held: f32) -> f32 {
    let here = key.round() as i32;
    let far = |k: i32| (k as f32 - key).abs() - if k as f32 == held { 0.2 } else { 0.0 };
    (here - 6..=here + 6)
        .filter(|k| scale >> (k - root).rem_euclid(12) & 1 == 1)
        .min_by(|a, b| far(*a).total_cmp(&far(*b)))
        .map_or(key, |k| k as f32)
}

/// Brings a voice onto the notes of a key, hard or gently. It lays the voice's own periods closer together or further
/// apart, so its character stays; Formant changes that on its own.
#[derive(Debug)]
pub struct Tune {
    rate: f32,
    p: [f32; 7],
    ear: Ear,
    line: Line,
    /// Finished sound not yet played, by frame.
    out: Vec<Pair>,
    dry: Late,
    /// Frames taken so far.
    now: u64,
    /// The frame the next grain is centred on, and the one its sound comes from, in and out counted alike.
    next: f64,
    mark: f64,
    /// Semitones added to what is sung, and the note held on to.
    bent: f32,
    held: f32,
    late: usize,
    /// The period the voice had at each of the last frames, as far as the ear has told: up to frame `known`, where
    /// it was `last`, by its look number `seen`.
    periods: Vec<f32>,
    known: u64,
    last: f32,
    seen: u32,
    wet: Glide,
}

impl Tune {
    /// The lowest voice followed, in Hz.
    const LOWEST: f32 = 75.0;

    pub fn new(rate: f32) -> Self {
        let longest = rate / Self::LOWEST;
        // A grain reaches a period either side of its middle, at most half as fast again.
        let late = (longest * 3.1) as usize + 2 * MOST;
        Self {
            rate,
            p: TUNE_PARAMS.map(|d| d.default),
            ear: Ear::new(rate, Self::LOWEST),
            line: Line::new(late * 2),
            out: vec![[0.0; 2]; (late * 2).next_power_of_two()],
            dry: Late::new(late),
            now: 0,
            next: 0.0,
            mark: 0.0,
            bent: 0.0,
            held: 0.0,
            late,
            periods: vec![0.0; (late * 2).next_power_of_two()],
            known: 0,
            last: 0.0,
            seen: 0,
            wet: Glide::default(),
        }
    }

    /// Lays one grain of the sound around `mark` at `next`.
    fn lay(&mut self, period: f32, gain: f32, speed: f32) {
        let mask = self.out.len() - 1;
        let from = (self.next - f64::from(period)).ceil();
        let count = (2.0 * period) as usize;
        for i in 0..count {
            let at = from + i as f64;
            let t = (at - self.next) as f32;
            // A raised cosine: at the sound's own pitch, grains add up to just what went in.
            let w = (0.5 + 0.5 * fast_sin(0.25 + 0.5 * t / period)) * gain;
            let back = (self.now as f64 - 1.0 - self.mark) as f32 - t * speed;
            let o = &mut self.out[at as usize & mask];
            o[0] += self.line.read(0, back) * w;
            o[1] += self.line.read(1, back) * w;
        }
    }
}

impl Effect for Tune {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &TUNE_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [root, scale, speed, amount, shift, formant, wet] = self.p;
        let newest = self.ear.hear(&middle(&b)[..n]);
        for (l, r) in b.left.iter().zip(b.right.iter()) {
            self.line.push([*l, *r]);
        }
        self.now += n as u64;
        let mask = self.periods.len() - 1;
        if self.ear.looks != self.seen {
            // A look tells of the middle of what it looked at; between two looks the pitch went the straight way.
            let middle = self.now.saturating_sub((Ear::FINE / 2) as u64 + (0.5 * newest) as u64);
            let frames = middle.saturating_sub(self.known).min(mask as u64);
            let steady = newest > 0.0 && self.last > 0.0;
            for k in 1..=frames {
                let part = if steady { k as f32 / frames as f32 } else { 1.0 };
                self.periods[(self.known + k) as usize & mask] = self.last + (newest - self.last) * part;
            }
            (self.known, self.last, self.seen) = (self.known + frames, newest, self.ear.looks);
        }
        // The pitch as it was where the next grains are cut from, not as it has become since: a voice that sways
        // is corrected by what it sang, and held still.
        let cut = self.now.saturating_sub((self.late as f32 - self.rate / Self::LOWEST) as u64);
        let heard = self.periods[cut.min(self.known) as usize & mask];
        let want = if heard > 0.0 {
            let key = 69.0 + 12.0 * (self.rate / heard / 440.0).log2();
            self.held = nearest(key, root.round() as i32, IN_SCALE[scale.round() as usize], self.held);
            (self.held - key) * amount
        } else {
            0.0
        };
        self.bent = want + (self.bent - want) * coef(speed, self.rate).powi(n as i32);
        // Hiss has no period of its own: it goes by in short even grains, as it came.
        let period = if heard > 0.0 { heard } else { 0.005 * self.rate };
        let moved = if heard > 0.0 { self.bent + shift } else { 0.0 };
        let (up, body) = ((moved / 12.0).exp2().clamp(0.4, 2.5), (formant / 12.0).exp2());
        // Every grain that starts before this block's last frame leaves for the ear.
        let played = self.now as f64 + f64::from(self.rate / Self::LOWEST) + 1.0;
        while self.next < played {
            let source = self.next - self.late as f64;
            if moved == 0.0 && formant == 0.0 {
                self.mark = source;
            } else {
                // Whole periods from the last grain's, to the nearest one.
                let steps = ((source - self.mark) / f64::from(period)).round();
                self.mark += steps * f64::from(period);
            }
            self.lay(period, if up > 1.0 { up.recip() } else { 1.0 }, body);
            self.next += f64::from(period / up);
        }
        let mask = self.out.len() - 1;
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        let start = self.now - n as u64;
        for i in 0..n {
            let o = std::mem::take(&mut self.out[(start + i as u64) as usize & mask]);
            (b.left[i], b.right[i]) = (o[0], o[1]);
        }
        let wet = self.wet.to(wet, n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
    }

    fn reset(&mut self) {
        self.ear.clear();
        self.line.clear();
        self.out.fill([0.0; 2]);
        self.dry.clear();
        self.periods.fill(0.0);
        (self.known, self.last, self.seen) = (0, 0.0, self.ear.looks);
        (self.now, self.next, self.mark, self.bent, self.held) = (0, 0.0, 0.0, 0.0, 0.0);
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        2 * self.late
    }

    fn pitch(&self) -> f32 {
        self.ear.key(440.0)
    }
}

pub const PITCH_PARAMS: [Desc; 5] = [
    desc("Semitones", -24.0, 24.0, 0.0),
    desc("Cents", -100.0, 100.0, 0.0),
    desc("Harmony semitones", -24.0, 24.0, 7.0),
    desc("Harmony", 0.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// One voice at another pitch, rested while it is not heard.
struct Voice {
    stretch: Stretch,
    level: Glide,
    rests: bool,
}

impl std::fmt::Debug for Voice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Voice").field("level", &self.level).field("rests", &self.rests).finish_non_exhaustive()
    }
}

impl Voice {
    /// Adds the block `x` (both sides in turn), moved by `semitones`, to `out`.
    fn run(&mut self, x: &[f32], semitones: f32, level: f32, out: &mut [[f32; MOST]; 2]) {
        let n = x.len() / 2;
        let ramp = self.level.to(level, n);
        if ramp.is_silent() {
            if !self.rests {
                self.rests = true;
                self.stretch.reset();
            }
            return;
        }
        self.rests = false;
        self.stretch.set_transpose_factor_semitones(semitones, None);
        let mut y = [0.0; 2 * MOST];
        self.stretch.process(x, &mut y[..2 * n]);
        for (i, y) in y.as_chunks::<2>().0.iter().enumerate().take(n) {
            out[0][i] += y[0] * ramp.at(i);
            out[1][i] += y[1] * ramp.at(i);
        }
    }
}

/// Any sound, chords too, at another pitch, with a second one beside it for harmonies.
#[derive(Debug)]
pub struct PitchShift {
    p: [f32; 5],
    voices: [Voice; 2],
    dry: Late,
    late: usize,
    /// How much is the sound itself, for no shift at all.
    plain: Glide,
    wet: Glide,
}

impl PitchShift {
    pub fn new(rate: f32) -> Self {
        // Long enough to tell a bass's overtones apart, looked at four times over.
        let block = ((rate * 0.0427) as usize).next_multiple_of(4);
        let voices = [0, 1].map(|_| {
            let stretch = Stretch::new(2, block, block / 4);
            Voice { stretch, level: Glide::default(), rests: true }
        });
        let late = voices[0].stretch.input_latency() + voices[0].stretch.output_latency();
        Self {
            p: PITCH_PARAMS.map(|d| d.default),
            voices,
            dry: Late::new(late),
            late,
            plain: Glide::default(),
            wet: Glide::default(),
        }
    }
}

impl Effect for PitchShift {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &PITCH_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [semitones, cents, second, harmony, wet] = self.p;
        let shift = semitones + cents * 0.01;
        let mut x = [0.0; 2 * MOST];
        for (x, (l, r)) in x.as_chunks_mut::<2>().0.iter_mut().zip(b.left.iter().zip(b.right.iter())) {
            *x = [*l, *r];
        }
        let mut out = [[0.0; MOST]; 2];
        let still = shift == 0.0;
        self.voices[0].run(&x[..2 * n], shift, if still { 0.0 } else { 1.0 }, &mut out);
        self.voices[1].run(&x[..2 * n], second, harmony, &mut out);
        let (plain, wet) = (self.plain.to(if still { 1.0 } else { 0.0 }, n), self.wet.to(wet, n));
        for (ch, x) in [b.left, b.right].into_iter().enumerate() {
            let mut dry = [0.0; MOST];
            self.dry.run(ch, x, &mut dry);
            for (i, x) in x.iter_mut().enumerate() {
                *x = mix(dry[i], out[ch][i] + dry[i] * plain.at(i), wet.at(i));
            }
        }
    }

    fn reset(&mut self) {
        self.voices.iter_mut().for_each(|v| v.stretch.reset());
        self.dry.clear();
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        2 * self.late
    }
}

pub const SHIFT_PARAMS: [Desc; 6] = [
    desc("Shift", -2000.0, 2000.0, 80.0),
    desc("Fine", -20.0, 20.0, 0.0),
    desc("Does", 0.0, 2.0, 0.0),
    desc("Feedback", 0.0, 0.95, 0.0),
    desc("Time", 2.0, 1000.0, 120.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

pub const SHIFT_DOES: [&str; 3] = ["Shift", "Shift sides apart", "Ring"];

/// Every frequency moved by the same number of Hz, which turns harmony into metal; a little of it with feedback makes
/// echoes that climb for ever. Ring keeps both the sum and the difference.
#[derive(Debug)]
pub struct FreqShift {
    rate: f32,
    p: [f32; 6],
    turn: [Quadrature; 2],
    phase: f32,
    hz: Glide,
    line: Line,
    time: Glide,
    wet: Glide,
}

impl FreqShift {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: SHIFT_PARAMS.map(|d| d.default),
            turn: [Quadrature::default(); 2],
            phase: 0.0,
            hz: Glide::default(),
            line: Line::new(rate as usize + 8),
            time: Glide::default(),
            wet: Glide::default(),
        }
    }
}

impl Effect for FreqShift {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &SHIFT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [shift, fine, does, feedback, time, wet] = self.p;
        let (does, wet) = (does.round() as u32, self.wet.to(wet, n));
        let hz = self.hz.to((shift + fine) / self.rate, n);
        let time = self.time.to(time * 0.001 * self.rate, n);
        let back = if does == 1 { -1.0 } else { 1.0 };
        for i in 0..n {
            self.phase += hz.at(i);
            self.phase -= self.phase.floor();
            let (sin, cos) = (fast_sin(self.phase), fast_sin(self.phase + 0.25));
            let x = [b.left[i], b.right[i]];
            let mut y = [0.0; 2];
            for c in 0..2 {
                let echo = if feedback > 0.0 { bend(self.line.read(c, time.at(i)) * feedback) } else { 0.0 };
                let (re, im) = self.turn[c].run(x[c] + echo);
                y[c] = match (does, c) {
                    (2, _) => re * cos * std::f32::consts::SQRT_2,
                    (_, 0) => re * cos + im * sin,
                    _ => re * cos + im * sin * back,
                };
            }
            self.line.push(y);
            (b.left[i], b.right[i]) = (mix(x[0], y[0], wet.at(i)), mix(x[1], y[1], wet.at(i)));
        }
    }

    fn reset(&mut self) {
        self.turn = [Quadrature::default(); 2];
        self.line.clear();
        self.phase = 0.0;
    }

    fn tail(&self) -> usize {
        let passes = 1.0 + 3.0 / -self.p[3].max(1e-3).log10();
        (passes * self.p[4] * 0.001 * self.rate) as usize + 4800
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A voice: a buzz at `hz` through a resonance near 900 Hz.
    fn voice(hz: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / RATE;
                (1..=12)
                    .map(|k| {
                        let f = hz * k as f32;
                        let loud = 1.0 / (1.0 + ((f - 900.0) / 300.0).powi(2)) + 0.15;
                        (std::f32::consts::TAU * (f * t).fract()).sin() * loud * 0.12
                    })
                    .sum()
            })
            .collect()
    }

    fn key(hz: f32) -> f32 {
        69.0 + 12.0 * (hz / 440.0).log2()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_tuner_hears_notes_within_two_cents() {
        for hz in [41.2, 82.4, 196.0, 440.0, 987.8] {
            let mut t = made(EffectKind::Tuner, &[]);
            let x = voice(hz, 24_000);
            let out = through(t.as_mut(), &x).0;
            assert!((t.pitch() - key(hz)).abs() < 0.02, "{hz}: {} for {}", t.pitch(), key(hz));
            assert_eq!(out, x);
        }
        let mut t = made(EffectKind::Tuner, &[(1, 1.0)]);
        let mut noise = crate::dsp::Noise::default();
        let hiss: Vec<f32> = (0..24_000).map(|_| noise.white() * 0.3).collect();
        let out = through(t.as_mut(), &hiss).0;
        assert!(t.pitch() == 0.0 && out[23_000] == 0.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_flat_voice_is_brought_onto_its_note_and_keeps_its_formant() {
        // 40 cents under A3, in every key and as C major's nearest.
        let sung = 220.0 * (-0.4f32 / 12.0).exp2();
        for scale in [0.0, 1.0] {
            let mut t = made(EffectKind::Tune, &[(1, scale), (2, 0.0)]);
            let out = through(t.as_mut(), &voice(sung, 48_000)).0;
            let mut ear = made(EffectKind::Tuner, &[]);
            let _ = through(ear.as_mut(), &out[24_000..]);
            assert!((ear.pitch() - 57.0).abs() < 0.05, "{}", ear.pitch());
            assert!((t.pitch() - 56.6).abs() < 0.03);
            // Its fourth overtone still stands over its second, as 900 Hz makes it.
            assert!(level_at(&out[24_000..], 880.0) > 2.0 * level_at(&out[24_000..], 440.0));
        }
        let mut gentle = made(EffectKind::Tune, &[(2, 0.0), (3, 0.5)]);
        let out = through(gentle.as_mut(), &voice(sung, 48_000)).0;
        let mut ear = made(EffectKind::Tuner, &[]);
        let _ = through(ear.as_mut(), &out[24_000..]);
        assert!((ear.pitch() - 56.8).abs() < 0.05, "halfway: {}", ear.pitch());
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn hiss_and_a_silent_correction_come_through_as_they_were() {
        let mut t = Tune::new(RATE);
        let mut noise = crate::dsp::Noise::default();
        let hiss: Vec<f32> = (0..24_000).map(|_| noise.white() * 0.3).collect();
        let out = through(&mut t, &hiss).0;
        let late = t.latency();
        let off = out[late + 4000..].iter().zip(&hiss[4000..]).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 0.02, "{off}");
    }

    #[test]
    fn only_notes_of_the_scale_are_picked() {
        let c_major = IN_SCALE[1];
        assert_eq!(nearest(61.2, 0, c_major, 0.0), 62.0);
        assert_eq!(nearest(60.4, 0, c_major, 0.0), 60.0);
        assert_eq!(nearest(61.05, 0, c_major, 60.0), 60.0, "it holds on to its note a little longer");
        assert_eq!(nearest(61.2, 2, c_major, 0.0), 61.0, "D major has a C#");
        assert_eq!(TUNE_SCALES.len(), IN_SCALE.len());
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_shifter_moves_a_chord_and_adds_a_harmony_in_step_with_the_dry() {
        let mut fx = made(EffectKind::PitchShift, &[(0, 12.0)]);
        let chord: Vec<f32> =
            sine(300.0, 0.2, 48_000).iter().zip(sine(450.0, 0.2, 48_000)).map(|(a, b)| a + b).collect();
        let out = through(fx.as_mut(), &chord).0;
        let part = |hz: f32| level_at(&out[24_000..], hz);
        assert!(part(600.0) > 0.15 && part(900.0) > 0.15 && part(300.0) < 0.01, "{} {}", part(600.0), part(900.0));
        let mut fx = made(EffectKind::PitchShift, &[]);
        let out = through(fx.as_mut(), &chord).0;
        let late = fx.latency();
        assert_eq!(out[late..], chord[..48_000 - late], "no shift is no change");
        fx.set(3, 1.0);
        let out = through(fx.as_mut(), &chord).0;
        let fifth = 300.0 * (7.0f32 / 12.0).exp2();
        assert!(level_at(&out[24_000..], fifth) > 0.12, "{}", level_at(&out[24_000..], fifth));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_frequency_shifter_moves_one_way_and_ring_both() {
        let run = |does: f32, side: usize| {
            let mut fx = made(EffectKind::FreqShift, &[(0, 300.0), (2, does)]);
            let (l, r) = through(fx.as_mut(), &sine(1000.0, 0.5, 14_400));
            let x = if side == 0 { l } else { r };
            (level_at(&x[4800..], 1300.0), level_at(&x[4800..], 700.0))
        };
        let (up, down) = run(0.0, 0);
        assert!(up > 0.48 && down < 0.01, "{up} {down}");
        let (up, down) = run(1.0, 1);
        assert!(up < 0.01 && down > 0.48, "the right goes the other way: {up} {down}");
        let (up, down) = run(2.0, 0);
        assert!((up - down).abs() < 0.02 && up > 0.3);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_swaying_voice_is_held_still_and_a_sliding_one_steps_without_clicks() {
        // The same buzz with its pitch written by `hz`.
        let sung = |n: usize, hz: &dyn Fn(f32) -> f32| -> Vec<f32> {
            let mut phase = 0.0f32;
            (0..n)
                .map(|i| {
                    phase = (phase + hz(i as f32 / RATE) / RATE).fract();
                    let over = |k: i32| (std::f32::consts::TAU * phase * k as f32).sin() / k as f32;
                    0.2 * (1..=8).map(over).sum::<f32>()
                })
                .collect()
        };
        let mut t = made(EffectKind::Tune, &[(2, 0.0)]);
        let sway = |t: f32| 220.0 * (0.35 * (std::f32::consts::TAU * 5.5 * t).sin() / 12.0).exp2();
        let out = through(t.as_mut(), &sung(96_000, &sway)).0;
        let mut ear = made(EffectKind::Tuner, &[]);
        // By ear, 20 ms at a time: the voice sways a third of a semitone either side of A3, and comes out on it.
        for (k, part) in out[24_000..].as_chunks::<960>().0.iter().enumerate() {
            let _ = through(ear.as_mut(), part);
            // The ear's own first moments apart.
            assert!(k < 2 || (ear.pitch() - 57.0).abs() < 0.07, "{k}: {}", ear.pitch());
        }
        let mut t = made(EffectKind::Tune, &[(2, 0.0)]);
        let x = sung(96_000, &|t| 200.0 + 30.0 * t);
        let out = through(t.as_mut(), &x).0;
        let step = |x: &[f32]| x[9600..].windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step(&out) < 1.05 * step(&x), "{} {}", step(&out), step(&x));
    }
}
