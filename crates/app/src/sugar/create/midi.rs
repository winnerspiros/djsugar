//! Create's MIDI: what keyboards play into the pattern or the song, and MIDI files in and out.

use std::sync::atomic::Ordering;

use super::{Create, PIANO, say};
use crate::create::live::{Heard, Live};
use crate::create::render::What;
use crate::create::{Clip, Kind, Note, keys, midi};
use crate::state::State;

/// How a take goes into the pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recording {
    /// Notes start on the snap's lines instead of just where they were played.
    pub on_grid: bool,
    /// Notes there already make way for the ones played over them.
    pub replace: bool,
}

impl Default for Recording {
    fn default() -> Self {
        Recording { on_grid: true, replace: false }
    }
}

/// Create's MIDI state.
#[derive(Debug, Default)]
pub struct Desk {
    pub recording: Recording,
    /// The notes this take has put down, by pattern and channel, so replacing leaves them alone.
    fresh: Vec<(usize, usize, Note)>,
}

impl Create {
    /// Whether keyboards sent something not taken yet.
    pub(super) fn midi_waiting(&self) -> bool {
        self.live.as_ref().is_some_and(Live::waiting)
    }

    /// Puts what is played on keyboards into the open pattern while recording: held as long as the keys were, where
    /// the loop was, or stepped in one after another when stopped. Over the song it goes where the song is.
    pub(super) fn take_keys(&mut self) {
        let Some(heard) = self.live.as_mut().map(Live::heard) else { return };
        let playing = self.live.as_ref().is_some_and(Live::playing);
        if !playing && !self.midi.fresh.is_empty() && heard.is_empty() {
            self.midi.fresh.clear();
        }
        let now = std::time::Instant::now();
        for &h in &heard {
            match h {
                Heard::Down { key, vel, channel, playing } => {
                    self.capture.hear(now, key, vel);
                    if self.recording && !playing {
                        self.edit();
                        self.project.record(self.pattern, channel, key, vel, self.rec_at);
                        self.rec_at += self.snap_ticks().max(1);
                    }
                }
                Heard::Note(channel, n) if self.recording => self.keep_take(channel, n),
                Heard::Note(..) => {}
            }
        }
    }

    /// Puts one note of a take down.
    fn keep_take(&mut self, channel: usize, n: Note) {
        if self.midi.fresh.is_empty() {
            self.edit();
        }
        self.dirty = true;
        let grid = if self.midi.recording.on_grid { self.snap_ticks().max(1) } else { 1 };
        let ticks = self.project.patterns[self.pattern].ticks().max(1);
        let n = match self.what() {
            What::Song => {
                let n = keys::on_grid(n, grid, u32::MAX);
                Note { at: self.in_song(n.at), ..n }
            }
            _ => keys::on_grid(n, grid, ticks),
        };
        let pattern = self.pattern;
        let fresh = &self.midi.fresh;
        let Some(notes) = self.project.patterns[pattern].notes.get_mut(channel) else { return };
        if self.midi.recording.replace {
            let ours = |x: &Note| fresh.iter().any(|f| (f.0, f.1) == (pattern, channel) && f.2 == *x);
            notes.retain(|x| x.at + x.len <= n.at || x.at >= n.at + n.len || ours(x));
        }
        notes.push(n);
        self.midi.fresh.push((pattern, channel, n));
    }

    /// Where in the open pattern the song's tick `at` is: in its clip there, or in one put down on that bar.
    fn in_song(&mut self, at: u32) -> u32 {
        use crate::create::STEP;
        let step = at / STEP;
        let ours = |c: &&Clip| c.kind == Kind::Pattern(self.pattern) && (c.at..c.at + c.len).contains(&step);
        let (from, offset) = match self.project.clips.iter().find(ours) {
            Some(c) => (c.at, c.offset),
            None => {
                let bar = self.project.bar_start(step);
                let track = self.project.clips.iter().map(|c| c.track + 1).max().unwrap_or(0);
                let busy = |t: usize| {
                    let on = |c: &&Clip| c.track == t && c.at <= step && step < c.at + c.len;
                    self.project.clips.iter().any(|c| on(&c))
                };
                let track = (0..track).find(|&t| !busy(t)).unwrap_or(track);
                let len = self.project.patterns[self.pattern].ticks() / STEP;
                self.project.clips.push(Clip::new(track, bar, len.max(1), Kind::Pattern(self.pattern)));
                (bar, 0)
            }
        };
        let ticks = self.project.patterns[self.pattern].ticks().max(1);
        (at - from * STEP + offset * STEP) % ticks
    }

    /// Sets how keyboards play before a build is aimed at.
    pub(super) fn aim_keys(&self) {
        if let Some(live) = &self.live {
            live.rules().to_rack.store(true, Ordering::Relaxed);
            live.aim(self.channel);
        }
    }

    /// Writes the song, or the pattern alone, as a MIDI file beside the exports.
    pub(super) fn midi_out(&mut self, s: &mut State, what: What) {
        let dir = crate::prepare::mix::export::default_dir();
        let name = match what {
            What::Pattern(i) => format!("{} - {}", self.project.name, self.project.patterns[i].name),
            _ => self.project.name.clone(),
        };
        let path = crate::create::render::free(&dir, &name, "mid");
        let put = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, midi::write(&self.project, what)));
        match put {
            Ok(()) => say(s, format!("Wrote {}", path.display())),
            Err(e) => say(s, format!("Could not write the MIDI file: {e}")),
        }
    }

    /// Adds a MIDI file to the open project, its first pattern opened in the piano roll.
    pub(super) fn midi_in(&mut self, s: &mut State, path: &std::path::Path) {
        let before = self.project.clone();
        match std::fs::read(path).ok().and_then(|b| midi::import(&mut self.project, &b)) {
            Some(pat) => {
                self.history.keep(&before);
                self.dirty = true;
                self.pattern = pat;
                // Its first channel that plays is the one opened.
                let plays = |c: &usize| !self.project.patterns[pat].notes[*c].is_empty();
                if let Some(c) = (before.channels.len()..self.project.channels.len()).find(plays) {
                    self.channel = c;
                }
                self.files = false;
                self.section = PIANO;
                self.centre_notes();
                say(s, format!("Read {} into {}", path.display(), self.project.patterns[pat].name));
            }
            None => say(s, format!("{} is not a MIDI file", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_replaces_what_it_plays_over_and_the_song_gets_a_clip_for_it() {
        let mut c = Create { recording: true, ..Create::default() };
        c.midi.recording = Recording { on_grid: true, replace: true };
        c.project.patterns[0].notes[4] = vec![Note::new(0, 24, 40, 90), Note::new(96, 24, 41, 90)];
        c.keep_take(4, Note::new(3, 50, 60, 100));
        c.keep_take(4, Note::new(1, 50, 64, 100));
        let got: Vec<_> = c.project.patterns[0].notes[4].iter().map(|n| (n.at, n.pitch)).collect();
        assert_eq!(got, [(96, 41), (0, 60), (0, 64)], "the note under it went, the take's own chord stays");
        // Over the song past its only clip: a clip of the pattern is put on that bar.
        c.song = true;
        c.midi.recording = Recording { on_grid: false, replace: false };
        c.keep_take(4, Note::new(384 + 100, 10, 62, 100));
        assert_eq!((c.project.clips.len(), c.project.clips[1].at, c.project.clips[1].track), (2, 16, 0));
        assert_eq!(c.project.patterns[0].notes[4].last().unwrap().at, 100);
        c.keep_take(4, Note::new(384 + 200, 10, 62, 100));
        assert_eq!(c.project.clips.len(), 2, "the next goes in the same clip");
        c.history.undo(&mut c.project);
        assert_eq!(c.project.patterns[0].notes[4].len(), 2, "one step back takes the whole take away");
    }
}
