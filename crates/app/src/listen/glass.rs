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

/// A pane of glass: a light shadow on what lies under it, a clear body with a breath of white and of `tint`
/// in it, and a rim that catches the light. `k` is how much of it is there.
pub fn pane(p: &mut Painter, r: Rect, radius: f32, tint: u32, k: f32) {
    p.glass(r.x, r.y, r.w, r.h, radius, fade(mix(tint, WHITE, 0.7), 0x05), fade(BLACK, 0x1a), k);
}

/// A pane as [`pane`], laid with the panes before it under what was drawn since (see `Painter::glass_with`).
pub fn pane_with(p: &mut Painter, r: Rect, radius: f32, tint: u32, k: f32) {
    p.glass_with(r.x, r.y, r.w, r.h, radius, fade(mix(tint, WHITE, 0.7), 0x05), fade(BLACK, 0x1a), k);
}

/// A sheet of heavy frost over a page: a deep fill of the song's own dark colour, so that what lies under it
/// shows only as soft light, with a darker shadow than a [`pane`]. `k` is how much of it is there.
pub fn sheet(p: &mut Painter, r: Rect, radius: f32, pal: Palette, k: f32) {
    let ground = mix(mix(pal.deep, NIGHT, 0.62), BLACK, 0.12);
    p.glass(r.x, r.y, r.w, r.h, radius, fade(ground, 0xd8), fade(BLACK, 0x48), k);
    // The pane alone lets the page's covers through as squares; a near-solid body inside its rim hides them,
    // leaving the lit edge to show it is glass.
    let e = 1.5;
    p.rect(
        r.x + e,
        r.y + e,
        r.w - e * 2.0,
        r.h - e * 2.0,
        radius - e,
        fade(ground, (k.clamp(0.0, 1.0) * 235.0) as u32),
    );
}

/// A button of glass: a small flat pane with a fine rim and `strength` of white in it, laid with the panes
/// before it so that it shares their look at what is behind.
pub fn button(p: &mut Painter, (cx, cy): (f32, f32), r: f32, tint: u32, strength: u32) {
    let tint = fade(mix(tint, WHITE, 0.8), strength.min(0x60));
    p.glass_with(cx - r, cy - r, r * 2.0, r * 2.0, r, tint, fade(BLACK, 0x10), 1.0);
}

/// A bubble `z` deep (1 at the glass), out of round where its wobble has it.
#[derive(Clone, Copy, Debug)]
pub struct Bead {
    pub at: (f32, f32),
    pub r: f32,
    pub z: f32,
    pub wob: f32,
    pub squash: f32,
}

/// A soap bubble, drawn whole by the GPU: clear in its middle, its film's colours running, a window mirrored
/// on its lit side. The far ones are fainter and softer.
pub fn bubble(p: &mut Painter, b: &Bead, lean: (f32, f32), tint: u32) {
    let s = b.wob.sin() * b.squash;
    p.bubble(b.at.0, b.at.1, b.r * (1.0 + s), b.r / (1.0 + s), tint, b.z, lean, b.wob);
}

/// The spray of a bubble just burst, `k` of the way gone: a ring flying outward and thinning.
pub fn pop(p: &mut Painter, at: (f32, f32), r: f32, k: f32) {
    let out = r * (1.0 + 0.45 * (1.0 - (1.0 - k).powi(3)));
    let a = ((1.0 - k).powi(2) * 150.0) as u32;
    p.outlined(at.0 - out, at.1 - out, out * 2.0, out * 2.0, out, 0, (r * 0.05 * (1.0 - k)).max(0.6), fade(WHITE, a));
    for n in 0..6 {
        let turn = n as f32 * 1.047 + r;
        let far = out * (1.02 + 0.25 * k);
        p.disc(
            at.0 + turn.cos() * far,
            at.1 + turn.sin() * far,
            (r * 0.05 * (1.0 - k)).max(0.5),
            fade(WHITE, a),
            fade(WHITE, a),
        );
    }
}

/// A thinner pane with nothing under it to shade: a chip, a button, a row lit up. Clear flat glass: a breath of
/// white, a hair lighter at the top, inside a fine rim that is lit on two sides.
pub fn film(p: &mut Painter, r: Rect, radius: f32, strength: u32, k: f32) {
    // The body is all but clear and the rim does the telling, bright only where it catches the light.
    let rim = dim(fade(WHITE, (strength * 3 + 0x58).min(0xd0)), k);
    let (top, bottom) = (dim(fade(WHITE, strength / 3), k), dim(fade(WHITE, strength / 8), k));
    p.film(r.x, r.y, r.w, r.h, radius, top, bottom, rim);
}

/// `r` scaled about its middle.
pub fn scaled(r: Rect, k: f32) -> Rect {
    Rect::new(r.x + r.w * (1.0 - k) * 0.5, r.y + r.h * (1.0 - k) * 0.5, r.w * k, r.h * k)
}

/// A filled triangle.
pub fn tri(p: &mut Painter, c: [(f32, f32); 3], colour: u32) {
    p.tri(c, 0.0, colour);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// A thumb up and down, for the listener's word on Flow's last transition.
    ThumbUp,
    ThumbDown,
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
    Home,
    Search,
    Library,
    Clock,
    Close,
    /// A tick: chosen, on.
    Check,
    Wave,
    Note,
    Plus,
    /// A screen with a play mark: videos.
    Tube,
    /// Three bows of sound.
    Rings,
    /// A cloud risen out of bars.
    Cloud,
    /// Columns of blocks, each taller than the last.
    Blocks,
    /// Diamonds side by side and one under.
    Diamonds,
    /// A lens in its frame.
    Lens,
    /// Two strokes meeting: a v.
    Vee,
    /// A smile under a note's head.
    Smile,
    /// A record's ring on a stem.
    Ringed,
    /// A record.
    Disc,
    /// A singer's microphone.
    Mic,
    /// A bolt of lightning.
    Bolt,
    /// Three bars of a level, the middle one tallest.
    Bars,
    /// Panik Records' letters: a p and an r.
    Stem,
    /// A tent pitched on its ground.
    Tent,
    /// A peak with a bar across it.
    Peak,
    /// A sound and the rings it spreads in.
    Spread,
    /// A roof on columns.
    Columns,
    /// A play mark between two bars.
    Show,
    Folder,
    /// A play mark with three paths fanning out of it to songs: related songs.
    Related,
    /// A microphone sending out two rings of sound: karaoke.
    Karaoke,
}

impl Mark {
    /// The mark that stands for a kind of music.
    pub fn of_genre(genre: &str) -> Self {
        let g = genre.to_lowercase();
        let has = |all: &[&str]| all.iter().any(|w| g.contains(w));
        if has(&["rap", "hip", "trap", "drill", "pop", "laik", "soul", "r&b", "rnb"]) {
            Self::Mic
        } else if has(&["rock", "metal", "punk", "hard"]) {
            Self::Bolt
        } else if has(&["house", "techno", "edm", "dance", "electr", "trance", "bass", "dnb", "garage"]) {
            Self::Visual
        } else if has(&["jazz", "class", "blues", "folk", "acoust", "entechn"]) {
            Self::Note
        } else {
            Self::Disc
        }
    }
}

/// A tile of clear glass with a breath of `colour` in it, lit from above, and `m` etched in it: what a list, a
/// kind of music or a service goes by in a row.
pub fn icon(p: &mut Painter, r: Rect, colour: u32, m: Mark) {
    let radius = r.w.min(r.h) * 0.28;
    p.gradient(r.x, r.y, r.w, r.h, radius, fade(colour, 0x34), fade(colour, 0x0c), 1.0, 0);
    film(p, r, radius, 0x10, 1.0);
    p.gradient(r.x + 2.0, r.y + 1.5, r.w - 4.0, r.h * 0.46, radius - 1.5, fade(WHITE, 0x1c), fade(WHITE, 0x01), 0.0, 0);
    mark(p, m, (r.x + r.w * 0.5, r.y + r.h * 0.5), r.w.min(r.h) * 0.2, mix(colour, WHITE, 0.82));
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
    p.tri(c, round, colour);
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
                p.rect(cx + x * u, cy - u * 0.85, u * 0.42, u * 1.7, u * 0.12, c);
            }
        }
        Mark::Next | Mark::Prev => {
            let d = if m == Mark::Next { 1.0 } else { -1.0 };
            soft_tri(p, [at(-d, -0.62), at(-d, 0.62), at(0.02 * d, 0.0)], r, c);
            soft_tri(p, [at(-0.02 * d, -0.62), at(-0.02 * d, 0.62), at(d, 0.0)], r, c);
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
        Mark::ThumbUp | Mark::ThumbDown => {
            // A cuff, the closed hand beside it, and the thumb raised (or lowered) from its top.
            let s = if m == Mark::ThumbUp { 1.0 } else { -1.0 };
            let top = |y0: f32, h: f32| if s > 0.0 { cy + y0 * u } else { cy - (y0 + h) * u };
            p.rect(cx - 0.95 * u, top(-0.05, 0.95), 0.38 * u, 0.95 * u, 0.1 * u, c);
            p.rect(cx - 0.45 * u, top(-0.1, 1.0), 1.25 * u, 1.0 * u, 0.28 * u, c);
            stroke(p, at(-0.25, -0.1 * s), at(0.05, -0.95 * s), w * 1.6, c);
        }
        Mark::Check => {
            stroke(p, at(-0.75, 0.05), at(-0.25, 0.6), w, c);
            stroke(p, at(-0.25, 0.6), at(0.8, -0.6), w, c);
        }
        Mark::Wave => {
            for (n, h) in [0.35, 0.8, 0.5, 0.95, 0.4].into_iter().enumerate() {
                let x = (n as f32 - 2.0) * 0.42;
                stroke(p, at(x, -h), at(x, h), w * 0.9, c);
            }
        }
        Mark::Related => {
            soft_tri(p, [at(-0.95, -0.42), at(-0.95, 0.42), at(-0.3, 0.0)], r, c);
            for (x, y) in [(0.7, -0.72), (0.88, 0.0), (0.7, 0.72)] {
                stroke(p, at(-0.08, 0.0), at(x, y), w * 0.85, c);
                p.rect(cx + u * x - w, cy + u * y - w, w * 2.0, w * 2.0, w, c);
            }
        }
        Mark::Plus => {
            p.rect(cx - u * 0.8, cy - w * 0.5, u * 1.6, w, w * 0.5, c);
            p.rect(cx - w * 0.5, cy - u * 0.8, w, u * 1.6, w * 0.5, c);
        }
        Mark::Note => p.note(cx, cy, u * 1.15, c),
        Mark::Tube => {
            p.outlined(cx - u, cy - u * 0.74, u * 2.0, u * 1.48, u * 0.42, 0, w, c);
            soft_tri(p, [at(-0.28, -0.4), at(-0.28, 0.4), at(0.46, 0.0)], r * 0.7, c);
        }
        Mark::Rings => {
            for (n, far) in [1.55f32, 1.08, 0.61].into_iter().enumerate() {
                let bow = 0.2 - n as f32 * 0.025;
                p.arc(cx, cy + u * 0.8, u * far, w * (1.1 - n as f32 * 0.08), 1.0 - bow * 0.5, bow, c);
            }
        }
        Mark::Cloud => {
            p.rect(cx - u * 0.2, cy - u * 0.62, u * 1.2, u * 1.24, u * 0.6, c);
            p.rect(cx - u * 0.2, cy - u * 0.05, u * 0.6, u * 0.67, 0.0, c);
            for (n, h) in [0.42f32, 0.7, 0.95].into_iter().enumerate() {
                let x = cx - u * (1.0 - n as f32 * 0.3);
                p.rect(x, cy + u * 0.62 - u * h, u * 0.17, u * h, u * 0.085, c);
            }
        }
        Mark::Blocks => {
            for col in 0..4 {
                for row in 0..=col {
                    let (x, y) = (cx + (col as f32 - 2.0) * u * 0.5 + u * 0.04, cy + u * 0.72 - row as f32 * u * 0.42);
                    p.rect(x, y - u * 0.3, u * 0.42, u * 0.3, u * 0.08, fade(c, 0xff - (col - row) as u32 * 0x28));
                }
            }
        }
        Mark::Diamonds => {
            for (x, y) in [(-0.66, -0.3), (0.0, -0.3), (0.66, -0.3), (0.0, 0.36)] {
                let (mx, my, h) = (cx + x * u, cy + y * u, u * 0.31);
                tri(p, [(mx - h, my), (mx + h, my), (mx, my - h)], c);
                tri(p, [(mx - h, my), (mx + h, my), (mx, my + h)], c);
            }
        }
        Mark::Lens => {
            p.outlined(cx - u * 0.95, cy - u * 0.95, u * 1.9, u * 1.9, u * 0.5, 0, w, c);
            p.arc(cx, cy, u * 0.42, w, 0.0, 1.0, c);
            p.rect(cx + u * 0.42, cy - u * 0.62, u * 0.2, u * 0.2, u * 0.1, c);
        }
        Mark::Vee => {
            stroke(p, at(-0.8, -0.6), at(0.0, 0.7), w * 1.2, c);
            stroke(p, at(0.0, 0.7), at(0.8, -0.6), w * 1.2, c);
        }
        Mark::Smile => {
            p.arc(cx, cy - u * 0.5, u * 1.2, w * 1.1, 0.1, 0.3, c);
            p.rect(cx - u * 0.22, cy - u * 0.7, u * 0.44, u * 0.44, u * 0.22, c);
        }
        Mark::Ringed => {
            p.arc(cx + u * 0.15, cy + u * 0.3, u * 0.6, w, 0.0, 1.0, c);
            stroke(p, at(-0.45, -0.95), at(-0.45, 0.9), w, c);
        }
        Mark::Bars => {
            for (x, reach) in [(-0.55, 0.45), (0.0, 0.9), (0.55, 0.6)] {
                stroke(p, at(x, -reach), at(x, reach), w * 1.2, c);
            }
        }
        Mark::Stem => {
            stroke(p, at(-0.85, -0.6), at(-0.85, 0.95), w, c);
            p.arc(cx - u * 0.45, cy - u * 0.2, u * 0.4, w, 0.0, 1.0, c);
            stroke(p, at(0.4, -0.6), at(0.4, 0.4), w, c);
            p.arc(cx + u * 0.8, cy - u * 0.2, u * 0.4, w, 0.5, 0.3, c);
        }
        Mark::Tent => {
            stroke(p, at(0.0, -0.8), at(-0.85, 0.7), w, c);
            stroke(p, at(0.0, -0.8), at(0.85, 0.7), w, c);
            stroke(p, at(0.0, 0.0), at(0.0, 0.7), w * 0.8, c);
            stroke(p, at(-0.95, 0.75), at(0.95, 0.75), w * 0.8, c);
        }
        Mark::Peak => {
            stroke(p, at(-0.8, 0.75), at(0.0, -0.8), w, c);
            stroke(p, at(0.0, -0.8), at(0.8, 0.75), w, c);
            stroke(p, at(-0.45, 0.2), at(0.45, 0.2), w, c);
        }
        Mark::Spread => {
            let (x, y) = at(-0.55, 0.0);
            p.rect(x - u * 0.22, y - u * 0.22, u * 0.44, u * 0.44, u * 0.22, c);
            for reach in [0.7, 1.25] {
                p.arc(x, y, u * reach, w * 0.8, 0.88, 0.24, c);
            }
        }
        Mark::Columns => {
            stroke(p, at(-0.9, -0.45), at(0.0, -0.9), w * 0.8, c);
            stroke(p, at(0.0, -0.9), at(0.9, -0.45), w * 0.8, c);
            stroke(p, at(-0.9, 0.8), at(0.9, 0.8), w, c);
            for x in [-0.6, -0.2, 0.2, 0.6] {
                stroke(p, at(x, -0.3), at(x, 0.6), w * 0.8, c);
            }
        }
        Mark::Show => {
            for x in [-0.8, 0.8] {
                stroke(p, at(x, -0.5), at(x, 0.5), w, c);
            }
            soft_tri(p, [at(-0.35, -0.55), at(-0.35, 0.55), at(0.5, 0.0)], r, c);
        }
        Mark::Disc => {
            p.arc(cx, cy, u * 0.95, w, 0.0, 1.0, c);
            p.arc(cx, cy, u * 0.56, w * 0.5, 0.03, 0.2, fade(c, 0x90));
            p.arc(cx, cy, u * 0.56, w * 0.5, 0.53, 0.2, fade(c, 0x90));
            p.rect(cx - u * 0.2, cy - u * 0.2, u * 0.4, u * 0.4, u * 0.2, c);
        }
        Mark::Mic => {
            p.rect(cx - u * 0.3, cy - u * 0.95, u * 0.6, u * 1.2, u * 0.3, c);
            p.arc(cx, cy - u * 0.1, u * 0.62, w, 0.25, 0.5, c);
            stroke(p, at(0.0, 0.5), at(0.0, 0.9), w, c);
            stroke(p, at(-0.35, 0.9), at(0.35, 0.9), w, c);
        }
        Mark::Bolt => {
            soft_tri(p, [at(0.3, -1.0), at(-0.62, 0.16), at(0.12, 0.16)], r * 0.5, c);
            soft_tri(p, [at(-0.3, 1.0), at(0.62, -0.16), at(-0.12, -0.16)], r * 0.5, c);
        }
        Mark::Folder => {
            p.rect(cx - u * 0.9, cy - u * 0.72, u * 0.9, u * 0.6, u * 0.16, c);
            p.rect(cx - u * 0.9, cy - u * 0.42, u * 1.8, u * 1.14, u * 0.22, c);
        }
        Mark::Karaoke => {
            // The microphone stands left of the middle so the sound it sends has room on its right.
            let x0 = -0.38;
            p.rect(cx + (x0 - 0.27) * u, cy - u * 0.92, u * 0.54, u * 1.0, u * 0.27, c);
            p.arc(cx + x0 * u, cy - u * 0.24, u * 0.48, w, 0.25, 0.5, c);
            stroke(p, at(x0, 0.26), at(x0, 0.82), w, c);
            stroke(p, at(x0 - 0.3, 0.86), at(x0 + 0.3, 0.86), w, c);
            for reach in [0.72, 1.12] {
                p.arc(cx + x0 * u, cy - u * 0.42, u * reach, w * 0.8, 0.17, 0.16, c);
            }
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
