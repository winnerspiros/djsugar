//! The boom's presets: 808s for bass lines, in tune at their own keys, and kicks for steps.

use super::{Engine, Family, Preset};
use crate::instrument::boom::{
    AIR, AIR_COLOUR, AIR_TIME, ATTACK, DECAY, DECAY_CURVE, DRIVE, DRIVEN, DROP, DROP_CURVE, DROP_TIME, GLIDE, HOLD,
    KEY_UP, KNOCK, KNOCK_LEVEL, KNOCK_PITCH, KNOCK_TIME, LOW_CUT, OVER, PITCH, RELEASE, SAG, SECOND, SNAP, SNAP_TIME,
    START, SUB, SUSTAIN, THIRD, TONE, TRACK, WEIGHT, WIDTH,
};

const fn low(name: &'static str, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family: Family::Bass, engine: Engine::Boom, knobs, rows: &[], volume: Some(volume) }
}

const fn kick(name: &'static str, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family: Family::Drum, engine: Engine::Boom, knobs, rows: &[], volume: Some(volume) }
}

const BEATER: (usize, f32) = (KNOCK, 1.0);
const WOOD: (usize, f32) = (KNOCK, 2.0);
const HISS: (usize, f32) = (KNOCK, 3.0);
const CHIRP: (usize, f32) = (KNOCK, 4.0);
const NEEDLE: (usize, f32) = (KNOCK, 5.0);
const TUBE: (usize, f32) = (DRIVE, 1.0);
const HARD: (usize, f32) = (DRIVE, 2.0);
const FOLD: (usize, f32) = (DRIVE, 3.0);
const CRUSH: (usize, f32) = (DRIVE, 4.0);
/// Rings to its end whatever its key does, and starts afresh each time: what a step wants.
const SHOT: (usize, f32) = (KEY_UP, 0.0);
const AFRESH: (usize, f32) = (OVER, 2.0);

/// Knobs by name with their values; those that are a pair already stand alone.
macro_rules! k {
    ($($knob:ident $($v:literal)?),* $(,)?) => { &[$(k!(@ $knob $($v)?)),*] };
    (@ $knob:ident $v:literal) => { ($knob, $v as f32) };
    (@ $pair:ident) => { $pair };
}

pub const BOOM: [Preset; 32] = [
    low("808 classic", -7.0, &[]),
    low("808 sub", -6.5, k!(DROP 12, SNAP 0, KNOCK_LEVEL 0, DRIVEN 0.05, DECAY 0.62, HOLD 0.25, RELEASE 0.25)),
    low("808 long tail", -9.0, k!(DECAY 0.72, HOLD 0.3, DRIVEN 0.25, SECOND 0.1, RELEASE 0.3)),
    low("808 short", -4.0, k!(DECAY 0.42, HOLD 0.1, DROP 28, SNAP 18, KNOCK_LEVEL 0.4)),
    low("808 warm", -11.5, k!(DRIVEN 0.45, SECOND 0.25, TONE 88, DECAY 0.6, WEIGHT 2)),
    low("808 tape", -9.0, k!(TUBE, DRIVEN 0.5, TONE 96, SECOND 0.15, DECAY 0.58, WEIGHT 1.5, SAG -0.5)),
    low("808 dirt", -12.0, k!(HARD, DRIVEN 0.45, THIRD 0.2, TONE 108, SUB 0.3, DECAY 0.6)),
    low("808 blown", -13.0, k!(HARD, DRIVEN 0.85, THIRD 0.3, SUB 0.5, TONE 112, DECAY 0.62, KNOCK_LEVEL 0.5)),
    low("808 folded", -10.0, k!(FOLD, DRIVEN 0.4, SUB 0.6, TONE 104, DECAY 0.6, WIDTH 0.3)),
    low("808 crushed", -6.0, k!(CRUSH, DRIVEN 0.55, SUB 0.4, TONE 110, DECAY 0.55)),
    low("808 wide", -12.5, k!(DRIVEN 0.55, THIRD 0.4, SECOND 0.2, WIDTH 0.8, SUB 0.3, DECAY 0.6)),
    low(
        "808 drill slide",
        -10.0,
        k!(GLIDE 0.24, DRIVEN 0.35, SECOND 0.2, DECAY 0.65, HOLD 0.3, KNOCK_LEVEL 0.35, RELEASE 0.15),
    ),
    low("808 slide again", -8.0, k!(OVER 1, GLIDE 0.16, DRIVEN 0.3, DECAY 0.52)),
    low(
        "808 bowed",
        -9.0,
        k!(ATTACK 0.2, DROP 0, SNAP 0, KNOCK_LEVEL 0, SUSTAIN 0.8, SECOND 0.3, DRIVEN 0.3, RELEASE 0.3),
    ),
    low(
        "808 dusty",
        -9.5,
        k!(NEEDLE, KNOCK_LEVEL 0.9, KNOCK_TIME 0.45, KNOCK_PITCH 112, DRIVEN 0.35, TONE 92, DECAY 0.55),
    ),
    low("808 pluck", -5.5, k!(DECAY 0.36, HOLD 0, THIRD 0.4, DRIVEN 0.4, DROP 12, TONE 100, KNOCK_LEVEL 0.35)),
    kick("Boom kick", -2.0, k!(PITCH 31, SHOT, AFRESH, DROP 30, DROP_TIME 0.26, SNAP 18, HOLD 0.1, DECAY 0.5)),
    kick(
        "Kick punch",
        -3.5,
        k!(PITCH 32, SHOT, AFRESH, DROP 40, DROP_TIME 0.28, DROP_CURVE 0.4, SNAP 30, HOLD 0.15, DECAY 0.4, DRIVEN 0.35, KNOCK_LEVEL 0.45),
    ),
    kick(
        "Kick deep house",
        -2.0,
        k!(PITCH 31, SHOT, AFRESH, BEATER, DROP 26, DROP_TIME 0.3, HOLD 0.1, DECAY 0.44, KNOCK_LEVEL 0.4, KNOCK_PITCH 88, TONE 100),
    ),
    kick(
        "Kick techno",
        -3.5,
        k!(PITCH 33, SHOT, AFRESH, DROP 44, DROP_TIME 0.32, DROP_CURVE 0.5, HOLD 0.2, DECAY 0.42, TUBE, DRIVEN 0.55, KNOCK_LEVEL 0.35, WEIGHT 2),
    ),
    kick(
        "Kick rumble",
        -7.0,
        k!(PITCH 29, SHOT, AFRESH, DROP 40, DROP_TIME 0.3, HOLD 0.24, DECAY 0.6, DECAY_CURVE -0.3, AIR 0.5, AIR_COLOUR 64, AIR_TIME 0.45, DRIVEN 0.5, TONE 84),
    ),
    kick(
        "Kick hardstyle",
        -9.5,
        k!(PITCH 33, SHOT, AFRESH, DROP 56, DROP_TIME 0.38, DROP_CURVE 0.7, HARD, DRIVEN 0.95, HOLD 0.28, DECAY 0.45, THIRD 0.3, SUB 0.3, TONE 116),
    ),
    kick(
        "Kick gabber",
        -6.5,
        k!(PITCH 35, SHOT, AFRESH, DROP 48, DROP_TIME 0.36, FOLD, DRIVEN 0.6, HOLD 0.26, DECAY 0.42, KNOCK_LEVEL 0.6, TONE 112, SUB 0.4),
    ),
    kick(
        "Kick trap",
        -4.0,
        k!(PITCH 34, SHOT, AFRESH, DROP 36, DROP_TIME 0.2, SNAP 36, SNAP_TIME 0.12, DECAY 0.36, HISS, KNOCK_LEVEL 0.5, KNOCK_PITCH 110, DRIVEN 0.3),
    ),
    kick(
        "Kick acoustic",
        -5.5,
        k!(PITCH 36, SHOT, AFRESH, BEATER, DROP 14, DROP_TIME 0.2, SNAP 20, HOLD 0.05, DECAY 0.36, KNOCK_LEVEL 0.7, KNOCK_PITCH 92, KNOCK_TIME 0.18, AIR 0.3, AIR_COLOUR 84, AIR_TIME 0.28, SECOND 0.1),
    ),
    kick(
        "Kick wooden",
        -5.5,
        k!(PITCH 37, SHOT, AFRESH, WOOD, DROP 18, DROP_TIME 0.18, DECAY 0.34, KNOCK_LEVEL 0.65, KNOCK_PITCH 86, KNOCK_TIME 0.2),
    ),
    kick(
        "Kick lo-fi",
        -6.0,
        k!(PITCH 35, SHOT, AFRESH, NEEDLE, CRUSH, DRIVEN 0.4, DROP 24, DROP_TIME 0.22, DECAY 0.38, KNOCK_LEVEL 0.8, KNOCK_TIME 0.4, TONE 88),
    ),
    kick(
        "Kick chirp",
        -5.5,
        k!(PITCH 32, SHOT, AFRESH, CHIRP, KNOCK_LEVEL 0.7, KNOCK_PITCH 100, KNOCK_TIME 0.2, DROP 36, DECAY 0.42),
    ),
    kick(
        "Kick thud",
        -3.5,
        k!(PITCH 30, SHOT, AFRESH, DROP 16, DROP_TIME 0.2, SNAP 0, DECAY 0.36, KNOCK_LEVEL 0, TONE 70, DRIVEN 0.3),
    ),
    kick(
        "Kick tight",
        -3.0,
        k!(PITCH 36, SHOT, AFRESH, DROP 32, DROP_TIME 0.2, DECAY 0.28, HOLD 0.12, KNOCK_LEVEL 0.45, LOW_CUT 24, START 0.1),
    ),
    kick(
        "Kick bassline",
        -6.0,
        k!(PITCH 60, TRACK 1, OVER 2, DROP 36, DROP_TIME 0.26, DECAY 0.5, HOLD 0.2, DRIVEN 0.4, SECOND 0.2, KNOCK_LEVEL 0.4),
    ),
    kick(
        "Zap down",
        -5.5,
        k!(PITCH 40, SHOT, AFRESH, DROP 72, DROP_TIME 0.42, DROP_CURVE -0.2, SNAP 0, DECAY 0.42, THIRD 0.3, KNOCK_LEVEL 0, WIDTH 0.5),
    ),
];
