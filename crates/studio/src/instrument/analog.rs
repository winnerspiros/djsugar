//! The analog: how the keyboards of the seventies and eighties were laid out. One oscillator gives a saw and a pulse
//! at once, the pulse as wide as it is set or moved; a second can be tied to its own note and swept against it
//! (sync), or push the first; a sub and noise beside them; then a high-pass, a ladder and an envelope for it. No two
//! notes are quite alike, as far as the drift says.

use super::deep::at;
use super::deep::modulate::SHAPES as WAVES;
use super::deep::patch::{BEAT_NAMES, MODES, source, target};
use super::front::{Front, Link, env, filter, knobs, link, osc, params, row, same};
use super::knobs::{Group, Knob, Shown, choice, groups, knob};
use crate::param::Desc;

/// The deep synth's oscillators behind: the saw, the pulse and the second.
const SAW: usize = 0;
const PULSE: usize = 1;
const SECOND: usize = 2;

const SHAPES: [&str; 4] = ["Sine", "Triangle", "Saw", "Square"];
const FILTERS: [&str; 6] = ["Ladder", "Low 12", "Low 24", "Band 12", "High 24", "Off"];

/// The filter behind each of [`FILTERS`].
fn kind(v: f32) -> f32 {
    [9.0, 1.0, 2.0, 5.0, 4.0, 0.0][(v.round() as usize).min(FILTERS.len() - 1)]
}

/// How far a square leans over to be high for `wide` of its turn.
fn lean(wide: f32) -> f32 {
    ((0.5 - wide) / 0.48).clamp(0.0, 1.0)
}

/// Every oscillator's knob `k`.
macro_rules! all {
    ($k:expr, $f:expr) => {
        &[(osc(SAW, $k), $f), (osc(PULSE, $k), $f), (osc(SECOND, $k), $f)]
    };
}

const LINKS: [Link; 48] = [
    link(knob("Saw", 0.0, 1.0, 0.7, Shown::Percent), &[(osc(SAW, at::LEVEL), same)]),
    link(knob("Pulse", 0.0, 1.0, 0.0, Shown::Percent), &[(osc(PULSE, at::LEVEL), same)]),
    link(knob("Pulse width", 0.04, 0.5, 0.5, Shown::Percent), &[(osc(PULSE, at::BEND), lean)]),
    link(choice("Second shape", &SHAPES, 2), &[(osc(SECOND, at::POSITION), |v| v.round() / 3.0)]),
    link(knob("Second level", 0.0, 1.0, 0.0, Shown::Percent), &[(osc(SECOND, at::LEVEL), same)]),
    link(
        knob("Coarse", -36.0, 36.0, 0.0, Shown::Semitones),
        &[(osc(SECOND, at::OCTAVE), |v| (v.round() / 12.0).trunc()), (osc(SECOND, at::SEMI), |v| v.round() % 12.0)],
    ),
    link(knob("Fine", -100.0, 100.0, 6.0, Shown::Cents), &[(osc(SECOND, at::FINE), same)]),
    link(knob("Sync", 0.0, 1.0, 0.0, Shown::Percent), &[(osc(SECOND, at::BEND), same)]),
    link(knob("Sync sweep", 0.0, 1.0, 0.0, Shown::Percent), &[(row(0, at::AMOUNT), same)]),
    link(
        knob("Second pushes first", 0.0, 1.0, 0.0, Shown::Percent),
        &[(at::FM + SECOND, |v| v * v * 6.0), (at::FM + 4 + SECOND, |v| v * v * 6.0)],
    ),
    link(knob("Sub", 0.0, 1.0, 0.0, Shown::Percent), &[(at::SUB_LEVEL, same)]),
    link(choice("Sub octave", &["One down", "Two down"], 0), &[(at::SUB_OCTAVE, |v| -1.0 - v.round())]),
    link(choice("Sub shape", &SHAPES, 3), &[(at::SUB, same)]),
    link(knob("Noise", 0.0, 1.0, 0.0, Shown::Percent), &[(at::NOISE_LEVEL, same)]),
    link(knob("Noise colour", -1.0, 1.0, 0.0, Shown::Percent), &[(at::NOISE, same)]),
    link(knob("Low cut", 16.0, 110.0, 22.0, Shown::Pitch), &[(filter(0, at::CUTOFF), same)]),
    link(choice("Filter", &FILTERS, 0), &[(filter(1, 0), kind)]),
    link(knob("Cutoff", 16.0, 136.0, 96.0, Shown::Pitch), &[(filter(1, at::CUTOFF), same)]),
    link(knob("Resonance", 0.0, 1.0, 0.15, Shown::Percent), &[(filter(1, at::RESONANCE), same)]),
    link(knob("Drive", 0.0, 1.0, 0.1, Shown::Percent), &[(filter(1, at::DRIVE), same)]),
    link(knob("Key track", 0.0, 1.0, 0.4, Shown::Percent), &[(filter(1, at::TRACK), same)]),
    link(knob("Filter envelope", -8.0, 8.0, 1.5, Shown::Octaves), &[(filter(1, at::SWEEP), same)]),
    link(knob("Filter attack", 0.0, 1.0, 0.0, Shown::Time), &[(env(1, at::ATTACK), same)]),
    link(knob("Filter decay", 0.0, 1.0, 0.4, Shown::Time), &[(env(1, at::DECAY), same)]),
    link(knob("Filter sustain", 0.0, 1.0, 0.3, Shown::Percent), &[(env(1, at::SUSTAIN), same)]),
    link(knob("Filter release", 0.0, 1.0, 0.3, Shown::Time), &[(env(1, at::RELEASE), same)]),
    link(knob("Attack", 0.0, 1.0, 0.03, Shown::Time), &[(env(0, at::ATTACK), same)]),
    link(knob("Decay", 0.0, 1.0, 0.4, Shown::Time), &[(env(0, at::DECAY), same)]),
    link(knob("Sustain", 0.0, 1.0, 0.8, Shown::Percent), &[(env(0, at::SUSTAIN), same)]),
    link(knob("Release", 0.0, 1.0, 0.3, Shown::Time), &[(env(0, at::RELEASE), same)]),
    link(choice("LFO shape", WAVES.split_at(7).0, 1), &[(at::LFO + at::SHAPE, same)]),
    link(knob("LFO rate", -6.0, 5.5, 0.0, Shown::Rate), &[(at::LFO + at::RATE, same)]),
    link(choice("LFO beats", &BEAT_NAMES, 0), &[(at::LFO + at::BEATS, same)]),
    link(knob("LFO rise", 0.0, 1.0, 0.0, Shown::Time), &[(at::LFO + at::RISE, same)]),
    link(knob("LFO to width", 0.0, 1.0, 0.0, Shown::Percent), &[(row(1, at::AMOUNT), |v| v * 0.9)]),
    link(knob("LFO to pitch", 0.0, 1.0, 0.0, Shown::Percent), &[(row(2, at::AMOUNT), |v| v * 0.5)]),
    link(knob("LFO to cutoff", 0.0, 1.0, 0.0, Shown::Percent), &[(row(3, at::AMOUNT), |v| v * 0.5)]),
    link(knob("Copies", 1.0, 8.0, 1.0, Shown::Whole), all!(at::UNISON, same)),
    link(knob("Detune", 0.0, 100.0, 14.0, Shown::Cents), all!(at::DETUNE, same)),
    link(knob("Width", 0.0, 1.0, 0.7, Shown::Percent), all!(at::WIDTH, same)),
    link(knob("Drift", 0.0, 1.0, 0.25, Shown::Percent), &[(at::DRIFT, same)]),
    link(choice("Voices", &MODES, 0), &[(at::MODE, same)]),
    link(knob("Glide", 0.0, 1.0, 0.0, Shown::Time), &[(at::GLIDE, same)]),
    link(knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones), &[(at::TUNE, same)]),
    link(knob("Velocity", 0.0, 1.0, 0.6, Shown::Percent), &[(at::VELOCITY, same)]),
    link(knob("Velocity to cutoff", 0.0, 1.0, 0.15, Shown::Percent), &[(row(4, at::AMOUNT), |v| v * 0.5)]),
    link(knob("Chorus", 0.0, 1.0, 0.0, Shown::Percent), &[(at::CHORUS, same)]),
    link(knob("Volume", -60.0, 6.0, -8.0, Shown::Decibels), &[(at::VOLUME, same)]),
];
pub const KNOBS: [Knob; LINKS.len()] = knobs(&LINKS);
pub const PARAMS: [Desc; LINKS.len()] = params(&LINKS);
pub const GROUPS: [Group; 8] = groups([
    ("Oscillator 1", 3),
    ("Oscillator 2", 7),
    ("Sub and noise", 5),
    ("Filter", 7),
    ("Filter envelope", 4),
    ("Volume envelope", 4),
    ("LFO", 7),
    ("Voice", 11),
]);

/// The knobs by name, for the presets.
pub mod knob_at {
    pub const SAW: usize = 0;
    pub const PULSE: usize = 1;
    pub const WIDE: usize = 2;
    pub const SHAPE: usize = 3;
    pub const SECOND: usize = 4;
    pub const COARSE: usize = 5;
    pub const FINE: usize = 6;
    pub const SYNC: usize = 7;
    pub const SYNC_SWEEP: usize = 8;
    pub const PUSH: usize = 9;
    pub const SUB: usize = 10;
    pub const SUB_OCTAVE: usize = 11;
    pub const SUB_SHAPE: usize = 12;
    pub const NOISE: usize = 13;
    pub const COLOUR: usize = 14;
    pub const LOW_CUT: usize = 15;
    pub const FILTER: usize = 16;
    pub const CUTOFF: usize = 17;
    pub const RESONANCE: usize = 18;
    pub const DRIVE: usize = 19;
    pub const TRACK: usize = 20;
    pub const SWEEP: usize = 21;
    pub const F_ATTACK: usize = 22;
    pub const F_DECAY: usize = 23;
    pub const F_SUSTAIN: usize = 24;
    pub const F_RELEASE: usize = 25;
    pub const ATTACK: usize = 26;
    pub const DECAY: usize = 27;
    pub const SUSTAIN: usize = 28;
    pub const RELEASE: usize = 29;
    pub const LFO: usize = 30;
    pub const RATE: usize = 31;
    pub const BEATS: usize = 32;
    pub const RISE: usize = 33;
    pub const TO_WIDTH: usize = 34;
    pub const VIBRATO: usize = 35;
    pub const TO_CUTOFF: usize = 36;
    pub const COPIES: usize = 37;
    pub const DETUNE: usize = 38;
    pub const WIDTH: usize = 39;
    pub const DRIFT: usize = 40;
    pub const MODE: usize = 41;
    pub const GLIDE: usize = 42;
    pub const CHORUS: usize = 46;
}

/// What no knob in front turns: the pulse is a square that leans, the second stops and starts again with its note,
/// and the high-pass stands before the other filter.
const SET: [(usize, f32); 21] = [
    (osc(SAW, at::POSITION), 2.0 / 3.0),
    (osc(SAW, at::RANDOM), 1.0),
    (osc(PULSE, at::POSITION), 1.0),
    (osc(PULSE, at::WARP), 5.0),
    (osc(PULSE, at::RANDOM), 1.0),
    (osc(SECOND, at::WARP), 1.0),
    (osc(SECOND, at::RANDOM), 1.0),
    (at::SUB_ROUTE, 0.0),
    (filter(0, 0), 3.0),
    (at::SERIES, 1.0),
    (at::LFO + at::RUN, 0.0),
    (row(0, at::SOURCE), (source::ENV + 1) as f32),
    (row(0, at::TARGET), (target::OSC + SECOND * target::PER_OSC + target::OSC_WARP) as f32),
    (row(1, at::SOURCE), source::LFO as f32),
    (row(1, at::TARGET), (target::OSC + PULSE * target::PER_OSC + target::OSC_WARP) as f32),
    (row(2, at::SOURCE), source::LFO as f32),
    (row(2, at::TARGET), target::PITCH as f32),
    (row(3, at::SOURCE), source::LFO as f32),
    (row(3, at::TARGET), (target::FILTER + 3) as f32),
    (row(4, at::SOURCE), source::VELOCITY as f32),
    (row(4, at::TARGET), (target::FILTER + 3) as f32),
];

pub fn new(rate: f32) -> Front {
    Front::new(rate, &LINKS, &SET)
}

#[cfg(test)]
mod tests {
    use super::knob_at as k;
    use super::*;
    use crate::instrument::Instrument;

    const HZ: f32 = 48_000.0;

    /// A held A, its filters open and nothing moving, with these knobs turned.
    fn held(turned: &[(usize, f32)]) -> Vec<f32> {
        let mut a = new(HZ);
        let still =
            [(k::DRIFT, 0.0), (k::FILTER, 5.0), (k::LOW_CUT, 16.0), (k::ATTACK, 0.0), (k::SUSTAIN, 1.0), (k::SAW, 0.0)];
        still.iter().chain(turned).for_each(|&(i, v)| a.set(i, v));
        a.note_on(57, 1.0);
        let (mut l, mut r) = (vec![0.0; 14_400], vec![0.0; 14_400]);
        l.chunks_mut(64).zip(r.chunks_mut(64)).for_each(|(l, r)| a.render(l, r));
        l.split_off(4800)
    }

    fn at_hz(x: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let hann = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let (s, c) = (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(HZ)).sin_cos();
            (re, im) = (re + f64::from(*v) * hann * c, im + f64::from(*v) * hann * s);
        }
        (re.hypot(im) * 2.0 / x.len() as f64) as f32
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_pulse_is_as_wide_as_it_is_set() {
        // High for a quarter of its turn, every fourth harmonic is missing; for a half, every second.
        let quarter = held(&[(k::PULSE, 1.0), (k::WIDE, 0.25)]);
        let one = at_hz(&quarter, 220.0);
        assert!(at_hz(&quarter, 880.0) < one * 0.02 && at_hz(&quarter, 440.0) > one * 0.6);
        let half = held(&[(k::PULSE, 1.0), (k::WIDE, 0.5)]);
        assert!(at_hz(&half, 440.0) < at_hz(&half, 220.0) * 0.01);
        // Moved by the LFO, it is never the same for long.
        let moved = held(&[(k::PULSE, 1.0), (k::WIDE, 0.3), (k::RATE, 2.5), (k::TO_WIDTH, 0.5)]);
        let (a, b) = (at_hz(&moved[..2400], 880.0), at_hz(&moved[4200..6600], 880.0));
        assert!((a - b).abs() > 0.02, "{a} {b}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_second_tied_to_its_note_keeps_its_pitch_and_changes_its_colour() {
        let plain = held(&[(k::SECOND, 1.0), (k::SHAPE, 0.0), (k::FINE, 0.0)]);
        let tied = held(&[(k::SECOND, 1.0), (k::SHAPE, 0.0), (k::FINE, 0.0), (k::SYNC, 0.35)]);
        // All of it still stands on the note's harmonics, now with many of them.
        let between = [330.0, 550.0, 770.0].map(|hz| at_hz(&tied, hz)).into_iter().fold(0.0, f32::max);
        assert!(between < 0.01, "{between}");
        assert!(at_hz(&tied, 660.0) > 0.1 && at_hz(&plain, 660.0) < 0.01);
        let up = held(&[(k::SECOND, 1.0), (k::SHAPE, 0.0), (k::FINE, 0.0), (k::COARSE, 19.0)]);
        assert!(at_hz(&up, 659.3) > at_hz(&up, 220.0) * 20.0, "nineteen semitones over");
    }
}
