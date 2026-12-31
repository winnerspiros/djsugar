//! Standard MIDI files. A song or a pattern is written with a track per channel, its tempo ramps, metre changes
//! and markers; a file is read back as a new song, or into the open one, cut into patterns where nothing sounds.

use djsugar_studio::instrument::Kind as Inst;
use djsugar_studio::instrument::presets::{Family, PRESETS, of};
use djsugar_studio::slides::{Held, ramps};

use super::render::{self, TICK, What};
use super::ride::{self, Ride, Wheels};
use super::{Channel, Clip, Kind, Marker, Note, PPQ, Pattern, Project, STEP, Sound};

/// A key let go neither fast nor slow.
const PLAIN: u8 = 64;
/// MIDI's drum channel, from 0.
const DRUMS: u8 = 9;
/// The General MIDI key of each of our drums, as the drum machine takes them.
const DRUM_KEY: [u8; 6] = [36, 38, 39, 42, 46, 45];
/// A file longer than this many steps is cut into patterns of about [`SECTION_BARS`].
const ONE_PATTERN: u32 = 256;
const SECTION_BARS: usize = 8;
/// A note this many ticks over a bar line is taken as ending on it.
const OVERHANG: u32 = STEP / 2;
/// Tempo and metre taken from a file stay in what a song can have.
const TEMPOS: (f32, f32) = (20.0, 300.0);

fn var(out: &mut Vec<u8>, mut v: u32) {
    let mut b = [0u8; 5];
    let mut n = 0;
    loop {
        b[n] = (v & 0x7f) as u8;
        n += 1;
        v >>= 7;
        if v == 0 {
            break;
        }
    }
    for k in (0..n).rev() {
        out.push(b[k] | if k > 0 { 0x80 } else { 0 });
    }
}

/// Events of one track as (tick, order among those at the tick, bytes), written out in time.
#[derive(Default)]
struct Track(Vec<(u32, u8, Vec<u8>)>);

impl Track {
    fn meta(&mut self, at: u32, kind: u8, data: &[u8]) {
        let mut b = vec![0xff, kind];
        var(&mut b, data.len() as u32);
        b.extend_from_slice(data);
        self.0.push((at, 0, b));
    }

    /// The chunk, its end put at `end` so a loop keeps its length.
    fn bytes(mut self, end: u32) -> Vec<u8> {
        self.0.sort_by_key(|e| (e.0, e.1));
        let (mut t, mut last) = (Vec::new(), 0);
        for (at, _, b) in &self.0 {
            var(&mut t, at - last);
            last = *at;
            t.extend_from_slice(b);
        }
        var(&mut t, end.saturating_sub(last));
        t.extend_from_slice(&[0xff, 0x2f, 0]);
        let mut out = b"MTrk".to_vec();
        out.extend_from_slice(&(t.len() as u32).to_be_bytes());
        out.extend_from_slice(&t);
        out
    }
}

/// Whether a channel plays drums by key.
pub(super) fn is_kit(ch: &Channel) -> bool {
    matches!(ch.sound, Sound::Kit(_)) || ch.spec().is_some_and(|s| s.kind == Inst::Drums)
}

/// The General MIDI program nearest to a sound, for other programs to open the file with.
fn program(s: &Sound) -> Option<u8> {
    match s {
        Sound::Bass808 => Some(38),
        Sound::Synth { .. } => Some(81),
        Sound::Preset(n) => Some(match PRESETS.get(usize::from(*n))?.family {
            Family::Bass => 38,
            Family::Lead => 80,
            Family::Keys => 4,
            Family::Pad => 88,
            Family::Pluck => 45,
            Family::Bell => 9,
            Family::Strings => 48,
            Family::Fx => 96,
            Family::Kit | Family::Drum => return None,
        }),
        _ => None,
    }
}

/// A note as it is heard, in our ticks, with how fast its key is let go.
#[derive(Clone, Copy)]
struct Told {
    at: u32,
    len: u32,
    key: u8,
    vel: u8,
    release: u8,
    /// Semitones off its key, -1 to 1 across the sides, and 0 to 127 of modulation.
    bend: f32,
    pan: f32,
    modulation: u8,
    /// What slides it: its clip and colour.
    group: u32,
}

/// The notes channel `c` plays over `clips`, on the song's timeline: arpeggios, echoes and swing played out, loops
/// repeated to fill their clips and cut at their ends, no two of a key overlapping. With them where its slides turn
/// the wheel, in semitones: one wheel for all, so of notes that part the lowest leads.
fn notes_of(p: &Project, clips: &[Clip], c: usize) -> (Vec<Told>, Vec<(u32, f32)>) {
    let mut out: Vec<Told> = Vec::new();
    let mut slides: Vec<Told> = Vec::new();
    let voice = super::play::Voice::new(p, c, None);
    for (place, clip) in clips.iter().enumerate().filter(|(_, x)| !x.mute) {
        let Kind::Pattern(i) = clip.kind else { continue };
        let Some(pat) = p.patterns.get(i).filter(|x| !x.is_empty(c)) else { continue };
        let (notes, round) = super::play::notes(p, pat, pat.ticks() / STEP, c, voice);
        let fine = |t: u32| i64::from(t) * TICK;
        let (from, to, skip) = (fine(clip.at_ticks()), fine(clip.end_ticks()), fine(clip.offset_ticks()));
        let round = round.max(1);
        // Each repeat in the clip, the first from the clip's offset into it.
        for rep in skip / round..=(skip + to - from) / round {
            for n in notes.iter().filter(|n| !n.mute && n.start < round) {
                let at = from + rep * round + n.start - skip;
                if at < from || at >= to {
                    continue;
                }
                let ours = |t: i64| ((t + TICK / 2) / TICK) as u32;
                let seven = |v: f32| (v * 127.0).round().clamp(0.0, 127.0) as u8;
                let end = if n.carry { at + n.len } else { (at + n.len).min(to) };
                let of = if n.carry { &mut slides } else { &mut out };
                of.push(Told {
                    at: ours(at),
                    len: ours(end).saturating_sub(ours(at)).max(1),
                    key: n.key & 0x7f,
                    vel: seven(n.velocity).max(1),
                    release: seven(n.release),
                    bend: n.bend,
                    pan: n.pan,
                    modulation: seven(n.modulation),
                    group: (place as u32) << 8 | u32::from(n.group),
                });
            }
        }
    }
    out.sort_by_key(|n| (n.key, n.at));
    for i in 1..out.len() {
        let (next, before) = (out[i], &mut out[i - 1]);
        if before.key == next.key && before.at + before.len > next.at {
            before.len = (next.at - before.at).max(1);
        }
    }
    out.sort_by_key(|n| n.at);
    slides.sort_by_key(|n| n.at);
    let turns = turns(&out, &slides);
    (out, turns)
}

/// Where the wheel stands, in semitones, each time it moves: at every note's own bend as it starts, and on the way
/// `slides` take those that sound.
fn turns(notes: &[Told], slides: &[Told]) -> Vec<(u32, f32)> {
    let held = |n: &Told| {
        let (at, end) = (u64::from(n.at), u64::from(n.at + n.len));
        Held { at, end, key: n.key, group: n.group, bend: n.bend, pan: 0.0, modulation: 0.0 }
    };
    let held = |v: &[Told]| v.iter().map(held).collect::<Vec<_>>();
    let mut out: Vec<(u32, f32)> = Vec::new();
    for r in ramps(&held(notes), &held(slides)) {
        out.extend(r.steps(2).map(|(t, l)| (t as u32, l[0])));
    }
    out.sort_by_key(|t| t.0);
    // Of notes that part the lowest leads.
    out.dedup_by_key(|t| t.0);
    // A note that starts has the wheel to itself, whatever a slide did with it until then.
    out.extend(notes.iter().map(|n| (n.at, n.bend)));
    out.sort_by_key(|t| t.0);
    let mut now = 0.0;
    out.retain(|t| std::mem::replace(&mut now, t.1) != t.1);
    out
}

fn tempo_event(bpm: f32) -> [u8; 3] {
    let us = (60_000_000.0 / f64::from(bpm.max(TEMPOS.0))).round() as u32;
    [(us >> 16) as u8, (us >> 8) as u8, us as u8]
}

/// The scales a key signature can say, by their place in [`super::SCALES`].
const MAJOR: usize = 1;
const MINOR: usize = 2;

/// The song's key as a file has it: sharps, or flats below 0, and whether it is minor. None for a song in every key.
fn key_event(p: &Project) -> Option<[u8; 2]> {
    let scale = super::SCALES.get(p.scale)?.1;
    let minor = match (scale.contains(&3), scale.contains(&4)) {
        (true, false) => true,
        (false, true) => false,
        _ => return None,
    };
    // Up a fifth is a sharp more, from C major, or from A minor beside it.
    let tonic = (i32::from(p.root) + if minor { 3 } else { 0 }).rem_euclid(12);
    let sharps = (tonic * 7 + 5).rem_euclid(12) - 5;
    Some([sharps as i8 as u8, u8::from(minor)])
}

/// The root and scale a file's key signature says.
fn key_of(sharps: i8, minor: bool) -> (u8, usize) {
    let tonic = i32::from(sharps) * 7 + if minor { 9 } else { 0 };
    (tonic.rem_euclid(12) as u8, if minor { MINOR } else { MAJOR })
}

/// The pitch wheel as it `turns`, and the modulation and pan its notes ask for on MIDI channel `mc`, each where it
/// changes, and the controllers that ride it.
fn wheels(t: &mut Track, mc: u8, (notes, turns): (&[Told], &[(u32, f32)]), pan: f32, rides: Vec<(u32, u8, u8)>) {
    let most = turns.iter().map(|t| t.1.abs()).fold(0.0, f32::max);
    if most > 0.005 {
        let range = ride::range(most);
        // The wheel's range is parameter 0; after it none is aimed at, so later data entry changes nothing.
        for (cc, v) in [(101, 0), (100, 0), (6, range), (38, 0), (101, 127), (100, 127)] {
            t.0.push((0, 1, vec![0xb0 | mc, cc, v]));
        }
        let mut now = ride::wheel(0.0, range);
        for &(at, bend) in turns {
            let [low, high] = ride::wheel(bend, range);
            if std::mem::replace(&mut now, [low, high]) != now {
                t.0.push((at, 3, vec![0xe0 | mc, low, high]));
            }
        }
    }
    let mut turn = |cc: u8, first: u8, of: &dyn Fn(&Told) -> u8| {
        let mut now = first;
        for n in notes {
            let v = of(n);
            if std::mem::replace(&mut now, v) != v {
                t.0.push((n.at, 3, vec![0xb0 | mc, cc, v]));
            }
        }
    };
    turn(ride::MODULATION, 0, &|n| n.modulation);
    if rides.iter().all(|r| r.1 != ride::PAN) {
        turn(ride::PAN, seven_pan(pan), &|n| seven_pan((pan + n.pan).clamp(-1.0, 1.0)));
    }
    t.0.extend(rides.into_iter().map(|(at, cc, v)| (at, 3, vec![0xb0 | mc, cc, v])));
}

fn seven_pan(pan: f32) -> u8 {
    (64.0 + pan * 63.0).round().clamp(0.0, 127.0) as u8
}

/// What `what` plays as a type 1 file: a track of tempo, metre and markers, then one for each channel that
/// plays, drums on MIDI channel 10.
pub fn write(p: &Project, what: What) -> Vec<u8> {
    let clips = render::clips(p, what);
    let end = clips.iter().map(|c| c.end_ticks()).max().unwrap_or(0);
    let mut lead = Track::default();
    lead.meta(0, 0x03, p.name.as_bytes());
    let song = what == What::Song;
    if let Some(k) = key_event(p) {
        lead.meta(0, 0x59, &k);
    }
    lead.meta(0, 0x51, &tempo_event(if song { p.bpm_at(0.0) } else { p.bpm }));
    let mut sigs = vec![(0, if song { p.sig_at(0) } else { p.sig })];
    if song {
        // A ramp is stepped at each beat, as the engine plays it.
        let last = p.tempo.last().map_or(0, |q| q.0);
        let mut at: Vec<u32> = (0..=last).step_by(4).chain(p.tempo.iter().map(|q| q.0)).filter(|&s| s > 0).collect();
        at.sort_unstable();
        at.dedup();
        let mut now = p.bpm_at(0.0);
        for s in at {
            let bpm = p.bpm_at(s as f32);
            if (bpm - now).abs() > 1e-3 {
                lead.meta(s * STEP, 0x51, &tempo_event(bpm));
                now = bpm;
            }
        }
        sigs.extend(p.metre.iter().filter(|m| m.0 > 0).map(|m| (m.0, m.1)));
        for m in &p.markers {
            lead.meta(m.at * STEP, 0x06, m.name.as_bytes());
        }
    }
    for (at, (top, below)) in sigs {
        lead.meta(at * STEP, 0x58, &[top, below.max(1).trailing_zeros() as u8, 24, 8]);
    }
    let mut chunks = vec![lead.bytes(end)];
    let mut melodic = (0..16u8).filter(|&c| c != DRUMS).cycle();
    for (c, ch) in p.channels.iter().enumerate() {
        let (notes, turns) = notes_of(p, &clips, c);
        if notes.is_empty() {
            continue;
        }
        let drum = is_kit(ch);
        let mc = if drum { DRUMS } else { melodic.next().unwrap_or(0) };
        let mut t = Track::default();
        t.meta(0, 0x03, ch.name.as_bytes());
        // The drum channel is shared, so its level is not one channel's to set.
        if !drum {
            if let Some(n) = program(&ch.sound) {
                t.0.push((0, 1, vec![0xc0 | mc, n]));
            }
            let volume = (ch.volume.clamp(0.0, 1.0).sqrt() * 127.0).round() as u8;
            t.0.push((0, 1, vec![0xb0 | mc, 7, volume]));
            t.0.push((0, 1, vec![0xb0 | mc, ride::PAN, seven_pan(ch.pan)]));
        }
        if !drum {
            wheels(&mut t, mc, (&notes, &turns), ch.pan, ride::written(p, &clips, c));
        }
        for n in notes {
            t.0.push((n.at, 4, vec![0x90 | mc, n.key, n.vel]));
            t.0.push((n.at + n.len, 2, vec![0x80 | mc, n.key, n.release]));
        }
        chunks.push(t.bytes(end));
    }
    let mut out = b"MThd\0\0\0\x06\0\x01".to_vec();
    out.extend_from_slice(&(chunks.len() as u16).to_be_bytes());
    out.extend_from_slice(&(PPQ as u16).to_be_bytes());
    out.extend(chunks.into_iter().flatten());
    out
}

fn read_var(b: &[u8], i: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    for _ in 0..4 {
        let x = *b.get(*i)?;
        *i += 1;
        v = (v << 7) | u32::from(x & 0x7f);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// What one MIDI channel of one track of a file holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub name: String,
    pub drums: bool,
    pub program: Option<u8>,
    /// As set by the first note: 0 to 1, and -1 to 1.
    pub volume: Option<f32>,
    pub pan: Option<f32>,
    pub notes: Vec<Note>,
    /// The controllers that move while it plays.
    pub rides: Vec<Ride>,
    /// The MIDI channel it came on, from 0.
    pub channel: u8,
}

/// A MIDI file as read, in our ticks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub name: String,
    pub parts: Vec<Part>,
    /// Tempo and metre changes in order; each may start with one at 0.
    pub tempo: Vec<(u32, f32)>,
    pub metre: Vec<(u32, (u8, u8))>,
    pub markers: Vec<(u32, String)>,
    /// Its first key signature, as a root and a place in [`super::SCALES`].
    pub key: Option<(u8, usize)>,
}

/// One MIDI channel while its track is read.
#[derive(Default)]
struct Strip {
    part: Part,
    /// Keys down: key, start, velocity, and whether only the pedal holds it.
    open: Vec<(u8, u32, u8, bool)>,
    pedal: bool,
    wheels: Wheels,
}

impl Strip {
    fn close(&mut self, k: usize, at: u32, release: u8) {
        let (key, from, vel, _) = self.open.remove(k);
        self.part.notes.push(Note { release, ..Note::new(from, at.saturating_sub(from).max(1), key, vel) });
    }

    fn event(&mut self, at: u32, kind: u8, a: u8, b: u8) {
        match kind {
            0xe0 => self.wheels.wheel(at, a, b),
            0xb0 if a != 64 => self.wheels.control(at, a, b),
            _ => {}
        }
        match kind {
            0x90 if b > 0 => {
                // Struck again under the pedal, the note before ends here.
                if let Some(k) = self.open.iter().position(|o| o.0 == a && o.3) {
                    self.close(k, at, PLAIN);
                }
                self.open.push((a, at, b, false));
            }
            0x80 | 0x90 => {
                let Some(k) = self.open.iter().position(|o| o.0 == a && !o.3) else { return };
                // A key let go by a silent strike says nothing of how fast.
                let release = if kind == 0x80 { b } else { PLAIN };
                if self.pedal { self.open[k].3 = true } else { self.close(k, at, release) }
            }
            0xb0 => match a {
                64 => {
                    self.pedal = b >= 64;
                    while let Some(k) = self.open.iter().position(|o| o.3).filter(|_| !self.pedal) {
                        self.close(k, at, PLAIN);
                    }
                }
                // All sound off, controllers home, all notes off.
                120 | 121 | 123 => {
                    self.pedal = false;
                    while let Some(k) = self.open.iter().position(|o| o.3 || a != 121) {
                        self.close(k, at, PLAIN);
                    }
                }
                7 if self.unplayed() => self.part.volume = Some((f32::from(b) / 127.0).powi(2)),
                10 if self.unplayed() => self.part.pan = Some(((f32::from(b) - 64.0) / 63.0).max(-1.0)),
                _ => {}
            },
            0xc0 if self.unplayed() => self.part.program = Some(a),
            _ => {}
        }
    }

    fn unplayed(&self) -> bool {
        self.open.is_empty() && self.part.notes.is_empty()
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_matches(|c: char| c.is_control() || c.is_whitespace()).to_owned()
}

/// Reads a MIDI file, or one wrapped in RIFF; None when it is not one. A track broken off keeps what came before.
pub fn read(b: &[u8]) -> Option<File> {
    let b = if b.starts_with(b"RIFF") { &b[b.windows(4).position(|w| w == b"MThd")?..] } else { b };
    if b.get(..4)? != b"MThd" {
        return None;
    }
    let head = u32::from_be_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    let kind = u16::from_be_bytes([*b.get(8)?, *b.get(9)?]);
    let div = u16::from_be_bytes([*b.get(12)?, *b.get(13)?]);
    // Ticks a beat; or timecode's frames a second and ticks a frame, half a second then read as a beat.
    let per = match div.to_be_bytes() {
        [0, 0] => return None,
        [f, t] if f & 0x80 != 0 => f64::from(f.wrapping_neg()) * f64::from(t.max(1)) / 2.0,
        _ => f64::from(div),
    };
    let ours = |t: u64| (t as f64 * f64::from(PPQ) / per).round().min(f64::from(u32::MAX / 4)) as u32;
    let mut file = File::default();
    let mut at = 8usize.checked_add(head)?;
    while let Some(h) = b.get(at..at.checked_add(8)?) {
        let len = u32::from_be_bytes(h[4..8].try_into().ok()?) as usize;
        let body = &b[at + 8..at.saturating_add(8).saturating_add(len).min(b.len())];
        at = at.saturating_add(8).saturating_add(len);
        if &h[..4] == b"MTrk" {
            read_track(body, &ours, kind != 2 || file.parts.is_empty(), &mut file);
        }
    }
    file.tempo.sort_by_key(|q| q.0);
    file.metre.sort_by_key(|q| q.0);
    // Of several changes on one tick the last one counts.
    file.tempo.reverse();
    file.tempo.dedup_by_key(|q| q.0);
    file.tempo.reverse();
    file.metre.reverse();
    file.metre.dedup_by_key(|q| q.0);
    file.metre.reverse();
    file.markers.sort_by_key(|q| q.0);
    Some(file)
}

/// Reads one track into `file`; its tempo, metre and markers only when `leads`.
fn read_track(body: &[u8], ours: &impl Fn(u64) -> u32, leads: bool, file: &mut File) {
    let (mut i, mut t, mut status) = (0usize, 0u64, 0u8);
    let mut name = String::new();
    let mut strips: [Strip; 16] = std::array::from_fn(|_| Strip::default());
    let mut step = || -> Option<()> {
        t += u64::from(read_var(body, &mut i)?);
        let at = ours(t);
        let first = *body.get(i)?;
        if first & 0x80 != 0 {
            i += 1;
        }
        match first {
            0xff => {
                let kind = *body.get(i)?;
                i += 1;
                let n = read_var(body, &mut i)? as usize;
                let data = body.get(i..i.checked_add(n)?)?;
                i += n;
                match (kind, data) {
                    (0x03, _) => name = text(data),
                    (0x51, &[a, b, c]) if leads => {
                        let bpm = 60_000_000.0 / f64::from(u32::from_be_bytes([0, a, b, c]).max(1));
                        file.tempo.push((at, ((bpm * 100.0).round() / 100.0) as f32));
                    }
                    (0x58, &[top, pow, ..]) if leads && top > 0 && pow < 5 => {
                        file.metre.push((at, (top.min(16), 1 << pow)));
                    }
                    (0x59, &[sharps, minor]) if leads && file.key.is_none() => {
                        let sharps = (sharps as i8).clamp(-7, 7);
                        file.key = Some(key_of(sharps, minor == 1));
                    }
                    (0x06, _) if leads => file.markers.push((at, text(data))),
                    (0x2f, _) => return None,
                    _ => {}
                }
            }
            0xf0 | 0xf7 => {
                let n = read_var(body, &mut i)? as usize;
                i = i.checked_add(n)?;
            }
            _ => {
                if first & 0x80 != 0 {
                    status = first;
                }
                let kind = status & 0xf0;
                if !(0x80..0xf0).contains(&kind) {
                    return None;
                }
                let a = *body.get(i)? & 0x7f;
                i += 1;
                let b = if matches!(kind, 0xc0 | 0xd0) {
                    0
                } else {
                    i += 1;
                    *body.get(i - 1)? & 0x7f
                };
                strips[usize::from(status & 0xf)].event(at, kind, a, b);
            }
        }
        Some(())
    };
    while step().is_some() {}
    let end = ours(t);
    if file.name.is_empty() {
        file.name.clone_from(&name);
    }
    let playing = strips.iter().filter(|s| !s.unplayed()).count();
    for (c, mut s) in strips.into_iter().enumerate() {
        while !s.open.is_empty() {
            s.close(0, end, PLAIN);
        }
        if s.part.notes.is_empty() {
            continue;
        }
        s.part.notes.sort_by_key(|n| (n.at, n.pitch));
        s.part.drums = c == usize::from(DRUMS);
        s.part.channel = c as u8;
        if !s.part.drums {
            s.part.rides = s.wheels.rides(s.part.notes[0].at);
            s.part.notes = s.wheels.onto(s.part.notes);
        }
        s.part.name = match (name.is_empty(), playing) {
            (false, 1) => name.clone(),
            (false, _) => format!("{name} {}", c + 1),
            (true, _) => String::new(),
        };
        file.parts.push(s.part);
    }
}

/// Our drum nearest to a General MIDI drum key; None for percussion we have nothing like.
fn drum_of(key: u8) -> Option<u8> {
    Some(match key {
        35 | 36 => 0,
        37 | 38 | 40 => 1,
        39 => 2,
        42 | 44 | 54 | 69 | 70 => 3,
        46 | 49 | 51 | 52 | 53 | 55 | 57 | 59 => 4,
        41 | 43 | 45 | 47 | 48 | 50 | 60..=66 => 5,
        _ => return None,
    })
}

/// The ready-made sound for a General MIDI program, or for notes about `mean` when none is named.
fn sound_of(program: Option<u8>, mean: u32) -> Sound {
    let family = match program {
        None if mean < 48 => Family::Bass,
        None => Family::Keys,
        Some(8..=15 | 112..=119) => Family::Bell,
        Some(0..=23) => Family::Keys,
        Some(24..=31 | 45..=46 | 104..=111) => Family::Pluck,
        Some(32..=39) => Family::Bass,
        Some(40..=51) => Family::Strings,
        Some(52..=55 | 88..=95) => Family::Pad,
        Some(96..=103 | 120..=127) => Family::Fx,
        Some(_) => Family::Lead,
    };
    let all: Vec<usize> = of(family).map(|(i, _)| i).collect();
    Sound::Preset(all[usize::from(program.unwrap_or(0) % 8) % all.len()] as u16)
}

/// A channel to be made from a file, and what it plays there.
struct Made {
    name: String,
    sound: Sound,
    volume: Option<f32>,
    pan: f32,
    strip: usize,
    notes: Vec<Note>,
    rides: Vec<Ride>,
}

/// The channels a file's parts become: drums a channel per drum, playing into `drums`, percussion we have no drum
/// for left out, everything else a ready-made sound of its program.
fn channels_of(file: &File, drums: usize) -> Vec<Made> {
    let mut out = Vec::new();
    for part in &file.parts {
        if part.drums {
            for (d, &key) in DRUM_KEY.iter().enumerate() {
                let of_drum = part.notes.iter().filter(|n| drum_of(n.pitch) == Some(d as u8));
                let notes: Vec<Note> = of_drum.map(|n| Note { pitch: key, ..*n }).collect();
                if !notes.is_empty() {
                    let (name, sound) = (super::DRUMS[d].to_owned(), Sound::Drum(d as u8));
                    out.push(Made { name, sound, volume: None, pan: 0.0, strip: drums, notes, rides: Vec::new() });
                }
            }
            continue;
        }
        let mean = part.notes.iter().map(|n| u32::from(n.pitch)).sum::<u32>() / part.notes.len().max(1) as u32;
        let sound = sound_of(part.program, mean);
        let name = match (&sound, part.name.is_empty()) {
            (Sound::Preset(n), true) => PRESETS[usize::from(*n)].name.to_owned(),
            _ => part.name.clone(),
        };
        let (volume, pan, notes) = (part.volume, part.pan.unwrap_or(0.0), part.notes.clone());
        out.push(Made { name, sound, volume, pan, strip: 0, notes, rides: part.rides.clone() });
    }
    out
}

/// Where a file is cut into patterns: bar lines, about [`SECTION_BARS`] apart, that no note sounds over. Notes
/// that only just pass one end on it.
fn sections(p: &Project, chans: &mut [Made], end: u32) -> Vec<(u32, u32)> {
    let bars: Vec<u32> = p.beats(0, i64::from(end.div_ceil(STEP))).iter().filter(|b| b.1).map(|b| b.0 as u32).collect();
    let whole = bars.last().map_or(p.bar_steps(), |&b| b + super::sizes(p.sig_at(b)).0 as u32);
    if whole <= ONE_PATTERN {
        return vec![(0, whole)];
    }
    let mut spans: Vec<(u32, u32)> = chans.iter().flat_map(|c| &c.notes).map(|n| (n.at, n.at + n.len)).collect();
    spans.sort_unstable();
    let (mut out, mut from, mut since, mut k, mut reach) = (Vec::new(), 0, 0, 0, 0);
    for &bar in &bars[1..] {
        since += 1;
        while k < spans.len() && spans[k].0 < bar * STEP {
            reach = reach.max(spans[k].1);
            k += 1;
        }
        if since >= SECTION_BARS && reach <= bar * STEP + OVERHANG {
            out.push((from, bar));
            (from, since) = (bar, 0);
        }
    }
    out.push((from, whole));
    for n in chans.iter_mut().flat_map(|c| &mut c.notes) {
        let k = out.partition_point(|s| s.1 * STEP <= n.at);
        if let Some(to) = out.get(k).map(|s| s.1 * STEP) {
            n.len = n.len.min((to - n.at).max(1));
        }
    }
    out
}

/// The part of `chans` from `from` to `to` steps as a pattern over `count` channels, theirs from `first` on.
/// Drums that sit on the grid become steps.
fn pattern(name: String, chans: &[Made], (from, to): (u32, u32), count: usize, first: usize) -> Pattern {
    let len = (to - from).clamp(1, ONE_PATTERN);
    let mut pat = Pattern::new(name, count, len);
    for (k, Made { sound, notes, .. }) in chans.iter().enumerate() {
        let (a, b) = (notes.partition_point(|n| n.at < from * STEP), notes.partition_point(|n| n.at < to * STEP));
        let part: Vec<Note> = notes[a..b].iter().map(|n| Note { at: n.at - from * STEP, ..*n }).collect();
        let on_grid = matches!(sound, Sound::Drum(_))
            && part.iter().all(|n| n.at.is_multiple_of(STEP) && n.at / STEP < len)
            && part.windows(2).all(|w| w[0].at < w[1].at);
        if on_grid {
            for n in part {
                pat.steps[first + k][(n.at / STEP) as usize] = n.vel;
            }
        } else {
            pat.notes[first + k] = part;
        }
    }
    pat
}

/// What a file became: its patterns by where each plays (pattern, step, steps), and the automation of its channels,
/// on tracks from 0.
struct Placed {
    patterns: Vec<(usize, u32, u32)>,
    rides: Vec<Clip>,
}

/// Puts `file`'s channels and patterns into `p`, patterns that say the same made once.
fn put(p: &mut Project, file: &File, strip: usize) -> Option<Placed> {
    let mut chans = channels_of(file, strip);
    let end = chans.iter().flat_map(|c| &c.notes).map(|n| n.at + n.len).max()?;
    let cuts = sections(p, &mut chans, end);
    let first = p.channels.len();
    for m in &chans {
        let c = p.add_channel(&m.name, m.sound.clone());
        let ch = &mut p.channels[c];
        (ch.volume, ch.pan, ch.strip) = (m.volume.unwrap_or(ch.volume), m.pan, m.strip);
    }
    let (count, base) = (p.channels.len(), p.patterns.len());
    let title = if file.name.is_empty() { "MIDI" } else { &file.name };
    let mut placed = Vec::new();
    for (from, to) in cuts {
        let n = p.patterns.len() - base + 1;
        let name = if n == 1 { title.to_owned() } else { format!("{title} {n}") };
        let pat = pattern(name, &chans, (from, to), count, first);
        if pat.steps.iter().flatten().all(|v| *v == 0) && pat.notes.iter().all(Vec::is_empty) {
            continue;
        }
        let same = |q: &Pattern| q.len == pat.len && q.steps == pat.steps && q.notes == pat.notes;
        let i = p.patterns[base..].iter().position(same).map_or_else(
            || {
                p.patterns.push(pat.clone());
                p.patterns.len() - 1
            },
            |i| base + i,
        );
        placed.push((i, from, to - from));
    }
    let whole = placed.iter().map(|x| x.1 + x.2).max().unwrap_or(0);
    let mut rides = Vec::new();
    for (k, m) in chans.iter().enumerate() {
        for r in &m.rides {
            rides.extend(ride::clip(p, first + k, r, rides.len(), whole));
        }
    }
    Some(Placed { patterns: placed, rides })
}

/// Reads a file into the open project at the project's own tempo: a channel per part and a pattern, or, when it
/// is long, patterns laid along a free track of the playlist. The first pattern made.
pub fn import(p: &mut Project, bytes: &[u8]) -> Option<usize> {
    let file = read(bytes)?;
    let placed = put(p, &file, 0)?;
    if placed.patterns.len() > 1 || !placed.rides.is_empty() {
        let track = p.clips.iter().map(|c| c.track + 1).max().unwrap_or(0);
        p.clips.extend(placed.patterns.iter().map(|&(i, at, len)| Clip::new(track, at, len, Kind::Pattern(i))));
        p.clips.extend(placed.rides.into_iter().map(|c| Clip { track: track + 1 + c.track, ..c }));
    }
    placed.patterns.first().map(|x| x.0)
}

/// A file as a song of its own: its tempo, metre and markers, its patterns along the playlist.
pub fn song(bytes: &[u8], name: &str) -> Option<Project> {
    let file = read(bytes)?;
    let mut p = Project { name: name.to_owned(), ..super::template(0) };
    let step = |t: u32| (t + STEP / 2) / STEP;
    let bpm = |b: f32| b.clamp(TEMPOS.0, TEMPOS.1);
    if let Some(q) = file.tempo.first() {
        p.bpm = bpm(q.1);
    }
    // C major is what programs write that know no key.
    if let Some((root, scale)) = file.key.filter(|k| *k != (0, MAJOR)) {
        (p.root, p.scale) = (root, scale);
    }
    // The lane ramps between its points: a jump is held by a point a step before it.
    for w in file.tempo.windows(2) {
        let at = step(w[1].0);
        if at > 1 && step(w[0].0) < at - 1 {
            p.tempo.push((at - 1, bpm(w[0].1)));
        }
        p.tempo.push((at, bpm(w[1].1)));
    }
    p.tempo.dedup_by_key(|q| q.0);
    for &(at, sig) in &file.metre {
        if at == 0 { p.sig = sig } else { p.metre.push((step(at), sig)) }
    }
    p.metre.dedup_by_key(|m| m.0);
    p.markers = file.markers.iter().map(|m| Marker { at: step(m.0), name: m.1.clone() }).collect();
    let was = p.channels.len();
    let placed = put(&mut p, &file, 1)?;
    p.patterns.remove(0);
    p.clips = placed.patterns.iter().map(|&(i, at, len)| Clip::new(0, at, len, Kind::Pattern(i - 1))).collect();
    p.clips.extend(placed.rides.into_iter().map(|c| Clip { track: 1 + c.track, ..c }));
    for _ in 0..was {
        p.remove_channel(0);
    }
    Some(p)
}

/// A file's notes, every part's but the drums', put on `channel` of `pattern` from tick `at`; how many.
pub fn into_channel(p: &mut Project, pattern: usize, channel: usize, at: u32, bytes: &[u8]) -> Option<usize> {
    let file = read(bytes)?;
    let drums_only = file.parts.iter().all(|x| x.drums);
    let notes = p.patterns.get_mut(pattern)?.notes.get_mut(channel)?;
    let was = notes.len();
    let parts = file.parts.iter().filter(|x| drums_only || !x.drums);
    notes.extend(parts.flat_map(|x| &x.notes).map(|n| Note { at: n.at + at, ..*n }));
    Some(notes.len() - was)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [kind.as_slice(), &(body.len() as u32).to_be_bytes(), body].concat()
    }

    /// A file of `tracks` at 96 ticks a beat.
    fn smf(kind: u8, tracks: &[&[u8]]) -> Vec<u8> {
        let mut out = chunk(b"MThd", &[0, kind, 0, tracks.len() as u8, 0, PPQ as u8]);
        tracks.iter().for_each(|t| out.extend(chunk(b"MTrk", t)));
        out
    }

    #[test]
    fn a_song_written_out_reads_back() {
        let mut p = Project::default();
        let bass = p.channels.iter().position(|c| c.name == "Bass").unwrap();
        p.patterns[0].notes[bass] = vec![Note::new(0, 48, 36, 90), Note::new(96, 24, 43, 70)];
        p.channels[bass].pan = -0.5;
        // Two bars of the one bar pattern: it repeats.
        p.clips[0].len = 32;
        p.tempo = vec![(16, 140.0)];
        p.metre = vec![(16, (3, 4))];
        p.toggle_marker(16);
        let file = read(&write(&p, What::Song)).unwrap();
        assert_eq!(
            (file.name.as_str(), file.tempo[0], *file.tempo.last().unwrap()),
            ("New beat", (0, 124.0), (384, 140.0))
        );
        assert_eq!(file.metre, [(0, (4, 4)), (384, (3, 4))]);
        assert_eq!(file.markers, [(384, "Marker 1".to_owned())]);
        let b = file.parts.iter().find(|t| t.name == "Bass").unwrap();
        let got: Vec<_> = b.notes.iter().map(|n| (n.at, n.len, n.pitch, n.vel)).collect();
        assert_eq!(got, [(0, 48, 36, 90), (96, 24, 43, 70), (384, 48, 36, 90), (480, 24, 43, 70)]);
        assert!((b.pan.unwrap() + 0.5).abs() < 0.02 && (b.volume.unwrap() - 0.7).abs() < 0.02);
        let kick = file.parts.iter().find(|t| t.name == "Kick").unwrap();
        assert!(kick.drums && kick.notes.len() == 8 && kick.notes[0].pitch == 36, "General MIDI's kick key");
        // A pattern alone keeps to its own length.
        let one = read(&write(&p, What::Pattern(0))).unwrap();
        assert_eq!(one.parts.iter().find(|t| t.name == "Bass").unwrap().notes.len(), 2);
    }

    #[test]
    fn a_slide_is_written_as_a_turn_of_the_wheel_put_back_for_the_next_note() {
        let mut p = super::super::template(0);
        let slide = Note { carry: true, ..Note::new(48, 24, 62, 90) };
        p.patterns[0].notes[4] = vec![Note::new(0, 96, 50, 90), slide, Note::new(96, 24, 50, 90)];
        let b = write(&p, What::Pattern(0));
        let back = &read(&b).unwrap().parts[0].notes;
        let slid = back.iter().find(|n| n.carry).expect("the slide is read back as one");
        assert_eq!((back.len(), slid.pitch, slid.at + slid.len), (3, 62, 72));
        let (notes, turns) = notes_of(&p, &render::clips(&p, What::Pattern(0)), 4);
        assert_eq!((notes.len(), turns[0].0 > 48, turns.last()), (2, true, Some(&(96, 0.0))));
        assert_eq!(turns[turns.len() - 2], (72, 12.0), "there as the slide ends");
        let has = |m: &[u8]| b.windows(m.len()).any(|w| w == m);
        assert!(has(&[0xb0, 6, 12]) && has(&[0xe0, 127, 127]) && has(&[0xe0, 0, 64]), "all of the way up, and back");
    }

    #[test]
    fn a_cut_clip_writes_only_what_it_plays() {
        let mut p = Project::default();
        p.clips[0] = Clip { offset: 8, len: 8, ..p.clips[0].clone() };
        let file = read(&write(&p, What::Song)).unwrap();
        let kick = file.parts.iter().find(|t| t.name == "Kick").unwrap();
        assert_eq!(kick.notes.iter().map(|n| n.at).collect::<Vec<_>>(), [0, 96], "the third and fourth kicks");
    }

    #[test]
    fn a_file_comes_in_as_a_song_and_plays_the_same_notes() {
        let mut p = Project::default();
        p.patterns[0].notes[4] = vec![Note::new(0, 48, 36, 90)];
        p.clips = vec![Clip::new(0, 0, 16 * 40, Kind::Pattern(0))];
        let bytes = write(&p, What::Song);
        let q = song(&bytes, "Mine").unwrap();
        assert_eq!((q.name.as_str(), q.bpm), ("Mine", 124.0));
        assert_eq!(q.channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Kick", "Snare", "Hat", "Bass"]);
        assert_eq!((q.patterns.len(), q.clips.len()), (1, 5), "forty bars alike are one pattern five times");
        assert_eq!(q.patterns[0].steps[0].iter().filter(|v| **v == 100).count(), 32, "drums on the grid are steps");
        let sorted = |b: &[u8]| {
            let mut n: Vec<_> = read(b).unwrap().parts.into_iter().flat_map(|x| x.notes).collect();
            n.sort_by_key(|n| (n.at, n.pitch));
            n.iter().map(|n| (n.at, n.len, n.pitch, n.vel)).collect::<Vec<_>>()
        };
        assert_eq!(sorted(&write(&q, What::Song)), sorted(&bytes));
        assert_eq!(Project::from_json(&q.to_json()).unwrap(), q, "and it is kept as it is");
    }

    #[test]
    fn a_file_added_keeps_the_projects_tempo_and_patterns() {
        let from = Project { bpm: 90.0, ..Project::default() };
        let bytes = write(&from, What::Song);
        let mut p = Project::default();
        let (channels, patterns) = (p.channels.len(), p.patterns.len());
        assert_eq!(import(&mut p, &bytes), Some(patterns));
        assert_eq!((p.bpm, p.channels.len(), p.clips.len()), (124.0, channels + 3, 1));
        assert!(p.patterns.iter().all(|x| x.steps.len() == p.channels.len() && x.notes.len() == p.channels.len()));
        let was = p.patterns[0].notes[4].len();
        assert_eq!(into_channel(&mut p, 0, 4, 96, &bytes), Some(10), "drums, as there is nothing else");
        assert_eq!(p.patterns[0].notes[4].len(), was + 10);
    }

    #[test]
    fn one_track_of_many_channels_is_split_and_the_pedal_holds() {
        let t = [
            0, 0xc0, 33, 0, 0x90, 40, 100, 0, 0xb0, 64, 127, 48, 40,
            0, // pedal down; running status is the pedal's
            0, 0x80, 40, 0, 48, 0xb0, 64, 0, // let go under the pedal, sounding until it lifts
            0, 0x99, 38, 90, 24, 0x89, 38, 0, 0, 0xff, 0x2f, 0,
        ];
        let f = read(&smf(0, &[&t])).unwrap();
        assert_eq!(f.parts.len(), 2);
        assert_eq!((f.parts[0].program, f.parts[0].notes[0].len), (Some(33), 96));
        assert!(f.parts[1].drums);
        let p = song(&smf(0, &[&t]), "x").unwrap();
        assert!(matches!(p.channels[0].sound, Sound::Preset(n) if PRESETS[usize::from(n)].family == Family::Bass));
        assert_eq!(p.channels[1].sound, Sound::Drum(1));
    }

    #[test]
    fn a_held_note_keeps_its_section_whole() {
        let mut p = super::super::template(0);
        // A note over the line at bar 9 moves the cut to bar 10.
        p.patterns[0].notes[4] = vec![Note::new(0, 96, 40, 90), Note::new(8 * 384 - 96, 384, 45, 90)];
        p.patterns[0].notes[4].push(Note::new(30 * 384, 96, 40, 90));
        p.clips = vec![Clip::new(0, 0, 31 * 16, Kind::Pattern(0))];
        let q = song(&write(&p, What::Song), "x").unwrap();
        assert_eq!((q.clips[0].at, q.clips[0].len), (0, 9 * 16));
        assert_eq!(q.patterns[0].notes[0][1].len, 384);
    }

    #[test]
    fn the_songs_key_goes_with_the_file() {
        let minor = |root: u8| Project { root, scale: MINOR, ..Project::default() };
        assert_eq!(key_event(&minor(9)), Some([0, 1]), "A minor has no sharps");
        assert_eq!(
            key_event(&Project { root: 7, scale: MAJOR, ..Project::default() }),
            Some([1, 0]),
            "G major has one"
        );
        assert_eq!(
            key_event(&Project { root: 5, scale: MAJOR, ..Project::default() }),
            Some([255, 0]),
            "F major a flat"
        );
        assert_eq!(key_event(&Project { scale: 0, ..Project::default() }), None);
        let plain = super::super::template(0);
        for root in 0..12 {
            for scale in [MAJOR, MINOR] {
                let p = Project { root, scale, ..Project::default() };
                let q = song(&write(&p, What::Song), "x").unwrap();
                // C major is not told from no key at all, whatever comes after it.
                let want = if (root, scale) == (0, MAJOR) { (plain.root, plain.scale) } else { (root, scale) };
                assert_eq!((q.root, q.scale), want);
            }
        }
    }

    #[test]
    fn a_tempo_jump_stays_a_jump() {
        let t = [0, 0xff, 0x51, 3, 0x07, 0xa1, 0x20, 0x83, 0, 0xff, 0x51, 3, 0x0f, 0x42, 0x40];
        let n = [0, 0x90, 60, 100, 0x86, 0, 0x80, 60, 0];
        let p = song(&smf(1, &[&t, &n]), "x").unwrap();
        assert_eq!((p.bpm, p.bpm_at(14.0), p.bpm_at(16.0)), (120.0, 120.0, 60.0));
    }

    #[test]
    #[ignore = "a measurement"]
    fn reading_speed() {
        let mut p = super::super::template(0);
        for notes in p.patterns[0].notes.iter_mut().take(5) {
            *notes = (0..20_000).map(|k| Note::new(k * 7, 11, 30 + (k % 60) as u8, 90)).collect();
        }
        p.clips = vec![Clip::new(0, 0, p.patterns[0].ticks() / STEP, Kind::Pattern(0))];
        let at = std::time::Instant::now();
        let b = write(&p, What::Song);
        eprintln!("100000 notes written in {:?}, {} bytes", at.elapsed(), b.len());
        let at = std::time::Instant::now();
        let n: usize = read(&b).unwrap().parts.iter().map(|x| x.notes.len()).sum();
        eprintln!("{n} read in {:?}", at.elapsed());
        let at = std::time::Instant::now();
        let q = song(&b, "x").unwrap();
        eprintln!("a song of {} patterns in {:?}", q.patterns.len(), at.elapsed());
    }

    #[test]
    fn junk_is_refused_and_a_broken_track_keeps_what_it_had() {
        assert!(read(b"nope").is_none() && read(b"MThd\0\0\0\x06\0\x01\0\x01\0\x00").is_none());
        let mut b = smf(1, &[&[0, 0x90, 60, 100, 48, 0x80, 60, 0, 0, 0x90, 62]]);
        assert_eq!(read(&b).unwrap().parts[0].notes.len(), 1);
        b.extend_from_slice(b"MTrk\xff\xff\xff\xff\0");
        assert_eq!(read(&b).unwrap().parts.len(), 1);
        let mut riff = b"RIFF\0\0\0\0RMIDdata\0\0\0\0".to_vec();
        riff.extend(&b);
        assert!(read(&riff).is_some());
        // Every cut of a good file is read without a panic.
        let whole = write(&Project::default(), What::Song);
        for k in 0..whole.len() {
            let _ = read(&whole[..k]).map(|_| song(&whole[..k], "x"));
        }
    }
}
