//! What is played on keyboards and pads: the pedal, wheels and pressure of an ordinary keyboard and the per-note
//! moves of an MPE one, which channel each key sounds on, and the notes a take leaves with the length they were
//! held.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::devices::Seat;
use super::strike::{Reaches, Strike, Turns};
use super::{Channel, Note, Project, Sound};

/// The first key of a pad unit's sixteen pads, and MIDI's drum channel they send on, from 0.
pub const PAD_KEY: u8 = 36;
const PAD_CHANNEL: u8 = 9;
/// Pads that can play a channel of the rack each.
pub const PADS: usize = 16;
/// How far the wheel bends an ordinary keyboard's notes and an MPE instrument's, in semitones, unless it says.
const WHEEL: f32 = 2.0;
const MPE_WHEEL: f32 = 48.0;

/// What a message does to the sound it plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Play {
    On { key: u8, vel: u8 },
    Off { key: u8 },
    Move { key: u8, bend: f32, pressure: f32, slide: f32 },
}

/// One MIDI channel of one instrument: the keys down, those only the pedal holds, and where its wheels are.
#[derive(Clone, Copy, Debug, Default)]
struct Hand {
    down: u128,
    kept: u128,
    pedal: bool,
    bend: f32,
    pressure: f32,
    slide: f32,
    /// The bend range it asked for.
    range: Option<f32>,
    rpn: (u8, u8),
}

/// Follows an instrument's hands and feet.
#[derive(Clone, Debug, Default)]
pub struct Hands {
    ch: [Hand; 16],
    /// Each note on a channel of its own, as an MPE instrument plays.
    mpe: bool,
    /// It said itself that it is one.
    told: bool,
    /// Its channels are players apart, whatever they send at once.
    apart: bool,
}

fn bits(mut set: u128) -> impl Iterator<Item = u8> {
    std::iter::from_fn(move || {
        (set != 0).then(|| {
            let k = set.trailing_zeros() as u8;
            set &= set - 1;
            k
        })
    })
}

impl Hands {
    pub fn apart(&self) -> bool {
        self.apart
    }

    /// Reads its channels as players apart from now on, or as one instrument's: no key or pedal of before counts, but
    /// how far its wheels bend and where they are, which it says only once, do.
    pub fn read_apart(&mut self, apart: bool) {
        for h in &mut self.ch {
            (h.down, h.kept, h.pedal) = (0, 0, false);
        }
        (self.apart, self.mpe) = (apart, self.told && !apart);
    }

    /// The channels a message on `c` speaks for: all of them for an MPE instrument's first and last.
    fn spoken(&self, c: usize) -> std::ops::Range<usize> {
        if self.mpe && (c == 0 || c == 15) { 0..16 } else { c..c + 1 }
    }

    fn moves(&self, c: usize, out: &mut impl FnMut(Play)) {
        let lead = self.ch[if c > 7 { 15 } else { 0 }];
        for i in self.spoken(c) {
            let h = &self.ch[i];
            let wheel = |h: &Hand, member: bool| h.bend * h.range.unwrap_or(if member { MPE_WHEEL } else { WHEEL });
            let member = self.mpe && i != 0 && i != 15;
            let bend = wheel(h, member) + if member { wheel(&lead, false) } else { 0.0 };
            for key in bits(h.down | h.kept) {
                out(Play::Move { key, bend, pressure: h.pressure, slide: h.slide });
            }
        }
    }

    fn lift(&mut self, c: usize, out: &mut impl FnMut(Play)) {
        for i in self.spoken(c) {
            let kept = std::mem::take(&mut self.ch[i].kept);
            bits(kept).for_each(|key| out(Play::Off { key }));
        }
    }

    /// What one channel message does to the notes, told to `out`.
    pub fn message(&mut self, [status, a, b]: [u8; 3], mut out: impl FnMut(Play)) {
        let (c, a, b) = (usize::from(status & 0xf), a & 0x7f, b & 0x7f);
        let (bit, unit) = (1u128 << a, f32::from(b) / 127.0);
        match status & 0xf0 {
            0x90 if b > 0 => {
                let others = (1..15).any(|i| i != c && self.ch[i].down != 0);
                self.mpe |= !self.apart && (1..15).contains(&c) && self.ch[c].down == 0 && others;
                let h = &mut self.ch[c];
                if h.kept & bit != 0 {
                    out(Play::Off { key: a });
                }
                h.kept &= !bit;
                h.down |= bit;
                out(Play::On { key: a, vel: b });
                if h.bend != 0.0 || h.slide != 0.0 {
                    self.moves(c, &mut out);
                }
            }
            0x80 | 0x90 => {
                let pedal = self.ch[c].pedal || self.mpe && (self.ch[0].pedal || self.ch[15].pedal);
                let h = &mut self.ch[c];
                if h.down & bit == 0 {
                    return;
                }
                h.down &= !bit;
                if pedal { h.kept |= bit } else { out(Play::Off { key: a }) }
            }
            0xa0 => {
                let h = self.ch[c];
                if (h.down | h.kept) & bit != 0 {
                    let bend = h.bend * h.range.unwrap_or(WHEEL);
                    out(Play::Move { key: a, bend, pressure: unit, slide: h.slide });
                }
            }
            0xd0 => {
                self.ch[c].pressure = f32::from(a) / 127.0;
                self.moves(c, &mut out);
            }
            0xe0 => {
                self.ch[c].bend = (f32::from(u16::from(b) << 7 | u16::from(a)) - 8192.0) / 8192.0;
                self.moves(c, &mut out);
            }
            0xb0 => match a {
                1 | 74 => {
                    self.ch[c].slide = unit;
                    self.moves(c, &mut out);
                }
                64 => {
                    self.ch[c].pedal = b >= 64;
                    if b < 64 {
                        self.lift(c, &mut out);
                    }
                }
                101 => self.ch[c].rpn.0 = b,
                100 => self.ch[c].rpn.1 = b,
                6 => match self.ch[c].rpn {
                    (0, 0) => self.ch[c].range = Some(f32::from(b)),
                    // The MPE zones set: how many channels its notes take.
                    (0, 6) if c == 0 || c == 15 => (self.told, self.mpe) = (b > 0, b > 0 && !self.apart),
                    _ => {}
                },
                120 | 123 => {
                    for i in self.spoken(c) {
                        let h = &mut self.ch[i];
                        let all = std::mem::take(&mut h.down) | std::mem::take(&mut h.kept);
                        bits(all).for_each(|key| out(Play::Off { key }));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// How hard keys are taken to be struck.
pub const CURVES: [&str; 4] = ["As played", "Soft touch", "Firm touch", "Fixed"];

/// Velocity `v` on curve `n` of [`CURVES`]: soft hands lifted, heavy ones eased, or all alike.
pub fn curve(n: u8, v: u8) -> u8 {
    let bent = |by: f32| ((f32::from(v) / 127.0).powf(by) * 127.0).round().clamp(1.0, 127.0) as u8;
    match n {
        1 => bent(0.6),
        2 => bent(1.7),
        3 => 100,
        _ => v,
    }
}

/// Where a key sounds: a channel of the rack, its track in the engine, and the key it plays there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aim {
    pub channel: u16,
    pub track: u16,
    pub key: u8,
}

impl Aim {
    fn pack(a: Option<Aim>) -> u64 {
        a.map_or(u64::MAX, |a| u64::from(a.channel) << 32 | u64::from(a.track) << 8 | u64::from(a.key))
    }

    fn unpack(v: u64) -> Option<Aim> {
        (v != u64::MAX).then_some(Aim { channel: (v >> 32) as u16, track: (v >> 8) as u16, key: v as u8 })
    }
}

/// How keyboards play, set by the screen and read by the MIDI threads.
#[derive(Debug)]
pub struct Rules {
    open: AtomicU64,
    /// The channel each pad plays, while pads play the rack.
    pads: [AtomicU64; PADS],
    pub to_rack: AtomicBool,
    pub curve: AtomicU8,
    /// The channel whose keys are struck again and again while held, and how many of the engine's ticks apart.
    rolls: AtomicU64,
    /// Notes and controllers tied to something else, by device (empty for any), status and number.
    tied: Mutex<Vec<(String, [u8; 2])>>,
    /// A control waits to be learned: pads that play keys are only heard as pads.
    pub learning: AtomicBool,
    /// The devices that are not read or do not play as the rest.
    seats: Mutex<Arc<Vec<Seat>>>,
    /// What each channel's keys reach.
    reaches: Mutex<Vec<Reaches>>,
    turns: Turns,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            open: AtomicU64::new(u64::MAX),
            pads: std::array::from_fn(|_| AtomicU64::new(u64::MAX)),
            to_rack: AtomicBool::new(true),
            curve: AtomicU8::new(0),
            rolls: AtomicU64::new(0),
            tied: Mutex::default(),
            seats: Mutex::default(),
            learning: AtomicBool::new(false),
            reaches: Mutex::default(),
            turns: Turns::default(),
        }
    }
}

/// Whether a sound has many of its own on the keys, so pads play it alone.
fn many(c: &Channel) -> bool {
    match &c.sound {
        Sound::Drum(_) => false,
        Sound::Sample(_, e) => e.slicing != super::sound::Slicing::Whole,
        _ => super::midi::is_kit(c),
    }
}

impl Rules {
    /// Has `channel`'s keys struck every so many ticks while they are held; none of them at 0.
    pub fn roll(&self, channel: usize, every: u32) {
        let set = if every == 0 { 0 } else { (channel as u64) << 32 | u64::from(every) };
        self.rolls.store(set, Ordering::Relaxed);
    }

    /// The ticks between strikes of a key held on `channel`, when they are.
    pub fn rolled(&self, channel: u16) -> Option<i64> {
        let set = self.rolls.load(Ordering::Relaxed);
        (set != 0 && set >> 32 == u64::from(channel)).then_some((set & 0xffff_ffff) as i64)
    }

    /// Keys play channel `open` of `p`; pads the first channels in order, unless `open` is a kit of its own.
    pub fn aim(&self, p: &Project, open: usize, tracks: &[Option<u16>]) {
        let at = |c: usize, key: u8| {
            let track = tracks.get(c).copied().flatten()?;
            Some(Aim { channel: c as u16, track, key })
        };
        self.open.store(Aim::pack(at(open, 0)), Ordering::Relaxed);
        let alone = p.channels.get(open).is_some_and(many);
        for (n, pad) in self.pads.iter().enumerate() {
            let c = p.channels.get(n).filter(|_| !alone && self.to_rack.load(Ordering::Relaxed));
            let to = c.and_then(|c| at(n, c.step_key()));
            pad.store(Aim::pack(to), Ordering::Relaxed);
        }
    }

    /// Learns what the keys of each channel of `p` reach, once a graph is made of it.
    pub fn reach(&self, p: &Project, tracks: &[Option<u16>]) {
        let reaches: Vec<Reaches> = (0..p.channels.len()).map(|c| Reaches::of(p, c, tracks)).collect();
        if let Ok(mut r) = self.reaches.lock() {
            *r = reaches;
        }
    }

    /// The notes the engine plays for `a`'s key struck at `velocity`.
    pub fn strikes(&self, a: Aim, velocity: f32) -> Vec<Strike> {
        let turn = self.turns.next();
        let reaches = self.reaches.lock().ok();
        let at = reaches.as_ref().and_then(|r| r.get(usize::from(a.channel)));
        at.map(|r| r.strikes(a.key, velocity, turn)).unwrap_or_default()
    }

    /// The notes and controllers that are tied to something and so play nothing.
    pub fn quiet(&self, tied: Vec<(String, [u8; 2])>) {
        if let Ok(mut t) = self.tied.lock() {
            *t = tied;
        }
    }

    /// Whether the note or controller of a message of `device` is tied to something.
    pub fn is_quiet(&self, device: &str, [status, a, _]: [u8; 3]) -> bool {
        let status = if status & 0xf0 == 0x80 { status | 0x10 } else { status };
        self.tied.lock().is_ok_and(|t| t.iter().any(|(d, m)| *m == [status, a] && (d.is_empty() || d == device)))
    }

    /// Has each of these devices play as it is set up.
    pub fn seat(&self, seats: Vec<Seat>) {
        if let Ok(mut s) = self.seats.lock()
            && **s != seats
        {
            *s = Arc::new(seats);
        }
    }

    /// The devices set up; the one a port is on is found by [`Seat::is`].
    pub fn seats(&self) -> Arc<Vec<Seat>> {
        self.seats.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Where a note message's key sounds, for a device that is not set up.
    pub fn of(&self, status: u8, key: u8) -> Option<Aim> {
        let pad = usize::from(key.wrapping_sub(PAD_KEY));
        if status & 0xf == PAD_CHANNEL
            && pad < PADS
            && let Some(a) = Aim::unpack(self.pads[pad].load(Ordering::Relaxed))
        {
            return Some(a);
        }
        Aim::unpack(self.open.load(Ordering::Relaxed)).map(|a| Aim { key, ..a })
    }
}

/// A key pressed (velocity over 0) or let go, and the engine's tick then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub channel: u16,
    pub key: u8,
    pub vel: u8,
    pub tick: f64,
    /// Sounding along with the stroke before it, from the same key.
    pub along: bool,
}

/// The stretch of the engine's ticks the loop plays, to place strokes in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loop {
    /// Where the music starts, after a count-in, and how long it lasts before it comes round.
    pub lead: f64,
    pub span: f64,
    /// The engine's ticks to one of ours, and our tick the music starts at.
    pub tick: f64,
    pub from: u32,
}

/// Turns strokes into notes held as long as the keys were.
#[derive(Clone, Debug, Default)]
pub struct Take {
    open: Vec<Stroke>,
}

impl Take {
    /// The note a stroke finishes, on its channel; none for a key going down, or one played well before the
    /// music started.
    pub fn stroke(&mut self, s: Stroke, l: Loop) -> Option<(usize, Note)> {
        if s.vel > 0 {
            let again = self.release(s, l);
            self.open.push(s);
            return again;
        }
        self.release(s, l)
    }

    fn release(&mut self, s: Stroke, l: Loop) -> Option<(usize, Note)> {
        let k = self.open.iter().position(|o| (o.channel, o.key) == (s.channel, s.key))?;
        let on = self.open.remove(k);
        // A beat early at most is the first note leaned into; any earlier only warmed up.
        let early = l.lead - on.tick;
        if early > f64::from(super::PPQ) * l.tick / 2.0 {
            return None;
        }
        let start = (on.tick - l.lead).max(0.0).rem_euclid(l.span);
        let mut held = s.tick - on.tick;
        if held < 0.0 {
            held += l.span;
        }
        let len = ((held / l.tick).round() as u32).max(1);
        let note = Note::new((start / l.tick) as u32 + l.from, len, on.key, on.vel);
        Some((usize::from(on.channel), note))
    }

    /// Every key still down let go at `tick`: the music stopped.
    pub fn finish(&mut self, tick: f64, l: Loop) -> Vec<(usize, Note)> {
        let open = self.open.clone();
        open.into_iter().filter_map(|o| self.release(Stroke { vel: 0, tick, ..o }, l)).collect()
    }
}

/// `n` moved to the nearest line of `grid` ticks, back to the start when that is a loop of `span` ticks' end.
pub fn on_grid(n: Note, grid: u32, span: u32) -> Note {
    let grid = grid.max(1);
    Note { at: (n.at + grid / 2) / grid * grid % span.max(1), ..n }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_another_way_a_keyboard_keeps_how_far_its_wheel_bends() {
        let mut h = Hands::default();
        all(&mut h, &[[0xb0, 101, 0], [0xb0, 100, 0], [0xb0, 6, 12], [0xb0, 64, 127], [0x90, 60, 90], [0x80, 60, 0]]);
        h.read_apart(true);
        assert!(h.apart() && all(&mut h, &[[0xb0, 64, 0]]).is_empty(), "nothing is held any more");
        let got = all(&mut h, &[[0x90, 62, 90], [0xe0, 0, 0]]);
        assert_eq!(got.last(), Some(&Play::Move { key: 62, bend: -12.0, pressure: 0.0, slide: 0.0 }));
    }

    fn all(h: &mut Hands, m: &[[u8; 3]]) -> Vec<Play> {
        let mut out = Vec::new();
        m.iter().for_each(|&m| h.message(m, |p| out.push(p)));
        out
    }

    #[test]
    fn the_pedal_holds_keys_until_it_lifts_and_a_key_struck_again_starts_anew() {
        let mut h = Hands::default();
        let got = all(&mut h, &[[0x90, 60, 90], [0xb0, 64, 127], [0x80, 60, 0], [0x90, 64, 80], [0x90, 60, 70]]);
        assert_eq!(
            got,
            [
                Play::On { key: 60, vel: 90 },
                Play::On { key: 64, vel: 80 },
                Play::Off { key: 60 },
                Play::On { key: 60, vel: 70 }
            ]
        );
        assert!(all(&mut h, &[[0x80, 60, 0], [0x90, 64, 0]]).is_empty(), "both under the pedal");
        assert_eq!(all(&mut h, &[[0xb0, 64, 0]]), [Play::Off { key: 60 }, Play::Off { key: 64 }]);
    }

    #[test]
    fn the_wheel_bends_every_note_held_by_two_semitones() {
        let mut h = Hands::default();
        all(&mut h, &[[0x90, 60, 90], [0x90, 64, 90]]);
        let got = all(&mut h, &[[0xe0, 0, 0]]);
        let bent = |key| Play::Move { key, bend: -2.0, pressure: 0.0, slide: 0.0 };
        assert_eq!(got, [bent(60), bent(64)]);
        // The mod wheel and pressure move them too, and a range asked for is kept to.
        let got = all(&mut h, &[[0xb0, 101, 0], [0xb0, 100, 0], [0xb0, 6, 12], [0xb0, 1, 127]]);
        assert_eq!(got[0], Play::Move { key: 60, bend: -12.0, pressure: 0.0, slide: 1.0 });
        assert_eq!(all(&mut h, &[[0xb0, 123, 0]]).len(), 2, "all notes off");
    }

    #[test]
    fn an_mpe_instrument_bends_each_note_alone_and_far() {
        let mut h = Hands::default();
        all(&mut h, &[[0x91, 60, 90], [0x92, 64, 90]]);
        assert_eq!(all(&mut h, &[[0xe1, 0, 96]]), [Play::Move { key: 60, bend: 24.0, pressure: 0.0, slide: 0.0 }]);
        // The lead channel's wheel moves them all.
        let got = all(&mut h, &[[0xe0, 0, 96]]);
        assert_eq!(got[0], Play::Move { key: 60, bend: 25.0, pressure: 0.0, slide: 0.0 });
        assert_eq!(got.len(), 2);
    }

    #[test]
    fn pads_play_the_rack_and_a_kit_takes_them_all() {
        let mut p = Project::default();
        let tracks: Vec<Option<u16>> = (0..p.channels.len()).map(|c| Some(c as u16 + 7)).collect();
        let r = Rules::default();
        assert_eq!(r.of(0x90, 60), None, "nothing aimed at");
        r.aim(&p, 4, &tracks);
        assert_eq!(r.of(0x90, 60), Some(Aim { channel: 4, track: 11, key: 60 }));
        assert_eq!(r.of(0x99, 37), Some(Aim { channel: 1, track: 8, key: 38 }), "the second pad is the snare");
        assert_eq!(r.of(0x99, 50).map(|a| a.channel), Some(4), "past the rack, the open channel");
        let kit = djsugar_studio::instrument::presets::PRESETS.iter().position(|x| x.name == "Boom kit").unwrap();
        p.channels[4].sound = Sound::Preset(kit as u16);
        r.aim(&p, 4, &tracks);
        assert_eq!(r.of(0x99, 37), Some(Aim { channel: 4, track: 11, key: 37 }));
        p.channels[4].sound = Sound::Kit(super::super::pads::Kit::drums());
        r.aim(&p, 4, &tracks);
        assert_eq!(r.of(0x99, 38), Some(Aim { channel: 4, track: 11, key: 38 }), "pads play the pads that are open");
    }

    #[test]
    fn a_take_keeps_how_long_keys_were_held() {
        let l = Loop { lead: 960.0, span: 3840.0, tick: 10.0, from: 96 };
        let mut t = Take::default();
        let s = |key, vel, tick| Stroke { channel: 2, key, vel, tick, along: false };
        assert_eq!(t.stroke(s(60, 90, 1200.0), l), None);
        let (c, n) = t.stroke(s(60, 0, 1500.0), l).unwrap();
        assert_eq!((c, n.at, n.len, n.pitch, n.vel), (2, 96 + 24, 30, 60, 90));
        // Held over the loop's end, and one still down when it stops.
        t.stroke(s(61, 80, 4700.0), l);
        assert_eq!(t.stroke(s(61, 0, 1060.0), l).unwrap().1.len, 20);
        t.stroke(s(62, 80, 1000.0), l);
        assert_eq!(t.finish(1100.0, l)[0].1.len, 10);
        // Counting in, only what leans into the start is kept.
        t.stroke(s(63, 80, 100.0), l);
        assert_eq!(t.stroke(s(63, 0, 200.0), l), None);
        t.stroke(s(63, 80, 900.0), l);
        assert_eq!(t.stroke(s(63, 0, 1200.0), l).unwrap().1.at, 96);
        assert_eq!(on_grid(Note::new(380, 5, 60, 1), 24, 384).at, 0, "round to the loop's start");
    }

    #[test]
    fn velocity_curves_keep_their_ends() {
        for n in 0..3 {
            assert_eq!(curve(n, 127), 127);
            assert!(curve(n, 1) >= 1);
        }
        assert!(curve(1, 40) > 40 && curve(2, 90) < 90 && curve(3, 5) == 100);
    }
}
