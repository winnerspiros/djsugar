//! The song playing, as a page of its own: the cover running out into its colours, its names and words, where it
//! is, the transport, and how songs follow each other. Behind it, what plays next.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::glass::{self, BLACK, FAINT, Mark, NIGHT, Palette, SOFT, TEXT, WHITE, dim, mark, mix};
use super::motion::{BOUNCE, SETTLE, SNAP, key};
use super::{
    INK, K_ART, K_BAR, K_HEART, K_PRESS, K_ROW, K_WORDS, REPEAT_OFF, REPEAT_ONE, SCROLL_QUEUE, blank, cover, press,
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
    Other(String, String, Target),
}

/// How many of the station's songs the queue shows.
const STATION_SHOWN: usize = 30;

/// The song on `live` over `r`. As a `sheet` it is a page pulled up over the rest, to be sent back down; else it
/// is a pane that stays.
pub fn playing(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette, sheet: bool) {
    let foot = mix(pal.foot, NIGHT, 0.5);
    let colour_at = |y: f32| mix(pal.deep, foot, ((y - r.y) / r.h.max(1.0)).clamp(0.0, 1.0));
    p.gradient(r.x, r.y, r.w, r.h, 0.0, pal.deep, foot, 0.0, 0);
    // Behind it all the cover itself, blown up past the page and seen through deep frosted glass, so the page
    // takes on its colours and shapes. One look behind a frame, and only while the page is open.
    if (sheet || s.listen_full)
        && let Some(a) = live.and_then(|d| s.decks[d].loaded.as_ref()).and_then(|l| l.big.as_ref().or(l.art.as_ref()))
    {
        let side = r.w.max(r.h) * 1.15;
        a.draw(p, Rect::new(r.x + (r.w - side) * 0.5, r.y + (r.h - side) * 0.5, side, side), 0.0);
        p.layer();
        p.glass(r.x, r.y, r.w, r.h, 0.0, fade(mix(pal.deep, NIGHT, 0.5), 0x90), fade(BLACK, 0), 1.0);
        p.layer();
        // Melted into the page's own colours at top and foot, so no edge of the picture shows.
        let band = r.h * 0.3;
        p.gradient(r.x, r.y, r.w, band, 0.0, fade(pal.deep, 0xe0), fade(pal.deep, 0), 0.0, 0);
        p.gradient(r.x, r.y + r.h - band * 1.4, r.w, band * 1.4, 0.0, fade(foot, 0), fade(foot, 0xf0), 0.0, 0);
    }
    if sheet {
        touch(
            s,
            Rect::new(r.x, r.y.max(s.listen.bounds.y), r.w, s.listen.bounds.h - (r.y - s.listen.bounds.y)),
            Target::ListenSheet,
        );
    }
    let compact = r.h < 560.0;
    let pad = (r.w * 0.06).clamp(16.0, 30.0);
    let below = if compact { 236.0 } else { 334.0 };
    let top = if sheet { 56.0 } else { pad };
    // Upright on a phone the cover runs edge to edge and out into the page; elsewhere it is a card.
    let bleed = sheet && r.w <= r.h - below;
    let side = if bleed { r.w } else { (r.w - pad * 2.0).min(r.h - below - top - 6.0).max(0.0) };
    let on = live.is_some_and(|d| s.telemetry.decks[d].playing);
    let loaded = live.and_then(|d| s.decks[d].loaded.as_ref().map(|l| (d, l)));
    let (title, artist, gone, total, kind, line) = match loaded {
        Some((d, l)) => {
            let total = l.track.frames.len() as f64 / f64::from(l.track.rate.max(1));
            let gone = s.decks[d].seconds(s.telemetry.decks[d].position).clamp(0.0, total);
            let ext = match &l.entry.source {
                Source::File(f) => f.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default(),
                Source::Sample(_) => "Built in".into(),
            };
            let kind = format!("{ext} \u{b7} {:.1} kHz", f64::from(l.track.rate) / 1000.0);
            let line = l.lyrics.lines.iter().rev().find(|ln| ln.start.is_some_and(|t| t <= gone));
            let line = line.map(|ln| ln.text.clone()).unwrap_or_default();
            (l.entry.title.to_string(), l.entry.artist.to_string(), gone, total, kind, line)
        }
        None => (
            "Nothing playing".into(),
            "Pick a song in the library, or online".into(),
            0.0,
            0.0,
            String::new(),
            String::new(),
        ),
    };
    let has_words = loaded.is_some_and(|(_, l)| !l.lyrics.lines.is_empty());
    let art = if bleed {
        Rect::new(r.x, r.y, side, side)
    } else {
        // The card draws back a little while the song is paused.
        let k = s.listen.springs.from(key(K_ART, 0), 1.0, if on || live.is_none() { 1.0 } else { 0.94 }, SETTLE, 0.001);
        let y = r.y + top + ((r.h - below - top - side) * 0.4).max(0.0);
        glass::scaled(Rect::new(r.x + (r.w - side) * 0.5, y, side, side), k)
    };
    // Slid by a finger, the cover goes with it and fades toward the edge.
    let slid = s.listen.swipe;
    let art = Rect { x: art.x + slid, ..art };
    let radius = if bleed { 0.0 } else { 18.0 };
    if side >= 48.0 {
        if !bleed {
            p.glow(art.x + 6.0, art.y + 16.0, art.w - 12.0, art.h, radius, 34.0, fade(BLACK, 0xa8));
            p.glow(art.x, art.y, art.w, art.h, radius, 46.0, fade(pal.glow, 0x30));
        }
        // With the words open the cover shrinks away into the page, leaving them on its blurred colours alone.
        let open = s.listen.springs.from(key(K_WORDS, 0), 0.0, if s.listen_words { 1.0 } else { 0.0 }, SNAP, 0.002);
        let shown = glass::scaled(art, 1.0 - open * 0.9);
        if open < 0.98 && s.listen_vis && live.is_some() {
            visual(p, s, shown, live.unwrap_or(0), pal, (&line, 1.0 - open));
        } else if open < 0.98 {
            match loaded.and_then(|(_, l)| l.big.as_ref().or(l.art.as_ref())) {
                Some(a) => a.draw(p, shown, radius * (1.0 - open)),
                None => blank(p, shown, radius, &title),
            }
        }
        p.layer();
        if bleed {
            // The cover darkens under the page's head, and its foot melts into the page.
            p.gradient(art.x, art.y, art.w, 96.0, 0.0, fade(BLACK, 0x8c), fade(BLACK, 0), 0.0, 0);
            let melt = side * 0.42;
            let to = colour_at(art.y + side);
            p.gradient(art.x, art.y + side - melt, art.w, melt + 1.0, 0.0, fade(to, 0), to, 0.0, 0);
        }
        // The words fill the page's width over the cover's place, no box round them: the page's own frost is
        // their ground.
        if open > 0.01 {
            let inset = if bleed { 58.0 } else { 0.0 };
            let pane = Rect::new(r.x, art.y + inset, r.w, art.h - inset);
            // Copied while shown: drawing them moves the player's springs, which the deck's song can't be lent across.
            if let Some(d) = live
                && let Some(lines) = s.decks[d].loaded.as_ref().map(|l| l.lyrics.lines.clone())
            {
                let gone = s.decks[d].seconds(s.telemetry.decks[d].position);
                let bpm = s.decks[d].loaded.as_ref().and_then(|l| l.grid.map(|g| g.bpm as f32)).unwrap_or(110.0);
                // Shown together, the pictures fill the words' ground, dimmed for reading, and flare as each word
                // is sung.
                if s.listen_vis {
                    visual(p, s, pane, d, pal, ("", 0.0));
                    p.rect(pane.x, pane.y, pane.w, pane.h, 0.0, fade(BLACK, (0x70 as f32 * open) as u32));
                }
                sung(p, s, pane, &lines, gone, pal, (open, bpm));
            }
        }
    }
    // Open, a touch anywhere on the words folds them away; shut, the cover is touched.
    if sheet && live.is_some() {
        if s.listen_words {
            touch(s, Rect::new(r.x, art.y, r.w, art.h), Target::ListenWords);
        } else {
            touch(s, Rect { x: art.x - slid, ..art }, Target::ListenCover);
        }
    }
    if sheet {
        let y = r.y + 30.0;
        round(p, s, (r.x + pad + 20.0, y), 20.0, 0x26, key(K_PRESS, 10), Target::ListenClose);
        mark(p, Mark::Down, (r.x + pad + 20.0, y), 9.0, TEXT);
        centred(
            p,
            Rect::new(r.x + 80.0, y - 10.0, r.w - 160.0, 20.0),
            Style::new(11.0, Weight::Bold, SOFT),
            "NOW PLAYING",
        );
        round(p, s, (r.x + r.w - pad - 20.0, y), 20.0, 0x26, key(K_PRESS, 11), Target::ListenQueue);
        mark(p, Mark::Queue, (r.x + r.w - pad - 20.0, y), 9.0, TEXT);
    }
    let (x, w) = (r.x + pad, r.w - pad * 2.0);
    // Everything under the cover hangs from the page's foot, so the cover takes what room is left.
    let under = art.y + art.h - if bleed { 26.0 } else { 0.0 } + if compact { 6.0 } else { 14.0 };
    // On a long page what room is left over is shared out above the names and below the last button.
    let mut y = under.max(r.y + r.h - below - (r.y + r.h - below - under).max(0.0) * 0.55);
    let big = if compact { 19.0 } else { 24.0 };
    p.text_in(x, y + big, w - 58.0, Style::new(big, Weight::Bold, TEXT), &title);
    p.text_in(x, y + big + 23.0, w - 58.0, Style::new(14.5, Weight::Regular, SOFT), &artist);
    y += big + 34.0;
    if !compact {
        // The line being sung; a tap on it opens the words in full over the cover, and another folds them away.
        if !line.is_empty() {
            let k =
                1.0 - s.listen.springs.from(key(K_WORDS, 1), 0.0, if s.listen_words { 1.0 } else { 0.0 }, SNAP, 0.002);
            if k > 0.01 {
                p.text_in(x, y + 17.0, w, Style::new(14.0, Weight::Semibold, dim(pal.lit, k)), &line);
            }
        }
        if has_words {
            touch(s, Rect::new(x, y - 4.0, w, 30.0), Target::ListenWords);
        }
        y += 30.0;
    }
    // Where the song is: a bar that thickens under a finger.
    let bar = Rect::new(x, y, w, 24.0);
    let held = live.is_some_and(|d| s.pressed(Target::Overview(d)));
    let thick = s.listen.springs.from(key(K_BAR, 0), 4.0, if held { 10.0 } else { 4.0 }, SNAP, 0.05);
    let by = bar.y + 12.0 - thick * 0.5;
    p.rect(bar.x, by, bar.w, thick, thick * 0.5, fade(WHITE, 0x34));
    if total > 0.0 {
        let k = (gone / total) as f32;
        p.rect(bar.x, by, (bar.w * k).max(thick), thick, thick * 0.5, WHITE);
        // A knob of light at the head, swelling and glowing under the finger.
        let (kx, ky) = (bar.x + bar.w * k, bar.y + 12.0);
        let knob = thick * 0.9 + 2.0;
        p.glow(
            kx - knob,
            ky - knob,
            knob * 2.0,
            knob * 2.0,
            knob,
            knob * 1.6,
            fade(pal.lit, if held { 0x90 } else { 0x40 }),
        );
        p.disc(kx, ky, knob, WHITE, WHITE);
        if let Some(d) = live {
            touch(s, bar, Target::Overview(d));
        }
    }
    let times = Style::new(11.5, Weight::Semibold, SOFT);
    p.text(x, bar.y + 39.0, times, &mmss(gone as f32));
    let end = mmss(total as f32);
    p.text(x + w - p.text_width(times, &end), bar.y + 39.0, times, &end);
    // Between the times: how songs pass into each other.
    let mixes = s.settings.on(Opt::ListenMix);
    let label = if mixes { "Automix" } else { "Crossfade" };
    let st = Style::new(11.5, Weight::Semibold, if mixes { pal.lit } else { SOFT });
    let cw = p.text_width(st, label) + 40.0;
    let chip = Rect::new(x + (w - cw) * 0.5, bar.y + 22.0, cw, 26.0);
    if s.pressed(Target::Cycle(Opt::ListenMix)) {
        glass::film(p, chip, 13.0, 0x24, 1.0);
    }
    mark(p, Mark::Wave, (chip.x + 15.0, chip.y + 13.0), 6.0, st.colour);
    p.text(chip.x + 28.0, chip.y + 17.0, st, label);
    touch(s, chip, Target::Cycle(Opt::ListenMix));
    // The transport, play large and white in the middle.
    let rad = if compact { 28.0 } else { 36.0 };
    let (cx, cy) = (x + w * 0.5, bar.y + if compact { 52.0 } else { 62.0 } + rad);
    let size = press(s, key(K_PRESS, 13), Target::ListenToggle);
    p.glow(cx - rad, cy - rad + 6.0, rad * 2.0, rad * 2.0, rad, 18.0, fade(BLACK, 0x70));
    p.disc(cx, cy, rad * size, WHITE, WHITE);
    mark(
        p,
        if on { Mark::Pause } else { Mark::Play },
        (cx + if on { 0.0 } else { rad * 0.06 }, cy),
        rad * 0.36 * size,
        INK,
    );
    touch(s, Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), Target::ListenToggle);
    let reach = (w * 0.3).min(118.0);
    for (dir, m, t, n) in [(-1.0, Mark::Prev, Target::ListenPrev, 14), (1.0, Mark::Next, Target::ListenNext, 15)] {
        let c = (cx + dir * reach, cy);
        let size = round(p, s, c, 26.0, 0x16, key(K_PRESS, n), t);
        mark(p, m, c, 13.0 * size, TEXT);
    }
    // Under it, a pill of glass: the order songs come in, whether they come round again, a heart, and sleep.
    let ph = if compact { 44.0 } else { 52.0 };
    let pw = w.min(340.0);
    let pill = Rect::new(x + (w - pw) * 0.5, cy + rad + if compact { 12.0 } else { 22.0 }, pw, ph);
    glass::pane(p, pill, ph * 0.5, pal.glow, 1.0);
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
        if lit && t != Target::ListenLike {
            p.disc(c.0, b.y + b.h - 7.0, 1.6, colour, colour);
        }
        if n > 0 {
            p.rect(b.x, b.y + 13.0, 1.0, b.h - 26.0, 0.0, fade(WHITE, 0x18));
        }
        touch(s, b, t);
    }
    if !compact {
        let left = s.listen.sleep.map(|(at, _)| at.saturating_duration_since(std::time::Instant::now()).as_secs());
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
        p.disc(c.0, c.1, 19.0, fade(WHITE, 0x14), fade(WHITE, 0x08));
        mark(p, if s.listen_full { Mark::Shrink } else { Mark::Expand }, c, 8.0, TEXT);
        touch(s, b, Target::ListenFull);
    }
}

/// The words of the song over its cover: the line being sung large and lit, held a little above the middle and
/// carried on as the song goes; those sung and to come smaller and dimmer the farther they are. Long lines wrap.
/// Words with no times are shown from the top, all alike.
fn sung(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    lines: &[djsugar_engine::lyrics::Line],
    gone: f64,
    pal: Palette,
    (open, bpm): (f32, f32),
) {
    let pad = 28.0;
    let w = r.w - pad * 2.0;
    if lines.is_empty() || w < 80.0 {
        centred(p, r, Style::new(15.0, Weight::Semibold, dim(SOFT, open)), "No words for this song");
        return;
    }
    let timed = lines.iter().any(|l| l.start.is_some());
    let now = if timed { lines.iter().rposition(|l| l.start.is_some_and(|t| t <= gone)) } else { None };
    let (big, small) = (21.0, 17.0);
    // Each line's wrapped rows and its height, laid out from 0.
    let mut tops = Vec::with_capacity(lines.len());
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(lines.len());
    let mut y = 0.0;
    for (i, l) in lines.iter().enumerate() {
        let size = if Some(i) == now { big } else { small };
        let style = Style::new(size, Weight::Bold, TEXT);
        let mut wrapped: Vec<String> = Vec::new();
        for word in l.text.split_whitespace() {
            match wrapped.last_mut() {
                Some(row) if p.text_width(style, &format!("{row} {word}")) <= w => {
                    row.push(' ');
                    row.push_str(word);
                }
                _ => wrapped.push(word.to_owned()),
            }
        }
        tops.push(y);
        // An empty line is a breath between verses.
        y += if wrapped.is_empty() { small * 0.8 } else { wrapped.len() as f32 * size * 1.25 + 12.0 };
        rows.push(wrapped);
    }
    // The line sung sits two fifths down; the list glides there as it moves on.
    let aim = now.map_or(-24.0, |i| tops[i] - r.h * 0.4 + big);
    let at = s.listen.springs.px(key(K_WORDS, 2), aim, SNAP);
    let fade_in = 36.0;
    for (i, wrapped) in rows.iter().enumerate() {
        // The line sung swells in and the one before eases back, each in its own time.
        let grow =
            s.listen.springs.unit(key(K_WORDS, 10 + (i % 4000) as u32), if Some(i) == now { 1.0 } else { 0.0 }, SNAP);
        let size = small + (big - small) * grow.clamp(0.0, 1.0);
        let far = now.map_or(0.0, |n| (i as f32 - n as f32).abs());
        let colour = match now {
            Some(n) if n == i => WHITE,
            Some(n) if i < n => dim(TEXT, 0.4),
            _ => mix(TEXT, pal.lit, 0.25),
        };
        // Always a little afloat, as if the words rode the music.
        let mut row_y = r.y + tops[i] - at + (gone as f32 * 1.3 + i as f32 * 0.7).sin() * 1.5;
        // The line sung goes word by word: each rises into place and lights as it comes, by the lyrics' own word
        // times, or spread across the line when they have none.
        if Some(i) == now {
            let l = &lines[i];
            let how = Kinetic::pick(lines, i, bpm);
            let from = l.start.unwrap_or(0.0);
            let until = l.end.or_else(|| lines.get(i + 1).and_then(|n| n.start)).unwrap_or(from + 4.0).max(from + 0.5);
            let count = wrapped.iter().map(|r| r.split_whitespace().count()).sum::<usize>().max(1);
            let time = |n: usize| l.words.get(n).map_or(from + (until - from) * n as f64 / count as f64, |w| w.start);
            let mut n = 0;
            for row in wrapped {
                row_y += size * 1.25;
                if row_y < r.y + size || row_y > r.y + r.h - 6.0 {
                    n += row.split_whitespace().count();
                    continue;
                }
                let edge = ((row_y - r.y - size) / fade_in).min((r.y + r.h - 6.0 - row_y) / fade_in).clamp(0.0, 1.0);
                let style = Style::new(size, Weight::Bold, WHITE);
                let tw = p.text_width(style, row).min(w);
                p.glow(
                    r.x + pad,
                    row_y - size,
                    tw,
                    size * 1.1,
                    size * 0.5,
                    size * 1.4,
                    fade(pal.lit, (0x30 as f32 * open * edge) as u32),
                );
                let mut x = r.x + pad;
                for word in row.split_whitespace() {
                    let k = (((gone - time(n)) / 0.22) as f32).clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - k) * (1.0 - k) * (1.0 - k);
                    let colour = dim(mix(dim(TEXT, 0.5), WHITE, ease), open * edge);
                    let ww = p.text_width(style, word);
                    let (dx, dy, grow) = kinetic(how, ease, n, size);
                    let big = Style::new(size * grow, Weight::Bold, colour);
                    let at = (x + ww * 0.5 * (1.0 - grow) + dx, row_y + dy);
                    if how == Kinetic::Flow {
                        // Along a wave that rolls with the song, each word growing out of the last.
                        let (amp, f, ph) = (size * 0.45, 0.018, gone as f32 * 1.6);
                        let y0 = at.1;
                        let x0 = at.0;
                        let wave = move |gx: f32| {
                            let xx = x0 + gx;
                            let th = xx * f + ph;
                            ((xx, y0 + amp * th.sin()), (amp * f * th.cos()).atan())
                        };
                        p.text_along(big, word, wave);
                    } else if how == Kinetic::Letters {
                        // Letter by letter across the word's own time.
                        let mut lx = at.0;
                        let all = word.chars().count().max(1) as f32;
                        for (c, ch) in word.chars().enumerate() {
                            let lk = (k * all * 1.6 - c as f32 * 0.6).clamp(0.0, 1.0);
                            let s = ch.to_string();
                            p.text(
                                lx,
                                at.1 + (1.0 - lk) * size * 0.4,
                                Style::new(size, Weight::Bold, dim(colour, lk.max(0.15))),
                                &s,
                            );
                            lx += p.text_width(style, &s);
                        }
                    } else {
                        p.text(at.0, at.1, big, word);
                    }
                    x += p.text_width(style, &format!("{word} "));
                    n += 1;
                }
            }
            continue;
        }
        for row in wrapped {
            row_y += size * 1.25;
            if row_y < r.y + size || row_y > r.y + r.h - 6.0 {
                continue;
            }
            // Rows fade out toward the pane's top and foot, and the farther from the line sung, the fainter.
            let edge = ((row_y - r.y - size) / fade_in).min((r.y + r.h - 6.0 - row_y) / fade_in).clamp(0.0, 1.0);
            let a = open * edge * (1.0 - far * 0.18).max(0.3);
            p.text_in(r.x + pad, row_y, w, Style::new(size, Weight::Bold, dim(colour, a)), row);
        }
    }
}

/// What plays next, as a sheet drawn up over `r`, `k` of the way there: the song playing, then the songs lined
/// up after it; touched, a song plays now.
pub fn queue(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette, k: f32) {
    const ROW: f32 = 58.0;
    const HEAD: f32 = 96.0;
    p.rect(r.x, r.y, r.w, r.h, 0.0, dim(fade(BLACK, 0x96), k));
    touch(s, r, Target::ListenQueue);
    let rise = r.h * 0.1;
    let sheet = Rect::new(r.x, r.y + rise + (1.0 - k) * r.h, r.w, r.h - rise);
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
    let now = live.and_then(|d| s.listen_index(d));
    let next = s.listen_upcoming(40);
    let on = live.is_some_and(|d| s.telemetry.decks[d].playing);
    // What plays now, the song lined up on the other deck, the songs asked for next in the order asked, then
    // the list's own and the station's.
    let station: Vec<(String, String)> = if s.listen.radio {
        s.listen.station.iter().take(STATION_SHOWN).map(|h| (h.title.clone(), h.artist.clone())).collect()
    } else {
        Vec::new()
    };
    let mut lines: Vec<Line> = now.map(Line::Song).into_iter().collect();
    lines.extend(next.first().map(|&i| Line::Song(i)));
    for (m, u) in s.listen.up_next.iter().enumerate() {
        let (title, by) = match u {
            crate::listen::Up::Track(i) => s.entries.get(*i as usize).map_or_else(Default::default, |e| {
                (e.title.to_string(), if e.artist.is_empty() { &e.folder } else { &e.artist }.to_string())
            }),
            crate::listen::Up::Hit(h, _) => (h.title.clone(), h.artist.clone()),
        };
        lines.push(Line::Other(title, by, Target::ListenQueued(m as u16)));
    }
    lines.extend(next.iter().skip(1).map(|&i| Line::Song(i)));
    for (m, (title, by)) in station.iter().enumerate() {
        lines.push(Line::Other(title.clone(), by.clone(), Target::ListenStation(m as u16)));
    }
    let at = s.listen.scroll[SCROLL_QUEUE].at;
    let clock = s.listen.springs.clock;
    for (n, line) in lines.iter().enumerate() {
        let y = list.y + 4.0 + n as f32 * ROW - at;
        if y + ROW < list.y || y > r.y + r.h {
            continue;
        }
        let first = n == 0 && now.is_some();
        let t = match line {
            Line::Song(i) => Target::ListenSong(*i),
            Line::Other(_, _, t) => *t,
        };
        let size = if first {
            1.0
        } else {
            s.listen.springs.from(key(K_ROW, n as u32), 1.0, if s.pressed(t) { 0.97 } else { 1.0 }, SNAP, 0.001)
        };
        let row = glass::scaled(Rect::new(sheet.x + 10.0, y, sheet.w - 20.0, ROW - 4.0), size);
        if first {
            glass::film(p, row, 14.0, 0x1c, 1.0);
        }
        let art = Rect::new(row.x + 8.0, row.y + 6.0, row.h - 12.0, row.h - 12.0);
        let (title, by) = match line {
            Line::Song(i) => {
                cover(p, s, *i, art, 9.0);
                let Some(e) = s.entries.get(*i as usize) else { continue };
                (e.title.to_string(), if e.artist.is_empty() { &e.folder } else { &e.artist }.to_string())
            }
            Line::Other(title, by, _) => {
                blank(p, art, 9.0, title);
                (title.clone(), by.clone())
            }
        };
        let tx = row.x + row.h + 6.0;
        let tw = row.x + row.w - tx - if first { 44.0 } else { 12.0 };
        let weight = if first { Weight::Bold } else { Weight::Semibold };
        p.text_in(tx, row.y + 23.0, tw, Style::new(14.5, weight, TEXT), &title);
        p.text_in(tx, row.y + 41.0, tw, Style::new(12.0, Weight::Regular, SOFT), &by);
        if first {
            glass::bars(p, (row.x + row.w - 24.0, row.y + row.h * 0.5), clock, on, pal.lit);
        } else if y + ROW * 0.5 > list.y && y + ROW < r.y + r.h - 84.0 {
            touch(s, row, t);
        }
    }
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
    } else if !station.is_empty() {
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
    let cy = r.y + r.h - 20.0 - ch + (1.0 - k) * r.h;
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
    glass::pane(p, close, ch * 0.5, pal.glow, 1.0);
    let c = (close.x + ch * 0.5, close.y + ch * 0.5);
    let size = round(p, s, c, 22.0, 0, key(K_PRESS, 34), Target::ListenQueue);
    mark(p, Mark::Close, c, 8.5 * size, TEXT);
}

/// How the words of the line sung come in, chosen line by line from the song's pace and whether the line comes back,
/// as a chorus does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kinetic {
    /// Rising softly into place.
    Stack,
    /// In from the right along the line.
    Slide,
    /// Swelling from large down to size.
    Zoom,
    /// Letter by letter.
    Letters,
    /// Gathered from scattered places.
    Scatter,
    /// Riding a rolling wave, the words bent along it.
    Flow,
}

impl Kinetic {
    fn pick(lines: &[djsugar_engine::lyrics::Line], i: usize, bpm: f32) -> Self {
        let text = lines[i].text.trim().to_lowercase();
        let again = lines.iter().filter(|l| l.text.trim().to_lowercase() == text).count() > 1;
        // Lines that come back hit hardest; otherwise the pace picks a family and the line's place varies it.
        let seed = text.bytes().fold(i as u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        let fast = bpm >= 118.0;
        match (again, fast, seed % 3) {
            (true, true, _) => Self::Zoom,
            (true, false, _) => Self::Slide,
            (false, true, 0) if seed % 2 == 0 => Self::Flow,
            (false, true, 0) => Self::Scatter,
            (false, true, 1) => Self::Zoom,
            (false, true, _) => Self::Stack,
            (false, false, 0) => Self::Letters,
            (false, false, 1) if seed % 2 == 0 => Self::Flow,
            (false, false, 1) => Self::Slide,
            (false, false, _) => Self::Stack,
        }
    }
}

/// Where word `n` of the line sung is drawn from its place, and how large, `ease` of the way in.
fn kinetic(how: Kinetic, ease: f32, n: usize, size: f32) -> (f32, f32, f32) {
    let rest = 1.0 - ease;
    match how {
        Kinetic::Stack | Kinetic::Letters | Kinetic::Flow => (0.0, rest * size * 0.3, 1.0),
        Kinetic::Slide => (rest * size * 1.6, 0.0, 1.0),
        Kinetic::Zoom => (0.0, 0.0, 1.0 + rest * 0.6),
        Kinetic::Scatter => {
            let a = n as f32 * 2.399;
            (a.cos() * rest * size * 2.0, a.sin() * rest * size * 1.4, 1.0)
        }
    }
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

/// The pictures the GPU can draw: a tunnel, smoke, a kaleidoscope, curtains of light, rays, and a field of cells.
const TUNNEL: u32 = 0;
const SMOKE: u32 = 1;
const KALEIDO: u32 = 2;
const CURTAINS: u32 = 3;
const RAYS: u32 = 4;
const CELLS: u32 = 5;

/// How a song is drawn this run: the genre, pace and loudness pick pictures that suit, the run and the song pick
/// among them, and the same dice give the finish, the variation, the speed and the colours' order.
fn look_for(s: &State, l: &crate::state::Loaded) -> ((u32, u32), f32, f32, [u8; 3]) {
    let artist = l.entry.artist.to_lowercase();
    let genre = s
        .genres
        .iter()
        .find(|(_, who)| who.iter().any(|w| artist.contains(&w.to_lowercase())))
        .map(|(g, _)| g.to_lowercase())
        .unwrap_or_default();
    let bpm = l.grid.map_or(110.0, |g| g.bpm as f32);
    let loud = l.detail.iter().step_by(16).map(|b| u32::from(b[1])).sum::<u32>() as f32
        / (l.detail.len() / 16).max(1) as f32
        / 255.0;
    let has = |gs: &[&str]| gs.iter().any(|g| genre.contains(g));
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
    let mut x =
        l.entry.title.bytes().chain(l.entry.artist.bytes()).fold(run_seed(), |h, b| h.wrapping_mul(31) ^ u32::from(b))
            | 1;
    for _ in 0..3 {
        roll(&mut x);
    }
    let family: &[u32] = if hard || (!soft && bpm >= 124.0 && loud > 0.45) {
        &[TUNNEL, RAYS, CELLS, KALEIDO]
    } else if soft || bpm < 96.0 {
        &[SMOKE, CURTAINS, KALEIDO]
    } else {
        &[SMOKE, KALEIDO, RAYS, CURTAINS, CELLS, TUNNEL]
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

/// The music drawn in place of the cover by the GPU, in this run's look for the song, tinted from its cover, the
/// line sung across it. Its levels are the bands found when the song was loaded, eased over a few moments, so
/// nothing is listened to while it draws, and the whole picture is one shape.
fn visual(p: &mut Painter, s: &State, r: Rect, d: usize, pal: Palette, (line, cover): (&str, f32)) {
    let Some(l) = s.decks[d].loaded.as_ref() else { return };
    let (look, seed, speed, order) = look_for(s, l);
    let pos = s.telemetry.decks[d].position.max(0.0);
    let secs = (pos / f64::from(l.track.rate.max(1))) as f32;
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
        let len = g.beat_frames(l.track.rate);
        (1.0 - ((pos - g.first_beat) / len).rem_euclid(1.0) as f32).powi(4)
    });
    // Each word sung flares the picture as a beat does.
    let gone = s.decks[d].seconds(pos);
    let word = l
        .lyrics
        .lines
        .iter()
        .flat_map(|ln| ln.words.iter().map(|w| w.start).chain(ln.start))
        .filter(|&t| t <= gone)
        .fold(f64::MIN, f64::max);
    let beat = beat.max(((-(gone - word) * 6.0).exp() as f32) * 0.8);
    let hues = [pal.lit, pal.glow, mix(pal.glow, WHITE, 0.45)];
    let colours = order.map(|i| hues[usize::from(i)]);
    p.scene((r.x, r.y, r.w, r.h), 22.0, look, seed, secs * speed, [lv[0], lv[1], lv[2], beat], colours);
    // The cover floats in the middle of the pictures that have one.
    if cover > 0.5 && matches!(look.0, TUNNEL | RAYS) && seed > 0.35 {
        let side = r.w.min(r.h) * (0.16 + lv[0] * 0.03 + beat * 0.015);
        let core = Rect::new(r.x + r.w * 0.5 - side, r.y + r.h * 0.5 - side, side * 2.0, side * 2.0);
        if let Some(art) = l.big.as_ref().or(l.art.as_ref()) {
            p.glow(core.x, core.y, core.w, core.h, side, side * 0.5, fade(BLACK, 0x90));
            art.draw(p, core, side);
        }
    }
    if !line.is_empty() {
        let st = Style::new((r.w.min(r.h) * 0.06).clamp(14.0, 26.0), Weight::Bold, fade(WHITE, 0xf0));
        let w = p.text_width(st, line).min(r.w - 24.0);
        p.glow(r.x + r.w * 0.5 - w * 0.5 - 10.0, r.y + r.h - 48.0, w + 20.0, 36.0, 18.0, 16.0, fade(BLACK, 0x70));
        p.text_in(r.x + r.w * 0.5 - w * 0.5, r.y + r.h - 22.0, r.w - 24.0, st, line);
    }
}
