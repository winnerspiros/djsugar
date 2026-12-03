//! What the player is made of: colours worked from a cover, panes of tinted glass with a lit rim, and the marks
//! on its buttons, each drawn from lines, rings and wedges.

use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use crate::sugar::fade;

pub const WHITE: u32 = rgb(0xffffff);
pub const BLACK: u32 = rgb(0x000000);
pub const TEXT: u32 = rgb(0xf4f4f7);
pub const SOFT: u32 = rgb(0xb9b9c4);
pub const FAINT: u32 = rgb(0x7d7d8a);
/// What the page sinks into under a cover's colours.
pub const NIGHT: u32 = rgb(0x08080b);

fn parts(c: u32) -> [f32; 3] {
    [(c & 0xff) as f32, ((c >> 8) & 0xff) as f32, ((c >> 16) & 0xff) as f32]
}

fn whole(c: [f32; 3], alpha: u32) -> u32 {
    let ch = |v: f32| v.clamp(0.0, 255.0) as u32;
    ch(c[0]) | ch(c[1]) << 8 | ch(c[2]) << 16 | alpha & 0xff00_0000
}

/// `a` a share `k` of the way to `b`, keeping `a`'s own strength.
pub fn mix(a: u32, b: u32, k: f32) -> u32 {
    let (x, y) = (parts(a), parts(b));
    whole(std::array::from_fn(|n| x[n] + (y[n] - x[n]) * k), a)
}

/// `c` at a share `k` of the strength it has.
pub fn dim(c: u32, k: f32) -> u32 {
    fade(c, ((c >> 24) as f32 * k.clamp(0.0, 1.0)) as u32)
}

/// The colours a page takes from a cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The cover's strongest colour, bright enough to read as one.
    pub glow: u32,
    /// The same held down, for glass and the page's upper reaches.
    pub deep: u32,
    /// The colour of the cover's foot, where a full-width cover runs out into the page.
    pub foot: u32,
    /// A mark's colour on the dark: the glow lifted toward white.
    pub lit: u32,
}

impl Default for Palette {
    fn default() -> Self {
        Self::of(rgb(0x7a5cff), rgb(0x30245e))
    }
}

impl Palette {
    /// For a song with no cover, from the one colour it goes by.
    pub fn tinted(c: u32) -> Self {
        Self::of(c, c)
    }

    fn of(glow: u32, foot: u32) -> Self {
        Self { glow, deep: mix(glow, BLACK, 0.62), foot: mix(foot, BLACK, 0.55), lit: mix(glow, WHITE, 0.55) }
    }

    /// From a square picture's pixels. Vivid pixels count for more, so a bright figure on grey still colours the
    /// page; the result is brought up to a colour that reads as one however dark the cover.
    pub fn from_pixels(rgba: &[u8], side: usize) -> Self {
        let weigh = |rows: std::ops::Range<usize>| {
            let (mut sum, mut weight) = ([0f32; 3], 0f32);
            for px in rgba[rows.start * side * 4..rows.end * side * 4].as_chunks::<4>().0 {
                let c = [f32::from(px[0]), f32::from(px[1]), f32::from(px[2])];
                let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
                let w = 0.05 + (hi - lo) / 255.0;
                for k in 0..3 {
                    sum[k] += c[k] * w;
                }
                weight += w;
            }
            sum.map(|v| v / weight.max(1e-3))
        };
        if side == 0 || rgba.len() < side * side * 4 {
            return Self::default();
        }
        let bright = |c: [f32; 3], to: f32| {
            let hi = c[0].max(c[1]).max(c[2]).max(1.0);
            let k = (to / hi).min(3.0);
            whole(c.map(|v| v * k), WHITE)
        };
        Self::of(bright(weigh(0..side), 205.0), bright(weigh(side - (side / 4).max(1)..side), 150.0))
    }

    /// Partway to another palette, as one song's colours give way to the next's.
    pub fn toward(self, o: Self, k: f32) -> Self {
        Self {
            glow: mix(self.glow, o.glow, k),
            deep: mix(self.deep, o.deep, k),
            foot: mix(self.foot, o.foot, k),
            lit: mix(self.lit, o.lit, k),
        }
    }
}

/// A colour for a name, the same every time, for a song or an artist with no picture.
pub fn named(name: &str) -> u32 {
    let h = name.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    let hue = (h % 360) as f32 / 60.0;
    let x = 1.0 - (hue % 2.0 - 1.0).abs();
    let (r, g, b) = match hue as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    whole([70.0 + r * 150.0, 70.0 + g * 150.0, 70.0 + b * 150.0], WHITE)
}

/// A pane of glass: its shadow on what lies under it, a body the colour of `tint` that lets a little through,
/// lighter toward the top, and a rim that catches the light. `k` is how much of it is there.
pub fn pane(p: &mut Painter, r: Rect, radius: f32, tint: u32, k: f32) {
    p.glass(r.x, r.y, r.w, r.h, radius, fade(mix(tint, rgb(0x101014), 0.6), 0x8c), fade(BLACK, 0x66), k);
}

/// A bubble of clear glass, and those that have run into it.
pub fn bubble(p: &mut Painter, (x, y): (f32, f32), r: f32, tint: u32, with: [Option<((f32, f32), f32)>; 2]) {
    p.bead(x, y, r, fade(tint, 0x12), fade(BLACK, 0x30));
    for ((ox, oy), or) in with.into_iter().flatten() {
        p.drop(ox, oy, or, (r + or) * super::liquid::JOIN);
    }
}

/// A thinner pane with nothing under it to shade: a chip, a button, a row lit up.
pub fn film(p: &mut Painter, r: Rect, radius: f32, strength: u32, k: f32) {
    p.gradient(
        r.x,
        r.y,
        r.w,
        r.h,
        radius,
        dim(fade(WHITE, strength + strength / 2), k),
        dim(fade(WHITE, strength), k),
        1.0,
        dim(fade(WHITE, (strength * 2).min(0x70)), k),
    );
}

/// `r` scaled about its middle.
pub fn scaled(r: Rect, k: f32) -> Rect {
    Rect::new(r.x + r.w * (1.0 - k) * 0.5, r.y + r.h * (1.0 - k) * 0.5, r.w * k, r.h * k)
}

/// A filled triangle, as thin rows from its top corner to its lowest.
pub fn tri(p: &mut Painter, mut c: [(f32, f32); 3], colour: u32) {
    c.sort_by(|a, b| a.1.total_cmp(&b.1));
    let across = |a: (f32, f32), b: (f32, f32), y: f32| {
        if (b.1 - a.1).abs() < 1e-3 { b.0 } else { a.0 + (b.0 - a.0) * ((y - a.1) / (b.1 - a.1)).clamp(0.0, 1.0) }
    };
    let step = 0.5;
    let mut y = c[0].1;
    while y < c[2].1 {
        let long = across(c[0], c[2], y);
        let short = if y < c[1].1 { across(c[0], c[1], y) } else { across(c[1], c[2], y) };
        let (x0, x1) = (long.min(short), long.max(short));
        p.rect(x0, y - 0.25, (x1 - x0).max(0.5), step + 0.5, 0.0, colour);
        y += step;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Play,
    Pause,
    Next,
    Prev,
    Shuffle,
    Repeat,
    RepeatOne,
    Heart,
    HeartFull,
    Queue,
    Down,
    Back,
    More,
    Home,
    Search,
    Library,
    Clock,
    Close,
    Wave,
    Note,
    Plus,
}

/// A button's mark, `u` from its middle to its edge.
pub fn mark(p: &mut Painter, m: Mark, (cx, cy): (f32, f32), u: f32, c: u32) {
    let w = (u * 0.19).max(1.5);
    let at = |x: f32, y: f32| (cx + x * u, cy + y * u);
    match m {
        Mark::Play => tri(p, [at(-0.62, -0.9), at(-0.62, 0.9), at(0.92, 0.0)], c),
        Mark::Pause => {
            for x in [-0.62, 0.2] {
                p.rect(cx + x * u, cy - u * 0.85, u * 0.42, u * 1.7, u * 0.14, c);
            }
        }
        Mark::Next | Mark::Prev => {
            let d = if m == Mark::Next { 1.0 } else { -1.0 };
            tri(p, [at(-0.95 * d, -0.75), at(-0.95 * d, 0.75), at(0.05 * d, 0.0)], c);
            tri(p, [at(-0.1 * d, -0.75), at(-0.1 * d, 0.75), at(0.8 * d, 0.0)], c);
            p.rect(cx + (if d > 0.0 { 0.72 } else { -0.94 }) * u, cy - u * 0.75, u * 0.22, u * 1.5, u * 0.08, c);
        }
        Mark::Shuffle => {
            for d in [1.0, -1.0] {
                p.line(at(-0.9, -0.55 * d), at(-0.45, -0.55 * d), w, c);
                p.line(at(-0.45, -0.55 * d), at(0.35, 0.55 * d), w, c);
                p.line(at(0.35, 0.55 * d), at(0.7, 0.55 * d), w, c);
                tri(p, [at(0.55, 0.55 * d - 0.36), at(0.55, 0.55 * d + 0.36), at(1.0, 0.55 * d)], c);
            }
        }
        Mark::Repeat | Mark::RepeatOne => {
            for d in [1.0, -1.0] {
                p.line(at(-0.55 * d, -0.6 * d), at(0.5 * d, -0.6 * d), w, c);
                p.arc(cx - 0.55 * d * u, cy, u * 0.6 + w * 0.5, w, if d > 0.0 { 0.5 } else { 0.0 }, 0.5, c);
                tri(p, [at(0.4 * d, -0.6 * d - 0.36), at(0.4 * d, -0.6 * d + 0.36), at(0.85 * d, -0.6 * d)], c);
            }
            if m == Mark::RepeatOne {
                p.line(at(0.0, -0.3), at(0.0, 0.32), w, c);
                p.line(at(-0.2, -0.12), at(0.0, -0.3), w, c);
            }
        }
        Mark::Heart | Mark::HeartFull => {
            let r = u * 0.5;
            let (ly, off) = (cy - u * 0.28, r * 0.95);
            let tip = (cx, ly + r * 0.707 + (off + r * 0.707));
            if m == Mark::HeartFull {
                for d in [-1.0, 1.0] {
                    p.rect(cx + d * off - r, ly - r, r * 2.0, r * 2.0, r, c);
                }
                p.rect(cx - r * 0.7, ly, r * 1.4, r * 0.8, 0.0, c);
                let reach = off + r * 0.707;
                tri(p, [(cx - reach, ly + r * 0.7), (cx + reach, ly + r * 0.7), tip], c);
            } else {
                let t = w * 0.9;
                p.arc(cx - off, ly, r, t, 0.625, 0.5, c);
                p.arc(cx + off, ly, r, t, 0.875, 0.5, c);
                let reach = off + (r - t * 0.5) * 0.707;
                let y = ly + (r - t * 0.5) * 0.707;
                p.line((cx - reach, y), (tip.0, tip.1 - t * 0.6), t, c);
                p.line((cx + reach, y), (tip.0, tip.1 - t * 0.6), t, c);
            }
        }
        Mark::Queue => {
            for (n, y) in [-0.6, 0.0, 0.6].into_iter().enumerate() {
                p.line(at(-0.85, y), at(if n == 2 { 0.1 } else { 0.85 }, y), w, c);
            }
            tri(p, [at(0.4, 0.3), at(0.4, 0.95), at(0.95, 0.62)], c);
        }
        Mark::Down => {
            p.line(at(-0.7, -0.3), at(0.0, 0.4), w, c);
            p.line(at(0.7, -0.3), at(0.0, 0.4), w, c);
        }
        Mark::More => {
            for n in [-0.7, 0.0, 0.7] {
                p.rect(cx + u * n - w * 0.8, cy - w * 0.8, w * 1.6, w * 1.6, w * 0.8, c);
            }
        }
        Mark::Back => {
            p.line(at(0.3, -0.7), at(-0.4, 0.0), w, c);
            p.line(at(0.3, 0.7), at(-0.4, 0.0), w, c);
        }
        Mark::Home => {
            p.line(at(-0.95, -0.05), at(0.0, -0.9), w, c);
            p.line(at(0.95, -0.05), at(0.0, -0.9), w, c);
            p.outlined(cx - u * 0.66, cy - u * 0.2, u * 1.32, u * 1.1, u * 0.16, 0, w, c);
            p.rect(cx - u * 0.17, cy + u * 0.3, u * 0.34, u * 0.6, u * 0.1, c);
        }
        Mark::Search => {
            p.arc(cx - u * 0.15, cy - u * 0.15, u * 0.68, w, 0.0, 1.0, c);
            p.line(at(0.36, 0.36), at(0.9, 0.9), w * 1.15, c);
        }
        Mark::Library => {
            for x in [-0.8, -0.3] {
                p.line(at(x, -0.8), at(x, 0.8), w, c);
            }
            p.line(at(0.2, -0.75), at(0.8, 0.8), w, c);
        }
        Mark::Clock => {
            p.arc(cx, cy, u * 0.9, w, 0.0, 1.0, c);
            p.line(at(0.0, -0.5), at(0.0, 0.0), w, c);
            p.line(at(0.0, 0.0), at(0.38, 0.22), w, c);
        }
        Mark::Close => {
            p.line(at(-0.6, -0.6), at(0.6, 0.6), w, c);
            p.line(at(0.6, -0.6), at(-0.6, 0.6), w, c);
        }
        Mark::Wave => {
            for (n, h) in [0.35, 0.8, 0.5, 0.95, 0.4].into_iter().enumerate() {
                let x = (n as f32 - 2.0) * 0.42;
                p.line(at(x, -h), at(x, h), w * 0.9, c);
            }
        }
        Mark::Plus => {
            p.rect(cx - u * 0.8, cy - w * 0.5, u * 1.6, w, w * 0.5, c);
            p.rect(cx - w * 0.5, cy - u * 0.8, w, u * 1.6, w * 0.5, c);
        }
        Mark::Note => {
            // Two notes beamed.
            let stem = (w * 0.9).max(1.0);
            let head = (u * 0.42, u * 0.32);
            for x in [-0.55f32, 0.55] {
                let (hx, hy) = (cx + u * x, cy + u * 0.68);
                p.rect(hx - head.0, hy - head.1, head.0 * 2.0, head.1 * 2.0, head.1, c);
                let sx = hx + head.0 - stem;
                p.rect(sx, cy - u * 0.55, stem, hy - head.1 * 0.6 - (cy - u * 0.55), 0.0, c);
            }
            let (left, right) = (cx - u * 0.55 + head.0 - stem, cx + u * 0.55 + head.0);
            p.rect(left, cy - u * 0.95, right - left, u * 0.38, u * 0.06, c);
        }
    }
}

/// Bars rising and falling beside the song that is playing; still when it is paused.
pub fn bars(p: &mut Painter, (cx, cy): (f32, f32), clock: f32, playing: bool, c: u32) {
    for n in 0..3 {
        let phase = clock * (5.3 + n as f32 * 1.7) + n as f32 * 2.1;
        let h = if playing { 4.0 + 9.0 * (0.5 + 0.5 * phase.sin()) } else { 4.0 };
        p.rect(cx - 7.0 + n as f32 * 5.5, cy + 7.0 - h, 3.0, h, 1.5, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_gives_its_colour() {
        let red: Vec<u8> = [200u8, 20, 30, 255].repeat(16);
        let pal = Palette::from_pixels(&red, 4);
        let [r, g, b] = parts(pal.glow);
        assert!(r > g * 3.0 && r > b * 3.0, "{r} {g} {b}");
        assert_eq!(Palette::from_pixels(&[], 4), Palette::default());
    }

    #[test]
    fn a_name_keeps_its_colour() {
        assert_eq!(named("Kessler"), named("Kessler"));
        assert_ne!(named("Kessler"), named("Ama"));
    }
}
