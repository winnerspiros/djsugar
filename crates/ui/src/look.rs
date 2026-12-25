//! A picture drawn in place is never read by the CPU: the GPU reads its brightness along the lines its black bars
//! are looked for on (each line's `ACROSS` samples, then the middle's grid) and hands them back a few frames on.

use std::sync::{Arc, Mutex, PoisonError};

/// Samples along each line, as `ACROSS` in the app's bands.rs.
pub const ACROSS: usize = 32;
/// Lines of samples side by side in a row of the GPU's target, so a tall picture's lines fit its height.
pub const GROUPS: usize = 8;
/// Bytes a row of the target.
pub const WIDE: usize = ACROSS * GROUPS;
/// Rows of the middle's grid, as `middle` in bands.rs reads it.
pub const MIDDLE: usize = 8;

/// A rectangle of the decoder's buffer: its corner, then its width and height.
pub type Rect = [u32; 4];

/// Lines looked at in a picture of `r`'s size: each row, each column, then the middle's grid.
pub fn lines(r: Rect) -> usize {
    if r[2] == 0 || r[3] == 0 { 0 } else { (r[2] + r[3]) as usize + MIDDLE }
}

/// Rows of the target that `whole`'s lines and `cut`'s take.
pub fn rows(whole: Rect, cut: Option<Rect>) -> usize {
    (lines(whole) + cut.map_or(0, lines)).div_ceil(GROUPS)
}

/// Asked of the GPU with a picture drawn in place: its lines in `whole`, the picture as decoded, and in `cut`,
/// the part of it shown, when that is less; read back into `to`.
#[derive(Clone)]
pub struct Look {
    pub whole: Rect,
    pub cut: Option<Rect>,
    pub to: Arc<Looks>,
}

impl std::fmt::Debug for Look {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Look").field("whole", &self.whole).field("cut", &self.cut).finish_non_exhaustive()
    }
}

/// The lines last read back for a decoder's pictures, swapped out by it with no copy or allocation.
#[derive(Debug, Default)]
pub struct Looks(Mutex<Looked>);

impl Looks {
    /// Keeps `bytes`, the target's rows as the GPU wrote them, in place of what was not yet taken.
    pub fn put(&self, whole: Rect, cut: Option<Rect>, bytes: &[u8]) {
        let mut l = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        l.bytes.clear();
        l.bytes.extend_from_slice(bytes);
        (l.whole, l.cut, l.fresh) = (whole, cut, true);
    }

    /// Swaps what came back since last asked into `into`; false when nothing did.
    pub fn take(&self, into: &mut Looked) -> bool {
        let mut l = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !l.fresh {
            return false;
        }
        std::mem::swap(&mut *l, into);
        l.fresh = false;
        true
    }
}

/// One picture's lines as read back.
#[derive(Clone, Debug, Default)]
pub struct Looked {
    pub whole: Rect,
    pub cut: Option<Rect>,
    pub bytes: Vec<u8>,
    fresh: bool,
}

impl Looked {
    /// The rectangle `which` (0 the whole, 1 the cut) was read in.
    pub fn rect(&self, which: usize) -> Option<Rect> {
        if which == 0 { Some(self.whole) } else { self.cut }
    }

    fn at(&self, which: usize, k: usize, i: usize) -> u8 {
        let k = if which == 0 { k } else { lines(self.whole) + k };
        let rows = rows(self.whole, self.cut).max(1);
        self.bytes.get(k % rows * WIDE + k / rows * ACROSS + i).copied().unwrap_or(0)
    }

    /// Sample `i` of row `n` (`across`) or column `n` of rectangle `which`.
    pub fn along(&self, which: usize, n: usize, across: bool, i: usize) -> u8 {
        let h = self.rect(which).map_or(0, |r| r[3] as usize);
        self.at(which, if across { n } else { h + n }, i)
    }

    /// Sample `i` of row `j` of the middle's grid of rectangle `which`.
    pub fn middle(&self, which: usize, i: usize, j: usize) -> u8 {
        let r = self.rect(which).unwrap_or_default();
        self.at(which, (r[2] + r[3]) as usize + j, i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What film.wgsl's `look_frame` writes at a texel: the line it holds and which sample of it.
    fn written(whole: Rect, cut: Option<Rect>, x: usize, y: usize) -> Option<(usize, usize)> {
        let rows = rows(whole, cut);
        let k = x / ACROSS * rows + y;
        (y < rows && k < lines(whole) + cut.map_or(0, lines)).then_some((k, x % ACROSS))
    }

    #[test]
    fn every_line_is_read_where_the_gpu_wrote_it() {
        let (whole, cut) = ([0, 0, 1920, 1080], Some([0, 132, 1920, 816]));
        let mut l = Looked { whole, cut, ..Default::default() };
        let rows = rows(whole, cut);
        l.bytes = vec![0; rows * WIDE];
        let mut seen = std::collections::HashSet::new();
        for y in 0..rows {
            for x in 0..WIDE {
                if let Some((k, i)) = written(whole, cut, x, y) {
                    assert!(seen.insert((k, i)));
                    l.bytes[y * WIDE + x] = ((k * 7 + i) % 251) as u8;
                }
            }
        }
        let code = |k: usize, i: usize| ((k * 7 + i) % 251) as u8;
        let n = lines(whole);
        assert_eq!(l.along(0, 5, true, 3), code(5, 3));
        assert_eq!(l.along(0, 7, false, 31), code(1080 + 7, 31));
        assert_eq!(l.middle(0, 2, 7), code(1920 + 1080 + 7, 2));
        assert_eq!(l.along(1, 815, true, 0), code(n + 815, 0));
        assert_eq!(l.along(1, 1919, false, 1), code(n + 816 + 1919, 1));
        assert_eq!(l.middle(1, 31, 0), code(n + 1920 + 816, 31));
        assert_eq!(seen.len(), (n + lines(cut.unwrap())) * ACROSS);
    }

    #[test]
    fn a_4k_picture_and_its_cut_fit_a_target_of_4096_rows() {
        assert!(rows([0, 0, 3840, 2160], Some([0, 0, 3840, 2160])) <= 4096);
        assert_eq!(rows([0, 0, 0, 0], None), 0);
    }

    #[test]
    fn what_came_back_is_swapped_out_once() {
        let looks = Looks::default();
        let mut l = Looked::default();
        assert!(!looks.take(&mut l));
        looks.put([1, 2, 3, 4], None, &[9; 10]);
        assert!(looks.take(&mut l));
        assert_eq!((l.whole, l.bytes.len()), ([1, 2, 3, 4], 10));
        assert!(!looks.take(&mut l));
        looks.put([0; 4], None, &[1; 4]);
        assert!(looks.take(&mut l));
        assert_eq!(l.bytes, [1; 4]);
    }
}
