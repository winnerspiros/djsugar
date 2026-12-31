//! Controls on the gear tied to controls of Create: any knob, by the place [`ParamId`] names, or any button, by
//! its action's name. A knob without a motor takes hold only once it passes where the control is, so nothing jumps.

use std::collections::HashMap;

use djsugar_controllers::learn::{Binding, Learn, Mode, Source};
use djsugar_studio::param::{ParamId, Slot};

/// The strip or channel number that means the one open, whichever that is.
pub const OPEN: u16 = u16::MAX;

/// What a control is tied to.
#[derive(Clone, Debug, PartialEq)]
pub enum Tie {
    Knob(ParamId),
    /// A button's action, by its name.
    Do(String),
    /// A control of the screen turned by a drag, by its name there: it goes by as much as the gear's knob does.
    Turn(String),
}

impl Tie {
    pub fn key(&self) -> String {
        match self {
            Tie::Knob(id) => id.pack().to_string(),
            Tie::Do(name) => format!("do {name}"),
            Tie::Turn(name) => format!("turn {name}"),
        }
    }

    pub fn parse(key: &str) -> Option<Tie> {
        if let Some(name) = key.strip_prefix("do ") {
            return Some(Tie::Do(name.to_owned()));
        }
        if let Some(name) = key.strip_prefix("turn ") {
            return Some(Tie::Turn(name.to_owned()));
        }
        key.parse().ok().map(|n| Tie::Knob(ParamId::unpack(n)))
    }

    /// The knob with "the open one" made the channel or strip open now.
    pub fn at(id: ParamId, channel: usize, strip: usize) -> ParamId {
        if id.strip != OPEN {
            return id;
        }
        ParamId { strip: if id.slot == Slot::Source { channel } else { strip } as u16, ..id }
    }
}

/// Closer than this to where a control is, a knob has hold of it (3 of 128 steps).
const NEAR: f32 = 3.0 / 128.0;

/// Which knobs have hold of their controls.
#[derive(Clone, Debug, Default)]
pub struct Pickup {
    /// By key: where the knob last was, and what it last set.
    seen: HashMap<String, (f32, Option<f32>)>,
}

impl Pickup {
    /// Whether a knob now at `to` moves the control that is at `now`: it is there, came past it, or has had hold
    /// of it since.
    pub fn takes(&mut self, key: &str, to: f32, now: f32) -> bool {
        let was = self.seen.get(key).copied();
        let holds = match was {
            _ if (to - now).abs() <= NEAR => true,
            Some((_, Some(set))) if (set - now).abs() < 1e-3 => true,
            Some((from, _)) => (from - now) * (to - now) <= 0.0,
            None => false,
        };
        self.seen.insert(key.to_owned(), (to, holds.then_some(to)));
        holds
    }
}

/// How a control's messages are read, as the list of links names it.
pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Absolute => "Knob",
        Mode::Relative => "Endless",
        Mode::Signed => "Endless B",
        Mode::Offset => "Endless C",
        Mode::Toggle => "Press on, press off",
        Mode::Gate => "While held",
    }
}

/// A control as the list of links names it: "CC 74", "PAD D1", "WHEEL".
pub fn source_name(s: Source) -> String {
    let key = |n: u8| format!("{}{}", super::NAMES[usize::from(n % 12)], i16::from(n) / 12 - 1);
    let (what, channel) = match s {
        Source::Control { channel, number } | Source::Wide { channel, number } => (format!("CC {number}"), channel),
        Source::Note { channel, note } => (key(note), channel),
        Source::Bend { channel } => ("Bend".into(), channel),
        Source::Pressure { channel } => ("Pressure".into(), channel),
        Source::Touch { channel, note } => (format!("{} held harder", key(note)), channel),
        Source::Program { channel, number } => (format!("Program {}", u16::from(number) + 1), channel),
        Source::Numbered { channel, number } => (format!("NRPN {number}"), channel),
    };
    if channel == 0 { what } else { format!("{what} ch {}", channel + 1) }
}

/// The ties learned, kept as text.
#[derive(Debug, Default)]
pub struct Links {
    learn: Learn,
    pickup: Pickup,
    /// Knobs move their controls at once, wherever those are.
    pub jump: bool,
}

/// What a message did.
#[derive(Clone, Debug, PartialEq)]
pub enum Did {
    /// Its control is now tied to what was waiting for one.
    Learned,
    /// These controls go to these values, 0 to 1; a button at 1 is pressed.
    Set(Vec<(Tie, f32)>),
}

impl Links {
    pub fn load(text: &str) -> Links {
        let has = |w: &str| text.lines().any(|l| l == w);
        let mut learn = Learn::load(text);
        learn.several = has("several");
        Links { learn, pickup: Pickup::default(), jump: has("jump") }
    }

    pub fn save(&self) -> String {
        let words = [(self.jump, "jump\n"), (self.learn.several, "several\n")];
        words.iter().filter(|w| w.0).map(|w| w.1).chain([self.learn.save().as_str()]).collect()
    }

    /// The next control moved is tied to `t`.
    pub fn arm(&mut self, t: &Tie) {
        self.learn.arm(&t.key());
    }

    pub fn cancel(&mut self) {
        self.learn.cancel();
    }

    pub fn armed(&self) -> bool {
        self.learn.armed().is_some()
    }

    /// Whether a control learned again keeps what it did before too.
    pub fn several(&self) -> bool {
        self.learn.several
    }

    pub fn set_several(&mut self, on: bool) {
        self.learn.several = on;
    }

    /// Changes link `n` as it is asked to be.
    pub fn change(&mut self, n: usize, change: impl FnOnce(&mut Binding)) {
        self.learn.change(n, change);
    }

    /// Puts ties kept elsewhere among these, in place of what drove the same controls.
    pub fn take(&mut self, new: Vec<Binding>) {
        self.learn.take(new);
    }

    /// Whether `key` waits for a control to be tied to.
    pub fn waits_for(&self, key: &str) -> bool {
        self.learn.armed() == Some(key)
    }

    /// Whether `key` is turned by an endless knob.
    pub fn endless(&self, key: &str) -> bool {
        self.all().iter().any(|b| b.param == key && b.mode.turn(0).is_some())
    }

    pub fn all(&self) -> &[Binding] {
        self.learn.bindings()
    }

    /// Takes one message of the device `port`, as [`super::devices::port_key`] names it; `now` tells where a
    /// tied knob is.
    pub fn message(&mut self, port: &str, m: &[u8], now: impl Fn(&Tie) -> Option<f32>) -> Did {
        if let Some(key) = self.learn.armed().map(str::to_owned) {
            self.learn.from(port, m);
            if self.learn.armed().is_some() {
                return Did::Set(Vec::new());
            }
            match Tie::parse(&key) {
                Some(Tie::Do(_)) => self.learn.set_mode(&key, Mode::Gate, 0.0, 1.0),
                // A key or a program cannot turn: it taps instead.
                Some(Tie::Turn(name)) => {
                    let n = self.all().iter().position(|b| b.param == key).unwrap_or(usize::MAX);
                    self.learn.change(n, |b| {
                        if matches!(b.source, Source::Note { .. } | Source::Program { .. }) {
                            (b.param, b.mode) = (format!("do tap {name}"), Mode::Gate);
                        }
                    });
                }
                _ => {}
            }
            return Did::Learned;
        }
        // Presses and endless knobs go on from where the control is, whoever moved it there.
        let known: Vec<(String, f32)> = self
            .learn
            .bindings()
            .iter()
            .filter(|b| !matches!(b.mode, Mode::Absolute | Mode::Gate))
            .filter_map(|b| {
                let t = Tie::parse(&b.param)?;
                // What is turned by steps alone has them told about its middle.
                let at = if matches!(t, Tie::Turn(_)) { Some((b.low + b.high) / 2.0) } else { now(&t) };
                Some((b.param.clone(), at?))
            })
            .collect();
        known.iter().for_each(|(k, v)| self.learn.set_value(k, *v));
        let set = self.learn.from(port, m);
        let mut out = Vec::new();
        for (key, v) in set {
            let Some(t) = Tie::parse(&key) else { continue };
            let knob =
                |b: &&Binding| b.param == key && b.mode == Mode::Absolute && !matches!(b.source, Source::Note { .. });
            let held = self.learn.bindings().iter().any(|b| knob(&b));
            if held && !self.jump && now(&t).is_some_and(|n| !self.pickup.takes(&key, v, n)) {
                continue;
            }
            out.push((t, v));
        }
        Did::Set(out)
    }

    /// The notes and controllers tied, by their device and the status and number they are sent with: they play
    /// nothing.
    pub fn quiet(&self) -> Vec<(String, [u8; 2])> {
        let one = |b: &Binding| {
            let sent = match b.source {
                Source::Control { channel, number } | Source::Wide { channel, number } => [0xb0 | channel, number],
                Source::Note { channel, note } => [0x90 | channel, note],
                _ => return None,
            };
            Some((b.port.clone(), sent))
        };
        self.learn.bindings().iter().filter_map(one).collect()
    }

    /// What shows `key` at `v` on the controls of `port` tied to it.
    pub fn echo(&self, port: &str, key: &str, v: f32) -> Vec<Vec<u8>> {
        self.learn.echo(port, key, v)
    }

    pub fn forget(&mut self, n: usize) {
        if let Some(key) = self.learn.bindings().get(n).map(|b| b.param.clone()) {
            self.learn.forget(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knob(n: u16) -> Tie {
        Tie::Knob(ParamId::new(n, Slot::Strip, 0))
    }

    #[test]
    fn a_knob_takes_hold_where_the_control_is() {
        let mut l = Links::default();
        l.arm(&knob(3));
        let at = |v| move |_: &Tie| Some(v);
        assert_eq!(l.message("", &[0xb0, 74, 10], at(0.8)), Did::Learned);
        assert_eq!(l.message("", &[0xb0, 74, 20], at(0.8)), Did::Set(Vec::new()), "far below: nothing jumps");
        let Did::Set(set) = l.message("", &[0xb0, 74, 120], at(0.8)) else { panic!() };
        assert_eq!(set[0].0, knob(3), "past it: it follows");
        let v = set[0].1;
        assert!(matches!(l.message("", &[0xb0, 74, 60], at(v)), Did::Set(s) if s.len() == 1), "and keeps hold");
        // Moved on the screen, it has to be found again, unless knobs may jump.
        assert_eq!(l.message("", &[0xb0, 74, 50], at(1.0)), Did::Set(Vec::new()));
        l.jump = true;
        assert!(matches!(l.message("", &[0xb0, 74, 40], at(1.0)), Did::Set(s) if s.len() == 1));
        assert!(Links::load(&l.save()).jump && Links::load(&l.save()).all() == l.all());
    }

    #[test]
    fn a_button_presses_its_action_each_time() {
        let mut l = Links::default();
        let play = Tie::Do("play".into());
        l.arm(&play);
        assert_eq!(l.message("", &[0x80, 40, 0], |_| None), Did::Set(Vec::new()), "a key let go is no control");
        assert_eq!(l.message("", &[0x90, 40, 100], |_| None), Did::Learned);
        for _ in 0..2 {
            assert_eq!(l.message("", &[0x90, 40, 100], |_| None), Did::Set(vec![(play.clone(), 1.0)]));
            assert_eq!(l.message("", &[0x80, 40, 0], |_| None), Did::Set(vec![(play.clone(), 0.0)]));
        }
        assert_eq!(Tie::parse(&play.key()), Some(play));
        assert_eq!(Tie::parse(&knob(9).key()), Some(knob(9)));
    }

    #[test]
    fn links_are_read_other_ways_flipped_and_forgotten() {
        let mut l = Links::default();
        l.arm(&knob(1));
        l.message("", &[0xb2, 40, 1], |_| None);
        l.change(0, |b| b.mode = Mode::Relative);
        assert_eq!(mode_name(l.all()[0].mode), "Endless");
        let Did::Set(set) = l.message("", &[0xb2, 40, 127], |_| Some(0.5)) else { panic!() };
        assert!((set[0].1 - (0.5 - 1.0 / 127.0)).abs() < 1e-5, "one step down from where it is");
        l.change(0, |b| std::mem::swap(&mut b.low, &mut b.high));
        let Did::Set(set) = l.message("", &[0xb2, 40, 127], |_| Some(0.5)) else { panic!() };
        assert!(set[0].1 > 0.5);
        assert_eq!(source_name(l.all()[0].source), "CC 40 ch 3");
        l.forget(0);
        assert!(l.all().is_empty());
    }

    #[test]
    fn the_open_channel_is_found_when_it_is_used() {
        let id = ParamId::new(OPEN, Slot::Source, 2);
        assert_eq!(Tie::at(id, 4, 1).strip, 4);
        assert_eq!(Tie::at(ParamId::new(OPEN, Slot::Insert(0), 2), 4, 1).strip, 1);
        assert_eq!(Tie::at(ParamId::new(7, Slot::Strip, 0), 4, 1).strip, 7);
        assert_eq!(Tie::parse(&Tie::Knob(id).key()), Some(Tie::Knob(id)));
    }
}
