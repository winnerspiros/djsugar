//! The Lighting mode: the rig's fixtures, chosen from the library or imported, and their patch; the live
//! controls; the stage in 3D (or from above) with each beam in the colour it sends; where the frames go; and
//! the everyday lamps found on the network, each paired its own way.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{fade, hit};
use crate::lights::{
    Library, Lights, MiStep, Mode, Part, Preset, SCENES, STARTERS, Typing, action, asks, brand_name, hint, hue, moves,
};
use crate::state::{State, Target};
use crate::theme;
use djsugar_light::fixture::Kind;
use djsugar_light::home::{Brand, Lamp};
use djsugar_light::patch::Look;

const TEXT: u32 = theme::TEXT;
const DIM: u32 = rgb(0x9aa3b2);
/// The console's palette: charcoal panels, a cyan accent, green and red for state.
const ACCENT: u32 = rgb(0x1ec8f0);
const BG: u32 = rgb(0x111318);
const PANEL_TOP: u32 = rgb(0x23262d);
const PANEL_LOW: u32 = rgb(0x1a1c22);
const EDGE: u32 = rgb(0x323743);
const GREEN: u32 = rgb(0x3ddc84);
const AMBER: u32 = rgb(0xffb020);
const RED: u32 = rgb(0xff4d5a);
const INK: u32 = rgb(0x07131a);
const LABEL: Style = Style::new(13.0, Weight::Bold, DIM);
const BODY: Style = Style::new(14.0, Weight::Regular, TEXT);
const SOFT: Style = Style::new(13.0, Weight::Regular, DIM);
const TITLE: Style = Style::new(18.0, Weight::Bold, TEXT);
/// The least a finger is given, in points.
const TOUCH: f32 = 48.0;
/// The setup pages in the order the wizard walks them.
const PAGES: [&str; 8] = ["INTERFACES", "LAMPS", "FIXTURES", "PATCH", "STAGE", "SETTINGS", "FX", "GEAR"];
const MODES: [(&str, Mode); 3] = [("AUTO", Mode::Auto), ("MANUAL", Mode::Manual), ("HYBRID", Mode::Hybrid)];
/// Colours a pad sets, as hue and saturation.
const COLOURS: [(f32, f32); 8] =
    [(0.0, 1.0), (0.08, 1.0), (0.15, 1.0), (0.33, 1.0), (0.5, 1.0), (0.62, 1.0), (0.8, 1.0), (0.0, 0.0)];
/// Strobe pads: off, then slow to fast.
const STROBES: [(&str, f32); 4] = [("NO STROBE", 0.0), ("STROBE 1/2", 0.25), ("STROBE 1/4", 0.5), ("STROBE 1/8", 0.85)];
const TOP: f32 = TOUCH + 8.0;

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
    /// Lets go of every held control, so hybrid's show comes back whole.
    Free,
    Scene(u8),
    Fixture(u16),
    /// A fixture's group, stepped on a tap.
    GroupOf(u16),
    /// Which group the hands act on: 0 all, then each group.
    Only(u8),
    NewGroup,
    /// Names the group the hands act on anew.
    Rename,
    /// A starter fixture.
    Add(u8),
    Remove,
    /// Universe and address steps of the picked fixture.
    Move(i8, i16),
    /// A channel of the patch grid: the picked fixture starts there.
    Cell(u16),
    Stage,
    /// A press in the stage's own menus.
    Thing(edit::Act),
    Flat,
    /// A camera preset of the 3D stage.
    Cam(u8),
    /// The library: opened, its search field, a fixture in it, one of its modes, patched, closed.
    Library,
    Find,
    Hit(u16),
    Layout(u8),
    Patch,
    Close,
    Gdtf,
    /// Typing ended by a tap: kept or dropped.
    Typed(bool),
    /// The venue screens' panel.
    Vid(screens::Op),
    /// An output offered, toggled; the Art-Net and USB search; the lamps following the show.
    Out(u8),
    Nodes,
    LampsOn,
    /// The lamp search, the torch, a cloud service.
    Lamps,
    Torch,
    Cloud,
    /// The Mi bulb flow: opened, a region, a box, its main button, by hand, a listed bulb, closed.
    Mi,
    MiRegion(u8),
    MiBox(u8),
    MiGo,
    MiManual,
    MiBulb(u16),
    MiClose,
    /// A lamp heard, paired; a lamp added, taken out.
    Heard(u16),
    Unlamp(u16),
    Pick(u16),
    /// 0 every fixture, then each group.
    Group(u8),
    /// Odd, even, invert, then back and on through the highlight.
    Quick(u8),
    /// Pages a long list: the fixture bar, the sheet, the cues.
    Step(u8, i8),
    /// Highlight, blind, clear, store, update, undo, fan, fine.
    Key(u8),
    Family(u8),
    Tone(u8),
    Swatch(u8),
    Level(u8),
    Gobo(u8),
    Prism,
    /// A macro or reset slot of the selection's control channel; 0 lets it rest.
    Macro(u8),
    /// An encoder, by attribute.
    Enc(u8),
    /// The hue and saturation field.
    Field,
    /// The pan and tilt pad.
    Xy,
    Slot(u8, u8),
    FxAdd(u8),
    FxPick(u8),
    FxDrop,
    FxShape(u8),
    FxRate(u8),
    /// Steps the effect's wings, then its blocks, round 1 to 4.
    FxWings,
    FxBlocks,
    FxEnc(u8),
    Go,
    Back,
    Pause,
    CueRow(u16),
    CueEnc(u8),
    ExFader(u8),
    ExGo(u8),
    ExFlash(u8),
    Bump(u8),
    PadMode,
    /// Opens the page menu of a short screen.
    Menu,
    Gm,
    /// The show view or the setup pages; the next and previous setup step.
    Perform(bool),
    Next(bool),
    /// A fixture lit white for a moment.
    Test(u16),
    /// Settings: frame rate, strobe cap step, the flicker guard, starting with the music.
    Rate(u8),
    Cap(i8),
    Guard,
    AutoStart,
    /// The torch's flashes: kept under three a second, or fast.
    FastTorch,
    /// Performance pads: a colour, a movement, a strobe rate.
    Hue(u8),
    Motion(u8),
    Strobe(u8),
    /// The pad bank shown: looks, colours, movement and strobe.
    Bank(u8),
    /// A lamp lit white for a moment.
    TestLamp(u16),
    /// A lamp's role stepped, its cap stepped, in or out of the show, named anew.
    LampRole(u16),
    LampCap(u16),
    LampIn(u16),
    LampName(u16),
    /// A pad of the lamps' live panel.
    Lamp(lamplive::Pad),
    /// The full console over the same rig.
    Console,
    /// The special effects: their setup, pads and kill.
    Sfx(sfx::Sx),
    /// The add picker opened or closed; from it, the lamp search and an effect device by kind.
    Adding,
    HomeLamp,
    Kit(u8),
    /// Takes back the last add or removal; drops all but the home lamps.
    Undo,
    OnlyLamps,
    /// The gear page: custom fixtures, RDM, pixels, channel fixes, MIDI learn and the laser.
    Gear(gear::Gx),
}

/// The effect devices the add picker offers, in the order of their kinds.
const KITS: [&str; 6] = ["LASER", "FX STROBE", "HAZE", "FLAME", "SPARKS", "CONFETTI"];

pub mod desk;
mod edit;
mod gear;
mod kit;
pub mod lamplive;
mod mi;
mod plan;
mod pro;
mod room;
pub(crate) mod screens;
pub mod sfx;

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    if s.lights.console {
        pro::frame(p, s, r);
        return;
    }
    p.gradient(r.x, r.y, r.w, r.h, 0.0, BG, rgb(0x0a0b0e), 0.0, 0);
    head(p, s, Rect::new(r.x, r.y, r.w, TOP));
    let body = Rect::new(r.x, r.y + TOP, r.w, r.h - TOP);
    if s.lights.lamp_live {
        lamplive::frame(p, s, body);
        return;
    }
    if s.lights.perform {
        perform(p, s, body);
        return;
    }
    let rail = steps(p, s, body);
    let page = Rect::new(rail.x + rail.w, body.y, body.w - rail.w, body.h);
    let inner = Rect::new(page.x + 4.0, page.y + 4.0, page.w - 8.0, page.h - 8.0);
    panel(p, inner, "");
    let inner = Rect::new(inner.x + 4.0, inner.y + 4.0, inner.w - 8.0, inner.h - 8.0);
    let inner = progress(p, s, inner);
    match s.lights.page {
        1 => lamps(p, s, inner),
        2 => fixtures(p, s, inner),
        3 => patch(p, s, inner),
        4 => stage(p, s, inner),
        5 => settings(p, s, inner),
        6 => sfx::page(p, s, inner),
        7 => gear::page(p, s, inner),
        _ => outputs(p, s, inner),
    }
    if s.lights.footer_over {
        p.layer();
        let w = 220.0f32.min(inner.w * 0.5);
        footer(p, s, Rect::new(inner.x + inner.w - w - 6.0, inner.y + inner.h - TOUCH - 6.0, w, TOUCH));
    }
}

/// A raised glass panel with a faint top light and, when named, a title with an accent tick.
fn panel(p: &mut Painter, r: Rect, title: &str) {
    p.glow(r.x, r.y + 3.0, r.w, r.h, 10.0, 10.0, rgb(0x000000) & 0x80ff_ffff);
    p.gradient(r.x, r.y, r.w, r.h, 10.0, PANEL_TOP, PANEL_LOW, 1.0, EDGE);
    p.rect(r.x + 10.0, r.y + 1.0, r.w - 20.0, 1.0, 0.0, fade(rgb(0xffffff), 0x18));
    if !title.is_empty() {
        p.rect(r.x + 12.0, r.y + 12.0, 3.0, 14.0, 1.5, ACCENT);
        p.text(r.x + 22.0, r.y + 24.0, LABEL, title);
    }
}

/// A lit status dot: green working, amber waiting, red failing, grey off.
fn dot(p: &mut Painter, x: f32, y: f32, c: u32) {
    if c != theme::FAINT {
        p.glow(x - 8.0, y - 8.0, 16.0, 16.0, 8.0, 6.0, fade(c, 0x70));
    }
    p.disc(x, y, 5.0, c, fade(c, 0xa0));
}

/// The bar over every page: the two modes, the outputs' lights, the tempo, master and blackout.
fn head(p: &mut Painter, s: &mut State, r: Rect) {
    p.gradient(r.x, r.y, r.w, r.h, 0.0, rgb(0x1c1f26), rgb(0x14161b), 0.0, 0);
    p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, EDGE);
    let y = r.y + 4.0;
    let mut x = r.x + 8.0;
    let seg = 104.0;
    p.outlined(x, y, seg * 4.0, TOUCH, TOUCH * 0.5, rgb(0x0c0d11), 1.0, EDGE);
    for (n, name) in ["SETUP", "PERFORM", "CONSOLE", "LAMPS"].iter().enumerate() {
        let b = Rect::new(x + n as f32 * seg, y, seg, TOUCH);
        let live = s.lights.lamp_live;
        let on = if n == 3 { live } else { n < 2 && !live && s.lights.perform == (n == 1) };
        if on {
            p.glow(b.x + 4.0, b.y + 4.0, b.w - 8.0, b.h - 8.0, 20.0, 10.0, fade(ACCENT, 0x60));
            p.gradient(b.x + 3.0, b.y + 3.0, b.w - 6.0, b.h - 6.0, 21.0, rgb(0x5fe0ff), ACCENT, 0.0, 0);
        }
        let st = Style { colour: if on { INK } else { DIM }, ..LABEL };
        theme::centred(p, b, st, name);
        let t = match n {
            2 => Lx::Console,
            3 => Lx::Lamp(lamplive::Pad::Open),
            _ => Lx::Perform(n == 1),
        };
        hit(s, b, Target::Light(t));
    }
    x += seg * 4.0 + 14.0;
    let right = r.x + r.w - 8.0;
    // Blackout and master from the right, then the outputs' lights in what is left.
    let bw = chip_width(p, "BLACKOUT");
    let bx = right - bw;
    chip(p, s, Rect::new(bx, y, bw, TOUCH), "BLACKOUT", s.lights.blackout, RED, Lx::Blackout);
    let mw = (r.w * 0.16).clamp(110.0, 220.0);
    let mx = bx - mw - 10.0;
    fader(p, s, Rect::new(mx, y, mw, TOUCH), "MASTER", s.lights.master, true, Lx::Fader(0));
    let m = s.lights.music;
    let bpm = if m.playing { format!("{:.0}", m.bpm) } else { "--".into() };
    let tx = mx - 70.0;
    if tx > x + 120.0 {
        let beat = m.beat.rem_euclid(1.0) as f32;
        let pulse = if m.playing { (1.0 - beat * 3.0).max(0.0) } else { 0.0 };
        p.disc(tx + 6.0, y + TOUCH * 0.5, 4.0 + pulse * 3.0, fade(ACCENT, 0x60 + (pulse * 0x9f as f32) as u32), 0);
        p.text(tx + 16.0, y + 22.0, Style { colour: TEXT, ..TITLE }, &bpm);
        p.text(tx + 16.0, y + 40.0, SOFT, "BPM");
    }
    let lamps = s.lights.brands.len();
    let mut lights: Vec<(String, u32)> = s
        .lights
        .outs
        .iter()
        .map(|o| {
            let name = o.name();
            let bad = s.lights.failing.iter().any(|e| e.contains(&name));
            (name, if bad { RED } else { GREEN })
        })
        .collect();
    if lights.is_empty() {
        lights.push(("No DMX output".into(), theme::FAINT));
    }
    lights.push((
        format!("{lamps} lamp{}", if lamps == 1 { "" } else { "s" }),
        if lamps > 0 { GREEN } else { theme::FAINT },
    ));
    let room = tx - 12.0;
    for (name, c) in lights {
        let w = p.text_width(SOFT, &name) + 26.0;
        if x + w > room {
            break;
        }
        dot(p, x + 7.0, y + TOUCH * 0.5, c);
        p.text(x + 18.0, y + TOUCH * 0.5 + 5.0, SOFT, &name);
        x += w + 8.0;
    }
}

/// Back and next through the setup steps, the last step's next going live.
fn footer(p: &mut Painter, s: &mut State, r: Rect) {
    let half = (r.w - 6.0) * 0.5;
    chip(p, s, Rect::new(r.x, r.y, half, TOUCH), "BACK", false, ACCENT, Lx::Next(false));
    let last = usize::from(s.lights.page) + 1 >= PAGES.len();
    let label = if last { "GO LIVE" } else { "NEXT" };
    chip(p, s, Rect::new(r.x + half + 6.0, r.y, half, TOUCH), label, true, ACCENT, Lx::Next(true));
}

/// Which setup steps have what they need.
fn done(l: &Lights) -> [bool; 8] {
    let rig = !l.patch.fixtures.is_empty();
    [!l.outs.is_empty(), !l.brands.is_empty(), rig, l.clashes().is_empty() && rig, rig, true, true, true]
}

/// The strip over each setup page: which step of how many, what it holds so far, and a bar a step.
fn progress(p: &mut Painter, s: &State, r: Rect) -> Rect {
    let l = &s.lights;
    let page = usize::from(l.page).min(PAGES.len() - 1);
    let n = l.patch.fixtures.len();
    let plural = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
    let words = match page {
        0 if l.outs.is_empty() => "No way out picked yet: tap a card to send the show".to_string(),
        0 => format!("{} on", plural(l.outs.len(), "output", "outputs")),
        1 => format!("{} added, {} heard", plural(l.brands.len(), "lamp", "lamps"), l.heard.len()),
        2 => format!("{} in {}", plural(n, "fixture", "fixtures"), plural(l.groups.len(), "group", "groups")),
        3 if l.clashes().is_empty() => format!("{} patched, no clashes", plural(n, "fixture", "fixtures")),
        3 => plural(l.clashes().len(), "clash to clear", "clashes to clear"),
        4 => format!("{} on stage: drag one to move it", plural(l.things().len(), "thing", "things")),
        6 => {
            let fx = l.sfx.engine.devices();
            let armed = fx.iter().filter(|d| d.armed).count();
            format!("{}, {armed} armed", plural(fx.len(), "effect device", "effect devices"))
        }
        7 => gear::progress(&l.gear),
        _ => format!("{} frames a second, strobe limit {:.0}%", l.set.fps, l.set.strobe_cap * 100.0),
    };
    let h = 40.0;
    let ticks = done(l);
    let ok = ticks[..5].iter().filter(|&&d| d).count();
    let bw = (r.w * 0.28).clamp(120.0, 300.0);
    let step = format!("STEP {} OF {}", page + 1, PAGES.len());
    p.text(r.x + 12.0, r.y + 17.0, Style { colour: ACCENT, ..LABEL }, &step);
    let sx = r.x + 20.0 + p.text_width(LABEL, &step);
    p.text_in(sx, r.y + 17.0, r.w - bw - (sx - r.x) - 30.0, Style { colour: TEXT, ..LABEL }, PAGES[page]);
    p.text_in(r.x + 12.0, r.y + 35.0, r.w - bw - 36.0, SOFT, &words);
    let seg = (bw - 5.0 * 4.0) / 6.0;
    let bx = r.x + r.w - bw - 12.0;
    for (k, &d) in ticks.iter().enumerate() {
        let c = if k == page {
            ACCENT
        } else if d && k < 5 {
            GREEN
        } else {
            EDGE
        };
        p.rect(bx + k as f32 * (seg + 4.0), r.y + 10.0, seg, 6.0, 3.0, c);
    }
    let ready = format!("{ok} of 5 ready");
    let rw = p.text_width(SOFT, &ready);
    p.text(bx + bw - rw, r.y + 35.0, SOFT, &ready);
    p.rect(r.x + 8.0, r.y + h + 2.0, r.w - 16.0, 1.0, 0.0, EDGE);
    Rect::new(r.x, r.y + h + 4.0, r.w, r.h - h - 4.0)
}

/// The wizard's rail: each setup step numbered, done ones ticked, with back and next under it.
fn steps(p: &mut Painter, s: &mut State, body: Rect) -> Rect {
    let w = (body.w * 0.19).clamp(150.0, 230.0);
    let r = Rect::new(body.x + 4.0, body.y + 4.0, w - 4.0, body.h - 8.0);
    panel(p, r, "");
    let done = done(&s.lights);
    let foot = TOUCH + 6.0;
    let row = ((r.h - foot - 4.0) / PAGES.len() as f32).clamp(TOUCH + 1.0, 64.0);
    for (n, name) in PAGES.iter().enumerate() {
        let b = Rect::new(r.x + 4.0, r.y + 2.0 + n as f32 * row, r.w - 8.0, row - 1.0);
        let on = usize::from(s.lights.page) == n;
        if on {
            p.gradient(b.x, b.y, b.w, b.h, 8.0, fade(ACCENT, 0x40), fade(ACCENT, 0x18), 1.0, fade(ACCENT, 0x90));
        } else if press(s, Lx::Page(n as u8)) {
            p.rect(b.x, b.y, b.w, b.h, 8.0, theme::PRESSED);
        }
        let (cx, cy) = (b.x + 20.0, b.y + b.h * 0.5);
        let c = if on {
            ACCENT
        } else if done[n] && n < 5 {
            GREEN
        } else {
            EDGE
        };
        p.outlined(cx - 13.0, cy - 13.0, 26.0, 26.0, 13.0, if on { ACCENT } else { rgb(0x0c0d11) }, 1.5, c);
        let mark = step_mark(n);
        theme::centred(
            p,
            Rect::new(cx - 13.0, cy - 13.0, 26.0, 26.0),
            Style { colour: if on { INK } else { c }, ..LABEL },
            &mark,
        );
        p.text_in(b.x + 42.0, cy + 5.0, b.w - 46.0, Style { colour: if on { TEXT } else { DIM }, ..LABEL }, name);
        hit(s, b, Target::Light(Lx::Page(n as u8)));
    }
    // Back and next sit under the steps when they fit, else over the page's lower right corner.
    let room = r.y + r.h - (r.y + 2.0 + PAGES.len() as f32 * row) >= foot;
    if room {
        footer(p, s, Rect::new(r.x + 5.0, r.y + r.h - TOUCH - 4.0, r.w - 10.0, TOUCH));
    }
    s.lights.footer_over = !room;
    Rect::new(body.x, body.y, w, body.h)
}

/// The number on a setup step's badge, counted from one.
fn step_mark(n: usize) -> String {
    (n + 1).to_string()
}

fn press(s: &State, t: Lx) -> bool {
    s.pressed(Target::Light(t))
}

fn chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, colour: u32, t: Lx) {
    if on {
        p.glow(r.x + 2.0, r.y + 4.0, r.w - 4.0, r.h - 4.0, 10.0, 10.0, fade(colour, 0x50));
        p.gradient(r.x, r.y, r.w, r.h, 10.0, colour, fade(colour, 0xc0), 1.0, fade(rgb(0xffffff), 0x40));
    } else {
        let top = if press(s, t) { theme::PRESSED } else { rgb(0x2a2e37) };
        p.gradient(r.x, r.y, r.w, r.h, 10.0, top, rgb(0x1b1e25), 1.0, EDGE);
    }
    let ink = if on { INK } else { TEXT };
    theme::centred(p, Rect::new(r.x + 4.0, r.y, r.w - 8.0, r.h), Style { colour: ink, ..LABEL }, label);
    hit(s, r, Target::Light(t));
}

fn chip_width(p: &Painter, label: &str) -> f32 {
    (p.text_width(LABEL, label) + 24.0).max(TOUCH)
}

/// Chips from `x`, each as wide as its words and at least a finger, onto a new row past `right`; returns
/// where the last row ended and its top.
fn chips(p: &mut Painter, s: &mut State, x: f32, y: f32, right: f32, items: &[(&str, bool, u32, Lx)]) -> (f32, f32) {
    let (left, mut x, mut y) = (x, x, y);
    for &(label, on, colour, t) in items {
        let w = chip_width(p, label).min(right - left);
        if x > left && x + w > right {
            (x, y) = (left, y + TOUCH + 6.0);
        }
        chip(p, s, Rect::new(x, y, w, TOUCH), label, on, colour, t);
        x += w + 6.0;
    }
    (x, y)
}

/// A line of words to type into: the caret shows while it is the field typed in.
fn field(p: &mut Painter, s: &mut State, r: Rect, empty: &str, typing: bool, secret: bool, t: Lx) {
    let border = if typing { ACCENT } else { theme::BORDER };
    p.outlined(r.x, r.y, r.w, r.h, 10.0, theme::WELL, 1.0, border);
    let text = if secret { "*".repeat(s.lights.text.chars().count()) } else { s.lights.text.clone() };
    let shown = if typing { text } else { s.lights.find.clone() };
    let base = r.y + r.h * 0.5 + 4.0;
    if shown.is_empty() && !typing {
        p.text_in(r.x + 12.0, base, r.w - 24.0, SOFT, empty);
    } else {
        let end = p.text_in(r.x + 12.0, base, r.w - 24.0, BODY, &shown);
        if typing {
            p.rect(end + 1.0, r.y + 12.0, 1.5, r.h - 24.0, 0.0, ACCENT);
        }
    }
    hit(s, r, Target::Light(t));
}

/// A fixture's look as one colour, its dimmer in it.
fn shade(l: Look) -> u32 {
    let byte = |v: f32| ((v * l.dimmer).clamp(0.0, 1.0) * 255.0) as u32;
    rgb(byte(l.color[0]) << 16 | byte(l.color[1]) << 8 | byte(l.color[2]))
}

fn look_of(l: &Lights, i: usize) -> Look {
    l.looks.get(i).copied().unwrap_or_default()
}

/// A note of what was done or went wrong, when there is one.
fn note(p: &mut Painter, s: &State, x: f32, y: f32, w: f32) {
    if !s.lights.note.is_empty() {
        p.text_in(x, y, w, SOFT, &s.lights.note);
    }
}

fn fixtures(p: &mut Painter, s: &mut State, r: Rect) {
    // Lighting is shown on its side or on a desktop: the tools always have a column of their own.
    let side = (r.w * 0.38).min(380.0);
    let list = Rect::new(r.x, r.y, r.w - side, r.h);
    if s.lights.browsing {
        library(p, s, list);
    } else if s.lights.adding {
        picker(p, s, list);
    } else {
        patched(p, s, list);
    }
    let tools = Rect::new(r.x + r.w - side, r.y, side, r.h);
    let (left, right) = (tools.x + 10.0, tools.x + tools.w - 8.0);
    let mut y = tools.y + 10.0;
    p.text(left, y + 8.0, LABEL, "ADD");
    y += 16.0;
    let items = [
        ("+ ADD", s.lights.adding, ACCENT, Lx::Adding),
        ("UNDO", false, AMBER, Lx::Undo),
        ("ONLY MY LAMPS", false, RED, Lx::OnlyLamps),
    ];
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 6.0;
    if let Some(Typing::Group(_)) = s.lights.typing {
        let ok = chip_width(p, "OK");
        field(p, s, Rect::new(left, y, right - left - ok - 6.0, TOUCH), "", true, false, Lx::Rename);
        chip(p, s, Rect::new(right - ok, y, ok, TOUCH), "OK", true, ACCENT, Lx::Typed(true));
        y += TOUCH + 6.0;
    } else {
        let l = &s.lights;
        let names: Vec<String> = l.groups.iter().map(|g| g.to_uppercase()).collect();
        let mut items: Vec<(&str, bool, u32, Lx)> = vec![("ALL", l.only.is_none(), ACCENT, Lx::Only(0))];
        for (n, g) in names.iter().enumerate() {
            items.push((g, l.only == Some(n as u8), ACCENT, Lx::Only(n as u8 + 1)));
        }
        items.push(("+ GROUP", false, ACCENT, Lx::NewGroup));
        if l.only.is_some() {
            items.push(("RENAME", false, ACCENT, Lx::Rename));
        }
        let (_, last) = chips(p, s, left, y, right, &items);
        y = last + TOUCH + 6.0;
    }
    if let Some(i) = s.lights.picked {
        chips(
            p,
            s,
            left,
            y,
            right,
            &[("TEST FLASH", false, AMBER, Lx::Test(i as u16)), ("REMOVE", false, RED, Lx::Remove)],
        );
        y += TOUCH + 6.0;
    }
    note(p, s, left, y + 12.0, right - left);
}

/// What can be added, by type: a home lamp, a fixture, an effect device, the phone itself.
fn picker(p: &mut Painter, s: &mut State, r: Rect) {
    let l = &s.lights;
    let mut items: Vec<(String, bool, u32, Lx)> = vec![("HOME LAMP".into(), l.hearing, GREEN, Lx::HomeLamp)];
    items.extend(STARTERS.iter().zip(0..).map(|(k, n)| (k.0.to_string(), false, ACCENT, Lx::Add(n))));
    items.push(("LIBRARY".into(), false, ACCENT, Lx::Library));
    items.push(("GDTF FILE".into(), false, ACCENT, Lx::Gdtf));
    items.extend(KITS.iter().zip(0..).map(|(k, n)| (k.to_string(), false, AMBER, Lx::Kit(n))));
    items.push(("PHONE STROBE".into(), l.brands.contains(&Brand::Torch), ACCENT, Lx::Torch));
    grid(p, s, Rect::new(r.x + 8.0, r.y + 6.0, r.w - 16.0, r.h - 12.0), &items);
}

/// The fixtures patched, one row each with its colour now, its address and its group.
fn patched(p: &mut Painter, s: &mut State, list: Rect) {
    let rows = ((list.h - 8.0) / (TOUCH + 2.0)).floor().max(1.0) as usize;
    let clashes = s.lights.clashes();
    let n = s.lights.patch.fixtures.len();
    let first = s.lights.picked.map_or(0, |i| (i + 1).saturating_sub(rows));
    for (k, i) in (first..n).take(rows).enumerate() {
        let row = Rect::new(list.x + 8.0, list.y + 6.0 + k as f32 * (TOUCH + 2.0), list.w - 16.0, TOUCH);
        let f = &s.lights.patch.fixtures[i];
        let (name, universe, address) = (f.name.clone(), f.universe, f.address);
        let picked = s.lights.picked == Some(i);
        let fill = if picked { fade(ACCENT, 0x30) } else { theme::PANEL };
        p.rect(row.x, row.y, row.w, row.h, 8.0, fill);
        hit(s, row, Target::Light(Lx::Fixture(i as u16)));
        let c = shade(look_of(&s.lights, i));
        p.disc(row.x + 22.0, row.y + row.h * 0.5, 9.0, c, fade(c, 0x60));
        let base = row.y + row.h * 0.5 + 4.0;
        p.text_in(row.x + 42.0, base, row.w * 0.4, BODY, &name);
        let addr = format!("{} . {:03}", universe + 1, address);
        let st = if clashes.contains(&i) { Style { colour: RED, ..SOFT } } else { SOFT };
        p.text(row.x + 42.0 + row.w * 0.42, base, st, &addr);
        let g = s.lights.group_of(i).and_then(|g| s.lights.groups.get(g)).cloned().unwrap_or_else(|| "-".into());
        let gw = chip_width(p, &g).min(row.w * 0.3);
        chip(p, s, Rect::new(row.x + row.w - gw, row.y, gw, TOUCH), &g, false, ACCENT, Lx::GroupOf(i as u16));
    }
    if n == 0 {
        theme::centred(p, list, SOFT, "No fixtures yet: add one below");
    }
}

/// The open fixture library: searched by maker and model, a fixture picked, then its mode.
fn library(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right) = (r.x + 8.0, r.x + r.w - 8.0);
    let close = chip_width(p, "CLOSE");
    let typing = s.lights.typing == Some(Typing::Find);
    let search = Rect::new(left, r.y + 6.0, right - left - close - 6.0, TOUCH);
    field(p, s, search, "Search by maker and model", typing, false, Lx::Find);
    chip(p, s, Rect::new(right - close, r.y + 6.0, close, TOUCH), "CLOSE", false, ACCENT, Lx::Close);
    let top = r.y + TOUCH + 14.0;
    let words = match &s.lights.library {
        Library::Absent => Some("The library is fetched when opened".to_string()),
        Library::Fetching => Some("Fetching the fixture library: tens of megabytes, once".to_string()),
        Library::Failed(e) => Some(format!("Could not fetch it: {e}. Tap LIBRARY to try again")),
        Library::Ready(_) => None,
    };
    if let Some(w) = words {
        p.text_in(left, top + 16.0, right - left, SOFT, &w);
        return;
    }
    // Under the hits: the chosen fixture's modes and the button that patches it.
    let modes: Vec<String> = s
        .lights
        .chosen
        .and_then(|(i, _)| s.lights.definition(i))
        .map(|d| d.modes.iter().map(|m| format!("{} ({})", m.name.to_uppercase(), m.channels.len())).collect())
        .unwrap_or_default();
    let foot = if modes.is_empty() { 0.0 } else { 2.0 * (TOUCH + 6.0) + 6.0 };
    let rows = ((r.y + r.h - top - foot) / (TOUCH + 2.0)).floor().max(1.0) as usize;
    let hits = s.lights.hits(rows);
    if hits.is_empty() {
        p.text_in(left, top + 16.0, right - left, SOFT, "No fixture holds those words");
    }
    for (k, &i) in hits.iter().enumerate() {
        let row = Rect::new(left, top + k as f32 * (TOUCH + 2.0), right - left, TOUCH);
        let Some(d) = s.lights.definition(i).cloned() else { continue };
        let on = s.lights.chosen.is_some_and(|c| c.0 == i);
        p.rect(row.x, row.y, row.w, row.h, 8.0, if on { fade(ACCENT, 0x30) } else { theme::PANEL });
        let base = row.y + row.h * 0.5 + 4.0;
        let maker = p.text_in(row.x + 12.0, base, row.w * 0.35, SOFT, &d.manufacturer);
        let modes = format!("{} mode{}", d.modes.len(), if d.modes.len() == 1 { "" } else { "s" });
        let mw = p.text_width(SOFT, &modes);
        p.text_in(maker + 10.0, base, row.x + row.w - mw - 24.0 - maker, BODY, &d.name);
        p.text(row.x + row.w - mw - 12.0, base, SOFT, &modes);
        hit(s, row, Target::Light(Lx::Hit(i as u16)));
    }
    if !modes.is_empty() {
        let y = r.y + r.h - foot + 6.0;
        let picked = s.lights.chosen.map_or(0, |c| c.1);
        let mut items: Vec<(&str, bool, u32, Lx)> = modes
            .iter()
            .enumerate()
            .take(8)
            .map(|(n, m)| (m.as_str(), n == picked, ACCENT, Lx::Layout(n as u8)))
            .collect();
        items.push(("PATCH IT", false, ACCENT, Lx::Patch));
        chips(p, s, left, y, right, &items);
    }
}

fn patch(p: &mut Painter, s: &mut State, r: Rect) {
    let picked = s.lights.picked.and_then(|i| s.lights.patch.fixtures.get(i));
    let universe = picked.map_or(0, |f| f.universe);
    let bar = TOUCH + 16.0;
    let grid = Rect::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, r.h - bar - 16.0);
    let cols = 32;
    let rows = 512 / cols;
    let (cw, ch) = (grid.w / cols as f32, grid.h / rows as f32);
    let mut owner = [None::<usize>; 512];
    for (i, f) in s.lights.patch.fixtures.iter().enumerate().filter(|(_, f)| f.universe == universe) {
        for c in f.address..f.address + f.footprint() {
            if let Some(o) = owner.get_mut(usize::from(c.max(1)) - 1) {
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
        let v = dmx.get(&universe).map_or(0, |u| u[c]);
        if v > 0 {
            p.rect(cx + 1.0, cy + ch - 3.0, (cw - 2.0) * f32::from(v) / 255.0, 2.0, 1.0, TEXT);
        }
    }
    // The grid's cells are too small to touch each: a tap is read by where it fell.
    hit(s, grid, Target::Light(Lx::Cell(universe)));
    let y = r.y + r.h - bar + 8.0;
    let words = match s.lights.picked.and_then(|i| s.lights.patch.fixtures.get(i)) {
        Some(f) => format!("{}: universe {}, from {}, {} channels", f.name, f.universe + 1, f.address, f.footprint()),
        None => format!("Universe {}: pick a fixture to move it", universe + 1),
    };
    // Back and next may sit over this row's right end; the row stops short of them.
    let over = if s.lights.footer_over { 220.0f32.min(r.w * 0.5) + 12.0 } else { 0.0 };
    let (x, _) = chips(
        p,
        s,
        r.x + 8.0,
        y,
        r.x + r.w - 8.0 - over,
        &[
            ("U-", false, ACCENT, Lx::Move(-1, 0)),
            ("U+", false, ACCENT, Lx::Move(1, 0)),
            ("-1", false, ACCENT, Lx::Move(0, -1)),
            ("+1", false, ACCENT, Lx::Move(0, 1)),
            ("REMOVE", false, RED, Lx::Remove),
        ],
    );
    p.text_in(x + 6.0, y + TOUCH * 0.5 + 4.0, r.x + r.w - x - 14.0 - over, SOFT, &words);
}

/// A level as a lit bar filling from the left, its name inside and its value at the end.
fn fader(p: &mut Painter, s: &mut State, r: Rect, name: &str, v: f32, held: bool, t: Lx) {
    p.outlined(r.x, r.y, r.w, r.h, 10.0, rgb(0x0c0d11), 1.0, EDGE);
    let fill = (r.w - 6.0) * v.clamp(0.0, 1.0);
    let c = if held { ACCENT } else { fade(ACCENT, 0x80) };
    if fill > 1.0 {
        p.glow(r.x + 3.0, r.y + 3.0, fill, r.h - 6.0, 8.0, 8.0, fade(c, 0x40));
        p.gradient(r.x + 3.0, r.y + 3.0, fill, r.h - 6.0, 8.0, fade(c, 0x70), fade(c, 0x30), 0.0, 0);
        p.rect(r.x + 3.0 + fill - 3.0, r.y + 6.0, 3.0, r.h - 12.0, 1.5, c);
    }
    let base = r.y + r.h * 0.5 + 5.0;
    p.text_in(r.x + 12.0, base, r.w * 0.6, Style { colour: TEXT, ..LABEL }, name);
    let pct = format!("{:.0}", v.clamp(0.0, 1.0) * 100.0);
    let w = p.text_width(SOFT, &pct);
    p.text(r.x + r.w - w - 10.0, base, SOFT, &pct);
    hit(s, r, Target::Light(t));
}

/// A fixture drawn as its kind in the colour it sends now: a lens, a head on its yoke, a bar of cells.
fn icon(p: &mut Painter, cx: f32, cy: f32, k: f32, kind: Beam, l: Look) {
    let c = shade(Look { dimmer: 1.0, ..l });
    let lit = l.dimmer > 0.02;
    let glass = if lit { fade(c, 0x50 + (l.dimmer * 0xaf as f32) as u32) } else { rgb(0x20232a) };
    if lit {
        p.glow(
            cx - k * 1.4,
            cy - k * 1.4,
            k * 2.8,
            k * 2.8,
            k * 1.4,
            k * 0.8,
            fade(c, (l.dimmer * 0x90 as f32) as u32),
        );
    }
    match kind {
        Beam::Bar => {
            p.outlined(cx - k * 1.4, cy - k * 0.45, k * 2.8, k * 0.9, k * 0.3, rgb(0x15171c), 1.0, EDGE);
            for n in 0..4 {
                p.rect(cx - k * 1.25 + n as f32 * k * 0.66, cy - k * 0.3, k * 0.5, k * 0.6, k * 0.15, glass);
            }
        }
        Beam::Moving => {
            p.outlined(cx - k * 0.9, cy + k * 0.5, k * 1.8, k * 0.5, k * 0.2, rgb(0x15171c), 1.0, EDGE);
            p.outlined(cx - k * 0.8, cy - k * 0.9, k * 0.2, k * 1.5, k * 0.1, rgb(0x15171c), 1.0, EDGE);
            p.outlined(cx + k * 0.6, cy - k * 0.9, k * 0.2, k * 1.5, k * 0.1, rgb(0x15171c), 1.0, EDGE);
            p.disc(cx, cy - k * 0.2, k * 0.6, glass, rgb(0x15171c));
            p.rim(1.0, EDGE);
        }
        Beam::Wash => {
            p.disc(cx, cy, k, rgb(0x15171c), rgb(0x0c0d11));
            p.rim(1.0, EDGE);
            p.disc(cx, cy, k * 0.7, glass, fade(glass, 0x60));
        }
    }
}

/// The show view: groups as tiles at the left, the stage in the middle, pads at the right; the song's lanes
/// and the attribute strip along the bottom.
fn perform(p: &mut Painter, s: &mut State, r: Rect) {
    let gap = 6.0;
    let strip_h = TOUCH + 12.0;
    let fx_h = if s.lights.sfx.shown() { sfx::STRIP + gap } else { 0.0 };
    let lanes_h = (r.h * 0.2).clamp(54.0, 190.0);
    let top_h = r.h - strip_h - lanes_h - fx_h - gap;
    let gw = (r.w * 0.2).clamp(170.0, 330.0);
    let pw = (r.w * 0.33).clamp(290.0, 560.0);
    let top = r.y + gap;
    groups(p, s, Rect::new(r.x + gap, top, gw - gap, top_h - gap));
    pads(p, s, Rect::new(r.x + r.w - pw, top, pw - gap, top_h - gap));
    stage(p, s, Rect::new(r.x + gw, top - 8.0 + gap, r.w - gw - pw, top_h + 16.0 - 2.0 * gap));
    lanes(p, s, Rect::new(r.x + gap, r.y + top_h + gap, r.w - 2.0 * gap, lanes_h - gap));
    if fx_h > 0.0 {
        sfx::row(p, s, Rect::new(r.x + gap, r.y + r.h - strip_h - fx_h, r.w - 2.0 * gap, sfx::STRIP));
    }
    attributes(p, s, Rect::new(r.x + gap, r.y + r.h - strip_h, r.w - 2.0 * gap, strip_h - gap));
}

/// Each group as a tile with its fixtures drawn in their live colours; a tap makes the hands act on it.
fn groups(p: &mut Painter, s: &mut State, r: Rect) {
    panel(p, r, "GROUPS");
    let n = s.lights.groups.len() + 1;
    let y0 = r.y + 34.0;
    // Two tiles to a row when one column would not hold them all.
    let cols = if (r.h - 38.0) / n as f32 - 4.0 < TOUCH { 2 } else { 1 };
    let rows = n.div_ceil(cols);
    let th = ((r.h - 38.0) / rows as f32 - 4.0).clamp(TOUCH, 86.0);
    let tw = (r.w - 12.0 - (cols - 1) as f32 * 4.0) / cols as f32;
    for g in 0..n {
        let (cx, cy) = ((g % cols) as f32, (g / cols) as f32);
        let b = Rect::new(r.x + 6.0 + cx * (tw + 4.0), y0 + cy * (th + 4.0), tw, th);
        if b.y + b.h > r.y + r.h - 2.0 {
            break;
        }
        let on = if g == 0 { s.lights.only.is_none() } else { s.lights.only == Some(g as u8 - 1) };
        let members: Vec<usize> =
            (0..s.lights.patch.fixtures.len()).filter(|&i| g == 0 || s.lights.group_of(i) == Some(g - 1)).collect();
        // The tile takes the mean colour of its members, as a wash behind them.
        let mut mean = [0.0f32; 3];
        for &i in &members {
            let l = look_of(&s.lights, i);
            for k in 0..3 {
                mean[k] += l.color[k] * l.dimmer / members.len().max(1) as f32;
            }
        }
        let wash = shade(Look { dimmer: 1.0, color: mean, ..Look::default() });
        let edge = if on { ACCENT } else { EDGE };
        p.gradient(b.x, b.y, b.w, b.h, 9.0, fade(wash, 0x50), rgb(0x15171c), if on { 2.0 } else { 1.0 }, edge);
        let name = if g == 0 { "ALL".to_string() } else { s.lights.groups[g - 1].to_uppercase() };
        p.text_in(b.x + 10.0, b.y + 19.0, b.w - 20.0, Style { colour: TEXT, ..LABEL }, &name);
        let k = ((b.h - 26.0) * 0.32).clamp(5.0, 12.0);
        let mut x = b.x + 10.0 + k * 1.4;
        for &i in members.iter() {
            if x + k * 1.4 > b.x + b.w - 4.0 {
                break;
            }
            let f = &s.lights.patch.fixtures[i];
            icon(p, x, b.y + b.h - k * 1.2 - 4.0, k, beam(f), look_of(&s.lights, i));
            x += k * if beam(f) == Beam::Bar { 3.2 } else { 2.4 };
        }
        hit(s, b, Target::Light(Lx::Only(g as u8)));
    }
}

/// The pad matrix: a bank chosen at its top, then that bank's pads: looks, colours or movement and strobe.
fn pads(p: &mut Painter, s: &mut State, r: Rect) {
    panel(p, r, "");
    let banks = ["LOOPS", "COLOUR", "FX"];
    let tw = (r.w - 12.0) / banks.len() as f32;
    for (n, name) in banks.iter().enumerate() {
        let b = Rect::new(r.x + 6.0 + n as f32 * tw, r.y + 6.0, tw - 4.0, TOUCH);
        chip(p, s, b, name, s.lights.bank == n as u8, ACCENT, Lx::Bank(n as u8));
    }
    let area = Rect::new(r.x + 6.0, r.y + TOUCH + 14.0, r.w - 12.0, r.h - TOUCH - 20.0);
    let l = &s.lights;
    let mut items: Vec<(String, bool, u32, Lx)> = Vec::new();
    match l.bank {
        1 => {
            for (n, &(h, sat)) in COLOURS.iter().enumerate() {
                let on = l.hands.held[1] && (l.hands.hue - h).abs() < 1e-3 && (l.hands.sat - sat).abs() < 1e-3;
                items.push((
                    String::new(),
                    on,
                    shade(Look { dimmer: 1.0, color: hue(h, sat, 1.0), ..Look::default() }),
                    Lx::Hue(n as u8),
                ));
            }
            for (n, &(name, m)) in MODES.iter().enumerate() {
                items.push((name.into(), l.mode == m, ACCENT, Lx::Mode(n as u8)));
            }
        }
        2 => {
            for (n, m) in crate::lights::Motion::ALL.iter().enumerate() {
                items.push((m.name().into(), l.motion == Some(*m), AMBER, Lx::Motion(n as u8)));
            }
            for (n, &(name, v)) in STROBES.iter().enumerate() {
                let on = (l.hands.strobe - v).abs() < 1e-3 && (v > 0.0 || !l.hands.held[3]);
                items.push((name.into(), on, rgb(0xf4f4ff), Lx::Strobe(n as u8)));
            }
            items.push(("LET GO".into(), false, ACCENT, Lx::Free));
        }
        _ => {
            for (n, pr) in Preset::ALL.iter().enumerate() {
                items.push((pr.name().into(), l.preset == *pr, ACCENT, Lx::Preset(n as u8)));
            }
            for n in 0..SCENES {
                let kept =
                    l.scenes[n].map(|k| shade(Look { dimmer: 1.0, color: hue(k.hue, k.sat, 1.0), ..Look::default() }));
                let label = if kept.is_some() { format!("LOOK {}", n + 1) } else { format!("+ {}", n + 1) };
                items.push((label, l.scene == Some(n), kept.unwrap_or(ACCENT), Lx::Scene(n as u8)));
            }
            items.push(("FLASH ON BEAT".into(), l.flash_beat, ACCENT, Lx::Flash));
        }
    }
    grid(p, s, area, &items);
}

/// Pads of one size in rows, as many to a row as keep each a finger wide; a colour pad with no words shows its
/// colour lit, others light up in their colour when on.
fn grid(p: &mut Painter, s: &mut State, r: Rect, items: &[(String, bool, u32, Lx)]) {
    let cols = ((r.w + 6.0) / 96.0).floor().clamp(2.0, 6.0) as usize;
    let rows = items.len().div_ceil(cols);
    let pw = (r.w - (cols - 1) as f32 * 6.0) / cols as f32;
    let ph = ((r.h - (rows.max(1) - 1) as f32 * 6.0) / rows.max(1) as f32).clamp(TOUCH, 72.0);
    for (n, (label, on, colour, t)) in items.iter().enumerate() {
        let b = Rect::new(r.x + (n % cols) as f32 * (pw + 6.0), r.y + (n / cols) as f32 * (ph + 6.0), pw, ph);
        if b.y + b.h > r.y + r.h + 1.0 {
            break;
        }
        if label.is_empty() {
            p.glow(b.x + 4.0, b.y + 4.0, b.w - 8.0, b.h - 6.0, 10.0, if *on { 14.0 } else { 6.0 }, fade(*colour, 0x70));
            p.gradient(
                b.x,
                b.y,
                b.w,
                b.h,
                10.0,
                *colour,
                fade(*colour, 0x90),
                if *on { 2.5 } else { 1.0 },
                if *on { TEXT } else { EDGE },
            );
            hit(s, b, Target::Light(*t));
        } else {
            chip(p, s, b, label, *on, *colour, *t);
        }
    }
}

/// The song as a timeline: its sections and waveform on top, then a lane a group with the looks the script
/// will send as clips from the playhead on; an empty well that says what comes when no song plays.
fn lanes(p: &mut Painter, s: &State, r: Rect) {
    panel(p, r, "");
    let l = &s.lights;
    let inner = Rect::new(r.x + 96.0, r.y + 6.0, r.w - 104.0, r.h - 12.0);
    p.text(r.x + 12.0, r.y + 20.0, LABEL, "TIMELINE");
    let m = l.music;
    let words = if m.playing { part_name(m.part).to_uppercase() } else { "NO TRACK".into() };
    p.text_in(r.x + 12.0, r.y + 38.0, 80.0, Style { colour: ACCENT, ..LABEL }, &words);
    p.outlined(inner.x, inner.y, inner.w, inner.h, 6.0, rgb(0x0c0d11), 1.0, EDGE);
    let lead = s.light_lead().0.filter(|_| m.playing);
    let Some(d) = lead else {
        // Ghost lanes behind a note and the words, so the well reads as waiting, not broken.
        let n = l.groups.len().max(1);
        let lane = (inner.h - 8.0) / n as f32;
        for g in 0..n {
            let y = inner.y + 4.0 + g as f32 * lane;
            p.outlined(inner.x + 6.0, y + 1.0, inner.w - 12.0, lane - 3.0, 4.0, 0, 1.0, fade(EDGE, 0x70));
        }
        let k = (inner.h * 0.18).clamp(8.0, 16.0);
        let line = "Load a song: lanes appear here";
        let more = "Each group gets a lane, coloured by the song's sections";
        let tw = p.text_width(BODY, line).max(if inner.h > 70.0 { p.text_width(SOFT, more) } else { 0.0 });
        let x = inner.x + (inner.w - tw - k * 3.0) * 0.5;
        let mid = inner.y + inner.h * 0.5;
        p.rect(x - 10.0, mid - k * 1.6, tw + k * 3.0 + 20.0, k * 3.2, k, rgb(0x0c0d11));
        p.note(x + k, mid, k, ACCENT);
        let tx = x + k * 3.0;
        if inner.h > 70.0 {
            p.text(tx, mid - 2.0, BODY, line);
            p.text(tx, mid + 16.0, SOFT, more);
        } else {
            p.text(tx, mid + 5.0, BODY, line);
        }
        return;
    };
    let deck = &s.decks[d];
    let bps = deck.beat().map_or(2.0, |(g, _)| g.bpm / 60.0).max(1.0);
    let rate = f64::from(deck.loaded.as_ref().map_or(44_100, |t| t.rate.max(1)));
    let now = s.telemetry.decks[d].position / rate;
    // Thirty-two bars in view, a quarter of them already played.
    let span = 128.0 / bps;
    let from = now - span * 0.25;
    let x_of = |t: f64| inner.x + ((t - from) / span) as f32 * inner.w;
    let head = (inner.h * 0.3).clamp(18.0, 40.0);
    let top = Rect::new(inner.x + 2.0, inner.y + 2.0, inner.w - 4.0, head);
    if let Some(t) = &deck.loaded {
        let len = t.frames as f64 / rate;
        for (n, ph) in t.phrases.iter().enumerate() {
            let end = t.phrases.get(n + 1).map_or(len, |q| q.start);
            let (a, b) = (x_of(ph.start).max(top.x), x_of(end).min(top.x + top.w));
            if b - a < 1.0 {
                continue;
            }
            let c = section_colour(ph.kind);
            let past = end <= now;
            p.gradient(
                a,
                top.y,
                b - a - 1.0,
                top.h,
                4.0,
                fade(c, if past { 0x40 } else { 0xa0 }),
                fade(c, 0x30),
                0.0,
                0,
            );
            if b - a > 50.0 {
                let name = section_name(ph.kind);
                p.text_in(a + 6.0, top.y + 15.0, b - a - 10.0, Style { colour: TEXT, ..LABEL }, name);
            }
        }
        // The waveform over the sections, from the track's overview.
        let bins = t.overview.len();
        if bins > 0 && len > 0.0 {
            let mut x = top.x;
            while x < top.x + top.w {
                let at = from + f64::from((x - inner.x) / inner.w) * span;
                if (0.0..len).contains(&at) {
                    let v = f32::from(t.overview[((at / len) * bins as f64) as usize % bins]) / 255.0;
                    let hh = v * (top.h - 4.0) * 0.5;
                    let mid = top.y + top.h * 0.5 + 4.0;
                    p.rect(x, mid - hh, 1.5, hh * 2.0, 0.0, fade(rgb(0xffffff), if at < now { 0x30 } else { 0x60 }));
                }
                x += 3.0;
            }
        }
    }
    let n = l.groups.len().max(1);
    let body = Rect::new(inner.x + 2.0, top.y + top.h + 3.0, inner.w - 4.0, inner.h - head - 7.0);
    let lane = body.h / n as f32;
    let play = x_of(now);
    let steps = ((body.x + body.w - play) / 10.0).clamp(8.0, 96.0) as usize;
    let ahead = l.lanes(128.0 * 0.75, steps);
    let w = (body.x + body.w - play) / steps as f32;
    for g in 0..n {
        let y = body.y + g as f32 * lane;
        p.rect(body.x, y + 1.0, body.w, lane - 2.0, 3.0, fade(rgb(0xffffff), 0x06));
        let Some(i) = (0..l.patch.fixtures.len()).find(|&i| l.group_of(i) == Some(g)) else { continue };
        // Runs of the same colour join into one clip.
        let mut k = 0;
        while k < ahead.len() {
            let c = shade(ahead[k][i]);
            let mut e = k + 1;
            while e < ahead.len() && near(shade(ahead[e][i]), c) {
                e += 1;
            }
            let (x0, x1) = (play + k as f32 * w, play + e as f32 * w);
            if c & 0x00ff_ffff != 0 {
                p.gradient(
                    x0 + 1.0,
                    y + 2.0,
                    x1 - x0 - 2.0,
                    lane - 4.0,
                    3.0,
                    c,
                    fade(c, 0x90),
                    1.0,
                    fade(rgb(0xffffff), 0x30),
                );
            }
            k = e;
        }
        if lane >= 16.0 {
            let name = l.groups.get(g).map_or("ALL", |s| s.as_str());
            p.text_in(body.x + 6.0, y + lane * 0.5 + 5.0, play - body.x - 10.0, Style { colour: TEXT, ..SOFT }, name);
        }
    }
    // Bars every four beats, brighter every four bars, then the playhead.
    let first = (from * bps / 4.0).ceil() as i64;
    for bar in first.. {
        let x = x_of(bar as f64 * 4.0 / bps);
        if x > inner.x + inner.w {
            break;
        }
        let a = if bar % 4 == 0 { 0x30 } else { 0x12 };
        p.rect(x, body.y, 1.0, body.h, 0.0, fade(rgb(0xffffff), a));
    }
    p.glow(play - 3.0, inner.y, 6.0, inner.h, 3.0, 4.0, fade(ACCENT, 0xa0));
    p.rect(play - 1.0, inner.y, 2.0, inner.h, 1.0, ACCENT);
}

/// Whether two clip colours are close enough to read as one.
fn near(a: u32, b: u32) -> bool {
    (0..3).all(|k| ((a >> (k * 8)) & 0xff).abs_diff((b >> (k * 8)) & 0xff) < 24)
}

fn section_colour(k: djsugar_engine::phrases::PhraseKind) -> u32 {
    use djsugar_engine::phrases::PhraseKind as K;
    match k {
        K::Intro | K::Outro => rgb(0x5a6478),
        K::Verse => rgb(0x1fa3a8),
        K::Chorus => rgb(0x3d8bff),
        K::Build => rgb(0xffb020),
        K::Drop => rgb(0xff3d7f),
        K::Breakdown => rgb(0x8a5cff),
    }
}

fn section_name(k: djsugar_engine::phrases::PhraseKind) -> &'static str {
    use djsugar_engine::phrases::PhraseKind as K;
    match k {
        K::Intro => "INTRO",
        K::Verse => "VERSE",
        K::Chorus => "CHORUS",
        K::Build => "BUILD",
        K::Drop => "DROP",
        K::Breakdown => "BREAK",
        K::Outro => "OUTRO",
    }
}

fn part_name(p: Part) -> &'static str {
    match p {
        Part::Groove => "groove",
        Part::Build => "build",
        Part::Drop => "drop",
        Part::Break => "break",
    }
}

/// The attribute strip: colour, intensity, strobe, movement speed and smoke, each a level a finger drags.
fn attributes(p: &mut Painter, s: &mut State, r: Rect) {
    let l = &s.lights;
    let h = l.hands;
    let held = |k: usize| l.mode != Mode::Hybrid || h.held[k];
    let (dim, strobe, fog) = (h.dim, h.strobe, l.fog);
    let (d_on, s_on, c_on) = (held(0), held(3), held(1));
    let n = 4.0;
    let w = (r.w - 3.0 * 6.0 - r.w * 0.24) / n;
    let cw = r.w * 0.24;
    // Colour as a rainbow bar with the picked hue marked.
    let cr = Rect::new(r.x, r.y, cw, TOUCH);
    let steps = 12;
    for k in 0..steps {
        let a = hue(k as f32 / steps as f32, h.sat.max(0.4), 1.0);
        let c = rgb(((a[0] * 255.0) as u32) << 16 | ((a[1] * 255.0) as u32) << 8 | (a[2] * 255.0) as u32);
        let sw = cr.w / steps as f32;
        p.rect(cr.x + k as f32 * sw, cr.y, sw + 0.5, cr.h, 0.0, c);
    }
    p.outlined(cr.x, cr.y, cr.w, cr.h, 10.0, 0, 1.0, EDGE);
    let x = cr.x + h.hue * cr.w;
    p.outlined(x - 6.0, cr.y + 3.0, 12.0, cr.h - 6.0, 6.0, 0, 2.0, if c_on { TEXT } else { DIM });
    p.text(cr.x + 10.0, cr.y + cr.h * 0.5 + 5.0, Style { colour: INK, ..LABEL }, "COLOUR");
    hit(s, cr, Target::Light(Lx::Colour));
    let mut x = r.x + cw + 6.0;
    fader(p, s, Rect::new(x, r.y, w, TOUCH), "INTENSITY", dim, d_on, Lx::Fader(1));
    x += w + 6.0;
    fader(p, s, Rect::new(x, r.y, w, TOUCH), "STROBE", strobe, s_on, Lx::Fader(2));
    x += w + 6.0;
    let speed = s.lights.speed;
    fader(p, s, Rect::new(x, r.y, w, TOUCH), "MOVEMENT", speed, s.lights.motion.is_some(), Lx::Fader(3));
    x += w + 6.0;
    fader(p, s, Rect::new(x, r.y, w, TOUCH), "SMOKE", fog, fog > 0.0, Lx::Fader(4));
}

/// The settings: frame rate, the strobe limit and flicker guard, starting with the music, master, and how late
/// each output shows a look.
fn settings(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right) = (r.x + 14.0, r.x + r.w - 14.0);
    let mut y = r.y + 14.0;
    let wide = r.w > 720.0;
    let col = if wide { (right - left - 20.0) * 0.5 } else { right - left };
    p.text(left, y + 14.0, TITLE, "Settings");
    y += 30.0;
    let set = s.lights.set;
    p.text(left, y + 12.0, LABEL, "FRAME RATE (FRAMES A SECOND)");
    y += 20.0;
    let rates: Vec<String> = crate::lights::Setup::RATES.iter().map(|r| r.to_string()).collect();
    let items: Vec<(&str, bool, u32, Lx)> = rates
        .iter()
        .enumerate()
        .map(|(n, name)| (name.as_str(), set.fps == crate::lights::Setup::RATES[n], ACCENT, Lx::Rate(n as u8)))
        .collect();
    let (_, last) = chips(p, s, left, y, left + col, &items);
    y = last + TOUCH + 12.0;
    p.text(left, y + 12.0, LABEL, "SAFETY");
    y += 20.0;
    let cap = format!("STROBE LIMIT {:.0}%", set.strobe_cap * 100.0);
    let items = [
        ("-", false, ACCENT, Lx::Cap(-1)),
        (cap.as_str(), false, ACCENT, Lx::Cap(0)),
        ("+", false, ACCENT, Lx::Cap(1)),
    ];
    let (_, last) = chips(p, s, left, y, left + col, &items);
    y = last + TOUCH + 6.0;
    let items = [
        ("FLICKER GUARD", set.guard, AMBER, Lx::Guard),
        ("START WITH THE MUSIC", set.auto_start, ACCENT, Lx::AutoStart),
    ];
    let (_, last) = chips(p, s, left, y, left + col, &items);
    y = last + TOUCH + 6.0;
    p.text_in(left, y + 12.0, col, SOFT, "The guard keeps strobes and the phone strobe under 3 flashes a second");
    y += 30.0;
    // Master lives in the bar above too; here when the page has the room.
    if y + 2.0 * TOUCH < r.y + r.h {
        let master = s.lights.master;
        fader(p, s, Rect::new(left, y, col.min(360.0), TOUCH), "MASTER", master, true, Lx::Fader(0));
    }
    // How late each output shows a look, beside the rest on a wide page, else under it.
    let (lx, mut ly) = if wide { (left + col + 20.0, r.y + 44.0) } else { (left, y + TOUCH + 16.0) };
    p.text(lx, ly + 12.0, LABEL, "LATENCY PER OUTPUT");
    ly += 22.0;
    let frame_ms = 1000 / u32::from(set.fps.max(1));
    let mut rows: Vec<(String, String)> =
        s.lights.outs.iter().map(|o| (o.name(), format!("{frame_ms} ms a frame"))).collect();
    for (i, b) in s.lights.brands.iter().enumerate() {
        let name = s.lights.rig.lights[i].out.name().to_string();
        let (late, gap) = (b.latency().as_millis(), b.min_gap().as_millis());
        rows.push((name, format!("{late} ms late, a look every {gap} ms")));
    }
    if rows.is_empty() {
        rows.push(("None yet".into(), "connect on INTERFACES".into()));
    }
    for (name, words) in rows {
        if ly + 30.0 > r.y + r.h {
            break;
        }
        p.rect(lx, ly, col, 30.0, 6.0, rgb(0x15171c));
        p.text_in(lx + 10.0, ly + 20.0, col * 0.4, BODY, &name);
        let ww = p.text_width(SOFT, &words).min(col * 0.56);
        p.text_in(lx + col - ww - 10.0, ly + 20.0, col * 0.56, SOFT, &words);
        ly += 34.0;
    }
}

/// A small drawn sign for a way out: a network of nodes, radio waves, a plug, a bulb.
fn sign(p: &mut Painter, cx: f32, cy: f32, k: f32, what: u8, c: u32) {
    match what {
        0 => {
            for (dx, dy) in [(-1.0, 0.6), (1.0, 0.6), (0.0, -0.7)] {
                p.line((cx, cy), (cx + dx * k, cy + dy * k), 2.0, fade(c, 0xa0));
                p.disc(cx + dx * k, cy + dy * k, k * 0.28, c, fade(c, 0x60));
            }
            p.disc(cx, cy, k * 0.34, c, fade(c, 0x60));
        }
        1 => {
            for n in 1..4 {
                p.arc(cx - k * 0.6, cy, k * 0.45 * n as f32, 2.0, 0.125, 0.25, fade(c, 0xff - n * 0x40));
            }
            p.disc(cx - k * 0.6, cy, k * 0.18, c, c);
        }
        2 => {
            p.outlined(cx - k * 0.5, cy - k * 0.35, k, k * 0.7, k * 0.15, 0, 2.0, c);
            p.rect(cx - k * 0.3, cy - k * 0.75, k * 0.15, k * 0.4, 0.0, c);
            p.rect(cx + k * 0.15, cy - k * 0.75, k * 0.15, k * 0.4, 0.0, c);
            p.rect(cx - k * 0.08, cy + k * 0.35, k * 0.16, k * 0.5, 0.0, c);
        }
        _ => {
            p.glow(cx - k, cy - k * 1.1, k * 2.0, k * 2.0, k, k * 0.6, fade(c, 0x50));
            p.disc(cx, cy - k * 0.2, k * 0.6, c, fade(c, 0x80));
            p.rect(cx - k * 0.3, cy + k * 0.45, k * 0.6, k * 0.35, k * 0.1, fade(c, 0xb0));
        }
    }
}

/// The first step of connecting: each way out as a card that lights when on, the search for nodes and USB
/// widgets, and what each universe carries.
fn outputs(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right) = (r.x + 12.0, r.x + r.w - 12.0);
    let mut y = r.y + 10.0;
    p.text(left, y + 16.0, TITLE, "Connect lights");
    let find = if s.lights.searching { "SEARCHING" } else { "FIND NODES AND USB" };
    let fw = chip_width(p, find);
    chip(p, s, Rect::new(right - fw, y, fw, TOUCH), find, s.lights.searching, ACCENT, Lx::Nodes);
    p.text_in(left, y + 38.0, right - left - fw - 12.0, SOFT, "Tap a way out to send the show there");
    y += TOUCH + 10.0;
    let offered = s.lights.offered();
    let mut cards: Vec<(String, String, u8, bool, Lx)> = offered
        .iter()
        .enumerate()
        .map(|(n, o)| {
            let (what, words) = match o {
                crate::lights::Out::Broadcast => (0, "Every Art-Net node on this network".to_string()),
                crate::lights::Out::Node(ip, _) => (0, format!("Art-Net node at {ip}")),
                crate::lights::Out::Sacn => (1, "Streaming ACN, a multicast group a universe".to_string()),
                crate::lights::Out::Usb(_) => (2, "USB DMX widget: universe in order of plugging".to_string()),
            };
            (o.name(), words, what, s.lights.outs.contains(o), Lx::Out(n as u8))
        })
        .collect();
    let lamps = s.lights.brands.len();
    cards.push((
        "Lamps".into(),
        format!("{lamps} added: Hue, Nanoleaf, LIFX, Mi and more"),
        3,
        s.lights.lamps_on,
        Lx::LampsOn,
    ));
    let cols = ((right - left + 10.0) / 230.0).floor().clamp(2.0, 4.0) as usize;
    let cw = (right - left - (cols - 1) as f32 * 10.0) / cols as f32;
    let ch = if r.h > 600.0 { 120.0 } else { 74.0 };
    for (n, (name, words, what, on, t)) in cards.iter().enumerate() {
        let b = Rect::new(left + (n % cols) as f32 * (cw + 10.0), y + (n / cols) as f32 * (ch + 10.0), cw, ch);
        if b.y + b.h > r.y + r.h - 4.0 {
            break;
        }
        let bad = s.lights.failing.iter().any(|e| e.contains(name.as_str()));
        let c = if bad {
            RED
        } else if *on {
            GREEN
        } else {
            theme::FAINT
        };
        if *on {
            p.glow(b.x, b.y + 4.0, b.w, b.h, 12.0, 14.0, fade(ACCENT, 0x40));
        }
        let top = if *on {
            fade(ACCENT, 0x48)
        } else if press(s, *t) {
            theme::PRESSED
        } else {
            rgb(0x262a33)
        };
        p.gradient(
            b.x,
            b.y,
            b.w,
            b.h,
            12.0,
            top,
            rgb(0x17191f),
            if *on { 1.5 } else { 1.0 },
            if *on { ACCENT } else { EDGE },
        );
        let k = (ch * 0.2).min(18.0);
        sign(p, b.x + 14.0 + k, b.y + ch * 0.5, k, *what, if *on { ACCENT } else { DIM });
        let tx = b.x + 24.0 + k * 2.0;
        p.text_in(
            tx,
            b.y + ch * 0.5 - 2.0,
            b.w - (tx - b.x) - 26.0,
            Style { colour: TEXT, ..LABEL },
            &name.to_uppercase(),
        );
        p.text_in(tx, b.y + ch * 0.5 + 16.0, b.w - (tx - b.x) - 10.0, SOFT, words);
        dot(p, b.x + b.w - 14.0, b.y + 14.0, c);
        hit(s, b, Target::Light(*t));
    }
    y += cards.len().div_ceil(cols) as f32 * (ch + 10.0) + 6.0;
    let frames = s.lights.dmx();
    for (u, frame) in frames.iter().take(((r.y + r.h - y - 24.0) / 20.0).max(0.0) as usize) {
        let n = s.lights.patch.fixtures.iter().filter(|f| f.universe == *u).count();
        let lit = frame.iter().filter(|&&v| v > 0).count();
        let words = format!("Universe {}: {n} fixture{}, {lit} channels lit", u + 1, if n == 1 { "" } else { "s" });
        p.text_in(left, y + 14.0, right - left, BODY, &words);
        y += 20.0;
    }
    note(p, s, left, y + 14.0, right - left);
}

/// Everyday lamps: those heard on the network as cards to pair, those added as cards to test, the torch and
/// the screen; an empty room that says how to get a lamp heard.
fn lamps(p: &mut Painter, s: &mut State, r: Rect) {
    let (left, right) = (r.x + 12.0, r.x + r.w - 12.0);
    let mut y = r.y + 10.0;
    let search = if s.lights.hearing { "LISTENING" } else { "FIND LAMPS" };
    let items = [
        (search, s.lights.hearing, ACCENT, Lx::Lamps),
        ("PHONE STROBE", s.lights.brands.contains(&Brand::Torch), ACCENT, Lx::Torch),
        ("ADD MI BULB", !matches!(s.lights.mi.step, MiStep::Closed), ACCENT, Lx::Mi),
        ("SMARTTHINGS", false, ACCENT, Lx::Cloud),
        ("FOLLOW THE SHOW", s.lights.lamps_on, ACCENT, Lx::LampsOn),
    ];
    let (_, last) = chips(p, s, left, y, right, &items);
    y = last + TOUCH + 8.0;
    if !matches!(s.lights.mi.step, MiStep::Closed) {
        y = mi::panel(p, s, left, right, y);
    }
    if let Some(Typing::Secret(found, step)) = s.lights.typing.clone() {
        let ask = asks(found.brand).get(step).copied().unwrap_or("");
        let who = if found.name.is_empty() { brand_name(found.brand).to_string() } else { found.name.clone() };
        p.text_in(left, y + 10.0, right - left, LABEL, &format!("{}: {}", who.to_uppercase(), ask.to_uppercase()));
        y += 18.0;
        let ok = chip_width(p, "OK");
        let no = chip_width(p, "CANCEL");
        let fw = (right - left - ok - no - 12.0).max(TOUCH);
        let secret = ask.contains("password") || ask.contains("key") || ask.contains("token");
        field(p, s, Rect::new(left, y, fw, TOUCH), "", true, secret, Lx::Find);
        chip(p, s, Rect::new(left + fw + 6.0, y, ok, TOUCH), "OK", true, ACCENT, Lx::Typed(true));
        chip(p, s, Rect::new(left + fw + ok + 12.0, y, no, TOUCH), "CANCEL", false, ACCENT, Lx::Typed(false));
        y += TOUCH + 8.0;
    }
    if let Some(Typing::Lamp(i)) = s.lights.typing {
        let was = s.lights.sets.get(i).map_or(String::new(), |l| l.name.to_uppercase());
        p.text_in(left, y + 10.0, right - left, LABEL, &format!("A NEW NAME FOR {was}"));
        y += 18.0;
        let ok = chip_width(p, "OK");
        let no = chip_width(p, "CANCEL");
        let fw = (right - left - ok - no - 12.0).max(TOUCH);
        field(p, s, Rect::new(left, y, fw, TOUCH), "", true, false, Lx::Find);
        chip(p, s, Rect::new(left + fw + 6.0, y, ok, TOUCH), "OK", true, ACCENT, Lx::Typed(true));
        chip(p, s, Rect::new(left + fw + ok + 12.0, y, no, TOUCH), "CANCEL", false, ACCENT, Lx::Typed(false));
        y += TOUCH + 8.0;
    }
    if !s.lights.failing.is_empty() {
        note(p, s, left, y + 10.0, right - left);
        y += 20.0;
    }
    let bottom = r.y + r.h - 8.0;
    if s.lights.heard.is_empty() && s.lights.brands.is_empty() {
        let t = crate::clock::now().duration_since(s.lights.born).as_secs_f32();
        empty_lamps(p, Rect::new(left, y, right - left, bottom - y), s.lights.hearing, t);
        return;
    }
    // A short page gives each lamp one wide row, its settings along the foot with its buttons.
    let tall = y + TOUCH * 2.0 + 78.0 <= bottom;
    let most = if tall { 4.0 } else { 1.0 };
    let cols = ((right - left + 10.0) / 300.0).floor().clamp(1.0, most) as usize;
    let cw = (right - left - (cols - 1) as f32 * 10.0) / cols as f32;
    let ch = if tall { TOUCH * 2.0 + 78.0 } else { TOUCH + 6.0 };
    let mut n = 0;
    let place = |n: &mut usize| {
        let b = Rect::new(left + (*n % cols) as f32 * (cw + 10.0), y + (*n / cols) as f32 * (ch + 10.0), cw, ch);
        *n += 1;
        (b.y + b.h <= bottom).then_some(b)
    };
    for i in 0..s.lights.heard.len() {
        let Some(b) = place(&mut n) else { break };
        let f = s.lights.heard[i].clone();
        let busy = s.lights.pairing.contains(&f.brand);
        let label = if busy { "WAIT" } else { action(f.brand) };
        let sub = if f.name.is_empty() { f.ip.to_string() } else { format!("{}  {}", f.name, f.ip) };
        let status = if busy { (AMBER, "PAIRING") } else { (AMBER, "FOUND") };
        let card = Card { brand: f.brand, sub: &sub, hint: hint(f.brand), status, bars: 3 };
        lamp_card(p, s, b, &card, &[(label, busy, ACCENT, Lx::Heard(i as u16))]);
    }
    for i in 0..s.lights.brands.len() {
        let Some(b) = place(&mut n) else { break };
        let brand = s.lights.brands[i];
        let name = s.lights.rig.lights[i].out.name().to_string();
        let set = s.lights.sets.get(i).cloned().unwrap_or_else(|| crate::lamps::Setting::new(&name));
        let bad = s.lights.failing.iter().any(|e| e.contains(name.as_str()));
        let out = &s.lights.rig.lights[i].out;
        let (cloud, why) = (out.via_cloud(), djsugar_light::home::Lamp::slow_reason(out));
        let status = match () {
            _ if bad => (RED, "NOT ANSWERING"),
            _ if cloud => (AMBER, "VIA CLOUD"),
            _ if brand == Brand::Miio => (GREEN, "FAST WI-FI"),
            _ => (GREEN, "READY"),
        };
        let local = brand == Brand::Torch;
        let words = match why {
            Some(why) if cloud => why,
            _ if cloud => "Through the cloud: slower",
            _ if s.lights.lamps_on => "Follows the show",
            _ => "Added: FOLLOW THE SHOW to light it",
        };
        let card = Card {
            brand,
            sub: &set.name,
            hint: words,
            status,
            bars: if local {
                0
            } else if bad {
                1
            } else {
                3
            },
        };
        let k = i as u16;
        let own = lamp_controls(brand, &set, s.lights.set.fast_torch, k);
        let own: Vec<(&str, bool, u32, Lx)> = own.iter().map(|(a, b, c, d)| (a.as_str(), *b, *c, *d)).collect();
        let ends = [("TEST", false, AMBER, Lx::TestLamp(k)), ("REMOVE", false, RED, Lx::Unlamp(k))];
        if !tall {
            p.gradient(b.x, b.y, b.w, b.h, 10.0, rgb(0x272b34), rgb(0x17191f), 1.0, EDGE);
            dot(p, b.x + 14.0, b.y + b.h * 0.5, card.status.0);
            let mut x = b.x + b.w - 3.0;
            for &(label, on, colour, t) in own.iter().chain(ends.iter()).rev() {
                let w = chip_width(p, label);
                x -= w;
                chip(p, s, Rect::new(x, b.y + 3.0, w, TOUCH), label, on, colour, t);
                x -= 6.0;
            }
            p.text_in(b.x + 26.0, b.y + b.h * 0.5 + 5.0, x - b.x - 30.0, Style { colour: TEXT, ..LABEL }, &set.name);
            continue;
        }
        lamp_card(p, s, b, &card, &ends);
        let mut x = b.x + 12.0;
        for (label, on, colour, t) in own {
            let w = chip_width(p, label);
            if x + w > b.x + b.w - 6.0 {
                break;
            }
            chip(p, s, Rect::new(x, b.y + 58.0, w, TOUCH), label, on, colour, t);
            x += w + 6.0;
        }
    }
}

/// What a lamp card says: its brand, a line under it, a hint, its status light and words, and how
/// many signal bars it shows (none for the phone's own torch and screen).
struct Card<'a> {
    brand: Brand,
    sub: &'a str,
    hint: &'a str,
    status: (u32, &'a str),
    bars: u8,
}

/// A lamp as a card: its kind drawn, brand and name, status light and signal, its buttons along the foot.
fn lamp_card(p: &mut Painter, s: &mut State, b: Rect, c: &Card, buttons: &[(&str, bool, u32, Lx)]) {
    p.gradient(b.x, b.y, b.w, b.h, 12.0, rgb(0x272b34), rgb(0x17191f), 1.0, EDGE);
    let k = 15.0;
    p.disc(b.x + 12.0 + k, b.y + 12.0 + k, k + 4.0, rgb(0x0c0d11), rgb(0x0c0d11));
    p.rim(1.0, EDGE);
    lamp_icon(p, b.x + 12.0 + k, b.y + 12.0 + k, k * 0.75, c.brand, c.status.0);
    let tx = b.x + 24.0 + k * 2.0;
    let room = b.w - (tx - b.x) - 60.0;
    p.text_in(tx, b.y + 24.0, room, Style { colour: TEXT, ..LABEL }, &brand_name(c.brand).to_uppercase());
    p.text_in(tx, b.y + 42.0, room + 50.0, SOFT, c.sub);
    dot(p, b.x + b.w - 14.0, b.y + 16.0, c.status.0);
    for n in (0..4).filter(|_| c.bars > 0) {
        let h = 4.0 + f32::from(n) * 4.0;
        let on = n < c.bars;
        let x = b.x + b.w - 50.0 + f32::from(n) * 6.0;
        p.rect(x, b.y + 22.0 - h, 4.0, h, 1.0, if on { c.status.0 } else { EDGE });
    }
    let foot = b.y + b.h - TOUCH - 6.0;
    let mut x = b.x + b.w - 6.0;
    for &(label, on, colour, t) in buttons.iter().rev() {
        let w = chip_width(p, label);
        x -= w;
        chip(p, s, Rect::new(x, foot, w, TOUCH), label, on, colour, t);
        x -= 6.0;
    }
    p.text_in(b.x + 12.0, foot - 4.0, b.w - 24.0, Style { colour: c.status.0, ..LABEL }, c.status.1);
    if x - b.x > 120.0 {
        p.text_in(b.x + 12.0, foot + TOUCH * 0.5 + 5.0, x - b.x - 18.0, SOFT, c.hint);
    }
}

/// A lamp's kind drawn small: the phone's torch, a screen, a strip, panels, or a bulb.
/// A lamp card's own buttons: where it stands in the wash, how bright at most, in the show, its name. The
/// torch is a white strobe, so its place in the colour wash gives way to how fast it may flash.
fn lamp_controls(brand: Brand, set: &crate::lamps::Setting, fast: bool, k: u16) -> Vec<(String, bool, u32, Lx)> {
    let first = match brand {
        Brand::Torch => ((if fast { "FAST FLASH" } else { "SAFE FLASH" }).into(), fast, AMBER, Lx::FastTorch),
        _ => (set.role.name().into(), false, ACCENT, Lx::LampRole(k)),
    };
    vec![
        first,
        (format!("{:.0}%", set.cap * 100.0), set.cap < 1.0, AMBER, Lx::LampCap(k)),
        ((if set.on { "IN SHOW" } else { "OUT" }).into(), set.on, GREEN, Lx::LampIn(k)),
        ("NAME".into(), false, ACCENT, Lx::LampName(k)),
    ]
}

fn lamp_icon(p: &mut Painter, cx: f32, cy: f32, k: f32, brand: Brand, c: u32) {
    match brand {
        Brand::Torch => {
            p.outlined(cx - k * 0.55, cy - k, k * 1.1, k * 2.0, k * 0.25, 0, 1.5, c);
            p.disc(cx, cy - k * 0.55, k * 0.22, c, c);
        }
        Brand::Wled | Brand::Twinkly | Brand::Govee => {
            p.line((cx - k, cy + k * 0.4), (cx + k, cy - k * 0.4), 2.0, fade(c, 0x80));
            for n in 0..4 {
                let t = n as f32 / 3.0 * 2.0 - 1.0;
                p.disc(cx + t * k, cy - t * k * 0.4, k * 0.2, c, c);
            }
        }
        Brand::Nanoleaf => {
            for (dx, up) in [(-0.55, true), (0.0, false), (0.55, true)] {
                let (x, s) = (cx + dx * k, if up { -1.0 } else { 1.0 });
                p.tri(
                    [(x, cy + s * k * 0.6), (x - k * 0.5, cy - s * k * 0.4), (x + k * 0.5, cy - s * k * 0.4)],
                    1.0,
                    c,
                );
            }
        }
        _ => sign(p, cx, cy, k, 3, c),
    }
}

/// No lamp yet: a bulb, the Wi-Fi it must share, and this device, drawn, with what to check under them.
fn empty_lamps(p: &mut Painter, r: Rect, hearing: bool, t: f32) {
    p.outlined(r.x, r.y, r.w, r.h, 12.0, rgb(0x14161b), 1.0, fade(EDGE, 0x90));
    let tall = r.h > 200.0;
    let tips: &[&str] = if tall {
        &[
            "Tap FIND LAMPS to listen on this network",
            "Make sure the bulb is switched on and on the same Wi-Fi as this device",
            "Hue: press the bridge's link button. Nanoleaf: hold power 5 s. Mi: MI BULB with its token",
            "No lamps? PHONE STROBE lights the show with this phone's torch",
        ]
    } else {
        &["Make sure the bulb is on the same Wi-Fi as this device, then FIND LAMPS"]
    };
    let k = if tall { (r.h * 0.07).clamp(18.0, 40.0) } else { (r.h * 0.13).clamp(10.0, 18.0) };
    let block = k * 3.0 + 30.0 + tips.len() as f32 * 22.0;
    let top = r.y + ((r.h - block) * 0.5).max(6.0);
    let mid = r.x + r.w * 0.5;
    let iy = top + k * 1.2;
    let c = if hearing { ACCENT } else { DIM };
    // Bulb, the air between, the device; while listening the waves walk from the device out.
    sign(p, mid - k * 4.0, iy, k, 3, AMBER);
    let walk = if hearing { (t * 1.5).fract() } else { 0.0 };
    for n in 0..3 {
        let a = 0xff - n * 0x50;
        let rad = k * (0.45 + 0.4 * n as f32 + walk * 0.4);
        p.arc(mid, iy + k * 0.8, rad, 2.0, -0.125, 0.25, fade(c, a));
    }
    p.disc(mid, iy + k * 0.8, k * 0.14, c, c);
    p.outlined(mid + k * 3.4, iy - k, k * 1.2, k * 2.0, k * 0.25, 0, 2.0, c);
    p.rect(mid + k * 3.8, iy + k * 0.75, k * 0.4, 2.0, 1.0, c);
    let mut y = iy + k * 1.8 + 20.0;
    let title = if hearing { "Listening for lamps on this Wi-Fi..." } else { "No lamps yet" };
    let tw = p.text_width(TITLE, title);
    p.text(mid - tw * 0.5, y, TITLE, title);
    for line in tips {
        y += 22.0;
        if y > r.y + r.h - 6.0 {
            break;
        }
        let w = p.text_width(BODY, line).min(r.w - 24.0);
        p.text_in(mid - w * 0.5, y, r.w - 24.0, Style { colour: DIM, ..BODY }, line);
    }
}

/// How the stage draws a fixture: a moving beam, a bar on the floor, or a fixed wash.
#[derive(Clone, Copy, PartialEq)]
enum Beam {
    Moving,
    Bar,
    Wash,
}

fn beam(f: &djsugar_light::patch::Fixture) -> Beam {
    if moves(f) {
        Beam::Moving
    } else if f.definition.kind == Kind::Bar {
        Beam::Bar
    } else {
        Beam::Wash
    }
}

fn stage(p: &mut Painter, s: &mut State, r: Rect) {
    let r = Rect::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, r.h - 16.0);
    p.rect(r.x, r.y, r.w, r.h, 12.0, rgb(0x08080a));
    hit(s, r, Target::Light(Lx::Stage));
    let t = crate::clock::now().duration_since(s.lights.born).as_secs_f32();
    if s.lights.flat {
        edit::draw_plan(p, s, r, t)
    } else {
        let l = &s.lights;
        let venue = super::stage3d::room(&l.patch);
        let cam = super::stage3d::eye(&venue, l.orbit, l.zoom);
        let lamps = l.lamp_looks();
        let (patch, looks) = (&l.patch, &l.looks[..]);
        let fx = l.sfx.engine.state(crate::clock::now());
        let things = l.things();
        let cover = l.sel.and_then(|o| match o {
            crate::lights::spots::Obj::Gear(i) => l.room.get(usize::from(i)),
            _ => None,
        });
        let cover = cover.and_then(|g| {
            let (wide, reach) = g.kind.coverage()?;
            Some(super::stage3d::Cover { at: g.at, dir: g.facing(), wide, reach })
        });
        let st = super::stage3d::Stage {
            venue: &venue,
            cam,
            patch,
            looks,
            lamps: &lamps,
            phone: l.phone_zone(),
            things: &things,
            cover,
            sel: l.sel,
            fx: &fx,
            killed: l.sfx.engine.killed(),
            time: t,
        };
        super::stage3d::draw(p, r, &st, djsugar_engine::background::heat() >= djsugar_engine::background::HOT);
        screens::stage(p, r, &st.cam, t);
        let mut x = r.x + 8.0;
        for (k, (name, orbit)) in super::stage3d::VIEWS.into_iter().enumerate() {
            let (w, on) = (chip_width(p, name), s.lights.orbit == orbit);
            chip(p, s, Rect::new(x, r.y + r.h - TOUCH - 8.0, w, TOUCH), name, on, ACCENT, Lx::Cam(k as u8));
            x += w + 6.0;
        }
    }
    let label = if s.lights.flat { "3D" } else { "2D" };
    chip(p, s, Rect::new(r.x + r.w - TOUCH - 8.0, r.y + 8.0, TOUCH, TOUCH), label, false, ACCENT, Lx::Flat);
    screens::panel(p, s, r);
    edit::overlay(p, s, r);
}

/// The phone on the booth from above: a dark slab, its camera bump and the flash, white while the torch is lit.
fn phone(p: &mut Painter, cx: f32, cy: f32, k: f32, lit: f32) {
    let (w, h) = (k * 0.5, k);
    if lit > 0.02 {
        p.glow(cx - k * 1.5, cy - h - k * 1.5, k * 3.0, k * 3.0, k * 1.5, k * 0.5, fade(TEXT, (lit * 160.0) as u32));
    }
    p.outlined(cx - w, cy - h, w * 2.0, h * 2.0, w * 0.4, rgb(0x0e0f13), 1.0, theme::BORDER);
    p.rect(cx - w * 0.75, cy - h * 0.88, w * 0.9, h * 0.45, w * 0.25, theme::RAISED);
    p.disc(
        cx + w * 0.45,
        cy - h * 0.66,
        (k * 0.09).max(2.0),
        if lit > 0.02 { TEXT } else { theme::RAISED },
        theme::BORDER,
    );
}

impl State {
    /// The music as the lights read it: the loudest playing deck's beat, section and energy.
    fn light_music(&self) -> crate::lights::Music {
        use crate::lights::Music;
        let level = self.telemetry.main_peak[0].max(self.telemetry.main_peak[1]).clamp(0.0, 1.0);
        let (lead, playing) = self.light_lead();
        let Some(d) = lead else { return Music { level, ..Music::default() } };
        let mut m = Music { playing: true, level, mixing: playing > 1, ..Music::default() };
        let pos = self.telemetry.decks[d].position;
        if let Some((g, b)) = self.decks[d].beat() {
            m.bpm = g.bpm as f32;
            m.beat = ((pos - g.first_beat) / b).max(0.0);
        }
        if let Some(l) = &self.decks[d].loaded {
            m.minor = l.key.map(|k| k.minor);
            if let Some(&[_, low, mid, _]) = l.detail.get(pos.max(0.0) as usize / crate::state::DETAIL_FRAMES) {
                (m.low, m.vocal) = (f32::from(low) / 255.0, f32::from(mid) / 255.0);
            }
            let at = pos / f64::from(l.rate.max(1));
            use djsugar_engine::phrases::PhraseKind as K;
            let part = |k: K| match k {
                K::Build => Part::Build,
                K::Drop => Part::Drop,
                K::Breakdown => Part::Break,
                _ => Part::Groove,
            };
            let beat_of = |secs: f64| {
                self.decks[d].beat().map_or(0.0, |(g, b)| (secs * f64::from(l.rate.max(1)) - g.first_beat) / b)
            };
            let now = l.phrases.iter().rposition(|ph| ph.start <= at);
            if let Some(ph) = now.map(|i| l.phrases[i]) {
                (m.part, m.energy, m.part_at) = (part(ph.kind), ph.energy, beat_of(ph.start));
            }
            let next = now.map_or(0, |i| i + 1);
            m.next = l.phrases.get(next).map(|ph| (part(ph.kind), beat_of(ph.start)));
        }
        m.fx = self.torch_fx(d);
        m.heard = self.heard_late();
        m
    }

    /// The effect the torch follows: the most mixed of the lit slots, else the lead deck's filter knob turned.
    fn torch_fx(&self, d: usize) -> Option<(crate::torchshow::Fx, f32)> {
        let slots = self.fx.iter().flat_map(|(slots, mix)| slots.iter().filter(|s| s.1).map(move |s| (s.0, *mix)));
        let played = slots.filter_map(|(kind, mix)| {
            Some((crate::torchshow::fx_of(djsugar_engine::effect_name(f64::from(kind)))?, mix))
        });
        let filter = (self.decks[d].knobs[3] - 0.5).abs() * 2.0;
        let knob = (filter > 0.1).then_some((crate::torchshow::Fx::Rise, filter));
        played.chain(knob).max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Seconds from the engine writing the music to it being heard on the main output the crowd hears: lamps
    /// and the torch follow that one, not the DJ's headphones. The buffer stands in where the device says nothing.
    fn heard_late(&self) -> f32 {
        let buffer = self.control.as_ref().map_or(0.0, |c| c.value("[App]", "output_latency_ms") / 1000.0);
        let main = self.outs.iter().position(|o| o.role == djsugar_engine::Role::Master).unwrap_or(0);
        djsugar_engine::heard_after(main, f64::from(self.out_rate.max(1)), buffer.max(djsugar_engine::output_delay()))
            as f32
    }

    /// The deck leading the show (the loudest playing) and how many play.
    fn light_lead(&self) -> (Option<usize>, usize) {
        let playing: Vec<usize> =
            (0..self.decks.len()).filter(|&d| self.telemetry.decks[d].playing && self.decks[d].volume > 0.05).collect();
        let lead = playing.iter().copied().max_by(|&a, &b| {
            let v = |d: usize| self.decks[d].volume * self.telemetry.decks[d].peak.max(0.01);
            v(a).total_cmp(&v(b))
        });
        (lead, playing.len())
    }

    /// Writes or reads the lead song's script when the lead changes, or once its map or Flow's plan comes.
    fn light_song(&mut self) {
        let Some(d) = self.light_lead().0 else { return };
        let Some(l) = &self.decks[d].loaded else { return };
        let Some(path) = l.entry.path() else { return };
        let plan = self.flow_plan.as_ref().and_then(|&(x, y, ref p)| {
            let n = self.decks[d].load_number;
            let bpm = self.decks[d].beat().map_or(120.0, |(g, _)| g.bpm as f32);
            (n == x)
                .then(|| crate::lightsong::window(p.out_at, p.bars, p.swap, bpm))
                .or_else(|| (n == y).then(|| crate::lightsong::window(p.in_at, p.bars, p.swap, bpm)))
        });
        let mixes = plan.unwrap_or_default();
        let same = self.lights.script.as_ref().is_some_and(|s| s.path == path && s.song.mixes.len() == mixes.len());
        if same {
            return;
        }
        let Some(map) = crate::prepare::map::get(path) else { return };
        let lines: Vec<(f64, f64)> =
            l.lyrics.lines.windows(2).filter_map(|w| Some((w[0].start?, w[1].start?))).collect();
        let song = crate::lightsong::song(&map, &l.entry.folder, &lines, &mixes);
        let script = crate::lightsong::script(path, &song, &self.lights.style);
        self.lights.script = Some(crate::lightsong::Lit { path: path.to_path_buf(), song, script });
    }

    /// Each frame, seen or not: the show follows the music and the rig is sent its channels.
    pub(crate) fn light_tick(&mut self) {
        self.light_song();
        let m = self.light_music();
        self.lights.frame(m);
        self.sfx_tick(m);
        self.gear_tick(m);
        let (master, blackout) = (self.lights.master, self.lights.blackout);
        self.console.tick(m.beat, master, blackout);
        self.console.lay(&mut self.lights.looks);
        self.lights.tick();
        let l = &mut self.lights;
        l.zoom += (l.zoom_to - l.zoom) * 0.3;
    }

    /// The stage's eye at `zoom` spread by `by`: there at once under a pinch's fingers, eased to under a wheel.
    pub(crate) fn stage_spread(&mut self, zoom: f32, by: f32, at_once: bool) {
        let l = &mut self.lights;
        l.zoom_to = super::stage3d::zoomed(zoom, by);
        if at_once {
            l.zoom = l.zoom_to;
        }
    }

    pub(crate) fn light_press(&mut self, t: Lx, x: f32, y: f32) {
        if let Lx::Sfx(t) = t {
            return self.sfx_press(t);
        }
        if let Lx::Vid(op) = t {
            return screens::act(op, "");
        }
        if let Lx::Gear(t) = t {
            self.gear_press(t);
            return self.lights.keep();
        }
        if self.pro_press(t) {
            return;
        }
        match t {
            Lx::Stage => return self.stage_press(x, y),
            Lx::Thing(a) => return self.act(a),
            _ => {}
        }
        let was = self.lights.typing.clone();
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
            Lx::GroupOf(i) => l.next_group(usize::from(i)),
            Lx::Only(0) => l.only = None,
            Lx::Only(n) => l.only = Some(n - 1),
            Lx::NewGroup => l.add_group(),
            Lx::Rename => {
                if let Some(g) = l.only
                    && l.typing.is_none()
                {
                    l.begin_typing(Typing::Group(usize::from(g)));
                }
            }
            Lx::Add(k) => {
                l.mark();
                let (at, group) = (l.next_spot(), l.only.map_or(0, usize::from));
                l.picked = Some(l.add_starter(usize::from(k), at, group));
                l.adding = false;
            }
            Lx::Remove => {
                l.mark();
                l.remove();
            }
            Lx::Adding => (l.adding, l.browsing) = (!l.adding, false),
            Lx::HomeLamp => {
                (l.adding, l.page) = (false, 1);
                l.find_lamps();
            }
            Lx::Kit(n) => {
                l.mark();
                l.sfx.add(djsugar_light::special::Kind::ALL[usize::from(n) % KITS.len()]);
                l.adding = false;
            }
            Lx::Undo => l.undo(),
            Lx::OnlyLamps => {
                l.only_lamps();
                l.adding = false;
            }
            Lx::Move(u, a) => l.shift(i32::from(u), i32::from(a)),
            Lx::Flat => l.flat = !l.flat,
            Lx::Cam(k) => (l.orbit, l.zoom_to) = (super::stage3d::VIEWS[usize::from(k).min(2)].1, 1.0),
            Lx::Library => {
                l.adding = false;
                l.open_library();
            }
            Lx::Find => {
                if l.typing.is_none() {
                    l.begin_typing(Typing::Find);
                }
            }
            Lx::Hit(i) => l.chosen = Some((usize::from(i), 0)),
            Lx::Layout(n) => {
                if let Some(c) = &mut l.chosen {
                    c.1 = usize::from(n);
                }
            }
            Lx::Patch => {
                l.mark();
                l.add_chosen();
            }
            Lx::Close => {
                l.browsing = false;
                if l.typing == Some(Typing::Find) {
                    l.typed_end(false);
                }
            }
            Lx::Gdtf => l.import_gdtf(),
            Lx::Typed(keep) => l.typed_end(keep),
            Lx::Out(n) => {
                if let Some(o) = l.offered().get(usize::from(n)).cloned() {
                    l.toggle(o);
                }
            }
            Lx::Nodes => l.find_nodes(),
            Lx::LampsOn => {
                l.lamps_on = !l.lamps_on;
                l.keep_switches();
            }
            Lx::Lamps => l.find_lamps(),
            Lx::Torch => match l.brands.iter().position(|&b| b == Brand::Torch) {
                Some(i) => l.remove_lamp(i),
                None => {
                    l.mark_lamps();
                    l.add_torch();
                }
            },
            Lx::Cloud => l.start_cloud(Brand::SmartThings),
            Lx::Mi => l.open_mi(None),
            Lx::MiRegion(n) => l.mi.region = usize::from(n),
            Lx::MiBox(n) => l.mi_box(mi::FIELDS[usize::from(n) % mi::FIELDS.len()]),
            Lx::MiGo => l.mi_go(),
            Lx::MiManual => l.mi_manual(),
            Lx::MiBulb(i) => l.mi_pick(usize::from(i)),
            Lx::MiClose => l.close_mi(),
            Lx::Heard(i) => {
                if let Some(f) = l.heard.get(usize::from(i)).cloned()
                    && !l.pairing.contains(&f.brand)
                {
                    l.start_pairing(f);
                }
            }
            Lx::Unlamp(i) => l.remove_lamp(usize::from(i)),
            Lx::Perform(on) => {
                (l.perform, l.console, l.lamp_live) = (on, false, false);
                if usize::from(l.page) >= PAGES.len() {
                    l.page = 0;
                }
            }
            Lx::Console => (l.console, l.page, l.lamp_live) = (true, pro::PROGRAM, false),
            Lx::Lamp(pad) => self.lamp_pad(pad, x, y),
            Lx::Next(true) if usize::from(l.page) + 1 >= PAGES.len() => l.perform = true,
            Lx::Next(true) => l.page += 1,
            Lx::Next(false) => l.page = l.page.saturating_sub(1),
            Lx::Test(i) => l.test_flash(false, usize::from(i)),
            Lx::TestLamp(i) => l.test_flash(true, usize::from(i)),
            Lx::LampRole(i) => l.set_lamp(usize::from(i), |set| set.role = set.role.next()),
            Lx::LampCap(i) => l.set_lamp(usize::from(i), crate::lamps::Setting::next_cap),
            Lx::LampIn(i) => l.set_lamp(usize::from(i), |set| set.on = !set.on),
            Lx::LampName(i) => {
                if l.typing.is_none() {
                    l.begin_typing(Typing::Lamp(usize::from(i)));
                }
            }
            Lx::Rate(n) => {
                l.set.fps = crate::lights::Setup::RATES[usize::from(n) % 4];
                l.keep_switches();
            }
            Lx::Cap(d) => {
                l.set.strobe_cap = (l.set.strobe_cap + f32::from(d) * 0.1).clamp(0.1, 1.0);
                l.keep_switches();
            }
            Lx::Guard => {
                l.set.guard = !l.set.guard;
                l.keep_switches();
            }
            Lx::AutoStart => {
                l.set.auto_start = !l.set.auto_start;
                l.keep_switches();
            }
            Lx::FastTorch => {
                l.set.fast_torch = !l.set.fast_torch;
                l.keep_switches();
            }
            Lx::Bank(n) => l.bank = n,
            Lx::Hue(n) => {
                let (h, sat) = COLOURS[usize::from(n) % COLOURS.len()];
                (l.hands.hue, l.hands.sat, l.hands.held[1]) = (h, sat, true);
                if l.mode == Mode::Auto {
                    l.mode = Mode::Hybrid;
                }
            }
            Lx::Motion(n) => {
                let m = crate::lights::Motion::ALL[usize::from(n) % 4];
                l.motion = if l.motion == Some(m) { None } else { Some(m) };
            }
            Lx::Strobe(n) => {
                let v = STROBES[usize::from(n) % STROBES.len()].1;
                (l.hands.strobe, l.hands.held[3]) = (v, v > 0.0);
                if l.mode == Mode::Auto && v > 0.0 {
                    l.mode = Mode::Hybrid;
                }
            }
            _ => self.light_at(t, x, y, (0.0, 0.0)),
        }
        if self.lights.typing.is_some() && self.lights.typing != was {
            self.caret = crate::edit::Caret::end(&self.lights.text);
        }
        self.lights.keep();
    }

    /// A finger on a continuous control, at (`x`, `y`) having moved by `delta`.
    pub(crate) fn light_at(&mut self, t: Lx, x: f32, y: f32, delta: (f32, f32)) {
        let Some(r) = self.rect_of(Target::Light(t)) else { return };
        if self.pro_at(t, r, (x, y), delta) {
            return;
        }
        let (u, v) = (((x - r.x) / r.w).clamp(0.0, 1.0), ((y - r.y) / r.h).clamp(0.0, 1.0));
        match t {
            Lx::Thing(a) => return self.act_at(a, u),
            Lx::Stage if self.stage_drag(x, y) || self.lights.flat => return,
            _ => {}
        }
        let l = &mut self.lights;
        match t {
            Lx::Fader(0) => l.master = u,
            Lx::Fader(1) => (l.hands.dim, l.hands.held[0]) = (u, true),
            Lx::Fader(2) => (l.hands.strobe, l.hands.held[3]) = (u, true),
            Lx::Fader(3) => l.speed = u,
            Lx::Fader(_) => l.fog = u,
            Lx::Colour => (l.hands.hue, l.hands.held[1]) = (u, true),
            Lx::Cell(universe) => {
                let cols = 32.0;
                let c =
                    (u * cols).min(cols - 1.0) as u16 + (v * 512.0 / cols).min(512.0 / cols - 1.0) as u16 * cols as u16;
                l.place(universe, c + 1);
            }
            Lx::Stage => {
                l.orbit.0 += delta.0 * 0.01;
                l.orbit.1 = (l.orbit.1 + delta.1 * 0.01).clamp(0.0, 1.2);
            }
            Lx::Lamp(lamplive::Pad::Intensity) => l.set_show(|show| show.intensity = u),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn setup_steps_are_numbered_one_to_the_last_with_no_repeats() {
        let marks: Vec<String> = (0..super::PAGES.len()).map(super::step_mark).collect();
        let want: Vec<String> = (1..=super::PAGES.len()).map(|n| n.to_string()).collect();
        assert_eq!(marks, want);
    }

    use super::*;
    use crate::state::View;

    /// The stage page as pictures: the plan and the 3D view with a light picked, its menu on each page, and
    /// the add menu, written where STAGE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn stage_shots() {
        let Ok(dir) = std::env::var("STAGE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h, scale) = (1280.0f32, 720.0f32, 1.5f32);
        let (mut s, mut p) = shown(w, h, 4);
        s.lights.sfx.add(djsugar_light::special::Kind::Hazer);
        s.lights.sfx.add(djsugar_light::special::Kind::Flame);
        s.lights.add_lamp(Brand::Hue, Box::new(Far));
        s.lights.add_lamp(Brand::Nanoleaf, Box::new(Far));
        s.lights.frame(crate::lights::Music { playing: true, bpm: 124.0, level: 0.8, ..Default::default() });
        let picture = |s: &mut State, name: &str| {
            let font = include_bytes!("../../../../res/fonts/Inter.ttf");
            let mut p = Painter::new(sugar_ui::Fonts::new(font).with_spare(crate::spare_font));
            let mut r = sugar_ui::Renderer::offscreen((w * scale) as u32, (h * scale) as u32).expect("a software GPU");
            s.tick();
            p.begin(scale);
            crate::sugar::paint(&mut p, s, w, h);
            let ground = p.ground();
            r.render(&mut p, ground);
            let mut out = format!("P6\n{} {}\n255\n", (w * scale) as u32, (h * scale) as u32).into_bytes();
            r.read(|px| {
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for b in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[b[2], b[1], b[0]]);
                    }
                }
            });
            std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
        };
        repaint(&mut s, &mut p, w, h);
        let sel = crate::lights::spots::Obj::Fixture(0);
        s.lights.select(Some(sel));
        picture(&mut s, "stage_3d_picked");
        s.lights.flat = true;
        picture(&mut s, "stage_2d_picked");
        for (tab, name) in [(0u8, "menu_look"), (1, "menu_output"), (2, "menu_control")] {
            s.lights.menu = Some(crate::lights::spots::Menu { obj: sel, at: (500.0, 60.0), tab, first: 0 });
            picture(&mut s, name);
        }
        s.lights.menu = None;
        s.lights.adding_at = Some((80.0, 40.0));
        picture(&mut s, "menu_add");
        s.lights.adding_at = None;
        s.lights.flat = false;
        s.lights.select(Some(crate::lights::spots::Obj::Fx(0)));
        picture(&mut s, "stage_3d_smoke_picked");
        use crate::lights::room::{Cat, Layout};
        let room = s.lights.venue().size;
        s.lights.room.extend(Layout::ClubPa.gear(room));
        let top = crate::lights::spots::Obj::Gear(0);
        s.lights.select(Some(top));
        picture(&mut s, "gear_3d_club");
        s.lights.flat = true;
        picture(&mut s, "gear_2d_club");
        s.lights.flat = false;
        for (tab, name) in [(0u8, "gear_menu_look"), (1, "gear_menu_output"), (2, "gear_menu_control")] {
            s.lights.menu = Some(crate::lights::spots::Menu { obj: top, at: (500.0, 60.0), tab, first: 0 });
            picture(&mut s, name);
        }
        let ears = s.lights.room.iter().position(|g| g.kind.job() == crate::lights::room::Job::Ears).unwrap_or(0);
        let ears = crate::lights::spots::Obj::Gear(ears as u16);
        s.lights.select(Some(ears));
        s.lights.menu = Some(crate::lights::spots::Menu { obj: ears, at: (500.0, 60.0), tab: 2, first: 0 });
        picture(&mut s, "gear_menu_headphones");
        s.lights.menu = None;
        s.lights.select(None);
        s.lights.adding_at = Some((80.0, 40.0));
        for (shelf, name) in [(Cat::Audio, "picker_speakers"), (Cat::Dj, "picker_dj"), (Cat::Mics, "picker_mics")] {
            s.lights.shelf = shelf;
            picture(&mut s, name);
        }
        s.lights.query = "sub".into();
        picture(&mut s, "picker_search");
        s.lights.query.clear();
        s.lights.adding_at = None;
        s.lights.room = Layout::SevenOne.gear(room);
        picture(&mut s, "gear_3d_seven_one");
    }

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

    fn repaint(s: &mut State, p: &mut Painter, w: f32, h: f32) {
        s.tick();
        p.begin(1.0);
        crate::sugar::paint(p, s, w, h);
    }

    const SHAPES: [(f32, f32); 3] = [(844.0, 390.0), (1280.0, 800.0), (1920.0, 1080.0)];

    fn fits(s: &State, w: f32, h: f32, what: &str) {
        for hit in s.hits.iter().filter(|h| matches!(h.target, Target::Light(_))) {
            let r = hit.rect;
            assert!(r.w >= TOUCH - 0.5 && r.h >= TOUCH - 0.5, "{w}x{h} {what}: {:?} {r:?}", hit.target);
            assert!(r.x >= -0.5 && r.x + r.w <= w + 0.5, "{w}x{h} {what}: {:?} off the side", hit.target);
        }
    }

    #[test]
    fn a_playing_song_lays_its_sections_over_the_lanes_and_none_leaves_the_empty_well() {
        use djsugar_engine::phrases::{Phrase, PhraseKind};
        let (mut s, mut p) = shown(1280.0, 800.0, 0);
        let r = Rect::new(0.0, 0.0, 1000.0, 160.0);
        let count = |s: &State, p: &mut Painter| {
            p.begin(1.0);
            lanes(p, s, r);
            p.quads().len()
        };
        let empty = count(&s, &mut p);
        let mut t = crate::state::Loaded::drawn(
            crate::library::file("/nowhere/x.m4a".into(), "x", "", ""),
            60,
            Default::default(),
        );
        t.phrases = [(0.0, PhraseKind::Intro), (8.0, PhraseKind::Build), (16.0, PhraseKind::Drop)]
            .map(|(start, kind)| Phrase { start, kind, energy: 5 })
            .to_vec();
        s.decks[0].loaded = Some(t);
        s.decks[0].volume = 1.0;
        s.telemetry.decks[0].playing = true;
        s.telemetry.decks[0].position = 48_000.0 * 10.0;
        s.lights.music.playing = true;
        let bare = {
            let keep = s.decks[0].loaded.as_mut().map(|t| std::mem::take(&mut t.phrases));
            let n = count(&s, &mut p);
            s.decks[0].loaded.as_mut().unwrap().phrases = keep.unwrap();
            n
        };
        let full = count(&s, &mut p);
        assert!(full >= bare + 3, "three sections drawn: {bare} -> {full}");
        assert_ne!(empty, bare, "the empty well is not the lanes");
    }

    #[test]
    fn every_page_fits_every_shape_with_targets_a_finger_can_hit() {
        for (w, h) in SHAPES {
            for page in 0..PAGES.len() as u8 + 13 {
                let setup = page < PAGES.len() as u8;
                let (mut s, mut p) = shown(w, h, if setup { page } else { page - PAGES.len() as u8 });
                if !setup {
                    s.lights.console = true;
                    repaint(&mut s, &mut p, w, h);
                }
                fits(&s, w, h, &format!("page {page}"));
                assert!(s.rect_of(Target::Light(Lx::Blackout)).is_some(), "{w}x{h}: blackout is always there");
            }
        }
    }

    #[test]
    fn the_add_picker_fits_every_shape_and_only_my_lamps_empties_the_stage() {
        for (w, h) in SHAPES {
            let (mut s, mut p) = shown(w, h, 2);
            s.light_press(Lx::Adding, 0.0, 0.0);
            repaint(&mut s, &mut p, w, h);
            fits(&s, w, h, "picker");
            assert!(s.rect_of(Target::Light(Lx::Torch)).is_some(), "{w}x{h}: every kind is offered");
            s.light_press(Lx::OnlyLamps, 0.0, 0.0);
            repaint(&mut s, &mut p, w, h);
            assert!(s.lights.patch.fixtures.is_empty() && s.lights.undo.len() == 1);
        }
    }

    #[test]
    fn the_library_pairing_and_renaming_fit_every_shape() {
        for (w, h) in SHAPES {
            let (mut s, mut p) = shown(w, h, 0);
            s.lights.browsing = true;
            repaint(&mut s, &mut p, w, h);
            fits(&s, w, h, "library");
            s.lights.browsing = false;
            s.light_press(Lx::Only(2), 0.0, 0.0);
            s.light_press(Lx::Rename, 0.0, 0.0);
            repaint(&mut s, &mut p, w, h);
            fits(&s, w, h, "renaming");
            s.lights.typed_end(false);
            s.lights.page = 1;
            s.lights.start_cloud(Brand::SmartThings);
            repaint(&mut s, &mut p, w, h);
            fits(&s, w, h, "token");
            assert!(s.rect_of(Target::Light(Lx::Typed(true))).is_some(), "{w}x{h}: the token has its OK");
        }
    }

    #[test]
    fn the_mi_bulb_flow_fits_every_shape() {
        for (w, h) in SHAPES {
            let (mut s, mut p) = shown(w, h, 1);
            s.light_press(Lx::Mi, 0.0, 0.0);
            s.light_press(Lx::MiBox(1), 0.0, 0.0);
            s.lights.text = "secret".into();
            repaint(&mut s, &mut p, w, h);
            fits(&s, w, h, "mi sign-in");
            assert!(s.rect_of(Target::Light(Lx::MiGo)).is_some(), "{w}x{h}: the sign-in has its button");
            assert!(s.rect_of(Target::Light(Lx::MiRegion(0))).is_some(), "{w}x{h}: the regions are offered");
            s.light_press(Lx::MiManual, 0.0, 0.0);
            assert_eq!(s.lights.mi.password, "secret", "the box typed in is kept when another is tapped");
            repaint(&mut s, &mut p, w, h);
            fits(&s, w, h, "mi by hand");
            assert!(s.rect_of(Target::Light(Lx::MiBox(4))).is_some(), "{w}x{h}: the token box shows");
            s.light_press(Lx::MiClose, 0.0, 0.0);
        }
    }

    #[test]
    fn a_group_renamed_by_typing_shows_its_new_name() {
        let (mut s, mut p) = shown(1280.0, 800.0, 0);
        s.light_press(Lx::Only(1), 0.0, 0.0);
        s.light_press(Lx::Rename, 0.0, 0.0);
        assert!(s.typing());
        for _ in 0..5 {
            s.key(crate::state::Key::Backspace, crate::state::Mods::default());
        }
        s.type_text("Truss");
        s.key(crate::state::Key::Enter, crate::state::Mods::default());
        assert_eq!(s.lights.groups[0], "Truss");
        repaint(&mut s, &mut p, 1280.0, 800.0);
        assert!(!s.typing());
    }

    #[test]
    fn a_lamp_is_set_up_on_its_card_and_the_show_keeps_to_it() {
        for (w, h) in SHAPES {
            let (mut s, mut p) = shown(w, h, 1);
            s.lights.add_lamp(Brand::Wled, Box::new(Near));
            repaint(&mut s, &mut p, w, h);
            for t in [Lx::LampRole(0), Lx::LampCap(0), Lx::LampIn(0), Lx::LampName(0), Lx::Unlamp(0)] {
                assert!(s.rect_of(Target::Light(t)).is_some(), "{w}x{h}: {t:?} shown");
            }
            fits(&s, w, h, "lamp card");
        }
        let (mut s, mut p) = shown(1280.0, 800.0, 1);
        s.lights.add_lamp(Brand::Wled, Box::new(Near));
        s.lights.mode = Mode::Manual;
        s.lights.hands.dim = 1.0;
        s.light_press(Lx::LampRole(0), 0.0, 0.0);
        s.light_press(Lx::LampCap(0), 0.0, 0.0);
        assert_eq!(s.lights.sets[0].role, crate::lamps::Role::Left);
        assert!((s.lights.lamp_looks()[0].dimmer - 0.75).abs() < 1e-3, "held to its cap");
        s.light_press(Lx::LampIn(0), 0.0, 0.0);
        assert_eq!(s.lights.lamp_looks()[0].dimmer, 0.0, "out of the show it stays dark");
        s.light_press(Lx::LampName(0), 0.0, 0.0);
        assert!(s.typing());
        for _ in 0..10 {
            s.key(crate::state::Key::Backspace, crate::state::Mods::default());
        }
        s.type_text("Desk");
        s.key(crate::state::Key::Enter, crate::state::Mods::default());
        assert_eq!(s.lights.sets[0].name, "Desk");
        repaint(&mut s, &mut p, 1280.0, 800.0);
        s.light_press(Lx::Unlamp(0), 0.0, 0.0);
        assert!(s.lights.sets.is_empty() && s.lights.rig.lights.is_empty());
    }

    fn live_panel(w: f32, h: f32) -> (State, Painter) {
        let (mut s, mut p) = shown(w, h, 0);
        s.lights.add_lamp(Brand::Wled, Box::new(Near));
        s.light_press(Lx::Lamp(lamplive::Pad::Open), 0.0, 0.0);
        repaint(&mut s, &mut p, w, h);
        (s, p)
    }

    fn song(beat: f64) -> crate::lights::Music {
        crate::lights::Music { playing: true, bpm: 120.0, beat, energy: 6, ..Default::default() }
    }

    #[test]
    fn the_lamp_panel_fits_every_shape_with_each_pad() {
        use lamplive::Pad;
        for (w, h) in SHAPES {
            let (mut s, mut p) = live_panel(w, h);
            fits(&s, w, h, "lamp panel");
            let mut pads = vec![Pad::Strobe, Pad::Flash, Pad::Blackout, Pad::Intensity, Pad::Auto, Pad::NewPalette];
            pads.extend((0..13).map(Pad::Effect).chain((0..6).map(Pad::Rate)).chain((0..4).map(Pad::Speed)));
            pads.extend((0..6).map(Pad::Palette).chain((0..5).map(Pad::Mood)));
            for t in pads {
                assert!(s.rect_of(Target::Light(Lx::Lamp(t))).is_some(), "{w}x{h}: {t:?} shown");
            }
            s.light_press(Lx::Lamp(Pad::NewPalette), 0.0, 0.0);
            repaint(&mut s, &mut p, w, h);
            fits(&s, w, h, "custom palette");
            assert!(s.rect_of(Target::Light(Lx::Lamp(Pad::Swatch(7)))).is_some(), "{w}x{h}: its colours shown");
        }
    }

    #[test]
    fn a_pad_changes_the_lamp_at_once_while_the_song_plays() {
        use lamplive::Pad;
        let (mut s, _) = live_panel(1280.0, 800.0);
        s.lights.frame(song(8.5));
        s.light_press(Lx::Lamp(Pad::Effect(11)), 0.0, 0.0);
        let still = s.lights.lamp_looks()[0];
        s.light_press(Lx::Lamp(Pad::Palette(2)), 0.0, 0.0);
        let ocean = s.lights.lamp_looks()[0];
        assert_ne!(still.color, ocean.color, "the palette changed in the same frame");
        s.light_press(Lx::Lamp(Pad::Mood(4)), 0.0, 0.0);
        assert_ne!(s.lights.lamp_looks()[0].color, ocean.color, "and the mood");
        s.light_press(Lx::Lamp(Pad::Effect(0)), 0.0, 0.0);
        assert_eq!(s.lights.live.show.effect, crate::lampshow::Effect::Pulse);
        assert!(s.lights.lamp_looks()[0].dimmer > 0.0, "no dark gap at the change");
        s.light_press(Lx::Lamp(Pad::Rate(4)), 0.0, 0.0);
        s.light_press(Lx::Lamp(Pad::Effect(12)), 0.0, 0.0);
        assert_eq!(s.lights.live.show.effect, crate::lampshow::Effect::Strobe(crate::lampshow::Rate::Hz(8.0)));
    }

    #[test]
    fn a_held_pad_acts_only_while_the_finger_is_down() {
        use lamplive::Pad;
        let (mut s, mut p) = live_panel(1280.0, 800.0);
        s.lights.frame(song(2.0));
        for (t, dark) in [(Pad::Strobe, None), (Pad::Blackout, Some(true)), (Pad::Flash, Some(false))] {
            let r = s.rect_of(Target::Light(Lx::Lamp(t))).unwrap();
            s.pointer_down(1, r.x + r.w * 0.5, r.y + r.h * 0.5);
            let held = s.lights.live.held;
            assert!(held.strobe || held.blackout || held.flash, "{t:?} held");
            match dark {
                Some(true) => assert_eq!(s.lights.lamp_looks()[0].dimmer, 0.0),
                Some(false) => assert_eq!(s.lights.lamp_looks()[0].color, [1.0; 3]),
                None => {}
            }
            s.pointer_up(1, r.y + r.h * 0.5);
            assert_eq!(s.lights.live.held, crate::lampshow::Held::default(), "{t:?} let go on release");
            repaint(&mut s, &mut p, 1280.0, 800.0);
        }
    }

    /// A strip on the local network that keeps up with every change.
    struct Near;
    impl Lamp for Near {
        fn name(&self) -> &str {
            "near"
        }
        fn latency(&self) -> std::time::Duration {
            std::time::Duration::from_millis(16)
        }
        fn min_gap(&self) -> std::time::Duration {
            std::time::Duration::from_millis(8)
        }
        fn send(&mut self, _: &[djsugar_light::home::Look]) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A bulb reached through the maker's cloud.
    struct Far;
    impl Lamp for Far {
        fn name(&self) -> &str {
            "far"
        }
        fn latency(&self) -> std::time::Duration {
            std::time::Duration::from_millis(150)
        }
        fn min_gap(&self) -> std::time::Duration {
            std::time::Duration::from_millis(400)
        }
        fn send(&mut self, _: &[djsugar_light::home::Look]) -> std::io::Result<()> {
            Ok(())
        }
        fn via_cloud(&self) -> bool {
            true
        }
    }

    #[test]
    fn a_strobe_through_the_cloud_is_capped_and_says_so() {
        use lamplive::Pad;
        let (mut s, mut p) = live_panel(1280.0, 800.0);
        s.lights.add_lamp(Brand::Miio, Box::new(Far));
        s.lights.frame(song(0.0));
        s.light_press(Lx::Lamp(Pad::Rate(0)), 0.0, 0.0);
        s.light_press(Lx::Lamp(Pad::Effect(12)), 0.0, 0.0);
        assert!(s.lights.strobe_held_back());
        let flips = |s: &State, z: usize| {
            let m = s.lights.music;
            (0..2000)
                .map(|k| {
                    let place = crate::lampshow::Place { at: 0, of: 2, cap: if z == 1 { Some(1.25) } else { None } };
                    s.lights.live.look(&m, k as f64 * 0.001, k as f64 * 0.0005, place).dimmer
                })
                .collect::<Vec<_>>()
                .windows(2)
                .filter(|w| w[0] != w[1])
                .count()
        };
        assert!(flips(&s, 1) <= 4 && flips(&s, 0) >= 14, "the strip runs full, the cloud bulb at its cap");
        repaint(&mut s, &mut p, 1280.0, 800.0);
        s.lights.rig.lights.truncate(1);
        s.lights.brands.truncate(1);
        s.lights.sets.truncate(1);
        assert!(!s.lights.strobe_held_back(), "on the LAN alone it runs full");
    }

    #[test]
    fn the_hands_reach_the_rig_through_the_show_view() {
        let (mut s, mut p) = shown(1280.0, 800.0, 0);
        s.light_press(Lx::Perform(true), 0.0, 0.0);
        repaint(&mut s, &mut p, 1280.0, 800.0);
        s.light_press(Lx::Mode(1), 0.0, 0.0);
        s.light_press(Lx::Bank(1), 0.0, 0.0);
        s.light_press(Lx::Hue(3), 0.0, 0.0);
        let f = s.rect_of(Target::Light(Lx::Fader(1))).unwrap();
        s.light_press(Lx::Fader(1), f.x + f.w, f.y);
        s.light_tick();
        let [red, green, _] = s.lights.looks[0].color;
        assert!(green > 0.99 && red < 0.05, "green, as picked");
        assert!((s.lights.looks[0].dimmer - 1.0).abs() < 1e-3);
        s.light_press(Lx::Blackout, 0.0, 0.0);
        s.light_tick();
        assert_eq!(s.lights.looks[0].dimmer, 0.0);
    }

    #[test]
    fn the_show_view_fits_every_shape_in_each_pad_bank() {
        for (w, h) in SHAPES {
            let (mut s, mut p) = shown(w, h, 0);
            s.lights.perform = true;
            for bank in 0..3 {
                s.lights.bank = bank;
                repaint(&mut s, &mut p, w, h);
                fits(&s, w, h, &format!("bank {bank}"));
                for t in [Lx::Only(1), Lx::Fader(4), Lx::Colour, Lx::Perform(false)] {
                    assert!(s.rect_of(Target::Light(t)).is_some(), "{w}x{h} bank {bank}: {t:?} shown");
                }
            }
        }
    }

    #[test]
    fn the_wizard_walks_to_the_show_and_a_test_flash_lights_one_fixture_white() {
        let (mut s, _) = shown(1280.0, 800.0, 0);
        for _ in 0..PAGES.len() {
            s.light_press(Lx::Next(true), 0.0, 0.0);
        }
        assert!(s.lights.perform);
        s.light_press(Lx::Blackout, 0.0, 0.0);
        s.light_press(Lx::Test(2), 0.0, 0.0);
        s.light_tick();
        assert_eq!(s.lights.looks[1].dimmer, 0.0);
        assert_eq!(s.lights.looks[2].dimmer, 0.0, "blackout wins over a test");
        s.light_press(Lx::Blackout, 0.0, 0.0);
        s.light_tick();
        assert_eq!(s.lights.looks[2].color, [1.0; 3]);
    }

    #[test]
    fn the_guard_caps_the_strobe_and_auto_start_waits_for_music() {
        let (mut s, _) = shown(1280.0, 800.0, 5);
        s.light_press(Lx::Guard, 0.0, 0.0);
        s.light_press(Lx::Mode(1), 0.0, 0.0);
        s.light_press(Lx::Strobe(3), 0.0, 0.0);
        s.light_tick();
        assert!(s.lights.looks[0].strobe <= 0.3 + 1e-6);
        s.light_press(Lx::AutoStart, 0.0, 0.0);
        s.light_tick();
        assert_eq!(s.lights.looks[0].dimmer, 0.0, "dark while no music plays");
    }

    #[test]
    fn a_tap_on_the_patch_grid_moves_the_picked_fixture_there() {
        let (mut s, _) = shown(1280.0, 800.0, 3);
        s.light_press(Lx::Fixture(0), 0.0, 0.0);
        let r = s.rect_of(Target::Light(Lx::Cell(0))).unwrap();
        s.light_press(Lx::Cell(0), r.x + r.w * 0.99, r.y + r.h * 0.99);
        let f = &s.lights.patch.fixtures[0];
        assert_eq!(f.address, 513 - f.footprint());
    }

    #[test]
    fn an_output_is_picked_on_the_output_page() {
        let (mut s, _) = shown(1280.0, 800.0, 0);
        assert!(s.rect_of(Target::Light(Lx::Out(1))).is_some());
        s.light_press(Lx::Out(1), 0.0, 0.0);
        assert_eq!(s.lights.outs, vec![crate::lights::Out::Sacn]);
        s.light_press(Lx::Out(1), 0.0, 0.0);
        assert!(s.lights.outs.is_empty());
    }

    #[test]
    fn the_stage_turns_under_a_drag_and_moves_a_fixture_from_above() {
        let (mut s, _) = shown(1280.0, 800.0, 4);
        let r = s.rect_of(Target::Light(Lx::Stage)).unwrap();
        let was = s.lights.orbit;
        s.light_at(Lx::Stage, r.x + 10.0, r.y + 10.0, (30.0, 0.0));
        assert!(s.lights.orbit.0 > was.0);
        s.lights.flat = true;
        s.lights.snap = false;
        let venue = s.lights.venue();
        let pl = plan::Plan::new(r, &venue);
        let at = s.lights.patch.fixtures[0].position;
        let (fx, fy) = pl.to(at);
        s.light_press(Lx::Stage, fx, fy);
        assert_eq!(s.lights.sel, Some(crate::lights::spots::Obj::Fixture(0)), "a tap picks it");
        let (mx, my) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.light_at(Lx::Stage, mx, my, (5.0, 5.0));
        s.light_release(Lx::Stage);
        let moved = s.lights.patch.fixtures[0].position;
        let want = pl.from(mx, my, at[1]);
        assert!((moved[0] - want[0]).abs() < 0.05 && (moved[2] - want[2]).abs() < 0.05, "{moved:?} {want:?}");
        assert_eq!(moved[1], at[1], "a floor drag keeps its height");
        s.lights.undo();
        assert_eq!(s.lights.patch.fixtures[0].position, at, "and undo puts it back");
    }

    #[test]
    fn the_phone_strobe_gets_no_colour_controls() {
        let set = crate::lamps::Setting::new("Torch");
        let torch = lamp_controls(Brand::Torch, &set, false, 0);
        assert!(
            torch.iter().all(|c| !matches!(c.3, Lx::LampRole(_) | Lx::Hue(_))),
            "only strength, flash rate, show, name"
        );
        assert_eq!(torch[0].0, "SAFE FLASH");
        assert_eq!(lamp_controls(Brand::Torch, &set, true, 0)[0].0, "FAST FLASH");
        assert!(matches!(lamp_controls(Brand::Hue, &set, false, 0)[0].3, Lx::LampRole(0)), "a bulb keeps its place");
    }

    #[test]
    fn the_torch_is_drawn_as_the_phone_and_flashes_white_on_the_beat() {
        let (mut s, mut p) = shown(1280.0, 800.0, 1);
        s.lights.add_lamp(Brand::Wled, Box::new(Near));
        s.lights.add_lamp(Brand::Torch, Box::new(Far));
        s.lights.lamps_on = true;
        assert_eq!(s.lights.phone_zone(), Some(1), "the torch's zone, not the strip's");
        s.lights.page = 3;
        repaint(&mut s, &mut p, 1280.0, 800.0);
        s.lights.flat = true;
        repaint(&mut s, &mut p, 1280.0, 800.0);
        let drop = crate::lights::Part::Drop;
        s.lights.frame(crate::lights::Music {
            playing: true,
            bpm: 120.0,
            part: drop,
            part_at: -8.0,
            ..Default::default()
        });
        let lit = s.lights.lamp_looks()[1];
        assert_eq!(lit.color, [1.0; 3], "white only");
        assert!(lit.dimmer > 0.5, "lit on the beat: {}", lit.dimmer);
        s.lights.frame(crate::lights::Music { beat: 0.5, ..s.lights.music });
        assert_eq!(s.lights.lamp_looks()[1].dimmer, 0.0, "dark between beats");
    }

    #[test]
    fn two_fingers_spread_on_the_stage_bring_it_nearer_and_a_pinch_backs_off_within_bounds() {
        let (mut s, _) = shown(1280.0, 800.0, 4);
        let r = s.rect_of(Target::Light(Lx::Stage)).unwrap();
        let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        let was = s.lights.orbit;
        s.pointer_down(1, cx - 20.0, cy);
        s.pointer_down(2, cx + 20.0, cy);
        s.pointer_move(1, cx - 40.0, cy);
        s.pointer_move(2, cx + 40.0, cy);
        assert!((s.lights.zoom - 0.5).abs() < 1e-3, "spread to twice the gap, half as far: {}", s.lights.zoom);
        assert_eq!(s.lights.orbit, was, "a pinch does not turn the stage");
        s.pointer_move(1, cx - 1.0, cy);
        s.pointer_move(2, cx + 1.0, cy);
        assert_eq!(s.lights.zoom, super::super::stage3d::ZOOM.1, "pinched shut, as far as it goes");
        s.pointer_up(1, cy);
        s.pointer_up(2, cy);
        assert!(s.lights.stage_pinch.is_none());
    }

    #[test]
    fn the_wheel_over_the_stage_eases_it_nearer_and_stops_at_the_nearest() {
        let (mut s, _) = shown(1280.0, 800.0, 4);
        let r = s.rect_of(Target::Light(Lx::Stage)).unwrap();
        let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.wheel(cx, cy, 44.0);
        assert!(s.lights.zoom_to < 1.0 && s.lights.zoom == 1.0, "aimed nearer, not jumped");
        s.light_tick();
        assert!(s.lights.zoom < 1.0 && s.lights.zoom > s.lights.zoom_to, "on its way");
        for _ in 0..100 {
            s.wheel(cx, cy, 44.0);
        }
        assert_eq!(s.lights.zoom_to, super::super::stage3d::ZOOM.0);
    }
}
