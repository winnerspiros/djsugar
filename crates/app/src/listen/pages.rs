//! The pages behind the bar: a home of covers to start from, and the library as a player lists it.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::glass::{self, BLACK, Mark, NIGHT, Palette, SOFT, TEXT, WHITE, mark, mix};
use super::motion::{BOUNCE, SNAP, key};
use super::{INK, K_CARD, K_PRESS, K_TILE, SCROLL_HOME, backdrop, cover, press, round, touch};
use crate::state::{LISTEN_LIBRARY, Shelf, State, Target};
use crate::sugar::{fade, hit};

/// The name of the list hearts go to.
pub const LIKED: &str = "Liked";

/// A pill with a mark and a word, filled white when bold; `n` tells its spring from the others'. Returns its width.
fn pill(
    p: &mut Painter,
    s: &mut State,
    (x, y): (f32, f32),
    (m, label, bold): (Mark, &str, bool),
    n: u32,
    t: Target,
) -> f32 {
    let st = Style::new(13.0, Weight::Bold, if bold { INK } else { TEXT });
    let w = p.text_width(st, label) + 46.0;
    let r = glass::scaled(Rect::new(x, y, w, 36.0), press(s, key(K_PRESS, n), t));
    if bold {
        p.rect(r.x, r.y, r.w, r.h, r.h * 0.5, WHITE);
    } else {
        glass::film(p, r, r.h * 0.5, 0x1e, 1.0);
    }
    mark(p, m, (r.x + 19.0, r.y + r.h * 0.5), 6.5, st.colour);
    p.text(r.x + 33.0, r.y + r.h * 0.5 + 4.5, st, label);
    touch(s, Rect::new(x, y, w, 36.0), t);
    w
}

/// The artists with the most songs, each by one of its songs; counted again only when the library changes.
fn artists(s: &mut State) -> Vec<(u32, u32)> {
    if s.listen.artists.0 != s.entries.len() {
        let mut by: std::collections::HashMap<&str, (u32, u32)> = std::collections::HashMap::new();
        for (i, e) in s.entries.iter().enumerate() {
            if !e.artist.is_empty() {
                by.entry(&e.artist).or_insert((i as u32, 0)).1 += 1;
            }
        }
        let mut most: Vec<(u32, u32)> = by.into_values().collect();
        most.sort_by_key(|&(first, n)| (std::cmp::Reverse(n), first));
        most.truncate(8);
        s.listen.artists = (s.entries.len(), most);
    }
    s.listen.artists.1.clone()
}

/// Home: ways to start, a dial of covers (the songs last played first), and the artists with the most songs.
/// The page moves under a finger; `foot` of it lies behind the bars.
pub fn home(p: &mut Painter, s: &mut State, r: Rect, foot: f32, rise: f32) {
    s.listen.areas[SCROLL_HOME] = r;
    touch(s, r, Target::ListenScroll(SCROLL_HOME as u8));
    let pad = (r.w * 0.045).clamp(16.0, 28.0);
    let (x, w) = (r.x + pad, r.w - pad * 2.0);
    let top = r.y - s.listen.scroll[SCROLL_HOME].at + rise;
    let mut y = top + 16.0;
    p.text(x, y + 30.0, Style::new(30.0, Weight::Bold, TEXT), "Listen");
    let songs = match s.shown.len() {
        1 => "1 song".to_string(),
        n => format!("{n} songs"),
    };
    let lists = match s.playlists.len() {
        0 => String::new(),
        1 => " \u{b7} 1 list".to_string(),
        n => format!(" \u{b7} {n} lists"),
    };
    p.text(x, y + 52.0, Style::new(13.0, Weight::Regular, SOFT), &format!("{songs}{lists}"));
    let find = (x + w - 21.0, y + 26.0);
    round(p, s, find, 21.0, 0x20, key(K_PRESS, 40), Target::ListenTab(LISTEN_LIBRARY));
    mark(p, Mark::Search, find, 8.0, TEXT);
    y += 72.0;
    let mut cx = x;
    cx += pill(p, s, (cx, y), (Mark::Play, "Play all", true), 41, Target::ListenAll) + 8.0;
    cx += pill(p, s, (cx, y), (Mark::Shuffle, "Shuffle", false), 42, Target::ListenShuffleAll) + 8.0;
    if let Some(n) = s.playlists.iter().position(|l| l.0 == LIKED)
        && cx + 110.0 < x + w
    {
        pill(p, s, (cx, y), (Mark::HeartFull, LIKED, false), 43, Target::Shelf(Shelf::Playlist(n)));
    }
    y += 58.0;
    // The dial: the songs last played, then the library's own, three rows of them.
    let head = Style::new(18.0, Weight::Bold, TEXT);
    let gap = 10.0;
    let cols = (((w + gap) / (132.0 + gap)).floor() as usize).clamp(3, 7);
    let mut dial: Vec<u32> = Vec::with_capacity(cols * 3);
    for &i in s.history.iter().chain(&s.shown) {
        if dial.len() == cols * 3 {
            break;
        }
        if (i as usize) < s.entries.len() && !dial.contains(&i) {
            dial.push(i);
        }
    }
    let side = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let mut names = Vec::with_capacity(dial.len());
    if !dial.is_empty() {
        p.text(x, y + 16.0, head, if s.history.is_empty() { "Start here" } else { "Jump back in" });
        y += 30.0;
        for (n, &i) in dial.iter().enumerate() {
            let t = Target::ListenSong(i);
            let cell =
                Rect::new(x + (n % cols) as f32 * (side + gap), y + (n / cols) as f32 * (side + gap), side, side);
            let size =
                s.listen.springs.from(key(K_TILE, n as u32), 1.0, if s.pressed(t) { 0.93 } else { 1.0 }, BOUNCE, 0.001);
            let tile = glass::scaled(cell, size);
            cover(p, s, i, tile, 14.0);
            names.push((tile, i));
            if cell.y + cell.h * 0.5 < r.y + r.h - foot {
                touch(s, cell, t);
            }
        }
        y += dial.len().div_ceil(cols) as f32 * (side + gap) + 18.0;
    }
    let most = artists(s);
    if !most.is_empty() {
        p.text(x, y + 16.0, head, "Artists");
        y += 30.0;
        let across = if w > 620.0 { 4 } else { 2 };
        let cw = (w - gap * (across as f32 - 1.0)) / across as f32;
        for (n, &(i, count)) in most.iter().enumerate() {
            let Some(e) = s.entries.get(i as usize) else { continue };
            let name = e.artist.to_string();
            let t = Target::ListenArtist(i);
            let cell =
                Rect::new(x + (n % across) as f32 * (cw + gap), y + (n / across) as f32 * (68.0 + gap), cw, 68.0);
            let size =
                s.listen.springs.from(key(K_CARD, n as u32), 1.0, if s.pressed(t) { 0.95 } else { 1.0 }, SNAP, 0.001);
            let card = glass::scaled(cell, size);
            let c = glass::named(&name);
            p.gradient(
                card.x,
                card.y,
                card.w,
                card.h,
                14.0,
                mix(c, NIGHT, 0.3),
                mix(c, NIGHT, 0.72),
                1.0,
                fade(WHITE, 0x1c),
            );
            p.text_in(card.x + 14.0, card.y + 29.0, card.w - 28.0, Style::new(15.0, Weight::Bold, TEXT), &name);
            let songs = if count == 1 { "1 song".to_string() } else { format!("{count} songs") };
            p.text(card.x + 14.0, card.y + 49.0, Style::new(11.5, Weight::Semibold, fade(WHITE, 0xa8)), &songs);
            if cell.y + cell.h * 0.5 < r.y + r.h - foot {
                touch(s, cell, t);
            }
        }
        y += most.len().div_ceil(across) as f32 * (68.0 + gap);
    }
    // Each tile's name on a shade over its cover's foot, drawn once the covers are down.
    p.layer();
    for (tile, i) in names {
        let Some(e) = s.entries.get(i as usize) else { continue };
        p.gradient(
            tile.x,
            tile.y + tile.h * 0.45,
            tile.w,
            tile.h * 0.55,
            14.0,
            fade(BLACK, 0),
            fade(BLACK, 0xc8),
            0.0,
            0,
        );
        p.text_in(tile.x + 9.0, tile.y + tile.h - 11.0, tile.w - 18.0, Style::new(12.5, Weight::Bold, TEXT), &e.title);
    }
    s.listen.scroll[SCROLL_HOME].max = (y - top + foot + 12.0 - r.h).max(0.0);
}

/// The library: its name and the search over a list of songs, each with its cover, the one playing lit. A tap
/// plays a song; held, its menu opens, as in the DJ's library.
pub fn library(p: &mut Painter, s: &mut State, r: Rect, foot: f32, pal: Palette) {
    const ROW: f32 = 60.0;
    /// The strip the rows start under, as the DJ's library has its column heads: how many songs, and playing them.
    const STRIP: f32 = 30.0;
    let pad = (r.w * 0.045).clamp(16.0, 28.0);
    let search = Rect::new(r.x + pad, r.y + 56.0, r.w - pad * 2.0, 38.0);
    let list = Rect::new(r.x, search.y + search.h + 8.0, r.w, r.y + r.h - foot - search.y - search.h - 8.0);
    s.row_h = ROW;
    s.library = list;
    hit(s, list, Target::Library);
    let playing = s.listen_live().and_then(|d| s.listen_index(d));
    let on = s.listen_live().is_some_and(|d| s.telemetry.decks[d].playing);
    let top = list.y + STRIP;
    let first = (s.scroll / ROW).floor().max(0.0) as usize;
    let clock = s.listen.springs.clock;
    for n in first..s.shown.len() {
        let y = top + n as f32 * ROW - s.scroll;
        if y > r.y + r.h {
            break;
        }
        let i = s.shown[n];
        let lit = playing == Some(i);
        if lit {
            glass::film(p, Rect::new(r.x + 8.0, y + 2.0, r.w - 16.0, ROW - 4.0), 14.0, 0x1a, 1.0);
        }
        cover(p, s, i, Rect::new(r.x + pad, y + 8.0, ROW - 16.0, ROW - 16.0), 9.0);
        let Some(e) = s.entries.get(i as usize) else { continue };
        let x = r.x + pad + ROW - 4.0;
        let w = r.x + r.w - x - pad - if lit { 30.0 } else { 0.0 };
        let ink = if lit { mix(pal.lit, WHITE, 0.3) } else { TEXT };
        p.text_in(x, y + 26.0, w, Style::new(14.5, Weight::Semibold, ink), &e.title);
        let by = if e.artist.is_empty() { &e.folder } else { &e.artist };
        p.text_in(x, y + 44.0, w, Style::new(12.0, Weight::Regular, SOFT), by);
        if lit {
            glass::bars(p, (r.x + r.w - pad - 12.0, y + ROW * 0.5), clock, on, pal.lit);
        }
    }
    // The head over the rows that go under it.
    p.layer();
    backdrop(p, r, Rect::new(r.x, r.y, r.w, top - r.y), pal);
    p.gradient(
        r.x,
        top,
        r.w,
        14.0,
        0.0,
        super::page_colour(r, top, pal),
        fade(super::page_colour(r, top, pal), 0),
        0.0,
        0,
    );
    p.text(r.x + pad, r.y + 38.0, Style::new(26.0, Weight::Bold, TEXT), "Library");
    crate::sugar::search_box(p, s, search);
    let count = match s.shown.len() {
        1 => "1 song".to_string(),
        n => format!("{n} songs"),
    };
    p.text(r.x + pad, list.y + 20.0, Style::new(12.0, Weight::Semibold, SOFT), &count);
    if !s.shown.is_empty() {
        let mut x = r.x + r.w - pad;
        for (label, m, bold, t) in
            [("Play", Mark::Play, true, Target::ListenAll), ("Shuffle", Mark::Shuffle, false, Target::ListenShuffleAll)]
        {
            let st = Style::new(11.5, Weight::Bold, if bold { INK } else { TEXT });
            let bw = p.text_width(st, label) + 36.0;
            x -= bw;
            let b = Rect::new(x, list.y + 2.0, bw, 26.0);
            if bold {
                p.rect(b.x, b.y, b.w, b.h, 13.0, if s.pressed(t) { SOFT } else { WHITE });
            } else {
                glass::film(p, b, 13.0, if s.pressed(t) { 0x38 } else { 0x1e }, 1.0);
            }
            mark(p, m, (b.x + 14.0, b.y + 13.0), 5.0, st.colour);
            p.text(b.x + 24.0, b.y + 17.0, st, label);
            hit(s, b, t);
            x -= 8.0;
        }
    }
}
