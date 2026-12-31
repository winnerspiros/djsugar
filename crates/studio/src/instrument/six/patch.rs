//! The six-operator synth's knobs, and what they come to once worked out for the voices.

use crate::instrument::deep::filter::TYPES;
use crate::instrument::deep::modulate::SHAPES;
use crate::instrument::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use crate::param::Desc;

pub const OPS: usize = 6;
/// Operators are worked out this many at a time.
pub const LANES: usize = 8;
/// The most detuned copies of a note.
pub const COPIES: usize = 4;

/// The operators' waves. Each is a mix of a sine, its size, its cube and its octave, so all six are worked out in
/// one go whatever their waves.
pub const WAVES: [&str; 8] = ["Sine", "Half", "Full", "Square", "Saw", "Triangle", "Octave", "Twelfth"];
/// How much of the sine, its size, its cube and its octave each wave has.
const MIXES: [[f32; 4]; WAVES.len()] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.65, 0.65, 0.0, 0.0],
    [0.0, 1.5, 0.0, 0.0],
    [2.0, 0.0, -1.333, 0.0],
    [1.5, 0.0, -1.0, 0.375],
    [0.667, 0.0, 0.444, 0.0],
    [0.6, 0.0, 0.0, 0.6],
    [2.5, 0.0, -2.5, 0.0],
];

const MODES: [&str; 3] = ["Poly", "Mono", "Legato"];
/// The first six of the deep synth's shapes and its drift: its drawn steps are left out.
const LFO_SHAPES: &[&str] = SHAPES.split_at(7).0;
const TIES: [&str; 2] = ["Keys", "Fixed"];
const SYNC: [&str; 9] = ["Free", "1/32", "1/16", "1/8", "1/4", "1/2", "1 bar", "2 bars", "4 bars"];
const SYNC_BEATS: [f32; SYNC.len()] = [0.0, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];

pub mod at {
    pub const BRIGHTNESS: usize = 0;
    pub const COPIES: usize = 1;
    pub const SPREAD: usize = 2;
    pub const WIDTH: usize = 3;
    pub const CHORUS: usize = 4;
    pub const MODE: usize = 5;
    pub const GLIDE: usize = 6;
    pub const TUNE: usize = 7;
    pub const VOLUME: usize = 8;

    /// Operator knobs, from `OP + o * PER_OP`.
    pub const OP: usize = 9;
    pub const LEVEL: usize = 0;
    pub const OUT: usize = 1;
    pub const PAN: usize = 2;
    pub const TIMES: usize = 3;
    pub const FINE: usize = 4;
    pub const DETUNE: usize = 5;
    pub const TIE: usize = 6;
    pub const FIXED: usize = 7;
    pub const WAVE: usize = 8;
    pub const ATTACK: usize = 9;
    pub const DECAY: usize = 10;
    pub const BREAK: usize = 11;
    pub const FALL: usize = 12;
    pub const SUSTAIN: usize = 13;
    pub const RELEASE: usize = 14;
    pub const TOUCH: usize = 15;
    pub const LOW_KEYS: usize = 16;
    pub const HIGH_KEYS: usize = 17;
    pub const MIDDLE: usize = 18;
    pub const FASTER: usize = 19;
    pub const PER_OP: usize = 20;

    /// The matrix: how far operator `from` pushes operator `to`, at `PUSH + to * 6 + from`.
    pub const PUSH: usize = OP + super::OPS * PER_OP;

    pub const LFO: usize = PUSH + super::OPS * super::OPS;
    pub const LFO_SHAPE: usize = LFO;
    pub const LFO_RATE: usize = LFO + 1;
    pub const LFO_SYNC: usize = LFO + 2;
    pub const LFO_RISE: usize = LFO + 3;
    pub const LFO_PITCH: usize = LFO + 4;
    pub const LFO_BRIGHT: usize = LFO + 5;
    pub const LFO_VOLUME: usize = LFO + 6;
    pub const BEND: usize = LFO + 7;
    pub const BEND_TIME: usize = LFO + 8;

    pub const FILTER: usize = LFO + 9;
    pub const CUTOFF: usize = FILTER + 1;
    pub const RESONANCE: usize = FILTER + 2;
    pub const DRIVE: usize = FILTER + 3;
    pub const TRACK: usize = FILTER + 4;
    pub const SWEEP: usize = FILTER + 5;
    pub const SWEEP_TIME: usize = FILTER + 6;
    pub const COUNT: usize = FILTER + 7;

    /// Operator `o`'s knob `k`.
    pub const fn op(o: usize, k: usize) -> usize {
        OP + o * PER_OP + k
    }

    /// How far operator `from` pushes `to`.
    pub const fn push(to: usize, from: usize) -> usize {
        PUSH + to * super::OPS + from
    }
}

macro_rules! operator {
    ($n:literal, $level:expr, $out:expr) => {
        [
            knob(concat!("Level ", $n), 0.0, 1.0, $level, Shown::Percent),
            knob(concat!("Out ", $n), 0.0, 1.0, $out, Shown::Percent),
            knob(concat!("Pan ", $n), -1.0, 1.0, 0.0, Shown::Pan),
            knob(concat!("Times ", $n), 0.0, 32.0, 1.0, Shown::Harmonic),
            knob(concat!("Fine ", $n), 0.0, 1.0, 0.0, Shown::Percent),
            knob(concat!("Detune ", $n), -50.0, 50.0, 0.0, Shown::Cents),
            choice(concat!("Pitch ", $n), &TIES, 0),
            knob(concat!("Fixed ", $n), -48.0, 120.0, 60.0, Shown::Pitch),
            choice(concat!("Wave ", $n), &WAVES, 0),
            knob(concat!("Attack ", $n), 0.0, 1.0, 0.0, Shown::Time),
            knob(concat!("Decay ", $n), 0.0, 1.0, 0.45, Shown::Time),
            knob(concat!("Break ", $n), 0.0, 1.0, 0.8, Shown::Percent),
            knob(concat!("Fall ", $n), 0.0, 1.0, 0.7, Shown::Time),
            knob(concat!("Sustain ", $n), 0.0, 1.0, 0.0, Shown::Percent),
            knob(concat!("Release ", $n), 0.0, 1.0, 0.35, Shown::Time),
            knob(concat!("Touch ", $n), 0.0, 1.0, 0.3, Shown::Percent),
            knob(concat!("Low keys ", $n), -1.0, 1.0, 0.0, Shown::Percent),
            knob(concat!("High keys ", $n), -1.0, 1.0, 0.0, Shown::Percent),
            knob(concat!("Middle ", $n), 0.0, 127.0, 60.0, Shown::Pitch),
            knob(concat!("Faster ", $n), 0.0, 1.0, 0.3, Shown::Percent),
        ]
    };
}

macro_rules! pushed {
    ($to:literal: $($from:literal $depth:expr),*) => {
        [$(knob(concat!($from, " into ", $to), -1.0, 1.0, $depth, Shown::Percent)),*]
    };
}

pub const KNOBS: [Knob; at::COUNT] = {
    let voice = [
        knob("Brightness", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Copies", 1.0, COPIES as f32, 1.0, Shown::Whole),
        knob("Spread", 0.0, 50.0, 12.0, Shown::Cents),
        knob("Width", 0.0, 1.0, 0.8, Shown::Percent),
        knob("Chorus", 0.0, 1.0, 0.0, Shown::Percent),
        choice("Mode", &MODES, 0),
        knob("Glide", 0.0, 1.0, 0.0, Shown::Time),
        knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
        knob("Volume", -60.0, 6.0, -10.0, Shown::Decibels),
    ];
    let ops = [
        operator!(1, 1.0, 1.0),
        operator!(2, 0.75, 0.0),
        operator!(3, 0.0, 0.0),
        operator!(4, 0.0, 0.0),
        operator!(5, 0.0, 0.0),
        operator!(6, 0.0, 0.0),
    ];
    let matrix = [
        pushed!(1: 1 0.0, 2 0.7, 3 0.0, 4 0.0, 5 0.0, 6 0.0),
        pushed!(2: 1 0.0, 2 0.0, 3 0.0, 4 0.0, 5 0.0, 6 0.0),
        pushed!(3: 1 0.0, 2 0.0, 3 0.0, 4 0.0, 5 0.0, 6 0.0),
        pushed!(4: 1 0.0, 2 0.0, 3 0.0, 4 0.0, 5 0.0, 6 0.0),
        pushed!(5: 1 0.0, 2 0.0, 3 0.0, 4 0.0, 5 0.0, 6 0.0),
        pushed!(6: 1 0.0, 2 0.0, 3 0.0, 4 0.0, 5 0.0, 6 0.0),
    ];
    let rest = [
        choice("LFO shape", LFO_SHAPES, 0),
        knob("LFO rate", -5.0, 5.0, 2.4, Shown::Rate),
        choice("LFO beats", &SYNC, 0),
        knob("LFO rise", 0.0, 1.0, 0.0, Shown::Time),
        knob("Vibrato", 0.0, 1.0, 0.0, Shown::Percent),
        knob("LFO to brightness", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Tremolo", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Pitch bend in", -48.0, 48.0, 0.0, Shown::Semitones),
        knob("Bend time", 0.0, 1.0, 0.2, Shown::Time),
        choice("Filter", &TYPES, 0),
        knob("Cutoff", 0.0, 135.0, 135.0, Shown::Pitch),
        knob("Resonance", 0.0, 1.0, 0.1, Shown::Percent),
        knob("Filter drive", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Follow keys", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Sweep", -8.0, 8.0, 0.0, Shown::Octaves),
        knob("Sweep time", 0.0, 1.0, 0.35, Shown::Time),
    ];
    let mut out = [voice[0]; at::COUNT];
    let mut i = 0;
    while i < at::COUNT {
        out[i] = if i < at::OP {
            voice[i]
        } else if i < at::PUSH {
            ops[(i - at::OP) / at::PER_OP][(i - at::OP) % at::PER_OP]
        } else if i < at::LFO {
            matrix[(i - at::PUSH) / OPS][(i - at::PUSH) % OPS]
        } else {
            rest[i - at::LFO]
        };
        i += 1;
    }
    out
};
pub const PARAMS: [Desc; at::COUNT] = descs(&KNOBS);
pub const GROUPS: [Group; 10] = groups([
    ("Voice", 9),
    ("Operator 1", at::PER_OP),
    ("Operator 2", at::PER_OP),
    ("Operator 3", at::PER_OP),
    ("Operator 4", at::PER_OP),
    ("Operator 5", at::PER_OP),
    ("Operator 6", at::PER_OP),
    ("Matrix", OPS * OPS),
    ("Movement", 9),
    ("Filter", 7),
]);

/// Turns an operator at full level pushes another by with the matrix all the way up.
const REACH: f32 = 2.0;
/// Decibels between a level of nought and one.
pub const SPAN: f32 = 72.0;

/// The gain of a level from 0 to 1: even steps to the ear, and silence at nought.
#[inline]
pub fn gain(level: f32) -> f32 {
    const FLOOR: f32 = 1.0 / 4096.0;
    if level <= 0.0 {
        0.0
    } else {
        crate::dsp::fast_exp2((level - 1.0) * (SPAN / 6.0206)) - FLOOR * (1.0 - level).max(0.0)
    }
}

/// The level that [`gain`] turns into `g`.
pub fn level(g: f32) -> f32 {
    (1.0 + crate::dsp::fast_log2(g.max(1e-6)) * (6.0206 / SPAN)).max(0.0)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Op {
    /// 0 is off.
    pub level: f32,
    /// What of it is heard on each side.
    pub out: [f32; 2],
    /// Times the note's pitch, or the hertz it keeps.
    pub times: f32,
    pub fixed: bool,
    /// Frames up, down to the break, on to the sustain, and for the whole way down once let go.
    pub attack: f32,
    pub decay: f32,
    pub fall: f32,
    pub release: f32,
    pub broken: f32,
    pub sustain: f32,
    pub touch: f32,
    /// Level a key gains below and above the middle.
    pub keys: [f32; 2],
    pub middle: f32,
    pub faster: f32,
}

/// Every knob worked out for the voices.
#[derive(Clone, Debug)]
pub struct Patch {
    pub op: [Op; OPS],
    /// The waves as mixes, by part and operator.
    pub mix: [[f32; LANES]; 4],
    /// Some wave is not a plain sine; and some has its octave.
    pub shaped: bool,
    pub octaves: bool,
    /// Turns pushed into `[to]` by `[from]`.
    pub push: [[f32; OPS]; OPS],
    pub bright: f32,
    pub copies: usize,
    /// Each copy's pitch, and its gain on each side.
    pub copy: [(f32, [f32; 2]); COPIES],
    /// Its sides differ.
    pub wide: bool,
    pub tune: f32,
    pub lfo: usize,
    /// Cycles a second, or beats a cycle where not nought.
    pub lfo_rate: f32,
    pub lfo_beats: f32,
    pub rise: f32,
    pub vibrato: f32,
    pub shimmer: f32,
    pub tremolo: f32,
    pub bend: f32,
    pub bend_time: f32,
    pub filter: u8,
    pub cutoff: f32,
    pub resonance: f32,
    pub drive: f32,
    pub track: f32,
    pub sweep: f32,
    pub sweep_time: f32,
}

impl Patch {
    /// Works the knobs out; allocates nothing.
    pub fn new(p: &[f32], rate: f32) -> Self {
        let frames = |t: f32| seconds(t) * rate;
        let place = |v: f32| v.round() as usize;
        let mut mix = [[0.0; LANES]; 4];
        let op = std::array::from_fn(|o| {
            let k = &p[at::op(o, 0)..][..at::PER_OP];
            for (m, part) in mix.iter_mut().zip(MIXES[place(k[at::WAVE]).min(WAVES.len() - 1)]) {
                m[o] = part;
            }
            let fixed = k[at::TIE] >= 0.5;
            let whole = k[at::TIMES].round();
            let times = if whole < 1.0 { 0.5 } else { whole } * (1.0 + k[at::FINE]) * (k[at::DETUNE] / 1200.0).exp2();
            let (out, pan) = (k[at::OUT] * k[at::OUT], k[at::PAN]);
            Op {
                level: k[at::LEVEL],
                out: [out * (1.0 - pan).min(1.0), out * (1.0 + pan).min(1.0)],
                times: if fixed { crate::dsp::key_to_hz(k[at::FIXED]) } else { times },
                fixed,
                attack: frames(k[at::ATTACK]),
                decay: frames(k[at::DECAY]),
                fall: frames(k[at::FALL]),
                // Never so short that it clicks.
                release: frames(k[at::RELEASE]) + 0.004 * rate,
                broken: k[at::BREAK],
                sustain: k[at::SUSTAIN],
                touch: k[at::TOUCH] * 36.0 / SPAN,
                keys: [k[at::LOW_KEYS], k[at::HIGH_KEYS]].map(|v| v * 2.0 / SPAN),
                middle: k[at::MIDDLE],
                faster: k[at::FASTER] / 12.0,
            }
        });
        let push = std::array::from_fn(|to| {
            std::array::from_fn(|from| {
                let v = p[at::push(to, from)];
                v * v.abs() * REACH
            })
        });
        let copies = place(p[at::COPIES]).clamp(1, COPIES);
        let even = 1.0 / (copies as f32).sqrt();
        let copy = std::array::from_fn(|c| {
            let x = if copies == 1 { 0.0 } else { 2.0 * c as f32 / (copies - 1) as f32 - 1.0 };
            let lean = x * p[at::WIDTH];
            ((x * p[at::SPREAD] / 1200.0).exp2(), [(1.0 - lean).min(1.0) * even, (1.0 + lean).min(1.0) * even])
        });
        let panned = (0..OPS).any(|o| p[at::op(o, at::PAN)] != 0.0);
        let b = p[at::BRIGHTNESS];
        Self {
            op,
            mix,
            shaped: (0..OPS).any(|o| p[at::op(o, at::WAVE)] >= 0.5),
            octaves: mix[3].iter().any(|v| *v != 0.0),
            push,
            bright: if b < 0.0 { (1.0 + b) * (1.0 + b) } else { 1.0 + 3.0 * b },
            copies,
            copy,
            wide: panned || (copies > 1 && p[at::WIDTH] > 0.0),
            tune: p[at::TUNE],
            lfo: place(p[at::LFO_SHAPE]),
            lfo_rate: p[at::LFO_RATE].exp2(),
            lfo_beats: SYNC_BEATS[place(p[at::LFO_SYNC]).min(SYNC_BEATS.len() - 1)],
            rise: frames(p[at::LFO_RISE]),
            // Finely near nought: half way is a violin's.
            vibrato: p[at::LFO_PITCH].powi(3) * 12.0,
            shimmer: p[at::LFO_BRIGHT] * 2.0,
            tremolo: p[at::LFO_VOLUME],
            bend: p[at::BEND],
            bend_time: frames(p[at::BEND_TIME]).max(1.0),
            filter: place(p[at::FILTER]) as u8,
            cutoff: p[at::CUTOFF],
            resonance: p[at::RESONANCE],
            drive: p[at::DRIVE],
            track: p[at::TRACK],
            sweep: p[at::SWEEP] * 12.0,
            sweep_time: frames(p[at::SWEEP_TIME]).max(1.0),
        }
    }
}

/// How the operators of a classic six-operator layout stand: who pushes whom (`(from, to)` from 1), who feeds back
/// into whom, and who is heard (operator 1 the lowest bit).
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub pushes: &'static [(u8, u8)],
    pub back: (u8, u8),
    pub heard: u8,
}

const fn layout(pushes: &'static [(u8, u8)], back: (u8, u8), heard: u8) -> Layout {
    Layout { pushes, back, heard }
}

/// The thirty-two layouts of the six-operator keyboards of the eighties, in their order, which banks of their sounds
/// name by number.
pub const LAYOUTS: [Layout; 32] = {
    const TWO_FOUR: &[(u8, u8)] = &[(2, 1), (6, 5), (5, 4), (4, 3)];
    const THREE_THREE: &[(u8, u8)] = &[(3, 2), (2, 1), (6, 5), (5, 4)];
    const PAIRS: &[(u8, u8)] = &[(2, 1), (4, 3), (6, 5)];
    const PAIR_FORK: &[(u8, u8)] = &[(2, 1), (4, 3), (6, 5), (5, 3)];
    const STACK_TWO: &[(u8, u8)] = &[(3, 2), (2, 1), (5, 4), (6, 4)];
    const PAIR_THREE: &[(u8, u8)] = &[(2, 1), (4, 3), (5, 3), (6, 3)];
    const PAIR_LONG: &[(u8, u8)] = &[(2, 1), (5, 4), (6, 4), (4, 3)];
    const ONE_FORK: &[(u8, u8)] = &[(2, 1), (4, 3), (3, 1), (6, 5), (5, 1)];
    const FOUR_THREE: &[(u8, u8)] = &[(3, 2), (5, 4), (6, 4)];
    [
        layout(TWO_FOUR, (6, 6), 0b00_0101),
        layout(TWO_FOUR, (2, 2), 0b00_0101),
        layout(THREE_THREE, (6, 6), 0b00_1001),
        layout(THREE_THREE, (4, 6), 0b00_1001),
        layout(PAIRS, (6, 6), 0b01_0101),
        layout(PAIRS, (5, 6), 0b01_0101),
        layout(PAIR_FORK, (6, 6), 0b00_0101),
        layout(PAIR_FORK, (4, 4), 0b00_0101),
        layout(PAIR_FORK, (2, 2), 0b00_0101),
        layout(STACK_TWO, (3, 3), 0b00_1001),
        layout(STACK_TWO, (6, 6), 0b00_1001),
        layout(PAIR_THREE, (2, 2), 0b00_0101),
        layout(PAIR_THREE, (6, 6), 0b00_0101),
        layout(PAIR_LONG, (6, 6), 0b00_0101),
        layout(PAIR_LONG, (2, 2), 0b00_0101),
        layout(ONE_FORK, (6, 6), 0b00_0001),
        layout(ONE_FORK, (2, 2), 0b00_0001),
        layout(&[(2, 1), (3, 1), (6, 5), (5, 4), (4, 1)], (3, 3), 0b00_0001),
        layout(&[(3, 2), (2, 1), (6, 4), (6, 5)], (6, 6), 0b01_1001),
        layout(&[(3, 1), (3, 2), (5, 4), (6, 4)], (3, 3), 0b00_1011),
        layout(&[(3, 1), (3, 2), (6, 4), (6, 5)], (3, 3), 0b01_1011),
        layout(&[(2, 1), (6, 3), (6, 4), (6, 5)], (6, 6), 0b01_1101),
        layout(&[(3, 2), (6, 4), (6, 5)], (6, 6), 0b01_1011),
        layout(&[(6, 3), (6, 4), (6, 5)], (6, 6), 0b01_1111),
        layout(&[(6, 4), (6, 5)], (6, 6), 0b01_1111),
        layout(FOUR_THREE, (6, 6), 0b00_1011),
        layout(FOUR_THREE, (3, 3), 0b00_1011),
        layout(&[(2, 1), (5, 4), (4, 3)], (5, 5), 0b10_0101),
        layout(&[(4, 3), (6, 5)], (6, 6), 0b01_0111),
        layout(&[(5, 4), (4, 3)], (5, 5), 0b10_0111),
        layout(&[(6, 5)], (6, 6), 0b01_1111),
        layout(&[], (6, 6), 0b11_1111),
    ]
};

impl Layout {
    /// Sets the matrix and who is heard in `p` to this layout, its feedback at `back` (0 to 1).
    pub fn lay(&self, p: &mut [f32], back: f32) {
        if p.len() < at::COUNT {
            return;
        }
        p[at::PUSH..at::LFO].fill(0.0);
        let cell = |(from, to): (u8, u8)| at::push(usize::from(to) - 1, usize::from(from) - 1);
        self.pushes.iter().for_each(|&x| p[cell(x)] = 1.0);
        p[cell(self.back)] = back;
        (0..OPS).for_each(|o| p[at::op(o, at::OUT)] = f32::from(self.heard >> o & 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_knob_has_a_name_of_its_own_and_a_place_in_a_section() {
        let mut names = KNOBS.map(|k| k.desc.name).to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), KNOBS.len());
        let last = GROUPS[GROUPS.len() - 1];
        assert_eq!(last.first + last.count, at::COUNT);
        assert_eq!(KNOBS[at::op(2, at::RELEASE)].desc.name, "Release 3");
        assert_eq!(KNOBS[at::push(0, 1)].desc.name, "2 into 1");
        assert_eq!(KNOBS[at::SWEEP_TIME].desc.name, "Sweep time");
        const { assert!(at::COUNT + 3 <= 256) };
    }

    #[test]
    fn a_level_is_even_steps_of_gain_and_back() {
        assert_eq!(gain(0.0), 0.0);
        assert!((gain(1.0) - 1.0).abs() < 1e-5);
        assert!((crate::dsp::gain_to_db(gain(0.5)) + 36.0).abs() < 0.1);
        for g in [1.0f32, 0.3, 0.05] {
            assert!((gain(level(g)) / g - 1.0).abs() < 0.02, "{g}");
        }
    }

    #[test]
    fn in_every_layout_all_six_operators_have_work_and_only_heard_ones_end_a_chain() {
        for (n, l) in LAYOUTS.iter().enumerate() {
            for o in 1..=OPS as u8 {
                let heard = l.heard >> (o - 1) & 1 == 1;
                let pushes = l.pushes.iter().any(|p| p.0 == o);
                assert!(heard != pushes, "layout {}: operator {o}", n + 1);
            }
            let mut p = PARAMS.map(|d| d.default);
            l.lay(&mut p, 0.5);
            let set = p[at::PUSH..at::LFO].iter().filter(|v| **v != 0.0).count();
            assert_eq!(set, l.pushes.len() + 1);
        }
    }
}
