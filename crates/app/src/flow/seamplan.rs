//! Plans from real seams, then new ones: the seams real DJs played nearest this pair are warped onto its swap points
//! and bars, then mutated into each shape (cut, blend, build, teaser, acapella, bass swap, wordplay, layered).
//! The judge and clean checks score them; the last shape is not repeated and each shape's lean learns from thumbs.

use super::compose::{self, Layer, Move};
use super::points::Point;
use super::{Aura, Kind, Plan};
use std::sync::Mutex;

/// The transition shapes a set varies between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    FastCut,
    SlowBlend,
    Build,
    Teaser,
    Acapella,
    BassSwap,
    Wordplay,
    Layered,
}

impl Shape {
    pub const ALL: [Self; 8] = [
        Self::FastCut,
        Self::SlowBlend,
        Self::Build,
        Self::Teaser,
        Self::Acapella,
        Self::BassSwap,
        Self::Wordplay,
        Self::Layered,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|&s| s == self).unwrap_or(0)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::FastCut => "fast cut",
            Self::SlowBlend => "slow blend",
            Self::Build => "build",
            Self::Teaser => "teaser",
            Self::Acapella => "acapella over instrumental",
            Self::BassSwap => "bass swap",
            Self::Wordplay => "wordplay",
            Self::Layered => "layered",
        }
    }

    /// What a plan sounds like as a shape: layering first (3-5 sources), then what its base does.
    pub fn of(p: &Plan) -> Self {
        let layers: Vec<&Layer> = p.layers.iter().flatten().collect();
        let tease = layers.iter().any(|l| matches!(l.mv, Move::Sample { how: super::capture::Use::Tease, .. }));
        if sources(p) >= 3 {
            Self::Layered
        } else if tease {
            Self::Teaser
        } else if layers.iter().any(|l| l.words)
            || matches!(p.trigger, Some((_, super::Act::Scratch(s))) if matches!(s.from, super::ScratchFrom::Word(..)))
        {
            Self::Wordplay
        } else if p.kind == Kind::VocalHandoff {
            Self::Acapella
        } else if matches!(p.kind, Kind::RollBuild) || matches!(p.pad, Some((super::pads::Use::Riser, _))) {
            Self::Build
        } else if p.kind.blend() && p.stems && p.swap > 0.0 && p.swap < p.bars {
            Self::BassSwap
        } else if p.kind.blend() && p.bars >= 8.0 {
            Self::SlowBlend
        } else if p.bars <= 2.0 || !p.kind.blend() {
            Self::FastCut
        } else {
            Self::SlowBlend
        }
    }
}

/// Sources heard at once: the two songs, plus each pad part, captured sample or station heard over them.
pub fn sources(p: &Plan) -> usize {
    let extra = p.layers.iter().flatten().filter(|l| matches!(l.mv, Move::Pad { .. } | Move::Sample { .. })).count();
    2 + extra + usize::from(p.pad.is_some())
}

/// Where a plan came from, for the novelty share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Real,
    Mutated,
}

/// Nearest seams drawn on per swap point, and the seams sampled from them.
const K: usize = 8;
const DRAWS: usize = 3;

fn next(seed: &mut u64) -> f64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

/// A real seam's overlap on the pair's bars: whole bars, a power of two for a blend.
fn warp_bars(ov: f32, cut: bool) -> f64 {
    if cut {
        return f64::from(ov.round().clamp(1.0, 2.0));
    }
    let b = f64::from(ov.max(1.0)).log2().round().clamp(0.0, 5.0);
    2f64.powf(b)
}

/// The k real seams nearest a pair at a swap point, by where A is left and B entered and the key move it needs.
fn nearest(a: &Aura, b: &Aura, pt: &Point, cut: bool) -> Vec<super::imitate::Seam> {
    let share = |t: f64, l: f64| if l > 0.0 { (t / l).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let need = match (a.key, b.key) {
        (Some(x), Some(y)) => {
            let d = (i32::from(x.tonic) - i32::from(y.tonic)).rem_euclid(12);
            if d > 6 { d - 12 } else { d }
        }
        _ => 0,
    };
    let mut v: Vec<(f32, super::imitate::Seam)> =
        super::imitate::near(share(pt.out_at, a.length), share(pt.in_at, b.length), cut)
            .into_iter()
            .map(|s| ((i32::from(s.key) - need).abs() as f32 * 0.05, *s))
            .collect();
    v.sort_by(|x, y| x.0.total_cmp(&y.0));
    v.into_iter().take(K).map(|(_, s)| s).collect()
}

/// A real seam warped onto a swap point: A hands over at the point, the blend's middle on it.
fn warp(a: &Aura, b: &Aura, base: &Plan, pt: &Point, s: &super::imitate::Seam) -> Plan {
    let cut = s.ov <= 2.0;
    let bars = warp_bars(s.ov, cut);
    let mut p = *base;
    p.bars = bars;
    p.kind = if cut {
        if s.ov <= 1.0 { Kind::DropCut } else { Kind::PowerCut }
    } else if s.stall > 0.3 {
        Kind::LoopBridge
    } else {
        Kind::LongBlend
    };
    let lead = if cut { bars } else { bars * 0.5 };
    p.out_at = snap(a, pt.out_at - lead * a.bar);
    p.in_at = if cut { pt.in_at } else { snap(b, (pt.in_at - lead * b.bar).max(b.first)) };
    p.swap = if cut { bars } else { (bars * 0.5).round().max(1.0) };
    p.shift = s.key.clamp(-2, 2);
    p.double_vocal = false;
    p.layers = [None; compose::MAX_EXTRA];
    p
}

/// A time on the song's bar grid, when it has one.
fn snap(a: &Aura, t: f64) -> f64 {
    if !a.grid || a.bar <= 0.0 {
        return t.max(0.0);
    }
    (a.first + ((t - a.first) / a.bar).round() * a.bar).max(0.0)
}

/// The plan reshaped into `shape`, None when the pair has nothing for it.
fn mutate(a: &Aura, b: &Aura, p: &Plan, pt: &Point, shape: Shape) -> Option<Plan> {
    let mut q = *p;
    match shape {
        Shape::FastCut => {
            q.kind = Kind::DropCut;
            q.bars = 1.0;
            q.out_at = snap(a, pt.out_at - a.bar);
            q.in_at = pt.in_at;
            q.swap = 1.0;
        }
        Shape::SlowBlend => {
            q.kind = Kind::LongBlend;
            q.bars = (p.bars * 2.0).clamp(8.0, 32.0);
            q.out_at = snap(a, pt.out_at - q.bars * 0.5 * a.bar);
            q.in_at = snap(b, (pt.in_at - q.bars * 0.5 * b.bar).max(b.first));
            q.swap = q.bars * 0.5;
        }
        Shape::Build => {
            q.kind = Kind::RollBuild;
            q.bars = if p.bars >= 8.0 { 8.0 } else { 4.0 };
            q.out_at = snap(a, pt.out_at - q.bars * a.bar);
            q.in_at = pt.in_at;
            q.swap = q.bars;
        }
        Shape::Teaser => {
            // B's sample heard over A two bars in, the real hand-over later at the point.
            let l = Layer {
                side: 0,
                mv: Move::Sample { at: 0.0, bars: 2.0, how: super::capture::Use::Tease },
                words: false,
            };
            q = compose::with(&q, l)?;
        }
        Shape::Acapella => {
            if !(a.stems || b.stems) {
                return None;
            }
            q.kind = Kind::VocalHandoff;
            q.stems = true;
            q.double_vocal = false;
            q.bars = p.bars.clamp(4.0, 16.0);
            q.out_at = snap(a, pt.out_at - q.bars * 0.5 * a.bar);
            q.in_at = snap(b, (pt.in_at - q.bars * 0.5 * b.bar).max(b.first));
            q.swap = q.bars * 0.5;
        }
        Shape::BassSwap => {
            q.kind = Kind::LongBlend;
            q.stems = a.stems && b.stems;
            if !q.stems {
                return None;
            }
            q.bars = p.bars.clamp(4.0, 16.0);
            q.swap = (q.bars * 0.5).round();
        }
        Shape::Wordplay => {
            pt.words.as_ref()?;
            q.kind = Kind::DropCut;
            q.bars = 1.0;
            q.out_at = snap(a, pt.out_at - a.bar);
            q.in_at = pt.in_at;
            q.swap = 1.0;
        }
        Shape::Layered => return None,
    }
    (q != *p || shape == Shape::Teaser).then_some(q)
}

/// The clean checks: one vocal and one bass at a time, at most five sources, on the grid.
pub fn clean(a: &Aura, b: &Aura, p: &Plan) -> bool {
    let on = |x: &Aura, t: f64| {
        !x.grid || x.bar <= 0.0 || {
            let f = (t - x.first) / x.bar * x.meter.max(1) as f64;
            (f - f.round()).abs() < 0.05
        }
    };
    let one_bass = !p.kind.blend() || (p.swap >= 0.0 && p.swap <= p.bars);
    let one_vocal = !p.double_vocal;
    let whole = (p.bars - p.bars.round()).abs() < 1e-6 || !(a.grid && b.grid);
    one_bass && one_vocal && whole && sources(p) <= 5 && on(a, p.out_at) && compose::fits(p)
}

/// Retrieved and mutated plans for a pair at its swap points, each with its origin.
pub fn plans(a: &Aura, b: &Aura, base: &Plan, pts: &[Point], seed: &mut u64) -> Vec<(Plan, Origin, bool)> {
    let mut out = Vec::new();
    if !(a.grid && b.grid) || a.bar <= 0.0 || b.bar <= 0.0 {
        return out;
    }
    for pt in pts {
        for cut in [true, false] {
            let near = nearest(a, b, pt, cut);
            if near.is_empty() {
                continue;
            }
            for _ in 0..DRAWS {
                let s = near[(next(seed) * near.len() as f64) as usize % near.len()];
                let real = warp(a, b, base, pt, &s);
                out.push((real, Origin::Real, pt.words.is_some()));
                for shape in Shape::ALL {
                    if next(seed) < 0.5 {
                        continue;
                    }
                    if let Some(m) = mutate(a, b, &real, pt, shape) {
                        out.push((m, Origin::Mutated, shape == Shape::Wordplay));
                    }
                }
            }
        }
    }
    out.retain(|(p, ..)| clean(a, b, p));
    if let Ok(mut m) = made().lock() {
        m.clear();
        m.extend(out.iter().filter(|(_, o, _)| *o == Origin::Mutated).map(|(p, ..)| tag(p)));
    }
    out
}

type Tag = (usize, u64, u64, u64);

fn tag(p: &Plan) -> Tag {
    (Kind::ALL.iter().position(|&k| k == p.kind).unwrap_or(0), p.out_at.to_bits(), p.in_at.to_bits(), p.bars.to_bits())
}

fn made() -> &'static Mutex<Vec<Tag>> {
    static M: Mutex<Vec<Tag>> = Mutex::new(Vec::new());
    &M
}

/// Whether the plan's base is one of the last pair's mutations rather than a real seam or the planner's own.
pub fn novel(p: &Plan) -> bool {
    made().lock().is_ok_and(|m| m.contains(&tag(p)))
}

/// Score margin a repeat of the last shape must win by.
pub const FAR: f32 = 0.75;

/// Each shape's learned lean, the last chosen shape, and how many chosen plans were real or new.
pub struct Memory {
    lean: [f32; 8],
    pub last: Option<Shape>,
    pub played: Option<Shape>,
    pub real: u32,
    pub novel: u32,
}

pub fn memory() -> &'static Mutex<Memory> {
    static M: Mutex<Memory> = Mutex::new(Memory { lean: [0.0; 8], last: None, played: None, real: 0, novel: 0 });
    &M
}

impl Memory {
    pub fn lean(&self, s: Shape) -> f32 {
        self.lean[s.index()]
    }

    /// A like or dislike of the mix just heard moves its shape's lean; nothing else is a signal.
    pub fn thumb(&mut self, good: bool) {
        if let Some(s) = self.played {
            let l = &mut self.lean[s.index()];
            *l = (*l + if good { 0.2 } else { -0.2 }).clamp(-1.0, 1.0);
        }
    }
}

/// Puts the best plan of a different shape first when the top repeats the last shape and is not far ahead.
pub fn vary<T>(scored: &mut [(f32, Plan, T)], last: Option<Shape>) {
    let Some(last) = last else { return };
    if scored.first().is_none_or(|s| Shape::of(&s.1) != last) {
        return;
    }
    let Some(i) = scored.iter().position(|s| Shape::of(&s.1) != last) else { return };
    if scored[0].0 - scored[i].0 < FAR {
        scored[..=i].rotate_right(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_warp_to_whole_lines() {
        assert_eq!(warp_bars(0.4, true), 1.0);
        assert_eq!(warp_bars(13.0, false), 16.0);
        assert_eq!(warp_bars(90.0, false), 32.0);
    }

    #[test]
    fn same_shape_moves_aside_unless_far_ahead() {
        let mut p = Plan {
            kind: Kind::LongBlend,
            out_at: 100.0,
            in_at: 0.0,
            bars: 16.0,
            swap: 8.0,
            rate: [0.0; 2],
            shift: 0,
            looped: None,
            double_vocal: false,
            stems: false,
            ride: None,
            curve: super::super::Curve::PRIOR,
            trigger: None,
            pad: None,
            fx: None,
            station: None,
            pattern: None,
            loop_move: None,
            layers: [None; compose::MAX_EXTRA],
            id: 0,
            meter: [4.0; 2],
        };
        p.kind = Kind::DropCut;
        p.bars = 1.0;
        let mut q = p;
        q.kind = Kind::LongBlend;
        q.bars = 16.0;
        let mut s = vec![(1.0, p, ()), (0.8, q, ())];
        vary(&mut s, Some(Shape::FastCut));
        assert_eq!(Shape::of(&s[0].1), Shape::SlowBlend);
        let mut s = vec![(2.0, p, ()), (0.8, q, ())];
        vary(&mut s, Some(Shape::FastCut));
        assert_eq!(Shape::of(&s[0].1), Shape::FastCut);
    }
}
