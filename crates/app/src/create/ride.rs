//! What a MIDI file says between its notes: the pitch wheel, the modulation wheel and controllers. Wheels go to and
//! from the notes they sound on; the other controllers are automation of the channel's own knobs.

use djsugar_studio::param::{ParamId, Slot};

use super::knobs::{CHANNEL_KNOB, CHANNEL_PAN, CHANNEL_VOLUME};
use super::{Channel, Clip, Kind, Note, Project, STEP, song};

/// A wheel turned all the way bends this many semitones until a file says otherwise.
const RANGE: f32 = 2.0;
/// A bend held this many ticks is a pitch of its own, and one this far (in semitones) from the note before.
const HELD: u32 = 6;
const APART: f32 = 0.5;
/// How often automation is read to be written as controllers, in ticks.
const EVERY: u32 = 3;
/// How far, in places of a knob, a line drawn through controllers may be off them.
const OFF: f32 = 0.006;

pub const MODULATION: u8 = 1;
pub const VOLUME: u8 = 7;
pub const PAN: u8 = 10;
pub const EXPRESSION: u8 = 11;
/// The controllers General MIDI gives a sound's own knobs, by the names our instruments give them.
const SOUND: [(u8, &[&str]); 5] = [
    (71, &["Resonance", "Reso", "Res"]),
    (72, &["Release"]),
    (73, &["Attack"]),
    (74, &["Cutoff", "Tone", "Brightness"]),
    (75, &["Decay"]),
];

/// One MIDI channel's wheels and controllers while its track is read.
#[derive(Clone, Debug)]
pub struct Wheels {
    range: f32,
    /// The parameter data entry sets, as its two halves last came; 0 and 0 is the wheel's range.
    aimed: (u8, u8),
    turned: f32,
    /// The pitch in semitones and the modulation from each tick on.
    bends: Vec<(u32, f32)>,
    mods: Vec<(u32, u8)>,
    level: (u8, u8),
    /// Each controller's values, volume and expression as one.
    rides: Vec<Ride>,
}

/// A controller's values by tick, 0 to 127.
#[derive(Clone, Debug, PartialEq)]
pub struct Ride {
    pub cc: u8,
    pub at: Vec<(u32, f32)>,
}

impl Default for Wheels {
    fn default() -> Self {
        Wheels {
            range: RANGE,
            aimed: (127, 127),
            turned: 0.0,
            bends: Vec::new(),
            mods: Vec::new(),
            level: (127, 127),
            rides: Vec::new(),
        }
    }
}

fn set<T>(all: &mut Vec<(u32, T)>, at: u32, v: T) {
    match all.last_mut() {
        Some(l) if l.0 == at => l.1 = v,
        _ => all.push((at, v)),
    }
}

/// What `all` holds at `at`; none before its first.
fn now<T: Copy>(all: &[(u32, T)], at: u32) -> Option<T> {
    all.partition_point(|e| e.0 <= at).checked_sub(1).map(|i| all[i].1)
}

impl Wheels {
    pub fn wheel(&mut self, at: u32, low: u8, high: u8) {
        self.turned = ((i32::from(high) << 7 | i32::from(low)) - 8192) as f32 / 8192.0;
        set(&mut self.bends, at, self.turned * self.range);
    }

    pub fn control(&mut self, at: u32, cc: u8, v: u8) {
        match cc {
            MODULATION => set(&mut self.mods, at, v),
            101 => self.aimed.0 = v,
            100 => self.aimed.1 = v,
            // Another maker's own parameter is aimed at: data entry is no longer the wheel's.
            98 | 99 => self.aimed = (127, 127),
            6 if self.aimed == (0, 0) => {
                self.range = f32::from(v.max(1));
                if !self.bends.is_empty() {
                    set(&mut self.bends, at, self.turned * self.range);
                }
            }
            // The wheels go home and expression up; volume and pan stay, as the standard asks.
            121 => {
                self.aimed = (127, 127);
                if self.level.1 != 127 {
                    self.control(at, EXPRESSION, 127);
                }
                self.turned = 0.0;
                set(&mut self.bends, at, 0.0);
                set(&mut self.mods, at, 0);
            }
            VOLUME | EXPRESSION => {
                *(if cc == VOLUME { &mut self.level.0 } else { &mut self.level.1 }) = v;
                let both = f32::from(self.level.0) * f32::from(self.level.1) / 127.0;
                self.ride(VOLUME, at, both);
            }
            _ if cc == PAN || SOUND.iter().any(|s| s.0 == cc) => self.ride(cc, at, f32::from(v)),
            _ => {}
        }
    }

    fn ride(&mut self, cc: u8, at: u32, v: f32) {
        let i = self.rides.iter().position(|r| r.cc == cc).unwrap_or_else(|| {
            self.rides.push(Ride { cc, at: Vec::new() });
            self.rides.len() - 1
        });
        set(&mut self.rides[i].at, at, v);
    }

    /// The controllers that move after the first note, at `from`; one only set before it is where its knob stands.
    pub fn rides(&mut self, from: u32) -> Vec<Ride> {
        let mut all = std::mem::take(&mut self.rides);
        all.retain(|r| {
            let first = now(&r.at, from);
            r.at.iter().any(|e| e.0 > from && Some(e.1) != first)
        });
        all
    }

    /// `notes` with the wheels as they were while each sounded: the pitch it starts at, the most modulation it has,
    /// and a note slid to for every other pitch it is bent to and held at.
    pub fn onto(&self, notes: Vec<Note>) -> Vec<Note> {
        if self.bends.is_empty() && self.mods.is_empty() {
            return notes;
        }
        let mut out = Vec::with_capacity(notes.len());
        // Sliding is for one note at a time: a channel that slides plays no chords, so chords only take the bend they
        // start with.
        let mut last = 0;
        let chords = notes.iter().any(|n| {
            let over = last > n.at + HELD;
            last = last.max(n.at + n.len);
            over
        });
        for n in notes {
            let end = n.at + n.len;
            let inside = |at: u32| at > n.at && at < end;
            let mods = self.mods.iter().skip(self.mods.partition_point(|m| m.0 <= n.at)).take_while(|m| m.0 < end);
            let modulation = mods.map(|m| m.1).chain(now(&self.mods, n.at)).max().unwrap_or(0);
            let mut pitch = now(&self.bends, n.at).unwrap_or(0.0);
            let mut parts = vec![(n.at, pitch)];
            let first = self.bends.partition_point(|b| b.0 <= n.at);
            for (i, b) in self.bends.iter().enumerate().skip(first).take_while(|(_, b)| inside(b.0)) {
                let holds = self.bends.get(i + 1).map_or(end, |x| x.0).min(end) - b.0;
                if !chords && holds >= HELD && (b.1 - pitch).abs() >= APART {
                    pitch = b.1;
                    parts.push((b.0, pitch));
                }
            }
            for (k, &(at, bend)) in parts.iter().enumerate() {
                let to = parts.get(k + 1).map_or(end, |p| p.0);
                let whole = bend.round();
                let pitch = (f32::from(n.pitch) + whole).clamp(0.0, 127.0) as u8;
                let fine = ((bend - whole) * 100.0).round() as i8;
                out.push(Note { at, len: to - at, pitch, fine, modulation, slide: n.slide || k > 0, ..n });
            }
        }
        out
    }
}

/// The pitch wheel's range that reaches `most` semitones, and its two bytes for `bend` in it.
pub fn range(most: f32) -> u8 {
    most.abs().ceil().clamp(RANGE, 24.0) as u8
}

pub fn wheel(bend: f32, range: u8) -> [u8; 2] {
    let v = ((bend / f32::from(range.max(1)) * 8192.0).round() as i32 + 8192).clamp(0, 16_383);
    [(v & 0x7f) as u8, (v >> 7) as u8]
}

/// The knob of channel `c` that controller `cc` turns; none when its sound has none like it.
fn knob(ch: &Channel, c: usize, cc: u8) -> Option<ParamId> {
    let index = match cc {
        VOLUME => CHANNEL_VOLUME,
        PAN => CHANNEL_PAN,
        _ => {
            let names = SOUND.iter().find(|s| s.0 == cc)?.1;
            let spec = ch.spec()?;
            let descs = spec.descs();
            let of = |n: &&str| descs.iter().position(|d| d.name.eq_ignore_ascii_case(n));
            CHANNEL_KNOB.checked_add(u8::try_from(names.iter().find_map(of)?).ok()?)?
        }
    };
    Some(ParamId::new(u16::try_from(c).ok()?, Slot::Source, index))
}

/// The place of `id` (0 to 1) for a controller's value, and back.
fn place(p: &Project, id: ParamId, cc: u8, v: f32) -> f32 {
    let u = (v / 127.0).clamp(0.0, 1.0);
    match (cc, p.knob(id)) {
        (VOLUME, Some(k)) => k.place(u * u),
        (PAN, Some(k)) => k.place(((v - 64.0) / 63.0).max(-1.0)),
        _ => u,
    }
}

fn control(p: &Project, id: ParamId, cc: u8, place: f32) -> u8 {
    let v = match (cc, p.knob(id)) {
        (VOLUME, Some(k)) => k.value(place).clamp(0.0, 1.0).sqrt() * 127.0,
        (PAN, Some(k)) => 64.0 + k.value(place) * 63.0,
        _ => place * 127.0,
    };
    v.round().clamp(0.0, 127.0) as u8
}

/// The controllers that ride channel `c` over `clips`: (tick, controller, value) each time one changes.
pub fn written(p: &Project, clips: &[Clip], c: usize) -> Vec<(u32, u8, u8)> {
    let Some(ch) = p.channels.get(c) else { return Vec::new() };
    let mut out = Vec::new();
    for cc in [VOLUME, PAN].into_iter().chain(SOUND.iter().map(|s| s.0)) {
        let Some(id) = knob(ch, c, cc) else { continue };
        let ours = |x: &&Clip| !x.mute && matches!(&x.kind, Kind::Automation { param, .. } if *param == id);
        let mut mine: Vec<&Clip> = clips.iter().filter(ours).collect();
        mine.sort_by_key(|x| x.at_ticks());
        let mut last = None;
        for x in mine {
            let Kind::Automation { points, .. } = &x.kind else { continue };
            let (from, len) = (x.at_ticks(), x.len_ticks().max(1));
            for t in (0..len).step_by(EVERY as usize).chain([len]) {
                let v = control(p, id, cc, song::level_at(points, t as f32 / len as f32));
                if last.replace(v) != Some(v) {
                    out.push((from + t, cc, v));
                }
            }
        }
    }
    out
}

/// `at` with only the points a straight line between their neighbours would miss; a value held a while before it
/// jumps stays held.
fn drawn(at: &[(u32, f32)]) -> Vec<(u32, f32)> {
    let mut held: Vec<(u32, f32)> = Vec::with_capacity(at.len());
    for &(t, v) in at {
        if let Some(&(was, w)) = held.last()
            && t > was + STEP
            && w != v
        {
            held.push((t - 1, w));
        }
        held.push((t, v));
    }
    // The furthest point off the line between two kept ones is kept too, until none is far.
    let mut keep = vec![false; held.len()];
    let mut todo = vec![(0, held.len().saturating_sub(1))];
    while let Some((a, b)) = todo.pop() {
        if held.is_empty() {
            break;
        }
        (keep[a], keep[b]) = (true, true);
        let ((t0, v0), (t1, v1)) = (held[a], held[b]);
        let off = |i: usize| {
            let (t, v) = held[i];
            (v0 + (v1 - v0) * (t - t0) as f32 / (t1 - t0).max(1) as f32 - v).abs()
        };
        if let Some(i) = (a + 1..b).max_by(|&i, &j| off(i).total_cmp(&off(j))).filter(|&i| off(i) > OFF) {
            todo.extend([(a, i), (i, b)]);
        }
    }
    held.into_iter().zip(keep).filter(|x| x.1).map(|x| x.0).collect()
}

/// A clip on `track` that has channel `c`'s knob do what `ride` says, from the song's start to step `end`.
pub fn clip(p: &Project, c: usize, ride: &Ride, track: usize, end: u32) -> Option<Clip> {
    let id = knob(p.channels.get(c)?, c, ride.cc)?;
    let whole = end.max(1) * STEP;
    let places: Vec<(u32, f32)> =
        ride.at.iter().filter(|e| e.0 <= whole).map(|&(t, v)| (t, place(p, id, ride.cc, v))).collect();
    let points = drawn(&places).into_iter().map(|(t, v)| song::Point::new(t as f32 / whole as f32, v)).collect();
    Some(Clip::new(track, 0, end.max(1), Kind::Automation { param: id, points }))
}

#[cfg(test)]
mod tests {
    use super::super::midi;
    use super::super::render::What;
    use super::*;

    #[test]
    fn a_bend_tunes_a_note_and_one_held_elsewhere_is_slid_to() {
        let mut w = Wheels::default();
        // A quarter tone flat, then up a whole tone inside the note by way of places it does not stay at.
        let [l, h] = wheel(-0.25, 2);
        w.wheel(0, l, h);
        for (k, bend) in [0.5, 1.0, 1.5, 2.0].into_iter().enumerate() {
            let [l, h] = wheel(bend, 2);
            w.wheel(48 + k as u32 * 2, l, h);
        }
        w.control(10, MODULATION, 90);
        let n = w.onto(vec![Note::new(0, 96, 60, 100)]);
        let got: Vec<_> = n.iter().map(|n| (n.at, n.len, n.pitch, n.fine, n.slide, n.modulation)).collect();
        assert_eq!(got, [(0, 54, 60, -25, false, 90), (54, 42, 62, 0, true, 90)]);
        // Under a chord nothing slides, or the chord would be lost.
        let mut w = Wheels::default();
        let [l, h] = wheel(2.0, 2);
        w.wheel(48, l, h);
        let chord = vec![Note::new(0, 96, 60, 100), Note::new(0, 96, 64, 100)];
        assert_eq!(w.onto(chord.clone()), chord);
        // Vibrato is no string of notes, and another parameter's data no range.
        let mut w = Wheels::default();
        for (cc, v) in [(101, 0), (100, 0), (99, 1), (98, 8), (6, 40)] {
            w.control(0, cc, v);
        }
        for k in 0..48u32 {
            let [l, h] = wheel((k as f32 * 0.8).sin(), 2);
            w.wheel(k * 2, l, h);
        }
        assert_eq!(w.onto(vec![Note::new(0, 96, 60, 100)]).len(), 1);
        // An octave's range, as the file sets it.
        let mut w = Wheels::default();
        for (cc, v) in [(101, 0), (100, 0), (6, 12)] {
            w.control(0, cc, v);
        }
        w.wheel(0, 0x7f, 0x7f);
        assert_eq!(w.onto(vec![Note::new(0, 96, 60, 100)])[0].pitch, 72);
    }

    #[test]
    fn many_controllers_are_few_points_and_a_jump_stays_one() {
        let ramp: Vec<(u32, f32)> = (0..=100).map(|k| (k * 4, k as f32 / 100.0)).collect();
        assert_eq!(drawn(&ramp), [(0, 0.0), (400, 1.0)]);
        assert_eq!(drawn(&[(0, 0.2), (400, 0.9)]), [(0, 0.2), (399, 0.2), (400, 0.9)]);
        assert!(drawn(&[]).is_empty());
    }

    #[test]
    fn automation_and_tuned_notes_go_into_a_midi_file_and_come_back() {
        let mut p = Project::default();
        let bass = p.channels.iter().position(|c| c.name == "Bass").unwrap();
        p.patterns[0].notes[bass] =
            vec![Note { fine: 30, modulation: 64, ..Note::new(0, 48, 36, 90) }, Note::new(96, 48, 43, 70)];
        p.clips[0].len = 32;
        let volume = ParamId::new(bass as u16, Slot::Source, CHANNEL_VOLUME);
        let points = vec![song::Point::new(0.0, 0.25), song::Point::new(1.0, 1.0)];
        p.clips.push(Clip::new(1, 0, 32, Kind::Automation { param: volume, points }));
        let q = midi::song(&midi::write(&p, What::Song), "back").unwrap();
        let c = q.channels.iter().position(|c| c.name == "Bass").unwrap();
        let n = &q.patterns[0].notes[c];
        assert!((n[0].fine - 30).abs() <= 1 && n[0].modulation == 64, "{:?}", n[0]);
        assert_eq!((n[1].fine, n[1].modulation), (0, 0));
        let of = |x: &&Clip| matches!(&x.kind, Kind::Automation { param, .. } if usize::from(param.strip) == c);
        let clip = q.clips.iter().find(of).expect("the volume's ride");
        let Kind::Automation { param, points } = &clip.kind else { panic!() };
        assert_eq!((param.index, clip.at, clip.len), (CHANNEL_VOLUME, 0, 32));
        for t in [0.1, 0.5, 0.9] {
            let want = 0.25 + 0.75 * t;
            assert!((song::level_at(points, t) - want).abs() < 0.03, "{t}: {points:?}");
        }
        assert!(points.len() < 40, "{}", points.len());
        assert!(q.clips.iter().all(|x| x.track == 0 || matches!(x.kind, Kind::Automation { .. })));
    }
}
