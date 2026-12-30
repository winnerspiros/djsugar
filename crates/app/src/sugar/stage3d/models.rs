//! Every light's body as a small solid: boxes and cans in its own frame, turned by its pose, lit from above
//! and cut at the faces that look away. Nothing here allocates; each part is a few triangles.

use djsugar_light::place::{Model, Pose};
use sugar_ui::{Painter, rgb};

use super::{DARK, Eye, V, colour, fill, tone};

/// The light the bodies are shaded by: from above, a little from the front.
const SUN: V = [0.32, 0.86, 0.4];
/// The paint of a fixture's housing and of its yoke.
const SHELL: [f32; 3] = [0.13, 0.14, 0.17];
const METAL: [f32; 3] = [0.3, 0.32, 0.36];
/// A speaker's or DJ box's black cabinet.
const CAB: [f32; 3] = [0.09, 0.09, 0.1];
/// How few pixels a body may take before it is drawn as a dot.
const DOT: f32 = 5.0;

pub fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: V, k: f32) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn norm(a: V) -> V {
    mul(a, 1.0 / dot(a, a).sqrt().max(1e-9))
}

/// Two directions across `d`, square to it and to each other.
pub fn across(d: V) -> (V, V) {
    let side = norm(cross(d, if d[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
    (side, cross(side, d))
}

/// A light's frame: where it is, its pose and size, and the eye drawing it.
pub struct Frame<'a, 'b> {
    pub e: &'a Eye<'b>,
    pub at: V,
    pub pose: Pose,
    pub s: f32,
}

impl Frame<'_, '_> {
    /// A point `v` metres from the light in its own frame, in the room.
    pub fn pt(&self, v: V) -> V {
        add(self.at, self.pose.turn(mul(v, self.s)))
    }

    /// A direction of the light's own frame, in the room.
    pub fn dir(&self, v: V) -> V {
        self.pose.turn(v)
    }

    fn eye(&self) -> V {
        self.e.cam.eye()
    }

    /// One flat face, shaded by how it faces the light; none when it faces away.
    pub fn face(&self, p: &mut Painter, pts: &[V], n: V, base: [f32; 3]) {
        let mid = pts.iter().fold([0.0; 3], |m, &q| add(m, mul(q, 1.0 / pts.len() as f32)));
        if dot(n, sub(self.eye(), mid)) <= 0.0 {
            return;
        }
        let mut flat = [(0.0f32, 0.0f32); 12];
        for (k, &q) in pts.iter().take(12).enumerate() {
            let Some(o) = self.e.at(q) else { return };
            flat[k] = (o.0, o.1);
        }
        let lit = 0.42 + 0.58 * dot(n, norm(SUN)).max(0.0);
        fill(p, self.e.r, &flat[..pts.len().min(12)], colour(base.map(|c| c * lit), 1.0));
    }

    /// A box about `c` with half-sides `ax` (already in the room).
    pub fn cuboid(&self, p: &mut Painter, c: V, ax: [V; 3], base: [f32; 3]) {
        for k in 0..3 {
            let (u, v, w) = (ax[k], ax[(k + 1) % 3], ax[(k + 2) % 3]);
            let n = norm(u);
            for side in [1.0f32, -1.0] {
                let m = add(c, mul(u, side));
                let q = [add(add(m, v), w), add(sub(m, v), w), sub(sub(m, v), w), sub(add(m, v), w)];
                self.face(p, &q, mul(n, side), base);
            }
        }
    }

    /// A box in the light's own frame: centre and half-sides in metres.
    pub fn block(&self, p: &mut Painter, c: V, h: V, base: [f32; 3]) {
        let ax = [
            self.dir([h[0] * self.s, 0.0, 0.0]),
            self.dir([0.0, h[1] * self.s, 0.0]),
            self.dir([0.0, 0.0, h[2] * self.s]),
        ];
        self.cuboid(p, self.pt(c), ax, base);
    }

    /// A can about `c` along `axis` (its half-length, in the room), radius `r0` at the back and `r1` at the
    /// front; its front face drawn in `face`, when given.
    pub fn can(&self, p: &mut Painter, c: V, axis: V, (r0, r1): (f32, f32), base: [f32; 3], face: Option<u32>) {
        const SIDES: usize = 10;
        let d = norm(axis);
        let (u, v) = across(d);
        let ring = |k: usize, r: f32, end: V| {
            let a = k as f32 / SIDES as f32 * std::f32::consts::TAU;
            add(end, add(mul(u, a.cos() * r), mul(v, a.sin() * r)))
        };
        let (back, front) = (sub(c, axis), add(c, axis));
        for k in 0..SIDES {
            let (a, b) = (k, (k + 1) % SIDES);
            let mid = (a as f32 + 0.5) / SIDES as f32 * std::f32::consts::TAU;
            let n = add(mul(u, mid.cos()), mul(v, mid.sin()));
            let q = [ring(a, r0, back), ring(b, r0, back), ring(b, r1, front), ring(a, r1, front)];
            self.face(p, &q, norm(add(n, mul(d, (r0 - r1) / (2.0 * dot(axis, axis).sqrt()).max(1e-4)))), base);
        }
        let mut cap = [[0.0f32; 3]; SIDES];
        for (k, q) in cap.iter_mut().enumerate() {
            *q = ring(SIDES - 1 - k, r0, back);
        }
        self.face(p, &cap, mul(d, -1.0), base);
        for (k, q) in cap.iter_mut().enumerate() {
            *q = ring(k, r1, front);
        }
        match face {
            Some(c) if dot(d, sub(self.eye(), front)) > 0.0 => {
                let mut flat = [(0.0f32, 0.0f32); SIDES];
                for (k, &q) in cap.iter().enumerate() {
                    let Some(o) = self.e.at(q) else { return };
                    flat[k] = (o.0, o.1);
                }
                fill(p, self.e.r, &flat, c);
            }
            _ => self.face(p, &cap, d, base),
        }
    }
}

/// What a body needs of the light it puts out now.
#[derive(Clone, Copy)]
pub struct Out {
    pub dir: V,
    pub color: [f32; 3],
    pub level: f32,
    pub time: f32,
    /// Fog asked of a smoke machine, 0 to 1.
    pub fog: f32,
}

/// A lens's face: its colour lit, a dark glass out.
fn lens(o: &Out) -> u32 {
    if o.level > DARK {
        let (c, _) = tone(o.color, o.level);
        colour(c.map(|v| v * 0.45 + 0.55), 0.6 + o.level * 0.4)
    } else {
        rgb(0x262830)
    }
}

/// The light's front in the room for a body whose lens sits `ahead` metres along its beam from `from`.
pub fn lens_at(f: &Frame, from: V, o: &Out, ahead: f32) -> V {
    add(f.pt(from), mul(o.dir, ahead * f.s))
}

/// Draws the body of `model` and returns where its light leaves it.
pub fn body(p: &mut Painter, f: &Frame, model: Model, o: &Out, cells: &[[f32; 3]]) -> V {
    let px = f.e.at(f.at).map_or(0.0, |q| f.e.size(0.3 * f.s, q.2));
    if px < DOT {
        if let Some(q) = f.e.at(f.at) {
            p.disc(q.0, q.1, DOT * 0.5, lens(o), rgb(0x40434c));
        }
        return f.at;
    }
    match model {
        Model::Par => {
            bracket(p, f, 0.13);
            f.can(p, f.at, mul(o.dir, 0.13 * f.s), (0.085 * f.s, 0.1 * f.s), SHELL, Some(lens(o)));
            lens_at(f, [0.0; 3], o, 0.13)
        }
        Model::Fresnel => {
            bracket(p, f, 0.15);
            f.can(p, f.at, mul(o.dir, 0.16 * f.s), (0.12 * f.s, 0.12 * f.s), SHELL, Some(lens(o)));
            let front = lens_at(f, [0.0; 3], o, 0.16);
            let (u, v) = across(o.dir);
            for (a, b) in [(u, v), (mul(u, -1.0), v), (v, u), (mul(v, -1.0), u)] {
                let hinge = add(front, mul(a, 0.12 * f.s));
                let tip = add(hinge, add(mul(a, 0.07 * f.s), mul(o.dir, 0.08 * f.s)));
                let q = [
                    add(hinge, mul(b, 0.1 * f.s)),
                    add(tip, mul(b, 0.1 * f.s)),
                    sub(tip, mul(b, 0.1 * f.s)),
                    sub(hinge, mul(b, 0.1 * f.s)),
                ];
                let n = norm(cross(sub(q[1], q[0]), sub(q[3], q[0])));
                f.face(p, &q, n, METAL);
                f.face(p, &[q[3], q[2], q[1], q[0]], mul(n, -1.0), METAL);
            }
            front
        }
        Model::Spot | Model::Wash => head(p, f, o, model == Model::Wash),
        Model::Scanner => {
            f.block(p, [0.0, 0.0, -0.08], [0.09, 0.08, 0.24], SHELL);
            let mirror = f.pt([0.0, 0.0, 0.2]);
            let n = norm(sub(o.dir, f.dir([0.0, 0.0, 1.0])));
            let (u, v) = across(n);
            let k = 0.07 * f.s;
            let q = [
                add(mirror, add(mul(u, k), mul(v, k))),
                add(mirror, sub(mul(v, k), mul(u, k))),
                sub(mirror, add(mul(u, k), mul(v, k))),
                add(mirror, sub(mul(u, k), mul(v, k))),
            ];
            f.face(p, &q, n, [0.75, 0.78, 0.85]);
            f.face(p, &[q[3], q[2], q[1], q[0]], mul(n, -1.0), METAL);
            mirror
        }
        Model::Strobe => {
            f.block(p, [0.0; 3], [0.22, 0.07, 0.06], SHELL);
            plate(p, f, [0.0, 0.0, 0.061], (0.19, 0.045), lens(o));
            f.pt([0.0, 0.0, 0.07])
        }
        Model::Blinder => {
            f.block(p, [0.0; 3], [0.2, 0.2, 0.06], SHELL);
            let warm = Out { color: [1.0, 0.72, 0.38], ..*o };
            for (x, y) in [(-0.09, -0.09), (0.09, -0.09), (-0.09, 0.09), (0.09, 0.09)] {
                cup(p, f, [x, y, 0.061], 0.075, lens(&warm));
            }
            f.pt([0.0, 0.0, 0.07])
        }
        Model::Bar | Model::Strip => {
            let half = 0.5;
            let thick = if model == Model::Strip { 0.015 } else { 0.04 };
            f.block(p, [0.0; 3], [half, thick, thick], if model == Model::Strip { METAL } else { SHELL });
            row(p, f, half, thick, o, cells);
            f.pt([0.0, 0.0, thick])
        }
        Model::Laser => {
            f.block(p, [0.0; 3], [0.12, 0.08, 0.15], SHELL);
            cup(
                p,
                f,
                [0.0, 0.0, 0.151],
                0.025,
                if o.level > DARK { colour([0.4, 1.0, 0.4], 1.0) } else { rgb(0x202228) },
            );
            f.pt([0.0, 0.0, 0.16])
        }
        Model::Smoke | Model::Hazer => {
            let (w, h, d) = if model == Model::Smoke { (0.24, 0.15, 0.2) } else { (0.2, 0.2, 0.16) };
            f.block(p, [0.0, h, 0.0], [w, h, d], SHELL);
            if model == Model::Smoke {
                f.can(
                    p,
                    f.pt([0.0, h * 1.2, d + 0.04]),
                    f.dir([0.0, 0.0, 0.04 * f.s]),
                    (0.03 * f.s, 0.025 * f.s),
                    METAL,
                    None,
                );
            } else {
                cup(p, f, [0.0, h, d + 0.001], 0.13, rgb(0x0c0d10));
                let spin = o.time * 9.0 * o.fog.max(0.05);
                for k in 0..3 {
                    let a = spin + k as f32 * std::f32::consts::TAU / 3.0;
                    let (c, s) = (a.cos() * 0.11, a.sin() * 0.11);
                    if let (Some(m), Some(t)) = (f.e.at(f.pt([0.0, h, d + 0.002])), f.e.at(f.pt([c, h + s, d + 0.002])))
                    {
                        p.line((m.0, m.1), (t.0, t.1), f.e.size(0.03 * f.s, m.2).max(1.0), rgb(0x3a3d46));
                    }
                }
            }
            f.pt([0.0, h * 1.2, d + 0.08])
        }
        Model::Effect => {
            bracket(p, f, 0.1);
            f.can(p, f.at, mul(o.dir, 0.06 * f.s), (0.14 * f.s, 0.1 * f.s), SHELL, Some(lens(o)));
            lens_at(f, [0.0; 3], o, 0.06)
        }
        Model::MirrorBall => {
            let top = f.pt([0.0, 0.4, 0.0]);
            f.e.line(p, top, f.at, 0.01 * f.s, rgb(0x5a5e68));
            ball(p, f, o);
            f.at
        }
        Model::Flame | Model::Spark | Model::Confetti => {
            f.block(p, [0.0, 0.12, 0.0], [0.2, 0.12, 0.2], SHELL);
            let rim = if model == Model::Flame { [0.55, 0.3, 0.12] } else { METAL };
            f.can(
                p,
                f.pt([0.0, 0.27, 0.0]),
                f.dir([0.0, 0.03 * f.s, 0.0]),
                (0.08 * f.s, 0.06 * f.s),
                rim,
                Some(rgb(0x101114)),
            );
            f.pt([0.0, 0.3, 0.0])
        }
        Model::Bulb => {
            bulb(p, f, o);
            f.at
        }
        Model::Panels => {
            panels(p, f, o, cells);
            f.pt([0.0, 0.0, 0.02])
        }
        Model::KeyLight => {
            f.e.line(p, [f.at[0], 0.0, f.at[2]], f.pt([0.0, -0.02, 0.0]), 0.02 * f.s, rgb(0x4a4d55));
            f.block(p, [0.0, 0.12, 0.0], [0.2, 0.12, 0.025], SHELL);
            plate(p, f, [0.0, 0.12, 0.026], (0.18, 0.1), lens(&Out { color: [1.0, 0.92, 0.82], ..*o }));
            f.pt([0.0, 0.12, 0.03])
        }
        Model::Lamp => {
            f.can(p, f.pt([0.0, 0.015, 0.0]), f.dir([0.0, 0.015 * f.s, 0.0]), (0.09 * f.s, 0.09 * f.s), METAL, None);
            f.e.line(p, f.pt([0.0, 0.03, 0.0]), f.pt([0.0, 0.3, 0.0]), 0.012 * f.s, rgb(0x6a6d76));
            let shade = if o.level > DARK { tone(o.color, 1.0).0.map(|c| c * 0.5 + 0.5) } else { [0.55, 0.52, 0.48] };
            f.can(p, f.pt([0.0, 0.36, 0.0]), f.dir([0.0, -0.09 * f.s, 0.0]), (0.07 * f.s, 0.15 * f.s), shade, None);
            f.pt([0.0, 0.3, 0.0])
        }
        Model::Phone => {
            phone(p, f, o);
            f.at
        }
        Model::Screen => f.at,
        Model::Speaker | Model::Monitor => {
            let (h, d) = if model == Model::Speaker { (0.3, 0.18) } else { (0.18, 0.14) };
            stand(p, f, 0.0);
            f.block(p, [0.0, h, 0.0], [h * 0.66, h, d], CAB);
            cup(p, f, [0.0, h * 0.7, d + 0.002], h * 0.45, rgb(0x2a2c32));
            cup(p, f, [0.0, h * 0.7, d + 0.003], h * 0.16, rgb(0x0c0d10));
            cup(p, f, [0.0, h * 1.55, d + 0.002], h * 0.16, rgb(0x3a3d44));
            f.pt([0.0, h, d])
        }
        Model::Sub => {
            f.block(p, [0.0, 0.3, 0.0], [0.3, 0.3, 0.35], CAB);
            cup(p, f, [0.0, 0.3, 0.352], 0.23, rgb(0x24262c));
            cup(p, f, [0.0, 0.3, 0.353], 0.08, rgb(0x0c0d10));
            f.pt([0.0, 0.3, 0.35])
        }
        Model::LineArray => {
            f.e.line(p, f.pt([0.0, 0.0, 0.0]), f.pt([0.0, 0.45, 0.0]), 0.012 * f.s, rgb(0x5a5e68));
            f.block(p, [0.0, 0.02, 0.0], [0.42, 0.02, 0.2], METAL);
            for k in 0..6 {
                let (y, z) = (-0.14 - k as f32 * 0.25, 0.012 * (k * k) as f32);
                f.block(p, [0.0, y, z], [0.4, 0.11, 0.24], CAB);
                plate(p, f, [0.0, y, z + 0.242], (0.37, 0.08), rgb(0x23252b));
            }
            f.pt([0.0, -0.8, 0.3])
        }
        Model::Wedge => {
            f.block(p, [0.0, 0.08, 0.0], [0.3, 0.08, 0.25], CAB);
            let q = [
                f.pt([-0.3, 0.16, 0.25]),
                f.pt([0.3, 0.16, 0.25]),
                f.pt([0.3, 0.36, -0.25]),
                f.pt([-0.3, 0.36, -0.25]),
            ];
            f.face(p, &q, f.dir(norm([0.0, 0.93, 0.37])), [0.16, 0.17, 0.2]);
            f.pt([0.0, 0.25, 0.0])
        }
        Model::Soundbar => {
            f.block(p, [0.0, 0.04, 0.0], [0.45, 0.04, 0.06], CAB);
            plate(p, f, [0.0, 0.04, 0.062], (0.43, 0.03), rgb(0x2a2c33));
            f.pt([0.0, 0.04, 0.06])
        }
        Model::Rack => {
            f.block(p, [0.0, 0.11, 0.0], [0.25, 0.11, 0.24], [0.2, 0.21, 0.24]);
            plate(p, f, [0.0, 0.11, 0.242], (0.23, 0.09), rgb(0x16171b));
            for x in [-0.15, -0.1, -0.05] {
                cup(p, f, [x, 0.15, 0.244], 0.012, rgb(0x46e08a));
            }
            f.pt([0.0, 0.11, 0.24])
        }
        Model::Console => {
            f.block(p, [0.0, 0.4, 0.0], [0.65, 0.4, 0.38], [0.18, 0.19, 0.22]);
            for k in 0..10 {
                let x = -0.55 + k as f32 * 0.12;
                f.e.line(p, f.pt([x, 0.81, 0.3]), f.pt([x, 0.81, 0.05]), 0.006 * f.s, rgb(0x5a5e68));
                f.block(p, [x, 0.82, 0.2 - (k % 3) as f32 * 0.05], [0.015, 0.01, 0.01], [0.85, 0.86, 0.88]);
            }
            f.pt([0.0, 0.8, 0.0])
        }
        Model::Headphones => {
            for x in [-0.09, 0.09] {
                f.can(
                    p,
                    f.pt([x, 0.05, 0.0]),
                    f.dir([0.02 * f.s * x.signum(), 0.0, 0.0]),
                    (0.05 * f.s, 0.05 * f.s),
                    CAB,
                    None,
                );
            }
            let arc = |a: f32| f.pt([-0.09 * a.cos(), 0.05 + 0.1 * a.sin(), 0.0]);
            for k in 0..8 {
                let (a, b) = (k as f32 / 8.0 * std::f32::consts::PI, (k + 1) as f32 / 8.0 * std::f32::consts::PI);
                f.e.line(p, arc(a), arc(b), 0.014 * f.s, rgb(0x2a2c32));
            }
            f.pt([0.0, 0.05, 0.0])
        }
        Model::Earbuds => {
            f.block(p, [0.0, 0.015, 0.0], [0.03, 0.015, 0.025], [0.9, 0.9, 0.92]);
            f.e.line(p, f.pt([-0.03, 0.031, 0.0]), f.pt([0.03, 0.031, 0.0]), 0.002 * f.s, rgb(0x8a8d94));
            f.pt([0.0, 0.03, 0.0])
        }
        Model::Turntable => {
            f.block(p, [0.0, 0.05, 0.0], [0.23, 0.05, 0.18], CAB);
            f.can(
                p,
                f.pt([-0.04, 0.105, 0.0]),
                f.dir([0.0, 0.006 * f.s, 0.0]),
                (0.15 * f.s, 0.15 * f.s),
                [0.05, 0.05, 0.06],
                None,
            );
            cup_up(p, f, [-0.04, 0.112, 0.0], 0.035, rgb(0xd04040));
            f.e.line(p, f.pt([0.17, 0.12, -0.12]), f.pt([0.06, 0.12, 0.06]), 0.006 * f.s, rgb(0xb0b4bc));
            f.pt([0.0, 0.1, 0.0])
        }
        Model::Player | Model::Mixer => {
            let w = if model == Model::Player { 0.16 } else { 0.17 };
            f.block(p, [0.0, 0.05, 0.0], [w, 0.05, 0.2], CAB);
            if model == Model::Player {
                f.can(p, f.pt([0.0, 0.105, 0.04]), f.dir([0.0, 0.006 * f.s, 0.0]), (0.1 * f.s, 0.1 * f.s), METAL, None);
                plate_up(p, f, [0.0, 0.101, -0.13], (0.08, 0.04), screen(o));
            } else {
                for k in 0..4 {
                    let x = -0.12 + k as f32 * 0.08;
                    for z in [-0.14, -0.09, -0.04] {
                        cup_up(p, f, [x, 0.101, z], 0.012, rgb(0xc8cad0));
                    }
                    f.e.line(p, f.pt([x, 0.102, 0.03]), f.pt([x, 0.102, 0.14]), 0.004 * f.s, rgb(0x0a0b0d));
                }
            }
            f.pt([0.0, 0.1, 0.0])
        }
        Model::Controller => {
            f.block(p, [0.0, 0.03, 0.0], [0.4, 0.03, 0.18], CAB);
            for x in [-0.24, 0.24] {
                f.can(p, f.pt([x, 0.065, 0.02]), f.dir([0.0, 0.005 * f.s, 0.0]), (0.09 * f.s, 0.09 * f.s), METAL, None);
            }
            for k in 0..4 {
                f.e.line(
                    p,
                    f.pt([-0.06 + k as f32 * 0.04, 0.062, 0.05]),
                    f.pt([-0.06 + k as f32 * 0.04, 0.062, 0.14]),
                    0.004 * f.s,
                    rgb(0x0a0b0d),
                );
            }
            f.pt([0.0, 0.06, 0.0])
        }
        Model::Laptop => {
            f.block(p, [0.0, 0.01, 0.0], [0.17, 0.01, 0.12], [0.55, 0.57, 0.6]);
            f.block(p, [0.0, 0.12, -0.13], [0.17, 0.11, 0.006], [0.55, 0.57, 0.6]);
            plate(p, f, [0.0, 0.125, -0.123], (0.155, 0.095), screen(o));
            f.pt([0.0, 0.12, -0.12])
        }
        Model::Table => {
            f.block(p, [0.0, 0.9, 0.0], [1.2, 0.04, 0.45], [0.16, 0.16, 0.18]);
            f.block(p, [0.0, 0.43, 0.42], [1.2, 0.43, 0.03], [0.1, 0.1, 0.12]);
            for x in [-1.15, 1.15] {
                f.block(p, [x, 0.43, -0.4], [0.03, 0.43, 0.03], METAL);
            }
            f.pt([0.0, 0.94, 0.0])
        }
        Model::Mic => {
            f.e.on_floor(p, [f.at[0], 0.0, f.at[2]], 0.15 * f.s, 0.9, rgb(0x15161a));
            f.e.line(p, [f.at[0], 0.0, f.at[2]], f.pt([0.0, -0.05, 0.0]), 0.012 * f.s, rgb(0x3a3d44));
            f.can(
                p,
                f.pt([0.0, 0.02, 0.05]),
                f.dir([0.0, 0.02 * f.s, 0.06 * f.s]),
                (0.012 * f.s, 0.02 * f.s),
                [0.08, 0.08, 0.09],
                None,
            );
            f.can(
                p,
                f.pt([0.0, 0.05, 0.13]),
                f.dir([0.0, 0.008 * f.s, 0.022 * f.s]),
                (0.026 * f.s, 0.026 * f.s),
                [0.55, 0.57, 0.6],
                None,
            );
            f.pt([0.0, 0.05, 0.14])
        }
        Model::Headset => {
            let arc = |a: f32| f.pt([0.08 * a.cos(), 0.08 * a.sin(), 0.0]);
            for k in 0..8 {
                let (a, b) = (k as f32 / 8.0 * std::f32::consts::PI, (k + 1) as f32 / 8.0 * std::f32::consts::PI);
                f.e.line(p, arc(a), arc(b), 0.006 * f.s, rgb(0x2a2c32));
            }
            f.e.line(p, f.pt([0.08, 0.0, 0.0]), f.pt([0.03, -0.07, 0.09]), 0.004 * f.s, rgb(0x2a2c32));
            f.can(p, f.pt([0.03, -0.07, 0.095]), f.dir([0.0, 0.0, 0.01 * f.s]), (0.008 * f.s, 0.008 * f.s), CAB, None);
            f.pt([0.03, -0.07, 0.1])
        }
    }
}

/// A clamp and a U bracket over a fixed fixture, from the pipe down to its sides.
fn bracket(p: &mut Painter, f: &Frame, half: f32) {
    f.block(p, [0.0, half + 0.06, 0.0], [0.03, 0.02, 0.03], METAL);
    f.block(p, [0.0, half + 0.03, 0.0], [half + 0.02, 0.012, 0.02], METAL);
    for x in [-(half + 0.02), half + 0.02] {
        f.block(p, [x, half * 0.5, 0.0], [0.012, half * 0.55, 0.02], METAL);
    }
}

/// A moving head hung from its base: the yoke turned by pan, the head along its beam. Returns the lens.
fn head(p: &mut Painter, f: &Frame, o: &Out, wash: bool) -> V {
    f.block(p, [0.0, 0.09, 0.0], [0.17, 0.06, 0.13], SHELL);
    let local = f.pose.unturn(o.dir);
    let pan = local[0].atan2(local[2]);
    let (sp, cp) = pan.sin_cos();
    let pivot = f.pt([0.0, -0.13, 0.0]);
    let arm = |side: f32| {
        let x = [cp * side * 0.15, 0.0, -sp * side * 0.15];
        (
            f.pt([x[0], -0.04, x[2]]),
            [
                f.dir([cp * 0.02 * f.s, 0.0, -sp * 0.02 * f.s]),
                f.dir([0.0, 0.1 * f.s, 0.0]),
                f.dir([sp * 0.045 * f.s, 0.0, cp * 0.045 * f.s]),
            ],
        )
    };
    let eye = f.e.cam.eye();
    let far = |c: V| dot(sub(c, eye), sub(c, eye));
    let (a, b) = (arm(1.0), arm(-1.0));
    let (back, front) = if far(a.0) > far(b.0) { (a, b) } else { (b, a) };
    f.cuboid(p, back.0, back.1, METAL);
    let (len, r) = if wash { (0.1, 0.12) } else { (0.14, 0.085) };
    f.can(p, pivot, mul(o.dir, len * f.s), (r * 0.8 * f.s, r * f.s), SHELL, Some(lens(o)));
    let front_lens = add(pivot, mul(o.dir, len * f.s));
    if wash && o.level > DARK {
        let (u, v) = across(o.dir);
        for k in 0..7 {
            let a = k as f32 / 6.0 * std::f32::consts::TAU;
            let at = if k == 6 {
                front_lens
            } else {
                add(front_lens, add(mul(u, a.cos() * r * 0.6 * f.s), mul(v, a.sin() * r * 0.6 * f.s)))
            };
            if let Some(q) = f.e.at(at) {
                p.disc(q.0, q.1, f.e.size(0.018 * f.s, q.2).max(0.8), colour([1.0; 3], 0.9), lens(o));
            }
        }
    }
    f.cuboid(p, front.0, front.1, METAL);
    front_lens
}

/// A flat lit plate on a face, `c` in the light's frame and `h` its half-sides.
fn plate(p: &mut Painter, f: &Frame, c: V, (w, h): (f32, f32), col: u32) {
    let q = [
        f.pt([c[0] - w, c[1] - h, c[2]]),
        f.pt([c[0] + w, c[1] - h, c[2]]),
        f.pt([c[0] + w, c[1] + h, c[2]]),
        f.pt([c[0] - w, c[1] + h, c[2]]),
    ];
    let n = f.dir([0.0, 0.0, 1.0]);
    if dot(n, sub(f.e.cam.eye(), f.pt(c))) <= 0.0 {
        return;
    }
    let mut flat = [(0.0f32, 0.0f32); 4];
    for (k, v) in q.iter().enumerate() {
        let Some(o) = f.e.at(*v) else { return };
        flat[k] = (o.0, o.1);
    }
    fill(p, f.e.r, &flat, col);
}

/// A round lamp cup on the front face.
fn cup(p: &mut Painter, f: &Frame, c: V, r: f32, col: u32) {
    let n = f.dir([0.0, 0.0, 1.0]);
    let at = f.pt(c);
    if dot(n, sub(f.e.cam.eye(), at)) <= 0.0 {
        return;
    }
    let (u, v) = (f.dir([r * f.s, 0.0, 0.0]), f.dir([0.0, r * f.s, 0.0]));
    let mut flat = [(0.0f32, 0.0f32); 10];
    for (k, q) in flat.iter_mut().enumerate() {
        let a = k as f32 / 10.0 * std::f32::consts::TAU;
        let Some(o) = f.e.at(add(at, add(mul(u, a.cos()), mul(v, a.sin())))) else { return };
        *q = (o.0, o.1);
    }
    fill(p, f.e.r, &flat, col);
}

/// The cells along a bar's front, each in the colour it is sent; the bar's one colour when none are known.
fn row(p: &mut Painter, f: &Frame, half: f32, thick: f32, o: &Out, cells: &[[f32; 3]]) {
    let n = cells.len().max(1);
    let w = half / n as f32;
    for k in 0..n {
        let c = cells.get(k).copied().unwrap_or(o.color);
        let lvl = if cells.is_empty() { o.level } else { c[0].max(c[1]).max(c[2]) * o.level.max(0.5) };
        let x = -half + w * (2 * k + 1) as f32;
        let col =
            if lvl > DARK { colour(tone(c, 1.0).0.map(|v| v * 0.5 + 0.5), 0.5 + lvl * 0.5) } else { rgb(0x2a2a30) };
        plate(p, f, [x, 0.0, thick + 0.001], (w * 0.8, thick * 0.7), col);
        if lvl > DARK {
            f.e.bloom(p, f.pt([x, 0.0, thick]), 0.12 * f.s, 0.5, colour(tone(c, 1.0).0, lvl * 0.8));
        }
    }
}

/// A cluster of hexagon panels on the wall, a zone each.
fn panels(p: &mut Painter, f: &Frame, o: &Out, cells: &[[f32; 3]]) {
    const AT: [(f32, f32); 9] = [
        (0.0, 0.0),
        (0.26, 0.15),
        (0.26, -0.15),
        (-0.26, 0.15),
        (-0.26, -0.15),
        (0.0, 0.3),
        (0.0, -0.3),
        (0.52, 0.0),
        (-0.52, 0.0),
    ];
    let n = cells.len().clamp(1, AT.len());
    for (k, &(x, y)) in AT.iter().take(n.max(3)).enumerate() {
        let c = cells.get(k).copied().unwrap_or(o.color);
        let lvl = if cells.is_empty() { o.level } else { c[0].max(c[1]).max(c[2]) };
        let lit = lvl > DARK;
        let face = if lit { colour(tone(c, 1.0).0.map(|v| v * 0.6 + 0.4), 0.55 + lvl * 0.45) } else { rgb(0x2e3038) };
        let mut flat = [(0.0f32, 0.0f32); 6];
        for (j, q) in flat.iter_mut().enumerate() {
            let a = j as f32 / 6.0 * std::f32::consts::TAU;
            let Some(s) = f.e.at(f.pt([x + a.cos() * 0.15, y + a.sin() * 0.15, 0.0])) else { return };
            *q = (s.0, s.1);
        }
        fill(p, f.e.r, &flat, face);
        if lit {
            f.e.bloom(p, f.pt([x, y, 0.02]), 0.3 * f.s, 0.3, colour(tone(c, 1.0).0, lvl * 0.5));
        }
    }
}

/// A mirror ball: a shaded sphere with its facets' grid, and its sparkles turning over the room when lit.
fn ball(p: &mut Painter, f: &Frame, o: &Out) {
    let Some(q) = f.e.at(f.at) else { return };
    let r = f.e.size(0.15 * f.s, q.2);
    p.disc(q.0, q.1, r, rgb(0xb8bcc6), rgb(0x3a3d46));
    let spin = o.time * 0.8;
    for k in 0..6 {
        let a = (k as f32 / 6.0 + spin / std::f32::consts::TAU).fract() * std::f32::consts::PI;
        let x = q.0 - r * a.cos();
        p.line((x, q.1 - r * a.sin() * 0.95), (x, q.1 + r * a.sin() * 0.95), 0.8, rgb(0x5a5e68));
    }
    for k in 1..4 {
        let y = q.1 + r * (k as f32 / 2.0 - 1.0);
        let w = (r * r - (y - q.1).powi(2)).max(0.0).sqrt();
        p.line((q.0 - w, y), (q.0 + w, y), 0.8, rgb(0x5a5e68));
    }
    if o.level > DARK {
        let (c, k) = tone(o.color, o.level);
        for i in 0..16u32 {
            let a = spin + i as f32 * 0.39;
            let d = [a.cos(), -0.35 - 0.3 * ((i % 4) as f32 / 4.0), a.sin()];
            let t = f.at[1] / -d[1];
            let hit = [f.at[0] + d[0] * t, 0.0, f.at[2] + d[2] * t];
            f.e.bloom(p, hit, 0.12, 0.6, colour(c, k * 0.7));
        }
        f.e.bloom(p, f.at, 0.25 * f.s, 0.5, colour(c, k));
    }
}

/// A bulb on its cord from the truss: the cap, the glass and its glow.
fn bulb(p: &mut Painter, f: &Frame, o: &Out) {
    let Some(q) = f.e.at(f.at) else { return };
    let px = |m: f32| f.e.size(m * f.s, q.2).max(1.5);
    f.e.line(p, f.pt([0.0, 0.0, 0.0]), [f.at[0], f.e.top, f.at[2]], 0.008, rgb(0x1a1b21));
    let cap = px(0.035);
    p.rect(q.0 - cap, q.1 - px(0.13), cap * 2.0, px(0.07), cap * 0.4, rgb(0x6a6d76));
    let lit = o.level > DARK;
    let (c, k) = tone(o.color, o.level);
    let (centre, rim) = if lit {
        (colour(c.map(|v| v * 0.45 + 0.55), 1.0), colour(c, 0.6 + k * 0.4))
    } else {
        (rgb(0x2c2e36), rgb(0x8a8e9a) & 0x60ff_ffff)
    };
    p.disc(q.0, q.1, px(0.075), centre, rim);
    if lit {
        f.e.bloom(p, f.at, 0.5, 0.45, colour(c, k));
        f.e.bloom(p, f.at, 1.8, 0.0, colour(c, k * 0.22));
        f.e.flare(p, f.at, k, colour(c, k * 0.5));
    }
}

/// The phone on the booth, its torch the flash by the camera.
fn phone(p: &mut Painter, f: &Frame, o: &Out) {
    let Some(q) = f.e.at(f.at) else { return };
    let px = |m: f32| f.e.size(m * f.s, q.2).max(1.5);
    let (w, h) = (px(0.04), px(0.08));
    let edge = rgb(0xffffff) & 0x28ff_ffff;
    p.outlined(q.0 - w, q.1 - h, w * 2.0, h * 2.0, w * 0.45, rgb(0x0e0f13), 1.0, edge);
    p.rect(q.0 - w * 0.7, q.1 - h * 0.9, w * 0.9, h * 0.5, w * 0.25, rgb(0x24262e));
    let lit = o.level > DARK;
    p.disc(q.0 + w * 0.45, q.1 - h * 0.65, px(0.008), if lit { rgb(0xffffff) } else { rgb(0x3a3c44) }, edge);
    if lit {
        let (c, k) = tone(o.color, o.level);
        f.e.bloom(p, f.at, 0.4, 0.6, colour(c, k));
        f.e.flare(p, f.at, k, colour(c, k * 0.6));
    }
}

/// A pole from the floor up to a box standing over head height.
fn stand(p: &mut Painter, f: &Frame, below: f32) {
    if f.at[1] > 0.3 {
        f.e.line(p, [f.at[0], 0.0, f.at[2]], f.pt([0.0, below, 0.0]), 0.018 * f.s, rgb(0x3a3d44));
        f.e.on_floor(p, [f.at[0], 0.0, f.at[2]], 0.3 * f.s, 0.9, rgb(0x15161a));
    }
}

/// A screen's glass: lit while its picture plays, dark at rest.
fn screen(o: &Out) -> u32 {
    if o.level > DARK { rgb(0x3a6ad0) } else { rgb(0x14161c) }
}

/// A flat patch facing up, on a top face.
fn plate_up(p: &mut Painter, f: &Frame, c: V, (w, d): (f32, f32), col: u32) {
    let q = [
        f.pt([c[0] - w, c[1], c[2] - d]),
        f.pt([c[0] + w, c[1], c[2] - d]),
        f.pt([c[0] + w, c[1], c[2] + d]),
        f.pt([c[0] - w, c[1], c[2] + d]),
    ];
    let mut flat = [(0.0f32, 0.0f32); 4];
    for (k, v) in q.iter().enumerate() {
        let Some(o) = f.e.at(*v) else { return };
        flat[k] = (o.0, o.1);
    }
    fill(p, f.e.r, &flat, col);
}

/// A small round knob or label on a top face.
fn cup_up(p: &mut Painter, f: &Frame, c: V, r: f32, col: u32) {
    let at = f.pt(c);
    let (u, v) = (f.dir([r * f.s, 0.0, 0.0]), f.dir([0.0, 0.0, r * f.s]));
    let mut flat = [(0.0f32, 0.0f32); 8];
    for (k, q) in flat.iter_mut().enumerate() {
        let a = k as f32 / 8.0 * std::f32::consts::TAU;
        let Some(o) = f.e.at(add(at, add(mul(u, a.cos()), mul(v, a.sin())))) else { return };
        *q = (o.0, o.1);
    }
    fill(p, f.e.r, &flat, col);
}
