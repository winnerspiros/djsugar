//! A shape's envelope and LFO: finite stages bent by one tension, and waves that start with the note or run on.

use super::knobs::{WAVES, at};
use crate::dsp::{fast_exp2, fast_sin};
use crate::instrument::knobs::seconds;

/// The shortest stage, in seconds: under it a level jumps, and clicks.
const LEAST: f32 = 0.001;

/// An envelope's settings, times in seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Times {
    pub delay: f32,
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub tension: f32,
}

impl Times {
    /// Read from a part's knobs.
    pub fn read(p: &[f32]) -> Self {
        Self {
            delay: seconds(p[at::DELAY]),
            attack: seconds(p[at::ATTACK]).max(LEAST),
            hold: seconds(p[at::HOLD]),
            decay: seconds(p[at::DECAY]).max(LEAST),
            sustain: p[at::SUSTAIN],
            release: seconds(p[at::RELEASE]).max(LEAST),
            tension: p[at::TENSION],
        }
    }

    /// How far a fall has come, 0 to 1, a share `u` of its time in: quick at first and then slow, by the tension.
    fn fall(&self, u: f32) -> f32 {
        // 1 - e^-4u reaches the end without a step when its last part is scaled out.
        let k = 4.0 * fast_exp2(self.tension * 2.0);
        (1.0 - fast_exp2(-k * u * std::f32::consts::LOG2_E)) / (1.0 - fast_exp2(-k * std::f32::consts::LOG2_E))
    }

    /// How far the attack has come.
    fn rise(&self, u: f32) -> f32 {
        if self.tension == 0.0 { u } else { u.powf(fast_exp2(self.tension * -2.0)) }
    }

    /// The level `t` seconds after the key went down, `up` seconds after it was let go; for a picture of it.
    pub fn level(&self, t: f32, up: Option<f32>) -> f32 {
        let held = |t: f32| {
            let t = t - self.delay;
            if t <= 0.0 {
                return 0.0;
            }
            if t < self.attack {
                return self.rise(t / self.attack);
            }
            let t = t - self.attack - self.hold;
            if t <= 0.0 { 1.0 } else { 1.0 + (self.sustain - 1.0) * self.fall((t / self.decay).min(1.0)) }
        };
        match up {
            Some(up) if up > 0.0 => held(t - up) * (1.0 - self.fall((up / self.release).min(1.0))),
            _ => held(t),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Off,
    Delay,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
}

/// One note's way through [`Times`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Env {
    stage: Stage,
    /// Seconds into the stage.
    t: f32,
    /// The level the stage started from, and now.
    from: f32,
    level: f32,
}

impl Env {
    pub fn start(&mut self) {
        *self = Self { stage: Stage::Delay, ..Self::default() };
    }

    pub fn release(&mut self) {
        if !matches!(self.stage, Stage::Off | Stage::Release) {
            (self.stage, self.t, self.from) = (Stage::Release, 0.0, self.level);
        }
    }

    /// Gone all the way.
    pub fn done(&self) -> bool {
        self.stage == Stage::Off
    }

    /// Goes on by `dt` seconds, taken `fast` times as fast; the level then.
    pub fn step(&mut self, s: &Times, dt: f32, fast: f32) -> f32 {
        self.t += dt * fast;
        loop {
            let (long, next) = match self.stage {
                Stage::Off => return 0.0,
                Stage::Delay => (s.delay, Stage::Attack),
                Stage::Attack => (s.attack, Stage::Hold),
                Stage::Hold => (s.hold, Stage::Decay),
                Stage::Decay => (s.decay, Stage::Sustain),
                Stage::Sustain => {
                    self.level = s.sustain;
                    return self.level;
                }
                Stage::Release => (s.release, Stage::Off),
            };
            if self.t >= long {
                (self.t, self.stage) = (self.t - long, next);
                continue;
            }
            let u = self.t / long;
            self.level = match self.stage {
                Stage::Delay => 0.0,
                Stage::Attack => s.rise(u),
                Stage::Hold => 1.0,
                Stage::Decay => 1.0 + (s.sustain - 1.0) * s.fall(u),
                _ => self.from * (1.0 - s.fall(u)),
            };
            return self.level;
        }
    }
}

/// Wave `n` of [`WAVES`] at `turns`, -1 to 1; a random one keeps its level for a turn.
pub fn wave(n: usize, turns: f64) -> f32 {
    let u = turns.rem_euclid(1.0) as f32;
    match n.min(WAVES.len() - 1) {
        0 => fast_sin(u),
        1 => 1.0 - 4.0 * ((u + 0.25).fract() - 0.5).abs(),
        2 => {
            if u < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        3 => 2.0 * u - 1.0,
        4 => 1.0 - 2.0 * u,
        _ => {
            let z = (turns.floor() as i64 as u64).wrapping_add(7).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let z = (z ^ (z >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            ((z ^ (z >> 32)) & 0xFFFF) as f32 / 32_767.5 - 1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Times = Times { delay: 0.1, attack: 0.1, hold: 0.1, decay: 0.2, sustain: 0.5, release: 0.4, tension: 0.0 };

    #[test]
    fn an_envelope_goes_through_its_stages_and_the_picture_is_the_sound() {
        for tension in [-1.0, 0.0, 0.7] {
            let t = Times { tension, ..T };
            let mut e = Env::default();
            e.start();
            let dt = 0.001;
            for k in 1..=700 {
                let (now, drawn) = (e.step(&t, dt, 1.0), t.level(k as f32 * dt, None));
                assert!((now - drawn).abs() < 0.03, "{tension} at {k} ms: {now} and {drawn}");
            }
            assert_eq!(e.level, 0.5);
            e.release();
            let mut last = 0.5;
            for k in 1..400 {
                let now = e.step(&t, dt, 1.0);
                assert!(now <= last && (now - t.level(0.7 + k as f32 * dt, Some(k as f32 * dt))).abs() < 0.03);
                last = now;
            }
            assert!(last < 0.02 && !e.done(), "{tension}: nearly down, {last}");
            e.step(&t, 0.005, 1.0);
            assert!(e.done());
        }
    }

    #[test]
    fn let_go_early_it_falls_from_where_it_is_and_hurried_it_falls_sooner() {
        let mut e = Env::default();
        e.start();
        e.step(&T, 0.15, 1.0);
        assert!((e.level - 0.5).abs() < 1e-3);
        e.release();
        assert!(e.step(&T, 0.001, 1.0) < 0.5);
        e.step(&T, 0.2, 2.0);
        assert!(e.done(), "twice as fast is down in half the time");
    }

    #[test]
    fn waves_stay_in_range_and_random_holds_for_a_turn() {
        for (n, name) in WAVES.iter().enumerate() {
            let all: Vec<f32> = (0..1000).map(|k| wave(n, f64::from(k) * 0.01)).collect();
            let (lo, hi) = all.iter().fold((9.0f32, -9.0f32), |(a, b), x| (a.min(*x), b.max(*x)));
            assert!(lo >= -1.001 && hi <= 1.001 && hi - lo > 1.0, "{name}: {lo} to {hi}");
        }
        assert!(wave(0, 0.25) > 0.999 && wave(1, 0.25) == 1.0 && wave(3, 0.0) == -1.0);
        assert_eq!(wave(5, 3.1), wave(5, 3.9));
        assert_ne!(wave(5, 3.1), wave(5, 4.1));
    }
}
