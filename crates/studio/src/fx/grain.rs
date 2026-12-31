//! A cloud of grains: short pieces of the sound just heard, played again over each other.

use super::kit::{Glide, Pair, bend, hermite, mix};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::dsp::{Noise, db_to_gain, fast_exp2, fast_sin, pan_gains};
use crate::param::{Desc, desc};

pub const GRAIN_PARAMS: [Desc; 12] = [
    desc("Grain time", 10.0, 500.0, 90.0),
    desc("Density", 0.0, 1.0, 0.5),
    desc("Delay", 1.0, 1000.0, 100.0),
    desc("Spray", 0.0, 1.0, 0.3),
    desc("Semitones", -24.0, 24.0, 0.0),
    desc("Pitch spray", 0.0, 1.0, 0.0),
    desc("Reverse", 0.0, 1.0, 0.0),
    desc("Spread", 0.0, 1.0, 0.5),
    desc("Feedback", 0.0, 0.95, 0.0),
    desc("Freeze", 0.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 0.5),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const GRAIN_PRESETS: &[Preset] = &[
    Preset { name: "Cloud", knobs: &[(0, 120.0), (1, 0.75), (2, 200.0), (3, 0.6), (7, 1.0)] },
    Preset { name: "Octave halo", knobs: &[(0, 150.0), (1, 0.7), (3, 0.4), (4, 12.0), (8, 0.4), (10, 0.4)] },
    Preset { name: "Octave under", knobs: &[(0, 110.0), (1, 0.6), (2, 30.0), (3, 0.1), (4, -12.0)] },
    Preset { name: "Backwards", knobs: &[(0, 300.0), (2, 1.0), (3, 0.0), (6, 1.0), (7, 0.0), (10, 0.7)] },
    Preset { name: "Chop", knobs: &[(0, 30.0), (1, 0.25), (2, 1.0), (3, 0.0), (7, 0.0), (10, 1.0)] },
    Preset { name: "Scatter", knobs: &[(0, 30.0), (1, 0.3), (2, 60.0), (3, 1.0), (5, 0.5), (7, 1.0), (10, 0.6)] },
    Preset { name: "Detune", knobs: &[(0, 60.0), (1, 0.6), (2, 20.0), (3, 0.1), (5, 0.12), (7, 0.8)] },
];

/// The most grains sounding at once; the densest cloud asks for eight.
const VOICES: usize = 16;
/// Seconds of the past a grain may start in beyond Delay, at Spray's most.
const SPRAY: f32 = 1.0;
/// The fastest and slowest a grain plays against the sound that came in.
const FASTEST: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default)]
struct One {
    /// The frame it reads, counted from the effect's start, and how far that moves each frame.
    at: f64,
    step: f64,
    /// Frames played, and to play in all.
    age: u32,
    len: u32,
    gains: Pair,
}

/// Cuts the last seconds of sound into grains and plays them again: later, at another pitch, backwards, scattered
/// in time and over the stereo picture. Frozen, it stops listening and the cloud goes on from what it holds.
#[derive(Debug)]
pub struct Grain {
    rate: f32,
    p: [f32; 12],
    /// The past, a power of two long.
    past: Vec<Pair>,
    /// Frames taken in so far.
    now: u64,
    grains: [One; VOICES],
    live: usize,
    /// Frames until the next grain starts.
    wait: f32,
    noise: Noise,
    /// What the grains made a block ago, on its way back in.
    fed: [Pair; MOST],
    fed_at: usize,
    mix: Glide,
    out: Glide,
}

impl Grain {
    pub fn new(rate: f32) -> Self {
        // The farthest start, a backwards grain's whole reach at the fastest, and the time it plays for.
        let most = GRAIN_PARAMS[0].max * 0.001;
        let seconds = GRAIN_PARAMS[2].max * 0.001 + SPRAY + most * (FASTEST + 1.0);
        Self {
            rate,
            p: GRAIN_PARAMS.map(|d| d.default),
            past: vec![[0.0; 2]; ((seconds * rate) as usize + MOST + 8).next_power_of_two()],
            now: 0,
            grains: [One::default(); VOICES],
            live: 0,
            wait: 0.0,
            noise: Noise::default(),
            fed: [[0.0; 2]; MOST],
            fed_at: 0,
            mix: Glide::default(),
            out: Glide::default(),
        }
    }

    /// Starts a grain; `newest` is the last frame taken in.
    fn start(&mut self, newest: f64, frozen: bool) {
        let [time, density, delay, spray, semitones, pitch_spray, reverse, spread, ..] = self.p;
        let len = time * 0.001 * self.rate;
        let over = 0.5 * fast_exp2(4.0 * density);
        // Spray scatters the gaps between grains as well; on average they stay the same.
        let scatter = 1.0 + 0.9 * spray * self.noise.white();
        self.wait += len / over * scatter;
        // Every draw is made whether or not it is used, so the cloud is the same however full it is.
        let draws = [0; 4].map(|_| self.noise.white());
        if self.live == VOICES {
            return;
        }
        let key = semitones + 12.0 * pitch_spray * pitch_spray * draws[0];
        let ratio = fast_exp2(key / 12.0).clamp(1.0 / FASTEST, FASTEST);
        let back = 0.5 + 0.5 * draws[1] < reverse;
        // A grain faster than the sound comes in starts far enough back never to catch up with it.
        let room = match (back, frozen) {
            (true, _) => 0.0,
            (false, true) => ratio * len,
            (false, false) => (ratio - 1.0).max(0.0) * len,
        };
        let far = (delay * 0.001 * self.rate).round() + (spray * spray * SPRAY * self.rate * (0.5 + 0.5 * draws[2]));
        // Grains in step add up to their number, grains apart to its root.
        let loose = (4.0 * (spray + pitch_spray)).min(1.0);
        let level = (0.5 * over).max(1.0).powf(0.5 * loose - 1.0) * std::f32::consts::SQRT_2;
        let (left, right) = pan_gains(spread * draws[3]);
        self.grains[self.live] = One {
            at: newest - f64::from(far + room + 3.0),
            step: f64::from(if back { -ratio } else { ratio }),
            age: 0,
            len: (len as u32).max(16),
            gains: [left * level, right * level],
        };
        self.live += 1;
    }

    /// Adds every grain's next frames to `wet`; `limit` is the newest frame that can be read, moving on by `moves`.
    fn play(&mut self, wet: &mut [Pair], limit: f64, moves: f64) {
        let mask = self.past.len() - 1;
        for g in &mut self.grains[..self.live] {
            let n = wet.len().min((g.len - g.age) as usize);
            let turn = 0.5 / g.len as f32;
            for (k, w) in wet[..n].iter_mut().enumerate() {
                let at = g.at.min(limit + moves * k as f64);
                let whole = at.floor();
                let (i, f) = (whole as i64 as usize, (at - whole) as f32);
                let [a, b, c, d] =
                    [i.wrapping_sub(1), i, i.wrapping_add(1), i.wrapping_add(2)].map(|i| self.past[i & mask]);
                // A raised cosine: two of them half a grain apart add up to one.
                let window = fast_sin(turn * (g.age as f32 + 0.5));
                let window = window * window;
                for ch in 0..2 {
                    w[ch] += hermite([a[ch], b[ch], c[ch], d[ch]], f) * window * g.gains[ch];
                }
                g.at += g.step;
                g.age += 1;
            }
        }
        let mut kept = 0;
        for i in 0..self.live {
            if self.grains[i].age < self.grains[i].len {
                self.grains[kept] = self.grains[i];
                kept += 1;
            }
        }
        self.live = kept;
    }
}

impl Effect for Grain {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &GRAIN_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let (feedback, frozen) = (self.p[8], self.p[9] >= 0.5);
        let mask = self.past.len() - 1;
        if !frozen {
            for i in 0..n {
                let fed = self.fed[(self.fed_at + i) % MOST];
                self.past[(self.now as usize + i) & mask] =
                    [b.left[i] + feedback * bend(fed[0]), b.right[i] + feedback * bend(fed[1])];
            }
        }
        // A shorter grain time is taken up at once, not after the long gap the last one set.
        let gap = self.p[0] * 0.001 * self.rate / (0.5 * fast_exp2(4.0 * self.p[1]));
        self.wait = self.wait.min(2.0 * gap);
        let mut wet = [[0.0; 2]; MOST];
        let (first, moves) = if frozen { (self.now as f64 - 1.0, 0.0) } else { (self.now as f64, 1.0) };
        let mut from = 0;
        while from < n {
            let newest = first + moves * from as f64;
            if self.wait <= 0.0 {
                self.start(newest, frozen);
                continue;
            }
            let m = (self.wait.ceil() as usize).min(n - from);
            self.play(&mut wet[from..from + m], newest - 2.0, moves);
            self.wait -= m as f32;
            from += m;
        }
        let (wet_share, gain) = (self.mix.to(self.p[10], n), self.out.to(db_to_gain(self.p[11]), n));
        for (i, w) in wet[..n].iter().enumerate() {
            self.fed[(self.fed_at + i) % MOST] = *w;
            b.left[i] = mix(b.left[i], w[0], wet_share.at(i)) * gain.at(i);
            b.right[i] = mix(b.right[i], w[1], wet_share.at(i)) * gain.at(i);
        }
        self.fed_at = (self.fed_at + n) % MOST;
        if !frozen {
            self.now += n as u64;
        }
    }

    fn reset(&mut self) {
        self.past.fill([0.0; 2]);
        self.fed = [[0.0; 2]; MOST];
        (self.live, self.wait, self.noise) = (0, 0.0, Noise::default());
    }

    fn tail(&self) -> usize {
        if self.p[9] >= 0.5 {
            return usize::MAX;
        }
        // The farthest grain's start and length, and again for each time round that can still be heard.
        (self.rate * (2.5 + 30.0 * self.p[8])) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A cloud in step: no spray, two grains at a time, all of it heard.
    const EVEN: [(usize, f32); 3] = [(3, 0.0), (7, 0.0), (10, 1.0)];

    fn even(more: &[(usize, f32)]) -> Box<dyn Effect> {
        made(EffectKind::Grain, &[&EVEN[..], more].concat())
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn grains_in_step_give_the_past_back_whole() {
        let x = sine(220.0, 0.5, 24_000);
        let (l, r) = through(even(&[]).as_mut(), &x);
        // 100 ms and the three frames a read between samples needs.
        let late = 4803;
        assert!(peak(&l[..late]) < 1e-6);
        let off = l[late..].iter().zip(&x).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-4 && l == r, "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn grains_play_an_octave_up_or_down() {
        // A note that turns a whole number of times between two grains, so they stay in step at any pitch.
        let hz = 2000.0 / 9.0;
        let x = sine(hz, 0.5, 48_000);
        for (semitones, heard) in [(12.0, 2.0 * hz), (-12.0, 0.5 * hz)] {
            let out = through(even(&[(4, semitones)]).as_mut(), &x).0;
            let (there, before) = (level_at(&out[24_000..], heard), level_at(&out[24_000..], hz));
            assert!((there - 0.5).abs() < 0.01 && before < 0.005, "{semitones}: {there} {before}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn backwards_grains_play_what_came_later_first() {
        let mut x = vec![0.0; 96_000];
        (x[30_000], x[30_480]) = (1.0, 0.25);
        let out = through(even(&[(0, 500.0), (6, 1.0)]).as_mut(), &x).0;
        let top = (0..out.len()).max_by(|a, b| out[*a].abs().total_cmp(&out[*b].abs())).unwrap();
        let second = out[top - 480] / out[top];
        assert!(out[top] > 0.5 && (0.2..0.3).contains(&second) && out[top + 480].abs() < 1e-5, "{top} {second}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn frozen_it_plays_on_from_what_it_holds() {
        // A note that turns a whole number of times between two grains: the piece held goes round without a seam.
        let hz = 2000.0 / 9.0;
        let mut fx = even(&[]);
        let _ = through(fx.as_mut(), &sine(hz, 0.5, 24_000));
        assert!(fx.tail() < 480_000);
        fx.set(9, 1.0);
        let out = through(fx.as_mut(), &vec![0.0; 96_000]).0;
        assert!((level_at(&out[48_000..], hz) - 0.5).abs() < 0.01 && fx.tail() == usize::MAX);
        fx.set(9, 0.0);
        let out = through(fx.as_mut(), &vec![0.0; 96_000]).0;
        assert!(peak(&out[48_000..]) < 1e-6);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_sprayed_cloud_is_wide_scattered_and_as_loud() {
        let x = sine(220.0, 0.5, 96_000);
        let power = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
        for density in [0.5, 1.0] {
            let mut fx = made(EffectKind::Grain, &[(1, density), (3, 0.8), (5, 0.3), (7, 1.0), (10, 1.0)]);
            let (l, r) = through(fx.as_mut(), &x);
            let sides: f32 = l.iter().zip(&r).map(|(a, b)| (a - b).powi(2)).sum::<f32>() / l.len() as f32;
            let loud = 0.5 * (power(&l[48_000..]) + power(&r[48_000..])) / power(&x);
            assert!(sides > 0.01 && (0.3..1.6).contains(&loud), "{density}: {sides} {loud}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn feedback_at_its_most_stays_in_bounds() {
        let mut fx = made(EffectKind::Grain, &[(1, 1.0), (4, 12.0), (8, 0.95), (10, 1.0)]);
        let out = through(fx.as_mut(), &sine(220.0, 0.9, 480_000)).0;
        assert!(peak(&out) < 8.0, "{}", peak(&out));
    }
}
