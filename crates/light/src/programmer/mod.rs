//! The programmer: the fixtures picked right now and the attribute values being edited for them,
//! which take over the output above every playback until they are cleared.

pub mod color;
pub mod dmx;
pub mod phaser;
pub mod preset;
pub mod select;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use phaser::Effect;
use preset::Presets;
use select::{Selection, Spread};

/// One thing about a fixture that can be set, as a level the fixture's channels are worked out from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Attribute {
    /// 0..=1 brightness.
    Dimmer,
    /// The colour wanted, linear 0..=1 each, mixed onto whatever emitters the fixture has.
    Red,
    Green,
    Blue,
    /// Extra emitters set by hand; left out, they are worked out from the colour.
    White,
    Amber,
    Uv,
    /// 0..=1 across the fixture's travel, 0.5 straight ahead; sent with the fine channel.
    Pan,
    Tilt,
    Zoom,
    Focus,
    /// 1 is fully open.
    Iris,
    /// A wheel slot number, 0 the first (usually open).
    Gobo,
    GoboRotation,
    /// A prism slot number, 0 out.
    Prism,
    Frost,
    /// 0 is an open shutter, above that the strobe rate.
    Strobe,
    /// A macro, lamp or reset slot of the fixture's control channel, 0 the first; untouched, it rests.
    Control,
}

/// The groups attributes are presented, stored and timed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Family {
    Intensity,
    Color,
    Position,
    Beam,
}

impl Attribute {
    pub const ALL: [Attribute; 18] = [
        Attribute::Dimmer,
        Attribute::Red,
        Attribute::Green,
        Attribute::Blue,
        Attribute::White,
        Attribute::Amber,
        Attribute::Uv,
        Attribute::Pan,
        Attribute::Tilt,
        Attribute::Zoom,
        Attribute::Focus,
        Attribute::Iris,
        Attribute::Gobo,
        Attribute::GoboRotation,
        Attribute::Prism,
        Attribute::Frost,
        Attribute::Strobe,
        Attribute::Control,
    ];

    pub fn family(self) -> Family {
        use Attribute::*;
        match self {
            Dimmer => Family::Intensity,
            Red | Green | Blue | White | Amber | Uv => Family::Color,
            Pan | Tilt => Family::Position,
            Zoom | Focus | Iris | Gobo | GoboRotation | Prism | Frost | Strobe | Control => Family::Beam,
        }
    }

    /// Slot choices jump instead of fading through the slots between.
    pub fn snaps(self) -> bool {
        matches!(self, Attribute::Gobo | Attribute::Prism | Attribute::Control)
    }
}

/// A programmed value: a level of its own or a reference to a preset, so editing the preset changes it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Level(f32),
    Preset(u32),
}

/// Resolved levels of one fixture.
pub type Values = BTreeMap<Attribute, f32>;

/// Programmed values of many fixtures, by patch index.
pub type Programming = BTreeMap<usize, BTreeMap<Attribute, Value>>;

/// Turns programming into levels, looking presets up; references to missing presets drop out.
pub fn resolve(programming: &Programming, presets: &Presets) -> BTreeMap<usize, Values> {
    programming
        .iter()
        .map(|(&f, attrs)| {
            let v = attrs
                .iter()
                .filter_map(|(&a, &v)| match v {
                    Value::Level(l) => Some((a, l)),
                    Value::Preset(id) => presets.level(id, f, a).map(|l| (a, l)),
                })
                .collect();
            (f, v)
        })
        .collect()
}

/// Steps through the selection one fixture at a time, lit open white so it can be found on stage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Highlight {
    /// Index into the selection of the fixture lit.
    pub step: usize,
    /// Dimmer of the other selected fixtures while stepping, when it is set.
    pub lowlight: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Programmer {
    pub selection: Selection,
    /// Only touched attributes are here, and only they get stored.
    pub values: Programming,
    pub effects: Vec<Effect>,
    pub highlight: Option<Highlight>,
}

impl Programmer {
    /// Sets one attribute on every selected fixture.
    pub fn set(&mut self, attr: Attribute, value: Value) {
        for &f in &self.selection.order {
            self.values.entry(f).or_default().insert(attr, value);
        }
    }

    /// Sets a colour as its three attributes.
    pub fn set_color(&mut self, rgb: [f32; 3]) {
        for (a, v) in [Attribute::Red, Attribute::Green, Attribute::Blue].into_iter().zip(rgb) {
            self.set(a, Value::Level(v));
        }
    }

    /// Spreads `from`..`to` over the selection in its order, shaped by `spread`.
    pub fn fan(&mut self, attr: Attribute, from: f32, to: f32, spread: Spread) {
        let n = self.selection.order.len();
        for (i, &f) in self.selection.order.iter().enumerate() {
            let (k, count) = spread.slot(i, n);
            let t = if count > 1 { k as f32 / (count - 1) as f32 } else { 0.0 };
            self.values.entry(f).or_default().insert(attr, Value::Level(from + (to - from) * t));
        }
    }

    /// Takes values out of the selected fixtures, back to what playbacks give them.
    pub fn release(&mut self, attr: Attribute) {
        for f in &self.selection.order {
            if let Some(v) = self.values.get_mut(f) {
                v.remove(&attr);
                if v.is_empty() {
                    self.values.remove(f);
                }
            }
        }
    }

    /// First press drops the selection, the next releases every value and effect.
    pub fn clear(&mut self) {
        if self.selection.order.is_empty() {
            self.values.clear();
            self.effects.clear();
        } else {
            self.selection.order.clear();
        }
        self.highlight = None;
    }

    /// Moves the highlight on by `by` fixtures, wrapping, and starts it when off.
    pub fn step(&mut self, by: isize) {
        let n = self.selection.order.len().max(1) as isize;
        let Some(h) = &mut self.highlight else {
            self.highlight = Some(Highlight { step: 0, lowlight: None });
            return;
        };
        h.step = (h.step as isize + by).rem_euclid(n) as usize;
    }

    /// The fixture under the highlight.
    pub fn highlighted(&self) -> Option<usize> {
        self.highlight.and_then(|h| self.selection.order.get(h.step).copied())
    }

    /// Levels the programmer adds to the output, effects applied at `beat`.
    pub fn output(&self, presets: &Presets, beat: f64) -> BTreeMap<usize, Values> {
        let mut out = resolve(&self.values, presets);
        for e in &self.effects {
            e.apply(&mut out, beat);
        }
        if let Some(h) = self.highlight {
            if let Some(level) = h.lowlight {
                for &f in &self.selection.order {
                    out.entry(f).or_default().insert(Attribute::Dimmer, level);
                }
            }
            if let Some(f) = self.highlighted() {
                let v = out.entry(f).or_default();
                for (a, l) in [
                    (Attribute::Dimmer, 1.0),
                    (Attribute::Red, 1.0),
                    (Attribute::Green, 1.0),
                    (Attribute::Blue, 1.0),
                    (Attribute::Iris, 1.0),
                    (Attribute::Strobe, 0.0),
                    (Attribute::Gobo, 0.0),
                    (Attribute::Prism, 0.0),
                ] {
                    v.insert(a, l);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(n: usize) -> Programmer {
        let mut p = Programmer::default();
        p.selection.order = (0..n).collect();
        p
    }

    #[test]
    fn only_touched_attributes_are_programmed_and_clear_takes_two_presses() {
        let mut p = picked(2);
        p.set(Attribute::Dimmer, Value::Level(0.8));
        assert_eq!(p.values[&1].len(), 1);
        p.clear();
        assert!(p.selection.order.is_empty());
        assert_eq!(p.values.len(), 2);
        p.clear();
        assert!(p.values.is_empty());
    }

    #[test]
    fn release_drops_one_attribute() {
        let mut p = picked(1);
        p.set_color([1.0, 0.0, 0.0]);
        p.set(Attribute::Dimmer, Value::Level(1.0));
        p.release(Attribute::Dimmer);
        assert!(!p.values[&0].contains_key(&Attribute::Dimmer));
        p.release(Attribute::Red);
        p.release(Attribute::Green);
        p.release(Attribute::Blue);
        assert!(p.values.is_empty());
    }

    #[test]
    fn fans_run_across_the_selection_and_mirror_in_wings() {
        let mut p = picked(5);
        p.fan(Attribute::Pan, 0.0, 1.0, Spread::default());
        let pan = |p: &Programmer, f| p.values[&f][&Attribute::Pan];
        assert_eq!(pan(&p, 0), Value::Level(0.0));
        assert_eq!(pan(&p, 2), Value::Level(0.5));
        assert_eq!(pan(&p, 4), Value::Level(1.0));
        let mut p = picked(6);
        p.fan(Attribute::Tilt, 0.0, 1.0, Spread { wings: 2, ..Spread::default() });
        let tilt: Vec<_> = (0..6).map(|f| p.values[&f][&Attribute::Tilt]).collect();
        assert_eq!(tilt[0], tilt[5]);
        assert_eq!(tilt[2], Value::Level(1.0));
        assert_eq!(tilt[3], Value::Level(1.0));
    }

    #[test]
    fn highlight_lights_one_fixture_open_and_lowlights_the_rest() {
        let mut p = picked(3);
        p.set(Attribute::Gobo, Value::Level(2.0));
        p.step(1);
        p.highlight.as_mut().unwrap().lowlight = Some(0.1);
        assert_eq!(p.highlighted(), Some(0));
        p.step(-1);
        assert_eq!(p.highlighted(), Some(2));
        let out = p.output(&Presets::default(), 0.0);
        assert_eq!(out[&2][&Attribute::Dimmer], 1.0);
        assert_eq!(out[&2][&Attribute::Gobo], 0.0);
        assert_eq!(out[&0][&Attribute::Dimmer], 0.1);
        assert_eq!(out[&0][&Attribute::Gobo], 2.0);
    }

    #[test]
    fn every_attribute_has_a_family() {
        assert_eq!(Attribute::ALL.iter().filter(|a| a.family() == Family::Color).count(), 6);
        assert!(Attribute::Gobo.snaps() && !Attribute::Pan.snaps());
    }
}
