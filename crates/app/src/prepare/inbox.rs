//! The Inbox: what each library song still needs before it goes in a set (a map, cues, a sure grid, words...),
//! and the fixes that need no ear. Facts read from the disk are read once per song on a worker and kept; the
//! rest is read from what the app already holds. No drawing here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use djsugar_engine::key::Key as MusicKey;
use djsugar_engine::phrases::PhraseKind;
use djsugar_engine::songmap::SongMap;

use super::map;
use crate::state::State;

/// What a song may still need, in the order the Inbox shows them: what blocks the most first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Issue {
    Missing,
    Unmapped,
    Grid,
    NoCues,
    Conflict,
    Untagged,
    Duplicate,
    NoLyrics,
}

pub const ISSUES: [Issue; 8] = [
    Issue::Missing,
    Issue::Unmapped,
    Issue::Grid,
    Issue::NoCues,
    Issue::Conflict,
    Issue::Untagged,
    Issue::Duplicate,
    Issue::NoLyrics,
];

impl Issue {
    pub fn bit(self) -> u8 {
        1 << self as u8
    }

    pub fn name(self) -> &'static str {
        match self {
            Issue::Missing => "File missing",
            Issue::Unmapped => "Not mapped",
            Issue::Grid => "Grid unconfirmed",
            Issue::NoCues => "No cues",
            Issue::Conflict => "Key or tempo disagree",
            Issue::Untagged => "Untagged",
            Issue::Duplicate => "Duplicate",
            Issue::NoLyrics => "No lyrics",
        }
    }

    /// Why it matters, in a line.
    pub fn why(self) -> &'static str {
        match self {
            Issue::Missing => "The library lists it, but the file is not there.",
            Issue::Unmapped => "No parts, joins or suggestions until it is mapped.",
            Issue::Grid => "The beats found are not sure; check by ear and confirm.",
            Issue::NoCues => "No hot cues yet; cues can be put on the map's parts.",
            Issue::Conflict => "The catalogue says another key or tempo than heard.",
            Issue::Untagged => "No artist, or a name that is a file's code.",
            Issue::Duplicate => "The same song is in the library more than once.",
            Issue::NoLyrics => "No words kept beside the file.",
        }
    }
}

/// What the disk says about a song.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts {
    pub there: bool,
    /// The analysed grid (tempo, first beat), and whether its beats are unsure.
    pub grid: Option<(f64, f64)>,
    pub unsure: bool,
    /// The share of the tracker's beats on the grid, NaN where not known; and whether the tempo moves.
    pub fit: f32,
    pub drifts: bool,
    pub lyrics: bool,
    /// The file's sample rate, which hot cues are counted in.
    pub rate: Option<u32>,
}

/// The grid-fit share under which beats count as unsure.
const SURE_FIT: f32 = 0.6;
/// The share over which Auto-fix keeps an unsure grid: most beats on it, the tempo steady.
pub const AUTO_FIT: f32 = 0.45;

impl Facts {
    /// The grid as `store::Saved` keeps it, the first beat in frames; None without a grid or a rate.
    pub fn saved_grid(&self) -> Option<(f64, f64)> {
        let (bpm, first) = self.grid?;
        Some((bpm, first * f64::from(self.rate?)))
    }

    /// Why the beats found cannot be kept without an ear; None when they can.
    pub fn grid_doubt(&self) -> Option<String> {
        if self.grid.is_none() {
            return Some("no beats found yet: load it once".into());
        }
        if self.drifts {
            return Some("its tempo moves, so the grid is checked by ear".into());
        }
        if self.fit.is_nan() {
            return Some("how well its beats fit was not kept: load it once".into());
        }
        (self.fit < AUTO_FIT).then(|| format!("only {:.0}% of its beats fall on the grid", self.fit * 100.0))
    }
}

struct Look {
    facts: Mutex<HashMap<PathBuf, Facts>>,
    queue: Mutex<VecDeque<PathBuf>>,
    wake: Condvar,
    started: AtomicBool,
    rev: AtomicU64,
}

fn look() -> &'static Look {
    static L: OnceLock<Look> = OnceLock::new();
    L.get_or_init(|| Look {
        facts: Mutex::new(HashMap::new()),
        queue: Mutex::new(VecDeque::new()),
        wake: Condvar::new(),
        started: AtomicBool::new(false),
        rev: AtomicU64::new(0),
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Goes up as facts come in, so what is counted from them is counted again.
pub fn rev() -> u64 {
    look().rev.load(Ordering::Relaxed)
}

pub fn facts(path: &Path) -> Option<Facts> {
    lock(&look().facts).get(path).copied()
}

/// Asks for the facts of the songs not yet read.
pub fn ask<'a>(paths: impl Iterator<Item = &'a Path>) {
    let l = look();
    {
        let (known, mut q) = (lock(&l.facts), lock(&l.queue));
        let waiting: HashSet<PathBuf> = q.iter().cloned().collect();
        q.extend(paths.filter(|p| !known.contains_key(*p) && !waiting.contains(*p)).map(Path::to_path_buf));
    }
    l.wake.notify_one();
    if !l.started.swap(true, Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("inbox-look".into()).spawn(reader);
    }
}

/// Reads a song's facts again, after a fix.
pub fn again(path: &Path) {
    lock(&look().facts).remove(path);
    ask(std::iter::once(path));
}

/// Puts a song's facts in, as the reader does.
#[cfg(test)]
pub fn put(path: &Path, f: Facts) {
    lock(&look().facts).insert(path.to_path_buf(), f);
    look().rev.fetch_add(1, Ordering::Relaxed);
}

fn read(path: &Path) -> Facts {
    let a = djsugar_engine::cache::load(path);
    let lrc = path.with_extension("lrc");
    Facts {
        there: path.is_file() || ["webm", "m4a", "aac"].iter().any(|e| path.with_extension(e).is_file()),
        grid: a.as_ref().filter(|a| a.bpm > 0.0).map(|a| (a.bpm, a.first_beat)),
        unsure: a.as_ref().is_none_or(|a| a.grid_unsure || a.grid_fit.is_nan() || a.grid_fit < SURE_FIT),
        fit: a.as_ref().map_or(f32::NAN, |a| a.grid_fit),
        drifts: a.as_ref().is_some_and(|a| a.grid.is_dynamic()),
        lyrics: lrc.is_file(),
        rate: sugar_decode::rate(path),
    }
}

fn reader() {
    djsugar_engine::background::lower_priority();
    let l = look();
    loop {
        let path = {
            let mut q = lock(&l.queue);
            loop {
                if let Some(x) = q.pop_front() {
                    break x;
                }
                q = l.wake.wait(q).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let began = std::time::Instant::now();
        let f = read(&path);
        lock(&l.facts).insert(path, f);
        l.rev.fetch_add(1, Ordering::Relaxed);
        // Each read unpacks a song's analysis: resting three times as long keeps it to a quarter of a core.
        std::thread::sleep(rest(began.elapsed(), 3, std::time::Duration::from_millis(4)));
    }
}

/// How long a background pass rests after work that took `took`: `times` as long, and at least `least`.
fn rest(took: std::time::Duration, times: u32, least: std::time::Duration) -> std::time::Duration {
    (took * times).max(least)
}

/// A song of the library and what it needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    /// Its place in the library.
    pub row: usize,
    pub issues: u8,
}

impl Need {
    pub fn has(self, i: Issue) -> bool {
        self.issues & i.bit() != 0
    }
}

/// Whether two tempos agree, an octave apart counting as agreeing.
pub(crate) fn tempos_agree(a: f64, b: f64) -> bool {
    [1.0, 2.0, 0.5].iter().any(|k| ((a * k) / b - 1.0).abs() < 0.03)
}

/// Whether a name looks like a file's code (a video id), not a title.
pub(crate) fn coded(title: &str) -> bool {
    let t = title.trim();
    t.is_empty()
        || t.len() == 11 && !t.contains(' ') && t.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

/// The catalogue's tempo and key of a song, where the catalogues were asked.
fn catalogue(s: &State, key: &str) -> Option<(f64, Option<MusicKey>)> {
    let m = crate::flow::perceive::profile(s, key)?.meta.as_ref()?;
    Some((m.bpm, MusicKey::parse(&m.key)))
}

/// What the catalogue and the map disagree on, as words; None when they agree or one is silent.
pub fn conflict(map: &SongMap, cat: Option<(f64, Option<MusicKey>)>) -> Option<String> {
    let (bpm, key) = cat?;
    let tempo = bpm > 0.0 && map.bpm > 0.0 && !tempos_agree(f64::from(map.bpm), bpm);
    let tone = key.zip(map.key).filter(|(a, b)| a != b);
    match (tempo, tone) {
        (false, None) => None,
        (true, None) => Some(format!("heard {:.1} BPM, the catalogue says {bpm:.1}", map.bpm)),
        (false, Some((c, h))) => Some(format!("heard {}, the catalogue says {}", h.wheel(), c.wheel())),
        (true, Some((c, h))) => {
            Some(format!("heard {} at {:.1} BPM, the catalogue says {} at {bpm:.1}", h.wheel(), map.bpm, c.wheel()))
        }
    }
}

/// Every library song that needs something, less what the DJ marked fine.
pub(crate) fn needs(s: &State, fine: &Fine) -> Vec<Need> {
    let mut named: HashMap<String, usize> = HashMap::new();
    for e in &s.entries {
        if e.path().is_some() && !e.artist.trim().is_empty() {
            *named.entry(crate::library::fold(&format!("{}\u{1}{}", e.artist, e.title))).or_default() += 1;
        }
    }
    let mut out = Vec::new();
    for (row, e) in s.entries.iter().enumerate() {
        let Some(path) = e.path() else { continue };
        let key = path.to_string_lossy();
        let f = facts(path);
        let m = map::get(path);
        let saved = s.store.get(&key).unwrap_or_default();
        let mut issues = 0u8;
        let mut put = |i: Issue, on: bool| {
            if on {
                issues |= i.bit();
            }
        };
        let missing = f.is_some_and(|f| !f.there);
        put(Issue::Missing, missing);
        put(Issue::Unmapped, !missing && m.is_none());
        put(Issue::Grid, !missing && !saved.locked && f.is_some_and(|f| f.unsure));
        put(Issue::NoCues, !missing && saved.cues.iter().all(Option::is_none));
        let cat = catalogue(s, &key);
        put(Issue::Conflict, saved.key.is_none() && m.as_ref().is_some_and(|m| conflict(m, cat).is_some()));
        put(Issue::Untagged, e.artist.trim().is_empty() || coded(&e.title));
        let dup = !e.artist.trim().is_empty()
            && named.get(&crate::library::fold(&format!("{}\u{1}{}", e.artist, e.title))).is_some_and(|&n| n > 1);
        put(Issue::Duplicate, dup);
        put(Issue::NoLyrics, !missing && f.is_some_and(|f| !f.lyrics));
        let issues = issues & !fine.of(&key);
        if issues != 0 {
            out.push(Need { row, issues });
        }
    }
    out
}

/// Songs the DJ looked at and found fine, by issue: kept so they leave the Inbox for good.
#[derive(Debug, Default)]
pub struct Fine {
    marks: HashMap<String, u8>,
    pub rev: u64,
}

fn fine_file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("inbox-fine.tsv"))
}

impl Fine {
    pub fn load() -> Self {
        let text = fine_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let marks = text
            .lines()
            .filter_map(|l| l.rsplit_once('\t'))
            .filter_map(|(k, v)| Some((k.to_string(), v.parse().ok()?)))
            .collect();
        Self { marks, rev: 0 }
    }

    pub fn of(&self, key: &str) -> u8 {
        self.marks.get(key).copied().unwrap_or(0)
    }

    pub fn mark(&mut self, key: &str, i: Issue) {
        *self.marks.entry(key.to_string()).or_default() |= i.bit();
        self.save();
    }

    pub fn unmark(&mut self, key: &str, i: Issue) {
        if let Some(m) = self.marks.get_mut(key) {
            *m &= !i.bit();
        }
        self.marks.retain(|_, m| *m != 0);
        self.save();
    }

    fn save(&mut self) {
        self.rev += 1;
        let text: String = self.marks.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect();
        if let Some(f) = fine_file() {
            let _ = std::fs::write(f, text);
        }
    }
}

/// Hot cues on a map's parts, in frames at `rate`: the first downbeat, then each part where its kind changes,
/// eight at most. None for a guessed map, which has no parts.
pub fn cues_of(m: &SongMap, rate: f64) -> Option<[Option<f64>; 8]> {
    if m.guessed || m.sections.is_empty() {
        return None;
    }
    let mut at = vec![m.downbeat.max(0.0)];
    let mut last: Option<PhraseKind> = None;
    for sec in &m.sections {
        if last != Some(sec.kind) && (sec.start - at[at.len() - 1]).abs() > 1.0 {
            at.push(sec.start);
        }
        last = Some(sec.kind);
    }
    let mut cues = [None; 8];
    for (c, t) in cues.iter_mut().zip(at) {
        *c = Some((t * rate).round());
    }
    Some(cues)
}

/// Words looked for online, one song at a time behind the map pass.
pub mod words {
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// File, artist, title, seconds.
    type Ask = (PathBuf, String, String, f64);
    static QUEUE: Mutex<VecDeque<Ask>> = Mutex::new(VecDeque::new());
    static RUNNING: AtomicBool = AtomicBool::new(false);
    /// What each look came back with: the file, whether words were found, and the name the sites know it by.
    pub type Told = (PathBuf, bool, Option<(String, String)>);
    static TOLD: Mutex<Vec<Told>> = Mutex::new(Vec::new());

    /// What the looks came back with since last asked.
    pub fn told() -> Vec<Told> {
        std::mem::take(&mut *TOLD.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    pub fn waiting() -> usize {
        QUEUE.lock().map_or(0, |q| q.len()) + usize::from(RUNNING.load(Ordering::Relaxed))
    }

    pub fn ask(path: PathBuf, artist: &str, title: &str, seconds: f64) {
        let mut q = QUEUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if q.iter().any(|x| x.0 == path) {
            return;
        }
        q.push_back((path, artist.into(), title.into(), seconds));
        drop(q);
        if cfg!(test) || RUNNING.swap(true, Ordering::Relaxed) {
            return;
        }
        let _ = std::thread::Builder::new().name("inbox-words".into()).spawn(|| {
            djsugar_engine::background::lower_priority();
            loop {
                let next = QUEUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop_front();
                let Some((path, artist, title, secs)) = next else { break };
                let began = std::time::Instant::now();
                let (found, named) = crate::lyrics::find_named(&path, &artist, &title, secs, true);
                let got = !found.lines.is_empty();
                crate::log::note(&format!(
                    "inbox: words for {} {}",
                    path.display(),
                    if got { "kept" } else { "not found" }
                ));
                super::again(&path);
                let named = named.map(|song| crate::lyrics::known(&artist, &title, Some(song)));
                TOLD.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((path, got, named));
                // Each look asks many sites: a long rest between songs so a big library is not looked up all at once.
                std::thread::sleep(super::rest(began.elapsed(), 4, std::time::Duration::from_secs(20)));
            }
            RUNNING.store(false, Ordering::Relaxed);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempos_an_octave_apart_agree_and_a_third_off_does_not() {
        assert!(tempos_agree(128.0, 128.5) && tempos_agree(64.0, 128.0) && tempos_agree(174.0, 87.0));
        assert!(!tempos_agree(128.0, 96.0) && !tempos_agree(120.0, 126.0));
    }

    #[test]
    fn a_background_pass_rests_longer_than_it_works() {
        use std::time::Duration;
        assert_eq!(rest(Duration::from_millis(10), 3, Duration::from_millis(4)), Duration::from_millis(30));
        assert_eq!(rest(Duration::ZERO, 3, Duration::from_millis(4)), Duration::from_millis(4));
    }

    #[test]
    fn a_video_code_is_no_title() {
        assert!(coded("dQw4w9WgXcQ") && coded("  "));
        assert!(!coded("Never Gonna") && !coded("Strobe"));
    }

    #[test]
    fn the_catalogue_disagreeing_is_told_in_words() {
        let mut m = SongMap::guess(128.0, MusicKey::parse("Am"), 200.0);
        assert_eq!(conflict(&m, None), None);
        assert_eq!(conflict(&m, Some((64.0, MusicKey::parse("Am")))), None, "an octave and the same key agree");
        let said = conflict(&m, Some((100.0, MusicKey::parse("C")))).unwrap();
        assert!(said.contains("BPM") && said.contains("catalogue"), "{said}");
        m.bpm = 0.0;
        assert!(conflict(&m, Some((100.0, None))).is_none(), "no tempo heard: nothing to disagree on");
    }

    #[test]
    fn cues_go_on_the_first_beat_and_each_change_of_part() {
        let m = crate::sugar::prepare::made_map(3);
        let cues = cues_of(&m, 44_100.0).unwrap();
        assert_eq!(cues[0], Some((m.downbeat * 44_100.0).round()));
        let set: Vec<f64> = cues.iter().flatten().copied().collect();
        assert!(set.len() >= 2 && set.windows(2).all(|w| w[0] < w[1]), "{set:?}");
        assert!(cues_of(&SongMap::guess(120.0, None, 200.0), 44_100.0).is_none(), "a guessed map has no parts");
    }

    #[test]
    fn the_inbox_sorts_a_library_by_what_each_song_needs() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.entries.clear();
        let paths: Vec<PathBuf> = (0..4).map(|i| PathBuf::from(format!("/nowhere/inbox{i}.mp3"))).collect();
        let names = [("A", "One"), ("A", "One"), ("", "Two"), ("B", "dQw4w9WgXcQ")];
        for (p, (a, t)) in paths.iter().zip(names) {
            s.entries.push(crate::library::file(p.clone(), t, a, "Music"));
        }
        map::put(&paths[0], crate::sugar::prepare::made_map(1));
        put(
            &paths[0],
            Facts {
                there: true,
                grid: Some((100.0, 0.1)),
                unsure: true,
                lyrics: true,
                rate: Some(44_100),
                ..Facts::default()
            },
        );
        put(&paths[1], Facts { there: false, ..Facts::default() });
        put(&paths[2], Facts { there: true, unsure: false, lyrics: false, ..Facts::default() });
        let mut fine = Fine::default();
        let got = needs(&s, &fine);
        let of = |k: usize| got.iter().find(|n| n.row == k).copied().unwrap();
        assert!(of(0).has(Issue::Grid) && of(0).has(Issue::NoCues) && of(0).has(Issue::Duplicate));
        assert!(!of(0).has(Issue::Unmapped) && !of(0).has(Issue::NoLyrics));
        assert!(of(1).has(Issue::Missing) && !of(1).has(Issue::Unmapped), "a missing file is only missing");
        assert!(of(2).has(Issue::Untagged) && of(2).has(Issue::Unmapped) && of(2).has(Issue::NoLyrics));
        assert!(of(3).has(Issue::Untagged), "a code for a title");
        fine.mark(&paths[0].to_string_lossy(), Issue::Grid);
        assert!(!needs(&s, &fine).iter().any(|n| n.row == 0 && n.has(Issue::Grid)), "marked fine: gone");
    }
}
