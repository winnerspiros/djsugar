//! Two curves drawn over a few beats and played round and round in time with the song: how loud the sound is, and how
//! far back in it is heard. A slope in the second slows, stops, turns or speeds the sound up as a hand on a record does.

use super::kit::{Glide, Line, Pair, blend, mix};
use super::presets::{Preset, p as preset};
use super::{Block, Effect, MOST, store};
use crate::dsp::coef;
use crate::param::{Desc, desc};

/// The points of each curve: the ends of eight equal parts.
pub const WARP_POINTS: usize = 9;
const PARTS: f64 = (WARP_POINTS - 1) as f64;
const OWN: usize = 2 * WARP_POINTS;

pub const WARP_PARAMS: [Desc; OWN + 6] = [
    desc("Level 1", 0.0, 1.0, 1.0),
    desc("Level 2", 0.0, 1.0, 1.0),
    desc("Level 3", 0.0, 1.0, 1.0),
    desc("Level 4", 0.0, 1.0, 1.0),
    desc("Level 5", 0.0, 1.0, 1.0),
    desc("Level 6", 0.0, 1.0, 1.0),
    desc("Level 7", 0.0, 1.0, 1.0),
    desc("Level 8", 0.0, 1.0, 1.0),
    desc("Level 9", 0.0, 1.0, 0.2),
    desc("Back 1", 0.0, 1.0, 0.0),
    desc("Back 2", 0.0, 1.0, 0.0),
    desc("Back 3", 0.0, 1.0, 0.0),
    desc("Back 4", 0.0, 1.0, 0.0),
    desc("Back 5", 0.0, 1.0, 0.0),
    desc("Back 6", 0.0, 1.0, 0.0),
    desc("Back 7", 0.0, 1.0, 0.0),
    desc("Back 8", 0.0, 1.0, 0.15),
    desc("Back 9", 0.0, 1.0, 0.6),
    desc("Span beats", 0.5, 16.0, 4.0),
    desc("Reach beats", 0.25, 4.0, 1.0),
    desc("Level goes", 0.0, 1.0, 0.0),
    desc("Back goes", 0.0, 1.0, 0.0),
    desc("Smooth", 0.0, 1.0, 0.1),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// How a curve goes from one point to the next.
pub const WARP_SHAPES: [&str; 2] = ["In a line", "In steps"];

/// The longest it looks back, in seconds, and the frames a jump is faded over.
const BACK: f64 = 8.0;
const EDGE: f32 = 240.0;

/// The curve through `points` at `u` of the way round: from point to point, or each held over its part.
pub fn warp_curve(points: &[f32], steps: bool, u: f64) -> f32 {
    let at = u.clamp(0.0, 1.0) * PARTS;
    let k = (at as usize).min(WARP_POINTS - 2);
    let of = |k: usize| points.get(k).copied().unwrap_or_default();
    if steps { of(k) } else { mix(of(k), of(k + 1), (at - k as f64) as f32) }
}

pub(super) const WARP_PRESETS: &[Preset] = &[
    preset("Stop at the bar's end", &[]),
    preset("Turned back for a beat", &[(8, 1.0), (15, 0.0), (16, 0.5), (17, 1.0), (19, 2.0)]),
    preset(
        "Half speed",
        &[
            (8, 1.0),
            (10, 0.125),
            (11, 0.25),
            (12, 0.375),
            (13, 0.5),
            (14, 0.625),
            (15, 0.75),
            (16, 0.875),
            (17, 1.0),
            (19, 2.0),
        ],
    ),
    preset("Scratch", &[(8, 1.0), (13, 0.3), (14, 0.0), (15, 0.3), (16, 0.0), (17, 0.3), (19, 0.5)]),
    preset(
        "Say it again",
        &[(8, 1.0), (10, 1.0), (12, 1.0), (14, 1.0), (16, 1.0), (17, 0.0), (18, 4.0), (19, 0.5), (21, 1.0)],
    ),
    preset(
        "Gate in eighths",
        &[(1, 0.0), (3, 0.0), (5, 0.0), (7, 0.0), (8, 0.0), (16, 0.0), (17, 0.0), (20, 1.0), (18, 2.0)],
    ),
    preset(
        "Swell in",
        &[(0, 0.0), (1, 0.15), (2, 0.3), (3, 0.45), (4, 0.6), (5, 0.75), (8, 1.0), (16, 0.0), (17, 0.0)],
    ),
    preset("Breathe on the beat", &[(0, 0.1), (1, 0.6), (2, 0.9), (8, 1.0), (16, 0.0), (17, 0.0), (18, 1.0)]),
];

/// See the module.
#[derive(Debug)]
pub struct Warp {
    rate: f32,
    p: [f32; OWN + 6],
    line: Line,
    gain: f32,
    /// Frames back it reads from now, and where it still reads as a jump away from there fades.
    back: f64,
    left: f64,
    fade: f32,
    /// The part and the round it is in: another one, where the curve does not lead there, is a jump.
    place: i64,
    /// The beat the next block starts at if the song runs on: another one is a jump too.
    next: f64,
    wet: Glide,
}

impl Warp {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: WARP_PARAMS.map(|d| d.default),
            line: Line::new((f64::from(rate) * BACK) as usize + 8),
            gain: 1.0,
            back: 0.0,
            left: 0.0,
            fade: 0.0,
            place: 0,
            next: 0.0,
            wet: Glide::default(),
        }
    }

    /// The sound `back` frames ago, between two of them.
    fn read(&self, back: f64) -> Pair {
        if back == 0.0 {
            return self.line.whole(0);
        }
        let (k, t) = (back as usize, back.fract() as f32);
        let (a, b) = (self.line.whole(k), self.line.whole(k + 1));
        [mix(a[0], b[0], t), mix(a[1], b[1], t)]
    }
}

impl Effect for Warp {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &WARP_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [span, reach, level_goes, back_goes, smooth, wet] = std::array::from_fn(|i| self.p[OWN + i]);
        let (level_steps, back_steps) = (level_goes >= 0.5, back_goes >= 0.5);
        let wet = self.wet.to(wet, n);
        let slow = coef(0.6 + 30.0 * smooth, self.rate);
        let t = b.transport;
        let step = t.bpm / 60.0 / f64::from(self.rate);
        let reach = f64::from(reach) / step.max(1e-9);
        if (t.beat - std::mem::replace(&mut self.next, t.beat + n as f64 * step)).abs() > 0.01 {
            (self.left, self.fade) = (self.back, 1.0);
        }
        let mut dry = [[0.0; MOST]; 2];
        dry[0][..n].copy_from_slice(b.left);
        dry[1][..n].copy_from_slice(b.right);
        for i in 0..n {
            self.line.push([b.left[i], b.right[i]]);
            // While the song stands still the sound goes by as it is.
            let (mut level, mut back, mut place) = (1.0, 0.0, -1);
            if t.playing {
                let at = (t.beat + i as f64 * step) / f64::from(span);
                let round = at.floor();
                let u = at - round;
                level = warp_curve(&self.p[..WARP_POINTS], level_steps, u);
                back = f64::from(warp_curve(&self.p[WARP_POINTS..OWN], back_steps, u)) * reach;
                back = back.min(BACK * f64::from(self.rate));
                place = round as i64 * 16 + if back_steps { (u * PARTS) as i64 } else { 0 };
            }
            if place != std::mem::replace(&mut self.place, place) {
                (self.left, self.fade) = (self.back, 1.0);
            }
            self.back = back;
            let mut y = self.read(back);
            if self.fade > 0.0 {
                let old = self.read(self.left);
                y = [mix(y[0], old[0], self.fade), mix(y[1], old[1], self.fade)];
                self.fade = (self.fade - 1.0 / EDGE).max(0.0);
            }
            self.gain = level + (self.gain - level) * slow;
            b.left[i] = y[0] * self.gain;
            b.right[i] = y[1] * self.gain;
        }
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
    }

    fn reset(&mut self) {
        self.line.clear();
        (self.gain, self.back, self.fade) = (1.0, 0.0, 0.0);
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

    /// Every point of both curves flat: full level, nothing back.
    fn plain() -> Vec<(usize, f32)> {
        let level = (0..WARP_POINTS).map(|i| (i, 1.0));
        level.chain((WARP_POINTS..OWN).map(|i| (i, 0.0))).chain([(OWN + 4, 0.0)]).collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn flat_curves_change_nothing_and_a_still_song_is_left_alone() {
        let x = sine(220.0, 0.5, 100_000);
        let out = through(made(EffectKind::Warp, &plain()).as_mut(), &x).0;
        assert!(out.iter().zip(&x).all(|(a, b)| (a - b).abs() < 1e-6));
        let (mut l, mut r) = ([0.3; 64], [0.3; 64]);
        let mut fx = made(EffectKind::Warp, &[(0, 0.0), (9, 1.0)]);
        fx.process(Block { left: &mut l, right: &mut r, key: None, transport: crate::fx::Transport::default() });
        assert_eq!(l, [0.3; 64]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_level_goes_along_the_line_drawn_round_after_round() {
        // Four beats at 120 are 96000 frames, a part of them 12000.
        let mut knobs = plain();
        knobs.extend([(1, 0.0), (8, 0.0)]);
        let mut fx = made(EffectKind::Warp, &knobs);
        let out = through(fx.as_mut(), &vec![1.0; 200_000]).0;
        for from in [0, 96_000] {
            assert!((out[from + 6_000] - 0.5).abs() < 0.02 && out[from + 12_000] < 0.02, "halfway down, then shut");
            assert!((out[from + 18_000] - 0.5).abs() < 0.02 && out[from + 60_000] > 0.99);
        }
        fx.set(OWN + 2, 1.0);
        let out = through(fx.as_mut(), &vec![1.0; 96_000]).0;
        assert!(out[11_000] > 0.99 && out[13_000] < 0.01 && out[23_000] < 0.01 && out[25_000] > 0.9, "in steps");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_slope_back_in_time_slows_stops_and_turns_the_sound() {
        // A ramp tells which frame is heard; the reach is a beat, 24000 frames, over parts of 12000.
        let x: Vec<f32> = (0..96_000).map(|i| i as f32 / 1e6).collect();
        let heard = |to: f32, frame: usize| {
            let mut knobs = plain();
            knobs.extend((14..OWN).map(|i| (i, to)));
            (through(made(EffectKind::Warp, &knobs).as_mut(), &x).0[frame] * 1e6).round() as i64
        };
        // Between the fifth point, at 48000, and the sixth.
        assert!((heard(0.25, 54_000) - 51_000).abs() < 3, "half speed: {}", heard(0.25, 54_000));
        assert!((heard(0.5, 58_000) - 48_000).abs() < 3, "stopped: {}", heard(0.5, 58_000));
        assert!((heard(1.0, 58_000) - 38_000).abs() < 3, "backwards: {}", heard(1.0, 58_000));
        assert!((heard(1.0, 80_000) - 56_000).abs() < 3, "then a beat behind");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_loop_inside_one_round_does_not_click() {
        let mut fx = made(EffectKind::Warp, &[(8, 1.0)]);
        let x = sine(100.0, 0.5, 96_000 * 3);
        let mut out = Vec::new();
        for (k, block) in x.as_chunks::<MOST>().0.iter().enumerate() {
            let (mut l, mut r) = (block.to_vec(), block.to_vec());
            // Four beats, then back to the first of them: the round is the same one.
            let beat = (k * MOST) as f64 / 24_000.0 % 4.0;
            let transport = crate::fx::Transport { bpm: 120.0, beat, playing: true };
            fx.process(Block { left: &mut l, right: &mut r, key: None, transport });
            out.extend(l);
        }
        let step = out.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.05, "{step}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_jump_back_does_not_click() {
        for steps in [0.0, 1.0] {
            let mut knobs = plain();
            knobs.extend([(10, 0.7), (12, 0.3), (17, 0.9), (OWN + 3, steps)]);
            let out = through(made(EffectKind::Warp, &knobs).as_mut(), &sine(100.0, 0.5, 200_000)).0;
            let step = out.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
            assert!(step < 0.05, "{steps}: {step}");
        }
    }
}
