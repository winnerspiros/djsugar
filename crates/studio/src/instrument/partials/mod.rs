//! The additive synth: a note is up to 256 sines, and every knob shapes them one by one. A filter of any slope with no
//! ringing of its own, partials stretched into bells or scattered into a choir, a comb that turns through them; and a
//! sample taken apart into its partials, played back at any speed on any key, the size of what made it kept.

pub mod image;
pub mod patch;
mod voice;

use std::sync::Arc;

pub use image::Image;
pub use patch::{GROUPS, KNOBS, PARAMS, SHAPES, at};

use self::patch::Patch;
use self::voice::Voice;
use super::deep::filter::Pair;
use super::poly::{Common, Model, Note, Poly, Tick};
use crate::param::Desc;

pub type Partials = Poly<Additive>;

/// The knobs worked out, and the sample its last shape is made of.
#[derive(Debug)]
pub struct Additive {
    patch: Patch,
    image: Option<Arc<Image>>,
}

/// With `image` as the sample taken apart, if it plays one.
pub fn new(rate: f32, image: Option<Arc<Image>>) -> Partials {
    Poly::new(rate, Additive { patch: Patch::new(&PARAMS.map(|d| d.default), rate), image })
}

impl Model for Additive {
    type Voice = Voice;
    const PARAMS: &'static [Desc] = &PARAMS;
    const COMMON: Common = Common { mode: at::MODE, glide: at::GLIDE, chorus: at::CHORUS, volume: at::VOLUME };

    fn read(&mut self, knobs: &[f32], rate: f32) {
        self.patch.read(knobs, rate);
    }

    fn voice() -> Voice {
        Voice::new()
    }

    fn start(&self, v: &mut Voice) {
        v.start(&self.patch, self.image.as_deref());
    }

    fn gate(&self, v: &mut Voice) {
        v.gate(&self.patch, self.image.as_deref());
    }

    fn release(&self, v: &mut Voice) {
        v.release();
    }

    fn hurry(&self, v: &mut Voice, by: f32) {
        v.hurry(by);
    }

    fn run(&self, v: &mut Voice, note: &Note, t: Tick, out: &mut Pair) -> Option<f32> {
        v.run(&self.patch, self.image.as_deref(), note, t, out)
    }
}

#[cfg(test)]
mod tests;
