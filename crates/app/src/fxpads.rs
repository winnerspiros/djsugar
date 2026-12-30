//! A deck's FX pads: each of the eight boxes holds one effect of the rack, drawn as its name, a small icon of
//! what it does and its colour, washed in that colour and pulsing on the beat while it plays.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use sugar_engine::DECKS;

use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use crate::theme::{BORDER, DIM, TEXT};

/// How long a box's spring takes to settle after it is switched, in seconds.
pub const SETTLE: f32 = 0.45;

/// The effects the boxes start with, as the engine numbers them: Echo, Reverb, Filter, Flanger, Phaser, Gate,
/// Roll and Brake.
pub const DEFAULT: [u8; 8] = [1, 2, 3, 4, 6, 7, 8, 10];

/// What an effect does, for its icon and colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Echo,
    Space,
    Filter,
    Sweep,
    Gate,
    Roll,
    Stop,
    Crush,
    Other,
}

fn family(k: u8) -> Family {
    match k {
        1 | 9 | 12 | 18 | 22 => Family::Echo,
        2 | 16 | 35 => Family::Space,
        3 | 15 | 34 | 40 => Family::Filter,
        4 | 6 | 14 | 19 | 20 | 25 => Family::Sweep,
        7 | 33 => Family::Gate,
        8 | 17 | 23 => Family::Roll,
        10 | 24 | 36 => Family::Stop,
        5 | 11 | 13 => Family::Crush,
        _ => Family::Other,
    }
}

/// The colour an effect's box takes.
pub fn colour(k: u8) -> u32 {
    match family(k) {
        Family::Echo => rgb(0xff9f0a),
        Family::Space => rgb(0x64d2ff),
        Family::Filter => rgb(0x30d158),
        Family::Sweep => rgb(0xbf5af2),
        Family::Gate => rgb(0xff375f),
        Family::Roll => rgb(0xff6ac1),
        Family::Stop => rgb(0xff6b3d),
        Family::Crush => rgb(0xffd60a),
        Family::Other => rgb(0x8e8eff),
    }
}

/// A damped spring from `from` to `to`, `t` seconds after it was let go: it overshoots a little and settles.
pub fn spring(t: f32, from: f32, to: f32) -> f32 {
    if t >= SETTLE {
        return to;
    }
    let (w, z) = (22.0, 14.0);
    to + (from - to) * (-z * t).exp() * (w * t).cos()
}

/// Where deck `d` is within its beat, 0 on the beat to 1 just before the next; 0 with no beat grid.
fn beat_phase(s: &State, d: usize) -> f32 {
    let Some((g, b)) = s.decks[d].beat() else { return 0.0 };
    let at = s.telemetry.decks[d].position;
    if b <= 0.0 { 0.0 } else { (((at - g.first_beat) / b).rem_euclid(1.0)) as f32 }
}

/// Draws deck `d`'s FX box `i` in `b`, rounded by `radius`, and takes touches on it.
pub fn pad(p: &mut Painter, s: &mut State, b: Rect, d: usize, i: usize, radius: f32) {
    let k = s.fx_pads[d][i];
    let t = Target::Pad(d, i);
    let on = s.decks[d].echo == Some(i);
    let down = s.pressed(t);
    let c = colour(k);
    let since = s.fx_pad_at[d][i].map_or(SETTLE, |a| crate::clock::elapsed(a).as_secs_f32());
    let (to, from) = if on { (1.0, 0.0) } else { (0.0, 1.0) };
    let lit = spring(since, from, to).clamp(-0.2, 1.2);
    // A press sinks the box a touch; switching it pops it out and back.
    let pop = if since < SETTLE { 0.05 * (-14.0 * since).exp() * (22.0 * since).sin() } else { 0.0 };
    let squeeze = if down { 0.035 } else { 0.0 } - pop;
    let (sx, sy) = (b.w * squeeze * 0.5, b.h * squeeze * 0.5);
    let r = Rect::new(b.x + sx, b.y + sy, b.w - 2.0 * sx, b.h - 2.0 * sy);
    let pulse = if on { (1.0 - beat_phase(s, d)).powi(3) } else { 0.0 };
    let wash = (lit.max(0.0) * (0.55 + 0.45 * pulse)).min(1.0);
    if wash > 0.05 {
        p.glow(r.x, r.y, r.w, r.h, radius, radius * 1.4, fade(c, (wash * 120.0) as u32));
    }
    let a = |base: f32, gain: f32| (base + gain * wash).clamp(0.0, 255.0) as u32;
    p.gradient(
        r.x,
        r.y,
        r.w,
        r.h,
        radius,
        fade(c, a(26.0, 150.0)),
        fade(c, a(10.0, 70.0)),
        1.0,
        if on { fade(c, a(120.0, 120.0)) } else { fade(BORDER, 0xe0) },
    );
    // The glass's lit upper edge.
    p.rect(r.x + radius * 0.6, r.y + 1.5, r.w - radius * 1.2, 1.0, 0.5, fade(TEXT, a(26.0, 40.0)));
    let ink = if on { TEXT } else { DIM };
    let name = djsugar_engine::effect_name(f64::from(k));
    // Sized and laid out by the box at rest, so a press or a pop never switches its icon and name between layouts.
    let px = (b.h * 0.17).clamp(8.0, 13.0).min(b.w * 0.16);
    let st = Style::new(px, Weight::Bold, ink);
    let pad_in = (b.h * 0.1).clamp(4.0, 9.0);
    let room = b.h > px * 4.2;
    let z = if room { (r.h - px * 2.0 - pad_in * 3.0).min(r.w * 0.5).max(px) } else { px * 1.3 };
    let icon_ink = if on { c } else { fade(c, 0xb0) };
    if room {
        icon(p, (r.x + r.w * 0.5, r.y + pad_in + z * 0.5 + 2.0), z, k, icon_ink, pulse);
        let tw = p.text_width(st, name).min(r.w - 2.0 * pad_in);
        p.text_in(r.x + (r.w - tw) * 0.5, r.y + r.h - pad_in - px * 0.25, r.w - 2.0 * pad_in, st, name);
    } else {
        icon(p, (r.x + pad_in + z * 0.5, r.y + r.h * 0.5), z, k, icon_ink, pulse);
        p.text_in(r.x + pad_in * 2.0 + z, r.y + r.h * 0.5 + px * 0.36, r.w - pad_in * 3.0 - z, st, name);
    }
    // The playing effect's amount, as a line filling along the bottom.
    if on {
        let amount = s.fx[d].0[0].2.clamp(0.0, 1.0);
        let w = (r.w - radius * 2.0) * amount.max(0.04);
        p.rect(r.x + radius, r.y + r.h - 3.5, r.w - radius * 2.0, 2.0, 1.0, fade(c, 0x40));
        p.rect(r.x + radius, r.y + r.h - 3.5, w, 2.0, 1.0, c);
    }
    let num = Style::new((px * 0.75).max(7.0), Weight::Regular, fade(TEXT, if on { 0xb0 } else { 0x50 }));
    p.text(r.x + r.w - pad_in - px * 0.6, r.y + pad_in + px * 0.6, num, &format!("{}", i + 1));
    hit(s, b, t);
    xy(p, s, b, t, c, radius);
}

/// Over a deck's FX box or sample pad: while it slides, the point it holds and its two values; at rest, for a
/// finger, a small mark that puts them back when they are away from where they start.
pub fn xy(p: &mut Painter, s: &mut State, b: Rect, t: Target, tint: u32, radius: f32) {
    let (Target::Pad(d, i), Some(x)) = (t, s.xy_pad(t)) else { return };
    if let Some((a, v)) = s.xy_showing(t) {
        p.rect(b.x, b.y, b.w, b.h, radius, fade(crate::theme::WELL, 0xc8));
        let inset = (b.h * 0.12).clamp(3.0, 8.0);
        let (cx, cy) = (b.x + inset + a * (b.w - 2.0 * inset), b.y + inset + (1.0 - v) * (b.h - 2.0 * inset));
        p.rect(b.x + inset, cy, b.w - 2.0 * inset, 1.0, 0.0, fade(tint, 0x50));
        p.rect(cx, b.y + inset, 1.0, b.h - 2.0 * inset, 0.0, fade(tint, 0x50));
        p.disc(cx, cy, (b.h * 0.07).clamp(3.0, 6.0), tint, fade(tint, 0x80));
        let px = (b.h * 0.16).clamp(7.0, 11.0).min(b.w * 0.13);
        let st = Style::new(px, Weight::Bold, TEXT);
        let [across, up] = s.xy_labels(x);
        p.text_in(b.x + inset, b.y + inset + px, b.w - 2.0 * inset, st, &up);
        p.text_in(b.x + inset, b.y + b.h - inset, b.w - 2.0 * inset, st, &across);
        return;
    }
    if !(s.xy_fingered() && s.xy_moved(x)) {
        return;
    }
    // Small and in the corner, kept clear of where a finger taps the pad.
    let z = (b.h * 0.26).clamp(14.0, 22.0).min(b.w * 0.3);
    let m = Rect::new(b.x + 2.0, b.y + 2.0, z, z);
    let (cx, cy) = (m.x + z * 0.5, m.y + z * 0.5);
    p.disc(cx, cy, z * 0.42, fade(crate::theme::WELL, 0xe0), fade(crate::theme::WELL, 0xe0));
    p.arc(cx, cy, z * 0.22, 1.4, 0.15, 0.75, fade(TEXT, 0xc0));
    p.rect(cx + z * 0.12, cy - z * 0.3, z * 0.16, 1.4, 0.5, fade(TEXT, 0xc0));
    hit(s, m, Target::PadReset(d, i));
}

/// An effect's icon in a square of side `z` about `c`, drawn from lines and rings; `beat` swells it on the beat.
fn icon(p: &mut Painter, (cx, cy): (f32, f32), z: f32, k: u8, ink: u32, beat: f32) {
    let h = z * 0.5;
    let w = (z * 0.09).max(1.4);
    match family(k) {
        Family::Echo => {
            for j in 0..4 {
                let f = j as f32;
                let tall = z * (0.9 - f * 0.2);
                let x = cx - h * 0.75 + f * h * 0.5;
                p.rect(x - w * 0.6, cy - tall * 0.5, w * 1.2, tall, w * 0.6, fade(ink, 0xff - j * 0x30));
            }
        }
        Family::Space => {
            for j in 0..3 {
                let f = j as f32;
                let r = h * (0.35 + f * 0.3) * (1.0 + beat * 0.08);
                p.arc(cx, cy, r, w, 0.875, 0.25, fade(ink, 0xff - j as u32 * 0x40));
                p.arc(cx, cy, r, w, 0.375, 0.25, fade(ink, 0xff - j as u32 * 0x40));
            }
            p.disc(cx, cy, w * 1.2, ink, ink);
        }
        Family::Filter => {
            let pts = [(-1.0, -0.2), (0.1, -0.2), (0.35, -0.45), (0.55, 0.1), (1.0, 0.75)];
            for q in pts.windows(2) {
                p.line((cx + q[0].0 * h, cy + q[0].1 * h), (cx + q[1].0 * h, cy + q[1].1 * h), w, ink);
            }
        }
        Family::Sweep => {
            let n = 14;
            for j in 0..n {
                let (a, b) = (j as f32 / n as f32, (j + 1) as f32 / n as f32);
                let y = |t: f32| cy - (t * std::f32::consts::TAU * 1.5).sin() * h * 0.55 * (1.0 - t * 0.4);
                p.line((cx - h + a * z, y(a)), (cx - h + b * z, y(b)), w, ink);
            }
        }
        Family::Gate => {
            for j in 0..3 {
                let x = cx - h + j as f32 * z / 3.0 + z * 0.04;
                p.rect(x, cy - h * 0.55, z / 3.0 - z * 0.12, h * 1.1, w * 0.8, ink);
            }
        }
        Family::Roll => {
            p.arc(cx, cy, h * 0.7, w, 0.1, 0.78, ink);
            let (ax, ay) = (cx + h * 0.42, cy - h * 0.58);
            p.tri(
                [(ax - h * 0.3, ay - h * 0.2), (ax + h * 0.12, ay - h * 0.02), (ax - h * 0.2, ay + h * 0.32)],
                0.5,
                ink,
            );
        }
        Family::Stop => {
            p.line((cx - h, cy - h * 0.5), (cx, cy - h * 0.35), w, ink);
            p.line((cx, cy - h * 0.35), (cx + h * 0.55, cy + h * 0.1), w, ink);
            p.line((cx + h * 0.55, cy + h * 0.1), (cx + h * 0.8, cy + h * 0.65), w, ink);
            p.rect(cx - h, cy + h * 0.6, z, w * 0.8, w * 0.4, fade(ink, 0x70));
        }
        Family::Crush => {
            for j in 0..5 {
                let f = j as f32;
                let x = cx - h + f * z / 5.0;
                let y = cy + h * 0.6 - f * h * 0.3;
                p.rect(x, y, z / 5.0 + 0.5, w, 0.0, ink);
                p.rect(x, y, w, h * 0.3 + w, 0.0, ink);
            }
        }
        Family::Other => p.disc(cx, cy, h * 0.45 * (1.0 + beat * 0.15), ink, fade(ink, 0x40)),
    }
}

/// The boxes' effects as written to their file, one deck a line.
pub fn text(pads: &[[u8; 8]; DECKS]) -> String {
    pads.iter().map(|row| row.map(|k| k.to_string()).join(" ") + "\n").collect()
}

/// The boxes' effects as written by [`text`]: a line or effect that is not there, or is no effect, keeps its
/// default.
pub fn parse(text: &str) -> [[u8; 8]; DECKS] {
    let mut pads = [DEFAULT; DECKS];
    for (row, line) in pads.iter_mut().zip(text.lines()) {
        for (k, v) in row.iter_mut().zip(line.split_whitespace()) {
            if let Ok(n) = v.parse::<u8>()
                && !djsugar_engine::effect_name(f64::from(n)).is_empty()
            {
                *k = n;
            }
        }
    }
    pads
}

/// The boxes' effects as last kept, or the defaults.
pub fn load() -> [[u8; 8]; DECKS] {
    let kept = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("fx_pads.txt")).ok());
    kept.map_or([DEFAULT; DECKS], |t| parse(&t))
}

/// Keeps the boxes' effects for the next start.
pub fn save(pads: &[[u8; 8]; DECKS]) {
    let Some(d) = crate::store::dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("fx_pads.txt"), text(pads));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boxes_effects_are_kept_and_read_back() {
        let mut pads = [DEFAULT; DECKS];
        pads[0][3] = 35;
        pads[1][7] = 24;
        assert_eq!(parse(&text(&pads)), pads);
        assert_eq!(parse("1 2 x 250\n")[0], [1, 2, 3, 4, 6, 7, 8, 10], "what is no effect keeps its default");
    }

    #[test]
    fn every_default_is_an_effect_of_the_rack_with_its_own_icon() {
        for k in DEFAULT {
            assert!(!djsugar_engine::effect_name(f64::from(k)).is_empty(), "{k}");
            assert_ne!(family(k), Family::Other, "{k}");
        }
    }

    #[test]
    fn the_spring_overshoots_and_settles() {
        let peak = (1..45).map(|i| spring(i as f32 * 0.01, 0.0, 1.0)).fold(0.0, f32::max);
        assert!(peak > 1.0 && peak < 1.25, "{peak}");
        assert_eq!(spring(SETTLE, 0.0, 1.0), 1.0);
    }
}
