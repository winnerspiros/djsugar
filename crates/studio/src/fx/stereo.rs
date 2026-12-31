//! The stereo picture: its width, balance, sides and spread.

use super::kit::{FLAT, Glide, Pole, Ring};
use super::{Block, Effect, MOST, store};
use crate::dsp::{Svf, db_to_gain};
use crate::param::{Desc, desc};

pub const WIDTH_PARAMS: [Desc; 4] = [
    desc("Width", 0.0, 2.0, 1.0),
    desc("Bass mono", 20.0, 500.0, 20.0),
    desc("Balance", -1.0, 1.0, 0.0),
    desc("Gain", -24.0, 12.0, 0.0),
];

/// Mid/side width, with the lows kept mono under a crossover, then balance and gain.
#[derive(Debug)]
pub struct Width {
    rate: f32,
    p: [f32; 4],
    low: Svf,
}

impl Width {
    pub fn new(rate: f32) -> Self {
        let mut w = Self { rate, p: WIDTH_PARAMS.map(|d| d.default), low: Svf::default() };
        w.low.set(w.p[1], FLAT, rate);
        w
    }
}

impl Effect for Width {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &WIDTH_PARAMS, i, v) && i == 1 {
            self.low.set(self.p[1], FLAT, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [width, mono, balance, gain] = self.p;
        let g = db_to_gain(gain);
        let (gl, gr) = ((1.0 - balance).min(1.0) * g, (1.0 + balance).min(1.0) * g);
        let cut = mono > 21.0;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (m, s) = ((*l + *r) * 0.5, (*l - *r) * 0.5);
            // The side's lows are taken out so the bass stays centred.
            let s = if cut { s - self.low.run(0, s).low } else { s };
            let s = s * width;
            (*l, *r) = ((m + s) * gl, (m - s) * gr);
        }
    }

    fn reset(&mut self) {
        self.low.reset();
    }
}

pub const STEREO_PARAMS: [Desc; 9] = [
    desc("Takes", 0.0, 5.0, 0.0),
    desc("Flip left", 0.0, 1.0, 0.0),
    desc("Flip right", 0.0, 1.0, 0.0),
    desc("Right delay", -30.0, 30.0, 0.0),
    desc("Turn", -1.0, 1.0, 0.0),
    desc("Spread", 0.0, 1.0, 0.0),
    desc("Spread low cut", 20.0, 2000.0, 250.0),
    desc("Output", -24.0, 12.0, 0.0),
    desc("DC cut", 0.0, 1.0, 0.0),
];

/// Which part of the sound a [`Stereo`] takes, on both sides.
pub const TAKES: [&str; 6] = ["As it is", "Swapped", "Left", "Right", "Middle", "Sides"];

/// The passes of the spread: when each answers, in ms, and how strongly.
const SPREAD: [(f32, f32); 3] = [(3.1, 0.6), (5.3, -0.55), (8.9, 0.5)];

/// Moves the stereo picture about: takes one side or the middle, flips a side over, sets one behind the other, turns
/// the whole of it, and spreads a mono sound in a way that vanishes again in mono.
#[derive(Debug)]
pub struct Stereo {
    rate: f32,
    p: [f32; 9],
    lines: [Ring; 2],
    far: [Glide; 2],
    pass: [Vec<f32>; 3],
    cut: Pole,
    /// What stands still in the sound, an offset from zero, is under this.
    still: Pole,
    /// Left and right to left and right.
    gains: [Glide; 4],
    spread: Glide,
}

impl Stereo {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: STEREO_PARAMS.map(|d| d.default),
            lines: [0, 1].map(|_| Ring::new((rate * 0.03) as usize + 8)),
            far: [Glide::default(); 2],
            pass: SPREAD.map(|(ms, _)| vec![0.0; ((ms * 0.001 * rate) as usize).max(MOST) + MOST]),
            cut: Pole::default(),
            still: Pole::default(),
            gains: [Glide::default(); 4],
            spread: Glide::default(),
        }
    }
}

impl Effect for Stereo {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &STEREO_PARAMS, i, v) && i == 6 {
            self.cut.set(self.p[6], self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [takes, flip_left, flip_right, delay, turn, spread, _, out, dc] = self.p;
        let n = b.left.len();
        if dc >= 0.5 {
            // An offset eats headroom and clicks at every cut: it goes first, under 5 Hz.
            self.still.set(5.0, self.rate);
            for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
                [*l, *r] = self.still.high([*l, *r]);
            }
        }
        let (mut x, mut y) = ([0.0; MOST], [0.0; MOST]);
        let delays = [(-delay).max(0.0), delay.max(0.0)].map(|ms| (ms * 0.001 * self.rate).round());
        for (k, (from, to)) in [&*b.left, &*b.right].into_iter().zip([&mut x, &mut y]).enumerate() {
            self.lines[k].put(from);
            self.lines[k].read(self.far[k].to(delays[k], n).past(n), &mut to[..n]);
        }
        // Everything that only mixes the sides is one set of four gains.
        let [ll, rl, lr, rr] = match takes.round() as u32 {
            1 => [0.0, 1.0, 1.0, 0.0],
            2 => [1.0, 0.0, 1.0, 0.0],
            3 => [0.0, 1.0, 0.0, 1.0],
            4 => [0.5; 4],
            5 => [0.5, -0.5, 0.5, -0.5],
            _ => [1.0, 0.0, 0.0, 1.0],
        };
        let sign = |flip: f32| if flip >= 0.5 { -1.0 } else { 1.0 };
        let ([fl, fr], (sin, cos)) =
            ([sign(flip_left), sign(flip_right)], (turn * std::f32::consts::FRAC_PI_4).sin_cos());
        let g = db_to_gain(out);
        let sides = [(ll * fl, rl * fl), (lr * fr, rr * fr)];
        let left = [sides[0].0 * cos - sides[1].0 * sin, sides[0].1 * cos - sides[1].1 * sin];
        let right = [sides[0].0 * sin + sides[1].0 * cos, sides[0].1 * sin + sides[1].1 * cos];
        let [a, c, d, e] = &mut self.gains;
        let (a, c) = (a.to(left[0] * g, n), c.to(left[1] * g, n));
        let (d, e) = (d.to(right[0] * g, n), e.to(right[1] * g, n));
        for i in 0..n {
            b.left[i] = x[i] * a.at(i) + y[i] * c.at(i);
            b.right[i] = x[i] * d.at(i) + y[i] * e.at(i);
        }
        let spread = self.spread.to(spread, n);
        if spread.is_silent() {
            return;
        }
        // The middle, smeared over time, onto the two sides with opposite signs: in mono it cancels out.
        let mut m = [0.0; MOST];
        for (i, m) in m[..n].iter_mut().enumerate() {
            *m = self.cut.high([0.5 * (b.left[i] + b.right[i]), 0.0])[0];
        }
        for (buf, (_, amount)) in self.pass.iter_mut().zip(SPREAD) {
            let by = buf.len() - MOST;
            let (old, new) = buf.split_at_mut(by);
            for ((m, old), new) in m[..n].iter_mut().zip(&*old).zip(new) {
                *new = *m - amount * old;
                *m = old + amount * *new;
            }
            buf.copy_within(n..n + by, 0);
        }
        for i in 0..n {
            let s = m[i] * spread.at(i);
            b.left[i] += s;
            b.right[i] -= s;
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Ring::clear);
        self.pass.iter_mut().for_each(|p| p.fill(0.0));
        self.cut.clear();
        self.still.clear();
    }

    fn tail(&self) -> usize {
        (self.rate * 0.2) as usize
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::EffectSpec;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn zero_width_folds_to_mono() {
        let mut fx = EffectSpec::new(EffectKind::Width).build(RATE).unwrap();
        fx.set(0, 0.0);
        let (mut l, mut r) = (sine(220.0, 0.5, 4800), sine(330.0, 0.5, 4800));
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(l.iter().zip(&r).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_stereo_tool_swaps_flips_delays_and_turns() {
        let both = |knobs: &[(usize, f32)]| {
            let mut fx = made(EffectKind::Stereo, knobs);
            let (mut l, mut r) = (vec![0.5; 4800], vec![0.25; 4800]);
            run(fx.as_mut(), &mut l, &mut r, None);
            (l[4000], r[4000])
        };
        let near = |(a, b): (f32, f32), (c, d): (f32, f32)| (a - c).abs() < 1e-5 && (b - d).abs() < 1e-5;
        assert!(near(both(&[]), (0.5, 0.25)));
        assert!(near(both(&[(0, 1.0)]), (0.25, 0.5)));
        assert!(near(both(&[(0, 4.0), (2, 1.0)]), (0.375, -0.375)));
        assert!(near(both(&[(0, 5.0)]), (0.125, 0.125)));
        let turned = both(&[(0, 4.0), (4, 1.0)]);
        assert!(near(turned, (0.0, 0.375 * std::f32::consts::SQRT_2)), "the middle all on the right: {turned:?}");
        let mut fx = made(EffectKind::Stereo, &[(3, 10.0)]);
        let (l, r) = through(fx.as_mut(), &impulse(4800));
        assert_eq!((l[0], r[480]), (1.0, 1.0));
    }

    #[test]
    fn a_spread_mono_sound_is_wide_and_the_same_in_mono() {
        let mut fx = made(EffectKind::Stereo, &[(5, 1.0)]);
        let mut noise = crate::dsp::Noise::default();
        let x: Vec<f32> = (0..24_000).map(|_| noise.white() * 0.3).collect();
        let (l, r) = through(fx.as_mut(), &x);
        let sides: f32 = l.iter().zip(&r).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
        assert!(sides > 0.5 * x.iter().map(|v| 4.0 * v * v).sum::<f32>());
        assert!(l.iter().zip(&r).zip(&x).all(|((a, b), x)| (0.5 * (a + b) - x).abs() < 1e-5));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn an_offset_is_taken_out_and_the_sound_left() {
        let x: Vec<f32> = sine(50.0, 0.3, 96_000).iter().map(|v| v + 0.2).collect();
        let mean = |x: &[f32]| x[48_000..].iter().sum::<f32>() / 48_000.0;
        let (kept, _) = through(made(EffectKind::Stereo, &[]).as_mut(), &x);
        let (cut, _) = through(made(EffectKind::Stereo, &[(8, 1.0)]).as_mut(), &x);
        assert!((mean(&kept) - 0.2).abs() < 1e-3 && mean(&cut).abs() < 1e-3, "{} {}", mean(&kept), mean(&cut));
        assert!((level_at(&cut[48_000..], 50.0) - 0.3).abs() < 0.003);
    }
}
