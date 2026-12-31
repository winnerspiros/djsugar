//! What Create's browser finds: folders walked for sounds, MIDI files and projects on a thread of their own, what
//! a sound's name says of it (its kind, tempo and key), and the ones starred and used lately.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// The most files an index keeps, and how deep it goes.
const MOST: usize = 60_000;
const DEEP: usize = 10;
/// Sounds used lately that are remembered.
const RECENT: usize = 60;

/// What a file is to Create.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum What {
    Folder,
    Sound,
    /// A multi-sampled instrument: SFZ or SoundFont.
    Instrument,
    /// A bank of FM sounds, gone into as a folder is.
    Bank,
    Midi,
    Project,
}

/// What `path` is by its ending; None for a file Create has no use for.
pub fn what(path: &Path) -> Option<What> {
    if crate::library::is_audio(path) {
        return Some(What::Sound);
    }
    if super::import::reads(path) {
        return Some(What::Project);
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mid" | "midi" | "rmi" => What::Midi,
        "sfz" | "sf2" => What::Instrument,
        "syx" => What::Bank,
        "json" | "zip" => What::Project,
        _ => return None,
    })
}

/// Kinds of sound told from a name, each with the words that say so.
pub const KINDS: [(&str, &[&str]); 11] = [
    ("Kick", &["kick", "kik", "bd", "bassdrum"]),
    ("Snare", &["snare", "snr", "sd", "rim", "rimshot"]),
    ("Clap", &["clap", "clp", "snap"]),
    ("Hat", &["hat", "hats", "hh", "hihat", "hihats", "openhat", "closedhat", "ohh", "chh"]),
    ("Cymbal", &["cymbal", "crash", "ride", "splash"]),
    (
        "Perc",
        &[
            "perc",
            "percs",
            "percussion",
            "tom",
            "toms",
            "shaker",
            "conga",
            "bongo",
            "tamb",
            "tambourine",
            "cowbell",
            "clave",
        ],
    ),
    ("808", &["808", "808s"]),
    ("Bass", &["bass", "sub", "reese"]),
    ("Loop", &["loop", "loops", "break", "breaks", "groove", "toploop"]),
    ("Vocal", &["vocal", "vocals", "vox", "voice", "acapella", "acappella", "chant", "adlib", "adlibs"]),
    (
        "FX",
        &[
            "fx",
            "sfx",
            "riser",
            "impact",
            "sweep",
            "downlifter",
            "uplifter",
            "noise",
            "transition",
            "reverse",
            "whoosh",
        ],
    ),
];

/// What a name says of a sound.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Told {
    /// By place in [`KINDS`].
    pub kind: Option<u8>,
    pub bpm: Option<f32>,
    /// Tonic, 0 for C, and whether minor.
    pub key: Option<(u8, bool)>,
}

/// The words of a name: letters and figures apart from the rest, a run-together word cut where its case changes.
fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut last = ' ';
    for c in name.chars() {
        let cut = !c.is_alphanumeric() && c != '#' || last.is_lowercase() && c.is_uppercase();
        if cut && !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() || c == '#' {
            word.push(c);
        }
        last = c;
    }
    out.extend((!word.is_empty()).then_some(word));
    out
}

/// The key a word names: "C#m", "Bb", "Amin"; none when it is another word.
fn key_of_name(w: &str) -> Option<(u8, bool)> {
    let mut c = w.chars();
    let tonic = match c.next()? {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = c.as_str();
    let (tonic, rest) = match (rest.strip_prefix('#'), rest.strip_prefix('b')) {
        (Some(r), _) => (tonic + 1, r),
        (_, Some(r)) => (tonic + 11, r),
        _ => (tonic, rest),
    };
    let minor = match rest {
        "" | "maj" | "Maj" | "major" | "M" => false,
        "m" | "min" | "Min" | "minor" => true,
        _ => return None,
    };
    Some((tonic % 12, minor))
}

/// Reads a sound's kind, tempo and key from its name, and its kind from its folder's when the name tells none.
pub fn told(name: &str, folder: &str) -> Told {
    let ws = words(name);
    let low: Vec<String> = ws.iter().map(|w| w.to_lowercase()).collect();
    let kind_in = |low: &[String]| {
        KINDS.iter().position(|(_, says)| {
            low.iter().any(|w| {
                let bare = w.trim_end_matches(|c: char| c.is_ascii_digit());
                // One, several, or numbered: "Claps", "clap 3", "clap3".
                [w.as_str(), bare, bare.trim_end_matches('s')].iter().any(|w| says.contains(w))
            })
        })
    };
    let kind = kind_in(&low).or_else(|| kind_in(&words(folder).iter().map(|w| w.to_lowercase()).collect::<Vec<_>>()));
    let number = |w: &str| w.parse::<f32>().ok().filter(|b| (50.0..=220.0).contains(b));
    let bpm = low.iter().enumerate().find_map(|(i, w)| {
        let next = low.get(i + 1).is_some_and(|n| n == "bpm");
        let before = i > 0 && low[i - 1] == "bpm";
        w.strip_suffix("bpm").and_then(number).or_else(|| number(w).filter(|_| next || before))
    });
    // A bare number is a tempo when it is the only one that could be, and no drum machine's name.
    let bpm = bpm.or_else(|| {
        let all: Vec<f32> = low
            .iter()
            .filter(|w| !matches!(w.as_str(), "606" | "707" | "808" | "909"))
            .filter_map(|w| number(w))
            .collect();
        match all[..] {
            [one] if ws.iter().any(|w| w.len() >= 2 && number(w) == Some(one)) => Some(one),
            _ => None,
        }
    });
    let key = ws.iter().enumerate().rev().find_map(|(i, w)| {
        let next = low.get(i + 1).map(String::as_str);
        match (key_of_name(w), next) {
            (Some((t, false)), Some("min" | "minor" | "m")) => Some((t, true)),
            (Some((t, _)), Some("maj" | "major")) => Some((t, false)),
            // A lone letter is a word, or the name of a take, more often than a key.
            (Some(_), _) if w.len() == 1 => None,
            (k, _) => k,
        }
    });
    Told { kind: kind.map(|k| k as u8), bpm, key }
}

/// Whether what is told of a sound sits with a song at `bpm` in (`root`, `minor`): a tempo within reach of a
/// stretch, at the same or half or double time, and a key that shares its notes. What is not told is let by.
pub fn fits(t: Told, bpm: f32, root: u8, minor: bool) -> bool {
    let tempo = t.bpm.is_none_or(|b| [0.5, 1.0, 2.0].iter().any(|k| (b * k / bpm.max(1.0) - 1.0).abs() <= 0.08));
    // The relative major's tonic names a key's notes.
    let notes = |(t, m): (u8, bool)| if m { (t + 3) % 12 } else { t % 12 };
    tempo && t.key.is_none_or(|k| notes(k) == notes((root, minor)))
}

/// A file the browser lists.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub what: What,
    pub told: Told,
    /// The name and folder in small letters, for the search.
    text: Box<str>,
}

impl Found {
    pub fn new(path: PathBuf, what: What) -> Found {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let folder = path.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy();
        let told = if what == What::Sound { told(&name, &folder) } else { Told::default() };
        let text = format!("{name} {folder}").to_lowercase().into();
        Found { path, what, told, text }
    }

    pub fn name(&self) -> String {
        let name = if self.what == What::Folder { self.path.file_name() } else { self.path.file_stem() };
        name.unwrap_or(self.path.as_os_str()).to_string_lossy().into_owned()
    }

    /// Whether every word of `words` (small letters) is in its name or its folder's.
    pub fn says(&self, words: &str) -> bool {
        words.split_whitespace().all(|w| self.text.contains(w))
    }
}

/// What is in one folder: the folders first, then the files, each by name.
pub fn folder(dir: &Path) -> Vec<Found> {
    let mut out: Vec<Found> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            let path = e.path();
            let kind = if path.is_dir() { What::Folder } else { what(&path)? };
            Some(Found::new(path, kind))
        })
        .collect();
    out.sort_by(|a, b| (a.what != What::Folder).cmp(&(b.what != What::Folder)).then_with(|| a.text.cmp(&b.text)));
    out
}

/// The sounds of the FM bank at `path`, in its order; none if it is not one.
pub fn bank(path: &Path) -> Vec<djsugar_studio::instrument::fm::bank::Voice> {
    // Other makers' settings share the ending, and some are huge.
    const MOST: u64 = 1 << 20;
    if std::fs::metadata(path).map_or(true, |m| m.len() > MOST) {
        return Vec::new();
    }
    std::fs::read(path).map(|b| djsugar_studio::instrument::fm::bank::read(&b)).unwrap_or_default()
}

/// Every file under the places given, found on a thread of its own.
#[derive(Clone, Debug, Default)]
pub struct Index {
    found: Arc<Mutex<Arc<Vec<Found>>>>,
    /// How many files so far, and whether the walk is over.
    pub count: Arc<AtomicUsize>,
    pub done: Arc<AtomicBool>,
}

/// Walks `places` for files, `each` told of the files found so far every so often.
pub(super) fn walk(places: &[PathBuf], mut each: impl FnMut(&[Found])) -> Vec<Found> {
    let (mut out, mut seen) = (Vec::new(), std::collections::HashSet::new());
    let mut todo: Vec<(PathBuf, usize)> = places.iter().rev().map(|p| (p.clone(), 0)).collect();
    while let Some((dir, depth)) = todo.pop() {
        // A place inside another is walked once.
        if !seen.insert(dir.clone()) {
            continue;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() {
                if depth < DEEP {
                    todo.push((path, depth + 1));
                }
            } else if let Some(w) = what(&path) {
                out.push(Found::new(path, w));
                if out.len().is_power_of_two() {
                    each(&out);
                }
                if out.len() >= MOST {
                    return out;
                }
            }
        }
    }
    out
}

impl Index {
    /// Starts walking `places`; what is found shows as it comes.
    pub fn start(places: Vec<PathBuf>) -> Index {
        let index = Index::default();
        let i = index.clone();
        let put = move |v: &[Found]| {
            let v = Arc::new(v.to_vec());
            i.count.store(v.len(), Ordering::Relaxed);
            if let Ok(mut f) = i.found.lock() {
                *f = v;
            }
        };
        let done = index.done.clone();
        let made = std::thread::Builder::new().name("create-browse".into()).spawn(move || {
            djsugar_engine::background::lower_priority();
            let mut all = walk(&places, &put);
            all.sort_by(|a, b| a.text.cmp(&b.text));
            put(&all);
            done.store(true, Ordering::Release);
        });
        if made.is_err() {
            index.done.store(true, Ordering::Release);
        }
        index
    }

    pub fn all(&self) -> Arc<Vec<Found>> {
        self.found.lock().map(|f| f.clone()).unwrap_or_default()
    }
}

/// What is starred and what was used lately, kept as lines of text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub stars: Vec<String>,
    pub recent: Vec<String>,
}

impl Kept {
    pub fn parse(text: &str) -> Kept {
        let of = |mark: &str| text.lines().filter_map(|l| l.strip_prefix(mark)).map(str::to_owned).collect();
        Kept { stars: of("* "), recent: of("- ") }
    }

    pub fn text(&self) -> String {
        let line = |mark: &'static str| move |s: &String| format!("{mark} {s}\n");
        self.stars.iter().map(line("*")).chain(self.recent.iter().map(line("-"))).collect()
    }

    /// Whether `key` is starred.
    pub fn starred(&self, key: &str) -> bool {
        self.stars.iter().any(|s| s == key)
    }

    pub fn star(&mut self, key: &str) {
        match self.stars.iter().position(|s| s == key) {
            Some(i) => {
                self.stars.remove(i);
            }
            None => self.stars.push(key.to_owned()),
        }
    }

    pub fn used(&mut self, key: &str) {
        self.recent.retain(|s| s != key);
        self.recent.insert(0, key.to_owned());
        self.recent.truncate(RECENT);
    }
}

/// Where sounds are looked for: Create's own takes, stems and exports, the player's downloads and music, and the
/// starred folders, each with the name it is shown by.
pub fn places(kept: &Kept) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut put = |name: &str, dir: PathBuf| {
        if dir.is_dir() && !out.iter().any(|o| o.1 == dir) {
            out.push((name.to_owned(), dir));
        }
    };
    for s in kept.stars.iter().map(PathBuf::from).filter(|p| p.is_dir()) {
        let name = s.file_name().unwrap_or_default().to_string_lossy().into_owned();
        put(&name, s);
    }
    if let Some(d) = super::projects_dir() {
        put("Projects", d.clone());
        put("Takes", d.join("takes"));
        put("Stems made here", d.join("stems"));
        put("Wavetables", d.join("wavetables"));
    }
    if let Some(d) = crate::store::dir() {
        put("Pad sounds", d.join("samples"));
    }
    put("Exports", crate::prepare::mix::export::default_dir());
    if let Some(home) = std::env::var_os("HOME") {
        for (name, dir) in [("Downloads", "Downloads"), ("Samples", "Samples"), ("Documents", "Documents")] {
            put(name, PathBuf::from(&home).join(dir));
        }
    }
    if cfg!(target_os = "android") {
        put("Downloads", "/storage/emulated/0/Download".into());
    }
    for d in crate::library::roots() {
        let name = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        put(if name == "0" { "Phone storage" } else { &name }, d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_tells_a_sounds_kind_tempo_and_key() {
        let t = |n: &str| told(n, "");
        let kind = |n: &str| t(n).kind.map(|k| KINDS[usize::from(k)].0);
        assert_eq!(kind("KSHMR_Kick_12"), Some("Kick"));
        assert_eq!(kind("TightSnare03"), Some("Snare"));
        assert_eq!(kind("open hat 2"), Some("Hat"));
        assert_eq!(kind("Bassline Cm"), None, "a bassline is no bass one-shot");
        assert_eq!(told("One 14", "Claps").kind, Some(2), "from its folder");
        assert_eq!((t("Drum Loop 124bpm").bpm, t("BPM 98 keys").bpm), (Some(124.0), Some(98.0)));
        assert_eq!((t("Groove_126_Am").bpm, t("Groove_126_Am").key), (Some(126.0), Some((9, true))));
        assert_eq!((t("Kick 808").bpm, t("Take 100 of 120").bpm), (None, None));
        assert_eq!((t("Pad F# minor").key, t("Stab Bb").key), (Some((6, true)), Some((10, false))));
        assert_eq!((t("A Day In E").key, t("Chord Gmaj7").key), (None, None));
    }

    #[test]
    fn what_fits_a_song_is_near_its_tempo_and_shares_its_notes() {
        let t = |bpm, key| Told { kind: None, bpm, key };
        assert!(fits(t(Some(126.0), Some((9, true))), 124.0, 0, false), "A minor over C major");
        assert!(fits(t(Some(62.0), None), 124.0, 0, false) && fits(Told::default(), 124.0, 0, false));
        assert!(!fits(t(Some(100.0), None), 124.0, 0, false) && !fits(t(None, Some((1, false))), 124.0, 0, false));
    }

    #[test]
    fn folders_are_walked_once_and_searched_by_words() {
        let dir = std::env::temp_dir().join(format!("create-browse-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Drums/.hidden")).unwrap();
        for f in ["Drums/Kick Hard.wav", "Drums/.hidden/x.wav", "tune.mid", "notes.txt", "piano.sfz"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let i = Index::start(vec![dir.clone(), dir.join("Drums")]);
        while !i.done.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        let all = i.all();
        assert_eq!(all.iter().map(Found::name).collect::<Vec<_>>(), ["Kick Hard", "piano", "tune"]);
        assert!(all[0].says("hard drums") && !all[0].says("soft"));
        let here = folder(&dir);
        assert_eq!((here.len(), here[0].what, here[0].name().as_str()), (3, What::Folder, "Drums"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stars_and_recents_are_kept() {
        let mut k = Kept::default();
        k.star("/a b/c.wav");
        k.star("preset Bell");
        k.star("/a b/c.wav");
        (0..RECENT + 5).for_each(|n| k.used(&format!("s{n}")));
        k.used("s20");
        assert_eq!((k.recent.len(), k.recent[0].as_str(), k.starred("preset Bell")), (RECENT, "s20", true));
        assert_eq!(Kept::parse(&k.text()), k);
    }
}
