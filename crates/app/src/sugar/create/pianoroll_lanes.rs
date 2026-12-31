//! The lane under the notes beyond drawing levels one by one: the lane of colours with its palette, every level moved
//! by as much, and the wheel.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::kit::{self, S1, TOUCH};
use super::pianoroll::{COLOUR_LANE, Pr, Roll, level, set_level};
use super::pianoroll_view::hue;
use super::{Cr, Create};
use crate::create::{NOTE_COLOURS, Note, look};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

/// What one notch of the wheel changes a level by, 0 to 1, and how much less it is with Alt.
const NOTCH: f32 = 0.05;
const FINE: f32 = 0.2;

/// One notch of the wheel on `lane`: a colour, or a part of the whole.
fn notch(lane: usize, fine: bool) -> f32 {
    match (lane, fine) {
        (COLOUR_LANE, _) => 1.0 / (NOTE_COLOURS.len() - 1) as f32,
        (_, true) => NOTCH * FINE,
        _ => NOTCH,
    }
}

impl Create {
    /// Whether a drag in the lane moves every level by as much, rather than drawing them.
    pub(super) fn moves_together(&self) -> bool {
        self.roll.together || (self.roll.mods.ctrl && !self.roll.mods.shift)
    }

    /// Every level of the lane, of the chosen notes when there are any, moved by `by` from where the touch found
    /// it: those at an end wait there while the rest go on.
    pub(super) fn lane_shift(&mut self, by: f32) {
        let lane = self.roll.lane;
        let sel = std::mem::take(&mut self.roll.sel);
        let mut notes = self.roll.taken.clone();
        for (i, n) in notes.iter_mut().enumerate() {
            if sel.is_empty() || sel.binary_search(&i).is_ok() {
                let u = level(n, lane).0;
                set_level(n, lane, (u + by).clamp(0.0, 1.0));
            }
        }
        if notes != self.roll_notes() {
            self.roll_edit();
            self.roll_put((notes, sel));
        } else {
            self.roll.sel = sel;
        }
    }

    /// The notes sounding between `a` and `b` on the screen, of the chosen when there are any, take the colour new
    /// notes have.
    pub(super) fn colour_to(&mut self, a: f32, b: f32) {
        let g = self.roll.grid;
        let (from, to) = (g.tick_at(a.min(b) - 1.0), g.tick_at(a.max(b) + 1.0));
        let colour = self.roll.last.colour;
        let sel = std::mem::take(&mut self.roll.sel);
        let on = |i: usize, n: &Note| {
            let mine = sel.is_empty() || sel.binary_search(&i).is_ok();
            mine && n.colour != colour && (n.at as f32) < to && (n.at + n.len) as f32 > from
        };
        if self.roll_notes().iter().enumerate().any(|(i, n)| on(i, n)) {
            self.roll_edit();
            if let Some(notes) = self.notes() {
                notes.iter_mut().enumerate().filter(|(i, n)| on(*i, n)).for_each(|(_, n)| n.colour = colour);
            }
        }
        self.roll.sel = sel;
    }

    /// The lane last touched and the other change places in name; both stay where they are.
    pub(super) fn lanes_swap(&mut self) {
        let r = &mut self.roll;
        if let Some(other) = r.second {
            (r.lane, r.second, r.low) = (other, Some(r.lane), !r.low);
            std::mem::swap(&mut r.lane_r, &mut r.other_r);
        }
    }

    /// The lane under `at` becomes the one touched; whether there is one.
    pub(super) fn lane_under(&mut self, at: (f32, f32)) -> bool {
        if self.roll.lane_size < 0.05 {
            return false;
        }
        if self.roll.second.is_some() && self.roll.other_r.hit(at.0, at.1) {
            self.lanes_swap();
        }
        self.roll.lane_r.hit(at.0, at.1)
    }

    /// A second lane opened, of the velocities or beside them the pans, or shut again.
    pub(super) fn lanes_two(&mut self) {
        let r = &mut self.roll;
        r.second = match r.second {
            Some(_) => None,
            None => Some(usize::from(r.lane == 0)),
        };
        r.low = false;
        if r.second.is_some() {
            r.lane_size = r.lane_size.max(0.4);
        }
    }

    /// The wheel over note `i` turns the level the lane shows, of all the chosen when it is one of them.
    pub(super) fn note_wheel(&mut self, i: usize, by: f32) {
        let (lane, all) = (self.roll.lane, self.roll.sel.binary_search(&i).is_ok());
        self.wheel_step(i as u32);
        let sel = if all { std::mem::take(&mut self.roll.sel) } else { vec![i] };
        self.roll_edit();
        if let Some(notes) = self.notes() {
            for &k in &sel {
                let u = level(&notes[k], lane).0;
                set_level(&mut notes[k], lane, (u + by * notch(lane, false)).clamp(0.0, 1.0));
            }
        }
        if all {
            self.roll.sel = sel;
        }
        self.roll.kept = false;
    }

    /// Begins a turn of the wheel at `place`: another soon after at the same is one step of undo with it.
    fn wheel_step(&mut self, place: u32) {
        let now = crate::clock::now();
        let going =
            self.roll.wheeled.replace((place, now)).is_some_and(|(k, t)| k == place && now - t < super::LONG_PRESS);
        self.drop_hold();
        self.shut_tool(true);
        self.roll.kept = going;
    }

    /// The wheel over the lane turns the levels of the notes that start nearest up or down a notch, less with
    /// `fine`; all turns of one go of the wheel are one step of undo.
    pub(super) fn lane_wheel(&mut self, x: f32, by: f32, fine: bool) {
        let g = self.roll.grid;
        let (lane, sel) = (self.roll.lane, &self.roll.sel);
        let mine = |i: usize| sel.is_empty() || sel.binary_search(&i).is_ok();
        let notes = self.roll_notes().iter().enumerate().filter(|(i, _)| mine(*i));
        let near = notes.map(|(_, n)| ((g.x_of(n.at as f32) - x).abs(), n.at)).min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, at)) = near.filter(|n| n.0 <= (g.px * 0.6).max(24.0)) else { return };
        let notch = notch(lane, fine);
        self.wheel_step(at);
        self.set_levels(|n| (n.at == at).then(|| (level(n, lane).0 + by * notch).clamp(0.0, 1.0)));
        self.roll.kept = false;
    }
}

/// The lane of colours: a palette to pick from, by number of the MIDI channel each stands for, and under it a strip
/// where the notes lie in theirs, to be dragged along. Returns the strip, which is the lane that is touched.
pub(super) fn colours(p: &mut Painter, s: &mut State, roll: &mut Roll, open: &[Note], tint: u32, v: Rect) -> Rect {
    p.rect(v.x, v.y, v.w, v.h, 0.0, look::GROUND);
    let all = NOTE_COLOURS.len();
    // As many as are a finger wide, those about the one picked.
    let fit = ((v.w / TOUCH) as usize).clamp(1, all);
    let picked = usize::from(roll.last.colour).min(all - 1);
    let first = (picked + 1).saturating_sub(fit);
    let (w, tall) = ((v.w / fit as f32).min(TOUCH * 1.4), TOUCH.min(v.h * 0.6));
    for (k, c) in (first..first + fit).enumerate() {
        let t = Target::Create(Cr::Roll(Pr::Colour(c as u8)));
        let r = Rect::new(v.x + k as f32 * w, v.y, w, tall);
        let push = kit::pushed(s, t);
        let b = Rect::new(r.x + 2.0 + push, r.y + S1 + push, r.w - 4.0 - 2.0 * push, r.h - 2.0 * S1 - 2.0 * push);
        let ink = if c == 0 { tint } else { rgb(NOTE_COLOURS[c]) };
        let edge = if c == picked { look::HEAD } else { look::mix(ink, kit::INK1, 0.3) };
        let fill = look::mix(kit::INK2, ink, if c == picked { 1.0 } else { 0.78 + 0.16 * kit::lift(s, t) });
        p.outlined(b.x, b.y, b.w, b.h, kit::R1, fill, if c == picked { 2.0 } else { 0.0 }, edge);
        roll.text.clear();
        if c == 0 {
            roll.text.push_str("Own");
        } else {
            let _ = std::fmt::Write::write_fmt(&mut roll.text, format_args!("{c}"));
        }
        kit::centred(p, b, Style { colour: kit::INK0, ..kit::CAPTION }, &roll.text);
        hit(s, r, t);
    }
    let strip = Rect::new(v.x, v.y + tall, v.w, v.h - tall);
    let (g, sung) = (roll.grid, open.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch))));
    // Each note at its height among the rest, so a chord's lie over one another.
    let rows = f32::from(sung.1.saturating_sub(sung.0)) + 1.0;
    let row = ((strip.h - 6.0) / rows).clamp(3.0, 14.0);
    for (n, chosen) in open.iter().zip(&roll.chosen) {
        let (x0, x1) = (g.x_of(n.at as f32).max(strip.x), g.x_of((n.at + n.len) as f32).min(strip.x + strip.w));
        if x1 <= x0 {
            continue;
        }
        let up = f32::from(n.pitch - sung.0) / (rows - 1.0).max(1.0);
        let y = strip.y + 3.0 + (1.0 - up) * (strip.h - 6.0 - row).max(0.0);
        let ink = hue(n, tint);
        p.rect(x0, y, (x1 - x0 - 1.0).max(2.0), row - 0.5, 1.0, if n.mute { fade(ink, 0x50) } else { ink });
        if *chosen {
            p.outlined(x0, y, (x1 - x0 - 1.0).max(2.0), row - 0.5, 1.0, 0, 1.0, look::HEAD);
        }
    }
    strip
}

#[cfg(test)]
mod tests {
    use super::super::pianoroll::tests::{DESK, PHONE, UPRIGHT, at, ctrl, notes, open, swipe, undo};
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::Mods;

    fn vels(s: &State) -> Vec<u8> {
        s.create.roll_notes().iter().map(|n| n.vel).collect()
    }

    #[test]
    fn a_colour_is_picked_and_dragged_over_the_notes_of_a_lane() {
        for size in [DESK, PHONE, UPRIGHT] {
            let mut s = open(size, &[(0, 2, 60), (0, 2, 64), (3, 1, 62), (6, 1, 60)]);
            s.create.roll_do(Pr::LaneKind(COLOUR_LANE as u8));
            paint_at(&mut s, size.0, size.1);
            let chip = Target::Create(Cr::Roll(Pr::Colour(3)));
            let r = s.rect_of(chip).expect("the palette shows");
            assert!(r.w >= 47.9 && r.h >= 47.9, "a finger wide: {r:?}");
            let mid = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            assert_eq!(s.over(mid.0, mid.1), Some(chip));
            s.create_press(Cr::Roll(Pr::Colour(3)), mid);
            s.create_release(Cr::Roll(Pr::Colour(3)), mid);
            let y = s.create.roll.lane_r.y + 8.0;
            let (a, b) = (at(&s, 1.0, 60).0, at(&s, 3.5, 60).0);
            swipe(&mut s, Pr::Lane, &[(a, y), (b, y)]);
            let got: Vec<u8> = s.create.roll_notes().iter().map(|n| n.colour).collect();
            assert_eq!(got, [3, 3, 3, 0], "each it passed, the chord whole");
            undo(&mut s);
            assert!(s.create.roll_notes().iter().all(|n| n.colour == 0), "one step");
        }
    }

    #[test]
    fn the_last_colour_is_reached_on_a_narrow_screen() {
        let mut s = open(UPRIGHT, &[(0, 1, 60)]);
        s.create.roll_do(Pr::LaneKind(COLOUR_LANE as u8));
        s.create.roll_do(Pr::Colour(16));
        paint_at(&mut s, UPRIGHT.0, UPRIGHT.1);
        assert!(s.rect_of(Target::Create(Cr::Roll(Pr::Colour(16)))).is_some());
    }

    #[test]
    fn levels_move_together_and_keep_their_shape() {
        let mut s = open(DESK, &[(0, 1, 60), (4, 1, 60), (8, 1, 60)]);
        for (n, v) in s.create.project.patterns[0].notes[4].iter_mut().zip([40, 60, 120]) {
            n.vel = v;
        }
        let r = s.create.roll.lane_r;
        let x = at(&s, 2.0, 60).0;
        s.wheel_mods = ctrl();
        swipe(&mut s, Pr::Lane, &[(x, r.y + 60.0), (x, r.y + 40.0), (x, r.y + 60.0)]);
        assert_eq!(vels(&s), [40, 60, 120], "back where it began nothing has changed, the clipped one neither");
        swipe(&mut s, Pr::Lane, &[(x, r.y + 60.0), (x, r.y + 40.0)]);
        let v = vels(&s);
        assert!(v[0] > 45 && v[1] - v[0] == 20 && v[2] == 127, "{v:?}");
        s.create.roll.sel = vec![0];
        s.wheel_mods = Default::default();
        s.create.roll_do(Pr::Together);
        swipe(&mut s, Pr::Lane, &[(x, r.y + 40.0), (x, r.y + 60.0)]);
        assert_eq!(vels(&s)[1..], v[1..], "with some chosen, only of them");
    }

    #[test]
    fn two_lanes_are_drawn_in_each_by_itself_and_change_what_they_show() {
        for size in [DESK, PHONE, UPRIGHT] {
            let mut s = open(size, &[(0, 1, 60), (4, 1, 60)]);
            s.create.roll_do(Pr::Second);
            paint_at(&mut s, size.0, size.1);
            let (top, foot) = (s.create.roll.lane_r, s.create.roll.other_r);
            assert!(foot.h > 40.0 && top.y + top.h <= foot.y, "{top:?} {foot:?}");
            let x = at(&s, 4.0, 60).0;
            swipe(&mut s, Pr::Lane, &[(x, foot.y + foot.h - 1.0)]);
            let n = s.create.roll_notes()[1];
            assert_eq!((n.vel, n.pan, s.create.roll.lane), (100, -64, 1), "the lower one is the pan");
            paint_at(&mut s, size.0, size.1);
            assert_eq!(s.create.roll.lane_r, foot, "each stays where it was");
            swipe(&mut s, Pr::Lane, &[(x, top.y + 7.0)]);
            let n = s.create.roll_notes()[1];
            assert!(n.vel > 120 && n.pan == -64 && s.create.roll.lane == 0, "{n:?}");
            // Asked for what the other shows, they change places.
            s.create.roll_do(Pr::LaneKind(1));
            assert_eq!((s.create.roll.lane, s.create.roll.second), (1, Some(0)));
            paint_at(&mut s, size.0, size.1);
            let b = s.rect_of(Target::Create(Cr::Roll(Pr::Other))).expect("its own button");
            assert!(b.h >= 47.9);
            // The palette keeps its height in half the room.
            s.create.roll_do(Pr::LaneKind(COLOUR_LANE as u8));
            s.create.roll.lane_size = 0.2;
            paint_at(&mut s, size.0, size.1);
            let chip = s.rect_of(Target::Create(Cr::Roll(Pr::Colour(3)))).expect("the palette shows");
            assert!(chip.h >= 47.9 && s.create.roll.grid.r.h >= 100.0, "{chip:?} {:?}", s.create.roll.grid.r);
        }
    }

    #[test]
    fn the_wheel_over_a_note_turns_its_level_and_every_chosen_ones() {
        let mut s = open(DESK, &[(0, 2, 60), (4, 2, 60), (8, 2, 60)]);
        s.wheel_mods = Mods { alt: true, ..Mods::default() };
        let a = at(&s, 1.0, 60);
        s.create_wheel(a.0, a.1, -44.0);
        assert_eq!(vels(&s), [94, 100, 100]);
        s.create.roll.sel = vec![0, 2];
        s.create_wheel(a.0, a.1, -44.0);
        assert_eq!((vels(&s), &s.create.roll.sel[..]), (vec![88, 100, 94], &[0, 2][..]));
        let row = s.create.roll.grid.row;
        let b = at(&s, 6.5, 62);
        s.create_wheel(b.0, b.1, 44.0);
        assert!(s.create.roll.grid.row > row, "off the notes it zooms the rows");
    }

    #[test]
    fn the_wheel_turns_the_level_under_it_as_one_step() {
        let mut s = open(DESK, &[(0, 1, 60), (4, 1, 60)]);
        let r = s.create.roll.lane_r;
        let x = at(&s, 4.0, 60).0;
        for _ in 0..3 {
            s.create_wheel(x, r.y + 20.0, 44.0);
        }
        assert_eq!(vels(&s)[0], 100);
        assert!((117..=121).contains(&vels(&s)[1]), "{:?}", vels(&s));
        undo(&mut s);
        assert_eq!(vels(&s), [100, 100]);
        assert_eq!(notes(&s), [(0, 1, 60), (4, 1, 60)]);
    }
}
