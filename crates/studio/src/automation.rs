//! Automation: points per knob joined by shaped lines, laid out as segments the audio thread walks.

use serde::{Deserialize, Serialize};

use crate::param::ParamId;
use crate::tempo::Tick;

/// How a value goes from one point to the next.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Ease {
    /// Stays, then jumps at the next point.
    Hold,
    /// A single bend: 0 straight, towards 1 late, towards -1 early.
    Curve(f32),
    /// An S: 0 straight, towards 1 steep in the middle, towards -1 flat there.
    Smooth(f32),
    /// This many equal stairs.
    Steps(u8),
    /// Swings between the two values this many times, ending on the second.
    Wave(u8),
}

impl Default for Ease {
    fn default() -> Self {
        Self::LINE
    }
}

/// `t` bent by `tension`, from 0 to 1 without an exponential.
fn bent(t: f32, tension: f32) -> f32 {
    let x = tension.clamp(-0.98, 0.98);
    let c = (1.0 + x) / (1.0 - x);
    t / (t + (1.0 - t) * c)
}

impl Ease {
    pub const LINE: Self = Self::Curve(0.0);

    /// The share of the way travelled at share `t` of the time; 0 at 0 and 1 at 1.
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if t >= 1.0 {
            return 1.0;
        }
        match self {
            Self::Hold => 0.0,
            Self::Curve(x) => bent(t, x),
            Self::Smooth(x) if t < 0.5 => 0.5 * bent(2.0 * t, x),
            Self::Smooth(x) => 1.0 - 0.5 * bent(2.0 - 2.0 * t, x),
            Self::Steps(n) => {
                let n = f32::from(n.max(1));
                (t * n).floor() / n
            }
            Self::Wave(n) => {
                let halves = f32::from(n.max(1)) * 2.0 - 1.0;
                0.5 - 0.5 * (std::f32::consts::PI * halves * t).cos()
            }
        }
    }

    /// The shapes before and after a cut at share `t` of the way, together drawing what this one drew. A bend stays
    /// a bend exactly; the shapes that are more than one bend give none and are cut from their [`Ease::parts`].
    pub fn cut(self, t: f32) -> Option<(Self, Self)> {
        let Self::Curve(x) = self else { return (self == Self::Hold).then_some((self, self)) };
        let x = x.clamp(-0.98, 0.98);
        let c = (1.0 + x) / (1.0 - x);
        let after = t + (1.0 - t) * c;
        let bend = |c: f32| Self::Curve((c - 1.0) / (c + 1.0));
        Some((bend(c / after), bend(after)))
    }

    /// The shape as single bends and holds: each part's first share of the time, its level there and its own shape.
    pub fn parts(self) -> Vec<(f32, f32, Self)> {
        match self {
            Self::Hold | Self::Curve(_) => vec![(0.0, 0.0, self)],
            Self::Smooth(x) => vec![(0.0, 0.0, Self::Curve(x)), (0.5, 0.5, Self::Curve(-x))],
            Self::Steps(n) => {
                let n = n.max(1);
                (0..n).map(|k| f32::from(k) / f32::from(n)).map(|s| (s, s, Self::Hold)).collect()
            }
            Self::Wave(n) => {
                let lines = (u32::from(n.max(1)) * 2 - 1) * 8;
                (0..lines).map(|k| k as f32 / lines as f32).map(|t| (t, self.at(t), Self::LINE)).collect()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub tick: Tick,
    pub value: f32,
    /// How it goes to the next point.
    #[serde(default)]
    pub ease: Ease,
}

impl Point {
    /// A point joined to the next by a straight line.
    pub fn new(tick: Tick, value: f32) -> Self {
        Self { tick, value, ease: Ease::LINE }
    }
}

/// What a lane's values are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scale {
    /// The knob's own units.
    #[default]
    Units,
    /// A fader's level (1 is unity), so a line is drawn straight in level and heard in decibels.
    Level,
    /// The knob's own units, moved by ratio as frequencies are; all above 0.
    Ratio,
}

/// One stretch of automation. Several lanes may turn one knob: the one that started last leads, and its last
/// value holds until another starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub param: ParamId,
    /// In tick order.
    pub points: Vec<Point>,
    #[serde(default = "on")]
    pub enabled: bool,
    #[serde(default)]
    pub scale: Scale,
}

fn on() -> bool {
    true
}

impl Lane {
    pub fn new(param: ParamId) -> Self {
        Self { param, points: Vec::new(), enabled: true, scale: Scale::Units }
    }

    /// Adds a point, replacing the value of one at the same tick.
    pub fn put(&mut self, tick: Tick, value: f32) {
        match self.points.binary_search_by_key(&tick, |p| p.tick) {
            Ok(i) => self.points[i].value = value,
            Err(i) => self.points.insert(i, Point::new(tick, value)),
        }
    }
}

/// From one point to the next, in ticks.
#[derive(Clone, Copy, Debug)]
struct Segment {
    from: f64,
    /// One over its length in ticks; 0 for one that only holds `a`.
    per: f64,
    a: f32,
    b: f32,
    ease: Ease,
    scale: Scale,
}

/// Every lane of one knob, walked by the audio thread.
#[derive(Clone, Debug)]
pub(crate) struct Compiled {
    pub param: ParamId,
    /// The knob's own value, heard before the first segment.
    base: f32,
    segments: Vec<Segment>,
    /// The segment last read, and the value last given.
    at: usize,
    last: f32,
}

/// One walk per knob turned by `lanes`; `own` gives a knob's own value.
pub(crate) fn compile<'a>(
    lanes: impl Iterator<Item = &'a Lane>,
    own: impl Fn(ParamId) -> Option<f32>,
) -> Vec<Compiled> {
    let mut lanes: Vec<&Lane> = lanes.filter(|l| l.enabled && !l.points.is_empty()).collect();
    lanes.sort_by_key(|l| (l.param.pack(), l.points[0].tick));
    let mut out: Vec<Compiled> = Vec::new();
    for lane in lanes {
        if out.last().is_none_or(|c| c.param != lane.param) {
            let base = own(lane.param).unwrap_or(lane.points[0].value);
            out.push(Compiled { param: lane.param, base, segments: Vec::new(), at: 0, last: f32::NAN });
        }
        let Some(c) = out.last_mut() else { continue };
        let start = lane.points[0].tick as f64;
        c.segments.truncate(c.segments.partition_point(|s| s.from < start));
        let scale = lane.scale;
        let read = |v: f32| if scale == Scale::Ratio { v.max(1e-6).ln() } else { v };
        for (i, p) in lane.points.iter().enumerate() {
            let (b, per) = match lane.points.get(i + 1) {
                Some(q) if q.tick > p.tick => (read(q.value), 1.0 / (q.tick - p.tick) as f64),
                // Points on one tick jump: the last of them leads.
                Some(_) => continue,
                None => (read(p.value), 0.0),
            };
            c.segments.push(Segment { from: p.tick as f64, per, a: read(p.value), b, ease: p.ease, scale });
        }
    }
    out
}

impl Compiled {
    fn value_at(&mut self, tick: f64) -> f32 {
        let s = &self.segments;
        // Nearly always the segment read last, or the one after it.
        let here = |i: usize| s[i].from <= tick && s.get(i + 1).is_none_or(|n| n.from > tick);
        if !here(self.at) {
            self.at = if self.at + 1 < s.len() && here(self.at + 1) {
                self.at + 1
            } else {
                match s.partition_point(|q| q.from <= tick) {
                    0 => {
                        self.at = 0;
                        return self.base;
                    }
                    i => i - 1,
                }
            };
        }
        let q = &s[self.at];
        let v = if q.per == 0.0 || q.a == q.b {
            q.a
        } else {
            q.a + (q.b - q.a) * q.ease.at(((tick - q.from) * q.per) as f32)
        };
        match q.scale {
            Scale::Units => v,
            Scale::Level => crate::dsp::gain_to_db(v.max(0.001)),
            Scale::Ratio => v.exp(),
        }
    }

    /// The knob's value at `tick`, when it is not the one given last.
    pub fn step(&mut self, tick: f64) -> Option<f32> {
        let v = self.value_at(tick);
        (v != self.last).then(|| {
            self.last = v;
            v
        })
    }
}

/// What the knobs `lanes` turn are put to at each of `ticks`, wherever that is news: for a sound outside that is told
/// rather than rendered.
pub fn moves(lanes: &[Lane], ticks: impl Iterator<Item = Tick>) -> Vec<(ParamId, Tick, f32)> {
    let mut knobs = compile(lanes.iter(), |_| None);
    let from = |k: &Compiled| k.segments.first().map_or(f64::MAX, |s| s.from);
    let mut out = Vec::new();
    for tick in ticks {
        for k in knobs.iter_mut().filter(|k| from(k) <= tick as f64) {
            out.extend(k.step(tick as f64).map(|v| (k.param, tick, v)));
        }
    }
    out
}

/// Points along recorded moves `(at, value)` that stay within `tolerance` of every one, as few as the moves need.
/// `at` must not go back.
pub fn thinned(moves: &[(f32, f32)], tolerance: f32) -> Vec<(f32, f32)> {
    if moves.len() < 3 {
        return moves.to_vec();
    }
    let mut keep = vec![false; moves.len()];
    (keep[0], keep[moves.len() - 1]) = (true, true);
    let mut open = vec![(0, moves.len() - 1)];
    while let Some((a, b)) = open.pop() {
        let (p, q) = (moves[a], moves[b]);
        let slope = (q.1 - p.1) / (q.0 - p.0).max(1e-9);
        let off = |m: &(f32, f32)| (m.1 - (p.1 + slope * (m.0 - p.0))).abs();
        let far = (a + 1..b).max_by(|&i, &j| off(&moves[i]).total_cmp(&off(&moves[j])));
        if let Some(i) = far.filter(|&i| off(&moves[i]) > tolerance) {
            keep[i] = true;
            open.extend([(a, i), (i, b)]);
        }
    }
    moves.iter().zip(keep).filter_map(|(m, k)| k.then_some(*m)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::param::Slot;

    fn lane(points: &[(Tick, f32)]) -> Lane {
        let mut l = Lane::new(ParamId::new(1, Slot::Strip, 0));
        for &(t, v) in points {
            l.put(t, v);
        }
        l
    }

    fn one(lanes: &[Lane]) -> Compiled {
        let mut c = compile(lanes.iter(), |_| Some(9.0));
        assert_eq!(c.len(), 1);
        c.remove(0)
    }

    #[test]
    fn lanes_join_points_with_lines_and_the_knob_keeps_its_own_value_before_them() {
        let mut c = one(&[lane(&[(960, 1.0), (480, 0.0), (1920, -1.0)])]);
        assert_eq!(c.value_at(100.0), 9.0);
        assert!((c.value_at(720.0) - 0.5).abs() < 1e-6);
        assert!(c.value_at(1440.0).abs() < 1e-6);
        assert_eq!(c.value_at(1e9), -1.0);
        assert_eq!(c.value_at(0.0), 9.0, "and again after going back");
    }

    #[test]
    fn a_later_lane_takes_over_and_the_last_value_holds_between_them() {
        let mut c = one(&[lane(&[(500, 5.0), (600, 6.0)]), lane(&[(0, 0.0), (1000, 1.0)]), lane(&[(900, 2.0)])]);
        assert!((c.value_at(400.0) - 0.4).abs() < 1e-6);
        assert!((c.value_at(550.0) - 5.5).abs() < 1e-6);
        assert_eq!(c.value_at(899.0), 6.0);
        assert_eq!(c.value_at(950.0), 2.0);
    }

    #[test]
    fn a_step_gives_only_changes() {
        let mut c = one(&[lane(&[(0, 0.5), (100, 0.5), (200, 1.0)])]);
        assert_eq!(c.step(0.0), Some(0.5));
        assert_eq!(c.step(50.0), None);
        assert_eq!(c.step(150.0), Some(0.75));
        assert_eq!(c.step(50.0), Some(0.5));
    }

    #[test]
    fn every_ease_runs_from_the_first_value_to_the_second() {
        for e in [Ease::Hold, Ease::Curve(0.7), Ease::Curve(-1.0), Ease::Smooth(0.5), Ease::Steps(4), Ease::Wave(3)] {
            assert!(e.at(0.0).abs() < 1e-6 && e.at(1.0) == 1.0, "{e:?}");
            assert!((0..=100).all(|i| (-1e-6..=1.0 + 1e-6).contains(&e.at(i as f32 / 100.0))), "{e:?}");
        }
        assert!(Ease::Curve(0.5).at(0.5) < 0.5 && Ease::Curve(-0.5).at(0.5) > 0.5);
        assert!((Ease::Smooth(0.5).at(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(Ease::Steps(4).at(0.3), 0.25);
        assert_eq!(Ease::Hold.at(0.99), 0.0);
        assert!((Ease::Wave(2).at(1.0 / 3.0) - 1.0).abs() < 1e-5, "up once before it ends");
    }

    #[test]
    fn a_cut_shape_draws_the_same_line() {
        for e in [Ease::Curve(0.6), Ease::Curve(-0.3), Ease::Hold] {
            let (before, after) = e.cut(0.3).unwrap();
            let mid = e.at(0.3);
            for k in 0..20 {
                let t = k as f32 / 20.0;
                assert!((before.at(t) * mid - e.at(0.3 * t)).abs() < 1e-5, "{e:?} at {t}");
                assert!((mid + after.at(t) * (1.0 - mid) - e.at(0.3 + 0.7 * t)).abs() < 1e-5, "{e:?} at {t}");
            }
        }
        for e in [Ease::Smooth(0.5), Ease::Steps(3), Ease::Wave(2)] {
            let parts = e.parts();
            for k in 0..100 {
                let t = k as f32 / 100.0;
                let i = parts.partition_point(|p| p.0 <= t) - 1;
                let (from, level, shape) = parts[i];
                let (to, next) = parts.get(i + 1).map_or((1.0, 1.0), |p| (p.0, p.1));
                let got = level + (next - level) * shape.at((t - from) / (to - from));
                assert!((got - e.at(t)).abs() < 0.02, "{e:?} at {t}: {got}");
            }
        }
    }

    #[test]
    fn a_ratio_lane_passes_the_geometric_middle() {
        let mut l = lane(&[(0, 100.0), (100, 10_000.0)]);
        l.scale = Scale::Ratio;
        assert!((one(&[l]).value_at(50.0) - 1000.0).abs() < 0.1);
    }

    #[test]
    fn a_level_lane_is_straight_in_level() {
        let mut l = lane(&[(0, 0.0), (100, 1.0)]);
        l.scale = Scale::Level;
        let mut c = one(&[l]);
        assert!((c.value_at(50.0) + 6.0206).abs() < 1e-3);
    }

    #[test]
    fn recorded_moves_thin_to_the_points_that_matter() {
        let moves: Vec<(f32, f32)> = (0..=1000).map(|i| (i as f32, if i < 500 { i as f32 } else { 500.0 })).collect();
        assert_eq!(thinned(&moves, 0.5), [(0.0, 0.0), (500.0, 500.0), (1000.0, 500.0)]);
    }
}
