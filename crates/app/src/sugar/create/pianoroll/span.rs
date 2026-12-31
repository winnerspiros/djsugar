//! A part of the pattern looped while it is worked on: the beats the chosen notes take, or the bar the marker
//! is in. Playing goes round it until it is let go.

use super::super::Create;
use crate::create::STEP;

impl Create {
    /// Loops the beats the chosen notes take (the marker's bar with none chosen), or lets the loop go. What
    /// plays starts again when that changes what goes round.
    pub(super) fn roll_loop(&mut self) {
        let was = self.roll_looped();
        if self.roll.part.take().is_none() {
            let (beat, bar) = ((16 / u32::from(self.project.sig.1.max(1))).max(1), self.project.bar_steps().max(1));
            let notes = self.roll_notes();
            let sel = || self.roll.sel.iter().filter_map(|&i| notes.get(i));
            let (from, to) = match sel().map(|n| n.at).min().zip(sel().map(|n| n.at + n.len).max()) {
                Some((a, b)) => (a / STEP / beat * beat, b.div_ceil(STEP).div_ceil(beat) * beat),
                None => (self.roll.marker / STEP / bar * bar, (self.roll.marker / STEP / bar + 1) * bar),
            };
            let len = self.project.patterns.get(self.pattern).map_or(0, |p| p.ticks());
            let part = (from * STEP, (to * STEP).min(len));
            self.roll.part = (part.0 < part.1).then_some(part);
        }
        // Only a loop taken or let go is worth starting again for.
        self.roll.replay = self.roll_looped() != was;
    }

    /// The ticks that go round when the open pattern plays: none once the loop is let go or the pattern has
    /// shrunk under it.
    pub(in super::super) fn roll_looped(&self) -> Option<(u32, u32)> {
        let (a, b) = self.roll.part?;
        let len = self.project.patterns.get(self.pattern)?.ticks();
        Some((a, b.min(len))).filter(|(a, b)| a < b)
    }

    /// Each frame: a part the pattern has shrunk away from is let go, so that the next press takes a new one and
    /// the old one does not come back when the pattern grows again.
    pub(super) fn roll_loop_stays(&mut self) {
        if self.roll.part.is_some() && self.roll_looped().is_none() {
            self.roll.part = None;
        }
    }
}
