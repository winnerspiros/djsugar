//! Mixes and DJ sets: the songs in one long video, as its own tracklist names them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use djsugar_engine::Audio;
use djsugar_engine::lyrics::Line;
use sugar_analysis::Grid;
use sugar_net::youtube::{Segment, segment_at};

/// A mix's songs and, for those asked, their lyrics already moved to where each starts.
struct Mix {
    segments: Arc<[Segment]>,
    lyrics: Vec<Option<Arc<[Line]>>>,
    asked: Vec<bool>,
    /// Each song's own beat grid, in frames of the whole file, once its tempo was found.
    grids: Vec<Option<Grid>>,
    /// Whether its tempos are being found or were.
    timed: bool,
}

/// A song's own lyrics, moved to where it starts in the mix, once found.
type Lyrics = Option<Arc<[Line]>>;

/// A mix's songs, the one playing, its lyrics and its beat grid.
type Now = (Arc<[Segment]>, usize, Lyrics, Option<Grid>);

type Known = HashMap<PathBuf, Option<Mix>>;

/// Each file's tracklist once asked; None while asking or when the video has none.
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

/// Counts tracklists and lyrics arrived, so a deck looks again only when something new is known.
static NEWS: AtomicU64 = AtomicU64::new(0);

/// The sound of each file a deck loaded, held weakly: the engine keeps it while the deck has the song.
static SOUNDS: Mutex<Option<HashMap<PathBuf, Weak<Audio>>>> = Mutex::new(None);

/// How much of each song its tempo is found from: enough for a steady tempo, and a mix of hours copies little.
const LISTEN_S: usize = 60;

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
            let mix = Mix::new(s, false);
            known.get_or_insert_with(HashMap::new).insert(path.clone(), Some(mix));
            drop(known);
            NEWS.fetch_add(1, Ordering::Relaxed);
            time(&path);
        }
        Ok(None) => {}
        Err(e) => crate::log::note(&format!("mix {id}: the tracklist could not be asked: {e}")),
    });
}

/// Gives a file a tracklist as if asked, for pictures of a mix.
#[cfg(test)]
pub fn know(path: &Path, segments: Vec<Segment>) {
    let mix = Mix::new(segments, true);
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(path.to_owned(), Some(mix));
    NEWS.fetch_add(1, Ordering::Relaxed);
}

impl Mix {
    fn new(segments: Vec<Segment>, asked: bool) -> Self {
        let n = segments.len();
        Self {
            segments: segments.into(),
            lyrics: vec![None; n],
            asked: vec![asked; n],
            grids: vec![None; n],
            timed: false,
        }
    }
}

/// Notes the sound a deck loaded for `path`, so a mix's tempo can be found per song once its tracklist is known.
pub fn hear(path: &Path, sound: &Arc<Audio>) {
    SOUNDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(path.to_owned(), Arc::downgrade(sound));
    time(path);
}

/// Finds, once, off the screen's thread, the tempo of each song of a mix whose tracklist and sound are both at
/// hand. It waits for the first song to settle and runs at low priority, off the audio's cores.
fn time(path: &Path) {
    let sounds = SOUNDS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(sound) = sounds.as_ref().and_then(|s| s.get(path)).and_then(Weak::upgrade) else { return };
    drop(sounds);
    let segments = {
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let Some(Some(mix)) = known.as_mut().and_then(|k| k.get_mut(path)) else { return };
        if std::mem::replace(&mut mix.timed, true) {
            return;
        }
        mix.segments.clone()
    };
    let id = crate::lyrics::video(path).unwrap_or("?").to_owned();
    let path = path.to_owned();
    std::thread::spawn(move || {
        use djsugar_engine::background as bg;
        bg::lower_priority();
        bg::wait_for_first_song(&format!("mix {id}: tempo per segment"));
        let _turn = bg::turn(bg::Work::Beats);
        let began = std::time::Instant::now();
        let grids = tempos(&sound, &segments);
        drop(sound);
        let bpms: Vec<String> =
            grids.iter().map(|g| g.map_or_else(|| "none".to_owned(), |g| format!("{:.1}", g.bpm))).collect();
        let ms = began.elapsed().as_millis();
        crate::log::note(&format!("mix {id}: tempo per segment: {} BPM in {ms} ms", bpms.join(", ")));
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(Some(mix)) = known.as_mut().and_then(|m| m.get_mut(&path)) {
            mix.grids = grids;
            NEWS.fetch_add(1, Ordering::Relaxed);
        }
    });
}

/// Each song's beat grid, its first beat counted in frames of the whole file. A song's first seconds blend
/// with the one before, so its tempo is taken a little way in.
pub fn tempos(sound: &Audio, segments: &[Segment]) -> Vec<Option<Grid>> {
    let rate = sound.sample_rate as usize;
    let len = sound.len();
    let at = |s: &Segment| (s.start_s as usize * rate).min(len);
    let mut frames = Vec::new();
    segments
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (start, end) = (at(s), segments.get(i + 1).map_or(len, at));
            let from = start + (end.saturating_sub(start) / 8).min(rate * 15);
            let to = end.min(from + rate * LISTEN_S);
            if to <= from {
                return None;
            }
            frames.clear();
            frames.extend((from..to).map(|f| sound.frame(f)));
            let g = sugar_analysis::grid(sound.sample_rate, &frames)?;
            Some(Grid { bpm: g.bpm, first_beat: from as f64 + g.first_beat })
        })
        .collect()
}

/// A file's tracklist, when known: shared, so a painter takes it without copying.
pub fn segments(path: &Path) -> Option<Arc<[Segment]>> {
    let known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    known.as_ref()?.get(path)?.as_ref().map(|m| m.segments.clone())
}

/// The song of a mix playing `secs` into the file, when its tracklist is known, with its lyrics once found.
/// Lyrics are asked for only for the song playing and the next one, each once.
fn now(path: &Path, secs: f64) -> Option<Now> {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let mix = known.as_mut()?.get_mut(path)?.as_mut()?;
    let i = segment_at(&mix.segments, secs)?;
    for k in i..(i + 2).min(mix.segments.len()) {
        if !std::mem::replace(&mut mix.asked[k], true) {
            ask_lyrics(path.to_owned(), mix.segments.clone(), k);
        }
    }
    Some((mix.segments.clone(), i, mix.lyrics[i].clone(), mix.grids[i]))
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
    /// The playing song's own beat grid, once found, and the one the deck was last given.
    grid: Option<Grid>,
    given: Option<Grid>,
}

impl Playing {
    /// The song playing, when the file is a mix whose tracklist is known.
    pub fn segment(&self) -> Option<&Segment> {
        self.segments.as_ref()?.get(self.index)
    }

    /// The playing song's beat grid when the deck has not been given it yet: on crossing into another song, or
    /// when the tempos arrive.
    pub fn new_grid(&mut self) -> Option<Grid> {
        let g = self.grid?;
        (self.given != Some(g)).then(|| {
            self.given = Some(g);
            g
        })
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
            self.given = None;
        }
        self.seen = news;
        match path.and_then(|p| now(p, secs)) {
            Some((segments, i, lyrics, grid)) => {
                self.grid = grid;
                self.from = f64::from(segments[i].start_s);
                self.to = segments.get(i + 1).map_or(f64::INFINITY, |n| f64::from(n.start_s));
                (self.segments, self.index, self.lyrics) = (Some(segments), i, lyrics);
            }
            None => {
                // Before a mix's first song, or no tracklist (yet): only news or a later song can change that.
                let first = path.and_then(segments).and_then(|s| s.first().map(|f| f64::from(f.start_s)));
                (self.from, self.to) = (f64::NEG_INFINITY, first.unwrap_or(f64::INFINITY));
                (self.segments, self.index, self.lyrics, self.grid) = (None, 0, None, None);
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
pub mod tests {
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

    /// Clicks at `bpm` for `secs` seconds at 48 kHz, the first on frame `phase`.
    pub fn clicks(bpm: f64, secs: usize, phase: usize) -> Vec<[f32; 2]> {
        let beat = 60.0 * 48_000.0 / bpm;
        (0..48_000 * secs)
            .map(|i| {
                let into = (i as f64 - phase as f64).rem_euclid(beat);
                let v = if i >= phase && into < 480.0 {
                    (1.0 - into / 480.0) as f32 * ((i as f32) * 0.9).sin()
                } else {
                    0.0
                };
                [v, v]
            })
            .collect()
    }

    #[test]
    fn each_song_of_a_mix_gets_its_own_tempo() {
        let mut frames = clicks(120.0, 30, 0);
        frames.extend(clicks(128.0, 30, 1000));
        let sound = Audio::from_frames(48_000, frames);
        let seg = |s: u32, t: &str| Segment { start_s: s, artist: String::new(), title: t.into() };
        let grids = tempos(&sound, &[seg(0, "One"), seg(30, "Two")]);
        assert_eq!(grids.len(), 2);
        let bpm = |i: usize| grids[i].map(|g| g.bpm).unwrap_or_default();
        assert!((bpm(0) - 120.0).abs() < 0.6, "the first song is at 120, found {}", bpm(0));
        assert!((bpm(1) - 128.0).abs() < 0.6, "the second song is at 128, found {}", bpm(1));
        let g = grids[1].unwrap();
        let beat = g.beat_frames(48_000);
        let off = (g.first_beat - (48_000.0 * 30.0 + 1000.0)).rem_euclid(beat);
        assert!(off.min(beat - off) < 1200.0, "the second song's beats fall on its clicks, {off} frames off");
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
