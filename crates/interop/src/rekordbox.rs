//! rekordbox's XML library (File › Export Collection in xml format; read under Preferences › Advanced › rekordbox
//! xml): `COLLECTION` holds each `TRACK` with its `TEMPO` grid and `POSITION_MARK` cues and loops, `PLAYLISTS` a
//! tree of `NODE`s, folders (Type 0) holding playlists (Type 1) whose `TRACK`s name collection tracks by `Key`.

use std::collections::HashMap;
use std::path::Path;

use crate::xml::{self, Node};
use crate::{Grid, Key, Library, List, Mark, Written};

/// rekordbox's track colours, in its order.
pub(crate) const COLOURS: [u32; 8] = [0xff007f, 0xff0000, 0xffa500, 0xffff00, 0x00ff00, 0x25fde9, 0x0000ff, 0x660099];

pub fn read(path: &Path) -> Result<Library, String> {
    let root = xml::parse(&xml::read_text(path)?)?;
    if root.name != "DJ_PLAYLISTS" {
        return Err("not a rekordbox library".into());
    }
    let mut lib = Library::default();
    let mut ids = HashMap::new();
    for t in root.child("COLLECTION").into_iter().flat_map(|c| c.all("TRACK")) {
        let Some(location) = t.attr("Location") else { continue };
        let i = lib.track(crate::from_url(location));
        if let Some(id) = t.attr("TrackID") {
            ids.insert(id.to_string(), i);
        }
        let track = &mut lib.tracks[i];
        track.title = t.text_of("Name");
        track.artist = t.text_of("Artist");
        track.album = t.text_of("Album");
        track.genre = t.text_of("Genre");
        track.secs = t.num("TotalTime").unwrap_or(0.0);
        track.bpm = t.num("AverageBpm").unwrap_or(0.0);
        track.key = t.attr("Tonality").and_then(Key::parse);
        track.rating = (t.num("Rating").unwrap_or(0.0) / 51.0).round().clamp(0.0, 5.0) as u8;
        track.colour = t.attr("Colour").and_then(hex);
        // A grid of several tempos becomes the first one's: DJ Sugar's grids are steady.
        track.grid = t.child("TEMPO").and_then(|g| {
            Some(Grid { bpm: g.num("Bpm").filter(|b| *b > 0.0)?, first: g.num("Inizio").unwrap_or(0.0) })
        });
        track.marks = t
            .all("POSITION_MARK")
            .filter_map(|m| {
                let start = m.num("Start")?;
                let pad = m.num("Num").filter(|n| *n >= 0.0).map(|n| n as u8);
                let end = m.num("End").filter(|e| m.attr("Type") == Some("4") && *e > start);
                let colour = match (m.num("Red"), m.num("Green"), m.num("Blue")) {
                    (Some(r), Some(g), Some(b)) => Some((r as u32) << 16 | (g as u32) << 8 | b as u32),
                    _ => None,
                };
                Some(Mark { pad, start, end, name: m.text_of("Name"), colour })
            })
            .collect();
    }
    if let Some(top) = root.child("PLAYLISTS").and_then(|p| p.child("NODE")) {
        let places = lib.by_path();
        lists(top, &mut Vec::new(), &Ids { ids: &ids, places: &places }, &mut lib.lists);
    }
    Ok(lib)
}

/// Collection tracks by their `TrackID`, and by their place for lists that name tracks so (`KeyType` 1).
struct Ids<'a> {
    ids: &'a HashMap<String, usize>,
    places: &'a HashMap<String, usize>,
}

fn lists(node: &Node, folders: &mut Vec<String>, ids: &Ids, out: &mut Vec<List>) {
    for n in node.all("NODE") {
        let name = n.text_of("Name");
        if n.attr("Type") == Some("0") {
            folders.push(name);
            lists(n, folders, ids, out);
            folders.pop();
        } else {
            let by_place = n.attr("KeyType") == Some("1");
            let find = |key: &str| match by_place {
                true => ids.places.get(&crate::path_key(&crate::from_url(key))),
                false => ids.ids.get(key),
            };
            let tracks = n.all("TRACK").filter_map(|t| find(t.attr("Key")?).copied()).collect();
            out.push(List { folders: folders.clone(), name, tracks });
        }
    }
}

fn hex(text: &str) -> Option<u32> {
    u32::from_str_radix(text.trim_start_matches("0x").trim_start_matches('#'), 16).ok()
}

pub fn write(lib: &Library, path: &Path) -> Result<Written, String> {
    let mut collection = Node::new("COLLECTION").with("Entries", lib.tracks.len());
    for (i, t) in lib.tracks.iter().enumerate() {
        let mut n = Node::new("TRACK")
            .with("TrackID", i + 1)
            .with("Name", &t.title)
            .with("Artist", &t.artist)
            .with("Album", &t.album)
            .with("Genre", &t.genre)
            .with("Kind", kind(&t.path))
            .with("TotalTime", t.secs.round() as u64)
            .with("AverageBpm", format!("{:.2}", t.bpm))
            .with("Tonality", t.key.map(Key::name).unwrap_or_default())
            .with("Rating", u32::from(t.rating.min(5)) * 51)
            .with("Location", crate::to_url(&t.path));
        if let Some(c) = t.colour {
            n.set("Colour", format!("0x{:06X}", COLOURS[crate::nearest(&COLOURS, c)]));
        }
        if let Some(g) = t.grid {
            n.children.push(
                Node::new("TEMPO")
                    .with("Inizio", format!("{:.3}", g.first))
                    .with("Bpm", format!("{:.2}", g.bpm))
                    .with("Metro", "4/4")
                    .with("Battito", 1),
            );
        }
        for m in &t.marks {
            let mut p = Node::new("POSITION_MARK")
                .with("Name", &m.name)
                .with("Type", if m.end.is_some() { 4 } else { 0 })
                .with("Start", format!("{:.3}", m.start));
            if let Some(e) = m.end {
                p.set("End", format!("{e:.3}"));
            }
            p.set("Num", m.pad.map_or(-1, i32::from));
            // Memory cues are rekordbox's own red; hot cues keep their colour.
            if let (Some(_), Some(c)) = (m.pad, m.colour) {
                p.set("Red", c >> 16 & 0xff);
                p.set("Green", c >> 8 & 0xff);
                p.set("Blue", c & 0xff);
            }
            n.children.push(p);
        }
        collection.children.push(n);
    }
    let mut root_node = Node::new("NODE").with("Type", 0).with("Name", "ROOT");
    for (folders, members) in crate::folder_order(&lib.lists) {
        let mut at = &mut root_node;
        for f in &folders {
            let i = match at.children.iter().position(|c| c.attr("Type") == Some("0") && c.attr("Name") == Some(f)) {
                Some(i) => i,
                None => {
                    at.children.push(Node::new("NODE").with("Type", 0).with("Name", f));
                    at.children.len() - 1
                }
            };
            at = &mut at.children[i];
        }
        for l in members.into_iter().map(|i| &lib.lists[i]) {
            let mut n = Node::new("NODE")
                .with("Name", &l.name)
                .with("Type", 1)
                .with("KeyType", 0)
                .with("Entries", l.tracks.len());
            n.children.extend(l.tracks.iter().map(|t| Node::new("TRACK").with("Key", t + 1)));
            at.children.push(n);
        }
    }
    count(&mut root_node);
    let mut root = Node::new("DJ_PLAYLISTS").with("Version", "1.0.0");
    root.children.push(Node::new("PRODUCT").with("Name", "DJ Sugar").with("Version", "1").with("Company", "DJ Sugar"));
    root.children.push(collection);
    let mut playlists = Node::new("PLAYLISTS");
    playlists.children.push(root_node);
    root.children.push(playlists);
    crate::write_whole(path, xml::document(&root).as_bytes())?;
    Ok(Written { tracks: lib.tracks.len(), lists: lib.lists.len(), ..Written::default() })
}

/// Folders say how many nodes they hold.
fn count(n: &mut Node) {
    if n.attr("Type") == Some("0") {
        n.set("Count", n.children.len());
        n.children.iter_mut().for_each(count);
    }
}

fn kind(path: &Path) -> String {
    let ext = path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
    match ext.as_str() {
        "M4A" | "AAC" | "MP4" => "M4A File".into(),
        "AIF" => "AIFF File".into(),
        e => format!("{e} File"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let dir = std::env::temp_dir().join("sugar-interop-rekordbox");
        let lib = crate::tests::sample(Path::new("/m"));
        let file = dir.join("rekordbox.xml");
        write(&lib, &file).unwrap();
        let back = read(&file).unwrap();
        let mut want = lib.clone();
        // Memory cues lose their colour and the track colour snaps to rekordbox's palette, which red is in.
        want.tracks[0].marks[2].colour = None;
        assert_eq!(back, want);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_rekordbox_own_file() {
        let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0"><PRODUCT Name="rekordbox" Version="6.8.5" Company="AlphaTheta"/>
<COLLECTION Entries="1">
<TRACK TrackID="77" Name="Tune" Artist="X" Kind="MP3 File" TotalTime="300" AverageBpm="128.00" Tonality="8A"
 Rating="153" Colour="0x25FDE9" Location="file://localhost/C:/Music/t%20u.mp3">
<TEMPO Inizio="0.112" Bpm="128.00" Metro="4/4" Battito="1"/><TEMPO Inizio="60.112" Bpm="127.00" Metro="4/4" Battito="1"/>
<POSITION_MARK Name="" Type="0" Start="0.112" Num="-1"/>
<POSITION_MARK Name="Hi" Type="0" Start="8.112" Num="1" Red="40" Green="226" Blue="20"/>
</TRACK></COLLECTION>
<PLAYLISTS><NODE Type="0" Name="ROOT" Count="1"><NODE Name="Set" Type="1" KeyType="0" Entries="1"><TRACK Key="77"/></NODE></NODE></PLAYLISTS>
</DJ_PLAYLISTS>"#;
        let dir = std::env::temp_dir().join("sugar-interop-rekordbox-own");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("r.xml");
        std::fs::write(&file, text).unwrap();
        let lib = read(&file).unwrap();
        let t = &lib.tracks[0];
        assert_eq!(t.path, Path::new("C:/Music/t u.mp3"));
        assert_eq!((t.rating, t.colour, t.key), (3, Some(0x25fde9), Some(Key::new(9, true))));
        assert_eq!(t.grid, Some(Grid { bpm: 128.0, first: 0.112 }));
        assert_eq!(
            t.marks[1],
            Mark { pad: Some(1), start: 8.112, name: "Hi".into(), colour: Some(0x28e214), end: None }
        );
        assert_eq!(lib.lists, vec![List { folders: vec![], name: "Set".into(), tracks: vec![0] }]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
