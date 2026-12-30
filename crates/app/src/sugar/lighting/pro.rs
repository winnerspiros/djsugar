//! The console pages: programmer, pools, effects, cues, playbacks, busking, the fixture sheet and
//! setup, around the bar of fixtures and the keys every page shares.

use djsugar_light::fixture::Function;
use djsugar_light::programmer::phaser::Shape;
use djsugar_light::programmer::{Attribute, Family};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::desk::{self, Dest, FADERS, PADS, POOL, Pool};
use super::kit::{
    self, BODY, CARAMEL, CYAN, DANGER, FAINT, GAP, HAIR, HOT, INK, LABEL, Lit, MUTED, TOUCH, VALUE, centred, key, panel,
};
use super::{Lx, MODES, fixtures, lamps, look_of, outputs, patch, perform, shade, stage};
use crate::lights::hue;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

pub const RIG: u8 = 0;
pub const PATCH: u8 = 1;
pub const PROGRAM: u8 = 2;
pub const STAGE: u8 = 3;
pub const POOLS: u8 = 4;
pub const EFFECTS: u8 = 5;
pub const CUES: u8 = 6;
pub const PLAYBACK: u8 = 7;
pub const BUSK: u8 = 8;
pub const SHEET: u8 = 9;
pub const OUTPUT: u8 = 10;
pub const AUTO: u8 = 11;
pub const LAMPS: u8 = 12;
const TABS: [(&str, u8); 10] = [
    ("PROGRAM", PROGRAM),
    ("POOLS", POOLS),
    ("FX", EFFECTS),
    ("CUES", CUES),
    ("EXEC", PLAYBACK),
    ("BUSK", BUSK),
    ("SHEET", SHEET),
    ("STAGE", STAGE),
    ("SETUP", PATCH),
    ("AUTO", AUTO),
];
const KEYS: [&str; 6] = ["HIGHLIGHT", "BLIND", "CLEAR", "STORE", "UPDATE", "UNDO"];
const FAMILIES: [(&str, Family); 4] =
    [("DIM", Family::Intensity), ("COLOUR", Family::Color), ("POSITION", Family::Position), ("BEAM", Family::Beam)];
const SHAPES: [(&str, Shape); 6] = [
    ("SINE", Shape::Sine),
    ("SAW", Shape::Saw),
    ("RAMP", Shape::Ramp),
    ("TRIANGLE", Shape::Triangle),
    ("SQUARE", Shape::Square),
    ("STEPS", Shape::Step(4)),
];
/// Beats per cycle offered for an effect.
const RATES: [(&str, f64); 6] = [("1/4", 0.25), ("1/2", 0.5), ("1", 1.0), ("2", 2.0), ("4", 4.0), ("8", 8.0)];
const TEMPLATES: [&str; 6] = ["+ DIM", "+ CIRCLE", "+ PAN", "+ TILT", "+ COLOUR", "+ ZOOM"];
/// Wheel slots: the colours a fixture's wheel most often holds.
const SWATCHES: [(&str, [f32; 3]); 12] = [
    ("OPEN", [1.0, 1.0, 1.0]),
    ("RED", [1.0, 0.0, 0.0]),
    ("ORANGE", [1.0, 0.45, 0.0]),
    ("AMBER", [1.0, 0.7, 0.1]),
    ("YELLOW", [1.0, 1.0, 0.0]),
    ("GREEN", [0.0, 1.0, 0.1]),
    ("CYAN", [0.0, 1.0, 1.0]),
    ("BLUE", [0.0, 0.2, 1.0]),
    ("CONGO", [0.25, 0.0, 1.0]),
    ("MAGENTA", [1.0, 0.0, 1.0]),
    ("PINK", [1.0, 0.4, 0.7]),
    ("CTO", [1.0, 0.78, 0.55]),
];
/// Wider than this, the stage stands beside the programmer.
const BESIDE: f32 = 1500.0;
const SAID: f32 = 2.5;

fn attr(n: u8) -> Attribute {
    Attribute::ALL[usize::from(n) % Attribute::ALL.len()]
}

fn enc(a: Attribute) -> u8 {
    Attribute::ALL.iter().position(|&x| x == a).unwrap_or(0) as u8
}

fn name(a: Attribute) -> &'static str {
    use Attribute::*;
    match a {
        Dimmer => "DIM",
        Red => "RED",
        Green => "GREEN",
        Blue => "BLUE",
        White => "WHITE",
        Amber => "AMBER",
        Uv => "UV",
        Pan => "PAN",
        Tilt => "TILT",
        Zoom => "ZOOM",
        Focus => "FOCUS",
        Iris => "IRIS",
        Gobo => "GOBO",
        GoboRotation => "GOBO SPIN",
        Prism => "PRISM",
        Frost => "FROST",
        Strobe => "STROBE",
        Control => "MACRO",
    }
}

fn lit(on: bool) -> Lit {
    if on { Lit::On } else { Lit::Off }
}

/// The whole console in `r`.
pub fn frame(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, kit::BG);
    if s.lights.screen_on() {
        // The screen as a lamp: lit under the controls in the show's colour.
        let l = s.lights.flash.look();
        let c = rgb(u32::from(l.color.r) << 16 | u32::from(l.color.g) << 8 | u32::from(l.color.b));
        p.rect(r.x, r.y, r.w, r.h, 0.0, fade(c, (l.level.clamp(0.0, 1.0) * 255.0) as u32));
    }
    p.glow(r.x + r.w * 0.2, r.y - r.h * 0.2, r.w * 0.6, r.h * 0.4, r.h * 0.2, r.h * 0.3, fade(CARAMEL, 0x0c));
    if r.w < 600.0 || r.h > r.w {
        // The console is laid out lying down; a narrow window keeps the safety key.
        let b = Rect::new(r.x + 12.0, r.y + 12.0, (r.w - 24.0).min(220.0), TOUCH);
        key(p, s, b, "BLACKOUT", lit(s.lights.blackout), DANGER, Lx::Blackout);
        centred(p, Rect::new(r.x, r.y + r.h * 0.4, r.w, 40.0), BODY, "Turn the screen on its side for the console");
        return;
    }
    let row = TOUCH + GAP * 2.0;
    let page = s.lights.page;
    let bar_on = !matches!(page, RIG | PATCH | OUTPUT | LAMPS | AUTO);
    // Short or narrow, the page picker and the fixture bar share the top row.
    let tabs: f32 = TABS.iter().map(|(t, _)| (p.text_width(LABEL, t) + 22.0).max(TOUCH) + GAP).sum();
    let menu = r.h < 440.0 || tabs + 270.0 > r.w;
    let mut y = r.y + row;
    if menu {
        let x = picker(p, s, Rect::new(r.x, r.y, r.w, row));
        if bar_on {
            bar(p, s, Rect::new(x, r.y + GAP, r.x + r.w - 252.0 - x, TOUCH));
        }
    } else {
        head(p, s, Rect::new(r.x, r.y, r.w, row));
        if bar_on {
            bar(p, s, Rect::new(r.x + 8.0, y, r.w - 16.0, TOUCH));
            y += TOUCH + GAP * 2.0;
        }
    }
    let body = Rect::new(r.x, y, r.w, r.y + r.h - y);
    let one = body.h >= 7.0 * (TOUCH + GAP) + 8.0;
    let kw = if one { 120.0 } else { 2.0 * 66.0 + GAP };
    keys(p, s, Rect::new(body.x + body.w - kw - 8.0, body.y, kw, body.h - 8.0), one);
    let main = Rect::new(body.x + 8.0, body.y, body.w - kw - 24.0, body.h - 8.0);
    let side = r.w >= BESIDE && matches!(page, PROGRAM | POOLS | EFFECTS | CUES | SHEET | PLAYBACK);
    let (main, view) = if side {
        let sw = (main.w * 0.36).round();
        (
            Rect::new(main.x, main.y, main.w - sw - 8.0, main.h),
            Some(Rect::new(main.x + main.w - sw, main.y, sw, main.h)),
        )
    } else {
        (main, None)
    };
    match page {
        RIG | PATCH | OUTPUT | LAMPS => setup(p, s, main),
        STAGE => stage(p, s, main),
        POOLS => pools(p, s, main),
        EFFECTS => effects(p, s, main),
        CUES => cues(p, s, main),
        PLAYBACK => playback(p, s, main),
        BUSK => busk(p, s, main),
        SHEET => sheet(p, s, main),
        AUTO => auto(p, s, main),
        _ => program(p, s, main),
    }
    if let Some(v) = view {
        stage(p, s, v);
    }
    said(p, s, main);
    if menu && s.console.menu {
        pages(p, s, Rect::new(r.x, r.y + row, r.w, r.h - row));
    }
}

/// The page picker of a short screen: the page's name on a key, and the blackout; returns where the rest starts.
fn picker(p: &mut Painter, s: &mut State, r: Rect) -> f32 {
    p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, HAIR);
    let page = s.lights.page;
    let shown = TABS.iter().find(|(_, id)| *id == page || (*id == PATCH && matches!(page, RIG | OUTPUT | LAMPS)));
    let label = format!("{} +", shown.map_or("PAGES", |t| t.0));
    let w = p.text_width(LABEL, &label) + 28.0;
    key(p, s, Rect::new(r.x + 8.0, r.y + GAP, w.max(96.0), TOUCH), &label, lit(s.console.menu), CARAMEL, Lx::Menu);
    let b = Rect::new(r.x + r.w - 128.0, r.y + GAP, 120.0, TOUCH);
    key(p, s, b, "BLACKOUT", lit(s.lights.blackout), DANGER, Lx::Blackout);
    key(p, s, Rect::new(b.x - 96.0 - GAP, b.y, 96.0, TOUCH), "SHOW", Lit::Off, CYAN, Lx::Perform(true));
    r.x + 8.0 + w.max(96.0) + GAP * 2.0
}

/// Every page as a key, over the console until one is picked.
fn pages(p: &mut Painter, s: &mut State, r: Rect) {
    p.layer();
    let cols = 5;
    let w = ((r.w - 16.0 - GAP * (cols - 1) as f32) / cols as f32).min(200.0);
    let h = TOUCH + 8.0;
    let rows = TABS.len().div_ceil(cols);
    let card = Rect::new(
        r.x + 8.0,
        r.y + 4.0,
        w * cols as f32 + GAP * (cols - 1) as f32 + 16.0,
        rows as f32 * (h + GAP) + 10.0,
    );
    p.glow(card.x, card.y + 8.0, card.w, card.h, 14.0, 24.0, fade(rgb(0x000000), 0xd0));
    p.outlined(card.x, card.y, card.w, card.h, 14.0, rgb(0x1b1511), 1.0, HAIR);
    let page = s.lights.page;
    for (n, &(label, id)) in TABS.iter().enumerate() {
        let b =
            Rect::new(card.x + 8.0 + (n % cols) as f32 * (w + GAP), card.y + 8.0 + (n / cols) as f32 * (h + GAP), w, h);
        let on = page == id || (id == PATCH && matches!(page, RIG | OUTPUT | LAMPS));
        key(p, s, b, label, lit(on), CARAMEL, Lx::Page(id));
    }
}

fn head(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, HAIR);
    let bw = 120.0;
    let room = r.w - bw * 2.0 - 32.0;
    let want: Vec<f32> = TABS.iter().map(|(t, _)| (p.text_width(LABEL, t) + 22.0).max(TOUCH)).collect();
    let all: f32 = want.iter().sum::<f32>() + GAP * (TABS.len() - 1) as f32;
    let k =
        if all > room { (room - GAP * (TABS.len() - 1) as f32) / (all - GAP * (TABS.len() - 1) as f32) } else { 1.0 };
    let mut x = r.x + 8.0;
    let page = s.lights.page;
    for (n, &(label, id)) in TABS.iter().enumerate() {
        let w = want[n] * k;
        let on = page == id || (id == PATCH && matches!(page, RIG | OUTPUT | LAMPS));
        let b = Rect::new(x, r.y + GAP, w, TOUCH);
        if on {
            p.glow(b.x + 6.0, b.y + b.h - 6.0, b.w - 12.0, 8.0, 4.0, 8.0, fade(CARAMEL, 0x90));
            p.rect(b.x + 10.0, b.y + b.h - 3.0, b.w - 20.0, 3.0, 1.5, CARAMEL);
        }
        let down = s.pressed(Target::Light(Lx::Page(id)));
        let ink = if on || down { INK } else { MUTED };
        centred(p, b, Style { colour: ink, ..LABEL }, label);
        hit(s, b, Target::Light(Lx::Page(id)));
        x += w + GAP;
    }
    let b = Rect::new(r.x + r.w - bw - 8.0, r.y + GAP, bw, TOUCH);
    key(p, s, b, "BLACKOUT", lit(s.lights.blackout), DANGER, Lx::Blackout);
    key(p, s, Rect::new(b.x - bw - GAP, b.y, bw, TOUCH), "SHOW", Lit::Off, CYAN, Lx::Perform(true));
}

/// The fixtures to pick, with groups and quick picks before them.
fn bar(p: &mut Painter, s: &mut State, r: Rect) {
    let (x0, y) = (r.x, r.y);
    let d = &s.console;
    let sel = &d.programmer.selection;
    let count = s.lights.patch.fixtures.len();
    let group_of = |g: usize| (0..count).filter(|&f| s.lights.group_of(f) == Some(g)).collect::<Vec<_>>();
    let full = |v: &[usize]| !v.is_empty() && v.iter().all(|f| sel.contains(*f));
    let mut items: Vec<(String, Lit, u32, Lx)> =
        vec![("ALL".into(), lit(full(&(0..count).collect::<Vec<_>>())), CYAN, Lx::Group(0))];
    for (n, g) in s.lights.groups.iter().enumerate() {
        items.push((g.to_uppercase(), lit(full(&group_of(n))), CYAN, Lx::Group(n as u8 + 1)));
    }
    if d.programmer.highlight.is_some() {
        items.push(("PREV".into(), Lit::Off, HOT, Lx::Quick(3)));
        items.push(("NEXT".into(), Lit::Off, HOT, Lx::Quick(4)));
    } else {
        for (n, q) in ["ODD", "EVEN", "INVERT"].iter().enumerate() {
            items.push(((*q).into(), Lit::Off, CYAN, Lx::Quick(n as u8)));
        }
    }
    // Short of room, the quick picks go first, then the groups, so two fixtures always show.
    let width = |p: &Painter, v: &[(String, Lit, u32, Lx)]| -> f32 {
        v.iter().map(|i| (p.text_width(LABEL, &i.0) + 24.0).max(TOUCH) + GAP).sum()
    };
    let quick = items.len() - if d.programmer.highlight.is_some() { 2 } else { 3 };
    if width(p, &items) + 2.0 * 90.0 > r.w {
        items.truncate(quick);
    }
    if width(p, &items) + 2.0 * 90.0 > r.w {
        items.truncate(1);
    }
    let borrowed: Vec<(&str, Lit, u32, Lx)> = items.iter().map(|(a, b, c, t)| (a.as_str(), *b, *c, *t)).collect();
    let mut x = kit::keys_from(p, s, x0, y, &borrowed) + 8.0;
    p.rect(x - 4.0, y + 8.0, 1.0, TOUCH - 16.0, 0.0, HAIR);
    let cw = 84.0;
    let room = r.x + r.w - x;
    let fits = ((room + GAP) / (cw + GAP)).floor().max(1.0) as usize;
    let paged = count > fits;
    let shown = if paged { ((room - 2.0 * (TOUCH + GAP) + GAP) / (cw + GAP)).floor().max(1.0) as usize } else { count };
    let first = s.console.first[0].min(count.saturating_sub(shown));
    s.console.first[0] = first;
    if paged {
        key(
            p,
            s,
            Rect::new(x, y, TOUCH, TOUCH),
            "<",
            if first > 0 { Lit::Off } else { Lit::Idle },
            CYAN,
            Lx::Step(0, -1),
        );
        x += TOUCH + GAP;
    }
    let lit_one = s.console.programmer.highlighted();
    for f in (first..count).take(shown) {
        let b = Rect::new(x, y, cw, TOUCH);
        let place = s.console.programmer.selection.order.iter().position(|&o| o == f);
        let colour = shade(look_of(&s.lights, f));
        let down = s.pressed(Target::Light(Lx::Pick(f as u16)));
        let edge = match (lit_one == Some(f), place.is_some()) {
            (true, _) => HOT,
            (_, true) => CYAN,
            _ => HAIR,
        };
        let fill = if place.is_some() {
            fade(CYAN, 0x22)
        } else if down {
            rgb(0x3a2e26)
        } else {
            kit::RAISED
        };
        p.outlined(b.x, b.y, b.w, b.h, 10.0, fill, if place.is_some() { 1.5 } else { 1.0 }, edge);
        p.glow(b.x + 8.0, b.y + 16.0, 16.0, 16.0, 8.0, 6.0, fade(colour, 0x90));
        p.disc(b.x + 16.0, b.y + 24.0, 6.0, colour, fade(colour, 0x60));
        let words = s.lights.patch.fixtures[f].name.clone();
        p.text_in(b.x + 28.0, b.y + 21.0, b.w - 32.0, Style { colour: INK, ..LABEL }, &words);
        if let Some(n) = place {
            p.text(b.x + 28.0, b.y + 39.0, Style { colour: CYAN, ..LABEL }, &format!("#{}", n + 1));
        } else {
            p.text(b.x + 28.0, b.y + 39.0, Style { colour: FAINT, ..LABEL }, &format!("{}", f + 1));
        }
        hit(s, b, Target::Light(Lx::Pick(f as u16)));
        x += cw + GAP;
    }
    if paged {
        let more = first + shown < count;
        key(p, s, Rect::new(x, y, TOUCH, TOUCH), ">", if more { Lit::Off } else { Lit::Idle }, CYAN, Lx::Step(0, 1));
    }
}

/// Highlight, blind, clear, store, update and undo, and the grand master under them.
fn keys(p: &mut Painter, s: &mut State, r: Rect, one: bool) {
    let d = &s.console;
    let states = [
        lit(d.programmer.highlight.is_some()),
        lit(d.blind),
        Lit::Off,
        lit(d.storing),
        Lit::Off,
        if d.can_undo() { Lit::Off } else { Lit::Idle },
    ];
    let tints = [HOT, CYAN, CARAMEL, HOT, CARAMEL, CARAMEL];
    let cols = if one { 1 } else { 2 };
    let w = (r.w - GAP * (cols - 1) as f32) / cols as f32;
    let h = TOUCH + if one { 10.0 } else { 0.0 };
    for (n, label) in KEYS.iter().enumerate() {
        let (c, row) = (n % cols, n / cols);
        let b = Rect::new(r.x + c as f32 * (w + GAP), r.y + row as f32 * (h + GAP), w, h);
        key(p, s, b, label, states[n], tints[n], Lx::Key(n as u8));
    }
    let used = KEYS.len().div_ceil(cols) as f32 * (h + GAP);
    let gm = s.lights.master;
    let left = r.h - used;
    if one && left >= 160.0 {
        let fr = Rect::new(r.x + r.w * 0.5 - 28.0, r.y + used + 8.0, 56.0, left - 36.0);
        kit::fader(p, s, fr, gm, CARAMEL, Lx::Gm);
        centred(p, Rect::new(r.x, fr.y + fr.h + 2.0, r.w, 22.0), LABEL, &format!("GM {:.0}", gm * 100.0));
    } else if left >= TOUCH {
        kit::level_bar(p, s, Rect::new(r.x, r.y + used, r.w, TOUCH), "GM", gm, CARAMEL, Lx::Gm);
    }
}

/// What the desk just did, for a moment over the foot of the page.
fn said(p: &mut Painter, s: &State, r: Rect) {
    let hint = s.console.storing.then_some("Store: tap a pool slot, the cue list, a fader or a pad");
    let recent = s.console.said.as_ref().filter(|(_, at)| crate::clock::now().duration_since(*at).as_secs_f32() < SAID);
    let Some(words) = hint.or(recent.map(|(w, _)| w.as_str())) else { return };
    p.layer();
    let w = (p.text_width(BODY, words) + 32.0).min(r.w);
    let b = Rect::new(r.x + (r.w - w) * 0.5, r.y + r.h - 44.0, w, 36.0);
    p.glow(b.x, b.y + 4.0, b.w, b.h, 18.0, 16.0, fade(rgb(0x000000), 0xb0));
    p.outlined(b.x, b.y, b.w, b.h, 18.0, fade(rgb(0x231b16), 0xf0), 1.0, if hint.is_some() { HOT } else { CARAMEL });
    centred(p, b, BODY, words);
}

/// Encoders for `attrs` across `r`, as many rows as needed.
fn encoders(p: &mut Painter, s: &mut State, r: Rect, attrs: &[Attribute]) {
    let n = attrs.len().max(1);
    let rows = if r.w / n as f32 >= 96.0 || r.h < 2.0 * TOUCH + GAP { 1 } else { 2 };
    let per = n.div_ceil(rows);
    let w = (r.w - GAP * (per - 1) as f32) / per as f32;
    let h = ((r.h - GAP * (rows - 1) as f32) / rows as f32).min(w + 40.0);
    for (i, &a) in attrs.iter().enumerate() {
        let (c, row) = (i % per, i / per);
        let b = Rect::new(r.x + c as f32 * (w + GAP), r.y + row as f32 * (h + GAP), w, h);
        let d = &s.console;
        let held = d.programmer.selection.order.iter().any(|&f| d.touched(f, a));
        encoder_of(p, s, b, a, held);
    }
}

fn encoder_of(p: &mut Painter, s: &mut State, b: Rect, a: Attribute, held: bool) {
    let v = s.console.shown(a);
    kit::encoder(p, s, b, name(a), v, held, Lx::Enc(enc(a)));
}

fn program(p: &mut Painter, s: &mut State, r: Rect) {
    let fw = 112.0;
    let fh = ((r.h - GAP * 3.0) / 4.0).max(TOUCH);
    for (n, &(label, f)) in FAMILIES.iter().enumerate() {
        let b = Rect::new(r.x, r.y + n as f32 * (fh + GAP), fw, fh);
        key(p, s, b, label, lit(s.console.family == f), CARAMEL, Lx::Family(n as u8));
    }
    let family = s.console.family;
    let pw = if family == Family::Intensity { 0.0 } else { (r.w * 0.24).clamp(150.0, 320.0) };
    let c = Rect::new(r.x + fw + 10.0, r.y, r.w - fw - pw - 20.0, r.h);
    // The modifiers sit over every family's controls.
    let top = Rect::new(c.x, c.y, c.w, TOUCH);
    let d = &s.console;
    let mods = [("FAN", lit(d.fan), CYAN, Lx::Key(6)), ("FINE", lit(d.fine), CYAN, Lx::Key(7))];
    let mw = 2.0 * 72.0 + GAP;
    kit::key_row(p, s, Rect::new(top.x + top.w - mw, top.y, mw, TOUCH), &mods);
    let under = Rect::new(c.x, c.y + TOUCH + GAP, c.w, c.h - TOUCH - GAP);
    let left = Rect::new(top.x, top.y, top.w - mw - GAP, TOUCH);
    match family {
        Family::Intensity => dim(p, s, left, under),
        Family::Color => colour(p, s, left, under),
        Family::Position => position(p, s, left, under),
        Family::Beam => beam(p, s, left, under),
    }
    if pw > 0.0 {
        let pool = Pool::of(family);
        let pr = Rect::new(r.x + r.w - pw, r.y, pw, r.h);
        pool_grid(p, s, pr, pool, if pr.h >= 4.0 * (TOUCH + GAP) { 3 } else { 4 });
    }
}

fn dim(p: &mut Painter, s: &mut State, top: Rect, r: Rect) {
    let levels: Vec<(String, Lit, u32, Lx)> = [0u8, 25, 50, 75, 100]
        .iter()
        .map(|&v| (if v == 100 { "FULL".into() } else { format!("{v}") }, Lit::Off, CARAMEL, Lx::Level(v)))
        .collect();
    let items: Vec<(&str, Lit, u32, Lx)> = levels.iter().map(|(a, b, c, t)| (a.as_str(), *b, *c, *t)).collect();
    kit::key_row(p, s, top, &items);
    encoders(p, s, r, &[Attribute::Dimmer, Attribute::Strobe]);
}

fn colour(p: &mut Painter, s: &mut State, top: Rect, r: Rect) {
    let tone = s.console.colour;
    let tones = [
        ("HUE", lit(tone == 0), CARAMEL, Lx::Tone(0)),
        ("RGBW", lit(tone == 1), CARAMEL, Lx::Tone(1)),
        ("WHEEL", lit(tone == 2), CARAMEL, Lx::Tone(2)),
    ];
    kit::key_row(p, s, Rect::new(top.x, top.y, top.w.min(3.0 * 96.0), TOUCH), &tones);
    match tone {
        1 => encoders(
            p,
            s,
            r,
            &[Attribute::Red, Attribute::Green, Attribute::Blue, Attribute::White, Attribute::Amber, Attribute::Uv],
        ),
        2 => {
            let cols = if r.w >= 6.0 * 96.0 { 6 } else { 4 };
            let rows = SWATCHES.len().div_ceil(cols);
            let w = (r.w - GAP * (cols - 1) as f32) / cols as f32;
            let h = ((r.h - GAP * (rows - 1) as f32) / rows as f32).max(TOUCH);
            for (n, (label, c)) in SWATCHES.iter().enumerate() {
                let b = Rect::new(r.x + (n % cols) as f32 * (w + GAP), r.y + (n / cols) as f32 * (h + GAP), w, h);
                swatch(p, s, b, label, *c, Lx::Swatch(n as u8));
            }
        }
        _ => {
            let ew = (r.w * 0.26).clamp(96.0, 160.0);
            let field = Rect::new(r.x, r.y, r.w - ew - GAP, r.h);
            hue_sat(p, s, field);
            encoder_of(p, s, Rect::new(r.x + r.w - ew, r.y, ew, r.h), Attribute::Dimmer, false);
        }
    }
}

fn swatch(p: &mut Painter, s: &mut State, b: Rect, label: &str, c: [f32; 3], t: Lx) {
    let down = s.pressed(Target::Light(t));
    p.glow(b.x + 4.0, b.y + 6.0, b.w - 8.0, b.h - 4.0, 10.0, 10.0, kit::paint(c, if down { 0x90 } else { 0x40 }));
    p.gradient(b.x, b.y, b.w, b.h, 10.0, kit::paint(c, 0xe0), kit::paint(c, 0x90), 1.0, fade(rgb(0xffffff), 0x30));
    let ink = if c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11 > 0.55 { rgb(0x1a1310) } else { INK };
    centred(p, b, Style { colour: ink, ..LABEL }, label);
    hit(s, b, Target::Light(t));
}

/// Hue across, saturation down; the selection's colours marked on it.
fn hue_sat(p: &mut Painter, s: &mut State, r: Rect) {
    let steps = 24;
    let w = r.w / steps as f32;
    for k in 0..steps {
        let c = kit::paint(hue(k as f32 / steps as f32, 1.0, 1.0), 0xff);
        let x = r.x + k as f32 * w;
        let radius = if k == 0 || k == steps - 1 { 10.0 } else { 0.0 };
        p.gradient(x, r.y, w + 0.6, r.h, radius, c, rgb(0xffffff), 0.0, 0);
    }
    p.outlined(r.x, r.y, r.w, r.h, 10.0, 0, 1.0, HAIR);
    let d = &s.console;
    let marks: Vec<(f32, f32)> = d
        .programmer
        .selection
        .order
        .iter()
        .map(|&f| {
            let c = [Attribute::Red, Attribute::Green, Attribute::Blue].map(|a| d.level(f, a));
            let (h, sat) = hue_of(c);
            (r.x + h * r.w, r.y + (1.0 - sat) * r.h)
        })
        .collect();
    for (i, (x, y)) in marks.into_iter().enumerate() {
        let rad = if i == 0 { 11.0 } else { 7.0 };
        p.outlined(x - rad, y - rad, rad * 2.0, rad * 2.0, rad, 0, 2.0, if i == 0 { INK } else { fade(INK, 0x90) });
    }
    hit(s, r, Target::Light(Lx::Field));
}

/// Hue and saturation of a colour.
fn hue_of([r, g, b]: [f32; 3]) -> (f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let c = max - min;
    if c <= 1e-6 {
        return (0.0, 0.0);
    }
    let h = if max == r {
        ((g - b) / c).rem_euclid(6.0)
    } else if max == g {
        (b - r) / c + 2.0
    } else {
        (r - g) / c + 4.0
    };
    (h / 6.0, c / max.max(1e-6))
}

fn position(p: &mut Painter, s: &mut State, top: Rect, r: Rect) {
    let words =
        if s.console.fan { "Drag sideways to fan the beams apart" } else { "Drag to aim; FINE for small moves" };
    p.text_in(top.x, top.y + 30.0, top.w, Style { colour: MUTED, ..BODY }, words);
    let side = r.h.min(r.w * 0.6);
    let pad = Rect::new(r.x, r.y, side, side);
    p.gradient(pad.x, pad.y, pad.w, pad.h, 12.0, rgb(0x0b0908), rgb(0x15100d), 1.0, HAIR);
    for k in 1..4 {
        let t = k as f32 / 4.0;
        let c = if k == 2 { fade(CARAMEL, 0x40) } else { HAIR };
        p.rect(pad.x + pad.w * t, pad.y + 8.0, 1.0, pad.h - 16.0, 0.0, c);
        p.rect(pad.x + 8.0, pad.y + pad.h * t, pad.w - 16.0, 1.0, 0.0, c);
    }
    let d = &s.console;
    let dots: Vec<(f32, f32, u32)> = d
        .programmer
        .selection
        .order
        .iter()
        .map(|&f| {
            let c = shade(look_of(&s.lights, f));
            (pad.x + d.level(f, Attribute::Pan) * pad.w, pad.y + (1.0 - d.level(f, Attribute::Tilt)) * pad.h, c)
        })
        .collect();
    for (i, (x, y, c)) in dots.into_iter().enumerate() {
        p.glow(x - 12.0, y - 12.0, 24.0, 24.0, 12.0, 8.0, fade(c, 0x80));
        p.disc(x, y, if i == 0 { 9.0 } else { 6.0 }, if i == 0 { CYAN } else { fade(CYAN, 0xa0) }, fade(CYAN, 0x30));
    }
    hit(s, pad, Target::Light(Lx::Xy));
    let rest = Rect::new(pad.x + pad.w + GAP * 2.0, r.y, r.w - pad.w - GAP * 2.0, r.h);
    if rest.w >= 96.0 {
        encoders(p, s, rest, &[Attribute::Pan, Attribute::Tilt]);
    }
}

fn beam(p: &mut Painter, s: &mut State, top: Rect, r: Rect) {
    let gobo = s.console.shown(Attribute::Gobo).unwrap_or(0.0).round() as u8;
    let prism = s.console.shown(Attribute::Prism).unwrap_or(0.0) > 0.5;
    let mut items: Vec<(String, Lit, u32, Lx)> = (0..6u8)
        .map(|n| (if n == 0 { "OPEN".into() } else { format!("G{n}") }, lit(gobo == n), CARAMEL, Lx::Gobo(n)))
        .collect();
    items.push(("PRISM".into(), lit(prism), CARAMEL, Lx::Prism));
    let first = s.console.programmer.selection.order.first().and_then(|&f| s.lights.patch.fixtures.get(f));
    let control = first.and_then(|f| f.mode().find(Function::Control).map(|i| f.mode().channels[i].ranges.clone()));
    if let Some(ranges) = control {
        let on = s.console.shown(Attribute::Control).map(|v| v.round() as u8 + 1);
        items.push(("MACRO OFF".into(), lit(on.is_none()), CARAMEL, Lx::Macro(0)));
        for (n, r) in ranges.iter().enumerate().take(3) {
            let label = if r.label.is_empty() { format!("MACRO {}", n + 1) } else { r.label.to_uppercase() };
            items.push((label, lit(on == Some(n as u8 + 1)), CARAMEL, Lx::Macro(n as u8 + 1)));
        }
    }
    let borrowed: Vec<(&str, Lit, u32, Lx)> = items.iter().map(|(a, b, c, t)| (a.as_str(), *b, *c, *t)).collect();
    kit::key_row(p, s, top, &borrowed);
    encoders(
        p,
        s,
        r,
        &[
            Attribute::Zoom,
            Attribute::Focus,
            Attribute::Iris,
            Attribute::Frost,
            Attribute::GoboRotation,
            Attribute::Strobe,
        ],
    );
}

/// One pool's slots in `r`, `cols` across.
fn pool_grid(p: &mut Painter, s: &mut State, r: Rect, pool: Pool, cols: usize) {
    p.text(r.x + 2.0, r.y + 14.0, LABEL, pool.name());
    let g = Rect::new(r.x, r.y + 22.0, r.w, r.h - 22.0);
    let rows = POOL.div_ceil(cols);
    let w = (g.w - GAP * (cols - 1) as f32) / cols as f32;
    let h = ((g.h - GAP * (rows - 1) as f32) / rows as f32).max(TOUCH);
    for n in 0..POOL {
        let b = Rect::new(g.x + (n % cols) as f32 * (w + GAP), g.y + (n / cols) as f32 * (h + GAP), w, h);
        slot(p, s, b, pool, n);
    }
}

fn slot(p: &mut Painter, s: &mut State, b: Rect, pool: Pool, n: usize) {
    let t = Lx::Slot(Pool::ALL.iter().position(|&x| x == pool).unwrap_or(0) as u8, n as u8);
    let filled = s.console.filled(pool, n);
    let down = s.pressed(Target::Light(t));
    let storing = s.console.storing;
    match s.console.slot_colour(pool, n) {
        Some(c) => {
            p.gradient(
                b.x,
                b.y,
                b.w,
                b.h,
                10.0,
                kit::paint(c, 0xd0),
                kit::paint(c, 0x80),
                1.0,
                fade(rgb(0xffffff), 0x30),
            );
        }
        None if filled => p.gradient(b.x, b.y, b.w, b.h, 10.0, fade(CARAMEL, 0x40), fade(CARAMEL, 0x18), 1.0, CARAMEL),
        None => {
            let fill = if down { rgb(0x3a2e26) } else { rgb(0x140f0c) };
            p.outlined(b.x, b.y, b.w, b.h, 10.0, fill, 1.0, HAIR);
        }
    }
    if storing {
        p.outlined(b.x - 1.0, b.y - 1.0, b.w + 2.0, b.h + 2.0, 11.0, 0, 1.5, fade(HOT, 0xc0));
    }
    let ink = if filled { INK } else { FAINT };
    centred(p, b, Style { colour: ink, ..LABEL }, &format!("{}", n + 1));
    hit(s, b, Target::Light(t));
}

/// Every pool in a row of its own.
fn pools(p: &mut Painter, s: &mut State, r: Rect) {
    let lw = 104.0;
    let rh = ((r.h - GAP * 3.0) / 4.0).max(TOUCH);
    let w = ((r.w - lw - GAP * POOL as f32) / POOL as f32).max(TOUCH);
    for (k, &pool) in Pool::ALL.iter().enumerate() {
        let y = r.y + k as f32 * (rh + GAP);
        panel(p, Rect::new(r.x, y, lw, rh));
        centred(p, Rect::new(r.x, y, lw, rh), LABEL, pool.name());
        for n in 0..POOL {
            slot(p, s, Rect::new(r.x + lw + GAP + n as f32 * (w + GAP), y, w, rh), pool, n);
        }
    }
}

fn effects(p: &mut Painter, s: &mut State, r: Rect) {
    let rh = TOUCH;
    let row = |k: f32| Rect::new(r.x, r.y + k * (rh + GAP), r.w, rh);
    let adds: Vec<(&str, Lit, u32, Lx)> =
        TEMPLATES.iter().enumerate().map(|(n, &t)| (t, Lit::Off, CARAMEL, Lx::FxAdd(n as u8))).collect();
    kit::key_row(p, s, row(0.0), &adds);
    let d = &s.console;
    let list: Vec<String> = d.programmer.effects.iter().map(|e| name(e.attribute).to_string()).collect();
    let fx = d.fx;
    let r1 = row(1.0);
    let mut x = r1.x;
    for (n, label) in list.iter().enumerate() {
        let w = (p.text_width(LABEL, label) + 28.0).max(64.0);
        if x + w > r1.x + r1.w - 96.0 - 3.0 * (100.0 + GAP) {
            break;
        }
        key(p, s, Rect::new(x, r1.y, w, rh), label, lit(n == fx), CYAN, Lx::FxPick(n as u8));
        x += w + GAP;
    }
    if list.is_empty() {
        p.text_in(
            r1.x + 4.0,
            r1.y + 30.0,
            r1.w - 110.0,
            Style { colour: MUTED, ..BODY },
            "Pick fixtures, then add an effect above",
        );
    }
    let has = !list.is_empty();
    key(
        p,
        s,
        Rect::new(r1.x + r1.w - 96.0, r1.y, 96.0, rh),
        "REMOVE",
        if has { Lit::Off } else { Lit::Idle },
        DANGER,
        Lx::FxDrop,
    );
    if let Some(e) = s.console.programmer.effects.get(fx) {
        let (wings, blocks) =
            (format!("WINGS {}", e.spread.wings.max(1)), format!("BLOCKS {}", e.spread.blocks.max(1)));
        let at = Rect::new(r1.x + r1.w - 96.0 - GAP - 2.0 * (100.0 + GAP), r1.y, 2.0 * 100.0 + GAP, rh);
        kit::key_row(p, s, at, &[(&wings, Lit::Off, CYAN, Lx::FxWings), (&blocks, Lit::Off, CYAN, Lx::FxBlocks)]);
    }
    let Some(e) = s.console.programmer.effects.get(fx).cloned() else { return };
    let tight = r.h < 4.0 * (rh + GAP) + 84.0;
    let shapes: Vec<(&str, Lit, u32, Lx)> = SHAPES
        .iter()
        .enumerate()
        .map(|(n, &(label, sh))| {
            let on = std::mem::discriminant(&sh) == std::mem::discriminant(&e.shape);
            (label, lit(on), CARAMEL, Lx::FxShape(n as u8))
        })
        .collect();
    kit::key_row(p, s, row(2.0), &shapes);
    let rates: Vec<(&str, Lit, u32, Lx)> = RATES
        .iter()
        .enumerate()
        .map(|(n, &(label, b))| (label, lit((e.beats - b).abs() < 1e-6), CARAMEL, Lx::FxRate(n as u8)))
        .collect();
    let r3 = row(3.0);
    let (r4, ew) = if tight {
        // Rate and the encoders share the last row.
        let rw = (r3.w * 0.4).max(6.0 * (TOUCH + GAP));
        kit::key_row(p, s, Rect::new(r3.x, r3.y, rw, rh), &rates);
        let r4 = Rect::new(r3.x + rw + GAP * 2.0, r3.y, r3.w - rw - GAP * 2.0, r.y + r.h - r3.y);
        (r4, (r4.w - GAP * 3.0) / 4.0)
    } else {
        kit::key_row(p, s, r3, &rates);
        let r4 = Rect::new(r.x, r.y + 4.0 * (rh + GAP), r.w, r.h - 4.0 * (rh + GAP));
        (r4, (r4.w * 0.62 - GAP * 3.0) / 4.0)
    };
    if r4.h < TOUCH {
        return;
    }
    let vals = [e.phase / 720.0, e.size, e.low, e.high];
    for (n, label) in ["SPREAD", "SIZE", "LOW", "HIGH"].iter().enumerate() {
        let b = Rect::new(r4.x + n as f32 * (ew + GAP), r4.y, ew, r4.h);
        kit::encoder(p, s, b, label, Some(vals[n]), true, Lx::FxEnc(n as u8));
    }
    if tight {
        return;
    }
    // Each fixture of the run at this beat, its phase shown by its height.
    let pr = Rect::new(r4.x + 4.0 * (ew + GAP), r4.y, r4.w - 4.0 * (ew + GAP), r4.h);
    panel(p, pr);
    let beat = s.lights.music.beat;
    let n = e.fixtures.len().max(1);
    let step = (pr.w - 24.0) / n as f32;
    for i in 0..e.fixtures.len() {
        let v = e.level(i, beat).clamp(0.0, 1.0);
        let (x, y) = (pr.x + 12.0 + step * (i as f32 + 0.5), pr.y + pr.h - 14.0 - v * (pr.h - 40.0));
        p.glow(x - 8.0, y - 8.0, 16.0, 16.0, 8.0, 6.0, fade(CARAMEL, 0x90));
        p.disc(x, y, 5.0, CARAMEL, fade(CARAMEL, 0x40));
    }
    p.text(pr.x + 10.0, pr.y + 20.0, LABEL, &format!("{} FIXTURES", e.fixtures.len()));
}

fn cues(p: &mut Painter, s: &mut State, r: Rect) {
    let side = (r.w * 0.3).clamp(200.0, 300.0);
    let t = Rect::new(r.x, r.y, r.w - side - GAP * 2.0, r.h);
    panel(p, t);
    let head = 30.0;
    let cols = [("CUE", 0.0), ("NAME", 0.12), ("FADE", 0.5), ("DELAY", 0.64), ("FOLLOW", 0.78)];
    for (label, at) in cols {
        p.text(t.x + 12.0 + at * (t.w - 24.0), t.y + 20.0, LABEL, label);
    }
    let main = &s.console.playbacks.executors[0];
    let running = main.current();
    let rows: Vec<(f64, String, f32, f32, String)> = main
        .stack
        .cues
        .iter()
        .map(|c| {
            let follow = match c.follow {
                Some(djsugar_light::cues::Follow::Wait(w)) => format!("wait {w:.1}s"),
                Some(djsugar_light::cues::Follow::Done) => "after".into(),
                None => String::new(),
            };
            (c.number, c.name.clone(), c.timing.fade, c.timing.delay, follow)
        })
        .collect();
    let per = ((t.h - head - TOUCH - GAP) / (TOUCH + 2.0)).floor().max(1.0) as usize;
    let first = s.console.first[2].min(rows.len().saturating_sub(per));
    s.console.first[2] = first;
    let picked = s.console.cue;
    for (k, (i, row)) in rows.iter().enumerate().skip(first).take(per).enumerate() {
        let b = Rect::new(t.x + 6.0, t.y + head + k as f32 * (TOUCH + 2.0), t.w - 12.0, TOUCH);
        let fill = if running == Some(i) {
            fade(HOT, 0x30)
        } else if picked == i {
            fade(CYAN, 0x1c)
        } else {
            fade(rgb(0xffffff), 0x04)
        };
        p.rect(b.x, b.y, b.w, b.h, 8.0, fill);
        if running == Some(i) {
            p.rect(b.x, b.y + 8.0, 3.0, b.h - 16.0, 1.5, HOT);
        }
        let base = b.y + b.h * 0.5 + 5.0;
        let at = |k: f32| t.x + 12.0 + k * (t.w - 24.0);
        let cue_name = if row.1.is_empty() { format!("Cue {}", row.0) } else { row.1.clone() };
        p.text(at(0.0), base, VALUE, &format!("{}", row.0));
        p.text_in(at(0.12), base, (t.w - 24.0) * 0.36, BODY, &cue_name);
        p.text(at(0.5), base, BODY, &format!("{:.1}s", row.2));
        p.text(at(0.64), base, BODY, &format!("{:.1}s", row.3));
        p.text_in(at(0.78), base, (t.w - 24.0) * 0.2, Style { colour: MUTED, ..BODY }, &row.4);
        hit(s, b, Target::Light(Lx::CueRow(i as u16)));
    }
    if rows.is_empty() {
        let words = "No cues yet: set a look, press STORE, then tap here";
        centred(p, Rect::new(t.x, t.y + head, t.w, TOUCH * 2.0), Style { colour: MUTED, ..BODY }, words);
    }
    // While storing, the table itself takes the new cue.
    if s.console.storing || rows.is_empty() {
        hit(s, Rect::new(t.x, t.y + head, t.w, t.h - head - TOUCH - GAP), Target::Light(Lx::CueRow(u16::MAX)));
    }
    let pager = Rect::new(t.x + 6.0, t.y + t.h - TOUCH - GAP, t.w - 12.0, TOUCH);
    let more = first + per < rows.len();
    kit::key_row(
        p,
        s,
        Rect::new(pager.x + pager.w - 2.0 * 64.0 - GAP, pager.y, 2.0 * 64.0 + GAP, TOUCH),
        &[
            ("<", if first > 0 { Lit::Off } else { Lit::Idle }, CYAN, Lx::Step(2, -1)),
            (">", if more { Lit::Off } else { Lit::Idle }, CYAN, Lx::Step(2, 1)),
        ],
    );
    p.text(pager.x + 6.0, pager.y + 30.0, Style { colour: MUTED, ..LABEL }, &format!("{} CUES", rows.len()));
    let c = Rect::new(r.x + r.w - side, r.y, side, r.h);
    let gh = (c.h * 0.34).clamp(TOUCH, 120.0);
    key(p, s, Rect::new(c.x, c.y, c.w, gh), "GO", Lit::On, HOT, Lx::Go);
    let y = c.y + gh + GAP;
    let paused = s.console.paused;
    kit::key_row(
        p,
        s,
        Rect::new(c.x, y, c.w, TOUCH),
        &[("BACK", Lit::Off, CARAMEL, Lx::Back), ("PAUSE", lit(paused), HOT, Lx::Pause)],
    );
    let er = Rect::new(c.x, y + TOUCH + GAP, c.w, c.y + c.h - y - TOUCH - GAP);
    if er.h >= TOUCH {
        let cue = s.console.playbacks.executors[0].stack.cues.get(picked).map(|c| (c.timing.fade, c.timing.delay));
        let ew = (er.w - GAP) / 2.0;
        for (n, label) in ["FADE", "DELAY"].iter().enumerate() {
            let v = cue.map(|(f, d)| if n == 0 { f } else { d } / 30.0);
            kit::encoder(
                p,
                s,
                Rect::new(er.x + n as f32 * (ew + GAP), er.y, ew, er.h),
                label,
                v,
                cue.is_some(),
                Lx::CueEnc(n as u8),
            );
        }
    }
}

/// Faders of the playbacks, each with its GO and a flash under it.
fn playback(p: &mut Painter, s: &mut State, r: Rect) {
    let w = (r.w - GAP * (FADERS - 1) as f32) / FADERS as f32;
    for n in 0..FADERS {
        let e = &s.console.playbacks.executors[desk::fader(n)];
        let (master, running, cues) = (e.master, e.current(), e.stack.cues.len());
        let x = r.x + n as f32 * (w + GAP);
        let col = Rect::new(x, r.y, w, r.h);
        panel(p, col);
        let status = match running {
            Some(i) => format!("cue {}/{cues}", i + 1),
            None if cues > 0 => format!("{cues} cues"),
            None => "empty".into(),
        };
        p.text_in(x + 8.0, r.y + 18.0, w - 16.0, Style { colour: INK, ..LABEL }, &format!("EXEC {}", n + 1));
        p.text_in(
            x + 8.0,
            r.y + 36.0,
            w - 16.0,
            Style { colour: if running.is_some() { HOT } else { FAINT }, ..LABEL },
            &status,
        );
        let fh = r.h - 44.0 - 2.0 * (TOUCH + GAP) - 8.0;
        let fr = Rect::new(x + (w - (w - 16.0).min(64.0)) * 0.5, r.y + 44.0, (w - 16.0).min(64.0), fh.max(TOUCH));
        kit::fader(p, s, fr, master, CARAMEL, Lx::ExFader(n as u8));
        let by = fr.y + fr.h + GAP;
        let lit_go = if s.console.storing { Lit::On } else { lit(running.is_some()) };
        key(
            p,
            s,
            Rect::new(x + 4.0, by, w - 8.0, TOUCH),
            if s.console.storing { "STORE" } else { "GO" },
            lit_go,
            HOT,
            Lx::ExGo(n as u8),
        );
        key(
            p,
            s,
            Rect::new(x + 4.0, by + TOUCH + GAP, w - 8.0, TOUCH),
            "FLASH",
            Lit::Off,
            CARAMEL,
            Lx::ExFlash(n as u8),
        );
    }
}

/// Bump pads, as big as the page allows, for live use.
fn busk(p: &mut Painter, s: &mut State, r: Rect) {
    let mw = 112.0;
    let g = Rect::new(r.x, r.y, r.w - mw - GAP * 2.0, r.h);
    let (cols, rows) = if g.w / g.h > 2.4 { (8, 2) } else { (4, 4) };
    let w = (g.w - GAP * (cols - 1) as f32) / cols as f32;
    let h = (g.h - GAP * (rows - 1) as f32) / rows as f32;
    let tints = [CARAMEL, HOT, CYAN, rgb(0xc58bff)];
    for n in 0..PADS {
        let b = Rect::new(g.x + (n % cols) as f32 * (w + GAP), g.y + (n / cols) as f32 * (h + GAP), w, h);
        let e = &s.console.playbacks.executors[desk::pad(n)];
        let (on, filled) = (e.current().is_some(), !e.stack.cues.is_empty());
        let tint = tints[(n % cols) * tints.len() / cols];
        let t = Lx::Bump(n as u8);
        let down = s.pressed(Target::Light(t));
        if on {
            p.glow(b.x, b.y + 6.0, b.w, b.h, 14.0, 18.0, fade(tint, 0x70));
            p.gradient(b.x, b.y, b.w, b.h, 14.0, fade(tint, 0xc0), fade(tint, 0x70), 1.5, INK);
        } else if filled {
            p.gradient(
                b.x,
                b.y,
                b.w,
                b.h,
                14.0,
                fade(tint, if down { 0x60 } else { 0x30 }),
                fade(tint, 0x12),
                1.0,
                fade(tint, 0xb0),
            );
        } else {
            p.outlined(b.x, b.y, b.w, b.h, 14.0, if down { rgb(0x2a211b) } else { rgb(0x130f0c) }, 1.0, HAIR);
        }
        if s.console.storing {
            p.outlined(b.x - 1.0, b.y - 1.0, b.w + 2.0, b.h + 2.0, 15.0, 0, 1.5, fade(HOT, 0xc0));
        }
        let ink = if on {
            INK
        } else if filled {
            rgb(0xe8dccf)
        } else {
            FAINT
        };
        centred(p, b, Style { colour: ink, ..VALUE }, &format!("{}", n + 1));
        hit(s, b, Target::Light(t));
    }
    let m = Rect::new(r.x + r.w - mw, r.y, mw, r.h);
    let flash = s.console.flash_pads;
    key(p, s, Rect::new(m.x, m.y, m.w, TOUCH), if flash { "FLASH" } else { "LATCH" }, lit(flash), HOT, Lx::PadMode);
    let words: &[&str] = if flash { &["Pads light", "while held"] } else { &["Pads stay on", "until tapped", "again"] };
    for (k, line) in words.iter().enumerate() {
        p.text_in(m.x + 4.0, m.y + TOUCH + 24.0 + k as f32 * 18.0, m.w - 4.0, Style { colour: MUTED, ..LABEL }, line);
    }
}

/// Every fixture with what it puts out, and where each value comes from.
fn sheet(p: &mut Painter, s: &mut State, r: Rect) {
    panel(p, r);
    let attrs = [
        Attribute::Dimmer,
        Attribute::Red,
        Attribute::Green,
        Attribute::Blue,
        Attribute::White,
        Attribute::Pan,
        Attribute::Tilt,
        Attribute::Zoom,
        Attribute::Gobo,
        Attribute::Strobe,
    ];
    let wide = r.w >= 900.0;
    let attrs = if wide { &attrs[..] } else { &attrs[..7] };
    let nw = (r.w * 0.22).clamp(120.0, 240.0);
    let cw = (r.w - nw - 90.0) / attrs.len() as f32;
    let head = 30.0;
    p.text(r.x + 14.0, r.y + 20.0, LABEL, "FIXTURE");
    for (k, &a) in attrs.iter().enumerate() {
        p.text_in(r.x + nw + k as f32 * cw, r.y + 20.0, cw - 4.0, LABEL, name(a));
    }
    p.text(r.x + r.w - 76.0, r.y + 20.0, LABEL, "FROM");
    let n = s.lights.patch.fixtures.len();
    let per = ((r.h - head - TOUCH - GAP) / (TOUCH + 2.0)).floor().max(1.0) as usize;
    let first = s.console.first[1].min(n.saturating_sub(per));
    s.console.first[1] = first;
    for (k, f) in (first..n).take(per).enumerate() {
        let b = Rect::new(r.x + 6.0, r.y + head + k as f32 * (TOUCH + 2.0), r.w - 12.0, TOUCH);
        let picked = s.console.programmer.selection.contains(f);
        p.rect(b.x, b.y, b.w, b.h, 8.0, if picked { fade(CYAN, 0x18) } else { fade(rgb(0xffffff), 0x04) });
        let base = b.y + b.h * 0.5 + 5.0;
        let c = shade(look_of(&s.lights, f));
        p.disc(b.x + 16.0, b.y + b.h * 0.5, 6.0, c, fade(c, 0x60));
        let fname = s.lights.patch.fixtures[f].name.clone();
        p.text_in(b.x + 30.0, base, nw - 40.0, if picked { Style { colour: CYAN, ..BODY } } else { BODY }, &fname);
        let d = &s.console;
        let mut from = "AUTO";
        for (k, &a) in attrs.iter().enumerate() {
            let touched = d.touched(f, a);
            let out = d.out.get(&f).and_then(|v| v.get(&a)).copied();
            if touched {
                from = "PROG";
            } else if out.is_some() && from == "AUTO" {
                from = "CUE";
            }
            let words = match (out, a) {
                (Some(v), Attribute::Gobo) => format!("{v:.0}"),
                (Some(v), _) => format!("{:.0}", v * 100.0),
                (None, _) => ".".into(),
            };
            let ink = if touched {
                CARAMEL
            } else if out.is_some() {
                INK
            } else {
                FAINT
            };
            p.text_in(r.x + nw + k as f32 * cw, base, cw - 4.0, Style { colour: ink, ..BODY }, &words);
        }
        let ink = match from {
            "PROG" => CARAMEL,
            "CUE" => INK,
            _ => FAINT,
        };
        p.text(r.x + r.w - 76.0, base, Style { colour: ink, ..LABEL }, from);
        hit(s, b, Target::Light(Lx::Pick(f as u16)));
    }
    let more = first + per < n;
    let pr = Rect::new(r.x + r.w - 2.0 * 64.0 - GAP - 8.0, r.y + r.h - TOUCH - GAP, 2.0 * 64.0 + GAP, TOUCH);
    kit::key_row(
        p,
        s,
        pr,
        &[
            ("<", if first > 0 { Lit::Off } else { Lit::Idle }, CYAN, Lx::Step(1, -1)),
            (">", if more { Lit::Off } else { Lit::Idle }, CYAN, Lx::Step(1, 1)),
        ],
    );
    p.text(r.x + 14.0, pr.y + 30.0, Style { colour: MUTED, ..LABEL }, &format!("{n} FIXTURES, caramel = programmer"));
}

/// The rig, its patch and the output, under one tab.
fn setup(p: &mut Painter, s: &mut State, r: Rect) {
    let page = s.lights.page;
    let subs = [
        ("FIXTURES", lit(page == RIG), CARAMEL, Lx::Page(RIG)),
        ("PATCH", lit(page == PATCH), CARAMEL, Lx::Page(PATCH)),
        ("OUTPUT", lit(page == OUTPUT), CARAMEL, Lx::Page(OUTPUT)),
        ("LAMPS", lit(page == LAMPS), CARAMEL, Lx::Page(LAMPS)),
    ];
    kit::key_row(p, s, Rect::new(r.x, r.y, (4.0 * 120.0f32).min(r.w), TOUCH), &subs);
    let body = Rect::new(r.x, r.y + TOUCH + GAP, r.w, r.h - TOUCH - GAP);
    match page {
        RIG => fixtures(p, s, body),
        OUTPUT => outputs(p, s, body),
        LAMPS => lamps(p, s, body),
        _ => patch(p, s, body),
    }
}

/// The music-led show: its modes over the auto page.
fn auto(p: &mut Painter, s: &mut State, r: Rect) {
    let l = &s.lights;
    let items: Vec<(&str, Lit, u32, Lx)> =
        MODES.iter().enumerate().map(|(n, &(name, m))| (name, lit(l.mode == m), CARAMEL, Lx::Mode(n as u8))).collect();
    kit::key_row(p, s, Rect::new(r.x, r.y, (3.0 * 120.0f32).min(r.w), TOUCH), &items);
    perform(p, s, Rect::new(r.x, r.y + TOUCH, r.w, r.h - TOUCH));
}

impl State {
    /// A press on a console control; false when it is one of the auto show's own.
    pub(super) fn pro_press(&mut self, t: Lx) -> bool {
        let count = self.lights.patch.fixtures.len();
        let d = &mut self.console;
        match t {
            Lx::Page(n) => {
                self.lights.page = n;
                d.menu = false;
                return true;
            }
            Lx::Menu => d.menu = !d.menu,
            Lx::Pick(f) => d.pick(usize::from(f)),
            Lx::Group(0) => d.pick_all((0..count).collect()),
            Lx::Group(g) => {
                let of: Vec<usize> =
                    (0..count).filter(|&f| self.lights.group_of(f) == Some(usize::from(g) - 1)).collect();
                d.pick_all(of);
            }
            Lx::Quick(0) => d.programmer.selection.every(2, 0),
            Lx::Quick(1) => d.programmer.selection.every(2, 1),
            Lx::Quick(2) => d.invert(count),
            Lx::Quick(3) => d.programmer.step(-1),
            Lx::Quick(_) => d.programmer.step(1),
            Lx::Step(list, by) => {
                let at = &mut d.first[usize::from(list) % 3];
                let page = if list == 0 { 4 } else { 6 };
                *at = if by < 0 { at.saturating_sub(page) } else { *at + page };
            }
            Lx::Key(0) => {
                if d.programmer.highlight.is_some() {
                    d.programmer.highlight = None;
                } else {
                    d.programmer.step(0);
                }
            }
            Lx::Key(1) => d.blind = !d.blind,
            Lx::Key(2) => d.clear(),
            Lx::Key(3) => d.storing = !d.storing,
            Lx::Key(4) => d.update(),
            Lx::Key(5) => d.undo(),
            Lx::Key(6) => d.fan = !d.fan,
            Lx::Key(_) => d.fine = !d.fine,
            Lx::Family(n) => d.family = FAMILIES[usize::from(n) % FAMILIES.len()].1,
            Lx::Tone(n) => d.colour = n,
            Lx::Swatch(n) => d.set_colour(SWATCHES[usize::from(n) % SWATCHES.len()].1),
            Lx::Level(v) => d.set(Attribute::Dimmer, f32::from(v) / 100.0),
            Lx::Gobo(n) => d.set(Attribute::Gobo, f32::from(n)),
            Lx::Macro(0) => d.programmer.release(Attribute::Control),
            Lx::Macro(n) => d.set(Attribute::Control, f32::from(n - 1)),
            Lx::Prism => {
                let on = d.shown(Attribute::Prism).unwrap_or(0.0) > 0.5;
                d.set(Attribute::Prism, if on { 0.0 } else { 1.0 });
            }
            Lx::Slot(pool, n) => d.slot(Pool::ALL[usize::from(pool) % 4], usize::from(n)),
            Lx::FxAdd(n) => match n {
                0 => d.add_effect(Attribute::Dimmer, Shape::Sine),
                1 => d.add_circle(),
                2 => d.add_effect(Attribute::Pan, Shape::Triangle),
                3 => d.add_effect(Attribute::Tilt, Shape::Sine),
                4 => d.add_effect(Attribute::Red, Shape::Square),
                _ => d.add_effect(Attribute::Zoom, Shape::Triangle),
            },
            Lx::FxPick(n) => d.fx = usize::from(n),
            Lx::FxDrop => d.drop_effect(),
            Lx::FxShape(n) => {
                if let Some(e) = d.effect() {
                    e.shape = SHAPES[usize::from(n) % SHAPES.len()].1;
                }
            }
            Lx::FxRate(n) => {
                if let Some(e) = d.effect() {
                    e.beats = RATES[usize::from(n) % RATES.len()].1;
                }
            }
            Lx::FxWings | Lx::FxBlocks => {
                let wings = t == Lx::FxWings;
                if let Some(e) = d.effect() {
                    let v = if wings { &mut e.spread.wings } else { &mut e.spread.blocks };
                    *v = (*v).max(1) % 4 + 1;
                    let spread = e.spread;
                    d.spread = spread;
                }
            }
            Lx::Go => d.go(),
            Lx::Back => d.back(),
            Lx::Pause => d.paused = !d.paused,
            Lx::CueRow(u16::MAX) => d.store(Dest::Cue),
            Lx::CueRow(i) if d.storing => {
                let _ = i;
                d.store(Dest::Cue);
            }
            Lx::CueRow(i) => {
                if d.cue == usize::from(i) {
                    d.goto(usize::from(i));
                } else {
                    d.cue = usize::from(i);
                }
            }
            Lx::ExGo(n) if d.storing => d.store(Dest::Fader(usize::from(n))),
            Lx::ExGo(n) => d.exec_go(desk::fader(usize::from(n))),
            Lx::ExFlash(n) => d.flash(desk::fader(usize::from(n))),
            Lx::Bump(n) => d.bump(desk::pad(usize::from(n))),
            Lx::PadMode => d.flash_pads = !d.flash_pads,
            _ => return false,
        }
        true
    }

    /// A finger on a console control at (`x`, `y`) in `r`, moved by `delta`; false when not one.
    pub(super) fn pro_at(&mut self, t: Lx, r: Rect, (x, y): (f32, f32), (dx, dy): (f32, f32)) -> bool {
        let (u, v) = (((x - r.x) / r.w).clamp(0.0, 1.0), ((y - r.y) / r.h).clamp(0.0, 1.0));
        let turn = (dx - dy * 1.5) / 240.0;
        let d = &mut self.console;
        match t {
            Lx::Enc(n) => {
                if turn != 0.0 {
                    d.nudge(attr(n), turn);
                }
            }
            Lx::Field => d.set_colour(hue(u, 1.0 - v, 1.0)),
            Lx::Xy if d.fine => {
                d.nudge(Attribute::Pan, dx / r.w);
                d.nudge(Attribute::Tilt, -dy / r.h);
            }
            Lx::Xy => d.aim(u, 1.0 - v),
            Lx::FxEnc(n) => {
                let fine = if d.fine { 0.1 } else { 1.0 };
                if let Some(e) = d.effect() {
                    let by = turn * fine;
                    match n {
                        0 => e.phase = (e.phase + by * 720.0).clamp(0.0, 720.0),
                        1 => e.size = (e.size + by).clamp(0.0, 1.0),
                        2 => e.low = (e.low + by).clamp(0.0, 1.0),
                        _ => e.high = (e.high + by).clamp(0.0, 1.0),
                    }
                }
            }
            Lx::CueEnc(n) => {
                let i = d.cue;
                if let Some(c) = d.playbacks.executors[0].stack.cues.get_mut(i) {
                    let at = if n == 0 { &mut c.timing.fade } else { &mut c.timing.delay };
                    *at = (*at + turn * 30.0).clamp(0.0, 30.0);
                }
            }
            Lx::ExFader(n) => d.fade_to(desk::fader(usize::from(n)), 1.0 - v),
            Lx::Gm => self.lights.master = if r.h > r.w { 1.0 - v } else { u },
            _ => return false,
        }
        true
    }

    /// A finger lifted from a console control.
    pub(crate) fn light_release(&mut self, t: Lx) {
        match t {
            Lx::ExFlash(n) => self.console.unflash(desk::fader(usize::from(n))),
            Lx::Bump(n) => self.console.unflash(desk::pad(usize::from(n))),
            Lx::Sfx(t) => self.sfx_release(t),
            Lx::Lamp(pad) => self.lamp_pad_release(pad),
            _ => {}
        }
    }
}
