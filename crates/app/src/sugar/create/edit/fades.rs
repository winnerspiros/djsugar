//! Fades: how one is shaped, and the two handles at the top of what is picked that pull one in by hand, along for
//! its length and up or down for its bend.

use std::ops::Range;

use djsugar_studio::Sample;
use djsugar_studio::automation::Ease;
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::view::LEVEL;
use super::{Grab, Op, PARS, Par, Session, Want, kit};
use crate::sugar::fade;

/// A fade in, or out: from or to `floor` of the sound's level, along `ease`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    pub out: bool,
    pub ease: Ease,
    pub floor: f32,
}

impl Fade {
    /// The level at share `t` of it.
    pub fn at(&self, t: f32) -> f32 {
        let up = if self.out { 1.0 - t } else { t };
        self.floor + (1.0 - self.floor) * self.ease.at(up)
    }

    pub fn put_on(&self, s: &mut Sample) {
        let n = s.len().max(1) as f32;
        for (i, (l, r)) in s.left.iter_mut().zip(&mut s.right).enumerate() {
            // The end that is quiet lies on the floor itself.
            let g = self.at((i as f32 + if self.out { 1.0 } else { 0.0 }) / n);
            *l *= g;
            *r *= g;
        }
    }
}

/// How far from a handle's middle it is taken, how far in from the corner one at rest stands, and how far down.
const REACH: f32 = 24.0;
const INSET: f32 = 24.0;
const DOWN: f32 = 22.0;
/// A fade under this many points long, let go of, is none.
const LEAST: f32 = 6.0;

impl Session {
    /// The fade the buttons and handles make, as it is set.
    pub(super) fn fade(&self, out: bool) -> Fade {
        let bend = self.val(Par::Bend) / 100.0;
        let ease = if self.s_curve { Ease::Smooth(bend) } else { Ease::Curve(bend) };
        Fade { out, ease, floor: self.val(Par::Floor) / 100.0 }
    }

    /// Where the handles stand now: over the levels alone, with nothing being drawn and room between them.
    pub(super) fn handles(&self) -> Option<[(f32, f32); 2]> {
        if self.tab != LEVEL || self.drawing_level.is_some() || self.spectral || self.doc().is_empty() {
            return None;
        }
        let r = self.span();
        let (lo, hi) = (self.wave.x, self.wave.x + self.wave.w);
        let (a, b) = (self.x_of(r.start).max(lo), self.x_of(r.end).min(hi));
        let y = self.wave.y + DOWN;
        (b - a >= 2.0 * (INSET + REACH)).then_some([(a + INSET, y), (b - INSET, y)])
    }

    /// Takes the handle at `(x, y)`; false when none is there.
    pub(super) fn take_fade(&mut self, (x, y): (f32, f32)) -> bool {
        let Some(all) = self.handles() else { return false };
        let near = |h: &(f32, f32)| (h.0 - x).hypot(h.1 - y);
        let k = usize::from(near(&all[1]) < near(&all[0]));
        if near(&all[k]) > REACH {
            return false;
        }
        self.grab = Some(Grab::Fade { out: k == 1, len: 0, bend: self.val(Par::Bend) });
        true
    }

    /// The held handle pulled from `tap` to `(x, y)`.
    pub(super) fn pull_fade(&mut self, tap: (f32, f32), (x, y): (f32, f32)) {
        let Some(Grab::Fade { out, bend, .. }) = self.grab else { return };
        let r = self.span();
        let to = self.snapped(self.frame_at(x)).clamp(r.start, r.end);
        let len = if (x - tap.0).abs() < LEAST { 0 } else { if out { r.end - to } else { to - r.start } };
        let (_, _, lo, hi) = PARS[Par::Bend as usize];
        // A little slack, so a pull along does not bend it.
        let dy = tap.1 - y;
        let dy = dy - dy.clamp(-12.0, 12.0);
        self.vals[Par::Bend as usize] = (bend - (dy / 1.5).round()).clamp(lo, hi);
        self.grab = Some(Grab::Fade { out, len, bend });
    }

    /// The span the held handle would fade.
    fn drawn_in(&self) -> Option<(bool, Range<usize>)> {
        let Some(Grab::Fade { out, len, .. }) = self.grab else { return None };
        let r = self.span();
        let part = if out { r.end - len.min(r.len())..r.end } else { r.start..r.start + len.min(r.len()) };
        (part.len() > 1).then_some((out, part))
    }

    /// Lets the handle go, and fades what it was pulled over.
    pub(super) fn drop_fade(&mut self) {
        if let Some((out, span)) = self.drawn_in().filter(|_| self.job.is_none()) {
            let want = if self.first { Want::Try } else { Want::Apply };
            // It is one fade, whatever is marked under it.
            let each = std::mem::take(&mut self.each);
            self.work_on(Op::Fade(self.fade(out)), want, span);
            self.each = each;
        }
    }

    /// The handles, and the fade being pulled with its curve.
    pub(super) fn draw_fades(&self, p: &mut Painter, wave: Rect) {
        let Some(at) = self.handles() else { return };
        let held = match self.grab {
            Some(Grab::Fade { out, .. }) => Some(usize::from(out)),
            _ => None,
        };
        if let Some((out, r)) = self.drawn_in() {
            let f = self.fade(out);
            let (a, b) = (self.x_of(r.start).max(wave.x), self.x_of(r.end).min(wave.x + wave.w));
            let whole = (self.x_of(r.start), self.x_of(r.end));
            let y = |x: f32| wave.y + (1.0 - f.at((x - whole.0) / (whole.1 - whole.0).max(1e-3))) * wave.h;
            // What is taken off is shaded, a strip every few points under the curve's own.
            let n = ((b - a) / 4.0).ceil().max(1.0) as usize;
            let step = (b - a) / n as f32;
            for i in 0..n {
                let (x, to) = (a + i as f32 * step, a + (i + 1) as f32 * step);
                p.rect(x, wave.y, step, (y((x + to) * 0.5) - wave.y).max(0.0), 0.0, fade(kit::INK0, 0xa0));
                p.line((x, y(x)), (to, y(to)), 2.0, kit::SUGAR);
            }
        }
        for (k, &(x, y)) in at.iter().enumerate() {
            let x = match self.drawn_in() {
                Some((_, r)) if held == Some(k) => {
                    self.x_of(if k == 0 { r.end } else { r.start }).clamp(wave.x, wave.x + wave.w)
                }
                _ => x,
            };
            let on = held == Some(k);
            // Pulled, a handle may pass the other.
            if held.is_some() && !on {
                continue;
            }
            p.outlined(x - 13.0, y - 13.0, 26.0, 26.0, 13.0, if on { kit::SUGAR } else { kit::INK4 }, 1.0, kit::TEXT3);
            let mark = if k == 0 { kit::Icon::Fade } else { kit::Icon::FadeOut };
            kit::icon(p, (x, y), 7.0, mark, if on { kit::INK0 } else { kit::TEXT });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::doc::Doc;
    use super::super::{Home, Session};
    use super::*;

    #[test]
    fn a_fade_goes_from_its_floor_to_the_whole_level_and_back() {
        let on = |f: Fade| {
            let mut s = Sample::mono(1_000.0, vec![1.0; 100]);
            f.put_on(&mut s);
            s.left
        };
        let up = on(Fade { out: false, ease: Ease::LINE, floor: 0.0 });
        assert!(up[0] == 0.0 && (up[50] - 0.5).abs() < 1e-6 && up[99] > 0.98);
        let down = on(Fade { out: true, ease: Ease::LINE, floor: 0.0 });
        assert!(down[99] == 0.0 && down[0] > 0.98);
        let half = on(Fade { out: true, ease: Ease::LINE, floor: 0.5 });
        assert!((half[99] - 0.5).abs() < 1e-6 && (half[49] - 0.75).abs() < 1e-3, "it stops half way down");
        let late = on(Fade { out: false, ease: Ease::Curve(0.6), floor: 0.0 });
        assert!(late[50] < 0.25 && late.windows(2).all(|w| w[1] >= w[0]), "bent, it comes late");
    }

    #[test]
    fn a_handle_is_pulled_along_for_the_length_and_down_for_the_bend() {
        let doc = Doc::new(Sample::mono(1_000.0, vec![1.0; 1_000]));
        let mut e = Session::new(Home::Nowhere, "x".into(), doc);
        e.wave = Rect::new(0.0, 0.0, 500.0, 200.0);
        e.view(0.0, 0.0);
        e.snap = super::super::Snap::Off;
        assert!(!e.take_fade((INSET, DOWN)), "only over the levels");
        e.tab = 1;
        assert!(!e.take_fade((250.0, DOWN)));
        assert!(e.take_fade((500.0 - INSET, DOWN)));
        let was = e.val(Par::Bend);
        e.pull_fade((500.0 - INSET, DOWN), (400.0, DOWN + 8.0));
        assert_eq!((e.drawn_in(), e.val(Par::Bend)), (Some((true, 800..1_000)), was));
        e.pull_fade((500.0 - INSET, DOWN), (350.0, DOWN + 42.0));
        assert_eq!((e.drawn_in(), e.val(Par::Bend)), (Some((true, 700..1_000)), was + 20.0));
        e.pull_fade((500.0 - INSET, DOWN), (500.0 - INSET, DOWN));
        assert_eq!(e.drawn_in(), None, "put back, it fades nothing");
        e.sel = Some(0..100);
        assert!(e.handles().is_none(), "no room for two");
    }
}
