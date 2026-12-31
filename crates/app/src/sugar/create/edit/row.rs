//! Rows of buttons and steppers that wrap onto as many rows as they need, for the editor and the recorder.

use std::borrow::Cow;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::{Cr, kit, mark_of};
use super::Ed;
use crate::state::{State, Target};
use crate::sugar::hit;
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

impl Item<'_> {
    /// The mark it is known by and the group it stands with; a value has neither.
    fn mark(&self) -> Option<(kit::Icon, u8)> {
        mark_of(self.t).filter(|_| self.up.is_none())
    }
}

/// The room between two groups, over the gap between two buttons.
const APART: f32 = kit::S2;
/// A row and the gap under it.
pub const HIGH: f32 = TOUCH + kit::S1;

/// Where each item stands in a row `w` wide from (0, 0), and the height of them all.
pub fn places(p: &Painter, w: f32, items: &[Item<'_>]) -> (Vec<Rect>, f32) {
    let (mut x, mut y) = (kit::S2, 0.0);
    let mut group = None;
    let wide = |i: &Item<'_>| match i.up {
        Some(_) => (p.text_width(kit::LABEL, &i.label) + 20.0).max(TOUCH) + 2.0 * TOUCH,
        None => kit::tool_width(p, i.mark().map(|m| m.0), &i.label, true),
    };
    let all = items.iter().enumerate().map(|(n, i)| {
        let own = wide(i);
        // A value stands with the button before it, on its row too; between groups there is room for a line.
        let of = i.mark().map_or(group, |m| Some(m.1));
        if group.is_some() && of != group && x > kit::S2 {
            x += APART;
        }
        group = of;
        let value = items.get(n + 1).filter(|v| v.up.is_some() && i.up.is_none()).map_or(0.0, |v| kit::S1 + wide(v));
        let both = if own + value <= w - 2.0 * kit::S2 { own + value } else { own };
        if x + both > w - kit::S2 && x > kit::S2 {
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
    let mut last: Option<Rect> = None;
    for (b, i) in places.iter().zip(items) {
        let b = Rect::new(x + b.x, y + b.y, b.w, b.h);
        if let Some(l) = last.replace(b).filter(|l| l.y == b.y && b.x - l.x - l.w > kit::S1 + 1.0) {
            let mid = (l.x + l.w + b.x) * 0.5;
            p.rect(mid - 0.5, b.y + kit::S3, 1.0, b.h - 2.0 * kit::S3, 0.0, kit::LINE);
        }
        let Some(up) = i.up else {
            // In a row of tools the ones at rest have no box.
            let look = if i.look == Look::Plain { Look::Quiet } else { i.look };
            kit::tool(p, s, b, (i.mark().map(|m| m.0), &i.label), look, Target::Create(i.t));
            continue;
        };
        p.rect(b.x, b.y, b.w, b.h, kit::R2, kit::INK0);
        let side = |x: f32| Rect::new(x, b.y, TOUCH, b.h);
        kit::icon_button(p, s, side(b.x), kit::Icon::Minus, Look::Plain, Target::Create(i.t));
        kit::icon_button(p, s, side(b.x + b.w - TOUCH), kit::Icon::Plus, Look::Plain, Target::Create(up));
        let mid = Rect::new(b.x + TOUCH, b.y, b.w - 2.0 * TOUCH, b.h);
        kit::centred(p, mid, Style { colour: kit::TEXT, ..kit::LABEL }, &i.label);
        // The editor's values are pulled by their middle too.
        if let Cr::Edit(Ed::Step(par, _)) = i.t {
            hit(s, mid, Target::Create(Cr::Edit(Ed::Turn(par))));
        }
    }
}
