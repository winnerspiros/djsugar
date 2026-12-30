//! The 3D stage: venue rooms, beams from each fixture's look and real pan/tilt travel,
//! an orbiting camera with presets, picking and dragging fixtures, and a preview render.

use crate::fixture::Kind;
use crate::patch::{Look, Patch};
use crate::place::Model;

type V = [f32; 3];

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V, k: f32) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: V) -> V {
    mul(a, 1.0 / dot(a, a).sqrt().max(1e-9))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Club,
    Stage,
    Festival,
    Bar,
    LivingRoom,
}

pub const TEMPLATES: [Template; 5] =
    [Template::Club, Template::Stage, Template::Festival, Template::Bar, Template::LivingRoom];

/// A room: width (x), height (y) and depth (z) in metres, centred on x and z, floor at 0.
/// The performer stands at -z, the crowd towards +z.
#[derive(Debug, Clone, PartialEq)]
pub struct Venue {
    pub name: &'static str,
    pub size: V,
    /// 0..1 haze density.
    pub haze: f32,
    /// Truss pipes as segment ends.
    pub truss: Vec<(V, V)>,
}

impl Venue {
    pub fn template(t: Template) -> Self {
        let (name, size, haze, rows): (_, V, _, &[(f32, f32)]) = match t {
            Template::Club => ("Club", [12.0, 4.5, 10.0], 0.55, &[(-3.0, 4.2), (1.0, 4.2)]),
            Template::Stage => ("Stage", [16.0, 8.0, 14.0], 0.45, &[(-5.0, 7.0), (-2.0, 7.0), (1.0, 7.0)]),
            Template::Festival => ("Festival", [30.0, 14.0, 26.0], 0.35, &[(-10.0, 12.5), (-6.0, 12.5), (-8.0, 4.0)]),
            Template::Bar => ("Bar", [8.0, 3.2, 6.0], 0.3, &[(-1.5, 3.0)]),
            Template::LivingRoom => ("Living room", [5.0, 2.6, 4.0], 0.15, &[(-1.2, 2.5)]),
        };
        let half = size[0] * 0.4;
        let truss = rows.iter().map(|&(z, y)| ([-half, y, z], [half, y, z])).collect();
        Self { name, size, haze, truss }
    }

    /// Where the template hangs `n` fixtures, spread along its truss rows.
    pub fn rig(&self, n: usize) -> Vec<V> {
        let rows = self.truss.len().max(1);
        (0..n)
            .map(|i| {
                let (a, b) = self.truss.get(i % rows).copied().unwrap_or(([0.0; 3], [0.0; 3]));
                let per = n.div_ceil(rows);
                let k = (i / rows) as f32 + 0.5;
                add(a, mul(sub(b, a), k / per as f32))
            })
            .collect()
    }

    fn inside(&self, p: V) -> V {
        let [w, h, d] = self.size;
        [p[0].clamp(-w / 2.0, w / 2.0), p[1].clamp(0.0, h), p[2].clamp(-d / 2.0, d / 2.0)]
    }
}

/// One fixture's light as drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beam {
    pub origin: V,
    pub dir: V,
    /// Half the cone's opening, radians.
    pub spread: f32,
    pub color: V,
    pub level: f32,
    pub gobo: u8,
    /// Pixel strips draw as a bar of cells along x instead of a cone.
    pub cells: u32,
}

/// Default travel in degrees when a library gives none.
const PAN: f32 = 540.0;
const TILT: f32 = 270.0;

/// Half the opening of a kind's beam, radians, at `zoom`.
fn kind_spread(kind: Kind, zoom: f32) -> f32 {
    match kind {
        Kind::MovingHead | Kind::Scanner => (2.5 + 18.0 * zoom).to_radians(),
        Kind::Laser => 0.4f32.to_radians(),
        Kind::Strobe => 60f32.to_radians(),
        _ => 18f32.to_radians(),
    }
}

/// The beams of a patch for its current looks. `time` (seconds) runs strobes.
pub fn beams(patch: &Patch, looks: &[Look], time: f32) -> Vec<Beam> {
    patch
        .fixtures
        .iter()
        .zip(looks)
        .map(|(f, l)| {
            let def = &f.definition;
            let moving = matches!(def.kind, Kind::MovingHead | Kind::Scanner | Kind::Laser);
            let (pan, tilt) = if moving {
                let p = l.pan * def.pan_degrees.unwrap_or(PAN).to_radians() / 2.0;
                let t = l.tilt * def.tilt_degrees.unwrap_or(TILT).to_radians() / 2.0;
                (if f.invert_pan { -p } else { p }, if f.invert_tilt { -t } else { t })
            } else {
                (0.0, 0.6)
            };
            let dir = f.pose.turn([tilt.sin() * pan.sin(), -tilt.cos(), tilt.sin() * pan.cos()]);
            let spread = match f.pose.model {
                Some(Model::Wash) => (8.0 + 22.0 * l.zoom).to_radians(),
                Some(Model::Blinder | Model::Strobe) => 60f32.to_radians(),
                Some(Model::Fresnel) => 12f32.to_radians(),
                Some(Model::Effect) => 35f32.to_radians(),
                _ => kind_spread(def.kind, l.zoom),
            };
            let flick = l.strobe <= 0.0 || (time * (2.0 + 18.0 * l.strobe)).fract() < 0.35;
            let cells = if def.kind == Kind::Bar {
                f.mode().channels.iter().filter(|c| c.function == crate::fixture::Function::Red).count().max(1) as u32
            } else {
                0
            };
            Beam {
                origin: f.position,
                dir: norm(dir),
                spread,
                color: l.color,
                level: if flick { l.dimmer.clamp(0.0, 1.0) } else { 0.0 },
                gobo: l.gobo,
                cells,
            }
        })
        .collect()
}

/// An orbiting camera around `target`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub target: V,
    /// Radians around y, 0 looking from the crowd towards the performer.
    pub yaw: f32,
    /// Radians above the horizon.
    pub pitch: f32,
    pub distance: f32,
    /// Vertical field of view, radians.
    pub fov: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Crowd,
    Booth,
    Top,
    Side,
}

impl Camera {
    pub fn preset(venue: &Venue, v: View) -> Self {
        let [w, h, d] = venue.size;
        let target = [0.0, h * 0.4, -d * 0.1];
        let (yaw, pitch, distance) = match v {
            View::Crowd => (0.0, 0.18, d * 0.75),
            View::Booth => (std::f32::consts::PI, 0.12, d * 0.45),
            View::Top => (0.0, 1.45, h * 2.2 + d * 0.3),
            View::Side => (std::f32::consts::FRAC_PI_2, 0.2, w * 0.7),
        };
        Self { target, yaw, pitch, distance, fov: 1.0 }
    }

    /// Turns by a drag of (dx, dy) radians and zooms by `scale`.
    pub fn orbit(&mut self, dx: f32, dy: f32, scale: f32) {
        self.yaw = (self.yaw + dx).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + dy).clamp(-0.2, 1.5);
        self.distance = (self.distance * scale).clamp(1.0, 80.0);
    }

    pub fn eye(&self) -> V {
        let (s, c) = self.yaw.sin_cos();
        let p = self.pitch.cos();
        add(self.target, mul([s * p, self.pitch.sin(), c * p], self.distance))
    }

    /// Where `p` falls in a `w` x `h` view and how far ahead of the eye; none behind it.
    pub fn project(&self, p: V, w: f32, h: f32) -> Option<(f32, f32, f32)> {
        let eye = self.eye();
        let fwd = norm(sub(self.target, eye));
        let right = norm(cross(fwd, [0.0, 1.0, 0.0]));
        let up = cross(right, fwd);
        let d = sub(p, eye);
        let z = dot(d, fwd);
        if z < 0.05 {
            return None;
        }
        let k = (self.fov / 2.0).tan();
        let u = dot(d, right) / (z * k * w / h.max(1.0));
        let v = dot(d, up) / (z * k);
        Some(((u + 1.0) * 0.5 * w, (1.0 - v) * 0.5 * h, z))
    }

    /// The ray through pixel (x, y) of a `w` x `h` view.
    pub fn ray(&self, x: f32, y: f32, w: u32, h: u32) -> (V, V) {
        let eye = self.eye();
        let fwd = norm(sub(self.target, eye));
        let right = norm(cross(fwd, [0.0, 1.0, 0.0]));
        let up = cross(right, fwd);
        let k = (self.fov / 2.0).tan();
        let u = (2.0 * x / w as f32 - 1.0) * k * w as f32 / h.max(1) as f32;
        let v = (1.0 - 2.0 * y / h.max(1) as f32) * k;
        (eye, norm(add(fwd, add(mul(right, u), mul(up, v)))))
    }
}

/// The fixture nearest a pointer ray, within half a metre of it.
pub fn pick(patch: &Patch, (o, d): (V, V)) -> Option<usize> {
    patch
        .fixtures
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let t = dot(sub(f.position, o), d);
            let miss = sub(f.position, add(o, mul(d, t)));
            (t > 0.0 && dot(miss, miss) < 0.25).then_some((t, i))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, i)| i)
}

/// Where a dragged fixture lands: the ray meets the plane at its hanging height.
pub fn drag(venue: &Venue, (o, d): (V, V), height: f32) -> Option<V> {
    if d[1].abs() < 1e-4 {
        return None;
    }
    let t = (height - o[1]) / d[1];
    (t > 0.0).then(|| venue.inside(add(o, mul(d, t))))
}

/// Light let through a gobo at (x, y) across the beam, each -1..1.
fn gobo(slot: u8, x: f32, y: f32) -> f32 {
    let r = (x * x + y * y).sqrt();
    let a = y.atan2(x);
    match slot % 6 {
        0 => 1.0,
        1 => {
            let k = (a * 6.0 / std::f32::consts::TAU).round() * std::f32::consts::TAU / 6.0;
            let c = [k.cos() * 0.55 - x, k.sin() * 0.55 - y];
            if c[0] * c[0] + c[1] * c[1] < 0.06 || r < 0.18 { 1.0 } else { 0.0 }
        }
        2 => f32::from(u8::from((x * 4.0).rem_euclid(1.0) < 0.5)),
        3 => f32::from(u8::from(r < 0.35 + 0.45 * (a * 5.0).cos().abs().powf(3.0))),
        4 => f32::from(u8::from((r * 5.0).rem_euclid(1.0) < 0.5)),
        _ => f32::from(u8::from(((x * 7.0).sin() * (y * 7.0).sin()) > -0.2)),
    }
}

impl Beam {
    /// Light this beam puts at `p`: 0 outside its cone, gobo-cut inside.
    fn at(&self, p: V) -> f32 {
        let to = sub(p, self.origin);
        let along = dot(to, self.dir);
        if along <= 0.05 || self.level <= 0.0 || self.cells > 0 {
            return 0.0;
        }
        let across = sub(to, mul(self.dir, along));
        let r = dot(across, across).sqrt() / (along * self.spread.tan());
        if r >= 1.0 {
            return 0.0;
        }
        let side = norm(cross(self.dir, if self.dir[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
        let up = cross(side, self.dir);
        let k = 1.0 / (along * self.spread.tan());
        let cut = gobo(self.gobo, dot(across, side) * k, dot(across, up) * k);
        let edge = (1.0 - r * r).min(1.0);
        self.level * cut * edge / (1.0 + 0.04 * along * along)
    }
}

/// How much detail a frame gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    /// Haze, shafts and gobos in 3D.
    Full,
    /// A flat plan from above with floor pools only, for a hot phone.
    Plan,
}

fn exit(venue: &Venue, o: V, d: V) -> f32 {
    let [w, h, dd] = venue.size;
    let lo = [-w / 2.0, 0.0, -dd / 2.0];
    let hi = [w / 2.0, h, dd / 2.0];
    (0..3)
        .filter(|&i| d[i].abs() > 1e-6)
        .map(|i| if d[i] > 0.0 { (hi[i] - o[i]) / d[i] } else { (lo[i] - o[i]) / d[i] })
        .filter(|t| *t > 0.0)
        .fold(f32::INFINITY, f32::min)
}

fn glow(o: V, d: V, p: V, size: f32) -> f32 {
    let t = dot(sub(p, o), d).max(0.0);
    let m = sub(p, add(o, mul(d, t)));
    let s = size * (1.0 + 0.02 * t);
    (s * s / (dot(m, m) + s * s * 0.15)).min(6.0) * 0.12
}

fn segment(o: V, d: V, a: V, b: V) -> f32 {
    let v = sub(b, a);
    let w = sub(o, a);
    let (k, c) = (dot(d, v), dot(v, v));
    let along = ((dot(v, w) - k * dot(d, w)) / (c - k * k).max(1e-6)).clamp(0.0, 1.0);
    glow(o, d, add(a, mul(v, along)), 0.05)
}

/// Renders the venue lit by the beams to `w` x `h` RGB bytes.
pub fn render(venue: &Venue, beams: &[Beam], cam: &Camera, w: u32, h: u32, detail: Detail) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    let plan = Camera { pitch: 1.5, yaw: 0.0, distance: venue.size[2].max(venue.size[0]) * 1.1, ..*cam };
    let cam = if detail == Detail::Plan { &plan } else { cam };
    let steps = 56;
    for y in 0..h {
        for x in 0..w {
            let (o, d) = cam.ray(x as f32 + 0.5, y as f32 + 0.5, w, h);
            let mut c = [0.0f32; 3];
            let t_end = exit(venue, o, d);
            if t_end.is_finite() {
                let hit = add(o, mul(d, t_end));
                let floor = hit[1] < 0.01;
                let base = if floor { 0.012 } else { 0.004 };
                let grid = if floor && ((hit[0].rem_euclid(1.0) < 0.03) || (hit[2].rem_euclid(1.0) < 0.03)) {
                    0.02
                } else {
                    0.0
                };
                c = [base + grid; 3];
                for b in beams {
                    let v = b.at(hit) * if floor { 1.4 } else { 0.9 };
                    c = add(c, mul(b.color, v));
                }
                if detail == Detail::Full && venue.haze > 0.0 {
                    let t0 = dot(sub(venue.inside(o), o), d).max(0.0);
                    let dt = (t_end - t0) / steps as f32;
                    let jitter = ((x * 7 + y * 13) % 5) as f32 / 5.0;
                    for i in 0..steps {
                        let p = add(o, mul(d, t0 + (i as f32 + jitter) * dt));
                        for b in beams {
                            let v = b.at(p);
                            if v > 0.0 {
                                c = add(c, mul(b.color, v * venue.haze * dt * 0.22));
                            }
                        }
                    }
                }
            }
            for (a, b) in &venue.truss {
                let v = segment(o, d, *a, *b) * 0.6;
                c = add(c, [v * 0.5, v * 0.5, v * 0.55]);
            }
            for b in beams {
                if b.cells > 0 {
                    for k in 0..b.cells {
                        let at = add(b.origin, [(k as f32 + 0.5) / b.cells as f32 - 0.5, -0.1, 0.0]);
                        c = add(c, mul(b.color, glow(o, d, at, 0.04) * (0.15 + b.level)));
                    }
                } else {
                    c = add(c, mul(add(b.color, [0.2; 3]), glow(o, d, b.origin, 0.09) * (0.1 + b.level)));
                }
            }
            out.extend(c.map(|v| ((1.0 - (-v * 1.6).exp()).powf(1.0 / 2.2) * 255.0) as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_projected_lies_on_the_ray_through_its_pixel() {
        let cam = Camera::preset(&Venue::template(Template::Club), View::Crowd);
        let (x, y, z) = cam.project([1.5, 2.0, -2.0], 800.0, 450.0).unwrap();
        let (o, d) = cam.ray(x, y, 800, 450);
        let back = add(o, mul(d, dot(sub([1.5, 2.0, -2.0], o), d)));
        assert!(dot(sub(back, [1.5, 2.0, -2.0]), sub(back, [1.5, 2.0, -2.0])) < 1e-4, "{back:?} {z}");
        assert!(cam.project(cam.eye(), 800.0, 450.0).is_none());
    }
    use crate::fixture::Definition;
    use std::sync::Arc;

    fn kind(k: Kind) -> Arc<Definition> {
        Arc::new(Definition {
            kind: k,
            pan_degrees: Some(540.0),
            tilt_degrees: Some(270.0),
            ..(*crate::patch::tests::rgbw_par()).clone()
        })
    }

    fn rig(venue: &Venue) -> Patch {
        let mut p = Patch::default();
        let spots = venue.rig(10);
        for (i, at) in spots.iter().enumerate() {
            let k = [Kind::MovingHead, Kind::MovingHead, Kind::Par, Kind::Bar, Kind::MovingHead][i % 5];
            let n = p.add(kind(k), 0, 0, format!("F{i}"));
            p.fixtures[n].position = *at;
        }
        p
    }

    #[test]
    fn pan_and_tilt_follow_the_fixture_travel() {
        let mut p = Patch::default();
        p.add(kind(Kind::MovingHead), 0, 0, "Head".into());
        let down = beams(&p, &[Look { dimmer: 1.0, ..Look::default() }], 0.0)[0];
        assert!(down.dir[1] < -0.99);
        let out = beams(&p, &[Look { dimmer: 1.0, tilt: 1.0 / 3.0, ..Look::default() }], 0.0)[0];
        assert!((out.dir[1] + 0.5f32.sqrt()).abs() < 1e-3, "a third of 135 degrees is 45");
        let turned = beams(&p, &[Look { dimmer: 1.0, tilt: 0.5, pan: 1.0 / 3.0, ..Look::default() }], 0.0)[0];
        assert!(turned.dir[0] > 0.5, "90 degrees of pan swings the beam sideways");
    }

    #[test]
    fn a_dragged_fixture_lands_under_the_pointer_and_is_picked_again() {
        let venue = Venue::template(Template::Club);
        let mut p = rig(&venue);
        let cam = Camera::preset(&venue, View::Crowd);
        let ray = cam.ray(400.0, 120.0, 960, 540);
        let at = drag(&venue, ray, 3.5).unwrap();
        p.fixtures[0].position = at;
        assert_eq!(pick(&p, ray), Some(0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_venues_render_lit_by_the_looks() {
        let dir = std::env::var("LIGHT_SHOTS").ok();
        for (n, t) in TEMPLATES.into_iter().enumerate() {
            let venue = Venue::template(t);
            let p = rig(&venue);
            let looks: Vec<Look> = (0..p.fixtures.len())
                .map(|i| Look {
                    dimmer: 1.0,
                    color: crate::fx::hue(i as f32 * 0.13 + n as f32 * 0.2),
                    pan: (i as f32 * 0.07) - 0.3,
                    tilt: 0.25 + 0.05 * (i % 3) as f32,
                    gobo: (i % 4) as u8,
                    zoom: 0.3,
                    ..Look::default()
                })
                .collect();
            let lit = beams(&p, &looks, 0.0);
            let dark = beams(&p, &vec![Look::default(); p.fixtures.len()], 0.0);
            let (w, h) = if dir.is_some() { (640, 360) } else { (96, 54) };
            for (view, detail) in [(View::Crowd, Detail::Full), (View::Side, Detail::Full), (View::Top, Detail::Plan)] {
                let cam = Camera::preset(&venue, view);
                let on = render(&venue, &lit, &cam, w, h, detail);
                let off = render(&venue, &dark, &cam, w, h, detail);
                let sum = |v: &[u8]| v.iter().map(|&b| u64::from(b)).sum::<u64>();
                assert!(sum(&on) > sum(&off) + u64::from(w * h), "{} {view:?} shows the light", venue.name);
                if let Some(d) = &dir {
                    let mut f = format!("P6 {w} {h} 255\n").into_bytes();
                    f.extend(on);
                    std::fs::write(format!("{d}/{}-{view:?}.ppm", venue.name.replace(' ', "")), f).unwrap();
                }
            }
        }
    }
}
