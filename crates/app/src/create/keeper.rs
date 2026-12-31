//! What Create keeps by itself: the song as edited, written out by a thread of its own while the screen is still, and
//! the choices of how often, how many versions, and the songs opened lately.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Project, file};

/// Edits rest this long before they are written, so a burst of them is one write.
const REST: Duration = Duration::from_millis(1500);
/// While a song is worked on, a version of it is kept this often, saved or not.
const VERSION: Duration = Duration::from_secs(600);
/// How often unsaved edits are written, in seconds, to pick from: 0 is never.
pub const EVERY: [(u16, &str); 5] = [(0, "Off"), (10, "10 s"), (30, "30 s"), (120, "2 min"), (600, "10 min")];
/// How many versions of a song are kept.
pub const VERSIONS: [u16; 4] = [5, 10, 30, 100];
/// Songs remembered as opened lately, the song's file told in the autosave, and where the choices are kept.
const RECENT: usize = 40;
const OF: &str = "file";
const CHOICES: &str = "create-shell.json";

/// The player's choices, and what was opened lately.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    pub every: u16,
    pub versions: u16,
    /// Create opens the last song rather than a new one.
    pub reopen: bool,
    /// The name of the template new songs start from.
    pub start: String,
    /// Files opened or saved and when, the last first; and those kept at the top.
    pub recent: Vec<(PathBuf, u64)>,
    pub pins: Vec<PathBuf>,
    /// How the windows stand, by name: `""` as they were left, the others kept by the player.
    pub desks: Vec<(String, Value)>,
    /// Keys the player gave: the action's name and its chord.
    pub keys: Vec<(String, String)>,
}

impl Default for Choices {
    fn default() -> Self {
        Choices {
            every: 30,
            versions: 10,
            reopen: false,
            start: String::new(),
            recent: Vec::new(),
            pins: Vec::new(),
            desks: Vec::new(),
            keys: Vec::new(),
        }
    }
}

impl Choices {
    pub fn load() -> Self {
        let text = crate::store::dir().and_then(|d| std::fs::read(d.join(CHOICES)).ok()).unwrap_or_default();
        let got: Self = serde_json::from_slice(&text).map(|v| Self::from_json(&v)).unwrap_or_default();
        know(got.to_json());
        got
    }

    /// The file as it stands, and these with what another copy of the app wrote there since counted in.
    fn joined(&self) -> (Option<Value>, Value) {
        let mut v = self.to_json();
        let there = crate::store::dir().and_then(|d| std::fs::read(d.join(CHOICES)).ok());
        let there = there.and_then(|t| serde_json::from_slice::<Value>(&t).ok());
        let known = known();
        if let (Some(there), Some(all)) = (&there, v.as_object_mut()) {
            let twice = named_twice(&all["desks"], &known["desks"], &there["desks"]);
            for (k, mine) in all.iter_mut() {
                join(mine, &known[k.as_str()], &there[k.as_str()]);
            }
            if let Some(desks) = all["desks"].as_array_mut() {
                for (name, stand) in twice {
                    let free = |n: &String| desks.iter().all(|d| d[0] != **n);
                    let name = (2..).map(|k| format!("{name} {k}")).find(free).unwrap_or_default();
                    desks.push(json!([name, stand]));
                }
            }
        }
        (there, v)
    }

    /// Takes in what another copy of the app wrote since, before a new name is picked.
    pub fn meet(&mut self) {
        if let (Some(there), v) = self.joined() {
            *self = Self::from_json(&v);
            know(there);
        }
    }

    pub fn save(&self) {
        let Some(d) = crate::store::dir() else { return };
        match file::write_whole(&d.join(CHOICES), &self.joined().1) {
            Ok(()) => know(self.to_json()),
            Err(e) => crate::log::note(&format!("Create could not keep its choices: {e}")),
        }
    }

    fn to_json(&self) -> Value {
        let path = |p: &PathBuf| p.to_string_lossy().into_owned();
        json!({
            "every": self.every, "versions": self.versions, "reopen": self.reopen, "start": self.start,
            "recent": self.recent.iter().map(|(p, at)| json!([path(p), at])).collect::<Vec<_>>(),
            "pins": self.pins.iter().map(path).collect::<Vec<_>>(),
            "desks": self.desks, "keys": self.keys,
        })
    }

    fn from_json(v: &Value) -> Self {
        let d = Choices::default();
        let list = |k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        let number = |k: &str, or: u16| v.get(k).and_then(Value::as_u64).map_or(or, |n| n.min(9999) as u16);
        let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
        Choices {
            every: number("every", d.every),
            versions: number("versions", d.versions).max(1),
            reopen: v.get("reopen").and_then(Value::as_bool).unwrap_or(false),
            start: text(v.get("start")).unwrap_or_default(),
            recent: list("recent")
                .iter()
                .filter_map(|r| Some((text(r.get(0))?.into(), r.get(1)?.as_u64()?)))
                .take(RECENT)
                .collect(),
            pins: list("pins").iter().filter_map(|p| text(Some(p))).map(PathBuf::from).collect(),
            desks: list("desks").iter().filter_map(|k| Some((text(k.get(0))?, k.get(1)?.clone()))).collect(),
            keys: list("keys").iter().filter_map(|k| Some((text(k.get(0))?, text(k.get(1))?))).collect(),
        }
    }

    /// `path` was opened or saved at `now`.
    pub fn opened(&mut self, path: &Path, now: u64) {
        self.recent.retain(|r| r.0 != path);
        self.recent.insert(0, (path.to_owned(), now));
        self.recent.truncate(RECENT);
    }

    /// `path` is now called `to`, or is gone.
    pub fn moved(&mut self, path: &Path, to: Option<&Path>) {
        match to {
            Some(to) => {
                self.recent.iter_mut().filter(|r| r.0 == path).for_each(|r| to.clone_into(&mut r.0));
                self.pins.iter_mut().filter(|p| *p == path).for_each(|p| to.clone_into(p));
            }
            None => {
                self.recent.retain(|r| r.0 != path);
                self.pins.retain(|p| p != path);
            }
        }
    }

    /// Kept at the top of the list, or let go.
    pub fn pin(&mut self, path: &Path) {
        match self.pins.iter().position(|p| p == path) {
            Some(i) => drop(self.pins.remove(i)),
            None => self.pins.push(path.to_owned()),
        }
    }

    pub fn desk(&self, name: &str) -> Option<&Value> {
        self.desks.iter().find(|d| d.0 == name).map(|d| &d.1)
    }

    pub fn keep_desk(&mut self, name: &str, v: Value) {
        match self.desks.iter_mut().find(|d| d.0 == name) {
            Some(d) => d.1 = v,
            None => self.desks.push((name.to_owned(), v)),
        }
    }
}

/// What this run last knew of the choices' file, by the folder it is in.
static KNOWN: Mutex<Vec<(PathBuf, Value)>> = Mutex::new(Vec::new());

fn known() -> Value {
    let all = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = crate::store::dir();
    all.iter().find(|k| Some(&k.0) == dir.as_ref()).map_or(Value::Null, |k| k.1.clone())
}

fn know(v: Value) {
    let Some(dir) = crate::store::dir() else { return };
    let mut all = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|k| k.0 != dir);
    all.push((dir, v));
}

/// The layouts another copy of the app gave a name that one of these was given too, neither knowing of the other: both
/// are the player's, so theirs goes on under another.
fn named_twice(mine: &Value, known: &Value, there: &Value) -> Vec<(String, Value)> {
    let find = |of: &Value, n: &str| of.as_array()?.iter().find(|d| d[0] == *n).map(|d| d[1].clone());
    let theirs = there.as_array().into_iter().flatten().filter_map(|d| Some((d[0].as_str()?, &d[1])));
    theirs
        .filter(|(n, v)| !n.is_empty() && find(known, n).is_none() && find(mine, n).is_some_and(|m| m != **v))
        .map(|(n, v)| (n.to_owned(), v.clone()))
        .collect()
}

/// Makes `mine` what it should be once `there`, written by another copy of the app, is counted in: what stands as it was
/// `known` gives way, entry by entry in a list.
fn join(mine: &mut Value, known: &Value, there: &Value) {
    let Some(there) = there.as_array() else {
        if mine == known && !there.is_null() {
            *mine = there.clone();
        }
        return;
    };
    let Some(all) = mine.as_array_mut() else { return };
    let none = Vec::new();
    let known = known.as_array().unwrap_or(&none);
    // Pairs go by their first half.
    let name = |v: &Value| v.get(0).unwrap_or(v).clone();
    let named = |of: &[Value], n: &Value| of.iter().find(|v| name(v) == *n).cloned();
    let mut out: Vec<Value> = Vec::new();
    for v in all.drain(..) {
        if known.contains(&v) {
            out.extend(named(there, &name(&v)));
        } else {
            out.push(v);
        }
    }
    for v in there {
        let n = name(v);
        // One let go here stays gone, unless another was made there under its name.
        if named(&out, &n).is_none() && named(known, &n).is_none_or(|k| k != *v) {
            out.push(v.clone());
        }
    }
    // Songs opened are listed by when.
    if out.iter().all(|v| v.get(1).is_some_and(Value::is_u64)) {
        out.sort_by_key(|v| std::cmp::Reverse(v[1].as_u64()));
    }
    *all = out;
}

/// A song waiting to be written, with the file it was opened from.
#[derive(Debug)]
struct Waiting {
    song: Project,
    own: Option<PathBuf>,
    since: Instant,
    every: Duration,
    /// How many versions of it are kept.
    most: usize,
}

#[derive(Debug, Default)]
struct Slot {
    next: Option<Waiting>,
    /// Written now, whatever the time; and the thread ends once nothing waits.
    hurry: bool,
    end: bool,
    written: Option<Instant>,
    /// A write under way, which nothing else touches the file during.
    busy: bool,
    failed: Option<String>,
}

#[derive(Debug, Default)]
struct Shared {
    slot: Mutex<Slot>,
    told: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Writes the latest song handed to it to one file, on a thread of its own: once edits rest, and no more often than
/// asked. Dropped, it writes what waits first.
#[derive(Debug)]
pub struct Saver {
    path: PathBuf,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn new(path: PathBuf) -> std::io::Result<Self> {
        let shared = Arc::<Shared>::default();
        let (mine, to) = (shared.clone(), path.clone());
        let thread = std::thread::Builder::new().name("create-autosave".into()).spawn(move || run(&mine, &to))?;
        Ok(Saver { path, shared, thread: Some(thread) })
    }

    /// The song as it is now, in place of one still waiting.
    pub fn put(&self, song: Project, own: Option<PathBuf>, every: Duration, most: usize) {
        self.shared.lock().next = Some(Waiting { song, own, since: Instant::now(), every, most });
        self.shared.told.notify_all();
    }

    /// Has what waits written at once: the app is left, and may not come back.
    pub fn hurry(&self) {
        let mut slot = self.shared.lock();
        slot.hurry = slot.next.is_some();
        drop(slot);
        self.shared.told.notify_all();
    }

    /// The song is safe elsewhere: what waits is dropped and what was written taken away.
    pub fn done(&self) {
        let mut slot = self.shared.lock();
        slot.next = None;
        while slot.busy {
            slot = self.shared.told.wait(slot).unwrap_or_else(PoisonError::into_inner);
        }
        let _ = std::fs::remove_file(&self.path);
    }

    /// Why the last write failed, told once.
    pub fn failed(&self) -> Option<String> {
        self.shared.lock().failed.take()
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.shared.lock().end = true;
        self.shared.told.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(shared: &Shared, path: &Path) {
    let mut kept = Instant::now();
    let mut slot = shared.lock();
    loop {
        let Some(w) = &slot.next else {
            if slot.end {
                return;
            }
            slot.hurry = false;
            slot = shared.told.wait(slot).unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let due = (w.since + REST).max(slot.written.map_or(w.since, |t| t + w.every));
        let left = due.saturating_duration_since(Instant::now());
        if !left.is_zero() && !slot.hurry && !slot.end {
            slot = shared.told.wait_timeout(slot, left).unwrap_or_else(PoisonError::into_inner).0;
            continue;
        }
        let Some(w) = slot.next.take() else { continue };
        slot.busy = true;
        drop(slot);
        let mut v = w.song.to_json();
        if let Some(own) = &w.own {
            v[OF] = json!(own.to_string_lossy());
        }
        let mut wrote = file::write_whole(path, &v);
        if wrote.is_ok() && kept.elapsed() >= VERSION {
            kept = Instant::now();
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            wrote = file::back_up_as(path, &file::file_name(&w.song.name), now, w.most).map(drop);
        }
        slot = shared.lock();
        (slot.busy, slot.written, slot.hurry) = (false, Some(Instant::now()), false);
        slot.failed = wrote.err().map(|e| e.to_string());
        shared.told.notify_all();
    }
}

/// The file an autosaved song was opened from, if it still stands.
pub fn own_file(path: &Path) -> Option<PathBuf> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    v.get(OF).and_then(Value::as_str).map(PathBuf::from).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("create-keeper-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn two_copies_of_the_app_keep_each_others_choices() {
        let dir = std::env::temp_dir().join(format!("create-choices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let mut ours = Choices::load();
        ours.opened(Path::new("/a"), 1);
        ours.keep_desk("", json!(1));
        ours.save();
        // What another copy, started then, writes after a layout, keys, a song and a setting of its own.
        let mut other = ours.clone();
        other.keep_desk("Mixing", json!(2));
        other.keys.push(("All Undo".into(), "u".into()));
        other.opened(Path::new("/b"), 5);
        other.versions = 30;
        std::fs::write(dir.join(CHOICES), other.to_json().to_string()).unwrap();
        for at in [3, 7] {
            ours.opened(Path::new("/c"), at);
            ours.keep_desk("", json!(at));
            ours.save();
            let v: Value = serde_json::from_slice(&std::fs::read(dir.join(CHOICES)).unwrap()).unwrap();
            let got = Choices::from_json(&v);
            assert_eq!((got.desk("Mixing"), got.desk(""), got.versions), (Some(&json!(2)), Some(&json!(at)), 30));
            assert_eq!((got.keys.len(), got.recent.len()), (1, 3));
            assert!(got.recent.is_sorted_by(|a, b| a.1 >= b.1));
        }
        // Taken in before a name is picked, so none is picked twice.
        ours.meet();
        assert!(ours.desk("Mixing").is_some() && ours.recent.len() == 3);
        // What could not be written is written the next time.
        ours.versions = 100;
        let file = dir.join(CHOICES);
        std::fs::rename(&file, dir.join("kept")).unwrap();
        std::fs::create_dir(&file).unwrap();
        ours.save();
        std::fs::remove_dir(&file).unwrap();
        std::fs::rename(dir.join("kept"), &file).unwrap();
        ours.save();
        assert_eq!(Choices::load().versions, 100);
        // One name given to two layouts while neither copy could know: both are kept, and by both copies.
        let mut other = ours.clone();
        other.keep_desk("Twice", json!("theirs"));
        std::fs::write(&file, other.to_json().to_string()).unwrap();
        ours.keep_desk("Twice", json!("ours"));
        for _ in 0..2 {
            ours.save();
            let v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            let got = Choices::from_json(&v);
            assert_eq!((got.desk("Twice"), got.desk("Twice 2")), (Some(&json!("ours")), Some(&json!("theirs"))));
            assert_eq!(got.desk("Twice 3"), None);
        }
        // One let go here while another was made there under its name: that one stays.
        let mut other = Choices::load();
        ours.meet();
        other.desks.iter_mut().filter(|d| d.0 == "Twice").for_each(|d| d.1 = json!("new"));
        std::fs::write(&file, other.to_json().to_string()).unwrap();
        ours.desks.retain(|d| d.0 != "Twice");
        ours.save();
        ours.meet();
        assert_eq!(ours.desk("Twice"), Some(&json!("new")));
        // One let go here is gone there.
        ours.recent.retain(|r| r.0 != Path::new("/a"));
        ours.save();
        assert_eq!(Choices::load().recent.len(), 2);
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn choices_come_back_and_odd_files_leave_the_defaults() {
        let mut c = Choices { every: 120, versions: 30, reopen: true, start: "Trap".into(), ..Choices::default() };
        for n in 0..50u64 {
            c.opened(Path::new(&format!("/s/{n}.json")), n);
        }
        c.opened(Path::new("/s/20.json"), 99);
        assert_eq!((c.recent.len(), &c.recent[0]), (RECENT, &("/s/20.json".into(), 99)));
        c.pin(Path::new("/s/20.json"));
        c.moved(Path::new("/s/20.json"), Some(Path::new("/s/new.json")));
        assert_eq!((c.recent[0].0.clone(), &c.pins[..]), ("/s/new.json".into(), &["/s/new.json".into()][..]));
        c.keep_desk("Mine", json!([1, 2]));
        c.keep_desk("Mine", json!([3]));
        c.keys.push(("Save".into(), "Ctrl+S".into()));
        assert_eq!(Choices::from_json(&c.to_json()), c);
        c.moved(Path::new("/s/new.json"), None);
        assert!(c.pins.is_empty() && c.recent[0].0 != Path::new("/s/new.json"));
        assert_eq!(Choices::from_json(&json!({"every": "x", "recent": [3, ["a"]]})), Choices::default());
    }

    #[test]
    fn the_latest_song_is_written_as_it_is_left_and_taken_away_once_saved() {
        let d = folder("saver");
        let path = d.join("Autosave.json");
        let own = d.join("Own.json");
        std::fs::write(&own, "{}").unwrap();
        let hour = Duration::from_secs(3600);
        let s = Saver::new(path.clone()).unwrap();
        for bpm in [90.0, 91.0] {
            s.put(Project { bpm, ..Project::default() }, Some(own.clone()), hour, 10);
        }
        drop(s);
        assert_eq!(Project::load(&path).unwrap().bpm, 91.0);
        assert_eq!(own_file(&path), Some(own));
        let s = Saver::new(path.clone()).unwrap();
        s.put(Project::default(), None, hour, 10);
        s.done();
        drop(s);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn edits_are_written_with_nothing_drawn_and_at_once_when_the_app_is_left() {
        let d = folder("rest");
        let path = d.join("Autosave.json");
        let s = Saver::new(path.clone()).unwrap();
        let there = |p: &Path| (0..400).any(|_| p.exists() || (std::thread::sleep(Duration::from_millis(25)), false).1);
        s.put(Project::default(), None, Duration::ZERO, 10);
        assert!(there(&path), "written once the edits rest");
        std::fs::remove_file(&path).unwrap();
        s.put(Project::default(), None, Duration::from_secs(3600), 10);
        s.hurry();
        assert!(there(&path), "written though the hour is not over");
        let _ = std::fs::remove_dir_all(d);
    }
}
