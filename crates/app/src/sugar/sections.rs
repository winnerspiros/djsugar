//! Song sections on a deck: coloured bands with short names, sung bars shaded, brackets on loops that close
//! cleanly and suggested cues, on the scrolling waveform and the overview, and the bars to the next section.
//! Drawn straight from the song's structure, nothing made each frame.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::{SMALL, fade, number};
use crate::flow::structure::{Structure, Take};
use crate::state::{Hit, Target};

const CUE_IN: u32 = rgb(0x5fd38a);
const CUE_OUT: u32 = rgb(0xf06a6a);
/// Suggested cues shown only above this score.
const GOOD_CUE: f32 = 0.55;

/// On the scrolling waveform of deck `d`: `left` is the frame at its left edge, `per_px` frames a pixel. Loop
/// brackets and cue dots are left as targets to tap.
#[allow(clippy::too_many_arguments)]
pub fn scrolling(
    p: &mut Painter,
    st: &Structure,
    hits: &mut Vec<Hit>,
    d: usize,
    r: Rect,
    left: f64,
    per_px: f64,
    rate: f64,
) {
    let x = |secs: f64| ((secs * rate - left) / per_px) as f32;
    let label = Style { colour: rgb(0xd8d8e0), ..SMALL };
    for sec in &st.sections {
        let (x0, x1) = (x(st.seconds(sec.from)).max(0.0), x(st.seconds(sec.to)).min(r.w));
        if x1 <= x0 {
            continue;
        }
        let c = rgb(sec.label.colour());
        p.rect(r.x + x0, r.y, x1 - x0, r.h, 0.0, fade(c, 0x12));
        p.rect(r.x + x0, r.y + r.h - 3.0, x1 - x0, 3.0, 0.0, fade(c, 0xc0));
        if x1 - x0 > 40.0 {
            p.text(r.x + x0 + 4.0, r.y + r.h - 6.0, label, sec.label.short());
        }
    }
    // Sung bars: a faint line along the top.
    for (b, &sung) in st.vocals.sung.iter().enumerate() {
        let (x0, x1) = (x(st.seconds(b)).max(0.0), x(st.seconds(b + 1)).min(r.w));
        if sung && x1 > x0 {
            p.rect(r.x + x0, r.y, x1 - x0, 2.0, 0.0, fade(rgb(0xffffff), 0x50));
        }
    }
    for (n, l) in st.loops.iter().enumerate().filter(|(_, l)| l.take == Take::Full && l.bars >= 4) {
        let (x0, x1) = (x(st.seconds(l.from)), x(st.seconds(l.from + l.bars)));
        if x1 < 0.0 || x0 > r.w {
            continue;
        }
        hits.push(Hit {
            rect: Rect::new(r.x + x0.max(0.0).min((r.w - 24.0).max(0.0)), r.y, 24.0, 20.0),
            target: Target::SectionLoop(d, n),
        });
        let ink = fade(rgb(0xffffff), 0x60);
        for (bx, dx) in [(x0, 0.0), (x1 - 1.0, -5.0)] {
            if (0.0..r.w).contains(&bx) {
                p.rect(r.x + bx, r.y + 4.0, 1.0, 8.0, 0.0, ink);
                p.rect(r.x + bx + dx, r.y + 4.0, 6.0, 1.0, 0.0, ink);
            }
        }
    }
    for (n, c) in st.cues.iter().enumerate().filter(|(_, c)| c.score >= GOOD_CUE) {
        let cx = x(c.at);
        if (0.0..r.w).contains(&cx) {
            let ink = if c.mix_in { CUE_IN } else { CUE_OUT };
            let y = if c.mix_in { r.y + r.h - 12.0 } else { r.y + r.h - 20.0 };
            p.rect(r.x + cx - 3.0, y, 6.0, 6.0, 3.0, ink);
            // The press is kept inside the strip, so a cue at its edge is not pressed off the screen.
            let hx = (cx - 11.0).clamp(0.0, (r.w - 22.0).max(0.0));
            hits.push(Hit { rect: Rect::new(r.x + hx, y - 7.0, 22.0, 20.0), target: Target::SectionCue(d, n) });
        }
    }
}

/// The next section's name and the bars to it, ending at `right` on `baseline`, beside the deck's time.
pub fn countdown(p: &mut Painter, st: &Structure, right: f32, baseline: f32, now: f64) {
    let Some(next) = st.sections.iter().find(|s| st.seconds(s.from) > now + 1e-3) else { return };
    let bars = ((st.seconds(next.from) - now) / st.bar.max(1e-3)).ceil() as u64;
    let mut digits = [0; 20];
    let n = number(&mut digits, bars);
    let name = Style { colour: rgb(next.label.colour()), ..SMALL };
    let w = p.text_width(SMALL, next.label.short()) + p.text_width(SMALL, n) + 10.0;
    let (x, y) = (right - w - 4.0, baseline - 10.0);
    p.rect(x - 4.0, y - 1.0, w + 8.0, 13.0, 4.0, fade(rgb(0x000000), 0x90));
    let tw = p.text(x, y + 9.0, name, next.label.short());
    p.text(x + tw + 4.0, y + 9.0, Style { colour: rgb(0xffffff), ..SMALL }, n);
}

/// On the overview: a thin coloured strip at its foot and the suggested cues as dots; `len` in seconds.
pub fn overview(p: &mut Painter, st: &Structure, r: Rect, len: f64) {
    let x = |secs: f64| (secs / len.max(1e-3)).clamp(0.0, 1.0) as f32 * r.w;
    for sec in &st.sections {
        let (x0, x1) = (x(st.seconds(sec.from)), x(st.seconds(sec.to)));
        p.rect(r.x + x0, r.y + r.h - 3.0, (x1 - x0 - 1.0).max(1.0), 3.0, 0.0, rgb(sec.label.colour()));
    }
    for c in st.cues.iter().filter(|c| c.score >= GOOD_CUE) {
        let ink = if c.mix_in { CUE_IN } else { CUE_OUT };
        p.rect(r.x + x(c.at) - 1.5, r.y + 1.0, 3.0, 3.0, 1.5, ink);
    }
}
