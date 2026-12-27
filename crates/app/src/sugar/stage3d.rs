//! The 3D stage as a widget any page can hold: the venue, its truss and each fixture's beam from
//! the live output, drawn by the GPU painter; a hot phone gets the CPU plan from above instead.

use djsugar_light::patch::{Look, Patch};
use djsugar_light::stage::{self, Camera, Detail, Venue};
use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use super::fade;

/// The CPU plan's size in pixels: small, as it is only drawn when the phone is hot.
const PLAN: (u32, u32) = (96, 54);
const PLAN_KEY: u64 = 0x5747_4147_4533_4401;

/// What the stage shows: the room, the eye, the rig and what it puts out now.
pub struct Stage<'a> {
    pub venue: &'a Venue,
    pub cam: Camera,
    pub patch: &'a Patch,
    pub looks: &'a [Look],
    pub picked: Option<usize>,
    /// Seconds, for strobes.
    pub time: f32,
}

fn colour(c: [f32; 3], k: f32) -> u32 {
    let b = |v: f32| ((v * k).clamp(0.0, 1.0) * 255.0) as u32;
    rgb(b(c[0]) << 16 | b(c[1]) << 8 | b(c[2]))
}

/// Draws the stage in `r`; `hot` swaps the GPU beams for the CPU plan.
pub fn draw(p: &mut Painter, r: Rect, s: &Stage, hot: bool) {
    let beams = stage::beams(s.patch, s.looks, s.time);
    if hot {
        let (w, h) = PLAN;
        let lit = stage::render(s.venue, &beams, &s.cam, w, h, Detail::Plan);
        let rgba: Vec<u8> = lit.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect();
        p.pictures.set(PLAN_KEY, w as usize, h as usize, &rgba);
        p.picture(PLAN_KEY, r.x, r.y, r.w, r.h, 12.0, rgb(0xffffff));
        return;
    }
    let at = |v: [f32; 3]| s.cam.project(v, r.w, r.h).map(|(x, y, z)| (r.x + x, r.y + y, z));
    let focal = r.h / (2.0 * (s.cam.fov / 2.0).tan());
    let [w, _, d] = s.venue.size;
    p.gradient(r.x, r.y, r.w, r.h, 12.0, rgb(0x0d0e13), rgb(0x040405), 0.0, 0);
    let corners =
        [[-w / 2.0, 0.0, -d / 2.0], [w / 2.0, 0.0, -d / 2.0], [w / 2.0, 0.0, d / 2.0], [-w / 2.0, 0.0, d / 2.0]];
    let floor: Option<Vec<(f32, f32)>> = corners.iter().map(|&c| at(c).map(|q| (q.0, q.1))).collect();
    if let Some(f) = &floor {
        fill(p, r, f, rgb(0x15161c));
    }
    let grid = fade(rgb(0xffffff), 0x10);
    let seg = |p: &mut Painter, a: [f32; 3], b: [f32; 3], width: f32, c: u32| {
        if let (Some(a), Some(b)) = (at(a), at(b))
            && let Some((a, b)) = cut(r, (a.0, a.1), (b.0, b.1))
        {
            p.line(a, b, width, c);
        }
    };
    let mut x = -w / 2.0;
    while x <= w / 2.0 {
        seg(p, [x, 0.0, -d / 2.0], [x, 0.0, d / 2.0], 1.0, grid);
        x += 2.0;
    }
    let mut z = -d / 2.0;
    while z <= d / 2.0 {
        seg(p, [-w / 2.0, 0.0, z], [w / 2.0, 0.0, z], 1.0, grid);
        z += 2.0;
    }
    // Haze: the room takes a breath of the mean light the rig sends.
    let haze = 0.4 + s.venue.haze;
    let lit: Vec<&stage::Beam> = beams.iter().filter(|b| b.level > 0.02 && b.cells == 0).collect();
    let mut mean = [0.0f32; 3];
    for b in &lit {
        (0..3).for_each(|k| mean[k] += b.color[k] * b.level / lit.len() as f32);
    }
    let fog = colour(mean, 1.0);
    p.gradient(r.x, r.y, r.w, r.h * 0.75, 12.0, fade(fog, (haze * 0x12 as f32) as u32), 0, 0.0, 0);
    for t in hangs(s.patch) {
        let (a, b) = ([t.0 - 1.0, t.1, t.2], [t.3 + 1.0, t.1, t.2]);
        let metal = fade(rgb(0xb8bcc8), 0x80);
        seg(p, a, b, 2.0, metal);
        seg(p, [a[0], a[1] + 0.3, a[2]], [b[0], b[1] + 0.3, b[2]], 2.0, metal);
        let mut x = a[0];
        while x < b[0] {
            seg(p, [x, a[1], a[2]], [x + 0.3, a[1] + 0.3, a[2]], 1.0, fade(metal, 0x60));
            x += 0.6;
        }
    }
    // Far beams first, so the near ones lay over them.
    let mut order: Vec<usize> = (0..beams.len()).collect();
    let far = |i: &usize| at(beams[*i].origin).map_or(0.0, |q| -q.2);
    order.sort_by(|a, b| far(a).total_cmp(&far(b)));
    for i in order {
        let b = &beams[i];
        let Some(from) = at(b.origin) else { continue };
        let c = colour(b.color, 1.0);
        let hot = colour(b.color.map(|v| v * 0.55 + 0.45), 1.0);
        if b.cells > 0 {
            let n = b.cells as f32;
            let len = 1.0 / from.2 * focal;
            for k in 0..b.cells {
                let cx = from.0 - len * 0.5 + len * (k as f32 + 0.5) / n;
                let cell = (len / n * 0.8).max(2.0);
                if b.level > 0.02 && inside(r, cx, from.1, cell) {
                    p.glow(
                        cx - cell,
                        from.1 - cell,
                        cell * 2.0,
                        cell * 2.0,
                        cell,
                        cell,
                        fade(c, (b.level * 0x90 as f32) as u32),
                    );
                }
                let lamp = if b.level > 0.02 { fade(hot, 0x60 + (b.level * 159.0) as u32) } else { rgb(0x2a2a30) };
                p.rect(cx - cell * 0.4, from.1 - cell * 0.4, cell * 0.8, cell * 0.8, 1.0, lamp);
            }
            continue;
        }
        let reach = if b.dir[1] < -0.01 { -b.origin[1] / b.dir[1] } else { d };
        let end = [b.origin[0] + b.dir[0] * reach, b.origin[1] + b.dir[1] * reach, b.origin[2] + b.dir[2] * reach];
        if b.level > 0.02
            && let Some(to) = at(end)
        {
            let spot = reach * b.spread.tan();
            let rad = (spot / to.2 * focal).max(2.0);
            let base = b.level * haze;
            // The glossy floor: the first third of the beam mirrored under it, faint.
            let under =
                [end[0] + (b.origin[0] - end[0]) * 0.35, -b.origin[1] * 0.35, end[2] + (b.origin[2] - end[2]) * 0.35];
            if let Some(m) = at(under) {
                cone(p, r, (to.0, to.1), (m.0, m.1), rad, rad * 0.65, base * 0x18 as f32, c);
            }
            // The pool where it lands, in true perspective, hotter at its heart.
            for (k, a, tone) in [(1.0, 0x16, c), (0.35, 0x34, hot)] {
                let ring: Option<Vec<(f32, f32)>> = (0..16)
                    .map(|n| {
                        let (sn, cs) = (n as f32 / 16.0 * std::f32::consts::TAU).sin_cos();
                        at([end[0] + cs * spot * k, 0.0, end[2] + sn * spot * k]).map(|q| (q.0, q.1))
                    })
                    .collect();
                if let Some(ring) = ring {
                    fill(p, r, &ring, fade(tone, (b.level * a as f32) as u32));
                }
            }
            // The cone in three widths, each thinning out as it falls from the lens.
            for (k, a, tone) in [(1.0, 0x22, c), (0.5, 0x30, c), (0.16, 0x50, hot)] {
                cone(p, r, (from.0, from.1), (to.0, to.1), 0.0, rad * k, base * a as f32, tone);
            }
        }
        let size = (0.16 / from.2 * focal).max(3.0);
        p.rect(from.0 - size * 1.2, from.1 - size * 1.6, size * 2.4, size * 1.6, size * 0.4, rgb(0x1c1d22));
        if b.level > 0.02 && inside(r, from.0, from.1, size * 3.0) {
            p.glow(
                from.0 - size * 3.0,
                from.1 - size * 3.0,
                size * 6.0,
                size * 6.0,
                size * 3.0,
                size * 2.0,
                fade(c, (b.level * 0xa0 as f32) as u32),
            );
        }
        let lens = if b.level > 0.02 { fade(hot, 0x80 + (b.level * 127.0) as u32) } else { rgb(0x2a2a30) };
        p.disc(from.0, from.1, size, lens, fade(rgb(0xffffff), 0x30));
        if s.picked == Some(i) {
            let k = size + 4.0;
            p.outlined(from.0 - k, from.1 - k, k * 2.0, k * 2.0, k, 0, 1.5, rgb(0xffffff));
        }
    }
}

/// The pipes the rig hangs from: one a row of fixtures at the same height and depth, as
/// (left, height, depth, right) in metres, a little over the fixtures.
fn hangs(patch: &Patch) -> Vec<(f32, f32, f32, f32)> {
    let mut rows: Vec<(f32, f32, f32, f32)> = Vec::new();
    for f in patch.fixtures.iter().filter(|f| f.position[1] > 1.0) {
        let [x, y, z] = f.position;
        match rows.iter_mut().find(|t| (t.1 - y - 0.2).abs() < 0.3 && (t.2 - z).abs() < 0.3) {
            Some(t) => (t.0, t.3) = (t.0.min(x), t.3.max(x)),
            None => rows.push((x, y + 0.2, z, x)),
        }
    }
    rows
}

/// A beam from `a` (half as wide as `ra`) to `b` (`rb`), in slices that fade from `alpha` to a
/// quarter of it along the way.
#[allow(clippy::too_many_arguments)]
fn cone(p: &mut Painter, r: Rect, a: (f32, f32), b: (f32, f32), ra: f32, rb: f32, alpha: f32, c: u32) {
    const SLICES: usize = 6;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let n = dx.hypot(dy).max(1.0);
    let (nx, ny) = (-dy / n, dx / n);
    let at = |t: f32, side: f32| {
        let k = (ra + (rb - ra) * t) * side;
        (a.0 + dx * t + nx * k, a.1 + dy * t + ny * k)
    };
    for k in 0..SLICES {
        let (t0, t1) = (k as f32 / SLICES as f32, (k + 1) as f32 / SLICES as f32);
        let fall = 1.0 - 0.75 * (t0 + t1) * 0.5;
        let quad = [at(t0, -1.0), at(t1, -1.0), at(t1, 1.0), at(t0, 1.0)];
        fill(p, r, &quad, fade(c, (alpha * fall).clamp(0.0, 255.0) as u32));
    }
}

/// A convex shape cut to `r` and laid as a fan of triangles.
fn fill(p: &mut Painter, r: Rect, pts: &[(f32, f32)], c: u32) {
    let mut poly = pts.to_vec();
    let edges: [(f32, f32, f32); 4] =
        [(1.0, 0.0, r.x), (-1.0, 0.0, -(r.x + r.w)), (0.0, 1.0, r.y), (0.0, -1.0, -(r.y + r.h))];
    for (ex, ey, k) in edges {
        let inn = |q: (f32, f32)| q.0 * ex + q.1 * ey - k;
        let mut out = Vec::with_capacity(poly.len() + 2);
        for (n, &q) in poly.iter().enumerate() {
            let prev = poly[(n + poly.len() - 1) % poly.len()];
            let (a, b) = (inn(prev), inn(q));
            if (a >= 0.0) != (b >= 0.0) {
                let t = a / (a - b);
                out.push((prev.0 + (q.0 - prev.0) * t, prev.1 + (q.1 - prev.1) * t));
            }
            if b >= 0.0 {
                out.push(q);
            }
        }
        poly = out;
        if poly.len() < 3 {
            return;
        }
    }
    for n in 1..poly.len() - 1 {
        p.tri([poly[0], poly[n], poly[n + 1]], 0.0, c);
    }
}

/// A line cut to `r`, or none when it misses.
fn cut(r: Rect, a: (f32, f32), b: (f32, f32)) -> Option<((f32, f32), (f32, f32))> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for (pk, qk) in [(-dx, a.0 - r.x), (dx, r.x + r.w - a.0), (-dy, a.1 - r.y), (dy, r.y + r.h - a.1)] {
        if pk == 0.0 {
            if qk < 0.0 {
                return None;
            }
        } else if pk < 0.0 {
            lo = lo.max(qk / pk);
        } else {
            hi = hi.min(qk / pk);
        }
    }
    (lo <= hi).then_some(((a.0 + dx * lo, a.1 + dy * lo), (a.0 + dx * hi, a.1 + dy * hi)))
}

/// Whether a glow of radius `k` about (x, y) stays inside `r`.
fn inside(r: Rect, x: f32, y: f32, k: f32) -> bool {
    x - k >= r.x && x + k <= r.x + r.w && y - k >= r.y && y + k <= r.y + r.h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_scale_and_clip_to_bytes() {
        assert_eq!(colour([1.0, 0.5, 0.0], 1.0), rgb(0xff7f00));
        assert_eq!(colour([1.0, 1.0, 1.0], 2.0), rgb(0xffffff));
    }

    #[test]
    fn lines_and_shapes_are_cut_to_the_view() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(cut(r, (-50.0, 25.0), (150.0, 25.0)), Some(((0.0, 25.0), (100.0, 25.0))));
        assert_eq!(cut(r, (-50.0, -5.0), (150.0, -5.0)), None);
        assert!(inside(r, 50.0, 25.0, 10.0) && !inside(r, 5.0, 25.0, 10.0));
    }
}
