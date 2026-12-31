//! A part of the pattern looped while it is worked on: the beats the chosen notes take, or the bar the cursor
//! is in. Playing goes round it until it is let go.

use super::super::Create;
use crate::create::STEP;

impl Create {
    /// Loops the beats the chosen notes take (the cursor's bar with none chosen), or lets the loop go. What
    /// plays goes on, round that part or round all of it.
    pub(super) fn roll_loop(&mut self) {
        if self.roll.part.take().is_some() {
            return;
        }
        let (beat, bar) = ((16 / u32::from(self.project.sig.1.max(1))).max(1), self.project.bar_steps().max(1));
        let notes = self.roll_notes();
        let sel = || self.roll.sel.iter().filter_map(|&i| notes.get(i));
        let (from, to) = match sel().map(|n| n.at).min().zip(sel().map(|n| n.at + n.len).max()) {
            Some((a, b)) => (a / STEP / beat * beat, b.div_ceil(STEP).div_ceil(beat) * beat),
            None => (self.roll.marker / STEP / bar * bar, (self.roll.marker / STEP / bar + 1) * bar),
        };
        let len = self.project.patterns.get(self.pattern).map_or(0, |p| p.ticks());
        let to = (to * STEP).min(len);
        self.roll.part = (from * STEP < to).then_some((from * STEP, to));
    }
}
