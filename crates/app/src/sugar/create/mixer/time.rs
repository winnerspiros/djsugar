//! When a strip is heard: its own delay, what its effects hold back, and whether every other way waits for it.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::fxui::{Dial, dial};
use super::super::kit::{self, S1, S2};
use super::super::{Cr, Create, SMALL, TOUCH};
use super::{Mx, SAFE, choice_in, cut, strip_id};
use crate::create::STRIP_DELAY;
use crate::create::live::Live;
use crate::state::State;

/// Milliseconds in words.
pub fn ms(v: f32) -> String {
    format!("{v:.1} ms")
}

impl Create {
    /// Strip `i`'s delay knob, the switch that keeps every way in step, and what is held back now; returns where
    /// they end.
    pub(super) fn timing(&self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize, tint: u32) -> f32 {
        let third = (r.w - S2) / 3.0;
        let st = &self.project.strips[i];
        let id = strip_id(i, STRIP_DELAY);
        let at = self.project.learned(id).unwrap_or(0.5);
        let text = if st.delay == 0.0 { "0 ms".into() } else { format!("{:+.1} ms", st.delay) };
        let shown = Dial { name: "Delay", text: &text, at, tint, centred: true };
        dial(p, s, Rect::new(r.x, r.y, third, 84.0), room, &shown, id);
        let x = r.x + third + S1;
        let b = Rect::new(x, r.y, r.w - third - S1, TOUCH);
        choice_in(p, s, b, room, "Delay compensation", self.project.compensate, SAFE, Cr::Mix(Mx::InStep));
        let (held, whole) = self.live.as_ref().map_or((None, None), |l| (Some(l.held(i)), Some(l.behind())));
        let lines = match (held, whole) {
            (Some(held), Some(whole)) => [
                if held > 0.0 {
                    format!("Its effects hold it {}", ms(held))
                } else {
                    "Its effects hold nothing".into()
                },
                format!("The song is heard {} late", ms(whole)),
            ],
            _ => ["Play to see what".to_owned(), "effects hold back".to_owned()],
        };
        for (n, line) in lines.iter().enumerate() {
            let y = r.y + TOUCH + 14.0 + n as f32 * 15.0;
            if cut(Rect::new(x, y - 10.0, b.w, 12.0), room).is_some_and(|c| c.h > 10.0) {
                p.text_in(x + S1, y, b.w - S2, Style { colour: kit::TEXT2, ..SMALL }, line);
            }
        }
        r.y + 88.0
    }
}

impl Live {
    /// Milliseconds the effects of our strip `strip` hold it back by.
    pub fn held(&self, strip: usize) -> f32 {
        self.delay(strip).0
    }

    /// Milliseconds the whole song comes out late by.
    pub fn behind(&self) -> f32 {
        let (held, late) = self.delay(0);
        held + late
    }
}
