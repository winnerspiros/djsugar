//! Sound that moves: chorus, phaser, flanger, tremolo and a rotary speaker.

use super::kit::{Glide, Ramp, Ring, Split, Turn, WAVES, bend, blend, mix, wave};
use super::{Block, Effect, MOST, store};
use crate::dsp::{coef, db_to_gain, fast_sin};
use crate::param::{Desc, desc};

/// Two delays, one a side, whose reads move and whose echoes feed back, run as many frames at a time as the
/// shortest delay lets them.
#[derive(Debug)]
struct Swept {
    lines: [Ring; 2],
}

impl Swept {
    fn new(frames: f32) -> Self {
        Self { lines: [0, 1].map(|_| Ring::new(frames as usize + 8)) }
    }

    /// Adds what `voices` (delays in frames, left and right) read to `out`, and writes `x` with `fb` of the sum.
    fn run(&mut self, x: [&[f32]; 2], voices: &[[Ramp; 2]], level: f32, fb: f32, out: &mut [[f32; MOST]; 2]) {
        let n = x[0].len();
        let last = n.saturating_sub(1);
        for (side, (line, x)) in self.lines.iter_mut().zip(x).enumerate() {
            let least = voices.iter().map(|v| v[side].at(0).min(v[side].at(last))).fold(f32::MAX, f32::min);
            let most = (least as usize).saturating_sub(2).max(1);
            let mut from = 0;
            while from < n {
                let to = (from + most).min(n);
                let (mut sum, mut one) = ([0.0; MOST], [0.0; MOST]);
                let (sum, one) = (&mut sum[..to - from], &mut one[..to - from]);
                for v in voices {
                    line.sweep(v[side].after(from), one);
                    sum.iter_mut().zip(one.iter()).for_each(|(s, o)| *s += o * level);
                }
                out[side][from..to].copy_from_slice(sum);
                sum.iter_mut().zip(&x[from..to]).for_each(|(s, x)| *s = x + *s * fb);
                line.put(sum);
                from = to;
            }
        }
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(Ring::clear);
    }
}

/// The way of `f` (turns to frames) over a block of a slow wave, straight from its start to its end.
fn sweep(phase: Ramp, n: usize, f: impl Fn(f32) -> f32) -> Ramp {
    // Never under three frames, so a curve through four always has them.
    let at = |i: usize| f(phase.at(i)).max(3.0);
    let mut g = Glide::default();
    let _ = g.to(at(0), n);
    g.to(at(n), n)
}

pub const CHORUS_PARAMS: [Desc; 7] = [
    desc("Rate", 0.01, 10.0, 0.8),
    desc("Depth", 0.0, 10.0, 3.0),
    desc("Delay", 1.0, 30.0, 12.0),
    desc("Feedback", 0.0, 0.9, 0.1),
    desc("Mix", 0.0, 1.0, 0.5),
    desc("Voices", 0.0, 3.0, 0.0),
    desc("Vibrato", 0.0, 1.0, 0.0),
];

pub const VOICES: [&str; 4] = ["One", "Two", "Three", "Four"];

/// Up to four delays a side, each swept in its own time, the sides against each other. As a vibrato the sides
/// sweep together and nothing of the plain sound is left.
#[derive(Debug)]
pub struct Chorus {
    rate: f32,
    p: [f32; 7],
    line: Swept,
    turn: Turn,
    wet: Glide,
}

impl Chorus {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: CHORUS_PARAMS.map(|d| d.default),
            line: Swept::new(rate * 0.06),
            turn: Turn::default(),
            wet: Glide::default(),
        }
    }
}

impl Effect for Chorus {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &CHORUS_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, delay, fb, wet, voices, vibrato] = self.p;
        let vibrato = vibrato >= 0.5;
        let n = b.left.len();
        let phase = self.turn.over(hz, 0.0, &b.transport, n, self.rate);
        let count = voices.round() as usize + 1;
        let ms = 0.001 * self.rate;
        let voices: [[Ramp; 2]; 4] = std::array::from_fn(|v| {
            // Evenly round the turn, each a little further back than the one before.
            let (at, back) = (v as f32 / count as f32, delay + v as f32 * 2.3);
            [1.0, if vibrato { 1.0 } else { -1.0 }]
                .map(|side| sweep(phase, n, |p| (back + side * depth * fast_sin(p + at)) * ms))
        });
        let mut out = [[0.0; MOST]; 2];
        self.line.run([b.left, b.right], &voices[..count], (count as f32).sqrt().recip(), fb, &mut out);
        let wet = self.wet.to(if vibrato { wet } else { wet * 0.5 }, n);
        blend_in(b, &out, wet);
    }

    fn reset(&mut self) {
        self.line.clear();
    }

    fn tail(&self) -> usize {
        (self.rate * 1.5) as usize
    }
}

fn blend_in(b: Block<'_>, wet: &[[f32; MOST]; 2], by: Ramp) {
    for (x, w) in [b.left, b.right].into_iter().zip(wet) {
        for (i, (x, w)) in x.iter_mut().zip(w).enumerate() {
            *x = mix(*x, *w, by.at(i));
        }
    }
}

pub const PHASER_PARAMS: [Desc; 7] = [
    desc("Rate", 0.02, 8.0, 0.4),
    desc("Depth", 0.0, 1.0, 0.7),
    desc("Centre", 200.0, 4000.0, 900.0),
    desc("Feedback", 0.0, 0.9, 0.5),
    desc("Mix", 0.0, 1.0, 0.5),
    desc("Beats", 0.0, 32.0, 0.0),
    desc("Stages", 0.0, 5.0, 2.0),
];

pub const STAGES: [&str; 6] = ["Two", "Four", "Six", "Eight", "Ten", "Twelve"];

/// Frames between two looks at where the sweep is.
const STEP: usize = 16;

/// All-pass stages swept by a sine, one side a quarter turn behind the other.
#[derive(Debug)]
pub struct Phaser {
    rate: f32,
    p: [f32; 7],
    /// Each stage's memory, per side.
    stages: [[f32; 2]; 12],
    last: [f32; 2],
    turn: Turn,
    coefs: [Glide; 2],
    wet: Glide,
}

impl Phaser {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: PHASER_PARAMS.map(|d| d.default),
            stages: [[0.0; 2]; 12],
            last: [0.0; 2],
            turn: Turn::default(),
            coefs: [Glide::default(); 2],
            wet: Glide::default(),
        }
    }
}

impl Effect for Phaser {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &PHASER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, centre, fb, wet, beats, stages] = self.p;
        let (rate, n) = (self.rate, b.left.len());
        let phase = self.turn.over(hz, beats, &b.transport, n, rate);
        let wet = self.wet.to(wet * 0.5, n);
        let stages = &mut self.stages[..2 * (stages.round() as usize + 1)];
        for from in (0..n).step_by(STEP) {
            let to = (from + STEP).min(n);
            // The stages' coefficient at the end of these frames, two octaves either side of the centre.
            let coef = |ph: f32| {
                let f = (centre * (depth * 2.0 * fast_sin(ph)).exp2()).min(rate * 0.45);
                let t = (std::f32::consts::PI * f / rate).tan();
                (t - 1.0) / (t + 1.0)
            };
            let [al, ar] = &mut self.coefs;
            let ph = phase.at(to - 1);
            let (al, ar) = (al.to(coef(ph), to - from), ar.to(coef(ph + 0.25), to - from));
            for i in from..to {
                let x = [b.left[i], b.right[i]];
                let a = [al.at(i - from), ar.at(i - from)];
                let mut y = [x[0] + self.last[0] * fb, x[1] + self.last[1] * fb];
                for z in stages.iter_mut() {
                    for c in 0..2 {
                        let out = a[c] * y[c] + z[c];
                        z[c] = y[c] - a[c] * out;
                        y[c] = out;
                    }
                }
                self.last = y;
                (b.left[i], b.right[i]) = (mix(x[0], y[0], wet.at(i)), mix(x[1], y[1], wet.at(i)));
            }
        }
    }

    fn reset(&mut self) {
        self.stages = [[0.0; 2]; 12];
        self.last = [0.0; 2];
    }

    fn tail(&self) -> usize {
        9600
    }
}

pub const FLANGER_PARAMS: [Desc; 6] = [
    desc("Rate", 0.02, 5.0, 0.25),
    desc("Depth", 0.0, 1.0, 0.8),
    desc("Delay", 0.1, 10.0, 1.0),
    desc("Feedback", -0.95, 0.95, 0.6),
    desc("Mix", 0.0, 1.0, 0.5),
    desc("Beats", 0.0, 32.0, 0.0),
];

/// A short delay swept from near nothing, its feedback ringing the comb.
#[derive(Debug)]
pub struct Flanger {
    rate: f32,
    p: [f32; 6],
    line: Swept,
    turn: Turn,
    wet: Glide,
}

impl Flanger {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: FLANGER_PARAMS.map(|d| d.default),
            line: Swept::new(rate * 0.025),
            turn: Turn::default(),
            wet: Glide::default(),
        }
    }
}

impl Effect for Flanger {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &FLANGER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, depth, delay, fb, wet, beats] = self.p;
        let n = b.left.len();
        let phase = self.turn.over(hz, beats, &b.transport, n, self.rate);
        let ms = 0.001 * self.rate;
        let far = sweep(phase, n, |p| delay * (1.0 - depth * (0.5 - 0.5 * fast_sin(p))) * ms + 1.0);
        let mut out = [[0.0; MOST]; 2];
        self.line.run([b.left, b.right], &[[far; 2]], 1.0, fb, &mut out);
        let wet = self.wet.to(wet * 0.5, n);
        blend_in(b, &out, wet);
    }

    fn reset(&mut self) {
        self.line.clear();
    }

    fn tail(&self) -> usize {
        (self.rate * 1.5) as usize
    }
}

pub const TREMOLO_PARAMS: [Desc; 5] = [
    desc("Rate", 0.05, 20.0, 5.0),
    desc("Beats", 0.0, 8.0, 0.5),
    desc("Depth", 0.0, 1.0, 0.7),
    desc("Shape", 0.0, 4.0, 0.0),
    desc("Sides apart", 0.0, 1.0, 0.0),
];

/// The level swaying in one of five shapes, to the beat or free; with the sides apart it moves from ear to ear.
#[derive(Debug)]
pub struct Tremolo {
    rate: f32,
    p: [f32; 5],
    turn: Turn,
    depth: Glide,
}

impl Tremolo {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: TREMOLO_PARAMS.map(|d| d.default), turn: Turn::default(), depth: Glide::default() }
    }
}

impl Effect for Tremolo {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &TREMOLO_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [hz, beats, depth, shape, apart] = self.p;
        let n = b.left.len();
        let phase = self.turn.over(hz, beats, &b.transport, n, self.rate);
        let depth = self.depth.to(depth, n);
        // The wave's top is on the beat.
        let (shape, top) = ((shape.round() as usize).min(WAVES.len() - 1), if shape < 0.5 { 0.25 } else { 0.0 });
        let top = if shape == 1 { 0.5 } else { top };
        for (i, (l, r)) in b.left.iter_mut().zip(b.right).enumerate() {
            let p = phase.at(i) + top;
            *l *= 1.0 - depth.at(i) * (1.0 - wave(shape, p));
            *r *= 1.0 - depth.at(i) * (1.0 - wave(shape, p + apart * 0.5));
        }
    }

    fn tail(&self) -> usize {
        0
    }
}

pub const ROTARY_PARAMS: [Desc; 5] = [
    desc("Speed", 0.0, 2.0, 1.0),
    desc("Drive", 0.0, 24.0, 4.0),
    desc("Closeness", 0.0, 1.0, 0.6),
    desc("Horn or drum", -1.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

pub const SPEEDS: [&str; 3] = ["Stopped", "Slow", "Fast"];

/// An organ's speaker cabinet: a horn for the highs and a drum for the lows, each turning at its own speed and each
/// slow to speed up and slow down.
#[derive(Debug)]
pub struct Rotary {
    rate: f32,
    p: [f32; 5],
    split: Split,
    lines: [Ring; 2],
    /// The horn's and the drum's speed now, in turns a second, and where they point.
    speed: [f32; 2],
    phase: [f32; 2],
    far: [[Glide; 2]; 2],
    gain: [[Glide; 2]; 2],
    drive: Glide,
    wet: Glide,
}

/// The horn's and the drum's turns a second when stopped, slow and fast, and how long each takes to get there, in ms.
const TURNS: [[f32; 3]; 2] = [[0.0, 0.8, 6.7], [0.0, 0.66, 5.7]];
const PULL: [f32; 2] = [600.0, 2200.0];

impl Rotary {
    pub fn new(rate: f32) -> Self {
        let mut r = Self {
            rate,
            p: ROTARY_PARAMS.map(|d| d.default),
            split: Split::default(),
            lines: [0, 1].map(|_| Ring::new((rate * 0.003) as usize + 80)),
            speed: [TURNS[0][1], TURNS[1][1]],
            phase: [0.0; 2],
            far: [[Glide::default(); 2]; 2],
            gain: [[Glide::default(); 2]; 2],
            drive: Glide::default(),
            wet: Glide::default(),
        };
        r.split.set(800.0, rate);
        r
    }
}

impl Effect for Rotary {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &ROTARY_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [speed, drive, close, lean, wet] = self.p;
        let n = b.left.len();
        let k = db_to_gain(drive);
        let drive = self.drive.to(k, n);
        // What drive adds in level is taken back out as the valve would run out of it.
        let back = k.powf(-0.7);
        let mut parts = [[0.0; MOST]; 2];
        for i in 0..n {
            let m = bend(0.5 * (b.left[i] + b.right[i]) * drive.at(i)) * back;
            let (low, high) = self.split.run([m, 0.0]);
            (parts[0][i], parts[1][i]) = (high[0], low[0]);
        }
        let mut out = [[0.0; MOST]; 2];
        for (k, part) in parts.iter().enumerate() {
            self.lines[k].put(&part[..n]);
            let to = TURNS[k][speed.round() as usize];
            self.speed[k] = to + (self.speed[k] - to) * coef(PULL[k], self.rate).powi(n as i32);
            self.phase[k] = (self.phase[k] + self.speed[k] * n as f32 / self.rate).fract();
            // The horn's mouth is 19 cm off its axis, which is 0.55 ms of sound; the drum hardly moves the sound.
            let (reach, shade) = if k == 0 { (0.000_55, 0.75) } else { (0.000_12, 0.5) };
            let level = if k == 0 { (1.0 - lean).min(1.0) } else { (1.0 + lean).min(1.0) };
            for (side, out) in out.iter_mut().enumerate() {
                // One microphone either side, and the drum turning the other way.
                let turn = self.phase[k] * if k == 0 { 1.0 } else { -1.0 } + side as f32 * 0.5;
                let (toward, across) = (fast_sin(turn + 0.25), fast_sin(turn + 0.18));
                let far = self.far[k][side].to((0.000_6 - reach * toward) * self.rate + 3.0, n).past(n);
                let gain = self.gain[k][side].to(level * (1.0 - close * shade * (0.5 - 0.5 * across)), n);
                let mut heard = [0.0; MOST];
                self.lines[k].sweep(far, &mut heard[..n]);
                for (i, o) in out[..n].iter_mut().enumerate() {
                    *o += heard[i] * gain.at(i);
                }
            }
        }
        let wet = self.wet.to(wet, n);
        blend(&mut out[0][..n], b.left, wet);
        blend(&mut out[1][..n], b.right, wet);
        b.left.copy_from_slice(&out[0][..n]);
        b.right.copy_from_slice(&out[1][..n]);
    }

    fn reset(&mut self) {
        self.split.clear();
        self.lines.iter_mut().for_each(Ring::clear);
    }

    fn tail(&self) -> usize {
        4800
    }
}

#[cfg(test)]
mod tests {
    use super::Effect;
    use crate::fx::testkit::*;
    use crate::fx::{EffectKind, EffectSpec};

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_phaser_and_flanger_notch_a_sweep_but_keep_their_level() {
        for kind in [EffectKind::Phaser, EffectKind::Flanger] {
            let mut fx = EffectSpec::new(kind.clone()).build(RATE).unwrap();
            fx.set(4, 1.0);
            let (mut l, mut r) = (sine(1000.0, 0.5, 96_000), sine(1000.0, 0.5, 96_000));
            run(fx.as_mut(), &mut l, &mut r, None);
            let levels: Vec<f32> = l[9600..].chunks(4800).map(peak).collect();
            let (lo, hi) = levels.iter().fold((1.0f32, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
            assert!(hi < 2.0 && hi - lo > 0.05, "{kind:?} sweeps: {lo}..{hi}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_vibrato_bends_the_pitch_both_ways() {
        let mut fx = made(EffectKind::Chorus, &[(0, 5.0), (1, 1.0), (2, 5.0), (3, 0.0), (4, 1.0), (6, 1.0)]);
        let x = sine(1000.0, 0.5, 48_000);
        let wet = through(fx.as_mut(), &x).0;
        let still = level_at(&wet[9600..], 1000.0);
        assert!(still < 0.4 && peak(&wet[9600..]) > 0.45, "the tone is spread to its sides: {still}");
        assert!(level_at(&wet[9600..], 1005.0) > 0.05 && level_at(&wet[9600..], 995.0) > 0.05);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn more_chorus_voices_keep_the_level() {
        let level = |voices: f32| {
            let mut fx = made(EffectKind::Chorus, &[(4, 1.0), (5, voices)]);
            let mut noise = crate::dsp::Noise::default();
            let x: Vec<f32> = (0..48_000).map(|_| noise.white() * 0.3).collect();
            through(fx.as_mut(), &x).0[9600..].iter().map(|v| v * v).sum::<f32>()
        };
        assert!((level(3.0) / level(0.0) - 1.0).abs() < 0.3, "{} {}", level(0.0), level(3.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_tremolo_dips_between_beats_and_a_pan_goes_from_side_to_side() {
        // One turn a beat at 120 BPM: loudest on the beat, quietest halfway (12000 frames).
        let mut fx = made(EffectKind::Tremolo, &[(1, 1.0), (2, 1.0)]);
        let (l, r) = through(fx.as_mut(), &vec![0.5; 48_000]);
        assert!(l[0] > 0.49 && l[12_000] < 0.01 && l[24_000] > 0.49 && l == r);
        fx.set(4, 1.0);
        let (l, r) = through(fx.as_mut(), &vec![0.5; 48_000]);
        assert!(l[24_000] > 0.49 && r[24_000] < 0.01 && l[12_000] < 0.01 && r[12_000] > 0.49);
        fx.set(3, 2.0);
        let square = through(fx.as_mut(), &vec![0.5; 48_000]).0;
        assert!(square.windows(2).all(|w| (w[0] - w[1]).abs() < 0.01), "even a square does not click");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_rotary_takes_its_time_to_speed_up() {
        let mut fx = made(EffectKind::Rotary, &[(0, 1.0)]);
        let swings = |fx: &mut dyn Effect, seconds: usize| {
            let out = through(fx, &sine(3000.0, 0.2, 48_000 * seconds)).0;
            let level: Vec<f32> = out.chunks(480).map(peak).collect();
            let mean = level.iter().sum::<f32>() / level.len() as f32;
            level.windows(2).filter(|w| w[0] < mean && w[1] >= mean).count() as f32 / seconds as f32
        };
        let slow = swings(fx.as_mut(), 5);
        fx.set(0, 2.0);
        let _ = swings(fx.as_mut(), 4);
        let fast = swings(fx.as_mut(), 3);
        assert!((slow - 0.8).abs() < 0.3 && (fast - 6.7).abs() < 0.7, "{slow} {fast}");
    }
}
