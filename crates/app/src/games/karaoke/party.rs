//! The party: who sings, into what, phones joining as mics, the difficulty and the delay; and this phone
//! being a mic for a party on another device.

use djsugar_engine::karaoke::score::Level;
use sugar_layout::Rect;
use sugar_ui::{Painter, Weight};

use super::home::{BAR, scrolled};
use super::look::*;
use super::{COLOURS, Tap, input_label, local_address};
use crate::state::State;
use crate::sugar::fade;

/// The party page, scrolled under a bar holding the way back where it is too long for the screen.
pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    ground(p, r, 0.35);
    let off = scrolled(s, p.scale());
    crate::sugar::hit(s, Rect::new(r.x, r.y + BAR, r.w, r.h - BAR), tap(Tap::Scroll));
    let end = lobby(p, s, r, off) + off;
    s.games.karaoke.scroll.max = (end + 24.0 - (r.y + r.h)).max(0.0);
    p.layer();
    p.rect(r.x, r.y, r.w, BAR, 0.0, GROUND);
    p.gradient(r.x, r.y + BAR, r.w, 18.0, 0.0, GROUND, fade(GROUND, 0), 0.0, 0);
    crate::sugar::hit(s, Rect::new(r.x, r.y, r.w, BAR), tap(Tap::Scroll));
    round(p, s, Rect::new(r.x + 4.0, r.y + 4.0, TOUCH, TOUCH), Tap::Party(false), |p, c| chevron_left(p, c, 9.0, INK));
    brand(p, r.x + 54.0, r.y + 28.0);
}

/// The singers and the party's settings, moved up by `off`; says where they end.
fn lobby(p: &mut Painter, s: &mut State, r: Rect, off: f32) -> f32 {
    let narrow = r.w < 600.0;
    let pad = if narrow { 18.0 } else { 28.0 };
    let cw = (r.w - pad * 2.0).min(760.0);
    let x0 = r.x + (r.w - cw) * 0.5;
    let short = r.h < 560.0;
    let mut y = r.y - off + if narrow || short { 70.0 } else { 90.0 };
    let hp = if narrow || short { 32.0 } else { 44.0 };
    let big = st(hp, Weight::Bold, INK);
    let w = p.text(x0, y + hp * 0.8, big, "Who's ");
    swept(p, x0 + w, y + hp * 0.8, big, "singing?", 0.0, 1.0);
    y += hp * 1.2 + 10.0;

    // The singers as cards: a face, the name to rename, the mic to step through, the way out.
    let singers = s.games.karaoke.singers.clone();
    let cols = if narrow { 1 } else { 2 };
    let gap = 12.0;
    let card_w = (cw - gap * (cols - 1) as f32) / cols as f32;
    let ch = 86.0;
    let count = singers.len() + usize::from(singers.len() < COLOURS.len());
    for i in 0..count {
        let (cx, cy) = ((i % cols) as f32, (i / cols) as f32);
        let c = Rect::new(x0 + cx * (card_w + gap), y + cy * (ch + gap), card_w, ch);
        let Some(g) = singers.get(i) else {
            let down = s.pressed(tap(Tap::AddSinger));
            p.outlined(c.x, c.y, c.w, c.h, 16.0, if down { RAISE2 } else { 0 }, 1.5, LINE2);
            plus(p, (c.x + 38.0, c.y + ch * 0.5), 16.0, MUTED);
            p.text(c.x + 70.0, c.y + ch * 0.5 + 5.0, st(15.0, Weight::Semibold, MUTED), "Add a singer");
            crate::sugar::hit(s, c, tap(Tap::AddSinger));
            continue;
        };
        let colour = COLOURS[i % COLOURS.len()];
        card(p, c, 16.0);
        p.rect(c.x + 1.0, c.y + 14.0, 3.0, c.h - 28.0, 1.5, colour);
        face(p, (c.x + 38.0, c.y + ch * 0.5), 22.0, colour, &g.name, 0.0);
        let name = Rect::new(c.x + 68.0, c.y + 2.0, c.w - 68.0 - TOUCH - 8.0, 42.0);
        p.text_in(name.x, name.y + 30.0, name.w, st(16.0, Weight::Bold, INK), &g.name);
        crate::sugar::hit(s, name, tap(Tap::Rename(i as u8)));
        let input = Rect::new(c.x + 62.0, c.y + 40.0, c.w - 62.0 - TOUCH - 8.0, 44.0);
        let down = s.pressed(tap(Tap::Input(i as u8)));
        let label = input_label(&g.input);
        let lw = (p.text_width(st(12.0, Weight::Semibold, MUTED), &label) + 34.0).min(input.w);
        p.outlined(input.x + 4.0, input.y + 4.0, lw, 26.0, 8.0, if down { RAISE2 } else { RAISE }, 1.0, LINE);
        mic(p, (input.x + 17.0, input.y + 17.0), 9.0, MUTED);
        p.text_in(input.x + 27.0, input.y + 21.5, lw - 30.0, st(12.0, Weight::Semibold, MUTED), &label);
        crate::sugar::hit(s, input, tap(Tap::Input(i as u8)));
        let x = Rect::new(c.x + c.w - TOUCH - 6.0, c.y + (ch - TOUCH) * 0.5, TOUCH, TOUCH);
        round(p, s, x, Tap::RemoveSinger(i as u8), |p, c| cross(p, c, 12.0, MUTED));
    }
    y += count.div_ceil(cols) as f32 * (ch + gap) + 14.0;

    // Phones, difficulty and delay: rows of a settings card.
    let rows = 5.0;
    let row_h = 58.0;
    let c = Rect::new(x0, y, cw, rows * row_h + 16.0);
    card(p, c, 16.0);
    let mut ry = c.y + 8.0;
    let ix = c.x + 18.0;
    let iw = c.w - 36.0;
    let k = &s.games.karaoke;
    let (room_on, level, delay, finding) = (k.room.is_some(), k.level, k.delay, k.calibrating.is_some());
    let at = if room_on {
        format!(
            "On each phone: Games, Karaoke, Party, Be a mic ({})",
            local_address().unwrap_or_else(|| "this network".into())
        )
    } else {
        "Singers join from their phones on this network".to_string()
    };
    row_text(p, ix, ry, iw - 60.0, "Phones as mics", &at);
    switch(p, s, Rect::new(ix + iw - 60.0, ry + 5.0, 60.0, TOUCH), room_on, Tap::Room);
    ry += row_h;
    p.rect(ix, ry, iw, 1.0, 0.0, LINE);
    row_text(p, ix, ry, iw - 60.0, "Be a mic", "This phone sings into a party on another device");
    let bm = Rect::new(ix + iw - 100.0, ry + 5.0, 100.0, TOUCH);
    chip(p, s, bm, "Start", false, Tap::BeMic);
    ry += row_h;
    p.rect(ix, ry, iw, 1.0, 0.0, LINE);
    let lw = if narrow { 210.0 } else { 270.0 };
    row_text(p, ix, ry, iw - lw, "Difficulty", "How near the note counts");
    let third = lw / 3.0;
    for (n, l) in Level::ALL.iter().enumerate() {
        let b = Rect::new(ix + iw - lw + n as f32 * third, ry + 5.0, third - 6.0, TOUCH);
        chip(p, s, b, l.name(), level == *l, Tap::Level(n as u8));
    }
    ry += row_h;
    p.rect(ix, ry, iw, 1.0, 0.0, LINE);
    let ms = format!("{} ms", (delay * 1000.0).round());
    row_text(p, ix, ry, iw - 120.0, "Voice delay", &ms);
    let label = if finding { "Listening..." } else { "Measure" };
    chip(p, s, Rect::new(ix + iw - 110.0, ry + 5.0, 110.0, TOUCH), label, finding, Tap::Calibrate);
    ry += row_h;
    p.rect(ix, ry, iw, 1.0, 0.0, LINE);
    row_text(p, ix, ry, iw - 120.0, "Mic check", "Hear how loud the microphone is and the note it hears");
    chip(p, s, Rect::new(ix + iw - 110.0, ry + 5.0, 110.0, TOUCH), "Test", false, Tap::MicCheck);
    let mut y = c.y + c.h + 20.0;
    if let Some(n) = s.games.karaoke.note.clone() {
        p.text_in(x0, y + 14.0, cw, st(13.0, Weight::Semibold, PINK), &n);
        y += 30.0;
    }
    let go = Rect::new(x0 + cw - 200.0, y, 200.0, TOUCH + 4.0);
    primary(p, s, go, "Pick a song ->", Tap::Party(false));
    go.y + go.h
}

fn row_text(p: &mut Painter, x: f32, y: f32, w: f32, title: &str, line: &str) {
    p.text_in(x, y + 25.0, w, st(14.5, Weight::Semibold, INK), title);
    p.text_in(x, y + 43.0, w, st(12.0, Weight::Regular, MUTED), line);
}

/// This phone as a microphone: rings that breathe with the voice, and the way to stop.
pub fn be_mic(p: &mut Painter, s: &mut State, r: Rect) {
    ground(p, r, 0.6);
    let k = &s.games.karaoke;
    let (finding, frame) = (k.mic_finding.is_some(), k.frame);
    let calm = s.settings.on(crate::settings::Opt::Calm);
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.42);
    let base = (r.w.min(r.h) * 0.16).clamp(48.0, 110.0);
    for i in 0..3 {
        let t = if calm { 0.4 + i as f32 * 0.2 } else { ((frame as f32 / 90.0) + i as f32 / 3.0).fract() };
        let rr = base * (1.0 + t * 1.6);
        let a = ((1.0 - t) * 150.0) as u32;
        p.arc(cx, cy, rr, 2.0, 0.0, 1.0, fade(sweep(i as f32 / 2.0), a));
    }
    p.glow(cx - base, cy - base, base * 2.0, base * 2.0, base, base * 0.8, fade(PINK, 0x80));
    p.disc(cx, cy, base, MAGENTA, PINK);
    mic(p, (cx, cy), base * 0.8, WHITE);
    let title = if finding { "Looking for a party..." } else { "You're the mic" };
    centred(p, Rect::new(r.x, cy + base * 2.0, r.w, 40.0), st(26.0, Weight::Bold, INK), title);
    let line = if finding {
        "On this network, for six seconds"
    } else {
        "Sing into this phone; the score shows on the big screen"
    };
    centred(p, Rect::new(r.x + 20.0, cy + base * 2.0 + 34.0, r.w - 40.0, 30.0), st(14.0, Weight::Regular, MUTED), line);
    let b = Rect::new(cx - 100.0, r.y + r.h - 90.0, 200.0, TOUCH + 4.0);
    ghost(p, s, b, "Stop", Tap::BeMic);
}

/// The microphone check: a meter with the voice's level, the note it hears with how far off it is, and what went
/// wrong when nothing comes in.
pub fn mic_check(p: &mut Painter, s: &mut State, r: Rect) {
    ground(p, r, 0.5);
    round(p, s, Rect::new(r.x + 4.0, r.y + 4.0, TOUCH, TOUCH), Tap::MicCheck, |p, c| chevron_left(p, c, 9.0, INK));
    let narrow = r.w < 600.0;
    let k = &s.games.karaoke;
    let Some(c) = &k.check else { return };
    let name = c.voice.as_ref().map_or_else(|| "Microphone".to_string(), |v| v.name.clone());
    let (level, error, live, frame) = (c.level, c.error.clone(), c.samples > 0, k.frame);
    let pitch = c.pitch.filter(|(_, at)| frame.saturating_sub(*at) < 45).map(|(m, _)| m);
    // Short and wide: the title and the way out on the left, the card on the right.
    let side = r.h < 560.0 && r.w >= 700.0;
    let cw = if side { (r.w * 0.5).min(520.0) } else { (r.w - 36.0).min(520.0) };
    let lw = if side { (r.w - cw - 72.0).min(360.0) } else { cw };
    let x0 = if side { r.x + (r.w - cw - lw - 36.0) * 0.5 } else { r.x + (r.w - cw) * 0.5 };
    let mut y = r.y
        + if narrow {
            76.0
        } else if side {
            70.0
        } else {
            96.0
        };
    let hp = if narrow || side { 32.0 } else { 40.0 };
    let big = st(hp, Weight::Bold, INK);
    let w = p.text(x0, y + hp * 0.8, big, "Mic ");
    swept(p, x0 + w, y + hp * 0.8, big, "check", 0.0, 1.0);
    y += hp * 1.2;
    p.text_in(x0, y + 14.0, lw, st(13.0, Weight::Regular, MUTED), &name);
    y += 34.0;
    let ch = if side { (r.h - 40.0).min(300.0) } else { 300.0 };
    let card_r =
        if side { Rect::new(x0 + lw + 36.0, r.y + (r.h - ch) * 0.5, cw, ch) } else { Rect::new(x0, y, cw, ch) };
    card(p, card_r, 20.0);
    // The note heard, large, and a tuner under it from a semitone flat to a semitone sharp.
    let (cx, ny) = (card_r.x + cw * 0.5, card_r.y + 96.0);
    match pitch {
        Some(m) => {
            let n = m.round() as i32;
            let (letter, octave) = (NOTES[n.rem_euclid(12) as usize], n.div_euclid(12) - 1);
            let label = format!("{letter}{octave}");
            centred(p, Rect::new(card_r.x, ny - 64.0, cw, 72.0), st(72.0, Weight::Bold, INK), &label);
            let off = m - n as f32;
            let tw = (cw - 80.0).min(320.0);
            let tx = cx - tw * 0.5;
            p.rect(tx, ny + 20.0, tw, 4.0, 2.0, RAISE2);
            p.rect(cx - 1.0, ny + 14.0, 2.0, 16.0, 1.0, LINE2);
            let good = off.abs() < 0.15;
            let at = cx + off.clamp(-0.5, 0.5) * tw;
            p.glow(at - 8.0, ny + 14.0, 16.0, 16.0, 8.0, 10.0, fade(if good { OK } else { PINK }, 0x90));
            p.disc(at, ny + 22.0, 7.0, WHITE, if good { OK } else { PINK });
            let cents = format!("{:+.0} cents", off * 100.0);
            centred(p, Rect::new(card_r.x, ny + 40.0, cw, 18.0), st(13.0, Weight::Semibold, MUTED), &cents);
        }
        None => {
            let say = if live { "Sing a note" } else { "Waiting for the microphone" };
            centred(p, Rect::new(card_r.x, ny - 30.0, cw, 30.0), st(24.0, Weight::Bold, MUTED), say);
        }
    }
    // The level meter: a bar of segments lit from the left as the voice gets louder.
    let (mx, my, mw) = (card_r.x + 28.0, card_r.y + ch - 92.0, cw - 56.0);
    caps(p, mx, my - 12.0, "LEVEL");
    let segs = 24;
    let sw = mw / segs as f32;
    let lit = ((level * 6.0).sqrt().clamp(0.0, 1.0) * segs as f32).round() as usize;
    for i in 0..segs {
        let t = i as f32 / (segs - 1) as f32;
        let on = i < lit;
        let colour = if t > 0.85 {
            RED
        } else if t > 0.65 {
            GOLD
        } else {
            OK
        };
        p.rect(mx + i as f32 * sw, my, sw - 3.0, 22.0, 4.0, if on { colour } else { RAISE2 });
    }
    let state = match (&error, live) {
        (Some(e), _) => (e.clone(), PINK),
        (None, true) => ("The microphone works: sound is coming in".to_string(), OK),
        (None, false) => ("Opening the microphone...".to_string(), MUTED),
    };
    p.text_in(mx, my + 52.0, mw, st(13.0, Weight::Semibold, state.1), &state.0);
    let b = if side {
        Rect::new(x0, y + 12.0, 200.0, TOUCH + 4.0)
    } else {
        Rect::new(r.x + (r.w - 200.0) * 0.5, (card_r.y + ch + 24.0).min(r.y + r.h - 60.0), 200.0, TOUCH + 4.0)
    };
    ghost(p, s, b, "Done", Tap::MicCheck);
}

const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
