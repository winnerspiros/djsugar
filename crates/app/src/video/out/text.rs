//! Words drawn into a screen's picture in the app's own font: each letter's outline filled once at a size and
//! kept, so a title or lyric line costs a few copies a frame.

use std::collections::HashMap;

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};

use super::Frame;

/// A letter filled: its coverage, where it sits from the pen and how far it moves the pen on.
#[derive(Clone, Debug, Default)]
struct Glyph {
    w: usize,
    h: usize,
    left: i32,
    top: i32,
    advance: f32,
    cover: Vec<u8>,
}

/// The letters filled so far, by letter and pixel size.
#[derive(Debug, Default)]
pub struct Letters {
    kept: HashMap<(char, u16), Glyph>,
}

/// Coverage from outlines by signed area, each edge adding its share to the cells it crosses.
struct Fill {
    w: usize,
    h: usize,
    acc: Vec<f32>,
    s: f32,
    ox: f32,
    oy: f32,
    start: (f32, f32),
    at: (f32, f32),
}

impl Fill {
    fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) {
        if (y0 - y1).abs() < f32::EPSILON {
            return;
        }
        let (dir, (x0, y0), (x1, y1)) = if y0 < y1 { (1.0, (x0, y0), (x1, y1)) } else { (-1.0, (x1, y1), (x0, y0)) };
        let dxdy = (x1 - x0) / (y1 - y0);
        let top = y0.max(0.0) as usize;
        let foot = (y1.ceil() as usize).min(self.h);
        for row in top..foot {
            let (ya, yb) = ((row as f32).max(y0), ((row + 1) as f32).min(y1));
            if yb <= ya {
                continue;
            }
            let dy = (yb - ya) * dir;
            let x = x0 + dxdy * ((ya + yb) * 0.5 - y0);
            let xi = x.floor();
            let cell = xi.clamp(-1.0, self.w as f32 - 1.0);
            let a = x - xi;
            let base = row * (self.w + 2);
            let i = (cell + 1.0) as usize;
            self.acc[base + i] += dy * (1.0 - a);
            self.acc[base + i + 1] += dy * a;
        }
    }

    fn map(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.s + self.ox, self.oy - y * self.s)
    }
}

impl OutlinePen for Fill {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = self.map(x, y);
        self.at = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.map(x, y);
        self.line(self.at, to);
        self.at = to;
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, to, from) = (self.map(cx, cy), self.map(x, y), self.at);
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            let p =
                (u * u * from.0 + 2.0 * u * t * c.0 + t * t * to.0, u * u * from.1 + 2.0 * u * t * c.1 + t * t * to.1);
            self.line(self.at, p);
            self.at = p;
        }
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (a, b, to, from) = (self.map(ax, ay), self.map(bx, by), self.map(x, y), self.at);
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            let u = 1.0 - t;
            let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let p = (
                k[0] * from.0 + k[1] * a.0 + k[2] * b.0 + k[3] * to.0,
                k[0] * from.1 + k[1] * a.1 + k[2] * b.1 + k[3] * to.1,
            );
            self.line(self.at, p);
            self.at = p;
        }
    }

    fn close(&mut self) {
        self.line(self.at, self.start);
        self.at = self.start;
    }
}

fn font() -> Option<FontRef<'static>> {
    FontRef::new(crate::FONT).ok()
}

fn make(c: char, px: u16) -> Glyph {
    let Some(f) = font() else { return Glyph::default() };
    let size = Size::new(f32::from(px));
    let Some(g) = f.charmap().map(c) else { return Glyph::default() };
    let metrics = f.glyph_metrics(size, LocationRef::default());
    let advance = metrics.advance_width(g).unwrap_or(f32::from(px) * 0.5);
    let Some(e) = metrics.bounds(g) else { return Glyph { advance, ..Glyph::default() } };
    let (x0, x1, y0, y1) = (e.x_min.floor() - 1.0, e.x_max.ceil() + 1.0, e.y_min.floor() - 1.0, e.y_max.ceil() + 1.0);
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let Some(outline) = f.outline_glyphs().get(g) else { return Glyph { advance, ..Glyph::default() } };
    let mut fill =
        Fill { w, h, acc: vec![0.0; (w + 2) * h], s: 1.0, ox: -x0, oy: y1, start: (0.0, 0.0), at: (0.0, 0.0) };
    if outline.draw(DrawSettings::unhinted(size, LocationRef::default()), &mut fill).is_err() {
        return Glyph { advance, ..Glyph::default() };
    }
    let mut cover = vec![0u8; w * h];
    for row in 0..h {
        let mut sum = 0.0;
        for x in 0..w {
            sum += fill.acc[row * (w + 2) + x];
            cover[row * w + x] = (sum.abs().min(1.0) * 255.0) as u8;
        }
    }
    Glyph { w, h, left: x0 as i32, top: y1 as i32, advance, cover }
}

impl Letters {
    fn glyph(&mut self, c: char, px: u16) -> &Glyph {
        self.kept.entry((c, px)).or_insert_with(|| make(c, px))
    }

    /// How wide `text` is at `px`.
    pub fn width(&mut self, text: &str, px: u16) -> f32 {
        text.chars().map(|c| self.glyph(c, px).advance).sum()
    }

    /// Writes `text` with its baseline at `y`, from `x`, in `rgb` at `alpha` over what is there.
    pub fn draw(&mut self, img: &mut Frame, text: &str, (x, y): (f32, f32), px: u16, rgb: [u8; 3], alpha: f32) {
        let mut pen = x;
        for c in text.chars() {
            let g = self.glyph(c, px).clone_shallow();
            let (gx, gy) = (pen.round() as i32 + g.left, y.round() as i32 - g.top);
            if let Some(cover) = self.kept.get(&(c, px)).map(|g| &g.cover) {
                for row in 0..g.h {
                    for col in 0..g.w {
                        let a = f32::from(cover[row * g.w + col]) / 255.0 * alpha;
                        let (px_x, px_y) = (gx + col as i32, gy + row as i32);
                        if a <= 0.0 || px_x < 0 || px_y < 0 {
                            continue;
                        }
                        let (px_x, px_y) = (px_x as u32, px_y as u32);
                        if px_x >= img.w || px_y >= img.h {
                            continue;
                        }
                        let old = img.get(px_x, px_y);
                        let mix = |k: usize| (f32::from(old[k]) * (1.0 - a) + f32::from(rgb[k]) * a) as u8;
                        img.set(px_x, px_y, [mix(0), mix(1), mix(2), 255]);
                    }
                }
            }
            pen += g.advance;
        }
    }

    /// Writes `text` centred on `cx`, shrunk to fit `room` pixels wide.
    pub fn centred(&mut self, img: &mut Frame, text: &str, (cx, y): (f32, f32), px: u16, room: f32, rgb: [u8; 3]) {
        let mut px = px.max(6);
        while px > 6 && self.width(text, px) > room {
            px -= (px / 8).max(1);
        }
        let w = self.width(text, px);
        self.draw(img, text, (cx - w * 0.5, y), px, rgb, 1.0);
    }
}

/// The parts of a glyph needed to place it, without its coverage.
struct Placed {
    w: usize,
    h: usize,
    left: i32,
    top: i32,
    advance: f32,
}

impl Glyph {
    fn clone_shallow(&self) -> Placed {
        Placed { w: self.w, h: self.h, left: self.left, top: self.top, advance: self.advance }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_written_into_the_picture() {
        let mut img = Frame::new(120, 40);
        let mut l = Letters::default();
        l.draw(&mut img, "Drop", (4.0, 30.0), 24, [255, 255, 255], 1.0);
        let lit = img.px.as_chunks::<4>().0.iter().filter(|p| p[0] > 128).count();
        assert!(lit > 60, "only {lit} pixels lit");
    }

    #[test]
    fn longer_words_are_wider_and_a_space_moves_the_pen() {
        let mut l = Letters::default();
        assert!(l.width("Sugar", 20) > l.width("Su", 20));
        assert!(l.width(" ", 20) > 0.0);
    }

    #[test]
    fn a_line_too_long_for_the_room_is_shrunk_to_it() {
        let mut img = Frame::new(60, 30);
        let mut l = Letters::default();
        l.centred(&mut img, "Long song title", (28.0, 20.0), 30, 56.0, [255; 3]);
        let right = (58..60).any(|x| (0..30).any(|y| img.get(x, y)[0] > 128));
        assert!(!right, "nothing spills past the room");
    }
}
