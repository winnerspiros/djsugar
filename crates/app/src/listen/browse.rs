//! The player's shelves of what is not in the library, and an artist's page: songs to tap and play, artists to
//! look at, follow, and go on from to those like them.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::glass::{self, Mark, Palette, SOFT, TEXT, mark};
use super::motion::{BOUNCE, key};
use super::pages::{pill, row};
use super::{INK, K_FOUND, K_PRESS, K_WHO, SCROLL_ARTIST, blank, round, touch};

use crate::state::{State, Target};

/// The shelves a song or an artist tapped is one of: the chart, what the search found, the page open, and the
/// artists followed.
pub const CHART: u8 = 0;
pub const FOUND: u8 = 1;
pub const PAGE: u8 = 2;
pub const FOLLOWED: u8 = 3;
/// What is played most in the phone's country, and what of it is new.
pub const LOCAL: u8 = 4;
pub const NEW: u8 = 5;
/// Songs picked for the listener from what is streamed.
pub const PICKS: u8 = 6;

/// A shelf to draw: which, how many of it at most, and between which heights it is seen and touched.
#[derive(Clone, Copy)]
pub struct Shelf {
    pub of: u8,
    pub most: usize,
    pub seen: (f32, f32),
    pub low: f32,
}

impl Shelf {
    fn shows(self, r: Rect) -> bool {
        r.y + r.h > self.seen.0 && r.y < self.seen.1
    }

    fn reaches(self, r: Rect) -> bool {
        let mid = r.y + r.h * 0.5;
        mid > self.seen.0 && mid < self.low
    }
}

const HEAD: Style = Style::new(21.0, Weight::Bold, TEXT);

/// A shelf's name, and where what it holds begins.
pub fn head(p: &mut Painter, x: f32, y: f32, name: &str) -> f32 {
    p.text(x, y + 18.0, HEAD, name);
    y + 34.0
}

fn picture(p: &mut Painter, s: &mut State, url: &str, r: Rect, radius: f32, name: &str) {
    match s.listen.online.art(url) {
        Some(a) => a.draw(p, r, radius),
        None => blank(p, r, radius, name),
    }
}

fn middle(p: &mut Painter, r: Rect, st: Style, text: &str) {
    let w = p.text_width(st, text).min(r.w);
    p.text_in(r.x + (r.w - w) * 0.5, r.y + r.h, r.w, st, text);
}

/// How many cells at least `least` wide go across `w`, and how wide each then is.
fn cells(w: f32, least: f32, gap: f32, most: usize) -> (usize, f32) {
    let across = (((w + gap) / (least + gap)).floor() as usize).clamp(3, most);
    (across, (w - gap * (across as f32 - 1.0)) / across as f32)
}

/// Artists as round pictures over their names, in rows from `r`'s top. Returns where they end.
pub fn avatars(p: &mut Painter, s: &mut State, r: Rect, shelf: Shelf) -> f32 {
    let gap = 14.0;
    let (across, side) = cells(r.w, 100.0, gap, 8);
    let tall = side + 30.0;
    let count = s.listen.online.artists(shelf.of).len().min(shelf.most);
    for n in 0..count {
        let cell =
            Rect::new(r.x + (n % across) as f32 * (side + gap), r.y + (n / across) as f32 * (tall + gap), side, tall);
        if !shelf.shows(cell) {
            continue;
        }
        let a = s.listen.online.artists(shelf.of)[n].clone();
        let t = Target::ListenWho(shelf.of, n as u16);
        let k = key(K_WHO, u32::from(shelf.of) * 64 + n as u32);
        let size = s.listen.springs.from(k, 1.0, if s.pressed(t) { 0.93 } else { 1.0 }, BOUNCE, 0.001);
        let disc = glass::scaled(Rect::new(cell.x, cell.y, side, side), size);
        picture(p, s, &a.art, disc, disc.w * 0.5, &a.name);
        middle(p, Rect::new(cell.x, cell.y + side, side, 22.0), Style::new(13.5, Weight::Semibold, TEXT), &a.name);
        if shelf.reaches(cell) {
            touch(s, cell, t);
        }
    }
    r.y + count.div_ceil(across) as f32 * (tall + gap)
}

/// Songs as covers over their names, in rows from `r`'s top. Returns where they end.
pub fn tiles(p: &mut Painter, s: &mut State, r: Rect, shelf: Shelf) -> f32 {
    let gap = 12.0;
    let (across, side) = cells(r.w, 112.0, gap, 7);
    let tall = side + 44.0;
    let count = s.listen.online.songs(shelf.of).len().min(shelf.most / across * across);
    for n in 0..count {
        let cell =
            Rect::new(r.x + (n % across) as f32 * (side + gap), r.y + (n / across) as f32 * (tall + gap), side, tall);
        if !shelf.shows(cell) {
            continue;
        }
        let h = s.listen.online.songs(shelf.of)[n].clone();
        let t = Target::ListenOnline(shelf.of, n as u16);
        let k = found_key(shelf.of, n);
        // Drawn out of line as it comes into sight; touched where it rests. The shelf is known by its first
        // song: known by each tile's own, every tile was new content each frame and never came into line.
        let what = super::what_of(count, s.listen.online.songs(shelf.of).first().map_or("", |h| h.id.as_str()));
        let shown = Rect { x: cell.x + super::arriving(s, p.scale(), 200 + u32::from(shelf.of), what, n), ..cell };
        let size = s.listen.springs.from(k, 1.0, if s.pressed(t) { 0.93 } else { 1.0 }, BOUNCE, 0.001);
        picture(p, s, &h.art, glass::scaled(Rect::new(shown.x, cell.y, side, side), size), 16.0, &h.title);
        p.text_in(shown.x + 2.0, cell.y + side + 20.0, side - 4.0, Style::new(14.0, Weight::Bold, TEXT), &h.title);
        p.text_in(shown.x + 2.0, cell.y + side + 37.0, side - 4.0, Style::new(12.5, Weight::Regular, SOFT), &h.artist);
        if shelf.reaches(cell) {
            touch(s, cell, t);
        }
    }
    r.y + count.div_ceil(across) as f32 * (tall + gap)
}

/// How tall a song's row is.
pub const ROW: f32 = 68.0;

/// The most rows a shelf draws: a row is pressed as a u16, so the 65 537th would be taken for the first.
pub const MOST_ROWS: usize = u16::MAX as usize + 1;

/// A song's spring key on its shelf: the shelf in the high half, the row in the low, so no two meet.
pub fn found_key(shelf: u8, n: usize) -> u64 {
    key(K_FOUND, u32::from(shelf) << 16 | (n.min(MOST_ROWS - 1) as u32))
}

/// Songs as rows from `r`'s top, each with how long it is, or how much of it has been got. Returns where they end.
pub fn rows(p: &mut Painter, s: &mut State, r: Rect, shelf: Shelf, lit: u32) -> f32 {
    let count = s.listen.online.songs(shelf.of).len().min(shelf.most).min(MOST_ROWS);
    // Only the rows in sight are drawn: a search's list grows long.
    let first = (((shelf.seen.0 - r.y) / ROW).floor().max(0.0) as usize).min(count);
    let last = (((shelf.seen.1 - r.y) / ROW).ceil().max(0.0) as usize).min(count);
    if shelf.of == FOUND {
        s.listen.online.found.drawn(last);
    }
    if shelf.of == PAGE {
        s.listen.online.sight = first;
    }
    let all: Vec<_> = s.listen.online.songs(shelf.of)[first..last].to_vec();
    // The list is known by its first song alone: rows coming in below, or scrolling, slid those in sight in again.
    let what = super::what_of(0, s.listen.online.songs(shelf.of).first().map_or("", |h| h.id.as_str()));
    for (n, h) in (first..).zip(&all) {
        let line = Rect::new(r.x - 8.0, r.y + n as f32 * ROW, r.w + 16.0, ROW);
        let t = Target::ListenOnline(shelf.of, n as u16);
        let shown = Rect { x: line.x + super::arriving(s, p.scale(), 100 + u32::from(shelf.of), what, n), ..line };
        let getting = s.hub.fetching.iter().find(|f| f.0 == h.id).map(|f| f.2);
        let end = match getting {
            Some(done) => format!("{:.0}%", done * 100.0),
            None if h.seconds > 0 => format!("{}:{:02}", h.seconds / 60, h.seconds % 60),
            None => String::new(),
        };
        let by = match shelf.of {
            FOUND => format!("{} \u{b7} {}", h.artist, s.listen.online.from(FOUND, n).title()),
            _ => h.artist.clone(),
        };
        let k = found_key(shelf.of, n);
        let c = row(p, s, shown, (&h.title, &by, &end), k, t);
        picture(p, s, &h.art, c, 11.0, &h.title);
        if let Some(done) = getting {
            p.rect(line.x + 8.0, line.y + ROW - 4.0, (line.w - 16.0) * done, 2.5, 1.25, lit);
        }
        if shelf.reaches(line) {
            touch(s, line, t);
        }
    }
    r.y + count as f32 * ROW
}

/// How many follow an artist, shortly.
fn fans(n: u32) -> String {
    match n {
        0 => String::new(),
        1..1_000 => format!("{n} fans"),
        1_000..1_000_000 => format!("{:.1}K fans", f64::from(n) / 1e3),
        _ => format!("{:.1}M fans", f64::from(n) / 1e6),
    }
}

/// What an artist put out, as covers over their names and years in rows from `r`'s top: the albums, or the
/// singles and EPs. Returns where they end.
fn records(p: &mut Painter, s: &mut State, r: Rect, shelf: Shelf, singles: bool) -> f32 {
    let gap = 12.0;
    let (across, side) = cells(r.w, 130.0, gap, 7);
    let tall = side + 44.0;
    let all: Vec<usize> = s
        .listen
        .online
        .page()
        .map(|p| {
            let of_kind = p.albums.iter().enumerate().filter(|(_, a)| a.single == singles);
            of_kind.map(|(n, _)| n).take(shelf.most).collect()
        })
        .unwrap_or_default();
    for (k, &n) in all.iter().enumerate() {
        let cell =
            Rect::new(r.x + (k % across) as f32 * (side + gap), r.y + (k / across) as f32 * (tall + gap), side, tall);
        if !shelf.shows(cell) {
            continue;
        }
        let Some(a) = s.listen.online.page().and_then(|p| p.albums.get(n)).cloned() else { continue };
        let t = Target::ListenAlbum(n as u16);
        let size = s.listen.springs.from(
            key(K_WHO, 900 + n as u32),
            1.0,
            if s.pressed(t) { 0.93 } else { 1.0 },
            BOUNCE,
            0.001,
        );
        picture(p, s, &a.art, glass::scaled(Rect::new(cell.x, cell.y, side, side), size), 14.0, &a.title);
        p.text_in(cell.x + 2.0, cell.y + side + 20.0, side - 4.0, Style::new(14.0, Weight::Bold, TEXT), &a.title);
        let year = a.date.get(..4).unwrap_or_default();
        p.text_in(cell.x + 2.0, cell.y + side + 37.0, side - 4.0, Style::new(12.5, Weight::Regular, SOFT), year);
        if shelf.reaches(cell) {
            touch(s, cell, t);
        }
    }
    r.y + all.len().div_ceil(across) as f32 * (tall + gap)
}

/// The albums played most, of the country's shelf or the world's, as covers over their names and makers in rows
/// from `r`'s top. Returns where they end.
pub fn albums(p: &mut Painter, s: &mut State, r: Rect, shelf: Shelf) -> f32 {
    let gap = 12.0;
    let (across, side) = cells(r.w, 150.0, gap, 6);
    let tall = side + 44.0;
    let most = (shelf.most / across).max(1) * across;
    let count = s.listen.online.records(shelf.of).len().min(most);
    for n in 0..count {
        let cell =
            Rect::new(r.x + (n % across) as f32 * (side + gap), r.y + (n / across) as f32 * (tall + gap), side, tall);
        if !shelf.shows(cell) {
            continue;
        }
        let a = s.listen.online.records(shelf.of)[n].clone();
        let t = Target::ListenRecord(shelf.of, n as u16);
        let k = key(K_WHO, 1200 + u32::from(shelf.of) * 64 + n as u32);
        let size = s.listen.springs.from(k, 1.0, if s.pressed(t) { 0.93 } else { 1.0 }, BOUNCE, 0.001);
        picture(p, s, &a.art, glass::scaled(Rect::new(cell.x, cell.y, side, side), size), 16.0, &a.title);
        p.text_in(cell.x + 2.0, cell.y + side + 20.0, side - 4.0, Style::new(14.0, Weight::Bold, TEXT), &a.title);
        p.text_in(cell.x + 2.0, cell.y + side + 37.0, side - 4.0, Style::new(12.5, Weight::Regular, SOFT), &a.artist);
        if shelf.reaches(cell) {
            touch(s, cell, t);
        }
    }
    r.y + count.div_ceil(across) as f32 * (tall + gap)
}

/// An artist's page, or an album's: who made it, to follow or to play; the songs; what they put out, albums and
/// singles each newest first; and the artists their listeners also hear.
pub fn artist(p: &mut Painter, s: &mut State, r: Rect, foot: f32, pal: Palette) {
    const TOP: f32 = 58.0;
    s.listen.areas[SCROLL_ARTIST] = r;
    touch(s, r, Target::ListenScroll(SCROLL_ARTIST as u8));
    let Some(page) = s.listen.online.page() else { return };
    // Only what the page draws is copied out of it, not the artist and the album whole.
    let (has_album, loading, listed) = (page.album.is_some(), page.loading, page.service.is_some());
    let shown = page.head.get_or_init(|| {
        let (art, name, round) = match &page.album {
            Some(a) => (&a.art, a.title.clone(), false),
            None => (&page.who.art, page.who.name.clone(), true),
        };
        let under = match &page.album {
            Some(a) => format!("{} \u{b7} {}", page.who.name, a.date.get(..4).unwrap_or_default()),
            None => fans(page.who.fans),
        };
        let large = if art.is_empty() { String::new() } else { format!("{art}{}", super::online::LARGE) };
        std::rc::Rc::new(super::online::Head { large, name, under, round })
    });
    let shown = std::rc::Rc::clone(shown);
    let (name, under) = (&shown.name, &shown.under);
    let follows = s.listen.online.follows(&page.who.id);
    let (songs, near) = (page.top.len(), page.near.len());
    let (albums, singles) =
        (page.albums.iter().filter(|a| !a.single).count(), page.albums.iter().filter(|a| a.single).count());
    let pad = (r.w * 0.045).clamp(16.0, 28.0);
    let (x, w) = (r.x + pad, r.w - pad * 2.0);
    let start = r.y + TOP - s.listen.scroll[SCROLL_ARTIST].shown(p.scale());
    let shelf = Shelf { of: PAGE, most: 10, seen: (r.y + TOP - 20.0, r.y + r.h), low: r.y + r.h - foot };
    let mut y = start + 8.0;
    // A face as wide as the page allows, round for an artist, square for an album.
    let face = (w * 0.62).min(320.0);
    let fx = x + (w - face) * 0.5;
    // What has gone up past the page's top is not drawn: there is nothing over it there to hide it.
    if y + face > r.y {
        let round = if shown.round { face * 0.5 } else { 18.0 };
        picture(p, s, &shown.large, Rect::new(fx, y, face, face), round, name);
    }
    y += face + 16.0;
    let title = Style::new(30.0, Weight::Bold, TEXT);
    if y >= r.y {
        middle(p, Rect::new(x, y, w, 30.0), title, name);
    }
    y += 30.0;
    if y + 4.0 >= r.y {
        middle(p, Rect::new(x, y + 4.0, w, 20.0), Style::new(14.5, Weight::Regular, SOFT), under);
    }
    y += 40.0;
    // The buttons, side by side in the middle.
    let said = if follows { (Mark::HeartFull, "Following", false) } else { (Mark::Heart, "Follow", false) };
    // An account's list also shuffles; an artist's or an album's page follows instead.
    let worn = |l: &str| p.text_width(Style::new(14.5, Weight::Bold, INK), l) + 52.0;
    let last = if songs > 0 && listed { worn("Shuffle") } else { worn(said.1) };
    let width = if songs > 0 { worn("Play") + 10.0 + last } else { last };
    let mut cx = x + (w - width) * 0.5;
    if songs > 0 {
        cx += pill(p, s, (cx, y), (Mark::Play, "Play", true), 71, Target::ListenOnline(PAGE, 0)) + 10.0;
    }
    if songs > 0 && listed {
        pill(p, s, (cx, y), (Mark::Shuffle, "Shuffle", true), 72, Target::ListenListShuffle);
    } else {
        pill(p, s, (cx, y), said, 70, Target::ListenFollow);
    }
    y += 42.0 + 26.0;
    if songs > 0 {
        // An account's list shows every row, its count saying what is here so far while more come.
        let named = if listed { format!("Songs \u{b7} {songs}") } else { String::new() };
        y = head(
            p,
            x,
            y,
            if listed {
                &named
            } else if has_album {
                "Songs"
            } else {
                "Popular"
            },
        );
        let most = if listed {
            songs
        } else if has_album {
            200
        } else {
            10
        };
        y = rows(p, s, Rect::new(x, y, w, 0.0), Shelf { most, ..shelf }, pal.lit) + 22.0;
        if loading && listed {
            p.text(x, y, Style::new(14.5, Weight::Regular, SOFT), "Loading more\u{2026}");
            y += 32.0;
        }
    } else {
        let said = if loading { "Looking\u{2026}" } else { "Nothing of theirs could be found." };
        p.text(x, y + 20.0, Style::new(14.5, Weight::Regular, SOFT), said);
        y += 44.0;
    }
    for (singles, count, name) in [(false, albums, "Albums"), (true, singles, "Singles and EPs")] {
        if count > 0 {
            y = head(p, x, y, name);
            y = records(p, s, Rect::new(x, y, w, 0.0), Shelf { most: 60, ..shelf }, singles) + 10.0;
        }
    }
    if near > 0 {
        y = head(p, x, y, "Fans also like");
        y = avatars(p, s, Rect::new(x, y, w, 0.0), Shelf { most: 20, ..shelf });
    }
    s.listen.scroll[SCROLL_ARTIST].max = (y - start + TOP + foot + 12.0 - r.h).max(0.0);
    let at = s.listen.scroll[SCROLL_ARTIST].at;
    super::refresher(p, s, (r.x + r.w * 0.5, r.y + TOP + 30.0), at);
    // The way back, over what goes under it.
    p.layer();
    super::head_over(p, r, r.y + TOP, pal);
    // The way back stands at the rows' own left edge, the name beside it on the same line.
    let back = (x + 20.0, r.y + 28.0);
    round(p, s, back, 20.0, 0x26, key(K_PRESS, 73), Target::ListenBack);
    mark(p, Mark::Back, back, 8.0, TEXT);
    // The page's name comes into the bar as its own goes under it.
    let gone = ((r.y + TOP) - (start + face + 24.0)).clamp(0.0, 30.0) / 30.0;
    if gone > 0.0 {
        let st = Style::new(17.0, Weight::Bold, crate::sugar::fade(TEXT, (gone * 255.0) as u32));
        p.text_in(x + 52.0, back.1 + 6.0, w - 52.0, st, name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_lists_rows_never_share_a_key_with_the_next_shelf() {
        let mine: std::collections::HashSet<u64> = (0..5000).map(|n| found_key(3, n)).collect();
        assert_eq!(mine.len(), 5000, "every row of a 5000-row list has a key of its own");
        assert!((0..5000).all(|n| !mine.contains(&found_key(4, n))), "the next shelf's rows meet none of them");
        assert_eq!(found_key(3, MOST_ROWS + 5), found_key(3, MOST_ROWS - 1), "past the bound a key stays in its shelf");
    }

    #[test]
    fn tiles_slide_in_once_and_then_stand_in_line() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.listen.online.picks.1 = (0..9)
            .map(|n| sugar_net::Hit {
                id: format!("v{n}"),
                title: format!("Song {n}"),
                artist: "Its singer".to_owned(),
                seconds: 180,
                art: String::new(),
            })
            .collect();
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let shelf = Shelf { of: PICKS, most: 14, seen: (0.0, 2000.0), low: 2000.0 };
        for frame in 0..60 {
            s.listen.springs.begin();
            s.listen.springs.dt = 1.0 / 60.0;
            p.begin(1.0);
            tiles(&mut p, &mut s, Rect::new(0.0, 0.0, 400.0, 0.0), shelf);
            assert!(frame > 0 || s.listen.arrivals.moving(), "the tiles slide in as the shelf opens");
        }
        assert!(!s.listen.arrivals.moving(), "a second later every tile stands in line and nothing is kept moving");
    }
}
