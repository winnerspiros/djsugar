//! Engine DJ's library, `Engine Library/Database2/m.db` (SQLite), on the computer or a stick. `Track` holds the
//! tags with paths from the `Engine Library` folder; `PerformanceData` the grid (`beatData`), hot cues
//! (`quickCues`) and saved loops (`loops`) as blobs, all but the loops "qCompressed" (a big-endian length, then
//! zlib), positions in samples; `Playlist` the lists, nested by `parentListId`, and `PlaylistEntity` their tracks,
//! each linked to the next.
//!
//! Writing changes only tracks Engine already has (it takes new ones in when it looks in their folder): their
//! tempo, key, rating, grid, cues and loops; lists of the same name in the same folder are refilled.
//! Engine DJ should be closed while it runs.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, Transaction, params};

use crate::sqlite::{self, chain};
use crate::{Grid, Key, Library, List, Mark, Track, Written};

const SLOTS: usize = 8;

/// The `Engine Library` folder Engine's paths start from.
fn home(db: &Path) -> PathBuf {
    let dir = db.parent().unwrap_or(Path::new("."));
    if dir.file_name().is_some_and(|n| n == "Database2") { dir.parent().unwrap_or(dir) } else { dir }.to_path_buf()
}

/// Engine's key number: twice the key's place round the circle of fifths from C, plus one for its relative minor.
fn key_number(k: Key) -> i64 {
    i64::from((k.camelot_number() + 4) % 12) * 2 + i64::from(k.minor)
}

fn key_of(n: i64) -> Option<Key> {
    (0..24).contains(&n).then(|| Key::camelot(((n / 2 + 7) % 12 + 1) as u8, n % 2 == 1))
}

pub fn read(path: &Path) -> Result<Library, String> {
    let db = sqlite::open(path)?;
    let home = home(path);
    read_from(&db, &home).map_err(|e| e.to_string())
}

fn read_from(db: &rusqlite::Connection, home: &Path) -> rusqlite::Result<Library> {
    let mut lib = Library::default();
    let mut ids = HashMap::new();
    let mut q = db.prepare(
        "SELECT t.id, t.path, IFNULL(t.title, ''), IFNULL(t.artist, ''), IFNULL(t.album, ''), IFNULL(t.genre, ''),
                IFNULL(t.length, 0), IFNULL(t.bpmAnalyzed, IFNULL(t.bpm, 0)), t.key, IFNULL(t.rating, 0),
                p.trackData, p.beatData, p.quickCues, p.loops
         FROM Track t LEFT JOIN PerformanceData p ON p.trackId = t.id WHERE t.path IS NOT NULL",
    )?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let path: String = r.get(1)?;
        let i = lib.track(home.join(path));
        ids.insert(r.get::<_, i64>(0)?, i);
        let t = &mut lib.tracks[i];
        t.title = r.get(2)?;
        t.artist = r.get(3)?;
        t.album = r.get(4)?;
        t.genre = r.get(5)?;
        t.secs = r.get(6)?;
        t.bpm = r.get(7)?;
        t.key = r.get::<_, Option<i64>>(8)?.and_then(key_of);
        let rating: i64 = r.get(9)?;
        t.rating = if rating > 5 { (rating / 20).min(5) } else { rating.max(0) } as u8;
        let blob = |n: usize| r.get::<_, Option<Vec<u8>>>(n).ok().flatten();
        let rate =
            blob(10).and_then(|b| unpack(&b)).and_then(|d| be_f64(&d, 0)).filter(|r| *r > 0.0).unwrap_or(44_100.0);
        t.grid = blob(11).and_then(|b| unpack(&b)).and_then(|d| grid(&d, rate));
        t.marks = blob(12).and_then(|b| unpack(&b)).map(|d| cues(&d, rate)).unwrap_or_default();
        t.marks.extend(blob(13).map(|d| loops(&d, rate)).unwrap_or_default());
    }
    drop(rows);
    let mut q =
        db.prepare("SELECT id, IFNULL(title, ''), IFNULL(parentListId, 0), IFNULL(nextListId, 0) FROM Playlist")?;
    let lists: Vec<(i64, String, i64, i64)> =
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
    let mut q = db.prepare("SELECT id, listId, trackId, IFNULL(nextEntityId, 0) FROM PlaylistEntity")?;
    let entities: Vec<(i64, i64, i64, i64)> =
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
    let by_id: HashMap<i64, &(i64, String, i64, i64)> = lists.iter().map(|l| (l.0, l)).collect();
    let order = chain(&lists.iter().map(|l| (l.0, l.3)).collect::<Vec<_>>());
    for id in order {
        let l = by_id[&id];
        let links: Vec<(i64, i64)> = entities.iter().filter(|e| e.1 == id).map(|e| (e.0, e.3)).collect();
        let track_of: HashMap<i64, i64> = entities.iter().filter(|e| e.1 == id).map(|e| (e.0, e.2)).collect();
        let tracks: Vec<usize> = chain(&links).iter().filter_map(|e| ids.get(&track_of[e]).copied()).collect();
        // A list holding only lists is a folder.
        if tracks.is_empty() && lists.iter().any(|c| c.2 == id) {
            continue;
        }
        let mut folders = Vec::new();
        let mut up = l.2;
        while let Some(p) = by_id.get(&up).filter(|_| folders.len() < 32) {
            folders.insert(0, p.1.clone());
            up = p.2;
        }
        lib.lists.push(List { folders, name: l.1.clone(), tracks });
    }
    Ok(lib)
}

/// Qt's `qUncompress`: a big-endian length, then zlib.
fn unpack(blob: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(blob.get(4..)?).read_to_end(&mut out).ok()?;
    Some(out)
}

fn pack(raw: &[u8]) -> Vec<u8> {
    let mut z =
        flate2::write::ZlibEncoder::new((raw.len() as u32).to_be_bytes().to_vec(), flate2::Compression::default());
    z.write_all(raw).expect("writing to memory");
    z.finish().expect("writing to memory")
}

fn be_f64(b: &[u8], at: usize) -> Option<f64> {
    Some(f64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn le_f64(b: &[u8], at: usize) -> Option<f64> {
    Some(f64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// The adjusted grid in `beatData`: sample rate and count, a flag, then two grids (as found, as adjusted), each a
/// big-endian count of markers of sample (f64), beat (i64), beats to the next (i32) and a spare i32, little-endian.
fn grid(d: &[u8], rate: f64) -> Option<Grid> {
    let mut at = 17;
    let mut markers = Vec::new();
    for _ in 0..2 {
        let n = u64::from_be_bytes(d.get(at..at + 8)?.try_into().ok()?) as usize;
        at += 8;
        markers.clear();
        for _ in 0..n.min(100_000) {
            let to_next = i32::from_le_bytes(d.get(at + 16..at + 20)?.try_into().ok()?);
            markers.push((le_f64(d, at)?, to_next));
            at += 24;
        }
    }
    let (a, b) = (markers.first()?, markers.get(1)?);
    let beat = (b.0 - a.0) / f64::from(a.1.max(1)) / rate;
    (beat > 0.0)
        .then(|| Grid { bpm: (60e4 / beat).round() / 1e4, first: ((a.0 / rate).rem_euclid(beat) * 1e6).round() / 1e6 })
}

fn grid_blob(g: Grid, rate: f64, secs: f64) -> Vec<u8> {
    let beat = 60.0 / g.bpm;
    let beats = (((secs - g.first) / beat).floor() as i64).max(4);
    let markers = [(g.first * rate, 0i64, beats as i32), ((g.first + beats as f64 * beat) * rate, beats, 0)];
    let mut b = Vec::new();
    b.extend(rate.to_be_bytes());
    b.extend((secs * rate).round().to_be_bytes());
    b.push(1);
    for _ in 0..2 {
        b.extend((markers.len() as u64).to_be_bytes());
        for (sample, n, to_next) in markers {
            b.extend(sample.to_le_bytes());
            b.extend(n.to_le_bytes());
            b.extend(to_next.to_le_bytes());
            b.extend(0i32.to_le_bytes());
        }
    }
    b.push(0);
    b
}

/// A label: a length byte, then UTF-8.
fn label(d: &[u8], at: &mut usize) -> Option<String> {
    let n = usize::from(*d.get(*at)?);
    let s = String::from_utf8_lossy(d.get(*at + 1..*at + 1 + n)?).into_owned();
    *at += 1 + n;
    Some(s)
}

fn put_label(b: &mut Vec<u8>, s: &str) {
    let mut end = s.len().min(255);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    b.push(end as u8);
    b.extend(&s.as_bytes()[..end]);
}

fn colour(argb: &[u8]) -> Option<u32> {
    (argb[0] != 0).then(|| u32::from(argb[1]) << 16 | u32::from(argb[2]) << 8 | u32::from(argb[3]))
}

/// Eight hot cues (label, sample or -1, ARGB), then the main cue twice.
fn cues(d: &[u8], rate: f64) -> Vec<Mark> {
    let mut out = Vec::new();
    let mut at = 8;
    for pad in 0..SLOTS as u8 {
        let Some(name) = label(d, &mut at) else { break };
        let (Some(pos), Some(argb)) = (be_f64(d, at), d.get(at + 8..at + 12)) else { break };
        at += 12;
        if pos >= 0.0 {
            out.push(Mark { pad: Some(pad), start: pos / rate, end: None, name, colour: colour(argb) });
        }
    }
    if let Some(main) = be_f64(d, at).filter(|m| *m >= 0.0) {
        out.push(Mark { start: main / rate, ..Mark::default() });
    }
    out
}

/// Eight saved loops, not compressed and little-endian: label, start and end samples, two flags, ARGB.
fn loops(d: &[u8], rate: f64) -> Vec<Mark> {
    let mut out = Vec::new();
    let mut at = 8;
    for pad in 0..SLOTS as u8 {
        let Some(name) = label(d, &mut at) else { break };
        let (Some(start), Some(end), Some(argb)) = (le_f64(d, at), le_f64(d, at + 8), d.get(at + 18..at + 22)) else {
            break;
        };
        at += 22;
        if start >= 0.0 && end > start {
            out.push(Mark { pad: Some(pad), start: start / rate, end: Some(end / rate), name, colour: colour(argb) });
        }
    }
    out
}

fn argb(c: Option<u32>) -> [u8; 4] {
    c.map_or([255, 0, 255, 0], |c| [255, (c >> 16) as u8, (c >> 8) as u8, c as u8])
}

fn cues_blob(t: &Track, rate: f64) -> Vec<u8> {
    let mut b = (SLOTS as u64).to_be_bytes().to_vec();
    for pad in 0..SLOTS as u8 {
        match t.marks.iter().find(|m| m.pad == Some(pad) && m.end.is_none()) {
            Some(m) => {
                put_label(&mut b, &m.name);
                b.extend((m.start * rate).to_be_bytes());
                b.extend(argb(m.colour));
            }
            None => {
                put_label(&mut b, "");
                b.extend((-1f64).to_be_bytes());
                b.extend([0; 4]);
            }
        }
    }
    let main = t.marks.iter().find(|m| m.pad.is_none() && m.end.is_none()).map_or(-1.0, |m| m.start * rate);
    b.extend(main.to_be_bytes());
    b.push(0);
    b.extend(main.to_be_bytes());
    b
}

/// Loops on their pad's slot, then loops without a pad in the slots left.
fn loops_blob(t: &Track, rate: f64) -> Vec<u8> {
    let mut slots: [Option<&Mark>; SLOTS] =
        std::array::from_fn(|p| t.marks.iter().find(|m| m.pad == Some(p as u8) && m.end.is_some()));
    for m in t.marks.iter().filter(|m| m.end.is_some() && m.pad.is_none_or(|p| usize::from(p) >= SLOTS)) {
        if let Some(free) = slots.iter_mut().find(|s| s.is_none()) {
            *free = Some(m);
        }
    }
    let mut b = (SLOTS as u64).to_le_bytes().to_vec();
    for m in slots {
        match m {
            Some(m) => {
                put_label(&mut b, &m.name);
                b.extend((m.start * rate).to_le_bytes());
                b.extend((m.end.unwrap_or(m.start) * rate).to_le_bytes());
                b.extend([1, 1]);
                b.extend(argb(m.colour));
            }
            None => {
                put_label(&mut b, "");
                b.extend((-1f64).to_le_bytes());
                b.extend((-1f64).to_le_bytes());
                b.extend([0; 6]);
            }
        }
    }
    b
}

pub fn write(lib: &Library, path: &Path) -> Result<Written, String> {
    let home = home(path);
    sqlite::change(path, |db| write_into(db, &home, lib))
}

fn write_into(db: &Transaction, home: &Path, lib: &Library) -> rusqlite::Result<Written> {
    let mut have: HashMap<String, (i64, f64)> = HashMap::new();
    {
        let mut q = db.prepare(
            "SELECT t.id, t.path, p.trackData FROM Track t LEFT JOIN PerformanceData p ON p.trackId = t.id
             WHERE t.path IS NOT NULL",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let data: Option<Vec<u8>> = r.get(2)?;
            let rate = data.and_then(|b| unpack(&b)).and_then(|d| be_f64(&d, 0)).filter(|r| *r > 0.0);
            have.insert(crate::path_key(&home.join(r.get::<_, String>(1)?)), (r.get(0)?, rate.unwrap_or(44_100.0)));
        }
    }
    let ids: Vec<Option<(i64, f64)>> =
        lib.tracks.iter().map(|t| have.get(&crate::path_key(&t.path)).copied()).collect();
    let mut out = Written::default();
    for (t, id) in lib.tracks.iter().zip(&ids) {
        let Some((id, rate)) = *id else {
            out.missing += 1;
            continue;
        };
        db.execute("INSERT OR IGNORE INTO PerformanceData (trackId) VALUES (?1)", [id])?;
        let beats = t.grid.map(|g| pack(&grid_blob(g, rate, t.secs)));
        db.execute(
            "UPDATE PerformanceData SET quickCues = ?2, loops = ?3, beatData = IFNULL(?4, beatData) WHERE trackId = ?1",
            params![id, pack(&cues_blob(t, rate)), loops_blob(t, rate), beats],
        )?;
        db.execute(
            "UPDATE Track SET rating = ?2, key = IFNULL(?3, key), bpmAnalyzed = IFNULL(?4, bpmAnalyzed),
             bpm = IFNULL(?5, bpm), lastEditTime = strftime('%s') WHERE id = ?1",
            params![
                id,
                i64::from(t.rating.min(5)) * 20,
                t.key.map(key_number),
                (t.bpm > 0.0).then_some(t.bpm),
                (t.bpm > 0.0).then_some(t.bpm.round() as i64),
            ],
        )?;
        out.tracks += 1;
    }
    let uuid: String = db.query_row("SELECT uuid FROM Information LIMIT 1", [], |r| r.get(0)).unwrap_or_default();
    for l in &lib.lists {
        let mut parent = 0;
        for f in &l.folders {
            parent = list_id(db, f, parent)?;
        }
        let list = list_id(db, &l.name, parent)?;
        db.execute("DELETE FROM PlaylistEntity WHERE listId = ?1", [list])?;
        let mut previous: Option<i64> = None;
        for (id, _) in l.tracks.iter().filter_map(|&t| ids[t]) {
            db.execute(
                "INSERT INTO PlaylistEntity (listId, trackId, databaseUuid, nextEntityId, membershipReference)
                 VALUES (?1, ?2, ?3, 0, 0)",
                params![list, id, uuid],
            )?;
            let entity = db.last_insert_rowid();
            if let Some(p) = previous {
                db.execute("UPDATE PlaylistEntity SET nextEntityId = ?1 WHERE id = ?2", [entity, p])?;
            }
            previous = Some(entity);
        }
        out.lists += 1;
    }
    Ok(out)
}

/// The list named `title` in `parent`, made when missing. A new one's `nextListId` of 0 makes Engine's own
/// triggers put it last.
fn list_id(db: &Transaction, title: &str, parent: i64) -> rusqlite::Result<i64> {
    let old = db
        .query_row("SELECT id FROM Playlist WHERE title = ?1 AND parentListId = ?2", params![title, parent], |r| {
            r.get(0)
        })
        .optional()?;
    if let Some(id) = old {
        return Ok(id);
    }
    db.execute(
        "INSERT INTO Playlist (title, parentListId, isPersisted, nextListId, lastEditTime, isExplicitlyExported)
         VALUES (?1, ?2, 1, 0, strftime('%s'), 1)",
        params![title, parent],
    )?;
    Ok(db.last_insert_rowid())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The tables and columns of Engine DJ's `m.db` that are read and written here.
    const SCHEMA: &str = "
        CREATE TABLE Information (id INTEGER PRIMARY KEY AUTOINCREMENT, uuid TEXT);
        CREATE TABLE Track (id INTEGER PRIMARY KEY AUTOINCREMENT, length INTEGER, bpm INTEGER, path TEXT,
            bpmAnalyzed REAL, title TEXT, artist TEXT, album TEXT, genre TEXT, key INTEGER, rating INTEGER,
            lastEditTime DATETIME);
        CREATE TABLE PerformanceData (trackId INTEGER PRIMARY KEY, trackData BLOB, beatData BLOB, quickCues BLOB,
            loops BLOB);
        CREATE TABLE Playlist (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT, parentListId INTEGER,
            isPersisted BOOLEAN, nextListId INTEGER, lastEditTime DATETIME, isExplicitlyExported BOOLEAN);
        CREATE TABLE PlaylistEntity (id INTEGER PRIMARY KEY AUTOINCREMENT, listId INTEGER, trackId INTEGER,
            databaseUuid TEXT, nextEntityId INTEGER, membershipReference INTEGER);
        INSERT INTO Information (uuid) VALUES ('u');";

    #[test]
    fn round_trips_the_tracks_engine_has() {
        let dir = std::env::temp_dir().join("sugar-interop-engine");
        let _ = std::fs::remove_dir_all(&dir);
        let db = dir.join("Engine Library/Database2/m.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(SCHEMA).unwrap();
        let mut data = 48_000f64.to_be_bytes().to_vec();
        data.extend([0; 60]);
        c.execute(
            "INSERT INTO Track (path, title, artist, album, genre, length) VALUES
             ('../Daft & Co/Around ö.mp3', 'Around <the> World', 'Daft & Co', 'Home', 'House', 241),
             ('../b.flac', 'B', 'Someone', '', '', 90)",
            [],
        )
        .unwrap();
        c.execute("INSERT INTO PerformanceData (trackId, trackData) VALUES (1, ?1)", [pack(&data)]).unwrap();
        drop(c);
        let music = dir.join("Engine Library/..");
        let mut lib = crate::tests::sample(&music);
        lib.tracks.push(Track { path: dir.join("new.mp3"), ..Track::default() });
        let w = write(&lib, &db).unwrap();
        assert_eq!((w.tracks, w.missing, w.lists), (2, 1, 2));
        assert!(dir.join("Engine Library/Database2/m.db.djsugar-backup").is_file());
        let back = read(&db).unwrap();
        lib.tracks.pop();
        // Engine has no track colours, and gives a loop without one its green; cues come before loops.
        let a = &mut lib.tracks[0];
        a.colour = None;
        let mut looped = a.marks.remove(1);
        looped.colour = Some(0x00ff00);
        a.marks.push(looped);
        assert_eq!(back, lib);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn keys_number_round_the_circle() {
        assert_eq!(key_number(Key::new(0, false)), 0);
        assert_eq!(key_number(Key::new(9, true)), 1);
        assert_eq!(key_number(Key::new(7, false)), 2);
        for n in 0..24 {
            assert_eq!(key_of(n).map(key_number), Some(n));
        }
    }
}
