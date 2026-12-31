//! Controls on the gear tied to controls of Create: any knob, by the place [`ParamId`] names, or any button, by
//! its action's name. A knob without a motor takes hold only once it passes where the control is, so nothing jumps.

use std::collections::HashMap;

use djsugar_controllers::learn::{Binding, Learn, Mode, Source};
use djsugar_controllers::surface::Mackie;
use djsugar_studio::param::{ParamId, Slot};

use super::knobs::{SONG_PITCH, TEMPO, of_channel, of_song};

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
        ParamId { strip: if of_channel(id) { channel } else { strip } as u16, ..id }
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
    /// Every song's ties, and the open song's own; those that work now are laid from both.
    every: Vec<Binding>,
    song: Vec<Binding>,
    /// The open song's lines as they were last taken or told, however they were written.
    lines: Vec<String>,
    /// What was tied last.
    learned: String,
}

/// Whether `a` cannot work beside `b`: they turn one thing, or, unless a control may do `several`, one control does
/// both. A tie on no device's name is on any.
fn in_the_way(a: &Binding, b: &Binding, several: bool) -> bool {
    let meets = a.port == b.port || a.port.is_empty() || b.port.is_empty();
    a.param == b.param || !several && a.source == b.source && meets
}

/// Whether what a surface is shown is for the control `b` is on: its light, its motor, the ring about its knob on a
/// `mackie`, whose other controllers are its display.
pub fn shown_there(b: &Binding, m: &[u8], mackie: bool) -> bool {
    let (Some(&status), Some(&a)) = (m.first(), m.get(1)) else { return false };
    match b.source {
        Source::Note { channel, note } => (status, a) == (0x90 | channel, note),
        Source::Bend { channel } => status == 0xe0 | channel,
        Source::Control { channel, number } => {
            let ring = (0x10..0x18).contains(&number) && a == number + RING;
            status == 0xb0 | channel && if mackie { ring } else { a == number }
        }
        _ => false,
    }
}

/// How far a knob's ring is from it on a Mackie surface, by their controllers.
const RING: u8 = 0x20;

/// What shows a tied knob at `v` on the surface its control is on.
pub fn on_surface(b: &Binding, v: f32) -> Vec<Vec<u8>> {
    let at = b.place(v);
    match b.source {
        Source::Bend { channel } => vec![Mackie::fader(channel, at).to_vec()],
        Source::Control { channel: 0, number } if (0x10..0x18).contains(&number) => {
            vec![Mackie::ring(number - 0x10, 1, at).to_vec()]
        }
        Source::Note { channel, note } => vec![vec![0x90 | channel, note, if at > 0.5 { 0x7f } else { 0 }]],
        _ => Vec::new(),
    }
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
        let mut l = Links { every: text.lines().filter_map(Binding::parse).collect(), ..Links::default() };
        (l.jump, l.learn.several) = (has("jump"), has("several"));
        l.lay();
        l
    }

    /// Puts together the ties that work now: the open song's, and those of every song that are not in their way.
    fn lay(&mut self) {
        let several = self.learn.several;
        let free = |e: &&Binding| !self.song.iter().any(|s| in_the_way(e, s, several));
        let all = self.every.iter().filter(free).chain(&self.song).cloned().collect();
        self.learn.put(all);
    }

    /// The tie of `key`, where it is kept: the open song's before every song's.
    fn kept(&mut self, key: &str) -> Option<&mut Binding> {
        self.song.iter_mut().chain(&mut self.every).find(|b| b.param == key)
    }

    /// Keeps `b` with the open song or for every one, in place of what is in its way there.
    fn keep(&mut self, b: Binding, song: bool) {
        let several = self.learn.several;
        self.song.retain(|x| !in_the_way(x, &b, several));
        if song {
            self.song.push(b);
        } else {
            self.every.retain(|x| !in_the_way(x, &b, several));
            self.every.push(b);
        }
    }

    /// Whether link `n` works in the open song alone.
    pub fn in_song(&self, n: usize) -> bool {
        self.all().get(n).is_some_and(|b| self.song.iter().any(|s| s.param == b.param))
    }

    /// Has link `n` work in the open song alone, or in every one.
    pub fn set_in_song(&mut self, n: usize, on: bool) {
        let Some(b) = self.all().get(n).cloned() else { return };
        if on != self.in_song(n) {
            // One that was every song's is no longer: it goes with this one.
            self.every.retain(|e| e.param != b.param);
            self.keep(b, on);
            self.lay();
        }
    }

    /// The open song's ties, for it to keep.
    pub fn song(&mut self) -> Vec<String> {
        self.lines = self.song.iter().map(Binding::line).collect();
        self.lines.clone()
    }

    /// Takes the ties of the song open now in place of the last one's; whether that changed any.
    pub fn open_song(&mut self, lines: &[String]) -> bool {
        if self.lines == lines {
            return false;
        }
        self.lines = lines.to_vec();
        self.song = lines.iter().filter_map(|l| Binding::parse(l)).collect();
        self.lay();
        true
    }

    /// Those of every song, for the store.
    pub fn save(&self) -> String {
        let words = [(self.jump, "jump\n"), (self.learn.several, "several\n")];
        let ties = self.every.iter().map(|b| b.line() + "\n");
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
        self.lay();
    }

    /// Changes link `n` as it is asked to be.
    pub fn change(&mut self, n: usize, change: impl FnOnce(&mut Binding)) {
        let Some(key) = self.all().get(n).map(|b| b.param.clone()) else { return };
        if let Some(b) = self.kept(&key) {
            change(b);
        }
        self.lay();
    }

    /// The ties on the device `port`.
    pub fn on(&self, port: &str) -> Vec<Binding> {
        self.all().iter().filter(|b| b.port == port).cloned().collect()
    }

    /// Puts `new` on the device `port` in place of its ties, and of what else is in their way.
    pub fn put_on(&mut self, port: &str, new: Vec<Binding>) {
        // One of every song's that is lent out now is no tie of the device here: the other songs keep it.
        let here = self.on(port);
        let gone = |b: &Binding| !here.contains(b);
        self.song.retain(gone);
        self.every.retain(gone);
        for b in new {
            let own = Tie::parse(&b.param).is_some_and(|t| t.of_one_song());
            self.keep(b, own);
        }
        self.lay();
    }

    /// Whether a message of the device `port` is from a control that is tied, though nothing may come of it.
    pub fn owns(&self, port: &str, m: &[u8]) -> bool {
        self.learn.drives(port, m)
    }

    /// Reads what was tied last as steps with bit 64 set for down.
    pub fn step_signed(&mut self) {
        let key = self.learned.clone();
        if let Some(b) = self.kept(&key).filter(|b| b.mode == Mode::Absolute) {
            b.mode = Mode::Signed;
        }
        self.lay();
    }

    /// The name of what was tied last.
    pub fn learned(&self) -> &str {
        &self.learned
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
        let told = self.learn.told();
        if told {
            for b in self.learn.bindings().to_vec() {
                if let Some(kept) = self.kept(&b.param) {
                    *kept = b;
                }
            }
        }
        told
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
            // What was learned last is last.
            let Some(mut b) = self.all().last().cloned() else { return Did::Set(Vec::new()) };
            match Tie::parse(&key) {
                Some(Tie::Do(_)) => b.mode = Mode::Gate,
                // A key or a program cannot turn: it taps instead.
                Some(Tie::Turn(name)) if matches!(b.source, Source::Note { .. } | Source::Program { .. }) => {
                    (b.param, b.mode) = (format!("do tap {name}"), Mode::Gate);
                }
                _ => {}
            }
            // Tied before, it goes on working where it did; new, a song's own knob in that song.
            let has = |all: &[Binding]| all.iter().any(|x| x.param == key || x.param == b.param);
            let own = has(&self.song) || !has(&self.every) && Tie::parse(&key).is_some_and(|t| t.of_one_song());
            for all in [&mut self.song, &mut self.every].into_iter().take(if own { 1 } else { 2 }) {
                all.retain(|x| x.param != key);
            }
            self.learned.clone_from(&b.param);
            self.keep(b, own);
            self.lay();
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

    /// Lets go of link `n`: the open song's own, or every song's.
    pub fn forget(&mut self, n: usize) {
        let own = self.in_song(n);
        let Some(key) = self.all().get(n).map(|b| b.param.clone()) else { return };
        if own { &mut self.song } else { &mut self.every }.retain(|b| b.param != key);
        self.lay();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cc(n: u8) -> Binding {
        Binding::parse(&format!("9\tcc 0 {n}\tabsolute\t0\t1")).unwrap()
    }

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
    fn a_lent_controls_own_knob_is_tied_anew_and_the_control_comes_back() {
        let mut l = Links::default();
        let learn = |l: &mut Links, t: Tie, cc: u8| {
            l.arm(&t);
            assert_eq!(l.message("Box", &[0xb0, cc, 9], |_| None), Did::Learned);
        };
        let numbers = |l: &Links| {
            let of = |b: &Binding| if let Source::Control { number, .. } = b.source { number } else { 0 };
            l.all().iter().map(|b| (b.param.clone(), of(b))).collect::<Vec<_>>()
        };
        let (master, strip) = (knob(0).key(), knob(3).key());
        learn(&mut l, knob(0), 74);
        learn(&mut l, knob(3), 74);
        // The master is given another while its own is lent: that is every song's from now on.
        learn(&mut l, knob(0), 75);
        assert_eq!(numbers(&l), [(master.clone(), 75), (strip.clone(), 74)]);
        let song = l.song();
        l.open_song(&[]);
        assert_eq!(numbers(&l), [(master.clone(), 75)]);
        // The strip moved to another control gives the lent one back.
        l.forget(0);
        learn(&mut l, knob(0), 74);
        l.open_song(&song);
        assert_eq!(numbers(&l), [(strip.clone(), 74)]);
        learn(&mut l, knob(3), 76);
        assert_eq!(numbers(&l), [(master.clone(), 74), (strip.clone(), 76)]);
        // The lent one is no part of the device's set, and is not lost by putting one on.
        learn(&mut l, knob(3), 74);
        let set = l.on("Box");
        assert_eq!(set.len(), 1);
        l.put_on("Box", set);
        assert_eq!(numbers(&l), [(strip, 74)]);
        assert!(l.save().contains(&master));
        // A line written otherwise than it would be now is taken once.
        let odd = [format!("{}\tcc 0 1\tabsolute\t0.0\t1.0", knob(5).key()), "junk".into()];
        assert!(l.open_song(&odd) && !l.open_song(&odd));
        l.open_song(&song);
        assert!(l.owns("Box", &[0xb0, 74, 0]) && !l.owns("Box", &[0xb0, 75, 0]));
    }

    #[test]
    fn a_surface_shows_what_its_controls_are_tied_to() {
        let b = |line: &str| Binding::parse(&format!("9\t{line}\tabsolute\t0\t1")).unwrap();
        let (fader, knob, button) = (b("bend 2"), b("cc 0 17"), b("note 0 16"));
        for (b, m) in [(&fader, &Mackie::fader(2, 0.3)), (&knob, &Mackie::ring(1, 1, 0.3)), (&button, &[0x90, 16, 0])] {
            assert!(shown_there(b, m, true), "{b:?}");
            assert_eq!([&fader, &knob, &button].iter().filter(|x| shown_there(x, m, true)).count(), 1);
            assert!(on_surface(b, 0.3)[0][..2] == m[..2]);
        }
        // A digit of the time display is no knob's.
        assert!(!shown_there(&cc(71), &Mackie::digit(7, '1', false), true));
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
