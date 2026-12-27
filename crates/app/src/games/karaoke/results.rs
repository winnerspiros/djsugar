//! The scores: a card with the grade as a big letter, the stars, the figures, each singer ranked with a
//! medal, and the ways on: a new song or the same one again.

use sugar_layout::Rect;
use sugar_ui::{Painter, Weight, rgb};

use super::Tap;
use super::look::*;
use crate::state::State;
use crate::sugar::fade;

/// The letter for points out of 10 000.
pub fn grade(points: f64) -> &'static str {
    match points {
        p if p >= 9_000.0 => "S",
        p if p >= 8_000.0 => "A",
        p if p >= 6_500.0 => "B",
        p if p >= 5_000.0 => "C",
        _ => "D",
    }
}

const MEDALS: [u32; 3] = [rgb(0xfbbf24), rgb(0xc8cdd8), rgb(0xd08a4a)];

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    ground(p, r, 0.8);
    let k = &s.games.karaoke;
    let mut all = k.results.clone();
    all.sort_by(|a, b| b.totals.points.total_cmp(&a.totals.points));
    let calm = s.settings.on(crate::settings::Opt::Calm);
    let age = k.frame.saturating_sub(k.results_at) as f32 / 60.0;
    let t = if calm { 1.0 } else { age.min(2.0) };
    let title = k.last.as_ref().map(|t| t.song.names().0).unwrap_or_default();
    let many = all.len() > 1;
    let w = (r.w - 32.0).min(if many { 560.0 } else { 440.0 });
    let fit = (((r.h - 24.0 - 330.0) / 56.0).max(0.0) as usize).min(6);
    let rows_h = if many { all.len().min(fit) as f32 * 56.0 + 10.0 } else { 0.0 };
    let short = r.h < 500.0;
    let h = if r.h < 500.0 { 298.0 } else { 330.0 } + rows_h;
    let c = Rect::new(r.x + (r.w - w) * 0.5, r.y + ((r.h - h) * 0.5).max(12.0), w, h);
    let rise = (1.0 - (t / 0.35).min(1.0)).powi(2) * 30.0;
    let c = Rect::new(c.x, c.y + rise, c.w, c.h);
    // The song's name blurred over the card, as the stage left it, where there is room.
    let bp = (r.w * 0.08).clamp(28.0, 72.0);
    if c.y - r.y > bp + 24.0 {
        let bw = p.text_width(st(bp, Weight::Bold, INK), &title).min(r.w);
        let style = st(bp, Weight::Bold, fade(MUTED, 0x50));
        p.text_soft(r.x + (r.w - bw) * 0.5, c.y - 22.0, r.w, style, &title, 10.0);
    }
    card(p, c, 22.0);
    let Some(best) = all.first() else { return };
    let mut y = c.y + 34.0;
    let label = if many { "WINNER" } else { "PERFORMANCE" };
    let lw = p.text_width(st(11.0, Weight::Bold, DIMMER), label) + label.len() as f32 * 1.4;
    caps(p, c.x + (c.w - lw) * 0.5, y, label);
    // The letter springs in.
    let k2 = ((t - 0.15) / 0.4).clamp(0.0, 1.0);
    let spring = 1.0 + (1.0 - k2) * -0.5 + (k2 * std::f32::consts::PI).sin() * 0.12;
    let gp = if short { 64.0 } else { 96.0 } * spring.max(0.2);
    let letter = grade(best.totals.points);
    let gw = p.text_width(st(gp, Weight::Bold, INK), letter);
    let gx = c.x + (c.w - gw) * 0.5;
    p.text_soft(gx, y + 18.0 + gp * 0.78, f32::INFINITY, st(gp, Weight::Bold, fade(PINK, 0x90)), letter, 18.0);
    swept(p, gx, y + 18.0 + gp * 0.78, st(gp, Weight::Bold, INK), letter, 0.0, 1.0);
    y += 18.0 + if short { 64.0 } else { 96.0 } + 10.0;
    stars(
        p,
        (c.x + c.w * 0.5, y + 4.0),
        10.0,
        (best.totals.points / 2_000.0) as f32,
        ((t - 0.5) / 0.8).clamp(0.0, 1.0),
    );
    y += 26.0;
    let word = best.totals.rating();
    centred(p, Rect::new(c.x, y, c.w, 20.0), st(13.0, Weight::Semibold, GOLD), &format!("{} - {word}", best.name));
    y += 32.0;
    // The figures, the points counting up.
    let count = ((t / 1.2).min(1.0) * best.totals.points as f32) as i64;
    let figs = [
        (format!("{:.0}%", best.totals.pitch * 100.0), "pitch accuracy"),
        (thousands(count), "points"),
        (format!("{}/{}", best.totals.golden_hit, best.totals.golden), "golden notes"),
    ];
    let fw = c.w / 3.0;
    for (n, (v, l)) in figs.iter().enumerate() {
        let f = Rect::new(c.x + n as f32 * fw, y, fw, 28.0);
        centred(p, f, st(22.0, Weight::Bold, INK), v);
        centred(p, Rect::new(f.x, y + 26.0, fw, 18.0), st(11.5, Weight::Regular, MUTED), l);
    }
    y += 62.0;
    if many {
        for (n, res) in all.iter().enumerate().take(fit) {
            let row = Rect::new(c.x + 18.0, y, c.w - 36.0, 50.0);
            p.outlined(row.x, row.y, row.w, row.h, 12.0, RAISE, 1.0, LINE);
            let mc = MEDALS.get(n).copied().unwrap_or(DIMMER);
            p.glow(row.x + 8.0, row.y + 11.0, 28.0, 28.0, 14.0, 8.0, fade(mc, 0x60));
            p.disc(row.x + 22.0, row.y + 25.0, 13.0, mix(mc, WHITE, 0.3), mc);
            centred(
                p,
                Rect::new(row.x + 9.0, row.y + 12.0, 26.0, 26.0),
                st(12.0, Weight::Bold, rgb(0x1a1208)),
                &(n + 1).to_string(),
            );
            face(p, (row.x + 58.0, row.y + 25.0), 14.0, res.colour, &res.name, 0.0);
            p.text_in(row.x + 80.0, row.y + 22.0, row.w - 240.0, st(14.0, Weight::Semibold, INK), &res.name);
            p.text_in(row.x + 80.0, row.y + 39.0, row.w - 240.0, st(11.5, Weight::Regular, MUTED), res.totals.rating());
            let pts = thousands(res.totals.points as i64);
            let pw = p.text_width(st(16.0, Weight::Bold, res.colour), &pts);
            p.text(row.x + row.w - 12.0 - pw, row.y + 31.0, st(16.0, Weight::Bold, res.colour), &pts);
            stars(p, (row.x + row.w - 150.0, row.y + 25.0), 5.5, (res.totals.points / 2_000.0) as f32, 1.0);
            y += 56.0;
        }
        y += 4.0;
    }
    let bh = TOUCH;
    let half = (c.w - 36.0 - 10.0) * 0.5;
    ghost(p, s, Rect::new(c.x + 18.0, y, half.min(150.0), bh), "New song", Tap::Done);
    let again = if title.is_empty() { "Sing again".to_string() } else { format!("Sing \"{title}\" again") };
    let ax = c.x + 18.0 + half.min(150.0) + 10.0;
    primary(p, s, Rect::new(ax, y, c.x + c.w - 18.0 - ax, bh), &again, Tap::Again);
    if let Some(f) = best.saved.as_ref().and_then(|f| f.file_name()) {
        let line = format!("Take saved: {}", f.to_string_lossy());
        centred(p, Rect::new(c.x + 16.0, c.y + c.h + 8.0, c.w - 32.0, 20.0), st(11.0, Weight::Regular, DIMMER), &line);
    }
}
