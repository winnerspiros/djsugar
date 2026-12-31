//! What a touch on the piano roll's notes meets: hits put in the cells passed, notes drawn to the edges of those
//! around them, and where a slice falls.

use super::Create;
use super::pianoroll::{Hold, Mode, NOTES_SNAP, Part, Roll};
use crate::create::{Note, STEP};

/// How near an edge, in pixels, a note is drawn to it.
const PULL: f32 = 10.0;

/// What the view zooms to when asked.
pub const ZOOMS: [&str; 6] = ["In", "Out", "One bar", "Four bars", "Chosen notes", "Back"];
pub const ZOOM_CHOSEN: u8 = 4;
pub const ZOOM_BACK: u8 = 5;

impl Roll {
    /// Keeps the view as it is, for Back.
    pub(super) fn keep_view(&mut self) {
        let g = self.grid;
        self.viewed = Some((g.px, g.row, g.x0, g.y0));
    }
}

/// The notes `sel` of `notes` stretched as one, so that the end `part` of note `i` goes `by` ticks along while the
/// far side of them all stays: their starts and lengths alike.
pub(super) fn stretch(notes: &mut [Note], sel: &[usize], i: usize, part: Part, by: f32) {
    let end = |n: &Note| n.at + n.len;
    let first = sel.iter().map(|&k| notes[k].at).min().unwrap_or(0) as f32;
    let last = sel.iter().map(|&k| end(&notes[k])).max().unwrap_or(0) as f32;
    let (still, pulled) = if part == Part::Start { (last, notes[i].at as f32) } else { (first, end(&notes[i]) as f32) };
    let was = pulled - still;
    if was == 0.0 {
        return;
    }
    // Neither turned about nor pushed before the start.
    let most = if part == Part::Start && first < still { still / (still - first) } else { f32::MAX };
    let k = ((was + by) / was).clamp(1.0 / 64.0, most.max(1.0 / 64.0));
    for &n in sel {
        let n = &mut notes[n];
        let to = |t: u32| (still + (t as f32 - still) * k).round().max(0.0) as u32;
        let (a, b) = (to(n.at), to(end(n)));
        (n.at, n.len) = (a, (b.saturating_sub(a)).max(1));
    }
}

impl Create {
    /// Zooms as entry `n` of [`ZOOMS`] says: about the middle, to bars from the one the view starts in, to the
    /// chosen notes with a little room round them, or to the view before that.
    pub(super) fn roll_zoom_to(&mut self, n: u8) {
        let g = self.roll.grid;
        let was = self.roll.viewed;
        self.roll.keep_view();
        let bar = self.project.bar_steps().max(1) as f32;
        match n {
            0 | 1 => {
                let by = if n == 0 { 1.6 } else { 1.0 / 1.6 };
                self.roll.zoom((g.r.x + g.r.w * 0.5, g.r.y + g.r.h * 0.5), by, 1.0);
            }
            2 | 3 => {
                let from = (g.x0 / bar).round() * bar;
                let bars = if n == 2 { 1.0 } else { 4.0 };
                self.roll.zoom((g.r.x, g.r.y), g.r.w / (bar * bars) / g.px, 1.0);
                self.roll.scroll_to(from, g.y0);
            }
            ZOOM_CHOSEN => {
                let notes = self.roll_notes();
                let row = |n: &Note| f32::from(self.roll.rows.of[usize::from(n.pitch & 127)]);
                let ends = self.roll.sel.iter().filter_map(|&i| notes.get(i));
                let ends = ends.map(|n| (n.at as f32, (n.at + n.len) as f32, row(n)));
                let Some((a, b, top, low)) = ends.fold(None, |all: Option<(f32, f32, f32, f32)>, (a, b, r)| {
                    let (x, y, t, l) = all.unwrap_or((a, b, r, r));
                    Some((x.min(a), y.max(b), t.min(r), l.max(r)))
                }) else {
                    self.roll.fit = true;
                    return;
                };
                let room = ((b - a) * 0.06).max(STEP as f32 * 0.5);
                self.roll.show(((a - room).max(0.0), top - 2.0), (b + room, low + 3.0));
            }
            _ => {
                if let Some((px, row, x0, y0)) = was {
                    (self.roll.grid.px, self.roll.grid.row) = (px, row);
                    self.roll.scroll_to(x0, y0);
                }
            }
        }
    }

    /// Whether taps gather notes, each one more or one less: a finger with the select tool, which has no Ctrl.
    pub(super) fn gathers(&self) -> bool {
        self.roll.mode == Mode::Select && !self.roll.mouse && !self.roll.mods.ctrl
    }

    /// Of `keys`, those with nothing sounding from `at` for `len`: what is painted never lies over a note.
    pub(super) fn free_keys(&self, at: u32, len: u32, keys: &[u8]) -> Vec<u8> {
        let over = |k: u8| self.roll_notes().iter().any(|n| n.pitch == k && n.at < at + len && n.at + n.len > at);
        keys.iter().copied().filter(|&k| !over(k)).collect()
    }

    /// With the snap on notes, the edge of a note of this channel, bar any of `not`, or of a ghost's, or the bar
    /// line, within reach of `tick`.
    pub(super) fn magnet(&self, tick: f32, not: &[usize]) -> Option<u32> {
        if self.roll.snap != NOTES_SNAP || self.roll.mods.alt {
            return None;
        }
        let reach = PULL * STEP as f32 / self.roll.grid.px;
        let bar = (self.project.bar_steps() * STEP).max(1) as f32;
        let mut best = ((tick / bar).round() * bar, reach);
        best.1 = (best.0 - tick).abs().min(reach);
        let mut found = (best.0 - tick).abs() <= reach;
        let mut look = |n: &Note| {
            for e in [n.at, n.at + n.len] {
                let far = (e as f32 - tick).abs();
                if far < best.1 || (far <= best.1 && !found) {
                    (best, found) = ((e as f32, far), true);
                }
            }
        };
        // The notes as the touch found them: those it moves do not hold themselves.
        let own = if not.is_empty() { self.roll_notes() } else { &self.roll.taken };
        own.iter().enumerate().filter(|(i, _)| not.binary_search(i).is_err()).for_each(|(_, n)| look(n));
        let pat = self.project.patterns.get(self.pattern).filter(|_| self.roll.ghosts);
        for (_, notes) in pat.iter().flat_map(|p| p.notes.iter().enumerate()).filter(|(c, _)| *c != self.channel) {
            notes.iter().for_each(&mut look);
        }
        found.then_some(best.0.max(0.0) as u32)
    }

    /// How far a drag of `part` by `by` ticks goes when an edge near takes hold of it: whichever end of the note
    /// held is nearer one.
    pub(super) fn pulled(&self, part: Part, by: f32) -> f32 {
        let Some(Hold::Notes { i, .. }) = self.roll.hold else { return by };
        let Some(n) = self.roll.taken.get(i) else { return by };
        let (a, b) = (n.at as f32, (n.at + n.len) as f32);
        let to = |edge: f32| self.magnet(edge + by, &self.roll.sel).map(|t| t as f32 - edge);
        let ends = match part {
            Part::Start => [to(a), None],
            Part::End => [to(b), None],
            Part::Body => [to(a), to(b)],
        };
        let near = ends.into_iter().flatten().min_by(|x, y| (x - by).abs().total_cmp(&(y - by).abs()));
        near.unwrap_or(by)
    }

    /// How long a cell of the drum machine is: the snap's, or a step without one.
    fn hit_len(&self) -> u32 {
        match self.snap_ticks() {
            1 => STEP,
            t => t,
        }
    }

    /// A touch with HITS: on a hit it takes hits away, on an empty cell it puts them down, for as long as it goes on.
    pub(super) fn hits_down(&mut self, at: (f32, f32), from: (f32, f32)) {
        let on = !self.cell_full(from.0, self.roll.rows.key(from.1));
        self.roll.sel.clear();
        self.roll.hold = Some(Hold::Hits(on));
        self.hits_to(on, at, at);
    }

    fn cell_full(&self, tick: f32, key: u8) -> bool {
        let cell = self.hit_len();
        let a = tick.max(0.0) as u32 / cell * cell;
        self.roll_notes().iter().any(|n| n.pitch == key && n.at < a + cell && n.at + n.len > a)
    }

    /// Hits put in the cells from `a` to `b` on the screen, or taken out of them.
    pub(super) fn hits_to(&mut self, on: bool, a: (f32, f32), b: (f32, f32)) {
        let g = self.roll.grid;
        let cell = self.hit_len();
        let far = (b.0 - a.0).hypot(b.1 - a.1);
        let steps = (far / 3.0).ceil().max(1.0) as usize;
        let mut was = None;
        for k in 0..=steps {
            let t = k as f32 / steps as f32;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let (tick, row) = (g.tick_at(x), g.row_at(y));
            if tick < 0.0 || row < 0.0 || row >= self.roll.rows.keys.len() as f32 {
                continue;
            }
            let (at, key) = (tick as u32 / cell * cell, self.roll.rows.key(row));
            if was.replace((at, key)) == Some((at, key)) {
                continue;
            }
            if on {
                let keys = self.stamped(key);
                let free = self.free_keys(at, cell, &keys);
                if !free.is_empty() {
                    // One cell long, whatever the last note was.
                    let len = std::mem::replace(&mut self.roll.last.len, cell);
                    self.put_chord(at, &free);
                    self.roll.last.len = len;
                }
            } else if self.cell_full(tick, key) {
                self.roll_edit();
                if let Some(notes) = self.notes() {
                    notes.retain(|n| n.pitch != key || n.at >= at + cell || n.at + n.len <= at);
                }
            }
        }
    }

    /// The line a slice from `from` to `to` (tick, row) cuts along, in ticks and keys: straight down with Shift, or
    /// when it leans less than a finger does.
    pub(super) fn slice_line(&self, from: (f32, f32), to: (f32, f32)) -> ((f32, f32), (f32, f32)) {
        // Rows down to keys up; folded, a slice is by the rows' own keys.
        let of = |r: f32| {
            if self.roll.fold == 0 { 128.0 - r } else { f32::from(self.roll.rows.key(r)) + 1.0 - r.fract() }
        };
        let g = self.roll.grid;
        let (wide, tall) = ((to.0 - from.0).abs() / STEP as f32 * g.px, (to.1 - from.1).abs() * g.row);
        let straight = self.roll.mods.shift || (tall > g.row && wide < tall * 0.12);
        ((from.0, of(from.1)), (if straight { from.0 } else { to.0 }, of(to.1)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::pianoroll::tests::{DESK, PHONE, at, mode, notes, open, shift, swipe, undo};
    use super::super::pianoroll::{Pr, SNAPS};
    use super::*;
    use crate::state::Key;

    #[test]
    fn hits_fill_and_empty_the_cells_passed_as_one_step() {
        let mut s = open(DESK, &[]);
        mode(&mut s, Mode::Hits);
        s.create.roll.last.len = 9 * STEP;
        let (a, b) = (at(&s, 0.5, 60), at(&s, 3.5, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(0, 1, 60), (1, 1, 60), (2, 1, 60), (3, 1, 60)]);
        // Begun on a hit it only takes away, down over other rows too.
        let (c, d) = (at(&s, 1.5, 60), at(&s, 2.5, 60));
        swipe(&mut s, Pr::Grid, &[c, d]);
        assert_eq!(notes(&s), [(0, 1, 60), (3, 1, 60)]);
        undo(&mut s);
        assert_eq!(notes(&s).len(), 4);
        undo(&mut s);
        assert!(notes(&s).is_empty());
        let to = at(&s, 0.5, 58);
        swipe(&mut s, Pr::Grid, &[a, to]);
        assert_eq!(notes(&s).len(), 3, "each row passed has its hit");
    }

    #[test]
    fn hits_follow_a_triplet_snap() {
        let mut s = open(DESK, &[]);
        mode(&mut s, Mode::Hits);
        s.create.roll_do(Pr::Snap(SNAPS.iter().position(|n| n.0 == "1/8T").unwrap() as u8));
        let (a, b) = (at(&s, 0.1, 60), at(&s, 3.9, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        let got: Vec<_> = s.create.roll_notes().iter().map(|n| (n.at, n.len)).collect();
        assert_eq!(got, [(0, 32), (32, 32), (64, 32)]);
    }

    #[test]
    fn painting_never_lies_over_a_note() {
        let mut s = open(DESK, &[(2, 4, 60)]);
        mode(&mut s, Mode::Paint);
        let (a, b) = (at(&s, 0.5, 60), at(&s, 7.5, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        let mut got = notes(&s);
        got.sort_unstable();
        assert_eq!(got, [(0, 1, 60), (1, 1, 60), (2, 4, 60), (6, 1, 60), (7, 1, 60)]);
    }

    #[test]
    fn a_note_is_drawn_to_the_edges_of_those_around() {
        let mut s = open(DESK, &[(0, 1, 60), (8, 2, 64)]);
        s.create.roll_notes();
        s.create.project.patterns[0].notes[4][1].at = 8 * STEP + 5;
        s.create.roll.snap = NOTES_SNAP;
        let (a, b) = (at(&s, 0.4, 60), at(&s, 7.5, 60));
        // Its end meets the other's start, a little off as that is.
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(s.create.roll_notes()[0].at, 7 * STEP + 5);
        let (a, b) = (at(&s, 7.5, 60), at(&s, 5.0, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        let free = s.create.roll_notes()[0].at;
        assert!(free.abs_diff(4 * STEP + 17) <= 2, "far from any edge it goes where it is put: {free}");
    }

    #[test]
    fn the_view_zooms_to_bars_and_to_the_chosen_and_back() {
        let mut s = open(DESK, &[(20, 2, 60), (26, 2, 64), (90, 1, 40)]);
        let g = s.create.roll.grid;
        s.create.roll.sel = vec![0, 1];
        s.create_key(Key::Char('f'), shift());
        let to = s.create.roll.grid;
        assert!(to.px > g.px && (18.0..20.0).contains(&to.x0), "{to:?}");
        assert!(to.x_of(28.0 * STEP as f32) < to.r.x + to.r.w && to.row_at(to.r.y) < 63.0);
        s.create_key(Key::Char('z'), shift());
        let back = s.create.roll.grid;
        assert!((back.px - g.px).abs() < 1e-3 && (back.x0 - g.x0).abs() < 1e-3 && (back.y0 - g.y0).abs() < 1e-3);
        s.create.roll_do(Pr::Zoom(3));
        let four = s.create.roll.grid;
        assert!((four.px * 64.0 - four.r.w).abs() < 0.1, "four bars fill it: {four:?}");
    }

    #[test]
    fn fingers_gather_notes_with_select_and_shift_does_with_the_mouse() {
        let three = [(0, 2, 60), (4, 2, 60), (8, 2, 60)];
        let mut s = open(PHONE, &three);
        mode(&mut s, Mode::Select);
        for (step, want) in [(1.0, vec![0]), (9.0, vec![0, 2]), (1.0, vec![2]), (5.0, vec![1, 2])] {
            let to = at(&s, step, 60);
            swipe(&mut s, Pr::Grid, &[to]);
            assert_eq!(s.create.roll.sel, want);
        }
        let to = at(&s, 5.0, 60);
        swipe(&mut s, Pr::Grid, &[to]);
        swipe(&mut s, Pr::Grid, &[to]);
        assert_eq!((notes(&s).len(), &s.create.roll.sel[..]), (3, &[1, 2][..]), "twice deletes nothing here");
        let mut s = open(DESK, &three);
        s.wheel_mods = shift();
        for step in [1.0, 9.0] {
            let to = at(&s, step, 60);
            swipe(&mut s, Pr::Grid, &[to]);
        }
        assert_eq!(s.create.roll.sel, [0, 2]);
    }

    #[test]
    fn chosen_notes_stretch_as_one_from_either_side() {
        let mut s = open(DESK, &[(4, 2, 60), (6, 1, 62), (8, 4, 64)]);
        s.create.roll_do(Pr::All);
        s.create.roll_do(Pr::Stretch);
        let (a, b) = (at(&s, 11.9, 64), at(&s, 19.9, 64));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(4, 4, 60), (8, 2, 62), (12, 8, 64)], "twice as long about their start");
        // Back from the front, by Shift alone.
        s.create.roll_do(Pr::Stretch);
        s.wheel_mods = shift();
        let (a, b) = (at(&s, 4.1, 60), at(&s, 12.1, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(12, 2, 60), (14, 1, 62), (16, 4, 64)]);
        undo(&mut s);
        assert_eq!(notes(&s)[0], (4, 4, 60), "one step");
    }

    #[test]
    fn a_slice_goes_straight_down_with_shift() {
        let mut s = open(DESK, &[(0, 8, 60), (0, 8, 64), (0, 8, 67)]);
        mode(&mut s, Mode::Slice);
        s.wheel_mods = shift();
        let (a, b) = (at(&s, 4.0, 68), at(&s, 7.0, 59));
        swipe(&mut s, Pr::Grid, &[a, b]);
        let mut got = notes(&s);
        got.sort_unstable();
        assert_eq!(got, [(0, 4, 60), (0, 4, 64), (0, 4, 67), (4, 4, 60), (4, 4, 64), (4, 4, 67)]);
    }
}
