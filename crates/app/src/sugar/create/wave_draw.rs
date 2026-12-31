//! Drawing a wavetable: one cycle at a time under the finger, as its wave or as the strengths of its harmonics, with
//! ready shapes, tools and chance; and its cycles in a strip, to pick, copy, move, take out and turn into each other.

use std::sync::Arc;

use djsugar_studio::instrument::deep::at;
use djsugar_studio::instrument::wavetable::{FRAMES, OWN, Shape, Sheet, Table, Tool};
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::fxui_pics::trace;
use super::kit::{self, Icon, S1, S2};
use super::mixer::TINY;
use super::wave::Wt;
use super::{Cr, Create, Grab, SMALL, SUGAR, TOUCH, hit, say};
use crate::create::look;
use crate::state::{State, Target};

/// What a press on the drawing page touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dr {
    Done,
    /// Drawn as a wave (0) or as harmonics (1).
    As(u8),
    Canvas,
    Shapes,
    Tools,
    Shape(u8),
    Tool(u8),
    Chance,
    /// Tools and chance go to every cycle.
    All,
    Cycle(u8),
    Copy,
    Morph,
    Remove,
    Shift(i8),
}

/// Rows of choices that stand in the strip's place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Menu {
    #[default]
    None,
    Shapes,
    Tools,
}

/// The drawing page's own state.
#[derive(Debug, Default)]
pub(super) struct Draw {
    pub open: bool,
    cycle: usize,
    bars: bool,
    all: bool,
    menu: Menu,
    /// The table as the stroke under way has made it, and where its finger was last.
    work: Option<Sheet>,
    pen: Option<(f32, f32)>,
    canvas: Rect,
    /// The strengths of the open cycle's harmonics, until it changes.
    heights: Option<Vec<f32>>,
    /// The strip's room, how far it is scrolled, and whether the open cycle is to be brought into it.
    strip: Rect,
    scroll: f32,
    find: bool,
    seed: u32,
}

/// A cycle's place in the strip, and the points it is drawn with there.
const THUMB: f32 = 56.0;
const THUMB_POINTS: usize = 24;
/// Cycles a morph puts between two.
const BETWEEN: usize = 6;

impl Draw {
    /// The table is another one now.
    pub(super) fn fresh(&mut self) {
        (self.heights, self.work, self.pen) = (None, None, None);
    }

    /// What stands over the page goes, then the page; false when it was not open.
    pub(super) fn back(&mut self) -> bool {
        if std::mem::take(&mut self.menu) != Menu::None {
            return true;
        }
        std::mem::take(&mut self.open)
    }

    /// The harmonics drawn side by side: as many as a finger or a pointer can tell apart.
    fn count(&self) -> usize {
        if self.canvas.w >= 900.0 { 64 } else { 32 }
    }

    /// Where a touch is on the wave: across 0 to 1, up -1 to 1.
    fn place(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let c = self.canvas;
        (((x - c.x) / c.w.max(1.0)).clamp(0.0, 1.0), (1.0 - 2.0 * (y - c.y) / c.h.max(1.0)).clamp(-1.0, 1.0))
    }

    /// Takes the stroke from one touch to another.
    fn stroke(&mut self, from: (f32, f32), to: (f32, f32)) {
        let (a, b, n, i) = (self.place(from), self.place(to), self.count(), self.cycle);
        let Some(w) = &mut self.work else { return };
        if !self.bars {
            return w.draw(i, a, b);
        }
        // Every harmonic passed over goes to the height the finger had there.
        let column = |x: f32| ((x * n as f32) as usize).min(n - 1);
        let (first, last) = (column(a.0).min(column(b.0)), column(a.0).max(column(b.0)));
        let set: Vec<(usize, f32)> = (first..=last)
            .map(|k| {
                let t = if column(a.0) == column(b.0) {
                    1.0
                } else {
                    (k as f32 - column(a.0) as f32) / (column(b.0) as f32 - column(a.0) as f32)
                };
                let up = (a.1 + (b.1 - a.1) * t + 1.0) * 0.5;
                (k + 1, up * up)
            })
            .collect();
        w.set_harmonics(i, &set);
        self.heights = None;
    }
}

impl Create {
    /// Opens the page on the open oscillator's table: a ready-made one is copied to be the channel's own, unless
    /// another oscillator plays that, which is then the one drawn on.
    pub(super) fn draw_open(&mut self, s: &mut State) {
        let Some(spec) = self.deep() else { return };
        if self.wave_reading() {
            return say(s, "Still reading its cycles".into());
        }
        let (c, o) = (self.channel, self.wave.osc);
        let on = |o: usize| spec.value(at::OSC + o * at::PER_OSC + at::TABLE) as usize;
        let heard = |o: usize| spec.value(at::OSC + o * at::PER_OSC + at::LEVEL) > 0.0;
        let own = self.own_sheet();
        let shared = (0..4).any(|k| k != o && on(k) == OWN && heard(k));
        match own {
            Some(_) if on(o) == OWN => {}
            Some(w) if shared => {
                self.edit();
                self.put_sheet(c, o, w);
                say(s, "The channel's own table, which another oscillator plays too".into());
            }
            _ => {
                // An own table whose file is gone is drawn from the start.
                let from = Table::named(on(o)).unwrap_or_else(Table::basic);
                self.edit();
                self.put_sheet(c, o, Arc::new(Sheet::from_table(from)));
            }
        }
        let n = self.own_sheet().map_or(1, |w| w.len());
        let position = spec.value(at::OSC + o * at::PER_OSC + at::POSITION);
        let d = &mut self.wave.draw;
        d.fresh();
        (d.open, d.find, d.menu) = (true, true, Menu::None);
        d.cycle = (position * (n - 1) as f32).round() as usize;
        self.start(s);
    }

    /// Shows cycle `i` of `n` and has the oscillator read it.
    fn go_to_cycle(&mut self, i: usize, n: usize) {
        let i = i.min(n - 1);
        self.wave.draw.cycle = i;
        (self.wave.draw.heights, self.wave.draw.find) = (None, true);
        let at = if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 };
        self.project.channels[self.channel].turn(at::OSC + self.wave.osc * at::PER_OSC + at::POSITION, at);
    }

    /// Changes the table by `f`, which says the cycle to show after; one step to undo, and heard.
    fn redraw(&mut self, s: &mut State, f: impl FnOnce(&mut Sheet, usize) -> usize) {
        let Some(own) = self.own_sheet() else { return };
        let mut w = (*own).clone();
        let to = f(&mut w, self.wave.draw.cycle.min(own.len() - 1));
        if w == *own {
            return;
        }
        let n = w.len();
        self.edit();
        self.put_sheet(self.channel, self.wave.osc, Arc::new(w));
        self.wave.draw.fresh();
        self.go_to_cycle(to, n);
        self.start(s);
        self.audition();
    }

    pub(super) fn draw_press(&mut self, s: &mut State, t: Dr) {
        let all = self.wave.draw.all;
        // Each change is of the open cycle, or of every one.
        let each = |w: &mut Sheet, i: usize, f: &dyn Fn(&mut Sheet, usize)| {
            if all {
                (0..w.len()).for_each(|k| f(w, k))
            } else {
                f(w, i)
            }
            i
        };
        match t {
            Dr::Done => (self.wave.draw.open, self.wave.draw.menu) = (false, Menu::None),
            Dr::As(n) => self.wave.draw.bars = n == 1,
            Dr::Canvas => {
                let Some(own) = self.own_sheet() else { return };
                self.wave.draw.cycle = self.wave.draw.cycle.min(own.len() - 1);
                self.wave.draw.work = Some((*own).clone());
                self.wave.draw.pen = Some(self.tap);
                self.wave.draw.stroke(self.tap, self.tap);
            }
            Dr::Shapes | Dr::Tools => {
                let menu = if t == Dr::Shapes { Menu::Shapes } else { Menu::Tools };
                self.wave.draw.menu = if self.wave.draw.menu == menu { Menu::None } else { menu };
            }
            Dr::Shape(n) => {
                if let Some((shape, _)) = Shape::ALL.get(usize::from(n)) {
                    self.redraw(s, |w, i| {
                        w.shape(i, *shape);
                        i
                    });
                }
            }
            Dr::Tool(n) => {
                if let Some((tool, _)) = Tool::ALL.get(usize::from(n)) {
                    self.redraw(s, |w, i| each(w, i, &|w, k| w.tool(k, *tool)));
                }
            }
            Dr::Chance => {
                self.wave.draw.seed = self.wave.draw.seed.wrapping_add(super::sound::stamp() as u32 | 1);
                let seed = self.wave.draw.seed;
                self.redraw(s, |w, i| each(w, i, &|w, k| w.chance(k, seed.wrapping_add(k as u32 * 101))));
            }
            Dr::All => self.wave.draw.all ^= true,
            // Picked when the finger lifts, so the strip can be dragged along.
            Dr::Cycle(_) => self.grab = Some(Grab::Level(self.wave.draw.scroll)),
            Dr::Copy => {
                if self.own_sheet().is_some_and(|w| w.len() == FRAMES) {
                    return say(s, format!("A table holds {FRAMES} cycles at most"));
                }
                self.redraw(s, |w, i| i + usize::from(w.duplicate(i)));
            }
            Dr::Morph => self.morph(s),
            Dr::Remove => {
                if self.own_sheet().is_some_and(|w| w.len() == 1) {
                    return say(s, "The last cycle stays".into());
                }
                self.redraw(s, |w, i| {
                    w.remove(i);
                    i.min(w.len() - 1)
                });
            }
            Dr::Shift(by) => self.redraw(s, |w, i| {
                let to = i.saturating_add_signed(by.into()).min(w.len() - 1);
                w.shift(i, to);
                to
            }),
        }
    }

    /// Fills the way from the open cycle to the next, or between them all, with cycles that turn one into the other.
    fn morph(&mut self, s: &mut State) {
        let all = self.wave.draw.all;
        let Some(own) = self.own_sheet() else { return };
        let (n, i) = (own.len(), self.wave.draw.cycle);
        let why = if n == FRAMES {
            Some("The table is full")
        } else if n < 2 || (!all && i + 1 >= n) {
            Some("Morph fills the way to the next cycle: pick one that has a next")
        } else {
            None
        };
        if let Some(why) = why {
            return say(s, why.into());
        }
        self.redraw(s, |w, i| {
            if !all {
                w.morph(i, BETWEEN);
                return i;
            }
            let each = ((FRAMES - n) / (n - 1)).clamp(1, BETWEEN);
            // From the end, so the places before stay as they are.
            for k in (0..n - 1).rev() {
                w.morph(k, each);
            }
            i * (each + 1)
        });
    }

    pub(super) fn draw_drag(&mut self, t: Dr, at: (f32, f32)) {
        match (t, self.grab) {
            (Dr::Canvas, _) => {
                if let Some(from) = self.wave.draw.pen.replace(at) {
                    self.wave.draw.stroke(from, at);
                }
            }
            (Dr::Cycle(_), Some(Grab::Level(from))) => {
                self.wave.draw.scroll = (from - (at.0 - self.tap.0)).max(0.0);
                self.wave.draw.find = false;
            }
            _ => {}
        }
    }

    pub(super) fn draw_release(&mut self, s: &mut State, t: Dr, still: bool) {
        match t {
            Dr::Canvas => {
                if let Some(w) = self.wave.draw.work.take() {
                    self.redraw(s, |own, i| {
                        *own = w;
                        i
                    });
                }
            }
            Dr::Cycle(i) if still => {
                let Some(n) = self.own_sheet().map(|w| w.len()) else { return };
                self.edit();
                self.go_to_cycle(i.into(), n);
                self.start(s);
                self.audition();
            }
            _ => {}
        }
    }

    pub(super) fn draw_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let own = self.own_sheet();
        // Undone past the table, or on another channel, there is nothing to draw on.
        let Some(own) = own else {
            self.wave.draw.open = false;
            return;
        };
        let t = |d| Target::Create(Cr::Wave(Wt::On(d)));
        let n = own.len();
        let last = self.wave.draw.cycle;
        self.wave.draw.cycle = last.min(n - 1);
        if last != self.wave.draw.cycle {
            self.wave.draw.heights = None;
        }
        let tint = look::hue(self.channel);
        let d = &self.wave.draw;
        let tools = [
            (Icon::Bass, "Shape", d.menu == Menu::Shapes, Dr::Shapes),
            (Icon::Tools, "Tools", d.menu == Menu::Tools, Dr::Tools),
            (Icon::Dice, "Chance", false, Dr::Chance),
            (Icon::Select, "All cycles", d.all, Dr::All),
        ];
        let y = r.y + 4.0;
        kit::tool(p, s, Rect::new(r.x, y, 84.0, 40.0), (Some(Icon::Check), "Done"), kit::Look::Plain, t(Dr::Done));
        let on = usize::from(d.bars);
        let tabs = Rect::new(r.x + 92.0, y, 188.0, 40.0);
        kit::tabs(p, s, tabs, &["Wave", "Harmonics"], (on, on as f32), |n| t(Dr::As(n as u8)));
        let widths = tools.map(|t| kit::tool_width(p, Some(t.0), t.1, false));
        let all: f32 = widths.iter().map(|w| w + S1).sum();
        let one = tabs.x + tabs.w + S2 + all <= r.x + r.w;
        let (mut x, y) = if one { (tabs.x + tabs.w + S2, y) } else { (r.x, y + TOUCH) };
        for ((mark, label, on, d), w) in tools.into_iter().zip(widths) {
            let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Quiet };
            kit::tool(p, s, Rect::new(x, y, w, 40.0), (Some(mark), label), look, t(d));
            x += w + S1;
        }
        let y = y + TOUCH;
        // The rows of a menu, or the strip of cycles, under the picture.
        let menu = self.wave.draw.menu;
        let chips: Vec<(&str, Dr)> = match menu {
            Menu::None => Vec::new(),
            Menu::Shapes => Shape::ALL.iter().zip(0u8..).map(|(x, i)| (x.1, Dr::Shape(i))).collect(),
            Menu::Tools => Tool::ALL.iter().zip(0u8..).map(|(x, i)| (x.1, Dr::Tool(i))).collect(),
        };
        let cols = ((r.w / 92.0).floor() as usize).clamp(1, chips.len().max(1));
        let foot = TOUCH * chips.len().div_ceil(cols).max(1) as f32;
        let canvas = Rect::new(r.x, y, r.w, (r.y + r.h - y - foot - S1).max(TOUCH));
        self.wave.draw.canvas = canvas;
        self.canvas(p, s, canvas, &own, tint);
        let foot = Rect::new(r.x, canvas.y + canvas.h + S1, r.w, foot);
        if menu == Menu::None {
            return self.cycles(p, s, foot, &own, tint);
        }
        let w = (foot.w / cols as f32).min(140.0);
        for (k, &(label, d)) in chips.iter().enumerate() {
            let b = Rect::new(foot.x + (k % cols) as f32 * w, foot.y + 4.0 + (k / cols) as f32 * TOUCH, w - S1, 40.0);
            kit::button(p, s, b, label, kit::Look::Plain, t(d));
        }
    }

    /// The open cycle, large, to draw on.
    fn canvas(&mut self, p: &mut Painter, s: &mut State, c: Rect, own: &Sheet, tint: u32) {
        kit::well(p, c);
        hit(s, c, Target::Create(Cr::Wave(Wt::On(Dr::Canvas))));
        let count = self.wave.draw.count();
        let d = &mut self.wave.draw;
        let i = d.cycle;
        let w = d.work.as_ref().unwrap_or(own);
        let mid = c.y + c.h * 0.5;
        if d.bars {
            let heights = d.heights.get_or_insert_with(|| w.harmonics(i, 64));
            let wide = c.w / count as f32;
            for (k, v) in heights.iter().take(count).enumerate() {
                let (x, h) = (c.x + k as f32 * wide, v.sqrt().min(1.0) * (c.h - 2.0));
                if k % 8 == 0 && k > 0 {
                    p.rect(x, c.y + 1.0, 1.0, c.h - 2.0, 0.0, kit::LINE_SOFT);
                }
                // One that is not there still has a foot, to be seen as a place to draw.
                let ink = if h < 2.0 { kit::INK4 } else { tint };
                p.rect(x + wide * 0.14, c.y + c.h - 1.0 - h.max(2.0), wide * 0.72, h.max(2.0), 1.0, ink);
            }
            for k in [1, 8, 16, 32, 64].into_iter().filter(|k| *k <= count) {
                let label = k.to_string();
                let x = c.x + (k as f32 - 0.5) * wide - p.text_width(TINY, &label) * 0.5;
                p.text(x.max(c.x + 2.0), c.y + 20.0, TINY, &label);
            }
        } else {
            for q in 1..4 {
                p.rect(c.x + c.w * q as f32 / 4.0, c.y + 1.0, 1.0, c.h - 2.0, 0.0, kit::LINE_SOFT);
            }
            p.rect(c.x, mid, c.w, 1.0, 0.0, kit::LINE);
            let n = (c.w / 2.0).max(2.0) as usize;
            let y = |i: usize, k: usize| mid - w.at(i, k as f32 / n as f32) * (c.h * 0.5 - 2.0);
            trace(p, c, n, |k| y(i, k), tint, mid, look::mix(kit::INK0, tint, 0.18));
            // The next cycle behind it, to draw towards.
            if i + 1 < w.len() {
                trace(p, c, n / 2, |k| y(i + 1, k * 2), look::mix(kit::INK3, tint, 0.45), 0.0, 0);
            }
            trace(p, c, n, |k| y(i, k), look::mix(tint, look::HEAD, 0.3), 0.0, 0);
        }
        let words = format!("Cycle {} of {}", i + 1, w.len());
        // Beside the last harmonic's number.
        let x = c.x + c.w - p.text_width(kit::CAPTION, &words) - if d.bars { 40.0 } else { S2 };
        p.text(x, c.y + 14.0, kit::CAPTION, &words);
        if d.work.is_none() && w.points()[i].iter().all(|v| *v == 0) {
            kit::centred(p, Rect::new(c.x, mid - 26.0, c.w, 20.0), SMALL, "Draw a wave with your finger");
        }
    }

    /// The cycles side by side, the open one ringed, and what is done with them at the end.
    fn cycles(&mut self, p: &mut Painter, s: &mut State, r: Rect, own: &Sheet, tint: u32) {
        let t = |d| Target::Create(Cr::Wave(Wt::On(d)));
        let tools = [
            (Icon::Left, "Earlier", Dr::Shift(-1)),
            (Icon::Right, "Later", Dr::Shift(1)),
            (Icon::Clone, "Copy", Dr::Copy),
            (Icon::Slide, "Morph", Dr::Morph),
            (Icon::Delete, "Delete", Dr::Remove),
        ];
        let width = tools.len() as f32 * (TOUCH + S1);
        for (k, (mark, label, d)) in tools.into_iter().enumerate() {
            let b = Rect::new(r.x + r.w - width + k as f32 * (TOUCH + S1) + S1, r.y, TOUCH, r.h);
            kit::tool(p, s, b, (Some(mark), label), kit::Look::Quiet, t(d));
        }
        let room = Rect::new(r.x, r.y, r.w - width - S2, r.h);
        let (n, d) = (own.len(), &mut self.wave.draw);
        // Whole ones only.
        let fit = (room.w / THUMB).floor().max(1.0);
        let place = d.cycle as f32 * THUMB;
        if std::mem::take(&mut d.find) {
            d.scroll = d.scroll.clamp((place - (fit - 1.0) * THUMB).max(0.0), place);
        }
        d.scroll = d.scroll.min((n as f32 - fit).max(0.0) * THUMB);
        d.strip = room;
        let first = (d.scroll / THUMB).round() as usize;
        let (open, w) = (d.cycle, d.work.as_ref().unwrap_or(own));
        for i in first..n.min(first + fit as usize) {
            let b = Rect::new(room.x + (i - first) as f32 * THUMB, room.y, THUMB - S1, room.h);
            let (fill, edge, ink) = if i == open {
                (look::mix(kit::INK2, tint, 0.42), look::HEAD, look::mix(tint, look::HEAD, 0.3))
            } else {
                (kit::INK2, kit::LINE_SOFT, tint)
            };
            p.outlined(b.x, b.y, b.w, b.h, kit::R1, fill, if i == open { 1.5 } else { 1.0 }, edge);
            let g = Rect::new(b.x + 4.0, b.y + 5.0, b.w - 8.0, b.h - 10.0);
            let y = |k: usize| g.y + g.h * 0.5 * (1.0 - w.at(i, k as f32 / THUMB_POINTS as f32));
            trace(p, g, THUMB_POINTS, y, ink, 0.0, 0);
            hit(s, Rect::new(b.x, b.y, THUMB, b.h), t(Dr::Cycle(i as u8)));
        }
        if n as f32 > fit {
            let (w, all) = (fit * THUMB - S1, n as f32);
            p.rect(room.x + w * first as f32 / all, room.y + room.h - 2.0, w * fit / all, 2.0, 1.0, kit::TEXT3);
        }
    }

    /// A wheel over the strip moves it along.
    pub(super) fn strip_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        let over = self.wave_shown() && self.wave.draw.open && self.wave.draw.strip.hit(x, y);
        if over {
            self.wave.draw.scroll = (self.wave.draw.scroll - dy).max(0.0);
        }
        over
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, tap};
    use super::*;
    use crate::create::Sound;
    use crate::state::View;

    /// The drawing page on a table of one sine.
    fn open() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Wave(Arc::default()));
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Wave(Wt::Page));
        s.with_create(|c, s| c.draw_open(s));
        paint_at(&mut s, 890.0, 411.0);
        s
    }

    fn own(s: &State) -> Arc<Sheet> {
        s.create.own_sheet().expect("its own table")
    }

    fn go(s: &mut State, t: Dr) {
        paint_at(s, 890.0, 411.0);
        tap(s, Cr::Wave(Wt::On(t)));
        paint_at(s, 890.0, 411.0);
    }

    /// A finger from one place on the picture to another, across and up 0 to 1.
    fn stroke(s: &mut State, from: (f32, f32), to: (f32, f32)) {
        let c = s.create.wave.draw.canvas;
        let at = |(x, y): (f32, f32)| (c.x + x * c.w, c.y + (1.0 - y) * c.h);
        let t = Cr::Wave(Wt::On(Dr::Canvas));
        s.create_press(t, at(from));
        s.create_drag(t, at(to).0, at(to).1);
        s.create_release(t, at(to));
        paint_at(s, 890.0, 411.0);
    }

    #[test]
    fn a_stroke_draws_on_the_cycle_and_is_one_step_to_undo() {
        let mut s = open();
        let before = own(&s);
        stroke(&mut s, (0.0, 1.0), (0.5, 0.75));
        let after = own(&s);
        assert!((after.at(0, 0.25) - 0.75).abs() < 0.02 && (after.at(0, 0.49) - 0.5).abs() < 0.03);
        assert_eq!(after.at(0, 0.75), before.at(0, 0.75));
        s.create_press(Cr::Undo, (0.0, 0.0));
        paint_at(&mut s, 890.0, 411.0);
        assert!(own(&s) == before && s.create.wave.draw.open);
    }

    #[test]
    fn harmonics_are_drawn_as_bars_every_one_passed_over() {
        let mut s = open();
        go(&mut s, Dr::As(1));
        assert_eq!(s.create.wave.draw.count(), 32);
        // From the first to the eighth at half the height: a quarter as strong.
        stroke(&mut s, (0.01, 0.5), (7.5 / 32.0, 0.5));
        let h = own(&s).harmonics(0, 10);
        assert!(h[..8].iter().all(|v| (v / h[0] - 1.0).abs() < 0.05) && h[8] < 0.01, "{h:?}");
        let heights = s.create.wave.draw.heights.clone().expect("drawn");
        assert!((heights[3] - h[3]).abs() < 1e-3, "and shown as they are");
    }

    #[test]
    fn cycles_are_copied_shaped_morphed_moved_and_taken_out() {
        let mut s = open();
        go(&mut s, Dr::Morph);
        assert!(own(&s).len() == 1 && s.toast.is_some(), "there is no next one");
        go(&mut s, Dr::Copy);
        assert_eq!((own(&s).len(), s.create.wave.draw.cycle), (2, 1), "the copy is open");
        assert_eq!(s.create.deep().unwrap().value(at::POSITION), 1.0, "and the one heard");
        go(&mut s, Dr::Shapes);
        go(&mut s, Dr::Shape(2));
        go(&mut s, Dr::Shapes);
        assert!(own(&s).at(1, 0.02) > 0.9);
        go(&mut s, Dr::Shift(-1));
        assert!(own(&s).at(0, 0.02) > 0.9 && s.create.wave.draw.cycle == 0);
        go(&mut s, Dr::Morph);
        assert_eq!(own(&s).len(), 2 + BETWEEN);
        go(&mut s, Dr::All);
        go(&mut s, Dr::Tools);
        go(&mut s, Dr::Tool(3));
        go(&mut s, Dr::Tools);
        assert!(own(&s).at(0, 0.02) < -0.9 && own(&s).at(7, 0.25) < -0.9, "all are flipped");
        go(&mut s, Dr::Morph);
        assert!((50..=FRAMES).contains(&own(&s).len()));
        go(&mut s, Dr::Cycle(3));
        assert_eq!(s.create.wave.draw.cycle, 3);
        go(&mut s, Dr::Remove);
        assert_eq!(s.create.wave.draw.cycle, 3, "the next one takes its place");
        go(&mut s, Dr::All);
        let before = own(&s);
        go(&mut s, Dr::Chance);
        assert!(own(&s).points()[3] != before.points()[3] && own(&s).points()[4] == before.points()[4]);
        go(&mut s, Dr::Done);
        assert!(!s.create.wave.draw.open);
    }

    #[test]
    fn a_ready_made_table_is_copied_to_draw_on_and_one_two_oscillators_play_is_shared() {
        let mut s = open();
        let c = s.create.channel;
        s.create.wave.draw.open = false;
        let table = |o: usize| at::OSC + o * at::PER_OSC + at::TABLE;
        let drawn = own(&s);
        s.create.wave.osc = 1;
        s.with_create(|c, s| c.draw_open(s));
        assert!(Arc::ptr_eq(&own(&s), &drawn), "A plays it, so B draws on the same");
        assert_eq!(s.create.deep().unwrap().value(table(1)), OWN as f32);
        s.create.project.channels[c].turn(table(1), 2.0);
        s.create.project.channels[c].turn(table(0), 2.0);
        s.with_create(|c, s| c.draw_open(s));
        assert_eq!(own(&s).len(), Table::named(2).unwrap().frames(), "none plays it: the ready-made one is copied");
        // Undone past there being a table, the page goes with it.
        s.create.project.set_sound(c, Sound::Bass808);
        paint_at(&mut s, 890.0, 411.0);
        assert!(!s.create.wave_shown());
    }
}
