//! Mixes of the song kept by name in the mixer's column: the mixer as it stood, to go back to whenever it is wanted.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::kit::{self, S1, S2};
use super::super::{Cr, Create, Named, SMALL, TOUCH, say};
use super::{Ask, Mx, cut};
use crate::create::MIXES;
use crate::state::{State, Target};

/// What a press on the kept mixes does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mi {
    /// The mix as it stands kept, its name typed next.
    Keep,
    /// Kept mix `n` put back, or let go.
    Put(u8),
    Drop(u8),
}

impl Create {
    pub(super) fn mixes_press(&mut self, s: &mut State, t: Mi) {
        match t {
            Mi::Keep => {
                let taken = |n: &usize| !self.project.mixes.iter().any(|m| m.name == format!("Mix {n}"));
                let name = (1..).find(taken).map_or_else(String::new, |n| format!("Mix {n}"));
                self.edit();
                match self.project.keep_mix(&name) {
                    Some(n) => self.rename(s, Named::Mix(n)),
                    None => say(s, format!("{MIXES} mixes are kept already: let one go first")),
                }
            }
            Mi::Put(n) => {
                let n = usize::from(n);
                let Some(name) = self.project.mixes.get(n).map(|m| m.name.clone()) else { return };
                self.edit();
                self.project.recall_mix(n);
                say(s, format!("{name} is back"));
            }
            Mi::Drop(n) => {
                if usize::from(n) < self.project.mixes.len() {
                    self.edit();
                    self.project.mixes.remove(usize::from(n));
                }
            }
        }
    }

    /// The list of kept mixes; where it ends.
    pub(super) fn mix_list(&self, p: &mut Painter, s: &mut State, r: Rect, room: Rect) -> f32 {
        let mut y = r.y;
        let row = |y: f32| Rect::new(r.x, y, r.w, TOUCH);
        self.wide_button(p, s, row(y), room, "Keep this mix", Cr::Mix(Mx::Mixes(Mi::Keep)));
        y += TOUCH + S2;
        for (n, m) in self.project.mixes.iter().enumerate() {
            let typed = match &self.naming {
                Some((Named::Mix(of), text)) if *of == n => format!("{text}|"),
                _ => m.name.clone(),
            };
            let b = Rect { w: r.w - TOUCH - S1, ..row(y) };
            self.wide_button(p, s, b, room, &typed, Cr::Mix(Mx::Mixes(Mi::Put(n as u8))));
            let off = Rect::new(b.x + b.w + S1, y, TOUCH, TOUCH);
            if cut(off, room).is_some_and(|c| c.h >= TOUCH - 0.5) {
                let t = Target::Create(Cr::Mix(Mx::Mixes(Mi::Drop(n as u8))));
                kit::icon_button(p, s, off, kit::Icon::Close, kit::Look::Quiet, t);
            }
            y += TOUCH + S1;
        }
        if self.project.mixes.is_empty() {
            let st = Style { colour: kit::TEXT2, ..SMALL };
            for line in ["Every strip, effect and send as it stands,", "to go back to after trying another mix"] {
                y += 16.0;
                p.text_in(r.x + S1, y, r.w - S2, st, line);
            }
            y += S2;
        }
        self.wide_button(p, s, row(y), room, "Done", Cr::Mix(Mx::Ask(Ask::Mixes)));
        y + TOUCH + S1
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{paint_at, tap};
    use super::*;
    use crate::state::View;

    #[test]
    fn a_mix_is_kept_under_a_typed_name_put_back_and_let_go() {
        for size in [(890.0, 411.0), (1920.0, 1080.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            s.create.section = super::super::super::MIXER;
            paint_at(&mut s, size.0, size.1);
            let at = |s: &State| s.create.project.strips[1].volume;
            let was = at(&s);
            tap(&mut s, Cr::Mix(Mx::Ask(Ask::Mixes)));
            paint_at(&mut s, size.0, size.1);
            tap(&mut s, Cr::Mix(Mx::Mixes(Mi::Keep)));
            assert!(s.create_typing(), "its name is typed");
            *s.create.typed_mut() = "Verse".into();
            s.create.typed_end(true);
            assert_eq!(s.create.project.mixes[0].name, "Verse");
            // Another gets a free name when none is typed.
            tap(&mut s, Cr::Mix(Mx::Mixes(Mi::Keep)));
            s.create.typed_end(false);
            assert_eq!(s.create.project.mixes[1].name, "Mix 1");
            s.create.project.strips[1].volume = was * 0.5;
            paint_at(&mut s, size.0, size.1);
            tap(&mut s, Cr::Mix(Mx::Mixes(Mi::Put(0))));
            assert_eq!(at(&s), was, "as it was kept");
            tap(&mut s, Cr::Undo);
            assert_eq!(at(&s), was * 0.5, "and undone like any edit");
            paint_at(&mut s, size.0, size.1);
            tap(&mut s, Cr::Mix(Mx::Mixes(Mi::Drop(0))));
            assert_eq!(s.create.project.mixes.len(), 1);
            paint_at(&mut s, size.0, size.1);
            tap(&mut s, Cr::Mix(Mx::Ask(Ask::Mixes)));
            assert!(s.create.desk.ask.is_none());
        }
    }
}
