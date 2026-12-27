//! Cue stacks: numbered looks that track, so a cue holds only what changed and everything else
//! carries on from the cues before; each with fade and delay per family, follows and a song time.

pub mod playback;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::programmer::phaser::Effect;
use crate::programmer::preset::Presets;
use crate::programmer::{Attribute, Family, Programmer, Programming, resolve};

/// Seconds of fade and delay, the same for all unless a family has its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    pub fade: f32,
    pub delay: f32,
    /// (fade, delay) for one family.
    pub families: BTreeMap<Family, (f32, f32)>,
}

impl Timing {
    pub fn of(&self, a: Attribute) -> (f32, f32) {
        self.families.get(&a.family()).copied().unwrap_or((self.fade, self.delay))
    }

    /// When the last attribute lands.
    pub fn total(&self) -> f32 {
        self.families.values().fold(self.fade + self.delay, |t, (f, d)| t.max(f + d))
    }
}

/// What makes the next cue go by itself.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Follow {
    /// This many seconds after this cue went.
    Wait(f32),
    /// As soon as this cue's fades are done.
    Done,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub number: f64,
    pub name: String,
    pub values: Programming,
    /// Effects from here on; none keeps those running, an empty list stops them.
    pub effects: Option<Vec<Effect>>,
    pub timing: Timing,
    pub follow: Option<Follow>,
    /// Seconds into the song this cue goes at, when it runs to the song.
    pub timecode: Option<f64>,
    /// Starts fresh: nothing tracks into it from before.
    pub block: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueStack {
    pub name: String,
    /// In number order.
    pub cues: Vec<Cue>,
    /// Off, each cue shows only its own values.
    pub tracking: bool,
}

impl Default for CueStack {
    fn default() -> Self {
        Self { name: String::new(), cues: Vec::new(), tracking: true }
    }
}

impl CueStack {
    fn start(&self, i: usize) -> usize {
        if !self.tracking {
            return i;
        }
        self.cues[..=i].iter().rposition(|c| c.block).unwrap_or(0)
    }

    /// Everything cue `i` shows once it has landed, tracked values included.
    pub fn state(&self, i: usize) -> Programming {
        let mut out = Programming::new();
        if i >= self.cues.len() {
            return out;
        }
        for c in &self.cues[self.start(i)..=i] {
            for (&f, v) in &c.values {
                out.entry(f).or_default().extend(v.iter().map(|(&a, &x)| (a, x)));
            }
        }
        out
    }

    /// The effects running in cue `i`.
    pub fn effects(&self, i: usize) -> &[Effect] {
        if i >= self.cues.len() {
            return &[];
        }
        self.cues[self.start(i)..=i].iter().rev().find_map(|c| c.effects.as_deref()).unwrap_or(&[])
    }

    /// Puts a cue in number order, replacing one with the same number.
    pub fn insert(&mut self, cue: Cue) -> usize {
        match self.cues.binary_search_by(|c| c.number.total_cmp(&cue.number)) {
            Ok(i) => {
                self.cues[i] = cue;
                i
            }
            Err(i) => {
                self.cues.insert(i, cue);
                i
            }
        }
    }

    /// Stores the programmer as cue `number`, keeping only what differs from what tracks into it.
    pub fn record(&mut self, number: f64, programmer: &Programmer, presets: &Presets, timing: Timing) -> usize {
        let before = self.cues.iter().rposition(|c| c.number < number);
        let tracked = match before {
            Some(i) if self.tracking => resolve(&self.state(i), presets),
            _ => BTreeMap::new(),
        };
        let now = resolve(&programmer.values, presets);
        let mut values = programmer.values.clone();
        for (f, v) in &mut values {
            v.retain(|a, _| tracked.get(f).and_then(|t| t.get(a)) != now.get(f).and_then(|n| n.get(a)));
        }
        values.retain(|_, v| !v.is_empty());
        let effects = (!programmer.effects.is_empty()).then(|| programmer.effects.clone());
        self.insert(Cue { number, values, effects, timing, ..Cue::default() })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::programmer::Value;
    use crate::programmer::phaser::Shape;

    pub(crate) fn cue(number: f64, f: usize, attrs: &[(Attribute, f32)]) -> Cue {
        let v = attrs.iter().map(|&(a, l)| (a, Value::Level(l))).collect();
        Cue { number, values: [(f, v)].into(), ..Cue::default() }
    }

    #[test]
    fn values_track_until_a_block_cue() {
        let mut s = CueStack::default();
        s.insert(cue(1.0, 0, &[(Attribute::Dimmer, 1.0), (Attribute::Red, 1.0)]));
        s.insert(cue(3.0, 0, &[(Attribute::Dimmer, 0.5)]));
        s.insert(cue(2.0, 1, &[(Attribute::Pan, 0.2)]));
        assert_eq!(s.cues.iter().map(|c| c.number).collect::<Vec<_>>(), vec![1.0, 2.0, 3.0]);
        let st = s.state(2);
        assert_eq!(st[&0][&Attribute::Red], Value::Level(1.0));
        assert_eq!(st[&0][&Attribute::Dimmer], Value::Level(0.5));
        assert_eq!(st[&1][&Attribute::Pan], Value::Level(0.2));
        s.cues[2].block = true;
        assert!(!s.state(2).contains_key(&1));
        s.tracking = false;
        s.cues[2].block = false;
        assert_eq!(s.state(1).len(), 1);
        assert!(s.state(9).is_empty());
    }

    #[test]
    fn effects_carry_on_until_stopped() {
        let mut s = CueStack::default();
        let mut c = cue(1.0, 0, &[]);
        c.effects = Some(vec![Effect::new(Attribute::Dimmer, vec![0], Shape::Sine)]);
        s.insert(c);
        s.insert(cue(2.0, 0, &[]));
        let mut stop = cue(3.0, 0, &[]);
        stop.effects = Some(Vec::new());
        s.insert(stop);
        assert_eq!(s.effects(1).len(), 1);
        assert!(s.effects(2).is_empty() && s.effects(7).is_empty());
    }

    #[test]
    fn recording_keeps_only_changes_and_family_timing_wins() {
        let mut s = CueStack::default();
        s.insert(cue(1.0, 0, &[(Attribute::Dimmer, 1.0), (Attribute::Red, 1.0)]));
        let mut p = Programmer::default();
        p.selection.order = vec![0];
        p.set(Attribute::Dimmer, Value::Level(1.0));
        p.set(Attribute::Red, Value::Level(0.3));
        let timing = Timing { fade: 2.0, delay: 0.0, families: [(Family::Color, (4.0, 1.0))].into() };
        let i = s.record(2.0, &p, &Presets::default(), timing);
        assert_eq!(s.cues[i].values[&0].keys().copied().collect::<Vec<_>>(), vec![Attribute::Red]);
        assert_eq!(s.cues[i].timing.of(Attribute::Red), (4.0, 1.0));
        assert_eq!(s.cues[i].timing.of(Attribute::Pan), (2.0, 0.0));
        assert_eq!(s.cues[i].timing.total(), 5.0);
        assert!(s.cues[i].effects.is_none());
    }
}
