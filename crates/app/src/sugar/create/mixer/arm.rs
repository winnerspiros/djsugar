//! Strips armed for recording: one for what it puts out while the song plays, every move of its knobs in it, or one for
//! the recorder's input, which is then heard through the strip itself and whose takes land on a track that plays into it.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::super::kit::{self, S1, S2};
use super::super::{Cr, Create, TOUCH, say};
use super::{Mx, choice_in, cut, hit};
use crate::state::{State, Target};

/// What an armed strip records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    /// What it plays, after its effects and fader.
    Out,
    /// The recorder's input.
    In,
}

impl Create {
    pub(super) fn arming(&self, i: usize) -> Option<Arm> {
        let id = self.project.strips.get(i)?.id;
        self.desk.armed.iter().find(|a| a.0 == id).map(|a| a.1)
    }

    /// The strips armed for `arm`, in order.
    pub(in super::super) fn armed_for(&self, arm: Arm) -> Vec<usize> {
        (0..self.project.strips.len()).filter(|&i| self.arming(i) == Some(arm)).collect()
    }

    /// Arms strip `i` for `arm`, or none, and the strips linked with it; the input goes into one strip alone.
    pub(in super::super) fn arm(&mut self, s: &mut State, i: usize, arm: Option<Arm>) {
        if self.rec.recording() || self.rec.strips_roll() {
            return say(s, "Stop the take first".into());
        }
        let linked = self.desk.linked.contains(&i) && arm != Some(Arm::In);
        let all = if linked { self.desk.linked.clone() } else { vec![i] };
        for k in all {
            // The master's own sound has the click in it and would go through its effects twice: Export gives it whole.
            if k == 0 && arm == Some(Arm::Out) {
                continue;
            }
            let Some(id) = self.project.strips.get(k).map(|x| x.id) else { continue };
            self.desk.armed.retain(|a| a.0 != id && !(arm == Some(Arm::In) && a.1 == Arm::In));
            self.desk.armed.extend(arm.map(|a| (id, a)));
        }
        let Some(name) = self.project.strips.get(i).map(|x| &x.name) else { return };
        match arm {
            Some(Arm::Out) if i > 0 => {
                say(s, format!("{name} is armed: with Record on, Play keeps what it plays as a clip"));
            }
            Some(Arm::In) => {
                say(s, format!("{name} is armed: with Record on, Play records the input through it"));
                self.heard_there(true);
            }
            _ => {}
        }
    }

    /// The next way strip `i` is armed: not, for what it plays, for the input.
    pub(super) fn arm_next(&mut self, s: &mut State, i: usize) {
        let next = match self.arming(i) {
            None => Some(Arm::Out),
            Some(Arm::Out) if !self.desk.linked.contains(&i) => Some(Arm::In),
            _ => None,
        };
        self.arm(s, i, next);
    }

    /// The button on a strip's face.
    pub(super) fn arm_button(&self, p: &mut Painter, s: &mut State, r: Rect, i: usize) {
        let (mark, look) = match self.arming(i) {
            None => (kit::Icon::Rec, kit::Look::Plain),
            Some(Arm::Out) => (kit::Icon::Rec, kit::Look::Main(kit::REC)),
            Some(Arm::In) => (kit::Icon::Mic, kit::Look::Main(kit::REC)),
        };
        let t = Target::Create(Cr::Mix(Mx::Arm(i)));
        let (d, ink) = kit::face(p, s, r, look, t);
        // Red only once it is armed: a row of strips is not a row of warnings.
        let ink = if look == kit::Look::Plain { kit::TEXT3 } else { ink };
        kit::icon(p, (d.x + d.w * 0.5, d.y + d.h * 0.5), d.h * 0.18, mark, ink);
        hit(s, r, t);
    }

    /// The ways to arm strip `i`, side by side; returns where they end.
    pub(super) fn arm_row(&self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize) -> f32 {
        let third = (r.w - S1 * 2.0) / 3.0;
        let now = self.arming(i);
        let ways = [("Not armed", None), ("Its sound", Some(Arm::Out)), ("Input", Some(Arm::In))];
        for (n, (label, arm)) in ways.into_iter().filter(|w| i > 0 || w.1 != Some(Arm::Out)).enumerate() {
            let b = Rect::new(r.x + n as f32 * (third + S1), r.y + 18.0, third, TOUCH);
            let tint = if arm.is_none() { kit::SUGAR } else { kit::REC };
            choice_in(p, s, b, room, label, now == arm, tint, Cr::Mix(Mx::ArmAs(arm)));
        }
        if cut(Rect::new(r.x, r.y + 2.0, r.w, 12.0), room).is_some_and(|c| c.h > 11.0) {
            p.text(r.x + S1, r.y + 12.0, kit::CAPTION, "Records");
        }
        r.y + 18.0 + TOUCH + S2
    }
}
