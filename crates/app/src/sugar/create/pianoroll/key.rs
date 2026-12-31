//! The song's key found from its notes: the major or minor scale that holds the most of what sounds, or a mode of it
//! that clearly holds more. Of two that share their notes (C major and A minor) it is the one whose first note,
//! fifth and third sound longest, and which the song starts and ends on.

use std::cmp::Reverse;

use super::super::Create;
use crate::create::{NAMES, Note, PPQ, SCALES};

/// Major and minor as they stand in [`SCALES`], each with the semitones to its third.
const MODES: [(usize, usize); 2] = [(1, 4), (2, 3)];
/// What the notes at home weigh beside the notes in the scale, and a start or an end on the first note.
const HOME: f32 = 0.5;
const ENDS: f32 = 0.08;
/// Another scale from the same first note has to hold this much more of the notes to be the one, so a passing note
/// does not make it so.
const MODE: f32 = 0.04;

/// The key of `notes`: its first note (0 is C) and its scale of [`SCALES`]. None for fewer than three
/// different notes, which could be of many keys.
pub fn find(notes: impl Iterator<Item = Note>) -> Option<(u8, usize)> {
    let mut time = [0.0f32; 12];
    let (mut first, mut last): (Option<Note>, Option<Note>) = (None, None);
    for n in notes.filter(|n| !n.mute) {
        // A long note counts as a bar at most (a drone is not the whole song), a loud one more than a soft.
        time[usize::from(n.pitch % 12)] += n.len.min(PPQ * 4) as f32 * (0.5 + f32::from(n.vel) / 254.0);
        // The lowest of the notes that start first, and of those that end last.
        if first.is_none_or(|f| (n.at, n.pitch) < (f.at, f.pitch)) {
            first = Some(n);
        }
        if last.is_none_or(|l| (n.at + n.len, Reverse(n.pitch)) > (l.at + l.len, Reverse(l.pitch))) {
            last = Some(n);
        }
    }
    let total: f32 = time.iter().sum();
    if time.iter().filter(|t| **t > 0.0).count() < 3 {
        return None;
    }
    let at = |root: usize, up: usize| time[(root + up) % 12] / total;
    let ends = |root: usize| [first, last].iter().flatten().filter(|n| usize::from(n.pitch % 12) == root).count();
    let score = |root: usize, (scale, third): (usize, usize)| {
        let inside: f32 = SCALES[scale].1.iter().map(|&s| at(root, s.into())).sum();
        inside + HOME * (at(root, 0) + 0.5 * at(root, 7) + 0.3 * at(root, third)) + ENDS * ends(root) as f32
    };
    let keys = (0..12).flat_map(|root| MODES.map(|m| (root, m)));
    // Of keys that score alike the first stands: major before minor, C before the rest.
    let best = keys.fold(None, |best: Option<(f32, usize, (usize, usize))>, (root, m)| {
        let s = score(root, m);
        if best.is_none_or(|b| s > b.0 + 1e-6) { Some((s, root, m)) } else { best }
    });
    best.map(|(_, root, (scale, third))| {
        let held = |s: usize| SCALES[s].1.iter().map(|&k| at(root, k.into())).sum::<f32>();
        let kin = (0..SCALES.len()).filter(|&s| SCALES[s].1.len() == 7 && SCALES[s].1.contains(&(third as u8)));
        let scale = kin.fold((held(scale) + MODE, scale), |b, s| if held(s) > b.0 { (held(s), s) } else { b }).1;
        (root as u8, scale)
    })
}

/// Where `pitch` goes when the song's key (first note and scale of [`SCALES`]) changes `from` one `to` another:
/// with the first note by the shorter way round, and to the same step of a new scale that has as many steps
/// (major to minor lowers the third, sixth and seventh). A note between two steps stays as far over the lower.
pub fn rekeyed(pitch: u8, from: (u8, usize), to: (u8, usize)) -> u8 {
    let round = (i32::from(to.0) - i32::from(from.0)).rem_euclid(12);
    let shift = if round > 6 { round - 12 } else { round };
    let (old, new) = (SCALES[from.1.min(SCALES.len() - 1)].1, SCALES[to.1.min(SCALES.len() - 1)].1);
    let over = (i32::from(pitch) - i32::from(from.0)).rem_euclid(12);
    let step = old.iter().rposition(|&s| i32::from(s) <= over).filter(|_| old.len() == new.len());
    let new_over = step.map_or(over, |i| (i32::from(new[i]) + over - i32::from(old[i])).min(11));
    let mut key = i32::from(pitch) - over + new_over + shift;
    // Past either end of the keyboard, the nearest octave that holds it.
    while key > 127 {
        key -= 12;
    }
    while key < 0 {
        key += 12;
    }
    key as u8
}

impl Create {
    /// The key has changed from `was`: with NOTES MOVE WITH THE KEY on, every pitched channel's notes in every
    /// pattern go with it.
    pub(super) fn roll_rekey(&mut self, was: (u8, usize)) {
        let to = (self.project.root % 12, self.project.scale);
        if !self.roll.rekey || was == to {
            return;
        }
        let p = &mut self.project;
        for (c, notes) in p.patterns.iter_mut().flat_map(|pat| pat.notes.iter_mut().enumerate()) {
            if p.channels.get(c).is_some_and(|ch| ch.pitched()) {
                notes.iter_mut().for_each(|n| n.pitch = rekeyed(n.pitch, was, to));
            }
        }
    }

    /// Sets the song's key from the chosen notes, or, where those do not tell it, from the notes of every pattern,
    /// those of drums and kits left out, and says what it found.
    pub(super) fn roll_find_key(&mut self) {
        let channels = &self.project.channels;
        let keys = |c: usize| channels.get(c).is_some_and(|ch| ch.pitched());
        let pitched = self.project.patterns.iter().flat_map(|p| p.notes.iter().enumerate()).filter(|(c, _)| keys(*c));
        let here = self.project.patterns.get(self.pattern).and_then(|p| p.notes.get(self.channel));
        let chosen =
            here.filter(|_| keys(self.channel)).into_iter().flat_map(|n| self.roll.sel.iter().map(|&i| n.get(i)));
        let all = || find(pitched.flat_map(|(_, notes)| notes.iter().copied()));
        let Some((root, scale)) = find(chosen.flatten().copied()).or_else(all) else {
            self.roll.told = Some("There are too few notes to tell the key".into());
            return;
        };
        if (root, scale) != (self.project.root % 12, self.project.scale) {
            self.roll_edit();
            (self.project.root, self.project.scale) = (root, scale);
        }
        self.roll.told = Some(format!("The key is {} {}", NAMES[usize::from(root)], SCALES[scale].0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tune(keys: &[u8]) -> Vec<Note> {
        keys.iter().enumerate().map(|(i, &k)| Note::new(i as u32 * PPQ, PPQ, k, 100)).collect()
    }

    fn key(notes: &[Note]) -> Option<(u8, &'static str)> {
        find(notes.iter().copied()).map(|(root, scale)| (root, SCALES[scale].0))
    }

    #[test]
    fn a_scale_and_its_relative_are_told_apart_by_where_the_tune_rests() {
        assert_eq!(key(&tune(&[60, 62, 64, 65, 67, 69, 71, 72])), Some((0, "Major")));
        assert_eq!(key(&tune(&[69, 71, 72, 74, 76, 77, 79, 81])), Some((9, "Minor")), "the same notes from A");
        assert_eq!(key(&tune(&[62, 66, 69, 67, 71, 74, 69, 73, 76, 62])), Some((2, "Major")), "D, G and A chords");
        assert_eq!(key(&tune(&[64, 67, 71, 69, 72, 76, 71, 74, 78, 64])), Some((4, "Minor")), "Em, Am, Bm");
    }

    #[test]
    fn a_mode_is_told_by_the_note_that_makes_it_and_not_by_one_in_passing() {
        assert_eq!(key(&tune(&[62, 64, 65, 67, 69, 71, 72, 74])), Some((2, "Dorian")));
        assert_eq!(key(&tune(&[57, 59, 60, 62, 64, 65, 68, 69])), Some((9, "Harmonic minor")));
        let mut notes = tune(&[69, 71, 72, 74, 76, 77, 79, 81]);
        notes.push(Note::new(PPQ, PPQ / 4, 80, 60));
        assert_eq!(key(&notes), Some((9, "Minor")), "a short note between two is none of the scale");
    }

    #[test]
    fn notes_go_with_a_new_first_note_and_to_the_same_steps_of_a_new_scale() {
        let (major, minor) = (1, 2);
        let moved = |keys: &[u8], from, to| keys.iter().map(|&k| rekeyed(k, from, to)).collect::<Vec<_>>();
        assert_eq!(moved(&[60, 64, 67], (0, major), (2, major)), [62, 66, 69], "C to D");
        assert_eq!(moved(&[60, 64, 67], (0, major), (7, major)), [55, 59, 62], "to G the shorter way, down");
        assert_eq!(moved(&[60, 64, 67], (0, major), (6, major)), [66, 70, 73]);
        assert_eq!(moved(&[60, 62, 64, 65, 67, 69, 71], (0, major), (0, minor)), [60, 62, 63, 65, 67, 68, 70]);
        assert_eq!(moved(&[63, 68, 70], (0, minor), (0, major)), [64, 69, 71], "and back");
        assert_eq!(moved(&[61, 66], (0, major), (0, minor)), [61, 66], "between two steps a note stays over the lower");
        assert_eq!(moved(&[64], (0, major), (9, minor)), [60], "C major to A minor: the third is the third");
        assert_eq!(moved(&[60, 64], (0, major), (0, 0)), [60, 64], "a scale of other steps moves nothing");
        assert_eq!(moved(&[127, 0], (0, major), (2, major)), [117, 2]);
        assert_eq!(moved(&[1], (0, major), (10, major)), [11], "none off the keyboard");
    }

    #[test]
    fn chords_under_a_tune_weigh_in_and_too_little_tells_nothing() {
        // F, G and C chords in whole notes under a tune that never plays C: the chords name the key.
        let mut notes = tune(&[69, 67, 65, 62, 64, 62, 67, 64]);
        for (bar, chord) in [[53, 57, 60], [55, 59, 62], [48, 52, 55]].iter().enumerate() {
            notes.extend(chord.iter().map(|&k| Note::new(bar as u32 * PPQ * 4, PPQ * 4, k, 90)));
        }
        assert_eq!(key(&notes), Some((0, "Major")));
        let muted: Vec<Note> = notes.iter().map(|n| Note { mute: true, ..*n }).collect();
        assert_eq!(key(&muted), None, "muted notes are not heard");
        assert_eq!(key(&tune(&[60, 67, 60, 67])), None, "two notes are of many keys");
        assert_eq!(key(&[]), None);
    }
}
