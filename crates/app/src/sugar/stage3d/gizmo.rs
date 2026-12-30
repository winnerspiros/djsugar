//! The handles on the picked thing in 3D, and finding what a touch lands on: a ring on the floor to turn it,
//! a stem to lift it, a dot to tip it, a corner to size it, and the thing itself to move it.

use djsugar_light::stage::Camera;
use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use super::{Eye, V, fade};
use crate::lights::spots::{Grip, Obj, Thing};

/// How near a touch must land to a handle, in pixels.
pub const REACH: f32 = 26.0;
/// The handles' colours: move and lift blue, turn amber, tip violet, size green.
const MOVE: u32 = 0x4aa8ff;
const TURN: u32 = 0xffb340;
const TILT: u32 = 0xb48cff;
const SIZE: u32 = 0x5ee08a;

fn eye<'a>(r: Rect, cam: &'a Camera) -> Eye<'a> {
    Eye { r, cam, focal: r.h / (2.0 * (cam.fov / 2.0).tan()), top: 0.0 }
}

/// The ring's radius about a thing, metres.
fn ring(t: &Thing) -> f32 {
    0.45 * t.pose.scale.max(0.6)
}

/// Where each handle of `t` sits in the room.
fn spots(t: &Thing) -> [(Grip, V); 4] {
    let r = ring(t);
    let (s, c) = t.pose.yaw.sin_cos();
    let floor = t.at[1];
    let stem = 0.55 * t.pose.scale.max(0.6);
    let up = if t.at[1] > 1.5 { -stem } else { stem };
    [
        (Grip::Turn, [t.at[0] + s * r, floor, t.at[2] + c * r]),
        (Grip::Lift, [t.at[0], t.at[1] + up, t.at[2]]),
        (Grip::Tilt, [t.at[0] - s * r, floor, t.at[2] - c * r]),
        (Grip::Size, [t.at[0] + c * r * 0.75, floor + up * 0.5, t.at[2] - s * r * 0.75]),
    ]
}

/// Draws the handles on the picked thing.
pub fn draw(p: &mut Painter, e: &Eye, t: &Thing) {
    let r = ring(t);
    const N: usize = 32;
    let line = fade(rgb(TURN), 0xb0);
    let pt = |k: usize| {
        let a = k as f32 / N as f32 * std::f32::consts::TAU;
        [t.at[0] + a.sin() * r, t.at[1], t.at[2] + a.cos() * r]
    };
    for k in 0..N {
        e.line(p, pt(k), pt(k + 1), 0.012, line);
    }
    let h = spots(t);
    e.line(p, t.at, h[1].1, 0.015, fade(rgb(MOVE), 0xc0));
    e.line(p, t.at, h[0].1, 0.01, fade(rgb(TURN), 0x80));
    if let Some(q) = e.at(t.at) {
        p.disc(q.0, q.1, 7.0, fade(rgb(MOVE), 0x50), rgb(MOVE));
    }
    for (g, at) in h {
        let Some(q) = e.at(at) else { continue };
        let c = match g {
            Grip::Turn => TURN,
            Grip::Tilt => TILT,
            Grip::Size => SIZE,
            _ => MOVE,
        };
        p.disc(q.0, q.1, 8.0, rgb(c), rgb(0x0b0c10));
        p.disc(q.0, q.1, 3.0, rgb(0xffffff), 0);
    }
}

/// The handle of `t` a touch at (`x`, `y`) lands on: a handle dot, else the thing itself to move it.
pub fn grip_at(r: Rect, cam: &Camera, t: &Thing, (x, y): (f32, f32)) -> Option<Grip> {
    let e = eye(r, cam);
    let near = spots(t)
        .into_iter()
        .filter_map(|(g, at)| e.at(at).map(|q| (g, (q.0 - x).hypot(q.1 - y))))
        .filter(|h| h.1 < REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let body = e.at(t.at).map(|q| ((q.0 - x).hypot(q.1 - y), reach(&e, t, q.2)));
    match (near, body) {
        (Some((g, d)), Some((b, _))) if d <= b => Some(g),
        (Some((g, _)), None) => Some(g),
        (_, Some((b, r))) if b < r => Some(Grip::Move),
        (near, _) => near.map(|h| h.0),
    }
}

/// How far from its centre a thing can be touched, pixels: its size on screen, never under a finger.
fn reach(e: &Eye, t: &Thing, z: f32) -> f32 {
    e.size(0.35 * t.pose.scale, z).max(REACH)
}

/// The thing a touch at (`x`, `y`) lands on, the nearest of those in reach.
pub fn pick(r: Rect, cam: &Camera, things: &[Thing], (x, y): (f32, f32)) -> Option<Obj> {
    let e = eye(r, cam);
    things
        .iter()
        .filter_map(|t| {
            let q = e.at(t.at)?;
            let d = (q.0 - x).hypot(q.1 - y);
            (d < reach(&e, t, q.2)).then_some((t.obj, d + q.2 * 0.01))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|h| h.0)
}

/// Pixels a metre is at the thing, for drags measured on screen.
pub fn per_metre(r: Rect, cam: &Camera, at: V) -> f32 {
    let e = eye(r, cam);
    e.at(at).map_or(100.0, |q| e.size(1.0, q.2)).max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_light::place::{Model, Pose};
    use djsugar_light::stage::{Template, Venue, View};

    fn scene() -> (Rect, Camera, Thing) {
        let v = Venue::template(Template::Stage);
        let cam = Camera::preset(&v, View::Crowd);
        let t = Thing {
            obj: Obj::Fixture(0),
            at: [0.0, 0.0, 0.0],
            pose: Pose::default(),
            model: Model::Smoke,
            zones: (0, 0),
        };
        (Rect::new(0.0, 0.0, 800.0, 450.0), cam, t)
    }

    #[test]
    fn a_touch_on_a_handle_takes_that_handle_and_on_the_body_moves_it() {
        let (r, cam, t) = scene();
        let e = eye(r, &cam);
        for (g, at) in spots(&t) {
            let q = e.at(at).unwrap();
            assert_eq!(grip_at(r, &cam, &t, (q.0, q.1)), Some(g), "{g:?}");
        }
        let c = e.at(t.at).unwrap();
        assert_eq!(grip_at(r, &cam, &t, (c.0 + 2.0, c.1 - 2.0)), Some(Grip::Move));
        assert_eq!(grip_at(r, &cam, &t, (5.0, 5.0)), None);
    }

    #[test]
    fn a_touch_picks_the_nearest_thing_in_reach_and_none_on_empty_floor() {
        let (r, cam, a) = scene();
        let b = Thing { obj: Obj::Lamp(3), at: [3.0, 0.0, 0.0], ..a };
        let e = eye(r, &cam);
        let q = e.at(b.at).unwrap();
        assert_eq!(pick(r, &cam, &[a, b], (q.0 + 3.0, q.1)), Some(Obj::Lamp(3)));
        assert_eq!(pick(r, &cam, &[a, b], (1.0, 1.0)), None);
    }
}
