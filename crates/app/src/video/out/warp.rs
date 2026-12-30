//! Corner pinning: a projector thrown at an angle, or onto a board that is not square to it, has its picture
//! drawn into the four corners the screen really sits in, so it lands straight.

use super::Frame;

/// Where the picture's corners go, each 0 to 1 across the output: top left, top right, foot right, foot left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Warp {
    pub corners: [[f32; 2]; 4],
    /// Darkens toward each edge by this share of the width, for two projectors overlapped.
    pub soft_edge: [f32; 4],
}

impl Default for Warp {
    fn default() -> Self {
        Self { corners: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], soft_edge: [0.0; 4] }
    }
}

/// A 3x3 matrix taking the unit square to four points.
pub type Mat = [f32; 9];

/// The homography from the unit square's corners to `q` (top left, top right, foot right, foot left).
pub fn square_to(q: [[f32; 2]; 4]) -> Mat {
    let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = q;
    let (dx1, dx2, dx3) = (x1 - x2, x3 - x2, x0 - x1 + x2 - x3);
    let (dy1, dy2, dy3) = (y1 - y2, y3 - y2, y0 - y1 + y2 - y3);
    let den = dx1 * dy2 - dx2 * dy1;
    let (g, h) =
        if den.abs() < 1e-9 { (0.0, 0.0) } else { ((dx3 * dy2 - dx2 * dy3) / den, (dx1 * dy3 - dx3 * dy1) / den) };
    [x1 - x0 + g * x1, x3 - x0 + h * x3, x0, y1 - y0 + g * y1, y3 - y0 + h * y3, y0, g, h, 1.0]
}

pub fn invert(m: Mat) -> Option<Mat> {
    let [a, b, c, d, e, f, g, h, i] = m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if det.abs() < 1e-12 {
        return None;
    }
    let k = 1.0 / det;
    Some([
        (e * i - f * h) * k,
        (c * h - b * i) * k,
        (b * f - c * e) * k,
        (f * g - d * i) * k,
        (a * i - c * g) * k,
        (c * d - a * f) * k,
        (d * h - e * g) * k,
        (b * g - a * h) * k,
        (a * e - b * d) * k,
    ])
}

pub fn apply(m: &Mat, (x, y): (f32, f32)) -> (f32, f32) {
    let w = m[6] * x + m[7] * y + m[8];
    ((m[0] * x + m[1] * y + m[2]) / w, (m[3] * x + m[4] * y + m[5]) / w)
}

impl Warp {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// Draws `src` into `out` through the corners; outside them is black.
    pub fn draw(&self, src: &Frame, out: &mut Frame) {
        let Some(back) = invert(square_to(self.corners)) else {
            out.clear([0; 3]);
            return;
        };
        let (w, h) = (out.w as f32, out.h as f32);
        let e = self.soft_edge;
        for y in 0..out.h {
            for x in 0..out.w {
                let (u, v) = apply(&back, ((x as f32 + 0.5) / w, (y as f32 + 0.5) / h));
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    out.set(x, y, [0, 0, 0, 255]);
                    continue;
                }
                let ramp = |d: f32, edge: f32| if edge > 0.0 { (d / edge).min(1.0).powf(2.2) } else { 1.0 };
                let k = ramp(u, e[3]) * ramp(1.0 - u, e[1]) * ramp(v, e[0]) * ramp(1.0 - v, e[2]);
                let c = src.sample(u, v);
                out.set(
                    x,
                    y,
                    [(f32::from(c[0]) * k) as u8, (f32::from(c[1]) * k) as u8, (f32::from(c[2]) * k) as u8, 255],
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_square_goes_to_the_corners_it_was_given() {
        let q = [[0.1, 0.2], [0.9, 0.1], [0.8, 0.95], [0.15, 0.85]];
        let m = square_to(q);
        for (c, want) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].into_iter().zip(q) {
            let (x, y) = apply(&m, c);
            assert!((x - want[0]).abs() < 1e-4 && (y - want[1]).abs() < 1e-4, "{c:?} went to {x},{y}");
        }
    }

    #[test]
    fn the_plain_warp_leaves_the_picture_where_it_was() {
        let mut src = Frame::new(16, 9);
        src.set(3, 4, [255, 0, 0, 255]);
        let mut out = Frame::new(16, 9);
        Warp::default().draw(&src, &mut out);
        assert_eq!(out.get(3, 4)[0], 255);
    }

    #[test]
    fn outside_a_pinned_picture_is_black() {
        let mut src = Frame::new(8, 8);
        src.clear([200; 3]);
        let warp = Warp { corners: [[0.25, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.75]], ..Warp::default() };
        let mut out = Frame::new(8, 8);
        warp.draw(&src, &mut out);
        assert_eq!(out.get(0, 0)[0], 0);
        assert_eq!(out.get(4, 4)[0], 200);
    }

    #[test]
    fn a_soft_edge_fades_to_black_at_that_side() {
        let mut src = Frame::new(20, 4);
        src.clear([255; 3]);
        let mut out = Frame::new(20, 4);
        Warp { soft_edge: [0.0, 0.3, 0.0, 0.0], ..Warp::default() }.draw(&src, &mut out);
        assert!(out.get(19, 2)[0] < 30 && out.get(2, 2)[0] == 255);
    }
}
