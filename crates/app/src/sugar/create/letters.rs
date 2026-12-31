//! The computer's letters and numbers as a piano: two rows from Z and from Q, played on the open channel as a MIDI
//! keyboard would be, so it is heard at once, recorded while recording, and follows every rule set for keyboards.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use djsugar_controllers::NoteSink;

use super::pianoroll::{HIGH_KEYS, LOW_KEYS};
use super::{Create, State, say};
use crate::chord::Chord;
use crate::state::{Key, Mods};

/// What the letters are told apart from other keyboards by.
const PORT: &str = "Letters";
/// How hard a letter plays, and with Shift.
const SOFT: u8 = 96;
const LOUD: u8 = 127;

/// The letters' own state, one field of [`Create`].
#[derive(Default)]
pub struct Letters {
    pub(super) on: bool,
    /// Octaves up from where Z is C5.
    octave: i8,
    /// The letters down, each with the key it plays.
    down: Vec<(char, u8)>,
    /// Where they are played, and the studio it is of.
    to: Option<(Arc<AtomicBool>, NoteSink)>,
}

impl std::fmt::Debug for Letters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Letters").field("on", &self.on).field("octave", &self.octave).finish_non_exhaustive()
    }
}

/// The key `c` plays, `octave` octaves up.
fn note_of(c: char, octave: i8) -> Option<u8> {
    let up = LOW_KEYS.find(c).or_else(|| HIGH_KEYS.find(c).map(|k| k + 12))?;
    u8::try_from(60 + up as i32 + 12 * i32::from(octave)).ok().filter(|k| *k < 128)
}

impl Create {
    /// Letters play from now, or are commands again.
    pub(super) fn letters_turn(&mut self) {
        self.letters.on ^= true;
        self.letters_let_go();
    }

    /// The letters `by` octaves up, told of.
    pub(super) fn letters_octave(&mut self, s: &mut State, by: i8) {
        self.letters.octave = (self.letters.octave + by).clamp(-5, 4);
        self.letters.on = true;
        self.letters_let_go();
        say(s, format!("Z plays C{}", self.letters.octave + 5));
    }

    /// A letter pressed: played when letters play and it is one of theirs.
    pub(super) fn letters_down(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if !self.letters.on || m.ctrl || m.alt || m.meta {
            return false;
        }
        let chord = Chord::of(key, m);
        let Key::Char(c) = chord.key else { return false };
        let Some(note) = note_of(c, self.letters.octave) else { return false };
        if self.letters.down.iter().any(|d| d.0 == c) || !self.start(s) {
            return true;
        }
        self.aim_keys();
        self.letters.down.push((c, note));
        self.letters_send([0x90, note, if chord.shift { LOUD } else { SOFT }]);
        true
    }

    /// A key let go, wherever it was pressed.
    pub(crate) fn letters_up(&mut self, key: Key) {
        let Key::Char(c) = Chord::of(key, Mods::default()).key else { return };
        while let Some(i) = self.letters.down.iter().position(|d| d.0 == c) {
            let (_, note) = self.letters.down.swap_remove(i);
            self.letters_send([0x80, note, 0]);
        }
    }

    /// Every letter let go: the window lost the keyboard, or they are commands again.
    pub(crate) fn letters_let_go(&mut self) {
        for (_, note) in std::mem::take(&mut self.letters.down) {
            self.letters_send([0x80, note, 0]);
        }
    }

    fn letters_send(&mut self, m: [u8; 3]) {
        let Some(live) = &self.live else { return };
        let studio = live.waker();
        if self.letters.to.as_ref().is_none_or(|t| !Arc::ptr_eq(&t.0, &studio)) {
            self.letters.to = Some((studio, live.sink(Arc::default())));
        }
        if let Some((_, play)) = &self.letters.to {
            play(PORT, m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::files::tests::state;
    use super::super::keys::tests::at_command;
    use super::super::{PIANO, RACK};
    use super::*;
    use crate::create::live::{Heard, Live};

    const PLAIN: Mods = Mods { shift: false, ctrl: false, alt: false, meta: false };

    /// The channel, key and velocity of each key heard to go down.
    fn downs(s: &mut State) -> Vec<(usize, u8, u8)> {
        let heard = s.create.live.as_mut().unwrap().heard();
        let down = |h| if let Heard::Down { channel, key, vel, .. } = h { Some((channel, key, vel)) } else { None };
        heard.into_iter().filter_map(down).collect()
    }

    #[test]
    fn letters_play_the_open_channel_and_are_recorded_until_turned_off() {
        let (mut s, _dir) = state("letters");
        let (live, mut voice) = Live::start(&s.create.project, s.create.what(), 48_000.0);
        (s.create.live, s.create.section, s.create.channel) = (Some(live), RACK, 4);
        s.create_key(Key::Char('z'), PLAIN);
        assert!(downs(&mut s).is_empty(), "a letter is a command until they are turned on");
        at_command(&mut s, "Letters play the channel");
        assert!(s.create.letters.on);
        s.create_key(Key::Char('z'), PLAIN);
        s.create_key(Key::Char('z'), PLAIN);
        s.create_key(Key::Char('W'), Mods { shift: true, ..PLAIN });
        assert_eq!(downs(&mut s), [(4, 60, SOFT), (4, 74, LOUD)], "each once however long it is held");
        let (mut l, mut r) = ([0.0; 4800], [0.0; 4800]);
        voice.render(&mut l, &mut r);
        assert!(l.iter().any(|v| v.abs() > 0.01), "and is heard");
        s.key_up(Key::Char('z'));
        assert_eq!(s.create.letters.down, [('w', 74)]);
        s.keys_released();
        assert!(s.create.letters.down.is_empty());

        at_command(&mut s, "Letters an octave down");
        s.create.recording = true;
        s.create_key(Key::Char('c'), PLAIN);
        s.with_create(|c, _| c.take_keys());
        assert!(s.create.project.patterns[0].notes[4].iter().any(|n| n.pitch == 52), "written while recording");

        s.create.section = PIANO;
        at_command(&mut s, "Letters play the channel");
        assert!(!s.create.letters.on && s.create.letters.down.is_empty());
        s.create_key(Key::Char('z'), PLAIN);
        assert!(downs(&mut s).is_empty());
    }

    #[test]
    fn no_letter_plays_a_key_there_is_not() {
        for octave in -5..=4 {
            for c in LOW_KEYS.chars().chain(HIGH_KEYS.chars()) {
                assert!(note_of(c, octave).is_none_or(|k| k < 128), "{c} {octave}");
            }
        }
        assert_eq!(
            (note_of('z', -5), note_of('z', 4), note_of('p', 4), note_of('a', 0)),
            (Some(0), Some(108), None, None)
        );
    }
}
