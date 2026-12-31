//! The grain player: a sample heard as a cloud of short pieces of it, from a place that stands still, wanders or
//! runs at any speed, so that a word, a chord or a whole song becomes a note to be held. Pitch and time have nothing
//! to do with one another in it.

use std::sync::Arc;

use super::deep::TICK;
use super::deep::filter::{Filter, Knobs, Pair, TYPES};
use super::deep::modulate::{Envelope, Slopes, lfo};
use super::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use super::poly::{Common, Model, Note, Poly, Tick};
use crate::dsp::{Noise, fast_exp2, fast_sin, key_to_hz};
use crate::param::Desc;
use crate::sample::Sample;

const LOOPS: [&str; 3] = ["Once", "Round", "There and back"];
const SYNC: [&str; 8] = ["Free", "1/64", "1/32", "1/16 T", "1/16", "1/8 T", "1/8", "1/4"];
const SYNC_BEATS: [f64; SYNC.len()] = [0.0, 0.0625, 0.125, 1.0 / 6.0, 0.25, 1.0 / 3.0, 0.5, 1.0];
const MODES: [&str; 3] = ["Poly", "Mono", "Legato"];

pub const POSITION: usize = 0;
pub const SPRAY: usize = 1;
pub const SPEED: usize = 2;
pub const LOOP: usize = 3;
pub const TIME: usize = 4;
pub const DENSITY: usize = 5;
pub const BEATS: usize = 6;
pub const EDGE: usize = 7;
pub const SCATTER: usize = 8;
pub const OCTAVES: usize = 9;
pub const BACKWARDS: usize = 10;
pub const SPREAD: usize = 11;
pub const ROOT: usize = 12;
pub const FOLLOW: usize = 13;
const FILTER: usize = 14;
const CUTOFF: usize = 15;
const RESONANCE: usize = 16;
const SWEEP: usize = 17;
const SWEEP_TIME: usize = 18;
const ATTACK: usize = 19;
const DECAY: usize = 20;
const SUSTAIN: usize = 21;
const RELEASE: usize = 22;
const LFO_RATE: usize = 23;
const LFO_POSITION: usize = 24;
const VIBRATO: usize = 25;
pub const MODE: usize = 26;
pub const GLIDE: usize = 27;
const TUNE: usize = 28;
const VELOCITY: usize = 29;
const CHORUS: usize = 30;
const VOLUME: usize = 31;

pub const KNOBS: [Knob; 32] = [
    knob("Position", 0.0, 1.0, 0.1, Shown::Percent),
    knob("Spray", 0.0, 1.0, 0.25, Shown::Percent),
    knob("Speed", -2.0, 2.0, 0.0, Shown::Times),
    choice("At its end", &LOOPS, 1),
    knob("Grain time", 0.01, 0.5, 0.11, Shown::Seconds),
    knob("Density", 0.0, 1.0, 0.55, Shown::Percent),
    choice("Grain beats", &SYNC, 0),
    knob("Edge", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Pitch scatter", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Octaves", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Backwards", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Spread", 0.0, 1.0, 0.6, Shown::Percent),
    knob("Root key", 0.0, 127.0, 60.0, Shown::Pitch),
    knob("Follow keys", 0.0, 1.0, 1.0, Shown::Percent),
    choice("Filter", &TYPES, 0),
    knob("Cutoff", 16.0, 136.0, 120.0, Shown::Pitch),
    knob("Resonance", 0.0, 1.0, 0.1, Shown::Percent),
    knob("Sweep", -8.0, 8.0, 0.0, Shown::Octaves),
    knob("Sweep time", 0.0, 1.0, 0.4, Shown::Time),
    knob("Attack", 0.0, 1.0, 0.2, Shown::Time),
    knob("Decay", 0.0, 1.0, 0.4, Shown::Time),
    knob("Sustain", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Release", 0.0, 1.0, 0.45, Shown::Time),
    knob("LFO rate", -6.0, 4.0, -2.0, Shown::Rate),
    knob("LFO to position", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Vibrato", 0.0, 1.0, 0.0, Shown::Percent),
    choice("Mode", &MODES, 0),
    knob("Glide", 0.0, 1.0, 0.0, Shown::Time),
    knob("Tune", -24.0, 24.0, 0.0, Shown::Semitones),
    knob("Velocity", 0.0, 1.0, 0.6, Shown::Percent),
    knob("Chorus", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Volume", -60.0, 6.0, -6.0, Shown::Decibels),
];
pub const PARAMS: [Desc; KNOBS.len()] = descs(&KNOBS);
pub const GROUPS: [Group; 5] =
    groups([("Grains", 14), ("Filter", 5), ("Volume envelope", 4), ("LFO", 3), ("Voice", 6)]);

/// The most grains of a note at once; the densest cloud asks for eight.
const MOST: usize = 12;
/// Seconds either side of its place that a grain is thrown, at the spray's most.
const THROWN: f32 = 0.6;

/// A piece of the sample as it sounds.
#[derive(Clone, Copy, Debug, Default)]
struct Grain {
    /// The frame it reads, and how far that moves each frame.
    at: f64,
    step: f64,
    /// Frames to go before it starts; frames played, and to play in all.
    wait: u32,
    age: u32,
    len: u32,
    gains: [f32; 2],
}

/// What the grains of a tick have in common: where in the sample, how much faster than it was, how many frames long,
/// and the rate they are played at.
#[derive(Clone, Copy)]
struct Throw {
    place: f64,
    ratio: f64,
    len: f32,
    rate: f32,
}

#[derive(Debug)]
pub struct Voice {
    age: f32,
    turns: f64,
    env: Envelope,
    /// Where in the sample the cloud is, in its frames, and which way it goes.
    place: f64,
    back: bool,
    over: bool,
    grains: [Grain; MOST],
    /// Frames until the next one starts.
    next: f32,
    noise: Noise,
    filter: Filter,
}

/// The knobs worked out, and the sample.
#[derive(Debug)]
pub struct Cloud {
    sample: Option<Arc<Sample>>,
    p: [f32; KNOBS.len()],
    env: Slopes,
}

pub type Grains = Poly<Cloud>;

pub fn new(rate: f32, sample: Option<Arc<Sample>>) -> Grains {
    let sample = sample.filter(|s| s.len() > 8);
    Poly::new(rate, Cloud { sample, p: PARAMS.map(|d| d.default), env: Slopes::default() })
}

impl Voice {
    /// Moves the cloud's place on by `by` frames of the sample, turning or going round at the ends.
    fn walk(&mut self, by: f64, last: f64, round: u8) {
        self.place += if self.back { -by } else { by };
        if (0.0..=last).contains(&self.place) {
            return;
        }
        match round {
            0 => {
                self.over = true;
                self.place = self.place.clamp(0.0, last);
            }
            1 => self.place = self.place.rem_euclid(last.max(1.0)),
            _ => {
                self.back = self.place > last;
                self.place = if self.back { 2.0 * last - self.place } else { -self.place }.clamp(0.0, last);
            }
        }
    }
}

impl Cloud {
    /// A grain that starts `wait` frames into the tick, thrown about `place`.
    fn grain(&self, v: &mut Voice, s: &Sample, wait: u32, throw: Throw) {
        let (p, Throw { place, ratio, len, rate }) = (&self.p, throw);
        // Every draw is made whether or not it is used, so a knob changes only what it is for.
        let [thrown, keys, octave, back, side] = [0; 5].map(|_| v.noise.white());
        let Some(g) = v.grains.iter_mut().find(|g| g.age >= g.len) else { return };
        let octaves =
            if (octave * 0.5 + 0.5) < p[OCTAVES] { if octave > p[OCTAVES] - 1.0 { 12.0 } else { -12.0 } } else { 0.0 };
        let key = 12.0 * p[SCATTER] * p[SCATTER] * keys + octaves;
        let step = ratio * f64::from(fast_exp2(key / 12.0)) * f64::from(s.rate / rate);
        let back = back * 0.5 + 0.5 < p[BACKWARDS];
        let reach = step * f64::from(len);
        let last = (s.len() - 1) as f64;
        let at = place + f64::from(p[SPRAY] * p[SPRAY] * THROWN * thrown * s.rate);
        // The middle of the grain is what is at its place, and all of it is in the sample where that can be.
        let from = (at - reach * 0.5).clamp(0.0, (last - reach).max(0.0));
        let lean = side * p[SPREAD];
        *g = Grain {
            at: if back { (from + reach).min(last) } else { from },
            step: if back { -step } else { step },
            wait,
            age: 0,
            len: len as u32,
            gains: [(1.0 - lean).min(1.0), (1.0 + lean).min(1.0)],
        };
    }
}

/// The two sides of `s` at `at`, by a curve through the four frames about it.
#[inline]
fn read(s: &Sample, at: f64) -> [f32; 2] {
    let i = at as usize;
    let t = (at - i as f64) as f32;
    let side = |x: &[f32]| {
        let near = |k: usize| x.get(k).copied().unwrap_or(0.0);
        let (a, b, c, d) = (near(i.saturating_sub(1)), near(i), near(i + 1), near(i + 2));
        let (u, v) = (c - a, d - b);
        b + t * 0.5 * (u + t * (6.0 * (c - b) - 2.0 * u - v + t * (4.0 * (b - c) + u + v)))
    };
    [side(&s.left), side(&s.right)]
}

impl Model for Cloud {
    type Voice = Voice;
    const PARAMS: &'static [Desc] = &PARAMS;
    const COMMON: Common = Common { mode: MODE, glide: GLIDE, chorus: CHORUS, volume: VOLUME };

    fn read(&mut self, knobs: &[f32], rate: f32) {
        self.p.copy_from_slice(knobs);
        let frames = |t: f32| seconds(t) * rate;
        self.env = Slopes {
            attack: frames(knobs[ATTACK]),
            decay: frames(knobs[DECAY]),
            sustain: knobs[SUSTAIN],
            release: frames(knobs[RELEASE]) + 0.004 * rate,
            decay_bend: 0.5,
            ..Slopes::default()
        };
    }

    fn voice() -> Voice {
        Voice {
            age: 0.0,
            turns: 0.0,
            env: Envelope::default(),
            place: 0.0,
            back: false,
            over: false,
            grains: [Grain::default(); MOST],
            next: 0.0,
            noise: Noise::default(),
            filter: Filter::new(),
        }
    }

    fn start(&self, v: &mut Voice) {
        (v.turns, v.next, v.env) = (0.0, 0.0, Envelope::default());
        v.grains = [Grain::default(); MOST];
        v.filter.reset();
        self.gate(v);
    }

    fn gate(&self, v: &mut Voice) {
        v.env.start();
        (v.age, v.over, v.back) = (0.0, false, self.p[SPEED] < 0.0);
        let last = self.sample.as_ref().map_or(0, |s| s.len() - 1) as f64;
        v.place = f64::from(self.p[POSITION]) * last;
        if v.back && v.place == 0.0 {
            // Backwards from its start it would be over at once.
            v.place = last;
        }
    }

    fn release(&self, v: &mut Voice) {
        v.env.release();
    }

    fn hurry(&self, v: &mut Voice, by: f32) {
        v.env.hurry = by.max(-0.95);
    }

    fn run(&self, v: &mut Voice, note: &Note, t: Tick, out: &mut Pair) -> Option<f32> {
        let s = self.sample.as_deref()?;
        let (p, n, frames) = (&self.p, t.n, t.n as f32);
        v.age += frames;
        let env = v.env.run(&self.env, frames);
        if v.env.is_idle() {
            return None;
        }
        v.turns += f64::from(p[LFO_RATE].exp2() * frames / t.rate);
        let sway = lfo(0, v.turns, 0, &[0.0; 16]);
        let last = (s.len() - 1) as f64;
        if p[SPEED] != 0.0 && !v.over {
            v.walk(f64::from(p[SPEED].abs() * frames * s.rate / t.rate), last, p[LOOP].round() as u8);
        }
        // A knob turned while it stands still moves the notes that sound.
        let stands = if p[SPEED] == 0.0 { f64::from(p[POSITION]) * last } else { v.place };
        let place = (stands + f64::from(sway * p[LFO_POSITION] * p[LFO_POSITION] * 0.5) * last).clamp(0.0, last);
        let key = (note.pitch - p[ROOT]) * p[FOLLOW] + note.bend + p[TUNE] + sway * p[VIBRATO].powi(3) * 12.0;
        let ratio = f64::from((key / 12.0).exp2()).min(16.0);
        let beats = SYNC_BEATS[(p[BEATS].round() as usize).min(SYNC_BEATS.len() - 1)];
        let over = if beats > 0.0 { 1.0 } else { fast_exp2(3.0 * p[DENSITY]) };
        let whole = (p[TIME] * t.rate).max(32.0);
        let gap = if beats > 0.0 { (beats * 60.0 / f64::from(t.bpm)) as f32 * t.rate } else { whole / over };
        // No longer than there is room for, or every few would be missing.
        let len = whole.min(gap.max(16.0) * (MOST - 1) as f32);
        while v.next < frames && !v.over {
            let wait = v.next.max(0.0) as u32;
            self.grain(v, s, wait, Throw { place, ratio, len, rate: t.rate });
            // Thrown apart in time too, or a cloud would hum at its own rate; in time with the song it is not.
            let loose = if beats > 0.0 { 0.0 } else { 0.5 * p[SPRAY].sqrt() * v.noise.white() };
            v.next += (gap * (1.0 + loose)).max(16.0);
        }
        v.next -= frames;

        // Grains that do not agree add up to the root of their number.
        let even = (len / gap).max(1.0).powf(-0.5) * 1.2;
        // From a round window to one that is flat with short sides.
        let steep = 1.0 + 15.0 * p[EDGE] * p[EDGE];
        for g in v.grains.iter_mut().filter(|g| g.age < g.len) {
            let from = (g.wait as usize).min(n);
            g.wait -= from as u32;
            let turn = 0.5 / g.len as f32;
            for i in from..n {
                if g.age >= g.len {
                    break;
                }
                let rise = (fast_sin((g.age as f32 + 0.5) * turn) * steep).min(1.0);
                let x = read(s, g.at.max(0.0));
                let level = rise * rise * even;
                out[0][i] += x[0] * level * g.gains[0];
                out[1][i] += x[1] * level * g.gains[1];
                g.at += g.step;
                g.age += 1;
            }
        }
        let kind = p[FILTER].round() as u8;
        if kind != 0 {
            let left = (1.0 - v.age / (seconds(p[SWEEP_TIME]) * t.rate).max(1.0)).max(0.0).powi(2);
            let cutoff = p[CUTOFF] + p[SWEEP] * 12.0 * left + 24.0 * note.slide;
            let knobs = Knobs { kind, hz: key_to_hz(cutoff), res: p[RESONANCE], drive: 0.0, shape: 0, mix: 1.0 };
            v.filter.run(&knobs, out, n, true, t.rate);
        }
        if v.over && v.grains.iter().all(|g| g.age >= g.len) {
            return None;
        }
        Some(env * (1.0 - p[VELOCITY] * (1.0 - note.velocity)) * (1.0 + 0.4 * note.pressure))
    }
}

const _: () = assert!(TICK <= 64);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instrument::Instrument;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;

    /// Two seconds: a low tone in the first, a high one in the second.
    fn two() -> Arc<Sample> {
        let tone = |i: usize| {
            let hz = if i < 48_000 { 220.0 } else { 880.0 };
            0.5 * (std::f32::consts::TAU * hz * i as f32 / RATE).sin()
        };
        Arc::new(Sample::mono(RATE, (0..96_000).map(tone).collect()))
    }

    fn cloud(knobs: &[(usize, f32)]) -> Grains {
        let mut g = new(RATE, Some(two()));
        for &(i, v) in [(ATTACK, 0.0), (SPREAD, 0.0), (VOLUME, 0.0), (RELEASE, 0.2)].iter().chain(knobs) {
            g.set(i, v);
        }
        g
    }

    fn render(g: &mut Grains, frames: usize) -> [Vec<f32>; 2] {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(100).zip(r.chunks_mut(100)) {
                g.render(l, r);
            }
        });
        [l, r]
    }

    /// The pitch heard, by its crossings.
    fn pitch(x: &[f32]) -> f32 {
        x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32 * RATE / x.len() as f32
    }

    fn heard(knobs: &[(usize, f32)], key: u8, skip: usize) -> f32 {
        let mut g = cloud(knobs);
        g.note_on(key, 1.0);
        render(&mut g, skip);
        pitch(&render(&mut g, 12_000)[0])
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn it_stands_where_it_is_put_and_plays_in_tune_on_any_key() {
        let near = |a: f32, b: f32| (a / b - 1.0).abs() < 0.06;
        // Long grains with none thrown: nearly the tone itself.
        let still = [(SPRAY, 0.0), (TIME, 0.4), (DENSITY, 0.7)];
        let at = |more: &[(usize, f32)], key: u8| heard(&[&still, more].concat(), key, 9600);
        assert!(near(at(&[(POSITION, 0.25)], 60), 220.0), "{}", at(&[(POSITION, 0.25)], 60));
        assert!(near(at(&[(POSITION, 0.75)], 60), 880.0));
        assert!(near(at(&[(POSITION, 0.25)], 72), 440.0), "an octave up, from the same place");
        assert!(near(at(&[(POSITION, 0.25), (FOLLOW, 0.0)], 72), 220.0));
        assert!(near(at(&[(POSITION, 0.25), (ROOT, 48.0)], 60), 440.0));
        assert!(near(at(&[(POSITION, 0.25), (BACKWARDS, 1.0)], 60), 220.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn it_goes_through_the_sample_at_its_own_speed_whatever_the_key() {
        let run = [(SPRAY, 0.0), (TIME, 0.2), (POSITION, 0.0), (LOOP, 0.0)];
        let at = |speed: f32, key: u8, skip: usize| heard(&[&run[..], &[(SPEED, speed)]].concat(), key, skip);
        assert!(at(1.0, 60, 24_000) < 260.0 && at(1.0, 60, 60_000) > 800.0);
        assert!((400.0..480.0).contains(&at(1.0, 72, 24_000)), "higher, no sooner: {}", at(1.0, 72, 24_000));
        assert!(at(0.5, 60, 60_000) < 260.0, "half as fast");
        assert!(at(-1.0, 60, 12_000) > 800.0, "from its end");
        // Through once, it is over; round, it is not.
        let mut g = cloud(&[(SPEED, 2.0), (LOOP, 0.0), (POSITION, 0.0)]);
        g.note_on(60, 1.0);
        render(&mut g, 90_000);
        assert!(g.idle());
        for way in [1.0, 2.0] {
            let mut g = cloud(&[(SPEED, -2.0), (LOOP, way)]);
            g.note_on(60, 1.0);
            render(&mut g, 200_000);
            assert!(render(&mut g, 9600)[0].iter().any(|v| v.abs() > 0.05), "{way}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn long_grains_on_a_short_beat_leave_no_holes() {
        let mut g = cloud(&[(BEATS, 1.0), (TIME, 0.5), (SPRAY, 0.0), (POSITION, 0.25)]);
        g.note_on(60, 1.0);
        render(&mut g, 48_000);
        let x = render(&mut g, 48_000)[0].clone();
        let looks: Vec<f32> = x.chunks(2400).map(|c| c.iter().fold(0.0f32, |m, v| m.max(v.abs()))).collect();
        let (low, high) = looks.iter().fold((f32::MAX, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(low > high * 0.3, "{looks:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_dense_cloud_is_no_louder_than_a_thin_one_and_a_note_let_go_ends() {
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let loud = |density: f32| {
            let mut g = cloud(&[(DENSITY, density), (SPRAY, 0.6), (POSITION, 0.2)]);
            g.note_on(60, 1.0);
            render(&mut g, 9600);
            rms(&render(&mut g, 24_000)[0])
        };
        let (thin, dense) = (loud(0.35), loud(1.0));
        assert!((0.5..2.0).contains(&(dense / thin)), "{thin} {dense}");
        let mut g = cloud(&[]);
        g.note_on(60, 1.0);
        render(&mut g, 4800);
        g.note_off(60);
        render(&mut g, 9600);
        assert!(g.idle());
        let mut none = new(RATE, None);
        none.note_on(60, 1.0);
        render(&mut none, 480);
        assert!(none.idle(), "without a sample it is silent");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_is_heard() {
        let knobs = [
            (SPEED, 0.5),
            (SCATTER, 0.3),
            (OCTAVES, 0.3),
            (BACKWARDS, 0.3),
            (FILTER, 2.0),
            (CUTOFF, 90.0),
            (SWEEP, 2.0),
            (DECAY, 0.2),
            (SUSTAIN, 0.6),
            (LFO_RATE, 2.0),
            (LFO_POSITION, 0.3),
            (VIBRATO, 0.4),
            (MODE, 1.0),
            (GLIDE, 0.15),
            (CHORUS, 0.3),
            (POSITION, 0.8),
        ];
        let phrase = |turned: &[(usize, f32)]| {
            let mut g = new(RATE, Some(two()));
            knobs.iter().chain(turned).for_each(|&(i, v)| g.set(i, v));
            g.note_on(55, 0.6);
            let mut out = render(&mut g, 9600).concat();
            g.note_on(62, 0.9);
            out.extend(render(&mut g, 60_000).concat());
            g.note_off(62);
            g.note_off(55);
            out.extend(render(&mut g, 9600).concat());
            out
        };
        let plain = phrase(&[]);
        assert!(plain == phrase(&[]) && plain.iter().all(|v| v.is_finite()));
        for (i, d) in PARAMS.iter().enumerate() {
            let heard = [d.min, d.max, (d.min + d.max) * 0.5]
                .iter()
                .any(|v| phrase(&[(i, *v)]).iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3));
            assert!(heard, "{} does nothing", d.name);
        }
    }
}
