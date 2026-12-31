//! Resonances taken down as they come up: whatever sticks out of the sound's own outline is pressed back into it.

use super::frames::{Frames, Outline};
use super::kit::{Glide, Late, blend};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::dsp::{coef, db_to_gain, fast_exp2, fast_gain_to_db, fast_log2};
use crate::param::{Desc, desc};

pub const TAME_PARAMS: [Desc; 8] = [
    desc("Depth", 0.0, 1.0, 0.5),
    desc("Threshold", 0.0, 12.0, 3.0),
    desc("Sharpness", 0.0, 1.0, 0.5),
    desc("Attack", 1.0, 100.0, 5.0),
    desc("Release", 10.0, 500.0, 60.0),
    desc("Low freq", 20.0, 2000.0, 150.0),
    desc("High freq", 1000.0, 20_000.0, 16_000.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

pub(super) const TAME_PRESETS: &[Preset] = &[
    Preset { name: "Voice", knobs: &[] },
    Preset { name: "Harsh top", knobs: &[(0, 0.6), (2, 0.6), (5, 2000.0), (6, 10_000.0)] },
    Preset { name: "Boomy room", knobs: &[(0, 0.7), (2, 0.35), (4, 120.0), (5, 60.0), (6, 1000.0)] },
    Preset { name: "Cymbals", knobs: &[(2, 0.7), (3, 2.0), (5, 2000.0), (6, 20_000.0)] },
    Preset { name: "Whole mix, light", knobs: &[(0, 0.25), (1, 4.0), (5, 80.0), (6, 20_000.0)] },
    Preset { name: "Hard", knobs: &[(0, 1.0), (1, 1.0), (2, 0.7)] },
];

/// Frames looked at together.
const SIZE: usize = 2048;
const BINS: usize = SIZE / 2 + 1;
/// How wide the hills of the sound's fine outline are, in Hz, at Sharpness's least and most.
const HILLS: (f32, f32) = (700.0, 90.0);
/// The broad outline is the fine one evened out over this ratio of frequency each way: half an octave.
const BROAD: f32 = std::f32::consts::SQRT_2;

/// Finds what rings in a sound, a room's boom, a harsh note of a voice, a whistling cymbal, by laying a fine outline
/// of its spectrum over a broad one, and turns each frequency down by as much as it sticks out, for as long as it
/// does. Unlike an equalizer it has no bands to set and takes nothing off where nothing rings.
#[derive(Debug)]
pub struct Tame {
    rate: f32,
    p: [f32; 8],
    frames: Frames,
    outline: Outline,
    /// The fine outline in octaves of loudness, the broad one made of it, a spare line for making it, and running
    /// sums.
    fine: Vec<f32>,
    broad: Vec<f32>,
    spare: Vec<f32>,
    sums: Vec<f32>,
    /// What each side's frequencies are turned down to.
    gains: [Vec<f32>; 2],
    dry: Late,
    wet: Glide,
    reduction: f32,
}

/// Each value of `from` becomes the mean of those from `1 / ratio` to `ratio` times its place, in `to`.
fn broaden(from: &[f32], to: &mut [f32], sums: &mut [f32], ratio: f32) {
    sums[0] = 0.0;
    for (k, v) in from.iter().enumerate() {
        sums[k + 1] = sums[k] + v;
    }
    for (k, o) in to.iter_mut().enumerate() {
        let (a, b) = ((k as f32 / ratio) as usize, ((k as f32 * ratio) as usize + 1).min(from.len()));
        *o = (sums[b] - sums[a]) / (b - a) as f32;
    }
}

impl Tame {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: TAME_PARAMS.map(|d| d.default),
            frames: Frames::new(SIZE, false),
            outline: Outline::new(BINS, 1),
            fine: vec![0.0; BINS],
            broad: vec![0.0; BINS],
            spare: vec![0.0; BINS],
            sums: vec![0.0; BINS + 1],
            gains: [0, 1].map(|_| vec![1.0; BINS]),
            dry: Late::new(SIZE),
            wet: Glide::default(),
            reduction: 0.0,
        }
    }
}

impl Effect for Tame {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &TAME_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [depth, threshold, sharpness, attack, release, low, high, wet] = self.p;
        let n = b.left.len();
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        let per_bin = self.rate / SIZE as f32;
        let hill = HILLS.0 * (HILLS.1 / HILLS.0).powf(sharpness);
        self.outline.reach((0.5 * hill / per_bin).round() as usize);
        let looks = self.rate / self.frames.hop() as f32;
        let (falls, rises, over) = (coef(attack, looks), coef(release, looks), db_to_gain(threshold).log2());
        // The first and last frequency it works on, faded in over a few to each side.
        let (first, last) = (low / per_bin, high.max(low) / per_bin);
        let (outline, fine, broad, spare, sums, gains) =
            (&mut self.outline, &mut self.fine, &mut self.broad, &mut self.spare, &mut self.sums, &mut self.gains);
        let mut least = 1.0f32;
        let mut looked = false;
        self.frames.run(b.left, b.right, None, |side, spectrum, _| {
            let (_, hills) = outline.of(spectrum);
            // Far under the loudest of it nothing is taken to stick out: silence has no resonances.
            let floor = hills.iter().fold(0.0f32, |m, v| m.max(*v)) * 1e-4 + 1e-12;
            for (fine, hill) in fine.iter_mut().zip(hills) {
                *fine = fast_log2(hill + floor);
            }
            // Evened out as loudness is heard, in octaves of it: a ring hardly lifts the broad outline it stands on.
            broaden(fine, spare, sums, BROAD);
            broaden(spare, broad, sums, BROAD);
            let gains = &mut gains[side];
            for (k, gain) in gains.iter_mut().enumerate() {
                let inside = ((k as f32 - first) * 0.25 + 1.0).min((last - k as f32) * 0.25 + 1.0).clamp(0.0, 1.0);
                let out = fine[k] - broad[k] - over;
                let want = if out > 0.0 { fast_exp2(-depth * inside * out) } else { 1.0 };
                *gain = want + (*gain - want) * if want < *gain { falls } else { rises };
                least = least.min(*gain);
            }
            // Neighbours together, so no lone frequency is left to chirp.
            let mut before = gains[0];
            for k in 0..BINS {
                let (here, after) = (gains[k], gains[(k + 1).min(BINS - 1)]);
                spectrum[k] *= 0.25 * before + 0.5 * here + 0.25 * after;
                before = here;
            }
            looked = true;
        });
        if looked {
            self.reduction = fast_gain_to_db(least.max(1e-3)).min(0.0);
        }
        let wet = self.wet.to(wet, n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
    }

    fn reset(&mut self) {
        self.frames.clear();
        self.gains.iter_mut().for_each(|g| g.fill(1.0));
        self.dry.clear();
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
    use crate::dsp::{Biquad, Shape};
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// Two seconds of hiss, with a ring of 18 dB at `ring` Hz when there is one.
    fn hiss(ring: Option<f32>) -> Vec<f32> {
        let mut noise = crate::dsp::Noise::default();
        let mut x: Vec<f32> = (0..96_000).map(|_| noise.white() * 0.1).collect();
        if let Some(hz) = ring {
            let mut peak = Biquad::default();
            peak.set(Shape::Peak, hz, 8.0, 18.0, RATE);
            let mut other = x.clone();
            peak.process(&mut x, &mut other);
        }
        x
    }

    /// The power of `x` between two frequencies, in dB, from its second second.
    fn band(x: &[f32], from: f32, to: f32) -> f32 {
        let power: f32 = (0..24).map(|k| level_at(&x[48_000..], from + (to - from) * k as f32 / 23.0).powi(2)).sum();
        10.0 * power.log10()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_ring_is_pressed_back_and_the_rest_is_left() {
        let x = hiss(Some(3000.0));
        let mut fx = made(EffectKind::Tame, &[(0, 1.0)]);
        let out = through(fx.as_mut(), &x).0;
        let (ring, beside) = (
            band(&out, 2900.0, 3100.0) - band(&x, 2900.0, 3100.0),
            band(&out, 500.0, 1500.0) - band(&x, 500.0, 1500.0),
        );
        assert!(ring < -6.0 && beside.abs() < 1.5 && fx.reduction() < -6.0, "{ring} {beside} {}", fx.reduction());
        // Half the depth takes about half of it, in dB.
        let half = through(made(EffectKind::Tame, &[(0, 0.5)]).as_mut(), &x).0;
        let less = band(&half, 2900.0, 3100.0) - band(&x, 2900.0, 3100.0);
        assert!((less / ring - 0.5).abs() < 0.2, "{less} {ring}");
        // Out of its range it is not touched.
        let away = through(made(EffectKind::Tame, &[(0, 1.0), (6, 1500.0)]).as_mut(), &x).0;
        assert!((band(&away, 2900.0, 3100.0) - band(&x, 2900.0, 3100.0)).abs() < 1.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn where_nothing_rings_nothing_is_taken() {
        let x = hiss(None);
        let mut fx = made(EffectKind::Tame, &[(0, 1.0)]);
        let out = through(fx.as_mut(), &x).0;
        for (from, to) in [(200.0, 800.0), (2000.0, 6000.0), (9000.0, 14_000.0)] {
            let change = band(&out, from, to) - band(&x, from, to);
            assert!(change.abs() < 1.0, "{from}: {change}");
        }
        // And with no depth it only delays.
        let mut fx = made(EffectKind::Tame, &[(0, 0.0)]);
        let out = through(fx.as_mut(), &x).0;
        let late = fx.latency();
        let off = out[late + SIZE..].iter().zip(&x[SIZE..]).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-4, "{off}");
    }
}
