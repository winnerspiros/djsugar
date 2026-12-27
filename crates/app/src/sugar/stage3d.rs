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
    let line = |p: &mut Painter, a: [f32; 3], b: [f32; 3], w: f32, c: u32| {
        if let (Some(a), Some(b)) = (at(a), at(b)) {
            p.line((a.0, a.1), (b.0, b.1), w, c);
        }
    };
    let [w, h, d] = s.venue.size;
    let grid = fade(rgb(0xffffff), 0x14);
    let mut x = -w / 2.0;
    while x <= w / 2.0 {
        line(p, [x, 0.0, -d / 2.0], [x, 0.0, d / 2.0], 1.0, grid);
        x += 2.0;
    }
    let mut z = -d / 2.0;
    while z <= d / 2.0 {
        line(p, [-w / 2.0, 0.0, z], [w / 2.0, 0.0, z], 1.0, grid);
        z += 2.0;
    }
    let wall = fade(rgb(0xffffff), 0x22);
    for (a, b) in [([-1.0, 0.0], [-1.0, 1.0]), ([1.0, 0.0], [1.0, 1.0]), ([-1.0, 1.0], [1.0, 1.0])] {
        line(p, [a[0] * w / 2.0, a[1] * h, -d / 2.0], [b[0] * w / 2.0, b[1] * h, -d / 2.0], 1.0, wall);
    }
    for &(a, b) in &s.venue.truss {
        line(p, a, b, 3.0, fade(rgb(0xc8c8d0), 0x70));
    }
    // Far beams first, so the near ones lay over them.
    let mut order: Vec<usize> = (0..beams.len()).collect();
    let far = |i: &usize| at(beams[*i].origin).map_or(0.0, |q| -q.2);
    order.sort_by(|a, b| far(a).total_cmp(&far(b)));
    let haze = 0.4 + s.venue.haze;
    for i in order {
        let b = &beams[i];
        let Some(from) = at(b.origin) else { continue };
        let c = colour(b.color, 1.0);
        if b.cells > 0 {
            let n = b.cells as f32;
            let len = 1.0 / from.2 * focal;
            for k in 0..b.cells {
                let cx = from.0 - len * 0.5 + len * (k as f32 + 0.5) / n;
                let cell = (len / n * 0.8).max(2.0);
                p.glow(
                    cx - cell * 0.5,
                    from.1 - cell * 0.5,
                    cell,
                    cell,
                    cell * 0.3,
                    cell,
                    fade(c, (b.level * 255.0) as u32),
                );
            }
            continue;
        }
        let reach = if b.dir[1] < -0.01 { -b.origin[1] / b.dir[1] } else { d };
        let end = [b.origin[0] + b.dir[0] * reach, b.origin[1] + b.dir[1] * reach, b.origin[2] + b.dir[2] * reach];
        if b.level > 0.02
            && let Some(to) = at(end)
        {
            let rad = (reach * b.spread.tan() / to.2 * focal).max(2.0);
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let n = dx.hypot(dy).max(1.0);
            let (nx, ny) = (-dy / n * rad, dx / n * rad);
            let a = (b.level * haze * 0x70 as f32).min(255.0) as u32;
            p.tri([(from.0, from.1), (to.0 + nx, to.1 + ny), (to.0 - nx, to.1 - ny)], 0.0, fade(c, a));
            p.glow(to.0 - rad, to.1 - rad * 0.4, rad * 2.0, rad * 0.8, rad * 0.4, rad * 0.3, fade(c, a + 0x40));
        }
        let size = (0.2 / from.2 * focal).max(4.0);
        let body = if b.level > 0.02 { fade(c, 0x60 + (b.level * 159.0) as u32) } else { rgb(0x2a2a30) };
        p.disc(from.0, from.1, size, body, fade(rgb(0xffffff), 0x30));
        if s.picked == Some(i) {
            let k = size + 4.0;
            p.outlined(from.0 - k, from.1 - k, k * 2.0, k * 2.0, k, 0, 1.5, rgb(0xffffff));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_scale_and_clip_to_bytes() {
        assert_eq!(colour([1.0, 0.5, 0.0], 1.0), rgb(0xff7f00));
        assert_eq!(colour([1.0, 1.0, 1.0], 2.0), rgb(0xffffff));
    }
}
