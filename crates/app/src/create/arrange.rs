//! Song building from one loop: a whole arrangement of sections laid out in one tap, or the section that
//! should come next after what is there. Each section keeps some of the loop's parts and drops the rest.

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

/// What part channel `c` plays: the kick, other drums, the low end, or the rest.
fn part(p: &Project, c: usize) -> u8 {
    match &p.channels[c].sound {
        Sound::Drum(0) => KICK,
        Sound::Drum(_) => PERC,
        Sound::Bass808 => BASS,
        _ if p.channels[c].name.to_lowercase().contains("bass") => BASS,
        _ => LEAD,
    }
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
    let pat = variant(p, from, name, keep);
    let len = bars * p.bar_steps();
    let mut clip = Clip::new(track, at, len, Kind::Pattern(pat));
    clip.colour = (s % 8) as u8 + 1;
    p.clips.push(clip);
    p.markers.retain(|m| m.at != at);
    let i = p.markers.partition_point(|m| m.at < at);
    p.markers.insert(i, Marker { at, name: name.into() });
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

/// The section that best follows the last one marked: a song's usual order, wrapping to the drop.
pub fn next_section(p: &Project) -> usize {
    let end = p.clips.iter().map(|c| c.at + c.len).max().unwrap_or(0);
    let last = p.markers.iter().rev().find(|m| m.at < end.max(1));
    match last.and_then(|m| SECTIONS.iter().position(|s| s.0 == m.name)) {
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
