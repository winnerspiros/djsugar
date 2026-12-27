//! Songs like the one playing, as a panel beside it (a sheet over it upright) that goes on as it is scrolled:
//! the playing song's own related songs first, then those of each song shown in turn, none twice.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_net::Hit;
use sugar_ui::{Painter, Style, Weight};

use super::glass::{self, BLACK, FAINT, Mark, NIGHT, Palette, SOFT, TEXT, WHITE, dim, mark, mix};
use super::motion::{SNAP, key};
use super::{K_ROW, SCROLL_ALIKE, round};
use crate::settings::Opt;
use crate::state::{State, Target};
use crate::sugar::{fade, hit as touch, mmss};

/// A row's height.
pub const ROW: f32 = 64.0;
/// The panel's head, over its rows.
const HEAD: f32 = 84.0;
/// How many rows from the end the next page is asked for.
pub const AHEAD: f32 = 6.0;
/// The most songs the list holds: past it, scrolling on asks nothing more.
pub const MOST: usize = 600;
/// An ask with no answer by then is given up, so the list goes on from the next song.
const GIVE_UP: Duration = Duration::from_secs(20);
/// Scrolled further down than this, a new song waits to replace the list until the list is back at its top.
pub const DEEP: f32 = ROW * 3.0;
/// The part of a wide window the panel takes.
pub const SIDE: f32 = 0.38;

/// The list of songs like the playing one, and where its paging stands.
#[derive(Debug, Default)]
pub struct Alike {
    pub open: bool,
    /// The song (`artist\ntitle`) the list is for.
    of: Option<String>,
    /// A newer song, held while the user browses down the last one's list.
    pending: Option<String>,
    pub songs: Vec<Hit>,
    /// Each song's length as shown, written once as its page comes.
    times: Vec<String>,
    seen: HashSet<String>,
    /// How many seeds have been asked: the song itself, then each song shown in order.
    seeded: usize,
    /// The seed whose related songs are awaited, and since when.
    waiting: Option<(String, Instant)>,
    /// Counted up for each new song, so its rows fade in afresh; the count last drawn.
    pub round: u32,
    pub drawn: u32,
}

/// The name a song is told apart by: its artist and its title as said.
fn said(artist: &str, title: &str) -> String {
    format!("{}\n{}", artist.trim().to_lowercase(), crate::related::song_key(title))
}

impl Alike {
    /// Whether the list is, or is about to be, for `artist`'s `title`.
    fn is_for(&self, artist: &str, title: &str) -> bool {
        let same = |k: &String| k.split_once('\n').is_some_and(|(a, t)| a == artist && t == title);
        self.pending.as_ref().map_or_else(|| self.of.as_ref().is_some_and(same), same)
    }

    /// The song playing now: a new one starts the list over, unless the user is `deep` in the list, where it
    /// waits until they are back at its top. Says whether the list started over.
    pub fn playing(&mut self, artist: &str, title: &str, deep: bool) -> bool {
        if self.is_for(artist, title) {
            return false;
        }
        let song = format!("{artist}\n{title}");
        if deep && self.of.is_some() {
            self.pending = Some(song);
            return false;
        }
        self.start(song);
        true
    }

    /// Back at the top: a song that waited takes the list. Says whether it did.
    pub fn at_top(&mut self) -> bool {
        match self.pending.take() {
            Some(song) => {
                self.start(song);
                true
            }
            None => false,
        }
    }

    fn start(&mut self, song: String) {
        self.songs.clear();
        self.times.clear();
        self.seen.clear();
        let (artist, title) = song.split_once('\n').unwrap_or(("", &song));
        self.seen.insert(said(artist, title));
        self.of = Some(song);
        self.pending = None;
        self.seeded = 0;
        self.waiting = None;
        self.round = self.round.wrapping_add(1);
    }

    /// The seed `n`: the song itself, then each song shown.
    fn seed(&self, n: usize) -> Option<String> {
        match n {
            0 => self.of.clone(),
            n => self.songs.get(n - 1).map(|h| format!("{}\n{}", h.artist, h.title)),
        }
    }

    /// The next song to ask the related songs of, when the list is empty or `near_end`; none while one is
    /// awaited. Asking it is noted with [`Self::asked`].
    pub fn want(&self, near_end: bool) -> Option<String> {
        if self.waiting.is_some() || self.songs.len() >= MOST || !(self.seeded == 0 || near_end) {
            return None;
        }
        self.seed(self.seeded)
    }

    pub fn asked(&mut self, seed: String) {
        self.seeded += 1;
        self.waiting = Some((seed, Instant::now()));
    }

    /// The seed awaited, if any.
    pub fn awaited(&self) -> Option<&str> {
        self.waiting.as_ref().map(|w| w.0.as_str())
    }

    /// Whether the awaited ask has gone on too long.
    pub fn overdue(&self) -> bool {
        self.waiting.as_ref().is_some_and(|w| w.1.elapsed() >= GIVE_UP)
    }

    /// The answer for the awaited seed: its songs not shown yet go on the end. Returns how many did.
    pub fn take(&mut self, hits: &[Hit]) -> usize {
        self.waiting = None;
        let before = self.songs.len();
        for h in hits {
            if self.songs.len() >= MOST {
                break;
            }
            if self.seen.insert(said(&h.artist, &h.title)) {
                self.times.push(if h.seconds > 0 { mmss(h.seconds as f32) } else { String::new() });
                self.songs.push(h.clone());
            }
        }
        self.songs.len() - before
    }

    /// The awaited seed gave nothing: the next one is asked on the next look.
    pub fn failed(&mut self) {
        self.waiting = None;
    }

    /// Song `n`'s length as shown; empty when unknown.
    pub fn time(&self, n: usize) -> &str {
        self.times.get(n).map_or("", String::as_str)
    }

    /// Whether more is on its way, or can still be asked.
    pub fn more(&self) -> bool {
        self.waiting.is_some() || (self.songs.len() < MOST && self.seeded <= self.songs.len())
    }
}

/// Where the panel lies in `r`, `k` of the way open: a column at the right of a wide window, a sheet risen over
/// an upright one.
pub fn place(r: Rect, k: f32, side: bool) -> Rect {
    if side {
        let w = (r.w * SIDE).clamp(300.0, 460.0).min(r.w);
        Rect::new(r.x + r.w - w * k, r.y, w, r.h)
    } else {
        let rise = r.h * 0.1;
        Rect::new(r.x, r.y + rise + (1.0 - k) * r.h, r.w, r.h - rise)
    }
}

/// The related songs in `area`, `k` of the way open; `edge` is whether it stands beside the player rather than
/// over it.
pub fn panel(p: &mut Painter, s: &mut State, area: Rect, pal: Palette, k: f32, edge: bool) {
    let sheet = Rect::new(area.x, crate::listen::motion::snap(area.y, p.scale()), area.w, area.h);
    let ground = mix(mix(pal.deep, NIGHT, 0.72), BLACK, 0.1);
    let corner = if edge { 0.0 } else { 26.0 };
    let head = |p: &mut Painter| {
        p.rect(sheet.x, sheet.y, sheet.w, HEAD, corner, ground);
        p.rect(sheet.x, sheet.y + HEAD - 28.0, sheet.w, 28.0, 0.0, ground);
    };
    if edge {
        // A soft shadow off its left edge parts it from the player.
        p.seam(sheet.x - 18.0, sheet.y, 18.0, sheet.h, fade(BLACK, (k * 90.0) as u32), fade(BLACK, (k * 90.0) as u32));
    }
    head(p);
    p.rect(sheet.x, sheet.y + HEAD, sheet.w, sheet.h - HEAD, 0.0, ground);
    let list = Rect::new(sheet.x, sheet.y + HEAD, sheet.w, (sheet.h - HEAD).max(0.0));
    s.listen.areas[SCROLL_ALIKE] = list;
    touch(s, sheet, Target::ListenScroll(SCROLL_ALIKE as u8));
    let at = s.listen.scroll[SCROLL_ALIKE].shown(p.scale());
    let n = s.listen.online.alike.songs.len();
    let calm = s.settings.on(Opt::Calm);
    // A new song's list fades in over where the last one was.
    let turn = s.listen.online.alike.round;
    if s.listen.online.alike.drawn != turn {
        s.listen.online.alike.drawn = turn;
        s.listen.springs.set(key(K_ROW, 60_000), 0.0);
    }
    let fresh = if calm { 1.0 } else { s.listen.springs.unit(key(K_ROW, 60_000), 1.0, SNAP) };
    let first = (at / ROW).floor().max(0.0) as usize;
    let last = (((at + list.h) / ROW).ceil().max(0.0) as usize).min(n);
    for i in first..last {
        let y = list.y + 4.0 + i as f32 * ROW - at;
        let t = Target::ListenOnline(super::browse::ALIKE, i as u16);
        let size = s.listen.springs.press(key(K_ROW, 40_000 + (i % 64) as u32), s.pressed(t), 0.97, SNAP);
        let row = glass::scaled(Rect::new(sheet.x + 10.0, y, sheet.w - 20.0, ROW - 4.0), size);
        let since = p.mark();
        if s.pressed(t) {
            p.rect(row.x, row.y, row.w, row.h, 14.0, fade(WHITE, 0x14));
        }
        let art = Rect::new(row.x + 6.0, row.y + 6.0, row.h - 12.0, row.h - 12.0);
        // Lent out while drawn, so its picture is asked for with no copy of its words.
        let h = std::mem::take(&mut s.listen.online.alike.songs[i]);
        let (title, artist) = (&h.title, &h.artist);
        super::browse::picture(p, s, &h.art, art, 9.0, title);
        let tx = art.x + art.w + 12.0;
        let tw =
            (row.x + row.w - tx - 14.0 - if s.listen.online.alike.time(i).is_empty() { 0.0 } else { 44.0 }).max(0.0);
        p.text_in(tx, row.y + 25.0, tw, Style::new(14.5, Weight::Semibold, TEXT), title);
        p.text_in(tx, row.y + 43.0, tw, Style::new(12.0, Weight::Regular, SOFT), artist);
        let time = s.listen.online.alike.time(i);
        if !time.is_empty() {
            let st = Style::new(11.5, Weight::Regular, FAINT);
            let w = p.text_width(st, time);
            p.text(row.x + row.w - 12.0 - w, row.y + 35.0, st, time);
        }
        s.listen.online.alike.songs[i] = h;
        touch(s, Rect::new(row.x, y.max(list.y), row.w, (y + ROW - 4.0).min(list.y + list.h) - y.max(list.y)), t);
        // Rows rise and fade in as they come up from the foot, each a little after the one before.
        let reach = 40.0 + (i % 3) as f32 * 6.0;
        let under = ((list.y + list.h - y - ROW * 0.5) / reach).clamp(0.0, 1.0);
        let r = if calm { 1.0 } else { under * under * (3.0 - 2.0 * under) };
        if r < 0.999 || fresh < 0.999 {
            p.fade_since(since, (0.0, (1.0 - r) * 12.0 + (1.0 - fresh) * 10.0), r * fresh);
        }
    }
    let foot = list.y + 4.0 + n as f32 * ROW - at;
    let more = s.listen.online.alike.more();
    if more && foot < list.y + list.h {
        // A small row at the end while the next songs come.
        let c = (sheet.x + sheet.w * 0.5, foot + ROW * 0.5);
        let t = s.listen.springs.clock;
        for d in 0..3 {
            let a = 0.35 + 0.65 * (0.5 + 0.5 * (t * 5.0 - d as f32 * 0.8).sin());
            let x = c.0 + (d as f32 - 1.0) * 12.0;
            p.rect(x - 3.0, c.1 - 3.0, 6.0, 6.0, 3.0, fade(WHITE, if calm { 0x90 } else { (a * 200.0) as u32 }));
        }
    } else if n == 0 && foot < list.y + list.h {
        crate::theme::centred(
            p,
            Rect::new(sheet.x, list.y + 24.0, sheet.w, 20.0),
            Style::new(12.5, Weight::Regular, SOFT),
            "Nothing like it found yet.",
        );
    }
    s.listen.scroll[SCROLL_ALIKE].max = ((n + usize::from(more)) as f32 * ROW + 40.0 - list.h).max(0.0);
    // The head over the rows that go under it.
    p.layer();
    head(p);
    if !edge {
        p.rect(sheet.x + (sheet.w - 38.0) * 0.5, sheet.y + 9.0, 38.0, 4.0, 2.0, fade(WHITE, 0x40));
    }
    p.text(sheet.x + 20.0, sheet.y + 48.0, Style::new(23.0, Weight::Bold, TEXT), "Related");
    let of = s.listen.online.alike.of.as_deref().and_then(|o| o.split_once('\n')).map_or("", |o| o.1);
    let note = if of.is_empty() { "Songs like the one playing".to_string() } else { format!("Like \"{of}\"") };
    p.text_in(sheet.x + 20.0, sheet.y + 68.0, sheet.w - 90.0, Style::new(12.0, Weight::Regular, SOFT), &note);
    let c = (sheet.x + sheet.w - 34.0, sheet.y + 42.0);
    let size = round(p, s, c, 20.0, 0x14, key(super::K_PRESS, 36), Target::ListenAlike);
    // Over the full-screen picture the panel reaches above the player's own bounds: its button is touched there.
    touch(s, Rect::new(c.0 - 22.0, c.1 - 22.0, 44.0, 44.0), Target::ListenAlike);
    mark(p, Mark::Close, c, 8.0 * size, dim(TEXT, k));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(artist: &str, title: &str) -> Hit {
        Hit {
            id: format!("{artist}-{title}"),
            title: title.into(),
            artist: artist.into(),
            seconds: 200,
            art: String::new(),
            isrc: None,
        }
    }

    #[test]
    fn the_song_itself_is_asked_first_then_each_song_shown_in_turn() {
        let mut a = Alike::default();
        assert!(a.playing("Ana", "Nana", false));
        assert_eq!(a.want(false).as_deref(), Some("Ana\nNana"));
        a.asked("Ana\nNana".into());
        assert_eq!(a.want(true), None, "nothing more while one is awaited");
        assert_eq!(a.take(&[hit("Bo", "One"), hit("Cy", "Two")]), 2);
        assert_eq!(a.want(false), None, "the next page waits until the end is near");
        assert_eq!(a.want(true).as_deref(), Some("Bo\nOne"));
        a.asked("Bo\nOne".into());
        a.failed();
        assert_eq!(a.want(true).as_deref(), Some("Cy\nTwo"), "a seed that failed is passed over");
    }

    #[test]
    fn a_song_is_shown_once_and_never_the_one_playing() {
        let mut a = Alike::default();
        a.playing("Ana", "Nana", false);
        a.asked("Ana\nNana".into());
        let got = a.take(&[hit("Bo", "One"), hit("ANA", "Nana"), hit("bo", "One"), hit("Bo", "One (Official Video)")]);
        assert_eq!(got, 1, "{:?}", a.songs);
        a.asked("Bo\nOne".into());
        assert_eq!(a.take(&[hit("Bo", "One"), hit("Dee", "Three")]), 1);
        assert_eq!(a.songs.len(), 2);
        assert_eq!((a.time(0), a.time(1), a.time(9)), ("3:20", "3:20", ""), "lengths are written as pages come");
    }

    #[test]
    fn a_new_song_starts_over_unless_the_user_is_browsing_down() {
        let mut a = Alike::default();
        a.playing("Ana", "Nana", false);
        a.asked("Ana\nNana".into());
        a.take(&[hit("Bo", "One")]);
        let round = a.round;
        assert!(!a.playing("Ana", "Nana", false), "the same song keeps its list");
        assert!(!a.playing("Bo", "One", true), "scrolled down, the list stays");
        assert_eq!(a.songs.len(), 1);
        assert!(!a.playing("Bo", "One", true), "and the waiting song is not taken twice");
        assert!(a.at_top());
        assert!(a.songs.is_empty() && a.round != round);
        assert_eq!(a.want(false).as_deref(), Some("Bo\nOne"));
        assert!(!a.at_top(), "nothing waits any more");
        assert!(a.playing("Cy", "Two", false));
        assert_eq!(a.want(false).as_deref(), Some("Cy\nTwo"));
    }

    #[test]
    fn the_list_stops_growing_at_its_most() {
        let mut a = Alike::default();
        a.playing("Ana", "Nana", false);
        a.asked("Ana\nNana".into());
        let many: Vec<Hit> = (0..MOST + 50).map(|n| hit(&format!("Artist {n}"), "One")).collect();
        a.take(&many);
        assert_eq!(a.songs.len(), MOST);
        assert_eq!(a.want(true), None);
        assert!(!a.more());
    }

    #[test]
    fn the_panel_slides_in_from_the_right_or_rises_from_the_foot() {
        let r = Rect::new(0.0, 0.0, 1000.0, 600.0);
        assert_eq!(place(r, 0.0, true).x, 1000.0);
        let open = place(r, 1.0, true);
        assert!((open.x + open.w - 1000.0).abs() < 0.01 && open.w <= 460.0);
        assert!(place(r, 0.0, false).y >= 600.0);
        assert!((place(r, 1.0, false).y - 60.0).abs() < 0.01);
    }
}
