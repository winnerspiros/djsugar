//! The deep synth's knobs, and what they come to once worked out for the voices.

use super::filter::{DRIVES, Knobs, TYPES};
use super::modulate::{SHAPES, STEPS, Slopes};
use super::osc::{LANES, Stack, WARPS};
use crate::instrument::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use crate::instrument::wavetable::TABLES;
use crate::param::Desc;

pub const OSCS: usize = 4;
pub const FILTERS: usize = 2;
pub const ENVS: usize = 3;
pub const LFOS: usize = 4;
pub const ROWS: usize = 12;
pub const MACROS: usize = 4;

/// Where each oscillator's sound goes.
pub const ROUTES: [&str; 4] = ["Filter 1", "Filter 2", "Both", "Direct"];
pub const MODES: [&str; 3] = ["Poly", "Mono", "Legato"];
pub const LFO_MODES: [&str; 3] = ["Free", "Each note", "Once"];

/// Lengths in beats an LFO or the echo can keep to; 0 runs by its own rate.
pub const BEATS: [f32; 15] =
    [0.0, 0.125, 1.0 / 6.0, 0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0, 0.75, 1.0, 1.5, 2.0, 4.0, 8.0, 16.0, 32.0];
pub const BEAT_NAMES: [&str; 15] = [
    "Free", "1/32", "1/16 T", "1/16", "1/8 T", "1/8", "1/4 T", "1/8 dot", "1/4", "1/4 dot", "1/2", "1 bar", "2 bars",
    "4 bars", "8 bars",
];
/// The echo's: up to a bar.
const ECHO_NAMES: &[&str] = BEAT_NAMES.split_at(12).0;

/// What can move a knob.
pub const SOURCES: [&str; 21] = [
    "None",
    "Envelope 1",
    "Envelope 2",
    "Envelope 3",
    "LFO 1",
    "LFO 2",
    "LFO 3",
    "LFO 4",
    "Velocity",
    "Key",
    "Random",
    "Every other",
    "Pressure",
    "Slide",
    "Bend",
    "Macro 1",
    "Macro 2",
    "Macro 3",
    "Macro 4",
    "Drift",
    "Always",
];
pub mod source {
    pub const ENV: usize = 1;
    pub const LFO: usize = 4;
    pub const VELOCITY: usize = 8;
    pub const KEY: usize = 9;
    pub const RANDOM: usize = 10;
    pub const OTHER: usize = 11;
    pub const PRESSURE: usize = 12;
    pub const SLIDE: usize = 13;
    pub const BEND: usize = 14;
    pub const MACRO: usize = 15;
    pub const DRIFT: usize = 19;
    pub const ALWAYS: usize = 20;
}

macro_rules! osc_targets {
    ($o:literal) => {
        [
            concat!($o, " pitch"),
            concat!($o, " position"),
            concat!($o, " warp"),
            concat!($o, " level"),
            concat!($o, " pan"),
            concat!($o, " detune"),
            concat!($o, " FM in"),
        ]
    };
}

/// What the matrix can move.
pub const TARGETS: [&str; target::COUNT] = {
    let mut out = [""; target::COUNT];
    let osc = [osc_targets!("A"), osc_targets!("B"), osc_targets!("C"), osc_targets!("D")];
    let mut i = 0;
    while i < OSCS * target::PER_OSC {
        out[target::OSC + i] = osc[i / target::PER_OSC][i % target::PER_OSC];
        i += 1;
    }
    let mut i = 0;
    while i < OSCS * OSCS {
        out[target::FM + i] = FM_NAMES[i];
        i += 1;
    }
    let rest = [
        "Filter 1 cutoff",
        "Filter 1 resonance",
        "Filter 1 drive",
        "Filter 2 cutoff",
        "Filter 2 resonance",
        "Filter 2 drive",
        "Sub level",
        "Noise level",
        "LFO 1 rate",
        "LFO 2 rate",
        "LFO 3 rate",
        "LFO 4 rate",
    ];
    let mut i = 0;
    while i < rest.len() {
        out[target::FILTER + i] = rest[i];
        i += 1;
    }
    out[0] = "None";
    out[target::PITCH] = "Pitch";
    out[target::VOLUME] = "Volume";
    out[target::PAN] = "Pan";
    out
};
pub mod target {
    pub const PITCH: usize = 1;
    pub const VOLUME: usize = 2;
    pub const PAN: usize = 3;
    pub const OSC: usize = 4;
    pub const PER_OSC: usize = 7;
    pub const OSC_PITCH: usize = 0;
    pub const OSC_POSITION: usize = 1;
    pub const OSC_WARP: usize = 2;
    pub const OSC_LEVEL: usize = 3;
    pub const OSC_PAN: usize = 4;
    pub const OSC_DETUNE: usize = 5;
    pub const OSC_FM: usize = 6;
    /// Into oscillator `t` from `f`: `FM + t * 4 + f`.
    pub const FM: usize = OSC + 4 * PER_OSC;
    /// Cutoff, resonance and drive of each filter.
    pub const FILTER: usize = FM + 16;
    pub const SUB: usize = FILTER + 6;
    pub const NOISE: usize = SUB + 1;
    pub const LFO_RATE: usize = NOISE + 1;
    pub const COUNT: usize = LFO_RATE + 4;
}

const FM_NAMES: [&str; OSCS * OSCS] = [
    "A by A", "A by B", "A by C", "A by D", "B by A", "B by B", "B by C", "B by D", "C by A", "C by B", "C by C",
    "C by D", "D by A", "D by B", "D by C", "D by D",
];

/// Where each section's knobs start.
pub mod at {
    use super::*;
    pub const OSC: usize = 0;
    pub const PER_OSC: usize = 18;
    pub const TABLE: usize = 0;
    pub const POSITION: usize = 1;
    pub const OCTAVE: usize = 2;
    pub const SEMI: usize = 3;
    pub const FINE: usize = 4;
    pub const RATIO: usize = 5;
    pub const PHASE: usize = 6;
    pub const RANDOM: usize = 7;
    pub const WARP: usize = 8;
    pub const BEND: usize = 9;
    pub const UNISON: usize = 10;
    pub const DETUNE: usize = 11;
    pub const BLEND: usize = 12;
    pub const WIDTH: usize = 13;
    pub const LEVEL: usize = 14;
    pub const PAN: usize = 15;
    pub const ROUTE: usize = 16;
    pub const RING: usize = 17;
    /// Into oscillator `t` from `f`: `FM + t * 4 + f`.
    pub const FM: usize = OSC + OSCS * PER_OSC;
    pub const SUB: usize = FM + OSCS * OSCS;
    pub const SUB_OCTAVE: usize = SUB + 1;
    pub const SUB_LEVEL: usize = SUB + 2;
    pub const SUB_ROUTE: usize = SUB + 3;
    pub const NOISE: usize = SUB + 4;
    pub const NOISE_LEVEL: usize = NOISE + 1;
    pub const NOISE_ROUTE: usize = NOISE + 2;
    pub const FILTER: usize = NOISE + 3;
    pub const PER_FILTER: usize = 8;
    pub const CUTOFF: usize = 1;
    pub const RESONANCE: usize = 2;
    pub const DRIVE: usize = 3;
    pub const TRACK: usize = 4;
    pub const SWEEP: usize = 5;
    pub const MIX: usize = 6;
    pub const DRIVE_SHAPE: usize = 7;
    pub const SERIES: usize = FILTER + FILTERS * PER_FILTER;
    pub const ENV: usize = SERIES + 1;
    pub const PER_ENV: usize = 8;
    pub const DELAY: usize = 0;
    pub const ATTACK: usize = 1;
    pub const HOLD: usize = 2;
    pub const DECAY: usize = 3;
    pub const SUSTAIN: usize = 4;
    pub const RELEASE: usize = 5;
    pub const ATTACK_BEND: usize = 6;
    pub const DECAY_BEND: usize = 7;
    pub const LFO: usize = ENV + ENVS * PER_ENV;
    pub const PER_LFO: usize = 6;
    pub const SHAPE: usize = 0;
    pub const RATE: usize = 1;
    pub const BEATS: usize = 2;
    pub const TURN: usize = 3;
    pub const RISE: usize = 4;
    pub const RUN: usize = 5;
    pub const STEP: usize = LFO + LFOS * PER_LFO;
    pub const ROW: usize = STEP + STEPS;
    pub const PER_ROW: usize = 4;
    pub const SOURCE: usize = 0;
    pub const VIA: usize = 1;
    pub const TARGET: usize = 2;
    pub const AMOUNT: usize = 3;
    pub const MACRO: usize = ROW + ROWS * PER_ROW;
    pub const MODE: usize = MACRO + MACROS;
    pub const GLIDE: usize = MODE + 1;
    pub const VELOCITY: usize = MODE + 2;
    pub const DRIFT: usize = MODE + 3;
    pub const TUNE: usize = MODE + 4;
    pub const VOLUME: usize = MODE + 5;
    pub const DIRT: usize = MODE + 6;
    pub const TILT: usize = DIRT + 1;
    pub const CHORUS: usize = DIRT + 2;
    pub const CHORUS_RATE: usize = DIRT + 3;
    pub const ECHO: usize = DIRT + 4;
    pub const ECHO_BEATS: usize = DIRT + 5;
    pub const ECHO_BACK: usize = DIRT + 6;
    pub const ROOM: usize = DIRT + 7;
    pub const ROOM_SIZE: usize = DIRT + 8;
    /// How far apart each oscillator's copies stand in its table.
    pub const SCATTER: usize = DIRT + 9;
    pub const COUNT: usize = SCATTER + OSCS;
}

macro_rules! osc {
    ($o:literal, $table:expr, $position:expr, $level:expr) => {
        [
            choice(concat!($o, " table"), &TABLES, $table),
            knob(concat!($o, " position"), 0.0, 1.0, $position, Shown::Percent),
            knob(concat!($o, " octave"), -4.0, 4.0, 0.0, Shown::Whole),
            knob(concat!($o, " semitones"), -12.0, 12.0, 0.0, Shown::Semitones),
            knob(concat!($o, " fine"), -100.0, 100.0, 0.0, Shown::Cents),
            knob(concat!($o, " ratio"), 0.0, 16.0, 1.0, Shown::Times),
            knob(concat!($o, " phase"), 0.0, 1.0, 0.0, Shown::Turn),
            knob(concat!($o, " random phase"), 0.0, 1.0, 0.0, Shown::Percent),
            choice(concat!($o, " warp"), &WARPS, 0),
            knob(concat!($o, " warp amount"), 0.0, 1.0, 0.0, Shown::Percent),
            knob(concat!($o, " unison"), 1.0, LANES as f32, 1.0, Shown::Whole),
            knob(concat!($o, " detune"), 0.0, 100.0, 15.0, Shown::Cents),
            knob(concat!($o, " blend"), 0.0, 1.0, 0.8, Shown::Percent),
            knob(concat!($o, " width"), 0.0, 1.0, 1.0, Shown::Percent),
            knob(concat!($o, " level"), 0.0, 1.0, $level, Shown::Percent),
            knob(concat!($o, " pan"), -1.0, 1.0, 0.0, Shown::Pan),
            choice(concat!($o, " route"), &ROUTES, 0),
            knob(concat!($o, " ring"), 0.0, 1.0, 0.0, Shown::Percent),
        ]
    };
}

macro_rules! filter {
    ($f:literal, $kind:expr) => {
        [
            choice(concat!($f, " type"), &TYPES, $kind),
            knob(concat!($f, " cutoff"), 16.0, 136.0, 108.0, Shown::Pitch),
            knob(concat!($f, " resonance"), 0.0, 1.0, 0.1, Shown::Percent),
            knob(concat!($f, " drive"), 0.0, 1.0, 0.0, Shown::Percent),
            knob(concat!($f, " key track"), 0.0, 1.0, 0.0, Shown::Percent),
            knob(concat!($f, " envelope 2"), -8.0, 8.0, 0.0, Shown::Octaves),
            knob(concat!($f, " mix"), 0.0, 1.0, 1.0, Shown::Percent),
            choice(concat!($f, " drive shape"), &DRIVES, 0),
        ]
    };
}

macro_rules! envelope {
    ($e:literal, $decay:expr, $sustain:expr) => {
        [
            knob(concat!($e, " delay"), 0.0, 1.0, 0.0, Shown::Time),
            knob(concat!($e, " attack"), 0.0, 1.0, 0.05, Shown::Time),
            knob(concat!($e, " hold"), 0.0, 1.0, 0.0, Shown::Time),
            knob(concat!($e, " decay"), 0.0, 1.0, $decay, Shown::Time),
            knob(concat!($e, " sustain"), 0.0, 1.0, $sustain, Shown::Percent),
            knob(concat!($e, " release"), 0.0, 1.0, 0.3, Shown::Time),
            knob(concat!($e, " attack bend"), -1.0, 1.0, 0.0, Shown::Percent),
            knob(concat!($e, " decay bend"), -1.0, 1.0, 0.7, Shown::Percent),
        ]
    };
}

macro_rules! lfo {
    ($l:literal) => {
        [
            choice(concat!($l, " shape"), &SHAPES, 0),
            knob(concat!($l, " rate"), -6.0, 5.5, 1.0, Shown::Rate),
            choice(concat!($l, " beats"), &BEAT_NAMES, 0),
            knob(concat!($l, " phase"), 0.0, 1.0, 0.0, Shown::Turn),
            knob(concat!($l, " rise"), 0.0, 1.0, 0.0, Shown::Time),
            choice(concat!($l, " run"), &LFO_MODES, 1),
        ]
    };
}

macro_rules! row {
    ($($n:literal)*) => {
        [$([
            choice(concat!("Row ", $n, " source"), &SOURCES, 0),
            choice(concat!("Row ", $n, " by"), &SOURCES, 0),
            choice(concat!("Row ", $n, " target"), &TARGETS, 0),
            knob(concat!("Row ", $n, " amount"), -1.0, 1.0, 0.0, Shown::Percent),
        ]),*]
    };
}

macro_rules! steps {
    ($($n:literal)*) => { [$(knob(concat!("Step ", $n), -1.0, 1.0, 0.0, Shown::Percent)),*] };
}

pub const KNOBS: [Knob; at::COUNT] = {
    let mut out = [knob("", 0.0, 1.0, 0.0, Shown::Percent); at::COUNT];
    let mut n = 0;
    macro_rules! put {
        ($list:expr) => {{
            let list = $list;
            let mut i = 0;
            while i < list.len() {
                out[n] = list[i];
                (i, n) = (i + 1, n + 1);
            }
        }};
    }
    // A plays a saw; B, C and D wait at no level, B as a sine to push A with.
    put!(osc!("A", 0, 2.0 / 3.0, 0.8));
    put!(osc!("B", 0, 0.0, 0.0));
    put!(osc!("C", 0, 0.0, 0.0));
    put!(osc!("D", 0, 0.0, 0.0));
    let mut i = 0;
    while i < FM_NAMES.len() {
        out[n] = knob(FM_NAMES[i], 0.0, 12.0, 0.0, Shown::Plain);
        (i, n) = (i + 1, n + 1);
    }
    put!([
        choice("Sub shape", &["Sine", "Triangle", "Saw", "Square"], 0),
        knob("Sub octave", -3.0, 0.0, -1.0, Shown::Whole),
        knob("Sub level", 0.0, 1.0, 0.0, Shown::Percent),
        choice("Sub route", &ROUTES, 3),
        knob("Noise colour", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Noise level", 0.0, 1.0, 0.0, Shown::Percent),
        choice("Noise route", &ROUTES, 0),
    ]);
    put!(filter!("Filter 1", 2));
    put!(filter!("Filter 2", 0));
    put!([choice("Filters", &["Side by side", "One into two"], 0)]);
    put!(envelope!("Envelope 1", 0.35, 0.8));
    put!(envelope!("Envelope 2", 0.35, 0.0));
    put!(envelope!("Envelope 3", 0.35, 0.0));
    put!(lfo!("LFO 1"));
    put!(lfo!("LFO 2"));
    put!(lfo!("LFO 3"));
    put!(lfo!("LFO 4"));
    put!(steps!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16));
    let rows = row!(1 2 3 4 5 6 7 8 9 10 11 12);
    let mut r = 0;
    while r < ROWS {
        put!(rows[r]);
        r += 1;
    }
    put!([
        knob("Macro 1", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Macro 2", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Macro 3", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Macro 4", 0.0, 1.0, 0.0, Shown::Percent),
        choice("Voices", &MODES, 0),
        knob("Glide", 0.0, 1.0, 0.0, Shown::Time),
        knob("Velocity", 0.0, 1.0, 0.8, Shown::Percent),
        knob("Drift", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
        knob("Volume", -60.0, 6.0, -9.0, Shown::Decibels),
        knob("Dirt", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Tilt", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Chorus", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Chorus rate", -4.0, 3.0, -1.0, Shown::Rate),
        knob("Echo", 0.0, 1.0, 0.0, Shown::Percent),
        choice("Echo beats", ECHO_NAMES, 7),
        knob("Echo feedback", 0.0, 0.95, 0.35, Shown::Percent),
        knob("Room", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Room size", 0.0, 1.0, 0.5, Shown::Percent),
        knob("A scatter", 0.0, 1.0, 0.0, Shown::Percent),
        knob("B scatter", 0.0, 1.0, 0.0, Shown::Percent),
        knob("C scatter", 0.0, 1.0, 0.0, Shown::Percent),
        knob("D scatter", 0.0, 1.0, 0.0, Shown::Percent),
    ]);
    assert!(n == at::COUNT, "every knob has its place");
    out
};

pub const DEEP_PARAMS: [Desc; at::COUNT] = descs(&KNOBS);

pub const GROUPS: [Group; 23] = groups([
    ("Oscillator A", at::PER_OSC),
    ("Oscillator B", at::PER_OSC),
    ("Oscillator C", at::PER_OSC),
    ("Oscillator D", at::PER_OSC),
    ("FM", OSCS * OSCS),
    ("Sub", 4),
    ("Noise", 3),
    ("Filter 1", at::PER_FILTER),
    ("Filter 2", at::PER_FILTER),
    ("Filters", 1),
    ("Envelope 1: volume", at::PER_ENV),
    ("Envelope 2: filter", at::PER_ENV),
    ("Envelope 3", at::PER_ENV),
    ("LFO 1", at::PER_LFO),
    ("LFO 2", at::PER_LFO),
    ("LFO 3", at::PER_LFO),
    ("LFO 4", at::PER_LFO),
    ("Steps", STEPS),
    ("Matrix", ROWS * at::PER_ROW),
    ("Macros", MACROS),
    ("Voice", 6),
    ("Effects", 9),
    ("Copies", OSCS),
]);

/// One oscillator's knobs, worked out.
#[derive(Clone, Copy, Debug)]
pub struct Osc {
    pub table: usize,
    pub position: f32,
    /// How far apart its copies stand in the table.
    pub scatter: f32,
    /// Semitones from the note, and times its pitch.
    pub pitch: f32,
    pub ratio: f32,
    pub phase: f32,
    pub random: f32,
    pub warp: u8,
    pub bend: f32,
    pub detune: f32,
    pub level: f32,
    pub pan: f32,
    pub route: u8,
    pub ring: f32,
    pub stack: Stack,
    /// The knobs `stack` was made from.
    stacked: [f32; 3],
    /// Its sides differ, or may.
    pub wide: bool,
    /// Another oscillator takes its sound in.
    pub heard: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Lfo {
    pub shape: usize,
    /// Octaves above one a second.
    pub rate: f32,
    /// Beats a cycle, 0 for by its rate.
    pub beats: f32,
    pub phase: f32,
    pub rise: f32,
    pub mode: u8,
    /// A row of the matrix reads it.
    pub used: bool,
}

/// A row of the matrix in use; the amount in its target's units.
#[derive(Clone, Copy, Debug, Default)]
pub struct Row {
    pub source: usize,
    pub by: usize,
    pub target: usize,
    pub amount: f32,
}

/// Every knob worked out for the voices.
#[derive(Clone, Debug)]
pub struct Patch {
    pub osc: [Osc; OSCS],
    /// Turns pushed into `[to]` by `[from]`.
    pub fm: [[f32; OSCS]; OSCS],
    /// `[to][from]` is not nought, or may be moved off it.
    pub wired: [[bool; OSCS]; OSCS],
    /// The oscillators that sound or push one that does, each after those that push it.
    pub order: [usize; OSCS],
    pub running: usize,
    /// Some push each other in a ring, so they must go a frame at a time.
    pub ring: bool,
    pub sub: [f32; 3],
    pub sub_route: u8,
    pub noise: [f32; 2],
    pub noise_route: u8,
    pub filter: [Knobs; FILTERS],
    /// Cutoffs as keys, key tracking, and how far envelope 2 opens them in keys.
    pub cutoff: [[f32; 3]; FILTERS],
    pub series: bool,
    pub env: [Slopes; ENVS],
    pub env_used: [bool; ENVS],
    pub lfo: [Lfo; LFOS],
    pub steps: [f32; STEPS],
    pub rows: [Row; ROWS],
    pub row_count: usize,
    pub macros: [f32; MACROS],
    pub mode: u8,
    pub glide: f32,
    pub velocity: f32,
    pub drift: f32,
    pub tune: f32,
    pub volume: f32,
    /// Slide and pressure have a row of their own; without one they open the filter and swell the note.
    pub slide_used: bool,
    pub pressure_used: bool,
}

/// A row's amount (-1 to 1) in its target's units: pitches bend finely near nought.
fn scaled(target: usize, amount: f32) -> f32 {
    use target::*;
    let bend = amount * amount.abs();
    match target {
        PITCH => bend * 48.0,
        t if (OSC..FM).contains(&t) => match (t - OSC) % PER_OSC {
            OSC_PITCH => bend * 48.0,
            OSC_DETUNE => amount * 100.0,
            _ => amount,
        },
        t if (FM..FILTER).contains(&t) => bend * 12.0 / std::f32::consts::TAU,
        t if (FILTER..SUB).contains(&t) && (t - FILTER) % 3 == 0 => amount * 96.0,
        t if t >= LFO_RATE => amount * 5.0,
        _ => amount,
    }
}

impl Patch {
    pub fn new(p: &[f32; at::COUNT], rate: f32) -> Self {
        let osc = Osc {
            table: 0,
            position: 0.0,
            scatter: 0.0,
            pitch: 0.0,
            ratio: 1.0,
            phase: 0.0,
            random: 0.0,
            warp: 0,
            bend: 0.0,
            detune: 0.0,
            level: 0.0,
            pan: 0.0,
            route: 0,
            ring: 0.0,
            stack: Stack::new(1, 1.0, 0.0),
            stacked: [1.0, 1.0, 0.0],
            wide: false,
            heard: false,
        };
        let mut s = Self {
            osc: [osc; OSCS],
            fm: [[0.0; OSCS]; OSCS],
            wired: [[false; OSCS]; OSCS],
            order: [0; OSCS],
            running: 0,
            ring: false,
            sub: [0.0; 3],
            sub_route: 0,
            noise: [0.0; 2],
            noise_route: 0,
            filter: [Knobs::default(); FILTERS],
            cutoff: [[0.0; 3]; FILTERS],
            series: false,
            env: [Slopes::default(); ENVS],
            env_used: [true; ENVS],
            lfo: [Lfo::default(); LFOS],
            steps: [0.0; STEPS],
            rows: [Row::default(); ROWS],
            row_count: 0,
            macros: [0.0; MACROS],
            mode: 0,
            glide: 0.0,
            velocity: 0.0,
            drift: 0.0,
            tune: 0.0,
            volume: 0.0,
            slide_used: false,
            pressure_used: false,
        };
        s.read(p, rate);
        s
    }

    /// Works the knobs out again; allocates nothing.
    pub fn read(&mut self, p: &[f32; at::COUNT], rate: f32) {
        let frames = |t: f32| seconds(t) * rate;
        self.row_count = 0;
        let (mut moved, mut read) = ([false; target::COUNT], [false; SOURCES.len()]);
        for r in 0..ROWS {
            let row = &p[at::ROW + r * at::PER_ROW..][..at::PER_ROW];
            let [source, by, target] = [row[at::SOURCE], row[at::VIA], row[at::TARGET]].map(|v| v.round() as usize);
            if source == 0 || target == 0 || row[at::AMOUNT] == 0.0 {
                continue;
            }
            let by = if by == 0 { source::ALWAYS } else { by };
            self.rows[self.row_count] = Row { source, by, target, amount: scaled(target, row[at::AMOUNT]) };
            self.row_count += 1;
            (moved[target], read[source], read[by]) = (true, true, true);
        }
        self.slide_used = read[source::SLIDE];
        self.pressure_used = read[source::PRESSURE];
        for (i, o) in self.osc.iter_mut().enumerate() {
            let k = &p[at::OSC + i * at::PER_OSC..][..at::PER_OSC];
            let shaken = |t: usize| moved[target::OSC + i * target::PER_OSC + t];
            let stacked = [k[at::UNISON].round(), k[at::BLEND], k[at::WIDTH]];
            if stacked != o.stacked {
                o.stack = Stack::new(stacked[0] as usize, stacked[1], stacked[2]);
                o.stacked = stacked;
            }
            o.table = k[at::TABLE].round() as usize;
            o.position = k[at::POSITION];
            o.scatter = p[at::SCATTER + i];
            o.pitch = k[at::OCTAVE].round() * 12.0 + k[at::SEMI].round() + k[at::FINE] * 0.01;
            o.ratio = k[at::RATIO];
            o.phase = k[at::PHASE];
            o.random = k[at::RANDOM];
            o.warp = k[at::WARP].round() as u8;
            o.bend = k[at::BEND];
            if o.bend == 0.0 && !shaken(target::OSC_WARP) && o.warp != 6 {
                o.warp = 0;
            }
            o.detune = if o.stack.count > 1 { k[at::DETUNE] } else { 0.0 };
            // Squared, so the knob's middle is as loud as it feels.
            o.level = k[at::LEVEL] * k[at::LEVEL];
            o.pan = k[at::PAN];
            o.route = k[at::ROUTE].round() as u8;
            o.ring = k[at::RING];
            o.wide = o.stack.wide || o.pan != 0.0 || shaken(target::OSC_PAN);
        }
        for t in 0..OSCS {
            for f in 0..OSCS {
                let depth = p[at::FM + t * OSCS + f];
                self.fm[t][f] = depth / std::f32::consts::TAU;
                self.wired[t][f] = depth > 0.0 || moved[target::FM + t * OSCS + f];
            }
        }
        let level = |o: usize| moved[target::OSC + o * target::PER_OSC + target::OSC_LEVEL];
        self.sort(level);
        self.sub = [p[at::SUB].round() / 3.0, p[at::SUB_OCTAVE].round() * 12.0, p[at::SUB_LEVEL].powi(2)];
        self.sub_route = p[at::SUB_ROUTE].round() as u8;
        self.noise = [p[at::NOISE], p[at::NOISE_LEVEL].powi(2)];
        self.noise_route = p[at::NOISE_ROUTE].round() as u8;
        for f in 0..FILTERS {
            let k = &p[at::FILTER + f * at::PER_FILTER..][..at::PER_FILTER];
            self.filter[f] = Knobs {
                kind: k[0].round() as u8,
                hz: 0.0,
                res: k[at::RESONANCE],
                drive: k[at::DRIVE],
                shape: k[at::DRIVE_SHAPE].round() as u8,
                mix: k[at::MIX],
            };
            self.cutoff[f] = [k[at::CUTOFF], k[at::TRACK], k[at::SWEEP] * 12.0];
        }
        self.series = p[at::SERIES] >= 0.5;
        for (i, e) in self.env.iter_mut().enumerate() {
            let k = &p[at::ENV + i * at::PER_ENV..][..at::PER_ENV];
            *e = Slopes {
                delay: frames(k[at::DELAY]),
                attack: frames(k[at::ATTACK]),
                hold: frames(k[at::HOLD]),
                decay: frames(k[at::DECAY]),
                sustain: k[at::SUSTAIN],
                release: frames(k[at::RELEASE]),
                attack_bend: k[at::ATTACK_BEND],
                decay_bend: k[at::DECAY_BEND],
            };
        }
        let sweeps = (0..FILTERS).any(|f| self.filter[f].kind != 0 && self.cutoff[f][2] != 0.0);
        self.env_used = [true, sweeps || read[source::ENV + 1], read[source::ENV + 2]];
        for (i, l) in self.lfo.iter_mut().enumerate() {
            let k = &p[at::LFO + i * at::PER_LFO..][..at::PER_LFO];
            *l = Lfo {
                shape: k[at::SHAPE].round() as usize,
                rate: k[at::RATE],
                beats: BEATS[(k[at::BEATS].round() as usize).min(BEATS.len() - 1)],
                phase: k[at::TURN],
                rise: frames(k[at::RISE]),
                mode: k[at::RUN].round() as u8,
                used: read[source::LFO + i],
            };
        }
        self.steps.copy_from_slice(&p[at::STEP..at::STEP + STEPS]);
        self.macros.copy_from_slice(&p[at::MACRO..at::MACRO + MACROS]);
        self.mode = p[at::MODE].round() as u8;
        self.glide = frames(p[at::GLIDE]);
        self.velocity = p[at::VELOCITY];
        self.drift = p[at::DRIFT];
        self.tune = p[at::TUNE];
        self.volume = if p[at::VOLUME] <= -60.0 { 0.0 } else { crate::dsp::db_to_gain(p[at::VOLUME]) };
    }

    /// Finds which oscillators run and in what order; `level` says whose level the matrix moves.
    fn sort(&mut self, level: impl Fn(usize) -> bool) {
        // Ringing takes in the oscillator before.
        let before = |o: usize| (o + OSCS - 1) % OSCS;
        let takes = |s: &Self, t: usize, f: usize| s.wired[t][f] || (s.osc[t].ring > 0.0 && before(t) == f);
        let mut needed: [bool; OSCS] = std::array::from_fn(|o| self.osc[o].level > 0.0 || level(o));
        for _ in 0..OSCS {
            for t in 0..OSCS {
                for f in 0..OSCS {
                    needed[f] |= needed[t] && takes(self, t, f);
                }
            }
        }
        let mut placed = [false; OSCS];
        (self.running, self.ring) = (0, false);
        while let Some(first) = (0..OSCS).find(|&o| needed[o] && !placed[o]) {
            let ready = |o: usize| (0..OSCS).all(|f| f == o || placed[f] || !takes(self, o, f));
            let next = (0..OSCS).find(|&o| needed[o] && !placed[o] && ready(o));
            // None is ready: they push each other round.
            self.ring |= next.is_none();
            let next = next.unwrap_or(first);
            placed[next] = true;
            self.order[self.running] = next;
            self.running += 1;
        }
        for f in 0..OSCS {
            self.osc[f].heard = (0..OSCS).any(|t| t != f && needed[t] && takes(self, t, f));
        }
    }

    /// The oscillators that run, in order.
    pub fn order(&self) -> &[usize] {
        &self.order[..self.running]
    }

    /// The oscillator that rings `o`.
    pub fn ringer(o: usize) -> usize {
        (o + OSCS - 1) % OSCS
    }
}

/// The beats an "Echo beats" value stands for.
pub fn echo_beats(v: f32) -> f32 {
    BEATS[(v.round() as usize).min(ECHO_NAMES.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_knob_target_and_source_has_a_name_of_its_own() {
        for list in [&KNOBS.map(|k| k.desc.name)[..], &TARGETS, &SOURCES] {
            let mut names = list.to_vec();
            assert!(names.iter().all(|n| !n.is_empty()));
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), list.len());
        }
        let last = GROUPS[GROUPS.len() - 1];
        assert_eq!(last.first + last.count, at::COUNT);
        assert_eq!(KNOBS[at::FILTER + at::PER_FILTER].desc.name, "Filter 2 type");
        assert_eq!(KNOBS[at::ROW].desc.name, "Row 1 source");
        assert_eq!(KNOBS[at::GLIDE].desc.name, "Glide");
        assert_eq!(TARGETS[target::LFO_RATE + 3], "LFO 4 rate");
        assert_eq!(TARGETS[target::FILTER], "Filter 1 cutoff");
        assert_eq!(SOURCES[source::MACRO], "Macro 1");
        // A knob's place packs into a byte, with room for the channel's own eight before it.
        const { assert!(at::COUNT + 8 <= 256) };
    }

    #[test]
    fn oscillators_run_after_those_that_push_them() {
        let mut p = DEEP_PARAMS.map(|d| d.default);
        let fm = |t: usize, f: usize| at::FM + t * OSCS + f;
        let s = Patch::new(&p, 48_000.0);
        assert_eq!((s.order(), s.ring), (&[0][..], false), "only A sounds");
        (p[fm(0, 1)], p[fm(1, 3)], p[fm(3, 3)]) = (2.0, 1.0, 1.0);
        let s = Patch::new(&p, 48_000.0);
        assert_eq!((s.order(), s.ring), (&[3, 1, 0][..], false), "D pushes B pushes A; C is not needed");
        assert!(s.osc[3].heard && !s.osc[0].heard);
        p[fm(3, 0)] = 1.0;
        let s = Patch::new(&p, 48_000.0);
        assert!(s.ring && s.running == 3);
    }
}
