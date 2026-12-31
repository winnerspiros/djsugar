//! What the piano roll does to notes: the quick commands (quantize, legato, glue, transpose) and the tools with
//! knobs (strum, arpeggiate, chop, flam). Each takes the notes and which of them are chosen, and
//! gives the notes back with which are chosen after; no choice means all of them.

use super::pianoroll_chords::nearest;
use crate::create::{NAMES, Note, STEP};

mod ideas;
mod more;
pub mod presets;
pub use ideas::{Around, fitted, run as suggested};
pub use more::{CHOOSE, HUES, MORE, More, props_start, space};

/// What the tools know of the song.
#[derive(Clone, Debug)]
pub struct Ctx {
    /// Ticks to a snap, a bar, and the pattern.
    pub snap: u32,
    pub bar: u32,
    pub len: u32,
    pub root: u8,
    pub scale: usize,
    /// The lane shown, of [`super::pianoroll::LANES`]: what LEVELS and LFO work on.
    pub lane: usize,
    /// Where the notes of the pattern's other channels start, in order: what QUANTIZE can follow.
    pub others: Vec<u32>,
}

/// Notes and the places in them of the chosen ones, in order.
pub type Picked = (Vec<Note>, Vec<usize>);

/// A command done at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    Quantize,
    Starts,
    Legato,
    Chop,
    Glue,
    Short,
    Flip,
    Double,
    Half,
    Up(i8),
    ToScale,
    Mute,
    /// Glides in from the note before; or, not heard itself, slides those sounding to its key.
    Slide,
    Carry,
    More(More),
}

impl Quick {
    /// Whether it only chooses notes, and changes none.
    pub fn chooses(self) -> bool {
        matches!(self, Quick::More(m) if m.chooses())
    }
}

pub const QUICK: [(&str, Quick); 17] = [
    ("Quantize", Quick::Quantize),
    ("Starts", Quick::Starts),
    ("Legato", Quick::Legato),
    ("Chop", Quick::Chop),
    ("Glue", Quick::Glue),
    ("Short", Quick::Short),
    ("Reverse", Quick::Flip),
    ("Longer", Quick::Double),
    ("Shorter", Quick::Half),
    ("-Oct", Quick::Up(-12)),
    ("-1", Quick::Up(-1)),
    ("+1", Quick::Up(1)),
    ("+Oct", Quick::Up(12)),
    ("Fit scale", Quick::ToScale),
    ("Mute", Quick::Mute),
    ("Slide", Quick::Carry),
    ("Glide", Quick::Slide),
];

/// A tool with knobs, its changes heard and seen as they turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Quantize,
    Chop,
    Strum,
    Arp,
    Flam,
    Claw,
    Joins,
    Limit,
    Flip,
    Random,
    Levels,
    Lfo,
    Riff,
    Props,
    Echo,
    Euclid,
    Stretch,
    Harmony,
    Chords,
    Melody,
    Bass,
    Voices,
    Groove,
}

/// How a knob's value reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Say {
    Percent,
    Int,
    Ticks,
    Key,
    List(&'static [&'static str]),
}

/// One knob of a tool: its name, its ends, where it starts and how it reads. All turn in whole numbers.
#[derive(Clone, Copy, Debug)]
pub struct Knob {
    pub name: &'static str,
    pub lo: i32,
    pub hi: i32,
    pub start: i32,
    pub say: Say,
}

const fn pc(name: &'static str, lo: i32, hi: i32, start: i32) -> Knob {
    Knob { name, lo, hi, start, say: Say::Percent }
}

const fn int(name: &'static str, lo: i32, hi: i32, start: i32) -> Knob {
    Knob { name, lo, hi, start, say: Say::Int }
}

const fn list(name: &'static str, of: &'static [&'static str], start: i32) -> Knob {
    Knob { name, lo: 0, hi: of.len() as i32 - 1, start, say: Say::List(of) }
}

const OFF_ON: &[&str] = &["Off", "On"];
/// Times to a step of a tool, and their ticks; the first is the roll's own snap.
const RATES: &[&str] = &["Snap", "1/64", "1/32T", "1/32", "1/16T", "1/16", "1/8T", "1/8", "1/4T", "1/4", "1/2", "Bar"];
const RATE_TICKS: [u32; 12] = [0, 6, 8, 12, 16, 24, 32, 48, 64, 96, 192, 384];
const RHYTHMS: &[&str] = &["Even", "Gallop", "Dotted", "Rushing", "Slowing", "Off beat"];
const ORDERS: &[&str] = &["Up", "Down", "Up down", "Down up", "Out in", "Random", "Chord"];
const STRUMS: &[&str] = &["Up", "Down", "In turns"];
const SIDES: &[&str] = &["Before", "After"];
const LIMITS: &[&str] = &["Octave", "Edge", "Remove"];
const FOLLOWS: &[&str] = &["Grid", "Channels"];
const FITS: &[&str] = &["Off", "Nearest", "Down", "Up"];
const SHAPES: &[&str] = &["Sine", "Triangle", "Saw up", "Saw down", "Square", "Steps"];

/// The most knobs a tool has.
pub const KNOBS: usize = 15;

impl Tool {
    pub const ALL: [Tool; 23] = [
        Tool::Quantize,
        Tool::Chop,
        Tool::Strum,
        Tool::Arp,
        Tool::Flam,
        Tool::Claw,
        Tool::Joins,
        Tool::Limit,
        Tool::Flip,
        Tool::Random,
        Tool::Levels,
        Tool::Lfo,
        Tool::Riff,
        Tool::Props,
        Tool::Echo,
        Tool::Euclid,
        Tool::Stretch,
        Tool::Harmony,
        Tool::Chords,
        Tool::Melody,
        Tool::Bass,
        Tool::Voices,
        Tool::Groove,
    ];

    /// The knob that says which idea of many is given, of the tools that have one.
    pub fn idea_knob(self) -> Option<usize> {
        self.knobs().iter().position(|k| matches!(k.name, "Idea" | "Roll"))
    }

    /// Whether it suggests notes that fit what the song plays.
    pub fn suggests(self) -> bool {
        matches!(self, Tool::Chords | Tool::Melody | Tool::Bass | Tool::Voices)
    }

    /// Whether what it makes is new and stands beside what was there; so it needs no notes to begin with.
    pub fn adds(self) -> bool {
        self == Tool::Riff || self.suggests()
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::Quantize => "Quantize",
            Tool::Chop => "Chop",
            Tool::Strum => "Strum",
            Tool::Arp => "Arpeggio",
            Tool::Flam => "Flam",
            Tool::Claw => "Claw",
            Tool::Joins => "Joins",
            Tool::Limit => "Limit",
            Tool::Flip => "Flip",
            Tool::Random => "Random",
            Tool::Levels => "Levels",
            Tool::Lfo => "LFO",
            Tool::Riff => "Riff maker",
            Tool::Props => "Properties",
            Tool::Echo => "Echo",
            Tool::Euclid => "Even hits",
            Tool::Stretch => "Stretch",
            Tool::Harmony => "Harmony",
            Tool::Chords => "Chords",
            Tool::Melody => "Melody",
            Tool::Bass => "Bass line",
            Tool::Voices => "Voices",
            Tool::Groove => "Groove",
        }
    }

    pub fn knobs(self) -> &'static [Knob] {
        const KEY: Say = Say::Key;
        const QUANTIZE: &[Knob] = &[
            list("Grid", RATES, 0),
            pc("Starts", 0, 100, 100),
            pc("Lengths", 0, 100, 0),
            pc("Swing", 0, 100, 0),
            pc("Reach", 5, 100, 100),
            pc("Ends", 0, 100, 0),
            list("Follow", FOLLOWS, 0),
        ];
        const CHOP: &[Knob] = &[
            list("Step", RATES, 0),
            list("Rhythm", RHYTHMS, 0),
            pc("Gate", 10, 100, 100),
            pc("Fade", -100, 100, 0),
            list("From bar", OFF_ON, 0),
        ];
        const STRUM: &[Knob] = &[
            Knob { name: "Time", lo: 0, hi: 48, start: 5, say: Say::Ticks },
            list("Way", STRUMS, 0),
            pc("Curve", -100, 100, 0),
            pc("Velocity", -100, 100, 0),
            list("Keep ends", OFF_ON, 1),
        ];
        const ARP: &[Knob] = &[
            list("Step", RATES, 5),
            list("Order", ORDERS, 0),
            int("Octaves", 1, 4, 1),
            pc("Gate", 5, 150, 90),
            int("Repeat", 1, 4, 1),
            pc("Accent", 0, 100, 0),
            list("Rhythm", RHYTHMS, 0),
            pc("Rests", 0, 90, 0),
        ];
        const FLAM: &[Knob] = &[
            Knob { name: "Time", lo: 1, hi: 24, start: 4, say: Say::Ticks },
            list("Side", SIDES, 0),
            int("Hits", 1, 4, 1),
            pc("Velocity", 5, 100, 60),
        ];
        const CLAW: &[Knob] =
            &[list("Period", RATES, 9), pc("Cut", 0, 75, 25), list("Fill gap", OFF_ON, 0), pc("Bend", -100, 100, 0)];
        const JOINS: &[Knob] = &[pc("Length", 5, 120, 100), list("Last note", OFF_ON, 0)];
        const LIMIT: &[Knob] = &[
            Knob { name: "Lowest", lo: 0, hi: 127, start: 48, say: KEY },
            Knob { name: "Highest", lo: 0, hi: 127, start: 72, say: KEY },
            list("Past it", LIMITS, 0),
            int("Transpose", -24, 24, 0),
            list("Scale", FITS, 0),
        ];
        const FLIP: &[Knob] = &[list("Time", OFF_ON, 1), list("Pitch", OFF_ON, 0), list("Keep starts", OFF_ON, 0)];
        const RANDOM: &[Knob] = &[
            pc("Velocity", 0, 100, 25),
            pc("Time", 0, 100, 0),
            pc("Length", 0, 100, 0),
            pc("Pan", 0, 100, 0),
            pc("Fine pitch", 0, 100, 0),
            pc("Mod X", 0, 100, 0),
            int("Octaves", 0, 2, 0),
            int("Roll", 1, 99, 1),
            pc("Mod Y", 0, 100, 0),
        ];
        const LEVELS: &[Knob] =
            &[pc("From", 0, 200, 100), pc("To", 0, 200, 100), pc("Offset", -100, 100, 0), pc("Curve", -100, 100, 0)];
        const LFO: &[Knob] = &[
            list("Shape", SHAPES, 0),
            list("Period", RATES, 11),
            pc("Middle", 0, 100, 50),
            pc("Depth", -100, 100, 50),
            pc("Phase", 0, 100, 0),
            pc("End depth", 0, 100, 100),
        ];
        const RIFF: &[Knob] = &[
            int("Bars", 1, 8, 2),
            pc("Busy", 10, 100, 60),
            pc("Leaps", 0, 100, 30),
            int("Octave", 1, 8, 5),
            int("Range", 1, 3, 1),
            int("Stack", 1, 4, 1),
            pc("Answer", 0, 100, 60),
            int("Roll", 1, 99, 1),
        ];
        match self {
            Tool::Quantize => QUANTIZE,
            Tool::Chop => CHOP,
            Tool::Strum => STRUM,
            Tool::Arp => ARP,
            Tool::Flam => FLAM,
            Tool::Claw => CLAW,
            Tool::Joins => JOINS,
            Tool::Limit => LIMIT,
            Tool::Flip => FLIP,
            Tool::Random => RANDOM,
            Tool::Levels => LEVELS,
            Tool::Lfo => LFO,
            Tool::Riff => RIFF,
            Tool::Props => more::PROPS,
            Tool::Echo => more::ECHO,
            Tool::Euclid => more::EUCLID,
            Tool::Stretch => more::STRETCH,
            Tool::Harmony => more::HARMONY,
            Tool::Chords => ideas::CHORDS,
            Tool::Melody => ideas::MELODY,
            Tool::Bass => ideas::BASS,
            Tool::Voices => ideas::VOICES,
            Tool::Groove => more::GROOVE,
        }
    }

    /// Where its knobs start.
    pub fn start(self) -> [i32; KNOBS] {
        let mut out = [0; KNOBS];
        for (o, k) in out.iter_mut().zip(self.knobs()) {
            *o = k.start;
        }
        out
    }

    /// The notes as the tool with knobs at `k` leaves them; one that [`Tool::suggests`] hears these alone, and by
    /// [`suggested`] the other channels too.
    pub fn run(self, notes: &[Note], sel: &[usize], k: &[i32; KNOBS], c: &Ctx) -> Picked {
        let (rest, mut part) = split(notes, sel);
        // What is made of chords and lengths leaves slides as they are: they are no notes of a chord.
        let made = [Tool::Chop, Tool::Strum, Tool::Arp, Tool::Flam, Tool::Joins, Tool::Echo, Tool::Euclid];
        let slides: Vec<Note> = part.extract_if(.., |n| made.contains(&self) && n.carry).collect();
        match self {
            Tool::Quantize => quantize(&mut part, k, c),
            Tool::Chop => part = chop(&part, k, c),
            Tool::Strum => strum(&mut part, k),
            Tool::Arp => part = arp(&part, k, c),
            Tool::Flam => part = flam(&part, k),
            Tool::Claw => claw(&mut part, k, c),
            Tool::Joins => joins(&mut part, share(k[0]), k[1] > 0, c.len),
            Tool::Limit => limit(&mut part, k, c),
            Tool::Flip => flip(&mut part, k[0] > 0, k[1] > 0, k[2] > 0),
            Tool::Random => random(&mut part, k),
            Tool::Levels => levels(&mut part, k, c.lane),
            Tool::Lfo => lfo(&mut part, k, c),
            Tool::Riff => part = riff(k, c),
            Tool::Props => more::props(&mut part, k, c),
            Tool::Echo => part = more::echo(&part, k, c),
            Tool::Euclid => part = more::euclid(&part, k, c),
            Tool::Stretch => more::stretch(&mut part, k, c),
            Tool::Harmony => {
                let was = part.len();
                more::harmony(&mut part, k, c);
                // A voice is not laid on a note that was not chosen.
                let (there, added) = (more::places(&rest), part.split_off(was));
                part.extend(added.into_iter().filter(|n| !there.contains(&(n.at, n.pitch))));
            }
            Tool::Chords | Tool::Melody | Tool::Bass | Tool::Voices => {
                return ideas::run(self, notes, sel, k, c, &Around::default());
            }
            Tool::Groove => more::groove(&mut part, k, c),
        }
        part.extend(slides);
        // A riff is new: what was there stays beside it.
        join(if self == Tool::Riff { notes.to_vec() } else { rest }, part)
    }
}

impl Knob {
    /// Its value as written, into `out`.
    pub fn write(&self, v: i32, out: &mut String) {
        use std::fmt::Write as _;
        out.clear();
        let _ = match self.say {
            Say::Percent => write!(out, "{v}%"),
            Say::Int => write!(out, "{v}"),
            Say::Ticks => write!(out, "{v} tk"),
            Say::Key => write!(out, "{}{}", NAMES[(v % 12) as usize], v / 12 - 1),
            Say::List(of) => write!(out, "{}", of[(v.max(0) as usize).min(of.len() - 1)]),
        };
    }
}

/// Runs `q` on the chosen notes.
pub fn quick(q: Quick, notes: &[Note], sel: &[usize], c: &Ctx) -> Picked {
    let (rest, mut part) = split(notes, sel);
    let grid = c.snap.max(1);
    // Slides are no notes to cut, join or hold others up to.
    let slides = matches!(q, Quick::Legato | Quick::Chop | Quick::Glue);
    let slides: Vec<Note> = part.extract_if(.., |n| slides && n.carry).collect();
    match q {
        Quick::Quantize | Quick::Starts => {
            for n in &mut part {
                n.at = round_to(n.at, grid);
                if q == Quick::Quantize {
                    n.len = round_to(n.len, grid).max(grid);
                }
            }
        }
        Quick::Legato => joins(&mut part, 1.0, false, c.len),
        Quick::Chop => part = cut_up(&part, |n| pieces(n.len, &[grid])),
        Quick::Glue => glue(&mut part, grid / 2),
        Quick::Short => part.iter_mut().for_each(|n| n.len = grid),
        Quick::Flip => flip(&mut part, true, false, false),
        Quick::Double | Quick::Half => stretch(&mut part, q == Quick::Double),
        Quick::Up(by) => {
            // A chord keeps its shape: it stops where its first note meets the keyboard's end.
            let (lo, hi) = part.iter().fold((127, 0), |(lo, hi), n| (n.pitch.min(lo), n.pitch.max(hi)));
            let by = i32::from(by).clamp(-i32::from(lo), 127 - i32::from(hi));
            part.iter_mut().for_each(|n| n.pitch = (i32::from(n.pitch) + by).clamp(0, 127) as u8);
        }
        Quick::ToScale => part.iter_mut().for_each(|n| n.pitch = nearest(n.pitch, c.root, c.scale)),
        Quick::Mute => {
            let on = part.iter().any(|n| !n.mute);
            part.iter_mut().for_each(|n| n.mute = on);
        }
        Quick::Slide => {
            let on = part.iter().any(|n| !n.slide);
            part.iter_mut().for_each(|n| (n.slide, n.carry) = (on, n.carry && !on));
        }
        Quick::Carry => {
            let on = part.iter().any(|n| !n.carry);
            part.iter_mut().for_each(|n| (n.carry, n.slide) = (on, n.slide && !on));
        }
        Quick::More(m) => return more::quick(m, notes, sel, c),
    }
    part.extend(slides);
    join(rest, part)
}

/// The notes not chosen and the chosen ones (all when none is), each in time then pitch order.
fn split(notes: &[Note], sel: &[usize]) -> (Vec<Note>, Vec<Note>) {
    let mut part: Vec<Note> =
        if sel.is_empty() { notes.to_vec() } else { sel.iter().filter_map(|&i| notes.get(i).copied()).collect() };
    part.sort_by_key(|n| (n.at, n.pitch));
    let mut chosen = vec![sel.is_empty(); notes.len()];
    sel.iter().filter(|&&i| i < notes.len()).for_each(|&i| chosen[i] = true);
    (notes.iter().zip(chosen).filter(|(_, c)| !c).map(|(n, _)| *n).collect(), part)
}

fn join(mut rest: Vec<Note>, part: Vec<Note>) -> Picked {
    let from = rest.len();
    rest.extend(part);
    let sel = (from..rest.len()).collect();
    (rest, sel)
}

fn share(k: i32) -> f32 {
    k as f32 / 100.0
}

fn round_to(t: u32, grid: u32) -> u32 {
    (t + grid / 2) / grid * grid
}

fn rate(k: i32, c: &Ctx) -> u32 {
    match k.clamp(0, 11) {
        0 => c.snap.max(1),
        11 => c.bar.max(1),
        k => RATE_TICKS[k as usize],
    }
}

fn times(v: u8, by: f32) -> u8 {
    (f32::from(v) * by).round().clamp(1.0, 127.0) as u8
}

/// A repeatable random number, 0 to 1, for note `i` and purpose `what` of roll `seed`.
fn dice(seed: i32, i: usize, what: u32) -> f32 {
    let mut x = (seed as u32).wrapping_mul(0x9E37_79B9) ^ (i as u32).wrapping_mul(0x85EB_CA6B) ^ what << 24;
    x = (x ^ x >> 16).wrapping_mul(0x7FEB_352D);
    x = (x ^ x >> 15).wrapping_mul(0x846C_A68B);
    ((x ^ x >> 16) >> 8) as f32 / (1 << 24) as f32
}

/// Notes that start together, as ranges of `notes`, which are in time order.
fn chords(notes: &[Note]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, n) in notes.iter().enumerate() {
        match out.last_mut() {
            Some(r) if notes[r.start].at == n.at => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// Starts, lengths and ends drawn a share of the way to the grid, every other step of it late by the swing, or to
/// where the other channels' notes start; notes further from there than the reach stay where they were played.
fn quantize(part: &mut [Note], k: &[i32; KNOBS], c: &Ctx) {
    let grid = rate(k[0], c);
    let (starts, lengths, ends, follow) = (share(k[1]), share(k[2]), share(k[5]), k[6] > 0);
    let reach = (share(k[4]) * grid as f32 * 0.5).max(0.5);
    let late = |step: u32| if step % 2 == 1 { grid as f32 * 0.5 * share(k[3]) } else { 0.0 };
    let near = |a: &f32, b: &f32, t: f32| (a - t).abs().total_cmp(&(b - t).abs());
    let to = |t: u32| {
        let at = t as f32;
        let to = if follow {
            let after = c.others.partition_point(|&o| o < t);
            let sides = [after.checked_sub(1), Some(after)].into_iter().flatten();
            sides.filter_map(|i| c.others.get(i)).map(|&o| o as f32).min_by(|a, b| near(a, b, at))
        } else {
            // The nearest step as swung, of the one under it and its neighbours.
            let under = t / grid;
            (under.saturating_sub(1)..=under + 1).map(|s| (s * grid) as f32 + late(s)).min_by(|a, b| near(a, b, at))
        };
        // Past the last step of the grid there is always another; what the others play can be bars away.
        to.filter(|to| (to - at).abs() <= reach || k[4] == 100 && !follow).unwrap_or(at)
    };
    for n in part {
        let end = n.at + n.len;
        n.at = (n.at as f32 + (to(n.at) - n.at as f32) * starts).round() as u32;
        let len = round_to(n.len, grid).max(grid) as f32;
        n.len = (n.len as f32 + (len - n.len as f32) * lengths).round().max(1.0) as u32;
        if ends > 0.0 {
            // An end drawn onto the start goes on to the step after it.
            let (was, on) = ((n.at + n.len) as f32, to(end));
            let on = if on <= n.at as f32 { (n.at + grid) as f32 } else { on };
            n.len = ((was + (on - was) * ends).round() as u32).saturating_sub(n.at).max(1);
        }
    }
}

/// Lengths of the pieces a note `len` long is cut into by `steps` over and over.
fn pieces(len: u32, steps: &[u32]) -> Vec<u32> {
    let (mut out, mut at) = (Vec::new(), 0);
    for s in steps.iter().cycle() {
        if at >= len {
            break;
        }
        out.push((*s).max(1).min(len - at));
        at += (*s).max(1);
    }
    out
}

fn cut_up(part: &[Note], by: impl Fn(&Note) -> Vec<u32>) -> Vec<Note> {
    let mut out = Vec::with_capacity(part.len() * 4);
    for n in part {
        let mut at = n.at;
        for (i, len) in by(n).into_iter().enumerate() {
            // Only the first piece slides in from the note before.
            out.push(Note { at, len, slide: n.slide && i == 0, ..*n });
            at += len;
        }
    }
    out
}

/// The lengths a rhythm of [`RHYTHMS`] goes round in, `s` ticks to a step. In the off beat one every other is a rest.
fn rhythm(k: i32, s: u32) -> Vec<u32> {
    match k {
        1 => vec![s, (s / 2).max(1), (s / 2).max(1)],
        2 => vec![(s * 3 / 2).max(1), (s * 3 / 2).max(1), s],
        3 | 4 => {
            // Each piece shorter than the last down to a quarter of the step, or the other way.
            let mut v: Vec<u32> = (0..8).map(|i| (s * (8 - i) / 6).max(s / 4).max(1)).collect();
            if k == 4 {
                v.reverse();
            }
            v
        }
        _ => vec![s.max(1)],
    }
}

fn chop(part: &[Note], k: &[i32; KNOBS], c: &Ctx) -> Vec<Note> {
    let s = rate(k[0], c);
    let (gate, fade) = (share(k[2]), share(k[3]));
    let steps = rhythm(k[1], s);
    let mut out = Vec::new();
    for n in part {
        // The rhythm repeats from the note's own start, or from the bar.
        let whole: u32 = steps.iter().sum();
        let before = if k[4] > 0 { n.at % whole } else { 0 };
        let mut at = 0;
        let cuts = pieces(n.len + before, &steps);
        let count = cuts.len().max(2) as f32 - 1.0;
        for (i, len) in cuts.iter().enumerate() {
            let (from, to) = (at.max(before), at + len);
            at = to;
            if to <= from || (k[1] == 5 && i % 2 == 0) {
                continue;
            }
            // Fading out for a fall below nothing, fading in for a rise.
            let along = i as f32 / count;
            let level = if fade >= 0.0 { 1.0 - fade * along } else { 1.0 + fade * (1.0 - along) };
            out.push(Note {
                at: n.at + from - before,
                len: (((to - from) as f32 * gate) as u32).max(1),
                vel: times(n.vel, level),
                slide: n.slide && i == 0,
                ..*n
            });
        }
    }
    out
}

fn strum(part: &mut [Note], k: &[i32; KNOBS]) {
    let bend = 2.0f32.powf(-share(k[2]) * 1.5);
    for (turn, r) in chords(part).into_iter().enumerate() {
        let last = r.len() - 1;
        if last == 0 {
            continue;
        }
        let down = k[1] == 1 || (k[1] == 2 && turn % 2 == 1);
        for (i, n) in part[r].iter_mut().enumerate() {
            let order = if down { last - i } else { i } as f32 / last as f32;
            let by = (order.powf(bend) * last as f32 * k[0] as f32).round() as u32;
            n.at += by;
            if k[4] > 0 {
                n.len = n.len.saturating_sub(by).max(1);
            }
            n.vel = times(n.vel, 1.0 + share(k[3]) * order);
        }
    }
}

/// Each chord played a note at a time over its length.
fn arp(part: &[Note], k: &[i32; KNOBS], c: &Ctx) -> Vec<Note> {
    let steps = rhythm(k[6], rate(k[0], c));
    let (octaves, repeat) = (k[2].clamp(1, 4) as u8, k[4].max(1) as usize);
    let mut out = Vec::new();
    for r in chords(part) {
        let chord = &part[r];
        let end = chord.iter().map(|n| n.at + n.len).max().unwrap_or(0);
        let mut run: Vec<Note> = (0..octaves)
            .flat_map(|o| chord.iter().map(move |n| (n, o)))
            .filter(|(n, o)| n.pitch + o * 12 < 128)
            .map(|(n, o)| Note { pitch: n.pitch + o * 12, ..*n })
            .collect();
        run.sort_by_key(|n| n.pitch);
        let inner = |v: &[Note]| v.get(1..v.len().saturating_sub(1)).unwrap_or(&[]).to_vec();
        match k[1] {
            1 => run.reverse(),
            2 => {
                let back: Vec<Note> = inner(&run).into_iter().rev().collect();
                run.extend(back);
            }
            3 => {
                let up = inner(&run);
                run.reverse();
                run.extend(up);
            }
            4 => {
                let mut v = Vec::with_capacity(run.len());
                let (mut lo, mut hi) = (0, run.len());
                while lo < hi {
                    v.push(run[lo]);
                    lo += 1;
                    if lo < hi {
                        hi -= 1;
                        v.push(run[hi]);
                    }
                }
                run = v;
            }
            _ => {}
        }
        let (mut at, mut i) = (chord[0].at, 0);
        for (turn, &step) in steps.iter().cycle().enumerate() {
            if at >= end {
                break;
            }
            // Over a rest the run waits; the first of a chord is always heard, but in the off beat.
            let rests = turn > 0 && dice(chord.len() as i32, turn, chord[0].at) < share(k[7]);
            if rests || (k[6] == 5 && turn % 2 == 0) {
                at += step;
                continue;
            }
            let len = (((step.min(end - at)) as f32 * share(k[3])) as u32).max(1);
            let pick = match k[1] {
                5 => (dice(run.len() as i32, i / repeat, at) * run.len() as f32) as usize,
                _ => i / repeat,
            } % run.len();
            // The first of each round is the accent; the rest step back from it.
            let level = if (i / repeat).is_multiple_of(run.len()) { 1.0 } else { 1.0 - 0.6 * share(k[5]) };
            let one = Note { at, len, vel: times(run[pick].vel, level), slide: false, ..run[pick] };
            if k[1] == 6 {
                out.extend(run.iter().map(|n| Note { pitch: n.pitch, vel: times(n.vel, level), ..one }));
            } else {
                out.push(one);
            }
            at += step;
            i += 1;
        }
    }
    out
}

fn flam(part: &[Note], k: &[i32; KNOBS]) -> Vec<Note> {
    let (by, hits) = (k[0].max(1) as u32, k[2].max(1) as u32);
    let mut out = Vec::with_capacity(part.len() * (hits as usize + 1));
    for n in part {
        let grace = |i: u32| {
            let fall = share(k[3]).powi(if k[1] == 0 { hits + 1 - i } else { i } as i32);
            times(n.vel, fall)
        };
        if k[1] == 0 {
            // Struck before the note, each a little louder than the one before; none before the pattern starts.
            for i in 1..=hits {
                if let Some(at) = n.at.checked_sub(by * (hits + 1 - i)) {
                    out.push(Note { at, len: by, vel: grace(i), ..*n });
                }
            }
            out.push(Note { slide: false, ..*n });
        } else {
            out.push(Note { len: n.len.min(by), ..*n });
            for i in 1..=hits {
                let len = if i == hits { n.len.saturating_sub(by * hits).max(by) } else { by };
                out.push(Note { at: n.at + by * i, len, vel: grace(i), slide: false, ..*n });
            }
        }
    }
    out
}

/// The end of every period cut out, what is left closed up (or spread over the gap), and time bent inside it.
fn claw(part: &mut Vec<Note>, k: &[i32; KNOBS], c: &Ctx) {
    let period = rate(k[0], c).max(2) as f32;
    let kept = 1.0 - share(k[1]);
    let bend = 2.0f32.powf(share(k[3]) * 1.5);
    let room = if k[2] > 0 { period } else { period * kept };
    let place = |t: f32| {
        let (n, p) = ((t / period).floor(), (t / period).fract());
        // A place in the part cut out closes to its end.
        let p = (p / kept).min(1.0).powf(bend);
        (n + p * (room / period)) * period - if k[2] > 0 { 0.0 } else { n * (period - room) }
    };
    part.retain(|n| (n.at as f32 / period).fract() < kept);
    for n in part {
        let (from, to) = (place(n.at as f32), place((n.at + n.len) as f32));
        n.at = from.round() as u32;
        n.len = (to - from).round().max(1.0) as u32;
    }
}

/// Each chord held for `gate` of the way to the next; the last to the pattern's end when `last`.
fn joins(part: &mut [Note], gate: f32, last: bool, end: u32) {
    let runs = chords(part);
    for (i, r) in runs.iter().enumerate() {
        let at = part[r.start].at;
        let next = runs.get(i + 1).map(|r| part[r.start].at);
        let Some(next) = next.or((last && end > at).then_some(end)) else { continue };
        let len = (((next - at) as f32 * gate).round() as u32).max(1);
        part[r.clone()].iter_mut().for_each(|n| n.len = len);
    }
}

fn limit(part: &mut Vec<Note>, k: &[i32; KNOBS], c: &Ctx) {
    let (lo, hi) = (k[0].min(k[1]), k[0].max(k[1]));
    let fit = |key: i32| {
        let key = key.clamp(0, 127) as u8;
        let on = |k: &u8| crate::create::in_scale(*k, c.root, c.scale);
        match k[4] {
            1 => nearest(key, c.root, c.scale),
            2 => (0..=key).rev().find(on).unwrap_or(key),
            3 => (key..128).find(on).unwrap_or(key),
            _ => key,
        }
    };
    part.retain_mut(|n| {
        let mut key = i32::from(fit(i32::from(n.pitch) + k[3]));
        if !(lo..=hi).contains(&key) {
            match k[2] {
                0 => {
                    while key < lo {
                        key += 12;
                    }
                    while key > hi {
                        key -= 12;
                    }
                    // A range under an octave may have no place for it.
                    key = key.max(lo);
                }
                1 => key = key.clamp(lo, hi),
                _ => return false,
            }
        }
        n.pitch = key.clamp(0, 127) as u8;
        true
    });
}

fn flip(part: &mut [Note], time: bool, pitch: bool, starts: bool) {
    let Some(first) = part.first().map(|n| n.at) else { return };
    if time {
        let last = part.iter().map(|n| if starts { n.at } else { n.at + n.len }).max().unwrap_or(first);
        part.iter_mut().for_each(|n| n.at = first + last - if starts { n.at } else { n.at + n.len });
    }
    if pitch {
        let (lo, hi) = part.iter().fold((127, 0), |(lo, hi), n| (n.pitch.min(lo), n.pitch.max(hi)));
        part.iter_mut().for_each(|n| n.pitch = lo + (hi - n.pitch));
    }
}

/// Twice or half as long, starts and lengths alike, from the first note.
fn stretch(part: &mut [Note], double: bool) {
    let from = part.first().map_or(0, |n| n.at);
    for n in part {
        let by = |t: u32| if double { t * 2 } else { t / 2 };
        (n.at, n.len) = (from + by(n.at - from), by(n.len).max(1));
    }
}

/// Notes of one key that touch, or lie no further apart than `gap`, made one.
fn glue(part: &mut Vec<Note>, gap: u32) {
    part.sort_by_key(|n| (n.pitch, n.at));
    let mut out: Vec<Note> = Vec::with_capacity(part.len());
    for n in part.iter() {
        match out.last_mut() {
            Some(l) if l.pitch == n.pitch && n.at <= l.at + l.len + gap => l.len = l.len.max(n.at + n.len - l.at),
            _ => out.push(*n),
        }
    }
    out.sort_by_key(|n| (n.at, n.pitch));
    *part = out;
}

fn random(part: &mut [Note], k: &[i32; KNOBS]) {
    for (i, n) in part.iter_mut().enumerate() {
        let d = |what: u32, by: i32, room: f32| (dice(k[7], i, what) * 2.0 - 1.0) * share(by) * room;
        n.vel = (f32::from(n.vel) + d(1, k[0], 127.0)).round().clamp(1.0, 127.0) as u8;
        n.at = (n.at as f32 + d(2, k[1], STEP as f32)).round().max(0.0) as u32;
        n.len = (n.len as f32 * (1.0 + d(3, k[2], 0.95))).round().max(1.0) as u32;
        n.pan = (f32::from(n.pan) + d(4, k[3], 64.0)).round().clamp(-64.0, 63.0) as i8;
        n.fine = (f32::from(n.fine) + d(5, k[4], 100.0)).round().clamp(-100.0, 100.0) as i8;
        n.modulation = (f32::from(n.modulation) + d(6, k[5], 127.0)).round().clamp(0.0, 127.0) as u8;
        n.mod_y = (f32::from(n.mod_y) + d(8, k[8], 127.0)).round().clamp(0.0, 127.0) as u8;
        let oct = ((dice(k[7], i, 7) * (2 * k[6] + 1) as f32) as i32 - k[6]) * 12;
        let key = i32::from(n.pitch) + oct;
        if (0..128).contains(&key) {
            n.pitch = key as u8;
        }
    }
}

/// How far each note is along the part, 0 to 1.
fn along(part: &[Note]) -> impl Fn(u32) -> f32 + use<> {
    let from = part.first().map_or(0, |n| n.at);
    let room = part.last().map_or(0, |n| n.at - from).max(1) as f32;
    move |at| (at - from) as f32 / room
}

fn levels(part: &mut [Note], k: &[i32; KNOBS], lane: usize) {
    let at = along(part);
    // Lanes that stand from their middle scale about it.
    let mid = super::pianoroll::rest(lane);
    let bend = 2.0f32.powf(-share(k[3]) * 2.0);
    for n in part {
        let by = share(k[0]) + share(k[1] - k[0]) * at(n.at).powf(bend);
        let (u, _) = super::pianoroll::level(n, lane);
        super::pianoroll::set_level(n, lane, (mid + (u - mid) * by + share(k[2])).clamp(0.0, 1.0));
    }
}

fn lfo(part: &mut [Note], k: &[i32; KNOBS], c: &Ctx) {
    let at = along(part);
    let from = part.first().map_or(0, |n| n.at);
    let period = rate(k[1], c).max(1) as f32;
    for n in part {
        let turns = (n.at - from) as f32 / period + share(k[4]);
        let p = turns.fract();
        let w = match k[0] {
            0 => (p * std::f32::consts::TAU).sin(),
            1 => 1.0 - 4.0 * ((p + 0.25).fract() - 0.5).abs(),
            2 => p * 2.0 - 1.0,
            3 => 1.0 - p * 2.0,
            4 => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            _ => dice(1, (turns * 4.0) as usize, 9) * 2.0 - 1.0,
        };
        let depth = share(k[3]) * (1.0 + (share(k[5]) - 1.0) * at(n.at));
        super::pianoroll::set_level(n, c.lane, (share(k[2]) + 0.5 * w * depth).clamp(0.0, 1.0));
    }
}

/// A melody in the scale: a bar's idea, answered in the bars after it by itself moved and varied, that comes
/// home at the end.
fn riff(k: &[i32; KNOBS], c: &Ctx) -> Vec<Note> {
    let (bars, bar, seed) = (k[0].max(1) as u32, c.bar.max(STEP), k[7]);
    let s = super::pianoroll_chords::steps(c.scale);
    let home = nearest((k[3] * 12) as u8 + c.root % 12, c.root, c.scale);
    let top = s.len() as i32 * k[4].max(1);
    // The idea: where notes start, and how many scale steps over home each is.
    let idea = |seed: i32| {
        let (mut at, mut deg, mut i, mut v) = (0, 0, 0, Vec::new());
        while at < bar {
            let strong = (at / STEP).is_multiple_of(4);
            let hit = dice(seed, i, 1) < share(k[1]) * if strong { 1.4 } else { 0.9 } || at == 0;
            let len = STEP * [1, 1, 2, 2, 3, 4][(dice(seed, i, 2) * 6.0) as usize % 6];
            if hit {
                v.push((at, len.min(bar - at), deg, if strong { 104 } else { 86 }));
                let leap = dice(seed, i, 3) < share(k[2]);
                let up = dice(seed, i, 4) < 0.5 + (top / 2 - deg) as f32 / (2 * top) as f32;
                let by = if leap { 2 + (dice(seed, i, 5) * 3.0) as i32 } else { 1 };
                deg = (deg + if up { by } else { -by }).clamp(0, top);
                at += len;
            } else {
                at += STEP;
            }
            i += 1;
        }
        v
    };
    let first = idea(seed);
    let mut out = Vec::new();
    for b in 0..bars {
        let answers = b > 0 && dice(seed, b as usize, 6) < share(k[6]);
        let (line, moved) = if b == 0 {
            (first.clone(), 0)
        } else if answers {
            (first.clone(), [0, 1, 2, -1][b as usize % 4])
        } else {
            (idea(seed + 100 * b as i32), 0)
        };
        for (at, len, deg, vel) in line {
            let deg = (deg + moved).clamp(0, top);
            for v in 0..k[5].max(1) {
                let key = super::pianoroll_chords::along(home, deg + 2 * v, c.root, c.scale);
                out.push(Note::new(b * bar + at, len, key, vel - 6 * v as u8));
            }
        }
    }
    // Home for the last note, held to the bar's end.
    if let Some(at) = out.last().map(|n| n.at) {
        for (v, n) in out.iter_mut().filter(|n| n.at == at).enumerate() {
            n.pitch = super::pianoroll_chords::along(home, 2 * v as i32, c.root, c.scale);
            n.len = bars * bar - at;
        }
    }
    out
}

/// Where the line from `a` to `b` (tick, key) cuts `n`, on the nearest `grid`; None when it does not cross it.
pub fn cut_at(n: &Note, a: (f32, f32), b: (f32, f32), grid: u32) -> Option<u32> {
    let (lo, hi) = (a.1.min(b.1), a.1.max(b.1));
    let mid = f32::from(n.pitch) + 0.5;
    // Across the row's middle, or for a tap or a level line, the row it is in.
    let at = if (lo..=hi).contains(&mid) && hi > lo {
        a.0 + (b.0 - a.0) * (mid - a.1) / (b.1 - a.1)
    } else if hi - lo < 1.0 && a.1.floor() == f32::from(n.pitch) {
        a.0
    } else {
        return None;
    };
    let cut = (at / grid.max(1) as f32).round() * grid.max(1) as f32;
    (cut > n.at as f32 && cut < (n.at + n.len) as f32).then_some(cut as u32)
}

/// The notes cut in two where the line from `a` to `b` (tick, key) crosses them, on the nearest `grid`.
pub fn slice(notes: &[Note], a: (f32, f32), b: (f32, f32), grid: u32) -> Picked {
    let (mut out, mut sel) = (Vec::with_capacity(notes.len()), Vec::new());
    for n in notes {
        if let Some(cut) = cut_at(n, a, b, grid) {
            sel.extend([out.len(), out.len() + 1]);
            out.push(Note { len: cut - n.at, ..*n });
            out.push(Note { at: cut, len: n.at + n.len - cut, slide: false, ..*n });
        } else {
            out.push(*n);
        }
    }
    (out, sel)
}

/// The chosen notes' starts moved `by` ticks round the pattern of `len`: what leaves one end comes in at the other.
pub fn rotate(notes: &mut [Note], sel: &[usize], by: i64, len: u32) {
    let len = i64::from(len.max(1));
    let all = sel.is_empty();
    for (i, n) in notes.iter_mut().enumerate() {
        if all || sel.binary_search(&i).is_ok() {
            n.at = (i64::from(n.at) + by).rem_euclid(len) as u32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::PPQ;

    const C: Ctx = Ctx { snap: STEP, bar: PPQ * 4, len: PPQ * 4, root: 0, scale: 1, lane: 0, others: Vec::new() };

    fn n(at: u32, len: u32, pitch: u8) -> Note {
        Note::new(at, len, pitch, 100)
    }

    fn run(t: Tool, notes: &[Note], set: &[(&str, i32)]) -> Vec<Note> {
        let mut k = t.start();
        for (name, v) in set {
            k[t.knobs().iter().position(|k| k.name == *name).expect("a knob of the tool")] = *v;
        }
        let mut v = t.run(notes, &[], &k, &C).0;
        v.sort_by_key(|n| (n.at, n.pitch));
        v
    }

    fn at(v: &[Note]) -> Vec<(u32, u32, u8)> {
        v.iter().map(|n| (n.at, n.len, n.pitch)).collect()
    }

    fn chord(at: u32, len: u32) -> Vec<Note> {
        [60, 64, 67].map(|k| n(at, len, k)).to_vec()
    }

    #[test]
    fn every_tool_keeps_notes_in_bounds_at_every_knobs_ends() {
        let mut notes = chord(5, 90);
        notes.extend([n(100, 1, 0), n(130, 700, 127), n(130, 3, 60)]);
        notes[1].slide = true;
        for t in Tool::ALL {
            assert!(t.knobs().len() <= KNOBS);
            for i in 0..t.knobs().len() {
                for v in [t.knobs()[i].lo, t.knobs()[i].hi] {
                    for lane in 0..super::super::pianoroll::LANES.len() {
                        let mut k = t.start();
                        k[i] = v;
                        for sel in [&[][..], &[1, 3]] {
                            let (out, sel) = t.run(&notes, sel, &k, &Ctx { lane, ..C });
                            assert!(sel.iter().all(|&i| i < out.len()));
                            for x in &out {
                                let fine = x.len > 0 && x.pitch < 128 && (1..=127).contains(&x.vel) && x.at < 1 << 20;
                                assert!(fine, "{t:?} {} at {v}: {x:?}", t.knobs()[i].name);
                            }
                        }
                    }
                }
            }
            assert!(t.run(&[], &[], &t.start(), &C).0.is_empty() || t.adds(), "{t:?} on nothing");
        }
    }

    #[test]
    fn quantize_goes_part_of_the_way_and_swings() {
        let v = [n(20, 20, 60), n(30, 3, 62)];
        assert_eq!(at(&quick(Quick::Quantize, &v, &[], &C).0), [(24, 24, 60), (24, 24, 62)]);
        assert_eq!(quick(Quick::Starts, &v, &[1], &C).0[1].len, 3, "lengths kept, the chosen one alone moved");
        assert_eq!(at(&run(Tool::Quantize, &[n(20, 20, 60)], &[("Starts", 50)])), [(22, 20, 60)]);
        assert_eq!(at(&run(Tool::Quantize, &[n(20, 20, 60)], &[("Swing", 50)])), [(30, 20, 60)]);
        assert_eq!(at(&run(Tool::Quantize, &[n(34, 20, 60)], &[("Reach", 50)])), [(34, 20, 60)], "past its reach");
    }

    #[test]
    fn quantize_draws_ends_to_the_grid_and_follows_the_other_channels() {
        let run = |v: &[Note], set: &[(&str, i32)]| at(&run(Tool::Quantize, v, set));
        assert_eq!(run(&[n(2, 27, 60)], &[("Starts", 0), ("Ends", 100)]), [(2, 22, 60)], "the start stays");
        assert_eq!(run(&[n(2, 27, 60)], &[("Ends", 100)]), [(0, 24, 60)]);
        assert_eq!(run(&[n(0, 28, 60)], &[("Ends", 50)]), [(0, 26, 60)]);
        assert_eq!(run(&[n(0, 5, 60)], &[("Ends", 100)]), [(0, 24, 60)], "no note is lost");
        let c = Ctx { others: vec![3, 27, 80], ..C };
        let mut k = Tool::Quantize.start();
        k[6] = 1;
        let v = [n(0, 20, 60), n(24, 20, 62), n(48, 20, 64), n(90, 6, 65)];
        let got = |k: &[i32; KNOBS], c: &Ctx| at(&Tool::Quantize.run(&v, &[], k, c).0);
        assert_eq!(got(&k, &c), [(3, 20, 60), (27, 20, 62), (48, 20, 64), (80, 6, 65)], "one plays with none near");
        k[4] = 50;
        assert_eq!(got(&k, &c)[3], (90, 6, 65), "past the reach");
        assert_eq!(got(&k, &C), at(&v), "nothing to follow");
    }

    #[test]
    fn chop_cuts_by_rhythm_gate_and_bar() {
        assert_eq!(quick(Quick::Chop, &[n(0, 96, 60)], &[], &C).0.len(), 4);
        let v = run(Tool::Chop, &[n(0, 96, 60)], &[("Rhythm", 1), ("Gate", 50)]);
        assert_eq!(at(&v), [(0, 12, 60), (24, 6, 60), (36, 6, 60), (48, 12, 60), (72, 6, 60), (84, 6, 60)]);
        let v = run(Tool::Chop, &[n(10, 40, 60)], &[("From bar", 1)]);
        assert_eq!(at(&v), [(10, 14, 60), (24, 24, 60), (48, 2, 60)], "cut on the bar's own steps");
        let v = run(Tool::Chop, &[n(0, 96, 60)], &[("Fade", 100)]);
        assert!(v[0].vel > v[1].vel && v[3].vel == 1);
    }

    #[test]
    fn strum_spreads_a_chord_and_turns() {
        let mut v = chord(0, 96);
        v.extend(chord(96, 96));
        let out = run(Tool::Strum, &v, &[("Time", 6), ("Way", 2)]);
        assert_eq!(at(&out)[..3], [(0, 96, 60), (6, 90, 64), (12, 84, 67)]);
        assert_eq!(at(&out)[3..], [(96, 96, 67), (102, 90, 64), (108, 84, 60)]);
    }

    #[test]
    fn arpeggios_run_the_chord_in_every_order() {
        let keys =
            |set: &[(&str, i32)]| -> Vec<u8> { run(Tool::Arp, &chord(0, 144), set).iter().map(|n| n.pitch).collect() };
        assert_eq!(keys(&[]), [60, 64, 67, 60, 64, 67]);
        assert_eq!(keys(&[("Order", 1)]), [67, 64, 60, 67, 64, 60]);
        assert_eq!(keys(&[("Order", 2)]), [60, 64, 67, 64, 60, 64]);
        assert_eq!(keys(&[("Order", 4)]), [60, 67, 64, 60, 67, 64]);
        assert_eq!(keys(&[("Octaves", 2)]), [60, 64, 67, 72, 76, 79]);
        assert_eq!(keys(&[("Repeat", 2)]), [60, 60, 64, 64, 67, 67]);
        assert_eq!(keys(&[("Order", 6)]).len(), 18, "the whole chord each step");
        let gallop = run(Tool::Arp, &chord(0, 96), &[("Rhythm", 1), ("Gate", 100)]);
        assert_eq!(at(&gallop)[..4], [(0, 24, 60), (24, 12, 64), (36, 12, 67), (48, 24, 60)]);
        let off = run(Tool::Arp, &chord(0, 96), &[("Rhythm", 5), ("Gate", 100)]);
        assert_eq!(at(&off), [(24, 24, 60), (72, 24, 64)], "between the beats, no note of the run lost");
        let rests = run(Tool::Arp, &chord(0, 384), &[("Rests", 50)]);
        assert!(rests.len() > 3 && rests.len() < 14 && rests[0].at == 0, "{} notes", rests.len());
        assert!(rests.windows(2).all(|w| w[0].pitch != w[1].pitch), "the run goes on where it was");
    }

    #[test]
    fn flams_claws_and_joins() {
        let v = run(Tool::Flam, &[n(48, 24, 60)], &[("Hits", 2)]);
        assert_eq!(at(&v), [(40, 4, 60), (44, 4, 60), (48, 24, 60)]);
        assert!(v[0].vel < v[1].vel && v[1].vel < v[2].vel, "each louder up to the note");
        assert_eq!(run(Tool::Flam, &[n(0, 24, 60)], &[]).len(), 1, "nothing before the pattern starts");
        let four: Vec<Note> = (0..8).map(|i| n(i * STEP, STEP, 60 + i as u8)).collect();
        let v = run(Tool::Claw, &four, &[]);
        assert_eq!(at(&v)[2..4], [(48, 24, 62), (72, 24, 64)], "the last sixteenth of each beat closed up");
        let v = run(Tool::Claw, &four, &[("Fill gap", 1)]);
        assert_eq!((v.len(), v[1].at, v[3].at), (6, 32, 96), "or the rest spread over it");
        let mut l = chord(0, 5);
        l.push(n(48, 5, 72));
        let v = run(Tool::Joins, &l, &[("Length", 50), ("Last note", 1)]);
        assert_eq!(v.iter().map(|n| n.len).collect::<Vec<_>>(), [24, 24, 24, 168]);
        assert_eq!(quick(Quick::Legato, &l, &[], &C).0[0].len, 48);
    }

    #[test]
    fn limits_fold_clip_and_drop() {
        let v = [n(0, 24, 40), n(24, 24, 61), n(48, 24, 90)];
        let keys = |set: &[(&str, i32)]| -> Vec<u8> { run(Tool::Limit, &v, set).iter().map(|n| n.pitch).collect() };
        assert_eq!(keys(&[]), [52, 61, 66]);
        assert_eq!(keys(&[("Past it", 1)]), [48, 61, 72]);
        assert_eq!(keys(&[("Past it", 2)]), [61]);
        assert_eq!(keys(&[("Past it", 2), ("Scale", 3)]), [62]);
        assert_eq!(keys(&[("Past it", 2), ("Transpose", -12)]), [49]);
    }

    #[test]
    fn flips_stretches_glue_and_transposes() {
        let v = [n(0, 24, 60), n(72, 48, 64)];
        assert_eq!(at(&run(Tool::Flip, &v, &[])), [(0, 48, 64), (96, 24, 60)]);
        assert_eq!(at(&run(Tool::Flip, &v, &[("Keep starts", 1)])), [(0, 48, 64), (72, 24, 60)]);
        assert_eq!(at(&run(Tool::Flip, &v, &[("Time", 0), ("Pitch", 1)])), [(0, 24, 64), (72, 48, 60)]);
        assert_eq!(at(&quick(Quick::Double, &v, &[], &C).0), [(0, 48, 60), (144, 96, 64)]);
        assert_eq!(at(&quick(Quick::Half, &v, &[], &C).0), [(0, 12, 60), (36, 24, 64)]);
        let g = [n(0, 24, 60), n(24, 24, 60), n(60, 12, 60), n(24, 24, 62), n(96, 24, 60)];
        assert_eq!(at(&quick(Quick::Glue, &g, &[], &C).0), [(0, 72, 60), (24, 24, 62), (96, 24, 60)]);
        assert_eq!(at(&quick(Quick::Up(12), &v, &[1], &C).0), [(0, 24, 60), (72, 48, 76)]);
        assert_eq!(quick(Quick::Up(12), &[n(0, 9, 120), n(0, 9, 100)], &[], &C).0[0].pitch, 107, "the shape is kept");
        assert_eq!(quick(Quick::ToScale, &[n(0, 9, 61)], &[], &C).0[0].pitch, 60);
    }

    #[test]
    fn levels_ramp_and_the_lfo_swings_a_lane() {
        let v: Vec<Note> = (0..5).map(|i| n(i * PPQ, STEP, 60)).collect();
        let vel = |v: &[Note]| v.iter().map(|n| n.vel).collect::<Vec<_>>();
        assert_eq!(vel(&run(Tool::Levels, &v, &[("From", 0)])), [1, 25, 50, 75, 100]);
        let w = vel(&run(Tool::Lfo, &v, &[("Depth", 100)]));
        assert_eq!((w[0], w[1], w[3]), (64, 127, 1), "a bar's sine: middle, top, bottom");
    }

    #[test]
    fn riffs_keep_the_scale_and_come_home() {
        let mut k = Tool::Riff.start();
        for roll in 1..20 {
            k[7] = roll;
            let (v, _) = Tool::Riff.run(&[], &[], &k, &Ctx { root: 2, ..C });
            assert!(v.len() > 2 && v.iter().all(|n| crate::create::in_scale(n.pitch, 2, 1)));
            assert_eq!(v.last().map(|n| (n.pitch, n.at + n.len)), Some((62, PPQ * 8)));
            assert_eq!(v, Tool::Riff.run(&[], &[], &k, &Ctx { root: 2, ..C }).0, "the same roll, the same riff");
        }
    }

    #[test]
    fn slicing_cuts_what_the_line_crosses() {
        let v = [n(0, 96, 60), n(0, 96, 62), n(0, 96, 70)];
        // Down across two rows, leaning: each is cut where the line crosses it.
        let (out, sel) = slice(&v, (30.0, 63.0), (54.0, 60.0), 1);
        assert_eq!(out.len(), 5);
        assert_eq!(sel, [0, 1, 2, 3]);
        assert_eq!((out[1].at, out[3].at), (50, 34));
        let (out, _) = slice(&v, (50.0, 60.4), (50.0, 60.4), STEP);
        assert_eq!((out.len(), out[1].at), (4, 48), "a tap cuts the note under it on the grid");
    }

    #[test]
    fn rotation_goes_round_the_pattern() {
        let mut v = [n(0, 24, 60), n(360, 24, 62)];
        rotate(&mut v, &[], 24, PPQ * 4);
        assert_eq!((v[0].at, v[1].at), (24, 0));
        rotate(&mut v, &[0], -48, PPQ * 4);
        assert_eq!((v[0].at, v[1].at), (360, 0));
    }

    /// Every tool over a dense pattern, for what a turned knob costs a frame.
    #[test]
    #[ignore = "a measurement"]
    fn tool_speed() {
        let notes: Vec<Note> = (0..10_000u32).map(|i| n(i * 12, 24, (30 + i % 60) as u8)).collect();
        for t in Tool::ALL {
            let from = std::time::Instant::now();
            for _ in 0..20 {
                std::hint::black_box(t.run(&notes, &[], &t.start(), &C));
            }
            eprintln!("{}: {:.2} ms over 10000 notes", t.name(), from.elapsed().as_secs_f64() * 50.0);
        }
    }
}
