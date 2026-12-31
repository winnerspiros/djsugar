//! The FM synth's knobs, and what they come to once worked out for the voices.

use super::wave::{DRAWN, NOISE, PARTIALS, WAVES};
use crate::dsp::{db_to_gain, key_to_hz};
use crate::instrument::deep::filter::TYPES;
use crate::instrument::deep::modulate::{SHAPES, Slopes};
use crate::instrument::deep::patch::{BEAT_NAMES, BEATS, MODES};
use crate::instrument::knobs::{Group, Knob, Shown, choice, descs, groups, knob, offset, seconds};
use crate::param::Desc;

/// Operators.
pub const OPS: usize = 6;
/// The most copies a note stacks.
pub const COPIES: usize = 9;

/// The ways one operator works on another: its phase pushed, its speed pushed, or its sound multiplied.
pub const WAYS: [&str; 3] = ["Phase", "Frequency", "Ring"];
pub const PHASE: u8 = 0;
pub const FREQUENCY: u8 = 1;
pub const RING: u8 = 2;

/// An operator's pitch as times the note's. At nought it stands still but for its offset, so it keeps one pitch
/// whatever the key.
pub const RATIOS: [(&str, f32); 40] = [
    ("Fixed", 0.0),
    ("1/8", 0.125),
    ("1/4", 0.25),
    ("1/3", 1.0 / 3.0),
    ("1/2", 0.5),
    ("2/3", 2.0 / 3.0),
    ("3/4", 0.75),
    ("1", 1.0),
    ("5/4", 1.25),
    ("4/3", 4.0 / 3.0),
    ("1.41", std::f32::consts::SQRT_2),
    ("3/2", 1.5),
    ("1.73", 1.732_050_8),
    ("2", 2.0),
    ("5/2", 2.5),
    ("2.83", 2.0 * std::f32::consts::SQRT_2),
    ("3", 3.0),
    ("3.46", 3.464_101_6),
    ("7/2", 3.5),
    ("4", 4.0),
    ("9/2", 4.5),
    ("5", 5.0),
    ("11/2", 5.5),
    ("6", 6.0),
    ("7", 7.0),
    ("8", 8.0),
    ("9", 9.0),
    ("10", 10.0),
    ("11", 11.0),
    ("12", 12.0),
    ("13", 13.0),
    ("14", 14.0),
    ("15", 15.0),
    ("16", 16.0),
    ("18", 18.0),
    ("20", 20.0),
    ("22", 22.0),
    ("24", 24.0),
    ("28", 28.0),
    ("32", 32.0),
];
/// The place in [`RATIOS`] of the note's own pitch.
pub const UNISON: usize = 7;
const RATIO_NAMES: [&str; RATIOS.len()] = {
    let mut out = [""; RATIOS.len()];
    let mut i = 0;
    while i < out.len() {
        out[i] = RATIOS[i].0;
        i += 1;
    }
    out
};

/// Every LFO shape but the drawn steps.
const SWAYS: &[&str] = SHAPES.split_at(7).0;
/// The echo's lengths: up to a bar.
const ECHOES: &[&str] = BEAT_NAMES.split_at(12).0;

/// Where each section's knobs start.
pub mod at {
    use super::{OPS, PARTIALS};
    /// Into operator `t` from `f`: the way at `MATRIX + (t * 6 + f) * 2`, how much after it.
    pub const MATRIX: usize = 0;
    pub const OP: usize = MATRIX + OPS * OPS * 2;
    pub const PER_OP: usize = 20;
    pub const WAVE: usize = 0;
    pub const LEAN: usize = 1;
    pub const FOLD: usize = 2;
    pub const RATIO: usize = 3;
    pub const FINE: usize = 4;
    pub const OFFSET: usize = 5;
    pub const START: usize = 6;
    pub const OUT: usize = 7;
    pub const PAN: usize = 8;
    pub const VELOCITY: usize = 9;
    pub const KEY: usize = 10;
    pub const DELAY: usize = 11;
    pub const ATTACK: usize = 12;
    pub const DECAY: usize = 13;
    pub const SUSTAIN: usize = 14;
    pub const FADE: usize = 15;
    pub const RELEASE: usize = 16;
    pub const BEND: usize = 17;
    pub const SWEEP: usize = 18;
    pub const SWAY: usize = 19;
    pub const PARTIAL: usize = OP + OPS * PER_OP;
    pub const FILTER: usize = PARTIAL + PARTIALS;
    pub const CUTOFF: usize = FILTER + 1;
    pub const RESONANCE: usize = FILTER + 2;
    pub const TRACK: usize = FILTER + 3;
    pub const OPEN: usize = FILTER + 4;
    pub const OPEN_ATTACK: usize = FILTER + 5;
    pub const OPEN_DECAY: usize = FILTER + 6;
    pub const OPEN_SUSTAIN: usize = FILTER + 7;
    /// Shape, rate, beats and rise of each LFO, then what it moves for the whole sound.
    pub const LFO1: usize = FILTER + 8;
    pub const LFO1_CUTOFF: usize = LFO1 + 4;
    pub const LFO2: usize = LFO1 + 5;
    pub const VIBRATO: usize = LFO2 + 4;
    pub const LFO2_BRIGHT: usize = LFO2 + 5;
    pub const DROP: usize = LFO2 + 6;
    pub const DROP_TIME: usize = DROP + 1;
    pub const COPIES: usize = DROP + 2;
    pub const DETUNE: usize = COPIES + 1;
    pub const BLEND: usize = COPIES + 2;
    pub const WIDTH: usize = COPIES + 3;
    pub const RANDOM: usize = COPIES + 4;
    pub const BRIGHT: usize = COPIES + 5;
    pub const MODE: usize = BRIGHT + 1;
    pub const GLIDE: usize = BRIGHT + 2;
    pub const KEY_SPEED: usize = BRIGHT + 3;
    pub const DRIFT: usize = BRIGHT + 4;
    pub const TUNE: usize = BRIGHT + 5;
    pub const VOLUME: usize = BRIGHT + 6;
    pub const CHORUS: usize = VOLUME + 1;
    pub const ECHO: usize = VOLUME + 2;
    pub const ECHO_BEATS: usize = VOLUME + 3;
    pub const ECHO_BACK: usize = VOLUME + 4;
    pub const ROOM: usize = VOLUME + 5;
    pub const ROOM_SIZE: usize = VOLUME + 6;
    pub const COUNT: usize = VOLUME + 7;

    /// Operator `o`'s knob `k`.
    pub const fn op(o: usize, k: usize) -> usize {
        OP + o * PER_OP + k
    }

    /// The way operator `f` works on `t`, and how much.
    pub const fn way(t: usize, f: usize) -> usize {
        MATRIX + (t * OPS + f) * 2
    }

    pub const fn depth(t: usize, f: usize) -> usize {
        way(t, f) + 1
    }
}

macro_rules! row {
    ($t:literal: $($f:literal)*) => {
        [$(
            choice(concat!($t, " by ", $f, " way"), &WAYS, 0),
            knob(concat!($t, " by ", $f), -1.0, 1.0, 0.0, Shown::Percent),
        )*]
    };
}

macro_rules! op {
    ($o:literal, $ratio:expr, $out:expr, $sustain:expr) => {
        [
            choice(concat!("Op ", $o, " wave"), &WAVES, 0),
            knob(concat!("Op ", $o, " lean"), -1.0, 1.0, 0.0, Shown::Percent),
            knob(concat!("Op ", $o, " fold"), 0.0, 1.0, 0.0, Shown::Percent),
            choice(concat!("Op ", $o, " ratio"), &RATIO_NAMES, $ratio),
            knob(concat!("Op ", $o, " fine"), -250.0, 250.0, 0.0, Shown::Cents),
            knob(concat!("Op ", $o, " offset"), -1.0, 1.0, 0.0, Shown::Offset),
            knob(concat!("Op ", $o, " phase"), 0.0, 1.0, 0.0, Shown::Turn),
            knob(concat!("Op ", $o, " output"), 0.0, 1.0, $out, Shown::Percent),
            knob(concat!("Op ", $o, " pan"), -1.0, 1.0, 0.0, Shown::Pan),
            knob(concat!("Op ", $o, " velocity"), 0.0, 1.0, 0.7, Shown::Percent),
            knob(concat!("Op ", $o, " key level"), -1.0, 1.0, 0.0, Shown::Percent),
            knob(concat!("Op ", $o, " delay"), 0.0, 1.0, 0.0, Shown::Time),
            knob(concat!("Op ", $o, " attack"), 0.0, 1.0, 0.05, Shown::Time),
            knob(concat!("Op ", $o, " decay"), 0.0, 1.0, 0.45, Shown::Time),
            knob(concat!("Op ", $o, " sustain"), 0.0, 1.0, $sustain, Shown::Percent),
            knob(concat!("Op ", $o, " fade"), 0.0, 1.0, 0.0, Shown::Percent),
            knob(concat!("Op ", $o, " release"), 0.0, 1.0, 0.3, Shown::Time),
            knob(concat!("Op ", $o, " slope"), -1.0, 1.0, 0.7, Shown::Percent),
            knob(concat!("Op ", $o, " sweep"), -48.0, 48.0, 0.0, Shown::Semitones),
            knob(concat!("Op ", $o, " LFO 1"), -1.0, 1.0, 0.0, Shown::Percent),
        ]
    };
}

macro_rules! partials {
    ($first:literal $($n:literal)*) => {
        [
            knob(concat!("Partial ", $first), 0.0, 1.0, 1.0, Shown::Percent),
            $(knob(concat!("Partial ", $n), 0.0, 1.0, 0.0, Shown::Percent)),*
        ]
    };
}

pub const KNOBS: [Knob; at::COUNT] = {
    let mut out = [knob("", 0.0, 1.0, 0.0, Shown::Percent); at::COUNT];
    let mut n = 0;
    macro_rules! put {
        ($list:expr) => {{
            let list = $list;
            let mut i = 0;
            while i < list.len() {
                out[n] = list[i];
                (i, n) = (i + 1, n + 1);
            }
        }};
    }
    put!(row!(1: 1 2 3 4 5 6));
    put!(row!(2: 1 2 3 4 5 6));
    put!(row!(3: 1 2 3 4 5 6));
    put!(row!(4: 1 2 3 4 5 6));
    put!(row!(5: 1 2 3 4 5 6));
    put!(row!(6: 1 2 3 4 5 6));
    // 1 sounds and 2 pushes it, falling to nothing; the rest wait.
    put!(op!(1, UNISON, 0.8, 0.7));
    put!(op!(2, UNISON, 0.0, 0.3));
    put!(op!(3, UNISON, 0.0, 0.7));
    put!(op!(4, UNISON, 0.0, 0.7));
    put!(op!(5, UNISON, 0.0, 0.7));
    put!(op!(6, UNISON, 0.0, 0.7));
    put!(partials!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16));
    put!([
        choice("Filter", &TYPES, 0),
        knob("Cutoff", 16.0, 136.0, 100.0, Shown::Pitch),
        knob("Resonance", 0.0, 1.0, 0.1, Shown::Percent),
        knob("Key track", 0.0, 1.0, 0.3, Shown::Percent),
        knob("Filter envelope", -8.0, 8.0, 0.0, Shown::Octaves),
        knob("Filter attack", 0.0, 1.0, 0.0, Shown::Time),
        knob("Filter decay", 0.0, 1.0, 0.35, Shown::Time),
        knob("Filter sustain", 0.0, 1.0, 0.0, Shown::Percent),
        choice("LFO 1 shape", SWAYS, 0),
        knob("LFO 1 rate", -6.0, 5.5, 2.0, Shown::Rate),
        choice("LFO 1 beats", &BEAT_NAMES, 0),
        knob("LFO 1 rise", 0.0, 1.0, 0.0, Shown::Time),
        knob("LFO 1 to cutoff", -1.0, 1.0, 0.0, Shown::Percent),
        choice("LFO 2 shape", SWAYS, 0),
        knob("LFO 2 rate", -6.0, 5.5, 2.4, Shown::Rate),
        choice("LFO 2 beats", &BEAT_NAMES, 0),
        knob("LFO 2 rise", 0.0, 1.0, 0.35, Shown::Time),
        knob("Vibrato", 0.0, 1.0, 0.0, Shown::Percent),
        knob("LFO 2 to brightness", -1.0, 1.0, 0.0, Shown::Percent),
        knob("Pitch start", -48.0, 48.0, 0.0, Shown::Semitones),
        knob("Pitch time", 0.0, 1.0, 0.2, Shown::Time),
        knob("Copies", 1.0, COPIES as f32, 1.0, Shown::Whole),
        knob("Detune", 0.0, 100.0, 14.0, Shown::Cents),
        knob("Blend", 0.0, 1.0, 0.8, Shown::Percent),
        knob("Width", 0.0, 1.0, 1.0, Shown::Percent),
        knob("Random phase", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Brightness", 0.0, 2.0, 1.0, Shown::Percent),
        choice("Voices", &MODES, 0),
        knob("Glide", 0.0, 1.0, 0.0, Shown::Time),
        knob("Key speed", 0.0, 1.0, 0.2, Shown::Percent),
        knob("Drift", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
        knob("Volume", -60.0, 6.0, -9.0, Shown::Decibels),
        knob("Chorus", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Echo", 0.0, 1.0, 0.0, Shown::Percent),
        choice("Echo beats", ECHOES, 7),
        knob("Echo feedback", 0.0, 0.95, 0.35, Shown::Percent),
        knob("Room", 0.0, 1.0, 0.0, Shown::Percent),
        knob("Room size", 0.0, 1.0, 0.5, Shown::Percent),
    ]);
    assert!(n == at::COUNT, "every knob has its place");
    out[at::depth(0, 1)].desc.default = 0.4;
    out
};

pub const FM_PARAMS: [Desc; at::COUNT] = descs(&KNOBS);

/// The knobs' sections; the matrix is first and the operators follow it.
pub const GROUPS: [Group; 14] = groups([
    ("Matrix", OPS * OPS * 2),
    ("Operator 1", at::PER_OP),
    ("Operator 2", at::PER_OP),
    ("Operator 3", at::PER_OP),
    ("Operator 4", at::PER_OP),
    ("Operator 5", at::PER_OP),
    ("Operator 6", at::PER_OP),
    ("Drawn wave", PARTIALS),
    ("Filter", 8),
    ("LFOs", 11),
    ("Pitch", 2),
    ("Unison", 5),
    ("Voice", 7),
    ("Effects", 6),
]);

/// One operator's knobs, worked out.
#[derive(Clone, Copy, Debug, Default)]
pub struct Op {
    pub wave: usize,
    pub lean: f32,
    pub fold: f32,
    /// Times the note's pitch, and Hz on top.
    pub ratio: f32,
    pub offset: f32,
    pub start: f32,
    pub out: f32,
    pub pan: f32,
    pub velocity: f32,
    /// Decibels a semitone from middle C.
    pub key: f32,
    pub env: Slopes,
    /// What is left after a frame of the fade that follows the decay, as a power of e.
    pub fade: f32,
    /// Semitones its envelope moves its pitch by.
    pub sweep: f32,
    pub sway: f32,
}

/// What one operator does to another.
#[derive(Clone, Copy, Debug, Default)]
pub struct Link {
    pub from: usize,
    pub way: u8,
    /// Turns pushed into the phase, times the pitch its speed is moved by, or the share rung.
    pub depth: f32,
    /// It takes in the last frame, its source going after it.
    pub late: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Lfo {
    pub shape: usize,
    /// Octaves above one a second.
    pub rate: f32,
    /// Beats a cycle, 0 for by its rate.
    pub beats: f32,
    pub rise: f32,
    pub used: bool,
}

/// How the copies of a note stand beside each other.
#[derive(Clone, Copy, Debug)]
pub struct Stack {
    pub count: usize,
    /// Each copy's pitch over the note's.
    pub pitch: [f32; COPIES],
    pub gain: [[f32; 2]; COPIES],
}

impl Stack {
    /// `count` copies over `detune` cents each way, the outer ones at `blend` of the middle's level, opened by
    /// `width`.
    fn new(count: usize, detune: f32, blend: f32, width: f32) -> Self {
        let mut s = Self { count, pitch: [1.0; COPIES], gain: [[1.0; 2]; COPIES] };
        if count < 2 {
            return s;
        }
        let mut power = 0.0;
        for i in 0..count {
            let x = 2.0 * i as f32 / (count - 1) as f32 - 1.0;
            // Uneven steps, so no two pairs beat at the same speed.
            let place = x * (0.8 + 0.2 * x.abs());
            s.pitch[i] = (detune * place / 1200.0).exp2();
            let level = 1.0 + (blend - 1.0) * x.abs();
            let side = width * if i % 2 == 0 { x } else { -x };
            s.gain[i] = [level * (1.0 - side).min(1.0), level * (1.0 + side).min(1.0)];
            power += (s.gain[i][0].powi(2) + s.gain[i][1].powi(2)) * 0.5;
        }
        let even = power.max(1e-6).sqrt().recip();
        s.gain.iter_mut().flatten().for_each(|g| *g *= even);
        s
    }
}

/// Every knob worked out for the voices.
#[derive(Clone, Debug)]
pub struct Patch {
    pub op: [Op; OPS],
    /// What works on each operator.
    links: [[Link; OPS]; OPS],
    linked: [usize; OPS],
    /// The operators that sound or work on one that does, each after those that work on it.
    order: [usize; OPS],
    running: usize,
    /// Where each run of operators in `order` ends: one by itself, or several that work on each other in a ring and
    /// so go a frame at a time.
    ends: [usize; OPS],
    runs: usize,
    pub partials: [f32; PARTIALS],
    pub filter: u8,
    pub cutoff: f32,
    pub res: f32,
    pub track: f32,
    /// Semitones the filter's envelope opens it by.
    pub open: f32,
    pub open_env: Slopes,
    pub lfo: [Lfo; 2],
    pub lfo_cutoff: f32,
    /// Semitones.
    pub vibrato: f32,
    pub lfo_bright: f32,
    /// Semitones a note starts off by, and frames to a third of it.
    pub drop: f32,
    pub drop_time: f32,
    pub stack: Stack,
    pub random: f32,
    pub bright: f32,
    pub mode: u8,
    pub glide: f32,
    pub key_speed: f32,
    pub drift: f32,
    pub tune: f32,
    pub volume: f32,
    /// The left and right may differ before the filter.
    pub wide: bool,
}

/// How far a matrix knob at `v` reaches, by its way and whether an operator works on itself.
fn reach(way: u8, v: f32, own: bool) -> f32 {
    let fine = v * v.abs();
    match (way, own) {
        (RING, _) => v,
        (FREQUENCY, false) => fine * 8.0,
        // Past one it would stand still.
        (FREQUENCY, true) => fine * 0.95,
        (_, false) => fine * 12.0 / std::f32::consts::TAU,
        (_, true) => fine * 0.6,
    }
}

/// The matrix knob by which an operator pushes another's phase, or its own, by `turns`; all the way up where that is
/// further than it goes.
pub fn pushing(turns: f32, own: bool) -> f32 {
    (turns / reach(PHASE, 1.0, own)).clamp(0.0, 1.0).sqrt()
}

/// The ratio knob and the cents on top that play `times` the note's pitch.
pub fn ratio(times: f32) -> (usize, f32) {
    let cents = |r: f32| 1200.0 * (times / r).log2();
    let near = (1..RATIOS.len()).min_by(|&a, &b| cents(RATIOS[a].1).abs().total_cmp(&cents(RATIOS[b].1).abs()));
    near.map_or((UNISON, 0.0), |n| (n, cents(RATIOS[n].1).clamp(-250.0, 250.0)))
}

impl Patch {
    /// Worked out for `rate` frames a second, which the voices run at.
    pub fn new(p: &[f32; at::COUNT], rate: f32) -> Self {
        let mut s = Self {
            op: [Op::default(); OPS],
            links: [[Link::default(); OPS]; OPS],
            linked: [0; OPS],
            order: [0; OPS],
            running: 0,
            ends: [0; OPS],
            runs: 0,
            partials: [0.0; PARTIALS],
            filter: 0,
            cutoff: 0.0,
            res: 0.0,
            track: 0.0,
            open: 0.0,
            open_env: Slopes::default(),
            lfo: [Lfo::default(); 2],
            lfo_cutoff: 0.0,
            vibrato: 0.0,
            lfo_bright: 0.0,
            drop: 0.0,
            drop_time: 0.0,
            stack: Stack::new(1, 0.0, 1.0, 0.0),
            random: 0.0,
            bright: 1.0,
            mode: 0,
            glide: 0.0,
            key_speed: 0.0,
            drift: 0.0,
            tune: 0.0,
            volume: 0.0,
            wide: false,
        };
        s.read(p, rate);
        s
    }

    /// Works the knobs out again; allocates nothing.
    pub fn read(&mut self, p: &[f32; at::COUNT], rate: f32) {
        let frames = |t: f32| seconds(t) * rate;
        for (o, op) in self.op.iter_mut().enumerate() {
            let k = &p[at::op(o, 0)..][..at::PER_OP];
            *op = Op {
                wave: k[at::WAVE].round() as usize,
                lean: k[at::LEAN],
                fold: k[at::FOLD],
                ratio: RATIOS[(k[at::RATIO].round() as usize).min(RATIOS.len() - 1)].1 * (k[at::FINE] / 1200.0).exp2(),
                offset: offset(k[at::OFFSET]),
                start: k[at::START],
                // Squared, so the knob's middle is as loud as it feels.
                out: k[at::OUT] * k[at::OUT],
                pan: k[at::PAN],
                velocity: k[at::VELOCITY],
                key: k[at::KEY],
                env: Slopes {
                    delay: frames(k[at::DELAY]),
                    attack: frames(k[at::ATTACK]),
                    hold: 0.0,
                    decay: frames(k[at::DECAY]),
                    sustain: k[at::SUSTAIN],
                    release: frames(k[at::RELEASE]),
                    attack_bend: 0.0,
                    decay_bend: k[at::BEND],
                },
                // From twenty seconds down to a tenth of one.
                fade: if k[at::FADE] > 0.0 { 1.0 / (20.0 * 0.005f32.powf(k[at::FADE]) * rate) } else { 0.0 },
                sweep: k[at::SWEEP],
                sway: k[at::SWAY],
            };
        }
        self.partials.copy_from_slice(&p[at::PARTIAL..at::PARTIAL + PARTIALS]);
        self.sort(p);
        self.filter = p[at::FILTER].round() as u8;
        (self.cutoff, self.res, self.track) = (p[at::CUTOFF], p[at::RESONANCE], p[at::TRACK]);
        self.open = p[at::OPEN] * 12.0;
        self.open_env = Slopes {
            attack: frames(p[at::OPEN_ATTACK]),
            decay: frames(p[at::OPEN_DECAY]),
            sustain: p[at::OPEN_SUSTAIN],
            // It closes no later than the sound is gone.
            release: frames(p[at::OPEN_DECAY]),
            decay_bend: 0.7,
            ..Slopes::default()
        };
        self.lfo_cutoff = p[at::LFO1_CUTOFF] * 48.0;
        // Finely near none: a singer's vibrato is a third of a semitone.
        self.vibrato = p[at::VIBRATO] * p[at::VIBRATO] * 12.0;
        self.lfo_bright = p[at::LFO2_BRIGHT];
        let swayed = self.lfo_cutoff != 0.0 && self.filter != 0 || self.order().iter().any(|&o| self.op[o].sway != 0.0);
        let used = [swayed, self.vibrato != 0.0 || self.lfo_bright != 0.0];
        for ((l, first), used) in self.lfo.iter_mut().zip([at::LFO1, at::LFO2]).zip(used) {
            *l = Lfo {
                shape: p[first].round() as usize,
                rate: p[first + 1],
                beats: beats(p[first + 2]),
                rise: frames(p[first + 3]),
                used,
            };
        }
        (self.drop, self.drop_time) = (p[at::DROP], frames(p[at::DROP_TIME]) / 3.0);
        self.stack = Stack::new(p[at::COPIES].round() as usize, p[at::DETUNE], p[at::BLEND], p[at::WIDTH]);
        self.random = p[at::RANDOM];
        self.bright = p[at::BRIGHT];
        self.mode = p[at::MODE].round() as u8;
        self.glide = frames(p[at::GLIDE]);
        self.key_speed = p[at::KEY_SPEED];
        self.drift = p[at::DRIFT];
        self.tune = p[at::TUNE];
        self.volume = if p[at::VOLUME] <= -60.0 { 0.0 } else { db_to_gain(p[at::VOLUME]) };
        self.wide = self.stack.count > 1 && p[at::WIDTH] > 0.0
            || self.order().iter().any(|&o| self.op[o].out > 0.0 && self.op[o].pan != 0.0);
    }

    /// Finds which operators run, in what order, and what works on each.
    fn sort(&mut self, p: &[f32; at::COUNT]) {
        let works = |t: usize, f: usize| p[at::depth(t, f)] != 0.0;
        let mut needed: [bool; OPS] = std::array::from_fn(|o| self.op[o].out > 0.0);
        for _ in 0..OPS {
            for t in 0..OPS {
                for f in 0..OPS {
                    needed[f] |= needed[t] && works(t, f);
                }
            }
        }
        // What works on what by way of any others.
        let mut far = [[false; OPS]; OPS];
        for (t, far) in far.iter_mut().enumerate() {
            far.iter_mut().enumerate().for_each(|(f, x)| *x = works(t, f));
        }
        for by in 0..OPS {
            for t in 0..OPS {
                for f in 0..OPS {
                    far[t][f] |= far[t][by] && far[by][f];
                }
            }
        }
        let ringed = |a: usize, b: usize| a == b || far[a][b] && far[b][a];
        let mut place = [usize::MAX; OPS];
        (self.running, self.runs) = (0, 0);
        // One whose sources have all run, but for those in a ring with it: there is always one.
        while let Some(next) = (0..OPS).find(|&o| {
            let ready = |f: usize| place[f] != usize::MAX || !far[o][f] || ringed(o, f);
            needed[o] && place[o] == usize::MAX && (0..OPS).all(ready)
        }) {
            for o in (0..OPS).filter(|&o| ringed(next, o)) {
                place[o] = self.running;
                self.order[self.running] = o;
                self.running += 1;
            }
            self.ends[self.runs] = self.running;
            self.runs += 1;
        }
        for t in 0..OPS {
            self.linked[t] = 0;
            for f in (0..OPS).filter(|&f| needed[t] && works(t, f)) {
                let way = p[at::way(t, f)].round() as u8;
                let depth = reach(way, p[at::depth(t, f)], t == f);
                self.links[t][self.linked[t]] = Link { from: f, way, depth, late: place[f] > place[t] };
                self.linked[t] += 1;
            }
        }
    }

    /// The operators that run, in order.
    pub fn order(&self) -> &[usize] {
        &self.order[..self.running]
    }

    /// The operators that run, in order, together with those they are in a ring with.
    pub fn runs(&self) -> impl Iterator<Item = &[usize]> {
        (0..self.runs).map(|r| &self.order[if r == 0 { 0 } else { self.ends[r - 1] }..self.ends[r]])
    }

    /// What works on operator `t`.
    pub fn links(&self, t: usize) -> &[Link] {
        &self.links[t][..self.linked[t]]
    }

    /// An operator that runs plays the drawn wave.
    pub fn draws(&self) -> bool {
        self.order().iter().any(|&o| self.op[o].wave == DRAWN)
    }

    /// The highest harmonic operator `o`'s own wave is worth making room for.
    pub fn harmonics(&self, o: usize) -> f32 {
        let op = &self.op[o];
        let wave = match op.wave {
            0 => 1.0,
            NOISE => 0.0,
            _ => 6.0,
        };
        wave * (1.0 + 2.0 * op.fold + 2.0 * op.lean.abs())
    }
}

/// The Hz of a cutoff or a pitch in keys.
pub fn hz(key: f32) -> f32 {
    key_to_hz(key.clamp(-60.0, 150.0))
}

/// The beats a choice of [`BEAT_NAMES`] stands for, 0 for none.
pub fn beats(v: f32) -> f32 {
    BEATS[(v.round() as usize).min(BEATS.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_knob_has_a_name_and_a_place_of_its_own() {
        let mut names = KNOBS.map(|k| k.desc.name).to_vec();
        assert!(names.iter().all(|n| !n.is_empty()));
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), KNOBS.len());
        let last = GROUPS[GROUPS.len() - 1];
        assert_eq!(last.first + last.count, at::COUNT);
        for (i, name) in [
            (at::way(2, 4), "3 by 5 way"),
            (at::depth(5, 5), "6 by 6"),
            (at::op(3, at::RELEASE), "Op 4 release"),
            (at::op(5, at::SWAY), "Op 6 LFO 1"),
            (at::PARTIAL + 15, "Partial 16"),
            (at::OPEN_SUSTAIN, "Filter sustain"),
            (at::LFO1_CUTOFF, "LFO 1 to cutoff"),
            (at::LFO2, "LFO 2 shape"),
            (at::VIBRATO, "Vibrato"),
            (at::DROP_TIME, "Pitch time"),
            (at::RANDOM, "Random phase"),
            (at::BRIGHT, "Brightness"),
            (at::MODE, "Voices"),
            (at::VOLUME, "Volume"),
            (at::ROOM_SIZE, "Room size"),
        ] {
            assert_eq!(KNOBS[i].desc.name, name);
        }
        for (group, first) in [("Drawn wave", at::PARTIAL), ("Filter", at::FILTER), ("LFOs", at::LFO1)]
            .into_iter()
            .chain([("Pitch", at::DROP), ("Unison", at::COPIES), ("Voice", at::BRIGHT), ("Effects", at::CHORUS)])
        {
            assert!(GROUPS.iter().any(|g| (g.name, g.first) == (group, first)), "{group}");
        }
        assert_eq!(RATIOS[UNISON].1, 1.0);
        assert!(RATIOS.windows(2).all(|w| w[0].1 < w[1].1));
        // A knob's place packs into a byte, with room for the channel's own eight before it.
        const { assert!(at::COUNT + 8 <= 256) };
    }

    #[test]
    fn any_pitch_an_old_keyboard_had_is_a_ratio_and_cents() {
        for coarse in 0..32 {
            for fine in 0..100 {
                let times = if coarse == 0 { 0.5 } else { coarse as f32 } * (1.0 + fine as f32 / 100.0);
                let (n, cents) = ratio(times);
                // Higher than this hardly any key has room for.
                assert!(times > 36.0 || (RATIOS[n].1 * (cents / 1200.0).exp2() / times - 1.0).abs() < 1e-4, "{times}");
            }
        }
        assert!((reach(PHASE, pushing(0.5, false), false) - 0.5).abs() < 1e-5 && pushing(9.0, true) == 1.0);
    }

    #[test]
    fn operators_run_after_those_that_work_on_them() {
        let mut p = FM_PARAMS.map(|d| d.default);
        let s = Patch::new(&p, 96_000.0);
        assert!(s.runs().eq([&[1][..], &[0]]), "2 pushes 1, the rest are not needed");
        (p[at::depth(1, 5)], p[at::depth(5, 5)], p[at::depth(3, 0)]) = (0.5, 0.2, 1.0);
        let s = Patch::new(&p, 96_000.0);
        assert!(s.runs().eq([&[5][..], &[1], &[0]]), "4 only listens");
        assert!(s.links(5).iter().all(|l| l.from == 5 && !l.late));
        // 6 takes in 2, and 3 pushes them both: those two alone go round.
        (p[at::depth(5, 1)], p[at::depth(5, 2)]) = (0.1, 0.1);
        let s = Patch::new(&p, 96_000.0);
        assert!(s.runs().eq([&[2][..], &[1, 5], &[0]]));
        let late: Vec<_> =
            (0..OPS).flat_map(|t| s.links(t).iter().filter(|l| l.late).map(move |l| (t, l.from))).collect();
        assert_eq!(late, [(1, 5)], "one of the ring waits for the last frame");
    }
}
