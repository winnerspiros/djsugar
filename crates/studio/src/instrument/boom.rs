//! The boom: a kick and 808 generator. One low voice whose fall in pitch and loudness are two curves drawn by a
//! few knobs, a knock on its front, breath over it, a drive that leaves the sub alone, and notes that slide into
//! each other. A step plays it low and so does a bass line written at its own keys.

use super::Instrument;
use super::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use crate::dsp::{
    Biquad, DelayLine, Noise, Shape, Svf, db_to_gain, fast_exp2, fast_sin, fast_tanh, key_to_hz, wrapped,
};
use crate::param::Desc;

const KEY_UPS: [&str; 2] = ["Rings on", "Lets go"];
const KNOCKS: [&str; 6] = ["Tick", "Beater", "Wood", "Noise", "Chirp", "Needle"];
const DRIVES: [&str; 5] = ["Warm", "Tube", "Hard", "Fold", "Crush"];
const OVERS: [&str; 3] = ["Slide", "Slide, swell again", "Strike again"];

pub const PITCH: usize = 0;
pub const TRACK: usize = 1;
pub const UNDER: usize = 2;
pub const DROP: usize = 3;
pub const DROP_TIME: usize = 4;
pub const DROP_CURVE: usize = 5;
pub const SNAP: usize = 6;
pub const SNAP_TIME: usize = 7;
pub const SAG: usize = 8;
pub const ATTACK: usize = 9;
pub const HOLD: usize = 10;
pub const DECAY: usize = 11;
pub const DECAY_CURVE: usize = 12;
pub const SUSTAIN: usize = 13;
pub const RELEASE: usize = 14;
pub const KEY_UP: usize = 15;
pub const SECOND: usize = 16;
pub const THIRD: usize = 17;
pub const START: usize = 18;
pub const SUB: usize = 19;
pub const KNOCK: usize = 20;
pub const KNOCK_LEVEL: usize = 21;
pub const KNOCK_PITCH: usize = 22;
pub const KNOCK_TIME: usize = 23;
pub const AIR: usize = 24;
pub const AIR_COLOUR: usize = 25;
pub const AIR_TIME: usize = 26;
pub const DRIVE: usize = 27;
pub const DRIVEN: usize = 28;
pub const TONE: usize = 29;
pub const WEIGHT: usize = 30;
pub const LOW_CUT: usize = 31;
pub const WIDTH: usize = 32;
pub const OVER: usize = 33;
pub const GLIDE: usize = 34;
pub const VELOCITY: usize = 35;
pub const VOLUME: usize = 36;

pub const KNOBS: [Knob; 37] = [
    knob("Pitch", 12.0, 84.0, 60.0, Shown::Pitch),
    knob("Follows the key", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Stays under", 36.0, 127.0, 47.0, Shown::Pitch),
    knob("Drop", 0.0, 72.0, 20.0, Shown::Semitones),
    knob("Drop time", 0.0, 1.0, 0.22, Shown::Time),
    knob("Drop curve", -1.0, 1.0, 0.2, Shown::Percent),
    knob("Snap", 0.0, 60.0, 12.0, Shown::Semitones),
    knob("Snap time", 0.0, 0.3, 0.1, Shown::Time),
    knob("Sag", -12.0, 12.0, 0.0, Shown::Semitones),
    knob("Attack", 0.0, 1.0, 0.0, Shown::Time),
    knob("Hold", 0.0, 1.0, 0.15, Shown::Time),
    knob("Decay", 0.05, 1.0, 0.55, Shown::Time),
    knob("Decay curve", -1.0, 1.0, 0.0, Shown::Percent),
    knob("Sustain", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Release", 0.0, 1.0, 0.2, Shown::Time),
    choice("Key up", &KEY_UPS, 1),
    knob("Second harmonic", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Third harmonic", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Starts at", 0.0, 0.5, 0.0, Shown::Turn),
    knob("Clean sub", 0.0, 1.0, 0.0, Shown::Percent),
    choice("Knock", &KNOCKS, 0),
    knob("Knock level", 0.0, 1.0, 0.25, Shown::Percent),
    knob("Knock pitch", 60.0, 132.0, 96.0, Shown::Pitch),
    knob("Knock time", 0.0, 0.5, 0.12, Shown::Time),
    knob("Air", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Air colour", 60.0, 132.0, 108.0, Shown::Pitch),
    knob("Air time", 0.0, 1.0, 0.25, Shown::Time),
    choice("Drive kind", &DRIVES, 0),
    knob("Drive", 0.0, 1.0, 0.2, Shown::Percent),
    knob("Tone", 36.0, 136.0, 136.0, Shown::Pitch),
    knob("Weight", -12.0, 12.0, 0.0, Shown::Decibels),
    knob("Low cut", 0.0, 48.0, 12.0, Shown::Pitch),
    knob("Width", 0.0, 1.0, 0.0, Shown::Percent),
    choice("Notes over each other", &OVERS, 0),
    knob("Glide", 0.0, 1.0, 0.2, Shown::Time),
    knob("Velocity", 0.0, 1.0, 0.7, Shown::Percent),
    knob("Volume", -60.0, 6.0, -7.0, Shown::Decibels),
];
pub const PARAMS: [Desc; KNOBS.len()] = descs(&KNOBS);
pub const GROUPS: [Group; 6] =
    groups([("Pitch", 9), ("Loudness", 7), ("Body", 4), ("Knock and air", 7), ("Drive and tone", 6), ("Voice", 4)]);

/// The key that sounds [`PITCH`].
pub const HOME: u8 = 60;
/// Hits heard at once: the one that sounds and those a new one is cutting short.
const HITS: usize = 4;
/// Frames worked out at a time.
const STEP: usize = 32;
/// Keys held at once that are remembered, to slide back to.
const HELD: usize = 8;
/// The width's highs start here, and come this late on the sides.
const WIDE_FROM: f32 = 180.0;
const WIDE_LATE: f32 = 0.009;
/// Seconds a cut hit takes to end, and a level to move to its new curve.
const CUT: f32 = 0.006;

/// What is left of something that falls from 1 to nothing by `u` = 1: straight at a `curve` of -0.5, bowed out
/// below that, ever sharper above.
fn fall(u: f32, curve: f32) -> f32 {
    if u <= 0.0 {
        return 1.0;
    }
    if u >= 1.0 {
        return 0.0;
    }
    let k = 6.0 + 12.0 * curve;
    if k.abs() < 0.01 {
        return 1.0 - u;
    }
    let end = fast_exp2(-k);
    (fast_exp2(-k * u) - end) / (1.0 - end)
}

/// The pitch `key` sounds when struck, with the knobs `at` gives: octaves lower until it stays under where it has to.
pub fn sounds(at: impl Fn(usize) -> f32, key: f32) -> f32 {
    let mut pitch = at(PITCH) + (key - f32::from(HOME)) * at(TRACK);
    // All the way up asks for nothing.
    while at(UNDER) < 127.0 && pitch > at(UNDER) {
        pitch -= 12.0;
    }
    pitch
}

/// The key that sounds as `key` does with the knobs `at` gives, but without being put octaves lower to stay under.
pub fn unfolded(at: impl Fn(usize) -> f32, key: u8) -> u8 {
    let mut key = key;
    // Keys that follow by less than a semitone each have no such key.
    while at(TRACK) > 0.99 && at(UNDER) < 127.0 && key >= 12 && at(PITCH) + f32::from(key) - f32::from(HOME) > at(UNDER)
    {
        key -= 12;
    }
    key
}

/// A hit's two curves: the picture draws what the sound plays.
#[derive(Clone, Copy, Debug)]
pub struct Curves {
    drop: f32,
    drop_time: f32,
    drop_curve: f32,
    snap: f32,
    snap_time: f32,
    sag: f32,
    attack: f32,
    hold: f32,
    decay: f32,
    decay_curve: f32,
    sustain: f32,
}

impl Curves {
    /// Those of the knobs `at` gives, by their places.
    pub fn new(at: impl Fn(usize) -> f32) -> Self {
        Self {
            drop: at(DROP),
            drop_time: seconds(at(DROP_TIME)).max(1e-4),
            drop_curve: at(DROP_CURVE),
            snap: at(SNAP),
            snap_time: seconds(at(SNAP_TIME)).max(1e-4),
            sag: at(SAG),
            attack: seconds(at(ATTACK)),
            hold: seconds(at(HOLD)),
            decay: seconds(at(DECAY)),
            decay_curve: at(DECAY_CURVE),
            sustain: at(SUSTAIN),
        }
    }

    /// Semitones over its note, `t` seconds in.
    #[inline]
    pub fn pitch(&self, t: f32) -> f32 {
        let mut over = 0.0;
        if t < self.drop_time {
            over += self.drop * fall(t / self.drop_time, self.drop_curve);
        }
        if t < self.snap_time {
            over += self.snap * fall(t / self.snap_time, 0.0);
        }
        if self.sag != 0.0 {
            over += self.sag * (t / self.falls_until()).min(1.0);
        }
        over
    }

    /// How loud it is `t` seconds in, 0 to 1, while its key is down.
    #[inline]
    pub fn level(&self, t: f32) -> f32 {
        if t < self.attack {
            let u = t / self.attack;
            return u * (2.0 - u);
        }
        let u = (t - self.attack - self.hold) / self.decay;
        self.sustain + (1.0 - self.sustain) * fall(u, self.decay_curve)
    }

    /// Seconds until the drop, the hold and the decay are over.
    pub fn drops_until(&self) -> f32 {
        self.drop_time
    }

    pub fn holds_until(&self) -> f32 {
        self.attack + self.hold
    }

    pub fn falls_until(&self) -> f32 {
        self.attack + self.hold + self.decay
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Hit {
    on: bool,
    held: bool,
    key: u8,
    gain: f32,
    pan: f32,
    bend: f32,
    /// How loud it is on each side now, on its way to what its velocity and its pan ask.
    side: [f32; 2],
    /// The pitch it slides from and to, and how far along it is.
    from: f32,
    to: f32,
    slid: f32,
    /// The key it slid from.
    left: u8,
    /// Seconds since it was struck, and since its loudness last began.
    age: f32,
    loud: f32,
    /// What its level was over the curve when that began again, on its way to nothing.
    lift: f32,
    turn: f32,
    /// How much of the knock and the air is left, and where the knock's tones are in their turn.
    knock: f32,
    air: f32,
    tones: [f32; 2],
    fade: f32,
    cut: bool,
    knocks: Svf,
    airs: Svf,
    tone: Svf,
    /// The crusher's last sample and frames until it takes the next.
    crushed: f32,
    wait: f32,
}

/// A key held down, and how its note is played: it sounds so again when what was played over it is let go.
#[derive(Clone, Copy, Debug, Default)]
struct Down {
    key: u8,
    gain: f32,
    pan: f32,
    bend: f32,
}

#[derive(Debug)]
pub struct Boom {
    rate: f32,
    p: [f32; KNOBS.len()],
    hits: [Hit; HITS],
    /// The hit that sounds, among them.
    now: usize,
    keys: [Down; HELD],
    down: usize,
    noise: Noise,
    weight: Biquad,
    low_cut: Biquad,
    /// The highs to be widened: what is left below them, and what of them is still to come.
    under: f32,
    late: DelayLine,
    /// Frames since anything sounded.
    quiet: usize,
}

/// What is left each frame of something gone, to a thousandth, in `seconds`.
fn left_of(seconds: f32, rate: f32) -> f32 {
    0.001f32.powf(1.0 / (seconds.max(1e-4) * rate))
}

/// `x` through drive `kind` turned up `gain` times, a full wave coming out as loud as it went in.
#[inline]
fn drive(kind: usize, x: f32, gain: f32, back: f32) -> f32 {
    match kind {
        0 => fast_tanh(x * gain) * back,
        // Leaning to one side, so the even harmonics come out.
        1 => (fast_tanh(x * gain + 0.35) - fast_tanh(0.35)) * back,
        2 => (x * gain).clamp(-1.0, 1.0) * back,
        _ => fast_sin(x * gain * 0.25),
    }
}

impl Boom {
    pub fn new(rate: f32) -> Self {
        let mut b = Self {
            rate,
            p: PARAMS.map(|d| d.default),
            hits: [Hit::default(); HITS],
            now: 0,
            keys: [Down::default(); HELD],
            down: 0,
            noise: Noise::default(),
            weight: Biquad::default(),
            low_cut: Biquad::default(),
            under: 0.0,
            late: DelayLine::new((rate * WIDE_LATE) as usize + 4),
            quiet: usize::MAX / 2,
        };
        b.shelves();
        b
    }

    fn shelves(&mut self) {
        self.weight.set(Shape::LowShelf, 90.0, 0.7, self.p[WEIGHT], self.rate);
        self.low_cut.set(Shape::HighPass, key_to_hz(self.p[LOW_CUT]), 0.7, 0.0, self.rate);
    }

    /// The pitch `key` sounds when struck.
    fn sounds(&self, key: u8) -> f32 {
        sounds(|i| self.p[i], f32::from(key))
    }

    fn slides(&self) -> bool {
        self.p[OVER] < 1.5
    }

    /// Takes `key` out of those held.
    fn forget(&mut self, key: u8) {
        if let Some(at) = self.keys[..self.down].iter().position(|k| k.key == key) {
            self.keys[at..self.down].rotate_left(1);
            self.down -= 1;
        }
    }

    /// Frames the filters and the late sides ring on once every hit is over.
    fn tail(&self) -> usize {
        (self.rate * 0.05) as usize
    }

    /// Carries the sounding hit over to `key`, by as much as the keys are apart whatever octave it sounds in.
    fn slide_to(&mut self, Down { key, gain, pan, bend }: Down, struck: bool) {
        let (track, again) = (self.p[TRACK], self.p[OVER] >= 0.5 && struck);
        let glide = seconds(self.p[GLIDE]);
        let curves = Curves::new(|i| self.p[i]);
        let h = &mut self.hits[self.now];
        // The note slid to is played as it says; how the one before was bent and placed ends with it.
        let there = h.from + (h.to - h.from) * h.slid + h.bend - bend;
        (h.gain, h.bend, h.pan) = (gain, bend, pan);
        (h.from, h.to) = (there, h.to + (f32::from(key) - f32::from(h.key)) * track);
        h.slid = if glide > 1e-4 { 0.0 } else { 1.0 };
        (h.left, h.key, h.held) = (h.key, key, true);
        if again {
            let was = curves.level(h.loud) + h.lift;
            // Past the attack, where it is sounding already; still in it, it goes on.
            h.loud = h.loud.min(curves.attack);
            h.lift = was - curves.level(h.loud);
        }
    }

    /// One frame of the knock's sound, before its fade.
    #[inline]
    fn knock(kind: usize, h: &mut Hit, step: f32, white: f32) -> f32 {
        let [a, b] = h.tones;
        let left = h.knock;
        // A chirp falls through its pitch as it goes.
        let speed = if kind == 4 { step * (0.15 + 2.5 * left * left) } else { step };
        // Beside it an octave under it for the beater, and a tone out of tune with it for the wood.
        let beside = if kind == 1 { 0.5 } else { 1.71 };
        h.tones = [wrapped(a + speed.min(0.45)), wrapped(b + (speed * beside).min(0.45))];
        match kind {
            0 => fast_sin(a + 0.25),
            1 => 0.5 * fast_sin(b) + h.knocks.run(0, white).low * 1.6,
            2 => 0.65 * fast_sin(a) + 0.45 * fast_sin(b),
            3 => h.knocks.run(0, white).band * 2.2,
            4 => fast_sin(a),
            // Dust: now and then a spark.
            _ => h.knocks.run(0, if white.abs() > 0.995 { white * 3.5 } else { 0.0 }).band * 1.6,
        }
    }
}

impl Instrument for Boom {
    fn note_on(&mut self, key: u8, velocity: f32) {
        let gain = 1.0 - self.p[VELOCITY] + self.p[VELOCITY] * velocity.clamp(0.0, 1.0);
        // The newest key is the last; the oldest is forgotten when there is no room.
        self.forget(key);
        if self.down == HELD {
            self.keys.rotate_left(1);
            self.down -= 1;
        }
        self.keys[self.down] = Down { key, gain, ..Down::default() };
        self.down += 1;
        self.quiet = 0;
        let h = &self.hits[self.now];
        if self.slides() && h.on && h.held && !h.cut && h.key != key {
            return self.slide_to(self.keys[self.down - 1], true);
        }
        self.hits.iter_mut().for_each(|h| h.cut = true);
        // The quietest gives way: with several cut short at once, one that is all but over.
        let gone = |h: &Hit| if h.on { h.fade } else { -1.0 };
        let i = (0..HITS).min_by(|&a, &b| gone(&self.hits[a]).total_cmp(&gone(&self.hits[b]))).unwrap_or(0);
        let pitch = self.sounds(key);
        self.now = i;
        self.hits[i] = Hit {
            on: true,
            held: true,
            key,
            left: key,
            gain,
            from: pitch,
            to: pitch,
            slid: 1.0,
            turn: self.p[START],
            knock: f32::from(self.p[KNOCK_LEVEL] > 0.0),
            air: f32::from(self.p[AIR] > 0.0),
            fade: 1.0,
            ..Hit::default()
        };
    }

    fn note_off(&mut self, key: u8) {
        self.forget(key);
        let h = &self.hits[self.now];
        if h.key != key || !h.on {
            return;
        }
        // Back to a key still held under it.
        match self.down.checked_sub(1).map(|i| self.keys[i]) {
            Some(under) if self.slides() => self.slide_to(under, false),
            _ => self.hits[self.now].held = false,
        }
    }

    fn all_off(&mut self) {
        self.down = 0;
        self.hits.iter_mut().for_each(|h| h.held = false);
    }

    fn expression(&mut self, key: u8, bend: f32, _pressure: f32, _slide: f32) {
        self.keys[..self.down].iter_mut().filter(|k| k.key == key).for_each(|k| k.bend = bend);
        for h in self.hits.iter_mut().filter(|h| h.key == key && h.held) {
            // Told as a slide begins, it is where the slide goes, not a jump on the way.
            if h.slid == 0.0 {
                h.from -= bend - h.bend;
            }
            h.bend = bend;
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        let pan = pan.clamp(-1.0, 1.0);
        self.keys[..self.down].iter_mut().filter(|k| k.key == key).for_each(|k| k.pan = pan);
        self.hits.iter_mut().filter(|h| h.key == key && h.held).for_each(|h| h.pan = pan);
    }

    fn idle(&self) -> bool {
        self.quiet >= self.tail()
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(d) = PARAMS.get(index) else { return };
        let was = self.p[index];
        self.p[index] = value.clamp(d.min, d.max);
        // What sounds goes along; what it has to stay under is for the next note struck.
        if index == PITCH || index == TRACK {
            let by = self.p[index] - was;
            for h in self.hits.iter_mut().filter(|h| h.on) {
                let far = |key: u8| if index == PITCH { by } else { by * (f32::from(key) - f32::from(HOME)) };
                (h.from, h.to) = (h.from + far(h.left), h.to + far(h.key));
            }
        }
        if [WEIGHT, LOW_CUT].contains(&index) {
            self.shelves();
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.idle() {
            return;
        }
        let (p, rate) = (self.p, self.rate);
        let tick = rate.recip();
        let curves = Curves::new(|i| p[i]);
        let volume = if p[VOLUME] <= -60.0 { 0.0 } else { db_to_gain(p[VOLUME]) };
        let glide = tick / seconds(p[GLIDE]).max(1e-4);
        let (cuts, lifts) = (left_of(CUT, rate), left_of(CUT * 2.0, rate));
        let lets_go = left_of(seconds(p[RELEASE]) + 0.008, rate);
        let (knocks, airs) =
            (left_of(seconds(p[KNOCK_TIME]) + 0.002, rate), left_of(seconds(p[AIR_TIME]) + 0.003, rate));
        let ends = curves.falls_until();
        let (second, third) = (p[SECOND], p[THIRD]);
        let even = (1.0 + 0.5 * (second + third)).recip();
        let kind = p[DRIVE].round() as usize;
        let gain = db_to_gain(p[DRIVEN] * 36.0);
        let back = match kind {
            0 => fast_tanh(gain).recip(),
            // The side it does not lean to goes further.
            1 => (fast_tanh(gain - 0.35) + fast_tanh(0.35)).recip(),
            _ => gain.min(1.0).recip(),
        };
        // Turned all the way down there is none of it.
        let dirty = (p[DRIVEN] * 10.0).min(1.0);
        // The crusher holds each sample for longer and rounds it to fewer steps.
        let (holds, steps) = (1.0 + 30.0 * p[DRIVEN] * p[DRIVEN], (7.0 - 5.0 * p[DRIVEN]).exp2());
        let open = p[TONE] >= PARAMS[TONE].max;
        let knock_kind = p[KNOCK].round() as usize;
        let knock_step = key_to_hz(p[KNOCK_PITCH]) / rate;
        let level = p[KNOCK_LEVEL] * p[KNOCK_LEVEL] * 1.4;
        let breath = p[AIR] * p[AIR] * 0.9;
        let shut = (1.0 - fast_exp2(-std::f32::consts::TAU * std::f32::consts::LOG2_E * WIDE_FROM / rate)).min(1.0);
        let late = WIDE_LATE * rate;
        for (left, right) in left.chunks_mut(STEP).zip(right.chunks_mut(STEP)) {
            let n = left.len();
            let mut bus = [[0.0f32; STEP]; 2];
            let mut rang = false;
            for h in self.hits.iter_mut().filter(|h| h.on) {
                rang = true;
                h.tone.set(key_to_hz(p[TONE]), 0.15, rate);
                h.knocks.set(key_to_hz(p[KNOCK_PITCH]), 0.4, rate);
                h.airs.set(key_to_hz(p[AIR_COLOUR]), 0.1, rate);
                let side = [h.gain * (1.0 - h.pan).min(1.0), h.gain * (1.0 + h.pan).min(1.0)];
                if h.age == 0.0 {
                    h.side = side;
                }
                let mut last = 0.0;
                let [l, r] = &mut bus;
                for (l, r) in l[..n].iter_mut().zip(r) {
                    let loud = (curves.level(h.loud) + h.lift).max(0.0);
                    h.lift *= lifts;
                    last = loud;
                    let key = h.from + (h.to - h.from) * h.slid;
                    h.slid = (h.slid + glide).min(1.0);
                    let hz = 440.0 * fast_exp2((key + h.bend + curves.pitch(h.age) - 69.0) * (1.0 / 12.0));
                    let step = (hz * tick).min(0.45);
                    let pure = fast_sin(h.turn);
                    let mut x = pure;
                    // Harmonics past what the rate can carry are left out.
                    if second > 0.0 && step < 0.22 {
                        x += second * fast_sin(h.turn * 2.0);
                    }
                    if third > 0.0 && step < 0.15 {
                        x += third * fast_sin(h.turn * 3.0);
                    }
                    h.turn = wrapped(h.turn + step);
                    x *= even * loud;
                    let driven = if kind < 4 {
                        drive(kind, x, gain, back)
                    } else {
                        h.wait -= 1.0;
                        if h.wait <= 0.0 {
                            h.wait += holds;
                            h.crushed = (x * steps).round() / steps;
                        }
                        h.crushed
                    };
                    x += (driven - x) * dirty;
                    if !open {
                        x = h.tone.run(0, x).low;
                    }
                    x += pure * loud * p[SUB];
                    let white = self.noise.white();
                    if h.knock > 1e-4 && level > 0.0 {
                        x += Self::knock(knock_kind, h, knock_step, white) * h.knock * level;
                        h.knock *= knocks;
                    }
                    if h.air > 1e-4 && breath > 0.0 {
                        x += h.airs.run(0, white).band * h.air * breath;
                        h.air *= airs;
                    }
                    if h.cut {
                        h.fade *= cuts;
                    } else if !h.held && (p[KEY_UP] >= 0.5 || h.loud >= ends) {
                        h.fade *= lets_go;
                    }
                    h.age += tick;
                    h.loud += tick;
                    let x = x * h.fade;
                    h.side = [0, 1].map(|i| side[i] + (h.side[i] - side[i]) * lifts);
                    *l += x * h.side[0];
                    *r += x * h.side[1];
                }
                let gone = last < 1e-4 && h.loud > curves.attack;
                if h.fade < 1e-4 || gone && h.knock.min(level) < 1e-4 && h.air.min(breath) < 1e-4 {
                    h.on = false;
                }
            }
            self.quiet = if rang { 0 } else { self.quiet + n };
            let [l, r] = &mut bus;
            if !self.weight.passes() {
                self.weight.process(&mut l[..n], &mut r[..n]);
            }
            if p[LOW_CUT] > 0.0 {
                self.low_cut.process(&mut l[..n], &mut r[..n]);
            }
            // Narrow, they are kept up with, so that turned wide again they start with what sounds now.
            for (l, r) in l[..n].iter_mut().zip(r.iter_mut()) {
                // What goes to one side is taken from the other: heard in mono, nothing changed.
                let mid = (*l + *r) * 0.5;
                self.under += (mid - self.under) * shut;
                let far = self.late.read(0, late);
                self.late.write(mid - self.under, 0.0);
                *l += far * p[WIDTH];
                *r -= far * p[WIDTH];
            }
            for i in 0..n {
                left[i] += l[i] * volume;
                right[i] += r[i] * volume;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;
    /// Nothing but the body, at its key and held up.
    const BARE: [(usize, f32); 8] = [
        (DROP, 0.0),
        (SNAP, 0.0),
        (KNOCK_LEVEL, 0.0),
        (DRIVEN, 0.0),
        (LOW_CUT, 0.0),
        (SUSTAIN, 1.0),
        (VOLUME, 0.0),
        (VELOCITY, 0.0),
    ];

    fn boom(knobs: &[(usize, f32)]) -> Boom {
        let mut b = Boom::new(RATE);
        knobs.iter().for_each(|&(i, v)| b.set(i, v));
        b
    }

    fn bare(more: &[(usize, f32)]) -> Boom {
        boom(&[&BARE[..], more].concat())
    }

    fn render(b: &mut Boom, frames: usize) -> [Vec<f32>; 2] {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                b.render(l, r);
            }
        });
        [l, r]
    }

    /// The pitch as a key, from the first rising zero crossing to the last.
    fn key_of(x: &[f32]) -> f32 {
        let ups: Vec<f32> = x
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[0] <= 0.0 && w[1] > 0.0)
            .map(|(i, w)| i as f32 - w[0] / (w[1] - w[0]))
            .collect();
        let hz = (ups.len() - 1) as f32 * RATE / (ups[ups.len() - 1] - ups[0]);
        69.0 + 12.0 * (hz / 440.0).log2()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    /// The biggest step from one frame to the next.
    fn jump(x: &[f32]) -> f32 {
        x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_step_and_a_bass_line_both_play_low_and_in_tune() {
        for (key, sounds) in [(60, 36.0), (36, 36.0), (41, 41.0), (28, 28.0), (47, 47.0), (48, 36.0), (67, 43.0)] {
            let mut b = bare(&[]);
            b.note_on(key, 1.0);
            let [l, _] = render(&mut b, 48_000);
            assert!((key_of(&l[4800..]) - sounds).abs() < 0.05, "{key} sounds {}", key_of(&l[4800..]));
        }
        let mut b = bare(&[(UNDER, 127.0)]);
        b.note_on(60, 1.0);
        let [l, _] = render(&mut b, 24_000);
        assert!((key_of(&l[4800..]) - 60.0).abs() < 0.05, "with nothing to stay under, its own pitch");
        let mut b = bare(&[(TRACK, 0.0), (PITCH, 40.0)]);
        b.note_on(72, 1.0);
        let [l, _] = render(&mut b, 24_000);
        assert!((key_of(&l[4800..]) - 40.0).abs() < 0.05, "one pitch on every key");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn notes_over_each_other_slide_an_octave_and_back_without_a_click() {
        let mut b = bare(&[(GLIDE, 0.2)]);
        b.note_on(36, 1.0);
        let [first, _] = render(&mut b, 24_000);
        b.note_on(48, 1.0);
        let [on, _] = render(&mut b, 24_000);
        assert!((key_of(&on[12_000..]) - 48.0).abs() < 0.05, "up past what a struck key stays under");
        assert!(key_of(&on[..1900]) < 46.0, "on its way at first: {}", key_of(&on[..1900]));
        b.note_off(48);
        let [back, _] = render(&mut b, 24_000);
        assert!((key_of(&back[12_000..]) - 36.0).abs() < 0.05, "back to the key still held");
        let all = [first, on, back].concat();
        assert!(jump(&all) < 0.03, "{}", jump(&all));
        assert_eq!(b.hits.iter().filter(|h| h.on).count(), 1);
        b.note_off(36);
        render(&mut b, 48_000);
        assert!(b.idle(), "it lets go");

        let mut b = bare(&[(OVER, 2.0)]);
        b.note_on(36, 1.0);
        render(&mut b, 2400);
        b.note_on(43, 1.0);
        let [struck, _] = render(&mut b, 24_000);
        assert!((key_of(&struck[4800..]) - 43.0).abs() < 0.05);
        assert_eq!(b.hits.iter().filter(|h| h.on).count(), 1, "the one before is cut short");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_sounding_note_goes_along_with_its_pitch_knob() {
        let mut b = bare(&[]);
        b.note_on(36, 1.0);
        render(&mut b, 4800);
        b.set(PITCH, 55.0);
        assert!((key_of(&render(&mut b, 24_000)[0]) - 31.0).abs() < 0.05);
        b.set(TRACK, 0.5);
        assert!((key_of(&render(&mut b, 24_000)[0]) - 43.0).abs() < 0.05, "twelve of the twenty four under middle C");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_beater_swings_both_ways() {
        let knock = [(SUSTAIN, 0.0), (HOLD, 0.0), (DECAY, 0.05), (KNOCK, 1.0), (KNOCK_LEVEL, 1.0), (KNOCK_TIME, 0.5)];
        let mut b = bare(&[&knock[..], &[(KNOCK_PITCH, 81.0)]].concat());
        b.note_on(36, 1.0);
        let [l, _] = render(&mut b, 9600);
        let mean = l[2400..].iter().sum::<f32>() / 7200.0;
        assert!(mean.abs() < 0.02 * peak(&l[2400..]).max(0.1), "{mean} of {}", peak(&l[2400..]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_slide_can_swell_again() {
        let after = |over: f32| {
            let mut b = bare(&[(SUSTAIN, 0.0), (DECAY, 0.45), (HOLD, 0.0), (OVER, over)]);
            b.note_on(36, 1.0);
            let [a, _] = render(&mut b, 24_000);
            b.note_on(43, 1.0);
            let [z, _] = render(&mut b, 9600);
            assert!(jump(&[a, z.clone()].concat()) < 0.03);
            peak(&z)
        };
        let (on, again) = (after(0.0), after(1.0));
        assert!(again > 0.8 && on < 0.5 * again, "{on} {again}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_note_slid_to_has_its_own_loudness_tune_and_place() {
        let mut b = bare(&[(VELOCITY, 1.0)]);
        b.note_on(36, 0.3);
        b.expression(36, 0.5, 0.0, 0.0);
        b.pan(36, -1.0);
        let [l, r] = render(&mut b, 24_000);
        assert!((key_of(&l[12_000..]) - 36.5).abs() < 0.05 && peak(&r) == 0.0);
        b.note_on(43, 0.9);
        let [l2, r2] = render(&mut b, 24_000);
        assert!((key_of(&l2[12_000..]) - 43.0).abs() < 0.05, "in tune: {}", key_of(&l2[12_000..]));
        assert!((peak(&l2[12_000..]) - peak(&r2[12_000..])).abs() < 1e-3, "in the middle");
        assert!(peak(&l2[12_000..]) > 2.5 * peak(&l[12_000..]), "as hard as it was played");
        // A slide to another bent note leaves from where the pitch is.
        b.note_on(48, 0.9);
        b.expression(48, 2.0, 0.0, 0.0);
        let there = b.hits[b.now];
        assert!((there.from + there.bend - 43.0).abs() < 1e-4 && there.to + there.bend == 50.0);
        b.note_off(48);
        render(&mut b, 24_000);
        // Let go, the key still held is as it was before.
        b.note_off(43);
        let [l3, r3] = render(&mut b, 24_000);
        assert!((key_of(&l3[12_000..]) - 36.5).abs() < 0.05 && peak(&r3[12_000..]) < 1e-3);
        assert!((peak(&l3[12_000..]) / peak(&l[12_000..]) - 1.0).abs() < 0.02);
        assert!(jump(&[l, l2, l3].concat()) < 0.03 && jump(&[r, r2, r3].concat()) < 0.03, "none of it clicks");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn it_sounds_as_its_curves_are_drawn() {
        let knobs = [(SUSTAIN, 0.0), (HOLD, 0.2), (DECAY, 0.45), (DECAY_CURVE, -0.5), (DROP, 24.0), (DROP_TIME, 0.3)];
        let mut b = bare(&knobs);
        let curves = Curves::new(|i| b.p[i]);
        b.note_on(36, 1.0);
        let [l, _] = render(&mut b, 60_000);
        for at in [0.4, 0.5, 0.6, 0.8] {
            let from = (at * RATE) as usize;
            let heard = peak(&l[from..from + 800]);
            let drawn = curves.level(at + 800.0 / RATE)..=curves.level(at) + 1e-3;
            assert!(drawn.contains(&heard), "{at}: {heard} of {drawn:?}");
        }
        assert_eq!(curves.level(curves.falls_until()), 0.0);
        assert!(b.idle(), "over when the curve is");
        // Halfway through the drop, between where the curve is at either end of what is listened to.
        let from = 0.05;
        let heard = key_of(&l[(from * RATE) as usize..((from + 0.05) * RATE) as usize]) - 36.0;
        assert!((curves.pitch(from + 0.05)..curves.pitch(from)).contains(&heard), "{heard}");
        // Straight, bowed and sharp all start at the top and end at nothing.
        for c in [-1.0, -0.5, 0.0, 1.0] {
            assert!((fall(1e-6, c) - 1.0).abs() < 1e-2 && fall(0.999_99, c) < 1e-2, "{c}");
            assert!((1..100).all(|i| fall(i as f32 * 0.01, c) >= fall(i as f32 * 0.01 + 0.01, c)));
        }
        assert!(fall(0.5, 1.0) < fall(0.5, 0.0) && fall(0.5, 0.0) < 0.5 && fall(0.5, -1.0) > 0.5);
    }

    #[test]
    fn a_note_over_one_still_swelling_goes_on_swelling() {
        let mut b = bare(&[(ATTACK, 0.46), (OVER, 1.0)]);
        b.note_on(36, 1.0);
        render(&mut b, 4800);
        b.note_on(43, 1.0);
        let [l, _] = render(&mut b, 4800);
        assert!(peak(&l) < 0.5, "a fifth of the way up in a fifth of a second: {}", peak(&l));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_one_shot_rings_on_and_a_held_one_stops_with_its_key() {
        let left = |up: f32| {
            let mut b = bare(&[(SUSTAIN, 0.0), (DECAY, 0.5), (KEY_UP, up), (RELEASE, 0.1)]);
            b.note_on(36, 1.0);
            render(&mut b, 2400);
            b.note_off(36);
            render(&mut b, 4800);
            peak(&render(&mut b, 4800)[0])
        };
        assert!(left(0.0) > 0.3 && left(1.0) < 1e-3, "{} {}", left(0.0), left(1.0));
        // One that rings on still ends when a key let go leaves it on its sustain.
        let mut b = bare(&[(KEY_UP, 0.0), (DECAY, 0.2)]);
        b.note_on(36, 1.0);
        render(&mut b, 24_000);
        assert!(!b.idle());
        b.note_off(36);
        render(&mut b, 48_000);
        assert!(b.idle());
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn width_is_gone_in_mono_and_leaves_the_sub_in_the_middle() {
        let play = |width: f32| {
            let mut b = boom(&[(WIDTH, width), (DRIVEN, 0.8), (THIRD, 0.5), (SUSTAIN, 1.0)]);
            b.note_on(36, 1.0);
            render(&mut b, 9600)
        };
        let ([a, b], [l, r]) = (play(0.0), play(1.0));
        assert_eq!(a, b);
        assert!(l.iter().zip(&r).any(|(l, r)| (l - r).abs() > 0.1), "wide");
        assert!(a.iter().zip(l.iter().zip(&r)).all(|(a, (l, r))| (a - (l + r) * 0.5).abs() < 1e-4), "the same in mono");
        // Turned up while it sounds, it starts with what sounds then.
        let mut b = boom(&[(WIDTH, 1.0), (DRIVEN, 0.8), (THIRD, 0.5), (SUSTAIN, 1.0)]);
        b.note_on(36, 1.0);
        render(&mut b, 4800);
        b.set(WIDTH, 0.0);
        render(&mut b, 4801);
        b.set(WIDTH, 1.0);
        let mut same = boom(&[(WIDTH, 1.0), (DRIVEN, 0.8), (THIRD, 0.5), (SUSTAIN, 1.0)]);
        same.note_on(36, 1.0);
        render(&mut same, 9601);
        assert_eq!(render(&mut b, 960), render(&mut same, 960));
        // A clean low tone has next to nothing to widen.
        let mut b = bare(&[(WIDTH, 1.0)]);
        b.note_on(28, 1.0);
        let [l, r] = render(&mut b, 24_000);
        let side: Vec<f32> = l[4800..].iter().zip(&r[4800..]).map(|(l, r)| (l - r) * 0.5).collect();
        assert!(peak(&side) < 0.35 * peak(&l), "{}", peak(&side));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_and_every_kind_is_heard() {
        let on = [
            (AIR, 0.6),
            (SUB, 0.3),
            (SECOND, 0.3),
            (THIRD, 0.3),
            (WIDTH, 0.5),
            (SUSTAIN, 0.3),
            (TONE, 100.0),
            (DECAY, 0.35),
            (KNOCK_LEVEL, 0.7),
        ];
        let play = |more: &[(usize, f32)]| {
            let mut b = boom(&[&on[..], more].concat());
            let mut x = Vec::new();
            b.note_on(62, 0.6);
            x.extend(render(&mut b, 4800));
            b.note_on(50, 0.9);
            x.extend(render(&mut b, 4800));
            b.note_off(50);
            b.note_off(62);
            x.extend(render(&mut b, 4800));
            x.concat()
        };
        let plain = play(&[]);
        for (i, d) in PARAMS.iter().enumerate() {
            let heard = [d.min, d.max].into_iter().any(|v| {
                let x = play(&[(i, v)]);
                assert!(x.iter().all(|v| v.is_finite()), "{}", d.name);
                x.iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3)
            });
            assert!(heard, "{} does nothing", d.name);
        }
        for (knob, kinds) in [(KNOCK, KNOCKS.len()), (DRIVE, DRIVES.len())] {
            let all: Vec<_> = (0..kinds).map(|k| play(&[(knob, k as f32), (DRIVEN, 0.5)])).collect();
            assert!((1..kinds).all(|k| all[k] != all[k - 1]), "{}", PARAMS[knob].name);
        }
        assert_eq!(GROUPS.iter().map(|g| g.count).sum::<usize>(), KNOBS.len());
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn no_setting_runs_away_and_every_hit_ends() {
        for end in [0.0, 1.0] {
            for kind in 0..DRIVES.len() {
                for over in 0..OVERS.len() {
                    let mut all: Vec<_> = (0..VOLUME).map(|i| (i, PARAMS[i].from_unit(end))).collect();
                    all.extend([(DRIVE, kind as f32), (OVER, over as f32), (DECAY, 0.4), (HOLD, 0.2)]);
                    let mut b = boom(&all);
                    for key in [0, 60, 127, 60, 24, 24] {
                        b.note_on(key, 1.0);
                        let [l, r] = render(&mut b, 2400);
                        let loud = peak(&l).max(peak(&r));
                        assert!(loud < 12.0, "{end} {kind} {over} {key}: {loud}");
                    }
                    b.all_off();
                    render(&mut b, 48_000 * 24);
                    assert!(b.idle(), "{end} {kind} {over}");
                }
            }
        }
    }
}
