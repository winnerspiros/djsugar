//! Synthesised drums: a kit of eight parts on the General MIDI keys, and a gliding, overdriven 808 bass.

use super::Instrument;
use crate::dsp::{Biquad, Bite, Noise, Shape, coef, db_to_gain, fast_exp2, fast_sin, fast_tanh, wrapped};
use crate::param::{Desc, desc};
use crate::sample::Sample;

/// The kit's parts, in the order of their knobs.
pub const PARTS: [&str; 8] = ["Kick", "Rim", "Snare", "Clap", "Closed hat", "Open hat", "Low tom", "High tom"];
/// The key each part plays on.
pub const KEYS: [u8; 8] = [36, 37, 38, 39, 42, 46, 45, 50];

macro_rules! part {
    ($p:literal) => {
        [
            desc(concat!($p, " level"), -60.0, 6.0, 0.0),
            desc(concat!($p, " tune"), -12.0, 12.0, 0.0),
            desc(concat!($p, " decay"), 0.1, 4.0, 1.0),
        ]
    };
}

/// The filter each part's noise goes through: shape, frequency and Q.
const NOISE: [(Shape, f32, f32); 8] = [
    (Shape::LowPass, 8000.0, 0.7),
    (Shape::BandPass, 1700.0, 4.0),
    (Shape::HighPass, 1500.0, 0.7),
    (Shape::BandPass, 1200.0, 2.0),
    (Shape::HighPass, 7000.0, 0.7),
    (Shape::HighPass, 7000.0, 0.7),
    (Shape::LowPass, 8000.0, 0.7),
    (Shape::LowPass, 8000.0, 0.7),
];

const fn flat(parts: [[Desc; 3]; 8]) -> [Desc; 24] {
    let mut out = [parts[0][0]; 24];
    let mut i = 0;
    while i < 24 {
        out[i] = parts[i / 3][i % 3];
        i += 1;
    }
    out
}

/// Level (dB), tune (semitones) and decay (times) for each of [`PARTS`].
pub const DRUM_PARAMS: [Desc; 24] = flat([
    part!("Kick"),
    part!("Rim"),
    part!("Snare"),
    part!("Clap"),
    part!("Closed hat"),
    part!("Open hat"),
    part!("Low tom"),
    part!("High tom"),
]);

#[derive(Clone, Copy, Debug, Default)]
struct Hit {
    on: bool,
    t: u32,
    velocity: f32,
    phase: f32,
    amp: f32,
    noise_amp: f32,
    /// How much of the tone's drop in pitch is left.
    drop: f32,
    filter: Biquad,
    /// Semitones this hit is bent by, and where it stands.
    bend: f32,
    pan: f32,
    /// How bright this hit is made, and how much longer it rings, 0 to 1.
    slide: f32,
    pressure: f32,
}

#[derive(Debug)]
pub struct DrumMachine {
    rate: f32,
    p: [f32; 24],
    hits: [Hit; 8],
    noise: Noise,
}

impl DrumMachine {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: DRUM_PARAMS.map(|d| d.default), hits: [Hit::default(); 8], noise: Noise::default() }
    }
}

/// One hit of `part` (of [`PARTS`]) as a sample, for pads with no file of their own.
pub fn hit(part: usize, rate: f32) -> Sample {
    let mut kit = DrumMachine::new(rate);
    kit.note_on(KEYS[part.min(KEYS.len() - 1)], 1.0);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while !kit.idle() && left.len() < 4 * rate as usize {
        let from = left.len();
        left.resize(from + 512, 0.0);
        right.resize(from + 512, 0.0);
        kit.render(&mut left[from..], &mut right[from..]);
    }
    Sample::stereo(rate, left, right)
}

impl Instrument for DrumMachine {
    fn note_on(&mut self, key: u8, velocity: f32) {
        let Some(part) = KEYS.iter().position(|&k| k == key) else { return };
        if part == 4 {
            self.hits[5].on = false;
        }
        let (shape, hz, q) = NOISE[part];
        let mut filter = Biquad::default();
        filter.set(shape, hz, q, 0.0, self.rate);
        self.hits[part] = Hit { on: true, velocity, amp: 1.0, noise_amp: 1.0, drop: 1.0, filter, ..Hit::default() };
    }

    fn beside(&mut self, key: u8, _velocity: f32) {
        if key == KEYS[4] {
            self.hits[5].on = false;
        }
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        let Some(part) = KEYS.iter().position(|&k| k == key) else { return };
        let h = &mut self.hits[part];
        // Noise has no pitch of its own: its filter moves instead.
        let (shape, hz, q) = NOISE[part];
        h.filter.set(shape, (hz * (bend / 12.0).exp2()).min(self.rate * 0.45), q, 0.0, self.rate);
        (h.bend, h.pressure, h.slide) = (bend, pressure.clamp(0.0, 1.0), slide.clamp(0.0, 1.0));
    }

    fn pan(&mut self, key: u8, pan: f32) {
        if let Some(part) = KEYS.iter().position(|&k| k == key) {
            self.hits[part].pan = pan.clamp(-1.0, 1.0);
        }
    }

    fn note_off(&mut self, _key: u8) {}

    fn all_off(&mut self) {
        for h in &mut self.hits {
            h.on = false;
        }
    }

    fn idle(&self) -> bool {
        self.hits.iter().all(|h| !h.on)
    }

    fn voices(&self) -> usize {
        self.hits.iter().filter(|h| h.on).count()
    }

    fn set(&mut self, index: usize, value: f32) {
        if let Some(d) = DRUM_PARAMS.get(index) {
            self.p[index] = value.clamp(d.min, d.max);
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let rate = self.rate;
        for (part, h) in self.hits.iter_mut().enumerate().filter(|h| h.1.on) {
            let [level, tune, decay] = [self.p[3 * part], self.p[3 * part + 1], self.p[3 * part + 2]];
            let g = db_to_gain(level) * h.velocity;
            let side = [g * (1.0 - h.pan).min(1.0), g * (1.0 + h.pan).min(1.0)];
            // Leant on, a drum rings up to three times as long.
            let decay = decay * (1.0 + 2.0 * h.pressure);
            let bite = Bite::new(h.slide);
            let tune = ((tune + h.bend) / 12.0).exp2();
            // Tone base and drop, tone decay, noise decay, tone share (ms and Hz).
            let (base, drop, tone_ms, noise_ms, tone_mix) = match part {
                0 => (50.0, 100.0, 300.0, 4.0, 1.0),
                1 => (1700.0, 0.0, 20.0, 30.0, 0.4),
                2 => (180.0, 40.0, 90.0, 180.0, 0.45),
                3 => (0.0, 0.0, 1.0, 200.0, 0.0),
                4 => (0.0, 0.0, 1.0, 45.0, 0.0),
                5 => (0.0, 0.0, 1.0, 420.0, 0.0),
                6 => (95.0, 60.0, 320.0, 10.0, 1.0),
                _ => (160.0, 80.0, 260.0, 10.0, 1.0),
            };
            let (ta, na) = (coef(tone_ms * decay, rate), coef(noise_ms * decay, rate));
            let sweep = coef(35.0, rate);
            for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                let ms = h.t as f32 * 1000.0 / rate;
                let hz = (base + drop * h.drop) * tune;
                h.drop *= sweep;
                h.phase = wrapped(h.phase + hz / rate);
                let tone = fast_sin(h.phase) * h.amp;
                // The clap's three quick bursts before its tail.
                let burst = if part == 3 && ms < 30.0 { 1.0 - (ms % 10.0) / 10.0 } else { 1.0 };
                let n = h.filter.run(0, self.noise.white()) * h.noise_amp * burst;
                let y = bite.run(tone * tone_mix + n * (1.0 - tone_mix * 0.5));
                *l += y * side[0];
                *r += y * side[1];
                h.amp *= ta;
                h.noise_amp *= na;
                h.t += 1;
            }
            if h.amp < 1e-4 && h.noise_amp < 1e-4 {
                h.on = false;
            }
        }
    }
}

pub const BASS_PARAMS: [Desc; 6] = [
    desc("Tune", -24.0, 24.0, 0.0),
    desc("Decay", 50.0, 8000.0, 1200.0),
    desc("Drive", 0.0, 1.0, 0.3),
    desc("Glide", 0.0, 1000.0, 60.0),
    desc("Punch", 0.0, 24.0, 12.0),
    desc("Volume", -60.0, 6.0, -3.0),
];

/// One voice: a new note while one sounds slides to it instead of restarting.
#[derive(Debug)]
pub struct Bass808 {
    rate: f32,
    p: [f32; 6],
    key: Option<u8>,
    pitch: f32,
    target: f32,
    phase: f32,
    amp: f32,
    punch: f32,
    velocity: f32,
    /// The note's own bend, pan, brightness and length, and the last three on their way there: the voice sounds
    /// on from note to note, so none may jump.
    bend: f32,
    pressure: f32,
    asked: [f32; 2],
    now: [f32; 2],
    /// Nothing of the note is heard yet.
    new: bool,
}

/// Its glide knob.
pub(super) const BASS_GLIDE: usize = 3;

impl Bass808 {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: BASS_PARAMS.map(|d| d.default),
            key: None,
            pitch: 0.0,
            target: 0.0,
            phase: 0.0,
            amp: 0.0,
            punch: 0.0,
            velocity: 0.0,
            bend: 0.0,
            pressure: 0.0,
            asked: [0.0; 2],
            now: [0.0; 2],
            new: false,
        }
    }
}

impl Instrument for Bass808 {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.target = f32::from(key);
        // It goes on from the pitch heard, bent or not.
        self.pitch += self.bend;
        (self.bend, self.pressure, self.asked, self.new) = (0.0, 0.0, [0.0; 2], true);
        if self.key.is_none() || self.amp < 1e-3 {
            self.pitch = self.target;
            self.phase = 0.0;
            self.punch = 1.0;
            self.now = [0.0; 2];
        }
        self.key = Some(key);
        self.amp = 1.0;
        self.velocity = velocity;
    }

    fn note_off(&mut self, key: u8) {
        if self.key == Some(key) {
            self.key = None;
        }
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        if self.key == Some(key) {
            (self.asked[1], self.pressure) = (slide.clamp(0.0, 1.0), pressure.clamp(0.0, 1.0));
            if self.punch == 1.0 {
                self.now[1] = self.asked[1];
            } else if self.new {
                // Taken over from another note it glides to its bend as well as to its key.
                self.pitch -= bend - self.bend;
            }
            self.bend = bend;
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        if self.key == Some(key) {
            self.asked[0] = pan.clamp(-1.0, 1.0);
            if self.punch == 1.0 {
                self.now[0] = self.asked[0];
            }
        }
    }

    fn all_off(&mut self) {
        // It fades as any released note does: cut dead, every pass of a loop would click.
        self.key = None;
    }

    fn idle(&self) -> bool {
        self.amp < 1e-5
    }

    fn set(&mut self, index: usize, value: f32) {
        if let Some(d) = BASS_PARAMS.get(index) {
            self.p[index] = value.clamp(d.min, d.max);
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.idle() {
            return;
        }
        let [tune, decay, drive, glide, punch, volume] = self.p;
        let (glide, fall, punch_fall) = (coef(glide, self.rate), coef(decay, self.rate), coef(8.0, self.rate));
        self.new = false;
        // Leant on, it rings up to three times as long.
        let fall = fall.powf(1.0 / (1.0 + 2.0 * self.pressure));
        // Held notes ring their full decay; a released one fades in 60 ms.
        let fall = if self.key.is_some() { fall } else { fall.min(coef(60.0, self.rate)) };
        let g = db_to_gain(volume) * self.velocity;
        let ease = coef(3.0, self.rate);
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            for (now, asked) in self.now.iter_mut().zip(self.asked) {
                *now = asked + (*now - asked) * ease;
            }
            let [pan, slide] = self.now;
            let k = 1.0 + 8.0 * drive + 12.0 * slide;
            self.pitch = self.target + (self.pitch - self.target) * glide;
            let hz = 440.0 * fast_exp2((self.pitch + self.bend + tune + punch * self.punch - 69.0) * (1.0 / 12.0));
            self.phase = wrapped(self.phase + hz / self.rate);
            let y = fast_tanh(fast_sin(self.phase) * k) / fast_tanh(k) * self.amp * g;
            *l += y * (1.0 - pan).min(1.0);
            *r += y * (1.0 + pan).min(1.0);
            self.amp *= fall;
            self.punch *= punch_fall;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bent_hit_is_higher_and_only_that_one() {
        // Upward crossings of zero in the first tenth of a second.
        let turns = |bend: f32| {
            let mut kit = DrumMachine::new(48_000.0);
            kit.note_on(KEYS[7], 1.0);
            kit.expression(KEYS[7], bend, 0.0, 0.0);
            let (mut l, mut r) = (vec![0.0; 4800], vec![0.0; 4800]);
            kit.render(&mut l, &mut r);
            kit.note_on(KEYS[7], 1.0);
            assert_eq!(kit.hits[7].bend, 0.0, "the next hit is plain again");
            l.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32
        };
        let (plain, up) = (turns(0.0), turns(12.0));
        assert!((up / plain - 2.0).abs() < 0.25, "an octave up: {plain} turns, then {up}");
    }

    #[test]
    fn an_808_starts_where_it_is_bent_and_goes_on_from_the_pitch_heard() {
        let heard = |b: &Bass808| b.pitch + b.bend;
        let mut b = Bass808::new(48_000.0);
        let (mut l, mut r) = (vec![0.0; 480], vec![0.0; 480]);
        b.note_on(40, 1.0);
        b.expression(40, 0.5, 0.0, 0.0);
        assert_eq!(heard(&b), 40.5, "a fresh note is in its own tune at once");
        b.render(&mut l, &mut r);
        assert!((heard(&b) - 40.5).abs() < 1e-3);
        // Taken over while it sounds, it glides to the next key and that one's bend: nothing jumps.
        b.note_on(47, 1.0);
        b.expression(47, -2.0, 0.0, 0.0);
        assert!((heard(&b) - 40.5).abs() < 1e-3, "{}", heard(&b));
        (0..200).for_each(|_| b.render(&mut l, &mut r));
        assert!((heard(&b) - 45.0).abs() < 0.01, "{}", heard(&b));
        // The wheel is followed at once.
        b.expression(47, 2.0, 0.0, 0.0);
        assert!((heard(&b) - 49.0).abs() < 0.01);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_part_is_a_hit_that_starts_at_once_and_ends() {
        for (part, name) in PARTS.iter().enumerate() {
            let s = hit(part, 48_000.0);
            let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(s.len() < 4 * 48_000 && peak(&s.left[..2400]) > 0.1, "{name}: {} frames", s.len());
            assert!(peak(&s.left[s.len() - 100..]) < 1e-3, "{name} rings out");
        }
    }
}
