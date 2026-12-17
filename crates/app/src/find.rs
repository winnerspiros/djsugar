//! The DJ view's search: the words in the top bar asked of the library and every streaming service, their best
//! match, songs, artists and albums shown in a small glass box under the bar. An artist or album opens in the box
//! over the results and the back arrow returns; the box retracts when touched outside and keeps all it showed.

use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_net::Hit;
use sugar_ui::{Painter, Style, Weight, rgb};

use crate::hub::Service;
use crate::listen::browse::{FOUND, PAGE};
use crate::listen::glass;
use crate::listen::motion::{GLIDE, SETTLE, Scroll, Spring};
use crate::listen::online::Online;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use crate::theme;

/// How long typing rests before the words are asked for: each key sooner only moves the wait on.
const REST: Duration = Duration::from_millis(350);
/// The least height the box is dragged to, and the height it opens at: a few rows, so the decks stay in sight.
pub const LEAST: f32 = 120.0;
pub const SMALL: f32 = 176.0;
/// Room kept between the box and the foot of the window.
const MARGIN: f32 = 12.0;
const HEAD: f32 = 38.0;
const FOOT: f32 = 26.0;
const ROW: f32 = 44.0;
const TITLE: f32 = 24.0;
/// How many of the library, the artists and the albums the results list before the songs.
const FEW: usize = 4;

/// A line of the box: a section's name or something to open or play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Head(&'static str),
    /// The library's track, by its place in the collection.
    Track(u32),
    /// A song found online, or on the open page, by its place there.
    Song(usize),
    Artist(usize),
    Album(usize),
}

impl Item {
    fn playable(self) -> bool {
        matches!(self, Self::Track(_) | Self::Song(_))
    }
}

/// The box's size as the DJ left it, kept across runs: its height, or most of the window when grown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub height: f32,
    pub tall: bool,
}

impl Default for Size {
    fn default() -> Self {
        Self { height: SMALL, tall: false }
    }
}

impl Size {
    /// The height shown with `room` under the bar.
    pub fn shown(self, room: f32) -> f32 {
        let room = room.max(LEAST);
        if self.tall { room } else { self.height.clamp(LEAST, room) }
    }

    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    /// As written to the store, and read back; anything unreadable is the default.
    pub fn written(self) -> String {
        format!("{:.0} {}", self.height, u8::from(self.tall))
    }

    pub fn read(text: &str) -> Self {
        let mut parts = text.split_whitespace();
        let height = parts.next().and_then(|h| h.parse::<f32>().ok()).filter(|h| h.is_finite() && *h >= LEAST);
        let tall = parts.next() == Some("1");
        height.map_or_else(Self::default, |height| Self { height, tall })
    }
}

/// The best match for `words`: an artist of that very name, a library track whose title begins with them, an
/// online song of that very title, else whatever came first of the library, the artists and the songs.
pub fn best(words: &str, local: Option<(u32, &str)>, artists: &[&str], songs: &[&str]) -> Option<Item> {
    let w = words.trim().to_lowercase();
    if w.is_empty() {
        return None;
    }
    if let Some(n) = artists.iter().position(|a| a.to_lowercase() == w) {
        return Some(Item::Artist(n));
    }
    if let Some((i, _)) = local.filter(|l| l.1.to_lowercase().starts_with(&w)) {
        return Some(Item::Track(i));
    }
    if let Some(n) = songs.iter().position(|s| s.to_lowercase() == w) {
        return Some(Item::Song(n));
    }
    local
        .map(|l| Item::Track(l.0))
        .or_else(|| (!artists.is_empty()).then_some(Item::Artist(0)))
        .or_else(|| (!songs.is_empty()).then_some(Item::Song(0)))
}

pub struct Find {
    pub online: Online,
    typed: Option<Instant>,
    /// Shown or retracted: retracted it keeps its words, results, place and pages.
    pub open: bool,
    pub size: Size,
    pub scroll: Scroll,
    /// The lines as last laid out: their top in the list, height and what they are.
    rows: Vec<(f32, f32, Item)>,
    /// The search field it hangs from, and the list's place on screen, as last drawn.
    pub field: Rect,
    pub list: Rect,
    /// The height there is for it under the bar.
    pub room: f32,
    /// The list was pulled down to refresh it.
    pub pulled: bool,
    /// The line a controller's browse knob is on.
    pub pick: Option<usize>,
    /// A finger has the edge: the height follows it, not a spring.
    pub resizing: bool,
    /// The library's tracks for the words, and the words and collection size they were found for.
    local: (String, usize, Vec<u32>),
    shown: Spring,
    height: Spring,
    /// The height the box is on its way to.
    target: f32,
    /// A page arriving: 1 from the right, -1 from the left, 0 at rest.
    slide: Spring,
    last: Instant,
}

impl Default for Find {
    fn default() -> Self {
        Self {
            online: Online::default(),
            typed: None,
            open: false,
            size: crate::store::load_find_size().map_or_else(Size::default, |t| Size::read(&t)),
            scroll: Scroll::default(),
            rows: Vec::new(),
            field: Rect::default(),
            list: Rect::default(),
            room: 0.0,
            pulled: false,
            pick: None,
            resizing: false,
            local: Default::default(),
            shown: Spring::default(),
            height: Spring::default(),
            target: SMALL,
            slide: Spring::default(),
            last: Instant::now(),
        }
    }
}

impl Find {
    /// The words changed: the box opens and the asking waits for typing to rest.
    pub fn typed(&mut self, now: Instant) {
        self.typed = Some(now);
        self.open = true;
    }

    /// Whether typing has rested long enough for `words` to be asked for, once.
    pub fn due(&mut self, now: Instant, words: &str) -> bool {
        let rested = self.typed.is_some_and(|t| now.duration_since(t) >= REST);
        if rested {
            self.typed = None;
        }
        rested && words.trim().chars().count() >= 2
    }

    /// Whether frames are wanted: words waiting, answers or pictures on their way, or the box moving.
    pub fn busy(&self) -> bool {
        self.typed.is_some() || (self.shown.at > 0.0 && self.online.waiting()) || self.moving()
    }

    /// Whether the box itself moves: opening, closing, growing, a page sliding in or the list gliding. These
    /// want every frame the screen has, as a resting DJ view draws only a few a second.
    pub fn moving(&self) -> bool {
        let moving = |s: &Spring, to: f32| (s.at - to).abs() > 0.001;
        let to = if self.open { 1.0 } else { 0.0 };
        moving(&self.shown, to)
            || moving(&self.slide, 0.0)
            || self.scroll.moving()
            || self.resizing
            || (self.shown.at > 0.0 && (self.height.at - self.target).abs() > 0.5)
    }

    /// The shelf of [`Online`] the songs shown are on: the open page's, or the search's.
    pub fn shelf(&self) -> u8 {
        if self.online.page().is_some() { PAGE } else { FOUND }
    }

    /// The song `n` shown, and where it is to be got from.
    pub fn song(&self, n: usize) -> Option<(Hit, Service)> {
        let shelf = self.shelf();
        Some((self.online.songs(shelf).get(n)?.clone(), self.online.from(shelf, n)))
    }

    /// The line at `y` on screen, if it is one to act on.
    pub fn item_at(&self, y: f32) -> Option<Item> {
        let at = y - self.list.y + self.scroll.at;
        self.rows.iter().find(|r| at >= r.0 && at < r.0 + r.1).map(|r| r.2).filter(|i| !matches!(i, Item::Head(_)))
    }

    /// A page opened over what was shown: it slides in from the right, at its top.
    pub fn opened(&mut self) {
        self.scroll = Scroll::default();
        self.slide.at = 1.0;
        self.pick = None;
    }

    /// Back from the page shown to the one under it, where it was left; with none open the box retracts.
    pub fn back(&mut self) {
        if self.online.page().is_none() {
            self.open = false;
            return;
        }
        let at = self.online.back().unwrap_or_default();
        self.scroll = Scroll::default();
        self.scroll.at = at;
        self.slide.at = -1.0;
        self.pick = None;
    }

    /// The edge dragged by `dy` with `room` under the bar: the box takes the height under the finger.
    pub fn resize(&mut self, dy: f32, room: f32) {
        let from = if self.resizing { self.size.height } else { self.size.shown(room) };
        self.resizing = true;
        self.size = Size { height: (from + dy).clamp(LEAST, room.max(LEAST)), tall: false };
        self.height.at = self.size.height;
    }

    /// Grown to most of the window, or back to the height it had.
    pub fn grow(&mut self) {
        self.size.tall = !self.size.tall;
        self.keep();
    }

    /// Back to the size it opens at first.
    pub fn reset(&mut self) {
        self.size = Size::default();
        self.keep();
    }

    /// Keeps the size for the next run.
    pub fn keep(&self) {
        crate::store::save_find_size(&self.size.written());
    }

    /// Moves the controller's pick `by` lines among those that play.
    pub fn step_pick(&mut self, by: isize) {
        let playable: Vec<usize> = (0..self.rows.len()).filter(|&n| self.rows[n].2.playable()).collect();
        if playable.is_empty() {
            return;
        }
        let here = self.pick.and_then(|p| playable.iter().position(|&n| n == p));
        let at = match here {
            Some(n) => n.saturating_add_signed(by).min(playable.len() - 1),
            None => 0,
        };
        let n = playable[at];
        self.pick = Some(n);
        // Kept in sight.
        let (top, h) = (self.rows[n].0, self.rows[n].1);
        if top < self.scroll.at {
            self.scroll.nudge(top - self.scroll.at);
        } else if top + h > self.scroll.at + self.list.h {
            self.scroll.nudge(top + h - self.list.h - self.scroll.at);
        }
    }

    /// The line the controller's pick is on.
    pub fn picked(&self) -> Option<Item> {
        self.rows.get(self.pick?).map(|r| r.2)
    }

    /// Whether the box is in sight, even part way.
    pub fn seen(&self) -> bool {
        self.shown.at > 0.0
    }
}

/// Whether a touch on `t` is one of the search box's or its field's, which leave the box out.
pub fn owns(t: Target) -> bool {
    matches!(
        t,
        Target::FindBox
            | Target::FindList
            | Target::FindBack
            | Target::FindGrow
            | Target::FindEdge
            | Target::FindReset
            | Target::SearchFocus
            | Target::SearchClear
    )
}

/// The lines for what is open: an artist's or album's page, or the results for `words`.
fn lay(s: &mut State, words: &str) -> (Vec<Item>, bool) {
    let f = &s.find;
    if let Some(page) = f.online.page() {
        let mut items = Vec::new();
        if !page.top.is_empty() {
            items.push(Item::Head(if page.album.is_some() { "Tracks" } else { "Top songs" }));
            items.extend((0..page.top.len()).map(Item::Song));
        }
        if page.album.is_none() && !page.albums.is_empty() {
            items.push(Item::Head("Albums"));
            items.extend((0..page.albums.len()).map(Item::Album));
        }
        return (items, page.loading);
    }
    if s.find.local.0 != words || s.find.local.1 != s.entries.len() {
        s.find.local = (words.to_owned(), s.entries.len(), crate::listen::ranked(&s.entries, words));
    }
    let f = &s.find;
    let found = &f.online.found;
    let asked = found.words == words;
    let none: (&[_], &[_], &[_]) = (&[], &[], &[]);
    let (artists, albums, songs) = if asked { (&found.artists[..], &found.albums[..], &found.songs[..]) } else { none };
    let local: Vec<u32> = f.local.2.iter().copied().take(FEW + 1).collect();
    let first = local.first().and_then(|&i| Some((i, &*s.entries.get(i as usize)?.title)));
    let names: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
    let titles: Vec<&str> = songs.iter().map(|h| h.title.as_str()).collect();
    let top = best(words, first, &names, &titles);
    let mut items = Vec::new();
    if let Some(b) = top {
        items.extend([Item::Head("Best result"), b]);
    }
    let mut section = |name, all: &mut dyn Iterator<Item = Item>| {
        let rest: Vec<Item> = all.filter(|i| Some(*i) != top).take(FEW).collect();
        if !rest.is_empty() {
            items.push(Item::Head(name));
            items.extend(rest);
        }
    };
    section("In your library", &mut local.iter().map(|&i| Item::Track(i)));
    section("Artists", &mut (0..artists.len()).map(Item::Artist));
    section("Albums", &mut (0..albums.len()).map(Item::Album));
    let songs: Vec<Item> = (0..songs.len()).map(Item::Song).filter(|i| Some(*i) != top).collect();
    if !songs.is_empty() {
        items.push(Item::Head("Songs"));
        items.extend(songs);
    }
    (items, !asked || found.getting)
}

/// The box under the search field, while it is open or on its way in or out.
pub fn draw(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let words = s.query.trim().to_owned();
    let f = &mut s.find;
    let now = Instant::now();
    let dt = now.duration_since(f.last).as_secs_f32().min(0.05);
    f.last = now;
    let field = f.field;
    let open = f.open && !words.is_empty() && field.w > 0.0;
    f.shown.step(if open { 1.0 } else { 0.0 }, dt, GLIDE, 0.001);
    if f.shown.at <= 0.002 {
        f.shown.at = 0.0;
        f.height.at = 0.0;
        return;
    }
    f.online.poll();
    // Once the list is scrolled the songs in it keep their places; those still coming go below.
    if f.scroll.at > 0.0 {
        f.online.found.held = f.online.found.songs.len();
    }
    let top = field.y + field.h + 6.0;
    let room = h - top - MARGIN;
    f.room = room;
    f.target = f.size.shown(room);
    if !f.resizing {
        f.height.step(f.target, dt, SETTLE, 0.3);
    }
    f.slide.step(0.0, dt, GLIDE, 0.001);
    f.scroll.step(dt);
    let k = f.shown.at.clamp(0.0, 1.0);
    let bw = field.w.max(340.0).min(w - 16.0);
    let bx = field.x.min(w - 8.0 - bw).max(8.0);
    let full = f.height.at.max(HEAD + FOOT);
    let r = Rect::new(bx, top, bw, (full * k).max(HEAD * k));
    let slide = f.slide.at;
    p.layer();
    glass::pane(p, r, 14.0, theme::ACCENT, k);
    p.rect(r.x, r.y, r.w, r.h, 14.0, fade(rgb(0x101014), (0xb8 as f32 * k) as u32));
    hit(s, r, Target::FindBox);
    if r.h < HEAD + FOOT {
        return;
    }
    let alpha = |c: u32, a: f32| fade(c & 0x00ff_ffff, ((c >> 24) as f32 * a) as u32);
    // The head: back, and what is shown.
    let back = Rect::new(r.x + 4.0, r.y + 3.0, 34.0, 32.0);
    if s.pressed(Target::FindBack) {
        glass::film(p, back, 10.0, 0x20, k);
    }
    let (cx, cy) = (back.x + 15.0, back.y + 16.0);
    let ink = alpha(theme::TEXT, k);
    p.line((cx - 5.0, cy), (cx + 7.0, cy), 1.8, ink);
    p.line((cx - 5.0, cy), (cx, cy - 5.0), 1.8, ink);
    p.line((cx - 5.0, cy), (cx, cy + 5.0), 1.8, ink);
    hit(s, back, Target::FindBack);
    let title = match s.find.online.page() {
        Some(pg) => pg.album.as_ref().map_or_else(|| pg.who.name.clone(), |a| format!("{} - {}", pg.who.name, a.title)),
        None => format!("Everywhere for \"{words}\""),
    };
    p.text_in(r.x + 42.0, r.y + 24.0, r.w - 54.0, Style::new(12.5, Weight::Semibold, ink), &title);
    p.rect(r.x + 10.0, r.y + HEAD - 1.0, r.w - 20.0, 1.0, 0.0, alpha(fade(theme::TEXT, 0x18), k));
    // The list.
    let list = Rect::new(r.x, r.y + HEAD, r.w, r.h - HEAD - FOOT);
    s.find.list = list;
    let (items, asking) = lay(s, &words);
    let mut rows = Vec::with_capacity(items.len());
    let mut y = 0.0;
    for i in items {
        let rh = if matches!(i, Item::Head(_)) { TITLE } else { ROW };
        rows.push((y, rh, i));
        y += rh;
    }
    let searched = s.find.online.page().is_none() && s.find.online.found.any;
    let end = y + if asking || searched { ROW } else { 0.0 };
    s.find.scroll.max = (end - list.h).max(0.0);
    hit(s, list, Target::FindList);
    let (at, shift) = (s.find.scroll.at, slide * list.w * 0.35);
    let seen = 1.0 - slide.abs().min(1.0);
    for (n, &(ry, rh, item)) in rows.iter().enumerate() {
        let row = Rect::new(list.x + 6.0 + shift, list.y + ry - at, list.w - 12.0, rh);
        if row.y < list.y - 0.5 || row.y + row.h > list.y + list.h + 0.5 {
            continue;
        }
        line(p, s, row, item, k * seen, s.find.pick == Some(n));
    }
    let ly = list.y + y - at + 26.0;
    if (asking || searched) && ly > list.y && ly < list.y + list.h {
        let st = Style::new(11.5, Weight::Regular, alpha(theme::DIM, k));
        p.text_in(list.x + 16.0 + shift, ly, list.w - 32.0, st, &sources_line(&s.find.online.found, asking));
    } else if !asking && rows.is_empty() {
        p.text(list.x + 16.0, list.y + 26.0, Style::new(11.5, Weight::Regular, alpha(theme::DIM, k)), "Nothing found");
    }
    // The list goes on as far as any service has more, asked for as its end comes near.
    if s.find.online.page().is_none() && s.find.online.found.more() && end - at < list.h * 2.0 {
        s.find.online.more();
    }
    s.find.rows = rows;
    foot(p, s, r, k);
}

/// What the end of the search's list says of its sources: which answered, and which are awaited or gave nothing.
fn sources_line(found: &crate::listen::online::Found, asking: bool) -> String {
    let names = |v: &mut dyn Iterator<Item = Service>| v.map(Service::label).collect::<Vec<_>>().join(", ");
    let had = names(&mut found.answered.iter().copied());
    let silent = names(&mut found.silent());
    let had = if had.is_empty() { String::new() } else { format!("From {had}") };
    match (asking, silent.is_empty()) {
        (true, _) => {
            let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            let dots = ".".repeat(1 + (clock.as_millis() / 300 % 3) as usize);
            if had.is_empty() { format!("Looking{dots}") } else { format!("{had}; looking{dots}") }
        }
        (false, true) => had,
        (false, false) if had.is_empty() => format!("Nothing from {silent}"),
        (false, false) => format!("{had}; nothing from {silent}"),
    }
}

/// One line of the list: a section's name, or a picture with two lines of words.
fn line(p: &mut Painter, s: &mut State, r: Rect, item: Item, k: f32, picked: bool) {
    let alpha = |c: u32| fade(c & 0x00ff_ffff, ((c >> 24) as f32 * k) as u32);
    let (pic, title, under, round) = match item {
        Item::Head(name) => {
            p.text(r.x + 10.0, r.y + 17.0, Style::new(10.0, Weight::Bold, alpha(theme::DIM)), &name.to_uppercase());
            return;
        }
        Item::Track(i) => {
            let Some(e) = s.entries.get(i as usize) else { return };
            (None, e.title.to_string(), format!("Library - {}", e.artist), false)
        }
        Item::Song(n) => {
            let Some((h, sv)) = s.find.song(n) else { return };
            let also: Vec<&str> = s.find.online.also(FOUND, n).iter().map(|a| a.label()).collect();
            let from =
                if also.is_empty() { sv.label().to_owned() } else { format!("{} +{}", sv.label(), also.join(", ")) };
            (Some(h.art), h.title, format!("{} - {from}", h.artist), false)
        }
        Item::Artist(n) => {
            let Some(a) = s.find.online.artists(FOUND).get(n) else { return };
            (Some(a.art.clone()), a.name.clone(), "Artist".to_owned(), true)
        }
        Item::Album(n) => {
            let shelf = s.find.shelf();
            let albums = match s.find.online.page() {
                Some(pg) if shelf == PAGE => &pg.albums,
                _ => s.find.online.records(FOUND),
            };
            let Some(a) = albums.get(n) else { return };
            let by = if a.artist.is_empty() { a.date.get(..4).unwrap_or_default() } else { &a.artist };
            (Some(a.art.clone()), a.title.clone(), format!("Album - {by}"), false)
        }
    };
    if picked {
        glass::film(p, r, 10.0, 0x22, k);
    }
    let c = Rect::new(r.x + 6.0, r.y + 5.0, r.h - 10.0, r.h - 10.0);
    let radius = if round { c.w * 0.5 } else { 6.0 };
    match (pic, item) {
        (None, Item::Track(i)) => crate::listen::cover(p, s, i, c, radius),
        (Some(url), _) => match s.find.online.art(&url) {
            Some(a) => a.draw(p, c, radius),
            None => crate::listen::blank(p, c, radius, &title),
        },
        _ => {}
    }
    let x = c.x + c.w + 10.0;
    let tw = r.x + r.w - x - 8.0;
    p.text_in(x, r.y + 19.0, tw, Style::new(12.5, Weight::Semibold, alpha(theme::TEXT)), &title);
    p.text_in(x, r.y + 34.0, tw, Style::new(10.0, Weight::Regular, alpha(theme::DIM)), &under);
}

/// The foot: a grip to drag the box's height by, the way back to its first size when it differs, and the
/// button that grows it to most of the window or back.
fn foot(p: &mut Painter, s: &mut State, r: Rect, k: f32) {
    let alpha = |c: u32| fade(c & 0x00ff_ffff, ((c >> 24) as f32 * k) as u32);
    let f = Rect::new(r.x, r.y + r.h - FOOT, r.w, FOOT);
    hit(s, Rect::new(f.x, f.y, f.w, f.h + 8.0), Target::FindEdge);
    let grip = if s.pressed(Target::FindEdge) { theme::ACCENT } else { fade(theme::TEXT, 0x50) };
    p.rect(f.x + f.w * 0.5 - 18.0, f.y + f.h * 0.5 - 1.5, 36.0, 3.0, 1.5, alpha(grip));
    let tall = s.find.size.tall;
    let g = Rect::new(f.x + f.w - 40.0, f.y, 36.0, f.h);
    if s.pressed(Target::FindGrow) {
        glass::film(p, g, 8.0, 0x20, k);
    }
    let (cx, cy, way) = (g.x + g.w * 0.5, g.y + g.h * 0.5, if tall { -1.0 } else { 1.0 });
    let ink = alpha(theme::TEXT);
    p.line((cx - 5.0, cy - 2.5 * way), (cx, cy + 2.5 * way), 1.8, ink);
    p.line((cx + 5.0, cy - 2.5 * way), (cx, cy + 2.5 * way), 1.8, ink);
    hit(s, g, Target::FindGrow);
    if !s.find.size.is_default() {
        let st = Style::new(
            10.0,
            Weight::Semibold,
            alpha(if s.pressed(Target::FindReset) { theme::ACCENT } else { theme::DIM }),
        );
        let label = "Reset view";
        let b = Rect::new(f.x + 6.0, f.y, p.text_width(st, label) + 16.0, f.h);
        p.text(b.x + 8.0, b.y + f.h * 0.5 + 3.5, st, label);
        hit(s, b, Target::FindReset);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_asked_for_once_it_rests() {
        let mut f = Find::default();
        let t = Instant::now();
        f.typed(t);
        assert!(f.open);
        assert!(!f.due(t + Duration::from_millis(100), "daft"));
        // Another key moves the wait on.
        f.typed(t + Duration::from_millis(200));
        assert!(!f.due(t + Duration::from_millis(400), "daft"));
        assert!(f.due(t + Duration::from_millis(600), "daft"));
        // Asked once only.
        assert!(!f.due(t + Duration::from_millis(900), "daft"));
        // One letter is not asked for.
        f.typed(t);
        assert!(!f.due(t + Duration::from_secs(1), "d"));
    }

    #[test]
    fn back_with_no_page_open_retracts_the_box() {
        let mut f = Find { open: true, ..Find::default() };
        f.back();
        assert!(!f.open);
    }

    #[test]
    fn the_size_stays_in_the_window_and_is_kept_as_written() {
        let mut f = Find::default();
        assert_eq!(f.size.shown(800.0), SMALL);
        f.resize(-500.0, 800.0);
        assert_eq!(f.size.height, LEAST);
        f.resize(5000.0, 800.0);
        assert_eq!(f.size.height, 800.0);
        f.resizing = false;
        // A window grown short holds it to the room there is.
        assert_eq!(f.size.shown(300.0), 300.0);
        f.size.tall = true;
        assert_eq!(f.size.shown(640.0), 640.0);
        assert!(!f.size.is_default());
        assert_eq!(Size::read(&f.size.written()), f.size);
        assert_eq!(Size::read("rubbish"), Size::default());
        assert_eq!(Size::read("3 1"), Size::default());
        // Dragged, a grown box takes the height under the finger.
        f.resize(-10.0, 640.0);
        assert!(!f.size.tall);
        assert_eq!(f.size.height, 630.0);
    }

    #[test]
    fn the_best_match_is_the_closest_by_name() {
        let artists = ["Daft Punk Tribute", "Daft Punk"];
        assert_eq!(best("daft punk", Some((7, "Around")), &artists, &[]), Some(Item::Artist(1)));
        assert_eq!(best("one", Some((7, "One More Time")), &artists, &["One"]), Some(Item::Track(7)));
        assert_eq!(best("one", Some((7, "Someone")), &[], &["Ones", "One"]), Some(Item::Song(1)));
        assert_eq!(best("x", None, &[], &["Y"]), Some(Item::Song(0)));
        assert_eq!(best("  ", Some((1, "a")), &[], &[]), None);
    }
}
