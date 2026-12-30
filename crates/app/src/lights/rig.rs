//! The rig kept on the device and the steps taken in it: fixtures and effects come back on the next start,
//! a removal or an add can be undone, and one tap keeps only the home lamps.

use std::sync::Arc;

use djsugar_light::fixture::{Channel, Definition, Function, Kind, Mode as Layout};
use djsugar_light::home::{Brand, Lamp, Paced, Worker};
use djsugar_light::patch::Fixture;
use djsugar_light::place::Pose;
use djsugar_light::special::Device;

use super::{Lights, plural};

/// Steps kept for undo.
const UNDOS: usize = 16;

const FUNCTIONS: [Function; 31] = {
    use Function::*;
    [
        Dimmer,
        Red,
        Green,
        Blue,
        White,
        Amber,
        Uv,
        Cyan,
        Magenta,
        Yellow,
        ColorTemperature,
        ColorWheel,
        Pan,
        Tilt,
        PanTiltSpeed,
        Strobe,
        Shutter,
        Gobo,
        GoboRotation,
        Prism,
        Zoom,
        Focus,
        Iris,
        Frost,
        Effect,
        EffectSpeed,
        Speed,
        Fog,
        Fan,
        Control,
        Other,
    ]
};

const KINDS: [Kind; 10] = {
    use Kind::*;
    [Par, MovingHead, Scanner, Strobe, Bar, Laser, Smoke, Dimmer, Effect, Other]
};

/// A step undone by putting back what it changed.
pub enum Undo {
    /// The fixtures and effect devices as they were.
    Rig(Vec<Fixture>, Vec<Device>),
    /// A lamp taken out, where it was, its setting and its kept Mi line.
    Lamp(usize, Brand, Paced<Worker>, Box<crate::lamps::Setting>, Option<(String, Vec<String>)>),
    /// Lamps added after the first this many.
    Lamps(usize),
    /// Where lamps and effect devices stood.
    Spots(Vec<super::spots::Spot>),
    /// The audio, DJ and microphone gear as it stood.
    Room(Vec<super::room::Gear>),
    /// Several steps taken as one.
    All(Vec<Undo>),
}

/// Whether a lamp is the phone itself rather than one in the room.
pub fn virtual_lamp(b: Brand) -> bool {
    b == Brand::Torch
}

fn named<T: Copy + std::fmt::Debug>(all: &[T], s: &str) -> Option<T> {
    all.iter().copied().find(|v| format!("{v:?}") == s)
}

/// A fixture as one kept line: its name, then its make, place and the channels of its mode.
pub fn write(f: &Fixture) -> (String, Vec<String>) {
    let (d, m) = (&f.definition, f.mode());
    let deg = |v: Option<f32>| v.map_or(String::new(), |v| v.to_string());
    let mut row = vec![
        d.manufacturer.clone(),
        d.name.clone(),
        format!("{:?}", d.kind),
        m.name.clone(),
        f.universe.to_string(),
        f.address.to_string(),
    ];
    row.extend(f.position.iter().map(f32::to_string));
    row.push(format!("{}{}", u8::from(f.invert_pan), u8::from(f.invert_tilt)));
    row.extend([f.groups.join("|"), deg(d.pan_degrees), deg(d.tilt_degrees)]);
    row.extend(m.channels.iter().map(|c| match c.fine_of {
        Some(j) => format!("{:?}>{j}", c.function),
        None => format!("{:?}", c.function),
    }));
    if !f.pose.is_default() {
        row.push(f.pose.token());
    }
    (f.name.clone(), row)
}

/// A kept line read back; a starter or custom fixture of the same name and layout is shared, ranges and all.
pub fn read(name: &str, f: &[String], starters: &[Arc<Definition>]) -> Option<Fixture> {
    let num = |i: usize| f.get(i)?.parse::<f32>().ok().filter(|v| v.is_finite());
    let channels = f
        .get(13..)?
        .iter()
        .filter(|c| !Pose::is_token(c))
        .map(|c| {
            let (job, fine) = c.split_once('>').map_or((c.as_str(), None), |(a, b)| (a, b.parse().ok()));
            let function = named(&FUNCTIONS, job)?;
            let name = if fine.is_some() { format!("{function:?} fine") } else { format!("{function:?}") };
            Some(Channel { name, function, fine_of: fine, default: 0, ranges: Vec::new() })
        })
        .collect::<Option<Vec<_>>>()?;
    let made = Definition {
        manufacturer: f.first()?.clone(),
        name: f.get(1)?.clone(),
        kind: named(&KINDS, f.get(2)?)?,
        pan_degrees: num(11),
        tilt_degrees: num(12),
        modes: vec![Layout { name: f.get(3)?.clone(), channels }],
    };
    let jobs = |m: &Layout| m.channels.iter().map(|c| (c.function, c.fine_of)).collect::<Vec<_>>();
    let known = starters.iter().find_map(|s| {
        let same = s.manufacturer == made.manufacturer && s.name == made.name && s.kind == made.kind;
        let m = s.modes.iter().position(|m| m.name == made.modes[0].name && jobs(m) == jobs(&made.modes[0]))?;
        same.then(|| (s.clone(), m))
    });
    let (definition, mode) = known.unwrap_or_else(|| (Arc::new(made), 0));
    let flags = f.get(9)?.as_bytes();
    Some(Fixture {
        name: name.to_string(),
        definition,
        mode,
        universe: f.get(4)?.parse().ok()?,
        address: f.get(5)?.parse().ok()?,
        groups: f
            .get(10)
            .filter(|g| !g.is_empty())
            .map(|g| g.split('|').map(str::to_string).collect())
            .unwrap_or_default(),
        position: [num(6)?, num(7)?, num(8)?],
        invert_pan: flags.first() == Some(&b'1'),
        invert_tilt: flags.get(1) == Some(&b'1'),
        pose: f.iter().find_map(|w| Pose::from_token(w)).unwrap_or_default(),
    })
}

impl Lights {
    /// The fixtures kept, or the starting rig on a fresh install.
    pub(super) fn load_rig(&mut self) {
        match crate::store::load_rig() {
            Some(rows) => {
                let known = [&self.starters[..], &self.gear.customs[..]].concat();
                let got = rows.iter().filter_map(|(n, f)| read(n, f, &known)).collect();
                self.patch.fixtures = got;
            }
            None => self.fresh = true,
        }
        self.kept = self.patch.fixtures.iter().map(write).collect();
    }

    /// Writes the fixtures when they changed since last kept.
    pub fn keep(&mut self) {
        let rows: Vec<_> = self.patch.fixtures.iter().map(write).collect();
        if rows != self.kept {
            crate::store::save_rig(&rows);
            self.kept = rows;
            self.fresh = false;
        }
    }

    pub(super) fn push(&mut self, u: Undo) {
        if self.undo.len() >= UNDOS {
            self.undo.remove(0);
        }
        self.undo.push(u);
    }

    /// Notes the fixtures and effects as they are, before a change undo can take back.
    pub fn mark(&mut self) {
        self.push(Undo::Rig(self.patch.fixtures.clone(), self.sfx.engine.devices().to_vec()));
    }

    /// Notes the lamps there are, before one is added.
    pub fn mark_lamps(&mut self) {
        self.push(Undo::Lamps(self.rig.lights.len()));
    }

    pub fn undo(&mut self) {
        match self.undo.pop() {
            Some(u) => {
                self.back(u);
                self.note = "Undone".into();
            }
            None => self.note = "Nothing to undo".into(),
        }
    }

    fn back(&mut self, u: Undo) {
        match u {
            Undo::Rig(fixtures, devices) => {
                self.patch.fixtures = fixtures;
                self.picked = None;
                self.sfx.restore(devices);
            }
            Undo::Lamp(i, brand, lamp, set, mi) => {
                let i = i.min(self.rig.lights.len());
                self.rig.lights.insert(i, lamp);
                self.brands.insert(i, brand);
                self.sets.insert(i, *set);
                crate::lamps::keep(&self.sets);
                if let Some(m) = mi {
                    let mut kept = crate::store::load_mi_bulbs();
                    kept.push(m);
                    crate::store::save_mi_bulbs(&kept);
                }
                self.relamp();
            }
            Undo::Lamps(n) => {
                self.rig.lights.truncate(n);
                self.brands.truncate(n);
                self.sets.drain(n.min(self.sets.len())..).for_each(|s| crate::lamps::forget(&s.key));
                self.relamp();
            }
            Undo::Spots(s) => {
                self.spots = s;
                crate::store::save_stage(&super::spots::rows(&self.spots));
            }
            Undo::Room(g) => {
                self.room = g;
                crate::store::save_room(&super::room::rows(&self.room));
            }
            Undo::All(steps) => steps.into_iter().rev().for_each(|u| self.back(u)),
        }
    }

    /// Takes a lamp out, its Mi line too, and keeps it aside so undo can put it back.
    pub(super) fn take_lamp(&mut self, i: usize) -> Option<Undo> {
        if i >= self.rig.lights.len() {
            return None;
        }
        let mut mi = None;
        if self.brands[i] == Brand::Miio {
            let name = self.rig.lights[i].out.name().to_string();
            let mut kept = crate::store::load_mi_bulbs();
            if let Some(k) = kept.iter().position(|(n, _)| *n == name) {
                mi = Some(kept.remove(k));
            }
            crate::store::save_mi_bulbs(&kept);
        }
        let lamp = self.rig.lights.remove(i);
        self.forget_thing(super::spots::Obj::Lamp(i as u16));
        let brand = self.brands.remove(i);
        let set = self.sets.remove(i);
        crate::lamps::forget(&set.key);
        self.relamp();
        Some(Undo::Lamp(i, brand, lamp, Box::new(set), mi))
    }

    /// Everything but the home lamps in the room goes: fixtures, effects and the torch.
    pub fn only_lamps(&mut self) {
        let mut steps = vec![Undo::Rig(self.patch.fixtures.clone(), self.sfx.engine.devices().to_vec())];
        self.patch.fixtures.clear();
        self.picked = None;
        self.sfx.restore(Vec::new());
        while let Some(i) = self.brands.iter().rposition(|&b| virtual_lamp(b)) {
            steps.extend(self.take_lamp(i));
        }
        self.push(Undo::All(steps));
        let n = self.rig.lights.len();
        self.note = format!("Kept {n} lamp{}", plural(n));
    }

    /// The first room lamp found on a fresh install takes the place of the starting rig.
    pub(super) fn first_lamp(&mut self, brand: Brand) {
        if self.fresh && !virtual_lamp(brand) {
            self.patch.fixtures.clear();
            self.picked = None;
            self.keep();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_light::home::Look;
    use std::time::Duration;

    struct Bulb;

    impl Lamp for Bulb {
        fn name(&self) -> &str {
            "Mi bulb"
        }
        fn latency(&self) -> Duration {
            Duration::ZERO
        }
        fn min_gap(&self) -> Duration {
            Duration::ZERO
        }
        fn send(&mut self, _: &[Look]) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn rows(l: &Lights) -> Vec<(String, Vec<String>)> {
        l.patch.fixtures.iter().map(write).collect()
    }

    #[test]
    fn only_the_lamp_is_left_kept_and_read_back_and_undo_brings_all_back() {
        let mut l = Lights { fresh: false, ..Lights::default() };
        l.sfx.add(djsugar_light::special::Kind::Laser);
        l.add_lamp(Brand::Wiz, Box::new(Bulb));
        l.add_lamp(Brand::Torch, Box::new(Bulb));
        let fixtures = l.patch.fixtures.len();
        assert!(fixtures > 0 && l.rig.lights.len() == 2);
        l.only_lamps();
        assert!(l.patch.fixtures.is_empty() && l.sfx.engine.devices().is_empty());
        assert_eq!(l.brands, [Brand::Wiz]);
        let mut again = Lights::default();
        again.patch.fixtures = rows(&l).iter().filter_map(|(n, f)| read(n, f, &again.starters)).collect();
        assert!(again.patch.fixtures.is_empty());
        assert_eq!(again.patch.fixtures.len() + l.lamp_looks().len(), 1, "the stage shows one light");
        l.undo();
        assert_eq!((l.patch.fixtures.len(), l.sfx.engine.devices().len(), l.rig.lights.len()), (fixtures, 1, 2));
    }

    #[test]
    fn a_fixture_kept_reads_back_the_same_and_an_add_is_undone() {
        let mut l = Lights::default();
        let kept = rows(&l);
        let back: Vec<_> = kept.iter().filter_map(|(n, f)| read(n, f, &l.starters)).collect();
        assert_eq!(back.len(), l.patch.fixtures.len());
        assert!(back.iter().zip(&l.patch.fixtures).all(|(a, b)| Arc::ptr_eq(&a.definition, &b.definition)));
        assert_eq!(back.iter().map(write).collect::<Vec<_>>(), kept);
        let n = l.patch.fixtures.len();
        l.mark();
        l.add_starter(1, [0.0; 3], 0);
        l.mark_lamps();
        l.add_lamp(Brand::Torch, Box::new(Bulb));
        l.undo();
        l.undo();
        assert_eq!((l.patch.fixtures.len(), l.rig.lights.len()), (n, 0));
    }

    #[test]
    fn the_first_room_lamp_on_a_fresh_install_drops_the_starting_rig() {
        let mut l = Lights::default();
        assert!(l.fresh && !l.patch.fixtures.is_empty());
        l.add_lamp(Brand::Torch, Box::new(Bulb));
        assert!(!l.patch.fixtures.is_empty(), "the torch is no room lamp");
        l.add_lamp(Brand::Miio, Box::new(Bulb));
        assert!(l.patch.fixtures.is_empty() && !l.fresh);
    }

    #[test]
    fn the_show_runs_with_no_lights_and_with_one() {
        let mut l = Lights::default();
        l.only_lamps();
        for _ in 0..3 {
            l.frame(crate::lights::Music::default());
            l.tick();
        }
        assert!(l.looks.is_empty() && l.lamp_looks().is_empty());
        l.add_lamp(Brand::Wiz, Box::new(Bulb));
        l.frame(crate::lights::Music::default());
        l.tick();
        assert_eq!(l.lamp_looks().len(), 1);
    }
}
