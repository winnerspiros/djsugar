//! More of the piano roll's tools: a note's properties as numbers, echoes, a rhythm spread evenly over its steps,
//! and commands done at once on chords, octaves, overlaps and what is chosen.

use std::collections::HashSet;
use std::ops::Range;

use super::super::pianoroll_chords::along;
use super::{
    Ctx, KNOBS, Knob, OFF_ON, Picked, RATES, Say, dice, int, join, list, pc, rate, round_to, share, split, times,
};
use crate::create::{NOTE_COLOURS, Note, STEP};

/// The note colours by name, as [`NOTE_COLOURS`] has them.
pub const HUES: &[&str] = &[
    "Channel's",
    "Red",
    "Orange",
    "Yellow",
    "Green",
    "Teal",
    "Blue",
    "Violet",
    "Pink",
    "Blush",
    "Peach",
    "Cream",
    "Mint",
    "Ice",
    "Sky",
    "Lilac",
    "Rose",
];
const _: () = assert!(HUES.len() == NOTE_COLOURS.len());

/// PROPERTIES: where a note starts (bar, step in it, ticks past that), how long it is (steps and ticks), its key
/// and every level it has.
pub const PROPS: &[Knob] = &[
    int("Bar", 1, 128, 1),
    int("Step", 1, 64, 1),
    Knob { name: "Tick", lo: 0, hi: STEP as i32 - 1, start: 0, say: Say::Ticks },
    int("Steps long", 0, 64, 1),
    Knob { name: "And longer", lo: 0, hi: STEP as i32 - 1, start: 0, say: Say::Ticks },
    Knob { name: "Key", lo: 0, hi: 127, start: 60, say: Say::Key },
    int("Velocity", 1, 127, 100),
    int("Pan", -64, 63, 0),
    int("Mod X", 0, 127, 0),
    int("Fine pitch", -100, 100, 0),
    pc("Chance", 1, 100, 100),
    int("Release", 0, 127, 64),
    list("Colour", HUES, 0),
    list("Joins", JOINED, 0),
    int("Mod Y", 0, 127, 0),
];
/// How a note joins the others: alone, sliding those that sound to its key, or gliding in from the one before.
const JOINED: &[&str] = &["Alone", "Slide", "Glide"];

pub const ECHO: &[Knob] = &[
    int("Times", 1, 8, 3),
    list("Step", RATES, 7),
    pc("Fade", 0, 90, 35),
    int("Keys up", -12, 12, 0),
    pc("Length", 10, 100, 100),
    pc("Side to side", 0, 100, 0),
    list("Round the end", OFF_ON, 0),
];

pub const STRETCH: &[Knob] = &[pc("Time", 25, 400, 100), pc("Lengths", 10, 400, 100), list("To the snap", OFF_ON, 0)];

/// The voices HARMONY adds, and the steps along the scale each is from the note; the last is an octave whatever
/// the scale.
const PARTS: &[&str] = &["Third", "Fourth", "Fifth", "Sixth", "Octave"];
const PART_STEPS: [i32; 4] = [2, 3, 4, 5];
const SIDES: &[&str] = &["Above", "Below"];

pub const HARMONY: &[Knob] =
    &[list("Add a", PARTS, 0), list("Side", SIDES, 0), int("Voices", 1, 3, 1), pc("Velocity", 10, 100, 80)];

/// A groove: its name, and for each sixteenth of a bar of four how late it is played, in hundredths of a
/// sixteenth, and how loud, in percent.
type Feel = (&'static str, [i8; 16], [u8; 16]);

const EVEN: [u8; 16] = [100; 16];
const ON_BEATS: [u8; 16] = [115, 80, 95, 80, 105, 80, 95, 80, 110, 80, 95, 80, 105, 80, 95, 80];
const OFF_BEATS: [u8; 16] = [90, 80, 112, 80, 90, 80, 112, 80, 90, 80, 112, 80, 90, 80, 112, 80];

/// Every other sixteenth late by `by`.
const fn swung(by: i8) -> [i8; 16] {
    let mut out = [0; 16];
    let mut k = 1;
    while k < 16 {
        out[k] = by;
        k += 2;
    }
    out
}

const FEELS: [Feel; 9] = [
    ("Light swing", swung(16), EVEN),
    ("Swing", swung(32), ON_BEATS),
    ("Hard swing", swung(50), ON_BEATS),
    ("Shuffle", [0, 33, 67, 33, 0, 33, 67, 33, 0, 33, 67, 33, 0, 33, 67, 33], ON_BEATS),
    ("Laid back", [0, 6, 4, 8, 14, 6, 4, 8, 0, 6, 4, 8, 14, 6, 4, 8], ON_BEATS),
    ("Pushed", [0, -6, -12, -6, 0, -6, -12, -6, 0, -6, -12, -6, 0, -6, -12, -6], OFF_BEATS),
    ("Lazy drummer", [0, 22, -8, 30, 10, 24, -6, 34, 2, 20, -10, 28, 12, 26, -4, 36], ON_BEATS),
    ("On the beat", [0; 16], ON_BEATS),
    ("Off the beat", [0; 16], OFF_BEATS),
];
const FEEL_LIST: [&str; 9] = {
    let mut out = [""; 9];
    let mut k = 0;
    while k < 9 {
        out[k] = FEELS[k].0;
        k += 1;
    }
    out
};
const FEEL_NAMES: &[&str] = &FEEL_LIST;

pub const GROOVE: &[Knob] = &[list("Groove", FEEL_NAMES, 1), pc("Timing", 0, 100, 100), pc("Accents", 0, 100, 100)];

pub const EUCLID: &[Knob] = &[
    int("Hits", 1, 32, 5),
    int("Steps", 2, 32, 16),
    int("Turn", 0, 31, 0),
    list("Step", RATES, 0),
    int("Rounds", 1, 8, 1),
    pc("Length", 5, 100, 100),
    pc("Accent", 0, 100, 0),
];

/// Where PROPERTIES' knobs stand for note `n`.
pub fn props_of(n: &Note, c: &Ctx) -> [i32; KNOBS] {
    let in_bar = n.at % c.bar.max(STEP);
    let own = [
        (n.at / c.bar.max(STEP)) as i32 + 1,
        (in_bar / STEP) as i32 + 1,
        (in_bar % STEP) as i32,
        (n.len / STEP) as i32,
        (n.len % STEP) as i32,
        n.pitch.into(),
        n.vel.into(),
        n.pan.into(),
        n.modulation.into(),
        n.fine.into(),
        n.chance.into(),
        n.release.into(),
        n.colour.into(),
        if n.carry { 1 } else { i32::from(n.slide) * 2 },
        n.mod_y.into(),
    ];
    let mut k = [0; KNOBS];
    for ((k, v), knob) in k.iter_mut().zip(own).zip(PROPS) {
        *k = v.clamp(knob.lo, knob.hi);
    }
    k
}

/// PROPERTIES' knobs for the first of the chosen notes of `notes`, or of them all.
pub fn props_start(notes: &[Note], sel: &[usize], c: &Ctx) -> Option<[i32; KNOBS]> {
    split(notes, sel).1.first().map(|n| props_of(n, c))
}

/// A knob left where the first note has it changes nothing. One turned moves the notes in time or key as one,
/// and gives them all its length or level.
pub fn props(part: &mut [Note], k: &[i32; KNOBS], c: &Ctx) {
    let Some(&lead) = part.first() else { return };
    let own = props_of(&lead, c);
    let turned = |i: usize| k[i] != own[i];
    // By as much as the knobs were turned: a note later or longer than they can say keeps what is over.
    if (0..3).any(turned) {
        let place = |k: &[i32; KNOBS]| {
            i64::from(k[0] - 1) * i64::from(c.bar.max(STEP)) + i64::from((k[1] - 1) * STEP as i32 + k[2])
        };
        let by = (place(k) - place(&own)).max(-i64::from(lead.at));
        part.iter_mut().for_each(|n| n.at = (i64::from(n.at) + by).max(0) as u32);
    }
    if turned(3) || turned(4) {
        let long = |k: &[i32; KNOBS]| i64::from(k[3] * STEP as i32 + k[4]);
        let len = (i64::from(lead.len) + long(k) - long(&own)).max(1) as u32;
        part.iter_mut().for_each(|n| n.len = len);
    }
    if turned(5) {
        let (lo, hi) = part.iter().fold((127, 0), |(lo, hi), n| (n.pitch.min(lo), n.pitch.max(hi)));
        let by = (k[5] - i32::from(lead.pitch)).clamp(-i32::from(lo), 127 - i32::from(hi));
        part.iter_mut().for_each(|n| n.pitch = (i32::from(n.pitch) + by) as u8);
    }
    for n in part.iter_mut() {
        if turned(6) {
            n.vel = k[6].clamp(1, 127) as u8;
        }
        if turned(7) {
            n.pan = k[7].clamp(-64, 63) as i8;
        }
        if turned(8) {
            n.modulation = k[8].clamp(0, 127) as u8;
        }
        if turned(9) {
            n.fine = k[9].clamp(-100, 100) as i8;
        }
        if turned(10) {
            n.chance = k[10].clamp(1, 100) as u8;
        }
        if turned(11) {
            n.release = k[11].clamp(0, 127) as u8;
        }
        if turned(12) {
            n.colour = k[12].clamp(0, NOTE_COLOURS.len() as i32 - 1) as u8;
        }
        if turned(13) {
            (n.carry, n.slide) = (k[13] == 1, k[13] == 2);
        }
        if turned(14) {
            n.mod_y = k[14].clamp(0, 127) as u8;
        }
    }
}

/// Each note again and again a step later: quieter, as long as asked, keys higher or lower, from side to side.
/// Past the pattern's end they come round to its start, or run on.
pub fn echo(part: &[Note], k: &[i32; KNOBS], c: &Ctx) -> Vec<Note> {
    let step = rate(k[1], c);
    let (fade, long, side) = (1.0 - share(k[2]), share(k[4]), share(k[5]) * 63.0);
    let mut out = part.to_vec();
    for n in part {
        let mut vel = f32::from(n.vel);
        for e in 1..=k[0].clamp(1, 8) {
            vel *= fade;
            let key = i32::from(n.pitch) + e * k[3];
            if vel < 1.0 || !(0..128).contains(&key) {
                break;
            }
            let at = n.at + e as u32 * step;
            let pan = f32::from(n.pan) + if e % 2 == 1 { side } else { -side };
            out.push(Note {
                at: if k[6] > 0 && c.len > 0 { at % c.len } else { at },
                len: ((n.len as f32 * long) as u32).max(1),
                pitch: key as u8,
                vel: vel.round().max(1.0) as u8,
                pan: pan.clamp(-64.0, 63.0) as i8,
                slide: false,
                ..*n
            });
        }
    }
    out
}

/// The first of the notes, or the chord it starts, struck so many times spread as evenly as they go over so
/// many steps from where it stands, the whole turned round and played for so many rounds, in place of the notes.
pub fn euclid(part: &[Note], k: &[i32; KNOBS], c: &Ctx) -> Vec<Note> {
    let Some(first) = part.first() else { return Vec::new() };
    let mut chord: Vec<Note> = part.iter().take_while(|n| n.at == first.at).copied().collect();
    chord.dedup_by_key(|n| n.pitch);
    let (steps, step) = (k[1].clamp(2, 32) as u32, rate(k[3], c));
    let hits = (k[0].clamp(1, 32) as u32).min(steps);
    let turn = k[2].max(0) as u32 % steps;
    let len = ((step as f32 * share(k[5])) as u32).max(1);
    let soft = 1.0 - share(k[6]) * 0.6;
    let mut out = Vec::new();
    for round in 0..k[4].clamp(1, 8) as u32 {
        for i in 0..steps {
            let of = (i + steps - turn) % steps;
            if of * hits % steps < hits {
                let at = first.at + (round * steps + i) * step;
                // The rhythm's own first hit keeps its strength; the accent takes it from the others.
                let vel = |v: u8| if of == 0 { v } else { times(v, soft) };
                out.extend(chord.iter().map(|n| Note { at, len, vel: vel(n.vel), slide: false, ..*n }));
            }
        }
    }
    out
}

/// The notes drawn out or pushed together in time from the first one's start, their lengths with them and by
/// a share of their own besides; then, if asked, put on the snap.
pub fn stretch(part: &mut [Note], k: &[i32; KNOBS], c: &Ctx) {
    let Some(from) = part.first().map(|n| n.at) else { return };
    let (time, long, grid) = (share(k[0]).max(0.01), share(k[1]).max(0.01), c.snap.max(1));
    for n in part {
        n.at = from + ((n.at - from) as f32 * time).round() as u32;
        n.len = ((n.len as f32 * time * long).round() as u32).max(1);
        if k[2] > 0 {
            (n.at, n.len) = (round_to(n.at, grid), round_to(n.len, grid).max(grid));
        }
    }
}

/// Each note gets a voice, or a stack of them, a third to an octave above or below it in the song's key, as
/// loud as asked; one that would leave the keyboard, or is there already, is not added.
pub fn harmony(part: &mut Vec<Note>, k: &[i32; KNOBS], c: &Ctx) {
    let way = if k[1] > 0 { -1 } else { 1 };
    let voice = |n: &Note, v: i32| match PART_STEPS.get(k[0].max(0) as usize) {
        Some(steps) => Some(along(n.pitch, steps * v * way, c.root, c.scale)),
        None => u8::try_from(i32::from(n.pitch) + 12 * v * way).ok().filter(|key| *key < 128),
    };
    let mut added: Vec<Note> = Vec::new();
    for n in part.iter() {
        for v in 1..=k[2].clamp(1, 3) {
            // The notes come in time order, so a voice already added at this start is among the last added.
            let added_here = |key: u8| added.iter().rev().take_while(|x| x.at == n.at).any(|x| x.pitch == key);
            let on_side = |key: u8| (i32::from(key) - i32::from(n.pitch)) * way > 0;
            let key = voice(n, v).filter(|&key| on_side(key) && !added_here(key));
            // The notes are in time then key order: one already there is found by halving.
            let free = |key: &u8| part.binary_search_by_key(&(n.at, *key), |x| (x.at, x.pitch)).is_err();
            if let Some(key) = key.filter(free) {
                added.push(Note { pitch: key, vel: times(n.vel, share(k[3])), slide: false, ..*n });
            }
        }
    }
    part.extend(added);
}

/// Each note drawn to where the groove plays its sixteenth of the bar, and made as loud as the groove plays it,
/// each as far as its knob says.
pub fn groove(part: &mut [Note], k: &[i32; KNOBS], c: &Ctx) {
    let (_, late, loud) = FEELS[(k[0].max(0) as usize).min(FEELS.len() - 1)];
    let (timing, accents) = (share(k[1]), share(k[2]));
    for n in part {
        let step = round_to(n.at, STEP) / STEP;
        let of = (step % (c.bar / STEP).max(1) % 16) as usize;
        let to = (step * STEP) as f32 + f32::from(late[of]) / 100.0 * STEP as f32;
        n.at = (n.at as f32 + (to - n.at as f32) * timing).round().max(0.0) as u32;
        n.vel = times(n.vel, 1.0 + (f32::from(loud[of]) / 100.0 - 1.0) * accents);
    }
}

/// A command of this file done at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum More {
    /// A chord's lowest note over its highest, or its highest under its lowest.
    InvertUp,
    InvertDown,
    /// A step along the scale.
    KeyUp,
    KeyDown,
    /// Every note again an octave over or under it.
    OctaveOver,
    OctaveUnder,
    /// Notes twice on a key at a time lose one, and none runs into the next on its key.
    Tidy,
    /// Of what is chosen: each chord's highest note, its lowest, and every other start.
    Tops,
    Bass,
    EveryOther,
    /// Those that are muted, and half of them all picked by chance.
    Muted,
    Chance,
    /// Every note of the pattern on a key that a chosen one is on.
    SameKeys,
    /// Of what is chosen: those that start on a beat, and those that start between two.
    OnBeat,
    OffBeat,
}

/// Those that change notes, and those that choose among them.
pub const MORE: [(&str, More); 7] = [
    ("Invert up", More::InvertUp),
    ("Invert down", More::InvertDown),
    ("In key +1", More::KeyUp),
    ("In key -1", More::KeyDown),
    ("Octave over", More::OctaveOver),
    ("Octave under", More::OctaveUnder),
    ("Tidy", More::Tidy),
];
pub const CHOOSE: [(&str, More); 8] = [
    ("Top notes", More::Tops),
    ("Bass notes", More::Bass),
    ("Every other", More::EveryOther),
    ("Muted ones", More::Muted),
    ("Half, by chance", More::Chance),
    ("All on their keys", More::SameKeys),
    ("On the beat", More::OnBeat),
    ("Off the beat", More::OffBeat),
];

impl More {
    /// Whether it only chooses notes, and changes none.
    pub fn chooses(self) -> bool {
        !MORE.iter().any(|m| m.1 == self)
    }
}

/// Notes struck together, as ranges of `part`, which is in time order: each starts within `near` ticks of the
/// first of its chord.
fn struck(part: &[Note], near: u32) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, n) in part.iter().enumerate() {
        match out.last_mut() {
            Some(r) if n.at - part[r.start].at <= near => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// Runs `m` on the chosen notes, or all.
pub fn quick(m: More, notes: &[Note], sel: &[usize], c: &Ctx) -> Picked {
    // Together is within half a snap, and never as much as a step: a coarse snap makes no chord of a run.
    let near = (c.snap / 2).min(STEP / 2);
    if m.chooses() {
        return (notes.to_vec(), choose(m, notes, sel, near));
    }
    let (rest, mut part) = split(notes, sel);
    match m {
        More::InvertUp | More::InvertDown => {
            for chord in struck(&part, near).into_iter().filter(|r| r.len() > 1) {
                invert(&mut part[chord], m == More::InvertUp);
            }
        }
        More::KeyUp | More::KeyDown => {
            let by = if m == More::KeyUp { 1 } else { -1 };
            let to: Vec<u8> = part.iter().map(|n| along(n.pitch, by, c.root, c.scale)).collect();
            // At the keyboard's end a step would fold a note back an octave: there they all stay.
            if part.iter().zip(&to).all(|(n, to)| (i32::from(*to) - i32::from(n.pitch)) * by >= 0) {
                part.iter_mut().zip(to).for_each(|(n, to)| n.pitch = to);
            }
        }
        More::OctaveOver | More::OctaveUnder => {
            let by = if m == More::OctaveOver { 12 } else { -12 };
            // The notes are in time then key order: one already there is found by halving.
            let others = places(&rest);
            let there = |at: u32, key: u8| {
                part.binary_search_by_key(&(at, key), |n| (n.at, n.pitch)).is_ok() || others.contains(&(at, key))
            };
            let copy = |n: &Note| {
                let key = u8::try_from(i32::from(n.pitch) + by).ok().filter(|k| *k < 128)?;
                (!there(n.at, key)).then_some(Note { pitch: key, ..*n })
            };
            let copies: Vec<Note> = part.iter().filter_map(copy).collect();
            part.extend(copies);
        }
        More::Tidy => tidy(&mut part),
        More::Tops | More::Bass | More::EveryOther | More::Muted | More::Chance => {}
        More::SameKeys | More::OnBeat | More::OffBeat => {}
    }
    join(rest, part)
}

/// Where `notes` start and on which keys: what a copy must not be laid on.
pub fn places(notes: &[Note]) -> HashSet<(u32, u8)> {
    notes.iter().map(|n| (n.at, n.pitch)).collect()
}

/// Time put in or taken out at `from`, `len` ticks of it. Put in, the notes from there on start that much later;
/// taken out, the notes that start in it go and those after it come that much earlier.
pub fn space(notes: &[Note], from: u32, len: u32, insert: bool) -> Vec<Note> {
    let moved = |n: &Note| match (n.at >= from, insert) {
        (false, _) => Some(*n),
        (true, true) => Some(Note { at: n.at + len, ..*n }),
        (true, false) if n.at >= from + len => Some(Note { at: n.at - len, ..*n }),
        (true, false) => None,
    };
    notes.iter().filter_map(moved).collect()
}

/// The chord's lowest note goes up by octaves until it is its highest, or the other way; one that would leave
/// the keyboard or land on another stays.
fn invert(chord: &mut [Note], up: bool) {
    let keys = || chord.iter().map(|n| i32::from(n.pitch));
    let (lo, hi) = (keys().min().unwrap_or(0), keys().max().unwrap_or(0));
    let (from, past, by) = if up { (lo, hi, 12) } else { (hi, lo, -12) };
    let mut to = from + by;
    while (to - past) * by <= 0 {
        to += by;
    }
    if (0..128).contains(&to)
        && let Some(n) = chord.iter_mut().find(|n| i32::from(n.pitch) == from)
    {
        n.pitch = to as u8;
    }
}

/// Of notes that start together on a key the longest stays, and a note that runs into the next on its key ends
/// where that one starts.
fn tidy(part: &mut Vec<Note>) {
    // A slide on a key is no second note on it.
    let slides: Vec<Note> = part.extract_if(.., |n| n.carry).collect();
    part.sort_by_key(|n| (n.pitch, n.at, std::cmp::Reverse(n.len)));
    part.dedup_by_key(|n| (n.pitch, n.at));
    for i in 1..part.len() {
        let (a, b) = (part[i - 1], part[i]);
        if a.pitch == b.pitch && a.at + a.len > b.at {
            part[i - 1].len = b.at - a.at;
        }
    }
    part.extend(slides);
    part.sort_by_key(|n| (n.at, n.pitch));
}

/// The places in `notes` that `m` chooses among the chosen, or all.
fn choose(m: More, notes: &[Note], sel: &[usize], near: u32) -> Vec<usize> {
    let mut of: Vec<usize> = if sel.is_empty() {
        (0..notes.len()).collect()
    } else {
        sel.iter().copied().filter(|&i| i < notes.len()).collect()
    };
    of.sort_by_key(|&i| (notes[i].at, notes[i].pitch));
    let part: Vec<Note> = of.iter().map(|&i| notes[i]).collect();
    let chords = struck(&part, near);
    let mut out: Vec<usize> = match m {
        More::EveryOther => chords.into_iter().step_by(2).flatten().map(|k| of[k]).collect(),
        More::Muted => of.iter().copied().filter(|&i| notes[i].mute).collect(),
        // The same notes give the same half; asked again of that half, half of it.
        More::Chance => of.iter().copied().filter(|&i| dice(of.len() as i32, i, 9) < 0.5).collect(),
        More::SameKeys => {
            let mut keys = [false; 256];
            of.iter().for_each(|&i| keys[usize::from(notes[i].pitch)] = true);
            (0..notes.len()).filter(|&i| keys[usize::from(notes[i].pitch)]).collect()
        }
        // A start is on the beat it is nearest to within a quarter of the snap.
        More::OnBeat | More::OffBeat => {
            let slack = near / 2;
            let on = |i: &usize| (notes[*i].at + slack) % crate::create::PPQ <= slack * 2;
            of.iter().copied().filter(|i| on(i) == (m == More::OnBeat)).collect()
        }
        _ => {
            let pick = |r: Range<usize>| {
                let key = |k: &usize| part[*k].pitch;
                if m == More::Tops { r.max_by_key(key) } else { r.min_by_key(key) }
            };
            chords.into_iter().filter_map(pick).map(|k| of[k]).collect()
        }
    };
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::super::Tool;
    use super::*;
    use crate::create::PPQ;

    const C: Ctx = Ctx { snap: STEP, bar: PPQ * 4, len: PPQ * 4, root: 0, scale: 1, lane: 0, others: Vec::new() };

    fn n(at: u32, len: u32, pitch: u8) -> Note {
        Note::new(at, len, pitch, 100)
    }

    fn at(v: &[Note]) -> Vec<(u32, u32, u8)> {
        let mut v: Vec<_> = v.iter().map(|n| (n.at, n.len, n.pitch)).collect();
        v.sort_unstable();
        v
    }

    fn knobs(t: Tool, set: &[(&str, i32)], from: [i32; KNOBS]) -> [i32; KNOBS] {
        let mut k = from;
        for (name, v) in set {
            k[t.knobs().iter().position(|k| k.name == *name).expect("a knob of the tool")] = *v;
        }
        k
    }

    #[test]
    fn properties_read_a_note_and_change_only_what_is_turned() {
        let mut a = n(PPQ * 4 + STEP * 3 + 5, STEP * 2 + 7, 64);
        (a.vel, a.pan, a.fine, a.release, a.colour, a.slide) = (90, -20, 15, 30, 4, true);
        let b = Note { modulation: 9, chance: 50, ..n(PPQ * 5, STEP, 67) };
        let notes = [b, a];
        let own = props_start(&notes, &[], &C).expect("there are notes");
        assert_eq!(own, [2, 4, 5, 2, 7, 64, 90, -20, 0, 15, 100, 30, 4, 2, 0], "the earlier note's");
        let run = |set: &[(&str, i32)]| Tool::Props.run(&notes, &[], &knobs(Tool::Props, set, own), &C).0;
        assert_eq!(run(&[]), [a, b], "nothing turned, nothing changed");
        let moved = run(&[("Bar", 1), ("Tick", 0), ("Key", 60)]);
        assert_eq!(at(&moved), [(STEP * 3, STEP * 2 + 7, 60), (STEP * 3 + 19, STEP, 63)], "moved as one");
        let set =
            run(&[("Steps long", 4), ("And longer", 0), ("Velocity", 127), ("Pan", 63), ("Mod X", 127), ("Mod Y", 90)]);
        assert!(set.iter().all(|n| (n.len, n.vel, n.pan, n.modulation, n.mod_y) == (STEP * 4, 127, 63, 127, 90)));
        assert_eq!((set[1].chance, set[1].colour, set[0].fine), (50, 0, 15), "the rest are their own");
        let set = run(&[("Fine pitch", -100), ("Chance", 1), ("Release", 127), ("Colour", 16), ("Joins", 0)]);
        assert!(set.iter().all(|n| (n.fine, n.chance, n.release, n.colour, n.slide) == (-100, 1, 127, 16, false)));
        let set = run(&[("Joins", 1)]);
        assert!(set.iter().all(|n| n.carry && !n.slide), "slides now, and glide no more");
        let one = Tool::Props.run(&notes, &[0], &knobs(Tool::Props, &[("Key", 127)], props_of(&b, &C)), &C);
        assert_eq!((one.0[0], one.0[1].pitch, one.1), (a, 127, vec![1]), "only the chosen note");
        assert!(props_start(&[], &[], &C).is_none());
    }

    #[test]
    fn echoes_fade_climb_and_come_round_the_end() {
        let run = |set: &[(&str, i32)]| {
            Tool::Echo.run(&[n(0, 48, 60)], &[], &knobs(Tool::Echo, set, Tool::Echo.start()), &C).0
        };
        let v = run(&[]);
        assert_eq!(at(&v), [(0, 48, 60), (48, 48, 60), (96, 48, 60), (144, 48, 60)]);
        assert_eq!(v.iter().map(|n| n.vel).collect::<Vec<_>>(), [100, 65, 42, 27]);
        let v = run(&[("Times", 2), ("Keys up", 7), ("Length", 50), ("Side to side", 100), ("Step", 10)]);
        assert_eq!(at(&v), [(0, 48, 60), (192, 24, 67), (384, 24, 74)]);
        assert_eq!(v.iter().map(|n| n.pan).collect::<Vec<_>>(), [0, 63, -63]);
        let v = run(&[("Times", 2), ("Step", 10), ("Round the end", 1)]);
        assert_eq!(at(&v), [(0, 48, 60), (0, 48, 60), (192, 48, 60)], "the second comes round");
        assert_eq!(run(&[("Keys up", 12), ("Times", 8)]).len(), 6, "none past the top key");
        assert_eq!(run(&[("Fade", 90), ("Times", 8)]).len(), 3, "none too quiet to hear");
    }

    #[test]
    fn a_stretch_scales_time_from_the_first_note() {
        let notes = [n(100, 30, 60), n(148, 20, 62), n(196, 48, 64)];
        let run = |set: &[(&str, i32)]| {
            Tool::Stretch.run(&notes, &[], &knobs(Tool::Stretch, set, Tool::Stretch.start()), &C).0
        };
        assert_eq!(run(&[]), notes, "at its start it changes nothing");
        assert_eq!(at(&run(&[("Time", 200)])), [(100, 60, 60), (196, 40, 62), (292, 96, 64)]);
        assert_eq!(at(&run(&[("Time", 50), ("Lengths", 200)])), [(100, 30, 60), (124, 20, 62), (148, 48, 64)]);
        assert_eq!(at(&run(&[("Time", 50), ("To the snap", 1)])), [(96, 24, 60), (120, 24, 62), (144, 24, 64)]);
        let (v, sel) =
            Tool::Stretch.run(&notes, &[1, 2], &knobs(Tool::Stretch, &[("Time", 400)], Tool::Stretch.start()), &C);
        assert_eq!(
            (at(&v), sel),
            (vec![(100, 30, 60), (148, 80, 62), (340, 192, 64)], vec![1, 2]),
            "from the first chosen"
        );
    }

    #[test]
    fn harmony_adds_voices_in_the_key() {
        let notes = [n(0, 24, 60), n(24, 24, 64), n(48, 24, 125)];
        let run = |set: &[(&str, i32)]| {
            let k = knobs(Tool::Harmony, set, Tool::Harmony.start());
            Tool::Harmony.run(&notes, &[], &k, &C).0
        };
        // C major: a third over C is E, over E it is G.
        let v = run(&[]);
        assert_eq!(at(&v)[..4], [(0, 24, 60), (0, 24, 64), (24, 24, 64), (24, 24, 67)]);
        assert_eq!(v.iter().find(|n| n.pitch == 67).map(|n| n.vel), Some(80));
        assert_eq!(v.len(), 5, "the top note has no third on the keyboard");
        let triads = run(&[("Voices", 2)]);
        assert_eq!(at(&triads)[..3], [(0, 24, 60), (0, 24, 64), (0, 24, 67)], "thirds on thirds");
        assert_eq!(at(&run(&[("Add a", 2), ("Side", 1)]))[0], (0, 24, 53), "a fifth under C is F");
        let octaves = run(&[("Add a", 4)]);
        assert_eq!(at(&octaves), [(0, 24, 60), (0, 24, 72), (24, 24, 64), (24, 24, 76), (48, 24, 125)]);
        let chord = [n(0, 24, 60), n(0, 24, 64)];
        let k = knobs(Tool::Harmony, &[], Tool::Harmony.start());
        assert_eq!(
            at(&Tool::Harmony.run(&chord, &[], &k, &C).0),
            [(0, 24, 60), (0, 24, 64), (0, 24, 67)],
            "none twice"
        );
    }

    #[test]
    fn a_groove_moves_sixteenths_and_weighs_the_beats() {
        let notes: Vec<Note> = (0..8).map(|k| n(k * STEP + 2, STEP, 60)).collect();
        let run =
            |set: &[(&str, i32)]| Tool::Groove.run(&notes, &[], &knobs(Tool::Groove, set, Tool::Groove.start()), &C).0;
        let starts = |v: &[Note]| v.iter().map(|n| n.at).collect::<Vec<_>>();
        // Swing: every other sixteenth a third of a step late, the rest on the grid.
        assert_eq!(starts(&run(&[])), [0, 32, 48, 80, 96, 128, 144, 176]);
        assert_eq!(run(&[]).iter().map(|n| n.vel).collect::<Vec<_>>()[..4], [115, 80, 95, 80]);
        assert_eq!(starts(&run(&[("Timing", 0)])), starts(&notes), "no timing, only the accents");
        assert!(run(&[("Timing", 0), ("Accents", 0)]) == notes, "neither, nothing");
        assert_eq!(starts(&run(&[("Timing", 50)]))[..2], [1, 29], "half way there");
        let shuffle = FEEL_NAMES.iter().position(|f| *f == "Shuffle").unwrap() as i32;
        assert_eq!(starts(&run(&[("Groove", shuffle), ("Accents", 0)]))[..5], [0, 32, 64, 80, 96]);
        let pushed = FEEL_NAMES.iter().position(|f| *f == "Pushed").unwrap() as i32;
        assert_eq!(starts(&run(&[("Groove", pushed)]))[..3], [0, 23, 45], "early, and never before the start");
        assert!(FEELS.iter().all(|f| f.1[0] >= 0), "no groove starts before the bar");
    }

    #[test]
    fn even_hits_spread_turn_and_repeat() {
        let chord = [n(96, 10, 60), n(96, 10, 64), n(200, 10, 72)];
        let run = |set: &[(&str, i32)]| {
            let k = knobs(Tool::Euclid, set, Tool::Euclid.start());
            Tool::Euclid.run(&chord, &[], &k, &C).0
        };
        let steps = |v: &[Note]| {
            let mut s: Vec<u32> = v.iter().filter(|n| n.pitch == 60).map(|n| (n.at - 96) / STEP).collect();
            s.sort_unstable();
            s
        };
        let v = run(&[("Hits", 3), ("Steps", 8)]);
        assert_eq!(steps(&v), [0, 3, 6]);
        assert!(v.len() == 6 && v.iter().all(|n| n.len == STEP && n.pitch != 72), "the chord, in place of the notes");
        assert_eq!(steps(&run(&[("Hits", 3), ("Steps", 8), ("Turn", 1)])), [1, 4, 7]);
        assert_eq!(steps(&run(&[("Hits", 5), ("Steps", 8)])), [0, 2, 4, 5, 7]);
        assert_eq!(steps(&run(&[("Hits", 32), ("Steps", 4), ("Rounds", 2)])), [0, 1, 2, 3, 4, 5, 6, 7]);
        let v = run(&[("Hits", 2), ("Steps", 4), ("Accent", 100), ("Length", 50), ("Step", 9)]);
        let got: Vec<_> = v.iter().filter(|n| n.pitch == 60).map(|n| (n.at, n.len, n.vel)).collect();
        assert_eq!(got, [(96, 48, 100), (96 + 192, 48, 40)]);
    }

    #[test]
    fn chords_turn_over_and_notes_step_along_the_key() {
        let chord = [n(0, 24, 60), n(2, 24, 64), n(0, 24, 67), n(96, 24, 50)];
        let run = |m: More, notes: &[Note], sel: &[usize]| quick(m, notes, sel, &C);
        assert_eq!(at(&run(More::InvertUp, &chord, &[]).0), [(0, 24, 67), (0, 24, 72), (2, 24, 64), (96, 24, 50)]);
        assert_eq!(at(&run(More::InvertDown, &chord, &[]).0), [(0, 24, 55), (0, 24, 60), (2, 24, 64), (96, 24, 50)]);
        let wide = [n(0, 24, 48), n(0, 24, 72)];
        assert_eq!(at(&run(More::InvertUp, &wide, &[]).0), [(0, 24, 72), (0, 24, 84)], "over the top, not onto it");
        let top = [n(0, 24, 120), n(0, 24, 127)];
        assert_eq!(at(&run(More::InvertUp, &top, &[]).0), at(&top), "no key to go to");
        // C major: E up a step is F, C down a step is B.
        assert_eq!(at(&run(More::KeyUp, &chord, &[1]).0)[2], (2, 24, 65));
        assert_eq!(at(&run(More::KeyDown, &chord, &[0]).0)[0], (0, 24, 59));
        let (v, sel) = run(More::OctaveOver, &[n(0, 24, 60), n(0, 24, 72), n(0, 24, 120)], &[]);
        assert_eq!(at(&v), [(0, 24, 60), (0, 24, 72), (0, 24, 84), (0, 24, 120)], "none twice, none off the keys");
        assert_eq!(sel.len(), 4);
        assert_eq!(at(&run(More::OctaveUnder, &[n(0, 24, 5), n(9, 24, 60)], &[]).0)[1], (9, 24, 48));
    }

    #[test]
    fn the_keyboards_ends_coarse_snaps_far_notes_and_notes_not_chosen_are_minded() {
        // A note in bar 150 and eight bars long is later and longer than Properties' knobs go.
        let far = [n(PPQ * 4 * 149 + STEP, PPQ * 32 + 3, 60), n(PPQ * 4 * 150, 24, 64)];
        let own = props_start(&far, &[], &C).expect("there are notes");
        let run = |set: &[(&str, i32)]| Tool::Props.run(&far, &[], &knobs(Tool::Props, set, own), &C).0;
        assert_eq!(run(&[]), far);
        let longer = run(&[("And longer", 4)]);
        assert_eq!((longer[0].len, longer[0].at), (PPQ * 32 + 4, far[0].at), "a tick longer, not cut to the knob");
        let later = run(&[("Tick", 5)]);
        assert_eq!((later[0].at, later[1].at), (far[0].at + 5, far[1].at + 5), "five ticks on, in its own bar");
        // With a bar for the snap a run of quarters is still a run, and the beat is still the beat.
        let coarse = Ctx { snap: PPQ * 4, ..C };
        let line = [n(0, 24, 60), n(96, 24, 64), n(48, 24, 42), n(192, 24, 67)];
        assert_eq!(quick(More::OffBeat, &line, &[], &coarse).1, [2]);
        assert_eq!(quick(More::Tops, &line, &[], &coarse).1.len(), 4, "each is its own top");
        // A step along the key that has no key to go to moves none of them.
        let top = [n(0, 24, 120), n(0, 24, 127)];
        assert_eq!(at(&quick(More::KeyUp, &top, &[], &C).0), at(&top));
        let low = [n(0, 24, 0), n(0, 24, 4)];
        assert_eq!(at(&quick(More::KeyDown, &low, &[], &C).0), at(&low));
        assert_eq!(at(&quick(More::KeyUp, &low, &[], &C).0), [(0, 24, 2), (0, 24, 5)]);
        // A copy is not laid on a note that is there and not chosen.
        let pair = [n(0, 24, 60), n(0, 24, 72), n(0, 24, 64)];
        assert_eq!(quick(More::OctaveOver, &pair, &[0], &C).0.len(), 3);
        assert_eq!(quick(More::OctaveOver, &pair, &[2], &C).0.len(), 4);
        let third = knobs(Tool::Harmony, &[], Tool::Harmony.start());
        assert_eq!(Tool::Harmony.run(&pair, &[0], &third, &C).0.len(), 3, "the third over C is there already");
        assert_eq!(Tool::Harmony.run(&pair, &[2], &third, &C).0.len(), 4);
    }

    #[test]
    fn the_ready_made_fades_and_swells_go_the_way_their_names_say() {
        let by_name = |tool: Tool, name: &str, notes: &[Note]| {
            let i = tool.presets().iter().position(|p| p.0 == name).expect("it is there");
            let mut out = tool.run(notes, &[], &tool.preset(i).expect("it is there"), &C).0;
            out.sort_by_key(|n| n.at);
            out.iter().map(|n| i32::from(n.vel)).collect::<Vec<_>>()
        };
        let long = [Note::new(0, PPQ, 60, 100)];
        let dying = by_name(Tool::Chop, "Stutter dying away", &long);
        assert!(dying.first() > dying.last(), "{dying:?}");
        let rising = by_name(Tool::Chop, "Roll rising", &long);
        assert!(rising.first() < rising.last(), "{rising:?}");
        let line: Vec<Note> = (0..5).map(|k| Note::new(k * PPQ, STEP, 60, 80)).collect();
        let swell = by_name(Tool::Levels, "Late swell", &line);
        assert!(swell[4] > swell[0] && swell[2] * 2 < swell[0] + swell[4], "most of the rise is late: {swell:?}");
    }

    #[test]
    fn space_is_put_in_and_taken_out() {
        let notes = [n(0, 500, 60), n(96, 24, 62), n(100, 24, 64), n(192, 24, 65)];
        assert_eq!(at(&space(&notes, 96, 96, true)), [(0, 500, 60), (192, 24, 62), (196, 24, 64), (288, 24, 65)]);
        assert_eq!(
            at(&space(&notes, 96, 96, false)),
            [(0, 500, 60), (96, 24, 65)],
            "one that starts before stays whole"
        );
        assert_eq!(space(&notes, 600, 96, false), notes, "past the last note there is nothing to move");
    }

    /// Each command on ten thousand notes, a dense MIDI file's worth.
    #[test]
    #[ignore = "a measurement"]
    fn more_speed() {
        let notes: Vec<Note> = (0..10_000u32).map(|i| n(i / 3 * 12, 24, (30 + i % 60) as u8)).collect();
        for (name, m) in MORE.iter().chain(&CHOOSE) {
            let from = std::time::Instant::now();
            for _ in 0..20 {
                std::hint::black_box(quick(*m, &notes, &[], &C));
            }
            eprintln!("{name}: {:.2} ms over 10000 notes", from.elapsed().as_secs_f64() * 50.0);
        }
        let from = std::time::Instant::now();
        for _ in 0..20 {
            std::hint::black_box(space(&notes, 4_000, 96, false));
        }
        eprintln!("Delete space: {:.2} ms over 10000 notes", from.elapsed().as_secs_f64() * 50.0);
    }

    #[test]
    fn tidying_drops_doubles_and_ends_overlaps() {
        let notes = [n(0, 100, 60), n(0, 30, 60), n(50, 100, 60), n(50, 10, 62), n(10, 500, 64)];
        let (v, _) = quick(More::Tidy, &notes, &[], &C);
        assert_eq!(at(&v), [(0, 50, 60), (10, 500, 64), (50, 10, 62), (50, 100, 60)]);
        let (v, sel) = quick(More::Tidy, &notes, &[1, 2], &C);
        assert_eq!((v.len(), sel), (5, vec![3, 4]), "the chosen ones only: nothing to drop among them");
        assert_eq!(v[3].len, 30);
    }

    #[test]
    fn the_top_the_bass_and_every_other_start_are_chosen() {
        let notes = [n(0, 24, 60), n(48, 24, 62), n(2, 24, 67), n(0, 24, 64), n(48, 24, 55), n(96, 24, 70)];
        let chosen = |m: More, sel: &[usize]| {
            let (v, got) = quick(m, &notes, sel, &C);
            assert_eq!(v, notes, "no note is changed or moved");
            got
        };
        assert_eq!(chosen(More::Tops, &[]), [1, 2, 5]);
        assert_eq!(chosen(More::Bass, &[]), [0, 4, 5]);
        assert_eq!(chosen(More::EveryOther, &[]), [0, 2, 3, 5]);
        assert_eq!(chosen(More::Tops, &[0, 3, 4]), [3, 4], "among the chosen");
        assert!(chosen(More::Bass, &[99]).is_empty());
        assert!(chosen(More::Muted, &[]).is_empty(), "none is muted");
        let many: Vec<Note> = (0..200).map(|k| Note { mute: k % 5 == 0, ..n(k * 24, 24, 60) }).collect();
        let (_, muted) = quick(More::Muted, &many, &[], &C);
        assert_eq!((muted.len(), muted[1]), (40, 5));
        let (_, half) = quick(More::Chance, &many, &[], &C);
        assert!((70..130).contains(&half.len()) && half.windows(2).all(|w| w[0] < w[1]), "{}", half.len());
        assert_eq!(quick(More::Chance, &many, &[], &C).1, half, "the same half each time");
        let (_, quarter) = quick(More::Chance, &many, &half, &C);
        assert!(quarter.len() < half.len() && quarter.iter().all(|i| half.contains(i)), "half of the half");
        assert!(MORE.iter().all(|m| !m.1.chooses()) && CHOOSE.iter().all(|m| m.1.chooses()));
    }

    #[test]
    fn a_drum_is_chosen_throughout_by_one_of_its_hits_and_hits_by_where_they_fall() {
        // A kick on each beat, hats on the half beats (one of them early), a clap on two and four.
        let mut notes: Vec<Note> = (0..4).map(|b| n(b * PPQ, 24, 36)).collect();
        notes.extend((0..4).map(|b| n(b * PPQ + 48, 24, 42)));
        notes[6].at -= 5;
        notes.extend([n(PPQ - 4, 24, 39), n(PPQ * 3 + 6, 24, 39)]);
        let chosen = |m: More, sel: &[usize]| {
            let (v, got) = quick(m, &notes, sel, &C);
            assert_eq!(v, notes, "no note is changed or moved");
            got
        };
        assert_eq!(chosen(More::SameKeys, &[5]), [4, 5, 6, 7], "one hat chooses them all");
        assert_eq!(chosen(More::SameKeys, &[0, 9]), [0, 1, 2, 3, 8, 9]);
        assert_eq!(chosen(More::SameKeys, &[]).len(), notes.len());
        assert_eq!(chosen(More::OnBeat, &[]), [0, 1, 2, 3, 8, 9], "a hit a little off its beat is still on it");
        assert_eq!(chosen(More::OffBeat, &[]), [4, 5, 6, 7]);
        assert_eq!(chosen(More::OffBeat, &[0, 4, 8]), [4], "among the chosen");
        let free = Ctx { snap: 1, ..C };
        assert_eq!(quick(More::OnBeat, &notes, &[], &free).1, [0, 1, 2, 3], "with no snap, on it to the tick");
    }
}
