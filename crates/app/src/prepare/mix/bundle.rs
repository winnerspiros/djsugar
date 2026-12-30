//! A mix as one portable file: a ZIP (stored, no compression) holding the project, each song's map, and the
//! audio of the songs on this device; opened on another, it points the mix at the audio it brought.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use djsugar_engine::songmap::{self, SongMap};

use super::check::Songs;
use super::{Clip, Mix};

/// The extension a bundle is written with.
pub const BUNDLE: &str = "sugarmixpack";
const PROJECT: &str = "project.sugarmix";
/// Each song by its number: `number, path as it was, file in the bundle or empty`.
const SONGS: &str = "songs.txt";

const fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static CRC: [u32; 256] = crc_table();

pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| CRC[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8))
}

/// A ZIP written entry by entry, stored as it is.
struct Zip<W: Write> {
    out: W,
    at: u64,
    dir: Vec<u8>,
    count: u16,
}

impl<W: Write> Zip<W> {
    fn add(&mut self, name: &str, data: &[u8]) -> Result<(), String> {
        let size = u32::try_from(data.len()).map_err(|_| format!("{name} is over 4 GB"))?;
        let at = u32::try_from(self.at).map_err(|_| "the bundle is over 4 GB".to_string())?;
        let crc = crc32(data);
        let n = name.len() as u16;
        let mut head = Vec::with_capacity(30 + name.len());
        // Version 2.0, names in UTF-8, stored.
        head.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        for v in [20u16, 0x0800, 0, 0, 0] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, size, size] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        head.extend_from_slice(&n.to_le_bytes());
        head.extend_from_slice(&0u16.to_le_bytes());
        head.extend_from_slice(name.as_bytes());
        self.out.write_all(&head).and_then(|()| self.out.write_all(data)).map_err(|e| e.to_string())?;
        self.at += (head.len() + data.len()) as u64;
        self.dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        for v in [20u16, 20, 0x0800, 0, 0, 0] {
            self.dir.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, size, size] {
            self.dir.extend_from_slice(&v.to_le_bytes());
        }
        for v in [n, 0, 0, 0, 0] {
            self.dir.extend_from_slice(&v.to_le_bytes());
        }
        self.dir.extend_from_slice(&0u32.to_le_bytes());
        self.dir.extend_from_slice(&at.to_le_bytes());
        self.dir.extend_from_slice(name.as_bytes());
        self.count = self.count.checked_add(1).ok_or("too many files for one bundle")?;
        Ok(())
    }

    fn finish(mut self) -> Result<W, String> {
        let at = u32::try_from(self.at).map_err(|_| "the bundle is over 4 GB".to_string())?;
        let mut end = Vec::new();
        end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        for v in [0u16, 0, self.count, self.count] {
            end.extend_from_slice(&v.to_le_bytes());
        }
        end.extend_from_slice(&(self.dir.len() as u32).to_le_bytes());
        end.extend_from_slice(&at.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        self.out.write_all(&self.dir).and_then(|()| self.out.write_all(&end)).map_err(|e| e.to_string())?;
        Ok(self.out)
    }
}

fn u16_at(b: &[u8], k: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(k..k + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], k: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(k..k + 4)?.try_into().ok()?))
}

/// The entries of a stored ZIP: each name with where its data starts and its length.
fn entries(f: &mut (impl Read + Seek)) -> Result<Vec<(String, u64, u64)>, String> {
    let bad = || "not a bundle (or one compressed by another app)".to_string();
    let len = f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    let tail = len.min(22 + 65_535);
    let mut end = vec![0u8; tail as usize];
    f.seek(SeekFrom::Start(len - tail)).and_then(|_| f.read_exact(&mut end)).map_err(|e| e.to_string())?;
    let e = (0..end.len().saturating_sub(21)).rev().find(|&k| u32_at(&end, k) == Some(0x0605_4b50)).ok_or_else(bad)?;
    let (count, size, at) = (
        u16_at(&end, e + 10).ok_or_else(bad)?,
        u32_at(&end, e + 12).ok_or_else(bad)?,
        u32_at(&end, e + 16).ok_or_else(bad)?,
    );
    let mut dir = vec![0u8; size as usize];
    f.seek(SeekFrom::Start(u64::from(at))).and_then(|_| f.read_exact(&mut dir)).map_err(|_| bad())?;
    let mut out = Vec::new();
    let mut k = 0;
    for _ in 0..count {
        if u32_at(&dir, k) != Some(0x0201_4b50) {
            return Err(bad());
        }
        let method = u16_at(&dir, k + 10).ok_or_else(bad)?;
        let size = u32_at(&dir, k + 20).ok_or_else(bad)?;
        let (n, extra, note) = (u16_at(&dir, k + 28), u16_at(&dir, k + 30), u16_at(&dir, k + 32));
        let (n, extra, note) =
            (n.ok_or_else(bad)? as usize, extra.ok_or_else(bad)? as usize, note.ok_or_else(bad)? as usize);
        let local = u32_at(&dir, k + 42).ok_or_else(bad)?;
        let name = String::from_utf8_lossy(dir.get(k + 46..k + 46 + n).ok_or_else(bad)?).to_string();
        if method != 0 {
            return Err(format!("{name} is compressed; only stored bundles open"));
        }
        let mut head = [0u8; 30];
        f.seek(SeekFrom::Start(u64::from(local))).and_then(|_| f.read_exact(&mut head)).map_err(|_| bad())?;
        let skip =
            30 + usize::from(u16_at(&head, 26).ok_or_else(bad)?) + usize::from(u16_at(&head, 28).ok_or_else(bad)?);
        out.push((name, u64::from(local) + skip as u64, u64::from(size)));
        k += 46 + n + extra + note;
    }
    Ok(out)
}

/// A name safe to put under `dir`: no way up or out of it.
fn safe(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['/', '\\'])
        && !name.contains(':')
        && name.split(['/', '\\']).all(|p| p != ".." && !p.is_empty())
}

fn file_name(path: &str) -> String {
    let name = Path::new(path).file_name().map_or("song".into(), |n| n.to_string_lossy().to_string());
    name.chars().map(|c| if c.is_alphanumeric() || " .-_()".contains(c) { c } else { '_' }).collect()
}

/// Writes `mix` as a bundle at `path`: its project, every song's map, and the audio of each song whose file is on
/// this device; its size in bytes.
pub fn write(mix: &Mix, songs: &dyn Songs, path: &Path) -> Result<u64, String> {
    let mut paths: Vec<String> = Vec::new();
    for l in &mix.lanes {
        for c in &l.clips {
            if let Clip::Song(s) = c
                && !paths.contains(&s.path)
            {
                paths.push(s.path.clone());
            }
        }
    }
    let tmp = path.with_extension("part");
    let file = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut zip = Zip { out: std::io::BufWriter::new(file), at: 0, dir: Vec::new(), count: 0 };
    let mut list = String::new();
    let result = (|| {
        for (k, p) in paths.iter().enumerate() {
            let local = Path::new(p).is_file();
            let inside = if local { format!("audio/{k}-{}", file_name(p)) } else { String::new() };
            if local {
                let data = std::fs::read(p).map_err(|e| format!("{p}: {e}"))?;
                zip.add(&inside, &data)?;
            }
            if let Some(m) = songs.map(p) {
                zip.add(&format!("maps/{k}.txt"), songmap::write(&m).as_bytes())?;
            }
            list += &format!("{k}\t{}\t{inside}\n", super::clean(p));
        }
        zip.add(SONGS, list.as_bytes())?;
        zip.add(PROJECT, super::write(std::slice::from_ref(mix)).as_bytes())?;
        let mut out = zip.finish()?;
        out.flush().map_err(|e| e.to_string())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::metadata(path).map(|m| m.len()).map_err(|e| e.to_string())
}

/// A bundle opened: its mix pointed at the audio it brought, and each song's map by its new path.
#[derive(Debug)]
pub struct Opened {
    pub mix: Mix,
    pub maps: Vec<(PathBuf, SongMap)>,
    /// Songs it did not bring (streamed, or not on the device that made it), as they were named.
    pub missing: Vec<String>,
}

/// Opens the bundle at `path`, putting its audio under `dir`.
pub fn read(path: &Path, dir: &Path) -> Result<Opened, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let all = entries(&mut f)?;
    let mut get = |name: &str| -> Result<Option<Vec<u8>>, String> {
        let Some(&(_, at, len)) = all.iter().find(|e| e.0 == name) else { return Ok(None) };
        let mut data = vec![0u8; usize::try_from(len).map_err(|e| e.to_string())?];
        f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut data)).map_err(|e| e.to_string())?;
        Ok(Some(data))
    };
    let text = get(PROJECT)?.ok_or("the bundle holds no project")?;
    let mut mix =
        super::read(&String::from_utf8_lossy(&text)).into_iter().next().ok_or("the bundle's project holds no mix")?;
    let list = String::from_utf8_lossy(&get(SONGS)?.unwrap_or_default()).to_string();
    let mut maps = Vec::new();
    let mut missing = Vec::new();
    let mut moved: Vec<(String, String)> = Vec::new();
    for l in list.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let [k, was, inside] = f[..] else { continue };
        let now = if inside.is_empty() || !safe(inside) {
            missing.push(was.to_string());
            was.to_string()
        } else {
            let data = get(inside)?.ok_or_else(|| format!("the bundle lost {inside}"))?;
            let to = dir.join(inside);
            if let Some(p) = to.parent() {
                std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
            }
            std::fs::write(&to, data).map_err(|e| format!("{}: {e}", to.display()))?;
            to.to_string_lossy().to_string()
        };
        if let Some(m) = get(&format!("maps/{k}.txt"))?.and_then(|t| songmap::read(&String::from_utf8_lossy(&t))) {
            maps.push((PathBuf::from(&now), m));
        }
        moved.push((was.to_string(), now));
    }
    for l in &mut mix.lanes {
        for c in &mut l.clips {
            if let Clip::Song(s) = c
                && let Some((_, now)) = moved.iter().find(|(was, _)| *was == s.path)
            {
                s.path = now.clone();
            }
        }
    }
    Ok(Opened { mix, maps, missing })
}

/// Keeps an opened bundle's maps beside the app's own, so its songs need no mapping again.
pub fn keep_maps(o: &Opened) {
    for (p, m) in &o.maps {
        songmap::keep(p, m);
    }
}
