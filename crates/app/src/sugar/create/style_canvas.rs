//! What a rack, a piano roll and a song are drawn with: a hue per channel, step pads, the keyboard strip, notes,
//! clips, waveforms, curves, knob faces and the playhead. The grounds here step quietly; the colour is the music's.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb, rgba};

use super::style::{INK0, INK1, INK2, INK3, INK4, LINE, R1, SUGAR, TEXT, TEXT2, TEXT3};
use super::style_icons::{Icon, icon};
use crate::create::COLOURS;

/// The roll's ground, rows in and out of the scale, and its sixteenth, beat and bar lines.
pub const GROUND: u32 = rgb(0x0e0c10);
pub const ROW_IN: u32 = rgb(0x18151b);
pub const ROW_OUT: u32 = rgb(0x110f13);
pub const SIXTEENTH: u32 = rgb(0x1f1b23);
pub const BEAT: u32 = rgb(0x2c2731);
pub const BAR: u32 = rgb(0x4a4352);
/// Unlit pads, every other beat a shade apart.
const PAD: [u32; 2] = [INK3, rgb(0x1f1b23)];
/// The playhead's line and what is held or chosen: white, warmed.
pub const HEAD: u32 = rgb(0xfff4fa);
const WHITE_KEY: u32 = rgb(0xaca5b4);
const BLACK_KEY: u32 = rgb(0x1c181f);
const KEY_SEAM: u32 = rgb(0x7d7686);
pub const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// Channel `i`'s hue: the palette walked in strides, so neighbours never look alike.
pub fn hue(i: usize) -> u32 {
    rgb(COLOURS[1 + (i * 3 + 1) % (COLOURS.len() - 1)])
}

/// `a` taken `t` of the way to `b`, byte by byte; `a`'s alpha kept.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(0) | ch(8) | ch(16) | (a & 0xff00_0000)
}

fn clear(c: u32, a: u32) -> u32 {
    c & 0x00ff_ffff | a << 24
}

pub fn black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

pub fn name(pitch: u8) -> String {
    format!("{}{}", NAMES[usize::from(pitch % 12)], i32::from(pitch / 12) - 1)
}

/// A step pad: unlit, a shade per beat; lit, its hue rising from the floor as high as its velocity.
pub fn pad(p: &mut Painter, b: Rect, vel: u8, hue: u32, beat: usize, now: bool) {
    let r = (b.w.min(b.h) * 0.16).clamp(3.0, 6.0);
    let lit = if now { 0.14 } else { 0.0 };
    if vel == 0 {
        p.rect(b.x, b.y, b.w, b.h, r, mix(PAD[beat % 2], HEAD, lit));
        return;
    }
    if now {
        p.glow(b.x, b.y, b.w, b.h, r, 10.0, clear(hue, 0x90));
    }
    p.rect(b.x, b.y, b.w, b.h, r, mix(INK2, hue, 0.3));
    let h = (b.h * f32::from(vel) / 127.0).max(r * 2.0);
    let top = mix(hue, HEAD, 0.16 + lit * 3.0);
    p.gradient(b.x, b.y + b.h - h, b.w, h, r, top, mix(hue, HEAD, lit * 3.0), 0.0, 0);
}

/// A channel's light: lit in its hue while heard, hollow when muted, with an S on it when heard alone.
pub fn light(p: &mut Painter, cx: f32, cy: f32, hue: u32, on: bool, solo: bool) {
    let r = if solo { 9.0 } else { 5.0 };
    if on {
        p.glow(cx - r, cy - r, r * 2.0, r * 2.0, r, 7.0, clear(hue, 0x50));
        p.rect(cx - r, cy - r, r * 2.0, r * 2.0, r, hue);
    } else {
        p.outlined(cx - r, cy - r, r * 2.0, r * 2.0, r, 0, 1.5, TEXT3);
        p.line((cx - r, cy + r), (cx + r, cy - r), 1.5, TEXT3);
    }
    if solo {
        let st = Style::new(11.0, Weight::Bold, if on { INK0 } else { TEXT });
        p.text(cx - p.text_width(st, "S") * 0.5, cy + 4.0, st, "S");
    }
}

/// A knob's face about `(cx, cy)`: a groove round three quarters of a turn, lit from `from` to `u`, a flat cap and
/// a pointer. `push` in 0..1 is how far a finger has lit it.
pub fn dial(p: &mut Painter, (cx, cy): (f32, f32), rad: f32, (from, u): (f32, f32), hue: u32, push: f32) {
    let (start, sweep, u) = (0.625, 0.75, u.clamp(0.0, 1.0));
    let thick = (rad * 0.17).max(3.0);
    let body = rad - thick - 2.0;
    p.arc(cx, cy, rad, thick, start, sweep, INK0);
    let (a, b) = (from.min(u), from.max(u));
    if b - a > 0.004 {
        p.arc(cx, cy, rad, thick, start + sweep * a, sweep * (b - a), mix(hue, HEAD, push * 0.3));
    }
    let top = mix(INK4, HEAD, 0.06 + push * 0.1);
    p.gradient(cx - body, cy - body, body * 2.0, body * 2.0, body, top, INK3, 1.0, clear(HEAD, 0x10));
    let (sin, cos) = ((start + sweep * u) * std::f32::consts::TAU).sin_cos();
    let at = |d: f32| (cx + sin * d, cy - cos * d);
    p.line(at(body * 0.35), at(body - 3.0), 2.0, HEAD);
}

/// A small knob lit from its lowest, its name under it.
pub fn knob(p: &mut Painter, cx: f32, cy: f32, rad: f32, u: f32, hue: u32, label: &str) {
    small_dial(p, (cx, cy), rad, (0.0, u), hue, label);
}

/// A small [`dial`] with its name under it.
pub fn small_dial(p: &mut Painter, (cx, cy): (f32, f32), rad: f32, at: (f32, f32), hue: u32, label: &str) {
    dial(p, (cx, cy), rad, at, hue, 0.0);
    let st = Style::new(9.0, Weight::Semibold, TEXT3);
    let w = p.text_width(st, label);
    p.text(cx - w * 0.5, cy + rad + 9.0, st, label);
}

/// One row of the keyboard strip, quiet so the notes beside it lead; a held key takes the light.
pub fn key(p: &mut Painter, x: f32, y: f32, w: f32, h: f32, pitch: u8, lit: bool) {
    let white = if lit { HEAD } else { WHITE_KEY };
    if black(pitch) {
        p.rect(x, y, w, h, 0.0, WHITE_KEY);
        p.rect(x, y + h * 0.5 - 0.5, w, 1.0, 0.0, KEY_SEAM);
        p.rect(x, y + 0.5, w * 0.62, h - 1.0, 2.0, if lit { HEAD } else { BLACK_KEY });
    } else {
        p.rect(x, y, w, h, 0.0, white);
        // Two white keys side by side have a seam of their own; the rest lie under a black key.
        if matches!(pitch % 12, 0 | 5) {
            p.rect(x, y + h - 1.0, w, 1.0, 0.0, KEY_SEAM);
        }
    }
    if pitch % 12 == 0 && h > 9.0 {
        let st = Style::new(9.5, Weight::Bold, BLACK_KEY);
        let label = name(pitch);
        let tw = p.text_width(st, &label);
        p.text(x + w - tw - 4.0, y + h * 0.5 + 3.5, st, &label);
    }
}

/// The keys a [`keyboard`] shows; its ends stand for all beyond them.
const KEYS: std::ops::RangeInclusive<u8> = 12..=120;

/// A keyboard lying along `r`, C0 to C9, a key in the ink `lit` gives it.
pub fn keyboard(p: &mut Painter, r: Rect, lit: impl Fn(u8) -> Option<u32>) {
    let w = r.w / KEYS.count() as f32;
    p.rect(r.x, r.y, r.w, r.h, R1, WHITE_KEY);
    for (k, x) in KEYS.zip(0..).map(|(k, n)| (k, r.x + n as f32 * w)) {
        let ink = lit(k);
        if black(k) {
            p.rect(x + w * 0.5 - 0.4, r.y, 0.8, r.h, 0.0, KEY_SEAM);
            p.rect(x, r.y, w, r.h * 0.6, 0.0, ink.unwrap_or(BLACK_KEY));
        } else if let Some(ink) = ink {
            p.rect(x, r.y, w, r.h, 0.0, ink);
        }
        // Two white keys side by side have a seam of their own.
        if matches!(k % 12, 0 | 5) && x > r.x {
            p.rect(x - 0.4, r.y, 0.8, r.h, 0.0, KEY_SEAM);
        }
        if k % 12 == 0 && x + 16.0 < r.x + r.w {
            let label = name(k);
            p.text(x + 1.0, r.y + r.h - 3.0, Style::new(9.0, Weight::Bold, BLACK_KEY), &label);
        }
    }
}

/// The key of a [`keyboard`] in `r` under `x`; past either end, the lowest and highest there are.
pub fn key_at(r: Rect, x: f32) -> u8 {
    let n = ((x - r.x) / r.w.max(1.0) * KEYS.count() as f32).floor() as i32;
    match i32::from(*KEYS.start()) + n {
        k if k <= i32::from(*KEYS.start()) => 0,
        k if k >= i32::from(*KEYS.end()) => 127,
        k => k as u8,
    }
}

/// Where the middle of `key` of a [`keyboard`] in `r` is; one past an end is at it.
pub fn key_x(r: Rect, key: u8) -> f32 {
    let n = f32::from(key) - f32::from(*KEYS.start()) + 0.5;
    r.x + r.w * (n / KEYS.count() as f32).clamp(0.0, 1.0)
}

/// How a note stands: how loud, how often it sounds, chosen, silent.
#[derive(Clone, Copy)]
pub struct Tone {
    pub vel: u8,
    pub chance: u8,
    pub chosen: bool,
    pub muted: bool,
}

/// A note block: its hue as strong as its velocity, with `name` in it when there is room, `lead` in from its start;
/// a chosen one is bright and ringed, a muted one only an outline.
pub fn note(p: &mut Painter, b: Rect, hue: u32, tone: Tone, (lead, name): (f32, &str)) {
    let r = R1.min(b.h * 0.3).min(b.w * 0.5);
    if tone.muted {
        p.outlined(b.x, b.y, b.w, b.h, r, clear(hue, 0x10), 1.0, if tone.chosen { HEAD } else { clear(hue, 0x70) });
        return;
    }
    let strength = (0.42 + 0.58 * f32::from(tone.vel) / 127.0) * (0.5 + 0.5 * f32::from(tone.chance.min(100)) / 100.0);
    let body = mix(INK1, hue, strength);
    if tone.chosen {
        p.glow(b.x, b.y, b.w, b.h, r, 9.0, clear(hue, 0x70));
        p.outlined(b.x, b.y, b.w, b.h, r, mix(body, HEAD, 0.35), 1.5, HEAD);
    } else if b.w < 6.0 {
        p.rect(b.x, b.y, b.w, b.h, 0.0, body);
    } else {
        p.outlined(b.x, b.y, b.w, b.h, r, body, 1.0, mix(body, HEAD, 0.22));
    }
    if b.w > 24.0 + lead && b.h >= 11.0 {
        let st = Style::new(9.0, Weight::Bold, if strength > 0.5 || tone.chosen { INK0 } else { HEAD });
        p.text_in(b.x + 5.0 + lead, b.y + b.h * 0.5 + 3.2, b.w - 7.0 - lead, st, name);
    }
}

/// The height of a clip's name over what is in it.
pub const CLIP_HEAD: f32 = 15.0;
pub const CLIP_NAME: Style = Style::new(10.0, Weight::Semibold, TEXT);

/// The inks of a clip in `hue`: its name's and what is drawn in it.
pub fn clip_inks(hue: u32, dim: bool) -> (u32, u32) {
    if dim { (TEXT3, mix(INK3, hue, 0.45)) } else { (mix(hue, HEAD, 0.72), mix(hue, HEAD, 0.2)) }
}

/// A clip's body: its hue sunk into the ground so what is in it leads, a solid spine at its start; a chosen one is
/// lifted and ringed. Returns the room under its name.
pub fn clip(p: &mut Painter, b: Rect, hue: u32, chosen: bool, dim: bool) -> Rect {
    let depth = if dim {
        0.1
    } else if chosen {
        0.42
    } else {
        0.27
    };
    let edge = if chosen { HEAD } else { mix(INK2, hue, if dim { 0.25 } else { 0.55 }) };
    let r = R1.min(b.w * 0.5);
    p.outlined(b.x, b.y, b.w, b.h, r, mix(INK2, hue, depth), if chosen { 1.5 } else { 1.0 }, edge);
    if b.w > 8.0 {
        p.rect(b.x + 2.5, b.y + 3.0, 2.5, CLIP_HEAD - 4.0, 1.25, if dim { edge } else { hue });
    }
    Rect::new(b.x + 2.0, b.y + CLIP_HEAD, b.w - 4.0, (b.h - CLIP_HEAD - 3.0).max(0.0))
}

/// A waveform of `peaks` (0 to 1) across `r`: bars about the middle line, two points apart at the closest, `ink` of
/// each asked by how far along it is.
pub fn waveform(p: &mut Painter, r: Rect, peaks: &[f32], ink: impl Fn(f32) -> u32) {
    let n = ((r.w / 2.0) as usize).min(peaks.len());
    if n == 0 {
        return;
    }
    let (mid, step) = (r.y + r.h * 0.5, r.w / n as f32);
    let bar = (step * 0.7).max(1.0);
    for i in 0..n {
        let of = &peaks[i * peaks.len() / n..((i + 1) * peaks.len() / n).max(i * peaks.len() / n + 1)];
        let h = (of.iter().fold(0.0_f32, |a, &v| a.max(v)).min(1.0) * r.h * 0.48).max(0.75);
        p.rect(r.x + i as f32 * step, mid - h, bar, h * 2.0, bar * 0.5, ink(i as f32 / n as f32));
    }
}

/// The playhead: a bright line under a small head, with a breath of light to each side.
pub fn head(p: &mut Painter, x: f32, y: f32, h: f32) {
    p.glow(x - 3.0, y, 8.0, h, 0.0, 9.0, rgba(0xfff4_fa30));
    p.rect(x, y, 1.5, h, 0.0, HEAD);
    p.rect(x - 4.0, y, 9.5, 7.0, 3.0, HEAD);
}

/// A bar's number in a ruler, louder where a phrase of four starts.
pub fn ruled(p: &mut Painter, (x, y): (f32, f32), strong: bool, label: &str) {
    p.text(x, y, Style::new(10.0, Weight::Semibold, if strong { TEXT2 } else { TEXT3 }), label);
}

/// A flag on a ruler with its name, and a mark before it when it is a button too; `h` is how far down its staff
/// reaches.
pub fn flag(p: &mut Painter, (x, y): (f32, f32), h: f32, hue: u32, mark: Option<Icon>, label: &str) {
    let lead = if mark.is_some() { 12.0 } else { 0.0 };
    let w = p.text_width(CLIP_NAME, label).min(110.0) + 11.0 + lead;
    p.rect(x, y, 1.5, h, 0.0, hue);
    p.rect(x, y, w, CLIP_HEAD, R1, mix(INK2, hue, 0.4));
    p.rim(1.0, clear(hue, 0x90));
    if let Some(mark) = mark {
        icon(p, (x + 9.0, y + 7.5), 4.0, mark, TEXT);
    }
    p.text_in(x + 6.0 + lead, y + 11.0, w - 9.0 - lead, CLIP_NAME, label);
}

/// Where playing starts, on a ruler: a pink pin from `y`, `h` tall.
pub fn cursor(p: &mut Painter, x: f32, y: f32, h: f32) {
    p.rect(x - 1.0, y, 2.0, h, 0.0, SUGAR);
    p.rect(x - 4.0, y, 8.0, 5.0, 2.0, SUGAR);
}

/// A lane's own ground beside a song: a panel's shade over a soft line.
pub fn lane(p: &mut Painter, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, INK1);
    p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, clear(LINE, 0x90));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hues_walk_the_palette_and_mix_reaches_both_ends() {
        let all: std::collections::HashSet<u32> = (0..COLOURS.len() - 1).map(hue).collect();
        assert_eq!(all.len(), COLOURS.len() - 1, "every sprinkle is used before one comes again");
        assert_eq!(hue(0), hue(COLOURS.len() - 1));
        let (a, b) = (rgb(0x000000), rgb(0xffffff));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(name(60), "C4");
        assert!(black(61) && !black(64));
    }

    #[test]
    fn a_waveform_draws_no_more_bars_than_there_is_room_for() {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
        p.begin(1.0);
        let peaks = vec![0.5; 5000];
        waveform(&mut p, Rect::new(0.0, 0.0, 100.0, 40.0), &peaks, |_| HEAD);
        assert_eq!(p.quads().len(), 50);
        waveform(&mut p, Rect::new(0.0, 0.0, 1.0, 40.0), &peaks, |_| HEAD);
        waveform(&mut p, Rect::new(0.0, 0.0, 100.0, 40.0), &[], |_| HEAD);
        assert_eq!(p.quads().len(), 50);
    }
}
