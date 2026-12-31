//! Time moved by hand: every mark can be dragged to where it is to be, and the sound between two marks is stretched or
//! squeezed to follow. What is drawn meanwhile is the sound as it will be.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::super::{Create, kit, say};
use super::doc::{Doc, Peak};
use super::{Ed, NEAR, Par, Session};
use crate::create::look;
use crate::state::State;
use crate::sugar::fade;

/// The most a part is stretched or squeezed by hand.
const MOST: usize = 4;

/// Where frame `at` is once `pins` are where they go: on the straight way between two, at its own pace past them.
fn place(pins: &[(usize, usize)], at: usize) -> usize {
    let i = pins.partition_point(|p| p.0 <= at);
    match (i.checked_sub(1).map(|k| pins[k]), pins.get(i)) {
        (Some(a), Some(b)) => a.1 + ((at - a.0) as f64 * (b.1 - a.1) as f64 / (b.0 - a.0).max(1) as f64) as usize,
        (Some(a), None) => a.1 + (at - a.0),
        (None, Some(b)) => (at as f64 * b.1 as f64 / b.0.max(1) as f64) as usize,
        (None, None) => at,
    }
}

/// The marks, names and loop of `from` put in `to`, the same sound with `pins` where they went.
pub(super) fn carry(from: &Doc, pins: &[(usize, usize)], to: &mut Doc) {
    to.marks = from.marks.iter().map(|m| place(pins, *m)).collect();
    to.marks.dedup();
    to.names = from.names.iter().map(|(m, n)| (place(pins, *m), n.clone())).collect();
    to.looped = from.looped.clone().map(|mut l| {
        l.span = place(pins, l.span.start)..place(pins, l.span.end);
        l
    });
}

impl Session {
    /// The marks with where each goes, while they are warped.
    fn pins(&self) -> Vec<(usize, usize)> {
        let to = self.warp.as_deref().unwrap_or_default();
        self.doc().marks.iter().copied().zip(to.iter().copied()).collect()
    }

    /// The mark whose line, where it is to be, is under a finger at `x`.
    pub(super) fn pin_at(&self, x: f32) -> Option<usize> {
        let off = self.warp.as_deref()?.iter().map(|m| (self.x_of(*m) - x).abs()).enumerate();
        off.min_by(|a, b| a.1.total_cmp(&b.1)).filter(|n| n.1 < NEAR * 1.5).map(|n| n.0)
    }

    /// Mark `i` to be at `to`, as far as the parts either side of it may be stretched.
    pub(super) fn drag_pin(&mut self, i: usize, to: usize) {
        let marks = &self.doc().marks;
        let (Some(&own), before, next) = (marks.get(i), i.checked_sub(1).map(|k| marks[k]), marks.get(i + 1).copied())
        else {
            return;
        };
        let Some(all) = &mut self.warp else { return };
        let (was, at) = before.zip(i.checked_sub(1).and_then(|k| all.get(k)).copied()).unwrap_or((0, 0));
        let (mut lo, mut hi) = (at + (own - was) / MOST, at + (own - was) * MOST);
        if let Some((next, there)) = next.zip(all.get(i + 1).copied()) {
            lo = lo.max(there.saturating_sub((next - own) * MOST));
            hi = hi.min(there.saturating_sub((next - own).div_ceil(MOST)));
        }
        if let Some(m) = all.get_mut(i) {
            *m = to.clamp(lo, hi.max(lo));
        }
    }

    /// The sound as it will be, with every mark where it goes and a line back to where it was.
    pub(super) fn warped(&self, p: &mut Painter, r: Rect) {
        let n = self.doc().len();
        let mut pins = self.pins();
        // The ends are pins too: the start where it is, the end after the last at its own pace.
        if pins.first().is_none_or(|q| q.0 > 0) {
            pins.insert(0, (0, 0));
        }
        let end = place(&pins, n);
        pins.push((n, end));
        let (mid, tall) = (r.y + r.h * 0.5, r.h * 0.46);
        p.rect(r.x, mid - 0.5, r.w, 1.0, 0.0, kit::LINE_SOFT);
        let mut cols: Vec<Peak> = Vec::new();
        for (k, w) in pins.windows(2).enumerate() {
            let (a, b) = (w[0], w[1]);
            let (x0, x1) = (self.x_of(a.1).max(r.x), self.x_of(b.1).min(r.x + r.w));
            if x1 <= x0 || b.1 <= a.1 {
                continue;
            }
            // Old frames to a new one here.
            let pace = (b.0 - a.0) as f64 / (b.1 - a.1) as f64;
            let first = a.0 as f64 + (self.from + f64::from(x0 - r.x) * self.per - a.1 as f64) * pace;
            self.doc().columns(first.max(0.0), self.per * pace, (x1 - x0).ceil() as usize, &mut cols);
            let tint = if k % 2 == 0 { kit::AUDIO } else { look::mix(kit::AUDIO, kit::TEXT, 0.35) };
            for (i, c) in cols.iter().enumerate() {
                let (lo, hi) = (c[0].min(c[2]).max(-1.0), c[1].max(c[3]).min(1.0));
                let top = mid - hi * tall;
                p.rect(x0 + i as f32, top, 1.0, ((hi - lo) * tall).max(1.0), 0.0, tint);
            }
        }
        for (i, (was, to)) in self.pins().into_iter().enumerate() {
            let x = self.x_of(to);
            if x < r.x || x > r.x + r.w {
                continue;
            }
            let held = matches!(self.grab, Some(super::Grab::Pin(k)) if k == i);
            let tint = if was == to { kit::AUDIO } else { kit::AUTO };
            p.rect(x - 1.0, r.y, 2.0, r.h, 0.0, if held { look::HEAD } else { tint });
            // Something to take hold of, a finger wide.
            p.rect(x - 7.0, mid - 16.0, 14.0, 32.0, kit::R2, if held { look::HEAD } else { tint });
            p.rect(x - 2.5, mid - 7.0, 1.0, 14.0, 0.0, kit::INK0);
            p.rect(x + 1.5, mid - 7.0, 1.0, 14.0, 0.0, kit::INK0);
            if was != to {
                let from = self.x_of(was).clamp(r.x, r.x + r.w);
                p.line((from, r.y + 5.0), (x, r.y + 5.0), 1.5, fade(tint, 0xa0));
                p.disc(from, r.y + 5.0, 2.5, tint, tint);
            }
        }
    }
}

impl Create {
    pub(super) fn warp_press(&mut self, s: &mut State, t: Ed) {
        let step = self.project.seconds_per_step();
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        if t == Ed::Warp {
            if e.warp.is_none() && e.doc().marks.is_empty() {
                return say(s, "Mark what is to be moved first: Hits, Beats or Mark, on Slice".into());
            }
            e.warp = if e.warp.is_some() { None } else { Some(e.doc().marks.clone()) };
            (e.sel, e.band, e.drawing_level) = (None, None, None);
            return;
        }
        // Each mark to the nearest line of the grid, in order: one that has none left to go to stays between.
        let per = step * f64::from(e.val(Par::Grid).exp2()) * f64::from(e.doc().rate);
        let marks = e.doc().marks.clone();
        e.warp = Some(marks.clone());
        for (i, m) in marks.iter().enumerate() {
            e.drag_pin(i, ((*m as f64 / per).round() * per) as usize);
        }
        // Those held up by a later one that has since moved get there now.
        for (i, m) in marks.iter().enumerate().rev() {
            e.drag_pin(i, ((*m as f64 / per).round() * per) as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Cr;
    use super::super::super::SOUND;
    use super::super::{Act, Home};
    use super::*;
    use crate::state::View;
    use djsugar_studio::Sample;

    const RATE: usize = 8_000;

    #[test]
    fn a_place_goes_with_the_pins_either_side_of_it() {
        let pins = [(100, 200), (300, 300)];
        assert_eq!([50, 100, 200, 300, 400].map(|at| place(&pins, at)), [100, 200, 250, 300, 400]);
        assert_eq!(place(&[], 7), 7);
    }

    #[test]
    fn hits_played_late_are_put_on_the_grid_with_their_names() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SOUND;
        s.create.project.bpm = 120.0;
        let mut x = vec![0.0; RATE * 2];
        let late = [4_300, 7_800, 12_250];
        for at in late {
            for i in 0..200 {
                x[at + i] = (i as f32 * 0.9).sin() * 0.8 * (-(i as f32) / 40.0).exp();
            }
        }
        let mut d = Doc::new(Sample::mono(RATE as f32, x));
        d.marks = late.to_vec();
        d.call(7_800, "Two");
        s.create.editor.open = Some(Box::new(Session::new(Home::Nowhere, "Late".into(), d)));
        let press = |s: &mut State, t: Ed| s.create_press(Cr::Edit(t), (0.0, 0.0));
        s.create.editor.open.as_deref_mut().unwrap().tab = 2;
        press(&mut s, Ed::Warp);
        press(&mut s, Ed::ToGrid);
        super::super::super::tests::paint_at(&mut s, 900.0, 420.0);
        let e = s.create.editor.open.as_deref_mut().unwrap();
        assert_eq!(e.warp.as_deref(), Some([4_000, 8_000, 12_000].as_slice()), "a beat is 4000 frames");
        // Dragged on, one stops where its neighbour's part would be squeezed too far.
        e.drag_pin(1, 100_000);
        assert_eq!(e.warp.as_ref().unwrap()[1], 12_000 - (12_250 - 7_800usize).div_ceil(MOST));
        e.drag_pin(1, 8_000);
        press(&mut s, Ed::Do(Act::Warp));
        for _ in 0..2_000 {
            s.with_create(|c, s| c.ed_tick(s));
            if s.create.editor.open.as_ref().unwrap().job.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let e = s.create.editor.open.as_deref_mut().unwrap();
        assert!(e.warp.is_none());
        let d = e.doc();
        assert_eq!((d.marks.clone(), d.name_at(8_000)), (vec![4_000, 8_000, 12_000], Some("Two")));
        assert_eq!(d.len(), RATE * 2 - 250);
        let y = d.read(0..d.len()).left;
        for at in [4_000usize, 8_000, 12_000] {
            let top = (at - 1_500..at + 1_500).max_by(|&a, &b| y[a].abs().total_cmp(&y[b].abs())).unwrap();
            assert!(top.abs_diff(at) < 200, "{top} for {at}");
        }
    }
}
