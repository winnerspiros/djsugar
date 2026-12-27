//! The Sets section's own parts: every set in a column, the set as a landscape or a chart, the energy
//! curve drawn by finger, auto order along it, every join planned at once, and a check before export.

use std::path::Path;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::{
    ACCENT, AMBER, BODY, CHIP, DIM, HEAD, LABEL, Prep, Prepare, SOFT, TEXT, chip, chips, fade, fitted_keys, folder,
    hit, home,
};
use crate::listen::glass::mix;
use crate::prepare::set::{self, Clash, Shape};
use crate::prepare::{arrange, ready};
use crate::state::{State, Target};
use crate::theme;

/// The height of anything a finger presses on a phone: 48 dp.
pub(super) const TOUCH: f32 = 48.0;
/// The same on a desktop window, for a mouse.
const CLICK: f32 = 34.0;
/// Points of a curve drawn by finger.
const DRAWN: usize = 9;
/// The curve's starting shapes: four kept by name, the rest as drawn points.
const PRESETS: [(&str, &[u8]); 7] = [
    ("WARM UP", &[]),
    ("PEAK", &[]),
    ("COOL DOWN", &[]),
    ("JOURNEY", &[]),
    ("WAVE", &[40, 65, 45, 72, 52, 82, 60, 90, 55]),
    ("BUILD", &[30, 35, 42, 50, 58, 66, 75, 85, 95]),
    ("PLATEAU", &[45, 62, 72, 74, 75, 74, 73, 70, 55]),
];
const RED: u32 = rgb(0xff6b6b);
const KEYS: u32 = rgb(0x40c8e0);

/// What the sheet, or the inspector on a desktop, shows: each open one has a tab, so none hides another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Front {
    Gap,
    Join,
    Song,
    Curve,
    Order,
    Check,
}

const FRONTS: [Front; 6] = [Front::Gap, Front::Join, Front::Song, Front::Curve, Front::Order, Front::Check];

fn front_name(f: Front) -> &'static str {
    match f {
        Front::Gap => "SUGGEST",
        Front::Join => "JOIN",
        Front::Song => "SONG",
        Front::Curve => "CURVE",
        Front::Order => "ORDER",
        Front::Check => "CHECK",
    }
}

/// The Sets section's state beside the shared one.
#[derive(Debug, Default)]
pub(super) struct Desk {
    pub(super) front: Option<Front>,
    pub(super) touch: bool,
    pub(super) curving: bool,
    /// The chart drawn as ground in depth; flat and small until asked.
    pub(super) depth: bool,
    pub(super) report: Option<arrange::Report>,
    pub(super) health: Option<Vec<ready::Issue>>,
    /// DELETE was pressed once: the next press deletes.
    pub(super) armed: bool,
    /// The set just deleted and its place, while UNDO DELETE is offered.
    pub(super) deleted: Option<usize>,
    /// What the weak join's FIX said, shown over the suggestions it opened.
    pub(super) fix: Option<String>,
    /// The curve as the finger draws it, kept when the finger lifts.
    pub(super) drawing: Option<Vec<u8>>,
    pub(super) stroke: Option<usize>,
    pub(super) graph: Rect,
}

/// The shape as drawn points, for a finger to start from.
fn points(shape: &Shape) -> Vec<u8> {
    (0..DRAWN).map(|k| (shape.at(k as f32 / (DRAWN - 1) as f32) * 100.0).round().clamp(0.0, 100.0) as u8).collect()
}

/// Chips from `r.x`, onto a new line when the next does not fit; returns the foot of the last line.
fn wrap(p: &mut Painter, s: &mut State, r: Rect, y: f32, h: f32, items: &[(&str, bool, Prep)]) -> f32 {
    let (mut x, mut y) = (r.x, y);
    for &it in items {
        let w = (p.text_width(CHIP, it.0) + 22.0).max(h);
        if x > r.x && x + w > r.x + r.w {
            x = r.x;
            y += h + 6.0;
        }
        x = chips(p, s, x, y, h, &[it]);
    }
    y + h
}

/// A line through `pts` in slabs a few points wide, far fewer quads than the painter's round dots.
fn trace(p: &mut Painter, pts: &[(f32, f32)], w: f32, ink: u32) {
    for s in pts.windows(2) {
        let ((x0, y0), (x1, y1)) = (s[0], s[1]);
        let n = ((x1 - x0).abs() / 6.0).ceil().max(1.0) as usize;
        for k in 0..n {
            let (a, b) = (k as f32 / n as f32, (k + 1) as f32 / n as f32);
            let (ya, yb) = (y0 + (y1 - y0) * a, y0 + (y1 - y0) * b);
            let top = ya.min(yb) - w * 0.5;
            p.rect(x0 + (x1 - x0) * a, top, ((x1 - x0) / n as f32).abs().max(1.0), (ya - yb).abs() + w, w * 0.5, ink);
        }
    }
}

/// A chip that warns: amber, for a second press that cannot be taken back without UNDO.
fn warn(p: &mut Painter, s: &mut State, r: Rect, label: &str, t: Prep) {
    p.outlined(r.x, r.y, r.w, r.h, r.h.min(r.w) * 0.5, fade(AMBER, 0x30), 1.0, AMBER);
    theme::centred(p, r, Style { colour: AMBER, ..LABEL }, label);
    hit(s, r, Target::Prepare(t));
}

impl Prepare {
    fn bh(&self) -> f32 {
        if self.desk.touch { TOUCH } else { CLICK }
    }

    /// The panels open now, in the order their tabs show.
    pub(super) fn fronts(&self) -> Vec<Front> {
        let open = |f: &Front| match f {
            Front::Gap => self.gap.is_some(),
            Front::Join => self.join.is_some(),
            Front::Song => self.picked.is_some(),
            Front::Curve => self.desk.curving && self.set().is_some(),
            Front::Order => self.desk.report.is_some(),
            Front::Check => self.desk.health.is_some(),
        };
        FRONTS.into_iter().filter(open).collect()
    }

    fn show(&mut self, f: Front) {
        self.desk.front = Some(f);
        self.sheet = true;
        self.scroll[2] = 0.0;
        self.changed = Some(crate::clock::now());
    }

    fn say(s: &mut State, words: String) {
        s.toast = Some((words, crate::clock::now()));
    }

    fn health_now(&self) -> Vec<ready::Issue> {
        self.set().map_or_else(Vec::new, |st| ready::check(st, &self.pool, |p| Path::new(p).exists()))
    }

    /// The presses the Sets section owns; false for the rest.
    pub(super) fn sets_press(&mut self, s: &mut State, t: Prep) -> bool {
        if t != Prep::Delete {
            self.desk.armed = false;
        }
        if !matches!(t, Prep::Undo | Prep::Front(_) | Prep::Sheet | Prep::Sets) {
            self.desk.deleted = None;
        }
        let some = self.set().is_some();
        match t {
            Prep::Front(n) => self.desk.front = FRONTS.get(usize::from(n)).copied(),
            Prep::Depth => self.desk.depth = !self.desk.depth,

            Prep::Delete if some && !self.desk.armed => self.desk.armed = true,
            Prep::Delete if some => {
                self.desk.armed = false;
                let at = self.open;
                let name = self.sets.sets[at].name.clone();
                self.sets.delete(at);
                self.open = at.min(self.sets.sets.len().saturating_sub(1));
                self.desk.deleted = Some(at);
                self.desk.report = None;
                self.desk.health = None;
                Self::say(s, format!("\"{name}\" deleted: UNDO DELETE brings it back"));
                self.touched();
            }
            Prep::Undo if self.desk.deleted.is_some() => {
                let at = self.desk.deleted.take().unwrap_or(0);
                if self.sets.undo() {
                    self.open = at.min(self.sets.sets.len().saturating_sub(1));
                    self.touched();
                }
            }
            Prep::Export | Prep::Check if some => {
                self.desk.health = Some(self.health_now());
                self.show(Front::Check);
            }
            Prep::ExportNow if some => {
                let saved = folder().and_then(|dir| self.export_to(&dir).map(|n| dir.join(n)));
                Self::say(
                    s,
                    saved.map_or_else(
                        || "Nothing saved: this device keeps no sets folder".into(),
                        |f| format!("Saved {}", f.display()),
                    ),
                );
            }
            Prep::Import => {
                let words = match folder() {
                    Some(dir) => match self.import_from(&dir) {
                        0 => format!("No new m3u8 sets in {}: put them there to bring them in", dir.display()),
                        1 => format!("1 set brought in from {}", dir.display()),
                        n => format!("{n} sets brought in from {}", dir.display()),
                    },
                    None => "This device keeps no sets folder".into(),
                };
                Self::say(s, words);
            }
            Prep::Bridge if some => {
                let at = match (self.gap, self.item) {
                    (Some(g), _) => g.checked_sub(1),
                    (None, i) => i,
                };
                let n = at.map_or(0, |a| self.sets.bridge(self.open, a, &self.pool));
                let words = match (at, n) {
                    (None, _) => "Pick a song or a gap first: the bridge goes after it".to_string(),
                    (Some(_), 0) => "No song in the library makes this join smoother; it stays as it is".into(),
                    (Some(a), 1) => format!("1 song now bridges the join after song {}", a + 1),
                    (Some(a), n) => format!("{n} songs now bridge the join after song {}", a + 1),
                };
                Self::say(s, words);
                if n > 0 {
                    self.touched();
                }
            }
            Prep::Order if some => {
                let (songs, report) = arrange::arrange(&self.sets.sets[self.open], &self.pool, Some(&s.flow_seq));
                self.sets.reorder(self.open, songs);
                self.desk.report = Some(report);
                self.touched();
                self.show(Front::Order);
            }
            Prep::PlanAll if some => {
                let n = self.sets.plan_all(self.open, &self.pool);
                Self::say(
                    s,
                    match n {
                        0 => "Every join already has its plan".into(),
                        1 => "1 join planned from the maps; the ones you set stay".into(),
                        n => format!("{n} joins planned from the maps; the ones you set stay"),
                    },
                );
                if n > 0 {
                    self.touched();
                }
                if self.desk.health.is_some() {
                    self.desk.health = Some(self.health_now());
                }
            }
            Prep::Curve if some => {
                self.desk.curving = true;
                self.show(Front::Curve);
            }
            Prep::Shape(n) if some => {
                let st = self.sets.sets[self.open].clone();
                let shape = match n {
                    0 => Shape::WarmUp,
                    1 => Shape::Peak,
                    2 => Shape::CoolDown,
                    3 => Shape::Journey,
                    n => Shape::Drawn(PRESETS[usize::from(n).min(PRESETS.len() - 1)].1.to_vec()),
                };
                self.sets.edit(self.open, &st.notes, st.minutes, shape);
                self.touched();
            }
            Prep::Minutes(d) if some => {
                let st = self.sets.sets[self.open].clone();
                let m = (i64::from(st.minutes) + i64::from(d) * 15).clamp(0, 600) as u32;
                self.sets.edit(self.open, &st.notes, m, st.shape);
                self.touched();
            }
            Prep::Fix(i) => {
                let fix = self.worked.flags.iter().find(|f| f.at == i).map(|f| format!("{}: {}", f.what, f.fix));
                self.open_gap(i + 1);
                self.desk.fix = fix;
            }
            _ => return false,
        }
        true
    }

    /// A finger dragging what the Sets section owns: a song by its handle, or the curve.
    pub(super) fn sets_drag(&mut self, t: Prep, x: f32, y: f32) -> bool {
        match t {
            Prep::Handle(i) => self.moving = Some((self.moving.map_or(i, |m| m.0), y)),
            Prep::Draw => self.draw_at(x, y),
            _ => return false,
        }
        true
    }

    fn draw_at(&mut self, x: f32, y: f32) {
        let g = self.desk.graph;
        let Some(st) = self.set() else { return };
        if g.w <= 0.0 || g.h <= 0.0 {
            return;
        }
        let start = points(&st.shape);
        let k = (((x - g.x) / g.w) * (DRAWN - 1) as f32).round().clamp(0.0, (DRAWN - 1) as f32) as usize;
        let v = ((1.0 - (y - g.y) / g.h) * 100.0).round().clamp(0.0, 100.0) as u8;
        let pts = self.desk.drawing.get_or_insert(start);
        // A quick finger skips points: the ones it passed over are filled in on a straight line.
        let from = self.desk.stroke.unwrap_or(k);
        let (a, b) = (from.min(k), from.max(k));
        let (va, vb) = (f32::from(pts[from]), f32::from(v));
        for (j, p) in pts.iter_mut().enumerate().take(b + 1).skip(a) {
            let share = if b == a { 1.0 } else { (j as f32 - from as f32) / (k as f32 - from as f32) };
            *p = (va + (vb - va) * share.clamp(0.0, 1.0)).round() as u8;
        }
        pts[k] = v;
        self.desk.stroke = Some(k);
    }

    /// A drawn curve is kept as one step to undo when the finger lifts.
    pub(super) fn sets_release(&mut self) -> bool {
        self.desk.stroke = None;
        let Some(pts) = self.desk.drawing.take() else { return false };
        if let Some(st) = self.set().cloned() {
            self.sets.edit(self.open, &st.notes, st.minutes, Shape::Drawn(pts));
            self.touched();
        }
        true
    }

    pub(super) fn export_to(&self, dir: &Path) -> Option<String> {
        let st = self.set()?;
        std::fs::create_dir_all(dir).ok()?;
        let name = format!("{}.m3u8", st.name.replace(['/', '\\'], " "));
        let pool = &self.pool;
        let text = set::to_m3u8(st, |x| set::find(x, pool).map_or(0.0, |k| pool[k].seconds));
        std::fs::write(dir.join(&name), text).ok()?;
        Some(name)
    }

    /// Brings in each m3u8 of a folder; one named as a set here comes in beside it with a number added.
    pub(super) fn import_from(&mut self, dir: &Path) -> usize {
        let Ok(files) = std::fs::read_dir(dir) else { return 0 };
        let mut n = 0;
        for f in files.flatten() {
            if f.path().extension().is_none_or(|e| e != "m3u8") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(f.path()) else { continue };
            let got = set::from_m3u8(&text);
            let kept = |x: &set::Set| x.songs == got.songs;
            if got.songs.is_empty() || self.sets.sets.iter().any(|x| x.name == got.name && kept(x)) {
                continue;
            }
            let mut name = got.name.clone();
            let mut k = 2;
            while self.sets.sets.iter().any(|x| x.name == name) {
                name = format!("{} ({k})", got.name);
                k += 1;
            }
            let i = self.sets.new_set(&name);
            for song in got.songs {
                self.sets.add(i, song, None);
            }
            self.open = i;
            n += 1;
        }
        if n > 0 {
            self.touched();
        }
        n
    }

    /// The column of sets beside the journey, on a desktop or a phone on its side.
    pub(super) fn set_list(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.areas[0] = r;
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
        p.rect(r.x + r.w - 1.0, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
        hit(s, r, Target::Prepare(Prep::Sets));
        let bh = self.bh();
        self.list_body(p, s, Rect::new(r.x + 10.0, r.y + 10.0, r.w - 20.0, r.h - 20.0), bh);
    }

    /// Every set, each whole row a press, under NEW SET and over COPY, DELETE, IMPORT and EXPORT.
    fn list_body(&mut self, p: &mut Painter, s: &mut State, r: Rect, bh: f32) {
        chip(p, s, Rect::new(r.x, r.y, r.w, bh), "NEW SET", false, Prep::NewSet);
        let top = r.y + bh + 8.0;
        let rh = bh + 10.0;
        let foot = 2.0 * (bh + 6.0) + 8.0;
        let room = r.y + r.h - foot - top;
        let n = self.sets.sets.len();
        self.scroll[0] = self.scroll[0].min((n as f32 * rh - room).max(0.0));
        if n == 0 {
            p.text_in(r.x, top + 22.0, r.w, SOFT, "No sets yet: NEW SET makes one, IMPORT brings m3u8 files in");
        }
        for i in 0..n {
            let y = top + i as f32 * rh - self.scroll[0];
            if y < top - 0.5 || y + rh > top + room + 0.5 {
                continue;
            }
            let b = Rect::new(r.x, y, r.w, rh - 4.0);
            let on = i == self.open;
            p.rect(b.x, b.y, b.w, b.h, 8.0, if on { fade(ACCENT, 0x30) } else { theme::RAISED });
            let st = &self.sets.sets[i];
            let count = match st.songs.len() {
                0 => "empty".to_string(),
                1 => "1 song".into(),
                k => format!("{k} songs"),
            };
            let more = if st.minutes > 0 { format!("{count}, {} min wished", st.minutes) } else { count };
            p.text_in(b.x + 12.0, b.y + b.h * 0.5 - 2.0, b.w - 24.0, BODY, &st.name);
            p.text_in(b.x + 12.0, b.y + b.h * 0.5 + 12.0, b.w - 24.0, SOFT, &more);
            hit(s, b, Target::Prepare(Prep::OpenSet(i)));
        }
        let fy = r.y + r.h - foot + 8.0;
        p.rect(r.x, fy - 6.0, r.w, 1.0, 0.0, theme::SEPARATOR);
        let half = ((r.w - 6.0) * 0.5).max(0.0);
        let cell =
            |k: usize| Rect::new(r.x + (k % 2) as f32 * (half + 6.0), fy + (k / 2) as f32 * (bh + 6.0), half, bh);
        chip(p, s, cell(0), "COPY", false, Prep::Duplicate);
        if self.desk.deleted.is_some() {
            chip(p, s, cell(1), "UNDO DELETE", true, Prep::Undo);
        } else if self.desk.armed {
            warn(p, s, cell(1), "SURE? DELETE", Prep::Delete);
        } else {
            chip(p, s, cell(1), "DELETE", false, Prep::Delete);
        }
        chip(p, s, cell(2), "IMPORT", false, Prep::Import);
        chip(p, s, cell(3), "EXPORT", false, Prep::Export);
    }

    /// The set's tools, the one that plays it first and lit.
    pub(super) fn tools(&mut self, p: &mut Painter, s: &mut State, r: Rect, y: f32, bh: f32) -> f32 {
        let items = [
            ("PLAY SET", true, Prep::Play),
            ("CURVE", self.desk.curving, Prep::Curve),
            ("3D VIEW", self.desk.depth, Prep::Depth),
            ("AUTO ORDER", false, Prep::Order),
            ("PLAN JOINS", false, Prep::PlanAll),
            ("FILL", false, Prep::Fill),
            ("CHECK", false, Prep::Check),
            ("UNDO", false, Prep::Undo),
            ("REDO", false, Prep::Redo),
        ];
        wrap(p, s, Rect::new(r.x + 10.0, y, r.w - 20.0, bh), y, bh, &items) + 8.0
    }

    /// The set at a glance: its energy over the wished curve, its keys, the weak joins marked; a press opens
    /// the curve to draw.
    pub(super) fn chart(&mut self, p: &mut Painter, s: &mut State, st: &set::Set, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 10.0, theme::PANEL);
        hit(s, r, Target::Prepare(Prep::Curve));
        let mins = self.worked.totals.seconds / 60.0;
        let len = match (st.songs.len(), st.minutes) {
            (1, 0) => format!("1 song, {mins:.0} min"),
            (n, 0) => format!("{n} songs, {mins:.0} min"),
            (n, w) => format!("{n} songs, {mins:.0} of {w} min"),
        };
        let lw = p.text_width(SOFT, &len);
        p.text_in(r.x + 12.0, r.y + 18.0, (r.w - lw - 36.0).max(0.0), HEAD, &st.name);
        p.text(r.x + r.w - lw - 12.0, r.y + 18.0, SOFT, &len);
        let g = Rect::new(r.x + 12.0, r.y + 28.0, r.w - 24.0, (r.h - 70.0).max(20.0));
        if self.desk.depth && !st.songs.is_empty() && Self::deep(s, g) {
            self.landscape(p, st, g);
        } else {
            self.graph(p, st, g, None);
        }
        self.key_lane(p, st, Rect::new(g.x, g.y + g.h + 3.0, g.w, 16.0));
        let keys = fitted_keys(p, &self.worked.totals.keys, r.w - 24.0);
        let legend = if self.worked.flags.is_empty() {
            keys
        } else {
            let n = self.worked.flags.len();
            format!("{n} weak join{}, marked in amber   {keys}", if n == 1 { "" } else { "s" })
        };
        p.text_in(r.x + 12.0, r.y + r.h - 8.0, r.w - 24.0, SOFT, &legend);
    }

    /// The set drawn as ground in depth when there is room and the phone is cool; flat when warm or calm.
    pub(super) fn deep(s: &State, g: Rect) -> bool {
        g.h >= 110.0 && djsugar_engine::background::heat() < 2 && !s.settings.on(crate::settings::Opt::Calm)
    }

    /// The set as a landscape: its energy as ridges running back from the front, each song a node in its key's
    /// colour on the front ridge, the wished curve over it and the weak joins in amber.
    fn landscape(&self, p: &mut Painter, st: &set::Set, g: Rect) {
        p.rect(g.x, g.y, g.w, g.h, 4.0, theme::WELL);
        let n = st.songs.len();
        let traits = |i: usize| self.worked.at.get(i).copied().flatten().map(|k| &self.pool[k].traits);
        let energy: Vec<f32> = (0..n).map(|i| traits(i).map_or(0.0, |t| t.energy.clamp(0.0, 1.0))).collect();
        let wheel: Vec<u8> =
            (0..n).map(|i| traits(i).and_then(|t| t.key).map_or(0, djsugar_engine::key::Key::camelot_number)).collect();
        let span = (n.max(2) - 1) as f32;
        // Energy along the set, eased between songs; ridges further back sink and lean right.
        let at = |a: f32| -> f32 {
            if n < 2 {
                return energy.first().copied().unwrap_or(0.0);
            }
            let f = (a * span).clamp(0.0, span);
            let k = (f as usize).min(n - 2);
            let t = f - k as f32;
            let t = t * t * (3.0 - 2.0 * t);
            energy[k] + (energy[k + 1] - energy[k]) * t
        };
        let base = g.y + g.h - 6.0;
        let lift = g.h * 0.62;
        let to = |a: f32, d: f32, h: f32| -> (f32, f32) {
            (g.x + g.w * (a * (1.0 - 0.1 * d) + 0.07 * d), base - d * g.h * 0.3 - h * lift * (1.0 - 0.45 * d))
        };
        let height = |a: f32, d: f32| at(a) * (1.0 - 0.5 * d) + 0.04 * (a * 23.0 + d * 7.0).sin() * d;
        let cols = (n * 3).clamp(12, 32);
        let rows = 4;
        for j in (0..rows).rev() {
            let (d0, d1) = ((j + 1) as f32 / rows as f32, j as f32 / rows as f32);
            for c in 0..cols {
                let (a0, a1) = (c as f32 / cols as f32, (c + 1) as f32 / cols as f32);
                let h = [height(a0, d0), height(a1, d0), height(a1, d1), height(a0, d1)];
                let q = [to(a0, d0, h[0]), to(a1, d0, h[1]), to(a1, d1, h[2]), to(a0, d1, h[3])];
                let near = wheel[((a0 + a1) * 0.5 * span).round() as usize % n.max(1)];
                let lit = (0.55 + (h[1] - h[0]) * 6.0 + (h[3] - h[0]) * 2.0).clamp(0.25, 1.0);
                let hue = home::key_colour(near);
                let ground = rgb(0x120f2a);
                let tone =
                    mix(ground, mix(ACCENT, hue, 0.55), ((h[0] + h[2]) * 0.5 * 0.9 + 0.1) * lit * (1.0 - d1 * 0.5));
                p.tri([q[0], q[1], q[2]], 0.0, tone);
                p.tri([q[0], q[2], q[3]], 0.0, tone);
            }
        }
        let wished: Vec<(f32, f32)> = (0..=16).map(|k| k as f32 / 16.0).map(|a| to(a, 0.0, st.shape.at(a))).collect();
        trace(p, &wished, 1.5, fade(DIM, 0xb0));
        for f in &self.worked.flags {
            if f.kind != Clash::Key {
                let (x, _) = to((f.at as f32 + 0.5) / span, 0.0, 0.0);
                p.rect(x - 1.0, g.y + 2.0, 2.0, g.h - 8.0, 1.0, fade(AMBER, 0x70));
            }
        }
        for i in 0..n {
            let a = if n < 2 { 0.5 } else { i as f32 / span };
            let (x, y) = to(a, 0.0, energy[i]);
            let c = home::key_colour(wheel[i]);
            p.rect(x - 0.75, y, 1.5, base - y, 0.5, fade(c, 0x50));
            p.glow(x - 10.0, y - 10.0, 20.0, 20.0, 10.0, 8.0, fade(c, 0x60));
            p.disc(x, y, 5.0, mix(c, rgb(0xffffff), 0.45), c);
        }
    }

    /// The song's place along the graph.
    fn x_of(st: &set::Set, g: Rect, i: usize) -> f32 {
        g.x + i as f32 / (st.songs.len().max(2) - 1) as f32 * g.w
    }

    /// The wished curve, the songs' energy and their keys as a thinner line, the joins flagged.
    fn graph(&self, p: &mut Painter, st: &set::Set, g: Rect, drawn: Option<&[u8]>) {
        p.rect(g.x, g.y, g.w, g.h, 4.0, theme::WELL);
        let shape = drawn.map_or_else(|| st.shape.clone(), |d| Shape::Drawn(d.to_vec()));
        let wished = |x: f32| g.y + g.h * (1.0 - shape.at(x));
        let curve: Vec<(f32, f32)> = (0..=24).map(|k| k as f32 / 24.0).map(|a| (g.x + a * g.w, wished(a))).collect();
        trace(p, &curve, 2.0, if drawn.is_some() { ACCENT } else { fade(DIM, 0x90) });
        let traits = |i: usize| self.worked.at.get(i).copied().flatten().map(|k| &self.pool[k].traits);
        let keys: Vec<(f32, f32)> = (0..st.songs.len())
            .filter_map(|i| {
                let n = traits(i)?.key?.camelot_number();
                Some((Self::x_of(st, g, i), g.y + g.h * (1.0 - f32::from(n) / 13.0)))
            })
            .collect();
        trace(p, &keys, 1.5, fade(KEYS, 0x90));
        let pts: Vec<(f32, f32)> = (0..st.songs.len())
            .filter_map(|i| Some((Self::x_of(st, g, i), g.y + g.h * (1.0 - traits(i)?.energy))))
            .collect();
        trace(p, &pts, 2.5, fade(ACCENT, if drawn.is_some() { 0x80 } else { 0xff }));
        for (i, &(x, y)) in pts.iter().enumerate() {
            p.rect(x - 3.0, y - 3.0, 6.0, 6.0, 3.0, ACCENT);
            let v = f32::from(self.worked.sung.get(i).copied().unwrap_or(0)) / 100.0;
            p.rect(x - 2.0, g.y + g.h - v * g.h * 0.3, 4.0, v * g.h * 0.3, 1.0, fade(rgb(0xffffff), 0x60));
        }
        for f in &self.worked.flags {
            let x = (Self::x_of(st, g, f.at) + Self::x_of(st, g, f.at + 1)) * 0.5;
            if f.kind != Clash::Key {
                p.rect(x - 1.0, g.y + 2.0, 2.0, g.h - 4.0, 1.0, fade(AMBER, 0x70));
            }
            if f.kind == Clash::Tempo && p.text_width(LABEL, "BPM") + 6.0 < g.w / st.songs.len().max(1) as f32 {
                p.text(x + 3.0, g.y + 11.0, Style { colour: AMBER, ..LABEL }, "BPM");
            }
        }
    }

    /// Each song's key under the graph, written where there is room; a clash between two marked.
    fn key_lane(&self, p: &mut Painter, st: &set::Set, r: Rect) {
        let n = st.songs.len();
        let room = r.w / n.max(2) as f32;
        for i in 0..n {
            let x = Self::x_of(st, r, i);
            let key = self.worked.at.get(i).copied().flatten().and_then(|k| self.pool[k].traits.key);
            match key {
                Some(k) if room >= p.text_width(LABEL, "12A") + 6.0 => {
                    let w = k.wheel();
                    let tw = p.text_width(LABEL, &w);
                    p.text((x - tw * 0.5).clamp(r.x, r.x + r.w - tw), r.y + 11.0, Style { colour: KEYS, ..LABEL }, &w);
                }
                Some(_) => p.rect(x - 2.0, r.y + 6.0, 4.0, 4.0, 2.0, KEYS),
                None => p.rect(x - 2.0, r.y + 6.0, 4.0, 4.0, 2.0, theme::BORDER),
            }
        }
        for f in self.worked.flags.iter().filter(|f| f.kind == Clash::Key) {
            let (a, b) = (Self::x_of(st, r, f.at), Self::x_of(st, r, f.at + 1));
            p.rect(a + (b - a) * 0.3, r.y + r.h - 2.0, (b - a) * 0.4, 2.0, 1.0, AMBER);
        }
    }

    /// The panel shown in the sheet or the inspector, under one tab per panel open.
    pub(super) fn panel(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let fronts = self.fronts();
        let Some(&first) = fronts.first() else { return };
        let front = self.desk.front.filter(|f| fronts.contains(f)).unwrap_or(first);
        let bh = self.bh();
        let mut r = r;
        if fronts.len() > 1 {
            // Clear of the sheet's CLOSE at the top right.
            let w = ((r.w - 64.0) / fronts.len() as f32).min(112.0);
            for (k, &f) in fronts.iter().enumerate() {
                let n = FRONTS.iter().position(|&x| x == f).unwrap_or(0) as u8;
                let b = Rect::new(r.x + k as f32 * w, r.y, w - 4.0, bh);
                chip(p, s, b, front_name(f), f == front, Prep::Front(n));
            }
            r = Rect::new(r.x, r.y + bh + 10.0, r.w, r.h - bh - 10.0);
        }
        match front {
            Front::Gap => {
                if let Some(fix) = self.desk.fix.clone() {
                    p.text_in(r.x, r.y + 12.0, r.w - 70.0, Style { colour: AMBER, ..SOFT }, &fix);
                    r = Rect::new(r.x, r.y + 18.0, r.w, r.h - 18.0);
                }
                self.suggestions(p, s, r);
            }
            Front::Join => self.join_editor(p, s, r),
            Front::Song => self.song_map(p, s, r),
            Front::Curve => self.curve_panel(p, s, r, bh),
            Front::Order => self.order_panel(p, s, r, bh),
            Front::Check => self.check_panel(p, s, r, bh),
        }
    }

    fn curve_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, bh: f32) {
        let Some(st) = self.set().cloned() else { return };
        p.text(r.x, r.y + 16.0, HEAD, "Energy curve");
        p.text_in(r.x, r.y + 34.0, r.w - 70.0, SOFT, "Draw it with a finger, or start from a shape below");
        let g = Rect::new(r.x, r.y + 46.0, r.w, (r.h - 3.0 * (bh + 12.0) - 70.0).clamp(80.0, 220.0));
        self.desk.graph = g;
        let drawing = self.desk.drawing.clone();
        self.graph(p, &st, g, drawing.as_deref());
        let pts = drawing.unwrap_or_else(|| points(&st.shape));
        for (k, &v) in pts.iter().enumerate() {
            let (x, y) = (g.x + k as f32 / (DRAWN - 1) as f32 * g.w, g.y + g.h * (1.0 - f32::from(v) / 100.0));
            p.rect(x - 5.0, y - 5.0, 10.0, 10.0, 5.0, fade(TEXT, 0xc0));
        }
        hit(s, g, Target::Prepare(Prep::Draw));
        let on = |n: usize| match (&st.shape, n) {
            (Shape::WarmUp, 0) | (Shape::Peak, 1) | (Shape::CoolDown, 2) | (Shape::Journey, 3) => true,
            (Shape::Drawn(d), n) => n >= 4 && d.as_slice() == PRESETS[n].1,
            _ => false,
        };
        let items: Vec<(&str, bool, Prep)> =
            PRESETS.iter().enumerate().map(|(n, (l, _))| (*l, on(n), Prep::Shape(n as u8))).collect();
        let mut y = wrap(p, s, r, g.y + g.h + 12.0, bh, &items) + 12.0;
        p.text(r.x, y + bh * 0.5 + 4.0, LABEL, "LENGTH");
        let x = chips(p, s, r.x + 64.0, y, bh, &[("-", false, Prep::Minutes(-1))]);
        let now = self.worked.totals.seconds / 60.0;
        let words = if st.minutes == 0 {
            format!("none, {now:.0} min now")
        } else {
            format!("{} min, {now:.0} now", st.minutes)
        };
        p.text_in(x + 4.0, y + bh * 0.5 + 4.0, 136.0, BODY, &words);
        chips(p, s, x + 144.0, y, bh, &[("+", false, Prep::Minutes(1))]);
        y += bh + 12.0;
        wrap(
            p,
            s,
            r,
            y,
            bh,
            &[("AUTO ORDER TO THIS CURVE", false, Prep::Order), ("FILL TO LENGTH", false, Prep::Fill)],
        );
    }

    /// Rows of two lines from `r.y`, scrolled by the sheet; only whole rows are drawn.
    fn lines(&mut self, p: &mut Painter, r: Rect, rows: &[(String, String, u32)]) {
        let rh = 46.0;
        self.scroll[2] = self.scroll[2].min((rows.len() as f32 * rh - r.h).max(0.0));
        let first = (self.scroll[2] / rh) as usize;
        for (k, (head, more, ink)) in rows.iter().enumerate().skip(first) {
            let y = r.y + (k - first) as f32 * rh;
            if y + rh > r.y + r.h {
                break;
            }
            p.text_in(r.x, y + 16.0, r.w, Style { colour: *ink, ..BODY }, head);
            p.text_in(r.x, y + 32.0, r.w, SOFT, more);
        }
    }

    fn order_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, bh: f32) {
        let Some(rep) = self.desk.report.clone() else { return };
        p.text(r.x, r.y + 16.0, HEAD, "Auto order");
        let by = if rep.learnt { "with Flow's learnt transitions" } else { "by the maps alone" };
        let says = format!("Fit per song {:.0} before, {:.0} now, {by}", rep.before * 100.0, rep.after * 100.0);
        p.text_in(r.x, r.y + 34.0, r.w - 70.0, SOFT, &says);
        chips(p, s, r.x, r.y + 46.0, bh, &[("UNDO ORDER", false, Prep::Undo)]);
        let top = r.y + 56.0 + bh;
        let songs = self.set().map(|x| x.songs.clone()).unwrap_or_default();
        let rows: Vec<(String, String, u32)> = rep
            .why
            .iter()
            .enumerate()
            .map(|(k, why)| {
                let title = songs.get(k).map_or("", |x| x.title.as_str());
                (format!("{}. {title}", k + 1), why.clone(), TEXT)
            })
            .collect();
        self.lines(p, Rect::new(r.x, top, r.w, r.y + r.h - top), &rows);
    }

    fn check_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, bh: f32) {
        let issues = self.desk.health.clone().unwrap_or_default();
        let serious = issues.iter().filter(|i| i.serious).count();
        p.text(r.x, r.y + 16.0, HEAD, "Ready to export?");
        let says = match (issues.len(), serious) {
            (0, _) => "Every song is on hand, mapped and planned".to_string(),
            (n, 0) => format!("{n} to look at; the export works as it is"),
            (n, k) => format!("{k} of {n} would make the export wrong"),
        };
        p.text_in(r.x, r.y + 34.0, r.w - 70.0, SOFT, &says);
        let mut items = vec![
            (if serious > 0 { "EXPORT ANYWAY" } else { "EXPORT" }, serious == 0, Prep::ExportNow),
            ("CHECK AGAIN", false, Prep::Check),
        ];
        if issues.iter().any(|i| i.what.contains("not planned")) {
            items.push(("PLAN JOINS", false, Prep::PlanAll));
        }
        let top = wrap(p, s, r, r.y + 46.0, bh, &items) + 10.0;
        let rows: Vec<(String, String, u32)> = issues
            .iter()
            .map(|i| {
                let (ink, kind) = if i.serious { (RED, "must be fixed") } else { (AMBER, "worth a look") };
                (i.what.clone(), kind.into(), ink)
            })
            .collect();
        self.lines(p, Rect::new(r.x, top, r.w, r.y + r.h - top), &rows);
    }
}

#[cfg(test)]
mod tests {
    use super::super::SETS;
    use super::super::tests::{frame, spot, state, tap};
    use super::*;

    const SIDE: (f32, f32) = (2316.0 / 2.6, 1080.0 / 2.6);

    fn set_of(s: &mut State, p: &mut Painter, n: usize, size: (f32, f32)) {
        s.prepare_press(Prep::Section(SETS));
        s.prepare_press(Prep::NewSet);
        for k in 0..n {
            s.prepare_press(Prep::Gap(k));
            s.prepare_press(Prep::Offer(0));
        }
        s.prepare_press(Prep::CloseSheet);
        frame(s, p, size.0, size.1);
    }

    fn tall(s: &State, t: Prep) -> f32 {
        s.hits.iter().rev().find(|h| h.target == Target::Prepare(t)).map_or(0.0, |h| h.rect.h.min(h.rect.w))
    }

    #[test]
    fn every_set_is_in_the_column_and_a_delete_asks_first_and_comes_back() {
        let size = SIDE;
        let (mut s, mut p) = state(20, size.0, size.1);
        set_of(&mut s, &mut p, 2, size);
        for _ in 0..5 {
            s.prepare_press(Prep::NewSet);
        }
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(s.prepare.sets.sets.len(), 6);
        tap(&mut s, &mut p, Prep::OpenSet(0), size);
        assert_eq!(s.prepare.open, 0);
        assert!(tall(&s, Prep::OpenSet(0)) >= TOUCH - 0.01, "a set in the column is big enough");
        tap(&mut s, &mut p, Prep::Delete, size);
        assert_eq!(s.prepare.sets.sets.len(), 6, "the first press only asks");
        assert!(s.prepare.desk.armed);
        tap(&mut s, &mut p, Prep::Delete, size);
        assert_eq!(s.prepare.sets.sets.len(), 5);
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("UNDO DELETE")));
        tap(&mut s, &mut p, Prep::Undo, size);
        assert_eq!(s.prepare.sets.sets.len(), 6);
        assert_eq!((s.prepare.open, s.prepare.set().map(|x| x.songs.len())), (0, Some(2)), "the set is back, open");
        for t in [Prep::Duplicate, Prep::Delete, Prep::Import, Prep::Export, Prep::NewSet] {
            assert!(tall(&s, t) >= TOUCH - 0.01, "{t:?} is big enough to touch");
        }
    }

    #[test]
    fn a_curve_is_drawn_by_finger_picked_from_shapes_and_given_a_length() {
        let size = (1024.0, 768.0);
        let (mut s, mut p) = state(20, size.0, size.1);
        set_of(&mut s, &mut p, 4, size);
        tap(&mut s, &mut p, Prep::Curve, size);
        assert_eq!(s.prepare.desk.front, Some(Front::Curve));
        let g = s.prepare.desk.graph;
        assert!(g.w > 100.0 && g.h >= 110.0, "{g:?}");
        // From the left foot to the right top in one stroke.
        let (x0, y0) = (g.x + 1.0, g.y + g.h - 1.0);
        let (x1, y1) = (g.x + g.w - 1.0, g.y + 1.0);
        s.pointer_down(4, x0, y0);
        for k in 1..=12 {
            let t = k as f32 / 12.0;
            s.pointer_move(4, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
            frame(&mut s, &mut p, size.0, size.1);
        }
        s.pointer_up(4, y1);
        frame(&mut s, &mut p, size.0, size.1);
        let Shape::Drawn(d) = s.prepare.set().unwrap().shape.clone() else { panic!("drawn") };
        assert_eq!(d.len(), DRAWN);
        assert!(d[1] < 25 && d[DRAWN - 1] > 85 && d[1..].windows(2).all(|w| w[0] <= w[1] + 2), "{d:?}");
        s.prepare_press(Prep::Undo);
        assert!(!matches!(s.prepare.set().unwrap().shape, Shape::Drawn(_)), "the stroke is one step to undo");
        tap(&mut s, &mut p, Prep::Shape(4), size);
        assert_eq!(s.prepare.set().unwrap().shape, Shape::Drawn(PRESETS[4].1.to_vec()));
        tap(&mut s, &mut p, Prep::Minutes(1), size);
        tap(&mut s, &mut p, Prep::Minutes(1), size);
        assert_eq!(s.prepare.set().unwrap().minutes, 30);
        for n in 0..PRESETS.len() as u8 {
            assert!(tall(&s, Prep::Shape(n)) >= TOUCH, "preset {n} is big enough");
        }
        assert!(s.prepare.desk.drawing.is_none() && s.prepare.desk.stroke.is_none(), "the stroke ended");
    }

    #[test]
    fn every_join_is_planned_at_once_and_auto_order_says_why() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(30, size.0, size.1);
        set_of(&mut s, &mut p, 6, size);
        tap(&mut s, &mut p, Prep::PlanAll, size);
        let st = s.prepare.set().unwrap().clone();
        assert!(st.songs[..5].iter().all(|x| x.join.is_some()), "every join planned");
        assert!(s.toast.as_ref().is_some_and(|t| t.0.starts_with("5 joins planned")));
        tap(&mut s, &mut p, Prep::PlanAll, size);
        assert!(s.toast.as_ref().is_some_and(|t| t.0.starts_with("Every join")), "nothing left to plan");
        tap(&mut s, &mut p, Prep::Pin(2), size);
        let pinned = s.prepare.set().unwrap().songs[2].title.clone();
        tap(&mut s, &mut p, Prep::Order, size);
        let rep = s.prepare.desk.report.clone().expect("a report");
        assert_eq!(rep.why.len(), 6);
        assert!(rep.learnt, "Flow's weights were read");
        assert!(rep.after >= rep.before - 1e-4, "{rep:?}");
        assert_eq!(s.prepare.set().unwrap().songs[2].title, pinned);
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Undo)), "UNDO ORDER shown");
    }

    #[test]
    fn a_song_is_moved_by_its_handle_and_a_card_drag_scrolls() {
        let size = SIDE;
        let (mut s, mut p) = state(20, size.0, size.1);
        set_of(&mut s, &mut p, 3, size);
        let start: Vec<String> = s.prepare.set().unwrap().songs.iter().map(|x| x.title.clone()).collect();
        assert!(tall(&s, Prep::Handle(0)) >= 44.0, "the handle is big enough");
        let (x, y) = spot(&s, Prep::Handle(0));
        let below = s.prepare.places[2];
        s.pointer_down(3, x, y);
        for k in 1..=10 {
            s.pointer_move(3, x, y + (below.y + below.h - y) * k as f32 / 10.0);
            frame(&mut s, &mut p, size.0, size.1);
        }
        s.pointer_up(3, below.y + below.h);
        frame(&mut s, &mut p, size.0, size.1);
        let now: Vec<String> = s.prepare.set().unwrap().songs.iter().map(|x| x.title.clone()).collect();
        assert_eq!(now, vec![start[1].clone(), start[2].clone(), start[0].clone()]);
        s.prepare.drag(Prep::Item(1), 10.0, 10.0, (0.0, -40.0));
        assert!(s.prepare.moving.is_none(), "a card's own drag scrolls the journey");
    }

    #[test]
    fn bridge_says_what_it_did_fix_says_why_and_the_check_runs_before_export() {
        let size = (1366.0, 768.0);
        let (mut s, mut p) = state(30, size.0, size.1);
        set_of(&mut s, &mut p, 3, size);
        s.prepare.item = None;
        s.prepare_press(Prep::Bridge);
        assert!(s.toast.as_ref().is_some_and(|t| !t.0.contains("0 songs")), "{:?}", s.toast);
        s.prepare_press(Prep::Gap(1));
        s.prepare_press(Prep::Bridge);
        assert!(s.toast.as_ref().is_some_and(|t| !t.0.contains("0 songs") && !t.0.starts_with('0')), "{:?}", s.toast);
        frame(&mut s, &mut p, size.0, size.1);
        s.prepare.worked.flags = vec![set::Flag {
            at: 0,
            kind: Clash::Key,
            what: "a clash".into(),
            fix: "put a bridge song between".into(),
        }];
        s.prepare_press(Prep::Fix(0));
        assert_eq!(
            (s.prepare.gap, s.prepare.desk.fix.as_deref()),
            (Some(1), Some("a clash: put a bridge song between"))
        );
        s.prepare_press(Prep::Check);
        frame(&mut s, &mut p, size.0, size.1);
        let h = s.prepare.desk.health.clone().expect("checked");
        assert!(h.iter().any(|i| i.serious && i.what.contains("not on this device")), "{h:?}");
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::ExportNow)));
        // The suggestions stay a tab away while the check is in front.
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Front(0))), "SUGGEST tab");
        tap(&mut s, &mut p, Prep::Front(0), size);
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Offer(0))), "the offers again");
    }

    /// The Sets section's panels at the phone shapes, for eyes; written to /tmp/prep/.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_sets() {
        std::fs::create_dir_all("/tmp/prep").unwrap();
        let shapes = [("side", 2316.0, 1080.0, 2.6), ("desk", 1920.0, 1080.0, 1.0)];
        for (name, w, h, scale) in shapes {
            let size = (w / scale, h / scale);
            let (mut s, mut p) = state(40, size.0, size.1);
            set_of(&mut s, &mut p, 8, size);
            s.prepare_press(Prep::NewSet);
            s.prepare_press(Prep::NewSet);
            s.prepare_press(Prep::OpenSet(0));
            frame(&mut s, &mut p, size.0, size.1);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-journey"));
            for (t, what) in [(Prep::Curve, "curve"), (Prep::Order, "order"), (Prep::Check, "check")] {
                s.prepare_press(t);
                frame(&mut s, &mut p, size.0, size.1);
                super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-{what}"));
            }
        }
    }
}
