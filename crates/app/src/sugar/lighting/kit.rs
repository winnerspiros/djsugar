//! The console's own look: warm black glass, caramel for what the programmer holds, cyan for the
//! selection, and the keys, encoders and faders every page is built from.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::Lx;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

pub const BG: u32 = rgb(0x0e0b0a);
pub const PANEL: u32 = rgb(0x17120f);
pub const RAISED: u32 = rgb(0x231b16);
pub const HAIR: u32 = rgb(0x2e241d);
pub const CARAMEL: u32 = rgb(0xffb347);
pub const HOT: u32 = rgb(0xff6a3d);
pub const CYAN: u32 = rgb(0x6fe3ff);
pub const DANGER: u32 = rgb(0xff2d55);
pub const INK: u32 = rgb(0xf6efe9);
pub const MUTED: u32 = rgb(0xa8998c);
pub const FAINT: u32 = rgb(0x5d5048);
pub const LABEL: Style = Style::new(13.0, Weight::Bold, MUTED);
pub const BODY: Style = Style::new(14.0, Weight::Regular, INK);
pub const VALUE: Style = Style::new(15.0, Weight::Bold, INK);
pub const TOUCH: f32 = 48.0;
pub const GAP: f32 = 6.0;

pub fn centred(p: &mut Painter, r: Rect, st: Style, text: &str) {
    let w = p.text_width(st, text).min(r.w - 4.0);
    p.text_in(r.x + (r.w - w) * 0.5, r.y + r.h * 0.5 + st.px * 0.36, r.w - 4.0, st, text);
}

/// A sheet of smoked glass: a faint lift at the top, a hairline rim.
pub fn panel(p: &mut Painter, r: Rect) {
    p.gradient(r.x, r.y, r.w, r.h, 12.0, rgb(0x1b1511), PANEL, 1.0, HAIR);
    p.rect(r.x + 12.0, r.y + 1.0, r.w - 24.0, 1.0, 0.0, fade(rgb(0xffffff), 0x0c));
}

/// How a key stands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lit {
    Off,
    On,
    /// Can do nothing now.
    Idle,
}

/// A glass key; lit, it glows in its colour.
pub fn key(p: &mut Painter, s: &mut State, r: Rect, label: &str, lit: Lit, tint: u32, t: Lx) {
    let down = s.pressed(Target::Light(t));
    let radius = (r.h * 0.22).clamp(6.0, 12.0);
    if lit == Lit::On {
        p.glow(r.x + 2.0, r.y + 4.0, r.w - 4.0, r.h - 2.0, radius, 12.0, fade(tint, 0x50));
        p.gradient(r.x, r.y, r.w, r.h, radius, fade(tint, 0x58), fade(tint, 0x30), 1.0, tint);
    } else {
        let (top, foot) = if down { (rgb(0x3a2e26), rgb(0x2a211b)) } else { (RAISED, rgb(0x19130f)) };
        p.gradient(r.x, r.y, r.w, r.h, radius, top, foot, 1.0, HAIR);
        p.rect(r.x + radius, r.y + 1.0, r.w - 2.0 * radius, 1.0, 0.0, fade(rgb(0xffffff), 0x10));
    }
    let ink = match lit {
        Lit::On => INK,
        Lit::Off if down => INK,
        Lit::Off => rgb(0xd9ccc0),
        Lit::Idle => FAINT,
    };
    centred(p, r, Style { colour: ink, ..LABEL }, label);
    hit(s, r, Target::Light(t));
}

/// A row of keys from `x`, each as wide as its words; returns the right edge.
pub fn keys_from(p: &mut Painter, s: &mut State, x: f32, y: f32, items: &[(&str, Lit, u32, Lx)]) -> f32 {
    let mut x = x;
    for &(label, lit, tint, t) in items {
        let w = (p.text_width(LABEL, label) + 24.0).max(TOUCH);
        key(p, s, Rect::new(x, y, w, TOUCH), label, lit, tint, t);
        x += w + GAP;
    }
    x
}

/// Keys sharing `r` evenly in one row.
pub fn key_row(p: &mut Painter, s: &mut State, r: Rect, items: &[(&str, Lit, u32, Lx)]) {
    let n = items.len().max(1) as f32;
    let w = (r.w - GAP * (n - 1.0)) / n;
    for (i, &(label, lit, tint, t)) in items.iter().enumerate() {
        key(p, s, Rect::new(r.x + i as f32 * (w + GAP), r.y, w, r.h), label, lit, tint, t);
    }
}

/// A touch wheel: drag up or around to turn it. Caramel when the programmer holds the value.
pub fn encoder(p: &mut Painter, s: &mut State, r: Rect, name: &str, value: Option<f32>, held: bool, t: Lx) {
    panel(p, r);
    let tint = if held { CARAMEL } else { MUTED };
    let shown = value.map_or("--".to_string(), |v| format!("{:.0}", v * 100.0));
    if r.h < 84.0 {
        // Low on room: the ring at the left, the name and value beside it.
        let d = r.h - 12.0;
        let (cx, cy) = (r.x + 6.0 + d * 0.5, r.y + r.h * 0.5);
        ring(p, (cx, cy), d * 0.5, value, tint, s.pressed(Target::Light(t)));
        p.text_in(cx + d * 0.5 + 8.0, cy - 3.0, r.w - d - 20.0, LABEL, name);
        p.text_in(cx + d * 0.5 + 8.0, cy + 15.0, r.w - d - 20.0, Style { colour: tint, ..VALUE }, &shown);
    } else {
        let d = (r.w - 16.0).min(r.h - 34.0);
        let (cx, cy) = (r.x + r.w * 0.5, r.y + 8.0 + d * 0.5);
        ring(p, (cx, cy), d * 0.5, value, tint, s.pressed(Target::Light(t)));
        centred(p, Rect::new(cx - d * 0.5, cy - 12.0, d, 24.0), Style { colour: tint, ..VALUE }, &shown);
        centred(p, Rect::new(r.x, r.y + r.h - 24.0, r.w, 20.0), LABEL, name);
    }
    hit(s, r, Target::Light(t));
}

fn ring(p: &mut Painter, (cx, cy): (f32, f32), rad: f32, value: Option<f32>, tint: u32, down: bool) {
    let thick = (rad * 0.16).clamp(3.0, 7.0);
    p.disc(cx, cy, rad - thick - 2.0, rgb(0x120e0c), if down { fade(tint, 0x40) } else { rgb(0x0b0908) });
    p.arc(cx, cy, rad, thick, 0.625, 0.75, HAIR);
    if let Some(v) = value {
        let v = v.clamp(0.0, 1.0);
        p.arc(cx, cy, rad, thick, 0.625, 0.75 * v.max(0.004), tint);
        // A bead of light where the value is.
        let a = (0.625 + 0.75 * v) * std::f32::consts::TAU;
        let (bx, by) = (cx + (rad - thick * 0.5) * a.cos(), cy + (rad - thick * 0.5) * a.sin());
        p.glow(bx - thick, by - thick, thick * 2.0, thick * 2.0, thick, thick, fade(tint, 0xa0));
    }
}

/// An upright fader; `level` 0..=1 fills from the foot.
pub fn fader(p: &mut Painter, s: &mut State, r: Rect, level: f32, tint: u32, t: Lx) {
    p.gradient(r.x, r.y, r.w, r.h, 10.0, rgb(0x0b0908), rgb(0x130f0c), 1.0, HAIR);
    let fill = (r.h - 8.0) * level.clamp(0.0, 1.0);
    if fill > 0.5 {
        p.gradient(r.x + 4.0, r.y + r.h - 4.0 - fill, r.w - 8.0, fill, 7.0, tint, fade(tint, 0x70), 0.0, 0);
    }
    let cap = r.y + r.h - 4.0 - fill;
    p.rect(r.x + 2.0, cap - 2.0, r.w - 4.0, 4.0, 2.0, if s.pressed(Target::Light(t)) { INK } else { rgb(0xe8dccf) });
    hit(s, r, Target::Light(t));
}

/// A level lying on its side, filling from the left.
pub fn level_bar(p: &mut Painter, s: &mut State, r: Rect, name: &str, level: f32, tint: u32, t: Lx) {
    p.gradient(r.x, r.y, r.w, r.h, 10.0, rgb(0x0b0908), rgb(0x130f0c), 1.0, HAIR);
    let fill = (r.w - 8.0) * level.clamp(0.0, 1.0);
    if fill > 0.5 {
        p.gradient(r.x + 4.0, r.y + 4.0, fill, r.h - 8.0, 7.0, fade(tint, 0x90), fade(tint, 0x50), 0.0, 0);
    }
    let words = format!("{name} {:.0}", level * 100.0);
    centred(p, r, Style { colour: INK, ..LABEL }, &words);
    hit(s, r, Target::Light(t));
}

/// A colour of 0..=1 channels as paint, at `alpha`.
pub fn paint(c: [f32; 3], alpha: u32) -> u32 {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    fade(rgb(byte(c[0]) << 16 | byte(c[1]) << 8 | byte(c[2])), alpha)
}
