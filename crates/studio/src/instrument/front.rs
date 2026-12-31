//! A few knobs in front of the deep synth's many: each turns one or more of those behind it, the rest standing where
//! the front puts them. The trio and the bass are such fronts, so they sound and cost as the deep synth does.

use super::deep::{Deep, at};
use super::knobs::{Knob, descs};
use super::{Instrument, Transport};
use crate::param::Desc;

/// A knob behind, and what it is turned to for a value of the one in front.
pub type Behind = (usize, fn(f32) -> f32);

/// A knob in front.
#[derive(Clone, Copy, Debug)]
pub struct Link {
    pub knob: Knob,
    pub to: &'static [Behind],
}

pub const fn link(knob: Knob, to: &'static [Behind]) -> Link {
    Link { knob, to }
}

/// As it is.
pub const fn same(v: f32) -> f32 {
    v
}

/// The knobs alone.
pub const fn knobs<const N: usize>(links: &[Link; N]) -> [Knob; N] {
    let mut out = [links[0].knob; N];
    let mut i = 0;
    while i < N {
        out[i] = links[i].knob;
        i += 1;
    }
    out
}

pub const fn params<const N: usize>(links: &[Link; N]) -> [Desc; N] {
    descs(&knobs(links))
}

/// Oscillator `o`'s knob `k` behind.
pub const fn osc(o: usize, k: usize) -> usize {
    at::OSC + o * at::PER_OSC + k
}

/// Filter `f`'s.
pub const fn filter(f: usize, k: usize) -> usize {
    at::FILTER + f * at::PER_FILTER + k
}

/// Envelope `e`'s.
pub const fn env(e: usize, k: usize) -> usize {
    at::ENV + e * at::PER_ENV + k
}

/// Matrix row `r`'s.
pub const fn row(r: usize, k: usize) -> usize {
    at::ROW + r * at::PER_ROW + k
}

#[derive(Debug)]
pub struct Front {
    deep: Deep,
    links: &'static [Link],
}

impl Front {
    /// `set` is where the knobs behind stand that no knob in front turns.
    pub fn new(rate: f32, links: &'static [Link], set: &[(usize, f32)]) -> Self {
        let mut deep = Deep::basic(rate);
        for &(i, v) in set {
            deep.set(i, v);
        }
        let mut s = Self { deep, links };
        for (i, l) in links.iter().enumerate() {
            s.set(i, l.knob.desc.default);
        }
        s
    }
}

impl Instrument for Front {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.deep.note_on(key, velocity);
    }

    fn note_off(&mut self, key: u8) {
        self.deep.note_off(key);
    }

    fn hurry(&mut self, key: u8, by: f32) {
        self.deep.hurry(key, by);
    }

    fn all_off(&mut self) {
        self.deep.all_off();
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        self.deep.expression(key, bend, pressure, slide);
    }

    fn pan(&mut self, key: u8, pan: f32) {
        self.deep.pan(key, pan);
    }

    fn transport(&mut self, t: Transport) {
        self.deep.transport(t);
    }

    fn idle(&self) -> bool {
        self.deep.idle()
    }

    fn voices(&self) -> usize {
        self.deep.voices()
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(l) = self.links.get(index) else { return };
        let v = value.clamp(l.knob.desc.min, l.knob.desc.max);
        for (i, f) in l.to {
            self.deep.set(*i, f(v));
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.deep.render(left, right);
    }
}
