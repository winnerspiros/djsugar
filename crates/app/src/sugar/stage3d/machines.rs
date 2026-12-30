//! The effect machines on the floor: smoke and haze machines with their tanks, flame and cold spark bases
//! and the confetti cannon, drawn simpler far off like the gear.

use djsugar_light::place::Model;
use sugar_ui::{Painter, rgb};

use super::gear::{Detail, FRONT, IRON, PAINT, RUBBER, STEEL, TOP, Y, Z, led, shadow};
use super::models::{Frame, Mat, Out, add, norm};
use super::{DARK, V, colour};

/// The fluid in a tank seen through its milky plastic.
const TANK: Mat = Mat { c: [0.42, 0.46, 0.5], gloss: 0.8 };
const FLUID: [f32; 3] = [0.35, 0.6, 0.85];

/// Draws an effect machine and returns where its output leaves it.
pub fn body(p: &mut Painter, f: &Frame, model: Model, o: &Out, d: Detail) -> V {
    shadow(p, f, 0.3);
    let on = o.level > DARK;
    match model {
        Model::Smoke => smoke(p, f, on, d),
        Model::Hazer => hazer(p, f, o, d),
        Model::Flame => flame(p, f, on, d),
        Model::Spark => spark(p, f, on, d),
        _ => confetti(p, f, d),
    }
}

/// A carry handle across the top `y` high: two posts and the grip between.
fn handle(p: &mut Painter, f: &Frame, y: f32, half: f32) {
    for x in [-half, half] {
        f.block(p, [x, y + 0.025, 0.0], [0.008, 0.025, 0.012], IRON);
    }
    f.block(p, [0.0, y + 0.055, 0.0], [half + 0.008, 0.008, 0.014], RUBBER);
}

/// A see-through tank at `c` with half-sides `h`, filled two thirds.
fn tank(p: &mut Painter, f: &Frame, c: V, h: V, d: Detail) {
    f.block(p, c, h, TANK);
    if d == Detail::All {
        let level = c[1] - h[1] * 0.33;
        f.patch(
            p,
            [c[0] + h[0] + 0.001, level, c[2]],
            [0.0, h[1] * 0.62, 0.0],
            [0.0, 0.0, h[2] * 0.9],
            colour(FLUID, 0.7),
        );
        f.block(p, [c[0], c[1] + h[1] + 0.01, c[2]], [0.025, 0.01, 0.025], RUBBER);
    }
}

/// Side vents: dark slots along a side face.
fn vents(p: &mut Painter, f: &Frame, x: f32, y: f32, (h, d): (f32, f32)) {
    for k in 0..5 {
        let z = -d + 2.0 * d * (k as f32 + 0.5) / 5.0;
        f.patch(p, [x, y, z], [0.0, h, 0.0], [0.0, 0.0, d * 0.08], rgb(0x050506));
    }
}

/// A smoke machine: a long box with a steel nozzle out of the front, a handle and the fluid tank behind.
fn smoke(p: &mut Painter, f: &Frame, on: bool, d: Detail) -> V {
    let h = [0.22, 0.12, 0.2];
    f.bevel(p, [0.0, h[1], 0.0], h, 0.015, PAINT);
    let nozzle = [0.0, 0.14, h[2] + 0.04];
    f.can(
        p,
        f.pt([0.0, 0.14, h[2] + 0.02]),
        f.dir([0.0, 0.0, 0.02 * f.s]),
        (0.03 * f.s, 0.022 * f.s),
        STEEL,
        Some(rgb(0x0a0a0c)),
    );
    if d == Detail::Mass {
        return f.pt(nozzle);
    }
    handle(p, f, h[1] * 2.0, 0.12);
    tank(p, f, [0.0, 0.1, -h[2] - 0.07], [0.12, 0.09, 0.06], d);
    let face = h[2] + 0.001;
    led(p, f, [-0.16, 0.05, face], if on { [0.3, 1.0, 0.5] } else { [1.0, 0.6, 0.15] }, d);
    if d == Detail::All {
        vents(p, f, h[0] + 0.001, 0.12, (0.06, h[2] * 0.8));
        f.patch(p, [0.15, 0.06, face], [0.04, 0.0, 0.0], [0.0, 0.025, 0.0], f.lit(Z, [0.0; 3], IRON));
    }
    f.pt(nozzle)
}

/// A hazer: an upright case with its fan behind a round grille, the output slot over it and a side tank.
fn hazer(p: &mut Painter, f: &Frame, o: &Out, d: Detail) -> V {
    let h = [0.18, 0.2, 0.15];
    f.bevel(p, [0.0, h[1], 0.0], h, 0.015, PAINT);
    let face = h[2] + 0.001;
    let slot = [0.0, 0.34, face];
    f.patch(p, slot, [0.12, 0.0, 0.0], [0.0, 0.012, 0.0], rgb(0x020203));
    if d == Detail::Mass {
        return f.pt(slot);
    }
    let fan = [0.0, 0.16, face];
    f.round(p, fan, FRONT, 0.12, 12, f.lit(Z, fan, IRON));
    f.round(p, add(fan, [0.0, 0.0, 0.001]), FRONT, 0.105, 12, rgb(0x08090b));
    let spin = o.time * 9.0 * o.fog.max(0.05);
    for k in 0..3 {
        let a = spin + k as f32 * std::f32::consts::TAU / 3.0;
        let tip = add(fan, [a.cos() * 0.09, a.sin() * 0.09, 0.002]);
        f.e.line(p, f.pt(add(fan, [0.0, 0.0, 0.002])), f.pt(tip), 0.03 * f.s, rgb(0x4a4d56));
    }
    if d == Detail::All {
        for r in [0.04, 0.07, 0.1] {
            for k in 0..12 {
                let a = k as f32 / 12.0 * std::f32::consts::TAU;
                let b = (k + 1) as f32 / 12.0 * std::f32::consts::TAU;
                let at = |t: f32| f.pt(add(fan, [t.cos() * r, t.sin() * r, 0.003]));
                f.e.line(p, at(a), at(b), 0.004 * f.s, colour([0.55, 0.57, 0.62], 1.0));
            }
        }
    }
    tank(p, f, [h[0] + 0.06, 0.14, 0.0], [0.05, 0.12, 0.1], d);
    handle(p, f, h[1] * 2.0, 0.1);
    led(p, f, [0.14, 0.36, face], if o.level > DARK { [0.3, 1.0, 0.5] } else { [1.0, 0.6, 0.15] }, d);
    f.pt(slot)
}

/// A flame unit: a low steel base with hazard stripes, the nozzle up its middle and the igniter beside it.
fn flame(p: &mut Painter, f: &Frame, on: bool, d: Detail) -> V {
    let h = [0.2, 0.08, 0.2];
    f.bevel(p, [0.0, h[1], 0.0], h, 0.012, Mat { c: [0.42, 0.24, 0.1], gloss: 0.4 });
    let tip = [0.0, 0.34, 0.0];
    f.can(
        p,
        f.pt([0.0, 0.25, 0.0]),
        f.dir([0.0, 0.09 * f.s, 0.0]),
        (0.03 * f.s, 0.022 * f.s),
        STEEL,
        Some(rgb(0x050506)),
    );
    if d == Detail::Mass {
        return f.pt(tip);
    }
    f.can(p, f.pt([0.0, 0.17, 0.0]), f.dir([0.0, 0.01 * f.s, 0.0]), (0.07 * f.s, 0.07 * f.s), IRON, None);
    f.e.line(p, f.pt([0.05, 0.17, 0.0]), f.pt([0.03, 0.33, 0.0]), 0.008 * f.s, colour([0.6, 0.62, 0.66], 1.0));
    let spark = if on { [1.0, 0.55, 0.15] } else { [0.35, 0.18, 0.08] };
    led(p, f, [0.03, 0.335, 0.0], spark, d);
    led(p, f, [-0.15, 0.05, h[2] + 0.001], if on { [1.0, 0.25, 0.2] } else { [0.3, 1.0, 0.5] }, d);
    if d == Detail::All {
        for k in 0..6 {
            let x = -0.1 + k as f32 * 0.04;
            let hue = if k % 2 == 0 { [0.95, 0.78, 0.1] } else { [0.05; 3] };
            f.patch(p, [x, 0.12, h[2] + 0.001], [0.02, 0.0, 0.0], [0.0, 0.025, 0.0], colour(hue, 1.0));
        }
        handle(p, f, h[1] * 2.0, 0.16);
    }
    f.pt(tip)
}

/// A cold spark machine: a square base with a steel grille on top where the sparks leave and a small readout.
fn spark(p: &mut Painter, f: &Frame, on: bool, d: Detail) -> V {
    let h = [0.17, 0.11, 0.17];
    f.bevel(p, [0.0, h[1], 0.0], h, 0.015, PAINT);
    let top = h[1] * 2.0 + 0.001;
    f.patch(p, [0.0, top, 0.0], [0.0, 0.0, 0.1], [0.1, 0.0, 0.0], f.lit(Y, [0.0, top, 0.0], STEEL));
    f.patch(p, [0.0, top + 0.001, 0.0], [0.0, 0.0, 0.08], [0.08, 0.0, 0.0], rgb(0x060607));
    if d == Detail::Mass {
        return f.pt([0.0, top, 0.0]);
    }
    let bars = if d == Detail::All { 7 } else { 3 };
    for k in 0..bars {
        let s = -0.08 + 0.16 * (k as f32 + 0.5) / bars as f32;
        let bar = f.lit(Y, [0.0, top, 0.0], STEEL);
        f.patch(p, [s, top + 0.002, 0.0], [0.0, 0.0, 0.08], [0.004, 0.0, 0.0], bar);
        f.patch(p, [0.0, top + 0.002, s], [0.0, 0.0, 0.004], [0.08, 0.0, 0.0], bar);
    }
    if on {
        f.round(p, [0.0, top + 0.003, 0.0], TOP, 0.03, 8, colour([1.0, 0.8, 0.45], 0.8));
    }
    let face = h[2] + 0.001;
    f.patch(p, [0.0, 0.13, face], [0.06, 0.0, 0.0], [0.0, 0.022, 0.0], rgb(0x050506));
    led(p, f, [0.0, 0.13, face + 0.001], if on { [1.0, 0.3, 0.2] } else { [0.6, 0.12, 0.1] }, d);
    if d == Detail::All {
        handles(p, f, h[0], h[1]);
    }
    f.pt([0.0, top, 0.0])
}

/// Two recessed grips on the sides of a box `half` wide, `y` up.
fn handles(p: &mut Painter, f: &Frame, half: f32, y: f32) {
    for side in [-1.0f32, 1.0] {
        f.patch(p, [side * (half + 0.001), y, 0.0], [0.0, 0.02, 0.0], [0.0, 0.0, side * 0.06], rgb(0x040405));
    }
}

/// A confetti cannon: a short base and the tube tipped up from it toward the crowd, its mouth dark.
fn confetti(p: &mut Painter, f: &Frame, d: Detail) -> V {
    f.bevel(p, [0.0, 0.05, 0.0], [0.14, 0.05, 0.14], 0.012, PAINT);
    let up = norm([0.0, 0.85, 0.5]);
    let base = [0.0, 0.12, -0.04];
    let mouth = add(base, up.map(|v| v * 0.5));
    let mid = f.pt(add(base, up.map(|v| v * 0.25)));
    let axis = f.dir(up.map(|v| v * 0.25 * f.s));
    f.can(p, mid, axis, (0.065 * f.s, 0.075 * f.s), Mat { c: [0.6, 0.62, 0.66], gloss: 0.7 }, Some(rgb(0x060607)));
    if d == Detail::Mass {
        return f.pt(mouth);
    }
    f.block(p, [0.0, 0.13, -0.04], [0.05, 0.03, 0.05], IRON);
    for k in [0.1, 0.42] {
        let at = f.pt(add(base, up.map(|v| v * k)));
        f.can(p, at, f.dir(up.map(|v| v * 0.012 * f.s)), (0.072 * f.s, 0.08 * f.s), RUBBER, None);
    }
    if d == Detail::All {
        f.block(p, [0.1, 0.11, 0.1], [0.025, 0.012, 0.025], Mat::from([0.75, 0.15, 0.12]));
        led(p, f, [-0.1, 0.05, 0.141], [0.3, 1.0, 0.5], d);
    }
    f.pt(mouth)
}
