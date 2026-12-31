//! A take played again beside itself: copies a little late and a little off pitch, out to the sides.

use super::kit::{Glide, Pole, Ramp, Ring};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::dsp::{fast_exp2, fast_sin, wrapped};
use crate::param::{Desc, desc};

pub const DOUBLE_PARAMS: [Desc; 7] = [
    desc("Copies", 0.0, 3.0, 1.0),
    desc("Delay", 8.0, 60.0, 20.0),
    desc("Detune cents", 0.0, 40.0, 8.0),
    desc("Drift", 0.0, 1.0, 0.3),
    desc("Spread", 0.0, 1.0, 1.0),
    desc("Tone", 500.0, 20_000.0, 8000.0),
    desc("Mix", 0.0, 1.0, 0.5),
];

pub(super) const DOUBLE_PRESETS: &[Preset] = &[
    Preset { name: "Vocal double", knobs: &[] },
    Preset { name: "Subtle", knobs: &[(1, 12.0), (2, 5.0), (3, 0.2), (6, 0.3)] },
    Preset { name: "Wide guitar", knobs: &[(0, 3.0), (1, 28.0), (2, 12.0), (5, 12_000.0)] },
    Preset { name: "Thick choir", knobs: &[(0, 3.0), (1, 35.0), (2, 18.0), (3, 0.6), (5, 6000.0), (6, 0.6)] },
    Preset { name: "Slap", knobs: &[(0, 0.0), (1, 60.0), (2, 0.0), (3, 0.0), (4, 0.0), (6, 0.35)] },
    Preset { name: "Copies alone", knobs: &[(6, 1.0)] },
];

/// The most copies, how much later each is than Delay, and which way it leans: to the left and sharp, or to the
/// right and flat.
const COPIES: usize = 4;
const LATER: [f32; COPIES] = [1.0, 1.31, 1.62, 1.93];
const LEANS: [f32; COPIES] = [-1.0, 1.0, 0.6, -0.6];
/// How fast each copy's timing wanders, in Hz, and how far at Drift's most, in ms.
const WANDERS: [f32; COPIES] = [0.31, 0.43, 0.59, 0.71];
const WANDER: f32 = 1.5;
/// The stretch of delay, in ms, a copy slides along to stay off pitch.
const SLIDE: f32 = 12.0;

/// What a singer does by recording the line twice: up to four copies, each late by its own few ms, off pitch by a few
/// cents one way or the other, wandering a little, and sent left and right. At half Mix the take and its copies are
/// both whole; past it the take fades and the copies stay.
#[derive(Debug)]
pub struct Double {
    rate: f32,
    p: [f32; 7],
    lines: [Ring; 2],
    /// Where each copy is along its slide, and in its wander, in turns.
    slide: [f32; COPIES],
    wander: [f32; COPIES],
    strays: [Glide; COPIES],
    tone: Pole,
    delay: Glide,
    /// What each copy is heard at on each side.
    gains: [[Glide; 2]; COPIES],
    mix: Glide,
}

/// The straight way from `a` to `b` over `n` frames.
fn way(a: f32, b: f32, n: usize) -> Ramp {
    let mut g = Glide::default();
    let _ = g.to(a, n);
    g.to(b, n)
}

impl Double {
    pub fn new(rate: f32) -> Self {
        let longest = DOUBLE_PARAMS[1].max * LATER[COPIES - 1] + SLIDE + 2.0 * WANDER;
        let mut fx = Self {
            rate,
            p: DOUBLE_PARAMS.map(|d| d.default),
            lines: [0, 1].map(|_| Ring::new((longest * 0.001 * rate) as usize + 8)),
            slide: [0.5; COPIES],
            wander: [0.0, 0.25, 0.5, 0.75],
            strays: [Glide::default(); COPIES],
            tone: Pole::default(),
            delay: Glide::default(),
            gains: [[Glide::default(); 2]; COPIES],
            mix: Glide::default(),
        };
        fx.tone.set(fx.p[5], rate);
        fx
    }
}

impl Effect for Double {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &DOUBLE_PARAMS, i, v) && i == 5 {
            self.tone.set(self.p[5], self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [copies, delay, cents, drift, spread, _, mix] = self.p;
        let n = b.left.len();
        let copies = copies.round() as usize + 1;
        let ms = 0.001 * self.rate;
        let delay = self.delay.to(delay * ms, n);
        self.lines[0].put(b.left);
        self.lines[1].put(b.right);
        // One copy stays in the middle, in tune; more lean apart and share the level so the whole is as loud.
        let lean = |c: usize| if copies == 1 { 0.0 } else { LEANS[c] };
        let sides = |c: usize| [(1.0 - spread * lean(c)).min(1.0), (1.0 + spread * lean(c)).min(1.0)];
        let power: f32 = (0..copies).map(|c| sides(c).iter().map(|g| g * g).sum::<f32>()).sum();
        let level = (2.0 / power).sqrt();
        let mut wet = [[0.0; MOST]; 2];
        let mut read = [0.0; MOST];
        for c in 0..COPIES {
            let heard = if c < copies { level } else { 0.0 };
            let side = sides(c);
            let gains = [0, 1].map(|ch| self.gains[c][ch].to(side[ch] * heard, n));
            // A delay that shortens by this much a frame plays that much sharp.
            let sharp = fast_exp2(-cents * lean(c).signum() * lean(c).abs().sqrt() / 1200.0) - 1.0;
            let (from, moved) = (self.slide[c], -sharp / (SLIDE * ms) * n as f32);
            let to = from + moved;
            self.slide[c] = to - to.floor();
            self.wander[c] = wrapped(self.wander[c] + WANDERS[c] * n as f32 / self.rate);
            let w = self.wander[c];
            let stray = drift * WANDER * ms * (1.0 + 0.6 * fast_sin(w) + 0.4 * fast_sin(2.0 * w + 0.3));
            let near = delay.times(LATER[c]).plus(self.strays[c].to(stray, n));
            if gains.iter().all(Ramp::is_silent) {
                continue;
            }
            // Two reads half a slide apart, each silent where it jumps back to the start.
            for half in [0.0, 0.5] {
                let at = from + half - (from + half).floor();
                let window = |at: f32| fast_sin(0.5 * at).powi(2);
                let (first, last) = (window(at), window(at + moved));
                if first.max(last) < 1e-9 {
                    continue;
                }
                let far = near.plus(way((at - 0.5) * SLIDE * ms, (at + moved - 0.5) * SLIDE * ms, n)).past(n);
                let window = way(first, last, n);
                for (ch, line) in self.lines.iter().enumerate() {
                    line.sweep(far, &mut read[..n]);
                    for (i, (w, x)) in wet[ch][..n].iter_mut().zip(&read).enumerate() {
                        *w += x * window.at(i) * gains[ch].at(i);
                    }
                }
            }
        }
        let mix = self.mix.to(mix, n);
        for i in 0..n {
            let wet = self.tone.low([wet[0][i], wet[1][i]]);
            let m = mix.at(i);
            let (keeps, adds) = ((2.0 - 2.0 * m).min(1.0), (2.0 * m).min(1.0));
            b.left[i] = b.left[i] * keeps + wet[0] * adds;
            b.right[i] = b.right[i] * keeps + wet[1] * adds;
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Ring::clear);
        self.tone.clear();
    }

    fn tail(&self) -> usize {
        (self.rate * 0.2) as usize
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// Copies alone, in tune and still, with all their highs.
    const STILL: [(usize, f32); 4] = [(2, 0.0), (3, 0.0), (5, 20_000.0), (6, 1.0)];

    fn top(x: &[f32]) -> usize {
        (0..x.len()).max_by(|a, b| x[*a].abs().total_cmp(&x[*b].abs())).unwrap()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn two_copies_come_late_one_on_each_side() {
        let (l, r) = through(made(EffectKind::Double, &STILL).as_mut(), &impulse(4800));
        // 20 ms on the left, 1.31 times that on the right.
        assert_eq!((top(&l), top(&r) as f32 / 10.0), (960, 125.8), "{} {}", l[960], r[1258]);
        assert!(l[960] > 0.9 && r[960] == 0.0 && l[1258] == 0.0);
        let (l, r) = through(made(EffectKind::Double, &[&STILL[..], &[(0, 0.0)]].concat()).as_mut(), &impulse(4800));
        assert!(l == r && top(&l) == 960, "one copy stays in the middle");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_copies_are_off_pitch_one_each_way() {
        // 1 kHz turns six whole times between a copy's two reads, so they stay in step along the slide.
        let knobs = [&STILL[..], &[(2, 20.0)]].concat();
        let (l, r) = through(made(EffectKind::Double, &knobs).as_mut(), &sine(1000.0, 0.5, 96_000));
        let (sharp, flat) = (1000.0 * 2f32.powf(20.0 / 1200.0), 1000.0 * 2f32.powf(-20.0 / 1200.0));
        let level = |x: &[f32], hz: f32| level_at(&x[24_000..], hz);
        assert!((level(&l, sharp) - 0.5).abs() < 0.03 && level(&l, 1000.0) < 0.02, "{}", level(&l, sharp));
        assert!((level(&r, flat) - 0.5).abs() < 0.03 && level(&r, 1000.0) < 0.02, "{}", level(&r, flat));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn four_copies_are_as_loud_as_two_and_drift_moves_them() {
        let mut noise = crate::dsp::Noise::default();
        let x: Vec<f32> = (0..48_000).map(|_| noise.white() * 0.3).collect();
        let power = |knobs: &[(usize, f32)]| {
            let (l, r) = through(made(EffectKind::Double, &[&STILL[..], knobs].concat()).as_mut(), &x);
            l[4800..].iter().chain(&r[4800..]).map(|v| v * v).sum::<f32>()
        };
        let (two, four) = (power(&[]), power(&[(0, 3.0)]));
        assert!((four / two - 1.0).abs() < 0.1, "{two} {four}");
        let play = |drift: f32| through(made(EffectKind::Double, &[&STILL[..], &[(3, drift)]].concat()).as_mut(), &x).0;
        let (still, adrift) = (play(0.0), play(1.0));
        let apart: f32 = still.iter().zip(&adrift).map(|(a, b)| (a - b).powi(2)).sum();
        assert!(apart > 0.5 * still.iter().map(|v| v * v).sum::<f32>());
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn at_half_mix_the_take_is_whole_with_its_copies() {
        let x = impulse(4800);
        let (l, _) = through(made(EffectKind::Double, &[&STILL[..], &[(6, 0.5)]].concat()).as_mut(), &x);
        assert!(l[0] == 1.0 && l[960] > 0.9);
    }
}
