//! Struck and plucked things, worked out from how they move: strings as a wave running up and down a length, bars,
//! bells and glasses as a handful of tones ringing down, each at its own rate. Over them how they are played: muted,
//! touched for a harmonic, strummed, held by a bow of magnets, heard by a pickup and through an amplifier.

use std::f32::consts::{PI, TAU};

use super::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use super::{Instrument, VOICES, pick_voice};
use crate::dsp::{Bite, Noise, Svf, coef, db_to_gain, fast_tanh, key_to_hz};
use crate::param::Desc;

const MODELS: [&str; 12] = [
    "Nylon string",
    "Steel string",
    "Harp",
    "Bass string",
    "Koto",
    "Marimba",
    "Vibraphone",
    "Glockenspiel",
    "Thumb piano",
    "Bell",
    "Glass",
    "Gong",
];
/// The first model that is not a string.
const FIRST_BAR: usize = 5;

const MODEL: usize = 0;
pub const DECAY: usize = 1;
const BRIGHT: usize = 2;
pub const HARD: usize = 3;
pub const PLACE: usize = 4;
const BODY: usize = 5;
const TWIN: usize = 6;
const STIFF: usize = 7;
const DAMP: usize = 8;
const TREMOLO: usize = 9;
const TREMOLO_RATE: usize = 10;
const WIDTH: usize = 11;
const TUNE: usize = 12;
const VELOCITY: usize = 13;
const VOLUME: usize = 14;
const MUTE: usize = 15;
const TOUCH: usize = 16;
pub const PICKUP: usize = 17;
pub const PICKUP_PLACE: usize = 18;
const PICK: usize = 19;
const BUZZ: usize = 20;
const SUSTAIN: usize = 21;
const DRIVE: usize = 22;
const STRUM: usize = 23;

/// Where a finger rests on it: the tone that rings is as many times the note's.
const TOUCHES: [&str; 5] = ["Open", "Half", "Third", "Quarter", "Fifth"];

pub const KNOBS: [Knob; 24] = [
    choice("Model", &MODELS, 0),
    knob("Decay", 0.0, 1.0, 0.6, Shown::Percent),
    knob("Brightness", 0.0, 1.0, 0.6, Shown::Percent),
    knob("Hardness", 0.0, 1.0, 0.5, Shown::Percent),
    knob("Where it is hit", 0.02, 0.5, 0.18, Shown::Percent),
    knob("Body", 0.0, 1.0, 0.4, Shown::Percent),
    knob("Twin detune", 0.0, 30.0, 0.0, Shown::Cents),
    knob("Stiffness", 0.0, 1.0, 0.1, Shown::Percent),
    knob("Damping", 0.0, 1.0, 0.3, Shown::Time),
    knob("Tremolo", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Tremolo rate", -2.0, 4.0, 2.3, Shown::Rate),
    knob("Width", 0.0, 1.0, 0.5, Shown::Percent),
    knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
    knob("Velocity", 0.0, 1.0, 0.8, Shown::Percent),
    knob("Volume", -60.0, 6.0, -6.0, Shown::Decibels),
    knob("Palm mute", 0.0, 1.0, 0.0, Shown::Percent),
    choice("Harmonic", &TOUCHES, 0),
    knob("Pickup", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Pickup place", 0.02, 0.5, 0.12, Shown::Percent),
    knob("Pick noise", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Buzz", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Endless", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Amp drive", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Strum", -80.0, 80.0, 0.0, Shown::Strum),
];
pub const PARAMS: [Desc; KNOBS.len()] = descs(&KNOBS);
pub const GROUPS: [Group; 4] = groups([("What is hit", 9), ("Tremolo", 2), ("Voice", 4), ("How it is played", 9)]);

/// Tones a bar or bell rings with.
const TONES: usize = 8;

/// How something rings: each tone's pitch over the first and loudness, the seconds the first takes to fall
/// away at middle C, and how much sooner the higher ones do.
struct Ring {
    tones: [f32; TONES],
    levels: [f32; TONES],
    seconds: f32,
    sooner: f32,
}

const RINGS: [Ring; MODELS.len() - FIRST_BAR] = [
    // A bar cut so its second tone is two octaves up.
    Ring {
        tones: [1.0, 3.98, 9.4, 16.5, 25.0, 36.0, 0.0, 0.0],
        levels: [1.0, 0.35, 0.14, 0.07, 0.04, 0.02, 0.0, 0.0],
        seconds: 0.9,
        sooner: 1.0,
    },
    Ring {
        tones: [1.0, 4.0, 10.1, 17.6, 26.8, 0.0, 0.0, 0.0],
        levels: [1.0, 0.3, 0.1, 0.05, 0.03, 0.0, 0.0, 0.0],
        seconds: 6.0,
        sooner: 0.8,
    },
    // A plain bar, free at both ends.
    Ring {
        tones: [1.0, 2.756, 5.404, 8.933, 13.34, 0.0, 0.0, 0.0],
        levels: [1.0, 0.6, 0.35, 0.2, 0.1, 0.0, 0.0, 0.0],
        seconds: 3.5,
        sooner: 0.5,
    },
    // A tongue, held at one end.
    Ring {
        tones: [1.0, 5.6, 6.27, 14.2, 17.5, 0.0, 0.0, 0.0],
        levels: [1.0, 0.3, 0.12, 0.08, 0.05, 0.0, 0.0, 0.0],
        seconds: 1.8,
        sooner: 0.9,
    },
    // A church bell: hum, prime, tierce, quint, nominal and above.
    Ring {
        tones: [0.5, 1.0, 1.183, 1.506, 2.0, 2.514, 2.662, 3.011],
        levels: [0.5, 0.8, 0.7, 0.35, 1.0, 0.4, 0.35, 0.3],
        seconds: 9.0,
        sooner: 0.6,
    },
    // A wine glass's rim.
    Ring {
        tones: [1.0, 2.32, 4.25, 6.63, 9.38, 0.0, 0.0, 0.0],
        levels: [1.0, 0.45, 0.3, 0.15, 0.08, 0.0, 0.0, 0.0],
        seconds: 4.0,
        sooner: 0.7,
    },
    // A plate: close, uneven tones.
    Ring {
        tones: [1.0, 1.52, 2.03, 2.41, 3.11, 3.97, 4.83, 5.62],
        levels: [1.0, 0.75, 0.65, 0.6, 0.5, 0.45, 0.35, 0.3],
        seconds: 11.0,
        sooner: 0.35,
    },
];

/// How a string falls away: seconds at middle C, how fast its highs go, and the hollow tones of what it is on.
struct Wood {
    seconds: f32,
    dull: f32,
    body: [f32; 3],
}

const STRINGS: [Wood; FIRST_BAR] = [
    Wood { seconds: 3.5, dull: 0.55, body: [105.0, 215.0, 410.0] },
    Wood { seconds: 7.0, dull: 0.22, body: [98.0, 200.0, 380.0] },
    Wood { seconds: 5.0, dull: 0.42, body: [140.0, 290.0, 520.0] },
    Wood { seconds: 9.0, dull: 0.5, body: [62.0, 130.0, 240.0] },
    Wood { seconds: 2.6, dull: 0.3, body: [170.0, 340.0, 690.0] },
];

/// One string: a line the length of its wave with a dulling loss, a stretch for stiffness, and what drives it.
#[derive(Debug, Default)]
struct Str {
    line: Vec<f32>,
    at: usize,
    /// Frames round, less what the filters in the loop take.
    back: f32,
    gain: f32,
    /// What its note loses each time round, for a bow to give back.
    lost: f32,
    low: f32,
    stretch: [f32; 2],
    last: f32,
    /// The slow part of it, which a bow leaves alone.
    slow: f32,
}

impl Str {
    /// One frame round the loop, `push` added. Where it swings against a flat bridge it is that much shorter for
    /// as long, which is what buzzes.
    #[inline]
    fn run(&mut self, push: f32, dull: f32, stiff: f32, buzz: f32) -> f32 {
        let mask = self.line.len() - 1;
        let back = (self.back - buzz * self.back * self.last.clamp(0.0, 1.0)).max(1.0);
        let i = back as usize;
        let f = back - i as f32;
        let read = |k: usize| self.line[(self.at + self.line.len() - k) & mask];
        // A curve through four points: a straight line between two would dull every other note.
        let (a, b, c, d) = (read(i - 1), read(i), read(i + 1), read(i + 2));
        let (u, v) = (0.5 * (c - a), 0.5 * (d - b));
        let y = b + f * (u + f * (3.0 * (c - b) - 2.0 * u - v + f * (u + v - 2.0 * (c - b))));
        self.low = y + (self.low - y) * dull;
        let [x1, y1] = self.stretch;
        let bent = stiff * self.low + x1 - stiff * y1;
        self.stretch = [self.low, bent];
        let out = bent * self.gain + push;
        self.at = (self.at + 1) & mask;
        self.line[self.at] = out;
        self.last = out;
        out
    }

    /// What a bow of magnets adds: the string's own swing, less of it the wider it swings.
    #[inline]
    fn bowed(&mut self, amount: f32, slow: f32) -> f32 {
        self.slow += (self.last - self.slow) * slow;
        let swing = ((self.last - self.slow) * 3.0).clamp(-1.0, 1.0);
        swing * (1.0 - swing * swing * (1.0 / 3.0)) * amount * (self.lost + 0.0013)
    }

    /// The string heard `gap` frames along it as well, as a pickup does.
    #[inline]
    fn picked_up(&self, gap: usize) -> f32 {
        let mask = self.line.len() - 1;
        (self.last - self.line[(self.at + self.line.len() - gap) & mask]) * 0.8
    }
}

#[derive(Debug, Default)]
struct Voice {
    key: u8,
    on: bool,
    held: bool,
    started: u64,
    velocity: f32,
    pan: f32,
    bend: f32,
    /// The bend the pitch was last worked out at.
    bent: f32,
    /// How bright the note is made, and how much longer it rings, 0 to 1; how much sooner it ends, let go.
    slide: f32,
    pressure: f32,
    hurry: f32,
    model: usize,
    age: u32,
    /// Falls once the key is up, and while a taken voice ends.
    level: f32,
    /// The pluck: frames of it left, its softening, and the recent past of it for where it hits.
    push: u32,
    soft: f32,
    pushed: [f32; 2],
    dull: f32,
    stiff: f32,
    strings: [Str; 2],
    comb: Vec<f32>,
    /// Each tone of a bar as a turning point, its turn a frame and its loudness on each side.
    turn: [[f32; TONES]; 2],
    point: [[f32; TONES]; 2],
    side: [f32; TONES],
    noise: Noise,
    tap: f32,
    peak: f32,
    /// The chord it was struck in, and frames until the strum reaches it.
    chord: u64,
    wait: u32,
    begun: bool,
    /// When its key went down, in frames, and frames until it is let go when its key was up before it was struck.
    born: u64,
    lasts: u32,
    /// How much is left of the pick or the finger on it, and that noise's dull part.
    scrape: f32,
    scraped: f32,
}

#[derive(Debug)]
pub struct Struck {
    rate: f32,
    p: [f32; KNOBS.len()],
    voices: Vec<Voice>,
    count: u64,
    /// The body's three hollows on each side: two past frames each.
    body: [[[f32; 2]; 3]; 2],
    tremolo: f32,
    /// The strum going on, and frames since it began.
    chord: u64,
    since: u32,
    frames: u64,
    speaker: Svf,
}

impl Struck {
    pub fn new(rate: f32) -> Self {
        // Room for the lowest key bent two octaves down.
        let longest = ((rate / key_to_hz(0.0)) as usize + 8).next_power_of_two();
        let voice = || Voice {
            strings: std::array::from_fn(|_| Str { line: vec![0.0; longest], ..Str::default() }),
            comb: vec![0.0; longest],
            ..Voice::default()
        };
        Self {
            rate,
            p: PARAMS.map(|d| d.default),
            voices: (0..VOICES).map(|_| voice()).collect(),
            count: 0,
            body: [[[0.0; 2]; 3]; 2],
            tremolo: 0.0,
            chord: 0,
            since: u32::MAX / 2,
            frames: 0,
            speaker: Svf::default(),
        }
    }

    /// The pitch a voice sounds, and everything that follows from it.
    fn tune(p: &[f32; KNOBS.len()], rate: f32, v: &mut Voice) {
        v.bent = v.bend;
        let hz = (key_to_hz(f32::from(v.key) + v.bend + p[TUNE]) * (1.0 + p[TOUCH].round())).clamp(8.2, rate * 0.2);
        let mute = p[MUTE];
        let longer = longer(p, hz) * muted(p) * (1.0 + 2.0 * v.pressure);
        if v.model >= FIRST_BAR {
            let r = &RINGS[v.model - FIRST_BAR];
            for i in 0..TONES {
                let tone = hz * r.tones[i] * (1.0 + p[STIFF] * 0.08 * r.tones[i].max(1.0).log2());
                let there = r.tones[i] > 0.0 && tone < rate * 0.45;
                let fall = r.seconds * longer / r.tones[i].max(0.5).powf(r.sooner * (1.6 - 1.2 * p[BRIGHT]));
                let keep = if there { 0.001f32.powf(1.0 / (fall.max(0.01) * rate)) } else { 0.0 };
                let (s, c) = (TAU * tone / rate).sin_cos();
                (v.turn[0][i], v.turn[1][i]) = (keep * c, keep * s);
            }
            return;
        }
        let w = &STRINGS[v.model];
        // Highs fall away with every pass; a high string makes more passes, so loses less at each.
        v.dull = (w.dull * (1.5 - 1.3 * p[BRIGHT]) * (262.0 / hz).powf(0.35) + 0.35 * mute).clamp(0.0, 0.92);
        v.stiff = -(p[STIFF] * 0.7).min(0.7);
        for (i, s) in v.strings.iter_mut().enumerate() {
            let hz = hz * (p[TWIN] * (i as f32 - 0.5) / 1200.0).exp2();
            let w0 = TAU * hz / rate;
            // The loop's own delays at the note, in frames.
            let late = (v.dull * w0.sin()).atan2(1.0 - v.dull * w0.cos()) / w0;
            let all = {
                let (s, c) = w0.sin_cos();
                let turn = (-s).atan2(v.stiff + c) - (-v.stiff * s).atan2(1.0 + v.stiff * c);
                -turn / w0
            };
            // A frame is spent on writing what was read.
            s.back = (rate / hz - 1.0 - late - all).clamp(1.0, (s.line.len() - 4) as f32);
            let loss = (1.0 - v.dull) / (1.0 - 2.0 * v.dull * w0.cos() + v.dull * v.dull).sqrt();
            let fall = STRINGS[v.model].seconds * longer;
            s.gain = (0.001f32.powf(1.0 / (fall * hz)) / loss).min(0.99995);
            s.lost = (1.0 - s.gain * loss).max(0.0);
        }
    }

    /// The bar hit: its tones set turning, the higher ones as hard as the mallet is.
    fn hit(&self, v: &mut Voice) {
        let r = &RINGS[v.model - FIRST_BAR];
        let hard = (self.p[HARD] * (0.6 + 0.6 * v.velocity)).min(1.0);
        for i in 0..TONES {
            let up = r.tones[i].max(1.0).log2();
            let soft = (-(up * 2.6) * (1.0 - hard) * (1.5 - self.p[BRIGHT])).exp();
            // Hit where a tone stands still, it hardly sounds.
            let place = 0.35 + 0.65 * (PI * self.p[PLACE] * (i + 1) as f32).sin().abs();
            v.point[0][i] = 0.0;
            // A pickup under it hears each tone as far as it moves there.
            let heard = (PI * self.p[PICKUP_PLACE] * (i + 1) as f32).sin().abs() * 1.4;
            let heard = 1.0 + (heard - 1.0) * self.p[PICKUP];
            v.point[1][i] = r.levels[i] * soft * place * heard * 0.5;
            v.side[i] = if i % 2 == 1 { 1.0 } else { -1.0 } * if i == 0 { 0.0 } else { 0.7 };
        }
        v.tap = hard * 0.35;
    }

    fn bars(v: &mut Voice, out: &mut [[f32; 2]], width: f32, fade: f32) -> f32 {
        let gain: [[f32; TONES]; 2] = [-1.0, 1.0].map(|s: f32| std::array::from_fn(|i| 1.0 + s * v.side[i] * width));
        let mut peak = 0.0f32;
        for o in out {
            let mut x = [0.0; 2];
            let mut next = [[0.0; TONES]; 2];
            for i in 0..TONES {
                let ([a, b], [c, s]) = ([v.point[0][i], v.point[1][i]], [v.turn[0][i], v.turn[1][i]]);
                next[0][i] = a * c - b * s;
                next[1][i] = a * s + b * c;
            }
            v.point = next;
            for i in 0..TONES {
                x[0] += v.point[0][i] * gain[0][i];
                x[1] += v.point[0][i] * gain[1][i];
            }
            let tap = v.noise.white() * v.tap * v.level;
            v.tap *= fade;
            peak = peak.max(x[0].abs());
            *o = x.map(|x| x * v.level + tap);
        }
        peak
    }

    fn strings(v: &mut Voice, out: &mut [[f32; 2]], p: &[f32; KNOBS.len()]) -> f32 {
        let (twin, width) = (p[TWIN] > 0.0, p[WIDTH]);
        let mask = v.comb.len() - 1;
        let gap = ((v.strings[0].back * p[PLACE]) as usize).clamp(1, mask);
        let under = ((v.strings[0].back * p[PICKUP_PLACE]) as usize).clamp(1, mask);
        let buzz = p[BUZZ] * p[BUZZ] * 0.03;
        let bow = if v.held { p[SUSTAIN] } else { 0.0 };
        let slow = 0.6 / v.strings[0].back.max(2.0);
        let magnet = p[PICKUP];
        let (dull, stiff) = (v.dull, v.stiff);
        let mut peak = 0.0f32;
        for o in out {
            let mut push = 0.0;
            if v.push > 0 {
                v.push -= 1;
                push = v.noise.white();
            }
            // Softened twice by the flesh or pick, then less what comes back from the near end.
            v.pushed[0] = push + (v.pushed[0] - push) * v.soft;
            v.pushed[1] = v.pushed[0] + (v.pushed[1] - v.pushed[0]) * v.soft;
            let at = v.age as usize & mask;
            v.comb[at] = v.pushed[1];
            let push = v.pushed[1] - v.comb[(at + v.comb.len() - gap) & mask];
            v.age += 1;
            let mut one = |s: &mut Str| {
                let push = if bow > 0.0 { push + s.bowed(bow, slow) } else { push };
                let y = s.run(push, dull, stiff, buzz);
                peak = peak.max(y.abs());
                if magnet > 0.0 { y + (s.picked_up(under) - y) * magnet } else { y }
            };
            let [first, second] = &mut v.strings;
            let a = one(first);
            let b = if twin { one(second) } else { a };
            let (mid, wide) = ((a + b) * 0.5, (a - b) * 0.5 * width);
            *o = [(mid + wide) * v.level, (mid - wide) * v.level];
        }
        peak
    }
}

/// Frames worked out at a time.
const STEP: usize = 32;
/// Notes that start within this many seconds of each other are one chord to a strum.
const TOGETHER: f32 = 0.012;

/// How many times as long as by nature a note of `hz` rings: a quarter to four times by its knob, and low notes
/// longer than high ones.
fn longer(p: &[f32; KNOBS.len()], hz: f32) -> f32 {
    (4.0 * p[DECAY] - 2.0).exp2() * (262.0 / hz).powf(0.5)
}

/// Seconds the note `key` rings for before it is a thousandth as loud, with the knobs `at` gives by their places.
pub fn rings(at: impl Fn(usize) -> f32, key: f32) -> f32 {
    let p: [f32; KNOBS.len()] = std::array::from_fn(at);
    let hz = key_to_hz(key + p[TUNE]) * (1.0 + p[TOUCH].round());
    let model = p[MODEL].round() as usize;
    let own = STRINGS.get(model).map_or_else(|| RINGS[model.min(MODELS.len() - 1) - FIRST_BAR].seconds, |w| w.seconds);
    own * longer(&p, hz) * muted(&p)
}

/// How much of its ring the palm leaves.
fn muted(p: &[f32; KNOBS.len()]) -> f32 {
    0.01f32.powf(p[MUTE])
}

impl Struck {
    /// Sets when the strum reaches each note of its chord that has not sounded yet: from the lowest up, or down.
    fn strum(&mut self) {
        let (chord, since) = (self.chord, self.since);
        let gap = (self.p[STRUM].abs() * 0.001 * self.rate) as u32;
        let down = self.p[STRUM] < 0.0;
        let of = |v: &Voice| v.on && v.chord == chord;
        let mut keys = [None; VOICES];
        for (k, v) in keys.iter_mut().zip(self.voices.iter().filter(|v| of(v))) {
            *k = Some(v.key);
        }
        for v in self.voices.iter_mut().filter(|v| of(v) && !v.begun) {
            let before = keys.iter().flatten().filter(|&&k| if down { k > v.key } else { k < v.key }).count();
            v.wait = (before as u32 * gap).saturating_sub(since);
        }
    }
}

impl Instrument for Struck {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.count += 1;
        if self.since as f32 > TOGETHER * self.rate {
            (self.chord, self.since) = (self.chord + 1, 0);
        }
        let i = pick_voice(self.voices.iter().map(|v| (!v.on, v.started)));
        let mut v = std::mem::take(&mut self.voices[i]);
        // What is hit again starts from rest, but for the lines' memory, which is cleared as it is used again.
        let lines = v.strings.iter_mut().map(|s| &mut s.line).chain([&mut v.comb]);
        lines.for_each(|l| l.fill(0.0));
        let [a, b] = v.strings.map(|s| Str { line: s.line, ..Str::default() });
        let mut v = Voice {
            key,
            on: true,
            held: true,
            started: self.count,
            velocity,
            level: 1.0,
            model: self.p[MODEL].round() as usize,
            strings: [a, b],
            comb: v.comb,
            chord: self.chord,
            born: self.frames,
            scrape: self.p[PICK] * (0.4 + 0.6 * velocity),
            ..Voice::default()
        };
        for _ in 0..self.count % 64 {
            v.noise.white();
        }
        Self::tune(&self.p, self.rate, &mut v);
        if v.model >= FIRST_BAR {
            self.hit(&mut v);
        } else {
            v.push = v.strings[0].back.ceil() as u32;
            let hard = (self.p[HARD] * (0.5 + 0.7 * velocity)).clamp(0.0, 1.0);
            v.soft = coef(0.35 * (1.0 - hard).powi(2) + 0.004, self.rate);
        }
        self.voices[i] = v;
        self.strum();
    }

    fn note_off(&mut self, key: u8) {
        // The finger lifted is heard too, less than the one put down.
        let lift = self.p[PICK] * 0.35;
        // One held on for its length has had its key up already.
        let down = |v: &&mut Voice| v.on && v.key == key && v.held && !(v.begun && v.lasts > 0);
        for v in self.voices.iter_mut().filter(down) {
            // A chord shorter than its strum: every string is struck, and held for as long as its key was.
            if !v.begun {
                // One let go before is another chord's: this key was not its.
                if v.lasts == 0 {
                    v.lasts = (self.frames - v.born).clamp(1, u64::from(u32::MAX)) as u32;
                }
                continue;
            }
            (v.held, v.lasts) = (false, 0);
            v.scrape = v.scrape.max(lift);
        }
    }

    fn all_off(&mut self) {
        // What a strum has not reached yet is not struck any more.
        self.voices.iter_mut().for_each(|v| (v.held, v.lasts, v.on) = (false, 0, v.on && v.begun));
    }

    fn hurry(&mut self, key: u8, by: f32) {
        self.voices.iter_mut().filter(|v| v.key == key && v.held).for_each(|v| v.hurry = by);
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && v.held) {
            let pressure = pressure.clamp(0.0, 1.0);
            if pressure != v.pressure {
                // How long it rings is worked out with its pitch.
                v.bent = f32::NAN;
            }
            (v.bend, v.pressure, v.slide) = (bend, pressure, slide.clamp(0.0, 1.0));
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        self.voices.iter_mut().filter(|v| v.key == key && v.held).for_each(|v| v.pan = pan.clamp(-1.0, 1.0));
    }

    fn idle(&self) -> bool {
        self.voices.iter().all(|v| !v.on) && self.body.iter().flatten().flatten().all(|v| v.abs() < 1e-5)
    }

    fn voices(&self) -> usize {
        self.voices.iter().filter(|v| v.on).count()
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(d) = PARAMS.get(index) else { return };
        let v = value.clamp(d.min, d.max);
        if v == self.p[index] || v.is_nan() {
            return;
        }
        self.p[index] = v;
        if [DECAY, BRIGHT, TWIN, STIFF, TUNE, MUTE, TOUCH].contains(&index) {
            for v in self.voices.iter_mut().filter(|v| v.on) {
                Self::tune(&self.p, self.rate, v);
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.idle() {
            return;
        }
        let p = self.p;
        let gain = if p[VOLUME] <= -60.0 { 0.0 } else { db_to_gain(p[VOLUME]) };
        let falls = 0.001f32.powf(1.0 / ((seconds(p[DAMP]) + 0.01) * self.rate));
        let tap = coef(4.0, self.rate);
        // The hollows of what the strings are on; bars ring over a tube at their own pitch and need none.
        let model = p[MODEL].round() as usize;
        let hollow = STRINGS.get(model).map(|w| w.body).filter(|_| p[BODY] > 0.0);
        let tubes = 1.0 + if model >= FIRST_BAR { p[BODY] } else { 0.0 };
        let hollows = hollow.map(|b| {
            b.map(|hz| {
                let r = (-PI * hz * 0.14 / self.rate).exp();
                (
                    2.0 * r * (TAU * hz / self.rate).cos(),
                    -r * r,
                    (1.0 - r) * 2.0 * (TAU * hz / self.rate).sin() * p[BODY] * 2.0,
                )
            })
        });
        if hollows.is_none() {
            self.body = [[[0.0; 2]; 3]; 2];
        }
        let scrapes = coef(5.0, self.rate);
        let dulls = coef(0.05, self.rate);
        let amp = db_to_gain(p[DRIVE] * 40.0);
        // Louder as it is turned up, but half as loud as it clips.
        let back = (2.0 - amp.recip()).recip();
        // It comes in over the first of the knob, speaker and all.
        let amped = (p[DRIVE] * 10.0).min(1.0);
        self.speaker.set(4200.0, 0.3, self.rate);
        for (left, right) in left.chunks_mut(STEP).zip(right.chunks_mut(STEP)) {
            let n = left.len();
            self.since = self.since.saturating_add(n as u32);
            self.frames += n as u64;
            let mut all = [[0.0f32; 2]; STEP];
            for v in self.voices.iter_mut().filter(|v| v.on) {
                if v.wait > 0 {
                    v.wait = v.wait.saturating_sub(n as u32);
                    continue;
                }
                v.begun = true;
                if v.lasts > 0 {
                    v.lasts = v.lasts.saturating_sub(n as u32);
                    v.held = v.lasts > 0;
                }
                if v.bend != v.bent {
                    Self::tune(&p, self.rate, v);
                }
                let mut out = [[0.0f32; 2]; STEP];
                let out = &mut out[..n];
                let from = v.level;
                let to = if v.held { from } else { from * falls.powf(n as f32 * (1.0 + v.hurry)) };
                v.level = 1.0;
                let peak = if v.model >= FIRST_BAR {
                    // The tube lets the first tone out sooner and louder.
                    let peak = Self::bars(v, out, p[WIDTH], tap);
                    out.iter_mut().flatten().for_each(|x| *x *= tubes);
                    peak
                } else {
                    Self::strings(v, out, &p)
                };
                if v.slide > 0.0 {
                    let bite = Bite::new(v.slide);
                    out.iter_mut().flatten().for_each(|x| *x = bite.run(*x));
                }
                v.level = to;
                if v.scrape > 1e-4 {
                    for x in out.iter_mut() {
                        let white = v.noise.white();
                        v.scraped = white + (v.scraped - white) * dulls;
                        let x0 = v.scraped * v.scrape * 0.35;
                        v.scrape *= scrapes;
                        *x = [x[0] + x0, x[1] + x0];
                    }
                }
                let loud = 1.0 - p[VELOCITY] + p[VELOCITY] * v.velocity;
                let side = [loud * (1.0 - v.pan).min(1.0), loud * (1.0 + v.pan).min(1.0)];
                let step = (to - from) / n as f32;
                for (i, (all, x)) in all.iter_mut().zip(out).enumerate() {
                    let level = from + step * (i + 1) as f32;
                    all[0] += x[0] * side[0] * level;
                    all[1] += x[1] * side[1] * level;
                }
                v.peak = v.peak.max(peak) * 0.9;
                if v.push == 0 && (v.peak * to < 2e-5) {
                    v.on = false;
                }
            }
            let turn = p[TREMOLO_RATE].exp2() / self.rate * n as f32;
            let sway = |t: f32| (TAU * t).sin() * 0.5 * p[TREMOLO];
            let (s0, s1) = (sway(self.tremolo), sway(self.tremolo + turn));
            self.tremolo = (self.tremolo + turn).fract();
            for (i, x) in all[..n].iter_mut().enumerate() {
                if let Some(h) = &hollows {
                    for (x, body) in x.iter_mut().zip(&mut self.body) {
                        let dry = *x;
                        for ((a, b, g), s) in h.iter().zip(body) {
                            let y = dry * g + a * s[0] + b * s[1];
                            *s = [y, s[0]];
                            *x += y;
                        }
                    }
                }
                if p[DRIVE] > 0.0 {
                    for (ch, x) in x.iter_mut().enumerate() {
                        *x += (self.speaker.run(ch, fast_tanh(*x * amp) * back).low * 1.3 - *x) * amped;
                    }
                }
                let s = s0 + (s1 - s0) * (i + 1) as f32 / n as f32;
                // From side to side when wide, up and down when not.
                let wide = p[WIDTH];
                left[i] += x[0] * gain * (1.0 - p[TREMOLO] * 0.5 + s);
                right[i] += x[1] * gain * (1.0 - p[TREMOLO] * 0.5 + s * (1.0 - 2.0 * wide));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;

    fn struck(knobs: &[(usize, f32)]) -> Struck {
        let mut s = Struck::new(RATE);
        knobs.iter().for_each(|&(i, v)| s.set(i, v));
        s
    }

    fn render(s: &mut Struck, frames: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                s.render(l, r);
            }
        });
        l
    }

    fn at_hz(x: &[f32], hz: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let hann = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let (s, c) = (std::f64::consts::TAU * hz * i as f64 / f64::from(RATE)).sin_cos();
            re += f64::from(*v) * c * hann;
            im += f64::from(*v) * s * hann;
        }
        re.hypot(im) / x.len() as f64
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_model_is_in_tune_and_rings_down() {
        for (model, name) in MODELS.iter().enumerate() {
            for key in [40u8, 57, 76] {
                let mut s = struck(&[(MODEL, model as f32), (TWIN, 0.0), (HARD, 0.7)]);
                s.note_on(key, 0.8);
                let x = render(&mut s, 36_000);
                let hz = f64::from(key_to_hz(f32::from(key)));
                // The strongest place near the note is within three cents of it.
                let near = (-12..=12).map(|c| (at_hz(&x[2400..], hz * (f64::from(c) / 1200.0).exp2()), c));
                let cents: i32 = near.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
                assert!(cents.abs() <= 3, "{} at {key}: {cents} cents", name);
                let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                assert!((0.02..2.0).contains(&peak(&x)), "{} at {key}: {}", name, peak(&x));
                assert!(peak(&x[30_000..]) < peak(&x[..6000]), "{}", name);
                s.note_off(key);
                render(&mut s, 96_000);
                assert!(s.idle(), "{} at {key}", name);
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_is_heard() {
        let play = |knobs: &[(usize, f32)]| {
            let mut s = struck(knobs);
            s.note_on(43, 0.5);
            s.note_on(50, 0.5);
            let mut x = render(&mut s, 9600);
            s.note_off(50);
            x.extend(render(&mut s, 4800));
            x
        };
        for model in [1.0, 6.0] {
            let on = [(MODEL, model), (TWIN, 8.0), (TREMOLO, 0.5), (WIDTH, 0.6), (PICKUP, 0.5)];
            let plain = play(&on);
            for (i, d) in PARAMS.iter().enumerate() {
                // Bars have no twin, no bridge to buzz on and no bow.
                if [TWIN, BUZZ, SUSTAIN].contains(&i) && model > 4.0 {
                    continue;
                }
                let turned = play(
                    &[
                        &on[..],
                        &[(
                            i,
                            if d.max == on.iter().find(|o| o.0 == i).map_or(d.default, |o| o.1) {
                                d.min
                            } else {
                                d.max
                            },
                        )],
                    ]
                    .concat(),
                );
                assert!(turned.iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3), "{model}: {}", d.name);
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_bent_string_goes_up_and_no_setting_runs_away() {
        let mut s = struck(&[(TWIN, 0.0)]);
        s.note_on(57, 0.8);
        s.expression(57, 12.0, 0.0, 0.0);
        let x = render(&mut s, 36_000);
        assert!(at_hz(&x[2400..], 440.0) > 5.0 * at_hz(&x[2400..], 220.0));
        for (model, name) in MODELS.iter().enumerate() {
            for end in [0.0, 1.0] {
                let all: Vec<_> = (1..KNOBS.len())
                    .filter(|i| ![TUNE, VELOCITY, VOLUME].contains(i))
                    .map(|i| (i, PARAMS[i].from_unit(end)))
                    .collect();
                let mut s = struck(&[&[(MODEL, model as f32)], &all[..]].concat());
                for key in [0, 60, 127] {
                    s.note_on(key, 1.0);
                    let x = render(&mut s, 24_000);
                    assert!(x.iter().all(|v| v.abs() < 8.0), "{} {end} {key}", name);
                }
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_touched_string_rings_its_harmonic_and_a_muted_one_is_short() {
        let mut s = struck(&[(TOUCH, 2.0), (HARD, 0.7)]);
        s.note_on(45, 0.8);
        let x = render(&mut s, 36_000);
        assert!(at_hz(&x[2400..], 330.0) > 10.0 * at_hz(&x[2400..], 110.0), "three times the open string");
        let left = |mute: f32| {
            let mut s = struck(&[(MODEL, 1.0), (MUTE, mute)]);
            s.note_on(40, 0.8);
            let x = render(&mut s, 24_000);
            let loud = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>();
            loud(&x[14_400..]) / loud(&x[..4800])
        };
        assert!(left(0.6) < 0.05 * left(0.0), "{} {}", left(0.6), left(0.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn an_endless_string_sounds_until_its_key_is_let_go() {
        for (model, key) in [(0.0, 40), (1.0, 52), (3.0, 28), (4.0, 76)] {
            let mut s = struck(&[(MODEL, model), (SUSTAIN, 1.0), (DECAY, 0.3)]);
            s.note_on(key, 0.8);
            render(&mut s, 48_000 * 8);
            let x = render(&mut s, 24_000);
            let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!((0.05..2.0).contains(&peak), "{model} at {key}: {peak}");
            let hz = f64::from(key_to_hz(f32::from(key)));
            let near = (-20..=20).map(|c| (at_hz(&x, hz * (f64::from(c) / 1200.0).exp2()), c));
            let cents: i32 = near.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
            assert!(cents.abs() <= 8, "{model} at {key}: {cents} cents");
            s.note_off(key);
            render(&mut s, 96_000);
            assert!(s.idle(), "{model} at {key}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn it_rings_as_long_as_it_says() {
        for (model, decay, mute) in [(0.0, 0.3, 0.0), (1.0, 0.3, 0.3), (6.0, 0.3, 0.0), (5.0, 0.6, 0.0)] {
            let knobs = [(MODEL, model), (DECAY, decay), (MUTE, mute), (VELOCITY, 0.0), (BODY, 0.0)];
            let mut s = struck(&knobs);
            let said = rings(|i| s.p[i], 48.0);
            s.note_on(48, 1.0);
            let x = render(&mut s, (RATE * said * 0.6) as usize);
            let hz = f64::from(key_to_hz(48.0));
            // From a tenth of the way to a half: two fifths of the sixty decibels.
            let at = |u: f32| at_hz(&x[(RATE * said * u) as usize..][..4800], hz);
            let fell = 20.0 * (at(0.1) / at(0.5)).log10();
            assert!((fell - 24.0).abs() < 3.0, "{model}: {fell} dB of 24 in {said} s");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_strum_reaches_the_strings_one_by_one_up_or_down() {
        let order = |strum: f32| {
            let mut s = struck(&[(STRUM, strum)]);
            [52, 45, 57].into_iter().for_each(|k| s.note_on(k, 0.8));
            let mut begun: Vec<(u8, usize)> = Vec::new();
            for block in 0..200 {
                render(&mut s, 32);
                for v in s.voices.iter().filter(|v| v.on && v.begun) {
                    if !begun.iter().any(|b| b.0 == v.key) {
                        begun.push((v.key, block * 32));
                    }
                }
            }
            begun
        };
        let up = order(20.0);
        assert_eq!(up.iter().map(|b| b.0).collect::<Vec<_>>(), [45, 52, 57]);
        assert!(up.windows(2).all(|w| (w[1].1 - w[0].1).abs_diff(960) <= 64), "{up:?}");
        assert_eq!(order(-20.0).iter().map(|b| b.0).collect::<Vec<_>>(), [57, 52, 45]);
        assert!(order(0.0).iter().all(|b| b.1 == 0), "all at once without one");
        // Let go before the strum is through, the last string is still held as long as the first was.
        let mut s = struck(&[(STRUM, 40.0)]);
        [45, 52, 57].into_iter().for_each(|k| s.note_on(k, 0.8));
        render(&mut s, 2400);
        [45, 52, 57].into_iter().for_each(|k| s.note_off(k));
        let held = |s: &Struck| s.voices.iter().filter(|v| v.begun && v.held).map(|v| v.key).collect::<Vec<_>>();
        assert!(held(&s).is_empty());
        render(&mut s, 2400);
        assert_eq!(held(&s), [57]);
        render(&mut s, 2400);
        assert!(held(&s).is_empty());
        // The same key played and let go again changes nothing for one still waiting from before.
        let mut s = struck(&[(STRUM, 80.0)]);
        [45, 57].into_iter().for_each(|k| s.note_on(k, 0.8));
        render(&mut s, 960);
        s.note_off(57);
        render(&mut s, 960);
        s.note_on(57, 0.8);
        render(&mut s, 960);
        s.note_off(57);
        assert!(s.voices.iter().filter(|v| v.on && v.key == 57).all(|v| v.lasts <= 960 || v.begun));
        let mut s = struck(&[(STRUM, 40.0)]);
        // Stopped while one of those is held, it is let go for good.
        [45, 52, 57].into_iter().for_each(|k| s.note_on(k, 0.8));
        render(&mut s, 2400);
        [45, 52, 57].into_iter().for_each(|k| s.note_off(k));
        render(&mut s, 2400);
        s.all_off();
        render(&mut s, 64);
        assert!(held(&s).is_empty());
        let mut s = struck(&[(STRUM, 80.0)]);
        [45, 52, 57].into_iter().for_each(|k| s.note_on(k, 0.8));
        render(&mut s, 64);
        s.all_off();
        assert_eq!(s.voices.iter().filter(|v| v.on).count(), 1, "stopped, the strum goes no further");
        // Let go at the very frame the strum is to reach it, a string is struck and held all the same.
        let mut s = struck(&[(STRUM, 40.0)]);
        [45, 52].into_iter().for_each(|k| s.note_on(k, 0.8));
        render(&mut s, 1920);
        s.note_off(52);
        render(&mut s, 640);
        assert!(held(&s).contains(&52));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_amp_comes_in_with_its_knob() {
        let play = |drive: f32| {
            let mut s = struck(&[(MODEL, 1.0), (DRIVE, drive)]);
            s.note_on(45, 0.8);
            render(&mut s, 9600)
        };
        let (dry, touched) = (play(0.0), play(0.001));
        let far = dry.iter().zip(&touched).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(far < 0.02 * dry.iter().fold(0.0f32, |m, v| m.max(v.abs())), "{far}");
    }
}
