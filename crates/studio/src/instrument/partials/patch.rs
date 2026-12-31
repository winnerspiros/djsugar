//! The additive synth's knobs, and what they come to once worked out for the voices.

use crate::dsp::fast_log2;
use crate::instrument::deep::modulate::Slopes;
use crate::instrument::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use crate::param::Desc;

/// The most partials of a note; one that would pass what the ear hears is left out.
pub const PARTIALS: usize = 256;
pub const COPIES: usize = 3;
/// The partials a shape's loudness is measured by.
const HEARD: usize = 64;

/// The shapes a note's partials are drawn from; the last is the partials of a sample.
pub const SHAPES: [&str; 13] = [
    "Saw",
    "Square",
    "Triangle",
    "Sine",
    "Pulse",
    "Thin pulse",
    "Reed",
    "Bowed",
    "Octaves",
    "Fifths",
    "Glass",
    "Buzz",
    "Own sample",
];
pub const OWN: usize = SHAPES.len() - 1;
const BUZZ: usize = OWN - 1;

/// How loud partial `h` (from 1) of shape `n` is.
fn drawn(n: usize, h: usize) -> f32 {
    let x = h as f32;
    let odd = !h.is_multiple_of(2);
    let pulse = |wide: f32| (std::f32::consts::PI * x * wide).sin().abs() / x;
    match n {
        0 => 1.0 / x,
        1 => f32::from(odd) / x,
        2 => f32::from(odd) / (x * x),
        3 => f32::from(h == 1),
        4 => pulse(0.25),
        5 => pulse(0.07),
        6 => (if odd { 1.0 } else { 0.18 + 0.02 * x.min(20.0) }) / (1.0 + (x / 7.0).powi(2)),
        // A body's resonances, uneven as wood is.
        7 => (0.55 + 0.45 * (x * 2.4).sin() * (x * 0.37 + 1.0).cos()).abs() / x.powf(0.85),
        8 => f32::from(h.is_power_of_two()) / x.sqrt(),
        9 => f32::from(h.is_power_of_two() || (h.is_multiple_of(3) && (h / 3).is_power_of_two())) / x.powf(0.6),
        10 => f32::from([1, 4, 7, 11, 16, 22, 29, 37, 46, 56].contains(&h)) / x.powf(0.45),
        11 => 1.0 / (1.0 + x * 0.02),
        _ => 0.0,
    }
}

const MODES: [&str; 3] = ["Poly", "Mono", "Legato"];
const LOOPS: [&str; 3] = ["Once", "Round", "There and back"];
const SYNC: [&str; 9] = ["Free", "1/32", "1/16", "1/8", "1/4", "1/2", "1 bar", "2 bars", "4 bars"];
const SYNC_BEATS: [f32; SYNC.len()] = [0.0, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];

pub mod at {
    pub const SHAPE_A: usize = 0;
    pub const SHAPE_B: usize = 1;
    pub const BLEND: usize = 2;
    pub const BRIGHT: usize = 3;
    pub const EVEN: usize = 4;
    pub const STRETCH: usize = 5;
    pub const SCATTER: usize = 6;
    pub const SHIMMER: usize = 7;
    pub const SHIMMER_RATE: usize = 8;
    pub const PLUCK: usize = 9;
    pub const BLUR: usize = 10;

    pub const COMB: usize = 11;
    pub const TEETH: usize = 12;
    pub const TURN: usize = 13;

    pub const CUTOFF: usize = 14;
    pub const SLOPE: usize = 15;
    pub const RESONANCE: usize = 16;
    pub const LOW_CUT: usize = 17;
    pub const TRACK: usize = 18;
    pub const SWEEP: usize = 19;
    pub const F_ATTACK: usize = 20;
    pub const F_DECAY: usize = 21;
    pub const F_SUSTAIN: usize = 22;
    pub const F_RELEASE: usize = 23;

    pub const ATTACK: usize = 24;
    pub const DECAY: usize = 25;
    pub const SUSTAIN: usize = 26;
    pub const RELEASE: usize = 27;

    pub const LFO_RATE: usize = 28;
    pub const LFO_SYNC: usize = 29;
    pub const LFO_RISE: usize = 30;
    pub const VIBRATO: usize = 31;
    pub const LFO_CUTOFF: usize = 32;
    pub const LFO_BLEND: usize = 33;

    pub const SPEED: usize = 34;
    pub const START: usize = 35;
    pub const LOOP: usize = 36;
    pub const SIZE: usize = 37;
    pub const KEEP: usize = 38;
    pub const OWN_TUNE: usize = 39;

    pub const COPIES: usize = 40;
    pub const DETUNE: usize = 41;
    pub const WIDTH: usize = 42;
    pub const MODE: usize = 43;
    pub const GLIDE: usize = 44;
    pub const TUNE: usize = 45;
    pub const TOUCH: usize = 46;
    pub const CHORUS: usize = 47;
    pub const VOLUME: usize = 48;
    pub const COUNT: usize = 49;
}

pub const KNOBS: [Knob; at::COUNT] = [
    choice("Shape", &SHAPES, 0),
    choice("Second shape", &SHAPES, 1),
    knob("Blend", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Brightness", -1.0, 1.0, 0.0, Shown::Percent),
    knob("Even partials", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Stretch", -1.0, 1.0, 0.0, Shown::Percent),
    knob("Scatter", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Shimmer", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Shimmer rate", -4.0, 4.0, 0.0, Shown::Rate),
    knob("Pluck", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Blur", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Comb", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Teeth", 0.0, 1.0, 0.4, Shown::Percent),
    knob("Comb turning", -5.0, 3.0, -2.0, Shown::Rate),
    knob("Cutoff", 0.0, 140.0, 140.0, Shown::Pitch),
    knob("Slope", 0.0, 1.0, 0.4, Shown::Percent),
    knob("Resonance", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Low cut", 0.0, 120.0, 0.0, Shown::Pitch),
    knob("Follow keys", 0.0, 1.0, 0.3, Shown::Percent),
    knob("Sweep", -8.0, 8.0, 0.0, Shown::Octaves),
    knob("Sweep attack", 0.0, 1.0, 0.0, Shown::Time),
    knob("Sweep decay", 0.0, 1.0, 0.4, Shown::Time),
    knob("Sweep sustain", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Sweep release", 0.0, 1.0, 0.35, Shown::Time),
    knob("Attack", 0.0, 1.0, 0.08, Shown::Time),
    knob("Decay", 0.0, 1.0, 0.4, Shown::Time),
    knob("Sustain", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Release", 0.0, 1.0, 0.3, Shown::Time),
    knob("LFO rate", -5.0, 5.0, 2.3, Shown::Rate),
    choice("LFO beats", &SYNC, 0),
    knob("LFO rise", 0.0, 1.0, 0.0, Shown::Time),
    knob("Vibrato", 0.0, 1.0, 0.0, Shown::Percent),
    knob("LFO to cutoff", 0.0, 1.0, 0.0, Shown::Percent),
    knob("LFO to blend", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Speed", -2.0, 2.0, 1.0, Shown::Times),
    knob("Start", 0.0, 1.0, 0.0, Shown::Percent),
    choice("At its end", &LOOPS, 0),
    knob("Size", -24.0, 24.0, 0.0, Shown::Semitones),
    knob("Keep its size", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Its own tuning", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Copies", 1.0, COPIES as f32, 1.0, Shown::Whole),
    knob("Detune", 0.0, 50.0, 12.0, Shown::Cents),
    knob("Width", 0.0, 1.0, 0.3, Shown::Percent),
    choice("Mode", &MODES, 0),
    knob("Glide", 0.0, 1.0, 0.0, Shown::Time),
    knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
    knob("Velocity", 0.0, 1.0, 0.6, Shown::Percent),
    knob("Chorus", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Volume", -60.0, 6.0, -10.0, Shown::Decibels),
];
pub const PARAMS: [Desc; at::COUNT] = descs(&KNOBS);
pub const GROUPS: [Group; 7] = groups([
    ("Partials", 11),
    ("Comb", 3),
    ("Filter", 10),
    ("Volume envelope", 4),
    ("LFO", 6),
    ("Own sample", 6),
    ("Voice", 9),
]);

/// Decibels an octave for one of log 2.
const OCTAVE: f32 = 6.0206;

/// Every knob worked out for the voices.
#[derive(Clone, Debug)]
pub struct Patch {
    /// The shapes, their even partials and brightness taken in; and whether each is the sample's instead.
    pub shape: [[f32; PARTIALS]; 2],
    pub own: [bool; 2],
    /// All partials as loud would peak together: they start each turned a little further, as in a chirp.
    pub chirp: bool,
    /// What the even partials and the brightness make of each partial, for the sample's.
    pub gain: [f32; PARTIALS],
    pub blend: f32,
    /// Each partial's pitch as times the note's.
    pub times: [f32; PARTIALS],
    pub shimmer: f32,
    pub shimmer_rate: f32,
    /// Log 2 a frame that each partial falls by for every one it is above the first.
    pub pluck: f32,
    /// What is left after a frame of how far a level is from where it goes.
    pub blur: f32,
    pub comb: f32,
    pub teeth: f32,
    pub turn: f32,
    pub cutoff: f32,
    /// Log 2 an octave past the cutoff.
    pub slope: f32,
    pub resonance: f32,
    pub low_cut: f32,
    pub track: f32,
    pub sweep: f32,
    pub env: [Slopes; 2],
    pub lfo_rate: f32,
    pub lfo_beats: f32,
    pub rise: f32,
    pub vibrato: f32,
    pub lfo_cutoff: f32,
    pub lfo_blend: f32,
    /// Frames of the image a frame of sound.
    pub speed: f32,
    pub start: f32,
    pub round: u8,
    pub size: f32,
    pub keep: f32,
    pub own_tune: f32,
    pub copies: usize,
    /// Each copy's pitch, and its gain on each side.
    pub copy: [(f32, [f32; 2]); COPIES],
    pub width: f32,
    pub tune: f32,
    pub touch: f32,
}

impl Patch {
    pub fn new(p: &[f32], rate: f32) -> Self {
        let mut s = Self {
            shape: [[0.0; PARTIALS]; 2],
            own: [false; 2],
            chirp: false,
            gain: [1.0; PARTIALS],
            blend: 0.0,
            times: std::array::from_fn(|h| (h + 1) as f32),
            shimmer: 0.0,
            shimmer_rate: 0.0,
            pluck: 0.0,
            blur: 0.0,
            comb: 0.0,
            teeth: 0.0,
            turn: 0.0,
            cutoff: 0.0,
            slope: 0.0,
            resonance: 0.0,
            low_cut: 0.0,
            track: 0.0,
            sweep: 0.0,
            env: [Slopes::default(); 2],
            lfo_rate: 0.0,
            lfo_beats: 0.0,
            rise: 0.0,
            vibrato: 0.0,
            lfo_cutoff: 0.0,
            lfo_blend: 0.0,
            speed: 0.0,
            start: 0.0,
            round: 0,
            size: 0.0,
            keep: 0.0,
            own_tune: 0.0,
            copies: 1,
            copy: [(1.0, [1.0; 2]); COPIES],
            width: 0.0,
            tune: 0.0,
            touch: 0.0,
        };
        s.read(p, rate);
        s
    }

    /// Works the knobs out again; allocates nothing.
    pub fn read(&mut self, p: &[f32], rate: f32) {
        let frames = |t: f32| seconds(t) * rate;
        let place = |v: f32| v.round() as usize;
        // Twelve decibels an octave down, and six up as far as the thirty-second: a saw is a buzz then.
        let tilt = p[at::BRIGHT] * if p[at::BRIGHT] < 0.0 { 12.0 } else { 6.0 } / OCTAVE;
        for (h, g) in self.gain.iter_mut().enumerate() {
            let even = if h % 2 == 1 { p[at::EVEN] } else { 1.0 };
            *g = even * (tilt * fast_log2((h + 1) as f32)).min(5.0).exp2();
        }
        for (n, k) in [at::SHAPE_A, at::SHAPE_B].into_iter().enumerate() {
            let shape = place(p[k]).min(OWN);
            self.own[n] = shape == OWN;
            for (h, (v, g)) in self.shape[n].iter_mut().zip(&self.gain).enumerate() {
                *v = drawn(shape, h + 1) * g;
            }
            // As loud as one another however they are bent, by the partials most notes have.
            let power = self.shape[n][..HEARD].iter().map(|v| v * v).sum::<f32>();
            let even = if power > 0.0 { (0.5 / power).sqrt() } else { 0.0 };
            self.shape[n].iter_mut().for_each(|v| *v *= even);
        }
        self.chirp = [at::SHAPE_A, at::SHAPE_B].iter().any(|k| place(p[*k]) >= BUZZ);
        self.blend = p[at::BLEND];
        let (stretch, scatter) = (p[at::STRETCH] * p[at::STRETCH].abs() * 0.12, p[at::SCATTER].powi(2) * 1.5);
        for (h, t) in self.times.iter_mut().enumerate() {
            // The first stays put, so the note keeps its pitch.
            let own = crate::instrument::deep::modulate::dice(h as u32 + 11) * 2.0 - 1.0;
            let own = if h == 0 { 0.0 } else { own * scatter / 12.0 };
            *t = ((h + 1) as f32).powf(1.0 + stretch) * own.exp2();
        }
        self.shimmer = p[at::SHIMMER];
        self.shimmer_rate = p[at::SHIMMER_RATE].exp2();
        self.pluck = p[at::PLUCK].powi(2) * 4.0 / rate;
        let lag = super::image::lag(p[at::BLUR]) * rate;
        self.blur = if lag < 1.0 { 0.0 } else { (-1.0 / lag).exp() };
        self.comb = p[at::COMB];
        self.teeth = 0.5 + p[at::TEETH] * p[at::TEETH] * 12.0;
        self.turn = p[at::TURN].exp2();
        self.cutoff = p[at::CUTOFF];
        self.slope = (6.0 + 90.0 * p[at::SLOPE] * p[at::SLOPE]) / OCTAVE;
        self.resonance = p[at::RESONANCE] * 24.0 / OCTAVE;
        self.low_cut = p[at::LOW_CUT];
        self.track = p[at::TRACK];
        self.sweep = p[at::SWEEP] * 12.0;
        for (e, k) in self.env.iter_mut().zip([at::ATTACK, at::F_ATTACK]) {
            *e = Slopes {
                delay: 0.0,
                attack: frames(p[k]),
                hold: 0.0,
                decay: frames(p[k + 1]),
                sustain: p[k + 2],
                release: frames(p[k + 3]) + 0.004 * rate,
                attack_bend: 0.0,
                decay_bend: 0.5,
            };
        }
        self.lfo_rate = p[at::LFO_RATE].exp2();
        self.lfo_beats = SYNC_BEATS[place(p[at::LFO_SYNC]).min(SYNC_BEATS.len() - 1)];
        self.rise = frames(p[at::LFO_RISE]);
        self.vibrato = p[at::VIBRATO].powi(3) * 12.0;
        self.lfo_cutoff = p[at::LFO_CUTOFF] * 36.0;
        self.lfo_blend = p[at::LFO_BLEND];
        self.speed = p[at::SPEED] * super::image::Image::per_second() / rate;
        self.start = p[at::START];
        self.round = place(p[at::LOOP]) as u8;
        self.size = p[at::SIZE];
        self.keep = p[at::KEEP];
        self.own_tune = p[at::OWN_TUNE];
        self.copies = place(p[at::COPIES]).clamp(1, COPIES);
        let even = 1.0 / (self.copies as f32).sqrt();
        for (c, copy) in self.copy.iter_mut().enumerate() {
            let x = if self.copies == 1 { 0.0 } else { 2.0 * c as f32 / (self.copies - 1) as f32 - 1.0 };
            let lean = x * p[at::WIDTH];
            *copy = ((x * p[at::DETUNE] / 1200.0).exp2(), [(1.0 - lean).min(1.0) * even, (1.0 + lean).min(1.0) * even]);
        }
        self.width = p[at::WIDTH];
        self.tune = p[at::TUNE];
        self.touch = p[at::TOUCH];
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
        assert_eq!(KNOBS[at::SWEEP].desc.name, "Sweep");
        assert_eq!(KNOBS[at::VOLUME].desc.name, "Volume");
        assert_eq!(KNOBS[at::SPEED].desc.name, "Speed");
    }

    #[test]
    fn shapes_are_as_loud_as_one_another_however_they_are_bent() {
        let mut p = PARAMS.map(|d| d.default);
        for (shape, name) in SHAPES.iter().enumerate().take(OWN) {
            p[at::SHAPE_A] = shape as f32;
            for bright in [-1.0, 0.0, 1.0] {
                p[at::BRIGHT] = bright;
                let s = Patch::new(&p, 48_000.0);
                let power = |n: usize| s.shape[0][..n].iter().map(|v| v * v).sum::<f32>();
                assert!((power(HEARD) - 0.5).abs() < 0.01, "{name} at {bright}: {}", power(HEARD));
                // Four times the partials with none falling are four times the power.
                assert!(power(PARTIALS) < 3.2, "{name} at {bright}: {}", power(PARTIALS));
            }
        }
    }
}
