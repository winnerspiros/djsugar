//! The bass: one voice of a body that punches down to its note, a detuned growl, and a clean sub that no filter or
//! drive touches. Notes played over each other slide; a harder note opens the filter further.

use super::deep::at;
use super::deep::filter::DRIVES;
use super::deep::patch::{BEAT_NAMES, source, target};
use super::front::{Front, Link, env, filter, knobs, link, osc, params, row, same};
use super::knobs::{Group, Knob, Shown, choice, groups, knob};
use crate::param::Desc;

const FILTERS: [&str; 5] = ["Ladder", "Low 24", "Low 12", "Band 12", "Vowel"];

/// The filter behind each of [`FILTERS`].
fn kind(v: f32) -> f32 {
    [9.0, 2.0, 1.0, 5.0, 11.0][(v.round() as usize).min(4)]
}

const LINKS: [Link; 34] = [
    link(knob("Shape", 0.0, 1.0, 0.0, Shown::Percent), &[(osc(0, at::POSITION), same)]),
    link(knob("Body", 0.0, 1.0, 0.8, Shown::Percent), &[(osc(0, at::LEVEL), same)]),
    link(knob("Sub", 0.0, 1.0, 0.0, Shown::Percent), &[(at::SUB_LEVEL, same)]),
    link(choice("Sub octave", &["Same", "One down", "Two down"], 0), &[(at::SUB_OCTAVE, |v| -v.round())]),
    link(knob("Growl", 0.0, 1.0, 0.0, Shown::Percent), &[(osc(1, at::LEVEL), same)]),
    link(knob("Growl detune", 0.0, 100.0, 25.0, Shown::Cents), &[(osc(1, at::DETUNE), same)]),
    link(knob("Growl width", 0.0, 1.0, 0.6, Shown::Percent), &[(osc(1, at::WIDTH), same)]),
    link(knob("Metal", 0.0, 8.0, 0.0, Shown::Plain), &[(at::FM + 3, same), (at::FM + 7, |v| v * 0.5)]),
    link(knob("Metal ratio", 0.5, 8.0, 1.0, Shown::Times), &[(osc(3, at::RATIO), same)]),
    link(knob("Punch", 0.0, 48.0, 12.0, Shown::Semitones), &[(row(0, at::AMOUNT), |v| (v / 48.0).sqrt())]),
    link(knob("Punch time", 0.0, 1.0, 0.15, Shown::Time), &[(env(2, at::DECAY), same)]),
    link(knob("Click", 0.0, 1.0, 0.0, Shown::Percent), &[(row(1, at::AMOUNT), |v| v * v)]),
    link(choice("Filter", &FILTERS, 0), &[(filter(0, 0), kind)]),
    link(knob("Cutoff", 16.0, 136.0, 100.0, Shown::Pitch), &[(filter(0, at::CUTOFF), same)]),
    link(knob("Resonance", 0.0, 1.0, 0.1, Shown::Percent), &[(filter(0, at::RESONANCE), same)]),
    link(knob("Filter envelope", 0.0, 8.0, 0.0, Shown::Octaves), &[(filter(0, at::SWEEP), same)]),
    link(knob("Filter decay", 0.0, 1.0, 0.3, Shown::Time), &[(env(1, at::DECAY), same)]),
    link(knob("Accent", 0.0, 1.0, 0.3, Shown::Percent), &[(row(2, at::AMOUNT), |v| v * 0.5)]),
    link(choice("Wobble beats", &BEAT_NAMES, 5), &[(at::LFO + at::BEATS, same)]),
    link(knob("Wobble rate", -6.0, 5.5, 2.0, Shown::Rate), &[(at::LFO + at::RATE, same)]),
    link(knob("Wobble", 0.0, 1.0, 0.0, Shown::Percent), &[(row(3, at::AMOUNT), |v| v * 0.6)]),
    link(choice("Drive shape", &DRIVES, 0), &[(filter(1, at::DRIVE_SHAPE), same)]),
    link(knob("Drive", 0.0, 1.0, 0.25, Shown::Percent), &[(filter(1, at::DRIVE), same)]),
    link(knob("Tone", 60.0, 136.0, 120.0, Shown::Pitch), &[(filter(1, at::CUTOFF), same)]),
    link(knob("Attack", 0.0, 1.0, 0.0, Shown::Time), &[(env(0, at::ATTACK), same)]),
    link(knob("Decay", 0.0, 1.0, 0.55, Shown::Time), &[(env(0, at::DECAY), same)]),
    link(knob("Sustain", 0.0, 1.0, 0.0, Shown::Percent), &[(env(0, at::SUSTAIN), same)]),
    link(knob("Release", 0.0, 1.0, 0.2, Shown::Time), &[(env(0, at::RELEASE), same), (env(1, at::RELEASE), same)]),
    link(knob("Decay bend", -1.0, 1.0, 0.5, Shown::Percent), &[(env(0, at::DECAY_BEND), same)]),
    link(choice("Notes over each other", &["Slide", "Strike again"], 0), &[(at::MODE, |v| 2.0 - v.round())]),
    link(knob("Glide", 0.0, 1.0, 0.2, Shown::Time), &[(at::GLIDE, same)]),
    link(knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones), &[(at::TUNE, same)]),
    link(knob("Velocity", 0.0, 1.0, 0.6, Shown::Percent), &[(at::VELOCITY, same)]),
    link(knob("Volume", -60.0, 6.0, -4.0, Shown::Decibels), &[(at::VOLUME, same)]),
];
pub const KNOBS: [Knob; LINKS.len()] = knobs(&LINKS);
pub const PARAMS: [Desc; LINKS.len()] = params(&LINKS);
pub const GROUPS: [Group; 7] = groups([
    ("Sources", 9),
    ("Punch", 3),
    ("Filter", 6),
    ("Wobble", 3),
    ("Drive", 3),
    ("Volume envelope", 5),
    ("Voice", 5),
]);
pub const GLIDE: usize = 30;

/// What no knob in front turns: the growl is four saws, the drive and tone are the second filter after the first,
/// the sub goes round both, and the matrix has the punch, the click, the accent and the wobble.
const SET: [(usize, f32); 23] = [
    (osc(1, at::POSITION), 2.0 / 3.0),
    (osc(1, at::UNISON), 4.0),
    (osc(1, at::BLEND), 1.0),
    (osc(1, at::RANDOM), 1.0),
    (at::NOISE, -0.3),
    (at::NOISE_ROUTE, 1.0),
    (filter(0, at::TRACK), 0.3),
    (filter(1, 0), 1.0),
    (filter(1, at::RESONANCE), 0.0),
    (at::SERIES, 1.0),
    (env(1, at::ATTACK), 0.0),
    (env(2, at::ATTACK), 0.0),
    (env(2, at::DECAY_BEND), 0.8),
    (row(0, at::SOURCE), (source::ENV + 2) as f32),
    (row(0, at::TARGET), target::PITCH as f32),
    (row(1, at::SOURCE), (source::ENV + 2) as f32),
    (row(1, at::TARGET), target::NOISE as f32),
    (row(2, at::SOURCE), (source::ENV + 1) as f32),
    (row(2, at::VIA), source::VELOCITY as f32),
    (row(2, at::TARGET), target::FILTER as f32),
    (row(3, at::SOURCE), source::LFO as f32),
    (row(3, at::TARGET), target::FILTER as f32),
    (at::LFO + at::RUN, 0.0),
];

pub fn new(rate: f32) -> Front {
    Front::new(rate, &LINKS, &SET)
}
