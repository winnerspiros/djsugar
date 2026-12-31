//! Saturation for the lows, the middle and the highs, each driven on its own.

use super::kit::{Glide, Late, Over, Pole, Split, bend, mix};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const HEAT_PARAMS: [Desc; 11] = [
    desc("Low split", 30.0, 1200.0, 150.0),
    desc("High split", 400.0, 16_000.0, 3000.0),
    desc("Low drive", 0.0, 24.0, 0.0),
    desc("Mid drive", 0.0, 24.0, 6.0),
    desc("High drive", 0.0, 24.0, 3.0),
    desc("Low gain", -12.0, 12.0, 0.0),
    desc("Mid gain", -12.0, 12.0, 0.0),
    desc("High gain", -12.0, 12.0, 0.0),
    desc("Shape", 0.0, 2.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 12.0, 0.0),
];

/// How a [`Heat`] bends the sound.
pub const HEATS: [&str; 3] = ["Soft", "Warm", "Hard"];

pub(super) const HEAT_PRESETS: &[Preset] = &[
    Preset { name: "Warm master", knobs: &[(2, 2.0), (3, 4.0), (4, 3.0), (8, 1.0), (9, 0.6)] },
    Preset { name: "Bass growl", knobs: &[(0, 110.0), (1, 2200.0), (3, 18.0), (4, 6.0), (7, -2.0)] },
    Preset { name: "Thick low", knobs: &[(0, 200.0), (2, 12.0), (3, 0.0), (4, 0.0), (8, 1.0)] },
    Preset { name: "Crisp top", knobs: &[(1, 5000.0), (3, 2.0), (4, 14.0), (7, 1.5)] },
    Preset { name: "Drum bus", knobs: &[(2, 4.0), (3, 9.0), (4, 7.0), (8, 1.0), (9, 0.75)] },
    Preset { name: "Dirt, sub kept", knobs: &[(0, 90.0), (3, 22.0), (4, 16.0), (8, 2.0), (6, -2.0), (7, -3.0)] },
];

/// Where the warm shape rests, off centre, and how steep the knee is there.
const BIAS: f32 = 0.3;
const BIAS_SLOPE: f32 = 0.923_83;

/// One sample through shape `shape` of [`HEATS`].
#[inline]
fn shaped(shape: usize, x: f32) -> f32 {
    match shape {
        0 => bend(x),
        // Bent more one way than the other, which adds the overtones an octave up that valves do.
        1 => (bend(x + BIAS) - bend(BIAS)) * (1.0 / BIAS_SLOPE),
        _ => x.clamp(-1.0, 1.0),
    }
}

/// Three bands, each with its own drive into a soft, warm or hard shape and its own level after it: the bass can stay
/// clean while the middle growls. More drive changes the colour, not much the loudness; a band with none is left as
/// it was. Four times oversampled.
#[derive(Debug)]
pub struct Heat {
    rate: f32,
    p: [f32; 11],
    low: Split,
    high: Split,
    turn: Split,
    over: [Over; 3],
    dry: Late,
    /// The warm shape's standing offset is taken out again.
    still: Pole,
    drive: [Glide; 3],
    share: [Glide; 3],
    level: [Glide; 3],
    wet: Glide,
    out: Glide,
}

impl Heat {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            rate,
            p: HEAT_PARAMS.map(|d| d.default),
            low: Split::default(),
            high: Split::default(),
            turn: Split::default(),
            over: [Over::new(), Over::new(), Over::new()],
            dry: Late::new(Over::LATENCY),
            still: Pole::default(),
            drive: [Glide::default(); 3],
            share: [Glide::default(); 3],
            level: [Glide::default(); 3],
            wet: Glide::default(),
            out: Glide::default(),
        };
        fx.still.set(3.0, rate);
        fx.tune();
        fx
    }

    fn tune(&mut self) {
        let low = self.p[0];
        let high = self.p[1].max(low * 1.5);
        self.low.set(low, self.rate);
        self.high.set(high, self.rate);
        self.turn.set(high, self.rate);
    }
}

impl Effect for Heat {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &HEAT_PARAMS, i, v) && i < 2 {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let shape = self.p[8].round() as usize;
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        let mut bands = [[[0.0; MOST]; 2]; 3];
        for i in 0..n {
            let (under, over) = self.low.run([b.left[i], b.right[i]]);
            let (mid, top) = self.high.run(over);
            for (band, x) in [self.turn.turn(under), mid, top].into_iter().enumerate() {
                (bands[band][0][i], bands[band][1][i]) = (x[0], x[1]);
            }
        }
        b.left.fill(0.0);
        b.right.fill(0.0);
        for (band, sides) in bands.iter_mut().enumerate() {
            let db = self.p[2 + band];
            let gain = db_to_gain(db);
            // Half the drive is taken back off after the shape, and the first few dB fade the shape in.
            let drive = self.drive[band].to(gain, n);
            let share = self.share[band].to((db / 6.0).min(1.0), n);
            let level = self.level[band].to(db_to_gain(self.p[5 + band]), n);
            let back = 1.0 / gain.sqrt();
            for (ch, out) in [&mut *b.left, &mut *b.right].into_iter().enumerate() {
                let x = &mut sides[ch][..n];
                self.over[band].run(ch, x, |four| {
                    if db > 0.0 || !share.is_silent() {
                        for (j, v) in four.iter_mut().enumerate() {
                            let i = j / 4;
                            *v += (shaped(shape, *v * drive.at(i)) * back - *v) * share.at(i);
                        }
                    }
                });
                for (i, (o, x)) in out.iter_mut().zip(&*x).enumerate() {
                    *o += x * level.at(i);
                }
            }
        }
        let (wet, out) = (self.wet.to(self.p[9], n), self.out.to(db_to_gain(self.p[10]), n));
        for i in 0..n {
            let w = self.still.high([b.left[i], b.right[i]]);
            b.left[i] = mix(dry[0][i], w[0], wet.at(i)) * out.at(i);
            b.right[i] = mix(dry[1][i], w[1], wet.at(i)) * out.at(i);
        }
    }

    fn reset(&mut self) {
        for s in [&mut self.low, &mut self.high, &mut self.turn] {
            s.clear();
        }
        self.over.iter_mut().for_each(Over::clear);
        self.dry.clear();
        self.still.clear();
    }

    fn latency(&self) -> usize {
        Over::LATENCY
    }

    fn tail(&self) -> usize {
        (self.rate * 0.2) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    const CLEAN: [(usize, f32); 3] = [(2, 0.0), (3, 0.0), (4, 0.0)];

    #[test]
    fn the_warm_shape_is_as_steep_at_rest_as_the_others() {
        for shape in 0..HEATS.len() {
            let slope = (shaped(shape, 1e-3) - shaped(shape, -1e-3)) / 2e-3;
            assert!((slope - 1.0).abs() < 1e-3 && shaped(shape, 0.0).abs() < 1e-7, "{shape}: {slope}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn without_drive_every_frequency_keeps_its_level() {
        for hz in [50.0, 150.0, 900.0, 3000.0, 7000.0] {
            let out = through(made(EffectKind::Heat, &CLEAN).as_mut(), &sine(hz, 0.9, 24_000)).0;
            let (there, over) = (level_at(&out[12_000..], hz), level_at(&out[12_000..], 3.0 * hz));
            assert!((there - 0.9).abs() < 0.01 && over < 1e-3, "{hz}: {there} {over}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn only_the_driven_band_gets_overtones() {
        let knobs = [(2, 0.0), (3, 24.0), (4, 0.0)];
        let third = |hz: f32| {
            let out = through(made(EffectKind::Heat, &knobs).as_mut(), &sine(hz, 0.5, 24_000)).0;
            level_at(&out[12_000..], 3.0 * hz) / level_at(&out[12_000..], hz)
        };
        let (low, mid, high) = (third(40.0), third(700.0), third(9000.0));
        assert!(low < 0.01 && mid > 0.15, "{low} {mid}");
        // The third overtone of 9 kHz lies beyond hearing; nothing of it folds back to 21 kHz.
        assert!(high < 0.01, "{high}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn warm_adds_the_octave_and_drive_keeps_the_level_about() {
        let play = |shape: f32, drive: f32| {
            let knobs = [(2, 0.0), (3, drive), (4, 0.0), (8, shape)];
            through(made(EffectKind::Heat, &knobs).as_mut(), &sine(700.0, 0.3, 24_000)).0
        };
        let octave = |shape: f32| level_at(&play(shape, 12.0)[12_000..], 1400.0);
        assert!(octave(0.0) < 1e-3 && octave(1.0) > 0.01, "{} {}", octave(0.0), octave(1.0));
        let power = |x: &[f32]| 10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).log10();
        for shape in [0.0, 1.0, 2.0] {
            for drive in [6.0, 24.0] {
                let change = power(&play(shape, drive)[12_000..]) - power(&sine(700.0, 0.3, 12_000));
                assert!(change.abs() < 4.0, "{shape} {drive}: {change} dB");
            }
        }
        // No standing offset is left by the lopsided shape.
        let out = play(1.0, 24.0);
        assert!((out[12_000..].iter().sum::<f32>() / 12_000.0).abs() < 2e-3);
    }
}
