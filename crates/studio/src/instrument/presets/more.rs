//! The organ's presets, the designed drums, the electric pianos and the pianos.

use super::{Engine, Family, Preset};
use crate::instrument::drum::{
    self, AGAIN, BODY, CLAPS, COLOUR, DECAY, DROP, DROP_TIME, FILTER, KEY_UP, METAL, METAL_PITCH, NOISE, NOISE_DECAY,
    OVERTONE, PITCH, PUSH, RATIO, SHAPE, SHARP,
};
use crate::instrument::organ::{
    ATTACK, CLICK, DEPTH, DRIVE, LEAK, MODEL, PEDAL_HIGH, PEDALS, PERC, PERC_DECAY, PERC_LEVEL, RELEASE, ROTARY, TONE,
    VIBRATO,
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

/// Those with pedals, and more of the player's own settings. Pedals below 48: the keys under C3.
pub const ORGAN_MORE: [Preset; 10] = [
    organ("Split jazz", Family::Keys, -4.5, bars!(8 8 8 0 0 0 0 0 0, (PERC, 2.0), (VIBRATO, 6.0), (PEDALS, 48.0))),
    organ(
        "Split church",
        Family::Keys,
        -5.5,
        bars!(0 0 8 8 4 8 0 0 6, (MODEL, 2.0), (ROTARY, 0.0), (RELEASE, 0.45), (LEAK, 0.0), (DRIVE, 0.0), (PEDALS, 48.0), (PEDAL_HIGH, 6.0)),
    ),
    organ(
        "Squabble blues",
        Family::Keys,
        -6.0,
        bars!(8 8 8 0 0 0 0 0 8, (PERC, 2.0), (PERC_DECAY, 0.35), (DRIVE, 0.4)),
    ),
    organ(
        "Reggae shuffle",
        Family::Keys,
        -3.0,
        bars!(8 8 8 0 0 0 0 0 0, (PERC, 1.0), (VIBRATO, 3.0), (CLICK, 0.7), (TONE, 0.2)),
    ),
    organ(
        "Prog solo",
        Family::Lead,
        -4.0,
        bars!(8 8 8 6 4 2 0 2 6, (DRIVE, 0.65), (ROTARY, 3.0), (PERC, 2.0), (VIBRATO, 6.0)),
    ),
    organ(
        "Garage stab",
        Family::Keys,
        -1.5,
        bars!(0 0 8 6 0 0 0 0 0, (PERC, 1.0), (PERC_LEVEL, 1.0), (PERC_DECAY, 0.22), (ROTARY, 0.0), (CLICK, 0.4), (RELEASE, 0.12)),
    ),
    organ(
        "Glass flutes",
        Family::Pad,
        0.5,
        bars!(0 0 6 0 0 6 0 0 4, (MODEL, 2.0), (ATTACK, 0.35), (RELEASE, 0.5), (VIBRATO, 2.0), (ROTARY, 0.0)),
    ),
    organ(
        "Toy organ",
        Family::Keys,
        -4.0,
        bars!(0 0 0 8 0 5 0 0 0, (MODEL, 1.0), (VIBRATO, 1.0), (ROTARY, 0.0), (CLICK, 0.3), (TONE, 0.4)),
    ),
    organ(
        "Ghost whistle",
        Family::Lead,
        -1.0,
        bars!(0 0 0 0 0 8 0 0 2, (VIBRATO, 3.0), (ATTACK, 0.2), (RELEASE, 0.35), (LEAK, 0.0), (CLICK, 0.0)),
    ),
    organ(
        "Dub organ bass",
        Family::Bass,
        1.0,
        bars!(8 0 8 0 0 0 0 0 0, (MODEL, 1.0), (ROTARY, 0.0), (TONE, -0.7), (CLICK, 0.2), (LEAK, 0.0)),
    ),
];

const fn one(name: &'static str, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family: Family::Drum, engine: Engine::Drum, knobs, rows: &[], volume: Some(volume) }
}

const HIT: usize = drum::CLICK;
const DIRT: usize = drum::DRIVE;
/// No body: hands, hats and cymbals are noise alone.
const NONE: (usize, f32) = (BODY, 0.0);
const LOW: (usize, f32) = (FILTER, 0.0);
const BAND: (usize, f32) = (FILTER, 1.0);

/// A drum's knobs by name.
macro_rules! k {
    ($($knob:ident $v:literal)*) => { &[$(k!(@ $knob $v)),*] };
    (@ NONE $v:literal) => { NONE };
    (@ LOW $v:literal) => { LOW };
    (@ BAND $v:literal) => { BAND };
    (@ $knob:ident $v:literal) => { ($knob, $v as f32) };
}

// Pitch and colour are keys: 31 is 49 Hz, 43 is 98 Hz, 55 is 196 Hz, 100 is 2.6 kHz, 118 is 7.5 kHz.
pub const DRUM: [Preset; 28] = [
    one("Kick 808", 0.5, k!(PITCH 31 DROP 30 DROP_TIME 0.2 DECAY 0.62 HIT 0.15 DIRT 0.1)),
    one(
        "Kick 909",
        1.0,
        k!(PITCH 33 DROP 42 DROP_TIME 0.22 DECAY 0.38 HIT 0.5 NOISE 0.12 NOISE_DECAY 0.15 LOW 0 COLOUR 105 DIRT 0.25),
    ),
    one("Kick house", 0.5, k!(PITCH 32 DROP 36 DROP_TIME 0.24 DECAY 0.42 HIT 0.3 SHAPE 0.1 DIRT 0.15)),
    one("Kick hard", 3.5, k!(PITCH 34 DROP 48 DROP_TIME 0.26 DECAY 0.4 SHAPE 0.35 HIT 0.6 DIRT 0.6)),
    one("Kick sub", 1.0, k!(PITCH 29 DROP 18 DROP_TIME 0.25 DECAY 0.7 HIT 0)),
    one(
        "Kick live",
        0.0,
        k!(PITCH 36 DROP 24 DROP_TIME 0.18 DECAY 0.3 OVERTONE 0.15 RATIO 1.6 NOISE 0.2 NOISE_DECAY 0.2 LOW 0 COLOUR 95 HIT 0.5),
    ),
    one(
        "Snare 808",
        -2.5,
        k!(PITCH 53.5 DROP 6 DROP_TIME 0.1 DECAY 0.3 BODY 0.7 OVERTONE 0.5 RATIO 1.83 NOISE 0.7 NOISE_DECAY 0.33 COLOUR 88),
    ),
    one(
        "Snare 909",
        -1.5,
        k!(PITCH 55 DROP 14 DROP_TIME 0.12 DECAY 0.26 BODY 0.8 OVERTONE 0.3 NOISE 0.9 NOISE_DECAY 0.36 BAND 0 COLOUR 104 SHARP 0.1 HIT 0.4 DIRT 0.2),
    ),
    one("Snare tight", -3.0, k!(PITCH 57 DROP 10 DECAY 0.2 NOISE 0.8 NOISE_DECAY 0.25 HIT 0.5)),
    one(
        "Snare trap",
        -1.5,
        k!(PITCH 58 DROP 16 DROP_TIME 0.1 DECAY 0.18 BODY 0.6 NOISE 1 NOISE_DECAY 0.3 COLOUR 108 HIT 0.6 DIRT 0.3),
    ),
    one(
        "Rim shot",
        -4.5,
        k!(PITCH 76 DROP 4 DECAY 0.12 BODY 0.8 OVERTONE 0.6 RATIO 2.4 PUSH 0.3 NOISE 0.2 NOISE_DECAY 0.08 HIT 0.8),
    ),
    one("Clap 909", 3.0, k!(NONE 0 NOISE 1 NOISE_DECAY 0.34 BAND 0 COLOUR 85 SHARP 0.35 CLAPS 4 HIT 0)),
    one("Clap tight", 4.0, k!(NONE 0 NOISE 1 NOISE_DECAY 0.22 BAND 0 COLOUR 90 SHARP 0.3 CLAPS 3 HIT 0)),
    one("Snap", -1.0, k!(NONE 0 NOISE 1 NOISE_DECAY 0.15 BAND 0 COLOUR 96 SHARP 0.6 CLAPS 2 HIT 0.3)),
    one("Hat closed", -4.0, k!(NONE 0 NOISE 1 METAL 1 NOISE_DECAY 0.16 COLOUR 118 HIT 0)),
    one("Hat open", -6.0, k!(NONE 0 NOISE 1 METAL 1 NOISE_DECAY 0.48 COLOUR 118 HIT 0 KEY_UP 1)),
    one("Hat noise", -7.5, k!(NONE 0 NOISE 1 NOISE_DECAY 0.14 COLOUR 121 HIT 0)),
    one("Shaker", -4.0, k!(NONE 0 NOISE 1 NOISE_DECAY 0.2 BAND 0 COLOUR 115 CLAPS 2 HIT 0)),
    one("Crash", -5.5, k!(NONE 0 NOISE 1 METAL 0.5 NOISE_DECAY 0.8 COLOUR 108 HIT 0.1 AGAIN 1)),
    one(
        "Ride",
        -7.5,
        k!(NONE 0 NOISE 0.8 METAL 0.9 METAL_PITCH 5 NOISE_DECAY 0.7 BAND 0 COLOUR 114 SHARP 0.3 HIT 0.3 AGAIN 1),
    ),
    one("Tom low", -1.0, k!(PITCH 43.3 DROP 12 DROP_TIME 0.2 DECAY 0.42 NOISE 0.1 NOISE_DECAY 0.1 LOW 0 COLOUR 90)),
    one("Tom high", -1.0, k!(PITCH 50.4 DROP 12 DROP_TIME 0.18 DECAY 0.36 NOISE 0.1 NOISE_DECAY 0.1 LOW 0 COLOUR 94)),
    one("Conga", -2.5, k!(PITCH 55.35 DROP 5 DROP_TIME 0.08 DECAY 0.28 OVERTONE 0.3 RATIO 1.9 HIT 0.35)),
    one("Cowbell", -5.5, k!(PITCH 72.5 DROP 0 DECAY 0.3 SHAPE 0.8 BODY 0.7 OVERTONE 0.8 RATIO 1.48 PUSH 0.2 HIT 0.1)),
    one("Clave", -5.0, k!(PITCH 99 DROP 0 DECAY 0.14)),
    one("Laser", -3.5, k!(PITCH 40 DROP 72 DROP_TIME 0.3 DECAY 0.3 SHAPE 0.3 HIT 0)),
    one("Blip", -5.0, k!(PITCH 81 DROP 0 DECAY 0.12 HIT 0)),
    one("Tick", -5.5, k!(PITCH 93 DROP 0 DECAY 0.06 HIT 0.6)),
];

const fn keys(name: &'static str, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family: Family::Keys, engine: Engine::Epiano, knobs, rows: &[], volume: Some(volume) }
}

// The electric piano's knobs: 0 model (0 tines, 1 reeds, 2 clavinet), 1 bark, 2 pickup off centre, 3 bell,
// 4 hardness, 5 decay, 6 release, 7 key knock, 8 age, 9 tremolo, 10 its rate, 11 its width, 12 chorus, 13 drive,
// 14 treble.
pub const EPIANO: [Preset; 12] = [
    keys("Stage tines", -13.0, &[]),
    keys("Suitcase", -10.0, &[(1, 0.4), (9, 0.6), (10, 2.4), (14, -0.15)]),
    keys("Barking tines", -13.0, &[(1, 0.8), (2, 0.5), (4, 1.0), (3, 0.3), (13, 0.3)]),
    keys("Glass tines", -12.0, &[(1, 0.3), (3, 0.9), (14, 0.6), (12, 0.3), (5, 0.6)]),
    keys("Ballad tines", -11.0, &[(1, 0.35), (3, 0.6), (12, 0.8), (6, 0.4), (14, 0.2)]),
    keys("Mellow tines", -11.0, &[(1, 0.2), (2, 0.1), (3, 0.15), (14, -0.5), (7, 0.1)]),
    keys("Reed piano", -12.0, &[(0, 1.0), (1, 0.5), (3, 0.3)]),
    keys("Reed tremolo", -9.0, &[(0, 1.0), (1, 0.45), (9, 0.55), (10, 2.6), (11, 0.0)]),
    keys("Dirty reeds", -9.0, &[(0, 1.0), (1, 0.75), (2, 0.6), (4, 1.0), (13, 0.6), (14, 0.2)]),
    keys("Funk clavinet", -12.0, &[(0, 2.0), (1, 0.6), (6, 0.1), (7, 0.5), (14, 0.4)]),
    keys("Muted clavinet", -7.0, &[(0, 2.0), (1, 0.45), (5, 0.15), (6, 0.08), (7, 0.6), (14, -0.2)]),
    keys("Night keys", -8.5, &[(1, 0.25), (3, 0.5), (5, 0.8), (6, 0.5), (9, 0.3), (10, 1.0), (12, 0.6), (14, -0.2)]),
];

const fn piano(name: &'static str, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family: Family::Keys, engine: Engine::Piano, knobs, rows: &[], volume: Some(volume) }
}

// The piano's knobs: 0 model (0 grand, 1 upright, 2 honky-tonk), 1 hammer hardness, 2 brightness, 3 decay,
// 4 release, 5 strings apart, 6 stiffness, 7 hammer knock, 8 where it is hit, 9 width, 10 pedal.
pub const PIANO: [Preset; 8] = [
    piano("Grand piano", -6.0, &[]),
    piano("Soft grand", -5.5, &[(1, 0.4), (2, 0.3), (7, 0.15), (4, 0.35)]),
    piano("Bright grand", -6.0, &[(1, 0.8), (2, 0.8), (5, 0.35), (7, 0.4)]),
    piano("Upright piano", -4.0, &[(0, 1.0)]),
    piano("Felt piano", -2.0, &[(0, 1.0), (1, 0.2), (2, 0.15), (7, 0.8), (5, 0.4), (4, 0.4)]),
    piano("Honky-tonk", -3.0, &[(0, 2.0), (2, 0.65), (5, 0.6)]),
    piano("Pedal piano", -6.5, &[(2, 0.4), (3, 0.65), (10, 1.0), (9, 0.9)]),
    piano("Toy piano", 0.0, &[(0, 1.0), (1, 1.0), (2, 0.9), (3, 0.2), (6, 1.0), (8, 0.05), (11, 12.0), (5, 0.8)]),
];
