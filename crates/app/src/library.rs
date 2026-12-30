use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::state::SAMPLES;

const AUDIO: [&str; 9] = ["mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "aif", "aiff"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Sample(&'static str),
    File(Arc<Path>),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub source: Source,
    pub title: Box<str>,
    pub artist: Box<str>,
    pub folder: Box<str>,
    key: Box<str>,
    loose: Box<str>,
}

impl Entry {
    fn new(source: Source, name: &str, folder: &str) -> Self {
        let (artist, title) = name.split_once(" - ").map_or(("", name), |(a, t)| (a.trim(), t.trim()));
        // "01 - Advent" and "05 Requiem" lead with a track number, no artist: the folders name the artist.
        let (artist, title) = if numbered(artist) { ("", title) } else { (artist, title) };
        // "Artist - Album - 02 - Title": the album and number are no part of the title.
        let title = title
            .match_indices(" - ")
            .map(|(i, _)| &title[i + 3..])
            .find_map(|rest| rest.split_once(" - ").filter(|(n, _)| numbered(n.trim())).map(|(_, t)| t))
            .unwrap_or(title);
        let title = if artist.is_empty() { unnumbered(title) } else { title }.replace('_', " ");
        let from_dirs = match (&source, artist.is_empty()) {
            (Source::File(p), true) => artist_of_dirs(p),
            _ => String::new(),
        };
        let artist = if artist.is_empty() { from_dirs.as_str() } else { artist };
        let named = format!("{title} {artist} {folder}");
        let mut key = fold(&named);
        // Kept in both spellings: a search typed in Latin letters finds a name written in another script.
        if sugar_net::latin::non_latin(&named) {
            key = format!("{key} {}", fold(&sugar_net::latin::other_scripts(&named)));
        }
        let loose = key.replace('h', "");
        Self {
            source,
            title: title.into(),
            artist: artist.into(),
            folder: folder.into(),
            key: key.into(),
            loose: loose.into(),
        }
    }

    /// The file a track is in; None for a sample.
    pub fn path(&self) -> Option<&Path> {
        match &self.source {
            Source::File(p) => Some(p),
            Source::Sample(_) => None,
        }
    }

    pub fn extension(&self) -> &str {
        let name = match &self.source {
            Source::Sample(s) => s,
            Source::File(p) => p.to_str().unwrap_or(""),
        };
        name.rsplit_once('.').map_or("", |(_, e)| e)
    }
}

/// Whether `s` is only a track or disc number.
fn numbered(s: &str) -> bool {
    !s.is_empty() && s.len() <= 3 && s.bytes().all(|b| b.is_ascii_digit())
}

/// `title` without a leading track number, "05 " or "12. ": a bare "7 Rings" or "99 Problems" is a name.
fn unnumbered(title: &str) -> &str {
    let digits = title.bytes().take_while(u8::is_ascii_digit).count();
    let dotted = title[digits..].starts_with(['.', ')']);
    let rest = title[digits..].trim_start_matches(['.', ')']).trim_start_matches([' ', '-', '_']);
    let track = (2..=3).contains(&digits) && (dotted || title.starts_with('0'));
    if track && !rest.is_empty() && rest.len() < title.len() - digits { rest } else { title }
}

/// The artist a song's folders name: "Artist - Album", else the folder above "1995 - Album", less its
/// "Discography (...)" or year in brackets.
fn artist_of_dirs(path: &Path) -> String {
    let mut dirs = path.ancestors().skip(1).filter_map(|d| d.file_name()?.to_str());
    let Some(album) = dirs.next() else { return String::new() };
    if let Some((a, _)) = album.split_once(" - ")
        && !a.trim().bytes().all(|b| b.is_ascii_digit())
    {
        return a.trim().to_owned();
    }
    let year_album = album.split_once(" - ").is_some_and(|(a, _)| a.trim().len() == 4);
    let Some(up) = dirs.next().filter(|_| year_album) else { return String::new() };
    let up = up.split_once(" (").map_or(up, |(a, _)| a);
    let up = up.trim_end_matches(" Discography").trim_end_matches(" discography").trim();
    up.to_owned()
}

fn split(path: &str) -> (&str, &str) {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("samples", path));
    (dir.rsplit('/').next().unwrap_or(dir), file.rsplit_once('.').map_or(file, |(s, _)| s))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Meta {
    pub bpm: f32,
    pub key: Option<sugar_analysis::Key>,
    pub secs: f32,
}

/// Pictures for the owner's own songs that have none, or a tiny one, in their file or folder: looked for in the
/// background by artist and title in the catalogues, under the one judge, a few at a time, kept on disk.
pub mod own_cover {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    /// A picture in the owner's file at least this large on its shorter side is kept over any found.
    pub const TINY: u32 = 200;
    /// Lookups at once at most: the songs shown or played are few, and the net is shared with the sound.
    const AT_ONCE: usize = 2;
    /// How long the picture of a song still downloading is waited for beside it before catalogues are asked.
    const BESIDE_WAIT: std::time::Duration = std::time::Duration::from_secs(45);
    static ASKED: std::sync::Mutex<Option<HashSet<PathBuf>>> = std::sync::Mutex::new(None);

    fn kept_as(path: &Path) -> Option<PathBuf> {
        #[cfg(test)]
        crate::no_test_cache();
        // FNV-1a: stable from one build to the next, as the kept names must be.
        let key = path
            .to_string_lossy()
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        djsugar_engine::cache::cache_dir().map(|d| d.join("covers").join(format!("{key:016x}")))
    }

    /// The picture found before for the song at `path`, if one was.
    pub fn kept(path: &Path) -> Option<Vec<u8>> {
        std::fs::read(kept_as(path)?.with_extension("jpg")).ok()
    }

    /// Looks for a picture for the song at `path` in the background, once ever; `found` is called once one is
    /// kept, so the deck holding the song shows it then.
    pub fn look_for(path: &Path, artist: &str, title: &str, seconds: u32, found: impl FnOnce() + Send + 'static) {
        let Some(at) = kept_as(path) else { return };
        if at.with_extension("jpg").is_file() || at.with_extension("none").is_file() || title.trim().is_empty() {
            return;
        }
        if !ASKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(HashSet::new)
            .insert(path.to_path_buf())
        {
            return;
        }
        let track = sugar_net::Hit { title: title.into(), artist: artist.into(), seconds, ..Default::default() };
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            // A song played while it downloads gets the picture its list showed kept beside it once the download
            // ends: that one is waited for first, as no catalogue may know the song for sure.
            let beside = path.with_extension("jpg");
            let waiting = std::time::Instant::now();
            while waiting.elapsed() < BESIDE_WAIT && !beside.is_file() {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            if beside.is_file() {
                crate::log::note(&format!(
                    "picture for own song \"{}\": the one its list showed, kept beside it after {} ms",
                    track.title,
                    waiting.elapsed().as_millis()
                ));
                if let Some(asked) = ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
                    asked.remove(&path);
                }
                found();
                return;
            }
            // A song asked while others are looked for waits its turn: dropped, it had no picture until its next load.
            let turn = Turn::take();
            let began = std::time::Instant::now();
            let got = find(&track);
            drop(turn);
            let said = match &got {
                Ok((bytes, url)) => {
                    let _ = std::fs::create_dir_all(at.parent().unwrap_or(&at));
                    let _ = std::fs::write(at.with_extension("jpg"), bytes);
                    let size = crate::hub::image_size(bytes).map_or("?".to_owned(), |(w, h)| format!("{w}x{h}"));
                    format!(
                        "picture for own song \"{}\": {size} from {url} in {} ms",
                        track.title,
                        began.elapsed().as_millis()
                    )
                }
                Err(Lack::Never(why)) => {
                    let _ = std::fs::create_dir_all(at.parent().unwrap_or(&at));
                    let _ = std::fs::write(at.with_extension("none"), why.as_bytes());
                    format!("no picture for own song \"{}\": {why}, {} ms", track.title, began.elapsed().as_millis())
                }
                Err(Lack::Now(why)) => format!(
                    "no picture for own song \"{}\" this time: {why}, {} ms; asked again at its next load",
                    track.title,
                    began.elapsed().as_millis()
                ),
            };
            crate::log::note(&said);
            if let Some(asked) = ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
                asked.remove(&path);
            }
            if got.is_ok() {
                found();
            }
        });
    }

    static TURNS: (std::sync::Mutex<usize>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

    /// One of the [`AT_ONCE`] lookups' places, held until dropped.
    struct Turn;

    impl Turn {
        fn take() -> Self {
            let mut n = TURNS.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            while *n >= AT_ONCE {
                n = TURNS.1.wait(n).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            *n += 1;
            Self
        }
    }

    impl Drop for Turn {
        fn drop(&mut self) {
            *TURNS.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) -= 1;
            TURNS.1.notify_one();
        }
    }

    /// Why no picture was had: never to be, or not now, as when a catalogue or its picture server failed.
    enum Lack {
        Never(String),
        Now(String),
    }

    fn find(track: &sugar_net::Hit) -> Result<(Vec<u8>, String), Lack> {
        use sugar_net::catalog::{Which, larger, search};
        let words = format!("{} {}", track.artist, crate::pick::core(&track.title));
        // A failed ask or picture is not taken for the song having none: it was kept as none for good.
        let mut failed = None;
        for which in [Which::Deezer, Which::Apple] {
            let hits = match search(which, words.trim(), None) {
                Ok(p) => p.hits,
                Err(e) => {
                    failed = Some(format!("asking failed: {e}"));
                    continue;
                }
            };
            let mut judged: Vec<(i32, &sugar_net::Hit)> =
                hits.iter().filter_map(|h| Some((crate::pick::judge(h, track).ok()?, h))).collect();
            judged.sort_by_key(|(sure, _)| std::cmp::Reverse(*sure));
            for (_, h) in judged.into_iter().filter(|(_, h)| !h.art.is_empty()).take(2) {
                for url in [larger(&h.art), h.art.clone()] {
                    match sugar_net::http::picture(&url) {
                        Ok(bytes) if crate::hub::worth(&bytes) >= TINY => return Ok((bytes, url)),
                        Ok(bytes) => crate::log::note(&format!(
                            "picture for own song \"{}\" from {url}: too small or not read ({} bytes)",
                            track.title,
                            bytes.len()
                        )),
                        Err(e) => {
                            crate::log::note(&format!(
                                "picture for own song \"{}\" not had from {url}: {e}",
                                track.title
                            ));
                            failed = Some(format!("its picture failed: {e}"));
                        }
                    }
                }
            }
        }
        Err(failed.map_or_else(|| Lack::Never("no catalogue has the song for sure".to_owned()), Lack::Now))
    }
}

/// What the library measured of each file, kept between runs (`library-meta.txt` in the cache), so a launch does
/// not decode and measure every track again: one line per file, `bytes mtime bpm key secs path`.
pub mod meta_cache {
    use super::Meta;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    type Stamp = (u64, u64);
    static KEPT: std::sync::Mutex<Option<HashMap<PathBuf, (Stamp, Meta)>>> = std::sync::Mutex::new(None);

    fn file() -> Option<PathBuf> {
        djsugar_engine::cache::cache_dir().map(|d| d.join("library-meta.txt"))
    }

    fn stamp(path: &Path) -> Option<Stamp> {
        let m = std::fs::metadata(path).ok()?;
        let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        Some((m.len(), t))
    }

    fn with<T>(f: impl FnOnce(&mut HashMap<PathBuf, (Stamp, Meta)>) -> T) -> T {
        let mut kept = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(kept.get_or_insert_with(|| file().map(|f| read(&f)).unwrap_or_default()))
    }

    fn read(f: &Path) -> HashMap<PathBuf, (Stamp, Meta)> {
        let text = std::fs::read_to_string(f).unwrap_or_default();
        text.lines()
            .filter_map(|l| {
                let mut p = l.splitn(6, ' ');
                let len = p.next()?.parse().ok()?;
                let time = p.next()?.parse().ok()?;
                let bpm = p.next()?.parse().ok()?;
                let key = match p.next()?.parse::<i16>().ok()? {
                    k @ 0..24 => Some(sugar_analysis::Key { tonic: (k / 2) as u8, minor: k % 2 == 1 }),
                    _ => None,
                };
                let secs = p.next()?.parse().ok()?;
                Some((PathBuf::from(p.next()?), ((len, time), Meta { bpm, key, secs })))
            })
            .collect()
    }

    /// The measurements of `path` as it is now, if they were kept.
    pub fn get(path: &Path) -> Option<Meta> {
        let now = stamp(path)?;
        with(|m| m.get(path).filter(|(s, _)| *s == now).map(|(_, meta)| *meta))
    }

    /// Keeps the measurements of `path` (written out by [`save`]).
    pub fn put(path: &Path, meta: Meta) {
        if let Some(s) = stamp(path) {
            with(|m| m.insert(path.to_owned(), (s, meta)));
        }
    }

    /// Writes what is kept, for the next run; files no longer found are left out.
    pub fn save() {
        let Some(f) = file() else { return };
        let text = with(|m| {
            m.retain(|p, _| p.exists());
            let mut out = String::new();
            for (p, ((len, time), meta)) in m.iter() {
                let key = meta.key.map_or(-1, |k| i16::from(k.tonic) * 2 + i16::from(k.minor));
                out += &format!("{len} {time} {} {key} {} {}\n", meta.bpm, meta.secs, p.display());
            }
            out
        });
        let part = f.with_extension("part");
        if std::fs::write(&part, text).is_ok() {
            let _ = std::fs::rename(part, f);
        }
    }
}

impl Meta {
    pub fn of(t: &sugar_engine::Track) -> Self {
        Self {
            bpm: sugar_analysis::grid(t.rate, &t.frames).map_or(0.0, |g| crate::settings::fold(g).bpm as f32),
            key: sugar_analysis::key(t.rate, &t.frames),
            secs: t.frames.len() as f32 / t.rate as f32,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Column {
    #[default]
    Index,
    Title,
    Artist,
    Bpm,
    Key,
    Time,
    Rating,
}

pub fn fold(s: &str) -> String {
    // Most names are plain ASCII: a byte pass gives the same result without the per-char lowercase iterator.
    if s.is_ascii() {
        let folded = |b: u8| if matches!(b, b'_' | b'-' | b'.') { ' ' } else { char::from(b.to_ascii_lowercase()) };
        return s.bytes().map(folded).collect();
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let latin = match c {
            'α' | 'ά' => "a",
            'β' => "v",
            'γ' => "g",
            'δ' => "d",
            'ε' | 'έ' => "e",
            'ζ' => "z",
            'η' | 'ή' | 'ι' | 'ί' | 'ϊ' | 'ΐ' | 'υ' | 'ύ' | 'ϋ' | 'ΰ' => "i",
            'θ' => "th",
            'κ' => "k",
            'λ' => "l",
            'μ' => "m",
            'ν' => "n",
            'ξ' => "x",
            'ο' | 'ό' | 'ω' | 'ώ' => "o",
            'π' => "p",
            'ρ' => "r",
            'σ' | 'ς' => "s",
            'τ' => "t",
            'φ' => "f",
            'χ' => "ch",
            'ψ' => "ps",
            '_' | '-' | '.' => " ",
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(latin);
    }
    out
}

/// What a search for all by one artist starts with, their name in quotes after it.
pub const BY: &str = "by:\"";

/// The search that finds what `artist` is credited on, and nothing that merely has their name in its own.
pub fn by(artist: &str) -> String {
    format!("{BY}{}\"", artist.replace('"', ""))
}

/// Whether `name`, folded, is one of those `credit` names: "Stan" is in "Stan, Light & Skive", not in "Alexandra Stan".
fn credited(credit: &str, name: &str) -> bool {
    !name.trim().is_empty() && (fold(credit) == name || credits(credit).any(|c| fold(c) == name))
}

/// A search made ready once, to be held against every track.
#[derive(Debug)]
pub struct Query {
    /// The artist a `by:` search is for, folded.
    by: Option<String>,
    /// Each word: whether it must be missing, the word folded, and the same without its h's.
    words: Vec<(bool, String, String)>,
}

impl Query {
    pub fn new(query: &str) -> Self {
        let named = query.strip_prefix(BY).and_then(|q| q.split_once('"'));
        let (by, rest) = named.map_or((None, query), |(name, rest)| (Some(fold(name)), rest));
        let words = rest
            .split_whitespace()
            .map(|w| {
                let (negate, w) = w.strip_prefix('-').map_or((false, w), |r| (true, r));
                // In Latin letters, as every name is kept too: "Земфира" finds "Zemfira".
                let w = fold(&sugar_net::latin::other_scripts(w)).trim().to_owned();
                let loose = w.replace('h', "");
                (negate, w, loose)
            })
            .collect();
        Self { by, words }
    }

    pub fn matches(&self, entry: &Entry) -> bool {
        self.by.as_ref().is_none_or(|name| credited(&entry.artist, name))
            && self.words.iter().all(|(negate, w, loose)| {
                let hit = w.is_empty() || entry.key.contains(&**w) || entry.loose.contains(&**loose);
                hit != *negate || w.is_empty()
            })
    }
}

/// Each of those a credit names, as it writes them: "Stan, Light & Skive" is three.
pub fn credits(credit: &str) -> impl Iterator<Item = &str> {
    const WORDS: [&str; 4] = [" feat. ", " ft. ", " featuring ", " x "];
    let mut rest = credit;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        // Looked for where they are, whatever their case: no lower-case copy is made.
        let sign = rest.find([',', '&', ';']).map(|at| (at, 1));
        let has = |w: &str| rest.as_bytes().windows(w.len()).position(|p| p.eq_ignore_ascii_case(w.as_bytes()));
        let word = WORDS.iter().filter_map(|w| has(w).map(|at| (at, w.len()))).min();
        let (at, len) = sign.into_iter().chain(word).min().unwrap_or((rest.len(), 0));
        let one = &rest[..at];
        rest = &rest[at + len..];
        Some(one.trim())
    })
    .filter(|c| !c.is_empty())
}

#[cfg(test)]
fn matches(entry: &Entry, query: &str) -> bool {
    Query::new(query).matches(entry)
}

pub fn samples() -> Vec<Entry> {
    SAMPLES
        .iter()
        .map(|&p| {
            let (dir, title) = split(p);
            Entry::new(Source::Sample(p), title, if dir == "samples" { "Samples" } else { dir })
        })
        .collect()
}

/// What is wrong in a collection, counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Health {
    pub tracks: usize,
    /// Tracks that share their title and artist with an earlier one.
    pub twice: usize,
    /// Places in playlists and under tags whose track is no longer found.
    pub lost: usize,
    /// Tracks named by their file alone, with no artist.
    pub nameless: usize,
}

/// Counts what is wrong among `tracks`, given the keys the playlists and tags hold and each track's own key.
pub fn health<'a>(tracks: &[Entry], keys: impl Iterator<Item = &'a str>, key_of: impl Fn(&Entry) -> String) -> Health {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    let twice = tracks
        .iter()
        .filter(|e| !e.artist.is_empty())
        .filter(|e| !seen.insert((fold(&e.title), fold(&e.artist))))
        .count();
    let known: HashSet<String> = tracks.iter().map(key_of).collect();
    Health {
        tracks: tracks.len(),
        twice,
        lost: keys.filter(|k| !known.contains(*k)).count(),
        nameless: tracks.iter().filter(|e| e.artist.is_empty()).count(),
    }
}

/// Where recorded mixes are written: beside the music when there is a Music folder, else with the app's files.
pub fn recordings_dir() -> Option<PathBuf> {
    let music = std::env::var_os("HOME").map(|h| Path::new(&h).join("Music"));
    match music {
        Some(m) if m.is_dir() => Some(m.join("DJ Sugar Recordings")),
        _ => crate::store::dir().map(|d| d.join("recordings")),
    }
}

/// The folders to look for tracks in, with the recordings folder and the app's songs folder when no other holds
/// them.
pub fn scan_roots() -> Vec<PathBuf> {
    let mut v = roots();
    for r in [recordings_dir(), crate::mods::folders::Folder::Songs.path()].into_iter().flatten() {
        if !v.iter().any(|root| r.starts_with(root)) {
            v.push(r);
        }
    }
    v
}

pub fn roots() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        std::env::var_os("DJSUGAR_MUSIC").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        v.push(Path::new(&home).join("Music"));
    }
    if cfg!(target_os = "android") {
        // The phone's own storage and any card in it, wherever the music was put.
        v.push("/storage/emulated/0".into());
        let cards = std::fs::read_dir("/storage").into_iter().flatten().flatten().map(|e| e.path());
        v.extend(cards.filter(|p| !p.ends_with("emulated") && !p.ends_with("self")));
    }
    v.retain(|p| p.is_dir());
    v
}

/// Whether a file's ending is a sound file's.
pub fn is_audio(p: &Path) -> bool {
    p.extension().and_then(|x| x.to_str()).is_some_and(|x| AUDIO.contains(&x.to_ascii_lowercase().as_str()))
}

/// A downloaded stream, named by the service's own title and artist.
pub fn file(path: PathBuf, title: &str, artist: &str, folder: &str) -> Entry {
    let name =
        if artist.is_empty() || title.contains(" - ") { title.to_string() } else { format!("{artist} - {title}") };
    Entry::new(Source::File(path.into()), &name, folder)
}

/// Folders a phone keeps sounds in that are not music, and other apps' own data.
const NOT_MUSIC: [&str; 9] =
    ["Android", "Ringtones", "Notifications", "Alarms", "Recordings", "Podcasts", "DCIM", "Pictures", "Screenshots"];

/// Whether a folder is another app's or a program's own files, never music: named as an Android app is
/// (com.maker.game), a copied Windows install, or marked by the phone's own sign that its media is not to be listed.
fn not_music(dir: &Path, name: &str) -> bool {
    let package = name.split('.').count() >= 3
        && name.split('.').all(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        && name.starts_with(|c: char| c.is_ascii_lowercase());
    package
        || name.starts_with("Program Files")
        || name.eq_ignore_ascii_case("Windows")
        || dir.join(".nomedia").exists()
}

/// Folders deep with no audio in them or above them that are still looked in: music sits a few folders down
/// (artist, album, disc); deeper than that without a sound file is an app's or a game's data.
const DRY: u8 = 5;

/// Bytes below which a sound file is a game's or an app's effect, not a track: a minute of the leanest MP3 is more.
const TRACK_MIN: u64 = 256 << 10;

#[cfg(test)]
fn scan(roots: &[PathBuf]) -> Vec<Entry> {
    scan_until(roots, None, &Kept::new())
}

/// Tracks the last look found, by file: kept between runs so the list shows at once on launch.
pub type Kept = std::collections::HashMap<PathBuf, Entry>;

fn found_file() -> Option<PathBuf> {
    djsugar_engine::cache::cache_dir().map(|d| d.join("library-found.txt"))
}

/// One track as kept: its file, its name and its folder, apart by tabs. None for a name that would not read back.
fn found_line(e: &Entry) -> Option<String> {
    let Source::File(p) = &e.source else { return None };
    let name = if e.artist.is_empty() { e.title.to_string() } else { format!("{} - {}", e.artist, e.title) };
    let line = format!("{}\t{name}\t{}", p.to_str()?, e.folder);
    (line.matches('\t').count() == 2 && !line.contains('\n')).then_some(line)
}

/// The tracks the last look found, in its order; else why there are none to show.
pub fn kept_found() -> Result<Vec<Entry>, String> {
    read_found(&found_file().ok_or("there is no cache folder")?)
}

fn read_found(f: &Path) -> Result<Vec<Entry>, String> {
    let text = match std::fs::read_to_string(f) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("no list kept yet".into()),
        Err(e) => return Err(format!("the kept list could not be read: {e}")),
    };
    let all: Vec<Entry> = text
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            let (path, name, folder) = (p.next()?, p.next()?, p.next()?);
            Some(Entry::new(Source::File(Path::new(path).into()), name, folder))
        })
        .collect();
    if all.is_empty() { Err("the kept list is empty".into()) } else { Ok(all) }
}

/// Keeps what a look found for the next launch; false where it is the same as was kept. A list that cannot be
/// written is said in the log, as the next launch then waits for its own look.
pub fn keep_found(kept: &[Entry], found: &[Entry]) -> bool {
    let lines = |l: &[Entry]| l.iter().filter_map(found_line).collect::<Vec<_>>();
    let text = lines(found);
    if text == lines(kept) {
        return false;
    }
    let written =
        found_file().ok_or_else(|| "there is no cache folder".to_string()).and_then(|f| write_found(&f, &text));
    match written {
        Ok(()) => crate::log::note(&format!("{} tracks kept for the next launch", text.len())),
        Err(why) => crate::log::note(&format!("the list of tracks was not kept for the next launch: {why}")),
    }
    true
}

fn write_found(f: &Path, lines: &[String]) -> Result<(), String> {
    // The cache folder is made by whatever first keeps something in it, which may not have happened yet.
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let part = f.with_extension("part");
    std::fs::write(&part, lines.join("\n")).map_err(|e| format!("{}: {e}", part.display()))?;
    std::fs::rename(&part, f).map_err(|e| format!("{}: {e}", f.display()))
}

/// As `scan`, stopping at `until` with what it has found by then. A file in `kept` is taken as it was then,
/// unread: only new files are measured and their tags read.
pub fn scan_until(roots: &[PathBuf], until: Option<std::time::Instant>, kept: &Kept) -> Vec<Entry> {
    let mut out = Vec::new();
    // Each folder with how many folders above it, up to the last that had audio, had none.
    let mut stack: Vec<(PathBuf, u8)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    let (began, mut told, mut folders) = (std::time::Instant::now(), std::time::Instant::now(), 0usize);
    while let Some((dir, dry)) = stack.pop() {
        if until.is_some_and(|u| std::time::Instant::now() >= u) {
            crate::log::note(&format!("scan: stopped after {folders} folders, {} left unread", stack.len() + 1));
            break;
        }
        folders += 1;
        // A walk that takes long says where it is, so a folder that holds it up shows in the log.
        if told.elapsed().as_secs() >= 5 {
            told = std::time::Instant::now();
            let s = began.elapsed().as_secs();
            crate::log::note(&format!("scan: {folders} folders, {} tracks in {s} s, now {}", out.len(), dir.display()));
        }
        let at = std::time::Instant::now();
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let (had, deeper) = (out.len(), stack.len());
        for e in rd.flatten() {
            let p = e.path();
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                let name = e.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with('.') && !NOT_MUSIC.contains(&&*name) && !not_music(&p, &name) {
                    stack.push((p, dry + 1));
                }
                continue;
            }
            let ext = p.extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase);
            if !ext.is_some_and(|x| AUDIO.contains(&x.as_str())) {
                continue;
            }
            if let Some(e) = kept.get(&p) {
                out.push(e.clone());
                continue;
            }
            // Small sound files are effects; a folder of only those counts as dry, so a game's data is left soon.
            if e.metadata().is_ok_and(|m| m.len() < TRACK_MIN) {
                continue;
            }
            let mut title = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            // A name unpacked in the wrong alphabet is no name: what the file says of itself is.
            if misread(&title)
                && let Some(told) = djsugar_engine::tags::read(&p).filter(|t| !t.title.is_empty() && !misread(&t.title))
            {
                title = if told.artist.is_empty() { told.title } else { format!("{} - {}", told.artist, told.title) };
            }
            let folder = dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(Entry::new(Source::File(p.into()), &title, &folder));
        }
        // Audio here starts the count again below; too deep and dry, the folders below are left.
        if out.len() > had {
            stack[deeper..].iter_mut().for_each(|(_, d)| *d = 1);
        } else if dry + 1 > DRY {
            stack.truncate(deeper);
        }
        if at.elapsed().as_secs() >= 2 {
            crate::log::note(&format!("scan: {} took {} ms", dir.display(), at.elapsed().as_millis()));
        }
    }
    out.sort_by(|a, b| a.folder.cmp(&b.folder).then_with(|| a.title.cmp(&b.title)));
    out
}

/// Whether a file's name reads as another alphabet's letters taken for Greek or Latin ones, as an archive from
/// abroad leaves them: drawing marks, or Greek and Latin letters run together in one word.
fn misread(name: &str) -> bool {
    let greek = |c: char| ('\u{370}'..='\u{3ff}').contains(&c);
    let marks = |c: char| {
        ('\u{2500}'..='\u{259f}').contains(&c) || "\u{192}\u{201a}\u{201e}\u{2020}\u{2021}\u{2030}".contains(c)
    };
    let mixed = |word: &str| word.chars().any(greek) && word.chars().any(|c| c.is_ascii_alphabetic());
    name.chars().any(marks) || name.split(|c: char| !c.is_alphabetic()).any(mixed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_numbers_are_no_artist_and_folders_name_one() {
        let at = |p: &str| {
            let path = Path::new(p);
            let name = path.file_stem().unwrap().to_str().unwrap();
            let e = Entry::new(Source::File(path.into()), name, "");
            (e.artist.to_string(), e.title.to_string())
        };
        let base = "/m/Opeth Discography (1995-2016)/1995 - Orchid/";
        assert_eq!(
            at(&format!("{base}05 The Twilight Is My Robe.mp3")),
            ("Opeth".into(), "The Twilight Is My Robe".into())
        );
        assert_eq!(at(&format!("{base}01 - Advent.mp3")), ("Opeth".into(), "Advent".into()));
        assert_eq!(at("/m/Opeth - Pale Communion/02 Moon.mp3"), ("Opeth".into(), "Moon".into()));
        assert_eq!(at("/m/Download/Daft Punk - One More Time.mp3"), ("Daft Punk".into(), "One More Time".into()));
        assert_eq!(
            at("/m/x/Opeth - Pale Communion - 02 - Eternal Rains Will Come.mp3"),
            ("Opeth".into(), "Eternal Rains Will Come".into())
        );
        assert_eq!(at("/m/Download/2100.mp3"), (String::new(), "2100".into()));
        assert_eq!(at("/m/Download/7 Rings.mp3"), (String::new(), "7 Rings".into()));
        assert_eq!(at("/m/Download/12. Requiem.mp3"), (String::new(), "Requiem".into()));
    }

    #[test]
    fn names_in_the_wrong_alphabet_are_told_apart() {
        for name in
            ["\u{393}A\u{393}j\u{393}\u{3b1}", "\u{192}A\u{192}j\u{192}\u{81}", "\u{3b1}\u{2502}\u{3b2}\u{2592}"]
        {
            assert!(misread(name), "{name}");
        }
        for name in [
            "Demy - \u{39c}\u{3cc}\u{3bd}\u{3bf} \u{39c}\u{3b9}\u{3b1} \u{39d}\u{3cd}\u{3c7}\u{3c4}\u{3b1}",
            "Stan - Mix 2024",
            "\u{3042}\u{6f22}",
        ] {
            assert!(!misread(name), "{name}");
        }
    }

    #[test]
    fn an_artist_is_found_by_credit_not_by_letters() {
        let all: Vec<&str> = credits("Stan, Light & Skive feat. Fy x Seno").collect();
        assert_eq!(all, ["Stan", "Light", "Skive", "Fy", "Seno"]);
        let (own, shared, other) =
            (e("Stan - One", "a"), e("Light, STAN - Two", "a"), e("Alexandra Stan - Three", "a"));
        let q = by("Stan");
        assert!(matches(&own, &q) && matches(&shared, &q) && !matches(&other, &q));
        assert!(matches(&other, "stan"), "plain words still find letters");
        assert!(matches(&own, &format!("{q} one")) && !matches(&own, &format!("{q} two")));
    }

    #[test]
    fn health_counts_repeats_lost_places_and_nameless_tracks() {
        let tracks = [e("Ann - One", "a"), e("ann - ONE", "b"), e("Two", "a"), e("Bob - Three", "a")];
        let keys = ["One", "Gone", "Three"];
        let h = health(&tracks, keys.into_iter(), |t| t.title.to_string());
        assert_eq!(h, Health { tracks: 4, twice: 1, lost: 1, nameless: 1 });
    }

    fn e(title: &str, folder: &str) -> Entry {
        Entry::new(Source::Sample("x.ogg"), title, folder)
    }

    #[test]
    fn search_is_word_and_case_insensitive() {
        let t = e("Amen_Break", "Breaks");
        assert!(matches(&t, "amen"));
        assert!(matches(&t, "BREAK amen"));
        assert!(!matches(&t, "amen kick"));
        assert!(matches(&t, ""));
        assert!(!matches(&t, "-break"));
        assert!(matches(&t, "amen -kick"));
    }

    #[test]
    fn names_in_another_script_match_their_latin_spelling() {
        assert!(matches(&e("Земфира - Искала", "Rock"), "zemfira iskala"));
        assert!(matches(&e("Zemfira - Iskala", "Rock"), "Земфира"));
        assert!(matches(&e("Земфира - Искала", "Rock"), "Земфира"));
    }

    #[test]
    fn greek_titles_match_greeklish() {
        let t = e("Θέλω να σε δω", "Λαϊκά");
        assert!(matches(&t, "thelo"));
        assert!(matches(&t, "θέλω"));
        assert!(matches(&t, "telo"));
        assert!(matches(&t, "laika"));
    }

    #[test]
    fn other_apps_files_are_not_music() {
        let at = Path::new("/nowhere");
        assert!(not_music(at, "com.maniscat2.sm64coopdx"));
        assert!(not_music(at, "Program Files (x86)"));
        assert!(!not_music(at, "Music"));
        assert!(!not_music(at, "Mr. Kitty"));
        assert!(!not_music(at, "2024.01.05"));
        assert!(!not_music(at, "vol.1.flac rips"));
    }

    #[test]
    fn scan_finds_audio_and_skips_hidden() {
        let root = std::env::temp_dir().join(format!("djsugar-scan-{}", std::process::id()));
        std::fs::create_dir_all(root.join("House/.cache")).unwrap();
        std::fs::create_dir_all(root.join("Ringtones")).unwrap();
        for f in ["House/a.mp3", "House/b.FLAC", "House/notes.txt", "House/.cache/c.mp3", "d.wav", "Ringtones/e.mp3"] {
            sized(&root.join(f), TRACK_MIN);
        }
        sized(&root.join("House/click.ogg"), 4096);
        let found = scan(std::slice::from_ref(&root));
        let names: Vec<_> = found.iter().map(|e| &*e.title).collect();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.contains(&"b"));
    }

    #[test]
    fn the_list_kept_by_one_launch_is_shown_by_the_next() {
        let dir = std::env::temp_dir().join(format!("djsugar-kept-{}", std::process::id()));
        let f = dir.join("not-made-yet").join("library-found.txt");
        assert_eq!(read_found(&f).err().as_deref(), Some("no list kept yet"));
        let found = [file(PathBuf::from("/m/a.mp3"), "A", "B", "m"), file(PathBuf::from("/m/c.mp3"), "C", "", "m")];
        let lines: Vec<String> = found.iter().filter_map(found_line).collect();
        write_found(&f, &lines).unwrap();
        let shown = read_found(&f).unwrap();
        assert_eq!(shown.iter().filter_map(found_line).collect::<Vec<_>>(), lines);
        write_found(&f, &[]).unwrap();
        assert_eq!(read_found(&f).err().as_deref(), Some("the kept list is empty"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_look_takes_known_files_as_kept_and_reads_new_ones() {
        let root = std::env::temp_dir().join(format!("djsugar-look-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for f in ["old.mp3", "new.mp3"] {
            sized(&root.join(f), TRACK_MIN);
        }
        let old = Entry::new(Source::File(root.join("old.mp3").into()), "Singer - Kept name", "Music");
        let kept: Kept = [(root.join("old.mp3"), old.clone()), (root.join("gone.mp3"), old.clone())].into();
        let found = scan_until(std::slice::from_ref(&root), None, &kept);
        std::fs::remove_dir_all(&root).unwrap();
        let names: Vec<_> = found.iter().map(|e| (&*e.artist, &*e.title)).collect();
        assert_eq!(names, [("Singer", "Kept name"), ("", "new")], "a removed file is not listed");
        let line = found_line(&old).unwrap();
        assert!(line.ends_with("old.mp3\tSinger - Kept name\tMusic"), "{line}");
        assert_eq!(found_line(&Entry::new(Source::Sample("kick"), "kick", "samples")), None);
    }

    #[test]
    fn scan_leaves_deep_folders_with_no_audio() {
        let root = std::env::temp_dir().join(format!("djsugar-deep-{}", std::process::id()));
        let game = root.join("Download/game/content/stadiums/a/model/bg/tex");
        let album = root.join("Music/Artist/Album/CD1/extra/more/still");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&album).unwrap();
        for f in [game.join("x.mp3"), root.join("Music/Artist/Album/CD1/a.mp3"), album.join("b.mp3")] {
            sized(&f, TRACK_MIN);
        }
        let found = scan(std::slice::from_ref(&root));
        std::fs::remove_dir_all(&root).unwrap();
        let names: Vec<_> = found.iter().map(|e| &*e.title).collect();
        assert_eq!(names, ["a", "b"]);
    }

    /// A file of `len` bytes, holes and all.
    fn sized(f: &std::path::Path, len: u64) {
        std::fs::File::create(f).unwrap().set_len(len).unwrap();
    }
}
