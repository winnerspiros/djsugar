//! A piano worked out from its strings: every partial rings at a stiff string's pitch and falls away at its own rate, a
//! second string a hair off makes the tone beat and linger, a soft hammer reaches less of them, and the top keys have
//! no dampers. A grand, an upright or an old upright out of tune with itself.

use std::f32::consts::{PI, TAU};

use super::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use super::{Instrument, pick_voice};
use crate::dsp::{Bite, Noise, db_to_gain, key_to_hz};
use crate::param::Desc;

const MODELS: [&str; 3] = ["Grand", "Upright", "Honky-tonk"];

pub const MODEL: usize = 0;
pub const HARD: usize = 1;
pub const BRIGHT: usize = 2;
pub const DECAY: usize = 3;
pub const RELEASE: usize = 4;
pub const DETUNE: usize = 5;
pub const STIFF: usize = 6;
pub const KNOCK: usize = 7;
pub const PLACE: usize = 8;
pub const WIDTH: usize = 9;
pub const PEDAL: usize = 10;
pub const TUNE: usize = 11;
pub const VELOCITY: usize = 12;
pub const VOLUME: usize = 13;

pub const KNOBS: [Knob; 14] = [
    choice("Model", &MODELS, 0),
    knob("Hammer hardness", 0.0, 1.0, 0.6, Shown::Percent),
    knob("Brightness", 0.0, 1.0, 0.5, Shown::Percent),
    knob("Decay", 0.0, 1.0, 0.5, Shown::Percent),
    knob("Release", 0.0, 1.0, 0.25, Shown::Time),
    knob("Strings apart", 0.0, 1.0, 0.25, Shown::Percent),
    knob("Stiffness", 0.0, 1.0, 0.5, Shown::Percent),
    knob("Hammer knock", 0.0, 1.0, 0.3, Shown::Percent),
    knob("Where it is hit", 0.05, 0.25, 0.125, Shown::Percent),
    knob("Width", 0.0, 1.0, 0.6, Shown::Percent),
    choice("Pedal", &["Up", "Down"], 0),
    knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
    knob("Velocity", 0.0, 1.0, 0.85, Shown::Percent),
    knob("Volume", -60.0, 6.0, -6.0, Shown::Decibels),
];
pub const PARAMS: [Desc; KNOBS.len()] = descs(&KNOBS);
pub const GROUPS: [Group; 3] = groups([("Strings", 7), ("Hammer and room", 4), ("Voice", 3)]);

/// How an instrument is built: how long it rings beside a grand, how stiff its strings are, how far apart a
/// note's strings are tuned, how loud the hammer knocks, and octaves its felt takes off the top.
struct Make {
    rings: f32,
    stiff: f32,
    apart: f32,
    knock: f32,
    felt: f32,
}

const MAKES: [Make; MODELS.len()] = [
    Make { rings: 1.0, stiff: 1.0, apart: 1.0, knock: 1.0, felt: 0.0 },
    Make { rings: 0.6, stiff: 1.6, apart: 1.6, knock: 1.6, felt: -0.4 },
    Make { rings: 0.5, stiff: 1.8, apart: 7.0, knock: 1.5, felt: 0.2 },
];

/// Notes that ring at once; one more waits a moment for the oldest to be stopped.
const VOICES: usize = 24;
/// The partials of a note's first string, and those of them its second string rings too.
const MAIN: usize = 48;
const TWIN: usize = 8;
/// From this key up there are no dampers.
const OPEN: u8 = 91;
/// Frames worked out at a time.
const STEP: usize = 32;
/// Seconds a taken voice has to fall silent.
const CUT: f32 = 0.004;

/// What is left each frame of something gone, to a thousandth, in `seconds`.
fn left_of(seconds: f32, rate: f32) -> f32 {
    0.001f32.powf(1.0 / (seconds.max(1e-4) * rate))
}

/// A number between -1 and 1 that is each key's own.
fn own(key: u8) -> f32 {
    let x = (u32::from(key) + 1).wrapping_mul(0x9E37_79B9).wrapping_mul(0x85EB_CA6B);
    (x >> 8) as f32 / (1u32 << 23) as f32 - 1.0
}

/// Partials as points that turn and shrink a frame at a time: where each is, and its turn.
#[derive(Clone, Copy, Debug)]
struct Ring<const N: usize> {
    re: [f32; N],
    im: [f32; N],
    cos: [f32; N],
    sin: [f32; N],
    /// How many of them sound.
    count: usize,
}

impl<const N: usize> Default for Ring<N> {
    fn default() -> Self {
        Self { re: [0.0; N], im: [0.0; N], cos: [0.0; N], sin: [0.0; N], count: 0 }
    }
}

impl<const N: usize> Ring<N> {
    /// One frame on: all of them added up. Eight at a time, so the processor turns them side by side; the few
    /// past `count` that come along are too faint to hear or stand still.
    #[inline]
    fn run(&mut self) -> f32 {
        let n = self.count.next_multiple_of(8).min(N);
        let ((re, _), (im, _)) = (self.re[..n].as_chunks_mut::<8>(), self.im[..n].as_chunks_mut::<8>());
        let ((cos, _), (sin, _)) = (self.cos[..n].as_chunks::<8>(), self.sin[..n].as_chunks::<8>());
        let mut sum = [0.0f32; 8];
        for ((re, im), (cos, sin)) in re.iter_mut().zip(im).zip(cos.iter().zip(sin)) {
            for k in 0..8 {
                let (a, b) = (re[k], im[k]);
                re[k] = a * cos[k] - b * sin[k];
                im[k] = a * sin[k] + b * cos[k];
                sum[k] += re[k];
            }
        }
        sum.iter().sum()
    }

    /// Partial `i` set to `hz`, falling away in `seconds`.
    fn set(&mut self, i: usize, hz: f32, seconds: f32, rate: f32) {
        let keep = left_of(seconds, rate);
        let (s, c) = (TAU * hz / rate).sin_cos();
        (self.cos[i], self.sin[i]) = (keep * c, keep * s);
    }
}

/// A note that waits a moment for its voice, with all it was given meanwhile.
#[derive(Clone, Copy, Debug, Default)]
struct Next {
    key: u8,
    velocity: f32,
    held: bool,
    pan: f32,
    bend: f32,
    slide: f32,
    pressure: f32,
    hurry: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Voice {
    key: u8,
    on: bool,
    held: bool,
    /// Damped whatever the pedal and the key: the music stopped.
    hushed: bool,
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
    /// Where it stands and how bright it is as last heard: another note on the same strings eases from there.
    side: Option<[f32; 2]>,
    bright: f32,
    main: Ring<MAIN>,
    twin: Ring<TWIN>,
    /// Falls once the damper is on the strings, or while a taken voice is stopped.
    level: f32,
    cut: bool,
    /// The note waiting for this voice to fall silent.
    next: Option<Next>,
    knock: f32,
    dull: f32,
    noise: Noise,
    peak: f32,
}

#[derive(Debug)]
pub struct Piano {
    rate: f32,
    p: [f32; KNOBS.len()],
    voices: Vec<Voice>,
    count: u64,
}

impl Piano {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: PARAMS.map(|d| d.default), voices: vec![Voice::default(); VOICES], count: 0 }
    }

    /// The held note on `key` that waits for its voice.
    fn waiting(&mut self, key: u8) -> impl Iterator<Item = &mut Next> {
        self.voices.iter_mut().filter_map(|v| v.next.as_mut()).filter(move |n| n.key == key && n.held)
    }

    fn make(p: &[f32; KNOBS.len()]) -> &'static Make {
        &MAKES[(p[MODEL].round() as usize).min(MAKES.len() - 1)]
    }

    /// Each partial's pitch on its stiff string, as a share of the first's.
    fn partial(p: &[f32; KNOBS.len()], key: u8, n: usize) -> f32 {
        // Stiffest at the top, and again in the short, thick strings of the bass.
        let stiff = 8e-5 * ((f32::from(key) - 33.0).abs() / 12.0 * 0.85).exp2() * Self::make(p).stiff * 2.0 * p[STIFF];
        let n = n as f32;
        n * ((1.0 + stiff * n * n) / (1.0 + stiff)).sqrt()
    }

    /// The pitch and the falling away of everything a voice rings.
    fn tune(p: &[f32; KNOBS.len()], rate: f32, v: &mut Voice) {
        v.bent = v.bend;
        let make = Self::make(p);
        let hz = key_to_hz(f32::from(v.key) + v.bend + p[TUNE]).clamp(8.0, rate * 0.4);
        // A quarter to four times as long as it is by nature; low notes ring longer.
        let first =
            14.0 * (hz / 55.0).powf(-0.55) * make.rings * (4.0 * p[DECAY] - 2.0).exp2() * (1.0 + 2.0 * v.pressure);
        let apart = (0.5 + 0.5 * own(v.key).abs()) * p[DETUNE] * 6.0 * make.apart;
        for i in 0..MAIN {
            let over = Self::partial(p, v.key, i + 1);
            if hz * over > rate * 0.45 {
                v.main.count = v.main.count.min(i);
                break;
            }
            // Higher partials are gone sooner.
            let seconds = first / (1.0 + 0.1 * (i as f32).powf(1.4));
            v.main.set(i, hz * over, seconds * 0.6, rate);
            if i < TWIN {
                v.twin.set(i, hz * over * (apart / 1200.0).exp2(), seconds * 2.0, rate);
            }
        }
        v.twin.count = v.twin.count.min(v.main.count);
    }

    /// The hammer on the strings of voice `v`: what was ringing rings on under it.
    fn strike(&mut self, i: usize, key: u8, velocity: f32) {
        self.count += 1;
        let (p, rate) = (&self.p, self.rate);
        let make = Self::make(p);
        let v = &mut self.voices[i];
        if !(v.on && v.key == key && !v.cut) {
            *v = Voice::default();
        }
        // What the damper had left of a key struck again is where the strings start from, so the damper lifting
        // is not heard; and the felt takes half of what they were doing, none of it heard at this moment.
        let (was, left) = (v.main.count, v.level);
        if v.on && left < 1.0 {
            let rings = v.main.re.iter_mut().chain(&mut v.main.im).chain(&mut v.twin.re).chain(&mut v.twin.im);
            rings.for_each(|x| *x *= left);
        }
        v.main.im.iter_mut().chain(&mut v.twin.im).for_each(|x| *x *= 0.5);
        let velocity = velocity.clamp(0.0, 1.0);
        v.hushed = false;
        (v.key, v.on, v.held, v.started, v.velocity, v.level) = (key, true, true, self.count, velocity, 1.0);
        (v.bend, v.pan, v.slide, v.pressure, v.hurry) = (0.0, 0.0, 0.0, 0.0, 0.0);
        (v.main.count, v.twin.count) = (MAIN, TWIN);
        Self::tune(p, rate, v);
        let hz = key_to_hz(f32::from(key) + p[TUNE]);
        // The felt lets through less the softer it lands: higher up the keys it is harder and lighter.
        let opens = 2.0 * (p[BRIGHT] - 0.5) + 4.0 * p[HARD] * (velocity - 0.5) + 0.3 + make.felt;
        let top = 700.0 * ((f32::from(key) - 21.0) / 24.0 + opens).exp2();
        let loud = 0.5 * (1.0 - p[VELOCITY] + p[VELOCITY] * velocity * velocity.sqrt());
        let mut last = 0;
        for n in 0..v.main.count {
            let over = Self::partial(p, key, n + 1);
            // A partial that stands still where the hammer lands is hardly set going.
            let place = 0.15 + 0.85 * (PI * (n + 1) as f32 * p[PLACE]).sin().abs();
            let reach = (1.0 + (hz * over / top).powi(2)).powi(-2);
            let a = loud * place * reach / ((n + 1) as f32).powf(0.7);
            if a > loud * 1e-4 {
                last = n + 1;
            }
            v.main.im[n] -= a * 0.8;
            if n < TWIN {
                v.twin.im[n] -= a * 0.2;
            }
        }
        // What is too faint to hear is not worked out.
        v.main.count = last.max(was).max(1);
        v.twin.count = v.twin.count.min(v.main.count);
        v.knock = loud * make.knock;
    }
}

impl Instrument for Piano {
    fn note_on(&mut self, key: u8, velocity: f32) {
        if let Some(i) = self.voices.iter().position(|v| v.on && v.key == key && !v.cut) {
            return self.strike(i, key, velocity);
        }
        // A free voice, or the oldest that was let go, or the oldest of all.
        let free = self.voices.iter().position(|v| !v.on);
        let i = free.unwrap_or_else(|| {
            let let_go = self.voices.iter().any(|v| !v.held);
            pick_voice(self.voices.iter().map(|v| (false, if let_go && v.held { u64::MAX } else { v.started })))
        });
        if free.is_some() {
            return self.strike(i, key, velocity);
        }
        // It is stopped first, and the new note follows in a moment.
        let v = &mut self.voices[i];
        (v.cut, v.next, v.started) = (true, Some(Next { key, velocity, held: true, ..Next::default() }), u64::MAX);
    }

    fn note_off(&mut self, key: u8) {
        for v in &mut self.voices {
            if v.key == key {
                v.held = false;
            }
            if let Some(next) = v.next.as_mut().filter(|n| n.key == key) {
                next.held = false;
            }
        }
    }

    fn all_off(&mut self) {
        for v in &mut self.voices {
            v.held = false;
            if let Some(next) = &mut v.next {
                next.held = false;
            }
        }
    }

    fn quiet(&mut self) {
        for v in &mut self.voices {
            (v.held, v.hushed, v.next) = (false, true, None);
        }
    }

    fn hurry(&mut self, key: u8, by: f32) {
        self.voices.iter_mut().filter(|v| v.key == key && v.held).for_each(|v| v.hurry = by);
        self.waiting(key).for_each(|n| n.hurry = by);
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
        for n in self.waiting(key) {
            (n.bend, n.pressure, n.slide) = (bend, pressure.clamp(0.0, 1.0), slide.clamp(0.0, 1.0));
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        self.voices.iter_mut().filter(|v| v.key == key && v.held).for_each(|v| v.pan = pan.clamp(-1.0, 1.0));
        self.waiting(key).for_each(|n| n.pan = pan.clamp(-1.0, 1.0));
    }

    fn idle(&self) -> bool {
        self.voices.iter().all(|v| !v.on)
    }

    fn voices(&self) -> usize {
        self.voices.iter().filter(|v| v.on).count()
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(d) = PARAMS.get(index) else { return };
        let v = value.clamp(d.min, d.max);
        if v == self.p[index] {
            return;
        }
        self.p[index] = v;
        if [MODEL, DECAY, DETUNE, STIFF, TUNE].contains(&index) {
            for v in self.voices.iter_mut().filter(|v| v.on) {
                Self::tune(&self.p, self.rate, v);
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.idle() {
            return;
        }
        let (p, rate) = (self.p, self.rate);
        let gain = if p[VOLUME] <= -60.0 { 0.0 } else { db_to_gain(p[VOLUME]) };
        let cuts = left_of(CUT, rate);
        let knocks = left_of(0.04, rate);
        let pedal = p[PEDAL] >= 0.5;
        for (left, right) in left.chunks_mut(STEP).zip(right.chunks_mut(STEP)) {
            for v in self.voices.iter_mut().filter(|v| v.on) {
                if v.bend != v.bent {
                    Self::tune(&p, rate, v);
                }
                // The damper: slower on the long strings of the bass, and none at the top.
                let damped = v.hushed || !v.held && !pedal && v.key < OPEN;
                let slow = 1.0 + ((60.0 - f32::from(v.key)) / 30.0).clamp(0.0, 1.5);
                let falls = match (v.cut, damped) {
                    (true, _) => cuts,
                    (false, true) => left_of((seconds(p[RELEASE]) + 0.04) * slow / (1.0 + v.hurry), rate),
                    _ => 1.0,
                };
                // Low keys to the left and high ones to the right, as the player hears them.
                let place = (v.pan + (f32::from(v.key) - 60.0) / 48.0 * p[WIDTH]).clamp(-1.0, 1.0);
                let to = [gain * (1.0 - place).min(1.0), gain * (1.0 + place).min(1.0)];
                let mut side = v.side.unwrap_or(to);
                let ride = [(to[0] - side[0]) / left.len() as f32, (to[1] - side[1]) / left.len() as f32];
                v.bright = if v.side.is_none() { v.slide } else { v.bright + (v.slide - v.bright) * 0.3 };
                v.side = Some(to);
                let bite = Bite::new(v.bright);
                let mut peak = 0.0f32;
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    let strings = v.main.run() + v.twin.run();
                    peak = peak.max(strings.abs());
                    let hiss = v.noise.white();
                    v.dull += (hiss - v.dull) * 0.05;
                    let x = bite.run(strings + v.knock * v.dull * p[KNOCK] * 2.0) * v.level;
                    v.knock *= knocks;
                    v.level *= falls;
                    side = [side[0] + ride[0], side[1] + ride[1]];
                    *l += x * side[0];
                    *r += x * side[1];
                }
                v.peak = v.peak.max(peak) * 0.9;
                if v.level < 1e-4 || (v.peak * v.level < 2e-5 && v.knock < 1e-4) {
                    v.on = false;
                }
            }
            // The notes that waited for a voice to stop.
            while let Some(k) = self.voices.iter().position(|v| !v.on && v.next.is_some()) {
                if let Some(n) = self.voices[k].next.take() {
                    self.strike(k, n.key, n.velocity);
                    let v = &mut self.voices[k];
                    (v.held, v.pan, v.bend, v.slide, v.pressure, v.hurry) =
                        (n.held, n.pan, n.bend, n.slide, n.pressure, n.hurry);
                    // How long it rings is worked out with its pitch.
                    v.bent = f32::NAN;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;
    /// One string a note and no knock, in the middle.
    const BARE: [(usize, f32); 3] = [(DETUNE, 0.0), (KNOCK, 0.0), (WIDTH, 0.0)];

    fn piano(knobs: &[(usize, f32)]) -> Piano {
        let mut x = Piano::new(RATE);
        knobs.iter().for_each(|&(i, v)| x.set(i, v));
        x
    }

    fn render(x: &mut Piano, frames: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                x.render(l, r);
            }
        });
        l
    }

    fn at_hz(x: &[f32], hz: f32) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let hann = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let (s, c) = (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(RATE)).sin_cos();
            re += f64::from(*v) * c * hann;
            im += f64::from(*v) * s * hann;
        }
        re.hypot(im) / x.len() as f64
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_model_is_in_tune_rings_down_and_is_damped_but_at_the_top() {
        for (model, name) in MODELS.iter().enumerate() {
            for key in [33u8, 60, 84, 96] {
                let mut x = piano(&[&BARE[..], &[(MODEL, model as f32)]].concat());
                x.note_on(key, 0.8);
                let heard = render(&mut x, 36_000);
                let hz = key_to_hz(f32::from(key));
                let near = (-12..=12).map(|c| (at_hz(&heard[2400..], hz * (c as f32 / 1200.0).exp2()), c));
                let cents: i32 = near.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
                assert!(cents.abs() <= 3, "{name} at {key}: {cents} cents");
                assert!((0.02..1.0).contains(&peak(&heard)), "{name} at {key}: {}", peak(&heard));
                assert!(peak(&heard[30_000..]) < peak(&heard[..6000]), "{name} at {key}");
                x.note_off(key);
                let after = render(&mut x, 48_000);
                assert_eq!(x.idle(), key < OPEN, "{name} at {key}: only the top rings on");
                assert!(key < OPEN || peak(&after[24_000..]) > 1e-4);
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_hard_key_is_brighter_and_a_stiff_string_stretches_its_partials() {
        let play = |velocity: f32, stiff: f32| {
            let mut x = piano(&[&BARE[..], &[(STIFF, stiff)]].concat());
            x.note_on(45, velocity);
            render(&mut x, 24_000)
        };
        let high = |x: &[f32]| (8..12).map(|n| at_hz(x, 110.0 * n as f32)).sum::<f64>() / at_hz(x, 110.0);
        let (soft, hard) = (play(0.2, 0.0), play(1.0, 0.0));
        assert!(high(&hard) > 3.0 * high(&soft), "{} {}", high(&hard), high(&soft));
        assert!(peak(&hard) > 3.0 * peak(&soft));
        // The tenth partial of a stiff string is sharp of ten times the first.
        let stiff = play(1.0, 1.0);
        let over = Piano::partial(&piano(&[(STIFF, 1.0)]).p, 45, 10);
        assert!(over > 10.02 && over < 10.3, "{over}");
        assert!(at_hz(&stiff, 110.0 * over) > 4.0 * at_hz(&stiff, 1100.0));
        assert!(at_hz(&hard, 1100.0) > 4.0 * at_hz(&hard, 110.0 * over));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_pedal_holds_what_is_let_go_and_two_strings_beat() {
        let mut x = piano(&[&BARE[..], &[(PEDAL, 1.0)]].concat());
        x.note_on(60, 0.8);
        render(&mut x, 4800);
        x.note_off(60);
        assert!(peak(&render(&mut x, 24_000)[19_200..]) > 0.01, "it rings on under the pedal");
        x.set(PEDAL, 0.0);
        render(&mut x, 48_000);
        assert!(x.idle(), "and stops when the pedal comes up");
        // Stopping the music lifts it, and a top key's note ends too; the next note is held as before.
        let mut x = piano(&[&BARE[..], &[(PEDAL, 1.0)]].concat());
        [60, 100].iter().for_each(|&k| x.note_on(k, 0.8));
        render(&mut x, 4800);
        x.all_off();
        render(&mut x, 48_000);
        assert!(!x.idle(), "round a loop the pedal stays down");
        x.quiet();
        render(&mut x, 48_000);
        assert!(x.idle());
        x.note_on(60, 0.8);
        x.note_off(60);
        assert!(peak(&render(&mut x, 24_000)[19_200..]) > 0.01);
        // Apart, the strings swell and sink: the loudness of the first partial is no longer one slope.
        let swell = |apart: f32| {
            let mut x = piano(&[&BARE[..], &[(DETUNE, apart), (MODEL, 2.0)]].concat());
            x.note_on(57, 0.8);
            let heard = render(&mut x, 96_000);
            let loud: Vec<f64> = heard.chunks(4800).map(|c| at_hz(c, 220.0)).collect();
            loud.windows(2).filter(|w| w[1] > w[0] * 1.02).count()
        };
        assert_eq!(swell(0.0), 0);
        assert!(swell(1.0) >= 2, "{}", swell(1.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_is_heard() {
        let play = |knobs: &[(usize, f32)]| {
            let mut x = piano(knobs);
            x.note_on(67, 0.6);
            let mut heard = render(&mut x, 9600);
            x.note_off(67);
            heard.extend(render(&mut x, 4800));
            heard
        };
        let plain = play(&[]);
        for (i, d) in PARAMS.iter().enumerate() {
            let turned = play(&[(i, if d.default == d.max { d.min } else { d.max })]);
            assert!(turned.iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3), "{}", d.name);
        }
        assert_eq!(GROUPS.iter().map(|g| g.count).sum::<usize>(), KNOBS.len());
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_taken_voice_is_stopped_before_the_new_note_and_nothing_clicks_or_runs_away() {
        let jump = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        let mut x = piano(&BARE);
        (0..VOICES as u8).for_each(|k| x.note_on(30 + k, 0.4));
        let before = render(&mut x, 4800);
        x.note_on(90, 0.4);
        let after = render(&mut x, 960);
        assert!(jump(&[&before[4799..], &after[..]].concat()) < 1.5 * jump(&before[2400..]) + 0.01);
        assert!(x.voices.iter().any(|v| v.on && v.key == 90) && !x.voices.iter().any(|v| v.on && v.key == 30));
        // A key let go and struck again, softly, while its damper is still falling starts from what was left.
        let mut x = piano(&[&BARE[..], &[(RELEASE, 0.57)]].concat());
        x.note_on(45, 1.0);
        render(&mut x, 4800);
        x.note_off(45);
        let falling = render(&mut x, 24_000);
        x.note_on(45, 0.05);
        let again = render(&mut x, 960);
        assert!(peak(&falling[23_000..]) < 0.5 * peak(&falling[..1000]), "the damper was falling");
        assert!(jump(&[&falling[23_999..], &again[..]].concat()) < 3.0 * jump(&falling[23_000..]) + 0.003);
        // The same key again and again adds to what rings and takes no second voice.
        let mut x = piano(&BARE);
        for _ in 0..8 {
            x.note_on(60, 1.0);
            assert!(peak(&render(&mut x, 2400)) < 3.0);
        }
        assert_eq!(x.voices.iter().filter(|v| v.on).count(), 1);
        for (model, name) in MODELS.iter().enumerate() {
            for end in [0.0, 1.0] {
                let all: Vec<_> = (1..VOLUME).map(|i| (i, PARAMS[i].from_unit(end))).collect();
                let mut x = piano(&[&[(MODEL, model as f32)], &all[..]].concat());
                for key in [0, 21, 60, 108, 127] {
                    x.note_on(key, 1.0);
                    let heard = render(&mut x, 9600);
                    assert!(heard.iter().all(|v| v.abs() < 4.0), "{name} {end} {key}: {}", peak(&heard));
                }
            }
        }
    }
}
