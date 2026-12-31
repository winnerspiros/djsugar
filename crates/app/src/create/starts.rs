//! Styles a new song starts from, written as rows of steps: each a beat and a bass line that already play, and one
//! laid out as a whole song.

use super::rack::{Channel, Note, Pattern, Sound};
use super::song::{Clip, Kind};
use super::{Marker, Project, STEP, Strip};

/// The kick, snare, hat and clap of a bar, a letter to a step: X hit hard, x hit, o soft, anything else silent.
type Drums = [&'static str; 4];
/// A bass note: the step it starts on, the steps it lasts, its key.
type Bass = &'static [(u32, u32, u8)];

struct Style {
    name: &'static str,
    bpm: f32,
    swing: f32,
    drums: Drums,
    bass: Bass,
}

/// By their place in [`super::TEMPLATES`], from [`FIRST`].
const STYLES: [Style; 5] = [
    Style {
        name: "New drum and bass track",
        bpm: 174.0,
        swing: 0.0,
        drums: ["X.........X.....", "....X..o.o..X...", "x.x.x.x.x.x.x.xo", "................"],
        bass: &[(0, 6, 33), (6, 4, 33), (10, 4, 36), (14, 2, 31)],
    },
    Style {
        name: "New boom bap beat",
        bpm: 90.0,
        swing: 0.45,
        drums: ["X......x..X.....", "....X.......X..o", "x.o.x.o.x.o.x.o.", "................"],
        bass: &[(0, 4, 36), (7, 2, 36), (10, 4, 41)],
    },
    Style {
        name: "New techno track",
        bpm: 134.0,
        swing: 0.0,
        drums: ["X...X...X...X...", "................", "o.x.o.x.o.x.o.xo", "....x.......x..."],
        bass: &[(2, 1, 33), (3, 1, 33), (6, 2, 33), (10, 1, 33), (11, 1, 45), (14, 2, 33)],
    },
    Style {
        name: "New reggaeton beat",
        bpm: 95.0,
        swing: 0.0,
        drums: ["X...X...X...X...", "...x..x....x..x.", "x.o.x.o.x.o.x.o.", "................"],
        bass: &[(0, 3, 33), (3, 3, 33), (8, 3, 40), (11, 4, 38)],
    },
    Style {
        name: "New song",
        bpm: 118.0,
        swing: 0.0,
        drums: ["X.......X.x.....", "....X.......X...", "x.x.x.x.x.x.x.x.", "................"],
        bass: &[(0, 6, 33), (8, 6, 33)],
    },
];
/// The place among [`super::TEMPLATES`] of the first style here.
pub(super) const FIRST: usize = 4;

/// How hard a letter of [`Drums`] is hit.
fn hit(letter: u8) -> u8 {
    match letter {
        b'X' => 110,
        b'x' => 85,
        b'o' => 50,
        _ => 0,
    }
}

/// The first bar of `pat` as `drums` and `bass` have it, over the default project's five channels.
fn fill(pat: &mut Pattern, drums: Drums, bass: Bass) {
    for (steps, row) in pat.steps.iter_mut().zip(drums) {
        steps.iter_mut().zip(row.bytes().cycle()).for_each(|(s, l)| *s = hit(l));
    }
    let bars = pat.len.div_ceil(16);
    pat.notes[4] = (0..bars)
        .flat_map(|b| bass.iter().map(move |&(at, len, key)| Note::new((b * 16 + at) * STEP, len * STEP, key, 100)))
        .collect();
}

/// `p`, which is the plain start with its steps cleared, as style `n` of [`super::TEMPLATES`]; as it was past the last.
pub(super) fn dress(p: &mut Project, n: usize) {
    let Some(style) = n.checked_sub(FIRST).and_then(|n| STYLES.get(n)) else { return };
    (p.name, p.bpm, p.swing) = (style.name.into(), style.bpm, style.swing);
    fill(&mut p.patterns[0], style.drums, style.bass);
    if n + 1 == FIRST + STYLES.len() {
        whole(p, style);
    }
}

/// The parts of the whole song: a name, the bar it starts on and the bars it lasts, and which of drums, bass and chords
/// play, each the pattern of the verse (1) or the chorus (2).
const PARTS: [(&str, u32, u32, [u8; 3]); 6] = [
    ("Intro", 0, 4, [0, 0, 1]),
    ("Verse", 4, 8, [1, 1, 1]),
    ("Chorus", 12, 8, [2, 2, 2]),
    ("Verse", 20, 8, [1, 1, 1]),
    ("Chorus", 28, 8, [2, 2, 2]),
    ("Outro", 36, 4, [0, 1, 1]),
];
/// The chords of the verse and of the chorus, a bar each: the bass's key, then the three above it.
const CHORDS: [[[u8; 4]; 4]; 2] = [
    [[33, 57, 60, 64], [29, 57, 60, 65], [36, 55, 60, 64], [31, 55, 59, 62]],
    [[29, 57, 60, 65], [31, 59, 62, 67], [33, 60, 64, 69], [36, 60, 64, 67]],
];

/// A song from its intro to its outro: drums, bass and chords in patterns of their own, a track each, the parts marked.
fn whole(p: &mut Project, style: &Style) {
    let keys = Sound::Synth { wave: 3, attack: 20, release: 300, glide: 0 };
    p.strips.push(Strip::new("Chords"));
    p.channels.push(Channel { strip: p.strips.len() - 1, volume: 0.5, ..Channel::new("Chords", keys) });
    p.give_ids();
    p.patterns.clear();
    let louder: Drums = ["X...X...X...X.x.", "....X.......X..o", "x.xox.xox.xox.xo", "....x.......x..."];
    for (part, chords) in ["Verse", "Chorus"].into_iter().zip(CHORDS) {
        let new = |what: &str| Pattern::new(format!("{part} {what}"), p.channels.len(), 64);
        let (mut drums, mut bass, mut keys) = (new("drums"), new("bass"), new("chords"));
        fill(&mut drums, if part == "Verse" { style.drums } else { louder }, &[]);
        for (bar, [low, chord @ ..]) in (0..).zip(chords) {
            let at = bar * 16 * STEP;
            bass.notes[4].extend(style.bass.iter().map(|&(s, len, _)| Note::new(at + s * STEP, len * STEP, low, 100)));
            keys.notes[5].extend(chord.map(|key| Note::new(at, 15 * STEP, key, 80)));
        }
        p.patterns.extend([drums, bass, keys]);
    }
    p.clips.clear();
    for (name, bar, bars, plays) in PARTS {
        p.markers.push(Marker { at: bar * 16, name: name.into() });
        for (track, which) in plays.into_iter().enumerate().filter(|(_, w)| *w > 0) {
            let pattern = Kind::Pattern(usize::from(which - 1) * 3 + track);
            // A clip each time round, so any of them can be changed or left out.
            p.clips.extend((0..bars / 4).map(|k| Clip::new(track, (bar + k * 4) * 16, 64, pattern.clone())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::render::{self, What};
    use super::super::{ABOUT, TEMPLATES, template};
    use super::*;

    #[test]
    fn every_start_opens_named_and_every_one_but_the_empty_plays() {
        assert_eq!(TEMPLATES.len(), FIRST + STYLES.len());
        let mut names = std::collections::HashSet::new();
        for (n, called) in TEMPLATES.iter().enumerate() {
            let p = template(n);
            assert!(names.insert(p.name.clone()), "{called} is called {} as another is", p.name);
            assert!(ABOUT[n].ends_with(&format!(" {} BPM", p.bpm)), "{called} is said to be {}", ABOUT[n]);
            let loudest = |what| render::render(&p, what, 8000).iter().fold(0f32, |m, s| m.max(s.abs()));
            assert_eq!(loudest(What::Pattern(0)) > 0.05, n > 0, "{called} on its own");
            assert_eq!(Project::from_json(&p.to_json()).as_ref(), Some(&p), "{called} is kept as it is");
        }
    }

    #[test]
    fn the_whole_song_runs_from_its_intro_to_its_outro_without_a_gap() {
        let p = template(TEMPLATES.len() - 1);
        let marks: Vec<_> = p.markers.iter().map(|m| (m.at / 16, m.name.as_str())).collect();
        assert_eq!(marks, [(0, "Intro"), (4, "Verse"), (12, "Chorus"), (20, "Verse"), (28, "Chorus"), (36, "Outro")]);
        for bar in 0..40 {
            let now = p.clips.iter().filter(|c| (c.at..c.at + c.len).contains(&(bar * 16)));
            let mut on: Vec<_> = now.map(|c| c.track).collect();
            on.sort_unstable();
            let plays: &[usize] = match bar {
                0..4 => &[2],
                4..36 => &[0, 1, 2],
                _ => &[1, 2],
            };
            assert_eq!(on, plays, "bar {bar}");
        }
        assert_eq!(p.clips.iter().map(|c| c.at + c.len).max(), Some(640));
        assert_eq!(p.patterns.iter().filter(|q| q.notes[4].is_empty() && q.notes[5].is_empty()).count(), 2);
    }
}
