//! History: what was played, on the player and the decks, told by day and by sitting, the newest first. A tap
//! plays a song again, held its menu opens, along to the right it goes on the queue; pulled down past the top
//! the page looks again.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::glass::{self, Mark, Palette, SOFT, TEXT, WHITE, mark, mix};
use super::motion::{SNAP, key};
use super::pages::{Field, glass_field};
use super::{K_HISTORY, K_PRESS, SCROLL_HISTORY, blank, cover, pal_red, round, touch};
use crate::plays::{self, Day};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

const ROW: f32 = 68.0;
const DAY: f32 = 52.0;
const SITTING: f32 = 30.0;
/// Which plays the chips show, as they name them.
const SIDES: [&str; 3] = ["All", "Player", "Decks"];

/// A line of the page: a day's name, a sitting's head, or a play with the library's song for it if it has one.
#[derive(Debug, Clone)]
enum Line {
    Day(String),
    Sitting(String),
    Play(usize, Option<u32>),
}

impl Line {
    fn height(&self) -> f32 {
        match self {
            Line::Day(_) => DAY,
            Line::Sitting(_) => SITTING,
            Line::Play(..) => ROW,
        }
    }
}

/// The page's lines as last laid out, and what from: the plays' and library's state, the words, the side and day.
#[derive(Debug, Default)]
pub struct Laid {
    from: Option<(u64, usize, String, u8, u64)>,
    lines: Vec<Line>,
    shown: usize,
    /// How many songs were played, each counted once.
    songs: usize,
}

fn lay(s: &mut State) {
    let now = plays::now();
    let offset = plays::local_offset();
    let hour = (now as i64 + offset) as u64 / 3600;
    // Weighed in place: the search words are copied only when the page is laid out again, not every frame.
    let same = |f: &(u64, usize, String, u8, u64)| {
        (f.0, f.1, f.3, f.4) == (s.plays.rev, s.entries.len(), s.history_side, hour) && f.2 == s.query
    };
    if s.listen.history.from.as_ref().is_some_and(same) {
        return;
    }
    let of = (s.plays.rev, s.entries.len(), s.query.clone(), s.history_side, hour);
    let words: Vec<String> = s.query.split_whitespace().map(str::to_lowercase).collect();
    let side = s.history_side;
    let keep = |p: &plays::Play| {
        let on_side = match side {
            1 => !p.decks,
            2 => p.decks,
            _ => true,
        };
        let text = || format!("{} {}", p.title, p.artist).to_lowercase();
        on_side && (words.is_empty() || words.iter().all(|w| text().contains(w.as_str())))
    };
    let days: Vec<Day> = plays::days(&s.plays.all, keep, now, offset);
    let at: std::collections::HashMap<std::borrow::Cow<'_, str>, u32> =
        s.entries.iter().enumerate().map(|(i, e)| (crate::state::key_of(e), i as u32)).collect();
    // A kept song's file changes its ending when its opus takes the AAC's place: the play is still that song.
    let bare = |p: &str| std::path::Path::new(p).with_extension("");
    let by_stem: std::collections::HashMap<std::path::PathBuf, u32> =
        at.iter().filter(|(k, _)| !k.starts_with("sample:")).map(|(k, &i)| (bare(k), i)).collect();
    let find = |key: &str| at.get(key).or_else(|| by_stem.get(&bare(key))).copied();
    let (mut lines, mut shown) = (Vec::new(), 0);
    for d in days {
        lines.push(Line::Day(d.name));
        for t in d.sittings {
            let span = if t.to - t.from < 60 {
                plays::clock(t.from, offset)
            } else {
                format!("{}\u{2013}{}", plays::clock(t.from, offset), plays::clock(t.to, offset))
            };
            let songs = if t.plays.len() == 1 { "1 song".to_string() } else { format!("{} songs", t.plays.len()) };
            lines.push(Line::Sitting(format!("{} \u{b7} {span} \u{b7} {songs}", plays::part_of_day(t.from, offset))));
            shown += t.plays.len();
            lines.extend(t.plays.into_iter().map(|n| Line::Play(n, find(&s.plays.all[n].key))));
        }
    }
    let songs = s.plays.recent().len();
    s.listen.history = Laid { from: Some(of), lines, shown, songs };
}

pub fn page(p: &mut Painter, s: &mut State, r: Rect, foot: f32, pal: Palette) {
    let pad = (r.w * 0.045).clamp(16.0, 28.0);
    let (x, w) = (r.x + pad, r.w - pad * 2.0);
    let search = Rect::new(x, r.y + 78.0, w, 48.0);
    let chips = search.y + search.h + 12.0;
    let top = chips + 46.0;
    let bottom = r.y + r.h - foot;
    let area = Rect::new(r.x, top, r.w, bottom - top);
    s.listen.areas[SCROLL_HISTORY] = Rect::new(r.x, r.y, r.w, r.h);
    touch(s, area, Target::ListenScroll(SCROLL_HISTORY as u8));
    lay(s);
    let lines = std::mem::take(&mut s.listen.history.lines);
    let total: f32 = lines.iter().map(Line::height).sum();
    let at = s.listen.scroll[SCROLL_HISTORY].at;
    s.listen.scroll[SCROLL_HISTORY].max = (total + 24.0 - area.h).max(0.0);
    let mut y = top + 6.0 - s.listen.scroll[SCROLL_HISTORY].shown(p.scale());
    for line in &lines {
        let h = line.height();
        if y > bottom {
            break;
        }
        if y + h < top {
            y += h;
            continue;
        }
        match line {
            Line::Day(name) => {
                p.text_in(x, y + 38.0, w, Style::new(22.0, Weight::Bold, TEXT), name);
            }
            Line::Sitting(head) => {
                p.text_in(x, y + 19.0, w, Style::new(12.5, Weight::Semibold, SOFT), &head.to_uppercase());
            }
            &Line::Play(n, i) => {
                // Each play slides in once, as it first comes into sight.
                let row = Rect::new(r.x + 8.0, y, r.w - 16.0, ROW);
                let come = super::arriving(s, p.scale(), 1, super::what_of(lines.len(), &s.query), n);
                play_row(p, s, Rect { x: row.x + come, ..row }, (n, i), (top, bottom), pal);
            }
        }
        y += h;
    }
    let shown = s.listen.history.shown;
    s.listen.history.lines = lines;
    if shown == 0 {
        empty(p, s, Rect::new(x, top, w, bottom - top));
    }
    super::refresher(p, s, (r.x + r.w * 0.5, top + 30.0), at);
    // The head over the rows that go under it.
    p.layer();
    super::head_over(p, r, top + 8.0, pal);
    let back = (x + 20.0, r.y + 34.0);
    round(p, s, back, 20.0, 0x26, key(K_PRESS, 91), Target::ListenListBack);
    mark(p, Mark::Back, back, 8.0, TEXT);
    p.text_in(x + 52.0, r.y + 46.0, w - 160.0, Style::new(34.0, Weight::Bold, TEXT), "History");
    let n = s.plays.all.len();
    let tally = match (n, s.listen.history.songs) {
        (0, _) => String::new(),
        (1, _) => "1 play".to_string(),
        (n, 1) => format!("{n} plays of 1 song"),
        (n, k) => format!("{n} plays \u{b7} {k} songs"),
    };
    p.text_in(x + 52.0, r.y + 66.0, w - 160.0, Style::new(13.0, Weight::Regular, SOFT), &tally);
    if n > 0 {
        clear_button(p, s, (x + w, r.y + 18.0));
    }
    let words = s.query.clone();
    let ask =
        Field { hint: "Find in what you played", focus: Target::SearchFocus, wipe: Target::SearchClear, wipe_key: 92 };
    glass_field(p, s, search, &words, s.search_focus, &ask, pal);
    side_chips(p, s, Rect::new(x, chips, w.min(330.0), 34.0), pal);
}

/// A play: its cover, title and artist, when and how often, and a breath of glass under the one playing.
fn play_row(p: &mut Painter, s: &mut State, r: Rect, (n, i): (usize, Option<u32>), seen: (f32, f32), pal: Palette) {
    let Some(play) = s.plays.all.get(n).cloned() else { return };
    // A play whose file is gone is fetched again from its service where it came from one, else says why not.
    let t = Some(i.map_or(Target::HistoryPlay(n as u32), Target::ListenSong));
    let dx = t.map_or(0.0, |t| super::swiped(s, t, p.scale()));
    super::swiped_under(p, r, dx, pal.lit);
    // The finger keeps the row's own place: drawn aside or pressed smaller, the row must not let go of it.
    let home = r;
    let held = t.is_some_and(|t| s.pressed(t));
    let size =
        s.listen.springs.from(key(K_HISTORY, 20_000 + n as u32), 1.0, if held { 0.97 } else { 1.0 }, SNAP, 0.001);
    let r = glass::scaled(Rect { x: r.x + dx, ..r }, size);
    let playing = s.listen_live().and_then(|d| s.listen_index(d));
    let lit = i.is_some() && playing == i;
    let under = t.is_some_and(|t| s.lit(t));
    if lit || under {
        glass::film(p, Rect::new(r.x, r.y + 2.0, r.w, r.h - 4.0), 14.0, if under { 0x24 } else { 0x1a }, 1.0);
    }
    let pad = 8.0;
    let c = Rect::new(r.x + pad, r.y + 8.0, ROW - 16.0, ROW - 16.0);
    match i {
        Some(i) => cover(p, s, i, c, 11.0),
        None => blank(p, c, 11.0, &play.title),
    }
    let offset = plays::local_offset();
    let when = plays::clock(play.at, offset);
    let count = s.plays.count(&play.key);
    let times = match count {
        0 | 1 => String::new(),
        n => format!("{n} plays"),
    };
    let small = Style::new(12.5, Weight::Regular, SOFT);
    let ew = p.text_width(small, &when).max(p.text_width(small, &times)) + 10.0;
    let tx = c.x + c.w + 14.0;
    let room = r.x + r.w - tx - ew - 12.0 - if lit { 34.0 } else { 0.0 };
    if lit {
        let on = s.listen_live().is_some_and(|d| s.telemetry.decks[d].playing);
        glass::bars(p, (r.x + r.w - 12.0 - ew - 16.0, r.y + ROW * 0.5), s.listen.springs.clock, on, pal.lit);
    }
    // A song gone from the library is told of faintly.
    let ink = if lit {
        mix(pal.lit, WHITE, 0.3)
    } else if i.is_some() {
        TEXT
    } else {
        SOFT
    };
    p.text_in(tx, r.y + 30.0, room, Style::new(16.0, Weight::Semibold, ink), &play.title);
    let by = match (play.artist.is_empty(), play.decks) {
        (true, true) => "On the decks".to_string(),
        (true, false) => String::new(),
        (false, true) => format!("{} \u{b7} on the decks", play.artist),
        (false, false) => play.artist.clone(),
    };
    p.text_in(tx, r.y + 50.0, room, Style::new(13.5, Weight::Regular, SOFT), &by);
    let right = r.x + r.w - 12.0;
    p.text(right - p.text_width(small, &when), r.y + 30.0, small, &when);
    if !times.is_empty() {
        let st = Style::new(12.0, Weight::Semibold, mix(pal.lit, WHITE, 0.45));
        p.text(right - p.text_width(st, &times), r.y + 50.0, st, &times);
    }
    if let Some(t) = t
        && r.y >= seen.0 - 0.5
        && r.y + r.h <= seen.1 + 0.5
    {
        touch(s, home, t);
    }
}

/// Clear, which asks once more before it forgets every play.
fn clear_button(p: &mut Painter, s: &mut State, (right, y): (f32, f32)) {
    let ask = s.clear_ask;
    let label = if ask { "Clear all?" } else { "Clear" };
    let st = Style::new(13.0, Weight::Bold, if ask { WHITE } else { TEXT });
    let w = p.text_width(st, label) + 30.0;
    let grow = s.listen.springs.from(key(K_HISTORY, 1), w, w, SNAP, 0.1);
    let b = Rect::new(right - grow, y, grow, 32.0);
    let t = Target::HistoryClear;
    let b = glass::scaled(b, super::press(s, key(K_PRESS, 93), t));
    if ask {
        p.rect(b.x, b.y, b.w, b.h, b.h * 0.5, fade(pal_red(), 0xd0));
    } else {
        glass::film(p, b, b.h * 0.5, if s.pressed(t) { 0x38 } else { 0x1e }, 1.0);
    }
    p.text_in(b.x + 15.0, b.y + 21.0, b.w - 20.0, st, label);
    touch(s, b, t);
}

/// All, the player's or the decks' plays: chips with a lens that glides to the one chosen.
fn side_chips(p: &mut Painter, s: &mut State, r: Rect, pal: Palette) {
    let w = r.w / SIDES.len() as f32;
    let to = r.x + w * f32::from(s.history_side);
    let lens = s.listen.springs.from(key(K_HISTORY, 2), to, to, SNAP, 0.1);
    glass::film(p, r, r.h * 0.5, 0x12, 1.0);
    let b = Rect::new(lens, r.y, w, r.h);
    glass::pane(p, b, r.h * 0.5, pal.glow, 1.0);
    glass::film(p, b, r.h * 0.5, 0x30, 1.0);
    for (n, name) in SIDES.iter().enumerate() {
        let c = Rect::new(r.x + w * n as f32, r.y, w, r.h);
        let chosen = usize::from(s.history_side) == n;
        let st =
            Style::new(13.5, if chosen { Weight::Bold } else { Weight::Semibold }, if chosen { TEXT } else { SOFT });
        p.text(c.x + (c.w - p.text_width(st, name)) * 0.5, c.y + 22.0, st, name);
        hit(s, c, Target::HistorySide(n as u8));
    }
}

/// Nothing played, or nothing found: a mark of glass and a word on what fills the page.
fn empty(p: &mut Painter, s: &State, r: Rect) {
    let c = (r.x + r.w * 0.5, r.y + 90.0);
    glass::button(p, c, 40.0, WHITE, 0x14);
    mark(p, Mark::Clock, c, 15.0, SOFT);
    let (title, more) = if !s.plays.all.is_empty() {
        ("Nothing found", "Try other words, or show all plays.")
    } else {
        ("Nothing played yet", "Songs played here and on the decks show up here.")
    };
    for (text, y, st) in
        [(title, 168.0, Style::new(18.0, Weight::Bold, TEXT)), (more, 194.0, Style::new(14.0, Weight::Regular, SOFT))]
    {
        let tw = p.text_width(st, text).min(r.w);
        p.text_in(r.x + (r.w - tw) * 0.5, r.y + y, r.w, st, text);
    }
}
