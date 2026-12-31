//! A drum bus in one slot: the hit sharpened, the kit glued, dirtied, brightened, clipped and given a room.

use super::kit::Glide;
use super::presets::Preset;
use super::rig::pedal;
use super::{
    Block, CLIP_PARAMS, COMP_PARAMS, Clipper, Compressor, Effect, HEAT_PARAMS, Heat, REVERB_PARAMS, Reverb,
    TILT_PARAMS, TRANSIENT_PARAMS, Tilt, Transient, store,
};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const DRUMS_PARAMS: [Desc; 8] = [
    desc("Punch", -1.0, 1.0, 0.3),
    desc("Sustain", -1.0, 1.0, 0.0),
    desc("Glue", 0.0, 1.0, 0.4),
    desc("Dirt", 0.0, 1.0, 0.2),
    desc("Bright", -1.0, 1.0, 0.1),
    desc("Clip", 0.0, 1.0, 0.3),
    desc("Room", 0.0, 1.0, 0.1),
    desc("Output", -24.0, 12.0, 0.0),
];

pub(super) const DRUMS_PRESETS: &[Preset] = &[
    Preset { name: "Tight kit", knobs: &[] },
    Preset { name: "Boom bap", knobs: &[(0, 0.2), (2, 0.5), (3, 0.5), (4, -0.2), (5, 0.6)] },
    Preset { name: "Trap", knobs: &[(0, 0.6), (1, -0.2), (2, 0.3), (4, 0.3), (5, 0.7), (6, 0.0)] },
    Preset { name: "Room kit", knobs: &[(1, 0.3), (2, 0.6), (6, 0.6)] },
    Preset { name: "Soft brushes", knobs: &[(0, -0.4), (2, 0.2), (3, 0.0), (5, 0.0), (6, 0.3)] },
    Preset { name: "Crushed", knobs: &[(0, 0.5), (1, 0.4), (2, 1.0), (3, 0.8), (5, 1.0)] },
];

/// The one-knob parts, and what each sets on the effect behind it: (its knob, the value at nothing, at the most).
const GLUES: [(usize, f32, f32); 3] = [(0, 0.0, -30.0), (1, 1.0, 4.0), (4, 0.0, 6.0)];
const DIRTS: [(usize, f32, f32); 3] = [(2, 0.0, 6.0), (3, 0.0, 14.0), (4, 0.0, 8.0)];
/// The most the tone tips and the clipper is driven, in dB, and the most of the room that is heard.
const TIPS: f32 = 5.0;
const PUSH: f32 = 12.0;
const ROOM: f32 = 0.35;

/// What a drum bus gets in a mix, in a mixer's order: the hits made harder or softer and longer or shorter, a slow
/// compressor that makes one kit of the drums, saturation that is strongest in the middle, a tilt of the tone, a
/// clipper that shaves the peaks for loudness, and a short room under it. The parts are the effects themselves.
#[derive(Debug)]
pub struct Drums {
    p: [f32; 8],
    hits: Transient,
    glue: Compressor,
    dirt: Heat,
    tone: Tilt,
    clip: Clipper,
    room: Reverb,
    /// The room at nothing, played out and cleared.
    rests: bool,
    out: Glide,
    late: usize,
}

impl Drums {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            p: DRUMS_PARAMS.map(|d| d.default),
            hits: Transient::new(rate),
            glue: Compressor::new(rate),
            dirt: Heat::new(rate),
            tone: Tilt::new(rate),
            clip: Clipper::new(rate),
            room: Reverb::new(rate),
            rests: true,
            out: Glide::default(),
            late: 0,
        };
        // Each part starts as it does on its own, with every knob at its start.
        let starts: [&[Desc]; 6] =
            [&TRANSIENT_PARAMS, &COMP_PARAMS, &HEAT_PARAMS, &TILT_PARAMS, &CLIP_PARAMS, &REVERB_PARAMS];
        for (part, descs) in fx.parts().into_iter().zip(starts) {
            for (i, d) in descs.iter().enumerate() {
                part.set(i, d.default);
            }
        }
        // The compressor lets the hits through and breathes with the beat; the dirt is the warm kind; the room is
        // small, thin below and ducked under the hits.
        for (knob, value) in [(2, 30.0), (3, 120.0)] {
            fx.glue.set(knob, value);
        }
        fx.dirt.set(8, 1.0);
        fx.tone.set(1, 900.0);
        for (knob, value) in [(0, 0.3), (4, 5.0), (5, 250.0), (8, 0.5)] {
            fx.room.set(knob, value);
        }
        for i in 0..DRUMS_PARAMS.len() {
            fx.set(i, fx.p[i]);
        }
        fx.late = fx.parts().iter().map(|p| p.latency()).sum();
        fx
    }

    fn parts(&mut self) -> [&mut dyn Effect; 6] {
        [&mut self.hits, &mut self.glue, &mut self.dirt, &mut self.tone, &mut self.clip, &mut self.room]
    }
}

impl Effect for Drums {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &DRUMS_PARAMS, i, v) {
            return;
        }
        let v = self.p[i];
        match i {
            0 | 1 => self.hits.set(i, v),
            2 => GLUES.iter().for_each(|&(knob, none, most)| self.glue.set(knob, none + (most - none) * v)),
            3 => DIRTS.iter().for_each(|&(knob, none, most)| self.dirt.set(knob, none + (most - none) * v)),
            4 => self.tone.set(0, TIPS * v),
            5 => self.clip.set(0, PUSH * v),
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
        run(&mut self.hits);
        run(&mut self.glue);
        run(&mut self.dirt);
        run(&mut self.tone);
        run(&mut self.clip);
        pedal(&mut run, &mut self.rests, &mut self.room, self.p[6]);
        let out = self.out.to(db_to_gain(self.p[7]), n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            (*l, *r) = (*l * out.at(i), *r * out.at(i));
        }
    }

    fn reset(&mut self) {
        self.parts().into_iter().for_each(|p| p.reset());
        self.rests = true;
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        let room = if self.p[6] > 0.0 { self.room.tail() } else { 0 };
        self.late + self.hits.tail().max(self.glue.tail()) + room
    }

    fn reduction(&self) -> f32 {
        self.glue.reduction()
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A beat: a thud and a tick on every half second, dying away, with nothing over what oversampling lets by.
    fn beat() -> Vec<f32> {
        let (low, high) = (sine(70.0, 0.6, 96_000), sine(5200.0, 0.25, 96_000));
        (0..96_000)
            .map(|i| {
                let t = (i % 24_000) as f32;
                (-t / 2500.0).exp() * low[i] + (-t / 400.0).exp() * high[i]
            })
            .collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_drum_bus_is_its_parts_in_a_row() {
        let x = beat();
        let knobs = [(0, 0.5), (1, -0.3), (2, 0.6), (3, 0.5), (4, 0.4), (5, 0.5), (6, 0.6), (7, -2.0)];
        let mut fx = made(EffectKind::Drums, &knobs);
        let (l, r) = through(fx.as_mut(), &x);
        let (mut wl, mut wr) = (x.clone(), x.clone());
        let parts: [(EffectKind, &[(usize, f32)]); 6] = [
            (EffectKind::Transient, &[(0, 0.5), (1, -0.3)]),
            (EffectKind::Compressor, &[(0, -18.0), (1, 2.8), (2, 30.0), (3, 120.0), (4, 3.6)]),
            (EffectKind::Heat, &[(2, 3.0), (3, 7.0), (4, 4.0), (8, 1.0)]),
            (EffectKind::Tilt, &[(0, 2.0), (1, 900.0)]),
            (EffectKind::Clipper, &[(0, 6.0)]),
            (EffectKind::Reverb, &[(0, 0.3), (3, 0.21), (4, 5.0), (5, 250.0), (8, 0.5)]),
        ];
        for (kind, knobs) in parts {
            run(made(kind, knobs).as_mut(), &mut wl, &mut wr, None);
        }
        let gain = 10f32.powf(-2.0 / 20.0);
        let sides = l.iter().zip(&wl).chain(r.iter().zip(&wr));
        let off = sides.fold(0.0f32, |m, (a, b)| m.max((a - b * gain).abs()));
        assert!(off < 1e-5 && peak(&l) > 0.05 && l != r && fx.latency() > 0 && fx.reduction() <= 0.0, "{off}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_everything_at_nothing_a_note_passes_as_it_is_and_punch_makes_hits_harder() {
        let nothing = [(0, 0.0), (1, 0.0), (2, 0.0), (3, 0.0), (4, 0.0), (5, 0.0), (6, 0.0)];
        let out = through(made(EffectKind::Drums, &nothing).as_mut(), &sine(1000.0, 0.3, 24_000)).0;
        assert!((level_at(&out[12_000..], 1000.0) - 0.3).abs() < 0.004, "{}", level_at(&out[12_000..], 1000.0));
        let x = beat();
        let hit = |punch: f32| {
            let knobs = [&nothing[1..], &[(0, punch)]].concat();
            let out = through(made(EffectKind::Drums, &knobs).as_mut(), &x).0;
            peak(&out[48_000..60_000])
        };
        assert!(hit(1.0) > 1.2 * hit(0.0) && hit(-1.0) < 0.9 * hit(0.0), "{} {} {}", hit(-1.0), hit(0.0), hit(1.0));
    }
}
