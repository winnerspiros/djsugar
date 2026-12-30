//! The zip files the app's own formats are: read with every size, name and count checked before a byte is
//! unpacked, and written stored or deflated.

/// How much one archive may hold.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub entries: usize,
    /// Unpacked bytes of one entry, and of all together.
    pub file: u64,
    pub total: u64,
}

/// A skin: small pictures and a text file.
pub const SKIN: Limits = Limits { entries: 256, file: 24 << 20, total: 64 << 20 };
/// A pack: its items, each a whole file of its own format.
pub const PACK: Limits = Limits { entries: 512, file: 256 << 20, total: 512 << 20 };

/// One file in an archive, as its central directory names it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    deflated: bool,
    packed: usize,
    pub size: u64,
    crc: u32,
    /// Where its local header is.
    local: usize,
}

fn u16_at(b: &[u8], at: usize) -> Result<usize, String> {
    let s = b.get(at..at.checked_add(2).ok_or("cut short")?).ok_or("cut short")?;
    Ok(usize::from(u16::from_le_bytes([s[0], s[1]])))
}

fn u32_at(b: &[u8], at: usize) -> Result<usize, String> {
    let s = b.get(at..at.checked_add(4).ok_or("cut short")?).ok_or("cut short")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

/// Whether `name` is a plain relative path inside the archive: no way out of it, no drive, no odd letters.
pub fn safe_name(name: &str) -> bool {
    let plain = |part: &str| !part.is_empty() && part != "." && part != ".." && part.len() <= 128;
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('/')
        && !name.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        && name.trim_end_matches('/').split('/').all(plain)
}

/// The archive's files (folders left out), refused whole when any entry is unsafe or the sizes pass `lim`.
pub fn list(zip: &[u8], lim: &Limits) -> Result<Vec<Entry>, String> {
    const END: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
    let from = zip.len().saturating_sub(22 + 65535);
    let end = (from..zip.len().saturating_sub(21)).rev().find(|&i| zip[i..i + 4] == END).ok_or("not a zip file")?;
    let (disk, count, at) = (u16_at(zip, end + 4)?, u16_at(zip, end + 10)?, u32_at(zip, end + 16)?);
    if disk != 0 || count != u16_at(zip, end + 8)? {
        return Err("a zip split over several files".into());
    }
    if count > lim.entries {
        return Err(format!("more than {} files inside", lim.entries));
    }
    let (mut out, mut at, mut total) = (Vec::with_capacity(count), at, 0u64);
    for _ in 0..count {
        if zip.get(at..at + 4) != Some(&[0x50, 0x4b, 0x01, 0x02][..]) {
            return Err("a broken zip directory".into());
        }
        let (made_by, flags, method) = (u16_at(zip, at + 4)?, u16_at(zip, at + 8)?, u16_at(zip, at + 10)?);
        let (crc, packed, size) = (u32_at(zip, at + 16)? as u32, u32_at(zip, at + 20)?, u32_at(zip, at + 24)?);
        let (name_len, more) = (u16_at(zip, at + 28)?, u16_at(zip, at + 30)? + u16_at(zip, at + 32)?);
        let (outer, local) = (u32_at(zip, at + 38)?, u32_at(zip, at + 42)?);
        let raw = zip.get(at + 46..at + 46 + name_len).ok_or("cut short")?;
        let name = std::str::from_utf8(raw).map_err(|_| "a file name that is not text")?.to_owned();
        at += 46 + name_len + more;
        if !safe_name(&name) {
            return Err(format!("an unsafe file name inside: {}", name.escape_debug()));
        }
        // Unix links are kept in the top bits of the outer attributes by archivers that write a Unix host.
        if made_by >> 8 == 3 && (outer >> 16) & 0o170000 == 0o120000 {
            return Err(format!("a link inside: {name}"));
        }
        if flags & 1 != 0 {
            return Err("a locked zip".into());
        }
        if packed == 0xffff_ffff || size == 0xffff_ffff {
            return Err("a zip over 4 GB".into());
        }
        if name.ends_with('/') {
            continue;
        }
        if method != 0 && method != 8 {
            return Err(format!("{name} is packed a way this app does not read"));
        }
        if out.iter().any(|e: &Entry| e.name.eq_ignore_ascii_case(&name)) {
            return Err(format!("{name} is in twice"));
        }
        let size = size as u64;
        total += size;
        if size > lim.file || total > lim.total {
            return Err(format!("{name} unpacks too big"));
        }
        if packed > zip.len() || (method == 0 && packed as u64 != size) {
            return Err(format!("{name} has wrong sizes"));
        }
        out.push(Entry { name, deflated: method == 8, packed, size, crc, local });
    }
    Ok(out)
}

/// The entry's bytes, unpacked no further than it said it holds, and checked against its sum.
pub fn read(zip: &[u8], e: &Entry) -> Result<Vec<u8>, String> {
    if zip.get(e.local..e.local + 4) != Some(&[0x50, 0x4b, 0x03, 0x04][..]) {
        return Err(format!("{} is not where the directory says", e.name));
    }
    let start = e.local + 30 + u16_at(zip, e.local + 26)? + u16_at(zip, e.local + 28)?;
    let raw = zip.get(start..start.checked_add(e.packed).ok_or("cut short")?).ok_or("cut short")?;
    let size = usize::try_from(e.size).map_err(|_| "too big")?;
    let bytes = if e.deflated {
        miniz_oxide::inflate::decompress_to_vec_with_limit(raw, size).map_err(|_| format!("{} is broken", e.name))?
    } else {
        raw.to_vec()
    };
    if bytes.len() != size || crc32(&bytes) != e.crc {
        return Err(format!("{} is broken", e.name));
    }
    Ok(bytes)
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

pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| CRC[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8))
}

/// An archive of `files`, each deflated when that makes it smaller; names in UTF-8.
pub fn write(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let squeezed = miniz_oxide::deflate::compress_to_vec(data, 8);
        let (method, body) = if squeezed.len() < data.len() { (8u16, &squeezed[..]) } else { (0, &data[..]) };
        let (crc, at) = (crc32(data), out.len() as u32);
        let head = |sig: u32, central: bool| {
            let mut h = sig.to_le_bytes().to_vec();
            if central {
                h.extend_from_slice(&20u16.to_le_bytes());
            }
            for v in [20u16, 0x0800, method, 0, 0x21] {
                h.extend_from_slice(&v.to_le_bytes());
            }
            for v in [crc, body.len() as u32, data.len() as u32] {
                h.extend_from_slice(&v.to_le_bytes());
            }
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&[0, 0]);
            if central {
                h.extend_from_slice(&[0; 6]);
                h.extend_from_slice(&0o100644u32.wrapping_shl(16).to_le_bytes());
                h.extend_from_slice(&at.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend(head(0x0403_4b50, false));
        out.extend_from_slice(body);
        dir.extend(head(0x0201_4b50, true));
    }
    let (at, n) = (out.len() as u32, files.len() as u16);
    out.extend(dir.iter());
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    for v in [0u16, 0, n, n] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
    out.extend_from_slice(&at.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(zip: &[u8], lim: &Limits) -> Result<Vec<(String, Vec<u8>)>, String> {
        list(zip, lim)?.into_iter().map(|e| Ok((e.name.clone(), read(zip, &e)?))).collect()
    }

    fn noise(seed: u64, n: usize) -> Vec<u8> {
        let mut x = seed | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let big = vec![b'a'; 5000];
        let zip = write(&[("skin.txt", b"name = x"), ("a/b.png", &big)]);
        let got = files(&zip, &SKIN).unwrap();
        assert_eq!(got, vec![("skin.txt".to_owned(), b"name = x".to_vec()), ("a/b.png".to_owned(), big)]);
    }

    #[test]
    fn the_sum_is_the_standard_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn names_that_leave_the_archive_are_refused() {
        for bad in ["../x", "a/../../x", "/etc/x", "c:/x", "a\\b", "a//b", "", "./x", "a\u{0}b"] {
            assert!(!safe_name(bad), "{bad:?}");
            assert!(list(&write(&[(bad, b"x")]), &SKIN).is_err(), "{bad:?}");
        }
        assert!(safe_name("images/deck a.png"));
    }

    #[test]
    fn a_link_inside_is_refused() {
        let mut zip = write(&[("x", b"target")]);
        let dir = zip.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap();
        zip[dir + 5] = 3;
        zip[dir + 38..dir + 42].copy_from_slice(&(0o120777u32 << 16).to_le_bytes());
        assert!(list(&zip, &SKIN).unwrap_err().contains("link"));
    }

    #[test]
    fn a_zip_bomb_is_stopped_before_it_unpacks() {
        let zeros = vec![0u8; 30 << 20];
        let zip = write(&[("bomb", &zeros)]);
        assert!(zip.len() < 1 << 20);
        assert!(list(&zip, &SKIN).is_err());
        let small = Limits { entries: 4, file: 100, total: 100 };
        assert!(list(&write(&[("a", &[1; 60]), ("b", &[1; 60])]), &small).is_err());
    }

    #[test]
    fn a_size_that_lies_never_unpacks_further() {
        let zeros = vec![0u8; 1 << 20];
        let mut zip = write(&[("x", &zeros)]);
        let dir = zip.windows(4).position(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap();
        zip[dir + 24..dir + 28].copy_from_slice(&1000u32.to_le_bytes());
        let e = list(&zip, &SKIN).unwrap();
        assert!(read(&zip, &e[0]).is_err());
    }

    #[test]
    fn too_many_files_are_refused() {
        let names: Vec<String> = (0..300).map(|i| format!("f{i}")).collect();
        let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        assert!(list(&write(&files), &SKIN).unwrap_err().contains("more than"));
    }

    #[test]
    fn random_and_mangled_bytes_never_panic() {
        let good = write(&[("skin.txt", b"name = x\n[dj]\naccent = #f00"), ("p.png", &[7; 300])]);
        for seed in 0..3000u64 {
            let mut z = if seed % 3 == 0 { noise(seed, (seed % 700) as usize) } else { good.clone() };
            let flips = noise(seed * 31 + 7, 8);
            for k in 0..(seed % 6) as usize {
                let at = (usize::from(flips[k]) * 7919 + seed as usize) % z.len().max(1);
                if let Some(b) = z.get_mut(at) {
                    *b ^= flips[(k + 1) % 8] | 1;
                }
            }
            if seed % 5 == 0 {
                z.truncate((seed as usize * 13) % (z.len() + 1));
            }
            if let Ok(entries) = list(&z, &SKIN) {
                for e in &entries {
                    let _ = read(&z, e);
                }
            }
        }
    }
}
