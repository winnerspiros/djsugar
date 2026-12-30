//! The last stop before the wire: several sources merged per channel (highest wins or latest wins),
//! then each slot's fixes for the gear it drives: a dimmer curve, a cap, inverting, parking at a fixed
//! value, and two slots swapped (a head hung so pan and tilt trade places).

use std::collections::BTreeMap;

use crate::{Frame, SLOTS};

/// How a channel takes values from more than one source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rule {
    /// Highest takes precedence: intensity channels.
    #[default]
    Highest,
    /// Latest takes precedence: position, colour and everything chosen rather than levelled.
    Latest,
}

/// A response curve for a dimmer channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Curve {
    #[default]
    Linear,
    /// Slow at the bottom: LEDs that jump to bright at the first steps.
    Square,
    /// Fast at the bottom: old tungsten packs that stay dark low down.
    Root,
    /// Gentle at both ends.
    Smooth,
    /// Off below half, full above: relays and non-dim channels.
    Switch,
}

impl Curve {
    pub fn apply(self, v: u8) -> u8 {
        let x = f32::from(v) / 255.0;
        let y = match self {
            Curve::Linear => return v,
            Curve::Square => x * x,
            Curve::Root => x.sqrt(),
            Curve::Smooth => x * x * (3.0 - 2.0 * x),
            Curve::Switch => return if v >= 128 { 255 } else { 0 },
        };
        (y * 255.0).round() as u8
    }
}

/// What is done to one slot on its way out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Slot {
    pub rule: Rule,
    pub curve: Curve,
    /// Highest value let through.
    pub cap: Option<u8>,
    pub invert: bool,
    /// Held at this value whatever the show sends.
    pub park: Option<u8>,
}

/// Fixes for every slot of every universe, and the merge of sources.
#[derive(Debug, Clone, Default)]
pub struct Processor {
    pub slots: BTreeMap<(u16, u16), Slot>,
    /// Pairs of zero-based (universe, slot) traded with each other.
    pub swaps: Vec<((u16, u16), (u16, u16))>,
}

impl Processor {
    pub fn slot_mut(&mut self, universe: u16, slot: u16) -> &mut Slot {
        self.slots.entry((universe, slot)).or_default()
    }

    /// Merges sources given in order, oldest first; the last source is the latest.
    pub fn merge(&self, sources: &[&BTreeMap<u16, Frame>]) -> BTreeMap<u16, Frame> {
        let mut out: BTreeMap<u16, Frame> = BTreeMap::new();
        for src in sources {
            for (&u, f) in src.iter() {
                let o = out.entry(u).or_insert([0; SLOTS]);
                for (i, &v) in f.iter().enumerate() {
                    let rule = self.slots.get(&(u, i as u16)).map(|s| s.rule).unwrap_or_default();
                    o[i] = match rule {
                        Rule::Highest => o[i].max(v),
                        Rule::Latest => v,
                    };
                }
            }
        }
        out
    }

    /// Applies swaps, then each slot's curve, inversion, cap and park, in place.
    pub fn fix(&self, frames: &mut BTreeMap<u16, Frame>) {
        for &((ua, sa), (ub, sb)) in &self.swaps {
            let (sa, sb) = (usize::from(sa), usize::from(sb));
            if sa >= SLOTS || sb >= SLOTS {
                continue;
            }
            let a = frames.get(&ua).map_or(0, |f| f[sa]);
            let b = frames.get(&ub).map_or(0, |f| f[sb]);
            frames.entry(ua).or_insert([0; SLOTS])[sa] = b;
            frames.entry(ub).or_insert([0; SLOTS])[sb] = a;
        }
        for (&(u, i), s) in &self.slots {
            let i = usize::from(i);
            if i >= SLOTS {
                continue;
            }
            let f = frames.entry(u).or_insert([0; SLOTS]);
            let mut v = s.curve.apply(f[i]);
            if s.invert {
                v = 255 - v;
            }
            if let Some(c) = s.cap {
                v = v.min(c);
            }
            f[i] = s.park.unwrap_or(v);
        }
    }

    /// Latest-wins for every channel of a fixture that is not an intensity, as desks treat them.
    pub fn rules_from_patch(&mut self, patch: &crate::patch::Patch) {
        use crate::fixture::Function as F;
        for fx in &patch.fixtures {
            for (k, c) in fx.mode().channels.iter().enumerate() {
                let slot = fx.address.saturating_sub(1) + k as u16;
                let intensity =
                    matches!(c.function, F::Dimmer | F::Red | F::Green | F::Blue | F::White | F::Amber | F::Uv);
                self.slot_mut(fx.universe, slot).rule = if intensity { Rule::Highest } else { Rule::Latest };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(slot: usize, v: u8) -> BTreeMap<u16, Frame> {
        let mut f = [0; SLOTS];
        f[slot] = v;
        BTreeMap::from([(0, f)])
    }

    #[test]
    fn the_highest_dimmer_wins_and_the_latest_position_wins() {
        let mut p = Processor::default();
        p.slot_mut(0, 1).rule = Rule::Latest;
        let (mut a, b) = (one(0, 200), one(0, 100));
        a.get_mut(&0).unwrap()[1] = 250;
        let out = p.merge(&[&a, &b]);
        assert_eq!((out[&0][0], out[&0][1]), (200, 0));
    }

    #[test]
    fn curves_keep_their_ends_and_bend_the_middle() {
        for c in [Curve::Linear, Curve::Square, Curve::Root, Curve::Smooth, Curve::Switch] {
            assert_eq!((c.apply(0), c.apply(255)), (0, 255));
        }
        assert!(Curve::Square.apply(128) < 128 && Curve::Root.apply(128) > 128);
    }

    #[test]
    fn a_parked_slot_holds_and_a_capped_one_is_held_down() {
        let mut p = Processor::default();
        p.slot_mut(0, 0).park = Some(77);
        p.slot_mut(0, 1).cap = Some(100);
        p.slot_mut(0, 2).invert = true;
        let mut f = one(0, 255);
        f.get_mut(&0).unwrap()[1] = 255;
        p.fix(&mut f);
        assert_eq!(&f[&0][..3], &[77, 100, 255]);
    }

    #[test]
    fn swapped_slots_trade_values() {
        let p = Processor { swaps: vec![((0, 0), (0, 2))], ..Default::default() };
        let mut f = one(0, 9);
        p.fix(&mut f);
        assert_eq!((f[&0][0], f[&0][2]), (0, 9));
    }
}
