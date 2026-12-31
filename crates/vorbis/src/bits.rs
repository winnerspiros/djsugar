//! Vorbis's bit order: the first bit goes to the lowest place of a byte.

#[derive(Debug, Default)]
pub(crate) struct Bits {
    bytes: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    /// The low `n` bits of `value`, `n` up to 32.
    pub(crate) fn put(&mut self, value: u32, n: u32) {
        debug_assert!(n == 32 || u64::from(value) < 1 << n, "{value} in {n} bits");
        self.acc |= u64::from(value) << self.n;
        self.n += n;
        while self.n >= 8 {
            self.bytes.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    pub(crate) fn text(&mut self, s: &[u8]) {
        for &b in s {
            self.put(u32::from(b), 8);
        }
    }

    /// The bytes, the last one filled out with zeros.
    pub(crate) fn into_bytes(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.bytes.push(self.acc as u8);
        }
        self.bytes
    }
}
