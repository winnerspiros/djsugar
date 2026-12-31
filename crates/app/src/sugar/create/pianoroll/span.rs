//! A part of the pattern looped while it is worked on: the beats the chosen notes take, or the bar the cursor
//! is in. Playing goes round it until it is let go.

use super::super::Create;
use crate::create::STEP;

impl Create {
    /// Loops the beats the chosen notes take (the cursor's bar with none chosen), or lets the loop go. What
    /// plays starts again when that changes what goes round.
    pub(super) fn roll_loop(&mut self) {
        let was = self.roll_looped();
        if self.roll.span.take().is_none_or(|s| s.0 != self.pattern) {
            let (beat, bar) = ((16 / u32::from(self.project.sig.1.max(1))).max(1), self.project.bar_steps().max(1));
            let notes = self.roll_notes();
            let sel = || self.roll.sel.iter().filter_map(|&i| notes.get(i));
            let (from, to) = match sel().map(|n| n.at).min().zip(sel().map(|n| n.at + n.len).max()) {
                Some((a, b)) => (a / STEP / beat * beat, b.div_ceil(STEP).div_ceil(beat) * beat),
                None => (self.roll.marker / STEP / bar * bar, (self.roll.marker / STEP / bar + 1) * bar),
            };
            let len = self.project.patterns.get(self.pattern).map_or(0, |p| p.ticks() / STEP);
            self.roll.span = (from < to.min(len)).then_some((self.pattern, from, to.min(len)));
        }
        // Only a loop taken or let go is worth starting again for.
        self.roll.replay = self.roll_looped() != was;
    }

    /// The steps looped when the open pattern plays: none once the loop is let go, another pattern is open or
    /// the pattern has shrunk under it.
    pub(in super::super) fn roll_looped(&self) -> Option<(u32, u32)> {
        let (pattern, from, to) = self.roll.span?;
        let len = self.project.patterns.get(self.pattern)?.ticks() / STEP;
        (pattern == self.pattern && from < to && to <= len).then_some((from, to))
    }
}
