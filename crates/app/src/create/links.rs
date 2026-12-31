//! Controls on the gear tied to controls of Create: any knob, by the place [`ParamId`] names, or any button, by
//! its action's name. A knob without a motor takes hold only once it passes where the control is, so nothing jumps.

use std::collections::HashMap;

use djsugar_controllers::learn::{Binding, Learn, Mode, Source};
use djsugar_studio::param::{ParamId, Slot};

use super::knobs::{SONG_PITCH, TEMPO, of_song};

/// The strip or channel number that means the one open, whichever that is; the last one is the song's own.
pub const OPEN: u16 = u16::MAX - 1;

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
        let id = ParamId::unpack(key.parse().ok()?);
        // The open one was named as the song is, once: the song has no such knobs.
        let open = id.strip == u16::MAX && !matches!(id, TEMPO | SONG_PITCH);
        Some(Tie::Knob(if open { ParamId { strip: OPEN, ..id } } else { id }))
    }

    /// Whether it names a knob only this song has there: not the song's own, the master's or whichever is open.
    pub fn of_one_song(&self) -> bool {
        let Tie::Knob(id) = self else { return false };
        id.strip != OPEN && !of_song(*id) && (id.strip, id.slot) != (0, Slot::Strip)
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
    /// The open song's own ties, as it keeps them, and those of every song that stand aside for them meanwhile.
    song: Vec<String>,
    aside: Vec<Binding>,
}

/// What a kept tie is tied to: the start of its line.
fn key_of(line: &str) -> &str {
    line.split('\t').next().unwrap_or_default()
}

/// Whether `a` cannot work beside `b`: they turn one thing, or, unless a control may do `several`, one control does
/// both. A tie on no device's name is on any.
fn in_the_way(a: &Binding, b: &Binding, several: bool) -> bool {
    let meets = a.port == b.port || a.port.is_empty() || b.port.is_empty();
    a.param == b.param || !several && a.source == b.source && meets
}

/// The middle of a tie's stretch.
fn middle(b: &Binding) -> f32 {
    (b.low + b.high) / 2.0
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
        Links { learn, jump: has("jump"), ..Links::default() }
    }

    /// Whether link `n` works in the open song alone.
    pub fn in_song(&self, n: usize) -> bool {
        self.all().get(n).is_some_and(|b| self.song.iter().any(|l| key_of(l) == b.param))
    }

    /// Has link `n` work in the open song alone, or in every one.
    pub fn set_in_song(&mut self, n: usize, on: bool) {
        let Some(b) = self.all().get(n).cloned() else { return };
        self.song.retain(|l| key_of(l) != b.param);
        if on {
            self.song.push(b.line());
        } else {
            // Those of every song that stood aside for it give way to this one now.
            let several = self.learn.several;
            self.aside.retain(|a| !in_the_way(a, &b, several));
        }
    }

    /// The open song's ties as they are now, for it to keep.
    pub fn song(&mut self) -> Vec<String> {
        let of = |l: &String| self.all().iter().find(|b| b.param == key_of(l)).map(Binding::line);
        self.song = self.song.iter().filter_map(of).collect();
        self.song.clone()
    }

    /// Takes the ties of the song open now in place of the last one's; whether that changed any.
    pub fn open_song(&mut self, lines: &[String]) -> bool {
        if self.song == lines {
            return false;
        }
        for key in std::mem::take(&mut self.song) {
            self.learn.forget(key_of(&key));
        }
        self.learn.take(std::mem::take(&mut self.aside));
        let new: Vec<Binding> = lines.iter().filter_map(|l| Binding::parse(l)).collect();
        self.stand_aside(&new);
        self.learn.take(new);
        self.song = lines.to_vec();
        true
    }

    pub fn save(&self) -> String {
        let words = [(self.jump, "jump\n"), (self.learn.several, "several\n")];
        let everywhere = |b: &&Binding| !self.song.iter().any(|l| key_of(l) == b.param);
        let ties = self.all().iter().filter(everywhere).chain(&self.aside).map(|b| b.line() + "\n");
        words.iter().filter(|w| w.0).map(|w| w.1.to_owned()).chain(ties).collect()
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

    /// The ties on the device `port`.
    pub fn on(&self, port: &str) -> Vec<Binding> {
        self.all().iter().filter(|b| b.port == port).cloned().collect()
    }

    /// Puts `new` on the device `port` in place of its ties, and of what else drove the same controls.
    pub fn put_on(&mut self, port: &str, new: Vec<Binding>) {
        for b in self.on(port).iter().chain(&new) {
            self.forget_key(&b.param);
        }
        for b in &new {
            if Tie::parse(&b.param).is_some_and(|t| t.of_one_song()) {
                self.song.push(b.line());
            }
        }
        self.learn.take(new);
    }

    fn forget_key(&mut self, key: &str) {
        self.learn.forget(key);
        self.song.retain(|l| key_of(l) != key);
        // What stood aside for it alone works again.
        let several = self.learn.several;
        let ours: Vec<Binding> = self.song.iter().filter_map(|l| Binding::parse(l)).collect();
        let free = |a: &Binding| !ours.iter().any(|o| in_the_way(a, o, several));
        let (back, still) = std::mem::take(&mut self.aside).into_iter().partition(free);
        self.aside = still;
        self.learn.take(back);
    }

    /// Has the ties of every song that are in the way of the open song's `new` ones stand aside for them.
    fn stand_aside(&mut self, new: &[Binding]) {
        let several = self.learn.several;
        let away: Vec<Binding> =
            self.all().iter().filter(|b| new.iter().any(|n| in_the_way(b, n, several))).cloned().collect();
        for b in away {
            self.learn.forget(&b.param);
            self.aside.push(b);
        }
    }

    /// Whether `key` waits for a control to be tied to.
    pub fn waits_for(&self, key: &str) -> bool {
        self.learn.armed() == Some(key)
    }

    /// The place an endless knob's steps are told about, if `key` is turned by one.
    pub fn endless(&self, key: &str) -> Option<f32> {
        let b = self.all().iter().find(|b| b.param == key && b.mode.turn(0).is_some())?;
        Some(middle(b))
    }

    /// Whether a tie changed by what its control sent, and so is to be kept anew.
    pub fn told(&mut self) -> bool {
        self.learn.told()
    }

    pub fn all(&self) -> &[Binding] {
        self.learn.bindings()
    }

    /// Takes one message of the device `port`, as [`super::devices::port_key`] names it; `now` tells where a
    /// tied knob is.
    pub fn message(&mut self, port: &str, m: &[u8], now: impl Fn(&Tie) -> Option<f32>) -> Did {
        if let Some(key) = self.learn.armed().map(str::to_owned) {
            // Tied before, it goes on working where it did; new, a song's own knob in that song.
            let was = self.all().iter().position(|b| b.param == key).map(|n| self.in_song(n));
            let everywhere: Vec<Binding> =
                (0..self.all().len()).filter(|n| !self.in_song(*n)).map(|n| self.all()[n].clone()).collect();
            self.learn.from(port, m);
            if self.learn.armed().is_some() {
                return Did::Set(Vec::new());
            }
            let mut tied = key.clone();
            match Tie::parse(&key) {
                Some(Tie::Do(_)) => self.learn.set_mode(&key, Mode::Gate, 0.0, 1.0),
                // A key or a program cannot turn: it taps instead.
                Some(Tie::Turn(name)) => {
                    let at = |l: &Links| l.all().iter().position(|b| b.param == key);
                    let source = at(self).map(|n| self.all()[n].source);
                    if matches!(source, Some(Source::Note { .. } | Source::Program { .. })) {
                        // Whatever tapped it before gives way, as with any other.
                        self.learn.forget(&format!("do tap {name}"));
                    }
                    let n = at(self).unwrap_or(usize::MAX);
                    self.learn.change(n, |b| {
                        if matches!(b.source, Source::Note { .. } | Source::Program { .. }) {
                            (b.param, b.mode) = (format!("do tap {name}"), Mode::Gate);
                            tied.clone_from(&b.param);
                        }
                    });
                }
                _ => {}
            }
            let own = was.unwrap_or_else(|| Tie::parse(&key).is_some_and(|t| t.of_one_song()));
            if let Some(n) = self.all().iter().position(|b| b.param == tied).filter(|_| own) {
                self.set_in_song(n, true);
                // What the control did in every song it does again in the others.
                let gone =
                    |b: &Binding| b.param != key && b.param != tied && self.all().iter().all(|x| x.param != b.param);
                let lost: Vec<Binding> = everywhere.into_iter().filter(gone).collect();
                self.aside.extend(lost);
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
                let at = if matches!(t, Tie::Turn(_)) { Some(middle(b)) } else { now(&t) };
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
            self.forget_key(&key);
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
        l.set_in_song(0, false);
        assert!(Links::load(&l.save()).jump && Links::load(&l.save()).all() == l.all());
    }

    #[test]
    fn a_songs_ties_go_with_it_and_the_others_stay() {
        let mut l = Links::default();
        for (t, cc) in [(Tie::Do("play".into()), 1), (Tie::Knob(TEMPO), 2), (knob(3), 3), (knob(0), 4)] {
            l.arm(&t);
            l.message("", &[0xb0, cc, 9], |_| None);
        }
        let ours = l.song();
        assert_eq!(ours.len(), 1, "only the third strip's is this song's: {ours:?}");
        assert!(!l.save().contains(&ours[0]) && l.save().lines().count() == 3);
        // Another song, with a tie of its own for a knob every song has tied otherwise.
        let theirs = [format!("{}\tcc 0 9\tabsolute\t0\t1\t0\t", knob(0).key())];
        assert!(l.open_song(&theirs) && !l.open_song(&theirs));
        assert!(l.all().iter().all(|b| b.param != knob(3).key()) && l.all().len() == 3);
        assert!(matches!(l.all().last().unwrap().source, Source::Control { number: 9, .. }));
        let kept = l.save();
        assert!(kept.lines().count() == 3 && kept.contains("cc 0 4"), "the one aside is not lost: {kept}");
        l.open_song(&ours);
        assert_eq!((l.all().len(), l.song().len()), (4, 1));
        l.set_in_song(3, false);
        assert!(l.song().is_empty() && l.save().lines().count() == 4);
        // Learned again, a tie of this song's stays one, and every song's is not lost.
        l.open_song(&theirs);
        l.arm(&knob(0));
        l.message("", &[0xb0, 11, 9], |_| None);
        assert!(l.song().len() == 1 && l.save().contains("cc 0 4"), "{}", l.save());
        l.open_song(&[]);
        // A dial of the screen tied to a pad taps from then on, still in this song alone.
        let mut m = Links::default();
        for (at, sent) in [(false, [0xb0, 5, 9]), (true, [0x90, 40, 99])] {
            m.arm(&Tie::Turn("Rack(Swing)".into()));
            m.message("", &sent, |_| None);
            assert_eq!(m.song().len(), usize::from(at));
            m.set_in_song(0, true);
        }
        assert!(m.song()[0].starts_with("do tap Rack(Swing)\t"));
        // Another pad for it: the one before gives way.
        m.arm(&Tie::Turn("Rack(Swing)".into()));
        m.message("", &[0x90, 41, 99], |_| None);
        assert!(m.all().len() == 1 && m.all()[0].source == Source::Note { channel: 0, note: 41 });
        // One made every song's takes the place of the one that stood aside for it.
        l.open_song(&theirs);
        let n = l.all().iter().position(|b| b.param == knob(0).key()).unwrap();
        l.set_in_song(n, false);
        l.open_song(&[]);
        let of = |l: &Links| l.all().iter().filter(|b| b.param == knob(0).key()).map(|b| b.source).collect::<Vec<_>>();
        assert_eq!(of(&l), [Source::Control { channel: 0, number: 9 }]);
        assert_eq!(Tie::parse(&Tie::Knob(TEMPO).key()), Some(Tie::Knob(TEMPO)));
        assert_eq!(Tie::at(TEMPO, 4, 1), TEMPO, "the song's tempo is on no strip");
        let old = ParamId::new(u16::MAX, Slot::Source, 9).pack().to_string();
        assert_eq!(Tie::parse(&old), Some(Tie::Knob(ParamId::new(OPEN, Slot::Source, 9))));
    }

    #[test]
    fn a_control_used_in_every_song_is_lent_to_one_and_given_back() {
        let mut l = Links::default();
        let cc = [0xb0, 74, 9];
        l.arm(&knob(0));
        l.message("Box", &cc, |_| None);
        l.arm(&knob(3));
        l.message("Box", &cc, |_| None);
        let song = l.song();
        let of = |l: &Links| l.all().iter().map(|b| b.param.clone()).collect::<Vec<_>>();
        assert_eq!((of(&l), song.len()), (vec![knob(3).key()], 1));
        assert!(l.save().contains(&knob(0).key()), "the master's is kept: {}", l.save());
        l.open_song(&[]);
        assert_eq!(of(&l), [knob(0).key()], "another song has it back");
        l.open_song(&song);
        assert_eq!(of(&l), [knob(3).key()], "one thing at a time");
        l.forget(0);
        assert_eq!(of(&l), [knob(0).key()], "forgotten here, it is every song's again");
        assert!(l.song().is_empty() && l.save().lines().count() == 1);
    }

    #[test]
    fn a_devices_ties_are_put_in_place_of_what_it_had() {
        let mut l = Links::default();
        for (port, t, cc) in [("A", knob(3), 1), ("A", Tie::Do("play".into()), 2), ("B", knob(4), 1)] {
            l.arm(&t);
            l.message(port, &[0xb0, cc, 9], |_| None);
        }
        let new = Binding { port: "A".into(), ..l.on("B")[0].clone() };
        l.put_on("A", vec![new.clone()]);
        assert_eq!(l.song().len(), 1);
        assert_eq!(l.all(), [new]);
        l.forget(0);
        assert!(l.all().is_empty() && l.song().is_empty());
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
