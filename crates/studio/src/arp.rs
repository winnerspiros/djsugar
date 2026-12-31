//! Keys played live taken as an arpeggio and echoed, in the song's time, on the audio thread: what a pattern's notes
//! get as they are laid out, keys get here as they are struck.

use serde::{Deserialize, Serialize};

use crate::instrument::Instrument;
use crate::tempo::Tick;

/// The order an arpeggio takes a chord's notes in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arp {
    #[default]
    Off,
    Up,
    Down,
    /// Up and back, the ends once each.
    UpDown,
    DownUp,
    /// Up and back, the ends twice each.
    Bounce,
    /// The lowest, the highest, the second lowest and so on; and that backwards.
    Inward,
    Outward,
    /// The lowest between each of the others.
    Pedal,
    /// All of them at every step, an octave after another.
    Together,
    /// Shuffled, the same each time it plays.
    Random,
}

impl Arp {
    pub const ALL: [Arp; 11] = [
        Arp::Off,
        Arp::Up,
        Arp::Down,
        Arp::UpDown,
        Arp::DownUp,
        Arp::Bounce,
        Arp::Inward,
        Arp::Outward,
        Arp::Pedal,
        Arp::Together,
        Arp::Random,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Arp::Off => "Off",
            Arp::Up => "Up",
            Arp::Down => "Down",
            Arp::UpDown => "Up-down",
            Arp::DownUp => "Down-up",
            Arp::Bounce => "Bounce",
            Arp::Inward => "Outside in",
            Arp::Outward => "Inside out",
            Arp::Pedal => "Low between",
            Arp::Together => "Together",
            Arp::Random => "Random",
        }
    }

    /// The steps it takes to go round `n` notes.
    pub fn round(self, n: usize) -> usize {
        match self {
            Arp::UpDown | Arp::DownUp | Arp::Pedal => (2 * n).saturating_sub(2),
            Arp::Bounce => 2 * n,
            _ => n,
        }
        .max(1)
    }

    /// Which of `n` notes, lowest first, is played at step `k`. One at random, or all together, is picked as it plays.
    pub fn at(self, n: usize, k: usize) -> usize {
        let (n, k) = (n.max(1), k % self.round(n));
        let ends = |k: usize| if k.is_multiple_of(2) { k / 2 } else { n - 1 - k / 2 };
        match self {
            Arp::Down => n - 1 - k,
            Arp::UpDown if k >= n => 2 * n - 2 - k,
            Arp::DownUp => (n - 1).abs_diff(k),
            Arp::Bounce if k >= n => 2 * n - 1 - k,
            Arp::Inward => ends(k),
            Arp::Outward => ends(n - 1 - k),
            Arp::Pedal if k.is_multiple_of(2) => 0,
            Arp::Pedal => k / 2 + 1,
            _ => k,
        }
    }
}

/// What a track makes of the keys played on it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Riff {
    pub arp: Arp,
    /// From one of its notes to the next, how much of that each lasts, how often each is struck, the octaves it
    /// goes through, and whether one is held into the next.
    pub step: Tick,
    pub gate: f32,
    pub repeat: u8,
    pub octaves: u8,
    pub slide: bool,
    /// How many times each note comes again, how much later, how loud beside the last, and semitones over it.
    pub echoes: u8,
    pub echo_step: Tick,
    pub echo_fall: f32,
    pub echo_pitch: i8,
    /// Whether keys are pitches; else a note is moved by bending it.
    pub pitched: bool,
}

/// The most keys held at once, and notes to come.
const KEYS: usize = 16;
const DUE: usize = 1024;
/// How far a note that slides is held into the next, of a step.
const JOIN: f64 = 0.1;

/// A key held down.
#[derive(Clone, Copy, Debug)]
struct Held {
    key: u8,
    velocity: f32,
    /// The note it started, where it plays as it is.
    serial: u32,
    /// Let go before the arpeggio came to it: it is still owed its turn.
    leaving: bool,
}

/// A note to start or, at velocity 0, to end, in so many frames.
#[derive(Clone, Copy, Debug)]
struct Due {
    left: f64,
    key: u8,
    velocity: f32,
    /// The key played that it comes from, and how far it is bent from that.
    from: u8,
    by: f32,
    serial: u32,
}

/// A key as it sounds: the note that struck it last, 0 for none.
#[derive(Clone, Copy, Debug, Default)]
struct Sounding {
    serial: u32,
    from: u8,
    by: f32,
}

/// Plays a [`Riff`]. Made off the audio thread; on it nothing is allocated.
#[derive(Debug)]
pub struct Player {
    riff: Riff,
    /// The keys held, lowest first.
    held: Vec<Held>,
    due: Vec<Due>,
    sounding: [Sounding; 128],
    /// How far each played key is bent by hand.
    bend: [f32; 128],
    serial: u32,
    /// The arpeggio's step, and the frames until it.
    k: usize,
    next: f64,
    luck: u32,
}

impl Player {
    pub fn new(riff: Riff) -> Self {
        Self {
            riff,
            held: Vec::with_capacity(KEYS),
            due: Vec::with_capacity(DUE),
            sounding: [Sounding::default(); 128],
            bend: [0.0; 128],
            serial: 0,
            k: 0,
            next: 0.0,
            luck: 1,
        }
    }

    /// Goes on from `old`, as the track was before an edit; notes it can no longer end are let go.
    pub fn adopt(&mut self, old: &mut Player, src: &mut dyn Instrument) {
        if (self.riff.arp == Arp::Off) != (old.riff.arp == Arp::Off) {
            old.hush(src);
            return;
        }
        let riff = self.riff;
        std::mem::swap(self, old);
        self.riff = riff;
    }

    /// Lets every note go that it started, and forgets the keys held.
    pub fn hush(&mut self, src: &mut dyn Instrument) {
        for (key, _) in (0..128u8).zip(&self.sounding).filter(|(_, s)| s.serial != 0) {
            src.note_off(key);
        }
        self.clear();
    }

    /// Forgets all it plays: the instrument was silenced.
    pub fn clear(&mut self) {
        self.held.clear();
        self.due.clear();
        self.sounding = [Sounding::default(); 128];
    }

    /// Whether it has anything to play.
    pub fn busy(&self) -> bool {
        !self.held.is_empty() || !self.due.is_empty()
    }

    fn serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    /// Keeps `d` for its time. Half the room is for ends alone, so that none is left out for what was started.
    fn put(&mut self, d: Due) {
        if self.due.len() < if d.velocity > 0.0 { DUE / 2 } else { DUE } {
            self.due.push(d);
        }
    }

    /// A key struck, or let go at velocity 0. `tick` is the frames in one of the song's.
    pub fn key(&mut self, src: &mut dyn Instrument, key: u8, velocity: f32, tick: f64) {
        let key = key & 127;
        let at = self.held.iter().position(|h| h.key == key);
        if velocity > 0.0 {
            if let Some(i) = at {
                self.held.remove(i);
            }
            self.bend[usize::from(key)] = 0.0;
            let serial = self.serial();
            if self.held.len() < KEYS {
                if self.held.is_empty() {
                    (self.k, self.next) = (0, 0.0);
                }
                let i = self.held.partition_point(|h| h.key < key);
                self.held.insert(i, Held { key, velocity, serial, leaving: false });
            }
            if self.riff.arp == Arp::Off {
                let d = Due { left: 0.0, key, velocity, from: key, by: 0.0, serial };
                self.play(src, d);
                self.echo(d, None, tick);
            }
        } else if self.riff.arp != Arp::Off {
            match at {
                Some(i) if self.k == 0 => self.held[i].leaving = true,
                Some(i) => {
                    self.held.remove(i);
                }
                None => src.note_off(key),
            }
        } else if let Some(i) = at {
            let h = self.held.remove(i);
            let d = Due { left: 0.0, key, velocity: 0.0, from: key, by: 0.0, serial: h.serial };
            self.play(src, d);
            self.echo(Due { velocity: h.velocity, ..d }, Some(0.0), tick);
        } else {
            src.note_off(key);
        }
    }

    /// The echoes of `d`: their starts, or with the frames after it that they end, their ends.
    fn echo(&mut self, d: Due, end: Option<f64>, tick: f64) {
        let mut velocity = d.velocity;
        for n in 1..=self.riff.echoes {
            velocity *= self.riff.echo_fall;
            if velocity <= 0.01 {
                break;
            }
            let climb = i32::from(self.riff.echo_pitch) * i32::from(n);
            let Some((key, by)) = self.moved(d.key, d.by, climb) else { break };
            let left = d.left + self.riff.echo_step.max(1) as f64 * tick * f64::from(n);
            // Told from the note itself, and alike when it starts and when it ends.
            let serial = d.serial ^ u32::from(n) << 24;
            match end {
                None => self.put(Due { left, key, velocity, by, serial, ..d }),
                Some(after) => self.put(Due { left: left + after, key, velocity: 0.0, by, serial, ..d }),
            }
        }
    }

    /// `key` moved by semitones, and its bend; none past the keys there are.
    fn moved(&self, key: u8, by: f32, semitones: i32) -> Option<(u8, f32)> {
        match self.riff.pitched {
            true => (0..128).contains(&(i32::from(key) + semitones)).then(|| ((i32::from(key) + semitones) as u8, by)),
            false => Some((key, by + semitones as f32)),
        }
    }

    /// A key played bent, pressed or slid: what sounds from it goes along.
    pub fn expression(&mut self, src: &mut dyn Instrument, key: u8, bend: f32, pressure: f32, slide: f32) {
        self.bend[usize::from(key & 127)] = bend;
        for (k, s) in (0..128u8).zip(&self.sounding).filter(|(_, s)| s.serial != 0 && s.from == key & 127) {
            src.expression(k, bend + s.by, pressure, slide);
        }
    }

    fn play(&mut self, src: &mut dyn Instrument, d: Due) {
        let now = &mut self.sounding[usize::from(d.key & 127)];
        if d.velocity > 0.0 {
            // A key struck again is let go first; the older note's own end then finds it gone.
            if now.serial != 0 {
                src.note_off(d.key);
            }
            *now = Sounding { serial: d.serial, from: d.from, by: d.by };
            src.note_on(d.key, d.velocity);
            let bend = self.bend[usize::from(d.from & 127)] + d.by;
            if bend != 0.0 {
                src.expression(d.key, bend, 0.0, 0.0);
            }
        } else if now.serial == d.serial {
            now.serial = 0;
            src.note_off(d.key);
        }
    }

    /// One of the held keys' notes through the octaves, lowest first: the key held and the semitones over it.
    fn note(&self, n: usize) -> Option<(Held, i32)> {
        self.notes().nth(n)
    }

    fn notes(&self) -> impl Iterator<Item = (Held, i32)> + '_ {
        let all = (0..i32::from(self.riff.octaves.max(1))).flat_map(|o| self.held.iter().map(move |h| (*h, o * 12)));
        all.filter(|(h, by)| !self.riff.pitched || i32::from(h.key) + by < 128)
    }

    /// The arpeggio's next note `left` frames from now, or all of them.
    fn step(&mut self, left: f64, tick: f64) {
        let n = self.notes().count();
        let k = self.k / usize::from(self.riff.repeat.max(1));
        let step = self.riff.step.max(1) as f64 * tick;
        let gate = f64::from(self.riff.gate.max(0.01));
        let long = step * if self.riff.slide { gate.max(1.0 + JOIN) } else { gate };
        let one = match self.riff.arp {
            Arp::Together => None,
            Arp::Random => {
                self.luck = self.luck.wrapping_mul(0x9E37_79B1).wrapping_add(0x6D2B_79F5);
                Some((self.luck >> 8) as usize % n.max(1))
            }
            arp => Some(arp.at(n, k)),
        };
        let octave = 12 * (k % usize::from(self.riff.octaves.max(1))) as i32;
        for i in 0..if one.is_some() { 1 } else { self.held.len() } {
            let from = match one {
                Some(n) => self.note(n),
                None => self.held.get(i).map(|h| (*h, octave)),
            };
            let Some((h, over)) = from else { continue };
            let Some((key, by)) = self.moved(h.key, 0.0, over) else { continue };
            let d = Due { left, key, velocity: h.velocity, from: h.key, by, serial: self.serial() };
            self.put(d);
            self.put(Due { left: left + long, velocity: 0.0, ..d });
            self.echo(d, None, tick);
            self.echo(d, Some(long), tick);
        }
        self.k += 1;
        self.held.retain(|h| !h.leaving);
    }

    /// Plays what falls in the next `frames`, `tick` frames being a tick of the song.
    pub fn run(&mut self, src: &mut dyn Instrument, frames: usize, tick: f64) {
        let frames = frames as f64;
        if self.riff.arp != Arp::Off {
            while !self.held.is_empty() && self.next < frames {
                self.step(self.next, tick);
                self.next += self.riff.step.max(1) as f64 * tick;
            }
            self.next -= frames;
        }
        // In order, the ends before the starts.
        loop {
            let soon = self.due.iter().enumerate().filter(|(_, d)| d.left < frames);
            let first = soon
                .min_by(|(_, a), (_, b)| a.left.total_cmp(&b.left).then((a.velocity > 0.0).cmp(&(b.velocity > 0.0))));
            let Some(i) = first.map(|(i, _)| i) else { break };
            let d = self.due.swap_remove(i);
            self.play(src, d);
        }
        self.due.iter_mut().for_each(|d| d.left -= frames);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    /// Writes down what it is told to play, at the frame it is.
    #[derive(Debug, Default)]
    struct Sheet {
        now: usize,
        notes: Vec<(usize, u8, bool)>,
        bends: Vec<(u8, f32)>,
    }

    impl Instrument for Sheet {
        fn note_on(&mut self, key: u8, _: f32) {
            self.notes.push((self.now, key, true));
        }
        fn note_off(&mut self, key: u8) {
            self.notes.push((self.now, key, false));
        }
        fn all_off(&mut self) {}
        fn expression(&mut self, key: u8, bend: f32, _: f32, _: f32) {
            self.bends.push((key, bend));
        }
        fn idle(&self) -> bool {
            true
        }
        fn set(&mut self, _: usize, _: f32) {}
        fn render(&mut self, _: &mut [f32], _: &mut [f32]) {}
    }

    const RIFF: Riff = Riff {
        arp: Arp::Up,
        step: 10,
        gate: 0.5,
        repeat: 1,
        octaves: 1,
        slide: false,
        echoes: 0,
        echo_step: 5,
        echo_fall: 0.5,
        echo_pitch: 0,
        pitched: true,
    };

    fn sheet() -> Sheet {
        Sheet { notes: Vec::with_capacity(4096), bends: Vec::with_capacity(4096), ..Sheet::default() }
    }

    /// `blocks` of 10 frames, a tick each.
    fn run(p: &mut Player, s: &mut Sheet, blocks: usize) {
        for _ in 0..blocks {
            assert_no_alloc(|| p.run(s, 10, 10.0));
            s.now += 1;
        }
    }

    fn struck(s: &Sheet) -> Vec<(usize, u8)> {
        s.notes.iter().filter(|n| n.2).map(|n| (n.0, n.1)).collect()
    }

    #[test]
    fn every_order_goes_round_its_notes_and_leaves_none_out() {
        let round = |a: Arp| (0..a.round(4)).map(|k| a.at(4, k)).collect::<Vec<_>>();
        assert_eq!(round(Arp::UpDown), [0, 1, 2, 3, 2, 1]);
        assert_eq!(round(Arp::DownUp), [3, 2, 1, 0, 1, 2]);
        assert_eq!(round(Arp::Bounce), [0, 1, 2, 3, 3, 2, 1, 0]);
        assert_eq!((round(Arp::Inward), round(Arp::Outward)), (vec![0, 3, 1, 2], vec![2, 1, 3, 0]));
        assert_eq!(round(Arp::Pedal), [0, 1, 0, 2, 0, 3]);
        for a in Arp::ALL {
            for n in 1..9 {
                let mut all: Vec<usize> = (0..a.round(n)).map(|k| a.at(n, k)).collect();
                assert_eq!(a.at(n, a.round(n)), all[0], "{a:?} of {n} comes round");
                all.sort_unstable();
                all.dedup();
                assert_eq!(all, (0..n).collect::<Vec<_>>(), "{a:?} of {n}");
            }
        }
    }

    #[test]
    fn held_keys_are_played_in_turn_until_they_are_let_go() {
        let (mut p, mut s) = (Player::new(Riff { octaves: 2, ..RIFF }), sheet());
        for key in [64, 60] {
            p.key(&mut s, key, 0.8, 10.0);
        }
        run(&mut p, &mut s, 45);
        assert_eq!(struck(&s), [(0, 60), (10, 64), (20, 72), (30, 76), (40, 60)]);
        assert_eq!(s.notes[1], (5, 60, false), "half a step long");
        p.key(&mut s, 64, 0.0, 10.0);
        p.key(&mut s, 60, 0.0, 10.0);
        run(&mut p, &mut s, 30);
        assert_eq!(struck(&s).len(), 5, "nothing more");
        assert!(!p.busy());
        assert_eq!(s.notes.iter().filter(|n| !n.2).count(), 5, "each let go");
        // One tapped shorter than a block still sounds once.
        p.key(&mut s, 50, 0.8, 10.0);
        p.key(&mut s, 50, 0.0, 10.0);
        run(&mut p, &mut s, 30);
        assert_eq!(struck(&s)[5..], [(75, 50)]);
        assert!(!p.busy());
    }

    #[test]
    fn echoes_follow_a_key_fall_and_climb_and_end_as_it_did() {
        let riff = Riff { arp: Arp::Off, echoes: 2, echo_step: 20, echo_pitch: 12, ..RIFF };
        let (mut p, mut s) = (Player::new(riff), sheet());
        p.key(&mut s, 60, 0.8, 10.0);
        assert_eq!(struck(&s), [(0, 60)], "heard at once");
        run(&mut p, &mut s, 5);
        p.key(&mut s, 60, 0.0, 10.0);
        run(&mut p, &mut s, 60);
        let all = [(0, 60, true), (5, 60, false), (20, 72, true), (25, 72, false), (40, 84, true), (45, 84, false)];
        assert_eq!(s.notes, all);
        assert!(!p.busy());
        // On one key, a later echo takes it over and an earlier end leaves it be.
        let (mut p, mut s) = (Player::new(Riff { echo_pitch: 0, ..riff }), sheet());
        p.key(&mut s, 60, 0.8, 10.0);
        run(&mut p, &mut s, 30);
        p.key(&mut s, 60, 0.0, 10.0);
        run(&mut p, &mut s, 80);
        let ends: Vec<usize> = s.notes.iter().filter(|n| !n.2).map(|n| n.0).collect();
        assert_eq!((struck(&s).len(), ends), (3, vec![20, 40, 70]));
    }

    #[test]
    fn a_bent_key_bends_what_comes_of_it_and_drums_move_by_bending() {
        let (mut p, mut s) = (Player::new(Riff { octaves: 2, pitched: false, ..RIFF }), sheet());
        p.key(&mut s, 38, 0.8, 10.0);
        p.expression(&mut s, 38, 0.25, 0.0, 0.0);
        run(&mut p, &mut s, 12);
        assert_eq!(s.bends, [(38, 0.25), (38, 12.25)]);
        p.expression(&mut s, 38, 1.0, 0.5, 0.0);
        assert_eq!(s.bends[2], (38, 13.0), "the one that sounds goes along");
        // Taken off by an edit, the arpeggio lets go of what it struck.
        let mut plain = Player::new(Riff { arp: Arp::Off, echoes: 1, ..RIFF });
        plain.adopt(&mut p, &mut s);
        assert_eq!(s.notes.last(), Some(&(12, 38, false)));
        assert!(!plain.busy());
    }

    #[test]
    fn a_full_hand_of_echoes_never_grows_what_it_keeps() {
        let riff = Riff { arp: Arp::Together, step: 1, octaves: 4, echoes: 8, echo_step: 100, echo_fall: 1.0, ..RIFF };
        let (mut p, mut s) = (Player::new(riff), sheet());
        for key in 40..70 {
            assert_no_alloc(|| p.key(&mut s, key, 1.0, 10.0));
        }
        run(&mut p, &mut s, 40);
        for key in 40..70 {
            p.key(&mut s, key, 0.0, 10.0);
        }
        s.notes = Vec::with_capacity(1 << 16);
        run(&mut p, &mut s, 1000);
        assert!(!p.busy());
    }
}
