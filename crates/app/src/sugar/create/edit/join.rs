//! Joins that do not click: where a cut or a paste makes the sound jump, what came before runs on into what comes
//! after for a few milliseconds, out of the sound each side has past the cut.

use djsugar_studio::Sample;

use super::doc::{Doc, Piece, whole};

/// How long the two sides run into each other, in seconds.
const OVER: f32 = 0.004;
/// The frames beside a join that tell how fast the sound moves there anyway.
const BESIDE: usize = 32;

/// Frame `i` of a piece, before or past its ends too: its buffer's own sound there, or the piece mirrored where the
/// buffer has no more.
fn beyond(p: &Piece, i: isize) -> [f32; 2] {
    let n = p.buf.s.len() as isize;
    let mut k = p.from as isize + i;
    if k < 0 {
        k = -1 - k;
    } else if k >= n {
        k = 2 * n - 1 - k;
    }
    let k = k.clamp(0, n - 1) as usize;
    [p.buf.s.left[k], p.buf.s.right[k]]
}

/// How far one frame is from another, on the side where it is most.
fn step(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs())
}

impl Doc {
    /// The pieces that meet at frame `at`, when two do.
    fn meeting(&self, at: usize) -> Option<(&Piece, &Piece)> {
        let mut end = 0;
        self.pieces.windows(2).find_map(|w| {
            end += w[0].len;
            (end == at).then_some((&w[0], &w[1]))
        })
    }

    /// Whether the sound jumps at `at` by more than it moves beside it.
    fn jumps(&self, at: usize) -> bool {
        let Some((a, b)) = self.meeting(at) else { return false };
        let last = a.len as isize - 1;
        let usual = |p: &Piece, from: isize, to: isize| {
            (from.max(1)..to.min(p.len as isize)).map(|i| step(beyond(p, i - 1), beyond(p, i))).fold(0.0, f32::max)
        };
        let beside = usual(a, last - BESIDE as isize, last + 1).max(usual(b, 1, BESIDE as isize));
        step(beyond(a, last), beyond(b, 0)) > (beside * 1.5).max(1e-3)
    }

    /// Leads the sound before `at` into the sound after it when the two do not meet; false when there was no need.
    pub fn soften(&mut self, at: usize) -> bool {
        if !self.jumps(at) {
            return false;
        }
        let Some((a, b)) = self.meeting(at) else { return false };
        let half = ((self.rate * OVER * 0.5) as usize).min(a.len).min(b.len);
        if half == 0 {
            return false;
        }
        let (n, h) = (half * 2, half as isize);
        let both = (0..n).map(|i| {
            let k = i as isize - h;
            let (x, y) = (beyond(a, a.len as isize + k), beyond(b, k));
            let t = (i as f32 + 0.5) / n as f32;
            let t = t * t * (3.0 - 2.0 * t);
            (x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t)
        });
        let (left, right) = both.unzip();
        self.replace(at - half..at + half, whole(Sample { rate: self.rate, left, right }));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn tone(n: usize) -> Sample {
        Sample::mono(RATE, (0..n).map(|i| (i as f32 * 0.02).sin() * 0.5).collect())
    }

    fn worst(d: &Doc) -> f32 {
        d.read(0..d.len()).left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn a_cut_that_jumps_is_led_over_and_nothing_else_moves() {
        let mut d = Doc::new(tone(48_000));
        d.marks = vec![9_990, 30_000];
        d.replace(10_050..20_130, Vec::new());
        assert!(worst(&d) > 0.1, "it clicks: {}", worst(&d));
        let (n, was) = (d.len(), d.read(0..d.len()));
        assert!(d.soften(10_050));
        assert!(worst(&d) < 0.03, "{}", worst(&d));
        assert_eq!((d.len(), d.marks.clone()), (n, vec![9_990, 19_920]));
        let now = d.read(0..n);
        assert_eq!((&now.left[..9_950], &now.left[10_150..]), (&was.left[..9_950], &was.left[10_150..]));
        assert!(!d.soften(10_050), "once is enough");
    }

    #[test]
    fn a_join_with_nothing_past_its_ends_is_led_over_too() {
        let mut d = Doc::new(Sample::mono(RATE, vec![0.5; 1_000]));
        d.replace(1_000..1_000, whole(Sample::mono(RATE, vec![-0.5; 1_000])));
        assert!(d.soften(1_000) && worst(&d) < 0.02, "{}", worst(&d));
    }

    #[test]
    fn a_join_that_meets_is_left_as_it_is() {
        let mut d = Doc::new(tone(10_000));
        let clip = d.slice(4_000..5_000);
        d.replace(4_000..5_000, clip);
        let was = d.clone();
        assert!(!d.soften(4_000) && !d.soften(0) && !d.soften(10_000) && !d.soften(77));
        assert_eq!(d, was);
    }
}
