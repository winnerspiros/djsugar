//! What is picked in the sound: made longer or shorter, moved along, taken from mark to mark, and walked by keys.

use std::ops::Range;

use super::Session;
use crate::state::{Key, Mods};

/// A change to what is picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Half or twice as long from its start.
    Half,
    Double,
    /// On (1) or back (-1) by its own length.
    Along(i8),
    /// The part between marks after or before it.
    Part(i8),
    /// One step of the grid from the cursor.
    Step,
    /// On from the cursor to the end, or back to the start.
    Rest,
    Before,
}

/// What `r` becomes in a sound of `n` frames; none when there is no room.
fn changed(r: &Range<usize>, n: usize, p: Pick) -> Option<Range<usize>> {
    let len = r.len();
    let to = match p {
        Pick::Half => r.start..r.start + len / 2,
        Pick::Double => r.start..(r.start + len * 2).min(n),
        Pick::Along(by) if by > 0 => r.end..r.end + len,
        Pick::Along(_) => r.start.checked_sub(len)?..r.start,
        _ => return None,
    };
    (to.end <= n && to.len() > 1).then_some(to)
}

impl Session {
    /// Picks as `p` asks; else says why not. `grid` is the frames of a step.
    pub(super) fn pick(&mut self, p: Pick, grid: f64) -> Result<(), &'static str> {
        let n = self.doc().len();
        let to = match (p, self.sel.clone()) {
            (Pick::Step, _) => {
                let to = self.cursor + grid.round().max(2.0) as usize;
                (to <= n).then_some(self.cursor..to).ok_or("There is not that much sound after the cursor")?
            }
            (Pick::Rest, s) => s.map_or(self.cursor, |r| r.start)..n,
            (Pick::Before, s) => 0..s.map_or(self.cursor, |r| r.end),
            (Pick::Part(by), s) => {
                let d = self.doc();
                match (s, by > 0) {
                    (None, _) => d.region_at(self.cursor),
                    (Some(r), true) if r.end < n => d.region_at(r.end),
                    (Some(r), false) if r.start > 0 => d.region_at(r.start - 1),
                    _ => return Err("There is no more that way"),
                }
            }
            (_, None) => return Err("Drag over a part first"),
            (_, Some(r)) => changed(&r, n, p).ok_or("There is no room for that")?,
        };
        if to.len() < 2 {
            return Err("There is nothing there");
        }
        (self.cursor, self.band) = (to.start, None);
        self.show(&to);
        self.sel = Some(to);
        Ok(())
    }

    /// Brings `r` into view when it is not, as near as it is seen now if it fits.
    pub(super) fn show(&mut self, r: &Range<usize>) {
        let (a, b) = (self.x_of(r.start), self.x_of(r.end));
        let (lo, hi) = (self.wave.x - 0.5, self.wave.x + self.wave.w + 0.5);
        if a >= lo && b <= hi {
            return;
        }
        if r.len() as f64 / self.per > f64::from(self.wave.w) {
            self.zoom_to(r);
        } else {
            let room = f64::from(self.wave.w) * self.per - r.len() as f64;
            self.view(r.start as f64 - room * 0.5, self.per);
        }
    }

    /// The selection from the end that stands still to `to`; with nothing picked, from the cursor.
    pub(super) fn extend(&mut self, to: usize) {
        let still = match &self.sel {
            // The nearer end is the one that moves, unless keys have been moving one already.
            Some(r) => self
                .anchor
                .filter(|a| *a == r.start || *a == r.end)
                .unwrap_or(if to.abs_diff(r.start) < to.abs_diff(r.end) { r.end } else { r.start }),
            None => self.cursor,
        };
        self.anchor = Some(still);
        self.sel = Some(still.min(to)..still.max(to)).filter(|r| r.len() > 1);
        self.cursor = self.sel.as_ref().map_or(still, |r| r.start);
    }

    /// The arrows, Home and End: they move the cursor, or with Shift the end of what is picked; with Alt a frame
    /// at a time, with Ctrl ten steps.
    pub(super) fn walk(&mut self, key: Key, m: Mods) {
        let n = self.doc().len();
        let moving = self.sel.as_ref().map(|r| if self.anchor == Some(r.end) { r.start } else { r.end });
        let from = match moving {
            Some(end) if m.shift => end,
            // Let go of, it leaves the cursor at the end the arrow points to.
            Some(_) => self.sel.as_ref().map_or(self.cursor, |r| if key == Key::Right { r.end } else { r.start }),
            None => self.cursor,
        };
        let by = match (m.alt, m.ctrl) {
            (true, _) => 1,
            (_, true) => (self.per * 100.0) as usize,
            _ => (self.per * 10.0) as usize,
        };
        let to = match key {
            Key::Home => 0,
            Key::End => n,
            Key::Left => from.saturating_sub(by.max(1)),
            Key::Right => (from + by.max(1)).min(n),
            _ => from,
        };
        self.band = None;
        if m.shift {
            if self.sel.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.extend(to);
        } else {
            (self.sel, self.anchor, self.cursor) = (None, None, to);
        }
        // The view follows what moves out of it.
        self.show(&(to..to));
    }
}

#[cfg(test)]
mod tests {
    use super::super::doc::Doc;
    use super::super::{Home, Session};
    use super::*;
    use djsugar_studio::Sample;
    use sugar_layout::Rect;

    fn session() -> Session {
        let mut doc = Doc::new(Sample::mono(1_000.0, vec![0.0; 1_000]));
        doc.marks = vec![300, 600];
        let mut e = Session::new(Home::Nowhere, "x".into(), doc);
        e.wave = Rect::new(0.0, 0.0, 500.0, 100.0);
        e.view(0.0, 0.0);
        e
    }

    #[test]
    fn a_pick_is_halved_doubled_moved_and_taken_from_mark_to_mark() {
        let mut e = session();
        assert!(e.pick(Pick::Half, 0.0).is_err(), "nothing is picked");
        e.cursor = 350;
        let mut go = |p, want: Range<usize>| {
            e.pick(p, 125.0).unwrap();
            assert_eq!(e.sel, Some(want), "{p:?}");
        };
        go(Pick::Step, 350..475);
        go(Pick::Double, 350..600);
        go(Pick::Half, 350..475);
        go(Pick::Along(1), 475..600);
        go(Pick::Along(-1), 350..475);
        go(Pick::Part(1), 300..600);
        go(Pick::Part(1), 600..1_000);
        go(Pick::Double, 600..1_000);
        go(Pick::Part(-1), 300..600);
        go(Pick::Rest, 300..1_000);
        go(Pick::Before, 0..1_000);
        assert!(e.pick(Pick::Part(1), 0.0).is_err() && e.pick(Pick::Along(1), 0.0).is_err());
        assert_eq!(e.sel, Some(0..1_000), "what cannot be done changes nothing");
    }

    #[test]
    fn arrows_walk_the_cursor_and_with_shift_pull_the_end_they_began_at() {
        let mut e = session();
        let shift = Mods { shift: true, ..Mods::default() };
        e.walk(Key::End, Mods::default());
        assert_eq!((e.cursor, e.sel.clone()), (1_000, None));
        e.cursor = 500;
        e.walk(Key::Right, shift);
        e.walk(Key::Right, shift);
        assert_eq!(e.sel, Some(500..540));
        for _ in 0..3 {
            e.walk(Key::Left, shift);
        }
        assert_eq!(e.sel, Some(480..500), "past where it began it goes on the other way");
        e.walk(Key::Left, Mods { alt: true, shift: true, ..Mods::default() });
        assert_eq!(e.sel, Some(479..500), "a frame at a time");
        e.walk(Key::Right, Mods { alt: true, ..Mods::default() });
        assert_eq!((e.cursor, e.sel.clone()), (501, None));
    }

    #[test]
    fn a_pick_out_of_view_is_brought_into_it() {
        let mut e = session();
        e.view(0.0, 0.2);
        e.cursor = 600;
        e.pick(Pick::Part(1), 0.0).unwrap();
        assert!(e.x_of(600) >= -0.5 && e.x_of(1_000) <= 500.5, "zoomed out to hold it");
        e.view(0.0, 0.2);
        (e.sel, e.cursor) = (None, 900);
        e.pick(Pick::Step, 20.0).unwrap();
        assert!((e.per - 0.2).abs() < 1e-9 && e.x_of(900) >= 0.0 && e.x_of(920) <= 500.0, "moved, as near as before");
    }
}
