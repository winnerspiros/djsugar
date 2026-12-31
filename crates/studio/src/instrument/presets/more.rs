//! The organ's presets.

use super::{Engine, Family, Preset};
use crate::instrument::organ::{
    ATTACK, CLICK, DEPTH, DRIVE, LEAK, MODEL, PERC, PERC_DECAY, PERC_LEVEL, RELEASE, ROTARY, TONE, VIBRATO,
};

const fn organ(name: &'static str, family: Family, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family, engine: Engine::Organ, knobs, rows: &[], volume: Some(volume) }
}

/// The nine drawbars as an organist writes them, then any other knobs.
macro_rules! bars {
    ($a:literal $b:literal $c:literal $d:literal $e:literal $f:literal $g:literal $h:literal $i:literal $(, $more:expr)*) => {
        &[
            (0, $a as f32),
            (1, $b as f32),
            (2, $c as f32),
            (3, $d as f32),
            (4, $e as f32),
            (5, $f as f32),
            (6, $g as f32),
            (7, $h as f32),
            (8, $i as f32),
            $($more),*
        ]
    };
}

// Percussion: 1 second, 2 third. Model: 0 tone wheels, 1 transistors, 2 pipes. Vibrato: 1 to 3 V, 4 to 6 C.
// Speaker: 0 off, 1 stopped, 2 slow, 3 fast.
pub const ORGAN: [Preset; 16] = [
    organ("Jazz drawbars", Family::Keys, -4.5, bars!(8 8 8 0 0 0 0 0 0, (PERC, 2.0), (VIBRATO, 6.0))),
    organ("Gospel shout", Family::Keys, -7.5, bars!(8 8 8 8 8 8 8 8 8, (VIBRATO, 6.0), (ROTARY, 3.0), (DRIVE, 0.35))),
    organ("Soft flutes", Family::Keys, 0.5, bars!(0 0 8 4 0 0 0 0 0, (CLICK, 0.15), (LEAK, 0.05))),
    organ("Onions", Family::Keys, -4.5, bars!(8 8 8 8 0 0 0 0 0, (PERC, 1.0), (PERC_DECAY, 0.35), (CLICK, 0.6))),
    organ("Paler shade", Family::Keys, -4.0, bars!(6 8 8 6 0 0 0 0 0, (VIBRATO, 5.0), (TONE, -0.15))),
    organ(
        "Rock stack",
        Family::Keys,
        -3.5,
        bars!(8 8 8 5 0 0 0 0 3, (DRIVE, 0.8), (ROTARY, 1.0), (CLICK, 0.7), (LEAK, 0.3)),
    ),
    organ("Whistle stop", Family::Keys, -3.5, bars!(8 0 0 0 0 0 0 0 8, (PERC, 1.0), (PERC_LEVEL, 0.8))),
    organ("Bubble", Family::Keys, -1.5, bars!(0 0 6 8 7 6 0 0 0, (CLICK, 0.8), (ROTARY, 3.0), (DEPTH, 0.4))),
    organ(
        "Club organ",
        Family::Keys,
        -1.0,
        bars!(0 0 8 0 0 0 0 0 0, (PERC, 1.0), (PERC_LEVEL, 1.0), (PERC_DECAY, 0.3), (ROTARY, 0.0), (CLICK, 0.5)),
    ),
    organ(
        "Pedal bass",
        Family::Bass,
        3.0,
        bars!(8 0 8 0 0 0 0 0 0, (ROTARY, 0.0), (TONE, -0.3), (DRIVE, 0.3), (CLICK, 0.6), (LEAK, 0.0)),
    ),
    organ(
        "Combo sixties",
        Family::Keys,
        -4.5,
        bars!(0 4 8 7 6 0 4 2 0, (MODEL, 1.0), (VIBRATO, 3.0), (ROTARY, 0.0), (CLICK, 0.1), (LEAK, 0.0)),
    ),
    organ(
        "Seaside reeds",
        Family::Keys,
        -4.5,
        bars!(8 0 8 0 0 0 4 0 0, (MODEL, 1.0), (VIBRATO, 2.0), (ROTARY, 0.0), (CLICK, 0.2), (TONE, 0.2)),
    ),
    organ(
        "Cathedral",
        Family::Keys,
        -6.0,
        bars!(8 0 8 8 0 8 0 0 6, (MODEL, 2.0), (ROTARY, 0.0), (ATTACK, 0.2), (RELEASE, 0.45), (LEAK, 0.0), (DRIVE, 0.0)),
    ),
    organ(
        "Chapel flute",
        Family::Keys,
        -0.5,
        bars!(0 0 8 0 6 0 0 0 0, (MODEL, 2.0), (VIBRATO, 2.0), (ROTARY, 0.0), (RELEASE, 0.3), (LEAK, 0.0), (DRIVE, 0.0)),
    ),
    organ(
        "Theatre swell",
        Family::Pad,
        -5.5,
        bars!(8 8 8 8 0 8 0 0 6, (MODEL, 2.0), (VIBRATO, 3.0), (ATTACK, 0.45), (RELEASE, 0.5), (TONE, 0.2)),
    ),
    organ(
        "Reed pad",
        Family::Pad,
        -2.0,
        bars!(0 6 8 6 0 4 0 0 0, (MODEL, 1.0), (VIBRATO, 6.0), (ATTACK, 0.5), (RELEASE, 0.5), (ROTARY, 2.0), (TONE, -0.3), (CLICK, 0.0)),
    ),
];
