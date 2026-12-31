//! A finished sound for the whole mix in one slot: smoothed, toned, its bass centred, widened and made loud.

use super::presets::Preset;
use super::{Block, Effect, IMAGER_PARAMS, Imager, LOUD_PARAMS, Loud, TAME_PARAMS, TILT_PARAMS, Tame, Tilt, store};
use crate::param::{Desc, desc};

pub const MASTER_PARAMS: [Desc; 7] = [
    desc("Smooth", 0.0, 1.0, 0.25),
    desc("Tone", -1.0, 1.0, 0.0),
    desc("Mono below", 30.0, 300.0, 120.0),
    desc("Width", 0.0, 2.0, 1.1),
    desc("Loud", 0.0, 1.0, 0.4),
    desc("Style", 0.0, 3.0, 0.0),
    desc("Ceiling", -6.0, 0.0, -0.5),
];

pub(super) const MASTER_PRESETS: &[Preset] = &[
    Preset { name: "Clean and loud", knobs: &[] },
    Preset { name: "Gentle", knobs: &[(0, 0.15), (3, 1.0), (4, 0.2)] },
    Preset { name: "Warm", knobs: &[(1, -0.3), (4, 0.45), (5, 1.0)] },
    Preset { name: "Bright and wide", knobs: &[(1, 0.3), (3, 1.4), (4, 0.45), (5, 2.0)] },
    Preset { name: "Club", knobs: &[(0, 0.3), (2, 160.0), (3, 1.2), (4, 0.7), (5, 3.0), (6, -1.0)] },
];

/// The most the tone tips, in dB, and how much of Width the middle of the band takes.
const TIPS: f32 = 3.0;
const MIDDLE: f32 = 0.4;

/// What goes on the master before a song leaves: what rings is pressed back, the tone tipped a little, the bass put
/// in the centre and the top opened, and the whole made loud under a ceiling. The parts are Tame, Tilt, Imager and
/// Loud themselves, in a row; it is late by what they are, which only a master can afford.
#[derive(Debug)]
pub struct Master {
    p: [f32; 7],
    smooth: Tame,
    tone: Tilt,
    width: Imager,
    loud: Loud,
    late: usize,
}

impl Master {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            p: MASTER_PARAMS.map(|d| d.default),
            smooth: Tame::new(rate),
            tone: Tilt::new(rate),
            width: Imager::new(rate),
            loud: Loud::new(rate),
            late: 0,
        };
        // Each part starts as it does on its own, with every knob at its start.
        let starts: [&[Desc]; 4] = [&TAME_PARAMS, &TILT_PARAMS, &IMAGER_PARAMS, &LOUD_PARAMS];
        for (part, descs) in fx.parts().into_iter().zip(starts) {
            for (i, d) in descs.iter().enumerate() {
                part.set(i, d.default);
            }
        }
        // A light hand on what rings, over the whole band; the lows of the picture in the centre.
        for (knob, value) in [(1, 4.0), (5, 80.0), (6, 20_000.0)] {
            fx.smooth.set(knob, value);
        }
        fx.width.set(2, 0.0);
        for i in 0..MASTER_PARAMS.len() {
            fx.set(i, fx.p[i]);
        }
        fx.late = fx.parts().iter().map(|p| p.latency()).sum();
        fx
    }

    fn parts(&mut self) -> [&mut dyn Effect; 4] {
        [&mut self.smooth, &mut self.tone, &mut self.width, &mut self.loud]
    }
}

impl Effect for Master {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &MASTER_PARAMS, i, v) {
            return;
        }
        let v = self.p[i];
        match i {
            0 => self.smooth.set(0, v),
            1 => self.tone.set(0, TIPS * v),
            2 => self.width.set(0, v),
            3 => {
                self.width.set(3, 1.0 + MIDDLE * (v - 1.0));
                self.width.set(4, v);
            }
            4 => self.loud.set(0, v),
            5 => self.loud.set(1, v),
            _ => self.loud.set(2, v),
        }
    }

    fn prepare(&mut self) {
        self.parts().into_iter().for_each(|p| p.prepare());
    }

    fn process(&mut self, b: Block<'_>) {
        let transport = b.transport;
        for part in self.parts() {
            part.process(Block { left: &mut *b.left, right: &mut *b.right, key: None, transport });
        }
    }

    fn reset(&mut self) {
        self.parts().into_iter().for_each(|p| p.reset());
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        self.late + self.smooth.tail().max(self.loud.tail())
    }

    fn reduction(&self) -> f32 {
        self.loud.reduction()
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A mix: a bass on the left, a chord, hits and hiss, not the same on both sides.
    fn mix() -> (Vec<f32>, Vec<f32>) {
        let mut noise = crate::dsp::Noise::default();
        let (bass, a, b) = (sine(60.0, 0.3, 96_000), sine(330.0, 0.15, 96_000), sine(2500.0, 0.1, 96_000));
        (0..96_000)
            .map(|i| {
                let hit = 0.3 * (-((i % 12_000) as f32) / 700.0).exp() * noise.white();
                (bass[i] + a[i] + hit, 0.3 * bass[i] + b[i] - 0.6 * hit)
            })
            .unzip()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_master_is_its_parts_in_a_row() {
        let (x, y) = mix();
        let knobs = [(0, 0.5), (1, 0.5), (2, 150.0), (3, 1.5), (4, 0.6), (5, 2.0), (6, -1.0)];
        let mut fx = made(EffectKind::Master, &knobs);
        let (mut l, mut r) = (x.clone(), y.clone());
        run(fx.as_mut(), &mut l, &mut r, None);
        let (mut wl, mut wr) = (x.clone(), y.clone());
        let parts: [(EffectKind, &[(usize, f32)]); 4] = [
            (EffectKind::Tame, &[(0, 0.5), (1, 4.0), (5, 80.0), (6, 20_000.0)]),
            (EffectKind::Tilt, &[(0, 1.5)]),
            (EffectKind::Imager, &[(0, 150.0), (2, 0.0), (3, 1.2), (4, 1.5)]),
            (EffectKind::Loud, &[(0, 0.6), (1, 2.0), (2, -1.0)]),
        ];
        for (kind, knobs) in parts {
            run(made(kind, knobs).as_mut(), &mut wl, &mut wr, None);
        }
        let sides = l.iter().zip(&wl).chain(r.iter().zip(&wr));
        let off = sides.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-5 && peak(&l) > 0.3 && fx.latency() > 2000, "{off}");
        // Under its ceiling, louder than it went in, and the bass in the centre.
        let power = |x: &[f32]| x[48_000..].iter().map(|v| v * v).sum::<f32>();
        assert!(
            peak(&l).max(peak(&r)) <= 10f32.powf(-1.0 / 20.0) + 1e-3 && power(&l) + power(&r) > power(&x) + power(&y)
        );
        let (left, right) = (level_at(&l[48_000..], 60.0), level_at(&r[48_000..], 60.0));
        assert!((left / right - 1.0).abs() < 0.05 && fx.reduction() <= 0.0, "{left} {right}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_everything_at_nothing_a_note_passes_as_it_is() {
        let nothing = [(0, 0.0), (1, 0.0), (3, 1.0), (4, 0.0)];
        let out = through(made(EffectKind::Master, &nothing).as_mut(), &sine(1000.0, 0.3, 48_000)).0;
        assert!((level_at(&out[24_000..], 1000.0) - 0.3).abs() < 0.003, "{}", level_at(&out[24_000..], 1000.0));
    }
}
