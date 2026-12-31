//! The FM synth in the SOUND section: what each operator does to each as a grid of knobs, ready-made routings, an
//! operator's envelope and wave drawn, and the partials of the drawn wave under a finger.

use djsugar_studio::instrument::fm::patch::{OPS, RING, WAYS};
use djsugar_studio::instrument::fm::routing::{ROUTINGS, Routing};
use djsugar_studio::instrument::fm::wave::{DRAWN, PARTIALS};
use djsugar_studio::instrument::fm::{at, bent, turn_of};
use djsugar_studio::instrument::{InstrumentSpec, Kind};
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::{Dial, Fx, Over, dial};
use super::fxui_pics::trace;
use super::kit::{self, S1, S2, S3};
use super::mixer::TINY;
use super::{Cr, Create, Grab, SMALL, TOUCH, chip, fade, hit, say};
use crate::create::knobs::CHANNEL_KNOB;
use crate::create::look;
use crate::state::{State, Target};

/// The numbers over and beside the grid, and the room before the column of what is heard.
const HEAD_H: f32 = 13.0;
const LEAD: f32 = 18.0;
/// The most a cell of the grid takes.
const CELL: (f32, f32) = (132.0, 92.0);
/// The least room for what is said of the chosen cell beside the grid.
pub(super) const ASIDE: f32 = 284.0;
/// How far the grid goes up beside the section's own buttons on a phone held across, for its cells to be a finger high.
pub(super) const RAISE: f32 = 46.0;
/// How much works on an operator, and how much of it is heard, when a routing first puts it there.
const PUSH: f32 = 0.35;
const LOUD: f32 = 0.8;
/// Points of an operator's wave.
const POINTS: usize = 128;
/// The share of a full knob's length the held part of an envelope is drawn in, and the most knobs drawn before the
/// picture shrinks to hold them.
const HOLD: f32 = 0.6;
const SPAN: f32 = 2.2;

/// What a press on the FM synth's pages touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fm {
    /// The list of routings, and one of them.
    Routes,
    Route(u8),
    /// An envelope's picture, and the drawn wave's partials.
    Env,
    Bars,
    /// The shown operator's knobs kept, and put on another.
    Copy,
    Paste,
}

/// What the pages remember between frames.
#[derive(Debug)]
pub(super) struct Held {
    /// The grid's chosen cell: worked on, and working; the column after the operators is what is heard.
    cell: (usize, usize),
    /// The envelope's corners as last drawn, the one a finger has, and how long a full knob is drawn.
    corners: [(f32, f32); 5],
    corner: usize,
    unit: f32,
    /// The picture last drawn, and where the finger drawing on it was.
    area: Rect,
    pen: (f32, f32),
    /// An operator's knobs, copied.
    copied: Option<[f32; at::PER_OP]>,
    /// The operators' waves, and the knobs they were drawn with.
    waves: Option<(Vec<f32>, Vec<[f32; POINTS]>)>,
}

impl Default for Held {
    fn default() -> Self {
        Self {
            cell: (0, 1),
            corners: [(0.0, 0.0); 5],
            corner: 1,
            unit: 1.0,
            area: Rect::default(),
            pen: (0.0, 0.0),
            copied: None,
            waves: None,
        }
    }
}

/// The mark `t` is known by.
pub(super) fn mark(t: Fm) -> Option<kit::Icon> {
    match t {
        Fm::Routes => Some(kit::Icon::Route),
        Fm::Copy => Some(kit::Icon::Clone),
        Fm::Paste => Some(kit::Icon::Paste),
        Fm::Route(_) | Fm::Env | Fm::Bars => None,
    }
}

/// The operator a section of the knobs belongs to.
pub(super) fn operator(part: usize) -> Option<usize> {
    part.checked_sub(1).filter(|&o| o < OPS)
}

/// The section of the drawn wave's partials.
pub(super) const DRAWN_PART: usize = OPS + 1;

/// Knob `name` of an operator without the operator's name, which stands over its page.
pub(super) fn short(name: &str) -> String {
    let rest = name.get(5..).unwrap_or(name);
    let mut c = rest.chars();
    c.next().map_or(String::new(), |first| first.to_uppercase().chain(c).collect())
}

fn percent(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}

/// What operator `f` does to `t`, or how `t` is heard, in words. Operators are counted from 0 here and from 1 there.
fn said((t, f): (usize, usize), v: f32, way: usize) -> String {
    let (a, b) = (f + 1, t + 1);
    match (f == t, way as u8) {
        _ if f == OPS && v > 0.0 => format!("{b} is heard"),
        _ if f == OPS => format!("{b} is not heard"),
        (true, _) if v == 0.0 => format!("{b} leaves itself alone"),
        _ if v == 0.0 => format!("{a} does nothing to {b}"),
        (true, RING) => format!("{b} rings itself"),
        (_, RING) => format!("{a} rings {b}"),
        (own, way) => {
            let what = if way == 0 { "phase" } else { "speed" };
            if own { format!("{b} pushes its own {what}") } else { format!("{a} pushes the {what} of {b}") }
        }
    }
}

/// Which operators are heard, by themselves or through others.
fn used(spec: &InstrumentSpec) -> [bool; OPS] {
    let mut on: [bool; OPS] = std::array::from_fn(|o| spec.value(at::op(o, at::OUT)) > 0.0);
    for _ in 1..OPS {
        for t in (0..OPS).filter(|&t| on[t]).collect::<Vec<_>>() {
            (0..OPS).filter(|&f| spec.value(at::depth(t, f)) != 0.0).for_each(|f| on[f] = true);
        }
    }
    on
}

/// Whether `spec` is wired as `r`.
fn wired(spec: &InstrumentSpec, r: &Routing) -> bool {
    (0..OPS).all(|t| {
        (spec.value(at::op(t, at::OUT)) > 0.0) == r.heard.contains(&t)
            && (0..OPS).all(|f| (spec.value(at::depth(t, f)) != 0.0) == r.joins(t, f))
    })
}

/// Where each operator of `r` stands in its picture: across from 0 to 1, and how many steps over what is heard.
fn places(r: &Routing) -> [Option<(f32, usize)>; OPS] {
    let heights = r.heights();
    let first = |o: usize| r.links.iter().find(|l| l.1 == o && !r.heard.contains(&o)).map(|l| l.0);
    // Every operator over the first one it works on; those nothing stands over take the columns in turn.
    let mut across = [0.0f32; OPS];
    let mut columns = 0.0;
    fn stand(o: usize, first: &dyn Fn(usize) -> Option<usize>, across: &mut [f32; OPS], columns: &mut f32) {
        let over: Vec<usize> = (0..OPS).filter(|&k| first(k) == Some(o)).collect();
        for &k in &over {
            stand(k, first, across, columns);
        }
        across[o] = match over[..] {
            [] => {
                *columns += 1.0;
                *columns - 1.0
            }
            _ => over.iter().map(|&k| across[k]).sum::<f32>() / over.len() as f32,
        };
    }
    r.heard.iter().for_each(|&o| stand(o, &first, &mut across, &mut columns));
    // One that works on several stands in their middle, and what stands over it goes along.
    let mut moved = [0.0f32; OPS];
    for h in 1..OPS {
        for o in (0..OPS).filter(|&o| heights[o] == Some(h)) {
            let on: Vec<usize> = r.links.iter().filter(|l| l.1 == o).map(|l| l.0).collect();
            moved[o] = match on[..] {
                [one] => moved[one],
                _ => on.iter().map(|&t| across[t]).sum::<f32>() / on.len() as f32 - across[o],
            };
            across[o] += moved[o];
        }
    }
    std::array::from_fn(|o| heights[o].map(|h| ((across[o] + 0.5) / columns.max(1.0), h)))
}

/// Routing `r` drawn in `b`: each operator over those it works on, the heard ones filled at the foot.
fn routing(p: &mut Painter, b: Rect, r: &Routing) {
    let stand = places(r);
    let tall = stand.iter().flatten().map(|x| x.1).max().unwrap_or(0) + 1;
    let level = |h: usize| stand.iter().flatten().filter(|x| x.1 == h).count();
    let most = (0..tall).map(level).max().unwrap_or(1).max(1);
    let step = (b.h / tall as f32).min(38.0);
    let u = (step * 0.36).min(11.0).min(b.w / most as f32 * 0.4);
    let foot = b.y + (b.h + step * tall as f32) * 0.5 - step * 0.5;
    let spot = |(x, h): (f32, usize)| (b.x + x * b.w, foot - h as f32 * step);
    for &(to, from) in r.links.iter().chain(&r.back) {
        let (Some(a), Some(z)) = (stand[from], stand[to]) else { continue };
        let ((ax, ay), (zx, zy)) = (spot(a), spot(z));
        if a.1 > z.1 {
            p.line((ax, ay), (zx, zy), 1.5, kit::TEXT3);
        } else {
            // Back up to one over it, or into itself: round the side.
            let (side, up) = (ax.max(zx) + u * 1.7, if to == from { u * 0.6 } else { 0.0 });
            p.line((ax, ay + up), (side, ay + up), 1.5, kit::AUTO);
            p.line((side, ay + up), (side, zy - up), 1.5, kit::AUTO);
            p.line((side, zy - up), (zx, zy - up), 1.5, kit::AUTO);
        }
    }
    for (o, x) in stand.iter().enumerate() {
        let Some((x, y)) = x.map(spot) else { continue };
        let (hue, heard) = (look::hue(o), r.heard.contains(&o));
        let ground = if heard { hue } else { look::mix(kit::INK2, hue, 0.24) };
        p.outlined(x - u, y - u, u * 2.0, u * 2.0, kit::R1, ground, 1.0, hue);
        let ink = if heard { kit::ON_ACCENT } else { kit::TEXT };
        kit::centred(p, Rect::new(x - u, y - u, u * 2.0, u * 2.0), Style { colour: ink, ..TINY }, NUMBERS[o]);
    }
}

const NUMBERS: [&str; OPS + 1] = ["1", "2", "3", "4", "5", "6", "Out"];

/// An operator's envelope by its knobs, laid out along `r` with a full knob `unit` long: its corners, which are the
/// delay's end, the peak, the decay's end, the key's end and the release's.
fn corners(k: &dyn Fn(usize) -> f32, r: Rect, unit: f32) -> [(f32, f32); 5] {
    let y = |v: f32| r.y + r.h * (1.0 - v);
    let start = r.x + k(at::DELAY) * unit;
    let peak = start + k(at::ATTACK) * unit;
    let held = peak + k(at::DECAY) * unit;
    let off = held + HOLD * unit;
    let sustain = k(at::SUSTAIN);
    let left = sustain * (1.0 - k(at::FADE));
    [(start, y(0.0)), (peak, y(1.0)), (held, y(sustain)), (off, y(left)), (off + k(at::RELEASE) * unit, y(0.0))]
}

/// The envelope through `c`, its falls bent by `bend`.
fn envelope(p: &mut Painter, r: Rect, c: &[(f32, f32); 5], bend: f32, ink: u32, wide: f32) {
    let mut leg = |a: (f32, f32), b: (f32, f32), bend: f32| {
        let n = if bend == 0.0 { 1 } else { (((b.0 - a.0) / 4.0) as usize).clamp(1, 24) };
        let on = |k: usize| {
            let t = k as f32 / n as f32;
            (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * bent(t, bend))
        };
        (0..n).for_each(|k| p.line(on(k), on(k + 1), wide, ink));
    };
    leg((r.x, r.y + r.h), c[0], 0.0);
    leg(c[0], c[1], 0.0);
    leg(c[1], c[2], bend);
    leg(c[2], c[3], 0.5);
    leg(c[3], c[4], bend.max(0.3));
}

/// How long a full knob is drawn for the envelope `k` to fit in a width of `w`.
fn unit(k: &dyn Fn(usize) -> f32, w: f32) -> f32 {
    let long: f32 = [at::DELAY, at::ATTACK, at::DECAY, at::RELEASE].into_iter().map(k).sum();
    w / (long + HOLD).max(SPAN)
}

/// The grid's cells in `r`: how large one is, and where the one of a row and a column stands.
fn grid(r: Rect) -> (f32, f32, impl Fn(usize, usize) -> Rect) {
    let w = ((r.w - LEAD - S1) / (OPS + 1) as f32).min(CELL.0);
    let h = ((r.h - HEAD_H) / OPS as f32).min(CELL.1);
    let at = move |t: usize, f: usize| {
        let gap = if f == OPS { S1 } else { 0.0 };
        Rect::new(r.x + LEAD + f as f32 * w + gap, r.y + HEAD_H + t as f32 * h, w, h)
    };
    (w, h, at)
}

impl Create {
    /// Knob `n` of the open channel's instrument.
    fn own_knob(&self, n: usize) -> ParamId {
        ParamId::new(self.channel as u16, Slot::Source, CHANNEL_KNOB + n as u8)
    }

    fn fm_put(&mut self, n: usize, v: f32) {
        self.project.channels[self.channel].turn(n, v);
    }

    /// The grid's cell knob `id` stands in is the chosen one from now on.
    pub(super) fn fm_touched(&mut self, id: ParamId) {
        let Some(n) = id.index.checked_sub(CHANNEL_KNOB).map(usize::from) else { return };
        if id.slot != Slot::Source || self.fx.part != 0 {
            return;
        }
        if n < at::OP && n % 2 == 1 {
            self.fx.fm.cell = (n / 2 / OPS, n / 2 % OPS);
        } else if let Some(t) = (0..OPS).find(|&o| n == at::op(o, at::OUT)) {
            self.fx.fm.cell = (t, OPS);
        }
    }

    pub(super) fn fm_press(&mut self, s: &mut State, t: Fm) {
        let Some(spec) = self.project.channels[self.channel].spec().filter(|x| x.kind == Kind::Fm) else { return };
        let shown = operator(usize::from(self.fx.part));
        match t {
            Fm::Routes => self.show(Over::Routes),
            Fm::Route(_) => self.fx_press(s, Fx::Ground),
            Fm::Env => {
                let Some(o) = shown else { return };
                self.edit();
                let far = |c: &(f32, f32)| (c.0 - self.tap.0).hypot(c.1 - self.tap.1);
                let held = &mut self.fx.fm;
                let near = (0..5).min_by(|&a, &b| far(&held.corners[a]).total_cmp(&far(&held.corners[b])));
                held.corner = near.unwrap_or(1);
                let (x, y) = turns(held.corner);
                let v = |k: Option<usize>| k.map_or(0.0, |k| spec.value(at::op(o, k)));
                self.grab = Some(Grab::Pair(v(x), v(y)));
            }
            Fm::Bars => {
                self.edit();
                self.fx.fm.pen = self.tap;
                self.fm_drag(t, self.tap.0, self.tap.1);
            }
            Fm::Copy => {
                let Some(o) = shown else { return };
                self.fx.fm.copied = Some(std::array::from_fn(|k| spec.value(at::op(o, k))));
                say(s, format!("Operator {} copied: open another and paste", o + 1));
            }
            Fm::Paste => {
                let (Some(o), Some(all)) = (shown, self.fx.fm.copied) else { return };
                self.edit();
                all.into_iter().enumerate().for_each(|(k, v)| self.fm_put(at::op(o, k), v));
            }
        }
    }

    /// Routing `n` tapped, not dragged along with the others.
    pub(super) fn fm_pick(&mut self, n: u8) {
        let Some(spec) = self.project.channels[self.channel].spec().filter(|x| x.kind == Kind::Fm) else { return };
        self.edit();
        self.fm_route(&spec, &ROUTINGS[usize::from(n)]);
        self.fx.over = Over::None;
    }

    pub(super) fn fm_drag(&mut self, t: Fm, x: f32, y: f32) {
        let area = self.fx.fm.area;
        match (t, self.grab) {
            (Fm::Env, Some(Grab::Pair(u, v))) => {
                let Some(o) = operator(usize::from(self.fx.part)) else { return };
                let fine = self.fine();
                let (dx, dy) = ((x - self.tap.0) / self.fx.fm.unit * fine, (self.tap.1 - y) / area.h.max(1.0) * fine);
                let (across, up) = turns(self.fx.fm.corner);
                if let Some(k) = across {
                    self.fm_put(at::op(o, k), u + dx);
                }
                match up {
                    // The fade goes up as its corner goes down.
                    Some(at::FADE) => self.fm_put(at::op(o, at::FADE), v - dy),
                    Some(k) => self.fm_put(at::op(o, k), v + dy),
                    None => {}
                }
            }
            (Fm::Route(_), _) => self.fx_drag(Fx::Ground, x, y),
            (Fm::Bars, _) => {
                let (fx, fy) = std::mem::replace(&mut self.fx.fm.pen, (x, y));
                let bar = |x: f32| (((x - area.x) / area.w * PARTIALS as f32).max(0.0) as usize).min(PARTIALS - 1);
                let (a, b) = (bar(fx), bar(x));
                for n in a.min(b)..=a.max(b) {
                    // A fast finger skips bars: they take the line it went along.
                    let u = if a == b { 1.0 } else { (n as f32 - a as f32) / (b as f32 - a as f32) };
                    self.fm_put(at::PARTIAL + n, 1.0 - (fy + (y - fy) * u - area.y) / area.h);
                }
            }
            _ => {}
        }
    }

    /// Wires the operators as `r`: what already works on another keeps how it does and how much.
    fn fm_route(&mut self, spec: &InstrumentSpec, r: &Routing) {
        for t in 0..OPS {
            let out = at::op(t, at::OUT);
            let own = spec.value(out);
            let loud = LOUD / (r.heard.len() as f32).sqrt();
            self.fm_put(
                out,
                if !r.heard.contains(&t) {
                    0.0
                } else if own > 0.0 {
                    own
                } else {
                    loud
                },
            );
            for f in 0..OPS {
                let depth = at::depth(t, f);
                let own = spec.value(depth);
                self.fm_put(
                    depth,
                    if !r.joins(t, f) {
                        0.0
                    } else if own != 0.0 {
                        own
                    } else {
                        PUSH
                    },
                );
            }
        }
    }

    /// Every routing as a tile with its picture.
    pub(super) fn fm_routes(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec) {
        hit(s, r, Target::Create(Cr::Fx(Fx::Ground)));
        let cols = ((r.w / 116.0) as usize).clamp(1, ROUTINGS.len());
        let rows = ROUTINGS.len().div_ceil(cols);
        let (w, h) = (r.w / cols as f32, (r.h / rows as f32).clamp(128.0, 190.0));
        self.fx.scroll_to((rows as f32 * h - r.h).max(0.0));
        for (n, route) in ROUTINGS.iter().enumerate() {
            let y = r.y + (n / cols) as f32 * h - self.fx.scrolled_by();
            if y < r.y - 0.5 || y + h > r.y + r.h + 0.5 {
                continue;
            }
            let b = Rect::new(r.x + (n % cols) as f32 * w, y, w - S1, h - S1);
            let t = Target::Create(Cr::Fx(Fx::Fm(Fm::Route(n as u8))));
            let look = if wired(spec, route) { kit::Look::On(kit::SUGAR) } else { kit::Look::Plain };
            let (b, ink) = kit::face(p, s, b, look, t);
            let name = Rect::new(b.x, b.y + b.h - 20.0, b.w, 16.0);
            kit::centred(p, name, Style { colour: ink, ..kit::CAPTION }, route.name);
            routing(p, Rect::new(b.x + S2, b.y + S2, b.w - S2 * 2.0, b.h - 20.0 - S3), route);
            hit(s, b, t);
        }
    }

    /// Whether the grid stands beside the section's buttons, `body` under them being too low for it.
    pub(super) fn fm_raised(&self, body: Rect) -> bool {
        let page = self.fx.knobs && self.fx.part == 0 && self.fx.over == Over::None;
        let low = body.h - S1 < HEAD_H + OPS as f32 * TOUCH && body.w > body.h * 2.0;
        page && low && self.project.channels[self.channel].spec().is_some_and(|x| x.kind == Kind::Fm)
    }

    /// The first page: the grid of what works on what, and the chosen cell beside it, or under it on a phone held
    /// upright; where there is room, the operators themselves too.
    pub(super) fn fm_matrix(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, raised: bool) {
        let tint = look::hue(self.channel);
        let up = if raised { RAISE } else { 0.0 };
        let least = LEAD + S1 + (OPS + 1) as f32 * TOUCH;
        let tall = HEAD_H + OPS as f32 * CELL.1;
        let (cells, aside) = if r.w >= least + S3 + ASIDE {
            let w = (r.w * 0.36).clamp(ASIDE, 460.0);
            (Rect::new(r.x, r.y - up, r.w - w - S3, (r.h + up).min(tall)), Rect::new(r.x + r.w - w, r.y, w, r.h))
        } else {
            let h = HEAD_H + OPS as f32 * TOUCH;
            (Rect::new(r.x, r.y, r.w, h), Rect::new(r.x, r.y + h + S2, r.w, r.h - h - S2))
        };
        self.fm_cells(p, s, cells, spec);
        let low = cells.y + cells.h + S3;
        if aside.x > cells.x && r.y + r.h - low >= 110.0 {
            let (w, _, _) = grid(cells);
            let wide = LEAD + S1 + w * (OPS + 1) as f32;
            self.fm_cards(p, s, Rect::new(r.x, low, wide, (r.y + r.h - low).min(330.0)), spec);
        }
        self.cell_said(p, s, aside, spec, tint);
    }

    fn fm_cells(&self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec) {
        let (_, _, cell) = grid(r);
        for (n, name) in NUMBERS.iter().enumerate() {
            let c = cell(0, n);
            let ink = if n < OPS { look::hue(n) } else { kit::TEXT2 };
            kit::centred(p, Rect::new(c.x, r.y, c.w, HEAD_H), Style { colour: ink, ..kit::CAPTION }, name);
        }
        for t in 0..OPS {
            let c = cell(t, 0);
            let label = Rect::new(r.x, c.y, LEAD, c.h);
            kit::centred(p, label, Style { colour: look::hue(t), ..kit::LABEL }, NUMBERS[t]);
            for f in 0..=OPS {
                let c = cell(t, f);
                let n = if f == OPS { at::op(t, at::OUT) } else { at::depth(t, f) };
                let (v, id) = (spec.value(n), self.own_knob(n));
                let target = Target::Create(Cr::Turn(id));
                let push = kit::lift(s, target);
                let b = Rect::new(c.x + 1.5, c.y + 1.5, c.w - 3.0, c.h - 3.0);
                // Itself is a darker cell, so the eye finds the diagonal.
                let rest = if f == t { kit::INK2 } else { kit::INK3 };
                p.rect(b.x, b.y, b.w, b.h, kit::R1, look::mix(rest, kit::INK4, push));
                let hue = look::hue(if f == OPS { t } else { f });
                if v != 0.0 {
                    // From the foot for a push, from the top for one the other way.
                    let h = (b.h * v.abs()).max(3.0);
                    let y = if v > 0.0 { b.y + b.h - h } else { b.y };
                    p.rect(b.x, y, b.w, h, kit::R1, look::mix(kit::INK2, hue, 0.42));
                    let under = if f == OPS {
                        format!("\u{d7}{}", spec.text(at::op(t, at::RATIO), spec.value(at::op(t, at::RATIO))))
                    } else {
                        WAYS[(spec.value(at::way(t, f)).round() as usize).min(2)].into()
                    };
                    let mid = b.y + b.h * 0.5;
                    let number = Style { colour: kit::TEXT, ..kit::LABEL };
                    kit::centred(p, Rect::new(b.x, mid - 15.0, b.w, 16.0), number, &percent(v));
                    let small = Style { colour: kit::TEXT, ..TINY };
                    kit::centred(p, Rect::new(b.x, mid + 2.0, b.w, 12.0), small, &under);
                } else {
                    p.rect(b.x + b.w * 0.5 - 1.5, b.y + b.h * 0.5 - 1.5, 3.0, 3.0, 1.5, kit::TEXT3);
                }
                if self.fx.fm.cell == (t, f) {
                    p.outlined(b.x, b.y, b.w, b.h, kit::R1, 0, 1.5, look::HEAD);
                }
                hit(s, c, target);
            }
        }
    }

    /// The chosen cell in words, how it works, the pitch of what works, its knobs, and the note it all makes.
    fn cell_said(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, tint: u32) {
        let (t, f) = self.fx.fm.cell;
        let heard = f == OPS;
        let main = if heard { at::op(t, at::OUT) } else { at::depth(t, f) };
        let way = if heard { 0 } else { spec.value(at::way(t, f)).round() as usize };
        let from = if heard { t } else { f };
        let mut y = r.y;
        let names = 108.0;
        p.text_in(r.x, y + 28.0, r.w - names - S2, kit::BODY, &said((t, f), spec.value(main), way));
        let routes = Rect::new(r.x + r.w - names, y, names, TOUCH);
        chip(p, s, routes, "Routings", false, Cr::Fx(Fx::Fm(Fm::Routes)));
        y += TOUCH + S1;
        let bar = |y: f32| Rect::new(r.x, y, r.w, TOUCH);
        if heard {
            self.fm_steps(p, s, bar(y), spec, at::op(t, at::WAVE));
        } else {
            let id = self.own_knob(at::way(t, f));
            let choose = |n: usize| Target::Create(Cr::Fx(Fx::Choose(id, n as u8)));
            kit::tabs(p, s, bar(y), &WAYS, (way, way as f32), choose);
        }
        y += TOUCH + S1;
        self.fm_steps(p, s, bar(y), spec, at::op(from, at::RATIO));
        y += TOUCH + S2;
        let left = r.y + r.h - y;
        let h = if left >= 220.0 { 104.0 } else { left.min(132.0) };
        let hue = look::hue(from);
        let dials = [main, at::op(from, at::DECAY), at::op(from, at::SUSTAIN), at::BRIGHT];
        let w = r.w / dials.len() as f32;
        for (k, &n) in dials.iter().enumerate() {
            let (d, v) = (spec.descs()[n], spec.value(n));
            let own;
            let name = if n == main {
                "Amount"
            } else if n < at::PARTIAL {
                own = short(d.name);
                &own
            } else {
                d.name
            };
            let text = spec.text(n, v);
            let ink = if n < at::PARTIAL { hue } else { tint };
            let at = self.project.learned(self.own_knob(n)).unwrap_or_default();
            let knob = Dial { name, text: &text, at, tint: ink, centred: d.min < 0.0 };
            dial(p, s, Rect::new(r.x + k as f32 * w + 2.0, y, w - S1, h), r, &knob, self.own_knob(n));
        }
        y += h + S2;
        if r.y + r.h - y >= 90.0 {
            self.note_heard(p, s, Rect::new(r.x, y, r.w, (r.y + r.h - y).min(440.0)), spec, tint);
        }
    }

    /// Stepped knob `n` in a row, named over its place.
    fn fm_steps(&self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, n: usize) {
        let (Some(names), id) = (spec.choices(n), self.own_knob(n)) else { return };
        let on = (spec.value(n).round().max(0.0) as usize).min(names.len() - 1);
        let open = Cr::Fx(Fx::Places(id));
        self.steps(p, s, r, (spec.descs()[n].name, true), names, on, open, |v| Cr::Fx(Fx::Choose(id, v)));
    }

    /// The operators' waves with the knobs as they stand.
    fn op_waves(&mut self, spec: &InstrumentSpec) -> &[[f32; POINTS]] {
        let now: [f32; at::COUNT] = std::array::from_fn(|n| spec.value(n));
        let held = &mut self.fx.fm.waves;
        if held.as_ref().is_none_or(|h| h.0[..] != now[..]) {
            let one = |o: usize| {
                let mut y = [0.0; POINTS];
                turn_of(&now, o, &mut y);
                y
            };
            *held = Some((now.to_vec(), (0..OPS).map(one).collect()));
        }
        held.as_ref().map_or(&[], |h| &h.1)
    }

    /// The operators side by side, each with its wave and its envelope; a tap opens one.
    fn fm_cards(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec) {
        let on = used(spec);
        let w = r.w / OPS as f32;
        for (o, &on) in on.iter().enumerate() {
            let t = Target::Create(Cr::Fx(Fx::Part(1 + o as u8)));
            let c = Rect::new(r.x + o as f32 * w, r.y, w - S1, r.h);
            let (b, _) = kit::face(p, s, c, kit::Look::Plain, t);
            let hue = if on { look::hue(o) } else { kit::TEXT3 };
            p.text(b.x + S2, b.y + 18.0, Style { colour: hue, ..kit::LABEL }, NUMBERS[o]);
            let wave = spec.value(at::op(o, at::WAVE));
            let word = if on { spec.text(at::op(o, at::WAVE), wave) } else { "Unused".into() };
            p.text_in(b.x + S2 + 14.0, b.y + 18.0, b.w - S2 * 2.0 - 14.0, SMALL, &word);
            let half = (b.h - 26.0 - S2 * 2.0) * 0.5;
            let top = Rect::new(b.x + S2, b.y + 26.0, b.w - S2 * 2.0, half);
            op_wave(p, top, &self.op_waves(spec)[o], hue);
            let low = Rect { y: top.y + half + S2, ..top };
            let k = |k: usize| spec.value(at::op(o, k));
            envelope(p, low, &corners(&k, low, unit(&k, low.w)), k(at::BEND), hue, 1.5);
            hit(s, c, t);
        }
    }

    /// Operator `o`'s picture: its envelope to drag by the corners, one turn of its wave, and its knobs copied.
    pub(super) fn op_picture(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, o: usize) {
        let hue = look::hue(o);
        let (env, side) = if r.w > r.h * 1.8 {
            let w = (r.w * 0.64).floor();
            (Rect::new(r.x, r.y, w, r.h), Rect::new(r.x + w + S2, r.y, r.w - w - S2, r.h))
        } else {
            let h = ((r.h - TOUCH - S2 * 2.0) * 0.62).floor();
            (Rect::new(r.x, r.y, r.w, h), Rect::new(r.x, r.y + h + S2, r.w, r.h - h - S2))
        };
        kit::well(p, env);
        let g = Rect::new(env.x + S3, env.y + 26.0, env.w - S3 * 2.0, env.h - 26.0 - S3);
        let k = |k: usize| spec.value(at::op(o, k));
        // While a corner is dragged the scale stays, or it would run from under the finger.
        let dragged = matches!(self.grab, Some(Grab::Pair(..)));
        let unit = if dragged { self.fx.fm.unit } else { unit(&k, g.w) };
        for other in (0..OPS).filter(|&x| x != o && used(spec)[x]) {
            let k = |k: usize| spec.value(at::op(other, k));
            envelope(p, g, &corners(&k, g, unit), k(at::BEND), fade(look::hue(other), 0x50), 1.0);
        }
        let c = corners(&k, g, unit);
        envelope(p, g, &c, k(at::BEND), hue, 2.0);
        let held = &mut self.fx.fm;
        (held.corners, held.unit, held.area) = (c, unit, g);
        for (n, &(x, y)) in c.iter().enumerate() {
            let edge = if dragged && n == held.corner { look::HEAD } else { hue };
            p.outlined(x - 5.0, y - 5.0, 10.0, 10.0, 5.0, kit::INK1, 2.0, edge);
        }
        let words = match turns(held.corner) {
            (Some(a), Some(b)) => vec![a, b],
            (a, b) => a.into_iter().chain(b).collect(),
        };
        let mut x = env.x + S3;
        for n in words {
            let i = at::op(o, n);
            let word = format!("{} {}", short(spec.descs()[i].name), spec.text(i, spec.value(i)));
            x += p.text_in(x, env.y + 17.0, env.x + env.w - x, kit::CAPTION, &word) + S3;
        }
        hit(s, env, Target::Create(Cr::Fx(Fx::Fm(Fm::Env))));
        let wave = Rect::new(side.x, side.y, side.w, side.h - TOUCH - S2);
        kit::well(p, wave);
        op_wave(
            p,
            Rect::new(wave.x + S2, wave.y + S2, wave.w - S2 * 2.0, wave.h - S2 * 2.0),
            &self.op_waves(spec)[o],
            hue,
        );
        let w = ((side.w - S1) * 0.5).min(140.0);
        let b = Rect::new(side.x, side.y + side.h - TOUCH, w, TOUCH);
        chip(p, s, b, "Copy", false, Cr::Fx(Fx::Fm(Fm::Copy)));
        if self.fx.fm.copied.is_some() {
            chip(p, s, Rect { x: b.x + w + S1, ..b }, "Paste", false, Cr::Fx(Fx::Fm(Fm::Paste)));
        }
    }

    /// The drawn wave's partials as bars under the finger, and what they add up to; one operator that plays it.
    pub(super) fn drawn_picture(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, tint: u32) {
        let player = (0..OPS).find(|&o| spec.value(at::op(o, at::WAVE)).round() as usize == DRAWN);
        let foot = if player.is_none() { TOUCH + S2 } else { 0.0 };
        let wide = r.w > r.h * 1.8;
        let room = Rect::new(r.x, r.y, r.w, r.h - foot);
        let (bars, wave) = if wide {
            let w = (room.w * 0.64).floor();
            (Rect::new(room.x, room.y, w, room.h), Rect::new(room.x + w + S2, room.y, room.w - w - S2, room.h))
        } else {
            let h = (room.h * 0.6).floor();
            (Rect::new(room.x, room.y, room.w, h), Rect::new(room.x, room.y + h + S2, room.w, room.h - h - S2))
        };
        kit::well(p, bars);
        kit::well(p, wave);
        let g = Rect::new(bars.x + S2, bars.y + S2, bars.w - S2 * 2.0, bars.h - S2 * 2.0 - 12.0);
        let w = g.w / PARTIALS as f32;
        for n in 0..PARTIALS {
            let v = spec.value(at::PARTIAL + n);
            let b = Rect::new(g.x + n as f32 * w + 1.0, g.y, w - 2.0, g.h);
            p.rect(b.x, b.y, b.w, b.h, kit::R1, kit::INK2);
            p.rect(b.x, b.y + b.h * (1.0 - v), b.w, b.h * v, kit::R1, tint);
            if n == 0 || n % 4 == 3 {
                kit::centred(p, Rect::new(b.x - 4.0, g.y + g.h, b.w + 8.0, 13.0), TINY, &(n + 1).to_string());
            }
        }
        self.fx.fm.area = g;
        hit(s, bars, Target::Create(Cr::Fx(Fx::Fm(Fm::Bars))));
        // As the operator that plays it has it, or as it is by itself.
        let mut turn = [0.0; POINTS];
        let mut knobs: [f32; at::COUNT] = std::array::from_fn(|n| spec.value(n));
        if player.is_none() {
            knobs[at::op(0, at::WAVE)] = DRAWN as f32;
        }
        turn_of(&knobs, player.unwrap_or(0), &mut turn);
        op_wave(p, Rect::new(wave.x + S2, wave.y + S2, wave.w - S2 * 2.0, wave.h - S2 * 2.0), &turn, tint);
        if player.is_none() {
            let b = Rect::new(r.x, r.y + r.h - TOUCH, r.w.min(240.0), TOUCH);
            let id = self.own_knob(at::op(0, at::WAVE));
            chip(p, s, b, "Play it with operator 1", false, Cr::Fx(Fx::Choose(id, DRAWN as u8)));
        }
    }
}

/// The knobs a corner of the envelope turns: across, and up.
fn turns(corner: usize) -> (Option<usize>, Option<usize>) {
    match corner {
        0 => (Some(at::DELAY), None),
        1 => (Some(at::ATTACK), None),
        2 => (Some(at::DECAY), Some(at::SUSTAIN)),
        3 => (None, Some(at::FADE)),
        _ => (Some(at::RELEASE), None),
    }
}

/// One turn of a wave about the middle of `r`.
fn op_wave(p: &mut Painter, r: Rect, y: &[f32; POINTS], ink: u32) {
    let mid = r.y + r.h * 0.5;
    p.rect(r.x, mid, r.w, 1.0, 0.0, kit::LINE);
    trace(p, r, POINTS, |k| mid - y[k % POINTS].clamp(-1.0, 1.0) * r.h * 0.48, ink, 0.0, 0);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, shot, tap};
    use super::*;
    use crate::create::Sound;
    use crate::state::View;

    const SIZES: [(f32, f32); 3] = [(890.0, 411.0), (412.0, 915.0), (1920.0, 1080.0)];

    fn open(part: usize) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Studio(InstrumentSpec::new(Kind::Fm)));
        (s.create.fx.knobs, s.create.fx.part) = (true, part as u8);
        s
    }

    fn spec(s: &State) -> InstrumentSpec {
        s.create.project.channels[s.create.channel].spec().unwrap()
    }

    fn drag(s: &mut State, t: Cr, from: (f32, f32), to: (f32, f32)) {
        s.create_press(t, from);
        s.create_drag(t, to.0, to.1);
        s.create_release(t, to);
    }

    #[test]
    fn a_cell_dragged_up_lets_one_operator_work_on_another_and_says_so() {
        for (w, h) in SIZES {
            let mut s = open(0);
            paint_at(&mut s, w, h);
            let id = s.create.own_knob(at::depth(3, 4));
            let r = s.rect_of(Target::Create(Cr::Turn(id))).expect("every cell is on the screen");
            let from = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            drag(&mut s, Cr::Turn(id), from, (from.0, from.1 - 60.0));
            let v = spec(&s).value(at::depth(3, 4));
            assert!(v > 0.2, "{w}: {v}");
            assert_eq!(s.create.fx.fm.cell, (3, 4));
            assert_eq!(said((3, 4), v, 0), "5 pushes the phase of 4");
            paint_at(&mut s, w, h);
            let way = s.create.own_knob(at::way(3, 4));
            tap(&mut s, Cr::Fx(Fx::Choose(way, RING)));
            assert_eq!(spec(&s).value(at::way(3, 4)), f32::from(RING));
            s.create_reset(Cr::Turn(id));
            assert_eq!(spec(&s).value(at::depth(3, 4)), 0.0);
        }
    }

    #[test]
    fn nothing_on_the_pages_covers_anything_else_or_is_too_small_for_a_finger() {
        for (w, h) in SIZES {
            for part in 0..=DRAWN_PART {
                let mut s = open(part);
                s.create.fx.fm.copied = Some([0.0; at::PER_OP]);
                paint_at(&mut s, w, h);
                let own = |t: &Target| {
                    matches!(t, Target::Create(Cr::Turn(_) | Cr::Fx(_))) && *t != Target::Create(Cr::Fx(Fx::Ground))
                };
                let hits: Vec<_> = s.hits.iter().filter(|x| own(&x.target)).map(|x| (x.rect, x.target)).collect();
                for (n, (a, t)) in hits.iter().enumerate() {
                    assert!(a.w >= TOUCH - 0.5 && a.h >= TOUCH - 0.5, "{part} at {w}: {t:?} {a:?}");
                    assert!(a.x >= 0.0 && a.x + a.w <= w + 0.5 && a.y + a.h <= h + 0.5, "{part} at {w}: {t:?} {a:?}");
                    for (b, u) in &hits[..n] {
                        let over = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                        let down = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                        assert!(over < 1.0 || down < 1.0, "{part} at {w}: {t:?} {a:?} over {u:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_routing_wires_the_operators_and_keeps_what_was_set() {
        let mut s = open(0);
        let c = s.create.channel;
        s.create.project.channels[c].turn(at::depth(0, 1), -0.7);
        for (n, r) in ROUTINGS.iter().enumerate() {
            paint_at(&mut s, 890.0, 411.0);
            tap(&mut s, Cr::Fx(Fx::Fm(Fm::Routes)));
            paint_at(&mut s, 890.0, 411.0);
            // Dragged along until it is on the screen, which picks none.
            for _ in 0..ROUTINGS.len() {
                if s.rect_of(Target::Create(Cr::Fx(Fx::Fm(Fm::Route(n as u8))))).is_some() {
                    break;
                }
                let on = (0..n).rev().find_map(|n| {
                    let t = Cr::Fx(Fx::Fm(Fm::Route(n as u8)));
                    s.rect_of(Target::Create(t)).map(|r| (t, (r.x + 20.0, r.y + 20.0)))
                });
                let (t, from) = on.expect("one before it");
                drag(&mut s, t, from, (from.0, from.1 - 90.0));
                assert_eq!(s.create.fx.over, Over::Routes);
                paint_at(&mut s, 890.0, 411.0);
            }
            tap(&mut s, Cr::Fx(Fx::Fm(Fm::Route(n as u8))));
            assert_eq!(s.create.fx.over, Over::None);
            let now = spec(&s);
            assert!(wired(&now, r), "{}", r.name);
            assert_eq!(ROUTINGS.iter().filter(|x| wired(&now, x)).count(), 1);
            if n < 3 {
                assert_eq!(now.value(at::depth(0, 1)), -0.7, "{}", r.name);
            }
        }
    }

    #[test]
    fn every_routing_is_drawn_with_no_operator_on_another() {
        for r in &ROUTINGS {
            let spots: Vec<_> = places(r).into_iter().flatten().collect();
            for (n, a) in spots.iter().enumerate() {
                assert!((0.0..=1.0).contains(&a.0), "{}", r.name);
                assert!(spots[..n].iter().all(|b| b.1 != a.1 || (a.0 - b.0).abs() > 0.1), "{} {spots:?}", r.name);
            }
        }
    }

    #[test]
    fn the_corners_of_an_envelope_are_dragged() {
        for (w, h) in SIZES {
            for (corner, knob, by) in [
                (0, at::DELAY, (30.0, 0.0)),
                (1, at::ATTACK, (30.0, 0.0)),
                (2, at::DECAY, (30.0, 0.0)),
                (2, at::SUSTAIN, (0.0, -20.0)),
                (3, at::FADE, (0.0, 20.0)),
                (4, at::RELEASE, (30.0, 0.0)),
            ] {
                let mut s = open(2);
                paint_at(&mut s, w, h);
                let before = spec(&s).value(at::op(1, knob));
                let from = s.create.fx.fm.corners[corner];
                drag(&mut s, Cr::Fx(Fx::Fm(Fm::Env)), from, (from.0 + by.0, from.1 + by.1));
                let after = spec(&s).value(at::op(1, knob));
                assert!(after > before + 0.03, "corner {corner} at {w}: {before} {after}");
            }
        }
    }

    #[test]
    fn partials_are_drawn_by_a_fast_finger_and_given_to_an_operator() {
        let mut s = open(DRAWN_PART);
        paint_at(&mut s, 890.0, 411.0);
        let g = s.create.fx.fm.area;
        drag(&mut s, Cr::Fx(Fx::Fm(Fm::Bars)), (g.x + 2.0, g.y), (g.x + g.w - 2.0, g.y + g.h));
        let bars: Vec<f32> = (0..PARTIALS).map(|n| spec(&s).value(at::PARTIAL + n)).collect();
        assert!(bars[0] == 1.0 && bars[15] == 0.0 && bars.windows(2).all(|w| w[1] < w[0]), "{bars:?}");
        paint_at(&mut s, 890.0, 411.0);
        let id = s.create.own_knob(at::op(0, at::WAVE));
        tap(&mut s, Cr::Fx(Fx::Choose(id, DRAWN as u8)));
        assert_eq!(spec(&s).value(at::op(0, at::WAVE)) as usize, DRAWN);
    }

    #[test]
    fn an_operator_is_copied_onto_another() {
        let mut s = open(2);
        let c = s.create.channel;
        s.create.project.channels[c].turn(at::op(1, at::FOLD), 0.6);
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Fx(Fx::Fm(Fm::Copy)));
        s.create.fx.part = 5;
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Fx(Fx::Fm(Fm::Paste)));
        let now = spec(&s);
        assert!((0..at::PER_OP).all(|k| now.value(at::op(4, k)) == now.value(at::op(1, k))));
        assert_eq!(now.value(at::op(4, at::FOLD)), 0.6);
    }

    /// The pages as pictures on a phone and a desktop, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn fm_shots() {
        let Ok(out) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&out).unwrap();
        for (tag, w, h, scale) in
            [("phone", 2316u32, 1080u32, 2.6f32), ("tall", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)]
        {
            for (page, part) in [("matrix", 0), ("routings", 0), ("operator", 2), ("drawn", DRAWN_PART)] {
                let mut s = open(part);
                let c = s.create.channel;
                let two = spec(&s);
                s.create.fm_route(&two, &ROUTINGS[8]);
                for (n, v) in [
                    (at::way(0, 3), 1.0),
                    (at::depth(0, 3), -0.6),
                    (at::way(3, 5), 2.0),
                    (at::depth(5, 5), 0.2),
                    (at::op(1, at::RATIO), 13.0),
                    (at::op(2, at::WAVE), 4.0),
                    (at::op(1, at::LEAN), 0.4),
                    (at::PARTIAL + 2, 0.6),
                    (at::PARTIAL + 4, 0.3),
                    (at::PARTIAL + 9, 0.5),
                ] {
                    s.create.project.channels[c].turn(n, v);
                }
                if page == "routings" {
                    s.create.fx.over = Over::Routes;
                }
                s.create.fx.fm.copied = Some([0.0; at::PER_OP]);
                paint_at(&mut s, w as f32 / scale, h as f32 / scale);
                std::thread::sleep(std::time::Duration::from_millis(1500));
                shot(&mut s, (w, h, scale), &format!("{out}/{tag}-fm-{page}.ppm"));
            }
        }
    }
}
