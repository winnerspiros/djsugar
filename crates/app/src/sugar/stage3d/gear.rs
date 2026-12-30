//! The room's gear as solids: speakers with their drivers, grilles and rigging, DJ decks and mixers with their
//! controls, microphones and headphones. Near ones get every part, nearer than a few metres their controls,
//! far ones only their mass, so a full club stays within a phone's budget.

use djsugar_light::place::{Model, Pose};
use sugar_ui::{Painter, rgb};

use super::models::{Frame, Mat, Out, add, mul, norm};
use super::{V, colour};

/// Textured cabinet paint, rubber, bright and dark metal, a satin deck top, a white case and glass.
pub(super) const PAINT: Mat = Mat { c: [0.23, 0.235, 0.255], gloss: 0.3 };
pub(super) const RUBBER: Mat = Mat { c: [0.11, 0.11, 0.12], gloss: 0.1 };
pub(super) const STEEL: Mat = Mat { c: [0.62, 0.64, 0.68], gloss: 1.0 };
pub(super) const IRON: Mat = Mat { c: [0.34, 0.35, 0.38], gloss: 0.75 };
const SATIN: Mat = Mat { c: [0.29, 0.295, 0.31], gloss: 0.5 };
const ALU: Mat = Mat { c: [0.72, 0.74, 0.78], gloss: 0.85 };
const WHITE: Mat = Mat { c: [0.88, 0.88, 0.9], gloss: 0.6 };
const GLASS: Mat = Mat { c: [0.05, 0.06, 0.08], gloss: 1.0 };

pub(super) const X: V = [1.0, 0.0, 0.0];
pub(super) const Y: V = [0.0, 1.0, 0.0];
pub(super) const Z: V = [0.0, 0.0, 1.0];
/// The planes of a front face and of a top face.
pub(super) const FRONT: (V, V) = (X, Y);
pub(super) const TOP: (V, V) = (Z, X);

/// How much of a thing is drawn: its mass alone far off, its main parts nearer, every control close up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detail {
    Mass,
    Parts,
    All,
}

impl Detail {
    /// From how many pixels 30 cm of the thing takes.
    pub fn of(px: f32) -> Detail {
        if px < 9.0 {
            Detail::Mass
        } else if px < 24.0 {
            Detail::Parts
        } else {
            Detail::All
        }
    }
}

/// Draws a piece of gear and returns its front's middle.
pub fn body(p: &mut Painter, f: &Frame, model: Model, o: &Out, d: Detail) -> V {
    match model {
        Model::Speaker => {
            stand(p, f, d);
            top(p, f, [0.2, 0.3, 0.18], d);
            f.pt([0.0, 0.3, 0.18])
        }
        Model::Monitor => {
            stand(p, f, d);
            monitor(p, f, d);
            f.pt([0.0, 0.18, 0.14])
        }
        Model::Sub => {
            sub(p, f, d);
            f.pt([0.0, 0.3, 0.35])
        }
        Model::LineArray => line_array(p, f, d),
        Model::Wedge => {
            wedge(p, f, d);
            f.pt([0.0, 0.22, 0.05])
        }
        Model::Soundbar => {
            shadow(p, f, 0.45);
            f.bevel(p, [0.0, 0.04, 0.0], [0.45, 0.04, 0.06], 0.02, PAINT);
            if d > Detail::Mass {
                grille(p, f, [0.0, 0.04, 0.061], (0.43, 0.03), d);
                f.round(p, [0.38, 0.015, 0.062], FRONT, 0.004, 6, rgb(0x46e08a));
            }
            f.pt([0.0, 0.04, 0.06])
        }
        Model::Rack => {
            rack(p, f, d);
            f.pt([0.0, 0.11, 0.24])
        }
        Model::Console => {
            console(p, f, d);
            f.pt([0.0, 0.9, 0.0])
        }
        Model::Headphones => {
            headphones(p, f, d);
            f.pt([0.0, 0.05, 0.0])
        }
        Model::Earbuds => {
            f.bevel(p, [0.0, 0.015, 0.0], [0.03, 0.015, 0.025], 0.01, WHITE);
            if d > Detail::Mass {
                f.patch(p, [0.0, 0.0151, 0.0251], [0.028, 0.0, 0.0], [0.0, 0.0005, 0.0], rgb(0x9a9ca2));
                f.round(p, [0.0, 0.008, 0.0252], FRONT, 0.002, 6, rgb(0x46e08a));
            }
            f.pt([0.0, 0.03, 0.0])
        }
        Model::Turntable => {
            turntable(p, f, d);
            f.pt([0.0, 0.1, 0.0])
        }
        Model::Player => {
            player(p, f, o, d);
            f.pt([0.0, 0.1, 0.0])
        }
        Model::Mixer => {
            mixer(p, f, d);
            f.pt([0.0, 0.1, 0.0])
        }
        Model::Controller => {
            controller(p, f, d);
            f.pt([0.0, 0.06, 0.0])
        }
        Model::Laptop => {
            laptop(p, f, o, d);
            f.pt([0.0, 0.12, -0.12])
        }
        Model::Table => {
            table(p, f, d);
            f.pt([0.0, 0.94, 0.0])
        }
        Model::Mic => {
            mic(p, f, d);
            f.pt([0.0, 0.05, 0.14])
        }
        Model::Headset => {
            headset(p, f, d);
            f.pt([0.03, -0.07, 0.1])
        }
        _ => f.at,
    }
}

/// A small lamp on a front face at `c` in `hue`, with a soft glow round it close up.
pub(super) fn led(p: &mut Painter, f: &Frame, c: V, hue: [f32; 3], d: Detail) {
    f.round(p, c, FRONT, 0.005, 6, colour(hue.map(|v| v * 0.6 + 0.4), 1.0));
    if d == Detail::All {
        f.e.bloom(p, f.pt(c), 0.03 * f.s, 0.4, colour(hue, 0.45));
    }
}

/// A soft dark patch on the floor under a thing standing on it, `r` metres across, so it sits down.
pub(super) fn shadow(p: &mut Painter, f: &Frame, r: f32) {
    if f.at[1] < 0.05 {
        f.e.on_floor(p, [f.at[0], 0.0, f.at[2]], r * 1.3 * f.s, 0.5, rgb(0x000000) & 0xb0ff_ffff);
    }
}

/// A tripod stand from the floor up to a box held over head height: legs, collar, pole and its socket.
fn stand(p: &mut Painter, f: &Frame, d: Detail) {
    let foot = [f.at[0], 0.0, f.at[2]];
    if f.at[1] <= 0.3 {
        shadow(p, f, 0.25);
        return;
    }
    f.e.on_floor(p, foot, 0.55 * f.s, 0.6, rgb(0x000000) & 0x90ff_ffff);
    let pole = rgb(0x2c2e34);
    let collar = [foot[0], (f.at[1] * 0.35).min(0.7), foot[2]];
    f.e.line(p, foot, f.pt([0.0, -0.01, 0.0]), 0.035 * f.s, pole);
    if d > Detail::Mass {
        let yaw = f.pose.yaw + 0.5;
        for k in 0..3 {
            let a = yaw + k as f32 * std::f32::consts::TAU / 3.0;
            let toe = [foot[0] + a.sin() * 0.55 * f.s, 0.0, foot[2] + a.cos() * 0.55 * f.s];
            f.e.line(p, collar, toe, 0.022 * f.s, pole);
        }
        let ring = Frame { e: f.e, at: collar, pose: Pose::default(), s: f.s };
        ring.can(p, collar, [0.0, 0.03 * f.s, 0.0], (0.035 * f.s, 0.035 * f.s), IRON, None);
        f.can(p, f.pt([0.0, 0.03, 0.0]), f.dir([0.0, 0.03 * f.s, 0.0]), (0.03 * f.s, 0.03 * f.s), IRON, None);
    }
}

/// A woofer on a front face: its frame, rubber surround, cone in two shades and dust cap.
fn woofer(p: &mut Painter, f: &Frame, c: V, r: f32, d: Detail) {
    let sides = 12;
    let lip = |k: f32| add(c, [0.0, 0.0, k]);
    f.round(p, lip(0.0), FRONT, r * 1.06, sides, f.lit([0.0, 0.3, 1.0], c, IRON));
    f.round(p, lip(0.001), FRONT, r, sides, f.lit([0.0, 0.7, 0.7], c, Mat { c: [0.16, 0.16, 0.17], gloss: 0.3 }));
    f.round(p, lip(0.002), FRONT, r * 0.88, sides, colour([0.03, 0.03, 0.035], 1.0));
    if d == Detail::All {
        f.round(p, lip(0.003), FRONT, r * 0.62, sides, colour([0.055, 0.055, 0.06], 1.0));
    }
    f.round(p, lip(0.004), FRONT, r * 0.3, sides, f.lit([0.0, 0.8, 0.6], c, SATIN));
}

/// A horn's mouth on a front face: its flare, darker throat and the slot at its heart.
fn horn(p: &mut Painter, f: &Frame, c: V, (w, h): (f32, f32), d: Detail) {
    f.patch(p, c, [w, 0.0, 0.0], [0.0, h, 0.0], f.lit([0.0, 0.2, 1.0], c, IRON));
    f.patch(p, add(c, [0.0, 0.0, 0.001]), [w * 0.8, 0.0, 0.0], [0.0, h * 0.72, 0.0], colour([0.05, 0.05, 0.06], 1.0));
    if d == Detail::All {
        f.patch(p, add(c, [0.0, 0.0, 0.002]), [w * 0.5, 0.0, 0.0], [0.0, h * 0.42, 0.0], colour([0.03; 3], 1.0));
    }
    f.patch(p, add(c, [0.0, 0.0, 0.003]), [w * 0.18, 0.0, 0.0], [0.0, h * 0.12, 0.0], colour([0.01; 3], 1.0));
}

/// A perforated steel grille over a front: a see-through dark sheet and, close up, the mesh of its holes.
fn grille(p: &mut Painter, f: &Frame, c: V, (w, h): (f32, f32), d: Detail) {
    f.patch(p, c, [w, 0.0, 0.0], [0.0, h, 0.0], colour([0.06, 0.06, 0.07], 0.55));
    if d < Detail::All {
        return;
    }
    let line = colour(f.shade(norm(f.dir(Z)), f.pt(c), STEEL), 0.1);
    let rows = ((h / 0.014) as usize).clamp(4, 28);
    for k in 0..=rows {
        let y = c[1] - h + 2.0 * h * k as f32 / rows as f32;
        f.patch(p, [c[0], y, c[2] + 0.001], [w, 0.0, 0.0], [0.0, 0.0012, 0.0], line);
    }
    let cols = ((w / 0.014) as usize).clamp(4, 40);
    for k in 0..=cols {
        let x = c[0] - w + 2.0 * w * k as f32 / cols as f32;
        f.patch(p, [x, c[1], c[2] + 0.001], [0.0012, 0.0, 0.0], [0.0, h, 0.0], line);
    }
}

/// Recessed side handles on a cabinet `half` wide, at height `y`.
fn handles(p: &mut Painter, f: &Frame, half: f32, y: f32, d: Detail) {
    if d < Detail::All {
        return;
    }
    for side in [-1.0f32, 1.0] {
        let c = [side * (half + 0.001), y, 0.0];
        f.patch(p, c, [0.0, 0.025, 0.0], [0.0, 0.0, side * 0.07], colour([0.02; 3], 1.0));
        f.patch(p, add(c, [side * 0.001, 0.01, 0.0]), [0.0, 0.006, 0.0], [0.0, 0.0, side * 0.05], f.lit(X, c, IRON));
    }
}

/// A two-way top: bevelled cabinet, woofer under a horn, grille, handles and the top's fly points.
fn top(p: &mut Painter, f: &Frame, h: V, d: Detail) {
    let c = [0.0, h[1], 0.0];
    if d == Detail::Mass {
        f.block(p, c, h, PAINT);
        f.patch(p, [0.0, h[1], h[2] + 0.002], [h[0] * 0.9, 0.0, 0.0], [0.0, h[1] * 0.92, 0.0], rgb(0x1a1b20));
        return;
    }
    f.bevel(p, c, h, 0.03, PAINT);
    let front = h[2] + 0.002;
    woofer(p, f, [0.0, h[1] * 0.72, front], h[0] * 0.82, d);
    horn(p, f, [0.0, h[1] * 1.55, front], (h[0] * 0.62, h[1] * 0.2), d);
    grille(p, f, [0.0, h[1], front + 0.006], (h[0] * 0.92, h[1] * 0.93), d);
    handles(p, f, h[0], h[1] * 1.4, d);
    if d == Detail::All {
        for x in [-0.6, 0.6] {
            f.round(p, [x * h[0], h[1] * 2.0 + 0.001, 0.0], TOP, 0.012, 6, f.lit(Y, c, STEEL));
        }
        f.patch(p, [0.0, h[1] * 2.0 + 0.001, -h[2] * 0.4], [h[0] * 0.35, 0.0, 0.0], [0.0, 0.0, 0.02], rgb(0x08090b));
    }
    power(p, f, [h[0] * 0.8, h[1] * 0.12, front + 0.008], d);
}

/// A speaker's power lamp, green, and its limit lamp beside it, amber.
fn power(p: &mut Painter, f: &Frame, c: V, d: Detail) {
    led(p, f, c, [0.3, 1.0, 0.5], d);
    led(p, f, add(c, [-0.02, 0.0, 0.0]), [1.0, 0.65, 0.15], d);
}

/// A studio monitor: a satin baffle with a woofer, a dome tweeter in its waveguide and a port.
fn monitor(p: &mut Painter, f: &Frame, d: Detail) {
    let (h, c) = ([0.12, 0.18, 0.14], [0.0, 0.18, 0.0]);
    if d == Detail::Mass {
        f.block(p, c, h, PAINT);
        return;
    }
    f.bevel(p, c, h, 0.025, PAINT);
    let front = 0.142;
    f.patch(p, [0.0, 0.18, front - 0.001], [0.11, 0.0, 0.0], [0.0, 0.17, 0.0], f.lit(Z, c, SATIN));
    woofer(p, f, [0.0, 0.13, front], 0.085, d);
    f.round(p, [0.0, 0.29, front], FRONT, 0.04, 10, f.lit([0.0, 0.4, 1.0], c, IRON));
    f.round(p, [0.0, 0.29, front + 0.001], FRONT, 0.016, 8, f.lit([0.0, 0.7, 1.0], c, STEEL));
    if d == Detail::All {
        f.patch(p, [0.0, 0.03, front], [0.06, 0.0, 0.0], [0.0, 0.008, 0.0], rgb(0x050506));
        led(p, f, [0.085, 0.03, front + 0.001], [0.35, 0.78, 1.0], d);
    }
}

/// A sub: a heavy bevelled box, an 18-inch driver behind its grille, two ports, runners and stacking cups.
fn sub(p: &mut Painter, f: &Frame, d: Detail) {
    let (h, c) = ([0.3, 0.3, 0.35], [0.0, 0.3, 0.0]);
    shadow(p, f, 0.45);
    if d == Detail::Mass {
        f.block(p, c, h, PAINT);
        f.patch(p, [0.0, 0.3, 0.352], [0.27, 0.0, 0.0], [0.0, 0.27, 0.0], rgb(0x1a1b20));
        return;
    }
    f.bevel(p, c, h, 0.035, PAINT);
    let front = 0.352;
    woofer(p, f, [0.0, 0.34, front], 0.22, d);
    for x in [-0.17, 0.17] {
        f.patch(p, [x, 0.06, front], [0.09, 0.0, 0.0], [0.0, 0.025, 0.0], rgb(0x040405));
    }
    grille(p, f, [0.0, 0.32, front + 0.006], (0.28, 0.27), d);
    handles(p, f, 0.3, 0.45, d);
    power(p, f, [0.26, 0.04, front + 0.008], d);
    if d == Detail::All {
        for x in [-0.2, 0.2] {
            for z in [-0.22, 0.22] {
                f.round(p, [x, 0.601, z], TOP, 0.03, 8, f.lit(Y, c, RUBBER));
            }
            f.block(p, [x, 0.005, 0.0], [0.03, 0.005, 0.33], RUBBER);
        }
    }
}

/// A flown line array: the hoist's chain, a steel bumper and six boxes splayed further down the hang.
fn line_array(p: &mut Painter, f: &Frame, d: Detail) -> V {
    f.e.line(p, f.pt([0.0, 0.03, 0.0]), [f.at[0], f.e.top.max(f.at[1] + 0.5), f.at[2]], 0.012 * f.s, rgb(0x5a5e68));
    f.block(p, [0.0, 0.02, -0.12], [0.44, 0.02, 0.14], IRON);
    if d > Detail::Mass {
        for x in [-0.42, 0.42] {
            f.block(p, [x, -0.02, -0.12], [0.012, 0.05, 0.13], STEEL);
        }
        f.block(p, [0.0, 0.06, -0.12], [0.02, 0.02, 0.02], STEEL);
    }
    const SPLAY: [f32; 6] = [1.0, 1.0, 2.0, 3.0, 5.0, 7.0];
    let (mut hinge, mut tilt, mut lens) = (f.pt([0.0, 0.0, 0.0]), f.pose.pitch, f.at);
    for (k, deg) in SPLAY.into_iter().enumerate() {
        tilt += deg.to_radians();
        let b = Frame { e: f.e, at: hinge, pose: Pose { pitch: tilt, ..f.pose }, s: f.s };
        let c = [0.0, -0.12, -0.24];
        if d == Detail::Mass {
            b.block(p, c, [0.4, 0.11, 0.24], PAINT);
        } else {
            b.bevel(p, c, [0.4, 0.11, 0.24], 0.015, PAINT);
            b.patch(p, [0.0, -0.12, 0.002], [0.37, 0.0, 0.0], [0.0, 0.095, 0.0], rgb(0x0c0d10));
            b.patch(p, [0.0, -0.12, 0.003], [0.08, 0.0, 0.0], [0.0, 0.07, 0.0], b.lit(Z, c, IRON));
            b.patch(p, [0.0, -0.12, 0.004], [0.015, 0.0, 0.0], [0.0, 0.07, 0.0], rgb(0x020203));
            grille(p, &b, [0.0, -0.12, 0.006], (0.38, 0.1), d);
            for x in [-0.405, 0.405] {
                b.block(p, [x, -0.12, -0.36], [0.008, 0.1, 0.1], STEEL);
            }
        }
        if k == 2 {
            lens = b.pt([0.0, -0.12, 0.0]);
        }
        hinge = b.pt([0.0, -0.235, 0.0]);
    }
    lens
}

/// A floor wedge: a slanted front with its woofer and horn behind a grille, rubber feet under it.
fn wedge(p: &mut Painter, f: &Frame, d: Detail) {
    shadow(p, f, 0.35);
    let outline = [[0.25, 0.0], [0.25, 0.09], [-0.12, 0.36], [-0.25, 0.36], [-0.25, 0.0]];
    f.prism(p, &outline, 0.3, PAINT);
    if d == Detail::Mass {
        return;
    }
    let along = norm([0.0, 0.27, -0.37]);
    let slope = (X, along);
    let up = norm([0.0, 0.37, 0.27]);
    let at = |s: f32, out: f32| add(add([0.0, 0.09, 0.25], mul(along, s)), mul(up, out));
    let plane = |p: &mut Painter, c: V, r: f32, col: u32| f.round(p, c, slope, r, 10, col);
    plane(p, at(0.18, 0.002), 0.15, f.lit(up, at(0.18, 0.0), RUBBER));
    plane(p, at(0.18, 0.003), 0.13, colour([0.06; 3], 1.0));
    plane(p, at(0.18, 0.004), 0.045, f.lit(up, at(0.18, 0.0), SATIN));
    f.patch(p, at(0.38, 0.002), [0.11, 0.0, 0.0], mul(along, 0.04), f.lit(up, at(0.38, 0.0), IRON));
    f.patch(p, at(0.38, 0.003), [0.025, 0.0, 0.0], mul(along, 0.012), rgb(0x020203));
    f.patch(p, at(0.23, 0.006), [0.28, 0.0, 0.0], mul(along, 0.21), colour([0.06, 0.06, 0.07], 0.5));
    handles(p, f, 0.3, 0.2, d);
}

/// An amplifier rack: a road case with two units, their ears, handles, vents and lit signal lights.
fn rack(p: &mut Painter, f: &Frame, d: Detail) {
    shadow(p, f, 0.35);
    let c = [0.0, 0.11, 0.0];
    f.bevel(p, c, [0.25, 0.11, 0.24], 0.02, Mat { c: [0.12, 0.12, 0.13], gloss: 0.2 });
    if d == Detail::Mass {
        return;
    }
    for (k, y) in [0.16, 0.06].into_iter().enumerate() {
        f.patch(p, [0.0, y, 0.242], [0.22, 0.0, 0.0], [0.0, 0.042, 0.0], f.lit(Z, c, SATIN));
        if d == Detail::All {
            for x in [-0.2, 0.2] {
                f.block(p, [x, y, 0.255], [0.006, 0.03, 0.012], STEEL);
            }
            for v in 0..6 {
                f.patch(p, [0.04 + v as f32 * 0.022, y, 0.243], [0.006, 0.0, 0.0], [0.0, 0.028, 0.0], rgb(0x06070a));
            }
            for (j, hue) in [0x46e08a, 0x46e08a, 0xf0c040].into_iter().enumerate() {
                let on = k == 0 || j < 2;
                let col = if on { rgb(hue) } else { rgb(0x1a1c20) };
                f.round(p, [-0.15 + j as f32 * 0.025, y + 0.015, 0.243], FRONT, 0.005, 6, col);
            }
        }
    }
}

/// A desk with its controls on a slope toward whoever works it: channel strips of knobs over faders, and a
/// meter bridge with its screen.
fn console(p: &mut Painter, f: &Frame, d: Detail) {
    shadow(p, f, 0.75);
    let body = [[0.38, 0.06], [0.38, 0.7], [0.3, 0.76], [-0.24, 0.98], [-0.38, 0.98], [-0.38, 0.06]];
    f.prism(p, &body, 0.65, PAINT);
    let bridge = [[-0.24, 0.98], [-0.28, 1.18], [-0.38, 1.18], [-0.38, 0.98]];
    f.prism(p, &bridge, 0.63, SATIN);
    let rail = [[0.42, 0.66], [0.42, 0.72], [0.36, 0.76], [0.3, 0.76], [0.3, 0.66]];
    f.prism(p, &rail, 0.66, RUBBER);
    for x in [-0.6, 0.6] {
        f.bevel(p, [x, 0.03, 0.0], [0.04, 0.03, 0.36], 0.01, IRON);
    }
    if d == Detail::Mass {
        return;
    }
    f.patch(p, [0.0, 0.35, 0.381], [0.6, 0.0, 0.0], [0.0, 0.26, 0.0], f.lit(Z, [0.0, 0.35, 0.38], SATIN));
    let (a, b) = ([0.3f32, 0.76f32], [-0.24f32, 0.98f32]);
    let along = norm([0.0, b[1] - a[1], b[0] - a[0]]);
    let up = norm([0.0, b[0] - a[0], -(b[1] - a[1])]);
    let up = if up[1] < 0.0 { mul(up, -1.0) } else { up };
    let on = |x: f32, s: f32, out: f32| add(add([x, a[1], a[0]], mul(along, s)), mul(up, out));
    let lit = |m: Mat| f.lit(up, on(0.0, 0.3, 0.0), m);
    let strips = if d == Detail::All { 16 } else { 10 };
    for k in 0..strips {
        let x = -0.58 + 1.16 * (k as f32 + 0.5) / strips as f32;
        let fader = 0.08 + 0.06 * ((k * 7 % 5) as f32 / 5.0);
        f.patch(p, on(x, 0.12, 0.001), [0.002, 0.0, 0.0], mul(along, 0.08), rgb(0x020203));
        f.patch(p, on(x, fader, 0.006), [0.014, 0.0, 0.0], mul(along, 0.01), lit(ALU));
        for (j, hue) in
            [[0.5, 0.52, 0.56], [0.75, 0.3, 0.25], [0.3, 0.6, 0.35], [0.3, 0.45, 0.8]].into_iter().enumerate()
        {
            let at = on(x, 0.3 + j as f32 * 0.065, 0.004);
            if d == Detail::All {
                f.round(p, at, (X, along), 0.011, 6, lit(SATIN));
            }
            f.round(p, add(at, mul(up, 0.002)), (X, along), 0.005, 4, colour(hue, 1.0));
        }
    }
    let s_along = norm([0.0, 0.2, -0.04]);
    let s_up = norm([0.0, 0.04, 0.2]);
    let mid = add([0.0, 1.08, -0.26], mul(s_up, 0.002));
    f.patch(p, mid, [0.55, 0.0, 0.0], mul(s_along, 0.085), f.lit(s_up, mid, GLASS));
    if d == Detail::All {
        for k in 0..strips {
            let x = -0.52 + 1.04 * k as f32 / (strips - 1) as f32;
            let level = 0.35 + 0.55 * (((k * 37) % 11) as f32 / 11.0);
            let at = add(add([x, 1.08, -0.26], mul(s_along, -0.07 + 0.07 * level)), mul(s_up, 0.003));
            let hue = if level > 0.8 { [1.0, 0.75, 0.2] } else { [0.3, 0.9, 0.5] };
            f.patch(p, at, [0.012, 0.0, 0.0], mul(s_along, 0.07 * level), colour(hue, 0.9));
        }
    }
}

/// Closed DJ headphones: padded band, steel forks and the cups with their cushions, turned to each other.
fn headphones(p: &mut Painter, f: &Frame, d: Detail) {
    let arc = |a: f32, r: f32| [-r * a.cos(), 0.06 + 0.1 * a.sin(), 0.0];
    let n = if d == Detail::All { 10 } else { 5 };
    for k in 0..n {
        let (a, b) = (k as f32 / n as f32 * std::f32::consts::PI, (k + 1) as f32 / n as f32 * std::f32::consts::PI);
        f.e.line(p, f.pt(arc(a, 0.1)), f.pt(arc(b, 0.1)), 0.02 * f.s, rgb(0x1c1d22));
        if d == Detail::All && (1..n - 1).contains(&k) {
            f.e.line(p, f.pt(arc(a, 0.092)), f.pt(arc(b, 0.092)), 0.012 * f.s, rgb(0x3a3b42));
        }
    }
    for x in [-0.1f32, 0.1] {
        let s = x.signum();
        if d > Detail::Mass {
            f.e.line(p, f.pt([x, 0.06, 0.0]), f.pt([x, 0.1, 0.0]), 0.008 * f.s, rgb(0x8a8e96));
        }
        let cup = f.pt([x + s * 0.015, 0.05, 0.0]);
        f.can(p, cup, f.dir([0.015 * f.s * s, 0.0, 0.0]), (0.052 * f.s, 0.048 * f.s), SATIN, None);
        if d > Detail::Mass {
            let pad = f.pt([x - s * 0.008, 0.05, 0.0]);
            f.can(p, pad, f.dir([0.008 * f.s * s, 0.0, 0.0]), (0.044 * f.s, 0.05 * f.s), RUBBER, None);
        }
        if d == Detail::All {
            f.round(
                p,
                [x + s * 0.0305, 0.05, 0.0],
                (Y, mul(Z, s)),
                0.03,
                10,
                f.lit([s, 0.0, 0.0], [x, 0.05, 0.0], STEEL),
            );
        }
    }
}

/// A turntable: plinth on feet, platter with its strobe dots, the record and label, tonearm, pitch and start.
fn turntable(p: &mut Painter, f: &Frame, d: Detail) {
    let c = [0.0, 0.05, 0.0];
    f.bevel(p, c, [0.23, 0.045, 0.18], 0.012, SATIN);
    let platter = f.pt([-0.04, 0.1, 0.0]);
    f.can(p, platter, f.dir([0.0, 0.006 * f.s, 0.0]), (0.15 * f.s, 0.15 * f.s), ALU, None);
    if d == Detail::Mass {
        return;
    }
    let disc = |p: &mut Painter, r: f32, y: f32, col: u32| f.round(p, [-0.04, y, 0.0], TOP, r, 12, col);
    disc(p, 0.146, 0.1065, f.lit(Y, c, GLASS));
    if d == Detail::All {
        for r in [0.13, 0.11, 0.09] {
            disc(p, r, 0.1066, colour([0.09, 0.09, 0.1], 0.6));
            disc(p, r - 0.006, 0.1067, f.lit(Y, c, GLASS));
        }
        for k in 0..16 {
            let a = k as f32 / 16.0 * std::f32::consts::TAU;
            f.round(
                p,
                [-0.04 + a.cos() * 0.149, 0.1, a.sin() * 0.149],
                (Y, [a.cos(), 0.0, a.sin()]),
                0.003,
                4,
                rgb(0xc8cad0),
            );
        }
        for (x, z) in [(-0.2, -0.15), (0.2, -0.15), (-0.2, 0.15), (0.2, 0.15)] {
            f.can(p, f.pt([x, 0.0, z]), f.dir([0.0, 0.006 * f.s, 0.0]), (0.03 * f.s, 0.03 * f.s), RUBBER, None);
        }
    }
    disc(p, 0.045, 0.107, colour([0.85, 0.25, 0.3], 1.0));
    disc(p, 0.005, 0.108, f.lit(Y, c, STEEL));
    f.can(p, f.pt([0.17, 0.105, -0.11]), f.dir([0.0, 0.01 * f.s, 0.0]), (0.03 * f.s, 0.028 * f.s), ALU, None);
    f.e.line(p, f.pt([0.17, 0.12, -0.11]), f.pt([0.07, 0.12, 0.08]), 0.007 * f.s, rgb(0xc0c4cc));
    f.e.line(p, f.pt([0.07, 0.12, 0.08]), f.pt([0.045, 0.115, 0.1]), 0.012 * f.s, rgb(0x2a2b30));
    f.can(p, f.pt([0.18, 0.12, -0.15]), f.dir([0.0, 0.0, -0.02 * f.s]), (0.018 * f.s, 0.018 * f.s), IRON, None);
    f.patch(p, [0.19, 0.0955, 0.06], [0.0, 0.0, 0.06], [0.004, 0.0, 0.0], rgb(0x050506));
    f.block(p, [0.19, 0.1, 0.06], [0.014, 0.005, 0.008], ALU);
    f.patch(p, [-0.19, 0.096, 0.15], [0.0, 0.0, 0.015], [0.022, 0.0, 0.0], f.lit(Y, c, ALU));
}

/// A deck: its screen with the track's wave, cue pads, the jog with its ring and centre, play and cue, pitch.
fn player(p: &mut Painter, f: &Frame, o: &Out, d: Detail) {
    let c = [0.0, 0.05, 0.0];
    f.bevel(p, c, [0.16, 0.05, 0.2], 0.012, PAINT);
    let top = 0.1005;
    let jog = f.pt([0.0, 0.1, 0.05]);
    f.can(p, jog, f.dir([0.0, 0.008 * f.s, 0.0]), (0.1 * f.s, 0.098 * f.s), ALU, None);
    if d == Detail::Mass {
        return;
    }
    f.round(p, [0.0, 0.1085, 0.05], TOP, 0.088, 12, f.lit(Y, c, IRON));
    f.round(p, [0.0, 0.109, 0.05], TOP, 0.04, 10, f.lit(Y, c, GLASS));
    display(p, f, [0.0, top, -0.13], (X, [0.0, 0.0, -1.0]), (0.1, 0.05), o.time, d);
    for (z, hue) in [(0.16, 0x46e08a), (0.12, 0xf0a030)] {
        f.round(p, [-0.12, top + 0.001, z], TOP, 0.016, 10, f.lit(Y, c, SATIN));
        f.round(p, [-0.12, top + 0.002, z], TOP, 0.012, 8, rgb(hue) & 0xd0ff_ffff);
    }
    f.patch(p, [0.135, top, 0.06], [0.0, 0.0, 0.075], [0.004, 0.0, 0.0], rgb(0x020203));
    f.block(p, [0.135, top + 0.004, 0.04], [0.012, 0.004, 0.007], ALU);
    if d == Detail::All {
        for k in 0..8 {
            let x = -0.105 + k as f32 * 0.03;
            f.patch(p, [x, top + 0.001, -0.06], [0.0, 0.0, 0.008], [0.011, 0.0, 0.0], colour(pad(k), 0.85));
        }
        f.round(p, [0.0, 0.1095, 0.05], TOP, 0.004, 6, f.lit(Y, c, STEEL));
    }
}

/// The colours of a row of cue pads.
fn pad(k: usize) -> [f32; 3] {
    [[0.95, 0.25, 0.4], [0.25, 0.6, 1.0], [0.3, 0.9, 0.5], [1.0, 0.7, 0.2]][k % 4]
}

/// A screen of glass `w` wide along `a` and `h` high along `b`, facing their cross, with the track's wave
/// scrolling across it close up.
fn display(p: &mut Painter, f: &Frame, c: V, (a, b): (V, V), (w, h): (f32, f32), t: f32, d: Detail) {
    let n = super::models::cross(a, b);
    f.patch(p, c, mul(a, w), mul(b, h), colour([0.08, 0.15, 0.27], 1.0));
    if d < Detail::All {
        return;
    }
    f.e.bloom(p, f.pt(add(c, mul(n, 0.01))), w * 2.2 * f.s, 0.2, colour([0.3, 0.55, 1.0], 0.22));
    let bars = 18;
    for k in 0..bars {
        let x = -w * 0.9 + 1.8 * w * (k as f32 + 0.5) / bars as f32;
        let beat = ((k as f32 * 1.7 + t * 6.0).sin() * 0.5 + 0.5) * 0.7 + 0.15;
        let at = add(add(c, mul(a, x)), mul(n, 0.001));
        let hue = if k == bars / 2 { [1.0; 3] } else { [0.3, 0.6, 1.0] };
        f.patch(p, at, mul(a, w * 0.035), mul(b, h * 0.6 * beat), colour(hue, 0.9));
    }
}

/// A DJ mixer: four channels of gain and three-band knobs over line faders, meters between, a crossfader.
fn mixer(p: &mut Painter, f: &Frame, d: Detail) {
    let c = [0.0, 0.05, 0.0];
    f.bevel(p, c, [0.17, 0.05, 0.2], 0.012, PAINT);
    if d == Detail::Mass {
        return;
    }
    let top = 0.1005;
    f.patch(p, [0.0, top, 0.0], [0.0, 0.0, 0.185], [0.155, 0.0, 0.0], f.lit(Y, c, SATIN));
    let knobs = if d == Detail::All { [0.75, 0.4, 0.3, 0.25] } else { [0.75, 0.0, 0.0, 0.0] };
    for k in 0..4 {
        let x = -0.12 + k as f32 * 0.08;
        for (j, &tone) in knobs.iter().enumerate().filter(|(_, t)| **t > 0.0) {
            let z = -0.16 + j as f32 * 0.045;
            f.can(
                p,
                f.pt([x, top + 0.006, z]),
                f.dir([0.0, 0.006 * f.s, 0.0]),
                (0.013 * f.s, 0.011 * f.s),
                RUBBER,
                None,
            );
            f.patch(
                p,
                [x, top + 0.0125, z - 0.006],
                [0.0, 0.0, 0.005],
                [0.0012, 0.0, 0.0],
                colour([tone + 0.2; 3], 1.0),
            );
        }
        f.patch(p, [x, top + 0.001, 0.085], [0.0, 0.0, 0.055], [0.0025, 0.0, 0.0], rgb(0x020203));
        f.block(p, [x, top + 0.006, 0.1 - k as f32 * 0.012], [0.012, 0.006, 0.008], ALU);
        if d == Detail::All {
            for m in 0..6 {
                let hue = [
                    [0.3, 0.9, 0.5],
                    [0.3, 0.9, 0.5],
                    [0.3, 0.9, 0.5],
                    [0.3, 0.9, 0.5],
                    [1.0, 0.75, 0.2],
                    [1.0, 0.3, 0.25],
                ][m];
                let on = m < 3 + k % 3;
                let col = if on { colour(hue, 0.95) } else { colour([0.1; 3], 1.0) };
                f.patch(p, [x + 0.04, top + 0.001, 0.1 - m as f32 * 0.012], [0.0, 0.0, 0.004], [0.004, 0.0, 0.0], col);
            }
        }
    }
    f.patch(p, [0.0, top + 0.001, 0.175], [0.0, 0.0, 0.0025], [0.06, 0.0, 0.0], rgb(0x020203));
    f.block(p, [0.01, top + 0.006, 0.175], [0.008, 0.006, 0.012], ALU);
}

/// A controller: two jogs, a mixer between with knobs and faders, a row of pads under each jog.
fn controller(p: &mut Painter, f: &Frame, d: Detail) {
    let c = [0.0, 0.03, 0.0];
    f.bevel(p, c, [0.4, 0.03, 0.18], 0.012, PAINT);
    let top = 0.0605;
    for x in [-0.24, 0.24] {
        f.can(p, f.pt([x, 0.065, -0.02]), f.dir([0.0, 0.005 * f.s, 0.0]), (0.09 * f.s, 0.088 * f.s), ALU, None);
        if d > Detail::Mass {
            f.round(p, [x, 0.0705, -0.02], TOP, 0.078, 12, f.lit(Y, c, IRON));
            f.round(p, [x, 0.071, -0.02], TOP, 0.025, 8, f.lit(Y, c, GLASS));
        }
        if d == Detail::All {
            for k in 0..8 {
                let (px, pz) = (x - 0.075 + (k % 4) as f32 * 0.05, 0.1 + (k / 4) as f32 * 0.035);
                f.patch(p, [px, top + 0.001, pz], [0.0, 0.0, 0.013], [0.019, 0.0, 0.0], colour(pad(k), 0.85));
            }
        }
    }
    if d == Detail::Mass {
        return;
    }
    for k in 0..4 {
        let x = -0.06 + k as f32 * 0.04;
        f.patch(p, [x, top + 0.001, 0.09], [0.0, 0.0, 0.05], [0.002, 0.0, 0.0], rgb(0x020203));
        f.block(p, [x, top + 0.005, 0.07 + k as f32 * 0.01], [0.009, 0.005, 0.006], ALU);
        if d == Detail::All {
            for j in 0..3 {
                let at = f.pt([x, top + 0.005, -0.12 + j as f32 * 0.04]);
                f.can(p, at, f.dir([0.0, 0.005 * f.s, 0.0]), (0.011 * f.s, 0.01 * f.s), RUBBER, None);
            }
        }
    }
}

/// A laptop: aluminium base with its keys and pad, the lid leaning back with the set's waves on its glass.
fn laptop(p: &mut Painter, f: &Frame, o: &Out, d: Detail) {
    let c = [0.0, 0.009, 0.0];
    f.bevel(p, c, [0.17, 0.009, 0.12], 0.006, ALU);
    if d > Detail::Mass {
        f.patch(p, [0.0, 0.0185, -0.03], [0.0, 0.0, 0.06], [0.15, 0.0, 0.0], colour([0.08, 0.08, 0.09], 1.0));
        f.patch(p, [0.0, 0.0185, 0.075], [0.0, 0.0, 0.032], [0.05, 0.0, 0.0], f.lit(Y, c, SATIN));
    }
    if d == Detail::All {
        for k in 1..5 {
            let z = -0.09 + k as f32 * 0.024;
            f.patch(p, [0.0, 0.0187, z], [0.0, 0.0, 0.0012], [0.15, 0.0, 0.0], f.lit(Y, c, ALU));
        }
    }
    let lid =
        Frame { e: f.e, at: f.pt([0.0, 0.018, -0.12]), pose: Pose { pitch: f.pose.pitch - 0.3, ..f.pose }, s: f.s };
    lid.bevel(p, [0.0, 0.11, -0.004], [0.17, 0.11, 0.004], 0.003, ALU);
    lid.patch(p, [0.0, 0.115, 0.0005], [0.16, 0.0, 0.0], [0.0, 0.1, 0.0], colour([0.02; 3], 1.0));
    display(p, &lid, [0.0, 0.115, 0.001], (X, Y), (0.15, 0.09), o.time, d);
}

/// The booth: a thick top on two legs where the DJ stands, a fascia to the crowd with a light along its top.
fn table(p: &mut Painter, f: &Frame, d: Detail) {
    shadow(p, f, 1.0);
    let fascia = |p: &mut Painter| {
        f.bevel(p, [0.0, 0.5, -0.4], [1.0, 0.36, 0.03], 0.012, PAINT);
        if d > Detail::Mass {
            f.patch(p, [0.0, 0.8, -0.4305], [0.0, 0.008, 0.0], [0.98, 0.0, 0.0], colour([1.0, 0.25, 0.6], 1.0));
        }
    };
    let crowd_side = f.pose.unturn(super::models::sub(f.e.cam.eye(), f.at))[2] < 0.0;
    if !crowd_side {
        fascia(p);
    }
    for x in [-0.95, 0.95] {
        for z in [-0.34, 0.34] {
            f.bevel(p, [x, 0.43, z], [0.03, 0.43, 0.03], 0.01, IRON);
        }
    }
    if d > Detail::Mass {
        f.bevel(p, [0.0, 0.2, 0.0], [0.95, 0.012, 0.34], 0.006, IRON);
    }
    f.bevel(p, [0.0, 0.9, 0.0], [1.05, 0.04, 0.42], 0.015, Mat { c: [0.12, 0.12, 0.13], gloss: 0.3 });
    if crowd_side {
        fascia(p);
    }
}

/// A microphone on a stand: round base, pole, clip, handle and a ball grille's mesh.
fn mic(p: &mut Painter, f: &Frame, d: Detail) {
    let foot = [f.at[0], 0.0, f.at[2]];
    if f.at[1] > 0.3 {
        f.e.on_floor(p, foot, 0.2 * f.s, 0.6, rgb(0x000000) & 0x90ff_ffff);
        let base = Frame { e: f.e, at: foot, pose: Pose::default(), s: f.s };
        base.can(p, [foot[0], 0.01 * f.s, foot[2]], [0.0, 0.01 * f.s, 0.0], (0.13 * f.s, 0.12 * f.s), IRON, None);
        f.e.line(p, foot, f.pt([0.0, -0.02, 0.0]), 0.014 * f.s, rgb(0x2c2e34));
    }
    f.block(p, [0.0, -0.005, 0.02], [0.012, 0.02, 0.025], IRON);
    let grip = f.pt([0.0, 0.02, 0.06]);
    f.can(p, grip, f.dir([0.0, 0.018 * f.s, 0.055 * f.s]), (0.011 * f.s, 0.019 * f.s), PAINT, None);
    let ball = f.pt([0.0, 0.045, 0.13]);
    let Some(q) = f.e.at(ball) else { return };
    let r = f.e.size(0.028 * f.s, q.2);
    p.disc(q.0, q.1, r, colour(f.shade(norm(f.dir([0.0, 0.6, 0.8])), ball, STEEL), 1.0), rgb(0x2a2c32));
    if d == Detail::All && r > 4.0 {
        for k in -2..=2 {
            let y = q.1 + r * k as f32 / 3.0;
            let w = (r * r - (y - q.1).powi(2)).max(0.0).sqrt();
            p.line((q.0 - w, y), (q.0 + w, y), 0.7, rgb(0x34363d));
            let x = q.0 + r * k as f32 / 3.0;
            p.line((x, q.1 - w), (x, q.1 + w), 0.7, rgb(0x34363d));
        }
    }
    f.e.line(p, f.pt([0.0, 0.04, 0.105]), f.pt([0.0, 0.025, 0.09]), 0.04 * f.s, colour([0.55, 0.57, 0.6], 1.0));
}

/// A headset mic: the band over the head, an ear pad and the boom out to the capsule at the mouth.
fn headset(p: &mut Painter, f: &Frame, d: Detail) {
    let arc = |a: f32| f.pt([0.08 * a.cos(), 0.08 * a.sin(), 0.0]);
    let n = if d == Detail::All { 8 } else { 4 };
    for k in 0..n {
        let (a, b) = (k as f32 / n as f32 * std::f32::consts::PI, (k + 1) as f32 / n as f32 * std::f32::consts::PI);
        f.e.line(p, arc(a), arc(b), 0.008 * f.s, rgb(0x2a2c32));
    }
    f.can(p, f.pt([0.085, 0.0, 0.0]), f.dir([0.008 * f.s, 0.0, 0.0]), (0.025 * f.s, 0.025 * f.s), RUBBER, None);
    f.e.line(p, f.pt([0.09, 0.0, 0.0]), f.pt([0.03, -0.07, 0.09]), 0.004 * f.s, rgb(0x2a2c32));
    f.can(p, f.pt([0.03, -0.07, 0.095]), f.dir([0.0, 0.0, 0.01 * f.s]), (0.009 * f.s, 0.009 * f.s), RUBBER, None);
}
