//! The design system by the name Create's parts know it: see [`super::style`].

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

pub use super::style::*;
use crate::state::{State, Target};
use crate::sugar::hit;

/// A button touched just where it is drawn: one of a row set close, or for a pointer alone.
pub fn small(p: &mut Painter, s: &mut State, r: Rect, label: &str, look: Look, t: Target) {
    let (d, ink) = face(p, s, r, look, t);
    // A step up or down has its sign drawn.
    let sign = match label {
        "-" => Some(Icon::Minus),
        "+" => Some(Icon::Plus),
        _ => None,
    };
    match sign {
        Some(mark) => icon(p, (d.x + d.w * 0.5, d.y + d.h * 0.5), 7.0, mark, ink),
        None => centred(p, d, Style { colour: ink, ..LABEL }, label),
    }
    hit(s, r, t);
}

/// A mark alone, touched just where it is drawn.
pub fn small_mark(p: &mut Painter, s: &mut State, r: Rect, mark: Icon, look: Look, t: Target) {
    let (d, ink) = face(p, s, r, look, t);
    icon(p, (d.x + d.w * 0.5, d.y + d.h * 0.5), (d.h.min(d.w) * 0.22).clamp(6.0, 9.0), mark, ink);
    hit(s, r, t);
}

/// A [`tool`] touched just where it is drawn.
pub fn small_tool(p: &mut Painter, s: &mut State, r: Rect, of: (Option<Icon>, &str), look: Look, t: Target) {
    tool_face(p, s, r, of, look, t);
    hit(s, r, t);
}

/// Whether `r` is whole between the top and bottom of `view`.
pub fn within(view: Rect, r: Rect) -> bool {
    r.y >= view.y - 0.5 && r.y + r.h <= view.y + view.h + 0.5
}

/// Cuts what was made to touch since `from` off at `foot`, under which something is drawn over it. What little is
/// left of a control is not touched.
pub fn cut_hits(s: &mut State, from: usize, foot: f32) {
    let mut n = 0;
    s.hits.retain_mut(|x| {
        n += 1;
        if n <= from || x.rect.y + x.rect.h <= foot {
            return true;
        }
        x.rect.h = foot - x.rect.y;
        x.rect.h >= TOUCH / 2.0
    });
}

/// A caption over a row of choices, the picked one lit, set along `r` and onto more rows as they wrap; where they
/// end. `h` is a button's height; what is not whole in `view`, scrolled out of it, is left out.
pub fn choices<'a>(
    p: &mut Painter,
    s: &mut State,
    (r, view): (Rect, Rect),
    caption: &str,
    h: f32,
    items: impl IntoIterator<Item = (&'a str, bool, Target)>,
) -> f32 {
    // With its first row or not at all: alone it would stand over a hole.
    if within(view, Rect::new(r.x, r.y, 1.0, S4 + h)) {
        p.text(r.x, r.y + 11.0, CAPTION, caption);
    }
    let (mut x, mut y) = (r.x, r.y + S4);
    for (label, on, t) in items {
        let w = (p.text_width(LABEL, label) + S5).max(TOUCH);
        if x + w > r.x + r.w && x > r.x {
            (x, y) = (r.x, y + h + S1);
        }
        let look = if on { Look::On(SUGAR) } else { Look::Plain };
        let b = Rect::new(x, y, w.min(r.w), h);
        if within(view, b) {
            small(p, s, b, label, look, t);
        }
        x += w + S1;
    }
    y + h + S3
}
