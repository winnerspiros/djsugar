//! Channels that play hardware synths: their notes go out of a MIDI port in time with the song, on a thread of
//! their own that follows the engine's place between its buffers.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use djsugar_controllers::port::Port;
use djsugar_studio::figure::{Figure, Player};
use djsugar_studio::param::Slot;
use djsugar_studio::{Telemetry, TempoMap, automation, sequence};

use super::render::Built;
use super::{MidiOut, Project, Sound, ride};

/// Ticks between two looks at a knob the song turns: 48 to the beat.
const MOVES: usize = djsugar_studio::PPQ as usize / 48;
/// How often the song's place is looked at while it plays notes out, and otherwise.
const TICK: Duration = Duration::from_millis(1);
const IDLE: Duration = Duration::from_millis(40);
/// A place this far from where it should be, in seconds, was gone to rather than drifted to.
const JUMP: f64 = 0.06;
/// How much of the way back to the engine's place each look goes: its buffers come unevenly.
const EASE: f64 = 0.15;
/// How long before a port that would not open is tried again.
const RETRY: Duration = Duration::from_secs(2);

/// One message of the song: the frame it is due on, the port by its place, and its bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub at: u64,
    pub port: u16,
    pub bytes: [u8; 3],
}

/// Everything the synths play, sorted by frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub ports: Vec<String>,
    /// Sent as it is loaded: each synth's bank, program and knobs.
    pub set: Vec<(u16, [u8; 3])>,
    pub lines: Vec<Line>,
    pub rate: f64,
    /// Where the music starts and comes round to.
    pub from: u64,
    /// Where it comes round, if it does.
    pub to: Option<u64>,
    /// The channels keys are played live on.
    pub live: Vec<Way>,
    pub tempo: Option<TempoMap>,
}

/// Where keys played live on a channel go, and what its chord and arpeggio make of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    /// The channel's place in the rack, its port's among the score's, and the MIDI channel.
    pub channel: u16,
    pub port: u16,
    pub on: u8,
    pub figure: Figure,
}

impl Score {
    /// Has a synth's knob stand where it was turned to since this was made.
    fn put(&mut self, port: &str, bytes: [u8; 3]) {
        let Some(p) = self.ports.iter().position(|x| x == port).map(|p| p as u16) else { return };
        match self.set.iter_mut().find(|(q, b)| *q == p && b[..2] == bytes[..2]) {
            Some((_, b)) => *b = bytes,
            None => self.set.push((p, bytes)),
        }
    }
}

/// Bank and program changes that set a synth up, and its knobs that were turned.
fn set_up(port: u16, m: &MidiOut) -> Vec<(u16, [u8; 3])> {
    let ch = m.channel & 0xf;
    let bank =
        m.bank.into_iter().flat_map(|b| [[0xb0 | ch, 0, (b >> 7) as u8 & 0x7f], [0xb0 | ch, 32, b as u8 & 0x7f]]);
    // The sound picked first, as it brings its own knobs.
    let knobs = m.controls.iter().filter_map(|(n, v)| Some([0xb0 | ch, *n, (*v)?.round() as u8]));
    bank.chain(m.program.map(|n| [0xc0 | ch, n & 0x7f, 0])).chain(knobs).map(|b| (port, b)).collect()
}

/// What the hardware channels of `p` play in the build `b`, which starts its loop at `from` ticks, at `rate`.
pub fn score(p: &Project, b: &Built, from: i64, rate: f32) -> Score {
    let mut tempo = b.project.tempo.clone();
    tempo.prepare(f64::from(rate));
    let mut s = Score { rate: f64::from(rate), from: tempo.sample_at(from as f64) as u64, ..Score::default() };
    for (place, (ch, id)) in (0..).zip(p.channels.iter().zip(&b.tracks)) {
        let (Sound::Midi(m), Some(t)) = (&ch.sound, id.and_then(|id| b.project.track(id))) else { continue };
        if m.port.is_empty() {
            continue;
        }
        let port = s.ports.iter().position(|x| *x == m.port).unwrap_or_else(|| {
            s.ports.push(m.port.clone());
            s.ports.len() - 1
        }) as u16;
        let c = m.channel & 0xf;
        s.live.push(Way { channel: place, port, on: c, figure: t.figure });
        s.set.extend(set_up(port, m));
        if t.strip.mute {
            continue;
        }
        let events = sequence::events(t, &b.project.patterns, &tempo);
        // A note's colour names its channel; the others are on the synth's own.
        let on = |e: &sequence::Event| e.channel.checked_sub(1).unwrap_or(m.channel) & 0xf;
        let (mut given, mut slides) = ([[false; 4]; 16], [false; 16]);
        for e in &events {
            let own = [e.pan, e.bend, e.modulation, e.mod_y];
            given[usize::from(on(e))].iter_mut().zip(own).for_each(|(g, v)| *g |= v != 0.0);
            slides[usize::from(on(e))] |= e.moves;
        }
        // Slides turn the synth's wheel, set to reach far enough for them.
        s.set.extend((0u8..16).zip(slides).filter(|c| c.1).flat_map(|(c, _)| reach(c)).map(|m| (port, m)));
        for e in events {
            let c = on(&e);
            if e.velocity > 0.0 || e.moves {
                let far = if slides[usize::from(c)] { REACH } else { WHEEL };
                let sent = own(&e, c, far).into_iter().zip(given[usize::from(c)]).filter(|(_, given)| *given);
                s.lines.extend(sent.map(|(bytes, _)| Line { at: e.at, port, bytes }));
            }
            if e.moves {
                continue;
            }
            let seven = |v: f32| (v * 127.0).round().clamp(0.0, 127.0) as u8;
            let bytes = match e.velocity > 0.0 {
                // The fader turns the synth down by how hard its keys are struck.
                true => [0x90 | c, e.key & 0x7f, seven(e.velocity * (ch.volume / 0.8).min(1.0)).max(1)],
                false => [0x80 | c, e.key & 0x7f, seven(e.release)],
            };
            s.lines.push(Line { at: e.at, port, bytes });
        }
        // Its knobs as the song turns them, looked at as often as a cable has room for.
        let end = t.strip.automation.iter().filter_map(|l| l.points.last()).map(|p| p.tick).max().unwrap_or(-1);
        // The end itself too, wherever it falls between two looks.
        let looks = (0..=end).step_by(MOVES).chain((end >= 0).then_some(end));
        let mut told: HashMap<u8, u8> = HashMap::new();
        for (id, tick, v) in automation::moves(&t.strip.automation, looks) {
            let v = v.round().clamp(0.0, 127.0) as u8;
            if id.slot == Slot::Source && told.insert(id.index, v) != Some(v) {
                s.lines.push(Line { at: tempo.sample_at(tick as f64) as u64, port, bytes: [0xb0 | c, id.index, v] });
            }
        }
    }
    // Keys let go first, then what the next are played with, then those.
    s.lines.sort_by_key(|l| {
        let turn = match l.bytes[0] & 0xf0 {
            0x80 => 0,
            0x90 => 2,
            _ => 1,
        };
        (l.at, turn)
    });
    s.to = b.project.looped.map(|l| tempo.sample_at(l.1 as f64).round() as u64);
    s.tempo = Some(tempo);
    s
}

/// What sets the synths of `new` up that `old` did not say: all a synth has when its sound is another, else only the
/// knobs that stand elsewhere, so its own are not put back by them.
fn news<'a>(old: &'a Score, new: &'a Score) -> impl Iterator<Item = (&'a str, [u8; 3])> {
    fn named(s: &Score) -> impl Iterator<Item = (&str, [u8; 3])> {
        s.set.iter().map(|(p, b)| (s.ports[usize::from(*p)].as_str(), *b))
    }
    let sound = |b: &[u8; 3]| b[0] & 0xf0 == 0xc0 || matches!(b[1], 0 | 32);
    let of = move |s: &'a Score, port: &str, ch: u8| -> Vec<[u8; 3]> {
        named(s).filter(|(p, b)| *p == port && b[0] & 0xf == ch && sound(b)).map(|x| x.1).collect()
    };
    // One the song turned and no longer does goes back to where it was put.
    let turned = |s: &'a Score| -> HashSet<(&'a str, [u8; 2])> {
        let knobs = s.lines.iter().filter(|l| l.bytes[0] & 0xf0 == 0xb0);
        knobs.map(|l| (s.ports[usize::from(l.port)].as_str(), [l.bytes[0], l.bytes[1]])).collect()
    };
    let (before, now) = (turned(old), turned(new));
    named(new).filter(move |(p, b)| {
        let ch = b[0] & 0xf;
        let knob = (*p, [b[0], b[1]]);
        if before.contains(&knob) && !now.contains(&knob) {
            return true;
        }
        of(old, p, ch) != of(new, p, ch) || !named(old).any(|x| x == (*p, *b))
    })
}

/// The semitones a synth's wheel bends by unless it is set otherwise, and those it is set to where notes slide.
const WHEEL: u8 = 2;
const REACH: u8 = 24;

/// The messages that set MIDI channel `c`'s wheel to reach [`REACH`].
fn reach(c: u8) -> [[u8; 3]; 3] {
    [[0xb0 | c, 101, 0], [0xb0 | c, 100, 0], [0xb0 | c, 6, REACH]]
}

/// A note's own pan, fine pitch and two modulations as a synth on channel `c` is told them ahead of it: controller
/// 10, the wheel, and the controllers for brightness and resonance. Where any note of a channel has one, every note
/// there sends it, so none keeps the last one's.
fn own(e: &sequence::Event, c: u8, far: u8) -> [[u8; 3]; 4] {
    let seven = |v: f32| (v * 127.0).round().clamp(0.0, 127.0) as u8;
    let [low, high] = ride::wheel(e.bend, far);
    [
        [0xb0 | c, 10, (64.0 + e.pan * 64.0).round().clamp(0.0, 127.0) as u8],
        [0xe0 | c, low, high],
        [0xb0 | c, 74, seven(e.modulation)],
        [0xb0 | c, 71, seven(e.mod_y)],
    ]
}

enum Say {
    Score(Box<Score>),
    Now(Arc<str>, [u8; 3]),
    /// A key of a channel, let go at velocity 0; whether its arpeggio may hold it on.
    Key(u16, u8, u8, bool),
    Panic,
    /// A knob turned by hand: it is where the song comes back to from then on.
    Knob(Arc<str>, [u8; 3]),
}

/// Where the engine is between its buffers.
#[derive(Clone, Copy, Debug)]
struct Place {
    frame: f64,
    at: Instant,
    /// The engine's own count when last read, to tell a new one.
    read: u64,
}

impl Place {
    /// Moves on to `now`, eased towards the engine's count when that is new; true when it jumped.
    fn go(&mut self, read: u64, now: Instant, rate: f64) -> bool {
        let due = self.frame + now.duration_since(self.at).as_secs_f64() * rate;
        self.at = now;
        if read == self.read {
            self.frame = due;
            return false;
        }
        self.read = read;
        let off = read as f64 - due;
        let jumped = off.abs() > JUMP * rate;
        self.frame = if jumped { read as f64 } else { due + off * EASE };
        jumped
    }
}

/// Follows the engine as it is heard: `late` frames after it plays them, so a synth sounds with the speakers. Gone
/// round the loop, the end of the last pass is still to be heard before the start of the next.
#[derive(Debug, Default)]
struct Ear {
    now: Option<Place>,
    /// The pass before, and when it has been heard out.
    last: Option<(Place, Instant)>,
}

/// What an [`Ear`] says to do.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Go {
    /// On to this frame.
    On(u64),
    /// From this frame anew, then on to the other.
    Anew(u64, u64),
}

impl Ear {
    fn hear(&mut self, read: u64, now: Instant, rate: f64, late: f64, from: u64) -> Go {
        let at = |p: &Place| (p.frame - late).max(0.0) as u64;
        let Some(p) = &mut self.now else {
            let p = Place { frame: read as f64, at: now, read };
            self.now = Some(p);
            // What was due between the start and the first look is played late rather than not.
            let start = read.saturating_sub((JUMP * rate) as u64).max(from.min(read));
            return Go::Anew(start, at(&p));
        };
        let before = *p;
        if p.go(read, now, rate) {
            let out = now + Duration::from_secs_f64((late / rate).max(0.0));
            self.last = Some((before, out));
        }
        let here = *p;
        if let Some((mut old, until)) = self.last {
            if now < until {
                old.go(old.read, now, rate);
                self.last = Some((old, until));
                return Go::On(at(&old));
            }
            self.last = None;
            let back = ((JUMP * rate) as u64).min(here.frame as u64);
            return Go::Anew((here.frame as u64 - back).max(from.min(here.frame as u64)), at(&here));
        }
        Go::On(at(&here))
    }
}

/// Plays a score: what is due as the place moves on, and which notes are sounding.
#[derive(Debug, Default)]
struct Hand {
    next: usize,
    /// How many times each key of each port and channel is down.
    down: HashMap<(u16, u8, u8), u16>,
}

impl Hand {
    /// Lets go of every note.
    fn release(&mut self, mut out: impl FnMut(u16, [u8; 3])) {
        for ((port, ch, key), _) in self.down.drain() {
            out(port, [0x80 | ch, key, 64]);
        }
    }

    /// Goes to `frame`: the next line is the first from there, and the knobs the song turns are put where it has them
    /// by then, or, before it turns them, where they were put by hand.
    fn chase(&mut self, s: &Score, frame: u64, mut out: impl FnMut(u16, [u8; 3])) {
        self.next = s.lines.partition_point(|l| l.at < frame);
        let mut seen = HashSet::new();
        let turns = |l: &&Line| l.bytes[0] & 0xf0 == 0xb0;
        for l in s.lines[..self.next].iter().rev().filter(turns) {
            if seen.insert((l.port, l.bytes[0], l.bytes[1])) {
                out(l.port, l.bytes);
            }
        }
        for l in s.lines[self.next..].iter().filter(turns) {
            let same = |(p, b): &&(u16, [u8; 3])| *p == l.port && b[..2] == l.bytes[..2];
            if seen.insert((l.port, l.bytes[0], l.bytes[1]))
                && let Some((p, b)) = s.set.iter().find(same)
            {
                out(*p, *b);
            }
        }
    }

    fn seek(&mut self, s: &Score, frame: u64, mut out: impl FnMut(u16, [u8; 3])) {
        self.release(&mut out);
        self.chase(s, frame, out);
    }

    fn play(&mut self, s: &Score, to: u64, mut out: impl FnMut(u16, [u8; 3])) {
        while let Some(l) = s.lines.get(self.next).filter(|l| l.at <= to) {
            self.next += 1;
            let key = (l.port, l.bytes[0] & 0xf, l.bytes[1]);
            match l.bytes[0] & 0xf0 {
                0x90 => *self.down.entry(key).or_default() += 1,
                0x80 => {
                    let Some(n) = self.down.get_mut(&key) else { continue };
                    *n -= 1;
                    // Struck again before it was let go: the later one sounds on.
                    if *n > 0 {
                        continue;
                    }
                    self.down.remove(&key);
                }
                _ => {}
            }
            out(l.port, l.bytes);
        }
    }
}

/// The synths' handle; dropping it lets every note go and ends the thread.
#[derive(Clone, Debug)]
pub struct Synths(Sender<Say>);

impl Synths {
    pub fn start(telemetry: Arc<Telemetry>) -> Synths {
        let (tx, rx) = channel();
        let made = std::thread::Builder::new().name("create-synths".into()).spawn(move || run(&telemetry, &rx));
        if let Err(e) = made {
            crate::log::note(&format!("Create cannot play synths: {e}"));
        }
        Synths(tx)
    }

    /// Synths that only note what they are sent, and what tells it since it was last asked; a key by the channel of
    /// the rack it was played on.
    #[cfg(test)]
    pub fn tapped() -> (Synths, impl Fn() -> Vec<(String, [u8; 3])>) {
        let (tx, rx) = channel();
        let sent = move || {
            let one = |say| match say {
                Say::Now(p, b) | Say::Knob(p, b) => Some((p.to_string(), b)),
                Say::Key(c, key, vel, _) => {
                    Some((format!("channel {c}"), [if vel > 0 { 0x90 } else { 0x80 }, key, vel]))
                }
                _ => None,
            };
            rx.try_iter().filter_map(one).collect()
        };
        (Synths(tx), sent)
    }

    pub fn load(&self, s: Score) {
        let _ = self.0.send(Say::Score(Box::new(s)));
    }

    /// Turns a synth's knob now, and for good.
    pub fn knob(&self, port: &Arc<str>, bytes: [u8; 3]) {
        let _ = self.0.send(Say::Knob(port.clone(), bytes));
    }

    /// Sends a message now, as it is.
    pub fn now(&self, port: &Arc<str>, bytes: [u8; 3]) {
        let _ = self.0.send(Say::Now(port.clone(), bytes));
    }

    /// Plays a key live on a channel now, or lets it go at velocity 0; `held` as its arpeggio may hold it on.
    pub fn key(&self, channel: u16, key: u8, vel: u8, held: bool) {
        let _ = self.0.send(Say::Key(channel, key, vel, held));
    }

    /// Every key played live let go.
    pub fn panic(&self) {
        let _ = self.0.send(Say::Panic);
    }
}

/// The ports open, by name, and when one that would not was last tried.
#[derive(Default)]
struct Ports {
    open: HashMap<String, Port>,
    shut: HashMap<String, Instant>,
}

impl Ports {
    fn send(&mut self, name: &str, bytes: [u8; 3]) {
        if !self.open.contains_key(name) {
            if self.shut.get(name).is_some_and(|t| t.elapsed() < RETRY) {
                return;
            }
            match Port::open(name) {
                Some(p) => {
                    self.shut.remove(name);
                    self.open.insert(name.to_owned(), p);
                }
                None => {
                    self.shut.insert(name.to_owned(), Instant::now());
                    return;
                }
            }
        }
        let n = if matches!(bytes[0] & 0xf0, 0xc0 | 0xd0) { 2 } else { 3 };
        if self.open.get_mut(name).is_some_and(|p| !p.send(&bytes[..n])) {
            self.open.remove(name);
        }
    }
}

/// Keys played live on the hardware channels, each through its own chord and arpeggio.
#[derive(Debug, Default)]
struct Fingers {
    on: Vec<(Way, Player)>,
    /// When they were last played, and the frame of the song then.
    at: Option<Instant>,
    frame: Option<u64>,
}

impl Fingers {
    fn busy(&self) -> bool {
        self.on.iter().any(|(_, p)| p.busy())
    }

    /// The channels as an edited score has them: one that still plays the same synth goes on, the others let go.
    fn follow(&mut self, s: &Score, was: &[String], mut out: impl FnMut(&str, [u8; 3])) {
        let Some(tempo) = &s.tempo else { return };
        let mut old = std::mem::take(&mut self.on);
        for way in &s.live {
            let port = &s.ports[usize::from(way.port)];
            let same = |w: &Way| w.channel == way.channel && w.on == way.on && was[usize::from(w.port)] == *port;
            let player = match old.iter().position(|(w, _)| same(w)) {
                Some(k) => {
                    let mut player = old.swap_remove(k).1;
                    player.take_up(way.figure, tempo.clone());
                    player
                }
                None => Player::new(way.figure, tempo.clone()),
            };
            self.on.push((*way, player));
        }
        for (w, mut p) in old {
            p.stop(|key, _| out(&was[usize::from(w.port)], [0x80 | w.on, key, 64]));
        }
    }

    fn key(&mut self, channel: u16, key: u8, vel: u8, held: bool) {
        // From here on, not from when something last played.
        if !self.busy() {
            (self.at, self.frame) = (None, None);
        }
        if let Some((_, p)) = self.on.iter_mut().find(|(w, _)| w.channel == channel) {
            p.key(key, f32::from(vel) / 127.0, held);
        }
    }

    /// Plays what is due up to `now`; `frame` is where the song is while it plays, and `round` the start of the loop
    /// and its end.
    fn play(
        &mut self,
        now: Instant,
        frame: Option<u64>,
        round: (u64, Option<u64>),
        rate: f64,
        mut out: impl FnMut(u16, [u8; 3]),
    ) {
        let least = (TICK.as_secs_f64() * rate) as u64;
        let near = least * 50;
        let (start, end) = (round.0, round.1.unwrap_or(u64::MAX));
        // Until the first of the song has reached the speakers it stands at nought: keys go on by themselves.
        let Some(b) = frame.filter(|b| *b > 0 || self.frame.is_some()) else {
            self.frame = None;
            // The part of a frame left over is counted at the next look, so the run keeps its time.
            let frames = self.at.map_or(1, |t| (now.duration_since(t).as_secs_f64() * rate) as u64);
            self.at = match self.at {
                Some(t) if frames < near => Some(t + Duration::from_secs_f64(frames as f64 / rate)),
                _ => Some(now),
            };
            return self.run(None, frames.min(near), &mut out);
        };
        self.at = Some(now);
        let from = match self.frame {
            // On from the look before, and no further than the loop goes: what follows is its start. A place eased
            // back a little waits until it is past where it was.
            Some(a) if a.abs_diff(b) < near => {
                let b = if a <= end { b.min(end) } else { b };
                if b > a {
                    self.run(Some(a), b - a, &mut out);
                    self.frame = Some(b);
                }
                return;
            }
            // Round the loop: what was left of it, then its start.
            Some(a) if b < a && a <= end && end - a < near && b >= start && b - start < near => {
                self.run(Some(a), end - a, &mut out);
                start
            }
            // The first look at the song, begun or begun again, takes in its first frame.
            _ if b < near => 0,
            _ => b.saturating_sub(least),
        };
        self.run(Some(from), b - from, &mut out);
        self.frame = Some(b);
    }

    /// Every channel's keys over `frames` frames, from one of the song or by themselves.
    fn run(&mut self, from: Option<u64>, frames: u64, out: &mut impl FnMut(u16, [u8; 3])) {
        if frames == 0 {
            return;
        }
        for (w, p) in &mut self.on {
            p.run(from, frames as usize, |key, v| {
                let bytes = match v > 0.0 {
                    true => [0x90 | w.on, key, ((v * 127.0).round() as u8).clamp(1, 127)],
                    false => [0x80 | w.on, key, 64],
                };
                out(w.port, bytes);
            });
        }
    }

    fn stop(&mut self, mut out: impl FnMut(u16, [u8; 3])) {
        for (w, p) in &mut self.on {
            p.stop(|key, _| out(w.port, [0x80 | w.on, key, 64]));
        }
    }
}

fn run(telemetry: &Telemetry, say: &Receiver<Say>) {
    let (mut ports, mut score, mut hand) = (Ports::default(), Score::default(), Hand::default());
    let (mut ear, mut fingers) = (Ear::default(), Fingers::default());
    let mut sounded = false;
    loop {
        let playing = telemetry.playing();
        let busy = playing && !score.lines.is_empty() || fingers.busy();
        match say.recv_timeout(if busy { TICK } else { IDLE }) {
            Ok(Say::Now(port, bytes)) => ports.send(&port, bytes),
            Ok(Say::Key(channel, key, vel, held)) => fingers.key(channel, key, vel, held),
            Ok(Say::Panic) => fingers.stop(|p, b| ports.send(&score.ports[usize::from(p)], b)),
            Ok(Say::Knob(port, bytes)) => {
                score.put(&port, bytes);
                ports.send(&port, bytes);
            }
            Ok(Say::Score(s)) => {
                // The same synths go on with the edited song from where it is; notes held are let go of.
                let was = std::mem::replace(&mut score, *s);
                hand.release(|p, b| ports.send(&was.ports[usize::from(p)], b));
                fingers.follow(&score, &was.ports, |p, b| ports.send(p, b));
                news(&was, &score).for_each(|(p, b)| ports.send(p, b));
                let from = ear.now.map_or(score.from, |p| p.frame as u64);
                if telemetry.playing() {
                    // What was set anew by hand gives way to where the song has it now.
                    hand.chase(&score, from, |p, b| ports.send(&score.ports[usize::from(p)], b));
                } else {
                    hand.next = score.lines.partition_point(|l| l.at < from);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                let mut out = |p: u16, b: [u8; 3]| ports.send(&score.ports[usize::from(p)], b);
                fingers.stop(&mut out);
                return hand.release(out);
            }
        }
        let (now, playing) = (Instant::now(), telemetry.playing());
        let mut out = |p: u16, b: [u8; 3]| ports.send(&score.ports[usize::from(p)], b);
        // As the engine does, a stop lets go of the keys too.
        if std::mem::replace(&mut sounded, playing) && !playing {
            fingers.stop(&mut out);
        }
        if !playing {
            if std::mem::take(&mut ear).now.is_some() {
                hand.release(&mut out);
            }
            fingers.play(now, None, (0, None), score.rate, &mut out);
            continue;
        }
        if score.lines.is_empty() && !fingers.busy() {
            ear = Ear::default();
            continue;
        }
        let late = djsugar_engine::output_delay() * score.rate;
        let to = match ear.hear(telemetry.sample(), now, score.rate, late, score.from) {
            Go::On(to) => to,
            Go::Anew(from, to) => {
                hand.seek(&score, from, &mut out);
                to
            }
        };
        hand.play(&score, to, &mut out);
        fingers.play(now, Some(to), (score.from, score.to), score.rate, &mut out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_runs_on_between_buffers_and_jumps_with_the_loop() {
        let t = Instant::now();
        let mut p = Place { frame: 0.0, at: t, read: 0 };
        // Buffers of 480 frames told of up to 4 ms late: the place still runs evenly.
        let mut last = 0.0;
        for ms in 1..500u64 {
            let read = (ms.saturating_sub(ms % 3) / 10) * 480;
            assert!(!p.go(read, t + Duration::from_millis(ms), 48_000.0), "at {ms} ms");
            assert!(p.frame > last && p.frame - last < 48.0 * 4.0, "at {ms} ms: {last} to {}", p.frame);
            last = p.frame;
        }
        assert!((last - 499.0 * 48.0).abs() < 600.0, "{last}");
        assert!(p.go(100, t + Duration::from_millis(501), 48_000.0), "round the loop");
        assert_eq!(p.frame, 100.0);
    }

    #[test]
    fn a_synth_sounds_with_the_speakers_round_the_loop_too() {
        let (t, ms) = (Instant::now(), |n: u64| Duration::from_millis(n));
        let (mut e, rate) = (Ear::default(), 1000.0);
        // A hundred milliseconds of sound on its way to the speakers.
        let mut hear = |read, at| e.hear(read, t + ms(at), rate, 100.0, 0);
        assert_eq!(hear(0, 0), Go::Anew(0, 0));
        for k in 1..=50 {
            hear(k * 10, k * 10);
        }
        assert_eq!(hear(510, 510), Go::On(410));
        assert_eq!(hear(0, 520), Go::On(420), "round the loop, the last pass is heard out");
        assert_eq!(hear(90, 610), Go::On(510));
        assert_eq!(hear(110, 630), Go::Anew(50, 10));
        assert_eq!(hear(120, 640), Go::On(20));
    }

    #[test]
    fn a_hardware_channel_plays_its_pattern_out_of_its_port() {
        use super::super::render::{Decoded, What, clips, to_studio};
        let mut p = Project { bpm: 120.0, ..Project::default() };
        let m = MidiOut {
            port: "Synth".into(),
            channel: 2,
            program: Some(5),
            bank: Some(130),
            controls: vec![(74, Some(9.4)), (71, None)],
        };
        p.set_sound(4, Sound::Midi(m));
        p.patterns[0].notes[4] = vec![super::super::Note::new(96, 48, 40, 127)];
        let b = to_studio(&p, &clips(&p, What::Pattern(0)), 0, &mut Decoded::default());
        let s = score(&p, &b, 0, 48_000.0);
        assert_eq!((s.ports.as_slice(), s.from), (&["Synth".to_owned()][..], 0));
        assert_eq!(s.set, [(0, [0xb2, 0, 1]), (0, [0xb2, 32, 2]), (0, [0xc2, 5, 0]), (0, [0xb2, 74, 9])]);
        // The bass is a little under full on its fader.
        assert_eq!(s.lines[0], Line { at: 24_000, port: 0, bytes: [0x92, 40, 111] });
        assert_eq!((s.lines[1].at, s.lines[1].bytes[0], s.lines.len()), (36_000, 0x82, 2));
        assert_eq!((s.live.len(), s.live[0].channel, s.live[0].on), (1, 4, 2));
        // A slide turns the wheel up to its key, and the next note starts with it back.
        let slide = super::super::Note { carry: true, ..super::super::Note::new(108, 12, 52, 100) };
        p.patterns[0].notes[4].extend([slide, super::super::Note::new(192, 24, 40, 127)]);
        let b = to_studio(&p, &clips(&p, What::Pattern(0)), 0, &mut Decoded::default());
        let s = score(&p, &b, 0, 48_000.0);
        assert_eq!(s.set[4..], [(0, [0xb2, 101, 0]), (0, [0xb2, 100, 0]), (0, [0xb2, 6, 24])]);
        let wheel: Vec<_> = s.lines.iter().filter(|l| l.bytes[0] == 0xe2).map(|l| (l.at, l.bytes[2])).collect();
        assert_eq!((wheel[wheel.len() - 2], wheel[wheel.len() - 1]), ((30_000, 96), (48_000, 64)));
        assert_eq!(s.lines.iter().filter(|l| l.bytes[0] == 0x92).count(), 2, "the slide strikes no key");
        p.channels[4].mute = true;
        let b = to_studio(&p, &clips(&p, What::Pattern(0)), 0, &mut Decoded::default());
        assert!(score(&p, &b, 0, 48_000.0).lines.is_empty());
    }

    #[test]
    fn a_synths_knob_is_turned_by_the_song_and_stands_right_wherever_it_starts() {
        use super::super::knobs::CHANNEL_KNOB;
        use super::super::render::{Decoded, What, clips, to_studio};
        use super::super::{Clip, Kind, Point};
        use djsugar_studio::param::ParamId;
        let mut p = Project { bpm: 120.0, ..Project::default() };
        p.set_sound(4, Sound::Midi(MidiOut::on("Synth")));
        let id = ParamId::new(4, Slot::Source, CHANNEL_KNOB + 74);
        let points = vec![Point::new(0.0, 0.0), Point::new(1.0, 1.0)];
        p.clips.push(Clip::new(1, 0, 16, Kind::Automation { param: id, points }));
        let b = to_studio(&p, &clips(&p, What::Song), 0, &mut Decoded::default());
        let s = score(&p, &b, 0, 48_000.0);
        let turns: Vec<&Line> = s.lines.iter().filter(|l| l.bytes[0] == 0xb0).collect();
        assert!(turns.len() > 100 && turns.len() <= 128, "each step once: {}", turns.len());
        assert!(turns.windows(2).all(|w| w[0].bytes[2] < w[1].bytes[2] && w[0].at < w[1].at));
        // Two seconds to a bar: half way through, it is half way up.
        let (mut h, mut got) = (Hand::default(), Vec::new());
        h.seek(&s, 48_000, |_, b| got.push(b));
        assert!(matches!(got[..], [[0xb0, 74, 62..=65]]), "{got:?}");
        // Turned by hand before the song turns it from the second bar on, from the start it is as it was put.
        let mut q = p.clone();
        if let Sound::Midi(m) = &mut q.channels[4].sound {
            m.turn(74, 90.0);
        }
        q.clips.last_mut().unwrap().at = 16;
        if let Kind::Automation { points, .. } = &mut q.clips.last_mut().unwrap().kind {
            *points = vec![Point::new(0.0, 1.0), Point::new(0.9973, 0.5), Point::new(0.9973, 0.0)];
        }
        let b2 = to_studio(&q, &clips(&q, What::Song), 0, &mut Decoded::default());
        let late = score(&q, &b2, 0, 48_000.0);
        got.clear();
        h.seek(&late, 0, |_, b| got.push(b));
        assert_eq!(got, [[0xb0, 74, 90]]);
        // Turned again by hand with nothing made anew, it is that it comes back to.
        let mut turned = late.clone();
        turned.put("Synth", [0xb0, 74, 33]);
        turned.put("Gone", [0xb0, 74, 1]);
        got.clear();
        h.seek(&turned, 0, |_, b| got.push(b));
        assert_eq!(got, [[0xb0, 74, 33]]);
        // Let go of alone, its knobs stay; an edited song has them where it is by now.
        got.clear();
        h.release(|_, b| got.push(b));
        assert!(got.is_empty());
        h.chase(&late, 150_000, |_, b| got.push(b));
        assert!(matches!(got[..], [[0xb0, 74, 60..=127]]), "{got:?}");
        assert_eq!(late.lines.iter().rev().find(|l| l.bytes[0] == 0xb0).unwrap().bytes[2], 0, "its last point is told");
        // Turned by hand where the song leaves it, only that knob is told; another sound tells them all.
        let with = |f: &dyn Fn(&mut MidiOut)| {
            let mut q = p.clone();
            if let Sound::Midi(m) = &mut q.channels[4].sound {
                (m.program, m.bank) = (Some(3), None);
                m.turn(71, 5.0);
                f(m);
            }
            score(&q, &b, 0, 48_000.0)
        };
        let (old, knob, sound) = (with(&|_| ()), with(&|m| m.turn(74, 80.0)), with(&|m| m.program = Some(4)));
        assert_eq!(news(&old, &knob).collect::<Vec<_>>(), [("Synth", [0xb0, 74, 80])]);
        assert_eq!(news(&old, &sound).count(), 2);
        assert_eq!(news(&old, &old).count(), 0);
        // The clip that turned it taken away, it goes back to where it was put.
        let mut still = late.clone();
        still.lines.retain(|l| l.bytes[0] & 0xf0 != 0xb0);
        assert_eq!(news(&late, &still).collect::<Vec<_>>(), [("Synth", [0xb0, 74, 90])]);
    }

    #[test]
    fn keys_on_a_hardware_channel_make_its_chord_and_arpeggio() {
        use super::super::render::{Decoded, What, clips, to_studio};
        let mut p = Project { bpm: 120.0, ..Project::default() };
        let m = |channel| Sound::Midi(MidiOut { port: "Synth".into(), channel, ..MidiOut::default() });
        p.set_sound(4, m(2));
        let made = |p: &Project| {
            let b = to_studio(p, &clips(p, What::Pattern(0)), 0, &mut Decoded::default());
            score(p, &b, 0, 48_000.0)
        };
        let chord = |p: &mut Project, name: &str| {
            p.channels[4].play.chord = super::super::Play::CHORDS.iter().position(|c| c.0 == name).unwrap() as u8;
        };
        chord(&mut p, "Major");
        let (s, t, ms) = (made(&p), Instant::now(), |n: u64| Duration::from_millis(n));
        let (mut f, mut got) = (Fingers::default(), Vec::new());
        f.follow(&s, &[], |_, _| panic!("nothing sounds yet"));
        f.key(4, 60, 127, true);
        f.play(t, None, (0, None), s.rate, |_, b| got.push(b));
        assert_eq!(got, [[0x92, 60, 127], [0x92, 64, 127], [0x92, 67, 127]]);
        f.key(4, 60, 0, true);
        got.clear();
        f.play(t + ms(1), None, (0, None), s.rate, |_, b| got.push(b));
        assert_eq!(got.iter().map(|b| (b[0], b[1])).collect::<Vec<_>>(), [(0x82, 60), (0x82, 64), (0x82, 67)]);
        // A sixteenth lasts 125 ms at 120 BPM: with the song, the notes fall on its steps.
        super::super::figures::ARPS[0].put(&mut p.channels[4].play);
        let was = s.ports;
        let s = made(&p);
        f.follow(&s, &was, |_, _| panic!("nothing sounds now"));
        f.key(4, 60, 100, true);
        let mut on = Vec::new();
        for k in 0..400u64 {
            let at = t + ms(1000 + k);
            f.play(at, Some(1000 + k * 48), (0, None), s.rate, |_, b| on.extend((b[0] == 0x92).then_some((k, b[1]))));
        }
        let steps: Vec<u64> = on.iter().map(|n| (n.0 * 48 + 1000) / 48).collect();
        assert_eq!(on.iter().map(|n| n.1).collect::<Vec<_>>(), [60, 64, 67, 72], "{on:?}");
        assert!(steps[1..].iter().zip([125, 250, 375]).all(|(a, b)| a.abs_diff(b) <= 2), "{steps:?}");
        // The song's first frame stands until it is heard, and a place eased back plays nothing twice.
        f.stop(|_, _| {});
        f.key(4, 60, 100, true);
        let mut struck = 0;
        for k in 0..50u64 {
            f.play(t + ms(2000 + k), Some(0), (0, None), s.rate, |_, b| struck += usize::from(b[0] == 0x92));
        }
        assert_eq!(struck, 1);
        for (k, frame) in [(0, 5990u64), (1, 6040), (2, 6010), (3, 6060), (4, 6110)] {
            f.play(t + ms(2100 + k), Some(frame), (0, None), s.rate, |_, b| struck += usize::from(b[0] == 0x92));
        }
        assert_eq!(struck, 2, "the step at 6000 once");
        // However far on the first look at the song finds it, its first step is not missed.
        f.stop(|_, _| {});
        f.key(4, 60, 100, true);
        f.play(t + ms(3000), Some(0), (0, None), s.rate, |_, _| {});
        let mut at = Vec::new();
        for (k, frame) in [(2, 96u64), (3, 144)] {
            f.play(t + ms(3000 + k), Some(frame), (0, None), s.rate, |_, b| at.extend((b[0] == 0x92).then_some(frame)));
        }
        assert_eq!(at, [96]);
        // On another MIDI channel, what sounds on the old one is let go of there.
        p.set_sound(4, m(5));
        let mut left = Vec::new();
        f.play(t + ms(1410), Some(24_000), (0, None), s.rate, |_, _| {});
        f.follow(&made(&p), &s.ports, |port, b| left.push((port.to_owned(), b[0])));
        assert!(left.iter().all(|l| *l == ("Synth".to_owned(), 0x82)) && !left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_held_arpeggio_goes_round_the_loop_a_step_at_a_time_whatever_the_buffers() {
        let rate = 48_000.0;
        let mut tempo = TempoMap::new(120.0);
        tempo.prepare(rate);
        let mut play = super::super::Play::default();
        (play.arp, play.run.gate) = (super::super::Arp::Up, 50);
        let way = Way { channel: 0, port: 0, on: 0, figure: play.figure((0, 0), 0.0, true) };
        // A bar round and round, 6,000 frames to a step, with and without a count-in of a beat before it.
        for (buffer, late, lead) in [
            (128u64, 0.0, 0u64),
            (480, 0.0, 0),
            (480, 960.0, 0),
            (1024, 2048.0, 0),
            (1024, 0.0, 24_000),
            (480, 9600.0, 0),
        ] {
            let s = Score {
                ports: vec!["A".into()],
                live: vec![way],
                tempo: Some(tempo.clone()),
                rate,
                ..Score::default()
            };
            let (from, to) = (lead, lead + 96_000);
            let (mut ear, mut f, t, mut on) = (Ear::default(), Fingers::default(), Instant::now(), Vec::new());
            f.follow(&s, &[], |_, _| {});
            f.key(0, 60, 100, true);
            // Looks a little over a millisecond apart, the engine's place told of a buffer at a time.
            let passes = 12;
            for k in 1..(passes * 96_000 + lead) / 53 {
                let mut read = k * 53 / buffer * buffer;
                if read >= to {
                    read = from + (read - from) % (to - from);
                }
                let now = t + Duration::from_secs_f64(k as f64 * 53.0 / rate);
                let (Go::On(at) | Go::Anew(_, at)) = ear.hear(read, now, rate, late, from);
                f.play(now, Some(at), (from, Some(to)), rate, |_, b| on.extend((b[0] == 0x90).then_some(k * 53)));
            }
            // After it has settled, each strike is a step after the last.
            let gaps: Vec<u64> = on.windows(2).map(|w| w[1] - w[0]).skip(4).collect();
            let off = gaps.iter().filter(|g| g.abs_diff(6000) > 3000).count();
            let name = format!("buffers of {buffer}, {late} late, {lead} counted in");
            assert!(gaps.len() as u64 >= passes * 16 - 12 && off == 0, "{name}: {off} of {} off", gaps.len());
        }
        // Begun again from the middle the first step is there, and standing still a step lasts as long as it should.
        let s =
            Score { ports: vec!["A".into()], live: vec![way], tempo: Some(tempo.clone()), rate, ..Score::default() };
        let (mut f, t, mut on) = (Fingers::default(), Instant::now(), Vec::new());
        f.follow(&s, &[], |_, _| {});
        f.key(0, 60, 100, true);
        for (k, frame) in [(0, 40_000u64), (1, 40_050), (2, 300), (3, 350)] {
            f.play(t + Duration::from_millis(k), Some(frame), (0, Some(96_000)), rate, |_, b| {
                on.extend((b[0] == 0x90).then_some(frame));
            });
        }
        assert_eq!(on, [300]);
        f.stop(|_, _| {});
        f.key(0, 60, 100, true);
        let mut last = 0.0;
        for k in 0..9000u32 {
            let ms = f64::from(k) * 1.117;
            f.play(t + Duration::from_secs_f64(1.0 + ms / 1000.0), None, (0, None), rate, |_, b| {
                if b[0] == 0x90 {
                    last = ms;
                }
            });
        }
        assert!((last / 125.0).fract().min(1.0 - (last / 125.0).fract()) < 0.03, "ten seconds on, at {last}");
        // A key pressed 30 ms before the count-in ends waits for the beat, and strikes it once.
        let s = Score { ports: vec!["A".into()], live: vec![way], tempo: Some(tempo), rate, ..Score::default() };
        let (mut f, t, mut on) = (Fingers::default(), Instant::now(), Vec::new());
        f.follow(&s, &[], |_, _| {});
        for k in 0..500u64 {
            if k == 470 {
                f.key(0, 60, 100, true);
            }
            let now = t + Duration::from_millis(k);
            f.play(now, Some(k * 48), (24_000, Some(120_000)), rate, |_, b| on.extend((b[0] == 0x90).then_some(k)));
        }
        assert!(on.is_empty(), "{on:?}");
        for k in 500..510u64 {
            let now = t + Duration::from_millis(k);
            f.play(now, Some(k * 48), (24_000, Some(120_000)), rate, |_, b| on.extend((b[0] == 0x90).then_some(k)));
        }
        assert_eq!(on, [501]);
    }

    #[test]
    fn a_coloured_note_goes_out_on_its_channel_with_its_own_pan_pitch_and_modulation() {
        use super::super::Note;
        use super::super::render::{Decoded, What, clips, to_studio};
        let mut p = Project { bpm: 120.0, ..Project::default() };
        p.set_sound(4, Sound::Midi(MidiOut { port: "Synth".into(), channel: 2, ..MidiOut::default() }));
        let n = |at, colour| Note { colour, ..Note::new(at, 24, 60, 127) };
        p.patterns[0].notes[4] =
            vec![Note { pan: -64, fine: 100, modulation: 127, ..n(0, 0) }, n(24, 0), Note { mod_y: 127, ..n(48, 5) }];
        let b = to_studio(&p, &clips(&p, What::Pattern(0)), 0, &mut Decoded::default());
        let sent: Vec<[u8; 3]> = score(&p, &b, 0, 48_000.0).lines.iter().map(|l| l.bytes).collect();
        let vel = sent.iter().find(|b| b[0] == 0x92).expect("a note")[2];
        let first = [[0xb2, 10, 0], [0xe2, 0, 96], [0xb2, 74, 127], [0x92, 60, vel]];
        assert_eq!(sent[..4], first);
        assert_eq!(sent[5..9], [[0xb2, 10, 64], [0xe2, 0, 64], [0xb2, 74, 0], [0x92, 60, vel]], "the next is plain");
        assert_eq!(sent[10..12], [[0xb4, 71, 127], [0x94, 60, vel]], "the fifth colour is the fifth channel");
        assert_eq!(sent[12][0], 0x84, "and is let go there");
    }

    #[test]
    fn notes_go_out_when_due_and_are_all_let_go_of() {
        let line = |at, bytes| Line { at, port: 0, bytes };
        let lines = vec![
            line(0, [0x90, 60, 100]),
            line(100, [0x90, 60, 90]),
            line(100, [0x80, 60, 64]),
            line(200, [0x80, 60, 64]),
            line(300, [0x91, 64, 90]),
        ];
        let s = Score { ports: vec!["A".into()], lines, rate: 1000.0, ..Score::default() };
        let (mut h, mut got) = (Hand::default(), Vec::new());
        h.play(&s, 150, |_, b| got.push(b));
        assert_eq!(got, [[0x90, 60, 100], [0x90, 60, 90]], "the note struck again is not cut by the first's end");
        h.play(&s, 350, |_, b| got.push(b));
        assert_eq!(got[2..], [[0x80, 60, 64], [0x91, 64, 90]]);
        got.clear();
        h.seek(&s, 100, |_, b| got.push(b));
        assert_eq!((got.as_slice(), h.next), (&[[0x81, 64, 64]][..], 1));
    }
}
