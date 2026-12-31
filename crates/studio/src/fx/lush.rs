//! A lead or a pad made wide and deep in one slot: thickened, echoed from side to side, and set in a room.

use super::kit::Glide;
use super::presets::Preset;
use super::rig::pedal;
use super::{
    Block, DELAY_PARAMS, DOUBLE_PARAMS, Delay, Double, Effect, REVERB_PARAMS, Reverb, TILT_PARAMS, Tilt, store,
};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const LUSH_PARAMS: [Desc; 6] = [
    desc("Thicken", 0.0, 1.0, 0.4),
    desc("Echo", 0.0, 1.0, 0.25),
    desc("Echo beats", 0.0, 2.0, 0.75),
    desc("Room", 0.0, 1.0, 0.35),
    desc("Bright", -1.0, 1.0, 0.0),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const LUSH_PRESETS: &[Preset] = &[
    Preset { name: "Wide lead", knobs: &[] },
    Preset { name: "Pad in a hall", knobs: &[(0, 0.7), (1, 0.1), (3, 0.8), (4, -0.2)] },
    Preset { name: "Pluck echoes", knobs: &[(0, 0.2), (1, 0.6), (2, 0.5), (3, 0.2), (4, 0.2)] },
    Preset { name: "Keys, a little", knobs: &[(0, 0.25), (1, 0.0), (3, 0.25)] },
    Preset { name: "Dream", knobs: &[(0, 1.0), (1, 0.5), (2, 1.5), (3, 1.0)] },
];

/// The one-knob parts, and what each sets on the effect behind it: (its knob, the value at nothing, at the most).
const THICKENS: [(usize, f32, f32); 2] = [(2, 6.0, 14.0), (6, 0.0, 0.5)];
const ECHOES: [(usize, f32, f32); 2] = [(2, 0.25, 0.6), (5, 0.0, 0.4)];
/// The most of the room that is heard, and the most the tone tips, in dB.
const ROOM: f32 = 0.5;
const TIPS: f32 = 4.0;

/// What a synth line is given to fill a song: copies beside it for width, an echo that goes from side to side in
/// time, a large room that stays under the notes, and a tilt of the tone. A part at nothing is out of the chain.
/// The parts are Tilt, Double, Delay and Reverb themselves, in a row.
#[derive(Debug)]
pub struct Lush {
    p: [f32; 6],
    tone: Tilt,
    thick: Double,
    echo: Delay,
    room: Reverb,
    /// The copies, the echo and the room at nothing, played out and cleared.
    rests: [bool; 3],
    out: Glide,
    late: usize,
}

impl Lush {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            p: LUSH_PARAMS.map(|d| d.default),
            tone: Tilt::new(rate),
            thick: Double::new(rate),
            echo: Delay::new(rate),
            room: Reverb::new(rate),
            rests: [true; 3],
            out: Glide::default(),
            late: 0,
        };
        // Each part starts as it does on its own, with every knob at its start.
        let starts: [&[Desc]; 4] = [&TILT_PARAMS, &DOUBLE_PARAMS, &DELAY_PARAMS, &REVERB_PARAMS];
        for (part, descs) in fx.parts().into_iter().zip(starts) {
            for (i, d) in descs.iter().enumerate() {
                part.set(i, d.default);
            }
        }
        // An echo from side to side with its lows cut; a large room, thin below and a little under the notes.
        for (knob, value) in [(3, 1.0), (6, 250.0)] {
            fx.echo.set(knob, value);
        }
        for (knob, value) in [(0, 0.8), (4, 20.0), (5, 200.0), (8, 0.3)] {
            fx.room.set(knob, value);
        }
        for i in 0..LUSH_PARAMS.len() {
            fx.set(i, fx.p[i]);
        }
        fx.late = fx.parts().iter().map(|p| p.latency()).sum();
        fx
    }

    fn parts(&mut self) -> [&mut dyn Effect; 4] {
        [&mut self.tone, &mut self.thick, &mut self.echo, &mut self.room]
    }
}

impl Effect for Lush {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &LUSH_PARAMS, i, v) {
            return;
        }
        let v = self.p[i];
        match i {
            0 => THICKENS.iter().for_each(|&(knob, none, most)| self.thick.set(knob, none + (most - none) * v)),
            1 => ECHOES.iter().for_each(|&(knob, none, most)| self.echo.set(knob, none + (most - none) * v)),
            2 => self.echo.set(1, v),
            3 => self.room.set(3, ROOM * v),
            4 => self.tone.set(0, TIPS * v),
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
        run(&mut self.tone);
        pedal(&mut run, &mut self.rests[0], &mut self.thick, self.p[0]);
        pedal(&mut run, &mut self.rests[1], &mut self.echo, self.p[1]);
        pedal(&mut run, &mut self.rests[2], &mut self.room, self.p[3]);
        let out = self.out.to(db_to_gain(self.p[5]), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            (*l, *r) = (*l * out.at(i), *r * out.at(i));
        }
    }

    fn reset(&mut self) {
        self.parts().into_iter().for_each(|p| p.reset());
        self.rests = [true; 3];
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        let echo = if self.p[1] > 0.0 { self.echo.tail() } else { 0 };
        let room = if self.p[3] > 0.0 { self.room.tail() } else { 0 };
        self.late + self.thick.tail() + echo.saturating_add(room)
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// Plucked notes with gaps between them.
    fn notes() -> Vec<f32> {
        let (a, b) = (sine(440.0, 0.4, 96_000), sine(660.0, 0.2, 96_000));
        (0..96_000).map(|i| (-((i % 24_000) as f32) / 3000.0).exp() * (a[i] + b[i])).collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_lush_chain_is_its_parts_in_a_row() {
        let x = notes();
        let knobs = [(0, 0.5), (1, 0.5), (2, 0.5), (3, 0.6), (4, 0.5), (5, -2.0)];
        let (l, r) = through(made(EffectKind::Lush, &knobs).as_mut(), &x);
        let (mut wl, mut wr) = (x.clone(), x.clone());
        let parts: [(EffectKind, &[(usize, f32)]); 4] = [
            (EffectKind::Tilt, &[(0, 2.0)]),
            (EffectKind::Double, &[(2, 10.0), (6, 0.25)]),
            (EffectKind::Delay, &[(1, 0.5), (2, 0.425), (3, 1.0), (5, 0.2), (6, 250.0)]),
            (EffectKind::Reverb, &[(0, 0.8), (3, 0.3), (4, 20.0), (5, 200.0), (8, 0.3)]),
        ];
        for (kind, knobs) in parts {
            run(made(kind, knobs).as_mut(), &mut wl, &mut wr, None);
        }
        let gain = 10f32.powf(-2.0 / 20.0);
        let sides = l.iter().zip(&wl).chain(r.iter().zip(&wr));
        let off = sides.fold(0.0f32, |m, (a, b)| m.max((a - b * gain).abs()));
        assert!(off < 1e-5 && peak(&l) > 0.1 && l != r, "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_everything_at_nothing_the_sound_is_as_it_was() {
        let x = notes();
        let mut fx = made(EffectKind::Lush, &[(0, 0.0), (1, 0.0), (3, 0.0)]);
        let (l, r) = through(fx.as_mut(), &x);
        assert!(l == x && r == x && fx.latency() == 0 && fx.tail() < 48_000);
    }
}
