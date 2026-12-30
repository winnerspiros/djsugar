//! QR codes for the web screen's address, so a TV or tablet's camera opens it: byte mode, low error correction,
//! versions 1 to 10 (up to 271 bytes).

/// Per version at low correction: error codewords a block, and the blocks' data codewords.
const BLOCKS: [(usize, &[usize]); 10] = [
    (7, &[19]),
    (10, &[34]),
    (15, &[55]),
    (20, &[80]),
    (26, &[108]),
    (18, &[68, 68]),
    (20, &[78, 78]),
    (24, &[97, 97]),
    (30, &[116, 116]),
    (18, &[68, 68, 69, 69]),
];

const ALIGN: [&[usize]; 10] =
    [&[], &[6, 18], &[6, 22], &[6, 26], &[6, 30], &[6, 34], &[6, 22, 38], &[6, 24, 42], &[6, 26, 46], &[6, 28, 50]];

/// A code's modules, true dark, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    pub size: usize,
    pub dark: Vec<bool>,
}

impl Code {
    pub fn at(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.size + x]
    }
}

fn mul(a: u8, b: u8) -> u8 {
    let mut z: u16 = 0;
    for i in (0..8).rev() {
        z = (z << 1) ^ ((z >> 7) * 0x11D);
        z ^= u16::from((b >> i) & 1) * u16::from(a);
    }
    z as u8
}

/// The Reed-Solomon error codewords for `data`, `n` of them.
pub fn correction(data: &[u8], n: usize) -> Vec<u8> {
    let mut div = vec![0u8; n];
    div[n - 1] = 1;
    let mut root = 1u8;
    for _ in 0..n {
        for j in 0..n {
            div[j] = mul(div[j], root) ^ div.get(j + 1).copied().unwrap_or(0);
        }
        root = mul(root, 2);
    }
    let mut out = vec![0u8; n];
    for &b in data {
        let f = b ^ out[0];
        out.rotate_left(1);
        out[n - 1] = 0;
        for (o, &d) in out.iter_mut().zip(&div) {
            *o ^= mul(d, f);
        }
    }
    out
}

struct Grid {
    size: usize,
    dark: Vec<bool>,
    fixed: Vec<bool>,
}

impl Grid {
    fn set(&mut self, x: usize, y: usize, d: bool) {
        self.dark[y * self.size + x] = d;
        self.fixed[y * self.size + x] = true;
    }

    fn finder(&mut self, cx: i32, cy: i32) {
        for dy in -4..=4i32 {
            for dx in -4..=4i32 {
                let (x, y) = (cx + dx, cy + dy);
                if x >= 0 && y >= 0 && (x as usize) < self.size && (y as usize) < self.size {
                    let d = dx.abs().max(dy.abs());
                    self.set(x as usize, y as usize, d != 2 && d != 4);
                }
            }
        }
    }

    fn format(&mut self, mask: u8) {
        let data = 1u32 << 3 | u32::from(mask);
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ ((rem >> 9) * 0x537);
        }
        let bits = (data << 10 | rem) ^ 0x5412;
        let bit = |i: u32| (bits >> i) & 1 == 1;
        let s = self.size;
        for i in 0..6 {
            self.set(8, i, bit(i as u32));
        }
        self.set(8, 7, bit(6));
        self.set(8, 8, bit(7));
        self.set(7, 8, bit(8));
        for i in 9..15 {
            self.set(14 - i, 8, bit(i as u32));
        }
        for i in 0..8 {
            self.set(s - 1 - i, 8, bit(i as u32));
        }
        for i in 8..15 {
            self.set(8, s - 15 + i, bit(i as u32));
        }
        self.set(8, s - 8, true);
    }
}

fn mask_at(m: u8, x: usize, y: usize) -> bool {
    match m {
        0 => (x + y) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (x + y) % 3 == 0,
        4 => (x / 3 + y / 2) % 2 == 0,
        5 => x * y % 2 + x * y % 3 == 0,
        6 => (x * y % 2 + x * y % 3) % 2 == 0,
        _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
    }
}

/// How badly a pattern reads: long runs, solid squares and an uneven share of dark.
fn penalty(g: &Grid) -> u32 {
    let s = g.size;
    let at = |x: usize, y: usize| g.dark[y * s + x];
    let mut p = 0;
    for line in 0..s {
        for across in [true, false] {
            let mut run = 1;
            for i in 1..s {
                let (a, b) = if across { (at(i, line), at(i - 1, line)) } else { (at(line, i), at(line, i - 1)) };
                if a == b {
                    run += 1;
                    if run == 5 {
                        p += 3;
                    } else if run > 5 {
                        p += 1;
                    }
                } else {
                    run = 1;
                }
            }
        }
    }
    for y in 0..s - 1 {
        for x in 0..s - 1 {
            let c = at(x, y);
            if c == at(x + 1, y) && c == at(x, y + 1) && c == at(x + 1, y + 1) {
                p += 3;
            }
        }
    }
    let dark = g.dark.iter().filter(|&&d| d).count() as i64;
    let total = (s * s) as i64;
    p + ((dark * 20 - total * 10).abs() / total) as u32 * 10
}

/// The QR code for `text`, or None when it is too long for version 10.
pub fn encode(text: &[u8]) -> Option<Code> {
    let v = (1..=10).find(|&v| {
        let (_, blocks) = BLOCKS[v - 1];
        let room = blocks.iter().sum::<usize>() * 8;
        4 + if v < 10 { 8 } else { 16 } + text.len() * 8 <= room
    })?;
    let (ec, blocks) = BLOCKS[v - 1];
    let cap: usize = blocks.iter().sum();
    let mut bits: Vec<bool> = Vec::with_capacity(cap * 8);
    let push = |val: u32, n: usize, bits: &mut Vec<bool>| {
        for i in (0..n).rev() {
            bits.push((val >> i) & 1 == 1);
        }
    };
    push(0b0100, 4, &mut bits);
    push(text.len() as u32, if v < 10 { 8 } else { 16 }, &mut bits);
    for &b in text {
        push(u32::from(b), 8, &mut bits);
    }
    let end = (cap * 8 - bits.len()).min(4);
    push(0, end, &mut bits);
    let fill = (8 - bits.len() % 8) % 8;
    push(0, fill, &mut bits);
    let mut data: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0u8, |a, &b| a << 1 | u8::from(b))).collect();
    for pad in [0xEC, 0x11].into_iter().cycle() {
        if data.len() >= cap {
            break;
        }
        data.push(pad);
    }
    let mut split = Vec::new();
    let mut at = 0;
    for &n in blocks {
        split.push((data[at..at + n].to_vec(), correction(&data[at..at + n], ec)));
        at += n;
    }
    let mut words = Vec::new();
    let most = blocks.iter().copied().max().unwrap_or(0);
    for i in 0..most {
        words.extend(split.iter().filter_map(|(d, _)| d.get(i)));
    }
    for i in 0..ec {
        words.extend(split.iter().map(|(_, e)| e[i]));
    }

    let size = 17 + 4 * v;
    let mut g = Grid { size, dark: vec![false; size * size], fixed: vec![false; size * size] };
    for i in 0..size {
        g.set(6, i, i % 2 == 0);
        g.set(i, 6, i % 2 == 0);
    }
    g.finder(3, 3);
    g.finder(size as i32 - 4, 3);
    g.finder(3, size as i32 - 4);
    let al = ALIGN[v - 1];
    for (i, &ax) in al.iter().enumerate() {
        for (j, &ay) in al.iter().enumerate() {
            let corner = (i == 0 && j == 0) || (i == 0 && j == al.len() - 1) || (i == al.len() - 1 && j == 0);
            if corner {
                continue;
            }
            for dy in -2..=2i32 {
                for dx in -2..=2i32 {
                    let d = dx.abs().max(dy.abs());
                    g.set((ax as i32 + dx) as usize, (ay as i32 + dy) as usize, d != 1);
                }
            }
        }
    }
    g.format(0);
    if v >= 7 {
        let mut rem = v as u32;
        for _ in 0..12 {
            rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
        }
        let vb = (v as u32) << 12 | rem;
        for i in 0..18 {
            let d = (vb >> i) & 1 == 1;
            let (a, b) = (size - 11 + i % 3, i / 3);
            g.set(a, b, d);
            g.set(b, a, d);
        }
    }
    let mut i = 0usize;
    let mut right = size as i32 - 1;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for vert in 0..size {
            for j in 0..2 {
                let x = (right - j) as usize;
                let up = (right + 1) & 2 == 0;
                let y = if up { size - 1 - vert } else { vert };
                if !g.fixed[y * size + x] && i < words.len() * 8 {
                    g.dark[y * size + x] = (words[i >> 3] >> (7 - (i & 7))) & 1 == 1;
                    i += 1;
                }
            }
        }
        right -= 2;
    }
    let base = (g.dark.clone(), g.fixed.clone());
    let mut best: Option<(u32, Vec<bool>)> = None;
    for m in 0..8u8 {
        g.dark.clone_from(&base.0);
        g.fixed.clone_from(&base.1);
        for y in 0..size {
            for x in 0..size {
                if !base.1[y * size + x] && mask_at(m, x, y) {
                    g.dark[y * size + x] ^= true;
                }
            }
        }
        g.format(m);
        let p = penalty(&g);
        if best.as_ref().is_none_or(|(bp, _)| p < *bp) {
            best = Some((p, g.dark.clone()));
        }
    }
    best.map(|(_, dark)| Code { size, dark })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_correction_codewords_match_the_worked_example() {
        let data = [32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17];
        assert_eq!(correction(&data, 10), vec![196, 35, 39, 119, 235, 215, 231, 226, 93, 23]);
    }

    #[test]
    fn a_web_address_fits_a_small_code_with_its_three_finders() {
        let c = encode(b"http://192.168.1.23:8090/").expect("fits");
        assert_eq!(c.size, 25, "version 2");
        for (x, y) in [(0, 0), (c.size - 7, 0), (0, c.size - 7)] {
            assert!(c.at(x, y) && c.at(x + 3, y + 3) && !c.at(x + 1, y + 1), "finder at {x},{y}");
        }
        assert!(c.at(8, c.size - 8), "the dark module");
    }

    #[test]
    fn the_timing_lines_alternate() {
        let c = encode(b"hello").expect("fits");
        assert!((8..c.size - 8).all(|i| c.at(i, 6) == (i % 2 == 0) && c.at(6, i) == (i % 2 == 0)));
    }

    #[test]
    fn text_too_long_for_version_ten_is_refused() {
        assert!(encode(&[b'a'; 300]).is_none());
        assert_eq!(encode(&[b'a'; 200]).map(|c| c.size), Some(53));
    }
}
