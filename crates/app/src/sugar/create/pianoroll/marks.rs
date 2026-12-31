//! Named places along a pattern: flags at the top of the piano roll, to find the parts of a long pattern by.
//! (The roll's own marker is where notes are put in and playing starts; these are places it can go to.)

use super::super::{Create, Named};
use crate::create::{Marker, STEP};
use crate::state::State;

/// What new markers are called, each the first not yet there.
const PARTS: [&str; 8] = ["Intro", "Verse", "Build", "Chorus", "Drop", "Break", "Bridge", "Outro"];

impl Create {
    fn roll_marks(&self) -> &[Marker] {
        self.project.patterns.get(self.pattern).map_or(&[], |p| p.marks.as_slice())
    }

    /// A named place at the marker's step, called after the first part of a song not yet there; one that
    /// stands there already is taken away.
    pub(super) fn roll_mark(&mut self) {
        let at = self.roll.marker / STEP;
        let free = PARTS.iter().find(|n| self.roll_marks().iter().all(|m| m.name != **n));
        let name = free.map_or_else(|| format!("Part {}", self.roll_marks().len() + 1), |n| (*n).to_owned());
        self.roll_edit();
        let Some(pat) = self.project.patterns.get_mut(self.pattern) else { return };
        match pat.marks.iter().position(|m| m.at == at) {
            Some(i) => drop(pat.marks.remove(i)),
            None => pat.marks.insert(pat.marks.partition_point(|m| m.at < at), Marker { at, name }),
        }
    }

    /// The marker to the next named place after it, or to the last before it, brought into view; with none
    /// that way it stays.
    pub(super) fn roll_to_mark(&mut self, forward: bool) {
        let (at, marks) = (self.roll.marker, self.roll_marks().iter().map(|m| m.at.saturating_mul(STEP)));
        let to = if forward { marks.clone().find(|m| *m > at) } else { marks.rev().find(|m| *m < at) };
        let Some(to) = to else { return };
        self.roll.marker = to;
        let (g, step) = (self.roll.grid, to as f32 / STEP as f32);
        let wide = g.r.w / g.px.max(0.01);
        if step < g.x0 || step > g.x0 + wide {
            self.roll.scroll_to(step - wide * 0.25, g.y0);
        }
    }

    /// Named place `i` is tapped: the marker goes to it; tapped with the marker on it already, its name is
    /// typed.
    pub(super) fn roll_mark_tap(&mut self, s: &mut State, i: usize) {
        let Some(at) = self.roll_marks().get(i).map(|m| m.at.saturating_mul(STEP)) else { return };
        if self.roll.marker == at {
            self.rename(s, Named::RollMark(i));
        } else {
            self.roll.marker = at;
        }
    }
}
