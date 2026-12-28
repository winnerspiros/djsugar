//! Karaoke's first page: the question in big words, the search, the party's card, the songs up next and the
//! songs to sing as covers.

use sugar_layout::Rect;
use sugar_ui::{Painter, Weight, rgb};

use super::Tap;
use super::look::*;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

const FIELD: u32 = rgb(0x13101c);
const WINE: u32 = rgb(0x2a1424);
const PLUM: u32 = rgb(0x1c1430);
const BLACK: u32 = rgb(0x000000);

/// A song shown as a cover: a song file or one of the library's entries, by place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    File(u16),
    Entry(u32),
}

/// The songs to show for what is typed: song files first, then the library's.
pub fn picks(s: &State) -> Vec<Pick> {
    let q = s.query.trim().to_lowercase();
    let k = &s.games.karaoke;
    let mut out: Vec<Pick> = k
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| q.is_empty() || format!("{} {}", f.song.title, f.song.artist).to_lowercase().contains(&q))
        .map(|(n, _)| Pick::File(n as u16))
        .collect();
    out.extend(s.shown.iter().take(400).map(|&i| Pick::Entry(i)));
    out
}

fn names_of(s: &State, pick: Pick) -> Option<(String, String, bool)> {
    match pick {
        Pick::File(n) => s
            .games
            .karaoke
            .files
            .get(usize::from(n))
            .map(|f| (f.song.title.clone(), f.song.artist.clone(), f.song.parts.len() > 1)),
        Pick::Entry(i) => s.entries.get(i as usize).map(|e| (e.title.to_string(), e.artist.to_string(), false)),
    }
}

/// The bar's height: the page scrolls under it.
pub const BAR: f32 = 56.0;

/// A cover's name, singer and file.
type Names<'a> = (&'a str, &'a str, Option<&'a std::path::Path>);

fn path_of(s: &State, pick: Pick) -> Option<std::path::PathBuf> {
    match pick {
        Pick::File(n) => s.games.karaoke.files.get(usize::from(n)).map(|f| f.audio.clone()),
        Pick::Entry(i) => match &s.entries.get(i as usize)?.source {
            crate::library::Source::File(p) => Some(p.to_path_buf()),
            crate::library::Source::Sample(_) => None,
        },
    }
}

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    ground(p, r, 0.0);
    // The light behind the page's head: under the covers, so the bar laid over it hides what it should.
    p.glow(r.x + r.w * 0.2, r.y - 160.0, r.w * 0.6, 260.0, 130.0, 120.0, fade(MAGENTA, 0x22));
    let narrow = r.w < 600.0;
    let pad = if narrow { 18.0 } else { 28.0 };
    let off = scrolled(s, p.scale());
    hit(s, Rect::new(r.x, r.y + BAR, r.w, r.h - BAR), tap(Tap::Scroll));
    let end = page(p, s, r, narrow, off) + off;
    s.games.karaoke.scroll.max = (end + 24.0 - (r.y + r.h)).max(0.0);
    // The bar over what scrolled under it, its foot fading into the page.
    p.layer();
    p.rect(r.x, r.y, r.w, BAR, 0.0, GROUND);
    p.gradient(r.x, r.y + BAR, r.w, 18.0, 0.0, GROUND, fade(GROUND, 0), 0.0, 0);
    hit(s, Rect::new(r.x, r.y, r.w, BAR), tap(Tap::Scroll));
    // The bar: the way back to the games, the brand, and the party.
    let back = Rect::new(r.x + 4.0, r.y + 4.0, TOUCH, TOUCH);
    let down = s.pressed(Target::Games(crate::games::Tap::Back));
    if down {
        p.disc(back.x + 24.0, back.y + 24.0, 20.0, RAISE2, RAISE2);
    }
    chevron_left(p, (back.x + 24.0, back.y + 24.0), 9.0, INK);
    hit(s, back, Target::Games(crate::games::Tap::Back));
    brand(p, back.x + back.w + 2.0, r.y + 28.0);
    let n = s.games.karaoke.singers.len();
    let label = format!("Party  {n}");
    let pw = p.text_width(st(13.0, Weight::Semibold, INK), &label) + 50.0;
    let party = Rect::new(r.x + r.w - pad - pw, r.y + 4.0, pw, TOUCH);
    let pdown = s.pressed(tap(Tap::Party(true)));
    p.outlined(party.x, party.y + 8.0, party.w, 32.0, 8.0, if pdown { RAISE2 } else { RAISE }, 1.0, LINE2);
    mic(p, (party.x + 18.0, party.y + 24.0), 11.0, INK);
    p.text(party.x + 32.0, party.y + 29.0, st(13.0, Weight::Semibold, INK), &label);
    hit(s, party, tap(Tap::Party(true)));
}

/// The page's scroll moved on by the time since the last frame: how far up the page is shown.
pub fn scrolled(s: &mut State, scale: f32) -> f32 {
    let now = crate::clock::now();
    let k = &mut s.games.karaoke;
    let dt = k.stepped.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32().min(0.05));
    k.stepped = Some(now);
    k.scroll.step(dt);
    k.scroll.shown(scale)
}

/// The page under the bar, moved up by `off`; says where it ends.
fn page(p: &mut Painter, s: &mut State, r: Rect, narrow: bool, off: f32) -> f32 {
    let pad = if narrow { 18.0 } else { 28.0 };

    let cw = (r.w - pad * 2.0).min(720.0);
    let x0 = r.x + (r.w - cw) * 0.5;
    let short = r.h < 560.0;
    let mut y = r.y - off
        + if narrow {
            76.0
        } else if short {
            72.0
        } else {
            104.0
        };
    let typing = s.search_focus || !s.query.is_empty();
    // The question, shrunk once something is being looked for.
    if !typing || !(narrow || short) {
        let hp = if narrow { 36.0 } else { (cw * 0.085).clamp(40.0, 62.0).min((r.h * 0.1).max(30.0)) };
        let big = st(hp, Weight::Bold, INK);
        p.text(x0, y + hp * 0.8, big, "What are we");
        y += hp * 1.05;
        let w = swept(p, x0, y + hp * 0.8, big, "singing", 0.0, 1.0);
        p.text(x0 + w + hp * 0.25, y + hp * 0.8, big, "tonight?");
        y += hp * 1.05 + if narrow || short { 20.0 } else { 30.0 };
    }
    // The search, its edge lit while typed in.
    let field = Rect::new(x0, y, cw, 56.0);
    s.find.field = field;
    p.glow(field.x, field.y, field.w, field.h, 14.0, if typing { 18.0 } else { 10.0 }, fade(VIOLET, 0x40));
    p.outlined(field.x, field.y, field.w, field.h, 14.0, FIELD, 1.5, fade(VIOLET, if typing { 0xc0 } else { 0x70 }));
    lens(p, (field.x + 24.0, field.y + 27.0), 14.0, MUTED);
    hit(s, field, Target::SearchFocus);
    let base = field.y + 34.0;
    if s.query.is_empty() {
        p.text_in(
            field.x + 46.0,
            base,
            field.w - 60.0,
            st(16.0, Weight::Regular, DIMMER),
            "Search any song or artist...",
        );
    } else {
        let qw = p.text_in(field.x + 46.0, base, field.w - 110.0, st(16.0, Weight::Regular, INK), &s.query);
        if s.search_focus {
            p.rect(field.x + 47.0 + qw, base - 15.0, 1.5, 19.0, 0.0, PINK);
        }
        let clear = Rect::new(field.x + field.w - TOUCH - 4.0, field.y + 4.0, TOUCH, TOUCH);
        cross(p, (clear.x + 24.0, clear.y + 24.0), 12.0, MUTED);
        hit(s, clear, Target::SearchClear);
    }
    y += field.h + 22.0;

    // The party's card, as a way into who sings and with what.
    if !typing {
        let c = Rect::new(x0, y, cw, 68.0);
        let cdown = s.pressed(tap(Tap::Party(true)));
        p.gradient(c.x, c.y, c.w, c.h, 14.0, fade(WINE, 0xd0), fade(PLUM, 0xc0), 1.0, fade(MAGENTA, 0x40));
        if cdown {
            p.rect(c.x, c.y, c.w, c.h, 14.0, RAISE);
        }
        let icon = Rect::new(c.x + 14.0, c.y + 16.0, 36.0, 36.0);
        across(p, icon, 9.0, PINK, MAGENTA);
        mic(p, (icon.x + 18.0, icon.y + 18.0), 13.0, WHITE);
        p.text(c.x + 64.0, c.y + 30.0, st(15.0, Weight::Bold, INK), "Party");
        let k = &s.games.karaoke;
        let phones = if k.room.is_some() { "phones join as mics" } else { "mics on this device" };
        let line = format!(
            "{} singer{} - {phones}. Pick who sings and test your mic.",
            k.singers.len(),
            if k.singers.len() == 1 { "" } else { "s" }
        );
        p.text_in(c.x + 64.0, c.y + 50.0, c.w - 140.0, st(12.5, Weight::Regular, MUTED), &line);
        p.text(c.x + c.w - 70.0, c.y + 40.0, st(13.0, Weight::Semibold, INK), "Open ->");
        hit(s, c, tap(Tap::Party(true)));
        y += c.h + 22.0;
    }
    if let Some(n) = s.games.karaoke.note.clone() {
        p.text_in(x0, y + 4.0, cw, st(13.0, Weight::Semibold, PINK), &n);
        y += 22.0;
    }

    // Up next: the queue, the first ready to sing.
    let queue = s.games.karaoke.queue.clone();
    if !queue.is_empty() {
        caps(p, x0, y + 10.0, "UP NEXT");
        y += 22.0;
        let rows = queue.len().min(if narrow { 2 } else { 3 });
        let names: Vec<String> = s.games.karaoke.singers.iter().map(|g| g.name.clone()).collect();
        for (i, t) in queue.iter().enumerate().take(rows) {
            let row = Rect::new(x0, y, cw, 60.0);
            p.outlined(row.x, row.y, row.w, row.h, 12.0, RAISE, 1.0, LINE);
            let (title, artist) = t.song.names();
            song_cover(p, s, Rect::new(row.x + 8.0, row.y + 8.0, 44.0, 44.0), 8.0, &title, t.song.path().as_deref());
            let who: Vec<&str> = t.singers.iter().filter_map(|&n| names.get(n).map(String::as_str)).collect();
            let tw = row.w - 64.0 - 150.0;
            p.text_in(row.x + 62.0, row.y + 26.0, tw, st(14.0, Weight::Semibold, INK), &title);
            let sub = if who.is_empty() { artist } else { format!("{artist} - {}", who.join(" & ")) };
            p.text_in(row.x + 62.0, row.y + 45.0, tw, st(12.0, Weight::Regular, MUTED), &sub);
            let sing = Rect::new(row.x + row.w - 140.0, row.y + 6.0, 84.0, TOUCH);
            if i == 0 {
                primary(p, s, sing, "Sing", Tap::Sing(0));
            } else {
                ghost(p, s, sing, "Sing", Tap::Sing(i as u8));
            }
            let x = Rect::new(row.x + row.w - TOUCH - 4.0, row.y + 6.0, TOUCH, TOUCH);
            round(p, s, x, Tap::Unqueue(i as u8), |p, c| cross(p, c, 12.0, MUTED));
            y += row.h + 8.0;
        }
        y += 14.0;
    }

    // Sung lately, then all the songs, as covers on pages.
    let recent = s.games.karaoke.recent.clone();
    if !typing && !recent.is_empty() {
        caps(p, x0, y + 10.0, "SUNG RECENTLY");
        y += 22.0;
        let (cols, tile) = grid(cw, narrow);
        for (i, song) in recent.iter().enumerate().take(cols) {
            let (title, artist) = song.names();
            let x = x0 + i as f32 * (tile + gap(narrow));
            tile_face(p, s, Rect::new(x, y, tile, tile), (&title, &artist, song.path().as_deref()), song.duet());
        }
        y += tile + 50.0;
    }
    if typing && !s.query.trim().is_empty() {
        y = streamed(p, s, x0, y, cw, narrow);
    }
    let all = picks(s);
    caps(p, x0, y + 10.0, if typing { "IN YOUR LIBRARY" } else { "SONGS TO SING" });
    let more = Rect::new(x0 + cw - 210.0, y - 14.0, 210.0, TOUCH);
    let qdown = s.pressed(tap(Tap::QueuePlaying));
    p.text(
        more.x + more.w
            - p.text_width(st(12.5, Weight::Semibold, if qdown { INK } else { PINK }), "+ The song on the deck"),
        y + 10.0,
        st(12.5, Weight::Semibold, if qdown { INK } else { PINK }),
        "+ The song on the deck",
    );
    hit(s, more, tap(Tap::QueuePlaying));
    y += 22.0;
    if all.is_empty() {
        let msg = if !s.games.karaoke.files_scanned {
            "Looking for songs..."
        } else if typing {
            "Nothing found. Try another word."
        } else {
            "No songs yet: add music folders, or song files with their audio beside them."
        };
        p.text_in(x0, y + 18.0, cw, st(14.0, Weight::Regular, MUTED), msg);
        return y + 40.0;
    }
    let (cols, tile) = grid(cw, narrow);
    let row_h = tile + 52.0;
    // Only the rows in sight are drawn and touched.
    let first = ((r.y - y) / row_h).floor().max(0.0) as usize * cols;
    for (n, pick) in all.iter().enumerate().skip(first) {
        let (cx, cy) = ((n % cols) as f32, (n / cols) as f32);
        let t = Rect::new(x0 + cx * (tile + gap(narrow)), y + cy * row_h, tile, tile);
        if t.y > r.y + r.h {
            break;
        }
        let Some((title, artist, duet)) = names_of(s, *pick) else { continue };
        let path = path_of(s, *pick);
        let (sing, queue) = match *pick {
            Pick::File(i) => (Tap::SingFile(i), Tap::QueueFile(i)),
            Pick::Entry(i) => (Tap::SingEntry(i), Tap::QueueEntry(i)),
        };
        let down = s.pressed(tap(sing));
        let shown = if down { Rect::new(t.x + 4.0, t.y + 4.0, t.w - 8.0, t.h - 8.0) } else { t };
        tile_face(p, s, shown, (&title, &artist, path.as_deref()), duet);
        hit(s, Rect::new(t.x, t.y, t.w, t.h + 46.0), tap(sing));
        // Queued, not sung now: the small plus on the corner.
        let q = Rect::new(t.x + t.w - TOUCH, t.y, TOUCH, TOUCH);
        let qd = s.pressed(tap(queue));
        p.disc(q.x + 28.0, q.y + 20.0, 13.0, fade(BLACK, if qd { 0xff } else { 0xb0 }), fade(BLACK, 0xb0));
        plus(p, (q.x + 28.0, q.y + 20.0), 11.0, WHITE);
        hit(s, q, tap(queue));
    }
    y + all.len().div_ceil(cols) as f32 * row_h
}

/// The songs every streaming service found for the words typed, as covers in a row; says where the row ends.
fn streamed(p: &mut Painter, s: &mut State, x0: f32, mut y: f32, cw: f32, narrow: bool) -> f32 {
    caps(p, x0, y + 10.0, "FROM THE STREAMING SERVICES");
    y += 22.0;
    let (cols, tile) = grid(cw, narrow);
    let hits: Vec<(String, String)> =
        s.hub.apart.hits.iter().take(cols * 2).map(|h| (h.title.clone(), h.artist.clone())).collect();
    if hits.is_empty() {
        let msg = if s.hub.apart.searching || s.games.karaoke.asked != s.query.trim() {
            "Searching..."
        } else {
            "Nothing found there"
        };
        p.text_in(x0, y + 18.0, cw, st(14.0, Weight::Regular, MUTED), msg);
        return y + 44.0;
    }
    let row_h = tile + 52.0;
    let getting = s.games.karaoke.fetch.as_ref().map(|f| f.0.clone());
    for (n, (title, artist)) in hits.iter().enumerate() {
        let t = Rect::new(x0 + (n % cols) as f32 * (tile + gap(narrow)), y + (n / cols) as f32 * row_h, tile, tile);
        let sing = Tap::SingHit(n as u16);
        let shown = if s.pressed(tap(sing)) { Rect::new(t.x + 4.0, t.y + 4.0, t.w - 8.0, t.h - 8.0) } else { t };
        p.glow(shown.x + 4.0, shown.y + 10.0, shown.w - 8.0, shown.h, 12.0, 18.0, fade(BLACK, 0xa0));
        let id = s.hub.apart.hits[n].id.clone();
        match s.hub.apart.thumbs.get(&id) {
            Some(art) => art.draw(p, shown, 10.0),
            None => cover(p, shown, 10.0, title),
        }
        if getting.as_deref() == Some(id.as_str()) {
            p.rect(shown.x, shown.y, shown.w, shown.h, 10.0, fade(BLACK, 0x90));
            let done = s.hub.fetching.iter().find(|f| f.0 == id).map_or(0.0, |f| f.2);
            let c = (shown.x + shown.w * 0.5, shown.y + shown.h * 0.5);
            spinner(p, c, 14.0, s.games.karaoke.frame, PINK);
            let pct = format!("{:.0}%", done * 100.0);
            centred(p, Rect::new(shown.x, c.1 + 22.0, shown.w, 16.0), st(12.0, Weight::Semibold, INK), &pct);
        }
        p.text_in(t.x, t.y + t.h + 20.0, t.w, st(13.5, Weight::Semibold, INK), title);
        p.text_in(t.x, t.y + t.h + 39.0, t.w, st(12.0, Weight::Regular, MUTED), artist);
        hit(s, Rect::new(t.x, t.y, t.w, t.h + 46.0), tap(sing));
    }
    y + hits.len().div_ceil(cols) as f32 * row_h + 10.0
}

fn gap(narrow: bool) -> f32 {
    if narrow { 14.0 } else { 26.0 }
}

/// Columns of covers across `cw`, and each cover's side.
fn grid(cw: f32, narrow: bool) -> (usize, f32) {
    let cols = ((cw / 150.0).round() as usize).clamp(2, 6);
    let cols = if narrow { 3 } else { cols };
    (cols, (cw - gap(narrow) * (cols - 1) as f32) / cols as f32)
}

/// A cover with its name and singer under it.
fn tile_face(p: &mut Painter, s: &mut State, t: Rect, (title, artist, path): Names, duet: bool) {
    p.glow(t.x + 4.0, t.y + 10.0, t.w - 8.0, t.h, 12.0, 18.0, fade(BLACK, 0xa0));
    song_cover(p, s, t, 10.0, title, path);
    p.text_in(t.x, t.y + t.h + 20.0, t.w, st(13.5, Weight::Semibold, INK), title);
    let mut x = t.x;
    if duet {
        let w = p.text_width(st(10.0, Weight::Bold, INK), "DUET") + 10.0;
        across(p, Rect::new(x, t.y + t.h + 27.0, w, 16.0), 4.0, PINK, VIOLET);
        p.text(x + 5.0, t.y + t.h + 39.0, st(10.0, Weight::Bold, WHITE), "DUET");
        x += w + 6.0;
    }
    p.text_in(x, t.y + t.h + 39.0, t.w - (x - t.x), st(12.0, Weight::Regular, MUTED), artist);
}
