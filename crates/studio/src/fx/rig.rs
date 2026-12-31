//! A guitar's whole signal chain in one slot: gate, squeeze, amp and speaker, chorus, echo and room.

use super::kit::Glide;
use super::presets::Preset;
use super::{
    AMP_PARAMS, Amp, Block, CHORUS_PARAMS, COMP_PARAMS, Chorus, Compressor, DELAY_PARAMS, Delay, Effect, GATE_PARAMS,
    Gate, REVERB_PARAMS, Reverb, store,
};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const RIG_PARAMS: [Desc; 15] = [
    desc("Gate threshold", -80.0, 0.0, -65.0),
    desc("Squeeze", 0.0, 1.0, 0.25),
    desc("Voice", 0.0, 3.0, 1.0),
    desc("Gain", 0.0, 1.0, 0.5),
    desc("Low gain", -12.0, 12.0, 0.0),
    desc("Mid gain", -12.0, 12.0, 0.0),
    desc("High gain", -12.0, 12.0, 0.0),
    desc("Presence", 0.0, 1.0, 0.3),
    desc("Speaker", 0.0, 4.0, 3.0),
    desc("Chorus", 0.0, 1.0, 0.0),
    desc("Delay time", 1.0, 2000.0, 375.0),
    desc("Delay beats", 0.0, 4.0, 0.75),
    desc("Delay", 0.0, 1.0, 0.0),
    desc("Reverb", 0.0, 1.0, 0.2),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const RIG_PRESETS: &[Preset] = &[
    Preset { name: "Crunch", knobs: &[] },
    Preset { name: "Clean chorus", knobs: &[(2, 0.0), (3, 0.35), (8, 2.0), (9, 0.6), (13, 0.3)] },
    Preset { name: "Lead", knobs: &[(1, 0.4), (2, 2.0), (3, 0.75), (5, 2.0), (12, 0.35), (13, 0.25)] },
    Preset { name: "Slapback", knobs: &[(3, 0.45), (8, 2.0), (10, 110.0), (11, 0.0), (12, 0.5), (13, 0.1)] },
    Preset { name: "Ambient", knobs: &[(2, 0.0), (3, 0.3), (8, 2.0), (9, 0.4), (12, 0.6), (13, 0.7)] },
    Preset { name: "Bass", knobs: &[(0, -70.0), (1, 0.5), (2, 3.0), (3, 0.45), (8, 4.0), (13, 0.0)] },
    Preset { name: "Wall", knobs: &[(0, -50.0), (1, 0.5), (2, 2.0), (3, 0.95), (4, 3.0), (5, -3.0), (13, 0.1)] },
];

/// The pedals that can be left out, in the order they are played.
const SQUEEZE: usize = 0;
const CHORUS: usize = 1;
const ECHO: usize = 2;
const ROOM: usize = 3;

/// What stands between a guitar and the tape: a gate for the hum, a compressor on one knob, an amp with its tone
/// knobs and speaker, then chorus, echo and room, each on one knob and out of the chain at nothing. The parts are the
/// separate effects themselves, in a row.
#[derive(Debug)]
pub struct Rig {
    p: [f32; 15],
    gate: Gate,
    comp: Compressor,
    amp: Amp,
    chorus: Chorus,
    delay: Delay,
    reverb: Reverb,
    /// The pedals at nothing that have played out and been cleared.
    rests: [bool; 4],
    out: Glide,
    late: usize,
}

impl Rig {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            p: RIG_PARAMS.map(|d| d.default),
            gate: Gate::new(rate),
            comp: Compressor::new(rate),
            amp: Amp::new(rate),
            chorus: Chorus::new(rate),
            delay: Delay::new(rate),
            reverb: Reverb::new(rate),
            rests: [false; 4],
            out: Glide::default(),
            late: 0,
        };
        // Each part starts as it does on its own, with every knob at its start, before the rig's knobs set theirs.
        let starts: [&[Desc]; 6] =
            [&GATE_PARAMS, &COMP_PARAMS, &AMP_PARAMS, &CHORUS_PARAMS, &DELAY_PARAMS, &REVERB_PARAMS];
        for (part, descs) in fx.parts().into_iter().zip(starts) {
            for (i, d) in descs.iter().enumerate() {
                part.set(i, d.default);
            }
        }
        for i in 0..RIG_PARAMS.len() {
            fx.set(i, fx.p[i]);
        }
        fx.late = fx.parts().iter().map(|p| p.latency()).sum();
        fx
    }

    fn parts(&mut self) -> [&mut dyn Effect; 6] {
        [&mut self.gate, &mut self.comp, &mut self.amp, &mut self.chorus, &mut self.delay, &mut self.reverb]
    }
}

/// What each one-knob pedal sets on the effect behind it: (its knob, the value at nothing, the value at the most).
const SQUEEZES: [(usize, f32, f32); 3] = [(0, 0.0, -36.0), (1, 1.0, 6.0), (4, 0.0, 9.0)];
const ECHOES: [(usize, f32, f32); 2] = [(5, 0.0, 0.5), (2, 0.2, 0.6)];

/// Plays a block through a pedal that is in use. One at nothing plays one more block, for its level to get there,
/// and is then cleared: no old echo when it returns.
pub(super) fn pedal(run: &mut impl FnMut(&mut dyn Effect), rests: &mut bool, fx: &mut dyn Effect, amount: f32) {
    if amount > 0.0 {
        *rests = false;
        run(fx);
    } else if !*rests {
        run(fx);
        fx.reset();
        *rests = true;
    }
}

impl Effect for Rig {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &RIG_PARAMS, i, v) {
            return;
        }
        let v = self.p[i];
        match i {
            0 => self.gate.set(0, v),
            1 => SQUEEZES.iter().for_each(|&(knob, none, most)| self.comp.set(knob, none + (most - none) * v)),
            2..=8 => self.amp.set(i - 2, v),
            9 => self.chorus.set(4, 0.5 * v),
            10 | 11 => self.delay.set(i - 10, v),
            12 => ECHOES.iter().for_each(|&(knob, none, most)| self.delay.set(knob, none + (most - none) * v)),
            13 => self.reverb.set(3, 0.6 * v),
            _ => {}
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let transport = b.transport;
        let mut run = |fx: &mut dyn Effect| {
            fx.process(Block { left: &mut *b.left, right: &mut *b.right, key: None, transport });
        };
        run(&mut self.gate);
        pedal(&mut run, &mut self.rests[SQUEEZE], &mut self.comp, self.p[1]);
        run(&mut self.amp);
        pedal(&mut run, &mut self.rests[CHORUS], &mut self.chorus, self.p[9]);
        pedal(&mut run, &mut self.rests[ECHO], &mut self.delay, self.p[12]);
        pedal(&mut run, &mut self.rests[ROOM], &mut self.reverb, self.p[13]);
        let out = self.out.to(db_to_gain(self.p[14]), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            (*l, *r) = (*l * out.at(i), *r * out.at(i));
        }
    }

    fn prepare(&mut self) {
        self.parts().into_iter().for_each(|p| p.prepare());
    }

    fn reset(&mut self) {
        self.parts().into_iter().for_each(|p| p.reset());
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        let echo = if self.p[12] > 0.0 { self.delay.tail() } else { 0 };
        let room = if self.p[13] > 0.0 { self.reverb.tail() } else { 0 };
        self.late + self.gate.tail().max(self.amp.tail()) + echo.saturating_add(room)
    }

    fn reduction(&self) -> f32 {
        self.comp.reduction()
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// Plucked notes with silence between them.
    fn playing() -> Vec<f32> {
        let (a, b) = (sine(196.0, 0.5, 48_000), sine(392.0, 0.2, 48_000));
        (0..48_000).map(|i| (-((i % 16_000) as f32) / 2500.0).exp() * (a[i] + b[i])).collect()
    }

    /// The separate effects in the rig's order, set as its knobs set them.
    fn row(x: &[f32], parts: &[(EffectKind, &[(usize, f32)])]) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (x.to_vec(), x.to_vec());
        for (kind, knobs) in parts {
            run(made(kind.clone(), knobs).as_mut(), &mut l, &mut r, None);
        }
        (l, r)
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_rig_is_its_parts_in_a_row() {
        let x = playing();
        let knobs =
            [(0, -50.0), (1, 0.5), (2, 2.0), (3, 0.7), (5, 3.0), (8, 2.0), (9, 0.8), (11, 0.5), (12, 0.5), (13, 0.5)];
        let out = through(made(EffectKind::Rig, &knobs).as_mut(), &x);
        let want = row(
            &x,
            &[
                (EffectKind::Gate, &[(0, -50.0)]),
                (EffectKind::Compressor, &[(0, -18.0), (1, 3.5), (4, 4.5)]),
                (EffectKind::Amp, &[(0, 2.0), (1, 0.7), (3, 3.0), (6, 2.0)]),
                (EffectKind::Chorus, &[(4, 0.4)]),
                (EffectKind::Delay, &[(1, 0.5), (5, 0.25), (2, 0.4)]),
                (EffectKind::Reverb, &[(3, 0.3)]),
            ],
        );
        let sides = out.0.iter().zip(&want.0).chain(out.1.iter().zip(&want.1));
        let off = sides.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-6 && peak(&out.0) > 0.05 && out.0 != out.1, "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn pedals_at_nothing_are_out_of_the_chain() {
        let x = playing();
        let amp = [(2, 0.0), (3, 0.4), (4, -2.0), (7, 0.6)];
        let out = through(made(EffectKind::Rig, &[&amp[..], &[(1, 0.0), (13, 0.0)]].concat()).as_mut(), &x);
        let want = row(
            &x,
            &[(EffectKind::Gate, &[(0, -65.0)]), (EffectKind::Amp, &[(0, 0.0), (1, 0.4), (2, -2.0), (5, 0.6)])],
        );
        let off = out.0.iter().zip(&want.0).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-4 && peak(&want.0) > 0.05, "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn an_echo_turned_off_and_on_again_brings_nothing_old_back() {
        let mut fx = made(EffectKind::Rig, &[(12, 1.0), (13, 1.0)]);
        let _ = through(fx.as_mut(), &playing());
        fx.set(12, 0.0);
        fx.set(13, 0.0);
        // Long enough for the amp to fall silent, so only what the pedals kept could still sound.
        let _ = through(fx.as_mut(), &vec![0.0; 96_000]);
        fx.set(12, 1.0);
        fx.set(13, 1.0);
        let out = through(fx.as_mut(), &vec![0.0; 48_000]).0;
        assert!(peak(&out) < 1e-5 && fx.tail() > 48_000, "{}", peak(&out));
    }
}
