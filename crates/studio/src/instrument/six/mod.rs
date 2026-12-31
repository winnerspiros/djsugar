//! The six-operator synth: six waves, each with an envelope of its own, that push one another's phase through a free
//! matrix (FM), or sound side by side. The classic layouts are a tap each, and banks of the keyboards that made the
//! sound famous are read as they are. A filter, a moving wave, detuned copies and a chorus come after.

pub mod bank;
pub mod patch;
mod voice;

pub use patch::{GROUPS, KNOBS, LAYOUTS, PARAMS, at};

use self::patch::Patch;
use self::voice::Voice;
use super::deep::filter::Pair;
use super::poly::{Common, Model, Note, Poly, Tick};
use crate::param::Desc;

pub type Six = Poly<Patch>;

pub fn new(rate: f32) -> Six {
    Poly::new(rate, Patch::new(&PARAMS.map(|d| d.default), rate))
}

impl Model for Patch {
    type Voice = Voice;
    const PARAMS: &'static [Desc] = &PARAMS;
    const COMMON: Common = Common { mode: at::MODE, glide: at::GLIDE, chorus: at::CHORUS, volume: at::VOLUME };

    fn read(&mut self, knobs: &[f32], rate: f32) {
        *self = Patch::new(knobs, rate);
    }

    fn voice() -> Voice {
        Voice::new()
    }

    fn start(&self, v: &mut Voice) {
        v.start();
    }

    fn gate(&self, v: &mut Voice) {
        v.gate();
    }

    fn release(&self, v: &mut Voice) {
        v.release();
    }

    fn hurry(&self, v: &mut Voice, by: f32) {
        v.hurry(by);
    }

    fn run(&self, v: &mut Voice, note: &Note, t: Tick, out: &mut Pair) -> Option<f32> {
        v.run(self, note, t, out)
    }
}

#[cfg(test)]
mod tests;
