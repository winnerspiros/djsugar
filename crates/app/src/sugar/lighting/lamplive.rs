//! The lamps' live panel: pads that change the effect, palette and mood at once while the music plays,
//! strobe, flash and blackout that act only while held, the strobe rate, speed and intensity, and the
//! special-effect pads.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{COLOURS, LABEL, Lx, SOFT, TOUCH, fader};
use crate::lampshow::{BUILT, CUSTOM_MOST, Effect, Mood, Rate, SPEEDS};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use crate::theme;

/// The panel's own palette: deep plum, a magenta accent, and warm white for held pads.
const BACK: u32 = rgb(0x150d1c);
const PAD: u32 = rgb(0x2a1d36);
const PAD_LOW: u32 = rgb(0x1d1426);
const RIM: u32 = rgb(0x3d2b4d);
const HOT: u32 = rgb(0xff3dbb);
const HELD: u32 = rgb(0xfff2d8);
const INK: u32 = rgb(0x1a0614);
const GAP: f32 = 6.0;
/// The custom palettes the pads have room for.
const MINE: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pad {
    Open,
    Effect(u8),
    Palette(u8),
    NewPalette,
    /// A colour added to the custom palette shown.
    Swatch(u8),
    Mood(u8),
    /// The strobe's rate: a quarter, half or whole beat, then the free rates.
    Rate(u8),
    Speed(u8),
    Auto,
    Intensity,
    /// Held: strobe, a white flash, blackout.
    Strobe,
    Flash,
    Blackout,
}

fn colour_of(c: [f32; 3]) -> u32 {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u32);
    rgb((r << 16) | (g << 8) | b)
}

/// A pad in the panel's look: lit pads glow in their colour, held ones go warm white.
fn pad(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, colour: u32, t: Pad) {
    let down = s.pressed(Target::Light(Lx::Lamp(t)));
    if on || down {
        p.glow(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0, 10.0, 12.0, fade(colour, 0x70));
        let top = if down { HELD } else { colour };
        p.gradient(r.x, r.y, r.w, r.h, 10.0, top, fade(top, 0xc0), 1.0, top);
    } else {
        p.gradient(r.x, r.y, r.w, r.h, 10.0, PAD, PAD_LOW, 1.0, RIM);
        p.rect(r.x + 8.0, r.y + r.h - 5.0, r.w - 16.0, 2.0, 1.0, fade(colour, 0x90));
    }
    let ink = if on || down { INK } else { theme::TEXT };
    theme::centred(p, r, Style::new(13.0, Weight::Bold, ink), label);
    hit(s, r, Target::Light(Lx::Lamp(t)));
}

/// Lays `items` in a grid of `cols` over `r`, rows `h` high, and draws each as a pad.
fn grid(p: &mut Painter, s: &mut State, r: Rect, cols: usize, h: f32, items: &[(String, bool, u32, Pad)]) -> f32 {
    let w = (r.w - GAP * (cols - 1) as f32) / cols as f32;
    let mut bottom = r.y;
    for (k, (label, on, colour, t)) in items.iter().enumerate() {
        let b = Rect::new(r.x + (k % cols) as f32 * (w + GAP), r.y + (k / cols) as f32 * (h + GAP), w, h);
        pad(p, s, b, label, *on, *colour, *t);
        bottom = b.y + b.h;
    }
    bottom
}

/// The rows of a column `r` high, each at least a finger's height.
fn row_height(r: Rect, rows: usize) -> f32 {
    ((r.h - GAP * (rows - 1) as f32) / rows as f32).clamp(TOUCH, TOUCH * 1.6)
}

pub fn frame(p: &mut Painter, s: &mut State, r: Rect) {
    p.gradient(r.x, r.y, r.w, r.h, 0.0, BACK, rgb(0x0b0710), 0.0, 0);
    let inner = Rect::new(r.x + 10.0, r.y + 8.0, r.w - 20.0, r.h - 16.0);
    let (lw, mw) = (inner.w * 0.44, inner.w * 0.31);
    let left = Rect::new(inner.x, inner.y, lw - GAP, inner.h);
    let mid = Rect::new(inner.x + lw + GAP, inner.y, mw - GAP * 2.0, inner.h);
    let right = Rect::new(mid.x + mid.w + GAP * 2.0, inner.y, inner.x + inner.w - mid.x - mid.w - GAP * 2.0, inner.h);
    effects(p, s, left);
    looks(p, s, mid);
    hands(p, s, right);
}

/// The effects and auto, then the strobe rates and the speeds.
fn effects(p: &mut Painter, s: &mut State, r: Rect) {
    let show = s.lights.live.show.clone();
    let h = row_height(r, 6);
    let mut items: Vec<(String, bool, u32, Pad)> = Effect::ALL
        .iter()
        .enumerate()
        .map(|(k, e)| (e.name().to_string(), show.effect.same(*e), HOT, Pad::Effect(k as u8)))
        .collect();
    items.push(("AUTO".into(), show.auto, rgb(0x7cf0c0), Pad::Auto));
    let y = grid(p, s, r, 4, h, &items) + GAP;
    let rates: Vec<Rate> = Rate::STEPS.into_iter().chain(Rate::FREE.map(Rate::Hz)).collect();
    let rates: Vec<_> = rates
        .iter()
        .enumerate()
        .map(|(k, &rate)| (rate.name(), show.strobe == rate, rgb(0xffd24d), Pad::Rate(k as u8)))
        .collect();
    let y = grid(p, s, Rect::new(r.x, y, r.w, h), rates.len(), h, &rates) + GAP;
    let speeds: Vec<_> = SPEEDS
        .iter()
        .enumerate()
        .map(|(k, &v)| (format!("x{v}"), (show.speed - v).abs() < 0.01, rgb(0x6fb8ff), Pad::Speed(k as u8)))
        .collect();
    grid(p, s, Rect::new(r.x, y, r.w, h), speeds.len(), h, &speeds);
}

/// The palettes with a new one, then the moods, or the colours to build the custom palette shown.
fn looks(p: &mut Painter, s: &mut State, r: Rect) {
    let show = s.lights.live.show.clone();
    let h = row_height(r, 6);
    let shown = (BUILT.len() + show.custom.len().min(MINE)).min(show.palettes());
    let mut items: Vec<(String, bool, u32, Pad)> = (0..shown)
        .map(|i| {
            let c = show.colours(i);
            (show.palette_name(i), show.palette == i, colour_of(c[0]), Pad::Palette(i as u8))
        })
        .collect();
    if show.custom.len() < MINE {
        items.push(("NEW".into(), false, HOT, Pad::NewPalette));
    }
    let y = grid(p, s, r, 3, h, &items) + GAP;
    let below = Rect::new(r.x, y, r.w, h);
    if show.palette >= BUILT.len() {
        let colours: Vec<_> = COLOURS
            .iter()
            .enumerate()
            .map(|(k, &(hue, sat))| {
                (String::new(), false, colour_of(crate::lights::hue(hue, sat, 1.0)), Pad::Swatch(k as u8))
            })
            .collect();
        let swatches = grid(p, s, below, 4, h, &colours);
        let mine = show.colours(show.palette).len();
        p.text_in(r.x, swatches + 16.0, r.w, SOFT, &format!("TAP COLOURS TO BUILD IT, {mine} OF {CUSTOM_MOST}"));
        return;
    }
    let moods: Vec<_> = Mood::ALL
        .iter()
        .enumerate()
        .map(|(k, m)| (m.name().to_string(), show.mood == *m, rgb(0xffa040), Pad::Mood(k as u8)))
        .collect();
    let bottom = grid(p, s, below, 3, h, &moods);
    let now = s.lights.live.mood(&s.lights.music);
    if show.mood == Mood::Auto && bottom + 18.0 < r.y + r.h {
        p.text_in(r.x, bottom + 16.0, r.w, SOFT, &format!("AUTO READS {}", now.name()));
    }
}

/// The held pads, the intensity, and the strip kept for the special effects.
fn hands(p: &mut Painter, s: &mut State, r: Rect) {
    let h = row_height(r, 6);
    let held = s.lights.live.held;
    let mut y = r.y;
    for (label, on, colour, t) in [
        ("STROBE", held.strobe, HELD, Pad::Strobe),
        ("FLASH", held.flash, HELD, Pad::Flash),
        ("BLACKOUT", held.blackout, rgb(0xff4d5a), Pad::Blackout),
    ] {
        pad(p, s, Rect::new(r.x, y, r.w, h), label, on, colour, t);
        y += h + GAP;
    }
    if s.lights.strobe_held_back() {
        let small = Style { colour: rgb(0xffd24d), ..Style::new(11.0, Weight::Regular, 0) };
        p.text_in(r.x + 8.0, r.y + h - 6.0, r.w - 16.0, small, "fast strobe needs Wi-Fi");
    }
    let intensity = s.lights.live.show.intensity;
    fader(p, s, Rect::new(r.x, y, r.w, h), "INTENSITY", intensity, true, Lx::Lamp(Pad::Intensity));
    y += h + GAP;
    fx_strip(p, s, Rect::new(r.x, y, r.w, (r.y + r.h - y).max(0.0)));
}

/// The special-effect pads in the room left, or a quiet strip until a device is added.
fn fx_strip(p: &mut Painter, s: &mut State, r: Rect) {
    if r.h < TOUCH {
        return;
    }
    if s.lights.sfx.shown() {
        super::sfx::row(p, s, r);
        return;
    }
    p.outlined(r.x, r.y, r.w, r.h, 10.0, fade(PAD_LOW, 0x80), 1.0, RIM);
    theme::centred(p, r, Style { colour: fade(theme::TEXT, 0x50), ..LABEL }, "SPECIAL FX");
}

impl State {
    /// A pad of the lamps' panel pressed.
    pub(crate) fn lamp_pad(&mut self, t: Pad, x: f32, y: f32) {
        let l = &mut self.lights;
        match t {
            Pad::Open => (l.lamp_live, l.console) = (true, false),
            Pad::Effect(n) => {
                let strobe = l.live.show.strobe;
                l.set_show(|show| {
                    show.effect = match Effect::ALL[usize::from(n) % Effect::ALL.len()] {
                        Effect::Strobe(_) => Effect::Strobe(strobe),
                        e => e,
                    };
                });
            }
            Pad::Palette(n) => l.set_show(|show| show.palette = usize::from(n).min(show.palettes() - 1)),
            Pad::NewPalette => l.set_show(|show| {
                show.custom.push(Vec::new());
                show.palette = show.palettes() - 1;
            }),
            Pad::Swatch(k) => l.set_show(|show| {
                let (hue, sat) = COLOURS[usize::from(k) % COLOURS.len()];
                if let Some(mine) = show.palette.checked_sub(BUILT.len()).and_then(|i| show.custom.get_mut(i)) {
                    if mine.len() >= CUSTOM_MOST {
                        mine.clear();
                    }
                    mine.push(crate::lights::hue(hue, sat, 1.0));
                }
            }),
            Pad::Mood(n) => l.set_show(|show| show.mood = Mood::ALL[usize::from(n) % Mood::ALL.len()]),
            Pad::Rate(n) => l.set_show(|show| {
                let n = usize::from(n);
                show.strobe = if n < 3 { Rate::STEPS[n] } else { Rate::Hz(Rate::FREE[(n - 3) % 3]) };
                if let Effect::Strobe(_) = show.effect {
                    show.effect = Effect::Strobe(show.strobe);
                }
            }),
            Pad::Speed(n) => l.set_show(|show| show.speed = SPEEDS[usize::from(n) % SPEEDS.len()]),
            Pad::Auto => l.set_show(|show| show.auto = !show.auto),
            Pad::Intensity => self.light_at(Lx::Lamp(t), x, y, (0.0, 0.0)),
            Pad::Strobe => l.live.held.strobe = true,
            Pad::Flash => l.live.held.flash = true,
            Pad::Blackout => l.live.held.blackout = true,
        }
    }

    /// A finger lifted from a held pad lets it go.
    pub(crate) fn lamp_pad_release(&mut self, t: Pad) {
        let held = &mut self.lights.live.held;
        match t {
            Pad::Strobe => held.strobe = false,
            Pad::Flash => held.flash = false,
            Pad::Blackout => held.blackout = false,
            _ => {}
        }
    }
}
