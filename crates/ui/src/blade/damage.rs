//! Where a frame differs from the one shown before it, told to the screen so only that part need be composed.

use crate::{Glyph, Pane, Pic, Quad};

/// The most rectangles a frame's damage is told in: more are joined.
const DAMAGED: usize = 8;

/// Where a frame differs from the one shown before it, as left, top, right and bottom in pixels; all of it once
/// `all` is set. Every bound is widened by `pad`, for pictures drawn smaller and stretched.
#[derive(Debug)]
pub(super) struct Damage {
    rects: Vec<[f32; 4]>,
    all: bool,
    pad: f32,
}

impl Damage {
    pub(super) fn none(pad: f32) -> Self {
        Self { rects: Vec::new(), all: false, pad }
    }

    pub(super) fn all() -> Self {
        Self { rects: Vec::new(), all: true, pad: 0.0 }
    }

    /// Adds `r`, joined to a rectangle it touches, or to the one it grows least once there are many.
    pub(super) fn add(&mut self, [x0, y0, x1, y1]: [f32; 4]) {
        let r = [x0 - self.pad, y0 - self.pad, x1 + self.pad, y1 + self.pad];
        if self.all || !(r[2] > r[0] && r[3] > r[1]) {
            return;
        }
        let join = |a: [f32; 4]| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])];
        let area = |a: [f32; 4]| (a[2] - a[0]) * (a[3] - a[1]);
        let touches = |a: &&mut [f32; 4]| a[0] <= r[2] && r[0] <= a[2] && a[1] <= r[3] && r[1] <= a[3];
        if let Some(a) = self.rects.iter_mut().find(touches) {
            *a = join(*a);
        } else if self.rects.len() < DAMAGED {
            self.rects.push(r);
        } else if let Some(a) =
            self.rects.iter_mut().min_by(|a, b| (area(join(**a)) - area(**a)).total_cmp(&(area(join(**b)) - area(**b))))
        {
            *a = join(*a);
        }
    }

    /// Adds where each of `now` that differs from the same one of `was`, as sent before, was and is drawn.
    pub(super) fn differ<T: bytemuck::Pod>(&mut self, was: &[u8], now: &[T], bounds: impl Fn(&T) -> [f32; 4]) {
        if self.all {
            return;
        }
        let size = size_of::<T>();
        for i in 0..(was.len() / size).max(now.len()) {
            let (old, new) = (was.get(i * size..(i + 1) * size), now.get(i));
            if old.zip(new).is_some_and(|(o, n)| o == bytemuck::bytes_of(n)) {
                continue;
            }
            if let Some(o) = old {
                self.add(bounds(&bytemuck::pod_read_unaligned(o)));
            }
            if let Some(n) = new {
                self.add(bounds(n));
            }
        }
    }

    /// The rectangles as x, y, width and height in whole pixels of a screen of `size`; none when all of it differs.
    pub(super) fn pixels(&self, (w, h): (u32, u32)) -> Option<impl Iterator<Item = [u32; 4]> + '_> {
        let px = |v: f32, most: u32| (v.max(0.0) as u32).min(most);
        let whole = move |[x0, y0, x1, y1]: [f32; 4]| {
            let (x0, y0) = (px(x0.floor(), w), px(y0.floor(), h));
            [x0, y0, px(x1.ceil(), w) - x0, px(y1.ceil(), h) - y0]
        };
        (!self.all).then(|| self.rects.iter().map(move |r| whole(*r)).filter(|r| r[2] > 0 && r[3] > 0))
    }
}

/// Where a shape is drawn, padded as quad.wgsl pads it.
pub(super) fn quad_bounds(q: &Quad) -> [f32; 4] {
    let pad = 1.0 + q.soft;
    let [x, y, w, h] = q.rect;
    [x - pad, y - pad, x + w + pad, y + h + pad]
}

/// Where a picture is drawn: a turned one reaches out to half its diagonal about its middle.
pub(super) fn pic_bounds(p: &Pic) -> [f32; 4] {
    let [x, y, w, h] = p.rect;
    let turned = p.uv[0] < 32768 && p.vj[0] != 0;
    let (gx, gy) = if turned { ((w.hypot(h) - w) * 0.5, (w.hypot(h) - h) * 0.5) } else { (0.0, 0.0) };
    [x - 1.0 - gx, y - 1.0 - gy, x + w + 1.0 + gx, y + h + 1.0 + gy]
}

/// Where a glyph is drawn, as glyph.wgsl blurs it and turns it about its corner: within its diagonal of it.
pub(super) fn glyph_bounds(g: &Glyph) -> [f32; 4] {
    let len = (f32::from(g.turn[0]).hypot(f32::from(g.turn[1])) / 32767.0).max(0.001);
    let soft = (1.0 / len - 1.0) * 16.0;
    let reach = f32::from(g.uv[2]).hypot(f32::from(g.uv[3])) + 2.0 * soft.max(0.0) + 1.0;
    let [x, y] = g.pos;
    [x - reach, y - reach, x + reach, y + reach]
}

/// Where a pane is drawn with its drops and shadow, as glass.wgsl pads it (`REACH` there is 1.6).
pub(super) fn pane_bounds(p: &Pane) -> [f32; 4] {
    let [x, y, w, h] = p.rect;
    let mut b = [x, y, x + w, y + h];
    for [dx, dy, r, _] in p.drops.into_iter().filter(|d| d[2] > 0.0) {
        b = [b[0].min(dx - r), b[1].min(dy - r), b[2].max(dx + r), b[3].max(dy + r)];
    }
    let pad = 2.0 + p.curve * 1.6 * 2.0 + 1.0;
    [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_moved_is_damaged() {
        let quad = |x: f32| Quad { rect: [x, 10.0, 10.0, 10.0], ..Quad::default() };
        let was = [quad(0.0), quad(100.0), quad(300.0)];
        let size = (400, 100);
        let mut d = Damage::none(0.0);
        d.differ(bytemuck::cast_slice(&was), &was, quad_bounds);
        assert_eq!(d.pixels(size).map(Iterator::count), Some(0), "nothing moved");
        let now = [quad(0.0), quad(104.0), quad(300.0)];
        let mut d = Damage::none(0.0);
        d.differ(bytemuck::cast_slice(&was), &now, quad_bounds);
        let got: Vec<_> = d.pixels(size).into_iter().flatten().collect();
        assert_eq!(got, [[99, 9, 16, 12]], "where it was and is, joined");
        let mut d = Damage::none(0.0);
        d.differ(bytemuck::cast_slice(&was), &now[..2], quad_bounds);
        assert_eq!(d.pixels(size).map(Iterator::count), Some(2), "a shape gone is damage where it was");
        assert!(Damage::all().pixels(size).is_none());
        let mut d = Damage::none(0.0);
        for n in 0..20 {
            d.add([n as f32 * 20.0, 0.0, n as f32 * 20.0 + 5.0, 5.0]);
        }
        assert_eq!(d.pixels(size).map(Iterator::count), Some(DAMAGED), "many are joined");
    }
}
