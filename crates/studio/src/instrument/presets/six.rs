//! The six-operator synth's presets.

use super::{Engine, Family, Preset};
use crate::instrument::six::at;

const fn six(name: &'static str, family: Family, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family, engine: Engine::Six, knobs, rows: &[], volume: Some(volume) }
}

/// Operators from 1 with their knobs, then who pushes whom (`from > to depth`), then the whole synth's knobs.
macro_rules! k {
    ($($o:literal { $($knob:ident $v:literal)* })* [$($from:literal > $to:literal $d:literal),*] $($all:ident $w:literal)*) => {
        &[
            $($((at::op($o - 1, at::$knob), $v as f32),)*)*
            $((at::push($to - 1, $from - 1), $d as f32),)*
            $((at::$all, $w as f32),)*
        ]
    };
}

// Levels are even steps over 72 dB, times the cube of their seconds over ten: 0.1 is 10 ms, 0.3 a quarter of a
// second, 0.5 a second and a quarter, 0.7 three and a half. A push of 1 at full level is two turns.
pub const PRESETS: [Preset; 30] = [
    six(
        "Dex tines",
        Family::Keys,
        -15.5,
        k!(
            1 { DECAY 0.62 BREAK 0.6 TOUCH 0.35 }
            2 { LEVEL 0.76 TIMES 14 DECAY 0.36 BREAK 0.6 FALL 0.4 TOUCH 0.9 HIGH_KEYS -0.35 }
            3 { LEVEL 1 OUT 1 DECAY 0.66 BREAK 0.6 DETUNE 4 }
            4 { LEVEL 0.78 DECAY 0.6 BREAK 0.6 TOUCH 0.6 }
            5 { LEVEL 0.96 OUT 0.8 DECAY 0.58 BREAK 0.6 DETUNE -5 }
            6 { LEVEL 0.72 DECAY 0.5 BREAK 0.6 }
            [2 > 1 1, 4 > 3 1, 6 > 5 1, 6 > 6 0.5] CHORUS 0.25
        ),
    ),
    six(
        "Velvet tines",
        Family::Keys,
        -12.5,
        k!(
            1 { DECAY 0.65 BREAK 0.65 PAN -0.3 }
            2 { LEVEL 0.7 DECAY 0.5 BREAK 0.6 TOUCH 0.8 }
            3 { LEVEL 0.98 OUT 1 DECAY 0.65 BREAK 0.65 DETUNE 6 PAN 0.3 }
            4 { LEVEL 0.62 TIMES 7 DECAY 0.3 BREAK 0.5 TOUCH 1 }
            [2 > 1 1, 4 > 3 1] CHORUS 0.5
        ),
    ),
    six(
        "Tube toll",
        Family::Bell,
        -15.0,
        k!(
            1 { DECAY 0.8 BREAK 0.5 FALL 0.6 RELEASE 0.6 }
            2 { LEVEL 0.8 TIMES 3 FINE 0.5 DECAY 0.75 BREAK 0.5 RELEASE 0.6 }
            3 { LEVEL 0.98 OUT 0.9 DECAY 0.78 BREAK 0.5 DETUNE 5 RELEASE 0.6 }
            4 { LEVEL 0.76 TIMES 3 FINE 0.5 DECAY 0.7 BREAK 0.5 DETUNE -4 RELEASE 0.6 }
            5 { LEVEL 0.9 OUT 0.6 TIMES 2 DECAY 0.55 BREAK 0.4 RELEASE 0.5 }
            6 { LEVEL 0.74 TIMES 2 DECAY 0.4 BREAK 0.4 }
            [2 > 1 1, 4 > 3 1, 6 > 5 1] CHORUS 0.2
        ),
    ),
    six(
        "Glass drops",
        Family::Bell,
        -8.5,
        k!(
            1 { TIMES 2 DECAY 0.55 BREAK 0.5 RELEASE 0.5 }
            2 { LEVEL 0.7 TIMES 11 DECAY 0.35 BREAK 0.5 }
            3 { LEVEL 0.9 OUT 0.7 TIMES 5 DECAY 0.45 BREAK 0.5 RELEASE 0.5 PAN 0.5 }
            4 { LEVEL 0.65 TIMES 17 DECAY 0.25 BREAK 0.5 }
            5 { LEVEL 0.92 OUT 0.7 DECAY 0.6 BREAK 0.5 RELEASE 0.5 PAN -0.5 }
            [2 > 1 1, 4 > 3 1] CHORUS 0.4
        ),
    ),
    six(
        "Temple bowl",
        Family::Bell,
        -16.0,
        k!(
            1 { DECAY 0.95 BREAK 0.7 FALL 0.9 RELEASE 0.8 TIMES 0 }
            2 { LEVEL 0.72 TIMES 2 FINE 0.76 DECAY 0.8 BREAK 0.6 FALL 0.8 RELEASE 0.8 }
            3 { LEVEL 0.94 OUT 0.8 TIMES 1 FINE 0.38 DECAY 0.9 BREAK 0.6 RELEASE 0.8 DETUNE 7 PAN 0.4 }
            4 { LEVEL 0.62 TIMES 5 FINE 0.4 DECAY 0.6 BREAK 0.5 RELEASE 0.7 }
            5 { LEVEL 0.94 OUT 0.8 TIMES 1 FINE 0.38 DECAY 0.9 BREAK 0.6 RELEASE 0.8 DETUNE -7 PAN -0.4 }
            [2 > 1 1, 4 > 3 1, 4 > 5 0.8] LFO_RATE -0.5 LFO_VOLUME 0.2
        ),
    ),
    six(
        "Wood bars",
        Family::Pluck,
        -9.5,
        k!(
            1 { DECAY 0.4 BREAK 0.5 FALL 0.35 }
            2 { LEVEL 0.76 TIMES 4 DECAY 0.2 BREAK 0.4 FALL 0.2 TOUCH 0.7 }
            3 { LEVEL 0.86 OUT 0.7 TIMES 4 DECAY 0.25 BREAK 0.4 FALL 0.2 }
            [2 > 1 1]
        ),
    ),
    six(
        "Thumb tines",
        Family::Pluck,
        -11.5,
        k!(
            1 { DECAY 0.48 BREAK 0.5 FALL 0.45 }
            2 { LEVEL 0.72 TIMES 6 FINE 0.3 DECAY 0.22 BREAK 0.4 FALL 0.2 TOUCH 0.6 }
            3 { LEVEL 0.84 OUT 0.7 TIMES 3 DECAY 0.3 BREAK 0.4 FALL 0.3 }
            4 { LEVEL 0.7 TIE 1 FIXED 88 DECAY 0.12 BREAK 0.3 FALL 0.1 }
            [2 > 1 1, 4 > 3 1]
        ),
    ),
    six(
        "Silk koto",
        Family::Pluck,
        -13.0,
        k!(
            1 { DECAY 0.55 BREAK 0.5 FALL 0.5 }
            2 { LEVEL 0.8 TIMES 1 DECAY 0.45 BREAK 0.5 TOUCH 0.6 }
            3 { LEVEL 0.75 TIMES 3 DECAY 0.3 BREAK 0.5 TOUCH 0.6 }
            4 { LEVEL 0.8 OUT 0.7 TIMES 2 DECAY 0.4 BREAK 0.5 DETUNE 5 }
            [2 > 1 1, 3 > 2 1, 3 > 4 0.8] BEND 0.6 BEND_TIME 0.2
        ),
    ),
    six(
        "Solid slap",
        Family::Bass,
        -4.0,
        k!(
            1 { DECAY 0.55 BREAK 0.7 FALL 0.5 RELEASE 0.2 }
            2 { LEVEL 0.86 DECAY 0.34 BREAK 0.75 FALL 0.45 TOUCH 0.6 RELEASE 0.2 }
            3 { LEVEL 0.72 TIMES 5 DECAY 0.2 BREAK 0.4 TOUCH 0.8 }
            4 { LEVEL 0.86 TIMES 0 DECAY 0.4 BREAK 0.7 RELEASE 0.2 }
            [2 > 1 1, 3 > 2 1, 4 > 1 0.5, 2 > 2 0.5]
        ),
    ),
    six(
        "Lately low",
        Family::Bass,
        -6.0,
        k!(
            1 { DECAY 0.5 BREAK 0.85 SUSTAIN 0.7 RELEASE 0.18 }
            2 { LEVEL 0.86 DECAY 0.4 BREAK 0.75 SUSTAIN 0.55 RELEASE 0.18 TOUCH 0.5 }
            3 { LEVEL 0.98 OUT 0.9 TIMES 0 DECAY 0.5 BREAK 0.85 SUSTAIN 0.7 RELEASE 0.18 DETUNE 4 }
            4 { LEVEL 0.82 TIMES 1 DECAY 0.32 BREAK 0.7 SUSTAIN 0.4 RELEASE 0.18 }
            5 { LEVEL 0.72 TIMES 3 DECAY 0.25 BREAK 0.5 }
            [2 > 1 1, 4 > 3 1, 5 > 4 0.8, 2 > 2 0.6]
        ),
    ),
    six(
        "Metal walk",
        Family::Bass,
        -6.5,
        k!(
            1 { DECAY 0.5 BREAK 0.8 FALL 0.6 RELEASE 0.2 }
            2 { LEVEL 0.88 TIMES 2 DECAY 0.3 BREAK 0.6 FALL 0.4 TOUCH 0.5 }
            3 { LEVEL 0.78 TIMES 7 DECAY 0.2 BREAK 0.5 FALL 0.3 }
            4 { LEVEL 0.95 OUT 0.9 TIMES 0 BREAK 0.8 RELEASE 0.2 }
            [2 > 1 0.9, 3 > 2 0.8] MODE 1
        ),
    ),
    six(
        "Growl stack",
        Family::Bass,
        -4.5,
        k!(
            1 { BREAK 1 SUSTAIN 1 RELEASE 0.2 }
            2 { LEVEL 0.92 BREAK 1 SUSTAIN 0.98 WAVE 4 }
            3 { LEVEL 0.85 TIMES 2 BREAK 1 SUSTAIN 1 }
            4 { LEVEL 0.95 OUT 0.9 TIMES 0 BREAK 1 SUSTAIN 1 RELEASE 0.2 }
            [2 > 1 1, 3 > 2 0.7, 3 > 3 0.6] LFO_SYNC 3 LFO_SHAPE 1 LFO_BRIGHT 0.7 MODE 2 GLIDE 0.15 FILTER 9 CUTOFF 96 DRIVE 0.4
        ),
    ),
    six(
        "Bounce bass",
        Family::Bass,
        -2.5,
        k!(
            1 { DECAY 0.34 BREAK 0.6 FALL 0.3 RELEASE 0.2 }
            2 { LEVEL 0.9 TIMES 1 DECAY 0.22 BREAK 0.5 FALL 0.25 }
            3 { LEVEL 0.75 TIMES 3 DECAY 0.15 BREAK 0.4 FALL 0.15 }
            [2 > 1 1, 3 > 1 1] BEND 12 BEND_TIME 0.14
        ),
    ),
    six(
        "Brass stack",
        Family::Strings,
        -12.5,
        k!(
            1 { ATTACK 0.16 BREAK 0.95 SUSTAIN 0.93 RELEASE 0.26 }
            2 { LEVEL 0.84 ATTACK 0.2 DECAY 0.35 BREAK 0.92 SUSTAIN 0.88 RELEASE 0.26 TOUCH 0.6 }
            3 { LEVEL 0.97 OUT 0.9 ATTACK 0.17 BREAK 0.95 SUSTAIN 0.93 RELEASE 0.26 DETUNE 7 }
            4 { LEVEL 0.82 ATTACK 0.21 DECAY 0.35 BREAK 0.92 SUSTAIN 0.88 RELEASE 0.26 TOUCH 0.6 DETUNE -6 }
            [2 > 1 1, 4 > 3 1, 2 > 2 0.65, 4 > 4 0.65] BEND -0.8 BEND_TIME 0.18 CHORUS 0.35
        ),
    ),
    six(
        "Solo horn",
        Family::Strings,
        -14.0,
        k!(
            1 { ATTACK 0.18 BREAK 0.97 SUSTAIN 0.95 RELEASE 0.25 }
            2 { LEVEL 0.79 ATTACK 0.24 BREAK 0.93 SUSTAIN 0.88 RELEASE 0.25 TOUCH 0.8 }
            [2 > 1 1, 2 > 2 0.55] LFO_RATE 2.4 LFO_RISE 0.45 LFO_PITCH 0.24 LFO_BRIGHT 0.1 MODE 2 GLIDE 0.12
        ),
    ),
    six(
        "Glass bows",
        Family::Strings,
        -11.5,
        k!(
            1 { ATTACK 0.3 BREAK 1 SUSTAIN 0.97 RELEASE 0.36 PAN -0.4 }
            2 { LEVEL 0.8 ATTACK 0.3 BREAK 1 SUSTAIN 0.96 HIGH_KEYS -0.2 }
            3 { LEVEL 0.98 OUT 1 ATTACK 0.32 BREAK 1 SUSTAIN 0.97 RELEASE 0.36 DETUNE 9 PAN 0.4 }
            4 { LEVEL 0.8 ATTACK 0.3 BREAK 1 SUSTAIN 0.96 HIGH_KEYS -0.2 }
            [2 > 1 1, 4 > 3 1, 2 > 2 0.7, 4 > 4 0.72] LFO_RATE 2.5 LFO_RISE 0.5 LFO_PITCH 0.2 CHORUS 0.5
        ),
    ),
    six(
        "Breath flute",
        Family::Strings,
        -15.5,
        k!(
            1 { ATTACK 0.22 BREAK 1 SUSTAIN 0.97 RELEASE 0.26 }
            2 { LEVEL 0.66 TIMES 1 ATTACK 0.15 DECAY 0.25 BREAK 0.9 SUSTAIN 0.85 TOUCH 0.6 }
            3 { LEVEL 0.72 TIE 1 FIXED 101 DECAY 0.2 BREAK 0.8 SUSTAIN 0.75 }
            4 { LEVEL 0.72 OUT 0.7 TIMES 2 ATTACK 0.2 BREAK 0.9 SUSTAIN 0.88 RELEASE 0.25 }
            [2 > 1 1, 3 > 4 1, 3 > 3 1] LFO_RATE 2.3 LFO_RISE 0.5 LFO_VOLUME 0.2 LFO_PITCH 0.18
        ),
    ),
    six(
        "Reed pusher",
        Family::Lead,
        -16.5,
        k!(
            1 { ATTACK 0.14 BREAK 1 SUSTAIN 0.97 RELEASE 0.2 }
            2 { LEVEL 0.84 TIMES 2 ATTACK 0.12 BREAK 0.97 SUSTAIN 0.94 TOUCH 0.6 }
            3 { LEVEL 0.72 TIMES 4 BREAK 0.95 SUSTAIN 0.9 }
            [2 > 1 1, 3 > 1 1] LFO_RATE 2.4 LFO_RISE 0.45 LFO_PITCH 0.22 MODE 2 GLIDE 0.1
        ),
    ),
    six(
        "Laser lead",
        Family::Lead,
        -11.0,
        k!(
            1 { BREAK 1 SUSTAIN 1 RELEASE 0.25 }
            2 { LEVEL 0.9 BREAK 0.95 SUSTAIN 0.92 DECAY 0.4 }
            3 { LEVEL 0.97 OUT 0.8 TIMES 2 BREAK 1 SUSTAIN 1 RELEASE 0.25 DETUNE 6 }
            [2 > 1 1, 2 > 3 0.8, 2 > 2 0.75] COPIES 2 SPREAD 9 MODE 2 GLIDE 0.17 CHORUS 0.3 LFO_RISE 0.4 LFO_PITCH 0.2
        ),
    ),
    six(
        "Pulse ring",
        Family::Lead,
        -15.0,
        k!(
            1 { BREAK 1 SUSTAIN 1 RELEASE 0.22 WAVE 3 }
            2 { LEVEL 0.8 TIMES 2 BREAK 0.95 SUSTAIN 0.9 }
            3 { LEVEL 0.92 OUT 0.7 TIMES 0 BREAK 1 SUSTAIN 1 WAVE 4 RELEASE 0.22 }
            [2 > 1 1, 1 > 1 0.4] COPIES 3 SPREAD 12 LFO_BRIGHT 0.2 LFO_RATE 1
        ),
    ),
    six(
        "Talking wires",
        Family::Lead,
        -9.5,
        k!(
            1 { BREAK 1 SUSTAIN 1 RELEASE 0.22 WAVE 1 }
            2 { LEVEL 0.86 TIMES 3 ATTACK 0.3 BREAK 0.9 SUSTAIN 0.85 DECAY 0.5 }
            3 { LEVEL 0.8 TIMES 1 BREAK 1 SUSTAIN 1 }
            [2 > 1 1, 3 > 1 1] FILTER 11 CUTOFF 70 RESONANCE 0.4 SWEEP 3 SWEEP_TIME 0.4 MODE 2 GLIDE 0.15
        ),
    ),
    six(
        "Garage organ",
        Family::Keys,
        -15.5,
        k!(
            1 { TIMES 0 BREAK 1 SUSTAIN 1 RELEASE 0.15 DECAY 0.3 }
            2 { LEVEL 0.94 OUT 0.8 TIMES 1 BREAK 1 SUSTAIN 1 RELEASE 0.15 }
            3 { LEVEL 0.9 OUT 0.8 TIMES 3 DECAY 0.3 BREAK 0.6 FALL 0.3 RELEASE 0.15 }
            4 { LEVEL 0.76 TIMES 2 DECAY 0.25 BREAK 0.5 FALL 0.3 }
            [4 > 2 1, 4 > 1 0.8]
        ),
    ),
    six(
        "Warehouse stab",
        Family::Keys,
        -4.5,
        k!(
            1 { DECAY 0.42 BREAK 0.6 FALL 0.4 RELEASE 0.25 }
            2 { LEVEL 0.9 TIMES 2 DECAY 0.35 BREAK 0.6 FALL 0.3 }
            3 { LEVEL 0.97 OUT 0.9 TIMES 3 DECAY 0.38 BREAK 0.6 FALL 0.4 RELEASE 0.25 DETUNE 6 }
            4 { LEVEL 0.86 TIMES 1 DECAY 0.35 BREAK 0.6 FALL 0.3 }
            [2 > 1 0.9, 4 > 3 1, 2 > 2 0.6] COPIES 2 SPREAD 10 CHORUS 0.4 FILTER 2 CUTOFF 118
        ),
    ),
    six(
        "Wire clav",
        Family::Keys,
        -10.0,
        k!(
            1 { DECAY 0.5 BREAK 0.55 FALL 0.4 RELEASE 0.12 }
            2 { LEVEL 0.88 TIMES 3 DECAY 0.45 BREAK 0.6 TOUCH 0.5 }
            3 { LEVEL 0.78 TIMES 5 DECAY 0.3 BREAK 0.6 }
            [2 > 1 1, 3 > 2 0.8, 2 > 2 0.5]
        ),
    ),
    six(
        "Slow crystal",
        Family::Pad,
        -10.0,
        k!(
            1 { ATTACK 0.5 BREAK 1 SUSTAIN 0.95 RELEASE 0.65 PAN -0.5 }
            2 { LEVEL 0.76 TIMES 3 ATTACK 0.65 DECAY 0.8 BREAK 0.85 SUSTAIN 0.8 RELEASE 0.6 }
            3 { LEVEL 0.97 OUT 0.9 TIMES 2 ATTACK 0.55 BREAK 1 SUSTAIN 0.95 RELEASE 0.65 DETUNE 7 PAN 0.5 }
            4 { LEVEL 0.72 TIMES 7 ATTACK 0.6 DECAY 0.8 BREAK 0.85 SUSTAIN 0.8 RELEASE 0.6 }
            5 { LEVEL 0.93 OUT 0.8 TIMES 1 ATTACK 0.45 BREAK 1 SUSTAIN 0.95 RELEASE 0.65 DETUNE -6 }
            [2 > 1 1, 4 > 3 1] CHORUS 0.6 LFO_RATE -2 LFO_BRIGHT 0.4 COPIES 2 SPREAD 8
        ),
    ),
    six(
        "Whale choir",
        Family::Pad,
        -10.0,
        k!(
            1 { ATTACK 0.5 BREAK 1 SUSTAIN 0.97 RELEASE 0.65 }
            2 { LEVEL 0.78 TIMES 1 ATTACK 0.55 BREAK 1 SUSTAIN 0.95 RELEASE 0.6 }
            3 { LEVEL 0.94 OUT 0.8 TIMES 0 ATTACK 0.55 BREAK 1 SUSTAIN 0.97 RELEASE 0.65 DETUNE 6 }
            4 { LEVEL 0.74 TIMES 2 ATTACK 0.6 BREAK 1 SUSTAIN 0.95 RELEASE 0.6 }
            [2 > 1 1, 4 > 3 1, 2 > 2 0.4] FILTER 11 CUTOFF 64 RESONANCE 0.3 LFO_RATE -1.5 LFO_BRIGHT 0.3 CHORUS 0.7 COPIES 3 SPREAD 11
        ),
    ),
    six(
        "Frozen wires",
        Family::Pad,
        -13.0,
        k!(
            1 { ATTACK 0.45 BREAK 1 SUSTAIN 0.95 RELEASE 0.7 WAVE 6 PAN -0.6 }
            2 { LEVEL 0.76 TIMES 5 FINE 0.01 ATTACK 0.5 BREAK 0.95 SUSTAIN 0.9 RELEASE 0.6 }
            3 { LEVEL 0.97 OUT 1 ATTACK 0.5 BREAK 1 SUSTAIN 0.95 RELEASE 0.7 WAVE 7 PAN 0.6 DETUNE 8 }
            [2 > 1 0.9, 2 > 3 0.8] LFO_RATE -1 LFO_BRIGHT 0.5 CHORUS 0.5
        ),
    ),
    six(
        "Clang",
        Family::Fx,
        -12.5,
        k!(
            1 { DECAY 0.7 BREAK 0.5 FALL 0.6 RELEASE 0.6 }
            2 { LEVEL 0.92 TIMES 1 FINE 0.41 DECAY 0.7 BREAK 0.6 RELEASE 0.6 }
            3 { LEVEL 0.86 TIMES 3 FINE 0.73 DECAY 0.6 BREAK 0.6 RELEASE 0.6 }
            [2 > 1 1, 3 > 2 1, 3 > 1 0.7, 1 > 3 0.5]
        ),
    ),
    six(
        "Data burst",
        Family::Fx,
        -20.0,
        k!(
            1 { BREAK 1 SUSTAIN 1 RELEASE 0.2 }
            2 { LEVEL 0.95 TIMES 2 FINE 0.6 BREAK 1 SUSTAIN 1 }
            3 { LEVEL 0.9 TIE 1 FIXED 40 BREAK 1 SUSTAIN 1 WAVE 3 }
            [2 > 1 1, 3 > 2 1, 3 > 1 0.6] LFO_SHAPE 5 LFO_SYNC 1 LFO_PITCH 1 LFO_BRIGHT 0.8
        ),
    ),
    six(
        "Falling star",
        Family::Fx,
        -11.0,
        k!(
            1 { DECAY 0.7 BREAK 0.6 FALL 0.6 RELEASE 0.6 }
            2 { LEVEL 0.86 TIMES 7 FINE 0.2 DECAY 0.6 BREAK 0.6 RELEASE 0.6 }
            3 { LEVEL 0.95 OUT 0.8 TIMES 4 DECAY 0.65 BREAK 0.6 RELEASE 0.6 DETUNE 9 }
            [2 > 1 1, 2 > 3 0.6] BEND 36 BEND_TIME 0.65 CHORUS 0.6 LFO_RATE 3.5 LFO_PITCH 0.3
        ),
    ),
];
