//! Bits written most significant first, and the two checksums a frame carries.

#[derive(Debug, Default)]
pub(crate) struct Bits {
    pub(crate) bytes: Vec<u8>,
    acc: u64,
    n: u32,
}

const fn table(poly: u16, wide: bool) -> [u16; 256] {
    let mut t = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let top = if wide { 0x8000 } else { 0x80 };
        let mut r = if wide { (i as u16) << 8 } else { i as u16 };
        let mut k = 0;
        while k < 8 {
            r = if r & top != 0 { (r << 1) ^ poly } else { r << 1 };
            k += 1;
        }
        t[i] = r;
        i += 1;
    }
    t
}

static CRC8: [u16; 256] = table(0x07, false);
static CRC16: [u16; 256] = table(0x8005, true);

impl Bits {
    /// Empties it for the next frame.
    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        (self.acc, self.n) = (0, 0);
    }

    /// The low `n` bits of `value`, `n` up to 32.
    pub(crate) fn put(&mut self, value: u32, n: u32) {
        self.acc = (self.acc << n) | (u64::from(value) & ((1 << n) - 1));
        self.n += n;
        while self.n >= 8 {
            self.n -= 8;
            self.bytes.push((self.acc >> self.n) as u8);
        }
    }

    /// `value` in `n` bits with its sign.
    pub(crate) fn signed(&mut self, value: i32, n: u32) {
        self.put(value as u32, n);
    }

    /// `u` as a Rice code: what is over `p` bits as that many noughts and a one, then the `p` bits.
    pub(crate) fn rice(&mut self, u: u32, p: u32) {
        let mut zeros = u >> p;
        while zeros > 31 {
            self.put(0, 31);
            zeros -= 31;
        }
        self.put(1, zeros + 1);
        self.put(u, p);
    }

    /// Fills the last byte out with noughts.
    pub(crate) fn align(&mut self) {
        self.put(0, (8 - self.n % 8) % 8);
    }

    pub(crate) fn crc8(&self) -> u8 {
        self.bytes.iter().fold(0u8, |c, b| CRC8[usize::from(c ^ b)] as u8)
    }

    pub(crate) fn crc16(&self) -> u16 {
        self.bytes.iter().fold(0u16, |c, b| (c << 8) ^ CRC16[usize::from((c >> 8) as u8 ^ b)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksums_are_flacs() {
        let b = Bits { bytes: b"123456789".to_vec(), ..Bits::default() };
        assert_eq!((b.crc8(), b.crc16()), (0xf4, 0xfee8));
    }

    #[test]
    fn a_rice_code_is_its_noughts_a_one_and_the_rest() {
        let mut b = Bits::default();
        b.rice(0b1001, 2);
        b.rice(70, 1);
        b.align();
        assert_eq!(b.bytes, [0b0010_1000, 0, 0, 0, 0, 0b1000_0000]);
    }
}
