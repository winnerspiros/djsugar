//! Notes sent from the open channel to another one of the same pattern: moved, or copied with the first left
//! where they are. For a tune picked out of its chords, a bass line given a sound of its own, a drum taken
//! off a kit.

use super::super::Create;
use crate::create::Note;

impl Create {
    /// The chosen notes, or all, go to channel `to`. They leave this one unless a copy is kept, and then they
    /// stay chosen.
    pub(super) fn roll_send(&mut self, to: usize) {
        let from = self.channel;
        if to == from || to >= self.project.channels.len() || self.roll_notes().is_empty() {
            return;
        }
        let sel = std::mem::take(&mut self.roll.sel);
        let mine = |i: usize| sel.is_empty() || sel.binary_search(&i).is_ok();
        let all = self.roll_notes().iter().enumerate();
        let sent: Vec<Note> = all.filter(|(i, _)| mine(*i)).map(|(_, n)| *n).collect();
        let copy = self.roll.copying;
        self.roll_edit();
        let Some(pat) = self.project.patterns.get_mut(self.pattern) else { return };
        let Some(there) = pat.notes.get_mut(to) else { return };
        there.extend(&sent);
        if !copy {
            let mut i = 0;
            pat.notes[from].retain(|_| {
                i += 1;
                !mine(i - 1)
            });
        }
        let (n, name) = (sent.len(), &self.project.channels[to].name);
        let (notes, done) = (if n == 1 { "note" } else { "notes" }, if copy { "copied" } else { "moved" });
        self.roll.told = Some(format!("{n} {notes} {done} to {name}"));
        if copy {
            self.roll.sel = sel;
        }
    }
}
