//! The 3D stage as a widget any page can hold: a dark room with a floor and truss, each fixture drawn as what
//! it is, and its light as soft beams in haze, pools on the floor and bloom on the lens, all added by the GPU;
//! a hot phone keeps the room with lighter haze, never a CPU picture (slow, and only a 96x54 smear).

use djsugar_light::patch::{Look, Patch};
use djsugar_light::place::{Model, Pose};
use djsugar_light::special::{self, Kind as Fx};
use djsugar_light::stage::{self, Beam, Camera, Venue, View};
use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use super::fade;
use crate::lights::spots::{self, Obj, Thing};

mod gear;
pub mod gizmo;
mod machines;
mod models;

type V = [f32; 3];

/// Pieces a beam is drawn in: each bounds only its stretch, so few pixels are touched.
const SLICES: usize = 4;
/// Light this dim is not drawn.
pub(crate) const DARK: f32 = 0.02;

/// What the stage shows: the room, the eye, the rig and what it puts out now.
/// Where the picked speaker sounds: from over `at` along `dir`, `wide` across (radians), carrying `reach`
/// metres.
#[derive(Clone, Copy, Debug)]
pub struct Cover {
    pub at: V,
    pub dir: V,
    pub wide: f32,
    pub reach: f32,
}

pub struct Stage<'a> {
    pub venue: &'a Venue,
    pub cam: Camera,
    pub patch: &'a Patch,
    pub looks: &'a [Look],
    /// The home lamps, a look each, hung as bulbs.
    pub lamps: &'a [Look],
    /// The lamp that is this phone's torch, drawn as the phone with its flash.
    pub phone: Option<usize>,
    /// Where everything stands and what it is drawn as; empty, each stands where it would by default.
    pub things: &'a [Thing],
    /// The picked speaker's coverage, drawn as a faint fan on the floor.
    pub cover: Option<Cover>,
    /// The thing picked on the stage, drawn with its handles.
    pub sel: Option<Obj>,
    /// The special effects as their engine reports them, and whether all are killed.
    pub fx: &'a [special::State],
    pub killed: bool,
    /// Seconds, for strobes.
    pub time: f32,
}

pub fn room(patch: &Patch) -> Venue {
    spots::room(patch.fixtures.len())
}

/// The nearest and farthest the eye comes, as shares of a preset's distance.
pub const ZOOM: (f32, f32) = (0.3, 2.5);

/// The eye for a room, turned and lifted by `orbit` and at `zoom` of a preset's distance.
pub fn eye(venue: &Venue, (yaw, pitch): (f32, f32), zoom: f32) -> Camera {
    let preset = Camera::preset(venue, View::Crowd);
    Camera { yaw, pitch, distance: preset.distance * zoom.clamp(ZOOM.0, ZOOM.1), ..preset }
}

/// The zoom after a spread by `by`, the fingers' gap now over then: spread twice as wide, the eye comes twice
/// as near; pinched, it backs off.
pub fn zoomed(zoom: f32, by: f32) -> f32 {
    (zoom / by.max(0.01)).clamp(ZOOM.0, ZOOM.1)
}

/// The camera presets as orbits: front, from above, from the side.
pub const VIEWS: [(&str, (f32, f32)); 3] = [("Front", (0.0, 0.2)), ("Top", (0.0, 1.2)), ("Side", (1.25, 0.25))];

/// One light in the room: its beam as the show sets it, what it is and how it stands.
struct Light {
    beam: Beam,
    model: Model,
    pose: Pose,
    /// A strip's or panel's zones in the lamp looks: the first and how many.
    zones: (u16, u16),
    /// The effect device it is, when it is one.
    fx: Option<usize>,
}

/// The light's colour at full strength, its brightest part 1, and how strong it is.
pub(crate) fn tone(c: V, k: f32) -> ([f32; 3], f32) {
    let top = c[0].max(c[1]).max(c[2]);
    if top <= 1e-4 { ([1.0; 3], 0.0) } else { (c.map(|v| v / top), k * top) }
}

/// A colour as the painter's word with `k` of it, 0..1.
pub(crate) fn colour(c: [f32; 3], k: f32) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    fade(rgb(b(c[0]) << 16 | b(c[1]) << 8 | b(c[2])), b(k))
}

/// How far a beam runs: to the floor, or as far as the room is deep when it points level or up.
fn reach(b: &Beam, depth: f32) -> f32 {
    if b.dir[1] < -0.01 { (-b.origin[1] / b.dir[1]).min(depth * 1.5) } else { depth }
}

/// Points along a beam from a lens `lens` metres from its axis to where it ends, each with its radius in
/// metres and its share of the length.
fn along(b: &Beam, lens: f32, depth: f32) -> [(V, f32, f32); SLICES + 1] {
    let len = reach(b, depth);
    let spot = lens + len * b.spread.tan();
    std::array::from_fn(|k| {
        let t = k as f32 / SLICES as f32;
        let p = [0, 1, 2].map(|i| b.origin[i] + b.dir[i] * len * t);
        (p, lens + (spot - lens) * t, t)
    })
}

/// Where a beam lands on the floor and the radius of its pool there; none when it never does.
fn pool(b: &Beam) -> Option<(V, f32)> {
    (b.dir[1] < -0.01).then(|| {
        let len = -b.origin[1] / b.dir[1];
        ([b.origin[0] + b.dir[0] * len, 0.0, b.origin[2] + b.dir[2] * len], 0.1 + len * b.spread.tan())
    })
}

/// The room as seen in `r`.
pub(crate) struct Eye<'a> {
    pub r: Rect,
    pub cam: &'a Camera,
    pub focal: f32,
    /// The height cords hang from.
    pub top: f32,
}

impl Eye<'_> {
    pub fn at(&self, v: V) -> Option<(f32, f32, f32)> {
        self.cam.project(v, self.r.w, self.r.h).map(|(x, y, z)| (self.r.x + x, self.r.y + y, z))
    }

    /// `m` metres at depth `z`, in pixels.
    pub fn size(&self, m: f32, z: f32) -> f32 {
        m / z * self.focal
    }

    fn clip(&self) -> [f32; 4] {
        [self.r.x, self.r.y, self.r.w, self.r.h]
    }

    /// How far `v` lies ahead of the eye, along where it looks.
    fn ahead(&self, v: V) -> f32 {
        let eye = self.cam.eye();
        let look = models::norm(models::sub(self.cam.target, eye));
        models::dot(models::sub(v, eye), look) - 0.15
    }

    /// The part of the polygon `pts` that lies ahead of the eye, on the screen.
    fn seen(&self, pts: &[V]) -> Vec<(f32, f32)> {
        let mut out = Vec::with_capacity(pts.len() + 2);
        for (n, &q) in pts.iter().enumerate() {
            let prev = pts[(n + pts.len() - 1) % pts.len()];
            let (a, b) = (self.ahead(prev), self.ahead(q));
            if (a >= 0.0) != (b >= 0.0) {
                out.push(models::add(prev, models::mul(models::sub(q, prev), a / (a - b))));
            }
            if b >= 0.0 {
                out.push(q);
            }
        }
        out.iter().filter_map(|&v| self.at(v).map(|q| (q.0, q.1))).collect()
    }

    /// A bar `m` metres thick from `a` to `b`, as one smooth strip whose width follows the depth; cut where it
    /// passes behind the eye.
    pub fn line(&self, p: &mut Painter, a: V, b: V, m: f32, c: u32) {
        let (ka, kb) = (self.ahead(a), self.ahead(b));
        if ka < 0.0 && kb < 0.0 {
            return;
        }
        let cut = |from: V, to: V, k: f32, l: f32| models::add(from, models::mul(models::sub(to, from), k / (k - l)));
        let (a, b) = (if ka < 0.0 { cut(a, b, ka, kb) } else { a }, if kb < 0.0 { cut(b, a, kb, ka) } else { b });
        let (Some(a), Some(b)) = (self.at(a), self.at(b)) else { return };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let n = dx.hypot(dy).max(1e-3);
        let (nx, ny) = (-dy / n, dx / n);
        let (wa, wb) = (self.size(m, a.2).clamp(0.6, 6.0) * 0.5, self.size(m, b.2).clamp(0.6, 6.0) * 0.5);
        let quad = [
            (a.0 + nx * wa, a.1 + ny * wa),
            (b.0 + nx * wb, b.1 + ny * wb),
            (b.0 - nx * wb, b.1 - ny * wb),
            (a.0 - nx * wa, a.1 - ny * wa),
        ];
        fill(p, self.r, &quad, c);
    }

    /// A circle of radius `m` lying on the floor about `c`, as a soft glow in perspective.
    pub fn on_floor(&self, p: &mut Painter, c: V, m: f32, heart: f32, col: u32) {
        let (Some(o), Some(u), Some(v)) = (self.at(c), self.at([c[0] + m, 0.0, c[2]]), self.at([c[0], 0.0, c[2] + m]))
        else {
            return;
        };
        p.halo((o.0, o.1), (u.0 - o.0, u.1 - o.1), (v.0 - o.0, v.1 - o.1), heart, col, self.clip());
    }

    /// A bright lens's flare: a long thin streak across it and a soft ghost mirrored through the view's middle,
    /// that only for the brightest.
    pub fn flare(&self, p: &mut Painter, c: V, k: f32, col: u32) {
        let Some(o) = self.at(c) else { return };
        let long = self.r.w * 0.18 * k;
        p.halo((o.0, o.1), (long, 0.0), (0.0, (long * 0.02).max(1.5)), 0.6, col, self.clip());
        if k < 0.6 {
            return;
        }
        let (mx, my) = (self.r.x + self.r.w * 0.5, self.r.y + self.r.h * 0.5);
        let g = self.r.h * 0.05 * k;
        p.halo((mx * 2.0 - o.0, my * 2.0 - o.1), (g, 0.0), (0.0, g), 0.0, fade(col, (col >> 24) / 5), self.clip());
    }

    /// A round glow of `m` metres about `c`, facing the eye.
    pub fn bloom(&self, p: &mut Painter, c: V, m: f32, heart: f32, col: u32) {
        if let Some(o) = self.at(c) {
            let k = self.size(m, o.2);
            p.halo((o.0, o.1), (k, 0.0), (0.0, k), heart, col, self.clip());
        }
    }
}

/// Where everything stands: what the stage was given, or each where it would by default.
fn placed(s: &Stage) -> Vec<Thing> {
    if !s.things.is_empty() {
        return s.things.to_vec();
    }
    let mut out: Vec<Thing> = s
        .patch
        .fixtures
        .iter()
        .enumerate()
        .map(|(i, f)| Thing {
            obj: Obj::Fixture(i as u16),
            at: f.position,
            pose: f.pose,
            model: spots::model_of(f),
            zones: (0, 0),
        })
        .collect();
    let hung = spots::bulbs(s.venue, s.lamps.len());
    for (i, at) in hung.into_iter().enumerate() {
        let (at, model) = if s.phone == Some(i) { ([at[0], 1.1, at[2]], Model::Phone) } else { (at, Model::Bulb) };
        out.push(Thing { obj: Obj::Lamp(i as u16), at, pose: Pose::default(), model, zones: (i as u16, 1) });
    }
    let front = spots::truss(s.venue, &s.patch.fixtures).into_iter().max_by(|a, b| a.0[2].total_cmp(&b.0[2]));
    let kinds: Vec<Fx> = s.fx.iter().map(|f| f.kind).collect();
    for (i, at) in spots::fx_spots(s.venue, front, &kinds).into_iter().enumerate() {
        let model = spots::fx_model(kinds[i]);
        out.push(Thing { obj: Obj::Fx(i as u16), at, pose: Pose::default(), model, zones: (0, 0) });
    }
    out
}

/// The light a thing puts out now.
fn light_of(s: &Stage, t: &Thing, beams: &[Beam]) -> Light {
    let base = Light {
        beam: Beam {
            origin: t.at,
            dir: t.pose.turn([0.0, -1.0, 0.0]),
            spread: 0.4,
            color: [1.0; 3],
            level: 0.0,
            gobo: 0,
            cells: 0,
        },
        model: t.model,
        pose: t.pose,
        zones: t.zones,
        fx: None,
    };
    match t.obj {
        Obj::Fixture(i) => match beams.get(usize::from(i)) {
            Some(b) if !machine(t.model) => Light { beam: *b, ..base },
            _ => base,
        },
        Obj::Lamp(_) => {
            let (z, n) = t.zones;
            let l = s.lamps.get(usize::from(z)).copied().unwrap_or_default();
            let flick = l.strobe <= 0.0 || (s.time * (2.0 + 18.0 * l.strobe)).fract() < 0.35;
            let mut level = if flick { l.dimmer.clamp(0.0, 1.0) } else { 0.0 };
            let mut color = l.color;
            if n > 1 {
                let zones = s.lamps.iter().skip(usize::from(z)).take(usize::from(n));
                let (sum, top) = zones.fold(([0.0f32; 3], 0.0f32), |(c, m), l| {
                    ([c[0] + l.color[0], c[1] + l.color[1], c[2] + l.color[2]], m.max(l.dimmer))
                });
                color = sum.map(|v| v / f32::from(n));
                level = if flick { top.clamp(0.0, 1.0) } else { 0.0 };
            }
            let (dir, spread) = match t.model {
                Model::Phone => (t.pose.turn([0.0, -0.15, 1.0]), 0.45),
                Model::KeyLight => (t.pose.turn([0.0, -0.2, 1.0]), 0.9),
                Model::Strip | Model::Panels => (t.pose.turn([0.0, 0.0, 1.0]), 1.2),
                _ => (t.pose.turn([0.0, -1.0, 0.0]), 1.2),
            };
            let color = if t.model == Model::Phone { [1.0; 3] } else { color };
            Light { beam: Beam { dir, spread, color, level, cells: u32::from(n), ..base.beam }, ..base }
        }
        Obj::Fx(i) => {
            let f = s.fx.get(usize::from(i));
            let on = f.is_some_and(|f| f.armed && !s.killed);
            let level = f.map_or(0.0, |f| if on { f.level.clamp(0.0, 1.0) } else { 0.0 });
            Light { beam: Beam { level, ..base.beam }, fx: Some(usize::from(i)), ..base }
        }
        Obj::Screen(_) | Obj::Gear(_) => base,
    }
}

/// Draws the stage in `r` on the GPU; `hot` leaves out the haze shafts, the costliest fill, and keeps the rest.
pub fn draw(p: &mut Painter, r: Rect, s: &Stage, hot: bool) {
    let beams = stage::beams(s.patch, s.looks, s.time);
    let rows = rows(s);
    let top = rows.iter().map(|t| t.0[1]).fold(s.venue.truss.last().map_or(s.venue.size[1], |t| t.0[1]), f32::max);
    let e = Eye { r, cam: &s.cam, focal: r.h / (2.0 * (s.cam.fov / 2.0).tan()), top };
    let things = placed(s);
    let lights: Vec<Light> = things.iter().map(|t| light_of(s, t, &beams)).collect();
    // A running smoke machine thickens the air; without one only the room's dust catches the light.
    let fog = s.fx.iter().filter(|f| f.kind == Fx::Hazer && f.armed && !s.killed).fold(0.0f32, |m, f| m.max(f.level));
    let air = air(s.venue.haze, fog);
    room_and_truss(p, &e, air, s, &lights, &rows);
    if let Some(c) = &s.cover {
        coverage(p, &e, c, s.venue.size);
    }
    // Light first, all of it added, then the bodies over it with the bloom on their lenses.
    for l in lights.iter().filter(|l| l.fx.is_none()) {
        floor_light(p, &e, l);
    }
    for l in lights.iter().filter(|l| !hot && l.fx.is_none() && beams_in_haze(l.model)) {
        cone(p, &e, l, air, s.venue.size[2]);
    }
    let mut order: Vec<usize> = (0..lights.len()).collect();
    let far = |i: &usize| e.at(lights[*i].beam.origin).map_or(f32::MAX, |q| q.2);
    order.sort_by(|a, b| far(b).total_cmp(&far(a)));
    for i in order {
        let l = &lights[i];
        let out = models::Out { dir: l.beam.dir, color: l.beam.color, level: l.beam.level, time: s.time, fog };
        let f = models::Frame { e: &e, at: l.beam.origin, pose: l.pose, s: l.pose.scale };
        let mut cells = [[0.0f32; 3]; 16];
        let n = cells_of(s, l, &mut cells);
        let lens = models::body(p, &f, l.model, &out, &cells[..n]);
        match l.fx.and_then(|k| s.fx.get(k)) {
            Some(fx) => effect(p, &e, fx, lens, l.beam.origin, s.time, s.killed),
            None => glow(p, &e, l, lens),
        }
    }
    if let Some(t) = s.sel.and_then(|o| things.iter().find(|t| t.obj == o)) {
        gizmo::draw(p, &e, t);
    }
}

/// How thick the air is, 0 to 1: a little of the room's own dust, the rest what the smoke machines put out.
fn air(room: f32, fog: f32) -> f32 {
    (room * 0.3 + fog.clamp(0.0, 1.0) * 0.7).min(1.0)
}

/// Whether a model is a machine that throws smoke, flame, sparks or confetti rather than light.
fn machine(m: Model) -> bool {
    matches!(m, Model::Smoke | Model::Hazer | Model::Flame | Model::Spark | Model::Confetti)
}

/// Whether a model's light shows as a shaft in the haze.
fn beams_in_haze(m: Model) -> bool {
    !matches!(m, Model::Bulb | Model::Strip | Model::Panels | Model::Lamp | Model::Bar | Model::MirrorBall)
}

/// The zone colours a strip or panel shows, into `out`; how many there are.
fn cells_of(s: &Stage, l: &Light, out: &mut [[f32; 3]; 16]) -> usize {
    let (z, n) = l.zones;
    if n < 2 {
        return 0;
    }
    let mut k = 0;
    for look in s.lamps.iter().skip(usize::from(z)).take(usize::from(n).min(16)) {
        out[k] = look.color.map(|c| c * look.dimmer.clamp(0.0, 1.0));
        k += 1;
    }
    k
}

/// The bloom and flare on a lit lens.
fn glow(p: &mut Painter, e: &Eye, l: &Light, lens: V) {
    let b = &l.beam;
    if b.level <= DARK
        || matches!(l.model, Model::Bulb | Model::Phone | Model::Strip | Model::Bar | Model::Panels | Model::MirrorBall)
    {
        return;
    }
    let (c, k) = tone(b.color, b.level);
    let (size, flare) = match l.model {
        Model::Strobe | Model::Blinder => (1.2, 0.6),
        Model::Wash | Model::Fresnel | Model::KeyLight => (0.6, 0.35),
        Model::Laser => (0.15, 0.2),
        _ => (0.4, 0.45),
    };
    e.bloom(p, lens, size * l.pose.scale, 0.5, colour(c, k));
    e.flare(p, lens, k, colour(c, k * flare));
}

/// The dark room: back wall, floor, faint metre lines, the haze's breath and the truss.
fn room_and_truss(p: &mut Painter, e: &Eye, air: f32, s: &Stage, lights: &[Light], rows: &[(V, V)]) {
    let r = e.r;
    let [w, h, d] = s.venue.size;
    p.gradient(r.x, r.y, r.w, r.h, 12.0, rgb(0x07080c), rgb(0x020203), 0.0, 0);
    let (x0, x1, z0, z1) = (-w / 2.0, w / 2.0, -d / 2.0, d / 2.0);
    for (quad, c) in [
        ([[x0, 0.0, z0], [x1, 0.0, z0], [x1, h, z0], [x0, h, z0]], rgb(0x0a0b10)),
        ([[x0, 0.0, z0], [x1, 0.0, z0], [x1, 0.0, z1], [x0, 0.0, z1]], rgb(0x0e0f14)),
    ] {
        let seen = e.seen(&quad);
        if seen.len() >= 3 {
            fill(p, r, &seen, c);
        }
    }
    let grid = fade(rgb(0xffffff), 0x06);
    let mut x = x0.ceil();
    while x <= x1 {
        e.line(p, [x, 0.0, z0], [x, 0.0, z1], 0.01, grid);
        x += 1.0;
    }
    let mut z = z0.ceil();
    while z <= z1 {
        e.line(p, [x0, 0.0, z], [x1, 0.0, z], 0.01, grid);
        z += 1.0;
    }
    let lit: Vec<&Light> = lights.iter().filter(|l| l.beam.level > DARK).collect();
    let mut mean = [0.0f32; 3];
    for l in &lit {
        (0..3).for_each(|k| mean[k] += l.beam.color[k] * l.beam.level / lit.len() as f32);
    }
    let (c, k) = tone(mean, air * 0.1);
    p.gradient(r.x, r.y, r.w, r.h * 0.8, 12.0, colour(c, k), 0, 0.0, 0);
    for &(a, b) in rows {
        truss(p, e, a, b, rgb(0x5a5e68));
    }
}

/// The truss rows: a patch hangs from its own, the lamps alone from the room's.
fn rows(s: &Stage) -> Vec<(V, V)> {
    spots::truss(s.venue, &s.patch.fixtures)
}

/// A box truss from `a` to `b`: four chords and the lacing between them.
fn truss(p: &mut Painter, e: &Eye, a: V, b: V, c: u32) {
    const HALF: f32 = 0.15;
    for [dy, dz] in [[-HALF, -HALF], [-HALF, HALF], [HALF, -HALF], [HALF, HALF]] {
        e.line(p, [a[0], a[1] + dy, a[2] + dz], [b[0], b[1] + dy, b[2] + dz], 0.035, c);
    }
    let lace = fade(c, 0xa0);
    let n = ((b[0] - a[0]) / (HALF * 2.0)).ceil().max(1.0) as usize;
    let step = (b[0] - a[0]) / n as f32;
    for k in 0..n {
        let (x, nx) = (a[0] + step * k as f32, a[0] + step * (k + 1) as f32);
        let (lo, hi) = if k % 2 == 0 { (-HALF, HALF) } else { (HALF, -HALF) };
        e.line(p, [x, a[1] + lo, a[2] + HALF], [nx, a[1] + hi, a[2] + HALF], 0.02, lace);
        e.line(p, [x, a[1] - HALF, a[2] + lo], [nx, a[1] - HALF, a[2] + hi], 0.02, lace);
    }
}

/// The picked speaker's coverage: a faint fan on the floor from under it, its edges brighter, kept inside the
/// room.
fn coverage(p: &mut Painter, e: &Eye, c: &Cover, room: V) {
    const N: usize = 12;
    let (hx, hz) = (room[0] * 0.5, room[2] * 0.5);
    let foot = [c.at[0].clamp(-hx, hx), 0.01, c.at[2].clamp(-hz, hz)];
    let base = c.dir[0].atan2(c.dir[2]);
    let wide = c.wide.min(std::f32::consts::TAU);
    let edge = |a: f32| {
        let (s, co) = (base + a).sin_cos();
        let wall = |v: f32, at: f32, half: f32| if v.abs() < 1e-4 { f32::MAX } else { ((half * v.signum()) - at) / v };
        let t = c.reach.min(wall(s, foot[0], hx)).min(wall(co, foot[2], hz)).max(0.0);
        [foot[0] + s * t, 0.01, foot[2] + co * t]
    };
    let Some(o) = e.at(foot) else { return };
    // Three fans, each shorter, so the cover is strongest near the speaker and fades toward its reach.
    for share in [1.0, 0.6, 0.3] {
        let mut last = None;
        for i in 0..=N {
            let a = -wide / 2.0 + wide * i as f32 / N as f32;
            let end = edge(a);
            let end = [foot[0] + (end[0] - foot[0]) * share, 0.01, foot[2] + (end[2] - foot[2]) * share];
            let q = e.at(end).map(|v| (v.0, v.1));
            if let (Some(a), Some(b)) = (last, q) {
                fill(p, e.r, &[(o.0, o.1), a, b], fade(rgb(0x4aa8ff), 0x0a));
            }
            last = q;
        }
    }
    let line = fade(rgb(0x4aa8ff), 0x90);
    for a in [-wide / 2.0, wide / 2.0] {
        e.line(p, foot, edge(a), 0.012, line);
    }
}

/// The pool a light lays on the floor, and its blur in the floor's gloss under the lens.
fn floor_light(p: &mut Painter, e: &Eye, l: &Light) {
    let b = &l.beam;
    if b.level <= DARK {
        return;
    }
    let (c, k) = tone(b.color, b.level);
    match l.model {
        Model::Bulb | Model::Lamp | Model::MirrorBall => {
            e.on_floor(p, [b.origin[0], 0.0, b.origin[2]], b.origin[1].max(0.6) * 1.4, 0.15, colour(c, k * 0.35))
        }
        Model::Strip | Model::Bar | Model::Panels => {
            e.on_floor(p, [b.origin[0], 0.0, b.origin[2] + 0.3], 1.2, 0.1, colour(c, k * 0.25))
        }
        _ => {
            if let Some((at, rad)) = pool(b) {
                // A beam grazing the floor spreads its light over a wide stretch, so the stretch is dimmer.
                let spread = (1.5 / rad).min(1.0).powi(2);
                e.on_floor(p, at, rad * 1.3, 0.45, colour(c, k * 0.55 * spread));
            }
        }
    }
    e.bloom(p, [b.origin[0], -b.origin[1], b.origin[2]], 0.35, 0.3, colour(c, k * 0.18));
}

/// A light's beam in haze, in slices that each bound only their stretch.
fn cone(p: &mut Painter, e: &Eye, l: &Light, haze: f32, depth: f32) {
    let b = &l.beam;
    if b.level <= DARK {
        return;
    }
    let (c, k) = tone(b.color, b.level);
    // Narrow beams pack their light tighter, so they read brighter.
    let dense = (0.3 / b.spread.max(0.01)).sqrt().clamp(0.7, 2.2);
    let strength = k * (0.08 + haze * 0.9) * dense;
    for w in along(b, 0.08, depth).windows(2) {
        let ((pa, ra, ta), (pb, rb, tb)) = (w[0], w[1]);
        let (Some(a), Some(z)) = (e.at(pa), e.at(pb)) else { continue };
        // Light right by the eye fades, so a beam through the camera does not fill the view.
        let near = ((a.2.min(z.2) - 0.6) / 1.5).clamp(0.0, 1.0);
        let (wa, wb) = (e.size(ra, a.2).max(1.0), e.size(rb, z.2).max(1.0));
        p.beam((a.0, a.1), (z.0, z.1), (wa, wb), (ta, tb), colour(c, strength * near), e.clip());
    }
}

/// A number in 0..1 that looks random, the same for the same seed.
fn grain(n: u32) -> f32 {
    let x = n.wrapping_mul(0x9e37_79b9) ^ n >> 15;
    (x.wrapping_mul(0x85eb_ca6b) >> 8) as f32 / (1u32 << 24) as f32
}

/// Where a particle of a fountain is `age` seconds after it left: thrown up at `up` m/s, out at `out` m/s
/// along `turn` radians, and pulled down by gravity.
fn thrown(from: V, turn: f32, up: f32, out: f32, age: f32) -> V {
    let (s, c) = turn.sin_cos();
    [from[0] + c * out * age, from[1] + up * age - 4.9 * age * age, from[2] + s * out * age]
}

/// A special effect's machine and, running, what it puts out: laser fans, flashes, smoke, flame, sparks and
/// confetti. Unarmed it is dimmed with a lock; killed, a red ring says so.
fn effect(p: &mut Painter, e: &Eye, f: &special::State, nozzle: V, at: V, t: f32, killed: bool) {
    let Some(o) = e.at(at) else { return };
    let px = |m: f32| e.size(m, o.2).max(1.5);
    let on = f.level > DARK && f.armed && !killed;
    let k = f.level.clamp(0.0, 1.0);
    let (bw, bh) = (px(0.2), px(0.12));
    let floor = at[1] < 0.5;
    let top = if floor { o.1 - bh * 2.0 } else { o.1 - bh };
    match f.kind {
        Fx::Laser if on => {
            // A fan of thin beams sweeping; patterns past the first spread into a sheet.
            let hue = [[0.1, 1.0, 0.2], [1.0, 0.1, 0.1], [0.2, 0.4, 1.0], [1.0, 0.2, 0.9]][usize::from(f.pattern) % 4];
            let n = if f.pattern % 2 == 1 { 15 } else { 7 };
            let sweep = (t * (0.6 + f32::from(f.pattern % 5) * 0.2)).sin() * 0.5;
            for i in 0..n {
                let a = sweep + (i as f32 / (n - 1) as f32 - 0.5) * 1.1;
                let dir = [a.sin(), -0.06 - 0.1 * (t * 0.7 + i as f32).sin().abs(), a.cos()];
                let end = [0, 1, 2].map(|j| nozzle[j] + dir[j] * 6.0);
                if let (Some(s0), Some(s1)) = (e.at(nozzle), e.at(end)) {
                    let w = (e.size(0.008, s0.2).max(1.0), e.size(0.06, s1.2).max(1.2));
                    let a = if n > 10 { 0.5 } else { 1.0 };
                    p.beam((s0.0, s0.1), (s1.0, s1.1), w, (0.0, 0.6), colour(hue, k * a), e.clip());
                }
            }
            e.bloom(p, nozzle, 0.25, 0.7, colour(hue, k));
        }
        Fx::Strobe if on => {
            // A flash lights the whole room for its instant.
            let flash = if (t * 12.0).fract() < 0.4 { k } else { 0.0 };
            p.rect(o.0 - bw * 0.85, o.1 - bh * 0.6, bw * 1.7, bh * 1.2, bh * 0.2, colour([1.0; 3], 0.3 + flash * 0.7));
            if flash > 0.0 {
                let r = e.r;
                let mid = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                p.halo(mid, (r.w * 0.75, 0.0), (0.0, r.h * 0.9), 0.0, colour([0.9, 0.95, 1.0], flash * 0.16), e.clip());
                e.bloom(p, at, 1.5, 0.6, colour([1.0; 3], flash));
                e.flare(p, at, flash, colour([1.0; 3], flash * 0.6));
            }
        }
        Fx::Hazer if on => {
            // Puffs drift out of the nozzle and spread as they go.
            for i in 0..10u32 {
                let age = (t * 0.25 + grain(i)).fract();
                let drift = [at[0] + (grain(i + 50) - 0.5) * 2.0 * age, 0.3 + age * 1.2, at[2] - age * 3.0];
                let size = 0.4 + age * 1.6;
                e.bloom(p, drift, size, 0.0, colour([0.7, 0.72, 0.8], k * 0.12 * (1.0 - age)));
            }
        }
        Fx::Flame if on => {
            // Layered tongues, each flickering on its own beat, yellow at the root and red above.
            for i in 0..7u32 {
                let lift = i as f32 / 6.0;
                let flick = 0.75 + 0.25 * (t * (11.0 + i as f32 * 3.7) + grain(i) * 6.0).sin();
                let sway = (t * 5.0 + i as f32).sin() * 0.08 * lift;
                let c = [1.0, 0.85 - lift * 0.6, 0.35 - lift * 0.3];
                let at = [nozzle[0] + sway, nozzle[1] + lift * 2.2 * k * flick, nozzle[2]];
                let Some(q) = e.at(at) else { continue };
                let (fw, fh) = (e.size(0.4 - lift * 0.15, q.2), e.size(0.8 - lift * 0.2, q.2) * flick);
                p.halo((q.0, q.1), (fw, 0.0), (0.0, fh), 0.4, colour(c, k * flick * (1.0 - lift * 0.5)), e.clip());
            }
            e.on_floor(p, [at[0], 0.0, at[2]], 2.5, 0.2, colour([1.0, 0.5, 0.15], k * 0.5));
        }
        Fx::Spark if on => {
            // A fountain: each spark a short streak along its path, cooling from white to amber as it falls.
            for i in 0..48u32 {
                let age = (t * 0.9 + grain(i)).fract() * 1.1;
                let (turn, up, out) =
                    (grain(i + 99) * std::f32::consts::TAU, 4.0 + grain(i + 7) * 1.5, 0.3 + grain(i + 3) * 0.5);
                let now = thrown(nozzle, turn, up * k, out, age);
                let was = thrown(nozzle, turn, up * k, out, (age - 0.04).max(0.0));
                if now[1] < 0.0 {
                    continue;
                }
                let c = [1.0, 0.95 - age * 0.4, 0.75 - age * 0.6];
                if let (Some(a), Some(b)) = (e.at(was), e.at(now)) {
                    p.beam((a.0, a.1), (b.0, b.1), (1.0, 1.4), (0.6, 0.0), colour(c, (1.2 - age) * k), e.clip());
                }
            }
            e.bloom(p, nozzle, 0.4, 0.6, colour([1.0, 0.85, 0.6], k));
            e.on_floor(p, [at[0], 0.0, at[2]], 1.6, 0.3, colour([1.0, 0.7, 0.3], k * 0.35));
        }
        Fx::Confetti if on => {
            // A burst thrown high that flutters down, each piece turning its face to the light and away.
            let hues = [[1.0, 0.2, 0.5], [0.2, 0.7, 1.0], [1.0, 0.85, 0.1], [0.3, 1.0, 0.4], [1.0; 3]];
            for i in 0..70u32 {
                let age = (t * 0.2 + grain(i) * 0.15).fract() * 5.0;
                let turn = grain(i + 11) * std::f32::consts::TAU;
                let rise = thrown(nozzle, turn, 9.0, 1.2 + grain(i + 5) * 1.5, age.min(0.9));
                let fall = (age - 0.9).max(0.0);
                let at = [rise[0] + (t * 2.0 + i as f32).sin() * 0.2 * fall, (rise[1] - fall * 0.8).max(0.0), rise[2]];
                let Some(q) = e.at(at) else { continue };
                let face = (t * 7.0 + i as f32).sin().abs();
                let (w, h) = (e.size(0.03, q.2).max(1.0), e.size(0.03, q.2).max(1.0) * (0.2 + face));
                p.rect(q.0 - w, q.1 - h, w * 2.0, h * 2.0, 0.0, colour(hues[i as usize % 5], 0.9));
            }
        }
        _ => {}
    }
    if !f.armed {
        lock(p, o.0 + bw, top, px(0.06).max(6.0));
    }
    if killed {
        p.outlined(o.0 - bw - 3.0, top - 3.0, bw * 2.0 + 6.0, bh * 2.0 + 6.0, bh * 0.4, 0, 2.0, rgb(0xff3040));
    }
}

/// A small padlock with its top left corner by (`x`, `y`), `u` wide.
fn lock(p: &mut Painter, x: f32, y: f32, u: f32) {
    let c = rgb(0xffc040);
    p.arc(x, y - u * 0.1, u * 0.35, u * 0.14, 0.75, 0.5, c);
    p.rect(x - u * 0.5, y, u, u * 0.8, u * 0.15, c);
}

/// A convex shape cut to `r` and laid as a fan of triangles.
pub(crate) fn fill(p: &mut Painter, r: Rect, pts: &[(f32, f32)], c: u32) {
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
    // Solid faces each grow by a hair, so the soft edges of the triangles that meet inside them leave no seam.
    let grow = if c >> 24 == 0xff { 0.4 } else { 0.0 };
    for n in 1..poly.len() - 1 {
        let t = [poly[0], poly[n], poly[n + 1]];
        let mid = ((t[0].0 + t[1].0 + t[2].0) / 3.0, (t[0].1 + t[1].1 + t[2].1) / 3.0);
        p.tri(
            t.map(|(x, y)| {
                let l = (x - mid.0).hypot(y - mid.1).max(1e-3);
                (x + (x - mid.0) / l * grow, y + (y - mid.1) / l * grow)
            }),
            0.0,
            c,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(spread: f32) -> Beam {
        Beam { origin: [1.0, 4.0, 0.0], dir: [0.0, -1.0, 0.0], spread, color: [1.0; 3], level: 1.0, gobo: 0, cells: 0 }
    }

    #[test]
    fn a_spread_brings_the_eye_nearer_and_never_past_its_bounds() {
        let venue = room(&Patch::default());
        let far = eye(&venue, VIEWS[0].1, 1.0).distance;
        assert!((eye(&venue, VIEWS[0].1, zoomed(1.0, 2.0)).distance - far * 0.5).abs() < 1e-4);
        assert_eq!(zoomed(1.0, 100.0), ZOOM.0);
        assert_eq!(zoomed(1.0, 0.0), ZOOM.1);
        assert_eq!(eye(&venue, VIEWS[0].1, 9.0).distance, far * ZOOM.1);
    }

    #[test]
    fn colours_are_full_strength_with_their_level_apart() {
        assert_eq!(tone([0.5, 0.25, 0.0], 1.0), ([1.0, 0.5, 0.0], 0.5));
        assert_eq!(tone([0.0; 3], 1.0).1, 0.0, "black is no light");
        assert_eq!(colour([1.0, 0.5, 0.0], 1.0), rgb(0xff7f00));
        assert_eq!(colour([1.0; 3], 0.0).to_le_bytes()[3], 0, "none of it is clear");
    }

    #[test]
    fn a_beam_runs_from_its_lens_to_the_floor_and_widens() {
        let b = down(0.2);
        let pts = along(&b, 0.08, 10.0);
        assert_eq!(pts[0], ([1.0, 4.0, 0.0], 0.08, 0.0));
        let (end, r, t) = pts[SLICES];
        assert!(end[1].abs() < 1e-5 && (end[0] - 1.0).abs() < 1e-5 && t == 1.0, "ends on the floor under it");
        assert!((r - (0.08 + 4.0 * 0.2f32.tan())).abs() < 1e-5);
        assert!(pts.windows(2).all(|w| w[1].1 > w[0].1 && w[1].2 > w[0].2), "wider and further each step");
        let (at, rad) = pool(&b).unwrap();
        assert!(at[1] == 0.0 && (rad - (0.1 + 4.0 * 0.2f32.tan())).abs() < 1e-5);
    }

    #[test]
    fn a_beam_aimed_up_reaches_across_the_room_and_lays_no_pool() {
        let b = Beam { dir: [0.0, 0.5f32.sin(), 0.5f32.cos()], ..down(0.1) };
        assert_eq!(reach(&b, 8.0), 8.0);
        assert!(pool(&b).is_none());
        let flat = Beam { origin: [0.0, 0.5, 0.0], dir: [0.0, -0.02, 1.0], ..down(0.1) };
        assert_eq!(reach(&flat, 8.0), 12.0, "a nearly level beam stops at half again the room's depth");
    }

    #[test]
    fn bulbs_hang_in_a_row_over_head_height_in_the_room() {
        let v = Venue::template(djsugar_light::stage::Template::Bar);
        let one = spots::bulbs(&v, 1);
        assert!(one.len() == 1 && one[0][0] == 0.0, "one bulb hangs in the middle");
        assert!(one[0][1] >= 1.6 && one[0][1] < v.size[1]);
        let many = spots::bulbs(&v, 6);
        assert!(many.windows(2).all(|w| w[1][0] > w[0][0]), "left to right");
        assert!(many.iter().all(|b| b[0].abs() <= v.size[0] / 2.0), "inside the room");
        assert!((many[0][0] + many[5][0]).abs() < 1e-5, "centred");
    }

    #[test]
    fn fixtures_are_drawn_as_what_they_are() {
        let patch = crate::lights::Lights::default().patch;
        let venue = room(&patch);
        let st = Stage {
            venue: &venue,
            cam: eye(&venue, VIEWS[0].1, 1.0),
            patch: &patch,
            looks: &[],
            lamps: &[Look::default()],
            phone: Some(0),
            things: &[],
            cover: None,
            sel: None,
            fx: &[],
            killed: false,
            time: 0.0,
        };
        let things = placed(&st);
        assert_eq!(things.len(), patch.fixtures.len() + 1);
        assert_eq!(things.last().unwrap().model, Model::Phone, "the torch is drawn as the phone");
        assert!(things.iter().take(patch.fixtures.len()).all(|t| t.model != Model::Phone && t.model != Model::Bulb));
        assert!(
            room(&Patch::default()).size[0] < Venue::template(djsugar_light::stage::Template::Stage).size[0],
            "lamps get a small room"
        );
    }

    #[test]
    fn a_lit_bulb_lays_its_light_inside_the_view() {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(1.0);
        let patch = Patch::default();
        let venue = room(&patch);
        let lamps = [Look { dimmer: 1.0, color: [1.0, 0.4, 0.1], ..Look::default() }];
        let r = Rect::new(10.0, 20.0, 600.0, 300.0);
        let cam = eye(&venue, VIEWS[0].1, 1.0);
        let st = Stage {
            venue: &venue,
            cam,
            patch: &patch,
            looks: &[],
            lamps: &lamps,
            phone: None,
            things: &[],
            cover: None,
            sel: None,
            fx: &[],
            killed: false,
            time: 0.0,
        };
        draw(&mut p, r, &st, false);
        let light: Vec<_> = p.quads().iter().filter(|q| q.radial < -6.5).collect();
        assert!(light.len() >= 4, "a pool, its gloss and two blooms: {}", light.len());
        for q in light {
            let [x, y, w, h] = q.rect;
            assert!(x >= r.x && y >= r.y && x + w <= r.x + r.w + 0.01 && y + h <= r.y + r.h + 0.01, "{q:?}");
        }
    }

    #[test]
    fn a_hot_phone_still_gets_the_room_in_3d_not_a_picture() {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(1.0);
        let patch = Patch::default();
        let venue = room(&patch);
        let lamps = [Look { dimmer: 1.0, color: [0.2, 0.6, 1.0], ..Look::default() }];
        let st = Stage {
            venue: &venue,
            cam: eye(&venue, VIEWS[0].1, 1.0),
            patch: &patch,
            looks: &[],
            lamps: &lamps,
            phone: None,
            things: &[],
            cover: None,
            sel: None,
            fx: &[],
            killed: false,
            time: 0.0,
        };
        draw(&mut p, Rect::new(0.0, 0.0, 640.0, 360.0), &st, true);
        assert!(p.quads().len() > 20, "the room, the bulb and its light drawn: {}", p.quads().len());
        assert!(p.quads().iter().any(|q| q.radial < -6.5), "the bulb's light still lands");
    }

    #[test]
    fn effects_stand_on_the_truss_or_the_stage_front_in_rows() {
        let v = Venue::template(djsugar_light::stage::Template::Stage);
        let fx: Vec<special::State> = [Fx::Laser, Fx::Flame, Fx::Flame, Fx::Strobe]
            .map(|kind| special::State { name: String::new(), kind, armed: true, level: 0.0, pattern: 0 })
            .into();
        let kinds: Vec<Fx> = fx.iter().map(|f| f.kind).collect();
        let at = spots::fx_spots(&v, v.truss.last().copied(), &kinds);
        assert!(at[0][1] > 3.0 && at[3][1] > 3.0, "lasers and strobes hang high");
        assert!(at[1][1] == 0.0 && at[2][1] == 0.0 && at[1][0] < at[2][0], "machines stand on the floor in a row");
        assert!(at.iter().all(|p| p[0].abs() < v.size[0] / 2.0 && p[2].abs() < v.size[2] / 2.0), "inside the room");
    }

    #[test]
    fn the_air_is_clear_without_smoke_and_thickens_with_it() {
        let clear = air(0.45, 0.0);
        assert!(clear < 0.2, "only dust: {clear}");
        assert!(air(0.45, 1.0) > clear * 4.0 && air(1.0, 1.0) <= 1.0);
    }

    #[test]
    fn sparks_fly_up_and_fall_back_and_grain_stays_in_range() {
        let from = [0.0, 0.2, 0.0];
        assert_eq!(thrown(from, 0.0, 5.0, 1.0, 0.0), from);
        let up = thrown(from, 0.0, 5.0, 1.0, 0.3);
        let down = thrown(from, 0.0, 5.0, 1.0, 1.2);
        assert!(up[1] > from[1] && down[1] < from[1] && down[0] > up[0], "up, out and back down");
        assert!((0..1000).map(grain).all(|g| (0.0..1.0).contains(&g)));
        assert_ne!(grain(1), grain(2));
    }

    #[test]
    fn unarmed_or_killed_effects_put_out_nothing() {
        let venue = Venue::template(djsugar_light::stage::Template::Stage);
        let r = Rect::new(0.0, 0.0, 800.0, 400.0);
        let light = |armed: bool, killed: bool| {
            let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            p.begin(1.0);
            let fx: Vec<special::State> =
                Fx::ALL.map(|kind| special::State { name: String::new(), kind, armed, level: 1.0, pattern: 0 }).into();
            let patch = Patch::default();
            let cam = eye(&venue, VIEWS[0].1, 1.0);
            let st = Stage {
                venue: &venue,
                cam,
                patch: &patch,
                looks: &[],
                lamps: &[],
                phone: None,
                things: &[],
                cover: None,
                sel: None,
                fx: &fx,
                killed,
                time: 0.3,
            };
            draw(&mut p, r, &st, false);
            p.quads().iter().filter(|q| q.radial < -6.5 && q.fill & 0xff_ffff != 0).count()
        };
        assert!(light(true, false) > 50, "armed and running, lasers, flame and sparks light the room");
        assert_eq!(light(false, false), 0, "unarmed, nothing");
        assert_eq!(light(true, true), 0, "killed, nothing");
    }

    /// The club layout's gear drawn from the crowd, and the same far off and near, in painter quads.
    fn gear_quads(distance: f32) -> usize {
        let venue = Venue::template(djsugar_light::stage::Template::Stage);
        let things: Vec<Thing> = crate::lights::room::Layout::ClubPa
            .gear(venue.size)
            .iter()
            .enumerate()
            .map(|(i, g)| Thing { obj: Obj::Gear(i as u16), at: g.at, pose: g.pose, model: g.model(), zones: (0, 0) })
            .collect();
        quads_of(&things, Camera { distance, ..eye(&venue, VIEWS[0].1, 1.0) })
    }

    /// The effect machines in a row, in painter quads past the empty room's, seen from `distance` away.
    fn machine_quads(distance: f32) -> usize {
        let cam = Camera { distance, ..CLOSE };
        quads_of(&machines(), cam) - quads_of(&[], cam)
    }

    /// Close on the machines' row.
    const CLOSE: Camera = Camera { target: [0.0, 0.6, 0.5], yaw: 0.0, pitch: 0.25, distance: 4.2, fov: 1.0 };

    fn machines() -> Vec<Thing> {
        [Model::Smoke, Model::Hazer, Model::Flame, Model::Spark, Model::Confetti]
            .into_iter()
            .enumerate()
            .map(|(i, model)| Thing {
                obj: Obj::Gear(i as u16),
                at: [-2.0 + i as f32, 0.0, 0.5],
                pose: Pose { model: Some(model), ..Pose::default() },
                model,
                zones: (0, 0),
            })
            .collect()
    }

    fn quads_of(things: &[Thing], cam: Camera) -> usize {
        let venue = Venue::template(djsugar_light::stage::Template::Stage);
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(2.0);
        let patch = Patch::default();
        let st = Stage {
            venue: &venue,
            cam,
            patch: &patch,
            looks: &[],
            lamps: &[],
            phone: None,
            things,
            cover: None,
            sel: None,
            fx: &[],
            killed: false,
            time: 0.0,
        };
        draw(&mut p, Rect::new(0.0, 0.0, 1170.0, 540.0), &st, false);
        p.quads().len()
    }

    #[test]
    fn a_club_of_gear_stays_within_a_phones_budget_and_far_gear_is_drawn_simply() {
        let preset = eye(&Venue::template(djsugar_light::stage::Template::Stage), VIEWS[0].1, 1.0).distance;
        let (near, seen, far) = (gear_quads(preset * 0.4), gear_quads(preset), gear_quads(preset * 2.5));
        assert!(seen < 2500, "the club from the crowd: {seen}");
        assert!(near < 4000, "close up: {near}");
        assert!(far * 2 < seen, "far off {far} against {seen}");
    }

    #[test]
    fn effect_machines_are_drawn_in_full_close_up_and_simply_far_off() {
        let (near, far) = (machine_quads(CLOSE.distance), machine_quads(CLOSE.distance * 8.0));
        assert!(near < 1200, "close up: {near}");
        assert!(far * 2 < near, "far off {far} against {near}");
    }

    /// The stage as pictures at the phone's landscape size, written where STAGE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shots() {
        let Ok(dir) = std::env::var("STAGE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let mut l = crate::lights::Lights::default();
        let warm = Look { dimmer: 1.0, color: [1.0, 0.62, 0.28], ..Look::default() };
        let rig = |l: &mut crate::lights::Lights| {
            for (k, n) in [(0, 4), (1, 4), (3, 2), (2, 1)] {
                for i in 0..n {
                    let x = -4.5 + 9.0 * (i as f32 + 0.5) / n as f32;
                    l.add_starter(k, [x, [4.0, 6.0, 2.2, 6.2][k], [0.0, -2.0, -4.5, -2.0][k]], 0);
                }
            }
            let hues = [[1.0, 0.1, 0.6], [0.1, 0.4, 1.0], [0.2, 1.0, 0.7], [1.0, 0.5, 0.0]];
            (0..l.patch.fixtures.len())
                .map(|i| Look {
                    dimmer: 1.0,
                    color: hues[i % 4],
                    pan: (i as f32 * 0.7).sin() * 0.6,
                    tilt: 0.35 + (i as f32 * 1.3).cos() * 0.25,
                    zoom: 0.2,
                    ..Look::default()
                })
                .collect::<Vec<_>>()
        };
        let looks = rig(&mut l);
        let (w, h, scale) = (2340u32, 1080u32, 2.0f32);
        let effects: Vec<special::State> = Fx::ALL
            .iter()
            .chain(&[Fx::Flame, Fx::Laser])
            .enumerate()
            .map(|(i, &kind)| special::State {
                name: kind.label().into(),
                kind,
                armed: i != 7,
                level: 1.0,
                pattern: i as u8,
            })
            .collect();
        let shots: [(&str, bool, (f32, f32)); 5] = [
            ("bulb", false, (0.5, 0.35)),
            ("rig", true, (0.5, 0.35)),
            ("rig_front", true, VIEWS[0].1),
            ("rig_top", true, VIEWS[1].1),
            ("fx", true, VIEWS[0].1),
        ];
        let empty = Patch::default();
        // Every model in a row, lit, and one picked so its handles show.
        let all: Vec<Model> = djsugar_light::place::DMX
            .iter()
            .chain(&djsugar_light::place::LAMPS)
            .chain(&djsugar_light::place::SPECIAL[2..])
            .chain(&[Model::Phone])
            .copied()
            .collect();
        let line: Vec<Thing> = all
            .iter()
            .enumerate()
            .map(|(i, &model)| {
                let (row, col) = (i / 10, i % 10);
                let y = if model.stands() { 0.0 } else { [3.2, 1.6, 0.9][row.min(2)] };
                let at = [-5.85 + col as f32 * 1.3, y, -3.0 + row as f32 * 1.2];
                Thing {
                    obj: Obj::Fixture(i as u16),
                    at,
                    pose: Pose { model: Some(model), ..Pose::default() },
                    model,
                    zones: (0, 0),
                }
            })
            .collect();
        let mut gallery = Patch::default();
        let par = l.patch.fixtures[0].clone();
        for t in &line {
            let mut f = par.clone();
            (f.position, f.pose) = (t.at, t.pose);
            gallery.fixtures.push(f);
        }
        let lit: Vec<Look> = (0..line.len())
            .map(|i| Look {
                dimmer: 0.45,
                color: [[1.0, 0.3, 0.6], [0.3, 0.6, 1.0], [1.0, 0.8, 0.4]][i % 3],
                tilt: 0.2,
                ..Look::default()
            })
            .collect();
        // The gear on its own, near: the booth with its decks, speakers around it, small things in front.
        let gear: Vec<Thing> = [
            (Model::LineArray, [-4.2, 3.4, -2.4], 0.0),
            (Model::Console, [-2.0, 0.0, -2.2], 0.0),
            (Model::Table, [1.4, 0.0, -2.2], 0.0),
            (Model::Player, [0.6, 0.94, -2.2], 0.0),
            (Model::Mixer, [1.4, 0.94, -2.2], 0.0),
            (Model::Player, [2.2, 0.94, -2.2], 0.0),
            (Model::Laptop, [0.0, 0.94, -2.3], 0.3),
            (Model::Rack, [4.2, 0.0, -2.2], -0.3),
            (Model::Sub, [-4.0, 0.0, -0.2], 0.3),
            (Model::Speaker, [-2.5, 1.5, -0.2], 0.2),
            (Model::Monitor, [-1.1, 0.0, 0.0], 0.0),
            (Model::Wedge, [0.4, 0.0, 0.0], 0.0),
            (Model::Soundbar, [2.0, 0.0, 0.0], 0.0),
            (Model::Mic, [3.4, 1.4, -0.2], 0.0),
            (Model::Turntable, [-2.2, 0.0, 1.6], 0.0),
            (Model::Controller, [-0.8, 0.0, 1.6], 0.0),
            (Model::Headphones, [0.5, 0.0, 1.6], 0.5),
            (Model::Earbuds, [1.3, 0.0, 1.6], 0.0),
            (Model::Headset, [2.1, 0.2, 1.6], 0.0),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (model, at, yaw))| Thing {
            obj: Obj::Gear(i as u16),
            at,
            pose: Pose { model: Some(model), yaw, ..Pose::default() },
            model,
            zones: (0, 0),
        })
        .collect();
        let venue = Venue::template(djsugar_light::stage::Template::Stage);
        let far = |orbit| Camera { distance: eye(&venue, orbit, 1.0).distance * 0.95, ..eye(&venue, orbit, 1.0) };
        let near = Camera { target: [0.0, 0.9, -0.4], yaw: 0.0, pitch: 0.3, distance: 4.6, fov: 1.0 };
        // The machines firing, close, with smoke from both smoke machines.
        let firing: Vec<Thing> =
            machines().into_iter().enumerate().map(|(i, t)| Thing { obj: Obj::Fx(i as u16), ..t }).collect();
        let fired: Vec<special::State> = [Fx::Hazer, Fx::Hazer, Fx::Flame, Fx::Spark, Fx::Confetti]
            .map(|kind| special::State { name: String::new(), kind, armed: true, level: 1.0, pattern: 0 })
            .into();
        let idle = machines();
        let calm = Vec::new();
        let shelf = [
            ("models", &line, &gallery, far((0.0, 0.3)), &calm),
            ("models_top", &line, &gallery, far(VIEWS[1].1), &calm),
            ("models_gear", &gear, &empty, near, &calm),
            ("models_machines", &idle, &empty, CLOSE, &calm),
            ("models_fx", &firing, &empty, CLOSE, &fired),
        ];
        for (name, things, patch, cam, fx) in shelf {
            let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            p.begin(scale);
            let r = Rect::new(0.0, 0.0, w as f32 / scale, h as f32 / scale);
            let st = Stage {
                venue: &venue,
                cam,
                patch,
                looks: &lit,
                lamps: &[],
                phone: None,
                things,
                cover: None,
                sel: Some(Obj::Fixture(1)),
                fx,
                killed: false,
                time: 1.25,
            };
            draw(&mut p, r, &st, false);
            println!("{name}: {} quads", p.quads().len());
            let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
            gpu.render(&mut p, 0);
            gpu.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for c in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[c[2], c[1], c[0]]);
                    }
                }
                std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
            });
        }
        for (name, full, orbit) in shots {
            let patch = if full { &l.patch } else { &empty };
            let venue = room(patch);
            let lamps = if full { vec![] } else { vec![warm] };
            let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            p.begin(scale);
            let r = Rect::new(0.0, 0.0, w as f32 / scale, h as f32 / scale);
            let fx = if name == "fx" { effects.clone() } else { vec![] };
            let cam = eye(&venue, orbit, 1.0);
            let st = Stage {
                venue: &venue,
                cam,
                patch,
                looks: &looks,
                lamps: &lamps,
                phone: None,
                things: &[],
                cover: None,
                sel: None,
                fx: &fx,
                killed: false,
                time: 1.25,
            };
            draw(&mut p, r, &st, false);
            let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
            gpu.render(&mut p, 0);
            gpu.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for c in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[c[2], c[1], c[0]]);
                    }
                }
                std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
            });
        }
    }
}
