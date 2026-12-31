//! Per-track memory: beat grid, lock, hot cues (saved loops among them), their colours and the key, kept in one
//! tab separated file in the app data folder and rewritten on change.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

static DIR: OnceLock<PathBuf> = OnceLock::new();

std::thread_local! {
    /// A test's own folder, for this thread only: what it keeps is read back as the next launch would.
    static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Keeps what this test thread writes in `d`, a folder of its own.
#[cfg(test)]
pub fn keep_in(d: Option<PathBuf>) {
    TEST_DIR.with(|t| *t.borrow_mut() = d);
}

#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "Android passes its app folder"))]
pub fn set_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

pub fn dir() -> Option<PathBuf> {
    // A test keeps nothing: it would be over what the one running it has kept.
    if cfg!(test) {
        return TEST_DIR.with(|t| t.borrow().clone());
    }
    if let Some(d) = DIR.get() {
        return Some(d.clone());
    }
    if let Some(d) = std::env::var_os("DJSUGAR_DATA") {
        return Some(d.into());
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))?;
    Some(base.join("djsugar"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Saved {
    pub grid: Option<(f64, f64)>,
    pub locked: bool,
    pub cues: [Option<f64>; 8],
    /// Where each hot cue's loop ends, for one that is a saved loop.
    pub ends: [Option<f64>; 8],
    pub colours: [u8; 8],
    /// Stars, 0 to 5.
    pub rating: u8,
    /// The track's colour, 1 to 8; 0 for none.
    pub colour: u8,
    /// Where the track is in preparation: 0 none, then Inbox, In Prep, Play Ready.
    pub stage: u8,
    /// The key another app or the DJ gave the track, over the one measured.
    pub key: Option<sugar_analysis::Key>,
}

impl Saved {
    fn line(&self, key: &str) -> String {
        let grid = self.grid.map_or_else(|| "-\t-".to_string(), |(b, f)| format!("{b}\t{f}"));
        let frames = |v: &[Option<f64>; 8]| -> String {
            v.iter().map(|c| c.map_or_else(|| "-".into(), |v| format!("{v:.0}"))).collect::<Vec<_>>().join(",")
        };
        let colours: Vec<String> = self.colours.iter().map(u8::to_string).collect();
        let tone = self.key.map_or_else(|| "-".into(), |k| format!("{}{}", k.tonic, if k.minor { "m" } else { "" }));
        format!(
            "{key}\t{grid}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{tone}\n",
            u8::from(self.locked),
            frames(&self.cues),
            colours.join(","),
            self.rating,
            self.colour,
            self.stage,
            frames(&self.ends),
        )
    }

    fn parse(line: &str) -> Option<(String, Self)> {
        let mut f = line.split('\t');
        let key = f.next()?.to_string();
        let bpm = f.next()?.parse().ok();
        let first = f.next()?.parse().ok();
        let locked = f.next()? == "1";
        let mut s = Self { grid: bpm.zip(first), locked, ..Self::default() };
        for (slot, v) in s.cues.iter_mut().zip(f.next()?.split(',')) {
            *slot = v.parse().ok();
        }
        for (slot, v) in s.colours.iter_mut().zip(f.next()?.split(',')) {
            *slot = v.parse().unwrap_or(0);
        }
        // Rating and colour came later; older lines have neither.
        s.rating = f.next().and_then(|v| v.parse().ok()).unwrap_or(0).min(5);
        s.colour = f.next().and_then(|v| v.parse().ok()).unwrap_or(0).min(8);
        s.stage = f.next().and_then(|v| v.parse().ok()).unwrap_or(0).min(3);
        for (slot, v) in s.ends.iter_mut().zip(f.next().unwrap_or("").split(',')) {
            *slot = v.parse().ok();
        }
        s.key = f.next().and_then(|v| {
            let minor = v.ends_with('m');
            let tonic: u8 = v.trim_end_matches('m').parse().ok().filter(|&t| t < 12)?;
            Some(sugar_analysis::Key { tonic, minor })
        });
        Some((key, s))
    }
}

/// Writes of `tracks.tsv` asked for, and the numbers of those not yet done.
static ASKED: AtomicU64 = AtomicU64::new(0);
static UNDONE: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

fn undone() -> std::sync::MutexGuard<'static, Vec<u64>> {
    UNDONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Debug, Default)]
pub struct Store {
    tracks: HashMap<String, Saved>,
    /// Goes up each time a track's saved marks change, so what is counted from them is counted again.
    pub rev: u64,
}

impl Store {
    pub fn open() -> Self {
        let text = dir().and_then(|d| std::fs::read_to_string(d.join("tracks.tsv")).ok()).unwrap_or_default();
        Self::parse(&text)
    }

    fn parse(text: &str) -> Self {
        Self { tracks: text.lines().filter_map(Saved::parse).collect(), rev: 0 }
    }

    pub fn get(&self, key: &str) -> Option<Saved> {
        self.tracks.get(key).copied()
    }

    pub fn put(&mut self, key: &str, s: Saved) {
        self.put_all([(key.to_string(), s)]);
    }

    /// Keeps many at once, written out once.
    pub fn put_all(&mut self, items: impl IntoIterator<Item = (String, Saved)>) {
        let mut changed = false;
        for (key, s) in items {
            if self.tracks.get(&key) != Some(&s) {
                self.tracks.insert(key, s);
                changed = true;
            }
        }
        if !changed {
            return;
        }
        self.rev += 1;
        let text = self.text();
        if let Some(d) = dir() {
            // One write at a time, and only the newest asked for: two at once tore the file or kept the older.
            static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
            // The newest write asked for in each folder, by its number.
            static NEWEST: std::sync::Mutex<Vec<(PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());
            let mine = ASKED.fetch_add(1, Ordering::AcqRel) + 1;
            let newest = |d: &Path| {
                let mut n = NEWEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                match n.iter_mut().find(|x| x.0 == d) {
                    Some(x) => x.1 = x.1.max(mine),
                    None => n.push((d.to_path_buf(), mine)),
                }
            };
            newest(&d);
            undone().push(mine);
            std::thread::spawn(move || {
                let _one = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let latest = NEWEST.lock().is_ok_and(|n| n.iter().any(|x| x.0 == d && x.1 == mine));
                if latest {
                    let _ = std::fs::create_dir_all(&d);
                    let tmp = d.join("tracks.tsv.new");
                    if std::fs::write(&tmp, text).is_ok() {
                        let _ = std::fs::rename(tmp, d.join("tracks.tsv"));
                    }
                }
                undone().retain(|&n| n != mine);
            });
        }
    }

    /// Waits until every change asked for so far is on the disk, however many asked for since are done.
    pub fn flush() {
        let asked = ASKED.load(Ordering::Acquire);
        while undone().iter().any(|&n| n <= asked) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn text(&self) -> String {
        let mut keys: Vec<&String> = self.tracks.keys().collect();
        keys.sort();
        keys.into_iter().map(|k| self.tracks[k].line(k)).collect()
    }
}

/// The user's own pad sounds: every audio file in the `samples` folder of the app's files, by name.
pub fn sounds() -> Vec<(String, PathBuf)> {
    let Some(d) = dir() else { return Vec::new() };
    let mut found: Vec<_> = std::fs::read_dir(d.join("samples"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && djsugar_engine::scan::is_audio(p))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
        .collect();
    found.sort();
    found
}

/// What a pad's sample is written as: a built-in one its file's name after a `=`, one of the user's (past the
/// built-in ones) its file's name after a `/`. Neither mark starts a number, which older lists wrote built-ins as.
fn pad_word(i: usize, built: &[&str], sounds: &[(String, PathBuf)]) -> String {
    let file = i.checked_sub(built.len()).and_then(|n| sounds.get(n)).and_then(|(_, p)| p.file_name()?.to_str());
    match file {
        Some(f) if !f.contains([',', '\n']) => format!("/{f}"),
        Some(_) => format!("={}", built[0]),
        None => format!("={}", built[i.min(built.len() - 1)]),
    }
}

fn pad_of(word: &str, built: &[&str], sounds: &[(String, PathBuf)]) -> Option<usize> {
    if let Some(file) = word.strip_prefix('/') {
        // A sound since taken away leaves the pad on the first sample.
        return Some(
            sounds
                .iter()
                .position(|(_, p)| p.file_name().and_then(|f| f.to_str()) == Some(file))
                .map_or(0, |n| built.len() + n),
        );
    }
    let name = match word.strip_prefix('=') {
        Some(name) => name,
        None => *was(built).get(word.parse::<usize>().ok()?)?,
    };
    let name = REMOVED.iter().find(|r| r.0 == name).map_or(name, |r| r.1);
    Some(built.iter().position(|b| *b == name).unwrap_or(0))
}

/// Built-in samples taken out for sounding the same as another, each with the one kept in its place.
const REMOVED: [(&str, &str); 6] = [
    ("air-horn.ogg", "airhorn.ogg"),
    ("air-horn-club.ogg", "airhorn.ogg"),
    ("reggae-airhorn-single.ogg", "airhorn.ogg"),
    ("dj-airhorn-kingbeatz.ogg", "dj-airhorn.ogg"),
    ("mlg-airhorn.ogg", "dj-airhorn.ogg"),
    ("djsugar/24_chord_stab.ogg", "djsugar/13_stab_minor.wav"),
];

/// The built-in samples in the order older lists counted them by, before the ones in [`REMOVED`] went.
fn was<'a>(built: &[&'a str]) -> Vec<&'a str> {
    let mut all: Vec<&str> = built.iter().copied().chain(REMOVED.iter().map(|r| r.0)).collect();
    all.sort_by_key(|p| (!p.starts_with("djsugar/"), *p));
    all
}

/// The strengths kept between runs: each deck's stems, each deck's effect slots (level and delay) and each sound's
/// strength, volume and delay. One `stems`, `fx` or `sound` line each, tab separated.
#[derive(Debug, Clone, PartialEq)]
pub struct Levels<const N: usize> {
    pub stems: [[f32; 4]; N],
    pub fx: [[(f32, f32); 3]; N],
    /// Sounds by their place in the sample list, with their strength, volume and delay.
    pub sounds: Vec<(usize, [f32; 3])>,
}

impl<const N: usize> Default for Levels<N> {
    fn default() -> Self {
        Self { stems: [[1.0; 4]; N], fx: [[(1.0, 0.0); 3]; N], sounds: Vec::new() }
    }
}

pub fn save_levels<const N: usize>(l: &Levels<N>, built: &[&str], sounds: &[(String, PathBuf)]) {
    let Some(d) = dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("levels.txt"), write_levels(l, built, sounds));
}

pub fn load_levels<const N: usize>(built: &[&str], sounds: &[(String, PathBuf)]) -> Levels<N> {
    let text = dir().and_then(|d| std::fs::read_to_string(d.join("levels.txt")).ok()).unwrap_or_default();
    read_levels(&text, built, sounds)
}

fn write_levels<const N: usize>(l: &Levels<N>, built: &[&str], sounds: &[(String, PathBuf)]) -> String {
    let mut text = format!("{LEVELS_MARK}\n");
    for (d, row) in l.stems.iter().enumerate() {
        text += &format!("stems\t{d}\t{}\n", row.map(|v| format!("{v:.3}")).join("\t"));
    }
    for (d, row) in l.fx.iter().enumerate() {
        for (s, (level, delay)) in row.iter().enumerate() {
            text += &format!("fx\t{d}\t{s}\t{level:.3}\t{delay:.4}\n");
        }
    }
    for (i, v) in &l.sounds {
        text += &format!("sound\t{}\t{}\n", pad_word(*i, built, sounds), v.map(|v| format!("{v:.4}")).join("\t"));
    }
    text
}

fn read_levels<const N: usize>(text: &str, built: &[&str], sounds: &[(String, PathBuf)]) -> Levels<N> {
    let level = |w: &str| w.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
    let mut l = Levels::<N>::default();
    for line in text.lines() {
        let w: Vec<&str> = line.split('\t').collect();
        let at = |k: usize| w.get(k).and_then(|x| x.parse::<usize>().ok());
        match w.first().copied() {
            Some("stems") => {
                if let Some(row) = at(1).and_then(|d| l.stems.get_mut(d)) {
                    for (k, slot) in row.iter_mut().enumerate() {
                        *slot = w.get(k + 2).and_then(|x| level(x)).unwrap_or(1.0);
                    }
                }
            }
            Some("fx") => {
                if let (Some(d), Some(s)) = (at(1), at(2))
                    && let Some(slot) = l.fx.get_mut(d).and_then(|r| r.get_mut(s))
                {
                    *slot = (
                        w.get(3).and_then(|x| level(x)).unwrap_or(1.0),
                        w.get(4).and_then(|x| level(x)).unwrap_or(0.0),
                    );
                }
            }
            Some("sound") => {
                if let Some(i) = w.get(1).and_then(|x| pad_of(x, built, sounds)) {
                    let v = [0.0, 1.0, 0.0];
                    let v: [f32; 3] = std::array::from_fn(|k| w.get(k + 2).and_then(|x| level(x)).unwrap_or(v[k]));
                    l.sounds.retain(|s| s.0 != i);
                    l.sounds.push((i, v));
                }
            }
            _ => {}
        }
    }
    // Older builds kept karaoke's voice taken out as the deck's own and brought songs back without it: a voice
    // found silent in a file from before this mark was karaoke's, so it is whole again.
    if !text.lines().any(|line| line == LEVELS_MARK) {
        for row in &mut l.stems {
            if row[VOICE] == 0.0 {
                row[VOICE] = 1.0;
            }
        }
    }
    l
}

/// The first line of `levels.txt` from builds that keep karaoke's muted voice out of the stems' own levels.
const LEVELS_MARK: &str = "levels\t2";
/// The voice's place among a deck's stems.
const VOICE: usize = 3;

/// Sample assigned to every pad of both decks, one line per deck.
pub fn save_pads<const N: usize>(pads: &[[usize; N]; 2], built: &[&str], sounds: &[(String, PathBuf)]) {
    let Some(d) = dir() else { return };
    let text: String = pads
        .iter()
        .map(|row| row.iter().map(|i| pad_word(*i, built, sounds)).collect::<Vec<_>>().join(",") + "\n")
        .collect();
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("pads.txt"), text);
}

pub fn load_pads<const N: usize>(built: &[&str], sounds: &[(String, PathBuf)]) -> Option<[[usize; N]; 2]> {
    let text = std::fs::read_to_string(dir()?.join("pads.txt")).ok()?;
    let mut out = [[0; N]; 2];
    for (row, line) in out.iter_mut().zip(text.lines()) {
        for (slot, v) in row.iter_mut().zip(line.split(',')) {
            *slot = pad_of(v, built, sounds)?;
        }
    }
    Some(out)
}

/// The pad studio's sounds and the small windows' settings: `float.txt`, the pads' sounds on the first line, then
/// a control a line, its group, name and value tab separated.
pub fn save_float(pads: &[usize], built: &[&str], sounds: &[(String, PathBuf)], values: &[(String, String, f64)]) {
    let Some(d) = dir() else { return };
    let mut text = pads.iter().map(|i| pad_word(*i, built, sounds)).collect::<Vec<_>>().join(",") + "\n";
    for (g, i, v) in values {
        text += &format!("{g}\t{i}\t{v}\n");
    }
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("float.txt"), text);
}

pub type Float = (Vec<usize>, Vec<(String, String, f64)>);

pub fn load_float(built: &[&str], sounds: &[(String, PathBuf)]) -> Option<Float> {
    let text = std::fs::read_to_string(dir()?.join("float.txt")).ok()?;
    let mut lines = text.lines();
    let pads = lines.next()?.split(',').map(|w| pad_of(w, built, sounds).unwrap_or(0)).collect();
    let values = lines
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some((f.next()?.to_owned(), f.next()?.to_owned(), f.next()?.parse().ok().filter(|v: &f64| v.is_finite())?))
        })
        .collect();
    Some((pads, values))
}

/// Mi bulbs added, one per line: the name, then its address and token, so they open again on the next start.
pub fn save_mi_bulbs(bulbs: &[(String, Vec<String>)]) {
    save_lists("mibulbs.tsv", bulbs);
}

pub fn load_mi_bulbs() -> Vec<(String, Vec<String>)> {
    load_lists("mibulbs.tsv")
}

/// The fixtures patched, one per line: the name, then its make, place and channels.
pub fn save_rig(rows: &[(String, Vec<String>)]) {
    save_lists("rig.tsv", rows);
}

/// None when no rig was ever kept.
pub fn load_rig() -> Option<Vec<(String, Vec<String>)>> {
    dir()?.join("rig.tsv").is_file().then(|| load_lists("rig.tsv"))
}

/// The lighting gear's setup, one row per thing: pixel layouts, channel fixes, swaps and the MIDI map.
pub fn save_gear(rows: &[(String, Vec<String>)]) {
    save_lists("gear.tsv", rows);
}

pub fn load_gear() -> Vec<(String, Vec<String>)> {
    load_lists("gear.tsv")
}

/// Where home lamps and effect devices stand on the stage, one per line: kind and name, place and pose.
pub fn save_stage(rows: &[(String, Vec<String>)]) {
    save_lists("stage.tsv", rows);
}

pub fn load_stage() -> Vec<(String, Vec<String>)> {
    load_lists("stage.tsv")
}

/// The audio, DJ and microphone gear on the stage, one per line: its name, kind, place, pose, binding and
/// settings.
pub fn save_room(rows: &[(String, Vec<String>)]) {
    save_lists("room.tsv", rows);
}

pub fn load_room() -> Vec<(String, Vec<String>)> {
    load_lists("room.tsv")
}

/// Special effect devices, one per line: the name, then its setup.
pub fn save_sfx(devices: &[(String, Vec<String>)]) {
    save_lists("sfx.tsv", devices);
}

pub fn load_sfx() -> Vec<(String, Vec<String>)> {
    load_lists("sfx.tsv")
}

/// The lamps' settings, one per line: the lamp's own name, then its name shown, role, cap and in-show.
pub fn save_lamp_sets(rows: &[(String, Vec<String>)]) {
    save_lists("lampsets.tsv", rows);
}

pub fn load_lamp_sets() -> Vec<(String, Vec<String>)> {
    load_lists("lampsets.tsv")
}

/// The lighting switches (lamps follow the show, start with the music, guard, rate, strobe cap) as `key=value`.
pub fn save_lighting(text: &str) {
    let Some(d) = dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("lighting.txt"), text);
}

/// The listener's equalizer (see `listen::equalizer::Kept`) as `key=value` lines.
pub fn save_equalizer(text: &str) {
    let Some(d) = dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("equalizer.txt"), text);
}

pub fn load_equalizer() -> String {
    dir().and_then(|d| std::fs::read_to_string(d.join("equalizer.txt")).ok()).unwrap_or_default()
}

pub fn load_lighting() -> String {
    dir().and_then(|d| std::fs::read_to_string(d.join("lighting.txt")).ok()).unwrap_or_default()
}

/// The lamp show's settings as `key=value` lines.
pub fn save_lamp_show(text: &str) {
    let Some(d) = dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("lampshow.txt"), text);
}

pub fn load_lamp_show() -> String {
    dir().and_then(|d| std::fs::read_to_string(d.join("lampshow.txt")).ok()).unwrap_or_default()
}

/// Playlists, one per line: the name, then the tracks, tab separated.
pub fn save_playlists(lists: &[(String, Vec<String>)]) {
    save_lists("playlists.tsv", lists);
}

pub fn load_playlists() -> Vec<(String, Vec<String>)> {
    load_lists("playlists.tsv")
}

/// Automix's list, a track per line: its key, then its title and artist.
pub fn save_queue(queue: &[(String, Vec<String>)]) {
    save_lists("automix.tsv", queue);
}

pub fn load_queue() -> Vec<(String, Vec<String>)> {
    load_lists("automix.tsv")
}

/// The Sidelist, kept as Automix's list is.
pub fn save_sidelist(list: &[(String, Vec<String>)]) {
    save_lists("sidelist.tsv", list);
}

pub fn load_sidelist() -> Vec<(String, Vec<String>)> {
    load_lists("sidelist.tsv")
}

/// Tracks linked by hand: each track's key, then its partners'.
pub fn save_links(links: &[(String, Vec<String>)]) {
    save_lists("links.tsv", links);
}

pub fn load_links() -> Vec<(String, Vec<String>)> {
    load_lists("links.tsv")
}

/// Tracks played one after another, kept as links are.
pub fn save_played(played: &[(String, Vec<String>)]) {
    save_lists("played.tsv", played);
}

pub fn load_played() -> Vec<(String, Vec<String>)> {
    load_lists("played.tsv")
}

/// Tags, kept as playlists are: each a name and the tracks it is on.
pub fn save_tags(tags: &[(String, Vec<String>)]) {
    save_lists("tags.tsv", tags);
}

pub fn load_tags() -> Vec<(String, Vec<String>)> {
    load_lists("tags.tsv")
}

pub fn save_genres(genres: &[(String, Vec<String>)]) {
    save_lists("genres-3.tsv", genres);
}

pub fn load_genres() -> Vec<(String, Vec<String>)> {
    load_lists("genres-3.tsv")
}

/// The keys moved from where they shipped: each the shipped key and the key its action is on now.
pub fn save_keys(binds: &[(char, Option<crate::chord::Chord>)]) {
    let saved = |c: Option<crate::chord::Chord>| c.map_or_else(|| "none".to_owned(), crate::chord::Chord::save);
    let lists: Vec<_> = binds.iter().map(|b| (b.0.to_string(), vec![saved(b.1)])).collect();
    save_lists("keys.tsv", &lists);
}

/// The keys the DJ moved; a single character saved by earlier versions reads as that key alone.
pub fn load_keys() -> crate::settings::Bound {
    keys_from(load_lists("keys.tsv"))
}

fn keys_from(lists: Vec<(String, Vec<String>)>) -> crate::settings::Bound {
    let pair = |(a, b): (String, Vec<String>)| {
        let k = b.first()?;
        Some((a.chars().next()?, if k == "none" { None } else { crate::chord::Chord::parse(k) }))
    };
    lists.into_iter().filter_map(pair).collect()
}

/// The view the app was left on, for it to open on again; written as it changes, so a forced close keeps it.
pub fn save_view(name: &str) {
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("view.txt"), name);
    }
}

pub fn load_view() -> Option<String> {
    std::fs::read_to_string(dir()?.join("view.txt")).ok().map(|s| s.trim().to_owned())
}

/// The waveforms' zoom as the DJ left it.
pub fn save_wave_zoom(zoom: &str) {
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("wave-zoom.txt"), zoom);
    }
}

pub fn load_wave_zoom() -> Option<String> {
    std::fs::read_to_string(dir()?.join("wave-zoom.txt")).ok()
}

/// The size the DJ left the search box at.
pub fn save_find_size(size: &str) {
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("search-box.txt"), size);
    }
}

pub fn load_find_size() -> Option<String> {
    std::fs::read_to_string(dir()?.join("search-box.txt")).ok()
}

/// The DJ view's split and the sidebar's width as the DJ left them.
pub fn save_panes(text: &str) {
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("panes.txt"), text);
    }
}

pub fn load_panes() -> Option<String> {
    std::fs::read_to_string(dir()?.join("panes.txt")).ok()
}

/// Tracks got from the streaming services, each a file with its title, artist and service.
pub fn save_streamed(tracks: &[(String, Vec<String>)]) {
    save_lists("streamed.tsv", tracks);
}

pub fn load_streamed() -> Vec<(String, Vec<String>)> {
    load_lists("streamed.tsv")
}

/// Online songs put on playlists before their files came, a song per line: its `net:` key, then its title,
/// artist, length in seconds, picture's address and length as shown.
pub fn save_net_songs(songs: &[(String, Vec<String>)]) {
    save_lists("netsongs.tsv", songs);
}

pub fn load_net_songs() -> Vec<(String, Vec<String>)> {
    load_lists("netsongs.tsv")
}

/// A playlist as M3U text: each track's artist and title, then where its file is.
fn m3u(tracks: &[(&str, &str, &Path)]) -> String {
    let mut text = String::from("#EXTM3U\n");
    for (artist, title, path) in tracks {
        let by = if artist.is_empty() { String::new() } else { format!("{artist} - ") };
        text += &format!("#EXTINF:-1,{by}{title}\n{}\n", path.display());
    }
    text
}

/// Writes a playlist into the `exports` folder of the app's files, named after it; the file written.
pub fn export(name: &str, tracks: &[(&str, &str, &Path)]) -> Option<PathBuf> {
    let d = dir()?.join("exports");
    std::fs::create_dir_all(&d).ok()?;
    let safe: String =
        name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let file = d.join(format!("{}.m3u8", safe.trim()));
    std::fs::write(&file, m3u(tracks)).ok()?;
    Some(file)
}

fn save_lists(file: &str, lists: &[(String, Vec<String>)]) {
    let Some(d) = dir() else { return };
    let text: String = lists
        .iter()
        .map(|(n, keys)| {
            std::iter::once(n.as_str()).chain(keys.iter().map(String::as_str)).collect::<Vec<_>>().join("\t") + "\n"
        })
        .collect();
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join(file), text);
}

fn load_lists(file: &str) -> Vec<(String, Vec<String>)> {
    let text = dir().and_then(|d| std::fs::read_to_string(d.join(file)).ok()).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some((f.next()?.to_string(), f.map(str::to_string).collect()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_saved_by_earlier_versions_load_as_keys_alone() {
        use crate::chord::Chord;
        let old = |a: &str, k: &str| (a.to_owned(), vec![k.to_owned()]);
        let got = keys_from(vec![old("d", "p"), old("t", "\0"), old("V", "\\"), old("F", "ctrl+shift+g")]);
        let want = [
            ('d', Some(Chord::char('p'))),
            ('t', None),
            ('V', Some(Chord::char('\\'))),
            ('F', Some(Chord::char('g').ctrl().shift())),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn levels_read_back_as_kept_and_full_where_missing() {
        let built = ["djsugar/01_kick.wav", "horn.ogg"];
        let mut l = Levels::<4>::default();
        l.stems[0] = [0.25, 1.0, 0.5, 0.0];
        l.fx[1][2] = (0.5, 0.75);
        l.sounds.push((1, [0.3, 0.8, 0.25]));
        let text = write_levels(&l, &built, &[]);
        assert_eq!(read_levels::<4>(&text, &built, &[]), l);
        let broken = read_levels::<4>("stems\t1\t0.8\tbad\nfx\t9\t0\t0.1\t0.1\n", &built, &[]);
        assert_eq!(broken.stems[1], [0.8, 1.0, 1.0, 1.0], "what cannot be read plays full");
        assert_eq!(broken.fx, Levels::<4>::default().fx, "a deck past the last is passed over");
        assert_eq!(read_levels::<2>("", &built, &[]), Levels::default());
    }

    #[test]
    fn a_voice_left_muted_by_karaoke_in_an_older_build_comes_back() {
        let old = read_levels::<2>("stems\t0\t0.000\t1.000\t1.000\t0.000\n", &[], &[]);
        assert_eq!(old.stems[0], [0.0, 1.0, 1.0, 1.0], "the voice whole, the user's drums kept out");
        let mut l = Levels::<2>::default();
        l.stems[0] = [1.0, 1.0, 1.0, 0.0];
        assert_eq!(read_levels::<2>(&write_levels(&l, &[], &[]), &[], &[]), l, "a voice muted since is kept");
    }

    #[test]
    fn a_playlist_exports_as_m3u() {
        let tracks = [("Daft", "Around", Path::new("/m/a.flac")), ("", "Untitled", Path::new("/m/b c.mp3"))];
        assert_eq!(m3u(&tracks), "#EXTM3U\n#EXTINF:-1,Daft - Around\n/m/a.flac\n#EXTINF:-1,Untitled\n/m/b c.mp3\n");
    }

    #[test]
    fn pads_keep_their_sounds_by_name() {
        let sounds = |names: &[&str]| -> Vec<(String, PathBuf)> {
            names.iter().map(|n| (n.to_string(), PathBuf::from(format!("/s/{n}.wav")))).collect()
        };
        let built = ["djsugar/01_kick.wav", "airhorn.ogg", "dj-airhorn.ogg", "kick.ogg"];
        let had = sounds(&["horn", "siren"]);
        assert_eq!(pad_word(3, &built, &had), "=kick.ogg");
        assert_eq!(pad_word(5, &built, &had), "/siren.wav");
        assert_eq!(pad_of("=kick.ogg", &built, &had), Some(3));
        // Another sound sorted in before it moves it one along; taken away, the pad falls back to the first sample.
        assert_eq!(pad_of("/siren.wav", &built, &sounds(&["air", "horn", "siren"])), Some(6));
        assert_eq!(pad_of("/siren.wav", &built, &sounds(&["horn"])), Some(0));
        assert_eq!(pad_of("=gone.ogg", &built, &had), Some(0));
        // Older lists counted built-ins by place, among the duplicates since taken out: each lands on its keeper.
        let old = was(&built);
        let at = |name: &str| old.iter().position(|o| *o == name).unwrap().to_string();
        assert_eq!(pad_of(&at("kick.ogg"), &built, &had), Some(3));
        assert_eq!(pad_of(&at("mlg-airhorn.ogg"), &built, &had), Some(2));
        assert_eq!(pad_of(&at("air-horn-club.ogg"), &built, &had), Some(1));
        assert_eq!(pad_of(&at("djsugar/24_chord_stab.ogg"), &built, &had), Some(0));
        assert_eq!(pad_of("99", &built, &had), None);
    }

    #[test]
    fn round_trips() {
        let mut cues = [None; 8];
        cues[0] = Some(44100.0);
        cues[5] = Some(9.0);
        let s = Saved {
            grid: Some((124.5, 812.25)),
            locked: true,
            cues,
            ends: [None, None, None, None, None, Some(90.0), None, None],
            colours: [1, 2, 3, 4, 5, 6, 7, 0],
            rating: 4,
            colour: 6,
            stage: 2,
            key: Some(sugar_analysis::Key { tonic: 9, minor: true }),
        };
        let mut st = Store::default();
        st.tracks.insert("a/b c.flac".into(), s);
        let back = Store::parse(&st.text());
        assert_eq!(back.get("a/b c.flac"), Some(s));
        // A line saved before ratings reads with none.
        let old = "x\t-\t-\t0\t-,-,-,-,-,-,-,-\t0,0,0,0,0,0,0,0\n";
        assert_eq!(Store::parse(old).get("x"), Some(Saved::default()));
    }
}
