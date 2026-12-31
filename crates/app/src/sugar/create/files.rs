//! Ways back, in the file panel: every edit to go to, the versions saved over, and the autosave; and patterns taken
//! from another song.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::browser_files::Sh;
use super::kit::{self, BODY, CAPTION, S1, S2, S3, SMALL, SUGAR, TEXT3, TOUCH};
use super::{Cr, Create, Grab, RACK, ROW, say, stem};
use crate::create::{Project, TEMPLATES, bundle, file, file_name, import, next_version, projects_dir, template};
use crate::state::{State, Target};
use crate::sugar::hit;

/// Edits are kept in the autosave this long after the last one written.
const AUTOSAVE: Duration = Duration::from_secs(30);
const AUTOSAVE_NAME: &str = "Autosave.json";
/// The lists there are: a place for each [`List`].
const LISTS: usize = 7;
/// Room for a list's caption.
const HEAD: f32 = 28.0;

/// What a press in the panel touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fl {
    /// Row `.1` of list `.0`.
    Row(List, usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum List {
    New,
    Recent,
    Midi,
    Steps,
    Backups,
    /// The songs to take patterns from, and the patterns of the one picked.
    Songs,
    Patterns,
}

/// What the panel shows, as last looked for.
#[derive(Debug, Default)]
pub struct Shelf {
    /// How far each [`List`] is scrolled, and where it was last drawn.
    scroll: [f32; LISTS],
    areas: [Rect; LISTS],
    recent: Vec<Kept>,
    /// The player's own templates.
    own: Vec<Kept>,
    backups: Vec<Kept>,
    /// The song patterns are taken from.
    other: Option<(PathBuf, Project)>,
    /// Every edit by name, how many stand, and the history they were read from.
    steps: (Vec<String>, usize, u64),
    /// The autosave being written, and when the last one was.
    saving: Option<JoinHandle<bool>>,
    saved: Option<Instant>,
}

/// A file with its name and age as a row shows them.
#[derive(Debug)]
struct Kept {
    path: PathBuf,
    name: String,
    age: String,
}

fn seconds(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The projects in `dir`, newest first.
fn kept_in(dir: &Path) -> Vec<Kept> {
    let now = seconds(SystemTime::now());
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut all: Vec<(u64, PathBuf)> = files
        .filter(|e| e.path().extension().is_some_and(|x| x == "json" || x == "zip"))
        .map(|e| (e.metadata().and_then(|m| m.modified()).map_or(0, seconds), e.path()))
        .collect();
    all.sort_by_key(|k| std::cmp::Reverse(k.0));
    let row = |(at, path): (u64, PathBuf)| {
        // A backup is named for its song and the time it was put there, which its file's own date is not.
        let name = stem(&path);
        let (name, at) = match name.rsplit_once('~').and_then(|(n, t)| Some((n.to_owned(), t.parse().ok()?))) {
            Some(b) => b,
            None => (name, at),
        };
        Kept { path, name, age: crate::update::pick::ago(now, at) }
    };
    all.into_iter().map(row).collect()
}

impl Create {
    /// Looks for what the panel lists, as it opens or one of its files changes.
    pub(super) fn find_files(&mut self) {
        let Some(dir) = projects_dir() else { return };
        self.shelf.recent = kept_in(&dir);
        self.shelf.own = kept_in(&dir.join("templates"));
        self.shelf.backups = kept_in(&dir.join("Backups"));
        // Most lately saved over first, whatever the files' dates.
        self.shelf.backups.sort_by(|a, b| {
            let at = |k: &Kept| stem(&k.path).rsplit_once('~').and_then(|s| s.1.parse::<u64>().ok());
            at(b).cmp(&at(a))
        });
    }

    pub(super) fn open_files(&mut self) {
        self.find_files();
        self.shelf.scroll = [0.0; LISTS];
        self.shelf.other = None;
        // The latest edits are at the end of their list.
        self.shelf.scroll[List::Steps as usize] = f32::MAX;
    }

    pub(super) fn file_press(&mut self, f: Fl) {
        match f {
            // Taken when the finger lifts, so the lists can be dragged along.
            Fl::Row(list, _) => self.grab = Some(Grab::Level(self.shelf.scroll[list as usize])),
        }
    }

    pub(super) fn file_drag(&mut self, f: Fl, from: f32, dy: f32) {
        let Fl::Row(list, _) = f;
        self.shelf.scroll[list as usize] = (from - dy).max(0.0);
    }

    pub(super) fn file_tap(&mut self, s: &mut State, f: Fl) {
        let Fl::Row(list, i) = f;
        let path = |of: &[Kept]| of.get(i).map(|k| k.path.clone());
        match list {
            List::New => {
                // Ours first, then the player's own.
                let own = |n: usize| self.shelf.own.get(n).map(|k| Project::load(&k.path));
                let p = match i.checked_sub(TEMPLATES.len()) {
                    None => template(i),
                    Some(n) => match own(n) {
                        Some(Ok(p)) => p,
                        Some(Err(e)) => return say(s, format!("Could not start from it: {e}")),
                        None => return,
                    },
                };
                self.put_project(p, None);
                self.section = RACK;
            }
            List::Recent => {
                if let Some(path) = path(&self.shelf.recent) {
                    self.open_file(s, path);
                }
            }
            List::Midi => {
                if let Some(path) = self.midis.get(i).cloned() {
                    self.midi_in(s, &path);
                }
            }
            List::Steps => {
                if self.history.jump(i, &mut self.project) {
                    self.panel.keeping = None;
                    self.dirty = true;
                }
            }
            List::Backups => {
                if let Some(path) = path(&self.shelf.backups) {
                    self.open_file(s, path);
                    // Saved again it is the song itself, not its backup.
                    self.path = None;
                }
            }
            List::Songs => {
                let Some(k) = self.shelf.recent.get(i) else { return };
                match Project::load(&k.path) {
                    Ok(p) => {
                        self.shelf.other = Some((k.path.clone(), p));
                        self.shelf.scroll[List::Patterns as usize] = 0.0;
                    }
                    Err(e) => say(s, format!("Could not open {}: {e}", k.name)),
                }
            }
            List::Patterns => {
                let Some((path, other)) = self.shelf.other.take() else { return };
                self.edit();
                if let Some(n) = self.project.take_pattern(&other, i) {
                    self.pattern = n;
                    say(s, format!("Added {}", self.project.patterns[n].name));
                }
                self.shelf.other = Some((path, other));
            }
        }
    }

    /// The mouse wheel over the panel: the list under it moves.
    pub(super) fn file_wheel(&mut self, (x, y): (f32, f32), dy: f32) {
        if let Some(n) = self.shelf.areas.iter().position(|a| a.hit(x, y)) {
            self.shelf.scroll[n] = (self.shelf.scroll[n] - dy).max(0.0);
        }
    }

    /// Puts `p` in place of the project open; the edit before it can still be gone back to.
    pub(super) fn put_project(&mut self, p: Project, path: Option<PathBuf>) {
        self.edit();
        self.song_left();
        self.history.another();
        self.project = p;
        // A note on its way to being audio was the other project's.
        self.panel.keeping = None;
        self.panel.keyed.clear();
        (self.path, self.files, self.cursor) = (path, false, 0);
        self.look_for_sounds(false);
        self.midi.paused = None;
        self.clamp();
    }

    /// Opens a kept project; one kept with its sounds is unpacked first.
    pub(super) fn open_file(&mut self, s: &mut State, path: PathBuf) {
        let zip = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip"));
        let mut lost = Vec::new();
        let got = match projects_dir().filter(|_| zip) {
            Some(dir) => bundle::open(&path, &dir.join("unpacked")).map(|(p, file)| (p, Some(file))),
            // The autosave opens as itself, to be saved under its own name.
            None if import::reads(&path) => import::open(&path).map(|r| {
                lost = r.lost;
                (r.project, None)
            }),
            None => Project::load(&path).map_err(|e| e.to_string()).map(|p| {
                let own = path.file_name() != Some(AUTOSAVE_NAME.as_ref());
                (p, own.then(|| path.clone()))
            }),
        };
        match got {
            Ok((p, file)) => {
                self.put_project(p, file);
                for l in &lost {
                    crate::log::note(&format!("{}: {l}", path.display()));
                }
                say(
                    s,
                    match lost.first() {
                        Some(l) => format!("Opened {}, but not all of it: {l}", self.project.name),
                        None => format!("Opened {}", self.project.name),
                    },
                );
            }
            Err(e) => say(s, format!("Could not open {}: {e}", stem(&path))),
        }
    }

    /// The kept project in row `i` of the recent ones.
    pub(super) fn recent(&self, i: usize) -> Option<PathBuf> {
        self.shelf.recent.get(i).map(|k| k.path.clone())
    }

    /// Where the song is saved: its own file, or one by its name.
    fn own_path(&self) -> Option<PathBuf> {
        let named = || Some(projects_dir()?.join(format!("{}.json", file_name(&self.project.name))));
        self.path.clone().or_else(named)
    }

    pub(super) fn save(&mut self, s: &mut State) {
        let Some(path) = self.own_path() else { return say(s, "There is nowhere to keep projects".into()) };
        self.save_to(s, path);
    }

    /// Saves beside the last version instead of over it, and goes on from there.
    pub(super) fn save_version(&mut self, s: &mut State) {
        let Some(path) = self.own_path() else { return say(s, "There is nowhere to keep projects".into()) };
        let path = if path.exists() { next_version(&path) } else { path };
        self.save_to(s, path);
    }

    fn save_to(&mut self, s: &mut State, path: PathBuf) {
        // What is saved over is kept; without it the save still goes on.
        if path.exists()
            && let Err(e) = file::back_up(&path, seconds(SystemTime::now()))
        {
            crate::log::note(&format!("Create could not back up {}: {e}", path.display()));
        }
        match self.whole().save(&path) {
            Ok(()) => {
                say(s, format!("Saved {}", stem(&path)));
                self.path = Some(path);
                self.find_files();
            }
            Err(e) => say(s, format!("Could not save: {e}")),
        }
    }

    /// Writes the edits since the last autosave out beside the projects, at most every [`AUTOSAVE`] and off this
    /// thread.
    pub(super) fn files_tick(&mut self) {
        if let Some(job) = self.shelf.saving.take_if(|j| j.is_finished())
            && !job.join().unwrap_or(false)
        {
            self.dirty = true;
        }
        let due = self.shelf.saved.is_none_or(|t| crate::clock::elapsed(t) >= AUTOSAVE);
        if !self.dirty || !due || self.shelf.saving.is_some() {
            return;
        }
        let Some(dir) = projects_dir() else { return };
        self.dirty = false;
        self.shelf.saved = Some(crate::clock::now());
        let p = self.whole();
        self.shelf.saving = Some(std::thread::spawn(move || p.save(&dir.join(AUTOSAVE_NAME)).is_ok()));
    }

    /// New ones to start, those kept and MIDI files to read in, side by side; at a row's end, another way to take it.
    pub(super) fn open_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let [a, b, c] = columns(r);
        let sh = &mut self.shelf;
        let own = sh.own.iter().map(|k| Row::new(&k.name, "Yours"));
        let rows: Vec<Row> = TEMPLATES.iter().map(|n| Row::new(n, "")).chain(own).collect();
        list(p, s, a, ("New from", ""), &rows, List::New, (&mut sh.scroll, &mut sh.areas));
        let song = |(i, k): (usize, &'_ Kept)| {
            let zip = k.path.extension().is_some_and(|x| x == "zip");
            (!zip).then_some(("Add", Sh::Add(i)))
        };
        let rows: Vec<Row> =
            sh.recent.iter().enumerate().map(|k| Row { other: song(k), ..Row::new(&k.1.name, &k.1.age) }).collect();
        let words = ("Kept projects", "Nothing kept yet: Save keeps a project");
        list(p, s, b, words, &rows, List::Recent, (&mut sh.scroll, &mut sh.areas));
        let folders: Vec<(String, String)> =
            self.midis.iter().map(|p| (stem(p), p.parent().map(stem).unwrap_or_default())).collect();
        let row = |(i, (n, f)): (usize, &'_ (String, String))| (i, n.clone(), f.clone());
        let named: Vec<(usize, String, String)> = folders.iter().enumerate().map(row).collect();
        let rows: Vec<Row> =
            named.iter().map(|(i, n, f)| Row { other: Some(("As song", Sh::AsSong(*i))), ..Row::new(n, f) }).collect();
        let at = (&mut self.shelf.scroll, &mut self.shelf.areas);
        list(p, s, c, ("MIDI files", "No .mid files found"), &rows, List::Midi, at);
    }

    /// The lists drawn anew, none where it was.
    pub(super) fn lay_files(&mut self) {
        self.shelf.areas = [Rect::new(0.0, 0.0, 0.0, 0.0); LISTS];
    }

    /// Every edit, oldest first; a touch on one goes to just after it, the ones after it waiting to be done again.
    pub(super) fn undo_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let sh = &mut self.shelf;
        if sh.steps.2 != self.history.stamp || sh.steps.0.is_empty() {
            let (names, stands) = self.history.list(&self.project);
            sh.steps = (names, stands, self.history.stamp);
        }
        let (names, stands, _) = &sh.steps;
        let mut rows = vec![Row { lit: *stands == 0, ..Row::new("As it was opened", "") }];
        rows.extend(names.iter().enumerate().map(|(i, n)| Row {
            lit: i + 1 == *stands,
            faint: i >= *stands,
            ..Row::new(n, "")
        }));
        list(p, s, r, ("Every edit, newest last", ""), &rows, List::Steps, (&mut sh.scroll, &mut sh.areas));
    }

    /// The versions saved over; one opens as an unsaved song, so saving it never writes over a backup.
    pub(super) fn backups_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let sh = &mut self.shelf;
        let rows: Vec<Row> = sh.backups.iter().map(|k| Row::new(&k.name, &k.age)).collect();
        let words = ("Saved over, newest first", "Each save keeps the one before it here");
        list(p, s, r, words, &rows, List::Backups, (&mut sh.scroll, &mut sh.areas));
    }

    /// The kept songs, and the patterns of the one picked: a touch adds one here with the channels it plays.
    pub(super) fn parts_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let half = (r.w - S2) * 0.5;
        let (a, b) = (Rect::new(r.x, r.y, half, r.h), Rect::new(r.x + half + S2, r.y, half, r.h));
        let sh = &mut self.shelf;
        let open = |k: &Kept| sh.other.as_ref().is_some_and(|o| o.0 == k.path);
        let rows: Vec<Row> = sh.recent.iter().map(|k| Row { lit: open(k), ..Row::new(&k.name, &k.age) }).collect();
        list(
            p,
            s,
            a,
            ("Take from", "Nothing kept yet: Save keeps a project"),
            &rows,
            List::Songs,
            (&mut sh.scroll, &mut sh.areas),
        );
        let Some((_, other)) = &sh.other else {
            p.text(b.x + S1, b.y + 14.0, CAPTION, "Patterns");
            p.text_in(b.x + S1, b.y + HEAD + 20.0, b.w - S2, SMALL, "Pick a song to see its patterns");
            return;
        };
        let used = |q: &crate::create::Pattern| {
            let names =
                other.channels.iter().enumerate().filter(|(c, _)| !q.is_empty(*c)).map(|(_, c)| c.name.as_str());
            names.collect::<Vec<_>>().join(", ")
        };
        let what: Vec<String> = other.patterns.iter().map(used).collect();
        let rows: Vec<Row> = other.patterns.iter().zip(&what).map(|(q, w)| Row::new(&q.name, w)).collect();
        list(
            p,
            s,
            b,
            ("Patterns, added with their channels", ""),
            &rows,
            List::Patterns,
            (&mut sh.scroll, &mut sh.areas),
        );
    }
}

/// Three lists side by side; on a phone held upright, two over the third, so each keeps the button at its rows' end.
fn columns(r: Rect) -> [Rect; 3] {
    if r.w < 560.0 && r.h > 3.0 * ROW + 2.0 * HEAD {
        let (w, h) = ((r.w - S2) / 2.0, (r.h - S2) / 2.0);
        let at = |x: f32, y: f32, w: f32| Rect::new(r.x + x, r.y + y, w, h);
        return [at(0.0, 0.0, w), at(w + S2, 0.0, w), at(0.0, h + S2, r.w)];
    }
    let w = (r.w - 2.0 * S2) / 3.0;
    [0.0, 1.0, 2.0].map(|k| Rect::new(r.x + k * (w + S2), r.y, w, r.h))
}

/// A line of a list: what it is, and a smaller word under it.
#[derive(Clone, Copy, Debug)]
struct Row<'a> {
    name: &'a str,
    under: &'a str,
    lit: bool,
    faint: bool,
    /// Another way to take it, on a button at its end.
    other: Option<(&'a str, Sh)>,
}

impl<'a> Row<'a> {
    fn new(name: &'a str, under: &'a str) -> Self {
        Row { name, under, lit: false, faint: false, other: None }
    }
}

/// A captioned list that scrolls, or `why` it is empty. A row passing an end is cut there, its words gone first.
fn list(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    (head, why): (&str, &str),
    rows: &[Row],
    of: List,
    (scroll, areas): (&mut [f32; LISTS], &mut [Rect; LISTS]),
) {
    p.text(r.x + S1, r.y + 14.0, CAPTION, head);
    let r = Rect::new(r.x, r.y + HEAD, r.w, r.h - HEAD);
    areas[of as usize] = r;
    if rows.is_empty() {
        let at = Rect::new(r.x, r.y, r.w, r.h.min(200.0));
        return kit::centred(p, at, Style { colour: TEXT3, ..SMALL }, why);
    }
    let y = &mut scroll[of as usize];
    *y = y.min((rows.len() as f32 * ROW - r.h).max(0.0));
    let end = r.y + r.h;
    for (i, row) in rows.iter().enumerate().skip((*y / ROW) as usize) {
        let ry = r.y + i as f32 * ROW - *y;
        let (top, low) = ((ry + 2.0).max(r.y), (ry + ROW - 2.0).min(end));
        if ry >= end {
            break;
        }
        if low - top < S1 {
            continue;
        }
        let t = Target::Create(Cr::File(Fl::Row(of, i)));
        let (mark, hue) = match of {
            List::New => (kit::Icon::Wand, SUGAR),
            List::Recent | List::Songs => (kit::Icon::Files, kit::AUTO),
            List::Midi => (kit::Icon::Learn, kit::NOTE),
            List::Steps => (kit::Icon::Undo, if row.faint { TEXT3 } else { kit::TEXT2 }),
            List::Backups => (kit::Icon::Save, kit::AUDIO),
            List::Patterns => (kit::Icon::Pattern, kit::NOTE),
        };
        kit::row(p, s, Rect::new(r.x, top, r.w, low - top), row.lit, t);
        let whole = low - top >= ROW - 4.5;
        if whole && of != List::Steps {
            kit::badge(p, Rect::new(r.x + S2, ry + 9.0, 30.0, 30.0), mark, hue);
        } else if whole {
            kit::icon(p, (r.x + 23.0, ry + ROW * 0.5), 6.5, mark, hue);
        }
        let ink = if row.faint { TEXT3 } else { BODY.colour };
        let x = r.x + 48.0;
        let mut w = r.w - 48.0 - S3;
        hit(s, Rect::new(r.x, top, r.w, low - top), t);
        if let Some((label, then)) = row.other.filter(|_| r.w > 150.0) {
            let bw = (p.text_width(kit::LABEL, label) + 2.0 * S2).max(TOUCH);
            let b = Rect::new(r.x + r.w - bw, ry, bw, ROW);
            w -= bw;
            if kit::within(r, b) {
                p.rect(b.x, b.y + S3, 1.0, b.h - 2.0 * S3, 0.0, kit::LINE);
                kit::small(p, s, b, label, kit::Look::Quiet, Target::Create(Cr::Sheet(then)));
            }
        }
        let mut words = |base: f32, st: Style, text: &str| {
            if base - st.px >= r.y && base + S1 <= end {
                p.text_in(x, base, w, st, text);
            }
        };
        words(ry + if row.under.is_empty() { ROW * 0.5 + 4.0 } else { 21.0 }, Style { colour: ink, ..BODY }, row.name);
        words(ry + 37.0, SMALL, row.under);
    }
}

#[cfg(test)]
mod tests {
    use super::super::browser_files::{BACKUPS, PARTS, PROJECT, UNDO};
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::{Key, Mods, View};

    /// A state on Create whose files are kept in a folder of the test's own, with that folder.
    fn state(name: &str) -> (State, PathBuf) {
        let dir = std::env::temp_dir().join(format!("create-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        (s, dir)
    }

    /// Turns the sheet to one of its pages.
    fn turn(s: &mut State, tab: u8) {
        s.with_create(|c, _| c.open_sheet(Some(tab)));
    }

    /// Paints the panel at the size of `phone` or a desktop and taps `f` where it is drawn.
    fn tap(s: &mut State, phone: bool, f: Fl) {
        let (w, h) = if phone { (890.0, 411.0) } else { (1600.0, 1000.0) };
        paint_at(s, w, h);
        if !s.create.files {
            s.create_press(Cr::Files, (0.0, 0.0));
            paint_at(s, w, h);
        }
        let t = Cr::File(f);
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{f:?} is shown"));
        assert!(r.w >= 40.0 && r.h >= 36.0, "{f:?} is too small to touch: {r:?}");
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_release(t, at);
    }

    #[test]
    fn saving_keeps_versions_and_backups_and_they_open_again() {
        let (mut s, dir) = state("save");
        let kept = dir.join("create");
        (s.create.project.name, s.create.project.bpm) = ("Song".into(), 100.0);
        s.create_press(Cr::Save, (0.0, 0.0));
        s.create.project.bpm = 120.0;
        s.create_press(Cr::Save, (0.0, 0.0));
        s.create.project.bpm = 130.0;
        for _ in 0..2 {
            s.create_key(Key::Char('s'), Mods { ctrl: true, shift: true, ..Mods::default() });
        }
        let bpm = |name: &str| Project::load(&kept.join(name)).unwrap().bpm;
        assert_eq!((bpm("Song.json"), bpm("Song v2.json"), bpm("Song v3.json")), (120.0, 130.0, 130.0));
        assert_eq!(s.create.path, Some(kept.join("Song v3.json")), "it goes on from the newest");
        turn(&mut s, BACKUPS);
        tap(&mut s, true, Fl::Row(List::Backups, 0));
        assert_eq!((s.create.project.bpm, &s.create.path, s.create.files), (100.0, &None, false), "as first saved");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_undo_list_goes_to_any_edit_and_back() {
        let (mut s, dir) = state("steps");
        for bpm in [90.0, 91.0, 92.0] {
            s.create.edit();
            s.create.project.bpm = bpm;
        }
        turn(&mut s, UNDO);
        tap(&mut s, true, Fl::Row(List::Steps, 1));
        assert_eq!((s.create.project.bpm, s.create.files), (90.0, true), "it stays open to look for the right one");
        tap(&mut s, true, Fl::Row(List::Steps, 0));
        assert_eq!(s.create.project.bpm, 124.0);
        tap(&mut s, true, Fl::Row(List::Steps, 3));
        assert_eq!(s.create.project.bpm, 92.0);
        assert_eq!(s.create.shelf.steps.0, ["Tempo", "Tempo", "Tempo"]);
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pattern_comes_from_another_song() {
        let (mut s, dir) = state("parts");
        s.create.project.name = "Other".into();
        s.create_press(Cr::Save, (0.0, 0.0));
        s.create.project = template(0);
        turn(&mut s, PARTS);
        tap(&mut s, true, Fl::Row(List::Songs, 0));
        tap(&mut s, true, Fl::Row(List::Patterns, 0));
        let c = &s.create;
        assert_eq!((c.project.patterns.len(), c.pattern, c.project.patterns[1].steps[0][0]), (2, 1, 100));
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edits_reach_the_autosave_off_the_drawing_thread() {
        let (mut s, dir) = state("auto");
        s.create.edit();
        s.create.project.bpm = 77.0;
        paint_at(&mut s, 890.0, 411.0);
        assert!(!s.create.dirty);
        let job = s.create.shelf.saving.take().expect("under way");
        assert!(job.join().unwrap());
        assert_eq!(Project::load(&dir.join("create").join(AUTOSAVE_NAME)).unwrap().bpm, 77.0);
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "writes pictures"]
    fn files_shots() {
        let Ok(out) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&out).unwrap();
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            let (mut s, dir) = state("shots");
            for name in ["Night drive", "Sunday loop", "Trap idea"] {
                s.create.project = Project { name: name.into(), ..template(name.len() % 4) };
                s.create.path = None;
                s.create_press(Cr::Save, (0.0, 0.0));
                s.create_press(Cr::Save, (0.0, 0.0));
            }
            let c = &mut s.create;
            for k in 0..14u8 {
                c.edit();
                match k % 4 {
                    0 => c.project.patterns[0].steps[1][usize::from(k)] = 90,
                    1 => c.project.strips[1].volume = f32::from(k) / 20.0,
                    2 => _ = c.project.add_pattern(),
                    _ => c.project.bpm += 1.0,
                }
            }
            c.history.jump(11, &mut c.project);
            for (page, name) in [(PROJECT, "open"), (UNDO, "undo"), (BACKUPS, "backups"), (PARTS, "parts")] {
                (s.create.files, s.create.sheet.tab) = (false, page);
                turn(&mut s, page);
                s.create.shelf.scroll[List::Steps as usize] = 200.0;
                if page == PARTS {
                    s.create.file_tap(&mut State::new(None, |_| None, None, 48_000), Fl::Row(List::Songs, 1));
                }
                s.create.bars.files_at = None;
                let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
                p.begin(scale);
                super::super::super::paint(&mut p, &mut s, w as f32 / scale, h as f32 / scale);
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut ppm = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        ppm.extend(row[..px.width as usize * 4].chunks(4).flat_map(|c| [c[2], c[1], c[0]]));
                    }
                    std::fs::write(format!("{out}/files-{tag}-{}.ppm", name), ppm).unwrap();
                });
            }
            crate::store::keep_in(None);
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
