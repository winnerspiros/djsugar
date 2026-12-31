//! Chords for the piano roll: the shapes a tap stamps, the chords a key has, their names in numerals, and what
//! chord a set of keys is.

use crate::create::{NAMES, SCALES, in_scale};

/// The shapes a tap stamps, as semitones over the key tapped; the first three stack the song's scale instead.
pub const CHORDS: [(&str, &[u8]); 28] = [
    ("Note", &[0]),
    ("Scale triad", &[0, 2, 4]),
    ("Scale 7th", &[0, 2, 4, 6]),
    ("Scale 9th", &[0, 2, 4, 6, 8]),
    ("Major", &[0, 4, 7]),
    ("Minor", &[0, 3, 7]),
    ("Dim", &[0, 3, 6]),
    ("Aug", &[0, 4, 8]),
    ("Sus2", &[0, 2, 7]),
    ("Sus4", &[0, 5, 7]),
    ("5th", &[0, 7]),
    ("Octave", &[0, 12]),
    ("6", &[0, 4, 7, 9]),
    ("Min6", &[0, 3, 7, 9]),
    ("7th", &[0, 4, 7, 10]),
    ("Maj7", &[0, 4, 7, 11]),
    ("Min7", &[0, 3, 7, 10]),
    ("MinMaj7", &[0, 3, 7, 11]),
    ("Dim7", &[0, 3, 6, 9]),
    ("Half dim", &[0, 3, 6, 10]),
    ("7sus4", &[0, 5, 7, 10]),
    ("Add9", &[0, 4, 7, 14]),
    ("Min add9", &[0, 3, 7, 14]),
    ("9th", &[0, 4, 7, 10, 14]),
    ("Maj9", &[0, 4, 7, 11, 14]),
    ("Min9", &[0, 3, 7, 10, 14]),
    ("Min11", &[0, 3, 7, 10, 14, 17]),
    ("13th", &[0, 4, 7, 10, 14, 21]),
];

/// How many of [`CHORDS`], after the plain note, take their steps from the scale.
const DEGREES: usize = 3;

/// How a chord's notes are set out: as they are, turned over once or twice, its second note an octave up, or
/// with the root doubled an octave under.
pub const VOICINGS: [&str; 5] = ["Close", "1st inv", "2nd inv", "Open", "Bass"];

/// The scale's steps from its root.
pub fn steps(scale: usize) -> &'static [u8] {
    SCALES[scale.min(SCALES.len() - 1)].1
}

/// `key` moved to the nearest one in the scale, down on a tie.
pub fn nearest(key: u8, root: u8, scale: usize) -> u8 {
    (0..12)
        .flat_map(|d| [key.checked_sub(d), key.checked_add(d).filter(|k| *k < 128)])
        .flatten()
        .find(|&k| in_scale(k, root, scale))
        .unwrap_or(key)
}

/// The root and scale, of the seven note ones, that `notes` (start, length, key) are most likely in: the one their
/// time is spent in, most of all on its root, fifth and third, and that they start and come home to.
pub fn key_of(mut notes: Vec<(u32, u32, u8)>) -> Option<(u8, usize)> {
    notes.sort_unstable_by_key(|n| (n.0, n.2));
    let (first, last) = (notes.first()?, notes.iter().rev().max_by_key(|n| n.0)?);
    let lowest = notes.iter().filter(|n| n.0 == last.0).map(|n| n.2).min()?;
    let mut time = [0.0f32; 12];
    // A long note says more than a short one, but not as much more as it is longer.
    notes.iter().for_each(|n| time[usize::from(n.2 % 12)] += (n.1.max(1) as f32).sqrt());
    let all: f32 = time.iter().sum();
    let score = |root: u8, scale: usize| {
        let of = steps(scale);
        let spent: f32 = (0..12u8)
            .map(|k| {
                let weight = match of.iter().position(|&s| s == k) {
                    Some(0) => 2.0,
                    Some(4) => 1.5,
                    Some(2) => 1.25,
                    Some(_) => 1.0,
                    None => -1.5,
                };
                weight * time[usize::from((root + k) % 12)]
            })
            .sum();
        let homes = [first.2, lowest].iter().filter(|&&k| k % 12 == root).count() as f32;
        // The usual two are what an unsure ear hears.
        let usual = if scale <= 2 { 0.05 } else { 0.0 };
        spent + all * (homes * 0.1 + usual)
    };
    let sevens = (0..SCALES.len()).filter(|&s| steps(s).len() == 7);
    let keys = sevens.flat_map(|s| (0..12).map(move |r| (r, s)));
    // The first of equals: the scales stand from the most usual on.
    keys.map(|(r, s)| ((r, s), score(r, s))).reduce(|a, b| if b.1 > a.1 { b } else { a }).map(|k| k.0)
}

/// `key` moved `by` steps along the scale (from the nearest step in it).
pub fn along(key: u8, by: i32, root: u8, scale: usize) -> u8 {
    let s = steps(scale);
    let n = s.len() as i32;
    let key = i32::from(nearest(key, root, scale)) - i32::from(root % 12);
    let (oct, pc) = (key.div_euclid(12), key.rem_euclid(12));
    let at = s.iter().position(|&x| i32::from(x) == pc).unwrap_or(0) as i32 + by;
    let to = (oct + at.div_euclid(n)) * 12 + i32::from(s[at.rem_euclid(n) as usize]) + i32::from(root % 12);
    // Past either end of the keyboard, the nearest octave that holds it.
    let to = if to < 0 { to.rem_euclid(12) } else { to };
    (to - (to - 127).max(0).unsigned_abs().next_multiple_of(12) as i32) as u8
}

/// The keys chord `which` of [`CHORDS`] stamps from `key`, set out as `voicing`, lowest first.
pub fn stamp(key: u8, which: usize, voicing: usize, root: u8, scale: usize) -> Vec<u8> {
    let which = which.min(CHORDS.len() - 1);
    let shape = CHORDS[which].1;
    let mut out: Vec<i32> = if (1..=DEGREES).contains(&which) {
        shape.iter().map(|&d| i32::from(along(key, i32::from(d), root, scale))).collect()
    } else {
        shape.iter().map(|&d| i32::from(key) + i32::from(d)).collect()
    };
    voiced(&mut out, voicing)
}

/// `keys`, from the root up, set out as `voicing` of [`VOICINGS`], lowest first.
pub fn voiced(keys: &mut Vec<i32>, voicing: usize) -> Vec<u8> {
    if keys.len() > 2 {
        match voicing {
            1 | 2 => keys.iter_mut().take(voicing).for_each(|k| *k += 12),
            3 => keys[1] += 12,
            4 => keys.push(keys[0] - 12),
            _ => {}
        }
    }
    let mut keys: Vec<u8> = keys.iter().filter(|k| (0..128).contains(*k)).map(|&k| k as u8).collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// The chords told apart, as steps over the root and what is written after it. The first that fits is the name.
const KNOWN: [(&[u8], &str); 22] = [
    (&[0, 4, 7], ""),
    (&[0, 3, 7], "m"),
    (&[0, 3, 6], "dim"),
    (&[0, 4, 8], "aug"),
    (&[0, 5, 7], "sus4"),
    (&[0, 2, 7], "sus2"),
    (&[0, 4, 7, 10], "7"),
    (&[0, 4, 7, 11], "maj7"),
    (&[0, 3, 7, 10], "m7"),
    (&[0, 3, 7, 11], "mM7"),
    (&[0, 3, 6, 9], "dim7"),
    (&[0, 3, 6, 10], "m7b5"),
    (&[0, 4, 7, 9], "6"),
    (&[0, 3, 7, 9], "m6"),
    (&[0, 5, 7, 10], "7sus4"),
    (&[0, 2, 4, 7], "add9"),
    (&[0, 2, 3, 7], "madd9"),
    (&[0, 2, 4, 7, 10], "9"),
    (&[0, 2, 4, 7, 11], "maj9"),
    (&[0, 2, 3, 7, 10], "m9"),
    (&[0, 4, 10], "7"),
    (&[0, 7], "5"),
];

fn mask(steps: &[u8]) -> u16 {
    steps.iter().fold(0, |m, s| m | 1 << (s % 12))
}

/// The name of the chord `keys` make ("Am7", or "C/E" over another bass); None when they make none. The
/// lowest key is tried as the root first.
pub fn named(keys: impl Iterator<Item = u8>) -> Option<String> {
    let (mut pcs, mut low) = (0u16, u8::MAX);
    for k in keys {
        pcs |= 1 << (k % 12);
        low = low.min(k);
    }
    if pcs.count_ones() < 2 {
        return None;
    }
    let bass = low % 12;
    for up in 0..12 {
        let root = (bass + up) % 12;
        let turned = (pcs >> root | pcs << (12 - root)) & 0xfff;
        if let Some((_, suffix)) = KNOWN.iter().find(|(s, _)| mask(s) == turned) {
            let name = format!("{}{suffix}", NAMES[usize::from(root)]);
            return Some(if up == 0 { name } else { format!("{name}/{}", NAMES[usize::from(bass)]) });
        }
    }
    None
}

/// A chord offered for the key: its numeral, its name and its keys about middle C.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub numeral: String,
    pub name: String,
    pub keys: Vec<u8>,
}

const NUMERALS: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];
const MAJOR: usize = 1;
const MINOR: usize = 2;

/// The triads stacked on each step of a seven-step scale over `root`.
fn triads(root: u8, scale: usize) -> Vec<Offered> {
    let s = steps(scale);
    let base = 48 + root % 12;
    (0..s.len())
        .map(|d| {
            let at = |k: usize| base + s[k % s.len()] + 12 * (k / s.len()) as u8;
            let keys = vec![at(d), at(d + 2), at(d + 4)];
            let (third, fifth) = (keys[1] - keys[0], keys[2] - keys[0]);
            let n = NUMERALS[d % NUMERALS.len()];
            let numeral = match (third, fifth) {
                (3, 6) => format!("{}°", n.to_lowercase()),
                (3, _) => n.to_lowercase(),
                (_, 8) => format!("{n}+"),
                _ => n.to_owned(),
            };
            let name = named(keys.iter().copied()).unwrap_or_else(|| NAMES[usize::from(keys[0] % 12)].to_owned());
            Offered { numeral, name, keys }
        })
        .collect()
}

/// The chords of the key, then those borrowed from its other mode (minor for major, major for the rest). A
/// scale without seven steps takes the chords of the major or minor it leans to.
pub fn offered(root: u8, scale: usize) -> (Vec<Offered>, Vec<Offered>) {
    let s = steps(scale);
    let minor = s.contains(&3) && !s.contains(&4);
    let own = triads(
        root,
        if s.len() == 7 {
            scale
        } else if minor {
            MINOR
        } else {
            MAJOR
        },
    );
    let other = triads(root, if minor { MAJOR } else { MINOR });
    let borrowed = other.into_iter().filter(|c| own.iter().all(|o| o.name != c.name)).collect();
    (own, borrowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_lands_on_the_scale_and_walks_along_it() {
        // C major: C#4 ties between C and D and goes down.
        assert_eq!((nearest(61, 0, MAJOR), nearest(60, 0, MAJOR), nearest(66, 7, MAJOR)), (60, 60, 66));
        assert_eq!((along(60, 2, 0, MAJOR), along(60, -1, 0, MAJOR), along(71, 1, 0, MAJOR)), (64, 59, 72));
        for k in 0..128u8 {
            for by in [-9, -1, 0, 1, 9] {
                let to = along(k, by, 9, MINOR);
                assert!(to < 128 && in_scale(to, 9, MINOR), "{k} by {by} gives {to}");
            }
        }
    }

    #[test]
    fn stamps_stack_the_scale_and_turn_over() {
        assert_eq!(stamp(62, 1, 0, 0, MAJOR), [62, 65, 69], "D minor in C major");
        assert_eq!(stamp(60, 4, 1, 0, MAJOR), [64, 67, 72], "first inversion");
        assert_eq!(stamp(60, 4, 3, 0, MAJOR), [60, 67, 76], "open");
        assert_eq!(stamp(60, 4, 4, 0, MAJOR), [48, 60, 64, 67]);
        assert_eq!(stamp(126, 4, 0, 0, MAJOR), [126], "what is past the keyboard is left out");
    }

    #[test]
    fn chords_are_named_over_their_bass() {
        let name = |k: &[u8]| named(k.iter().copied());
        assert_eq!(name(&[57, 60, 64]).as_deref(), Some("Am"));
        assert_eq!(name(&[64, 67, 72]).as_deref(), Some("C/E"));
        assert_eq!(name(&[57, 60, 64, 67]).as_deref(), Some("Am7"));
        assert_eq!(name(&[60, 64, 67, 69]).as_deref(), Some("C6"));
        assert_eq!(name(&[60, 61, 62]), None);
        assert_eq!(name(&[60, 72]), None, "one note twice is no chord");
        for (steps, suffix) in KNOWN {
            assert_eq!(named(steps.iter().map(|s| 60 + s)), Some(format!("C{suffix}")));
        }
    }

    #[test]
    fn the_key_is_found_from_a_tune_or_its_chords() {
        let tune = |keys: &[u8]| key_of(keys.iter().enumerate().map(|(i, &k)| (i as u32 * 24, 24, k)).collect());
        let named = |k: Option<(u8, usize)>| k.map(|(r, s)| (NAMES[usize::from(r)], SCALES[s].0));
        assert_eq!(named(tune(&[60, 62, 64, 65, 67, 69, 71, 72])), Some(("C", "Major")));
        assert_eq!(named(tune(&[57, 59, 60, 62, 64, 65, 67, 69])), Some(("A", "Minor")), "the same keys, another home");
        assert_eq!(named(tune(&[57, 59, 60, 62, 64, 65, 68, 69])), Some(("A", "Harmonic minor")));
        assert_eq!(named(tune(&[62, 64, 65, 67, 69, 71, 72, 74])), Some(("D", "Dorian")));
        let chords = |roots: &[[u8; 3]]| {
            let at = roots.iter().enumerate();
            key_of(at.flat_map(|(i, c)| c.iter().map(move |&k| (i as u32 * 384, 384, k))).collect())
        };
        assert_eq!(named(chords(&[[60, 64, 67], [55, 59, 62], [57, 60, 64], [53, 57, 60]])), Some(("C", "Major")));
        assert_eq!(named(chords(&[[54, 57, 61], [50, 54, 57], [57, 61, 64], [52, 56, 59]])), Some(("F#", "Minor")));
        assert_eq!(key_of(Vec::new()), None);
    }

    #[test]
    fn a_key_offers_its_own_chords_and_the_other_modes() {
        let (own, borrowed) = offered(0, MAJOR);
        let n: Vec<&str> = own.iter().map(|c| c.numeral.as_str()).collect();
        assert_eq!(n, ["I", "ii", "iii", "IV", "V", "vi", "vii°"]);
        assert_eq!(own[5].name, "Am");
        assert!(borrowed.iter().any(|c| c.name == "Fm") && borrowed.iter().all(|c| c.name != "C"));
    }
}
