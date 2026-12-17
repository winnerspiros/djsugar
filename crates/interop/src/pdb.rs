//! rekordbox's device library on a USB stick or SD card: `PIONEER/rekordbox/export.pdb` (pages of little-endian
//! rows, a chain of pages per table), and per track `ANLZ0000.DAT` (and `.EXT`, with names and colours) of big-endian
//! sections: `PQTZ` beats, `PCOB` and `PCO2` cues and loops. Paths in it start from the top of the device.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::{Grid, Key, Library, List, Mark, Track};

const TRACKS: u32 = 0;
const GENRES: u32 = 1;
const ARTISTS: u32 = 2;
const ALBUMS: u32 = 3;
const KEYS: u32 = 5;
const TREE: u32 = 7;
const ENTRIES: u32 = 8;

fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u16be(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The top of the device `path` is on: the folder holding `PIONEER`.
fn device(path: &Path) -> Option<PathBuf> {
    let mut p = path.to_path_buf();
    loop {
        if p.join("PIONEER/rekordbox/export.pdb").is_file() {
            return Some(p);
        }
        if !p.pop() {
            return None;
        }
    }
}

/// Whether `path` is a device library or the device holding one.
pub fn is(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdb")) || path.join("PIONEER").is_dir()
}

/// A string as the rows keep it: a short one in its first byte's length, else a long ASCII or UTF-16 one.
fn string(row: &[u8], at: usize) -> String {
    let Some(&kind) = row.get(at) else { return String::new() };
    if kind & 1 == 1 {
        let n = usize::from(kind >> 1);
        return row.get(at + 1..at + n.max(1)).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    }
    let Some(body) = u16le(row, at + 1).and_then(|n| row.get(at + 4..at + usize::from(n))) else {
        return String::new();
    };
    match kind {
        0x40 => String::from_utf8_lossy(body).into_owned(),
        0x90 => {
            let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            String::from_utf16_lossy(&units).trim_end_matches('\0').to_string()
        }
        _ => String::new(),
    }
}

/// Every row of every table, by the table's kind. A row's index sits at the end of its page, in groups of
/// sixteen kept backwards: their places in the page, then which of them are there.
fn rows(file: &[u8]) -> Result<HashMap<u32, Vec<&[u8]>>, String> {
    let bad = || "not a rekordbox device library".to_string();
    let size = u32le(file, 4).map(|s| s as usize).filter(|s| (512..=65536).contains(s)).ok_or_else(bad)?;
    let tables = u32le(file, 8).ok_or_else(bad)? as usize;
    let mut out: HashMap<u32, Vec<&[u8]>> = HashMap::new();
    for t in 0..tables.min((size - 28) / 16) {
        let at = 28 + t * 16;
        let (Some(kind), Some(first), Some(last)) = (u32le(file, at), u32le(file, at + 8), u32le(file, at + 12)) else {
            return Err(bad());
        };
        let mut page_no = first as usize;
        for _ in 0..file.len() / size {
            let Some(page) = file.get(page_no * size..(page_no + 1) * size) else { break };
            if page[27] & 0x40 == 0 && u32le(page, 8) == Some(kind) {
                let small = usize::from(page[24]);
                let large = usize::from(u16le(page, 34).unwrap_or(0));
                let count = if large > small && large != 0x1fff { large } else { small };
                for g in 0..count.div_ceil(16) {
                    let base = size - g * 0x24;
                    let present = u16le(page, base - 4).unwrap_or(0);
                    for r in 0..(count - g * 16).min(16) {
                        let Some(ofs) = u16le(page, base - 6 - 2 * r) else { continue };
                        if present >> r & 1 == 1
                            && let Some(row) = page.get(0x28 + usize::from(ofs)..)
                        {
                            out.entry(kind).or_default().push(row);
                        }
                    }
                }
            }
            if page_no == last as usize {
                break;
            }
            page_no = u32le(page, 12).unwrap_or(0) as usize;
        }
    }
    Ok(out)
}

pub fn read(path: &Path) -> Result<Library, String> {
    let top = device(path).ok_or("no PIONEER/rekordbox/export.pdb here")?;
    let file = std::fs::read(top.join("PIONEER/rekordbox/export.pdb")).map_err(|e| e.to_string())?;
    let rows = rows(&file)?;
    let table = |k: u32| rows.get(&k).map(Vec::as_slice).unwrap_or_default();
    let names = |k: u32, id_at: usize, name: &dyn Fn(&[u8]) -> usize| -> HashMap<u32, String> {
        table(k).iter().filter_map(|r| Some((u32le(r, id_at)?, string(r, name(r))))).collect()
    };
    // An artist's or album's name is near (one byte) or, when the row says so, far (two).
    let far = |r: &[u8], near: usize| {
        if u16le(r, 0).unwrap_or(0) & 4 != 0 {
            usize::from(u16le(r, near + 1).unwrap_or(0))
        } else {
            usize::from(r.get(near).copied().unwrap_or(0))
        }
    };
    let genres = names(GENRES, 0, &|_| 4);
    let keys = names(KEYS, 0, &|_| 8);
    let artists = names(ARTISTS, 4, &|r| far(r, 9));
    let albums = names(ALBUMS, 12, &|r| far(r, 21));
    let mut lib = Library::default();
    let mut by_id = HashMap::new();
    for r in table(TRACKS) {
        let s = |n: usize| string(r, usize::from(u16le(r, 94 + 2 * n).unwrap_or(0)));
        let named = |m: &HashMap<u32, String>, at: usize| u32le(r, at).and_then(|id| m.get(&id)).cloned();
        let i = lib.track(top.join(s(20).trim_start_matches('/')));
        let t = &mut lib.tracks[i];
        t.title = s(17);
        t.artist = named(&artists, 68).unwrap_or_default();
        t.album = named(&albums, 64).unwrap_or_default();
        t.genre = named(&genres, 60).unwrap_or_default();
        t.key = named(&keys, 32).and_then(|k| Key::parse(&k));
        t.bpm = f64::from(u32le(r, 56).unwrap_or(0)) / 100.0;
        t.secs = f64::from(u16le(r, 84).unwrap_or(0));
        t.colour = r.get(88).and_then(|&c| crate::rekordbox::COLOURS.get(usize::from(c).checked_sub(1)?)).copied();
        t.rating = r.get(89).copied().unwrap_or(0).min(5);
        analysis(t, &top.join(s(14).trim_start_matches('/')));
        by_id.insert(u32le(r, 72).unwrap_or(0), i);
    }
    // The playlist tree: each folder or list under its parent, in its order.
    let mut tree: Vec<(u32, u32, u32, bool, String)> = table(TREE)
        .iter()
        .filter_map(|r| Some((u32le(r, 0)?, u32le(r, 8)?, u32le(r, 12)?, u32le(r, 16)? != 0, string(r, 20))))
        .collect();
    tree.sort_by_key(|n| (n.0, n.1));
    let mut entries: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
    for r in table(ENTRIES) {
        if let (Some(n), Some(track), Some(list)) = (u32le(r, 0), u32le(r, 4), u32le(r, 8)) {
            entries.entry(list).or_default().push((n, track));
        }
    }
    let mut walk = vec![(0u32, Vec::new())];
    while let Some((parent, folders)) = walk.pop() {
        let mut deeper = Vec::new();
        for (_, _, id, folder, name) in tree.iter().filter(|n| n.0 == parent) {
            if *folder {
                let mut inside = folders.clone();
                inside.push(name.clone());
                deeper.push((*id, inside));
                continue;
            }
            let mut held = entries.remove(id).unwrap_or_default();
            held.sort_unstable();
            let tracks = held.iter().filter_map(|(_, t)| by_id.get(t).copied()).collect();
            lib.lists.push(List { folders: folders.clone(), name: name.clone(), tracks });
        }
        walk.extend(deeper.into_iter().rev());
    }
    Ok(lib)
}

/// The beat grid, cues and loops rekordbox measured, from the analysis files; the `.EXT`'s list wins.
fn analysis(t: &mut Track, dat: &Path) {
    let mut marks = Vec::new();
    let mut named = false;
    for file in [dat.with_extension("EXT"), dat.to_path_buf()] {
        let Ok(data) = std::fs::read(&file) else { continue };
        for (tag, s) in sections(&data) {
            match tag {
                b"PQTZ" if t.grid.is_none() => t.grid = beats(s),
                b"PCO2" if !named => {
                    marks.extend(cues(s, 20, 16, b"PCP2"));
                    named = true;
                }
                b"PCOB" if !named => marks.extend(cues(s, 24, 18, b"PCPT")),
                _ => {}
            }
        }
    }
    if !marks.is_empty() {
        t.marks = marks;
    }
}

fn sections(data: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    if !data.starts_with(b"PMAI") {
        return out;
    }
    let mut at = u32be(data, 4).unwrap_or(0) as usize;
    while let Some(len) = u32be(data, at + 8).map(|n| n as usize).filter(|&n| n >= 12) {
        let Some(s) = data.get(at..at + len) else { break };
        out.push((&s[..4], s));
        at += len;
    }
    out
}

/// The first beat and the tempo of a `PQTZ`: from the first beat to the last, so a steady grid comes back whole.
fn beats(s: &[u8]) -> Option<Grid> {
    let n = u32be(s, 20)? as usize;
    let beat = |i: usize| -> Option<(f64, f64)> {
        Some((f64::from(u16be(s, 24 + 8 * i + 2)?) / 100.0, f64::from(u32be(s, 24 + 8 * i + 4)?) / 1000.0))
    };
    let (bpm, first) = beat(0)?;
    let bpm = match n {
        2.. => beat(n - 1).map(|(_, last)| (n - 1) as f64 * 60.0 / (last - first)).unwrap_or(bpm),
        _ => bpm,
    };
    let round = |v: f64, places: f64| (v * places).round() / places;
    (bpm.is_finite() && bpm > 0.0).then(|| Grid { bpm: round(bpm, 100.0), first })
}

/// A list of cues: `PCOB` (`PCPT` entries) or `PCO2` (`PCP2`, with a name and a colour).
fn cues(s: &[u8], head: usize, count_at: usize, entry: &[u8; 4]) -> Vec<Mark> {
    let mut out = Vec::new();
    let mut at = head;
    for _ in 0..u16be(s, count_at).unwrap_or(0) {
        let Some(p) = u32be(s, at + 8).and_then(|n| s.get(at..at + n as usize)) else { break };
        at += p.len().max(12);
        if &p[..4] != entry {
            continue;
        }
        let pad = u32be(p, 12).and_then(|h| h.checked_sub(1)).map(|h| h as u8);
        let ext = entry == b"PCP2";
        let (kind, time) = if ext { (16, 20) } else { (28, 32) };
        let ms = |at: usize| u32be(p, at).map_or(0.0, |v| f64::from(v) / 1000.0);
        let mut m = Mark { pad, start: ms(time), ..Mark::default() };
        if p.get(kind) == Some(&2) {
            m.end = Some(ms(time + 4));
        }
        if ext && let Some(len) = u32be(p, 40).map(|n| n as usize) {
            let units: Vec<u16> = p
                .get(44..44 + len)
                .unwrap_or_default()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            m.name = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
            if let Some(c) = p.get(44 + len + 1..44 + len + 4).filter(|c| c.iter().any(|&b| b != 0)) {
                m.colour = Some(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]));
            }
        }
        out.push(m);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: usize = 4096;

    fn short(s: &str) -> Vec<u8> {
        let mut out = vec![((s.len() + 1) << 1 | 1) as u8];
        out.extend(s.as_bytes());
        out
    }

    /// A page of `kind` holding `rows`, with its index at the end.
    fn page(no: u32, kind: u32, rows: &[Vec<u8>]) -> Vec<u8> {
        let mut p = vec![0u8; PAGE];
        p[4..8].copy_from_slice(&no.to_le_bytes());
        p[8..12].copy_from_slice(&kind.to_le_bytes());
        p[24] = rows.len() as u8;
        let mut heap = 0x28;
        for (r, row) in rows.iter().enumerate() {
            p[heap..heap + row.len()].copy_from_slice(row);
            let at = PAGE - 6 - 2 * r;
            p[at..at + 2].copy_from_slice(&((heap - 0x28) as u16).to_le_bytes());
            heap += row.len();
        }
        let present = ((1u32 << rows.len()) - 1) as u16;
        p[PAGE - 4..PAGE - 2].copy_from_slice(&present.to_le_bytes());
        p
    }

    fn track(id: u32, artist: u32, key: u32, path: &str, anlz: &str, title: &str) -> Vec<u8> {
        let mut r = vec![0u8; 136];
        r[0] = 0x24;
        r[32..36].copy_from_slice(&key.to_le_bytes());
        r[56..60].copy_from_slice(&12800u32.to_le_bytes());
        r[68..72].copy_from_slice(&artist.to_le_bytes());
        r[72..76].copy_from_slice(&id.to_le_bytes());
        r[84..86].copy_from_slice(&200u16.to_le_bytes());
        r[88] = 2;
        r[89] = 3;
        let empty = r.len();
        r.push(3);
        for n in 0..21 {
            let at = match n {
                14 | 17 | 20 => {
                    let at = r.len();
                    r.extend(short([anlz, title, path][[14, 17, 20].iter().position(|&x| x == n).unwrap()]));
                    at
                }
                _ => empty,
            };
            r[94 + 2 * n..96 + 2 * n].copy_from_slice(&(at as u16).to_le_bytes());
        }
        r
    }

    fn section(tag: &[u8; 4], head: &[u8], body: &[u8]) -> Vec<u8> {
        let mut s = tag.to_vec();
        s.extend(((12 + head.len()) as u32).to_be_bytes());
        s.extend(((12 + head.len() + body.len()) as u32).to_be_bytes());
        s.extend(head);
        s.extend(body);
        s
    }

    #[test]
    fn reads_a_device_library() {
        let dir = std::env::temp_dir().join("sugar-interop-pdb");
        let _ = std::fs::remove_dir_all(&dir);
        let rb = dir.join("PIONEER/rekordbox");
        let anlz = dir.join("PIONEER/USBANLZ/P001/0001");
        std::fs::create_dir_all(&rb).unwrap();
        std::fs::create_dir_all(&anlz).unwrap();
        let mut file = vec![0u8; PAGE];
        file[4..8].copy_from_slice(&(PAGE as u32).to_le_bytes());
        let tables: [(u32, Vec<Vec<u8>>); 5] = [
            (
                TRACKS,
                vec![
                    track(7, 1, 1, "/Contents/a.mp3", "/PIONEER/USBANLZ/P001/0001/ANLZ0000.DAT", "Alpha"),
                    track(8, 0, 0, "/Contents/b.mp3", "", "Beta"),
                ],
            ),
            (ARTISTS, vec![[&[0x60, 0, 0, 0][..], &1u32.to_le_bytes(), &[3, 10], &short("Ann")].concat()]),
            (KEYS, vec![[&1u32.to_le_bytes()[..], &1u32.to_le_bytes(), &short("Am")].concat()]),
            (
                TREE,
                vec![
                    [
                        &0u32.to_le_bytes()[..],
                        &[0; 4],
                        &0u32.to_le_bytes(),
                        &5u32.to_le_bytes(),
                        &1u32.to_le_bytes(),
                        &short("Gigs"),
                    ]
                    .concat(),
                    [
                        &5u32.to_le_bytes()[..],
                        &[0; 4],
                        &0u32.to_le_bytes(),
                        &6u32.to_le_bytes(),
                        &0u32.to_le_bytes(),
                        &short("Fri"),
                    ]
                    .concat(),
                ],
            ),
            (
                ENTRIES,
                vec![
                    [2u32.to_le_bytes(), 7u32.to_le_bytes(), 6u32.to_le_bytes()].concat(),
                    [1u32.to_le_bytes(), 8u32.to_le_bytes(), 6u32.to_le_bytes()].concat(),
                ],
            ),
        ];
        file[8..12].copy_from_slice(&(tables.len() as u32).to_le_bytes());
        for (n, (kind, rows)) in tables.iter().enumerate() {
            let no = n as u32 + 1;
            let at = 28 + n * 16;
            file[at..at + 4].copy_from_slice(&kind.to_le_bytes());
            file[at + 8..at + 12].copy_from_slice(&no.to_le_bytes());
            file[at + 12..at + 16].copy_from_slice(&no.to_le_bytes());
            file.extend(page(no, *kind, rows));
        }
        std::fs::write(rb.join("export.pdb"), file).unwrap();
        // A grid of 128 BPM from 0.5 s, a hot cue on B and a memory loop.
        let mut grid = Vec::new();
        for i in 0..9u32 {
            grid.extend([(i % 4 + 1) as u16, 12800].iter().flat_map(|v| v.to_be_bytes()));
            grid.extend((500 + i * 60000 / 128).to_be_bytes());
        }
        let cue = |hot: u32, kind: u8, ms: u32, end: u32| {
            let mut p = b"PCPT".to_vec();
            p.extend(28u32.to_be_bytes());
            p.extend(56u32.to_be_bytes());
            p.extend(hot.to_be_bytes());
            p.extend([0; 12]);
            p.push(kind);
            p.extend([0; 3]);
            p.extend(ms.to_be_bytes());
            p.extend(end.to_be_bytes());
            p.resize(56, 0);
            p
        };
        let mut head = vec![0u8; 12];
        head[3] = 1;
        head[6..8].copy_from_slice(&2u16.to_be_bytes());
        let mut dat = b"PMAI".to_vec();
        dat.extend(28u32.to_be_bytes());
        dat.extend([0; 20]);
        dat.extend(section(b"PQTZ", &[&[0; 8][..], &9u32.to_be_bytes()].concat(), &grid));
        dat.extend(section(b"PCOB", &head, &[cue(2, 1, 1500, u32::MAX), cue(0, 2, 30000, 34000)].concat()));
        std::fs::write(anlz.join("ANLZ0000.DAT"), dat).unwrap();
        let lib = read(&dir).unwrap();
        let a = &lib.tracks[0];
        assert_eq!((a.title.as_str(), a.artist.as_str(), a.key, a.bpm), ("Alpha", "Ann", Key::parse("Am"), 128.0));
        assert_eq!((a.rating, a.colour, a.secs), (3, Some(0xff0000), 200.0));
        assert_eq!(a.path, dir.join("Contents/a.mp3"));
        assert_eq!(a.grid, Some(Grid { bpm: 128.0, first: 0.5 }));
        assert_eq!(
            a.marks,
            vec![
                Mark { pad: Some(1), start: 1.5, ..Mark::default() },
                Mark { pad: None, start: 30.0, end: Some(34.0), ..Mark::default() },
            ]
        );
        assert_eq!(lib.lists, vec![List { folders: vec!["Gigs".into()], name: "Fri".into(), tracks: vec![1, 0] }]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
