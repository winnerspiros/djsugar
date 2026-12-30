//! The Extra tab's taps, keys and turn each frame: the list asked of the site, downloads handed to the app's
//! own import, skins worn and installs taken away with a way back.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use super::{Key, Mods, State, View};
use crate::extra::catalogue::{self, Item, Kind};
use crate::extra::get::{self, Have};
use crate::extra::{Came, Job, Pic, Tap};

impl State {
    /// Takes in what the threads fetched, and asks the site for the list the first time the tab is drawn.
    pub(crate) fn extra_turn(&mut self) {
        if !self.extra.asked {
            self.extra.asked = true;
            self.extra.records = crate::store::dir().map(|d| get::records(&d)).unwrap_or_default();
            self.extra_refresh();
        }
        while let Ok(came) = self.extra.rx.try_recv() {
            match came {
                Came::List(got) => self.extra_listed(got),
                Came::Picture(path, got) => {
                    let pic = match got {
                        Ok(pic) => {
                            use std::hash::{Hash, Hasher};
                            let mut h = std::collections::hash_map::DefaultHasher::new();
                            ("extra", &path).hash(&mut h);
                            Pic::Ready(h.finish() | 1, pic, self.extra.springs.clock)
                        }
                        Err(why) => {
                            crate::log::note(&format!("extra: picture {path}: {why}"));
                            Pic::None
                        }
                    };
                    self.extra.pictures.insert(path, pic);
                }
                Came::File(id, got) => self.extra_got(&id, got),
            }
        }
    }

    fn extra_refresh(&mut self) {
        let e = &mut self.extra;
        if e.loading {
            return;
        }
        e.loading = true;
        let tx = e.tx.clone();
        let work = move || {
            let got = get::fetch(&get::url(get::LIST), catalogue::MOST as u64, &AtomicU64::new(0));
            let _ = tx.send(Came::List(got));
        };
        // A test has no network, so its answer is there by the next frame, not whenever a thread is run.
        if cfg!(test) {
            work();
        } else {
            let _ = std::thread::Builder::new().name("extra list".into()).spawn(work);
        }
    }

    fn extra_listed(&mut self, got: Result<Vec<u8>, String>) {
        let cache = crate::store::dir().map(|d| get::dir(&d));
        let e = &mut self.extra;
        e.loading = false;
        match get::listed(cache.as_deref(), got) {
            Ok(l) => {
                let fresh = e.list != l.catalogue.items;
                e.list = l.catalogue.items;
                e.offline = l.offline;
                e.error = None;
                e.pictures.retain(|_, p| !matches!(p, Pic::None));
                if fresh {
                    e.enter();
                }
            }
            Err(why) if e.list.is_empty() => e.error = Some(why),
            Err(why) => e.offline = Some(why),
        }
    }

    /// A download came: checked and installed, or why not.
    fn extra_got(&mut self, id: &str, got: Result<Vec<u8>, String>) {
        self.extra.jobs.retain(|j| j.id != id);
        let Some(item) = self.extra.list.iter().find(|i| i.id == id).cloned() else { return };
        let said = got.and_then(|bytes| self.extra_install(&item, &bytes));
        match said {
            Ok(said) => {
                let clock = self.extra.springs.clock;
                self.extra.done.retain(|d| d.0 != id);
                self.extra.done.push((id.to_owned(), clock));
                self.extra.say(said, None);
            }
            Err(why) => self.extra.say(why, None),
        }
    }

    fn extra_install(&mut self, item: &Item, bytes: &[u8]) -> Result<String, String> {
        let root = crate::store::dir().ok_or("no app folder to keep it in")?;
        let done = get::install(&root, item, bytes)?;
        let _ = crate::skin::store::write_whole(&get::download_at(&get::dir(&root), item), bytes);
        self.extra.records = get::records(&root);
        self.skins.look_again();
        Ok(match done.skipped {
            0 => format!("Installed {}", item.name),
            n => format!("Installed {}; {n} of its files were already here and were left as they are", item.name),
        })
    }

    pub(crate) fn extra_tap(&mut self, t: Tap) {
        match t {
            Tap::Tab(n) => {
                let Some(&k) = self.extra.tabs().get(usize::from(n)) else { return };
                if k != self.extra.tab {
                    self.extra.tab = k;
                    self.extra.focus = None;
                    self.extra.enter();
                }
            }
            Tap::Card(n) => self.extra.focus = Some(usize::from(n)),
            Tap::Refresh => self.extra_refresh(),
            Tap::Act(n) => self.extra_act(usize::from(n)),
            Tap::Remove(n) => self.extra_remove(usize::from(n)),
            Tap::Undo => {
                let Some(item) = self.extra.toast.take().and_then(|t| t.undo) else { return };
                let kept = crate::store::dir().map(|d| get::download_at(&get::dir(&d), &item));
                let said = kept
                    .and_then(|k| std::fs::read(k).ok())
                    .ok_or_else(|| format!("{} is no longer kept to put back", item.name))
                    .and_then(|b| self.extra_install(&item, &b));
                self.extra.say(said.map_or_else(|why| why, |_| format!("Put back {}", item.name)), None);
            }
        }
    }

    /// The card's button: a download for Install or Update, else the skin worn.
    fn extra_act(&mut self, n: usize) {
        let Some(item) = self.extra.list.get(n).cloned() else { return };
        self.extra.focus = Some(n);
        if self.extra.job(&item.id).is_some() {
            return;
        }
        if !catalogue::fits(&item) {
            return self.extra.say(format!("{} needs DJ Sugar {} or newer", item.name, item.min_app), None);
        }
        let have = get::have(crate::store::dir().as_deref(), &self.extra.records, &item);
        let update = matches!(&have, Have::Yes(v) if catalogue::newer(&item.version, v));
        if have == Have::No || update {
            let got = Arc::new(AtomicU64::new(0));
            self.extra.jobs.push(Job { id: item.id.clone(), got: got.clone(), total: item.size });
            let (tx, id, url) = (self.extra.tx.clone(), item.id.clone(), get::url(&item.file));
            let _ = std::thread::Builder::new().name("extra download".into()).spawn(move || {
                let bytes = get::fetch(&url, catalogue::FILE_MOST, &got);
                let _ = tx.send(Came::File(id, bytes));
            });
            return;
        }
        if item.kind() != Kind::Skin {
            return;
        }
        let Some(id) = get::skin_id(&self.extra.records, &item) else { return };
        let mut worn = false;
        for part in crate::skin::Part::BOTH {
            if item.built_in || self.skins.listed[part as usize].iter().any(|l| l.id == id) {
                worn |= self.skins.wear(part, &id).is_ok();
            }
        }
        let said = if worn { format!("Wearing {}", item.name) } else { format!("Could not wear {}", item.name) };
        self.extra.say(said, None);
    }

    fn extra_remove(&mut self, n: usize) {
        let Some(item) = self.extra.list.get(n).cloned() else { return };
        let Some(root) = crate::store::dir() else { return };
        match get::uninstall(&root, &item, &mut self.skins) {
            Ok(()) => {
                self.extra.records = get::records(&root);
                let undo = get::download_at(&get::dir(&root), &item).is_file().then(|| item.clone());
                self.extra.say(format!("Removed {}", item.name), undo);
            }
            Err(why) => self.extra.say(format!("Could not remove {}: {why}", item.name), None),
        }
    }

    /// The arrows move between cards, Tab between kinds, Enter presses the card's button, Delete uninstalls
    /// and F5 asks the site again; false for any other key.
    pub(crate) fn extra_key(&mut self, key: Key, m: Mods) -> bool {
        if self.view != View::Extra || self.prefs.is_some() || m.ctrl || m.alt {
            return false;
        }
        let shown = self.extra.shown();
        let at = self.extra.focus.and_then(|f| shown.iter().position(|&n| n == f));
        let cols = self.extra.cols.max(1) as isize;
        let step = |d: isize| at.map_or(0, |a| (a as isize + d).clamp(0, shown.len() as isize - 1) as usize);
        let to = match key {
            Key::Left => step(-1),
            Key::Right => step(if at.is_some() { 1 } else { 0 }),
            Key::Up => step(-cols),
            Key::Down => step(if at.is_some() { cols } else { 0 }),
            Key::Home => 0,
            Key::End => shown.len().saturating_sub(1),
            Key::Tab => {
                let tabs = self.extra.tabs();
                let now = tabs.iter().position(|&k| k == self.extra.tab).unwrap_or(0);
                let next = (now + if m.shift { tabs.len() - 1 } else { 1 }) % tabs.len();
                self.extra_tap(Tap::Tab(next as u8));
                return true;
            }
            Key::F(5) => {
                self.extra_refresh();
                return true;
            }
            Key::Enter | Key::Delete | Key::Backspace => {
                let Some(&n) = at.and_then(|a| shown.get(a)) else { return false };
                let t = if key == Key::Enter { Tap::Act(n as u16) } else { Tap::Remove(n as u16) };
                self.extra_tap(t);
                return true;
            }
            _ => return false,
        };
        if let Some(&n) = shown.get(to) {
            self.extra.focus = Some(n);
            self.extra.reveal = true;
        }
        true
    }
}
