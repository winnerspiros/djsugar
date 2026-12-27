//! Karaoke's look: its night colours, the pink to violet sweep, drawn covers, faces, icons and controls.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{Slider, Tap};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

pub const GROUND: u32 = rgb(0x0b0a10);
pub const PANEL: u32 = rgb(0x16131f);
pub const INK: u32 = rgb(0xf5f2fb);
pub const MUTED: u32 = rgb(0x9b94ad);
pub const DIMMER: u32 = rgb(0x6c6580);
pub const PINK: u32 = rgb(0xff3d7f);
pub const MAGENTA: u32 = rgb(0xc13cf0);
pub const VIOLET: u32 = rgb(0x8b5cf6);
pub const CYAN: u32 = rgb(0x2fd8ee);
pub const OK: u32 = rgb(0x34d399);
pub const GOLD: u32 = rgb(0xfbbf24);
pub const RED: u32 = rgb(0xf43f5e);
pub const WHITE: u32 = rgb(0xffffff);
/// Hairlines and raised fills: white at a low alpha.
pub const LINE: u32 = fade(WHITE, 0x16);
pub const LINE2: u32 = fade(WHITE, 0x24);
pub const RAISE: u32 = fade(WHITE, 0x0b);
pub const RAISE2: u32 = fade(WHITE, 0x14);
/// The least size of anything touched.
pub const TOUCH: f32 = 48.0;

pub fn st(px: f32, weight: Weight, colour: u32) -> Style {
    Style::new(px, weight, colour)
}

pub fn tap(t: Tap) -> Target {
    Target::Games(crate::games::Tap::Karaoke(t))
}

/// `a` to `b` by `t`, alpha too.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

/// The sweep: pink at 0, magenta in the middle, violet at 1.
pub fn sweep(t: f32) -> u32 {
    if t < 0.55 { mix(PINK, MAGENTA, t / 0.55) } else { mix(MAGENTA, VIOLET, (t - 0.55) / 0.45) }
}

/// A box running from `a` at its left to `b` at its right.
pub fn across(p: &mut Painter, r: Rect, radius: f32, a: u32, b: u32) {
    let rad = radius.min(r.h * 0.5).min(r.w * 0.5);
    p.rect(r.x, r.y, r.w, r.h, rad, a);
    if r.w > rad * 4.0 {
        p.seam(r.x + rad, r.y, r.w - rad * 3.0, r.h, b, b);
        p.rect(r.x + r.w - rad * 2.0, r.y, rad * 2.0, r.h, rad, b);
    }
}

/// Words drawn letter by letter along the sweep from `from` to `to`; their width back.
pub fn swept(p: &mut Painter, x: f32, base: f32, style: Style, text: &str, from: f32, to: f32) -> f32 {
    let total = p.text_width(style, text).max(1.0);
    let mut at = 0.0;
    let mut buf = [0u8; 4];
    for c in text.chars() {
        let one = c.encode_utf8(&mut buf);
        let w = p.text_width(style, one);
        let k = from + (to - from) * (at + w * 0.5) / total;
        p.text(x + at, base, Style { colour: sweep(k), ..style }, one);
        at += w;
    }
    at
}

pub fn centred(p: &mut Painter, r: Rect, style: Style, text: &str) {
    let w = p.text_width(style, text).min(r.w);
    p.text_in(r.x + (r.w - w) * 0.5, r.y + r.h * 0.5 + style.px * 0.36, r.w, style, text);
}

/// A raised card: a faint fill, a hairline edge and a soft shadow under it.
pub fn card(p: &mut Painter, r: Rect, radius: f32) {
    p.glow(r.x, r.y + 10.0, r.w, r.h, radius, 28.0, fade(rgb(0x000000), 0x70));
    p.gradient(r.x, r.y, r.w, r.h, radius, fade(rgb(0x1d1828), 0xf0), fade(PANEL, 0xf0), 1.0, LINE);
}

/// The night behind a page, warm at the top as stage light.
pub fn ground(p: &mut Painter, r: Rect, warm: f32) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, GROUND);
    let a = (warm * 255.0) as u32;
    p.glow(r.x + r.w * 0.15, r.y - r.h * 0.35, r.w * 0.7, r.h * 0.7, r.w * 0.35, r.w * 0.25, fade(rgb(0x4a1d2c), a));
    p.glow(r.x + r.w * 0.55, r.y - r.h * 0.2, r.w * 0.5, r.h * 0.45, r.w * 0.25, r.w * 0.2, fade(rgb(0x2a1540), a / 2));
}

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// The pairs of colours covers are drawn in.
const COVERS: [(u32, u32); 6] = [
    (rgb(0xffa84a), rgb(0xd61f5c)),
    (rgb(0xff6aa8), rgb(0x6a2bd8)),
    (rgb(0x3fd5f0), rgb(0x3b3fc4)),
    (rgb(0x2ab7a0), rgb(0x0f3b4a)),
    (rgb(0xb06bff), rgb(0x2a1460)),
    (rgb(0xff5a4a), rgb(0xa0102a)),
];

/// A cover for a song with no picture: its colours, light and rings told by its name.
pub fn cover(p: &mut Painter, r: Rect, radius: f32, name: &str) {
    let h = hash(name);
    let (top, bottom) = COVERS[(h % COVERS.len() as u64) as usize];
    p.gradient(r.x, r.y, r.w, r.h, radius, top, bottom, 0.0, 0);
    let (lx, ly) = (r.x + r.w * (0.45 + (h >> 8 & 0xff) as f32 / 255.0 * 0.3), r.y + r.h * 0.22);
    p.disc(lx, ly, r.w * 0.2, fade(WHITE, 0x70), fade(WHITE, 0));
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    for (k, a) in [(0.26, 0x50), (0.17, 0x38)] {
        let rr = r.w * k;
        p.outlined(cx - rr, cy - rr, rr * 2.0, rr * 2.0, rr, 0, (r.w / 120.0).max(0.8), fade(WHITE, a));
    }
    // A low hill of shade across the foot.
    let cols = 36;
    let cw = r.w / cols as f32;
    let phase = (h >> 16 & 0xff) as f32 / 40.0;
    for i in 0..cols {
        let x = r.x + i as f32 * cw;
        let top = r.y + r.h * (0.68 + 0.06 * ((i as f32 * 0.45 + phase).sin()));
        let foot = r.y + r.h - top;
        let rad = if i == 0 || i == cols - 1 { radius.min(foot * 0.5) } else { 0.0 };
        p.rect(x, top, cw + 0.6, foot, rad, fade(bottom, 0x90));
    }
    p.outlined(r.x, r.y, r.w, r.h, radius, 0, 1.0, fade(WHITE, 0x18));
}

/// A song's own cover from its file when there is one, else its drawn one.
pub fn song_cover(p: &mut Painter, s: &mut State, r: Rect, radius: f32, title: &str, path: Option<&std::path::Path>) {
    if !path.is_some_and(|f| crate::listen::file_cover(p, s, f, r, radius)) {
        cover(p, r, radius, title);
    }
}

/// The cover of the song being sung: the deck's own (a streamed song's too), its file's, or a drawn one.
pub fn sung_cover(p: &mut Painter, s: &mut State, r: Rect, radius: f32) {
    let Some(g) = &s.games.karaoke.sing else { return };
    let title = g.title.clone();
    let loaded = s.decks[g.deck].loaded.as_ref();
    if let Some(a) = loaded.and_then(|l| l.big.as_ref().or(l.art.as_ref())) {
        return a.draw(p, r, radius);
    }
    let path = loaded.and_then(|l| match &l.entry.source {
        crate::library::Source::File(f) => Some(f.clone()),
        crate::library::Source::Sample(_) => None,
    });
    song_cover(p, s, r, radius, &title, path.as_deref());
}

/// A singer's face: a ring in their colour about their initials, lit by how loud they are now.
pub fn face(p: &mut Painter, (cx, cy): (f32, f32), r: f32, colour: u32, name: &str, level: f32) {
    let lit = level.clamp(0.0, 1.0);
    p.glow(cx - r, cy - r, r * 2.0, r * 2.0, r, r * (0.5 + lit), fade(colour, 0x50 + (lit * 0x8f as f32) as u32));
    p.disc(cx, cy, r, mix(colour, WHITE, 0.25), mix(colour, rgb(0x000000), 0.45));
    p.arc(cx, cy, r + 2.5, 2.0, 0.0, 1.0, fade(colour, 0xd0));
    let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect();
    let initials = if initials.is_empty() { "?".to_string() } else { initials.to_uppercase() };
    centred(p, Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), st(r * 0.72, Weight::Bold, WHITE), &initials);
}

pub fn chevron_left(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.line((cx + s * 0.3, cy - s * 0.6), (cx - s * 0.3, cy), 2.0, c);
    p.line((cx - s * 0.3, cy), (cx + s * 0.3, cy + s * 0.6), 2.0, c);
}

pub fn play(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.tri([(cx - s * 0.45, cy - s * 0.6), (cx - s * 0.45, cy + s * 0.6), (cx + s * 0.6, cy)], s * 0.12, c);
}

pub fn pause(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.rect(cx - s * 0.45, cy - s * 0.55, s * 0.3, s * 1.1, s * 0.08, c);
    p.rect(cx + s * 0.15, cy - s * 0.55, s * 0.3, s * 1.1, s * 0.08, c);
}

pub fn restart(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.arc(cx, cy, s * 0.55, 1.8, 0.85, 0.8, c);
    p.tri([(cx - s * 0.75, cy - s * 0.55), (cx - s * 0.15, cy - s * 0.65), (cx - s * 0.5, cy - s * 0.05)], 0.5, c);
}

pub fn mic(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.outlined(cx - s * 0.22, cy - s * 0.62, s * 0.44, s * 0.78, s * 0.22, 0, 1.8, c);
    p.arc(cx, cy - s * 0.05, s * 0.42, 1.8, 0.27, 0.46, c);
    p.line((cx, cy + s * 0.37), (cx, cy + s * 0.62), 1.8, c);
    p.line((cx - s * 0.22, cy + s * 0.62), (cx + s * 0.22, cy + s * 0.62), 1.8, c);
}

pub fn sliders(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    for (k, at) in [(-0.4, 0.3), (0.0, -0.25), (0.4, 0.1)] {
        let y = cy + s * k;
        p.line((cx - s * 0.6, y), (cx + s * 0.6, y), 1.6, c);
        p.disc(cx + s * at, y, s * 0.14, c, c);
    }
}

pub fn lens(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.outlined(cx - s * 0.5, cy - s * 0.5, s * 0.8, s * 0.8, s * 0.4, 0, 1.6, c);
    p.line((cx + s * 0.2, cy + s * 0.2), (cx + s * 0.55, cy + s * 0.55), 1.6, c);
}

pub fn plus(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.line((cx - s * 0.5, cy), (cx + s * 0.5, cy), 2.0, c);
    p.line((cx, cy - s * 0.5), (cx, cy + s * 0.5), 2.0, c);
}

pub fn cross(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.line((cx - s * 0.4, cy - s * 0.4), (cx + s * 0.4, cy + s * 0.4), 1.6, c);
    p.line((cx - s * 0.4, cy + s * 0.4), (cx + s * 0.4, cy - s * 0.4), 1.6, c);
}

pub fn check(p: &mut Painter, (cx, cy): (f32, f32), s: f32, c: u32) {
    p.line((cx - s * 0.45, cy), (cx - s * 0.12, cy + s * 0.35), 2.0, c);
    p.line((cx - s * 0.12, cy + s * 0.35), (cx + s * 0.5, cy - s * 0.35), 2.0, c);
}

/// A turning arc; `frame` is the page's clock in frames.
pub fn spinner(p: &mut Painter, (cx, cy): (f32, f32), r: f32, frame: u64, c: u32) {
    p.arc(cx, cy, r, 2.0, 0.0, 1.0, fade(c, 0x30));
    p.arc(cx, cy, r, 2.0, (frame % 60) as f32 / 60.0, 0.3, c);
}

/// The brand: a rounded square of the sweep with a note, and the word.
pub fn brand(p: &mut Painter, x: f32, cy: f32) -> f32 {
    across(p, Rect::new(x, cy - 11.0, 22.0, 22.0), 6.0, PINK, VIOLET);
    p.note(x + 11.0, cy, 6.0, WHITE);
    p.text(x + 30.0, cy + 5.5, st(15.0, Weight::Bold, INK), "Karaoke") + 30.0
}

/// A row of 0..5 stars, `n` of them lit, each lit one popping in by `k` (0..1 of the whole row).
pub fn stars(p: &mut Painter, (cx, cy): (f32, f32), r: f32, n: f32, k: f32) {
    for i in 0..5 {
        let x = cx + (i as f32 - 2.0) * r * 2.6;
        let on = (n - i as f32).clamp(0.0, 1.0);
        let pop = ((k * 5.0 - i as f32).clamp(0.0, 1.0) * std::f32::consts::PI).sin() * 0.35 + 1.0;
        let pop = if k * 5.0 > i as f32 + 1.0 { 1.0 } else { pop };
        crate::theme::star(p, (x, cy), r, fade(WHITE, 0x30));
        if on > 0.0 && k * 5.0 > i as f32 {
            p.glow(x - r, cy - r, r * 2.0, r * 2.0, r, r, fade(GOLD, 0x70));
            crate::theme::star(p, (x, cy), r * pop, mix(fade(GOLD, 0x80), GOLD, on));
        }
    }
}

/// A small pill with words: chosen ones lit.
pub fn chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Tap) {
    let down = s.pressed(tap(t));
    let fill = if on {
        fade(WHITE, 0x1e)
    } else if down {
        RAISE2
    } else {
        RAISE
    };
    p.outlined(r.x, r.y + 6.0, r.w, r.h - 12.0, 9.0, fill, 1.0, if on { LINE2 } else { LINE });
    centred(p, r, st(13.0, Weight::Semibold, if on { INK } else { MUTED }), label);
    hit(s, r, tap(t));
}

/// The way on: a pill of the sweep with a glow under it.
pub fn primary(p: &mut Painter, s: &mut State, r: Rect, label: &str, t: Tap) {
    let down = s.pressed(tap(t));
    let rr = if down { Rect::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0) } else { r };
    p.glow(rr.x + 6.0, rr.y + 8.0, rr.w - 12.0, rr.h, rr.h * 0.5, 18.0, fade(PINK, 0x60));
    across(p, rr, 12.0, PINK, MAGENTA);
    centred(p, rr, st(15.0, Weight::Bold, WHITE), label);
    hit(s, r, tap(t));
}

/// A quiet button: a raised fill and a hairline.
pub fn ghost(p: &mut Painter, s: &mut State, r: Rect, label: &str, t: Tap) {
    let down = s.pressed(tap(t));
    p.outlined(r.x, r.y, r.w, r.h, 12.0, if down { RAISE2 } else { fade(WHITE, 0x0e) }, 1.0, LINE2);
    centred(p, r, st(15.0, Weight::Semibold, INK), label);
    hit(s, r, tap(t));
}

/// A round button holding an icon drawn by `icon`.
pub fn round(p: &mut Painter, s: &mut State, r: Rect, t: Tap, icon: impl FnOnce(&mut Painter, (f32, f32))) {
    let down = s.pressed(tap(t));
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    if down {
        p.disc(cx, cy, r.w.min(r.h) * 0.45, RAISE2, RAISE2);
    }
    icon(p, (cx, cy));
    hit(s, r, tap(t));
}

/// A switch: the sweep with the knob right when on.
pub fn switch(p: &mut Painter, s: &mut State, r: Rect, on: bool, t: Tap) {
    let (w, h) = (40.0, 22.0);
    let (x, y) = (r.x + r.w - w, r.y + (r.h - h) * 0.5);
    if on {
        p.glow(x, y + 3.0, w, h, h * 0.5, 10.0, fade(PINK, 0x50));
        across(p, Rect::new(x, y, w, h), h * 0.5, PINK, MAGENTA);
    } else {
        p.rect(x, y, w, h, h * 0.5, RAISE2);
    }
    let kx = if on { x + w - h * 0.5 } else { x + h * 0.5 };
    p.disc(kx, y + h * 0.5, h * 0.5 - 3.0, WHITE, mix(WHITE, MUTED, 0.3));
    hit(s, r, tap(t));
}

/// A slider over `steps` places, `at` the one chosen; each place is its own target, so a touch anywhere picks.
pub fn slider(p: &mut Painter, s: &mut State, r: Rect, which: Slider) {
    let (steps, at) = (which.steps(), which.now(&s.games.karaoke));
    let y = r.y + r.h * 0.5;
    let k = if steps > 1 { at as f32 / (steps - 1) as f32 } else { 0.0 };
    let held = s.pressed(tap(Tap::Slide(which)));
    p.rect(r.x, y - 2.0, r.w, 4.0, 2.0, RAISE2);
    if k > 0.0 {
        across(p, Rect::new(r.x, y - 2.0, r.w * k, 4.0), 2.0, PINK, VIOLET);
    }
    let kx = r.x + r.w * k;
    let knob = if held { 11.0 } else { 8.0 };
    p.glow(kx - 9.0, y - 7.0, 18.0, 18.0, 9.0, 8.0, fade(rgb(0x000000), 0x90));
    p.disc(kx, y, knob, WHITE, mix(WHITE, MUTED, 0.2));
    hit(s, Rect::new(r.x - SLIDE_PAD, y - TOUCH * 0.5, r.w + SLIDE_PAD * 2.0, TOUCH), tap(Tap::Slide(which)));
}

/// How far a slider's touch reaches past each end of its track.
pub const SLIDE_PAD: f32 = 12.0;

/// The place on a slider of `steps` stops under `x`, its touch being `r`.
pub fn slid_to(r: Rect, steps: usize, x: f32) -> usize {
    let k = ((x - r.x - SLIDE_PAD) / (r.w - SLIDE_PAD * 2.0).max(1.0)).clamp(0.0, 1.0);
    (k * steps.saturating_sub(1) as f32).round() as usize
}

/// A caps heading in small letters spaced out.
pub fn caps(p: &mut Painter, x: f32, base: f32, text: &str) {
    let style = st(11.0, Weight::Bold, DIMMER);
    let mut at = x;
    let mut buf = [0u8; 4];
    for c in text.chars() {
        let one = c.encode_utf8(&mut buf);
        at += p.text(at, base, style, one) + 1.4;
    }
}

/// Points with thousands marked: 48230 as 48,230.
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// Minutes and seconds.
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_and_times_read_as_people_write_them() {
        assert_eq!(thousands(48_230), "48,230");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000_000), "1,000,000");
        assert_eq!(clock(152.4), "2:32");
        assert_eq!(mix(rgb(0x000000), rgb(0xffffff), 0.5) & 0xff, 0x80);
    }
}
