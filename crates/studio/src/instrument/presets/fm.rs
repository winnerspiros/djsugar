//! The FM synth's presets.

use std::f32::consts::SQRT_2;

use super::{Engine, Family, Preset};
use crate::instrument::fm::at::*;
use crate::instrument::fm::patch::{FREQUENCY, RATIOS, RING};

// The waves, by what they are.
const TRIANGLE: f32 = 1.0;
const SAW: f32 = 2.0;
const SQUARE: f32 = 3.0;
const PULSE: f32 = 4.0;
const HALF: f32 = 5.0;
const ROUND: f32 = 7.0;
const TWICE: f32 = 8.0;
const HOLLOW: f32 = 11.0;
const REED: f32 = 12.0;
const GLASS: f32 = 13.0;
const DRAWN: f32 = 14.0;
const HISS: f32 = 15.0;

/// Operator `o`, counted from 1 as the screen does, and its knob `k`.
const fn o(o: usize, k: usize) -> usize {
    op(o - 1, k)
}

/// How much operator `f` works on `t`, and the way it does.
const fn by(t: usize, f: usize) -> usize {
    depth(t - 1, f - 1)
}

const fn how(t: usize, f: usize) -> usize {
    way(t - 1, f - 1)
}

/// The place of the ratio that is `times` the note.
const fn x(times: f32) -> f32 {
    let mut i = 0;
    while i < RATIOS.len() {
        if RATIOS[i].1 == times {
            return i as f32;
        }
        i += 1;
    }
    panic!("no such ratio")
}

const fn fm(name: &'static str, family: Family, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family, engine: Engine::Fm, knobs, rows: &[], volume: Some(volume) }
}

/// An operator's knobs in one line: its number, its ratio, its output, its attack, decay, sustain and release, then
/// any others; and the matrix's cells and the rest of the synth after them.
macro_rules! patch {
    ($($n:literal: $ratio:expr, $out:expr, [$a:expr, $d:expr, $s:expr, $r:expr] $(, $k:ident $v:expr)*;)* $(($knob:expr, $value:expr)),* $(,)?) => {
        &[
            $(
                (o($n, RATIO), x($ratio)),
                (o($n, OUT), $out),
                (o($n, ATTACK), $a),
                (o($n, DECAY), $d),
                (o($n, SUSTAIN), $s),
                (o($n, RELEASE), $r),
                $((o($n, $k), $v),)*
            )*
            $(($knob, $value)),*
        ]
    };
}

pub const PRESETS: [Preset; 53] = [
    // Keys.
    fm(
        "Tine garden",
        Family::Keys,
        -13.0,
        patch!(
            1: 1.0, 0.8, [0.03, 0.66, 0.0, 0.3], KEY -0.1;
            2: 14.0, 0.0, [0.0, 0.3, 0.0, 0.2], VELOCITY 1.0, KEY -0.3;
            3: 1.0, 0.8, [0.03, 0.7, 0.0, 0.3], OFFSET 0.06;
            4: 1.0, 0.0, [0.0, 0.5, 0.15, 0.3], VELOCITY 1.0, KEY -0.25;
            5: 1.0, 0.55, [0.03, 0.6, 0.0, 0.3], OFFSET -0.06;
            6: 1.0, 0.0, [0.0, 0.42, 0.1, 0.3], VELOCITY 0.9;
            (by(1, 2), 0.24), (by(3, 4), 0.34), (by(5, 6), 0.26), (by(6, 6), 0.3), (CHORUS, 0.35),
        ),
    ),
    fm(
        "Rubber tines",
        Family::Keys,
        -9.5,
        patch!(
            1: 1.0, 0.85, [0.03, 0.62, 0.0, 0.28];
            2: 1.0, 0.0, [0.0, 0.4, 0.25, 0.28], VELOCITY 1.0, WAVE HALF, KEY -0.2;
            3: 1.0, 0.6, [0.03, 0.55, 0.0, 0.28], OFFSET 0.07, PAN 0.25;
            4: 7.0, 0.0, [0.0, 0.22, 0.0, 0.2], VELOCITY 1.0;
            (by(1, 2), 0.42), (by(3, 4), 0.2), (LFO1, 0.0), (LFO1 + 1, 2.3), (o(1, SWAY), 0.3), (o(3, SWAY), 0.3),
        ),
    ),
    fm(
        "Bottle keys",
        Family::Keys,
        -8.0,
        patch!(
            1: 1.0, 0.75, [0.04, 0.72, 0.0, 0.42];
            2: 4.0, 0.0, [0.0, 0.5, 0.1, 0.4], VELOCITY 1.0;
            3: 2.0, 0.5, [0.04, 0.6, 0.0, 0.42], FINE 4.0;
            4: 11.0, 0.0, [0.0, 0.34, 0.0, 0.3], VELOCITY 1.0;
            5: 1.0, 0.35, [0.2, 0.6, 0.5, 0.45], WAVE GLASS;
            (by(1, 2), 0.22), (by(3, 4), 0.18), (CHORUS, 0.3), (ROOM, 0.3),
        ),
    ),
    fm(
        "Wood clav",
        Family::Keys,
        -8.5,
        patch!(
            1: 1.0, 0.8, [0.0, 0.5, 0.0, 0.17];
            2: 3.0, 0.0, [0.0, 0.32, 0.15, 0.17], VELOCITY 0.9;
            3: 1.0, 0.6, [0.0, 0.42, 0.0, 0.17], WAVE PULSE;
            4: 8.0, 0.0, [0.0, 0.14, 0.0, 0.1], VELOCITY 1.0;
            (by(1, 2), 0.42), (by(2, 2), 0.4), (by(3, 4), 0.25), (by(1, 4), 0.2),
        ),
    ),
    fm(
        "Quill harpsichord",
        Family::Keys,
        -1.5,
        patch!(
            1: 1.0, 0.6, [0.0, 0.62, 0.0, 0.2], VELOCITY 0.2, WAVE SAW;
            2: 5.0, 0.0, [0.0, 0.5, 0.2, 0.2];
            3: 2.0, 0.5, [0.0, 0.55, 0.0, 0.2], VELOCITY 0.2, WAVE PULSE, FINE 3.0;
            4: 16.0, 0.0, [0.0, 0.1, 0.0, 0.1];
            (by(1, 2), 0.16), (by(3, 4), 0.3), (FILTER, 3.0), (CUTOFF, 58.0), (ROOM, 0.2),
        ),
    ),
    fm(
        "Nursery piano",
        Family::Keys,
        -6.5,
        patch!(
            1: 1.0, 0.85, [0.0, 0.45, 0.0, 0.35];
            2: 5.5, 0.0, [0.0, 0.25, 0.0, 0.25], VELOCITY 1.0;
            3: 4.0, 0.3, [0.0, 0.28, 0.0, 0.3], FINE 12.0;
            4: 0.0, 0.18, [0.0, 0.13, 0.0, 0.1], WAVE HISS, OFFSET 0.4;
            (by(1, 2), 0.24), (DRIFT, 0.25), (ROOM, 0.2),
        ),
    ),
    fm(
        "Six pipes",
        Family::Keys,
        -13.5,
        patch!(
            1: 0.5, 0.65, [0.08, 0.3, 1.0, 0.15], VELOCITY 0.0;
            2: 1.0, 0.7, [0.08, 0.3, 1.0, 0.15], VELOCITY 0.0;
            3: 1.5, 0.45, [0.08, 0.3, 1.0, 0.15], VELOCITY 0.0;
            4: 2.0, 0.5, [0.08, 0.3, 1.0, 0.15], VELOCITY 0.0;
            5: 3.0, 0.4, [0.0, 0.3, 0.0, 0.15], VELOCITY 0.0;
            6: 4.0, 0.3, [0.08, 0.3, 1.0, 0.15], VELOCITY 0.0;
            (by(1, 2), 0.0), (by(2, 2), 0.2), (VIBRATO, 0.1), (LFO2 + 1, 2.7), (LFO2 + 3, 0.0), (CHORUS, 0.4), (KEY_SPEED, 0.0),
        ),
    ),
    fm(
        "Warehouse organ",
        Family::Keys,
        -6.5,
        patch!(
            1: 1.0, 0.8, [0.0, 0.36, 0.0, 0.15];
            2: 2.0, 0.0, [0.0, 0.3, 0.3, 0.15], VELOCITY 0.8;
            3: 3.0, 0.45, [0.0, 0.3, 0.0, 0.12];
            4: 0.5, 0.6, [0.0, 0.4, 0.2, 0.15];
            (by(1, 2), 0.3), (by(2, 2), 0.35), (by(4, 2), 0.16), (ROOM, 0.15),
        ),
    ),
    // Bells.
    fm(
        "Tubular",
        Family::Bell,
        -8.5,
        patch!(
            1: 1.0, 0.7, [0.0, 0.85, 0.0, 0.7];
            2: 3.5, 0.0, [0.0, 0.75, 0.0, 0.7], VELOCITY 1.0;
            3: 1.0, 0.6, [0.0, 0.78, 0.0, 0.7], OFFSET 0.08;
            4: 3.5, 0.0, [0.0, 0.66, 0.0, 0.7], FINE 6.0;
            5: 2.0, 0.3, [0.0, 0.5, 0.0, 0.5], FINE -9.0;
            6: 9.0, 0.0, [0.0, 0.3, 0.0, 0.3], VELOCITY 1.0;
            (by(1, 2), 0.38), (by(3, 4), 0.33), (by(5, 6), 0.25), (ROOM, 0.3), (ROOM_SIZE, 0.7),
        ),
    ),
    fm(
        "Cut crystal",
        Family::Bell,
        -0.5,
        patch!(
            1: 2.0, 0.6, [0.0, 0.7, 0.0, 0.6];
            2: 7.0, 0.0, [0.0, 0.55, 0.0, 0.5], VELOCITY 1.0;
            3: 3.0, 0.4, [0.0, 0.6, 0.0, 0.6], PAN -0.5, FINE 5.0;
            4: 5.0, 0.3, [0.0, 0.52, 0.0, 0.5], PAN 0.5, FINE -6.0;
            5: 13.0, 0.12, [0.0, 0.36, 0.0, 0.4];
            (by(1, 2), 0.17), (ECHO, 0.3), (ECHO_BEATS, 7.0), (ROOM, 0.4), (ROOM_SIZE, 0.8),
        ),
    ),
    fm(
        "Temple gong",
        Family::Bell,
        -6.0,
        patch!(
            1: 0.5, 0.7, [0.1, 0.95, 0.0, 0.8];
            2: SQRT_2, 0.0, [0.25, 0.9, 0.0, 0.8], VELOCITY 1.0;
            3: 1.732_050_8, 0.4, [0.15, 0.85, 0.0, 0.8], PAN 0.4;
            4: 3.464_101_6, 0.0, [0.3, 0.8, 0.0, 0.8], VELOCITY 1.0;
            5: 1.0, 0.4, [0.05, 0.8, 0.0, 0.8], OFFSET -0.09, PAN -0.4;
            (by(1, 2), 0.45), (by(3, 4), 0.38), (by(5, 2), 0.3), (ROOM, 0.45), (ROOM_SIZE, 0.9), (KEY_SPEED, 0.05),
        ),
    ),
    fm(
        "Music tine",
        Family::Bell,
        -3.0,
        patch!(
            1: 1.0, 0.75, [0.0, 0.58, 0.0, 0.5];
            2: 6.0, 0.0, [0.0, 0.32, 0.0, 0.3], VELOCITY 1.0;
            3: 4.0, 0.35, [0.0, 0.42, 0.0, 0.4], FINE 8.0;
            4: 0.0, 0.1, [0.0, 0.12, 0.0, 0.1], WAVE HISS, OFFSET 0.5;
            (by(1, 2), 0.2), (DRIFT, 0.15), (ECHO, 0.2), (ROOM, 0.3),
        ),
    ),
    fm(
        "Broken chime",
        Family::Bell,
        -3.5,
        patch!(
            1: 1.0, 0.8, [0.0, 0.62, 0.0, 0.6];
            2: 2.0 * SQRT_2, 0.8, [0.0, 0.58, 0.0, 0.6], PAN 0.4;
            3: 3.5, 0.0, [0.0, 0.7, 0.3, 0.6], FINE 30.0;
            4: 0.0, 0.0, [0.0, 0.3, 1.0, 0.6], OFFSET 0.075;
            (by(1, 2), 0.0), (how(1, 3), RING as f32), (by(1, 3), 0.8), (how(2, 3), RING as f32), (by(2, 3), 0.55),
            (by(1, 4), 0.2), (ROOM, 0.35),
        ),
    ),
    // Basses.
    fm(
        "Solid six",
        Family::Bass,
        -5.0,
        patch!(
            1: 1.0, 0.9, [0.0, 0.5, 0.55, 0.17];
            2: 1.0, 0.0, [0.0, 0.36, 0.2, 0.17], VELOCITY 0.9;
            3: 2.0, 0.0, [0.0, 0.25, 0.1, 0.15], VELOCITY 1.0;
            4: 0.5, 0.45, [0.0, 0.5, 0.6, 0.17];
            (by(1, 2), 0.42), (by(2, 3), 0.3), (by(2, 2), 0.35),
        ),
    ),
    fm(
        "Slap steel",
        Family::Bass,
        -4.0,
        patch!(
            1: 1.0, 0.85, [0.0, 0.58, 0.0, 0.17];
            2: 3.0, 0.0, [0.0, 0.3, 0.1, 0.15], VELOCITY 1.0;
            3: 1.0, 0.0, [0.0, 0.45, 0.2, 0.17], VELOCITY 0.8;
            4: 12.0, 0.0, [0.0, 0.13, 0.0, 0.1], VELOCITY 1.0;
            (by(1, 2), 0.32), (by(1, 3), 0.38), (by(1, 4), 0.3), (by(2, 2), 0.4),
        ),
    ),
    fm(
        "Growl machine",
        Family::Bass,
        -6.0,
        patch!(
            1: 1.0, 0.8, [0.05, 0.4, 0.9, 0.2], FOLD 0.15;
            2: 1.0, 0.0, [0.05, 0.4, 0.9, 0.2], SWAY 1.0;
            3: 3.0, 0.0, [0.05, 0.4, 0.8, 0.2], SWAY -0.9;
            4: 0.5, 0.5, [0.05, 0.4, 1.0, 0.2];
            (by(1, 2), 0.6), (by(1, 3), 0.35), (by(2, 2), 0.5), (LFO1 + 2, 8.0), (MODE, 2.0), (GLIDE, 0.14),
        ),
    ),
    fm(
        "Push the sub",
        Family::Bass,
        -8.0,
        patch!(
            1: 1.0, 0.95, [0.04, 0.5, 0.9, 0.2], VELOCITY 0.4;
            2: 1.0, 0.0, [0.0, 0.3, 0.12, 0.2], VELOCITY 0.8, WAVE TRIANGLE;
            (by(1, 2), 0.36), (DROP, 7.0), (DROP_TIME, 0.16), (MODE, 1.0),
        ),
    ),
    fm(
        "Reese of six",
        Family::Bass,
        -2.0,
        patch!(
            1: 1.0, 0.7, [0.06, 0.4, 1.0, 0.25], WAVE SAW, FINE 9.0;
            2: 1.0, 0.7, [0.06, 0.4, 1.0, 0.25], WAVE SAW, FINE -9.0;
            3: 1.0, 0.0, [0.06, 0.4, 1.0, 0.25], OFFSET 0.055;
            4: 0.5, 0.55, [0.06, 0.4, 1.0, 0.25];
            (by(1, 2), 0.0), (by(1, 3), 0.26), (by(2, 3), -0.26), (FILTER, 2.0), (CUTOFF, 74.0), (RESONANCE, 0.2),
            (LFO1 + 1, -1.5), (LFO1_CUTOFF, 0.18),
        ),
    ),
    fm(
        "Wobble push",
        Family::Bass,
        -5.5,
        patch!(
            1: 1.0, 0.85, [0.04, 0.4, 1.0, 0.18];
            2: 2.0, 0.0, [0.04, 0.4, 1.0, 0.18], SWAY 1.0;
            3: 1.0, 0.0, [0.04, 0.4, 1.0, 0.18], SWAY 0.8;
            4: 0.5, 0.5, [0.04, 0.4, 1.0, 0.18];
            (by(1, 2), 0.5), (by(1, 3), 0.5), (by(3, 3), 0.45), (LFO1 + 2, 5.0), (FILTER, 9.0), (CUTOFF, 92.0),
            (RESONANCE, 0.25), (LFO1_CUTOFF, 0.4), (MODE, 1.0),
        ),
    ),
    fm(
        "Dry finger",
        Family::Bass,
        -3.0,
        patch!(
            1: 1.0, 0.9, [0.03, 0.55, 0.0, 0.14];
            2: 1.0, 0.0, [0.0, 0.38, 0.12, 0.14], VELOCITY 1.0, WAVE ROUND;
            3: 5.0, 0.0, [0.0, 0.14, 0.0, 0.1], VELOCITY 1.0;
            (by(1, 2), 0.4), (by(1, 3), 0.2),
        ),
    ),
    fm(
        "Hoover duct",
        Family::Bass,
        3.5,
        patch!(
            1: 1.0, 0.6, [0.08, 0.4, 0.9, 0.3], WAVE SAW;
            2: 0.5, 0.6, [0.08, 0.4, 0.9, 0.3], WAVE PULSE;
            3: 1.0, 0.0, [0.08, 0.5, 0.6, 0.3], WAVE SQUARE;
            (by(1, 2), 0.0), (how(1, 3), FREQUENCY as f32), (by(1, 3), 0.25), (COPIES, 5.0), (DETUNE, 28.0), (DROP, -7.0),
            (DROP_TIME, 0.3), (CHORUS, 0.4), (GLIDE, 0.2),
        ),
    ),
    // Leads.
    fm(
        "Brass of six",
        Family::Lead,
        -4.5,
        patch!(
            1: 1.0, 0.7, [0.16, 0.4, 0.85, 0.22];
            2: 1.0, 0.0, [0.21, 0.42, 0.65, 0.22], VELOCITY 0.9, KEY -0.15;
            3: 1.0, 0.6, [0.17, 0.4, 0.85, 0.22], OFFSET 0.07;
            4: 1.0, 0.0, [0.23, 0.42, 0.6, 0.22], VELOCITY 0.9, OFFSET 0.05;
            (by(1, 2), 0.44), (by(2, 2), 0.4), (by(3, 4), 0.42), (VIBRATO, 0.12), (LFO2 + 3, 0.42), (ROOM, 0.2),
        ),
    ),
    fm(
        "Rip whistle",
        Family::Lead,
        -7.0,
        patch!(
            1: 1.0, 0.8, [0.08, 0.4, 1.0, 0.25];
            2: 1.5, 0.0, [0.1, 0.5, 0.4, 0.25], VELOCITY 0.8;
            (how(1, 2), FREQUENCY as f32), (by(1, 2), 0.5), (by(2, 1), 0.2), (MODE, 2.0), (GLIDE, 0.17),
            (VIBRATO, 0.16), (ECHO, 0.25), (ROOM, 0.2),
        ),
    ),
    fm(
        "Wall of six",
        Family::Lead,
        -4.5,
        patch!(
            1: 1.0, 0.7, [0.06, 0.4, 1.0, 0.3], WAVE SAW;
            2: 1.0, 0.0, [0.0, 0.4, 0.4, 0.3], VELOCITY 0.8;
            3: 2.0, 0.45, [0.06, 0.4, 1.0, 0.3], WAVE SAW, FINE 5.0;
            4: 0.5, 0.4, [0.06, 0.4, 1.0, 0.3], WAVE SQUARE;
            (by(1, 2), 0.2), (COPIES, 7.0), (DETUNE, 26.0), (BLEND, 0.9), (RANDOM, 1.0), (ROOM, 0.25), (ECHO, 0.15),
        ),
    ),
    fm(
        "Mouth organ",
        Family::Lead,
        1.5,
        patch!(
            1: 1.0, 0.7, [0.13, 0.4, 0.9, 0.2], WAVE REED;
            2: 1.0, 0.0, [0.18, 0.4, 0.8, 0.2], VELOCITY 0.9;
            3: 2.0, 0.35, [0.15, 0.4, 0.9, 0.2], WAVE REED, FINE 4.0;
            4: 0.0, 0.1, [0.1, 0.3, 0.5, 0.15], WAVE HISS, OFFSET 0.45;
            (by(1, 2), 0.25), (by(3, 2), 0.2), (VIBRATO, 0.14), (LFO2 + 3, 0.4), (FILTER, 5.0), (CUTOFF, 90.0),
            (RESONANCE, 0.0),
        ),
    ),
    fm(
        "Folded steel",
        Family::Lead,
        -8.0,
        patch!(
            1: 1.0, 0.75, [0.04, 0.55, 0.5, 0.25], FOLD 0.6, LEAN 0.2;
            2: 1.0, 0.0, [0.04, 0.6, 0.3, 0.25], VELOCITY 0.9;
            3: 1.0, 0.5, [0.04, 0.55, 0.5, 0.25], FOLD 0.5, OFFSET 0.07;
            (by(1, 2), 0.3), (by(3, 2), 0.24), (MODE, 2.0), (GLIDE, 0.13), (VIBRATO, 0.12), (ECHO, 0.25),
        ),
    ),
    fm(
        "Screamer",
        Family::Lead,
        -7.0,
        patch!(
            1: 1.0, 0.7, [0.04, 0.4, 1.0, 0.2];
            2: 2.0, 0.0, [0.0, 0.6, 0.6, 0.2];
            3: 3.0, 0.0, [0.0, 0.7, 0.4, 0.2];
            (by(1, 2), 0.42), (by(2, 3), 0.35), (by(3, 1), 0.3), (by(1, 1), 0.5), (COPIES, 3.0), (DETUNE, 10.0),
            (MODE, 2.0), (GLIDE, 0.15), (VIBRATO, 0.15), (ECHO, 0.2),
        ),
    ),
    // Pads.
    fm(
        "Frost pad",
        Family::Pad,
        0.5,
        patch!(
            1: 1.0, 0.6, [0.45, 0.6, 0.85, 0.65];
            2: 3.0, 0.0, [0.6, 0.7, 0.5, 0.65], SWAY 0.4;
            3: 2.0, 0.35, [0.52, 0.6, 0.8, 0.65], WAVE GLASS, FINE 6.0;
            4: 0.5, 0.35, [0.4, 0.6, 1.0, 0.65];
            (by(1, 2), 0.24), (LFO1 + 1, -2.5), (COPIES, 5.0), (DETUNE, 12.0), (RANDOM, 1.0), (CHORUS, 0.3),
            (ROOM, 0.5), (ROOM_SIZE, 0.85),
        ),
    ),
    fm(
        "Slow bloom",
        Family::Pad,
        -8.5,
        patch!(
            1: 1.0, 0.7, [0.4, 0.6, 1.0, 0.7];
            2: 1.0, 0.0, [0.75, 0.8, 0.7, 0.7], OFFSET 0.045;
            3: 1.0, 0.5, [0.45, 0.6, 1.0, 0.7], FINE 7.0, PAN 0.4;
            4: 2.0, 0.0, [0.8, 0.8, 0.6, 0.7], OFFSET -0.05;
            5: 1.0, 0.5, [0.45, 0.6, 1.0, 0.7], FINE -7.0, PAN -0.4;
            (by(1, 2), 0.4), (by(3, 4), 0.32), (by(5, 4), 0.32), (by(2, 2), 0.3), (ROOM, 0.4), (ROOM_SIZE, 0.8),
            (KEY_SPEED, 0.05),
        ),
    ),
    fm(
        "Choir of glass",
        Family::Pad,
        -4.0,
        patch!(
            1: 1.0, 0.9, [0.42, 0.5, 1.0, 0.62], WAVE HOLLOW;
            2: 1.0, 0.0, [0.5, 0.5, 0.8, 0.62];
            3: 2.0, 0.65, [0.46, 0.5, 1.0, 0.62], WAVE ROUND;
            4: 0.0, 0.0, [0.4, 0.5, 1.0, 0.6], OFFSET 0.1;
            (by(1, 2), 0.2), (by(3, 4), 0.14), (FILTER, 11.0), (CUTOFF, 66.0), (TRACK, 0.0), (RESONANCE, 0.3),
            (COPIES, 5.0), (DETUNE, 14.0), (VIBRATO, 0.1), (LFO1 + 1, -3.0), (LFO1_CUTOFF, 0.25), (ROOM, 0.45),
        ),
    ),
    fm(
        "Drift sea",
        Family::Pad,
        0.5,
        patch!(
            1: 0.5, 0.6, [0.5, 0.6, 1.0, 0.75];
            2: 1.5, 0.0, [0.6, 0.6, 0.8, 0.75], SWAY 0.8;
            3: 1.0, 0.5, [0.55, 0.6, 1.0, 0.75], PAN -0.3;
            4: 2.5, 0.0, [0.7, 0.6, 0.7, 0.75], SWAY -0.8;
            5: 4.0, 0.14, [0.65, 0.6, 1.0, 0.75], WAVE HISS, SWAY 0.6;
            (by(1, 2), 0.34), (by(3, 4), 0.26), (LFO1, 6.0), (LFO1 + 1, -2.0), (COPIES, 3.0), (DETUNE, 16.0),
            (DRIFT, 0.4), (ROOM, 0.55), (ROOM_SIZE, 0.95),
        ),
    ),
    fm(
        "Silk thread",
        Family::Pad,
        -3.0,
        patch!(
            1: 1.0, 0.6, [0.38, 0.5, 0.9, 0.55], WAVE TRIANGLE;
            2: 2.0, 0.0, [0.4, 0.6, 0.6, 0.55], WAVE TRIANGLE;
            3: 3.0, 0.25, [0.44, 0.5, 0.9, 0.55], FINE 4.0;
            (by(1, 2), 0.2), (LFO2_BRIGHT, 0.3), (LFO2 + 1, -1.0), (COPIES, 7.0), (DETUNE, 9.0), (CHORUS, 0.4),
            (ROOM, 0.35),
        ),
    ),
    // Strings and winds.
    fm(
        "Bowed wire",
        Family::Strings,
        -4.0,
        patch!(
            1: 1.0, 0.7, [0.26, 0.4, 0.9, 0.3], WAVE SAW;
            2: 1.0, 0.0, [0.3, 0.5, 0.7, 0.3], VELOCITY 0.9;
            3: 2.0, 0.25, [0.3, 0.4, 0.9, 0.3], WAVE SAW, FINE 5.0;
            4: 6.0, 0.08, [0.1, 0.3, 0.4, 0.2], WAVE HISS;
            (by(1, 2), 0.22), (FILTER, 1.0), (CUTOFF, 96.0), (VIBRATO, 0.15), (LFO2 + 3, 0.45), (ROOM, 0.25),
        ),
    ),
    fm(
        "Soft section",
        Family::Strings,
        -0.5,
        patch!(
            1: 1.0, 0.65, [0.34, 0.5, 0.95, 0.42], WAVE SAW;
            2: 1.0, 0.0, [0.36, 0.5, 0.6, 0.42];
            3: 0.5, 0.35, [0.36, 0.5, 0.95, 0.42], WAVE SAW, FINE -5.0;
            (by(1, 2), 0.2), (COPIES, 7.0), (DETUNE, 20.0), (RANDOM, 1.0), (FILTER, 1.0), (CUTOFF, 92.0),
            (OPEN, 0.8), (OPEN_ATTACK, 0.4), (OPEN_SUSTAIN, 0.6), (VIBRATO, 0.1), (ROOM, 0.35),
        ),
    ),
    fm(
        "Breath flute",
        Family::Strings,
        -11.5,
        patch!(
            1: 1.0, 0.8, [0.18, 0.4, 0.9, 0.22];
            2: 1.0, 0.0, [0.14, 0.32, 0.45, 0.2], VELOCITY 0.8;
            3: 3.0, 0.14, [0.1, 0.2, 0.35, 0.2], WAVE HISS;
            4: 2.0, 0.18, [0.15, 0.35, 0.5, 0.2];
            (by(1, 2), 0.2), (by(4, 3), 0.16), (VIBRATO, 0.14), (LFO2 + 3, 0.42), (ROOM, 0.3),
        ),
    ),
    fm(
        "Reed player",
        Family::Strings,
        -13.0,
        patch!(
            1: 1.0, 0.75, [0.15, 0.4, 0.9, 0.18];
            2: 2.0, 0.0, [0.17, 0.4, 0.75, 0.18], VELOCITY 0.8;
            3: 0.0, 0.06, [0.1, 0.25, 0.3, 0.15], WAVE HISS, OFFSET 0.4;
            (by(1, 2), 0.36), (by(2, 2), 0.25), (VIBRATO, 0.12), (LFO2 + 3, 0.42), (ROOM, 0.2),
        ),
    ),
    fm(
        "Muted horns",
        Family::Strings,
        -7.5,
        patch!(
            1: 1.0, 0.7, [0.17, 0.4, 0.8, 0.2];
            2: 1.0, 0.0, [0.2, 0.36, 0.45, 0.2], VELOCITY 1.0;
            3: 1.0, 0.45, [0.18, 0.4, 0.8, 0.2], WAVE TWICE, FINE 6.0;
            (by(1, 2), 0.36), (by(3, 2), 0.2), (by(2, 2), 0.3), (COPIES, 3.0), (DETUNE, 9.0), (ROOM, 0.25),
        ),
    ),
    // Plucks.
    fm(
        "Silk koto",
        Family::Pluck,
        -9.0,
        patch!(
            1: 1.0, 0.8, [0.0, 0.58, 0.0, 0.35];
            2: 3.0, 0.0, [0.0, 0.33, 0.06, 0.3], VELOCITY 1.0;
            3: 5.0, 0.0, [0.0, 0.2, 0.0, 0.2], VELOCITY 1.0;
            (by(1, 2), 0.34), (by(1, 3), 0.28), (DROP, 0.6), (DROP_TIME, 0.2), (ROOM, 0.25),
        ),
    ),
    fm(
        "Kalimba six",
        Family::Pluck,
        -6.5,
        patch!(
            1: 1.0, 0.85, [0.0, 0.42, 0.0, 0.3];
            2: 5.5, 0.0, [0.0, 0.18, 0.0, 0.2], VELOCITY 1.0;
            3: 6.0, 0.16, [0.0, 0.26, 0.0, 0.2], FINE 22.0;
            4: 0.0, 0.16, [0.0, 0.11, 0.0, 0.1], WAVE HISS, OFFSET 0.38;
            (by(1, 2), 0.3), (ROOM, 0.2),
        ),
    ),
    fm(
        "Nylon six",
        Family::Pluck,
        -8.5,
        patch!(
            1: 1.0, 0.8, [0.0, 0.55, 0.0, 0.26];
            2: 1.0, 0.0, [0.0, 0.42, 0.1, 0.25], VELOCITY 0.9, KEY -0.3;
            3: 3.0, 0.0, [0.0, 0.22, 0.0, 0.2], VELOCITY 1.0, KEY -0.3;
            4: 2.0, 0.2, [0.0, 0.36, 0.0, 0.22];
            (by(1, 2), 0.32), (by(1, 3), 0.24), (by(2, 2), 0.2), (ROOM, 0.18),
        ),
    ),
    fm(
        "Log marimba",
        Family::Pluck,
        -6.0,
        patch!(
            1: 1.0, 0.9, [0.0, 0.4, 0.0, 0.3];
            2: 4.0, 0.3, [0.0, 0.24, 0.0, 0.2], VELOCITY 1.0;
            3: 10.0, 0.0, [0.0, 0.12, 0.0, 0.1], VELOCITY 1.0;
            (by(1, 2), 0.0), (by(1, 3), 0.18), (by(2, 3), 0.15), (KEY_SPEED, 0.45), (ROOM, 0.2),
        ),
    ),
    fm(
        "Hollow pluck",
        Family::Pluck,
        -3.0,
        patch!(
            1: 1.0, 0.8, [0.0, 0.42, 0.0, 0.28], WAVE HOLLOW;
            2: 2.0, 0.0, [0.0, 0.26, 0.0, 0.2], VELOCITY 0.9;
            3: 1.0, 0.4, [0.0, 0.48, 0.0, 0.28], FINE 8.0;
            (by(1, 2), 0.3), (ECHO, 0.3), (ECHO_BEATS, 7.0), (ROOM, 0.25),
        ),
    ),
    fm(
        "Data pluck",
        Family::Pluck,
        -0.5,
        patch!(
            1: 1.0, 0.75, [0.0, 0.36, 0.0, 0.24];
            2: 1.0, 0.0, [0.0, 0.26, 0.0, 0.2];
            3: 7.0, 0.0, [0.0, 0.2, 0.0, 0.2], VELOCITY 1.0;
            (by(1, 2), 0.5), (by(2, 3), 0.28), (by(2, 2), 0.4), (COPIES, 3.0), (DETUNE, 9.0), (ECHO, 0.35),
            (ECHO_BEATS, 3.0), (ROOM, 0.15),
        ),
    ),
    fm(
        "Drawn harp",
        Family::Pluck,
        -7.0,
        patch!(
            1: 1.0, 0.8, [0.0, 0.62, 0.0, 0.45], WAVE DRAWN;
            2: 2.0, 0.0, [0.0, 0.3, 0.0, 0.3], VELOCITY 1.0;
            (by(1, 2), 0.18), (PARTIAL + 1, 0.5), (PARTIAL + 2, 0.3), (PARTIAL + 4, 0.2), (PARTIAL + 6, 0.1),
            (PARTIAL + 9, 0.06), (ROOM, 0.35),
        ),
    ),
    // Effects.
    fm(
        "Laser fall",
        Family::Fx,
        -5.0,
        patch!(
            1: 1.0, 0.8, [0.0, 0.45, 0.0, 0.3], SWEEP 36.0;
            2: 2.0, 0.0, [0.0, 0.4, 0.0, 0.3];
            (by(1, 2), 0.4), (by(1, 1), 0.3), (ECHO, 0.4), (ECHO_BEATS, 5.0), (ROOM, 0.3),
        ),
    ),
    fm(
        "Engine start",
        Family::Fx,
        -11.0,
        patch!(
            1: 0.5, 0.9, [0.3, 0.7, 0.9, 0.5];
            2: 0.0, 0.0, [0.3, 0.7, 1.0, 0.5], OFFSET 0.17;
            3: 0.5, 0.0, [0.7, 0.7, 1.0, 0.5];
            (how(1, 2), FREQUENCY as f32), (by(1, 2), 0.6), (by(1, 3), 0.6), (by(3, 3), 0.7), (DROP, -19.0),
            (DROP_TIME, 0.7), (COPIES, 3.0), (ROOM, 0.3),
        ),
    ),
    fm(
        "Lost station",
        Family::Fx,
        2.0,
        patch!(
            1: 0.0, 0.5, [0.3, 0.6, 1.0, 0.4], OFFSET 0.5, SWAY 0.7;
            2: 0.0, 0.0, [0.3, 0.6, 1.0, 0.4], OFFSET 0.09;
            3: 0.0, 0.25, [0.2, 0.5, 1.0, 0.4], WAVE HISS, OFFSET 0.35, SWAY -0.6;
            4: 3.0, 0.3, [0.3, 0.6, 1.0, 0.4];
            (how(1, 2), FREQUENCY as f32), (by(1, 2), 0.5), (how(4, 3), RING as f32), (by(4, 3), 0.8), (LFO1, 5.0),
            (LFO1 + 1, 2.5), (FILTER, 5.0), (CUTOFF, 92.0), (ROOM, 0.25),
        ),
    ),
    fm(
        "Two-tone alarm",
        Family::Fx,
        -7.0,
        patch!(
            1: 1.0, 0.7, [0.05, 0.4, 1.0, 0.3], WAVE SQUARE;
            2: 0.0, 0.0, [0.0, 0.4, 1.0, 0.3], WAVE SQUARE, OFFSET 0.074;
            3: 1.0, 0.4, [0.05, 0.4, 1.0, 0.3], WAVE SAW, FINE 12.0;
            (how(1, 2), FREQUENCY as f32), (by(1, 2), 0.16), (how(3, 2), FREQUENCY as f32), (by(3, 2), 0.16),
            (ROOM, 0.4), (ECHO, 0.2),
        ),
    ),
    fm(
        "Swarm",
        Family::Fx,
        -12.0,
        patch!(
            1: 1.0, 0.9, [0.3, 0.6, 1.0, 0.6];
            2: SQRT_2, 0.0, [0.45, 0.6, 1.0, 0.6], SWAY 0.8;
            3: 1.732_050_8, 0.0, [0.5, 0.6, 1.0, 0.6], SWAY -0.8;
            (by(1, 2), 0.6), (by(2, 3), 0.5), (by(3, 1), 0.4), (LFO1, 5.0), (LFO1 + 1, 3.0), (COPIES, 7.0),
            (DETUNE, 70.0), (ROOM, 0.5), (ROOM_SIZE, 0.9),
        ),
    ),
    // Drums, a channel each: most keep their pitch whatever the key.
    fm(
        "Punch kick",
        Family::Drum,
        -0.5,
        patch!(
            1: 0.25, 1.0, [0.0, 0.37, 0.0, 0.25], VELOCITY 0.4;
            2: 0.5, 0.0, [0.0, 0.18, 0.0, 0.2], VELOCITY 0.8;
            3: 0.0, 0.25, [0.0, 0.07, 0.0, 0.1], WAVE HISS, OFFSET 0.3;
            (by(1, 2), 0.3), (DROP, 40.0), (DROP_TIME, 0.21), (TUNE, -4.0), (KEY_SPEED, 0.0),
        ),
    ),
    fm(
        "Tin snare",
        Family::Drum,
        -1.5,
        patch!(
            1: 0.0, 0.7, [0.0, 0.25, 0.0, 0.2], OFFSET 0.335, VELOCITY 0.5;
            2: 0.0, 0.0, [0.0, 0.16, 0.0, 0.2], OFFSET 0.41;
            3: 0.0, 0.75, [0.0, 0.29, 0.0, 0.2], WAVE HISS, OFFSET 0.7, VELOCITY 0.5;
            4: 0.0, 0.0, [0.0, 0.3, 0.3, 0.2], OFFSET 0.47;
            (by(1, 2), 0.42), (how(3, 4), RING as f32), (by(3, 4), 0.4), (FILTER, 3.0), (CUTOFF, 52.0), (TRACK, 0.0),
            (KEY_SPEED, 0.0),
        ),
    ),
    fm(
        "Wire hat",
        Family::Drum,
        -15.5,
        patch!(
            1: 0.0, 1.0, [0.0, 0.23, 0.0, 0.15], OFFSET 0.86, VELOCITY 0.5, WAVE SQUARE;
            2: 0.0, 0.0, [0.0, 0.3, 0.6, 0.15], OFFSET 0.72, WAVE SQUARE;
            3: 0.0, 0.0, [0.0, 0.3, 0.6, 0.15], OFFSET 0.95;
            4: 0.0, 0.9, [0.0, 0.2, 0.0, 0.15], WAVE HISS, OFFSET 1.0;
            (by(1, 2), 0.55), (by(2, 3), 0.5), (FILTER, 4.0), (CUTOFF, 111.0), (TRACK, 0.0), (KEY_SPEED, 0.0),
        ),
    ),
    fm(
        "Dented bell",
        Family::Drum,
        0.0,
        patch!(
            1: 1.0, 0.7, [0.0, 0.32, 0.0, 0.25], WAVE SQUARE, OFFSET 0.45;
            2: 1.5, 0.6, [0.0, 0.3, 0.0, 0.25], WAVE SQUARE, OFFSET 0.42;
            3: 1.0, 0.0, [0.0, 0.12, 0.0, 0.1], VELOCITY 1.0;
            (by(1, 2), 0.0), (by(1, 3), 0.3), (FILTER, 5.0), (CUTOFF, 88.0), (RESONANCE, 0.3), (TRACK, 0.0),
        ),
    ),
];
