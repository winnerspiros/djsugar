//! Just enough of the zip format for controller packages: entries stored or deflated, read within limits, and
//! written stored. A file from anywhere is untrusted: sizes are capped, names that climb out of the package or name
//! an absolute place are refused, and every entry's checksum is checked.

/// The most entries a package may hold.
const MAX_ENTRIES: usize = 4096;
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

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| CRC[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8))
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
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let size = u32::try_from(data.len()).map_err(|_| format!("{name} is over 4 GB"))?;
        let at = u32::try_from(out.len()).map_err(|_| "the package is over 4 GB".to_string())?;
        let (crc, n) = (crc32(data), u16::try_from(name.len()).map_err(|_| format!("{name}: name too long"))?);
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        for v in [20u16, 0x0800, 0, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, size, size] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [n, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        for v in [20u16, 20, 0x0800, 0, 0, 0] {
            dir.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, size, size] {
            dir.extend_from_slice(&v.to_le_bytes());
        }
        for v in [n, 0, 0, 0, 0] {
            dir.extend_from_slice(&v.to_le_bytes());
        }
        dir.extend_from_slice(&0u32.to_le_bytes());
        dir.extend_from_slice(&at.to_le_bytes());
        dir.extend_from_slice(name.as_bytes());
    }
    let count = u16::try_from(files.len()).map_err(|_| "too many files".to_string())?;
    let start = out.len() as u32;
    out.extend_from_slice(&dir);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    for v in [0u16, 0, count, count] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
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
