//! The special effects as the app holds them: the one engine, its kept setup, the laser looks and the cues
//! the auto show, Flow, karaoke and Create send. Every pad and cue goes through here to the engine.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use djsugar_light::Frame;
use djsugar_light::special::{Device, Engine, Kind, Refused, Role, Trigger};

/// Laser speed presets, as the speed channel's value.
pub const SPEEDS: [(&str, u8); 3] = [("SLOW", 40), ("MID", 128), ("FAST", 230)];
/// Laser colour presets, as the colour channel's value in the generic map.
pub const COLOURS: [(&str, u8); 5] = [("RED", 16), ("GREEN", 48), ("BLUE", 80), ("YELLOW", 112), ("RGB", 200)];
/// How long an armed-for-auto confirm waits for its second tap.
const CONFIRM: Duration = Duration::from_secs(5);

/// A moment the music or a game asks the effects for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Drop,
    Build,
    Break,
    /// A great line sung in karaoke.
    Great,
    Chorus,
}

impl Cue {
    /// The kinds the cue fires and for how long.
    fn plan(self) -> (&'static [Kind], Duration) {
        let s = Duration::from_secs_f32;
        match self {
            Cue::Drop => (&[Kind::Flame, Kind::Spark, Kind::Confetti, Kind::Strobe, Kind::Laser], s(2.0)),
            Cue::Build => (&[Kind::Strobe, Kind::Laser], s(4.0)),
            Cue::Break => (&[Kind::Hazer], s(3.0)),
            Cue::Great => (&[Kind::Spark], s(1.5)),
            Cue::Chorus => (&[Kind::Hazer, Kind::Spark], s(2.0)),
        }
    }
}

#[derive(Debug)]
pub struct Fx {
    pub engine: Engine,
    /// The device the setup page edits.
    pub picked: Option<usize>,
    /// A device whose arm-for-auto waits for its confirming tap, since when.
    pub confirming: Option<(usize, Instant)>,
    /// The laser look chosen: colour and speed preset.
    pub laser: (usize, usize),
    /// The setup differs from the one kept.
    pub dirty: bool,
    pub note: String,
    /// A frame must go out now, not when the next is due.
    pub urgent: bool,
    /// The section the auto show was in at the last frame, none while no music plays.
    pub part: Option<crate::lights::Part>,
    /// Karaoke's song was in a chorus at the last frame.
    pub chorus: bool,
    /// The app was away at the last frame.
    away: bool,
    /// Create's cue clips running at the last frame, by clip.
    create_on: Vec<usize>,
}

impl Default for Fx {
    fn default() -> Self {
        Fx::new(Vec::new())
    }
}

impl Fx {
    pub fn new(devices: Vec<Device>) -> Fx {
        Fx {
            engine: Engine::new(devices),
            picked: None,
            confirming: None,
            laser: (0, 1),
            dirty: false,
            note: String::new(),
            urgent: false,
            part: None,
            chorus: false,
            away: false,
            create_on: Vec::new(),
        }
    }

    /// The setup kept on the device; every device comes back unarmed but the safe kinds.
    pub fn load() -> Fx {
        let devices: Vec<Device> = crate::store::load_sfx().iter().filter_map(|(n, f)| read(n, f)).collect();
        let mut fx = Fx::new(devices);
        fx.look();
        fx
    }

    pub fn save(&mut self) {
        let rows: Vec<(String, Vec<String>)> = self.engine.devices().iter().map(write).collect();
        crate::store::save_sfx(&rows);
        self.dirty = false;
        self.note = format!("Saved {} effect device{}", rows.len(), if rows.len() == 1 { "" } else { "s" });
    }

    /// Whether any device is set up, so the pads have something to fire.
    pub fn shown(&self) -> bool {
        !self.engine.devices().is_empty()
    }

    /// Whether anything could fire now: what keeps the kill pad on screen.
    pub fn live(&self) -> bool {
        self.engine.devices().iter().any(|d| d.armed)
    }

    /// Adds a device of a kind at the first free address after the others in universe 0.
    pub fn add(&mut self, kind: Kind) -> usize {
        let mut devices = self.engine.devices().to_vec();
        let n = devices.iter().filter(|d| d.kind == kind).count() + 1;
        let next = devices
            .iter()
            .filter(|d| d.universe == 0)
            .map(|d| d.address + d.channels.iter().map(|c| c.1 + 1).max().unwrap_or(1))
            .max()
            .unwrap_or(1);
        devices.push(Device::new(&format!("{} {n}", kind.label()), kind, 0, next.min(512)));
        self.set(devices);
        self.picked = Some(self.engine.devices().len() - 1);
        self.picked.unwrap_or(0)
    }

    pub fn remove(&mut self) {
        let Some(i) = self.picked else { return };
        let mut devices = self.engine.devices().to_vec();
        if i < devices.len() {
            devices.remove(i);
        }
        self.set(devices);
        self.picked = None;
    }

    /// Puts devices back as they were and keeps them.
    pub fn restore(&mut self, devices: Vec<Device>) {
        self.set(devices);
        self.picked = None;
        self.save();
    }

    /// Changes the picked device's setup: bursts under way end, arming stays as it was.
    pub fn edit(&mut self, f: impl FnOnce(&mut Device)) {
        let Some(i) = self.picked else { return };
        let mut devices = self.engine.devices().to_vec();
        let Some(d) = devices.get_mut(i) else { return };
        f(d);
        d.universe = d.universe.min(32767);
        d.address = d.address.clamp(1, 512);
        self.set(devices);
    }

    /// Steps the offset of `role` in the picked device's map; past the start it leaves the map, and a role
    /// not in it joins after the last.
    pub fn shift_role(&mut self, role: Role, by: i16) {
        self.edit(|d| match d.channels.iter().position(|c| c.0 == role) {
            Some(k) if d.channels[k].1 == 0 && by < 0 => {
                d.channels.remove(k);
            }
            Some(k) => d.channels[k].1 = d.channels[k].1.saturating_add_signed(by).min(511),
            None if by > 0 => {
                let after = d.channels.iter().map(|c| c.1 + 1).max().unwrap_or(0);
                d.channels.push((role, after));
            }
            None => {}
        });
    }

    fn set(&mut self, devices: Vec<Device>) {
        self.engine.set_devices(devices);
        self.dirty = true;
        self.look();
    }

    /// Arms or disarms a device by hand; disarming also drops it from the auto cues.
    pub fn arm(&mut self, i: usize) {
        let Some(d) = self.engine.devices().get(i) else { return };
        let armed = !d.armed;
        self.engine.arm(i, armed, d.auto && armed);
        self.confirming = None;
    }

    /// Lets the auto cues fire an armed device: a dangerous kind asks a second tap within a few seconds.
    pub fn auto(&mut self, i: usize, now: Instant) {
        let Some(d) = self.engine.devices().get(i) else { return };
        if !d.armed {
            self.note = format!("Arm {} first", d.name);
            return;
        }
        if d.auto || !d.kind.dangerous() {
            let on = !d.auto;
            self.engine.arm(i, true, on);
            self.confirming = None;
            return;
        }
        match self.confirming {
            Some((k, at)) if k == i && now.saturating_duration_since(at) < CONFIRM => {
                self.engine.arm(i, true, true);
                self.confirming = None;
            }
            _ => self.confirming = Some((i, now)),
        }
    }

    /// A pad pressed or let go: flames and strobes run while held, the rest fire one burst on the press.
    pub fn pad(&mut self, kind: Kind, down: bool, now: Instant) -> Result<(), Refused> {
        let of: Vec<usize> =
            (0..self.engine.devices().len()).filter(|&i| self.engine.devices()[i].kind == kind).collect();
        if of.is_empty() {
            return Err(Refused::NoDevice);
        }
        let held = matches!(kind, Kind::Flame | Kind::Strobe | Kind::Laser);
        let mut got = Err(Refused::NoDevice);
        for i in of {
            let r = match (held, down) {
                (true, _) => self.engine.hold(i, down, now),
                (false, true) => self.engine.fire(i, Trigger::Pad, 1.0, Duration::from_secs(3), now),
                (false, false) => Ok(()),
            };
            if got.is_err() {
                got = r;
            }
        }
        if let Err(e) = got {
            self.note = format!("{}: {}", kind.label(), why(e));
        }
        got
    }

    /// A cue from the show, Flow, karaoke or Create: only devices armed for auto fire, within their limits.
    pub fn cue(&mut self, cue: Cue, now: Instant) -> usize {
        let (kinds, length) = cue.plan();
        self.burst(|d| kinds.contains(&d.kind), length, now)
    }

    fn burst(&mut self, take: impl Fn(&Device) -> bool, length: Duration, now: Instant) -> usize {
        let of: Vec<usize> = (0..self.engine.devices().len()).filter(|&i| take(&self.engine.devices()[i])).collect();
        of.into_iter().filter(|&i| self.engine.fire(i, Trigger::Auto, 1.0, length, now).is_ok()).count()
    }

    /// Create's cue clips under the playhead, by clip, device and seconds left: each fires on entering it.
    pub fn create_cues(&mut self, on: &[(usize, usize, f32)], now: Instant) {
        for &(clip, device, left) in on {
            if !self.create_on.contains(&clip) {
                let length = Duration::from_secs_f32(left.max(0.1));
                let _ = self.engine.fire(device, Trigger::Auto, 1.0, length, now);
            }
        }
        self.create_on = on.iter().map(|c| c.0).collect();
    }

    /// The app going away disarms every dangerous device; on its return they stay disarmed.
    pub fn away(&mut self, away: bool) {
        if away && !self.away {
            self.engine.pause();
            self.confirming = None;
            self.urgent = true;
        } else if !away && self.away {
            self.engine.resume();
        }
        self.away = away;
    }

    pub fn kill(&mut self) {
        self.engine.kill_all();
        self.confirming = None;
        self.urgent = true;
        self.note = "Every effect is out: RESET lets them fire again".into();
    }

    pub fn reset(&mut self) {
        self.engine.unkill();
        self.note.clear();
    }

    /// Picks a laser preset and sets every laser to it.
    pub fn laser_look(&mut self, colour: Option<usize>, speed: Option<usize>) {
        self.laser = (colour.unwrap_or(self.laser.0), speed.unwrap_or(self.laser.1));
        self.look();
    }

    fn look(&mut self) {
        let (c, s) = (COLOURS[self.laser.0.min(COLOURS.len() - 1)].1, SPEEDS[self.laser.1.min(SPEEDS.len() - 1)].1);
        for i in 0..self.engine.devices().len() {
            if self.engine.devices()[i].kind == Kind::Laser {
                self.engine.look(i, 1, c, s);
            }
        }
    }

    /// Lays every device's channels over `frames`, the patch's channels under them.
    pub fn tick(&mut self, now: Instant, frames: &mut BTreeMap<u16, Frame>) {
        self.engine.tick(now, frames);
    }

    /// The highest universe a device is on.
    pub fn last_universe(&self) -> Option<u16> {
        self.engine.devices().iter().map(|d| d.universe).max()
    }
}

pub fn why(r: Refused) -> &'static str {
    match r {
        Refused::Unarmed => "not armed",
        Refused::NotForAuto => "not armed for auto",
        Refused::Cooling => "cooling down",
        Refused::Killed => "killed, tap RESET",
        Refused::NoDevice => "none set up",
    }
}

/// A kept device as name, kind, universe, address, map, cooldown and burst in ms, and duty.
fn write(d: &Device) -> (String, Vec<String>) {
    let map: Vec<String> = d.channels.iter().map(|(r, o)| format!("{}:{o}", r.label())).collect();
    let fields = [
        d.kind.label().to_string(),
        d.universe.to_string(),
        d.address.to_string(),
        map.join(","),
        d.cooldown.as_millis().to_string(),
        d.max_burst.as_millis().min(u128::from(u32::MAX)).to_string(),
        d.max_duty.to_string(),
    ];
    (d.name.clone(), fields.to_vec())
}

fn read(name: &str, f: &[String]) -> Option<Device> {
    let first = f.first()?;
    let kind = *Kind::ALL.iter().find(|k| k.label() == first)?;
    let mut d = Device::new(name, kind, f.get(1)?.parse().ok()?, f.get(2)?.parse().ok()?);
    d.channels = f
        .get(3)?
        .split(',')
        .filter_map(|c| {
            let (r, o) = c.split_once(':')?;
            Some((*Role::ALL.iter().find(|x| x.label() == r)?, o.parse().ok()?))
        })
        .collect();
    let ms = |k: usize| f.get(k).and_then(|v| v.parse().ok()).map(Duration::from_millis);
    // Limits kept are never looser than the kind's own.
    d.cooldown = ms(4).map_or(d.cooldown, |c| c.max(d.cooldown));
    d.max_burst = ms(5).map_or(d.max_burst, |b| b.min(d.max_burst));
    d.max_duty = f.get(6).and_then(|v| v.parse().ok()).map_or(d.max_duty, |v: f32| v.clamp(0.0, d.max_duty));
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig() -> Fx {
        let mut fx = Fx::default();
        for k in Kind::ALL {
            fx.add(k);
        }
        fx
    }

    #[test]
    fn a_device_kept_reads_back_with_its_map_and_unarmed() {
        let mut fx = rig();
        fx.picked = Some(3);
        fx.edit(|d| (d.universe, d.address) = (2, 101));
        fx.shift_role(Role::Level, 3);
        fx.arm(3);
        let d = &fx.engine.devices()[3];
        let back = read(&d.name, &write(d).1).unwrap();
        assert_eq!((back.kind, back.universe, back.address), (Kind::Flame, 2, 101));
        assert_eq!(back.channels, d.channels);
        assert!(!back.armed, "a dangerous device never comes back armed");
    }

    #[test]
    fn devices_added_take_the_next_free_addresses() {
        let fx = rig();
        let d = fx.engine.devices();
        assert_eq!(d[0].address, 1);
        assert_eq!(d[1].address, 6, "the laser's five channels come first");
    }

    #[test]
    fn arm_for_auto_on_a_dangerous_device_needs_a_second_tap() {
        let mut fx = rig();
        let t = Instant::now();
        fx.arm(3);
        fx.auto(3, t);
        assert!(!fx.engine.devices()[3].auto);
        fx.auto(3, t + Duration::from_secs(1));
        assert!(fx.engine.devices()[3].auto);
        fx.arm(3);
        assert!(!fx.engine.devices()[3].auto, "disarming drops it from the cues");
    }

    #[test]
    fn auto_cues_reach_only_devices_armed_for_them_and_keep_their_cooldown() {
        let mut fx = rig();
        let t = Instant::now();
        assert_eq!(fx.cue(Cue::Drop, t), 0, "nothing is armed for auto");
        fx.arm(4);
        assert_eq!(fx.cue(Cue::Drop, t), 0, "armed by hand is not armed for auto");
        fx.auto(4, t);
        fx.auto(4, t);
        assert_eq!(fx.cue(Cue::Drop, t), 1);
        let mut f = BTreeMap::new();
        let mut at = t;
        while at < t + Duration::from_secs(3) {
            fx.tick(at, &mut f);
            at += Duration::from_millis(25);
        }
        assert_eq!(fx.cue(Cue::Drop, at), 0, "the spark is cooling");
        assert_eq!(fx.cue(Cue::Drop, at + Duration::from_secs(6)), 1);
    }

    #[test]
    fn create_cues_fire_once_on_entering_a_clip() {
        let mut fx = rig();
        let t = Instant::now();
        fx.arm(4);
        fx.auto(4, t);
        fx.auto(4, t);
        fx.create_cues(&[(7, 4, 0.5)], t);
        let mut f = BTreeMap::new();
        fx.tick(t + Duration::from_millis(600), &mut f);
        fx.create_cues(&[(7, 4, 0.1)], t + Duration::from_secs(9));
        assert!(fx.engine.state(t + Duration::from_secs(9))[4].level == 0.0, "the clip fired once, not again");
    }
}
