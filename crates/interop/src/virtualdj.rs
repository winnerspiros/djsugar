//! VirtualDJ's `database.xml` and its lists. Each `Song` holds `Tags` (Author, Title, Album, Genre, Stars),
//! `Infos` (SongLength, UserColor as ARGB), `Scan` (Bpm as seconds a beat, Key) and `Poi` points: a `beatgrid`
//! anchor, numbered `cue`s (from 1) and saved `loop`s (Size in beats). Lists are `.vdjfolder` files under
//! `MyLists` beside the database, a folder of them a folder of lists.
//!
//! Writing changes the database in place, after a copy of it is kept: songs of ours get our tags, grid, cues and
//! loops, VirtualDJ's other points and counts stay, and lists of the same name are replaced.

use std::path::{Path, PathBuf};

use crate::xml::{self, Node, num};
use crate::{Grid, Key, Library, List, Mark, Track, Written};

const OURS: [&str; 3] = ["cue", "loop", "beatgrid"];

pub fn read(path: &Path) -> Result<Library, String> {
    let root = xml::parse(&xml::read_text(path)?)?;
    if root.name != "VirtualDJ_Database" {
        return Err("not a VirtualDJ database".into());
    }
    let mut lib = Library::default();
    for s in root.all("Song") {
        let Some(file) = s.attr("FilePath").filter(|p| !p.contains("://") && !p.ends_with(".vdjcache")) else {
            continue;
        };
        let i = lib.track(PathBuf::from(file));
        song(s, &mut lib.tracks[i]);
    }
    let lists = path.parent().unwrap_or(Path::new(".")).join("MyLists");
    read_lists(&lists, &mut Vec::new(), &mut lib);
    Ok(lib)
}

fn song(s: &Node, t: &mut Track) {
    if let Some(tags) = s.child("Tags") {
        t.title = tags.text_of("Title");
        t.artist = tags.text_of("Author");
        t.album = tags.text_of("Album");
        t.genre = tags.text_of("Genre");
        t.rating = tags.num("Stars").unwrap_or(0.0).clamp(0.0, 5.0) as u8;
    }
    if let Some(infos) = s.child("Infos") {
        t.secs = infos.num("SongLength").unwrap_or(0.0);
        t.colour = infos.num("UserColor").map(|c| c as u32 & 0xff_ffff);
    }
    if let Some(scan) = s.child("Scan") {
        // Seconds a beat, written to six places: the tempo is good to four.
        t.bpm = scan.num("Bpm").filter(|b| *b > 0.0).map_or(0.0, |b| (60e4 / b).round() / 1e4);
        t.key = scan.attr("Key").and_then(Key::parse);
    }
    let beat = if t.bpm > 0.0 { 60.0 / t.bpm } else { 0.0 };
    for p in s.all("Poi") {
        let Some(pos) = p.num("Pos") else { continue };
        let pad = p.num("Num").filter(|n| *n >= 1.0).map(|n| n as u8 - 1);
        let name = p.text_of("Name");
        match p.attr("Type").unwrap_or("cue") {
            "beatgrid" if t.grid.is_none() => {
                let bpm = p.num("Bpm").unwrap_or(t.bpm);
                if bpm > 0.0 {
                    t.grid = Some(Grid { bpm, first: pos });
                }
            }
            "cue" => {
                let colour = p.num("Color").map(|c| c as u32 & 0xff_ffff);
                t.marks.push(Mark { pad, start: pos, end: None, name, colour });
            }
            "loop" if beat > 0.0 => {
                let end = ((pos + p.num("Size").unwrap_or(0.0) * beat) * 1000.0).round() / 1000.0;
                t.marks.push(Mark { pad, start: pos, end: Some(end), name, colour: None });
            }
            _ => {}
        }
    }
}

fn read_lists(dir: &Path, folders: &mut Vec<String>, lib: &mut Library) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if p.is_dir() {
            folders.push(p.file_name().unwrap_or_default().to_string_lossy().into_owned());
            read_lists(&p, folders, lib);
            folders.pop();
        } else if p.extension().is_some_and(|e| e == "vdjfolder")
            && let Ok(root) = xml::read_text(&p).and_then(|t| xml::parse(&t))
        {
            let songs: Vec<PathBuf> = root.all("song").filter_map(|s| s.attr("path")).map(PathBuf::from).collect();
            let tracks = songs.into_iter().map(|s| lib.track(s)).collect();
            lib.lists.push(List { folders: folders.clone(), name, tracks });
        }
    }
}

pub fn write(lib: &Library, path: &Path) -> Result<Written, String> {
    let mut root = if path.is_file() {
        xml::parse(&xml::read_text(path)?)?
    } else {
        Node::new("VirtualDJ_Database").with("Version", "2024")
    };
    if root.name != "VirtualDJ_Database" {
        return Err("not a VirtualDJ database".into());
    }
    crate::back_up(path)?;
    let mut at: std::collections::HashMap<String, usize> = root
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((crate::path_key(Path::new(s.attr("FilePath")?)), i)))
        .collect();
    for t in &lib.tracks {
        let i = *at.entry(crate::path_key(&t.path)).or_insert_with(|| {
            let size = std::fs::metadata(&t.path).map_or(0, |m| m.len());
            root.children.push(Node::new("Song").with("FilePath", t.path.display()).with("FileSize", size));
            root.children.len() - 1
        });
        put(&mut root.children[i], t);
    }
    let home = path.parent().unwrap_or(Path::new("."));
    for l in &lib.lists {
        let mut dir = home.join("MyLists");
        dir.extend(l.folders.iter().map(|f| safe(f)));
        let mut folder = Node::new("VirtualFolder").with("noDuplicates", "no");
        for (idx, &n) in l.tracks.iter().enumerate() {
            let t = &lib.tracks[n];
            folder.children.push(
                Node::new("song")
                    .with("path", t.path.display())
                    .with("songlength", num(t.secs))
                    .with("bpm", num(t.bpm))
                    .with("key", t.key.map(Key::name).unwrap_or_default())
                    .with("artist", &t.artist)
                    .with("title", &t.title)
                    .with("idx", idx),
            );
        }
        crate::write_whole(&dir.join(format!("{}.vdjfolder", safe(&l.name))), xml::document(&folder).as_bytes())?;
    }
    crate::write_whole(path, xml::document(&root).as_bytes())?;
    Ok(Written { tracks: lib.tracks.len(), lists: lib.lists.len(), ..Written::default() })
}

/// Our track's tags and points on a song, keeping what VirtualDJ has that we do not.
fn put(s: &mut Node, t: &Track) {
    let tags = s.child_mut("Tags");
    for (k, v) in [("Author", &t.artist), ("Title", &t.title), ("Album", &t.album), ("Genre", &t.genre)] {
        if !v.is_empty() {
            tags.set(k, v);
        }
    }
    tags.set("Stars", t.rating.min(5));
    let infos = s.child_mut("Infos");
    if t.secs > 0.0 {
        infos.set("SongLength", num(t.secs));
    }
    if let Some(c) = t.colour {
        infos.set("UserColor", 0xff00_0000u32 | c);
    }
    let scan = s.child_mut("Scan");
    if t.bpm > 0.0 {
        scan.set("Bpm", num(60.0 / t.bpm));
    }
    if let Some(k) = t.key {
        scan.set("Key", k.name());
    }
    s.children.retain(|c| c.name != "Poi" || !OURS.contains(&c.attr("Type").unwrap_or("cue")));
    if let Some(g) = t.grid {
        s.children.push(Node::new("Poi").with("Pos", num(g.first)).with("Type", "beatgrid").with("Bpm", num(g.bpm)));
    }
    let beat = if t.bpm > 0.0 { 60.0 / t.bpm } else { 0.0 };
    for m in &t.marks {
        let mut p = Node::new("Poi").with("Pos", num(m.start));
        if let Some(pad) = m.pad {
            p.set("Num", u32::from(pad) + 1);
        }
        match m.end {
            Some(_) if beat == 0.0 => continue,
            Some(end) => {
                p.set("Type", "loop");
                p.set("Size", num((end - m.start) / beat));
            }
            None => p.set("Type", "cue"),
        }
        if !m.name.is_empty() {
            p.set("Name", &m.name);
        }
        if let (Some(c), None) = (m.colour, m.end) {
            p.set("Color", 0xff00_0000u32 | c);
        }
        s.children.push(p);
    }
}

/// A name a file can have on any system.
pub(crate) fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_end_matches('.');
    if s.is_empty() { "_".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_keeps_what_virtualdj_has() {
        let dir = std::env::temp_dir().join("sugar-interop-vdj");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("database.xml");
        std::fs::write(
            &db,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<VirtualDJ_Database Version=\"2024\">\r\n\
             <Song FilePath=\"/m/b.flac\" FileSize=\"9\">\r\n <Infos PlayCount=\"7\" />\r\n\
             <Poi Pos=\"5\" Type=\"automix\" Point=\"realStart\" />\r\n<Poi Pos=\"9\" Num=\"2\" Type=\"cue\" />\r\n\
             </Song>\r\n</VirtualDJ_Database>\r\n",
        )
        .unwrap();
        let lib = crate::tests::sample(Path::new("/m"));
        write(&lib, &db).unwrap();
        assert!(dir.join("database.xml.djsugar-backup").is_file());
        let text = std::fs::read_to_string(&db).unwrap();
        assert!(text.contains("PlayCount=\"7\"") && text.contains("automix") && !text.contains("Pos=\"9\""));
        let back = read(&db).unwrap();
        let mut want = lib.clone();
        // The memory cue has no pad in VirtualDJ either; b's song was VirtualDJ's first, so comes first.
        want.tracks.swap(0, 1);
        for l in &mut want.lists {
            l.tracks.iter_mut().for_each(|t| *t = 1 - *t);
        }
        assert_eq!(back.tracks, want.tracks);
        let mut lists = back.lists.clone();
        lists.sort_by_key(|l| l.folders.len());
        assert_eq!(lists, want.lists);
        let _ = std::fs::remove_dir_all(dir);
    }
}
