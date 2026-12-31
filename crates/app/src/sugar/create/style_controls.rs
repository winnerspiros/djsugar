//! Create's controls: buttons, tools with a mark over their word, view tabs, knobs, faders, meters, fields, rows,
//! sheets and what an empty place says. Each is touched in at least [`TOUCH`] square, whatever it is drawn as.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::style::{
    BODY, CAPTION, INK0, INK2, INK3, INK4, LABEL, LEVELS, LINE, LINE_SOFT, ON_ACCENT, R1, R2, R3, REC, S1, S2, S3,
    SMALL, SUGAR, TEXT, TEXT2, TEXT3, TITLE, TOUCH, lift, pushed, touch,
};
use super::style_canvas::{HEAD, dial, mix};
use super::style_icons::{Icon, icon};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

const BLACK: u32 = rgb(0x000000);

/// Text in the middle of `r`.
pub fn centred(p: &mut Painter, r: Rect, st: Style, text: &str) {
    let w = p.text_width(st, text).min(r.w - S1);
    p.text_in(r.x + (r.w - w) * 0.5, r.y + r.h * 0.5 + st.px * 0.36, r.w - S1, st, text);
}

/// Numbers that change while watched, from `x`: every digit as wide as a nought, so none moves the rest. Returns
/// where it ends.
pub fn digits(p: &mut Painter, mut x: f32, baseline: f32, st: Style, text: &str) -> f32 {
    let cell = p.text_width(st, "0");
    for (i, c) in text.char_indices() {
        let c = &text[i..i + c.len_utf8()];
        let w = p.text_width(st, c);
        let room = if c.as_bytes()[0].is_ascii_digit() { cell } else { w };
        p.text(x + (room - w) * 0.5, baseline, st, c);
        x += room;
    }
    x
}

/// The ways a control is drawn.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// A raised control.
    Plain,
    /// Switched on, or the one chosen: washed and edged in `tint`.
    On(u32),
    /// Solid in `tint`: the one thing to press on a screen, and what is running now.
    Main(u32),
    /// Only its mark or word until pressed: for the less used actions in a row.
    Quiet,
}

/// A control's face, in one shape: a ground a touch lighter at its top, a hairline edge. Pressed, it brightens and
/// draws in by a point. Returns where it is drawn and its label's colour.
pub fn face(p: &mut Painter, s: &State, r: Rect, look: Look, t: Target) -> (Rect, u32) {
    let (lit, k) = (lift(s, t), pushed(s, t));
    let r = Rect::new(r.x + k, r.y + k, r.w - 2.0 * k, r.h - 2.0 * k);
    let mut ground = |top: u32, foot: u32, edge: u32| p.gradient(r.x, r.y, r.w, r.h, R2, top, foot, 1.0, edge);
    let ink = match look {
        Look::Plain => {
            let fill = mix(INK3, INK4, lit);
            ground(mix(fill, HEAD, 0.04), fill, fade(HEAD, 0x08 + (lit * 16.0) as u32));
            mix(TEXT2, TEXT, 0.5 + 0.5 * lit)
        }
        Look::On(tint) => {
            let fill = mix(INK2, tint, 0.2 + 0.12 * lit);
            ground(fill, fill, fade(tint, 0xa0));
            mix(tint, HEAD, 0.45)
        }
        Look::Main(tint) => {
            let fill = mix(tint, HEAD, 0.2 * lit);
            p.glow(r.x, r.y + 3.0, r.w, r.h, R2, 9.0, fade(tint, 0x30));
            p.gradient(r.x, r.y, r.w, r.h, R2, mix(fill, HEAD, 0.14), fill, 0.0, 0);
            ON_ACCENT
        }
        Look::Quiet => {
            if lit > 0.0 {
                p.rect(r.x, r.y, r.w, r.h, R2, fade(INK4, (lit * 255.0) as u32));
            }
            mix(TEXT2, TEXT, lit)
        }
    };
    (r, ink)
}

/// A button drawn in `r` with `label` in the middle; touched in at least [`TOUCH`] about it.
pub fn button(p: &mut Painter, s: &mut State, r: Rect, label: &str, look: Look, t: Target) {
    let (d, ink) = face(p, s, r, look, t);
    centred(p, d, Style { colour: ink, ..LABEL }, label);
    hit(s, touch(r), t);
}

/// A button with a mark in place of a word: for the few marks everyone knows.
pub fn icon_button(p: &mut Painter, s: &mut State, r: Rect, mark: Icon, look: Look, t: Target) {
    let (d, ink) = face(p, s, r, look, t);
    // Off, a record button keeps its red mark.
    let ink = if mark == Icon::Rec && !matches!(look, Look::Main(_)) { REC } else { ink };
    icon(p, (d.x + d.w * 0.5, d.y + d.h * 0.5), d.h.min(d.w) * 0.2, mark, ink);
    hit(s, touch(r), t);
}

/// How wide a [`tool`] wants to be: its mark over its word when `tall`, before it when not.
pub fn tool_width(p: &Painter, mark: Option<Icon>, label: &str, tall: bool) -> f32 {
    match (mark, tall) {
        (Some(_), true) => (p.text_width(CAPTION, label) + S2).max(TOUCH),
        (Some(_), false) => 16.0 + 6.0 + p.text_width(LABEL, label) + 2.0 * 10.0,
        (None, _) => (p.text_width(LABEL, label) + 2.0 * S3).max(TOUCH),
    }
}

/// A tool: its mark over its word when the room is tall and narrow, before it otherwise; only its word without one.
pub fn tool(p: &mut Painter, s: &mut State, r: Rect, (mark, label): (Option<Icon>, &str), look: Look, t: Target) {
    let Some(mark) = mark else { return button(p, s, r, label, look, t) };
    let (d, ink) = face(p, s, r, look, t);
    let tall = r.h >= 44.0 && r.w < tool_width(p, Some(mark), label, false);
    if tall {
        icon(p, (d.x + d.w * 0.5, d.y + d.h * 0.5 - 7.0), 8.5, mark, ink);
        let word = if matches!(look, Look::Main(_)) { ink } else { mix(ink, TEXT2, 0.35) };
        centred(p, Rect::new(d.x, d.y + d.h * 0.5 + 5.0, d.w, 14.0), Style { colour: word, ..CAPTION }, label);
    } else {
        let w = 16.0 + 6.0 + p.text_width(LABEL, label);
        let x = d.x + (d.w - w) * 0.5;
        icon(p, (x + 8.0, d.y + d.h * 0.5), 8.0, mark, ink);
        p.text_in(x + 22.0, d.y + d.h * 0.5 + 4.0, d.w - 22.0, Style { colour: ink, ..LABEL }, label);
    }
    hit(s, touch(r), t);
}

/// A segmented switch over `labels` in a well, the chosen one raised; `t(i)` is what a press on each is. The
/// raised face is drawn at `at`, between two segments while it glides from one to the next.
pub fn tabs(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    labels: &[&str],
    chosen: (usize, f32),
    t: impl Fn(usize) -> Target,
) {
    marked_tabs(p, s, r, labels.iter().map(|&l| (None, l)), chosen, t);
}

/// [`tabs`] with a mark for each: over its word in a tall switch, before it in a low one.
pub fn marked_tabs<'a>(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    items: impl ExactSizeIterator<Item = (Option<Icon>, &'a str)>,
    (on, at): (usize, f32),
    t: impl Fn(usize) -> Target,
) {
    p.outlined(r.x, r.y, r.w, r.h, R2 + 2.0, INK0, 1.0, LINE_SOFT);
    let w = (r.w - S1) / items.len().max(1) as f32;
    let lid = Rect::new(r.x + S1 * 0.5 + at * w, r.y + 2.0, w, r.h - 4.0);
    p.gradient(lid.x, lid.y, lid.w, lid.h, R2, mix(INK4, HEAD, 0.05), INK3, 1.0, fade(HEAD, 0x0a));
    for (i, (mark, label)) in items.enumerate() {
        let b = Rect::new(r.x + S1 * 0.5 + i as f32 * w, r.y, w, r.h);
        let target = t(i);
        let ink = if i == on { TEXT } else { mix(TEXT2, TEXT, lift(s, target)) };
        let tint = if i == on { SUGAR } else { ink };
        match mark {
            Some(mark) if r.h >= 44.0 => {
                icon(p, (b.x + w * 0.5, b.y + b.h * 0.5 - 7.0), 8.5, mark, tint);
                centred(p, Rect::new(b.x, b.y + b.h * 0.5 + 5.0, w, 14.0), Style { colour: ink, ..CAPTION }, label);
            }
            Some(mark) => {
                let x = b.x + (w - 21.0 - p.text_width(LABEL, label)) * 0.5;
                icon(p, (x + 7.0, b.y + b.h * 0.5), 7.5, mark, tint);
                p.text_in(x + 21.0, b.y + b.h * 0.5 + 4.0, w - 21.0, Style { colour: ink, ..LABEL }, label);
            }
            None => centred(p, b, Style { colour: ink, ..LABEL }, label),
        }
        hit(s, touch(b), target);
    }
}

/// A panel's ground.
pub fn panel(p: &mut Painter, r: Rect) {
    p.outlined(r.x, r.y, r.w, r.h, R3, INK2, 1.0, LINE_SOFT);
}

/// A sheet over the view: a panel lifted off it by its shadow.
pub fn sheet(p: &mut Painter, r: Rect) {
    p.glow(r.x, r.y + S2, r.w, r.h, R3, 24.0, fade(BLACK, 0xb0));
    p.outlined(r.x, r.y, r.w, r.h, R3, INK2, 1.0, LINE);
}

/// A dark well something is shown in: a display, a list's field, a picture.
pub fn well(p: &mut Painter, r: Rect) {
    p.outlined(r.x, r.y, r.w, r.h, R2, INK0, 1.0, LINE_SOFT);
}

/// A field typed into, its mark before its words; `hint` stands in it while it is empty, and its edge takes the
/// accent while keys go to it.
pub fn field(p: &mut Painter, s: &mut State, r: Rect, mark: Icon, (text, hint): (&str, &str), typing: bool, t: Target) {
    let edge = if typing { SUGAR } else { mix(LINE_SOFT, TEXT3, lift(s, t)) };
    p.outlined(r.x, r.y, r.w, r.h, R2, INK0, if typing { 1.5 } else { 1.0 }, edge);
    icon(p, (r.x + 18.0, r.y + r.h * 0.5), 7.0, mark, if typing { SUGAR } else { TEXT3 });
    let (x, y, room) = (r.x + 34.0, r.y + r.h * 0.5 + 4.5, r.w - 42.0);
    let mut end = x;
    if text.is_empty() {
        p.text_in(x, y, room, Style { colour: TEXT3, ..BODY }, hint);
    } else {
        end = x + p.text_in(x, y, room, BODY, text) + 1.0;
    }
    if typing {
        p.rect(end, r.y + r.h * 0.5 - 8.0, 1.5, 16.0, 0.0, SUGAR);
    }
    hit(s, touch(r), t);
}

/// A list row's ground: washed in the accent with a mark at its start when chosen, lifted under a pointer.
pub fn row(p: &mut Painter, s: &State, r: Rect, chosen: bool, t: Target) {
    let lit = lift(s, t);
    if chosen {
        p.rect(r.x, r.y, r.w, r.h, R2, mix(INK2, SUGAR, 0.2));
        p.rect(r.x, r.y + r.h * 0.25, 2.5, r.h * 0.5, 1.25, SUGAR);
    } else if lit > 0.0 {
        p.rect(r.x, r.y, r.w, r.h, R2, fade(INK3, (lit * 255.0) as u32));
    }
}

/// A square badge with a mark, in the colour of what a row or tile holds.
pub fn badge(p: &mut Painter, r: Rect, mark: Icon, hue: u32) {
    p.rect(r.x, r.y, r.w, r.h, R1 + 2.0, mix(INK2, hue, 0.2));
    icon(p, (r.x + r.w * 0.5, r.y + r.h * 0.5), r.h * 0.27, mark, hue);
}

/// What stands in an empty place: a mark, what is missing and what to do about it.
pub fn empty(p: &mut Painter, r: Rect, mark: Icon, title: &str, hint: &str) {
    let y = r.y + r.h * 0.5;
    icon(p, (r.x + r.w * 0.5, y - 26.0), 13.0, mark, TEXT3);
    centred(p, Rect::new(r.x, y - 6.0, r.w, 20.0), Style { colour: TEXT2, ..TITLE }, title);
    centred(p, Rect::new(r.x, y + 14.0, r.w, 16.0), SMALL, hint);
}

/// A knob in `r`: its name over it and its value under it, lit from `from` (its middle, for one that turns both
/// ways). `u` and `from` are 0 to 1.
pub struct Knob<'a> {
    pub name: &'a str,
    pub value: &'a str,
    pub u: f32,
    pub from: f32,
    pub hue: u32,
}

pub fn turner(p: &mut Painter, s: &mut State, r: Rect, k: &Knob<'_>, t: Target) {
    let size = (r.w - S2).min(r.h - 32.0).clamp(28.0, 60.0);
    let c = (r.x + r.w * 0.5, r.y + 15.0 + size * 0.5);
    let push = lift(s, t);
    centred(p, Rect::new(r.x, r.y, r.w, 12.0), Style { colour: TEXT2, ..CAPTION }, k.name);
    dial(p, c, size * 0.5, (k.from, k.u), k.hue, push);
    let ink = mix(TEXT, k.hue, push);
    centred(p, Rect::new(r.x, c.1 + size * 0.5 + 2.0, r.w, 14.0), Style { colour: ink, ..CAPTION }, k.value);
    hit(s, r, t);
}

/// A fader's groove along `r`, filled in `hue` from its foot to `u`, and its cap: a sugar cube, the brightest thing
/// on the strip, a line in `hue` across it where the level is read.
pub fn fader(p: &mut Painter, r: Rect, u: f32, hue: u32, push: f32) {
    let (cx, y) = (r.x + r.w * 0.5, r.y + r.h * (1.0 - u.clamp(0.0, 1.0)));
    p.rect(cx - 2.0, r.y, 4.0, r.h, 2.0, INK0);
    p.rect(cx - 2.0, y, 4.0, r.y + r.h - y, 2.0, mix(INK2, hue, 0.6 + 0.4 * push));
    let (w, h) = (r.w.clamp(22.0, 32.0), 20.0);
    p.glow(cx - w * 0.5, y - h * 0.5 + 3.0, w, h, R1, 7.0, fade(BLACK, 0xa0));
    let cube = mix(rgb(0xd9d3de), HEAD, push);
    p.gradient(cx - w * 0.5, y - h * 0.5, w, h, R1, mix(cube, HEAD, 0.6), mix(cube, BLACK, 0.18), 0.0, 0);
    p.rect(cx - w * 0.5 + 3.0, y - 1.25, w - 6.0, 2.5, 1.25, mix(hue, BLACK, 0.25));
}

/// Where a level sits on a meter, 0 to 1, with -60 dB at the foot and +6 at the top.
pub fn meter_at(gain: f32) -> f32 {
    if gain <= 1e-5 { 0.0 } else { ((20.0 * gain.log10() + 60.0) / 66.0).clamp(0.0, 1.0) }
}

/// A meter: a dark well, the level safe, hot over -12 dB and over at -3, and the peak held as a line.
pub fn meter(p: &mut Painter, r: Rect, (level, held): (f32, f32)) {
    p.rect(r.x, r.y, r.w, r.h, 1.5, INK0);
    let top = meter_at(level);
    let (hot, over) = (48.0 / 66.0, 57.0 / 66.0);
    for ((lo, hi), ink) in [(0.0, hot), (hot, over), (over, 1.0)].into_iter().zip(LEVELS) {
        let h = (top.min(hi) - lo).max(0.0) * r.h;
        if h > 0.0 {
            p.rect(r.x, r.y + r.h * (1.0 - lo) - h, r.w, h, 0.0, ink);
        }
    }
    if held > 1e-4 {
        let y = r.y + r.h * (1.0 - meter_at(held));
        p.rect(r.x, y - 1.0, r.w, 2.0, 0.0, if held >= 1.0 { REC } else { TEXT });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_numbers_hold_their_places() {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
        p.begin(1.0);
        let st = super::super::style::NUMBER;
        let end = digits(&mut p, 10.0, 30.0, st, "111.1.1");
        assert_eq!(end, digits(&mut p, 10.0, 30.0, st, "888.4.4"));
    }

    #[test]
    fn a_meter_reads_decibels() {
        assert_eq!(meter_at(0.0), 0.0);
        assert!((meter_at(1.0) - 60.0 / 66.0).abs() < 1e-4);
        assert_eq!(meter_at(10.0), 1.0);
    }
}
