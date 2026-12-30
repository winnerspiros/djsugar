//! The song playing, as a page of its own: the cover running out into its colours, its names and words, where it
//! is, the transport, and how songs follow each other. Behind it, what plays next.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Vj, Weight, rgb};

use super::glass::{self, BLACK, FAINT, Mark, NIGHT, Palette, SOFT, TEXT, WHITE, dim, mark, mix};
use super::motion::{BOUNCE, GLIDE, SETTLE, SNAP, key};
use super::{
    K_ART, K_BAR, K_FILM, K_HEART, K_PRESS, K_ROW, K_WORDS, REPEAT_OFF, REPEAT_ONE, SCROLL_QUEUE, blank, cover, press,
    round, touch,
};
use crate::library::Source;
use crate::settings::Opt;
use crate::state::{State, Target};
use crate::sugar::{fade, mmss};
use crate::theme::centred;

/// A liked song's heart.
const HEART: u32 = rgb(0xff5a7a);
/// A row of the queue: a song of the library, or one found online with what touching it does.
enum Line {
    Song(u32),
    Other(Target),
}

/// The words of a queued or station row, worked out only for the rows drawn: not every queued row each frame.
fn other_words(s: &State, t: Target) -> (String, String) {
    match t {
        Target::ListenQueued(m) => match s.listen.up_next.get(usize::from(m)) {
            Some(crate::listen::Up::Track(k)) => {
                s.entry_by_key(k).and_then(|i| s.entries.get(i)).map_or_else(Default::default, |e| {
                    (e.title.to_string(), if e.artist.is_empty() { &e.folder } else { &e.artist }.to_string())
                })
            }
            Some(crate::listen::Up::Hit(h, _)) => (h.title.clone(), h.artist.clone()),
            None => Default::default(),
        },
        Target::ListenLined(m) => {
            s.listen_lined(usize::from(m)).map_or_else(Default::default, |h| (h.title.clone(), h.artist.clone()))
        }
        Target::ListenStation(m) => {
            s.listen.station.get(usize::from(m)).map_or_else(Default::default, |h| (h.title.clone(), h.artist.clone()))
        }
        _ => Default::default(),
    }
}

/// How many of the station's songs the queue shows.
pub(crate) const STATION_SHOWN: usize = 30;

/// The song on `live` over `r`. As a `sheet` it is a page pulled up over the rest, to be sent back down; else it
/// is a pane that stays.
pub fn playing(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette, sheet: bool) {
    // Pulled down, the page is a card whose top corners round as it leaves the top, its ground going with it.
    let corner = if sheet { ((r.y - s.listen.bounds.y) * 0.25).clamp(0.0, 28.0) } else { 0.0 };
    p.gradient(r.x, r.y, r.w, r.h, corner, pal.deep, mix(pal.foot, NIGHT, 0.5), 0.0, 0);
    // Behind it all the cover as a haze over the whole page, darker toward the foot for the buttons to read on.
    // Blurred once a song, it costs a frame no more than any picture.
    // A new song's haze fades in over the last one's, which stays until it has one: no flash of bare ground.
    if let Some(a) = live.and_then(|d| s.decks[d].loaded.as_ref()).and_then(|l| l.art.as_ref().or(l.big.as_ref()))
        && s.listen.haze.as_ref().is_none_or(|h| h.0 != a.key)
    {
        let was = s.listen.haze.replace((a.key, super::hazed(a))).map(|h| h.1);
        s.listen.haze_was = (was, Some(crate::clock::now()));
    }
    if let Some((_, haze)) = s.listen.haze.as_ref().filter(|_| live.is_some()) {
        let k = arriving(s.listen.haze_was.1);
        if let Some(was) = s.listen.haze_was.0.as_ref().filter(|_| k < 1.0) {
            was.draw(p, r, corner);
            s.listen.smooth = true;
        }
        faded(p, haze, r, corner, k);
        // Shapes are drawn under the pictures of their layer: what darkens the haze needs one above it.
        p.layer();
        p.gradient(r.x, r.y, r.w, r.h, corner, fade(NIGHT, 0x30), fade(NIGHT, 0x98), 0.0, 0);
    }
    // With pages beside it, its ground runs into theirs with no line between: their colour comes in over it.
    let beside = s.listen.bounds.x + s.listen.bounds.w - (r.x + r.w);
    if !sheet && beside > 1.0 {
        let reach = (r.w * 0.4).min(220.0);
        let (top, foot) = (super::page_colour(r, r.y, pal), super::page_colour(r, r.y + r.h, pal));
        p.seam(r.x + r.w - reach, r.y, reach, r.h, top, foot);
    }
    // The song's page over the pages, or given the screen on its side, is pulled down by its ground to give
    // them back.
    if sheet || s.listen_full {
        touch(
            s,
            Rect::new(r.x, r.y.max(s.listen.bounds.y), r.w, s.listen.bounds.h - (r.y - s.listen.bounds.y)),
            Target::ListenSheet,
        );
    }
    if sheet {
        s.listen.carried = (false, false);
    }
    let compact = r.h < 560.0;
    let pad = (r.w * 0.06).clamp(16.0, 30.0);
    let below = if compact { 236.0 } else { 334.0 };
    let top = if sheet { 62.0 } else { pad };
    let side = (r.w - pad * 2.0).min(r.h - below - top - 6.0).max(0.0);
    let on = live.is_some() && s.sounding();
    let loaded = live.and_then(|d| s.decks[d].loaded.as_ref().map(|l| (d, l)));
    let (title, artist, gone, total, kind, (line, reach)) = match loaded {
        Some((d, l)) => {
            let total = l.frames as f64 / f64::from(l.rate.max(1));
            let gone = s.decks[d].seconds(s.telemetry.decks[d].position).clamp(0.0, total);
            let ext = match &l.entry.source {
                Source::File(f) => f.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default(),
                Source::Sample(_) => "Built in".into(),
            };
            let kind = format!("{ext} \u{b7} {:.1} kHz", f64::from(l.rate) / 1000.0);
            let heard = s.heard(d);
            // In a mix the song playing is named, not the video, and its own lyrics are shown.
            let mix = &s.decks[d].mix;
            let lines: &[djsugar_engine::lyrics::Line] = mix.lyrics.as_deref().unwrap_or(&l.lyrics.lines);
            let n = lines.iter().rposition(|ln| ln.start.is_some_and(|t| t <= heard));
            let line = n.map(|n| (lines[n].text.clone(), reached(lines, n, heard))).unwrap_or_default();
            let (title, artist) = match mix.segment() {
                Some(p) => (p.title.clone(), if p.artist.is_empty() { &*l.entry.title } else { &p.artist }.to_string()),
                None => (l.entry.title.to_string(), l.entry.artist.to_string()),
            };
            (title, artist, gone, total, kind, line)
        }
        None => (
            "Nothing playing".into(),
            "Pick a song in the library, or online".into(),
            0.0,
            0.0,
            String::new(),
            (String::new(), 0.0),
        ),
    };
    let mut has_words = loaded.is_some_and(|(_, l)| !l.lyrics.lines.is_empty());
    let mut pic = loaded.and_then(|(_, l)| l.big.as_ref().or(l.art.as_ref())).cloned();
    // Next pressed: the song gone on to shows at once, its small picture, no words or time until it is in.
    let pending = s.listen.pressed.song().map(|h| (h.title.clone(), h.artist.clone(), h.seconds, h.art.clone()));
    let (title, artist, gone, total, kind, line, reach) = match pending {
        Some((t, a, secs, url)) => {
            (has_words, pic) = (false, s.listen.online.art(&url));
            (t, a, 0.0, f64::from(secs), String::new(), String::new(), 0.0)
        }
        None => (title, artist, gone, total, kind, line, reach),
    };
    // Where no line is sung: a song went without its own source, and Instagram may have had it.
    let offer = if line.is_empty() && !has_words && live.is_some() { crate::hub::ask_instagram() } else { None };
    // Lying down the page has no row for the sung line, so the offer takes one from the cover.
    let (below, side) = if compact && offer.is_some() {
        (below + 26.0, (r.w - pad * 2.0).min(r.h - below - 26.0 - top - 6.0).max(0.0))
    } else {
        (below, side)
    };
    // A card afloat on the haze, drawn back a little while the song is paused.
    let hand = if sheet { handing(s, r) } else { 0.0 };
    let rest = s.listen.springs.from(key(K_ART, 0), 1.0, if on || live.is_none() { 1.0 } else { 0.94 }, SETTLE, 0.001);
    let card = Rect::new(r.x + (r.w - side) * 0.5, r.y + top + ((r.h - below - top - side) * 0.4).max(0.0), side, side);
    // Slid by a finger, the cover goes with it.
    let slid = s.listen.swipe;
    let art = glass::scaled(Rect { x: card.x + slid, ..card }, rest);
    let radius = (side * 0.07).min(26.0);
    // Where a video shows on the page, for the mark that gives it the whole screen.
    let mut filmed_at = None;
    if side >= 48.0 {
        // With the words open the cover shrinks away into the page, leaving them on the haze alone.
        let open = s.listen.springs.from(key(K_WORDS, 0), 0.0, if s.listen_words { 1.0 } else { 0.0 }, SNAP, 0.002);
        let shown = glass::scaled(art, 1.0 - open * 0.9);
        if open < 0.98 {
            if s.listen_video && s.videos.as_ref().is_some_and(|v| !v.layers(p).is_empty()) {
                // The video stands in for the cover, framed the same, fading in over it rather than after a gap.
                // Its shadow and rim go as the words' ground comes, so no frame of a box is left in it.
                // Both only when the frame around videos is turned on in the settings.
                let framed = s.settings.on(crate::settings::Opt::VideoRim);
                let rim = |n: f32| (n * (1.0 - open)) as u32;
                if framed {
                    p.glow(
                        shown.x + 8.0,
                        shown.y + 18.0,
                        shown.w - 16.0,
                        shown.h - 8.0,
                        radius,
                        36.0,
                        fade(BLACK, rim(128.0)),
                    );
                }
                cover_in_place(p, s, pic.as_ref(), shown, radius * (1.0 - open), &title);
                p.layer();
                if film(p, s, shown, radius * (1.0 - open)) {
                    filmed_at = Some(shown);
                    s.listen.film_from = (shown, radius * (1.0 - open));
                }
                if framed {
                    p.outlined(
                        shown.x,
                        shown.y,
                        shown.w,
                        shown.h,
                        radius * (1.0 - open),
                        0,
                        1.0,
                        fade(WHITE, rim(32.0)),
                    );
                }
            } else if s.listen_vis && live.is_some() {
                // The music's light lies on the page itself, about where the cover stood, as far as the page
                // goes on every side, so that no edge of it is seen however wide the page.
                let line = if s.listen_vis_bare { "" } else { line.as_str() };
                visual(p, s, (r, shown.y + shown.h * 0.5), live.unwrap_or(0), pal, (line, 1.0 - open));
                shade(p, r, shown.y + shown.h);
                // Its corner mark, double tap and spread give it the whole screen, as a video's do.
                filmed_at = Some(shown);
                s.listen.film_from = (shown, radius * (1.0 - open));
            } else {
                // At the foot of a pull down the cover travels into the floating player's, which takes over.
                // Carried only while the page hands them over: fully up, the floating player shows its own.
                s.listen.carried.0 = sheet && hand > 0.0;
                let (shown, radius) = (toward(shown, s.listen.mini_at.0, hand), radius + (12.0 - radius) * hand);
                // Its shadow and rim go as the words' ground comes, so no frame of a box is left in it.
                let rim = |n: f32| (n * (1.0 - open)) as u32;
                p.glow(
                    shown.x + 8.0,
                    shown.y + 18.0,
                    shown.w - 16.0,
                    shown.h - 8.0,
                    radius,
                    36.0,
                    fade(BLACK, rim(128.0)),
                );
                cover_in_place(p, s, pic.as_ref(), shown, radius * (1.0 - open), &title);
                p.outlined(shown.x, shown.y, shown.w, shown.h, radius * (1.0 - open), 0, 1.0, fade(WHITE, 0x20));
            }
        }
        p.layer();
        if open > 0.01
            && let Some(d) = live
        {
            let pane = Rect::new(r.x, r.y + top, r.w, card.y + card.h - r.y - top);
            // Shown together, the video or the pictures fill the words' ground: the video softened, dimmed and
            // running out into the page at its foot, so the words read over it with no box around them.
            let filmed = s.listen_video && under_words(p, s, pane, pal, open);
            if filmed && open > 0.5 {
                filmed_at = Some(pane);
                s.listen.film_from = (pane, 0.0);
            }
            if !filmed && s.listen_vis {
                visual(p, s, (r, pane.y + pane.h * 0.5), d, pal, ("", 0.0));
                p.rect(r.x, r.y, r.w, r.h, 0.0, fade(BLACK, (0x40 as f32 * open) as u32));
            }
            // The moving light is as busy a ground as a video: the words need their shadow over it too.
            sung(p, s, pane, d, pal, open, if filmed || s.listen_vis { 1.0 } else { 0.0 });
        }
    }
    // Open, a touch anywhere on the words folds them away; shut, the cover is touched.
    if sheet && live.is_some() {
        if s.listen_words {
            touch(s, Rect::new(r.x, r.y + top, r.w, card.y + card.h - r.y - top), Target::ListenWords);
        } else {
            touch(s, card, Target::ListenCover);
        }
    }
    // A small mark in the video's corner gives it the whole screen; the rest of it still opens the words.
    if let Some(f) = filmed_at {
        s.listen.film_spot = Some(f);
        let c = (f.x + f.w - 24.0, f.y + f.h - 24.0);
        p.rect(c.0 - 15.0, c.1 - 15.0, 30.0, 30.0, 15.0, fade(BLACK, 0x50));
        glass::film(p, Rect::new(c.0 - 15.0, c.1 - 15.0, 30.0, 30.0), 15.0, 0x10, 1.0);
        mark(p, Mark::Expand, c, 6.5, WHITE);
        touch(s, Rect::new(c.0 - 22.0, c.1 - 22.0, 44.0, 44.0), Target::ListenFilm);
    }
    if sheet {
        let y = r.y + 30.0;
        round(p, s, (r.x + pad + 20.0, y), 20.0, 0, key(K_PRESS, 10), Target::ListenClose);
        mark(p, Mark::Down, (r.x + pad + 20.0, y), 9.0, TEXT);
        centred(
            p,
            Rect::new(r.x + pad + 96.0, y - 10.0, r.w - 2.0 * (pad + 96.0), 20.0),
            Style::new(11.0, Weight::Bold, SOFT),
            "NOW PLAYING",
        );
        round(p, s, (r.x + r.w - pad - 20.0, y), 20.0, 0, key(K_PRESS, 11), Target::ListenQueue);
        mark(p, Mark::Queue, (r.x + r.w - pad - 20.0, y), 9.0, TEXT);
    }
    let (x, w) = (r.x + pad, r.w - pad * 2.0);
    // Everything under the cover hangs from the page's foot, so the cover takes what room is left.
    let under = card.y + card.h + if compact { 6.0 } else { 14.0 };
    // On a long page what room is left over is shared out above the names and below the last button.
    let mut y = under.max(r.y + r.h - below - (r.y + r.h - below - under).max(0.0) * 0.55);
    let big = if compact { 19.0 } else { 24.0 };
    // The title goes with the cover to where the floating player writes it.
    s.listen.carried.1 = sheet && hand > 0.0;
    let named = toward(Rect::new(x, y + big, w - 58.0, big), s.listen.mini_at.1, hand);
    p.text_in(named.x, named.y, named.w, Style::new(named.h, Weight::Bold, TEXT), &title);
    // Each of those the song credits is a name to touch, and opens their page.
    let by = Style::new(14.5, Weight::Semibold, mix(SOFT, TEXT, 0.35));
    let (mut ax, end) = (x, x + w - 58.0);
    for (k, name) in crate::library::credits(&artist).enumerate().take(6) {
        if k > 0 && ax < end {
            ax += p.text_in(ax, y + big + 23.0, end - ax, Style::new(14.5, Weight::Regular, SOFT), ", ");
        }
        if end - ax < 24.0 {
            break;
        }
        let wide = p.text_in(ax, y + big + 23.0, end - ax, by, name);
        if live.is_some() {
            touch(s, Rect::new(ax - 3.0, y + big + 4.0, wide + 6.0, 28.0), Target::ListenBy(k as u8));
        }
        ax += wide;
    }
    y += big + 34.0;
    if !compact {
        // The line being sung; a tap on it opens the words in full over the cover, and another folds them away.
        if !line.is_empty() {
            let k =
                1.0 - s.listen.springs.from(key(K_WORDS, 1), 0.0, if s.listen_words { 1.0 } else { 0.0 }, SNAP, 0.002);
            if k > 0.01 {
                // One row, so nothing under it moves: a long line slides with the singing, its ends fading out.
                let st = Style::new(14.0, Weight::Semibold, dim(pal.lit, k));
                let wide = p.text_width(st, &line);
                told_widest(p, s, live, st, w);
                p.text_through(x, y + 17.0, w, sugar_ui::slide(wide, w, wide * reach), 28.0, st, &line);
            }
        }
        if has_words {
            touch(s, Rect::new(x, y - 4.0, w, 30.0), Target::ListenWords);
        } else if let Some(offer) = offer {
            let st = Style::new(14.0, Weight::Semibold, pal.lit);
            p.text_in(x, y + 17.0, w, st, offer);
            touch(s, Rect::new(x, y - 4.0, w, 30.0), Target::InstagramSignIn);
        }
        y += 30.0;
    } else if let Some(offer) = offer {
        let st = Style::new(13.0, Weight::Semibold, pal.lit);
        p.text_in(x, y + 15.0, w, st, offer);
        touch(s, Rect::new(x, y - 2.0, w, 26.0), Target::InstagramSignIn);
        y += 26.0;
    }
    // Where the song is: a bar that thickens under a finger.
    let bar = Rect::new(x, y, w, 24.0);
    groove(p, s, bar, live, (gone, total), pal, 1.0);
    // Between the times: how songs pass into each other.
    let way = usize::from(s.settings.get(Opt::ListenMix)).min(crate::settings::LISTEN_MIXES.len() - 1);
    let mixes = way > 0;
    let label = crate::settings::LISTEN_MIXES[way];
    let st = Style::new(11.5, Weight::Semibold, if mixes { pal.lit } else { SOFT });
    let cw = p.text_width(st, label) + 40.0;
    let chip = Rect::new(x + (w - cw) * 0.5, bar.y + 22.0, cw, 26.0);
    if s.pressed(Target::Cycle(Opt::ListenMix)) {
        glass::film(p, chip, 13.0, 0x24, 1.0);
    }
    if way == usize::from(crate::settings::LISTEN_FLOW) {
        let t = flow_clock(s);
        mark(p, Mark::Wave, (chip.x + 15.0, chip.y + 13.0), 6.0, flow_hue(t, -1.0));
        flow_label(p, (chip.x + 28.0, chip.y + 17.0), st, label, t);
    } else {
        mark(p, Mark::Wave, (chip.x + 15.0, chip.y + 13.0), 6.0, st.colour);
        p.text(chip.x + 28.0, chip.y + 17.0, st, label);
    }
    touch(s, chip, Target::Cycle(Opt::ListenMix));
    if way == usize::from(crate::settings::LISTEN_FLOW) {
        // Compact, beside the chip in short; else under it in full.
        let (sx, sy) = if compact { (chip.x + chip.w + 6.0, chip.y + 17.0) } else { (x, chip.y + chip.h + 12.0) };
        flow_status(p, s, (sx, sy, x + w - sx), pal, compact);
    }
    // The transport, play large and white in the middle.
    let rad = if compact { 28.0 } else { 36.0 };
    let (cx, cy) = (x + w * 0.5, bar.y + if compact { 52.0 } else { 62.0 } + rad);
    transport(p, s, (cx, cy), rad, (w * 0.3).min(118.0), on, 1.0);
    // Under it, a pill of glass: the order songs come in, whether they come round again, a heart, and sleep.
    let ph = if compact { 44.0 } else { 52.0 };
    let pw = w.min(340.0);
    let pill = Rect::new(x + (w - pw) * 0.5, cy + rad + if compact { 12.0 } else { 22.0 }, pw, ph);
    glass::pane_with(p, pill, ph * 0.5, pal.glow, 1.0);
    let liked = s.listen_liked();
    let mut seg = vec![
        (Mark::Shuffle, s.listen.shuffle.is_some(), pal.lit, Target::ListenShuffle),
        (
            if s.listen.repeat == REPEAT_ONE { Mark::RepeatOne } else { Mark::Repeat },
            s.listen.repeat != REPEAT_OFF,
            pal.lit,
            Target::ListenRepeat,
        ),
        (if liked { Mark::HeartFull } else { Mark::Heart }, liked, HEART, Target::ListenLike),
        (Mark::Clock, s.listen.sleep.is_some(), pal.lit, Target::ListenSleep),
        (Mark::Visual, s.listen_vis, pal.lit, Target::ListenVis),
    ];
    if !sheet {
        seg.push((Mark::Queue, s.listen.queue, pal.lit, Target::ListenQueue));
    }
    seg.push((Mark::Related, s.listen.online.alike.open, pal.lit, Target::ListenAlike));
    let sw = pill.w / seg.len() as f32;
    for (n, (m, lit, colour, t)) in seg.into_iter().enumerate() {
        let b = Rect::new(pill.x + n as f32 * sw, pill.y, sw, pill.h);
        let c = (b.x + b.w * 0.5, b.y + b.h * 0.5);
        let mut size = press(s, key(K_PRESS, 20 + n as u32), t);
        if t == Target::ListenLike {
            // A heart given lands with a bounce.
            size *= s.listen.springs.from(key(K_HEART, 0), 1.0, if liked { 1.18 } else { 1.0 }, BOUNCE, 0.001);
        }
        if s.pressed(t) {
            glass::film(p, Rect::new(b.x + 4.0, b.y + 4.0, b.w - 8.0, b.h - 8.0), (b.h - 8.0) * 0.5, 0x20, 1.0);
        }
        mark(p, m, c, 9.5 * size, if lit { colour } else { SOFT });
        touch(s, b, t);
    }
    vis_pick(p, s, pal);
    if !compact {
        let left = s.listen.sleep.map(|(at, _)| at.saturating_duration_since(crate::clock::now()).as_secs());
        let note = match left {
            Some(secs) => format!("Stops in {} min", secs.div_ceil(60)),
            None => kind,
        };
        centred(p, Rect::new(x, pill.y + pill.h + 8.0, w, 18.0), Style::new(10.5, Weight::Semibold, FAINT), &note);
    }
    // On its side, a corner button gives the player the whole screen, and takes it back.
    if !sheet {
        let c = (r.x + r.w - 30.0, r.y + 30.0);
        let b = Rect::new(c.0 - 22.0, c.1 - 22.0, 44.0, 44.0);
        mark(p, if s.listen_full { Mark::Shrink } else { Mark::Expand }, c, 8.0, TEXT);
        touch(s, b, Target::ListenFull);
    }
    // A thumb's emoji fall down the whole screen over all of it, landing on the cover, the words and chips.
    if let Some(t) = s.listen.cheer.age() {
        let title = Rect::new(
            named.x,
            named.y - named.h * 0.8,
            p.text_width(Style::new(named.h, Weight::Bold, TEXT), &title).min(named.w),
            named.h,
        );
        let walls = [
            art,
            title,
            Rect::new(bar.x, bar.y + 10.0, bar.w, 4.0),
            chip,
            // Not back, play and next: the emoji fall past the transport, which is pressed while they fly.
            pill,
        ];
        s.listen.cheer.over(p, t, s.listen.bounds, &walls[usize::from(side < 48.0)..]);
    }
}

/// How long a picture that comes takes to fade in over the one it takes the place of.
const ARRIVING: f32 = 0.35;

/// How far a picture that came at `at` has faded in, eased; all the way with none coming.
fn arriving(at: Option<std::time::Instant>) -> f32 {
    let k = at.map_or(1.0, |t| (crate::clock::elapsed(t).as_secs_f32() / ARRIVING).min(1.0));
    k * k * (3.0 - 2.0 * k)
}

/// A picture drawn `k` of the way faded in.
fn faded(p: &mut Painter, a: &crate::state::Art, r: Rect, radius: f32, k: f32) {
    let tint = fade(WHITE, (k.clamp(0.0, 1.0) * 255.0) as u32);
    if !p.picture(a.key, r.x, r.y, r.w, r.h, radius, tint) {
        p.pictures.set(a.key, a.side, a.side, &a.rgba);
        p.picture(a.key, r.x, r.y, r.w, r.h, radius, tint);
    }
}

/// The song's cover in its place. A picture that comes fades in over the one shown; one that comes while another
/// is still fading in takes that one's turn, so pictures coming close together (the cover, then a larger one)
/// make one change.
fn cover_in_place(p: &mut Painter, s: &mut State, pic: Option<&crate::state::Art>, r: Rect, radius: f32, title: &str) {
    let slot = &mut s.listen.cover_slot;
    if slot.1.as_ref().map(|a| a.key) != pic.map(|a| a.key) {
        if arriving(slot.2) >= 1.0 {
            slot.0 = slot.1.take();
        }
        slot.1 = pic.cloned();
        slot.2 = Some(crate::clock::now());
    }
    let k = arriving(slot.2);
    if k < 1.0 {
        match &s.listen.cover_slot.0 {
            Some(a) => a.draw(p, r, radius),
            None => blank(p, r, radius, title),
        }
        s.listen.smooth = true;
    }
    match &s.listen.cover_slot.1 {
        Some(a) => faded(p, a, r, radius, k),
        None if k >= 1.0 => blank(p, r, radius, title),
        None => {}
    }
}

/// How a song's words are set, by its temper: a hard or fast one hits word by word in the middle of the page, a
/// calm one breathes them in, and the rest run from the left with a lift on each word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Mood {
    Calm,
    Flowing,
    Driven,
}

impl Mood {
    fn of((hard, soft, bpm, loud): (bool, bool, f32, f32)) -> Self {
        if hard || (!soft && bpm >= 124.0 && loud > 0.45) {
            Self::Driven
        } else if soft || bpm < 96.0 {
            Self::Calm
        } else {
            Self::Flowing
        }
    }

    /// The size of the line sung, its weight, and whether its rows are centred.
    fn set(self) -> (f32, Weight, bool) {
        match self {
            Self::Calm => (25.0, Weight::Semibold, true),
            Self::Flowing => (27.0, Weight::Bold, false),
            Self::Driven => (30.0, Weight::Bold, true),
        }
    }
}

/// A row of a line: its text, how wide it is at the size laid out, and each word's bytes in it and place along it.
#[derive(Debug)]
struct Row {
    text: String,
    wide: f32,
    words: Vec<(std::ops::Range<usize>, f32)>,
}

/// The song's words laid out: what for (the words, the width and the mood), and each line's rows with whether the
/// line comes back, as a chorus does.
#[derive(Debug)]
pub struct Words {
    of: u64,
    lines: Vec<(Vec<Row>, bool)>,
}

impl Words {
    fn lay(p: &Painter, lines: &[djsugar_engine::lyrics::Line], of: u64, style: Style, w: f32) -> Self {
        let space = p.text_width(style, " ");
        let mut seen = std::collections::HashMap::<String, u32>::new();
        for l in lines {
            *seen.entry(l.text.trim().to_lowercase()).or_default() += 1;
        }
        let lines = lines
            .iter()
            .map(|l| {
                let mut rows: Vec<Row> = Vec::new();
                for word in l.text.split_whitespace() {
                    let ww = p.text_width(style, word);
                    match rows.last_mut() {
                        Some(row) if row.wide + space + ww <= w => {
                            row.text.push(' ');
                            row.words.push((row.text.len()..row.text.len() + word.len(), row.wide + space));
                            row.text.push_str(word);
                            row.wide += space + ww;
                        }
                        _ => rows.push(Row { text: word.to_owned(), wide: ww, words: vec![(0..word.len(), 0.0)] }),
                    }
                }
                let again = !rows.is_empty() && seen.get(&l.text.trim().to_lowercase()).is_some_and(|&n| n > 1);
                (rows, again)
            })
            .collect();
        Self { of, lines }
    }

    /// How wide each row is laid, line by line: what the words' size and wrapping come to.
    #[cfg(test)]
    pub fn widths(&self) -> Vec<f32> {
        self.lines.iter().flat_map(|l| l.0.iter().map(|r| r.wide)).collect()
    }
}

/// How far the words stand in from the sides of the place they are given.
const WORDS_PAD: f32 = 28.0;

/// The words of the song on deck `d` in place of its cover, set by the song's [`Mood`]: the line sung large, each
/// word lighting as it is sung, the rest smaller and fainter the farther off. A line that comes back is larger and
/// takes the cover's colour. `shade` is the shadow they stand on: 1 over a moving picture, 0 on the page's haze.
fn sung(p: &mut Painter, s: &mut State, r: Rect, d: usize, pal: Palette, open: f32, shade: f32) {
    let Some(l) = s.decks[d].loaded.as_ref() else { return };
    let pad = WORDS_PAD;
    let w = r.w - pad * 2.0;
    if l.lyrics.lines.is_empty() || w < 80.0 {
        centred(p, r, Style::new(15.0, Weight::Semibold, dim(SOFT, open)), "No words for this song");
        return;
    }
    // The second that is heard, not the one the engine has played to: the words light with the voice.
    let gone = s.heard(d);
    let mood = Mood::of(temper(s, l));
    let (big, weight, middle) = mood.set();
    let big = big * (r.w / 400.0).clamp(0.8, 1.25);
    let small = big * 0.72;
    // A line that comes back is drawn this much larger, so rows are wrapped with room for it.
    const AGAIN: f32 = 1.08;
    let of = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // Which words they are is told by where they are kept and how much of them there is, not by reading
        // every one of them each frame.
        let letters: usize = l.lyrics.lines.iter().map(|ln| ln.text.len()).sum();
        (l.lyrics.lines.as_ptr() as usize, l.lyrics.lines.len(), letters, w.to_bits(), mood).hash(&mut h);
        h.finish()
    };
    if s.listen.words_laid.as_ref().is_none_or(|laid| laid.of != of) {
        s.listen.words_laid = Some(Words::lay(p, &l.lyrics.lines, of, Style::new(big, weight, WHITE), w / AGAIN));
    }
    // Lent out while drawn: drawing moves the player's springs.
    let Some(laid) = s.listen.words_laid.take() else { return };
    let lines = &l.lyrics.lines;
    // A line comes forward a moment before it is sung, as a reader's eye goes to it, so it has settled when
    // its first word lights; the words themselves keep exact time.
    const AHEAD: f64 = 0.16;
    let now = lines.iter().rposition(|ln| ln.start.is_some_and(|t| t <= gone + AHEAD));
    let timed = lines.iter().any(|ln| ln.start.is_some());
    let until = |i: usize| {
        let from = lines[i].start.unwrap_or(0.0);
        lines[i].end.or_else(|| lines.get(i + 1).and_then(|n| n.start)).unwrap_or(from + 4.0).max(from + 0.5)
    };
    let times: Vec<f64> = now.map_or_else(Vec::new, |i| {
        let (from, until) = (lines[i].start.unwrap_or(0.0), until(i));
        let count = laid.lines[i].0.iter().map(|row| row.words.len()).sum::<usize>().max(1);
        let mut times: Vec<f64> = (0..count)
            .map(|n| lines[i].words.get(n).map_or(from + (until - from) * n as f64 / count as f64, |w| w.start))
            .collect();
        times.push(until);
        times
    });
    // Each line's size, the line sung swelling in and the one before easing back, and where it then starts.
    let mut sizes = Vec::with_capacity(laid.lines.len());
    let mut y = 0.0;
    for (i, (rows, again)) in laid.lines.iter().enumerate() {
        let grow = match now {
            Some(n) if i.abs_diff(n) <= 2 => s
                .listen
                .springs
                .unit(key(K_WORDS, 10 + (i % 4000) as u32), if i == n { 1.0 } else { 0.0 }, SETTLE)
                .clamp(0.0, 1.0),
            _ => 0.0,
        };
        let size = (small + (big - small) * grow) * if *again { 1.0 + (AGAIN - 1.0) * grow } else { 1.0 };
        sizes.push((y, size, grow));
        // An empty line is a breath between verses.
        y += if rows.is_empty() { small * 0.9 } else { rows.len() as f32 * size * 1.24 + small * 0.62 };
    }
    let aim = now.map_or(-24.0, |i| sizes[i].0 - r.h * 0.36);
    // On whole pixels as it glides, or every line shimmers as its letters step between two.
    let at = super::motion::snap(s.listen.springs.px(key(K_WORDS, 2), aim, GLIDE), p.scale());
    let fade_in = 54.0;
    let lit = mix(WHITE, pal.lit, 0.4);
    for (i, (rows, again)) in laid.lines.iter().enumerate() {
        let (top, size, grow) = sizes[i];
        let mut row_y = r.y + top - at;
        if row_y > r.y + r.h || row_y + rows.len() as f32 * size * 1.24 < r.y {
            continue;
        }
        // Every line is sharp: those sung stand fainter than those to come, and the line sung alone is full.
        let rest = match now {
            Some(n) if i < n => 0.3,
            Some(_) => 0.5,
            None if timed => 0.5,
            None => 0.86,
        };
        // Over a picture the lines not sung keep enough light to be read against it.
        let rest = if shade > 0.0 { f32::max(rest, 0.42) } else { rest };
        let scale = size / big;
        let full = if *again { lit } else { WHITE };
        for (nth, row) in rows.iter().enumerate() {
            row_y += size * 1.24;
            if row_y < r.y + size || row_y > r.y + r.h - 6.0 {
                continue;
            }
            let edge = ((row_y - r.y - size) / fade_in).min((r.y + r.h - 6.0 - row_y) / fade_in).clamp(0.0, 1.0);
            let x = r.x + pad + if middle { (w - row.wide * scale) * 0.5 } else { 0.0 };
            if Some(i) != now {
                let a = open * edge * (rest + (1.0 - rest) * grow);
                if shade > 0.0 {
                    shadow(p, (x, row_y, w), Style::new(size, weight, BLACK), a * shade * 0.9, &row.text);
                }
                p.text_in(x, row_y, w, Style::new(size, weight, dim(full, a)), &row.text);
                continue;
            }
            let before: usize = rows[..nth].iter().map(|row| row.words.len()).sum();
            let count = (times.len() - 1).max(1);
            // How the line comes forward is its own, and the same each time it comes back: its words dip, hop,
            // sway aside or swell, each in its turn.
            let way = lines[i].text.bytes().fold(7u32, |h, b| h.wrapping_mul(31) ^ u32::from(b)) % 4;
            for (k, (bytes, along)) in row.words.iter().enumerate() {
                let (from, to) = (times[before + k], times[before + k + 1]);
                // As the line comes forward a ripple runs along it, each word dipping in its turn.
                let turn = (grow * 1.4 - 0.4 * (before + k) as f32 / count as f32).clamp(0.0, 1.0);
                let swing = (turn * std::f32::consts::PI).sin();
                let (sway, ripple, puff) = match way {
                    0 => (0.0, swing * size * 0.1, 0.0),
                    1 => (0.0, -swing * size * 0.12, 0.0),
                    2 => (swing * size * 0.22, 0.0, 0.0),
                    _ => (0.0, 0.0, swing * 0.08),
                };
                // A word held long swells while it is held; the line's last word lands hardest.
                let held = if to - from > 0.55 { ((gone - from) / (to - from)).clamp(0.0, 1.0) as f32 } else { 0.0 };
                let long = (held * std::f32::consts::PI).sin();
                let last = if before + k + 1 == count { 1.5 } else { 1.0 };
                let through = (((gone - from) / (to - from).max(0.08)) as f32).clamp(0.0, 1.0);
                // A word starts to light a frame or two before its time and is most of the way lit on it: a
                // light that only begins on the note is seen after it.
                let hit = (((gone + 0.045 - from) / 0.15) as f32).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - hit).powi(3);
                let swell = (hit * std::f32::consts::PI).sin();
                // A word sung stays a little raised, so the line shows how far the singing has come.
                let raised = ease * size * 0.035 - ripple;
                // Struck, a word leaps out large at once and falls back into place.
                let punch = hit.powf(0.35) * (1.0 - hit) * last;
                // Calm, a word fills as long as it is sung; else it lights at once, with a lift or a swell.
                let (light, lift, grown) = match mood {
                    Mood::Calm => (through, raised, 1.0 + (through * std::f32::consts::PI).sin() * 0.03 + long * 0.05),
                    Mood::Flowing => (ease, raised + swell * size * 0.08 * last, 1.0 + swell * 0.04 + long * 0.07),
                    Mood::Driven => (ease, raised, 1.0 + punch * 0.5 + long * 0.06),
                };
                // The word being sung is lit, most as it is hit; the light dies away once sung.
                let light = if gone >= to { 1.0 } else { light };
                let sung = (((gone - to) / 0.6) as f32).clamp(0.0, 1.0);
                let shine = light * (1.0 - sung) * (0.45 + 0.4 * swell.max(long));
                let colour = dim(mix(fade(full, 0x50), full, light), open * edge * grow.max(0.4));
                let word = &row.text[bytes.clone()];
                let grown = grown * (1.0 + puff);
                let st = Style::new(size * grown, weight, colour);
                let wide = p.text_width(Style::new(size, weight, colour), word);
                let wx = x + along * scale - wide * (grown - 1.0) * 0.5 + sway;
                if shade > 0.0 {
                    let a = open * edge * grow.max(0.4) * shade;
                    shadow(p, (wx, row_y - lift, f32::INFINITY), Style::new(size * grown, weight, BLACK), a, word);
                }
                // A thin close light about the word while it is sung, and nothing else laid over it.
                if shine > 0.02 {
                    let halo =
                        Style::new(size * grown, weight, dim(mix(full, pal.lit, 0.4), open * edge * shine * 0.45));
                    p.text_soft(wx, row_y - lift, f32::INFINITY, halo, word, size * 0.12);
                }
                // What is still to be sung waits out of focus, and sharpens as its turn comes; a word struck
                // hard is a blur for the instant it leaps.
                let unsung = (1.0 - light) * size * 0.03;
                let soft = (1.0 - grow) * haze_now(size) + unsung + punch * size * 0.05;
                let (base, a) = (row_y - lift, open * edge * grow.max(0.4));
                let part = (((gone + 0.045 - from) / (to - from + 0.045).max(0.08)) as f32).clamp(0.0, 1.0);
                if part > 0.0 && part < 1.0 && mood != Mood::Driven {
                    // The light runs through a word letter by letter as it is sung, each rising as it is reached.
                    let letters = word.chars().count().max(1) as f32;
                    let mut cut = 0;
                    for (n, ch) in word.chars().enumerate() {
                        let reach = (part * (letters + 1.0) - n as f32).clamp(0.0, 1.0);
                        let ink = dim(mix(fade(full, 0x50), full, reach), a);
                        let lx = wx + p.text_width(st, &word[..cut]);
                        let up = (reach * std::f32::consts::PI).sin() * size * 0.07;
                        cut += ch.len_utf8();
                        let one = &word[cut - ch.len_utf8()..cut];
                        p.text_soft(lx, base - up, f32::INFINITY, Style { colour: ink, ..st }, one, soft);
                    }
                } else {
                    p.text_soft(wx, base, f32::INFINITY, st, word, soft);
                }
                // Running songs draw a line of light under each word for as long as it is sung.
                if mood == Mood::Flowing && through > 0.0 && sung < 1.0 {
                    let line = dim(pal.lit, a * (1.0 - sung) * 0.8);
                    p.rect(wx, base + size * 0.2, wide * grown * through, (size * 0.07).max(1.5), size * 0.035, line);
                }
                // The last word of a line struck hard, or of one that comes back, throws sparks.
                if last > 1.0 && hit > 0.0 && hit < 1.0 && (mood == Mood::Driven || *again) {
                    let (cx, cy) = (wx + wide * grown * 0.5, base - size * 0.32);
                    let spark = dim(mix(WHITE, pal.lit, 0.5), a * (1.0 - hit).powi(2));
                    for n in 0..8 {
                        let ray = n as f32 * 0.785 + wide;
                        let far = wide * 0.5 + size * (0.2 + 0.9 * hit);
                        let (sx, sy) = (cx + ray.cos() * far, cy + ray.sin() * far * 0.6);
                        p.disc(sx, sy, (size * 0.06 * (1.0 - hit)).max(0.6), spark, fade(spark, 0));
                    }
                }
            }
        }
    }
    // A long wait for the next line is counted in by three dots that fill one after another.
    let next = now.map_or(0, |n| n + 1);
    let from = now.map_or(0.0, until);
    if let Some(to) = lines.get(next).and_then(|ln| ln.start)
        && to - from > 5.0
        && gone > from + 0.4
        && gone < to - 0.15
    {
        let part = ((gone - from - 0.4) / (to - from - 0.9)).clamp(0.0, 1.0) as f32;
        let leave = (((to - 0.15 - gone) / 0.3) as f32).clamp(0.0, 1.0);
        let y = r.y + sizes[next].0 - at - small * 0.1;
        if y > r.y + 12.0 && y < r.y + r.h - 12.0 {
            let x = if middle { r.x + r.w * 0.5 - 16.0 } else { r.x + pad + 5.0 };
            for n in 0..3 {
                let fill = (part * 3.0 - n as f32).clamp(0.0, 1.0);
                let ink = dim(WHITE, open * leave * (0.25 + 0.75 * fill));
                p.disc(x + n as f32 * 16.0, y, 3.5 + fill * 1.5, ink, ink);
            }
        }
    }
    s.listen.words_laid = Some(laid);
}

/// For a while after a song is swiped off Next up, a glass pill at the sheet's foot that puts it back.
fn undo(p: &mut Painter, s: &mut State, sheet: Rect, r: Rect, pal: Palette) {
    const SHOWN: f32 = 4.0;
    let Some((_, _, at)) = &s.listen.undo else { return };
    let age = crate::clock::elapsed(*at).as_secs_f32();
    if age > SHOWN {
        s.listen.undo = None;
        return;
    }
    let k = (age / 0.25).min(1.0).min((SHOWN - age) / 0.3);
    let pill = Rect::new(sheet.x + sheet.w * 0.5 - 70.0, r.y + r.h - 150.0 + (1.0 - k) * 24.0, 140.0, 44.0);
    p.layer();
    glass::film(p, pill, 22.0, 0x34, k);
    let st = Style::new(14.5, Weight::Semibold, dim(glass::mix(pal.lit, WHITE, 0.4), k));
    p.text_in(pill.x + 46.0, pill.y + 28.0, pill.w - 50.0, st, "Undo");
    mark(p, Mark::Prev, (pill.x + 28.0, pill.y + 22.0), 6.5, dim(TEXT, k));
    touch(s, pill, Target::ListenQueueUndo);
}

/// How far out of focus the line coming to be sung starts, set at `size`.
fn haze_now(size: f32) -> f32 {
    size * 0.045
}

/// What plays next, as a sheet drawn up over `r`, `k` of the way there: the song playing, then the songs lined
/// up after it; touched, a song plays now.
pub fn queue(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette, k: f32) {
    const ROW: f32 = crate::listen::QUEUE_ROW;
    const HEAD: f32 = 96.0;
    p.rect(r.x, r.y, r.w, r.h, 0.0, dim(fade(BLACK, 0x96), k));
    touch(s, r, Target::ListenQueue);
    let rise = r.h * 0.1;
    let drawn = s.listen.springs.px(key(K_ROW, 9000), s.listen.queue_pull, SNAP);
    // On a whole pixel, as the words on it are: between pixels its rows shook against their words as it came.
    let y = crate::listen::motion::snap(r.y + rise + (1.0 - k) * r.h + drawn, p.scale());
    let sheet = Rect::new(r.x, y, r.w, r.h - rise);
    s.listen.queue_tall = sheet.h;
    let ground = mix(mix(pal.deep, NIGHT, 0.72), BLACK, 0.1);
    let head = |p: &mut Painter| {
        p.rect(sheet.x, sheet.y, sheet.w, HEAD, 26.0, ground);
        p.rect(sheet.x, sheet.y + HEAD - 28.0, sheet.w, 28.0, 0.0, ground);
    };
    head(p);
    p.rect(sheet.x, sheet.y + HEAD, sheet.w, sheet.h - HEAD, 0.0, ground);
    let list = Rect::new(sheet.x, sheet.y + HEAD, sheet.w, sheet.h - HEAD);
    s.listen.areas[SCROLL_QUEUE] = list;
    touch(
        s,
        Rect::new(sheet.x, sheet.y, sheet.w, (r.y + r.h - sheet.y).max(0.0)),
        Target::ListenScroll(SCROLL_QUEUE as u8),
    );
    touch(s, Rect::new(sheet.x, sheet.y, sheet.w, HEAD), Target::ListenQueueGrip);
    let now = live.and_then(|d| s.listen_index(d));
    let next = s.listen_upcoming(40);
    let on = live.is_some() && s.sounding();
    // What plays now, the song lined up on the other deck, the songs asked for next in the order asked, then
    // the list's own and the station's.
    let mut lines: Vec<Line> = now.map(Line::Song).into_iter().collect();
    lines.extend(next.first().map(|&i| Line::Song(i)));
    let queued = lines.len();
    // The song lined up on the other deck is swiped off as any other until its mix begins.
    let free = queued - usize::from(next.first().is_some_and(|&i| s.listen_lined_deck().is_some_and(|l| l.1 == i)));
    lines.extend((0..s.listen.up_next.len()).map(|m| Line::Other(Target::ListenQueued(m as u16))));
    lines.extend(next.iter().skip(1).map(|&i| Line::Song(i)));
    // An opened list played: its next songs, read in place, which are tapped to play but not moved; the station
    // waits until the list is over.
    let lined = s.listen_lined_count(40);
    let shown = if s.listen.radio && lined == 0 && s.listen.online.line.is_none() { STATION_SHOWN } else { 0 };
    lines.extend((0..s.listen.station.len().min(shown)).map(|m| Line::Other(Target::ListenStation(m as u16))));
    lines.extend((0..lined).map(|m| Line::Other(Target::ListenLined(m as u16))));
    let at = s.listen.scroll[SCROLL_QUEUE].shown(p.scale());
    let clock = s.listen.springs.clock;
    s.listen.queued_top = list.y + 4.0 + queued as f32 * ROW - at;
    s.listen.queued_lines = queued;
    // A held song follows the finger; the others part where it would land.
    let movable = lines.len() - queued - lined;
    let held = s.listen.held.filter(|h| h.0 < movable);
    let slot = held.map(|(_, y)| s.listen.held_slot(y, movable));
    let mut lifted = None;
    for (n, line) in lines.iter().enumerate() {
        let mut shift = 0.0;
        if let (Some((from, _)), Some(to)) = (held, slot)
            && let Some(m) = n.checked_sub(queued)
        {
            if m == from {
                lifted = Some(n);
                continue;
            }
            shift = if from < m && m <= to {
                -ROW
            } else if to <= m && m < from {
                ROW
            } else {
                0.0
            };
        }
        let shift = s.listen.springs.px(key(K_ROW, 20_000 + n as u32), shift, SNAP);
        let y = list.y + 4.0 + n as f32 * ROW - at + shift;
        if y + ROW < list.y || y > r.y + r.h {
            continue;
        }
        let first = n == 0 && now.is_some();
        let t = match line {
            Line::Song(i) => Target::ListenSong(*i),
            Line::Other(t) => *t,
        };
        let size = if first { 1.0 } else { s.listen.springs.press(key(K_ROW, n as u32), s.pressed(t), 0.97, SNAP) };
        let row = glass::scaled(Rect::new(sheet.x + 10.0, y, sheet.w - 20.0, ROW - 4.0), size);
        // Swiped to the left, the row slides over what taking it off shows; let go short, it springs back.
        let swiped = s.listen.row_swipe.filter(|w| n >= free && w.what == t && w.across == Some(true));
        let dx = s.listen.springs.px(key(K_ROW, 30_000 + n as u32), swiped.map_or(0.0, |w| w.dx), SNAP);
        let dx = crate::listen::motion::snap(dx, p.scale());
        crate::listen::swiped_off(p, row, dx);
        // The finger keeps the row's own place: drawn off the sheet, the row must not let go of the swipe.
        let home = row;
        let row = Rect::new(row.x + dx, row.y, row.w, row.h);
        if first {
            glass::film(p, row, 14.0, 0x1c, 1.0);
        } else if dx < -0.5 {
            p.rect(row.x, row.y, row.w, row.h, 14.0, ground);
        }
        let art = Rect::new(row.x + 8.0, row.y + 6.0, row.h - 12.0, row.h - 12.0);
        let (title, by) = match line {
            Line::Song(i) => {
                cover(p, s, *i, art, 9.0);
                let Some(e) = s.entries.get(*i as usize) else { continue };
                (e.title.to_string(), if e.artist.is_empty() { &e.folder } else { &e.artist }.to_string())
            }
            Line::Other(t) => {
                let (title, by) = other_words(s, *t);
                blank(p, art, 9.0, &title);
                (title, by)
            }
        };
        let tx = row.x + row.h + 6.0;
        let tw = row.x + row.w - tx - if first { 44.0 } else { 12.0 };
        let weight = if first { Weight::Bold } else { Weight::Semibold };
        p.text_in(tx, row.y + 23.0, tw, Style::new(14.5, weight, TEXT), &title);
        p.text_in(tx, row.y + 41.0, tw, Style::new(12.0, Weight::Regular, SOFT), &by);
        // Picked by the line or Flow rather than asked for by hand: a faint dot, which Flow fills around.
        if !first && !matches!(t, Target::ListenQueued(_)) {
            p.disc(row.x + row.w - 14.0, row.y + row.h * 0.5, 2.5, fade(WHITE, 0x38), fade(WHITE, 0x38));
        }
        if first {
            glass::bars(p, (row.x + row.w - 24.0, row.y + row.h * 0.5), clock, on, pal.lit);
        } else if y + ROW * 0.5 > list.y && y + ROW < r.y + r.h - 84.0 {
            touch(s, home, t);
        }
    }
    // A row swiped off slides on out of the sheet, fading as it goes.
    if let Some((title, by, y, dx)) = s.listen.leaving.clone() {
        let gone = s.listen.springs.from(key(K_ROW, 40_000), dx, -sheet.w, SNAP, 0.3);
        let k = 1.0 - (gone / -sheet.w).clamp(0.0, 1.0);
        if k <= 0.02 {
            s.listen.leaving = None;
        } else {
            let row = Rect::new(sheet.x + 10.0 + gone, y, sheet.w - 20.0, ROW - 4.0);
            p.rect(row.x, row.y, row.w, row.h, 14.0, dim(mix(ground, WHITE, 0.05), k));
            let art = Rect::new(row.x + 8.0, row.y + 6.0, row.h - 12.0, row.h - 12.0);
            blank(p, art, 9.0, &title);
            let tx = row.x + row.h + 6.0;
            let tw = row.x + row.w - tx - 12.0;
            p.text_in(tx, row.y + 23.0, tw, Style::new(14.5, Weight::Semibold, dim(TEXT, k)), &title);
            p.text_in(tx, row.y + 41.0, tw, Style::new(12.0, Weight::Regular, dim(SOFT, k)), &by);
        }
    }
    if let (Some(n), Some((_, fy))) = (lifted, held) {
        // Lifted over the rest, a little larger, as a card picked up.
        p.layer();
        let row = glass::scaled(Rect::new(sheet.x + 10.0, fy - ROW * 0.5, sheet.w - 20.0, ROW - 4.0), 1.04);
        p.rect(row.x, row.y, row.w, row.h, 14.0, mix(ground, WHITE, 0.08));
        glass::film(p, row, 14.0, 0x30, 1.0);
        let art = Rect::new(row.x + 8.0, row.y + 6.0, row.h - 12.0, row.h - 12.0);
        let (title, by) = match &lines[n] {
            Line::Song(i) => {
                cover(p, s, *i, art, 9.0);
                s.entries.get(*i as usize).map_or_else(Default::default, |e| {
                    (e.title.to_string(), if e.artist.is_empty() { &e.folder } else { &e.artist }.to_string())
                })
            }
            Line::Other(t) => {
                let (title, by) = other_words(s, *t);
                blank(p, art, 9.0, &title);
                (title, by)
            }
        };
        let (title, by) = (&title, &by);
        let tx = row.x + row.h + 6.0;
        let tw = row.x + row.w - tx - 12.0;
        p.text_in(tx, row.y + 23.0, tw, Style::new(14.5, Weight::Semibold, TEXT), title);
        p.text_in(tx, row.y + 41.0, tw, Style::new(12.0, Weight::Regular, SOFT), by);
    }
    undo(p, s, sheet, r, pal);
    let total = lines.len();
    s.listen.scroll[SCROLL_QUEUE].max = (total as f32 * ROW + 96.0 - list.h).max(0.0);
    // The head over the rows that go under it.
    p.layer();
    head(p);
    p.rect(sheet.x + (sheet.w - 38.0) * 0.5, sheet.y + 9.0, 38.0, 4.0, 2.0, fade(WHITE, 0x40));
    p.text(sheet.x + 20.0, sheet.y + 54.0, Style::new(25.0, Weight::Bold, TEXT), "Next up");
    let lined = match lines.len().saturating_sub(usize::from(now.is_some())) {
        0 => "Nothing lined up.".to_string(),
        1 => "1 track lined up.".to_string(),
        n if n >= 40 => "Plenty lined up.".to_string(),
        n => format!("{n} tracks lined up."),
    };
    p.text(sheet.x + 20.0, sheet.y + 76.0, Style::new(12.5, Weight::Regular, SOFT), &lined);
    let from = if s.auto.is_some_and(|a| a.listed) {
        "Automix"
    } else if s.listen.online.line.is_some() {
        "List"
    } else if shown > 0 && !s.listen.station.is_empty() {
        "Radio"
    } else {
        "Library"
    };
    let st = Style::new(12.0, Weight::Semibold, TEXT);
    let cw = p.text_width(st, from) + 44.0;
    let chip = Rect::new(sheet.x + sheet.w - cw - 18.0, sheet.y + 36.0, cw, 30.0);
    glass::film(p, chip, 15.0, 0x1c, 1.0);
    mark(p, Mark::Queue, (chip.x + 18.0, chip.y + 15.0), 6.5, SOFT);
    p.text(chip.x + 32.0, chip.y + 19.5, st, from);
    // Floating at the foot: the order, coming round again, sleep; and the way back.
    let (cap, ch) = (156.0, 52.0);
    let cy = crate::listen::motion::snap(r.y + r.h - 20.0 - ch + (1.0 - k) * r.h, p.scale());
    let x0 = sheet.x + (sheet.w - cap - 10.0 - ch) * 0.5;
    p.gradient(sheet.x, cy - 30.0, sheet.w, r.y + r.h - cy + 30.0, 0.0, fade(ground, 0), ground, 0.0, 0);
    glass::pane(p, Rect::new(x0, cy, cap, ch), ch * 0.5, pal.glow, 1.0);
    let buttons = [
        (Mark::Shuffle, s.listen.shuffle.is_some(), Target::ListenShuffle),
        (
            if s.listen.repeat == REPEAT_ONE { Mark::RepeatOne } else { Mark::Repeat },
            s.listen.repeat != REPEAT_OFF,
            Target::ListenRepeat,
        ),
        (Mark::Clock, s.listen.sleep.is_some(), Target::ListenSleep),
    ];
    for (n, (m, lit, t)) in buttons.into_iter().enumerate() {
        let c = (x0 + 30.0 + n as f32 * 48.0, cy + ch * 0.5);
        let size = round(p, s, c, 21.0, if lit { 0x2c } else { 0 }, key(K_PRESS, 30 + n as u32), t);
        mark(p, m, c, 9.0 * size, if lit { pal.lit } else { SOFT });
    }
    let close = Rect::new(x0 + cap + 10.0, cy, ch, ch);
    glass::pane_with(p, close, ch * 0.5, pal.glow, 1.0);
    let c = (close.x + ch * 0.5, close.y + ch * 0.5);
    let size = round(p, s, c, 22.0, 0, key(K_PRESS, 34), Target::ListenQueue);
    mark(p, Mark::Close, c, 8.5 * size, TEXT);
}

/// A number fixed for this run of the app, so each run draws the same song afresh.
fn run_seed() -> u32 {
    static SEED: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *SEED.get_or_init(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.subsec_nanos() | 1)
    })
}

/// Xorshift step to a fraction of one.
fn roll(x: &mut u32) -> f32 {
    *x ^= *x << 13;
    *x ^= *x >> 17;
    *x ^= *x << 5;
    (*x >> 8) as f32 / (1u32 << 24) as f32
}

/// The pictures the GPU can draw: a tunnel, smoke, a kaleidoscope, curtains of light, rays, a field of cells,
/// northern lights, sand on a sung plate, a flight into lights, and lamps over a stage.
const TUNNEL: u32 = 0;
const SMOKE: u32 = 1;
const KALEIDO: u32 = 2;
const CURTAINS: u32 = 3;
const RAYS: u32 = 4;
const AURORA: u32 = 6;
const PLATE: u32 = 7;
const FLIGHT: u32 = 8;
const LAMPS: u32 = 9;
const GALAXY: u32 = 10;
const RIBBONS: u32 = 12;
const PRISM: u32 = 13;
/// And the ones with depth: a road to a striped sun, a world turning, bars in a ring, oil on water, ridges.
const ROAD: u32 = 14;
const WORLD: u32 = 15;
const RING: u32 = 16;
const OIL: u32 = 17;
const RIDGES: u32 = 18;

/// Whether a song's genre is a hard one or a soft one, its pace, and how loud it is throughout.
pub type Temper = (bool, bool, f32, f32);

/// A song's [`Temper`].
fn temper(s: &State, l: &crate::state::Loaded) -> Temper {
    // The genre and the style the song itself is filed under, not a guess from its artist's name.
    let key = crate::state::key_of(&l.entry);
    // Taken once a song, as first seen: its beats come seconds later, and words that then grew or moved to the
    // middle would jump.
    let of = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        h.finish()
    };
    if let Some(t) = s.listen.tempers.borrow().iter().find(|t| t.0 == of) {
        return t.1;
    }
    let own: Vec<String> =
        s.genres.iter().filter(|(_, keys)| keys.iter().any(|k| *k == key)).map(|(g, _)| g.to_lowercase()).collect();
    let has = |gs: &[&str]| gs.iter().any(|g| own.iter().any(|o| o.contains(g)));
    let hard = has(&["trap", "drill", "rap", "hip", "techno", "house", "edm", "dance", "dnb", "bass", "rock", "metal"]);
    let soft = has(&[
        "ballad",
        "laiko",
        "acoustic",
        "chill",
        "lofi",
        "jazz",
        "rnb",
        "soul",
        "classical",
        "entechno",
        "ambient",
    ]);
    let loud = l.detail.iter().step_by(16).map(|b| u32::from(b[1])).sum::<u32>() as f32
        / (l.detail.len() / 16).max(1) as f32
        / 255.0;
    let t = (hard, soft, l.grid.map_or(110.0, |g| g.bpm as f32), loud);
    let mut kept = s.listen.tempers.borrow_mut();
    kept.push((of, t));
    if kept.len() > 4 {
        kept.remove(0);
    }
    t
}

/// What the bubbles behind the pages take from the song on deck `d`: how much bass there is now, how near the
/// last beat is, and the colour they lean to, warm for a hard song and cool for a soft one.
pub(super) fn stir(s: &State, d: usize, pal: Palette) -> (f32, f32, u32) {
    let Some(l) = s.decks[d].loaded.as_ref() else { return (0.0, 0.0, pal.lit) };
    let pos = s.telemetry.decks[d].position.max(0.0);
    let bass = l.detail.get(pos as usize / crate::state::DETAIL_FRAMES).map_or(0.0, |b| f32::from(b[1]) / 255.0);
    let beat = l.grid.map_or(bass, |g| {
        let len = g.beat_frames(l.rate);
        (1.0 - ((pos - g.first_beat) / len).rem_euclid(1.0) as f32).powi(4)
    });
    let (hard, soft, ..) = temper(s, l);
    let tint = match (hard, soft) {
        (true, _) => mix(pal.lit, rgb(0xff5a3c), 0.24),
        (_, true) => mix(pal.lit, rgb(0x6aa8ff), 0.24),
        _ => pal.lit,
    };
    (bass, beat, tint)
}

/// How a song is drawn this run: its temper picks pictures that suit, the run and the song pick among them, and
/// the same dice give the finish, the variation, the speed and the colours' order.
fn look_for(s: &State, l: &crate::state::Loaded, part: u32) -> ((u32, u32), f32, f32, [u8; 3]) {
    let (hard, soft, bpm, loud) = temper(s, l);
    let mut x =
        l.entry.title.bytes().chain(l.entry.artist.bytes()).fold(run_seed(), |h, b| h.wrapping_mul(31) ^ u32::from(b))
            ^ part.wrapping_mul(0x9e37_79b9)
            | 1;
    for _ in 0..3 {
        roll(&mut x);
    }
    let family: &[u32] = if hard || (!soft && bpm >= 124.0 && loud > 0.45) {
        &[ROAD, RING, RIDGES, WORLD, ROAD, RING, TUNNEL, RAYS, KALEIDO, FLIGHT, LAMPS, RIBBONS, PRISM, GALAXY]
    } else if soft || bpm < 96.0 {
        &[OIL, WORLD, RIDGES, OIL, SMOKE, CURTAINS, AURORA, GALAXY]
    } else {
        &[ROAD, RING, OIL, RIDGES, RING, OIL, SMOKE, KALEIDO, RAYS, TUNNEL, AURORA, PLATE, FLIGHT, GALAXY, PRISM]
    };
    let look = family[(roll(&mut x) * family.len() as f32) as usize % family.len()];
    // Calm songs are finished plainly or with a slow swirl; hard ones may ripple, scan or grain.
    let posts: &[u32] = if soft { &[0, 0, 3, 1] } else { &[0, 1, 2, 3, 4, 5] };
    let post = posts[(roll(&mut x) * posts.len() as f32) as usize % posts.len()];
    let seed = roll(&mut x);
    let speed = (0.6 + roll(&mut x) * 0.8) * (bpm / 120.0).clamp(0.6, 1.6) * if soft { 0.6 } else { 1.0 };
    let order = match (roll(&mut x) * 3.0) as u8 {
        0 => [0, 1, 2],
        1 => [1, 2, 0],
        _ => [2, 0, 1],
    };
    ((look, post), seed, speed, order)
}

/// A shade deepening down the page from `y`, for the player's marks to be read over the pictures.
fn shade(p: &mut Painter, r: Rect, y: f32) {
    p.gradient(r.x, y, r.w, r.y + r.h - y, 0.0, fade(BLACK, 0), fade(BLACK, 0x58), 0.0, 0);
}

/// The visualizer's two ways, risen out of its button while it is held: with the line sung over it or bare. A
/// finger slid onto one and lifted, or a tap, chooses it; a tap off them folds them away. They take no room
/// of their own, floating over what is there.
fn vis_pick(p: &mut Painter, s: &mut State, pal: Palette) {
    let open = s.listen.springs.unit(key(K_PRESS, 90), if s.listen.vis_pick.is_some() { 1.0 } else { 0.0 }, SNAP);
    if open < 0.01 {
        return;
    }
    let Some(at) = s.listen.vis_pick.or(s.listen.vis_was) else { return };
    s.listen.vis_was = Some(at);
    p.layer();
    if s.listen.vis_pick.is_some() {
        let b = s.listen.bounds;
        crate::sugar::hit(s, b, Target::ListenVisOff);
    }
    // The finger, if still down on the button, lights the way under it.
    let finger = s.finger_on(Target::ListenVis);
    let ways = [("With lyrics", 0u8), ("Visualizer only", 1), ("Music video", 2)];
    let ways = &ways[..if crate::video::possible() { 3 } else { 2 }];
    let (w, h) = (176.0, 44.0);
    let b = s.listen.bounds;
    let x = (at.0 - w * 0.5).clamp(b.x + 10.0, b.x + b.w - 10.0 - w);
    for (n, &(words, mode)) in ways.iter().enumerate() {
        // Each rises from the button in turn, the nearer first.
        let k = ((open - n as f32 * 0.15) / (1.0 - 0.15 * (ways.len() - 1) as f32)).clamp(0.0, 1.0);
        let y = at.1 - 10.0 - (n as f32 + 1.0) * (h + 8.0) * k;
        let r = Rect::new(x, y, w, h);
        let under = finger.is_some_and(|(fx, fy)| r.hit(fx, fy));
        let chosen = s.listen_vis
            && match mode {
                2 => s.listen_video,
                m => !s.listen_video && s.listen_vis_bare == (m == 1),
            };
        glass::pane(p, r, h * 0.5, pal.glow, k);
        p.rect(r.x, r.y, r.w, r.h, h * 0.5, dim(fade(BLACK, if under { 0x50 } else { 0x88 }), k));
        glass::film(p, r, h * 0.5, if under || s.pressed(Target::ListenVisMode(mode)) { 0x30 } else { 0x14 }, k);
        let c = dim(if chosen { pal.lit } else { TEXT }, k);
        if chosen {
            mark(p, Mark::Check, (r.x + 22.0, r.y + h * 0.5), 7.0, c);
        }
        p.text_in(r.x + 40.0, r.y + h * 0.5 + 5.0, w - 50.0, Style::new(14.0, Weight::Semibold, c), words);
        if s.listen.vis_pick.is_some() {
            crate::sugar::hit(s, r, Target::ListenVisMode(mode));
        }
    }
    if s.listen.vis_pick.is_none() && open < 0.05 {
        s.listen.vis_was = None;
    }
}

/// The full-screen video's two ways of showing the words, dropped out of its mic while it is held: the lines
/// being sung at the foot, or the words in full. A finger slid onto one and lifted, or a tap, chooses it; a tap
/// off them folds them away.
fn words_pick(p: &mut Painter, s: &mut State, pal: Palette) {
    let open = s.listen.springs.unit(key(K_PRESS, 91), if s.listen.words_pick.is_some() { 1.0 } else { 0.0 }, SNAP);
    if open < 0.01 {
        s.listen.words_was = None;
        return;
    }
    let Some(at) = s.listen.words_pick.or(s.listen.words_was) else { return };
    s.listen.words_was = Some(at);
    p.layer();
    let b = s.listen.bounds;
    if s.listen.words_pick.is_some() {
        crate::sugar::hit(s, b, Target::ListenWordsOff);
    }
    let finger = s.finger_on(Target::ListenWords);
    let ways = [("Lyrics", 1u8), ("Full lyrics", 2)];
    let (w, h) = (176.0, 44.0);
    let x = (at.0 - w * 0.5).clamp(b.x + 10.0, b.x + b.w - 10.0 - w);
    for (n, &(words, mode)) in ways.iter().enumerate() {
        // Each drops from the mic in turn, the nearer first.
        let k = ((open - n as f32 * 0.15) / (1.0 - 0.15 * (ways.len() - 1) as f32)).clamp(0.0, 1.0);
        let y = at.1 + 10.0 + n as f32 * (h + 8.0) * k;
        let r = Rect::new(x, y, w, h);
        let under = finger.is_some_and(|(fx, fy)| r.hit(fx, fy));
        let chosen = if mode == 2 { s.listen_words } else { s.film_lines };
        glass::pane(p, r, h * 0.5, pal.glow, k);
        p.rect(r.x, r.y, r.w, r.h, h * 0.5, dim(fade(BLACK, if under { 0x50 } else { 0x88 }), k));
        glass::film(p, r, h * 0.5, if under || s.pressed(Target::ListenWordsMode(mode)) { 0x30 } else { 0x14 }, k);
        let c = dim(if chosen { pal.lit } else { TEXT }, k);
        if chosen {
            mark(p, Mark::Check, (r.x + 22.0, r.y + h * 0.5), 7.0, c);
        }
        p.text_in(r.x + 40.0, r.y + h * 0.5 + 5.0, w - 50.0, Style::new(14.0, Weight::Semibold, c), words);
        if s.listen.words_pick.is_some() {
            crate::sugar::hit(s, r, Target::ListenWordsMode(mode));
        }
    }
}

/// The music drawn in place of the cover by the GPU, in this run's look for the song, tinted from its cover, the
/// line sung across it. Its levels are the bands found when the song was loaded, eased over a few moments, so
/// nothing is listened to while it draws, and the whole picture is one shape.
fn visual(p: &mut Painter, s: &State, (r, cy): (Rect, f32), d: usize, pal: Palette, (line, cover): (&str, f32)) {
    let middle = (cy - r.y) / r.h.max(1.0);
    let Some(l) = s.decks[d].loaded.as_ref() else { return };
    let pos = s.telemetry.decks[d].position.max(0.0);
    let secs = (pos / f64::from(l.rate.max(1))) as f32;
    // Every sixty-four beats the song gets another picture, the one before giving way to it over four.
    let (part, into) = l.grid.map_or((secs / 32.0, 2.0 / 32.0), |g| {
        (((pos - g.first_beat) / g.beat_frames(l.rate) / 64.0).max(0.0) as f32, 4.0 / 64.0)
    });
    let come = (part.fract() / into).clamp(0.0, 1.0);
    let come = come * come * (3.0 - 2.0 * come);
    let part = part as u32;
    let (look, seed, speed, order) = look_for(s, l, part);
    let at = (pos as usize) / crate::state::DETAIL_FRAMES;
    let mut lv = [0.0f32; 3];
    for k in 0..4 {
        if let Some(b) = l.detail.get(at.saturating_sub(k)) {
            for (v, x) in lv.iter_mut().zip([b[1], b[2], b[3]]) {
                *v += f32::from(x) / 255.0 * [0.4, 0.3, 0.2, 0.1][k];
            }
        }
    }
    let beat = l.grid.map_or(lv[0], |g| {
        let len = g.beat_frames(l.rate);
        (1.0 - ((pos - g.first_beat) / len).rem_euclid(1.0) as f32).powi(4)
    });
    // The beat is felt, not jumped to: the pictures only lean on it.
    let beat = beat * 0.45;
    // The bass back after a second or two without it is the song's drop: the picture is struck by it whole.
    let per = l.rate as usize / crate::state::DETAIL_FRAMES;
    let before = l.detail.get(at.saturating_sub(per * 2)..at.saturating_sub(per / 2)).unwrap_or(&[]);
    let quiet = before.iter().map(|b| f32::from(b[1]) / 255.0).sum::<f32>() / before.len().max(1) as f32;
    let beat = beat.max(((lv[0] - quiet * 1.8 - 0.25) * 2.5).clamp(0.0, 0.8));
    let hues = [pal.lit, pal.glow, mix(pal.glow, WHITE, 0.45)];
    let colours = order.map(|i| hues[usize::from(i)]);
    // No box about it: it runs to the screen's edges, and thins away only toward pages lying beside it.
    let beside = s.listen.bounds.x + s.listen.bounds.w - (r.x + r.w);
    let thin = beside.clamp(0.0, r.w * 0.3);
    let levels = [lv[0], lv[1], lv[2], beat];
    if come < 1.0 && part > 0 {
        let (look, seed, speed, order) = look_for(s, l, part - 1);
        let colours = order.map(|i| hues[usize::from(i)]);
        p.scene((r.x, r.y, r.w, r.h), thin, look, seed, secs * speed, levels, colours, middle);
    }
    let colours = [fade(colours[0], (come * 255.0) as u32), colours[1], colours[2]];
    p.scene((r.x, r.y, r.w, r.h), thin, look, seed, secs * speed, levels, colours, middle);
    // The cover floats in the middle of the pictures that have one.
    let held = look.0 == RING || (matches!(look.0, TUNNEL | RAYS | FLIGHT | GALAXY) && seed > 0.35);
    if cover > 0.5 && held {
        let side = r.w.min(r.h) * (0.16 + lv[0] * 0.03 + beat * 0.015);
        let core = Rect::new(r.x + r.w * 0.5 - side, cy - side, side * 2.0, side * 2.0);
        if let Some(art) = l.big.as_ref().or(l.art.as_ref()) {
            p.glow(core.x, core.y, core.w, core.h, side, side * 0.5, fade(BLACK, 0x90));
            art.draw(p, core, side);
        }
    }
    if !line.is_empty() {
        let size = (r.w.min(r.h) * 0.06).clamp(14.0, 26.0);
        // A long line breaks at a word into two rows near one width, then is set smaller so all of it is read.
        let room = r.w - 32.0;
        let rows = sugar_ui::balanced(line, room, 2, |t| p.text_width(Style::new(size, Weight::Bold, WHITE), t));
        let widest =
            rows.iter().map(|b| p.text_width(Style::new(size, Weight::Bold, WHITE), &line[b])).fold(0.0, f32::max);
        let size = size * (room / widest.max(1.0)).min(1.0);
        let st = Style::new(size, Weight::Bold, fade(WHITE, 0xf0));
        let lead = size * 1.3;
        let foot = cy + r.w.min(r.h) * 0.36 - lead * (rows.len().max(1) - 1) as f32 * 0.5;
        for (i, b) in rows.iter().enumerate() {
            let y = foot + lead * i as f32;
            let w = p.text_width(st, &line[b.clone()]);
            p.glow(r.x + r.w * 0.5 - w * 0.5 - 10.0, y - 26.0, w + 20.0, 36.0, 18.0, 16.0, fade(BLACK, 0x70));
            p.text(r.x + r.w * 0.5 - w * 0.5, y, st, &line[b]);
        }
    }
}

/// Where the song is along `bar`, `(gone, total)` seconds: a groove of glass the song's light fills, a knob that
/// swells under a finger, and the times beneath; `a` is how much of it shows.
fn groove(
    p: &mut Painter,
    s: &mut State,
    bar: Rect,
    live: Option<usize>,
    (gone, total): (f64, f64),
    pal: Palette,
    a: f32,
) {
    let held = live.is_some_and(|d| s.pressed(Target::Overview(d)));
    let thick = s.listen.springs.from(key(K_BAR, 0), 4.0, if held { 10.0 } else { 4.0 }, SNAP, 0.05);
    let by = bar.y + 12.0 - thick * 0.5;
    glass::film(p, Rect::new(bar.x, by - 1.0, bar.w, thick + 2.0), thick * 0.5 + 1.0, 0x1c, a);
    if total > 0.0 {
        let k = (gone / total) as f32;
        p.rect(bar.x, by, (bar.w * k).max(thick), thick, thick * 0.5, dim(WHITE, a));
        let (kx, ky) = (bar.x + bar.w * k, bar.y + 12.0);
        let knob = thick * 0.9 + 2.0;
        let lit = dim(fade(pal.lit, if held { 0x90 } else { 0x40 }), a);
        p.glow(kx - knob, ky - knob, knob * 2.0, knob * 2.0, knob, knob * 1.6, lit);
        p.disc(kx, ky, knob, dim(WHITE, a), dim(WHITE, a));
        if let Some(d) = live
            && a > 0.5
        {
            touch(s, bar, Target::Overview(d));
        }
    }
    let times = Style::new(11.5, Weight::Semibold, dim(SOFT, a));
    p.text(bar.x, bar.y + 39.0, times, &mmss(gone as f32));
    let end = mmss(total as f32);
    p.text(bar.x + bar.w - p.text_width(times, &end), bar.y + 39.0, times, &end);
}

/// Play or pause, large and white about `(cx, cy)`, with the songs before and after `reach` to each side; the
/// marks stand bare, glass under one only while a finger is on it. `a` is how much of it shows.
fn transport(p: &mut Painter, s: &mut State, (cx, cy): (f32, f32), rad: f32, reach: f32, on: bool, a: f32) {
    let size = press(s, key(K_PRESS, 13), Target::ListenToggle);
    if s.pressed(Target::ListenToggle) {
        glass::button(p, (cx, cy), rad * size, WHITE, 0x1c);
    }
    let (m, lean) = if on { (Mark::Pause, 0.0) } else { (Mark::Play, rad * 0.08) };
    mark(p, m, (cx + lean, cy), rad * 0.52 * size, dim(WHITE, a));
    if a > 0.5 {
        touch(s, Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), Target::ListenToggle);
    }
    for (dir, m, t, n) in [(-1.0, Mark::Prev, Target::ListenPrev, 14), (1.0, Mark::Next, Target::ListenNext, 15)] {
        let c = (cx + dir * reach, cy);
        let size = if a > 0.5 { round(p, s, c, 27.0, 0, key(K_PRESS, n), t) } else { 1.0 };
        mark(p, m, c, 15.0 * size, dim(WHITE, a));
    }
}

/// Shapes of picture and window closer than this share are filled, cut a little as a cover is; farther apart,
/// the whole picture is shown on a ground of itself.
const CLOSE: f32 = 1.25;

/// Where a `frame`-sized picture stands in full screen over `win`, and whether the ground shows around it.
pub fn fitted((fw, fh): (f32, f32), win: Rect) -> (Rect, bool) {
    let (a, b) = (fw / fh.max(1.0), win.w / win.h.max(1.0));
    // A square picture (a cover or a still standing in while the video comes) fills a lying window as the
    // video will: on its ground it showed as a box between broad dark bands.
    let square = (a - 1.0).abs() < 0.05 && b > 1.0;
    if fw < 2.0 || fh < 2.0 || square || (a / b).max(b / a) <= CLOSE {
        return (win, false);
    }
    let k = (win.w / fw).min(win.h / fh);
    let (w, h) = (fw * k, fh * k);
    (Rect::new(win.x + (win.w - w) * 0.5, win.y + (win.h - h) * 0.5, w, h), true)
}

/// The videos are asked for while none shows, from the tap on.
pub fn ask_videos(s: &mut State) {
    let songs = s.video_songs();
    if let Some(v) = s.videos.as_mut() {
        v.ahead(&songs);
    }
}

/// The videos move on, before the page or full screen asks what they show.
pub fn step_videos(p: &mut Painter, s: &mut State) {
    let songs = s.video_songs();
    if let Some(mut v) = s.videos.take() {
        v.step(p, &songs, |k| s.video_clock(k), |k| s.video_onsets(k));
        let layers = v.layers(p);
        let share = (layers.len() == 2).then(|| layers[1].1);
        let hold = s.video_step_look(share, v.mix_pair().1);
        v.hold_last(hold);
        s.videos = Some(v);
    }
}

/// The music video over the whole window `win`, `k` of the way grown there from where it stood on the page:
/// the whole picture on a dimmed, blown-up ground of itself when the shapes differ, the song's words when open,
/// and a few controls that fade away a while after the last touch.
pub fn screen(p: &mut Painter, s: &mut State, win: Rect, live: Option<usize>, pal: Palette, k: f32) {
    let layers = s.videos.as_ref().map(|v| v.layers(p)).unwrap_or_default();
    let size = layers.last().and_then(|l| p.video_size(l.0));
    let (fit, ground) = size.map_or((win, false), |(w, h)| fitted((w as f32, h as f32), win));
    // The page goes dark under the growing picture.
    p.rect(win.x, win.y, win.w, win.h, 0.0, fade(BLACK, (k.clamp(0.0, 1.0) * 255.0) as u32));
    // The visualizer chosen in the video's place moves over the whole screen.
    let vis = s.listen_vis && !s.listen_video;
    if layers.is_empty()
        && vis
        && let Some(d) = live
    {
        visual(p, s, (win, win.y + win.h * 0.5), d, pal, ("", 0.0));
    }
    // A song with no video, kept full screen, shows its cover in the picture's place.
    if layers.is_empty()
        && !vis
        && let Some(l) = live.and_then(|d| s.decks[d].loaded.as_ref())
    {
        let side = (win.w.min(win.h) * 0.62).min(560.0);
        let r = Rect::new(win.x + (win.w - side) * 0.5, win.y + (win.h - side) * 0.45, side, side);
        p.glow(r.x + 8.0, r.y + 18.0, r.w - 16.0, r.h - 8.0, 20.0, 36.0, fade(BLACK, (k * 128.0) as u32));
        match l.big.as_ref().or(l.art.as_ref()) {
            Some(a) => a.draw(p, r, 20.0),
            None => super::blank(p, r, 20.0, &l.entry.title),
        }
    }
    let (from, radius) = s.listen.film_from;
    let lerp = |a: f32, b: f32| a + (b - a) * k;
    let at = Rect::new(lerp(from.x, fit.x), lerp(from.y, fit.y), lerp(from.w, fit.w), lerp(from.h, fit.h));
    let feather = (fit.w.min(fit.h) * 0.08).min(48.0);
    // Round corners straighten out on the way, then the edges soften into the ground.
    let edge = if k < 0.5 {
        radius * (1.0 - k * 2.0)
    } else if ground {
        -feather * (k - 0.5) * 2.0
    } else {
        0.0
    };
    if ground {
        for &(layer, a) in &layers {
            p.video_ground(layer, [win.x, win.y, win.w, win.h], 0.0, fade(rgb(0x6a6a6a), (a * k * 255.0) as u32));
        }
    }
    // The words over it cross-fade the picture to a softened one of itself, still moving under them.
    let open = s.listen.springs.from(key(K_FILM, 2), 0.0, if s.listen_words { 1.0 } else { 0.0 }, GLIDE, 0.002);
    let open = if k >= 0.999 && live.is_some() { open } else { 0.0 };
    // Through a mix the sharp pictures are laid together in one pass, with the look the mix gives them.
    let laid = (open < 0.999 || ground)
        && s.video_look.is_some_and(|look| {
            s.videos.as_ref().is_some_and(|v| film_vj(p, v, &layers, [at.x, at.y, at.w, at.h], edge, look))
        });
    for &(layer, a) in &layers {
        // Under the softened picture laid whole over it, the sharp one would not be seen: it is not drawn.
        if (open < 0.999 || ground) && !laid {
            p.video(layer, at.x, at.y, at.w, at.h, edge, fade(WHITE, (a * 255.0) as u32));
        }
        if open > 0.001 {
            p.video_soft(layer, [at.x, at.y, at.w, at.h], if ground { feather } else { 0.0 }, softened(pal, a * open));
        }
    }
    // Held full screen, it takes every touch even while it settles back from a pull short of the whole window: a
    // finger then catches it again rather than the page showing under it.
    if s.listen.film_whole {
        crate::sugar::hit(s, win, Target::ListenFilmWake);
    }
    // The words and the controls come once the page under it is gone, so that nothing is drawn twice.
    let Some(d) = live.filter(|_| k >= 0.999) else { return };
    let pad = (win.w * 0.06).clamp(16.0, 30.0);
    // One column for the names, the words and the transport: on a wide screen the words stand under the title.
    let (x, w) = (win.x + pad, (win.w - pad * 2.0).min(720.0));
    let x = x + (win.w - pad * 2.0 - w) * 0.5;
    p.layer();
    if open > 0.01 {
        let left = (x - WORDS_PAD).max(win.x);
        let wide = (w + WORDS_PAD * 2.0).min(win.x + win.w - left);
        sung(p, s, Rect::new(left, win.y + 96.0, wide, (win.h - 96.0 - 200.0).max(0.0)), d, pal, open, 1.0);
    }
    let on = s.telemetry.decks[d].playing;
    let held = s.pressed(Target::Overview(d));
    let awake = !on
        || held
        || s.listen.online.alike.open
        || s.listen.film_find.is_some()
        || s.listen.film_woke.is_some_and(|t| t.elapsed() < super::FILM_AWAKE);
    let a = s.listen.springs.from(key(K_FILM, 1), 0.0, if awake { 1.0 } else { 0.0 }, GLIDE, 0.001);
    // Folded away, the words sung still lie over the picture's foot, rising above the controls while they show.
    // Lines at the foot only when chosen: by default the video plays bare.
    let lines = s.listen.springs.unit(key(K_FILM, 3), if s.film_lines { 1.0 } else { 0.0 }, GLIDE);
    if open < 0.99 && lines > 0.01 {
        subtitles(p, s, win, d, (1.0 - open) * lines, a);
    }
    if a < 0.01 {
        words_pick(p, s, pal);
        return;
    }
    let Some(l) = s.decks[d].loaded.as_ref() else { return };
    let total = l.frames as f64 / f64::from(l.rate.max(1));
    let gone = s.decks[d].seconds(s.telemetry.decks[d].position).clamp(0.0, total);
    let (title, artist) = (l.entry.title.to_string(), l.entry.artist.to_string());
    let words = !l.lyrics.lines.is_empty();
    // Shade at the top and the foot for the names and the transport to read on, whatever the picture.
    p.gradient(win.x, win.y, win.w, 150.0, 0.0, fade(BLACK, (0x90 as f32 * a) as u32), fade(BLACK, 0), 0.0, 0);
    let foot = win.y + win.h;
    p.gradient(win.x, foot - 240.0, win.w, 240.0, 0.0, fade(BLACK, 0), fade(BLACK, (0xb0 as f32 * a) as u32), 0.0, 0);
    let top = win.y + 28.0;
    p.text_in(x, top + 22.0, w - 150.0, Style::new(19.0, Weight::Bold, dim(TEXT, a)), &title);
    p.text_in(x, top + 44.0, w - 150.0, Style::new(14.0, Weight::Semibold, dim(SOFT, a)), &artist);
    let c = (x + w - 20.0, top + 16.0);
    // The words in full over the picture, or folded back to the lines at its foot.
    if words {
        let m = (c.0 - 48.0, c.1);
        glass::film(
            p,
            Rect::new(m.0 - 18.0, m.1 - 18.0, 36.0, 36.0),
            18.0,
            if s.listen_words || s.film_lines { 0x30 } else { 0x14 },
            a,
        );
        mark(p, Mark::Mic, m, 7.5, dim(if s.listen_words || s.film_lines { pal.lit } else { WHITE }, a));
        if a > 0.5 {
            touch(s, Rect::new(m.0 - 24.0, m.1 - 24.0, 48.0, 48.0), Target::ListenWords);
        }
    }
    // The related songs, beside the picture as it makes room for them.
    let m = (c.0 - if words { 96.0 } else { 48.0 }, c.1);
    let lit = s.listen.online.alike.open;
    glass::film(p, Rect::new(m.0 - 18.0, m.1 - 18.0, 36.0, 36.0), 18.0, if lit { 0x30 } else { 0x14 }, a);
    mark(p, Mark::Related, m, 7.5, dim(if lit { pal.lit } else { WHITE }, a));
    if a > 0.5 {
        touch(s, Rect::new(m.0 - 24.0, m.1 - 24.0, 48.0, 48.0), Target::ListenAlike);
    }
    // The search, laid over the picture without leaving it.
    let m = (m.0 - 48.0, c.1);
    glass::film(p, Rect::new(m.0 - 18.0, m.1 - 18.0, 36.0, 36.0), 18.0, 0x14, a);
    mark(p, Mark::Search, m, 7.5, dim(WHITE, a));
    if a > 0.5 {
        touch(s, Rect::new(m.0 - 24.0, m.1 - 24.0, 48.0, 48.0), Target::ListenFind);
    }
    glass::film(p, Rect::new(c.0 - 18.0, c.1 - 18.0, 36.0, 36.0), 18.0, 0x14, a);
    mark(p, Mark::Shrink, c, 7.5, dim(WHITE, a));
    if a > 0.5 {
        touch(s, Rect::new(c.0 - 24.0, c.1 - 24.0, 48.0, 48.0), Target::ListenFilm);
    }
    let bar = Rect::new(x, foot - 190.0, w, 24.0);
    groove(p, s, bar, live, (gone, total), pal, a);
    transport(p, s, (x + w * 0.5, foot - 82.0), 30.0, (w * 0.3).min(118.0), on, a);
    // Over everything else, so its ways are never under the controls.
    words_pick(p, s, pal);
}

/// How bright the softened video under words is drawn, as a grey in linear light; the shader then holds bright
/// parts down harder than dark ones, so an ordinary picture keeps about half its light and snow a fifth.
const SOFTENED: u32 = 0xa8a8a8;
/// How far the softened video under words eases out into the page on each side.
const FEATHER: f32 = 120.0;
/// How dark the soft shadow about each word is, of 255: it, not a shade over the picture, makes the words read.
const HALO: f32 = 250.0;

/// The soft shadow `a` strong that a line of words stands on over a picture: a wide one falling a little below,
/// and a close one that keeps the picture just about each letter dark enough to read white on, snow and all.
fn shadow(p: &mut Painter, (x, y, w): (f32, f32, f32), st: Style, a: f32, text: &str) {
    let size = st.px;
    let ink = |n: f32| Style { colour: fade(BLACK, (a.clamp(0.0, 1.0) * n) as u32), ..st };
    p.text_soft(x, y + size * 0.05, w, ink(HALO), text, size * 0.18);
    p.text_soft(x, y, w, ink(HALO * 0.8), text, size * 0.06);
}

/// The softened video's tint `a` of the way shown: its grey with a breath of the song's colour.
fn softened(pal: Palette, a: f32) -> u32 {
    fade(mix(rgb(SOFTENED), pal.deep, 0.1), (a.clamp(0.0, 1.0) * 255.0) as u32)
}

/// The song's music video over `r` softened for words to lie on, faded in `open` of the way; false while none
/// shows.
fn under_words(p: &mut Painter, s: &State, r: Rect, pal: Palette, open: f32) -> bool {
    let Some(v) = s.videos.as_ref() else { return false };
    let mut drawn = false;
    for (layer, k) in v.layers(p) {
        // Wider than the page by its feather, so it eases out off the screen's sides and has no corner.
        let wide = [r.x - FEATHER, r.y, r.w + FEATHER * 2.0, r.h];
        drawn |= p.video_soft(layer, wide, FEATHER, softened(pal, k * open));
    }
    drawn
}

/// How far the page pulled down is through handing its cover and title to the floating player: nothing until
/// seven tenths of the way, all of it at the foot, eased at both ends.
fn handing(s: &State, r: Rect) -> f32 {
    let b = s.listen.bounds;
    if s.listen.mini_at.0.w <= 0.0 || b.h <= 0.0 {
        return 0.0;
    }
    let k = (((r.y - b.y) / b.h - 0.7) / 0.3).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// `a` moved `k` of the way to `b`.
fn toward(a: Rect, b: Rect, k: f32) -> Rect {
    let at = |a: f32, b: f32| a + (b - a) * k;
    Rect::new(at(a.x, b.x), at(a.y, b.y), at(a.w, b.w), at(a.h, b.h))
}

/// Says once per song's words how wide its widest line is against the room under the artist, so a phone log shows
/// whether lines slide there.
fn told_widest(p: &Painter, s: &mut State, live: Option<usize>, st: Style, room: f32) {
    let Some(lines) = live.and_then(|d| s.decks[d].loaded.as_ref()).map(|l| &l.lyrics.lines) else { return };
    let of = (lines.as_ptr() as usize, lines.len());
    if s.listen.words_told == of {
        return;
    }
    let widths = lines.iter().map(|l| p.text_width(st, &l.text));
    let (widest, sliding) = widths.fold((0.0f32, 0), |(m, n), w| (m.max(w), n + usize::from(w > room)));
    crate::log::note(&format!(
        "the widest sung line is {widest:.0} pt in {room:.0} pt under the artist; {sliding} of {} lines slide",
        lines.len()
    ));
    s.listen.words_told = of;
}

/// How far through line `n` of `lines` the singing is at `heard`, 0 to 1: by its words' times where it has them,
/// counted in letters, else by the time to the next line.
fn reached(lines: &[djsugar_engine::lyrics::Line], n: usize, heard: f64) -> f32 {
    let ln = &lines[n];
    let start = ln.start.unwrap_or(heard);
    let until = ln.end.or_else(|| lines.get(n + 1).and_then(|l| l.start)).unwrap_or(start + 4.0);
    let through = |a: f64, b: f64| ((heard - a) / (b - a).max(0.05)).clamp(0.0, 1.0);
    let letters: usize = ln.words.iter().map(|w| w.text.chars().count()).sum();
    let Some(i) = ln.words.iter().rposition(|w| w.start <= heard).filter(|_| letters > 0) else {
        return through(start, until) as f32;
    };
    let before: usize = ln.words[..i].iter().map(|w| w.text.chars().count()).sum();
    let ends = ln.words.get(i + 1).map_or(until, |w| w.start);
    let word = ln.words[i].text.chars().count() as f64 * through(ln.words[i].start, ends);
    ((before as f64 + word) / letters as f64) as f32
}

/// What a sung line's rows over the video were broken for: deck, song, line, width and size.
pub type SubKey = (usize, u64, usize, usize, u32, u32);

/// The line sung and the one to come over the foot of the full-screen video, each on its own soft shadow, `k` of
/// the way shown; `up` is how much the controls show, which the lines make room for.
fn subtitles(p: &mut Painter, s: &mut State, win: Rect, d: usize, k: f32, up: f32) {
    let Some(l) = s.decks[d].loaded.as_ref() else { return };
    let lines = &l.lyrics.lines;
    let gone = s.heard(d);
    let Some(n) = lines.iter().rposition(|ln| ln.start.is_some_and(|t| t <= gone + 0.16)) else { return };
    let foot = win.y + win.h;
    let pad = (win.w * 0.08).clamp(20.0, 48.0);
    let w = (win.w - pad * 2.0).min(820.0);
    let big = 22.0 * (win.w / 400.0).clamp(0.85, 1.3);
    // Above the controls while they show, near the foot once they are gone.
    let base = foot - 96.0 - 200.0 * up;
    // A new line comes up out of the one before rather than snapping in.
    let fresh = ((gone - lines[n].start.unwrap_or(gone)) / 0.25).clamp(0.0, 1.0) as f32;
    let next = lines[n + 1..].iter().find(|ln| !ln.text.trim().is_empty());
    let shown = [
        (lines[n].text.as_str(), big, 1.0, base - big * 1.5 * (1.0 - fresh)),
        (next.map_or("", |ln| ln.text.as_str()), big * 0.78, 0.55, base + big * 1.45),
    ];
    for (i, (text, size, light, y)) in shown.into_iter().enumerate() {
        // A long line breaks at a word into rows near one width, three at most, and is never cut: what still runs
        // over is set smaller. The line sung grows upward from its place, the one to come downward.
        // Balancing measures the line many times over: done once a line, width and size, not every frame.
        let key = (d, s.decks[d].load_number, text.as_ptr() as usize, text.len(), w.to_bits(), size.to_bits());
        let (rows, widest) = match s.listen.subs_laid[i] {
            Some((k, rows, widest)) if k == key => (rows, widest),
            _ => {
                let rows = sugar_ui::balanced(text, w, 3, |t| p.text_width(Style::new(size, Weight::Bold, WHITE), t));
                let widest = (rows.iter())
                    .map(|b| p.text_width(Style::new(size, Weight::Bold, WHITE), &text[b]))
                    .fold(0.0, f32::max);
                s.listen.subs_laid[i] = Some((key, rows, widest));
                (rows, widest)
            }
        };
        let size = size * (w / widest.max(1.0)).min(1.0);
        let lead = size * 1.25;
        let y = if i == 0 { y - lead * (rows.len().max(1) - 1) as f32 } else { y };
        let a = k * light * if light < 1.0 { fresh } else { 0.4 + 0.6 * fresh };
        for (r, b) in rows.iter().enumerate() {
            let row = &text[b];
            let wide = p.text_width(Style::new(size, Weight::Bold, WHITE), row);
            let (x, y) = (win.x + (win.w - wide) * 0.5, y + lead * r as f32);
            shadow(p, (x, y, f32::INFINITY), Style::new(size, Weight::Bold, BLACK), a, row);
            p.text(x, y, Style::new(size, Weight::Bold, dim(WHITE, a)), row);
        }
    }
}

/// The song's music video over `r`, cut to fill it, the last song's fading out beneath; false while there is none
/// sure to show, and the visualizer stands in. A standing picture (a canvas) in a wider box is shown whole on a
/// blurred ground of itself, as cutting it to fill would leave only a band of its middle.
fn film(p: &mut Painter, s: &State, r: Rect, radius: f32) -> bool {
    let Some(v) = s.videos.as_ref() else { return false };
    let layers = v.layers(p);
    let tall = layers.iter().any(|l| p.video_size(l.0).is_some_and(|(w, h)| h > w)) && r.w > r.h * 0.8;
    if let Some(look) = s.video_look
        && !tall
        && film_vj(p, v, &layers, [r.x, r.y, r.w, r.h], radius, look)
    {
        return true;
    }
    film_layers(p, &layers, r, radius)
}

/// The videos laid together in one pass with the mix's look; false when there are none to draw.
fn film_vj(
    p: &mut Painter,
    v: &crate::video::Videos,
    layers: &[(usize, f32)],
    r: [f32; 4],
    radius: f32,
    look: Vj,
) -> bool {
    match layers {
        [one] => p.video_vj([one.0; 2], r, radius, fade(WHITE, (one.1 * 255.0) as u32), look),
        [_, _] => p.video_vj(v.mix_pair().0, r, radius, WHITE, look),
        _ => false,
    }
}

fn film_layers(p: &mut Painter, layers: &[(usize, f32)], r: Rect, radius: f32) -> bool {
    let mut drawn = false;
    for &(layer, k) in layers {
        let (fit, ground) = match p.video_size(layer) {
            Some((w, h)) if h > w && r.w > r.h * 0.8 => fitted((w as f32, h as f32), r),
            _ => (r, false),
        };
        if ground {
            p.video_ground(layer, [r.x, r.y, r.w, r.h], radius, fade(rgb(0x6a6a6a), (k * 255.0) as u32));
            let feather = -(fit.w.min(fit.h) * 0.06).min(24.0);
            drawn |= p.video(layer, fit.x, fit.y, fit.w, fit.h, feather, fade(WHITE, (k * 255.0) as u32));
        } else {
            drawn |= p.video(layer, r.x, r.y, r.w, r.h, radius, fade(WHITE, (k * 255.0) as u32));
        }
    }
    drawn
}

/// Seconds the Flow label has moved: still at 0 while nothing plays (the player idle, no frames asked for)
/// and with Reduce motion on, where it shows a still rainbow.
fn flow_clock(s: &State) -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let start = *START.get_or_init(crate::clock::now);
    let moving = !s.settings.on(Opt::Calm) && s.telemetry.decks.iter().any(|d| d.playing);
    if moving { crate::clock::elapsed(start).as_secs_f32() } else { 0.0 }
}

/// A soft colour of the rainbow for letter `n` at `t` seconds, light enough for the dark glass.
fn flow_hue(t: f32, n: f32) -> u32 {
    let h = (n * 0.09 - t * 0.12).rem_euclid(1.0) * 6.0;
    let (s, l) = (0.55f32, 0.74f32);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f32| (((v + l - c * 0.5) * 255.0).round() as u32).min(255);
    rgb(byte(r) << 16 | byte(g) << 8 | byte(b))
}

/// The Flow label drawn a letter at a time, each riding a small wave and its own colour. Where each letter
/// starts is measured once per size; drawing takes no allocation.
/// Flow's plan in a line under its chip, with a thumb up and down for the last transition: still, no motion.
fn flow_status(p: &mut Painter, s: &mut State, (x, y, w): (f32, f32, f32), pal: Palette, short: bool) {
    let st = Style::new(10.5, Weight::Regular, SOFT);
    let line = s.flow_status(short);
    let thumbs = s.flow_rated();
    let tw = line.as_ref().map_or(0.0, |l| p.text_width(st, l).min((w - 50.0).max(0.0)));
    let all = tw + if thumbs { 48.0 } else { 0.0 };
    let mut at = x + (w - all) * 0.5;
    if let Some(l) = &line {
        p.text_in(at, y, tw, st, l);
        at += tw + 10.0;
    }
    if thumbs {
        let t = s.listen.cheer.age();
        let (song, calm) = (s.flow_song(), s.settings.on(Opt::Calm));
        s.listen.calm = calm;
        let mut from = [(0.0, 0.0); 2];
        for (n, (up, m)) in [(true, Mark::ThumbUp), (false, Mark::ThumbDown)].into_iter().enumerate() {
            let r = Rect::new(at, y - 11.0, 18.0, 16.0);
            let (k, fill, dx) = s.listen.cheer.button(up, t);
            from[n] = (r.x + 9.0 + dx, r.y + 8.0);
            if let Some(t) = t.filter(|_| s.listen.cheer.thumb() == up) {
                s.listen.cheer.under(p, t, from[n]);
            }
            s.listen.cheer.under_held(p, from[n], up);
            s.listen.rating.under(p, up, song, from[n], calm);
            if s.pressed(Target::FlowThumb(up)) {
                glass::film(p, r, 8.0, 0x24, 1.0);
            }
            let (held, size) = s.listen.rating.mark(up, song, pal.lit, calm);
            mark(p, m, from[n], 4.5 * k * size, mix(held, super::rating::hue(up), fill));
            touch(s, r, Target::FlowThumb(up));
            at += 20.0;
        }
        s.listen.cheer.aim(from);
        s.listen.rating.word(p, ((from[0].0 + from[1].0) * 0.5, y - 16.0), calm);
    }
}

fn flow_label(p: &mut Painter, (x, y): (f32, f32), st: Style, label: &str, t: f32) {
    const MOST: usize = 12;
    thread_local! {
        static AT: std::cell::Cell<(u32, [f32; MOST])> = const { std::cell::Cell::new((0, [0.0; MOST])) };
    }
    let (px, mut at) = AT.get();
    if px != st.px.to_bits() {
        let mut ends = label.char_indices().map(|(i, _)| i);
        for slot in &mut at {
            *slot = ends.next().map_or(0.0, |i| p.text_width(st, &label[..i]));
        }
        AT.set((st.px.to_bits(), at));
    }
    for (n, (i, c)) in label.char_indices().enumerate() {
        let glyph = &label[i..i + c.len_utf8()];
        let Some(&dx) = at.get(n) else {
            break;
        };
        let rise = (std::f32::consts::TAU * (t / 1.2) - n as f32 * 0.7).sin() * 1.75;
        p.text(x + dx, y - rise, Style { colour: flow_hue(t, n as f32), ..st }, glyph);
    }
}

#[cfg(test)]
mod tests {
    use super::{Painter, Rect, State, fitted, rgb};

    /// Pictures of a standing canvas (720x1280, colour bands down it) in the small picture and over the whole
    /// screen, upright and lying, and in a desktop window: written to /tmp/canvas-pics.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_a_canvas() {
        let (fw, fh) = (720u32, 1280u32);
        let luma = (0..fw * fh).map(|i| (40 + (i / fw) * 180 / fh + (i % fw) * 30 / fw) as u8).collect();
        let chroma =
            (0..fw * fh / 2).map(|i| if i % 2 == 0 { (60 + (i / fw) * 120 / fh) as u8 } else { 170 }).collect();
        let frame = || sugar_ui::VideoFrame {
            width: fw,
            height: fh,
            luma: Vec::clone(&luma),
            luma_stride: fw,
            chroma: Vec::clone(&chroma),
            chroma_stride: fw,
            fresh: true,
            ..Default::default()
        };
        std::fs::create_dir_all("/tmp/canvas-pics").unwrap();
        for (name, w, h, scale) in
            [("upright", 1080.0, 2316.0, 2.6), ("lying", 2316.0, 1080.0, 2.6), ("desktop", 1600.0, 1000.0, 1.0)]
        {
            let (pw, ph) = (w / scale, h / scale);
            let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
            p.videos = [Some(frame()), None];
            p.begin(scale);
            p.rect(0.0, 0.0, pw, ph, 0.0, rgb(0x202024));
            // The small picture: a wide box on the page, as the player shows it.
            let small = Rect::new(16.0, 40.0, (pw * 0.5 - 24.0).min(420.0), (pw * 0.5 - 24.0).min(420.0) * 0.5625);
            assert!(super::film_layers(&mut p, &[(0, 1.0)], small, 18.0));
            // Over the whole screen, below the small one: as `screen` lays it.
            let win = Rect::new(0.0, small.y + small.h + 20.0, pw, ph - small.y - small.h - 20.0);
            let (fit, ground) = fitted((fw as f32, fh as f32), win);
            assert_eq!(ground, name != "upright", "a standing picture in a wide window stands on its ground");
            if ground {
                p.video_ground(0, [win.x, win.y, win.w, win.h], 0.0, rgb(0x6a6a6a));
            }
            p.video(0, fit.x, fit.y, fit.w, fit.h, -24.0, rgb(0xffffff));
            let ground = p.ground();
            r.render(&mut p, ground);
            r.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for b in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[b[2], b[1], b[0]]);
                    }
                }
                std::fs::write(format!("/tmp/canvas-pics/{name}.ppm"), out).unwrap();
            });
        }
    }

    fn on(frame: (f32, f32), w: f32, h: f32) -> (Rect, bool) {
        fitted(frame, Rect::new(0.0, 0.0, w, h))
    }

    #[test]
    fn a_square_cover_fills_a_lying_screen() {
        assert_eq!(on((1280.0, 1280.0), 2316.0, 1080.0), (Rect::new(0.0, 0.0, 2316.0, 1080.0), false));
    }

    #[test]
    fn a_wide_video_on_an_upright_phone_is_shown_whole_on_its_ground() {
        let (r, ground) = on((1280.0, 534.0), 1080.0, 2316.0);
        assert!(ground);
        assert_eq!((r.x, r.w), (0.0, 1080.0));
        assert!((r.h - 450.56).abs() < 0.01 && (r.y - (2316.0 - r.h) * 0.5).abs() < 0.01, "{r:?}");
        let (r, ground) = on((640.0, 360.0), 1080.0, 2316.0);
        assert!(ground && (r.h - 607.5).abs() < 0.01, "{r:?}");
        let (r, ground) = on((480.0, 360.0), 1080.0, 2316.0);
        assert!(ground && (r.h - 810.0).abs() < 0.01, "{r:?}");
    }

    #[test]
    fn on_its_side_a_wide_video_fills_and_a_square_one_stands_on_its_ground() {
        let whole = Rect::new(0.0, 0.0, 2316.0, 1080.0);
        assert_eq!(on((1280.0, 534.0), 2316.0, 1080.0), (whole, false));
        assert_eq!(on((640.0, 360.0), 2316.0, 1080.0), (whole, false));
        let (r, ground) = on((480.0, 360.0), 2316.0, 1080.0);
        assert!(ground && r.h == 1080.0 && (r.w - 1440.0).abs() < 0.01 && (r.x - 438.0).abs() < 0.01, "{r:?}");
    }

    #[test]
    fn on_a_wide_window_only_far_shapes_show_the_ground() {
        let whole = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        assert_eq!(on((640.0, 360.0), 1920.0, 1080.0), (whole, false));
        let (r, ground) = on((1280.0, 534.0), 1920.0, 1080.0);
        assert!(ground && r.w == 1920.0 && (r.h - 801.0).abs() < 0.01, "{r:?}");
        let (r, ground) = on((480.0, 360.0), 1920.0, 1080.0);
        assert!(ground && r.h == 1080.0 && r.w == 1440.0, "{r:?}");
        // No frame yet: nothing to fit.
        assert_eq!(on((0.0, 0.0), 1920.0, 1080.0), (whole, false));
    }

    /// A phone's player as a picture: `shape` names it, `set` readies the state each frame, and `over` may draw
    /// on top before the frame is written to /tmp/sheet-pull.
    fn picture(name: &str, (w, h): (f32, f32), set: impl Fn(&mut State), over: impl Fn(&mut Painter, &mut State)) {
        let dir = std::path::Path::new("/tmp/sheet-pull");
        std::fs::create_dir_all(dir).unwrap();
        let scale = 2.6;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Lib;
        s.listen.open = true;
        let font = include_bytes!("../../../../res/fonts/Inter.ttf");
        // With the fonts of the machine behind the app's own, as the app has them.
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(font).with_spare(crate::spare_font));
        let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
        for _ in 0..60 {
            set(&mut s);
            s.tick();
            p.begin(scale);
            crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
        }
        p.layer();
        over(&mut p, &mut s);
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

    #[test]
    fn the_open_player_has_no_way_to_prepare() {
        use crate::state::Target;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Lib;
        s.listen.open = true;
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        for _ in 0..3 {
            p.begin(2.6);
            crate::sugar::paint(&mut p, &mut s, 1080.0 / 2.6, 2316.0 / 2.6);
        }
        let at = |t: Target| s.hits.iter().rev().find(|h| h.target == t).map(|h| h.rect);
        assert!(at(Target::View(crate::state::View::Prepare)).is_none(), "the player's head has no way to Prepare");
        for t in [Target::ListenQueue, Target::ListenClose] {
            assert!(at(t).is_some(), "the player's head keeps {t:?}");
        }
    }

    #[test]
    fn prepare_is_reached_only_from_the_tabs_at_the_top() {
        use crate::state::Target;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Lib;
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        for _ in 0..3 {
            p.begin(2.6);
            crate::sugar::paint(&mut p, &mut s, 1080.0 / 2.6, 2316.0 / 2.6);
        }
        let ways = s.hits.iter().filter(|h| h.target == Target::View(crate::state::View::Prepare)).count();
        assert!(ways <= 1, "only the tabs lead to Prepare, found {ways} ways");
    }

    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_the_open_player_head() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Lib;
        s.listen.open = true;
        crate::picture(&mut s, (1080.0, 2316.0), 2.6, "/tmp/lying/player-upright.ppm");
        crate::picture(&mut s, (2316.0, 1080.0), 2.6, "/tmp/lying/player-lying.ppm");
        crate::picture(&mut s, (1920.0, 1080.0), 1.0, "/tmp/lying/player-desktop.ppm");
    }

    const UPRIGHT: (f32, f32) = (1080.0, 2316.0);
    const LYING: (f32, f32) = (2316.0, 1080.0);

    /// Pictures of the playing page pulled down part of the way, upright and lying, and handing over at the foot.
    #[test]
    #[ignore = "writes pictures"]
    fn pictures_of_the_playing_page_pulled_down() {
        for (shape, size) in [("upright", UPRIGHT), ("lying", LYING)] {
            for k in [0.0, 0.25, 0.5, 0.75, 0.85, 0.95] {
                let pull = k * size.1 / 2.6;
                picture(&format!("{shape}-{}", (k * 100.0) as u32), size, |s| s.listen.pull = pull, |_, _| {});
            }
        }
        picture("upright-shut", UPRIGHT, |s| s.listen.open = false, |_, _| {});
    }

    /// A song of four lines, each word timed: short, long Greek, long Georgian, and mixed.
    fn sung(s: &mut State) {
        let lines = [
            (2.0, "Hold on"),
            (10.0, "Βάζω τα χέρια στον κώλο και την πιάνω και το σηκώνει και μετά το ρίχνει κάτω"),
            (20.0, "ჩემთან ერთად იცეკვე ამაღამ სანამ მთვარე ანათებს ჩვენს ძველ ქალაქს"),
            (30.0, "Σ' αγαπώ baby, μείνε εδώ tonight, γιατί χωρίς εσένα δεν μπορώ"),
        ];
        let lines = lines
            .iter()
            .map(|&(at, text)| {
                let n = text.split_whitespace().count() as f64;
                let words = text
                    .split_whitespace()
                    .enumerate()
                    .map(|(i, w)| djsugar_engine::lyrics::Word {
                        start: at + 8.0 * i as f64 / n,
                        text: format!("{w} "),
                    })
                    .collect();
                djsugar_engine::lyrics::Line { start: Some(at), text: text.into(), words, end: Some(at + 8.0) }
            })
            .collect();
        let entry = crate::library::file("/t/song.mp3".into(), "Ο κόσμος μας", "Σάκης", "");
        s.decks[0].loaded = Some(crate::state::Loaded::drawn(entry, 240, crate::lyrics::Lyrics::of(lines)));
    }

    #[test]
    fn sung_lines_over_the_moving_light_stand_on_a_shadow_as_over_the_video() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Lib;
        (s.listen.open, s.listen_words, s.listen_vis) = (true, true, true);
        sung(&mut s);
        s.put_at(0, 14.0 * 48_000.0);
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        for _ in 0..60 {
            s.tick();
            p.begin(2.6);
            crate::sugar::paint(&mut p, &mut s, 1080.0 / 2.6, 2316.0 / 2.6);
        }
        let soft = p
            .glyphs()
            .iter()
            .filter(|g| g.turn[1] == 0 && g.turn[0] < i16::MAX && g.colour & 0xff_ffff == 0 && g.colour >> 24 > 0)
            .count();
        assert!(soft > 0, "the words have a soft shadow to read by over the light");
    }

    /// The lines sung before glide up as one: a line stepping a pixel ahead of its neighbour is the shimmer.
    #[test]
    fn the_words_glide_to_the_line_sung_as_one() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Lib;
        (s.listen.open, s.listen_words) = (true, true);
        sung(&mut s);
        s.put_at(0, 10.0 * 48_000.0);
        let scale = 2.6;
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let frame = |s: &mut State, p: &mut Painter| {
            s.tick();
            p.begin(scale);
            crate::sugar::paint(p, s, 1080.0 / scale, 2316.0 / scale);
            p.glyphs().iter().map(|g| (g.pos[0].to_bits(), g.uv, g.pos[1])).collect::<Vec<_>>()
        };
        for _ in 0..60 {
            frame(&mut s, &mut p);
        }
        s.put_at(0, 34.0 * 48_000.0);
        // The line left and the line come change size first, a step apart for a moment: the glide is after.
        for _ in 0..16 {
            frame(&mut s, &mut p);
        }
        let (mut was, mut steps, mut apart) = (frame(&mut s, &mut p), 0, Vec::new());
        for _ in 0..40 {
            let now = frame(&mut s, &mut p);
            let mut by: Vec<i32> = Vec::new();
            for &(x, uv, y) in was.iter().filter(|g| g.2 < 2316.0 * 0.25) {
                let Some(&(.., to)) = now.iter().find(|g| g.0 == x && g.1 == uv) else { continue };
                let d = (to - y).round() as i32;
                if d != 0 && d.abs() < 60 && !by.contains(&d) {
                    by.push(d);
                }
            }
            steps += usize::from(!by.is_empty());
            if by.len() > 1 {
                apart.push((steps, by));
            }
            was = now;
        }
        assert!(steps > 8 && apart.is_empty(), "{steps} steps, lines apart in {apart:?}");
    }

    /// Pictures of a long sung line under the artist at its start, middle and end, and of the lines over the
    /// video at full screen, upright and lying.
    #[test]
    #[ignore = "writes pictures"]
    fn pictures_of_the_sung_lines() {
        for (shape, size) in [("upright", UPRIGHT), ("lying", LYING)] {
            for (at, name) in [(10.2, "start"), (14.0, "middle"), (17.9, "end"), (24.0, "georgian"), (34.0, "mixed")] {
                let set = |s: &mut State| {
                    if s.decks[0].loaded.is_none() {
                        sung(s);
                    }
                    s.put_at(0, at * 48_000.0);
                };
                picture(&format!("words-{shape}-{name}"), size, set, |_, _| {});
                let video = |p: &mut Painter, s: &mut State| {
                    let win = Rect::new(0.0, 0.0, size.0 / 2.6, size.1 / 2.6);
                    p.rect(win.x, win.y, win.w, win.h, 0.0, rgb(0x203040));
                    p.layer();
                    super::subtitles(p, s, win, 0, 1.0, 0.0);
                };
                picture(&format!("video-{shape}-{name}"), size, set, video);
            }
        }
    }

    /// Pictures of the offer to sign in to Instagram where no line is sung, and of the notice that Instagram
    /// wants the account confirmed, upright, lying and on a computer.
    #[test]
    #[ignore = "writes pictures"]
    fn pictures_of_the_instagram_offer() {
        let shapes = [("upright", UPRIGHT), ("lying", LYING), ("computer", (3640.0, 2340.0))];
        for ((shape, size), confirm) in shapes.into_iter().flat_map(|s| [(s, false), (s, true)]) {
            let set = move |s: &mut State| {
                crate::hub::instagram_asked();
                if confirm {
                    crate::hub::want_confirming();
                } else {
                    crate::hub::want_instagram();
                }
                if s.decks[0].loaded.is_none() {
                    let entry = crate::library::file("/t/song.mp3".into(), "Wang Tha Edina Ta Panta", "Singer", "");
                    let words = crate::lyrics::Lyrics::of(Vec::new());
                    s.decks[0].loaded = Some(crate::state::Loaded::drawn(entry, 170, words));
                }
            };
            let name = if confirm { "confirm" } else { "offer" };
            picture(&format!("instagram-{name}-{shape}"), size, set, |_, _| {});
        }
    }

    /// Frame intervals of 60, 120, 144 and 240 Hz screens, and an uneven one, in milliseconds.
    const RATES: [&[f32]; 5] = [&[16.7], &[8.3], &[6.9], &[4.2], &[4.2, 16.7, 8.3, 11.0, 6.9]];
    /// The pointer of a mouse, as the app is given it on Android and on a computer.
    const MOUSE: u64 = u64::MAX;

    /// The player lying as on the S23 Ultra, a song with words playing and its music video showing, drawn a while.
    fn lying_with_video() -> (State, Painter) {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Lib;
        sung(&mut s);
        s.put_at(0, 14.0 * 48_000.0);
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        (s.listen_vis, s.listen_video) = (true, true);
        let key = s.video_songs()[0].key.clone();
        s.videos = Some(crate::video::Videos::showing(&mut p, &key));
        draw(&mut s, &mut p, &[16.7], 60);
        (s, p)
    }

    /// `n` frames of the lying screen, the time between them taken in turn from `ms`.
    fn draw(s: &mut State, p: &mut Painter, ms: &[f32], n: usize) {
        for k in 0..n {
            crate::clock::pass(std::time::Duration::from_secs_f32(ms[k % ms.len()] / 1000.0));
            s.tick();
            p.begin(2.6);
            crate::sugar::paint(p, s, LYING.0 / 2.6, LYING.1 / 2.6);
        }
    }

    /// Pointer `id` down in the middle of the screen, pulled `dy` down in `moves` even moves with a frame drawn
    /// between each, `ms` apart in turn, and let go.
    fn pull(s: &mut State, p: &mut Painter, id: u64, dy: f32, moves: usize, ms: &[f32]) {
        let (x, y) = (LYING.0 / 2.6 * 0.5, LYING.1 / 2.6 * 0.3);
        s.pointer_down(id, x, y);
        for k in 1..=moves {
            draw(s, p, &ms[k % ms.len()..=k % ms.len()], 1);
            s.pointer_move(id, x, y + dy * k as f32 / moves as f32);
        }
        s.pointer_up(id, y + dy);
    }

    fn touched(s: &State, t: crate::state::Target) -> bool {
        s.hits.iter().any(|h| h.target == t)
    }

    #[test]
    fn a_quick_tap_on_a_thumb_raises_its_level_and_it_stays_after_the_finger_lifts() {
        use crate::state::Target;
        let (mut s, mut p) = lying_with_video();
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        s.flow_mixed();
        s.telemetry.decks[0].playing = true;
        draw(&mut s, &mut p, &[16.7], 10);
        let song = s.flow_song();
        let mut last = 0.0;
        for want in 1..=3u8 {
            let r = s.hits.iter().rev().find(|h| h.target == Target::FlowThumb(true)).expect("drawn").rect;
            s.pointer_down(1, r.x + r.w * 0.5, r.y + r.h * 0.5);
            draw(&mut s, &mut p, &[16.7], 2);
            s.pointer_up(1, r.y + r.h * 0.5);
            assert_eq!(s.listen.rating.level(true, song), want, "tap {want} gives level {want}, no hold needed");
            draw(&mut s, &mut p, &[16.7], 120);
            let (_, size) = s.listen.rating.mark(true, song, 0, false);
            let (k, ..) = s.listen.cheer.button(true, s.listen.cheer.age());
            assert!(size > last && (k - 1.0).abs() < 0.02, "level {want} drawn {size}, sprung back to {k}");
            draw(&mut s, &mut p, &[16.7, 8.3], 240);
            assert_eq!(s.listen.rating.level(true, song), want, "level {want} kept frames later");
            assert_eq!(s.listen.rating.mark(true, song, 0, false).1, size, "and its size with it");
            last = size;
            crate::clock::pass(std::time::Duration::from_secs(1));
        }
        assert_eq!(s.listen.rating.level(false, song), 0);
    }

    #[test]
    fn the_visualizer_goes_full_screen_as_the_video_does_with_its_controls_related_and_search() {
        use crate::state::{Key, Mods, Target};
        // A tap in the middle of where `t` was last drawn.
        let tap = |s: &mut State, t: Target| {
            let r = s.hits.iter().rev().find(|h| h.target == t).expect("drawn").rect;
            s.pointer_down(1, r.x + r.w * 0.5, r.y + r.h * 0.5);
            s.pointer_up(1, r.y + r.h * 0.5);
        };
        for ms in RATES {
            let (mut s, mut p) = lying_with_video();
            (s.listen_video, s.videos) = (false, None);
            s.telemetry.decks[0].playing = true;
            draw(&mut s, &mut p, ms, 30);
            assert!(touched(&s, Target::ListenFilm), "its corner mark offers full screen, {ms:?}");
            s.key(Key::Char('f'), Mods::default());
            draw(&mut s, &mut p, ms, 90);
            assert!(s.listen_film && s.listen.film_whole, "F gives it the screen, {ms:?}");
            let win = sugar_layout::Rect::new(0.0, 0.0, LYING.0 / 2.6, LYING.1 / 2.6);
            let wake = s.hits.iter().find(|h| h.target == Target::ListenFilmWake).expect("it takes every touch");
            assert_eq!(
                (wake.rect.x, wake.rect.y, wake.rect.w, wake.rect.h),
                (win.x, win.y, win.w, win.h),
                "edge to edge"
            );
            assert!(!touched(&s, Target::ListenVis) && !touched(&s, Target::ListenClose), "no page or bar left");
            assert!(touched(&s, Target::ListenAlike) && touched(&s, Target::ListenFind), "Related and Search reach");
            // Left alone the controls go; a touch brings them back.
            crate::clock::pass(crate::listen::FILM_AWAKE);
            s.listen.film_woke = s.listen.film_woke.map(|t| t - crate::listen::FILM_AWAKE);
            draw(&mut s, &mut p, ms, 90);
            assert!(!touched(&s, Target::ListenAlike), "the controls hide, {ms:?}");
            s.pointer_down(1, 20.0, win.h * 0.5);
            s.pointer_up(1, win.h * 0.5);
            draw(&mut s, &mut p, ms, 30);
            assert!(touched(&s, Target::ListenAlike), "a touch shows them, {ms:?}");
            tap(&mut s, Target::ListenFind);
            assert!(s.film_finding(), "the search opens over it");
            s.key(Key::Escape, Mods::default());
            assert!(!s.film_finding() && s.listen.film_whole);
            tap(&mut s, Target::ListenAlike);
            draw(&mut s, &mut p, ms, 30);
            assert!(s.listen.online.alike.open && s.listen.film_whole, "Related opens over it, {ms:?}");
            // Escape closes Related first, then leaves full screen.
            s.key(Key::Escape, Mods::default());
            assert!(!s.listen.online.alike.open && s.listen_film, "{ms:?}");
            s.key(Key::Escape, Mods::default());
            draw(&mut s, &mut p, ms, 90);
            assert!(!s.listen_film && !s.listen.film_whole && s.listen_vis, "{ms:?}");
        }
    }

    #[test]
    fn the_lying_full_screen_video_stays_whole_as_a_short_pull_settles_back() {
        use crate::state::Target;
        for ms in RATES {
            let (mut s, mut p) = lying_with_video();
            s.listen_film = true;
            draw(&mut s, &mut p, ms, 60);
            assert!(s.listen.film_whole, "{ms:?}");
            // 40 points over a third of a second: not far or fast enough to leave.
            pull(&mut s, &mut p, 1, 40.0, 20, &[16.7]);
            for n in 0..60 {
                draw(&mut s, &mut p, ms, 1);
                assert!(s.listen_film && s.listen.film_whole, "full screen held as it settles, frame {n}, {ms:?}");
                assert!(touched(&s, Target::ListenFilmWake), "a finger catches it again, frame {n}, {ms:?}");
            }
            // Back while it settles leaves it, and only it.
            let (mut s, mut p) = lying_with_video();
            s.listen_film = true;
            draw(&mut s, &mut p, ms, 60);
            pull(&mut s, &mut p, 1, 40.0, 20, &[16.7]);
            draw(&mut s, &mut p, ms, 2);
            assert!(s.dismiss(), "{ms:?}");
            assert!(!s.listen_film, "Back leaves the video, {ms:?}");
        }
    }

    #[test]
    fn back_a_pull_and_the_mouse_leave_full_lyrics_over_the_lying_video() {
        for ms in RATES {
            let moves = (800.0 / ms[0]) as usize;
            let per = [800.0 / moves as f32];
            for id in [1, MOUSE] {
                let (mut s, mut p) = lying_with_video();
                (s.listen_film, s.listen_words) = (true, true);
                draw(&mut s, &mut p, ms, 60);
                assert!(s.listen.film_whole);
                // 200 points at 250 a second, the screen following the finger all the way.
                let (x, y) = (LYING.0 / 2.6 * 0.5, LYING.1 / 2.6 * 0.3);
                s.pointer_down(id, x, y);
                for k in 1..=moves {
                    draw(&mut s, &mut p, &per, 1);
                    s.pointer_move(id, x, y + 200.0 * k as f32 / moves as f32);
                    assert!(s.listen.film_whole, "held under the finger, move {k}, pointer {id}, {ms:?}");
                }
                assert!((s.listen.film_pull - 200.0).abs() < 0.5, "it went with the finger, {ms:?}");
                s.pointer_up(id, y + 200.0);
                assert!(!s.listen_film, "pulled out, pointer {id}, {ms:?}");
                draw(&mut s, &mut p, ms, 120);
                assert!(!s.listen.film_whole, "{ms:?}");
            }
            let (mut s, mut p) = lying_with_video();
            (s.listen_film, s.listen_words) = (true, true);
            draw(&mut s, &mut p, ms, 60);
            assert!(s.dismiss() && s.listen_film && !s.listen_words, "Back puts the words away first, {ms:?}");
            assert!(s.dismiss() && !s.listen_film, "then leaves the video, {ms:?}");
        }
    }

    #[test]
    fn back_a_pull_and_the_mouse_leave_the_lying_player_given_the_screen_with_its_words() {
        for ms in RATES {
            let moves = (800.0 / ms[0]) as usize;
            let per = [800.0 / moves as f32];
            let given = || {
                let (mut s, mut p) = lying_with_video();
                (s.listen_full, s.listen_words) = (true, true);
                draw(&mut s, &mut p, ms, 60);
                (s, p)
            };
            let (mut s, _) = given();
            assert!(s.dismiss() && s.listen_full && !s.listen_words, "Back puts the words away first, {ms:?}");
            assert!(s.dismiss() && !s.listen_full, "then gives the screen back, {ms:?}");
            for id in [1, MOUSE] {
                let (mut s, mut p) = given();
                pull(&mut s, &mut p, id, 200.0, moves, &per);
                assert!(!s.listen_full, "pulled, pointer {id}, {ms:?}");
            }
            // A right click there has no menu to open: it goes Back.
            let (mut s, _) = given();
            s.listen_words = false;
            s.context(LYING.0 / 2.6 * 0.5, LYING.1 / 2.6 * 0.3);
            assert!(!s.listen_full, "a right click, {ms:?}");
        }
    }

    #[test]
    fn ctrl_and_the_wheel_a_trackpad_pinch_and_a_double_click_zoom_the_lying_video() {
        let (mut s, mut p) = lying_with_video();
        let spot = s.listen.film_spot.expect("the video shows on the lying player");
        let (x, y) = (spot.x + spot.w * 0.5, spot.y + spot.h * 0.5);
        s.wheel_mods.ctrl = true;
        s.wheel(x, y, 44.0);
        assert!(s.listen_film, "Ctrl and the wheel up zoom it in");
        draw(&mut s, &mut p, &[16.7], 60);
        assert!(s.listen.film_whole);
        s.wheel(x, y, -44.0);
        assert!(!s.listen_film, "and down out");
        s.wheel_mods.ctrl = false;
        draw(&mut s, &mut p, &[16.7], 60);
        s.pinch(x, y, 0.3);
        assert!(s.listen_film, "a trackpad spread");
        draw(&mut s, &mut p, &[16.7], 60);
        s.pinch(x, y, -0.3);
        assert!(!s.listen_film, "a trackpad pinch");
        draw(&mut s, &mut p, &[16.7], 60);
        let click = |s: &mut State| {
            s.pointer_down(MOUSE, x, y);
            s.pointer_up(MOUSE, y);
            crate::clock::pass(std::time::Duration::from_millis(120));
        };
        click(&mut s);
        click(&mut s);
        assert!(s.listen_film, "a double click zooms in");
        draw(&mut s, &mut p, &[16.7], 60);
        crate::clock::pass(std::time::Duration::from_millis(500));
        click(&mut s);
        click(&mut s);
        assert!(!s.listen_film, "and out");
    }

    /// Where the full-screen video has `t` to touch, its middle.
    fn spot(s: &State, t: crate::state::Target) -> (f32, f32) {
        let r = s.hits.iter().rev().find(|h| h.target == t).unwrap_or_else(|| panic!("{t:?} shows")).rect;
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    #[test]
    fn the_search_over_the_video_spread_full_screen_opens_types_finds_and_closes_snappily() {
        use crate::state::{Key, Mods, Target};
        for ms in RATES {
            let (mut s, mut p) = lying_with_video();
            // Two fingers spread the video over the whole screen, as on the phone.
            let (x, y) = s.listen.film_spot.map(|r| (r.x + r.w * 0.5, r.y + r.h * 0.5)).expect("the video shows");
            s.pointer_down(1, x - 20.0, y);
            s.pointer_down(2, x + 20.0, y);
            for k in 1..=20 {
                let d = 20.0 + 15.0 * k as f32;
                s.pointer_move(1, x - d, y);
                s.pointer_move(2, x + d, y);
                draw(&mut s, &mut p, ms, 1);
            }
            s.pointer_up(1, y);
            s.pointer_up(2, y);
            draw(&mut s, &mut p, ms, 90);
            assert!(s.listen.film_whole, "{ms:?}");
            let was = (s.listen_film, s.listen.film_whole, s.listen_words);
            let tap = |s: &mut State, (x, y): (f32, f32)| {
                s.pointer_down(1, x, y);
                s.pointer_up(1, y);
            };
            // Frames for `t` ms, the time between them taken in turn from `ms`.
            let lasting = |s: &mut State, p: &mut Painter, ms: &[f32], t: f32| {
                let (mut gone, mut k) = (0.0, 0);
                while gone < t {
                    draw(s, p, &ms[k % ms.len()..=k % ms.len()], 1);
                    (gone, k) = (gone + ms[k % ms.len()], k + 1);
                }
            };
            let settle = |s: &mut State, p: &mut Painter, ms: &[f32]| lasting(s, p, ms, 200.0);
            let at = spot(&s, Target::ListenFind);
            tap(&mut s, at);
            settle(&mut s, &mut p, ms);
            assert!(s.film_finding() && s.typing(), "its mark opens it and typing goes to it, {ms:?}");
            assert!(touched(&s, Target::ListenFindBar), "in within 200 ms, {ms:?}");
            // The phone's keyboard hands words whole; a keyboard plugged in, key by key.
            s.type_text("mar");
            s.key(Key::Char('o'), Mods::default());
            s.key(Key::Char('x'), Mods::default());
            s.key(Key::Backspace, Mods::default());
            assert_eq!(s.typed().0, "maro", "{ms:?}");
            s.set_typed("marouli", 7, 7);
            assert_eq!(s.listen.words, "marouli", "{ms:?}");
            // Its answer comes in while the video holds the screen, with no page drawn under it.
            let song = sugar_net::Hit {
                id: "1".into(),
                artist: "Sakis".into(),
                title: "Marouli".into(),
                ..Default::default()
            };
            s.listen.online.found_coming("marouli", vec![song]);
            settle(&mut s, &mut p, ms);
            let row = Target::ListenOnline(super::super::browse::FOUND, 0);
            assert!(touched(&s, row) && !s.listen.online.waiting(), "what it found shows under it, {ms:?}");
            // A right click or a long press on a song offers its menu; Escape takes only the menu.
            let (rx, ry) = spot(&s, row);
            s.context(rx, ry);
            assert!(s.listen.menu.is_some(), "{ms:?}");
            s.key(Key::Escape, Mods::default());
            assert!(s.listen.menu.is_none() && s.film_finding(), "{ms:?}");
            // A touch away closes it in 150 ms, the video left as it was.
            let off = s.listen.bounds;
            tap(&mut s, (off.x + 8.0, off.y + off.h - 8.0));
            assert!(!s.film_finding() && !s.typing(), "{ms:?}");
            lasting(&mut s, &mut p, ms, 150.0);
            assert!(s.listen.film_find.is_none(), "gone within 150 ms, {ms:?}");
            assert_eq!((s.listen_film, s.listen.film_whole, s.listen_words), was, "{ms:?}");
            // Ctrl+S opens it again on the words it had, Escape closes it.
            s.key(Key::Char('s'), Mods { ctrl: true, ..Default::default() });
            settle(&mut s, &mut p, ms);
            assert!(s.film_finding() && touched(&s, Target::ListenFindBar), "{ms:?}");
            assert_eq!(s.typed(), ("marouli".into(), 7, 7), "the caret at the end, {ms:?}");
            s.key(Key::Escape, Mods::default());
            assert!(!s.film_finding() && s.listen.film_whole, "{ms:?}");
        }
    }
}
