//! Prepare's shared look: the least a finger is given, one scale of gaps and one of type, buttons in three
//! tones, section heads with their rule, key caps for the keyboard's hints, a song's key as a badge in the
//! key's colour, and stars.

use djsugar_engine::key::Key as MusicKey;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::Prep;
use super::home::key_colour;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use crate::theme;

/// The least a finger is given, in points.
pub(super) const FINGER: f32 = 48.0;
/// The gaps: within a group, and between groups.
pub(super) const GAP: f32 = 8.0;
pub(super) const LOOSE: f32 = 16.0;
/// The type scale: a screen's or a sheet's title, a song's name, body, a quiet line, a button's words.
pub(super) const H1: Style = Style::new(20.0, Weight::Bold, theme::TEXT);
pub(super) const H2: Style = Style::new(16.0, Weight::Semibold, theme::TEXT);
pub(super) const BODY: Style = Style::new(13.0, Weight::Regular, theme::TEXT);
pub(super) const QUIET: Style = Style::new(12.0, Weight::Regular, theme::DIM);
pub(super) const WORDS: Style = Style::new(12.0, Weight::Bold, theme::TEXT);
/// Ink on the accent.
pub(super) const ON_ACCENT: u32 = rgb(0x151329);
/// The stars' gold.
pub(super) const STAR: u32 = rgb(0xffd54f);
/// Small capitals over a column or a group.
pub(super) const HEAD: Style = Style::new(10.0, Weight::Bold, theme::DIM);
const BADGE: Style = Style::new(12.0, Weight::Bold, theme::TEXT);

/// A key as a pill tinted by its place on the wheel, so keys that mix sit near in colour; a dash for none.
pub(super) fn key_badge(p: &mut Painter, r: Rect, key: Option<MusicKey>) {
    let Some(k) = key else {
        theme::centred(p, r, Style { colour: theme::FAINT, ..BADGE }, "-");
        return;
    };
    let c = key_colour(k.camelot_number());
    p.outlined(r.x, r.y, r.w, r.h, r.h * 0.5, fade(c, 0x30), 1.0, fade(c, 0xa0));
    theme::centred(p, r, Style { colour: c, ..BADGE }, &k.wheel());
}

/// One filled five-pointed star about `(cx, cy)`.
pub(super) fn star(p: &mut Painter, (cx, cy): (f32, f32), size: f32, colour: u32) {
    let at = |k: usize, r: f32| {
        let a = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::PI / 5.0;
        (cx + a.cos() * r, cy + a.sin() * r)
    };
    let (outer, inner) = (size * 0.5, size * 0.21);
    for k in (0..10).step_by(2) {
        p.tri([at(k, outer), at(k + 1, inner), at(k + 9, inner)], 0.0, colour);
    }
    p.disc(cx, cy, inner * 1.05, colour, 0);
}

/// `n` of five stars from `x`, each `step` apart; the places of the rest shown as faint dots when `ghosts`.
pub(super) fn stars(p: &mut Painter, (x, cy): (f32, f32), step: f32, n: u8, ghosts: bool) {
    for k in 0..5u8 {
        let c = (x + step * (f32::from(k) + 0.5), cy);
        if k < n {
            star(p, c, step * 0.8, STAR);
        } else if ghosts {
            p.disc(c.0, c.1, 1.6, fade(theme::DIM, 0x90), 0);
        }
    }
}

/// A slim bar of `v` out of ten, coloured cool to hot, with its number beside.
pub(super) fn energy_bar(p: &mut Painter, r: Rect, v: Option<u8>) {
    let Some(v) = v else {
        theme::centred(p, r, Style { colour: theme::FAINT, ..BADGE }, "-");
        return;
    };
    let share = f32::from(v.min(10)) / 10.0;
    let hot = if v >= 8 {
        rgb(0xff5d73)
    } else if v >= 5 {
        rgb(0xffb74d)
    } else {
        rgb(0x4fd8ff)
    };
    let (bw, by) = (r.w - 22.0, r.y + r.h * 0.5 - 2.0);
    p.rect(r.x, by, bw, 4.0, 2.0, fade(rgb(0xffffff), 0x18));
    p.rect(r.x, by, (bw * share).max(4.0), 4.0, 2.0, hot);
    p.text(r.x + bw + 6.0, r.y + r.h * 0.5 + 4.5, Style { colour: theme::TEXT, ..BADGE }, &v.to_string());
}

/// How loud a button is: the one thing to do, an ordinary one, or one that is on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Lead,
    Plain,
    On,
}

/// A button: a pill of glass, lit when it leads or is on, its words in capitals of one size.
pub(super) fn button(p: &mut Painter, s: &mut State, r: Rect, label: &str, tone: Tone, t: Prep) {
    let round = r.h.min(r.w) * 0.5;
    let pressed = s.pressed(Target::Prepare(t));
    match tone {
        Tone::Lead => {
            p.glow(r.x, r.y + 3.0, r.w, r.h, round, 10.0, fade(theme::ACCENT, 0x40));
            p.rect(r.x, r.y, r.w, r.h, round, if pressed { fade(theme::ACCENT, 0xb0) } else { theme::ACCENT });
        }
        Tone::On => p.outlined(r.x, r.y, r.w, r.h, round, fade(theme::ACCENT, 0x38), 1.0, theme::ACCENT),
        Tone::Plain => {
            let fill = if pressed { 0x26 } else { 0x0e };
            p.outlined(r.x, r.y, r.w, r.h, round, fade(rgb(0xffffff), fill), 1.0, fade(rgb(0xffffff), 0x1c));
        }
    }
    let ink = if tone == Tone::Lead { ON_ACCENT } else { theme::TEXT };
    let st = if p.text_width(WORDS, label) + 16.0 <= r.w { WORDS } else { Style { px: 10.5, ..WORDS } };
    theme::centred(p, r, Style { colour: ink, ..st }, label);
    hit(s, r, Target::Prepare(t));
}

/// A button's width for its words.
pub(super) fn button_w(p: &Painter, label: &str) -> f32 {
    (p.text_width(WORDS, label) + 32.0).max(FINGER)
}

/// A section's head: its name in small capitals over a faint rule as wide as the section.
pub(super) fn head(p: &mut Painter, x: f32, y: f32, w: f32, name: &str) {
    p.text(x, y + 11.0, HEAD, name);
    let after = p.text_width(HEAD, name) + GAP;
    if w > after + GAP {
        p.rect(x + after, y + 7.0, w - after, 1.0, 0.0, fade(rgb(0xffffff), 0x14));
    }
}

/// A key's cap at `(x, y)` with what it does after it; returns where the next one goes.
pub(super) fn key_cap(p: &mut Painter, x: f32, y: f32, key: &str, does: &str) -> f32 {
    let st = Style::new(10.5, Weight::Bold, theme::TEXT);
    let w = (p.text_width(st, key) + 10.0).max(18.0);
    p.outlined(x, y, w, 18.0, 4.0, fade(rgb(0xffffff), 0x10), 1.0, fade(rgb(0xffffff), 0x30));
    theme::centred(p, Rect::new(x, y, w, 18.0), st, key);
    let x = x + w + 5.0;
    p.text(x, y + 13.0, QUIET, does);
    x + p.text_width(QUIET, does) + LOOSE
}

/// A line of key hints, as many as fit in `w`.
pub(super) fn key_hints(p: &mut Painter, x: f32, y: f32, w: f32, keys: &[(&str, &str)]) {
    let mut at = x;
    for &(key, does) in keys {
        let need = p.text_width(WORDS, key) + p.text_width(QUIET, does) + 40.0;
        if at + need > x + w {
            break;
        }
        at = key_cap(p, at, y, key, does);
    }
}
