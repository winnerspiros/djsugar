//! Create's design system: one set of spacing, sizes, radii, type, colours and states, and the controls drawn
//! from them (buttons, tabs, knobs, faders, pads, switches, meters, panels). Every lane of Create draws with these
//! so the whole view reads as one instrument. Every control's touch area is at least [`TOUCH`] square.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

pub use crate::create::look::mix;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

/// The spacing scale: every gap and inset is one of these.
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S5: f32 = 24.0;

/// A touch target's least side.
pub const TOUCH: f32 = 48.0;
/// The transport bar, the view switcher and a panel's header.
pub const BAR: f32 = 60.0;
pub const SWITCHER: f32 = 48.0;
pub const HEADER: f32 = 32.0;

/// Corner radii: small parts (steps, notes, slots), controls, panels and pills.
pub const R1: f32 = 3.0;
pub const R2: f32 = 6.0;
pub const R3: f32 = 10.0;

/// The grounds from deepest to highest: wells, the view, panels, controls, a pressed control.
pub const INK0: u32 = rgb(0x0a0b0e);
pub const INK1: u32 = rgb(0x101216);
pub const INK2: u32 = rgb(0x16191e);
pub const INK3: u32 = rgb(0x1f232a);
pub const INK4: u32 = rgb(0x2a2f38);
/// Lines: a panel's edge, and a soft divider inside one.
pub const LINE: u32 = rgb(0x2c313b);
pub const LINE_SOFT: u32 = rgb(0x1d2027);
/// Text: main, secondary, faint.
pub const TEXT: u32 = rgb(0xeceef3);
pub const TEXT2: u32 = rgb(0xa1a7b4);
pub const TEXT3: u32 = rgb(0x646b78);

/// One accent per role. SUGAR is Create's own: the selection, steps and the main action.
pub const SUGAR: u32 = rgb(0xffb35c);
pub const ON_ACCENT: u32 = rgb(0x1c1207);
pub const PLAY: u32 = rgb(0x3ad69a);
pub const REC: u32 = rgb(0xff4f5e);
pub const NOTE: u32 = rgb(0x9d8cff);
pub const AUDIO: u32 = rgb(0x3cc6e6);
pub const AUTO: u32 = rgb(0xff7ab6);

/// The type ramp: a section's caption, a control's label, body text, a title, and the big counter.
pub const CAPTION: Style = Style::new(9.0, Weight::Bold, TEXT3);
pub const LABEL: Style = Style::new(10.5, Weight::Semibold, TEXT2);
pub const BODY: Style = Style::new(12.0, Weight::Regular, TEXT);
pub const SMALL: Style = Style::new(9.5, Weight::Regular, TEXT2);
pub const TITLE: Style = Style::new(14.0, Weight::Semibold, TEXT);
pub const NUMBER: Style = Style::new(22.0, Weight::Semibold, TEXT);

/// `r` grown about its middle until each side is at least [`TOUCH`].
pub fn touch(r: Rect) -> Rect {
    let (w, h) = (r.w.max(TOUCH), r.h.max(TOUCH));
    Rect::new(r.x - (w - r.w) * 0.5, r.y - (h - r.h) * 0.5, w, h)
}

/// Text in the middle of `r`.
pub fn centred(p: &mut Painter, r: Rect, st: Style, text: &str) {
    let w = p.text_width(st, text).min(r.w - S1);
    p.text_in(r.x + (r.w - w) * 0.5, r.y + r.h * 0.5 + st.px * 0.36, r.w - S1, st, text);
}

/// The ways a button is drawn.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// A raised control.
    Plain,
    /// Lit in `tint`: a switch that is on, or the one chosen.
    On(u32),
    /// Only its label until pressed: for the less used actions in a row.
    Quiet,
}

/// A control's ground and its label's colour, as pressed or hovered changes them.
fn ground(s: &State, look: Look, t: Target) -> (u32, u32, u32) {
    let down = s.lit(t);
    match look {
        Look::On(tint) => (if down { mix(tint, rgb(0xffffff), 0.15) } else { tint }, ON_ACCENT, tint),
        Look::Plain => (if down { INK4 } else { INK3 }, TEXT, LINE),
        Look::Quiet => (if down { INK3 } else { 0 }, TEXT2, 0),
    }
}

/// A button drawn in `r` with `label` in the middle; touched in at least [`TOUCH`] about it.
pub fn button(p: &mut Painter, s: &mut State, r: Rect, label: &str, look: Look, t: Target) {
    face(p, s, r, look, t);
    let (_, ink, _) = ground(s, look, t);
    centred(p, r, Style { colour: ink, ..LABEL }, label);
    hit(s, touch(r), t);
}

/// A button with a drawn mark in place of a word.
pub fn icon_button(p: &mut Painter, s: &mut State, r: Rect, mark: Icon, look: Look, t: Target) {
    face(p, s, r, look, t);
    let (_, ink, _) = ground(s, look, t);
    // Off, a record button keeps its red mark; any other mark is white.
    let ink = match look {
        Look::On(_) => ink,
        _ if mark == Icon::Rec => REC,
        _ => TEXT,
    };
    icon(p, (r.x + r.w * 0.5, r.y + r.h * 0.5), r.h.min(r.w) * 0.26, mark, ink);
    hit(s, touch(r), t);
}

/// A control's face: a soft top-lit ground, a hairline edge, a glow when lit.
fn face(p: &mut Painter, s: &State, r: Rect, look: Look, t: Target) {
    let (fill, _, edge) = ground(s, look, t);
    if let Look::On(tint) = look {
        p.glow(r.x, r.y + 2.0, r.w, r.h, R2, 6.0, fade(tint, 0x28));
    }
    if fill != 0 {
        p.gradient(r.x, r.y, r.w, r.h, R2, mix(fill, rgb(0xffffff), 0.05), fill, 1.0, fade(edge, 0x90));
    }
}

/// The marks drawn on buttons.
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play,
    Stop,
    Rec,
    Undo,
    Redo,
    Plus,
    Minus,
    Click,
}

/// `mark` about `c`, `u` from its middle to its edge.
pub fn icon(p: &mut Painter, (x, y): (f32, f32), u: f32, mark: Icon, ink: u32) {
    let w = (u * 0.22).max(1.5);
    match mark {
        Icon::Play => p.tri([(x - u * 0.6, y - u), (x - u * 0.6, y + u), (x + u, y)], u * 0.15, ink),
        Icon::Stop => p.rect(x - u * 0.8, y - u * 0.8, u * 1.6, u * 1.6, u * 0.2, ink),
        Icon::Rec => p.rect(x - u * 0.85, y - u * 0.85, u * 1.7, u * 1.7, u * 0.85, ink),
        Icon::Plus | Icon::Minus => {
            p.rect(x - u * 0.6, y - w * 0.4, u * 1.2, w * 0.8, w * 0.4, ink);
            if mark == Icon::Plus {
                p.rect(x - w * 0.4, y - u * 0.6, w * 0.8, u * 1.2, w * 0.4, ink);
            }
        }
        Icon::Undo | Icon::Redo => {
            let d = if mark == Icon::Undo { -1.0 } else { 1.0 };
            // An arch over the top, its arrowhead pointing down at the end it turns back to.
            let (cx, cy, rad) = (x - d * u * 0.15, y + u * 0.25, u * 0.7);
            p.arc(cx, cy, rad, w, 0.75, 0.5, ink);
            let ex = cx + d * rad;
            p.tri([(ex - u * 0.4, cy - u * 0.1), (ex + u * 0.4, cy - u * 0.1), (ex, cy + u * 0.5)], 0.5, ink);
        }
        Icon::Click => {
            p.tri([(x - u * 0.75, y + u), (x + u * 0.75, y + u), (x, y - u)], u * 0.1, ink);
            p.line((x, y + u * 0.4), (x + u * 0.7, y - u * 0.8), w, INK0);
            p.line((x, y + u * 0.4), (x + u * 0.7, y - u * 0.8), w * 0.6, ink);
        }
    }
}

/// A segmented switch over `labels` in a well, the chosen one raised; `t(i)` is what a press on each is.
pub fn tabs(p: &mut Painter, s: &mut State, r: Rect, labels: &[&str], on: usize, t: impl Fn(usize) -> Target) {
    p.rect(r.x, r.y, r.w, r.h, R2 + 2.0, INK0);
    p.rim(1.0, LINE_SOFT);
    let w = (r.w - S1) / labels.len().max(1) as f32;
    for (i, label) in labels.iter().enumerate() {
        let b = Rect::new(r.x + S1 * 0.5 + i as f32 * w, r.y + 3.0, w, r.h - 6.0);
        let target = t(i);
        let chosen = i == on;
        if chosen {
            p.glow(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h, R2, 6.0, rgb(0x000000));
            p.gradient(b.x + 1.0, b.y, b.w - 2.0, b.h, R2, INK4, INK3, 1.0, LINE);
            p.rect(b.x + b.w * 0.5 - 8.0, b.y + b.h - 3.0, 16.0, 2.0, 1.0, SUGAR);
        } else if s.lit(target) {
            p.rect(b.x + 1.0, b.y, b.w - 2.0, b.h, R2, INK2);
        }
        let ink = if chosen { TEXT } else { TEXT2 };
        centred(p, b, Style { colour: ink, ..LABEL }, label);
        hit(s, touch(Rect::new(r.x + S1 * 0.5 + i as f32 * w, r.y, w, r.h)), target);
    }
}

/// A panel's header: a caption at the left over a soft divider; returns the room under it.
pub fn header(p: &mut Painter, r: Rect, title: &str) -> Rect {
    p.text(r.x + S3, r.y + HEADER * 0.5 + 3.5, CAPTION, title);
    p.rect(r.x + 1.0, r.y + HEADER - 1.0, r.w - 2.0, 1.0, 0.0, LINE_SOFT);
    Rect::new(r.x, r.y + HEADER, r.w, r.h - HEADER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_grows_to_the_least_side_about_the_middle() {
        let r = touch(Rect::new(10.0, 10.0, 20.0, 60.0));
        assert_eq!((r.x, r.y, r.w, r.h), (-4.0, 10.0, 48.0, 60.0));
    }
}
