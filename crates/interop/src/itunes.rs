//! iTunes' library as XML (`iTunes Music Library.xml`; Music on a Mac writes it with File › Library › Export
//! Library): a property list whose `Tracks` are keyed by id, and whose `Playlists` name tracks by id, folders by
//! their persistent ids. It keeps tags, tempo and ratings; no cues or grids.

use std::collections::HashMap;
use std::path::Path;

use crate::xml::{self, Node};
use crate::{Library, List, Written};

/// A `<dict>`'s keys and values.
fn dict(n: &Node) -> Vec<(&str, &Node)> {
    let mut out = Vec::new();
    let mut key = None;
    for c in &n.children {
        if c.name == "key" {
            key = Some(c.text.as_str());
        } else if let Some(k) = key.take() {
            out.push((k, c));
        }
    }
    out
}

fn get<'a>(d: &[(&str, &'a Node)], key: &str) -> Option<&'a Node> {
    d.iter().find(|e| e.0 == key).map(|e| e.1)
}

fn text(d: &[(&str, &Node)], key: &str) -> String {
    get(d, key).map(|n| n.text.clone()).unwrap_or_default()
}

fn int(d: &[(&str, &Node)], key: &str) -> f64 {
    get(d, key).and_then(|n| n.text.trim().parse().ok()).unwrap_or(0.0)
}

fn yes(d: &[(&str, &Node)], key: &str) -> bool {
    get(d, key).is_some_and(|n| n.name == "true")
}

pub fn read(path: &Path) -> Result<Library, String> {
    let root = xml::parse(&xml::read_text(path)?)?;
    let top = root.child("dict").ok_or("not an iTunes library")?;
    let top = dict(top);
    let tracks = get(&top, "Tracks").ok_or("not an iTunes library")?;
    let mut lib = Library::default();
    let mut ids = HashMap::new();
    for (id, t) in dict(tracks) {
        let t = dict(t);
        let location = text(&t, "Location");
        // Streamed and cloud tracks have no file here.
        if !location.starts_with("file:") {
            continue;
        }
        let i = lib.track(crate::from_url(&location));
        ids.insert(id.to_string(), i);
        let track = &mut lib.tracks[i];
        track.title = text(&t, "Name");
        track.artist = text(&t, "Artist");
        track.album = text(&t, "Album");
        track.genre = text(&t, "Genre");
        track.secs = int(&t, "Total Time") / 1000.0;
        track.bpm = int(&t, "BPM");
        // A rating iTunes worked out from the album's is not the DJ's.
        if !yes(&t, "Rating Computed") {
            track.rating = (int(&t, "Rating") / 20.0).round().clamp(0.0, 5.0) as u8;
        }
    }
    let playlists: Vec<_> = get(&top, "Playlists").map(|p| p.all("dict").map(dict).collect()).unwrap_or_default();
    let names: HashMap<String, (String, String)> = playlists
        .iter()
        .map(|p| (text(p, "Playlist Persistent ID"), (text(p, "Name"), text(p, "Parent Persistent ID"))))
        .collect();
    for p in &playlists {
        // The whole library, and iTunes' own lists (Music, Movies, Podcasts...), are not the DJ's.
        if yes(p, "Master") || get(p, "Distinguished Kind").is_some() || yes(p, "Folder") || yes(p, "Smart Info") {
            continue;
        }
        let mut folders = Vec::new();
        let mut parent = text(p, "Parent Persistent ID");
        while let Some((name, up)) = names.get(&parent).filter(|_| folders.len() < 32) {
            folders.insert(0, name.clone());
            parent.clone_from(up);
        }
        let items = get(p, "Playlist Items").map(|a| a.all("dict").collect::<Vec<_>>()).unwrap_or_default();
        let tracks = items.into_iter().filter_map(|i| ids.get(&text(&dict(i), "Track ID")).copied()).collect();
        lib.lists.push(List { folders, name: text(p, "Name"), tracks });
    }
    Ok(lib)
}

fn key(d: &mut Node, k: &str, value: Node) {
    d.children.push(Node { text: k.into(), ..Node::new("key") });
    d.children.push(value);
}

fn string(v: &str) -> Node {
    Node { text: v.into(), ..Node::new("string") }
}

fn integer(v: impl ToString) -> Node {
    Node { text: v.to_string(), ..Node::new("integer") }
}

pub fn write(lib: &Library, path: &Path) -> Result<Written, String> {
    let mut tracks = Node::new("dict");
    for (i, t) in lib.tracks.iter().enumerate() {
        let mut d = Node::new("dict");
        key(&mut d, "Track ID", integer(i + 1));
        key(&mut d, "Name", string(&t.title));
        key(&mut d, "Artist", string(&t.artist));
        key(&mut d, "Album", string(&t.album));
        key(&mut d, "Genre", string(&t.genre));
        key(&mut d, "Total Time", integer((t.secs * 1000.0).round() as u64));
        if t.bpm > 0.0 {
            key(&mut d, "BPM", integer(t.bpm.round() as u32));
        }
        if t.rating > 0 {
            key(&mut d, "Rating", integer(u32::from(t.rating.min(5)) * 20));
        }
        key(&mut d, "Location", string(&crate::to_url(&t.path)));
        key(&mut tracks, &(i + 1).to_string(), d);
    }
    let mut playlists = Node::new("array");
    let id = |n: usize| format!("D15A5E0000{n:06X}");
    let folders = crate::folder_order(&lib.lists);
    for (n, (path, _)) in folders.iter().enumerate().skip(1) {
        let mut d = Node::new("dict");
        key(&mut d, "Name", string(path.last().map_or("", String::as_str)));
        key(&mut d, "Playlist Persistent ID", string(&id(n)));
        if let Some(up) = folders.iter().position(|f| f.0 == path[..path.len() - 1]).filter(|&u| u > 0) {
            key(&mut d, "Parent Persistent ID", string(&id(up)));
        }
        key(&mut d, "Folder", Node::new("true"));
        playlists.children.push(d);
    }
    for (n, l) in lib.lists.iter().enumerate() {
        let mut d = Node::new("dict");
        key(&mut d, "Name", string(&l.name));
        key(&mut d, "Playlist Persistent ID", string(&id(folders.len() + n)));
        if let Some(up) = folders.iter().position(|f| f.0 == l.folders).filter(|&u| u > 0) {
            key(&mut d, "Parent Persistent ID", string(&id(up)));
        }
        let mut items = Node::new("array");
        for &t in &l.tracks {
            let mut item = Node::new("dict");
            key(&mut item, "Track ID", integer(t + 1));
            items.children.push(item);
        }
        key(&mut d, "Playlist Items", items);
        playlists.children.push(d);
    }
    let mut top = Node::new("dict");
    key(&mut top, "Major Version", integer(1));
    key(&mut top, "Minor Version", integer(1));
    key(&mut top, "Application Version", string("DJ Sugar"));
    key(&mut top, "Tracks", tracks);
    key(&mut top, "Playlists", playlists);
    let mut plist = Node::new("plist").with("version", "1.0");
    plist.children.push(top);
    let doctype = "<!DOCTYPE plist PUBLIC \"-//Apple Computer//DTD PLIST 1.0//EN\" \
                   \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n";
    let text = xml::document(&plist).replacen('\n', &format!("\n{doctype}"), 1);
    crate::write_whole(path, text.as_bytes())?;
    Ok(Written { tracks: lib.tracks.len(), lists: lib.lists.len(), ..Written::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let dir = std::env::temp_dir().join("sugar-interop-itunes");
        let lib = crate::tests::sample(Path::new("/m"));
        let file = dir.join("iTunes Library.xml");
        write(&lib, &file).unwrap();
        let back = read(&file).unwrap();
        // iTunes keeps whole tempos, and no keys, colours, grids or cues.
        let mut want = lib.clone();
        let a = &mut want.tracks[0];
        (a.bpm, a.key, a.colour, a.grid, a.marks) = (122.0, None, None, None, Vec::new());
        assert_eq!(back, want);
        let _ = std::fs::remove_dir_all(dir);
    }
}
