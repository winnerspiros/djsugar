use std::fmt::Write as _;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use crate::state::{DETAIL_FRAMES, GridOp, Hit, QUEUE_ROW, State, Target, View};
use sugar_engine::station::Scene;

use crate::theme::{self, Line, Mark};

pub(crate) mod create;
pub(crate) use create::windows as own;
pub(crate) mod lighting;
pub(crate) mod panes;
pub(crate) mod prepare;
pub(crate) mod sections;
mod stage3d;

const INK: u32 = rgb(0x000000);
/// Behind the library and its side lists.
const BROWSER: u32 = rgb(0x101112);
/// How much of what is behind the sidebar shows through it, out of 255: a little.
const SIDEBAR_SEE: u32 = 26;
const SIDEBAR: u32 = fade(BROWSER, 255 - SIDEBAR_SEE);
const SURFACE: u32 = rgb(0x161618);
const DEEP: u32 = rgb(0x0c0c0c);
const EDGE: u32 = rgb(0x28282b);
const RAISED: u32 = rgb(0x2b2b2b);
const ACCENT: u32 = rgb(0xff4fa8);
const TEXT: u32 = rgb(0xe8e8e8);
const GREY: u32 = rgb(0xb0b0b0);
const DARK: u32 = rgb(0x555555);
const GREEN: u32 = rgb(0x00e676);
const RED: u32 = rgb(0xff6b6b);
const AMBER: u32 = rgb(0xffd54f);
/// The cue and track colours as 0xRRGGBB, which controllers are told.
pub const CUE_RGB: [u32; 8] = [0xe63380, 0xff3b30, 0xff9500, 0xffd60a, 0x30d158, 0x40c8e0, 0x2f7bff, 0xaf52de];
pub const CUES: [u32; 8] = [
    rgb(CUE_RGB[0]),
    rgb(CUE_RGB[1]),
    rgb(CUE_RGB[2]),
    rgb(CUE_RGB[3]),
    rgb(CUE_RGB[4]),
    rgb(CUE_RGB[5]),
    rgb(CUE_RGB[6]),
    rgb(CUE_RGB[7]),
];
const CUE_NAMES: [&str; 8] = ["Pink", "Red", "Orange", "Yellow", "Green", "Cyan", "Blue", "Purple"];
pub const DECK: [u32; 4] = [rgb(0x3a8dff), rgb(0xf0443a), rgb(0xffb340), rgb(0xb07cff)];
/// The decks' letters.
pub const NAMES: [&str; 4] = ["A", "B", "C", "D"];

/// With four decks, the letter of the deck behind `d`: tapped, it comes forward. Lit while that deck plays.
pub fn layer_chip(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    let behind = (d + 2) % 4;
    let t = Target::Layer(d % 2);
    let plays = s.telemetry.decks[behind].playing;
    let fill = if s.pressed(t) { theme::PRESSED } else { theme::CONTROL };
    p.outlined(r.x, r.y, r.w, r.h, r.w.min(r.h) * 0.3, fill, 1.0, if plays { DECK[behind] } else { theme::BORDER });
    let ink = Style::new((r.h * 0.55).max(8.0), Weight::Bold, if plays { DECK[behind] } else { theme::DIM });
    theme::centred(p, r, ink, NAMES[behind]);
    hit(s, r, t);
}

const LOGO: Style = Style::new(16.0, Weight::Bold, rgb(0xe63380));
const TAB: Style = Style::new(11.0, Weight::Bold, TEXT);
const TITLE: Style = Style::new(14.0, Weight::Semibold, TEXT);
const ARTIST: Style = Style::new(10.0, Weight::Regular, GREY);
const SMALL: Style = Style::new(9.0, Weight::Semibold, GREY);
const TIME: Style = Style::new(14.0, Weight::Bold, TEXT);
const PAD_TEXT: Style = Style::new(10.0, Weight::Bold, TEXT);

const TOOLBAR: f32 = 36.0;
const ROW: f32 = 44.0;
/// The effects bar, tall enough for its knobs.
const FX_ROW: f32 = 68.0;

pub const fn fade(c: u32, a: u32) -> u32 {
    c & 0x00ff_ffff | a << 24
}

pub fn hit(s: &mut State, r: Rect, target: Target) {
    s.hits.push(Hit { rect: r, target });
}

/// The tracks being got, in a strip along the foot of the streaming page: each with its deck and a bar filling
/// as it arrives. They stay there while other searches are made. Returns the height taken.
fn downloads(p: &mut Painter, s: &mut State, r: Rect) -> f32 {
    let all = s.hub.downloads();
    if all.is_empty() {
        return 0.0;
    }
    let rh = 24.0;
    let shown = all.len().min(3).min((r.h / 3.0 / rh) as usize);
    if shown == 0 {
        return 0.0;
    }
    let h = shown as f32 * rh + 1.0;
    let y0 = r.y + r.h - h;
    p.rect(r.x, y0, r.w, h, 0.0, theme::PANEL);
    p.rect(r.x, y0, r.w, 1.0, 0.0, EDGE);
    let mut marks = Vec::new();
    for (n, (title, deck, f)) in all.iter().take(shown).enumerate() {
        let y = y0 + 1.0 + n as f32 * rh;
        let tint = DECK[(*deck).min(3)];
        let more = all.len() - shown;
        let pct = if n + 1 == shown && more > 0 {
            format!("{:.0}%  +{more}", f * 100.0)
        } else {
            format!("{:.0}%", f * 100.0)
        };
        let pw = p.text_width(ARTIST, "100%  +88") + rh;
        p.rect(r.x + 12.0, y + rh * 0.5 - 4.0, 8.0, 8.0, 4.0, tint);
        p.text_in(r.x + 28.0, y + rh * 0.5 + 4.0, r.w - 52.0 - pw, ARTIST, title);
        p.text(
            r.x + r.w - 12.0 - rh - p.text_width(ARTIST, &pct),
            y + rh * 0.5 + 4.0,
            Style { colour: GREY, ..ARTIST },
            &pct,
        );
        let x = Rect::new(r.x + r.w - 8.0 - rh, y, rh, rh - 3.0);
        let c = (x.x + x.w * 0.5, x.y + x.h * 0.5);
        p.line((c.0 - 3.5, c.1 - 3.5), (c.0 + 3.5, c.1 + 3.5), 1.5, GREY);
        p.line((c.0 - 3.5, c.1 + 3.5), (c.0 + 3.5, c.1 - 3.5), 1.5, GREY);
        marks.push((x, n as u8));
        p.rect(r.x + 12.0, y + rh - 3.0, r.w - 24.0, 2.0, 1.0, theme::RAISED);
        p.rect(r.x + 12.0, y + rh - 3.0, (r.w - 24.0) * f.clamp(0.0, 1.0), 2.0, 1.0, tint);
    }
    for (x, n) in marks {
        hit(s, x, Target::HubStop(n));
    }
    h
}

/// The past searches as pills in rows, centred, with one to forget them at the end; with every service
/// searched, the shelves of the owner's songs below them.
fn recent(p: &mut Painter, s: &mut State, r: Rect) {
    let mut y = r.y;
    if !s.hub.recent.is_empty() {
        let mut pills: Vec<(String, Target)> =
            s.hub.recent.iter().zip(0u8..).map(|(q, n)| (q.clone(), Target::HubRecent(n))).collect();
        pills.push(("CLEAR".into(), Target::HubForget));
        y += pill_rows(p, s, Rect::new(r.x, y, r.w, r.y + r.h - y), &pills) + 12.0;
    }
    if !s.hub.all {
        return;
    }
    let home = s.hub.home.clone();
    for shelf in [crate::seek::Shelf::Favourites, crate::seek::Shelf::Recent, crate::seek::Shelf::ForYou] {
        let pills: Vec<(String, Target)> = (home.iter().zip(0u8..))
            .filter(|((sh, _), _)| *sh == shelf)
            .map(|((_, q), n)| (q.clone(), Target::HubHome(n)))
            .collect();
        if pills.is_empty() || y + 60.0 > r.y + r.h {
            continue;
        }
        let title = shelf.title();
        p.text(r.x + (r.w - p.text_width(ARTIST, title)) * 0.5, y + 14.0, Style { colour: GREY, ..ARTIST }, title);
        y += 22.0;
        y += pill_rows(p, s, Rect::new(r.x, y, r.w, r.y + r.h - y), &pills) + 12.0;
    }
}

/// The artist the words name, as a card above the rows, or a near name to search instead; the height taken.
fn sense(p: &mut Painter, s: &mut State, r: Rect) -> f32 {
    if !s.hub.all {
        return 0.0;
    }
    if let Some(card) = s.hub.card.clone().filter(|_| !s.hub.hits.is_empty()) {
        let h = 64.0;
        p.rect(r.x, r.y, r.w, h, 0.0, rgb(0x16161c));
        let d = h - 16.0;
        p.rect(r.x + 12.0, r.y + 8.0, d, d, d * 0.5, ACCENT);
        let first = card.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        let big = Style::new(20.0, Weight::Semibold, TEXT);
        p.text(r.x + 12.0 + (d - p.text_width(big, &first)) * 0.5, r.y + 8.0 + d * 0.5 + 7.0, big, &first);
        let left = r.x + 24.0 + d;
        p.text_in(left, r.y + 28.0, r.w - left - 12.0, Style::new(15.0, Weight::Semibold, TEXT), &card.name);
        let on: Vec<&str> = card.on.iter().map(|sv| sv.title()).collect();
        let line = format!("ARTIST \u{b7} {} songs, best known first \u{b7} {}", card.songs, on.join(", "));
        p.text_in(left, r.y + 46.0, r.w - left - 12.0, Style { colour: GREY, ..ARTIST }, &line);
        p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, EDGE);
        return h;
    }
    let Some(meant) = s.hub.meant.clone() else { return 0.0 };
    let h = 48.0;
    let fill = if s.pressed(Target::HubMeant) { theme::PRESSED } else { rgb(0x16161c) };
    p.rect(r.x, r.y, r.w, h, 0.0, fill);
    let ask = format!("Did you mean {meant}?");
    p.text_in(r.x + 12.0, r.y + h * 0.5 + 4.0, r.w - 24.0, Style { colour: AMBER, ..ARTIST }, &ask);
    hit(s, Rect::new(r.x, r.y, r.w, h), Target::HubMeant);
    p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, EDGE);
    h
}

/// Pills in rows, centred, each tapped within 48 px of height; the height drawn.
fn pill_rows(p: &mut Painter, s: &mut State, r: Rect, pills: &[(String, Target)]) -> f32 {
    let (h, gap, pad) = (32.0, 16.0, 14.0);
    let width = |p: &Painter, q: &str| (p.text_width(ARTIST, q) + 2.0 * pad).min(r.w);
    let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
    let mut used = 0.0;
    for (i, (q, _)) in pills.iter().enumerate() {
        let w = width(p, q);
        if used > 0.0 && used + gap + w > r.w {
            rows.push(Vec::new());
            used = 0.0;
        }
        used += if used > 0.0 { gap + w } else { w };
        if let Some(row) = rows.last_mut() {
            row.push(i);
        }
    }
    let mut drawn = 0.0;
    for (n, row) in rows.iter().enumerate() {
        let y = r.y + n as f32 * (h + gap);
        if y + h > r.y + r.h {
            break;
        }
        drawn = y + h - r.y;
        let total: f32 = row.iter().map(|&i| width(p, &pills[i].0)).sum::<f32>() + gap * (row.len() - 1) as f32;
        let mut x = r.x + (r.w - total) * 0.5;
        for &i in row {
            let (q, t) = &pills[i];
            let w = width(p, q);
            let clear = *t == Target::HubForget;
            let fill = if s.pressed(*t) { theme::PRESSED } else { theme::RAISED };
            p.outlined(x, y, w, h, h * 0.5, if clear { theme::CONTROL } else { fill }, 1.0, theme::BORDER);
            let ink = Style { colour: if clear { GREY } else { TEXT }, ..ARTIST };
            p.text_in(x + pad, y + h * 0.5 + 4.0, w - 2.0 * pad, ink, q);
            hit(s, Rect::new(x, y - 8.0, w, h + 16.0), *t);
            x += w + gap;
        }
    }
    drawn
}

pub(crate) fn button(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, colour: u32, target: Target) {
    let down = s.lit(target);
    theme::labelled(p, r, label, if r.h < 26.0 { 9.0 } else { 10.5 }, on, down, colour);
    hit(s, r, target);
}

/// The mini player: the playing deck's cover, names, time and its few buttons, with nothing else in the window.
fn mini(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    p.rect(0.0, 0.0, w, h, 0.0, theme::BACKDROP);
    let d = (0..s.decks.len()).find(|&d| s.telemetry.decks[d].playing).unwrap_or(0);
    let b = Rect::new((w - w.min(420.0)) * 0.5, (h - h.min(160.0)) * 0.5, w.min(420.0), h.min(160.0));
    let side = (b.h - 20.0).min(b.w * 0.36);
    let c = Rect::new(b.x + 10.0, b.y + (b.h - side) * 0.5, side, side);
    match s.decks[d].loaded.as_ref().and_then(|l| l.art.as_ref()) {
        Some(art) => art.draw(p, c, 6.0),
        None => p.gradient(c.x, c.y, c.w, c.h, 6.0, fade(DECK[d], 0xb0), rgb(0x101012), 1.0, theme::BORDER),
    }
    let (x, tw) = (c.x + c.w + 12.0, b.x + b.w - c.x - c.w - 22.0);
    let (title, artist, total) = match &s.decks[d].loaded {
        Some(l) => (&*l.entry.title, &*l.entry.artist, l.frames as f64 / f64::from(l.rate)),
        None => ("Nothing loaded", "", 0.0),
    };
    let gone = s.decks[d].seconds(s.telemetry.decks[d].position).clamp(0.0, total);
    p.text_in(x, c.y + 16.0, tw, Style::new(14.0, Weight::Bold, TEXT), title);
    p.text_in(x, c.y + 33.0, tw, Style { px: 11.0, ..ARTIST }, artist);
    let bar = Rect::new(x, c.y + 44.0, tw, 4.0);
    p.rect(bar.x, bar.y, bar.w, bar.h, 2.0, theme::RAISED);
    if total > 0.0 {
        p.rect(bar.x, bar.y, bar.w * (gone / total) as f32, bar.h, 2.0, DECK[d]);
    }
    let times = format!("{} / {}", mmss(gone as f32), mmss(total as f32));
    p.text(x, bar.y + 18.0, SMALL, &times);
    let bw = ((tw - 12.0) / 3.0).min(84.0);
    let at = |n: f32| Rect::new(x + n * (bw + 6.0), c.y + c.h - 26.0, bw, 26.0);
    let playing = s.telemetry.decks[d].playing;
    button(p, s, at(0.0), if playing { "PAUSE" } else { "PLAY" }, playing, DECK[d], Target::Play(d));
    button(p, s, at(1.0), "MIX NEXT", false, theme::AUTOMIX, Target::MixNow);
    button(p, s, at(2.0), "FULL", false, ACCENT, Target::Mini);
}

/// Where the notices at the foot must end: above the status lines, and in the player above its tab bar and the
/// strip of the playing song, both found where they were drawn this frame.
fn notice_floor(s: &State, w: f32, h: f32) -> f32 {
    let foot = if w >= 1100.0 && s.view != View::Lib { FOOTER } else { 0.0 };
    let player = s.view == View::Lib;
    let tabs = s.hits.iter().filter(|t| player && matches!(t.target, Target::ListenTab(_)));
    let strip = s.hits.iter().filter(|t| player && t.target == Target::ListenOpen).map(|t| t.rect.y - NOTICE_GAP);
    strip.fold(clear_of_status(s.view, h, foot).min(above_the_pages(tabs.map(|t| t.rect.y), h)), f32::min)
}

/// Where the player's download panel ends: above its bar of page buttons (the search button heads the page alone),
/// but at the screen's foot beside a column of them, whose lowest would lift it halfway up.
fn above_the_pages(tops: impl Iterator<Item = f32> + Clone, h: f32) -> f32 {
    let Some(low) = tops.clone().reduce(f32::max) else { return h };
    if tops.filter(|y| low - y < 1.0).count() >= 2 { low - NOTICE_GAP } else { h }
}

pub fn paint(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    crate::clock::frame();
    lighting::screens::frame(p, s);
    s.hits.clear();
    if s.view != View::Create {
        s.create_quiet();
    }
    s.pull_gap();
    s.lyrics_area = Rect::default();
    if s.mini {
        mini(p, s, w, h);
        notices(p, s, w, h, h - 8.0, None);
        return;
    }
    p.floor(rgb(0x1e1e20));
    let tall = h > w * 1.1;
    // The music video over the whole window keeps no bar above it either.
    let whole = s.view == View::Lib && (s.listen_full || s.listen.film_whole);
    // Upright, the song's page open over the player is a sheet over the whole screen, bar and all.
    let sheet = s.view == View::Lib && tall && w < 1100.0 && s.listen.open;
    let wide = w >= 1100.0 && !whole;
    let row = if tall { MODE_ROW } else { TOOLBAR };
    let bar = if wide {
        TOP_BAR
    } else if whole || sheet {
        // Given the whole screen, the player keeps nothing above it.
        0.0
    } else if mode_of(s.view) != View::Dj {
        // The other modes keep the modes alone above them: the decks' tools are not theirs.
        row
    } else if w < 720.0 {
        row + TOOLBAR * 3.0
    } else {
        row + TOOLBAR
    };
    // The player's and the games' pages scroll up under the bar: there the bar is laid last, over them.
    let under = matches!(s.view, View::Lib | View::Games | View::Extra) && bar > 0.0;
    if wide {
        if !under {
            top_bar(p, s, Rect::new(0.0, 0.0, w, bar), INK);
        }
        // The decks' footer is theirs: the player and Prepare run to the foot of the screen.
        let foot = if s.view == View::Lib || own_page(s.view) { 0.0 } else { FOOTER };
        if foot > 0.0 {
            footer(p, s, Rect::new(0.0, h - foot, w, foot));
        }
        let r = Rect::new(0.0, bar, w, h - bar - foot);
        if s.view == View::Dj { perform(p, s, r) } else { views(p, s, r) }
    } else {
        if bar > 0.0 && !under {
            toolbar(p, s, Rect::new(0.0, 0.0, w, bar), row, theme::PANEL);
        }
        views(p, s, Rect::new(0.0, bar, w, h - bar));
    }
    if under {
        let r = Rect::new(0.0, 0.0, w, bar);
        // The player's: frosted glass of the bar's own colour. The games': the bar's opaque colour.
        let ink = if wide { INK } else { theme::PANEL };
        let fill = if s.view == View::Lib {
            p.frost(r.x, r.y, r.w, r.h, fade(ink, 0xc8));
            0
        } else {
            p.layer();
            ink
        };
        if wide { top_bar(p, s, r, fill) } else { toolbar(p, s, r, row, fill) }
    }
    if let Some(t) = s.view_at {
        let k = t.elapsed().as_secs_f32() / crate::state::VIEW_FADE.as_secs_f32();
        if k < 1.0 {
            let a = ((1.0 - k) * (1.0 - k) * 255.0) as u32;
            p.rect(0.0, bar, w, h - bar, 0.0, fade(rgb(0x000000), a));
        } else {
            s.view_at = None;
        }
    }
    browser(p, s, w, h, bar);
    if s.view != View::Lib {
        crate::find::draw(p, s, w, h);
    }
    crate::float::windows(p, s, w, h);
    lighting::sfx::kill_float(p, s, w, h);
    cue_menu(p, s, w, h);
    grid_menu(p, s, w, h);
    picker(p, s, w, h);
    tour(p, s, w, h);
    let floor = notice_floor(s, w, h);
    notices(p, s, w, h, floor, crate::models::getting());
    pulled(p, s);
    carried(p, s);
    track_menu(p, s, w, h);
    list_menu(p, s, w, h);
    column_menu(p, s, w, h);
    order_menu(p, s, w, h);
    channel_menu(p, s, w, h);
    mix_menu(p, s, w, h);
    chip_menu(p, s, w, h);
    tag_menu(p, s, w, h);
    fx_menu(p, s, w, h);
    fx_xy(p, s, w, h);
    beat_menu(p, s, w, h);
    fx_edit(p, s, w, h);
    quit_ask(p, s, w, h);
    keys_help(p, s, w, h);
    crate::interop::draw(p, s, w, h);
    crate::prefs::app_menu(p, s, w, h);
    crate::prefs::overlay(p, s, w, h);
    crate::prefs::bar_menus(p, s, w, h);
    crate::editor_ui::draw(p, s, w, h);
    // The name window is asked for from anywhere, settings too, so it is drawn and hit over all of them.
    crate::listen::name_window(p, s, w, h);
    // The equalizer's sheet over everything, settings included, so Back from it lands where it was opened.
    crate::listen::equalizer::paint(p, s, w, h);
}

/// The views as the narrow toolbar picks them, in the area under the top bar.
fn views(p: &mut Painter, s: &mut State, area: Rect) {
    // The player is its own: no effects or samplers bars over it.
    if s.view == View::Lib {
        return crate::listen::listen(p, s, area);
    }
    match s.view {
        View::Prepare => return prepare::draw(p, s, area),
        View::Light => return lighting::draw(p, s, area),
        View::Create => return create::draw(p, s, area),
        View::Games => return crate::games::draw(p, s, area),
        View::Extra => return crate::extra::draw(p, s, area),
        _ => {}
    }
    let (w, h) = (area.w, area.y + area.h);
    let mut y = area.y;
    if s.show_fx {
        effects(p, s, Rect::new(0.0, y, w, FX_ROW));
        y += FX_ROW;
    }
    if s.show_samplers {
        samplers(p, s, Rect::new(0.0, y, w, ROW));
        y += ROW;
    }
    if s.lights.sfx.shown() {
        lighting::sfx::strip(p, s, Rect::new(0.0, y, w, lighting::sfx::STRIP));
        y += lighting::sfx::STRIP;
    }
    let rest = h - y;
    match s.view {
        View::Dj => {
            // The Classic phone layout: waveforms, decks around the mixer, the library below, the DJ's to share.
            let total = panes::usable(rest);
            let tall_by = 1.0 + 0.2 * f32::from(s.wave_height);
            let wh = (total * 0.22 * tall_by).round().clamp(40.0, (160.0 * tall_by).max(56.0)).min(total * 0.5);
            let lower = total - wh;
            let dh = crate::classic::height(lower * 0.62).max(CLASSIC_LEAST).min(lower);
            let least = [40.0, CLASSIC_LEAST, LIBRARY_LEAST];
            let (bands, h) = bands(s, 1, Rect::new(0.0, y, w, rest), ([wh, dh, total - wh - dh], least));
            if h[0] > 0.0 {
                waveforms(p, s, bands[0]);
            }
            if h[1] > 0.0 {
                crate::classic::dj(p, s, bands[1]);
            }
            if h[2] > 0.0 {
                under_decks(p, s, bands[2]);
            }
            dividers(p, s, 1, Rect::new(0.0, y, w, rest), h);
        }
        View::Wave => {
            let bar = (rest * 0.38).round().clamp(86.0, 115.0);
            waveforms(p, s, Rect::new(0.0, y, w, rest - bar));
            minis(p, s, Rect::new(0.0, h - bar, w, bar));
        }
        View::Lib | View::Prepare | View::Light | View::Create | View::Games | View::Extra => {}
        View::Fx => {
            let wh = (rest * 0.2).round().clamp(48.0, 90.0);
            waveforms(p, s, Rect::new(0.0, y, w, wh));
            station(p, s, Rect::new(0.0, y + wh + 2.0, w, rest - wh - 2.0));
        }
        View::Stream => {
            let m = minis(p, s, Rect::new(0.0, y, w, 96.0));
            hub(p, s, Rect::new(0.0, y + m + 2.0, w, rest - m - 2.0));
        }
        View::Ctl => {
            let wh = (rest * 0.42).round();
            waveforms(p, s, Rect::new(0.0, y, w, wh));
            let lw = (w * 0.3).clamp(220.0, 380.0);
            library(p, s, Rect::new(0.0, y + wh + 2.0, w - lw, rest - wh - 2.0));
            lyrics(p, s, Rect::new(w - lw, y + wh + 2.0, lw, rest - wh - 2.0));
        }
    }
}

/// The pages with no decks' tools over them: Prepare and the modes after Listen.
pub(crate) fn own_page(v: View) -> bool {
    matches!(v, View::Prepare | View::Light | View::Create | View::Games | View::Extra)
}

/// The wide Perform mode: the waveforms, the decks around the mixer, the effects and
/// samplers bars, then the library with the side panel on its right.
fn perform(p: &mut Painter, s: &mut State, r: Rect) {
    const STEPS: [f32; 10] = [99.0, 123.0, 144.0, 167.0, 189.0, 209.0, 229.0, 249.0, 271.0, 291.0];
    if s.lib_expanded {
        return lower_band(p, s, r);
    }
    let total = panes::usable(r.h);
    // Four decks' waves need the height for four.
    let wave_least = if s.four() { 4.0 * WAVE_LEAST } else { WAVE_LEAST };
    let wh = if s.show_waves {
        STEPS[(s.wave_height + 1).clamp(0, 9) as usize].max(wave_least).min(r.h * 0.25).round()
    } else {
        0.0
    };
    let fx = if s.show_fx { FX_ROW + 1.0 } else { 0.0 };
    let sm = if s.show_samplers { ROW + 1.0 } else { 0.0 };
    let sx = if s.lights.sfx.shown() { lighting::sfx::STRIP + 1.0 } else { 0.0 };
    // Four decks take two rows where the screen has them to give, and leave the library the rest.
    let (rows, share) = if s.four() { (2.0, 0.74) } else { (1.0, 0.6) };
    let room = total - wh;
    let dh = ((rows * crate::sugardeck::HEIGHT).min(room * share).max(190.0) + fx + sm + sx).min(room);
    let least = [wave_least, crate::sugardeck::LEAST, LIBRARY_LEAST];
    let (bands, h) = bands(s, 0, r, ([wh, dh, room - dh], least));
    if h[0] > 0.0 {
        waveforms(p, s, bands[0]);
    }
    if h[1] > 0.0 {
        // The bars go first when the band is short, then the decks shrink.
        let b = bands[1];
        let fx = if b.h - fx >= crate::sugardeck::LEAST { fx } else { 0.0 };
        let sm = if b.h - fx - sm >= crate::sugardeck::LEAST { sm } else { 0.0 };
        // The effects strip stays while any device is set up: its kill pad must be in reach.
        let dh = b.h - fx - sm - sx;
        crate::sugardeck::row(p, s, Rect::new(b.x, b.y, b.w, dh));
        let mut y = b.y + dh;
        if fx > 0.0 {
            p.rect(b.x, y, b.w, 1.0, 0.0, theme::SEPARATOR);
            effects(p, s, Rect::new(b.x, y + 1.0, b.w, FX_ROW));
            y += fx;
        }
        if sm > 0.0 {
            p.rect(b.x, y, b.w, 1.0, 0.0, theme::SEPARATOR);
            samplers(p, s, Rect::new(b.x, y + 1.0, b.w, ROW));
            y += sm;
        }
        if sx > 0.0 {
            p.rect(b.x, y, b.w, 1.0, 0.0, theme::SEPARATOR);
            lighting::sfx::strip(p, s, Rect::new(b.x, y + 1.0, b.w, lighting::sfx::STRIP));
        }
    }
    if h[2] > 0.0 {
        lower_band(p, s, bands[2]);
    }
    dividers(p, s, 0, r, h);
}

/// The library under the decks with the side panel on its right.
fn lower_band(p: &mut Painter, s: &mut State, r: Rect) {
    let start = (r.w * 0.24).clamp(260.0, 360.0).min(r.w * 0.5);
    s.side_room = (r.w, start);
    let side = if s.side_panel { panes::side_clamp(s.side_width.unwrap_or(start), r.w) } else { 0.0 };
    under_decks(p, s, Rect::new(r.x, r.y, r.w - side, r.h));
    if side > 0.0 {
        let edge = r.x + r.w - side;
        p.rect(edge, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
        side_panel(p, s, Rect::new(edge + 1.0, r.y, side - 1.0, r.h));
        // The panel's inner edge drags its width; a subtle grip shows where, lit while held.
        let ink = if s.pressed(Target::SideEdge) { ACCENT } else { fade(TEXT, 0x50) };
        p.rect(edge - 1.0, r.y + r.h * 0.5 - 22.0, 3.0, 44.0, 1.5, ink);
        // 48 across, most of it over the library so the panel's own rows keep their touch.
        hit(s, Rect::new(edge - panes::SIDE_GRAB * 1.5, r.y, panes::SIDE_GRAB * 2.0, r.h), Target::SideEdge);
    }
}

/// The least height the library is still of use in: its column heads and three rows.
const LIBRARY_LEAST: f32 = 90.0;
/// The least height of the Classic skin's decks.
const CLASSIC_LEAST: f32 = 150.0;

/// The DJ view's bands in `area` for view shape `shape`, from where they start out and their least heights, as the
/// DJ has dragged them; the room is noted for the dividers' drag to work in.
fn bands(s: &mut State, shape: usize, area: Rect, (default, least): ([f32; 3], [f32; 3])) -> ([Rect; 3], [f32; 3]) {
    let total = panes::usable(area.h);
    s.pane_rooms[shape] = panes::Room { total, default, least };
    let h = s.pane_heights(shape);
    (panes::tile(area, h).0, h)
}

/// The dividers between the bands: a quiet line with a grip, lit while held, answering a finger a little beyond.
fn dividers(p: &mut Painter, s: &mut State, shape: usize, area: Rect, h: [f32; 3]) {
    let (bands, strips) = panes::tile(area, h);
    for (i, d) in strips.iter().enumerate() {
        if d.h <= 0.0 {
            continue;
        }
        let t = Target::Pane(shape as u8, i as u8);
        let held = s.pressed(t);
        p.rect(d.x, d.y, d.w, d.h, 0.0, INK);
        let ink = if held { ACCENT } else { EDGE };
        p.rect(d.x, d.y + (d.h * 0.5).floor(), d.w, 1.0, 0.0, ink);
        let grip = if held { ACCENT } else { fade(TEXT, 0x50) };
        p.rect(d.x + d.w * 0.5 - 22.0, d.y + d.h * 0.5 - 1.5, 44.0, 3.0, 1.5, grip);
        hit(s, panes::grab(&bands, &strips, i), t);
    }
}

/// The side panel's tabs, in order.
pub const SIDE_TABS: [&str; 6] = ["Automix", "Info", "Cues", "Lyrics", "Sidelist", "Related"];
/// The order they are shown in: the lists first.
const SIDE_ORDER: [usize; 6] = [0, 4, 5, 1, 2, 3];

/// The side panel right of the library: the selected track's details, the hot cues
/// of the deck playing, or the lyrics.
fn side_panel(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, INK);
    let th = 36.0;
    p.outlined(r.x + 8.0, r.y + 6.0, r.w - 16.0, th - 8.0, 8.0, theme::WELL, 1.0, theme::BORDER);
    // Each tab is as wide as its name and an even share of what is left; a narrow panel gets smaller letters.
    let named = if r.w < 330.0 { Style { px: 9.5, ..TAB } } else { TAB };
    let names: f32 = SIDE_TABS.iter().map(|l| p.text_width(named, l)).sum();
    let spare = (r.w - 16.0 - names) / SIDE_TABS.len() as f32;
    let mut left = r.x + 8.0;
    for n in SIDE_ORDER {
        let label = SIDE_TABS[n];
        let b = Rect::new(left, r.y + 6.0, p.text_width(named, label) + spare, th - 8.0);
        left += b.w;
        let on = usize::from(s.side_tab) == n;
        if on {
            p.outlined(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0, 6.0, theme::RAISED, 1.0, theme::BORDER);
        }
        let ink = Style { colour: if on { TEXT } else { theme::DIM }, ..named };
        p.text(b.x + (b.w - p.text_width(ink, label)) * 0.5, b.y + b.h * 0.5 + 4.0, ink, label);
        hit(s, b, Target::SideTab(n as u8));
    }
    let body = Rect::new(r.x, r.y + th + 4.0, r.w, r.h - th - 4.0);
    s.related_area = Rect::default();
    match s.side_tab {
        0 => side_auto(p, s, body),
        1 => side_info(p, s, body),
        2 => side_cues(p, s, body),
        3 => lyrics(p, s, body),
        4 => side_list(p, s, body),
        _ => side_related(p, s, body),
    }
}

/// A track on one of the side panel's lists: its title and artist, a button for each deck, and a way off the
/// list when it has one.
fn side_row(p: &mut Painter, s: &mut State, b: Rect, names: (&str, &str), load: [Target; 2], off: Option<Target>) {
    p.outlined(b.x, b.y, b.w, b.h, 6.0, SURFACE, 1.0, EDGE);
    let right = if off.is_some() { 60.0 + CROSS } else { 64.0 };
    let base = if names.1.is_empty() { b.y + 21.0 } else { b.y + 15.0 };
    p.text_in(b.x + 10.0, base, b.w - right - 14.0, Style { px: 13.0, ..TITLE }, names.0);
    if !names.1.is_empty() {
        p.text_in(b.x + 10.0, b.y + 28.0, b.w - right - 14.0, ARTIST, names.1);
    }
    for (side, target) in load.into_iter().enumerate() {
        let d = s.fore()[side];
        let k = Rect::new(b.x + b.w - right + side as f32 * 30.0, b.y + 5.0, 26.0, 24.0);
        button(p, s, k, NAMES[d], false, DECK[d], target);
    }
    if let Some(target) = off {
        cross(p, s, b, target);
    }
}

/// The way off a list for one of its rows: a cross at the row's end, and the whole end of the row to touch
/// it by, as a finger needs.
fn cross(p: &mut Painter, s: &mut State, b: Rect, target: Target) {
    let end = Rect::new(b.x + b.w - CROSS, b.y - 2.0, CROSS, QUEUE_ROW);
    if s.pressed(target) {
        p.rect(end.x + 4.0, b.y + 3.0, end.w - 8.0, b.h - 6.0, 6.0, theme::PRESSED);
    }
    let (cx, cy) = (end.x + end.w * 0.5, b.y + b.h * 0.5);
    p.line((cx - 5.0, cy - 5.0), (cx + 5.0, cy + 5.0), 1.8, GREY);
    p.line((cx - 5.0, cy + 5.0), (cx + 5.0, cy - 5.0), 1.8, GREY);
    hit(s, end, target);
}

/// The width at a row's end that takes it off its list.
const CROSS: f32 = 44.0;

/// The row of a list a finger is carrying, with the height it is held at, and the place it would land on
/// when that is not its own.
type Lifted = (Option<(usize, f32)>, Option<usize>);

fn lifted(s: &State, row: fn(usize) -> Target, top: f32, from: usize, rows: usize) -> Lifted {
    // The row stays lifted when the list steps on under it, so it can be carried to another page.
    let moving = s.queue_drag.filter(|&(n, _)| s.pressed(row(n)));
    let landing = moving
        .map(|(_, at)| crate::state::queue_slot(top, rows, at))
        .filter(|&to| Some(from + to) != moving.map(|m| m.0));
    (moving, landing)
}

/// The rows of a side list of `len` that `room` holds and the first of them, the list stepped to where it
/// was left. A list too long for the room keeps a line under it for the way up and down.
fn paged(s: &mut State, list: usize, len: usize, room: f32) -> (usize, usize) {
    let fit = |foot: f32| (((room - foot) / QUEUE_ROW).max(0.0) as usize).min(len);
    let rows = if fit(18.0) < len { fit(PAGER + 8.0) } else { len };
    s.side_top[list] = s.side_top[list].min(len - rows);
    s.side_rows[list] = rows;
    (s.side_top[list], rows)
}

/// The height of the two buttons that step a list too long for its room.
const PAGER: f32 = 28.0;

/// Under a list too long for its room: how much of it is above and below, each a button to step that way.
fn pager(p: &mut Painter, s: &mut State, r: Rect, from: usize, rows: usize, len: usize) {
    if rows >= len {
        return;
    }
    let half = (r.w - 6.0) * 0.5;
    let ends = [(from, "above", Target::ListStep(false)), (len - from - rows, "more", Target::ListStep(true))];
    for (n, (count, word, target)) in ends.into_iter().enumerate() {
        let b = Rect::new(r.x + n as f32 * (half + 6.0), r.y + 2.0, half, PAGER);
        if count > 0 {
            button(p, s, b, &format!("{count} {word}"), false, theme::AUTOMIX, target);
        }
    }
}

/// A row being carried: its place left hollow, a line where it would land, and the row itself under the
/// finger, lifted off the list.
fn afloat(
    p: &mut Painter,
    b: Rect,
    top: f32,
    rows: usize,
    at: f32,
    landing: Option<usize>,
    face: impl Fn(&mut Painter, Rect),
) {
    let last = top + rows.saturating_sub(1) as f32 * QUEUE_ROW;
    // Its own place is left hollow while it shows.
    if (top..=last).contains(&b.y) {
        p.outlined(b.x, b.y, b.w, b.h, 6.0, theme::WELL, 1.0, EDGE);
    }
    if let Some(to) = landing {
        let slot = top + to as f32 * QUEUE_ROW;
        let edge = if slot > b.y { slot + b.h + 1.0 } else { slot - 3.0 };
        p.rect(b.x, edge, b.w, 2.0, 1.0, theme::AUTOMIX);
    }
    let held = Rect::new(b.x, (at - b.h * 0.5).clamp(top, last), b.w, b.h);
    // On a layer of its own: the names of the rows it passes over stay under it.
    p.layer();
    p.glow(held.x, held.y + 4.0, held.w, held.h, 6.0, 12.0, fade(rgb(0x000000), 0xa0));
    p.outlined(held.x, held.y, held.w, held.h, 6.0, theme::RAISED, 1.5, theme::AUTOMIX);
    face(p, held);
}

/// The Sidelist: tracks put aside, to load by hand or hand over to Automix.
fn side_list(p: &mut Painter, s: &mut State, r: Rect) {
    hit(s, r, Target::SideDrop);
    let (x, w) = (r.x + 8.0, r.w - 16.0);
    let tw = p.text(x + 4.0, r.y + 21.0, Style { px: 15.0, ..TITLE }, "Sidelist");
    p.text_in(x + 12.0 + tw, r.y + 21.0, w - tw - 196.0, ARTIST, &tracks(s.sidelist.len()));
    button(
        p,
        s,
        Rect::new(x + w - 176.0, r.y + 3.0, 104.0, 26.0),
        "TO AUTOMIX",
        false,
        theme::AUTOMIX,
        Target::SideToQueue,
    );
    button(p, s, Rect::new(x + w - 66.0, r.y + 3.0, 66.0, 26.0), "CLEAR", false, ACCENT, Target::SideClear);
    p.rect(x, r.y + 37.0, w, 1.0, 0.0, EDGE);
    let mut y = r.y + 42.0;
    if s.sidelist.is_empty() {
        for line in ["Put tracks aside from a track's menu.", "They wait here until you load them."] {
            p.text_in(x + 4.0, y + 14.0, w - 8.0, ARTIST, line);
            y += 16.0;
        }
        return;
    }
    let (from, rows) = paged(s, 1, s.sidelist.len(), r.y + r.h - y);
    let top = y;
    let (moving, landing) = lifted(s, Target::SideRow, top, from, rows);
    // The row being carried is drawn last, over the others.
    let first = moving.map(|m| m.0);
    for n in (from..from + rows).filter(|&n| Some(n) != first).chain(first) {
        let (one, two) = (s.sidelist[n].1.first().cloned(), s.sidelist[n].1.get(1).cloned());
        let names = (one.as_deref().unwrap_or(""), two.as_deref().unwrap_or(""));
        let b = Rect::new(x, top + (n as f32 - from as f32) * QUEUE_ROW, w, 34.0);
        if (from..from + rows).contains(&n) {
            hit(s, b, Target::SideRow(n));
        }
        if let Some(at) = moving.filter(|m| m.0 == n).map(|m| m.1) {
            afloat(p, b, top, rows, at, landing, |p, b| {
                let base = if names.1.is_empty() { b.y + 21.0 } else { b.y + 15.0 };
                p.text_in(b.x + 10.0, base, b.w - 24.0, Style { px: 13.0, ..TITLE }, names.0);
                p.text_in(b.x + 10.0, b.y + 28.0, b.w - 24.0, ARTIST, names.1);
            });
            continue;
        }
        let load = s.fore().map(|d| Target::SideLoad(n, d));
        side_row(p, s, b, names, load, Some(Target::SideRemove(n)));
    }
    y = top + rows as f32 * QUEUE_ROW;
    pager(p, s, Rect::new(x, y, w, PAGER), from, rows, s.sidelist.len());
}

/// A service's mark on a tile of its colour, drawn here: a play button, a cloud after its sound, a peak, a
/// colonnade, three waves.
const ALL_SERVICES: &str = "All";

/// The mark of every service searched at once: four dots in the colours of four of them.
fn every_mark(p: &mut Painter, r: Rect) {
    use crate::hub::Service;
    let four = [Service::Tidal, Service::YouTube, Service::SoundCloud, Service::Deezer];
    let rad = r.w * 0.2;
    for (n, sv) in four.into_iter().enumerate() {
        let (cx, cy) = (r.x + r.w * (0.27 + 0.46 * (n % 2) as f32), r.y + r.h * (0.27 + 0.46 * (n / 2) as f32));
        p.disc(cx, cy, rad, rgb(sv.colour()), rgb(sv.colour()));
    }
}

fn service_mark(p: &mut Painter, sv: crate::hub::Service, r: Rect) {
    use crate::hub::Service;
    let u = r.w;
    let at = |x: f32, y: f32| (r.x + x * u, r.y + y * u);
    let ink = rgb(if matches!(sv, Service::Archive | Service::Spotify | Service::Tidal | Service::Beatport) {
        0x121214
    } else {
        0xffffff
    });
    p.rect(r.x, r.y, r.w, r.h, u * 0.24, rgb(sv.colour()));
    let stroke = (u * 0.09).max(1.2);
    match sv {
        Service::YouTube => {
            let columns = (u * 0.36).ceil().max(1.0) as usize;
            for c in 0..columns {
                let t = c as f32 / columns as f32;
                let (x, y) = at(0.36 + 0.36 * t, 0.28 + 0.22 * t);
                p.rect(x, y, u * 0.36 / columns as f32 + 0.5, u * 0.44 * (1.0 - t), 0.0, ink);
            }
        }
        Service::SoundCloud => {
            for (n, tall) in [0.1, 0.18, 0.26].into_iter().enumerate() {
                let (x, y) = at(0.14 + n as f32 * 0.1, 0.68 - tall);
                p.rect(x, y, u * 0.06, u * tall, u * 0.03, ink);
            }
            let (x, y) = at(0.44, 0.48);
            p.rect(x, y, u * 0.44, u * 0.2, u * 0.1, ink);
            let (cx, cy) = at(0.6, 0.5);
            p.disc(cx, cy, u * 0.17, ink, ink);
        }
        Service::Audius => {
            let (foot, peak, other) = (at(0.22, 0.72), at(0.5, 0.24), at(0.78, 0.72));
            p.line(foot, peak, stroke, ink);
            p.line(peak, other, stroke, ink);
            p.line(at(0.34, 0.56), at(0.66, 0.56), stroke, ink);
        }
        Service::Archive => {
            p.line(at(0.2, 0.36), at(0.5, 0.2), stroke * 0.8, ink);
            p.line(at(0.5, 0.2), at(0.8, 0.36), stroke * 0.8, ink);
            for (y, tall) in [(0.36, 0.07), (0.74, 0.07)] {
                let (x, y) = at(0.2, y);
                p.rect(x, y, u * 0.6, u * tall, 0.0, ink);
            }
            for n in 0..4 {
                let (x, y) = at(0.25 + n as f32 * 0.145, 0.46);
                p.rect(x, y, u * 0.07, u * 0.26, 0.0, ink);
            }
        }
        // A tent pitched on its ground.
        Service::Bandcamp => {
            p.line(at(0.5, 0.24), at(0.2, 0.74), stroke, ink);
            p.line(at(0.5, 0.24), at(0.8, 0.74), stroke, ink);
            p.line(at(0.5, 0.5), at(0.5, 0.74), stroke * 0.8, ink);
            p.line(at(0.16, 0.76), at(0.84, 0.76), stroke * 0.8, ink);
        }
        // A sound and the rings it spreads in.
        Service::HearThis => {
            let (cx, cy) = at(0.3, 0.5);
            p.disc(cx, cy, u * 0.09, ink, ink);
            for reach in [0.26, 0.44] {
                p.arc(cx, cy, u * reach, stroke * 0.8, 0.88, 0.24, ink);
            }
        }
        // A play mark between two bars: a show to listen through.
        Service::Mixcloud => {
            for (x, tall) in [(0.22, 0.3), (0.78, 0.3)] {
                let (x, y) = at(x - 0.04, 0.5 - tall * 0.5);
                p.rect(x, y, u * 0.08, u * tall, u * 0.04, ink);
            }
            p.line(at(0.42, 0.34), at(0.42, 0.66), stroke, ink);
            p.line(at(0.42, 0.34), at(0.64, 0.5), stroke, ink);
            p.line(at(0.42, 0.66), at(0.64, 0.5), stroke, ink);
        }
        // Bars of a level meter, as its mark has.
        Service::Deezer => {
            for (n, tall) in [0.18, 0.3, 0.42, 0.3, 0.2].into_iter().enumerate() {
                let (x, y) = at(0.2 + n as f32 * 0.14, 0.74 - tall);
                p.rect(x, y, u * 0.1, u * tall, 0.0, ink);
            }
        }
        // A note.
        Service::AppleMusic => {
            let (cx, cy) = at(0.38, 0.7);
            p.disc(cx, cy, u * 0.13, ink, ink);
            p.line(at(0.5, 0.7), at(0.5, 0.24), stroke, ink);
            p.line(at(0.5, 0.24), at(0.74, 0.32), stroke, ink);
        }
        // Four diamonds, three in a row and one beneath the middle.
        Service::Tidal => {
            let d = 0.13;
            for (x, y) in [(0.24, 0.4), (0.5, 0.4), (0.76, 0.4), (0.5, 0.66)] {
                let (top, right, bottom, left) = (at(x, y - d), at(x + d, y), at(x, y + d), at(x - d, y));
                for (a, b) in [(top, right), (right, bottom), (bottom, left), (left, top)] {
                    p.line(a, b, stroke * 0.8, ink);
                }
            }
        }
        // Two strokes meeting: a v.
        Service::Vk => {
            p.line(at(0.26, 0.3), at(0.5, 0.72), stroke, ink);
            p.line(at(0.5, 0.72), at(0.74, 0.3), stroke, ink);
        }
        // A lens in its frame.
        // A lens in a rounded frame, with the flash in its corner.
        Service::Instagram => {
            let (x, y) = at(0.2, 0.2);
            p.outlined(x, y, u * 0.6, u * 0.6, u * 0.17, 0, stroke, ink);
            let (cx, cy) = at(0.5, 0.5);
            p.arc(cx, cy, u * 0.14, stroke, 0.0, 1.0, ink);
            let (fx, fy) = at(0.66, 0.31);
            p.rect(fx, fy, u * 0.06, u * 0.06, u * 0.03, ink);
        }
        // A smile.
        Service::AmazonMusic => {
            let (cx, cy) = at(0.5, 0.3);
            p.arc(cx, cy, u * 0.36, stroke, 0.1, 0.3, ink);
        }
        // A wave's three bars.
        Service::Audiomack => {
            for (x, reach) in [(0.3, 0.14), (0.5, 0.26), (0.7, 0.18)] {
                p.line(at(x, 0.5 - reach), at(x, 0.5 + reach), stroke, ink);
            }
        }
        // A bowl on a long stem: a p.
        // Panik Records: a p and an r.
        Service::Panik => {
            p.line(at(0.22, 0.3), at(0.22, 0.8), stroke, ink);
            let (cx, cy) = at(0.36, 0.44);
            p.arc(cx, cy, u * 0.14, stroke, 0.0, 1.0, ink);
            p.line(at(0.62, 0.3), at(0.62, 0.6), stroke, ink);
            let (rx, ry) = at(0.75, 0.43);
            p.arc(rx, ry, u * 0.13, stroke, 0.5, 0.3, ink);
        }
        // A record's ring on a stem: a lower-case b.
        Service::Beatport => {
            let (cx, cy) = at(0.54, 0.6);
            p.arc(cx, cy, u * 0.18, stroke, 0.0, 1.0, ink);
            p.line(at(0.36, 0.2), at(0.36, 0.78), stroke, ink);
        }
        Service::Spotify => {
            let (cx, cy) = at(0.5, 1.0);
            for (reach, thick) in [(0.68, 1.0), (0.52, 0.85), (0.37, 0.7)] {
                p.arc(cx, cy, u * reach, stroke * thick, 0.9, 0.1, ink);
                p.arc(cx, cy, u * reach, stroke * thick, 0.0, 0.1, ink);
            }
        }
        Service::Mod(_) => {
            let first: String = sv.title().chars().take(1).collect();
            let style = Style::new(u * 0.56, Weight::Bold, ink);
            let w = p.text_width(style, &first);
            p.text(r.x + (u - w) * 0.5, r.y + u * 0.7, style, &first);
        }
    }
}

/// What goes with the track playing, or with the selected one when nothing plays: the tracks linked to it by hand,
/// those it was played with, those of the collection like it, then the service's. One list, scrolled as one.
fn side_related(p: &mut Painter, s: &mut State, r: Rect) {
    let (x, w) = (r.x + 8.0, r.w - 16.0);
    let Some((_, title, artist)) = s.subject() else {
        p.text_in(x + 4.0, r.y + 20.0, w - 8.0, ARTIST, "Play or select a track to see what goes with it");
        return;
    };
    let tw = p.text(x + 4.0, r.y + 21.0, Style { px: 15.0, ..TITLE }, "Related to");
    p.text_in(x + 12.0 + tw, r.y + 21.0, w - tw - 16.0, ARTIST, &title);
    p.rect(x, r.y + 37.0, w, 1.0, 0.0, EDGE);
    let of = format!("{artist}\n{title}");
    if s.related_of != of {
        s.related_of = of;
        s.related_scroll = 0.0;
    }
    s.suggest();
    let (linked, played) = s.related();
    let alike = s.alike(&[linked.clone(), played.clone()].concat());
    let online: Vec<(String, String)> = s.hub.suggested.iter().map(|h| (h.title.clone(), h.artist.clone())).collect();
    let top = r.y + 42.0;
    if linked.is_empty() && played.is_empty() && alike.is_empty() && online.is_empty() {
        let wait =
            if s.hub.suggesting { "Looking for tracks that go with it" } else { "Nothing found that goes with it." };
        for (n, line) in [wait, "Link a track to this one from its menu."].into_iter().enumerate() {
            p.text_in(x + 4.0, top + 14.0 + n as f32 * 16.0, w - 8.0, ARTIST, line);
        }
        return;
    }
    let area = Rect::new(r.x, top, r.w, r.y + r.h - top);
    s.related_area = area;
    let seen = |y: f32, h: f32| y >= area.y && y + h <= area.y + area.h;
    let mut y = top - s.related_scroll;
    let mut row = 0;
    let lists = [("LINKED", &linked, true), ("PLAYED WITH", &played, false), ("FROM YOUR COLLECTION", &alike, false)];
    for (heading, tracks, unlink) in lists {
        if tracks.is_empty() {
            continue;
        }
        if seen(y, 18.0) {
            p.text(x + 4.0, y + 12.0, Style { colour: theme::FAINT, ..SMALL }, heading);
        }
        y += 18.0;
        for (n, &t) in tracks.iter().enumerate() {
            if seen(y, 34.0) {
                let e = &s.entries[t as usize];
                let (title, artist) = (e.title.to_string(), e.artist.to_string());
                let load = s.fore().map(|d| Target::RelatedLoad(row, d));
                hit(s, Rect::new(x, y, w, 34.0), Target::RelatedRow(row));
                side_row(p, s, Rect::new(x, y, w, 34.0), (&title, &artist), load, unlink.then_some(Target::Unlink(n)));
            }
            y += QUEUE_ROW;
            row += 1;
        }
    }
    if !online.is_empty() {
        if seen(y, 18.0) {
            let heading = format!("ON {}", s.hub.suggested_on().to_uppercase());
            p.text(x + 4.0, y + 12.0, Style { colour: theme::FAINT, ..SMALL }, &heading);
        }
        y += 18.0;
        for (n, (title, artist)) in online.iter().enumerate() {
            if seen(y, 34.0) {
                let load = s.fore().map(|d| Target::SuggestLoad(n, d));
                hit(s, Rect::new(x, y, w, 34.0), Target::SuggestRow(n));
                side_row(p, s, Rect::new(x, y, w, 34.0), (title, artist), load, None);
            }
            y += QUEUE_ROW;
        }
    }
    s.related_reach = (y + s.related_scroll - top - area.h).max(0.0);
    s.related_scroll = s.related_scroll.min(s.related_reach);
    scroll_bar(p, area, s.related_scroll, s.related_reach + area.h);
}

/// Automix: Flow or Classic on top with its switch, what the mode does next, and the tracks it has waiting.
pub(crate) fn side_auto(p: &mut Painter, s: &mut State, r: Rect) {
    hit(s, r, Target::MixDrop);
    use crate::settings::Opt;
    let (x, w) = (r.x + 8.0, r.w - 16.0);
    let on = s.auto.is_some();
    let flow = s.settings.on(Opt::MixFlow);
    let top = r.y + 6.0;
    segmented(p, s, Rect::new(x, top, 124.0, 24.0), flow);
    play_button(p, s, Rect::new(x + w - 26.0, top, 26.0, 24.0), on);
    let mut y = top + 32.0;
    if flow {
        flow_lines(p, s, Rect::new(x, y, w, 34.0), on);
        y += 40.0;
    } else {
        // Length and style as inline dropdown text, then auto pick as a small switch.
        let picks = [(Opt::MixLength, &crate::automix::LENGTHS[..]), (Opt::MixStyle, &crate::automix::STYLES)];
        let mut cx = x;
        for (opt, choices) in picks {
            let choice = choices[usize::from(s.settings.get(opt)).min(choices.len() - 1)];
            let down = s.lit(Target::MixMenu(opt)) || s.mix_menu == Some(opt);
            let st = Style { colour: if down { TEXT } else { theme::DIM }, ..ARTIST };
            let tw = p.text_width(st, choice).min(w * 0.3);
            p.text_in(cx + 2.0, y + 16.0, tw, st, choice);
            let (vx, vy) = (cx + tw + 8.0, y + 12.0);
            p.line((vx - 3.0, vy - 1.5), (vx, vy + 1.5), 1.2, theme::FAINT);
            p.line((vx, vy + 1.5), (vx + 3.0, vy - 1.5), 1.2, theme::FAINT);
            hit(s, Rect::new(cx, y, tw + 14.0, 24.0), Target::MixMenu(opt));
            cx += tw + 22.0;
        }
        let pick = s.settings.on(Opt::MixPick);
        switch(p, s, Rect::new(x + w - 74.0, y, 74.0, 24.0), "Auto pick", pick, Target::Cycle(Opt::MixPick));
        y += 28.0;
    }
    let acts = [
        (Glyph::Mix, false, Target::MixNow),
        (Glyph::Skip, false, Target::MixSkip),
        (Glyph::Repeat, s.settings.on(Opt::MixRepeat), Target::Cycle(Opt::MixRepeat)),
        (Glyph::Order, s.order_menu, Target::OrderMenu),
    ];
    for (n, (g, lit, t)) in acts.into_iter().enumerate() {
        let b = Rect::new(x + n as f32 * 30.0, y, 26.0, 24.0);
        let ink = if lit {
            theme::AUTOMIX
        } else if s.lit(t) {
            TEXT
        } else {
            theme::DIM
        };
        if s.lit(t) {
            p.rect(b.x, b.y, b.w, b.h, 4.0, theme::CONTROL);
        }
        glyph(p, g, (b.x + b.w * 0.5, b.y + b.h * 0.5), ink);
        hit(s, b, t);
    }
    y += 32.0;
    let status = if flow { String::new() } else { s.mix_status() };
    if !status.is_empty() {
        p.text_in(x + 4.0, y + 4.0, w - 8.0, Style { colour: theme::AUTOMIX, ..ARTIST }, &status);
        y += 24.0;
    }
    // A quiet header over the list: its name and how many wait.
    let head = Style { colour: theme::FAINT, ..SMALL };
    let tw = p.text(x + 4.0, y + 8.0, head, "UP NEXT");
    if !s.queue.is_empty() {
        p.text(x + 12.0 + tw, y + 8.0, head, &s.queue.len().to_string());
        // Remove all on the header's right, only while songs wait; its target is a full 48 tall.
        let st = Style { colour: if s.lit(Target::QueueRemoveAll) { TEXT } else { theme::DIM }, ..SMALL };
        let rw = p.text_width(st, "Remove all");
        p.text(x + w - 4.0 - rw, y + 8.0, st, "Remove all");
        hit(s, Rect::new(x + w - rw - 16.0, y - 16.0, rw + 16.0, 48.0), Target::QueueRemoveAll);
    }
    p.rect(x, y + 16.0, w, 1.0, 0.0, theme::SEPARATOR);
    y += 24.0;
    if s.queue.is_empty() {
        for line in ["Add tracks from a track's menu.", "Until then Automix plays the list on screen."] {
            p.text_in(x + 4.0, y + 14.0, w - 8.0, ARTIST, line);
            y += 16.0;
        }
        return;
    }
    // The row each deck's track sits on; a track listed twice is held once.
    let mut held = [None; 2];
    for d in 0..2 {
        held[d] = (0..s.queue.len())
            .find(|&n| s.mix_held[d].as_deref() == Some(s.queue[n].0.as_str()) && held[1 - d] != Some(n));
    }
    let (from, rows) = paged(s, 0, s.queue.len(), r.y + r.h - y);
    let top = y;
    let (moving, landing) = lifted(s, Target::QueueRow, top, from, rows);
    // The row being carried is drawn last, over the others.
    let first = moving.map(|m| m.0);
    for n in (from..from + rows).filter(|&n| Some(n) != first).chain(first) {
        let b = Rect::new(x, top + (n as f32 - from as f32) * QUEUE_ROW, w, 34.0);
        if (from..from + rows).contains(&n) {
            hit(s, b, Target::QueueRow(n));
        }
        // A track on a deck shows which, until it has played and leaves the list.
        let deck = held.iter().position(|&row| row == Some(n));
        let place = deck.map_or_else(|| (n + 1).to_string(), |d| NAMES[d].to_string());
        let ink = if deck.is_some() { theme::AUTOMIX } else { theme::FAINT };
        let names =
            (s.queue[n].1.first().cloned().unwrap_or_default(), s.queue[n].1.get(1).cloned().unwrap_or_default());
        let face = |p: &mut Painter, b: Rect| {
            p.text(b.x + 9.0, b.y + 21.0, Style { colour: ink, ..TAB }, &place);
            let base = if names.1.is_empty() { b.y + 21.0 } else { b.y + 15.0 };
            p.text_in(b.x + 32.0, base, b.w - 80.0, Style { px: 13.0, ..TITLE }, &names.0);
            if !names.1.is_empty() {
                p.text_in(b.x + 32.0, b.y + 28.0, b.w - 80.0, ARTIST, &names.1);
            }
        };
        if let Some(at) = moving.filter(|m| m.0 == n).map(|m| m.1) {
            afloat(p, b, top, rows, at, landing, face);
            continue;
        }
        p.outlined(b.x, b.y, b.w, b.h, 6.0, SURFACE, 1.0, EDGE);
        face(p, b);
        cross(p, s, b, Target::QueueRemove(n));
    }
    y = top + rows as f32 * QUEUE_ROW;
    pager(p, s, Rect::new(x, y, w, PAGER), from, rows, s.queue.len());
}

/// Flow as two lines: the next song, then its planned mix and when, over a 2 pt hairline that fills toward it.
fn flow_lines(p: &mut Painter, s: &State, b: Rect, on: bool) {
    let title = Style { px: 11.0, ..TITLE };
    let Some((e, plan)) = s.flow_next().filter(|_| on) else {
        let (say, then) = if on {
            ("Picking the next song", "Flow plans each mix as it listens")
        } else {
            ("Flow mixes the decks", "Press play and it picks and plans each mix")
        };
        p.text_in(b.x + 2.0, b.y + 11.0, b.w - 4.0, title, say);
        p.text_in(b.x + 2.0, b.y + 25.0, b.w - 4.0, ARTIST, then);
        return;
    };
    let d = (0..2).find(|&d| s.telemetry.decks[d].playing).unwrap_or(0);
    let gone = s.decks[d].seconds(s.telemetry.decks[d].position).max(0.0) as f32;
    let (mix, done) = match plan {
        Some((shape, bars, left)) if left > 0.0 => {
            let t = left.ceil() as u32;
            (format!("{shape}, {bars:.0} bars - in {}:{:02}", t / 60, t % 60), Some(gone / (gone + left as f32)))
        }
        Some((shape, bars, _)) => (format!("{shape}, {bars:.0} bars - mixing"), Some(1.0)),
        None => ("Planning the mix".to_string(), None),
    };
    let name = if e.artist.is_empty() { e.title.to_string() } else { format!("{} - {}", e.title, e.artist) };
    p.text_in(b.x + 2.0, b.y + 11.0, b.w - 4.0, title, &name);
    p.text_in(b.x + 2.0, b.y + 25.0, b.w - 4.0, Style { colour: theme::AUTOMIX, ..ARTIST }, &mix);
    p.rect(b.x, b.y + b.h - 2.0, b.w, 2.0, 1.0, theme::RAISED);
    if let Some(k) = done {
        p.rect(b.x, b.y + b.h - 2.0, b.w * k.clamp(0.02, 1.0), 2.0, 1.0, theme::AUTOMIX);
    }
}

/// Flow or Classic as small text halves of one thin outline; the chosen half is raised.
fn segmented(p: &mut Painter, s: &mut State, r: Rect, flow: bool) {
    use crate::settings::Opt;
    p.outlined(r.x, r.y, r.w, r.h, 5.0, theme::WELL, 1.0, theme::BORDER);
    let half = (r.w - 4.0) * 0.5;
    for (n, name) in ["Flow", "Classic"].into_iter().enumerate() {
        let t = Target::MixPick(Opt::MixFlow, u8::from(n == 0));
        let b = Rect::new(r.x + 2.0 + n as f32 * half, r.y + 2.0, half, r.h - 4.0);
        let chosen = flow == (n == 0);
        if chosen {
            p.rect(b.x, b.y, b.w, b.h, 4.0, theme::RAISED);
        }
        let ink = if chosen {
            TEXT
        } else if s.lit(t) {
            theme::DIM
        } else {
            theme::FAINT
        };
        theme::centred(p, b, theme::style(10.0, Weight::Semibold, ink), name);
        hit(s, b, t);
    }
}

/// Start as a small play icon in Automix's colour; once running, a red stop square.
fn play_button(p: &mut Painter, s: &mut State, r: Rect, on: bool) {
    if s.lit(Target::AutoDj) {
        p.rect(r.x, r.y, r.w, r.h, 4.0, theme::CONTROL);
    }
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    if on {
        p.rect(cx - 4.5, cy - 4.5, 9.0, 9.0, 1.5, RED);
    } else {
        p.tri([(cx - 3.5, cy - 5.5), (cx - 3.5, cy + 5.5), (cx + 5.5, cy)], 1.0, theme::AUTOMIX);
    }
    hit(s, r, Target::AutoDj);
}

#[derive(Clone, Copy)]
enum Glyph {
    Mix,
    Skip,
    Repeat,
    Order,
}

/// A small drawn icon centred on (cx, cy).
fn glyph(p: &mut Painter, g: Glyph, (cx, cy): (f32, f32), ink: u32) {
    match g {
        // Two songs crossing.
        Glyph::Mix => {
            p.line((cx - 8.0, cy - 5.0), (cx + 8.0, cy + 5.0), 1.6, ink);
            p.line((cx - 8.0, cy + 5.0), (cx + 8.0, cy - 5.0), 1.6, ink);
        }
        Glyph::Skip => {
            p.tri([(cx - 7.0, cy - 6.0), (cx - 7.0, cy + 6.0), (cx + 3.0, cy)], 1.0, ink);
            p.rect(cx + 4.5, cy - 6.0, 2.0, 12.0, 1.0, ink);
        }
        Glyph::Repeat => {
            p.arc(cx, cy, 6.5, 1.6, 0.1, 0.75, ink);
            p.tri([(cx + 3.0, cy - 10.0), (cx + 3.0, cy - 3.0), (cx + 8.0, cy - 6.5)], 0.5, ink);
        }
        Glyph::Order => {
            for (n, len) in [16.0, 12.0, 8.0].into_iter().enumerate() {
                p.rect(cx - 8.0, cy - 6.0 + n as f32 * 5.0, len, 2.0, 1.0, ink);
            }
        }
    }
}

/// A setting that is on or off: its name, then a small switch that slides.
fn switch(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Target) {
    let st = Style { colour: if s.lit(t) { TEXT } else { theme::DIM }, ..ARTIST };
    let k = Rect::new(r.x + r.w - 22.0, r.y + 7.0, 22.0, 10.0);
    let tw = p.text_width(st, label);
    p.text(k.x - tw - 6.0, r.y + 16.0, st, label);
    p.rect(k.x, k.y, k.w, k.h, 5.0, if on { theme::AUTOMIX } else { theme::BORDER });
    let knob = if on { k.x + k.w - 5.0 } else { k.x + 5.0 };
    p.disc(knob, k.y + 5.0, 3.5, TEXT, TEXT);
    hit(s, r, t);
}

fn side_info(p: &mut Painter, s: &mut State, r: Rect) {
    let Some(i) = s.selected.map(|i| i as usize).filter(|&i| i < s.entries.len()) else {
        p.text_in(r.x + 12.0, r.y + 20.0, r.w - 24.0, ARTIST, "Select a track to see its details");
        return;
    };
    let mut y = r.y + 8.0;
    for line in info_lines(s, i) {
        if let Line::Item { text, hint, .. } = line {
            if y + 34.0 > r.y + r.h {
                break;
            }
            p.text(r.x + 12.0, y + 11.0, Style { colour: theme::FAINT, ..SMALL }, &hint);
            p.text_in(r.x + 12.0, y + 27.0, r.w - 24.0, Style { px: 13.0, ..TITLE }, &text);
            y += 36.0;
        }
    }
}

fn side_cues(p: &mut Painter, s: &mut State, r: Rect) {
    let d = (0..2).find(|&d| s.telemetry.decks[d].playing).unwrap_or(0);
    let Some(l) = s.decks[d].loaded.as_ref() else {
        p.text_in(r.x + 12.0, r.y + 20.0, r.w - 24.0, ARTIST, "Load a track to see its cues");
        return;
    };
    p.text_in(
        r.x + 12.0,
        r.y + 14.0,
        r.w - 24.0,
        Style { colour: DECK[d], ..SMALL },
        &format!("DECK {}  {}", NAMES[d], l.entry.title),
    );
    let mut y = r.y + 26.0;
    for n in 0..8 {
        let b = Rect::new(r.x + 8.0, y, r.w - 16.0, 34.0);
        let at = s.decks[d].cues[n];
        let colour = cue_colour(s, d, n);
        p.outlined(b.x, b.y, b.w, b.h, 6.0, SURFACE, 1.0, EDGE);
        p.rect(b.x + 4.0, b.y + 5.0, 4.0, b.h - 10.0, 2.0, if at.is_some() { colour } else { theme::FAINT });
        p.text(b.x + 16.0, b.y + 21.0, TAB, &(n + 1).to_string());
        let when = at.map_or_else(
            || "Empty".to_string(),
            |f| {
                let t = s.decks[d].seconds(f);
                format!("{}:{:05.2}", (t / 60.0) as u32, t % 60.0)
            },
        );
        let ink = if at.is_some() { TEXT } else { theme::FAINT };
        p.text(b.x + 40.0, b.y + 21.0, Style { colour: ink, ..ARTIST }, &when);
        hit(s, b, Target::SideCue(d, n));
        y += 38.0;
        if y + 34.0 > r.y + r.h {
            break;
        }
    }
}

/// The brand mark: the icon's bitten donut, then DJ in grey and SUGAR in pink.
/// Returns the right edge.
pub(crate) fn logo(p: &mut Painter, x: f32, cy: f32) -> f32 {
    let named = mark(p, x, cy);
    let st = Style { colour: rgb(0xb0b0b0), ..LOGO };
    let w = p.text(named, cy + st.px * 0.36, st, "DJ ");
    let w2 = p.text(named + w, cy + st.px * 0.36, Style { colour: ACCENT, ..LOGO }, "SUGAR");
    named + w + w2
}

/// How wide each view's tab is in `room`, and how much smaller than usual the names are written (1 when not).
/// Each tab is as wide as its name and an even share of the room left, never narrower than a finger needs; only
/// when the names do not fit even close together are they written smaller.
fn tab_widths<const N: usize>(names: [f32; N], room: f32) -> ([f32; N], f32) {
    const TOUCH: f32 = 24.0;
    const AIR: f32 = 6.0;
    let fit = |small: f32, air: f32| names.map(|w| (w * small + air).max(TOUCH));
    let all = |w: [f32; N]| w.iter().sum::<f32>();
    let small = [1.0, 0.92, 0.84, 0.76, 0.7, 0.62].into_iter().find(|&k| all(fit(k, AIR)) <= room).unwrap_or(0.62);
    // More air widens every tab not held at the least width: halve towards the air that fills the room.
    // At the smallest letters with no room left, the tabs give up a little of their air.
    let least = if all(fit(small, AIR)) > room { 4.0 } else { AIR };
    let (mut low, mut high) = (least, room.max(least));
    for _ in 0..24 {
        let mid = (low + high) * 0.5;
        if all(fit(small, mid)) <= room {
            low = mid;
        } else {
            high = mid;
        }
    }
    (fit(small, low), small)
}

/// The app's mark alone, the bitten donut of its icon drawn on whatever lies beneath; where its name begins is returned.
fn mark(p: &mut Painter, x: f32, cy: f32) -> f32 {
    const PINK: u32 = 0xff2e93;
    let rad = 12.0;
    let k = rad / 98.0;
    let cx = x + rad;
    p.arc(cx, cy, 42.9 * k, 21.75 * k, 0.0, 1.0, rgb(PINK));
    p.arc(cx, cy, 66.5 * k, 16.5 * k, 0.0, 1.0, rgb(PINK));
    p.arc(cx, cy, 88.6 * k, 18.75 * k, 0.215, 0.861, rgb(PINK));
    p.arc(cx, cy, 87.0 * k, 8.0 * k, 0.806, 0.139, rgb(0xffffff));
    let sprinkles = [
        (-75.3, 43.5, 300.0, 0x7ff3ff),
        (-22.6, 62.0, 170.0, 0xfff27a),
        (-41.3, -15.0, 310.0, 0xffffff),
        (43.5, 75.3, 105.0, 0xffffff),
        (62.0, 22.6, 150.0, 0x7ff3ff),
    ];
    for (dx, dy, turn, colour) in sprinkles {
        let (sn, cs) = f32::to_radians(turn).sin_cos();
        let (px, py, half) = (cx + dx * k, cy + dy * k, 4.7 * k);
        p.line((px - cs * half, py - sn * half), (px + cs * half, py + sn * half), 6.6 * k, rgb(colour));
    }
    cx + rad + 8.0
}

/// The seven modes, in the same order on every bar.
const MODES: [(&str, View); 7] = [
    ("Perform", View::Dj),
    ("Prepare", View::Prepare),
    ("Listen", View::Lib),
    ("Lighting", View::Light),
    ("Create", View::Create),
    ("Games", View::Games),
    ("Extra", View::Extra),
];
/// Perform's own panes, picked under the modes while Perform is open.
const PANES: [(&str, View); 5] =
    [("DECKS", View::Dj), ("WAVE", View::Wave), ("FX", View::Fx), ("STREAM", View::Stream), ("CTL", View::Ctl)];
/// The narrow bar's row of modes upright: a thumb's height, an icon over each name. Lying, the
/// row keeps the decks' room: the names alone, a bar's height.
const MODE_ROW: f32 = 48.0;
const MODE_NAME: Style = Style::new(10.5, Weight::Semibold, TEXT);

/// The mode a view is part of: each of Perform's panes is Perform.
pub(crate) fn mode_of(v: View) -> View {
    if PANES.iter().any(|&(_, pane)| pane == v) { View::Dj } else { v }
}

/// The six modes across `r`, each an icon over its name when the row is a thumb's height.
fn modes(p: &mut Painter, s: &mut State, r: Rect) {
    let (widths, small) = tab_widths(MODES.map(|(name, _)| p.text_width(MODE_NAME, name).max(40.0)), r.w);
    let name = Style { px: MODE_NAME.px * small, ..MODE_NAME };
    let mut x = r.x;
    for ((label, v), w) in MODES.into_iter().zip(widths) {
        let b = Rect::new(x, r.y, w, r.h);
        x += w;
        let on = mode_of(s.view) == v;
        if on {
            p.rect(b.x + 2.0, b.y + 4.0, b.w - 4.0, b.h - 8.0, 8.0, theme::RAISED);
            p.rect(b.x + b.w * 0.5 - 10.0, b.y + b.h - 4.0, 20.0, 2.5, 1.2, ACCENT);
        } else if s.pressed(Target::View(v)) {
            p.rect(b.x + 2.0, b.y + 4.0, b.w - 4.0, b.h - 8.0, 9.0, theme::PRESSED);
        }
        let base = if r.h >= MODE_ROW {
            mode_icon(p, v, b.x + b.w * 0.5, b.y + 17.0, if on { ACCENT } else { theme::DIM });
            b.y + 38.0
        } else {
            b.y + b.h * 0.5 + 4.0
        };
        let ink = Style { colour: if on { TEXT } else { theme::DIM }, ..name };
        p.text(b.x + (b.w - p.text_width(ink, label)) * 0.5, base, ink, label);
        hit(s, b, Target::View(v));
    }
}

/// A mode's mark, drawn in lines about `(cx, cy)`.
fn mode_icon(p: &mut Painter, v: View, cx: f32, cy: f32, ink: u32) {
    match v {
        View::Dj => {
            for dx in [-5.5, 5.5] {
                p.outlined(cx + dx - 4.5, cy - 4.5, 9.0, 9.0, 4.5, 0, 1.5, ink);
                p.rect(cx + dx - 1.0, cy - 1.0, 2.0, 2.0, 1.0, ink);
            }
        }
        View::Prepare => {
            for (i, len) in [14.0, 10.0, 12.0].into_iter().enumerate() {
                p.rect(cx - 7.0, cy - 5.0 + i as f32 * 4.5, len, 1.8, 0.9, ink);
            }
        }
        View::Lib => {
            p.disc(cx - 3.0, cy + 3.5, 2.8, ink, ink);
            p.line((cx - 0.4, cy + 3.5), (cx - 0.4, cy - 6.0), 1.6, ink);
            p.line((cx - 0.4, cy - 6.0), (cx + 5.0, cy - 3.5), 1.6, ink);
        }
        View::Light => {
            p.outlined(cx - 5.0, cy - 7.0, 10.0, 10.0, 5.0, 0, 1.5, ink);
            p.rect(cx - 2.5, cy + 4.0, 5.0, 1.6, 0.8, ink);
            p.rect(cx - 1.8, cy + 6.2, 3.6, 1.4, 0.7, ink);
        }
        View::Extra => {
            for (dx, dy) in [(-4.5, -4.5), (4.5, -4.5), (-4.5, 4.5)] {
                p.outlined(cx + dx - 3.5, cy + dy - 3.5, 7.0, 7.0, 2.0, 0, 1.5, ink);
            }
            p.rect(cx + 1.0, cy + 3.8, 7.0, 1.5, 0.75, ink);
            p.rect(cx + 3.8, cy + 1.0, 1.5, 7.0, 0.75, ink);
        }
        View::Create => {
            p.outlined(cx - 8.0, cy - 5.5, 16.0, 11.0, 2.0, 0, 1.5, ink);
            for dx in [-2.7, 2.7] {
                p.rect(cx + dx - 1.0, cy - 5.5, 2.0, 6.5, 0.5, ink);
            }
        }
        _ => {
            p.outlined(cx - 8.5, cy - 5.0, 17.0, 10.0, 5.0, 0, 1.5, ink);
            p.rect(cx - 6.0, cy - 0.7, 5.0, 1.4, 0.7, ink);
            p.rect(cx - 4.2, cy - 2.5, 1.4, 5.0, 0.7, ink);
            p.disc(cx + 3.0, cy + 1.0, 1.1, ink, ink);
            p.disc(cx + 5.2, cy - 1.2, 1.1, ink, ink);
        }
    }
}

/// `items` as a segmented control across `r`: the open one raised with an accent underline; returns the width used.
fn segments<const N: usize>(p: &mut Painter, s: &mut State, items: [(&str, View); N], r: Rect) -> f32 {
    let (widths, small) = tab_widths(items.map(|(label, _)| p.text_width(TAB, label)), r.w);
    let strip: f32 = widths.iter().sum();
    let tab = Style { px: TAB.px * small, ..TAB };
    p.outlined(r.x, r.y + 4.0, strip, r.h - 8.0, 9.0, theme::WELL, 1.0, theme::BORDER);
    let mut bx = r.x;
    for ((label, v), tw) in items.into_iter().zip(widths) {
        let b = Rect::new(bx, r.y + 4.0, tw, r.h - 8.0);
        bx += tw;
        if s.view == v {
            p.glow(b.x + 2.0, b.y + 3.0, b.w - 4.0, b.h - 4.0, 7.0, 4.0, fade(rgb(0x000000), 0x90));
            p.outlined(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0, 7.0, theme::RAISED, 1.0, theme::BORDER);
            p.rect(b.x + b.w * 0.5 - 8.0, b.y + b.h - 5.0, 16.0, 2.0, 1.0, ACCENT);
        } else if s.pressed(Target::View(v)) {
            p.rect(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0, 7.0, theme::PRESSED);
        }
        let ink = Style { colour: if s.view == v { TEXT } else { theme::DIM }, ..tab };
        p.text(b.x + (b.w - p.text_width(ink, label)) * 0.5, b.y + b.h * 0.5 + 4.0, ink, label);
        hit(s, Rect::new(b.x, r.y, b.w, r.h), Target::View(v));
    }
    strip
}

/// The bar on a narrow window, on `fill`: none when it lies as glass over what scrolls under it.
fn toolbar(p: &mut Painter, s: &mut State, r: Rect, row: f32, fill: u32) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, fill);
    p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    let two = r.h > row + TOOLBAR;
    // The app menu button: three lines, the row's whole height to touch.
    let mb = Rect::new(r.x, r.y, 40.0, row);
    if s.app_menu || s.pressed(Target::AppMenu) {
        p.rect(mb.x + 6.0, mb.y + mb.h * 0.5 - 14.0, mb.w - 10.0, 28.0, 6.0, theme::PRESSED);
    }
    for i in 0..3 {
        p.rect(mb.x + 15.0, mb.y + mb.h * 0.5 - 6.0 + i as f32 * 5.5, 14.0, 1.6, 0.8, TEXT);
    }
    hit(s, mb, Target::AppMenu);
    // The name, then the mark alone, give their room up to the six modes as the window narrows.
    let (lx, cy) = (mb.x + mb.w + 4.0, r.y + row * 0.5);
    let x = if r.w < 480.0 {
        mb.x + mb.w
    } else if r.w < 620.0 {
        mark(p, lx, cy)
    } else {
        logo(p, lx, cy) + 12.0
    };
    modes(p, s, Rect::new(x, r.y, (84.0 * MODES.len() as f32).min(r.w - x - 4.0), row));
    s.search_in_bar = false;
    if mode_of(s.view) != View::Dj {
        return;
    }
    // Perform's own panes under the modes: a row of their own when narrow, else before the decks' tools.
    p.rect(r.x, r.y + row - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    let under = Rect::new(r.x, r.y + row, r.w, TOOLBAR);
    let (r, mut x) = if two {
        segments(p, s, PANES, Rect::new(r.x + 6.0, under.y, r.w - 12.0, TOOLBAR));
        p.rect(r.x, under.y + TOOLBAR - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
        (Rect::new(r.x, under.y + TOOLBAR, r.w, TOOLBAR), r.x + 6.0)
    } else {
        let panes = segments(p, s, PANES, Rect::new(r.x + 6.0, under.y, 52.0 * PANES.len() as f32, TOOLBAR));
        (under, r.x + 14.0 + panes)
    };
    let h = r.h - 8.0;
    crate::float::mic_button(p, s, Rect::new(x, r.y + 4.0, h, h));
    x += h + 6.0;
    let rec = s.recorded_secs().map(|t| format!("REC {}:{:02}", t / 60, t % 60));
    let rec_label = rec.as_deref().unwrap_or("REC");
    let [left, right] = s.fore();
    let items: [(&str, bool, Target); 6] = [
        (["LOAD 1", "LOAD 3"][left / 2], s.browser == Some(left), Target::Browse(left)),
        (["LOAD 2", "LOAD 4"][right / 2], s.browser == Some(right), Target::Browse(right)),
        ("FX", s.show_fx, Target::ToggleFx),
        ("SMPL", s.show_samplers, Target::ToggleSamplers),
        ("AUTO", s.auto.is_some(), Target::AutoDj),
        (rec_label, s.recorder.is_some(), Target::Record),
    ];
    for (label, on, t) in items {
        let bw = if label.len() > 6 {
            78.0
        } else if label.len() > 4 {
            58.0
        } else {
            46.0
        };
        let bw = if two { (r.w - 32.0 - h - 6.0) / 6.0 } else { bw };
        let colour = if matches!(t, Target::Record) { RED } else { ACCENT };
        if !two && x + bw > r.w - 110.0 {
            continue;
        }
        button(p, s, Rect::new(x, r.y + 4.0, bw, h), label, on, colour, t);
        x += bw + 4.0;
    }
    let r = if two {
        p.rect(r.x, r.y + TOOLBAR - 1.0, r.w, 1.0, 0.0, EDGE);
        Rect::new(r.x, r.y + TOOLBAR, r.w, TOOLBAR)
    } else {
        r
    };
    let sx = if two { r.x + 6.0 } else { (r.w - 300.0).max(x + 2.0) };
    search_box(p, s, Rect::new(sx, r.y + 5.0, r.w - sx - 8.0, h - 2.0));
}

/// The search field, with its magnifier, the query and its count of matches.
pub(crate) fn search_box(p: &mut Painter, s: &mut State, r: Rect) {
    s.find.field = r;
    let focus = s.search_focus || !s.query.is_empty();
    let edge = if focus { ACCENT } else { theme::BORDER };
    p.outlined(r.x, r.y, r.w, r.h, 6.0, theme::WELL, 1.0, edge);
    let (gx, gy) = (r.x + 15.0, r.y + r.h * 0.5 - 1.0);
    let ink = if focus { ACCENT } else { theme::DIM };
    p.outlined(gx - 4.5, gy - 4.5, 9.0, 9.0, 4.5, 0, 1.5, ink);
    p.line((gx + 3.5, gy + 3.5), (gx + 6.5, gy + 6.5), 1.5, ink);
    hit(s, r, Target::SearchFocus);
    let (tx, base) = (r.x + 28.0, r.y + r.h * 0.5 + 4.0);
    if s.query.is_empty() {
        let hint = s.status.as_deref().unwrap_or("Songs, artists, albums");
        p.text_in(tx, base, r.w - 36.0, Style { colour: theme::FAINT, ..ARTIST }, hint);
    } else {
        let x = clear_x(p, s, r, Target::SearchClear);
        let qw = p.text_in(tx, base, r.w - 68.0 - x, Style { px: 12.0, ..TITLE }, &s.query);
        p.rect(tx + 1.0 + qw, base - 11.0, 1.5, 15.0, 0.0, ACCENT);
        let n = s.shown.len().to_string();
        p.text(r.x + r.w - 6.0 - x - p.text_width(SMALL, &n), base, SMALL, &n);
    }
}

/// A rounded top bar button, outlined in its colour while on.
pub(crate) fn pill(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, colour: u32, target: Target) {
    let fill = if s.pressed(target) {
        theme::PRESSED
    } else if on {
        fade(colour, 0x24)
    } else {
        theme::RAISED
    };
    p.outlined(r.x, r.y, r.w, r.h, 6.0, fill, 1.0, if on { colour } else { theme::RAISED });
    let ink = Style { colour: if on { colour } else { theme::DIM }, ..TAB };
    p.text(r.x + (r.w - p.text_width(ink, label)) * 0.5, r.y + r.h * 0.5 + 4.0, ink, label);
    hit(s, r, target);
}

/// Height of the top bar on a wide window.
pub const TOP_BAR: f32 = 52.0;
/// Height of the footer on a wide window.
pub const FOOTER: f32 = 36.0;
/// The bar under the library's list: what is loaded, or the hint to select a track.
const LIB_BAR: f32 = 32.0;

/// The top bar on a wide window: logo, menu and the three modes on the left, the
/// search in the middle, and the panel switches, recorder and master level on the right; on `fill`, none when
/// it lies as glass over what scrolls under it.
fn top_bar(p: &mut Painter, s: &mut State, r: Rect, fill: u32) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, fill);
    p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    let cy = r.y + r.h * 0.5;
    let mut x = logo(p, r.x + 14.0, cy) + 14.0;
    let mb = Rect::new(x, r.y + 9.0, 34.0, 34.0);
    let fill = if s.app_menu || s.pressed(Target::AppMenu) { theme::PRESSED } else { theme::RAISED };
    p.rect(mb.x, mb.y, mb.w, mb.h, 6.0, fill);
    for i in 0..3 {
        p.rect(mb.x + 10.0, cy - 6.0 + i as f32 * 5.5, 14.0, 1.6, 0.8, TEXT);
    }
    hit(s, mb, Target::AppMenu);
    x += mb.w + 10.0;
    // The modes: performing on the decks, preparing tracks, or just listening through the library.
    let modes = MODES;
    // Narrower tabs below 1400 points leave the effects switch its room beside the search.
    let tw = if r.w < 1400.0 { 68.0 } else { 78.0 };
    p.outlined(x, r.y + 10.0, tw * modes.len() as f32, 32.0, 16.0, theme::CONTROL, 1.0, theme::BORDER);
    for (n, (label, v)) in modes.into_iter().enumerate() {
        let b = Rect::new(x + n as f32 * tw, r.y + 10.0, tw, 32.0);
        let on = mode_of(s.view) == v;
        if on {
            p.rect(b.x + 3.0, b.y + 3.0, b.w - 6.0, b.h - 6.0, 13.0, ACCENT);
        } else if s.pressed(Target::View(v)) {
            p.rect(b.x + 3.0, b.y + 3.0, b.w - 6.0, b.h - 6.0, 13.0, theme::PRESSED);
        }
        let ink = Style { colour: if on { rgb(0x151329) } else { theme::DIM }, ..TAB };
        p.text(b.x + (b.w - p.text_width(ink, label)) * 0.5, cy + 4.0, ink, label);
        hit(s, b, Target::View(v));
    }
    let left = x + tw * modes.len() as f32 + 16.0;
    // From the right: settings, the master level, then the switches while they fit.
    let g = Rect::new(r.x + r.w - 42.0, r.y + 9.0, 34.0, 34.0);
    let fill = if s.pressed(Target::Prefs(0)) { theme::PRESSED } else { theme::RAISED };
    p.rect(g.x, g.y, g.w, g.h, 6.0, fill);
    let (gx, gy) = (g.x + g.w * 0.5, cy);
    for k in 0..6 {
        let (sn, cs) = (k as f32 * std::f32::consts::FRAC_PI_3).sin_cos();
        p.line((gx + cs * 5.0, gy + sn * 5.0), (gx + cs * 8.0, gy + sn * 8.0), 2.4, theme::DIM);
    }
    p.outlined(gx - 5.5, gy - 5.5, 11.0, 11.0, 5.5, fill, 1.8, theme::DIM);
    hit(s, g, Target::Prefs(0));
    let search_min = 180.0;
    // The mic: a tap turns it on, holding opens its window; the arrow beside it picks the microphone.
    let pick = Rect::new(g.x - 30.0, r.y + 9.0, 22.0, 34.0);
    bar_drop(p, s, pick, Target::BarMenu(1));
    let mic = Rect::new(pick.x - 35.0, r.y + 9.0, 34.0, 34.0);
    crate::float::mic_button(p, s, mic);
    let mut right = mic.x - 8.0;
    let rec = s.recorded_secs().map(|t| format!("REC {}:{:02}", t / 60, t % 60));
    let mix = s.readymix.as_deref().map(crate::readymix::Run::label);
    let items: [(&str, bool, u32, Target); 5] = [
        (rec.as_deref().unwrap_or("REC"), s.recorder.is_some(), RED, Target::Record),
        (mix.as_deref().unwrap_or("Automix"), s.auto.is_some() || mix.is_some(), ACCENT, Target::AutoDj),
        ("Samplers", s.show_samplers, ACCENT, Target::ToggleSamplers),
        ("FX", s.show_fx, theme::ACCENT, Target::ToggleFx),
        ("Waveforms", s.show_waves, ACCENT, Target::ToggleWaves),
    ];
    // The switches come before the meter and the waveforms' look: those go first when the six modes crowd.
    let switches: f32 = items[..4].iter().map(|it| p.text_width(TAB, it.0) + 36.0).sum();
    let search_min = search_min + switches;
    // The main output: its meter, and a tap for the device it plays on.
    let mw = 190.0;
    if right - mw > left + search_min {
        right -= mw;
        let m = Rect::new(right, r.y + 9.0, mw, 34.0);
        let fill = if s.pressed(Target::BarMenu(2)) { theme::PRESSED } else { theme::RAISED };
        p.rect(m.x, m.y, m.w, m.h, 6.0, fill);
        p.text(m.x + 12.0, cy + 4.0, Style { colour: theme::DIM, ..SMALL }, "MASTER");
        chevron(p, m.x + m.w - 13.0, cy, theme::DIM);
        let vx = m.x + 60.0;
        let vw = m.w - 82.0;
        for (c, &v) in s.telemetry.main_peak.iter().enumerate() {
            let y = cy - 5.0 + c as f32 * 6.0;
            p.rect(vx, y, vw, 4.0, 2.0, theme::WELL);
            let v = v.clamp(0.0, 1.0);
            let colour = if v > 0.95 {
                RED
            } else if v > 0.8 {
                AMBER
            } else {
                GREEN
            };
            p.rect(vx, y, vw * v, 4.0, 2.0, colour);
        }
        hit(s, m, Target::BarMenu(2));
        right -= 8.0;
    }
    // The waveforms' look, by name.
    let look = crate::settings::WAVE_LOOKS[usize::from(s.settings.get(crate::settings::Opt::WaveLook))];
    // Its name only where the window has the room; else the mark alone.
    let named = r.w >= 1500.0;
    let lw = if named { p.text_width(TAB, look) + 58.0 } else { 46.0 };
    if right - lw > left + search_min {
        right -= lw;
        let b = Rect::new(right, r.y + 9.0, lw, 34.0);
        let t = Target::BarMenu(0);
        p.rect(b.x, b.y, b.w, b.h, 6.0, if s.pressed(t) { theme::PRESSED } else { theme::RAISED });
        // A small waveform as the mark.
        for (k, v) in [0.35f32, 0.8, 0.55, 1.0, 0.45, 0.7].into_iter().enumerate() {
            p.rect(b.x + 10.0 + k as f32 * 3.0, cy - 6.0 * v, 2.0, 12.0 * v, 1.0, AMBER);
        }
        if named {
            p.text(b.x + 34.0, cy + 4.0, Style { colour: TEXT, ..TAB }, look);
        }
        chevron(p, b.x + b.w - 13.0, cy, theme::DIM);
        hit(s, b, t);
        right -= 8.0;
    }
    let search_min = search_min - switches;
    for (label, on, colour, t) in items {
        let bw = p.text_width(TAB, label) + 28.0;
        if right - bw < left + search_min {
            break;
        }
        right -= bw;
        pill(p, s, Rect::new(right, r.y + 9.0, bw, 34.0), label, on, colour, t);
        right -= 8.0;
    }
    // The search, centred on the window while there is room, else in the gap.
    let sw = (right - left - 8.0).min(560.0);
    let sx = ((r.w - sw) * 0.5).clamp(left, right - sw);
    s.search_in_bar = true;
    search_box(p, s, Rect::new(sx, r.y + 9.0, sw, 34.0));
}

/// A downward arrow, as on a field that opens a menu.
fn chevron(p: &mut Painter, x: f32, y: f32, ink: u32) {
    p.line((x - 3.5, y - 1.5), (x, y + 2.0), 1.4, ink);
    p.line((x, y + 2.0), (x + 3.5, y - 1.5), 1.4, ink);
}

/// A narrow button of the top bar that opens a menu.
fn bar_drop(p: &mut Painter, s: &mut State, b: Rect, t: Target) {
    p.rect(b.x, b.y, b.w, b.h, 6.0, if s.pressed(t) { theme::PRESSED } else { theme::RAISED });
    chevron(p, b.x + b.w * 0.5, b.y + b.h * 0.5, theme::DIM);
    hit(s, b, t);
}

/// The footer on a wide window: expand the library, what the app is busy with, and the side panel.
fn footer(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
    p.rect(r.x, r.y, r.w, 1.0, 0.0, theme::SEPARATOR);
    let b = Rect::new(r.x + 8.0, r.y + 5.0, 150.0, r.h - 10.0);
    let label = if s.lib_expanded { "Collapse Browser" } else { "Expand Browser" };
    pill(p, s, b, label, s.lib_expanded, ACCENT, Target::ToggleExpand);
    let busy = s.status.clone().unwrap_or_else(|| tracks(s.shown.len()));
    p.text_in(b.x + b.w + 16.0, r.y + r.h * 0.5 + 4.0, r.w - 360.0, Style { colour: theme::DIM, ..ARTIST }, &busy);
    let b = Rect::new(r.x + r.w - 158.0, r.y + 5.0, 150.0, r.h - 10.0);
    pill(p, s, b, "Side Panel", s.side_panel, ACCENT, Target::ToggleSide);
}

/// Each deck's effect unit: three slots in series, each its effect's name (tap for the list),
/// an on button and its knob, then the unit's dry/wet mix.
fn effects(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
    // The Beat FX in the middle, as wide as the mixer above it, where the window has the room.
    let centre = if r.w >= 1000.0 { crate::sugardeck::MIXER + 2.0 } else { 0.0 };
    let half = ((r.w - centre) * 0.5).floor();
    let top = (r.h * 0.46).round();
    let kinds = djsugar_engine::AVAILABLE_EFFECTS.len() as u8 + 1;
    let name_ink = Style::new(12.0, Weight::Regular, theme::DIM);
    if centre > 0.0 {
        beat_fx(p, s, Rect::new(r.x + half, r.y, r.w - 2.0 * half, r.h), top);
    }
    for d in s.fore() {
        let x0 = r.x + (d % 2) as f32 * (r.w - half);
        let mix_w = 84.0_f32.min(half * 0.2);
        let cell = ((half - mix_w) / 3.0).floor();
        let (slots, mix) = s.fx[d];
        for (i, &(kind, on, meta)) in slots.iter().enumerate() {
            let c = Rect::new(x0 + i as f32 * cell, r.y, cell, r.h);
            p.rect(c.x + c.w - 1.0, c.y, 1.0, c.h, 0.0, theme::SEPARATOR);
            // The effect before and the one after, either side of the name and its list.
            let step = 26.0;
            for (side, by) in [(0.0, kinds - 1), (1.0, 1)] {
                let b = Rect::new(c.x + 4.0 + side * (c.w - step - 9.0), c.y + 2.0, step, top - 2.0);
                let t = Target::FxPick(d, i, (kind + by) % kinds);
                if s.pressed(t) {
                    p.rect(b.x, b.y + 2.0, b.w, b.h - 4.0, 5.0, theme::PRESSED);
                }
                let (ax, ay, k) = (b.x + b.w * 0.5, b.y + b.h * 0.5, if side == 0.0 { 1.0 } else { -1.0 });
                p.line((ax + 2.0 * k, ay - 4.0), (ax - 2.0 * k, ay), 1.4, theme::DIM);
                p.line((ax - 2.0 * k, ay), (ax + 2.0 * k, ay + 4.0), 1.4, theme::DIM);
                hit(s, b, t);
            }
            let name = djsugar_engine::effect_name(f64::from(kind));
            let name = if name.is_empty() { "No effect" } else { name };
            let nb = Rect::new(c.x + 4.0 + step, c.y + 2.0, c.w - 2.0 * step - 9.0, top - 2.0);
            if s.pressed(Target::FxName(d, i)) || s.fx_menu == Some((d, i)) {
                p.rect(nb.x, nb.y + 2.0, nb.w, nb.h - 4.0, 5.0, theme::PRESSED);
            }
            let ink = Style { colour: if kind > 0 { TEXT } else { theme::DIM }, ..name_ink };
            let tw = p.text_width(ink, name).min(nb.w - 18.0);
            let tx = nb.x + (nb.w - tw - 12.0) * 0.5;
            p.text_in(tx, nb.y + nb.h * 0.5 + 4.0, nb.w - 18.0, ink, name);
            let (ax, ay) = (tx + tw + 8.0, nb.y + nb.h * 0.5);
            p.line((ax - 3.0, ay - 1.5), (ax, ay + 1.5), 1.3, theme::DIM);
            p.line((ax, ay + 1.5), (ax + 3.0, ay - 1.5), 1.3, theme::DIM);
            hit(s, nb, Target::FxName(d, i));
            let low = Rect::new(c.x, c.y + top, c.w - 1.0, c.h - top);
            let ob = Rect::new(low.x + 8.0, low.y + (low.h - 22.0) * 0.5 - 1.0, 36.0, 22.0);
            let lit = on && kind > 0;
            let fill = if lit {
                DECK[d]
            } else if s.pressed(Target::FxOn(d, i)) {
                theme::PRESSED
            } else {
                theme::PANEL
            };
            p.outlined(ob.x, ob.y, ob.w, ob.h, 5.0, fill, 1.0, if lit { DECK[d] } else { theme::BORDER });
            let ink = Style { colour: if lit { rgb(0x151329) } else { theme::DIM }, ..TAB };
            p.text(ob.x + (ob.w - p.text_width(ink, "ON")) * 0.5, ob.y + 15.0, ink, "ON");
            hit(s, ob, Target::FxOn(d, i));
            // Its three knobs: STRENGTH (dry to wet), VOLUME and DELAY, each named, or read while away from rest.
            let (level, delay) = s.fx_more[d][i];
            let room = low.x + low.w - (ob.x + ob.w + 6.0);
            let kw = ((room / 3.0) - 8.0).min(low.h - 14.0).clamp(12.0, 26.0);
            let pitch = (room / 3.0).max(kw + 2.0);
            let knobs = [
                (meta, "STR".to_string(), Target::FxMeta(d, i)),
                (
                    level,
                    if level < 0.995 { format!("{:.0}%", level * 100.0) } else { "VOL".into() },
                    Target::FxLevel(d, i),
                ),
                (
                    delay,
                    if delay > 0.0 { crate::state::delay_label(delay) } else { "DLY".into() },
                    Target::FxDelay(d, i),
                ),
            ];
            for (n, (v, label, t)) in knobs.into_iter().enumerate() {
                let x = ob.x + ob.w + 6.0 + n as f32 * pitch + (pitch - kw) * 0.5;
                let kb = Rect::new(x, low.y + 2.0, kw, kw + 10.0);
                knob(p, s, kb, v, DECK[d], &label, t);
            }
        }
        let m = Rect::new(x0 + 3.0 * cell, r.y, half - 3.0 * cell, r.h);
        let label = Style { colour: DECK[d], ..SMALL };
        let text = ["FX 1 MIX", "FX 2 MIX", "FX 3 MIX", "FX 4 MIX"][d];
        p.text(m.x + (m.w - p.text_width(label, text)) * 0.5, m.y + top * 0.5 + 4.0, label, text);
        let kw = (m.h - top - 8.0).min(30.0);
        knob(
            p,
            s,
            Rect::new(m.x + (m.w - kw) * 0.5, m.y + top + (m.h - top - kw) * 0.5 + 1.0, kw, kw + 10.0),
            mix,
            DECK[d],
            "",
            Target::FxMix(d),
        );
    }
    p.rect(r.x, r.y + top, r.w, 1.0, 0.0, theme::SEPARATOR);
    p.rect(r.x + half - 1.0, r.y, 1.0, r.h, 0.0, theme::BORDER);
    if centre > 0.0 {
        p.rect(r.x + r.w - half, r.y, 1.0, r.h, 0.0, theme::BORDER);
    }
}

/// The Beat FX: its effect between the one before and after, then on, the decks it takes and its length.
fn beat_fx(p: &mut Painter, s: &mut State, r: Rect, top: f32) {
    use crate::state::BEAT_LENGTHS;
    let b = s.beat_fx;
    let kinds = djsugar_engine::AVAILABLE_EFFECTS.len() as u8 + 1;
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::RAISED);
    let step = 24.0;
    for (side, by) in [(0.0, kinds - 1), (1.0, 1)] {
        let a = Rect::new(r.x + 4.0 + side * (r.w - step - 8.0), r.y + 2.0, step, top - 2.0);
        let t = Target::BeatFxPick((b.kind + by) % kinds);
        if s.pressed(t) {
            p.rect(a.x, a.y + 2.0, a.w, a.h - 4.0, 5.0, theme::PRESSED);
        }
        let (ax, ay, k) = (a.x + a.w * 0.5, a.y + a.h * 0.5, if side == 0.0 { 1.0 } else { -1.0 });
        p.line((ax + 2.0 * k, ay - 4.0), (ax - 2.0 * k, ay), 1.4, theme::DIM);
        p.line((ax - 2.0 * k, ay), (ax + 2.0 * k, ay + 4.0), 1.4, theme::DIM);
        hit(s, a, t);
    }
    let nb = Rect::new(r.x + 4.0 + step, r.y + 2.0, r.w - 2.0 * step - 8.0, top - 2.0);
    if s.pressed(Target::BeatFxName) || s.beat_menu {
        p.rect(nb.x, nb.y + 2.0, nb.w, nb.h - 4.0, 5.0, theme::PRESSED);
    }
    let tag = Style { colour: ACCENT, ..SMALL };
    let name = djsugar_engine::effect_name(f64::from(b.kind));
    let name = if name.is_empty() { "No effect" } else { name };
    let ink = Style::new(12.0, Weight::Regular, if b.kind > 0 { TEXT } else { theme::DIM });
    let lead = p.text_width(tag, "BEAT FX") + 8.0;
    let tw = p.text_width(ink, name).min(nb.w - lead - 18.0);
    let tx = nb.x + (nb.w - lead - tw - 12.0) * 0.5;
    let base = nb.y + nb.h * 0.5 + 4.0;
    p.text(tx, base - 0.5, tag, "BEAT FX");
    p.text_in(tx + lead, base, nb.w - lead - 18.0, ink, name);
    let (ax, ay) = (tx + lead + tw + 8.0, nb.y + nb.h * 0.5);
    p.line((ax - 3.0, ay - 1.5), (ax, ay + 1.5), 1.3, theme::DIM);
    p.line((ax, ay + 1.5), (ax + 3.0, ay - 1.5), 1.3, theme::DIM);
    hit(s, nb, Target::BeatFxName);
    // ON, the decks, the length: one row under the name.
    let low = Rect::new(r.x + 8.0, r.y + top + 1.0, r.w - 16.0, r.h - top - 1.0);
    let bh = 22.0f32.min(low.h - 6.0);
    let y = low.y + (low.h - bh) * 0.5;
    let ob = Rect::new(low.x, y, 36.0, bh);
    let lit = b.on && b.kind > 0;
    let fill = if lit {
        ACCENT
    } else if s.pressed(Target::BeatFxOn) {
        theme::PRESSED
    } else {
        theme::PANEL
    };
    p.outlined(ob.x, ob.y, ob.w, ob.h, 5.0, fill, 1.0, if lit { ACCENT } else { theme::BORDER });
    let on_ink = Style { colour: if lit { rgb(0x151329) } else { theme::DIM }, ..TAB };
    p.text(ob.x + (ob.w - p.text_width(on_ink, "ON")) * 0.5, ob.y + bh * 0.5 + 4.0, on_ink, "ON");
    hit(s, ob, Target::BeatFxOn);
    let sw = 30.0;
    let sx = ob.x + ob.w + 6.0;
    p.outlined(sx, y, 3.0 * sw, bh, 5.0, theme::WELL, 1.0, theme::BORDER);
    for (n, (label, route)) in [("A", 1u8), ("B", 2), ("A+B", 3)].into_iter().enumerate() {
        let c = Rect::new(sx + n as f32 * sw, y, sw, bh);
        let t = Target::BeatFxRoute(route);
        let on = b.route == route;
        if on || s.pressed(t) {
            let tint = if on { fade(ACCENT, 0x40) } else { theme::PRESSED };
            p.rect(c.x + 2.0, c.y + 2.0, c.w - 4.0, c.h - 4.0, 4.0, tint);
        }
        let ink = Style { colour: if on { TEXT } else { theme::DIM }, ..SMALL };
        p.text(c.x + (c.w - p.text_width(ink, label)) * 0.5, c.y + bh * 0.5 + 3.5, ink, label);
        hit(s, c, t);
    }
    // The length between a step shorter and a step longer; an effect with none shows a dash.
    let lx = sx + 3.0 * sw + 6.0;
    let lw = low.x + low.w - lx;
    p.outlined(lx, y, lw, bh, 5.0, theme::WELL, 1.0, theme::BORDER);
    let len = if b.beats > 0.0 { crate::state::beats_label(f64::from(b.beats)) } else { "-".to_string() };
    let shown = b.beats > 0.0;
    let ink = Style { colour: if shown { AMBER } else { theme::DIM }, ..TAB };
    p.text(lx + (lw - p.text_width(ink, &len)) * 0.5, y + bh * 0.5 + 4.0, ink, &len);
    for (side, by) in [(0.0, -1i8), (1.0, 1)] {
        let a = Rect::new(lx + side * (lw - 18.0), y, 18.0, bh);
        let t = Target::BeatFxBeats(by);
        let shortest = by < 0 && b.beats <= BEAT_LENGTHS[0];
        let longest = by > 0 && b.beats >= BEAT_LENGTHS[BEAT_LENGTHS.len() - 1];
        let ink = if shown && !shortest && !longest { GREY } else { theme::FAINT };
        let (ax, ay, k) = (a.x + a.w * 0.5, a.y + a.h * 0.5, if side == 0.0 { 1.0 } else { -1.0 });
        if s.pressed(t) {
            p.rect(a.x + 1.0, a.y + 1.0, a.w - 2.0, a.h - 2.0, 4.0, theme::PRESSED);
        }
        p.line((ax + 2.0 * k, ay - 3.5), (ax - 2.0 * k, ay), 1.3, ink);
        p.line((ax - 2.0 * k, ay), (ax + 2.0 * k, ay + 3.5), 1.3, ink);
        hit(s, a, t);
    }
}

/// The effects the Beat FX can load, by group, the loaded one ticked.
fn beat_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    if !s.beat_menu {
        return;
    }
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let now = s.beat_fx.kind;
    let name = |k: u8| djsugar_engine::effect_name(f64::from(k));
    let mut lines = vec![Line::item("No effect", Target::BeatFxPick(0)).mark(Mark::Check(now == 0)), Line::Rule];
    for ((group, kinds), id) in FX_GROUPS.iter().zip(0u8..) {
        let hint = if kinds.contains(&now) { name(now) } else { "" };
        lines.push(Line::sub(*group, id).hint(hint.to_string()));
    }
    let (open, r) = theme::menu(p, s, s.menu_at, screen, &lines);
    let (Some(top), Some((_, kinds))) = (open, s.submenu.and_then(|id| FX_GROUPS.get(usize::from(id)))) else { return };
    let sub: Vec<Line> =
        kinds.iter().map(|&k| Line::item(name(k), Target::BeatFxPick(k)).mark(Mark::Check(now == k))).collect();
    theme::submenu(p, s, r, top, screen, &sub);
}

/// The effects a slot can load, the loaded one ticked.
fn fx_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some((d, slot)) = s.fx_menu else { return };
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let now = s.fx[d].0[slot].0;
    let name = |k: u8| djsugar_engine::effect_name(f64::from(k));
    let mut lines = vec![Line::item("Empty", Target::FxPick(d, slot, 0)).mark(Mark::Check(now == 0))];
    if now > 0 {
        lines.push(Line::item("Parameters", Target::FxEdit(d, slot)).hint(name(now).to_string()));
    }
    lines.push(Line::Rule);
    for ((group, kinds), id) in FX_GROUPS.iter().zip(0u8..) {
        let hint = if kinds.contains(&now) { name(now) } else { "" };
        lines.push(Line::sub(*group, id).hint(hint.to_string()));
    }
    let (open, r) = theme::menu(p, s, s.menu_at, screen, &lines);
    let (Some(top), Some((_, kinds))) = (open, s.submenu.and_then(|id| FX_GROUPS.get(usize::from(id)))) else { return };
    let sub: Vec<Line> =
        kinds.iter().map(|&k| Line::item(name(k), Target::FxPick(d, slot, k)).mark(Mark::Check(now == k))).collect();
    theme::submenu(p, s, r, top, screen, &sub);
}

/// The XY pad opened on a deck's effect: a square to drag through the effect's first two parameters, and a strip of
/// other effects to switch to while it stays open.
fn fx_xy(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    use crate::state::FX_LIST;
    let Some(o) = s.fx_xy else { return };
    let d = o.deck;
    let kind = s.fx[d].0[0].0;
    p.layer();
    hit(s, Rect::new(0.0, 0.0, w, h), Target::MenuClose);
    let (pad, head, cols, row) = (10.0, 26.0, 5usize, 24.0);
    let side = (w.min(h) * 0.42).clamp(140.0, 260.0);
    let cw = side + 2.0 * pad;
    let ch = head + side + pad + 2.0 * (row + 4.0) + pad;
    let r = Rect::new(
        (o.at.0 - cw * 0.5).clamp(4.0, (w - cw - 4.0).max(4.0)),
        (o.at.1 - ch - 12.0).clamp(4.0, (h - ch - 4.0).max(4.0)),
        cw,
        ch,
    );
    p.glow(r.x, r.y + 4.0, r.w, r.h, 10.0, 14.0, fade(rgb(0x000000), 0xa0));
    p.outlined(r.x, r.y, r.w, r.h, 10.0, theme::MENU, 1.0, theme::MENU_BORDER);
    hit(s, r, Target::MenuBody);
    let names = djsugar_engine::parameter_names(f64::from(kind));
    let title = Style::new(13.0, Weight::Bold, TEXT);
    let name = djsugar_engine::effect_name(f64::from(kind));
    p.text(r.x + pad, r.y + 18.0, title, name);
    let tw = p.text_width(title, name);
    let note = Style::new(10.0, Weight::Regular, theme::DIM);
    p.text(r.x + pad + tw + 8.0, r.y + 18.0, note, &format!("on box {}", o.pad + 1));
    p.rect(r.x + pad, r.y + 22.0, 18.0, 2.0, 1.0, crate::fxpads::colour(kind));
    let sq = Rect::new(r.x + pad, r.y + head, side, side);
    p.rect(sq.x, sq.y, sq.w, sq.h, 8.0, theme::WELL);
    for k in 1..4 {
        let f = k as f32 / 4.0;
        p.rect(sq.x + sq.w * f, sq.y + 6.0, 1.0, sq.h - 12.0, 0.0, fade(TEXT, 0x14));
        p.rect(sq.x + 6.0, sq.y + sq.h * f, sq.w - 12.0, 1.0, 0.0, fade(TEXT, 0x14));
    }
    let (px, py) = (sq.x + sq.w * o.xy.0, sq.y + sq.h * (1.0 - o.xy.1));
    p.rect(px, sq.y + 4.0, 1.0, sq.h - 8.0, 0.0, fade(DECK[d], 0x70));
    p.rect(sq.x + 4.0, py, sq.w - 8.0, 1.0, 0.0, fade(DECK[d], 0x70));
    p.glow(px - 9.0, py - 9.0, 18.0, 18.0, 9.0, 10.0, fade(DECK[d], 0x90));
    p.rect(px - 6.0, py - 6.0, 12.0, 12.0, 6.0, DECK[d]);
    let label = Style::new(10.0, Weight::Regular, theme::DIM);
    let axis = |i: usize| names.get(i).copied().unwrap_or("");
    p.text(sq.x + 6.0, sq.y + sq.h - 6.0, label, &format!("{} >", axis(0)));
    p.text(sq.x + 6.0, sq.y + 14.0, label, &format!("^ {}", axis(1)));
    hit(s, sq, Target::FxXyPad);
    let bw = (side - (cols as f32 - 1.0) * 4.0) / cols as f32;
    for i in 0..2 * cols {
        let c = Rect::new(
            sq.x + (i % cols) as f32 * (bw + 4.0),
            sq.y + side + pad + (i / cols) as f32 * (row + 4.0),
            bw,
            row,
        );
        let (t, name) = if i == 2 * cols - 1 {
            (Target::FxListStep(d), ">")
        } else {
            let k = FX_LIST[(s.fx_list_at[d] + i) % FX_LIST.len()];
            (Target::FxXyPick(k), djsugar_engine::effect_name(f64::from(k)))
        };
        let lit = t == Target::FxXyPick(kind);
        let fill = if lit {
            fade(DECK[d], 0x66)
        } else if s.pressed(t) {
            theme::PRESSED
        } else {
            theme::CONTROL
        };
        p.outlined(c.x, c.y, c.w, c.h, c.h * 0.5, fill, 1.0, if lit { DECK[d] } else { theme::BORDER });
        let st = Style::new(10.0, Weight::Bold, if lit { TEXT } else { theme::DIM });
        let tw = p.text_width(st, name).min(c.w - 6.0);
        p.text_in(c.x + (c.w - tw) * 0.5, c.y + c.h * 0.5 + 3.6, c.w - 6.0, st, name);
        hit(s, c, t);
    }
}

/// The effects by what they do, as their places in the engine's list.
const FX_GROUPS: [(&str, &[u8]); 6] = [
    ("Echo", &[1, 9, 22, 18, 12, 8, 17, 23]),
    ("Space", &[2, 16]),
    ("Filter", &[3, 15, 6, 4, 14]),
    ("Rhythm", &[7, 19, 20, 10, 24]),
    ("Tone", &[5, 13, 11, 21, 25]),
    ("Utility", &[26, 27, 28, 29, 30, 31]),
];

/// The open slot's own parameters, each a slider: drag to set, double-click for where it starts.
fn fx_edit(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some((d, slot)) = s.fx_edit else { return };
    let kind = f64::from(s.fx[d].0[slot].0);
    let names = djsugar_engine::parameter_names(kind);
    p.layer();
    hit(s, Rect::new(0.0, 0.0, w, h), Target::MenuClose);
    let (row, pad, head) = (30.0, 12.0, 34.0);
    let cw = 340.0_f32.min(w - 8.0);
    let ch = head + row * names.len() as f32 + pad;
    let r = Rect::new(
        (s.menu_at.0 - cw * 0.5).clamp(4.0, (w - cw - 4.0).max(4.0)),
        (s.menu_at.1 - ch - 8.0).clamp(4.0, (h - ch - 4.0).max(4.0)),
        cw,
        ch,
    );
    p.glow(r.x, r.y + 4.0, r.w, r.h, 6.0, 12.0, fade(rgb(0x000000), 0xa0));
    p.outlined(r.x, r.y, r.w, r.h, 6.0, theme::MENU, 1.0, theme::MENU_BORDER);
    hit(s, r, Target::MenuBody);
    let title = Style::new(13.0, Weight::Bold, TEXT);
    p.text(r.x + pad, r.y + 22.0, title, djsugar_engine::effect_name(kind));
    let label = Style::new(12.0, Weight::Regular, theme::DIM);
    let name_w = 84.0;
    for (k, name) in names.iter().enumerate() {
        let y = r.y + head + row * k as f32;
        p.text_in(r.x + pad, y + row * 0.5 + 4.0, name_w - 6.0, label, name);
        let bar = Rect::new(r.x + pad + name_w, y + 4.0, r.w - 2.0 * pad - name_w - 36.0, row - 8.0);
        let v = s.fx_params[k].clamp(0.0, 1.0);
        p.rect(bar.x, bar.y + bar.h * 0.5 - 2.0, bar.w, 4.0, 2.0, theme::WELL);
        p.rect(bar.x, bar.y + bar.h * 0.5 - 2.0, bar.w * v, 4.0, 2.0, DECK[d]);
        p.rect(bar.x + bar.w * v - 5.0, bar.y + bar.h * 0.5 - 7.0, 10.0, 14.0, 3.0, TEXT);
        let shown = format!("{:.0}", v * 100.0);
        p.text(r.x + r.w - pad - p.text_width(label, &shown), y + row * 0.5 + 4.0, label, &shown);
        hit(s, bar, Target::FxParam(k));
    }
}

fn samplers(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, INK);
    // The picked sound's strength, volume and delay at the bar's end, across its height's middle.
    let lw = (r.w * 0.28).clamp(220.0, 380.0);
    let sh = crate::classic::sample_strip_height(r.h);
    crate::classic::sample_strip(p, s, Rect::new(r.x + r.w - lw - 8.0, r.y + (r.h - sh) * 0.5, lw, sh));
    let r = Rect::new(r.x, r.y, r.w - lw - 8.0, r.h);
    let n = ((r.w - 16.0) / 110.0).floor().clamp(4.0, 16.0) as usize;
    let bw = (r.w - 16.0) / n as f32 - 4.0;
    for i in 0..n {
        let name = crate::state::sample_name(s, i);
        let b = Rect::new(r.x + 8.0 + i as f32 * (bw + 4.0), r.y + 6.0, bw, r.h - 12.0);
        p.outlined(b.x, b.y, b.w, b.h, 5.0, SURFACE, 1.0, EDGE);
        p.rect(b.x, b.y + 4.0, 3.0, b.h - 8.0, 1.5, ACCENT);
        p.text(b.x + 8.0, b.y + 12.0, SMALL, &(i + 1).to_string());
        p.text_in(b.x + 8.0, b.y + b.h - 7.0, b.w - 12.0, PAD_TEXT, &name);
        hit(s, b, Target::Sampler(i));
    }
}

const WAVE_INKS: [u32; 4] = [rgb(0xa8380e), rgb(0xe8621a), rgb(0xf5a02a), rgb(0xffd98a)];
/// The Cool look: deep blue for the whole level, then blue, cyan and near white.
const COOL_INKS: [u32; 4] = [rgb(0x1d2f86), rgb(0x2f6bff), rgb(0x45c6f2), rgb(0xdff6ff)];

/// The least height a deck's scrolling wave is drawn in.
const WAVE_LEAST: f32 = 34.0;

fn waveforms(p: &mut Painter, s: &mut State, r: Rect) {
    // All four where there is room for them, else the two decks that are forward.
    let all = s.four() && r.h >= 4.0 * WAVE_LEAST;
    let (four, fore) = ([0, 1, 2, 3], s.fore());
    let decks = if all { &four[..] } else { &fore[..] };
    let h = (r.h / decks.len() as f32).floor();
    for (n, &d) in decks.iter().enumerate() {
        scrolling(p, s, Rect::new(r.x, r.y + n as f32 * h, r.w, h - 1.0), d);
    }
}

/// A thin bar at the right of a scrolled list, sized and placed by how much of it shows; none when all of it does.
fn scroll_bar(p: &mut Painter, area: Rect, scroll: f32, content: f32) {
    if content <= area.h + 1.0 {
        return;
    }
    let h = (area.h * area.h / content).max(24.0);
    let y = area.y + (area.h - h) * (scroll / (content - area.h)).clamp(0.0, 1.0);
    p.rect(area.x + area.w - 4.0, y, 3.0, h, 1.5, EDGE);
}

fn scrolling(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, rgb(0x101012));
    hit(s, r, Target::WaveDeck(d));
    let deck = &s.decks[d];
    let pos = s.telemetry.decks[d].position;
    let mid = r.y + r.h * 0.5;
    let speed = 1.0 + deck.rate * s.settings.rate_range() as f32;
    let per_px = s.wave_per_px(d);
    let step = (per_px / (DETAIL_FRAMES as f64 * 0.5)) as f32;
    let left = pos - per_px * f64::from(r.w) * 0.5;
    if let Some(l) = &deck.loaded {
        if let Some((a, b)) = deck.loop_range {
            let x0 = (((a - left) / per_px) as f32).clamp(0.0, r.w);
            let x1 = (((b - left) / per_px) as f32).clamp(0.0, r.w);
            p.rect(r.x + x0, r.y, x1 - x0, r.h, 0.0, fade(GREEN, 0x26));
            p.rect(r.x + x0, r.y, 1.5, r.h, 0.0, GREEN);
            p.rect(r.x + x1 - 1.5, r.y, 1.5, r.h, 0.0, GREEN);
        }
        // Zoomed far out, beats closer than a few pixels blur into a grey wash and their numbers overlap: only
        // the bars are drawn then, and numbered only with room for one, so a wide view costs no more shapes.
        if let Some((g, beat)) = deck.beat().filter(|(_, beat)| beat * 4.0 / per_px >= 3.0) {
            let beat_px = beat / per_px;
            let (beats, numbered) = (beat_px >= 3.0, beat_px * 4.0 >= 24.0);
            let mut n = ((left - g.first_beat) / beat).ceil();
            loop {
                let f = g.first_beat + n * beat;
                let x = ((f - left) / per_px) as f32;
                if x > r.w {
                    break;
                }
                // Bar lines on the heard downbeats where the track has them, else every fourth beat.
                let (t, half) = (f / f64::from(l.rate), beat * 0.5 / f64::from(l.rate));
                let near =
                    |at: &[f64]| at.get(at.partition_point(|&d| d < t - half)).is_some_and(|&d| (d - t).abs() < half);
                let (bar, count) = if deck.downs.len() >= 2 {
                    (near(&deck.downs), deck.downs.partition_point(|&d| d < t - half) as u64 + 1)
                } else {
                    (n.rem_euclid(4.0) == 0.0, (n / 4.0) as u64 + 1)
                };
                // Group starts inside odd bars: lighter than bar lines, kept zoomed out while they have room.
                let group = !bar && near(&deck.groups);
                if f >= 0.0 && (bar || beats || (group && beat_px * 2.0 >= 3.0)) {
                    let ink = if bar {
                        rgb(0x34343a)
                    } else if group {
                        rgb(0x2a2a2f)
                    } else {
                        rgb(0x1e1e22)
                    };
                    p.rect(r.x + x, r.y, 1.0, r.h, 0.0, ink);
                    if bar && numbered && x > 0.0 {
                        let mut digits = [0; 20];
                        let label = number(&mut digits, count);
                        p.text(r.x + x + 4.0, r.y + 11.0, Style { colour: rgb(0xb4b4bc), ..SMALL }, label);
                    }
                }
                n += 1.0;
            }
        }
        let warn = f64::from(s.settings.end_warning());
        let left_s = (l.frames as f64 - pos) / f64::from(l.rate) / f64::from(speed.max(0.01));
        if warn > 0.0 && s.telemetry.decks[d].playing && left_s < warn && ((left_s * 2.0) as u64).is_multiple_of(2) {
            p.rect(r.x, r.y, r.w, r.h, 0.0, fade(rgb(0xff2d2d), 0x30));
            p.rect(r.x, r.y, r.w, 2.0, 0.0, rgb(0xff2d2d));
            p.rect(r.x, r.y + r.h - 2.0, r.w, 2.0, 0.0, rgb(0xff2d2d));
        }
        let cols = r.w.floor();
        let half = r.h * 0.47;
        let look = s.settings.get(crate::settings::Opt::WaveLook);
        // Warm layers: the whole level in deep orange, the bass in orange, the mids in amber, the highs pale gold.
        let inks = match look {
            2 => [DECK[d]; 4],
            1 => COOL_INKS,
            _ => WAVE_INKS,
        };
        let start = pos / DETAIL_FRAMES as f64 - f64::from(cols * 0.5 * step);
        let area = [r.x, mid - half, cols, half * 2.0];
        p.wave(d, sugar_ui::Wave { detail: &l.detail, area, start, step, inks, bands: look != 2 });
        // What will be jumped past: dimmed, with a hatched edge above and below.
        if s.settings.on(crate::settings::Opt::SkipNonMusic) {
            let rate = f64::from(l.rate.max(1));
            for &(a, b) in &l.skips {
                let x0 = (((a * rate - left) / per_px) as f32).max(0.0);
                let x1 = (((b * rate - left) / per_px) as f32).min(r.w);
                if x1 > x0 {
                    skipped(p, Rect::new(r.x + x0, r.y, x1 - x0, r.h));
                }
            }
        }
        if let Some(st) = l.structure.as_ref().filter(|_| s.settings.on(crate::settings::Opt::Sections)) {
            sections::scrolling(p, st, &mut s.hits, d, r, left, per_px, f64::from(l.rate.max(1)));
        }
        for (n, cue) in deck.cues.iter().enumerate() {
            let Some(c) = cue else { continue };
            let x = ((c - left) / per_px) as f32;
            if (0.0..r.w).contains(&x) {
                let colour = CUES[usize::from(deck.cue_colours[n]) % 8];
                p.rect(r.x + x, r.y, 1.5, r.h, 0.0, colour);
                p.rect(r.x + x, r.y, 12.0, 11.0, 2.0, colour);
                let mut digits = [0; 20];
                let label = number(&mut digits, n as u64 + 1);
                p.text(r.x + x + 3.0, r.y + 9.0, Style { colour: rgb(0x000000), ..SMALL }, label);
            }
        }
    } else {
        let msg = if deck.loading { "Loading" } else { "No track loaded" };
        p.text(r.x + 12.0, mid + 4.0, Style { colour: DARK, ..ARTIST }, msg);
    }
    p.rect(r.x, r.y + r.h, r.w, 1.0, 0.0, rgb(0x2a2a30));
    p.rect(r.x + r.w * 0.5 - 1.0, r.y, 2.0, r.h, 1.0, TEXT);
}

/// `n` written in `digits`, without a string made each frame for each bar and cue a waveform numbers.
fn number(digits: &mut [u8; 20], mut n: u64) -> &str {
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&digits[at..]).unwrap_or_default()
}

pub fn cue_colour(s: &State, d: usize, i: usize) -> u32 {
    CUES[usize::from(s.decks[d].cue_colours[i]) % 8]
}

/// A hot cue's menu where it was held: its colour in a submenu, and delete.
fn cue_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some((d, i, x, y)) = s.cue_menu else { return };
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::CueMenuClose);
    let now = usize::from(s.decks[d].cue_colours[i]) % CUES.len();
    let lines = [
        Line::item(format!("Hot cue {}", i + 1), Target::MenuBody).enabled(false).hint(format!("Deck {}", NAMES[d])),
        Line::Rule,
        Line::sub("Colour", 0).hint(CUE_NAMES[now]),
        Line::Rule,
        Line::item("Delete cue", Target::CueClear),
    ];
    let (open, r) = theme::menu(p, s, (x, y), screen, &lines);
    if let Some(top) = open {
        let colours: Vec<Line> = CUES
            .iter()
            .zip(CUE_NAMES)
            .enumerate()
            .map(|(n, (&c, name))| {
                Line::item(name, Target::CueColour(n as u8)).mark(Mark::Swatch(c)).hint(if n == now {
                    "Current"
                } else {
                    ""
                })
            })
            .collect();
        theme::submenu(p, s, r, top, screen, &colours);
    }
}

/// The beat grid's menu beside the deck's GRID button.
fn grid_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some(d) = s.grid_menu else { return };
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::GridClose);
    let at = s.rect_of(Target::Grid(d)).map_or(((w - theme::MENU_W) * 0.5, h * 0.2), |b| (b.x, b.y + b.h + 4.0));
    let locked = s.decks[d].grid_locked;
    let edits = !locked;
    let bpm = s.decks[d].beat().map_or_else(String::new, |(g, _)| format!("{:.2} BPM", g.bpm));
    let op = |text: &str, o: GridOp, on: bool| Line::item(text, Target::GridOp(o)).enabled(on);
    let can = s.decks[d].loaded.as_ref().is_some_and(|l| l.structure.is_some());
    let cap = |text: &str, n: u8| Line::item(text, Target::CaptureBars(n)).enabled(can);
    let lines = [
        Line::item(format!("Beat grid, deck {}", NAMES[d]), Target::MenuBody).enabled(false).hint(bpm),
        Line::Rule,
        op("Downbeat here", GridOp::Here, edits),
        op("Move earlier", GridOp::Earlier, edits).hint("-10 ms"),
        op("Move later", GridOp::Later, edits).hint("+10 ms"),
        op("Shift half a beat", GridOp::Half, edits),
        Line::Rule,
        op("Halve BPM", GridOp::Halve, edits).hint("/2"),
        op("Double BPM", GridOp::Double, edits).hint("x2"),
        op("Match other deck", GridOp::Match, edits),
        Line::Rule,
        op("Undo", GridOp::Undo, edits && !s.decks[d].grid_undo.is_empty()),
        op("Lock grid", GridOp::Lock, true).mark(Mark::Check(locked)),
        Line::Rule,
        Line::item("Capture to sampler", Target::CaptureStem).hint(format!("Stem: {}", s.capture_stem.name())),
        cap("1 bar", 0),
        cap("2 bars", 1),
        cap("4 bars", 2),
        cap("8 bars", 3),
    ];
    theme::menu(p, s, at, screen, &lines);
}

fn mini_deck(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, INK);
    let r = Rect::new(r.x + 4.0, r.y + 4.0, r.w - 8.0, r.h - 8.0);
    let bw = 48.0f32.min(r.h);
    transport(p, s, Rect::new(r.x, r.y, bw, r.h), d);
    let mut rest = Rect::new(r.x + bw + 6.0, r.y, r.w - bw - 6.0, r.h);
    if s.four() {
        let c = 22.0f32.min(rest.h);
        layer_chip(p, s, Rect::new(rest.x + rest.w - c, rest.y, c, c), d);
        rest.w -= c + 6.0;
    }
    let ih = (rest.h * 0.55).min(40.0);
    info(p, s, Rect::new(rest.x, rest.y, rest.w, ih), d);
    if rest.h - ih > 14.0 {
        overview(p, s, Rect::new(rest.x, rest.y + ih + 4.0, rest.w, rest.h - ih - 4.0), d);
    }
}

pub(crate) fn mmss(secs: f32) -> String {
    let t = secs.max(0.0) as u32;
    format!("{}:{:02}", t / 60, t % 60)
}

/// How wide the rail is in a browser this wide: labelled, icons alone, or absent.
fn rail_width(w: f32) -> f32 {
    if w >= 1360.0 {
        168.0
    } else if w >= 900.0 {
        50.0
    } else {
        0.0
    }
}

/// The sources down the browser's edge: the collection, the history, then the streaming
/// services. Labelled where the window is wide, icons alone where it is not.
fn rail(p: &mut Painter, s: &mut State, r: Rect) {
    use crate::state::Shelf;
    p.rect(r.x, r.y, r.w, r.h, 0.0, SIDEBAR);
    p.rect(r.x + r.w - 1.0, r.y, 1.0, r.h, 0.0, EDGE);
    let labelled = r.w > 100.0;
    let services: Vec<crate::hub::Service> = crate::services::in_use().collect();
    let heading = if labelled { 26.0 } else { 0.0 };
    let rh = ((r.h - 10.0 - heading) / (services.len() + 2) as f32).clamp(26.0, 48.0).floor();
    let icon = (rh - 10.0).min(30.0);
    let lib = !s.streaming();
    let name = Style::new(13.0, Weight::Regular, GREY);
    let mut y = r.y + 5.0;
    let row = |p: &mut Painter, s: &mut State, y: &mut f32, label: &str, on: bool, t: Target| -> Rect {
        let b = Rect::new(r.x + 5.0, *y + 1.0, r.w - 11.0, rh - 2.0);
        if on {
            p.outlined(b.x, b.y, b.w, b.h, 9.0, fade(ACCENT, 0x24), 1.0, fade(ACCENT, 0x90));
        } else if s.pressed(t) {
            p.rect(b.x, b.y, b.w, b.h, 9.0, theme::PRESSED);
        }
        let i = Rect::new(b.x + if labelled { 6.0 } else { (b.w - icon) * 0.5 }, b.y + (b.h - icon) * 0.5, icon, icon);
        if labelled {
            let ink = Style { colour: if on { TEXT } else { GREY }, ..name };
            p.text_in(i.x + icon + 8.0, b.y + b.h * 0.5 + 4.5, b.w - icon - 20.0, ink, label);
        }
        hit(s, b, t);
        *y += rh;
        i
    };
    let on = lib && s.shelf != Shelf::History;
    let i = row(p, s, &mut y, "Collection", on, Target::Shelf(Shelf::Tracks));
    let (cx, cy, rad) = (i.x + i.w * 0.5, i.y + i.h * 0.5, i.w * 0.5);
    p.disc(cx, cy, rad, rgb(0x1c1c1f), rgb(0x0c0c0d));
    p.arc(cx, cy, rad * 0.94, rad * 0.12, 0.0, 1.0, ACCENT);
    p.arc(cx, cy, rad * 0.6, 1.0, 0.0, 1.0, fade(ACCENT, 0x70));
    p.disc(cx, cy, rad * 0.3, ACCENT, ACCENT);
    let i = row(p, s, &mut y, "History", lib && s.shelf == Shelf::History, Target::Shelf(Shelf::History));
    let (cx, cy, rad) = (i.x + i.w * 0.5, i.y + i.h * 0.5, i.w * 0.5);
    p.rect(i.x, i.y, i.w, i.h, 7.0, rgb(0x26262a));
    p.arc(cx, cy, rad * 0.58, 1.6, 0.0, 1.0, TEXT);
    p.line((cx, cy), (cx, cy - rad * 0.36), 1.6, TEXT);
    p.line((cx, cy), (cx + rad * 0.28, cy + rad * 0.14), 1.6, TEXT);
    if labelled {
        p.text(r.x + 12.0, y + heading - 8.0, SMALL, "STREAMING");
        y += heading;
    }
    if y + rh <= r.y + r.h {
        let i = row(p, s, &mut y, ALL_SERVICES, !lib && s.hub.all, Target::StreamAll);
        every_mark(p, i);
    }
    for sv in services {
        if y + rh > r.y + r.h {
            break;
        }
        let i = row(p, s, &mut y, sv.label(), !lib && !s.hub.all && s.hub.service == sv, Target::StreamFrom(sv));
        service_mark(p, sv, i);
    }
}

/// The lists beside the table: the collection, preparation stages, playlists, tags and
/// folders, each a section that folds away under its heading. Beside the rail it leaves
/// the history and the streaming services to it.
pub(crate) fn sidebar(p: &mut Painter, s: &mut State, r: Rect, railed: bool) {
    use crate::state::Shelf;
    p.rect(r.x, r.y, r.w, r.h, 0.0, SIDEBAR);
    p.rect(r.x + r.w - 1.0, r.y, 1.0, r.h, 0.0, EDGE);
    let rh = 26.0;
    let bottom = r.y + r.h;
    let mut y = r.y + 4.0;
    let count = Style { colour: theme::FAINT, ..SMALL };
    let row = |p: &mut Painter,
               s: &mut State,
               y: &mut f32,
               (label, n): (&str, Option<usize>),
               t: Target,
               on: bool,
               tint: Option<u32>| {
        if *y + rh > bottom {
            return;
        }
        let b = Rect::new(r.x + 6.0, *y, r.w - 12.0, rh - 2.0);
        if on {
            p.outlined(b.x, b.y, b.w, b.h, b.h * 0.5, fade(ACCENT, 0x30), 1.0, fade(ACCENT, 0xb0));
        } else if s.pressed(t) {
            p.rect(b.x, b.y, b.w, b.h, b.h * 0.5, fade(ACCENT, 0x18));
        }
        let mut tx = b.x + 22.0;
        if let Some(c) = tint {
            p.rect(tx, b.y + b.h * 0.5 - 4.0, 8.0, 8.0, 4.0, c);
            tx += 14.0;
        }
        let mut right = b.x + b.w - 6.0;
        if let Some(n) = n {
            let n = n.to_string();
            let count = Style { colour: if on { TEXT } else { count.colour }, ..count };
            right -= p.text_width(count, &n);
            p.text(right, b.y + b.h * 0.5 + 4.0, count, &n);
            right -= 6.0;
        }
        let ink = Style { colour: if on { TEXT } else { GREY }, ..ARTIST };
        p.text_in(tx, b.y + b.h * 0.5 + 4.0, right - tx, ink, label);
        hit(s, b, t);
        *y += rh;
    };
    // A heading with its fold arrow; returns whether the section is open.
    let head = |p: &mut Painter, s: &mut State, y: &mut f32, name: &str, bit: u8| -> bool {
        if *y + 18.0 + rh > bottom {
            return false;
        }
        let open = s.folded & (1 << bit) == 0;
        let b = Rect::new(r.x + 6.0, *y, r.w - 12.0, 20.0);
        let (ax, ay) = (b.x + 8.0, b.y + 10.0);
        if open {
            p.line((ax - 3.5, ay - 1.5), (ax, ay + 2.0), 1.4, GREY);
            p.line((ax, ay + 2.0), (ax + 3.5, ay - 1.5), 1.4, GREY);
        } else {
            p.line((ax - 1.5, ay - 3.5), (ax + 2.0, ay), 1.4, GREY);
            p.line((ax + 2.0, ay), (ax - 1.5, ay + 3.5), 1.4, GREY);
        }
        p.text(b.x + 18.0, b.y + 14.0, SMALL, name);
        hit(s, b, Target::Fold(bit));
        *y += 22.0;
        open
    };
    let lib = !s.streaming();
    if head(p, s, &mut y, "COLLECTION", 0) {
        let all = s.entries.len().saturating_sub(crate::state::SAMPLES.len());
        row(
            p,
            s,
            &mut y,
            ("All Tracks", Some(all)),
            Target::Shelf(Shelf::Tracks),
            lib && s.shelf == Shelf::Tracks,
            None,
        );
        let hist = s.history.len();
        if !railed {
            row(
                p,
                s,
                &mut y,
                ("History", Some(hist)),
                Target::Shelf(Shelf::History),
                lib && s.shelf == Shelf::History,
                None,
            );
        }
        let mixes = s.mixes;
        if mixes > 0 {
            row(
                p,
                s,
                &mut y,
                ("Recordings", Some(mixes)),
                Target::Shelf(Shelf::Recordings),
                lib && s.shelf == Shelf::Recordings,
                None,
            );
        }
    }
    if head(p, s, &mut y, "PREPARATION", 4) {
        let counts = s.tallies().0;
        for (&(name, c), n) in crate::state::STAGES.iter().zip(1u8..) {
            let sh = Shelf::Stage(n);
            let count = counts[usize::from(n) - 1];
            row(p, s, &mut y, (name, Some(count)), Target::Shelf(sh), lib && s.shelf == sh, Some(rgb(c)));
        }
    }
    if head(p, s, &mut y, "PLAYLISTS", 1) {
        let lists: Vec<(String, usize)> = s.playlists.iter().map(|(n, k)| (n.clone(), k.len())).collect();
        for (n, (name, len)) in lists.iter().enumerate() {
            if s.naming == Some(Shelf::Playlist(n)) && y + rh <= bottom {
                name_field(p, s, Rect::new(r.x + 6.0, y, r.w - 12.0, rh - 2.0));
                y += rh;
                continue;
            }
            let sh = Shelf::Playlist(n);
            row(p, s, &mut y, (name, Some(*len)), Target::Shelf(sh), lib && s.shelf == sh, None);
        }
        if y + rh <= bottom {
            let b = Rect::new(r.x + 6.0, y + 2.0, r.w - 12.0, rh - 4.0);
            button(p, s, b, "+ NEW PLAYLIST", false, ACCENT, Target::NewPlaylist);
            y += rh + 2.0;
        }
    }
    if !railed && head(p, s, &mut y, "STREAMING", 2) {
        let at = y;
        row(p, s, &mut y, (ALL_SERVICES, None), Target::StreamAll, !lib && s.hub.all, Some(ACCENT));
        if y > at {
            every_mark(p, Rect::new(r.x + 25.0, at + (rh - 2.0) * 0.5 - 7.0, 14.0, 14.0));
        }
        for sv in crate::services::in_use() {
            let on = !lib && !s.hub.all && s.hub.service == sv;
            let at = y;
            row(p, s, &mut y, (sv.label(), None), Target::StreamFrom(sv), on, Some(rgb(sv.colour())));
            if y > at {
                service_mark(p, sv, Rect::new(r.x + 25.0, at + (rh - 2.0) * 0.5 - 7.0, 14.0, 14.0));
            }
        }
    }
    if !s.tags.is_empty() && head(p, s, &mut y, "TAGS", 5) {
        let tags: Vec<(String, usize)> = s.tags.iter().map(|(n, k)| (n.clone(), k.len())).collect();
        for (n, (name, len)) in tags.iter().enumerate() {
            if s.naming == Some(Shelf::Tag(n)) && y + rh <= bottom {
                name_field(p, s, Rect::new(r.x + 6.0, y, r.w - 12.0, rh - 2.0));
                y += rh;
                continue;
            }
            let sh = Shelf::Tag(n);
            row(p, s, &mut y, (name, Some(*len)), Target::Shelf(sh), lib && s.shelf == sh, None);
        }
    }
    let folders = s.tallies().1;
    if !folders.is_empty() && head(p, s, &mut y, "FOLDERS", 3) {
        for (n, f) in folders.iter().enumerate() {
            let sh = Shelf::Folder(n);
            row(p, s, &mut y, (f, None), Target::Shelf(sh), lib && s.shelf == sh, None);
        }
    }
}

/// The latest message, over every page near the bottom, fading out.
/// A list pulled down past its top: in the gap it opens, an arrow that turns over once letting go refreshes, and
/// a turning arc while it does.
fn pulled(p: &mut Painter, s: &State) {
    if s.gap <= 0.0 {
        return;
    }
    let (area, top) = if s.find.pulled {
        (s.find.list, 0.0)
    } else if s.streaming() {
        (s.hub_area, 0.0)
    } else {
        (s.library, 30.0)
    };
    let turning = s.pull <= 0.0 && s.refresh.is_some();
    let armed = s.pull > 0.0 && s.gap >= crate::state::PULL;
    let near = (s.gap / crate::state::PULL).min(1.0);
    let size = 36.0 * if armed || turning { 1.0 } else { 0.7 + 0.3 * near };
    let (cx, cy) = (area.x + area.w * 0.5, area.y + top + (s.gap * 0.5).max(size * 0.5 + 2.0));
    let seen = (near * 255.0) as u32;
    let edge = if armed || turning { ACCENT } else { theme::MENU_BORDER };
    p.layer();
    p.outlined(
        cx - size * 0.5,
        cy - size * 0.5,
        size,
        size,
        size * 0.5,
        fade(theme::MENU, seen),
        1.0,
        fade(edge, seen),
    );
    if turning {
        let turn = s.refresh.map_or(0.0, |t| t.elapsed().as_secs_f32() * 1.4 % 1.0);
        p.arc(cx, cy, 9.0, 2.5, turn, 0.7, ACCENT);
        return;
    }
    let ink = fade(if armed { ACCENT } else { TEXT }, seen);
    let way = if armed { -1.0 } else { 1.0 };
    let tip = (cx, cy + 8.0 * way);
    p.line((cx, cy - 8.0 * way), tip, 2.5, ink);
    p.line((cx - 6.0, cy + 2.0 * way), tip, 2.5, ink);
    p.line((cx + 6.0, cy + 2.0 * way), tip, 2.5, ink);
}

/// A drawn X at the right end of a text field, which empties it. Returns the width it takes.
fn clear_x(p: &mut Painter, s: &mut State, field: Rect, target: Target) -> f32 {
    let (cx, cy) = (field.x + field.w - 15.0, field.y + field.h * 0.5);
    let ink = if s.pressed(target) { TEXT } else { theme::DIM };
    p.line((cx - 4.5, cy - 4.5), (cx + 4.5, cy + 4.5), 1.6, ink);
    p.line((cx - 4.5, cy + 4.5), (cx + 4.5, cy - 4.5), 1.6, ink);
    hit(s, Rect::new(cx - 19.0, field.y - 4.0, 38.0, field.h + 8.0), target);
    30.0
}

/// A track picked up from a list: its name under the finger, and the decks it can be dropped on outlined.
fn carried(p: &mut Painter, s: &State) {
    let Some((what, _, (x, y))) = s.carry else { return };
    let name = match what {
        crate::state::Carried::Track(i) => s.entries.get(i as usize).map(|e| (&*e.artist, &*e.title)),
        crate::state::Carried::Hit(i) => s.hub.hits.get(i).map(|h| (h.artist.as_str(), h.title.as_str())),
        crate::state::Carried::Suggested(i) => s.hub.suggested.get(i).map(|h| (h.artist.as_str(), h.title.as_str())),
        crate::state::Carried::Found(n) => {
            s.find.online.songs(s.find.shelf()).get(n).map(|h| (h.artist.as_str(), h.title.as_str()))
        }
    };
    let Some((artist, title)) = name else { return };
    let label = if artist.is_empty() { title.to_string() } else { format!("{artist} - {title}") };
    p.layer();
    let over = s.deck_at(x, y);
    for (d, zone) in s.deck_zones().into_iter().enumerate() {
        if let Some(z) = zone {
            let on = over == Some(d);
            p.outlined(z.x, z.y, z.w, z.h, 8.0, fade(DECK[d], if on { 0x30 } else { 0x10 }), 2.0, DECK[d]);
        }
    }
    let st = Style::new(12.5, Weight::Semibold, TEXT);
    let tw = p.text_width(st, &label).min(280.0);
    let r = Rect::new(x - tw * 0.5 - 14.0, y - 52.0, tw + 28.0, 32.0);
    p.glow(r.x, r.y + 4.0, r.w, r.h, 16.0, 12.0, fade(rgb(0x000000), 0xa0));
    p.outlined(r.x, r.y, r.w, r.h, 16.0, theme::MENU, 1.0, ACCENT);
    p.text_in(r.x + 14.0, r.y + 21.0, tw, st, &label);
}

/// The first-mix tour: a ring round the control its step asks for, and a card saying what to do.
fn tour(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some(at) = s.tour else { return };
    let steps = &crate::tour::STEPS;
    let step = &steps[at.min(steps.len() - 1)];
    p.layer();
    if let Some(m) = step.mark.and_then(|t| s.rect_of(t)) {
        p.glow(m.x - 3.0, m.y - 3.0, m.w + 6.0, m.h + 6.0, 9.0, 10.0, fade(ACCENT, 0x90));
        p.outlined(m.x - 3.0, m.y - 3.0, m.w + 6.0, m.h + 6.0, 9.0, fade(ACCENT, 0x18), 2.0, ACCENT);
    }
    let cw = (w - 24.0).min(400.0);
    let r = Rect::new((w - cw) * 0.5, h - 176.0, cw, 104.0);
    theme::card(p, r, ACCENT);
    hit(s, r, Target::TourCard);
    let last = at + 1 >= steps.len();
    let count = format!("{} OF {}", at + 1, steps.len());
    p.text(r.x + 14.0, r.y + 22.0, Style { colour: ACCENT, ..SMALL }, &count);
    p.text_in(r.x + 14.0, r.y + 44.0, r.w - 28.0, Style::new(14.0, Weight::Bold, TEXT), step.title);
    for (n, line) in step.body.iter().enumerate() {
        p.text_in(r.x + 14.0, r.y + 64.0 + n as f32 * 15.0, r.w - 28.0, Style { colour: GREY, ..ARTIST }, line);
    }
    let end = Rect::new(r.x + r.w - 70.0, r.y + 8.0, 60.0, 22.0);
    button(p, s, end, if last { "DONE" } else { "END" }, last, ACCENT, Target::Tour);
    if !last {
        button(p, s, Rect::new(end.x - 66.0, end.y, 60.0, end.h), "SKIP", false, ACCENT, Target::TourSkip);
    }
}

/// The height of a toast and of the download's panel, and the room left between them.
const TOAST_H: f32 = 36.0;
const TOAST: Style = Style::new(13.0, Weight::Semibold, TEXT);
const GETTING_H: f32 = 44.0;
const NOTICE_GAP: f32 = 8.0;

/// The lowest a notice may reach: above the library's bar under its list (what is loaded, or "Select a track to
/// load") and the decks' footer with its status line, so no notice ever covers a line of status.
fn clear_of_status(view: View, h: f32, foot: f32) -> f32 {
    // The player has no such bar: its notices keep the height they always had over its foot.
    let bar = if view == View::Lib { 16.0 } else { LIB_BAR };
    h - foot - bar - NOTICE_GAP
}

/// Where the download's panel and the toast stand, by their tops: stacked up from `clear`, the download lowest as
/// it stays longest, the toast above it.
fn notice_tops(clear: f32, getting: bool, toast: bool) -> (Option<f32>, Option<f32>) {
    let g = getting.then_some(clear - GETTING_H);
    let above = g.map_or(clear, |y| y - NOTICE_GAP);
    (g, toast.then_some(above - TOAST_H))
}

/// The notices over the screen, a download under way and the last toast, in their one place.
fn notices(p: &mut Painter, s: &mut State, w: f32, h: f32, clear: f32, got: Option<(&str, u64, u64)>) {
    // The player shows what it does where it is done, and says nothing over its pages.
    if crate::listen::shown(s) {
        s.toast = None;
    }
    let live = s.toast.as_ref().is_some_and(|t| crate::clock::elapsed(t.1) < crate::state::TOAST);
    let clear = clear.clamp(GETTING_H + TOAST_H + NOTICE_GAP, h);
    let (g, t) = notice_tops(clear, got.is_some(), live);
    if let (Some(y), Some(got)) = (g, got) {
        getting(p, w, y, got);
    }
    if let Some(y) = t {
        // Create's buttons line its foot: what it says stands by its bars.
        let long = s.toast.as_ref().map_or(0.0, |t| p.text_width(TOAST, &t.0)) + 48.0;
        let room = s.create.notice_room(long);
        let room = if s.view == View::Create && room.y <= y { room } else { Rect::new(0.0, y, w, TOAST_H) };
        toast(p, s, room);
    }
}

/// The last toast, centred in `room` at its top.
fn toast(p: &mut Painter, s: &mut State, room: Rect) {
    let Some((msg, at)) = s.toast.clone() else { return };
    let age = at.elapsed();
    let left = crate::state::TOAST.saturating_sub(age).as_secs_f32();
    let alpha = (left.min(0.5) * 2.0 * 255.0) as u32;
    let st = Style { colour: fade(TEXT, alpha), ..TOAST };
    // A toast for Remove all carries one tap that puts the list back.
    let undo = s.queue_undo.as_ref().is_some_and(|u| u.1 == at);
    let ust = Style::new(13.0, Weight::Semibold, fade(theme::AUTOMIX, alpha));
    let uw = if undo { p.text_width(ust, "Undo") + 24.0 } else { 0.0 };
    let tw = p.text_width(st, &msg).min(room.w - 48.0 - uw);
    let r = Rect::new(room.x + (room.w - tw - uw) * 0.5 - 16.0, room.y, tw + uw + 32.0, TOAST_H);
    p.layer();
    p.outlined(r.x, r.y, r.w, r.h, 18.0, fade(theme::MENU, alpha), 1.0, fade(theme::MENU_BORDER, alpha));
    // A hair over its own width, or rounding would cut words that fit.
    p.text_in(r.x + 16.0, r.y + 23.0, tw + 1.0, st, &msg);
    if undo {
        let ux = r.x + 16.0 + tw + 24.0;
        p.text(ux, r.y + 23.0, ust, "Undo");
        hit(s, Rect::new(ux - 12.0, room.y + TOAST_H * 0.5 - 24.0, uw + 12.0, 48.0), Target::QueueUndo);
    }
}

/// A held playlist's menu: load its first track, move it, empty it, delete it.
/// The field a list's or tag's new name is typed in, with its caret.
fn name_field(p: &mut Painter, s: &mut State, b: Rect) {
    p.outlined(b.x, b.y, b.w, b.h, 5.0, rgb(0x141417), 1.0, ACCENT);
    let ink = Style { colour: TEXT, ..ARTIST };
    let tw = p.text_width(ink, &s.name_buf).min(b.w - 30.0);
    p.text_in(b.x + 22.0, b.y + b.h * 0.5 + 4.0, b.w - 30.0, ink, &s.name_buf);
    p.rect(b.x + 23.0 + tw, b.y + 5.0, 1.5, b.h - 10.0, 0.0, ACCENT);
    hit(s, b, Target::NameField);
}

/// A held tag's menu: rename or delete it.
fn tag_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some(n) = s.tag_menu else { return };
    let Some((name, count)) = s.tags.get(n).map(|(n, k)| (n.clone(), k.len())) else { return };
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let lines = [
        Line::item(name, Target::MenuBody).enabled(false).hint(tracks(count)),
        Line::Rule,
        Line::item("Rename", Target::RenameTag(n)),
        Line::item("Delete tag", Target::DeleteTag(n)),
    ];
    theme::menu(p, s, s.menu_at, screen, &lines);
}

/// A chip's editor: how near in tempo for Near BPM, how many stars for Rated.
fn chip_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some(chip) = s.chip_menu else { return };
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let lines: Vec<Line> = if chip == 0 {
        let mut v = vec![Line::item("Tempo within", Target::MenuBody).enabled(false), Line::Rule];
        v.extend(crate::state::NEAR_BPM.iter().enumerate().map(|(n, pc)| {
            Line::item(format!("{pc}%"), Target::ChipSet(0, n as u8)).mark(Mark::Check(usize::from(s.near_bpm) == n))
        }));
        v
    } else {
        let mut v = vec![Line::item("At least", Target::MenuBody).enabled(false), Line::Rule];
        v.extend((1..=5u8).map(|n| {
            let label = if n == 1 { "1 star".to_string() } else { format!("{n} stars") };
            Line::item(label, Target::ChipSet(2, n)).mark(Mark::Check(s.min_stars == n))
        }));
        v
    };
    theme::menu(p, s, s.menu_at, screen, &lines);
}

/// The choices of Automix's length or style, the one in use ticked.
fn mix_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some(opt) = s.mix_menu else { return };
    let crate::settings::Kind::Menu(choices) = crate::settings::spec(opt).kind else { return };
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let now = s.settings.get(opt);
    let lines: Vec<Line> = choices
        .iter()
        .zip(0u8..)
        .map(|(&name, k)| Line::item(name, Target::MixPick(opt, k)).mark(theme::Mark::Check(k == now)))
        .collect();
    theme::menu(p, s, s.menu_at, screen, &lines);
}

/// The channels of the YouTube account; its lists are those of the one ticked.
fn channel_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    if !s.channel_menu {
        return;
    }
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let lines: Vec<Line> = (s.hub.channels.iter().zip(0u8..))
        .map(|(c, n)| {
            let ticked = theme::Mark::Check(s.hub.chosen(usize::from(n)));
            Line::item(c.name.clone(), Target::HubChannel(n)).hint(c.handle.clone()).mark(ticked)
        })
        .collect();
    theme::menu(p, s, s.menu_at, screen, &lines);
}

/// The orders Automix's list can be put in, and a way to empty it.
fn order_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    if !s.order_menu {
        return;
    }
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let some = s.queue.len() > 1;
    let mut lines = vec![Line::item("Put the list in order", Target::MenuBody).enabled(false), Line::Rule];
    lines.extend(
        crate::automix::ORDERS.iter().zip(0u8..).map(|(&n, k)| Line::item(n, Target::MixOrder(k)).enabled(some)),
    );
    lines.push(Line::Rule);
    lines.push(Line::item("Clear the list", Target::QueueClear).enabled(!s.queue.is_empty()));
    theme::menu(p, s, s.menu_at, screen, &lines);
}

/// Which columns the track list shows; the title always stays.
fn column_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    use crate::library::Column as C;
    if !s.column_menu {
        return;
    }
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let mut lines: Vec<Line> = [
        (C::Index, "Number"),
        (C::Artist, "Artist"),
        (C::Rating, "Rating"),
        (C::Bpm, "BPM"),
        (C::Key, "Key"),
        (C::Time, "Length"),
    ]
    .into_iter()
    .map(|(c, n)| Line::item(n, Target::ToggleColumn(c)).mark(Mark::Check(s.hidden_cols & (1 << c as u8) == 0)))
    .collect();
    lines.push(Line::Rule);
    lines.push(Line::item("Reset Columns", Target::ResetColumns).enabled(s.hidden_cols != 0));
    theme::menu(p, s, s.menu_at, screen, &lines);
}

fn list_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    use crate::state::ListOp as L;
    let Some(n) = s.list_menu else { return };
    let Some((name, count)) = s.playlists.get(n).map(|(n, k)| (n.clone(), k.len())) else { return };
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let last = s.playlists.len() - 1;
    if s.view == View::Lib {
        let lines = [
            Line::item(name, Target::MenuBody).enabled(false).hint(tracks(count)),
            Line::Rule,
            Line::item("Play", Target::ListOp(n, L::Play(false))).enabled(count > 0),
            Line::item("Shuffle", Target::ListOp(n, L::Play(true))).enabled(count > 0),
            Line::Rule,
            Line::item("Rename", Target::ListOp(n, L::Rename)),
            Line::item("Move up", Target::ListOp(n, L::Up)).enabled(n > 0),
            Line::item("Move down", Target::ListOp(n, L::Down)).enabled(n < last),
            Line::Rule,
            Line::item("Clear", Target::ListOp(n, L::Clear)).enabled(count > 0),
            Line::item("Delete playlist", Target::ListOp(n, L::Delete)),
        ];
        theme::menu(p, s, s.menu_at, screen, &lines);
        return;
    }
    let lines = [
        Line::item(name, Target::MenuBody).enabled(false).hint(tracks(count)),
        Line::Rule,
        Line::item("Load first on deck A", Target::ListOp(n, L::Load(0))).enabled(count > 0),
        Line::item("Load first on deck B", Target::ListOp(n, L::Load(1))).enabled(count > 0),
        Line::Rule,
        Line::item("Move up", Target::ListOp(n, L::Up)).enabled(n > 0),
        Line::item("Move down", Target::ListOp(n, L::Down)).enabled(n < last),
        Line::Rule,
        Line::item("Rename", Target::ListOp(n, L::Rename)),
        // A phone keeps the app's files out of reach, so there is nowhere to hand the list over.
        Line::item("Export as M3U", Target::ListOp(n, L::Export)).enabled(count > 0 && !cfg!(target_os = "android")),
        Line::item("Clear", Target::ListOp(n, L::Clear)).enabled(count > 0),
        Line::item("Delete playlist", Target::ListOp(n, L::Delete)),
    ];
    theme::menu(p, s, s.menu_at, screen, &lines);
}

/// A held track's menu where it was held: load it to a deck, or add it to playlists.
fn track_menu(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    use crate::theme::Pick;
    let Some(i) = s.track_menu else { return };
    p.layer();
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::MenuClose);
    let e = &s.entries[i as usize];
    let key = crate::state::entry_key(e);
    let saved = s.store.get(&key).unwrap_or_default();
    let title = if e.artist.is_empty() { e.title.to_string() } else { format!("{} - {}", e.artist, e.title) };
    let held = s.playlists.iter().filter(|(_, k)| k.contains(&key)).count();
    let worn = s.tags.iter().filter(|(_, k)| k.contains(&key)).count();
    let decks = if s.four() { 4 } else { 2 };
    let free = |d: usize| !(s.settings.on(crate::settings::Opt::Protect) && s.telemetry.decks[d].playing);
    let stars = (1..=5u8).map(|n| (Pick::Star(n <= saved.rating), Target::MenuRate(n))).collect();
    let mut colours = vec![(Pick::Clear(saved.colour == 0), Target::MenuColour(0))];
    colours
        .extend((1..=8u8).map(|n| (Pick::Swatch(CUES[usize::from(n) - 1], saved.colour == n), Target::MenuColour(n))));
    let player = s.view == View::Lib;
    let mut lines = if player {
        // The player's own: play it, line it up, keep it, and the way to who made it.
        let mut v = vec![
            Line::item(title, Target::MenuBody).enabled(false),
            Line::Picks { label: "Rating", picks: stars },
            Line::Rule,
            Line::item("Play now", Target::MenuPlayNow),
            Line::item("Add to queue", Target::MenuListenQueue),
            Line::Rule,
            Line::sub("Add to playlist", 0).hint(if held > 0 { format!("In {held}") } else { String::new() }),
        ];
        if matches!(s.shelf, crate::state::Shelf::Playlist(_)) {
            v.push(Line::item("Remove from this list", Target::MenuRemove));
        }
        if !e.artist.is_empty() {
            v.push(Line::item("Go to Artist", Target::MenuArtist));
        }
        v.push(Line::sub("Show Info", 3));
        v
    } else {
        vec![
            Line::item(title, Target::MenuBody).enabled(false),
            Line::Picks { label: "Rating", picks: stars },
            Line::Picks { label: "Color", picks: colours },
            Line::Picks {
                label: "Stage",
                picks: crate::state::STAGES
                    .iter()
                    .zip(1u8..)
                    .map(|(&(_, c), n)| (Pick::Swatch(rgb(c), saved.stage == n), Target::MenuStage(n)))
                    .collect(),
            },
            Line::Rule,
            Line::Picks {
                label: "Load on Deck",
                picks: (0..decks).map(|d| (Pick::Deck(d as u8 + 1, free(d)), Target::MenuDeck(d))).collect(),
            },
            Line::Picks {
                label: "Play on Deck",
                picks: (0..decks).map(|d| (Pick::Deck(d as u8 + 1, free(d)), Target::MenuPlay(d))).collect(),
            },
            Line::item("Add to Automix", Target::MenuQueue),
            Line::item("Add to Sidelist", Target::MenuSide),
            match s.menu_linked() {
                Some(true) => Line::item("Unlink from the Related tab's track", Target::MenuLink),
                linked => Line::item("Link to the Related tab's track", Target::MenuLink).enabled(linked.is_some()),
            },
            Line::sub("Add to playlist", 0).hint(if held > 0 { format!("In {held}") } else { String::new() }),
            Line::sub("Tags", 4).hint(if worn > 0 { worn.to_string() } else { String::new() }),
        ]
    };
    if !player && matches!(s.shelf, crate::state::Shelf::Playlist(_)) {
        lines.push(Line::item("Remove from this list", Target::MenuRemove));
    }
    if !player {
        lines.push(Line::Rule);
        if !e.artist.is_empty() {
            lines.push(Line::item("Go to Artist", Target::MenuArtist));
        }
        if !e.folder.is_empty() {
            lines.push(Line::item("Go to Folder", Target::MenuFolder));
        }
        if let crate::library::Source::File(f) = &e.source {
            let streamed = f.parent().is_some_and(|d| d.ends_with("youtube_cache"));
            lines.extend([
                Line::Rule,
                Line::item("Wrong song", Target::MenuWrongSong).enabled(streamed),
                Line::item("Wrong lyrics", Target::MenuLyrics(0)),
                Line::item("Retime lyrics", Target::MenuLyrics(1)),
                Line::item("Lyrics 0.25 s earlier", Target::MenuLyrics(2)),
                Line::item("Lyrics 0.25 s later", Target::MenuLyrics(3)),
            ]);
        }
        if held > 0 {
            lines.push(Line::sub("Show in playlist", 2));
        }
        lines.extend([
            Line::sub("Show Info", 3),
            Line::sub("Sort by", 1),
            Line::Rule,
            Line::item("Analyze Track", Target::MenuAnalyze),
            Line::item("Look for New Tracks", Target::Rescan),
        ]);
    }
    let (open, r) = theme::menu(p, s, s.menu_at, screen, &lines);
    let Some(top) = open else { return };
    let sub: Vec<Line> = match s.submenu {
        Some(1) => {
            use crate::library::Column as C;
            let cols = [
                (C::Index, "Order added"),
                (C::Title, "Title"),
                (C::Artist, "Artist"),
                (C::Bpm, "BPM"),
                (C::Key, "Key"),
                (C::Time, "Length"),
                (C::Rating, "Rating"),
            ];
            let (now, up) = s.sort;
            cols.into_iter()
                .map(|(c, n)| {
                    let hint = if c == now { if up { "Up" } else { "Down" } } else { "" };
                    Line::item(n, Target::Sort(c)).mark(Mark::Check(c == now)).hint(hint.to_string())
                })
                .collect()
        }
        Some(2) => s
            .playlists
            .iter()
            .enumerate()
            .filter(|(_, (_, keys))| keys.contains(&key))
            .map(|(n, (name, _))| Line::item(name.clone(), Target::Shelf(crate::state::Shelf::Playlist(n))))
            .collect(),
        Some(3) => info_lines(s, i as usize),
        Some(4) => {
            let mut tags: Vec<Line> = s
                .tags
                .iter()
                .enumerate()
                .map(|(n, (name, keys))| {
                    Line::item(name.clone(), Target::MenuTag(n)).mark(Mark::Check(keys.contains(&key)))
                })
                .collect();
            if !tags.is_empty() {
                tags.push(Line::Rule);
            }
            tags.push(Line::item("New tag", Target::NewTag));
            tags
        }
        _ => {
            let mut lists: Vec<Line> = s
                .playlists
                .iter()
                .enumerate()
                .map(|(n, (name, keys))| {
                    Line::item(name.clone(), Target::MenuToggle(n)).mark(Mark::Check(keys.contains(&key)))
                })
                .collect();
            if lists.is_empty() {
                lists.push(Line::item("No playlists yet", Target::MenuBody).enabled(false));
            }
            lists.push(Line::Rule);
            lists.push(Line::item("New playlist", Target::NewPlaylist));
            lists
        }
    };
    theme::submenu(p, s, r, top, screen, &sub);
}

/// What is known of a track, as lines to read.
fn info_lines(s: &State, i: usize) -> Vec<Line> {
    let e = &s.entries[i];
    let m = s.meta.get(i).copied().flatten();
    let mut rows: Vec<(&str, String)> = vec![("Title", e.title.to_string())];
    if !e.artist.is_empty() {
        rows.push(("Artist", e.artist.to_string()));
    }
    if !e.folder.is_empty() {
        rows.push(("Folder", e.folder.to_string()));
    }
    if let Some(m) = m {
        if m.bpm > 0.0 {
            rows.push(("BPM", format!("{:.1}", m.bpm)));
        }
        if let Some(k) = m.key {
            rows.push(("Key", s.settings.key(k)));
        }
        let secs = m.secs as u32;
        rows.push(("Length", format!("{}:{:02}", secs / 60, secs % 60)));
    }
    if let crate::library::Source::File(p) = &e.source {
        if let Some(ext) = p.extension() {
            rows.push(("Format", ext.to_string_lossy().to_uppercase()));
        }
        if let Some(len) = s.file_size(i) {
            rows.push(("Size", format!("{:.1} MB", len as f64 / 1e6)));
        }
    }
    rows.into_iter().map(|(k, v)| Line::item(v, Target::MenuBody).hint(k).enabled(false)).collect()
}

/// The filter chips over the track list; returns the room left under them.
fn chips(p: &mut Painter, s: &mut State, r: Rect) -> Rect {
    let h = 30.0;
    let st = Style::new(11.0, Weight::Semibold, GREY);
    let mut x = r.x + 12.0;
    p.text(x, r.y + h * 0.5 + 4.0, Style { colour: TEXT, ..st }, "Filter");
    x += p.text_width(st, "Filter") + 10.0;
    for (n, name) in crate::state::FILTERS.iter().enumerate() {
        // Chips with a value say it, and carry a mark that holding opens their editor.
        let label = match n {
            0 => format!("{name} {}%", crate::state::NEAR_BPM[usize::from(s.near_bpm)]),
            2 if s.min_stars > 1 => format!("{name} {}+", s.min_stars),
            _ => (*name).to_string(),
        };
        let name = label.as_str();
        let editable = matches!(n, 0 | 2);
        let w = p.text_width(st, name) + if editable { 32.0 } else { 20.0 };
        if x + w > r.x + r.w - 8.0 {
            break;
        }
        let on = s.filters & (1 << n) != 0;
        let t = Target::Filter(n as u8);
        let b = Rect::new(x, r.y + 5.0, w, h - 10.0);
        let fill = if on {
            fade(ACCENT, 0x30)
        } else if s.pressed(t) {
            rgb(0x1c1c1f)
        } else {
            INK
        };
        p.outlined(b.x, b.y, b.w, b.h, b.h * 0.5, fill, 1.0, if on { ACCENT } else { EDGE });
        p.text(b.x + 10.0, b.y + b.h * 0.5 + 4.0, Style { colour: if on { TEXT } else { GREY }, ..st }, name);
        if editable {
            let (ax, ay) = (b.x + b.w - 13.0, b.y + b.h * 0.5);
            p.line((ax - 3.0, ay - 1.5), (ax, ay + 1.5), 1.3, GREY);
            p.line((ax, ay + 1.5), (ax + 3.0, ay - 1.5), 1.3, GREY);
        }
        hit(s, b, t);
        x += w + 6.0;
    }
    Rect::new(r.x, r.y + h, r.w, r.h - h)
}

pub fn library(p: &mut Painter, s: &mut State, r: Rect) {
    let r = if r.h > 220.0 && !s.search_in_bar { library_head(p, s, r) } else { r };
    if r.w < 640.0 {
        return table(p, s, r);
    }
    let rw = rail_width(r.w);
    if rw > 0.0 {
        rail(p, s, Rect::new(r.x, r.y, rw, r.h));
    }
    let most = ((r.w - rw) * panes::LISTS_SHARE).min(panes::LISTS_MOST);
    let start = ((r.w - rw) * 0.2).clamp(160.0, 260.0);
    s.lists_room = (most, start);
    let sw = if s.lists_hidden { 0.0 } else { s.lists_width.unwrap_or(start).min(most) };
    if sw > 0.0 {
        lists(p, s, Rect::new(r.x + rw, r.y, sw, r.h), rw > 0.0);
    }
    let t = Rect::new(r.x + rw + sw, r.y, r.w - rw - sw, r.h);
    table(p, s, t);
    // The sidebar's edge, laid over the table's so a finger finds it; shut, a grip is left to pull it out by.
    let held = s.pressed(Target::ListsEdge);
    if held || sw == 0.0 {
        let ink = if held { ACCENT } else { fade(TEXT, 0x50) };
        p.rect(t.x, t.y + t.h * 0.5 - 22.0, 3.0, 44.0, 1.5, ink);
    }
    hit(s, panes::lists_grab(t.x, t), Target::ListsEdge);
}

/// The column beside the rail: the lists, or the history, on two tabs over it.
fn lists(p: &mut Painter, s: &mut State, r: Rect, railed: bool) {
    let head = 36.0;
    p.rect(r.x, r.y, r.w, head, 0.0, SIDEBAR);
    p.rect(r.x + r.w - 1.0, r.y, 1.0, head, 0.0, EDGE);
    let well = Rect::new(r.x + 8.0, r.y + 6.0, r.w - 17.0, head - 12.0);
    p.outlined(well.x, well.y, well.w, well.h, well.h * 0.5, theme::WELL, 1.0, theme::BORDER);
    for (n, label) in ["Lists", "History"].into_iter().enumerate() {
        let b = Rect::new(well.x + n as f32 * well.w * 0.5, well.y, well.w * 0.5, well.h);
        let t = Target::ListsTab(n as u8);
        let on = s.lists_tab == n as u8;
        if on || s.pressed(t) {
            let fill = if on { theme::RAISED } else { theme::PRESSED };
            p.rect(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0, (b.h - 4.0) * 0.5, fill);
        }
        let ink = Style { colour: if on { TEXT } else { theme::DIM }, ..TAB };
        p.text(b.x + (b.w - p.text_width(ink, label)) * 0.5, b.y + b.h * 0.5 + 4.0, ink, label);
        hit(s, Rect::new(b.x, r.y, b.w, head), t);
    }
    let body = Rect::new(r.x, r.y + head, r.w, r.h - head);
    if s.lists_tab == 1 { history_column(p, s, body) } else { sidebar(p, s, body, railed) }
}

/// The history tab: this session with its count, the recordings, then the songs played, the latest first.
fn history_column(p: &mut Painter, s: &mut State, r: Rect) {
    use crate::state::Shelf;
    p.rect(r.x, r.y, r.w, r.h, 0.0, BROWSER);
    p.rect(r.x + r.w - 1.0, r.y, 1.0, r.h, 0.0, EDGE);
    let rh = 26.0;
    let bottom = r.y + r.h;
    let mut y = r.y + 4.0;
    let lib = !s.streaming();
    let rows = [("This session", s.history.len(), Shelf::History), ("Recordings", s.mixes, Shelf::Recordings)];
    for (label, n, sh) in rows {
        if sh == Shelf::Recordings && n == 0 || y + rh > bottom {
            continue;
        }
        let b = Rect::new(r.x + 6.0, y, r.w - 12.0, rh - 2.0);
        let t = Target::Shelf(sh);
        let on = lib && s.shelf == sh;
        if on {
            p.outlined(b.x, b.y, b.w, b.h, b.h * 0.5, fade(ACCENT, 0x30), 1.0, fade(ACCENT, 0xb0));
        } else if s.pressed(t) {
            p.rect(b.x, b.y, b.w, b.h, b.h * 0.5, fade(ACCENT, 0x18));
        }
        let count = n.to_string();
        let cs = Style { colour: if on { TEXT } else { theme::FAINT }, ..SMALL };
        let cw = p.text_width(cs, &count);
        p.text(b.x + b.w - 6.0 - cw, b.y + b.h * 0.5 + 4.0, cs, &count);
        let ink = Style { colour: if on { TEXT } else { GREY }, ..ARTIST };
        p.text_in(b.x + 14.0, b.y + b.h * 0.5 + 4.0, b.w - cw - 26.0, ink, label);
        hit(s, b, t);
        y += rh;
    }
    if s.history.is_empty() || y + 22.0 + rh > bottom {
        return;
    }
    p.text(r.x + 14.0, y + 16.0, SMALL, "PLAYED");
    y += 22.0;
    let dim = Style { colour: theme::FAINT, ..SMALL };
    for (n, &i) in s.history.iter().rev().enumerate() {
        if y + rh > bottom {
            break;
        }
        let Some(e) = s.entries.get(i as usize) else { continue };
        let num = (s.history.len() - n).to_string();
        p.text(r.x + 14.0, y + rh * 0.5 + 4.0, dim, &num);
        let ink = Style { colour: GREY, ..ARTIST };
        p.text_in(r.x + 38.0, y + rh * 0.5 + 4.0, r.w - 50.0, ink, &e.title);
        y += rh;
    }
}

/// The name of the list the table shows.
fn list_name(s: &State) -> &str {
    use crate::state::Shelf;
    fn named(l: Option<&(String, Vec<String>)>) -> &str {
        l.map_or("", |l| l.0.as_str())
    }
    match s.shelf {
        Shelf::Tracks => "All Tracks",
        Shelf::History => "History",
        Shelf::Recordings => "Recordings",
        Shelf::Playlist(n) => named(s.playlists.get(n)),
        Shelf::Tag(n) => named(s.tags.get(n)),
        Shelf::Genre(n) => named(s.genres.get(n)),
        Shelf::Stage(k) => crate::state::STAGES[usize::from(k.clamp(1, 3)) - 1].0,
        Shelf::Folder(_) => "Folder",
    }
}

/// The list's own bar: how many songs it shows, its search, and the filters.
fn list_bar(p: &mut Painter, s: &mut State, r: Rect) -> Rect {
    let h = 36.0;
    p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    let cy = r.y + h * 0.5;
    let n = s.shown.len();
    let count = crate::short::short(format_args!("{n} {}", if n == 1 { "Song" } else { "Songs" }));
    let big = Style::new(14.0, Weight::Semibold, TEXT);
    let mut x = r.x + 12.0;
    let fw = 78.0;
    let sw = (r.w * 0.36).clamp(120.0, 280.0);
    let room = r.w - sw - fw - 40.0;
    if room > 140.0 {
        x += p.text_in(x, cy + 5.0, (room * 0.6).min(200.0), big, list_name(s)) + 10.0;
    }
    p.text_in(x, cy + 5.0, (r.x + r.w - sw - fw - 24.0 - x).max(0.0), Style { colour: theme::DIM, ..big }, &count);
    // The filter button: on while the chips show or any is on, with how many are on.
    let on_chips = s.filters.count_ones();
    let fb = Rect::new(r.x + r.w - fw - 8.0, r.y + 6.0, fw, h - 12.0);
    let open = s.filter_bar || on_chips > 0;
    let t = Target::ToggleFilters;
    let fill = if s.pressed(t) {
        theme::PRESSED
    } else if open {
        fade(ACCENT, 0x24)
    } else {
        theme::CONTROL
    };
    p.outlined(fb.x, fb.y, fb.w, fb.h, 6.0, fill, 1.0, if open { fade(ACCENT, 0xb0) } else { theme::BORDER });
    let label = crate::short::short(format_args!("Filter"));
    let label = if on_chips > 0 { crate::short::short(format_args!("Filter {on_chips}")) } else { label };
    let ink = Style { colour: if open { TEXT } else { theme::DIM }, ..TAB };
    p.text(fb.x + 10.0, cy + 4.0, ink, &label);
    let (px, py) = (fb.x + fb.w - 14.0, cy);
    p.rect(px - 4.5, py - 0.75, 9.0, 1.5, 0.5, ink.colour);
    if !s.filter_bar {
        p.rect(px - 0.75, py - 4.5, 1.5, 9.0, 0.5, ink.colour);
    }
    hit(s, fb, t);
    // The search over this list.
    let f = Rect::new(fb.x - sw - 8.0, r.y + 6.0, sw, h - 12.0);
    let focus = s.search_focus && s.list_typing;
    p.outlined(f.x, f.y, f.w, f.h, f.h * 0.5, theme::WELL, 1.0, if focus { ACCENT } else { theme::BORDER });
    let (gx, gy) = (f.x + 13.0, cy - 1.0);
    let gi = if focus { ACCENT } else { theme::DIM };
    p.outlined(gx - 4.0, gy - 4.0, 8.0, 8.0, 4.0, 0, 1.4, gi);
    p.line((gx + 3.0, gy + 3.0), (gx + 5.5, gy + 5.5), 1.4, gi);
    hit(s, f, Target::ListSearch);
    let tx = f.x + 26.0;
    if s.query.is_empty() {
        let style = Style { colour: theme::FAINT, ..ARTIST };
        let name = list_name(s);
        // A long name is written out whole, so the hint ends as it always did.
        if name.len() <= 57 {
            p.text_in(tx, cy + 4.0, f.w - 34.0, style, &crate::short::short(format_args!("Search {name}")));
        } else {
            p.text_in(tx, cy + 4.0, f.w - 34.0, style, &format!("Search {name}"));
        }
    } else {
        let x = clear_x(p, s, f, Target::SearchClear);
        let qw = p.text_in(tx, cy + 4.0, f.w - 40.0 - x, Style { colour: TEXT, ..ARTIST }, &s.query);
        if focus {
            p.rect(tx + 1.0 + qw, cy - 7.0, 1.5, 14.0, 0.0, ACCENT);
        }
    }
    let r = Rect::new(r.x, r.y + h, r.w, r.h - h);
    if open && r.h > 120.0 { chips(p, s, r) } else { r }
}

/// The browser's bottom bar: the lists column and the side panel shown or hidden, the picked track and its
/// way to each deck.
fn browser_foot(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
    p.rect(r.x, r.y, r.w, 1.0, 0.0, theme::SEPARATOR);
    let mut x = r.x + 6.0;
    let side = s.view == View::Dj && r.w >= 400.0;
    if r.w >= 400.0 {
        let toggles: &[(Target, bool, bool)] = if side {
            &[(Target::ToggleLists, !s.lists_hidden, true), (Target::ToggleSide, s.side_panel, false)]
        } else {
            &[(Target::ToggleLists, !s.lists_hidden, true)]
        };
        for &(t, on, left) in toggles {
            let b = Rect::new(x, r.y + 4.0, 30.0, r.h - 8.0);
            let fill = if s.pressed(t) {
                theme::PRESSED
            } else if on {
                fade(ACCENT, 0x24)
            } else {
                theme::PANEL
            };
            p.rect(b.x, b.y, b.w, b.h, 5.0, fill);
            // A box with a strip down the side the panel is on.
            let ink = if on { ACCENT } else { theme::DIM };
            let g = Rect::new(b.x + 7.0, b.y + b.h * 0.5 - 7.0, 16.0, 14.0);
            p.outlined(g.x, g.y, g.w, g.h, 2.5, 0, 1.3, ink);
            let sx = if left { g.x + 5.0 } else { g.x + g.w - 6.0 };
            p.rect(sx, g.y + 1.0, 1.3, g.h - 2.0, 0.0, ink);
            hit(s, b, t);
            x += b.w + 4.0;
        }
        x += 6.0;
    }
    let Some(i) = s.selected else {
        p.text(x + 6.0, r.y + r.h * 0.5 + 4.0, Style { colour: theme::DIM, ..ARTIST }, "Select a track to load");
        return;
    };
    let name = &s.entries[i as usize].title;
    let bw = 88.0f32.min(r.w * 0.2);
    p.text_in(x + 6.0, r.y + r.h * 0.5 + 4.5, r.x + r.w - 2.0 * bw - 24.0 - x, Style { px: 13.0, ..TITLE }, name);
    for d in s.fore() {
        let b = Rect::new(r.x + r.w - (2 - d % 2) as f32 * (bw + 6.0), r.y + 5.0, bw, r.h - 10.0);
        p.rect(b.x, b.y, b.w, b.h, 5.0, DECK[d]);
        let label = &crate::short::short(format_args!("DECK {}", NAMES[d]));
        p.text(b.x + (b.w - p.text_width(TAB, label)) * 0.5, b.y + b.h * 0.5 + 4.0, TAB, label);
        hit(s, b, Target::LoadSelected(d));
    }
}

fn table(p: &mut Painter, s: &mut State, r: Rect) {
    use crate::library::Column as C;
    p.rect(r.x, r.y, r.w, r.h, 0.0, BROWSER);
    let r = if r.h > 200.0 { list_bar(p, s, r) } else { r };
    let bar = LIB_BAR;
    let list = Rect::new(r.x, r.y, r.w, r.h - bar);
    s.library = list;
    s.row_h = 26.0;
    let wide = r.w >= 600.0;
    let cols: &[(C, &str, f32)] = if wide {
        &[
            (C::Index, "#", 0.05),
            (C::Title, "TITLE", 0.37),
            (C::Artist, "ARTIST", 0.22),
            (C::Rating, "RATING", 0.1),
            (C::Bpm, "BPM", 0.08),
            (C::Key, "KEY", 0.07),
            (C::Time, "TIME", 0.11),
        ]
    } else {
        &[
            (C::Index, "#", 0.07),
            (C::Title, "TITLE", 0.5),
            (C::Bpm, "BPM", 0.15),
            (C::Key, "KEY", 0.12),
            (C::Time, "TIME", 0.16),
        ]
    };
    // Hidden columns give their share to the title.
    let gone: f32 = cols.iter().filter(|c| s.hidden_cols & (1 << c.0 as u8) != 0).map(|c| c.2).sum();
    // Kept on the stack: the table has seven columns at most, so a frame makes no list of them.
    let mut kept = [(C::Index, "", 0.0f32); 7];
    let mut n = 0;
    for &(c, name, f) in cols.iter().filter(|c| s.hidden_cols & (1 << c.0 as u8) == 0) {
        kept[n] = (c, name, if c == C::Title { f + gone } else { f });
        n += 1;
    }
    let cols = &mut kept[..n];
    let inner = r.w - 24.0;
    // Figures keep to their own width on a wide list; the names take what that frees.
    let cap = |c: C| match c {
        C::Index => 48.0,
        C::Rating => 96.0,
        C::Bpm | C::Key | C::Time => 76.0,
        _ => f32::INFINITY,
    };
    let freed: f32 = cols.iter().map(|&(c, _, f)| (f - cap(c) / inner).max(0.0)).sum();
    let names: f32 = cols.iter().filter(|c| cap(c.0).is_infinite()).map(|c| c.2).sum();
    for col in cols.iter_mut() {
        let (c, f) = (col.0, col.2);
        col.2 = if cap(c).is_infinite() { f + freed * f / names } else { f.min(cap(c) / inner) };
    }
    let cols = &*cols;
    let mut x = r.x + 12.0;
    let mut xs = [0.0f32; 7];
    for (at, &(_, _, f)) in xs.iter_mut().zip(cols) {
        *at = x;
        x += inner * f;
    }
    let xs = &xs[..n];
    for (&(col, name, f), &cx) in cols.iter().zip(xs) {
        let on = s.sort.0 == col;
        let style = Style { colour: if on { ACCENT } else { GREY }, ..SMALL };
        let w = p.text(cx, r.y + 19.0, style, name);
        if on {
            p.text(cx + w + 4.0, r.y + 19.0, style, if s.sort.1 { "^" } else { "v" });
        }
        hit(s, Rect::new(cx - 4.0, r.y, inner * f, 28.0), Target::Sort(col));
    }
    p.rect(r.x + 8.0, r.y + 28.0, r.w - 16.0, 1.0, 0.0, EDGE);
    let row = s.row_h;
    let first = (s.scroll / row) as usize;
    // Moved by whole pixels, as the words are, so the rows do not shake against their words while it scrolls.
    s.scroll_drawn = crate::listen::motion::snap(s.scroll, p.scale());
    let off = s.scroll_drawn - first as f32 * row;
    let rows = ((list.h - 30.0) / row) as usize + 1;
    hit(s, Rect::new(list.x, list.y + 29.0, list.w, list.h - 29.0), Target::Library);
    let cell = Style::new(12.0, Weight::Regular, TEXT);
    // Every number in the table is written into this one piece of text.
    let mut num = String::new();
    for (n, &i) in s.shown.iter().skip(first).take(rows).enumerate() {
        let y = r.y + 30.0 + n as f32 * row - off + if s.streaming() { 0.0 } else { s.gap };
        if y < r.y + 29.0 || y + row > list.y + list.h {
            continue;
        }
        let e = &s.entries[i as usize];
        let deck = s.decks.iter().position(|d| d.loaded.as_ref().is_some_and(|l| l.entry.source == e.source));
        let colour = s.store.get(&crate::state::key_of(e)).map_or(0, |v| v.colour);
        if colour > 0 {
            p.rect(r.x + 1.0, y + 2.0, 3.0, row - 4.0, 1.5, CUES[usize::from(colour) - 1]);
        }
        // The picked row reads in plain white over its highlight.
        let picked = s.selected == Some(i);
        if picked {
            p.rect(r.x + 4.0, y, r.w - 8.0, row, 3.0, fade(ACCENT, 0x58));
        } else if let Some(d) = deck {
            p.rect(r.x + 6.0, y, r.w - 12.0, row, 4.0, fade(DECK[d.min(3)], 0x50));
        } else if n % 2 == 1 {
            p.rect(r.x + 4.0, y, r.w - 8.0, row, 0.0, rgb(0x161819));
        }
        let m = s.meta.get(i as usize).copied().flatten();
        let base = y + row - 6.0;
        for (&(col, _, f), &cx) in cols.iter().zip(xs) {
            let w = inner * f - 8.0;
            match col {
                C::Index => {
                    num.clear();
                    let _ = write!(num, "{}", first + n + 1);
                    p.text(cx, base, SMALL, &num)
                }
                C::Title => p.text_in(cx, base, w, cell, &e.title),
                C::Artist => p.text_in(
                    cx,
                    base,
                    w,
                    Style { colour: GREY, ..cell },
                    if e.artist.is_empty() { &e.folder } else { &e.artist },
                ),
                C::Bpm => {
                    num.clear();
                    if let Some(m) = m.filter(|m| m.bpm > 0.0) {
                        let _ = write!(num, "{:.1}", m.bpm);
                    }
                    p.text(cx, base, Style { colour: if picked { TEXT } else { AMBER }, ..cell }, &num)
                }
                C::Key => p.text(cx, base, Style { colour: if picked { TEXT } else { GREEN }, ..cell }, &{
                    let mut key = crate::short::short(format_args!(""));
                    if let Some(k) = m.and_then(|m| m.key) {
                        s.settings.write_key(&mut key, k);
                    }
                    key
                }),
                C::Time => {
                    num.clear();
                    if let Some(t) = m.map(|m| m.secs.max(0.0) as u32) {
                        let _ = write!(num, "{}:{:02}", t / 60, t % 60);
                    }
                    p.text(cx, base, Style { colour: GREY, ..cell }, &num)
                }
                C::Rating => {
                    let stars = s.store.get(&crate::state::key_of(e)).map_or(0, |v| v.rating);
                    for k in 0..5u8 {
                        let c = if k < stars {
                            rgb(0xffd60a)
                        } else if picked {
                            fade(TEXT, 0x70)
                        } else {
                            rgb(0x5a5a5e)
                        };
                        theme::star(p, (cx + 5.0 + f32::from(k) * 12.0, y + row * 0.5), 4.5, c);
                    }
                    0.0
                }
            };
        }
    }
    let body = Rect::new(list.x, list.y + 30.0, list.w, list.h - 30.0);
    scroll_bar(p, body, s.scroll, s.shown.len() as f32 * row);
    if s.shown.is_empty() {
        p.text(r.x + 12.0, r.y + 52.0, ARTIST, "No matches");
    }
    browser_foot(p, s, Rect::new(r.x, r.y + r.h - bar, r.w, bar));
}

/// The library's header in the DJ view: source tabs, then the search line.
pub(crate) fn library_head(p: &mut Painter, s: &mut State, r: Rect) -> Rect {
    let tab = Style::new(11.0, Weight::Bold, ACCENT);
    let mut x = r.x + 12.0;
    for (label, on, t) in [
        ("LOCAL MUSIC", true, Target::Shelf(crate::state::Shelf::Tracks)),
        ("STREAMING HUB", false, Target::StreamFrom(s.hub.service)),
    ] {
        let w = p.text_width(tab, label);
        let st = Style { colour: if on { ACCENT } else { rgb(0xff99ca) }, ..tab };
        p.text(x, r.y + 17.0, st, label);
        if on {
            p.rect(x, r.y + 22.0, w, 2.0, 1.0, ACCENT);
        }
        hit(s, Rect::new(x - 6.0, r.y, w + 12.0, 26.0), t);
        x += w + 30.0;
    }
    let y = r.y + 28.0;
    let sh = 34.0;
    let focus = s.search_focus || !s.query.is_empty();
    p.rect(r.x + 8.0, y + sh - 2.0, r.w - 16.0, 2.0, 1.0, if focus { ACCENT } else { fade(ACCENT, 0x80) });
    if s.query.is_empty() {
        p.text_in(
            r.x + 16.0,
            y + 22.0,
            r.w - 32.0,
            Style::new(13.0, Weight::Regular, GREY),
            "Search songs, artists, albums",
        );
    } else {
        let qw = p.text_in(r.x + 16.0, y + 22.0, r.w - 70.0, Style::new(13.0, Weight::Regular, TEXT), &s.query);
        p.rect(r.x + 17.0 + qw, y + 9.0, 1.5, 16.0, 0.0, ACCENT);
    }
    hit(s, Rect::new(r.x, y, r.w, sh), Target::SearchFocus);
    if !s.query.is_empty() {
        clear_x(p, s, Rect::new(r.x + 8.0, y, r.w - 16.0, sh - 2.0), Target::SearchClear);
    }
    Rect::new(r.x, y + sh + 4.0, r.w, r.h - sh - 32.0)
}

/// Length the TIME knob picks for the scene, as the page shows it.
fn station_time(scene: Scene, v: f32) -> String {
    const ECHO: [&str; 6] = ["1/8", "1/4", "3/8", "1/2", "3/4", "1"];
    const SWEEP: [&str; 6] = ["1", "2", "4", "8", "16", "32"];
    const SLICE: [&str; 5] = ["1/16", "1/8", "1/4", "1/2", "1"];
    let at = |n: usize| ((v * n as f32) as usize).min(n - 1);
    match scene {
        Scene::Flanger | Scene::Phaser => format!("{} BEATS", SWEEP[at(6)]),
        Scene::Roll | Scene::Gater => format!("{} BEAT", SLICE[at(5)]),
        Scene::Pitch => format!("{:.0} ST", 1.0 + 23.0 * v),
        Scene::Noise | Scene::Drive | Scene::Filter => format!("{:.0}%", v * 100.0),
        Scene::ReverbUp | Scene::ReverbDown => format!("SIZE {:.0}", v * 100.0),
        _ => format!("{} BEAT", ECHO[at(6)]),
    }
}

/// The FX station page: scenes, the XY pad, time, isolator and release.
fn station(p: &mut Painter, s: &mut State, r: Rect) {
    const VIOLET: u32 = rgb(0xb04cff);
    let pad = 8.0;
    let r = Rect::new(r.x + pad, r.y + pad, r.w - pad * 2.0, r.h - pad * 2.0);
    let st = s.station;
    // Scenes, four by four
    let gw = (r.w * 0.34).min(420.0);
    let (cols, rows) = (4.0, 4.0);
    let (bw, bh) = ((gw - 3.0 * 5.0) / cols, ((r.h - 3.0 * 5.0) / rows).min(56.0));
    for (i, sc) in Scene::ALL.iter().enumerate() {
        let (c, rr) = ((i % 4) as f32, (i / 4) as f32);
        let b = Rect::new(r.x + c * (bw + 5.0), r.y + rr * (bh + 5.0), bw, bh);
        let colour = if i < 6 {
            ACCENT
        } else if i < 9 {
            VIOLET
        } else {
            DECK[0]
        };
        button(p, s, b, sc.name(), st.scene == *sc, colour, Target::Scene(i));
    }
    // Right column
    let cw = (r.w * 0.26).clamp(170.0, 280.0);
    let cx = r.x + r.w - cw;
    p.outlined(cx, r.y, cw, r.h, 8.0, SURFACE, 1.0, EDGE);
    let head = Style::new(13.0, Weight::Bold, TEXT);
    p.text(cx + 10.0, r.y + 20.0, head, "FX STATION");
    let bpm = format!("{:.1} BPM", st.bpm);
    let bs = Style::new(12.0, Weight::Bold, AMBER);
    p.text(cx + cw - 10.0 - p.text_width(bs, &bpm), r.y + 20.0, bs, &bpm);
    let k = ((cw - 20.0) / 3.0).min((r.h - 120.0) / 2.0).clamp(36.0, 70.0);
    let time = station_time(st.scene, st.time);
    knob(p, s, Rect::new(cx + 10.0, r.y + 30.0, k, k + 12.0), st.time, AMBER, "TIME", Target::StationTime);
    let ts = Style::new(15.0, Weight::Bold, AMBER);
    p.text(cx + 20.0 + k, r.y + 30.0 + k * 0.5 + 5.0, ts, &time);
    let iso_y = r.y + 30.0 + k + 18.0;
    p.text(cx + 10.0, iso_y + 10.0, SMALL, "ISOLATE");
    for (n, label) in ["LOW", "MID", "HIGH"].into_iter().enumerate() {
        let kr = Rect::new(cx + 10.0 + n as f32 * (cw - 20.0) / 3.0, iso_y + 16.0, k, k + 12.0);
        knob(p, s, kr, (st.iso[n] + 1.0) * 0.5, RED, label, Target::Iso(n));
    }
    let ry = iso_y + 16.0 + k + 18.0;
    let rh = ((r.y + r.h - ry - 22.0) / 1.0).clamp(24.0, 44.0);
    p.text(cx + 10.0, ry + 10.0, SMALL, "RELEASE");
    let rw = (cw - 20.0 - 10.0) / 3.0;
    for (n, label) in ["BRAKE", "ECHO", "SPIN"].into_iter().enumerate() {
        let b = Rect::new(cx + 10.0 + n as f32 * (rw + 5.0), ry + 16.0, rw, rh);
        button(p, s, b, label, false, GREEN, Target::Release(n));
    }
    // XY pad in between
    xy_pad(p, s, Rect::new(r.x + gw + 10.0, r.y, cx - (r.x + gw) - 20.0, r.h));
}

/// The XY pad's own window: the scenes on the left, the pad on the right.
pub(crate) fn xy_window(p: &mut Painter, s: &mut State, r: Rect) {
    const VIOLET: u32 = rgb(0xb04cff);
    let st = s.station;
    // The scenes get room for their whole names first.
    let gw = (r.w * 0.45).min(300.0);
    let (bw, bh) = ((gw - 3.0 * 4.0) / 4.0, (r.h - 3.0 * 4.0) / 4.0);
    for (i, sc) in Scene::ALL.iter().enumerate() {
        let (c, rr) = ((i % 4) as f32, (i / 4) as f32);
        let b = Rect::new(r.x + c * (bw + 4.0), r.y + rr * (bh + 4.0), bw, bh);
        let colour = if i < 6 {
            ACCENT
        } else if i < 9 {
            VIOLET
        } else {
            DECK[0]
        };
        let on = st.scene == *sc;
        theme::control(p, b, 6.0, on, s.pressed(Target::Scene(i)), colour);
        let name = sc.name();
        let fits = |px: f32| p.text_width(Style::new(px, Weight::Semibold, TEXT), name) <= b.w - 6.0;
        let px = [12.0, 11.0, 10.0, 9.0, 8.0].into_iter().find(|&px| fits(px)).unwrap_or(7.5);
        theme::centred(p, b, Style::new(px, Weight::Semibold, if on { colour } else { GREY }), name);
        hit(s, b, Target::Scene(i));
    }
    xy_pad(p, s, Rect::new(r.x + gw + 10.0, r.y, r.w - gw - 10.0, r.h));
}

/// The XY pad: across and up drive the scene playing on the main mix, or a deck's filter and effects.
fn xy_pad(p: &mut Painter, s: &mut State, xr: Rect) {
    let st = s.station;
    let live = s.pressed(Target::Xy) || s.station.on;
    if live {
        p.glow(xr.x, xr.y, xr.w, xr.h, 10.0, 12.0, fade(ACCENT, 0x60));
    }
    p.gradient(xr.x, xr.y, xr.w, xr.h, 10.0, rgb(0x10121a), rgb(0x07080c), 1.0, if live { ACCENT } else { EDGE });
    for n in 1..4 {
        let f = n as f32 / 4.0;
        p.rect(xr.x + xr.w * f, xr.y + 6.0, 1.0, xr.h - 12.0, 0.0, rgb(0x1a1c24));
        p.rect(xr.x + 6.0, xr.y + xr.h * f, xr.w - 12.0, 1.0, 0.0, rgb(0x1a1c24));
    }
    let label = Style::new(11.0, Weight::Bold, DARK);
    let aim = st.aim;
    let (across, up) = if aim == 0 { ("AMOUNT", "DEPTH") } else { ("FILTER", "EFFECTS") };
    p.text(xr.x + 10.0, xr.y + xr.h - 10.0, label, across);
    p.text(xr.x + 10.0, xr.y + 18.0, label, up);
    let name = Style::new(20.0, Weight::Bold, if live { TEXT } else { fade(TEXT, 0x50) });
    const AIMS: [&str; 5] = ["MASTER", "DECK A", "DECK B", "DECK C", "DECK D"];
    let sn = if aim == 0 { st.scene.name() } else { AIMS[aim.min(4)] };
    p.text(xr.x + (xr.w - p.text_width(name, sn)) * 0.5, xr.y + xr.h * 0.5 + 7.0, name, sn);
    let (px, py) = (xr.x + st.xy.0 * xr.w, xr.y + (1.0 - st.xy.1) * xr.h);
    if live {
        p.rect(px, xr.y + 4.0, 1.0, xr.h - 8.0, 0.0, fade(ACCENT, 0x80));
        p.rect(xr.x + 4.0, py, xr.w - 8.0, 1.0, 0.0, fade(ACCENT, 0x80));
        p.glow(px - 14.0, py - 14.0, 28.0, 28.0, 14.0, 10.0, fade(ACCENT, 0xa0));
        p.disc(px, py, 12.0, rgb(0xffc2e2), ACCENT);
    } else {
        p.outlined(px - 10.0, py - 10.0, 20.0, 20.0, 10.0, 0, 1.5, fade(ACCENT, 0x80));
    }
    hit(s, xr, Target::Xy);
    let hold = s.station.hold;
    let hb = Rect::new(xr.x + xr.w - 70.0, xr.y + 8.0, 62.0, 24.0);
    button(p, s, hb, if hold { "HOLD" } else { "SNAP" }, hold, ACCENT, Target::XyHold);
    // Beside it where the pad is wide, under it where it is not.
    let wide = xr.w >= 240.0;
    let at = |n: f32| {
        if wide { Rect::new(hb.x - n * 68.0, hb.y, 62.0, 24.0) } else { Rect::new(hb.x, hb.y + n * 30.0, 62.0, 24.0) }
    };
    if wide || xr.h >= 100.0 {
        let to = AIMS[aim.min(4)];
        button(p, s, at(1.0), to, aim > 0, DECK[aim.saturating_sub(1).min(3)], Target::XyAim);
        button(p, s, at(2.0), "RESET", false, ACCENT, Target::XyReset);
    }
}

/// The question before quitting, over everything; a tap beside it is a no.
fn quit_ask(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    if !s.quit_ask {
        return;
    }
    const WARN: u32 = rgb(0xff5252);
    p.layer();
    p.rect(0.0, 0.0, w, h, 0.0, fade(rgb(0x000000), 0xb0));
    hit(s, Rect::new(0.0, 0.0, w, h), Target::QuitCancel);
    let cw = (w - 40.0).min(420.0);
    let r = Rect::new((w - cw) * 0.5, (h - 132.0) * 0.5, cw, 132.0);
    theme::card(p, r, WARN);
    hit(s, r, Target::MenuBody);
    p.text(r.x + 18.0, r.y + 32.0, Style { px: 16.0, ..TITLE }, "Quit DJ Sugar?");
    p.text_in(r.x + 18.0, r.y + 56.0, r.w - 36.0, ARTIST, "The music stops.");
    let bw = ((r.w - 46.0) * 0.5).min(140.0);
    button(p, s, Rect::new(r.x + 18.0, r.y + r.h - 54.0, bw, 36.0), "CANCEL", false, ACCENT, Target::QuitCancel);
    button(p, s, Rect::new(r.x + r.w - 18.0 - bw, r.y + r.h - 54.0, bw, 36.0), "QUIT", true, WARN, Target::QuitNow);
}

/// Every key in use at a glance, in columns over the page; a tap anywhere closes it.
fn keys_help(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    if !s.capture.help {
        return;
    }
    p.layer();
    p.rect(0.0, 0.0, w, h, 0.0, fade(rgb(0x000000), 0xc8));
    hit(s, Rect::new(0.0, 0.0, w, h), Target::KeysHelp);
    let r = Rect::new(16.0, 16.0, w - 32.0, h - 32.0);
    theme::card(p, r, ACCENT);
    p.text(r.x + 18.0, r.y + 30.0, Style { px: 16.0, ..TITLE }, "Keys");
    let mut lines: Vec<(String, &str)> = Vec::new();
    for (heading, keys) in crate::settings::BINDS {
        lines.push((String::new(), heading));
        for k in keys.iter() {
            if let Some(c) = crate::settings::key_of(&s.binds, k.0) {
                lines.push((c.shown(), k.2));
            }
        }
    }
    let (row, col_w) = (17.0, 300.0);
    let per = (((r.h - 60.0) / row) as usize).max(1);
    let cols = ((r.w - 36.0) / col_w).max(1.0) as usize;
    let held = Style::new(11.0, Weight::Semibold, ACCENT);
    let what = Style::new(11.0, Weight::Regular, theme::TEXT);
    for (i, (chord, name)) in lines.iter().take(per * cols).enumerate() {
        let x = r.x + 18.0 + (i / per) as f32 * col_w;
        let y = r.y + 58.0 + (i % per) as f32 * row;
        if chord.is_empty() {
            p.text(x, y, Style::new(10.0, Weight::Bold, theme::DIM), name);
        } else {
            p.text_in(x, y, 104.0, held, chord);
            p.text_in(x + 110.0, y, col_w - 122.0, what, name);
        }
    }
}

/// Sample picker over everything: tap a sound to hear it on the pad.
fn picker(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some((d, pad)) = s.picker else { return };
    let tint = DECK.get(d).copied().unwrap_or(ACCENT);
    p.layer();
    p.rect(0.0, 0.0, w, h, 0.0, fade(rgb(0x000000), 0xb0));
    hit(s, Rect::new(0.0, 0.0, w, h), Target::PickerClose);
    let r = Rect::new(20.0, 20.0, w - 40.0, h - 40.0);
    theme::card(p, r, tint);
    hit(s, r, Target::Picker);
    let bank = NAMES[pad / 8 % 4];
    let head = if d == crate::state::STUDIO_PICK {
        format!("PAD STUDIO PAD {}", pad + 1)
    } else {
        format!("DECK {} SAMPLE PAD {bank}{}", NAMES[d], pad % 8 + 1)
    };
    p.text(r.x + 12.0, r.y + 22.0, TAB, &head);
    let current = s.picked().unwrap_or(0);
    let name = crate::state::sample_name(s, current);
    let cs = Style { colour: tint, ..TAB };
    p.text(r.x + 24.0 + p.text_width(TAB, &head), r.y + 22.0, cs, &name);
    let done = Rect::new(r.x + r.w - 82.0, r.y + 6.0, 72.0, 24.0);
    button(p, s, done, "DONE", true, tint, Target::PickerClose);
    // Where sounds of the user's own are put to appear here; a phone has no folder to show.
    if !cfg!(target_os = "android") {
        let own = Rect::new(done.x - 118.0, done.y, 110.0, done.h);
        button(p, s, own, "YOUR SOUNDS", false, tint, Target::Open(3));
    }
    let foot = Rect::new(r.x + 8.0, r.y + r.h - 34.0, r.w - 16.0, 26.0);
    let list = Rect::new(r.x + 8.0, r.y + 38.0, r.w - 16.0, r.h - 80.0);
    let taking = s.take.as_ref().map(|t| t.seconds());
    let label = taking.map_or_else(|| "RECORD".to_string(), |t| format!("STOP {}:{:02}", t as u32 / 60, t as u32 % 60));
    button(p, s, Rect::new(foot.x, foot.y, 104.0, foot.h), &label, taking.is_some(), DECK[1], Target::SoundRec);
    if taking.is_none() {
        let label = if s.choosing { "OPENING" } else { "IMPORT" };
        button(p, s, Rect::new(foot.x + 112.0, foot.y, 88.0, foot.h), label, s.choosing, tint, Target::SoundImport);
    }
    if taking.is_none() {
        button(p, s, Rect::new(foot.x + 208.0, foot.y, 88.0, foot.h), "PREVIEW", false, tint, Target::PickerPreview);
    }
    if s.picked().is_some() && taking.is_none() {
        button(p, s, Rect::new(foot.x + 304.0, foot.y, 72.0, foot.h), "EDIT", false, tint, Target::CutOpen);
    }
    let tabs = Rect::new(list.x, list.y, list.w, 30.0);
    let mut tx = tabs.x;
    for (k, kind) in crate::state::SOUND_KINDS.iter().enumerate() {
        let t = Target::PickerTab(k as u8);
        let on = k == s.picker_tab;
        let tw = p.text_width(SMALL, kind) + 24.0;
        let b = Rect::new(tx, tabs.y, tw, tabs.h - 4.0);
        let fill = if on {
            fade(tint, 0x40)
        } else if s.pressed(t) {
            theme::PRESSED
        } else {
            theme::CONTROL
        };
        p.outlined(b.x, b.y, b.w, b.h, b.h * 0.5, fill, 1.0, if on { tint } else { theme::BORDER });
        p.text(b.x + 12.0, b.y + b.h * 0.5 + 4.0, Style { colour: if on { TEXT } else { GREY }, ..SMALL }, kind);
        hit(s, b, t);
        tx += tw + 6.0;
    }
    let list = Rect::new(list.x, list.y + 38.0, list.w, list.h - 38.0);
    let shown = s.picker_list();
    let cols = ((list.w / 170.0) as usize).max(2);
    let cell = (list.w / cols as f32, 42.0);
    s.picker_grid = crate::state::Picker { cols, cell };
    hit(s, list, Target::Picker);
    if shown.is_empty() {
        let hint = "No sounds of your own yet: record one, or import a file";
        p.text(list.x + 8.0, list.y + 28.0, Style { colour: GREY, ..SMALL }, hint);
    }
    let first = (s.picker_scroll / cell.1) as usize * cols;
    let rows = (list.h / cell.1) as usize + 2;
    let built = crate::state::SAMPLES.len();
    for (at, &i) in shown.iter().enumerate().skip(first).take(rows * cols) {
        let (c, row) = (at % cols, at / cols);
        let b = Rect::new(
            list.x + c as f32 * cell.0,
            list.y + row as f32 * cell.1 - s.picker_scroll,
            cell.0 - 6.0,
            cell.1 - 6.0,
        );
        if b.y < list.y - 1.0 || b.y + b.h > list.y + list.h + 1.0 {
            continue;
        }
        let on = i == current;
        p.outlined(
            b.x,
            b.y,
            b.w,
            b.h,
            8.0,
            if on { fade(tint, 0x48) } else { theme::RAISED },
            1.0,
            if on { tint } else { fade(theme::BORDER, 0x80) },
        );
        // A dot in the colour of what kind of sound it is; the user's own wear the accent.
        let kind = crate::state::sound_kind(&crate::state::sample_name(s, i), i >= built);
        let dot = if i >= built { ACCENT } else { fade(DECK[kind % 2], 0x90) };
        p.rect(b.x + 10.0, b.y + b.h * 0.5 - 3.0, 6.0, 6.0, 3.0, dot);
        let label = crate::state::sample_name(s, i);
        p.text_in(
            b.x + 24.0,
            b.y + b.h * 0.5 + 4.0,
            b.w - 30.0,
            Style { colour: if on { TEXT } else { GREY }, ..SMALL },
            &label,
        );
    }
    let total = shown.len().div_ceil(cols) as f32 * cell.1;
    if total > list.h {
        let th = (list.h * list.h / total).max(24.0);
        let ty = list.y + (list.h - th) * (s.picker_scroll / (total - list.h)).min(1.0);
        p.rect(r.x + r.w - 6.0, ty, 3.0, th, 1.5, fade(GREY, 0x80));
    }
    if s.cut.is_some() {
        cut(p, s, w, h, tint);
    }
}

/// The sound being cut, in the picker: its outline with the chosen part lit, and what to do with the part.
fn cut(p: &mut Painter, s: &mut State, w: f32, h: f32, colour: u32) {
    let Some(c) = &s.cut else { return };
    let (from, to, len, gain, restorable) = (c.from, c.to, c.seconds(), c.gain, c.restorable);
    let (name, outline) = (c.name.clone(), c.outline.clone());
    let level = 10f32.powf(gain / 20.0);
    p.layer();
    p.rect(0.0, 0.0, w, h, 0.0, fade(rgb(0x000000), 0x90));
    let screen = Rect::new(0.0, 0.0, w, h);
    hit(s, screen, Target::Picker);
    // A small card in the middle: the sound as a strip of bars, the part kept framed over it.
    let cw = (w - 40.0).min(560.0);
    let card = Rect::new((w - cw) * 0.5, (h - 230.0).max(0.0) * 0.5, cw, 230.0);
    p.outlined(card.x, card.y, card.w, card.h, 16.0, theme::RAISED, 1.0, theme::BORDER);
    hit(s, card, Target::Picker);
    p.text_in(card.x + 18.0, card.y + 28.0, card.w - 36.0, TAB, &name);
    let mmss = |t: f32| format!("{}:{:04.1}", t as u32 / 60, t % 60.0);
    let kept = format!("{}  –  {}   ·   {:.1} s", mmss(from * len), mmss(to * len), (to - from) * len);
    p.text(card.x + 18.0, card.y + 48.0, Style { colour: GREY, ..SMALL }, &kept);
    // The gain, stepped from the card's corner; the outline grows and shrinks with it.
    let gx = card.x + card.w - 18.0 - 2.0 * 34.0 - 64.0;
    button(p, s, Rect::new(gx, card.y + 16.0, 34.0, 28.0), "-", false, colour, Target::CutGain(false));
    let db = if gain.abs() < 0.05 { "0 dB".to_string() } else { format!("{gain:+.0} dB") };
    let dw = p.text_width(SMALL, &db);
    p.text(
        gx + 34.0 + (64.0 - dw) * 0.5,
        card.y + 35.0,
        Style { colour: if gain == 0.0 { GREY } else { TEXT }, ..SMALL },
        &db,
    );
    button(p, s, Rect::new(gx + 98.0, card.y + 16.0, 34.0, 28.0), "+", false, colour, Target::CutGain(true));
    let wave = Rect::new(card.x + 18.0, card.y + 66.0, card.w - 36.0, 84.0);
    let bars = (wave.w / 5.0) as usize;
    for i in 0..bars {
        let at = (i as f32 + 0.5) / bars as f32;
        let v = outline.get((at * outline.len() as f32) as usize).copied().unwrap_or(0.0) * level;
        let bh = (v.min(1.0) * (wave.h - 16.0)).max(3.0);
        let lit = at >= from && at < to;
        let x = wave.x + i as f32 * 5.0;
        p.rect(x, wave.y + (wave.h - bh) * 0.5, 3.0, bh, 1.5, if lit { TEXT } else { fade(GREY, 0x70) });
    }
    let (x0, x1) = (wave.x + from * wave.w, wave.x + to * wave.w);
    p.outlined(x0, wave.y, (x1 - x0).max(6.0), wave.h, 10.0, fade(colour, 0x28), 3.0, colour);
    hit(s, wave, Target::Cut);
    let row = card.y + card.h - 50.0;
    // An edit already kept can be undone: the built-in sample, or the file as it first was, comes back.
    let n = if restorable { 4.0 } else { 3.0 };
    let bw = (card.w - 36.0 - 8.0 * (n - 1.0)) / n;
    let at = |k: f32| Rect::new(card.x + 18.0 + k * (bw + 8.0), row, bw, 34.0);
    button(p, s, at(0.0), "PLAY", false, colour, Target::CutPlay);
    button(p, s, at(1.0), "CANCEL", false, colour, Target::CutClose);
    if restorable {
        button(p, s, at(2.0), "RESET", false, colour, Target::CutReset);
    }
    button(p, s, at(n - 1.0), "SAVE", true, colour, Target::CutSave);
}

pub const HUB_ROW: f32 = 44.0;

/// The browser under the decks: the collection, or the streaming service
/// picked from its rail.
fn under_decks(p: &mut Painter, s: &mut State, r: Rect) {
    if s.lib_hub { hub(p, s, r) } else { library(p, s, r) }
}

/// Streaming hub: service tabs, search, results with a load button per deck.
/// The song playing now, as the rows of the hub are matched against: its tempo as played, key and genre.
#[derive(Default)]
struct Now {
    bpm: f32,
    key: Option<sugar_analysis::Key>,
    genre: Option<String>,
}

fn playing_now(s: &State) -> Now {
    let Some(d) = (0..s.decks.len()).find(|&d| s.telemetry.decks[d].playing && s.decks[d].loaded.is_some()) else {
        return Now::default();
    };
    let deck = &s.decks[d];
    let Some(l) = deck.loaded.as_ref() else { return Now::default() };
    let bpm = l.grid.map_or(0.0, |g| (g.bpm * (1.0 + f64::from(deck.rate) * s.settings.rate_range())) as f32);
    let genre = s.genre_of(&crate::state::key_of(&l.entry)).map(str::to_owned);
    Now { bpm, key: l.key, genre }
}

/// Rows past the bottom of the hub's list guessed ahead of being scrolled to.
const AHEAD: usize = 4;

pub(crate) fn hub(p: &mut Painter, s: &mut State, r: Rect) {
    let now = playing_now(s);
    use crate::hub::Service;
    // The browser's rail stays put, so the collection is one tap away.
    let rw = rail_width(r.w);
    if rw > 0.0 {
        rail(p, s, Rect::new(r.x, r.y, rw, r.h));
    }
    let r = Rect::new(r.x + rw, r.y, r.w - rw, r.h);
    p.rect(r.x, r.y, r.w, r.h, 0.0, INK);
    let line = 40.0;
    let mut x = r.x + 10.0;
    // The rail already names the services; the tabs stand in where it is absent, every service at once first.
    // Tabs that would crowd the search out keep only their marks, the chosen one its name.
    let shown: Vec<Service> = crate::services::in_use().collect();
    let tabs = std::iter::once(None).chain(shown.iter().copied().map(Some));
    let name = |t: Option<Service>| t.map_or(ALL_SERVICES, Service::name);
    let wide = |p: &Painter, t: Option<Service>| p.text_width(TAB, name(t)) + 46.0;
    let chosen = (!s.hub.all).then_some(s.hub.service);
    let full: f32 = tabs.clone().map(|t| wide(p, t)).sum();
    let room = r.w - 20.0 - 240.0;
    let named = full <= room;
    // Where even the marks crowd it out, they fold onto lines of their own above the search.
    let marks = wide(p, chosen) + 40.0 * shown.len() as f32;
    let folded = rw == 0.0 && !named && marks > room;
    let mut top = r.y;
    for t in tabs.filter(|_| rw == 0.0) {
        let on = chosen == t;
        let label = named || on;
        let tw = if label { wide(p, t) } else { 40.0 };
        if folded && x + tw > r.x + r.w - 10.0 {
            (x, top) = (r.x + 10.0, top + line);
        }
        let mark = Rect::new(x + 12.0, top + 11.0, 16.0, 16.0);
        match t {
            Some(sv) => service_mark(p, sv, mark),
            None => every_mark(p, mark),
        }
        if label {
            p.text(x + 34.0, top + 24.0, Style { colour: if on { TEXT } else { GREY }, ..TAB }, name(t));
        }
        if on {
            p.rect(x + 8.0, top + line - 3.0, tw - 16.0, 2.0, 1.0, t.map_or(ACCENT, |sv| rgb(sv.colour())));
        }
        hit(s, Rect::new(x, top, tw, line), t.map_or(Target::StreamAll, Target::HubService));
        x += tw;
    }
    if folded {
        (x, top) = (r.x - 2.0, top + line);
    }
    let bar = top + line - r.y;
    p.rect(r.x, r.y + bar - 1.0, r.w, 1.0, 0.0, EDGE);
    let fx = x + if rw > 0.0 { 2.0 } else { 12.0 };
    let fw = (r.x + r.w - fx - 110.0).max(120.0);
    let field = Rect::new(fx, top + 6.0, fw, line - 12.0);
    p.outlined(field.x, field.y, field.w, field.h, 4.0, DEEP, 1.0, if s.hub.focus { ACCENT } else { EDGE });
    let (shown, ink) = if s.hub.query.is_empty() && !s.hub.focus {
        let on = if s.hub.all { "everything" } else { s.hub.service.title() };
        (format!("Search {on}"), DARK)
    } else {
        (format!("{}{}", s.hub.query, if s.hub.focus { "|" } else { "" }), TEXT)
    };
    hit(s, field, Target::HubFocus);
    let x = if s.hub.query.is_empty() { 0.0 } else { clear_x(p, s, field, Target::HubClear) };
    p.text_in(
        field.x + 10.0,
        field.y + field.h * 0.5 + 4.0,
        field.w - 20.0 - x,
        Style { colour: ink, ..ARTIST },
        &shown,
    );
    let busy = s.hub.searching;
    button(
        p,
        s,
        Rect::new(field.x + field.w + 8.0, field.y, 90.0, field.h),
        if busy { "SEARCHING" } else { "SEARCH" },
        busy,
        ACCENT,
        Target::HubSearch,
    );
    let spotify = s.hub.service == Service::Spotify;
    let green = rgb(s.hub.service.colour());
    let signed = s.hub.account().is_some();
    // A service that is searched without an account offers the sign-in beside its search.
    let offered = !signed && !spotify && s.hub.can_sign_in();
    let account_h = if signed || offered { 34.0 } else { 0.0 };
    if offered {
        let y = r.y + bar + 5.0;
        let waiting = s.hub.signing();
        let b = Rect::new(r.x + r.w - 110.0, y, 100.0, 24.0);
        button(p, s, b, if waiting { "STOP WAITING" } else { "SIGN IN" }, waiting, green, Target::HubSignIn);
        let msg = "Sign in for the songs you like and your playlists.";
        p.text_in(r.x + 12.0, y + 16.0, b.x - r.x - 24.0, Style { colour: GREY, ..ARTIST }, msg);
        p.rect(r.x, r.y + bar + account_h - 1.0, r.w, 1.0, 0.0, EDGE);
    }
    // The account's own row: its lists on the left, whose account it is on the right.
    if signed {
        let y = r.y + bar + 5.0;
        let list = s.hub.list.clone();
        let lists = list == crate::spotify::LISTS || list.starts_with(crate::spotify::LIST);
        let mixcloud = s.hub.service == Service::Mixcloud;
        button(
            p,
            s,
            Rect::new(r.x + 10.0, y, 96.0, 24.0),
            if mixcloud { "FAVOURITES" } else { "LIKED SONGS" },
            list == crate::spotify::LIKED,
            green,
            Target::HubShow(0),
        );
        if s.hub.service != Service::SoundCloud {
            let label = if mixcloud { "FOLLOWING" } else { "PLAYLISTS" };
            button(p, s, Rect::new(r.x + 112.0, y, 84.0, 24.0), label, lists, green, Target::HubShow(1));
        }
        let out = Rect::new(r.x + r.w - 82.0, y, 72.0, 24.0);
        button(p, s, out, "SIGN OUT", false, ACCENT, Target::HubSignOut);
        let mut right = out.x;
        if !s.hub.channels.is_empty() && s.hub.service == Service::YouTube {
            right -= 84.0;
            button(p, s, Rect::new(right, y, 76.0, 24.0), "CHANNEL", s.channel_menu, green, Target::HubChannels);
        }
        let name = s.hub.account().unwrap_or_default().to_owned();
        let nw = p.text_width(ARTIST, &name).min(right - r.x - 220.0).max(0.0);
        p.text_in(right - 10.0 - nw, y + 16.0, nw, ARTIST, &name);
        p.rect(r.x, r.y + bar + account_h - 1.0, r.w, 1.0, 0.0, EDGE);
    }
    let status_h = if s.hub.status.is_empty() { 0.0 } else { 24.0 };
    if status_h > 0.0 {
        let status = s.hub.status.clone();
        p.text_in(r.x + 12.0, r.y + bar + account_h + 16.0, r.w - 24.0, Style { colour: AMBER, ..ARTIST }, &status);
    }
    let top = bar + account_h + status_h;
    let top = top + sense(p, s, Rect::new(r.x, r.y + top, r.w, r.h - top));
    let foot = downloads(p, s, Rect::new(r.x, r.y + top, r.w, r.h - top));
    let list = Rect::new(r.x, r.y + top, r.w, r.h - top - foot);
    s.hub_area = list;
    if spotify && !signed {
        let msg = "Sign in to Spotify for your liked songs, your playlists and its search.";
        p.text_in(
            list.x + ((list.w - p.text_width(ARTIST, msg)) * 0.5).max(12.0),
            list.y + 40.0,
            list.w - 24.0,
            Style { colour: GREY, ..ARTIST },
            msg,
        );
        let waiting = s.hub.signing();
        let b = Rect::new(list.x + (list.w - 150.0) * 0.5, list.y + 58.0, 150.0, 30.0);
        button(p, s, b, if waiting { "STOP WAITING" } else { "SIGN IN" }, waiting, green, Target::HubSignIn);
        return;
    }
    if s.hub.hits.is_empty() {
        let msg = if busy {
            "Searching".to_string()
        } else if spotify || (signed && !s.hub.list.is_empty()) {
            "Nothing in this list yet.".to_string()
        } else if s.hub.service == Service::Mixcloud {
            "Search Mixcloud for mixes, @maker or #tag. SONGS gets a mix's tracklist.".to_string()
        } else {
            format!(
                "Search {}, then send a result to deck A or B. Audio is cached for next time.",
                s.hub.service.title()
            )
        };
        let msg = msg.as_str();
        p.text(
            list.x + (list.w - p.text_width(ARTIST, msg)) * 0.5,
            list.y + 40.0,
            Style { colour: GREY, ..ARTIST },
            msg,
        );
        if !busy && !spotify && s.hub.list.is_empty() {
            recent(p, s, Rect::new(list.x + 12.0, list.y + 64.0, list.w - 24.0, list.h - 64.0));
        }
        return;
    }
    hit(s, list, Target::HubList);
    let first = (s.hub.scroll / HUB_ROW).floor().max(0.0) as usize;
    let rows = (list.h / HUB_ROW).ceil() as usize + 1;
    let bw = 52.0;
    // The few rows just below are guessed too, after those shown: scrolled to, they are in already.
    // Not while a deck loads: the phone is busy measuring it, and those rows can wait.
    let loading = s.decks.iter().any(|d| d.loading);
    crate::estimate::deck_loading(loading);
    let ahead = if loading { 0 } else { AHEAD };
    for h in s.hub.hits.iter().skip(first + rows).take(ahead) {
        crate::estimate::ahead(&h.artist, &h.title);
    }
    for i in first..(first + rows).min(s.hub.hits.len()) {
        let y = list.y + i as f32 * HUB_ROW - s.hub.scroll + s.gap;
        if y < list.y - 1.0 || y + HUB_ROW > list.y + list.h + 1.0 {
            continue;
        }
        if s.hub_pick == Some(i) {
            p.rect(list.x, y, list.w, HUB_ROW, 0.0, rgb(0x2a2a3a));
        } else if i % 2 == 1 {
            p.rect(list.x, y, list.w, HUB_ROW, 0.0, rgb(0x121216));
        }
        let h = &s.hub.hits[i];
        let (title, artist, secs) = (h.title.clone(), h.artist.clone(), h.seconds);
        let pic = Rect::new(list.x + 8.0, y + 4.0, HUB_ROW - 8.0, HUB_ROW - 8.0);
        match s.hub.thumbs.get(&h.id) {
            Some(art) => art.draw(p, pic, 3.0),
            None => p.rect(pic.x, pic.y, pic.w, pic.h, 3.0, RAISED),
        }
        let left = pic.x + pic.w + 10.0;
        let tw = list.x + list.w - 2.0 * (bw + 6.0) - 90.0 - left;
        // Searching every service, the marks of those that have the song follow its title.
        let has =
            if s.hub.all { s.hub.merged.rows.get(i).map(|r| r.on.clone()).unwrap_or_default() } else { Vec::new() };
        let marks = 13.0 * has.len() as f32;
        // The related songs begin under a line of their own.
        let tier = |n: usize| s.hub.merged.rows.get(n).map(|r| r.why.tier);
        if s.hub.all && tier(i) == Some(crate::seek::Tier::Related) && (i == 0 || tier(i - 1) > tier(i)) {
            p.rect(list.x, y, list.w, 1.0, 0.0, ACCENT);
            let tag = "RELATED";
            p.text(
                list.x + list.w - p.text_width(ARTIST, tag) - 12.0,
                y + 12.0,
                Style { colour: ACCENT, ..ARTIST },
                tag,
            );
        }
        p.text_in(left, y + 18.0, (tw - marks).max(0.0), Style::new(12.5, Weight::Semibold, TEXT), &title);
        for (n, sv) in has.into_iter().enumerate() {
            service_mark(p, sv, Rect::new(left + tw - marks + 13.0 * n as f32, y + 7.0, 11.0, 11.0));
        }
        let guess = crate::estimate::guess(&artist, &title).unwrap_or_default();
        // Each part coloured by how well it would mix after the song playing now, when one plays.
        let tint = |m: Option<f32>| m.map_or(ARTIST, |m| Style { colour: crate::estimate::match_colour(m), ..ARTIST });
        let aw = p.text_width(ARTIST, &artist).min(tw);
        // The row picked shows why it stands where it does.
        let why =
            (s.hub.all && s.hub_pick == Some(i)).then(|| s.hub.merged.rows.get(i).map(|r| r.why.explain())).flatten();
        p.text_in(left, y + 34.0, tw, ARTIST, why.as_deref().unwrap_or(&artist));
        if let Some(g) = guess.genre.as_ref().filter(|_| why.is_none()) {
            let m = now.genre.as_deref().map(|n| crate::estimate::genre_match(n, g));
            p.text_in(left + aw, y + 34.0, (tw - aw).max(0.0), tint(m), &format!(" · {g}"));
        }
        let t = if secs > 0 { mmss(secs as f32) } else { String::new() };
        // A Mixcloud mix also offers its songs, read from its tracklist.
        let mix = !s.hub.all && s.hub.service == Service::Mixcloud && !h.id.starts_with(crate::spotify::LIST);
        let buttons = if mix { 3.0 } else { 2.0 };
        let right = list.x + list.w - buttons * (bw + 6.0) - 12.0;
        // The tempo and key guessed before it is got, over its length.
        let key = guess.key.map(|k| k.name()).unwrap_or_default();
        let bpm = if guess.bpm > 0.0 { format!("~{:.0}", guess.bpm) } else { String::new() };
        if bpm.is_empty() && key.is_empty() {
            p.text(right - p.text_width(ARTIST, &t), y + 26.0, ARTIST, &t);
        } else {
            let km = now.key.zip(guess.key).map(|(n, k)| crate::estimate::key_match(n, k));
            let bm = (now.bpm > 0.0 && guess.bpm > 0.0).then(|| crate::estimate::tempo_match(now.bpm, guess.bpm));
            let kx = right - p.text_width(ARTIST, &key);
            p.text(kx, y + 18.0, tint(km), &key);
            let gap = if key.is_empty() { 0.0 } else { 8.0 };
            p.text(kx - gap - p.text_width(ARTIST, &bpm), y + 18.0, tint(bm), &bpm);
            p.text(right - p.text_width(ARTIST, &t), y + 34.0, ARTIST, &t);
        }
        if s.hub.hits[i].id.starts_with(crate::spotify::LIST) {
            let b = Rect::new(list.x + list.w - (bw + 6.0), y + 7.0, bw, HUB_ROW - 14.0);
            button(p, s, b, "OPEN", false, green, Target::HubOpen(i));
            continue;
        }
        if mix {
            let b = Rect::new(list.x + list.w - 3.0 * (bw + 6.0), y + 7.0, bw, HUB_ROW - 14.0);
            button(p, s, b, "SONGS", false, green, Target::HubSongs(i));
        }
        for d in s.fore() {
            let colour = DECK[d];
            let b = Rect::new(list.x + list.w - (2 - d % 2) as f32 * (bw + 6.0), y + 7.0, bw, HUB_ROW - 14.0);
            let getting = s.hub.fetching.iter().find(|f| f.0 == s.hub.hits[i].id && f.1 == d).map(|f| f.2);
            let label = match getting {
                Some(f) => format!("{:.0}%", f * 100.0),
                None => format!("DECK {}", NAMES[d]),
            };
            button(p, s, b, &label, getting.is_some(), colour, Target::HubLoad(i, d));
            if let Some(f) = getting {
                p.rect(b.x + 2.0, b.y + b.h - 3.0, (b.w - 4.0) * f, 2.0, 1.0, colour);
            }
        }
    }
    scroll_bar(p, list, s.hub.scroll, s.hub.hits.len() as f32 * HUB_ROW);
}

/// DJ Sugar's `section.svg`: a black frame lit along the top, shaded along the bottom.
fn section(p: &mut Painter, r: Rect, fill: u32) {
    p.outlined(r.x, r.y, r.w, r.h, 0.0, fill, 1.0, rgb(0x000000));
    p.rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, 2.0, 0.0, fade(rgb(0xffffff), 0x10));
    p.rect(r.x + 1.0, r.y + r.h - 3.0, r.w - 2.0, 2.0, 0.0, fade(rgb(0x000000), 0x20));
    p.rect(r.x + 1.0, r.y + 1.0, 2.0, r.h - 2.0, 0.0, fade(rgb(0xffffff), 0x08));
    p.rect(r.x + r.w - 3.0, r.y + 1.0, 2.0, r.h - 2.0, 0.0, fade(rgb(0xffffff), 0x08));
}

/// DJ Sugar's `knob.svg`: shadow, a #303030 to #181818 body inside a lit rim,
/// then a #404040 to #282828 cap.
fn skin_knob(p: &mut Painter, cx: f32, cy: f32, rad: f32) {
    p.disc(cx, cy, rad, fade(rgb(0x000000), 0x80), fade(rgb(0x000000), 0x80));
    p.outlined(cx - rad * 0.95, cy - rad * 0.95, rad * 1.9, rad * 1.9, rad * 0.95, 0, 1.0, fade(rgb(0xffffff), 0x10));
    let b = rad * 0.9;
    p.gradient(cx - b, cy - b, b * 2.0, b * 2.0, b, rgb(0x303030), rgb(0x181818), 0.0, 0);
    let c = rad * 0.71;
    p.outlined(cx - c - 1.0, cy - c - 1.0, c * 2.0 + 2.0, c * 2.0 + 2.0, c + 1.0, 0, 1.0, fade(rgb(0x000000), 0x40));
    p.gradient(cx - c, cy - c, c * 2.0, c * 2.0, c, rgb(0x404040), rgb(0x282828), 0.0, 0);
    p.outlined(cx - c, cy - c, c * 2.0, c * 2.0, c, 0, 1.0, fade(rgb(0xffffff), 0x14));
}

/// Both decks' summaries side by side, or stacked when a column is too narrow; returns the height used.
fn minis(p: &mut Painter, s: &mut State, r: Rect) -> f32 {
    if r.w >= 560.0 {
        for d in s.fore() {
            mini_deck(p, s, Rect::new(r.x + (d % 2) as f32 * r.w * 0.5, r.y, r.w * 0.5, r.h), d);
        }
        return r.h;
    }
    let h = (r.h * 0.5).max(52.0);
    for d in s.fore() {
        mini_deck(p, s, Rect::new(r.x, r.y + (d % 2) as f32 * h, r.w, h), d);
    }
    2.0 * h
}

/// The cross that calls off the listening for a track's words.
fn hear_stop(p: &mut Painter, s: &mut State, x: Rect) {
    let c = (x.x + x.w * 0.5, x.y + x.h * 0.5);
    p.line((c.0 - 3.5, c.1 - 3.5), (c.0 + 3.5, c.1 + 3.5), 1.5, GREY);
    p.line((c.0 - 3.5, c.1 + 3.5), (c.0 + 3.5, c.1 - 3.5), 1.5, GREY);
    hit(s, x, Target::HearStop);
}

/// Synced lyrics of the playing deck, the current line in the deck colour.
pub(crate) fn lyrics(p: &mut Painter, s: &mut State, r: Rect) {
    section(p, r, INK);
    p.text(r.x + 12.0, r.y + 20.0, SMALL, "LYRICS");
    let has = |d: usize| s.decks[d].loaded.as_ref().is_some_and(|l| !l.lyrics.lines.is_empty());
    let Some(d) = (0..2).find(|&d| s.telemetry.decks[d].playing && has(d)).or_else(|| (0..2).find(|&d| has(d))) else {
        p.text_in(r.x + 12.0, r.y + 44.0, r.w - 24.0, ARTIST, "No lyrics for the loaded tracks");
        if let Some((_, now)) = &s.hearing {
            p.text_in(r.x + 12.0, r.y + 62.0, r.w - 46.0, Style { colour: theme::DIM, ..ARTIST }, now);
            hear_stop(p, s, Rect::new(r.x + r.w - 32.0, r.y + 48.0, 22.0, 22.0));
        }
        return;
    };
    // A track being listened to says how far along that is, where its lyrics are headed.
    if let (Some((file, now)), Some(l)) = (&s.hearing, &s.decks[d].loaded)
        && matches!(&l.entry.source, crate::library::Source::File(f) if f == file)
    {
        p.text_in(r.x + 70.0, r.y + 20.0, r.w - 104.0, Style { colour: theme::DIM, ..SMALL }, now);
        hear_stop(p, s, Rect::new(r.x + r.w - 32.0, r.y + 5.0, 22.0, 22.0));
    }
    // The words can be moved by hand; let go, they glide back to the line being sung.
    let body = Rect::new(r.x, r.y + 30.0, r.w, r.h - 34.0);
    hit(s, body, Target::Lyrics);
    s.lyrics_area = body;
    let held = s.pressed(Target::Lyrics) || s.lyrics_touch.is_some_and(|t| t.elapsed() < crate::state::LYRICS_REST);
    let dt = crate::clock::since(s.lyrics_seen, 0.1);
    let ease = |from: f32, to: f32, rate: f32| {
        let v = from + (to - from) * (1.0 - (-dt * rate).exp());
        if (v - to).abs() < 0.5 { to } else { v }
    };
    let Some(l) = &s.decks[d].loaded else { return };
    let at = s.decks[d].seconds(s.telemetry.decks[d].position);
    let cur = l.lyrics.current(at);
    let (x, w) = (r.x + 12.0, r.w - 24.0);
    let (line_h, fold_h) = (22.0, 18.0);
    let lit = Style::new(14.0, Weight::Bold, DECK[d]);
    // The current line as karaoke: sung words in the deck colour, the word being sung filling in.
    let set = |p: &Painter, n: usize| {
        let line = &l.lyrics.lines[n];
        if Some(n) != cur {
            let past = cur.is_some_and(|c| n < c);
            return flow(p, &[(&line.text, Style { px: 12.5, colour: if past { DARK } else { GREY }, ..ARTIST })], w);
        }
        let f = l.lyrics.fill(n, at);
        let mix = fade(DECK[d], 0x60 + (159.0 * f.part.clamp(0.0, 1.0)) as u32);
        flow(p, &[(&f.sung, lit), (&f.word, Style { colour: mix, ..lit }), (&f.rest, Style { colour: TEXT, ..lit })], w)
    };
    let key = (d, l.lyrics.lines.as_ptr() as usize, l.lyrics.lines.len(), w.to_bits(), cur);
    let mut lines = match s.lyrics_laid.take() {
        Some((k, lines)) if k == key => lines,
        _ => (0..l.lyrics.lines.len()).map(|n| set(p, n)).collect(),
    };
    if let Some(c) = cur {
        lines[c] = set(p, c);
    }
    let mut tops = Vec::with_capacity(lines.len());
    let mut total = 0.0;
    for rows in &lines {
        tops.push(total);
        total += line_h + fold_h * rows.len().saturating_sub(1) as f32;
    }
    let room = body.h - 14.0;
    let reach = (total - room).max(0.0);
    let to = cur.map_or(0.0, |c| tops[c] - room / 3.0).clamp(0.0, reach);
    // Lyrics just opened start where they belong; after that they glide.
    let down = if dt < 0.1 { ease(s.lyrics_at, to, 9.0) } else { to };
    let mut pull = (down + s.lyrics_pull).clamp(0.0, reach) - down;
    if !held {
        pull = ease(pull, 0.0, 7.0);
    }
    for (rows, top) in lines.iter().zip(&tops) {
        for (row, words) in rows.iter().enumerate() {
            let y = r.y + 44.0 + top + row as f32 * fold_h - down - pull;
            if y < body.y + 12.0 || y > r.y + r.h - 8.0 {
                continue;
            }
            for (dx, word, style) in words {
                p.text(x + dx, y, *style, word);
            }
        }
    }
    s.lyrics_laid = Some((key, lines));
    (s.lyrics_at, s.lyrics_pull, s.lyrics_seen) = (down, pull, std::time::Instant::now());
    if !held {
        s.lyrics_touch = None;
    }
}

/// Words set out in rows no wider than `w`, none cut short: each with how far along its row it starts. A word
/// wider than a row is broken where it must be.
fn flow(p: &Painter, parts: &[(&str, Style)], w: f32) -> Vec<Vec<(f32, String, Style)>> {
    let mut rows: Vec<Vec<(f32, String, Style)>> = vec![Vec::new()];
    let mut cx = 0.0;
    for &(text, style) in parts {
        let space = p.text_width(style, " ");
        for word in text.split_whitespace() {
            let whole = p.text_width(style, word);
            let pieces: Vec<String> =
                if whole > w { word.chars().map(String::from).collect() } else { vec![word.to_owned()] };
            for (n, piece) in pieces.into_iter().enumerate() {
                let wide = if whole > w { p.text_width(style, &piece) } else { whole };
                let gap = if n == 0 && cx > 0.0 { space } else { 0.0 };
                if cx > 0.0 && cx + gap + wide > w {
                    rows.push(Vec::new());
                    cx = 0.0;
                } else {
                    cx += gap;
                }
                rows.last_mut().expect("a row").push((cx, piece, style));
                cx += wide;
            }
        }
    }
    rows
}

/// The track picker a LOAD button opens: the library over everything below the toolbar.
fn browser(p: &mut Painter, s: &mut State, w: f32, h: f32, top: f32) {
    let Some(d) = s.browser else { return };
    p.layer();
    let r = Rect::new(4.0, top + 4.0, w - 8.0, h - top - 8.0);
    hit(s, r, Target::CloseBrowser);
    section(p, r, INK);
    p.outlined(r.x, r.y, r.w, r.h, 0.0, 0, 1.5, DECK[d]);
    let head = Style::new(14.0, Weight::Bold, DECK[d]);
    let x = r.x + 24.0 + p.text(r.x + 12.0, r.y + 25.0, head, &format!("Load to deck {}", NAMES[d]));
    let (q, st) = if s.query.is_empty() {
        ("Type to search", Style { colour: DARK, ..TITLE })
    } else {
        (s.query.as_str(), TITLE)
    };
    let q = q.to_string();
    let tw = p.text_in(x, r.y + 25.0, r.w - x - 124.0, st, &q);
    if !s.query.is_empty() {
        p.rect(x + tw + 2.0, r.y + 12.0, 1.5, 17.0, 0.0, ACCENT);
        clear_x(p, s, Rect::new(x, r.y + 7.0, r.x + r.w - 86.0 - x, 26.0), Target::SearchClear);
    }
    button(p, s, Rect::new(r.x + r.w - 78.0, r.y + 7.0, 70.0, 26.0), "CLOSE", false, ACCENT, Target::CloseBrowser);
    library(p, s, Rect::new(r.x + 1.0, r.y + 40.0, r.w - 2.0, r.h - 41.0));
}

fn transport(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    let playing = s.telemetry.decks[d].playing;
    let bh = ((r.h - 4.0) * 0.5).min(r.w * 0.9);
    let play = Rect::new(r.x, r.y + r.h - 2.0 * bh - 4.0, r.w, bh);
    let down = s.lit(Target::Play(d));
    let (fill, edge) = match (playing, down) {
        (true, _) => (fade(GREEN, 0x30), GREEN),
        (false, true) => (rgb(0x2c2c33), rgb(0x3a3a42)),
        (false, false) => (RAISED, EDGE),
    };
    p.outlined(play.x, play.y, play.w, play.h, 5.0, fill, 1.0, edge);
    let ink = if playing { GREEN } else { TEXT };
    let (cx, cy, k) = (play.x + play.w * 0.5, play.y + play.h * 0.5, (bh * 0.2).min(10.0));
    if playing {
        p.rect(cx - k * 0.8, cy - k, k * 0.55, k * 2.0, 1.0, ink);
        p.rect(cx + k * 0.25, cy - k, k * 0.55, k * 2.0, 1.0, ink);
    } else {
        for i in 0..(k * 2.0) as i32 {
            let fy = i as f32;
            let len = (k * 1.7) * (1.0 - (fy - k).abs() / k);
            p.rect(cx - k * 0.6, cy - k + fy, len, 1.0, 0.0, ink);
        }
    }
    hit(s, play, Target::Play(d));
    let cue = Rect::new(r.x, play.y + bh + 4.0, r.w, bh);
    let held = s.lit(Target::Cue(d));
    let (fill, edge, ink) = if held { (fade(AMBER, 0x40), AMBER, AMBER) } else { (RAISED, EDGE, TEXT) };
    p.outlined(cue.x, cue.y, cue.w, cue.h, 5.0, fill, 1.0, edge);
    let cs = Style { colour: ink, ..TAB };
    p.text(cue.x + (cue.w - p.text_width(cs, "CUE")) * 0.5, cue.y + cue.h * 0.5 + 4.0, cs, "CUE");
    hit(s, cue, Target::Cue(d));
}

fn info(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    let deck = &s.decks[d];
    let t = s.telemetry.decks[d];
    let art = r.h;
    p.rect(r.x, r.y, art, art, 4.0, fade(DECK[d], 0x40));
    let num = NAMES[d];
    let big = Style::new(art * 0.42, Weight::Bold, DECK[d]);
    p.text(r.x + (art - p.text_width(big, num)) * 0.5, r.y + art * 0.66, big, num);
    let right = 150.0f32.min(r.w * 0.4);
    let tx = r.x + art + 8.0;
    let tw = r.w - art - right - 16.0;
    match &deck.loaded {
        Some(l) => {
            p.text_in(tx, r.y + r.h * 0.42, tw, TITLE, &l.entry.title);
            // In a mix the line under the title names the song playing in it.
            match deck.mix.segment() {
                Some(m) if !m.artist.is_empty() => {
                    let name = crate::short::short(format_args!("{} - {}", m.artist, m.title));
                    p.text_in(tx, r.y + r.h * 0.42 + 14.0, tw, ARTIST, &name);
                }
                Some(m) => {
                    p.text_in(tx, r.y + r.h * 0.42 + 14.0, tw, ARTIST, &m.title);
                }
                None => {
                    p.text_in(tx, r.y + r.h * 0.42 + 14.0, tw, ARTIST, &l.entry.folder);
                }
            }
            let remain = deck.seconds(deck.length() - t.position);
            let rx = r.x + r.w - right;
            let time = crate::short::clock("-", remain);
            let time_x = r.x + r.w - 4.0 - p.text_width(TIME, &time);
            p.text(time_x, r.y + r.h * 0.42, TIME, &time);
            if let Some(st) = l.structure.as_ref().filter(|_| s.settings.on(crate::settings::Opt::Sections)) {
                sections::countdown(p, st, time_x - 8.0, r.y + r.h * 0.42, t.position / f64::from(l.rate.max(1)));
            }
            let mut line = crate::short::short(format_args!(""));
            if let Some(g) = l.grid {
                let _ = write!(line, "{:.2} BPM  ", g.bpm * (1.0 + f64::from(deck.rate) * s.settings.rate_range()));
            }
            if let Some(k) = l.key {
                s.settings.write_key(&mut line, k);
                let _ = line.write_str("  ");
            }
            let _ = write!(line, "{:+.1}%", deck.rate * 8.0);
            let lw = p.text_width(SMALL, &line);
            p.text_in(
                (r.x + r.w - 4.0 - lw).max(rx),
                r.y + r.h * 0.42 + 14.0,
                right,
                Style { colour: AMBER, ..SMALL },
                &line,
            );
        }
        None => {
            let msg = if deck.loading { "Loading" } else { "Tap to pick a track" };
            p.text_in(tx, r.y + r.h * 0.5 + 4.0, tw, Style { colour: DARK, ..ARTIST }, msg);
        }
    }
    hit(s, Rect::new(r.x, r.y, r.w - right, r.h), Target::Browse(d));
    hit(s, Rect::new(r.x + r.w - right, r.y, right, r.h), Target::Grid(d));
}

/// Marks a stretch of a waveform as one playback jumps past.
fn skipped(p: &mut Painter, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, fade(rgb(0x000000), 0xa0));
    let mut x = r.x;
    while x < r.x + r.w {
        let w = 4.0f32.min(r.x + r.w - x);
        p.rect(x, r.y, w, 2.0, 0.0, theme::DIM);
        p.rect(x, r.y + r.h - 2.0, w, 2.0, 0.0, theme::DIM);
        x += 8.0;
    }
}

fn overview(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    p.rect(r.x, r.y, r.w, r.h, 3.0, DEEP);
    let deck = &s.decks[d];
    let Some(l) = &deck.loaded else { return };
    let len = deck.length().max(1.0);
    let played = (s.telemetry.decks[d].position / len) as f32;
    if l.overview.is_empty() {
        crate::classic::coming(p, r);
    }
    let n = l.overview.len();
    let cols = if n == 0 { 0 } else { r.w.max(1.0) as usize };
    for c in 0..cols {
        let i = c * n / cols;
        let a = f32::from(l.overview[i]) / 255.0 * r.h * 0.48;
        let ink = if (c as f32) < played * cols as f32 { DARK } else { DECK[d] };
        p.rect(r.x + c as f32, r.y + r.h * 0.5 - a, 1.0, a * 2.0 + 0.5, 0.0, ink);
    }
    if s.settings.on(crate::settings::Opt::SkipNonMusic) {
        let secs = deck.seconds(len).max(0.001);
        for &(a, b) in &l.skips {
            let (x0, x1) = ((a / secs).min(1.0) as f32 * r.w, (b / secs).min(1.0) as f32 * r.w);
            skipped(p, Rect::new(r.x + x0, r.y, (x1 - x0).max(1.0), r.h));
        }
    }
    if let Some(st) = l.structure.as_ref().filter(|_| s.settings.on(crate::settings::Opt::Sections)) {
        sections::overview(p, st, r, deck.seconds(len).max(0.001));
    }
    for (cue, &c) in deck.cues.iter().zip(&deck.cue_colours) {
        if let Some(cue) = cue {
            p.rect(r.x + (cue / len) as f32 * r.w, r.y, 1.0, r.h, 0.0, CUES[usize::from(c) % 8]);
        }
    }
    if let Some((from, to)) = s.mix_span(d) {
        let (x0, x1) = (r.x + r.w * from, r.x + r.w * to);
        p.rect(x0, r.y + 1.0, x1 - x0, r.h - 2.0, 0.0, fade(theme::AUTOMIX, 0x2e));
        p.rect(x0, r.y + 1.0, 1.0, r.h - 2.0, 0.0, theme::AUTOMIX);
        p.rect(x1 - 1.0, r.y + 1.0, 1.0, r.h - 2.0, 0.0, theme::AUTOMIX);
    }
    p.rect(r.x + r.w * played - 1.0, r.y, 2.0, r.h, 1.0, TEXT);
    hit(s, r, Target::Overview(d));
}

fn knob(p: &mut Painter, s: &mut State, r: Rect, v: f32, colour: u32, label: &str, target: Target) {
    let k = r.w.min(r.h - 10.0);
    let (cx, cy) = (r.x + r.w * 0.5, r.y + k * 0.5);
    let rad = k * 0.5;
    let thick = (k * 0.09).max(2.0);
    p.arc(cx, cy, rad, thick, 0.625, 0.75, rgb(0x0c0c0c));
    let (a, b) = if v >= 0.5 { (0.5, v) } else { (v, 0.5) };
    if (v - 0.5).abs() >= 0.01 {
        p.arc(cx, cy, rad, thick, 0.625 + a * 0.75, (b - a) * 0.75, colour);
    }
    let body = rad - thick - 2.0;
    skin_knob(p, cx, cy, body);
    let ang = (0.625 + v * 0.75) * std::f32::consts::TAU;
    let (sn, cs) = ang.sin_cos();
    p.line((cx + sn * body * 0.25, cy - cs * body * 0.25), (cx + sn * body * 0.85, cy - cs * body * 0.85), 2.0, TEXT);
    let lw = p.text_width(SMALL, label);
    p.text(r.x + (r.w - lw) * 0.5, r.y + k + 9.0, SMALL, label);
    hit(s, r, target);
}

/// A count of tracks in words.
fn tracks(n: usize) -> String {
    if n == 1 { "1 track".to_string() } else { format!("{n} tracks") }
}

/// A model on its way down: what for, how far, as a bar at the foot of the screen.
fn getting(p: &mut Painter, w: f32, y: f32, (what, done, all): (&str, u64, u64)) {
    let mb = |b: u64| b >> 20;
    let label = match (done * 100).checked_div(all) {
        Some(pc) => format!("Downloading {what}: {pc}% of {} MB", mb(all)),
        None => format!("Downloading {what}: {} MB", mb(done)),
    };
    let (bw, bh) = ((w - 32.0).min(420.0), GETTING_H);
    let x = (w - bw) * 0.5;
    p.rect(x, y, bw, bh, 8.0, theme::PANEL);
    p.text_in(x + 12.0, y + 18.0, bw - 24.0, SMALL, &label);
    p.rect(x + 12.0, y + bh - 14.0, bw - 24.0, 4.0, 2.0, theme::RAISED);
    let f = if all > 0 { done as f32 / all as f32 } else { 0.0 };
    // In whole points, so the screen is redrawn when the bar visibly grows, not at every byte.
    p.rect(x + 12.0, y + bh - 14.0, ((bw - 24.0) * f.clamp(0.0, 1.0)).round(), 4.0, 2.0, ACCENT);
}

#[cfg(test)]
mod notice_tests {
    use super::*;

    #[test]
    fn the_download_panel_stands_above_a_bar_of_pages_but_not_beside_a_column() {
        let gap = NOTICE_GAP;
        assert_eq!(above_the_pages([36.0, 2200.0, 2200.0, 2200.0].into_iter(), 2316.0), 2200.0 - gap);
        assert_eq!(above_the_pages([100.0, 300.0, 500.0, 700.0].into_iter(), 1080.0), 1080.0, "a column at the side");
        assert_eq!(above_the_pages(std::iter::empty(), 1080.0), 1080.0);
    }

    #[test]
    fn the_download_notice_stands_clear_of_the_playing_song_and_the_tabs() {
        let shapes = [
            ("upright phone", 1080.0, 2316.0, 2.6),
            ("lying phone", 2316.0, 1080.0, 2.6),
            ("laptop", 1920.0, 1080.0, 1.0),
        ];
        for (name, w, h, scale) in shapes {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Lib;
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            let (lw, lh) = (w / scale, h / scale);
            for _ in 0..3 {
                s.tick();
                p.begin(scale);
                paint(&mut p, &mut s, lw, lh);
            }
            let floor = notice_floor(&s, lw, lh);
            let (g, _) = notice_tops(floor.clamp(GETTING_H + TOAST_H + NOTICE_GAP, lh), true, false);
            let notice = Rect::new(0.0, g.unwrap(), lw, GETTING_H);
            let bars = s
                .hits
                .iter()
                .filter(|t| t.rect.y > lh * 0.5 && matches!(t.target, Target::ListenOpen | Target::ListenTab(_)));
            let mut met = 0;
            for b in bars {
                met += 1;
                assert!(
                    notice.y + notice.h <= b.rect.y,
                    "{name}: the notice {notice:?} meets {:?} at {:?}",
                    b.target,
                    b.rect
                );
            }
            assert!(met > 0, "{name}: no bar at the foot was drawn");
            if name == "upright phone" {
                assert!(s.hits.iter().any(|t| t.target == Target::ListenOpen), "the playing song's strip is shown");
            }
        }
    }

    #[test]
    fn the_download_notice_stays_put_while_the_strip_is_held() {
        for (name, w, h, scale) in [("upright phone", 1080.0, 2316.0, 2.6), ("lying phone", 2316.0, 1080.0, 2.6)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Lib;
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            let (lw, lh) = (w / scale, h / scale);
            let frame = |p: &mut sugar_ui::Painter, s: &mut State| {
                s.tick();
                p.begin(scale);
                paint(p, s, lw, lh);
            };
            (0..3).for_each(|_| frame(&mut p, &mut s));
            let rest = notice_floor(&s, lw, lh);
            let Some(strip) = s.hits.iter().find(|t| t.target == Target::ListenOpen).map(|t| t.rect) else {
                continue;
            };
            s.pointer_down(7, strip.x + strip.w * 0.5, strip.y + strip.h * 0.5);
            // The press eases by steps the test hands in: by the clock a slow machine held it long enough to count.
            s.listen.stepped(1.0 / 120.0);
            for _ in 0..30 {
                frame(&mut p, &mut s);
                let held = notice_floor(&s, lw, lh);
                assert!((held - rest).abs() < 0.01, "{name}: the notice moved from {rest} to {held} under a finger");
            }
        }
    }

    #[test]
    fn notices_stack_above_the_status_lines() {
        let h = 1080.0;
        let clear = clear_of_status(View::Dj, h, FOOTER);
        assert!(clear <= h - FOOTER - LIB_BAR, "nothing reaches the library's bar or the footer");
        let (g, t) = notice_tops(clear, true, true);
        let (g, t) = (g.unwrap(), t.unwrap());
        assert!(g + GETTING_H <= clear && t + TOAST_H <= g, "the toast stands above the download, apart");
        assert_eq!(notice_tops(clear, false, true).1, Some(clear - TOAST_H), "alone it takes the lowest place");
        assert_eq!(notice_tops(clear, true, false), (Some(clear - GETTING_H), None));
    }

    #[test]
    fn the_upright_bar_has_the_seven_modes_over_listen() {
        // The owner's phone, the common sizes and the smallest window the app opens at.
        for (w, h) in [(1080.0 / 2.6, 2316.0 / 2.6), (412.0, 915.0), (360.0, 800.0), (320.0, 640.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Lib;
            let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            p.begin(2.6);
            paint(&mut p, &mut s, w, h);
            let tabs: Vec<Rect> = MODES.iter().map(|&(_, v)| s.rect_of(Target::View(v)).expect("a mode")).collect();
            for (n, (t, (name, _))) in tabs.iter().zip(MODES).enumerate() {
                let least = if w < 360.0 { 36.0 } else { 40.0 };
                assert!(t.y == 0.0 && t.h >= 48.0 && t.w >= least, "{w}: {name} is a thumb's target, {t:?}");
                assert!(p.text_width(MODE_NAME, name) * 0.84 <= t.w && t.x + t.w <= w, "{w}: {name} fits, {t:?}");
                if let Some(next) = tabs.get(n + 1) {
                    assert!(t.x + t.w <= next.x + 0.01, "{name} stops where the next begins");
                }
            }
            // Perform's panes are Perform's alone, and Perform lies on its side.
            for (name, v) in PANES.into_iter().skip(1) {
                assert!(s.rect_of(Target::View(v)).is_none(), "{w}: {name} is Perform's alone");
            }
        }
    }

    #[test]
    fn tabs_share_the_room_and_none_is_too_narrow_to_touch() {
        let (wide, small) = tab_widths([14.0, 34.0, 52.0], 220.0);
        assert_eq!(small, 1.0);
        assert!((wide.iter().sum::<f32>() - 220.0).abs() < 0.01, "they fill the room: {wide:?}");
        assert!((wide[1] - wide[0] - 20.0).abs() < 0.01, "each has its name and the same air: {wide:?}");
        // Tight: the short name keeps a finger's width, the others give the room up, the names stay whole.
        let (tight, small) = tab_widths([14.0, 34.0, 52.0], 124.0);
        assert_eq!((tight[0], small), (24.0, 1.0));
        assert!(tight.iter().sum::<f32>() <= 124.01 && tight[2] >= 58.0, "{tight:?}");
        // Too tight for the names as they are: they are written smaller, and still nothing leaves the room.
        let (least, small) = tab_widths([14.0, 34.0, 52.0], 112.0);
        assert!(small < 1.0 && least.iter().sum::<f32>() <= 112.01, "{least:?} at {small}");
        assert!(least.iter().all(|&w| w >= 24.0));
    }

    /// A download under way and a toast over the library at the owner's lying phone and a desktop, for the eye.
    #[test]
    #[ignore = "writes pictures for a person to look at"]
    fn pictures_of_notices_over_the_library() {
        let dir = std::path::Path::new("/tmp/notices");
        std::fs::create_dir_all(dir).unwrap();
        let shapes = [("phone-lying", (2316.0, 1080.0, 1.27)), ("desk", (1920.0, 1080.0, 1.0))];
        let player = [
            ("player-upright", (1080.0, 2316.0, 2.6)),
            ("player-lying", (2316.0, 1080.0, 2.6)),
            ("player-laptop", (1920.0, 1080.0, 1.0)),
        ];
        for (name, (w, h, scale)) in shapes.into_iter().chain(player) {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = if name.starts_with("player") { View::Lib } else { View::Dj };
            s.status = Some("Loading 1 track".into());
            s.toast = Some(("The lyrics model is downloading".into(), crate::clock::now()));
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
            let (lw, lh) = (w / scale, h / scale);
            for _ in 0..3 {
                s.tick();
                p.begin(scale);
                let toast = s.toast.take();
                paint(&mut p, &mut s, lw, lh);
                s.toast = toast;
                let floor = notice_floor(&s, lw, lh);
                notices(&mut p, &mut s, lw, lh, floor, Some(("the lyrics model", 3 << 20, 9 << 20)));
            }
            let ground = p.ground();
            r.render(&mut p, ground);
            r.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for b in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[b[2], b[1], b[0]]);
                    }
                }
                std::fs::write(dir.join(format!("{name}.ppm")), out).unwrap();
            });
        }
    }
}
