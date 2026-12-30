//! The stage from above: the room to scale, every light as its own symbol turned the way it faces, its pool
//! of light, and the handles on the picked one to move, turn and size it.

use djsugar_light::place::Model;
use djsugar_light::stage::Venue;
use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use super::super::fade;
use super::super::stage3d::{DARK, colour, tone};
use crate::lights::spots::{Grip, Obj, Thing};
use crate::theme;

type V = [f32; 3];

/// How near a touch must land to a handle, in pixels.
const REACH: f32 = 24.0;

/// The plan's scale and middle: `k` pixels a metre, the room's middle at (`ox`, `oy`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub ox: f32,
    pub oy: f32,
    pub k: f32,
}

impl Plan {
    /// The room fitted into `r` with a margin.
    pub fn new(r: Rect, venue: &Venue) -> Plan {
        let [w, _, d] = venue.size;
        let k = (r.w / (w + 1.0)).min((r.h - 40.0).max(40.0) / (d + 1.0));
        Plan { ox: r.x + r.w * 0.5, oy: r.y + (r.h - 40.0).max(40.0) * 0.5 + 6.0, k }
    }

    pub fn to(&self, v: V) -> (f32, f32) {
        (self.ox + v[0] * self.k, self.oy + v[2] * self.k)
    }

    /// The floor point under (`x`, `y`) at height `y_m`.
    pub fn from(&self, x: f32, y: f32, y_m: f32) -> V {
        [(x - self.ox) / self.k, y_m, (y - self.oy) / self.k]
    }

    /// A point `m` of the thing's own frame (x across, z ahead), turned by its yaw, in pixels.
    fn local(&self, t: &Thing, (lx, lz): (f32, f32)) -> (f32, f32) {
        let (s, c) = t.pose.yaw.sin_cos();
        let k = self.k * t.pose.scale;
        let (x, z) = (lx * c + lz * s, -lx * s + lz * c);
        let (cx, cy) = self.to(t.at);
        (cx + x * k, cy + z * k)
    }
}

/// The ring a thing's turn handle runs on, pixels.
fn ring(pl: &Plan, t: &Thing) -> f32 {
    (0.55 * t.pose.scale * pl.k).max(30.0)
}

fn handles(pl: &Plan, t: &Thing) -> [(Grip, (f32, f32)); 2] {
    let (cx, cy) = pl.to(t.at);
    let r = ring(pl, t);
    let (s, c) = t.pose.yaw.sin_cos();
    [(Grip::Turn, (cx + s * r, cy + c * r)), (Grip::Size, (cx + (c - s) * r * 0.72, cy + (-s - c) * r * 0.72))]
}

/// The handle of `t` a touch lands on, else the thing itself to move it.
pub fn grip_at(pl: &Plan, t: &Thing, (x, y): (f32, f32)) -> Option<Grip> {
    let near = handles(pl, t)
        .into_iter()
        .map(|(g, q)| (g, (q.0 - x).hypot(q.1 - y)))
        .filter(|h| h.1 < REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((g, _)) = near {
        return Some(g);
    }
    let (cx, cy) = pl.to(t.at);
    ((cx - x).hypot(cy - y) < reach(pl, t)).then_some(Grip::Move)
}

fn reach(pl: &Plan, t: &Thing) -> f32 {
    (0.3 * t.pose.scale * pl.k).max(REACH)
}

/// The thing a touch lands on, the nearest in reach; the highest wins a tie, as it is drawn on top.
pub fn pick(pl: &Plan, things: &[Thing], (x, y): (f32, f32)) -> Option<Obj> {
    things
        .iter()
        .filter_map(|t| {
            let (cx, cy) = pl.to(t.at);
            let d = (cx - x).hypot(cy - y);
            (d < reach(pl, t)).then_some((t.obj, d - t.at[1] * 0.1))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|h| h.0)
}

/// What a thing puts out now, for its symbol: its colour and level.
#[derive(Clone, Copy)]
pub struct Shown {
    pub color: [f32; 3],
    pub level: f32,
    /// Where its light lands on the floor, when it lands.
    pub pool: Option<(V, f32)>,
}

/// Draws the plan: the room and its metre grid, the pools of light, each symbol, and the picked one's handles.
pub fn draw(
    p: &mut Painter,
    pl: &Plan,
    venue: &Venue,
    things: &[Thing],
    shown: &[Shown],
    sel: Option<Obj>,
    truss: &[(V, V)],
) {
    let [w, _, d] = venue.size;
    let (x0, y0) = pl.to([-w / 2.0, 0.0, -d / 2.0]);
    p.rect(x0, y0, w * pl.k, d * pl.k, 6.0, rgb(0x0d0e13));
    let grid = fade(rgb(0xffffff), 0x0a);
    let mut x = (-w / 2.0).ceil();
    while x <= w / 2.0 {
        let (a, _) = pl.to([x, 0.0, 0.0]);
        p.rect(a - 0.5, y0, 1.0, d * pl.k, 0.0, grid);
        x += 1.0;
    }
    let mut z = (-d / 2.0).ceil();
    while z <= d / 2.0 {
        let (_, b) = pl.to([0.0, 0.0, z]);
        p.rect(x0, b - 0.5, w * pl.k, 1.0, 0.0, grid);
        z += 1.0;
    }
    p.outlined(x0, y0, w * pl.k, d * pl.k, 6.0, 0, 1.0, theme::BORDER);
    // The stage edge and the crowd side, so up and down the plan read at once.
    let (_, front) = pl.to([0.0, 0.0, d / 2.0]);
    p.rect(x0 + 8.0, front - 3.0, w * pl.k - 16.0, 2.0, 1.0, fade(rgb(0xffffff), 0x22));
    for &(a, b) in truss {
        let (ax, ay) = pl.to(a);
        let (bx, _) = pl.to(b);
        let h = (0.3 * pl.k).max(4.0);
        p.outlined(ax, ay - h / 2.0, bx - ax, h, 1.0, fade(rgb(0x5a5e68), 0x40), 1.0, rgb(0x5a5e68));
    }
    for (t, s) in things.iter().zip(shown) {
        if s.level > DARK
            && let Some((at, rad)) = s.pool
        {
            let (c, k) = tone(s.color, s.level);
            let (cx, cy) = pl.to(at);
            let r = (rad * pl.k).max(6.0);
            p.glow(cx - r, cy - r, r * 2.0, r * 2.0, r, r * 0.5, colour(c, k * 0.55));
        }
        let _ = t;
    }
    let mut order: Vec<usize> = (0..things.len()).collect();
    order.sort_by(|a, b| things[*a].at[1].total_cmp(&things[*b].at[1]));
    for i in order {
        symbol(p, pl, &things[i], shown.get(i).copied().unwrap_or(Shown { color: [1.0; 3], level: 0.0, pool: None }));
    }
    if let Some(t) = sel.and_then(|o| things.iter().find(|t| t.obj == o)) {
        let (cx, cy) = pl.to(t.at);
        let r = ring(pl, t);
        p.outlined(cx - r, cy - r, r * 2.0, r * 2.0, r, 0, 1.5, fade(rgb(0xffb340), 0xc0));
        let b = reach(pl, t) * 0.8;
        p.outlined(cx - b, cy - b, b * 2.0, b * 2.0, 4.0, fade(rgb(0x4aa8ff), 0x24), 1.5, rgb(0x4aa8ff));
        for (g, (x, y)) in handles(pl, t) {
            let c = if g == Grip::Turn { 0xffb340 } else { 0x5ee08a };
            p.line((cx, cy), (x, y), 1.0, fade(rgb(c), 0x70));
            p.disc(x, y, 8.0, rgb(c), rgb(0x0b0c10));
            p.disc(x, y, 3.0, rgb(0xffffff), 0);
        }
    }
}

/// A convex shape in the thing's frame, metres, filled.
fn shape(p: &mut Painter, pl: &Plan, t: &Thing, pts: &[(f32, f32)], c: u32) {
    let mut q = [(0.0f32, 0.0f32); 12];
    let n = pts.len().min(12);
    for (k, &v) in pts.iter().take(n).enumerate() {
        q[k] = pl.local(t, v);
    }
    for k in 1..n.saturating_sub(1) {
        p.tri([q[0], q[k], q[k + 1]], 0.0, c);
    }
}

/// A box `w` across and `d` deep about (`x`, `z`) of the thing's frame.
fn block(p: &mut Painter, pl: &Plan, t: &Thing, (x, z): (f32, f32), (w, d): (f32, f32), c: u32) {
    let (a, b) = (w / 2.0, d / 2.0);
    shape(p, pl, t, &[(x - a, z - b), (x + a, z - b), (x + a, z + b), (x - a, z + b)], c);
}

fn dot(p: &mut Painter, pl: &Plan, t: &Thing, at: (f32, f32), r: f32, c: u32, edge: u32) {
    let (x, y) = pl.local(t, at);
    p.disc(x, y, (r * pl.k * t.pose.scale).max(1.5), c, edge);
}

/// One thing's symbol from above, turned the way it faces, its lens in the colour it sends.
pub fn symbol(p: &mut Painter, pl: &Plan, t: &Thing, s: Shown) {
    let lit = s.level > DARK;
    let lens =
        if lit { colour(tone(s.color, 1.0).0.map(|v| v * 0.6 + 0.4), 0.6 + s.level * 0.4) } else { rgb(0x2a2c34) };
    let (body, edge, metal) = (rgb(0x1b1d24), fade(rgb(0xffffff), 0x30), rgb(0x4a4e58));
    match t.model {
        Model::Par => {
            dot(p, pl, t, (0.0, 0.0), 0.13, body, edge);
            dot(p, pl, t, (0.0, 0.06), 0.08, lens, 0);
            block(p, pl, t, (0.0, -0.02), (0.32, 0.03), metal);
        }
        Model::Fresnel => {
            dot(p, pl, t, (0.0, 0.0), 0.16, body, edge);
            dot(p, pl, t, (0.0, 0.06), 0.1, lens, 0);
            for x in [-0.17, 0.17] {
                block(p, pl, t, (x, 0.17), (0.025, 0.14), metal);
            }
        }
        Model::Spot | Model::Wash => {
            block(p, pl, t, (0.0, 0.0), (0.38, 0.3), body);
            for x in [-0.15, 0.15] {
                block(p, pl, t, (x, 0.0), (0.04, 0.2), metal);
            }
            let r = if t.model == Model::Wash { 0.12 } else { 0.09 };
            dot(p, pl, t, (0.0, 0.0), r, lens, edge);
            if t.model == Model::Spot {
                dot(p, pl, t, (0.0, 0.0), 0.03, rgb(0x0b0c10), 0);
            }
        }
        Model::Scanner => {
            block(p, pl, t, (0.0, -0.08), (0.18, 0.46), body);
            shape(p, pl, t, &[(0.0, 0.12), (0.08, 0.2), (0.0, 0.28), (-0.08, 0.2)], rgb(0xc0c4ce));
        }
        Model::Strobe => {
            block(p, pl, t, (0.0, 0.0), (0.46, 0.14), body);
            block(p, pl, t, (0.0, 0.03), (0.4, 0.06), if lit { rgb(0xffffff) } else { rgb(0x3a3c44) });
        }
        Model::Blinder => {
            block(p, pl, t, (0.0, 0.0), (0.42, 0.14), body);
            for x in [-0.15, -0.05, 0.05, 0.15] {
                dot(p, pl, t, (x, 0.04), 0.04, if lit { rgb(0xffc070) } else { rgb(0x3a3c44) }, 0);
            }
        }
        Model::Bar | Model::Strip => {
            let d = if t.model == Model::Bar { 0.09 } else { 0.04 };
            block(p, pl, t, (0.0, 0.0), (1.0, d), body);
            for k in 0..8 {
                block(p, pl, t, (-0.4375 + k as f32 * 0.125, d * 0.2), (0.1, d * 0.5), lens);
            }
        }
        Model::Laser => {
            if lit {
                shape(p, pl, t, &[(0.0, 0.15), (0.5, 0.9), (-0.5, 0.9)], fade(rgb(0x40ff60), 0x50));
            }
            block(p, pl, t, (0.0, 0.0), (0.24, 0.3), body);
            dot(p, pl, t, (0.0, 0.15), 0.025, if lit { rgb(0x60ff80) } else { rgb(0x3a3c44) }, 0);
        }
        Model::Smoke | Model::Hazer => {
            if lit {
                for k in 0..3 {
                    let z = 0.35 + k as f32 * 0.25;
                    dot(p, pl, t, (0.0, z), 0.1 + k as f32 * 0.06, fade(rgb(0xc0c4d0), 0x50 - k * 0x14), 0);
                }
            }
            block(p, pl, t, (0.0, 0.0), (0.48, 0.4), body);
            let nose = if t.model == Model::Smoke { 0.06 } else { 0.24 };
            block(p, pl, t, (0.0, 0.22), (nose, 0.06), metal);
        }
        Model::Effect => {
            dot(p, pl, t, (0.0, 0.0), 0.15, body, edge);
            for k in 0..3 {
                let a = k as f32 * std::f32::consts::TAU / 3.0;
                dot(p, pl, t, (a.cos() * 0.07, a.sin() * 0.07), 0.04, lens, 0);
            }
        }
        Model::MirrorBall => {
            dot(p, pl, t, (0.0, 0.0), 0.15, rgb(0xb0b4be), edge);
            block(p, pl, t, (0.0, 0.0), (0.3, 0.01), rgb(0x5a5e68));
            block(p, pl, t, (0.0, 0.0), (0.01, 0.3), rgb(0x5a5e68));
        }
        Model::Flame | Model::Spark | Model::Confetti => {
            block(p, pl, t, (0.0, 0.0), (0.4, 0.4), body);
            let c = match t.model {
                Model::Flame => rgb(0xff7a20),
                Model::Spark => rgb(0xffe080),
                _ => rgb(0xff60c0),
            };
            dot(p, pl, t, (0.0, 0.0), 0.08, if lit { c } else { rgb(0x2a2c34) }, metal);
        }
        Model::Bulb => {
            if lit {
                dot(p, pl, t, (0.0, 0.0), 0.2, colour(tone(s.color, 1.0).0, s.level * 0.35), 0);
            }
            dot(p, pl, t, (0.0, 0.0), 0.08, lens, edge);
        }
        Model::Panels => {
            for (x, z) in [(0.0, 0.0), (0.26, 0.0), (-0.26, 0.0)] {
                let mut hex = [(0.0f32, 0.0f32); 6];
                for (k, q) in hex.iter_mut().enumerate() {
                    let a = k as f32 / 6.0 * std::f32::consts::TAU;
                    *q = (x + a.cos() * 0.14, z + a.sin() * 0.04);
                }
                shape(p, pl, t, &hex, lens);
            }
        }
        Model::KeyLight => {
            block(p, pl, t, (0.0, 0.0), (0.4, 0.05), body);
            block(p, pl, t, (0.0, 0.03), (0.36, 0.015), lens);
            dot(p, pl, t, (0.0, -0.08), 0.03, metal, 0);
        }
        Model::Lamp => {
            dot(p, pl, t, (0.0, 0.0), 0.15, if lit { lens } else { rgb(0x8a857c) }, edge);
            dot(p, pl, t, (0.0, 0.0), 0.03, metal, 0);
        }
        Model::Phone => {
            let (x, y) = pl.to(t.at);
            super::phone(p, x, y, pl.k * 0.35 * t.pose.scale, s.level);
        }
        Model::Screen => {}
        Model::Speaker | Model::Monitor | Model::Sub | Model::Wedge => {
            let (w, d) = match t.model {
                Model::Sub => (0.6, 0.7),
                Model::Wedge => (0.6, 0.5),
                Model::Monitor => (0.24, 0.28),
                _ => (0.4, 0.36),
            };
            block(p, pl, t, (0.0, 0.0), (w, d), body);
            block(p, pl, t, (0.0, d * 0.5 - 0.02), (w * 0.8, 0.04), metal);
            shape(
                p,
                pl,
                t,
                &[(-0.06, d * 0.5 + 0.04), (0.06, d * 0.5 + 0.04), (0.0, d * 0.5 + 0.14)],
                fade(rgb(0x4aa8ff), 0xa0),
            );
        }
        Model::LineArray => {
            block(p, pl, t, (0.0, 0.0), (0.8, 0.5), body);
            for k in 0..3 {
                block(p, pl, t, (0.0, -0.15 + k as f32 * 0.15), (0.76, 0.02), metal);
            }
            shape(p, pl, t, &[(-0.08, 0.3), (0.08, 0.3), (0.0, 0.44)], fade(rgb(0x4aa8ff), 0xa0));
        }
        Model::Soundbar => block(p, pl, t, (0.0, 0.0), (0.9, 0.12), body),
        Model::Rack => {
            block(p, pl, t, (0.0, 0.0), (0.5, 0.48), body);
            block(p, pl, t, (0.0, 0.22), (0.46, 0.04), metal);
        }
        Model::Console => {
            block(p, pl, t, (0.0, 0.0), (1.3, 0.76), body);
            for k in 0..10 {
                block(p, pl, t, (-0.55 + k as f32 * 0.12, 0.15), (0.02, 0.25), metal);
            }
        }
        Model::Headphones => {
            dot(p, pl, t, (-0.09, 0.0), 0.05, body, edge);
            dot(p, pl, t, (0.09, 0.0), 0.05, body, edge);
            block(p, pl, t, (0.0, 0.0), (0.18, 0.02), metal);
        }
        Model::Earbuds => block(p, pl, t, (0.0, 0.0), (0.06, 0.05), rgb(0xe0e0e4)),
        Model::Turntable => {
            block(p, pl, t, (0.0, 0.0), (0.46, 0.36), body);
            dot(p, pl, t, (-0.04, 0.0), 0.15, rgb(0x0b0c10), metal);
            dot(p, pl, t, (-0.04, 0.0), 0.035, rgb(0xd04040), 0);
        }
        Model::Player | Model::Mixer => {
            block(p, pl, t, (0.0, 0.0), (0.33, 0.4), body);
            if t.model == Model::Player {
                dot(p, pl, t, (0.0, 0.04), 0.1, metal, edge);
            } else {
                for k in 0..4 {
                    block(p, pl, t, (-0.12 + k as f32 * 0.08, 0.08), (0.01, 0.1), metal);
                }
            }
        }
        Model::Controller => {
            block(p, pl, t, (0.0, 0.0), (0.8, 0.36), body);
            dot(p, pl, t, (-0.24, 0.02), 0.09, metal, edge);
            dot(p, pl, t, (0.24, 0.02), 0.09, metal, edge);
        }
        Model::Laptop => {
            block(p, pl, t, (0.0, 0.0), (0.34, 0.24), rgb(0x8a8d94));
            block(p, pl, t, (0.0, -0.12), (0.34, 0.02), rgb(0x3a6ad0));
        }
        Model::Table => block(p, pl, t, (0.0, 0.0), (2.4, 0.9), rgb(0x22232a)),
        Model::Mic | Model::Headset => {
            dot(p, pl, t, (0.0, 0.0), 0.12, rgb(0x15161a), edge);
            dot(p, pl, t, (0.0, 0.1), 0.03, rgb(0x9a9da4), 0);
        }
    }
    if t.at[1] > 1.2 && !t.model.stands() {
        // A hanging light: a small tick on the truss side says it is overhead.
        let (x, y) = pl.local(t, (0.0, -0.22));
        p.disc(x, y, 2.0, fade(rgb(0xffffff), 0x60), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_light::place::Pose;
    use djsugar_light::stage::Template;

    fn plan() -> Plan {
        Plan::new(Rect::new(0.0, 0.0, 1100.0, 900.0), &Venue::template(Template::Stage))
    }

    #[test]
    fn a_point_of_the_plan_is_the_same_floor_point_both_ways() {
        let pl = plan();
        let (x, y) = pl.to([1.5, 0.0, -2.0]);
        let back = pl.from(x, y, 3.0);
        assert!((back[0] - 1.5).abs() < 1e-4 && (back[2] + 2.0).abs() < 1e-4 && back[1] == 3.0);
    }

    #[test]
    fn on_the_plan_a_touch_takes_the_ring_the_corner_or_the_body() {
        let pl = plan();
        let t = Thing {
            obj: Obj::Fx(1),
            at: [0.0, 0.0, 1.0],
            pose: Pose::default().yawed(0.6),
            model: Model::Smoke,
            zones: (0, 0),
        };
        for (g, q) in handles(&pl, &t) {
            assert_eq!(grip_at(&pl, &t, q), Some(g));
        }
        assert_eq!(grip_at(&pl, &t, pl.to(t.at)), Some(Grip::Move));
        assert_eq!(pick(&pl, &[t], pl.to(t.at)), Some(Obj::Fx(1)));
        assert_eq!(pick(&pl, &[t], (2.0, 2.0)), None);
    }
}
