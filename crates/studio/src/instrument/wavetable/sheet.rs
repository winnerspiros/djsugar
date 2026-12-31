//! A wavetable that can be drawn on: its cycles as points, with the tools that shape, order and fill them, and the
//! ways a sound file is cut into cycles.

use std::f32::consts::{PI, TAU};

use super::{Fourier, HARMONICS, Spectrum, Table, period};
use crate::dsp::Noise;
use crate::sample::Sample;

/// Points of one cycle.
pub const CYCLE: usize = 2048;
/// The most cycles a table holds.
pub const FRAMES: usize = 64;
/// The most cycles read from a file: those over [`FRAMES`] are taken evenly along it.
const MOST: usize = 1024;
/// A sample's full scale.
const FULL: f32 = 32_767.0;

/// How a sound file is cut into cycles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cut {
    /// Every 2048 frames when it is a whole number of those, as wavetable files are; else by its pitch.
    #[default]
    Auto,
    /// Every so many frames.
    Every(usize),
    /// Single cycles along it at its own pitch.
    Pitch,
}

impl Cut {
    /// The ways offered, each with its name.
    pub const ALL: [(Cut, &'static str); 7] = [
        (Cut::Auto, "Auto"),
        (Cut::Pitch, "By pitch"),
        (Cut::Every(256), "256"),
        (Cut::Every(512), "512"),
        (Cut::Every(1024), "1024"),
        (Cut::Every(2048), "2048"),
        (Cut::Every(4096), "4096"),
    ];
}

/// The cycles found in a sound.
pub(super) struct Cuts {
    mono: Vec<f32>,
    period: f32,
    count: usize,
    /// The ends of a cycle taken from a recording are made to meet.
    close: bool,
}

impl Cuts {
    pub(super) fn find(sample: &Sample, cut: Cut) -> Option<Self> {
        let mono: Vec<f32> = sample.left.iter().zip(&sample.right).map(|(l, r)| (l + r) * 0.5).collect();
        let n = mono.len();
        let every = match cut {
            Cut::Auto => Some(CYCLE).filter(|c| n.is_multiple_of(*c) && (1..=MOST).contains(&(n / c))),
            Cut::Every(c) => Some(c.max(16)),
            Cut::Pitch => None,
        };
        let (period, count) = match every {
            Some(c) => (c as f32, (n / c).min(MOST)),
            None => {
                let p = period(&mono, sample.rate)?;
                (p, ((n as f32 / p) as usize).saturating_sub(1).max(1))
            }
        };
        (count > 0).then_some(Self { mono, period, count, close: every.is_none() })
    }

    /// Cycles to take, no more than `most`.
    pub(super) fn frames(&self, most: usize) -> usize {
        self.count.min(most)
    }

    /// The cycle `t` (0 to 1) of the way along.
    pub(super) fn cycle(&self, t: f32) -> Vec<f32> {
        let start = (t * (self.count - 1) as f32).round() * self.period;
        let read = |x: f32| {
            let i = x as usize;
            let at = |i: usize| self.mono.get(i).copied().unwrap_or(0.0);
            at(i) + (at(i + 1) - at(i)) * x.fract()
        };
        let gap = if self.close { read(start + self.period) - read(start) } else { 0.0 };
        let point = |i: usize| {
            let u = i as f32 / CYCLE as f32;
            read(start + u * self.period) - gap * (u - 0.5)
        };
        (0..CYCLE).map(point).collect()
    }
}

/// A shape a cycle can be made in one tap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Sine,
    Triangle,
    Saw,
    Square,
    Pulse,
    /// The upper half of a sine.
    Hump,
    /// Two sines an octave apart.
    Octaves,
    Noise,
}

impl Shape {
    pub const ALL: [(Shape, &'static str); 8] = [
        (Shape::Sine, "Sine"),
        (Shape::Triangle, "Triangle"),
        (Shape::Saw, "Saw"),
        (Shape::Square, "Square"),
        (Shape::Pulse, "Pulse"),
        (Shape::Hump, "Hump"),
        (Shape::Octaves, "Octaves"),
        (Shape::Noise, "Noise"),
    ];

    fn at(self, u: f32, dice: &mut Noise) -> f32 {
        match self {
            Shape::Sine => (TAU * u).sin(),
            Shape::Triangle => 1.0 - 4.0 * ((u + 0.25).fract() - 0.5).abs(),
            Shape::Saw => 1.0 - 2.0 * u,
            Shape::Square => (if u < 0.5 { 1.0 } else { -1.0 }) * 0.9,
            Shape::Pulse => (if u < 0.2 { 1.0 } else { -0.25 }) * 0.9,
            Shape::Hump => (PI * u).sin() * 2.0 - 1.0,
            Shape::Octaves => 0.55 * (TAU * u).sin() + 0.45 * (2.0 * TAU * u).sin(),
            Shape::Noise => dice.white() * 0.8,
        }
    }
}

/// What can be done to a cycle, or to all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Its corners rounded, or its harmonics lifted the higher they are.
    Smooth,
    Sharpen,
    /// Brought to full height about its middle.
    Fill,
    /// Upside down, and back to front.
    Flip,
    Reverse,
    /// Turned so its fundamental starts at nought: cycles so lined up do not cancel each other in between.
    Align,
}

impl Tool {
    pub const ALL: [(Tool, &'static str); 6] = [
        (Tool::Smooth, "Smooth"),
        (Tool::Sharpen, "Sharpen"),
        (Tool::Fill, "Full height"),
        (Tool::Flip, "Flip"),
        (Tool::Reverse, "Reverse"),
        (Tool::Align, "Line up"),
    ];
}

/// A wavetable to draw on: one to [`FRAMES`] cycles of [`CYCLE`] points.
#[derive(Clone, PartialEq, Eq)]
pub struct Sheet(Vec<Vec<i16>>);

impl std::fmt::Debug for Sheet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "sheet of {} cycles", self.0.len())
    }
}

impl Default for Sheet {
    /// One sine.
    fn default() -> Self {
        let mut s = Self(vec![vec![0; CYCLE]]);
        s.shape(0, Shape::Sine);
        s
    }
}

/// `x` as points, brought down to full scale where it is over it.
fn points(x: &[f32]) -> Vec<i16> {
    let peak = x.iter().fold(1.0f32, |m, v| m.max(v.abs()));
    x.iter().map(|v| (v / peak * FULL).round() as i16).collect()
}

/// `s` as a cycle of [`CYCLE`] points.
fn wave(f: &mut Fourier, s: &Spectrum) -> Vec<f32> {
    let plan = f.0.plan_fft_inverse(CYCLE);
    let (mut bins, mut out) = (plan.make_input_vec(), plan.make_output_vec());
    for (b, [sin, cos]) in bins.iter_mut().zip(s).skip(1) {
        (b.re, b.im) = (cos * 0.5, -sin * 0.5);
    }
    // Only sizes that do not fit fail, and these are made to.
    let _ = plan.process(&mut bins, &mut out);
    out
}

impl Sheet {
    /// The cycles `sample` is cut into; none when it has no pitch to cut it by, or is too short.
    pub fn from_sample(sample: &Sample, cut: Cut) -> Option<Self> {
        let cuts = Cuts::find(sample, cut)?;
        let n = cuts.frames(FRAMES);
        let all: Vec<Vec<f32>> = (0..n).map(|i| cuts.cycle(i as f32 / (n - 1).max(1) as f32)).collect();
        // One scale for all, so a fade in the file is still one here.
        let peak = all.iter().flatten().fold(1e-4f32, |m, v| m.max(v.abs()));
        Some(Self(all.iter().map(|c| c.iter().map(|v| (v / peak * FULL).round() as i16).collect()).collect()))
    }

    /// The cycles of a table made for playing.
    pub fn from_table(t: &Table) -> Self {
        let one = |i: usize| {
            let c = t.cycle(i, 0);
            points(&c[..c.len() - 1].iter().step_by((c.len() - 1) / CYCLE).copied().collect::<Vec<_>>())
        };
        Self((0..t.frames().min(FRAMES)).map(one).collect())
    }

    /// From cycles kept as points; none when there are too few or many, or one is of another length.
    pub fn from_points(cycles: Vec<Vec<i16>>) -> Option<Self> {
        ((1..=FRAMES).contains(&cycles.len()) && cycles.iter().all(|c| c.len() == CYCLE)).then_some(Self(cycles))
    }

    /// The cycles as points.
    pub fn points(&self) -> &[Vec<i16>] {
        &self.0
    }

    /// Its cycles one after the other: what a wavetable file holds.
    pub fn sample(&self, rate: f32) -> Sample {
        Sample::mono(rate, self.0.iter().flatten().map(|v| f32::from(*v) / FULL).collect())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Cycle `i`, -1 to 1.
    pub fn cycle(&self, i: usize) -> Vec<f32> {
        self.0.get(i).map_or_else(Vec::new, |c| c.iter().map(|v| f32::from(*v) / FULL).collect())
    }

    /// Cycle `i` at `u` (0 to 1) of its length.
    pub fn at(&self, i: usize, u: f32) -> f32 {
        let c = &self.0[i.min(self.0.len() - 1)];
        f32::from(c[((u.clamp(0.0, 1.0) * CYCLE as f32) as usize).min(CYCLE - 1)]) / FULL
    }

    fn put(&mut self, i: usize, x: &[f32]) {
        if let Some(c) = self.0.get_mut(i) {
            *c = points(x);
        }
    }

    /// A straight stroke on cycle `i` from one place to another: across 0 to 1, up -1 to 1.
    pub fn draw(&mut self, i: usize, from: (f32, f32), to: (f32, f32)) {
        let Some(c) = self.0.get_mut(i) else { return };
        let (a, b) = if from.0 <= to.0 { (from, to) } else { (to, from) };
        let place = |x: f32| ((x.clamp(0.0, 1.0) * CYCLE as f32) as usize).min(CYCLE - 1);
        let (first, last) = (place(a.0), place(b.0));
        for (k, v) in c[first..=last].iter_mut().enumerate() {
            let t = if last > first { k as f32 / (last - first) as f32 } else { 1.0 };
            // A tap or an upright stroke ends where the finger does.
            let y = if last > first { a.1 + (b.1 - a.1) * t } else { to.1 };
            *v = (y.clamp(-1.0, 1.0) * FULL).round() as i16;
        }
    }

    /// The strengths of the first `n` harmonics of cycle `i`.
    pub fn harmonics(&self, i: usize, n: usize) -> Vec<f32> {
        let mut s = [[0.0; 2]; HARMONICS + 1];
        Fourier::new().analyse(&self.cycle(i), &mut s);
        s[1..].iter().take(n).map(|v| v[0].hypot(v[1])).collect()
    }

    /// Puts harmonics of cycle `i` (from 1) at new strengths, each where it stands in the cycle.
    pub fn set_harmonics(&mut self, i: usize, to: &[(usize, f32)]) {
        self.reshape(i, |s| {
            for &(h, size) in to.iter().filter(|(h, _)| (1..=HARMONICS).contains(h)) {
                let now = s[h][0].hypot(s[h][1]);
                s[h] = if now > 1e-5 { s[h].map(|v| v * size / now) } else { [size, 0.0] };
            }
        });
    }

    /// Changes cycle `i` by its harmonics.
    fn reshape(&mut self, i: usize, change: impl FnOnce(&mut Spectrum)) {
        if i >= self.0.len() {
            return;
        }
        let (mut f, mut s) = (Fourier::new(), [[0.0; 2]; HARMONICS + 1]);
        f.analyse(&self.cycle(i), &mut s);
        change(&mut s);
        let x = wave(&mut f, &s);
        self.put(i, &x);
    }

    pub fn shape(&mut self, i: usize, shape: Shape) {
        let mut dice = Noise::default();
        let x: Vec<f32> = (0..CYCLE).map(|k| shape.at(k as f32 / CYCLE as f32, &mut dice)).collect();
        self.put(i, &x);
    }

    /// Cycle `i` with harmonics by chance, weaker the higher; another `seed` gives another.
    pub fn chance(&mut self, i: usize, seed: u32) {
        let roll = |k: u32| crate::instrument::deep::modulate::dice(seed.wrapping_mul(0x9E37).wrapping_add(k));
        // Some come out bright, some dark.
        let fall = 0.6 + 1.2 * roll(9001);
        self.reshape(i, |s| {
            for (h, v) in s.iter_mut().enumerate().skip(1) {
                let k = h as u32 * 3;
                let there = h == 1 || (h <= 64 && roll(k) > 0.45);
                let size = if there { (0.3 + roll(k + 1)) / (h as f32).powf(fall) } else { 0.0 };
                let (sin, cos) = (TAU * roll(k + 2)).sin_cos();
                *v = if h == 1 { [size, 0.0] } else { [size * cos, size * sin] };
            }
        });
        self.tool(i, Tool::Fill);
    }

    pub fn tool(&mut self, i: usize, tool: Tool) {
        let mut x = self.cycle(i);
        if x.is_empty() {
            return;
        }
        match tool {
            Tool::Smooth => self.reshape(i, |s| {
                s.iter_mut().enumerate().for_each(|(h, v)| *v = v.map(|v| v * (-(h as f32) / 24.0).exp()));
            }),
            Tool::Sharpen => self.reshape(i, |s| {
                // What it gains tops out, so noise at the very top is not all that is left.
                let up = |h: usize| (1.0 + h as f32 / 12.0).min(4.0);
                s.iter_mut().enumerate().for_each(|(h, v)| *v = v.map(|v| v * up(h)));
            }),
            Tool::Fill => {
                let (lo, hi) = x.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
                if hi - lo > 1e-3 {
                    x.iter_mut().for_each(|v| *v = (*v - (hi + lo) * 0.5) * 2.0 / (hi - lo));
                    self.put(i, &x);
                }
            }
            Tool::Flip => {
                x.iter_mut().for_each(|v| *v = -*v);
                self.put(i, &x);
            }
            Tool::Reverse => {
                x.reverse();
                self.put(i, &x);
            }
            Tool::Align => self.reshape(i, |s| {
                let turn = s[1][1].atan2(s[1][0]);
                if s[1][0].hypot(s[1][1]) < 1e-4 {
                    return;
                }
                for (h, v) in s.iter_mut().enumerate().skip(1) {
                    let (sin, cos) = (turn * h as f32).sin_cos();
                    *v = [v[0] * cos + v[1] * sin, v[1] * cos - v[0] * sin];
                }
            }),
        }
    }

    /// A copy of cycle `i` after it; whether there was room for one.
    pub fn duplicate(&mut self, i: usize) -> bool {
        let room = self.0.len() < FRAMES && i < self.0.len();
        if room {
            self.0.insert(i + 1, self.0[i].clone());
        }
        room
    }

    /// Takes cycle `i` out; the last one left stays.
    pub fn remove(&mut self, i: usize) -> bool {
        let can = self.0.len() > 1 && i < self.0.len();
        if can {
            self.0.remove(i);
        }
        can
    }

    /// Moves cycle `i` to place `to`.
    pub fn shift(&mut self, i: usize, to: usize) {
        if i < self.0.len() && to < self.0.len() {
            let c = self.0.remove(i);
            self.0.insert(to, c);
        }
    }

    /// Puts up to `count` cycles between `i` and the next that turn one into the other harmonic by harmonic, so
    /// nothing cancels on the way as it would in a fade; how many there was room for.
    pub fn morph(&mut self, i: usize, count: usize) -> usize {
        let count = count.min(FRAMES - self.0.len());
        if i + 1 >= self.0.len() || count == 0 {
            return 0;
        }
        let mut f = Fourier::new();
        let mut ends = [[[0.0; 2]; HARMONICS + 1]; 2];
        for (k, s) in ends.iter_mut().enumerate() {
            f.analyse(&self.cycle(i + k), s);
        }
        let between = |t: f32| -> Spectrum {
            std::array::from_fn(|h| {
                let [(p, a), (q, b)] = ends.map(|s| (s[h][0].hypot(s[h][1]), s[h][1].atan2(s[h][0])));
                // A harmonic only one of them has stays where that one has it.
                let (a, b) = if p < 1e-4 {
                    (b, b)
                } else if q < 1e-4 {
                    (a, a)
                } else {
                    (a, b)
                };
                let apart = (b - a + PI).rem_euclid(TAU) - PI;
                let (sin, cos) = (a + apart * t).sin_cos();
                let size = p + (q - p) * t;
                [size * cos, size * sin]
            })
        };
        let made: Vec<Vec<i16>> =
            (1..=count).map(|k| points(&wave(&mut f, &between(k as f32 / (count + 1) as f32)))).collect();
        self.0.splice(i + 1..i + 1, made);
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &[f32], b: &[f32], by: f32) {
        let far = a.iter().zip(b).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(a.len() == b.len() && far < by, "{far}");
    }

    #[test]
    fn a_stroke_goes_where_the_finger_did_either_way() {
        let mut s = Sheet::default();
        s.draw(0, (0.75, -1.0), (0.25, 1.0));
        assert!((s.at(0, 0.25) - 1.0).abs() < 1e-3 && s.at(0, 0.5).abs() < 0.01 && (s.at(0, 0.75) + 1.0).abs() < 1e-3);
        assert!((s.at(0, 0.1) - (TAU * 0.1).sin()).abs() < 0.01, "the rest is left alone");
        s.draw(0, (0.1, 0.0), (0.1, 3.0));
        assert_eq!(s.at(0, 0.1), 1.0, "kept in the picture");
        s.draw(9, (0.0, 0.0), (1.0, 0.0));
        assert_eq!(s.len(), 1);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn harmonics_are_read_and_set_one_by_one() {
        let mut s = Sheet::default();
        s.set_harmonics(0, &[(1, 0.4), (3, 0.3), (0, 1.0), (9999, 1.0)]);
        let h = s.harmonics(0, 5);
        close(&h, &[0.4, 0.0, 0.3, 0.0, 0.0], 1e-3);
        s.set_harmonics(0, &[(3, 0.1)]);
        close(&s.harmonics(0, 5), &[0.4, 0.0, 0.1, 0.0, 0.0], 1e-3);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn tools_shape_a_cycle_and_undo_themselves_where_they_can() {
        let mut s = Sheet::default();
        s.shape(0, Shape::Saw);
        let saw = s.clone();
        for tool in [Tool::Flip, Tool::Reverse] {
            s.tool(0, tool);
            assert!(s != saw);
            s.tool(0, tool);
            assert!(s == saw, "{tool:?} twice is nothing");
        }
        let top = |s: &Sheet| s.harmonics(0, 40)[30] / s.harmonics(0, 1)[0];
        let before = top(&s);
        s.tool(0, Tool::Smooth);
        assert!(top(&s) < before * 0.5);
        s.tool(0, Tool::Sharpen);
        s.tool(0, Tool::Sharpen);
        assert!(top(&s) > before);
        s.set_harmonics(0, &[(1, 0.01)]);
        s.tool(0, Tool::Fill);
        let c = s.cycle(0);
        let (lo, hi) = c.iter().fold((0.0f32, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(lo < -0.999 && hi > 0.999);
        // A cosine lined up is a sine.
        let x: Vec<f32> = (0..CYCLE).map(|i| (TAU * i as f32 / CYCLE as f32).cos()).collect();
        s.put(0, &x);
        s.tool(0, Tool::Align);
        close(&s.cycle(0), &Sheet::default().cycle(0), 2e-3);
        for (shape, name) in Shape::ALL {
            s.shape(0, shape);
            let c = s.cycle(0);
            assert!(c.iter().any(|v| *v > 0.5) && c.iter().any(|v| *v < -0.2), "{name}");
        }
        for seed in 0..20 {
            s.chance(0, seed);
            assert!(s.harmonics(0, 1)[0] > 0.05, "{seed} has its fundamental");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn cycles_are_copied_moved_removed_and_morphed_into_each_other() {
        let mut s = Sheet::default();
        assert!(!s.remove(0), "one is always left");
        assert!(s.duplicate(0));
        s.shape(1, Shape::Saw);
        s.shift(1, 0);
        assert!(s.at(0, 0.01) > 0.9, "the saw is first");
        assert_eq!(s.morph(1, 4), 0, "there is none after the last");
        assert_eq!(s.morph(0, 3), 3);
        assert_eq!(s.len(), 5);
        let second = |i: usize| s.harmonics(i, 2)[1];
        assert!((1..5).all(|i| second(i) < second(i - 1)), "the octave fades step by step");
        assert_eq!(s.morph(0, 500), FRAMES - 5);
        assert!(!s.duplicate(0) && s.len() == FRAMES);
        assert!(s.remove(3) && s.len() == FRAMES - 1);
        // Sine to its opposite: a fade is silent half way, a morph is not.
        let mut s = Sheet::default();
        s.duplicate(0);
        s.tool(1, Tool::Flip);
        s.morph(0, 1);
        assert!(s.harmonics(1, 1)[0] > 0.95);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn files_are_cut_every_so_many_frames_or_by_pitch_and_come_back_whole() {
        let mut s = Sheet::default();
        s.duplicate(0);
        s.shape(1, Shape::Square);
        let file = s.sample(44_100.0);
        assert_eq!(file.len(), 2 * CYCLE);
        assert!(Sheet::from_sample(&file, Cut::Auto).unwrap().at(1, 0.2) > 0.89);
        assert_eq!(Sheet::from_sample(&file, Cut::Every(256)).unwrap().len(), 16);
        assert_eq!(Sheet::from_sample(&Sample::mono(44_100.0, vec![0.1; 100_000]), Cut::Every(256)).unwrap().len(), 64);
        assert!(Sheet::from_sample(&file, Cut::Every(8192)).is_none(), "not one whole cycle");
        let hum: Vec<f32> = (0..48_000).map(|i| (i as f32 * TAU * 100.0 / 48_000.0).sin() * 0.2).collect();
        let cut = Sheet::from_sample(&Sample::mono(48_000.0, hum), Cut::Pitch).unwrap();
        assert!(cut.len() == FRAMES && cut.harmonics(5, 1)[0] > 0.97, "brought to full height");
        let points = s.points().to_vec();
        assert_eq!(Sheet::from_points(points.clone()), Some(s));
        assert!(Sheet::from_points(Vec::new()).is_none());
        assert!(Sheet::from_points(vec![points[0][1..].to_vec()]).is_none());
        let basic = Sheet::from_table(Table::basic());
        close(&basic.cycle(0), &Sheet::default().cycle(0), 1e-3);
        assert_eq!(basic.len(), 4);
    }
}
