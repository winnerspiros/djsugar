//! The pattern's named places drawn at the top of the notes: a flag with its name on a faint line down them, and
//! where a touch finds each.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::super::pianoroll::{Pr, Roll};
use super::{kit, t};
use crate::create::{Pattern, STEP, look};
use crate::state::State;
use crate::sugar::{fade, hit};

/// The least width of a flag's touch, and how far it reaches over and under the flag: the ruler above it
/// stays free for the roll's marker.
const TOUCH_W: f32 = 44.0;
const REACH: f32 = 8.0;

/// Draws the named places of `pat`; `typed` is the one being named and what has been typed for it so far.
pub fn marks(p: &mut Painter, s: &mut State, roll: &Roll, pat: &Pattern, typed: Option<(usize, &str)>) {
    let (g, r) = (roll.grid, roll.grid.r);
    for (i, m) in pat.marks.iter().enumerate() {
        let x = g.x_of(m.at.saturating_mul(STEP) as f32);
        if x < r.x - 0.5 || x >= r.x + r.w {
            continue;
        }
        p.rect(x, r.y, 1.0, r.h, 0.0, fade(kit::AUDIO, 0x30));
        match typed.filter(|t| t.0 == i) {
            Some((_, text)) => look::flag(p, (x, r.y), look::CLIP_HEAD, kit::AUDIO, None, &format!("{text}|")),
            None => look::flag(p, (x, r.y), look::CLIP_HEAD, kit::AUDIO, None, &m.name),
        }
        let w = TOUCH_W.min(r.x + r.w - x);
        hit(s, Rect::new(x, r.y - REACH, w, look::CLIP_HEAD + REACH * 2.0), t(Pr::Mark(i as u16)));
    }
}
