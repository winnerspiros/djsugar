//! Listen: the app as a music player. The song playing large over colours taken from its cover, what plays next,
//! the library, songs found online and the lists, on the same decks and Automix the DJ uses underneath. Upright it
//! keeps its pages behind tabs along the foot; on its side the song playing stays on the left.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use crate::state::{LISTEN_LIBRARY, LISTEN_LISTS, LISTEN_NOW, LISTEN_ONLINE, LISTEN_QUEUE, State, Target, View};
use crate::sugar::{fade, hit, mmss};
use crate::theme;

const TEXT: u32 = rgb(0xf2f2f4);
const SOFT: u32 = rgb(0xb4b4bc);
/// The tabs' strip along the foot of the upright player.
const TABS: f32 = 54.0;
/// The bar of the song playing above the tabs, on the pages other than its own.
const BAR: f32 = 62.0;
/// A song's row in the library.
const ROW: f32 = 54.0;
/// The library's head above its rows: how many songs, and playing them all.
const HEAD: f32 = 30.0;
const PAGES: [(&str, u8); 5] = [
    ("Playing", LISTEN_NOW),
    ("Next", LISTEN_QUEUE),
    ("Library", LISTEN_LIBRARY),
    ("Online", LISTEN_ONLINE),
    ("Lists", LISTEN_LISTS),
];

/// The player in `r`, under the app's own bar.
pub fn listen(p: &mut Painter, s: &mut State, r: Rect) {
    let live = s.listen_live();
    let tint = tint(s, live);
    // The cover's colour fills the top and sinks into the dark, as light through tinted glass.
    p.gradient(r.x, r.y, r.w, r.h, 0.0, shade(tint, 0.55), theme::BACKDROP, 0.0, 0);
    if r.w > r.h * 1.05 {
        // On its side: the song playing on the left, a page of the rest on the right.
        let left = (r.w * 0.42).clamp(300.0, r.h * 1.1).min(r.w - 280.0).max(r.w * 0.38);
        playing(p, s, Rect::new(r.x, r.y, left, r.h), live, tint);
        let right = Rect::new(r.x + left, r.y, r.w - left, r.h);
        p.rect(right.x, right.y, right.w, right.h, 0.0, fade(theme::BACKDROP, 0xb8));
        if s.listen_tab == LISTEN_NOW {
            s.listen_tab = LISTEN_LIBRARY;
        }
        let strip = Rect::new(right.x, right.y, right.w, 44.0);
        tabs(p, s, strip, &PAGES[1..], tint, false);
        page(p, s, Rect::new(right.x, right.y + strip.h, right.w, right.h - strip.h), tint);
    } else {
        let body = Rect::new(r.x, r.y, r.w, r.h - TABS);
        if s.listen_tab == LISTEN_NOW {
            playing(p, s, body, live, tint);
        } else {
            let bar = Rect::new(r.x, body.y + body.h - BAR, r.w, BAR);
            p.rect(r.x, body.y, r.w, body.h - BAR, 0.0, fade(theme::BACKDROP, 0xb8));
            page(p, s, Rect::new(r.x, body.y, r.w, body.h - BAR), tint);
            now_bar(p, s, bar, live, tint);
        }
        tabs(p, s, Rect::new(r.x, r.y + r.h - TABS, r.w, TABS), &PAGES, tint, true);
    }
}

/// One of the pages besides the song playing.
fn page(p: &mut Painter, s: &mut State, r: Rect, tint: u32) {
    match s.listen_tab {
        LISTEN_QUEUE => crate::sugar::side_auto(p, s, r),
        LISTEN_ONLINE => crate::sugar::hub(p, s, r),
        LISTEN_LISTS => crate::sugar::sidebar(p, s, r, false),
        _ => library(p, s, r, tint),
    }
}

/// The tabs, the open one lit in the cover's colour.
fn tabs(p: &mut Painter, s: &mut State, r: Rect, pages: &[(&str, u8)], tint: u32, foot: bool) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, fade(theme::BACKDROP, 0xe0));
    p.rect(r.x, if foot { r.y } else { r.y + r.h - 1.0 }, r.w, 1.0, 0.0, fade(TEXT, 0x18));
    let w = r.w / pages.len() as f32;
    let lit = lift(tint);
    for (n, &(label, t)) in pages.iter().enumerate() {
        let b = Rect::new(r.x + n as f32 * w, r.y, w, r.h);
        let on = s.listen_tab == t;
        if s.pressed(Target::ListenTab(t)) {
            p.rect(b.x + 4.0, b.y + 4.0, b.w - 8.0, b.h - 8.0, 10.0, fade(TEXT, 0x14));
        }
        let ink =
            Style::new(12.0, if on { Weight::Bold } else { Weight::Semibold }, if on { TEXT } else { theme::DIM });
        let tw = p.text_width(ink, label);
        p.text(b.x + (b.w - tw) * 0.5, b.y + b.h * 0.5 + 4.0, ink, label);
        if on {
            let y = if foot { b.y + 3.0 } else { b.y + b.h - 4.0 };
            p.rect(b.x + (b.w - 22.0) * 0.5, y, 22.0, 3.0, 1.5, lit);
        }
        hit(s, b, Target::ListenTab(t));
    }
}

/// The song playing: its cover (or its words), names, where it is, and the transport.
fn playing(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, tint: u32) {
    let pad = (r.w * 0.07).clamp(16.0, 40.0);
    let controls = 196.0;
    let side = (r.w - pad * 2.0).min(r.h - controls - pad * 2.0).max(80.0);
    let top = r.y + ((r.h - controls - side) * 0.42).max(pad * 0.5);
    let art = Rect::new(r.x + (r.w - side) * 0.5, top, side, side);
    let (title, artist, gone, total) = match live.and_then(|d| s.decks[d].loaded.as_ref().map(|l| (d, l))) {
        Some((d, l)) => {
            let total = l.track.frames.len() as f64 / f64::from(l.track.rate.max(1));
            let gone = s.decks[d].seconds(s.telemetry.decks[d].position).clamp(0.0, total);
            (l.entry.title.to_string(), l.entry.artist.to_string(), gone, total)
        }
        None => ("Nothing playing".into(), "Pick a song in the library, or online".into(), 0.0, 0.0),
    };
    if s.listen_words {
        p.rect(art.x, art.y, art.w, art.h, 14.0, fade(rgb(0x000000), 0x60));
        crate::sugar::lyrics(p, s, art);
    } else {
        p.glow(art.x, art.y + 10.0, art.w, art.h, 14.0, 28.0, fade(rgb(0x000000), 0xa0));
        match live.and_then(|d| s.decks[d].loaded.as_ref()).and_then(|l| l.art.as_ref()) {
            Some(a) => a.draw(p, art, 14.0),
            None => {
                p.gradient(art.x, art.y, art.w, art.h, 14.0, lift(tint), shade(tint, 0.3), 1.0, fade(TEXT, 0x20));
                note(p, art, fade(TEXT, 0x90));
            }
        }
    }
    let x = r.x + pad;
    let w = r.w - pad * 2.0;
    let mut y = art.y + art.h + 34.0;
    let big = Style::new(20.0, Weight::Bold, TEXT);
    let tw = p.text_width(big, &title).min(w);
    p.text_in(x + (w - tw) * 0.5, y, w, big, &title);
    y += 22.0;
    let small = Style::new(13.0, Weight::Regular, SOFT);
    let aw = p.text_width(small, &artist).min(w);
    p.text_in(x + (w - aw) * 0.5, y, w, small, &artist);
    y += 22.0;
    // Where the song is: a bar dragged or tapped to move through it.
    let bar = Rect::new(x, y, w, 18.0);
    p.rect(bar.x, bar.y + 7.0, bar.w, 4.0, 2.0, fade(TEXT, 0x30));
    if total > 0.0 {
        let k = (gone / total) as f32;
        p.rect(bar.x, bar.y + 7.0, bar.w * k, 4.0, 2.0, TEXT);
        p.disc(bar.x + bar.w * k, bar.y + 9.0, 6.0, TEXT, 0);
        if let Some(d) = live {
            hit(s, bar, Target::Overview(d));
        }
    }
    let times = Style::new(11.0, Weight::Semibold, SOFT);
    p.text(x, bar.y + 34.0, times, &mmss(gone as f32));
    let left = format!("-{}", mmss((total - gone) as f32));
    p.text(x + w - p.text_width(times, &left), bar.y + 34.0, times, &left);
    // The transport, the play button large in the middle.
    let cy = bar.y + 76.0;
    let cx = x + w * 0.5;
    let on = live.is_some_and(|d| s.telemetry.decks[d].playing);
    round(p, s, (cx, cy), 32.0, TEXT, Target::ListenToggle);
    if on {
        p.rect(cx - 9.0, cy - 11.0, 6.0, 22.0, 2.0, rgb(0x111114));
        p.rect(cx + 3.0, cy - 11.0, 6.0, 22.0, 2.0, rgb(0x111114));
    } else {
        triangle(p, (cx + 3.0, cy), 13.0, true, rgb(0x111114));
    }
    let gap = (w * 0.24).min(96.0);
    round(p, s, (cx - gap, cy), 24.0, 0, Target::ListenPrev);
    skip(p, (cx - gap, cy), false, TEXT);
    round(p, s, (cx + gap, cy), 24.0, 0, Target::ListenNext);
    skip(p, (cx + gap, cy), true, TEXT);
    // Beside the transport: how songs pass into each other, and the words in place of the cover.
    let mixes = s.settings.on(crate::settings::Opt::ListenMix);
    let chip = |label: &str| -> f32 { label.len() as f32 * 7.0 + 22.0 };
    let (m, wd) = (if mixes { "Automix" } else { "Crossfade" }, "Lyrics");
    let cw = [chip(m), chip(wd)];
    let row = cy + 52.0;
    let mut cxp = x + (w - cw[0] - cw[1] - 10.0) * 0.5;
    for (n, (label, lit, t)) in
        [(m, mixes, Target::Cycle(crate::settings::Opt::ListenMix)), (wd, s.listen_words, Target::ListenWords)]
            .into_iter()
            .enumerate()
    {
        let b = Rect::new(cxp, row - 13.0, cw[n], 26.0);
        let fill = if s.pressed(t) {
            fade(TEXT, 0x30)
        } else if lit {
            fade(TEXT, 0x22)
        } else {
            fade(TEXT, 0x0c)
        };
        p.outlined(b.x, b.y, b.w, b.h, 13.0, fill, 1.0, fade(TEXT, if lit { 0x60 } else { 0x20 }));
        let ink = Style::new(11.0, Weight::Semibold, if lit { TEXT } else { SOFT });
        theme::centred(p, b, ink, label);
        hit(s, b, t);
        cxp += b.w + 10.0;
    }
}

/// The song playing in a bar above the tabs: tapped, its page opens.
fn now_bar(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, tint: u32) {
    let b = Rect::new(r.x + 8.0, r.y + 6.0, r.w - 16.0, r.h - 12.0);
    p.glow(b.x, b.y + 3.0, b.w, b.h, 12.0, 12.0, fade(rgb(0x000000), 0x90));
    p.gradient(b.x, b.y, b.w, b.h, 12.0, lift(shade(tint, 0.7)), shade(tint, 0.45), 1.0, fade(TEXT, 0x22));
    hit(s, b, Target::ListenTab(LISTEN_NOW));
    let side = b.h - 12.0;
    let c = Rect::new(b.x + 6.0, b.y + 6.0, side, side);
    let loaded = live.and_then(|d| s.decks[d].loaded.as_ref().map(|l| (d, l)));
    match loaded.and_then(|(_, l)| l.art.as_ref()) {
        Some(a) => a.draw(p, c, 8.0),
        None => {
            p.rect(c.x, c.y, c.w, c.h, 8.0, fade(TEXT, 0x18));
            note(p, c, fade(TEXT, 0x80));
        }
    }
    let (title, artist, k) = match loaded {
        Some((d, l)) => {
            let total = l.track.frames.len() as f64;
            let k = if total > 0.0 { (s.telemetry.decks[d].position / total).clamp(0.0, 1.0) } else { 0.0 };
            (l.entry.title.to_string(), l.entry.artist.to_string(), k as f32)
        }
        None => ("Nothing playing".into(), String::new(), 0.0),
    };
    let tx = c.x + c.w + 10.0;
    let tw = b.x + b.w - tx - 96.0;
    p.text_in(tx, b.y + b.h * 0.5 - 2.0, tw, Style::new(13.0, Weight::Bold, TEXT), &title);
    p.text_in(tx, b.y + b.h * 0.5 + 13.0, tw, Style::new(11.0, Weight::Regular, SOFT), &artist);
    p.rect(b.x + 12.0, b.y + b.h - 3.0, (b.w - 24.0) * k, 2.0, 1.0, TEXT);
    let cy = b.y + b.h * 0.5;
    let px = b.x + b.w - 70.0;
    round(p, s, (px, cy), 18.0, 0, Target::ListenToggle);
    if live.is_some_and(|d| s.telemetry.decks[d].playing) {
        p.rect(px - 6.0, cy - 8.0, 4.0, 16.0, 1.5, TEXT);
        p.rect(px + 2.0, cy - 8.0, 4.0, 16.0, 1.5, TEXT);
    } else {
        triangle(p, (px + 2.0, cy), 9.0, true, TEXT);
    }
    round(p, s, (px + 40.0, cy), 18.0, 0, Target::ListenNext);
    skip(p, (px + 40.0, cy), true, TEXT);
}

/// The library as a player lists it: the search, then each song with its artist, the one playing lit. A tap plays
/// a song; held, its menu opens, as in the DJ's library.
fn library(p: &mut Painter, s: &mut State, r: Rect, tint: u32) {
    let search = Rect::new(r.x + 10.0, r.y + 8.0, r.w - 20.0, 34.0);
    let list = Rect::new(r.x, search.y + search.h + 6.0, r.w, r.y + r.h - search.y - search.h - 6.0);
    s.row_h = ROW;
    s.library = list;
    hit(s, list, Target::Library);
    let playing = s.listen_live().and_then(|d| s.decks[d].loaded.as_ref().map(|l| crate::state::entry_key(&l.entry)));
    let top = list.y + HEAD;
    let first = (s.scroll / ROW).floor().max(0.0) as usize;
    let lit = lift(tint);
    for (n, &i) in s.shown.iter().enumerate().skip(first) {
        let y = top + n as f32 * ROW - s.scroll;
        if y > list.y + list.h {
            break;
        }
        let Some(e) = s.entries.get(i as usize) else { continue };
        let on = playing.as_deref() == Some(crate::state::entry_key(e).as_str());
        if on {
            p.rect(r.x + 6.0, y + 2.0, r.w - 12.0, ROW - 4.0, 10.0, fade(lit, 0x2c));
            p.rect(r.x + 10.0, y + 14.0, 3.0, ROW - 28.0, 1.5, lit);
        }
        let x = r.x + 22.0;
        let w = r.w - 44.0;
        p.text_in(x, y + 23.0, w, Style::new(14.0, Weight::Semibold, if on { lit } else { TEXT }), &e.title);
        let by = if e.artist.is_empty() { &e.folder } else { &e.artist };
        p.text_in(x, y + 41.0, w, Style::new(12.0, Weight::Regular, theme::DIM), by);
        p.rect(x, y + ROW - 1.0, r.w - 30.0, 1.0, 0.0, fade(TEXT, 0x0c));
    }
    // The head and the search over the rows that scroll under them.
    p.rect(r.x, r.y, r.w, list.y + HEAD - r.y, 0.0, shade(tint, 0.16));
    crate::sugar::search_box(p, s, search);
    let count = match s.shown.len() {
        1 => "1 song".to_string(),
        n => format!("{n} songs"),
    };
    p.text(r.x + 16.0, list.y + 20.0, Style::new(11.0, Weight::Semibold, theme::DIM), &count);
    if !s.shown.is_empty() {
        let label = "PLAY ALL";
        let st = Style::new(11.0, Weight::Bold, rgb(0x111114));
        let bw = p.text_width(st, label) + 24.0;
        let b = Rect::new(r.x + r.w - bw - 12.0, list.y + 3.0, bw, 24.0);
        p.rect(b.x, b.y, b.w, b.h, 12.0, if s.pressed(Target::ListenAll) { SOFT } else { TEXT });
        theme::centred(p, b, st, label);
        hit(s, b, Target::ListenAll);
    }
}

/// A round button, filled when `fill` isn't 0, lit while pressed.
fn round(p: &mut Painter, s: &mut State, (cx, cy): (f32, f32), rad: f32, fill: u32, t: Target) {
    let down = s.pressed(t);
    let colour = match (fill, down) {
        (0, true) => fade(TEXT, 0x22),
        (0, false) => 0,
        (f, true) => SOFT & 0x00ff_ffff | f & 0xff00_0000,
        (f, false) => f,
    };
    if colour != 0 {
        p.rect(cx - rad, cy - rad, rad * 2.0, rad * 2.0, rad, colour);
    }
    hit(s, Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), t);
}

/// A triangle pointing right (or left) with its middle at `(cx, cy)`, `h` from its middle to its tip: lines fanned
/// from the tip to its back edge, which overlap without seams.
fn triangle(p: &mut Painter, (cx, cy): (f32, f32), h: f32, right: bool, colour: u32) {
    let w = h * 1.6;
    let dir = if right { 1.0 } else { -1.0 };
    let (back, tip) = (cx - dir * w * 0.5, cx + dir * w * 0.5);
    let n = (h * 4.0).ceil() as usize;
    for k in 0..=n {
        let y = cy - h + 2.0 * h * k as f32 / n as f32;
        p.line((tip - dir * 0.75, cy), (back + dir * 0.75, y), 1.5, colour);
    }
}

/// Two triangles and a bar: to the next song, or the one before.
fn skip(p: &mut Painter, (cx, cy): (f32, f32), next: bool, colour: u32) {
    let dir = if next { 1.0 } else { -1.0 };
    triangle(p, (cx - dir * 5.0, cy), 8.0, next, colour);
    triangle(p, (cx + dir * 6.0, cy), 8.0, next, colour);
    p.rect(cx + dir * 14.0 - 1.5, cy - 8.0, 3.0, 16.0, 1.0, colour);
}

/// A note, for a song with no cover.
fn note(p: &mut Painter, r: Rect, colour: u32) {
    let u = r.w.min(r.h) / 10.0;
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    p.rect(cx - u * 1.6, cy + u * 0.8, u * 2.0, u * 1.5, u * 0.75, colour);
    p.rect(cx + u * 0.1, cy - u * 2.6, u * 0.3, u * 4.2, 0.0, colour);
    p.rect(cx + u * 0.1, cy - u * 2.6, u * 1.6, u * 0.8, u * 0.3, colour);
}

/// The colour of the cover of the song on `live`: its pixels averaged, brightened toward their strongest hue. Kept
/// by the cover's key, as it changes only with the song.
fn tint(s: &mut State, live: Option<usize>) -> u32 {
    let art = live.and_then(|d| s.decks[d].loaded.as_ref()).and_then(|l| l.art.as_ref());
    let Some(art) = art else { return rgb(0x6a4cff) };
    if s.listen_tint.0 == art.key {
        return s.listen_tint.1;
    }
    // Saturated pixels count for more, so a bright figure on grey still colours the page.
    let mut sum = [0f32; 3];
    let mut weight = 0f32;
    for px in art.rgba.as_chunks::<4>().0 {
        let c = [f32::from(px[0]), f32::from(px[1]), f32::from(px[2])];
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let w = 0.05 + (hi - lo) / 255.0;
        for k in 0..3 {
            sum[k] += c[k] * w;
        }
        weight += w;
    }
    let mut c = sum.map(|v| v / weight.max(1e-3));
    let hi = c[0].max(c[1]).max(c[2]).max(1.0);
    // Brought up to a colour that reads as one, however dark the cover.
    let k = (200.0 / hi).min(3.0);
    for v in &mut c {
        *v = (*v * k).min(255.0);
    }
    let colour = rgb(((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32);
    s.listen_tint = (art.key, colour);
    colour
}

/// `c` darkened to `k` of itself.
fn shade(c: u32, k: f32) -> u32 {
    let ch = |shift: u32| ((((c >> shift) & 0xff) as f32 * k) as u32).min(255) << shift;
    c & 0xff00_0000 | ch(16) | ch(8) | ch(0)
}

/// `c` lightened halfway to white, for marks on the dark.
fn lift(c: u32) -> u32 {
    let ch = |shift: u32| ((((c >> shift) & 0xff) + 255) / 2) << shift;
    c & 0xff00_0000 | ch(16) | ch(8) | ch(0)
}

/// Whether the player is shown, so the phone may be turned upright.
pub fn shown(s: &State) -> bool {
    s.view == View::Lib && !s.mini
}
