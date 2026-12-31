//! What the effects made of other effects share: how their parts are started, played, left out and levelled.

use super::kit::Ramp;
use super::{Block, Effect};
use crate::param::Desc;

/// Sets every knob of each part to its start, so it begins as it does on its own.
pub fn start<const N: usize>(parts: [&mut dyn Effect; N], knobs: [&[Desc]; N]) {
    for (part, descs) in parts.into_iter().zip(knobs) {
        for (i, d) in descs.iter().enumerate() {
            part.set(i, d.default);
        }
    }
}

/// Plays a block through one part.
pub fn play(b: &mut Block<'_>, part: &mut dyn Effect) {
    part.process(Block { left: &mut *b.left, right: &mut *b.right, key: None, transport: b.transport });
}

/// Plays a block through a part that is in use. One at nothing plays one more block, for its level to get there,
/// and is then cleared: it is out of the chain, and brings no old echo back when it returns.
pub fn pedal(b: &mut Block<'_>, rests: &mut bool, part: &mut dyn Effect, amount: f32) {
    if amount > 0.0 {
        *rests = false;
        play(b, part);
    } else if !*rests {
        play(b, part);
        part.reset();
        *rests = true;
    }
}

/// Turns a block up or down along `gain`.
pub fn level(b: &mut Block<'_>, gain: Ramp) {
    for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
        (*l, *r) = (*l * gain.at(i), *r * gain.at(i));
    }
}
