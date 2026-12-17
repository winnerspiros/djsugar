//! Moves a DJ's library between DJ Sugar and other DJ apps. Every format is read into one [`Library`] and written
//! from one: tracks with cues, saved loops, beat grid, tempo, key, rating and colour, and nested playlists.
//! Times are seconds from the start of the file throughout; each format converts its own units at its edge.

mod engine;
mod itunes;
mod mixxx;
mod mp4;
mod pdb;
pub mod places;
mod playlist;
mod rekordbox;
mod serato;
mod sqlite;
mod traktor;
mod virtualdj;
mod xml;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A collection: its tracks, and the lists that hold them by their place in `tracks`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub lists: Vec<List>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    /// Length in seconds; 0 when not known.
    pub secs: f64,
    /// Tempo; 0 when not known.
    pub bpm: f64,
    pub key: Option<Key>,
    /// Stars, 0 to 5.
    pub rating: u8,
    /// The track's colour as 0xRRGGBB.
    pub colour: Option<u32>,
    pub grid: Option<Grid>,
    pub marks: Vec<Mark>,
}

/// A steady beat grid: its tempo and where its first beat is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub bpm: f64,
    pub first: f64,
}

/// A cue point, or a loop when it has an end. `pad` is the hot cue it is on (0 to 7 and on), none for a memory cue.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    pub pad: Option<u8>,
    pub start: f64,
    pub end: Option<f64>,
    pub name: String,
    pub colour: Option<u32>,
}

/// A playlist or crate: the folders it is in, its name, and its tracks in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    pub folders: Vec<String>,
    pub name: String,
    pub tracks: Vec<usize>,
}

impl List {
    /// The folders and name as one line, as an app without folders shows it.
    pub fn full_name(&self) -> String {
        self.folders.iter().chain(std::iter::once(&self.name)).cloned().collect::<Vec<_>>().join(" / ")
    }
}

impl Library {
    /// The place of the track at `path`, adding a blank one when there is none yet.
    pub fn track(&mut self, path: PathBuf) -> usize {
        if let Some(i) = self.tracks.iter().position(|t| same_file(&t.path, &path)) {
            return i;
        }
        self.tracks.push(Track { path, ..Track::default() });
        self.tracks.len() - 1
    }

    /// Tracks by their path as compared, for many lookups.
    pub(crate) fn by_path(&self) -> HashMap<String, usize> {
        self.tracks.iter().enumerate().map(|(i, t)| (path_key(&t.path), i)).collect()
    }

    /// How many cues and loops there are in all.
    pub fn marks(&self) -> usize {
        self.tracks.iter().map(|t| t.marks.len()).sum()
    }
}

/// A musical key: its tonic (C is 0, C sharp 1 ... B 11) and whether it is minor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub tonic: u8,
    pub minor: bool,
}

const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

impl Key {
    pub fn new(tonic: u8, minor: bool) -> Self {
        Self { tonic: tonic % 12, minor }
    }

    /// Reads a key however an app writes it: `Am`, `F#m`, `Bbmin`, `C major`, Camelot `8A` or Open Key `1m`.
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim();
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 {
            let n: u8 = t[..digits].parse().ok().filter(|n| (1..=12).contains(n))?;
            return match &t[digits..] {
                "A" | "a" => Some(Self::camelot(n, true)),
                "B" | "b" => Some(Self::camelot(n, false)),
                // Open Key is Camelot turned five steps round: 1d is C, 1m A minor.
                "m" => Some(Self::camelot((n + 6) % 12 + 1, true)),
                "d" => Some(Self::camelot((n + 6) % 12 + 1, false)),
                _ => None,
            };
        }
        let mut chars = t.chars();
        let letter = chars.next()?.to_ascii_uppercase();
        let base =
            [('C', 0), ('D', 2), ('E', 4), ('F', 5), ('G', 7), ('A', 9), ('B', 11)].iter().find(|n| n.0 == letter)?.1;
        let rest = chars.as_str();
        let (shift, rest) = match rest.chars().next() {
            Some('#' | '\u{266F}') => (1, &rest[rest.chars().next().map_or(0, char::len_utf8)..]),
            Some('b' | '\u{266D}') => (11, &rest[rest.chars().next().map_or(0, char::len_utf8)..]),
            _ => (0, rest),
        };
        let mode = rest.trim().to_ascii_lowercase();
        let minor = match mode.as_str() {
            "" | "maj" | "major" => false,
            "m" | "min" | "minor" => true,
            _ => return None,
        };
        Some(Self::new((base + shift) % 12, minor))
    }

    /// The key at Camelot number `n` (1 to 12), A for minor.
    pub fn camelot(n: u8, minor: bool) -> Self {
        // 8B is C and each step is a fifth up; 8A is A minor, its relative.
        let tonic = ((i32::from(n) - 8) * 7).rem_euclid(12) as u8;
        Self::new(if minor { tonic + 9 } else { tonic }, minor)
    }

    pub fn camelot_number(self) -> u8 {
        let major = if self.minor { (self.tonic + 3) % 12 } else { self.tonic };
        ((i32::from(major) * 7 + 7).rem_euclid(12) + 1) as u8
    }

    pub fn name(self) -> String {
        format!("{}{}", NOTES[usize::from(self.tonic)], if self.minor { "m" } else { "" })
    }
}

/// The app a library comes from or goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Rekordbox,
    Serato,
    Traktor,
    Engine,
    VirtualDj,
    Itunes,
    Mixxx,
    M3u,
    Pls,
}

impl Format {
    pub const ALL: [Format; 9] = [
        Format::Rekordbox,
        Format::Serato,
        Format::Traktor,
        Format::Engine,
        Format::VirtualDj,
        Format::Itunes,
        Format::Mixxx,
        Format::M3u,
        Format::Pls,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Format::Rekordbox => "rekordbox",
            Format::Serato => "Serato DJ",
            Format::Traktor => "Traktor",
            Format::Engine => "Engine DJ",
            Format::VirtualDj => "VirtualDJ",
            Format::Itunes => "iTunes / Music",
            Format::Mixxx => "Mixxx",
            Format::M3u => "M3U playlists",
            Format::Pls => "PLS playlists",
        }
    }

    /// A short word for keeping which app an export went to.
    pub fn word(self) -> &'static str {
        match self {
            Format::Rekordbox => "rekordbox",
            Format::Serato => "serato",
            Format::Traktor => "traktor",
            Format::Engine => "engine",
            Format::VirtualDj => "virtualdj",
            Format::Itunes => "itunes",
            Format::Mixxx => "mixxx",
            Format::M3u => "m3u",
            Format::Pls => "pls",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.word() == word)
    }

    /// Writing goes into the app's own library where it is (true), or into a file of its own to hand over.
    pub fn in_place(self) -> bool {
        matches!(self, Format::Serato | Format::Engine | Format::VirtualDj | Format::Mixxx)
    }

    /// The name of the file written for an app that is handed a file.
    pub fn file_name(self) -> &'static str {
        match self {
            Format::Rekordbox => "rekordbox.xml",
            Format::Traktor => "collection.nml",
            Format::Itunes => "iTunes Library.xml",
            Format::Pls => "playlists-pls",
            _ => "playlists-m3u",
        }
    }

    /// What a file is, from its name and, for XML, its first lines.
    pub fn of(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        Some(match ext {
            "nml" => Format::Traktor,
            "m3u" | "m3u8" => Format::M3u,
            "pls" => Format::Pls,
            "crate" => Format::Serato,
            "db" => Format::Engine,
            "sqlite" => Format::Mixxx,
            "pdb" => Format::Rekordbox,
            "xml" => {
                let mut head = vec![0; 4096];
                let n = std::io::Read::read(&mut std::fs::File::open(path).ok()?, &mut head).ok()?;
                let head = String::from_utf8_lossy(&head[..n]);
                if head.contains("<DJ_PLAYLISTS") {
                    Format::Rekordbox
                } else if head.contains("<VirtualDJ_Database") {
                    Format::VirtualDj
                } else if head.contains("<plist") {
                    Format::Itunes
                } else {
                    return None;
                }
            }
            _ if path.join("PIONEER/rekordbox/export.pdb").is_file() => Format::Rekordbox,
            _ if name == "database v2" || path.is_dir() && path.join("database V2").is_file() => Format::Serato,
            _ => return None,
        })
    }
}

/// What reading may leave out.
#[derive(Clone, Copy, Debug)]
pub struct Want {
    /// Cues and grids kept in the audio files themselves (Serato's): reading them opens every file.
    pub file_tags: bool,
}

/// Reads the library at `path`, which is a file or folder of the app `format`.
pub fn read(format: Format, path: &Path, want: Want) -> Result<Library, String> {
    let fail = |e: String| format!("{}: {e}", path.display());
    match format {
        Format::Rekordbox if pdb::is(path) => pdb::read(path),
        Format::Rekordbox => rekordbox::read(path),
        Format::Traktor => traktor::read(path),
        Format::Itunes => itunes::read(path),
        Format::VirtualDj => virtualdj::read(path),
        Format::Serato => serato::read(path, want.file_tags),
        Format::Engine => engine::read(path),
        Format::Mixxx => mixxx::read(path),
        Format::M3u | Format::Pls => playlist::read(path),
    }
    .map_err(fail)
}

/// What writing did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    pub tracks: usize,
    pub lists: usize,
    /// Tracks the app does not have yet, so got nothing; it takes them in when it next looks in their folder.
    pub missing: usize,
    /// Where it went.
    pub to: PathBuf,
}

/// Writes `lib` for `format` at `path`: the app's library file or folder for one written in place, else the file
/// (or the folder, for playlist files) to make.
pub fn write(format: Format, lib: &Library, path: &Path) -> Result<Written, String> {
    let fail = |e: String| format!("{}: {e}", path.display());
    match format {
        Format::Rekordbox => rekordbox::write(lib, path),
        Format::Traktor => traktor::write(lib, path),
        Format::Itunes => itunes::write(lib, path),
        Format::VirtualDj => virtualdj::write(lib, path),
        Format::Serato => serato::write(lib, path),
        Format::Engine => engine::write(lib, path),
        Format::Mixxx => mixxx::write(lib, path),
        Format::M3u | Format::Pls => playlist::write(lib, path, format == Format::Pls),
    }
    .map(|mut w| {
        w.to = path.to_path_buf();
        w
    })
    .map_err(fail)
}

/// Keeps a copy of `file` beside it before it is changed: `<name>.djsugar-backup`, replacing the last.
pub(crate) fn back_up(file: &Path) -> Result<(), String> {
    if !file.is_file() {
        return Ok(());
    }
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".djsugar-backup");
    std::fs::copy(file, file.with_file_name(name)).map(|_| ()).map_err(|e| format!("could not keep a copy: {e}"))
}

/// Writes `bytes` to `file` whole or not at all: into a file beside it first, then moved over it.
pub(crate) fn write_whole(file: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    let part = file.with_file_name(name);
    std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, file)).map_err(|e| e.to_string())
}

/// A path as text that compares equal however it was written: `\` as `/`, `.` and `..` worked out, and letters'
/// case ignored where the file systems ignore it.
pub(crate) fn path_key(path: &Path) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let text = path.to_string_lossy().replace('\\', "/");
    for part in text.split('/') {
        match part {
            "." => {}
            ".." if parts.last().is_some_and(|p| !p.is_empty()) => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let joined = parts.join("/");
    if cfg!(any(windows, target_os = "macos")) { joined.to_lowercase() } else { joined }
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

/// A `file://` URL's path, as rekordbox and iTunes write them.
pub(crate) fn from_url(url: &str) -> PathBuf {
    let rest = url.strip_prefix("file://").unwrap_or(url);
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (bytes.get(i + 1).and_then(|&b| hex(b)), bytes.get(i + 2).and_then(|&b| hex(b)))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    // `/C:/Music/a.mp3` is a Windows path.
    let windows = text.len() > 2 && text.as_bytes()[2] == b':' && text.starts_with('/');
    PathBuf::from(if windows { text[1..].to_string() } else { text })
}

/// A path as a `file://localhost/` URL, each byte that is not plain escaped.
pub(crate) fn to_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://localhost");
    if !text.starts_with('/') {
        out.push('/');
    }
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// The colour nearest to `rgb` of a palette, by its place.
pub(crate) fn nearest(palette: &[u32], rgb: u32) -> usize {
    let part = |c: u32, s: u32| i64::from((c >> s) & 0xff);
    let dist = |c: u32| (0..3).map(|k| (part(c, 8 * k) - part(rgb, 8 * k)).pow(2)).sum::<i64>();
    (0..palette.len()).min_by_key(|&n| dist(palette[n])).unwrap_or(0)
}

/// Lists in an app with folders, as a tree: each folder's place among the lists of its parent folder kept.
pub(crate) fn folder_order(lists: &[List]) -> Vec<(Vec<String>, Vec<usize>)> {
    let mut folders: Vec<(Vec<String>, Vec<usize>)> = vec![(Vec::new(), Vec::new())];
    for (i, l) in lists.iter().enumerate() {
        for depth in 1..=l.folders.len() {
            let path = l.folders[..depth].to_vec();
            if !folders.iter().any(|f| f.0 == path) {
                folders.push((path, Vec::new()));
            }
        }
        if let Some(f) = folders.iter_mut().find(|f| f.0 == l.folders) {
            f.1.push(i);
        }
    }
    folders
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A library with a bit of everything, for each format to write and read back.
    pub fn sample(dir: &Path) -> Library {
        let file = |n: &str| dir.join(n);
        let a = Track {
            path: file("Daft & Co/Around ö.mp3"),
            title: "Around <the> World".into(),
            artist: "Daft & Co".into(),
            album: "Home".into(),
            genre: "House".into(),
            secs: 241.0,
            bpm: 121.5,
            key: Some(Key::new(9, true)),
            rating: 4,
            colour: Some(0xff0000),
            grid: Some(Grid { bpm: 121.5, first: 0.25 }),
            marks: vec![
                Mark { pad: Some(0), start: 1.5, name: "Drop".into(), colour: Some(0x00ff00), ..Mark::default() },
                Mark { pad: Some(3), start: 30.0, end: Some(34.0), name: "Loop".into(), ..Mark::default() },
                Mark { pad: None, start: 60.25, ..Mark::default() },
            ],
        };
        let b =
            Track { path: file("b.flac"), title: "B".into(), artist: "Someone".into(), secs: 90.0, ..Track::default() };
        Library {
            tracks: vec![a, b],
            lists: vec![
                List { folders: vec![], name: "Warm up".into(), tracks: vec![1, 0] },
                List { folders: vec!["Gigs".into(), "2026".into()], name: "Friday".into(), tracks: vec![0] },
            ],
        }
    }

    #[test]
    fn keys_read_every_way_they_are_written() {
        let am = Key::new(9, true);
        for t in ["Am", "A min", "8A", "1m", "amin"] {
            assert_eq!(Key::parse(t), Some(am), "{t}");
        }
        assert_eq!(Key::parse("F#m"), Some(Key::new(6, true)));
        assert_eq!(Key::parse("Bb"), Some(Key::new(10, false)));
        assert_eq!(Key::parse("8B"), Some(Key::new(0, false)));
        assert_eq!(Key::parse("1d"), Some(Key::new(0, false)));
        for n in 1..=12 {
            assert_eq!(Key::camelot(n, true).camelot_number(), n);
            assert_eq!(Key::camelot(n, false).camelot_number(), n);
        }
        assert_eq!(Key::parse("H"), None);
    }

    #[test]
    fn urls_round_trip() {
        for p in ["/Users/me/Music/a b&ö#.mp3", "C:/Music/x.mp3"] {
            assert_eq!(from_url(&to_url(Path::new(p))), PathBuf::from(p));
        }
        assert_eq!(from_url("file:///m/a%20b.mp3"), PathBuf::from("/m/a b.mp3"));
    }
}
