//! One knob of tone: the whole sound tipped towards its highs or its lows about a centre, with a cut at each end.

use super::kit::{Glide, Pair};
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::{Biquad, Shape, db_to_gain};
use crate::param::{Desc, desc};

pub const TILT_PARAMS: [Desc; 5] = [
    desc("Tilt gain", -12.0, 12.0, 0.0),
    desc("Centre", 200.0, 3000.0, 800.0),
    desc("Low cut", 10.0, 1000.0, 10.0),
    desc("High cut", 1000.0, 20_000.0, 20_000.0),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const TILT_PRESETS: &[Preset] = &[
    Preset { name: "Brighter", knobs: &[(0, 3.0)] },
    Preset { name: "Darker", knobs: &[(0, -3.0)] },
    Preset { name: "Warm", knobs: &[(0, -5.0), (1, 600.0), (4, 1.0)] },
    Preset { name: "Open and tight", knobs: &[(0, 2.5), (2, 70.0)] },
    Preset { name: "Telephone", knobs: &[(2, 350.0), (3, 3200.0), (4, 3.0)] },
    Preset { name: "Next room", knobs: &[(0, -6.0), (1, 400.0), (3, 2500.0), (4, 2.0)] },
];

/// The quickest tone control there is. Tilt gain lifts everything above Centre by so many dB and lowers everything
/// below it by as many (or the other way), in one gentle slope with the centre left where it was; the two cuts take
/// off what is not wanted at either end, and do nothing at their end stops.
#[derive(Debug)]
pub struct Tilt {
    rate: f32,
    p: [f32; 5],
    /// The slope is the sound itself, scaled, less a scaled low pass of it: a one-pole that is exact at its own
    /// frequency and lets nothing through at the top, so both ends of the slope land on the dB asked for.
    pole: f32,
    low: Pair,
    whole: Glide,
    less: Glide,
    cuts: [Biquad; 2],
    out: Glide,
}

impl Tilt {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            rate,
            p: TILT_PARAMS.map(|d| d.default),
            pole: 0.0,
            low: [0.0; 2],
            whole: Glide::default(),
            less: Glide::default(),
            cuts: [Biquad::default(); 2],
            out: Glide::default(),
        };
        fx.tune();
        fx
    }

    fn tune(&mut self) {
        // The highs' gain as a ratio: with the low pass at that many times Centre, Centre itself stays as loud.
        let turn = (std::f32::consts::PI * (db_to_gain(self.p[0]) * self.p[1] / self.rate).min(0.49)).tan();
        self.pole = turn / (1.0 + turn);
        self.cuts[0].set(Shape::HighPass, self.p[2], 0.707, 0.0, self.rate);
        self.cuts[1].set(Shape::LowPass, self.p[3], 0.707, 0.0, self.rate);
    }
}

impl Effect for Tilt {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &TILT_PARAMS, i, v) && i < 4 {
            self.tune();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let g = db_to_gain(self.p[0]);
        let (whole, less) = (self.whole.to(g, n), self.less.to((g * g - 1.0) / g, n));
        let out = self.out.to(db_to_gain(self.p[4]), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            let mut low = [0.0; 2];
            for ((low, kept), x) in low.iter_mut().zip(&mut self.low).zip([*l, *r]) {
                let step = (x - *kept) * self.pole;
                *low = *kept + step;
                *kept = *low + step;
            }
            let (whole, less, out) = (whole.at(i), less.at(i), out.at(i));
            (*l, *r) = ((*l * whole - low[0] * less) * out, (*r * whole - low[1] * less) * out);
        }
        if self.p[2] > TILT_PARAMS[2].min {
            self.cuts[0].process(b.left, b.right);
        }
        if self.p[3] < TILT_PARAMS[3].max {
            self.cuts[1].process(b.left, b.right);
        }
    }

    fn reset(&mut self) {
        self.low = [0.0; 2];
        self.cuts.iter_mut().for_each(Biquad::reset);
    }

    fn tail(&self) -> usize {
        (self.rate * 0.1) as usize
    }
}

#[cfg(test)]
mod tests {
    use crate::dsp::gain_to_db;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// What a sine at `hz` gains through a tilt with these knobs, in dB.
    fn gain(hz: f32, knobs: &[(usize, f32)]) -> f32 {
        let out = through(made(EffectKind::Tilt, knobs).as_mut(), &sine(hz, 0.25, 24_000)).0;
        gain_to_db(level_at(&out[12_000..], hz) / 0.25)
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn it_tips_the_sound_about_its_centre() {
        for tilt in [6.0, -6.0, 12.0] {
            let knobs = [(0, tilt)];
            let (low, centre, high) = (gain(30.0, &knobs), gain(800.0, &knobs), gain(15_000.0, &knobs));
            assert!(
                (low + tilt).abs() < 0.3 && centre.abs() < 0.2 && (high - tilt).abs() < 0.6,
                "{tilt}: {low} {centre} {high}"
            );
            // One slope all the way: an octave from the centre is on its way, not there.
            let near = gain(1600.0, &knobs);
            assert!(near.abs() > 0.15 * tilt.abs() && near.abs() < 0.75 * tilt.abs() && near * tilt > 0.0, "{near}");
        }
        assert_eq!(gain(800.0, &[]), 0.0, "untouched it does nothing at all");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_cuts_take_the_ends_off_and_rest_at_their_stops() {
        let phone = [(2, 350.0), (3, 3200.0)];
        let (low, mid, high) = (gain(80.0, &phone), gain(1000.0, &phone), gain(12_000.0, &phone));
        assert!(low < -20.0 && mid.abs() < 0.5 && high < -20.0, "{low} {mid} {high}");
        let centre = [(1, 3000.0), (0, -6.0)];
        assert!(gain(3000.0, &centre).abs() < 0.3 && (gain(100.0, &centre) - 6.0).abs() < 0.3);
    }
}
