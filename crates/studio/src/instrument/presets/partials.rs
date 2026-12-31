//! The additive synth's presets.

use super::{Engine, Family, Preset};
use crate::instrument::partials::at;

const fn sines(name: &'static str, family: Family, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family, engine: Engine::Partials, knobs, rows: &[], volume: Some(volume) }
}

/// Knobs by name.
macro_rules! k {
    ($($knob:ident $v:literal)*) => { &[$((at::$knob, $v as f32)),*] };
}

// Shapes: 0 saw, 1 square, 2 triangle, 3 sine, 4 pulse, 5 thin pulse, 6 reed, 7 bowed, 8 octaves, 9 fifths, 10 glass,
// 11 buzz. Pitches are keys: 60 is 262 Hz, 84 is 1 kHz, 108 is 4.2 kHz. Times: 0.1 is 10 ms, 0.3 a quarter of a second,
// 0.5 a second and a quarter, 0.7 three and a half.
pub const PRESETS: [Preset; 26] = [
    // Basses.
    sines(
        "Brick bass",
        Family::Bass,
        -4.0,
        k!(CUTOFF 62 SLOPE 0.9 SWEEP 2.5 F_DECAY 0.32 TRACK 0.6 ATTACK 0 RELEASE 0.2 WIDTH 0 MODE 1),
    ),
    sines(
        "Turning bass",
        Family::Bass,
        -1.0,
        k!(SHAPE_A 0 COMB 0.9 TEETH 0.35 TURN -1 CUTOFF 92 SLOPE 0.5 ATTACK 0 RELEASE 0.2 COPIES 2 DETUNE 9 WIDTH 0.3),
    ),
    sines(
        "Wire bass",
        Family::Bass,
        -2.5,
        k!(SHAPE_A 4 PLUCK 0.55 STRETCH 0.12 ATTACK 0 DECAY 0.7 SUSTAIN 0 RELEASE 0.18 WIDTH 0 CUTOFF 110),
    ),
    sines(
        "Beat bass",
        Family::Bass,
        -7.0,
        k!(SHAPE_A 0 SHAPE_B 6 CUTOFF 70 SLOPE 0.6 RESONANCE 0.4 LFO_SYNC 3 LFO_CUTOFF 0.7 LFO_BLEND 0.4 BLEND 0.4 WIDTH 0 MODE 2 GLIDE 0.17),
    ),
    // Leads.
    sines(
        "Perfect saw",
        Family::Lead,
        -10.5,
        k!(COPIES 3 DETUNE 14 WIDTH 0.7 CUTOFF 126 SLOPE 0.3 ATTACK 0.05 RELEASE 0.28 CHORUS 0.2),
    ),
    sines(
        "Razor lead",
        Family::Lead,
        -13.0,
        k!(SHAPE_A 11 CUTOFF 84 SLOPE 0.7 RESONANCE 0.6 SWEEP 2.5 F_DECAY 0.42 F_SUSTAIN 0.35 ATTACK 0.03 MODE 2 GLIDE 0.16),
    ),
    sines(
        "Hollow whistle",
        Family::Lead,
        -12.0,
        k!(SHAPE_A 3 SHAPE_B 6 BLEND 0.3 VIBRATO 0.24 LFO_RISE 0.45 ATTACK 0.14 RELEASE 0.25 MODE 2 GLIDE 0.14 WIDTH 0.1),
    ),
    sines(
        "Tooth lead",
        Family::Lead,
        -5.5,
        k!(SHAPE_A 0 COMB 1 TEETH 0.6 TURN 0 COPIES 2 DETUNE 10 ATTACK 0.04 RELEASE 0.25),
    ),
    // Keys and organs.
    sines(
        "Pure organ",
        Family::Keys,
        -12.0,
        k!(SHAPE_A 8 SHAPE_B 9 BLEND 0.45 ATTACK 0.05 RELEASE 0.15 CHORUS 0.5 WIDTH 0.2),
    ),
    sines(
        "Soft partials",
        Family::Keys,
        -11.5,
        k!(SHAPE_A 2 SHAPE_B 0 BLEND 0.15 PLUCK 0.5 ATTACK 0.02 DECAY 0.72 SUSTAIN 0 RELEASE 0.35 STRETCH 0.1 WIDTH 0.5),
    ),
    sines(
        "Glass organ",
        Family::Keys,
        -10.0,
        k!(SHAPE_A 10 SHAPE_B 3 BLEND 0.5 ATTACK 0.07 RELEASE 0.35 SHIMMER 0.4 SHIMMER_RATE 1.5 CHORUS 0.4),
    ),
    // Plucks.
    sines(
        "Snowdrop",
        Family::Pluck,
        -9.5,
        k!(SHAPE_A 5 PLUCK 0.75 ATTACK 0 DECAY 0.62 SUSTAIN 0 RELEASE 0.45 WIDTH 0.7 BRIGHT 0.1),
    ),
    sines(
        "Tight pluck",
        Family::Pluck,
        -7.5,
        k!(SHAPE_A 0 CUTOFF 70 SLOPE 0.9 SWEEP 4 F_DECAY 0.27 ATTACK 0 DECAY 0.5 SUSTAIN 0 RELEASE 0.28 COPIES 2 DETUNE 8),
    ),
    sines(
        "Bent wires",
        Family::Pluck,
        -13.5,
        k!(SHAPE_A 7 STRETCH 0.4 PLUCK 0.7 ATTACK 0 DECAY 0.7 SUSTAIN 0 RELEASE 0.5 WIDTH 0.8),
    ),
    // Bells.
    sines(
        "Stretched bell",
        Family::Bell,
        -11.0,
        k!(SHAPE_A 10 STRETCH 0.75 PLUCK 0.6 ATTACK 0 DECAY 0.85 SUSTAIN 0 RELEASE 0.65 WIDTH 0.6),
    ),
    sines(
        "Scattered bell",
        Family::Bell,
        -9.5,
        k!(SHAPE_A 9 SCATTER 0.8 PLUCK 0.55 ATTACK 0 DECAY 0.8 SUSTAIN 0 RELEASE 0.6 WIDTH 0.9 CHORUS 0.3),
    ),
    // Pads.
    sines(
        "Slow prism",
        Family::Pad,
        -5.5,
        k!(SHAPE_A 0 SHIMMER 1 SHIMMER_RATE -1.5 BLUR 0.6 ATTACK 0.5 RELEASE 0.65 WIDTH 1 CUTOFF 112 SLOPE 0.3 CHORUS 0.3),
    ),
    sines(
        "Hundred voices",
        Family::Pad,
        -8.5,
        k!(SHAPE_A 6 SCATTER 0.35 SHIMMER 0.7 SHIMMER_RATE 1 COPIES 3 DETUNE 18 ATTACK 0.5 RELEASE 0.6 WIDTH 0.9 CUTOFF 104 SLOPE 0.35),
    ),
    sines(
        "Teeth of light",
        Family::Pad,
        -8.0,
        k!(SHAPE_A 11 BRIGHT -0.25 COMB 1 TEETH 0.5 TURN -3 BLUR 0.5 ATTACK 0.55 RELEASE 0.65 WIDTH 0.8 CHORUS 0.4),
    ),
    sines(
        "Night drone",
        Family::Pad,
        -8.0,
        k!(SHAPE_A 8 SHAPE_B 7 BLEND 0.5 LFO_BLEND 0.5 LFO_RATE -3 SHIMMER 0.6 SHIMMER_RATE -2 ATTACK 0.6 RELEASE 0.7 CUTOFF 96 SLOPE 0.4 WIDTH 0.9),
    ),
    // Strings.
    sines(
        "Wood strings",
        Family::Strings,
        -13.5,
        k!(SHAPE_A 7 SCATTER 0.12 COPIES 3 DETUNE 13 ATTACK 0.3 RELEASE 0.36 VIBRATO 0.18 LFO_RISE 0.45 CUTOFF 116 SLOPE 0.25 WIDTH 0.7),
    ),
    sines(
        "Tall flute",
        Family::Strings,
        -15.0,
        k!(SHAPE_A 2 SHAPE_B 3 BLEND 0.4 ATTACK 0.2 RELEASE 0.26 VIBRATO 0.2 LFO_RISE 0.5 SWEEP 1 CUTOFF 92 F_ATTACK 0.2 F_SUSTAIN 0.6 WIDTH 0.1 MODE 2 GLIDE 0.1),
    ),
    sines(
        "Swelling brass",
        Family::Strings,
        -14.0,
        k!(SHAPE_A 0 CUTOFF 74 SLOPE 0.45 SWEEP 3 F_ATTACK 0.26 F_DECAY 0.5 F_SUSTAIN 0.7 ATTACK 0.15 RELEASE 0.28 COPIES 2 DETUNE 9),
    ),
    // Effects.
    sines(
        "Melting glass",
        Family::Fx,
        -7.5,
        k!(SHAPE_A 11 STRETCH -0.8 SHIMMER 1 SHIMMER_RATE 0.5 BLUR 0.7 ATTACK 0.5 RELEASE 0.75 WIDTH 1 CHORUS 0.6),
    ),
    sines(
        "Shepherd's stair",
        Family::Fx,
        -12.5,
        k!(SHAPE_A 8 SHAPE_B 9 COMB 1 TEETH 0.2 TURN -2 BLUR 0.4 ATTACK 0.45 RELEASE 0.7 WIDTH 0.7 BLEND 0.3),
    ),
    sines(
        "Opening gate",
        Family::Fx,
        -11.0,
        k!(SHAPE_A 11 CUTOFF 50 SLOPE 0.5 SWEEP 7 F_ATTACK 0.72 F_SUSTAIN 1 RESONANCE 0.5 ATTACK 0.1 RELEASE 0.6 COPIES 3 DETUNE 20 WIDTH 1),
    ),
];
