//! Work on part of the spectrum: a box or a brush's strokes over time and pitch, with their overtones when asked for,
//! and what is done to the sound under them: louder, quieter, gone, kept alone, or brought down to what is beside it.

use djsugar_studio::Sample;

use super::spectrum::{HIGH, LOW, rework, sides, window};

/// How pitches stand over the height of the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scale {
    /// Every octave as high as the next, as on a keyboard.
    #[default]
    Notes,
    /// As the ear tells them apart: the lows closer together.
    Ear,
    /// Every Hertz as high as the next: the highs have most of it.
    Even,
}

impl Scale {
    pub const ALL: [Scale; 3] = [Scale::Notes, Scale::Ear, Scale::Even];

    pub fn name(self) -> &'static str {
        ["By notes", "By ear", "By Hertz"][self as usize]
    }
}

/// What the picture of the spectrum shows, and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    pub scale: Scale,
    /// The highest pitch there is in the sound, up to what is heard.
    pub top: f32,
    /// The part of the height in view, from 0 to 1.
    pub seen: (f32, f32),
    /// How long a look is, as a power of two times the usual.
    pub long: i8,
    /// Decibels from the brightest to the darkest.
    pub deep: f32,
}

impl Sight {
    pub fn new(rate: f32) -> Sight {
        Sight { scale: Scale::Notes, top: HIGH.min(rate * 0.5).max(LOW * 2.0), seen: (0.0, 1.0), long: 0, deep: 96.0 }
    }

    /// Where a pitch stands in all of the height, 0 the lowest and 1 the highest; and the way back.
    pub fn height(&self, hz: f32) -> f32 {
        let ear = |hz: f32| (1.0 + hz / 700.0).ln();
        match self.scale {
            Scale::Notes => (hz.max(1.0) / LOW).ln() / (self.top / LOW).ln(),
            Scale::Ear => ear(hz) / ear(self.top),
            Scale::Even => hz / self.top,
        }
    }

    pub fn pitch(&self, h: f32) -> f32 {
        match self.scale {
            Scale::Notes => LOW * (self.top / LOW).powf(h),
            Scale::Ear => 700.0 * ((1.0 + self.top / 700.0).powf(h) - 1.0),
            Scale::Even => h * self.top,
        }
    }

    /// The same for the part in view.
    pub fn shown(&self, hz: f32) -> f32 {
        (self.height(hz) - self.seen.0) / (self.seen.1 - self.seen.0)
    }

    pub fn at(&self, u: f32) -> f32 {
        self.pitch(self.seen.0 + u * (self.seen.1 - self.seen.0))
    }

    /// Shows the heights `lo` to `hi`, no closer than a hundredth of all.
    pub fn show(&mut self, lo: f32, hi: f32) {
        let wide = (hi - lo).clamp(0.01, 1.0);
        let lo = ((lo + hi - wide) * 0.5).clamp(0.0, 1.0 - wide);
        self.seen = (lo, lo + wide);
    }
}

/// Where a brush went: its middle, in frames and heights of the [`Sight`] it was painted in.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub points: Vec<(f64, f32)>,
    /// How far it reaches to each side, in frames and in height.
    pub reach: (f64, f32),
    pub sight: Sight,
}

/// What is picked of the spectrum.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mask {
    /// All the time there is, between two pitches.
    pub band: Option<(f32, f32)>,
    pub strokes: Vec<Stroke>,
    /// Whether what is picked is picked again at two, three and more times its pitch.
    pub overtones: bool,
}

/// What is done under a [`Mask`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    /// These gains on it and on the rest.
    Level(f32, f32),
    /// What stands out over the sound just before and after is brought down to it.
    Blend,
}

/// How much of a brush's reach is its soft edge.
const SOFT: f32 = 0.35;
/// The most overtones picked.
const OVER: usize = 48;

fn soft(d: f32) -> f32 {
    let t = ((1.0 - d) / SOFT).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Mask {
    pub fn is_empty(&self) -> bool {
        self.band.is_none() && self.strokes.is_empty()
    }

    /// The frames its strokes reach over.
    pub fn span(&self) -> Option<(f64, f64)> {
        let ends = |s: &Stroke| {
            let x = |f: fn(f64, f64) -> f64, from| s.points.iter().map(|p| p.0).fold(from, f);
            (x(f64::min, f64::MAX) - s.reach.0, x(f64::max, f64::MIN) + s.reach.0)
        };
        self.strokes.iter().map(ends).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// Its strokes `by` frames later.
    pub fn moved(mut self, by: f64) -> Mask {
        self.strokes.iter_mut().flat_map(|s| &mut s.points).for_each(|p| p.0 += by);
        self
    }

    /// How much each of `out`'s pitches, `bin` Hertz apart from nothing up, is picked at frame `at`: 0 to 1. `tall`
    /// is the least it takes in either way of a pitch, in Hertz, and `hop` in frames.
    pub fn weigh(&self, at: f64, bin: f32, (tall, hop): (f32, f64), out: &mut [f32]) {
        out.fill(0.0);
        let mut put = |lo: f32, hi: f32, edge: f32, much: f32| {
            let first = ((lo - edge) / bin).ceil().max(0.0) as usize;
            let last = (((hi + edge) / bin).floor().max(0.0) as usize + 1).min(out.len());
            for (k, o) in out.iter_mut().enumerate().take(last).skip(first) {
                let hz = k as f32 * bin;
                let t = ((hz - lo) / edge + 1.0).min((hi - hz) / edge + 1.0).clamp(0.0, 1.0);
                *o = o.max(t * much);
            }
        };
        let mut each = |lo: f32, hi: f32, edge: f32, much: f32| {
            put(lo, hi, edge, much);
            if self.overtones {
                let (mid, half) = ((lo.max(1.0) * hi.max(1.0)).sqrt(), (hi - lo) * 0.5);
                // As wide as the lowest in Hertz, and never so wide that one runs into the next.
                let half = half.min(mid * 0.25);
                for k in (2..=OVER).map(|k| k as f32).take_while(|k| k * mid < 24_000.0) {
                    put(k * mid - half, k * mid + half, edge, much);
                }
            }
        };
        if let Some((lo, hi)) = self.band {
            each(lo, hi, tall, 1.0);
        }
        for s in &self.strokes {
            let across = s.reach.0.max(hop);
            let ends = |a: (f64, f32), b: (f64, f32)| (a.0.min(b.0) - across, a.0.max(b.0) + across);
            let two = |w: &[(f64, f32)]| (w[0], w[w.len() - 1]);
            for (a, b) in s.points.windows(s.points.len().clamp(1, 2)).map(two) {
                let (from, to) = ends(a, b);
                if at < from || at > to {
                    continue;
                }
                // Within its reach of the piece from a to b, a brush is as high as a disc is there.
                let (x0, x1) = ((a.0 - at) / across, (b.0 - at) / across);
                let (y0, y1) = (a.1 / s.reach.1, b.1 / s.reach.1);
                let steps = (((y1 - y0).abs() * 2.0) as usize + ((x1 - x0).abs() * 4.0) as usize).clamp(1, 64);
                for k in 0..=steps {
                    let t = k as f64 / steps as f64;
                    let x = (x0 + (x1 - x0) * t).abs() as f32;
                    if x >= 1.0 {
                        continue;
                    }
                    let (y, half) = (y0 + (y1 - y0) * t as f32, (1.0 - x * x).sqrt() * s.reach.1);
                    let mid = y * s.reach.1;
                    let (lo, hi) = (s.sight.pitch(mid - half), s.sight.pitch(mid + half));
                    // Its edge by its lower half: in Hertz the upper one is far wider.
                    each(lo, hi, tall.max((s.sight.pitch(mid) - lo) * 0.25), soft(x));
                }
            }
        }
    }
}

/// Windows either side of what is picked that tell what it is brought down to.
const BESIDE: usize = 6;
/// The longest sound blended at once, in seconds: all its windows are held.
pub const MOST: f32 = 120.0;

/// `s` with `how` done to what `mask` picks of it; its frames count from `lead`, and for blending it ends `span`
/// frames on.
pub fn paint(s: &Sample, mask: &Mask, how: How, lead: usize, span: usize) -> Sample {
    let n = window(s.rate);
    let (bin, bins) = (s.rate / n as f32, n / 2 + 1);
    // Two bins of slope each side, so an edge does not ring.
    let least = (2.0 * bin, n as f64 / 4.0);
    let whole = mask.strokes.is_empty();
    let weigh = |at: isize, out: &mut [f32]| mask.weigh(at as f64 - lead as f64, bin, least, out);
    match how {
        How::Level(inside, outside) => sides(s, |x, _| {
            let mut much = vec![0.0; bins];
            if whole {
                weigh(0, &mut much);
            }
            rework(x, n, |at, spec| {
                if !whole {
                    weigh(at, &mut much);
                }
                spec.iter_mut().zip(&much).for_each(|(c, w)| *c *= outside + (inside - outside) * w);
            })
        }),
        How::Blend => sides(s, |x, _| {
            // Every window's levels and how much of each is picked, then what each is brought down by.
            let (mut levels, mut picked): (Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new());
            rework(x, n, |at, spec| {
                levels.extend(spec.iter().map(|c| c.norm_sqr()));
                let from = picked.len();
                picked.resize(from + bins, 0.0);
                if whole && !(lead as isize..(lead + span) as isize).contains(&at) {
                    return;
                }
                weigh(at, &mut picked[from..]);
            });
            let count = levels.len() / bins;
            let mean = |k: usize, r: std::ops::Range<usize>| {
                let n = r.len() as f32;
                (n > 0.0).then(|| r.map(|w| levels[w * bins + k]).sum::<f32>() / n)
            };
            for k in 0..bins {
                let mut w = 0;
                while w < count {
                    if picked[w * bins + k] <= 0.0 {
                        w += 1;
                        continue;
                    }
                    let end = (w..count).find(|w| picked[w * bins + k] <= 0.0).unwrap_or(count);
                    let before = mean(k, w.saturating_sub(BESIDE)..w);
                    let after = mean(k, end..(end + BESIDE).min(count));
                    let (a, b) = match (before, after) {
                        (Some(a), Some(b)) => (a, b),
                        (a, b) => (a.or(b).unwrap_or(0.0), b.or(a).unwrap_or(0.0)),
                    };
                    let (a, b) = (a.max(1e-12).ln(), b.max(1e-12).ln());
                    for i in w..end {
                        let t = (i - w + 1) as f32 / (end - w + 1) as f32;
                        let to = (a + (b - a) * t).exp();
                        let gain = (to / levels[i * bins + k].max(1e-12)).sqrt().min(1.0);
                        let p = &mut picked[i * bins + k];
                        // From here on it holds the gain.
                        *p = 1.0 + (gain - 1.0) * *p;
                    }
                    (w..end).for_each(|i| picked[i * bins + k] -= 1.0);
                    w = end;
                }
            }
            let mut w = 0;
            rework(x, n, |_, spec| {
                spec.iter_mut().zip(&picked[w * bins..]).for_each(|(c, g)| *c *= 1.0 + g);
                w += 1;
            })
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, n: usize, level: f32) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * hz * TAU / RATE).sin() * level).collect()
    }

    /// The level of `x` at `hz`, 1 for a full sine.
    fn at(x: &[f32], hz: f32) -> f32 {
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let (sin, cos) = (f64::from(hz) * i as f64 / f64::from(RATE) * std::f64::consts::TAU).sin_cos();
            let w = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            (a, b) = (a + f64::from(*v) * w * cos, b + f64::from(*v) * w * sin);
        }
        (a.hypot(b) * 2.0 / x.len() as f64) as f32
    }

    fn stroke(points: &[(f64, f32)], reach: (f64, f32)) -> Stroke {
        let sight = Sight::new(RATE);
        Stroke { points: points.iter().map(|p| (p.0, sight.height(p.1))).collect(), reach, sight }
    }

    #[test]
    fn every_scale_goes_there_and_back() {
        for scale in Scale::ALL {
            let mut s = Sight { scale, ..Sight::new(RATE) };
            for hz in [60.0, 440.0, 9_000.0] {
                assert!((s.pitch(s.height(hz)) / hz - 1.0).abs() < 1e-3);
            }
            s.show(0.4, 0.6);
            assert!((s.shown(s.at(0.25)) - 0.25).abs() < 1e-3 && s.at(0.0) > s.pitch(0.39));
            s.show(0.9, 1.3);
            assert!((s.seen.0 - 0.6).abs() < 1e-6 && s.seen.1 <= 1.0 + 1e-6, "{:?}", s.seen);
        }
        assert_eq!(Sight::new(8_000.0).top, 4_000.0, "no pitches the sound cannot hold");
    }

    #[test]
    fn a_stroke_takes_out_what_it_goes_over_and_nothing_beside_it() {
        let n = 96_000;
        let both: Vec<f32> = tone(500.0, n, 0.3).iter().zip(tone(3_000.0, n, 0.3)).map(|(a, b)| a + b).collect();
        let s = Sample::mono(RATE, both);
        let mask = Mask {
            strokes: vec![stroke(&[(30_000.0, 3_000.0), (60_000.0, 3_000.0)], (4_000.0, 0.05))],
            ..Mask::default()
        };
        assert_eq!(mask.span(), Some((26_000.0, 64_000.0)));
        let out = paint(&s, &mask, How::Level(0.0, 1.0), 0, n).left;
        assert!(at(&out[34_000..56_000], 3_000.0) < 0.003, "{}", at(&out[34_000..56_000], 3_000.0));
        assert!((at(&out[34_000..56_000], 500.0) - 0.3).abs() < 0.002);
        for r in [2_000..22_000, 70_000..90_000] {
            assert!((at(&out[r], 3_000.0) - 0.3).abs() < 0.002, "before and after it");
        }
        // The same, told from a later start.
        let late = paint(&s, &mask.moved(-10_000.0), How::Level(0.0, 1.0), 10_000, n).left;
        assert!(late.iter().zip(&out).all(|(a, b)| (a - b).abs() < 1e-5));
    }

    #[test]
    fn overtones_go_with_the_note() {
        let n = 48_000;
        let mut x = tone(1_100.0, n, 0.2);
        for k in 1..6 {
            x.iter_mut().zip(tone(400.0 * k as f32, n, 0.1)).for_each(|(a, b)| *a += b);
        }
        let s = Sample::mono(RATE, x);
        let mask = Mask { band: Some((370.0, 430.0)), overtones: true, ..Mask::default() };
        let out = paint(&s, &mask, How::Level(0.0, 1.0), 0, n).left;
        let mid = 8_000..40_000;
        for k in 1..6 {
            assert!(at(&out[mid.clone()], 400.0 * k as f32) < 0.002, "{k}");
        }
        assert!((at(&out[mid], 1_100.0) - 0.2).abs() < 0.01);
    }

    #[test]
    fn what_breaks_in_is_blended_into_what_is_beside_it() {
        let n = 96_000;
        let mut x = tone(700.0, n, 0.2);
        for (i, v) in tone(2_500.0, 9_600, 0.5).iter().enumerate() {
            x[40_000 + i] += v;
        }
        let s = Sample::mono(RATE, x);
        let out = paint(&s, &Mask { band: Some((500.0, 6_000.0)), ..Mask::default() }, How::Blend, 38_000, 14_000).left;
        assert!(at(&out[41_000..48_000], 2_500.0) < 0.02, "{}", at(&out[41_000..48_000], 2_500.0));
        assert!((at(&out[41_000..48_000], 700.0) - 0.2).abs() < 0.02, "{}", at(&out[41_000..48_000], 700.0));
        assert!((at(&out[2_000..30_000], 700.0) - 0.2).abs() < 1e-3);
    }
}
