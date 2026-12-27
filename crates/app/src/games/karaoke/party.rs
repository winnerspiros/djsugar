//! The party: who sings, into what, phones joining as mics, the difficulty and the delay; and this phone
//! being a mic for a party on another device.

use djsugar_engine::karaoke::score::Level;
use sugar_layout::Rect;
use sugar_ui::{Painter, Weight};

use super::look::*;
use super::{COLOURS, Tap, input_label, local_address};
use crate::state::State;
use crate::sugar::fade;

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    ground(p, r, 0.35);
    let narrow = r.w < 600.0;
    let pad = if narrow { 18.0 } else { 28.0 };
    round(p, s, Rect::new(r.x + 4.0, r.y + 4.0, TOUCH, TOUCH), Tap::Party(false), |p, c| chevron_left(p, c, 9.0, INK));
    brand(p, r.x + 54.0, r.y + 28.0);
    let cw = (r.w - pad * 2.0).min(760.0);
    let x0 = r.x + (r.w - cw) * 0.5;
    let mut y = r.y + if narrow { 70.0 } else { 90.0 };
    let hp = if narrow { 30.0 } else { 44.0 };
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
    let rows = 4.0;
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
    let note = s.games.karaoke.note.clone();
    if let Some(n) = note {
        p.text_in(x0, c.y + c.h + 26.0, cw, st(13.0, Weight::Semibold, PINK), &n);
    }
    let go = Rect::new(x0 + cw - 200.0, (c.y + c.h + 40.0).min(r.y + r.h - 60.0), 200.0, TOUCH + 4.0);
    primary(p, s, go, "Pick a song ->", Tap::Party(false));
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
