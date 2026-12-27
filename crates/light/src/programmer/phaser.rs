//! The effects engine: one wave per attribute over a run of fixtures, timed in beats from the grid,
//! its phase spread along the run in blocks, groups and wings.

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use serde::{Deserialize, Serialize};

use super::select::Spread;
use super::{Attribute, Values};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Sine,
    /// Rises then drops.
    Saw,
    /// Drops then rises.
    Ramp,
    Triangle,
    /// High for the duty share of each cycle.
    Square,
    /// Climbs in this many even stairs.
    Step(u8),
}

impl Shape {
    /// 0..=1 at phase `p` (cycles; only the fraction counts).
    pub fn wave(self, p: f32, duty: f32) -> f32 {
        let p = p.rem_euclid(1.0);
        match self {
            Shape::Sine => 0.5 - 0.5 * (TAU * p).cos(),
            Shape::Saw => p,
            Shape::Ramp => 1.0 - p,
            Shape::Triangle => 1.0 - (2.0 * p - 1.0).abs(),
            Shape::Square => f32::from(u8::from(p < duty)),
            Shape::Step(n) => {
                let n = f32::from(n.max(2));
                (p * n).floor() / (n - 1.0)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub attribute: Attribute,
    /// The run it spreads along, in order.
    pub fixtures: Vec<usize>,
    pub shape: Shape,
    pub low: f32,
    pub high: f32,
    /// Beats per cycle: 1 a beat, 0.5 twice a beat, 4 a bar of four.
    pub beats: f64,
    /// Degrees of phase from the first slot of the run to the last, 360 spreading a full cycle.
    pub phase: f32,
    /// Degrees the whole run starts at.
    pub offset: f32,
    /// Share of a cycle a square stays high.
    pub duty: f32,
    pub spread: Spread,
    /// Swings around the value underneath by low..high's size instead of setting it.
    pub relative: bool,
    /// 0..=1 how much of the effect shows, for fading it in and out.
    pub size: f32,
}

impl Effect {
    pub fn new(attribute: Attribute, fixtures: Vec<usize>, shape: Shape) -> Self {
        Self {
            attribute,
            fixtures,
            shape,
            low: 0.0,
            high: 1.0,
            beats: 1.0,
            phase: 0.0,
            offset: 0.0,
            duty: 0.5,
            spread: Spread::default(),
            relative: false,
            size: 1.0,
        }
    }

    /// A circle around each fixture's position: pan and tilt a quarter cycle apart.
    pub fn circle(fixtures: Vec<usize>, radius: f32, beats: f64) -> [Effect; 2] {
        let one = |a, offset| Effect {
            low: -radius,
            high: radius,
            beats,
            offset,
            relative: true,
            ..Effect::new(a, fixtures.clone(), Shape::Sine)
        };
        [one(Attribute::Pan, 0.0), one(Attribute::Tilt, 90.0)]
    }

    /// Level of the `i`th fixture of the run at `beat`, before any base value.
    pub fn level(&self, i: usize, beat: f64) -> f32 {
        let (k, count) = self.spread.slot(i, self.fixtures.len());
        let cycle = if self.beats > 0.0 { (beat / self.beats).rem_euclid(1.0) as f32 } else { 0.0 };
        let p = cycle + (self.offset + self.phase * k as f32 / count.max(1) as f32) / 360.0;
        self.low + (self.high - self.low) * self.shape.wave(p, self.duty)
    }

    /// Lays the effect over `out` at `beat`.
    pub fn apply(&self, out: &mut BTreeMap<usize, Values>, beat: f64) {
        let a = self.attribute;
        for (i, &f) in self.fixtures.iter().enumerate() {
            let v = out.entry(f).or_default();
            let base = v.get(&a).copied().unwrap_or_else(|| resting(a));
            let wave = self.level(i, beat);
            let target = if self.relative { base + wave - (self.low + self.high) / 2.0 } else { wave };
            let mixed = base + (target - base) * self.size.clamp(0.0, 1.0);
            v.insert(a, if a.snaps() { mixed.round().max(0.0) } else { mixed.clamp(0.0, 1.0) });
        }
    }
}

/// What an attribute sits at when nothing sets it.
pub fn resting(a: Attribute) -> f32 {
    match a {
        Attribute::Pan | Attribute::Tilt => 0.5,
        Attribute::Iris | Attribute::Red | Attribute::Green | Attribute::Blue => 1.0,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn shapes_run_low_to_high() {
        assert!(close(Shape::Sine.wave(0.0, 0.5), 0.0) && close(Shape::Sine.wave(0.5, 0.5), 1.0));
        assert!(close(Shape::Saw.wave(1.25, 0.5), 0.25) && close(Shape::Ramp.wave(0.25, 0.5), 0.75));
        assert!(close(Shape::Triangle.wave(0.75, 0.5), 0.5));
        assert_eq!((Shape::Square.wave(0.2, 0.25), Shape::Square.wave(0.3, 0.25)), (1.0, 0.0));
        let steps: Vec<f32> = [0.1, 0.4, 0.6, 0.9].iter().map(|&p| Shape::Step(4).wave(p, 0.5)).collect();
        assert!(close(steps[0], 0.0) && close(steps[1], 1.0 / 3.0) && close(steps[3], 1.0));
    }

    #[test]
    fn phase_spreads_a_chase_across_the_run_on_the_beat() {
        let chase = Effect {
            duty: 0.25,
            phase: -360.0,
            beats: 4.0,
            ..Effect::new(Attribute::Dimmer, vec![0, 1, 2, 3], Shape::Square)
        };
        let lit = |beat| (0..4).filter(|&i| chase.level(i, beat) > 0.5).collect::<Vec<_>>();
        assert_eq!(lit(0.5), vec![0]);
        assert_eq!(lit(1.5), vec![1]);
        assert_eq!(lit(3.5), vec![3]);
        assert_eq!(lit(4.5), vec![0]);
    }

    #[test]
    fn wings_and_blocks_share_phase() {
        let mut e = Effect { phase: 360.0, ..Effect::new(Attribute::Dimmer, (0..6).collect(), Shape::Saw) };
        e.spread.wings = 2;
        assert!(close(e.level(0, 0.0), e.level(5, 0.0)) && close(e.level(1, 0.2), e.level(4, 0.2)));
        assert!(!close(e.level(0, 0.0), e.level(1, 0.0)));
        e.spread = Spread { blocks: 3, ..Spread::default() };
        assert!(close(e.level(0, 0.3), e.level(2, 0.3)) && close(e.level(3, 0.3), e.level(5, 0.3)));
        assert!(close(e.level(3, 0.0), 0.5));
    }

    #[test]
    fn relative_effects_swing_around_the_base_and_size_fades_them() {
        let [pan, tilt] = Effect::circle(vec![4], 0.1, 2.0);
        let mut out: BTreeMap<usize, Values> = [(4, [(Attribute::Pan, 0.3)].into())].into();
        pan.apply(&mut out, 0.0);
        tilt.apply(&mut out, 0.0);
        assert!(close(out[&4][&Attribute::Pan], 0.2) && close(out[&4][&Attribute::Tilt], 0.5));
        let mut half = Effect { size: 0.5, ..Effect::new(Attribute::Dimmer, vec![0], Shape::Square) };
        let mut out = BTreeMap::new();
        half.apply(&mut out, 0.0);
        assert!(close(out[&0][&Attribute::Dimmer], 0.5));
        half.attribute = Attribute::Gobo;
        half.high = 3.0;
        half.size = 1.0;
        half.apply(&mut out, 0.0);
        assert_eq!(out[&0][&Attribute::Gobo], 3.0);
    }
}
