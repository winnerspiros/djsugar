//! The skins on hand: the built-in ones and those installed in the skins folders, which one each part wears,
//! and the way back to Default when a skin fails to load or the app closed unexpectedly wearing one.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{Covers, Part, Skin};
use crate::mods::folders::{self, Folder};

/// The file naming each part's skin, and the one that says a skin of the user's was being worn.
const CHOSEN: &str = "skins/chosen.txt";
const WEARING: &str = "skins/.wearing";
/// Where files opened from other apps are left for the app to take in.
const INBOX: &str = "inbox";
/// Frames drawn with a skin before it is trusted not to be what closed the app.
const TRUSTED_AFTER: u32 = 240;

/// One skin in a picker's list.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    /// The built-in's id, or the installed file's name.
    pub id: String,
    pub name: String,
    pub author: String,
    pub covers: Covers,
    pub path: Option<PathBuf>,
    /// Why it cannot be worn, when it cannot.
    pub broken: Option<String>,
    /// Its main colours for the part, as [`Skin::swatch`] gives them.
    pub swatch: [u32; 5],
}

/// The folder a skin for these parts is installed in.
pub fn folder(covers: Covers) -> Folder {
    if covers == Covers::Player { Folder::PlayerSkins } else { Folder::DjSkins }
}

/// The skins `part` can wear: built-ins first, then the installed ones by name. Broken files are listed too,
/// with why, so a file dropped into the folder by hand that does not read is seen and not just missing.
pub fn list(root: Option<&Path>, part: Part) -> Vec<Listed> {
    let mut out: Vec<Listed> = super::BUILT_IN
        .iter()
        .filter_map(|(id, _)| {
            let s = super::built_in(id)?;
            Some(Listed {
                id: (*id).into(),
                swatch: s.swatch(part),
                name: s.name,
                author: s.author,
                covers: s.covers,
                path: None,
                broken: None,
            })
        })
        .collect();
    let Some(root) = root else { return out };
    let mut mine = Vec::new();
    for f in [Folder::DjSkins, Folder::PlayerSkins] {
        for path in folders::files_in(&root.join(f.name())) {
            let Some(id) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
            if !id.to_ascii_lowercase().ends_with(".djsskin") {
                continue;
            }
            let read = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| Skin::open(&b));
            let row = match read {
                Ok(s) if !s.covers.has(part) => continue,
                Ok(s) => Listed {
                    id,
                    swatch: s.swatch(part),
                    name: s.name,
                    author: s.author,
                    covers: s.covers,
                    path: Some(path),
                    broken: None,
                },
                Err(why) => Listed {
                    name: id.clone(),
                    id,
                    author: String::new(),
                    covers: Covers::Both,
                    swatch: [0x2a2a2e; 5],
                    path: Some(path),
                    broken: Some(why),
                },
            };
            mine.push(row);
        }
    }
    mine.sort_by_key(|l| l.name.to_lowercase());
    out.extend(mine);
    out
}

/// A file name for a skin called `name`: letters, digits and dashes.
pub fn file_name(name: &str) -> String {
    let mut s: String =
        name.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).take(48).collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let s = s.trim_matches('-');
    format!("{}.djsskin", if s.is_empty() { "skin" } else { s })
}

/// Where a checked skin goes, and whether one is there already.
pub fn destination(root: &Path, skin: &Skin) -> (PathBuf, bool) {
    let at = root.join(folder(skin.covers).name()).join(file_name(&skin.name));
    let there = at.exists();
    (at, there)
}

/// Writes `bytes` to `at` whole or not at all: through a part file renamed into place.
pub fn write_whole(at: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = at.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = at.with_extension("part");
    std::fs::write(&part, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&part, at).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

/// What a part wears and what the app read for it.
#[derive(Debug)]
pub struct Worn {
    pub id: String,
    pub skin: Skin,
    path: Option<PathBuf>,
    changed: Option<SystemTime>,
}

impl Worn {
    /// Whether it is one of the user's, which can be deleted, and not one that came with the app.
    pub fn imported(&self) -> bool {
        self.path.is_some()
    }

    fn built_in(id: &str) -> Self {
        let skin = super::built_in(id).unwrap_or_default();
        Self { id: id.into(), skin, path: None, changed: None }
    }
}

/// The skins worn, kept with the app's state.
#[derive(Debug)]
pub struct Skins {
    root: Option<PathBuf>,
    pub dj: Worn,
    pub player: Worn,
    /// Counts up each change, for the painter to take the new colours once.
    pub rev: u64,
    frames: u32,
    ticks: u32,
    /// What to tell the user: a skin put aside, a file that did not read.
    pub said: Option<String>,
    /// The skins each part can wear, and the folders as looked over: read again when Settings opens a page.
    pub listed: [Vec<Listed>; 2],
    pub looked: Vec<crate::mods::route::Looked>,
    pub looked_for: Option<usize>,
    /// The folder whose files the Files page lists, by its place.
    pub listing: Option<u8>,
}

impl Default for Skins {
    fn default() -> Self {
        Self {
            root: None,
            dj: Worn::built_in("default"),
            player: Worn::built_in("default"),
            rev: 1,
            frames: 0,
            ticks: 0,
            said: None,
            listed: Default::default(),
            looked: Vec::new(),
            looked_for: None,
            listing: None,
        }
    }
}

impl Skins {
    /// The skins chosen under `root`, Default for a part whose skin does not read; when the app last closed
    /// unexpectedly while wearing one of the user's, Default for both and the user told.
    pub fn load(root: Option<PathBuf>, was_oled: bool) -> Self {
        let mut s = Skins { root, ..Skins::default() };
        let Some(root) = s.root.clone() else { return s };
        let chosen = std::fs::read(root.join(CHOSEN)).ok().map(|b| crate::mods::manifest::Manifest::parse(&b));
        if root.join(WEARING).exists() {
            let _ = std::fs::remove_file(root.join(WEARING));
            s.said = Some("The app closed while wearing your skin, so it is wearing Default now. Pick the skin again in Settings > Look.".into());
            s.save();
            return s;
        }
        for part in Part::BOTH {
            let id = chosen
                .as_ref()
                .and_then(|m| m.get(part.key()).map(str::to_owned))
                .unwrap_or_else(|| if was_oled { "oled".into() } else { "default".into() });
            if let Err(why) = s.wear(part, &id) {
                s.said = Some(format!("Your skin could not be read ({why}), so Default is worn."));
            }
        }
        s
    }

    /// Reads the folders again for the lists Settings shows.
    pub fn look_again(&mut self) {
        self.listed = Part::BOTH.map(|p| list(self.root.as_deref(), p));
        self.looked = self.root.as_deref().map(crate::mods::route::scan).unwrap_or_default();
    }

    /// Takes in the files other apps handed over, left in the inbox folder.
    fn take_inbox(&mut self) {
        let Some(inbox) = self.root.as_ref().map(|r| r.join(INBOX)) else { return };
        for file in folders::files_in(&inbox) {
            self.said = Some(self.take(&file));
            let _ = std::fs::remove_file(&file);
        }
    }

    /// Takes in a chosen file of any of the app's formats, and says what became of it.
    pub fn take(&mut self, path: &Path) -> String {
        let Some(root) = self.root.clone() else { return "No app folder to keep it in".into() };
        let said = match crate::mods::route::take_file(&root, path) {
            Ok(t) => {
                let n = t.kept.len();
                let mut said = format!("Imported {n} file{}", if n == 1 { "" } else { "s" });
                if !t.pack.is_empty() {
                    said += &format!(" from {}", t.pack);
                }
                if let Some((name, why)) = t.skipped.first() {
                    said += &format!("; skipped {} ({name}: {why})", t.skipped.len());
                }
                said
            }
            Err(why) => format!("Could not import it: {why}"),
        };
        crate::mods::service::load(&root.join(crate::mods::folders::Folder::Mods.name()));
        self.look_again();
        said
    }

    pub fn worn(&self, part: Part) -> &Worn {
        match part {
            Part::Dj => &self.dj,
            Part::Player => &self.player,
        }
    }

    fn worn_mut(&mut self, part: Part) -> &mut Worn {
        match part {
            Part::Dj => &mut self.dj,
            Part::Player => &mut self.player,
        }
    }

    /// Wears the skin `id` on `part`: a built-in's id or an installed file's name. Stays as it was when it fails.
    pub fn wear(&mut self, part: Part, id: &str) -> Result<(), String> {
        let worn = if super::BUILT_IN.iter().any(|b| b.0 == id) {
            Worn::built_in(id)
        } else {
            let root = self.root.as_ref().ok_or("no app folder")?;
            if !crate::mods::zip::safe_name(id) || id.contains('/') {
                return Err("not a skin's name".into());
            }
            let path = [Folder::DjSkins, Folder::PlayerSkins]
                .iter()
                .map(|f| root.join(f.name()).join(id))
                .find(|p| p.is_file())
                .ok_or("the skin's file is gone")?;
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let skin = Skin::open(&bytes)?;
            let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            Worn { id: id.into(), skin, path: Some(path), changed }
        };
        *self.worn_mut(part) = worn;
        self.rev += 1;
        self.frames = 0;
        self.save();
        Ok(())
    }

    /// Both parts back to Default: the way out of any skin, kept in Settings whatever is worn.
    pub fn reset(&mut self) {
        for part in Part::BOTH {
            *self.worn_mut(part) = Worn::built_in("default");
        }
        self.rev += 1;
        self.save();
    }

    fn save(&self) {
        let Some(root) = &self.root else { return };
        let text = format!("dj = {}\nplayer = {}\n", self.dj.id, self.player.id);
        let _ = write_whole(&root.join(CHOSEN), text.as_bytes());
        let mine = self.dj.path.is_some() || self.player.path.is_some();
        if mine {
            let _ = std::fs::write(root.join(WEARING), b"");
        } else {
            let _ = std::fs::remove_file(root.join(WEARING));
        }
    }

    /// Called once a frame is drawn: after enough frames a skin is trusted, and its mark is taken away. Each
    /// second the inbox is emptied and, on computers, a worn skin's file is looked at for edits.
    pub fn drawn(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % 60 == 0 {
            if !cfg!(target_os = "android") {
                self.watch();
            }
            self.take_inbox();
        }
        if self.frames < TRUSTED_AFTER {
            self.frames += 1;
            if self.frames == TRUSTED_AFTER
                && let Some(root) = &self.root
            {
                let _ = std::fs::remove_file(root.join(WEARING));
            }
        }
    }

    /// Reads a worn skin again when its file changed, as it does while someone edits it on a computer.
    pub fn watch(&mut self) {
        for part in Part::BOTH {
            let w = self.worn(part);
            let Some(path) = w.path.clone() else { continue };
            let now = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            if now == w.changed {
                continue;
            }
            let id = w.id.clone();
            if let Err(why) = self.wear(part, &id) {
                self.worn_mut(part).changed = now;
                self.said = Some(format!("The skin you are editing does not read now: {why}"));
            }
        }
    }

    /// Takes away an installed skin, Default worn wherever it was.
    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        let root = self.root.clone().ok_or("no app folder")?;
        if super::BUILT_IN.iter().any(|b| b.0 == id) || !crate::mods::zip::safe_name(id) || id.contains('/') {
            return Err("built-in skins stay".into());
        }
        for f in [Folder::DjSkins, Folder::PlayerSkins] {
            let _ = std::fs::remove_file(root.join(f.name()).join(id));
        }
        for part in Part::BOTH {
            if self.worn(part).id == id {
                *self.worn_mut(part) = Worn::built_in("default");
            }
        }
        self.rev += 1;
        self.save();
        self.look_again();
        Ok(())
    }

    /// The `.djsskin` bytes of what `part` wears, to be edited elsewhere: an installed one as its file is.
    pub fn export(&self, part: Part) -> (String, Vec<u8>) {
        let w = self.worn(part);
        let bytes = w.path.as_ref().and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| w.skin.package());
        (file_name(&w.skin.name), bytes)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn folder_for(test: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("djsugar-skins-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(root: &Path, dir: &str, name: &str, text: &str) {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        std::fs::write(root.join(dir).join(name), crate::mods::zip::write(&[("skin.txt", text.as_bytes())])).unwrap();
    }

    #[test]
    fn the_lists_hold_the_built_ins_then_the_installed_ones_for_that_part() {
        let root = folder_for("list");
        put(&root, "skins/dj", "zed.djsskin", "name = Zed\npart = dj");
        put(&root, "skins/player", "calm.djsskin", "name = Calm\npart = player");
        std::fs::write(root.join("skins/dj/junk.djsskin"), b"not a zip").unwrap();
        let names = |p| list(Some(&root), p).into_iter().map(|l| (l.name, l.broken.is_some())).collect::<Vec<_>>();
        let dj = names(Part::Dj);
        assert_eq!(dj[..2], [("Default".to_owned(), false), ("True OLED".to_owned(), false)]);
        assert!(dj.contains(&("Zed".into(), false)) && dj.contains(&("junk.djsskin".into(), true)));
        assert!(!dj.iter().any(|d| d.0 == "Calm"));
        assert!(names(Part::Player).contains(&("Calm".into(), false)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_skin_the_app_closed_wearing_is_put_aside_on_the_next_launch() {
        let root = folder_for("crash");
        put(&root, "skins/dj", "loud.djsskin", "name = Loud\n[dj]\naccent = #0f0");
        let mut s = Skins::load(Some(root.clone()), false);
        s.wear(Part::Dj, "loud.djsskin").unwrap();
        assert!(root.join(WEARING).exists());
        let again = Skins::load(Some(root.clone()), false);
        assert_eq!(again.dj.id, "default");
        assert!(again.said.is_some());
        let third = Skins::load(Some(root.clone()), false);
        assert_eq!(third.dj.id, "default");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_skin_drawn_long_enough_is_trusted_and_kept_next_launch() {
        let root = folder_for("trust");
        put(&root, "skins/dj", "loud.djsskin", "name = Loud\n[dj]\naccent = #0f0");
        let mut s = Skins::load(Some(root.clone()), false);
        s.wear(Part::Dj, "loud.djsskin").unwrap();
        for _ in 0..TRUSTED_AFTER {
            s.drawn();
        }
        let again = Skins::load(Some(root.clone()), false);
        assert_eq!((again.dj.id.as_str(), again.said.is_none()), ("loud.djsskin", true));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_chosen_skin_that_broke_since_falls_back_to_default_and_says_so() {
        let root = folder_for("broke");
        std::fs::create_dir_all(root.join("skins/dj")).unwrap();
        std::fs::write(root.join(CHOSEN), "dj = gone.djsskin\nplayer = oled\n").unwrap();
        let s = Skins::load(Some(root.clone()), false);
        assert_eq!((s.dj.id.as_str(), s.player.id.as_str()), ("default", "oled"));
        assert!(s.said.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_old_oled_setting_comes_back_as_true_oled() {
        let root = folder_for("legacy");
        let s = Skins::load(Some(root.clone()), true);
        assert_eq!((s.dj.id.as_str(), s.player.id.as_str()), ("oled", "oled"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_edited_skin_is_read_again_and_a_broken_edit_keeps_the_last_good_one() {
        let root = folder_for("watch");
        put(&root, "skins/dj", "e.djsskin", "name = E\n[dj]\naccent = #0f0");
        let mut s = Skins::load(Some(root.clone()), false);
        s.wear(Part::Dj, "e.djsskin").unwrap();
        s.dj.changed = None;
        put(&root, "skins/dj", "e.djsskin", "name = E\n[dj]\naccent = #0af");
        s.watch();
        assert_eq!(s.dj.skin.dj.colour(Part::Dj, "accent"), Some(0x00aaff));
        s.dj.changed = None;
        std::fs::write(root.join("skins/dj/e.djsskin"), b"broken").unwrap();
        s.watch();
        assert_eq!(s.dj.skin.dj.colour(Part::Dj, "accent"), Some(0x00aaff));
        assert!(s.said.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deleting_the_worn_skin_puts_default_on() {
        let root = folder_for("delete");
        put(&root, "skins/dj", "x.djsskin", "name = X");
        let mut s = Skins::load(Some(root.clone()), false);
        s.wear(Part::Dj, "x.djsskin").unwrap();
        s.delete("x.djsskin").unwrap();
        assert_eq!(s.dj.id, "default");
        assert!(s.delete("default").is_err() && s.wear(Part::Dj, "../x").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_left_in_the_inbox_is_taken_in_and_cleared() {
        let root = folder_for("inbox");
        put(&root, INBOX, "shared.djsskin", "name = Shared");
        std::fs::write(root.join(INBOX).join("junk.djsskin"), b"junk").unwrap();
        let mut s = Skins::load(Some(root.clone()), false);
        for _ in 0..60 {
            s.drawn();
        }
        assert!(root.join("skins/dj/shared.djsskin").is_file());
        assert!(folders::files_in(&root.join(INBOX)).is_empty());
        assert!(s.said.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn file_names_are_plain() {
        assert_eq!(file_name("My  Night/../Skin!"), "my-night-skin.djsskin");
        assert_eq!(file_name("..."), "skin.djsskin");
    }
}
