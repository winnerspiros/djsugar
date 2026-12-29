//! The wide deck row: a platter on each outer edge ringed by the playing position, the
//! deck's readouts, pads and transport beside it, and a slim mixer between the decks.
//! Everything is sized from one unit that follows the row's height.

use std::borrow::Cow;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use crate::classic::{bold, fader, knob, mmss, overview, vu_meter};
use crate::state::{FX_PADS, LOOP_BEATS, Mode, State, Target, beats_label, pad_name};
use crate::sugar::{DECK, NAMES, cue_colour, fade, hit, layer_chip};
use crate::theme::{BORDER, CONTROL, DIM, PANEL, PRESSED, RAISED, SEPARATOR, TEXT, WELL, centred};

const PINK: u32 = rgb(0xff4fa8);
const KEY: u32 = rgb(0x8e7cff);
const INK: u32 = rgb(0x151329);
const BLACK: u32 = rgb(0x000000);
/// The mixer's width between the decks.
pub const MIXER: f32 = 236.0;
/// The row's height when there is room for it.
pub const HEIGHT: f32 = 281.0;
/// The least height a deck is drawn in when all four are shown.
pub const SPREAD: f32 = 208.0;
/// Under this height the decks and the mixer are a slim row: the title, the readouts and the transport, the
/// crossfader alone between them; the unit every size is drawn from stops shrinking here.
const FULL: f32 = 26.0 * 8.0;
/// The least height a slim deck's one row is laid out in; under it the band shuts.
pub const LEAST: f32 = 44.0;

pub fn row(p: &mut Painter, s: &mut State, r: Rect) {
    let side = ((r.w - MIXER - 2.0) * 0.5).floor();
    // Black shows only between the panels and through the row's two edges: laid under all three, it was
    // half a screen filled twice.
    for x in [r.x + side - 1.0, r.x + r.w - side - 2.0] {
        p.rect(x, r.y, 3.0, r.h, 0.0, BLACK);
    }
    for y in [r.y, r.y + r.h - 2.0] {
        p.rect(r.x, y, r.w, 2.0, 0.0, BLACK);
    }
    // Four decks are all shown where there is the height for two rows of them: A and B over C and D, each
    // pair with its own strip of the mixer. Else one of each side is forward.
    s.spread = s.four() && r.h >= 2.0 * SPREAD;
    if !s.spread {
        let fore = s.fore();
        return trio(p, s, r, side, fore, true);
    }
    let h = ((r.h - 1.0) * 0.5).floor();
    p.rect(r.x, r.y + h, r.w, r.h - 2.0 * h, 0.0, BLACK);
    trio(p, s, Rect::new(r.x, r.y, r.w, h), side, [0, 1], false);
    trio(p, s, Rect::new(r.x, r.y + r.h - h, r.w, h), side, [2, 3], true);
}

/// A deck either side of the mixer's strip for the two of them; the crossfader under the lowest strip.
fn trio(p: &mut Painter, s: &mut State, r: Rect, side: f32, pair: [usize; 2], xfader: bool) {
    deck(p, s, Rect::new(r.x, r.y, side, r.h), pair[0]);
    mixer(p, s, Rect::new(r.x + side + 1.0, r.y, r.w - 2.0 * side - 2.0, r.h), pair, xfader);
    deck(p, s, Rect::new(r.x + r.w - side, r.y, side, r.h), pair[1]);
}

/// A pill: dark, or washed in its tint when on.
fn chip(p: &mut Painter, s: &mut State, b: Rect, label: &str, px: f32, (on, tint): (bool, u32), t: Option<Target>) {
    let down = t.is_some_and(|t| s.lit(t));
    let (fill, edge) = match (down, on) {
        (true, _) => (PRESSED, tint),
        (false, true) => (fade(tint, 0x38), fade(tint, 0xb0)),
        (false, false) => (CONTROL, BORDER),
    };
    p.outlined(b.x, b.y, b.w, b.h, b.h * 0.5, fill, 1.0, edge);
    centred(p, b, bold(px, if on { tint } else { DIM }), label);
    if let Some(t) = t {
        hit(s, b, t);
    }
}

/// A transport button, round or with rounded corners: outlined in the deck's colour, filled with it when lit.
fn candy(p: &mut Painter, s: &mut State, b: Rect, (u, round): (f32, f32), (lit, tint): (bool, u32), t: Target) -> u32 {
    let down = s.lit(t);
    if lit {
        p.glow(b.x, b.y, b.w, b.h, round, u * 1.2, fade(tint, 0x80));
    }
    let fill = if lit {
        tint
    } else if down {
        PRESSED
    } else {
        CONTROL
    };
    p.outlined(b.x, b.y, b.w, b.h, round, fill, 1.5, if lit { tint } else { fade(tint, 0x73) });
    hit(s, b, t);
    if lit { INK } else { tint }
}

fn deck(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    let mirrored = d % 2 == 1;
    p.rect(r.x, r.y, r.w, r.h, 0.0, PANEL);
    if r.h < FULL {
        return slim(p, s, r, d);
    }
    let u = (r.h / 26.0).clamp(8.0, 15.0);
    let dia = (r.h - 2.0 * u).min(r.w * if r.w > 700.0 { 0.36 } else { 0.27 });
    let px = if mirrored { r.x + r.w - u - dia } else { r.x + u };
    platter(p, s, Rect::new(px, r.y + (r.h - dia) * 0.5, dia, dia), d);
    // The tempo fader runs down the edge by the mixer.
    let tw = (u * 3.4).max(34.0);
    let tx = if mirrored { r.x + u } else { r.x + r.w - u - tw };
    tempo(p, s, Rect::new(tx, r.y + u, tw, r.h - 2.0 * u), d, u);
    let x0 = if mirrored { tx + tw + u } else { px + dia + u * 1.2 };
    let x1 = if mirrored { px - u * 1.2 } else { tx - u };
    let pane = Rect::new(x0, r.y + u, x1 - x0, r.h - 2.0 * u);
    if pane.w < 120.0 {
        return;
    }
    let gap = (u * 0.7).round();
    let mut y = pane.y;
    let head = (u * 3.1).round();
    title(p, s, Rect::new(pane.x, y, pane.w, head), d, u);
    y += head + gap;
    let ov = Rect::new(pane.x, y, pane.w, (u * 2.6).round());
    if s.decks[d].loaded.is_some() {
        overview(p, s, ov, d);
    } else {
        p.rect(ov.x, ov.y, ov.w, ov.h, u * 0.5, WELL);
    }
    y += ov.h + gap;
    let th = (u * 2.9).round();
    readout(p, s, Rect::new(pane.x, y, pane.w, th), d, u);
    y += th + gap;
    let bh = (u * 3.2).round();
    let tools = (u * 2.0).max(20.0).round();
    tool_row(p, s, Rect::new(pane.x, y, pane.w, tools), d, u);
    y += tools + gap;
    let bottom = pane.y + pane.h;
    // A laptop's deck: near square pads, with CUE, play and SYNC down their side by the mixer.
    let ph = ((bottom - y - gap) * 0.5).floor().min(52.0);
    let pw = (ph * 1.04).round();
    let grid = 4.0 * pw + 3.0 * gap;
    let side = pane.w - grid - gap;
    if pane.w < 360.0 && ph >= 40.0 && side >= 44.0 {
        let gx = if mirrored { pane.x + side + gap } else { pane.x };
        pads(p, s, Rect::new(gx, y, grid, 2.0 * ph + gap), d, u);
        let tx = if mirrored { pane.x } else { pane.x + grid + gap };
        transport(p, s, Rect::new(tx, y, side, 2.0 * ph + gap), d, u, true);
        return;
    }
    pads(p, s, Rect::new(pane.x, y, pane.w, bottom - bh - gap - y), d, u);
    transport(p, s, Rect::new(pane.x, bottom - bh, pane.w, bh), d, u, false);
}

/// A deck in a short band, shaped by its height: the name and readouts in one row over the transport, with
/// the overview between them where there is room for it; shorter, one row of the name, the time and small
/// CUE, play and SYNC.
fn slim(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    let mirrored = d % 2 == 1;
    let edge = (r.h * 0.07).clamp(4.0, 8.0).round();
    let pane = Rect::new(r.x + 8.0, r.y + edge, r.w - 16.0, r.h - 2.0 * edge);
    if pane.w < 120.0 || pane.h < KEYS.0 {
        return;
    }
    let gap = 6.0;
    let Some([top, foot]) = slim_rows(pane.h) else {
        // One row: small transport at the inner end, the time beside it, the name in what is left.
        let h = pane.h.min(KEYS.1);
        let y = pane.y + (pane.h - h) * 0.5;
        let u = (h / 2.75).clamp(8.0, 14.0);
        let tw = (h * 4.6 + 2.0 * gap).min(pane.w * 0.5).max(3.0 * KEYS.0 + 2.0 * gap);
        let tx = if mirrored { pane.x } else { pane.x + pane.w - tw };
        transport(p, s, Rect::new(tx, y, tw, h), d, u.min(h / 3.0), false);
        let time = time_left(s, d);
        let st = bold(u * 1.6, TEXT);
        let w = p.text_width(st, &time) + gap;
        let x = if mirrored { tx + tw + gap } else { tx - gap - w };
        p.text(x, y + h * 0.5 + st.px * 0.36, st, &time);
        // On a narrow pane the transport and time can take it all: then no name, not one of no width.
        let rest = pane.w - tw - w - 2.0 * gap;
        if rest >= 1.0 {
            let nx = if mirrored { pane.x + pane.w - rest } else { pane.x };
            title(p, s, Rect::new(nx, y, rest, h), d, u);
        }
        return;
    };
    // The readouts shrink to leave the name at least a third of the row.
    let mut u = (top / 2.75).clamp(8.0, 14.0);
    let most = pane.w * 0.66;
    let mut wide = readout_of(p, s, d, u).total;
    if u > 8.0 && wide > most {
        // The readouts grow with the size of their letters: one measure tells the size that fits, near enough,
        // so a frame measures them twice or so rather than once for every size tried.
        u = (u * most / wide).floor().min(u - 1.0).max(8.0);
        wide = readout_of(p, s, d, u).total;
        while u > 8.0 && wide > most {
            u -= 1.0;
            wide = readout_of(p, s, d, u).total;
        }
    }
    let rw = wide.min(pane.w - KEYS.0 - gap);
    let rx = if mirrored { pane.x } else { pane.x + pane.w - rw };
    readout(p, s, Rect::new(rx, pane.y, rw, top), d, u);
    let nx = if mirrored { pane.x + rw + gap } else { pane.x };
    title(p, s, Rect::new(nx, pane.y, pane.w - rw - gap, top), d, u);
    let middle = pane.h - top - foot - 2.0 * gap;
    if middle >= 12.0 {
        let ov = Rect::new(pane.x, pane.y + top + gap, pane.w, middle);
        if s.decks[d].loaded.is_some() {
            overview(p, s, ov, d);
        } else {
            p.rect(ov.x, ov.y, ov.w, ov.h, u * 0.5, WELL);
        }
    }
    let fy = pane.y + pane.h - foot;
    transport(p, s, Rect::new(pane.x, fy, pane.w, foot), d, (foot / 3.2).clamp(8.0, 14.0), false);
}

/// The least and most a slim deck's row of keys is high.
const KEYS: (f32, f32) = (24.0, 44.0);

/// The heights of a slim deck's top row and its transport in `h`, both as much of the room as keys may take;
/// none where only one row fits.
fn slim_rows(h: f32) -> Option<[f32; 2]> {
    let gap = 6.0;
    if h < 2.0 * 30.0 + gap {
        return None;
    }
    let each = ((h - gap) * 0.5).min(KEYS.1);
    Some([each, each])
}

/// The time left on deck `d`, or dashes.
fn time_left(s: &State, d: usize) -> String {
    let deck = &s.decks[d];
    match &deck.loaded {
        Some(_) => format!("-{}", mmss(deck.seconds((deck.length() - s.telemetry.decks[d].position).max(0.0)))),
        None => "--:--".to_string(),
    }
}

/// The deck's letter on its colour, then the title over the artist.
fn title(p: &mut Painter, s: &mut State, r: Rect, d: usize, u: f32) {
    let mirrored = d % 2 == 1;
    let b = (u * 2.0).max(KEYS.0).min(r.h);
    let bx = if mirrored { r.x + r.w - b } else { r.x };
    let badge = Rect::new(bx, r.y + (r.h - b) * 0.5, b, b);
    p.rect(badge.x, badge.y, badge.w, badge.h, u * 0.6, DECK[d]);
    centred(p, badge, bold(u * 1.1, INK), NAMES[d]);
    let deck = &s.decks[d];
    let (name, artist, ink) = match &deck.loaded {
        // In a mix the line under the title names the song playing in it.
        Some(l) => {
            let under =
                deck.mix.segment().map_or_else(|| l.entry.artist.to_string(), sugar_net::youtube::Segment::name);
            (l.entry.title.to_string(), under, TEXT)
        }
        None if deck.loading => ("Loading".to_string(), String::new(), DIM),
        None => ("Drop a track here".to_string(), String::new(), DIM),
    };
    if deck.loaded.is_some() {
        // Tapping the letter ejects the track.
        hit(s, badge, Target::Eject(d));
    }
    let big = bold(u * 1.35, ink);
    let small = Style::new((u * 1.05).round().max(8.0), Weight::Regular, DIM);
    let mut lead = b + u * 0.6;
    if s.four() && !s.spread {
        let c = (u * 1.6).round();
        let cx = if mirrored { bx - u * 0.5 - c } else { bx + b + u * 0.5 };
        layer_chip(p, s, Rect::new(cx, r.y + (r.h - c) * 0.5, c, c), d);
        lead += c + u * 0.5;
    }
    let counter = counter(p, s, r, d, u);
    let w = r.w - lead - counter;
    let top = if artist.is_empty() { r.y + (r.h - big.px) * 0.5 - u * 0.15 } else { r.y };
    for (st, text, base) in [(big, &name, top + big.px), (small, &artist, top + big.px + small.px + u * 0.4)] {
        let tw = p.text_width(st, text).min(w);
        let x = if mirrored { r.x + counter + w - tw } else { r.x + lead };
        p.text_in(x, base, w, st, text);
    }
}

/// The beat counter at the inner end of the title row: four squares lit beat by beat over four bars filling
/// through each four bars, and beside them the bars left to the next phrase. Returns the width it took.
fn counter(p: &mut Painter, s: &State, r: Rect, d: usize, u: f32) -> f32 {
    let deck = &s.decks[d];
    let Some(l) = &deck.loaded else { return 0.0 };
    let at = s.telemetry.decks[d].position;
    let Some(c) = l.grid.and_then(|g| crate::count::count(&g, l.rate, at, &l.phrases, &deck.downs)) else { return 0.0 };
    // Four squares whatever the bar's length: each lights for its share of the bar.
    let lit_at = (u32::from(c.beat) * 4 / u32::from(c.beats.max(1))) as u8;
    let cell = (u * 0.9).round().max(7.0);
    let gap = (cell * 0.3).round().max(2.0);
    let squares = 4.0 * cell + 3.0 * gap;
    let label = match (c.left, c.next) {
        (0, _) => String::new(),
        (n, Some(kind)) => format!("{n} \u{203a} {}", crate::count::name(kind)),
        (n, None) => n.to_string(),
    };
    let st = bold((u * 0.95).round().max(8.0), if c.left == 1 { PINK } else { DIM });
    let room = if r.w > u * 34.0 { p.text_width(st, "88 \u{203a} CHORUS") + u * 0.6 } else { 0.0 };
    let width = squares + room + u * 0.8;
    if r.w < width * 3.0 {
        return 0.0;
    }
    // The label hugs the row's end, so a short one leaves no hole there.
    let text = if room > 0.0 && !label.is_empty() { p.text_width(st, &label) + u * 0.6 } else { 0.0 };
    let x = if d % 2 == 1 { r.x } else { r.x + r.w - squares - text };
    let y = r.y + (r.h - cell - gap - 3.0) * 0.5;
    let playing = s.telemetry.decks[d].playing;
    for i in 0..4u8 {
        let cx = x + f32::from(i) * (cell + gap);
        let lit = if i != lit_at {
            RAISED
        } else if i == 0 {
            TEXT
        } else {
            DECK[d]
        };
        p.rect(cx, y, cell, cell, 2.0, if playing || i != lit_at { lit } else { DIM });
        let bar = if c.left == 1 {
            PINK
        } else if i <= c.bar {
            DECK[d]
        } else {
            RAISED
        };
        p.rect(cx, y + cell + gap, cell, 3.0, 1.0, bar);
    }
    if text > 0.0 {
        p.text_in(x + squares + u * 0.6, r.y + r.h * 0.5 + st.px * 0.36, text - u * 0.6, st, &label);
    }
    width
}

/// The time left, large, then the tempo and key chips and the key shift.
/// What the readouts say and how wide each is: the time left, the tempo and the key, then the width of all
/// of them with the pitch steps.
struct Readout {
    time: String,
    low: bool,
    bpm: String,
    key: String,
    widths: [f32; 3],
    total: f32,
}

fn readout_of(p: &Painter, s: &State, d: usize, u: f32) -> Readout {
    let deck = &s.decks[d];
    let at = s.telemetry.decks[d].position;
    let rate = f64::from(deck.rate) * s.settings.rate_range();
    let time = time_left(s, d);
    let low = deck.loaded.is_some() && deck.seconds((deck.length() - at).max(0.0)) < 30.0;
    let bpm = deck
        .loaded
        .as_ref()
        .and_then(|l| l.grid)
        .map_or_else(|| "BPM".to_string(), |g| format!("{:.2}", g.bpm * (1.0 + rate)));
    let key = deck.loaded.as_ref().and_then(|l| l.key).map_or_else(|| "KEY".to_string(), |k| s.settings.key(k));
    let st = deck.semitones;
    let key = if st == 0 { key } else { format!("{key} {st:+}") };
    let label = bold(u * 1.05, TEXT);
    let widths = [
        p.text_width(bold(u * 2.2, TEXT), &time) + u * 0.9,
        p.text_width(label, &bpm) + u * 1.6,
        p.text_width(label, &key) + u * 1.6,
    ];
    let total = widths.iter().sum::<f32>() + u + 2.0 * chip_side(u) + u * 0.5;
    Readout { time, low, bpm, key, widths, total }
}

/// A chip's height and the pitch steps' width: never under what a finger can hit.
fn chip_side(u: f32) -> f32 {
    (u * 2.0).max(24.0)
}

fn readout(p: &mut Painter, s: &mut State, r: Rect, d: usize, u: f32) {
    let mirrored = d % 2 == 1;
    let Readout { time, low, bpm, key, widths, total } = readout_of(p, s, d, u);
    let loaded = s.decks[d].loaded.is_some();
    let big = bold(u * 2.2, if low { DECK[d] } else { TEXT });
    let cp = u * 1.05;
    let ch = chip_side(u);
    let step = ch;
    let cy = r.y + (r.h - ch) * 0.5;
    let mut x = if mirrored { r.x + r.w - total } else { r.x };
    p.text(x, r.y + r.h * 0.5 + big.px * 0.36, big, &time);
    x += widths[0];
    let b = Rect::new(x, cy, widths[1], ch);
    p.outlined(b.x, b.y, b.w, b.h, ch * 0.5, CONTROL, 1.0, BORDER);
    centred(p, b, bold(cp, if loaded { TEXT } else { DIM }), &bpm);
    x += widths[1] + u * 0.5;
    let b = Rect::new(x, cy, widths[2], ch);
    p.outlined(b.x, b.y, b.w, b.h, ch * 0.5, CONTROL, 1.0, BORDER);
    centred(p, b, bold(cp, if loaded { KEY } else { DIM }), &key);
    x += widths[2] + u * 0.5;
    chip(p, s, Rect::new(x, cy, step, ch), "-", cp, (false, KEY), Some(Target::Pitch(d, -1)));
    chip(p, s, Rect::new(x + step + 2.0, cy, step, ch), "+", cp, (false, KEY), Some(Target::Pitch(d, 1)));
    // The deck switches fill what is left, on the far side.
    let deck = &s.decks[d];
    let switches = [
        ("Q", deck.quantize, Target::Quantize(d)),
        ("SLIP", deck.slip, Target::Slip(d)),
        ("REV", deck.reverse, Target::Reverse(d)),
        ("GRID", deck.grid_locked, Target::Grid(d)),
    ];
    let sw = (u * 3.4).max(34.0);
    let room = r.w - total - u;
    let n = ((room / (sw + 3.0)).floor() as usize).min(switches.len());
    let width = n as f32 * (sw + 3.0) - 3.0;
    let mut x = if mirrored { r.x } else { r.x + r.w - width };
    for (label, on, t) in switches.into_iter().take(n) {
        chip(p, s, Rect::new(x, cy, sw, ch), label, cp * 0.85, (on, PINK), Some(t));
        x += sw + 3.0;
    }
}

const MODES: [(Mode, &str); 5] =
    [(Mode::Cues, "CUES"), (Mode::Loops, "LOOPS"), (Mode::Samples, "SMPL"), (Mode::Fx, "FX"), (Mode::Stems, "STEM")];

/// What the pads play, as one segmented pill, then the loop: its size between halve and
/// double, IN and OUT.
fn tool_row(p: &mut Painter, s: &mut State, r: Rect, d: usize, u: f32) {
    let mirrored = d % 2 == 1;
    let px = (u * 0.9).clamp(8.0, 11.0);
    // The loop's cells, as many as fit beside the modes: all five, the size and its steps, or none.
    let n = if r.w >= 370.0 {
        5
    } else if r.w >= 262.0 {
        3
    } else {
        0
    };
    let looped = n > 0;
    let cw = if looped { ((r.w * 0.46 - 3.0 * (n as f32 - 1.0)) / n as f32).clamp(30.0, 38.0).floor() } else { 0.0 };
    let lw = if looped { n as f32 * cw + 3.0 * (n as f32 - 1.0) } else { 0.0 };
    let mw = (r.w - lw - if looped { u * 0.6 } else { 0.0 }).min(260.0);
    let mx = if mirrored { r.x + r.w - mw } else { r.x };
    p.outlined(mx, r.y, mw, r.h, r.h * 0.5, WELL, 1.0, BORDER);
    let seg = mw / MODES.len() as f32;
    let mode = s.decks[d].mode;
    for (i, (m, label)) in MODES.into_iter().enumerate() {
        let b = Rect::new(mx + i as f32 * seg, r.y, seg, r.h);
        let t = Target::Mode(d, m);
        let on = mode == m;
        if on || s.pressed(t) {
            p.outlined(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0, (b.h - 4.0) * 0.5, RAISED, 1.0, BORDER);
        }
        centred(p, b, bold(px, if on { TEXT } else { DIM }), label);
        hit(s, b, t);
    }
    if !looped {
        return;
    }
    let lx = if mirrored { r.x } else { r.x + r.w - lw };
    let looping = s.decks[d].loop_range.is_some();
    let size = beats_label(s.decks[d].loop_size as f64);
    let cells: [(&str, bool, Target); 5] = [
        ("<", false, Target::LoopSize(d, -1)),
        (&size, looping, Target::LoopToggle(d)),
        (">", false, Target::LoopSize(d, 1)),
        ("IN", s.decks[d].loop_in.is_some(), Target::LoopIn(d)),
        ("OUT", false, Target::LoopOut(d)),
    ];
    for (i, (label, on, t)) in cells.into_iter().take(n).enumerate() {
        chip(p, s, Rect::new(lx + i as f32 * (cw + 3.0), r.y, cw, r.h), label, px, (on, PINK), Some(t));
    }
}

/// Eight pads in two rows: dark until set, then washed in their colour.
fn pads(p: &mut Painter, s: &mut State, r: Rect, d: usize, u: f32) {
    let gap = (u * 0.45).round();
    let mut r = r;
    if s.decks[d].mode == Mode::Samples {
        let sh = crate::classic::sample_strip_height(r.h);
        crate::classic::sample_strip(p, s, Rect::new(r.x, r.y + r.h - sh, r.w, sh));
        r.h -= sh + gap;
    }
    if s.decks[d].mode == Mode::Fx {
        let sh = crate::classic::sample_strip_height(r.h);
        fx_list(p, s, Rect::new(r.x, r.y + r.h - sh, r.w, sh), d);
        r.h -= sh + gap;
    }
    let (pw, ph) = ((r.w - 3.0 * gap) / 4.0, (r.h - gap) * 0.5);
    let mode = s.decks[d].mode;
    for i in 0..8 {
        let b = Rect::new(r.x + (i % 4) as f32 * (pw + gap), r.y + (i / 4) as f32 * (ph + gap), pw, ph);
        let t = Target::Pad(d, i);
        let down = s.lit(t);
        let (label, lit) = match mode {
            Mode::Cues => match s.decks[d].cues[i] {
                Some(at) => {
                    let word = if s.decks[d].cue_ends[i].is_some() { "Loop " } else { "" };
                    (format!("{word}{}", mmss(s.decks[d].seconds(at))).into(), Some(cue_colour(s, d, i)))
                }
                None => (Cow::Borrowed(["1", "2", "3", "4", "5", "6", "7", "8"][i]), None),
            },
            Mode::Loops => (beats_label(LOOP_BEATS[i]).into(), (s.decks[d].looping == Some(i)).then_some(PINK)),
            Mode::Samples => (pad_name(s, d, i).into(), None),
            Mode::Fx => (Cow::Borrowed(FX_PADS[i]), (s.decks[d].echo == Some(i)).then_some(rgb(0xff9f0a))),
            Mode::Stems => {
                let (l, c) = crate::classic::stem_pad(s, d, i);
                (Cow::Owned(l), c)
            }
        };
        let (fill, edge, ink) = match (lit, down) {
            (Some(c), true) => (c, c, INK),
            (Some(c), false) => (fade(c, 0x38), fade(c, 0xb3), TEXT),
            (None, true) => (PRESSED, BORDER, TEXT),
            (None, false) => (CONTROL, BORDER, DIM),
        };
        if lit.is_some() && down {
            p.glow(b.x, b.y, b.w, b.h, u * 0.7, u, fade(fill, 0x99));
        }
        p.outlined(b.x, b.y, b.w, b.h, u * 0.7, fill, 1.0, edge);
        if mode == Mode::Stems && i < 4 {
            crate::classic::stem_level(p, b, s.decks[d].stem_levels[i], crate::theme::STEM[i], u * 0.7);
        }
        centred(p, b, bold(u * 1.05, ink), &label);
        hit(s, b, t);
    }
}

/// CUE, play and SYNC along the bottom as pills, or `stacked` down the pads' side as rounded rectangles, play
/// the largest on top.
fn transport(p: &mut Painter, s: &mut State, r: Rect, d: usize, u: f32, stacked: bool) {
    let gap = (u * 0.6).round();
    let tint = DECK[d];
    let t = s.telemetry.decks[d];
    let (cue, play, sync) = if stacked {
        let unit = (r.h - 2.0 * gap) / 3.4;
        let play = Rect::new(r.x, r.y, r.w, unit * 1.4);
        let cue = Rect::new(r.x, play.y + play.h + gap, r.w, unit);
        (cue, play, Rect::new(r.x, cue.y + unit + gap, r.w, r.y + r.h - cue.y - unit - gap))
    } else {
        let unit = (r.w - 2.0 * gap) / 3.4;
        let cue = Rect::new(r.x, r.y, unit, r.h);
        let play = Rect::new(cue.x + unit + gap, r.y, unit * 1.4, r.h);
        (cue, play, Rect::new(play.x + play.w + gap, r.y, r.x + r.w - play.x - play.w - gap, r.h))
    };
    let round = |b: Rect| (u, if stacked { (u * 0.7).min(b.h * 0.3) } else { b.h * 0.5 });
    let lit = s.lit(Target::Cue(d)) || s.decks[d].previewing;
    let ink = candy(p, s, cue, round(cue), (lit, tint), Target::Cue(d));
    centred(p, cue, bold(u * 1.05, ink), "CUE");
    let ink = candy(p, s, play, round(play), (t.playing, tint), Target::Play(d));
    let (cx, cy) = (play.x + play.w * 0.5, play.y + play.h * 0.5);
    let k = (u * 1.3).min(play.h * 0.5).round();
    if t.playing {
        p.rect(cx - k * 0.5, cy - k * 0.5, k * 0.34, k, 1.0, ink);
        p.rect(cx + k * 0.16, cy - k * 0.5, k * 0.34, k, 1.0, ink);
    } else {
        for i in 0..(k as usize) {
            let f = i as f32;
            let half = k * 0.5 * (1.0 - f / k);
            p.rect(cx - k * 0.4 + f, cy - half, 1.0, half * 2.0, 0.0, ink);
        }
    }
    let (label, on) = if t.sync_leader > 0 { ("MASTER", true) } else { ("SYNC", t.sync_lock) };
    let ink = candy(p, s, sync, round(sync), (on, tint), Target::Sync(d));
    centred(p, sync, bold(u * 1.05, ink), label);
}

/// The tempo: the rate over its fader, key lock under it.
fn tempo(p: &mut Painter, s: &mut State, r: Rect, d: usize, u: f32) {
    let foot = (u * 3.2).round();
    let head = (u * 1.4).round();
    let rate = s.decks[d].rate;
    let pct = format!("{:+.1}%", f64::from(rate) * s.settings.rate_range() * 100.0);
    centred(
        p,
        Rect::new(r.x - 4.0, r.y, r.w + 8.0, head),
        Style::new((u * 0.9).clamp(8.0, 11.0), Weight::Semibold, DIM),
        &pct,
    );
    let f = Rect::new(r.x + r.w * 0.5 - 13.0, r.y + head + 4.0, 26.0, r.h - head - foot - 4.0 - (u * 0.7).round());
    // Ticks behind the fader, the middle one longer.
    for i in 0..=8 {
        let y = f.y + 7.0 + (f.h - 14.0) * i as f32 / 8.0;
        let w = if i == 4 { r.w } else { r.w * 0.6 };
        // At the track's own tempo the middle lights up.
        let ink = if i != 4 {
            rgb(0x3e3e42)
        } else if s.at_home(d) {
            DECK[d]
        } else {
            rgb(0x55555a)
        };
        p.rect(r.x + (r.w - w) * 0.5, y, w, if i == 4 && s.at_home(d) { 2.0 } else { 1.0 }, 0.0, ink);
    }
    // The dot at the middle's side glides the tempo back to the track's own.
    let mid = f.y + f.h * 0.5;
    let dot = Rect::new(r.x - 8.0, mid - 16.0, 32.0, 32.0);
    let home = s.at_home(d);
    let ink = if home {
        DECK[d]
    } else if s.pressed(Target::RateHome(d)) {
        TEXT
    } else {
        rgb(0x8a8a90)
    };
    p.rect(dot.x + 12.0, dot.y + 12.0, 8.0, 8.0, 4.0, ink);
    hit(s, dot, Target::RateHome(d));
    let up = s.rate_from(rate);
    fader(p, s, f, ((up + 1.0) * 0.5, false, false), DECK[d], Target::Rate(d));
    let lock = Rect::new(r.x, r.y + r.h - foot, r.w, foot);
    chip(p, s, lock, "", (u * 0.85).clamp(8.0, 10.0), (s.decks[d].key_lock, DECK[d]), Some(Target::KeyLock(d)));
    padlock(p, lock, s.decks[d].key_lock, if s.decks[d].key_lock { DECK[d] } else { DIM });
}

/// A padlock drawn in the middle of `b`, its shackle shut when `shut`: the key lock.
fn padlock(p: &mut Painter, b: Rect, shut: bool, ink: u32) {
    let s = (b.h * 0.5).clamp(8.0, 16.0);
    let (x, y) = (b.x + (b.w - s) * 0.5, b.y + b.h * 0.5 - s * 0.2);
    p.rect(x, y, s, s * 0.7, 2.0, ink);
    let (sw, sh) = (s * 0.6, s * 0.55);
    let sx = if shut { x + (s - sw) * 0.5 } else { x + (s - sw) * 0.5 + sw * 0.55 };
    let line = (s * 0.14).max(1.5);
    p.outlined(sx, y - sh, sw, sh + sw * 0.5, sw * 0.5, 0, line, ink);
}

/// The platter: grooves, the played part as a ring round the rim, a turning marker, and
/// the cover or the mark in the middle.
fn platter(p: &mut Painter, s: &mut State, r: Rect, d: usize) {
    let rad = r.w * 0.5;
    let (cx, cy) = (r.x + rad, r.y + rad);
    let tint = DECK[d];
    let deck = &s.decks[d];
    let t = s.telemetry.decks[d];
    if t.playing {
        p.glow(r.x, r.y, r.w, r.h, rad, (r.w / 9.0).min(r.x.min(r.y) - 1.0).max(2.0), fade(tint, 0x8c));
    }
    // The disc with its rim in one shape: each shape this size is a platter's worth of pixels to colour.
    p.disc(cx, cy, rad, RAISED, WELL);
    p.rim(1.0, BORDER);
    for g in [0.84, 0.74, 0.64] {
        let gr = rad * g;
        p.outlined(cx - gr, cy - gr, gr * 2.0, gr * 2.0, gr, 0, 1.0, SEPARATOR);
    }
    let ring = (r.w / 26.0).max(3.0);
    let mid = rad * 0.92;
    p.arc(cx, cy, mid, ring, 0.0, 1.0, SEPARATOR);
    let loaded = deck.loaded.is_some();
    if loaded {
        let played = (t.position / deck.length().max(1.0)).clamp(0.0, 1.0) as f32;
        if played > 0.002 {
            p.arc(cx, cy, mid, ring, 0.0, played, tint);
        }
        // The marker turns at 33 1/3 a minute.
        let turn = (deck.seconds(t.position) * (100.0 / 180.0)).fract() as f32 * std::f32::consts::TAU;
        let (sn, cs) = turn.sin_cos();
        p.line(
            (cx + sn * rad * 0.6, cy - cs * rad * 0.6),
            (cx + sn * rad * 0.8, cy - cs * rad * 0.8),
            (r.w / 50.0).max(2.0),
            TEXT,
        );
    }
    let lr = rad * 0.5;
    match deck.loaded.as_ref().and_then(|l| l.art.as_ref()) {
        Some(art) => {
            // The cover, cut to the label's circle.
            p.disc(cx, cy, lr, BLACK, BLACK);
            art.draw(p, Rect::new(cx - lr + 1.0, cy - lr + 1.0, lr * 2.0 - 2.0, lr * 2.0 - 2.0), lr);
        }
        None if loaded => {
            p.disc(cx, cy, lr, tint, tint);
            let initials: String = deck
                .loaded
                .iter()
                .flat_map(|l| l.entry.title.split_whitespace().take(2).filter_map(|w| w.chars().next()))
                .flat_map(char::to_uppercase)
                .collect();
            centred(p, Rect::new(cx - lr, cy - lr, lr * 2.0, lr * 2.0), bold(r.w / 7.0, INK), &initials);
        }
        None => {
            p.disc(cx, cy, lr, RAISED, RAISED);
            // The mark, faint: a ring and a dot.
            p.arc(cx, cy, lr * 0.42, lr * 0.16, 0.0, 1.0, fade(PINK, 0x59));
            p.disc(cx, cy, lr * 0.12, WELL, WELL);
        }
    }
    hit(s, r, Target::Jog(d));
}

fn mixer(p: &mut Painter, s: &mut State, r: Rect, pair: [usize; 2], xfader: bool) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, PANEL);
    let size = (r.h / 14.0).clamp(14.0, 22.0) * 2.0;
    let xf = 24.0;
    if r.h < FULL {
        if xfader {
            // Level with the decks' transport, or their one row.
            let edge = (r.h * 0.07).clamp(4.0, 8.0).round();
            let inner = r.h - 2.0 * edge;
            let cy = match slim_rows(inner) {
                Some([_, foot]) => r.y + r.h - edge - foot * 0.5,
                None => r.y + r.h * 0.5,
            };
            let x = Rect::new(r.x + 18.0, cy - xf * 0.5, r.w - 36.0, xf);
            let tint = if s.auto.is_some() { crate::theme::AUTOMIX } else { PINK };
            fader(p, s, x, ((s.crossfader + 1.0) * 0.5, true, true), tint, Target::Crossfader);
        }
        return;
    }
    let foot = if xfader { xf + 6.0 } else { 0.0 };
    let body = Rect::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, r.h - 16.0 - foot);
    // EQ and filter knobs down the outsides.
    let kh = body.h / 4.0;
    for d in pair {
        let x = if d % 2 == 0 { body.x } else { body.x + body.w - 44.0 };
        for (n, label) in ["HIGH", "MID", "LOW", "CFX"].into_iter().enumerate() {
            let b = Rect::new(x, body.y + n as f32 * kh, 44.0, kh);
            let v = s.decks[d].knobs[n];
            let colour = if n == 3 { PINK } else { rgb(0x0a84ff) };
            knob(
                p,
                s,
                Rect::new(b.x, b.y + (kh - size - 12.0).max(0.0) * 0.5, b.w, (size + 12.0).min(kh)),
                (v, true, colour),
                label,
                Target::Knob(d, n),
            );
        }
    }
    // Gain over the fader for each channel, headphone cue and the meters between.
    let inner = Rect::new(body.x + 44.0, body.y, body.w - 88.0, body.h);
    let cw = 34.0;
    let mid = inner.w - 2.0 * cw - 8.0;
    for d in pair {
        let x = if d % 2 == 0 { inner.x } else { inner.x + inner.w - cw };
        let v = s.decks[d].gain;
        let top = (size * 0.72).round() + 11.0;
        knob(p, s, Rect::new(x, inner.y, cw, top), (v, true, DECK[d]), "GAIN", Target::Gain(d));
        let f = Rect::new(x + 2.0, inner.y + top + 4.0, cw - 4.0, inner.h - top - 4.0);
        for i in 0..7 {
            let y = f.y + 7.0 + (f.h - 14.0) * i as f32 / 6.0;
            p.rect(f.x, y, f.w, 1.0, 0.0, rgb(0x3e3e42));
        }
        let vol = s.decks[d].volume;
        fader(p, s, f, (vol, false, false), DECK[d], Target::Volume(d));
    }
    let mx = inner.x + cw + 4.0;
    let ph = 22.0;
    let pw = ((mid - 4.0) * 0.5).floor().min(34.0);
    let px = mx + (mid - 2.0 * pw - 4.0) * 0.5;
    for d in pair {
        let b = Rect::new(px + (d % 2) as f32 * (pw + 4.0), inner.y, pw, ph);
        let on = s.decks[d].pfl;
        let t = Target::Pfl(d);
        let down = s.lit(t);
        p.outlined(
            b.x,
            b.y,
            b.w,
            b.h,
            6.0,
            if on {
                fade(DECK[d], 0x38)
            } else if down {
                PRESSED
            } else {
                CONTROL
            },
            1.0,
            if on { DECK[d] } else { BORDER },
        );
        // Headphones: a band over two cups.
        let ink = if on { DECK[d] } else { DIM };
        let (cx, cy) = (b.x + b.w * 0.5, b.y + b.h * 0.5 + 1.0);
        p.arc(cx, cy, 5.5, 1.5, 0.75, 0.5, ink);
        p.rect(cx - 7.0, cy - 0.5, 3.0, 6.0, 1.0, ink);
        p.rect(cx + 4.0, cy - 0.5, 3.0, 6.0, 1.0, ink);
        hit(s, b, t);
    }
    let my = inner.y + ph + 10.0;
    let mh = inner.y + inner.h - my;
    for (d, dx) in pair.into_iter().zip([-13.0, 3.0]) {
        let peak = s.telemetry.decks[d].peak;
        let x = mx + mid * 0.5 + dx;
        vu_meter(p, Rect::new(x, my, 4.0, mh), peak);
        vu_meter(p, Rect::new(x + 6.0, my, 4.0, mh), peak);
    }
    if !xfader {
        return;
    }
    let x = Rect::new(r.x + 18.0, r.y + r.h - 8.0 - xf, r.w - 36.0, xf);
    let pos = (s.crossfader + 1.0) * 0.5;
    let tint = if s.auto.is_some() { crate::theme::AUTOMIX } else { PINK };
    fader(p, s, x, (pos, true, true), tint, Target::Crossfader);
}

/// The effects a deck can play, as a strip of names under its FX pads: a tap plays one on the deck (again stops it),
/// a hold or right click opens its XY pad, and the arrow at the end shows the next few.
pub(crate) fn fx_list(p: &mut Painter, s: &mut State, b: Rect, d: usize) {
    use crate::state::FX_LIST;
    let gap = 3.0;
    let arrow = b.h * 1.2;
    let n = ((b.w - arrow) / 62.0).floor().clamp(1.0, 8.0) as usize;
    let w = ((b.w - arrow - gap * n as f32) / n as f32).floor();
    let px = (b.h * 0.48).clamp(7.0, 10.0);
    let (now, on, _) = s.fx[d].0[0];
    for i in 0..n {
        let k = FX_LIST[(s.fx_list_at[d] + i) % FX_LIST.len()];
        let c = Rect::new(b.x + i as f32 * (w + gap), b.y, w, b.h);
        let t = Target::FxList(d, k);
        let lit = on && now == k;
        let fill = if lit {
            fade(DECK[d], 0x66)
        } else if s.pressed(t) {
            PRESSED
        } else {
            CONTROL
        };
        p.outlined(c.x, c.y, c.w, c.h, c.h * 0.5, fill, 1.0, if lit { DECK[d] } else { BORDER });
        let name = djsugar_engine::effect_name(f64::from(k));
        let st = bold(px, if lit { TEXT } else { DIM });
        p.text_in(c.x + 5.0, c.y + c.h * 0.5 + px * 0.36, c.w - 10.0, st, name);
        hit(s, c, t);
    }
    let a = Rect::new(b.x + b.w - arrow, b.y, arrow, b.h);
    let t = Target::FxListStep(d);
    p.outlined(a.x, a.y, a.w, a.h, a.h * 0.5, if s.pressed(t) { PRESSED } else { CONTROL }, 1.0, BORDER);
    centred(p, a, bold(px, DIM), ">");
    hit(s, a, t);
}
