//! A picture drawn in place is never read by the CPU: the GPU reads its brightness along the lines its black bars
//! are looked for on (each line's `ACROSS` samples, then the middle's grid) and hands them back a few frames on.
//! All its lines are read, or once its bars hold still, only a few at each edge of them.

use std::sync::atomic::{AtomicU32, Ordering};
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

/// The lines read in a rectangle: for the top, foot, left and right, the first line read counted from that edge
/// and how many after it; then the middle's grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub rect: Rect,
    pub spans: [[u32; 2]; 4],
}

impl Part {
    /// Every row and column of `rect`.
    pub fn all(rect: Rect) -> Self {
        Self { rect, spans: [[0, rect[3]], [0, 0], [0, rect[2]], [0, 0]] }
    }

    fn spanned(&self) -> usize {
        self.spans.iter().map(|s| s[1] as usize).sum()
    }

    /// Lines read: those of the spans, then the middle's grid; none in a rectangle of no size.
    pub fn lines(&self) -> usize {
        let [_, _, w, h] = self.rect;
        if w == 0 || h == 0 { 0 } else { self.spanned() + MIDDLE }
    }

    /// Where row `n` (`across`) or column `n` is among the lines read, if it is.
    fn line(&self, n: usize, across: bool) -> Option<usize> {
        let [_, _, w, h] = self.rect.map(|v| v as usize);
        let (first, len) = if across { (0, h) } else { (2, w) };
        let before: usize = self.spans[..first].iter().map(|s| s[1] as usize).sum();
        let [s0, c0] = self.spans[first].map(|v| v as usize);
        let [s1, c1] = self.spans[first + 1].map(|v| v as usize);
        let e = len.checked_sub(n + 1)?;
        if (s0..s0 + c0).contains(&n) {
            Some(before + n - s0)
        } else if (s1..s1 + c1).contains(&e) {
            Some(before + c0 + e - s1)
        } else {
            None
        }
    }

    /// For film.wgsl: the rectangle, each span's start and each span's count.
    pub fn uniform(&self) -> [[f32; 4]; 3] {
        [self.rect.map(|v| v as f32), self.spans.map(|s| s[0] as f32), self.spans.map(|s| s[1] as f32)]
    }
}

/// Rows of the target that `whole`'s lines and `cut`'s take.
pub fn rows(whole: &Part, cut: Option<&Part>) -> usize {
    (whole.lines() + cut.map_or(0, Part::lines)).div_ceil(GROUPS)
}

/// Asked of the GPU with a picture drawn in place: lines in `whole`, the picture as decoded, and in `cut`, the
/// part of it shown, when that is less; read back into `to`. With no lines in `whole` nothing is read.
#[derive(Clone)]
pub struct Look {
    pub whole: Part,
    pub cut: Option<Part>,
    pub to: Arc<Looks>,
}

impl Look {
    pub fn rows(&self) -> usize {
        rows(&self.whole, self.cut.as_ref())
    }
}

impl std::fmt::Debug for Look {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Look").field("whole", &self.whole).field("cut", &self.cut).finish_non_exhaustive()
    }
}

/// The lines last read back for a decoder's pictures, swapped out by it with no copy or allocation; and how
/// tall its picture was last drawn on the screen.
#[derive(Debug, Default)]
pub struct Looks(Mutex<Looked>, AtomicU32);

impl Looks {
    /// Keeps `bytes`, the target's rows as the GPU wrote them, in place of what was not yet taken.
    pub fn put(&self, whole: Part, cut: Option<Part>, bytes: &[u8]) {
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

    /// The picture was drawn `px` pixels tall on the screen.
    pub fn drawn(&self, px: f32) {
        self.1.fetch_max(px.max(0.0) as u32, Ordering::Relaxed);
    }

    /// The tallest it was drawn since last asked, in pixels: 0 when not drawn.
    pub fn tallest(&self) -> u32 {
        self.1.swap(0, Ordering::Relaxed)
    }
}

/// One picture's lines as read back.
#[derive(Clone, Debug, Default)]
pub struct Looked {
    pub whole: Part,
    pub cut: Option<Part>,
    pub bytes: Vec<u8>,
    fresh: bool,
}

impl Looked {
    /// The lines read in `which` (0 the whole, 1 the cut).
    pub fn part(&self, which: usize) -> Option<&Part> {
        if which == 0 { Some(&self.whole) } else { self.cut.as_ref() }
    }

    fn at(&self, which: usize, k: usize, i: usize) -> u8 {
        let k = if which == 0 { k } else { self.whole.lines() + k };
        let rows = rows(&self.whole, self.cut.as_ref()).max(1);
        self.bytes.get(k % rows * WIDE + k / rows * ACROSS + i).copied().unwrap_or(0)
    }

    /// Sample `i` of row `n` (`across`) or column `n` of `which`, if that line was read.
    pub fn along(&self, which: usize, n: usize, across: bool, i: usize) -> Option<u8> {
        let k = self.part(which)?.line(n, across)?;
        Some(self.at(which, k, i))
    }

    /// Sample `i` of row `j` of the middle's grid of `which`.
    pub fn middle(&self, which: usize, i: usize, j: usize) -> u8 {
        let before = self.part(which).map_or(0, Part::spanned);
        self.at(which, before + j, i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What film.wgsl's `look_frame` reads at a texel, as it works it out: the part, its side (4 the middle),
    /// the line counted from that side's edge, and which sample of it.
    fn written(whole: &Part, cut: Option<&Part>, x: usize, y: usize) -> Option<(usize, usize, usize, usize)> {
        let rows = rows(whole, cut);
        if y >= rows {
            return None;
        }
        let mut k = x / ACROSS * rows + y;
        let (mut which, mut p) = (0, whole);
        if k >= whole.lines() {
            k -= whole.lines();
            (which, p) = (1, cut?);
        }
        if k >= p.lines() {
            return None;
        }
        for (side, span) in p.spans.iter().enumerate() {
            let [s, c] = span.map(|v| v as usize);
            if k < c {
                return Some((which, side, s + k, x % ACROSS));
            }
            k -= c;
        }
        Some((which, 4, k, x % ACROSS))
    }

    fn code(t: (usize, usize, usize, usize)) -> u8 {
        ((t.0 * 97 + t.1 * 31 + t.2 * 7 + t.3) % 251) as u8
    }

    fn check(whole: Part, cut: Option<Part>) {
        let mut l = Looked { whole, cut, ..Default::default() };
        let rows = rows(&whole, cut.as_ref());
        l.bytes = vec![0; rows * WIDE];
        let mut seen = std::collections::HashSet::new();
        for y in 0..rows {
            for x in 0..WIDE {
                if let Some(t) = written(&whole, cut.as_ref(), x, y) {
                    assert!(seen.insert(t));
                    l.bytes[y * WIDE + x] = code(t);
                }
            }
        }
        assert_eq!(seen.len(), (whole.lines() + cut.map_or(0, |c| c.lines())) * ACROSS);
        for (which, p) in [(0, whole), (1, cut.unwrap_or_default())] {
            if p.lines() == 0 {
                continue;
            }
            let [_, _, w, h] = p.rect.map(|v| v as usize);
            for (side, span) in p.spans.iter().enumerate() {
                let [s, c] = span.map(|v| v as usize);
                let len = if side < 2 { h } else { w };
                for e in s..s + c {
                    let n = if side % 2 == 0 { e } else { len - 1 - e };
                    assert_eq!(l.along(which, n, side < 2, 5), Some(code((which, side, e, 5))), "{which} {side} {e}");
                }
            }
            assert_eq!(l.middle(which, 3, 7), code((which, 4, 7, 3)));
        }
    }

    #[test]
    fn every_line_is_read_where_the_gpu_wrote_it() {
        check(Part::all([0, 0, 1920, 1080]), Some(Part::all([0, 132, 1920, 816])));
        check(Part::all([0, 0, 640, 360]), None);
    }

    #[test]
    fn thin_strips_are_read_where_the_gpu_wrote_them_and_others_are_not_read() {
        let whole = Part { rect: [0, 0, 1920, 1080], spans: [[126, 9], [126, 9], [0, 0], [0, 0]] };
        let cut = Part { rect: [0, 132, 1920, 816], spans: [[0, 8], [0, 8], [0, 8], [0, 8]] };
        check(whole, Some(cut));
        assert!(rows(&whole, Some(&cut)) * WIDE <= 10 * WIDE);
        let l = Looked { whole, cut: Some(cut), bytes: vec![1; 4096], ..Default::default() };
        assert_eq!(l.along(0, 125, true, 0), None);
        assert_eq!(l.along(0, 126, true, 0), Some(1));
        assert_eq!(l.along(0, 1080 - 1 - 134, true, 0), Some(1));
        assert_eq!(l.along(0, 500, true, 0), None);
        assert_eq!(l.along(0, 3, false, 0), None);
        assert_eq!(l.along(1, 1919, false, 0), Some(1));
    }

    #[test]
    fn a_4k_picture_and_its_cut_fit_a_target_of_4096_rows() {
        let all = Part::all([0, 0, 3840, 2160]);
        assert!(rows(&all, Some(&all)) <= 4096);
        assert_eq!(rows(&Part::default(), None), 0);
    }

    #[test]
    fn what_came_back_is_swapped_out_once() {
        let looks = Looks::default();
        let mut l = Looked::default();
        assert!(!looks.take(&mut l));
        looks.put(Part::all([1, 2, 3, 4]), None, &[9; 10]);
        assert!(looks.take(&mut l));
        assert_eq!((l.whole.rect, l.bytes.len()), ([1, 2, 3, 4], 10));
        assert!(!looks.take(&mut l));
        looks.put(Part::default(), None, &[1; 4]);
        assert!(looks.take(&mut l));
        assert_eq!(l.bytes, [1; 4]);
    }

    #[test]
    fn the_tallest_draw_is_told_once() {
        let looks = Looks::default();
        looks.drawn(90.0);
        looks.drawn(400.0);
        looks.drawn(120.0);
        assert_eq!((looks.tallest(), looks.tallest()), (400, 0));
    }
}
