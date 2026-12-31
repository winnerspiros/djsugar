//! The knobs of a channel's shape: how its voices are shared out, its filter, what touch and key move, and for each
//! of volume, cutoff, resonance, pitch and pan an envelope and an LFO of their own.

use crate::instrument::knobs::{Group, Knob, Shown, choice, descs, groups, knob};
use crate::param::Desc;

/// The places of the knobs in [`KNOBS`].
pub mod at {
    pub const VOICES: usize = 0;
    pub const MODE: usize = 1;
    pub const GLIDE: usize = 2;
    pub const GLIDE_WHEN: usize = 3;
    pub const FILTER: usize = 4;
    pub const CUTOFF: usize = 5;
    pub const RESONANCE: usize = 6;
    pub const MIDDLE: usize = 7;
    pub const KEY_VOLUME: usize = 8;
    pub const KEY_PAN: usize = 9;
    pub const KEY_CUTOFF: usize = 10;
    pub const KEY_RESONANCE: usize = 11;
    pub const KEY_TIME: usize = 12;
    pub const TOUCH_PAN: usize = 13;
    pub const TOUCH_CUTOFF: usize = 14;
    pub const TOUCH_RESONANCE: usize = 15;
    pub const TOUCH_TIME: usize = 16;
    /// The first of the [`super::PARTS`]' knobs, and how many each has: these, in this order.
    pub const PART: usize = 17;
    pub const PER_PART: usize = 14;
    /// How far the envelope moves its part; for the volume, whether it has one.
    pub const AMOUNT: usize = 0;
    pub const DELAY: usize = 1;
    pub const ATTACK: usize = 2;
    pub const HOLD: usize = 3;
    pub const DECAY: usize = 4;
    pub const SUSTAIN: usize = 5;
    pub const RELEASE: usize = 6;
    pub const TENSION: usize = 7;
    pub const LFO: usize = 8;
    pub const RATE: usize = 9;
    pub const SYNC: usize = 10;
    pub const WAVE: usize = 11;
    pub const RISE: usize = 12;
    /// Whether the LFO starts with each note or runs on under them all.
    pub const FREE: usize = 13;
    pub const COUNT: usize = PART + super::PARTS.len() * PER_PART;
}

/// What an envelope and an LFO each move, in the order of their knobs.
pub const PARTS: [&str; 5] = ["Volume", "Cutoff", "Resonance", "Pitch", "Pan"];
pub const VOLUME: usize = 0;
pub const CUTOFF: usize = 1;
pub const RESONANCE: usize = 2;
pub const PITCH: usize = 3;
pub const PAN: usize = 4;

/// Voices kept: the most a channel sounds at once.
pub const MOST_VOICES: usize = 16;
pub const MODES: [&str; 3] = ["Many notes", "One, struck anew", "One, joined"];
pub const FILTERS: [&str; 7] = ["Off", "Low 12", "Low 24", "High 12", "High 24", "Band", "Notch"];
pub const WAVES: [&str; 6] = ["Sine", "Triangle", "Square", "Rise", "Fall", "Random"];
/// An LFO's turns in time with the song, and the beats each lasts.
pub const SYNCS: [&str; 11] =
    ["Off", "4 bars", "2 bars", "1 bar", "1/2", "1/4", "1/8", "1/8T", "1/16", "1/16T", "1/32"];
pub const SYNC_BEATS: [f64; 11] = [0.0, 16.0, 8.0, 4.0, 2.0, 1.0, 0.5, 1.0 / 3.0, 0.25, 1.0 / 6.0, 0.125];
/// The cutoff's lowest and highest key: 20 Hz and 20 kHz.
pub const LOW: f32 = 15.5;
pub const HIGH: f32 = 135.1;

macro_rules! part {
    ($name:literal, $amount:expr, $sustain:expr, $lfo:expr) => {
        [
            $amount,
            knob(concat!($name, " delay"), 0.0, 1.0, 0.0, Shown::Time),
            knob(concat!($name, " attack"), 0.0, 1.0, 0.05, Shown::Time),
            knob(concat!($name, " hold"), 0.0, 1.0, 0.0, Shown::Time),
            knob(concat!($name, " decay"), 0.0, 1.0, 0.35, Shown::Time),
            knob(concat!($name, " sustain"), 0.0, 1.0, $sustain, Shown::Percent),
            knob(concat!($name, " release"), 0.0, 1.0, 0.27, Shown::Time),
            knob(concat!($name, " tension"), -1.0, 1.0, 0.0, Shown::Percent),
            $lfo,
            knob(concat!($name, " LFO rate"), -5.0, 5.0, 2.0, Shown::Rate),
            choice(concat!($name, " LFO in time"), &SYNCS, 0),
            choice(concat!($name, " LFO shape"), &WAVES, 0),
            knob(concat!($name, " LFO rise"), 0.0, 1.0, 0.0, Shown::Time),
            choice(concat!($name, " LFO starts"), &["Each note", "Runs on"], 0),
        ]
    };
}

/// Each part's own knobs.
const PART_KNOBS: [[Knob; at::PER_PART]; PARTS.len()] = [
    part!(
        "Volume",
        choice("Volume envelope", &["Off", "On"], 0),
        1.0,
        knob("Volume LFO", 0.0, 1.0, 0.0, Shown::Percent)
    ),
    part!(
        "Cutoff",
        knob("Cutoff envelope", -8.0, 8.0, 0.0, Shown::Octaves),
        0.0,
        knob("Cutoff LFO", 0.0, 4.0, 0.0, Shown::Octaves)
    ),
    part!(
        "Resonance",
        knob("Resonance envelope", -1.0, 1.0, 0.0, Shown::Percent),
        0.0,
        knob("Resonance LFO", 0.0, 1.0, 0.0, Shown::Percent)
    ),
    part!(
        "Pitch",
        knob("Pitch envelope", -48.0, 48.0, 0.0, Shown::Semitones),
        0.0,
        knob("Pitch LFO", 0.0, 12.0, 0.0, Shown::Fine)
    ),
    part!(
        "Pan",
        knob("Pan envelope", -1.0, 1.0, 0.0, Shown::Percent),
        0.0,
        knob("Pan LFO", 0.0, 1.0, 0.0, Shown::Percent)
    ),
];

pub const KNOBS: [Knob; at::COUNT] = {
    let first = [
        knob("Voices", 1.0, MOST_VOICES as f32, MOST_VOICES as f32, Shown::Whole),
        choice("Notes", &MODES, 0),
        knob("Portamento", 0.0, 0.6, 0.0, Shown::Time),
        choice("Portamento on", &["Every note", "Joined notes"], 0),
        choice("Filter", &FILTERS, 0),
        knob("Cutoff", LOW, HIGH, HIGH, Shown::Pitch),
        knob("Resonance", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Middle key", 0.0, 127.0, 60.0, Shown::Key),
        knob("Key to volume", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Key to pan", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Key to cutoff", -2.0, 2.0, 0.0, Shown::Percent),
        knob("Key to resonance", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Key to times", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Touch to pan", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Touch to cutoff", -8.0, 8.0, 0.0, Shown::Octaves),
        knob("Touch to resonance", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Touch to times", -1.0, 1.0, 0.0, Shown::Percent),
    ];
    let mut out = [first[0]; at::COUNT];
    let mut i = 0;
    while i < at::PART {
        out[i] = first[i];
        i += 1;
    }
    let mut p = 0;
    while p < PARTS.len() {
        let mut k = 0;
        while k < at::PER_PART {
            out[at::PART + p * at::PER_PART + k] = PART_KNOBS[p][k];
            k += 1;
        }
        p += 1;
    }
    out
};
pub const PARAMS: [Desc; at::COUNT] = descs(&KNOBS);

/// The knobs by section.
pub const GROUPS: [Group; 9] = groups([
    ("Notes", 4),
    ("Filter", 3),
    ("Key", 6),
    ("Touch", 4),
    (PARTS[0], at::PER_PART),
    (PARTS[1], at::PER_PART),
    (PARTS[2], at::PER_PART),
    (PARTS[3], at::PER_PART),
    (PARTS[4], at::PER_PART),
]);

/// Where knob `k` of part `p` is.
pub const fn part(p: usize, k: usize) -> usize {
    at::PART + p * at::PER_PART + k
}
