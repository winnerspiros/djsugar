//! Recording over what is there: with REPLACE on, the open channel's notes from before a take give way as the
//! playhead comes to them, and what is played in during it stays.

use super::super::Create;
use crate::create::{Note, STEP};

/// Notes are cleared this far ahead of the playhead, so that none sounds once more as it goes.
const AHEAD: f32 = STEP as f32;

/// A take that replaces: the pattern and channel it is on, the notes from before it that still stand, and how
/// far round the pattern, in ticks, they have been cleared.
#[derive(Debug, Default)]
pub struct Wipe {
    on: Option<(usize, usize)>,
    old: Vec<Note>,
    to: f32,
}

impl Create {
    /// Clears the notes the playhead has come to since the last frame, while a replacing take runs on a pattern.
    /// Stopping, or opening another channel, ends the take: the next one replaces what this one put in.
    pub(super) fn roll_replace(&mut self) {
        let taking = self.recording && self.midi.recording.replace && !self.song;
        let Some(head) = taking.then(|| self.roll_head()).flatten() else {
            self.roll.wipe.on = None;
            return;
        };
        let len = self.project.patterns.get(self.pattern).map_or(0, |p| p.ticks()).max(1) as f32;
        let on = Some((self.pattern, self.channel));
        // What goes round: the pattern, or the part of it that is looped.
        let (a, b) = self.roll_looped().map_or((0.0, len), |(a, b)| ((a * STEP) as f32, (b * STEP) as f32));
        let to = a + (head * STEP as f32 + AHEAD - a).rem_euclid((b - a).max(1.0));
        if self.roll.wipe.on != on {
            // From a little behind where it starts, for a note right on the first beat.
            self.roll.wipe = Wipe { on, old: self.roll_notes().to_vec(), to: (to - 2.0 * AHEAD).max(a) };
        }
        let from = std::mem::replace(&mut self.roll.wipe.to, to);
        // Round the end, the part passed is the end of what goes round and its start.
        let passed = |n: &Note| {
            let at = n.at as f32;
            if from <= to { at >= from && at < to } else { (at >= from && at < b) || (at >= a && at < to) }
        };
        if !self.roll.wipe.old.iter().any(passed) {
            return;
        }
        let mut gone: Vec<Note> = self.roll.wipe.old.iter().filter(|n| passed(n)).copied().collect();
        self.roll.wipe.old.retain(|n| !passed(n));
        // One moved or changed by hand since is no longer the old note, and stays.
        let mut goes = |n: &Note| gone.iter().position(|g| g == n).map(|k| gone.swap_remove(k)).is_some();
        let drop: Vec<bool> = self.roll_notes().iter().map(&mut goes).collect();
        if !drop.contains(&true) {
            return;
        }
        self.roll_records();
        self.drop_hold();
        self.edit();
        if let Some(notes) = self.notes() {
            let mut at = drop.iter();
            notes.retain(|_| !at.next().is_some_and(|d| *d));
        }
        self.roll.sel.clear();
    }
}
