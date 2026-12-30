//! Where every light stands on the stage: fixtures keep their place in the patch, home lamps and effect
//! devices theirs here, kept by name. Each is one thing to pick, move, turn and size, drawn as its model and
//! tied to the output it really is.

use djsugar_light::home::Brand;
use djsugar_light::place::{self, Model, Pose};
use djsugar_light::special::Kind as Fx;
use djsugar_light::stage::{Template, Venue};

use super::Lights;

type V = [f32; 3];

/// A thing on the stage, by what it really is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Obj {
    /// A patched DMX fixture, by its place in the patch.
    Fixture(u16),
    /// A home lamp (or the phone's torch), by its place among the lamps.
    Lamp(u16),
    /// A special effect device, by its place in the effects engine.
    Fx(u16),
    /// A venue screen, by its place in the screens' rig.
    Screen(u16),
    /// A speaker, headphones, DJ gear or a microphone, by its place among the gear.
    Gear(u16),
}

/// A handle on the picked thing, dragged to change one part of where it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    /// Across the floor.
    Move,
    /// Up and down.
    Lift,
    /// Round the vertical.
    Turn,
    /// Tipped forward and back.
    Tilt,
    /// Bigger and smaller.
    Size,
}

/// A handle held: which, where the touch began, how the thing stood then, the floor point under the touch
/// then, and whether the step was noted for undo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grab {
    pub grip: Grip,
    pub start: (f32, f32),
    pub at: V,
    pub pose: Pose,
    pub hit: Option<V>,
    pub marked: bool,
}

/// Turns snap to this, radians, while snapping is on.
pub const TURN_STEP: f32 = std::f32::consts::PI / 12.0;

/// Where a thing held by `g` stands with the touch now at `now`, over floor point `hit`, a metre being `pxpm`
/// pixels there: moved by the floor's shift, lifted by the drag, turned to face the touch, tipped, or sized.
pub fn dragged(g: &Grab, now: (f32, f32), hit: Option<V>, pxpm: f32, snap: bool) -> (V, Pose) {
    let (dx, dy) = (now.0 - g.start.0, now.1 - g.start.1);
    let step = |a: f32| if snap { place::snap(a, TURN_STEP) } else { a };
    let mut at = g.at;
    let mut pose = g.pose;
    match g.grip {
        Grip::Move => {
            if let (Some(a), Some(b)) = (g.hit, hit) {
                at = [g.at[0] + b[0] - a[0], g.at[1], g.at[2] + b[2] - a[2]];
            }
        }
        Grip::Lift => at[1] = (g.at[1] - dy / pxpm.max(1.0)).max(0.0),
        Grip::Turn => {
            if let Some(b) = hit {
                pose.yaw = step((b[0] - g.at[0]).atan2(b[2] - g.at[2])).rem_euclid(std::f32::consts::TAU);
            }
        }
        Grip::Tilt => {
            let half = std::f32::consts::FRAC_PI_2;
            pose.pitch = step((g.pose.pitch + dy * 0.01).clamp(-half, half));
        }
        Grip::Size => {
            let k = g.pose.scale * ((dx - dy) * 0.006).exp();
            pose = Pose { scale: if snap { (k * 10.0).round() / 10.0 } else { k }, ..pose }.scaled(1.0);
        }
    }
    (at, pose)
}

/// A home lamp's or effect device's place, kept by its name.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// `lamp` or `fx`, then the lamp's key or the device's name.
    pub kind: &'static str,
    pub key: String,
    pub at: V,
    pub pose: Pose,
}

/// One thing on the stage as drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thing {
    pub obj: Obj,
    pub at: V,
    pub pose: Pose,
    pub model: Model,
    /// A lamp's zones in the lamp looks: the first and how many.
    pub zones: (u16, u16),
}

/// The menu a thing held or right clicked opens: on what, where, and which of its pages shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Menu {
    pub obj: Obj,
    pub at: (f32, f32),
    pub tab: u8,
    /// The first channel shown on the control page.
    pub first: u16,
}

/// The grid a move keeps to, in metres, while snapping is on.
pub const GRID: f32 = 0.25;

impl Spot {
    fn row(&self) -> (String, Vec<String>) {
        let p = self.at.map(|v| format!("{v:.3}"));
        (format!("{}:{}", self.kind, self.key), vec![p[0].clone(), p[1].clone(), p[2].clone(), self.pose.token()])
    }

    fn from_row(name: &str, v: &[String]) -> Option<Spot> {
        let (kind, key) = name.split_once(':')?;
        let kind = match kind {
            "lamp" => "lamp",
            "fx" => "fx",
            _ => return None,
        };
        let num = |i: usize| v.get(i)?.parse::<f32>().ok().filter(|x| x.is_finite());
        let pose = v.get(3).and_then(|t| Pose::from_token(t)).unwrap_or_default();
        Some(Spot { kind, key: key.to_string(), at: [num(0)?, num(1)?, num(2)?], pose })
    }
}

/// The spots as kept rows.
pub fn rows(all: &[Spot]) -> Vec<(String, Vec<String>)> {
    all.iter().map(Spot::row).collect()
}

/// The spots back from kept rows; unreadable ones are dropped.
pub fn from_rows(rows: &[(String, Vec<String>)]) -> Vec<Spot> {
    rows.iter().filter_map(|(n, v)| Spot::from_row(n, v)).collect()
}

/// A screen's size against its kind's usual one, as the stage sizes it.
pub fn screen_scale(sc: &crate::video::out::screen::Screen) -> f32 {
    sc.size[0] / sc.kind.usual().0[0].max(0.01)
}

/// The model a home lamp is drawn as by its make and zones: strips and panels show each zone.
pub fn lamp_model(b: Brand, zones: usize) -> Model {
    match b {
        Brand::Torch => Model::Phone,
        Brand::Nanoleaf => Model::Panels,
        Brand::Wled | Brand::Govee => Model::Strip,
        Brand::Elgato => Model::KeyLight,
        Brand::Kasa | Brand::Tapo => Model::Lamp,
        _ if zones > 1 => Model::Strip,
        _ => Model::Bulb,
    }
}

/// The model an effect device is drawn as by its kind.
pub fn fx_model(k: Fx) -> Model {
    match k {
        Fx::Laser => Model::Laser,
        Fx::Strobe => Model::Strobe,
        Fx::Hazer => Model::Smoke,
        Fx::Flame => Model::Flame,
        Fx::Spark => Model::Spark,
        Fx::Confetti => Model::Confetti,
    }
}

/// The room for a rig: lamps alone get a small bar, so one bulb fills the view; a patch keeps the big stage
/// its fixtures were placed on.
pub fn room(fixtures: usize) -> Venue {
    Venue::template(if fixtures == 0 { Template::Bar } else { Template::Stage })
}

/// Where `n` home bulbs hang by default: in a row from the room's front truss, a little over head height.
pub fn bulbs(venue: &Venue, n: usize) -> Vec<V> {
    let [w, h, _] = venue.size;
    let (y, z) = venue.truss.last().map_or((h * 0.9, 0.0), |t| (t.0[1], t.0[2]));
    let gap = (w * 0.6 / n.max(1) as f32).min(1.4);
    (0..n).map(|i| [(i as f32 - (n as f32 - 1.0) / 2.0) * gap, (y - 0.9).max(1.6), z + 0.5]).collect()
}

/// Where effect devices stand by default: lasers and strobes under the front truss, the rest on the floor a
/// little before it, each row spread left to right.
pub fn fx_spots(venue: &Venue, front: Option<(V, V)>, kinds: &[Fx]) -> Vec<V> {
    let [w, h, d] = venue.size;
    let (ty, tz) = front.map_or((h * 0.9, 0.0), |t| (t.0[1], t.0[2]));
    let high = |k: Fx| matches!(k, Fx::Laser | Fx::Strobe);
    let (n_high, n_low) = (kinds.iter().filter(|&&k| high(k)).count(), kinds.iter().filter(|&&k| !high(k)).count());
    let (mut i_high, mut i_low) = (0, 0);
    let x = |i: usize, n: usize| (i as f32 + 0.5) / n as f32 * w * 0.7 - w * 0.35;
    kinds
        .iter()
        .map(|&k| {
            if high(k) {
                i_high += 1;
                [x(i_high - 1, n_high), ty - 0.35, tz + 0.2]
            } else {
                i_low += 1;
                [x(i_low - 1, n_low), 0.0, (tz + 1.5).min(d / 2.0 - 0.5)]
            }
        })
        .collect()
}

/// A truss row for every run of fixtures at the same height and depth, a little over them, or the room's own.
pub fn truss(venue: &Venue, fixtures: &[djsugar_light::patch::Fixture]) -> Vec<(V, V)> {
    let mut rows: Vec<(f32, f32, f32, f32)> = Vec::new();
    for f in fixtures.iter().filter(|f| f.position[1] > 1.0 && !model_of(f).stands()) {
        let [x, y, z] = f.position;
        match rows.iter_mut().find(|t| (t.1 - y - 0.3).abs() < 0.35 && (t.2 - z).abs() < 0.3) {
            Some(t) => (t.0, t.3) = (t.0.min(x), t.3.max(x)),
            None => rows.push((x, y + 0.3, z, x)),
        }
    }
    if rows.is_empty() {
        return venue.truss.clone();
    }
    rows.into_iter().map(|(a, y, z, b)| ([a - 1.0, y, z], [b + 1.0, y, z])).collect()
}

/// The model a fixture is drawn as: its own pick, or what its library entry looks like.
pub fn model_of(f: &djsugar_light::patch::Fixture) -> Model {
    f.pose.model.unwrap_or_else(|| Model::infer(&f.definition))
}

impl Lights {
    /// The room the stage shows.
    pub fn venue(&self) -> Venue {
        room(self.patch.fixtures.len())
    }

    fn spot(&self, kind: &str, key: &str) -> Option<&Spot> {
        self.spots.iter().find(|s| s.kind == kind && s.key == key)
    }

    /// Every thing on the stage: fixtures, then lamps, then effect devices, each where it stands.
    pub fn things(&self) -> Vec<Thing> {
        let venue = self.venue();
        let mut out: Vec<Thing> = self
            .patch
            .fixtures
            .iter()
            .enumerate()
            .map(|(i, f)| Thing {
                obj: Obj::Fixture(i as u16),
                at: f.position,
                pose: f.pose,
                model: model_of(f),
                zones: (0, 0),
            })
            .collect();
        let n = self.rig.lights.len();
        let shown_lamps: Vec<usize> = (0..n).filter(|&i| self.brands.get(i) != Some(&Brand::Torch)).collect();
        let hung = bulbs(&venue, shown_lamps.len());
        let owners = self.zone_owners();
        let mut zone = 0u16;
        for i in 0..n {
            let zones = owners.iter().filter(|&&o| o == i).count().max(1) as u16;
            let brand = self.brands.get(i).copied().unwrap_or(Brand::Hue);
            let key = self.sets.get(i).map_or("", |s| s.key.as_str());
            let auto = match shown_lamps.iter().position(|&k| k == i) {
                Some(k) => hung[k],
                None => [0.0, 1.1, venue.size[2] * 0.25],
            };
            let (at, pose) = self.spot("lamp", key).map_or((auto, Pose::default()), |s| (s.at, s.pose));
            let model = pose.model.unwrap_or_else(|| lamp_model(brand, usize::from(zones)));
            out.push(Thing { obj: Obj::Lamp(i as u16), at, pose, model, zones: (zone, zones) });
            zone += zones;
        }
        let devices = self.sfx.engine.devices();
        let kinds: Vec<Fx> = devices.iter().map(|d| d.kind).collect();
        let front = truss(&venue, &self.patch.fixtures).into_iter().max_by(|a, b| a.0[2].total_cmp(&b.0[2]));
        let auto = fx_spots(&venue, front, &kinds);
        for (i, d) in devices.iter().enumerate() {
            let (at, pose) = self.spot("fx", &d.name).map_or((auto[i], Pose::default()), |s| (s.at, s.pose));
            let model = pose.model.unwrap_or_else(|| fx_model(d.kind));
            out.push(Thing { obj: Obj::Fx(i as u16), at, pose, model, zones: (0, 0) });
        }
        crate::sugar::lighting::screens::with(|r| {
            for (i, sc) in r.screens.iter().enumerate() {
                let pose = Pose { yaw: sc.turn, scale: screen_scale(sc), ..Pose::default() };
                out.push(Thing { obj: Obj::Screen(i as u16), at: sc.at, pose, model: Model::Screen, zones: (0, 0) });
            }
        });
        for (i, g) in self.room.iter().enumerate() {
            out.push(Thing { obj: Obj::Gear(i as u16), at: g.at, pose: g.pose, model: g.model(), zones: (0, 0) });
        }
        out
    }

    /// The thing `o` is, as drawn now.
    pub fn thing(&self, o: Obj) -> Option<Thing> {
        self.things().into_iter().find(|t| t.obj == o)
    }

    /// The name a thing goes by.
    pub fn thing_name(&self, o: Obj) -> String {
        match o {
            Obj::Fixture(i) => self.patch.fixtures.get(usize::from(i)).map(|f| f.name.clone()),
            Obj::Lamp(i) => self.sets.get(usize::from(i)).map(|s| s.name.clone()),
            Obj::Fx(i) => self.sfx.engine.devices().get(usize::from(i)).map(|d| d.name.clone()),
            Obj::Screen(i) => {
                crate::sugar::lighting::screens::with(|r| r.screens.get(usize::from(i)).map(|s| s.name.clone()))
            }
            Obj::Gear(i) => self.room.get(usize::from(i)).map(|g| g.name.clone()),
        }
        .unwrap_or_default()
    }

    /// Puts a thing at `at` with `pose`; a lamp or device keeps its place by name.
    pub fn put(&mut self, o: Obj, at: V, pose: Pose) {
        let venue = self.venue();
        let [w, h, d] = venue.size;
        let at = [at[0].clamp(-w / 2.0, w / 2.0), at[1].clamp(0.0, h), at[2].clamp(-d / 2.0, d / 2.0)];
        let (kind, key) = match o {
            Obj::Fixture(i) => {
                if let Some(f) = self.patch.fixtures.get_mut(usize::from(i)) {
                    (f.position, f.pose) = (at, pose);
                }
                return;
            }
            Obj::Screen(i) => {
                crate::sugar::lighting::screens::with(|r| {
                    if let Some(sc) = r.screens.get_mut(usize::from(i)) {
                        let k = pose.scale / screen_scale(sc);
                        (sc.at, sc.turn, sc.size) = (at, pose.yaw, sc.size.map(|v| v * k));
                    }
                });
                return;
            }
            Obj::Gear(i) => {
                if let Some(g) = self.room.get_mut(usize::from(i)) {
                    (g.at, g.pose) = (at, pose);
                }
                return;
            }
            Obj::Lamp(i) => ("lamp", self.sets.get(usize::from(i)).map(|s| s.key.clone())),
            Obj::Fx(i) => ("fx", self.sfx.engine.devices().get(usize::from(i)).map(|d| d.name.clone())),
        };
        let Some(key) = key else { return };
        match self.spots.iter_mut().find(|s| s.kind == kind && s.key == key) {
            Some(s) => (s.at, s.pose) = (at, pose),
            None => self.spots.push(Spot { kind, key, at, pose }),
        }
    }

    /// Moves the picked thing by `f` of where it stands now.
    pub fn repose(&mut self, f: impl FnOnce(V, Pose) -> (V, Pose)) {
        let Some(o) = self.sel else { return };
        let Some(t) = self.thing(o) else { return };
        let (at, pose) = f(t.at, t.pose);
        self.put(o, at, pose);
    }

    /// Where a thing dragged to `at` on the floor plan lands: on the grid, and hung from a truss row it is
    /// dropped by unless it stands on the floor.
    pub fn snapped(&self, o: Obj, at: V) -> V {
        if !self.snap {
            return at;
        }
        let stands = self.thing(o).is_some_and(|t| t.model.stands() || t.at[1] < 0.5);
        if stands {
            return [place::snap(at[0], GRID), at[1], place::snap(at[2], GRID)];
        }
        let venue = self.venue();
        place::snap_to(at, GRID, &truss(&venue, &self.patch.fixtures), 0.45)
    }

    /// Picks a thing on the stage, or none; a fixture picked here is the patch's picked one too.
    pub fn select(&mut self, o: Option<Obj>) {
        self.sel = o;
        match o {
            Some(Obj::Fixture(i)) => self.picked = Some(usize::from(i)),
            Some(Obj::Fx(i)) => self.sfx.picked = Some(usize::from(i)),
            _ => {}
        }
        if o.is_none() {
            self.menu = None;
        }
    }

    /// Notes where everything stands, before a change undo can take back.
    pub fn mark_stage(&mut self) {
        self.push(super::rig::Undo::All(vec![
            super::rig::Undo::Rig(self.patch.fixtures.clone(), self.sfx.engine.devices().to_vec()),
            super::rig::Undo::Spots(self.spots.clone()),
            super::rig::Undo::Room(self.room.clone()),
        ]));
    }

    /// Keeps the places of lamps and devices, and the fixtures with theirs.
    pub fn keep_stage(&mut self) {
        crate::store::save_stage(&rows(&self.spots));
        crate::store::save_room(&super::room::rows(&self.room));
        self.keep();
    }

    /// Takes the picked thing out: a fixture from the patch, a lamp from the lamps, a device from the effects.
    pub fn delete_selected(&mut self) {
        let Some(o) = self.sel else { return };
        match o {
            Obj::Fixture(i) => {
                self.mark();
                self.picked = Some(usize::from(i));
                self.remove();
            }
            Obj::Lamp(i) => self.remove_lamp(usize::from(i)),
            Obj::Fx(i) => {
                self.mark();
                self.sfx.picked = Some(usize::from(i));
                self.sfx.remove();
                self.sfx.save();
            }
            Obj::Screen(i) => crate::sugar::lighting::screens::with(|r| r.remove(usize::from(i))),
            Obj::Gear(i) => {
                self.mark_stage();
                self.room.remove(usize::from(i));
            }
        }
        self.select(None);
        self.keep_stage();
    }

    /// Makes another of the picked fixture or device beside it, patched at the next free address; a lamp is
    /// one device in the room and is not copied.
    pub fn duplicate_selected(&mut self) -> bool {
        let Some(o) = self.sel else { return false };
        let Some(t) = self.thing(o) else { return false };
        let beside = [t.at[0] + 0.75, t.at[1], t.at[2]];
        match o {
            Obj::Fixture(i) => {
                let Some(f) = self.patch.fixtures.get(usize::from(i)).cloned() else { return false };
                self.mark();
                let group = self.group_of(usize::from(i)).unwrap_or(0);
                let n = self.add(f.definition.clone(), f.mode, beside, group);
                let copy = &mut self.patch.fixtures[n];
                copy.pose = f.pose;
                (copy.invert_pan, copy.invert_tilt) = (f.invert_pan, f.invert_tilt);
                self.select(Some(Obj::Fixture(n as u16)));
            }
            Obj::Fx(i) => {
                let Some(kind) = self.sfx.engine.devices().get(usize::from(i)).map(|d| d.kind) else { return false };
                self.mark();
                let n = self.sfx.add(kind);
                self.sfx.save();
                self.select(Some(Obj::Fx(n as u16)));
                self.put(Obj::Fx(n as u16), beside, t.pose);
            }
            Obj::Screen(i) => {
                let n = crate::sugar::lighting::screens::with(|r| {
                    let mut copy = r.screens.get(usize::from(i))?.clone();
                    copy.name = format!("{} copy", copy.name);
                    r.add(copy);
                    Some(r.screens.len() - 1)
                });
                let Some(n) = n else { return false };
                self.select(Some(Obj::Screen(n as u16)));
                self.put(Obj::Screen(n as u16), [t.at[0] + t.pose.scale * 1.2, t.at[1], t.at[2]], t.pose);
            }
            Obj::Gear(i) => {
                let Some(mut g) = self.room.get(usize::from(i)).cloned() else { return false };
                self.mark_stage();
                g.name = super::room::fresh_name(&self.room, g.kind);
                g.at = beside;
                self.room.push(g);
                self.select(Some(Obj::Gear((self.room.len() - 1) as u16)));
            }
            Obj::Lamp(_) => {
                self.note = "A lamp is one device: add another from LAMPS".into();
                return false;
            }
        }
        self.keep_stage();
        true
    }

    /// Lights the picked thing white for a moment so it can be found in the room.
    pub fn identify_selected(&mut self) {
        match self.sel {
            Some(Obj::Fixture(i)) => self.test_flash(false, usize::from(i)),
            Some(Obj::Lamp(i)) => {
                let first = self.zone_owners().iter().position(|&o| o == usize::from(i));
                if let Some(z) = first {
                    self.test_flash(true, z);
                }
            }
            Some(Obj::Fx(_)) => self.note = "Effects fire from their pad, never from a test".into(),
            Some(Obj::Screen(_) | Obj::Gear(_)) => self.note = "Only lights flash to be found".into(),
            None => {}
        }
    }

    /// A channel of the picked fixture held at `value`, over the show, until let go.
    pub fn hold_channel(&mut self, channel: u16, value: Option<u8>) {
        let Some(Obj::Fixture(i)) = self.sel else { return };
        self.holds.retain(|h| (h.0, h.1) != (i, channel));
        if let Some(v) = value {
            self.holds.push((i, channel, v));
        }
    }

    /// Lays held channels over the frames rendered from the show.
    pub(super) fn lay_holds(&self, frames: &mut std::collections::BTreeMap<u16, djsugar_light::Frame>) {
        for &(i, ch, v) in &self.holds {
            let Some(f) = self.patch.fixtures.get(usize::from(i)) else { continue };
            let slot = usize::from(f.address) + usize::from(ch);
            if (1..=djsugar_light::SLOTS).contains(&slot) {
                frames.entry(f.universe).or_insert([0; djsugar_light::SLOTS])[slot - 1] = v;
            }
        }
    }

    /// The value a channel of a fixture is sent now.
    pub fn sent(&self, i: usize, channel: usize) -> u8 {
        let Some(f) = self.patch.fixtures.get(i) else { return 0 };
        let slot = usize::from(f.address) + channel;
        self.frames.get(&f.universe).and_then(|fr| fr.get(slot.wrapping_sub(1))).copied().unwrap_or(0)
    }

    /// The stage after a thing at `o` was taken out: indices past it move down one.
    pub(super) fn forget_thing(&mut self, o: Obj) {
        let down = |sel: Obj| match (sel, o) {
            (Obj::Fixture(a), Obj::Fixture(b)) if a > b => Some(Obj::Fixture(a - 1)),
            (Obj::Lamp(a), Obj::Lamp(b)) if a > b => Some(Obj::Lamp(a - 1)),
            (Obj::Fx(a), Obj::Fx(b)) if a > b => Some(Obj::Fx(a - 1)),
            (Obj::Screen(a), Obj::Screen(b)) if a > b => Some(Obj::Screen(a - 1)),
            (Obj::Gear(a), Obj::Gear(b)) if a > b => Some(Obj::Gear(a - 1)),
            (a, b) if a == b => None,
            (a, _) => Some(a),
        };
        self.sel = self.sel.and_then(down);
        if let Obj::Fixture(b) = o {
            self.holds.retain(|h| h.0 != b);
            self.holds.iter_mut().filter(|h| h.0 > b).for_each(|h| h.0 -= 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spot_kept_reads_back_with_its_pose() {
        let s = Spot {
            kind: "lamp",
            key: "Hue Go".into(),
            at: [1.0, 2.5, -0.75],
            pose: Pose { yaw: 0.5, scale: 1.5, model: Some(Model::Lamp), ..Pose::default() },
        };
        let back = from_rows(&rows(std::slice::from_ref(&s)));
        assert_eq!(back.len(), 1);
        assert_eq!((back[0].kind, back[0].key.as_str(), back[0].at), ("lamp", "Hue Go", s.at));
        assert_eq!(back[0].pose.model, Some(Model::Lamp));
        assert!(from_rows(&[("junk".into(), vec![])]).is_empty(), "an unreadable row is dropped");
    }

    #[test]
    fn every_lamp_make_and_effect_has_its_own_model() {
        assert_eq!(lamp_model(Brand::Torch, 1), Model::Phone);
        assert_eq!(lamp_model(Brand::Nanoleaf, 9), Model::Panels);
        assert_eq!(lamp_model(Brand::Wled, 1), Model::Strip);
        assert_eq!(lamp_model(Brand::Elgato, 1), Model::KeyLight);
        assert_eq!(lamp_model(Brand::Hue, 1), Model::Bulb);
        assert_eq!(lamp_model(Brand::Lifx, 8), Model::Strip, "a lamp of many zones is a strip");
        assert_eq!(fx_model(Fx::Hazer), Model::Smoke);
        assert_eq!(fx_model(Fx::Confetti), Model::Confetti);
    }

    #[test]
    fn a_lamp_and_an_effect_moved_on_the_stage_stay_where_they_were_put() {
        let mut l = Lights::default();
        l.sfx.add(Fx::Flame);
        let o = Obj::Fx(0);
        l.select(Some(o));
        l.put(o, [1.0, 0.0, 2.0], Pose::default().yawed(1.0));
        let t = l.thing(o).unwrap();
        assert_eq!(t.at, [1.0, 0.0, 2.0]);
        assert!((t.pose.yaw - 1.0).abs() < 1e-6 && t.model == Model::Flame);
        l.put(o, [99.0, -5.0, 0.0], t.pose);
        let room = l.venue().size;
        assert_eq!(l.thing(o).unwrap().at, [room[0] / 2.0, 0.0, 0.0], "kept inside the room");
    }

    #[test]
    fn a_light_dropped_near_the_truss_hangs_from_it_and_a_machine_keeps_to_the_floor() {
        let mut l = Lights::default();
        assert!(!l.patch.fixtures.is_empty(), "the starting rig");
        let row = truss(&l.venue(), &l.patch.fixtures)[0];
        let hung = l.snapped(Obj::Fixture(0), [0.13, 1.0, row.0[2] + 0.2]);
        assert_eq!((hung[0], hung[2]), (0.25, row.0[2]));
        assert!((hung[1] - (row.0[1] - 0.3)).abs() < 1e-5);
        l.sfx.add(Fx::Spark);
        let n = l.things().iter().position(|t| t.obj == Obj::Fx(0)).unwrap();
        assert!(l.things()[n].model.stands());
        let floor = l.snapped(Obj::Fx(0), [0.13, 0.0, row.0[2] + 0.2]);
        assert_eq!(floor[1], 0.0, "a spark machine stays on the floor");
        l.snap = false;
        assert_eq!(l.snapped(Obj::Fx(0), [0.13, 0.0, 0.2]), [0.13, 0.0, 0.2]);
    }

    fn grab(grip: Grip) -> Grab {
        Grab {
            grip,
            start: (100.0, 100.0),
            at: [1.0, 4.0, -2.0],
            pose: Pose::default(),
            hit: Some([1.0, 4.0, -2.0]),
            marked: false,
        }
    }

    #[test]
    fn dragging_the_body_moves_it_by_the_floor_under_the_finger() {
        let (at, pose) = dragged(&grab(Grip::Move), (180.0, 90.0), Some([2.5, 4.0, -1.0]), 50.0, false);
        assert_eq!(at, [2.5, 4.0, -1.0]);
        assert_eq!(pose, Pose::default(), "moving never turns it");
    }

    #[test]
    fn the_stem_lifts_and_the_ring_turns_to_face_the_finger_in_steps() {
        let (at, _) = dragged(&grab(Grip::Lift), (100.0, 50.0), None, 50.0, false);
        assert!((at[1] - 5.0).abs() < 1e-5, "up a metre for fifty pixels up");
        let (low, _) = dragged(&grab(Grip::Lift), (100.0, 900.0), None, 50.0, false);
        assert_eq!(low[1], 0.0, "never under the floor");
        let (_, p) = dragged(&grab(Grip::Turn), (0.0, 0.0), Some([2.0, 4.0, -2.05]), 50.0, true);
        assert!((p.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5, "snapped to a quarter: {}", p.yaw);
    }

    #[test]
    fn the_corner_sizes_and_the_dot_tips_within_their_bounds() {
        let (_, big) = dragged(&grab(Grip::Size), (200.0, 0.0), None, 50.0, true);
        assert!(big.scale > 1.5 && big.scale <= place::SCALE.1);
        let (_, small) = dragged(&grab(Grip::Size), (-900.0, 900.0), None, 50.0, false);
        assert_eq!(small.scale, place::SCALE.0);
        let (_, tip) = dragged(&grab(Grip::Tilt), (100.0, 10_000.0), None, 50.0, false);
        assert_eq!(tip.pitch, std::f32::consts::FRAC_PI_2);
    }

    #[test]
    fn a_held_channel_goes_out_over_the_show_and_is_let_go() {
        let mut l = Lights::default();
        l.select(Some(Obj::Fixture(0)));
        l.hold_channel(0, Some(200));
        let mut frames = std::collections::BTreeMap::new();
        l.lay_holds(&mut frames);
        let f = &l.patch.fixtures[0];
        assert_eq!(frames[&f.universe][usize::from(f.address) - 1], 200);
        l.hold_channel(0, None);
        assert!(l.holds.is_empty());
    }

    #[test]
    fn a_duplicate_stands_beside_its_original_with_its_pose_and_delete_takes_it_out() {
        let mut l = Lights::default();
        let n = l.patch.fixtures.len();
        l.select(Some(Obj::Fixture(0)));
        l.repose(|at, p| (at, Pose { model: Some(Model::Blinder), ..p.yawed(0.5) }));
        assert!(l.duplicate_selected());
        assert_eq!(l.patch.fixtures.len(), n + 1);
        let (a, b) = (&l.patch.fixtures[0], &l.patch.fixtures[n]);
        assert_eq!(b.pose, a.pose);
        assert!((b.position[0] - a.position[0] - 0.75).abs() < 1e-5);
        assert_ne!(b.address, a.address, "patched at its own address");
        assert_eq!(l.sel, Some(Obj::Fixture(n as u16)));
        l.delete_selected();
        assert_eq!(l.patch.fixtures.len(), n);
        assert_eq!(l.sel, None);
    }

    #[test]
    fn undo_puts_a_moved_lamp_place_back() {
        let mut l = Lights::default();
        l.sfx.add(Fx::Laser);
        let o = Obj::Fx(0);
        let was = l.thing(o).unwrap().at;
        l.mark_stage();
        l.put(o, [2.0, 3.0, 1.0], Pose::default());
        l.undo();
        assert_eq!(l.thing(o).unwrap().at, was);
    }
}
