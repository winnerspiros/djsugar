//! Special effects on DMX: lasers, strobes, hazers and fog, flame and cold-spark machines, pyro and confetti.
//! One engine holds every arm, cooldown and kill rule; every screen and auto show asks it, none goes round it.
//! Dangerous kinds start unarmed, fire only from a pad or an armed auto cue, and are disarmed on pause.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::Frame;

/// What a device is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Laser,
    Strobe,
    Hazer,
    Flame,
    Spark,
    Confetti,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Laser, Kind::Strobe, Kind::Hazer, Kind::Flame, Kind::Spark, Kind::Confetti];

    /// Fire, pyro, sparks and lasers can hurt: they need arming and keep their limits.
    pub fn dangerous(self) -> bool {
        !matches!(self, Kind::Strobe | Kind::Hazer)
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Laser => "Laser",
            Kind::Strobe => "Strobe",
            Kind::Hazer => "Smoke",
            Kind::Flame => "Flame",
            Kind::Spark => "Spark",
            Kind::Confetti => "Confetti",
        }
    }

    /// The generic channel map for the kind; any brand is matched by editing it.
    pub fn generic(self) -> Vec<(Role, u16)> {
        let roles: &[Role] = match self {
            Kind::Laser => &[Role::Mode, Role::Pattern, Role::Colour, Role::Speed, Role::Blank],
            Kind::Strobe => &[Role::Level, Role::Rate, Role::Duration],
            Kind::Hazer => &[Role::Level, Role::Fan],
            Kind::Flame | Kind::Spark | Kind::Confetti => &[Role::Fire, Role::Level],
        };
        roles.iter().zip(0..).map(|(&r, i)| (r, i)).collect()
    }

    /// The longest single burst and the least gap between bursts.
    fn limits(self) -> (Duration, Duration) {
        let s = Duration::from_secs_f32;
        match self {
            Kind::Laser | Kind::Strobe => (Duration::MAX, Duration::ZERO),
            Kind::Hazer => (s(5.0), s(20.0)),
            Kind::Flame => (s(2.0), s(4.0)),
            Kind::Spark => (s(3.0), s(5.0)),
            Kind::Confetti => (s(0.5), s(10.0)),
        }
    }
}

/// What one channel of a device does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Output or intensity.
    Level,
    /// A trigger: full while firing, 0 otherwise.
    Fire,
    Fan,
    Rate,
    Duration,
    /// Laser: DMX or ILDA-over-DMX control mode.
    Mode,
    Pattern,
    Colour,
    Speed,
    /// Laser safety blank: full lets light out, 0 blanks.
    Blank,
}

impl Role {
    pub const ALL: [Role; 10] = [
        Role::Level,
        Role::Fire,
        Role::Fan,
        Role::Rate,
        Role::Duration,
        Role::Mode,
        Role::Pattern,
        Role::Colour,
        Role::Speed,
        Role::Blank,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Role::Level => "Level",
            Role::Fire => "Fire",
            Role::Fan => "Fan",
            Role::Rate => "Rate",
            Role::Duration => "Duration",
            Role::Mode => "Mode",
            Role::Pattern => "Pattern",
            Role::Colour => "Colour",
            Role::Speed => "Speed",
            Role::Blank => "Blank",
        }
    }
}

/// How a burst was asked for: auto cues only reach a device armed for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Pad,
    Auto,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub kind: Kind,
    pub universe: u16,
    /// DMX start address, 1 to 512.
    pub address: u16,
    /// Each role at its offset from the start address.
    pub channels: Vec<(Role, u16)>,
    /// Safe kinds are armed out of the box, the rest never until the owner says.
    pub armed: bool,
    /// Whether auto cues may fire it too; meaningless unarmed.
    pub auto: bool,
    pub cooldown: Duration,
    pub max_burst: Duration,
    /// Hazers: the most of each minute spent making smoke.
    pub max_duty: f32,
}

impl Device {
    pub fn new(name: &str, kind: Kind, universe: u16, address: u16) -> Device {
        let (max_burst, cooldown) = kind.limits();
        Device {
            name: name.into(),
            kind,
            universe,
            address,
            channels: kind.generic(),
            armed: !kind.dangerous(),
            auto: false,
            cooldown,
            max_burst,
            max_duty: 0.25,
        }
    }
}

/// A device as other screens see it, read-only: the 3D view draws from this.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub name: String,
    pub kind: Kind,
    pub armed: bool,
    /// Output 0 to 1 this frame.
    pub level: f32,
    pub pattern: u8,
}

/// Why a burst was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Unarmed,
    NotForAuto,
    Cooling,
    Killed,
    NoDevice,
}

#[derive(Default, Clone, Debug)]
struct Live {
    /// When the current burst ends: a held pad renews it, limited by the max burst.
    until: Option<Instant>,
    began: Option<Instant>,
    last_end: Option<Instant>,
    held: bool,
    level: f32,
    pattern: u8,
    colour: u8,
    speed: u8,
    /// Hazer on-time within the minute that `window` began.
    on: Duration,
    window: Option<Instant>,
}

#[derive(Default, Debug)]
pub struct Engine {
    devices: Vec<Device>,
    live: Vec<Live>,
    killed: bool,
    running: bool,
}

const MINUTE: Duration = Duration::from_secs(60);

impl Engine {
    pub fn new(devices: Vec<Device>) -> Engine {
        let live = vec![Live::default(); devices.len()];
        Engine { devices, live, killed: false, running: true }
    }

    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    /// Replaces the setup; every burst under way ends.
    pub fn set_devices(&mut self, devices: Vec<Device>) {
        self.live = vec![Live::default(); devices.len()];
        self.devices = devices;
    }

    pub fn arm(&mut self, i: usize, armed: bool, auto: bool) {
        if let Some(d) = self.devices.get_mut(i) {
            d.armed = armed;
            d.auto = armed && auto;
        }
        if !armed {
            self.stop_one(i);
        }
    }

    /// The app went to the background or the output dropped: every dangerous device is disarmed and stopped.
    pub fn pause(&mut self) {
        for i in 0..self.devices.len() {
            if self.devices[i].kind.dangerous() {
                self.arm(i, false, false);
            }
        }
        self.running = false;
    }

    pub fn resume(&mut self) {
        self.running = true;
    }

    /// Every device out at once; nothing fires until `unkill`.
    pub fn kill_all(&mut self) {
        self.killed = true;
        for i in 0..self.devices.len() {
            self.stop_one(i);
        }
    }

    pub fn unkill(&mut self) {
        self.killed = false;
    }

    pub fn killed(&self) -> bool {
        self.killed
    }

    /// Stops the show: bursts end and lasers blank.
    pub fn stop(&mut self) {
        self.running = false;
        for i in 0..self.devices.len() {
            self.stop_one(i);
        }
    }

    fn stop_one(&mut self, i: usize) {
        if let Some(l) = self.live.get_mut(i) {
            if l.until.take().is_some() {
                l.last_end = Some(Instant::now());
            }
            l.began = None;
            l.held = false;
        }
    }

    /// Whether a burst may start on `i` now.
    pub fn may_fire(&self, i: usize, by: Trigger, now: Instant) -> Result<(), Refused> {
        let (Some(d), Some(l)) = (self.devices.get(i), self.live.get(i)) else { return Err(Refused::NoDevice) };
        if self.killed {
            return Err(Refused::Killed);
        }
        if !d.armed {
            return Err(Refused::Unarmed);
        }
        if by == Trigger::Auto && !d.auto {
            return Err(Refused::NotForAuto);
        }
        if l.until.is_some() {
            return Ok(());
        }
        if l.last_end.is_some_and(|e| now.saturating_duration_since(e) < d.cooldown) {
            return Err(Refused::Cooling);
        }
        if d.kind == Kind::Hazer
            && l.window.is_some_and(|w| now.saturating_duration_since(w) < MINUTE)
            && l.on.as_secs_f32() >= d.max_duty * MINUTE.as_secs_f32()
        {
            return Err(Refused::Cooling);
        }
        Ok(())
    }

    /// A burst at `level` for `length`, cut to the device's max burst.
    pub fn fire(&mut self, i: usize, by: Trigger, level: f32, length: Duration, now: Instant) -> Result<(), Refused> {
        self.may_fire(i, by, now)?;
        let d = &self.devices[i];
        let l = &mut self.live[i];
        let began = *l.began.get_or_insert(now);
        let cap = began.checked_add(d.max_burst).unwrap_or(now + Duration::from_secs(3600));
        l.until = Some((now + length).min(cap));
        l.level = level.clamp(0.0, 1.0);
        Ok(())
    }

    /// Hold-to-fire (flames): fires while held, ends on release.
    pub fn hold(&mut self, i: usize, held: bool, now: Instant) -> Result<(), Refused> {
        if !held {
            self.stop_one(i);
            return Ok(());
        }
        self.fire(i, Trigger::Pad, 1.0, Duration::from_millis(200), now)?;
        self.live[i].held = true;
        Ok(())
    }

    /// Sets a laser's or strobe's look; it takes effect on its next burst or at once when running.
    pub fn look(&mut self, i: usize, pattern: u8, colour: u8, speed: u8) {
        if let Some(l) = self.live.get_mut(i) {
            (l.pattern, l.colour, l.speed) = (pattern, colour, speed);
        }
    }

    /// Advances time and writes every device's channels into `frames`.
    pub fn tick(&mut self, now: Instant, frames: &mut BTreeMap<u16, Frame>) {
        for i in 0..self.devices.len() {
            let d = &self.devices[i];
            let l = &mut self.live[i];
            if l.held
                && let Some(b) = l.began
                && now.saturating_duration_since(b) < d.max_burst
            {
                let renew = now + Duration::from_millis(200);
                l.until = Some(b.checked_add(d.max_burst).map_or(renew, |cap| renew.min(cap)));
            }
            let firing = !self.killed && self.running && d.armed && l.until.is_some_and(|u| now < u);
            if !firing && l.until.take().is_some() {
                l.last_end = Some(now);
                l.began = None;
                l.held = false;
            }
            if d.kind == Kind::Hazer && firing {
                if l.window.is_none_or(|w| now.saturating_duration_since(w) >= MINUTE) {
                    (l.window, l.on) = (Some(now), Duration::ZERO);
                }
                l.on += Duration::from_millis(25);
            }
            let frame = frames.entry(d.universe).or_insert([0; crate::SLOTS]);
            let full = (l.level * 255.0).round() as u8;
            for &(role, off) in &d.channels {
                let v = if !firing {
                    0
                } else {
                    match role {
                        Role::Level => full,
                        Role::Fire | Role::Blank | Role::Fan | Role::Mode => 255,
                        Role::Pattern => l.pattern,
                        Role::Colour => l.colour,
                        Role::Speed | Role::Rate => l.speed,
                        Role::Duration => 128,
                    }
                };
                let at = usize::from(d.address.saturating_sub(1) + off);
                if let Some(slot) = frame.get_mut(at) {
                    *slot = v;
                }
            }
        }
    }

    /// Every device's state as of the last tick, for other screens to show.
    pub fn state(&self, now: Instant) -> Vec<State> {
        self.devices
            .iter()
            .zip(&self.live)
            .map(|(d, l)| {
                let on = !self.killed && self.running && d.armed && l.until.is_some_and(|u| now < u);
                State {
                    name: d.name.clone(),
                    kind: d.kind,
                    armed: d.armed,
                    level: if on { l.level } else { 0.0 },
                    pattern: l.pattern,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig() -> Engine {
        Engine::new(Kind::ALL.iter().zip(0..).map(|(&k, i)| Device::new(k.label(), k, 0, 1 + i * 8)).collect())
    }

    #[test]
    fn a_held_strobe_runs_on_with_no_burst_cap() {
        let t = Instant::now();
        let mut e = Engine::new(vec![Device::new("S", Kind::Strobe, 0, 1)]);
        assert_eq!(e.hold(0, true, t), Ok(()));
        let mut f = BTreeMap::new();
        e.tick(t + Duration::from_millis(100), &mut f);
        assert!(e.state(t + Duration::from_millis(100))[0].level > 0.0);
    }

    #[test]
    fn an_unarmed_device_never_fires() {
        let mut e = rig();
        let now = Instant::now();
        for i in [0, 3, 4, 5] {
            assert_eq!(e.fire(i, Trigger::Pad, 1.0, Duration::from_secs(1), now), Err(Refused::Unarmed));
            assert_eq!(e.hold(i, true, now), Err(Refused::Unarmed));
        }
        let mut f = BTreeMap::new();
        e.tick(now, &mut f);
        assert!(f[&0].iter().all(|&v| v == 0));
        e.arm(3, true, false);
        assert_eq!(e.fire(3, Trigger::Auto, 1.0, Duration::from_secs(1), now), Err(Refused::NotForAuto));
        assert_eq!(e.fire(3, Trigger::Pad, 1.0, Duration::from_secs(1), now), Ok(()));
    }

    #[test]
    fn kill_all_blanks_every_channel_in_one_frame() {
        let mut e = rig();
        let now = Instant::now();
        for i in 0..6 {
            e.arm(i, true, true);
            e.look(i, 9, 9, 9);
            e.fire(i, Trigger::Auto, 1.0, Duration::from_secs(1), now).unwrap();
        }
        let mut f = BTreeMap::new();
        e.tick(now, &mut f);
        assert!(f[&0].iter().any(|&v| v > 0));
        e.kill_all();
        e.tick(now, &mut f);
        assert!(f[&0].iter().all(|&v| v == 0));
        assert_eq!(e.fire(0, Trigger::Pad, 1.0, Duration::from_secs(1), now), Err(Refused::Killed));
        assert!(e.state(now).iter().all(|s| s.level == 0.0));
    }

    #[test]
    fn cooldowns_and_burst_limits_hold() {
        let mut e = rig();
        let t = Instant::now();
        e.arm(3, true, true);
        e.hold(3, true, t).unwrap();
        let mut f = BTreeMap::new();
        let mut at = t;
        // Held past the max burst, the flame still goes out.
        while at < t + Duration::from_secs(3) {
            e.tick(at, &mut f);
            at += Duration::from_millis(25);
        }
        assert_eq!(f[&0][24], 0);
        assert_eq!(e.fire(3, Trigger::Pad, 1.0, Duration::from_secs(1), at), Err(Refused::Cooling));
        assert_eq!(e.fire(3, Trigger::Pad, 1.0, Duration::from_secs(1), at + Duration::from_secs(5)), Ok(()));
    }

    #[test]
    fn a_released_flame_stops_and_pause_disarms() {
        let mut e = rig();
        let t = Instant::now();
        e.arm(3, true, false);
        e.hold(3, true, t).unwrap();
        let mut f = BTreeMap::new();
        e.tick(t, &mut f);
        assert_eq!(f[&0][24], 255);
        e.hold(3, false, t).unwrap();
        e.tick(t, &mut f);
        assert_eq!(f[&0][24], 0);
        e.arm(0, true, true);
        e.fire(0, Trigger::Pad, 1.0, Duration::from_secs(9), t).unwrap();
        e.pause();
        assert!(e.devices().iter().filter(|d| d.kind.dangerous()).all(|d| !d.armed));
        e.tick(t, &mut f);
        assert!(f[&0][..5].iter().all(|&v| v == 0), "the laser blanks");
    }

    #[test]
    fn a_hazer_keeps_its_duty() {
        let mut e = rig();
        let mut at = Instant::now();
        let mut f = BTreeMap::new();
        let mut on = Duration::ZERO;
        for _ in 0..2400 {
            if e.fire(2, Trigger::Pad, 1.0, Duration::from_secs(1), at).is_ok() {
                on += Duration::from_millis(25);
            }
            e.tick(at, &mut f);
            at += Duration::from_millis(25);
        }
        assert!(on <= Duration::from_secs(16), "{on:?}");
    }
}
