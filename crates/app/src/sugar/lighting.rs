//! The Lighting mode: the rig's fixtures and their patch, the live controls, and the stage seen in 3D (or
//! from above) with each beam in the colour it is sending.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{fade, hit};
use crate::lights::{Kind, Lights, Look, Mode, Music, Part, Preset, SCENES, hue};
use crate::state::{State, Target};
use crate::theme;

const TEXT: u32 = theme::TEXT;
const DIM: u32 = theme::DIM;
const ACCENT: u32 = theme::ACCENT;
const RED: u32 = rgb(0xff5a5f);
const LABEL: Style = Style::new(10.0, Weight::Bold, DIM);
const BODY: Style = Style::new(12.0, Weight::Regular, TEXT);
const SOFT: Style = Style::new(10.0, Weight::Regular, DIM);
/// The least a finger is given, in points.
const TOUCH: f32 = 48.0;
const PAGES: [&str; 4] = ["FIXTURES", "PATCH", "LIVE", "STAGE"];
const MODES: [(&str, Mode); 3] = [("AUTO", Mode::Auto), ("MANUAL", Mode::Manual), ("HYBRID", Mode::Hybrid)];
/// Wider than this, the live page has the stage beside it.
const WIDE: f32 = 1000.0;

/// What a press in Lighting touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lx {
    Page(u8),
    Mode(u8),
    Blackout,
    Flash,
    Preset(u8),
    /// Master, dimmer, strobe.
    Fader(u8),
    Colour,
    Pad,
    /// Lets go of every held control, so hybrid's show comes back whole.
    Free,
    Scene(u8),
    Fixture(u16),
    /// A fixture's group, stepped on a tap.
    GroupOf(u16),
    /// Which group the hands act on: 0 all, then each group.
    Only(u8),
    Add(u8),
    Remove,
    Search,
    Output,
    /// Universe and address steps of the picked fixture.
    Move(i8, i16),
    /// A channel of the patch grid: the picked fixture starts there.
    Cell(u16),
    Stage,
    Flat,
}

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::BACKDROP);
    let two = r.w < 700.0;
    let hh = if two { TOUCH * 2.0 + 12.0 } else { TOUCH + 12.0 };
    head(p, s, Rect::new(r.x, r.y, r.w, hh), two);
    let body = Rect::new(r.x, r.y + hh, r.w, r.h - hh);
    match s.lights.page {
        0 => fixtures(p, s, body),
        1 => patch(p, s, body),
        3 => stage(p, s, body),
        _ if r.w >= WIDE => {
            let lw = (r.w * 0.45).min(560.0);
            live(p, s, Rect::new(body.x, body.y, lw, body.h));
            stage(p, s, Rect::new(body.x + lw, body.y, body.w - lw, body.h));
        }
        _ => live(p, s, body),
    }
}

fn press(s: &State, t: Lx) -> bool {
    s.pressed(Target::Light(t))
}

fn chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, colour: u32, t: Lx) {
    let fill = if on {
        colour
    } else if press(s, t) {
        theme::PRESSED
    } else {
        theme::RAISED
    };
    p.rect(r.x, r.y, r.w, r.h, 10.0, fill);
    let ink = if on { rgb(0x151329) } else { TEXT };
    theme::centred(p, r, Style { colour: ink, ..LABEL }, label);
    hit(s, r, Target::Light(t));
}

/// Chips from `x`, each as wide as its words and at least a finger, onto a new row past `right`; returns
/// where the last row ended and its top.
fn chips(p: &mut Painter, s: &mut State, x: f32, y: f32, right: f32, items: &[(&str, bool, u32, Lx)]) -> (f32, f32) {
    let (left, mut x, mut y) = (x, x, y);
    for &(label, on, colour, t) in items {
        let w = (p.text_width(LABEL, label) + 24.0).max(TOUCH);
        if x > left && x + w > right {
            (x, y) = (left, y + TOUCH + 6.0);
        }
        chip(p, s, Rect::new(x, y, w, TOUCH), label, on, colour, t);
        x += w + 6.0;
    }
    (x, y)
}

fn head(p: &mut Painter, s: &mut State, r: Rect, two: bool) {
    p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    let x = r.x + 10.0;
    let tw = if two { ((r.w - 20.0) / PAGES.len() as f32).min(110.0) } else { 96.0 };
    let y = r.y + 6.0;
    p.outlined(x, y, tw * PAGES.len() as f32, TOUCH, TOUCH * 0.5, theme::CONTROL, 1.0, theme::BORDER);
    for (n, name) in PAGES.iter().enumerate() {
        let b = Rect::new(x + n as f32 * tw, y, tw, TOUCH);
        let on = usize::from(s.lights.page) == n;
        if on {
            p.rect(b.x + 3.0, b.y + 3.0, b.w - 6.0, b.h - 6.0, (b.h - 6.0) * 0.5, ACCENT);
        }
        theme::centred(p, b, Style { colour: if on { rgb(0x151329) } else { DIM }, ..LABEL }, name);
        hit(s, b, Target::Light(Lx::Page(n as u8)));
    }
    let (mx, my) = if two { (x, y + TOUCH + 6.0) } else { (x + tw * PAGES.len() as f32 + 16.0, y) };
    let l = &s.lights;
    let mut items: Vec<(&str, bool, u32, Lx)> =
        MODES.iter().enumerate().map(|(n, &(name, m))| (name, l.mode == m, ACCENT, Lx::Mode(n as u8))).collect();
    items.push(("BLACKOUT", l.blackout, RED, Lx::Blackout));
    chips(p, s, mx, my, r.x + r.w - 8.0, &items);
}

/// A fixture's look as one colour, its dimmer in it.
fn shade(l: Look) -> u32 {
    let byte = |v: f32| ((v * l.dim).clamp(0.0, 1.0) * 255.0) as u32;
    rgb(byte(l.rgb[0]) << 16 | byte(l.rgb[1]) << 8 | byte(l.rgb[2]))
}

fn look_of(l: &Lights, i: usize) -> Look {
    l.looks.get(i).copied().unwrap_or_default()
}

fn fixtures(p: &mut Painter, s: &mut State, r: Rect) {
    let side = if r.w >= 700.0 { (r.w * 0.38).min(380.0) } else { 0.0 };
    let list = Rect::new(r.x, r.y, r.w - side, if side > 0.0 { r.h } else { r.h - 3.0 * (TOUCH + 8.0) - 30.0 });
    let rows = ((list.h - 8.0) / (TOUCH + 2.0)).floor().max(1.0) as usize;
    let clashes = s.lights.clashes();
    let n = s.lights.fixtures.len();
    let first = s.lights.picked.map_or(0, |i| (i + 1).saturating_sub(rows));
    for (k, i) in (first..n).take(rows).enumerate() {
        let row = Rect::new(list.x + 8.0, list.y + 6.0 + k as f32 * (TOUCH + 2.0), list.w - 16.0, TOUCH);
        let f = s.lights.fixtures[i].clone();
        let picked = s.lights.picked == Some(i);
        let fill = if picked { fade(ACCENT, 0x30) } else { theme::PANEL };
        p.rect(row.x, row.y, row.w, row.h, 8.0, fill);
        hit(s, row, Target::Light(Lx::Fixture(i as u16)));
        let c = shade(look_of(&s.lights, i));
        p.disc(row.x + 22.0, row.y + row.h * 0.5, 9.0, c, fade(c, 0x60));
        let base = row.y + row.h * 0.5 + 4.0;
        p.text_in(row.x + 42.0, base, row.w * 0.4, BODY, &f.name);
        let addr = format!("{} . {:03}", f.universe + 1, f.address);
        let st = if clashes.contains(&i) { Style { colour: RED, ..SOFT } } else { SOFT };
        p.text(row.x + 42.0 + row.w * 0.42, base, st, &addr);
        let g = s.lights.groups.get(usize::from(f.group)).cloned().unwrap_or_default();
        let gw = (p.text_width(LABEL, &g) + 20.0).max(TOUCH);
        chip(p, s, Rect::new(row.x + row.w - gw, row.y, gw, TOUCH), &g, false, ACCENT, Lx::GroupOf(i as u16));
    }
    if n == 0 {
        theme::centred(p, list, SOFT, "No fixtures yet: add one below");
    }
    let tools = if side > 0.0 {
        Rect::new(r.x + r.w - side, r.y, side, r.h)
    } else {
        Rect::new(r.x, list.y + list.h, r.w, r.h - list.h)
    };
    let mut y = tools.y + 10.0;
    p.text(tools.x + 10.0, y + 8.0, LABEL, "ADD");
    y += 16.0;
    let kinds: Vec<(&str, bool, u32, Lx)> =
        Kind::ALL.iter().enumerate().map(|(n, k)| (k.short(), false, ACCENT, Lx::Add(n as u8))).collect();
    chips(p, s, tools.x + 10.0, y, tools.x + tools.w - 8.0, &kinds);
    y += TOUCH + 8.0;
    let l = &s.lights;
    let search = if l.searching { "SEARCHING" } else { "SEARCH" };
    let items = [(search, l.searching, ACCENT, Lx::Search), ("OUTPUT", l.output, ACCENT, Lx::Output)];
    chips(p, s, tools.x + 10.0, y, tools.x + tools.w - 8.0, &items);
    y += TOUCH + 8.0;
    let found = if s.lights.found.is_empty() {
        "No nodes found: output goes to every node".to_string()
    } else {
        let names: Vec<String> = s
            .lights
            .found
            .iter()
            .map(|f| format!("{} {}.{}.{}.{}", f.name, f.ip[0], f.ip[1], f.ip[2], f.ip[3]))
            .collect();
        names.join(", ")
    };
    p.text_in(tools.x + 10.0, y + 10.0, tools.w - 20.0, SOFT, &found);
    y += 22.0;
    if side > 0.0 || y + TOUCH < r.y + r.h {
        groups(p, s, tools.x + 10.0, y);
    }
}

/// The groups the hands may be kept to.
fn groups(p: &mut Painter, s: &mut State, x: f32, y: f32) {
    let l = &s.lights;
    let mut items: Vec<(String, bool, Lx)> = vec![("ALL".into(), l.only.is_none(), Lx::Only(0))];
    for (n, g) in l.groups.iter().enumerate() {
        items.push((g.to_uppercase(), l.only == Some(n as u8), Lx::Only(n as u8 + 1)));
    }
    let mut x = x;
    for (label, on, t) in items {
        let w = (p.text_width(LABEL, &label) + 24.0).max(TOUCH);
        chip(p, s, Rect::new(x, y, w, TOUCH), &label, on, ACCENT, t);
        x += w + 6.0;
    }
}

fn patch(p: &mut Painter, s: &mut State, r: Rect) {
    let universe = s.lights.picked.and_then(|i| s.lights.fixtures.get(i)).map_or(0, |f| f.universe);
    let bar = TOUCH + 16.0;
    let grid = Rect::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, r.h - bar - 16.0);
    let cols = if grid.w / grid.h.max(1.0) > 1.4 { 32 } else { 16 };
    let rows = 512 / cols;
    let (cw, ch) = (grid.w / cols as f32, grid.h / rows as f32);
    let mut owner = [None::<usize>; 512];
    for (i, f) in s.lights.fixtures.iter().enumerate().filter(|(_, f)| f.universe == universe) {
        for c in f.address..f.address + f.kind.channels() {
            if let Some(o) = owner.get_mut(usize::from(c) - 1) {
                *o = Some(i);
            }
        }
    }
    let dmx = s.lights.dmx();
    for (c, o) in owner.iter().enumerate() {
        let (cx, cy) = (grid.x + (c % cols) as f32 * cw, grid.y + (c / cols) as f32 * ch);
        let fill = match o {
            Some(i) if s.lights.picked == Some(*i) => fade(ACCENT, 0x90),
            Some(i) => fade(theme::STEM[i % 4], 0x50),
            None => theme::PANEL,
        };
        p.rect(cx + 0.5, cy + 0.5, cw - 1.0, ch - 1.0, 2.0, fill);
        let v = dmx.get(usize::from(universe)).map_or(0, |u| u[c]);
        if v > 0 {
            p.rect(cx + 1.0, cy + ch - 3.0, (cw - 2.0) * f32::from(v) / 255.0, 2.0, 1.0, TEXT);
        }
    }
    // The grid's cells are too small to touch each: a tap is read by where it fell.
    hit(s, grid, Target::Light(Lx::Cell(universe)));
    let y = r.y + r.h - bar + 8.0;
    let words = match s.lights.picked.and_then(|i| s.lights.fixtures.get(i)) {
        Some(f) => format!("{}: universe {}, from {}", f.name, f.universe + 1, f.address),
        None => format!("Universe {}: pick a fixture to move it", universe + 1),
    };
    let (x, _) = chips(
        p,
        s,
        r.x + 8.0,
        y,
        r.x + r.w - 8.0,
        &[
            ("U-", false, ACCENT, Lx::Move(-1, 0)),
            ("U+", false, ACCENT, Lx::Move(1, 0)),
            ("-1", false, ACCENT, Lx::Move(0, -1)),
            ("+1", false, ACCENT, Lx::Move(0, 1)),
            ("REMOVE", false, RED, Lx::Remove),
        ],
    );
    p.text_in(x + 6.0, y + TOUCH * 0.5 + 4.0, r.x + r.w - x - 14.0, SOFT, &words);
}

fn fader(p: &mut Painter, s: &mut State, r: Rect, name: &str, v: f32, held: bool, t: Lx) {
    p.rect(r.x, r.y, r.w, r.h, 10.0, theme::WELL);
    let fill = (r.h - 8.0) * v.clamp(0.0, 1.0);
    let c = if held { ACCENT } else { fade(ACCENT, 0x90) };
    p.rect(r.x + 4.0, r.y + r.h - 4.0 - fill, r.w - 8.0, fill, 7.0, c);
    theme::centred(p, Rect::new(r.x, r.y + r.h + 2.0, r.w, 16.0), LABEL, name);
    hit(s, r, Target::Light(t));
}

fn live(p: &mut Painter, s: &mut State, r: Rect) {
    let pad = 10.0;
    let l = &s.lights;
    let (h, m) = (l.hands, l.mode);
    let held = |k: usize| m != Mode::Hybrid || h.held[k];
    let tall = r.h > r.w * 1.1;
    // Faders, then the colour and position pads beside them (under them when upright).
    let fh = if tall { (r.h * 0.3).clamp(120.0, 220.0) } else { (r.h - 2.0 * pad - 18.0).clamp(120.0, 260.0) };
    let fw = TOUCH;
    let mut x = r.x + pad;
    let y = r.y + pad;
    let master = l.master;
    fader(p, s, Rect::new(x, y, fw, fh), "MASTER", master, true, Lx::Fader(0));
    x += fw + 8.0;
    fader(p, s, Rect::new(x, y, fw, fh), "DIM", h.dim, held(0), Lx::Fader(1));
    x += fw + 8.0;
    fader(p, s, Rect::new(x, y, fw, fh), "STROBE", h.strobe, held(3), Lx::Fader(2));
    x += fw + 12.0;
    let (room, py) = if tall { (r.w - 2.0 * pad, y + fh + 26.0) } else { (r.x + r.w - pad - x, y) };
    let side = ((room - 10.0) * 0.5).min(if tall { r.h * 0.24 } else { fh }).max(TOUCH);
    // On its side, the pads give way so the scenes and presets keep a column beside them.
    let side = if !tall && room - 300.0 >= 220.0 { side.min((room - 300.0) * 0.5 - 5.0) } else { side };
    let px = if tall { r.x + pad } else { x };
    let colour = Rect::new(px, py, side, side);
    let steps = 12;
    for k in 0..steps {
        let a = hue(k as f32 / steps as f32, 1.0, 1.0);
        let c = rgb(((a[0] * 255.0) as u32) << 16 | ((a[1] * 255.0) as u32) << 8 | (a[2] * 255.0) as u32);
        let w = colour.w / steps as f32;
        p.gradient(colour.x + k as f32 * w, colour.y, w + 0.5, colour.h, 0.0, c, rgb(0xffffff), 0.0, 0);
    }
    p.outlined(colour.x, colour.y, colour.w, colour.h, 8.0, 0, 1.0, theme::BORDER);
    let (cx, cy) = (colour.x + h.hue * colour.w, colour.y + (1.0 - h.sat) * colour.h);
    p.outlined(cx - 9.0, cy - 9.0, 18.0, 18.0, 9.0, 0, 2.0, if held(1) { TEXT } else { DIM });
    hit(s, colour, Target::Light(Lx::Colour));
    let pt = Rect::new(colour.x + side + 10.0, py, side, side);
    p.rect(pt.x, pt.y, pt.w, pt.h, 8.0, theme::WELL);
    p.rect(pt.x + pt.w * 0.5, pt.y + 6.0, 1.0, pt.h - 12.0, 0.0, theme::SEPARATOR);
    p.rect(pt.x + 6.0, pt.y + pt.h * 0.5, pt.w - 12.0, 1.0, 0.0, theme::SEPARATOR);
    let (dx, dy) = (pt.x + (h.pan * 0.5 + 0.5) * pt.w, pt.y + (0.5 - h.tilt * 0.5) * pt.h);
    p.disc(dx, dy, 10.0, if held(2) { ACCENT } else { DIM }, fade(ACCENT, 0x40));
    theme::centred(p, Rect::new(pt.x, pt.y + pt.h + 2.0, pt.w, 16.0), LABEL, "PAN / TILT");
    hit(s, pt, Target::Light(Lx::Pad));
    // The rest goes under the pads, or beside them when the page lies on its side with room to spare.
    let beside = pt.x + pt.w + 16.0;
    let (cx0, mut y, right) = if !tall && r.x + r.w - beside >= 280.0 {
        (beside, r.y + pad, r.x + r.w - pad)
    } else {
        (r.x + pad, py.max(y) + if tall { side } else { side.max(fh) } + 26.0, r.x + r.w - pad)
    };
    let cw = right - cx0;
    // Scenes: a tap on an empty pad keeps the hands in it, on a kept one brings them back.
    let per_row = ((cw + 6.0) / (TOUCH + 6.0)).floor().clamp(1.0, SCENES as f32) as usize;
    let sw = (cw - (per_row - 1) as f32 * 6.0) / per_row as f32;
    for n in 0..SCENES {
        let (col, row) = (n % per_row, n / per_row);
        let b = Rect::new(cx0 + col as f32 * (sw + 6.0), y + row as f32 * (TOUCH + 6.0), sw, TOUCH);
        let kept = s.lights.scenes[n];
        let on = s.lights.scene == Some(n);
        let fill = match kept {
            Some(k) => fade(shade(Look { dim: 1.0, rgb: hue(k.hue, k.sat, 1.0), ..Look::default() }), 0xa0),
            None => theme::PANEL,
        };
        p.rect(b.x, b.y, b.w, b.h, 8.0, fill);
        if on {
            p.outlined(b.x, b.y, b.w, b.h, 8.0, 0, 2.0, TEXT);
        }
        let ink = Style { colour: if kept.is_some() { TEXT } else { DIM }, ..LABEL };
        theme::centred(p, b, ink, &format!("{}", n + 1));
        hit(s, b, Target::Light(Lx::Scene(n as u8)));
    }
    y += SCENES.div_ceil(per_row) as f32 * (TOUCH + 6.0) + 4.0;
    let l = &s.lights;
    let mut items = vec![("FLASH ON BEAT", l.flash_beat, ACCENT, Lx::Flash)];
    if l.mode == Mode::Hybrid {
        items.push(("LET GO", false, ACCENT, Lx::Free));
    }
    let presets =
        Preset::ALL.iter().enumerate().map(|(n, pr)| (pr.name(), l.preset == *pr, ACCENT, Lx::Preset(n as u8)));
    items.extend(presets);
    let (_, last) = chips(p, s, cx0, y, right, &items);
    y = last + TOUCH + 8.0;
    let m = s.lights.music;
    let part = match m.part {
        Part::Groove => "groove",
        Part::Build => "build",
        Part::Drop => "drop",
        Part::Break => "break",
    };
    let words = if m.playing {
        format!("{:.0} BPM, {part}, energy {}{}", m.bpm, m.energy, if m.mixing { ", mixing" } else { "" })
    } else {
        "Waiting for music".into()
    };
    p.text_in(cx0, y + 10.0, cw, SOFT, &words);
}

/// A point of the room as seen by the camera: screen x, y and how far off it is.
struct Camera {
    yaw: f32,
    pitch: f32,
    centre: (f32, f32),
    focal: f32,
}

impl Camera {
    fn new(r: Rect, (yaw, pitch): (f32, f32)) -> Self {
        Self { yaw, pitch, centre: (r.x + r.w * 0.5, r.y + r.h * 0.55), focal: r.w.min(r.h * 1.6) * 0.9 }
    }

    fn at(&self, [x, y, z]: [f32; 3]) -> Option<(f32, f32, f32)> {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let (x, y, z) = (x, y - 2.0, z - 0.5);
        let (x, z) = (x * cy - z * sy, x * sy + z * cy);
        let (y, z) = (y * cp - z * sp, y * sp + z * cp);
        let depth = 13.0 - z;
        if depth > 0.5 {
            Some((self.centre.0 + x / depth * self.focal, self.centre.1 - y / depth * self.focal, depth))
        } else {
            None
        }
    }
}

/// Where a fixture's beam meets the floor.
fn aim(at: [f32; 3], kind: Kind, l: Look) -> [f32; 3] {
    let (pan, tilt) = match kind {
        Kind::Head => (l.pan * 1.2, l.tilt * 0.7),
        Kind::Bar => (0.0, 0.0),
        _ => (0.0, 0.35),
    };
    let (dx, dz) = (pan.sin(), tilt.sin() + 0.25);
    let drop = at[1].max(0.1);
    [at[0] + dx * drop, 0.0, at[2] + dz * drop]
}

/// Whether a strobing look is lit at this moment.
fn lit(l: Look, t: f32) -> bool {
    l.strobe <= 0.01 || (t * (4.0 + l.strobe * 16.0)).fract() < 0.35
}

fn stage(p: &mut Painter, s: &mut State, r: Rect) {
    let r = Rect::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, r.h - 16.0);
    p.rect(r.x, r.y, r.w, r.h, 12.0, rgb(0x08080a));
    hit(s, r, Target::Light(Lx::Stage));
    let t = crate::clock::now().duration_since(s.lights.born).as_secs_f32();
    if s.lights.flat {
        plan(p, s, r, t)
    } else {
        room(p, s, r, t)
    }
    let label = if s.lights.flat { "3D" } else { "2D" };
    chip(p, s, Rect::new(r.x + r.w - TOUCH - 8.0, r.y + 8.0, TOUCH, TOUCH), label, false, ACCENT, Lx::Flat);
}

/// The room in perspective: floor, back wall and truss, each beam a cone of light with its pool on the floor.
fn room(p: &mut Painter, s: &State, r: Rect, t: f32) {
    let cam = Camera::new(r, s.lights.orbit);
    let line = |p: &mut Painter, a: [f32; 3], b: [f32; 3], c: u32| {
        if let (Some(a), Some(b)) = (cam.at(a), cam.at(b)) {
            p.line((a.0, a.1), (b.0, b.1), 1.0, c);
        }
    };
    for k in 0..=10 {
        let v = -5.0 + k as f32;
        line(p, [v, 0.0, -3.0], [v, 0.0, 5.0], theme::SEPARATOR);
        line(p, [-5.0, 0.0, v * 0.8 + 1.0], [5.0, 0.0, v * 0.8 + 1.0], theme::SEPARATOR);
    }
    for (a, b) in [([-5.0, 0.0, -3.0], [-5.0, 6.0, -3.0]), ([5.0, 0.0, -3.0], [5.0, 6.0, -3.0])] {
        line(p, a, b, theme::BORDER);
    }
    line(p, [-5.0, 6.0, -3.0], [5.0, 6.0, -3.0], theme::BORDER);
    line(p, [-4.0, 4.0, 1.0], [4.0, 4.0, 1.0], theme::FAINT);
    line(p, [-4.0, 4.5, -1.5], [4.0, 4.5, -1.5], theme::FAINT);
    // Far beams first, so the near ones lay over them.
    let mut order: Vec<usize> = (0..s.lights.fixtures.len()).collect();
    let far = |i: &usize| cam.at(s.lights.fixtures[*i].at).map_or(0.0, |q| -q.2);
    order.sort_by(|a, b| far(a).total_cmp(&far(b)));
    for i in order {
        let f = &s.lights.fixtures[i];
        let l = look_of(&s.lights, i);
        let (Some(from), Some(to)) = (cam.at(f.at), cam.at(aim(f.at, f.kind, l))) else { continue };
        let c = shade(Look { dim: 1.0, ..l });
        let on = lit(l, t) && l.dim > 0.02;
        if on && f.kind != Kind::Bar {
            let spread = (if f.kind == Kind::Head { 0.25 } else { 0.6 }) / to.2 * cam.focal;
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let n = dx.hypot(dy).max(1.0);
            let (nx, ny) = (-dy / n * spread, dx / n * spread);
            let a = (l.dim * 0x60 as f32) as u32;
            p.tri([(from.0, from.1), (to.0 + nx, to.1 + ny), (to.0 - nx, to.1 - ny)], 0.0, fade(c, a));
            let pool = spread * 1.1;
            p.glow(to.0 - pool, to.1 - pool * 0.4, pool * 2.0, pool * 0.8, pool * 0.4, pool * 0.3, fade(c, a + 0x30));
        }
        let size = (0.25 / from.2 * cam.focal).max(4.0);
        let body = if on { fade(c, 0x40 + (l.dim * 0xbf as f32) as u32) } else { theme::RAISED };
        if f.kind == Kind::Bar {
            p.rect(from.0 - size * 3.0, from.1 - size * 0.4, size * 6.0, size * 0.8, size * 0.3, body);
        } else {
            p.disc(from.0, from.1, size, body, theme::BORDER);
        }
        if s.lights.picked == Some(i) {
            p.outlined(
                from.0 - size - 4.0,
                from.1 - size - 4.0,
                size * 2.0 + 8.0,
                size * 2.0 + 8.0,
                size + 4.0,
                0,
                1.5,
                TEXT,
            );
        }
    }
}

/// From above: the room's floor, each fixture where it hangs and its pool of light; the picked one is moved by
/// a drag.
fn plan(p: &mut Painter, s: &State, r: Rect, t: f32) {
    let k = (r.w / 11.0).min(r.h / 9.0);
    let (ox, oy) = (r.x + r.w * 0.5, r.y + r.h * 0.5 - k);
    p.outlined(ox - 5.0 * k, oy - 3.0 * k, 10.0 * k, 8.0 * k, 4.0, 0, 1.0, theme::BORDER);
    for (i, f) in s.lights.fixtures.iter().enumerate() {
        let l = look_of(&s.lights, i);
        let c = shade(Look { dim: 1.0, ..l });
        let to = aim(f.at, f.kind, l);
        if lit(l, t) && l.dim > 0.02 {
            let rad = k * if f.kind == Kind::Head { 0.6 } else { 1.1 };
            let a = (l.dim * 0x90 as f32) as u32;
            p.glow(ox + to[0] * k - rad, oy + to[2] * k - rad, rad * 2.0, rad * 2.0, rad, rad * 0.5, fade(c, a));
        }
        let (fx, fy) = (ox + f.at[0] * k, oy + f.at[2] * k);
        p.disc(fx, fy, 7.0, if l.dim > 0.02 { c } else { theme::RAISED }, theme::BORDER);
        if s.lights.picked == Some(i) {
            p.outlined(fx - 11.0, fy - 11.0, 22.0, 22.0, 11.0, 0, 1.5, TEXT);
        }
    }
}

/// Room metres under a point of the plan.
fn plan_at(r: Rect, x: f32, y: f32) -> (f32, f32) {
    let k = (r.w / 11.0).min(r.h / 9.0);
    ((x - (r.x + r.w * 0.5)) / k, (y - (r.y + r.h * 0.5 - k)) / k)
}

impl State {
    /// The music as the lights read it: the loudest playing deck's beat, section and energy.
    fn light_music(&self) -> Music {
        let playing: Vec<usize> =
            (0..self.decks.len()).filter(|&d| self.telemetry.decks[d].playing && self.decks[d].volume > 0.05).collect();
        let level = self.telemetry.main_peak[0].max(self.telemetry.main_peak[1]).clamp(0.0, 1.0);
        let lead = playing.iter().copied().max_by(|&a, &b| {
            let v = |d: usize| self.decks[d].volume * self.telemetry.decks[d].peak.max(0.01);
            v(a).total_cmp(&v(b))
        });
        let Some(d) = lead else { return Music { level, ..Music::default() } };
        let mut m = Music { playing: true, level, mixing: playing.len() > 1, ..Music::default() };
        let pos = self.telemetry.decks[d].position;
        if let Some((g, b)) = self.decks[d].beat() {
            m.bpm = g.bpm as f32;
            m.beat = ((pos - g.first_beat) / b).max(0.0);
        }
        if let Some(l) = &self.decks[d].loaded {
            let at = pos / f64::from(l.rate.max(1));
            if let Some(ph) = l.phrases.iter().rev().find(|ph| ph.start <= at) {
                use djsugar_engine::phrases::PhraseKind as K;
                m.part = match ph.kind {
                    K::Build => Part::Build,
                    K::Drop => Part::Drop,
                    K::Breakdown => Part::Break,
                    _ => Part::Groove,
                };
                m.energy = ph.energy;
            }
        }
        m
    }

    /// Each frame, seen or not: the show follows the music and the rig is sent its channels.
    pub(crate) fn light_tick(&mut self) {
        let m = self.light_music();
        self.lights.frame(m);
        self.lights.tick();
    }

    pub(crate) fn light_press(&mut self, t: Lx, x: f32, y: f32) {
        let l = &mut self.lights;
        match t {
            Lx::Page(n) => l.page = n,
            Lx::Mode(n) => l.mode = MODES[usize::from(n) % MODES.len()].1,
            Lx::Blackout => l.blackout = !l.blackout,
            Lx::Flash => l.flash_beat = !l.flash_beat,
            Lx::Preset(n) => l.preset = Preset::ALL[usize::from(n) % Preset::ALL.len()],
            Lx::Free => l.hands.held = [false; 4],
            Lx::Scene(n) => l.scene_pad(usize::from(n)),
            Lx::Fixture(i) => l.picked = Some(usize::from(i)),
            Lx::GroupOf(i) => {
                let n = l.groups.len().max(1) as u8;
                if let Some(f) = l.fixtures.get_mut(usize::from(i)) {
                    f.group = (f.group + 1) % n;
                }
            }
            Lx::Only(0) => l.only = None,
            Lx::Only(n) => l.only = Some(n - 1),
            Lx::Add(k) => {
                let kind = Kind::ALL[usize::from(k) % Kind::ALL.len()];
                let n = l.fixtures.len() as f32;
                l.add(kind, [-4.0 + (n * 1.3) % 8.0, 4.0, 0.0], 0);
                l.picked = Some(l.fixtures.len() - 1);
            }
            Lx::Remove => l.remove(),
            Lx::Search => {
                if !l.searching {
                    l.discover();
                }
            }
            Lx::Output => l.output = !l.output,
            Lx::Move(u, a) => l.shift(i32::from(u), i32::from(a)),
            Lx::Flat => l.flat = !l.flat,
            Lx::Fader(_) | Lx::Colour | Lx::Pad | Lx::Cell(_) | Lx::Stage => self.light_at(t, x, y, (0.0, 0.0)),
        }
    }

    /// A finger on a continuous control, at (`x`, `y`) having moved by `delta`.
    pub(crate) fn light_at(&mut self, t: Lx, x: f32, y: f32, delta: (f32, f32)) {
        let Some(r) = self.rect_of(Target::Light(t)) else { return };
        let (u, v) = (((x - r.x) / r.w).clamp(0.0, 1.0), ((y - r.y) / r.h).clamp(0.0, 1.0));
        let l = &mut self.lights;
        match t {
            Lx::Fader(0) => l.master = 1.0 - v,
            Lx::Fader(1) => (l.hands.dim, l.hands.held[0]) = (1.0 - v, true),
            Lx::Fader(_) => (l.hands.strobe, l.hands.held[3]) = (1.0 - v, true),
            Lx::Colour => (l.hands.hue, l.hands.sat, l.hands.held[1]) = (u, 1.0 - v, true),
            Lx::Pad => (l.hands.pan, l.hands.tilt, l.hands.held[2]) = (u * 2.0 - 1.0, 1.0 - v * 2.0, true),
            Lx::Cell(universe) => {
                let cols = if r.w / r.h.max(1.0) > 1.4 { 32.0 } else { 16.0 };
                let c =
                    (u * cols).min(cols - 1.0) as u16 + (v * 512.0 / cols).min(512.0 / cols - 1.0) as u16 * cols as u16;
                if let Some(f) = l.picked.and_then(|i| l.fixtures.get_mut(i)) {
                    f.universe = universe;
                    f.address = (c + 1).min(513 - f.kind.channels());
                }
            }
            Lx::Stage if l.flat => {
                let (mx, mz) = plan_at(r, x, y);
                let near = l.fixtures.iter().position(|f| (f.at[0] - mx).hypot(f.at[2] - mz) < 0.6);
                if delta == (0.0, 0.0) {
                    l.picked = near.or(l.picked);
                } else if let Some(f) = l.picked.and_then(|i| l.fixtures.get_mut(i)) {
                    f.at[0] = mx.clamp(-5.0, 5.0);
                    f.at[2] = mz.clamp(-3.0, 5.0);
                }
            }
            Lx::Stage => {
                l.orbit.0 += delta.0 * 0.01;
                l.orbit.1 = (l.orbit.1 + delta.1 * 0.01).clamp(0.0, 1.2);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::View;

    fn shown(w: f32, h: f32, page: u8) -> (State, Painter) {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Light;
        s.lights.page = page;
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        s.tick();
        p.begin(1.0);
        crate::sugar::paint(&mut p, &mut s, w, h);
        (s, p)
    }

    const SHAPES: [(f32, f32); 4] = [(390.0, 844.0), (844.0, 390.0), (1280.0, 800.0), (1920.0, 1080.0)];

    #[test]
    fn every_page_fits_every_shape_with_targets_a_finger_can_hit() {
        for (w, h) in SHAPES {
            for page in 0..4u8 {
                let (s, _) = shown(w, h, page);
                for hit in s.hits.iter().filter(|h| matches!(h.target, Target::Light(_))) {
                    let r = hit.rect;
                    assert!(r.w >= TOUCH - 0.5 && r.h >= TOUCH - 0.5, "{w}x{h} page {page}: {:?} {r:?}", hit.target);
                    assert!(r.x >= -0.5 && r.x + r.w <= w + 0.5, "{w}x{h} page {page}: {:?} off the side", hit.target);
                }
                assert!(s.rect_of(Target::Light(Lx::Blackout)).is_some(), "{w}x{h}: blackout is always there");
            }
        }
    }

    #[test]
    fn the_hands_reach_the_rig_through_the_live_controls() {
        let (mut s, _) = shown(1280.0, 800.0, 2);
        s.light_press(Lx::Mode(1), 0.0, 0.0);
        let r = s.rect_of(Target::Light(Lx::Colour)).unwrap();
        s.light_press(Lx::Colour, r.x + r.w / 3.0, r.y);
        let f = s.rect_of(Target::Light(Lx::Fader(1))).unwrap();
        s.light_press(Lx::Fader(1), f.x, f.y);
        s.light_tick();
        assert!((s.lights.hands.hue - 1.0 / 3.0).abs() < 1e-4);
        let [red, green, _] = s.lights.looks[0].rgb;
        assert!(green > 0.99 && red < 0.01, "green, as picked");
        assert!((s.lights.looks[0].dim - 1.0).abs() < 1e-3);
        s.light_press(Lx::Blackout, 0.0, 0.0);
        s.light_tick();
        assert_eq!(s.lights.looks[0].dim, 0.0);
    }

    #[test]
    fn a_tap_on_the_patch_grid_moves_the_picked_fixture_there() {
        let (mut s, _) = shown(1280.0, 800.0, 1);
        s.light_press(Lx::Fixture(0), 0.0, 0.0);
        let r = s.rect_of(Target::Light(Lx::Cell(0))).unwrap();
        s.light_press(Lx::Cell(0), r.x + r.w * 0.99, r.y + r.h * 0.99);
        let f = &s.lights.fixtures[0];
        assert_eq!(f.address, 513 - f.kind.channels());
    }

    #[test]
    fn the_stage_turns_under_a_drag_and_moves_a_fixture_from_above() {
        let (mut s, _) = shown(1280.0, 800.0, 3);
        let r = s.rect_of(Target::Light(Lx::Stage)).unwrap();
        let was = s.lights.orbit;
        s.light_at(Lx::Stage, r.x + 10.0, r.y + 10.0, (30.0, 0.0));
        assert!(s.lights.orbit.0 > was.0);
        s.lights.flat = true;
        s.lights.picked = Some(0);
        s.light_at(Lx::Stage, r.x + r.w * 0.5, r.y + r.h * 0.5, (5.0, 5.0));
        assert!(s.lights.fixtures[0].at[0].abs() < 0.5, "moved to the middle");
    }
}
