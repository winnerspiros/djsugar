//! An electric piano: a tine, a reed or a string in front of a pickup, which hears its swing bent, more the harder the
//! key is hit: a soft note is round, a hard one barks and the bark dies first. A bell rings over the tine's start, a
//! knock comes from the key, and the amplifier adds tremolo, chorus and dirt.

use super::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use super::{Instrument, VOICES, pick_voice};
use crate::dsp::{Bite, Noise, coef, db_to_gain, fast_sin, fast_tanh, key_to_hz, wrapped};
use crate::param::Desc;

const MODELS: [&str; 3] = ["Tines", "Reeds", "Clavinet"];

pub const MODEL: usize = 0;
pub const BARK: usize = 1;
pub const LEAN: usize = 2;
pub const BELL: usize = 3;
pub const HARD: usize = 4;
pub const DECAY: usize = 5;
pub const RELEASE: usize = 6;
pub const KNOCK: usize = 7;
pub const AGE: usize = 8;
pub const TREMOLO: usize = 9;
pub const TREMOLO_RATE: usize = 10;
pub const WIDTH: usize = 11;
pub const CHORUS: usize = 12;
pub const DRIVE: usize = 13;
pub const TREBLE: usize = 14;
pub const TUNE: usize = 15;
pub const VELOCITY: usize = 16;
pub const VOLUME: usize = 17;

pub const KNOBS: [Knob; 18] = [
    choice("Model", &MODELS, 0),
    knob("Bark", 0.0, 1.0, 0.45, Shown::Percent),
    knob("Pickup off centre", 0.0, 1.0, 0.3, Shown::Percent),
    knob("Bell", 0.0, 1.0, 0.4, Shown::Percent),
    knob("Hardness", 0.0, 1.0, 0.7, Shown::Percent),
    knob("Decay", 0.0, 1.0, 0.5, Shown::Percent),
    knob("Release", 0.0, 1.0, 0.25, Shown::Time),
    knob("Key knock", 0.0, 1.0, 0.2, Shown::Percent),
    knob("Age", 0.0, 1.0, 0.15, Shown::Percent),
    knob("Tremolo", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Tremolo rate", -1.0, 4.0, 2.3, Shown::Rate),
    knob("Tremolo width", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Chorus", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Drive", 0.0, 1.0, 0.1, Shown::Percent),
    knob("Treble", -1.0, 1.0, 0.0, Shown::Percent),
    knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
    knob("Velocity", 0.0, 1.0, 0.8, Shown::Percent),
    knob("Volume", -60.0, 6.0, -12.0, Shown::Decibels),
];
pub const PARAMS: [Desc; KNOBS.len()] = descs(&KNOBS);
pub const GROUPS: [Group; 3] = groups([("Keys", 9), ("Amplifier", 6), ("Voice", 3)]);

/// What swings in front of the pickup: the seconds it rings at middle C, how far its wave leans from a sine and
/// how much of the octave it has, the bell's pitch over the note and its seconds, and how hard and how far off
/// centre the pickup hears it.
struct Make {
    seconds: f32,
    twist: f32,
    octave: f32,
    bell: f32,
    ring: f32,
    push: f32,
    lean: f32,
}

const MAKES: [Make; MODELS.len()] = [
    Make { seconds: 8.0, twist: 0.0, octave: 0.0, bell: 7.11, ring: 0.5, push: 1.0, lean: 1.0 },
    Make { seconds: 3.5, twist: 0.12, octave: 0.3, bell: 6.27, ring: 0.08, push: 1.8, lean: 1.6 },
    Make { seconds: 2.2, twist: 0.3, octave: 0.15, bell: 4.0, ring: 0.05, push: 2.2, lean: 0.6 },
];

/// Seconds the hammer takes to set a tine going.
const STRIKE: f32 = 0.0015;
/// Frames worked out at a time.
const STEP: usize = 32;
/// The chorus's two voices: seconds behind, seconds of sway, turns a second.
const BEHIND: f32 = 0.007;
const SWAY: f32 = 0.0025;
const SWAYS: f32 = 0.55;

#[derive(Clone, Copy, Debug, Default)]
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
    /// Where it stands and how bright it is as last heard: another note on the same strings eases from there.
    side: Option<[f32; 2]>,
    bright: f32,
    /// Where the note and its bell are in their turns, and how far each goes a frame.
    turn: f32,
    step: f32,
    bell_turn: f32,
    bell_step: f32,
    /// How far it swings, and what the hammer still adds each frame.
    level: f32,
    rise: f32,
    rising: u32,
    bell: f32,
    knock: f32,
    dull: f32,
    /// What it loses a frame, held; its bell's loss; how hard the pickup hears it.
    keeps: f32,
    bell_keeps: f32,
    push: f32,
    noise: Noise,
}

#[derive(Debug)]
pub struct Epiano {
    rate: f32,
    p: [f32; KNOBS.len()],
    voices: [Voice; VOICES],
    count: u64,
    tremolo: f32,
    /// The amplifier's tone: the low part of each side.
    low: [f32; 2],
    /// The chorus's line and where it is written and swayed.
    line: Vec<f32>,
    at: usize,
    sway: f32,
    /// Frames since a voice sounded.
    quiet: usize,
}

/// What is left each frame of something gone, to a thousandth, in `seconds`.
fn left_of(seconds: f32, rate: f32) -> f32 {
    0.001f32.powf(1.0 / (seconds.max(1e-4) * rate))
}

/// A number between -1 and 1 that is each key's own.
fn own(key: u8, salt: u32) -> f32 {
    let x = (u32::from(key) + 1).wrapping_mul(0x9E37_79B9).wrapping_add(salt).wrapping_mul(0x85EB_CA6B);
    (x >> 8) as f32 / (1u32 << 23) as f32 - 1.0
}

impl Epiano {
    pub fn new(rate: f32) -> Self {
        let line = vec![0.0; (((BEHIND + SWAY) * rate) as usize + 4).next_power_of_two()];
        let quiet = line.len();
        Self {
            rate,
            p: PARAMS.map(|d| d.default),
            voices: [Voice::default(); VOICES],
            count: 0,
            tremolo: 0.0,
            low: [0.0; 2],
            line,
            at: 0,
            sway: 0.0,
            quiet,
        }
    }

    /// The pitch a voice sounds and what follows from it.
    fn tune(p: &[f32; KNOBS.len()], rate: f32, v: &mut Voice) {
        v.bent = v.bend;
        let make = &MAKES[(p[MODEL].round() as usize).min(MAKES.len() - 1)];
        // No two tines are filed alike.
        let off = own(v.key, 1) * p[AGE] * 0.08;
        let hz = key_to_hz(f32::from(v.key) + v.bend + p[TUNE] + off).clamp(8.0, rate * 0.2);
        v.step = hz / rate;
        let bell = hz * make.bell;
        v.bell_step = if bell < rate * 0.4 { bell / rate } else { 0.0 };
        // A quarter to four times as long as it is by nature; low notes ring longer.
        let longer = (4.0 * p[DECAY] - 2.0).exp2() * (262.0 / hz).powf(0.6) * (1.0 + 2.0 * v.pressure);
        v.keeps = left_of(make.seconds * longer, rate);
        v.bell_keeps = left_of(make.ring * longer.sqrt(), rate);
        // A harder hit swings further past the pickup; high notes have less room for what that adds.
        let hit = 1.0 - p[HARD] + p[HARD] * (0.4 + 1.2 * v.velocity);
        let room = (1.3 - (f32::from(v.key) - 36.0) / 72.0).clamp(0.35, 1.2);
        v.push = (0.3 + 3.0 * p[BARK] * p[BARK]) * make.push * hit * room;
    }
}

impl Instrument for Epiano {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.count += 1;
        // A key struck again strikes the tine that is already swinging.
        let again = self.voices.iter().position(|v| v.on && v.key == key);
        let i = again.unwrap_or_else(|| pick_voice(self.voices.iter().map(|v| (!v.on, v.started))));
        let p = &self.p;
        let v = &mut self.voices[i];
        if !v.on {
            *v = Voice::default();
        }
        let velocity = velocity.clamp(0.0, 1.0);
        let to = (1.0 - p[VELOCITY] + p[VELOCITY] * velocity) * (1.0 + own(key, 2) * p[AGE] * 0.2);
        let frames = (STRIKE * self.rate).max(1.0);
        (v.key, v.on, v.held, v.started, v.velocity) = (key, true, true, self.count, velocity);
        (v.bend, v.pan, v.slide, v.pressure, v.hurry) = (0.0, 0.0, 0.0, 0.0, 0.0);
        (v.rise, v.rising) = ((to - v.level) / frames, frames as u32);
        v.bell = p[BELL] * 0.5 * to * (0.3 + 0.7 * velocity);
        v.knock = to;
        Self::tune(p, self.rate, v);
        self.quiet = 0;
    }

    fn note_off(&mut self, key: u8) {
        self.voices.iter_mut().filter(|v| v.key == key).for_each(|v| v.held = false);
    }

    fn all_off(&mut self) {
        self.voices.iter_mut().for_each(|v| v.held = false);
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
        self.quiet >= self.line.len()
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
        if [MODEL, BARK, HARD, DECAY, AGE, TUNE].contains(&index) {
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
        let make = &MAKES[(p[MODEL].round() as usize).min(MAKES.len() - 1)];
        let gain = if p[VOLUME] <= -60.0 { 0.0 } else { db_to_gain(p[VOLUME]) };
        let lets_go = left_of(seconds(p[RELEASE]) + 0.03, rate);
        let knocks = left_of(0.03, rate);
        let lean = p[LEAN] * 0.8 * make.lean;
        let leant = fast_tanh(lean);
        let plain = make.twist == 0.0 && make.octave == 0.0;
        let drive = db_to_gain(p[DRIVE] * 24.0);
        let back = drive.powf(-0.6);
        let lows = coef(1000.0 / (std::f32::consts::TAU * 1200.0), rate);
        let treble = if p[TREBLE] > 0.0 { p[TREBLE] * 1.5 } else { p[TREBLE] };
        let chorus = p[CHORUS];
        let mask = self.line.len() - 1;
        for (left, right) in left.chunks_mut(STEP).zip(right.chunks_mut(STEP)) {
            let n = left.len();
            let mut all = [[0.0f32; STEP]; 2];
            let mut sounds = false;
            for v in self.voices.iter_mut().filter(|v| v.on) {
                sounds = true;
                if v.bend != v.bent {
                    Self::tune(&p, rate, v);
                }
                let lets_go = if v.hurry == 0.0 { lets_go } else { lets_go.powf(1.0 + v.hurry) };
                v.bright = if v.side.is_none() { v.slide } else { v.bright + (v.slide - v.bright) * 0.3 };
                let bite = Bite::new(v.bright);
                let (keeps, bell_keeps) = if v.held { (v.keeps, v.bell_keeps) } else { (lets_go, lets_go) };
                let inv = v.push.sqrt().recip();
                let to = [(1.0 - v.pan).min(1.0), (1.0 + v.pan).min(1.0)];
                let mut side = v.side.replace(to).unwrap_or(to);
                let ride = [(to[0] - side[0]) / n as f32, (to[1] - side[1]) / n as f32];
                // The bell and the knock are over long before the note: what is not heard is not worked out.
                let (ringing, knocking) = (v.bell > 1e-5 && v.bell_step > 0.0, v.knock * p[KNOCK] > 1e-5);
                if !ringing {
                    v.bell = 0.0;
                }
                if !knocking {
                    v.knock = 0.0;
                }
                for i in 0..n {
                    side = [side[0] + ride[0], side[1] + ride[1]];
                    if v.rising > 0 {
                        v.level += v.rise;
                        v.rising -= 1;
                    } else {
                        v.level *= keeps;
                    }
                    let wave = if plain {
                        fast_sin(v.turn)
                    } else {
                        fast_sin(v.turn + make.twist * fast_sin(v.turn)) + make.octave * fast_sin(2.0 * v.turn)
                    };
                    let mut swing = v.level * wave;
                    v.turn = wrapped(v.turn + v.step);
                    if ringing {
                        swing += v.bell * fast_sin(v.bell_turn);
                        v.bell_turn = wrapped(v.bell_turn + v.bell_step);
                        v.bell *= bell_keeps;
                    }
                    // The pickup: it hears a small swing as it is and a wide one flattened, unevenly when off centre.
                    let mut x = (fast_tanh(swing * v.push + lean) - leant) * inv;
                    if knocking {
                        let hiss = v.noise.white();
                        v.dull += (hiss - v.dull) * 0.04;
                        x += v.knock * v.dull * p[KNOCK];
                        v.knock *= knocks;
                    }
                    let x = bite.run(x);
                    all[0][i] += x * side[0];
                    all[1][i] += x * side[1];
                }
                if v.rising == 0 && v.level < 1e-4 && v.bell < 1e-4 {
                    v.on = false;
                }
            }
            self.quiet = if sounds { 0 } else { self.quiet + n };
            let turn = p[TREMOLO_RATE].exp2() / rate;
            for i in 0..n {
                let mut x = [all[0][i], all[1][i]];
                for (x, low) in x.iter_mut().zip(&mut self.low) {
                    *low = *x + (*low - *x) * lows;
                    *x = fast_tanh((*x + treble * (*x - *low)) * drive) * back;
                }
                if p[TREMOLO] > 0.0 {
                    // Up and down when narrow, from side to side when wide.
                    let sway = |t: f32| 1.0 - p[TREMOLO] * (0.5 + 0.5 * fast_sin(t));
                    x = [x[0] * sway(self.tremolo - 0.25 * p[WIDTH]), x[1] * sway(self.tremolo + 0.25 * p[WIDTH])];
                    self.tremolo = wrapped(self.tremolo + turn);
                }
                self.at = (self.at + 1) & mask;
                self.line[self.at] = 0.5 * (x[0] + x[1]);
                if chorus > 0.0 {
                    let tap = |turn: f32| {
                        let far = (BEHIND + SWAY * fast_sin(turn)) * rate;
                        let whole = far as usize;
                        let a = self.line[self.at.wrapping_sub(whole) & mask];
                        let b = self.line[self.at.wrapping_sub(whole + 1) & mask];
                        a + (b - a) * (far - whole as f32)
                    };
                    let even = 1.0 / (1.0 + 0.35 * chorus);
                    x = [
                        (x[0] + 0.7 * chorus * tap(self.sway)) * even,
                        (x[1] + 0.7 * chorus * tap(self.sway + 0.25)) * even,
                    ];
                    self.sway = wrapped(self.sway + SWAYS / rate);
                }
                left[i] += x[0] * gain;
                right[i] += x[1] * gain;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;
    /// The tine alone: no bell, no knock, every key filed alike, the amplifier clean.
    const BARE: [(usize, f32); 5] = [(BELL, 0.0), (KNOCK, 0.0), (AGE, 0.0), (DRIVE, 0.0), (BARK, 0.2)];

    fn piano(knobs: &[(usize, f32)]) -> Epiano {
        let mut e = Epiano::new(RATE);
        knobs.iter().for_each(|&(i, v)| e.set(i, v));
        e
    }

    fn render(e: &mut Epiano, frames: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                e.render(l, r);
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
    fn every_model_is_in_tune_rings_down_and_ends_when_let_go() {
        for (model, name) in MODELS.iter().enumerate() {
            for key in [40u8, 60, 84] {
                let mut e = piano(&[&BARE[..], &[(MODEL, model as f32)]].concat());
                e.note_on(key, 0.8);
                let x = render(&mut e, 36_000);
                let hz = key_to_hz(f32::from(key));
                let near = (-12..=12).map(|c| (at_hz(&x[2400..], hz * (c as f32 / 1200.0).exp2()), c));
                let cents: i32 = near.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
                assert!(cents.abs() <= 3, "{name} at {key}: {cents} cents");
                assert!((0.01..1.0).contains(&peak(&x)), "{name} at {key}: {}", peak(&x));
                assert!(peak(&x[30_000..]) < peak(&x[..6000]), "{name} at {key}");
                e.note_off(key);
                render(&mut e, 48_000);
                assert!(e.idle(), "{name} at {key}");
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_hard_key_barks_and_the_bark_goes_before_the_note() {
        // How much of the sound is over the note itself, an octave and two up.
        let over = |x: &[f32]| (at_hz(x, 440.0) + at_hz(x, 660.0)) / at_hz(x, 220.0);
        let play = |velocity: f32| {
            let mut e = piano(&[&BARE[..], &[(BARK, 0.7), (HARD, 1.0)]].concat());
            e.note_on(57, velocity);
            render(&mut e, 96_000)
        };
        let (soft, hard) = (play(0.2), play(1.0));
        assert!(over(&hard[..9600]) > 3.0 * over(&soft[..9600]), "{} {}", over(&hard[..9600]), over(&soft[..9600]));
        assert!(over(&hard[..9600]) > 2.0 * over(&hard[86_400..]), "it grows round as it fades");
        assert!(peak(&hard) > 1.3 * peak(&soft));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_is_heard() {
        let play = |knobs: &[(usize, f32)]| {
            let mut e = piano(knobs);
            e.note_on(50, 0.6);
            let mut x = render(&mut e, 9600);
            e.note_off(50);
            x.extend(render(&mut e, 4800));
            x
        };
        for model in 0..MODELS.len() {
            let on = [(MODEL, model as f32), (TREMOLO, 0.5), (CHORUS, 0.5), (TREBLE, 0.3)];
            let plain = play(&on);
            for (i, d) in PARAMS.iter().enumerate().skip(1) {
                let was = on.iter().find(|o| o.0 == i).map_or(d.default, |o| o.1);
                let turned = play(&[&on[..], &[(i, if was == d.max { d.min } else { d.max })]].concat());
                assert!(turned.iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3), "{model}: {}", d.name);
            }
            assert_ne!(play(&[(MODEL, (model + 1) as f32 % 3.0)]), play(&[(MODEL, model as f32)]));
        }
        assert_eq!(GROUPS.iter().map(|g| g.count).sum::<usize>(), KNOBS.len());
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_key_struck_again_and_a_voice_taken_do_not_click() {
        let jump = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        let mut e = piano(&BARE);
        let mut x = Vec::new();
        for _ in 0..6 {
            e.note_on(45, 1.0);
            x.extend(render(&mut e, 1000));
        }
        assert!(jump(&x) < 0.03, "{}", jump(&x));
        assert_eq!(e.voices.iter().filter(|v| v.on).count(), 1, "one tine a key");
        // Every voice ringing, and one more key: the oldest tine is struck for it.
        let mut e = piano(&BARE);
        (0..VOICES as u8).for_each(|k| e.note_on(36 + k, 0.5));
        let before = render(&mut e, 2000);
        let last = *before.last().unwrap();
        e.note_on(70, 0.5);
        let after = render(&mut e, 200);
        assert!(jump(&[&[last], &after[..]].concat()) < 1.5 * jump(&before) + 0.01);
        assert!(e.voices.iter().all(|v| v.on) && e.voices.iter().any(|v| v.key == 70));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_bent_key_goes_up_and_no_setting_runs_away() {
        let mut e = piano(&BARE);
        e.note_on(57, 0.8);
        e.expression(57, 12.0, 0.0, 0.0);
        let x = render(&mut e, 24_000);
        assert!(at_hz(&x[2400..], 440.0) > 5.0 * at_hz(&x[2400..], 220.0));
        for (model, name) in MODELS.iter().enumerate() {
            for end in [0.0, 1.0] {
                let all: Vec<_> = (1..VOLUME).map(|i| (i, PARAMS[i].from_unit(end))).collect();
                let mut e = piano(&[&[(MODEL, model as f32)], &all[..]].concat());
                for key in [0, 60, 127] {
                    e.note_on(key, 1.0);
                    let x = render(&mut e, 12_000);
                    assert!(x.iter().all(|v| v.abs() < 4.0), "{name} {end} {key}: {}", peak(&x));
                }
            }
        }
    }
}
