//! Pixel mapping: a picture laid over LED strips and matrices driven straight over DMX, Art-Net or
//! sACN. Each layout knows its wiring (order of colours, snake rows, the corner it starts at) and
//! fills universes without splitting a pixel across two of them, as pixel controllers expect.

use std::collections::BTreeMap;

use crate::{Frame, SLOTS};

/// The order a pixel's emitters take on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Rgb,
    Rbg,
    Grb,
    Gbr,
    Brg,
    Bgr,
    Rgbw,
    Grbw,
    /// One channel per pixel: single colour strips and dimmer packs.
    Mono,
}

impl Order {
    pub fn channels(self) -> usize {
        match self {
            Order::Rgbw | Order::Grbw => 4,
            Order::Mono => 1,
            _ => 3,
        }
    }

    fn bytes(self, [r, g, b]: [f32; 3]) -> [u8; 4] {
        let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
        let luma = (luma * 255.0).round() as u8;
        let w = r.min(g).min(b);
        let rgbw = matches!(self, Order::Rgbw | Order::Grbw);
        let (r, g, b) = if rgbw { (r - w, g - w, b - w) } else { (r, g, b) };
        let q = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        let (r, g, b, w) = (q(r), q(g), q(b), q(w));
        match self {
            Order::Rgb => [r, g, b, 0],
            Order::Rbg => [r, b, g, 0],
            Order::Grb => [g, r, b, 0],
            Order::Gbr => [g, b, r, 0],
            Order::Brg => [b, r, g, 0],
            Order::Bgr => [b, g, r, 0],
            Order::Rgbw => [r, g, b, w],
            Order::Grbw => [g, r, b, w],
            Order::Mono => [luma, 0, 0, 0],
        }
    }
}

/// Which corner of the matrix the first pixel sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// One strip or matrix and how it is wired.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// Pixels across and rows down; a strip is one row.
    pub width: usize,
    pub height: usize,
    pub order: Order,
    pub start: Corner,
    /// Rows run back and forth instead of all starting at the same side.
    pub snake: bool,
    /// Rows are wired as columns (the strip runs down first).
    pub vertical: bool,
    /// Zero-based first universe and one-based first address.
    pub universe: u16,
    pub address: u16,
    /// Pixels per universe; zero fits as many whole pixels as 512 slots hold.
    pub per_universe: usize,
    /// Where the layout sits on the picture, as fractions of it: left, top, width, height.
    pub area: [f32; 4],
    /// 0..=1 brightness cap, as long strips draw more current than their supply gives.
    pub limit: f32,
}

impl Layout {
    pub fn strip(pixels: usize, order: Order, universe: u16, address: u16) -> Self {
        Self {
            width: pixels,
            height: 1,
            order,
            start: Corner::TopLeft,
            snake: false,
            vertical: false,
            universe,
            address,
            per_universe: 0,
            area: [0.0, 0.0, 1.0, 1.0],
            limit: 1.0,
        }
    }

    pub fn pixels(&self) -> usize {
        self.width * self.height
    }

    fn per_universe(&self) -> usize {
        let fit = (SLOTS + 1 - usize::from(self.address.max(1))) / self.order.channels();
        if self.per_universe == 0 { fit.max(1) } else { self.per_universe.min(SLOTS / self.order.channels()) }
    }

    /// How many universes the layout fills.
    pub fn universes(&self) -> usize {
        self.pixels().div_ceil(self.per_universe())
    }

    /// The column and row of the `n`th pixel along the wire.
    pub fn cell(&self, n: usize) -> (usize, usize) {
        let run = if self.vertical { self.height } else { self.width };
        let (line, mut along) = (n / run.max(1), n % run.max(1));
        if self.snake && line % 2 == 1 {
            along = run - 1 - along;
        }
        let (mut x, mut y) = if self.vertical { (line, along) } else { (along, line) };
        if matches!(self.start, Corner::TopRight | Corner::BottomRight) {
            x = self.width - 1 - x;
        }
        if matches!(self.start, Corner::BottomLeft | Corner::BottomRight) {
            y = self.height - 1 - y;
        }
        (x, y)
    }

    /// The universe and zero-based slot of the `n`th pixel's first channel.
    pub fn slot(&self, n: usize) -> (u16, usize) {
        let per = self.per_universe();
        let u = self.universe + (n / per) as u16;
        let first = if n < per { usize::from(self.address.max(1)) - 1 } else { 0 };
        (u, first + (n % per) * self.order.channels())
    }
}

/// A picture to map: rows of linear RGB.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 3]>,
}

impl Picture {
    pub fn filled(width: usize, height: usize, c: [f32; 3]) -> Self {
        Self { width, height, pixels: vec![c; width * height] }
    }

    /// The average colour over a box given as fractions of the picture.
    pub fn sample(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> [f32; 3] {
        if self.width == 0 || self.height == 0 {
            return [0.0; 3];
        }
        let span = |a: f32, b: f32, n: usize| {
            let lo = ((a.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1);
            let hi = ((b.clamp(0.0, 1.0) * n as f32).ceil() as usize).clamp(lo + 1, n);
            lo..hi
        };
        let (xs, ys) = (span(x0, x1, self.width), span(y0, y1, self.height));
        let mut sum = [0.0; 3];
        let mut count = 0.0;
        for y in ys {
            for x in xs.clone() {
                let p = self.pixels[y * self.width + x];
                (0..3).for_each(|i| sum[i] += p[i]);
                count += 1.0;
            }
        }
        sum.map(|s| s / count)
    }
}

/// Lays the picture over every layout and writes their pixels into the frames.
pub fn map(picture: &Picture, layouts: &[Layout], frames: &mut BTreeMap<u16, Frame>) {
    for l in layouts {
        let [ax, ay, aw, ah] = l.area;
        for n in 0..l.pixels() {
            let (x, y) = l.cell(n);
            let fx = |i: usize, of: usize| ax + aw * i as f32 / of as f32;
            let fy = |i: usize, of: usize| ay + ah * i as f32 / of as f32;
            let c = picture.sample(fx(x, l.width), fy(y, l.height), fx(x + 1, l.width), fy(y + 1, l.height));
            let bytes = l.order.bytes(c.map(|v| v * l.limit.clamp(0.0, 1.0)));
            let (u, at) = l.slot(n);
            let frame = frames.entry(u).or_insert([0; SLOTS]);
            let k = l.order.channels();
            if at + k <= SLOTS {
                frame[at..at + k].copy_from_slice(&bytes[..k]);
            }
        }
    }
}

/// Layouts that would write over the same slots, by index pair.
pub fn overlaps(layouts: &[Layout]) -> Vec<(usize, usize)> {
    let spans: Vec<Vec<(u16, usize, usize)>> = layouts
        .iter()
        .map(|l| {
            let mut s: BTreeMap<u16, (usize, usize)> = BTreeMap::new();
            for n in 0..l.pixels() {
                let (u, at) = l.slot(n);
                let e = s.entry(u).or_insert((at, at));
                e.0 = e.0.min(at);
                e.1 = e.1.max(at + l.order.channels());
            }
            s.into_iter().map(|(u, (a, b))| (u, a, b)).collect()
        })
        .collect();
    let mut out = Vec::new();
    for i in 0..spans.len() {
        for j in i + 1..spans.len() {
            let hit = spans[i].iter().any(|&(u, a, b)| spans[j].iter().any(|&(v, c, d)| u == v && a < d && c < b));
            if hit {
                out.push((i, j));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_strip_fills_whole_pixels_into_each_universe() {
        let l = Layout::strip(300, Order::Rgb, 0, 1);
        assert_eq!(l.universes(), 2);
        assert_eq!(l.slot(169), (0, 507));
        assert_eq!(l.slot(170), (1, 0));
        let mut frames = BTreeMap::new();
        map(&Picture::filled(4, 4, [1.0, 0.0, 0.5]), &[l], &mut frames);
        assert_eq!(&frames[&1][..3], &[255, 0, 128]);
        assert_eq!(frames[&0][510], 0);
    }

    #[test]
    fn colour_order_and_white_are_wired_as_asked() {
        assert_eq!(Order::Grb.bytes([1.0, 0.5, 0.0])[..3], [128, 255, 0]);
        assert_eq!(Order::Rgbw.bytes([1.0, 1.0, 0.5]), [128, 128, 0, 128]);
    }

    #[test]
    fn a_snaking_matrix_from_the_bottom_right_finds_its_cells() {
        let l = Layout {
            width: 3,
            height: 2,
            start: Corner::BottomRight,
            snake: true,
            ..Layout::strip(0, Order::Rgb, 0, 1)
        };
        let cells: Vec<_> = (0..6).map(|n| l.cell(n)).collect();
        assert_eq!(cells, [(2, 1), (1, 1), (0, 1), (0, 0), (1, 0), (2, 0)]);
    }

    #[test]
    fn a_picture_split_left_and_right_lands_on_each_half() {
        let mut p = Picture::filled(2, 1, [0.0; 3]);
        p.pixels[0] = [1.0, 0.0, 0.0];
        p.pixels[1] = [0.0, 0.0, 1.0];
        let mut frames = BTreeMap::new();
        map(&p, &[Layout::strip(4, Order::Rgb, 2, 10)], &mut frames);
        let f = &frames[&2];
        assert_eq!((f[9], f[11], f[18], f[20]), (255, 0, 0, 255));
    }

    #[test]
    fn layouts_sharing_slots_are_caught() {
        let a = Layout::strip(10, Order::Rgb, 0, 1);
        let b = Layout::strip(10, Order::Rgb, 0, 28);
        let c = Layout::strip(10, Order::Rgb, 0, 61);
        assert_eq!(overlaps(&[a, b, c]), [(0, 1)]);
    }
}
