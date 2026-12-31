//! Room made for another sound: where the sidechain plays, and only at the frequencies it plays, this one steps back.

use super::frames::{Frames, Outline};
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::{coef, db_to_gain, fast_db_to_gain};
use crate::param::{Desc, desc};

pub const CARVE_PARAMS: [Desc; 7] = [
    desc("Range", 0.0, 24.0, 9.0),
    desc("Threshold", -70.0, -10.0, -40.0),
    desc("Attack", 1.0, 100.0, 10.0),
    desc("Release", 10.0, 1000.0, 120.0),
    desc("Low freq", 20.0, 2000.0, 100.0),
    desc("High freq", 1000.0, 20_000.0, 12_000.0),
    desc("Focus", 0.0, 1.0, 0.5),
];

pub(super) const CARVE_PRESETS: &[Preset] = &[
    Preset { name: "Room for the voice", knobs: &[(0, 6.0), (4, 200.0), (5, 8000.0)] },
    Preset {
        name: "Kick through the bass",
        knobs: &[(0, 14.0), (2, 2.0), (3, 80.0), (4, 30.0), (5, 1000.0), (6, 0.3)],
    },
    Preset { name: "Pad under a lead", knobs: &[(3, 250.0)] },
    Preset { name: "Guitars round a snare", knobs: &[(0, 8.0), (2, 3.0), (3, 90.0), (4, 120.0)] },
    Preset { name: "Deep", knobs: &[(0, 18.0), (1, -50.0)] },
];

/// Frames looked at together.
const SIZE: usize = 1024;
const BINS: usize = SIZE / 2 + 1;
/// How wide a stretch around each of the sidechain's frequencies steps back, in Hz, at Focus's least and most.
const STRETCH: (f32, f32) = (900.0, 120.0);

/// A compressor keyed by a voice turns the whole band down under it. This turns down only the frequencies the voice
/// is using at that moment, by up to Range, so the two stop masking each other and the rest of the band stays as
/// loud. It needs a sidechain; with none it does nothing.
#[derive(Debug)]
pub struct Carve {
    rate: f32,
    p: [f32; 7],
    frames: Frames,
    outline: Outline,
    /// What each frequency is turned down by, in dB, both sides alike.
    cuts: Vec<f32>,
    reduction: f32,
}

impl Carve {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: CARVE_PARAMS.map(|d| d.default),
            frames: Frames::new(SIZE, true),
            outline: Outline::new(BINS, 1),
            cuts: vec![0.0; BINS],
            reduction: 0.0,
        }
    }
}

impl Effect for Carve {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &CARVE_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [range, threshold, attack, release, low, high, focus] = self.p;
        let per_bin = self.rate / SIZE as f32;
        let reach = (0.5 * STRETCH.0 * (STRETCH.1 / STRETCH.0).powf(focus) / per_bin).round().max(1.0);
        self.outline.reach(reach as usize);
        // A full sine in the sidechain reads as 1 on its outline, so the threshold is in dB below that.
        let full = std::f32::consts::PI / SIZE as f32 * (2.0 * reach + 1.0) * 0.5;
        let at = full / db_to_gain(threshold);
        let looks = self.rate / self.frames.hop() as f32;
        let (falls, rises) = (coef(attack, looks), coef(release, looks));
        let (first, last) = (low / per_bin, high.max(low) / per_bin);
        let (outline, cuts) = (&mut self.outline, &mut self.cuts);
        let mut most = f32::NAN;
        self.frames.run(b.left, b.right, b.key, |side, spectrum, key| {
            // Both sides step back alike: the cuts are worked out on the first and used again on the second.
            if side == 0 {
                let (_, played) = outline.of(key);
                most = 0.0;
                for (k, cut) in cuts.iter_mut().enumerate() {
                    let inside = ((k as f32 - first) * 0.25 + 1.0).min((last - k as f32) * 0.25 + 1.0).clamp(0.0, 1.0);
                    // Half of the range where the sidechain is at the threshold, all of it far above.
                    let over = played[k] * at;
                    let want = range * inside * over / (1.0 + over);
                    *cut = want + (*cut - want) * if want > *cut { falls } else { rises };
                    most = most.max(*cut);
                }
            }
            for (x, cut) in spectrum.iter_mut().zip(&*cuts) {
                *x *= fast_db_to_gain(-cut);
            }
        });
        if !most.is_nan() {
            self.reduction = -most;
        }
    }

    fn reset(&mut self) {
        self.frames.clear();
        self.cuts.fill(0.0);
        self.reduction = 0.0;
    }

    fn latency(&self) -> usize {
        SIZE
    }

    fn tail(&self) -> usize {
        2 * SIZE
    }

    fn reduction(&self) -> f32 {
        self.reduction
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    fn hiss() -> Vec<f32> {
        let mut noise = crate::dsp::Noise::default();
        (0..96_000).map(|_| noise.white() * 0.1).collect()
    }

    /// The power of `x` between two frequencies, in dB, from its second second.
    fn band(x: &[f32], from: f32, to: f32) -> f32 {
        let power: f32 = (0..24).map(|k| level_at(&x[48_000..], from + (to - from) * k as f32 / 23.0).powi(2)).sum();
        10.0 * power.log10()
    }

    /// How many dB hiss loses around 1 kHz and around 6 kHz under a sidechain of `key`.
    fn carved(key: Option<&[f32]>, knobs: &[(usize, f32)]) -> (f32, f32, f32) {
        let x = hiss();
        let mut fx = made(EffectKind::Carve, knobs);
        let (mut l, mut r) = (x.clone(), x.clone());
        run(fx.as_mut(), &mut l, &mut r, key.map(|k| (k, k)));
        assert_eq!(l, r);
        (
            band(&l, 900.0, 1100.0) - band(&x, 900.0, 1100.0),
            band(&l, 5000.0, 7000.0) - band(&x, 5000.0, 7000.0),
            fx.reduction(),
        )
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn it_steps_back_where_the_sidechain_plays_and_nowhere_else() {
        let voice = sine(1000.0, 0.3, 96_000);
        let (there, away, meter) = carved(Some(&voice), &[]);
        assert!(
            (-9.5..-6.5).contains(&there) && away.abs() < 0.5 && (-9.1..-7.5).contains(&meter),
            "{there} {away} {meter}"
        );
        let (deep, ..) = carved(Some(&voice), &[(0, 18.0)]);
        assert!((deep / there - 2.0).abs() < 0.3, "{deep} {there}");
        // A quiet sidechain asks for less, one out of the range for nothing.
        let (less, ..) = carved(Some(&sine(1000.0, 0.003, 96_000)), &[]);
        let (none, ..) = carved(Some(&voice), &[(4, 2000.0)]);
        assert!(less > 0.6 * there && less < -1.0 && none.abs() < 0.5, "{less} {none}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_no_sidechain_or_a_silent_one_it_only_delays() {
        let x = hiss();
        for key in [None, Some(vec![0.0; 96_000])] {
            let mut fx = made(EffectKind::Carve, &[]);
            let (mut l, mut r) = (x.clone(), x.clone());
            run(fx.as_mut(), &mut l, &mut r, key.as_deref().map(|k| (k, k)));
            let late = fx.latency();
            let off = l[late + SIZE..].iter().zip(&x[SIZE..]).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(off < 1e-4 && fx.reduction() == 0.0, "{off}");
        }
    }
}
