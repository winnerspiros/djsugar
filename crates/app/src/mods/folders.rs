//! Where each kind of the user's own things is kept, inside the app's data folder: one table of names.

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folder {
    DjSkins,
    PlayerSkins,
    Packs,
    Mixes,
    Sets,
    Effects,
    Samples,
    Lights,
    Screens,
    Controllers,
    Recordings,
    Exports,
    Songs,
    Lyrics,
    /// Service mods, `.djsmod`.
    Mods,
}

/// Each folder, its path under the data folder, and what it is called on the Files page.
pub const FOLDERS: [(Folder, &str, &str); 15] = [
    (Folder::DjSkins, "skins/dj", "DJ skins"),
    (Folder::PlayerSkins, "skins/player", "Player skins"),
    (Folder::Packs, "packs", "Packs"),
    (Folder::Mixes, "mixes", "Ready mixes"),
    (Folder::Sets, "sets", "Sets"),
    (Folder::Effects, "effects", "Effect presets"),
    (Folder::Samples, "samples", "Samples"),
    (Folder::Lights, "lights", "Light shows, rigs and fixtures"),
    (Folder::Screens, "screens", "Screen looks and clips"),
    (Folder::Controllers, "controllers", "Controller mappings"),
    (Folder::Recordings, "recordings", "Recordings"),
    (Folder::Exports, "exports", "Exports"),
    (Folder::Songs, "songs", "Songs, which join the library"),
    (Folder::Lyrics, "lyrics", "Lyrics, by song file name or artist - title"),
    (Folder::Mods, "mods", "Service mods"),
];

impl Folder {
    pub fn name(self) -> &'static str {
        FOLDERS.iter().find(|f| f.0 == self).map_or("", |f| f.1)
    }

    /// The folder in the app's data, made when missing; none in tests, which keep nothing on disk.
    pub fn path(self) -> Option<PathBuf> {
        let at = crate::store::dir()?.join(self.name());
        std::fs::create_dir_all(&at).ok()?;
        Some(at)
    }
}

/// The files a folder holds, by name, hidden ones and part-written ones left out.
pub fn files_in(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.') && !n.ends_with(".part"))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_has_one_place_of_its_own() {
        for (i, a) in FOLDERS.iter().enumerate() {
            assert_eq!(a.0.name(), a.1);
            assert!(FOLDERS[i + 1..].iter().all(|b| b.0 != a.0 && b.1 != a.1));
        }
    }

    #[test]
    fn the_android_files_app_shows_every_folder() {
        let java = include_str!("../../../../platform/android/java/app/djsugar/Folders.java");
        for (_, name, _) in FOLDERS {
            let top = name.split('/').next().unwrap();
            assert!(java.contains(&format!("\"{top}\"")), "{top} is not shown on Android");
        }
    }

    #[test]
    fn a_folders_files_leave_out_hidden_and_half_written_ones() {
        let d = std::env::temp_dir().join(format!("djsugar-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for n in ["b.djsskin", "a.djsskin", ".hidden", "c.part"] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        let names: Vec<_> = files_in(&d).iter().map(|p| p.file_name().unwrap().to_owned()).collect();
        assert_eq!(names, ["a.djsskin", "b.djsskin"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
