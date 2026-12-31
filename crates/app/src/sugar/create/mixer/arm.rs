//! Strips armed for recording: with Record on, what each puts out while the song plays becomes a clip, every move of
//! its knobs in it. An input goes through a strip by the recorder's own Through.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::super::{Cr, Create, kit, say};
use super::{Mx, hit};
use crate::state::{State, Target};

impl Create {
    /// The armed strips, in order.
    pub(in super::super) fn armed_strips(&self) -> Vec<usize> {
        (0..self.project.strips.len()).filter(|&i| self.arming(i)).collect()
    }

    pub(super) fn arming(&self, i: usize) -> bool {
        self.project.strips.get(i).is_some_and(|x| self.desk.armed.contains(&x.id))
    }

    /// Arms strip `i`, or no longer, and the strips linked with it.
    pub(super) fn arm(&mut self, s: &mut State, i: usize) {
        if self.rec.strips_roll() {
            return say(s, "Stop the take first".into());
        }
        let on = !self.arming(i);
        let all = if self.desk.linked.contains(&i) { self.desk.linked.clone() } else { vec![i] };
        // The master's own sound has the click in it and would go through its effects twice: Export gives it whole.
        for k in all.into_iter().filter(|&k| k > 0) {
            let Some(id) = self.project.strips.get(k).map(|x| x.id) else { continue };
            self.desk.armed.retain(|a| *a != id);
            self.desk.armed.extend(on.then_some(id));
        }
        if on {
            let name = &self.project.strips[i].name;
            say(s, format!("{name} is armed: with Record on, Play keeps what it plays as a clip"));
        }
    }

    /// The button on a strip's face.
    pub(super) fn arm_button(&self, p: &mut Painter, s: &mut State, r: Rect, i: usize) {
        let on = self.arming(i);
        let t = Target::Create(Cr::Mix(Mx::Arm(i)));
        let (d, ink) = kit::face(p, s, r, if on { kit::Look::Main(kit::REC) } else { kit::Look::Plain }, t);
        // Red only once it is armed: a row of strips is not a row of warnings.
        let ink = if on { ink } else { kit::TEXT3 };
        kit::icon(p, (d.x + d.w * 0.5, d.y + d.h * 0.5), d.h * 0.18, kit::Icon::Rec, ink);
        hit(s, r, t);
    }
}
