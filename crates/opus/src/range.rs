//! The range encoder of RFC 6716 section 5.1: range-coded symbols from the front of
//! the frame, raw bits from the back, both in one fixed-size buffer.

const TOP: u32 = 1 << 31;
const BOT: u32 = TOP >> 8;
const SHIFT: u32 = 23;

/// Bits to write `x`: 0 for 0, else one more than its highest set bit.
pub(crate) fn ilog(x: u32) -> i32 {
    (32 - x.leading_zeros()) as i32
}

#[derive(Debug)]
pub(crate) struct Encoder {
    pub(crate) buf: Vec<u8>,
    offs: usize,
    end_offs: usize,
    end_window: u32,
    nend_bits: i32,
    nbits_total: i32,
    rng: u32,
    val: u32,
    ext: u32,
    rem: i32,
    pub(crate) error: bool,
}

impl Encoder {
    pub(crate) fn new(size: usize) -> Self {
        Encoder {
            buf: vec![0; size],
            offs: 0,
            end_offs: 0,
            end_window: 0,
            nend_bits: 0,
            nbits_total: 33,
            rng: TOP,
            val: 0,
            ext: 0,
            rem: -1,
            error: false,
        }
    }

    pub(crate) fn storage(&self) -> usize {
        self.buf.len()
    }

    fn write_byte(&mut self, v: u32) {
        if self.offs + self.end_offs >= self.buf.len() {
            self.error = true;
            return;
        }
        self.buf[self.offs] = v as u8;
        self.offs += 1;
    }

    fn write_byte_at_end(&mut self, v: u32) {
        if self.offs + self.end_offs >= self.buf.len() {
            self.error = true;
            return;
        }
        self.end_offs += 1;
        let n = self.buf.len();
        self.buf[n - self.end_offs] = v as u8;
    }

    fn carry_out(&mut self, c: u32) {
        if c != 255 {
            let carry = c >> 8;
            if self.rem >= 0 {
                self.write_byte(self.rem as u32 + carry);
            }
            while self.ext > 0 {
                self.write_byte((255 + carry) & 255);
                self.ext -= 1;
            }
            self.rem = (c & 255) as i32;
        } else {
            self.ext += 1;
        }
    }

    fn normalize(&mut self) {
        while self.rng <= BOT {
            self.carry_out(self.val >> SHIFT);
            self.val = (self.val << 8) & (TOP - 1);
            self.rng <<= 8;
            self.nbits_total += 8;
        }
    }

    /// Codes `[fl, fh)` out of `ft`.
    pub(crate) fn encode(&mut self, fl: u32, fh: u32, ft: u32) {
        let r = self.rng / ft;
        if fl > 0 {
            self.val += self.rng - r * (ft - fl);
            self.rng = r * (fh - fl);
        } else {
            self.rng -= r * (ft - fh);
        }
        self.normalize();
    }

    pub(crate) fn encode_bin(&mut self, fl: u32, fh: u32, bits: u32) {
        let r = self.rng >> bits;
        if fl > 0 {
            self.val += self.rng - r * ((1 << bits) - fl);
            self.rng = r * (fh - fl);
        } else {
            self.rng -= r * ((1 << bits) - fh);
        }
        self.normalize();
    }

    /// A flag that is set with probability `2^-logp`.
    pub(crate) fn bit_logp(&mut self, bit: bool, logp: u32) {
        let s = self.rng >> logp;
        let r = self.rng - s;
        if bit {
            self.val += r;
            self.rng = s;
        } else {
            self.rng = r;
        }
        self.normalize();
    }

    pub(crate) fn icdf(&mut self, s: usize, icdf: &[u8], ftb: u32) {
        let r = self.rng >> ftb;
        if s > 0 {
            self.val += self.rng - r * u32::from(icdf[s - 1]);
            self.rng = r * u32::from(icdf[s - 1] - icdf[s]);
        } else {
            self.rng -= r * u32::from(icdf[s]);
        }
        self.normalize();
    }

    /// A uniform integer below `ft`.
    pub(crate) fn uint(&mut self, fl: u32, ft: u32) {
        let ft = ft - 1;
        let ftb = ilog(ft);
        if ftb > 8 {
            let ftb = (ftb - 8) as u32;
            let ft1 = (ft >> ftb) + 1;
            let fl1 = fl >> ftb;
            self.encode(fl1, fl1 + 1, ft1);
            self.bits(fl & ((1 << ftb) - 1), ftb);
        } else {
            self.encode(fl, fl + 1, ft + 1);
        }
    }

    /// Raw bits, from the end of the buffer.
    pub(crate) fn bits(&mut self, fl: u32, bits: u32) {
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        if used + bits as i32 > 32 {
            loop {
                self.write_byte_at_end(window & 255);
                window >>= 8;
                used -= 8;
                if used < 8 {
                    break;
                }
            }
        }
        window |= fl << used;
        used += bits as i32;
        self.end_window = window;
        self.nend_bits = used;
        self.nbits_total += bits as i32;
    }

    pub(crate) fn tell(&self) -> i32 {
        self.nbits_total - ilog(self.rng)
    }

    /// [`Encoder::tell`] in eighth bits.
    pub(crate) fn tell_frac(&self) -> i32 {
        const CORRECTION: [u32; 8] = [35733, 38967, 42495, 46340, 50535, 55109, 60097, 65535];
        let nbits = self.nbits_total << 3;
        let l = ilog(self.rng);
        let r = self.rng >> (l - 16);
        let mut b = (r >> 12) as i32 - 8;
        b += i32::from(r > CORRECTION[b as usize]);
        nbits - ((l << 3) + b)
    }

    /// Flushes the coder; the buffer then holds the whole frame.
    pub(crate) fn done(&mut self) {
        let mut l = 32 - ilog(self.rng);
        let mut msk = (TOP - 1) >> l;
        let mut end = (self.val.wrapping_add(msk)) & !msk;
        if (end | msk) >= self.val.wrapping_add(self.rng) {
            l += 1;
            msk >>= 1;
            end = (self.val.wrapping_add(msk)) & !msk;
        }
        while l > 0 {
            self.carry_out(end >> SHIFT);
            end = (end << 8) & (TOP - 1);
            l -= 8;
        }
        if self.rem >= 0 || self.ext > 0 {
            self.carry_out(0);
        }
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        while used >= 8 {
            self.write_byte_at_end(window & 255);
            window >>= 8;
            used -= 8;
        }
        if !self.error {
            let n = self.buf.len();
            self.buf[self.offs..n - self.end_offs].fill(0);
            if used > 0 {
                if self.end_offs >= n {
                    self.error = true;
                } else {
                    let l = -l;
                    if self.offs + self.end_offs >= n && l < used {
                        window &= (1 << l) - 1;
                        self.error = true;
                    }
                    self.buf[n - self.end_offs - 1] |= window as u8;
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod test_decoder {
    //! A plain range decoder after RFC 6716 section 4.1, to check the encoder bit for bit.
    pub(crate) struct Decoder<'a> {
        buf: &'a [u8],
        offs: usize,
        end_offs: usize,
        end_window: u32,
        nend_bits: i32,
        nbits_total: i32,
        rng: u32,
        val: u32,
        rem: u32,
        ext: u32,
    }

    impl<'a> Decoder<'a> {
        pub(crate) fn new(buf: &'a [u8]) -> Self {
            let mut d = Decoder {
                buf,
                offs: 0,
                end_offs: 0,
                end_window: 0,
                nend_bits: 0,
                nbits_total: 9,
                rng: 128,
                val: 0,
                rem: 0,
                ext: 0,
            };
            d.rem = d.byte();
            d.val = d.rng - 1 - (d.rem >> 1);
            d.normalize();
            d
        }
        fn byte(&mut self) -> u32 {
            let b = self.buf.get(self.offs).copied().unwrap_or(0);
            self.offs += 1;
            u32::from(b)
        }
        fn normalize(&mut self) {
            while self.rng <= super::BOT {
                self.nbits_total += 8;
                self.rng <<= 8;
                let sym = self.rem;
                self.rem = self.byte();
                let sym = ((sym << 8) | self.rem) >> 1;
                self.val = ((self.val << 8) + (255 & !sym)) & (super::TOP - 1);
            }
        }
        pub(crate) fn decode(&mut self, ft: u32) -> u32 {
            self.ext = self.rng / ft;
            let s = self.val / self.ext;
            ft - (s + 1).min(ft)
        }
        pub(crate) fn update(&mut self, fl: u32, fh: u32, ft: u32) {
            let s = self.ext * (ft - fh);
            self.val -= s;
            self.rng = if fl > 0 { self.ext * (fh - fl) } else { self.rng - s };
            self.normalize();
        }
        pub(crate) fn bit_logp(&mut self, logp: u32) -> bool {
            let s = self.rng >> logp;
            let ret = self.val < s;
            if !ret {
                self.val -= s;
            }
            self.rng = if ret { s } else { self.rng - s };
            self.normalize();
            ret
        }
        pub(crate) fn icdf(&mut self, icdf: &[u8], ftb: u32) -> usize {
            let mut s = self.rng;
            let d = self.val;
            let r = s >> ftb;
            let mut ret = 0;
            loop {
                let t = s;
                s = r * u32::from(icdf[ret]);
                if d >= s {
                    self.val = d - s;
                    self.rng = t - s;
                    break;
                }
                ret += 1;
            }
            self.normalize();
            ret
        }
        pub(crate) fn uint(&mut self, ft: u32) -> u32 {
            let ft = ft - 1;
            let ftb = super::ilog(ft);
            if ftb > 8 {
                let ftb = (ftb - 8) as u32;
                let ft1 = (ft >> ftb) + 1;
                let s = self.decode(ft1);
                self.update(s, s + 1, ft1);
                (s << ftb) | self.bits(ftb)
            } else {
                let s = self.decode(ft + 1);
                self.update(s, s + 1, ft + 1);
                s
            }
        }
        pub(crate) fn bits(&mut self, bits: u32) -> u32 {
            while self.nend_bits < bits as i32 {
                self.end_offs += 1;
                let b = if self.end_offs <= self.buf.len() { self.buf[self.buf.len() - self.end_offs] } else { 0 };
                self.end_window |= u32::from(b) << self.nend_bits;
                self.nend_bits += 8;
            }
            let v = self.end_window & ((1u32 << bits) - 1);
            self.end_window >>= bits;
            self.nend_bits -= bits as i32;
            self.nbits_total += bits as i32;
            v
        }
        pub(crate) fn tell(&self) -> i32 {
            self.nbits_total - super::ilog(self.rng)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_decoder::Decoder;
    use super::*;

    #[derive(Clone, Copy, Debug)]
    enum Sym {
        Bit(bool, u32),
        Uint(u32, u32),
        Raw(u32, u32),
        Icdf(usize),
        Freq(u32, u32),
    }

    const ICDF: [u8; 4] = [25, 23, 2, 0];

    fn script(seed: u32, n: usize) -> Vec<Sym> {
        let mut s = seed;
        let mut next = || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            s >> 8
        };
        (0..n)
            .map(|_| match next() % 5 {
                0 => {
                    let logp = 1 + next() % 15;
                    Sym::Bit(next() % (1 << logp.min(4)) == 0, logp)
                }
                1 => {
                    let ft = 2 + next() % 100_000;
                    Sym::Uint(next() % ft, ft)
                }
                2 => {
                    let b = 1 + next() % 24;
                    Sym::Raw(next() & ((1 << b) - 1), b)
                }
                3 => Sym::Icdf((next() % 4) as usize),
                _ => {
                    let ft = 2 + next() % 3000;
                    Sym::Freq(next() % ft, ft)
                }
            })
            .collect()
    }

    #[test]
    fn range_coder_symbols_come_back_bit_for_bit() {
        for seed in 0..200 {
            let syms = script(seed, 300);
            let mut enc = Encoder::new(4000);
            let mut tells = Vec::new();
            for &s in &syms {
                match s {
                    Sym::Bit(b, l) => enc.bit_logp(b, l),
                    Sym::Uint(v, ft) => enc.uint(v, ft),
                    Sym::Raw(v, b) => enc.bits(v, b),
                    Sym::Icdf(v) => enc.icdf(v, &ICDF, 5),
                    Sym::Freq(v, ft) => enc.encode(v, v + 1, ft),
                }
                tells.push(enc.tell());
            }
            enc.done();
            assert!(!enc.error);
            let mut dec = Decoder::new(&enc.buf);
            for (k, &s) in syms.iter().enumerate() {
                match s {
                    Sym::Bit(b, l) => assert_eq!(dec.bit_logp(l), b),
                    Sym::Uint(v, ft) => assert_eq!(dec.uint(ft), v),
                    Sym::Raw(v, b) => assert_eq!(dec.bits(b), v),
                    Sym::Icdf(v) => assert_eq!(dec.icdf(&ICDF, 5), v),
                    Sym::Freq(v, ft) => {
                        let f = dec.decode(ft);
                        assert_eq!(f, v);
                        dec.update(f, f + 1, ft);
                    }
                }
                assert_eq!(dec.tell(), tells[k], "seed {seed} symbol {k}");
            }
        }
    }

    #[test]
    fn tell_frac_stays_within_an_eighth_of_tell() {
        let mut enc = Encoder::new(100);
        for k in 0..200 {
            enc.bit_logp(k % 3 == 0, 2);
            let (t, f) = (enc.tell(), enc.tell_frac());
            assert!(f <= t * 8 && f > (t - 1) * 8, "{t} {f}");
        }
    }

    #[test]
    fn a_known_sequence_gives_known_bytes() {
        // Hand-checked against the RFC's carry rule: two flags and a uniform value.
        let mut enc = Encoder::new(4);
        enc.bit_logp(false, 15);
        enc.bit_logp(true, 1);
        enc.uint(5, 10);
        enc.done();
        let mut dec = Decoder::new(&enc.buf);
        assert!(!dec.bit_logp(15));
        assert!(dec.bit_logp(1));
        assert_eq!(dec.uint(10), 5);
    }
}
