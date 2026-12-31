//! The trio: three plain oscillators, one filter, one LFO. Quick to set, with the third able to push or ring the
//! others.

use super::deep::at;
use super::deep::patch::{BEAT_NAMES, MODES, source, target};
use super::front::{Front, Link, env, filter, knobs, link, osc, params, row, same};
use super::knobs::{Group, Knob, Shown, choice, groups, knob};
use crate::param::Desc;

/// The oscillator behind the third: the one that can ring the first.
const THIRD: usize = 3;

const SHAPES: [&str; 5] = ["Sine", "Triangle", "Saw", "Square", "Pulse"];
const FILTERS: [&str; 8] = ["Off", "Low 12", "Low 24", "High 12", "High 24", "Band 12", "Band 24", "Notch"];

/// The place in the basic table, a pulse being a square leant over.
fn place(shape: f32) -> f32 {
    shape.round().min(3.0) / 3.0
}

fn lean(shape: f32) -> f32 {
    f32::from(shape > 3.5) * 0.52
}

macro_rules! voice {
    ($n:literal, $o:expr, $shape:expr, $level:expr, $coarse:expr, $fine:expr) => {
        [
            link(
                choice(concat!("Shape ", $n), &SHAPES, $shape),
                &[(osc($o, at::POSITION), place), (osc($o, at::BEND), lean)],
            ),
            link(
                knob(concat!("Coarse ", $n), -48.0, 48.0, $coarse, Shown::Semitones),
                &[(osc($o, at::OCTAVE), |v| (v.round() / 12.0).trunc()), (osc($o, at::SEMI), |v| v.round() % 12.0)],
            ),
            link(knob(concat!("Fine ", $n), -100.0, 100.0, $fine, Shown::Cents), &[(osc($o, at::FINE), same)]),
            link(knob(concat!("Phase ", $n), 0.0, 1.0, 0.0, Shown::Turn), &[(osc($o, at::PHASE), same)]),
            link(knob(concat!("Level ", $n), 0.0, 1.0, $level, Shown::Percent), &[(osc($o, at::LEVEL), same)]),
            link(knob(concat!("Pan ", $n), -1.0, 1.0, 0.0, Shown::Pan), &[(osc($o, at::PAN), same)]),
        ]
    };
}

const LINKS: [Link; 43] = {
    let [a, b, c] =
        [voice!(1, 0, 2, 0.6, 0.0, 0.0), voice!(2, 1, 2, 0.6, 0.0, 7.0), voice!(3, THIRD, 3, 0.4, -12.0, 0.0)];
    let rest = [
        link(
            knob("Copies", 1.0, 8.0, 1.0, Shown::Whole),
            &[(osc(0, at::UNISON), same), (osc(1, at::UNISON), same), (osc(THIRD, at::UNISON), same)],
        ),
        link(
            knob("Detune", 0.0, 100.0, 15.0, Shown::Cents),
            &[(osc(0, at::DETUNE), same), (osc(1, at::DETUNE), same), (osc(THIRD, at::DETUNE), same)],
        ),
        link(knob("3 pushes 1 and 2", 0.0, 8.0, 0.0, Shown::Plain), &[(at::FM + 3, same), (at::FM + 7, same)]),
        link(knob("3 rings 1", 0.0, 1.0, 0.0, Shown::Percent), &[(osc(0, at::RING), same)]),
        link(choice("Filter", &FILTERS, 2), &[(filter(0, 0), same)]),
        link(knob("Cutoff", 16.0, 136.0, 100.0, Shown::Pitch), &[(filter(0, at::CUTOFF), same)]),
        link(knob("Resonance", 0.0, 1.0, 0.1, Shown::Percent), &[(filter(0, at::RESONANCE), same)]),
        link(knob("Key track", 0.0, 1.0, 0.3, Shown::Percent), &[(filter(0, at::TRACK), same)]),
        link(knob("Filter envelope", -8.0, 8.0, 1.5, Shown::Octaves), &[(filter(0, at::SWEEP), same)]),
        link(knob("Filter attack", 0.0, 1.0, 0.0, Shown::Time), &[(env(1, at::ATTACK), same)]),
        link(knob("Filter decay", 0.0, 1.0, 0.33, Shown::Time), &[(env(1, at::DECAY), same)]),
        link(knob("Filter sustain", 0.0, 1.0, 0.2, Shown::Percent), &[(env(1, at::SUSTAIN), same)]),
        link(knob("Attack", 0.0, 1.0, 0.05, Shown::Time), &[(env(0, at::ATTACK), same)]),
        link(knob("Decay", 0.0, 1.0, 0.35, Shown::Time), &[(env(0, at::DECAY), same)]),
        link(knob("Sustain", 0.0, 1.0, 0.8, Shown::Percent), &[(env(0, at::SUSTAIN), same)]),
        link(knob("Release", 0.0, 1.0, 0.3, Shown::Time), &[(env(0, at::RELEASE), same), (env(1, at::RELEASE), same)]),
        link(knob("LFO rate", -6.0, 5.5, 2.3, Shown::Rate), &[(at::LFO + at::RATE, same)]),
        link(choice("LFO beats", &BEAT_NAMES, 0), &[(at::LFO + at::BEATS, same)]),
        link(knob("LFO to pitch", 0.0, 1.0, 0.0, Shown::Percent), &[(row(0, at::AMOUNT), |v| v * 0.5)]),
        link(knob("LFO to cutoff", 0.0, 1.0, 0.0, Shown::Percent), &[(row(1, at::AMOUNT), |v| v * 0.5)]),
        link(knob("LFO to volume", 0.0, 1.0, 0.0, Shown::Percent), &[(row(2, at::AMOUNT), same)]),
        link(choice("Voices", &MODES, 0), &[(at::MODE, same)]),
        link(knob("Glide", 0.0, 1.0, 0.0, Shown::Time), &[(at::GLIDE, same)]),
        link(knob("Volume", -60.0, 6.0, -9.0, Shown::Decibels), &[(at::VOLUME, same)]),
        link(knob("Room", 0.0, 1.0, 0.0, Shown::Percent), &[(at::ROOM, same)]),
    ];
    let mut out = [rest[0]; 43];
    let mut i = 0;
    while i < out.len() {
        out[i] = if i < 6 {
            a[i]
        } else if i < 12 {
            b[i - 6]
        } else if i < 18 {
            c[i - 12]
        } else {
            rest[i - 18]
        };
        i += 1;
    }
    out
};
pub const KNOBS: [Knob; LINKS.len()] = knobs(&LINKS);
pub const PARAMS: [Desc; LINKS.len()] = params(&LINKS);
pub const GROUPS: [Group; 9] = groups([
    ("Oscillator 1", 6),
    ("Oscillator 2", 6),
    ("Oscillator 3", 6),
    ("Together", 4),
    ("Filter", 8),
    ("Volume envelope", 4),
    ("LFO", 5),
    ("Voice", 3),
    ("Effects", 1),
]);
pub const MODE: usize = 39;
pub const GLIDE: usize = 40;

/// What no knob in front turns.
const SET: [(usize, f32); 10] = [
    (osc(0, at::WARP), 5.0),
    (osc(1, at::WARP), 5.0),
    (osc(THIRD, at::WARP), 5.0),
    (row(0, at::SOURCE), source::LFO as f32),
    (row(0, at::TARGET), target::PITCH as f32),
    (row(1, at::SOURCE), source::LFO as f32),
    (row(1, at::TARGET), target::FILTER as f32),
    (row(2, at::SOURCE), source::LFO as f32),
    (row(2, at::TARGET), target::VOLUME as f32),
    (at::LFO + at::RUN, 0.0),
];

pub fn new(rate: f32) -> Front {
    Front::new(rate, &LINKS, &SET)
}
