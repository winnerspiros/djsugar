//! What moves a voice's knobs: envelopes with a delay, a hold and bent slopes, and low-frequency waves. Both are read
//! once a tick (at most [`super::TICK`] frames), at the tick's end; the sound glides there across the tick.

use std::f32::consts::TAU;

/// The names of the LFO shapes.
pub const SHAPES: [&str; 8] = ["Sine", "Triangle", "Fall", "Rise", "Square", "Random", "Drift", "Steps"];
/// Steps drawn for the last shape.
pub const STEPS: usize = 16;

/// An envelope's knobs: times in frames, slopes from -1 (starts slowly) to 1 (starts fast).
#[derive(Clone, Copy, Debug, Default)]
pub struct Slopes {
    pub delay: f32,
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub attack_bend: f32,
    pub decay_bend: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    Delay,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Envelope {
    stage: Stage,
    /// Frames spent in the stage, and the level it started from.
    at: f32,
    from: f32,
    pub level: f32,
    /// The release goes this much faster than set: 0 as set, 1 twice as fast.
    pub hurry: f32,
}

/// 0 to 1 along a slope `t` of the way, bent by -1 to 1.
#[inline]
pub fn bent(t: f32, bend: f32) -> f32 {
    let k = -6.0 * bend;
    if k.abs() < 1e-3 { t } else { ((k * t).exp() - 1.0) / (k.exp() - 1.0) }
}

impl Envelope {
    pub fn start(&mut self) {
        (self.stage, self.at, self.from, self.hurry) = (Stage::Delay, 0.0, self.level, 0.0);
    }

    pub fn release(&mut self) {
        if !matches!(self.stage, Stage::Idle | Stage::Release) {
            (self.stage, self.at, self.from) = (Stage::Release, 0.0, self.level);
        }
    }

    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }

    /// Moves on by `frames` and returns the level there.
    pub fn run(&mut self, s: &Slopes, frames: f32) -> f32 {
        self.at += frames;
        loop {
            let (len, next) = match self.stage {
                Stage::Idle => return 0.0,
                Stage::Sustain => {
                    self.level = s.sustain;
                    return self.level;
                }
                Stage::Delay => (s.delay, Stage::Attack),
                Stage::Attack => (s.attack, Stage::Hold),
                Stage::Hold => (s.hold, Stage::Decay),
                Stage::Decay => (s.decay, Stage::Sustain),
                Stage::Release => (s.release / (1.0 + self.hurry), Stage::Idle),
            };
            if self.at < len {
                let t = self.at / len;
                self.level = match self.stage {
                    Stage::Attack => self.from + (1.0 - self.from) * bent(t, s.attack_bend),
                    Stage::Hold => 1.0,
                    Stage::Decay => 1.0 + (s.sustain - 1.0) * bent(t, s.decay_bend),
                    Stage::Release => self.from * (1.0 - bent(t, s.decay_bend.max(0.3))),
                    _ => self.from,
                };
                return self.level;
            }
            self.at -= len;
            if self.stage == Stage::Release {
                self.level = 0.0;
            }
            self.stage = next;
        }
    }
}

/// A number from 0 to 1 that is always the same for the same `n`.
#[inline]
pub fn dice(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x5BF0_3635;
    x = (x ^ (x >> 16)).wrapping_mul(0x7FEB_352D);
    x = (x ^ (x >> 15)).wrapping_mul(0x846C_A68B);
    ((x ^ (x >> 16)) >> 8) as f32 / (1 << 24) as f32
}

/// LFO `shape` (of [`SHAPES`]), -1 to 1, `turns` cycles from its start; `seed` picks the random shapes' values.
pub fn lfo(shape: usize, turns: f64, seed: u32, steps: &[f32; STEPS]) -> f32 {
    let turn = turns.floor();
    let t = (turns - turn) as f32;
    let draw = |k: i64| dice(seed ^ (turn as i64 + k) as u32) * 2.0 - 1.0;
    match shape {
        0 => (TAU * t).sin(),
        1 => 1.0 - 4.0 * ((t + 0.25).fract() - 0.5).abs(),
        2 => 1.0 - 2.0 * t,
        3 => 2.0 * t - 1.0,
        4 => f32::from(t < 0.5) * 2.0 - 1.0,
        5 => draw(0),
        6 => draw(0) + (draw(1) - draw(0)) * t * t * (3.0 - 2.0 * t),
        _ => steps[(t * STEPS as f32) as usize % STEPS],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOPES: Slopes = Slopes {
        delay: 100.0,
        attack: 200.0,
        hold: 50.0,
        decay: 400.0,
        sustain: 0.5,
        release: 300.0,
        attack_bend: 0.0,
        decay_bend: 0.5,
    };

    #[test]
    fn an_envelope_goes_through_its_stages_whatever_the_tick() {
        for tick in [1.0f32, 7.0, 32.0, 100.0] {
            let mut e = Envelope::default();
            e.start();
            let mut at = |frames: f32| {
                let mut done = 0.0;
                while done < frames {
                    let n = tick.min(frames - done);
                    e.run(&SLOPES, n);
                    done += n;
                }
                e.level
            };
            assert_eq!(at(100.0), 0.0);
            assert!((at(100.0) - 0.5).abs() < 1e-3);
            assert!((at(120.0) - 1.0).abs() < 1e-3);
            assert!((at(1000.0) - 0.5).abs() < 1e-3);
            e.release();
            let half = e.run(&SLOPES, 150.0);
            assert!(half > 0.0 && half < 0.25, "falls fast first: {half}");
            assert!(e.run(&SLOPES, 150.0) == 0.0 && e.is_idle());
        }
    }

    #[test]
    fn a_restarted_envelope_goes_on_from_its_level() {
        let mut e = Envelope::default();
        e.start();
        e.run(&SLOPES, 200.0);
        e.start();
        assert!((e.run(&SLOPES, 101.0) - 0.5).abs() < 0.01);
    }

    #[test]
    fn lfos_stay_in_range_and_repeat() {
        let steps: [f32; STEPS] = std::array::from_fn(|i| i as f32 / 8.0 - 1.0);
        for shape in 0..SHAPES.len() {
            for i in 0..100 {
                let t = f64::from(i) * 0.073;
                let v = lfo(shape, t, 7, &steps);
                assert!((-1.001..=1.001).contains(&v), "{shape} {v}");
                if !(5..=6).contains(&shape) {
                    assert!((v - lfo(shape, t + 3.0, 7, &steps)).abs() < 1e-3 || shape == 7, "{shape}");
                }
            }
        }
        assert_eq!(lfo(1, 0.0, 0, &steps), 0.0);
        assert_eq!(lfo(1, 0.25, 0, &steps), 1.0);
        assert_eq!(lfo(7, 0.99, 0, &steps), steps[15]);
        assert!((lfo(6, 2.0, 9, &steps) - lfo(5, 2.0, 9, &steps)).abs() < 1e-6);
    }
}
