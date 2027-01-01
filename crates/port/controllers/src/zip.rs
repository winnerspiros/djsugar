//! Just enough of the zip format for controller packages and projects kept with their sounds: entries stored or
//! deflated, read within limits, and written stored. A file from anywhere is untrusted: sizes are capped, names that
//! climb out of the package or name an absolute place are refused, and every entry's checksum is checked.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// The most entries a package may hold.
pub const MAX_ENTRIES: usize = 4096;
/// The most one entry, and all of them together, may unpack to.
const MAX_ENTRY: usize = 32 << 20;
const MAX_TOTAL: usize = 64 << 20;

fn u16_at(b: &[u8], at: usize) -> Result<usize, String> {
    let s = b.get(at..at + 2).ok_or("the zip is cut short")?;
    Ok(usize::from(u16::from_le_bytes([s[0], s[1]])))
}

fn u32_at(b: &[u8], at: usize) -> Result<usize, String> {
    let s = b.get(at..at + 4).ok_or("the zip is cut short")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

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

/// `crc` (not yet flipped) taken on over `data`.
fn crc_on(crc: u32, data: &[u8]) -> u32 {
    data.iter().fold(crc, |c, &b| CRC[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8))
}

fn crc32(data: &[u8]) -> u32 {
    !crc_on(!0, data)
}

/// Whether `name` stays inside the package: relative, no `..`, no drive or backslash.
pub fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains(['\\', ':', '\0'])
        && name.split('/').all(|part| part != ".." && part != ".")
}

/// Whether `bytes` look like a zip at all.
pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x50, 0x4b, 0x03, 0x04]) || bytes.starts_with(&[0x50, 0x4b, 0x05, 0x06])
}

/// Every file in the zip, by its name inside it; folders are left out.
pub fn read(zip: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let tail = zip.len().saturating_sub(22 + 65535);
    let end = (tail..zip.len().saturating_sub(21))
        .rev()
        .find(|&i| zip[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or("not a zip")?;
    let count = u16_at(zip, end + 10)?;
    if count > MAX_ENTRIES {
        return Err(format!("{count} files in it, more than {MAX_ENTRIES}"));
    }
    let mut at = u32_at(zip, end + 16)?;
    let (mut out, mut total) = (Vec::new(), 0usize);
    for _ in 0..count {
        if zip.get(at..at + 4) != Some(&[0x50, 0x4b, 0x01, 0x02][..]) {
            return Err("its list of files is broken".into());
        }
        let (flags, method) = (u16_at(zip, at + 8)?, u16_at(zip, at + 10)?);
        let (crc, packed, size) = (u32_at(zip, at + 16)?, u32_at(zip, at + 20)?, u32_at(zip, at + 24)?);
        let name_len = u16_at(zip, at + 28)?;
        let skip = name_len + u16_at(zip, at + 30)? + u16_at(zip, at + 32)?;
        let local = u32_at(zip, at + 42)?;
        let name = std::str::from_utf8(zip.get(at + 46..at + 46 + name_len).ok_or("the zip is cut short")?)
            .map_err(|_| "a file name in it is not text")?
            .to_owned();
        at += 46 + skip;
        if name.ends_with('/') {
            continue;
        }
        if !safe_name(&name) {
            return Err(format!("{name} would land outside the package"));
        }
        if flags & 1 != 0 {
            return Err(format!("{name} is encrypted"));
        }
        if size > MAX_ENTRY || total + size > MAX_TOTAL {
            return Err(format!("{name} unpacks too big"));
        }
        let data = local + 30 + u16_at(zip, local + 26)? + u16_at(zip, local + 28)?;
        let raw = zip.get(data..data + packed).ok_or("the zip is cut short")?;
        let bytes = match method {
            0 => raw.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, MAX_ENTRY)
                .map_err(|_| format!("{name} does not unpack"))?,
            m => return Err(format!("{name} is packed a way this does not read ({m})")),
        };
        if bytes.len() != size || crc32(&bytes) != crc as u32 {
            return Err(format!("{name} is damaged"));
        }
        total += size;
        out.push((name, bytes));
    }
    Ok(out)
}

/// A zip of `files`, stored as they are, names in UTF-8.
pub fn write(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut w = Writer::new(Vec::new());
    for (name, data) in files {
        w.add(name, &mut std::io::Cursor::new(data))?;
    }
    w.finish()
}

/// Writes a zip entry by entry, stored as they are, so its files need not all be held at once.
pub struct Writer<W: Write> {
    out: W,
    at: u64,
    dir: Vec<u8>,
    count: usize,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W) -> Self {
        Writer { out, at: 0, dir: Vec::new(), count: 0 }
    }

    /// Adds everything `from` holds as `name`: read once for its checksum, then again to copy it.
    pub fn add(&mut self, name: &str, from: &mut (impl Read + Seek)) -> Result<(), String> {
        let bad = |e: std::io::Error| format!("{name}: {e}");
        let mut block = vec![0u8; 1 << 16];
        let (mut crc, mut size) = (!0u32, 0u64);
        loop {
            let n = from.read(&mut block).map_err(bad)?;
            if n == 0 {
                break;
            }
            crc = crc_on(crc, &block[..n]);
            size += n as u64;
        }
        from.rewind().map_err(bad)?;
        let (crc, size) = (!crc, u32::try_from(size).map_err(|_| format!("{name} is over 4 GB"))?);
        let at = u32::try_from(self.at).map_err(|_| "the package is over 4 GB".to_string())?;
        let n = u16::try_from(name.len()).map_err(|_| format!("{name}: name too long"))?;
        let mut head = 0x0403_4b50u32.to_le_bytes().to_vec();
        [20u16, 0x0800, 0, 0, 0].iter().for_each(|v| head.extend_from_slice(&v.to_le_bytes()));
        [crc, size, size].iter().for_each(|v| head.extend_from_slice(&v.to_le_bytes()));
        [n, 0].iter().for_each(|v| head.extend_from_slice(&v.to_le_bytes()));
        head.extend_from_slice(name.as_bytes());
        self.out.write_all(&head).map_err(bad)?;
        let copied = std::io::copy(&mut from.take(u64::from(size)), &mut self.out).map_err(bad)?;
        if copied != u64::from(size) {
            return Err(format!("{name} changed while it was read"));
        }
        self.at += head.len() as u64 + copied;
        self.dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        [20u16, 20, 0x0800, 0, 0, 0].iter().for_each(|v| self.dir.extend_from_slice(&v.to_le_bytes()));
        [crc, size, size].iter().for_each(|v| self.dir.extend_from_slice(&v.to_le_bytes()));
        [n, 0, 0, 0, 0].iter().for_each(|v| self.dir.extend_from_slice(&v.to_le_bytes()));
        self.dir.extend_from_slice(&0u32.to_le_bytes());
        self.dir.extend_from_slice(&at.to_le_bytes());
        self.dir.extend_from_slice(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    /// Ends the zip with its list of files; what it was written to.
    pub fn finish(mut self) -> Result<W, String> {
        let count = u16::try_from(self.count).map_err(|_| "too many files".to_string())?;
        let start = u32::try_from(self.at).map_err(|_| "the package is over 4 GB".to_string())?;
        let mut end = std::mem::take(&mut self.dir);
        let size = end.len() as u32;
        end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        [0u16, 0, count, count].iter().for_each(|v| end.extend_from_slice(&v.to_le_bytes()));
        [size, start].iter().for_each(|v| end.extend_from_slice(&v.to_le_bytes()));
        end.extend_from_slice(&0u16.to_le_bytes());
        self.out.write_all(&end).map_err(|e| e.to_string())?;
        Ok(self.out)
    }
}

/// Unpacks the zip at `path` into the folder `into`, a file at a time, `most` bytes at most; the names unpacked.
pub fn unpack(path: &Path, into: &Path, most: u64) -> Result<Vec<String>, String> {
    let err = |e: std::io::Error| e.to_string();
    let mut f = std::fs::File::open(path).map_err(err)?;
    let len = f.metadata().map_err(err)?.len();
    let mut take = |at: u64, n: usize| -> Result<Vec<u8>, String> {
        if at.checked_add(n as u64).is_none_or(|end| end > len) {
            return Err("the zip is cut short".into());
        }
        let mut b = vec![0; n];
        f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut b)).map_err(err)?;
        Ok(b)
    };
    let tail = len.min(22 + 65_535) as usize;
    let last = take(len - tail as u64, tail)?;
    let end = (0..last.len().saturating_sub(21))
        .rev()
        .find(|&i| last[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or("not a zip")?;
    let (count, size) = (u16_at(&last, end + 10)?, u32_at(&last, end + 12)?);
    if count > MAX_ENTRIES {
        return Err(format!("{count} files in it, more than {MAX_ENTRIES}"));
    }
    let list = take(u32_at(&last, end + 16)? as u64, size)?;
    let (mut at, mut total, mut out) = (0, 0u64, Vec::new());
    for _ in 0..count {
        if list.get(at..at + 4) != Some(&[0x50, 0x4b, 0x01, 0x02][..]) {
            return Err("its list of files is broken".into());
        }
        let (flags, method) = (u16_at(&list, at + 8)?, u16_at(&list, at + 10)?);
        let (crc, packed, size) = (u32_at(&list, at + 16)?, u32_at(&list, at + 20)?, u32_at(&list, at + 24)?);
        let name_len = u16_at(&list, at + 28)?;
        let local = u32_at(&list, at + 42)? as u64;
        let name = std::str::from_utf8(list.get(at + 46..at + 46 + name_len).ok_or("the zip is cut short")?)
            .map_err(|_| "a file name in it is not text")?
            .to_owned();
        at += 46 + name_len + u16_at(&list, at + 30)? + u16_at(&list, at + 32)?;
        if name.ends_with('/') {
            continue;
        }
        if !safe_name(&name) {
            return Err(format!("{name} would land outside the package"));
        }
        total += size as u64;
        if flags & 1 != 0 || total > most || packed as u64 > len {
            return Err(format!("{name} cannot be unpacked: encrypted or too big"));
        }
        let head = take(local, 30)?;
        let from = local + 30 + u16_at(&head, 26)? as u64 + u16_at(&head, 28)? as u64;
        let to = into.join(&name);
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d).map_err(err)?;
        }
        let mut file = std::io::BufWriter::new(std::fs::File::create(&to).map_err(err)?);
        let mut sum = !0u32;
        let mut wrote = 0u64;
        match method {
            0 => {
                while wrote < packed as u64 {
                    let b = take(from + wrote, (packed as u64 - wrote).min(1 << 16) as usize)?;
                    sum = crc_on(sum, &b);
                    file.write_all(&b).map_err(err)?;
                    wrote += b.len() as u64;
                }
            }
            8 => {
                let raw = take(from, packed)?;
                let b = miniz_oxide::inflate::decompress_to_vec_with_limit(&raw, size)
                    .map_err(|_| format!("{name} does not unpack"))?;
                sum = crc_on(sum, &b);
                file.write_all(&b).map_err(err)?;
                wrote = b.len() as u64;
            }
            m => return Err(format!("{name} is packed a way this does not read ({m})")),
        }
        file.flush().map_err(err)?;
        if !sum != crc as u32 || wrote != size as u64 {
            return Err(format!("{name} is damaged"));
        }
        out.push(name);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_written_read_back() {
        let files = vec![("a.txt".to_string(), b"hello".to_vec()), ("scripts/b.js".to_string(), vec![0; 1000])];
        assert_eq!(read(&write(&files).unwrap()).unwrap(), files);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: a fifth of a megabyte packed and unpacked, interpreted")]
    #[test]
    fn a_zip_unpacks_into_a_folder_and_stays_inside_it() {
        let dir = std::env::temp_dir().join(format!("djsugar-zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let files = vec![("a.txt".to_string(), b"hello".to_vec()), ("sounds/b.wav".to_string(), big)];
        let zip = dir.join("p.zip");
        std::fs::write(&zip, write(&files).unwrap()).unwrap();
        let into = dir.join("out");
        assert_eq!(unpack(&zip, &into, 1 << 20).unwrap(), ["a.txt", "sounds/b.wav"]);
        assert_eq!(std::fs::read(into.join("sounds/b.wav")).unwrap(), files[1].1);
        assert!(unpack(&zip, &into, 1000).is_err(), "over what is let in");
        std::fs::write(&zip, write(&[("../x".into(), Vec::new())]).unwrap()).unwrap();
        assert!(unpack(&zip, &into, 1 << 20).is_err() && !dir.join("x").exists());
        let whole = write(&files).unwrap();
        for cut in (0..200).chain(whole.len() - 200..whole.len()) {
            std::fs::write(&zip, &whole[..cut]).unwrap();
            assert!(unpack(&zip, &into, 1 << 20).is_err());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deflated_files_unpack() {
        let packed = miniz_oxide::deflate::compress_to_vec(b"hello hello hello", 6);
        let mut z = write(&[("a.txt".into(), packed.clone())]).unwrap();
        // Mark the one entry deflated, with the unpacked size and checksum, in both headers.
        let (size, crc) = ((17u32).to_le_bytes(), crc32(b"hello hello hello").to_le_bytes());
        let dir = z.len() - 22 - (46 + 5);
        for (head, method) in [(0, 8), (dir, 10)] {
            z[head + method] = 8;
            z[head + method + 6..head + method + 10].copy_from_slice(&crc);
            z[head + method + 14..head + method + 18].copy_from_slice(&size);
        }
        assert_eq!(read(&z).unwrap()[0].1, b"hello hello hello");
    }

    #[test]
    fn names_that_climb_out_or_are_absolute_are_refused() {
        for bad in ["../x.js", "a/../../x", "/etc/passwd", "C:\\x", "a\\b", "./x"] {
            let z = write(&[(bad.into(), b"x".to_vec())]).unwrap();
            assert!(read(&z).is_err(), "{bad}");
        }
        assert!(safe_name("scripts/flx4.js"));
    }

    #[test]
    fn damaged_or_foreign_bytes_are_refused_without_a_panic() {
        let mut z = write(&[("a.txt".into(), b"hello".to_vec())]).unwrap();
        z[30 + 5] ^= 1;
        assert!(read(&z).is_err());
        assert!(read(b"").is_err());
        assert!(read(&[0x50, 0x4b, 0x05, 0x06]).is_err());
        for cut in 0..z.len() {
            let _ = read(&z[..cut]);
        }
    }
}
