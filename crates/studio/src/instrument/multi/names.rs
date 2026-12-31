//! A multi-sample made from a folder's file names: `Piano_C4_v2_rr1.wav`.

use super::{Multi, key_named};
use crate::instrument::region::Region;

/// How loud a name says its sound was played: a number after `v` or `vel`, or music's own letters.
fn loudness(word: &str) -> Option<u32> {
    let w = word.to_ascii_lowercase();
    if let Some(n) = ["pp", "p", "mp", "mf", "f", "ff"].iter().position(|m| *m == w) {
        return Some(n as u32);
    }
    w.strip_prefix("vel").or_else(|| w.strip_prefix('v'))?.parse().ok()
}

fn turn(word: &str) -> Option<u32> {
    word.to_ascii_lowercase().strip_prefix("rr")?.parse().ok()
}

struct Named {
    file: usize,
    key: u8,
    loud: u32,
    turn: u32,
}

fn read(file: usize, name: &str) -> Option<Named> {
    let name = name.rsplit(['/', '\\']).next()?;
    let stem = name.rsplit_once('.').map_or(name, |n| n.0);
    let mut words = Vec::new();
    let mut from = 0;
    for (i, c) in stem.char_indices() {
        // A minus between a note's letter and a digit is its octave's, not a gap.
        let octave = || {
            let word = &stem[from..i];
            word.len() <= 2
                && stem[i + 1..].starts_with(|c: char| c.is_ascii_digit())
                && key_named(&format!("{word}4")).is_some()
        };
        if " _.,()[]".contains(c) || (c == '-' && !octave()) {
            words.push(&stem[from..i]);
            from = i + c.len_utf8();
        }
    }
    words.push(&stem[from..]);
    let key = words.iter().rev().find_map(|w| key_named(w)).or_else(|| {
        let number = |w: &&str| w.parse().ok().filter(|k: &u8| (12..=120).contains(k));
        words.iter().rev().find_map(number)
    })?;
    let loud = words.iter().find_map(|w| loudness(w)).unwrap_or(0);
    let turn = words.iter().find_map(|w| turn(w)).unwrap_or(0);
    Some(Named { file, key, loud, turn })
}

fn distinct(mut v: Vec<u32>) -> Vec<u32> {
    v.sort_unstable();
    v.dedup();
    v
}

/// A multi-sample of `files` by the notes in their names, each stretched to halfway to its neighbours; louder
/// takes on harder touches, takes numbered `rr` by turns. None when fewer than two of the names say their note.
pub fn from_names(files: &[String]) -> Option<Multi> {
    let named: Vec<Named> = files.iter().enumerate().filter_map(|(i, f)| read(i, f)).collect();
    let keys = distinct(named.iter().map(|n| u32::from(n.key)).collect());
    if keys.len() < 2 {
        return None;
    }
    let mut regions = Vec::with_capacity(named.len());
    for (i, &key) in keys.iter().enumerate() {
        let low = if i == 0 { 0 } else { (keys[i - 1] + key) / 2 + 1 };
        let high = keys.get(i + 1).map_or(127, |next| (key + next) / 2);
        let here: Vec<&Named> = named.iter().filter(|n| u32::from(n.key) == key).collect();
        let louds = distinct(here.iter().map(|n| n.loud).collect());
        for (k, &loud) in louds.iter().enumerate() {
            let level = |k: usize| (k * 127 / louds.len()) as u8;
            let takes: Vec<&&Named> = here.iter().filter(|n| n.loud == loud).collect();
            let turns = distinct(takes.iter().map(|n| n.turn).collect());
            for n in takes {
                let at = turns.iter().position(|t| *t == n.turn).unwrap_or(0);
                regions.push(Region {
                    keys: (low as u8, high as u8),
                    velocities: (level(k) + 1, level(k + 1)),
                    root: Some(n.key),
                    turn: (turns.len() > 1).then_some((at as u8, turns.len().min(255) as u8)),
                    ..Region::new(n.file as u32)
                });
            }
        }
    }
    Some(Multi { regions, files: files.to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(names: &[&str]) -> Option<Multi> {
        from_names(&names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn notes_layers_and_turns_come_from_the_names() {
        let m = of(&["Keys C3 v1.wav", "Keys C3 v2.wav", "Keys_G3_rr1.wav", "Keys_G3_rr2.wav", "readme.wav"]).unwrap();
        let got: Vec<_> = m.regions.iter().map(|r| (r.sample, r.keys, r.velocities, r.root, r.turn)).collect();
        assert_eq!(
            got,
            [
                (0, (0, 51), (1, 63), Some(48), None),
                (1, (0, 51), (64, 127), Some(48), None),
                (2, (52, 127), (1, 127), Some(55), Some((0, 2))),
                (3, (52, 127), (1, 127), Some(55), Some((1, 2))),
            ]
        );
    }

    #[test]
    fn numbers_and_low_octaves_are_keys_too_and_plain_names_none() {
        let roots = |m: Multi| m.regions.iter().filter_map(|r| r.root).collect::<Vec<_>>();
        assert_eq!(roots(of(&["pad-036.wav", "pad-048.wav"]).unwrap()), [36, 48]);
        assert_eq!(roots(of(&["Sub-C-1.wav", "Sub-A0.wav", "Sub-F#1-ff.wav"]).unwrap()), [0, 21, 30]);
        assert_eq!(of(&["kick.wav", "snare.wav", "C4.wav"]), None);
    }
}
