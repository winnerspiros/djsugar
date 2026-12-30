//! A small baseline JPEG encoder for the web screen's stream: full-colour 4:4:4, one fixed-length code table,
//! every buffer kept between frames.

/// The standard luminance and chrominance tables, in zigzag order, at quality 50.
const LUMA: [u8; 64] = [
    16, 11, 12, 14, 12, 10, 16, 14, 13, 14, 18, 17, 16, 19, 24, 40, 26, 24, 22, 22, 24, 49, 35, 37, 29, 40, 58, 51, 61,
    60, 57, 51, 56, 55, 64, 72, 92, 78, 64, 68, 87, 69, 55, 56, 80, 109, 81, 87, 95, 98, 103, 104, 103, 62, 77, 113,
    121, 112, 100, 120, 92, 101, 103, 99,
];
const CHROMA: [u8; 64] = [
    17, 18, 18, 24, 21, 24, 47, 26, 26, 47, 99, 66, 56, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99,
];
/// Zigzag position to row-major index.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54,
    47, 55, 62, 63,
];

/// Code length for every DC and AC symbol: 12 DC sizes fit 4 bits, the 162 AC symbols fit 8.
const DC_LEN: u8 = 4;
const AC_LEN: u8 = 8;

fn ac_symbols() -> impl Iterator<Item = u8> {
    std::iter::once(0x00)
        .chain(std::iter::once(0xF0))
        .chain((0..16u8).flat_map(|run| (1..=10u8).map(move |s| run << 4 | s)))
}

/// Keeps what an encode needs, so the next one asks for no memory.
#[derive(Debug)]
pub struct Encoder {
    tables: [[f32; 64]; 2],
    raw: [[u8; 64]; 2],
    ac_code: [u16; 256],
    cos: [[f32; 8]; 8],
    pub out: Vec<u8>,
    bits: u32,
    nbits: u32,
}

impl Encoder {
    pub fn new(quality: u8) -> Self {
        let q = u32::from(quality.clamp(1, 100));
        let scale = if q < 50 { 5000 / q } else { 200 - q * 2 };
        let raw = [LUMA, CHROMA].map(|t| t.map(|v| ((u32::from(v) * scale + 50) / 100).clamp(1, 255) as u8));
        let mut tables = [[0.0; 64]; 2];
        for k in 0..2 {
            for (z, &v) in raw[k].iter().enumerate() {
                tables[k][ZIGZAG[z]] = f32::from(v);
            }
        }
        let mut ac_code = [0u16; 256];
        for (i, s) in ac_symbols().enumerate() {
            ac_code[usize::from(s)] = i as u16;
        }
        let cos = std::array::from_fn(|x| {
            std::array::from_fn(|u| {
                let c = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
                c * 0.5 * (((2 * x + 1) * u) as f32 * std::f32::consts::PI / 16.0).cos()
            })
        });
        Self { tables, raw, ac_code, cos, out: Vec::new(), bits: 0, nbits: 0 }
    }

    fn put(&mut self, code: u32, len: u32) {
        self.bits = self.bits << len | (code & ((1 << len) - 1));
        self.nbits += len;
        while self.nbits >= 8 {
            let b = (self.bits >> (self.nbits - 8)) as u8;
            self.out.push(b);
            if b == 0xFF {
                self.out.push(0);
            }
            self.nbits -= 8;
        }
        self.bits &= (1 << self.nbits) - 1;
    }

    fn header(&mut self, w: u16, h: u16) {
        let o = &mut self.out;
        o.extend([0xFF, 0xD8]);
        for (id, t) in self.raw.iter().enumerate() {
            o.extend([0xFF, 0xDB, 0, 67, id as u8]);
            o.extend(t);
        }
        o.extend([0xFF, 0xC0, 0, 17, 8]);
        o.extend(h.to_be_bytes());
        o.extend(w.to_be_bytes());
        o.extend([3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]);
        let mut dht = |class: u8, len: u8, syms: &[u8]| {
            let size = 2 + 1 + 16 + syms.len();
            o.extend([0xFF, 0xC4]);
            o.extend((size as u16).to_be_bytes());
            o.push(class << 4);
            o.extend((1..=16u8).map(|l| if l == len { syms.len() as u8 } else { 0 }));
            o.extend(syms);
        };
        dht(0, DC_LEN, &(0..12).collect::<Vec<u8>>());
        dht(1, AC_LEN, &ac_symbols().collect::<Vec<u8>>());
        o.extend([0xFF, 0xDA, 0, 12, 3, 1, 0x00, 2, 0x00, 3, 0x00, 0, 63, 0]);
    }

    fn block(&mut self, px: &[f32; 64], table: usize, last_dc: &mut i32) {
        let mut tmp = [0.0f32; 64];
        let mut coef = [0.0f32; 64];
        for y in 0..8 {
            for u in 0..8 {
                tmp[y * 8 + u] = (0..8).map(|x| px[y * 8 + x] * self.cos[x][u]).sum();
            }
        }
        for v in 0..8 {
            for u in 0..8 {
                coef[v * 8 + u] = (0..8).map(|y| tmp[y * 8 + u] * self.cos[y][v]).sum();
            }
        }
        let q: [i32; 64] = std::array::from_fn(|z| (coef[ZIGZAG[z]] / self.tables[table][ZIGZAG[z]]).round() as i32);
        let diff = q[0] - *last_dc;
        *last_dc = q[0];
        let (size, bits) = magnitude(diff);
        self.put(size, u32::from(DC_LEN));
        self.put(bits, size);
        let mut run = 0u8;
        for &c in &q[1..] {
            if c == 0 {
                run += 1;
                continue;
            }
            while run >= 16 {
                self.put(u32::from(self.ac_code[0xF0]), u32::from(AC_LEN));
                run -= 16;
            }
            let (size, bits) = magnitude(c);
            let sym = run << 4 | size as u8;
            self.put(u32::from(self.ac_code[usize::from(sym)]), u32::from(AC_LEN));
            self.put(bits, size);
            run = 0;
        }
        if run > 0 {
            self.put(u32::from(self.ac_code[0]), u32::from(AC_LEN));
        }
    }

    /// Encodes `rgba` (`w` by `h`) into [`Self::out`].
    pub fn encode(&mut self, rgba: &[u8], w: u32, h: u32) -> &[u8] {
        self.out.clear();
        (self.bits, self.nbits) = (0, 0);
        self.header(w as u16, h as u16);
        let mut dc = [0i32; 3];
        let mut planes = [[0.0f32; 64]; 3];
        for by in (0..h).step_by(8) {
            for bx in (0..w).step_by(8) {
                for y in 0..8 {
                    for x in 0..8 {
                        let (sx, sy) = ((bx + x).min(w - 1), (by + y).min(h - 1));
                        let i = ((sy * w + sx) * 4) as usize;
                        let (r, g, b) = (f32::from(rgba[i]), f32::from(rgba[i + 1]), f32::from(rgba[i + 2]));
                        let k = (y * 8 + x) as usize;
                        planes[0][k] = 0.299 * r + 0.587 * g + 0.114 * b - 128.0;
                        planes[1][k] = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
                        planes[2][k] = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
                    }
                }
                for (c, plane) in planes.iter().enumerate() {
                    let mut d = dc[c];
                    self.block(plane, usize::from(c > 0), &mut d);
                    dc[c] = d;
                }
            }
        }
        if self.nbits > 0 {
            let pad = 8 - self.nbits;
            self.put((1 << pad) - 1, pad);
        }
        self.out.extend([0xFF, 0xD9]);
        &self.out
    }
}

/// The bits a coefficient is sent in and their value, ones' complement when below nought.
fn magnitude(v: i32) -> (u32, u32) {
    let size = 32 - v.unsigned_abs().leading_zeros();
    let bits = if v < 0 { (v - 1) as u32 & ((1 << size) - 1) } else { v as u32 };
    (size, bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(jpeg: &[u8]) -> (usize, usize, Vec<u8>) {
        use zune_jpeg::JpegDecoder;
        use zune_jpeg::zune_core::bytestream::ZCursor;
        let mut d = JpegDecoder::new(ZCursor::new(jpeg));
        let px = d.decode().expect("decodes");
        let (w, h) = d.dimensions().expect("has a size");
        (w, h, px)
    }

    #[test]
    fn there_are_a_hundred_and_sixty_two_ac_symbols() {
        assert_eq!(ac_symbols().count(), 162);
    }

    #[test]
    fn a_frame_encodes_to_a_jpeg_another_decoder_reads_back() {
        let (w, h) = (37u32, 21u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[(x * 6) as u8, (y * 12) as u8, 128, 255]);
            }
        }
        let mut e = Encoder::new(85);
        let jpeg = e.encode(&rgba, w, h).to_vec();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        let (dw, dh, px) = decode(&jpeg);
        assert_eq!((dw, dh), (37, 21));
        let at = |x: usize, y: usize, c: usize| i32::from(px[(y * dw + x) * 3 + c]);
        let want = |x: usize, y: usize, c: usize| i32::from(rgba[(y * dw + x) * 4 + c]);
        for (x, y) in [(3, 3), (20, 10), (36, 20)] {
            for c in 0..3 {
                assert!((at(x, y, c) - want(x, y, c)).abs() < 16, "{x},{y} channel {c}");
            }
        }
    }

    #[test]
    fn encoding_again_reuses_the_same_buffer() {
        let rgba = vec![90u8; 16 * 16 * 4];
        let mut e = Encoder::new(70);
        let n = e.encode(&rgba, 16, 16).len();
        let cap = e.out.capacity();
        assert_eq!(e.encode(&rgba, 16, 16).len(), n);
        assert_eq!(e.out.capacity(), cap);
    }

    #[test]
    fn negative_coefficients_take_their_ones_complement() {
        assert_eq!(magnitude(-3), (2, 0b00));
        assert_eq!(magnitude(5), (3, 0b101));
        assert_eq!(magnitude(0), (0, 0));
    }
}
