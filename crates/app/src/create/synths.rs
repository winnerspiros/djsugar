//! Channels that play hardware synths: their notes go out of a MIDI port in time with the song, on a thread of
//! their own that follows the engine's place between its buffers.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use djsugar_controllers::port::Port;
use djsugar_studio::Telemetry;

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
    let mut place: Option<Place> = None;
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
                let from = place.map_or(score.from, |p| p.frame as u64);
                hand.next = score.lines.partition_point(|l| l.at < from);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return hand.seek(&score, 0, |p, b| ports.send(&score.ports[usize::from(p)], b));
            }
        }
        if !telemetry.playing() || score.lines.is_empty() {
            if place.take().is_some() {
                hand.seek(&score, 0, |p, b| ports.send(&score.ports[usize::from(p)], b));
            }
            continue;
        }
        let (read, now) = (telemetry.sample(), Instant::now());
        let jumped = match &mut place {
            Some(p) => p.go(read, now, score.rate),
            None => {
                place = Some(Place { frame: read as f64, at: now, read });
                true
            }
        };
        let frame = place.map_or(0, |p| p.frame.max(0.0) as u64);
        let mut out = |p: u16, b: [u8; 3]| ports.send(&score.ports[usize::from(p)], b);
        if jumped {
            // What was due between the start and the first look is played late rather than not.
            let back = (JUMP * score.rate) as u64;
            hand.seek(&score, frame.saturating_sub(back).max(score.from.min(frame)), &mut out);
        }
        hand.play(&score, frame, &mut out);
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
