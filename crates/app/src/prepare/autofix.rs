//! Auto-fix: what the Inbox can settle with no ear, worked out on a worker that gives way to the heat, and why
//! the rest still needs one. Nothing here changes a store: the Inbox applies what is planned, and can undo it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use djsugar_engine::key::Key as MusicKey;
use djsugar_engine::songmap::SongMap;

use super::inbox::{Facts, Issue, coded, tempos_agree};
use crate::store::Saved;

/// A song as the planner sees it, read on the screen's thread.
#[derive(Clone, Debug)]
pub struct Song {
    pub key: String,
    pub path: PathBuf,
    pub artist: String,
    pub title: String,
    pub issues: u8,
    pub saved: Saved,
    pub map: Option<Arc<SongMap>>,
    pub facts: Option<Facts>,
    /// The catalogues' tempo and key, year and first genre.
    pub cat: Option<(f64, Option<MusicKey>)>,
    pub year: u16,
    pub genre: String,
    pub plays: u32,
}

impl Song {
    fn has(&self, i: Issue) -> bool {
        self.issues & i.bit() != 0
    }

    fn named(&self) -> String {
        if self.artist.is_empty() { self.title.clone() } else { format!("{} - {}", self.artist, self.title) }
    }
}

/// A song's name and what else its tags tell, as the library keeps it over its file's name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Name {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub year: String,
    pub genre: String,
    pub bpm: f64,
    pub key: String,
}

/// What a fix does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Saved marks: a grid kept and locked, a key, cues.
    Save(Saved),
    /// What was heard is kept, the catalogue's word let go.
    Accept,
    /// The name, `true` where it writes over one the song had.
    Name(Name, bool),
    /// The file is found here.
    Relink(PathBuf),
    /// This copy is kept, the others (by key) go to the duplicates bin, their marks and plays merged in.
    Keep(Vec<String>),
    Map,
    /// Looked for online: its words, and its name where it has none.
    Ask,
}

/// One song's fix for one issue, or why it needs the ear.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub key: String,
    pub issue: Issue,
    pub act: Result<Act, String>,
    /// What it does, in words, for the preview and the results.
    pub said: String,
}

impl Fix {
    /// Whether it changes what cannot be got back by looking again: a copy binned, names written over.
    pub fn bold(&self) -> bool {
        matches!(self.act, Ok(Act::Keep(_) | Act::Name(_, true)))
    }
}

fn ear(key: &str, issue: Issue, why: impl Into<String>) -> Fix {
    Fix { key: key.into(), issue, act: Err(why.into()), said: String::new() }
}

fn fix(key: &str, issue: Issue, act: Act, said: impl Into<String>) -> Fix {
    Fix { key: key.into(), issue, act: Ok(act), said: said.into() }
}

/// How far a plan has come: songs done of all.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub all: AtomicUsize,
}

/// Rests the worker while the phone is hot or a mix is under way, and as long again as it worked off a charger.
fn pace(began: std::time::Instant) {
    use djsugar_engine::background as bg;
    while !cfg!(test) && (bg::held_for_heat() || bg::mix_under_way()) {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    if !cfg!(test) && !bg::charging() {
        std::thread::sleep(began.elapsed());
    }
}

/// Plans the fixes for `songs`, looking for missing files in `roots`.
pub fn plan(songs: &[Song], roots: &[PathBuf], progress: &Progress) -> Vec<Fix> {
    progress.all.store(songs.len(), Ordering::Relaxed);
    let mut out = Vec::new();
    let lost: Vec<&Song> = songs.iter().filter(|s| s.has(Issue::Missing)).collect();
    if !lost.is_empty() {
        let found = files_named(roots, lost.iter().map(|s| stem(&s.path)).collect());
        out.extend(lost.iter().map(|s| relink(s, found.get(&stem(&s.path)).map_or(&[][..], Vec::as_slice))));
    }
    let twins: Vec<&Song> = songs.iter().filter(|s| s.has(Issue::Duplicate)).collect();
    out.extend(duplicates(&twins));
    for s in songs {
        let began = std::time::Instant::now();
        out.extend(one(s));
        progress.done.fetch_add(1, Ordering::Relaxed);
        pace(began);
    }
    out
}

/// The fixes of one song that need nothing of the others.
fn one(s: &Song) -> Vec<Fix> {
    let mut out = Vec::new();
    let k = s.key.as_str();
    let f = s.facts.unwrap_or_default();
    if s.has(Issue::Unmapped) {
        out.push(fix(k, Issue::Unmapped, Act::Map, "mapped now, past the holds"));
    }
    if s.has(Issue::Grid) {
        out.push(grid(s, &f));
    }
    if s.has(Issue::NoCues) {
        out.push(match (s.map.as_deref(), f.rate) {
            (None, _) => ear(k, Issue::NoCues, "waits for its map; Auto-fix puts cues on once it is made"),
            (Some(_), None) => ear(k, Issue::NoCues, "its sample rate could not be read"),
            (Some(m), Some(rate)) => match super::inbox::cues_of(m, f64::from(rate)) {
                Some(cues) => {
                    let n = cues.iter().flatten().count();
                    fix(k, Issue::NoCues, Act::Save(Saved { cues, ends: [None; 8], ..s.saved }), format!("{n} cues"))
                }
                None => ear(k, Issue::NoCues, "its map is a guess with no parts yet"),
            },
        });
    }
    if s.has(Issue::Conflict) {
        out.push(conflict(s, &f));
    }
    if s.has(Issue::Untagged) {
        out.push(untagged(s, djsugar_engine::tags::read(&s.path).unwrap_or_default()));
    }
    if s.has(Issue::NoLyrics) {
        out.push(fix(k, Issue::NoLyrics, Act::Ask, "looked for online"));
    }
    out
}

fn grid(s: &Song, f: &Facts) -> Fix {
    if let Some(why) = f.grid_doubt() {
        return ear(&s.key, Issue::Grid, why);
    }
    let Some(g) = f.saved_grid() else { return ear(&s.key, Issue::Grid, "its sample rate could not be read") };
    if let Some(m) = s.map.as_deref().filter(|m| !m.guessed && m.bpm > 0.0)
        && !tempos_agree(f64::from(m.bpm), g.0)
    {
        return ear(&s.key, Issue::Grid, format!("its beats say {:.1} BPM, its map {:.1}", g.0, m.bpm));
    }
    let said = format!("kept at {:.1} BPM and locked, {:.0}% of its beats on it", g.0, f.fit * 100.0);
    fix(&s.key, Issue::Grid, Act::Save(Saved { grid: Some(g), locked: true, ..s.saved }), said)
}

fn conflict(s: &Song, f: &Facts) -> Fix {
    let Some(m) = s.map.as_deref() else { return ear(&s.key, Issue::Conflict, "not mapped yet") };
    if m.guessed {
        return ear(&s.key, Issue::Conflict, "its map is a guess, not heard yet");
    }
    if let Some(why) = f.grid_doubt() {
        return ear(&s.key, Issue::Conflict, format!("what was heard is not sure: {why}"));
    }
    let told = s.cat.and_then(|c| c.1).map(|k| format!(", the catalogue's {} kept to undo", k.wheel()));
    match m.key {
        Some(k) => {
            let tone = sugar_analysis::Key { tonic: k.tonic, minor: k.minor };
            let said = format!("the heard {} at {:.1} BPM kept{}", k.wheel(), m.bpm, told.unwrap_or_default());
            fix(&s.key, Issue::Conflict, Act::Save(Saved { key: Some(tone), ..s.saved }), said)
        }
        None => fix(&s.key, Issue::Conflict, Act::Accept, format!("the heard {:.1} BPM kept", m.bpm)),
    }
}

fn untagged(s: &Song, tags: djsugar_engine::tags::TagFields) -> Fix {
    let pick = |a: &str, b: &str| if a.trim().is_empty() { b.trim().to_string() } else { a.trim().to_string() };
    let artist = pick(&tags.artist, &s.artist);
    let title = [tags.title.trim(), s.title.trim()].into_iter().find(|t| !coded(t)).unwrap_or_default().to_string();
    let m = s.map.as_deref();
    let name = Name {
        album: tags.album.trim().into(),
        year: pick(&tags.year, &if s.year > 0 { s.year.to_string() } else { String::new() }),
        genre: pick(&tags.genre, &s.genre),
        bpm: m.map_or(0.0, |m| f64::from(m.bpm)),
        key: m.and_then(|m| m.key).map(|k| k.wheel().to_string()).unwrap_or_default(),
        artist,
        title,
    };
    if name.artist.is_empty() || name.title.is_empty() {
        return fix(&s.key, Issue::Untagged, Act::Ask, "nothing in its tags or its name: looked for online");
    }
    let over = (!s.artist.is_empty() && s.artist != name.artist) || (!coded(&s.title) && s.title != name.title);
    let said = format!("\"{}\" becomes \"{} - {}\"", s.named(), name.artist, name.title);
    fix(&s.key, Issue::Untagged, Act::Name(name, over), said)
}

/// A file's name without its ending, lower case: what a moved file is looked for by.
fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Every sound file under `roots` whose name is one of `wanted`.
fn files_named(roots: &[PathBuf], wanted: std::collections::HashSet<String>) -> HashMap<String, Vec<PathBuf>> {
    let mut out: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut stack = roots.to_vec();
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            match e.file_type() {
                Ok(t) if t.is_dir() && !hidden => stack.push(p),
                Ok(t) if t.is_file() && crate::library::is_audio(&p) && wanted.contains(&stem(&p)) => {
                    out.entry(stem(&p)).or_default().push(p);
                }
                _ => {}
            }
        }
    }
    out
}

/// A missing song's file among those of its name: the one of the same size and time as when it was analysed,
/// else the only one, else the one as long as its map.
fn relink(s: &Song, found: &[PathBuf]) -> Fix {
    let k = s.key.as_str();
    let is =
        |p: &Path, why: &str| fix(k, Issue::Missing, Act::Relink(p.into()), format!("found at {}: {why}", p.display()));
    let same: Vec<&PathBuf> = found.iter().filter(|p| djsugar_engine::cache::same_file(&s.path, p)).collect();
    if let [p] = same[..] {
        return is(p, "the same size and time as when analysed");
    }
    match found {
        [] => return ear(k, Issue::Missing, "no file of its name in the music folders"),
        [p] => return is(p, "the only file of its name"),
        _ => {}
    }
    let secs = s.map.as_deref().map(|m| m.duration).filter(|d| *d > 0.0);
    let long: Vec<&PathBuf> = found
        .iter()
        .filter(|p| secs.zip(djsugar_engine::tags::seconds(p)).is_some_and(|(a, b)| (a - b).abs() < 1.0))
        .collect();
    match long[..] {
        [p] => is(p, "the one of its name as long as it"),
        _ => ear(k, Issue::Missing, format!("{} files have its name; which is it", found.len())),
    }
}

/// A file's sound as one number: FNV-1a over every byte, so two copies of one file are one.
fn hash(p: &Path) -> Option<u64> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let (mut h, mut buf) = (0xcbf2_9ce4_8422_2325_u64, vec![0u8; 1 << 16]);
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return Some(h);
        }
        for b in &buf[..n] {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// How good a copy is to keep: lossless first, then its bitrate, cues, plays and size.
fn worth(s: &Song) -> (bool, u32, usize, u32, u64) {
    let info = djsugar_engine::tags::file_info(&s.path);
    let lossless = ["FLAC", "WAV", "AIF", "AIFF"].contains(&info.format.as_str());
    (lossless, info.bitrate.unwrap_or(0), s.saved.cues.iter().flatten().count(), s.plays, info.size)
}

/// Copies of one song: the same bytes, or as long to a tenth of a second. The best of each kept, the rest binned.
fn duplicates(songs: &[&Song]) -> Vec<Fix> {
    let mut by_name: HashMap<String, Vec<&Song>> = HashMap::new();
    for s in songs {
        by_name.entry(crate::library::fold(&format!("{}\u{1}{}", s.artist, s.title))).or_default().push(s);
    }
    let mut out = Vec::new();
    for group in by_name.into_values() {
        let read: Vec<(&Song, Option<u64>, Option<f64>)> = group
            .into_iter()
            .filter(|s| s.path.is_file())
            .map(|s| (s, hash(&s.path), djsugar_engine::tags::seconds(&s.path)))
            .collect();
        let mut done = vec![false; read.len()];
        for a in 0..read.len() {
            if done[a] {
                continue;
            }
            let same = |b: usize| {
                read[a].1.is_some() && read[a].1 == read[b].1
                    || read[a].2.zip(read[b].2).is_some_and(|(x, y)| (x - y).abs() < 0.1)
            };
            let copies: Vec<usize> = (a..read.len()).filter(|&b| !done[b] && same(b)).collect();
            copies.iter().for_each(|&b| done[b] = true);
            if copies.len() < 2 {
                let long = read[a].2.map_or_else(|| "its length unknown".into(), |x| format!("{x:.0} s long"));
                out.push(ear(&read[a].0.key, Issue::Duplicate, format!("another recording of the name, {long}")));
                continue;
            }
            let best = *copies.iter().max_by_key(|&&b| worth(read[b].0)).unwrap_or(&a);
            let others: Vec<String> = copies.iter().filter(|&&b| b != best).map(|&b| read[b].0.key.clone()).collect();
            let said =
                format!("{} kept, {} more moved to the duplicates bin", read[best].0.path.display(), others.len());
            out.push(fix(&read[best].0.key, Issue::Duplicate, Act::Keep(others), said));
        }
    }
    out
}

/// What a run looks like from the screen: working, or what it planned.
#[derive(Debug, Default)]
pub struct Run {
    pub progress: Arc<Progress>,
    done: Arc<Mutex<Option<Vec<Fix>>>>,
}

impl Run {
    /// Plans on a worker at low priority.
    pub fn start(songs: Vec<Song>, roots: Vec<PathBuf>) -> Self {
        let run = Self::default();
        let (progress, done) = (run.progress.clone(), run.done.clone());
        let work = move || {
            djsugar_engine::background::lower_priority();
            let fixes = plan(&songs, &roots, &progress);
            *done.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fixes);
        };
        if cfg!(test) {
            work();
        } else {
            let _ = std::thread::Builder::new().name("inbox-autofix".into()).spawn(work);
        }
        run
    }

    /// The plan, once made.
    pub fn take(&self) -> Option<Vec<Fix>> {
        self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }
}

/// Names the library keeps over what files are called, one line a song in `names.tsv` beside the other stores.
#[derive(Debug, Default, PartialEq)]
pub struct Names(pub HashMap<String, Name>);

const NAMES: &str = "names.tsv";

impl Names {
    pub fn load() -> Self {
        let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join(NAMES)).ok()).unwrap_or_default();
        let read = |l: &str| {
            let f: Vec<&str> = l.split('\t').collect();
            let [key, artist, title, album, year, genre, bpm, tone] = f[..] else { return None };
            let s = String::from;
            let name = Name {
                artist: s(artist),
                title: s(title),
                album: s(album),
                year: s(year),
                genre: s(genre),
                bpm: bpm.parse().unwrap_or(0.0),
                key: s(tone),
            };
            Some((s(key), name))
        };
        Self(text.lines().filter_map(read).collect())
    }

    pub fn save(&self) {
        let Some(d) = crate::store::dir() else { return };
        let clean = |s: &str| s.replace(['\t', '\n'], " ");
        let mut keys: Vec<&String> = self.0.keys().collect();
        keys.sort();
        let text: String = keys
            .into_iter()
            .map(|k| {
                let n = &self.0[k];
                let f = [&n.artist, &n.title, &n.album, &n.year, &n.genre].map(|x| clean(x)).join("\t");
                format!("{}\t{f}\t{}\t{}\n", clean(k), n.bpm, clean(&n.key))
            })
            .collect();
        let _ = std::fs::create_dir_all(&d);
        let tmp = d.join("names.tsv.new");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, d.join(NAMES));
        }
    }

    /// Gives the library's songs the names kept for them.
    pub fn apply(&self, entries: &mut [crate::library::Entry]) {
        if self.0.is_empty() {
            return;
        }
        for e in entries.iter_mut() {
            let Some(p) = e.path() else { continue };
            if let Some(n) = self.0.get(&*p.to_string_lossy()) {
                *e = crate::library::file(p.to_path_buf(), &n.title, &n.artist, &e.folder);
            }
        }
    }
}

/// Writes a found name into the file's own tags, off the screen's thread.
pub fn write_into_file(path: &Path, n: &Name) {
    let (path, n) = (path.to_path_buf(), n.clone());
    let work = move || {
        let mut f = djsugar_engine::tags::read(&path).unwrap_or_default();
        for (to, from) in [
            (&mut f.artist, &n.artist),
            (&mut f.title, &n.title),
            (&mut f.album, &n.album),
            (&mut f.year, &n.year),
            (&mut f.genre, &n.genre),
            (&mut f.key, &n.key),
        ] {
            if !from.is_empty() {
                to.clone_from(from);
            }
        }
        if n.bpm > 0.0 {
            f.bpm = (n.bpm * 100.0).round() / 100.0;
        }
        if let Err(e) = djsugar_engine::tags::write(&path, &f) {
            crate::log::note(&format!("auto-fix: tags not written into {}: {e}", path.display()));
        }
    };
    if cfg!(test) {
        work();
    } else {
        let _ = std::thread::spawn(work);
    }
}

/// The duplicates bin, beside the app's stores where no look for music goes; None without a data folder.
pub fn bin() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("duplicates"))
}

/// Moves a file, across disks too; where it went.
pub fn shift(from: &Path, to_dir: &Path) -> Option<PathBuf> {
    std::fs::create_dir_all(to_dir).ok()?;
    let name = from.file_name()?.to_string_lossy().into_owned();
    let to = (1..)
        .map(|n| if n == 1 { to_dir.join(&name) } else { to_dir.join(format!("{n} {name}")) })
        .find(|p| !p.exists())?;
    move_file(from, &to).then_some(to)
}

pub fn move_file(from: &Path, to: &Path) -> bool {
    std::fs::rename(from, to).is_ok() || std::fs::copy(from, to).is_ok() && std::fs::remove_file(from).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(key: &str, issues: &[Issue]) -> Song {
        Song {
            key: key.into(),
            path: key.into(),
            artist: "Someone".into(),
            title: "Song".into(),
            issues: issues.iter().fold(0, |b, i| b | i.bit()),
            saved: Saved::default(),
            map: None,
            facts: None,
            cat: None,
            year: 0,
            genre: String::new(),
            plays: 0,
        }
    }

    fn sure(fit: f32) -> Facts {
        Facts { there: true, grid: Some((124.0, 0.5)), unsure: true, fit, rate: Some(44_100), ..Facts::default() }
    }

    #[test]
    fn a_grid_most_beats_fall_on_is_locked_and_a_drifting_one_waits_for_the_ear() {
        let mut s = song("/m/grid.mp3", &[Issue::Grid]);
        s.facts = Some(sure(0.5));
        let f = grid(&s, &sure(0.5));
        let Ok(Act::Save(sv)) = f.act else { panic!("{f:?}") };
        assert_eq!(sv.grid, Some((124.0, 22_050.0)), "the first beat in frames, as the decks keep it");
        assert!(sv.locked);
        assert!(grid(&s, &sure(0.3)).act.unwrap_err().contains("30%"));
        assert!(grid(&s, &Facts { drifts: true, ..sure(0.9) }).act.unwrap_err().contains("tempo moves"));
        let mut m = crate::sugar::prepare::made_map(0);
        m.bpm = 92.0;
        s.map = Some(Arc::new(m));
        assert!(grid(&s, &sure(0.9)).act.unwrap_err().contains("its map 92.0"), "two hearings disagree");
    }

    #[test]
    fn a_heard_key_is_kept_over_the_catalogue_when_the_beats_are_sure() {
        let mut s = song("/m/key.mp3", &[Issue::Conflict]);
        let m = crate::sugar::prepare::made_map(1);
        let heard = m.key.unwrap();
        s.map = Some(Arc::new(m));
        s.cat = Some((100.0, MusicKey::parse("C")));
        let f = conflict(&s, &sure(0.8));
        let Ok(Act::Save(sv)) = &f.act else { panic!("{f:?}") };
        assert_eq!(sv.key, Some(sugar_analysis::Key { tonic: heard.tonic, minor: heard.minor }));
        assert!(f.said.contains("catalogue's") && f.said.contains("undo"), "{}", f.said);
        assert!(conflict(&s, &sure(0.2)).act.is_err(), "unsure beats: the ear decides");
    }

    #[test]
    fn a_song_is_named_from_its_own_tags_and_the_catalogue_and_an_overwrite_is_bold() {
        let mut s = song("/m/dQw4w9WgXcQ.mp3", &[Issue::Untagged]);
        s.artist.clear();
        s.title = "dQw4w9WgXcQ".into();
        s.year = 1987;
        let tags = djsugar_engine::tags::TagFields {
            artist: "Rick Astley".into(),
            title: "Never Gonna Give You Up".into(),
            genre: "Pop".into(),
            ..Default::default()
        };
        let f = untagged(&s, tags.clone());
        let Ok(Act::Name(n, over)) = &f.act else { panic!("{f:?}") };
        assert_eq!((n.artist.as_str(), n.year.as_str(), n.genre.as_str()), ("Rick Astley", "1987", "Pop"));
        assert!(!over && !f.bold(), "a code and no artist: nothing is written over");
        s.artist = "Rick".into();
        assert!(untagged(&s, tags).bold(), "another artist is written over: asked first");
        s.artist.clear();
        let f = untagged(&s, Default::default());
        assert_eq!(f.act, Ok(Act::Ask), "nothing to name it by: asked online");
    }

    #[test]
    fn a_moved_file_is_found_by_its_name_and_its_length_and_two_alike_wait() {
        let dir = std::env::temp_dir().join(format!("djsugar-autofix-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/Lost Song.mp3"), b"x").unwrap();
        let s = song("/gone/Lost Song.mp3", &[Issue::Missing]);
        let fixes = plan(std::slice::from_ref(&s), std::slice::from_ref(&dir), &Progress::default());
        assert_eq!(fixes[0].act, Ok(Act::Relink(dir.join("a/b/Lost Song.mp3"))));
        std::fs::write(dir.join("a/lost song.flac"), b"y").unwrap();
        let fixes = plan(&[s], std::slice::from_ref(&dir), &Progress::default());
        assert!(fixes[0].act.as_ref().unwrap_err().contains("2 files"), "{fixes:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exact_copies_keep_the_one_with_most_cues_and_another_recording_waits() {
        let dir = std::env::temp_dir().join(format!("djsugar-autofix-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut songs: Vec<Song> = ["one", "two", "three"]
            .iter()
            .map(|n| {
                let p = dir.join(format!("{n}.mp3"));
                std::fs::write(&p, if *n == "three" { &b"other"[..] } else { &b"same"[..] }).unwrap();
                song(&p.to_string_lossy(), &[Issue::Duplicate])
            })
            .collect();
        songs[1].saved.cues[0] = Some(1.0);
        let twins: Vec<&Song> = songs.iter().collect();
        let fixes = duplicates(&twins);
        let kept = fixes.iter().find(|f| f.act.is_ok()).unwrap();
        assert_eq!(kept.key, songs[1].key, "the copy with cues is kept");
        assert_eq!(kept.act, Ok(Act::Keep(vec![songs[0].key.clone()])));
        assert!(kept.bold());
        assert!(fixes.iter().any(|f| f.key == songs[2].key && f.act.is_err()), "other bytes: not the same song");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kept_names_read_back_and_rename_the_library() {
        let dir = std::env::temp_dir().join(format!("djsugar-autofix-names-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let n = Name { artist: "A\tB".into(), title: "T".into(), bpm: 120.5, key: "8A".into(), ..Name::default() };
        Names([("/m/x.mp3".to_string(), n)].into()).save();
        let back = Names::load();
        assert_eq!(back.0["/m/x.mp3"].artist, "A B");
        assert_eq!(back.0["/m/x.mp3"].bpm, 120.5);
        let mut e = vec![crate::library::file("/m/x.mp3".into(), "x", "", "Music")];
        back.apply(&mut e);
        assert_eq!((&*e[0].artist, &*e[0].title), ("A B", "T"));
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
