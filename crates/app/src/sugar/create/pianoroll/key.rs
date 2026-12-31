//! The song's key found from its notes. A key is the major or minor scale that holds the most of what sounds.
//! Of the two that share their notes (C major and A minor) it is the one whose first note, fifth and third
//! sound longest, and which the song starts and ends on.

use std::cmp::Reverse;

use super::super::Create;
use crate::create::{NAMES, Note, PPQ, SCALES};

/// Major and minor as they stand in [`SCALES`], each with the semitones to its third.
const MODES: [(usize, usize); 2] = [(1, 4), (2, 3)];
/// What the notes at home weigh beside the notes in the scale, and a start or an end on the first note.
const HOME: f32 = 0.5;
const ENDS: f32 = 0.08;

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
    let best = keys.fold(None, |best: Option<(f32, usize, usize)>, (root, m)| {
        let s = score(root, m);
        if best.is_none_or(|b| s > b.0 + 1e-6) { Some((s, root, m.0)) } else { best }
    });
    best.map(|(_, root, scale)| (root as u8, scale))
}

impl Create {
    /// Sets the song's key from the notes of every pattern, those of drums and kits left out, and says what it
    /// found.
    pub(super) fn roll_find_key(&mut self) {
        let channels = &self.project.channels;
        let keys = |c: usize| channels.get(c).is_some_and(|ch| ch.pitched());
        let pitched = self.project.patterns.iter().flat_map(|p| p.notes.iter().enumerate()).filter(|(c, _)| keys(*c));
        let Some((root, scale)) = find(pitched.flat_map(|(_, notes)| notes.iter().copied())) else {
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
