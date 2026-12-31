//! Strips held together on the mixer: made from the linked ones, folded from the group's head, and a ground behind
//! those that belong together.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::super::kit::{self, S1};
use super::super::{Create, say};
use super::{STRIP_W, look, tint_of};
use crate::create::Group;
use crate::state::State;

/// What a press on a group does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gp {
    /// The linked strips, or the chosen one, put in a new group.
    Make,
    /// Shows or hides what is in the group.
    Fold(usize),
    /// Takes the chosen group apart.
    Part,
}

impl Create {
    pub(super) fn group_press(&mut self, s: &mut State, t: Gp) {
        match t {
            Gp::Make => {
                let mut picked = if self.desk.linking { self.desk.linked.clone() } else { Vec::new() };
                picked.retain(|&i| i > 0);
                if picked.is_empty() {
                    picked.push(self.chosen());
                }
                if picked == [0] {
                    return say(s, "Link the strips to put together, then Group".into());
                }
                self.edit();
                let n = self.project.strips.iter().filter(|x| x.group != Group::No).count() + 1;
                if let Some(g) = self.project.group_strips(&picked, &format!("Group {n}")) {
                    let within = self.project.members(g).len();
                    self.desk.strip = g;
                    self.desk.linking = false;
                    self.desk.linked.clear();
                    let strips = if within == 1 { "strip" } else { "strips" };
                    say(s, format!("{within} {strips} in Group {n}: its fader and effects work on them all"));
                }
            }
            Gp::Fold(g) => {
                self.edit();
                let st = &mut self.project.strips[g];
                st.group = if st.group == Group::Folded { Group::Open } else { Group::Folded };
                // What is chosen stays in sight.
                if self.project.is_folded_away(self.desk.strip) {
                    self.desk.strip = g;
                }
            }
            Gp::Part => {
                let g = self.chosen();
                if self.project.strips[g].group != Group::No {
                    self.edit();
                    self.project.ungroup(g);
                    self.desk.linked.clear();
                    self.desk.strip = g.min(self.project.strips.len() - 1);
                }
            }
        }
    }

    /// The strips beside the master that are shown, in order.
    pub(super) fn in_sight(&self) -> Vec<usize> {
        (1..self.project.strips.len()).filter(|&i| !self.project.is_folded_away(i)).collect()
    }

    /// The strip shown beside the chosen one, to its left or right.
    pub(super) fn beside(&self, right: bool) -> usize {
        let all = self.in_sight();
        let i = self.chosen();
        let found = if right { all.iter().find(|&&k| k > i) } else { all.iter().rev().find(|&&k| k < i) };
        found.copied().unwrap_or(if right { i } else { 0 })
    }

    /// The ground behind each group and what follows it, from `x_of` the strips' places; `r` is the strips' own room.
    pub(super) fn group_grounds(&self, p: &mut Painter, r: Rect, shown: &[usize], x_of: impl Fn(usize) -> f32) {
        for (n, &g) in shown.iter().enumerate() {
            let st = &self.project.strips[g];
            if st.group != Group::Open {
                continue;
            }
            let run = shown[n + 1..].iter().take_while(|&&i| self.inside(i, g)).count();
            let (x, w) = (x_of(n) - S1 * 0.5, (run + 1) as f32 * STRIP_W);
            let (a, b) = (x.max(r.x), (x + w).min(r.x + r.w));
            if run > 0 && b > a {
                p.rect(a, r.y, b - a, r.h, kit::R3, look::mix(kit::INK1, tint_of(g, st), 0.16));
            }
        }
    }

    fn inside(&self, i: usize, g: usize) -> bool {
        let mut at = i;
        while let Some(up) = self.project.group_of(at).filter(|&u| u != at) {
            if up == g {
                return true;
            }
            at = up;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Cr;
    use super::super::super::tests::paint_at;
    use super::super::Mx;
    use super::super::tests::{mix, tap};
    use super::*;
    use crate::state::{Key, Mods, Target};

    #[test]
    fn linked_strips_are_grouped_folded_and_parted_by_touch() {
        let mut s = mix();
        paint_at(&mut s, 1920.0, 1080.0);
        tap(&mut s, Cr::Mix(Mx::Link));
        tap(&mut s, Cr::Mix(Mx::Pick(2)));
        tap(&mut s, Cr::Mix(Mx::Group(Gp::Make)));
        let g = s.create.desk.strip;
        assert_eq!((s.create.project.strips[g].group, s.create.project.members(g).len()), (Group::Open, 2));
        paint_at(&mut s, 1920.0, 1080.0);
        let head = |s: &State, i: usize| s.rect_of(Target::Create(Cr::Mix(Mx::Pick(i))));
        assert!(head(&s, g + 1).is_some());
        s.create.desk.strip = g + 1;
        let fold = Cr::Mix(Mx::Group(Gp::Fold(g)));
        let r = s.rect_of(Target::Create(fold)).expect("the group's head folds it");
        assert!(r.w >= 48.0 && r.h >= 48.0, "{r:?}");
        s.create_press(fold, (r.x + 24.0, r.y + 24.0));
        paint_at(&mut s, 1920.0, 1080.0);
        assert!(head(&s, g).is_some() && head(&s, g + 1).is_none(), "what is in it is out of sight");
        assert_eq!(s.create.desk.strip, g, "the group stands for what was chosen");
        s.create_key(Key::Right, Mods::default());
        assert_eq!(s.create.desk.strip, g + 3, "past what is folded away");
        s.create.desk.strip = g;
        let n = s.create.project.strips.len();
        s.with_create(|c, s| c.group_press(s, Gp::Part));
        assert_eq!(s.create.project.strips.len(), n - 1);
        assert!((1..n - 1).all(|i| !s.create.project.is_folded_away(i)));
    }
}
