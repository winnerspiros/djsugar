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
    p.glass(r.x, r.y, r.w, r.h, radius, fade(mix(tint, rgb(0x101014), 0.7), 0x48), fade(BLACK, 0x40), k);
}

/// How a bubble `z` deep (1 at the glass) is drawn: whole, where its wobble has it out of round.
#[derive(Clone, Copy, Debug)]
pub struct Bead {
    pub at: (f32, f32),
    pub r: f32,
    pub z: f32,
    pub wob: f32,
    pub squash: f32,
}

impl Bead {
    /// Wide while short, tall while narrow, the glass it holds kept.
    fn size(&self) -> (f32, f32) {
        let s = self.wob.sin() * self.squash;
        (self.r * (1.0 + s), self.r / (1.0 + s))
    }

    /// Near enough to be a lens bending what is behind it; farther ones are a film, next to free to draw.
    pub fn near(&self) -> bool {
        self.z >= 0.45
    }
}

/// The glass of a near bubble and those run into it: asked for one after another, all of them share one look at
/// what is behind, so draw no light between them.
pub fn lens(p: &mut Painter, b: &Bead, tint: u32, with: [Option<((f32, f32), f32)>; 2]) {
    let (rw, rh) = b.size();
    let shade = fade(BLACK, (0x14 as f32 * (0.35 + 0.65 * b.z)) as u32);
    p.glass(b.at.0 - rw, b.at.1 - rh, rw * 2.0, rh * 2.0, rw.min(rh), fade(tint, 0x05), shade, 1.0);
    p.lens();
    for ((ox, oy), or) in with.into_iter().flatten() {
        p.drop(ox, oy, or, (b.r + or) * super::liquid::JOIN);
    }
}

/// A bubble's light: for a far one its film too. A soft window of glare high on the side away from the lean, a hard
/// glint in it, a faint one bounced off the far wall, and the film's colours swirling round the rim.
pub fn light(p: &mut Painter, b: &Bead, lean: (f32, f32), tint: u32) {
    let ((x, y), r, (rw, rh)) = (b.at, b.r, b.size());
    let k = 0.35 + 0.65 * b.z;
    if !b.near() {
        p.rect(x - rw, y - rh, rw * 2.0, rh * 2.0, rw.min(rh), fade(tint, 0x02));
        p.disc(x, y, r, fade(tint, 0x01), fade(WHITE, (0x1c as f32 * k) as u32));
    }
    let shine = (0x58 as f32 * k) as u32;
    let (gx, gy) = (-0.36 - lean.0 * 0.18, -0.4 - lean.1 * 0.18);
    p.glow(x + gx * rw - r * 0.3, y + gy * rh - r * 0.2, r * 0.6, r * 0.4, r * 0.2, r * 0.18, fade(WHITE, shine / 2));
    p.disc(x + gx * rw * 0.9, y + gy * rh * 0.9, (r * 0.09).max(1.2), fade(WHITE, shine * 2), fade(WHITE, 0));
    p.disc(x - gx * rw * 0.7, y - gy * rh * 0.7, r * 0.14, fade(WHITE, shine / 4), fade(WHITE, 0));
    // Small and far, the film's colours are too fine to see.
    if r * k > 9.0 {
        let swirl = b.wob * 0.02;
        p.arc(x, y, r * 0.92, (r * 0.06).max(1.0), 0.3 + swirl, 0.2, fade(tint, shine / 2));
        p.arc(x, y, r * 0.92, (r * 0.05).max(1.0), 0.55 + swirl, 0.12, fade(rgb(0xff7ad9), shine / 3));
        p.arc(x, y, r * 0.92, (r * 0.05).max(1.0), 0.7 + swirl, 0.1, fade(rgb(0x7affd4), shine / 4));
    }
}

/// A thinner pane with nothing under it to shade: a chip, a button, a row lit up.
/// Drawn as liquid glass is lit, with no look behind it: a body clearer toward its foot, a sheen across its top
/// half, a rim brightest along the top, and the light that crossed it gathered on its lower edge.
pub fn film(p: &mut Painter, r: Rect, radius: f32, strength: u32, k: f32) {
    let rim = dim(fade(WHITE, (strength * 2).min(0x70)), k);
    p.gradient(
        r.x,
        r.y,
        r.w,
        r.h,
        radius,
        dim(fade(WHITE, strength + strength / 3), k),
        dim(fade(WHITE, strength / 2), k),
        1.0,
        rim,
    );
    let inset = (r.h * 0.08).clamp(1.0, 3.0);
    let top = Rect::new(r.x + inset, r.y + inset, r.w - inset * 2.0, r.h * 0.48);
    p.gradient(top.x, top.y, top.w, top.h, (radius - inset).max(0.0), dim(fade(WHITE, strength), k), 0, 0.0, 0);
    let foot = Rect::new(r.x + r.w * 0.2, r.y + r.h - inset * 1.4, r.w * 0.6, inset);
    p.glow(foot.x, foot.y, foot.w, foot.h, foot.h * 0.5, inset * 2.0, dim(fade(WHITE, strength), k));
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
    Visual,
    Expand,
    Shrink,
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

/// A stroke with round ends, as a modern line icon draws.
fn stroke(p: &mut Painter, a: (f32, f32), b: (f32, f32), w: f32, c: u32) {
    p.line(a, b, w, c);
    for (x, y) in [a, b] {
        p.rect(x - w * 0.5, y - w * 0.5, w, w, w * 0.5, c);
    }
}

/// A filled triangle with its corners rounded by `round`.
fn soft_tri(p: &mut Painter, c: [(f32, f32); 3], round: f32, colour: u32) {
    let mid = ((c[0].0 + c[1].0 + c[2].0) / 3.0, (c[0].1 + c[1].1 + c[2].1) / 3.0);
    // Pulled in toward the middle by the rounding, then grown back out by a round stroke along each side.
    let inset = c.map(|(x, y)| {
        let (dx, dy) = (mid.0 - x, mid.1 - y);
        let l = dx.hypot(dy).max(1e-3);
        (x + dx / l * round * 1.6, y + dy / l * round * 1.6)
    });
    tri(p, inset, colour);
    for n in 0..3 {
        stroke(p, inset[n], inset[(n + 1) % 3], round * 2.0, colour);
    }
}

/// A button's mark, `u` from its middle to its edge.
pub fn mark(p: &mut Painter, m: Mark, (cx, cy): (f32, f32), u: f32, c: u32) {
    let w = (u * 0.17).max(1.5);
    let at = |x: f32, y: f32| (cx + x * u, cy + y * u);
    let r = (u * 0.12).max(0.8);
    match m {
        Mark::Play => soft_tri(p, [at(-0.6, -0.92), at(-0.6, 0.92), at(0.95, 0.0)], r, c),
        Mark::Pause => {
            for x in [-0.62, 0.2] {
                p.rect(cx + x * u, cy - u * 0.85, u * 0.42, u * 1.7, u * 0.21, c);
            }
        }
        Mark::Next | Mark::Prev => {
            let d = if m == Mark::Next { 1.0 } else { -1.0 };
            soft_tri(p, [at(-0.95 * d, -0.75), at(-0.95 * d, 0.75), at(0.05 * d, 0.0)], r * 0.8, c);
            soft_tri(p, [at(-0.1 * d, -0.75), at(-0.1 * d, 0.75), at(0.8 * d, 0.0)], r * 0.8, c);
            p.rect(cx + (if d > 0.0 { 0.72 } else { -0.94 }) * u, cy - u * 0.75, u * 0.22, u * 1.5, u * 0.11, c);
        }
        Mark::Shuffle => {
            for d in [1.0, -1.0] {
                stroke(p, at(-0.9, -0.55 * d), at(-0.45, -0.55 * d), w, c);
                stroke(p, at(-0.45, -0.55 * d), at(0.35, 0.55 * d), w, c);
                stroke(p, at(0.35, 0.55 * d), at(0.7, 0.55 * d), w, c);
                tri(p, [at(0.55, 0.55 * d - 0.36), at(0.55, 0.55 * d + 0.36), at(1.0, 0.55 * d)], c);
            }
        }
        Mark::Repeat | Mark::RepeatOne => {
            for d in [1.0, -1.0] {
                stroke(p, at(-0.55 * d, -0.6 * d), at(0.5 * d, -0.6 * d), w, c);
                p.arc(cx - 0.55 * d * u, cy, u * 0.6 + w * 0.5, w, if d > 0.0 { 0.5 } else { 0.0 }, 0.5, c);
                tri(p, [at(0.4 * d, -0.6 * d - 0.36), at(0.4 * d, -0.6 * d + 0.36), at(0.85 * d, -0.6 * d)], c);
            }
            if m == Mark::RepeatOne {
                stroke(p, at(0.0, -0.3), at(0.0, 0.32), w, c);
                stroke(p, at(-0.2, -0.12), at(0.0, -0.3), w, c);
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
                stroke(p, (cx - reach, y), (tip.0, tip.1 - t * 0.6), t, c);
                stroke(p, (cx + reach, y), (tip.0, tip.1 - t * 0.6), t, c);
            }
        }
        Mark::Expand | Mark::Shrink => {
            // Four corners pointing out to the screen's, or in from them.
            let out = matches!(m, Mark::Expand);
            for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let (tip, arm) = if out { (u * 0.85, -u * 0.5) } else { (u * 0.3, u * 0.5) };
                let corner = (cx + sx * tip, cy + sy * tip);
                stroke(p, corner, (corner.0 + sx * arm, corner.1), u * 0.16, c);
                stroke(p, corner, (corner.0, corner.1 + sy * arm), u * 0.16, c);
            }
        }
        Mark::Visual => {
            // Bars of a level meter, as the music lifts them.
            for (n, h) in [0.5f32, 0.95, 0.7, 1.0, 0.55].into_iter().enumerate() {
                let x = cx + (n as f32 - 2.0) * u * 0.42 - u * 0.11;
                p.rect(x, cy - u * h * 0.85, u * 0.22, u * h * 1.7, u * 0.11, c);
            }
        }
        Mark::Queue => {
            for (n, y) in [-0.6, 0.0, 0.6].into_iter().enumerate() {
                stroke(p, at(-0.85, y), at(if n == 2 { 0.1 } else { 0.85 }, y), w, c);
            }
            tri(p, [at(0.4, 0.3), at(0.4, 0.95), at(0.95, 0.62)], c);
        }
        Mark::Down => {
            stroke(p, at(-0.7, -0.3), at(0.0, 0.4), w, c);
            stroke(p, at(0.7, -0.3), at(0.0, 0.4), w, c);
        }
        Mark::More => {
            for n in [-0.7, 0.0, 0.7] {
                p.rect(cx + u * n - w * 0.8, cy - w * 0.8, w * 1.6, w * 1.6, w * 0.8, c);
            }
        }
        Mark::Back => {
            stroke(p, at(0.3, -0.7), at(-0.4, 0.0), w, c);
            stroke(p, at(0.3, 0.7), at(-0.4, 0.0), w, c);
        }
        Mark::Home => {
            soft_tri(p, [at(-0.98, -0.02), at(0.98, -0.02), at(0.0, -0.95)], r, c);
            p.rect(cx - u * 0.68, cy - u * 0.2, u * 1.36, u * 1.08, u * 0.2, c);
            p.rect(cx - u * 0.16, cy + u * 0.36, u * 0.32, u * 0.52, u * 0.12, fade(BLACK, 0x90));
        }
        Mark::Search => {
            p.arc(cx - u * 0.15, cy - u * 0.15, u * 0.68, w, 0.0, 1.0, c);
            stroke(p, at(0.36, 0.36), at(0.9, 0.9), w * 1.15, c);
        }
        Mark::Library => {
            // Covers stacked: two behind, fainter, and the front one whole.
            for (n, k) in [(2.0, 0x50), (1.0, 0x90)] {
                p.rect(
                    cx - u * (0.62 - n * 0.12),
                    cy - u * (0.5 + n * 0.22),
                    u * (1.24 - n * 0.24),
                    u * 0.3,
                    u * 0.12,
                    fade(c, k),
                );
            }
            p.rect(cx - u * 0.8, cy - u * 0.32, u * 1.6, u * 1.2, u * 0.26, c);
        }
        Mark::Clock => {
            p.arc(cx, cy, u * 0.9, w, 0.0, 1.0, c);
            stroke(p, at(0.0, -0.5), at(0.0, 0.0), w, c);
            stroke(p, at(0.0, 0.0), at(0.38, 0.22), w, c);
        }
        Mark::Close => {
            stroke(p, at(-0.6, -0.6), at(0.6, 0.6), w, c);
            stroke(p, at(0.6, -0.6), at(-0.6, 0.6), w, c);
        }
        Mark::Wave => {
            for (n, h) in [0.35, 0.8, 0.5, 0.95, 0.4].into_iter().enumerate() {
                let x = (n as f32 - 2.0) * 0.42;
                stroke(p, at(x, -h), at(x, h), w * 0.9, c);
            }
        }
        Mark::Plus => {
            p.rect(cx - u * 0.8, cy - w * 0.5, u * 1.6, w, w * 0.5, c);
            p.rect(cx - w * 0.5, cy - u * 0.8, w, u * 1.6, w * 0.5, c);
        }
        Mark::Note => {
            // Two notes beamed, clean as a modern glyph: round heads a little wider than tall, straight stems up
            // from their right sides, and a solid beam with square ends rising to the right.
            let (hw, hh) = (u * 0.66, u * 0.5);
            let stem = (u * 0.15).max(1.4);
            let beam = u * 0.3;
            let heads = [(cx - u * 0.95, cy + u * 0.42), (cx + u * 0.25, cy + u * 0.22)];
            let tops = [cy - u * 0.72, cy - u * 0.92];
            for ((hx, hy), top) in heads.into_iter().zip(tops) {
                p.rect(hx, hy, hw, hh, hh * 0.5, c);
                p.rect(hx + hw - stem, top, stem, hy + hh * 0.5 - top, 0.0, c);
            }
            let (l, r) = (heads[0].0 + hw - stem, heads[1].0 + hw);
            let q = [(l, tops[0]), (r, tops[1]), (r, tops[1] + beam), (l, tops[0] + beam)];
            tri(p, [q[0], q[1], q[2]], c);
            tri(p, [q[0], q[2], q[3]], c);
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
