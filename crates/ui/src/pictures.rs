//! Pictures (covers, thumbnails): kept in one texture of square cells, the one drawn longest ago making way.

/// The most a picture can measure on a side, in pixels.
pub const CELL: usize = 256;
/// Cells on a side of the texture.
pub(crate) const SIDE: usize = 8;
/// One picture larger than a cell, up to this on a side: the player's cover, sharp at full width. It has the
/// texture's last corner of cells, `BIG / CELL` each way, to itself.
pub const BIG: usize = 4 * CELL;
const BLOCK: usize = BIG / CELL;
/// The cells left for small pictures.
const SMALL: usize = SIDE * SIDE - BLOCK * BLOCK;

/// Where small picture `at` is in the texture, in cells: the rows above the big corner whole, then those beside it.
fn cell(at: usize) -> (usize, usize) {
    let above = (SIDE - BLOCK) * SIDE;
    if at < above {
        (at % SIDE, at / SIDE)
    } else {
        ((at - above) % (SIDE - BLOCK), SIDE - BLOCK + (at - above) / (SIDE - BLOCK))
    }
}

#[derive(Debug, Default)]
struct Slot {
    key: u64,
    w: u16,
    h: u16,
    seen: u64,
    pixels: Vec<u8>,
    stale: bool,
    /// A big picture kept shrunk into a cell while another had the big corner on screen.
    shrunk: bool,
}

#[derive(Debug)]
pub struct Pictures {
    slots: Vec<Slot>,
    big: Slot,
    frame: u64,
}

impl Default for Pictures {
    fn default() -> Self {
        Self { slots: (0..SMALL).map(|_| Slot::default()).collect(), big: Slot::default(), frame: 1 }
    }
}

impl Pictures {
    pub(crate) fn tick(&mut self) {
        self.frame += 1;
    }

    #[cfg(test)]
    fn has(&self, key: u64) -> bool {
        self.slots.iter().chain([&self.big]).any(|s| s.key == key && s.w > 0)
    }

    /// Keeps `rgba`, `w` by `h` pixels, to be drawn by its `key`; over [`CELL`] either way (up to [`BIG`]) in the
    /// big corner, unless another drawn there lately (a cover fading out, the other deck's) keeps it: two taking
    /// turns were both drawn with the last one's pixels and sent every frame, so it goes shrunk into a cell.
    pub fn set(&mut self, key: u64, w: usize, h: usize, rgba: &[u8]) {
        if w == 0 || h == 0 || w > BIG || h > BIG || rgba.len() != w * h * 4 {
            return;
        }
        let large = w > CELL || h > CELL;
        if large && !self.big_drawn(key) {
            let frame = self.frame;
            Self::fill(&mut self.big, key, (w, h), rgba, frame, false);
            return;
        }
        let at = self.slots.iter().position(|s| s.key == key && s.w > 0).unwrap_or_else(|| {
            (0..self.slots.len()).min_by_key(|&i| (self.slots[i].w > 0, self.slots[i].seen)).unwrap_or(0)
        });
        let frame = self.frame;
        if large {
            let (small, sw, sh) = shrink(rgba, w, h);
            Self::fill(&mut self.slots[at], key, (sw, sh), &small, frame, true);
        } else {
            Self::fill(&mut self.slots[at], key, (w, h), rgba, frame, false);
        }
    }

    fn fill(s: &mut Slot, key: u64, (w, h): (usize, usize), rgba: &[u8], seen: u64, shrunk: bool) {
        s.pixels.clear();
        s.pixels.extend_from_slice(rgba);
        let pixels = std::mem::take(&mut s.pixels);
        *s = Slot { key, w: w as u16, h: h as u16, seen, pixels, stale: true, shrunk };
    }

    /// Whether another picture than `key` has the big corner and was drawn this frame or the last.
    fn big_drawn(&self, key: u64) -> bool {
        self.big.w > 0 && self.big.key != key && self.big.seen + 1 >= self.frame
    }

    /// Where the picture is in the texture: left, top, width, height. A big one kept shrunk is not found once the
    /// corner is free, so it is set again, sharp.
    pub(crate) fn find(&mut self, key: u64) -> Option<[u16; 4]> {
        let corner = ((SIDE - BLOCK) * CELL) as u16;
        if self.big.key == key && self.big.w > 0 {
            self.big.seen = self.frame;
            return Some([corner, corner, self.big.w, self.big.h]);
        }
        let at = self.slots.iter().position(|s| s.key == key && s.w > 0)?;
        if self.slots[at].shrunk && !self.big_drawn(key) {
            self.slots[at].w = 0;
            return None;
        }
        let s = &mut self.slots[at];
        s.seen = self.frame;
        let (x, y) = cell(at);
        Some([(x * CELL) as u16, (y * CELL) as u16, s.w, s.h])
    }

    /// Whether a picture waits to be sent to the GPU.
    pub(crate) fn stale(&self) -> bool {
        self.slots.iter().chain([&self.big]).any(|s| s.w > 0 && s.stale)
    }

    /// Hands over the pictures the texture does not hold yet (all of them when it is `fresh`), as left, top, width, height and pixels.
    /// Whether a picture waits to be sent to the GPU.
    pub(crate) fn stale(&self) -> bool {
        self.slots.iter().chain([&self.big]).any(|s| s.w > 0 && s.stale)
    }

    /// Hands over the pictures the texture does not hold yet (all of them when it is `fresh`), as left, top,
    /// width, height and pixels.
    pub(crate) fn pending(&mut self, fresh: bool, mut put: impl FnMut([u32; 4], &[u8])) {
        let corner = (SIDE - BLOCK, SIDE - BLOCK);
        for (s, (x, y)) in
            self.slots.iter_mut().enumerate().map(|(at, s)| (s, cell(at))).chain([(&mut self.big, corner)])
        {
            if s.w > 0 && (s.stale || fresh) {
                put([(x * CELL) as u32, (y * CELL) as u32, u32::from(s.w), u32::from(s.h)], &s.pixels);
                s.stale = false;
            }
        }
    }
}

/// A picture shrunk by whole steps to fit a cell, each pixel the mean of those it stands for.
fn shrink(rgba: &[u8], w: usize, h: usize) -> (Vec<u8>, usize, usize) {
    let by = w.max(h).div_ceil(CELL);
    let (sw, sh) = (w.div_ceil(by), h.div_ceil(by));
    let mut out = Vec::with_capacity(sw * sh * 4);
    for y in 0..sh {
        for x in 0..sw {
            let mut sum = [0u32; 4];
            let mut n = 0;
            for yy in y * by..((y + 1) * by).min(h) {
                for xx in x * by..((x + 1) * by).min(w) {
                    let p = &rgba[(yy * w + xx) * 4..][..4];
                    sum.iter_mut().zip(p).for_each(|(s, v)| *s += u32::from(*v));
                    n += 1;
                }
            }
            out.extend(sum.map(|s| (s / n.max(1)) as u8));
        }
    }
    (out, sw, sh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_drawn_longest_ago_makes_way() {
        let mut p = Pictures::default();
        let dot = [0u8; 4];
        for key in 1..=SMALL as u64 {
            p.set(key, 1, 1, &dot);
            p.tick();
        }
        assert!(p.find(1).is_some());
        p.set(1000, 1, 1, &dot);
        assert!(p.has(1) && p.has(1000) && !p.has(2));
        let mut sent = 0;
        p.pending(false, |_, _| sent += 1);
        assert_eq!(sent, SMALL);
        p.pending(false, |_, _| sent += 1);
        assert_eq!(sent, SMALL);
        p.set(7, BIG + 1, 1, &[0; (BIG + 1) * 4]);
        p.pending(false, |_, _| sent += 1);
        assert_eq!(sent, SMALL);
        // A big one has the corner, and the small ones keep their cells.
        p.set(8, CELL + 1, 1, &[0; (CELL + 1) * 4]);
        assert_eq!(p.find(8), Some([(4 * CELL) as u16, (4 * CELL) as u16, CELL as u16 + 1, 1]));
        assert!(p.has(1000));
    }

    #[test]
    fn a_second_big_picture_drawn_beside_the_first_is_kept_shrunk_till_the_corner_is_free() {
        let mut p = Pictures::default();
        let big = |v: u8| vec![v; 1000 * 1000 * 4];
        p.set(1, 1000, 1000, &big(10));
        assert!(p.find(1).is_some());
        p.set(2, 1000, 1000, &big(20));
        let (one, two) = (p.find(1).unwrap(), p.find(2).unwrap());
        assert_ne!(one, two, "each is drawn with its own pixels");
        assert_eq!((two[2], two[3]), (250, 250));
        let mut sent = 0;
        p.pending(false, |_, _| sent += 1);
        p.tick();
        p.find(1);
        p.find(2);
        p.pending(false, |_, _| sent += 1);
        assert_eq!(sent, 2, "neither is sent again while both are drawn");
        // The first no longer drawn: the second is set again, into the corner.
        p.tick();
        p.tick();
        assert_eq!(p.find(2), None);
        p.set(2, 1000, 1000, &big(20));
        assert_eq!(p.find(2), Some([(4 * CELL) as u16, (4 * CELL) as u16, 1000, 1000]));
    }
}
