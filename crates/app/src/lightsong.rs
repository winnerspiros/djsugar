//! The light script of the song leading the mix: written from its map, its sung lines and Flow's
//! plan, kept per song, and the style learned from hand choices read beside them.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use djsugar_engine::phrases::PhraseKind;
use djsugar_engine::songmap::SongMap;
use djsugar_light::fx::Section;
use djsugar_light::script::style::Style;
use djsugar_light::script::{Mix, Script, Song, Span};

/// The script playing and the song it was written for.
#[derive(Debug, Clone)]
pub struct Lit {
    pub path: PathBuf,
    pub song: Song,
    pub script: Script,
}

/// A map's phrase as a section the writer knows; a chorus plays as a strong verse, not a drop.
fn section(k: PhraseKind) -> Section {
    match k {
        PhraseKind::Intro => Section::Intro,
        PhraseKind::Build => Section::Build,
        PhraseKind::Drop => Section::Drop,
        PhraseKind::Breakdown => Section::Break,
        PhraseKind::Outro => Section::Outro,
        PhraseKind::Chorus | PhraseKind::Verse => Section::Verse,
    }
}

/// Seconds of the song as beats from its first downbeat.
fn beats(map: &SongMap, t: f64) -> f64 {
    ((t - map.downbeat) * f64::from(map.bpm) / 60.0).max(0.0)
}

/// The writer's view of a song: `lines` are sung lines in seconds (the map's sung bars when
/// empty), `mixes` Flow's moments in seconds of this song.
pub fn song(map: &SongMap, genre: &str, lines: &[(f64, f64)], mixes: &[(f64, Mix)]) -> Song {
    let spans = map
        .sections
        .iter()
        .map(|s| Span {
            start: beats(map, s.start),
            end: beats(map, s.end),
            section: section(s.kind),
            energy: (f32::from(s.energy.clamp(1, 10)) - 1.0) / 9.0,
        })
        .collect();
    let mut sung: Vec<(f64, f64)> = lines.iter().map(|&(a, b)| (beats(map, a), beats(map, b))).collect();
    if sung.is_empty() {
        let bar = 240.0 / f64::from(map.bpm.max(1.0));
        for b in map.bars.iter().filter(|b| b.vocal >= 50) {
            let (a, e) = (beats(map, b.start), beats(map, b.start + bar));
            match sung.last_mut() {
                Some(last) if (last.1 - a).abs() < 0.5 => last.1 = e,
                _ => sung.push((a, e)),
            }
        }
    }
    Song {
        bpm: map.bpm,
        beats_per_bar: 4,
        genre: genre.to_owned(),
        spans,
        lines: sung,
        mixes: mixes.iter().map(|&(t, m)| (beats(map, t), m)).collect(),
    }
}

/// Flow's window as mix moments in one song's seconds: from `at`, `bars` long, the basses
/// swapping `swap` bars in, at `bpm`; a cut (no window) is a drop.
pub fn window(at: f64, bars: f64, swap: f64, bpm: f32) -> Vec<(f64, Mix)> {
    let bar = 240.0 / f64::from(bpm.max(1.0));
    if bars <= 0.0 {
        return vec![(at, Mix::Drop)];
    }
    vec![(at, Mix::Start), (at + swap * bar, Mix::BassSwap), (at + bars * bar, Mix::End)]
}

fn dir() -> Option<PathBuf> {
    Some(crate::store::dir()?.join("light-scripts"))
}

fn file(path: &Path) -> Option<PathBuf> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    Some(dir()?.join(format!("{:016x}.json", h.finish())))
}

/// The style learned so far, empty until hand choices are kept.
pub fn style() -> Style {
    let text = dir().and_then(|d| std::fs::read_to_string(d.join("style.txt")).ok());
    text.map_or_else(Style::default, |t| Style::from_text(&t))
}

/// The song's kept script if the DJ edited it, else one written fresh and kept for next time.
pub fn script(path: &Path, song: &Song, style: &Style) -> Script {
    let at = file(path);
    let kept = at.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| Script::from_json(&t));
    if let Some(s) = kept.filter(|s| s.edited) {
        return s;
    }
    let s = Script::write(song, style);
    if let Some(f) = at
        && let Some(d) = f.parent()
        && std::fs::create_dir_all(d).is_ok()
    {
        let _ = std::fs::write(f, s.to_json());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_engine::songmap::Section as Part;

    fn map() -> SongMap {
        let mut m = SongMap::guess(120.0, None, 240.0);
        m.downbeat = 1.0;
        let part = |start: f64, end: f64, kind, energy| Part {
            bar: 0,
            bars: 8,
            start,
            end,
            kind,
            sure: 90,
            group: 0,
            energy,
            vocal: 0,
        };
        m.sections = vec![part(1.0, 33.0, PhraseKind::Build, 5), part(33.0, 65.0, PhraseKind::Drop, 10)];
        m
    }

    #[test]
    fn the_map_becomes_beats_from_the_downbeat_with_a_hit_on_the_drop() {
        let s = song(&map(), "techno", &[(5.0, 7.0)], &window(33.0, 16.0, 8.0, 120.0));
        assert_eq!(s.spans[1].start, 64.0);
        assert_eq!(s.spans[1].section, Section::Drop);
        assert_eq!(s.spans[1].energy, 1.0);
        assert_eq!(s.lines, vec![(8.0, 12.0)]);
        assert_eq!(s.mixes, vec![(64.0, Mix::Start), (96.0, Mix::BassSwap), (128.0, Mix::End)]);
        let script = script(Path::new("/nowhere/song.flac"), &s, &Style::default());
        assert!(script.at(64.5).hit > 0.0);
    }

    #[test]
    fn sung_bars_stand_in_for_lyrics_and_a_cut_is_a_drop() {
        let mut m = map();
        m.bars = (0..4)
            .map(|n| djsugar_engine::songmap::Bar {
                start: 1.0 + 2.0 * f64::from(n),
                vocal: if n < 2 { 80 } else { 0 },
                ..Default::default()
            })
            .collect();
        let s = song(&m, "", &[], &window(10.0, 0.0, 0.0, 120.0));
        assert_eq!(s.lines, vec![(0.0, 8.0)]);
        assert_eq!(s.mixes, vec![(18.0, Mix::Drop)]);
    }
}
