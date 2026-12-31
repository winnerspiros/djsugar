//! Channels that play hardware synths: their notes go out of a MIDI port in time with the song, on a thread of
//! their own that follows the engine's place between its buffers.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use djsugar_controllers::port::Port;
use djsugar_studio::{Telemetry, sequence};

use super::render::Built;
use super::{MidiOut, Project, Sound, midi};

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
    /// Sent as it is loaded: each synth's bank and program.
    pub set: Vec<(u16, [u8; 3])>,
    pub lines: Vec<Line>,
    pub rate: f64,
    /// Where the music starts and comes round to.
    pub from: u64,
}

/// Bank and program changes that set a synth up.
fn set_up(port: u16, m: &MidiOut) -> Vec<(u16, [u8; 3])> {
    let ch = m.channel & 0xf;
    let bank =
        m.bank.into_iter().flat_map(|b| [[0xb0 | ch, 0, (b >> 7) as u8 & 0x7f], [0xb0 | ch, 32, b as u8 & 0x7f]]);
    bank.chain(m.program.map(|n| [0xc0 | ch, n & 0x7f, 0])).map(|b| (port, b)).collect()
}

/// What the hardware channels of `p` play in the build `b`, which starts its loop at `from` ticks, at `rate`.
pub fn score(p: &Project, b: &Built, from: i64, rate: f32) -> Score {
    let mut tempo = b.project.tempo.clone();
    tempo.prepare(f64::from(rate));
    let mut s = Score { rate: f64::from(rate), from: tempo.sample_at(from as f64) as u64, ..Score::default() };
    for (ch, id) in p.channels.iter().zip(&b.tracks) {
        let (Sound::Midi(m), Some(t)) = (&ch.sound, id.and_then(|id| b.project.track(id))) else { continue };
        if m.port.is_empty() || t.strip.mute {
            continue;
        }
        let port = s.ports.iter().position(|x| *x == m.port).unwrap_or_else(|| {
            s.ports.push(m.port.clone());
            s.ports.len() - 1
        }) as u16;
        s.set.extend(set_up(port, m));
        let events = sequence::events(t, &b.project.patterns, &tempo);
        // A note's colour names its channel; the others are on the synth's own.
        let on = |e: &sequence::Event| e.channel.checked_sub(1).unwrap_or(m.channel) & 0xf;
        let mut given = [[false; 4]; 16];
        for e in &events {
            let own = [e.pan, e.modulation, e.mod_y, e.bend];
            given[usize::from(on(e))].iter_mut().zip(own).for_each(|(g, v)| *g |= v != 0.0);
        }
        // The wheel is set to reach as far as slides take it.
        for c in (0..16u8).filter(|&c| given[usize::from(c)][3]) {
            s.set.extend(midi::reach(c).map(|m| (port, m)));
        }
        for e in events {
            let c = on(&e);
            if e.velocity > 0.0 || e.moves {
                let sent = own(&e, c).into_iter().zip(given[usize::from(c)]).filter(|(_, given)| *given);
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
    s
}

/// A note's own pan, two modulations and bend as a synth on channel `c` is told them ahead of it: controller 10, the
/// controllers for brightness and resonance, and the wheel. Where any note of a channel has one, every note there
/// sends it, so none keeps the last one's, round a loop neither.
fn own(e: &sequence::Event, c: u8) -> [[u8; 3]; 4] {
    let seven = |v: f32| (v * 127.0).round().clamp(0.0, 127.0) as u8;
    let [lo, hi] = midi::wheel(e.bend);
    [
        [0xb0 | c, 10, (64.0 + e.pan * 64.0).round().clamp(0.0, 127.0) as u8],
        [0xb0 | c, 74, seven(e.modulation)],
        [0xb0 | c, 71, seven(e.mod_y)],
        [0xe0 | c, lo, hi],
    ]
}

enum Say {
    Score(Score),
    Now(Arc<str>, [u8; 3]),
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
    /// Goes to `frame`: every note let go of, the next line the first from there.
    fn seek(&mut self, s: &Score, frame: u64, mut out: impl FnMut(u16, [u8; 3])) {
        for ((port, ch, key), _) in self.down.drain() {
            out(port, [0x80 | ch, key, 64]);
        }
        self.next = s.lines.partition_point(|l| l.at < frame);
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

    pub fn load(&self, s: Score) {
        let _ = self.0.send(Say::Score(s));
    }

    /// Sends a message now: a key played live.
    pub fn now(&self, port: &Arc<str>, bytes: [u8; 3]) {
        let _ = self.0.send(Say::Now(port.clone(), bytes));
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

fn run(telemetry: &Telemetry, say: &Receiver<Say>) {
    let (mut ports, mut score, mut hand) = (Ports::default(), Score::default(), Hand::default());
    let mut ear = Ear::default();
    loop {
        let wait = if telemetry.playing() && !score.lines.is_empty() { TICK } else { IDLE };
        match say.recv_timeout(wait) {
            Ok(Say::Now(port, bytes)) => ports.send(&port, bytes),
            Ok(Say::Score(s)) => {
                // The same synths go on with the edited song from where it is; notes held are let go of.
                let was = std::mem::replace(&mut score, s);
                hand.seek(&was, 0, |p, b| ports.send(&was.ports[usize::from(p)], b));
                if was.set != score.set || was.ports != score.ports {
                    score.set.iter().for_each(|(p, b)| ports.send(&score.ports[usize::from(*p)], *b));
                }
                let from = ear.now.map_or(score.from, |p| p.frame as u64);
                hand.next = score.lines.partition_point(|l| l.at < from);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return hand.seek(&score, 0, |p, b| ports.send(&score.ports[usize::from(p)], b));
            }
        }
        if !telemetry.playing() || score.lines.is_empty() {
            if std::mem::take(&mut ear).now.is_some() {
                hand.seek(&score, 0, |p, b| ports.send(&score.ports[usize::from(p)], b));
            }
            continue;
        }
        let (read, now) = (telemetry.sample(), Instant::now());
        let late = djsugar_engine::output_delay() * score.rate;
        let mut out = |p: u16, b: [u8; 3]| ports.send(&score.ports[usize::from(p)], b);
        let to = match ear.hear(read, now, score.rate, late, score.from) {
            Go::On(to) => to,
            Go::Anew(from, to) => {
                hand.seek(&score, from, &mut out);
                to
            }
        };
        hand.play(&score, to, &mut out);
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
        let m = MidiOut { port: "Synth".into(), channel: 2, program: Some(5), bank: Some(130) };
        p.set_sound(4, Sound::Midi(m));
        p.patterns[0].notes[4] = vec![super::super::Note::new(96, 48, 40, 127)];
        let b = to_studio(&p, &clips(&p, What::Pattern(0)), 0, &mut Decoded::default());
        let s = score(&p, &b, 0, 48_000.0);
        assert_eq!((s.ports.as_slice(), s.from), (&["Synth".to_owned()][..], 0));
        assert_eq!(s.set, [(0, [0xb2, 0, 1]), (0, [0xb2, 32, 2]), (0, [0xc2, 5, 0])]);
        // The bass is a little under full on its fader.
        assert_eq!(s.lines[0], Line { at: 24_000, port: 0, bytes: [0x92, 40, 111] });
        assert_eq!((s.lines[1].at, s.lines[1].bytes[0], s.lines.len()), (36_000, 0x82, 2));
        // A slide turns the wheel up to its key, and the next note starts with it back.
        let slide = super::super::Note { carry: true, ..super::super::Note::new(108, 12, 52, 100) };
        p.patterns[0].notes[4].extend([slide, super::super::Note::new(192, 24, 40, 127)]);
        let b = to_studio(&p, &clips(&p, What::Pattern(0)), 0, &mut Decoded::default());
        let s = score(&p, &b, 0, 48_000.0);
        assert_eq!(s.set[3..], [(0, [0xb2, 101, 0]), (0, [0xb2, 100, 0]), (0, [0xb2, 6, 24])]);
        let wheel: Vec<_> = s.lines.iter().filter(|l| l.bytes[0] == 0xe2).map(|l| (l.at, l.bytes[2])).collect();
        assert_eq!((wheel[wheel.len() - 2], wheel[wheel.len() - 1]), ((30_000, 96), (48_000, 64)));
        assert_eq!(s.lines.iter().filter(|l| l.bytes[0] == 0x92).count(), 2, "the slide strikes no key");
        p.channels[4].mute = true;
        let b = to_studio(&p, &clips(&p, What::Pattern(0)), 0, &mut Decoded::default());
        assert!(score(&p, &b, 0, 48_000.0).lines.is_empty());
    }

    #[test]
    fn a_coloured_note_goes_out_on_its_channel_with_its_own_pan_pitch_and_modulation() {
        use super::super::Note;
        use super::super::render::{Decoded, What, clips, to_studio};
        let mut p = Project { bpm: 120.0, ..Project::default() };
        p.set_sound(4, Sound::Midi(MidiOut { port: "Synth".into(), channel: 2, program: None, bank: None }));
        let n = |at, colour| Note { colour, ..Note::new(at, 24, 60, 127) };
        p.patterns[0].notes[4] =
            vec![Note { pan: -64, fine: 100, modulation: 127, ..n(0, 0) }, n(24, 0), Note { mod_y: 127, ..n(48, 5) }];
        let b = to_studio(&p, &clips(&p, What::Pattern(0)), 0, &mut Decoded::default());
        let sent: Vec<[u8; 3]> = score(&p, &b, 0, 48_000.0).lines.iter().map(|l| l.bytes).collect();
        let vel = sent.iter().find(|b| b[0] == 0x92).expect("a note")[2];
        let [lo, hi] = midi::wheel(1.0);
        let first = [[0xb2, 10, 0], [0xb2, 74, 127], [0xe2, lo, hi], [0x92, 60, vel]];
        assert_eq!(sent[..4], first);
        assert_eq!(sent[5..9], [[0xb2, 10, 64], [0xb2, 74, 0], [0xe2, 0, 64], [0x92, 60, vel]], "the next is plain");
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
