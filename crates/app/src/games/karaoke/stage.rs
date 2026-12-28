//! The stage: the song's head, the words wiped as they are sung, the pitch lane with the notes and each
//! voice's trail, the transport with the score, and the settings pane beside or over it.

use djsugar_engine::karaoke::melody::{Kind, Line};
use djsugar_engine::karaoke::score::Level;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::look::*;
use super::{Pane, Part, Sing, Slider, TEMPO_STEP, Tap, Words, input_label};
use crate::state::State;
use crate::sugar::{fade, hit};

/// Seconds of the lane behind now and ahead of it.
const PAST: f64 = 3.4;
const AHEAD: f64 = 2.6;
/// The words of each rating, best first.
pub const RATINGS: [&str; 5] = ["PERFECT!", "GREAT!", "GOOD", "OKAY", "MISS"];
const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    let wide = r.w >= 1100.0 && r.h >= 560.0;
    let pw = if wide { (r.w * 0.27).clamp(330.0, 420.0) } else { 0.0 };
    let main = Rect::new(r.x, r.y, r.w - pw, r.h);
    backdrop(p, s, r, main);
    let narrow = main.w < 600.0;
    let pad = if narrow { 14.0 } else { 20.0 };
    head(p, s, main, pad, wide);
    let top = main.y + if narrow { 160.0 } else { 116.0 };
    let tr_h = if narrow { 116.0 } else { 72.0 };
    let tr = Rect::new(main.x + pad, main.y + main.h - tr_h - 6.0, main.w - pad * 2.0, tr_h);
    transport(p, s, tr, narrow);
    let Some(g) = s.games.karaoke.sing.as_ref() else { return };
    let lanes = lanes_of(g);
    // A tall stage gives the pitch lane the room the words do not need, so no band is left empty between.
    let tall = main.h > main.w * 1.4 || main.h >= 900.0;
    let share = match (lanes.len() > 1, tall) {
        (true, true) => 0.22,
        (true, false) => 0.19,
        (false, true) => 0.43,
        (false, false) => 0.27,
    };
    let lane_h = (main.h * share).clamp(96.0, 380.0).floor();
    let lanes_top = tr.y - 10.0 - lane_h * lanes.len() as f32 - 8.0 * (lanes.len() - 1) as f32;
    let words = Rect::new(main.x + pad, top, main.w - pad * 2.0, lanes_top - top - 6.0);
    let calm = s.settings.on(crate::settings::Opt::Calm);
    let key = s.games.karaoke.key;
    // The words: a duet's parts one over the other, each in its singer's colour.
    let per = words.h / lanes.len() as f32;
    for (n, &lane) in lanes.iter().enumerate() {
        let wr = Rect::new(words.x, words.y + per * n as f32, words.w, per);
        let parts: Vec<&Part> = g.parts.iter().filter(|p| p.part == lane).collect();
        let tint = (lanes.len() > 1).then(|| parts.first().map_or(PINK, |p| p.colour));
        let lines = g.lines.get(lane).map(Vec::as_slice).unwrap_or(&[]);
        lyrics(p, wr, lines, g, tint, calm);
    }
    let frame = s.games.karaoke.frame;
    let mut mids = g.mids;
    for (n, &lane) in lanes.iter().enumerate() {
        let lr = Rect::new(main.x + pad, lanes_top + n as f32 * (lane_h + 8.0), main.w - pad * 2.0, lane_h);
        let lines = g.lines.get(lane).map(Vec::as_slice).unwrap_or(&[]);
        let parts: Vec<&Part> = g.parts.iter().filter(|p| p.part == lane).collect();
        mids[n.min(1)] = pitch_lane(p, lr, lines, &parts, g.at, key, mids[n.min(1)], frame, calm);
        if let Some(part) = parts.first() {
            popup(p, lr, part, g.at, calm);
        }
    }
    let waiting = !g.started || (g.melody.is_some() && g.lines.iter().all(Vec::is_empty));
    if let Some(g) = s.games.karaoke.sing.as_mut() {
        g.mids = mids;
    }
    if waiting {
        loading(p, s, main);
    }
    if wide {
        panel(p, s, Rect::new(r.x + r.w - pw, r.y, pw, r.h));
    } else if s.games.karaoke.panel {
        p.layer();
        p.rect(r.x, r.y, r.w, r.h, 0.0, fade(rgb(0x000000), 0x90));
        hit(s, r, tap(Tap::Panel));
        p.layer();
        let sheet = if r.w < r.h {
            let h = (r.h * 0.72).min(640.0);
            Rect::new(r.x, r.y + r.h - h, r.w, h)
        } else {
            let w = (r.w * 0.5).clamp(320.0, 420.0);
            Rect::new(r.x + r.w - w, r.y, w, r.h)
        };
        panel(p, s, sheet);
    }
}

/// Behind the stage: the song's cover blurred to a haze, darkened toward the edges and the foot, with a soft
/// light at its foot breathing with the music; the warm stage light where there is no cover.
fn backdrop(p: &mut Painter, s: &mut State, r: Rect, main: Rect) {
    ground(p, r, 1.0);
    let Some(g) = &s.games.karaoke.sing else { return };
    let d = g.deck;
    let art = s.decks[d].loaded.as_ref().and_then(|l| l.art.as_ref().or(l.big.as_ref()));
    if let Some(a) = art
        && s.games.karaoke.haze.as_ref().is_none_or(|h| h.0 != a.key)
    {
        s.games.karaoke.haze = Some((a.key, crate::listen::hazed(a)));
    }
    let haze = s.games.karaoke.haze.as_ref().filter(|_| art.is_some());
    if let Some((_, h)) = haze {
        let tint = fade(WHITE, 0x70);
        if !p.picture(h.key, main.x, main.y, main.w, main.h, 0.0, tint) {
            p.pictures.set(h.key, h.side, h.side, &h.rgba);
            p.picture(h.key, main.x, main.y, main.w, main.h, 0.0, tint);
        }
        // Shapes go under the pictures of their layer: the shade over the haze needs a layer of its own.
        p.layer();
        p.gradient(main.x, main.y, main.w, main.h, 0.0, fade(GROUND, 0x33), GROUND, 0.0, 0);
        let (cx, cy) = (main.x + main.w * 0.5, main.y + main.h * 0.3);
        p.glow(cx - main.w * 0.5, cy - main.h * 0.5, main.w, main.h, main.w * 0.5, main.w * 0.3, fade(GROUND, 0x40));
    }
    let beat = s.telemetry.decks[d].peak.clamp(0.0, 1.0);
    let calm = s.settings.on(crate::settings::Opt::Calm);
    let lift = if calm { 0.4 } else { 0.25 + beat * 0.75 };
    let foot = main.y + main.h;
    let a = (lift * 0x48 as f32) as u32;
    p.glow(
        main.x + main.w * 0.1,
        foot - main.h * 0.28,
        main.w * 0.38,
        main.h * 0.4,
        main.w * 0.2,
        main.w * 0.14,
        fade(PINK, a),
    );
    p.glow(
        main.x + main.w * 0.52,
        foot - main.h * 0.24,
        main.w * 0.38,
        main.h * 0.4,
        main.w * 0.2,
        main.w * 0.14,
        fade(VIOLET, a),
    );
}

/// Each part sung, once: one lane for a solo, two for a duet.
fn lanes_of(g: &Sing) -> Vec<usize> {
    let mut l: Vec<usize> = g.parts.iter().map(|p| p.part).collect();
    l.sort_unstable();
    l.dedup();
    if l.is_empty() {
        l.push(0);
    }
    l.truncate(2);
    l
}

/// The way back, the cover with the song's name, and pills telling the key, tempo, guide and state.
fn head(p: &mut Painter, s: &mut State, r: Rect, pad: f32, wide: bool) {
    let Some(g) = s.games.karaoke.sing.as_ref() else { return };
    let (title, artist, status, words) = (g.title.clone(), g.artist.clone(), g.status.clone(), g.words_are);
    let narrow = r.w < 600.0;
    round(p, s, Rect::new(r.x + 4.0, r.y + 2.0, TOUCH, TOUCH), Tap::Stop, |p, c| chevron_left(p, c, 9.0, INK));
    // The levels in one touch, beside the settings where those fold away.
    let mut right = r.x + r.w - TOUCH - 4.0;
    if !wide {
        round(p, s, Rect::new(right, r.y + 2.0, TOUCH, TOUCH), Tap::Panel, |p, c| sliders(p, c, 14.0, INK));
        right -= TOUCH + 4.0;
    }
    round(p, s, Rect::new(right, r.y + 2.0, TOUCH, TOUCH), Tap::Mixer, |p, c| mic(p, c, 12.0, INK));
    let cy = r.y + 56.0;
    let cs = 52.0;
    p.glow(r.x + pad, cy + 6.0, cs, cs, 10.0, 16.0, fade(rgb(0x000000), 0xa0));
    sung_cover(p, s, Rect::new(r.x + pad, cy, cs, cs), 10.0);
    let tx = r.x + pad + cs + 14.0;
    let tw = if narrow { r.w - tx - pad } else { r.w * 0.45 };
    p.text_in(tx, cy + 22.0, tw, st(19.0, Weight::Bold, INK), &title);
    p.text_in(tx, cy + 43.0, tw, st(13.0, Weight::Regular, MUTED), &artist);
    // Pills, right of the name when wide, under it when not.
    let k = &s.games.karaoke;
    let mut pills: Vec<(String, u32, bool)> = Vec::new();
    if !status.is_empty() {
        pills.push((status, GOLD, true));
    }
    match words {
        Words::Finding => pills.push(("Finding lyrics".into(), GOLD, true)),
        Words::Timing => pills.push(("Timing lyrics".into(), GOLD, true)),
        Words::Timed | Words::None => {}
    }
    let tempo = 100.0 + f64::from(k.tempo) * TEMPO_STEP * 100.0;
    pills.push((format!("Key {:+}", k.key), OK, false));
    pills.push((format!("Tempo {tempo:.0}%"), CYAN, false));
    pills.push((
        if k.guide { "Guide on" } else { "Guide off" }.to_string(),
        if k.guide { PINK } else { DIMMER },
        false,
    ));
    let frame = k.frame;
    let style = st(12.0, Weight::Semibold, INK);
    let (mut x, py) = if narrow { (r.x + pad, cy + cs + 10.0) } else { (0.0, cy + 12.0) };
    let widths: Vec<f32> = pills.iter().map(|(t, ..)| p.text_width(style, t) + 30.0).collect();
    if !narrow {
        x = r.x + r.w - pad - widths.iter().sum::<f32>() - 8.0 * (widths.len() - 1) as f32;
    }
    for ((text, dot, spin), w) in pills.iter().zip(widths) {
        if narrow && x + w > r.x + r.w - pad {
            break;
        }
        p.outlined(x, py, w, 28.0, 14.0, fade(WHITE, 0x0c), 1.0, LINE);
        if *spin {
            spinner(p, (x + 13.0, py + 14.0), 4.5, frame, *dot);
        } else {
            p.glow(x + 9.0, py + 10.0, 8.0, 8.0, 4.0, 5.0, fade(*dot, 0x90));
            p.disc(x + 13.0, py + 14.0, 3.5, *dot, *dot);
        }
        p.text(x + 22.0, py + 18.5, style, text);
        x += w + 8.0;
    }
    if s.games.karaoke.sing.as_ref().is_some_and(|g| g.parts.len() > 1) && !narrow && r.h >= 600.0 {
        // Every singer's face with points, in a row under the pills.
        let g = s.games.karaoke.sing.as_ref().map(|g| {
            g.parts.iter().map(|p| (p.name.clone(), p.colour, p.level, p.scorer.totals().points)).collect::<Vec<_>>()
        });
        let mut fx = r.x + r.w - pad;
        for (name, colour, level, pts) in g.unwrap_or_default().into_iter().rev() {
            let label = thousands(pts as i64);
            let w = p.text_width(st(13.0, Weight::Bold, INK), &label) + 42.0;
            fx -= w;
            face(p, (fx + 14.0, cy + 58.0), 12.0, colour, &name, level * 8.0);
            p.text(fx + 32.0, cy + 63.0, st(13.0, Weight::Bold, colour), &label);
            fx -= 10.0;
        }
    }
}

/// What the words say while there are none to sing: being looked for, timed, or none found.
fn words_note(g: &Sing) -> Option<&'static str> {
    match g.words_are {
        _ if g.lines.iter().any(|l| !l.is_empty()) => None,
        Words::Finding => Some("Looking up the lyrics..."),
        Words::Timing => Some("Timing the lyrics to the voice..."),
        Words::None => Some("No lyrics found for this song. Sing it your way!"),
        Words::Timed => None,
    }
}

/// The sizes of the lines: the one sung, the one before, the next and the one after, by the width there is.
fn sizes(w: f32, duet: bool) -> [f32; 4] {
    let vw = w / 100.0;
    let cur = (vw * 4.3).clamp(30.0, 58.0) * if duet { 0.82 } else { 1.0 };
    [cur, (vw * 2.0).clamp(16.0, 22.0), (vw * 2.5).clamp(20.0, 30.0), (vw * 2.0).clamp(16.0, 24.0)]
}

/// The line now sung, wiped word by word, with the one before small and dim over it and the next two fading
/// under it; or the song's name before the first, dots counting in after a long break, and a word while the
/// lyrics are looked for.
fn lyrics(p: &mut Painter, r: Rect, lines: &[Line], g: &Sing, tint: Option<u32>, calm: bool) {
    let at = g.at;
    let [cur_px, prev_px, next_px, next2_px] = sizes(r.w, tint.is_some());
    // Where four lines do not fit, the line sung and the next alone; where those do not either, drawn smaller.
    let tall = (cur_px + prev_px + next_px + next2_px) * 1.15 + 56.0;
    let short = r.h < tall;
    // Where there is room to spare the lines grow a little, up to a quarter, to fill it.
    let fit = if short { (r.h / ((cur_px + next_px) * 1.15 + 22.0)).min(1.0) } else { (r.h / tall).clamp(1.0, 1.25) };
    let [cur_px, prev_px, next_px, next2_px] = [cur_px * fit, prev_px * fit, next_px * fit, next2_px * fit];
    let mid = r.y + r.h * 0.5;
    let cur = lines.iter().rposition(|l| l.start() - 0.35 <= at);
    let Some(i) = cur else {
        // Before the first line: the song's name large, who sings it, and the first words to come.
        let tp = (r.w * 0.05).clamp(34.0, 64.0).min(r.h * 0.22);
        let first = lines.first();
        let below = if first.is_some() || words_note(g).is_some() { next_px + 36.0 } else { 0.0 };
        let top = mid - (tp + 30.0 + below) * 0.5;
        if tint.is_none() {
            centred(p, Rect::new(r.x, top, r.w, tp), st(tp, Weight::Bold, INK), &g.title);
            centred(p, Rect::new(r.x, top + tp + 8.0, r.w, 22.0), st(18.0, Weight::Regular, MUTED), &g.artist);
        }
        let y = top + tp + 30.0 + 30.0;
        if let Some(first) = first {
            countdown(p, r, y - 24.0, first.start() - at, calm);
            centred(p, Rect::new(r.x, y, r.w, next_px), st(next_px, Weight::Bold, fade(INK, 0x6b)), &first.text());
        } else if let Some(note) = words_note(g) {
            centred(p, Rect::new(r.x, y, r.w, 18.0), st(14.0, Weight::Regular, MUTED), note);
        }
        return;
    };
    let line = &lines[i];
    let gap_after = lines.get(i + 1).map(|n| n.start() - line.end());
    let resting = at > line.end() + 1.2 && gap_after.is_some_and(|gap| gap > 4.5);
    let (rows, big_px) = wrap(p, line, cur_px, r.w * 0.92);
    let row_h = big_px * 1.15;
    // The stack as laid: the line before, a gap, the line sung, a gap, the next, a gap, the one after.
    let prev = i.checked_sub(1).and_then(|n| lines.get(n)).filter(|_| !short);
    let (next, next2) = (lines.get(i + 1), lines.get(i + 2).filter(|_| tint.is_none() && !short));
    let [prev_px, next2_px] = if short { [0.0; 2] } else { [prev_px, next2_px] };
    let (g1, g2, g3) = if short { (0.0, 22.0 * fit, 0.0) } else { (24.0 * fit, 22.0 * fit, 10.0 * fit) };
    let block = prev_px * 1.15 + g1 + row_h * rows.len() as f32 + g2 + next_px * 1.15 + g3 + next2_px * 1.15;
    // The stack slides up a little as a new line comes in.
    let k = if calm { 1.0 } else { ((at - (line.start() - 0.35)) / 0.35).clamp(0.0, 1.0) as f32 };
    let rise = (1.0 - (1.0 - (1.0 - k) * (1.0 - k))) * big_px * 0.4;
    let mut y = mid - block * 0.5 + rise;
    if let Some(prev) = prev {
        let style = st(prev_px, Weight::Bold, fade(DIMMER, (0xff as f32 * k) as u32));
        centred(p, Rect::new(r.x, y, r.w, prev_px), style, &prev.text());
    }
    y += prev_px * 1.15 + g1;
    if resting && let Some(next) = next {
        countdown(p, r, y - 18.0, next.start() - at, calm);
    }
    // Unsung words a faint white, lit white running into rose, sung ones glowing in the singer's colour.
    let unsung = fade(INK, if resting { 0x28 } else { 0x61 });
    let (lit, edge) = match tint {
        Some(t) => (mix(t, WHITE, 0.7), mix(t, WHITE, 0.45)),
        None => (WHITE, rgb(0xffd2e4)),
    };
    let glow = tint.unwrap_or(PINK);
    for row in &rows {
        let base = y + big_px * 0.82;
        let style = st(big_px, Weight::Bold, unsung);
        let w: f32 = row.iter().map(|&j| p.text_width(style, &line.notes[j].text)).sum();
        let mut x = r.x + (r.w - w) * 0.5;
        for &j in row {
            let note = &line.notes[j];
            let nw = p.text_width(style, &note.text);
            let done = ((at - note.start) / note.length.max(0.05)).clamp(0.0, 1.0) as f32;
            let gold = note.kind == Kind::Golden;
            p.text(x, base, Style { colour: if gold { fade(GOLD, 0x90) } else { unsung }, ..style }, &note.text);
            if done >= 1.0 {
                let halo = fade(if gold { GOLD } else { glow }, 0x5a);
                p.text_soft(x, base, f32::INFINITY, Style { colour: halo, ..style }, &note.text, big_px * 0.45);
                p.text(x, base, Style { colour: if gold { GOLD } else { edge }, ..style }, &note.text);
            } else if done > 0.0 {
                let ink = if gold { GOLD } else { lit };
                p.text_through(x, base, nw * done, 0.0, big_px * 0.25, Style { colour: ink, ..style }, &note.text);
            }
            x += nw;
        }
        y += row_h;
    }
    y += g2;
    if let Some(next) = next {
        centred(p, Rect::new(r.x, y, r.w, next_px), st(next_px, Weight::Bold, fade(INK, 0x6b)), &next.text());
    }
    y += next_px * 1.15 + g3;
    if let Some(next2) = next2 {
        centred(p, Rect::new(r.x, y, r.w, next2_px), st(next2_px, Weight::Bold, fade(INK, 0x33)), &next2.text());
    }
}

/// The line's syllables laid in rows that fit `room`, the size shrunk first down to 70 %.
fn wrap(p: &Painter, line: &Line, px: f32, room: f32) -> (Vec<Vec<usize>>, f32) {
    let shown: Vec<usize> = (0..line.notes.len()).filter(|&j| line.notes[j].text != "~").collect();
    let style = |px| st(px, Weight::Bold, INK);
    let whole: f32 = shown.iter().map(|&j| p.text_width(style(px), &line.notes[j].text)).sum();
    let px = if whole > room { (px * room / whole).max(px * 0.7) } else { px };
    let mut rows = vec![Vec::new()];
    let mut w = 0.0;
    for &j in &shown {
        let t = &line.notes[j].text;
        let nw = p.text_width(style(px), t);
        // A row breaks only where a word starts.
        if w + nw > room && w > 0.0 && t.starts_with(' ') || w + nw > room * 1.08 && w > 0.0 {
            rows.push(Vec::new());
            w = 0.0;
        }
        if let Some(row) = rows.last_mut() {
            row.push(j);
        }
        w += nw;
    }
    (rows, px)
}

/// Three dots counting the last seconds before a line after a break, lit one by one as they run out.
fn countdown(p: &mut Painter, r: Rect, y: f32, left: f64, calm: bool) {
    if !(0.0..=3.0).contains(&left) {
        return;
    }
    let lit = left.ceil() as i32;
    for n in 0..3 {
        let x = r.x + r.w * 0.5 + (n as f32 - 1.0) * 28.0;
        let on = 3 - n <= lit;
        let pulse = if calm || !on { 1.0 } else { 1.0 + 0.15 * ((left.fract() as f32) * std::f32::consts::PI).sin() };
        if on {
            p.glow(x - 9.0, y - 9.0, 18.0, 18.0, 9.0, 16.0, fade(PINK, 0xa0));
            p.disc(x, y, 7.0 * pulse * 1.15, PINK, PINK);
        } else {
            p.disc(x, y, 7.0, fade(WHITE, 0x1f), fade(WHITE, 0x1f));
        }
    }
}

/// The last line's rating rising over the pitch lane, and the streak under it.
fn popup(p: &mut Painter, r: Rect, part: &Part, at: f64, calm: bool) {
    let Some((when, grade)) = part.rated else { return };
    let age = (at - when) as f32;
    if !(0.0..1.4).contains(&age) {
        return;
    }
    let k = (age / 0.25).min(1.0);
    let pop = if calm { 1.0 } else { 1.0 + (1.0 - k) * 0.6 - (k * std::f32::consts::PI).sin() * 0.08 };
    let a = (((1.4 - age) / 0.4).clamp(0.0, 1.0) * 255.0) as u32;
    let px = (24.0 * pop).round();
    let word = RATINGS[usize::from(grade.min(4))];
    // Over the pitch lane's top right corner, above the note readout, or just over a short lane; rising.
    let y = if r.h >= 160.0 { r.y + 34.0 } else { r.y - 22.0 } - if calm { 0.0 } else { age * 10.0 };
    let w = p.text_width(st(px, Weight::Bold, INK), word);
    let x = r.x + r.w - w - 12.0;
    let c = match grade {
        0 => GOLD,
        1 => PINK,
        2 => MAGENTA,
        3 => CYAN,
        _ => DIMMER,
    };
    p.text_soft(x, y, f32::INFINITY, st(px, Weight::Bold, fade(c, a * 3 / 4)), word, 10.0);
    if grade <= 1 {
        let style = st(px, Weight::Bold, fade(WHITE, a));
        let mut at_x = x;
        let mut buf = [0u8; 4];
        let total = w.max(1.0);
        for ch in word.chars() {
            let one = ch.encode_utf8(&mut buf);
            let cw = p.text_width(style, one);
            let tone = if grade == 0 { mix(GOLD, WHITE, (at_x - x) / total * 0.6) } else { sweep((at_x - x) / total) };
            p.text(at_x, y, Style { colour: fade(tone, a), ..style }, one);
            at_x += cw;
        }
    } else {
        p.text(x, y, st(px, Weight::Bold, fade(c, a)), word);
    }
    if part.streak > 2 {
        let line = format!("x{} STREAK", part.streak);
        let sw = p.text_width(st(12.0, Weight::Bold, INK), &line);
        p.text(r.x + r.w - sw - 12.0, y + 20.0, st(12.0, Weight::Bold, fade(MUTED, a)), &line);
    }
}

/// The note name of a pitch, with its octave.
fn name_of(m: i32) -> (&'static str, i32) {
    (NAMES[m.rem_euclid(12) as usize], m.div_euclid(12) - 1)
}

/// The lane: rows a semitone high, the notes as bars from the past into what is ahead, the singers' trails
/// up to now with a glow where they are on the note, and the readout of the note sung. Returns the middle
/// pitch eased toward the notes in view.
#[allow(clippy::too_many_arguments)]
fn pitch_lane(
    p: &mut Painter,
    r: Rect,
    lines: &[Line],
    parts: &[&Part],
    at: f64,
    key: i8,
    mid: f32,
    frame: u64,
    calm: bool,
) -> f32 {
    let key = i32::from(key);
    p.glow(r.x, r.y + 8.0, r.w, r.h, 14.0, 24.0, fade(rgb(0x000000), 0x80));
    p.outlined(r.x, r.y, r.w, r.h, 14.0, fade(rgb(0x0d0b13), 0xe8), 1.0, LINE);
    let ro = if r.w < 600.0 { 92.0 } else { 128.0 };
    let plot = Rect::new(r.x + 1.0, r.y + 1.0, r.w - ro - 2.0, r.h - 2.0);
    p.rect(plot.x + plot.w, r.y + 10.0, 1.0, r.h - 20.0, 0.0, LINE);
    let (t0, t1) = (at - PAST, at + AHEAD);
    let notes = || {
        lines
            .iter()
            .filter(move |l| l.end() > t0 && l.start() < t1)
            .flat_map(|l| l.notes.iter())
            .filter(|n| n.kind != Kind::Free)
    };
    let mut pitches: Vec<i32> = notes().filter(|n| n.end() > t0 && n.start < t1).map(|n| n.pitch + key).collect();
    if pitches.is_empty() {
        pitches
            .extend(parts.iter().flat_map(|p| p.trail.iter()).filter(|f| f.1.is_finite()).map(|f| f.1.round() as i32));
    }
    pitches.sort_unstable();
    let want = pitches.get(pitches.len() / 2).map_or(mid, |&m| m as f32);
    let mid = if mid <= 0.0 || calm { want } else { mid + (want - mid) * 0.06 };
    let span = (pitches.last().zip(pitches.first()).map_or(0, |(h, l)| h - l) as f32 * 0.5 + 3.0).max(7.0);
    let (lo, hi) = (mid - span, mid + span);
    let x_of = |t: f64| plot.x + ((t - t0) / (t1 - t0)) as f32 * plot.w;
    let y_of = |m: f32| plot.y + plot.h - 8.0 - (m - lo) / (hi - lo) * (plot.h - 16.0);
    let row = (plot.h - 16.0) / (hi - lo);
    // Rows: a hairline each semitone, the Cs lit and named, a G named when there is room.
    for m in lo.floor() as i32..=hi.ceil() as i32 {
        let y = y_of(m as f32);
        if y < plot.y + 4.0 || y > plot.y + plot.h - 4.0 {
            continue;
        }
        let c = m.rem_euclid(12) == 0;
        let lit = if c { fade(PINK, 0x40) } else { fade(WHITE, 0x0a) };
        p.rect(plot.x + 8.0, y, plot.w - 16.0, 1.0, 0.0, lit);
        if c || (row >= 11.0 && m.rem_euclid(12) == 7) || row >= 16.0 && [2, 4, 5, 9, 11].contains(&m.rem_euclid(12)) {
            let (n, o) = name_of(m);
            let ink = if c { fade(rgb(0xff78aa), 0xe0) } else { fade(WHITE, 0x48) };
            p.text(plot.x + 12.0, y - 3.0, st(10.0, Weight::Semibold, ink), &format!("{n}{o}"));
        }
    }
    let nx = x_of(at);
    // The notes: bars outlined faintly, golden ones gold; what was sung on them filled with light.
    let bar = (row * 0.86).clamp(6.0, 16.0);
    for n in notes() {
        let (x0, x1) = (x_of(n.start).max(plot.x + 4.0), x_of(n.end()).min(plot.x + plot.w - 4.0));
        if x1 <= x0 + 1.0 {
            continue;
        }
        let y = y_of((n.pitch + key) as f32) - bar * 0.5;
        let gold = n.kind == Kind::Golden;
        let edge = if gold { fade(GOLD, 0xc0) } else { fade(WHITE, 0x40) };
        if gold {
            p.glow(x0, y, x1 - x0, bar, bar * 0.5, 10.0, fade(GOLD, 0x40));
        }
        p.outlined(x0, y, x1 - x0, bar, bar * 0.5, if gold { fade(GOLD, 0x30) } else { fade(WHITE, 0x12) }, 1.0, edge);
        let mut sung = 0;
        let mut on = 0;
        for part in parts {
            for &(t, _, credit) in part.trail.iter().filter(|f| f.0 >= n.start && f.0 < n.end()) {
                let _ = t;
                sung += 1;
                on += u32::from(credit >= 0.5);
            }
        }
        if sung > 0 && on * 2 >= sung {
            let x_end = x_of(n.end().min(at)).min(x1);
            if x_end > x0 {
                let c = parts.first().map_or(PINK, |p| p.colour);
                let fill = if gold { GOLD } else { c };
                p.glow(x0, y, x_end - x0, bar, bar * 0.5, 12.0, fade(fill, 0x80));
                p.rect(x0, y, x_end - x0, bar, bar * 0.5, mix(fill, WHITE, 0.25));
            }
        }
    }
    // The trails: each voice thin and clear, and thick with a glow where it is on the note.
    for part in parts {
        let mut last: Option<(f32, f32, f32, f64)> = None;
        for &(t, m, credit) in &part.trail {
            if t < t0 || !m.is_finite() {
                last = None;
                continue;
            }
            let pt = (x_of(t), y_of(m));
            if let Some((lx, ly, lc, lt)) = last.filter(|l| t - l.3 < 0.08) {
                let _ = lt;
                p.line((lx, ly), pt, 1.6, fade(CYAN, 0x90));
                if credit >= 0.5 && lc >= 0.5 {
                    let k = (pt.0 - plot.x) / plot.w.max(1.0);
                    let c = if parts.len() > 1 || part.colour != CYAN {
                        mix(part.colour, sweep(k), 0.35)
                    } else {
                        sweep(k)
                    };
                    p.line((lx, ly), pt, 9.0, fade(c, 0x30));
                    p.line((lx, ly), pt, 3.6, c);
                }
            }
            last = Some((pt.0, pt.1, credit, t));
        }
        // The head of the trail: a bright point with sparks while on the note.
        if let Some(&(t, m, credit)) = part.trail.back()
            && m.is_finite()
            && at - t < 0.25
        {
            let (hx, hy) = (x_of(t), y_of(m));
            let c = if credit >= 0.5 { PINK } else { CYAN };
            p.glow(hx - 10.0, hy - 10.0, 20.0, 20.0, 10.0, 10.0, fade(c, 0xa0));
            p.disc(hx, hy, 4.5, WHITE, c);
            if credit >= 0.5 && !calm {
                for i in 0..6u64 {
                    let seed = (frame / 2 + i * 7) % 24;
                    let life = seed as f32 / 24.0;
                    let ang = (i as f32 * 1.7 + (frame / 48) as f32) % std::f32::consts::TAU;
                    let d = 6.0 + life * 22.0;
                    let a = ((1.0 - life) * 200.0) as u32;
                    p.disc(
                        hx - d * ang.cos().abs(),
                        hy - d * ang.sin(),
                        1.8,
                        fade(sweep(life), a),
                        fade(sweep(life), a),
                    );
                }
            }
        }
    }
    p.rect(nx - 0.5, plot.y + 6.0, 1.0, plot.h - 12.0, 0.0, fade(WHITE, 0x30));
    // The legend, top right of the plot.
    let lg = st(10.5, Weight::Regular, MUTED);
    let lx = plot.x + plot.w - 170.0;
    if plot.w > 360.0 {
        p.rect(lx, plot.y + 13.0, 10.0, 2.0, 1.0, CYAN);
        p.text(lx + 14.0, plot.y + 17.0, lg, "Your voice");
        across(p, Rect::new(lx + 82.0, plot.y + 13.0, 10.0, 2.0), 1.0, MAGENTA, PINK);
        p.text(lx + 96.0, plot.y + 17.0, lg, "On the note");
    }
    // The readout: the note now sung, a tuner and how far off it is.
    let rr = Rect::new(plot.x + plot.w, r.y, ro, r.h);
    let live = parts.first().and_then(|p| p.trail.back()).filter(|f| f.1.is_finite() && at - f.0 < 0.2);
    let mid_y = rr.y + rr.h * 0.42;
    match live {
        Some(&(_, m, _)) => {
            let near = m.round() as i32;
            let (n, o) = name_of(near);
            let big = st((ro * 0.3).min(r.h * 0.26), Weight::Bold, INK);
            let w = p.text_width(big, n);
            let ox = rr.x + (rr.w - w - 12.0) * 0.5;
            p.text(ox, mid_y, big, n);
            p.text(ox + w + 1.0, mid_y + 2.0, st(12.0, Weight::Semibold, MUTED), &o.to_string());
            let cents = ((m - near as f32) * 100.0).round() as i32;
            tuner(p, Rect::new(rr.x + 14.0, mid_y + 12.0, rr.w - 28.0, 6.0), cents);
            let line = format!("{cents:+} ct sung");
            centred(p, Rect::new(rr.x, mid_y + 22.0, rr.w, 20.0), st(11.0, Weight::Regular, MUTED), &line);
        }
        None => {
            centred(
                p,
                Rect::new(rr.x, mid_y - 30.0, rr.w, 40.0),
                st((ro * 0.28).min(r.h * 0.24), Weight::Bold, DIMMER),
                "-",
            );
            tuner(p, Rect::new(rr.x + 14.0, mid_y + 12.0, rr.w - 28.0, 6.0), i32::MIN);
            // The mic's state in words, so a quiet start is not taken for a dead microphone.
            let (said, tint) = match parts.first() {
                Some(v) if v.voice.is_none() => ("no microphone", RED),
                Some(v) if !v.heard.0 => ("waiting for the mic", DIMMER),
                Some(v) if v.level > 0.004 => ("mic hears you", OK),
                _ => ("mic on: sing to begin", DIMMER),
            };
            centred(p, Rect::new(rr.x, mid_y + 22.0, rr.w, 20.0), st(11.0, Weight::Regular, tint), said);
        }
    }
    mid
}

/// A bar red at both ends and green in the middle, with a needle at `cents` (none for `i32::MIN`).
fn tuner(p: &mut Painter, r: Rect, cents: i32) {
    let half = r.w * 0.5;
    across(p, Rect::new(r.x, r.y, half, r.h), 3.0, fade(RED, 0xa0), fade(OK, 0xc0));
    across(p, Rect::new(r.x + half, r.y, half, r.h), 3.0, fade(OK, 0xc0), fade(RED, 0xa0));
    if cents != i32::MIN {
        let x = r.x + half + (cents.clamp(-50, 50) as f32 / 50.0) * half;
        p.glow(x - 4.0, r.y - 5.0, 8.0, r.h + 10.0, 2.0, 6.0, fade(WHITE, 0x90));
        p.rect(x - 1.5, r.y - 4.0, 3.0, r.h + 8.0, 1.5, WHITE);
    }
}

/// Restart, play or pause, the time along the song with its verses marked, the voices' levels, the score
/// with its streak, and Rec.
fn transport(p: &mut Painter, s: &mut State, r: Rect, narrow: bool) {
    let Some(g) = s.games.karaoke.sing.as_ref() else { return };
    let d = g.deck;
    let (at, paused) = (g.at, g.paused);
    let length = s.decks[d].loaded.as_ref().map_or(0.0, |l| l.frames as f64 / f64::from(l.rate.max(1)));
    let starts: Vec<f64> = g.lines.first().map_or(Vec::new(), |ls| {
        ls.iter()
            .enumerate()
            .filter(|(n, l)| *n == 0 || l.start() - ls[n - 1].end() > 4.0)
            .map(|(_, l)| l.start())
            .collect()
    });
    let levels: Vec<(f32, u32)> = g.parts.iter().map(|p| (p.level, p.colour)).collect();
    let (points, streak): (f64, u32) = g.parts.first().map_or((0.0, 0), |p| (p.scorer.totals().points, p.streak));
    let rec = !s.games.karaoke.no_takes;
    let frame = s.games.karaoke.frame;
    let (row1, row2) =
        if narrow { (Rect::new(r.x, r.y, r.w, 40.0), Rect::new(r.x, r.y + 44.0, r.w, r.h - 44.0)) } else { (r, r) };
    let cy = row2.y + row2.h * 0.5;
    round(p, s, Rect::new(row2.x, cy - 24.0, TOUCH, TOUCH), Tap::Restart, |p, c| restart(p, c, 14.0, MUTED));
    let pc = (row2.x + 48.0 + 34.0, cy);
    let pdown = s.pressed(tap(Tap::Pause));
    let pr = if pdown { 24.0 } else { 26.0 };
    p.glow(pc.0 - pr, pc.1 - pr + 6.0, pr * 2.0, pr * 2.0, pr, 16.0, fade(rgb(0x000000), 0xa0));
    p.disc(pc.0, pc.1, pr, WHITE, mix(WHITE, MUTED, 0.15));
    if paused {
        play(p, (pc.0 + 2.0, pc.1), 11.0, rgb(0x0b0a10));
    } else {
        pause(p, pc, 11.0, rgb(0x0b0a10));
    }
    hit(s, Rect::new(pc.0 - 28.0, pc.1 - 28.0, 56.0, 56.0), tap(Tap::Pause));
    // Right side: Rec, the score, the levels.
    let rec_w = 76.0;
    let rx = row2.x + row2.w - rec_w;
    let rd = s.pressed(tap(Tap::Rec));
    p.outlined(rx, cy - 19.0, rec_w, 38.0, 10.0, if rd { RAISE2 } else { fade(WHITE, 0x0c) }, 1.0, LINE2);
    let beat = if rec && !paused { 0.6 + 0.4 * ((frame as f32 / 30.0).sin() * 0.5 + 0.5) } else { 0.0 };
    let dot = if rec { fade(RED, (155.0 + 100.0 * beat) as u32) } else { DIMMER };
    if rec {
        p.glow(rx + 12.0, cy - 6.0, 12.0, 12.0, 6.0, 8.0, fade(RED, (beat * 160.0) as u32));
    }
    p.disc(rx + 18.0, cy, 5.0, dot, dot);
    p.text(rx + 30.0, cy + 5.0, st(13.0, Weight::Bold, if rec { INK } else { MUTED }), "Rec");
    hit(s, Rect::new(rx, cy - 24.0, rec_w, TOUCH), tap(Tap::Rec));
    let pts = thousands(points as i64);
    let big = st(22.0, Weight::Bold, INK);
    let pw = p.text_width(big, &pts).max(70.0);
    let sx = rx - 14.0 - pw;
    p.text(sx, cy + 4.0, big, &pts);
    let sub = if streak > 1 { format!("{streak}x STREAK") } else { "SCORE".to_string() };
    caps(p, sx, cy + 18.0, &sub);
    let mut mx = sx - 14.0 - 9.0 * levels.len() as f32;
    for (level, colour) in &levels {
        let h = 30.0;
        let k = (level * 8.0).clamp(0.0, 1.0);
        p.rect(mx, cy - h * 0.5, 5.0, h, 2.5, RAISE2);
        p.gradient(mx, cy + h * 0.5 - h * k, 5.0, h * k, 2.5, mix(*colour, WHITE, 0.2), OK, 0.0, 0);
        mx += 9.0;
    }
    // The time line: in its own row when narrow.
    let (lx, lw) = if narrow {
        (row1.x, row1.w)
    } else {
        let lx = pc.0 + 40.0;
        (lx, (sx - 14.0 - 9.0 * levels.len() as f32 - 16.0 - lx).max(80.0))
    };
    let ly = if narrow { row1.y + row1.h * 0.5 } else { cy };
    let ts = st(12.0, Weight::Regular, MUTED);
    p.text(lx, ly + 4.0, ts, &clock(at));
    let total = clock(length);
    let tw = p.text_width(ts, &total);
    p.text(lx + lw - tw, ly + 4.0, ts, &total);
    let bx = lx + 40.0;
    let bw = (lw - 40.0 - tw - 12.0).max(10.0);
    let k = if length > 0.0 { (at / length).clamp(0.0, 1.0) as f32 } else { 0.0 };
    p.rect(bx, ly - 2.0, bw, 4.0, 2.0, RAISE2);
    if k > 0.0 {
        across(p, Rect::new(bx, ly - 2.0, (bw * k).max(4.0), 4.0), 2.0, MAGENTA, PINK);
    }
    for t in starts.iter().filter(|_| length > 0.0) {
        let x = bx + bw * (*t / length).clamp(0.0, 1.0) as f32;
        p.rect(x - 0.5, ly - 5.0, 1.5, 10.0, 0.5, fade(WHITE, 0x50));
    }
    p.glow(bx + bw * k - 6.0, ly - 6.0, 12.0, 12.0, 6.0, 6.0, fade(PINK, 0x80));
    p.disc(bx + bw * k, ly, 4.5, WHITE, WHITE);
}

/// The card shown while the song gets ready: its cover and name, and the steps done, under way and to come.
fn loading(p: &mut Painter, s: &mut State, r: Rect) {
    let Some(g) = s.games.karaoke.sing.as_ref() else { return };
    let d = g.deck;
    let loaded = !s.decks[d].loading && s.decks[d].loaded.is_some();
    let stems = s.telemetry.decks[d].stems > 0 || g.started;
    let melody_done = g.melody.is_none() && g.started;
    let (title, artist, from_file, frame) = (g.title.clone(), g.artist.clone(), g.from_file, s.games.karaoke.frame);
    p.layer();
    p.rect(r.x, r.y, r.w, r.h, 0.0, fade(GROUND, 0xb8));
    let w = (r.w - 32.0).min(420.0);
    let c = Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - 340.0).max(16.0) * 0.45, w, 340.0);
    card(p, c, 20.0);
    let cs = 104.0;
    let cover_r = Rect::new(c.x + (c.w - cs) * 0.5, c.y + 22.0, cs, cs);
    p.glow(cover_r.x, cover_r.y + 10.0, cs, cs, 14.0, 22.0, fade(rgb(0x000000), 0xb0));
    sung_cover(p, s, cover_r, 14.0);
    centred(p, Rect::new(c.x + 16.0, c.y + 142.0, c.w - 32.0, 30.0), st(21.0, Weight::Bold, INK), &title);
    centred(p, Rect::new(c.x + 16.0, c.y + 168.0, c.w - 32.0, 20.0), st(13.0, Weight::Regular, MUTED), &artist);
    let third = if from_file { "Reading the notes" } else { "Finding the melody" };
    let steps = [("Loading the song", loaded), ("Taking the voice out", stems), (third, melody_done)];
    let now = steps.iter().position(|s| !s.1);
    for (n, (label, done)) in steps.iter().enumerate() {
        let y = c.y + 210.0 + n as f32 * 30.0;
        let x = c.x + 34.0;
        if *done {
            check(p, (x, y - 4.0), 12.0, OK);
        } else if now == Some(n) {
            spinner(p, (x, y - 4.0), 6.0, frame, PINK);
        } else {
            p.arc(x, y - 4.0, 6.0, 1.5, 0.0, 1.0, DIMMER);
        }
        let ink = if now == Some(n) {
            INK
        } else if *done {
            MUTED
        } else {
            DIMMER
        };
        p.text(x + 20.0, y + 1.0, st(14.0, Weight::Regular, ink), label);
    }
    let sub = "Songs start as soon as the voice is out; the rest is worked out while you sing.";
    p.text_in(c.x + 28.0, c.y + c.h - 20.0, c.w - 56.0, st(11.5, Weight::Regular, DIMMER), sub);
}

/// The settings pane: its parts as tabs, then each part's chips, switches and sliders.
fn panel(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, if s.games.karaoke.panel { 18.0 } else { 0.0 }, rgb(0x100d17));
    p.rect(r.x, r.y, 1.0, r.h, 0.0, LINE);
    hit(s, r, tap(Tap::Pane(s.games.karaoke.pane as u8)));
    let pad = 18.0;
    let x0 = r.x + pad;
    let w = r.w - pad * 2.0;
    let mut y = r.y + 14.0;
    // The tabs, in a well, the open one raised.
    let tabs = Rect::new(x0, y, w, TOUCH);
    p.outlined(tabs.x, tabs.y + 4.0, tabs.w, 40.0, 11.0, fade(WHITE, 0x08), 1.0, LINE);
    let tw = w / 4.0;
    let open = s.games.karaoke.pane;
    for (n, pane) in Pane::ALL.iter().enumerate() {
        let t = Rect::new(tabs.x + n as f32 * tw, tabs.y, tw, TOUCH);
        if *pane == open {
            p.rect(t.x + 4.0, t.y + 8.0, t.w - 8.0, 32.0, 8.0, fade(WHITE, 0x1a));
        }
        centred(p, t, st(13.0, Weight::Semibold, if *pane == open { INK } else { MUTED }), pane.name());
        hit(s, t, tap(Tap::Pane(n as u8)));
    }
    y += TOUCH + 18.0;
    let k = &s.games.karaoke;
    let (level, guide, key, tempo, delay, voice_only, no_takes, room, calib) = (
        k.level,
        k.guide,
        k.key,
        k.tempo,
        k.delay,
        k.voice_only,
        k.no_takes,
        k.room.is_some(),
        k.calibrating.is_some(),
    );
    let section = |p: &mut Painter, y: &mut f32, name: &str, line: bool| {
        if line {
            p.rect(x0, *y - 10.0, w, 1.0, 0.0, LINE);
        }
        caps(p, x0, *y + 10.0, name);
        *y += 26.0;
    };
    let value_row = |p: &mut Painter, y: f32, label: &str, value: &str| {
        p.text(x0, y + 16.0, st(13.5, Weight::Semibold, INK), label);
        let vw = p.text_width(st(12.0, Weight::Regular, MUTED), value);
        p.text(x0 + w - vw, y + 16.0, st(12.0, Weight::Regular, MUTED), value);
    };
    match open {
        Pane::Sing => {
            section(p, &mut y, "DIFFICULTY", false);
            let third = (w - 12.0) / 3.0;
            for (n, l) in Level::ALL.iter().enumerate() {
                chip(
                    p,
                    s,
                    Rect::new(x0 + n as f32 * (third + 6.0), y, third, TOUCH),
                    l.name(),
                    level == *l,
                    Tap::Level(n as u8),
                );
            }
            y += TOUCH + 22.0;
            section(p, &mut y, "GUIDE VOICE", true);
            p.text(x0, y + 16.0, st(13.5, Weight::Semibold, INK), "Sing along with the singer");
            p.text_in(x0, y + 34.0, w - 60.0, st(11.5, Weight::Regular, MUTED), "Keeps their voice faintly in the mix");
            switch(p, s, Rect::new(x0 + w - 60.0, y, 60.0, TOUCH), guide, Tap::Guide);
            y += TOUCH + 22.0;
            section(p, &mut y, "KEY", true);
            key_tempo(p, s, x0, &mut y, w, key, tempo, value_row);
            y += 8.0;
            section(p, &mut y, "TAKES", true);
            p.text(x0, y + 16.0, st(13.5, Weight::Semibold, INK), "Keep each take");
            p.text_in(x0, y + 34.0, w - 60.0, st(11.5, Weight::Regular, MUTED), "Saved in Recordings, Karaoke as Opus");
            switch(p, s, Rect::new(x0 + w - 60.0, y, 60.0, TOUCH), !no_takes, Tap::Rec);
            y += TOUCH + 14.0;
            let half = (w - 6.0) * 0.5;
            chip(p, s, Rect::new(x0, y, half, TOUCH), "Voice + song", !voice_only, Tap::VoiceOnly);
            chip(p, s, Rect::new(x0 + half + 6.0, y, half, TOUCH), "Voice only", voice_only, Tap::VoiceOnly);
        }
        Pane::Mics => {
            section(p, &mut y, "SINGERS", false);
            let singers = s.games.karaoke.singers.clone();
            for (i, g) in singers.iter().enumerate().take(6) {
                let colour = super::COLOURS[i % super::COLOURS.len()];
                face(p, (x0 + 16.0, y + 24.0), 14.0, colour, &g.name, 0.0);
                p.text_in(x0 + 40.0, y + 21.0, w - 40.0, st(13.5, Weight::Semibold, INK), &g.name);
                p.text_in(x0 + 40.0, y + 38.0, w - 40.0, st(11.5, Weight::Regular, MUTED), &input_label(&g.input));
                hit(s, Rect::new(x0, y, w, TOUCH), tap(Tap::Input(i as u8)));
                y += TOUCH + 4.0;
            }
            y += 14.0;
            section(p, &mut y, "PHONES", true);
            p.text(x0, y + 16.0, st(13.5, Weight::Semibold, INK), "Phones as mics");
            p.text_in(x0, y + 34.0, w - 60.0, st(11.5, Weight::Regular, MUTED), "Singers join on this network");
            switch(p, s, Rect::new(x0 + w - 60.0, y, 60.0, TOUCH), room, Tap::Room);
            y += TOUCH + 22.0;
            section(p, &mut y, "LATENCY", true);
            delay_rows(p, s, x0, &mut y, w, delay, calib, value_row);
        }
        Pane::Mix => {
            section(p, &mut y, "VOICE", false);
            p.text(x0, y + 16.0, st(13.5, Weight::Semibold, INK), "Hear yourself");
            p.text_in(
                x0,
                y + 34.0,
                w - 60.0,
                st(11.5, Weight::Regular, MUTED),
                "Your voice in the speakers, effects on",
            );
            switch(p, s, Rect::new(x0 + w - 60.0, y, 60.0, TOUCH), s.games.karaoke.hear, Tap::Hear);
            y += TOUCH + 8.0;
            let names: Vec<String> = s.games.karaoke.singers.iter().take(6).map(|g| g.name.clone()).collect();
            let mut rows: Vec<(Slider, String)> =
                names.into_iter().enumerate().map(|(i, n)| (Slider::Gain(i as u8), format!("{n}'s mic"))).collect();
            rows.push((Slider::Monitor, "Heard back".into()));
            rows.extend(
                [(Slider::Reverb, "Reverb"), (Slider::Echo, "Echo"), (Slider::Tune, "Pitch correction")]
                    .map(|(which, label)| (which, label.to_string())),
            );
            for (which, label) in rows {
                level_row(p, s, x0, &mut y, w, which, &label);
            }
            y += 10.0;
            section(p, &mut y, "BACKING", true);
            level_row(p, s, x0, &mut y, w, Slider::Music, "Song");
        }
        Pane::Song => {
            section(p, &mut y, "KEY AND TEMPO", false);
            key_tempo(p, s, x0, &mut y, w, key, tempo, value_row);
            y += 8.0;
            section(p, &mut y, "TIMING", true);
            delay_rows(p, s, x0, &mut y, w, delay, calib, value_row);
            y += 8.0;
            section(p, &mut y, "UP NEXT", true);
            let queue = s.games.karaoke.queue.clone();
            if queue.is_empty() {
                p.text(x0, y + 14.0, st(12.0, Weight::Regular, DIMMER), "Nothing queued");
            }
            for (i, t) in queue.iter().enumerate().take(4) {
                let (title, artist) = t.song.names();
                song_cover(p, s, Rect::new(x0, y + 6.0, 36.0, 36.0), 6.0, &title, t.song.path().as_deref());
                p.text_in(x0 + 46.0, y + 21.0, w - 46.0 - TOUCH, st(13.0, Weight::Semibold, INK), &title);
                p.text_in(x0 + 46.0, y + 38.0, w - 46.0 - TOUCH, st(11.5, Weight::Regular, MUTED), &artist);
                round(p, s, Rect::new(x0 + w - TOUCH, y, TOUCH, TOUCH), Tap::Unqueue(i as u8), |p, c| {
                    cross(p, c, 11.0, MUTED)
                });
                y += TOUCH + 4.0;
            }
        }
    }
}

/// A level: its name and setting on the left, its slider beside them, a touch tall.
fn level_row(p: &mut Painter, s: &mut State, x0: f32, y: &mut f32, w: f32, which: Slider, label: &str) {
    let lw = (w * 0.38).min(150.0);
    p.text_in(x0, *y + 20.0, lw - 8.0, st(13.0, Weight::Semibold, INK), label);
    p.text(x0, *y + 37.0, st(11.5, Weight::Regular, MUTED), &which.told(&s.games.karaoke));
    slider(p, s, Rect::new(x0 + lw + SLIDE_PAD, *y + 6.0, w - lw - SLIDE_PAD * 2.0, 36.0), which);
    *y += TOUCH + 4.0;
}

#[allow(clippy::too_many_arguments)]
fn key_tempo(
    p: &mut Painter,
    s: &mut State,
    x0: f32,
    y: &mut f32,
    w: f32,
    key: i8,
    tempo: i8,
    value_row: impl Fn(&mut Painter, f32, &str, &str),
) {
    // The key as a step either way and a slider between.
    let b = TOUCH;
    round(p, s, Rect::new(x0, *y, b, b), Tap::Key(-1), |p, (cx, cy)| p.line((cx - 7.0, cy), (cx + 7.0, cy), 2.0, INK));
    round(p, s, Rect::new(x0 + w - b, *y, b, b), Tap::Key(1), |p, c| plus(p, c, 14.0, INK));
    p.outlined(x0 + 4.0, *y + 6.0, b - 8.0, b - 12.0, 9.0, 0, 1.0, LINE2);
    p.outlined(x0 + w - b + 4.0, *y + 6.0, b - 8.0, b - 12.0, 9.0, 0, 1.0, LINE2);
    centred(p, Rect::new(x0 + b, *y, w - b * 2.0, b), st(18.0, Weight::Bold, INK), &format!("{key:+} st"));
    *y += b + 6.0;
    slider(p, s, Rect::new(x0 + 8.0, *y, w - 16.0, 36.0), Slider::Key);
    *y += 50.0;
    let pct = format!("{:.0}%", 100.0 + f64::from(tempo) * TEMPO_STEP * 100.0);
    value_row(p, *y, "Speed", &pct);
    *y += 24.0;
    slider(p, s, Rect::new(x0 + 8.0, *y, w - 16.0, 36.0), Slider::Tempo);
    p.text(x0, *y + 48.0, st(10.5, Weight::Regular, DIMMER), "Slower");
    let fw = p.text_width(st(10.5, Weight::Regular, DIMMER), "Faster");
    p.text(x0 + w - fw, *y + 48.0, st(10.5, Weight::Regular, DIMMER), "Faster");
    *y += 66.0;
}

#[allow(clippy::too_many_arguments)]
fn delay_rows(
    p: &mut Painter,
    s: &mut State,
    x0: f32,
    y: &mut f32,
    w: f32,
    delay: f64,
    calib: bool,
    value_row: impl Fn(&mut Painter, f32, &str, &str),
) {
    let ms = (delay * 1000.0).round();
    value_row(p, *y, "Voice delay", &format!("{ms} ms"));
    *y += 24.0;
    let b = TOUCH;
    round(p, s, Rect::new(x0, *y, b, b), Tap::Delay(-1), |p, (cx, cy)| {
        p.line((cx - 6.0, cy), (cx + 6.0, cy), 2.0, INK)
    });
    round(p, s, Rect::new(x0 + w - b, *y, b, b), Tap::Delay(1), |p, c| plus(p, c, 12.0, INK));
    slider(
        p,
        s,
        Rect::new(x0 + b + 6.0 + SLIDE_PAD, *y + 6.0, w - b * 2.0 - 12.0 - SLIDE_PAD * 2.0, 36.0),
        Slider::Delay,
    );
    *y += b + 10.0;
    let label = if calib { "Listening for the clicks..." } else { "Measure with the mic" };
    chip(p, s, Rect::new(x0, *y, w, TOUCH), label, calib, Tap::Calibrate);
    *y += TOUCH + 18.0;
}
