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

    /// Keeps `rgba`, `w` by `h` pixels, to be drawn by its `key`. Larger than [`CELL`] either way it is the one
    /// big picture, in place of the last, up to [`BIG`]; larger than that it is not kept.
    pub fn set(&mut self, key: u64, w: usize, h: usize, rgba: &[u8]) {
        if w == 0 || h == 0 || w > BIG || h > BIG || rgba.len() != w * h * 4 {
            return;
        }
        let s = if w > CELL || h > CELL {
            &mut self.big
        } else {
            let at = self.slots.iter().position(|s| s.key == key && s.w > 0).unwrap_or_else(|| {
                (0..self.slots.len()).min_by_key(|&i| (self.slots[i].w > 0, self.slots[i].seen)).unwrap_or(0)
            });
            &mut self.slots[at]
        };
        s.pixels.clear();
        s.pixels.extend_from_slice(rgba);
        *s = Slot {
            key,
            w: w as u16,
            h: h as u16,
            seen: self.frame,
            pixels: std::mem::take(&mut s.pixels),
            stale: true,
        };
    }

    /// Where the picture is in the texture: left, top, width, height.
    pub(crate) fn find(&mut self, key: u64) -> Option<[u16; 4]> {
        let corner = ((SIDE - BLOCK) * CELL) as u16;
        if self.big.key == key && self.big.w > 0 {
            return Some([corner, corner, self.big.w, self.big.h]);
        }
        let at = self.slots.iter().position(|s| s.key == key && s.w > 0)?;
        let s = &mut self.slots[at];
        s.seen = self.frame;
        let (x, y) = cell(at);
        Some([(x * CELL) as u16, (y * CELL) as u16, s.w, s.h])
    }

    /// Hands over the pictures the texture does not hold yet (all of them when it is `fresh`), as left, top, width, height and pixels.
    /// Whether a picture waits to be sent to the GPU.
    pub(crate) fn stale(&self) -> bool {
        self.slots.iter().chain([&self.big]).any(|s| s.w > 0 && s.stale)
    }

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
}
