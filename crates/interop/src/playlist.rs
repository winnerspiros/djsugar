//! Playlist files every player reads: M3U/M3U8 (`#EXTINF:secs,Artist - Title`, then the file) and PLS
//! (`FileN=`, `TitleN=`, `LengthN=`). A file is one list named after it; a folder of them is many, its own folders
//! the lists' folders. Paths in them may be relative to the file.

use std::path::{Path, PathBuf};

use crate::{Library, List, Written};

pub fn read(path: &Path) -> Result<Library, String> {
    let mut lib = Library::default();
    if path.is_dir() {
        read_dir(path, &mut Vec::new(), &mut lib);
    } else {
        read_file(path, Vec::new(), &mut lib)?;
    }
    Ok(lib)
}

fn read_dir(dir: &Path, folders: &mut Vec<String>, lib: &mut Library) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            folders.push(p.file_name().unwrap_or_default().to_string_lossy().into_owned());
            read_dir(&p, folders, lib);
            folders.pop();
        } else if p.extension().is_some_and(|e| ["m3u", "m3u8", "pls"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
            let _ = read_file(&p, folders.clone(), lib);
        }
    }
}

fn read_file(path: &Path, folders: Vec<String>, lib: &mut Library) -> Result<(), String> {
    let text = crate::xml::read_text(path)?;
    let base = path.parent().unwrap_or(Path::new("."));
    let place = |line: &str| {
        let p = if line.starts_with("file:") { crate::from_url(line) } else { PathBuf::from(line.replace('\\', "/")) };
        if p.is_absolute() || line.as_bytes().get(1) == Some(&b':') { p } else { base.join(p) }
    };
    let pls = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pls"));
    let mut tracks = Vec::new();
    // What the line before a file said of it: its length, and artist and title.
    let mut said: Option<(f64, String)> = None;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if pls {
            let Some((k, v)) = line.split_once('=') else { continue };
            let Some(n) = k.strip_prefix("File").and_then(|n| n.parse::<usize>().ok()) else { continue };
            let i = lib.track(place(v));
            let field = |name: &str| {
                text.lines().find_map(|l| l.trim().strip_prefix(&format!("{name}{n}="))).map(str::to_string)
            };
            name(&mut lib.tracks[i], &field("Title").unwrap_or_default());
            lib.tracks[i].secs = field("Length").and_then(|l| l.parse().ok()).filter(|s: &f64| *s > 0.0).unwrap_or(0.0);
            tracks.push(i);
        } else if let Some(info) = line.strip_prefix("#EXTINF:") {
            let (secs, title) = info.split_once(',').unwrap_or((info, ""));
            said = Some((secs.trim().parse().unwrap_or(0.0), title.trim().to_string()));
        } else if !line.starts_with('#') {
            let i = lib.track(place(line));
            if let Some((secs, title)) = said.take() {
                name(&mut lib.tracks[i], &title);
                lib.tracks[i].secs = secs.max(0.0);
            }
            tracks.push(i);
        }
    }
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    lib.lists.push(List { folders, name, tracks });
    Ok(())
}

/// "Artist - Title" on a track.
fn name(t: &mut crate::Track, text: &str) {
    match text.split_once(" - ") {
        Some((a, b)) => (t.artist, t.title) = (a.trim().into(), b.trim().into()),
        None => t.title = text.trim().into(),
    }
}

/// Each list as a file in `dir`, in folders as the list is.
pub fn write(lib: &Library, dir: &Path, pls: bool) -> Result<Written, String> {
    for l in &lib.lists {
        let mut file = dir.to_path_buf();
        file.extend(l.folders.iter().map(|f| crate::virtualdj::safe(f)));
        file.push(format!("{}.{}", crate::virtualdj::safe(&l.name), if pls { "pls" } else { "m3u8" }));
        let tracks: Vec<&crate::Track> = l.tracks.iter().map(|&t| &lib.tracks[t]).collect();
        let by = |t: &crate::Track| {
            if t.artist.is_empty() { t.title.clone() } else { format!("{} - {}", t.artist, t.title) }
        };
        let mut text = String::new();
        if pls {
            text += "[playlist]\n";
            for (n, t) in tracks.iter().enumerate() {
                let n = n + 1;
                text +=
                    &format!("File{n}={}\nTitle{n}={}\nLength{n}={}\n", t.path.display(), by(t), t.secs.round() as i64);
            }
            text += &format!("NumberOfEntries={}\nVersion=2\n", tracks.len());
        } else {
            text += "#EXTM3U\n";
            for t in tracks {
                text += &format!("#EXTINF:{},{}\n{}\n", t.secs.round() as i64, by(t), t.path.display());
            }
        }
        crate::write_whole(&file, text.as_bytes())?;
    }
    let tracks = lib.lists.iter().flat_map(|l| &l.tracks).collect::<std::collections::HashSet<_>>().len();
    Ok(Written { tracks, lists: lib.lists.len(), ..Written::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path with no relative part on this system: Windows puts a root-only path on the playlist's drive.
    const ROOT: &str = if cfg!(windows) { "C:/m" } else { "/m" };

    #[test]
    fn round_trips_both_kinds() {
        for pls in [false, true] {
            let dir = std::env::temp_dir().join(format!("sugar-interop-playlists-{pls}"));
            let _ = std::fs::remove_dir_all(&dir);
            let lib = crate::tests::sample(Path::new(ROOT));
            write(&lib, &dir, pls).unwrap();
            let back = read(&dir).unwrap();
            let names: Vec<_> = back.lists.iter().map(|l| (l.folders.clone(), l.name.clone())).collect();
            assert_eq!(names, vec![(vec!["Gigs".into(), "2026".into()], "Friday".into()), (vec![], "Warm up".into())]);
            let b = &back.tracks[back.lists[1].tracks[0]];
            assert_eq!(
                (b.path.as_path(), b.artist.as_str(), b.title.as_str(), b.secs),
                (Path::new(ROOT).join("b.flac").as_path(), "Someone", "B", 90.0)
            );
            assert_eq!(back.lists[1].tracks.len(), 2);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn relative_paths_are_from_the_file() {
        let dir = std::env::temp_dir().join("sugar-interop-m3u-relative");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Set.m3u");
        std::fs::write(&file, format!("#EXTM3U\r\n#EXTINF:61,X - Y\r\nsub\\a.mp3\r\nfile:///{ROOT}/b%20c.mp3\r\n"))
            .unwrap();
        let lib = read(&file).unwrap();
        assert_eq!(lib.tracks[0].path, dir.join("sub/a.mp3"));
        assert_eq!((lib.tracks[0].artist.as_str(), lib.tracks[0].secs), ("X", 61.0));
        assert_eq!(lib.tracks[1].path, Path::new(ROOT).join("b c.mp3"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
