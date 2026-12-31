//! A drawbar organ: ninety-one tone wheels that never stop, nine drawbars for how much of each a key lets through, a
//! percussion once a phrase, the scanner's vibrato and chorus, and a turning speaker a note's modulation speeds up.
//! Every key shares the wheels, so a hundred cost what one does; the lowest can be pedals with drawbars of their own.

use super::Instrument;
use super::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use crate::dsp::{Noise, coef, db_to_gain, fast_sin, fast_tanh, key_to_hz};
use crate::fx::{Block, Effect, Rotary, Transport};
use crate::param::Desc;

const WHEELS: usize = 91;
/// The key the first wheel sounds.
const LOWEST: i32 = 24;
pub const BARS: usize = 9;
/// Each drawbar's pitch over the key in semitones, from the sixteen foot pipe to the one foot.
const STEPS: [i32; BARS] = [-12, 7, 0, 12, 19, 24, 28, 31, 36];
/// A drawbar pulled all the way out.
const OUT: f32 = 8.0;

const MODELS: [&str; 3] = ["Tone wheels", "Transistors", "Pipes"];
const PERCUSSIONS: [&str; 3] = ["Off", "Second", "Third"];
const VIBRATOS: [&str; 7] = ["Off", "V1", "V2", "V3", "C1", "C2", "C3"];
const SPEAKERS: [&str; 4] = ["Off", "Stopped", "Slow", "Fast"];

pub const PERC: usize = 9;
pub const PERC_LEVEL: usize = 10;
pub const PERC_DECAY: usize = 11;
pub const MODEL: usize = 12;
pub const CLICK: usize = 13;
pub const LEAK: usize = 14;
pub const TONE: usize = 15;
pub const VIBRATO: usize = 16;
pub const DRIVE: usize = 17;
pub const ROTARY: usize = 18;
pub const DEPTH: usize = 19;
pub const ATTACK: usize = 20;
pub const RELEASE: usize = 21;
pub const TUNE: usize = 22;
pub const VELOCITY: usize = 23;
pub const VOLUME: usize = 24;
pub const PEDALS: usize = 25;
pub const PEDAL_LOW: usize = 26;
pub const PEDAL_HIGH: usize = 27;

pub const KNOBS: [Knob; 28] = [
    knob("16'", 0.0, OUT, 8.0, Shown::Plain),
    knob("5 1/3'", 0.0, OUT, 8.0, Shown::Plain),
    knob("8'", 0.0, OUT, 8.0, Shown::Plain),
    knob("4'", 0.0, OUT, 0.0, Shown::Plain),
    knob("2 2/3'", 0.0, OUT, 0.0, Shown::Plain),
    knob("2'", 0.0, OUT, 0.0, Shown::Plain),
    knob("1 3/5'", 0.0, OUT, 0.0, Shown::Plain),
    knob("1 1/3'", 0.0, OUT, 0.0, Shown::Plain),
    knob("1'", 0.0, OUT, 0.0, Shown::Plain),
    choice("Percussion", &PERCUSSIONS, 0),
    knob("Percussion level", 0.0, 1.0, 0.6, Shown::Percent),
    knob("Percussion decay", 0.05, 1.0, 0.42, Shown::Time),
    choice("Model", &MODELS, 0),
    knob("Key click", 0.0, 1.0, 0.4, Shown::Percent),
    knob("Leakage", 0.0, 1.0, 0.1, Shown::Percent),
    knob("Tone", -1.0, 1.0, 0.0, Shown::Percent),
    choice("Vibrato", &VIBRATOS, 0),
    knob("Drive", 0.0, 1.0, 0.15, Shown::Percent),
    choice("Speaker", &SPEAKERS, 2),
    knob("Speaker closeness", 0.0, 1.0, 0.6, Shown::Percent),
    knob("Attack", 0.0, 1.0, 0.0, Shown::Time),
    knob("Release", 0.0, 1.0, 0.0, Shown::Time),
    knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
    knob("Velocity", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Volume", -60.0, 6.0, -6.0, Shown::Decibels),
    knob("Pedals below", 0.0, 84.0, 0.0, Shown::Key),
    knob("Pedal 16'", 0.0, OUT, 8.0, Shown::Plain),
    knob("Pedal 8'", 0.0, OUT, 3.0, Shown::Plain),
];
pub const PARAMS: [Desc; KNOBS.len()] = descs(&KNOBS);
pub const GROUPS: [Group; 6] =
    groups([("Drawbars", BARS), ("Percussion", 3), ("Tone", 4), ("Speaker", 4), ("Voice", 5), ("Pedals", 3)]);

/// Drawbar settings organists know by name, each bar 0 to 8.
pub const SETTINGS: [(&str, [u8; BARS]); 8] = [
    ("Jazz", [8, 8, 8, 0, 0, 0, 0, 0, 0]),
    ("Gospel", [8, 8, 8, 8, 8, 8, 8, 8, 8]),
    ("Ballad", [8, 0, 8, 4, 0, 0, 0, 0, 0]),
    ("Whistle", [8, 0, 0, 0, 0, 0, 0, 0, 8]),
    ("Squabble", [8, 8, 8, 0, 0, 0, 0, 0, 8]),
    ("Reeds", [0, 0, 8, 4, 7, 6, 5, 3, 2]),
    ("Flutes", [0, 0, 8, 8, 0, 4, 0, 0, 2]),
    ("Club", [0, 0, 8, 0, 6, 0, 0, 0, 0]),
];
/// The note's modulation from which the speaker is asked to turn fast: past where a pad's slide rests.
const FASTER: f32 = 0.6;

/// What makes the tones: how much of the second and third harmonic each has beside its own, the fewest
/// milliseconds a tone takes to come in, and how long the key's noise lasts.
struct Make {
    second: f32,
    third: f32,
    rise: f32,
    burst: f32,
}

const MAKES: [Make; MODELS.len()] = [
    // Wheels cut almost to a sine, behind nine contacts that close one after the other.
    Make { second: 0.015, third: 0.01, rise: 0.0, burst: 2.5 },
    // Dividers and filters: reedy, with a clean switch.
    Make { second: 0.4, third: 0.28, rise: 0.0, burst: 0.8 },
    // Stopped flutes that take a breath to speak.
    Make { second: 0.0, third: 0.07, rise: 22.0, burst: 35.0 },
];

/// One full drawbar of one key, before the volume.
const FULL: f32 = 0.12;
/// Frames worked out at a time: wheels come in and go over one of these.
const STEP: usize = 16;
/// Turns a second of the scanner behind the vibrato.
const SCAN: f32 = 6.9;

/// The wheel that sounds `over` semitones above the first; past either end the octave below or above answers.
fn fold(mut over: i32) -> usize {
    while over < 0 {
        over += 12;
    }
    while over >= WHEELS as i32 {
        over -= 12;
    }
    over as usize
}

/// How loud a drawbar is: three decibels a mark, and off when pushed in.
fn bar_gain(v: f32) -> f32 {
    if v >= 1.0 { db_to_gain(-3.0 * (OUT - v)) } else { v.max(0.0) * db_to_gain(-3.0 * (OUT - 1.0)) }
}

#[derive(Debug)]
pub struct Organ {
    rate: f32,
    p: [f32; KNOBS.len()],
    /// How hard each key is held; 0 when up.
    keys: [f32; 128],
    /// How far each is leant on past that, 0 to 1.
    leant: [f32; 128],
    held: u32,
    /// The keys or drawbars changed, the pitch did.
    dirty: bool,
    retune: bool,
    bend: f32,
    /// Where the last key placed the organ and how bright it made it, asked for and on the way there.
    wants: [f32; 2],
    place: [f32; 2],
    /// Each wheel's loudness: asked for, on its way there, and as last heard with the percussion on top.
    want: [f32; WHEELS],
    amp: [f32; WHEELS],
    now: [f32; WHEELS],
    /// The percussion: the wheels it rings and how much of it is left.
    perc: [f32; WHEELS],
    struck: f32,
    phase: [f32; WHEELS],
    step: [f32; WHEELS],
    /// 1 where a wheel's third harmonic is still below what the rate can carry.
    fits: [f32; WHEELS],
    taper: [f32; WHEELS],
    /// The keys' noise: how much is left, and its dull part.
    tick: f32,
    dull: f32,
    noise: Noise,
    /// The scanner's line.
    line: Vec<f32>,
    at: usize,
    scan: f32,
    rotary: Rotary,
    /// The keys whose modulation has the speaker turning fast, a bit each.
    fast: u128,
    /// It was asked to since the last frame heard: other notes of the same chord do not take that back.
    asked: bool,
    /// Frames since anything sounded.
    quiet: usize,
}

impl Organ {
    pub fn new(rate: f32) -> Self {
        let mut rotary = Rotary::new(rate);
        // Its own drive stays out of the way of ours, and nothing of the sound goes round it.
        [(1, 0.0), (3, 0.0), (4, 1.0)].into_iter().for_each(|(i, v)| rotary.set(i, v));
        let mut o = Self {
            rate,
            p: PARAMS.map(|d| d.default),
            keys: [0.0; 128],
            leant: [0.0; 128],
            held: 0,
            dirty: true,
            retune: true,
            bend: 0.0,
            wants: [0.0; 2],
            place: [0.0; 2],
            want: [0.0; WHEELS],
            amp: [0.0; WHEELS],
            now: [0.0; WHEELS],
            perc: [0.0; WHEELS],
            struck: 0.0,
            phase: std::array::from_fn(|w| (w as f32 * 0.618_034).fract()),
            step: [0.0; WHEELS],
            fits: [0.0; WHEELS],
            taper: [0.0; WHEELS],
            tick: 0.0,
            dull: 0.0,
            noise: Noise::default(),
            line: vec![0.0; ((rate * 0.0008) as usize + 8).next_power_of_two()],
            at: 0,
            scan: 0.0,
            rotary,
            fast: 0,
            asked: false,
            quiet: 0,
        };
        o.quiet = o.tail();
        o.speaker();
        o
    }

    /// Frames the speaker and the scanner still hold once the wheels are let go.
    fn tail(&self) -> usize {
        (self.rate * 0.12) as usize
    }

    fn speaker(&mut self) {
        let speed = if self.fast != 0 { SPEAKERS.len() as f32 - 1.0 } else { self.p[ROTARY] };
        self.rotary.set(0, (speed - 1.0).max(0.0));
        self.rotary.set(2, self.p[DEPTH]);
    }

    /// Every wheel's pitch, and how loud it is by where it sits.
    fn tune(&mut self) {
        self.retune = false;
        self.dirty = true;
        let top = self.rate * 0.45;
        for w in 0..WHEELS {
            let hz = key_to_hz((LOWEST + w as i32) as f32 + self.p[TUNE] + self.bend);
            self.step[w] = hz / self.rate;
            self.fits[w] = f32::from(3.0 * hz < top);
            // The top octave and a half is wound quieter, as the ear wants it.
            let wound = 1.0 - 0.4 * ((w as f32 - 72.0) / 18.0).max(0.0);
            let tilt = (self.p[TONE] * 1.5 * (w as f32 - 45.0) / 45.0).exp2();
            self.taper[w] = if hz < top { wound * tilt * FULL } else { 0.0 };
        }
    }

    /// Whether `key` is one of the pedals.
    fn pedal(&self, key: usize) -> bool {
        (key as f32) < self.p[PEDALS].round()
    }

    /// Keys held on the manual, whose phrases the percussion goes by.
    fn on_manual(&self) -> bool {
        self.keys.iter().enumerate().any(|(k, g)| *g > 0.0 && !self.pedal(k))
    }

    /// What the held keys and the drawbars ask of each wheel.
    fn draw(&mut self) {
        self.dirty = false;
        let bars: [f32; BARS] = std::array::from_fn(|b| bar_gain(self.p[b]));
        let pedals = [PEDAL_LOW, PEDAL_HIGH].map(|b| bar_gain(self.p[b]));
        let mut want = [0.0; WHEELS];
        for (key, &gain) in self.keys.iter().enumerate().filter(|k| *k.1 > 0.0) {
            if self.pedal(key) {
                for (bar, over) in pedals.iter().zip([-12, 0]) {
                    want[fold(key as i32 - LOWEST + over)] += gain * bar;
                }
                continue;
            }
            for (bar, over) in bars.iter().zip(STEPS) {
                want[fold(key as i32 - LOWEST + over)] += gain * (1.0 + self.leant[key]) * bar;
            }
        }
        // A little of every wheel finds its way through the wiring, more the more is played.
        let leak = self.p[LEAK] * 0.012 * want.iter().sum::<f32>().min(3.0);
        for (w, (want, taper)) in want.iter_mut().zip(&self.taper).enumerate() {
            let uneven = 0.3 + 0.7 * (w as f32 * 0.754_877).fract();
            *want = (*want + leak * uneven) * taper;
        }
        self.want = want;
    }
}

impl Instrument for Organ {
    fn note_on(&mut self, key: u8, velocity: f32) {
        let key = usize::from(key.min(127));
        // A phrase begins with the wheels at their own speed, however the last one left them.
        if self.held == 0 && self.bend != 0.0 {
            (self.bend, self.retune) = (0.0, true);
        }
        if self.retune {
            self.tune();
        }
        let gain = 1.0 - self.p[VELOCITY] + self.p[VELOCITY] * velocity.clamp(0.0, 1.0);
        // The percussion speaks when a phrase begins, and for the keys that join while it still rings.
        if self.held == 0 {
            if self.bend != 0.0 {
                (self.bend, self.retune) = (0.0, true);
            }
            self.wants = [0.0; 2];
        }
        // The pedals have none.
        let pedal = self.pedal(key);
        if !pedal && !self.on_manual() {
            self.perc = [0.0; WHEELS];
            self.struck = 1.0;
        }
        if self.keys[key] == 0.0 {
            self.held += 1;
        }
        (self.keys[key], self.leant[key]) = (gain.max(1e-3), 0.0);
        let harmonic = [0, 12, 19][(self.p[PERC].round() as usize).min(2)];
        if harmonic > 0 && self.struck > 1e-3 && !pedal {
            let w = fold(key as i32 - LOWEST + harmonic);
            self.perc[w] += gain * self.taper[w];
        }
        // The next note without modulation lets the speaker slow down again.
        if self.fast != 0 && !self.asked {
            self.fast = 0;
            self.speaker();
        }
        self.tick = (self.tick + 0.5 * gain).min(1.0);
        self.dirty = true;
        self.quiet = 0;
    }

    fn note_off(&mut self, key: u8) {
        let key = usize::from(key.min(127));
        if self.keys[key] > 0.0 {
            self.keys[key] = 0.0;
            self.held -= 1;
            // The last that asked for the speaker leaves it fast until the next note.
            if self.fast & !(1 << key) != 0 {
                self.fast &= !(1 << key);
            }
            self.tick = (self.tick + 0.2).min(1.0);
            self.dirty = true;
        }
    }

    fn all_off(&mut self) {
        self.keys = [0.0; 128];
        self.held = 0;
        self.dirty = true;
    }

    fn pan(&mut self, key: u8, pan: f32) {
        if self.keys[usize::from(key.min(127))] > 0.0 {
            self.wants[0] = pan.clamp(-1.0, 1.0);
        }
    }

    /// The wheels are everybody's: a bent key bends them all, and one made bright brightens them all. Leant on, a
    /// key alone is louder.
    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        let key = usize::from(key.min(127));
        if self.keys[key] == 0.0 {
            return;
        }
        if bend != self.bend {
            (self.bend, self.retune) = (bend, true);
        }
        let leant = pressure.clamp(0.0, 1.0);
        if leant != self.leant[key] {
            (self.leant[key], self.dirty) = (leant, true);
        }
        self.wants[1] = slide.clamp(0.0, 1.0);
        // Only the keys that asked for it take it back: the others' own slides say nothing of it.
        let bit = 1 << key;
        if slide > FASTER {
            self.asked |= self.fast == 0;
            self.fast |= bit;
            self.speaker();
        } else if self.fast & bit != 0 {
            self.fast &= !bit;
            self.speaker();
        }
    }

    fn idle(&self) -> bool {
        self.quiet >= self.tail()
    }

    fn voices(&self) -> usize {
        self.held as usize
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(d) = PARAMS.get(index) else { return };
        let v = value.clamp(d.min, d.max);
        if v == self.p[index] {
            return;
        }
        self.p[index] = v;
        match index {
            TUNE | TONE => self.retune = true,
            ROTARY | DEPTH => self.speaker(),
            _ => self.dirty = true,
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.asked = false;
        if self.idle() {
            return;
        }
        if self.retune {
            self.tune();
        }
        if self.dirty {
            self.draw();
        }
        let p = self.p;
        let make = &MAKES[(p[MODEL].round() as usize).min(MAKES.len() - 1)];
        let gain = if p[VOLUME] <= -60.0 { 0.0 } else { db_to_gain(p[VOLUME]) };
        // With no click asked for, the contacts close softly.
        let soft = make.rise.max((1.0 - p[CLICK]) * 5.0);
        // What is left each frame of something gone, to a thousandth, in these seconds.
        let left_of = |seconds: f32| 0.001f32.powf(1.0 / (seconds * self.rate));
        let rise = left_of(seconds(p[ATTACK]) + soft * 0.0069);
        let fall = left_of(seconds(p[RELEASE]) + soft * 0.0069);
        let ring = left_of(seconds(p[PERC_DECAY]));
        let hit = if p[PERC] >= 0.5 { p[PERC_LEVEL] * 1.4 } else { 0.0 };
        let burst = coef(make.burst, self.rate);
        let dulls = coef(0.064, self.rate);
        let pipes = make.rise > 0.0;
        let tick = p[CLICK] * if pipes { 0.5 } else { 0.25 };
        let vibrato = p[VIBRATO].round() as usize;
        // How far the pitch swings, as frames of the line: a third, two thirds and one in a hundred.
        let reach = [0.0, 0.0033, 0.0066, 0.01][(vibrato + 2) % 3 + 1] * self.rate / (std::f32::consts::TAU * SCAN);
        let drive = db_to_gain(p[DRIVE] * 24.0);
        let back = drive.powf(-0.7);
        let ease = coef(3.0, self.rate);
        let mask = self.line.len() - 1;
        for (left, right) in left.chunks_mut(STEP).zip(right.chunks_mut(STEP)) {
            let n = left.len();
            let (up, down) = (1.0 - rise.powi(n as i32), 1.0 - fall.powi(n as i32));
            self.struck *= ring.powi(n as i32);
            if self.struck < 1e-4 {
                self.struck = 0.0;
            }
            let hit = hit * self.struck;
            let share: [f32; STEP] = std::array::from_fn(|i| (i + 1) as f32 / n as f32);
            let mut mix = [0.0f32; STEP];
            let mut rang = self.held > 0 || self.tick > 1e-4;
            for w in 0..WHEELS {
                let (want, held) = (self.want[w], self.amp[w]);
                let mut held = held + (want - held) * if want > held { up } else { down };
                if (want - held).abs() < 1e-5 {
                    held = want;
                }
                self.amp[w] = held;
                let (from, to) = (self.now[w], held + self.perc[w] * hit);
                self.now[w] = to;
                let (turn, step) = (self.phase[w], self.step[w]);
                let next = turn + step * n as f32;
                self.phase[w] = next - (next as i32) as f32;
                if from == 0.0 && to == 0.0 {
                    continue;
                }
                rang = true;
                let (second, third) = (make.second * self.fits[w], make.third * self.fits[w]);
                for (i, (m, share)) in mix.iter_mut().zip(&share).enumerate() {
                    let s = fast_sin(turn + step * i as f32);
                    let q = s * s;
                    // Twice and three times the turn, from the sine itself.
                    let tone = s + second * (2.0 * q - 1.0) + third * s * (3.0 - 4.0 * q);
                    *m += (from + (to - from) * share) * tone;
                }
            }
            self.quiet = if rang { 0 } else { self.quiet + n };
            let mut wet = [[0.0f32; STEP]; 2];
            for (i, &x) in mix[..n].iter().enumerate() {
                let mut x = x;
                if self.tick > 1e-4 {
                    let hiss = self.noise.white();
                    self.dull = hiss + (self.dull - hiss) * dulls;
                    // A breath for a pipe, a spark for a contact.
                    x += self.tick * tick * if pipes { self.dull } else { hiss - self.dull };
                    self.tick *= burst;
                }
                self.at = (self.at + 1) & mask;
                self.line[self.at] = x;
                if vibrato > 0 {
                    let far = 2.0 + reach * (1.0 + fast_sin(self.scan));
                    let whole = far as usize;
                    let (a, b) = (
                        self.line[self.at.wrapping_sub(whole) & mask],
                        self.line[self.at.wrapping_sub(whole + 1) & mask],
                    );
                    let swung = a + (b - a) * (far - whole as f32);
                    // The chorus is the swung sound beside the straight one.
                    x = if vibrato > 3 { (x + swung) * 0.6 } else { swung };
                    self.scan += SCAN / self.rate;
                    self.scan -= f32::from(self.scan >= 1.0);
                }
                let bright = self.wants[1] + (self.place[1] - self.wants[1]) * ease;
                self.place[1] = bright;
                let x = fast_tanh(x * drive * (1.0 + 5.0 * bright)) * back / (1.0 + 1.5 * bright);
                wet[0][i] = x;
                wet[1][i] = x;
            }
            let [l, r] = &mut wet;
            if p[ROTARY] >= 0.5 {
                self.rotary.process(Block {
                    left: &mut l[..n],
                    right: &mut r[..n],
                    key: None,
                    transport: Transport::default(),
                });
            }
            for i in 0..n {
                left[i] += l[i] * gain * (1.0 - self.place[0]).min(1.0);
                right[i] += r[i] * gain * (1.0 + self.place[0]).min(1.0);
                self.place[0] = self.wants[0] + (self.place[0] - self.wants[0]) * ease;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;
    /// Nothing but the wheels: no noise, no swing, no speaker.
    const BARE: [(usize, f32); 6] = [(CLICK, 0.0), (LEAK, 0.0), (DRIVE, 0.0), (ROTARY, 0.0), (0, 0.0), (1, 0.0)];

    fn organ(knobs: &[(usize, f32)]) -> Organ {
        let mut o = Organ::new(RATE);
        knobs.iter().for_each(|&(i, v)| o.set(i, v));
        o
    }

    fn render(o: &mut Organ, frames: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                o.render(l, r);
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
    fn every_drawbar_sounds_its_pipe_and_the_top_folds_back() {
        for (bar, over) in STEPS.iter().enumerate() {
            let mut o = organ(&[&BARE[..], &[(2, 0.0), (bar, 8.0)]].concat());
            o.note_on(57, 1.0);
            let x = render(&mut o, 24_000);
            let hz = key_to_hz((57 + over) as f32);
            let near = (-30..=30).map(|c| (at_hz(&x[2400..], hz * (c as f32 / 1200.0).exp2()), c));
            let cents: i32 = near.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
            assert!(cents.abs() <= 2, "{}: {cents} cents", PARAMS[bar].name);
            assert!((0.03..0.2).contains(&peak(&x)), "{}", peak(&x));
        }
        // The one foot pipe of the top C would be two octaves over the last wheel: it sounds two below itself.
        let mut o = organ(&[&BARE[..], &[(2, 0.0), (8, 8.0)]].concat());
        o.note_on(96, 1.0);
        let x = render(&mut o, 24_000);
        assert!(at_hz(&x, key_to_hz(108.0)) > 20.0 * at_hz(&x, key_to_hz(120.0)).max(at_hz(&x, key_to_hz(96.0))));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_percussion_speaks_once_a_phrase() {
        let silent: Vec<_> = (0..BARS).map(|b| (b, 0.0)).collect();
        let mut o = organ(&[&BARE[..], &silent[..], &[(PERC, 2.0)]].concat());
        o.note_on(60, 1.0);
        let x = render(&mut o, 48_000);
        assert!(at_hz(&x[..9600], key_to_hz(79.0)) > 1e-3, "a twelfth over the key");
        assert!(peak(&x[..4800]) > 0.02 && peak(&x[43_200..]) < 1e-3, "and gone within the second");
        o.note_on(64, 1.0);
        assert!(peak(&render(&mut o, 9600)) < 1e-3, "a key joining a held one has none");
        o.note_off(60);
        o.note_off(64);
        render(&mut o, 4800);
        o.note_on(64, 1.0);
        assert!(peak(&render(&mut o, 9600)) > 0.02, "the next phrase has");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_is_heard() {
        let play = |knobs: &[(usize, f32)]| {
            let mut o = organ(knobs);
            o.note_on(50, 0.5);
            o.note_on(36, 0.5);
            let mut x = render(&mut o, 9600);
            o.note_off(50);
            o.note_off(36);
            x.extend(render(&mut o, 4800));
            x
        };
        let on = [(PERC, 1.0), (VIBRATO, 6.0), (ROTARY, 3.0), (VELOCITY, 0.5), (3, 6.0), (6, 4.0), (PEDALS, 40.0)];
        let plain = play(&on);
        for (i, d) in PARAMS.iter().enumerate() {
            let was = on.iter().find(|o| o.0 == i).map_or(d.default, |o| o.1);
            let turned = play(&[&on[..], &[(i, if was == d.max { d.min } else { d.max })]].concat());
            assert!(turned.iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3), "{}", d.name);
        }
        assert_eq!(GROUPS.iter().map(|g| g.count).sum::<usize>(), KNOBS.len());
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn it_falls_silent_and_no_setting_runs_away() {
        let mut o = Organ::new(RATE);
        assert!(o.idle());
        o.note_on(60, 1.0);
        assert!(peak(&render(&mut o, 4800)) > 0.05 && !o.idle());
        o.note_off(60);
        render(&mut o, 14_400);
        assert!(o.idle(), "the speaker's echo is over");
        for (model, name) in MODELS.iter().enumerate() {
            for end in [0.0, 1.0] {
                let all: Vec<_> = (0..VOLUME).map(|i| (i, PARAMS[i].from_unit(end))).collect();
                let mut o = organ(&[&all[..], &[(MODEL, model as f32), (TUNE, 24.0 * end)]].concat());
                (0..128).for_each(|key| o.note_on(key, 1.0));
                let x = render(&mut o, 24_000);
                assert!(x.iter().all(|v| v.abs() < 4.0), "{name} {end}: {}", peak(&x));
                o.all_off();
                let after = render(&mut o, 48_000);
                assert!(peak(&after[43_200..]) < peak(&x).max(1e-4), "{name} {end}");
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_bent_key_bends_and_a_soft_key_is_softer_when_asked() {
        let mut o = organ(&[&BARE[..], &[(VELOCITY, 1.0)]].concat());
        o.note_on(57, 1.0);
        o.expression(57, 12.0, 0.0, 0.0);
        let loud = render(&mut o, 24_000);
        assert!(at_hz(&loud[2400..], 440.0) > 20.0 * at_hz(&loud[2400..], 220.0));
        let mut o = organ(&[&BARE[..], &[(VELOCITY, 1.0)]].concat());
        o.note_on(57, 0.25);
        let soft = render(&mut o, 24_000);
        assert!(peak(&soft) < 0.4 * peak(&loud));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_lowest_keys_are_pedals_with_drawbars_of_their_own() {
        let knobs = [(PEDALS, 48.0), (PEDAL_LOW, 8.0), (PEDAL_HIGH, 0.0), (PERC, 1.0), (4, 8.0)];
        let mut o = organ(&[&BARE[..], &[(2, 0.0)], &knobs[..]].concat());
        o.note_on(45, 1.0);
        let x = render(&mut o, 24_000);
        assert!(at_hz(&x[2400..], 55.0) > 50.0 * at_hz(&x[2400..], 330.0), "its sixteen foot, not the manual's bars");
        assert!(at_hz(&x[2400..], 55.0) > 50.0 * at_hz(&x[2400..], 220.0), "and no percussion");
        o.note_on(57, 1.0);
        let x = render(&mut o, 24_000);
        assert!(at_hz(&x, 660.0) > 1e-3, "a key above them plays the manual");
        assert!(at_hz(&x[..9600], 440.0) > 1e-3, "which has its percussion with a pedal held");
    }

    #[test]
    fn a_notes_modulation_turns_the_speaker_fast_until_the_next_without() {
        let mut o = organ(&[(ROTARY, 2.0)]);
        o.note_on(60, 1.0);
        o.expression(60, 0.0, 0.0, 0.5);
        assert!(o.fast == 0, "a pad's slide at rest asks for nothing");
        o.expression(60, 0.0, 0.0, 1.0);
        o.note_on(64, 1.0);
        assert!(o.fast != 0, "a plain note of the same chord does not take it back");
        render(&mut o, 64);
        o.expression(64, 0.0, 0.7, 0.0);
        assert!(o.fast != 0, "nor does another held key pressed on");
        o.note_on(67, 1.0);
        assert!(o.fast == 0);
        // Asked by two keys, one let go: the other's going back is heard.
        [64, 67].into_iter().for_each(|k| o.expression(k, 0.0, 0.0, 1.0));
        o.note_off(67);
        assert!(o.fast != 0);
        o.expression(64, 0.0, 0.0, 0.0);
        assert!(o.fast == 0);
    }
}
