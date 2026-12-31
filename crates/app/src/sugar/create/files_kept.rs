//! What can be done with a kept song, a template or a backup from its row's menu; the unsaved song offered as Create
//! opens; and the choices of how songs are kept.

use std::path::PathBuf;
use std::time::SystemTime;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::browser_files::templates_dir;
use super::files::{Fl, List, RUNS, autosave_name, is_autosave, seconds};
use super::kit::{self, Icon, LABEL, Look, S1, S2, S3, S4, SMALL, SUGAR, TEXT, TITLE, TOUCH};
use super::{Cr, Create, Named, hit, say, stem};
use crate::create::keeper::{self, Choices, EVERY, VERSIONS};
use crate::create::{Project, TEMPLATES, file, file_name, projects_dir, template};
use crate::state::{State, Target};

/// What a row's menu does with the file of its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Open,
    /// Its channels and patterns added to the open song.
    Add,
    Pin,
    Rename,
    Copy,
    /// A song made a template, a backup made a song again.
    Keep,
    /// The template new songs start from.
    Start,
    Delete,
}

/// A song the last run left unsaved, as it was put among the backups.
#[derive(Debug)]
pub struct Left {
    path: PathBuf,
    own: Option<PathBuf>,
    name: String,
    age: String,
}

/// `name` in the folder of `beside`, or with a number after it when that is taken.
pub(super) fn free(beside: &std::path::Path, name: &str) -> PathBuf {
    let ext = beside.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "json".into());
    let to = |n: u32| match n {
        1 => beside.with_file_name(format!("{name}.{ext}")),
        n => beside.with_file_name(format!("{name} {n}.{ext}")),
    };
    (1..).map(to).find(|p| !p.exists() && !is_autosave(p)).unwrap_or_else(|| to(1))
}

/// Whether the file at `p` is among the player's songs, templates or backups, not one opened from elsewhere.
fn ours(p: &std::path::Path) -> bool {
    projects_dir().is_some_and(|d| p.starts_with(d))
}

/// Holds the autosave `path` for this run of the app until it ends; false when another copy has it.
fn hold(path: &std::path::Path) -> bool {
    static HELD: std::sync::Mutex<Vec<(PathBuf, std::fs::File)>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut held) = HELD.lock() else { return true };
    if held.iter().any(|h| h.0 == path) {
        return true;
    }
    let _ = path.parent().map(std::fs::create_dir_all);
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("lock"));
    // Where files cannot be locked there is nothing to tell copies apart by.
    let Ok(lock) = lock else { return true };
    if matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
        return false;
    }
    held.push((path.to_owned(), lock));
    true
}

impl Create {
    /// As Create is first shown: the player's choices read, and what the last run left unsaved put among the backups
    /// and offered, or opened again.
    pub(super) fn first_look(&mut self, s: &mut State) {
        self.shelf.choices = Choices::load();
        self.windows_kept();
        let Some(dir) = projects_dir() else { return };
        // The first no other copy of the app writes to.
        let auto = (1..=RUNS).map(|n| dir.join(autosave_name(n))).find(|p| hold(p));
        self.shelf.auto = auto.clone();
        // What a copy left that ended while this one's place was another's is found too.
        let left = |p: &PathBuf| p.exists() && hold(p);
        let found = (1..=RUNS).map(|n| dir.join(autosave_name(n))).find(left);
        let auto = found.or(auto).unwrap_or_else(|| dir.join(autosave_name(1)));
        let reopen = self.shelf.choices.reopen;
        if let Ok(p) = Project::load(&auto) {
            let at = auto.metadata().and_then(|m| m.modified()).map_or(0, seconds);
            let (own, most) = (keeper::own_file(&auto), usize::from(self.shelf.choices.versions));
            match file::back_up_as(&auto, &file_name(&p.name), at, most) {
                Ok(path) => {
                    let _ = std::fs::remove_file(&auto);
                    let age = crate::update::pick::ago(seconds(SystemTime::now()), at);
                    self.shelf.left = Some(Left { path, own, name: p.name, age });
                    if reopen {
                        self.recover(s, true);
                    }
                }
                Err(e) => crate::log::note(&format!("Create could not keep the unsaved song: {e}")),
            }
        } else if let Some(path) = self.shelf.choices.recent.iter().map(|r| r.0.clone()).find(|p| reopen && p.exists())
        {
            self.open_file(s, path);
        } else if !self.shelf.choices.start.is_empty()
            && let Some(p) = self.start_song()
        {
            self.project = p;
            self.clamp();
        }
    }

    /// The song left unsaved opened, to be saved to its own file, or left among the backups.
    pub(super) fn recover(&mut self, s: &mut State, open: bool) {
        let Some(left) = self.shelf.left.take().filter(|_| open) else { return };
        match Project::load(&left.path) {
            Ok(p) => {
                self.put_project(p, left.own);
                self.dirty = true;
                say(s, format!("{} is as you left it. Save keeps it", left.name));
            }
            Err(e) => say(s, format!("Could not open {}: {e}", left.name)),
        }
    }

    /// The song a new one starts as: the template picked for it, or an empty one.
    fn start_song(&self) -> Option<Project> {
        let start = &self.shelf.choices.start;
        if let Some(n) = TEMPLATES.iter().position(|t| t == start) {
            return Some(template(n));
        }
        let own = templates_dir()?.join(format!("{start}.json"));
        Project::load(&own).ok()
    }

    pub(super) fn new_song(&mut self, s: &mut State) {
        let p = self.start_song().unwrap_or_else(|| template(0));
        self.put_project(p, None);
        say(s, "A new song. Undo brings the last one back".into());
    }

    /// What the menu of row `i` of `list` offers.
    fn deeds(&self, list: List, i: usize) -> Vec<(Icon, &'static str, Do)> {
        match list {
            List::Recent => {
                let pin = if self.shelf.recent.get(i).is_some_and(|k| k.pin) {
                    "Take from the top"
                } else {
                    "Keep at the top"
                };
                let path = self.shelf.recent.get(i).map(|k| k.path.as_path());
                let is = |x: &str| path.and_then(|p| p.extension()).is_some_and(|e| e == x);
                let (zip, json) = (is("zip"), is("json"));
                let mut v = vec![(Icon::Files, "Open", Do::Open)];
                if !zip {
                    v.push((Icon::Plus, "Add to this song", Do::Add));
                }
                v.extend([
                    (Icon::Star, pin, Do::Pin),
                    (Icon::Pencil, "Rename", Do::Rename),
                    (Icon::Clone, "Copy", Do::Copy),
                ]);
                if json {
                    v.push((Icon::Wand, "Make a template", Do::Keep));
                }
                v.push(match path.is_some_and(ours) {
                    true => (Icon::Delete, "Delete", Do::Delete),
                    false => (Icon::Close, "Take off the list", Do::Delete),
                });
                v
            }
            List::New => {
                let mut v = vec![(Icon::Wand, "Start from it", Do::Open)];
                let on = self.template_name(i).is_some_and(|n| n == self.shelf.choices.start);
                v.push((Icon::Star, if on { "Start empty again" } else { "Start new songs from it" }, Do::Start));
                if i >= TEMPLATES.len() {
                    v.extend([(Icon::Pencil, "Rename", Do::Rename), (Icon::Delete, "Delete", Do::Delete)]);
                }
                v
            }
            List::Backups => vec![
                (Icon::Files, "Open", Do::Open),
                (Icon::Save, "Keep as a song", Do::Keep),
                (Icon::Delete, "Delete", Do::Delete),
            ],
            _ => Vec::new(),
        }
    }

    fn template_name(&self, i: usize) -> Option<&str> {
        match i.checked_sub(TEMPLATES.len()) {
            None => TEMPLATES.get(i).copied(),
            Some(n) => self.shelf.own.get(n).map(|k| k.name.as_str()),
        }
    }

    /// The file of row `i` of `list`.
    fn row_file(&self, list: List, i: usize) -> Option<PathBuf> {
        let of = match list {
            List::Recent => self.shelf.recent.get(i),
            List::New => self.shelf.own.get(i.checked_sub(TEMPLATES.len())?),
            List::Backups => self.shelf.backups.get(i),
            _ => None,
        };
        of.map(|k| k.path.clone())
    }

    pub(super) fn file_do(&mut self, s: &mut State, what: Do) {
        let Some((list, i)) = self.shelf.menu.take() else { return };
        let path = self.row_file(list, i);
        let done = match (what, path) {
            (Do::Open, _) => return self.file_tap(s, Fl::Row(list, i)),
            (Do::Start, _) => {
                let name = self.template_name(i).unwrap_or_default().to_owned();
                let c = &mut self.shelf.choices;
                c.start = if c.start == name { String::new() } else { name };
                c.save();
                return;
            }
            (Do::Rename, Some(_)) => return self.rename(s, Named::File(list, i)),
            (Do::Add, Some(p)) => return self.add_project(s, &p),
            (Do::Pin, Some(p)) => {
                self.shelf.choices.pin(&p);
                self.shelf.choices.save();
                Ok(String::new())
            }
            (Do::Copy, Some(p)) => {
                let to = free(&p, &format!("{} copy", stem(&p)));
                std::fs::copy(&p, &to).map(|_| format!("{} is a copy", stem(&to)))
            }
            (Do::Keep, Some(p)) => self.keep_as(list, i, &p),
            (Do::Delete, Some(p)) => self.delete_file(list, &p),
            _ => return,
        };
        match done {
            Ok(said) if said.is_empty() => {}
            Ok(said) => say(s, said),
            Err(e) => say(s, format!("That did not work: {e}")),
        }
        self.find_files();
    }

    /// A song copied among the templates, or a backup copied back among the songs.
    fn keep_as(&self, list: List, i: usize, p: &std::path::Path) -> std::io::Result<String> {
        let Some(dir) = projects_dir() else { return Ok(String::new()) };
        if list == List::Recent {
            let to = dir.join("templates").join(format!("{}.json", stem(p)));
            std::fs::create_dir_all(dir.join("templates"))?;
            return std::fs::copy(p, to).map(|_| format!("New songs can start from {}", stem(p)));
        }
        let name = self.shelf.backups.get(i).map_or_else(|| stem(p), |k| k.name.clone());
        let to = free(&dir.join("x").with_extension(p.extension().unwrap_or("json".as_ref())), &name);
        std::fs::copy(p, &to).map(|_| format!("{} is among your songs again", stem(&to)))
    }

    /// Takes a file away; a song goes to the backups first, to be had back from there, and one opened from elsewhere
    /// only leaves the list.
    fn delete_file(&mut self, list: List, p: &std::path::Path) -> std::io::Result<String> {
        if !ours(p) {
            self.shelf.choices.moved(p, None);
            self.shelf.choices.save();
            return Ok(format!("{} is off the list. Its file stays where it is", stem(p)));
        }
        let said = if list == List::Recent
            && let Some(dir) = projects_dir()
        {
            let ext = p.extension().unwrap_or_default().to_string_lossy();
            let to = dir.join("Backups").join(format!("{}~{}.{ext}", stem(p), seconds(SystemTime::now())));
            std::fs::create_dir_all(dir.join("Backups"))?;
            std::fs::copy(p, to)?;
            format!("{} is deleted, its last version is in Backups", stem(p))
        } else {
            format!("{} is deleted", stem(p).split('~').next().unwrap_or_default())
        };
        std::fs::remove_file(p)?;
        self.shelf.choices.moved(p, None);
        self.shelf.choices.save();
        self.song_moved(p, None);
        Ok(said)
    }

    /// The name of row `i` as a new one is typed over it.
    pub(super) fn file_called(&self, list: List, i: usize) -> Option<String> {
        self.row_file(list, i).map(|p| stem(&p))
    }

    /// Row `i` of `list` is called `name` from now on: its file, and the song in it.
    pub(super) fn file_renamed(&mut self, list: List, i: usize, name: &str) {
        let Some(from) = self.row_file(list, i) else { return };
        let name = file_name(name);
        if name == stem(&from) {
            return;
        }
        let to = free(&from, &name);
        let song = if to.extension().is_some_and(|x| x == "json") { Project::load(&from).ok() } else { None };
        let done = match song {
            Some(p) => Project { name: name.clone(), ..p }.save(&to).and_then(|()| std::fs::remove_file(&from)),
            None => std::fs::rename(&from, &to),
        };
        if let Err(e) = done {
            self.shelf.said = Some(format!("It keeps its name: {e}"));
            return;
        }
        let c = &mut self.shelf.choices;
        if list == List::New && c.start == stem(&from) {
            c.start = stem(&to);
        }
        c.moved(&from, Some(&to));
        c.save();
        if self.path.as_deref() == Some(&from) {
            self.project.name = name;
        }
        self.song_moved(&from, Some(&to));
        self.find_files();
    }

    /// The choices of how songs are kept, set along the top of `r`; returns where they end.
    pub(super) fn keeping(&self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let c = &self.shelf.choices;
        let t = |f: Fl| Target::Create(Cr::File(f));
        let h = if r.w >= super::WIDE { 40.0 } else { TOUCH };
        let every = EVERY.map(|(n, l)| (l, c.every == n, t(Fl::Every(n))));
        let versions = VERSIONS.map(|n| (n, c.versions == n)).map(|(n, on)| {
            let l = match n {
                5 => "5",
                10 => "10",
                30 => "30",
                _ => "100",
            };
            (l, on, t(Fl::Versions(n)))
        });
        let first = [("A new song", !c.reopen, t(Fl::Reopen(false))), ("The last song", c.reopen, t(Fl::Reopen(true)))];
        // Side by side where there is room, else under one another.
        if r.w < 900.0 {
            let y = kit::choices(p, s, (r, r), "Autosave every", h, every);
            let half = (r.w - S3) * 0.5;
            let low = |x: f32| Rect::new(r.x + x, y - S1, half, r.h);
            let a = kit::choices(p, s, (low(0.0), r), "Versions kept of a song", h, versions);
            return kit::choices(p, s, (low(half + S3), r), "Create opens with", h, first).max(a);
        }
        let w = (r.w - 2.0 * S4) / 3.0;
        let at = |n: f32| Rect::new(r.x + n * (w + S4), r.y, w, r.h);
        let a = kit::choices(p, s, (at(0.0), r), "Autosave every", h, every);
        let b = kit::choices(p, s, (at(1.0), r), "Versions kept of a song", h, versions);
        kit::choices(p, s, (at(2.0), r), "Create opens with", h, first).max(a).max(b)
    }

    /// The menu of a row's file over the sheet `r`: it opens from what was pressed.
    pub(super) fn file_menu(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((list, i)) = self.shelf.menu else { return };
        let Some(name) =
            (if list == List::New { self.template_name(i).map(str::to_owned) } else { self.file_called(list, i) })
        else {
            return;
        };
        hit(s, r, Target::Create(Cr::File(Fl::Shut)));
        p.layer();
        let deeds = self.deeds(list, i);
        // Two columns where one would be too tall for a phone.
        let head = 32.0;
        let columns = if head + deeds.len() as f32 * TOUCH + S2 > r.h { 2 } else { 1 };
        let (w, rows) = (200.0, deeds.len().div_ceil(columns));
        let (all, h) = (w * columns as f32 + S2, head + rows as f32 * TOUCH + S1);
        let x = (self.tap.0 - all).clamp(r.x + S1, (r.x + r.w - all - S1).max(r.x + S1));
        let y = (self.tap.1 - S4).clamp(r.y + S1, (r.y + r.h - h - S1).max(r.y + S1));
        kit::sheet(p, Rect::new(x, y, all, h));
        hit(s, Rect::new(x, y, all, h), Target::Create(Cr::Shield));
        p.text_in(x + S3, y + 21.0, all - 2.0 * S3, LABEL, name.split('~').next().unwrap_or(&name));
        for (n, (mark, label, what)) in deeds.into_iter().enumerate() {
            let at = ((n / rows) as f32, (n % rows) as f32);
            let b = Rect::new(x + S1 + at.0 * w, y + head + at.1 * TOUCH, w, TOUCH);
            let t = Target::Create(Cr::File(Fl::Do(what)));
            kit::row(p, s, Rect::new(b.x, b.y + 2.0, b.w, b.h - 4.0), false, t);
            let ink = if what == Do::Delete { kit::REC } else { TEXT };
            kit::icon(p, (b.x + 20.0, b.y + TOUCH * 0.5), 7.5, mark, ink);
            p.text_in(b.x + 38.0, b.y + TOUCH * 0.5 + 4.5, w - 44.0, Style { colour: ink, ..kit::BODY }, label);
            hit(s, b, t);
        }
    }

    /// The song the last run left unsaved, offered in a card at the foot of `r` until it is taken or left.
    pub(super) fn left_card(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(left) = &self.shelf.left else { return };
        p.layer();
        let w = (r.w - 2.0 * S2).min(560.0);
        let narrow = w < 480.0;
        let h = if narrow { 116.0 } else { 72.0 };
        let c = Rect::new(r.x + (r.w - w) * 0.5, r.y + r.h - h - S4, w, h);
        kit::sheet(p, c);
        hit(s, c, Target::Create(Cr::Shield));
        kit::badge(p, Rect::new(c.x + S3, c.y + 21.0, 30.0, 30.0), Icon::Save, kit::AUTO);
        let (open, no) = (118.0, 88.0);
        let room = if narrow { w - 70.0 } else { w - 70.0 - open - no - S4 };
        let title = format!("{} was not saved", left.name);
        p.text_in(c.x + 54.0, c.y + 33.0, room, TITLE, &title);
        let mut words = String::from("As it was ");
        words.push_str(&left.age);
        words.push_str(", also in Backups");
        p.text_in(c.x + 54.0, c.y + 50.0, room, SMALL, &words);
        let y = if narrow { c.y + 60.0 } else { c.y + 12.0 };
        let a = Rect::new(c.x + w - S3 - open, y, open, TOUCH);
        let b = Rect::new(a.x - S1 - no, y, no, TOUCH);
        kit::button(p, s, a, "Open it", Look::Main(SUGAR), Target::Create(Cr::File(Fl::Recover(true))));
        kit::button(p, s, b, "Not now", Look::Quiet, Target::Create(Cr::File(Fl::Recover(false))));
    }

    /// Whether the open song holds edits its file does not.
    pub(super) fn unsaved(&self) -> bool {
        self.dirty || self.shelf.unsaved
    }

    /// The app loses the screen and may not come back: what waits to be autosaved is written now.
    pub(crate) fn goes_away(&mut self) {
        if self.dirty {
            self.autosave();
        }
        if let Some(saver) = &self.shelf.saver {
            saver.hurry();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::browser_files::{BACKUPS, PROJECT};
    use super::super::files::tests::{state, turn};
    use super::super::tests::{paint_at, tap};
    use super::*;

    /// Opens the menu of row `i` of `list` as it is drawn on a phone and presses `what` in it.
    fn choose(s: &mut State, list: List, i: usize, what: Do) {
        paint_at(s, 890.0, 411.0);
        tap(s, Cr::File(Fl::More(list, i)));
        paint_at(s, 890.0, 411.0);
        let r = s.rect_of(Target::Create(Cr::File(Fl::Do(what)))).expect("the menu offers it");
        assert!(r.h >= TOUCH && r.y >= 0.0 && r.y + r.h <= 411.0, "{what:?} on the screen: {r:?}");
        tap(s, Cr::File(Fl::Do(what)));
    }

    fn save_as(s: &mut State, name: &str, bpm: f32) {
        (s.create.project.name, s.create.project.bpm, s.create.path) = (name.into(), bpm, None);
        s.create_press(Cr::Save, (0.0, 0.0));
    }

    fn names(s: &State) -> Vec<&str> {
        s.create.shelf.recent.iter().map(|k| k.name.as_str()).collect()
    }

    #[test]
    fn an_autosave_a_backup_or_a_template_opened_is_a_song_with_no_file() {
        let (mut s, dir) = state("apart");
        let kept = dir.join("create");
        paint_at(&mut s, 1600.0, 1000.0);
        for of in ["Autosave.json", "Backups/Song~5.json", "templates/Mine.json"] {
            std::fs::create_dir_all(kept.join(of).parent().unwrap()).unwrap();
            Project { name: "Kept".into(), bpm: 71.0, ..template(0) }.save(&kept.join(of)).unwrap();
            let was = std::fs::read(kept.join(of)).unwrap();
            s.with_create(|c, s| c.open_file(s, kept.join(of)));
            assert_eq!((s.create.path.clone(), s.create.project.bpm), (None, 71.0), "{of}");
            assert_eq!(s.create.unsaved(), of.starts_with("Auto"));
            s.create.project.bpm = 72.0;
            s.create_press(Cr::Save, (0.0, 0.0));
            assert_eq!(Project::load(s.create.path.as_ref().unwrap()).unwrap().bpm, 72.0);
            assert!(!of.contains('/') || std::fs::read(kept.join(of)).unwrap() == was, "{of} stays as it was");
        }
        // One that cannot be opened leaves the open song its file.
        std::fs::write(kept.join("Backups/Song~5.json"), "[").unwrap();
        s.with_create(|c, s| {
            c.find_files();
            let i = c.shelf.backups.iter().position(|k| k.name == "Song").unwrap();
            c.file_tap(s, Fl::Row(List::Backups, i));
        });
        assert!(s.create.path.is_some());
        // No song has the autosave's name.
        s.create.project.name = "Autosave".into();
        s.create.path = None;
        s.create_press(Cr::Save, (0.0, 0.0));
        assert_eq!(s.create.path, Some(kept.join("Autosave 2.json")));
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_song_opened_from_elsewhere_only_leaves_the_list_and_a_bundle_goes_to_the_backups() {
        let (mut s, dir) = state("elsewhere");
        let (kept, theirs) = (dir.join("create"), dir.join("Their beat.flp"));
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(&theirs, "theirs").unwrap();
        std::fs::write(kept.join("Whole.zip"), "whole").unwrap();
        s.with_create(|c, _| {
            c.shelf.choices.opened(&theirs, 9);
            c.find_files();
        });
        for name in ["Their beat", "Whole"] {
            let i = s.create.shelf.recent.iter().position(|k| k.name == name).expect("it is listed");
            let deeds = s.create.deeds(List::Recent, i);
            assert!(!deeds.iter().any(|d| d.1 == "Make a template"), "{name} cannot be one");
            assert_eq!(deeds.last().unwrap().1, if name == "Whole" { "Delete" } else { "Take off the list" });
            s.create.shelf.menu = Some((List::Recent, i));
            s.with_create(|c, s| c.file_do(s, Do::Delete));
            assert!(s.create.shelf.recent.iter().all(|k| k.name != name));
        }
        assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs", "a file that is not ours stays");
        assert!(!kept.join("Whole.zip").exists());
        assert_eq!(std::fs::read(&s.create.shelf.backups[0].path).unwrap(), b"whole");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_tap_that_ends_a_renaming_opens_nothing() {
        let (mut s, dir) = state("retap");
        for name in ["One", "Two", "Three"] {
            Project { name: name.into(), ..template(0) }
                .save(&dir.join("create").join(format!("{name}.json")))
                .unwrap();
        }
        turn(&mut s, PROJECT);
        s.with_create(|c, _| c.find_files());
        paint_at(&mut s, 1600.0, 1000.0);
        s.with_create(|c, s| c.rename(s, Named::File(List::Recent, 2)));
        s.type_text("Renamed");
        let (was, name) = (s.create.path.clone(), s.create.project.name.clone());
        tap(&mut s, Cr::File(Fl::Row(List::Recent, 0)));
        assert_eq!((&s.create.path, &s.create.project.name), (&was, &name));
        assert!(s.create.shelf.recent.iter().any(|k| k.name == "Renamed"));
        tap(&mut s, Cr::File(Fl::Row(List::Recent, 0)));
        assert!(s.create.path.is_some(), "the next one does");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_copy_of_the_app_keeps_an_autosave_of_its_own() {
        let (mut s, dir) = state("copies");
        let kept = dir.join("create");
        std::fs::create_dir_all(&kept).unwrap();
        // The other copy's, as it runs.
        let lock = std::fs::File::create(kept.join("Autosave.lock")).unwrap();
        lock.try_lock().unwrap();
        template(1).save(&kept.join("Autosave.json")).unwrap();
        paint_at(&mut s, 1600.0, 1000.0);
        assert!(s.create.shelf.left.is_none() && kept.join("Autosave.json").exists(), "it is not taken");
        assert_eq!(s.create.shelf.auto, Some(kept.join("Autosave~2.json")));
        turn(&mut s, PROJECT);
        s.with_create(|c, _| c.find_files());
        assert!(s.create.shelf.recent.is_empty(), "nor listed among the songs");
        // Once that copy has ended, what it left is found.
        drop(lock);
        s.with_create(|c, s| c.first_look(s));
        assert!(s.create.shelf.left.is_some() && !kept.join("Autosave.json").exists());
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_kept_song_is_pinned_renamed_copied_and_deleted_to_the_backups() {
        let (mut s, dir) = state("menu");
        save_as(&mut s, "One", 91.0);
        save_as(&mut s, "Two", 92.0);
        let at = |s: &State, n: &str| names(s).iter().position(|x| *x == n).expect("listed");
        s.with_create(|c, _| c.open_sheet(Some(PROJECT)));
        let one = at(&s, "One");
        choose(&mut s, List::Recent, one, Do::Pin);
        assert_eq!(names(&s), ["One", "Two"], "pinned, it stays first");
        choose(&mut s, List::Recent, 0, Do::Copy);
        assert_eq!(names(&s)[0], "One");
        let copy = at(&s, "One copy");
        choose(&mut s, List::Recent, copy, Do::Rename);
        *s.create.typed_mut() = "Three".into();
        s.create.typed_end(true);
        let kept = dir.join("create");
        let p = Project::load(&kept.join("Three.json")).unwrap();
        assert_eq!((p.name.as_str(), p.bpm), ("Three", 91.0));
        // The open song keeps its file when that is renamed.
        let two = at(&s, "Two");
        choose(&mut s, List::Recent, two, Do::Rename);
        *s.create.typed_mut() = "Second".into();
        s.create.typed_end(true);
        assert_eq!((s.create.path.clone(), &*s.create.project.name), (Some(kept.join("Second.json")), "Second"));
        let three = at(&s, "Three");
        choose(&mut s, List::Recent, three, Do::Delete);
        assert!(!kept.join("Three.json").exists() && !names(&s).contains(&"Three"));
        turn(&mut s, BACKUPS);
        assert_eq!(s.create.shelf.backups[0].name, "Three");
        choose(&mut s, List::Backups, 0, Do::Keep);
        assert_eq!(Project::load(&kept.join("Three.json")).unwrap().bpm, 91.0, "and back again");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_last_song_still_there_is_opened_again() {
        let (mut s, dir) = state("again");
        save_as(&mut s, "One", 91.0);
        save_as(&mut s, "Two", 92.0);
        s.create.shelf.choices.reopen = true;
        s.create.shelf.choices.save();
        std::fs::remove_file(dir.join("create/Two.json")).unwrap();
        let mut next = State::new(None, |_| None, None, 48_000);
        next.view = crate::state::View::Create;
        paint_at(&mut next, 1600.0, 1000.0);
        assert_eq!((&*next.create.project.name, next.create.project.bpm), ("One", 91.0));
        next.create.shelf.choices.reopen = false;
        next.create.shelf.choices.save();
        let mut new = State::new(None, |_| None, None, 48_000);
        new.view = crate::state::View::Create;
        paint_at(&mut new, 1600.0, 1000.0);
        assert!(new.create.path.is_none() && *new.create.project.name != *"One", "a new song when not asked for");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn new_songs_start_from_the_template_picked() {
        let (mut s, dir) = state("start");
        save_as(&mut s, "Mine", 77.0);
        s.with_create(|c, _| c.open_sheet(Some(PROJECT)));
        choose(&mut s, List::Recent, 0, Do::Keep);
        let own = TEMPLATES.len();
        s.create.shelf.scroll_to_end();
        choose(&mut s, List::New, own, Do::Start);
        s.create_press(Cr::File(Fl::New), (0.0, 0.0));
        assert_eq!((s.create.project.bpm, &s.create.path), (77.0, &None));
        // The next run starts from it too.
        let mut next = State::new(None, |_| None, None, 48_000);
        next.view = crate::state::View::Create;
        paint_at(&mut next, 890.0, 411.0);
        assert_eq!((next.create.project.bpm, next.create.unsaved()), (77.0, false));
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_song_left_unsaved_is_offered_by_the_next_run_and_saved_to_its_own_file() {
        let (mut s, dir) = state("left");
        save_as(&mut s, "Night", 100.0);
        assert!(!s.create.unsaved());
        s.create.edit();
        s.create.project.bpm = 101.0;
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.unsaved());
        drop(s);
        let run = || {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = crate::state::View::Create;
            paint_at(&mut s, 890.0, 411.0);
            s
        };
        let mut s = run();
        assert_eq!(s.create.project.bpm, 124.0, "nothing is opened unasked");
        tap(&mut s, Cr::File(Fl::Recover(true)));
        let night = dir.join("create").join("Night.json");
        assert_eq!((s.create.project.bpm, s.create.path.as_ref()), (101.0, Some(&night)));
        assert!(s.create.unsaved());
        s.create_press(Cr::Save, (0.0, 0.0));
        assert_eq!(Project::load(&night).unwrap().bpm, 101.0);
        drop(s);
        assert!(run().create.shelf.left.is_none(), "saved, nothing is offered");
        // Asked to, Create goes on with the last song by itself.
        let mut s = run();
        s.create_press(Cr::File(Fl::Reopen(true)), (0.0, 0.0));
        drop(s);
        assert_eq!(run().create.path, Some(night));
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edits_never_saved_are_kept_when_another_song_is_opened() {
        let (mut s, dir) = state("away");
        s.create.edit();
        (s.create.project.name, s.create.project.bpm) = ("Lost".into(), 66.0);
        s.create_press(Cr::File(Fl::New), (0.0, 0.0));
        assert!(!s.create.unsaved());
        s.create.find_files();
        let b = &s.create.shelf.backups[0];
        assert_eq!((b.name.as_str(), Project::load(&b.path).unwrap().bpm), ("Lost", 66.0));
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
