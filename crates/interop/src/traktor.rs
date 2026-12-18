//! Traktor's `collection.nml`: `COLLECTION` holds an `ENTRY` per track, its file in `LOCATION` (a volume, then the
//! folders each after `/:`), its tags in `INFO`, tempo in `TEMPO`, key in `MUSICAL_KEY` and its cues, loops and grid
//! anchor as `CUE_V2` (milliseconds); `PLAYLISTS` is a tree of `NODE`s whose lists name tracks by volume and path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::xml::{self, Node, num};
use crate::{Grid, Key, Library, List, Mark, Written};

/// Traktor's colours 1 to 7.
const COLOURS: [u32; 7] = [0xff0000, 0xff8000, 0xffff00, 0x00ff00, 0x0000ff, 0x8000ff, 0xff00ff];
const CUE: &str = "0";
const GRID: &str = "4";
const LOOP: &str = "5";

pub fn read(path: &Path) -> Result<Library, String> {
    let root = xml::parse(&xml::read_text(path)?)?;
    if root.name != "NML" {
        return Err("not a Traktor collection".into());
    }
    let mut lib = Library::default();
    let mut keys = HashMap::new();
    for e in root.child("COLLECTION").into_iter().flat_map(|c| c.all("ENTRY")) {
        let Some(loc) = e.child("LOCATION") else { continue };
        let file = path_of(&loc.text_of("VOLUME"), &loc.text_of("DIR"), &loc.text_of("FILE"));
        let i = lib.track(file);
        keys.insert(primary_key(&loc.text_of("VOLUME"), &loc.text_of("DIR"), &loc.text_of("FILE")), i);
        let t = &mut lib.tracks[i];
        t.title = e.text_of("TITLE");
        t.artist = e.text_of("ARTIST");
        t.album = e.child("ALBUM").map(|a| a.text_of("TITLE")).unwrap_or_default();
        if let Some(info) = e.child("INFO") {
            t.genre = info.text_of("GENRE");
            t.secs = info.num("PLAYTIME_FLOAT").or_else(|| info.num("PLAYTIME")).unwrap_or(0.0);
            t.rating = (info.num("RANKING").unwrap_or(0.0) / 51.0).round().clamp(0.0, 5.0) as u8;
            t.colour = info.num("COLOR").and_then(|c| COLOURS.get((c as usize).checked_sub(1)?)).copied();
            t.key = info.attr("KEY").and_then(Key::parse);
        }
        t.bpm = e.child("TEMPO").and_then(|x| x.num("BPM")).unwrap_or(0.0);
        if let Some(k) = e.child("MUSICAL_KEY").and_then(|k| k.num("VALUE")).filter(|v| (0.0..24.0).contains(v)) {
            t.key = Some(Key::new(k as u8 % 12, k >= 12.0));
        }
        for c in e.all("CUE_V2") {
            let start = c.num("START").unwrap_or(0.0) / 1000.0;
            match c.attr("TYPE").unwrap_or(CUE) {
                GRID if t.grid.is_none() && t.bpm > 0.0 => {
                    let bpm = c.child("GRID").and_then(|g| g.num("BPM")).unwrap_or(t.bpm);
                    t.grid = Some(Grid { bpm, first: start });
                }
                CUE | LOOP => {
                    let len = c.num("LEN").unwrap_or(0.0) / 1000.0;
                    let looped = c.attr("TYPE") == Some(LOOP) && len > 0.0;
                    let name = c.text_of("NAME");
                    t.marks.push(Mark {
                        pad: c.num("HOTCUE").filter(|h| *h >= 0.0).map(|h| h as u8),
                        start,
                        end: looped.then_some(start + len),
                        name: if name == "n.n." { String::new() } else { name },
                        colour: None,
                    });
                }
                _ => {}
            }
        }
    }
    if let Some(top) = root.child("PLAYLISTS").and_then(|p| p.child("NODE")) {
        lists(top, &mut Vec::new(), &keys, &mut lib.lists);
    }
    Ok(lib)
}

fn lists(node: &Node, folders: &mut Vec<String>, keys: &HashMap<String, usize>, out: &mut Vec<List>) {
    for n in node.child("SUBNODES").into_iter().flat_map(|s| s.all("NODE")) {
        let name = n.text_of("NAME");
        match n.attr("TYPE") {
            Some("FOLDER") => {
                folders.push(name);
                lists(n, folders, keys, out);
                folders.pop();
            }
            Some("PLAYLIST") => {
                let tracks = n
                    .child("PLAYLIST")
                    .into_iter()
                    .flat_map(|p| p.all("ENTRY"))
                    .filter_map(|e| keys.get(&e.child("PRIMARYKEY")?.text_of("KEY").to_lowercase()).copied())
                    .collect();
                // Traktor's preparation and history lists are its own.
                if !name.starts_with('_') {
                    out.push(List { folders: folders.clone(), name, tracks });
                }
            }
            _ => {}
        }
    }
}

/// A file from Traktor's volume and `/:`-separated folders: a Windows drive is the volume itself, a Mac's other
/// disks are under /Volumes, and the start-up disk is the root.
fn path_of(volume: &str, dir: &str, file: &str) -> PathBuf {
    let dir = dir.replace("/:", "/");
    if volume.len() == 2 && volume.ends_with(':') {
        return PathBuf::from(format!("{volume}{dir}{file}"));
    }
    // The start-up disk is mounted under /Volumes too, as a link back to the root.
    let mounted = Path::new("/Volumes").join(volume);
    let root = mounted.canonicalize().is_ok_and(|p| p == Path::new("/"));
    if !volume.is_empty() && cfg!(target_os = "macos") && mounted.is_dir() && !root {
        return PathBuf::from(format!("{}{dir}{file}", mounted.display()));
    }
    PathBuf::from(format!("{dir}{file}"))
}

fn primary_key(volume: &str, dir: &str, file: &str) -> String {
    format!("{volume}{dir}{file}").to_lowercase()
}

/// Traktor's volume, folders and file name for a path.
fn location(path: &Path) -> (String, String, String) {
    let text = path.to_string_lossy().replace('\\', "/");
    let (volume, rest) = if text.as_bytes().get(1) == Some(&b':') {
        (text[..2].to_string(), text[2..].to_string())
    } else if let Some(on) = text.strip_prefix("/Volumes/") {
        let (v, r) = on.split_once('/').unwrap_or((on, ""));
        (v.to_string(), format!("/{r}"))
    } else if cfg!(target_os = "macos") {
        ("Macintosh HD".into(), text.clone())
    } else {
        (String::new(), text.clone())
    };
    let (dir, file) = rest.rsplit_once('/').unwrap_or(("", &rest));
    let dir = dir.split('/').filter(|p| !p.is_empty()).map(|p| format!("/:{p}")).collect::<String>() + "/:";
    (volume, dir, file.to_string())
}

pub fn write(lib: &Library, path: &Path) -> Result<Written, String> {
    let mut collection = Node::new("COLLECTION").with("ENTRIES", lib.tracks.len());
    let mut keys = Vec::new();
    for t in &lib.tracks {
        let (volume, dir, file) = location(&t.path);
        keys.push(format!("{volume}{dir}{file}"));
        let mut e = Node::new("ENTRY").with("TITLE", &t.title).with("ARTIST", &t.artist);
        e.children.push(Node::new("LOCATION").with("DIR", dir).with("FILE", file).with("VOLUME", volume));
        e.children.push(Node::new("ALBUM").with("TITLE", &t.album));
        let mut info = Node::new("INFO")
            .with("GENRE", &t.genre)
            .with("PLAYTIME", t.secs.round() as u64)
            .with("PLAYTIME_FLOAT", num(t.secs))
            .with("RANKING", u32::from(t.rating.min(5)) * 51);
        if let Some(k) = t.key {
            info.set("KEY", k.name());
        }
        if let Some(c) = t.colour {
            info.set("COLOR", crate::nearest(&COLOURS, c) + 1);
        }
        e.children.push(info);
        if t.bpm > 0.0 {
            e.children.push(Node::new("TEMPO").with("BPM", num(t.bpm)).with("BPM_QUALITY", 100));
        }
        if let Some(k) = t.key {
            e.children.push(Node::new("MUSICAL_KEY").with("VALUE", k.tonic + if k.minor { 12 } else { 0 }));
        }
        if let Some(g) = t.grid {
            let mut c = cue("AutoGrid", GRID, g.first * 1000.0, 0.0, -1);
            c.children.push(Node::new("GRID").with("BPM", num(g.bpm)));
            e.children.push(c);
        }
        for m in &t.marks {
            let (kind, len) = m.end.map_or((CUE, 0.0), |end| (LOOP, (end - m.start) * 1000.0));
            let name = if m.name.is_empty() { "n.n." } else { &m.name };
            e.children.push(cue(name, kind, m.start * 1000.0, len, m.pad.map_or(-1, i32::from)));
        }
        collection.children.push(e);
    }
    let mut root = Node::new("NODE").with("TYPE", "FOLDER").with("NAME", "$ROOT");
    for (folders, members) in crate::folder_order(&lib.lists) {
        let mut at = &mut root;
        for f in &folders {
            let subs = at.child_mut("SUBNODES");
            let i = match subs
                .children
                .iter()
                .position(|c| c.attr("TYPE") == Some("FOLDER") && c.attr("NAME") == Some(f))
            {
                Some(i) => i,
                None => {
                    subs.children.push(Node::new("NODE").with("TYPE", "FOLDER").with("NAME", f));
                    subs.children.len() - 1
                }
            };
            at = &mut subs.children[i];
        }
        for l in members.into_iter().map(|i| &lib.lists[i]) {
            let mut list = Node::new("PLAYLIST").with("ENTRIES", l.tracks.len()).with("TYPE", "LIST");
            for &t in &l.tracks {
                let mut e = Node::new("ENTRY");
                e.children.push(Node::new("PRIMARYKEY").with("TYPE", "TRACK").with("KEY", &keys[t]));
                list.children.push(e);
            }
            let mut n = Node::new("NODE").with("TYPE", "PLAYLIST").with("NAME", &l.name);
            n.children.push(list);
            at.child_mut("SUBNODES").children.push(n);
        }
    }
    count(&mut root);
    let mut nml = Node::new("NML").with("VERSION", 19);
    nml.children.push(Node::new("HEAD").with("COMPANY", "www.native-instruments.com").with("PROGRAM", "Traktor"));
    nml.children.push(collection);
    let mut playlists = Node::new("PLAYLISTS");
    playlists.children.push(root);
    nml.children.push(playlists);
    crate::write_whole(path, xml::document(&nml).as_bytes())?;
    Ok(Written { tracks: lib.tracks.len(), lists: lib.lists.len(), ..Written::default() })
}

fn cue(name: &str, kind: &str, start: f64, len: f64, hotcue: i32) -> Node {
    Node::new("CUE_V2")
        .with("NAME", name)
        .with("DISPL_ORDER", 0)
        .with("TYPE", kind)
        .with("START", format!("{start:.6}"))
        .with("LEN", format!("{len:.6}"))
        .with("REPEATS", -1)
        .with("HOTCUE", hotcue)
}

/// Each `SUBNODES` says how many nodes it holds.
fn count(n: &mut Node) {
    for c in &mut n.children {
        count(c);
    }
    if n.name == "SUBNODES" {
        n.set("COUNT", n.children.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let dir = std::env::temp_dir().join("sugar-interop-traktor");
        let lib = crate::tests::sample(Path::new("/m"));
        let file = dir.join("collection.nml");
        write(&lib, &file).unwrap();
        let back = read(&file).unwrap();
        let mut want = lib.clone();
        // Traktor keeps no cue colours.
        want.tracks[0].marks[0].colour = None;
        assert_eq!(back, want);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn places() {
        assert_eq!(location(Path::new("C:\\Music\\a.mp3")), ("C:".into(), "/:Music/:".into(), "a.mp3".into()));
        assert_eq!(location(Path::new("/Volumes/USB/x/b.mp3")), ("USB".into(), "/:x/:".into(), "b.mp3".into()));
        assert_eq!(path_of("C:", "/:Music/:", "a.mp3"), PathBuf::from("C:/Music/a.mp3"));
    }
}
