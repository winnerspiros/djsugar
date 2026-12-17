//! Serato DJ's library: the `_Serato_` folder (in Music, or at the top of another disk) holds `database V2`, the
//! tracks, and `Subcrates/*.crate`, the crates; a crate in another is named `Parent%%Child.crate`. Both are runs of
//! fields: a four-letter name, a big-endian length, then the value: `o` fields hold more fields (`otrk` a track),
//! `t` and `p` ones UTF-16 text (`pfil`/`ptrk` its path from the top of the disk), `u` ones numbers.
//!
//! Cues, loops and the grid are kept in the audio files: in ID3 `GEOB` frames (MP3, AIFF, WAV) or FLAC comments,
//! as `Serato Markers2` (`01 01` and base64 of `01 01` then entries: a name, a length, and `CUE`, `LOOP`, `COLOR`
//! or `BPMLOCK`) and `Serato BeatGrid` (`01 00`, a count of markers, the last one's start and tempo).
//!
//! Writing makes crates (replacing ones of the same name) and puts cues, loops and grids into MP3 files' tags,
//! leaving their other tags as they were. Other files' tags are not written.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};

use crate::{Grid, Key, Library, List, Mark, Track, Written};

const MARKERS: &str = "Serato Markers2";
const GRID: &str = "Serato BeatGrid";
const SLOTS: u8 = 8;

/// The `_Serato_` folder `path` names: itself, or the one holding `database V2` or a crate.
fn folder(path: &Path) -> PathBuf {
    let mut p = path.to_path_buf();
    while p.file_name().is_some_and(|n| n != "_Serato_") && p.pop() {}
    if p.as_os_str().is_empty() { path.to_path_buf() } else { p }
}

/// The top of the disk the `_Serato_` folder is on, which its paths start from: the system disk's root when it
/// is in a Music folder, else the folder it is in.
fn disk(serato: &Path) -> PathBuf {
    let top = serato.parent().unwrap_or(Path::new(""));
    if top.file_name().is_some_and(|n| n == "Music") {
        serato.components().take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir)).collect()
    } else {
        top.to_path_buf()
    }
}

fn fields(data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let head = data.get(at..at + 8)?;
        let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let value = data.get(at + 8..(at + 8).checked_add(len)?)?;
        at += 8 + len;
        Some((&head[..4], value))
    })
}

fn text(v: &[u8]) -> String {
    let units: Vec<u16> = v.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
    String::from_utf16_lossy(&units).trim_end_matches('\0').trim().to_string()
}

fn field(name: &[u8; 4], value: &[u8]) -> Vec<u8> {
    let mut out = name.to_vec();
    out.extend((value.len() as u32).to_be_bytes());
    out.extend(value);
    out
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn file(rel: &str, disk: &Path) -> PathBuf {
    disk.join(rel.trim_start_matches(['/', '\\']).replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR))
}

/// `file` from the top of `disk`, with `/`s; none on another disk.
fn relative(file: &Path, disk: &Path) -> Option<String> {
    let rest = file.strip_prefix(disk).ok()?;
    Some(rest.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
}

/// "4:23.12" or "263.12" as seconds.
fn length(text: &str) -> f64 {
    text.split(':').fold(0.0, |s, part| s * 60.0 + part.trim().parse::<f64>().unwrap_or(0.0))
}

pub fn read(path: &Path, tags: bool) -> Result<Library, String> {
    let serato = folder(path);
    let disk = disk(&serato);
    let data = std::fs::read(serato.join("database V2")).map_err(|e| e.to_string())?;
    if fields(&data).next().is_none_or(|(n, _)| n != b"vrsn") {
        return Err("not a Serato library".into());
    }
    let mut lib = Library::default();
    for (_, rec) in fields(&data).filter(|(n, _)| *n == b"otrk") {
        let Some((_, p)) = fields(rec).find(|(n, _)| *n == b"pfil") else { continue };
        let i = lib.track(file(&text(p), &disk));
        let t = &mut lib.tracks[i];
        for (name, v) in fields(rec) {
            match name {
                b"tsng" => t.title = text(v),
                b"tart" => t.artist = text(v),
                b"talb" => t.album = text(v),
                b"tgen" => t.genre = text(v),
                b"tbpm" => t.bpm = text(v).parse().unwrap_or(0.0),
                b"tkey" => t.key = Key::parse(&text(v)),
                b"tlen" => t.secs = length(&text(v)),
                // White is Serato's no colour.
                b"ulbl" => {
                    t.colour = v.try_into().ok().map(|b| u32::from_be_bytes(b) & 0xff_ffff).filter(|&c| c != 0xff_ffff);
                }
                _ => {}
            }
        }
    }
    let mut crates: Vec<PathBuf> = std::fs::read_dir(serato.join("Subcrates"))
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "crate")).collect())
        .unwrap_or_default();
    crates.sort();
    for c in crates {
        let Ok(data) = std::fs::read(&c) else { continue };
        let stem = c.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let mut folders: Vec<String> = stem.split("%%").map(str::to_string).collect();
        let name = folders.pop().unwrap_or_default();
        let tracks = fields(&data)
            .filter(|(n, _)| *n == b"otrk")
            .filter_map(|(_, r)| fields(r).find(|(n, _)| *n == b"ptrk").map(|(_, p)| file(&text(p), &disk)))
            .map(|p| lib.track(p))
            .collect();
        lib.lists.push(List { folders, name, tracks });
    }
    if tags {
        for t in &mut lib.tracks {
            read_tags(t);
        }
    }
    Ok(lib)
}

/// What Serato keeps in the track's file, when it is there.
fn read_tags(t: &mut Track) {
    let blobs = match t.path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("mp3" | "aif" | "aiff" | "wav") => id3_tag(&t.path).map(|tag| geobs(&tag)).unwrap_or_default(),
        Some("flac") => flac_blobs(&t.path),
        _ => HashMap::new(),
    };
    if let Some(m) = blobs.get(MARKERS) {
        t.marks = markers(m);
    }
    if let Some(g) = blobs.get(GRID).and_then(|g| grid(g)) {
        t.grid = Some(g);
    }
}

/// The whole ID3v2 tag of an MP3 (at its start) or an AIFF or WAV (in its `ID3 ` chunk), header included.
fn id3_tag(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 12];
    f.read_exact(&mut head).ok()?;
    if &head[..3] == b"ID3" {
        let size = synchsafe(&head[6..10]) as usize + 10;
        let mut tag = head.to_vec();
        tag.resize(size.max(12), 0);
        f.read_exact(&mut tag[12..]).ok()?;
        return Some(tag);
    }
    if !matches!(&head[..4], b"FORM" | b"RIFF") {
        return None;
    }
    let big = &head[..4] == b"FORM";
    let mut rest = Vec::new();
    f.read_to_end(&mut rest).ok()?;
    let mut at = 0;
    while let Some(chunk) = rest.get(at..at + 8) {
        let len = if big {
            u32::from_be_bytes(chunk[4..8].try_into().ok()?)
        } else {
            u32::from_le_bytes(chunk[4..8].try_into().ok()?)
        };
        let body = rest.get(at + 8..at + 8 + len as usize)?;
        if chunk[..4].eq_ignore_ascii_case(b"ID3 ") {
            return Some(body.to_vec());
        }
        at += 8 + len as usize + (len as usize & 1);
    }
    None
}

fn synchsafe(b: &[u8]) -> u32 {
    b.iter().fold(0, |v, &x| v << 7 | u32::from(x & 0x7f))
}

/// An ID3v2 tag's frames: id, flags and body. A tag in a form not read here (unsynchronised) gives none.
/// An ID3 frame: its id, its flags and its body.
type Frame<'a> = ([u8; 4], [u8; 2], &'a [u8]);

fn frames(tag: &[u8]) -> Option<Vec<Frame<'_>>> {
    let version = *tag.get(3)?;
    let flags = *tag.get(5)?;
    if !(3..=4).contains(&version) || flags & 0x80 != 0 {
        return None;
    }
    let end = (synchsafe(tag.get(6..10)?) as usize + 10).min(tag.len());
    let mut at = 10;
    if flags & 0x40 != 0 {
        let n = tag.get(10..14)?;
        at += if version == 4 { synchsafe(n) as usize } else { u32::from_be_bytes(n.try_into().ok()?) as usize + 4 };
    }
    let mut out = Vec::new();
    while at + 10 <= end && tag[at] != 0 {
        let n = &tag[at + 4..at + 8];
        let len = if version == 4 { synchsafe(n) } else { u32::from_be_bytes(n.try_into().ok()?) } as usize;
        let body = tag.get(at + 10..at + 10 + len)?;
        out.push((tag[at..at + 4].try_into().ok()?, [tag[at + 8], tag[at + 9]], body));
        at += 10 + len;
    }
    Some(out)
}

/// The tag's `GEOB` frames by their description.
fn geobs(tag: &[u8]) -> HashMap<String, Vec<u8>> {
    frames(tag)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| &f.0 == b"GEOB")
        .filter_map(|(_, _, body)| geob(body))
        .collect()
}

/// A `GEOB` body's description and data: an encoding byte, a MIME type, a file name and the description.
fn geob(body: &[u8]) -> Option<(String, Vec<u8>)> {
    let (&encoding, rest) = body.split_first()?;
    let wide = matches!(encoding, 1 | 2);
    let mime = rest.iter().position(|&b| b == 0)?;
    let mut rest = &rest[mime + 1..];
    let mut take = || -> Option<String> {
        let end = if wide {
            rest.as_chunks::<2>().0.iter().position(|c| *c == [0, 0])? * 2
        } else {
            rest.iter().position(|&b| b == 0)?
        };
        let s = if wide {
            let units: Vec<u16> = rest[..end].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            String::from_utf16_lossy(&units).trim_start_matches('\u{feff}').to_string()
        } else {
            String::from_utf8_lossy(&rest[..end]).into_owned()
        };
        rest = &rest[end + if wide { 2 } else { 1 }..];
        Some(s)
    };
    let _file = take()?;
    let name = take()?;
    Some((name, rest.to_vec()))
}

fn geob_body(name: &str, data: &[u8]) -> Vec<u8> {
    let mut out = b"\0application/octet-stream\0\0".to_vec();
    out.extend(name.as_bytes());
    out.push(0);
    out.extend(data);
    out
}

/// FLAC keeps the frames, base64 and without their encoding byte, in its comments.
fn flac_blobs(path: &Path) -> HashMap<String, Vec<u8>> {
    let mut out = HashMap::new();
    let Ok(data) = std::fs::read(path) else { return out };
    if !data.starts_with(b"fLaC") {
        return out;
    }
    let mut at = 4;
    while let Some(head) = data.get(at..at + 4) {
        let len = (usize::from(head[1]) << 16) | (usize::from(head[2]) << 8) | usize::from(head[3]);
        let Some(body) = data.get(at + 4..at + 4 + len) else { break };
        if head[0] & 0x7f == 4 {
            for comment in vorbis_comments(body) {
                if let Some((k, v)) = comment.split_once('=')
                    && matches!(k.to_ascii_uppercase().as_str(), "SERATO_MARKERS_V2" | "SERATO_BEATGRID")
                    && let Some(raw) = base64(v)
                {
                    let mut body = vec![0];
                    body.extend(raw);
                    out.extend(geob(&body));
                }
            }
        }
        if head[0] & 0x80 != 0 {
            break;
        }
        at += 4 + len;
    }
    out
}

fn vorbis_comments(b: &[u8]) -> Vec<String> {
    let le = |at: usize| b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize);
    let Some(vendor) = le(0) else { return Vec::new() };
    let mut at = 4 + vendor;
    let n = le(at).unwrap_or(0);
    at += 4;
    let mut out = Vec::new();
    for _ in 0..n {
        let Some(len) = le(at) else { break };
        let Some(s) = b.get(at + 4..at + 4 + len) else { break };
        out.push(String::from_utf8_lossy(s).into_owned());
        at += 4 + len;
    }
    out
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = text.bytes().filter(|b| b.is_ascii_alphanumeric() || *b == b'+' || *b == b'/').collect();
    let usable = clean.len() - usize::from(clean.len() % 4 == 1);
    STANDARD_NO_PAD.decode(&clean[..usable]).ok()
}

fn markers(data: &[u8]) -> Vec<Mark> {
    let Some(encoded) = data.strip_prefix(&[1, 1][..]) else { return Vec::new() };
    let end = encoded.iter().position(|&b| b == 0).unwrap_or(encoded.len());
    let Some(raw) = std::str::from_utf8(&encoded[..end]).ok().and_then(base64) else { return Vec::new() };
    let Some(mut rest) = raw.strip_prefix(&[1, 1][..]) else { return Vec::new() };
    let mut out = Vec::new();
    while let Some(name_end) = rest.iter().position(|&b| b == 0).filter(|&n| n > 0) {
        let name = &rest[..name_end];
        let Some(len) =
            rest.get(name_end + 1..name_end + 5).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
        else {
            break;
        };
        let Some(entry) = rest.get(name_end + 5..name_end + 5 + len) else { break };
        rest = &rest[name_end + 5 + len..];
        let ms = |at: usize| {
            f64::from(u32::from_be_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]])) / 1000.0
        };
        let label =
            |b: &[u8]| String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned();
        let rgb = |b: &[u8]| u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        match name {
            b"CUE" if entry.len() >= 13 => out.push(Mark {
                pad: Some(entry[1]),
                start: ms(2),
                end: None,
                name: label(&entry[12..]),
                colour: Some(rgb(&entry[7..10])),
            }),
            b"LOOP" if entry.len() >= 19 => out.push(Mark {
                pad: Some(entry[1]),
                start: ms(2),
                end: Some(ms(6)),
                name: label(&entry[19..]),
                colour: None,
            }),
            _ => {}
        }
    }
    out
}

fn markers_blob(t: &Track) -> Vec<u8> {
    let mut raw = vec![1, 1];
    let mut entry = |name: &str, body: &[u8]| {
        raw.extend(name.as_bytes());
        raw.push(0);
        raw.extend((body.len() as u32).to_be_bytes());
        raw.extend(body);
    };
    let c = t.colour.unwrap_or(0xff_ffff).to_be_bytes();
    entry("COLOR", &[0, c[1], c[2], c[3]]);
    let ms = |s: f64| ((s.max(0.0) * 1000.0).round() as u32).to_be_bytes();
    for m in t.marks.iter().filter(|m| m.end.is_none() && m.pad.is_some_and(|p| p < SLOTS)) {
        let c = m.colour.unwrap_or(0xcc_0000).to_be_bytes();
        let mut body = vec![0, m.pad.unwrap_or(0)];
        body.extend(ms(m.start));
        body.extend([0, c[1], c[2], c[3], 0, 0]);
        body.extend(m.name.replace('\0', "").as_bytes());
        body.push(0);
        entry("CUE", &body);
    }
    // Loops keep their slot; loops without one fill the slots left.
    let mut used: Vec<u8> = t.marks.iter().filter(|m| m.end.is_some()).filter_map(|m| m.pad).collect();
    for m in t.marks.iter().filter(|m| m.end.is_some()) {
        let slot = match m.pad.filter(|&p| p < SLOTS) {
            Some(p) => p,
            None => match (0..SLOTS).find(|s| !used.contains(s)) {
                Some(s) => {
                    used.push(s);
                    s
                }
                None => continue,
            },
        };
        let mut body = vec![0, slot];
        body.extend(ms(m.start));
        body.extend(ms(m.end.unwrap_or(m.start)));
        body.extend([0xff, 0xff, 0xff, 0xff, 0, 0x27, 0xaa, 0xe1, 0]);
        body.extend(m.name.replace('\0', "").as_bytes());
        body.push(0);
        entry("LOOP", &body);
    }
    entry("BPMLOCK", &[0]);
    raw.push(0);
    // Serato writes the base64 in lines of 72, without padding, and pads the frame to at least 470 bytes.
    let text = STANDARD.encode(&raw);
    let mut out = vec![1, 1];
    for (i, line) in text.trim_end_matches('=').as_bytes().chunks(72).enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        out.extend(line);
    }
    out.resize(out.len().max(470), 0);
    out
}

fn grid(data: &[u8]) -> Option<Grid> {
    let rest = data.strip_prefix(&[1, 0][..])?;
    let count = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    let at = |i: usize| -> Option<(f32, [u8; 4])> {
        let b = rest.get(4 + i * 8..12 + i * 8)?;
        Some((f32::from_be_bytes([b[0], b[1], b[2], b[3]]), [b[4], b[5], b[6], b[7]]))
    };
    let (first, tail) = at(0)?;
    let bpm = if count == 1 {
        f64::from(f32::from_be_bytes(tail))
    } else {
        f64::from(u32::from_be_bytes(tail)) * 60.0 / f64::from(at(1)?.0 - first)
    };
    let round = |v: f64, places: f64| (v * places).round() / places;
    (bpm.is_finite() && bpm > 0.0).then(|| Grid { bpm: round(bpm, 1e4), first: round(f64::from(first), 1e5) })
}

fn grid_blob(g: Grid) -> Vec<u8> {
    let mut out = vec![1, 0];
    out.extend(1u32.to_be_bytes());
    out.extend((g.first as f32).to_be_bytes());
    out.extend((g.bpm as f32).to_be_bytes());
    out.push(0);
    out
}

/// Puts the track's cues, loops and grid into its MP3's ID3 tag, replacing Serato's and keeping the others.
fn write_tags(t: &Track) -> Result<(), String> {
    let data = std::fs::read(&t.path).map_err(|e| e.to_string())?;
    let (version, kept, audio) = if data.starts_with(b"ID3") {
        let size = synchsafe(&data[6..10]) as usize + 10 + if data[5] & 0x10 != 0 { 10 } else { 0 };
        let frames = frames(&data).ok_or("a tag in a form DJ Sugar does not change")?;
        let kept: Vec<_> = frames
            .into_iter()
            .filter(|f| &f.0 != b"GEOB" || geob(f.2).is_none_or(|(n, _)| n != MARKERS && n != GRID))
            .map(|(id, flags, body)| (id, flags, body.to_vec()))
            .collect();
        (data[3], kept, data.get(size..).ok_or("a broken tag")?)
    } else {
        (3, Vec::new(), &data[..])
    };
    let mut frames = kept;
    frames.push((*b"GEOB", [0, 0], geob_body(MARKERS, &markers_blob(t))));
    if let Some(g) = t.grid {
        frames.push((*b"GEOB", [0, 0], geob_body(GRID, &grid_blob(g))));
    }
    let safe = |n: usize| -> [u8; 4] {
        [(n >> 21) as u8 & 0x7f, (n >> 14) as u8 & 0x7f, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]
    };
    let mut body = Vec::new();
    for (id, flags, b) in &frames {
        body.extend(id);
        body.extend(if version == 4 { safe(b.len()) } else { (b.len() as u32).to_be_bytes() });
        body.extend(flags);
        body.extend(b);
    }
    body.resize(body.len() + 1024, 0);
    let mut out = vec![b'I', b'D', b'3', version, 0, 0];
    out.extend(safe(body.len()));
    out.extend(body);
    out.extend(audio);
    crate::write_whole(&t.path, &out)
}

pub fn write(lib: &Library, path: &Path) -> Result<Written, String> {
    let serato = folder(path);
    let disk = disk(&serato);
    let dir = serato.join("Subcrates");
    let mut out = Written::default();
    for l in &lib.lists {
        let mut data = field(b"vrsn", &utf16("1.0/Serato ScratchLive Crate"));
        for column in ["song", "artist", "bpm", "key"] {
            let mut col = field(b"tvcn", &utf16(column));
            col.extend(field(b"tvcw", &utf16("0")));
            data.extend(field(b"ovct", &col));
        }
        for &t in &l.tracks {
            if let Some(rel) = relative(&lib.tracks[t].path, &disk) {
                data.extend(field(b"otrk", &field(b"ptrk", &utf16(&rel))));
            }
        }
        let parts: Vec<String> =
            l.folders.iter().chain([&l.name]).map(|p| crate::virtualdj::safe(p).replace("%%", "%")).collect();
        crate::write_whole(&dir.join(format!("{}.crate", parts.join("%%"))), &data)?;
        out.lists += 1;
    }
    for t in &lib.tracks {
        let mp3 = t.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
        if mp3 && (t.grid.is_some() || !t.marks.is_empty()) && t.path.is_file() && write_tags(t).is_ok() {
            out.tracks += 1;
        } else if relative(&t.path, &disk).is_none() || !t.path.is_file() {
            out.missing += 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crates_and_tags_round_trip() {
        let dir = std::env::temp_dir().join("sugar-interop-serato");
        let _ = std::fs::remove_dir_all(&dir);
        let music = dir.join("disk");
        let serato = music.join("_Serato_");
        let mut lib = crate::tests::sample(&music);
        for t in &lib.tracks {
            std::fs::create_dir_all(t.path.parent().unwrap()).unwrap();
        }
        // An MP3 with a title tag of its own, and the FLAC with none.
        let mut tag = b"ID3\x03\0\0\0\0\0\x0f".to_vec();
        tag.extend(b"TIT2\0\0\0\x05\0\0\x03song");
        tag.extend(b"\xff\xfbaudio");
        std::fs::write(&lib.tracks[0].path, &tag).unwrap();
        std::fs::write(&lib.tracks[1].path, b"fLaC").unwrap();
        // A database for Serato's tracks.
        let mut db = field(b"vrsn", &utf16("2.0/Serato Scratch LIVE Database"));
        for t in &lib.tracks {
            let mut rec = field(b"pfil", &utf16(&relative(&t.path, &music).unwrap()));
            rec.extend(field(b"tsng", &utf16(&t.title)));
            db.extend(field(b"otrk", &rec));
        }
        std::fs::create_dir_all(&serato).unwrap();
        std::fs::write(serato.join("database V2"), db).unwrap();
        let w = write(&lib, &serato).unwrap();
        assert_eq!((w.tracks, w.lists, w.missing), (1, 2, 0));
        let written = std::fs::read(&lib.tracks[0].path).unwrap();
        assert!(written.ends_with(b"\xff\xfbaudio") && written.windows(4).any(|w| w == b"TIT2"));
        let back = read(&serato.join("database V2"), true).unwrap();
        // Serato keeps no memory cues, and gives loops no colour.
        let a = &mut lib.tracks[0];
        a.marks.pop();
        let b = &back.tracks[0];
        assert_eq!((&b.title, &b.marks, b.grid), (&a.title, &a.marks, a.grid));
        assert_eq!(
            back.lists[0],
            List { folders: vec!["Gigs".into(), "2026".into()], name: "Friday".into(), tracks: vec![0] }
        );
        assert_eq!(back.lists[1].tracks, vec![1, 0]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
