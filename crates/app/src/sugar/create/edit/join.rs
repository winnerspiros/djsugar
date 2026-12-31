//! Joins that do not click: where a cut or a paste makes the sound jump, what came before runs on into what comes
//! after for a few milliseconds, out of the sound each side has past the cut.

use std::sync::Arc;

use djsugar_studio::Sample;

use super::doc::{Doc, Piece, whole};

/// How long the two sides run into each other when only a click is to go, in seconds.
pub const OVER: f32 = 0.004;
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
        self.jumps(at) && self.blend(at, OVER)
    }

    /// Joins the sound before `at` and after it as was asked: over `secs`, or, that being short, only when they jump.
    pub fn lead(&mut self, at: usize, secs: f32) -> bool {
        if secs <= OVER { self.soften(at) } else { self.blend(at, secs) }
    }

    /// Runs the sound before `at` into the sound after it over `secs`, as long as there is more of both past the
    /// cut; as loud all the way, however alike the two are.
    fn blend(&mut self, at: usize, secs: f32) -> bool {
        let Some((a, b)) = self.meeting(at) else { return false };
        // Sound cut from one place that meets again has nothing to be led over.
        if Arc::ptr_eq(&a.buf, &b.buf) && a.from + a.len == b.from {
            return false;
        }
        let least = (self.rate * OVER * 0.5) as usize;
        let more = (a.buf.s.len() - a.from - a.len).min(b.from).max(least);
        let half = ((self.rate * secs * 0.5) as usize).min(more).min(a.len).min(b.len);
        if half == 0 {
            return false;
        }
        let (n, h) = (half * 2, half as isize);
        let pair = |i: usize| {
            let k = i as isize - h;
            (beyond(a, a.len as isize + k), beyond(b, k))
        };
        let (mut aa, mut bb, mut ab) = (0.0f32, 0.0f32, 0.0f32);
        for (x, y) in (0..n).map(pair) {
            aa += x[0] * x[0] + x[1] * x[1];
            bb += y[0] * y[0] + y[1] * y[1];
            ab += x[0] * y[0] + x[1] * y[1];
        }
        // Sounds that are one and the same add up by their level, others by their power.
        let alike = if aa * bb > 0.0 { (ab / (aa * bb).sqrt()).clamp(0.0, 1.0) } else { 1.0 };
        let both = (0..n).map(|i| {
            let (x, y) = pair(i);
            let t = (i as f32 + 0.5) / n as f32;
            let t = t * t * (3.0 - 2.0 * t);
            let u = 1.0 - t;
            let g = 1.0 / (u * u + t * t + 2.0 * u * t * alike).sqrt();
            ((x[0] * u + y[0] * t) * g, (x[1] * u + y[1] * t) * g)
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

    #[test]
    fn a_long_join_blends_the_sound_past_both_cuts_as_loud_all_the_way() {
        let mut noise = djsugar_studio::dsp::Noise::default();
        let x: Vec<f32> = (0..96_000).map(|_| noise.white() * 0.5).collect();
        let mut d = Doc::new(Sample::mono(RATE, x.clone()));
        d.replace(40_000..60_000, Vec::new());
        assert!(d.lead(40_000, 0.2) && d.len() == 76_000);
        let out = d.read(0..d.len()).left;
        assert_eq!((&out[..35_200], &out[44_800..]), (&x[..35_200], &x[64_800..]));
        let power = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
        let (mid, own) = (power(&out[39_000..41_000]), power(&x));
        assert!((mid / own - 1.0).abs() < 0.15, "{mid} beside {own}");
        // The same sound after itself keeps its level too.
        let mut d =
            Doc::new(Sample::mono(RATE, (0..96_000).map(|i| (i as f32 * 0.02 * std::f32::consts::PI).sin()).collect()));
        d.replace(40_000..60_000, Vec::new());
        assert!(d.lead(40_000, 0.2));
        assert!(d.read(35_000..45_000).left.iter().all(|v| v.abs() <= 1.001));
        // With only a little left past the cut, it takes that little.
        let mut d = Doc::new(Sample::mono(RATE, x));
        d.replace(40_000..95_000, Vec::new());
        assert!(d.lead(40_000, 1.0) && d.len() == 41_000);
        let clip = d.slice(0..10_000);
        let mut d = Doc::new(Sample::mono(RATE, vec![0.1; 10_000]));
        d.replace(0..0, clip);
        assert!(d.lead(10_000, 1.0));
        assert_eq!(d.read(10_096..10_097).left[0], 0.1, "nothing comes before its start, so it is only a moment");
    }
}
