//! Presets: named colour, position, beam or whole looks per fixture, with a value for any fixture
//! not stored. Cues and the programmer point at them, so changing one changes every cue using it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Attribute, Family, Programmer, Value, Values, resolve};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    /// The family it keeps, or every attribute when none.
    pub family: Option<Family>,
    pub fixtures: BTreeMap<usize, Values>,
    /// For fixtures with nothing of their own stored.
    pub universal: Values,
}

impl Preset {
    fn keeps(&self, a: Attribute) -> bool {
        self.family.is_none_or(|f| a.family() == f)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Presets {
    pub presets: BTreeMap<u32, Preset>,
}

impl Presets {
    pub fn level(&self, id: u32, fixture: usize, a: Attribute) -> Option<f32> {
        let p = self.presets.get(&id)?;
        p.fixtures.get(&fixture).and_then(|v| v.get(&a)).or_else(|| p.universal.get(&a)).copied()
    }

    /// The first free number.
    pub fn next_id(&self) -> u32 {
        self.presets.last_key_value().map_or(1, |(k, _)| k + 1)
    }

    /// Stores the selected fixtures' programmer levels of `family` as preset `id`, replacing it.
    pub fn record(&mut self, id: u32, name: &str, family: Option<Family>, programmer: &Programmer) {
        let mut p = Preset { name: name.into(), family, ..Preset::default() };
        self.take(&mut p, programmer);
        self.presets.insert(id, p);
    }

    /// Merges the programmer's levels into preset `id`; every cue using it follows.
    pub fn update(&mut self, id: u32, programmer: &Programmer) -> bool {
        let Some(mut p) = self.presets.remove(&id) else { return false };
        self.take(&mut p, programmer);
        self.presets.insert(id, p);
        true
    }

    fn take(&self, p: &mut Preset, programmer: &Programmer) {
        let levels = resolve(&programmer.values, self);
        for f in &programmer.selection.order {
            let Some(v) = levels.get(f) else { continue };
            let kept: Values = v.iter().filter(|(a, _)| p.keeps(**a)).map(|(&a, &l)| (a, l)).collect();
            if !kept.is_empty() {
                p.fixtures.entry(*f).or_default().extend(kept);
            }
        }
    }

    /// Points the selected fixtures at preset `id` for the attributes it keeps.
    pub fn apply(&self, id: u32, programmer: &mut Programmer) {
        let Some(p) = self.presets.get(&id) else { return };
        for &f in &programmer.selection.order {
            let attrs: Vec<Attribute> = p.fixtures.get(&f).unwrap_or(&p.universal).keys().copied().collect();
            let v = programmer.values.entry(f).or_default();
            for a in attrs {
                v.insert(a, Value::Preset(id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_keep_their_family_and_fall_back_to_universal_values() {
        let mut prog = Programmer::default();
        prog.selection.order = vec![0, 1];
        prog.set_color([1.0, 0.0, 0.5]);
        prog.set(Attribute::Dimmer, Value::Level(1.0));
        let mut presets = Presets::default();
        let id = presets.next_id();
        presets.record(id, "Pink", Some(Family::Color), &prog);
        assert_eq!(presets.next_id(), 2);
        assert_eq!(presets.level(id, 1, Attribute::Blue), Some(0.5));
        assert_eq!(presets.level(id, 1, Attribute::Dimmer), None);
        presets.presets.get_mut(&id).unwrap().universal.insert(Attribute::Red, 0.2);
        assert_eq!(presets.level(id, 7, Attribute::Red), Some(0.2));
        assert_eq!(presets.level(9, 0, Attribute::Red), None);
    }

    #[test]
    fn editing_a_preset_changes_what_points_at_it() {
        let mut prog = Programmer::default();
        prog.selection.order = vec![0];
        prog.set(Attribute::Pan, Value::Level(0.2));
        let mut presets = Presets::default();
        presets.record(5, "Booth", Some(Family::Position), &prog);
        let mut user = Programmer::default();
        user.selection.order = vec![0];
        presets.apply(5, &mut user);
        assert_eq!(user.values[&0][&Attribute::Pan], Value::Preset(5));
        prog.set(Attribute::Pan, Value::Level(0.9));
        assert!(presets.update(5, &prog));
        assert!(!presets.update(6, &prog));
        assert_eq!(resolve(&user.values, &presets)[&0][&Attribute::Pan], 0.9);
    }
}
