//! Effects that play with the beat: a sixteen-step gate, and stutters, reverses, tape stops and scratches.

use super::kit::{Glide, Line, Pair, blend, mix};
use super::{Block, Effect, MOST, store};
use crate::dsp::{Svf, coef, fast_sin};
use crate::param::{Desc, desc};

/// The steps of a [`StepGate`].
pub const GATE_STEPS: usize = 16;

pub const STEP_GATE_PARAMS: [Desc; GATE_STEPS + 10] = [
    desc("Step 1", 0.0, 1.0, 1.0),
    desc("Step 2", 0.0, 1.0, 0.0),
    desc("Step 3", 0.0, 1.0, 1.0),
    desc("Step 4", 0.0, 1.0, 0.6),
    desc("Step 5", 0.0, 1.0, 0.0),
    desc("Step 6", 0.0, 1.0, 1.0),
    desc("Step 7", 0.0, 1.0, 0.6),
    desc("Step 8", 0.0, 1.0, 0.0),
    desc("Step 9", 0.0, 1.0, 1.0),
    desc("Step 10", 0.0, 1.0, 0.0),
    desc("Step 11", 0.0, 1.0, 1.0),
    desc("Step 12", 0.0, 1.0, 0.6),
    desc("Step 13", 0.0, 1.0, 0.0),
    desc("Step 14", 0.0, 1.0, 1.0),
    desc("Step 15", 0.0, 1.0, 1.0),
    desc("Step 16", 0.0, 1.0, 0.6),
    desc("Step beats", 0.0625, 1.0, 0.25),
    desc("Steps", 1.0, 16.0, 16.0),
    desc("Length", 0.05, 1.0, 0.75),
    desc("Smooth", 0.0, 1.0, 0.1),
    desc("Swing", 0.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Moves", 0.0, 2.0, 0.0),
    desc("Shut freq", 40.0, 5000.0, 200.0),
    desc("Open freq", 200.0, 20_000.0, 6000.0),
    desc("Resonance", 0.0, 1.0, 0.4),
];

/// What a [`StepGate`]'s pattern moves.
pub const STEP_MOVES: [&str; 3] = ["Level", "Filter", "Both"];

/// Frames between two looks at where the filter is.
const LOOK: usize = 16;

/// A pattern of up to sixteen steps that a held sound is played through, in time with the song: each opens its level,
/// a low pass, or both. It lets the sound by while the song stands still.
#[derive(Debug)]
pub struct StepGate {
    rate: f32,
    p: [f32; GATE_STEPS + 10],
    gain: f32,
    low: Svf,
    wet: Glide,
}

impl StepGate {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: STEP_GATE_PARAMS.map(|d| d.default), gain: 1.0, low: Svf::default(), wet: Glide::default() }
    }

    /// The level the pattern has at `beat`.
    fn level(&self, beat: f64) -> f32 {
        let [step, steps, length, _, swing] = std::array::from_fn(|i| self.p[GATE_STEPS + i]);
        // Two steps at a time, the second of them late by the swing.
        let at = beat / f64::from(step);
        let pair = (at * 0.5).floor();
        let within = (at - pair * 2.0) as f32;
        let turn = 1.0 + swing / 3.0;
        let (second, into, long) = if within < turn { (0, within, turn) } else { (1, within - turn, 2.0 - turn) };
        let i = (pair as i64 * 2 + second).rem_euclid(steps.round() as i64) as usize;
        if into < length * long { self.p[i] } else { 0.0 }
    }
}

impl Effect for StepGate {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &STEP_GATE_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let slow = coef(0.6 + 30.0 * self.p[GATE_STEPS + 3], self.rate);
        let wet = self.wet.to(self.p[GATE_STEPS + 5], n);
        let step = b.transport.bpm / 60.0 / f64::from(self.rate);
        let mut open = [1.0; MOST];
        for (i, open) in open[..n].iter_mut().enumerate() {
            let to = if b.transport.playing { self.level(b.transport.beat + i as f64 * step) } else { 1.0 };
            self.gain = to + (self.gain - to) * slow;
            *open = self.gain;
        }
        let [moves, shut, wide, resonance] = std::array::from_fn(|i| self.p[GATE_STEPS + 6 + i]);
        let moves = moves.round() as u32;
        if moves > 0 && b.transport.playing {
            let mut dry = [[0.0; MOST]; 2];
            dry[0][..n].copy_from_slice(b.left);
            dry[1][..n].copy_from_slice(b.right);
            for from in (0..n).step_by(LOOK) {
                let to = (from + LOOK).min(n);
                // By ratio, as the ear hears it.
                let hz = shut * (wide / shut).powf(open[from]);
                self.low.set(hz, resonance, self.rate);
                self.low.process(&mut b.left[from..to], &mut b.right[from..to], |o| o.low);
            }
            blend(b.left, &dry[0], wet);
            blend(b.right, &dry[1], wet);
        }
        if moves != 1 {
            for i in 0..n {
                let g = mix(1.0, open[i], wet.at(i));
                b.left[i] *= g;
                b.right[i] *= g;
            }
        }
    }

    fn tail(&self) -> usize {
        0
    }
}

pub const BEAT_PARAMS: [Desc; 6] = [
    desc("Does", 0.0, 5.0, 1.0),
    desc("Slice beats", 0.0625, 2.0, 0.25),
    desc("For beats", 0.25, 16.0, 1.0),
    desc("Every beats", 0.5, 32.0, 4.0),
    desc("Fade", 0.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// What a [`Beat`] does with the sound it kept.
pub const BEAT_DOES: [&str; 6] = ["Nothing", "Stutter", "Reverse", "Tape stop", "Half speed", "Scratch"];

/// The longest it looks back, in seconds.
const BACK: f64 = 8.0;
/// Frames each jump is faded over.
const EDGE: f64 = 96.0;

/// Takes over the last beats of every few and plays them again: stuttered, backwards, slowing to a stop, at half
/// speed or scratched.
#[derive(Debug)]
pub struct Beat {
    rate: f32,
    p: [f32; 6],
    line: Line,
    /// How far the effect has taken over from the live sound, 0 to 1.
    on: f32,
    wet: Glide,
}

impl Beat {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: BEAT_PARAMS.map(|d| d.default),
            line: Line::new((f64::from(rate) * BACK) as usize + 8),
            on: 0.0,
            wet: Glide::default(),
        }
    }

    /// How many frames back to read and how loud, `k` frames into a turn of `long` frames cut into slices.
    fn back(&self, k: f64, slice: f64, long: f64) -> (f64, f32) {
        let part = (k / slice).floor();
        let j = k - part * slice;
        let edges = ((j / EDGE).min((slice - j) / EDGE)).clamp(0.0, 1.0) as f32;
        let fade = 1.0 - self.p[4] * (k / long) as f32;
        match self.p[0].round() as u32 {
            // The first slice is still the live sound.
            1 if part == 0.0 => (0.0, ((slice - j) / EDGE).clamp(0.0, 1.0) as f32),
            1 => ((part * slice).round(), edges * fade),
            2 => (2.0 * j.floor() + 1.0, edges * fade),
            3 => {
                // The speed falls in a line, so the place it has got to is behind by the square of the time.
                let u = k / long;
                (k * u * 0.5, (1.0 - u as f32).powf(0.3))
            }
            4 => (j * 0.5, edges * fade),
            _ => {
                // Pushed forward and pulled back once a slice.
                let turn = (j / slice) as f32;
                (slice * f64::from(0.5 - 0.5 * fast_sin(turn + 0.25)) * 0.8, fade)
            }
        }
    }
}

impl Effect for Beat {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &BEAT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [does, slice, length, every, _, wet] = self.p;
        let wet = self.wet.to(wet, n);
        let t = b.transport;
        let beat = f64::from(self.rate) * 60.0 / t.bpm.max(1.0);
        // In frames, as much as is kept.
        let slice = (f64::from(slice) * beat).min(BACK * 0.45 * f64::from(self.rate));
        let long = f64::from(length.min(every)) * beat;
        let start = f64::from(every - length.min(every)) * beat;
        let every = f64::from(every) * beat;
        let runs = does >= 0.5 && t.playing;
        for i in 0..n {
            let live: Pair = [b.left[i], b.right[i]];
            self.line.push(live);
            let into = (t.beat * beat + i as f64).rem_euclid(every) - start;
            let on = runs && into >= -0.5;
            self.on = (self.on + if on { 1.0 } else { -1.0 } / EDGE as f32).clamp(0.0, 1.0);
            if self.on == 0.0 {
                continue;
            }
            // Past its end it fades out from where it stopped.
            let k = if on { into.max(0.0) } else { long };
            let (back, level) = self.back(k, slice, long);
            let back = back.min(BACK * f64::from(self.rate));
            let whole = back as usize;
            let part = (back - whole as f64) as f32;
            let (x, y) = (self.line.whole(whole), self.line.whole(whole + 1));
            let amount = self.on * wet.at(i);
            b.left[i] = mix(live[0], mix(x[0], y[0], part) * level, amount);
            b.right[i] = mix(live[1], mix(x[1], y[1], part) * level, amount);
        }
    }

    fn reset(&mut self) {
        self.line.clear();
        self.on = 0.0;
    }

    fn tail(&self) -> usize {
        (f64::from(self.rate) * BACK) as usize
    }
}

pub const REPLAY_PARAMS: [Desc; GATE_STEPS + 5] = [
    desc("Step 1", 0.0, 16.0, 0.0),
    desc("Step 2", 0.0, 16.0, 0.0),
    desc("Step 3", 0.0, 16.0, 2.0),
    desc("Step 4", 0.0, 16.0, 2.0),
    desc("Step 5", 0.0, 16.0, 0.0),
    desc("Step 6", 0.0, 16.0, 0.0),
    desc("Step 7", 0.0, 16.0, 0.0),
    desc("Step 8", 0.0, 16.0, 3.0),
    desc("Step 9", 0.0, 16.0, 0.0),
    desc("Step 10", 0.0, 16.0, 0.0),
    desc("Step 11", 0.0, 16.0, 2.0),
    desc("Step 12", 0.0, 16.0, 2.0),
    desc("Step 13", 0.0, 16.0, 0.0),
    desc("Step 14", 0.0, 16.0, 4.0),
    desc("Step 15", 0.0, 16.0, 4.0),
    desc("Step 16", 0.0, 16.0, 4.0),
    desc("Step beats", 0.0625, 1.0, 0.25),
    desc("Steps", 1.0, 16.0, 16.0),
    desc("Plays", 0.0, 3.0, 0.0),
    desc("Smooth", 0.0, 1.0, 0.1),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// How a [`Replay`] plays each step it goes back for.
pub const REPLAY_PLAYS: [&str; 4] = ["As it was", "Backwards", "Half speed", "Double speed"];

/// A pattern over time: each step says how many steps back its sound comes from, so a loop is cut up and put together
/// anew while it plays. A step at 0 is the live sound.
#[derive(Debug)]
pub struct Replay {
    rate: f32,
    p: [f32; GATE_STEPS + 5],
    line: Line,
    wet: Glide,
}

impl Replay {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: REPLAY_PARAMS.map(|d| d.default),
            line: Line::new((f64::from(rate) * BACK) as usize + 8),
            wet: Glide::default(),
        }
    }
}

impl Effect for Replay {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &REPLAY_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [step, steps, plays, smooth, wet] = std::array::from_fn(|i| self.p[GATE_STEPS + i]);
        let wet = self.wet.to(wet, b.left.len());
        let t = b.transport;
        let long = f64::from(step) * f64::from(self.rate) * 60.0 / t.bpm.max(1.0);
        let edge = (EDGE * (0.3 + 6.0 * f64::from(smooth))).min(long * 0.4);
        let at = t.beat / f64::from(step) * long;
        for i in 0..b.left.len() {
            let live: Pair = [b.left[i], b.right[i]];
            self.line.push(live);
            if !t.playing {
                continue;
            }
            let read = |k: f64, into: f64| -> Pair {
                let place = (k as i64).rem_euclid(steps.round() as i64) as usize;
                let back = f64::from(self.p[place].round()) * long;
                if back == 0.0 {
                    return live;
                }
                let far = match plays.round() as u32 {
                    1 => back + 2.0 * into - long,
                    2 => back + 0.5 * into,
                    3 => back - into,
                    _ => back,
                };
                let far = far.clamp(0.0, BACK * f64::from(self.rate));
                let whole = far as usize;
                let part = (far - whole as f64) as f32;
                let (x, y) = (self.line.whole(whole), self.line.whole(whole + 1));
                [mix(x[0], y[0], part), mix(x[1], y[1], part)]
            };
            // The step that plays, over the one before it, which goes on a moment as it fades out.
            let now = at + i as f64;
            let k = (now / long).floor();
            let into = now - k * long;
            let mut y = read(k, into);
            if into < edge {
                let before = read(k - 1.0, into + long);
                let up = (into / edge) as f32;
                y = [mix(before[0], y[0], up), mix(before[1], y[1], up)];
            }
            b.left[i] = mix(live[0], y[0], wet.at(i));
            b.right[i] = mix(live[1], y[1], wet.at(i));
        }
    }

    fn reset(&mut self) {
        self.line.clear();
    }

    fn tail(&self) -> usize {
        (f64::from(self.rate) * BACK) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_gate_plays_its_pattern_in_time() {
        // Sixteenths at 120 BPM are 6000 frames; on, off, half.
        let mut knobs: Vec<(usize, f32)> = (0..GATE_STEPS).map(|i| (i, 0.0)).collect();
        knobs.extend([(0, 1.0), (2, 0.5), (17, 4.0), (18, 0.5), (19, 0.0)]);
        let mut fx = made(EffectKind::StepGate, &knobs);
        let out = through(fx.as_mut(), &vec![1.0; 48_000]).0;
        assert!(out[1500] > 0.99 && out[4500] < 0.01, "half a step long");
        assert!(out[7500] < 0.01 && (out[13_500] - 0.5).abs() < 0.01 && out[19_500] < 0.01);
        assert!(out[25_500] > 0.99, "four steps, then over again");
        fx.set(20, 1.0);
        let swung = through(fx.as_mut(), &vec![1.0; 24_000]).0;
        assert!(swung[13_500] > 0.45 && swung[3500] > 0.99, "swung steps last longer: {}", swung[3500]);
    }

    /// A ramp, so a sample tells when it was played.
    fn clock(n: usize) -> Vec<f32> {
        (0..n).map(|i| i as f32 / 1e6).collect()
    }

    fn at(x: f32) -> i32 {
        (x * 1e6).round() as i32
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_stutter_repeats_its_slice_at_the_end_of_the_bar() {
        // The last beat of four at 120 BPM starts at 72000; slices of a quarter of it are 6000.
        let mut fx = made(EffectKind::Beat, &[]);
        let out = through(fx.as_mut(), &clock(100_000)).0;
        assert_eq!(at(out[50_000]), 50_000);
        for k in 0..4 {
            assert_eq!(at(out[72_000 + k * 6000 + 3000]), 75_000, "repeat {k}");
        }
        assert_eq!(at(out[97_000]), 97_000, "then the song goes on");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn each_trick_reads_where_it_should() {
        let read = |does: f32, frame: usize| {
            let mut fx = made(EffectKind::Beat, &[(0, does), (1, 0.5)]);
            at(through(fx.as_mut(), &clock(100_000)).0[frame])
        };
        assert_eq!(read(2.0, 72_000 + 5000), 72_000 - 5001, "backwards from the slice's start");
        assert_eq!(read(4.0, 72_000 + 5000), 72_000 + 2500, "half as far");
        let still = {
            let mut fx = made(EffectKind::Beat, &[(0, 3.0)]);
            through(fx.as_mut(), &vec![0.5; 100_000]).0
        };
        assert!(still[72_500] > 0.45 && still[95_900] < 0.15 && still[97_000] == 0.5);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn jumps_do_not_click_and_a_still_song_is_left_alone() {
        for (does, name) in BEAT_DOES.iter().enumerate().skip(1) {
            let mut fx = made(EffectKind::Beat, &[(0, does as f32)]);
            let x = sine(100.0, 0.5, 100_000);
            let out = through(fx.as_mut(), &x).0;
            let step = out.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
            assert!(step < 0.05, "{name}: {step}");
        }
        let mut fx = made(EffectKind::Beat, &[(3, 0.5), (2, 0.5)]);
        let (mut l, mut r) = ([0.3; 64], [0.3; 64]);
        fx.process(Block { left: &mut l, right: &mut r, key: None, transport: crate::fx::Transport::default() });
        assert_eq!(l, [0.3; 64]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_pattern_can_open_a_filter_instead() {
        let mut knobs: Vec<(usize, f32)> = (0..GATE_STEPS).map(|i| (i, (i % 2) as f32)).collect();
        knobs.extend([(18, 1.0), (19, 0.0), (22, 1.0), (23, 100.0), (24, 20_000.0), (25, 0.0)]);
        let mut fx = made(EffectKind::StepGate, &knobs);
        let x: Vec<f32> = sine(50.0, 0.3, 12_000).iter().zip(sine(5000.0, 0.3, 12_000)).map(|(a, b)| a + b).collect();
        let out = through(fx.as_mut(), &x).0;
        assert!(level_at(&out[1200..5800], 5000.0) < 0.01, "shut");
        assert!(level_at(&out[7200..11_800], 5000.0) > 0.27, "open: {}", level_at(&out[7200..11_800], 5000.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_replay_takes_each_step_from_where_it_says() {
        // Sixteenths at 120 BPM: 6000 frames. The third step plays the first, the fourth is live.
        let mut knobs: Vec<(usize, f32)> = (0..GATE_STEPS).map(|i| (i, 0.0)).collect();
        knobs.extend([(2, 2.0), (17, 4.0), (19, 0.0)]);
        let read = |plays: f32, frame: usize| {
            let mut knobs = knobs.clone();
            knobs.push((18, plays));
            let mut fx = made(EffectKind::Replay, &knobs);
            at(through(fx.as_mut(), &clock(48_000)).0[frame])
        };
        assert_eq!([read(0.0, 3000), read(0.0, 15_000), read(0.0, 21_000)], [3000, 3000, 21_000]);
        assert_eq!(read(0.0, 39_000), 27_000, "the pattern comes round again");
        assert!((read(1.0, 13_000) - 5000).abs() <= 1, "backwards: {}", read(1.0, 13_000));
        assert_eq!(read(2.0, 15_000), 1500);
        assert_eq!(read(3.0, 14_000), 4000);
        let mut fx = made(EffectKind::Replay, &[]);
        let out = through(fx.as_mut(), &sine(100.0, 0.5, 96_000)).0;
        let step = out.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.05, "no clicks: {step}");
    }
}
