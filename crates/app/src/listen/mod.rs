//! Listen: the app as a music player, on the same decks and Automix the DJ uses underneath. Pages of covers,
//! the library, songs found online and the lists lie under a bar of glass; the song playing is a strip above it
//! that opens into a page coloured by its cover. On its side, the song playing stays on the left.

mod glass;
mod motion;
mod now;
mod pages;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use crate::library::{Entry, Source};
use crate::state::{Art, LISTEN_HOME, LISTEN_LIBRARY, LISTEN_LISTS, LISTEN_ONLINE, State, Target, View};
use crate::sugar::fade;
use glass::{Mark, NIGHT, Palette, SOFT, TEXT, WHITE, mark, mix};
use motion::{BOUNCE, GLIDE, SNAP, Scroll, Springs, key};
pub use pages::LIKED;

/// The glass bar of pages at the foot.
const NAV: f32 = 58.0;
/// The strip of the song playing, above it.
const MINI: f32 = 60.0;
/// The room between the bars, and under the lower one.
const GAP: f32 = 8.0;
/// A marks' ink on a light button.
const INK: u32 = sugar_ui::rgb(0x111114);

/// How songs come round again.
pub const REPEAT_ALL: u8 = 0;
pub const REPEAT_ONE: u8 = 1;
pub const REPEAT_OFF: u8 = 2;
/// The minutes a sleep timer can be set to.
pub const SLEEP: [u64; 3] = [15, 30, 60];

/// What a spring moves: half of its key.
const K_SHEET: u32 = 1;
const K_QUEUE: u32 = 2;
const K_NAV: u32 = 3;
const K_PAGE: u32 = 4;
const K_PRESS: u32 = 5;
const K_TILE: u32 = 6;
const K_CARD: u32 = 7;
const K_BAR: u32 = 8;
const K_ART: u32 = 9;
const K_HEART: u32 = 10;
const K_PALETTE: u32 = 11;
const K_ROW: u32 = 12;

/// The lists that move under a finger: the home page, and what plays next.
pub const SCROLL_HOME: usize = 0;
pub const SCROLL_QUEUE: usize = 1;

/// What the player keeps between frames.
#[derive(Debug)]
pub struct Player {
    springs: Springs,
    pub scroll: [Scroll; 2],
    /// Where each of those lists was last drawn, for the wheel.
    pub areas: [Rect; 2],
    /// The song playing has its page open over the rest.
    pub open: bool,
    /// What plays next is open.
    pub queue: bool,
    /// How far a finger has pulled the open page down.
    pub pull: f32,
    /// Songs come in a shuffled order: where in the list shown it starts, and its stride through it.
    pub shuffle: Option<(usize, usize)>,
    pub repeat: u8,
    /// When the music stops by itself, and which of [`SLEEP`] that was.
    pub sleep: Option<(Instant, usize)>,
    /// The cover the colours were taken from; those colours, the ones they are leaving, and the ones shown.
    palette: (u64, [Palette; 3]),
    covers: Covers,
    /// The artists with the most songs, each by one of its songs and their number, for the library as counted.
    artists: (usize, Vec<(u32, u32)>),
    bounds: Rect,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            springs: Springs::default(),
            scroll: [Scroll::default(); 2],
            areas: [Rect::default(); 2],
            open: false,
            queue: false,
            pull: 0.0,
            shuffle: None,
            repeat: REPEAT_ALL,
            sleep: None,
            palette: (u64::MAX, [Palette::default(); 3]),
            covers: Covers::default(),
            artists: (usize::MAX, Vec::new()),
            bounds: Rect::default(),
        }
    }
}

impl Player {
    /// Whether something of the player's is still on its way, or a cover is being fetched.
    pub fn moving(&self) -> bool {
        self.springs.moving() || self.scroll.iter().any(Scroll::moving) || self.covers.waiting > 0
    }

    /// The fingers are off: lists keep their speed, and the open page falls shut if pulled far enough.
    pub fn release(&mut self) {
        for l in &mut self.scroll {
            l.release();
        }
        if std::mem::take(&mut self.pull) > 110.0 {
            self.open = false;
            self.queue = false;
        }
    }

    /// A stride through `len` songs that reaches each of them once, different each time it is asked for.
    pub fn stride(len: usize) -> usize {
        fn gcd(a: usize, b: usize) -> usize {
            if b == 0 { a } else { gcd(b, a % b) }
        }
        if len < 3 {
            return 1;
        }
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos());
        let mut step = 2 + (seed % (len as u128 - 2)) as usize;
        while gcd(step, len) != 1 {
            step = if step + 1 >= len { 1 } else { step + 1 };
        }
        step
    }
}

/// The way to the thread that fetches covers, and the way back.
type Lines = (Sender<Arc<Path>>, Receiver<(Arc<Path>, Option<Art>)>);

/// The covers of songs not on a deck, fetched off the frame's thread and kept small.
#[derive(Debug, Default)]
struct Covers {
    known: HashMap<Arc<Path>, Option<Art>>,
    lines: Option<Lines>,
    waiting: usize,
}

impl Covers {
    /// The most covers kept: more than a screen shows, fewer than the painter holds.
    const KEPT: usize = 48;
    const SIDE: usize = 128;

    fn take_in(&mut self) {
        let Some((_, got)) = &self.lines else { return };
        while let Ok((path, art)) = got.try_recv() {
            self.waiting = self.waiting.saturating_sub(1);
            self.known.insert(path, art);
        }
    }

    /// The song's cover, once fetched; asked for the first time it is wanted.
    fn of(&mut self, e: &Entry) -> Option<&Art> {
        let Source::File(path) = &e.source else { return None };
        if !self.known.contains_key(path) {
            if self.known.len() >= Self::KEPT && self.waiting == 0 {
                self.known.clear();
            }
            let (ask, _) = self.lines.get_or_insert_with(|| {
                let (ask, asked) = channel::<Arc<Path>>();
                let (give, got) = channel();
                std::thread::spawn(move || {
                    for path in asked {
                        let art = djsugar_engine::cover::find_sized(&path, "", 2 * Self::SIDE as u32)
                            .and_then(|c| Art::square(&path.to_string_lossy(), &c, Self::SIDE));
                        if give.send((path, art)).is_err() {
                            break;
                        }
                    }
                });
                (ask, got)
            });
            if ask.send(path.clone()).is_ok() {
                self.waiting += 1;
            }
            self.known.insert(path.clone(), None);
        }
        self.known.get(path).and_then(Option::as_ref)
    }
}

/// The player in `r`, under the app's own bar.
pub fn listen(p: &mut Painter, s: &mut State, r: Rect) {
    s.listen.springs.begin();
    s.listen.covers.take_in();
    s.listen.bounds = r;
    let dt = s.listen.springs.dt;
    for l in &mut s.listen.scroll {
        l.step(dt);
    }
    let live = s.listen_live();
    let pal = palette(s, live);
    if r.w > r.h * 1.05 {
        // On its side: the song playing on the left, the pages on the right.
        let left = (r.w * 0.42).clamp(300.0, r.h * 1.1).min(r.w - 280.0).max(r.w * 0.38);
        let right = Rect::new(r.x + left, r.y, r.w - left, r.h);
        pages(p, s, right, live, pal, false);
        let k = s.listen.springs.unit(key(K_QUEUE, 0), if s.listen.queue { 1.0 } else { 0.0 }, GLIDE);
        if k > 0.001 {
            p.layer();
            now::queue(p, s, right, live, pal, k);
        }
        p.layer();
        now::playing(p, s, Rect::new(r.x, r.y, left, r.h), live, pal, false);
        return;
    }
    let k = s.listen.springs.unit(key(K_SHEET, 0), if s.listen.open { 1.0 } else { 0.0 }, GLIDE);
    if k < 0.999 {
        pages(p, s, r, live, pal, true);
    }
    if k > 0.001 {
        p.layer();
        let down = (1.0 - k) * r.h + s.listen.pull.max(0.0);
        now::playing(p, s, Rect::new(r.x, r.y + down, r.w, r.h), live, pal, true);
        let q = s.listen.springs.unit(key(K_QUEUE, 0), if s.listen.queue { 1.0 } else { 0.0 }, GLIDE);
        if q > 0.001 {
            p.layer();
            now::queue(p, s, r, live, pal, q);
        }
    }
}

/// The colours of the song on `live`, each song's giving way to the next's.
fn palette(s: &mut State, live: Option<usize>) -> Palette {
    let (of, fresh) = match live.and_then(|d| s.decks[d].loaded.as_ref()) {
        Some(l) => match &l.art {
            Some(a) if a.key == s.listen.palette.0 => (a.key, None),
            Some(a) => (a.key, Some(Palette::from_pixels(&a.rgba, a.side))),
            None => {
                // A cover's key is odd; a colour's stands in as an even one.
                let c = glass::named(&l.entry.title);
                (u64::from(c) << 1, Some(Palette::tinted(c)))
            }
        },
        None => (0, Some(Palette::default())),
    };
    if of != s.listen.palette.0
        && let Some(fresh) = fresh
    {
        let [_, _, shown] = s.listen.palette.1;
        s.listen.palette = (of, [fresh, shown, shown]);
    }
    let k = s.listen.springs.from(key(K_PALETTE, of as u32), 0.0, 1.0, GLIDE, 0.001);
    let [to, from, shown] = &mut s.listen.palette.1;
    *shown = from.toward(*to, k);
    *shown
}

/// The page's colour at `y`: the cover's, deep, sinking into the dark by the foot of `full`.
fn page_colour(full: Rect, y: f32, pal: Palette) -> u32 {
    mix(mix(pal.deep, NIGHT, 0.3), NIGHT, ((y - full.y) / (full.h * 0.7).max(1.0)).clamp(0.0, 1.0))
}

/// The page's own colours over `part` of it: what a page starts from, and what covers rows gone under a head.
fn backdrop(p: &mut Painter, full: Rect, part: Rect, pal: Palette) {
    let (top, foot) = (page_colour(full, part.y, pal), page_colour(full, part.y + part.h, pal));
    p.gradient(part.x, part.y, part.w, part.h, 0.0, top, foot, 0.0, 0);
}

/// The pages behind the bar at the foot, the song playing in a strip above it when `strip`.
fn pages(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette, strip: bool) {
    backdrop(p, r, r, pal);
    let foot = NAV + GAP * 2.0 + if strip { MINI + GAP } else { 0.0 };
    let tab = match s.listen_tab {
        t @ (LISTEN_LIBRARY | LISTEN_ONLINE | LISTEN_LISTS) => t,
        _ => LISTEN_HOME,
    };
    // A page arrives from a little below where it rests.
    let rise = (1.0 - s.listen.springs.from(key(K_PAGE, u32::from(tab)), 0.0, 1.0, GLIDE, 0.001)) * 18.0;
    match tab {
        LISTEN_LIBRARY => pages::library(p, s, r, foot, pal),
        LISTEN_HOME => pages::home(p, s, r, foot, rise),
        _ => {
            let head = 54.0;
            let title = if tab == LISTEN_ONLINE { "Online" } else { "Lists" };
            p.text(r.x + 18.0, r.y + 36.0 + rise, Style::new(26.0, Weight::Bold, TEXT), title);
            let body = Rect::new(r.x, r.y + head, r.w, r.h - head - foot);
            if tab == LISTEN_ONLINE {
                crate::sugar::hub(p, s, body);
            } else {
                crate::sugar::sidebar(p, s, body, false);
            }
        }
    }
    p.layer();
    // The page sinks into the dark behind the bars.
    p.gradient(r.x, r.y + r.h - foot - 26.0, r.w, foot + 26.0, 0.0, fade(NIGHT, 0), fade(NIGHT, 0xf4), 0.0, 0);
    let width = (r.w - 24.0).min(460.0);
    let x = r.x + (r.w - width) * 0.5;
    let nav = Rect::new(x, r.y + r.h - GAP - NAV, width, NAV);
    if strip {
        mini(p, s, Rect::new(x, nav.y - GAP - MINI, width, MINI), live, pal);
    }
    bar(p, s, nav, tab, pal);
}

/// The bar of pages: glass, the open page under a drop of light that slides to wherever it is sent.
fn bar(p: &mut Painter, s: &mut State, r: Rect, tab: u8, pal: Palette) {
    const PAGES: [(&str, Mark, u8); 4] = [
        ("Home", Mark::Home, LISTEN_HOME),
        ("Library", Mark::Library, LISTEN_LIBRARY),
        ("Online", Mark::Wave, LISTEN_ONLINE),
        ("Lists", Mark::Queue, LISTEN_LISTS),
    ];
    glass::pane(p, r, r.h * 0.5, pal.deep, 1.0);
    let w = (r.w - 12.0) / PAGES.len() as f32;
    let at = PAGES.iter().position(|pg| pg.2 == tab).unwrap_or(0);
    let x = s.listen.springs.px(key(K_NAV, 0), r.x + 6.0 + at as f32 * w, BOUNCE);
    // The drop stretches while it travels and settles round.
    let stretch = ((x - (r.x + 6.0 + at as f32 * w)).abs() / w).min(1.0) * 10.0;
    let drop = Rect::new(x - stretch * 0.5, r.y + 6.0 + stretch * 0.3, w + stretch, r.h - 12.0 - stretch * 0.6);
    p.gradient(
        drop.x,
        drop.y,
        drop.w,
        drop.h,
        drop.h * 0.5,
        fade(pal.lit, 0x46),
        fade(pal.glow, 0x26),
        1.0,
        fade(WHITE, 0x30),
    );
    for (n, (label, m, t)) in PAGES.into_iter().enumerate() {
        let b = Rect::new(r.x + 6.0 + n as f32 * w, r.y, w, r.h);
        let on = t == tab;
        let k = press(s, key(K_PRESS, 100 + n as u32), Target::ListenTab(t));
        let ink = if on { mix(pal.lit, WHITE, 0.5) } else { SOFT };
        mark(p, m, (b.x + b.w * 0.5, b.y + 21.0), 9.0 * k, ink);
        let st = Style::new(10.5, if on { Weight::Bold } else { Weight::Semibold }, ink);
        crate::theme::centred(p, Rect::new(b.x, b.y + 34.0, b.w, 16.0), st, label);
        touch(s, b, Target::ListenTab(t));
    }
}

/// The song playing in a strip of glass: its cover, its names, play and the next. Touched, its page opens.
fn mini(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette) {
    let k = press(s, key(K_PRESS, 1), Target::ListenOpen);
    let r = glass::scaled(r, 0.97 + 0.03 * k);
    glass::pane(p, r, 18.0, pal.glow, 1.0);
    touch(s, r, Target::ListenOpen);
    let c = Rect::new(r.x + 8.0, r.y + 8.0, r.h - 16.0, r.h - 16.0);
    let loaded = live.and_then(|d| s.decks[d].loaded.as_ref().map(|l| (d, l)));
    let (title, artist, gone) = match loaded {
        Some((d, l)) => {
            let total = l.track.frames.len() as f64;
            let gone = if total > 0.0 { (s.telemetry.decks[d].position / total).clamp(0.0, 1.0) } else { 0.0 };
            (l.entry.title.to_string(), l.entry.artist.to_string(), gone as f32)
        }
        None => ("Nothing playing".into(), "Pick a song to start".into(), 0.0),
    };
    match loaded.and_then(|(_, l)| l.art.as_ref()) {
        Some(a) => a.draw(p, c, 10.0),
        None => blank(p, c, 10.0, &title),
    }
    let tx = c.x + c.w + 12.0;
    let tw = r.x + r.w - tx - 100.0;
    p.text_in(tx, r.y + r.h * 0.5 - 3.0, tw, Style::new(14.0, Weight::Bold, TEXT), &title);
    p.text_in(tx, r.y + r.h * 0.5 + 14.0, tw, Style::new(12.0, Weight::Regular, SOFT), &artist);
    // How far the song is, along the strip's foot.
    let line = Rect::new(r.x + 18.0, r.y + r.h - 3.5, r.w - 36.0, 2.0);
    p.rect(line.x, line.y, line.w, line.h, 1.0, fade(WHITE, 0x22));
    p.rect(line.x, line.y, line.w * gone, line.h, 1.0, pal.lit);
    let cy = r.y + r.h * 0.5 - 1.0;
    let on = live.is_some_and(|d| s.telemetry.decks[d].playing);
    let play = (r.x + r.w - 74.0, cy);
    round(p, s, play, 20.0, 0x24, key(K_PRESS, 2), Target::ListenToggle);
    mark(p, if on { Mark::Pause } else { Mark::Play }, (play.0 + if on { 0.0 } else { 1.0 }, cy), 8.0, TEXT);
    let next = (r.x + r.w - 30.0, cy);
    round(p, s, next, 20.0, 0, key(K_PRESS, 3), Target::ListenNext);
    mark(p, Mark::Next, next, 8.0, TEXT);
}

/// A place to touch, unless it is off the player: a page on its way in is not yet under a finger.
fn touch(s: &mut State, r: Rect, t: Target) {
    let b = s.listen.bounds;
    if r.x >= b.x - 0.5 && r.y >= b.y - 0.5 && r.x + r.w <= b.x + b.w + 0.5 && r.y + r.h <= b.y + b.h + 0.5 {
        crate::sugar::hit(s, r, t);
    }
}

/// How much of its size a thing under a finger keeps: it gives when pressed and springs back.
fn press(s: &mut State, k: u64, t: Target) -> f32 {
    let to = if s.pressed(t) { 0.9 } else { 1.0 };
    s.listen.springs.from(k, 1.0, to, SNAP, 0.001)
}

/// A round button of thin glass, `strength` of it there when not pressed, giving under a finger.
fn round(p: &mut Painter, s: &mut State, (cx, cy): (f32, f32), rad: f32, strength: u32, k: u64, t: Target) -> f32 {
    let size = press(s, k, t);
    let strength = if s.pressed(t) { strength + 0x1c } else { strength };
    let rr = rad * size;
    if strength > 0 {
        glass::film(p, Rect::new(cx - rr, cy - rr, rr * 2.0, rr * 2.0), rr, strength, 1.0);
    }
    touch(s, Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), t);
    size
}

/// A song with no cover: a colour of its own, and a note.
fn blank(p: &mut Painter, r: Rect, radius: f32, name: &str) {
    let c = glass::named(name);
    p.gradient(r.x, r.y, r.w, r.h, radius, mix(c, WHITE, 0.15), mix(c, NIGHT, 0.6), 1.0, fade(WHITE, 0x1c));
    mark(p, Mark::Note, (r.x + r.w * 0.5, r.y + r.h * 0.5), r.w.min(r.h) * 0.2, fade(WHITE, 0xa0));
}

/// The cover of the library's song `i`, or its stand-in until there is one.
fn cover(p: &mut Painter, s: &mut State, i: u32, r: Rect, radius: f32) {
    let Some(e) = s.entries.get(i as usize) else { return };
    match s.listen.covers.of(e) {
        Some(a) => a.draw(p, r, radius),
        None => blank(p, r, radius, &e.title),
    }
}

/// Whether the player is shown, so the phone may be turned upright.
pub fn shown(s: &State) -> bool {
    s.view == View::Lib && !s.mini
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stride_reaches_every_song() {
        for len in [1usize, 2, 3, 10, 12, 97, 360] {
            let step = Player::stride(len);
            let mut seen = vec![false; len];
            for n in 0..len {
                seen[n * step % len] = true;
            }
            assert!(seen.iter().all(|&b| b), "{len} by {step}");
        }
    }
}
