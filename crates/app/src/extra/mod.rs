//! The Extra tab: mods, skins, sample packs and controller mappings from the website, each a card to install,
//! update, wear or uninstall with one tap.

pub mod catalogue;
pub mod get;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use sugar_layout::Rect;
use sugar_ui::{Painter, Weight, rgb};

use self::catalogue::{Item, Kind};
use self::get::{Have, Record};
use crate::listen::motion::{self, BOUNCE, SNAP, Springs};
use crate::skin::picture::Picture;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use crate::theme::{self, ACCENT, BORDER, DIM, PANEL, RAISED, TEXT};

/// What a tap in the Extra tab does; items by their place in the catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    Tab(u8),
    Card(u16),
    /// The card's button: install, update or wear.
    Act(u16),
    Remove(u16),
    Refresh,
    Undo,
}

/// What a fetch on a thread of its own hands back.
pub enum Came {
    List(Result<Vec<u8>, String>),
    Picture(String, Result<Picture, String>),
    File(String, Result<Vec<u8>, String>),
}

/// A download under way: what of it has come, out of its size.
pub struct Job {
    pub id: String,
    pub got: Arc<AtomicU64>,
    pub total: u64,
}

/// A preview picture: asked for, there to draw by its key from the clock it came at, or not to be had.
pub enum Pic {
    Asked,
    Ready(u64, Picture, f32),
    None,
}

/// A line along the foot of the tab, with Undo when it says something was removed.
pub struct Toast {
    pub text: String,
    pub undo: Option<Item>,
    pub at: f32,
}

pub struct Extra {
    pub list: Vec<Item>,
    /// Whether the site has been asked since the app started.
    pub asked: bool,
    pub loading: bool,
    /// Why the list shown is the kept one, when it is.
    pub offline: Option<String>,
    /// Why there is no list at all.
    pub error: Option<String>,
    pub tab: Kind,
    pub records: Vec<Record>,
    pub jobs: Vec<Job>,
    /// Installs just finished, by id and the clock then: their buttons show a tick a moment.
    pub done: Vec<(String, f32)>,
    pub pictures: std::collections::HashMap<String, Pic>,
    pub springs: Springs,
    pub scroll: motion::Scroll,
    /// The card the keys move between, by its place in the catalogue, and whether it must be brought into sight.
    pub focus: Option<usize>,
    pub reveal: bool,
    pub toast: Option<Toast>,
    /// The columns of the last grid drawn, for the up and down keys.
    pub cols: usize,
    /// The clock when the cards last came in, for each to follow the one before.
    pub shown_at: f32,
    pub tx: Sender<Came>,
    pub rx: Receiver<Came>,
}

impl Default for Extra {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            list: Vec::new(),
            asked: false,
            loading: false,
            offline: None,
            error: None,
            tab: Kind::Mod,
            records: Vec::new(),
            jobs: Vec::new(),
            done: Vec::new(),
            pictures: std::collections::HashMap::new(),
            springs: Springs::default(),
            scroll: motion::Scroll::default(),
            focus: None,
            reveal: false,
            toast: None,
            cols: 1,
            shown_at: 0.0,
            tx,
            rx,
        }
    }
}

/// How long a toast stays, and how long a finished install shows its tick, in seconds.
pub const TOAST: f32 = 6.0;
const TICK: f32 = 1.4;
/// Seconds a preview takes to fade in once it came.
const COME: f32 = 0.35;
/// How long a card takes to come in, and the beat between one and the next.
const ENTER: f32 = 0.42;
const STAGGER: f32 = 0.055;

const K_HOVER: u32 = 1;
const K_PRESS: u32 = 2;
const K_BUTTON: u32 = 3;
const K_LINE: u32 = 4;
const K_SPIN: u32 = 5;

const GAP: f32 = 18.0;
const CARD_MIN: f32 = 290.0;
const MAX_W: f32 = 1320.0;

impl Extra {
    /// The kinds given a tab: controllers only once the site has any.
    pub fn tabs(&self) -> Vec<Kind> {
        let any = |k: Kind| self.list.iter().any(|i| i.kind() == k);
        Kind::ALL.into_iter().filter(|&k| k != Kind::Controller || any(k)).collect()
    }

    /// The items of the open tab, by their place in the catalogue.
    pub fn shown(&self) -> Vec<usize> {
        (0..self.list.len()).filter(|&n| self.list[n].kind() == self.tab).collect()
    }

    pub fn job(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn say(&mut self, text: impl Into<String>, undo: Option<Item>) {
        self.toast = Some(Toast { text: text.into(), undo, at: self.springs.clock });
    }

    /// The cards come in afresh, one after another.
    pub fn enter(&mut self) {
        self.shown_at = self.springs.clock;
    }

    /// Whether anything on the tab still moves, so frames keep coming.
    pub fn moving(&self) -> bool {
        let clock = self.springs.clock;
        self.springs.moving()
            || self.scroll.moving()
            || self.loading
            || !self.jobs.is_empty()
            || clock - self.shown_at < ENTER + STAGGER * 12.0
            || self.done.iter().any(|d| clock - d.1 < TICK)
            || self.toast.as_ref().is_some_and(|t| clock - t.at < TOAST)
            || self.pictures.values().any(|p| match p {
                Pic::Asked => true,
                Pic::Ready(_, _, at) => clock - at < COME,
                Pic::None => false,
            })
    }
}

/// The place of the grid's cards in `r`, its columns, and each card's size.
pub fn grid(r: Rect, n: usize, top: f32) -> (Vec<Rect>, usize) {
    let (cw, x0) = width(r);
    let cols = (((cw + GAP) / (CARD_MIN + GAP)).floor() as usize).clamp(1, 4);
    let w = (cw - GAP * (cols - 1) as f32) / cols as f32;
    let h = 340.0;
    let cards = (0..n)
        .map(|k| Rect::new(x0 + (k % cols) as f32 * (w + GAP), top + (k / cols) as f32 * (h + GAP), w, h))
        .collect();
    (cards, cols)
}

/// The content's width and its left edge, centred in `r`.
fn width(r: Rect) -> (f32, f32) {
    let pad = (r.w * 0.05).clamp(16.0, 48.0);
    let cw = (r.w - pad * 2.0).min(MAX_W);
    (cw, r.x + (r.w - cw) * 0.5)
}

/// Each kind's colour, one of the app's inks so a skin recolours it.
fn colour(k: Kind) -> u32 {
    match k {
        Kind::Mod => theme::STEM[0],
        Kind::Skin => ACCENT,
        Kind::Pack => theme::STEM[2],
        Kind::Controller => theme::AUTOMIX,
    }
}

fn singular(k: Kind) -> &'static str {
    match k {
        Kind::Mod => "MOD",
        Kind::Skin => "SKIN",
        Kind::Pack => "SAMPLE PACK",
        Kind::Controller => "CONTROLLER",
    }
}

/// A size in bytes as people read it.
pub fn size(b: u64) -> String {
    match b {
        0..1_000 => format!("{b} B"),
        1_000..1_000_000 => format!("{:.0} KB", b as f64 / 1e3),
        _ => format!("{:.1} MB", b as f64 / 1e6),
    }
}

/// Eased out: quick at first, settling at the end.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// The Extra tab in `r`: the header, the kinds' tabs, then the cards, the skeleton while the list comes, or why
/// there is none.
pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    s.extra_turn();
    let calm = s.settings.on(crate::settings::Opt::Calm);
    let e = &mut s.extra;
    e.springs.begin();
    e.scroll.step(e.springs.dt);
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::BACKDROP);
    p.glow(r.x + r.w * 0.15, r.y - 160.0, r.w * 0.7, 260.0, 130.0, 120.0, fade(ACCENT, 0x10));
    let (cw, x0) = width(r);
    let y = r.y - e.scroll.shown(p.scale());
    let big = 38.0;
    p.text(x0, y + 22.0 + big, theme::style(big, Weight::Bold, TEXT), "Extra");
    let line = "Mods, skins and sample packs, one tap to install";
    p.text(x0, y + 50.0 + big, theme::style(14.0, Weight::Regular, DIM), line);
    refresh_button(p, s, Rect::new(x0 + cw - 48.0, y + 18.0, 48.0, 48.0), calm);
    let mut top = y + 76.0 + big;
    if let Some(why) = s.extra.offline.clone() {
        let st = theme::style(12.5, Weight::Semibold, theme::STEM[2]);
        p.disc(x0 + 4.0, top - 4.0, 3.5, theme::STEM[2], theme::STEM[2]);
        p.text_in(x0 + 14.0, top, cw - 14.0, st, &format!("Offline: the list kept from your last visit. {why}"));
        top += 22.0;
    }
    top = tabs(p, s, x0, top + 6.0, cw, calm) + 22.0;
    let shown = s.extra.shown();
    let (cards, cols) = grid(r, shown.len(), top);
    s.extra.cols = cols;
    let bottom = if s.extra.list.is_empty() {
        if s.extra.loading || !s.extra.asked {
            skeleton(p, s, r, top)
        } else {
            nothing(p, s, Rect::new(x0, top, cw, 260.0), true)
        }
    } else if shown.is_empty() {
        nothing(p, s, Rect::new(x0, top, cw, 260.0), false)
    } else {
        for (k, (&n, c)) in shown.iter().zip(&cards).enumerate() {
            card(p, s, n, k, *c, calm);
        }
        cards.last().map_or(top, |c| c.y + c.h)
    };
    let e = &mut s.extra;
    let content = bottom + e.scroll.shown(p.scale()) - r.y + 96.0;
    e.scroll.max = (content - r.h).max(0.0);
    if std::mem::take(&mut e.reveal)
        && let Some(c) = e.focus.and_then(|f| shown.iter().position(|&n| n == f)).and_then(|k| cards.get(k))
    {
        if c.y < r.y + 8.0 {
            e.scroll.nudge(c.y - r.y - 8.0);
        } else if c.y + c.h > r.y + r.h - 8.0 {
            e.scroll.nudge(c.y + c.h - (r.y + r.h - 8.0));
        }
    }
    toast(p, s, r);
}

fn refresh_button(p: &mut Painter, s: &mut State, b: Rect, calm: bool) {
    let t = Target::Extra(Tap::Refresh);
    let (lit, down) = (s.lit(t), s.pressed(t));
    let e = &mut s.extra;
    let k = e.springs.press(motion::key(K_PRESS, u32::MAX), down, 0.9, BOUNCE);
    let (cx, cy) = (b.x + b.w * 0.5, b.y + b.h * 0.5);
    let rad = 20.0 * k;
    p.outlined(cx - rad, cy - rad, rad * 2.0, rad * 2.0, rad, if lit { RAISED } else { PANEL }, 1.0, BORDER);
    let turn = if e.loading && !calm { e.springs.clock * 1.2 } else { 0.0 };
    let spin = e.springs.unit(motion::key(K_SPIN, 0), turn, SNAP);
    p.arc(cx, cy, 8.0 * k, 2.0, spin.fract() + 0.1, 0.72, if e.loading { ACCENT } else { TEXT });
    let a = (spin.fract() + 0.82) * std::f32::consts::TAU;
    let (hx, hy) = (cx + a.sin() * 8.0 * k, cy - a.cos() * 8.0 * k);
    p.disc(hx, hy, 2.6, if e.loading { ACCENT } else { TEXT }, if e.loading { ACCENT } else { TEXT });
    hit(s, b, t);
}

/// The kinds as tabs from `x` along `y`, a line under the open one sliding to it; returns the row's foot.
fn tabs(p: &mut Painter, s: &mut State, x: f32, y: f32, w: f32, calm: bool) -> f32 {
    let kinds = s.extra.tabs();
    let st = |on: bool| theme::style(15.0, Weight::Semibold, if on { TEXT } else { DIM });
    let h = 46.0;
    p.rect(x, y + h - 1.0, w, 1.0, 0.0, theme::SEPARATOR);
    let mut at = x;
    let mut under = (x, 0.0);
    for (n, k) in kinds.iter().enumerate() {
        let on = *k == s.extra.tab;
        let label = tab_label(&s.extra, *k);
        let tw = p.text_width(st(on), &label) + 28.0;
        let b = Rect::new(at, y, tw, h);
        let t = Target::Extra(Tap::Tab(n as u8));
        if s.lit(t) && !on {
            p.rect(b.x + 2.0, b.y + 5.0, b.w - 4.0, b.h - 12.0, 10.0, RAISED);
        }
        p.text(b.x + 14.0, b.y + 28.0, st(on), &label);
        if on {
            under = (b.x + 10.0, b.w - 20.0);
        }
        hit(s, b, t);
        at += tw + 4.0;
    }
    let e = &mut s.extra;
    let (ux, uw) = if calm {
        under
    } else {
        (e.springs.px(motion::key(K_LINE, 0), under.0, SNAP), e.springs.px(motion::key(K_LINE, 1), under.1, SNAP))
    };
    p.rect(ux, y + h - 3.0, uw, 3.0, 1.5, ACCENT);
    y + h
}

/// A kind's tab: its name, and how many it lists when there are any.
fn tab_label(e: &Extra, k: Kind) -> String {
    match e.list.iter().filter(|i| i.kind() == k).count() {
        0 => k.label().to_owned(),
        n => format!("{} {n}", k.label()),
    }
}

/// Grey cards with light passing over them while the list comes; returns their foot.
fn skeleton(p: &mut Painter, s: &mut State, r: Rect, top: f32) -> f32 {
    let (cards, _) = grid(r, 6, top);
    let clock = s.extra.springs.clock;
    for (n, c) in cards.iter().enumerate() {
        p.rect(c.x, c.y, c.w, c.h, 18.0, PANEL);
        p.rect(c.x + 8.0, c.y + 8.0, c.w - 16.0, 132.0, 13.0, RAISED);
        for (k, (dy, share)) in [(170.0, 0.55), (196.0, 0.8), (218.0, 0.6)].into_iter().enumerate() {
            p.rect(c.x + 18.0, c.y + dy, (c.w - 36.0) * share, if k == 0 { 14.0 } else { 9.0 }, 5.0, RAISED);
        }
        let phase = ((clock * 0.7 - n as f32 * 0.08).rem_euclid(1.4) - 0.2) / 1.0;
        let band = c.w * 0.35;
        let bx = c.x - band + (c.w + band) * phase;
        let (l, rt) = (bx.max(c.x), (bx + band).min(c.x + c.w));
        if rt > l {
            p.glow(l, c.y + 6.0, rt - l, c.h - 12.0, 18.0, 40.0, fade(TEXT, 0x0c));
        }
    }
    cards.last().map_or(top, |c| c.y + c.h)
}

/// Why no cards show: nothing of this kind yet, or no list at all and why, with a way to ask again.
fn nothing(p: &mut Painter, s: &mut State, r: Rect, failed: bool) -> f32 {
    let cx = r.x + r.w * 0.5;
    let ink = if failed { theme::STEM[1] } else { colour(s.extra.tab) };
    p.disc(cx, r.y + 56.0, 34.0, fade(ink, 0x30), fade(ink, 0x10));
    mark(p, s.extra.tab, cx, r.y + 56.0, 1.1, ink);
    let (head, line) = if failed {
        ("Could not reach the site".to_owned(), s.extra.error.clone().unwrap_or_default())
    } else {
        (
            "Nothing here yet".to_owned(),
            format!("New {} show up here as they are added.", s.extra.tab.label().to_lowercase()),
        )
    };
    theme::centred(p, Rect::new(r.x, r.y + 104.0, r.w, 30.0), theme::style(19.0, Weight::Bold, TEXT), &head);
    let st = theme::style(13.5, Weight::Regular, DIM);
    let lw = p.text_width(st, &line).min(r.w);
    p.text_in(cx - lw * 0.5, r.y + 150.0, r.w, st, &line);
    if failed {
        let b = Rect::new(cx - 70.0, r.y + 174.0, 140.0, 48.0);
        let t = Target::Extra(Tap::Refresh);
        p.rect(b.x, b.y, b.w, b.h, 24.0, ACCENT);
        if s.lit(t) {
            p.rect(b.x, b.y, b.w, b.h, 24.0, fade(TEXT, 0x30));
        }
        theme::centred(p, b, theme::style(15.0, Weight::Bold, theme::BACKDROP), "Try again");
        hit(s, b, t);
    }
    r.y + r.h
}

/// A kind's drawn mark about `(cx, cy)`, `k` times its own size.
fn mark(p: &mut Painter, kind: Kind, cx: f32, cy: f32, k: f32, ink: u32) {
    let u = |v: f32| v * k;
    match kind {
        Kind::Mod => {
            p.rect(cx - u(9.0), cy - u(4.0), u(18.0), u(13.0), u(4.0), ink);
            for dx in [-4.5, 4.5] {
                p.rect(cx + u(dx) - u(1.5), cy - u(12.0), u(3.0), u(9.0), u(1.5), ink);
            }
            p.rect(cx - u(2.0), cy + u(8.0), u(4.0), u(7.0), u(2.0), ink);
        }
        Kind::Skin => {
            p.outlined(cx - u(12.0), cy - u(12.0), u(24.0), u(24.0), u(12.0), 0, u(2.5), ink);
            for (dx, dy) in [(-5.0, -4.0), (4.0, -5.0), (6.0, 4.0)] {
                p.disc(cx + u(dx), cy + u(dy), u(2.8), ink, ink);
            }
        }
        Kind::Pack => {
            for (n, h) in [8.0, 16.0, 24.0, 12.0, 18.0, 7.0].into_iter().enumerate() {
                p.rect(cx - u(13.5) + u(n as f32 * 5.0), cy - u(h * 0.5), u(3.0), u(h), u(1.5), ink);
            }
        }
        Kind::Controller => {
            p.outlined(cx - u(14.0), cy - u(10.0), u(28.0), u(20.0), u(4.0), 0, u(2.2), ink);
            for dx in [-7.0, 0.0] {
                p.disc(cx + u(dx), cy - u(2.0), u(2.8), ink, ink);
            }
            p.rect(cx + u(6.0), cy - u(6.0), u(2.2), u(12.0), u(1.1), ink);
        }
    }
}

/// One item's card: its art, its kind, its name and details, and its button, coming in a beat after the one
/// before, lifting under the pointer and giving under a finger.
fn card(p: &mut Painter, s: &mut State, n: usize, k: usize, c: Rect, calm: bool) {
    let item = s.extra.list[n].clone();
    let at = n as u16;
    let (tc, ta, tr) = (Target::Extra(Tap::Card(at)), Target::Extra(Tap::Act(at)), Target::Extra(Tap::Remove(at)));
    let over = [tc, ta, tr].into_iter().any(|t| s.lit(t));
    let down = [tc, ta].into_iter().any(|t| s.pressed(t));
    let focused = s.extra.focus == Some(n);
    let e = &mut s.extra;
    let enter = if calm { 1.0 } else { ease((e.springs.clock - e.shown_at - k as f32 * STAGGER) / ENTER) };
    let lift = if calm {
        f32::from(u8::from(over))
    } else {
        e.springs.unit(motion::key(K_HOVER, at.into()), f32::from(u8::from(over)), SNAP)
    };
    let press = if calm { 1.0 } else { e.springs.press(motion::key(K_PRESS, at.into()), down, 0.975, BOUNCE) };
    let mut d = crate::listen::glass::scaled(c, press * (1.0 + 0.012 * lift));
    d.y += motion::snap((1.0 - enter) * 28.0 - lift * 3.0, p.scale());
    let alpha = (enter * 255.0) as u32;
    let kc = colour(item.kind());
    p.glow(
        d.x + 4.0,
        d.y + 10.0 + lift * 6.0,
        d.w - 8.0,
        d.h - 6.0,
        18.0,
        22.0 + lift * 16.0,
        fade(rgb(0x000000), (0x60 as f32 * enter + lift * 40.0) as u32),
    );
    let edge = if focused {
        ACCENT
    } else if over {
        theme::FAINT
    } else {
        BORDER
    };
    p.outlined(d.x, d.y, d.w, d.h, 18.0, fade(PANEL, alpha), if focused { 2.0 } else { 1.0 }, fade(edge, alpha));
    let art = Rect::new(d.x + 8.0, d.y + 8.0, d.w - 16.0, 132.0);
    p.gradient(art.x, art.y, art.w, art.h, 13.0, fade(kc, alpha * 0x50 / 255), fade(kc, alpha * 0x12 / 255), 0.0, 0);
    if preview(p, s, &item, art, alpha) {
        p.layer();
    } else {
        let (cx, cy) = (art.x + art.w * 0.5, art.y + art.h * 0.5);
        p.glow(cx - 40.0, cy - 40.0, 80.0, 80.0, 40.0, 30.0, fade(kc, alpha * 0x30 / 255));
        mark(p, item.kind(), cx, cy, 1.6, fade(kc, alpha));
    }
    let badge = theme::style(10.5, Weight::Bold, fade(kc, alpha));
    let bw = p.text_width(badge, singular(item.kind())) + 18.0;
    p.rect(art.x + 10.0, art.y + 10.0, bw, 22.0, 11.0, fade(theme::BACKDROP, alpha * 0xc0 / 255));
    p.text(art.x + 19.0, art.y + 25.0, badge, singular(item.kind()));
    let have = get::have(crate::store::dir().as_deref(), &s.extra.records, &item);
    let update = matches!(&have, Have::Yes(v) if catalogue::newer(&item.version, v));
    let state = match &have {
        Have::BuiltIn => Some(("BUILT IN", DIM)),
        Have::Yes(_) if update => Some(("UPDATE", theme::STEM[2])),
        Have::Yes(_) => Some(("INSTALLED", theme::AUTOMIX)),
        Have::No => None,
    };
    if let Some((word, ink)) = state {
        let st = theme::style(10.5, Weight::Bold, fade(ink, alpha));
        let sw = p.text_width(st, word) + 18.0;
        p.rect(art.x + art.w - sw - 10.0, art.y + 10.0, sw, 22.0, 11.0, fade(theme::BACKDROP, alpha * 0xc0 / 255));
        p.text(art.x + art.w - sw + 9.0 - 10.0, art.y + 25.0, st, word);
    }
    let tx = d.x + 18.0;
    let tw = d.w - 36.0;
    p.text_in(tx, art.y + art.h + 30.0, tw, theme::style(18.0, Weight::Bold, fade(TEXT, alpha)), &item.name);
    let mut meta = Vec::new();
    if !item.author.is_empty() {
        meta.push(format!("by {}", item.author));
    }
    if !item.version.is_empty() {
        meta.push(format!("v{}", item.version));
    }
    if item.size > 0 {
        meta.push(size(item.size));
    }
    let meta = meta.join("  \u{b7}  ");
    p.text_in(tx, art.y + art.h + 50.0, tw, theme::style(12.5, Weight::Regular, fade(DIM, alpha)), &meta);
    let st = theme::style(13.0, Weight::Regular, fade(TEXT, alpha * 0xa8 / 255));
    for (row, l) in wrap(p, st, &item.summary, tw).iter().take(3).enumerate() {
        p.text_in(tx, art.y + art.h + 74.0 + row as f32 * 18.0, tw, st, l);
    }
    hit(s, d, tc);
    button(p, s, &item, &have, update, d, alpha, calm);
    if matches!(have, Have::Yes(_)) && s.extra.job(&item.id).is_none() {
        let st = theme::style(13.0, Weight::Semibold, fade(if s.lit(tr) { theme::STEM[1] } else { DIM }, alpha));
        let b = Rect::new(d.x + 6.0, d.y + d.h - 54.0, p.text_width(st, "Uninstall") + 24.0, 48.0);
        p.text(b.x + 12.0, b.y + 29.0, st, "Uninstall");
        hit(s, b, tr);
    }
}

/// `text` broken at spaces into lines no wider than `w`.
fn wrap(p: &Painter, st: sugar_ui::Style, text: &str, w: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut now = String::new();
    for word in text.split_whitespace() {
        let next = if now.is_empty() { word.to_owned() } else { format!("{now} {word}") };
        if p.text_width(st, &next) > w && !now.is_empty() {
            lines.push(std::mem::replace(&mut now, word.to_owned()));
        } else {
            now = next;
        }
    }
    if !now.is_empty() {
        lines.push(now);
    }
    lines
}

/// The card's button: Install, Update or Wear; a ring filling while it downloads, then a tick.
#[allow(clippy::too_many_arguments)]
fn button(p: &mut Painter, s: &mut State, item: &Item, have: &Have, update: bool, d: Rect, alpha: u32, calm: bool) {
    let t = Target::Extra(Tap::Act(s.extra.list.iter().position(|i| i.id == item.id).unwrap_or(0) as u16));
    let skin = item.kind() == Kind::Skin;
    let worn = skin
        && get::skin_id(&s.extra.records, item)
            .is_some_and(|id| crate::skin::Part::BOTH.iter().any(|&part| s.skins.worn(part).id == id));
    let fits = catalogue::fits(item);
    let (label, filled) = match have {
        _ if !fits => ("Needs a newer app", false),
        Have::No => ("Install", true),
        Have::Yes(_) if update => ("Update", true),
        _ if worn => ("Worn", false),
        _ if skin => ("Wear", true),
        _ => ("Installed", false),
    };
    let e = &mut s.extra;
    let busy = e.job(&item.id).map(|j| (j.got.load(Ordering::Relaxed) as f32 / j.total.max(1) as f32).min(1.0));
    let ticked = e.done.iter().any(|x| x.0 == item.id && e.springs.clock - x.1 < TICK);
    let h = 44.0;
    let st = theme::style(14.5, Weight::Bold, 0);
    let full = p.text_width(st, label) + 40.0;
    let want = if busy.is_some() || ticked { h } else { full };
    let w = if calm { want } else { e.springs.px(motion::key(K_BUTTON, t_index(t)), want, SNAP) };
    let b = Rect::new(d.x + d.w - 14.0 - w, d.y + d.h - 14.0 - h, w, h);
    let lit = s.lit(t);
    if let Some(k) = busy {
        p.outlined(b.x, b.y, b.w, b.h, h * 0.5, fade(RAISED, alpha), 1.0, fade(BORDER, alpha));
        let (cx, cy) = (b.x + b.w * 0.5, b.y + h * 0.5);
        p.arc(cx, cy, 13.0, 3.0, 0.0, 1.0, fade(theme::SEPARATOR, alpha));
        p.arc(cx, cy, 13.0, 3.0, 0.0, k.max(0.03), fade(ACCENT, alpha));
    } else if ticked {
        p.rect(b.x, b.y, b.w, b.h, h * 0.5, fade(theme::AUTOMIX, alpha));
        let (cx, cy) = (b.x + b.w * 0.5, b.y + h * 0.5);
        let ink = fade(theme::BACKDROP, alpha);
        p.line((cx - 8.0, cy), (cx - 2.5, cy + 6.0), 3.0, ink);
        p.line((cx - 2.5, cy + 6.0), (cx + 8.5, cy - 6.0), 3.0, ink);
    } else if filled && fits {
        p.rect(b.x, b.y, b.w, b.h, h * 0.5, fade(ACCENT, alpha));
        if lit {
            p.rect(b.x, b.y, b.w, b.h, h * 0.5, fade(TEXT, alpha * 0x30 / 255));
        }
        if w > full - 2.0 {
            theme::centred(p, b, sugar_ui::Style { colour: fade(theme::BACKDROP, alpha), ..st }, label);
        }
    } else {
        let ink = if worn { ACCENT } else { DIM };
        p.outlined(
            b.x,
            b.y,
            b.w,
            b.h,
            h * 0.5,
            fade(if lit { RAISED } else { PANEL }, alpha),
            1.0,
            fade(BORDER, alpha),
        );
        if w > full - 2.0 {
            theme::centred(p, b, sugar_ui::Style { colour: fade(ink, alpha), ..st }, label);
        }
    }
    hit(s, Rect::new(b.x - 4.0, b.y - 4.0, b.w + 8.0, b.h + 8.0), t);
}

fn t_index(t: Target) -> u32 {
    match t {
        Target::Extra(Tap::Act(n)) => n.into(),
        _ => 0,
    }
}

/// The item's first preview over `art`, kept no bigger than a picture cell so the cut is in its pixels; asked for
/// when it is not here yet; false while there is none.
fn preview(p: &mut Painter, s: &mut State, item: &Item, art: Rect, alpha: u32) -> bool {
    let Some(path) = item.previews.first() else { return false };
    match s.extra.pictures.get(path) {
        Some(Pic::Ready(key, pic, at)) => {
            let come = ease((s.extra.springs.clock - at) / COME);
            let tint = fade(rgb(0xffffff), (alpha as f32 * come) as u32);
            let want = art.w / art.h;
            let (w, h) = (pic.w as f32, pic.h as f32);
            let cut = if w / h > want {
                let cw = h * want;
                [((w - cw) * 0.5) as u16, 0, cw as u16, pic.h as u16]
            } else {
                let ch = w / want;
                [0, ((h - ch) * 0.5) as u16, pic.w as u16, ch as u16]
            };
            if !p.picture_cut(*key, cut, (art.x, art.y, art.w, art.h), 0.0, tint) {
                p.pictures.set(*key, pic.w as usize, pic.h as usize, &pic.rgba);
                p.picture_cut(*key, cut, (art.x, art.y, art.w, art.h), 0.0, tint);
            }
            true
        }
        Some(_) => false,
        None => {
            s.extra.pictures.insert(path.clone(), Pic::Asked);
            let (tx, path) = (s.extra.tx.clone(), path.clone());
            let cache = crate::store::dir().map(|d| get::dir(&d));
            let _ = std::thread::Builder::new().name("extra picture".into()).spawn(move || {
                let kept = cache.as_ref().map(|c| get::picture_at(c, &path));
                let bytes = match kept.as_ref().and_then(|k| std::fs::read(k).ok()) {
                    Some(b) => Ok(b),
                    None => get::fetch(&get::url(&path), 4 << 20, &AtomicU64::new(0)).inspect(|b| {
                        if let Some(k) = &kept {
                            let _ = crate::skin::store::write_whole(k, b);
                        }
                    }),
                };
                let _ = tx.send(Came::Picture(
                    path,
                    bytes.and_then(|b| crate::skin::picture::decode(b, sugar_ui::CELL as u32)),
                ));
            });
            false
        }
    }
}

/// The line along the foot, with Undo after an uninstall; it fades as its time runs out.
fn toast(p: &mut Painter, s: &mut State, r: Rect) {
    let clock = s.extra.springs.clock;
    let Some(t) = &s.extra.toast else { return };
    let age = clock - t.at;
    if age >= TOAST {
        s.extra.toast = None;
        return;
    }
    let k = ease(age / 0.25).min(((TOAST - age) / 0.4).min(1.0));
    let alpha = (k * 255.0) as u32;
    let st = theme::style(14.0, Weight::Semibold, fade(TEXT, alpha));
    let ust = theme::style(14.0, Weight::Bold, fade(ACCENT, alpha));
    let uw = if t.undo.is_some() { p.text_width(ust, "Undo") + 32.0 } else { 0.0 };
    let tw = p.text_width(st, &t.text).min(r.w - 80.0 - uw);
    let w = tw + uw + 40.0;
    let y = r.y + r.h - 76.0 + (1.0 - k) * 20.0;
    let b = Rect::new(r.x + (r.w - w) * 0.5, y, w, 52.0);
    let text = t.text.clone();
    let undo = t.undo.is_some();
    p.layer();
    p.glow(b.x, b.y + 8.0, b.w, b.h, 26.0, 24.0, fade(rgb(0x000000), alpha * 0x70 / 255));
    p.outlined(b.x, b.y, b.w, b.h, 26.0, fade(theme::MENU, alpha), 1.0, fade(theme::MENU_BORDER, alpha));
    p.text_in(b.x + 20.0, b.y + 32.0, tw, st, &text);
    if undo {
        let ux = b.x + 20.0 + tw + 20.0;
        p.text(ux + 12.0, b.y + 32.0, ust, "Undo");
        hit(s, Rect::new(ux, b.y, uw, b.h), Target::Extra(Tap::Undo));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::View;

    fn painter() -> Painter {
        Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")))
    }

    fn listed(s: &mut State) {
        let text =
            std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/mods/catalogue.json"));
        let list = catalogue::parse(&text.unwrap()).unwrap().items;
        for path in list.iter().flat_map(|i| i.previews.first()) {
            let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site").join(path));
            let pic = crate::skin::picture::decode(bytes.unwrap(), sugar_ui::CELL as u32).unwrap();
            s.extra.pictures.insert(path.clone(), Pic::Ready(path.len() as u64 | 1 << 40, pic, -10.0));
        }
        s.extra.list = list;
        s.extra.asked = true;
    }

    fn frames(s: &mut State, p: &mut Painter, (w, h): (f32, f32), scale: f32, n: usize) {
        for _ in 0..n {
            s.tick();
            p.begin(scale);
            crate::sugar::paint(p, s, w / scale, h / scale);
        }
    }

    #[test]
    fn the_extra_tab_comes_after_games_and_opens_its_page() {
        let mut s = State::new(None, |_| None, None, 48_000);
        let mut p = painter();
        frames(&mut s, &mut p, (1920.0, 1080.0), 1.0, 2);
        let games = s.rect_of(Target::View(View::Games)).expect("Games on the bar");
        let extra = s.rect_of(Target::View(View::Extra)).expect("Extra on the bar");
        assert!(extra.x > games.x && (extra.y - games.y).abs() < 1.0);
        s.view = View::Extra;
        frames(&mut s, &mut p, (1920.0, 1080.0), 1.0, 2);
        assert!(s.rect_of(Target::Extra(Tap::Refresh)).is_some());
        assert!(s.rect_of(Target::Extra(Tap::Tab(0))).is_some(), "the kinds' tabs");
    }

    #[test]
    fn with_no_network_and_nothing_kept_it_says_so_and_offers_to_try_again() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Extra;
        let mut p = painter();
        frames(&mut s, &mut p, (1366.0, 768.0), 1.0, 1);
        assert!(s.extra.error.is_some() && s.extra.list.is_empty() && !s.extra.loading);
        frames(&mut s, &mut p, (1366.0, 768.0), 1.0, 1);
        let again = s.hits.iter().filter(|h| h.target == Target::Extra(Tap::Refresh)).count();
        assert_eq!(again, 2, "the round button and Try again");
    }

    #[test]
    fn every_card_fits_its_screen_and_a_thumb_can_hit_its_button() {
        for (w, h, scale) in [(1920.0, 1080.0, 1.0), (1366.0, 768.0, 1.0), (2316.0, 1080.0, 2.6), (1600.0, 720.0, 2.0)]
        {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Extra;
            listed(&mut s);
            s.extra.tab = Kind::Skin;
            let mut p = painter();
            let scale = crate::page_device(&s, scale * 0.45, 0.9 / 0.45, (w as u32, h as u32)).max(scale.min(1.0));
            frames(&mut s, &mut p, (w, h), scale, 3);
            let (vw, _) = (w / scale, h / scale);
            let cards: Vec<Rect> =
                s.hits.iter().filter(|h| matches!(h.target, Target::Extra(Tap::Card(_)))).map(|h| h.rect).collect();
            assert_eq!(cards.len(), s.extra.shown().len(), "{w}x{h}");
            for c in &cards {
                assert!(c.x >= 0.0 && c.x + c.w <= vw + 0.5, "{w}x{h}: {c:?}");
            }
            for b in s.hits.iter().filter(|h| matches!(h.target, Target::Extra(Tap::Act(_)))) {
                assert!(b.rect.h >= 44.0 && b.rect.w >= 44.0, "{w}x{h}: {:?}", b.rect);
            }
        }
    }

    #[test]
    fn cards_come_in_one_after_another_and_settle() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Extra;
        listed(&mut s);
        s.extra.tab = Kind::Skin;
        s.extra.springs.step = Some(1.0 / 60.0);
        let mut p = painter();
        frames(&mut s, &mut p, (1920.0, 1080.0), 1.0, 3);
        let first: Vec<f32> =
            s.hits.iter().filter(|h| matches!(h.target, Target::Extra(Tap::Card(_)))).map(|h| h.rect.y).collect();
        assert!(first.len() >= 2 && first[0] < first[1], "the later card is lower while it comes in: {first:?}");
        frames(&mut s, &mut p, (1920.0, 1080.0), 1.0, 120);
        assert!(!s.extra.moving(), "the cards came to rest");
        let rest: Vec<f32> =
            s.hits.iter().filter(|h| matches!(h.target, Target::Extra(Tap::Card(_)))).map(|h| h.rect.y).collect();
        assert!((rest[0] - rest[1]).abs() < 0.5, "settled into a row: {rest:?}");
    }

    #[test]
    fn a_flung_list_and_a_preview_coming_in_ask_for_every_refresh_until_they_rest() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Extra;
        listed(&mut s);
        s.extra.tab = Kind::Skin;
        s.extra.springs.step = Some(1.0 / 120.0);
        let mut p = painter();
        let room = (1961.0, 914.0);
        frames(&mut s, &mut p, room, 1.0, 240);
        assert!(!s.extra.moving() && !s.animating(), "the settled tab rests");
        s.extra.tab = Kind::Mod;
        frames(&mut s, &mut p, room, 1.0, 240);
        s.extra.scroll.fling(2400.0);
        let mut last = s.extra.scroll.at;
        let (mut steps, mut far) = (0, 0.0_f32);
        while s.extra.moving() {
            assert!(s.animating(), "a gliding list wants the next refresh");
            assert!(s.frame_gap() < std::time::Duration::from_millis(10), "{:?}", s.frame_gap());
            frames(&mut s, &mut p, room, 1.0, 1);
            let moved = (s.extra.scroll.at - last).abs();
            assert!(moved < 40.0, "no step bigger than a refresh's worth: {moved}");
            last = s.extra.scroll.at;
            far = far.max(last.abs());
            steps += 1;
            assert!(steps < 600, "the glide comes to rest");
        }
        assert!(steps > 30 && far > 20.0, "it glided over many refreshes: {steps}, {far} far");
        let clock = s.extra.springs.clock;
        let came = s.extra.pictures.values_mut().find_map(|p| match p {
            Pic::Ready(_, _, at) => Some(at),
            _ => None,
        });
        *came.expect("a preview") = clock;
        assert!(s.animating(), "a preview that just came fades in on every refresh");
        frames(&mut s, &mut p, room, 1.0, 60);
        assert!(!s.animating(), "and then the tab goes idle");
    }

    #[test]
    fn a_tab_counts_only_what_it_has_and_an_empty_one_says_so() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Extra;
        listed(&mut s);
        let packs = s.extra.list.iter().filter(|i| i.kind() == Kind::Pack).count();
        assert_eq!(
            tab_label(&s.extra, Kind::Pack),
            if packs == 0 { "Sample packs".into() } else { format!("Sample packs {packs}") }
        );
        assert_eq!(
            tab_label(&s.extra, Kind::Skin),
            format!("Skins {}", s.extra.list.iter().filter(|i| i.kind() == Kind::Skin).count())
        );
        s.extra.tab = Kind::Pack;
        let mut p = painter();
        frames(&mut s, &mut p, (1920.0, 1080.0), 1.0, 2);
        let cards = s.hits.iter().filter(|h| matches!(h.target, Target::Extra(Tap::Card(_)))).count();
        assert_eq!(cards, packs);
    }

    #[test]
    fn a_summary_ends_above_the_button_row() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Extra;
        listed(&mut s);
        s.extra.list.iter_mut().for_each(|i| i.summary = "word ".repeat(80));
        s.extra.tab = Kind::Skin;
        s.extra.springs.step = Some(1.0);
        let mut p = painter();
        for (w, scale) in [(1920.0, 1.0), (1366.0, 1.0), (2316.0, 2.6)] {
            frames(&mut s, &mut p, (w, 1080.0), scale, 3);
            for c in s.hits.iter().filter(|h| matches!(h.target, Target::Extra(Tap::Card(_)))) {
                assert!(c.rect.y + 148.0 + 74.0 + 2.0 * 18.0 + 4.0 <= c.rect.y + c.rect.h - 58.0, "{w}: {:?}", c.rect);
            }
        }
    }

    #[test]
    fn with_reduce_motion_the_cards_are_in_place_at_once() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.settings.set(crate::settings::Opt::Calm, 1);
        s.view = View::Extra;
        listed(&mut s);
        s.extra.tab = Kind::Skin;
        let mut p = painter();
        frames(&mut s, &mut p, (1920.0, 1080.0), 1.0, 1);
        let ys: Vec<f32> =
            s.hits.iter().filter(|h| matches!(h.target, Target::Extra(Tap::Card(_)))).map(|h| h.rect.y).collect();
        assert!(ys.len() >= 2 && (ys[0] - ys[1]).abs() < 0.5);
    }

    #[test]
    fn the_keys_move_between_cards_and_tabs() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Extra;
        listed(&mut s);
        let mut p = painter();
        frames(&mut s, &mut p, (1920.0, 1080.0), 1.0, 1);
        let none = crate::state::Mods::default();
        s.key(crate::state::Key::Tab, none);
        assert_eq!(s.extra.tab, Kind::Skin);
        s.key(crate::state::Key::Right, none);
        let first = s.extra.focus.expect("a card is chosen");
        s.key(crate::state::Key::Right, none);
        assert_ne!(s.extra.focus, Some(first));
        s.key(crate::state::Key::Left, none);
        assert_eq!(s.extra.focus, Some(first));
        s.key(crate::state::Key::Enter, none);
        assert_eq!(s.extra.list[first].kind(), Kind::Skin);
        assert!(crate::skin::Part::BOTH.iter().any(|&part| s.skins.worn(part).id == s.extra.list[first].id));
    }

    #[test]
    fn a_built_in_skin_is_worn_from_its_card() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Extra;
        listed(&mut s);
        let n = s.extra.list.iter().position(|i| i.id == "oled").expect("True OLED is listed");
        s.extra_tap(Tap::Act(n as u16));
        assert_eq!(s.skins.worn(crate::skin::Part::Dj).id, "oled");
    }

    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_the_extra_tab() {
        let dir = std::env::var_os("DJSUGAR_SHOTS").map_or_else(|| std::path::PathBuf::from("shots/extra"), Into::into);
        std::fs::create_dir_all(&dir).unwrap();
        let cases = [
            ("desktop-mods", 1920.0, 1080.0, 1.0, Kind::Mod, 0),
            ("desktop-skins", 1920.0, 1080.0, 1.0, Kind::Skin, 0),
            ("laptop-skins", 1366.0, 768.0, 1.0, Kind::Skin, 0),
            ("laptop-packs-empty", 1366.0, 768.0, 1.0, Kind::Pack, 0),
            ("phone-skins", 2316.0, 1080.0, 2.6, Kind::Skin, 0),
            ("phone-mods", 2316.0, 1080.0, 2.6, Kind::Mod, 0),
            ("small-phone-skins", 1600.0, 720.0, 2.0, Kind::Skin, 0),
            ("desktop-loading", 1920.0, 1080.0, 1.0, Kind::Mod, 1),
            ("phone-loading", 2316.0, 1080.0, 2.6, Kind::Mod, 1),
            ("laptop-error", 1366.0, 768.0, 1.0, Kind::Mod, 2),
            ("desktop-installing", 1920.0, 1080.0, 1.0, Kind::Mod, 3),
            ("phone-offline", 2316.0, 1080.0, 2.6, Kind::Skin, 4),
        ];
        for (name, w, h, device, tab, how) in cases {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Extra;
            s.extra.asked = true;
            match how {
                1 => s.extra.loading = true,
                2 => s.extra.error = Some("the site could not be reached: no network".into()),
                _ => listed(&mut s),
            }
            if how == 3 {
                s.extra.jobs.push(Job { id: "ccmixter".into(), got: Arc::new(AtomicU64::new(600)), total: 1000 });
                s.extra.say("Removed Sugar Donut", Some(Item::default()));
            }
            if how == 4 {
                s.extra.offline = Some("The site could not be reached.".into());
            }
            s.extra.tab = tab;
            let scale = if device > 1.0 {
                crate::page_device(&s, device * 0.45, 0.9 / 0.45, (w as u32, h as u32))
            } else {
                1.0
            };
            let mut p = painter();
            let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
            s.extra.springs.step = Some(0.05);
            frames(&mut s, &mut p, (w, h), scale, 40);
            let ground = p.ground();
            r.render(&mut p, ground);
            r.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for b in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[b[2], b[1], b[0]]);
                    }
                }
                std::fs::write(dir.join(format!("{name}.ppm")), out).unwrap();
            });
        }
    }
}
