//! Mixxx's library, `mixxxdb.sqlite`: `library` holds the tags, tempo, key, rating, colour and the beat grid (a
//! protocol buffer, `BeatGrid-2.0`: the tempo and the first beat's frame), `track_locations` the files, `cues` the
//! cues and loops (positions in samples of both channels, so two a frame), and `Playlists` and `crates` the lists.
//!
//! Writing changes only tracks Mixxx already has (it takes in new ones when it looks in their folder): their
//! hot cues and loops are replaced, the main cue, intro and outro stay. Mixxx has no folders of lists, so a list
//! in folders is named with them. Mixxx should be closed while it runs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, Transaction, params};

use crate::sqlite;
use crate::{Grid, Key, Library, List, Mark, Written};

const HOT_CUE: i64 = 1;
const MAIN_CUE: i64 = 2;
const LOOP: i64 = 4;
const GRID: &str = "BeatGrid-2.0";

pub fn read(path: &Path) -> Result<Library, String> {
    read_from(&sqlite::open(path)?).map_err(|e| e.to_string())
}

fn read_from(db: &rusqlite::Connection) -> rusqlite::Result<Library> {
    let mut lib = Library::default();
    let mut ids = HashMap::new();
    let mut rates = HashMap::new();
    let mut q = db.prepare(
        "SELECT l.id, t.location, IFNULL(l.title, ''), IFNULL(l.artist, ''), IFNULL(l.album, ''),
                IFNULL(l.genre, ''), IFNULL(l.duration, 0), IFNULL(l.bpm, 0), IFNULL(l.key, ''), IFNULL(l.rating, 0),
                l.color, IFNULL(l.samplerate, 0), l.beats, IFNULL(l.beats_version, '')
         FROM library l JOIN track_locations t ON t.id = l.location WHERE l.mixxx_deleted = 0",
    )?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let i = lib.track(PathBuf::from(r.get::<_, String>(1)?));
        let id: i64 = r.get(0)?;
        ids.insert(id, i);
        let rate: f64 = r.get(11)?;
        let rate = if rate > 0.0 { rate } else { 44_100.0 };
        rates.insert(id, rate);
        let t = &mut lib.tracks[i];
        t.title = r.get(2)?;
        t.artist = r.get(3)?;
        t.album = r.get(4)?;
        t.genre = r.get(5)?;
        t.secs = r.get(6)?;
        t.bpm = r.get(7)?;
        t.key = Key::parse(&r.get::<_, String>(8)?);
        t.rating = r.get::<_, i64>(9)?.clamp(0, 5) as u8;
        t.colour = r.get::<_, Option<i64>>(10)?.map(|c| c as u32 & 0xff_ffff);
        let beats: Option<Vec<u8>> = r.get(12)?;
        if r.get::<_, String>(13)? == GRID {
            t.grid = beats.and_then(|b| grid(&b, rate));
        }
    }
    drop(rows);
    let mut q = db.prepare(
        "SELECT track_id, type, position, IFNULL(length, 0), hotcue, IFNULL(label, ''), color FROM cues
         WHERE type IN (?1, ?2, ?3) ORDER BY track_id, type != ?2, hotcue, position",
    )?;
    let mut rows = q.query([HOT_CUE, MAIN_CUE, LOOP])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let (Some(&i), Some(&rate)) = (ids.get(&id), rates.get(&id)) else { continue };
        let (kind, position, length): (i64, f64, f64) = (r.get(1)?, r.get(2)?, r.get(3)?);
        let start = position / 2.0 / rate;
        let pad: i64 = r.get(4)?;
        lib.tracks[i].marks.push(Mark {
            pad: (pad >= 0 && kind != MAIN_CUE).then_some(pad as u8),
            start,
            end: (kind == LOOP && length > 0.0).then_some((position + length) / 2.0 / rate),
            name: r.get(5)?,
            colour: r.get::<_, Option<i64>>(6)?.filter(|_| kind != MAIN_CUE).map(|c| c as u32 & 0xff_ffff),
        });
    }
    drop(rows);
    for (lists, members, list_id, filter) in [
        ("Playlists", "PlaylistTracks", "playlist_id", "WHERE hidden = 0 ORDER BY position"),
        ("crates", "crate_tracks", "crate_id", "ORDER BY name"),
    ] {
        let mut q = db.prepare(&format!("SELECT id, name FROM {lists} {filter}"))?;
        let found: Vec<(i64, String)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let order = if lists == "Playlists" { "ORDER BY position" } else { "" };
        let mut q = db.prepare(&format!("SELECT track_id FROM {members} WHERE {list_id} = ?1 {order}"))?;
        for (id, name) in found {
            let tracks: Vec<i64> = q.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
            let tracks = tracks.iter().filter_map(|t| ids.get(t).copied()).collect();
            lib.lists.push(List { folders: Vec::new(), name, tracks });
        }
    }
    Ok(lib)
}

fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*at)?;
        *at += 1;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// The fields of a protocol buffer message: number, and the bytes (length-delimited) or the value (varint, 64-bit).
fn fields(b: &[u8]) -> Vec<(u64, &[u8], u64)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < b.len() {
        let Some(tag) = varint(b, &mut at) else { break };
        let value = match tag & 7 {
            0 => varint(b, &mut at).map(|v| (&b[..0], v)),
            1 => b.get(at..at + 8).map(|s| (s, u64::from_le_bytes(s.try_into().unwrap_or_default()))),
            2 => varint(b, &mut at).and_then(|n| b.get(at..at + n as usize)).map(|s| (s, 0)),
            5 => b.get(at..at + 4).map(|s| (s, 0)),
            _ => None,
        };
        let Some((bytes, v)) = value else { break };
        at += if tag & 7 == 0 { 0 } else { bytes.len() };
        out.push((tag >> 3, bytes, v));
    }
    out
}

fn grid(b: &[u8], rate: f64) -> Option<Grid> {
    let top = fields(b);
    let bpm = top.iter().find(|f| f.0 == 1).and_then(|f| fields(f.1).into_iter().find(|f| f.0 == 1))?;
    let bpm = f64::from_bits(bpm.2);
    let frame =
        top.iter().find(|f| f.0 == 2).and_then(|f| fields(f.1).into_iter().find(|f| f.0 == 1)).map_or(0, |f| f.2);
    (bpm > 0.0).then(|| Grid { bpm, first: f64::from(frame as u32 as i32) / rate })
}

fn grid_blob(g: Grid, rate: f64) -> Vec<u8> {
    let mut bpm = vec![0x09];
    bpm.extend(g.bpm.to_le_bytes());
    let mut beat = vec![0x08];
    let mut frame = (g.first * rate).round() as i64 as u64;
    while frame >= 0x80 {
        beat.push(frame as u8 | 0x80);
        frame >>= 7;
    }
    beat.push(frame as u8);
    let mut out = vec![0x0a, bpm.len() as u8];
    out.extend(bpm);
    out.extend([0x12, beat.len() as u8]);
    out.extend(beat);
    out
}

pub fn write(lib: &Library, path: &Path) -> Result<Written, String> {
    sqlite::change(path, |db| write_into(db, lib))
}

fn write_into(db: &Transaction, lib: &Library) -> rusqlite::Result<Written> {
    let mut have: HashMap<String, (i64, f64)> = HashMap::new();
    {
        let mut q = db.prepare(
            "SELECT l.id, t.location, IFNULL(l.samplerate, 0) FROM library l
             JOIN track_locations t ON t.id = l.location WHERE l.mixxx_deleted = 0",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let rate: f64 = r.get(2)?;
            have.insert(
                crate::path_key(Path::new(&r.get::<_, String>(1)?)),
                (r.get(0)?, if rate > 0.0 { rate } else { 44_100.0 }),
            );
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
        let samples = |s: f64| (s.max(0.0) * rate).round() * 2.0;
        db.execute("DELETE FROM cues WHERE track_id = ?1 AND type IN (?2, ?3)", params![id, HOT_CUE, LOOP])?;
        for m in &t.marks {
            let (kind, length) = match (m.end, m.pad) {
                (Some(end), _) => (LOOP, samples(end) - samples(m.start)),
                (None, Some(_)) => (HOT_CUE, 0.0),
                (None, None) => {
                    db.execute("DELETE FROM cues WHERE track_id = ?1 AND type = ?2", params![id, MAIN_CUE])?;
                    (MAIN_CUE, 0.0)
                }
            };
            db.execute(
                "INSERT INTO cues (track_id, type, position, length, hotcue, label, color) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    kind,
                    samples(m.start),
                    length,
                    m.pad.map_or(-1, i64::from),
                    m.name,
                    m.colour.map_or(0xff_0000, i64::from)
                ],
            )?;
        }
        db.execute(
            "UPDATE library SET rating = ?2, color = ?3, key = IFNULL(?4, key), bpm = IFNULL(?5, bpm),
             beats = IFNULL(?6, beats), beats_version = IFNULL(?7, beats_version) WHERE id = ?1",
            params![
                id,
                i64::from(t.rating.min(5)),
                t.colour.map(i64::from),
                t.key.map(Key::name),
                (t.bpm > 0.0).then_some(t.bpm),
                t.grid.map(|g| grid_blob(g, rate)),
                t.grid.map(|_| GRID),
            ],
        )?;
        out.tracks += 1;
    }
    for l in &lib.lists {
        let name = l.full_name();
        let old: Option<i64> = db
            .query_row("SELECT id FROM Playlists WHERE name = ?1 AND hidden = 0", [&name], |r| r.get(0))
            .optional()?;
        let list = match old {
            Some(id) => {
                db.execute("DELETE FROM PlaylistTracks WHERE playlist_id = ?1", [id])?;
                id
            }
            None => {
                db.execute(
                    "INSERT INTO Playlists (name, position, hidden, date_created, date_modified, locked)
                     VALUES (?1, (SELECT IFNULL(MAX(position), 0) + 1 FROM Playlists), 0,
                     datetime('now'), datetime('now'), 0)",
                    [&name],
                )?;
                db.last_insert_rowid()
            }
        };
        for (n, (id, _)) in l.tracks.iter().filter_map(|&t| ids[t]).enumerate() {
            db.execute(
                "INSERT INTO PlaylistTracks (playlist_id, track_id, position, pl_datetime_added)
                 VALUES (?1, ?2, ?3, datetime('now'))",
                params![list, id, n as i64 + 1],
            )?;
        }
        out.lists += 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Track;

    /// The tables and columns of Mixxx's database read and written here.
    const SCHEMA: &str = "
        CREATE TABLE track_locations (id INTEGER PRIMARY KEY AUTOINCREMENT, location VARCHAR(512) UNIQUE);
        CREATE TABLE library (id INTEGER PRIMARY KEY AUTOINCREMENT, artist TEXT, title TEXT, album TEXT,
            genre TEXT, location INTEGER, duration FLOAT, bpm FLOAT, key TEXT, rating INTEGER, color INTEGER,
            samplerate INTEGER, beats BLOB, beats_version TEXT, mixxx_deleted INTEGER DEFAULT 0);
        CREATE TABLE cues (id INTEGER PRIMARY KEY AUTOINCREMENT, track_id INTEGER, type INTEGER, position INTEGER,
            length INTEGER, hotcue INTEGER, label TEXT, color INTEGER);
        CREATE TABLE Playlists (id INTEGER PRIMARY KEY, name TEXT, position INTEGER, hidden INTEGER DEFAULT 0,
            date_created DATETIME, date_modified DATETIME, locked INTEGER DEFAULT 0);
        CREATE TABLE PlaylistTracks (id INTEGER PRIMARY KEY, playlist_id INTEGER, track_id INTEGER, position INTEGER,
            pl_datetime_added TEXT);
        CREATE TABLE crates (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT);
        CREATE TABLE crate_tracks (crate_id INTEGER, track_id INTEGER);";

    #[test]
    fn round_trips_the_tracks_mixxx_has() {
        let dir = std::env::temp_dir().join("sugar-interop-mixxx");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("mixxxdb.sqlite");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO track_locations (id, location) VALUES (1, '/m/Daft & Co/Around ö.mp3'), (2, '/m/b.flac');
             INSERT INTO library (id, location, title, artist, album, genre, duration, samplerate)
               VALUES (10, 1, 'Around <the> World', 'Daft & Co', 'Home', 'House', 241, 44100),
                      (11, 2, 'B', 'Someone', '', '', 90, 48000);
             INSERT INTO cues (track_id, type, position, length, hotcue) VALUES (10, 6, 4410, 0, -1);
             INSERT INTO crates (id, name) VALUES (1, 'Digging');
             INSERT INTO crate_tracks VALUES (1, 11);",
        )
        .unwrap();
        drop(c);
        let mut lib = crate::tests::sample(Path::new("/m"));
        lib.tracks.push(Track { path: "/m/new.mp3".into(), ..Track::default() });
        let w = write(&lib, &db).unwrap();
        assert_eq!((w.tracks, w.missing, w.lists), (2, 1, 2));
        let back = read(&db).unwrap();
        lib.tracks.pop();
        // The main cue comes first and has no colour; folders are in the list's name.
        let a = &mut lib.tracks[0];
        let main = a.marks.pop().unwrap();
        a.marks.insert(0, main);
        a.marks[2].colour = Some(0xff0000);
        lib.lists[1] = List { folders: Vec::new(), name: "Gigs / 2026 / Friday".into(), tracks: vec![0] };
        lib.lists.push(List { folders: Vec::new(), name: "Digging".into(), tracks: vec![1] });
        assert_eq!(back, lib);
        // The intro Mixxx had stays.
        let c = rusqlite::Connection::open(&db).unwrap();
        assert_eq!(c.query_row("SELECT COUNT(*) FROM cues WHERE type = 6", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
