//! The pattern's markers drawn at the top of the notes: a flag with its name on a faint line down them, and
//! where a touch finds each.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::super::pianoroll::{Pr, Roll};
use super::{RULER, kit, t};
use crate::create::{Pattern, STEP, look};
use crate::state::State;
use crate::sugar::{fade, hit};

/// The least width of a flag's touch.
const TOUCH_W: f32 = 56.0;

/// Draws the markers of `pat`; `typed` is the marker being named and what has been typed for it so far.
pub fn marks(p: &mut Painter, s: &mut State, roll: &Roll, pat: &Pattern, typed: Option<(usize, &str)>) {
    let (g, r) = (roll.grid, roll.grid.r);
    for (i, m) in pat.marks.iter().enumerate() {
        let x = g.x_of((m.at * STEP) as f32);
        if x < r.x - 0.5 || x >= r.x + r.w {
            continue;
        }
        p.rect(x, r.y, 1.0, r.h, 0.0, fade(kit::AUDIO, 0x30));
        match typed.filter(|t| t.0 == i) {
            Some((_, text)) => look::flag(p, (x, r.y), look::CLIP_HEAD, kit::AUDIO, None, &format!("{text}|")),
            None => look::flag(p, (x, r.y), look::CLIP_HEAD, kit::AUDIO, None, &m.name),
        }
        // From the ruler over it down to the flag's foot, so a finger finds it.
        let w = TOUCH_W.min(r.x + r.w - x);
        hit(s, Rect::new(x, r.y - RULER, w, RULER + look::CLIP_HEAD), t(Pr::Mark(i as u16)));
    }
}
