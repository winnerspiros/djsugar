//! The pages behind the bar: a home of covers to start from, and the library as a player lists it.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::browse::{self, CHART, FOLLOWED, FOUND, Shelf};
use super::glass::{self, BLACK, Mark, Palette, SOFT, TEXT, WHITE, mark, mix};
use super::motion::{BOUNCE, SNAP, key};
use super::{
    INK, K_CARD, K_PRESS, K_ROW, K_TILE, SCROLL_HOME, SCROLL_LIBRARY, SCROLL_LISTS, SCROLL_SEARCH, cover, press, round,
    touch,
};
use crate::state::{LISTEN_SEARCH, State, Target};
use crate::sugar::{fade, hit};

/// The name of the list hearts go to.
pub const LIKED: &str = "Liked";

/// A pill with a mark and a word, filled white when bold; `n` tells its spring from the others'. Returns its width.
pub(super) fn pill(
    p: &mut Painter,
    s: &mut State,
    (x, y): (f32, f32),
    (m, label, bold): (Mark, &str, bool),
    n: u32,
    t: Target,
) -> f32 {
    let st = Style::new(14.5, Weight::Bold, if bold { INK } else { TEXT });
    let w = p.text_width(st, label) + 52.0;
    let r = glass::scaled(Rect::new(x, y, w, 42.0), press(s, key(K_PRESS, n), t));
    if bold {
        p.rect(r.x, r.y, r.w, r.h, r.h * 0.5, WHITE);
    } else {
        glass::film(p, r, r.h * 0.5, 0x1e, 1.0);
    }
    mark(p, m, (r.x + 21.0, r.y + r.h * 0.5), 7.5, st.colour);
    p.text(r.x + 37.0, r.y + r.h * 0.5 + 5.0, st, label);
    touch(s, Rect::new(x, y, w, 42.0), t);
    w
}

/// The artists with the most songs, each by one of its songs; counted again only when the library changes.
fn artists(s: &mut State) -> Vec<(u32, u8, u32)> {
    artists_ready(s);
    s.listen.artists.1.clone()
}

/// Whether the library has artists to show, counted again only when it changed.
fn has_artists(s: &mut State) -> bool {
    artists_ready(s);
    !s.listen.artists.1.is_empty()
}

fn artists_ready(s: &mut State) {
    if s.listen.artists.0 != s.entries.len() {
        // Everyone a song credits counts it as theirs; a song of theirs alone is the one that shows them.
        let mut by: std::collections::HashMap<String, (bool, u32, u8, u32)> = std::collections::HashMap::new();
        for (i, e) in s.entries.iter().enumerate() {
            let alone = crate::library::credits(&e.artist).count() == 1;
            for (k, name) in crate::library::credits(&e.artist).enumerate().take(usize::from(u8::MAX)) {
                // A file named by its place on a record has that number where an artist's name would be.
                if name.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let known = by.entry(crate::library::fold(name)).or_insert((alone, i as u32, k as u8, 0));
                if alone && !known.0 {
                    (known.0, known.1, known.2) = (true, i as u32, k as u8);
                }
                known.3 += 1;
            }
        }
        let mut most: Vec<(u32, u8, u32)> = by.into_values().map(|(_, i, k, n)| (i, k, n)).collect();
        most.sort_by_key(|&(first, _, n)| (std::cmp::Reverse(n), first));
        most.truncate(8);
        s.listen.artists = (s.entries.len(), most);
    }
}

/// Songs of the library to put before the listener: `want` of them not lately played, those by the artists
/// last heard first and no more than two by one artist. `seed` turns the pick over, as from one day to the next.
pub fn suggest(artists: &[&str], history: &[u32], seed: u64, want: usize) -> Vec<u32> {
    let heard: Vec<String> = history
        .iter()
        .take(12)
        .filter_map(|&i| artists.get(i as usize))
        .flat_map(|a| crate::library::credits(a).map(crate::library::fold))
        .collect();
    let played: std::collections::HashSet<u32> = history.iter().take(60).copied().collect();
    let mut order: Vec<(bool, u64, u32, String)> = Vec::with_capacity(artists.len());
    for (i, a) in artists.iter().enumerate() {
        if played.contains(&(i as u32)) {
            continue;
        }
        let who = crate::library::credits(a).next().map(crate::library::fold).unwrap_or_default();
        let theirs = crate::library::credits(a).any(|c| heard.contains(&crate::library::fold(c)));
        let turn =
            (i as u64 ^ seed).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        order.push((!theirs, turn, i as u32, who));
    }
    order.sort_unstable_by_key(|a| (a.0, a.1));
    let mut by: std::collections::HashMap<String, u8> = std::collections::HashMap::new();
    let mut out = Vec::with_capacity(want);
    for (_, _, i, who) in order {
        if out.len() == want {
            break;
        }
        let n = by.entry(who).or_insert(0);
        if *n < 2 {
            *n += 1;
            out.push(i);
        }
    }
    out
}

/// Whom the listener plays: the artists of the songs last played, those heard most first, then those followed;
/// with nothing played yet, the artists the library has most of. `want` of them at most.
pub fn tastes(artists: &[&str], history: &[u32], followed: &[String], most: &[String], want: usize) -> Vec<String> {
    let mut heard: Vec<(String, String, usize, usize)> = Vec::new();
    for (at, a) in history.iter().take(40).filter_map(|&i| artists.get(i as usize)).enumerate() {
        let Some(who) = crate::library::credits(a).next().filter(|w| !w.trim().is_empty()) else { continue };
        let folded = crate::library::fold(who);
        match heard.iter_mut().find(|h| h.0 == folded) {
            Some(h) => h.2 += 1,
            None => heard.push((folded, who.trim().to_owned(), 1, at)),
        }
    }
    heard.sort_by_key(|h| (std::cmp::Reverse(h.2), h.3));
    let mut out: Vec<String> = Vec::new();
    for name in heard.into_iter().map(|h| h.1).chain(followed.iter().cloned()).chain(most.iter().cloned()) {
        if out.len() == want {
            break;
        }
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    }
    out
}

/// How long what the picks are for must hold still before they are asked.
const PICK_SETTLE: std::time::Duration = std::time::Duration::from_millis(700);

/// Asks for songs picked for the listener from what is streamed, when whom they play has changed.
fn pick_streamed(s: &mut State) {
    let of = (s.entries.len(), s.history.first().copied().unwrap_or(u32::MAX), s.listen.online.follows.len());
    // Asked again for the same only when nothing came, as with no network, and a while has passed.
    let came = !s.listen.online.songs(browse::PICKS).is_empty();
    // Before the library is shown the picks would be asked twice: for no songs, then for the songs kept.
    if s.entries.is_empty() && s.scanning() {
        return;
    }
    if s.listen.picked_for.is_some_and(|(was, at)| was == of && (came || at.elapsed().as_secs() < 120)) {
        return;
    }
    // Asked once what they are for has held still a moment, not once for each of launch's steps.
    let now = std::time::Instant::now();
    match s.listen.pick_settling {
        Some((was, since)) if was == of => {
            if now.duration_since(since) < PICK_SETTLE {
                return;
            }
        }
        _ => {
            s.listen.pick_settling = Some((of, now));
            return;
        }
    }
    s.listen.picked_for = Some((of, now));
    let most: Vec<String> = artists(s)
        .iter()
        .filter_map(|&(i, k, _)| {
            let e = s.entries.get(i as usize)?;
            crate::library::credits(&e.artist).nth(usize::from(k)).map(str::to_owned)
        })
        .collect();
    let all: Vec<&str> = s.entries.iter().map(|e| &*e.artist).collect();
    let followed: Vec<String> = s.listen.online.follows.iter().map(|a| a.name.clone()).collect();
    let seeds = tastes(&all, &s.history, &followed, &most, 5);
    let entries = &s.entries;
    s.listen.online.pick(seeds, || entries.iter().map(|e| super::online::named(&e.title, &e.artist)).collect());
}

/// What [`suggest`] picks today, picked again only when the library, the song last played or the day changes.
/// They are left in the state; the page borrows them by taking them out for the frame and putting them back.
fn suggested(s: &mut State, want: usize) {
    let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
    let of = (s.entries.len(), s.history.first().copied().unwrap_or(u32::MAX), day, want);
    if s.listen.suggested.0 != of {
        let artists: Vec<&str> = s.entries.iter().map(|e| &*e.artist).collect();
        let picks = suggest(&artists, &s.history, day, want);
        s.listen.suggested = (of, picks);
    }
}

/// A count written on the stack.
struct Digits([u8; 20], usize);

impl Digits {
    fn text(&self) -> &str {
        std::str::from_utf8(&self.0[self.1..]).unwrap_or("")
    }
}

fn itoa(mut n: usize) -> Digits {
    let mut d = Digits([0; 20], 20);
    loop {
        d.1 -= 1;
        d.0[d.1] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            return d;
        }
    }
}

/// `parts` joined in `buf`, so a line drawn each frame needs no allocation; one too long for it is cut short.
fn joined<'b>(buf: &'b mut [u8; 128], parts: &[&str]) -> &'b str {
    let mut at = 0;
    for part in parts {
        for c in part.chars() {
            let Some(to) = buf.get_mut(at..at + c.len_utf8()) else {
                return std::str::from_utf8(&buf[..at]).unwrap_or("");
            };
            c.encode_utf8(to);
            at += c.len_utf8();
        }
    }
    std::str::from_utf8(&buf[..at]).unwrap_or("")
}

/// Home: ways to start, a dial of covers (the songs last played first), and the artists with the most songs.
/// The page moves under a finger; `foot` of it lies behind the bars.
pub fn home(p: &mut Painter, s: &mut State, r: Rect, foot: f32, rise: f32) {
    s.listen.areas[SCROLL_HOME] = r;
    touch(s, r, Target::ListenScroll(SCROLL_HOME as u8));
    let pad = (r.w * 0.045).clamp(16.0, 28.0);
    let (x, w) = (r.x + pad, r.w - pad * 2.0);
    let top = r.y - s.listen.scroll[SCROLL_HOME].shown(p.scale()) + rise;
    let mut y = top + 16.0;
    p.text(x, y + 34.0, Style::new(34.0, Weight::Bold, TEXT), "Listen");
    let mut buf = [0u8; 128];
    let (songs, lists) = (itoa(s.shown.len()), itoa(s.playlists.len()));
    let count = match (s.shown.len(), s.playlists.len()) {
        (n, 0) => [songs.text(), if n == 1 { " song" } else { " songs" }, "", "", ""],
        (n, l) => [
            songs.text(),
            if n == 1 { " song" } else { " songs" },
            " \u{b7} ",
            lists.text(),
            if l == 1 { " list" } else { " lists" },
        ],
    };
    p.text(x, y + 58.0, Style::new(14.5, Weight::Regular, SOFT), joined(&mut buf, &count));
    // The way to the decks and the app's menu, when no bar over the player has them.
    let mut cx = x + w - 24.0;
    if r.y < 1.0 {
        let menu = (cx, y + 30.0);
        round(p, s, menu, 24.0, 0x20, key(K_PRESS, 44), Target::AppMenu);
        mark(p, Mark::More, menu, 9.5, TEXT);
        cx -= 56.0;
        let decks = (cx, y + 30.0);
        round(p, s, decks, 24.0, 0x20, key(K_PRESS, 45), Target::View(crate::state::View::Dj));
        mark(p, Mark::Wave, decks, 9.5, TEXT);
        cx -= 56.0;
    }
    // On the narrowest phones the title keeps its room: search is in the bar at the foot as well.
    let title = x + p.text_width(Style::new(34.0, Weight::Bold, TEXT), "Listen") + 8.0;
    if cx - 24.0 >= title {
        let find = (cx, y + 30.0);
        round(p, s, find, 24.0, 0x20, key(K_PRESS, 40), Target::ListenTab(LISTEN_SEARCH));
        mark(p, Mark::Search, find, 9.5, TEXT);
    }
    y += 80.0;
    let mut cx = x;
    cx += pill(p, s, (cx, y), (Mark::Play, "Play all", true), 41, Target::ListenAll) + 8.0;
    cx += pill(p, s, (cx, y), (Mark::Shuffle, "Shuffle", false), 42, Target::ListenShuffleAll) + 8.0;
    if let Some(n) = s.playlists.iter().position(|l| l.0 == LIKED)
        && cx + 110.0 < x + w
    {
        cx += pill(p, s, (cx, y), (Mark::HeartFull, LIKED, false), 43, Target::Shelf(crate::state::Shelf::Playlist(n)))
            + 8.0;
    }
    if !s.plays.all.is_empty() && cx + 120.0 < x + w {
        pill(p, s, (cx, y), (Mark::Clock, "History", false), 46, Target::ListenHistory);
    }
    y += 66.0;
    // The dial: the songs last played, up to three rows, then songs picked for the listener.
    let head = Style::new(21.0, Weight::Bold, TEXT);
    let gap = 12.0;
    let cols = (((w + gap) / (168.0 + gap)).floor() as usize).clamp(2, 6);
    // Kept on the stack: at most six columns of three rows.
    let (mut dial_at, mut dial_n) = ([0u32; 18], 0);
    for &i in &s.history {
        if dial_n == cols * 3 {
            break;
        }
        if (i as usize) < s.entries.len() && !dial_at[..dial_n].contains(&i) {
            dial_at[dial_n] = i;
            dial_n += 1;
        }
    }
    let dial = &dial_at[..dial_n];
    // Picked for the listener from what is streamed, by whom they play; the library's own only until those come.
    pick_streamed(s);
    let streamed = !s.listen.online.songs(browse::PICKS).is_empty();
    if !streamed {
        suggested(s, cols * 2);
    }
    let picks = if streamed { Vec::new() } else { std::mem::take(&mut s.listen.suggested.1) };
    let side = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let mut names = [(Rect::new(0.0, 0.0, 0.0, 0.0), 0u32); 18 + 12];
    let mut named_n = 0;
    for (from, name, tiles) in [(0, "Jump back in", dial), (64, "Picked for you", &picks[..])] {
        if tiles.is_empty() {
            continue;
        }
        p.text(x, y + 18.0, head, name);
        y += 34.0;
        for (n, &i) in tiles.iter().enumerate() {
            let t = Target::ListenPick(i);
            let cell =
                Rect::new(x + (n % cols) as f32 * (side + gap), y + (n / cols) as f32 * (side + gap), side, side);
            let size = s.listen.springs.press(key(K_TILE, from + n as u32), s.pressed(t), 0.93, BOUNCE);
            let tile = glass::scaled(cell, size);
            cover(p, s, i, tile, 18.0);
            if let Some(at) = names.get_mut(named_n) {
                *at = (tile, i);
                named_n += 1;
            }
            if cell.y + cell.h * 0.5 < r.y + r.h - foot {
                touch(s, cell, t);
            }
        }
        y += tiles.len().div_ceil(cols) as f32 * (side + gap) + 22.0;
    }
    if !streamed {
        s.listen.suggested.1 = picks;
    }
    // What is not the library's: those followed, then what the world is playing.
    s.listen.online.chart();
    s.hub.warm();
    let shelf = Shelf { of: FOLLOWED, most: 16, seen: (r.y, r.y + r.h), low: r.y + r.h - foot };
    if streamed {
        y = browse::head(p, x, y, "Picked for you");
        y = browse::tiles(p, s, Rect::new(x, y, w, 0.0), Shelf { of: browse::PICKS, most: 14, ..shelf }) + 10.0;
    }
    // Each shelf: of which, its name, and whether it holds songs, albums or artists.
    #[derive(Clone, Copy, PartialEq)]
    enum Holds {
        Songs,
        Albums,
        Artists,
    }
    // Each name in two parts, the second the country's name where one is known.
    let shelves = [
        (FOLLOWED, ["Following", ""], false, Holds::Artists),
        (browse::LOCAL, ["Trending in ", "Trending near you"], true, Holds::Songs),
        (browse::LOCAL, ["Top albums in ", "Top albums near you"], true, Holds::Albums),
        (browse::NEW, ["New releases", ""], false, Holds::Songs),
        (CHART, ["Trending worldwide", ""], false, Holds::Songs),
        (CHART, ["Top albums worldwide", ""], false, Holds::Albums),
        (CHART, ["Popular artists", ""], false, Holds::Artists),
    ];
    for (of, [first, near], local, holds) in shelves {
        let online = &s.listen.online;
        let country = online.local.0.as_str();
        let parts = match (local, country.is_empty()) {
            (false, _) => [first, ""],
            (true, true) => [near, ""],
            (true, false) => [first, country],
        };
        let mut buf = [0u8; 128];
        let name = joined(&mut buf, &parts);
        let any = match holds {
            Holds::Songs => !online.songs(of).is_empty(),
            Holds::Albums => !online.records(of).is_empty(),
            Holds::Artists => !online.artists(of).is_empty(),
        };
        if any {
            y = browse::head(p, x, y, name);
            let at = Rect::new(x, y, w, 0.0);
            y = match holds {
                Holds::Songs => browse::tiles(p, s, at, Shelf { of, most: 14, ..shelf }),
                Holds::Albums => browse::albums(p, s, at, Shelf { of, most: 8, ..shelf }),
                Holds::Artists => browse::avatars(p, s, at, Shelf { of, ..shelf }),
            } + 10.0;
        }
    }
    if has_artists(s) {
        p.text(x, y + 18.0, head, "In your library");
        y = artist_cards(p, s, Rect::new(x, y + 34.0, w, r.y + r.h - foot), 0);
    }
    // Each tile's name on a shade over its cover's foot, drawn once the covers are down.
    p.layer();
    for &(tile, i) in &names[..named_n] {
        let Some(e) = s.entries.get(i as usize) else { continue };
        let Some((shade, named)) = name_band(tile, r.y) else { continue };
        p.gradient(tile.x, shade, tile.w, tile.y + tile.h - shade, 18.0, fade(BLACK, 0), fade(BLACK, 0xc8), 0.0, 0);
        if named {
            let st = Style::new(14.5, Weight::Bold, TEXT);
            p.text_in(tile.x + 12.0, tile.y + tile.h - 13.0, tile.w - 24.0, st, &e.title);
        }
    }
    s.listen.scroll[SCROLL_HOME].max = (y - top + foot + 12.0 - r.h).max(0.0);
    // In the gap a pull opens over the page, as on History.
    let at = s.listen.scroll[SCROLL_HOME].at;
    super::refresher(p, s, (r.x + r.w * 0.5, r.y + rise + 30.0), at);
}

/// Where the shade under a tile's name begins and whether the name is written, for a page whose top is at `top`.
/// The names are drawn over everything, so one of a tile gone up under the bar over the page would lie on that
/// bar: its shade is kept below the page's top and its name left out once it would reach past it.
fn name_band(tile: Rect, top: f32) -> Option<(f32, bool)> {
    let foot = tile.y + tile.h;
    let shade = (tile.y + tile.h * 0.45).max(top);
    (foot - shade >= 4.0).then_some((shade, foot - 30.0 >= top))
}

/// The artists with the most songs as cards from `r`'s top, none touched below its foot; `from` tells their
/// springs from another page's. Returns where they end.
fn artist_cards(p: &mut Painter, s: &mut State, r: Rect, from: u32) -> f32 {
    const CARD: f32 = 78.0;
    let gap = 12.0;
    artists_ready(s);
    // Lent out for the frame and put back, so no copy of the list is made.
    let most = std::mem::take(&mut s.listen.artists.1);
    let across = if r.w > 620.0 { 4 } else { 2 };
    let cw = (r.w - gap * (across as f32 - 1.0)) / across as f32;
    for (n, &(i, k, count)) in most.iter().enumerate() {
        if s.entries.get(i as usize).is_none_or(|e| crate::library::credits(&e.artist).nth(usize::from(k)).is_none()) {
            continue;
        }
        let t = Target::ListenArtist(i, k);
        let cell =
            Rect::new(r.x + (n % across) as f32 * (cw + gap), r.y + (n / across) as f32 * (CARD + gap), cw, CARD);
        let size = s.listen.springs.press(key(K_CARD, from + n as u32), s.pressed(t), 0.95, SNAP);
        let card = glass::scaled(cell, size);
        // Clear glass with a breath of the artist's own colour, and a cover of theirs for a face.
        let face = card.h - 24.0;
        let (tx, tw) = (card.x + face + 24.0, card.w - face - 36.0);
        if let Some(name) =
            s.entries.get(i as usize).and_then(|e| crate::library::credits(&e.artist).nth(usize::from(k)))
        {
            let c = glass::named(name);
            p.gradient(card.x, card.y, card.w, card.h, 18.0, fade(c, 0x1c), fade(c, 0x06), 1.0, 0);
            glass::film(p, card, 18.0, 0x12, 1.0);
            p.text_in(tx, card.y + 35.0, tw, Style::new(16.0, Weight::Bold, TEXT), name);
        }
        cover(p, s, i, Rect::new(card.x + 12.0, card.y + 12.0, face, face), face * 0.5);
        let songs = crate::short::short(format_args!("{count} {}", if count == 1 { "song" } else { "songs" }));
        p.text_in(tx, card.y + 56.0, tw, Style::new(13.0, Weight::Semibold, fade(WHITE, 0xa8)), &songs);
        if cell.y + cell.h * 0.5 < r.h {
            touch(s, cell, t);
        }
    }
    let rows = most.len().div_ceil(across);
    s.listen.artists.1 = most;
    r.y + rows as f32 * (CARD + gap)
}

/// The library's songs the words find, found again only when the words or the library change.
fn local(s: &mut State) {
    let typed = s.listen.words.trim();
    // Asked by the words as typed: no copy of them is made in a frame where nothing changed.
    if s.listen.local.0 != typed || s.listen.local.1 != s.entries.len() {
        let found = ranked(&s.entries, typed);
        s.listen.local = (typed.to_owned(), s.entries.len(), found);
    }
}

/// The library's songs `typed` finds, the best first: those whose name starts with the words, then those with
/// them in the name, then those by an artist they are in.
pub(crate) fn ranked(entries: &[crate::library::Entry], typed: &str) -> Vec<u32> {
    let words = typed.trim().to_lowercase();
    let mut found: Vec<(u8, u32)> = Vec::new();
    if !words.is_empty() {
        for (i, e) in entries.iter().enumerate().skip(crate::state::SAMPLES.len()) {
            let title = e.title.to_lowercase();
            let rank = if title.starts_with(&words) {
                0
            } else if title.contains(&words) {
                1
            } else if e.artist.to_lowercase().contains(&words) {
                2
            } else {
                continue;
            };
            found.push((rank, i as u32));
        }
    }
    found.sort();
    found.into_iter().map(|f| f.1).collect()
}

/// A song as a row of the search: what stands for its cover is drawn by the caller in the square returned.
pub(crate) fn row(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    (title, by, end): (&str, &str, &str),
    k: u64,
    t: Target,
) -> Rect {
    let size = s.listen.springs.press(k, s.pressed(t), 0.96, SNAP);
    let dx = super::swiped(s, t, p.scale());
    super::swiped_under(p, r, dx, WHITE);
    let r = glass::scaled(Rect { x: r.x + dx, ..r }, size);
    if s.lit(t) {
        glass::film(p, r, 16.0, 0x18, 1.0);
    }
    let c = Rect::new(r.x + 8.0, r.y + 7.0, r.h - 14.0, r.h - 14.0);
    let x = c.x + c.w + 14.0;
    let ew = if end.is_empty() { 0.0 } else { p.text_width(Style::new(13.0, Weight::Regular, SOFT), end) + 14.0 };
    let w = r.x + r.w - x - 12.0 - ew;
    p.text_in(x, r.y + r.h * 0.5 - 3.0, w, Style::new(16.0, Weight::Semibold, TEXT), title);
    p.text_in(x, r.y + r.h * 0.5 + 17.0, w, Style::new(13.5, Weight::Regular, SOFT), by);
    if !end.is_empty() {
        p.text(r.x + r.w - ew - 2.0, r.y + r.h * 0.5 + 5.0, Style::new(13.0, Weight::Regular, SOFT), end);
    }
    c
}

/// Search: one field for everything. With no words, the songs last played and the artists; with words, the
/// library's songs they find, its artists, and the songs found online, each played by a tap.
pub fn search(p: &mut Painter, s: &mut State, r: Rect, foot: f32, pal: Palette) {
    const ROW: f32 = 68.0;
    const HEAD: f32 = 132.0;
    s.listen.areas[SCROLL_SEARCH] = r;
    touch(s, r, Target::ListenScroll(SCROLL_SEARCH as u8));
    let pad = (r.w * 0.045).clamp(16.0, 28.0);
    let (x, w) = (r.x + pad, r.w - pad * 2.0);
    let low = r.y + r.h - foot;
    let top = r.y + HEAD - s.listen.scroll[SCROLL_SEARCH].shown(p.scale());
    let mut y = top;
    let head = Style::new(21.0, Weight::Bold, TEXT);
    let seen = |y: f32| y + ROW > r.y + HEAD - 20.0 && y < r.y + r.h;
    let reach = |y: f32| y + ROW * 0.5 > r.y + HEAD && y + ROW * 0.5 < low;
    local(s);
    let typed = !s.listen.words.trim().is_empty();
    let mine: Vec<u32> = if typed {
        s.listen.local.2.iter().copied().take(6).collect()
    } else {
        let mut last: Vec<u32> = Vec::new();
        for &i in s.history.iter().filter(|&&i| (i as usize) < s.entries.len()) {
            if last.len() < 6 && !last.contains(&i) {
                last.push(i);
            }
        }
        last
    };
    if !mine.is_empty() {
        p.text(x, y + 18.0, head, if typed { "In your library" } else { "Played lately" });
        y += 32.0;
        for (n, &i) in mine.iter().enumerate() {
            let line = Rect::new(x - 8.0, y, w + 16.0, ROW);
            if seen(y)
                && let Some(e) = s.entries.get(i as usize)
            {
                let (title, by) =
                    (e.title.to_string(), if e.artist.is_empty() { &e.folder } else { &e.artist }.to_string());
                let t = Target::ListenPick(i);
                let what = super::what_of(mine.len(), &s.listen.words);
                let line = Rect { x: line.x + super::arriving(s, p.scale(), 3, what, n), ..line };
                let c = row(p, s, line, (&title, &by, ""), key(K_ROW, 500 + n as u32), t);
                cover(p, s, i, c, 11.0);
                if reach(y) {
                    touch(s, line, t);
                }
            }
            y += ROW;
        }
        y += 18.0;
    }
    if !typed {
        if has_artists(s) {
            p.text(x, y + 18.0, head, "Artists");
            y = artist_cards(p, s, Rect::new(x, y + 34.0, w, low), 100);
        }
    } else {
        // The artists of the songs found, each once, to see all of theirs.
        let mut by: Vec<(u32, String)> = Vec::new();
        for &i in &s.listen.local.2 {
            if by.len() == 4 {
                break;
            }
            let Some(artist) = crate::library::credits(&s.entries[i as usize].artist).next() else { continue };
            if !by.iter().any(|b| b.1.eq_ignore_ascii_case(artist)) {
                by.push((i, artist.to_owned()));
            }
        }
        if !by.is_empty() {
            let mut cx = x;
            for (n, (i, name)) in by.iter().enumerate() {
                let t = Target::ListenArtist(*i, 0);
                let st = Style::new(14.0, Weight::Bold, TEXT);
                let cw = (p.text_width(st, name) + 34.0).min(w);
                if cx + cw > x + w {
                    break;
                }
                let chip = glass::scaled(Rect::new(cx, y, cw, 38.0), press(s, key(K_PRESS, 60 + n as u32), t));
                glass::film(p, chip, 19.0, 0x1e, 1.0);
                p.text_in(chip.x + 15.0, chip.y + 24.0, chip.w - 30.0, st, name);
                if reach(y - 15.0) {
                    touch(s, Rect::new(cx, y, cw, 38.0), t);
                }
                cx += cw + 8.0;
            }
            y += 38.0 + 22.0;
        }
        let words = s.listen.words.trim().to_owned();
        let shelf = Shelf { of: FOUND, most: 6, seen: (r.y + HEAD - 20.0, r.y + r.h), low };
        let f = &s.listen.online.found;
        let (asked, artists, songs) = (f.words == words, !f.artists.is_empty(), !f.songs.is_empty());
        let (getting, more, any) = (f.getting, f.more(), f.any);
        if asked && artists {
            y = browse::head(p, x, y, "Artists");
            y = browse::avatars(p, s, Rect::new(x, y, w, 0.0), shelf) + 8.0;
        }
        if asked && songs {
            y = browse::head(p, x, y, "Songs");
            y = browse::rows(p, s, Rect::new(x, y, w, 0.0), Shelf { most: usize::MAX, ..shelf }, pal.lit) + 8.0;
        }
        // The list goes on as far as any service has more: the next pages are asked for as its end comes near.
        if asked && more && y < r.y + r.h * 2.5 {
            s.listen.online.more();
        }
        if !asked || getting {
            let dots = ".".repeat(1 + (s.listen.springs.clock * 3.0) as usize % 3);
            p.text(x, y + 22.0, Style::new(14.5, Weight::Regular, SOFT), &format!("Looking{dots}"));
            y += 40.0;
        } else if any && !songs && !artists {
            p.text(x, y + 22.0, Style::new(14.5, Weight::Regular, SOFT), "Nothing found online for that.");
            y += 40.0;
        }
    }
    s.listen.scroll[SCROLL_SEARCH].max = (y - top + HEAD + foot + 12.0 - r.h).max(0.0);
    let at = s.listen.scroll[SCROLL_SEARCH].at;
    super::refresher(p, s, (r.x + r.w * 0.5, r.y + HEAD + 30.0), at);
    // The head over the rows that go under it: the page's name and the field.
    p.layer();
    super::head_over(p, r, r.y + HEAD, pal);
    p.text(x, r.y + 50.0, Style::new(34.0, Weight::Bold, TEXT), "Search");
    let field = Rect::new(x, r.y + 66.0, w, 48.0);
    let (words, on) = (s.listen.words.clone(), s.listen.typing);
    let ask =
        Field { hint: "Songs, artists, anything", focus: Target::ListenField, wipe: Target::ListenWipe, wipe_key: 59 };
    glass_field(p, s, field, &words, on, &ask, pal);
}

/// What a glass search field says with nothing typed, and what its touches do.
pub(super) struct Field {
    pub(super) hint: &'static str,
    pub(super) focus: Target,
    pub(super) wipe: Target,
    pub(super) wipe_key: u32,
}

/// A search field of the player's glass: a lens, the words typed with their end in sight and a caret while
/// typing, and a round button that wipes them.
pub(super) fn glass_field(p: &mut Painter, s: &mut State, field: Rect, words: &str, on: bool, f: &Field, pal: Palette) {
    let r = field.h * 0.5;
    glass::pane(p, field, r, pal.glow, 1.0);
    glass::film(p, field, r, if on { 0x30 } else { 0x1e }, 1.0);
    mark(p, Mark::Search, (field.x + r, field.y + r), 8.0, if on { TEXT } else { SOFT });
    let st = Style::new(16.0, Weight::Regular, TEXT);
    let (tx, base) = (field.x + r + 20.0, field.y + r + 6.0);
    let room = field.w - (tx - field.x) - 46.0;
    if on {
        s.field_xs.clear();
    }
    if words.is_empty() {
        p.text_in(tx, base, room, Style { colour: SOFT, ..st }, f.hint);
        if on {
            p.rect(tx, field.y + r - 10.0, 2.0, 20.0, 1.0, pal.lit);
            s.field_xs.push(tx);
            s.field_from = 0;
        }
    } else {
        // Where each letter starts in the words, and where they end: pieces are measured where they stand.
        let offs: Vec<usize> = words.char_indices().map(|(b, _)| b).chain([words.len()]).collect();
        let count = offs.len() - 1;
        let width = |p: &Painter, a: usize, b: usize| p.text_width(st, &words[offs[a]..offs[b]]);
        // As much as fits, from far enough along that the caret is in sight.
        let at = if on { s.caret.at.min(count) } else { count };
        let mut from = 0;
        while from < at && width(p, from, at) > room {
            from += 1;
        }
        let mut to = count;
        while to > at && width(p, from, to) > room {
            to -= 1;
        }
        let xs: Vec<f32> = (from..=to).map(|i| tx + width(p, from, i)).collect();
        if on {
            let (a, b) = s.caret.range();
            let (a, b) = (a.clamp(from, to) - from, b.clamp(from, to) - from);
            if a < b {
                p.rect(xs[a] - 1.0, field.y + r - 12.0, xs[b] - xs[a] + 2.0, 24.0, 4.0, fade(pal.lit, 0x60));
            } else {
                p.rect(xs[at - from] - 1.0, field.y + r - 10.0, 2.0, 20.0, 1.0, pal.lit);
            }
        }
        p.text(tx, base, st, &words[offs[from]..offs[to]]);
        if on {
            s.field_xs = xs;
            s.field_from = from;
        }
        let wipe = (field.x + field.w - r, field.y + r);
        round(p, s, wipe, 15.0, 0x1c, key(K_PRESS, f.wipe_key), f.wipe);
        mark(p, Mark::Close, wipe, 5.0, TEXT);
    }
    touch(s, Rect::new(field.x, field.y, field.w - 46.0, field.h), f.focus);
}

/// The library: its name and the search over a list of songs, each with its cover, the one playing lit. A tap
/// plays a song; held, the player's menu for it opens.
/// The name of the list the library shows, as the Lists page has it.
fn shelf_name(s: &State) -> Option<String> {
    use crate::state::Shelf;
    match s.shelf {
        Shelf::Playlist(n) => s.playlists.get(n).map(|l| l.0.clone()),
        Shelf::Tag(n) => s.tags.get(n).map(|l| l.0.clone()),
        Shelf::Genre(n) => s.genres.get(n).map(|l| l.0.to_string()),
        Shelf::History => Some("History".into()),
        Shelf::Recordings => Some("Recordings".into()),
        Shelf::Tracks | Shelf::Folder(_) | Shelf::Stage(_) => None,
    }
}

/// A library page row's height.
const ROW: f32 = 68.0;

/// What every row of the library page is drawn with.
struct Look {
    pad: f32,
    pal: Palette,
    playing: Option<u32>,
    on: bool,
    clock: f32,
    what: u64,
    /// Whether the rows have handles to be moved by.
    grip: bool,
}

/// Row `n` of the library page at `y`; false when there is no such row.
fn lib_row(p: &mut Painter, s: &mut State, r: Rect, n: usize, y: f32, look: &Look) -> bool {
    let &Look { pad, pal, playing, on, clock, what, grip } = look;
    let i = match s.listen_row(n) {
        Some(crate::state::ListRow::Song(i)) => i,
        Some(crate::state::ListRow::Net(k)) => {
            let x = r.x + super::arriving(s, p.scale(), 2, what, n);
            let right = if grip { 40.0 } else { 0.0 };
            net_row(p, s, Rect::new(x, y, r.w - right, ROW), pad, k as usize);
            if grip {
                handle(p, s, r, y, n);
            }
            return true;
        }
        None => return false,
    };
    let dx = super::swiped(s, Target::ListenSong(i), p.scale());
    super::swiped_under(p, Rect::new(r.x + 8.0, y, r.w - 16.0, ROW), dx, pal.lit);
    let full = r;
    let r =
        Rect { x: r.x + dx + super::arriving(s, p.scale(), 2, what, n), w: r.w - if grip { 40.0 } else { 0.0 }, ..r };
    let lit = playing == Some(i);
    if lit {
        glass::film(p, Rect::new(r.x + 8.0, y + 2.0, r.w - 16.0, ROW - 4.0), 14.0, 0x1a, 1.0);
    }
    cover(p, s, i, Rect::new(r.x + pad, y + 8.0, ROW - 16.0, ROW - 16.0), 11.0);
    if grip {
        handle(p, s, full, y, n);
    }
    let Some(e) = s.entries.get(i as usize) else { return true };
    let x = r.x + pad + ROW - 4.0;
    let w = r.x + r.w - x - pad - if lit { 30.0 } else { 0.0 };
    let ink = if lit { mix(pal.lit, WHITE, 0.3) } else { TEXT };
    p.text_in(x, y + 30.0, w, Style::new(16.0, Weight::Semibold, ink), &e.title);
    let by = if e.artist.is_empty() { &e.folder } else { &e.artist };
    let by = match s.genre_of(&crate::state::key_of(e)) {
        Some(g) => format!("{by} \u{b7} {g}"),
        None => by.to_string(),
    };
    p.text_in(x, y + 50.0, w, Style::new(13.5, Weight::Regular, SOFT), &by);
    if lit {
        glass::bars(p, (r.x + r.w - pad - 12.0, y + ROW * 0.5), clock, on, pal.lit);
    }
    true
}

/// The handle at the right of a playlist's row `n`: three short lines, carried to move the row.
fn handle(p: &mut Painter, s: &mut State, r: Rect, y: f32, n: usize) {
    let t = Target::ListenGrip(n as u16);
    let c = (r.x + r.w - 30.0, y + ROW * 0.5);
    let ink = if s.pressed(t) || s.list_held.is_some_and(|h| h.0 == n) { WHITE } else { SOFT };
    for d in [-5.0, 0.0, 5.0] {
        p.rect(c.0 - 8.0, c.1 + d - 1.0, 16.0, 2.0, 1.0, ink);
    }
    hit(s, Rect::new(c.0 - 22.0, y + 4.0, 44.0, ROW - 8.0), t);
}

pub fn library(p: &mut Painter, s: &mut State, r: Rect, foot: f32, pal: Palette) {
    /// The strip the rows start under, as the DJ's library has its column heads: how many songs, and playing them.
    const STRIP: f32 = 30.0;
    let pad = (r.w * 0.045).clamp(16.0, 28.0);
    let search = Rect::new(r.x + pad, r.y + 66.0, r.w - pad * 2.0, 48.0);
    let list = Rect::new(r.x, search.y + search.h + 8.0, r.w, r.y + r.h - foot - search.y - search.h - 8.0);
    s.row_h = ROW;
    s.library = list;
    hit(s, list, Target::Library);
    // A fling carries the list on; at rest its place is whatever the library was last moved to.
    let rows = s.listen_rows();
    let fling = &mut s.listen.scroll[SCROLL_LIBRARY];
    fling.max = (rows as f32 * ROW - (list.h - STRIP)).max(0.0);
    if fling.busy() {
        s.scroll = fling.at.max(0.0);
    } else {
        fling.at = s.scroll;
    }
    let playing = s.listen_live().and_then(|d| s.listen_index(d));
    let on = s.listen_live().is_some_and(|d| s.telemetry.decks[d].playing);
    let top = list.y + STRIP;
    // Pulled down past its top, the rows follow the finger and the gap shows the mark.
    let pulled = (-s.listen.scroll[SCROLL_LIBRARY].at).max(0.0);
    let first = (s.scroll / ROW).floor().max(0.0) as usize;
    let what = super::what_of(rows, s.shelf);
    let clock = s.listen.springs.clock;
    s.genres_ready();
    s.scroll_drawn = super::motion::snap(s.scroll - pulled, p.scale());
    // On a playlist in its own order each row has a handle: carried by it, a row follows the finger and the others
    // part where it would land.
    let movable = s.playlist_movable();
    let held = s.list_held.filter(|h| movable && h.0 < rows);
    let slot = held.map(|h| s.list_slot(h.1));
    let look = Look { pad, pal, playing, on, clock, what, grip: movable };
    for n in first..rows {
        let y = top + n as f32 * ROW - s.scroll_drawn;
        if y > r.y + r.h {
            break;
        }
        if held.is_some_and(|h| h.0 == n) {
            continue;
        }
        let k = key(super::K_ROW, 70_000 + (n % 1024) as u32);
        let shift = match (held, slot) {
            (Some((from, _)), Some(to)) if from < n && n <= to => -ROW,
            (Some((from, _)), Some(to)) if to <= n && n < from => ROW,
            _ => 0.0,
        };
        let shift = if held.is_some() {
            s.listen.springs.px(k, shift, SNAP)
        } else {
            if movable {
                s.listen.springs.set(k, 0.0);
            }
            0.0
        };
        if !lib_row(p, s, r, n, y + shift, &look) {
            break;
        }
    }
    if let Some((n, at)) = held {
        // The row carried, lifted over the others.
        p.layer();
        let y = at - ROW * 0.5;
        p.glow(r.x + 14.0, y + 10.0, r.w - 28.0, ROW - 8.0, 14.0, 24.0, fade(BLACK, 0x80));
        glass::film(p, Rect::new(r.x + 8.0, y + 2.0, r.w - 16.0, ROW - 4.0), 14.0, 0x2a, 1.0);
        lib_row(p, s, r, n, y, &look);
    }
    super::refresher(p, s, (r.x + r.w * 0.5, top + 30.0), -pulled);
    // The head over the rows that go under it.
    p.layer();
    super::head_over(p, r, top + 8.0, pal);
    let theirs = s.query.strip_prefix(crate::library::BY).and_then(|q| q.split_once('"')).map(|q| q.0.to_owned());
    // A list opened from the Lists page is a page of its own: its name, and the way back to them.
    let opened = s.listen_list.then(|| shelf_name(s)).flatten();
    let name = theirs.as_deref().or(opened.as_deref()).unwrap_or("Library");
    let mut tx = r.x + pad;
    if s.listen_list {
        let back = (tx + 20.0, r.y + 34.0);
        round(p, s, back, 20.0, 0x26, key(K_PRESS, 91), Target::ListenListBack);
        mark(p, Mark::Back, back, 8.0, TEXT);
        tx += 52.0;
    }
    p.text_in(tx, r.y + 46.0, r.x + r.w - pad - tx, Style::new(34.0, Weight::Bold, TEXT), name);
    let (words, on) = (s.query.clone(), s.search_focus);
    let ask =
        Field { hint: "Find in your library", focus: Target::SearchFocus, wipe: Target::SearchClear, wipe_key: 58 };
    glass_field(p, s, search, &words, on, &ask, pal);
    let count = match rows {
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

/// An online song on a playlist, drawn from what was kept of it when it was put there: its cover once had, its
/// names and its length.
fn net_row(p: &mut Painter, s: &mut State, r: Rect, pad: f32, n: usize) {
    let dx = super::swiped(s, Target::ListenNet(n as u16), p.scale());
    super::swiped_under(p, Rect::new(r.x + 8.0, r.y, r.w - 16.0, r.h), dx, WHITE);
    let r = Rect { x: r.x + dx, ..r };
    let Some(k) = s.net_songs.get_mut(n) else { return };
    // Lent out while drawn, so nothing of it is copied.
    let f = std::mem::take(&mut k.1);
    let field = |n: usize| f.get(n).map_or("", String::as_str);
    let art = Rect::new(r.x + pad, r.y + 8.0, r.h - 16.0, r.h - 16.0);
    super::browse::picture(p, s, field(3), art, 11.0, field(0));
    let x = r.x + pad + r.h - 4.0;
    let time = field(4);
    let tw = if time.is_empty() { 0.0 } else { p.text_width(Style::new(12.0, Weight::Regular, SOFT), time) + 12.0 };
    let w = (r.x + r.w - x - pad - tw).max(0.0);
    p.text_in(x, r.y + 30.0, w, Style::new(16.0, Weight::Semibold, TEXT), field(0));
    p.text_in(x, r.y + 50.0, w, Style::new(13.5, Weight::Regular, SOFT), field(1));
    if !time.is_empty() {
        p.text(r.x + r.w - pad - tw + 12.0, r.y + 40.0, Style::new(12.0, Weight::Regular, SOFT), time);
    }
    if let Some(k) = s.net_songs.get_mut(n) {
        k.1 = f;
    }
}

/// Lists: the library's shelves as the player's own rows (everything, what was played, the playlists, tags
/// and folders), each opening in Library.
pub fn lists(p: &mut Painter, s: &mut State, r: Rect, foot: f32, rise: f32) {
    use crate::state::Shelf;
    const ROW: f32 = 64.0;
    let pad = (r.w * 0.045).clamp(16.0, 28.0);
    p.text(r.x + pad, r.y + 42.0 + rise, Style::new(30.0, Weight::Bold, TEXT), "Lists");
    let all = s.entries.len().saturating_sub(crate::state::SAMPLES.len());
    let mut groups: Vec<(&str, Vec<ListRow>)> = Vec::new();
    let mut mine = vec![
        ("All songs".to_string(), format!("{all} songs"), Mark::Queue, Target::Shelf(Shelf::Tracks)),
        ("History".to_string(), plays(s.plays.all.len()), Mark::Clock, Target::ListenHistory),
    ];
    if s.mixes > 0 {
        mine.push((
            "Recordings".to_string(),
            format!("{} mixes", s.mixes),
            Mark::Wave,
            Target::Shelf(Shelf::Recordings),
        ));
    }
    groups.push(("Your music", mine));
    let mut lists: Vec<_> = s
        .playlists
        .iter()
        .enumerate()
        .map(|(n, (name, k))| {
            (name.clone(), format!("{} songs", k.len()), Mark::Disc, Target::Shelf(Shelf::Playlist(n)))
        })
        .collect();
    lists.push(("New playlist".to_string(), String::new(), Mark::Plus, Target::NewPlaylist));
    groups.push(("Playlists", lists));
    let tags: Vec<_> = s
        .tags
        .iter()
        .enumerate()
        .map(|(n, (name, k))| (name.clone(), format!("{} songs", k.len()), Mark::Heart, Target::Shelf(Shelf::Tag(n))))
        .collect();
    if !tags.is_empty() {
        groups.push(("Tags", tags));
    }
    for sv in s.hub.signed_in() {
        use crate::hub::Service;
        let n = Service::ALL.iter().position(|&x| x == sv).unwrap_or(0) as u8;
        let its = match sv {
            Service::YouTube => Mark::Tube,
            Service::Spotify => Mark::Rings,
            Service::SoundCloud => Mark::Cloud,
            Service::Mixcloud => Mark::Show,
            Service::Deezer => Mark::Blocks,
            Service::Tidal => Mark::Diamonds,
            Service::AppleMusic => Mark::Note,
            Service::Instagram => Mark::Lens,
            Service::Vk => Mark::Vee,
            Service::AmazonMusic => Mark::Smile,
            Service::Beatport => Mark::Ringed,
            Service::Audiomack => Mark::Bars,
            Service::Panik => Mark::Stem,
            Service::Bandcamp => Mark::Tent,
            Service::Audius => Mark::Peak,
            Service::HearThis => Mark::Spread,
            Service::Archive => Mark::Columns,
        };
        let rows = vec![
            (
                "Liked".to_owned(),
                format!("Songs you liked on {}", sv.title()),
                Mark::Heart,
                Target::ListenAccount(n, false),
            ),
            ("Playlists".to_owned(), format!("Your playlists on {}", sv.title()), its, Target::ListenAccount(n, true)),
        ];
        groups.push((sv.title(), rows));
    }
    let genres: Vec<_> = s
        .genres
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| !name.is_empty())
        .map(|(n, (name, k))| {
            (name.clone(), format!("{} songs", k.len()), Mark::of_genre(name), Target::Shelf(Shelf::Genre(n)))
        })
        .collect();
    if !genres.is_empty() {
        groups.push(("Genres", genres));
    }
    let folders: Vec<_> = s
        .tallies()
        .1
        .iter()
        .enumerate()
        .map(|(n, f)| (f.clone(), String::new(), Mark::Folder, Target::Shelf(Shelf::Folder(n))))
        .collect();
    if !folders.is_empty() {
        groups.push(("Folders", folders));
    }
    let bottom = r.y + r.h - foot;
    let area = Rect::new(r.x, r.y + 60.0, r.w, bottom - r.y - 60.0);
    s.listen.areas[SCROLL_LISTS] = area;
    hit(s, area, Target::ListenScroll(SCROLL_LISTS as u8));
    let start = r.y + 70.0 + rise;
    let drawn = s.listen.scroll[SCROLL_LISTS].shown(p.scale());
    let mut y = start - drawn;
    let mut n = 0u32;
    for (head, rows) in groups {
        if y >= area.y && y + 30.0 <= bottom {
            p.text(r.x + pad, y + 20.0, Style::new(13.0, Weight::Semibold, SOFT), &head.to_uppercase());
        }
        y += 30.0;
        for (title, by, m, t) in rows {
            // Only the rows wholly in sight are drawn and touched.
            if y < area.y || y + ROW > bottom {
                y += ROW;
                n += 1;
                continue;
            }
            let b = Rect::new(r.x + pad - 8.0, y, r.w - pad * 2.0 + 16.0, ROW - 4.0);
            let come = super::arriving(s, p.scale(), 4, 0, n as usize);
            let c = row(p, s, Rect { x: b.x + come, ..b }, (&title, &by, ""), key(K_ROW, 900 + n), t);
            // A service's lists all wear its colour; the others each their own name's.
            let of = if matches!(t, Target::ListenAccount(..)) { head } else { title.as_str() };
            glass::icon(p, c, glass::named(of), m);
            touch(s, b, t);
            y += ROW;
            n += 1;
        }
        y += 8.0;
    }
    s.listen.scroll[SCROLL_LISTS].max = (y + drawn - start + 12.0 - (bottom - start)).max(0.0);
    let at = s.listen.scroll[SCROLL_LISTS].at;
    super::refresher(p, s, (r.x + r.w * 0.5, start + 30.0), at);
}

fn plays(n: usize) -> String {
    match n {
        0 => "Nothing played yet".into(),
        1 => "1 play".into(),
        n => format!("{n} plays"),
    }
}

/// A row of Lists: its name, what it holds, its mark, and what touching it does.
type ListRow = (String, String, Mark, Target);

#[cfg(test)]
mod tests {
    #[test]
    fn lines_joined_on_the_stack_read_as_written_and_cut_whole() {
        let mut buf = [0u8; 128];
        assert_eq!(super::joined(&mut buf, &[super::itoa(1204).text(), " songs"]), "1204 songs");
        assert_eq!(super::itoa(0).text(), "0");
        let long = "\u{e9}".repeat(80);
        assert_eq!(super::joined(&mut buf, &["Trending in ", &long]).len(), 12 + 2 * 58);
    }

    #[test]
    fn a_tiles_name_never_lies_on_the_bar_over_the_page() {
        use super::name_band;
        let tile = |y: f32| super::Rect::new(20.0, y, 160.0, 160.0);
        // Whole on the page: the shade over its lower part, the name written.
        assert_eq!(name_band(tile(100.0), 50.0), Some((172.0, true)));
        // Half way under the bar: the shade begins at the page's top, the name still below it.
        assert_eq!(name_band(tile(-40.0), 50.0), Some((50.0, true)));
        // Its foot at the bar: the name would reach onto the bar and is left out, then the shade too.
        assert_eq!(name_band(tile(-95.0), 50.0), Some((50.0, false)));
        assert_eq!(name_band(tile(-108.0), 50.0), None);
        assert_eq!(name_band(tile(-400.0), 50.0), None);
        // A page with no bar over it is as it was.
        assert_eq!(name_band(tile(-40.0), 0.0), Some((32.0, true)));
    }

    #[test]
    fn picks_lead_with_the_artists_last_heard_and_leave_out_what_was_played() {
        let artists = ["Ana", "Ana", "Ana", "Ana", "Bo", "Cy & Ana", "Di", "Di"];
        let picks = super::suggest(&artists, &[0], 7, 4);
        assert_eq!(picks.len(), 4);
        assert!(!picks.contains(&0), "the song just played is not put forward again");
        let theirs = |i: &u32| artists[*i as usize].contains("Ana");
        assert!(picks[..2].iter().all(theirs), "the artist last heard comes first");
        assert!(picks.iter().filter(|&&i| artists[i as usize] == "Ana").count() <= 2, "two by one artist at most");
        assert_ne!(
            super::suggest(&artists, &[], 1, 8),
            super::suggest(&artists, &[], 2, 8),
            "another day, another pick"
        );
        assert!(super::suggest(&[], &[3], 1, 4).is_empty());
    }
}
