//! Prepare's shared look: the least a finger is given, the gaps, small heads over columns, a song's key as a
//! badge in the key's colour, and stars.

use djsugar_engine::key::Key as MusicKey;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::home::key_colour;
use crate::sugar::fade;
use crate::theme;

/// The least a finger is given, in points.
pub(super) const FINGER: f32 = 48.0;
pub(super) const GAP: f32 = 8.0;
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
