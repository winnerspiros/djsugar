//! A small Ogg page writer (RFC 3533): packets laced into pages, each with its CRC.

use std::io::{self, Write};

/// Flags of the first and of the last packet of a stream.
pub const BOS: u8 = 2;
pub const EOS: u8 = 4;
/// Packets per page: about a second of 20 ms frames.
const PAGE_PACKETS: usize = 50;

fn crc_table() -> [u32; 256] {
    std::array::from_fn(|i| {
        let mut r = (i as u32) << 24;
        for _ in 0..8 {
            r = if r & 0x8000_0000 != 0 { (r << 1) ^ 0x04C1_1DB7 } else { r << 1 };
        }
        r
    })
}

pub(crate) fn crc(data: &[u8]) -> u32 {
    static T: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = T.get_or_init(crc_table);
    data.iter().fold(0u32, |c, &b| (c << 8) ^ t[((c >> 24) as u8 ^ b) as usize])
}

/// Laces packets into pages and writes them to `out`.
#[derive(Debug)]
pub struct Writer<W: Write> {
    out: W,
    serial: u32,
    seq: u32,
    lacing: Vec<u8>,
    body: Vec<u8>,
    packets: usize,
    flags: u8,
    granule: u64,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W, serial: u32) -> Self {
        Writer { out, serial, seq: 0, lacing: Vec::new(), body: Vec::new(), packets: 0, flags: 0, granule: 0 }
    }

    /// Adds a packet that ends at `granule`; pages go out as they fill.
    pub fn packet(&mut self, data: &[u8], granule: u64, flags: u8) -> io::Result<()> {
        let segs = data.len() / 255 + 1;
        if self.lacing.len() + segs > 255 {
            self.flush(self.granule, 0)?;
        }
        self.flags |= flags & BOS;
        let mut left = data.len();
        while left >= 255 {
            self.lacing.push(255);
            left -= 255;
        }
        self.lacing.push(left as u8);
        self.body.extend_from_slice(data);
        self.packets += 1;
        self.granule = granule;
        if flags & EOS != 0 {
            return self.flush(granule, EOS);
        }
        if self.packets >= PAGE_PACKETS {
            self.flush(granule, 0)?;
        }
        Ok(())
    }

    /// Ends the page here, its last packet ending at `granule`.
    pub fn flush(&mut self, granule: u64, flags: u8) -> io::Result<()> {
        if self.lacing.is_empty() {
            return Ok(());
        }
        let mut page = Vec::with_capacity(27 + self.lacing.len() + self.body.len());
        page.extend_from_slice(b"OggS");
        page.push(0);
        page.push(self.flags | flags);
        page.extend_from_slice(&granule.to_le_bytes());
        page.extend_from_slice(&self.serial.to_le_bytes());
        page.extend_from_slice(&self.seq.to_le_bytes());
        page.extend_from_slice(&[0; 4]);
        page.push(self.lacing.len() as u8);
        page.extend_from_slice(&self.lacing);
        page.extend_from_slice(&self.body);
        let c = crc(&page);
        page[22..26].copy_from_slice(&c.to_le_bytes());
        self.out.write_all(&page)?;
        self.seq += 1;
        self.lacing.clear();
        self.body.clear();
        self.packets = 0;
        self.flags = 0;
        Ok(())
    }

    /// Writes what is left and gives the output back.
    pub fn finish(mut self) -> io::Result<W> {
        self.flush(self.granule, EOS)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_crc_is_ogg_s() {
        // The CRC of "123456789" under Ogg's polynomial, no reflection, zero start.
        assert_eq!(super::crc(b"123456789"), 0x89A1_897F);
    }
}
