//! Before a song plays: the card while it gets ready (fetched, loaded, its voice taken out, its words timed, its
//! tune read), the choice when the voice will not come out, and the count in on the song's beat.

use std::sync::atomic::Ordering;

use sugar_layout::Rect;
use sugar_ui::{Painter, Weight};

use super::look::*;
use super::{Lead, Sing, Tap, Words, count_at};
use crate::state::State;
use crate::sugar::fade;

/// A step of getting ready: done, under way (with how far, when known), or still to come.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Done,
    Now(Option<f32>),
    Later,
}

/// Whose cover the card shows: the song being sung, or a streamed song's picture by its ID.
enum Face {
    Sung,
    Hit(String),
}

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    let Some(g) = &s.games.karaoke.sing else { return fetching(p, s, r) };
    match g.lead.clone() {
        Lead::Counting { from, beat, .. } => count(p, s, r, crate::clock::elapsed(from).as_secs_f64(), beat),
        Lead::Stuck(why) => {
            let (title, artist) = (g.title.clone(), g.artist.clone());
            shade(p, s, r, 0xd8);
            stuck(p, s, r, (&title, &artist), &why);
        }
        Lead::Getting { split, out, .. } => {
            let d = g.deck;
            let loaded = !s.decks[d].loading && s.decks[d].loaded.is_some();
            let voice = match (split >= 1.0, loaded) {
                (true, _) => Step::Done,
                (false, true) => Step::Now(Some(split)),
                _ => Step::Later,
            };
            let mut steps = vec![("Loading the song", if loaded { Step::Done } else { Step::Now(None) })];
            steps.push(("Taking the voice out", voice));
            if !g.from_file {
                let words = match (out.is_some(), g.words_are == Words::Timing) {
                    (true, true) => Step::Now(None),
                    (true, false) => Step::Done,
                    _ => Step::Later,
                };
                steps.push(("Timing the words", words));
                let tune = match (&g.melody, out.is_some()) {
                    (Some(_), _) => Step::Now(Some(f32::from(g.reading.load(Ordering::Relaxed)) / 100.0)),
                    (None, true) => Step::Done,
                    _ => Step::Later,
                };
                steps.push(("Reading the tune", tune));
            }
            let (title, artist) = (g.title.clone(), g.artist.clone());
            shade(p, s, r, 0xd8);
            getting(p, s, r, (&title, &artist), Face::Sung, &steps);
        }
    }
}

/// A streamed song coming down: its picture, and how much of it is here.
fn fetching(p: &mut Painter, s: &mut State, r: Rect) {
    let Some((id, title, _)) = s.games.karaoke.fetch.clone() else { return };
    let artist = s.hub.apart.hits.iter().find(|h| h.id == id).map_or_else(String::new, |h| h.artist.clone());
    let done = s.hub.fetching.iter().find(|f| f.0 == id).map_or(0.0, |f| f.2);
    let steps = [
        ("Downloading", Step::Now(Some(done))),
        ("Loading the song", Step::Later),
        ("Taking the voice out", Step::Later),
        ("Reading the tune", Step::Later),
    ];
    shade(p, s, r, 0xd8);
    getting(p, s, r, (&title, &artist), Face::Hit(id), &steps);
}

/// The stage dimmed under the card, with the way back in the corner.
fn shade(p: &mut Painter, s: &mut State, r: Rect, a: u32) {
    p.layer();
    p.rect(r.x, r.y, r.w, r.h, 0.0, fade(GROUND, a));
    round(p, s, Rect::new(r.x + 4.0, r.y + 2.0, TOUCH, TOUCH), Tap::Cancel, |p, c| chevron_left(p, c, 9.0, INK));
}

/// The card's room: beside the cover when the screen is wide and low, under it otherwise.
fn room(r: Rect, tall: f32) -> (Rect, bool) {
    let side = r.w > r.h * 1.25 && r.h < tall + 80.0;
    let (w, h) =
        if side { ((r.w - 120.0).min(640.0), (r.h - 24.0).min(300.0)) } else { ((r.w - 32.0).min(440.0), tall) };
    (Rect::new(r.x + (r.w - w) * 0.5, r.y + ((r.h - h) * 0.45).max(12.0), w, h), side)
}

/// The cover, and the names beside or under it; gives the place the rest of the card goes.
fn head(p: &mut Painter, s: &mut State, c: Rect, side: bool, (title, artist): (&str, &str), face: &Face) -> Rect {
    let cs = if side { (c.h - 48.0).min(180.0) } else { 112.0 };
    let cover_r = if side {
        Rect::new(c.x + 24.0, c.y + (c.h - cs) * 0.5, cs, cs)
    } else {
        Rect::new(c.x + (c.w - cs) * 0.5, c.y + 22.0, cs, cs)
    };
    p.glow(cover_r.x, cover_r.y + 10.0, cs, cs, 14.0, 22.0, fade(GROUND, 0xb0));
    match face {
        Face::Sung => sung_cover(p, s, cover_r, 14.0),
        Face::Hit(id) => match s.hub.apart.thumbs.get(id) {
            Some(art) => art.draw(p, cover_r, 14.0),
            None => cover(p, cover_r, 14.0, title),
        },
    }
    let text = if side {
        Rect::new(cover_r.x + cs + 24.0, c.y + 22.0, c.w - cs - 72.0, c.h - 44.0)
    } else {
        Rect::new(c.x + 24.0, cover_r.y + cs + 16.0, c.w - 48.0, c.h - cs - 54.0)
    };
    let (ts, as_) = (st(21.0, Weight::Bold, INK), st(13.0, Weight::Regular, MUTED));
    if side {
        p.text_in(text.x, text.y + 20.0, text.w, ts, title);
        p.text_in(text.x, text.y + 42.0, text.w, as_, artist);
    } else {
        centred(p, Rect::new(text.x, text.y, text.w, 28.0), ts, title);
        centred(p, Rect::new(text.x, text.y + 26.0, text.w, 20.0), as_, artist);
    }
    Rect::new(text.x, text.y + 62.0, text.w, text.h - 62.0)
}

/// Getting the song ready: each step done, under way with its bar and share, or to come.
fn getting(p: &mut Painter, s: &mut State, r: Rect, names: (&str, &str), face: Face, steps: &[(&str, Step)]) {
    let (c, side) = room(r, 210.0 + 32.0 * steps.len() as f32 + 34.0);
    card(p, c, 20.0);
    let rest = head(p, s, c, side, names, &face);
    let frame = s.games.karaoke.frame;
    let mut y = rest.y + 10.0;
    for &(label, step) in steps {
        let x = rest.x + 8.0;
        match step {
            Step::Done => check(p, (x, y - 4.0), 12.0, OK),
            Step::Now(_) => spinner(p, (x, y - 4.0), 6.0, frame, PINK),
            Step::Later => p.arc(x, y - 4.0, 6.0, 1.5, 0.0, 1.0, DIMMER),
        }
        let ink = match step {
            Step::Now(_) => INK,
            Step::Done => MUTED,
            Step::Later => DIMMER,
        };
        p.text(x + 20.0, y + 1.0, st(14.0, Weight::Regular, ink), label);
        if let Step::Now(Some(k)) = step {
            let pct = format!("{:.0}%", (k * 100.0).floor());
            let ps = st(14.0, Weight::Bold, INK);
            p.text(rest.x + rest.w - p.text_width(ps, &pct), y + 1.0, ps, &pct);
            y += 16.0;
            let bar = Rect::new(rest.x, y, rest.w, 5.0);
            p.rect(bar.x, bar.y, bar.w, bar.h, 2.5, RAISE2);
            if k > 0.0 {
                across(p, Rect::new(bar.x, bar.y, (bar.w * k.min(1.0)).max(5.0), bar.h), 2.5, PINK, MAGENTA);
            }
        }
        y += 32.0;
    }
    let sub = "Nothing plays until the voice is out.";
    p.text_in(rest.x, (c.y + c.h - 18.0).max(y - 6.0), rest.w, st(11.5, Weight::Regular, DIMMER), sub);
}

/// The voice would not come out: why, then sing with it in, or go back.
fn stuck(p: &mut Painter, s: &mut State, r: Rect, names: (&str, &str), why: &str) {
    let (c, side) = room(r, 380.0);
    card(p, c, 20.0);
    let rest = head(p, s, c, side, names, &Face::Sung);
    p.text_in(rest.x, rest.y + 8.0, rest.w, st(15.0, Weight::Bold, GOLD), "The voice is not out");
    p.text_in(rest.x, rest.y + 30.0, rest.w, st(13.0, Weight::Regular, MUTED), why);
    let bh = TOUCH;
    let by = (c.y + c.h - 20.0 - bh * 2.0 - 10.0).max(rest.y + 46.0);
    primary(p, s, Rect::new(rest.x, by, rest.w, bh), "Sing with original vocals", Tap::Original);
    ghost(p, s, Rect::new(rest.x, by + bh + 10.0, rest.w, bh), "Back", Tap::Cancel);
}

/// The count in: each number grows in, settles and fades on its beat, the first line shown under it and the
/// singers' microphones heard.
fn count(p: &mut Painter, s: &mut State, r: Rect, secs: f64, beat: f64) {
    let Some((n, k)) = count_at(secs, beat) else { return };
    let calm = s.settings.on(crate::settings::Opt::Calm);
    let Some(g) = &s.games.karaoke.sing else { return };
    let line = first_line(g);
    let levels: Vec<(f32, u32)> = g.parts.iter().map(|p| (p.level, p.colour)).collect();
    shade(p, s, r, 0xe8);
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.42);
    let px = (r.w.min(r.h) * if r.h < 520.0 { 0.26 } else { 0.34 }).clamp(80.0, 240.0);
    // In quickly from larger, held, then out: eased so the beat lands as the number settles.
    let grow = 1.0 - (1.0 - (k / 0.3).min(1.0)).powi(3);
    let scale = if calm { 1.0 } else { 1.4 - 0.4 * grow };
    let alpha = if k < 0.12 {
        k / 0.12
    } else if k > 0.7 {
        (1.0 - k) / 0.3
    } else {
        1.0
    };
    let a = (alpha.clamp(0.0, 1.0) * 255.0) as u32;
    let ring = px * 0.78;
    p.glow(cx - ring, cy - ring, ring * 2.0, ring * 2.0, ring, ring * 0.6, fade(PINK, a * 5 / 16));
    p.arc(cx, cy, ring, 3.0, 0.0, 1.0, fade(WHITE, 0x1a));
    p.arc(cx, cy, ring, 5.0, 0.0, 1.0 - k, fade(PINK, a));
    let style = st(px * scale, Weight::Bold, fade(WHITE, a));
    let label = n.to_string();
    let w = p.text_width(style, &label);
    p.text(cx - w * 0.5, cy + style.px * 0.36, style, &label);
    centred(p, Rect::new(r.x, cy - ring - 34.0, r.w, 20.0), st(13.0, Weight::Bold, MUTED), "GET READY TO SING");
    let mut y = cy + ring + 40.0;
    if let Some(text) = line {
        let ls = st((r.w / 22.0).clamp(18.0, 30.0), Weight::Bold, INK);
        centred(p, Rect::new(r.x + 16.0, y - ls.px, r.w - 32.0, ls.px * 1.2), ls, &text);
        y += ls.px + 18.0;
    }
    // The microphones are open: each singer's level, so a voice shows before the song starts.
    let mw = 14.0 + 10.0 * levels.len() as f32;
    let mx = cx - (mw + 60.0) * 0.5;
    mic(p, (mx + 6.0, y), 8.0, MUTED);
    for (i, (level, colour)) in levels.iter().enumerate() {
        let h = 18.0;
        let lit = (level * 8.0).clamp(0.08, 1.0);
        let x = mx + 20.0 + i as f32 * 10.0;
        p.rect(x, y - h * 0.5, 5.0, h, 2.5, RAISE2);
        p.rect(x, y + h * 0.5 - h * lit, 5.0, h * lit, 2.5, *colour);
    }
    p.text(mx + 24.0 + 10.0 * levels.len() as f32, y + 4.5, st(12.0, Weight::Semibold, MUTED), "Mic on");
}

/// The words of the first line sung, from the notes or the words.
fn first_line(g: &Sing) -> Option<String> {
    let line = g.lines.iter().flatten().find(|l| !l.notes.is_empty()).map(|l| l.text());
    let words = || g.words.first().map(|w| w.iter().map(|x| x.2.as_str()).collect::<Vec<_>>().join(" "));
    line.or_else(words).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}
