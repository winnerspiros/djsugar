//! Song building from the patterns: a whole arrangement of sections laid out in one tap, or the section that
//! should come next after what is there. Each section takes the pattern that suits it best, keeps some of its
//! parts and drops the rest.

use djsugar_studio::instrument::Kind as Inst;
use djsugar_studio::instrument::presets::{Family, PRESETS};

use super::{Clip, Kind, Marker, Pattern, Project, Sound};

/// The parts a section can keep.
const KICK: u8 = 1;
const PERC: u8 = 2;
const BASS: u8 = 4;
const LEAD: u8 = 8;
const ALL: u8 = KICK | PERC | BASS | LEAD;

/// The sections, by name, the bars each lasts and the parts it keeps.
pub const SECTIONS: [(&str, u32, u8); 6] = [
    ("Intro", 4, PERC | LEAD),
    ("Verse", 8, KICK | PERC | BASS),
    ("Build", 4, PERC | LEAD | BASS),
    ("Drop", 8, ALL),
    ("Break", 4, LEAD | BASS),
    ("Outro", 4, KICK | PERC),
];

/// The song a loop grows into, as places in [`SECTIONS`].
const SONG: [usize; 8] = [0, 1, 2, 3, 4, 2, 3, 5];

fn family(preset: u16) -> Option<Family> {
    PRESETS.get(usize::from(preset)).map(|p| p.family)
}

/// What part channel `c` plays: the kick, other drums, the low end, or the rest.
fn part(p: &Project, c: usize) -> u8 {
    match &p.channels[c].sound {
        Sound::Drum(0) => KICK,
        Sound::Drum(_) | Sound::Kit(_) => PERC,
        Sound::Bass808 => BASS,
        // A boom that rings on after its key is a kick, one that goes with it an 808.
        Sound::Studio(s) if s.kind == Inst::Boom && p.channels[c].spec().is_some_and(|s| s.rings_on()) => KICK,
        Sound::Studio(s) if matches!(s.kind, Inst::Bass | Inst::Boom) => BASS,
        Sound::Studio(s) if matches!(s.kind, Inst::Drums | Inst::Drum) => PERC,
        Sound::Preset(n) if family(*n) == Some(Family::Bass) => BASS,
        Sound::Preset(n)
            if family(*n) == Some(Family::Drum) && PRESETS[usize::from(*n)].name.to_lowercase().contains("kick") =>
        {
            KICK
        }
        Sound::Preset(n) if matches!(family(*n), Some(Family::Kit | Family::Drum)) => PERC,
        _ if p.channels[c].name.to_lowercase().contains("bass") => BASS,
        _ => LEAD,
    }
}

/// Sections played full rather than sparse: they take the busiest pattern that has their parts.
const FULL: [&str; 3] = ["Verse", "Build", "Drop"];

/// The parts pattern `q` plays and how many hits and notes it has.
fn parts(p: &Project, q: &Pattern) -> (u8, usize) {
    let mut out = (0, 0);
    for c in 0..p.channels.len() {
        let hits = q.steps.get(c).map_or(0, |s| s.iter().filter(|&&v| v > 0).count());
        let n = hits + q.notes.get(c).map_or(0, Vec::len);
        if n > 0 {
            out = (out.0 | part(p, c), out.1 + n);
        }
    }
    out
}

/// Whether `q` is `r` with some of its parts dropped, so no source of its own.
fn dropped(q: &Pattern, r: &Pattern) -> bool {
    let rows = |c: usize| {
        let steps = q.steps[c] == r.steps[c] || q.steps[c].iter().all(|&v| v == 0);
        steps && (q.notes[c] == r.notes[c] || q.notes[c].is_empty())
    };
    q != r && q.len == r.len && q.steps.len() == r.steps.len() && (0..q.steps.len()).all(rows)
}

/// The pattern section `s` is made from: the one with the most of its parts, then the busiest for a full
/// section and the sparest for the rest; `from` when none is better.
fn source(p: &Project, from: usize, s: usize) -> usize {
    let (name, _, keep) = SECTIONS[s];
    let full = FULL.contains(&name);
    let score = |q: &Pattern| {
        let (has, n) = parts(p, q);
        let n = n as i64;
        ((has & keep).count_ones(), if full { n } else { -n })
    };
    let mut best = (from, score(&p.patterns[from]));
    for (i, q) in p.patterns.iter().enumerate() {
        let own = parts(p, q).1 > 0 && !p.patterns.iter().any(|r| dropped(q, r));
        if own && score(q) > best.1 {
            best = (i, score(q));
        }
    }
    best.0
}

/// The pattern `from` keeping only the channels of `keep`, reusing one already alike.
fn variant(p: &mut Project, from: usize, name: &str, keep: u8) -> usize {
    let mut v: Pattern = p.patterns[from].clone();
    for c in 0..p.channels.len() {
        if part(p, c) & keep == 0 {
            if let Some(s) = v.steps.get_mut(c) {
                s.fill(0);
            }
            if let Some(n) = v.notes.get_mut(c) {
                n.clear();
            }
        }
    }
    if v.steps == p.patterns[from].steps && v.notes == p.patterns[from].notes {
        return from;
    }
    let same = |q: &Pattern| q.steps == v.steps && q.notes == v.notes && q.len == v.len;
    if let Some(i) = p.patterns.iter().position(same) {
        return i;
    }
    v.name = format!("{} {}", p.patterns[from].name, name);
    p.patterns.push(v);
    p.patterns.len() - 1
}

/// Puts section `s` of the loop `from` at the song's end on `track`, flagged by a marker.
fn append(p: &mut Project, from: usize, s: usize, track: usize) {
    let (name, bars, keep) = SECTIONS[s];
    let at = p.clips.iter().map(|c| c.at + c.len).max().unwrap_or(0);
    let from = source(p, from, s);
    let pat = variant(p, from, name, keep);
    let len = bars * p.bar_steps();
    let mut clip = Clip::new(track, at, len, Kind::Pattern(pat));
    clip.colour = (s % 8) as u8 + 1;
    p.clips.push(clip);
    // A chord written there already stays, after the section's name.
    let was = p.markers.iter().find(|m| m.at == at);
    let chord = was.and_then(|m| m.name.split_whitespace().next_back()).filter(|w| chord_word(w).is_some());
    let name = chord.map_or_else(|| name.to_owned(), |c| format!("{name} {c}"));
    p.markers.retain(|m| m.at != at);
    let i = p.markers.partition_point(|m| m.at < at);
    p.markers.insert(i, Marker { at, name });
}

/// Replaces the open arrangement with a whole song grown from pattern `from`.
pub fn auto_arrange(p: &mut Project, from: usize) {
    if from >= p.patterns.len() {
        return;
    }
    p.clips.clear();
    p.markers.clear();
    p.looped = None;
    for s in SONG {
        append(p, from, s, 0);
    }
}

/// What may follow the key in a chord's name: the piano roll's chords, kept the same by a test there.
pub const CHORD_ENDS: [&str; 21] = [
    "", "m", "dim", "aug", "sus4", "sus2", "7", "maj7", "m7", "mM7", "dim7", "m7b5", "6", "m6", "7sus4", "add9",
    "madd9", "9", "maj9", "m9", "5",
];

/// The key a word starts with, from C ("F#", "Bb", "A"), and what comes after it.
pub fn key_of(word: &str) -> Option<(u8, &str)> {
    let letter = word.chars().next().filter(|c| ('A'..='G').contains(c))?;
    let natural = super::NAMES.iter().position(|n| n.len() == 1 && n.starts_with(letter))? as i32;
    let (bent, rest) = match word[1..].chars().next() {
        Some('#') => (1, &word[2..]),
        Some('b') => (-1, &word[2..]),
        _ => (0, &word[1..]),
    };
    Some(((natural + bent).rem_euclid(12) as u8, rest))
}

/// The chord a word names ("Am", "F#m7", "Bb"; "C/E" is C whatever its bass): its key from C and what follows it,
/// one of [`CHORD_ENDS`].
pub fn chord_word(word: &str) -> Option<(u8, &str)> {
    let (chord, bass) = word.split_once('/').map_or((word, None), |(c, b)| (c, Some(b)));
    if bass.is_some_and(|b| !matches!(key_of(b), Some((_, "")))) {
        return None;
    }
    key_of(chord).filter(|k| CHORD_ENDS.contains(&k.1))
}

/// A marker's name without the chord it ends in: the section it names, if any. Chords are written along the song
/// on its markers.
pub fn section_name(name: &str) -> &str {
    let name = name.trim_end();
    let chord = name.split_whitespace().next_back().and_then(chord_word);
    match (chord, name.rsplit_once(char::is_whitespace)) {
        (Some(_), Some((section, _))) => section.trim_end(),
        (Some(_), None) => "",
        _ => name,
    }
}

/// Whether a marker starts a section: one that names only a chord stands inside the section it is in.
pub fn starts_section(name: &str) -> bool {
    name.trim().is_empty() || !section_name(name).is_empty()
}

/// The section that best follows the last one marked: a song's usual order, wrapping to the drop.
pub fn next_section(p: &Project) -> usize {
    let end = p.clips.iter().map(|c| c.at + c.len).max().unwrap_or(0);
    let last = p.markers.iter().rev().filter(|m| starts_section(&m.name)).find(|m| m.at < end.max(1));
    match last.and_then(|m| SECTIONS.iter().position(|s| s.0 == section_name(&m.name))) {
        None if p.clips.is_empty() => 0,
        None => 2,
        Some(5) => 5,
        Some(i) => SONG.iter().position(|&k| k == i).and_then(|k| SONG.get(k + 1)).copied().unwrap_or(3),
    }
}

/// Puts the section that should follow at the song's end, from pattern `from`; gives its name.
pub fn add_next(p: &mut Project, from: usize) -> &'static str {
    let s = next_section(p);
    if from < p.patterns.len() {
        let track = p.clips.last().map_or(0, |c| c.track);
        append(p, from, s, track);
    }
    SECTIONS[s].0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_grows_into_a_marked_song_whose_sections_drop_parts() {
        let mut p = Project::default();
        auto_arrange(&mut p, 0);
        let names: Vec<_> = p.markers.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Intro", "Verse", "Build", "Drop", "Break", "Build", "Drop", "Outro"]);
        assert_eq!(p.song_steps(), 44 * p.bar_steps());
        let Kind::Pattern(intro) = p.clips[0].kind else { panic!() };
        assert!(p.patterns[intro].steps[0].iter().all(|&v| v == 0), "the intro leaves the kick out");
        let Kind::Pattern(drop) = p.clips[3].kind else { panic!() };
        assert_eq!(drop, 0, "the drop plays the loop itself");
        let Kind::Pattern(again) = p.clips[6].kind else { panic!() };
        assert_eq!(again, drop);
        let before = p.patterns.len();
        auto_arrange(&mut p, 0);
        assert_eq!(p.patterns.len(), before, "arranging again makes no new patterns");
    }

    #[test]
    fn each_section_takes_the_pattern_that_suits_it() {
        let mut p = Project::default();
        let full = p.clone_pattern(0);
        p.patterns[full].notes[4].push(crate::create::Note::new(0, 96, 36, 100));
        p.patterns[full].steps[2].fill(70);
        auto_arrange(&mut p, 0);
        let source = |i: usize| match p.clips[i].kind {
            Kind::Pattern(n) => p.patterns[n].name.clone(),
            _ => String::new(),
        };
        assert_eq!(source(3), p.patterns[full].name, "the drop plays the fullest pattern, bass and all");
        assert_eq!(source(0), "Pattern 1 Intro", "the intro comes from the sparer loop");
        let Kind::Pattern(b) = p.clips[4].kind else { panic!() };
        assert!(p.patterns[b].notes[4].len() == 1 && p.patterns[b].steps[0].iter().all(|&v| v == 0), "the break");
        let before = p.patterns.len();
        auto_arrange(&mut p, 0);
        assert_eq!(p.patterns.len(), before, "the sections made are no sources of their own");
    }

    #[test]
    fn the_next_section_follows_the_song_order() {
        let mut p = Project::default();
        p.clips.clear();
        assert_eq!(add_next(&mut p, 0), "Intro");
        assert_eq!(add_next(&mut p, 0), "Verse");
        assert_eq!(add_next(&mut p, 0), "Build");
        assert_eq!(add_next(&mut p, 0), "Drop");
        assert_eq!(p.markers.len(), 4);
        assert_eq!(p.clips[3].at, 16 * p.bar_steps());
        let mut q = Project::default();
        assert_eq!(next_section(&q), 2, "after an unmarked loop comes a build");
        q.markers.push(Marker { at: 0, name: "Outro".into() });
        assert_eq!(next_section(&q), 5);
    }
}
