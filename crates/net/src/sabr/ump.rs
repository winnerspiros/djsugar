//! UMP, the framing of a SABR reply: parts one after another, each a type and a size in UMP's own varint
//! (its length told by the first byte's leading ones, not by a bit on each byte), then that many bytes.

use std::io::Read;

pub const MEDIA_HEADER: u32 = 20;
pub const MEDIA: u32 = 21;
pub const MEDIA_END: u32 = 22;
pub const NEXT_REQUEST_POLICY: u32 = 35;
pub const FORMAT_INITIALIZATION_METADATA: u32 = 42;
pub const SABR_REDIRECT: u32 = 43;
pub const SABR_ERROR: u32 = 44;
pub const SABR_SEEK: u32 = 45;
pub const RELOAD_PLAYER_RESPONSE: u32 = 46;
pub const SABR_CONTEXT_UPDATE: u32 = 57;
pub const STREAM_PROTECTION_STATUS: u32 = 58;
pub const SABR_CONTEXT_SENDING_POLICY: u32 = 59;
pub const SNACKBAR_MESSAGE: u32 = 67;

/// Bytes a UMP varint takes, from its first byte.
pub fn varint_len(first: u8) -> usize {
    match first {
        0..0x80 => 1,
        0x80..0xc0 => 2,
        0xc0..0xe0 => 3,
        0xe0..0xf0 => 4,
        _ => 5,
    }
}

/// The UMP varint at the front of `b` and its length; none until all its bytes are in.
pub fn varint(b: &[u8]) -> Option<(u32, usize)> {
    let n = varint_len(*b.first()?);
    let b = b.get(..n)?;
    let v = match n {
        1 => u32::from(b[0]),
        2 => u32::from(b[0] & 0x3f) | u32::from(b[1]) << 6,
        3 => u32::from(b[0] & 0x1f) | u32::from(b[1]) << 5 | u32::from(b[2]) << 13,
        4 => u32::from(b[0] & 0x0f) | u32::from(b[1]) << 4 | u32::from(b[2]) << 12 | u32::from(b[3]) << 20,
        _ => u32::from_le_bytes([b[1], b[2], b[3], b[4]]),
    };
    Some((v, n))
}

/// Appends `v` as a UMP varint, the shortest that holds it.
pub fn put_varint(buf: &mut Vec<u8>, v: u32) {
    match v {
        0..0x80 => buf.push(v as u8),
        0x80..0x4000 => buf.extend_from_slice(&[0x80 | (v & 0x3f) as u8, (v >> 6) as u8]),
        0x4000..0x20_0000 => buf.extend_from_slice(&[0xc0 | (v & 0x1f) as u8, (v >> 5) as u8, (v >> 13) as u8]),
        0x20_0000..0x1000_0000 => {
            buf.extend_from_slice(&[0xe0 | (v & 0x0f) as u8, (v >> 4) as u8, (v >> 12) as u8, (v >> 20) as u8]);
        }
        _ => {
            buf.push(0xf0);
            buf.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// Appends one whole part.
pub fn put_part(buf: &mut Vec<u8>, kind: u32, payload: &[u8]) {
    put_varint(buf, kind);
    put_varint(buf, payload.len() as u32);
    buf.extend_from_slice(payload);
}

/// The whole parts at the front of `b`, borrowed, and how many bytes they took: a part cut short is left for
/// when more has come.
pub fn parts(b: &[u8]) -> (Vec<(u32, &[u8])>, usize) {
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some((kind, n)) = varint(&b[at..]) {
        let Some((size, m)) = varint(&b[at + n..]) else { break };
        let start = at + n + m;
        let Some(payload) = b.get(start..start + size as usize) else { break };
        out.push((kind, payload));
        at = start + size as usize;
    }
    (out, at)
}

/// The most one part may take in memory: a reply's media comes in many parts far smaller.
pub const PART_MOST: u32 = 16 << 20;

/// Reads a reply's parts as they come from `r`, each into the one buffer it keeps.
#[derive(Debug)]
pub struct Reader<R> {
    r: R,
    buf: Vec<u8>,
}

impl<R: Read> Reader<R> {
    pub fn new(r: R) -> Self {
        Self { r, buf: Vec::with_capacity(64 << 10) }
    }

    /// Reads one UMP varint; none at a clean end of the reply.
    fn header(&mut self) -> std::io::Result<Option<u32>> {
        let mut first = [0u8];
        if self.r.read(&mut first)? == 0 {
            return Ok(None);
        }
        let n = varint_len(first[0]);
        let mut b = [0u8; 5];
        b[0] = first[0];
        self.r.read_exact(&mut b[1..n])?;
        Ok(varint(&b[..n]).map(|(v, _)| v))
    }

    /// The next part as (type, payload), none once the reply is over.
    pub fn next_part(&mut self) -> std::io::Result<Option<(u32, &[u8])>> {
        let Some(kind) = self.header()? else { return Ok(None) };
        let size = self.header()?.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::UnexpectedEof))?;
        if size > PART_MOST {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "UMP part too large"));
        }
        self.buf.resize(size as usize, 0);
        self.r.read_exact(&mut self.buf)?;
        Ok(Some((kind, &self.buf)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_take_the_length_their_first_byte_says() {
        for v in [0u32, 0x7f, 0x80, 0x3fff, 0x4000, 0x1f_ffff, 0x20_0000, 0x0fff_ffff, 0x1000_0000, u32::MAX] {
            let mut b = Vec::new();
            put_varint(&mut b, v);
            assert_eq!(varint(&b), Some((v, b.len())), "{v:#x}");
        }
        // 300 as UMP writes it: low six bits with the 0b10 lead, then the rest.
        assert_eq!(varint(&[0xac, 0x04]), Some((300, 2)));
        assert_eq!(varint(&[0xf0, 1, 0, 0, 0]), Some((1, 5)));
        assert_eq!(varint(&[0xc0, 1]), None);
    }

    #[test]
    fn parts_split_and_a_cut_one_waits() {
        let mut b = Vec::new();
        put_part(&mut b, MEDIA_HEADER, &[8, 1]);
        put_part(&mut b, MEDIA, &[1; 200]);
        put_part(&mut b, MEDIA_END, &[1]);
        let (all, used) = parts(&b);
        assert_eq!(used, b.len());
        assert_eq!(all.iter().map(|p| (p.0, p.1.len())).collect::<Vec<_>>(), [(20, 2), (21, 200), (22, 1)]);
        let (front, used) = parts(&b[..b.len() - 1]);
        assert_eq!(front.len(), 2);
        assert_eq!(used, b.len() - 3);
    }

    #[test]
    fn the_reader_streams_parts_and_ends_cleanly() {
        let mut b = Vec::new();
        put_part(&mut b, NEXT_REQUEST_POLICY, &[0x20, 0x64]);
        put_part(&mut b, MEDIA, &[2; 70_000]);
        let mut r = Reader::new(&b[..]);
        assert_eq!(r.next_part().unwrap(), Some((NEXT_REQUEST_POLICY, &[0x20, 0x64][..])));
        assert_eq!(r.next_part().unwrap().map(|(k, p)| (k, p.len())), Some((MEDIA, 70_000)));
        assert_eq!(r.next_part().unwrap(), None);
        let cut = &b[..10];
        let mut r = Reader::new(cut);
        assert!(r.next_part().unwrap().is_some());
        assert!(r.next_part().is_err());
    }
}
