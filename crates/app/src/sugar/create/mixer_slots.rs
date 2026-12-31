//! The mixer's effect slots by hand: each strip's ten as rows with their light and how much is mixed in, the chosen
//! strip's larger ones in the column, a slot lifted and put down anywhere on any strip, and what can be done with one.

use djsugar_studio::param::{INSERT_MIX, INSERT_ON, ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::Fx;
use super::kit::{self, S1, S2, S3, S4};
use super::mixer::{Ask, Mx, VALUE, cut, tint_of};
use super::{BODY, Cr, Create, SMALL, SUGAR, TEXT, TOUCH, chip, fade, hit, say};
use crate::create::{Insert, SLOTS, look};
use crate::state::{State, Target};

/// A row on a strip, for a pointer: a finger has the column's.
const ROW: f32 = 20.0;
/// How far a pointer goes before the slot it holds comes along.
const LIFT: f32 = 6.0;
/// The part of a column's row that shows and turns the mix.
const MIX_W: f32 = 84.0;

/// What can be done with the slot whose menu is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    On,
    Replace,
    Out,
    Copy,
    Paste,
    Double,
    Up,
    Down,
    Move,
}

/// A slot under the finger that lifted it.
#[derive(Clone, Copy, Debug)]
struct Carried {
    from: (usize, u8),
    at: (f32, f32),
    /// It has gone somewhere: let go before that, a finger that held it opens its menu.
    moved: bool,
}

/// Where a strip's slots were drawn: the part of the screen that is the strip's, its first row's top and a row's
/// height, 0 where only its head shows.
#[derive(Clone, Copy, Debug)]
struct Rows {
    strip: usize,
    area: Rect,
    top: f32,
    row: f32,
}

/// The slots' own state, one field of the desk.
#[derive(Debug, Default)]
pub(super) struct Hand {
    carried: Option<Carried>,
    /// The slot whose menu is open, and what it was opened from.
    menu: Option<((usize, u8), Rect)>,
    copied: Option<Insert>,
    rows: Vec<Rows>,
}

impl Hand {
    pub fn carrying(&self) -> bool {
        self.carried.is_some()
    }

    /// Starts a frame: what was drawn before is gone.
    pub fn start(&mut self) {
        self.rows.clear();
    }
}

/// The light of a slot: lit while its effect works, hollow and struck through while it is passed by.
fn lamp(p: &mut Painter, (cx, cy): (f32, f32), rad: f32, on: bool, tint: u32) {
    let b = Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0);
    if on {
        p.glow(b.x, b.y, b.w, b.h, rad, rad, fade(tint, 0x70));
        p.rect(b.x, b.y, b.w, b.h, rad, tint);
    } else {
        p.outlined(b.x, b.y, b.w, b.h, rad, 0, 1.5, kit::TEXT3);
        p.line((b.x, b.y + b.h), (b.x + b.w, b.y), 1.5, kit::TEXT3);
    }
}

fn knob(i: usize, k: usize, index: u8) -> ParamId {
    ParamId::new(i as u16, Slot::Insert(k as u8), index)
}

impl Create {
    /// How high the strips' lists are: as many rows as the fullest strip needs and one to add in.
    pub(super) fn list_height(&self) -> f32 {
        let most = (0..self.project.strips.len()).map(|i| self.project.filled(i).count()).max().unwrap_or(0);
        (most + 1).clamp(3, SLOTS) as f32 * ROW + S2
    }

    /// Strip `i`'s slots as rows in `b`: a pointer switches, opens, carries and mixes each; a finger chooses the
    /// strip, whose slots are in the column.
    pub(super) fn strip_slots(&mut self, p: &mut Painter, s: &mut State, b: Rect, room: Rect, i: usize) {
        let st = &self.project.strips[i];
        let tint = tint_of(i, st);
        p.rect(b.x, b.y, b.w, b.h, kit::R1, kit::INK0);
        let pointer = !s.fingered;
        if !pointer && let Some(r) = cut(b, room) {
            hit(s, r, Target::Create(Cr::Mix(Mx::Pick(i))));
        }
        let lifted = self.desk.hand.carried.map(|c| c.from);
        let mut n = 0;
        for k in self.project.filled(i) {
            let ins = &st.inserts[k];
            let r = Rect::new(b.x, b.y + S1 + n as f32 * ROW, b.w, ROW);
            n += 1;
            let t = Target::Create(Cr::Mix(Mx::Row(i, k as u8)));
            let lit = if pointer { kit::lift(s, t) } else { 0.0 };
            if lit > 0.0 {
                p.rect(r.x + 1.0, r.y, r.w - 2.0, r.h, kit::R1, fade(kit::INK4, (lit * 255.0) as u32));
            }
            let on = !ins.off && !st.fx_off;
            lamp(p, (r.x + 10.0, r.y + ROW * 0.5), 3.5, on, tint);
            let ink = match (lifted == Some((i, k as u8)), on) {
                (true, _) => kit::LINE,
                (_, true) => TEXT,
                _ => kit::TEXT3,
            };
            p.text_in(r.x + 20.0, r.y + 14.0, r.w - 42.0, Style { colour: ink, ..VALUE }, &self.slot_name(ins));
            // How much of it is mixed in, as a bar that stands.
            let bar = Rect::new(r.x + r.w - 13.0, r.y + 4.0, 5.0, ROW - 8.0);
            p.rect(bar.x, bar.y, bar.w, bar.h, 1.5, kit::INK3);
            let h = bar.h * ins.mix;
            p.rect(bar.x, bar.y + bar.h - h, bar.w, h, 1.5, if on { fade(tint, 0xc0) } else { kit::TEXT3 });
            if pointer {
                for (x, w, t) in [
                    (r.x, 20.0, Cr::Mix(Mx::Lamp(i, k as u8))),
                    (r.x + 20.0, r.w - 40.0, Cr::Mix(Mx::Row(i, k as u8))),
                    (r.x + r.w - 20.0, 20.0, Cr::Turn(knob(i, k, INSERT_MIX))),
                ] {
                    if let Some(r) = cut(Rect::new(x, r.y, w, r.h), room) {
                        hit(s, r, Target::Create(t));
                    }
                }
            }
        }
        let foot = Rect::new(b.x, b.y + S1 + n as f32 * ROW, b.w, ROW);
        if pointer && n < SLOTS && foot.y + foot.h <= b.y + b.h {
            let t = Target::Create(Cr::Mix(Mx::Plus(i)));
            let ink = look::mix(kit::LINE, TEXT, kit::lift(s, t));
            kit::icon(p, (foot.x + foot.w * 0.5, foot.y + ROW * 0.5), 5.0, kit::Icon::Plus, ink);
            if let Some(r) = cut(foot, room) {
                hit(s, r, t);
            }
        }
    }

    /// Strip `i` drawn over `area`, its rows from `top` or only its head: a slot can be put down there.
    pub(super) fn strip_rows(&mut self, i: usize, area: Rect, top: Option<f32>) {
        let (top, row) = top.map_or((0.0, 0.0), |y| (y + S1, ROW));
        self.desk.hand.rows.push(Rows { strip: i, area, top, row });
    }

    /// The chosen strip's filled slots, each with its light, its name (opened by a tap, carried once lifted) and how
    /// much of it is mixed in, and a way to add another. Returns where they end.
    pub(super) fn slots(&mut self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize) -> f32 {
        self.desk.hand.rows.push(Rows { strip: i, area: room, top: r.y, row: TOUCH + S1 });
        let st = &self.project.strips[i];
        let tint = tint_of(i, st);
        let lifted = self.desk.hand.carried.map(|c| c.from);
        let mut y = r.y;
        let mut n = 0;
        for k in self.project.filled(i) {
            let ins = &st.inserts[k];
            let b = Rect::new(r.x, y, r.w, TOUCH);
            y += TOUCH + S1;
            n += 1;
            if cut(b, room).is_none() {
                continue;
            }
            let on = !ins.off && !st.fx_off;
            let t = Cr::Mix(Mx::Slot(k as u8));
            let gone = lifted == Some((i, k as u8));
            let ground = look::mix(kit::INK0, kit::INK4, kit::lift(s, Target::Create(t)));
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, ground, 1.0, kit::LINE_SOFT);
            lamp(p, (b.x + TOUCH * 0.5, b.y + TOUCH * 0.5), 6.0, on, tint);
            let ink = match (gone, on) {
                (true, _) => kit::TEXT3,
                (_, true) => TEXT,
                _ => kit::TEXT3,
            };
            let name = self.slot_name(ins);
            let st = Style { colour: ink, ..kit::BODY };
            p.text_in(b.x + TOUCH, b.y + 29.0, b.w - TOUCH - MIX_W - S1, st, &name);
            // How much of it is mixed in, dragged across.
            let bar = Rect::new(b.x + b.w - MIX_W, b.y + 28.0, MIX_W - S3, 6.0);
            let mix = Style { colour: if on { kit::TEXT2 } else { kit::TEXT3 }, ..kit::CAPTION };
            p.text(bar.x, b.y + 21.0, mix, &format!("Mix {:.0}%", ins.mix * 100.0));
            p.rect(bar.x, bar.y, bar.w, bar.h, 3.0, kit::INK3);
            p.rect(bar.x, bar.y, bar.w * ins.mix, bar.h, 3.0, if on { fade(tint, 0xc0) } else { kit::TEXT3 });
            for (x, w, t) in [
                (b.x, TOUCH, Cr::Mix(Mx::SlotOn(k as u8))),
                (b.x + TOUCH, b.w - TOUCH - MIX_W, t),
                (b.x + b.w - MIX_W, MIX_W, Cr::Turn(knob(i, k, INSERT_MIX))),
            ] {
                if let Some(r) = cut(Rect::new(x, b.y, w, TOUCH), room) {
                    hit(s, r, Target::Create(t));
                }
            }
        }
        if n < SLOTS {
            self.wide_button(p, s, Rect::new(r.x, y, r.w, TOUCH), room, "Add effect", Cr::Mix(Mx::Fill));
            y += TOUCH + S1;
        }
        y
    }

    /// A slot pressed: nothing yet, as it may be tapped, carried or, by a finger, scrolled along.
    pub(super) fn slot_press(&mut self) {
        self.desk.hand.carried = None;
    }

    /// A slot let through or passed by.
    pub(super) fn slot_switch(&mut self, i: usize, k: u8) {
        self.edit();
        self.project.strips[i].inserts[usize::from(k)].off ^= true;
    }

    /// The picker opened for a new effect after strip `i`'s last.
    pub(super) fn slot_add(&mut self, s: &mut State, i: usize) {
        self.desk.strip = i;
        // The slot behind the last one, so that it comes last; one left free further up when there is none.
        let last = self.project.filled(i).last().map_or(0, |k| k + 1);
        let empty = |k: &usize| self.project.strips[i].inserts[*k].is_empty();
        match (last..SLOTS).find(empty).or_else(|| (0..last).rfind(empty)) {
            Some(k) => {
                self.insert = Some((i, k as u8));
                self.fx_press(s, Fx::Pick);
            }
            None => say(s, format!("All {SLOTS} slots are filled")),
        }
    }

    /// Slot `k` of strip `i` dragged to `at`. A pointer takes it along; a finger only once it was held, and scrolls
    /// before that. False when it is not carried.
    pub(super) fn slot_drag(&mut self, from: (usize, u8), at: (f32, f32)) -> bool {
        let far = (at.0 - self.tap.0).hypot(at.1 - self.tap.1) > LIFT;
        match &mut self.desk.hand.carried {
            Some(c) => (c.at, c.moved) = (at, c.moved || far),
            None if self.roll.mouse && far => {
                self.desk.hand.carried = Some(Carried { from, at, moved: true });
            }
            None => return self.roll.mouse,
        }
        true
    }

    /// Slot `from` held, or right clicked: lifted by a finger, its menu opened by a click.
    pub(super) fn slot_hold(&mut self, s: &State, from: (usize, u8), t: Mx, at: (f32, f32)) {
        if s.right_clicked() {
            self.slot_menu(s, from, t);
        } else {
            self.desk.hand.carried = Some(Carried { from, at, moved: false });
        }
    }

    fn slot_menu(&mut self, s: &State, from: (usize, u8), t: Mx) {
        self.desk.strip = from.0;
        self.desk.hand.menu = s.rect_of(Target::Create(Cr::Mix(t))).map(|r| (from, r));
    }

    /// The slot let go: put down where it was carried, its menu opened where a finger only held it, or its effect
    /// opened by a tap.
    pub(super) fn slot_release(&mut self, s: &mut State, from: (usize, u8), t: Mx, still: bool) {
        match self.desk.hand.carried.take() {
            Some(c) if c.moved => self.slot_put(s, c),
            Some(_) => self.slot_menu(s, from, t),
            None if still && self.desk.hand.menu.is_none() => {
                (self.desk.strip, self.insert) = (from.0, Some(from));
            }
            None => {}
        }
    }

    /// The strip under the slot carried and before which of its effects it goes there. On its own strip it takes the
    /// place of the row it is over; on another it goes into the gap nearest it.
    fn slot_land(&self, c: Carried) -> Option<(usize, usize)> {
        let (x, y) = c.at;
        if let Some(strip) = self.map_strip(x, y) {
            return Some((strip, SLOTS));
        }
        let r = self.desk.hand.rows.iter().rev().find(|r| r.area.hit(x, y))?;
        let n = self.project.filled(r.strip).count();
        if r.row == 0.0 {
            return Some((r.strip, n));
        }
        let at = (y - r.top) / r.row;
        let own = self.project.filled(r.strip).position(|k| k == usize::from(c.from.1));
        let row = match own.filter(|_| r.strip == c.from.0 && !self.copying()) {
            Some(own) => {
                let over = (at.max(0.0) as usize).min(n - 1);
                over + usize::from(over > own)
            }
            None => at.round().clamp(0.0, n as f32) as usize,
        };
        Some((r.strip, row))
    }

    /// Whether Ctrl is held, which leaves the slot carried where it was and puts a copy down.
    fn copying(&self) -> bool {
        self.roll.mods.ctrl
    }

    fn slot_put(&mut self, s: &mut State, c: Carried) {
        let Some((to, row)) = self.slot_land(c) else { return };
        let (i, k) = (c.from.0, usize::from(c.from.1));
        let copy = self.copying();
        if (copy || to != i) && self.project.filled(to).count() >= SLOTS {
            return say(s, format!("All {SLOTS} slots of {} are filled", self.project.strips[to].name));
        }
        // Put down beside itself it stays where it is.
        let own = self.project.filled(i).position(|x| x == k);
        if !copy && to == i && own.is_none_or(|n| row == n || row == n + 1) {
            return;
        }
        self.edit();
        if copy {
            let ins = self.project.strips[i].inserts[k];
            self.project.put_insert(to, row, ins);
        } else {
            self.project.carry_insert((i, k), to, row);
        }
        self.desk.strip = to;
    }

    pub(super) fn slot_act(&mut self, s: &mut State, a: Act) {
        let Some(((i, k), _)) = self.desk.hand.menu.take() else { return };
        let k = usize::from(k);
        let row = self.project.filled(i).position(|x| x == k).unwrap_or(0);
        let ins = self.project.strips[i].inserts[k];
        match a {
            Act::On => self.slot_switch(i, k as u8),
            Act::Replace => {
                self.insert = Some((i, k as u8));
                self.fx_press(s, Fx::Pick);
            }
            Act::Out => {
                self.edit();
                self.project.strips[i].inserts[k] = Insert::new(0);
            }
            Act::Copy => {
                self.desk.hand.copied = Some(ins);
                say(s, format!("{} copied", self.slot_name(&ins)));
            }
            Act::Paste | Act::Double => {
                let ins = if a == Act::Double { Some(ins) } else { self.desk.hand.copied };
                if let Some(ins) = ins {
                    self.edit();
                    self.project.put_insert(i, row + 1, ins);
                }
            }
            Act::Up | Act::Down => {
                self.edit();
                self.project.carry_insert((i, k), i, if a == Act::Up { row.saturating_sub(1) } else { row + 2 });
            }
            Act::Move => (self.desk.ask, self.desk.open) = (Some(Ask::Effect(k as u8)), true),
        }
    }

    /// The effect in slot `k` of strip `i` put after the last one of strip `to`.
    pub(super) fn slot_send(&mut self, s: &mut State, (i, k): (usize, u8), to: usize) {
        let name = self.slot_name(&self.project.strips[i].inserts[usize::from(k)]).into_owned();
        self.edit();
        if self.project.carry_insert((i, usize::from(k)), to, SLOTS).is_some() {
            say(s, format!("{name} is on {} now", self.project.strips[to].name));
        }
    }

    pub(super) fn slot_menu_shut(&mut self) -> bool {
        self.desk.hand.menu.take().is_some()
    }

    /// Over the mixer: where the slot carried would go and the slot itself by the finger, or a slot's menu.
    pub(super) fn slot_over(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let held = |t| matches!(t, Target::Create(Cr::Mix(Mx::Slot(_) | Mx::Row(..))));
        // The finger was taken away without lifting: the slot goes back.
        if self.desk.hand.carrying() && s.fingers_on(held).is_empty() {
            self.desk.hand.carried = None;
        }
        if let Some(c) = self.desk.hand.carried {
            return self.slot_ghost(p, r, c);
        }
        let Some(((i, k), from)) = self.desk.hand.menu else { return };
        let Some(ins) = self.project.strips.get(i).map(|st| st.inserts[usize::from(k)]).filter(|x| !x.is_empty())
        else {
            self.desk.hand.menu = None;
            return;
        };
        hit(s, r, Target::Create(Cr::Mix(Mx::ActShut)));
        p.layer();
        let filled = self.project.filled(i).count();
        let row = self.project.filled(i).position(|x| x == usize::from(k)).unwrap_or(0);
        let free = filled < SLOTS;
        let all = [
            (if ins.off { "Switch on" } else { "Switch off" }, Act::On, true),
            ("Replace", Act::Replace, true),
            ("Take out", Act::Out, true),
            ("Copy", Act::Copy, true),
            ("Paste after", Act::Paste, free && self.desk.hand.copied.is_some()),
            ("Duplicate", Act::Double, free),
            ("Move up", Act::Up, row > 0),
            ("Move down", Act::Down, row + 1 < filled),
            ("To a strip", Act::Move, self.project.strips.len() > 1),
        ];
        // Only what can be done now is offered.
        let can = || all.iter().filter(|a| a.2);
        let rows = can().count().div_ceil(3) as f32;
        let (w, h) = (356.0f32.min(r.w - S4), 40.0 + rows * (TOUCH + S1) + S1);
        let x = (from.x + from.w * 0.5 - w * 0.5).clamp(r.x + S2, r.x + r.w - w - S2);
        let under = from.y + from.h + S1;
        let y = if under + h <= r.y + r.h { under } else { (from.y - h - S1).max(r.y + S1) };
        kit::sheet(p, Rect::new(x, y, w, h));
        hit(s, Rect::new(x, y, w, h), Target::Create(Cr::Shield));
        let place = format!("{} of {SLOTS} on {}", k + 1, self.project.strips[i].name);
        let pw = p.text_width(SMALL, &place).min(w * 0.5);
        p.text_in(x + S3, y + 26.0, w - pw - S3 * 3.0, kit::TITLE, &self.slot_name(&ins));
        p.text_in(x + w - S3 - pw, y + 26.0, pw + 1.0, SMALL, &place);
        let bw = (w - S2 * 2.0 - S1 * 2.0) / 3.0;
        for (n, &(label, a, _)) in can().enumerate() {
            let (c, row) = ((n % 3) as f32, (n / 3) as f32);
            let b = Rect::new(x + S2 + c * (bw + S1), y + 40.0 + row * (TOUCH + S1), bw, TOUCH);
            chip(p, s, b, label, false, Cr::Mix(Mx::Act(a)));
        }
    }

    /// The slot carried: a line where it would go, and its name up beside the finger that would hide it.
    fn slot_ghost(&self, p: &mut Painter, r: Rect, c: Carried) {
        let (i, k) = (c.from.0, usize::from(c.from.1));
        let Some(st) = self.project.strips.get(i) else { return };
        let copy = self.copying();
        p.layer();
        let text = match self.slot_land(c).filter(|_| c.moved) {
            None => "Carry it to a strip".to_owned(),
            Some((to, row)) => {
                let name = &self.project.strips[to].name;
                let full = (copy || to != i) && self.project.filled(to).count() >= SLOTS;
                let rows = self.desk.hand.rows.iter().rev().find(|r| r.strip == to && r.area.hit(c.at.0, c.at.1));
                match rows {
                    _ if full => {}
                    Some(l) if l.row > 0.0 => {
                        let y = l.top + row as f32 * l.row - if l.row > TOUCH { S1 * 0.5 } else { 0.0 };
                        let y = y.clamp(l.area.y, l.area.y + l.area.h);
                        p.rect(l.area.x + S1, y - 1.0, l.area.w - S2, 2.0, 1.0, SUGAR);
                    }
                    Some(l) => {
                        let a = l.area;
                        p.outlined(a.x, a.y, a.w, a.h, kit::R3, fade(SUGAR, 0x08), 1.5, SUGAR);
                    }
                    None => {}
                }
                match (full, copy) {
                    (true, _) => format!("{name} is full"),
                    (_, true) => format!("Copy to {name}"),
                    _ if to == i => format!("On {name}"),
                    _ => format!("Move to {name}"),
                }
            }
        };
        let name = self.slot_name(&st.inserts[k]);
        tag(p, r, c.at, &name, &text);
    }
}

/// What is carried, by name with what letting go does under it, up beside the finger and inside `room`.
pub(super) fn tag(p: &mut Painter, room: Rect, at: (f32, f32), name: &str, text: &str) {
    let w = p.text_width(BODY, name).max(p.text_width(SMALL, text)).min(220.0) + 2.0 * S3;
    let x = (at.0 + S3).min(room.x + room.w - w - S1).max(room.x + S1);
    let y = (at.1 - 52.0).max(room.y + S1);
    p.glow(x, y + 2.0, w, 40.0, kit::R2, 12.0, fade(kit::INK0, 0xc0));
    p.outlined(x, y, w, 40.0, kit::R2, kit::INK4, 1.0, SUGAR);
    p.text_in(x + S3, y + 17.0, w - 2.0 * S3, BODY, name);
    p.text_in(x + S3, y + 31.0, w - 2.0 * S3, SMALL, text);
}

/// The knob a slot's light is, for a line in the song or a control on the gear to switch.
pub(super) fn light_of(strip: usize, k: u8) -> ParamId {
    knob(strip, usize::from(k), INSERT_ON)
}

/// What the mixer's control `m` does, in a line, and its key.
pub(super) fn hint(m: Mx) -> (&'static str, &'static str) {
    match m {
        Mx::Pick(_) => ("Opens the strip; drag it to another place, or hold it and drag", "Alt Left, Right"),
        Mx::Slot(_) | Mx::Row(..) => {
            ("Opens the effect; drag it to any strip, with Ctrl a copy; right click for more", "")
        }
        Mx::SlotOn(_) | Mx::Lamp(..) => ("Switches the effect on or off; hold to have the song do it", ""),
        Mx::Fill | Mx::Plus(_) => ("Adds an effect after the last", "Enter"),
        Mx::Add => ("One more insert after the last", ""),
        Mx::All => ("Fills the mixer up to 125 inserts and the master", ""),
        Mx::Tidy => ("Takes away the inserts nothing uses", ""),
        Mx::Map => ("Every strip: drag along it to go there, tap to choose one", "Page Up, Down"),
        Mx::Routes => ("Every channel and strip against every strip", "R"),
        Mx::Link => ("Faders of the strips you tap move together", ""),
        Mx::Compare => ("Keeps this mix, then swaps it with the one you make", ""),
        _ => ("", ""),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;

    const PHONE: (f32, f32) = (890.0, 411.0);
    const DESK: (f32, f32) = (1920.0, 1080.0);
    const MOUSE: u64 = u64::MAX;

    /// The mixer with `n` effects on its first strip, which is chosen, each of a kind of its own.
    fn mixer(n: usize, (w, h): (f32, f32)) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        s.create.desk.strip = 1;
        for k in 0..n {
            s.create.project.strips[1].inserts[k] = Insert::new(k as u8 + 1);
        }
        paint_at(&mut s, w, h);
        s
    }

    fn kinds(s: &State, i: usize) -> Vec<u8> {
        s.create.project.filled(i).map(|k| s.create.project.strips[i].inserts[k].kind).collect()
    }

    fn mid(s: &State, m: Mx) -> (f32, f32) {
        let r = s.rect_of(Target::Create(Cr::Mix(m))).unwrap_or_else(|| panic!("{m:?} is on the screen"));
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    /// `id` down on `from`, held there first if asked, moved to `to` and lifted.
    fn carry(s: &mut State, id: u64, hold: bool, from: (f32, f32), to: (f32, f32), size: (f32, f32)) {
        s.pointer_down(id, from.0, from.1);
        if hold {
            crate::clock::pass(std::time::Duration::from_millis(crate::state::LONG_PRESS_MS as u64));
            s.tick();
            paint_at(s, size.0, size.1);
        }
        s.pointer_move(id, (from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5);
        paint_at(s, size.0, size.1);
        s.pointer_move(id, to.0, to.1);
        paint_at(s, size.0, size.1);
        s.pointer_up(id, to.1);
        paint_at(s, size.0, size.1);
    }

    fn tap(s: &mut State, m: Mx, size: (f32, f32)) {
        let at = mid(s, m);
        s.pointer_down(1, at.0, at.1);
        s.pointer_up(1, at.1);
        paint_at(s, size.0, size.1);
    }

    #[test]
    fn a_pointer_carries_an_effect_between_strips_and_copies_it_with_ctrl() {
        let mut s = mixer(3, DESK);
        s.create.project.strips[2].inserts[0] = Insert::new(9);
        paint_at(&mut s, DESK.0, DESK.1);
        // Over the first half of the other strip's one row: before it.
        let to = mid(&s, Mx::Row(2, 0));
        let from = mid(&s, Mx::Row(1, 1));
        carry(&mut s, MOUSE, false, from, (to.0, to.1 - 6.0), DESK);
        assert_eq!((kinds(&s, 1), kinds(&s, 2)), (vec![1, 3], vec![2, 9]));
        assert_eq!((s.create.desk.strip, s.create.insert), (2, None), "it is where it was put, and shut");
        s.wheel_mods.ctrl = true;
        let (from, to) = (mid(&s, Mx::Row(1, 0)), mid(&s, Mx::Pick(3)));
        carry(&mut s, MOUSE, false, from, (to.0, to.1 + 200.0), DESK);
        assert_eq!((kinds(&s, 1), kinds(&s, 3)), (vec![1, 3], vec![1]), "a copy");
        s.wheel_mods.ctrl = false;
        // Let go over nothing, or where it was, it goes nowhere.
        let was = s.create.project.clone();
        let from = mid(&s, Mx::Row(1, 0));
        carry(&mut s, MOUSE, false, from, (from.0, from.1 + 9.0), DESK);
        carry(&mut s, MOUSE, false, from, (from.0, 2.0), DESK);
        assert_eq!(s.create.project, was);
        s.create_key(crate::state::Key::Char('z'), crate::state::Mods { ctrl: true, ..Default::default() });
        assert!(kinds(&s, 3).is_empty(), "undone in one step");
    }

    #[test]
    fn a_slot_is_switched_mixed_and_opened_on_its_strip() {
        let mut s = mixer(2, DESK);
        let at = mid(&s, Mx::Lamp(1, 1));
        s.pointer_down(MOUSE, at.0, at.1);
        s.pointer_up(MOUSE, at.1);
        assert!(s.create.project.strips[1].inserts[1].off && !s.create.project.strips[1].inserts[0].off);
        paint_at(&mut s, DESK.0, DESK.1);
        let mix = Cr::Turn(knob(1, 0, INSERT_MIX));
        let r = s.rect_of(Target::Create(mix)).expect("its mix");
        s.create_press(mix, (r.x + 5.0, r.y + 5.0));
        s.create_drag(mix, r.x + 5.0, r.y + 5.0 + 110.0);
        s.create_release(mix, (r.x + 5.0, r.y + 115.0));
        assert!((s.create.project.strips[1].inserts[0].mix - 0.5).abs() < 0.01);
        let at = mid(&s, Mx::Row(1, 1));
        s.pointer_down(MOUSE, at.0, at.1);
        s.pointer_up(MOUSE, at.1);
        assert_eq!(s.create.insert, Some((1, 1)));
        s.create.insert = None;
        // The place after the last one asks for another.
        paint_at(&mut s, DESK.0, DESK.1);
        let at = mid(&s, Mx::Plus(2));
        s.pointer_down(MOUSE, at.0, at.1);
        assert_eq!((s.create.insert, s.create.desk.strip), (Some((2, 0)), 2));
    }

    #[test]
    fn on_a_phone_ten_slots_scroll_under_a_finger_and_a_held_one_is_carried() {
        let mut s = mixer(SLOTS, PHONE);
        let all: Vec<u8> = (1..=SLOTS as u8).collect();
        let from = mid(&s, Mx::Slot(2));
        carry(&mut s, 1, false, from, (from.0, from.1 - 90.0), PHONE);
        assert_eq!(kinds(&s, 1), all, "a drag scrolls");
        assert!(s.create.desk.at[2].1 > 60.0, "by as much: {}", s.create.desk.at[2].1);
        carry(&mut s, 1, false, from, (from.0, from.1 - 400.0), PHONE);
        let last = mid(&s, Mx::Slot(9));
        assert!(last.1 < PHONE.1, "down to the tenth");
        let to = mid(&s, Mx::Slot(7));
        carry(&mut s, 1, true, last, (to.0, to.1 - 10.0), PHONE);
        assert_eq!(kinds(&s, 1), [1, 2, 3, 4, 5, 6, 7, 10, 8, 9]);
        // Out over another strip, it goes there.
        let (from, to) = (mid(&s, Mx::Slot(9)), mid(&s, Mx::Pick(3)));
        carry(&mut s, 1, true, from, to, PHONE);
        assert_eq!((kinds(&s, 1).len(), kinds(&s, 3)), (9, vec![9]));
    }

    #[test]
    fn a_slot_held_offers_what_can_be_done_with_it() {
        let mut s = mixer(3, PHONE);
        let hold = |s: &mut State, k: u8| {
            let at = mid(s, Mx::Slot(k));
            carry(s, 1, true, at, at, PHONE);
        };
        let on = |s: &State, a: Act| s.rect_of(Target::Create(Cr::Mix(Mx::Act(a)))).is_some();
        hold(&mut s, 0);
        assert!(!on(&s, Act::Up) && !on(&s, Act::Paste) && on(&s, Act::Down) && on(&s, Act::Move));
        for h in s.hits.iter().filter(|h| matches!(h.target, Target::Create(Cr::Mix(Mx::Act(_))))) {
            assert!(h.rect.w >= TOUCH && h.rect.h >= TOUCH && h.rect.y + h.rect.h <= PHONE.1, "{h:?}");
        }
        tap(&mut s, Mx::Act(Act::Copy), PHONE);
        hold(&mut s, 2);
        tap(&mut s, Mx::Act(Act::Paste), PHONE);
        assert_eq!(kinds(&s, 1), [1, 2, 3, 1]);
        hold(&mut s, 1);
        tap(&mut s, Mx::Act(Act::Down), PHONE);
        assert_eq!(kinds(&s, 1), [1, 3, 2, 1]);
        hold(&mut s, 1);
        tap(&mut s, Mx::Act(Act::Up), PHONE);
        assert_eq!(kinds(&s, 1), [3, 1, 2, 1]);
        hold(&mut s, 0);
        tap(&mut s, Mx::Act(Act::Double), PHONE);
        hold(&mut s, 0);
        tap(&mut s, Mx::Act(Act::On), PHONE);
        assert!(s.create.project.strips[1].inserts[0].off);
        hold(&mut s, 0);
        tap(&mut s, Mx::Act(Act::Out), PHONE);
        assert_eq!(kinds(&s, 1), [3, 1, 2, 1]);
        // To a strip picked from the list, which leaves out the full one.
        for k in 0..SLOTS {
            s.create.project.strips[2].inserts[k] = Insert::new(4);
        }
        let k = s.create.project.filled(1).next().unwrap() as u8;
        paint_at(&mut s, PHONE.0, PHONE.1);
        hold(&mut s, k);
        tap(&mut s, Mx::Act(Act::Move), PHONE);
        assert!(s.rect_of(Target::Create(Cr::Mix(Mx::To(2)))).is_none(), "it has no room");
        tap(&mut s, Mx::To(0), PHONE);
        assert_eq!((kinds(&s, 1), kinds(&s, 0)), (vec![1, 2, 1], vec![3]));
        // Shut by a tap beside it.
        let k = s.create.project.filled(1).next().unwrap() as u8;
        hold(&mut s, k);
        tap(&mut s, Mx::ActShut, PHONE);
        assert!(!on(&s, Act::Copy));
    }

    #[test]
    fn a_held_light_is_a_knob_the_song_or_the_gear_can_turn() {
        let mut s = mixer(1, PHONE);
        let at = mid(&s, Mx::SlotOn(0));
        carry(&mut s, 1, true, at, at, PHONE);
        assert!(!s.create.project.strips[1].inserts[0].off, "held, it stays as it was");
        let t = Target::Create(Cr::Fx(Fx::Menu(super::super::fxui::Dm::Automate)));
        assert!(s.rect_of(t).is_some(), "its menu is open");
        assert_eq!(s.create.learnable(Cr::Mix(Mx::SlotOn(0))), Some(ParamId::new(1, Slot::Insert(0), INSERT_ON)));
    }
}
