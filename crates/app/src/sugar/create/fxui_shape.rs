//! Parts of an instrument that are easier to shape by hand than by knobs: an envelope, dragged by its corners, and
//! the matrix of operators that push one another, with the classic layouts as small drawings to choose from.

use djsugar_studio::instrument::six::{self, LAYOUTS, patch::Layout};
use djsugar_studio::instrument::{InstrumentSpec, Kind, deep, grains, knobs::Shown, partials};
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::{Fx, Over};
use super::kit::{self, S1, S2, S3};
use super::{Cr, Create, Grab, SMALL, TEXT, TOUCH, chip, fade, hit};
use crate::create::knobs::CHANNEL_KNOB;
use crate::create::{Sound, look};
use crate::state::{State, Target};

/// The share of an envelope's picture its held level takes, where the key may be down for any time.
const HELD: f32 = 0.14;
/// The least a drawing of a layout takes, with its number under it.
const TILE: f32 = 92.0;
/// A place in [`Fx::Env`] for a corner that only moves across.
const NONE: u8 = u8::MAX;

/// The knobs of an envelope by what they do: times along it, levels up it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Envelope {
    delay: Option<usize>,
    attack: Option<usize>,
    hold: Option<usize>,
    decay: Option<usize>,
    broken: Option<usize>,
    fall: Option<usize>,
    sustain: Option<usize>,
    release: Option<usize>,
}

impl Envelope {
    /// The envelope among the `count` knobs of `spec` from `first`, if they have one worth a picture: a way up, a way
    /// down and a level or an end.
    pub fn of(spec: &InstrumentSpec, first: usize, count: usize) -> Option<Self> {
        let descs = spec.descs();
        let find = |word: &str, time: bool| {
            let fits = |i: &usize| {
                let is_time = matches!(spec.shown(*i), Shown::Time | Shown::Milliseconds);
                is_time == time && descs[*i].name.to_lowercase().split(' ').any(|w| w == word)
            };
            // "Decay" is the volume's where "Filter decay" stands beside it.
            (first..(first + count).min(descs.len())).filter(fits).min_by_key(|i| descs[*i].name.len())
        };
        let e = Self {
            delay: find("delay", true),
            attack: find("attack", true),
            hold: find("hold", true),
            decay: find("decay", true),
            broken: find("break", false),
            fall: find("fall", true),
            sustain: find("sustain", false),
            release: find("release", true),
        };
        (e.attack.is_some() && e.decay.is_some() && (e.sustain.is_some() || e.release.is_some())).then_some(e)
    }

    /// Its times in order, each with the level it ends at.
    fn corners(&self) -> [(Option<usize>, End); 6] {
        [
            (self.delay, End::Floor),
            (self.attack, End::Top),
            (self.hold, End::Top),
            (self.decay, self.broken.or(self.sustain).map_or(End::Floor, End::Knob)),
            (self.fall, self.sustain.map_or(End::Floor, End::Knob)),
            (self.release, End::Floor),
        ]
    }
}

/// The level a stage of an envelope ends at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Floor,
    Top,
    /// Where this knob stands.
    Knob(usize),
}

/// A square of knobs that say how far the one across pushes the one down: the first of them, how many a side, and
/// what they are called.
struct Matrix {
    first: usize,
    side: usize,
    names: &'static [&'static str],
}

/// The matrix that the knobs from `first` of `kind` are, if they are one.
fn matrix(kind: &Kind, first: usize) -> Option<Matrix> {
    match kind {
        Kind::Six if first == six::at::PUSH => {
            Some(Matrix { first, side: six::patch::OPS, names: &["1", "2", "3", "4", "5", "6"] })
        }
        Kind::Deep { .. } if first == deep::at::FM => {
            Some(Matrix { first, side: deep::patch::OSCS, names: &["A", "B", "C", "D"] })
        }
        _ => None,
    }
}

/// Whether the matrix and the heard operators of `p` are those of `l`, however far each pushes.
fn laid(p: &[f32], l: &Layout) -> bool {
    use six::{at, patch::OPS};
    let pushes = |to: usize, from: usize| {
        let pair = (from as u8 + 1, to as u8 + 1);
        l.pushes.contains(&pair) || l.back == pair
    };
    (0..OPS).all(|to| {
        // A layout's feedback may stand at nothing.
        let same = |from: usize| {
            let on = p[at::push(to, from)] != 0.0;
            on == pushes(to, from) || (!on && l.back == (from as u8 + 1, to as u8 + 1))
        };
        (0..OPS).all(same) && (p[at::op(to, at::OUT)] > 0.0) == (l.heard >> to & 1 == 1)
    })
}

/// Where each operator of `l` stands in its drawing: across, in columns from 0, and how many pushes above the heard
/// ones; and how many columns there are.
fn places(l: &Layout) -> ([(f32, u8); six::patch::OPS], f32) {
    const OPS: usize = six::patch::OPS;
    let targets = |o: usize| l.pushes.iter().filter(move |p| usize::from(p.0) == o + 1).map(|p| usize::from(p.1) - 1);
    let mut at = [(0.0f32, 0u8); OPS];
    // Six passes reach the top of the tallest stack.
    for _ in 0..OPS {
        for o in 0..OPS {
            at[o].1 = targets(o).map(|t| at[t].1 + 1).max().unwrap_or(0);
        }
    }
    // One that pushes a single other stands over it, and stacks side by side; one that pushes several, amid them.
    fn stand(o: usize, l: &Layout, at: &mut [(f32, u8); OPS], next: &mut f32) {
        let single = |f: usize| l.pushes.iter().filter(|p| usize::from(p.0) == f + 1).count() == 1;
        let (mut sum, mut n) = (0.0, 0.0);
        for f in l.pushes.iter().filter(|p| usize::from(p.1) == o + 1).map(|p| usize::from(p.0) - 1) {
            if single(f) {
                stand(f, l, at, next);
                (sum, n) = (sum + at[f].0, n + 1.0);
            }
        }
        at[o].0 = if n > 0.0 { sum / n } else { std::mem::replace(next, *next + 1.0) };
    }
    let mut next = 0.0;
    (0..OPS).filter(|o| l.heard >> o & 1 == 1).for_each(|o| stand(o, l, &mut at, &mut next));
    for o in 0..OPS {
        let n = targets(o).count();
        if n > 1 {
            at[o].0 = targets(o).map(|t| at[t].0).sum::<f32>() / n as f32;
        }
    }
    (at, next)
}

/// Layout `l` drawn in `r`: the heard operators along the bottom, those that push them above.
fn drawing(p: &mut Painter, r: Rect, l: &Layout, tint: u32) {
    let (at, wide) = places(l);
    let tall = at.iter().map(|a| a.1).max().unwrap_or(0);
    let (dx, dy) = ((r.w / wide).min(24.0), (r.h / f32::from(tall + 1)).min(26.0));
    let left = r.x + (r.w - dx * (wide - 1.0)) * 0.5;
    let low = r.y + (r.h + dy * f32::from(tall)) * 0.5;
    let spot = |o: u8| {
        let (x, up) = at[usize::from(o) - 1];
        (left + x * dx, low - f32::from(up) * dy)
    };
    for &(from, to) in l.pushes {
        p.line(spot(from), spot(to), 1.5, kit::TEXT3);
    }
    // Fed back: a tick beside it, from the one that feeds to the one that is fed.
    let ((x0, y0), (x1, y1)) = (spot(l.back.0), spot(l.back.1));
    let side = x0.max(x1) + 7.0;
    p.line((x0, y0 + 3.0), (side, y0 + 3.0), 1.5, kit::AUTO);
    p.line((side, y0 + 3.0), (side, y1 - 3.0), 1.5, kit::AUTO);
    p.line((side, y1 - 3.0), (x1, y1 - 3.0), 1.5, kit::AUTO);
    for o in 1..=six::patch::OPS as u8 {
        let ((x, y), heard) = (spot(o), l.heard >> (o - 1) & 1 == 1);
        let ink = if heard { tint } else { kit::TEXT2 };
        p.rect(x - 4.0, y - 4.0, 8.0, 8.0, 2.0, ink);
    }
}

impl Create {
    fn source_knob(&self, n: usize) -> Option<ParamId> {
        let index = CHANNEL_KNOB.checked_add(u8::try_from(n).ok()?)?;
        Some(ParamId::new(self.channel as u16, Slot::Source, index))
    }

    /// Whether the knobs from `first` of the open instrument are shown as a matrix.
    pub(super) fn has_matrix(spec: &InstrumentSpec, first: usize) -> bool {
        matrix(&spec.kind, first).is_some()
    }

    /// The matrix from knob `first` of `spec` in `r`: the operators that push across, the pushed ones down, each
    /// square a knob; as many rows as a finger has room for, the rest a page on.
    pub(super) fn matrix_board(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        spec: &InstrumentSpec,
        first: usize,
        tint: u32,
    ) {
        let Some(m) = matrix(&spec.kind, first) else { return };
        const HEAD: f32 = 20.0;
        let layouts = spec.kind == Kind::Six;
        let fits = |bar: f32| (((r.h - bar - HEAD) / (TOUCH + S1)).floor() as usize).clamp(1, m.side);
        let bar = if layouts || fits(0.0) < m.side { TOUCH + S1 } else { 0.0 };
        const SIDE: f32 = 28.0;
        // Where a phone is held upright, half of those that push at a time.
        let cols = if (r.w - SIDE) / m.side as f32 >= TOUCH { m.side } else { m.side.div_ceil(2) };
        let bar = if cols < m.side { TOUCH + S1 } else { bar };
        let rows = fits(bar);
        let beside = m.side.div_ceil(cols);
        let pages = m.side.div_ceil(rows) * beside;
        let page = usize::from(self.fx.page) % pages;
        let (left, down) = (page % beside * cols, page / beside * rows);
        let mut x = r.x;
        if layouts {
            x = chip(p, s, Rect::new(x, r.y, 104.0, TOUCH), "Layouts", false, Cr::Fx(Fx::Layouts)) + S2;
        }
        if pages > 1 {
            let label = format!("{}/{pages}", page + 1);
            x = chip(p, s, Rect::new(x, r.y, 84.0, TOUCH), &label, false, Cr::Fx(Fx::Page)) + S2;
        }
        if bar > 0.0 {
            let hint = "Each square: how far the one above pushes the one at its left";
            p.text_in(x, r.y + TOUCH * 0.5 + 4.0, r.x + r.w - x, SMALL, hint);
        }
        self.fx.paged(pages as u8);
        let top = r.y + bar + HEAD;
        let w = ((r.w - SIDE) / cols as f32).min(150.0);
        let h = ((r.y + r.h - top) / rows as f32).min(80.0);
        let name = Style { colour: kit::TEXT2, ..kit::LABEL };
        let across = left..m.side.min(left + cols);
        for from in across.clone() {
            let label = m.names[from];
            kit::centred(p, Rect::new(r.x + SIDE + (from - left) as f32 * w, r.y + bar, w - S1, HEAD), name, label);
        }
        for (line, to) in (down..m.side.min(down + rows)).enumerate() {
            let y = top + line as f32 * h;
            kit::centred(p, Rect::new(r.x, y, SIDE - S1, h - S1), name, m.names[to]);
            for from in across.clone() {
                let n = m.first + to * m.side + from;
                let Some(id) = self.source_knob(n) else { continue };
                let b = Rect::new(r.x + SIDE + (from - left) as f32 * w, y, w - S1, h - S1);
                let (t, v) = (Target::Create(Cr::Turn(id)), spec.value(n));
                let most = spec.descs()[n].max;
                let push = kit::lift(s, t);
                // Its own push, back into itself, stands on a lighter ground.
                let ground = if from == to { kit::INK3 } else { kit::INK0 };
                p.outlined(b.x, b.y, b.w, b.h, kit::R1, look::mix(ground, kit::INK4, push), 1.0, kit::LINE_SOFT);
                if v != 0.0 {
                    let up = (v.abs() / most).min(1.0) * (b.h - 2.0);
                    let ink = if v < 0.0 { kit::AUTO } else { tint };
                    p.rect(b.x + 1.0, b.y + b.h - 1.0 - up, b.w - 2.0, up, 3.0, fade(ink, 0x70));
                    kit::centred(p, b, Style { colour: TEXT, ..kit::CAPTION }, &spec.text(n, v));
                }
                hit(s, kit::touch(b), t);
            }
        }
    }

    /// The classic layouts to choose from, each a drawing.
    pub(super) fn layout_list(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, tint: u32) {
        let all: Vec<f32> = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
        hit(s, r, Target::Create(Cr::Fx(Fx::Ground)));
        // As large as shows them all at once, on a screen with the room.
        let all_at = |tile: f32| (r.w / tile).floor() * (r.h / tile).floor() >= LAYOUTS.len() as f32;
        let tile = [160.0, 144.0, 128.0, 112.0].into_iter().find(|t| all_at(*t)).unwrap_or(TILE);
        let cols = (r.w / tile).floor().max(1.0) as usize;
        let rows = LAYOUTS.len().div_ceil(cols);
        self.fx.scroll_to((rows as f32 * tile - r.h).max(0.0));
        let w = r.w / cols as f32;
        for (n, l) in LAYOUTS.iter().enumerate() {
            let y = r.y + (n / cols) as f32 * tile - self.fx.scrolled_by();
            if y < r.y - 0.5 || y + tile > r.y + r.h + 0.5 {
                continue;
            }
            let b = Rect::new(r.x + (n % cols) as f32 * w, y, w - S1, tile - S1);
            let (on, t) = (laid(&all, l), Target::Create(Cr::Fx(Fx::Layout(n as u8))));
            let look = if on { kit::Look::On(super::SUGAR) } else { kit::Look::Plain };
            let (face, _) = kit::face(p, s, b, look, t);
            drawing(p, Rect::new(face.x + S2, face.y + S1, face.w - S2 * 2.0, face.h - 22.0), l, tint);
            let label = Rect::new(face.x, face.y + face.h - 18.0, face.w, 14.0);
            kit::centred(p, label, kit::CAPTION, &format!("{}", n + 1));
            hit(s, b, t);
        }
    }

    /// Lays the open six-operator synth's matrix out as layout `n`; those not sounding until now are turned up, so
    /// all six are heard at work.
    pub(super) fn lay_out(&mut self, n: u8) {
        use six::{at, patch::OPS};
        let Some(l) = LAYOUTS.get(usize::from(n)) else { return };
        let Some(spec) = self.project.channels[self.channel].spec().filter(|s| s.kind == Kind::Six) else { return };
        self.edit();
        let mut all: Vec<f32> = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
        let back = (0..OPS).map(|o| all[at::push(o, o)].abs()).fold(0.0, f32::max);
        l.lay(&mut all, if back > 0.0 { back } else { 0.35 });
        for o in 0..OPS {
            let level = &mut all[at::op(o, at::LEVEL)];
            if *level == 0.0 {
                *level = if l.heard >> o & 1 == 1 { 0.95 } else { 0.7 };
            }
        }
        self.project.channels[self.channel].knobs = all;
        self.fx.over = Over::None;
    }

    /// The knobs that say where in its sample `spec` plays, where the ones from `first` have them: the place, and how
    /// far about it.
    pub(super) fn place_knobs(spec: &InstrumentSpec, first: usize) -> Option<(usize, Option<usize>)> {
        match spec.kind {
            Kind::Grains { .. } if first == 0 => Some((grains::POSITION, Some(grains::SPRAY))),
            Kind::Partials { .. } if first == partials::at::SPEED => Some((partials::at::START, None)),
            _ => None,
        }
    }

    /// The sample `spec` plays in `r`, with the place it plays from: held anywhere, a drag across moves the place,
    /// one up and down how far about it. False where there is none to show.
    pub(super) fn place_picture(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        spec: &InstrumentSpec,
        first: usize,
        tint: u32,
    ) -> bool {
        let Some((place, about)) = Self::place_knobs(spec, first) else { return false };
        kit::well(p, r);
        let g = Rect::new(r.x + S2, r.y + 22.0, r.w - S2 * 2.0, r.h - 22.0 - S2);
        let Some((peaks, secs)) = self.synth_look() else {
            let has = matches!(self.project.channels[self.channel].sound, Sound::Grains(_) | Sound::Partials(_));
            let (title, hint) = match has {
                true => ("Looking at the sample", ""),
                false => ("No sample here", "Open a sample's channel and tap To grains or To partials"),
            };
            kit::empty(p, r, kit::Icon::Sound, title, hint);
            return true;
        };
        let (at, spray) = (spec.value(place), about.map_or(0.0, |n| spec.value(n)));
        // As far either side as a grain may be thrown.
        let far = (spray * spray * 0.6 / secs.max(0.01)).max(0.004);
        look::waveform(p, g, peaks, |u| if (u - at).abs() <= far { tint } else { fade(tint, 0x50) });
        let (x, w) = (g.x + (at - far).max(0.0) * g.w, ((at + far).min(1.0) - (at - far).max(0.0)) * g.w);
        p.rect(x, g.y, w, g.h, 0.0, fade(tint, 0x18));
        p.rect(g.x + at * g.w - 1.0, g.y, 2.0, g.h, 1.0, look::HEAD);
        let said = format!("{:.2} of {secs:.2} s", at * secs);
        p.text(g.x, r.y + 15.0, Style { colour: kit::TEXT2, ..kit::CAPTION }, &said);
        let t = Fx::Env(place as u8, about.map_or(NONE, |n| n as u8));
        hit(s, r, Target::Create(Cr::Fx(t)));
        self.fx.graph = g;
        true
    }

    pub(super) fn env_press(&mut self, a: u8, b: u8) {
        let at = |n: u8| self.source_knob(usize::from(n)).and_then(|id| self.project.learned(id)).unwrap_or_default();
        let grab = Grab::Pair(at(a), if b == NONE { 0.0 } else { at(b) });
        self.edit();
        self.grab = Some(grab);
    }

    /// A corner dragged: its time by how far across, its level by how far up.
    pub(super) fn env_drag(&mut self, a: u8, b: u8, x: f32, y: f32) {
        let Some(Grab::Pair(u, v)) = self.grab else { return };
        let (g, fine) = (self.fx.graph, self.fine());
        let turned = [(a, u + (x - self.tap.0) / g.w.max(1.0) * fine), (b, v + (self.tap.1 - y) / g.h.max(1.0) * fine)];
        for (n, to) in turned.into_iter().filter(|t| t.0 != NONE) {
            if let Some(id) = self.source_knob(usize::from(n)) {
                self.project.set_learned(id, to.clamp(0.0, 1.0));
            }
        }
    }

    /// Envelope `e` of the open instrument in `r`. Every stage has the same room for its longest time, so a corner
    /// follows the finger; each corner is held from anywhere in its own share of the picture.
    pub(super) fn envelope_picture(&mut self, p: &mut Painter, s: &mut State, r: Rect, e: &Envelope, tint: u32) {
        kit::well(p, r);
        let g = Rect::new(r.x + S3, r.y + 24.0, r.w - S3 * 2.0, r.h - 24.0 - S3);
        let corners = e.corners().map(|(time, end)| time.map(|t| (t, end)));
        let count = corners.iter().flatten().count();
        let at = |n: usize| self.source_knob(n).and_then(|id| self.project.learned(id)).unwrap_or_default();
        let stage = g.w * (1.0 - HELD) / count.max(1) as f32;
        let floor = g.y + g.h;
        let up = |v: f32| floor - v * g.h;
        let mut from = (g.x, floor);
        // Corners: where, the knobs they turn, and their names.
        let mut held: Vec<((f32, f32), u8, u8, &str)> = Vec::with_capacity(count);
        let names = ["Delay", "Attack", "Hold", "Decay", "Fall", "Release"];
        let mut lines: Vec<((f32, f32), (f32, f32))> = Vec::with_capacity(count + 1);
        for (k, (time, end)) in corners.iter().enumerate().filter_map(|(k, c)| Some((k, (*c)?))) {
            if k == 5 {
                // The key may stay down as long as it likes.
                let to = (from.0 + g.w * HELD, from.1);
                lines.push((from, to));
                p.rect(to.0, g.y, 1.0, g.h, 0.0, kit::LINE);
                from = to;
            }
            let level = match end {
                End::Floor => 0.0,
                End::Top => 1.0,
                End::Knob(n) => at(n),
            };
            let to = (from.0 + at(time) * stage, up(level));
            lines.push((from, to));
            let second = if let End::Knob(n) = end { n as u8 } else { NONE };
            held.push((to, time as u8, second, names[k]));
            from = to;
        }
        for (a, b) in &lines {
            // Filled by columns: a slanting edge has no shape of its own.
            let n = ((b.0 - a.0) / 3.0).ceil().max(1.0) as usize;
            let w = (b.0 - a.0) / n as f32;
            for k in 0..n {
                let y = a.1 + (b.1 - a.1) * (k as f32 + 0.5) / n as f32;
                p.rect(a.0 + k as f32 * w, y, w, floor - y, 0.0, fade(tint, 0x20));
            }
        }
        lines.iter().for_each(|(a, b)| p.line(*a, *b, 2.0, tint));
        // Each corner's share of the picture ends half way to the next, and is never too small for a finger.
        let mut left = r.x;
        for (n, &((x, y), a, b, name)) in held.iter().enumerate() {
            let after = (held.len() - n - 1) as f32 * TOUCH;
            let right = held.get(n + 1).map_or(r.x + r.w, |next| (x + next.0.0) * 0.5);
            let right = right.max(left + TOUCH).min(r.x + r.w - after);
            let (area, t) = (Rect::new(left, r.y, right - left, r.h), Target::Create(Cr::Fx(Fx::Env(a, b))));
            let push = kit::lift(s, t);
            if push > 0.0 {
                p.rect(area.x, area.y, area.w, area.h, kit::R1, fade(look::HEAD, (push * 10.0) as u32));
            }
            let size = 4.0 + 2.0 * push;
            p.rect(x - size, y - size, size * 2.0, size * 2.0, size, look::mix(tint, look::HEAD, push));
            let ink = Style { colour: look::mix(kit::TEXT3, TEXT, push), ..kit::CAPTION };
            kit::centred(p, Rect::new(area.x, r.y + S1, area.w, 14.0), ink, name);
            hit(s, area, t);
            left = right;
        }
        // What a drag across and up is worth.
        self.fx.graph = Rect::new(g.x, g.y, stage, g.h);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::{Key, Mods, View};

    fn open(kind: Kind, part: &str) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        let spec = InstrumentSpec::new(kind);
        s.create.fx.part = spec.groups().iter().position(|g| g.name.contains(part)).unwrap_or(0) as u8;
        s.create.project.set_sound(c, Sound::Studio(spec));
        s.create.fx.knobs = true;
        s
    }

    fn value(s: &State, n: usize) -> f32 {
        s.create.project.channels[s.create.channel].spec().unwrap().value(n)
    }

    #[test]
    fn envelopes_are_found_by_what_their_knobs_are_called() {
        let six = InstrumentSpec::new(Kind::Six);
        let g = six.groups()[2];
        let e = Envelope::of(&six, g.first, g.count).expect("an operator has one");
        assert_eq!(e.broken, Some(six::at::op(1, six::at::BREAK)));
        assert_eq!(e.release, Some(six::at::op(1, six::at::RELEASE)));
        let synth = InstrumentSpec::new(Kind::Synth);
        let e = Envelope::of(&synth, 0, synth.descs().len()).unwrap();
        assert_eq!(e.decay.map(|i| synth.descs()[i].name.to_lowercase()).as_deref(), Some("decay"));
        for (kind, part) in
            [(Kind::Deep { table: None }, "Envelope 1"), (Kind::Trio, "envelope"), (Kind::Bass, "envelope")]
        {
            let spec = InstrumentSpec::new(kind);
            let g = spec.groups().iter().find(|g| g.name.contains(part)).unwrap();
            assert!(Envelope::of(&spec, g.first, g.count).is_some(), "{:?}", spec.kind);
        }
        let organ = InstrumentSpec::new(Kind::Organ);
        assert_eq!(Envelope::of(&organ, 0, 9), None);
    }

    #[test]
    fn a_corner_dragged_turns_its_time_and_its_level_and_undo_takes_both_back() {
        for (w, h) in [(890.0, 411.0), (1920.0, 1080.0), (411.0, 890.0)] {
            let mut s = open(Kind::Six, "Operator 1");
            paint_at(&mut s, w, h);
            let (decay, broken) = (six::at::op(0, six::at::DECAY), six::at::op(0, six::at::BREAK));
            let before = (value(&s, decay), value(&s, broken));
            let t = Cr::Fx(Fx::Env(decay as u8, broken as u8));
            let r = s.rect_of(Target::Create(t)).expect("the decay's corner");
            assert!(r.w >= TOUCH - 0.5 && r.h >= TOUCH, "{r:?}");
            let from = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            s.create_press(t, from);
            s.create_drag(t, from.0 + 12.0, from.1 + 20.0);
            s.create_release(t, (from.0 + 12.0, from.1 + 20.0));
            let after = (value(&s, decay), value(&s, broken));
            assert!(after.0 > before.0 && after.1 < before.1, "{before:?} {after:?}");
            s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
            assert_eq!((value(&s, decay), value(&s, broken)), before);
            // No two corners share a place to be held.
            paint_at(&mut s, w, h);
            let mut areas: Vec<Rect> = (s.hits.iter())
                .filter(|x| matches!(x.target, Target::Create(Cr::Fx(Fx::Env(..)))))
                .map(|x| x.rect)
                .collect();
            areas.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert_eq!(areas.len(), 4);
            assert!(areas.windows(2).all(|w| w[0].x + w[0].w <= w[1].x + 0.5), "{areas:?}");
        }
    }

    #[test]
    fn a_drag_over_the_sample_moves_the_place_its_grains_come_from() {
        let path = std::env::temp_dir().join(format!("create-grains-{}.wav", std::process::id()));
        let tone: Vec<f32> = (0..96_000).map(|i| (i as f32 * 0.02).sin() * 0.5).collect();
        std::fs::write(&path, crate::sounds::wav(2, 48_000, &tone)).unwrap();
        let mut s = open(Kind::Six, "Voice");
        let c = s.create.channel;
        s.create.project.channels[c].sound = Sound::Grains(path.clone());
        paint_at(&mut s, 890.0, 411.0);
        for _ in 0..200 {
            s.with_create(|c, s| c.sound_tick(s));
            if s.create.synth_look().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.create.synth_look().is_some_and(|l| (l.1 - 1.0).abs() < 0.01));
        paint_at(&mut s, 890.0, 411.0);
        let t = Cr::Fx(Fx::Env(grains::POSITION as u8, grains::SPRAY as u8));
        let r = s.rect_of(Target::Create(t)).expect("the sample's picture");
        let was = (value(&s, grains::POSITION), value(&s, grains::SPRAY));
        let w = s.create.fx.graph.w;
        s.create_press(t, (r.x + 20.0, r.y + 60.0));
        s.create_drag(t, r.x + 20.0 + w * 0.5, r.y + 40.0);
        s.create_release(t, (r.x + 20.0 + w * 0.5, r.y + 40.0));
        assert!((value(&s, grains::POSITION) - was.0 - 0.5).abs() < 0.01 && value(&s, grains::SPRAY) > was.1);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_layout_tapped_lays_the_matrix_and_is_the_one_lit() {
        let mut s = open(Kind::Six, "Matrix");
        paint_at(&mut s, 1920.0, 1080.0);
        assert!(s.rect_of(Target::Create(Cr::Fx(Fx::Layouts))).is_some());
        s.with_create(|c, s| c.fx_press(s, Fx::Layouts));
        paint_at(&mut s, 1920.0, 1080.0);
        assert!(s.rect_of(Target::Create(Cr::Fx(Fx::Layout(31)))).is_some(), "all of them fit a desktop");
        for (n, l) in LAYOUTS.iter().enumerate() {
            s.with_create(|c, s| c.fx_press(s, Fx::Layout(n as u8)));
            let spec = s.create.project.channels[s.create.channel].spec().unwrap();
            assert!(laid(&spec.params, l), "{n}");
            let alike = LAYOUTS.iter().filter(|l| laid(&spec.params, l)).count();
            assert_eq!(alike, 1, "layout {n} is told from the rest");
            assert!((0..six::patch::OPS).all(|o| spec.value(six::at::op(o, six::at::LEVEL)) > 0.0));
        }
    }

    #[test]
    fn a_drawing_of_a_layout_puts_no_two_operators_in_one_place() {
        for (n, l) in LAYOUTS.iter().enumerate() {
            let (at, wide) = places(l);
            for a in 0..at.len() {
                assert!(at[a].0 >= 0.0 && at[a].0 <= wide - 1.0 && at[a].1 < 4, "layout {}: {at:?}", n + 1);
                let far = |b: usize| (at[a].0 - at[b].0).abs() >= 0.5 || at[a].1 != at[b].1;
                assert!((0..a).all(far), "layout {}: {at:?}", n + 1);
            }
        }
    }

    /// An operator, the matrix and the layouts as pictures, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shape_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let shot = |s: &mut State, name: &str| {
            for (tag, w, h, scale) in
                [("phone", 2316, 1080, 2.6), ("tall", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)]
            {
                super::super::tests::shot(s, (w, h, scale), &format!("{dir}/{tag}-{name}.ppm"));
            }
        };
        for (kind, part, name) in [
            (Kind::Six, "Operator 1", "operator"),
            (Kind::Six, "Matrix", "matrix"),
            (Kind::Deep { table: None }, "Envelope 1", "envelope"),
            (Kind::Partials { image: None }, "Partials", "partials"),
        ] {
            let mut s = open(kind, part);
            // The note drawn beside the knobs is played off this thread.
            for _ in 0..20 {
                paint_at(&mut s, 890.0, 411.0);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            if name == "matrix" {
                s.with_create(|c, _| c.lay_out(15));
            }
            shot(&mut s, name);
            if name == "matrix" {
                s.with_create(|c, s| c.fx_press(s, Fx::Layouts));
                shot(&mut s, "layouts");
            }
        }
        let mut s = open(Kind::Six, "Voice");
        s.create.fx.knobs = false;
        use super::super::sound::Sp;
        for t in [Sp::Words, Sp::Trait(5), Sp::Family(3)] {
            s.with_create(|c, s| c.sound_press(s, t));
        }
        while crate::create::presets::traits().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        shot(&mut s, "presets");
        let path = std::env::temp_dir().join("create-grains-shot.wav");
        let word = |i: usize| (i as f32 * 0.05).sin() * (i as f32 * 0.000_13).sin().powi(2) * 0.8;
        std::fs::write(&path, crate::sounds::wav(2, 48_000, &(0..192_000).map(word).collect::<Vec<_>>())).unwrap();
        let mut s = open(Kind::Six, "Voice");
        let c = s.create.channel;
        s.create.project.channels[c].sound = Sound::Grains(path);
        while s.create.synth_look().is_none() {
            s.with_create(|c, s| c.sound_tick(s));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        shot(&mut s, "grains");
        let mut s = open(Kind::Deep { table: None }, "Oscillator A");
        s.with_create(|c, s| c.fx_press(s, Fx::Wave(super::super::fxui_wave::Wv::Open)));
        shot(&mut s, "wave");
        s.with_create(|c, s| c.fx_press(s, Fx::Wave(super::super::fxui_wave::Wv::Bars(true))));
        shot(&mut s, "bars");
    }
}
