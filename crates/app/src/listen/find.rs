//! The search over the full-screen video: a bar of glass sliding down from the top and the songs it finds under
//! it, the video, its words and related songs left as they are.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::glass::{self, BLACK, FAINT, Mark, Palette, SOFT, TEXT, WHITE, dim, mark};
use super::motion::{Feel, SNAP, key};
use super::{K_FIND, liquid};
use crate::settings::Opt;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

/// The bar's height, and a found song's row.
const BAR: f32 = 52.0;
const ROW: f32 = 60.0;
/// The most rows shown under the bar.
const MOST: usize = 8;
/// Opening settles in about 200 ms with barely a sway, closing in about 150 ms.
const OPEN: Feel = Feel(900.0, 0.9);
const CLOSE: Feel = Feel(2600.0, 1.0);

/// The bar and its songs over `win`, sliding in or away as the search opens or closes.
pub fn bar(p: &mut Painter, s: &mut State, win: Rect, pal: Palette) {
    let Some((open, _)) = s.listen.film_find else { return };
    let calm = s.settings.on(Opt::Calm) || djsugar_engine::background::heat() >= liquid::HOT;
    let to = if open { 1.0 } else { 0.0 };
    let k = if calm {
        s.listen.springs.set(key(K_FIND, 0), to);
        to
    } else {
        s.listen.springs.from(key(K_FIND, 0), 0.0, to, if open { OPEN } else { CLOSE }, 0.002)
    }
    .clamp(0.0, 1.0);
    if !open && k < 0.01 {
        s.listen.film_find = None;
        return;
    }
    p.layer();
    // What lies under it softens and darkens as the bar comes.
    p.frost(win.x, win.y, win.w, win.h, fade(BLACK, (k * 70.0) as u32));
    p.rect(win.x, win.y, win.w, win.h, 0.0, fade(BLACK, (k * 90.0) as u32));
    if open {
        hit(s, win, Target::ListenFindOff);
    }
    let w = (win.w - 32.0).min(560.0);
    let x = win.x + (win.w - w) * 0.5;
    let y = win.y + 16.0 - (1.0 - k) * (BAR + 24.0);
    let field = Rect::new(x, y, w, BAR);
    glass::pane(p, field, BAR * 0.5, pal.lit, k);
    mark(p, Mark::Search, (x + 26.0, y + BAR * 0.5), 8.0, dim(WHITE, k));
    let words = s.listen.words.clone();
    let base = y + BAR * 0.5 + 5.5;
    let tw = w - 64.0;
    if words.is_empty() {
        p.text_in(x + 48.0, base, tw, Style::new(15.0, Weight::Regular, dim(FAINT, k)), "Search songs and artists");
    } else {
        let ww = p.text_in(x + 48.0, base, tw, Style::new(15.0, Weight::Semibold, dim(TEXT, k)), &words);
        p.rect(x + 49.0 + ww, base - 14.0, 1.5, 18.0, 0.0, dim(pal.lit, k));
    }
    if open {
        hit(s, field, Target::ListenFindBar);
    }
    let shelf = super::browse::FOUND;
    let found = s.listen.online.songs(shelf);
    let room = ((win.y + win.h - y - BAR - 32.0) / ROW).floor().max(0.0) as usize;
    let rows: Vec<_> = found.iter().take(MOST.min(room)).cloned().collect();
    let asked = !words.trim().is_empty();
    if rows.is_empty() && !asked {
        return;
    }
    let list = Rect::new(x, y + BAR + 8.0, w, rows.len().max(1) as f32 * ROW + 8.0);
    glass::pane_with(p, list, 20.0, pal.lit, k);
    hit(s, list, Target::ListenFindBar);
    if rows.is_empty() {
        let says = if s.listen.online.waiting() { "Searching" } else { "Nothing found yet" };
        p.text_in(list.x + 20.0, list.y + 36.0, w - 40.0, Style::new(13.5, Weight::Regular, dim(SOFT, k)), says);
        return;
    }
    // Rows fade in each a little after the one above, down the list.
    let mut before = 1.0;
    for (i, h) in rows.iter().enumerate() {
        let t = Target::ListenOnline(shelf, i as u16);
        let to = if before > 0.35 { 1.0 } else { 0.0 };
        let a = if calm { 1.0 } else { s.listen.springs.from(key(K_FIND, 1 + i as u32), 0.0, to, SNAP, 0.002) };
        before = a;
        let a = a.clamp(0.0, 1.0) * k;
        let size = s.listen.springs.press(key(K_FIND, 100 + i as u32), s.pressed(t), 0.97, SNAP);
        let row =
            glass::scaled(Rect::new(list.x + 4.0, list.y + 4.0 + i as f32 * ROW + (1.0 - a) * 8.0, w - 8.0, ROW), size);
        if s.pressed(t) {
            p.rect(row.x, row.y, row.w, row.h, 14.0, fade(WHITE, 0x18));
        }
        let art = Rect::new(row.x + 8.0, row.y + 8.0, row.h - 16.0, row.h - 16.0);
        super::browse::picture(p, s, &h.art, art, 8.0, &h.title);
        let tx = art.x + art.w + 12.0;
        let tw = (row.x + row.w - tx - 12.0).max(0.0);
        p.text_in(tx, row.y + 26.0, tw, Style::new(14.5, Weight::Semibold, dim(TEXT, a)), &h.title);
        p.text_in(tx, row.y + 44.0, tw, Style::new(12.0, Weight::Regular, dim(SOFT, a)), &h.artist);
        if open {
            hit(s, row, t);
        }
    }
}
