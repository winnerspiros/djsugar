//! Mixes and DJ sets: the songs in one long video, as its own tracklist names them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use djsugar_engine::lyrics::Line;
use sugar_net::youtube::{Segment, segment_at};

/// A mix's songs and, for those asked, their lyrics already moved to where each starts.
struct Mix {
    segments: Arc<[Segment]>,
    lyrics: Vec<Option<Arc<[Line]>>>,
    asked: Vec<bool>,
}

/// A song's own lyrics, moved to where it starts in the mix, once found.
type Lyrics = Option<Arc<[Line]>>;

type Known = HashMap<PathBuf, Option<Mix>>;

/// Each file's tracklist once asked; None while asking or when the video has none.
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

/// Counts tracklists and lyrics arrived, so a deck looks again only when something new is known.
static NEWS: AtomicU64 = AtomicU64::new(0);

/// Asks once, off the screen's thread, for the tracklist of the YouTube video a loaded file is of; `ask` is the
/// hub's YouTube session.
pub fn learn<A>(path: &Path, ask: A)
where
    A: FnOnce(&str) -> Result<Option<Vec<Segment>>, String> + Send + 'static,
{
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
    std::thread::spawn(move || match ask(&id) {
        Ok(Some(s)) => {
            let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
            let n = s.len();
            let mix = Mix { segments: s.into(), lyrics: vec![None; n], asked: vec![false; n] };
            known.get_or_insert_with(HashMap::new).insert(path, Some(mix));
            NEWS.fetch_add(1, Ordering::Relaxed);
        }
        Ok(None) => {}
        Err(e) => crate::log::note(&format!("mix {id}: the tracklist could not be asked: {e}")),
    });
}

/// Gives a file a tracklist as if asked, for pictures of a mix.
#[cfg(test)]
pub fn know(path: &Path, segments: Vec<Segment>) {
    let n = segments.len();
    let mix = Mix { segments: segments.into(), lyrics: vec![None; n], asked: vec![true; n] };
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(path.to_owned(), Some(mix));
    NEWS.fetch_add(1, Ordering::Relaxed);
}

/// A file's tracklist, when known: shared, so a painter takes it without copying.
pub fn segments(path: &Path) -> Option<Arc<[Segment]>> {
    let known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    known.as_ref()?.get(path)?.as_ref().map(|m| m.segments.clone())
}

/// The song of a mix playing `secs` into the file, when its tracklist is known, with its lyrics once found.
/// Lyrics are asked for only for the song playing and the next one, each once.
fn now(path: &Path, secs: f64) -> Option<(Arc<[Segment]>, usize, Lyrics)> {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let mix = known.as_mut()?.get_mut(path)?.as_mut()?;
    let i = segment_at(&mix.segments, secs)?;
    for k in i..(i + 2).min(mix.segments.len()) {
        if !std::mem::replace(&mut mix.asked[k], true) {
            ask_lyrics(path.to_owned(), mix.segments.clone(), k);
        }
    }
    Some((mix.segments.clone(), i, mix.lyrics[i].clone()))
}

/// The song of a mix a deck is in, kept by the deck: painters read it with no lock and no copy, and it is
/// looked up again only on crossing into another song or when a tracklist or lyrics arrive.
#[derive(Debug, Default)]
pub struct Playing {
    of: Option<PathBuf>,
    segments: Option<Arc<[Segment]>>,
    index: usize,
    from: f64,
    to: f64,
    seen: u64,
    /// The playing song's own lyrics, moved to where it starts, once found.
    pub lyrics: Option<Arc<[Line]>>,
}

impl Playing {
    /// The song playing, when the file is a mix whose tracklist is known.
    pub fn segment(&self) -> Option<&Segment> {
        self.segments.as_ref()?.get(self.index)
    }

    /// Follows the deck's file and position; true when the song shown changed.
    pub fn follow(&mut self, path: Option<&Path>, secs: f64) -> bool {
        let news = NEWS.load(Ordering::Relaxed);
        if news == self.seen && self.of.as_deref() == path && secs >= self.from && secs < self.to {
            return false;
        }
        let before = (self.segment().cloned(), self.lyrics.is_some());
        if self.of.as_deref() != path {
            self.of = path.map(Path::to_owned);
        }
        self.seen = news;
        match path.and_then(|p| now(p, secs)) {
            Some((segments, i, lyrics)) => {
                self.from = f64::from(segments[i].start_s);
                self.to = segments.get(i + 1).map_or(f64::INFINITY, |n| f64::from(n.start_s));
                (self.segments, self.index, self.lyrics) = (Some(segments), i, lyrics);
            }
            None => {
                // Before a mix's first song, or no tracklist (yet): only news or a later song can change that.
                let first = path.and_then(segments).and_then(|s| s.first().map(|f| f64::from(f.start_s)));
                (self.from, self.to) = (f64::NEG_INFINITY, first.unwrap_or(f64::INFINITY));
                (self.segments, self.index, self.lyrics) = (None, 0, None);
            }
        }
        before != (self.segment().cloned(), self.lyrics.is_some())
    }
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
            NEWS.fetch_add(1, Ordering::Relaxed);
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
        let mut p = Playing::default();
        assert!(!p.follow(Some(Path::new("/nowhere/a.m4a")), 10.0));
        assert!(p.segment().is_none());
    }

    #[test]
    fn a_deck_looks_up_its_song_only_on_crossing() {
        let path = Path::new("/nowhere/mix-follow.m4a");
        let seg = |s: u32, t: &str| Segment { start_s: s, artist: String::new(), title: t.into() };
        know(path, vec![seg(5, "One"), seg(60, "Two"), seg(120, "Three")]);
        let mut p = Playing::default();
        assert!(!p.follow(Some(path), 1.0));
        assert!(p.segment().is_none());
        assert!(p.follow(Some(path), 6.0));
        assert_eq!(p.segment().unwrap().title, "One");
        // Inside the same song nothing is looked up: the lock is not taken while it is held elsewhere.
        let held = KNOWN.lock().unwrap();
        assert!(!p.follow(Some(path), 59.0));
        drop(held);
        assert!(p.follow(Some(path), 60.0));
        assert_eq!(p.segment().unwrap().title, "Two");
        assert!(p.follow(Some(path), 500.0));
        assert_eq!(p.segment().unwrap().title, "Three");
        assert!(p.follow(None, 500.0));
        assert!(p.segment().is_none());
    }
}
