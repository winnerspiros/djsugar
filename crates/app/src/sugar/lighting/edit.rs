//! Placing lights on the stage by hand: a tap picks, a drag on a handle moves, lifts, turns, tips or sizes,
//! a hold or right click opens the thing's menu (its model, its real output, every channel it has), and the
//! keys nudge it. Every step can be undone and is kept.

use djsugar_light::fixture::Function;
use djsugar_light::place::{self, Model, Pose};
use djsugar_light::special::Kind as Fx;
use djsugar_light::stage::Camera;
use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use super::plan::{self, Plan};
use super::{ACCENT, AMBER, BODY, DIM, EDGE, LABEL, Lx, RED, SOFT, TEXT, TITLE, TOUCH, chip, chip_width, fade, panel};
use crate::lights::spots::{Grab, Grip, Menu, Obj, Thing};
use crate::state::{Key, Mods, State, Target};
use crate::sugar::stage3d::{self, gizmo};

/// What a press in a thing's menu, or the add menu, asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Tab(u8),
    /// The model it is drawn as, by its place in the offered list.
    Model(u8),
    Identify,
    Duplicate,
    Delete,
    /// A channel of the bound fixture, held at the value dragged to.
    Level(u16),
    /// A held channel let go back to the show.
    Free(u16),
    /// The control page's rows stepped on.
    Rows(i8),
    Universe(i8),
    Address(i16),
    NextMode,
    /// Turned a step either way, sized a step either way, and stood straight at its own size.
    Turn(i8),
    Size(i8),
    Upright,
    Snap,
    Close,
    /// The add menu: opened, a starter fixture, an effect kind, the lamp search.
    Add,
    AddFixture(u8),
    AddFx(u8),
    AddLamp,
    /// The picker's shelf, a screen kind, a piece of gear by its place in every kind, and a room layout.
    Shelf(u8),
    AddScreen(u8),
    AddGear(u16),
    Layout(u8),
    /// The gear's binding stepped either way.
    Bind(i8),
    /// One of the gear's knobs stepped, by its place in its knobs.
    Knob(u8, i8),
    Flip,
    Limit,
    SuggestDelay,
    /// The headphones' cue: a deck cued or not, the cue mix, split cue and level.
    Cue(u8),
    HeadMix(i8),
    HeadSplit,
    HeadLevel(i8),
    /// The microphone's gain and talkover.
    MicGain(i8),
    Talkover,
}

/// Rows of channels the control page shows at once.
const ROWS: usize = 6;
const MENU_W: f32 = 380.0;

/// The menu's pages: what it looks like, what it is wired to, and what it does.
const TABS: [&str; 3] = ["LOOK", "OUTPUT", "CONTROL"];

/// The effect kinds the add menu offers, in order.
pub(super) const FX: [Fx; 6] = [Fx::Laser, Fx::Strobe, Fx::Hazer, Fx::Flame, Fx::Spark, Fx::Confetti];

/// The models offered for a thing: what a fixture, a lamp or a device can be shown as.
pub fn models(o: Obj) -> &'static [Model] {
    match o {
        Obj::Fixture(_) => &place::DMX,
        Obj::Lamp(_) => &place::LAMPS,
        Obj::Fx(_) => &place::SPECIAL,
        Obj::Screen(_) => &[Model::Screen],
        Obj::Gear(_) => &place::GEAR,
    }
}

/// How the stage is seen now: from above on the plan, or through the 3D eye.
enum View {
    Flat(Plan),
    Deep(Camera),
}

impl State {
    fn stage_rect(&self) -> Option<Rect> {
        self.rect_of(Target::Light(Lx::Stage))
    }

    fn stage_view(&self) -> Option<(Rect, View)> {
        let r = self.stage_rect()?;
        let l = &self.lights;
        let venue = l.venue();
        let v =
            if l.flat { View::Flat(Plan::new(r, &venue)) } else { View::Deep(stage3d::eye(&venue, l.orbit, l.zoom)) };
        Some((r, v))
    }

    /// The floor point under a touch at the height `h`.
    fn floor_under(&self, r: Rect, v: &View, (x, y): (f32, f32), h: f32) -> Option<[f32; 3]> {
        match v {
            View::Flat(pl) => Some(pl.from(x, y, h)),
            View::Deep(cam) => {
                let ray = cam.ray(x - r.x, y - r.y, r.w as u32, r.h as u32);
                let (o, d) = ray;
                if d[1].abs() < 1e-4 {
                    return None;
                }
                let t = (h - o[1]) / d[1];
                (t > 0.0).then(|| [o[0] + d[0] * t, h, o[2] + d[2] * t])
            }
        }
    }

    /// The floor under a point of the stage, given from its corner.
    pub(super) fn stage_floor(&self, at: (f32, f32)) -> Option<[f32; 3]> {
        let (r, v) = self.stage_view()?;
        self.floor_under(r, &v, (r.x + at.0, r.y + at.1), 0.0)
    }

    /// A touch on the stage: a handle of the picked thing takes hold, another thing is picked and held to
    /// move, empty floor lets go of the pick (and in 3D turns the eye as it drags).
    pub(crate) fn stage_press(&mut self, x: f32, y: f32) {
        let Some((r, v)) = self.stage_view() else { return };
        self.lights.menu = None;
        let things = self.lights.things();
        let held = self.lights.sel.and_then(|o| things.iter().find(|t| t.obj == o)).and_then(|t| {
            let g = match &v {
                View::Flat(pl) => plan::grip_at(pl, t, (x, y)),
                View::Deep(cam) => gizmo::grip_at(r, cam, t, (x, y)),
            };
            g.map(|g| (g, *t))
        });
        let held = held.or_else(|| {
            let o = match &v {
                View::Flat(pl) => plan::pick(pl, &things, (x, y)),
                View::Deep(cam) => gizmo::pick(r, cam, &things, (x, y)),
            }?;
            self.lights.select(Some(o));
            things.iter().find(|t| t.obj == o).map(|t| (Grip::Move, *t))
        });
        match held {
            Some((grip, t)) => {
                let hit = self.floor_under(r, &v, (x, y), t.at[1]);
                self.lights.grip = Some(Grab { grip, start: (x, y), at: t.at, pose: t.pose, hit, marked: false });
            }
            None => {
                self.lights.select(None);
                self.lights.grip = None;
            }
        }
    }

    /// A drag on the stage with a handle held: the thing follows, on the grid and truss while snapping.
    pub(crate) fn stage_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(g) = self.lights.grip else { return false };
        let Some(o) = self.lights.sel else { return false };
        let Some((r, v)) = self.stage_view() else { return false };
        if !g.marked {
            if (x - g.start.0).hypot(y - g.start.1) < 4.0 {
                return true;
            }
            self.lights.mark_stage();
            self.lights.grip = Some(Grab { marked: true, ..g });
        }
        let hit = self.floor_under(r, &v, (x, y), g.at[1]);
        let pxpm = match &v {
            View::Flat(pl) => pl.k,
            View::Deep(cam) => gizmo::per_metre(r, cam, g.at),
        };
        let l = &mut self.lights;
        let (mut at, pose) = crate::lights::spots::dragged(&g, (x, y), hit, pxpm, l.snap);
        if g.grip == Grip::Move {
            at = l.snapped(o, at);
        }
        l.put(o, at, pose);
        true
    }

    /// The touch lifted: a step taken is kept.
    pub(crate) fn stage_release(&mut self) {
        if let Some(g) = self.lights.grip.take()
            && g.marked
        {
            self.lights.keep_stage();
        }
    }

    /// Held or right clicked on the stage: the thing there opens its menu; on empty floor, the add menu.
    pub(crate) fn stage_hold(&mut self, x: f32, y: f32) {
        let Some((r, v)) = self.stage_view() else { return };
        self.lights.grip = None;
        let things = self.lights.things();
        let o = match &v {
            View::Flat(pl) => plan::pick(pl, &things, (x, y)),
            View::Deep(cam) => gizmo::pick(r, cam, &things, (x, y)),
        };
        let at = (x - r.x, y - r.y);
        match o {
            Some(o) => {
                self.lights.select(Some(o));
                self.lights.menu = Some(Menu { obj: o, at, tab: 0, first: 0 });
            }
            None => self.lights.adding_at = Some(at),
        }
    }

    /// The keys on the stage with a thing picked: arrows move it a grid step (with Shift, up and down), R and
    /// Shift+R turn it, S and Shift+S size it, Delete takes it out, D duplicates, F finds it in the room.
    pub(crate) fn stage_key(&mut self, key: Key, m: Mods) -> bool {
        if self.lights.adding_at.is_some() && self.view == crate::state::View::Light {
            return self.picker_key(key);
        }
        let l = &mut self.lights;
        let page_shows = l.page == 4 || l.flat;
        let Some(o) = l.sel.filter(|_| page_shows && self.view == crate::state::View::Light) else { return false };
        let step = crate::lights::spots::GRID;
        let nudge = |dx: f32, dy: f32, dz: f32| move |at: [f32; 3], p: Pose| ([at[0] + dx, at[1] + dy, at[2] + dz], p);
        let turn = if m.shift { -crate::lights::spots::TURN_STEP } else { crate::lights::spots::TURN_STEP };
        let size = if m.shift { 1.0 / 1.1 } else { 1.1 };
        l.mark_stage();
        match key {
            Key::Left => l.repose(nudge(-step, 0.0, 0.0)),
            Key::Right => l.repose(nudge(step, 0.0, 0.0)),
            Key::Up if m.shift => l.repose(nudge(0.0, step, 0.0)),
            Key::Down if m.shift => l.repose(nudge(0.0, -step, 0.0)),
            Key::Up => l.repose(nudge(0.0, 0.0, -step)),
            Key::Down => l.repose(nudge(0.0, 0.0, step)),
            Key::Char('r' | 'R') => l.repose(|at, p| (at, p.yawed(turn))),
            Key::Char('s' | 'S') => l.repose(|at, p| (at, p.scaled(size))),
            Key::Char('d' | 'D') if !m.ctrl => {
                l.duplicate_selected();
            }
            Key::Char('f' | 'F') => l.identify_selected(),
            Key::Delete | Key::Backspace => l.delete_selected(),
            _ => {
                l.undo.pop();
                return false;
            }
        }
        let _ = o;
        l.keep_stage();
        true
    }

    /// A press in a thing's menu or the add menu.
    pub(crate) fn act(&mut self, a: Act) {
        let l = &mut self.lights;
        let menu = l.menu;
        let o = menu.map(|m| m.obj).or(l.sel);
        match a {
            Act::Tab(n) => l.menu = menu.map(|m| Menu { tab: n, first: 0, ..m }),
            Act::Rows(d) => {
                let n = o.and_then(|o| fixture_channels(l, o)).unwrap_or(0);
                l.menu = menu.map(|m| {
                    let top = n.saturating_sub(ROWS) as i32;
                    Menu { first: (i32::from(m.first) + i32::from(d) * ROWS as i32).clamp(0, top) as u16, ..m }
                });
            }
            Act::Model(k) => {
                let Some(o) = o else { return };
                let Some(&model) = models(o).get(usize::from(k)) else { return };
                l.mark_stage();
                l.repose(|at, p| (at, Pose { model: Some(model), ..p }));
                l.keep_stage();
            }
            Act::Identify => l.identify_selected(),
            Act::Duplicate => {
                if l.duplicate_selected() {
                    let sel = l.sel;
                    l.menu = menu.zip(sel).map(|(m, o)| Menu { obj: o, ..m });
                }
            }
            Act::Delete => l.delete_selected(),
            Act::Free(ch) => l.hold_channel(ch, None),
            Act::Level(_) => {}
            Act::Universe(_) | Act::Address(_) if !matches!(o, Some(Obj::Fixture(_))) => {}
            Act::Universe(d) => {
                l.mark();
                l.shift(i32::from(d), 0);
                l.keep();
            }
            Act::Address(d) => {
                l.mark();
                l.shift(0, i32::from(d));
                l.keep();
            }
            Act::NextMode => {
                let Some(Obj::Fixture(i)) = o else { return };
                l.mark();
                if let Some(f) = l.patch.fixtures.get_mut(usize::from(i)) {
                    f.mode = (f.mode + 1) % f.definition.modes.len().max(1);
                }
                l.holds.retain(|h| h.0 != i);
                l.keep();
            }
            Act::Turn(d) => {
                l.mark_stage();
                l.repose(|at, p| (at, p.yawed(f32::from(d) * crate::lights::spots::TURN_STEP)));
                l.keep_stage();
            }
            Act::Size(d) => {
                l.mark_stage();
                l.repose(|at, p| (at, p.scaled(1.1f32.powi(i32::from(d)))));
                l.keep_stage();
            }
            Act::Upright => {
                l.mark_stage();
                l.repose(|at, p| (at, Pose { model: p.model, ..Pose::default() }));
                l.keep_stage();
            }
            Act::Snap => l.snap = !l.snap,
            Act::Close => {
                l.menu = None;
                l.adding_at = None;
                l.query.clear();
            }
            Act::Add => l.adding_at = Some(l.adding_at.unwrap_or((40.0, 40.0))),
            Act::AddFixture(n) => {
                l.mark();
                let at = l.next_spot();
                let i = l.add_starter(usize::from(n), at, 0);
                l.adding_at = None;
                l.select(Some(Obj::Fixture(i as u16)));
                l.keep_stage();
            }
            Act::AddFx(n) => {
                l.mark();
                let i = l.sfx.add(FX[usize::from(n) % FX.len()]);
                l.sfx.save();
                l.adding_at = None;
                l.select(Some(Obj::Fx(i as u16)));
            }
            Act::AddLamp => {
                l.adding_at = None;
                l.page = 1;
            }
            other => self.room_act(other),
        }
    }

    /// A drag on a channel's bar: the channel is held at that share of its range.
    pub(crate) fn act_at(&mut self, a: Act, u: f32) {
        if let Act::Level(ch) = a {
            self.lights.hold_channel(ch, Some((u.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
}

/// How many channels the fixture `o` has in its mode.
fn fixture_channels(l: &crate::lights::Lights, o: Obj) -> Option<usize> {
    let Obj::Fixture(i) = o else { return None };
    Some(l.patch.fixtures.get(usize::from(i))?.mode().channels.len())
}

pub(super) fn act_chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, a: Act) {
    chip(p, s, r, label, on, ACCENT, Lx::Thing(a));
}

/// A short line in the menu: a label on the left, its value on the right.
pub(super) fn row(p: &mut Painter, x: f32, y: f32, w: f32, name: &str, value: &str) {
    p.text(x, y, SOFT, name);
    let vw = p.text_width(BODY, value);
    p.text_in(x + w - vw.min(w * 0.6), y, w * 0.6, BODY, value);
}

/// What a channel's job is called.
fn function_name(f: Function) -> &'static str {
    use Function::*;
    match f {
        Dimmer => "Dimmer",
        Red => "Red",
        Green => "Green",
        Blue => "Blue",
        White => "White",
        Amber => "Amber",
        Uv => "UV",
        Cyan => "Cyan",
        Magenta => "Magenta",
        Yellow => "Yellow",
        ColorTemperature => "Colour temperature",
        ColorWheel => "Colour wheel",
        Pan => "Pan",
        Tilt => "Tilt",
        PanTiltSpeed => "Pan/tilt speed",
        Strobe => "Strobe",
        Shutter => "Shutter",
        Gobo => "Gobo",
        GoboRotation => "Gobo rotation",
        Prism => "Prism",
        Zoom => "Zoom",
        Focus => "Focus",
        Iris => "Iris",
        Frost => "Frost",
        Effect => "Effect",
        EffectSpeed => "Effect speed",
        Speed => "Speed",
        Fog => "Fog",
        Fan => "Fan",
        Control => "Control",
        Other => "Channel",
    }
}

/// The colour a channel's bar is drawn in: its own for colours, the accent for the rest.
fn function_colour(f: Function) -> u32 {
    use Function::*;
    match f {
        Red => rgb(0xff4a4a),
        Green => rgb(0x45e07a),
        Blue => rgb(0x4a8cff),
        White | ColorTemperature => rgb(0xe8ecf2),
        Amber => rgb(0xffa830),
        Uv => rgb(0x9a5cff),
        Cyan => rgb(0x40e0f0),
        Magenta => rgb(0xff50d0),
        Yellow => rgb(0xffe040),
        Strobe | Shutter => rgb(0xf2f4f8),
        Fog | Fan => rgb(0xa8b0c0),
        _ => ACCENT,
    }
}

/// Draws the stage's own controls: the add button and the snap switch, the picked thing's name and place, its
/// menu when open, and the add menu.
pub(super) fn overlay(p: &mut Painter, s: &mut State, r: Rect) {
    let w = chip_width(p, "+ ADD");
    act_chip(p, s, Rect::new(r.x + 8.0, r.y + 8.0, w, TOUCH), "+ ADD", s.lights.adding_at.is_some(), Act::Add);
    let sw = chip_width(p, "SNAP");
    act_chip(p, s, Rect::new(r.x + 14.0 + w, r.y + 8.0, sw, TOUCH), "SNAP", s.lights.snap, Act::Snap);
    if let Some(t) = s.lights.sel.and_then(|o| s.lights.thing(o)) {
        let name = s.lights.thing_name(t.obj);
        let x = r.x + 22.0 + w + sw;
        let line = format!("{:.1} m up · {:.0}° · {:.0}%", t.at[1], t.pose.yaw.to_degrees(), t.pose.scale * 100.0);
        p.text_in(x, r.y + 28.0, r.w * 0.4, LABEL, &name);
        p.text_in(x, r.y + 46.0, r.w * 0.4, SOFT, &line);
    }
    // Menus get a layer of their own, so the words of the chips under them do not show through.
    if let Some(m) = s.lights.menu {
        p.layer();
        menu(p, s, r, m);
    } else if let Some(at) = s.lights.adding_at {
        p.layer();
        super::room::picker(p, s, box_at(r, at, MENU_W + 160.0, 520.0));
    }
}

pub(super) fn box_at(r: Rect, at: (f32, f32), w: f32, h: f32) -> Rect {
    let x = (r.x + at.0 + 12.0).min(r.x + r.w - w - 8.0).max(r.x + 8.0);
    let y = (r.y + at.1 - 20.0).min(r.y + r.h - h - 8.0).max(r.y + 8.0);
    Rect::new(x, y, w.min(r.w - 16.0), h.min(r.h - 16.0))
}

fn menu(p: &mut Painter, s: &mut State, r: Rect, m: Menu) {
    let Some(t) = s.lights.thing(m.obj) else { return };
    let b = box_at(r, m.at, MENU_W, 470.0);
    panel(p, b, "");
    let (x, w) = (b.x + 14.0, b.w - 28.0);
    let name = s.lights.thing_name(m.obj);
    p.text_in(x, b.y + 28.0, w - TOUCH, TITLE, &name);
    let kind = match m.obj {
        Obj::Fixture(_) => "DMX fixture",
        Obj::Lamp(_) => "Home lamp",
        Obj::Fx(_) => "Effect machine",
        Obj::Screen(_) => "Screen",
        Obj::Gear(i) => s.lights.room.get(usize::from(i)).map_or("Gear", |g| g.kind.name()),
    };
    p.text(x, b.y + 46.0, SOFT, &format!("{kind} · shown as {}", t.model.label()));
    act_chip(p, s, Rect::new(b.x + b.w - TOUCH - 6.0, b.y + 6.0, TOUCH, TOUCH), "×", false, Act::Close);
    let tabs = if matches!(m.obj, Obj::Fixture(_) | Obj::Gear(_)) { 3 } else { 2 };
    let tw = (w - 6.0 * (tabs - 1) as f32) / tabs as f32;
    let ty = b.y + 58.0;
    for (k, &label) in TABS.iter().enumerate().take(tabs) {
        act_chip(
            p,
            s,
            Rect::new(x + k as f32 * (tw + 6.0), ty, tw, TOUCH - 8.0),
            label,
            m.tab == k as u8,
            Act::Tab(k as u8),
        );
    }
    let body = Rect::new(x, ty + TOUCH + 2.0, w, b.y + b.h - (ty + TOUCH + 2.0) - TOUCH - 18.0);
    match m.tab {
        0 => look_page(p, s, body, &t),
        1 => output_page(p, s, body, &t),
        _ if matches!(t.obj, Obj::Gear(_)) => super::room::control_page(p, s, body, &t),
        _ => control_page(p, s, body, &t, m.first),
    }
    let ay = b.y + b.h - TOUCH - 10.0;
    let aw = (w - 12.0) / 3.0;
    act_chip(p, s, Rect::new(x, ay, aw, TOUCH), "IDENTIFY", false, Act::Identify);
    act_chip(p, s, Rect::new(x + aw + 6.0, ay, aw, TOUCH), "DUPLICATE", false, Act::Duplicate);
    let del = Rect::new(x + 2.0 * (aw + 6.0), ay, aw, TOUCH);
    chip(p, s, del, "DELETE", false, RED, Lx::Thing(Act::Delete));
    p.rect(del.x + 10.0, del.y + del.h - 4.0, del.w - 20.0, 2.0, 1.0, fade(RED, 0x90));
}

fn look_page(p: &mut Painter, s: &mut State, r: Rect, t: &Thing) {
    let list = models(t.obj);
    let cw = (r.w - 12.0) / 3.0;
    let shown = Rect::new(r.x, r.y, r.w, 0.0);
    let _ = shown;
    for (i, m) in list.iter().enumerate() {
        let c = Rect::new(r.x + (i % 3) as f32 * (cw + 6.0), r.y + (i / 3) as f32 * 40.0, cw, 34.0);
        act_chip(p, s, c, m.label(), *m == t.model, Act::Model(i as u8));
    }
    let y = r.y + list.len().div_ceil(3) as f32 * 40.0 + 6.0;
    let bw = (r.w - 18.0) / 4.0;
    for (k, (label, a)) in
        [("⟲ 15°", Act::Turn(-1)), ("15° ⟳", Act::Turn(1)), ("SMALLER", Act::Size(-1)), ("BIGGER", Act::Size(1))]
            .into_iter()
            .enumerate()
    {
        act_chip(p, s, Rect::new(r.x + k as f32 * (bw + 6.0), y, bw, 36.0), label, false, a);
    }
    if y + 80.0 < r.y + r.h {
        act_chip(p, s, Rect::new(r.x, y + 42.0, r.w, 34.0), "STAND STRAIGHT", false, Act::Upright);
    }
}

fn output_page(p: &mut Painter, s: &mut State, r: Rect, t: &Thing) {
    let (x, w) = (r.x, r.w);
    let mut y = r.y + 16.0;
    let l = &s.lights;
    match t.obj {
        Obj::Fixture(i) => {
            let Some(f) = l.patch.fixtures.get(usize::from(i)) else { return };
            let footprint = f.footprint();
            let (lib, mode, uni, addr) = (f.definition.name.clone(), f.mode().name.clone(), f.universe, f.address);
            let clash = l.patch.fixtures.iter().enumerate().any(|(k, g)| {
                k != usize::from(i)
                    && g.universe == uni
                    && g.address < addr + footprint
                    && addr < g.address + g.footprint()
            });
            row(p, x, y, w, "Library", &lib);
            y += 22.0;
            row(p, x, y, w, "Mode", &format!("{mode} · {footprint} ch"));
            y += 22.0;
            row(p, x, y, w, "Channels", &format!("{addr} to {}", addr + footprint - 1));
            y += 14.0;
            let step = |p: &mut Painter, s: &mut State, y: f32, name: &str, value: String, minus: Act, plus: Act| {
                p.text(x, y + 24.0, LABEL, name);
                let bx = x + w - 3.0 * 52.0;
                act_chip(p, s, Rect::new(bx, y, 48.0, 36.0), "−", false, minus);
                theme_centred(p, Rect::new(bx + 52.0, y, 48.0, 36.0), &value);
                act_chip(p, s, Rect::new(bx + 104.0, y, 48.0, 36.0), "+", false, plus);
            };
            step(p, s, y, "UNIVERSE", format!("{}", uni + 1), Act::Universe(-1), Act::Universe(1));
            y += 42.0;
            step(p, s, y, "ADDRESS", format!("{addr}"), Act::Address(-1), Act::Address(1));
            y += 42.0;
            act_chip(p, s, Rect::new(x, y, w, 36.0), "NEXT MODE", false, Act::NextMode);
            y += 54.0;
            if clash {
                p.text_in(x, y, w, super::Style { colour: AMBER, ..SOFT }, "Shares channels with another fixture");
            } else {
                p.text_in(x, y, w, SOFT, "Sent on this universe's interface");
            }
        }
        Obj::Lamp(i) => {
            let set = l.sets.get(usize::from(i));
            let brand = l.brands.get(usize::from(i)).map_or("Lamp", |&b| crate::lights::brand_name(b));
            row(p, x, y, w, "Device", brand);
            y += 22.0;
            row(p, x, y, w, "Name", set.map_or("", |s| s.name.as_str()));
            y += 22.0;
            row(p, x, y, w, "Zones", &format!("{}", t.zones.1.max(1)));
            y += 22.0;
            let tail = if t.model == Model::Phone { "This phone's own torch" } else { "Driven over the home network" };
            p.text_in(x, y, w, SOFT, tail);
        }
        Obj::Fx(i) => {
            let Some(d) = l.sfx.engine.devices().get(usize::from(i)) else { return };
            row(p, x, y, w, "Kind", d.kind.label());
            y += 22.0;
            row(p, x, y, w, "Universe", &format!("{}", d.universe + 1));
            y += 22.0;
            row(p, x, y, w, "Address", &format!("{} · {} ch", d.address, d.channels.len()));
            y += 22.0;
            let armed = if d.armed { "Armed: fires from its pad" } else { "Safe: arm it on the FX page first" };
            p.text_in(x, y, w, super::Style { colour: if d.armed { AMBER } else { DIM }, ..SOFT }, armed);
        }
        Obj::Screen(i) => super::room::screen_output(p, x, y, w, usize::from(i)),
        Obj::Gear(i) => super::room::output_page(p, s, r, usize::from(i)),
    }
    let _ = (EDGE, TEXT);
}

pub(super) fn theme_centred(p: &mut Painter, r: Rect, text: &str) {
    crate::theme::centred(p, r, BODY, text);
}

fn control_page(p: &mut Painter, s: &mut State, r: Rect, t: &Thing, first: u16) {
    let Obj::Fixture(i) = t.obj else { return };
    let l = &s.lights;
    let Some(f) = l.patch.fixtures.get(usize::from(i)) else { return };
    let chans: Vec<(String, Function, Option<String>, u8, bool)> = f
        .mode()
        .channels
        .iter()
        .enumerate()
        .skip(usize::from(first))
        .take(ROWS)
        .map(|(k, c)| {
            let v = l.sent(usize::from(i), k);
            let range = c
                .ranges
                .iter()
                .find(|g| (g.from..=g.to).contains(&v))
                .map(|g| g.label.clone())
                .filter(|s| !s.is_empty());
            let held = l.holds.iter().any(|h| h.0 == i && usize::from(h.1) == k);
            let name = if c.name.is_empty() { function_name(c.function).to_string() } else { c.name.clone() };
            (name, c.function, range, v, held)
        })
        .collect();
    let total = f.mode().channels.len();
    let rh = ((r.h - 40.0) / ROWS as f32).min(46.0);
    for (n, (name, func, range, v, held)) in chans.iter().enumerate() {
        let k = usize::from(first) + n;
        let y = r.y + n as f32 * rh;
        p.text_in(r.x, y + 14.0, r.w * 0.55, LABEL, &format!("{} {name}", k + 1));
        let right = format!("{}{v}", range.as_ref().map_or(String::new(), |g| format!("{g} · ")));
        let rw = p.text_width(SOFT, &right).min(r.w * 0.45);
        p.text_in(r.x + r.w - rw - if *held { 40.0 } else { 0.0 }, y + 14.0, r.w * 0.45, SOFT, &right);
        let bar = Rect::new(r.x, y + 20.0, r.w - if *held { 40.0 } else { 0.0 }, (rh - 26.0).max(12.0));
        let c = function_colour(*func);
        p.rect(bar.x, bar.y, bar.w, bar.h, bar.h * 0.5, rgb(0x1a1c22));
        p.rect(
            bar.x,
            bar.y,
            bar.w * f32::from(*v) / 255.0,
            bar.h,
            bar.h * 0.5,
            fade(c, if *held { 0xff } else { 0x90 }),
        );
        p.outlined(bar.x, bar.y, bar.w, bar.h, bar.h * 0.5, 0, 1.0, EDGE);
        crate::sugar::hit(
            s,
            Rect::new(bar.x, bar.y - 6.0, bar.w, bar.h + 12.0),
            Target::Light(Lx::Thing(Act::Level(k as u16))),
        );
        if *held {
            act_chip(p, s, Rect::new(r.x + r.w - 34.0, bar.y - 8.0, 34.0, 34.0), "×", false, Act::Free(k as u16));
        }
    }
    let y = r.y + r.h - 34.0;
    if total > ROWS {
        p.text(r.x, y + 22.0, SOFT, &format!("{}–{} of {total}", first + 1, (usize::from(first) + ROWS).min(total)));
        act_chip(p, s, Rect::new(r.x + r.w - 104.0, y, 48.0, 34.0), "▲", false, Act::Rows(-1));
        act_chip(p, s, Rect::new(r.x + r.w - 52.0, y, 48.0, 34.0), "▼", false, Act::Rows(1));
    } else {
        p.text(r.x, y + 22.0, SOFT, "Drag a bar to hold it over the show");
    }
}

/// The plan of the stage, with every thing where it stands.
pub(super) fn draw_plan(p: &mut Painter, s: &State, r: Rect, t: f32) {
    let l = &s.lights;
    let venue = l.venue();
    let pl = Plan::new(r, &venue);
    let things = l.things();
    let lamps = l.lamp_looks();
    let beams = djsugar_light::stage::beams(&l.patch, &l.looks, t);
    let fx = l.sfx.engine.state(crate::clock::now());
    let shown: Vec<plan::Shown> = things
        .iter()
        .map(|th| match th.obj {
            Obj::Fixture(i) => {
                beams.get(usize::from(i)).map_or(plan::Shown { color: [1.0; 3], level: 0.0, pool: None }, |b| {
                    let pool = (b.dir[1] < -0.01).then(|| {
                        let len = -b.origin[1] / b.dir[1];
                        ([b.origin[0] + b.dir[0] * len, 0.0, b.origin[2] + b.dir[2] * len], 0.1 + len * b.spread.tan())
                    });
                    plan::Shown { color: b.color, level: b.level, pool }
                })
            }
            Obj::Lamp(_) => {
                let look = lamps.get(usize::from(th.zones.0)).copied().unwrap_or_default();
                let pool = Some(([th.at[0], 0.0, th.at[2]], th.at[1].max(0.6) * 0.8));
                plan::Shown { color: look.color, level: look.dimmer, pool }
            }
            Obj::Fx(i) => {
                let on = fx.get(usize::from(i)).is_some_and(|f| f.armed && !l.sfx.engine.killed());
                let level = fx.get(usize::from(i)).map_or(0.0, |f| if on { f.level } else { 0.0 });
                plan::Shown { color: [1.0; 3], level, pool: None }
            }
            Obj::Screen(_) | Obj::Gear(_) => plan::Shown { color: [1.0; 3], level: 0.0, pool: None },
        })
        .collect();
    let truss = crate::lights::spots::truss(&venue, &l.patch.fixtures);
    plan::draw(p, &pl, &venue, &things, &shown, l.sel, &truss);
    super::screens::plan(p, r);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_thing_is_offered_models_of_its_own_sort() {
        assert!(models(Obj::Fixture(0)).contains(&Model::Spot));
        assert!(models(Obj::Lamp(0)).contains(&Model::Strip) && !models(Obj::Lamp(0)).contains(&Model::Spot));
        assert!(models(Obj::Fx(0)).contains(&Model::Smoke));
    }

    #[test]
    fn every_channel_job_has_a_plain_name() {
        for f in [Function::Pan, Function::Gobo, Function::Fog, Function::Other] {
            assert!(!function_name(f).is_empty());
        }
    }
}
