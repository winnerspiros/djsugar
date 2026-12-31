//! Rows of buttons and steppers that wrap onto as many rows as they need, for the editor and the recorder.

use std::borrow::Cow;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::style_marks::mark_of;
use super::super::{Cr, kit};
use crate::state::{State, Target};
use kit::{Look, TOUCH};

/// A button, or with `up` a value between a minus and a plus.
pub struct Item<'a> {
    label: Cow<'a, str>,
    look: Look,
    t: Cr,
    up: Option<Cr>,
}

pub fn button<'a>(label: impl Into<Cow<'a, str>>, look: Look, t: Cr) -> Item<'a> {
    Item { label: label.into(), look, t, up: None }
}

pub fn plain<'a>(label: impl Into<Cow<'a, str>>, t: Cr) -> Item<'a> {
    button(label, Look::Quiet, t)
}

pub fn stepper<'a>(label: impl Into<Cow<'a, str>>, down: Cr, up: Cr) -> Item<'a> {
    Item { label: label.into(), look: Look::Plain, t: down, up: Some(up) }
}

/// A row and the gap under it.
pub const HIGH: f32 = TOUCH + kit::S1;

/// Where each item stands in a row `w` wide from (0, 0), and the height of them all.
pub fn places(p: &Painter, w: f32, items: &[Item<'_>]) -> (Vec<Rect>, f32) {
    let (mut x, mut y) = (kit::S2, 0.0);
    let all = items.iter().map(|i| {
        // A tool has its mark over its word; a value between its steps, and a word with no mark, stand alone.
        let mark = mark_of(i.t).filter(|_| i.up.is_none()).map(|m| m.0);
        let own = match i.up {
            Some(_) => p.text_width(kit::LABEL, &i.label) + 20.0,
            None => kit::tool_width(p, mark, &i.label, true),
        };
        let own = own.max(TOUCH);
        let own = if i.up.is_some() { own + 2.0 * TOUCH } else { own };
        if x + own > w - kit::S2 && x > kit::S2 {
            (x, y) = (kit::S2, y + TOUCH + kit::S1);
        }
        let b = Rect::new(x, y, own, TOUCH);
        x += own + kit::S1;
        b
    });
    let all = all.collect();
    (all, y + TOUCH)
}

/// What [`paged`] shows: which items, where they stand and how high, and the page of how many when not all fit.
pub type Paged = (std::ops::Range<usize>, Vec<Rect>, f32, Option<(usize, usize)>);

/// The items that go on `rows` rows at page `page` (counted round), where they stand and how high; when they do
/// not all fit, the page and how many there are, with room left at the end of the last row to turn it.
pub fn paged(p: &Painter, w: f32, rows: usize, page: usize, items: &[Item<'_>]) -> Paged {
    let (all, high) = places(p, w, items);
    if high <= rows as f32 * HIGH {
        return (0..items.len(), all, high, None);
    }
    let (mut all, high) = places(p, w - TOUCH - kit::S1, items);
    let pages = ((high / HIGH).ceil() as usize).div_ceil(rows);
    let page = page % pages;
    let top = (page * rows) as f32 * HIGH;
    let on = |b: &Rect| b.y >= top - 0.5 && b.y < top + rows as f32 * HIGH - 0.5;
    let first = all.iter().position(on).unwrap_or(0);
    all.retain(on);
    all.iter_mut().for_each(|b| b.y -= top);
    (first..first + all.len(), all, rows as f32 * HIGH - kit::S1, Some((page, pages)))
}

pub fn draw(p: &mut Painter, s: &mut State, (x, y): (f32, f32), places: &[Rect], items: &[Item<'_>]) {
    for (b, i) in places.iter().zip(items) {
        let b = Rect::new(x + b.x, y + b.y, b.w, b.h);
        let Some(up) = i.up else {
            let mark = mark_of(i.t).map(|m| m.0);
            kit::tool(p, s, b, (mark, &i.label), i.look, Target::Create(i.t));
            continue;
        };
        p.rect(b.x, b.y, b.w, b.h, kit::R2, kit::INK0);
        let side = |x: f32| Rect::new(x, b.y, TOUCH, b.h);
        kit::icon_button(p, s, side(b.x), kit::Icon::Minus, Look::Plain, Target::Create(i.t));
        kit::icon_button(p, s, side(b.x + b.w - TOUCH), kit::Icon::Plus, Look::Plain, Target::Create(up));
        let mid = Rect::new(b.x + TOUCH, b.y, b.w - 2.0 * TOUCH, b.h);
        kit::centred(p, mid, Style { colour: kit::TEXT, ..kit::LABEL }, &i.label);
    }
}
