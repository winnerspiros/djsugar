//! Mixes and DJ sets: the songs in one long video, as its own tracklist names them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use djsugar_engine::lyrics::Line;
use sugar_net::youtube::{Segment, segment_at};

/// A mix's songs and, for those asked, their lyrics already moved to where each starts.
struct Mix {
    segments: Arc<[Segment]>,
    lyrics: Vec<Option<Arc<[Line]>>>,
    asked: Vec<bool>,
}

type Known = HashMap<PathBuf, Option<Mix>>;

/// Each file's tracklist once asked; None while asking or when the video has none.
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

/// Asks once, off the screen's thread, for the tracklist of the YouTube video a loaded file is of.
pub fn learn(path: &Path) {
    let Some(id) = crate::lyrics::video(path).map(str::to_owned) else { return };
    {
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let known = known.get_or_insert_with(HashMap::new);
        if known.contains_key(path) {
            return;
        }
        known.insert(path.to_owned(), None);
    }
    let path = path.to_owned();
    std::thread::spawn(move || {
        let yt = sugar_net::youtube::YouTube::new("US", "");
        match yt.tracklist(&id, 0) {
            Ok(Some((_, s))) => {
                let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
                let n = s.len();
                let mix = Mix { segments: s.into(), lyrics: vec![None; n], asked: vec![false; n] };
                known.get_or_insert_with(HashMap::new).insert(path, Some(mix));
            }
            Ok(None) => {}
            Err(e) => crate::log::note(&format!("mix {id}: the tracklist could not be asked: {e}")),
        }
    });
}

/// Gives a file a tracklist as if asked, for pictures of a mix.
#[cfg(test)]
pub fn know(path: &Path, segments: Vec<Segment>) {
    let n = segments.len();
    let mix = Mix { segments: segments.into(), lyrics: vec![None; n], asked: vec![true; n] };
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(path.to_owned(), Some(mix));
}

/// A file's tracklist, when known: shared, so a painter takes it without copying.
pub fn segments(path: &Path) -> Option<Arc<[Segment]>> {
    let known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    known.as_ref()?.get(path)?.as_ref().map(|m| m.segments.clone())
}

/// The song of a mix playing `secs` into the file, when its tracklist is known, with its lyrics once found.
/// Lyrics are asked for only for the song playing and the next one, each once.
pub fn now(path: &Path, secs: f64) -> Option<(Segment, Option<Arc<[Line]>>)> {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let mix = known.as_mut()?.get_mut(path)?.as_mut()?;
    let i = segment_at(&mix.segments, secs)?;
    for k in i..(i + 2).min(mix.segments.len()) {
        if !std::mem::replace(&mut mix.asked[k], true) {
            ask_lyrics(path.to_owned(), mix.segments.clone(), k);
        }
    }
    Some((mix.segments[i].clone(), mix.lyrics[i].clone()))
}

fn ask_lyrics(path: PathBuf, segments: Arc<[Segment]>, k: usize) {
    std::thread::spawn(move || {
        let s = &segments[k];
        let start = f64::from(s.start_s);
        let length = segments.get(k + 1).map_or(0.0, |n| f64::from(n.start_s) - start);
        let lines = shifted(crate::lyrics::of_song(&s.artist, &s.title, length), start);
        crate::log::note(&format!("mix: {} lyric lines for \"{}\" at {} s", lines.len(), s.name(), s.start_s));
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(Some(mix)) = known.as_mut().and_then(|m| m.get_mut(&path)) {
            mix.lyrics[k] = Some(lines.into());
        }
    });
}

/// A segment's own timed lyrics moved to where that segment starts in the mix.
pub fn shifted(mut lines: Vec<Line>, by: f64) -> Vec<Line> {
    for l in &mut lines {
        l.start = l.start.map(|t| t + by);
        l.end = l.end.map(|t| t + by);
        l.words.iter_mut().for_each(|w| w.start += by);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_engine::lyrics::Word;

    #[test]
    fn lyrics_follow_the_segment_start() {
        let line = Line {
            start: Some(1.5),
            text: "hi there".into(),
            words: vec![Word { start: 1.5, text: "hi ".into() }, Word { start: 2.0, text: "there".into() }],
            end: Some(3.0),
        };
        let plain = Line { start: None, text: "plain".into(), words: Vec::new(), end: None };
        let moved = shifted(vec![line, plain], 600.0);
        assert_eq!(moved[0].start, Some(601.5));
        assert_eq!(moved[0].end, Some(603.0));
        assert_eq!(moved[0].words[1].start, 602.0);
        assert_eq!(moved[1].start, None);
    }

    #[test]
    fn unknown_files_have_no_segment() {
        assert!(now(Path::new("/nowhere/a.m4a"), 10.0).is_none());
    }
}
