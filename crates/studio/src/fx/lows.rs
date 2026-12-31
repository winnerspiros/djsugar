//! A bass line or an 808 made to sit in one slot: levelled, given growl and weight, with a sub under it.

use super::kit::Glide;
use super::presets::Preset;
use super::{BASS_PARAMS, Bass, Block, COMP_PARAMS, Compressor, Effect, HEAT_PARAMS, Heat, store};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const LOWS_PARAMS: [Desc; 6] = [
    desc("Level", 0.0, 1.0, 0.5),
    desc("Growl", 0.0, 1.0, 0.3),
    desc("Weight", 0.0, 1.0, 0.35),
    desc("Sub", 0.0, 1.0, 0.0),
    desc("Freq", 40.0, 250.0, 90.0),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const LOWS_PRESETS: &[Preset] = &[
    Preset { name: "Round bass", knobs: &[] },
    Preset { name: "808", knobs: &[(0, 0.6), (1, 0.55), (2, 0.5), (4, 60.0)] },
    Preset { name: "Growler", knobs: &[(0, 0.7), (1, 1.0), (2, 0.2), (4, 110.0)] },
    Preset { name: "Sub under it", knobs: &[(1, 0.15), (2, 0.3), (3, 0.7), (4, 110.0)] },
    Preset { name: "Heard on a phone", knobs: &[(0, 0.6), (1, 0.8), (2, 0.1), (4, 140.0), (5, -2.0)] },
];

/// The one-knob parts, and what each sets on the effect behind it: (its knob, the value at nothing, at the most).
const LEVELS: [(usize, f32, f32); 3] = [(0, 0.0, -30.0), (1, 1.0, 6.0), (4, 0.0, 9.0)];
const GROWLS: [(usize, f32, f32); 3] = [(2, 0.0, 5.0), (3, 0.0, 16.0), (4, 0.0, 6.0)];
/// The most the lows are lifted, in dB.
const LIFT: f32 = 12.0;

/// What a bass needs to hold a song up on any speaker: a compressor so every note is as loud, drive in its middle
/// so it is heard where there is no low end, weight and overtones around its own frequency, and a sub an octave
/// under it. The lows stay in the centre. The parts are Compressor, Heat and Bass themselves, in a row.
#[derive(Debug)]
pub struct Lows {
    p: [f32; 6],
    leveler: Compressor,
    growl: Heat,
    weight: Bass,
    out: Glide,
    late: usize,
}

impl Lows {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            p: LOWS_PARAMS.map(|d| d.default),
            leveler: Compressor::new(rate),
            growl: Heat::new(rate),
            weight: Bass::new(rate),
            out: Glide::default(),
            late: 0,
        };
        // Each part starts as it does on its own, with every knob at its start.
        let starts: [&[Desc]; 3] = [&COMP_PARAMS, &HEAT_PARAMS, &BASS_PARAMS];
        for (part, descs) in fx.parts().into_iter().zip(starts) {
            for (i, d) in descs.iter().enumerate() {
                part.set(i, d.default);
            }
        }
        // The compressor is quick enough to catch each note; the growl is the warm kind.
        for (knob, value) in [(2, 15.0), (3, 90.0)] {
            fx.leveler.set(knob, value);
        }
        fx.growl.set(8, 1.0);
        for i in 0..LOWS_PARAMS.len() {
            fx.set(i, fx.p[i]);
        }
        fx.late = fx.parts().iter().map(|p| p.latency()).sum();
        fx
    }

    fn parts(&mut self) -> [&mut dyn Effect; 3] {
        [&mut self.leveler, &mut self.growl, &mut self.weight]
    }
}

impl Effect for Lows {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &LOWS_PARAMS, i, v) {
            return;
        }
        let v = self.p[i];
        match i {
            0 => LEVELS.iter().for_each(|&(knob, none, most)| self.leveler.set(knob, none + (most - none) * v)),
            1 => {
                GROWLS.iter().for_each(|&(knob, none, most)| self.growl.set(knob, none + (most - none) * v));
                self.weight.set(3, v);
            }
            2 => self.weight.set(1, LIFT * v),
            3 => self.weight.set(2, v),
            4 => self.weight.set(0, v),
            _ => {}
        }
    }

    fn prepare(&mut self) {
        self.parts().into_iter().for_each(|p| p.prepare());
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let transport = b.transport;
        for part in self.parts() {
            part.process(Block { left: &mut *b.left, right: &mut *b.right, key: None, transport });
        }
        let out = self.out.to(db_to_gain(self.p[5]), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            (*l, *r) = (*l * out.at(i), *r * out.at(i));
        }
    }

    fn reset(&mut self) {
        self.parts().into_iter().for_each(|p| p.reset());
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        self.late + self.growl.tail().max(self.weight.tail())
    }

    fn reduction(&self) -> f32 {
        self.leveler.reduction()
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A bass line: notes of 55 and 82 Hz, loud and soft in turn, a little more on the left.
    fn line() -> (Vec<f32>, Vec<f32>) {
        let (a, b) = (sine(55.0, 0.5, 96_000), sine(82.4, 0.5, 96_000));
        (0..96_000)
            .map(|i| {
                let (note, at) = (i / 12_000, (i % 12_000) as f32);
                let loud = if note % 2 == 0 { 1.0 } else { 0.35 } * (-at / 9000.0).exp();
                let x = loud * if note % 4 < 2 { a[i] } else { b[i] };
                (x, 0.7 * x)
            })
            .unzip()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_low_end_is_its_parts_in_a_row() {
        let (x, y) = line();
        let knobs = [(0, 0.8), (1, 0.5), (2, 0.5), (3, 0.4), (4, 70.0), (5, -3.0)];
        let mut fx = made(EffectKind::Lows, &knobs);
        let (mut l, mut r) = (x.clone(), y.clone());
        run(fx.as_mut(), &mut l, &mut r, None);
        let (mut wl, mut wr) = (x.clone(), y.clone());
        let parts: [(EffectKind, &[(usize, f32)]); 3] = [
            (EffectKind::Compressor, &[(0, -24.0), (1, 5.0), (2, 15.0), (3, 90.0), (4, 7.2)]),
            (EffectKind::Heat, &[(2, 2.5), (3, 8.0), (4, 3.0), (8, 1.0)]),
            (EffectKind::Bass, &[(0, 70.0), (1, 6.0), (2, 0.4), (3, 0.5)]),
        ];
        for (kind, knobs) in parts {
            run(made(kind, knobs).as_mut(), &mut wl, &mut wr, None);
        }
        let gain = 10f32.powf(-3.0 / 20.0);
        let sides = l.iter().zip(&wl).chain(r.iter().zip(&wr));
        let off = sides.fold(0.0f32, |m, (a, b)| m.max((a - b * gain).abs()));
        // The knobs are worked out, not typed: the last bit of each may differ.
        assert!(off < 5e-4 && peak(&l) > 0.1 && fx.reduction() <= 0.0, "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn growl_is_heard_over_the_note_and_level_brings_the_notes_together() {
        let x = sine(55.0, 0.4, 48_000);
        let over = |growl: f32| {
            let out = through(made(EffectKind::Lows, &[(0, 0.0), (1, growl), (2, 0.0)]).as_mut(), &x).0;
            (2..=6).map(|h| level_at(&out[24_000..], 55.0 * h as f32)).sum::<f32>()
        };
        assert!(over(1.0) > 10.0 * over(0.0) && over(1.0) > 0.05, "{} {}", over(0.0), over(1.0));
        let (x, _) = line();
        let apart = |level: f32| {
            let out = through(made(EffectKind::Lows, &[(0, level), (1, 0.0), (2, 0.0)]).as_mut(), &x).0;
            // A loud note and the soft one after it, each once the compressor has hold of it.
            level_at(&out[51_000..57_000], 55.0) / level_at(&out[63_000..69_000], 55.0)
        };
        assert!(apart(0.0) > 2.5 && apart(1.0) < 0.75 * apart(0.0), "{} {}", apart(0.0), apart(1.0));
    }
}
