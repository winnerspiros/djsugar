//! How the channel rack and the piano roll are drawn: a hue per channel, step pads with their velocity,
//! the keyboard strip, note blocks and the playhead's glow.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::COLOURS;

/// The roll's ground, rows in and out of the scale, and its sixteenth, beat and bar lines.
pub const GROUND: u32 = rgb(0x111114);
pub const ROW_IN: u32 = rgb(0x1a1a1f);
pub const ROW_OUT: u32 = rgb(0x141418);
pub const SIXTEENTH: u32 = rgb(0x1d1d22);
pub const BEAT: u32 = rgb(0x2b2b32);
pub const BAR: u32 = rgb(0x45454f);
/// Unlit pads, every other beat a shade apart, and the well a lit pad's velocity rises in.
const PAD: [u32; 2] = [rgb(0x26262c), rgb(0x1e1e23)];
const PAD_EDGE: u32 = rgb(0x34343c);
/// The playhead's line and the light around it.
pub const HEAD: u32 = rgb(0xfff3e0);
const WHITE_KEY: [u32; 2] = [rgb(0xe9e6e0), rgb(0xc9c5bd)];
const BLACK_KEY: [u32; 2] = [rgb(0x2a2a30), rgb(0x141417)];
const INK: u32 = rgb(0x121214);
pub const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// Channel `i`'s hue: the palette walked round, past the slot that means a kind's own.
pub fn hue(i: usize) -> u32 {
    rgb(COLOURS[1 + i % (COLOURS.len() - 1)])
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

pub fn black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

pub fn name(pitch: u8) -> String {
    format!("{}{}", NAMES[usize::from(pitch % 12)], i32::from(pitch / 12) - 1)
}

/// A step pad: unlit, a shade per beat; lit, its hue rising from the floor as high as its velocity.
pub fn pad(p: &mut Painter, b: Rect, vel: u8, hue: u32, beat: usize, now: bool) {
    let r = (b.w.min(b.h) * 0.18).clamp(3.0, 7.0);
    if now {
        p.glow(b.x - 2.0, b.y - 2.0, b.w + 4.0, b.h + 4.0, r + 2.0, 8.0, sugar_ui::rgba(0xfff3_e070));
    }
    let base = PAD[beat % 2];
    if vel == 0 {
        p.gradient(b.x, b.y, b.w, b.h, r, mix(base, HEAD, 0.04), base, 1.0, PAD_EDGE);
    } else {
        let u = f32::from(vel) / 127.0;
        p.rect(b.x, b.y, b.w, b.h, r, mix(hue, rgb(0x101012), 0.72));
        let h = ((b.h - 2.0) * u).max(r * 2.0);
        p.gradient(b.x + 1.0, b.y + b.h - 1.0 - h, b.w - 2.0, h, r - 1.0, mix(hue, HEAD, 0.25), hue, 0.0, 0);
        p.rect(b.x + 3.0, b.y + b.h - 1.0 - h + 1.5, b.w - 6.0, 1.5, 1.0, sugar_ui::rgba(0xffff_ff55));
    }
    if now {
        p.outlined(b.x, b.y, b.w, b.h, r, 0, 1.5, HEAD);
    }
}

/// A mute light that is also a solo ring: lit in the channel's hue while heard.
pub fn light(p: &mut Painter, cx: f32, cy: f32, hue: u32, on: bool, solo: bool) {
    if on {
        p.glow(cx - 9.0, cy - 9.0, 18.0, 18.0, 9.0, 6.0, (hue & 0x00ff_ffff) | 0x6000_0000);
        p.disc(cx, cy, 6.0, mix(hue, HEAD, 0.45), hue);
    } else {
        p.outlined(cx - 6.0, cy - 6.0, 12.0, 12.0, 6.0, rgb(0x101012), 1.5, PAD_EDGE);
    }
    if solo {
        p.outlined(cx - 11.0, cy - 11.0, 22.0, 22.0, 11.0, 0, 2.0, rgb(0x9be38f));
    }
}

/// A knob: its track and its value round from seven o'clock, the level in its middle.
pub fn knob(p: &mut Painter, cx: f32, cy: f32, rad: f32, u: f32, hue: u32, label: &str) {
    // Turns clockwise from twelve o'clock: from half past seven round to half past four.
    let (start, sweep, u) = (0.625, 0.75, u.clamp(0.0, 1.0));
    p.disc(cx, cy, rad - 3.0, rgb(0x2c2c33), rgb(0x1c1c21));
    p.arc(cx, cy, rad, 3.0, start, sweep, rgb(0x2e2e36));
    p.arc(cx, cy, rad, 3.0, start, sweep * u, hue);
    let a = (start + sweep * u) * std::f32::consts::TAU;
    let at = |d: f32| (cx + a.sin() * d, cy - a.cos() * d);
    p.line(at(rad - 10.0), at(rad - 5.0), 2.0, HEAD);
    let st = Style::new(8.0, Weight::Bold, rgb(0x8e8e93));
    let w = p.text_width(st, label);
    p.text(cx - w * 0.5, cy + rad + 9.0, st, label);
}

/// One row of the keyboard strip; a black key is shorter and sits over its white neighbours' seam.
pub fn key(p: &mut Painter, x: f32, y: f32, w: f32, h: f32, pitch: u8, lit: bool) {
    if black(pitch) {
        p.rect(x, y, w, h, 0.0, WHITE_KEY[1]);
        let c = if lit { [rgb(0x4a4a55), rgb(0x2a2a30)] } else { BLACK_KEY };
        p.gradient(x, y + 0.5, w * 0.62, h - 1.0, 2.0, c[0], c[1], 0.0, 0);
    } else {
        p.gradient(x, y, w, h, 0.0, WHITE_KEY[0], if lit { rgb(0xffe4bf) } else { WHITE_KEY[1] }, 0.0, 0);
        // The seam under each white key; deeper where a white key lies right below.
        let seam = if matches!(pitch % 12, 0 | 5) { rgb(0x8a857c) } else { rgb(0xb3aea5) };
        p.rect(x, y + h - 1.0, w, 1.0, 0.0, seam);
    }
    if pitch % 12 == 0 && h > 9.0 {
        let st = Style::new(9.0, Weight::Bold, rgb(0x55524c));
        let label = name(pitch);
        let tw = p.text_width(st, &label);
        p.text(x + w - tw - 4.0, y + h - 3.5, st, &label);
    }
}

/// A note block: a soft drop under it, its hue as strong as its velocity, named when there is room; a
/// chosen one is ringed and glows, a muted one is only its outline.
#[allow(clippy::too_many_arguments)]
pub fn note(p: &mut Painter, b: Rect, hue: u32, vel: u8, chance: u8, chosen: bool, muted: bool, pitch: u8) {
    let r = 3.0;
    if chosen {
        p.glow(b.x - 1.0, b.y - 1.0, b.w + 2.0, b.h + 2.0, r + 1.0, 8.0, (hue & 0x00ff_ffff) | 0x9000_0000);
    } else {
        p.glow(b.x, b.y + 1.5, b.w, b.h, r, 3.0, sugar_ui::rgba(0x0000_0090));
    }
    if muted {
        p.outlined(b.x, b.y, b.w, b.h, r, 0, 1.0, mix(hue, rgb(0x777777), 0.5));
        return;
    }
    let strength = (0.45 + 0.55 * f32::from(vel) / 127.0) * f32::from(chance.min(100)) / 100.0;
    let body = mix(rgb(0x1a1a1e), hue, strength);
    p.gradient(b.x, b.y, b.w, b.h, r, mix(body, HEAD, 0.18), body, 1.0, mix(hue, HEAD, if chosen { 0.8 } else { 0.1 }));
    // The velocity as a bar along the bottom edge.
    let vw = (b.w - 4.0) * f32::from(vel) / 127.0;
    if b.h > 8.0 && vw > 1.0 {
        p.rect(b.x + 2.0, b.y + b.h - 3.0, vw, 1.5, 0.75, sugar_ui::rgba(0xffff_ff60));
    }
    if b.w > 26.0 && b.h >= 11.0 {
        let st = Style::new(8.5, Weight::Bold, if strength > 0.55 { INK } else { HEAD });
        p.text_in(b.x + 4.0, b.y + b.h * 0.5 + 3.0, b.w - 6.0, st, &name(pitch));
    }
}

/// The playhead: a bright line with light falling off each side.
pub fn head(p: &mut Painter, x: f32, y: f32, h: f32) {
    p.glow(x - 5.0, y, 12.0, h, 0.0, 9.0, sugar_ui::rgba(0xfff3_e048));
    p.rect(x, y, 2.0, h, 1.0, HEAD);
    p.tri([(x - 5.0, y), (x + 7.0, y), (x + 1.0, y + 7.0)], 1.0, HEAD);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hues_walk_the_palette_and_mix_reaches_both_ends() {
        assert_ne!(hue(0), hue(1));
        assert_eq!(hue(0), hue(COLOURS.len() - 1));
        let (a, b) = (rgb(0x000000), rgb(0xffffff));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(name(60), "C4");
        assert!(black(61) && !black(64));
    }
}
