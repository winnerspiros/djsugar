//! The analog's presets.

use super::{Engine, Family, Preset};
use crate::instrument::analog::knob_at as at;

const fn analog(name: &'static str, family: Family, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family, engine: Engine::Analog, knobs, rows: &[], volume: Some(volume) }
}

/// Knobs by name.
macro_rules! k {
    ($($knob:ident $v:literal)*) => { &[$((at::$knob, $v as f32)),*] };
}

// Pitches are keys: 60 is 262 Hz, 84 is 1 kHz, 108 is 4.2 kHz. Times: 0.1 is 10 ms, 0.3 a quarter of a second, 0.5 a
// second and a quarter. Filters: 0 ladder, 1 low 12, 2 low 24, 3 band, 4 high 24, 5 off.
pub const PRESETS: [Preset; 24] = [
    analog(
        "Fat ladder",
        Family::Bass,
        1.5,
        k!(SECOND 0.6 COARSE -12 FINE 5 CUTOFF 62 RESONANCE 0.25 SWEEP 2.5 F_DECAY 0.35 F_SUSTAIN 0.15 DRIVE 0.3 MODE 1 WIDTH 0),
    ),
    analog(
        "Taurus floor",
        Family::Bass,
        1.0,
        k!(SECOND 0.7 COARSE -12 SUB 0.5 SUB_SHAPE 1 SUB_OCTAVE 1 TRACK 0.2 CUTOFF 56 RESONANCE 0.1 SWEEP 1.5 F_DECAY 0.5 DRIVE 0.4 MODE 2 GLIDE 0.16 WIDTH 0),
    ),
    analog(
        "Rubber pulse",
        Family::Bass,
        2.5,
        k!(SAW 0 PULSE 0.8 WIDE 0.3 SUB 0.5 CUTOFF 60 RESONANCE 0.4 SWEEP 2.8 F_DECAY 0.27 F_SUSTAIN 0 DECAY 0.45 SUSTAIN 0.4 RELEASE 0.18),
    ),
    analog(
        "Silver squelch",
        Family::Bass,
        0.5,
        k!(SAW 0.8 CUTOFF 54 RESONANCE 0.8 SWEEP 3.5 F_DECAY 0.3 F_SUSTAIN 0 DRIVE 0.5 MODE 2 GLIDE 0.13 RELEASE 0.12 DRIFT 0.1 WIDTH 0),
    ),
    analog(
        "Sync bass",
        Family::Bass,
        2.5,
        k!(SAW 0.4 SECOND 0.7 SHAPE 2 FINE 0 SYNC 0.15 SYNC_SWEEP 0.4 F_DECAY 0.33 F_SUSTAIN 0.1 CUTOFF 84 SUB 0.4 MODE 1 WIDTH 0),
    ),
    analog(
        "Solo sync",
        Family::Lead,
        -7.5,
        k!(SAW 0.2 SECOND 0.8 SHAPE 2 FINE 0 SYNC 0.25 SYNC_SWEEP 0.55 F_ATTACK 0.1 F_DECAY 0.55 F_SUSTAIN 0.3 CUTOFF 118 SWEEP 0 MODE 2 GLIDE 0.15 CHORUS 0.2),
    ),
    analog(
        "Lucky solo",
        Family::Lead,
        -7.0,
        k!(SAW 0.6 PULSE 0.4 SECOND 0.6 SHAPE 3 FINE 7 CUTOFF 92 RESONANCE 0.3 SWEEP 1.2 MODE 2 GLIDE 0.2 VIBRATO 0.22 RATE 2.4 RISE 0.45 DRIFT 0.4),
    ),
    analog(
        "Pulse singer",
        Family::Lead,
        -5.5,
        k!(SAW 0 PULSE 0.8 WIDE 0.3 TO_WIDTH 0.35 RATE -0.5 CUTOFF 98 SWEEP 0.8 MODE 1 GLIDE 0.12 CHORUS 0.35),
    ),
    analog(
        "Eight saws",
        Family::Lead,
        -6.5,
        k!(SAW 0.7 SECOND 0.6 COARSE 12 COPIES 8 DETUNE 26 WIDTH 1 CUTOFF 122 SWEEP 0.5 LOW_CUT 48 RELEASE 0.35 DRIVE 0),
    ),
    analog(
        "Bitter lead",
        Family::Lead,
        -6.5,
        k!(SAW 0.7 SECOND 0.3 SHAPE 0 COARSE 19 PUSH 0.55 CUTOFF 100 RESONANCE 0.35 DRIVE 0.6 MODE 2 GLIDE 0.14),
    ),
    analog(
        "Island strings",
        Family::Strings,
        -4.5,
        k!(SAW 0.6 PULSE 0.4 WIDE 0.35 TO_WIDTH 0.3 RATE -1 LOW_CUT 52 CUTOFF 104 RESONANCE 0 SWEEP 0.5 ATTACK 0.36 RELEASE 0.42 CHORUS 0.8 FILTER 2),
    ),
    analog(
        "Solid brass",
        Family::Strings,
        -6.5,
        k!(SECOND 0.7 FINE 9 CUTOFF 66 RESONANCE 0.12 SWEEP 3 F_ATTACK 0.17 F_DECAY 0.45 F_SUSTAIN 0.55 ATTACK 0.1 RELEASE 0.26 DRIFT 0.5 CHORUS 0.25),
    ),
    analog(
        "Horn of plenty",
        Family::Strings,
        -8.0,
        k!(PULSE 0.4 WIDE 0.4 SUB 0.4 CUTOFF 60 SWEEP 2.6 F_ATTACK 0.24 F_DECAY 0.5 F_SUSTAIN 0.6 ATTACK 0.14 RELEASE 0.3 MODE 2 GLIDE 0.12 VIBRATO 0.18 RATE 2.4 RISE 0.5),
    ),
    analog(
        "Sunday pad",
        Family::Pad,
        -6.0,
        k!(SAW 0.4 PULSE 0.6 WIDE 0.4 TO_WIDTH 0.35 RATE -1.5 SUB 0.3 CUTOFF 78 RESONANCE 0.1 SWEEP 1 F_ATTACK 0.5 F_SUSTAIN 0.7 ATTACK 0.48 RELEASE 0.58 CHORUS 0.7 FILTER 2),
    ),
    analog(
        "Blade dusk",
        Family::Pad,
        -5.0,
        k!(SECOND 0.7 FINE 11 COPIES 2 DETUNE 10 CUTOFF 62 RESONANCE 0.15 SWEEP 3 F_ATTACK 0.55 F_DECAY 0.7 F_SUSTAIN 0.5 F_RELEASE 0.6 ATTACK 0.42 RELEASE 0.65 DRIFT 0.6 CHORUS 0.4),
    ),
    analog(
        "Polar air",
        Family::Pad,
        -4.5,
        k!(SAW 0 PULSE 1 WIDE 0.12 NOISE 0.45 COLOUR 0.5 LOW_CUT 72 CUTOFF 108 SWEEP 0 ATTACK 0.55 RELEASE 0.65 TO_CUTOFF 0.25 LFO 6 RATE -1 CHORUS 0.8 COPIES 3 DETUNE 16),
    ),
    analog(
        "Poly six keys",
        Family::Keys,
        -1.0,
        k!(SAW 0.5 PULSE 0.5 WIDE 0.45 CUTOFF 78 RESONANCE 0.2 SWEEP 2 F_DECAY 0.42 F_SUSTAIN 0.15 DECAY 0.55 SUSTAIN 0.3 CHORUS 0.6),
    ),
    analog(
        "Square clav",
        Family::Keys,
        0.0,
        k!(SAW 0 PULSE 0.9 WIDE 0.12 LOW_CUT 50 CUTOFF 82 RESONANCE 0.35 SWEEP 2.6 F_DECAY 0.28 F_SUSTAIN 0 DECAY 0.42 SUSTAIN 0 RELEASE 0.12),
    ),
    analog(
        "Warm stab",
        Family::Keys,
        0.0,
        k!(SAW 1 SECOND 1 COARSE 7 FINE 4 CUTOFF 64 SWEEP 3.2 F_DECAY 0.27 F_SUSTAIN 0 DECAY 0.36 SUSTAIN 0 RELEASE 0.25 COPIES 2 CHORUS 0.3),
    ),
    analog(
        "Snap pluck",
        Family::Pluck,
        -2.5,
        k!(SAW 1 PULSE 0.8 WIDE 0.25 CUTOFF 60 RESONANCE 0.3 SWEEP 4.5 F_DECAY 0.22 F_SUSTAIN 0 DECAY 0.4 SUSTAIN 0 RELEASE 0.3 COPIES 2 DETUNE 9),
    ),
    analog(
        "Zither five",
        Family::Pluck,
        -5.5,
        k!(SAW 0 PULSE 1 WIDE 0.08 SECOND 0.7 SHAPE 1 COARSE 12 LOW_CUT 58 CUTOFF 90 SWEEP 2 F_DECAY 0.3 F_SUSTAIN 0 DECAY 0.52 SUSTAIN 0 RELEASE 0.45 CHORUS 0.4),
    ),
    analog(
        "Iron bell",
        Family::Bell,
        -5.5,
        k!(SAW 0 PULSE 0.5 WIDE 0.5 SECOND 0.5 SHAPE 1 COARSE 17 FINE 23 PUSH 0.5 FILTER 1 CUTOFF 104 SWEEP 1 F_SUSTAIN 0 DECAY 0.68 SUSTAIN 0 RELEASE 0.6),
    ),
    analog(
        "Deep space",
        Family::Fx,
        -3.0,
        k!(NOISE 0.5 COLOUR -0.3 SECOND 0.6 COARSE -5 RESONANCE 0.75 CUTOFF 60 TO_CUTOFF 0.6 LFO 6 BEATS 8 ATTACK 0.5 RELEASE 0.7 CHORUS 0.7),
    ),
    analog(
        "Ray gun",
        Family::Fx,
        -6.5,
        k!(SAW 0.3 SECOND 0.7 SYNC 0.2 SYNC_SWEEP 1 F_DECAY 0.5 F_SUSTAIN 0 FILTER 1 CUTOFF 112 RESONANCE 0.6 VIBRATO 0.8 LFO 2 RATE 2.8 RELEASE 0.4),
    ),
];
