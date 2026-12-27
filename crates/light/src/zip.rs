//! Just enough of the zip format to read a fixture package: stored and deflated entries.

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?)))
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// The bytes of the entry called `name`, unpacked.
pub fn entry(zip: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut got = None;
    each(zip, |this| this == name, |_, data| got = Some(data));
    got
}

/// Unpacks every entry whose name `want` takes, handing each to `take`; stops at the first broken one.
pub fn each(zip: &[u8], want: impl Fn(&str) -> bool, mut take: impl FnMut(&str, Vec<u8>)) -> Option<()> {
    let tail = zip.len().saturating_sub(22 + 65535);
    let end = (tail..zip.len().saturating_sub(21)).rev().find(|&i| zip[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])?;
    let count = u16_at(zip, end + 10)?;
    let mut at = u32_at(zip, end + 16)?;
    for _ in 0..count {
        if zip.get(at..at + 4)? != [0x50, 0x4b, 0x01, 0x02] {
            return None;
        }
        let method = u16_at(zip, at + 10)?;
        let size = u32_at(zip, at + 20)?;
        let name_len = u16_at(zip, at + 28)?;
        let skip = name_len + u16_at(zip, at + 30)? + u16_at(zip, at + 32)?;
        let local = u32_at(zip, at + 42)?;
        let this = std::str::from_utf8(zip.get(at + 46..at + 46 + name_len)?).unwrap_or("");
        if want(this) {
            let data = local + 30 + u16_at(zip, local + 26)? + u16_at(zip, local + 28)?;
            let raw = zip.get(data..data + size)?;
            let bytes = match method {
                0 => Some(raw.to_vec()),
                8 => miniz_oxide::inflate::decompress_to_vec(raw).ok(),
                _ => None,
            };
            if let Some(b) = bytes {
                take(this, b);
            }
        }
        at += 46 + skip;
    }
    Some(())
}

#[cfg(test)]
pub(crate) fn stored(name: &str, data: &[u8]) -> Vec<u8> {
    let mut z = vec![0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    z.extend_from_slice(&(data.len() as u32).to_le_bytes());
    z.extend_from_slice(&(data.len() as u32).to_le_bytes());
    z.extend_from_slice(&(name.len() as u16).to_le_bytes());
    z.extend_from_slice(&[0, 0]);
    z.extend_from_slice(name.as_bytes());
    z.extend_from_slice(data);
    let dir = z.len();
    z.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    z.extend_from_slice(&(data.len() as u32).to_le_bytes());
    z.extend_from_slice(&(data.len() as u32).to_le_bytes());
    z.extend_from_slice(&(name.len() as u16).to_le_bytes());
    z.extend_from_slice(&[0; 12]);
    z.extend_from_slice(&0u32.to_le_bytes());
    z.extend_from_slice(name.as_bytes());
    let dir_len = z.len() - dir;
    z.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 1, 0, 1, 0]);
    z.extend_from_slice(&(dir_len as u32).to_le_bytes());
    z.extend_from_slice(&(dir as u32).to_le_bytes());
    z.extend_from_slice(&[0, 0]);
    z
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_stored_entry_reads_back() {
        let z = super::stored("a.txt", b"hello");
        assert_eq!(super::entry(&z, "a.txt").as_deref(), Some(&b"hello"[..]));
        assert_eq!(super::entry(&z, "b.txt"), None);
    }
}
