//! Where each app keeps its library by default on Windows, macOS, Linux and Android, and on the disks plugged in,
//! so the libraries on this device can be offered without the DJ looking for them.

use std::path::{Path, PathBuf};

use crate::Format;

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// The tops of the disks plugged in: drive letters on Windows, mounted volumes elsewhere, cards on a phone.
fn disks() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if cfg!(windows) {
        out.extend((b'D'..=b'Z').map(|d| PathBuf::from(format!("{}:\\", d as char))).filter(|p| p.is_dir()));
        return out;
    }
    let user = std::env::var("USER").unwrap_or_default();
    let roots =
        ["/Volumes".into(), "/storage".into(), format!("/media/{user}"), format!("/run/media/{user}"), "/mnt".into()];
    for root in roots {
        out.extend(std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()));
    }
    out
}

/// The libraries found here: each app's, then those on other disks, newest Traktor first.
pub fn found() -> Vec<(Format, PathBuf)> {
    let mut out: Vec<(Format, PathBuf)> = Vec::new();
    let mut add = |f: Format, p: PathBuf| {
        if p.exists() && !out.iter().any(|(_, q)| crate::same_file(q, &p)) {
            out.push((f, p));
        }
    };
    let home = home().unwrap_or_default();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData/Local"));
    let documents = [home.join("Documents"), home.join("OneDrive/Documents")];
    let music = home.join("Music");
    for d in &documents {
        add(Format::Rekordbox, d.join("rekordbox.xml"));
    }
    add(Format::Rekordbox, music.join("rekordbox.xml"));
    add(Format::Serato, music.join("_Serato_"));
    for d in &documents {
        for dir in traktor_dirs(&d.join("Native Instruments")) {
            add(Format::Traktor, dir.join("collection.nml"));
        }
    }
    add(Format::Engine, music.join("Engine Library/Database2/m.db"));
    for p in [
        "Library/Application Support/VirtualDJ/database.xml",
        "Documents/VirtualDJ/database.xml",
        "OneDrive/Documents/VirtualDJ/database.xml",
        ".vdj/database.xml",
    ] {
        add(Format::VirtualDj, home.join(p));
    }
    for p in ["iTunes/iTunes Music Library.xml", "iTunes/iTunes Library.xml", "Music/Library.xml"] {
        add(Format::Itunes, music.join(p));
    }
    for p in [
        home.join(".mixxx/mixxxdb.sqlite"),
        home.join(".local/share/mixxx/mixxxdb.sqlite"),
        home.join(".var/app/org.mixxx.Mixxx/.mixxx/mixxxdb.sqlite"),
        home.join("Library/Containers/org.mixxx.mixxx/Data/Library/Application Support/Mixxx/mixxxdb.sqlite"),
        home.join("Library/Application Support/Mixxx/mixxxdb.sqlite"),
        local.join("Mixxx/mixxxdb.sqlite"),
    ] {
        add(Format::Mixxx, p);
    }
    for disk in disks() {
        add(Format::Serato, disk.join("_Serato_"));
        add(Format::Rekordbox, disk.join("PIONEER/rekordbox/export.pdb"));
        add(Format::Engine, disk.join("Engine Library/Database2/m.db"));
        add(Format::VirtualDj, disk.join("VirtualDJ/database.xml"));
        if let Some(found) = phone_folder(&disk) {
            add(Format::VirtualDj, found);
        }
    }
    out.retain(|(f, p)| *f != Format::Serato || p.join("database V2").is_file());
    out
}

/// VirtualDJ on a phone keeps its folder at the top of the storage.
fn phone_folder(disk: &Path) -> Option<PathBuf> {
    let p = disk.join("0/VirtualDJ/database.xml");
    p.is_file().then_some(p)
}

/// Traktor's folders (`Traktor 3.11.1`, `Traktor Pro 3`...), the newest first.
fn traktor_dirs(ni: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(ni)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Traktor")))
        .collect();
    dirs.sort_by_key(|p| {
        std::cmp::Reverse(std::fs::metadata(p.join("collection.nml")).and_then(|m| m.modified()).ok())
    });
    dirs
}

/// Where an app written in place keeps its library when it is not here yet: Serato and VirtualDJ make theirs from
/// the files written; Engine DJ and Mixxx must have run once.
pub fn default_for(format: Format) -> Option<PathBuf> {
    let home = home()?;
    match format {
        Format::Serato => Some(home.join("Music/_Serato_")),
        Format::VirtualDj if cfg!(target_os = "macos") => {
            Some(home.join("Library/Application Support/VirtualDJ/database.xml"))
        }
        Format::VirtualDj => Some(home.join("Documents/VirtualDJ/database.xml")),
        _ => None,
    }
}
