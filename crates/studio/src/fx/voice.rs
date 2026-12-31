//! A voice made ready in one slot: cleaned, levelled, brightened, its S's tamed, doubled and given a room.

use super::kit::Glide;
use super::presets::Preset;
use super::rig::pedal;
use super::{
    Block, DEESS_PARAMS, DOUBLE_PARAMS, DeEss, Double, Effect, GATE_PARAMS, Gate, OPTO_PARAMS, Opto, REVERB_PARAMS,
    RIDER_PARAMS, Reverb, Rider, TILT_PARAMS, Tilt, store,
};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const VOICE_PARAMS: [Desc; 8] = [
    desc("Low cut", 20.0, 300.0, 90.0),
    desc("Gate threshold", -80.0, -20.0, -65.0),
    desc("Level", 0.0, 1.0, 0.5),
    desc("Bright", -1.0, 1.0, 0.25),
    desc("De-ess", 0.0, 1.0, 0.4),
    desc("Double", 0.0, 1.0, 0.0),
    desc("Room", 0.0, 1.0, 0.25),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const VOICE_PRESETS: &[Preset] = &[
    Preset { name: "Lead", knobs: &[] },
    Preset { name: "Rap", knobs: &[(0, 110.0), (2, 0.7), (3, 0.35), (5, 0.25), (6, 0.1)] },
    Preset { name: "Soft and close", knobs: &[(0, 70.0), (2, 0.35), (3, 0.1), (4, 0.55), (6, 0.15)] },
    Preset { name: "Backing voices", knobs: &[(0, 140.0), (2, 0.7), (3, 0.4), (5, 0.8), (6, 0.5)] },
    Preset { name: "Spoken word", knobs: &[(0, 80.0), (1, -55.0), (2, 0.75), (3, 0.1), (4, 0.5), (6, 0.0)] },
    Preset { name: "Wide chorus", knobs: &[(2, 0.6), (5, 1.0), (6, 0.6)] },
];

/// The one-knob parts, and what each sets on the effect behind it: (its knob, the value at nothing, at the most).
const LEVELS: [(usize, f32, f32); 2] = [(0, 0.0, 0.45), (1, 0.0, 8.0)];
const ESSES: [(usize, f32, f32); 2] = [(1, -6.0, -14.0), (2, 0.0, 14.0)];
/// The most the rider moves, and the tone tips, in dB; the most of the copies and of the room that is heard.
const RIDES: f32 = 12.0;
const TIPS: f32 = 6.0;
const COPIES: f32 = 0.5;
const ROOM: f32 = 0.4;

/// What a recorded voice needs before it sits in a song, in an engineer's order: a low cut and a gate for the room it
/// was recorded in, a tilt towards the light, the S's turned down, a rider and a leveler to keep every word level, a
/// double for width, and a room that stays under the words. The parts are the effects themselves, in a row.
#[derive(Debug)]
pub struct Voice {
    p: [f32; 8],
    gate: Gate,
    tone: Tilt,
    esses: DeEss,
    rider: Rider,
    leveler: Opto,
    double: Double,
    room: Reverb,
    /// The double and the room at nothing, played out and cleared.
    rests: [bool; 2],
    out: Glide,
    late: usize,
}

impl Voice {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            p: VOICE_PARAMS.map(|d| d.default),
            gate: Gate::new(rate),
            tone: Tilt::new(rate),
            esses: DeEss::new(rate),
            rider: Rider::new(rate),
            leveler: Opto::new(rate),
            double: Double::new(rate),
            room: Reverb::new(rate),
            rests: [true; 2],
            out: Glide::default(),
            late: 0,
        };
        // Each part starts as it does on its own, with every knob at its start.
        let starts: [&[Desc]; 7] =
            [&GATE_PARAMS, &TILT_PARAMS, &DEESS_PARAMS, &RIDER_PARAMS, &OPTO_PARAMS, &DOUBLE_PARAMS, &REVERB_PARAMS];
        for (part, descs) in fx.parts().into_iter().zip(starts) {
            for (i, d) in descs.iter().enumerate() {
                part.set(i, d.default);
            }
        }
        // The tilt turns about 1.2 kHz; the room is a small one, late, thin below and ducked under the words.
        fx.tone.set(1, 1200.0);
        for (knob, value) in [(0, 0.5), (4, 30.0), (5, 200.0), (8, 0.6)] {
            fx.room.set(knob, value);
        }
        for i in 0..VOICE_PARAMS.len() {
            fx.set(i, fx.p[i]);
        }
        fx.late = fx.parts().iter().map(|p| p.latency()).sum();
        fx
    }

    fn parts(&mut self) -> [&mut dyn Effect; 7] {
        [
            &mut self.gate,
            &mut self.tone,
            &mut self.esses,
            &mut self.rider,
            &mut self.leveler,
            &mut self.double,
            &mut self.room,
        ]
    }
}

impl Effect for Voice {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &VOICE_PARAMS, i, v) {
            return;
        }
        let v = self.p[i];
        match i {
            0 => self.tone.set(2, v),
            1 => self.gate.set(0, v),
            2 => {
                self.rider.set(1, RIDES * v);
                LEVELS.iter().for_each(|&(knob, none, most)| self.leveler.set(knob, none + (most - none) * v));
            }
            3 => self.tone.set(0, TIPS * v),
            4 => ESSES.iter().for_each(|&(knob, none, most)| self.esses.set(knob, none + (most - none) * v)),
            5 => self.double.set(6, COPIES * v),
            6 => self.room.set(3, ROOM * v),
            _ => {}
        }
    }

    fn prepare(&mut self) {
        self.parts().into_iter().for_each(|p| p.prepare());
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let transport = b.transport;
        let mut run = |fx: &mut dyn Effect| {
            fx.process(Block { left: &mut *b.left, right: &mut *b.right, key: None, transport });
        };
        run(&mut self.gate);
        run(&mut self.tone);
        run(&mut self.esses);
        run(&mut self.rider);
        run(&mut self.leveler);
        pedal(&mut run, &mut self.rests[0], &mut self.double, self.p[5]);
        pedal(&mut run, &mut self.rests[1], &mut self.room, self.p[6]);
        let out = self.out.to(db_to_gain(self.p[7]), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            (*l, *r) = (*l * out.at(i), *r * out.at(i));
        }
    }

    fn reset(&mut self) {
        self.parts().into_iter().for_each(|p| p.reset());
        self.rests = [true; 2];
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        let room = if self.p[6] > 0.0 { self.room.tail() } else { 0 };
        self.late + self.gate.tail().max(self.double.tail()) + room
    }

    fn reduction(&self) -> f32 {
        self.leveler.reduction()
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// Words with gaps between them: a buzz with an S on it, loud and soft in turn.
    fn sung() -> Vec<f32> {
        let mut noise = crate::dsp::Noise::default();
        let (low, high) = (sine(180.0, 0.3, 96_000), sine(6500.0, 0.08, 96_000));
        (0..96_000)
            .map(|i| {
                let word = i % 24_000;
                let loud = if (i / 24_000) % 2 == 0 { 1.0 } else { 0.3 };
                if word < 16_000 { loud * (low[i] + high[i]) + 0.001 * noise.white() } else { 0.001 * noise.white() }
            })
            .collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_voice_is_its_parts_in_a_row() {
        let x = sung();
        let knobs = [(0, 120.0), (1, -50.0), (2, 0.8), (3, 0.5), (4, 0.5), (5, 0.6), (6, 0.5), (7, -3.0)];
        let (l, r) = through(made(EffectKind::Voice, &knobs).as_mut(), &x);
        let (mut wl, mut wr) = (x.clone(), x.clone());
        let parts: [(EffectKind, &[(usize, f32)]); 7] = [
            (EffectKind::Gate, &[(0, -50.0)]),
            (EffectKind::Tilt, &[(0, 3.0), (1, 1200.0), (2, 120.0)]),
            (EffectKind::DeEss, &[(1, -10.0), (2, 7.0)]),
            (EffectKind::Rider, &[(1, 9.6)]),
            (EffectKind::Opto, &[(0, 0.36), (1, 6.4)]),
            (EffectKind::Double, &[(6, 0.3)]),
            (EffectKind::Reverb, &[(0, 0.5), (3, 0.2), (4, 30.0), (5, 200.0), (8, 0.6)]),
        ];
        for (kind, knobs) in parts {
            run(made(kind, knobs).as_mut(), &mut wl, &mut wr, None);
        }
        let gain = 10f32.powf(-3.0 / 20.0);
        let sides = l.iter().zip(&wl).chain(r.iter().zip(&wr));
        let off = sides.fold(0.0f32, |m, (a, b)| m.max((a - b * gain).abs()));
        assert!(off < 1e-5 && peak(&l) > 0.05 && l != r, "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn loud_and_soft_words_come_out_nearer_and_the_gaps_stay_quiet() {
        let x = sung();
        let mut fx = made(EffectKind::Voice, &[(2, 1.0), (5, 0.0), (6, 0.0)]);
        let out = through(fx.as_mut(), &x).0;
        let word = |x: &[f32], k: usize| peak(&x[k * 24_000 + 8000..k * 24_000 + 16_000]);
        // The second pair of words, once the rider knows the voice: 10 dB apart going in.
        let (was, is) = (word(&x, 2) / word(&x, 3), word(&out, 2) / word(&out, 3));
        assert!(was > 3.0 && is < 0.6 * was, "{was} {is}");
        assert!(peak(&out[90_000..]) < 0.01 && fx.reduction() <= 0.0, "{}", peak(&out[90_000..]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_everything_at_nothing_a_note_passes_as_it_is() {
        let knobs = [(0, 20.0), (1, -80.0), (2, 0.0), (3, 0.0), (4, 0.0), (5, 0.0), (6, 0.0)];
        let out = through(made(EffectKind::Voice, &knobs).as_mut(), &sine(1000.0, 0.3, 24_000)).0;
        assert!((level_at(&out[12_000..], 1000.0) - 0.3).abs() < 0.003, "{}", level_at(&out[12_000..], 1000.0));
    }
}
