//! One step's own values on a card over the rack, opened by holding the step: every lane of the graph as a knob, the
//! steps beside it a tap away. And the pattern's length: dragged, set in bars, doubled, halved or fitted.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::rack::{Page, Rk};
use super::rack_steps::{self as steps, Lane, PLAIN};
use super::{Cr, Create, SMALL, TOUCH, hit, kit, say};
use crate::create::{Hit, MOST_STEPS, Pattern, STEP, look};
use crate::state::{State, Target};

/// A knob's room on the card, and how many stand side by side.
const CELL: (f32, f32) = (66.0, 68.0);
const ACROSS: usize = 5;
/// The points of a whole turn of a knob, and of one step of the pattern's length.
const TURN: f32 = 200.0;
const PER_STEP: f32 = 10.0;

/// The card's step, by its channel and place, and what a finger on it or on the length holds.
#[derive(Debug, Default)]
pub struct Card {
    step: Option<(usize, usize)>,
    /// The lane turned, the value it had, and whether it changed yet.
    turning: Option<(Lane, f32, bool)>,
    /// The pattern as it was when its length was taken, for a drag back to bring back what it cut, and whether it
    /// changed yet.
    long: Option<(Pattern, bool)>,
}

impl Card {
    /// Whether the pattern's length is under the finger.
    pub(super) fn sizing(&self) -> bool {
        self.long.is_some()
    }

    /// Whatever is held is held no more.
    pub(super) fn let_go(&mut self) {
        (self.turning, self.long) = (None, None);
    }
}

impl Create {
    /// The card opened on step `k` of channel `c`, put on when it was off.
    pub(super) fn card_open(&mut self, c: usize, k: usize) {
        let k = k % steps::span(&self.project.patterns[self.pattern], c).max(1);
        if self.project.patterns[self.pattern].steps[c][k] == 0 {
            self.edit();
            self.project.patterns[self.pattern].steps[c][k] = PLAIN;
        }
        self.channel = c;
        self.rack.card.step = Some((c, k));
    }

    pub(super) fn card_shut(&mut self) -> bool {
        self.rack.card.step.take().is_some()
    }

    /// The step the card is on, while there is one.
    fn card_step(&self) -> Option<(usize, usize)> {
        let there = |&(c, k): &(usize, usize)| {
            let row = self.project.patterns[self.pattern].steps.get(c);
            row.and_then(|row| row.get(k)).is_some_and(|&v| v > 0)
        };
        self.rack.card.step.filter(there)
    }

    /// The presses of the card and of the pattern's length; whether `t` is one.
    pub(super) fn card_press(&mut self, s: &mut State, t: Rk) -> bool {
        match t {
            Rk::CardShut => drop(self.card_shut()),
            Rk::Card => {}
            Rk::CardKnob(n) => {
                if let (Some((c, k)), Some(&(_, lane))) = (self.card_step(), Lane::ALL.get(usize::from(n))) {
                    let pat = &self.project.patterns[self.pattern];
                    self.rack.card.turning = Some((lane, lane.get(pat.steps[c][k], &pat.hit(c, k)), false));
                }
            }
            Rk::CardPlain => {
                if let Some((c, k)) = self.card_step() {
                    self.edit();
                    let pat = &mut self.project.patterns[self.pattern];
                    pat.steps[c][k] = PLAIN;
                    *pat.hit_mut(c, k) = Hit::default();
                }
            }
            Rk::CardOff => {
                if let Some((c, k)) = self.card_step() {
                    self.edit();
                    wipe(&mut self.project.patterns[self.pattern], c, k);
                }
                self.card_shut();
            }
            Rk::CardGo(by) => {
                // On to the next step that is on, round the end.
                if let Some((c, k)) = self.card_step() {
                    let row = &self.project.patterns[self.pattern].steps[c];
                    let n = steps::span(&self.project.patterns[self.pattern], c) as i32;
                    let at = |j: i32| (k as i32 + j * i32::from(by.signum())).rem_euclid(n) as usize;
                    let next = (1..=n).map(at).find(|&j| row[j] > 0).unwrap_or(k);
                    self.rack.card.step = Some((c, next));
                }
            }
            // What a pattern plays is its length, though it was written as notes past its steps.
            Rk::Length => self.rack.card.long = Some((self.project.patterns[self.pattern].clone(), false)),
            Rk::LongAs(bars) => {
                self.edit();
                let len = u32::from(bars) * self.project.bar_steps().max(1);
                cut_to(&mut self.project.patterns[self.pattern], len);
            }
            Rk::Twice => {
                let mut pat = self.project.patterns[self.pattern].clone();
                if twice(&mut pat) {
                    self.edit();
                    self.project.patterns[self.pattern] = pat;
                } else {
                    say(s, format!("A pattern has {MOST_STEPS} steps at most"));
                }
            }
            Rk::Half => {
                self.edit();
                let bar = self.project.bar_steps().max(1);
                let pat = &mut self.project.patterns[self.pattern];
                let len = whole(pat).div_ceil(2);
                // Whole bars stay whole.
                cut_to(pat, if whole(pat) > bar { len.next_multiple_of(bar) } else { len });
            }
            Rk::Fit => {
                self.edit();
                let bar = self.project.bar_steps().max(1);
                fit(&mut self.project.patterns[self.pattern], bar);
            }
            Rk::SwingAs(percent) => {
                self.edit();
                self.project.swing = f32::from(percent) / 100.0;
            }
            _ => return false,
        }
        true
    }

    /// A drag of what the card or the length holds; whether they hold anything.
    pub(super) fn card_drag(&mut self, dx: f32, dy: f32) -> bool {
        if let (Some((lane, from, changed)), Some((c, k))) = (self.rack.card.turning, self.card_step()) {
            let u = from + (dx - dy) / TURN * if self.fine_drag { 0.25 } else { 1.0 };
            if !changed {
                self.edit();
                self.rack.card.turning = Some((lane, from, true));
            }
            steps::put_lane(&mut self.project.patterns[self.pattern], (c, k), lane, u);
            return true;
        }
        let Some((was, changed)) = self.rack.card.long.take() else { return false };
        let from = whole(&was);
        // By beats, or by steps with Shift.
        let by = if self.fine_drag { 1.0 } else { steps::BEAT as f32 };
        let to = if dx.abs() < PER_STEP * 0.5 {
            from
        } else {
            (((from as f32 + dx / PER_STEP) / by).round() * by).clamp(1.0, MOST_STEPS as f32) as u32
        };
        // Notes can run on past the most steps there are: such a pattern is only made shorter by a drag that way.
        let to = if dx > 0.0 { to.max(from) } else { to };
        let differs = to != whole(&self.project.patterns[self.pattern]);
        if differs {
            if !changed {
                self.edit();
            }
            let pat = &mut self.project.patterns[self.pattern];
            pat.clone_from(&was);
            if to != from {
                cut_to(pat, to);
            }
        }
        self.rack.card.long = Some((was, changed || differs));
        true
    }

    /// The finger lifted off them; whether they had it. The length only tapped opens the pattern's page.
    pub(super) fn card_release(&mut self, still: bool) -> bool {
        if let Some((_, changed)) = self.rack.card.long.take() {
            if still && !changed {
                self.rack_open(Page::Pattern);
            }
            return true;
        }
        self.rack.card.turning.take().is_some()
    }

    /// The knob under a held finger goes back to where a step starts.
    pub(super) fn card_back(&mut self, n: u8) {
        self.rack.card.turning = None;
        if let (Some(at), Some(&(_, lane))) = (self.card_step(), Lane::ALL.get(usize::from(n))) {
            self.edit();
            steps::put_lane(&mut self.project.patterns[self.pattern], at, lane, lane.plain());
        }
    }

    /// The card over the rack `r`, by its step where that is on the screen.
    pub(super) fn draw_card(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((c, k)) = self.card_step() else {
            self.rack.card.step = None;
            return;
        };
        let rk = |t| Target::Create(Cr::Rack(t));
        let at = s.rect_of(Target::Create(Cr::Step(c, k as u16))).unwrap_or(Rect::new(r.x, r.y, r.w, 0.0));
        // A tap beside it shuts it, and does nothing else.
        hit(s, r, rk(Rk::CardShut));
        p.layer();
        let w = CELL.0 * ACROSS as f32 + 2.0 * kit::S2;
        let h = TOUCH + CELL.1 * Lane::ALL.len().div_ceil(ACROSS) as f32 + 2.0 * kit::S1;
        let x = (at.x + (at.w - w) * 0.5).clamp(r.x + kit::S1, (r.x + r.w - w - kit::S1).max(r.x + kit::S1));
        let under = at.y + at.h + kit::S1;
        let over = at.y - h - kit::S1;
        let (x, y) = if under + h <= r.y + r.h {
            (x, under)
        } else if over >= r.y {
            (x, over)
        } else {
            // Neither under nor over it: beside it, so the step stays in sight.
            let (left, right) = (at.x - w - kit::S1, at.x + at.w + kit::S1);
            let x = if right + w <= r.x + r.w { right } else { left.max(r.x) };
            (x, (at.y + (at.h - h) * 0.5).clamp(r.y, (r.y + r.h - h).max(r.y)))
        };
        let b = Rect::new(x, y, w, h);
        kit::sheet(p, b);
        hit(s, b, rk(Rk::Card));
        let (pat, tint) = (&self.project.patterns[self.pattern], self.tint(c));
        let (vel, own) = (pat.steps[c][k], pat.hit(c, k));
        p.rect(x + kit::S3, y + 16.0, 4.0, 16.0, 2.0, tint);
        let tools = x + w - kit::S1 - 5.0 * TOUCH;
        let name = &self.project.channels[c].name;
        p.text_in(x + kit::S5, y + 21.0, tools - x - kit::S5, kit::LABEL, name);
        p.text_in(x + kit::S5, y + 36.0, tools - x - kit::S5, SMALL, &format!("Step {}", k + 1));
        for (n, (mark, t)) in [
            (kit::Icon::Left, Rk::CardGo(-1)),
            (kit::Icon::Right, Rk::CardGo(1)),
            (kit::Icon::Rotate, Rk::CardPlain),
            (kit::Icon::Delete, Rk::CardOff),
            (kit::Icon::Close, Rk::CardShut),
        ]
        .into_iter()
        .enumerate()
        {
            kit::icon_button(p, s, Rect::new(tools + n as f32 * TOUCH, y, TOUCH, TOUCH), mark, kit::Look::Quiet, rk(t));
        }
        for (n, (label, lane)) in Lane::ALL.into_iter().enumerate() {
            let (col, row) = (n % ACROSS, n / ACROSS);
            let b =
                Rect::new(x + kit::S2 + col as f32 * CELL.0, y + TOUCH + kit::S1 + row as f32 * CELL.1, CELL.0, CELL.1);
            let from = if lane.centred() { 0.5 } else { 0.0 };
            let middle = (b.x + b.w * 0.5, b.y + 20.0);
            look::small_dial(p, middle, 16.0, (from, lane.get(vel, &own)), tint, label);
            kit::centred(p, Rect::new(b.x, b.y + 48.0, b.w, 14.0), kit::CAPTION, &lane.short(vel, &own));
            hit(s, b, rk(Rk::CardKnob(n as u8)));
        }
    }
}

/// Step `k` of channel `c` off and plain again.
pub(super) fn wipe(p: &mut Pattern, c: usize, k: usize) {
    p.steps[c][k] = 0;
    if p.hit(c, k) != Hit::default() {
        *p.hit_mut(c, k) = Hit::default();
    }
}

/// The steps `p` lasts: more than it has when its notes run on past them.
pub(super) fn whole(p: &Pattern) -> u32 {
    p.ticks() / STEP
}

/// `p` twice as long, its second half the first again; false when that is more than a pattern holds.
pub(super) fn twice(p: &mut Pattern) -> bool {
    let whole = whole(p) as usize;
    if whole * 2 > MOST_STEPS as usize {
        return false;
    }
    p.resize(whole as u32 * 2);
    for c in 0..p.steps.len() {
        // A channel on a loop of its own goes on round it.
        if steps::span(p, c) < whole {
            continue;
        }
        p.steps[c].copy_within(..whole, whole);
        for k in 0..whole {
            let h = p.hit(c, k);
            if h != Hit::default() {
                *p.hit_mut(c, k + whole) = h;
            }
        }
        let again: Vec<_> =
            p.notes[c].iter().map(|n| crate::create::Note { at: n.at + whole as u32 * STEP, ..*n }).collect();
        p.notes[c].extend(again);
    }
    true
}

/// `p` made `len` steps long: what lies past the end goes, a note that runs over it stops there, and a channel's own
/// loop that is no shorter is the pattern's.
pub(super) fn cut_to(p: &mut Pattern, len: u32) {
    p.resize(len);
    p.loops.iter_mut().filter(|n| **n >= p.len).for_each(|n| *n = 0);
    let end = p.len * STEP;
    for row in &mut p.notes {
        row.retain(|n| n.at < end);
        row.iter_mut().for_each(|n| n.len = n.len.min(end - n.at));
    }
}

/// `p` as many whole bars of `bar` steps as what is in it takes, one at least.
fn fit(p: &mut Pattern, bar: u32) {
    let steps = p.steps.iter().filter_map(|row| row.iter().rposition(|&v| v > 0)).max().map_or(0, |k| k as u32 + 1);
    let notes = p.notes.iter().flatten().map(|n| (n.at + n.len).div_ceil(STEP)).max().unwrap_or(0);
    p.resize(steps.max(notes).max(1).next_multiple_of(bar));
}

#[cfg(test)]
mod tests {
    use super::super::rack::tests::{DESK, PHONE, drag, mid, rk, state};
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::{Note, Project};
    use crate::state::{Key, Mods};

    #[test]
    fn a_step_held_opens_its_card_and_each_knob_sets_its_own_value() {
        for size in [DESK, PHONE] {
            let mut s = state(size);
            s.create_hold(Cr::Step(0, 4), (0.0, 0.0));
            paint_at(&mut s, size.0, size.1);
            for n in 0..Lane::ALL.len() as u8 {
                let t = Cr::Rack(Rk::CardKnob(n));
                let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} at {size:?}"));
                assert!(r.w >= TOUCH && r.h >= TOUCH && r.y + r.h <= size.1 && r.x + r.w <= size.0, "{size:?}: {r:?}");
                let at = mid(&s, t);
                let lane = Lane::ALL[usize::from(n)].1;
                let of = |s: &State| {
                    let p = &s.create.project.patterns[0];
                    lane.get(p.steps[0][4], &p.hit(0, 4))
                };
                // All the way down, then a quarter of the way up.
                drag(&mut s, at, &[(at.0, at.1 + 400.0)]);
                assert!(of(&s) < 0.02, "{lane:?}");
                paint_at(&mut s, size.0, size.1);
                drag(&mut s, at, &[(at.0, at.1 - 50.0)]);
                assert!((of(&s) - 0.25).abs() < 0.03, "{lane:?}: {}", of(&s));
                paint_at(&mut s, size.0, size.1);
                s.context(at.0, at.1);
                assert_eq!(of(&s), lane.plain(), "{lane:?} goes back when held");
                paint_at(&mut s, size.0, size.1);
            }
        }
    }

    #[test]
    fn the_card_goes_from_step_to_step_and_a_tap_beside_it_only_shuts_it() {
        let mut s = state(DESK);
        s.create_hold(Cr::Step(0, 12), (0.0, 0.0));
        rk(&mut s, Rk::CardGo(1));
        assert_eq!(s.create.rack.card.step, Some((0, 0)), "round the end");
        rk(&mut s, Rk::CardGo(-1));
        assert_eq!(s.create.rack.card.step, Some((0, 12)));
        let was = s.create.project.clone();
        let r = s.rect_of(Target::Create(Cr::Rack(Rk::CardShut))).unwrap();
        drag(&mut s, (r.x + 24.0, r.y + r.h * 0.5), &[]);
        assert_eq!(s.create.rack.card.step, None);
        assert!(s.create.project == was);
        s.create_hold(Cr::Step(0, 12), (0.0, 0.0));
        rk(&mut s, Rk::CardOff);
        assert_eq!((s.create.project.patterns[0].steps[0][12], s.create.rack.card.step), (0, None));
        s.create_hold(Cr::Step(0, 1), (0.0, 0.0));
        assert_eq!(s.create.project.patterns[0].steps[0][1], PLAIN, "one that is off is put on");
        s.create_key(Key::Escape, Mods::default());
        assert!(s.create.rack.card.step.is_none());
    }

    #[test]
    fn the_other_button_wipes_a_step_with_all_it_had() {
        let mut s = state(DESK);
        s.create.project.patterns[0].hit_mut(0, 4).pitch = 7;
        let at = mid(&s, Cr::Step(0, 4));
        s.context(at.0, at.1);
        let p = &s.create.project.patterns[0];
        assert_eq!((p.steps[0][4], p.hit(0, 4)), (0, Hit::default()));
        assert!(s.create.rack.card.step.is_none());
    }

    #[test]
    fn the_length_is_dragged_by_beats_and_set_in_bars_and_the_swing_by_name() {
        let mut s = state(DESK);
        let at = mid(&s, Cr::Rack(Rk::Length));
        drag(&mut s, at, &[(at.0 + 90.0, at.1)]);
        assert_eq!(s.create.project.patterns[0].len, 24, "two beats longer");
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.project.patterns[0].len, 16);
        paint_at(&mut s, DESK.0, DESK.1);
        drag(&mut s, at, &[]);
        rk(&mut s, Rk::LongAs(4));
        assert_eq!(s.create.project.patterns[0].len, 64);
        rk(&mut s, Rk::Fit);
        assert_eq!(s.create.project.patterns[0].len, 16, "one bar holds all of it");
        rk(&mut s, Rk::SwingAs(50));
        assert_eq!(s.create.project.swing, 0.5);
    }

    #[test]
    fn a_pattern_doubled_plays_the_same_twice_and_halved_is_what_it_was() {
        let mut p = Project::default().patterns.swap_remove(0);
        p.hit_mut(0, 4).pan = 9;
        p.loops[2] = 3;
        p.notes[4] = vec![Note::new(0, 48, 40, 90), Note::new(15 * STEP, STEP, 43, 90)];
        let was = p.clone();
        assert!(twice(&mut p));
        let on: Vec<usize> = (0..32).filter(|&k| p.steps[0][k] > 0).collect();
        assert_eq!((on, p.hit(0, 20).pan), (vec![0, 4, 8, 12, 16, 20, 24, 28], 9));
        assert_eq!((p.loops[2], p.steps[2][16..].iter().all(|&v| v == 0)), (3, true), "a loop goes on by itself");
        assert_eq!((p.notes[4].len(), p.notes[4][2].at, p.ticks()), (4, 16 * STEP, 32 * STEP));
        cut_to(&mut p, 16);
        assert_eq!((&p.steps, &p.notes, &p.loops, p.len), (&was.steps, &was.notes, &was.loops, was.len));
        assert_eq!((p.hit(0, 4), p.hit(0, 5)), (was.hit(0, 4), was.hit(0, 5)));
        p.notes[4][1].len = 4 * STEP;
        cut_to(&mut p, 16);
        assert_eq!((p.notes[4][1].len, p.ticks()), (STEP, 16 * STEP), "and a note stops at the end");
        p.resize(MOST_STEPS);
        assert!(!twice(&mut p));
    }

    #[test]
    fn a_step_held_while_the_pattern_changes_is_let_go_of() {
        let mut s = state(DESK);
        s.create.project.add_pattern();
        s.create.project.patterns[0].resize(64);
        s.create.project.patterns[0].steps[0][2] = 90;
        s.create.project.patterns[1].resize(2);
        paint_at(&mut s, DESK.0, DESK.1);
        let at = mid(&s, Cr::Step(0, 2));
        s.pointer_down(1, at.0, at.1);
        s.create_key(Key::PageDown, Mods::default());
        assert_eq!(s.create.pattern, 1);
        s.pointer_up(1, at.1);
        assert_eq!(s.create.project.patterns[0].steps[0][2], 90, "neither pattern is touched");
        assert!(s.create.rack.card.step.is_none());
    }

    #[test]
    fn a_length_dragged_back_brings_back_what_it_cut_and_a_half_plays_half() {
        let mut s = state(DESK);
        s.create.project.patterns[0].notes[4] = vec![Note::new(0, STEP, 40, 90), Note::new(12 * STEP, STEP, 43, 90)];
        let was = s.create.project.clone();
        paint_at(&mut s, DESK.0, DESK.1);
        let at = mid(&s, Cr::Rack(Rk::Length));
        drag(&mut s, at, &[(at.0 - 120.0, at.1), (at.0, at.1)]);
        assert_eq!(s.create.project.patterns, was.patterns);
        s.create.rack_open(Page::Pattern);
        rk(&mut s, Rk::Half);
        let p = &s.create.project.patterns[0];
        assert_eq!((p.len, p.ticks(), p.notes[4].len()), (8, 8 * STEP, 1), "a note in it makes it no longer");
        rk(&mut s, Rk::Twice);
        assert_eq!(s.create.project.patterns[0].ticks(), 16 * STEP);
    }

    #[test]
    fn what_changes_nothing_leaves_what_was_undone_to_be_done_again() {
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        let mut s = state(DESK);
        s.create.project.patterns[0].resize(MOST_STEPS);
        s.create.rack_open(Page::Pattern);
        rk(&mut s, Rk::SwingAs(50));
        s.create_key(Key::Char('z'), ctrl);
        assert_eq!(s.create.project.swing, 0.0);
        rk(&mut s, Rk::Twice);
        s.create_key(Key::Char('v'), ctrl);
        s.create_hold(Cr::Step(0, 0), (0.0, 0.0));
        rk(&mut s, Rk::CardKnob(1));
        s.create_key(Key::Escape, Mods::default());
        s.create_key(Key::Char('y'), ctrl);
        assert_eq!(s.create.project.swing, 0.5);
    }

    #[test]
    fn a_pattern_written_past_its_steps_grows_without_losing_a_note() {
        let mut s = state(DESK);
        s.create.project.patterns[0].notes[4] = vec![Note::new(0, STEP, 40, 90), Note::new(60 * STEP, STEP, 43, 90)];
        let was = s.create.project.clone();
        s.create.rack_open(Page::Pattern);
        rk(&mut s, Rk::Longer(16));
        let p = &s.create.project.patterns[0];
        assert_eq!((p.len, p.notes[4].len()), (80, 2), "a bar more than the four it plays");
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        paint_at(&mut s, DESK.0, DESK.1);
        let at = mid(&s, Cr::Rack(Rk::Length));
        drag(&mut s, at, &[(at.0 + 120.0, at.1), (at.0, at.1)]);
        assert_eq!(s.create.project.patterns, was.patterns);
        rk(&mut s, Rk::LongAs(1));
        let p = &s.create.project.patterns[0];
        assert_eq!((p.ticks(), p.notes[4].len()), (16 * STEP, 1), "one bar asked for is one bar");
    }

    #[test]
    fn a_pattern_longer_than_the_most_steps_is_never_cut_by_making_it_longer() {
        let mut s = state(DESK);
        s.create.project.patterns[0].notes[4] = vec![Note::new(0, STEP, 40, 90), Note::new(630 * STEP, STEP, 43, 90)];
        let was = s.create.project.patterns.clone();
        s.create.rack_open(Page::Pattern);
        rk(&mut s, Rk::Longer(16));
        let at = mid(&s, Cr::Rack(Rk::Length));
        drag(&mut s, at, &[(at.0 + 90.0, at.1)]);
        assert_eq!(s.create.project.patterns, was);
    }

    #[test]
    fn a_finger_resting_on_a_step_as_another_opens_the_next_pattern_puts_nothing_on() {
        let mut s = state(DESK);
        s.create.project.add_pattern();
        paint_at(&mut s, DESK.0, DESK.1);
        let (at, next) = (mid(&s, Cr::Step(0, 4)), mid(&s, Cr::Pattern(1)));
        s.pointer_down(1, at.0, at.1);
        s.pointer_down(2, next.0, next.1);
        s.pointer_up(2, next.1);
        std::thread::sleep(std::time::Duration::from_millis(600));
        s.holds();
        s.pointer_up(1, at.1);
        assert_eq!((s.create.pattern, s.create.rack.card.step), (1, None));
        assert!(s.create.project.patterns[1].is_empty(0) && s.create.project.patterns[0].steps[0][4] == 100);
    }
}
