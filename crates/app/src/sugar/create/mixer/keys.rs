//! Sidechains as the mixer shows them: the effects the chosen strip keys on others, those of its own that listen
//! elsewhere, and another strip ducked under it in one tap.

use djsugar_studio::fx::EffectKind;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::kit::{self, S1, S2, S3};
use super::super::{Cr, Create, SMALL, TOUCH, say};
use super::{Ask, Mx, NAME, cut, tint_of, touch};
use crate::create::{Ear, Insert, SLOTS, effect_kind};
use crate::state::{State, Target};

/// The colour of a sidechain wherever one is drawn.
pub const KEYS: u32 = kit::LOWS;

/// What a press on a sidechain does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ky {
    /// Opens the keyed effect: its strip and slot.
    Open(usize, u8),
    /// It listens to itself again.
    Off(usize, u8),
}

/// The effect a strip ducks another by, by its place in the studio's list.
fn duck() -> u8 {
    EffectKind::ALL.iter().position(|k| *k == EffectKind::Duck).map_or(0, |n| n as u8 + 1)
}

impl Create {
    /// What `ear` is called.
    pub(in super::super) fn ear_name(&self, ear: Ear) -> &str {
        match ear {
            Ear::Channel(c) => self.project.channels.get(c).map_or("", |c| c.name.as_str()),
            Ear::Strip(s) => self.project.strips.get(s).map_or("", |s| s.name.as_str()),
        }
    }

    /// Every keyed slot as its strip, its place and what keys it.
    pub(super) fn keyed(&self) -> impl Iterator<Item = (usize, usize, Ear)> + '_ {
        self.project.strips.iter().enumerate().flat_map(|(i, s)| {
            s.inserts.iter().enumerate().filter(|x| !x.1.is_empty()).filter_map(move |(k, x)| Some((i, k, x.key?)))
        })
    }

    /// Whether an effect on strip `to` listens to `ear`.
    pub(super) fn keys_into(&self, ear: Ear, to: usize) -> bool {
        self.project.strips[to].inserts.iter().any(|x| !x.is_empty() && x.key == Some(ear))
    }

    pub(super) fn keys_press(&mut self, t: Ky) {
        match t {
            Ky::Open(i, k) => {
                self.desk.strip = i;
                self.insert = Some((i, k));
            }
            Ky::Off(i, k) => {
                self.edit();
                self.project.strips[i].inserts[usize::from(k)].key = None;
            }
        }
    }

    /// Strip `to` turned down whenever strip `from` plays: by a ducker there that listens to nothing yet, or a new
    /// one in its first empty slot.
    pub(super) fn duck_under(&mut self, s: &mut State, from: usize, to: usize) {
        let slots = &self.project.strips[to].inserts;
        let idle = |x: &Insert| x.kind == duck() && x.key.is_none();
        let Some(k) = slots.iter().position(idle).or_else(|| slots.iter().position(Insert::is_empty)) else {
            return say(s, format!("All {SLOTS} slots of {} are filled", self.project.strips[to].name));
        };
        self.edit();
        let x = &mut self.project.strips[to].inserts[k];
        if x.is_empty() {
            *x = Insert::new(duck());
        }
        x.key = Some(Ear::Strip(from));
        let (a, b) = (&self.project.strips[to].name, &self.project.strips[from].name);
        say(s, format!("{a} makes way whenever {b} plays"));
    }

    /// The chosen strip's sidechains both ways, and a way to duck another; returns where they end.
    pub(super) fn sidechains(&mut self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize) -> f32 {
        let mut y = r.y;
        let out: Vec<_> = self.keyed().filter(|x| x.2 == Ear::Strip(i)).collect();
        let own: Vec<_> = self.keyed().filter(|x| x.0 == i).collect();
        for (title, rows, outward) in [("Keys", out, true), ("Keyed by", own, false)] {
            if rows.is_empty() {
                continue;
            }
            y += S3;
            if y > room.y + 8.0 && y < room.y + room.h {
                p.text(r.x + S1, y, kit::CAPTION, title);
            }
            y += S2;
            for (at, k, ear) in rows {
                let b = Rect::new(r.x, y, r.w, TOUCH);
                y += TOUCH + S1;
                if cut(b, room).is_none() {
                    continue;
                }
                let st = &self.project.strips[at];
                let of = if outward { Ear::Strip(at) } else { ear };
                let tint = match of {
                    Ear::Strip(n) => tint_of(n, &self.project.strips[n]),
                    Ear::Channel(n) => super::look::hue(n),
                };
                let main = Rect::new(b.x, b.y, b.w - TOUCH - S1, b.h);
                p.outlined(main.x, main.y, main.w, main.h, kit::R2, kit::INK0, 1.0, kit::LINE_SOFT);
                p.rect(main.x + S2, main.y + S3, 4.0, main.h - S3 * 2.0, 2.0, tint);
                let x = main.x + S2 * 2.0 + 4.0;
                let room_for = main.w - (x - main.x) - TOUCH;
                p.text_in(x, main.y + 21.0, room_for, NAME, self.ear_name(of));
                let ins = &st.inserts[k];
                let ink = if ins.off { kit::TEXT3 } else { kit::TEXT2 };
                p.text_in(x, main.y + 37.0, room_for, Style { colour: ink, ..SMALL }, &self.slot_name(ins));
                kit::icon(p, (main.x + main.w - 24.0, main.y + main.h * 0.5), 8.0, kit::Icon::Duck, KEYS);
                touch(s, main, room, Cr::Mix(Mx::Keys(Ky::Open(at, k as u8))));
                let off = Rect::new(main.x + main.w + S1, b.y, TOUCH, TOUCH);
                if cut(off, room).is_some_and(|c| c.h >= off.h * 0.5) {
                    let t = Target::Create(Cr::Mix(Mx::Keys(Ky::Off(at, k as u8))));
                    kit::icon_button(p, s, off, kit::Icon::Close, kit::Look::Quiet, t);
                }
            }
        }
        if i > 0 {
            let b = Rect::new(r.x, y, r.w, TOUCH);
            self.wide_button(p, s, b, room, "Duck another strip under it", Cr::Mix(Mx::Ask(Ask::Duck)));
            y += TOUCH + S2;
        }
        y
    }

    /// What the open effect may listen to: a caption and a name for each, every channel and every strip that does not
    /// wait for this one.
    pub(in super::super) fn ears(&self, i: usize) -> Vec<(String, Ear)> {
        let channels = self.project.channels.iter().enumerate().map(|(n, c)| (c.name.clone(), Ear::Channel(n)));
        let strips = self.project.strips.iter().enumerate().skip(1).filter(|x| self.project.can_route(x.0, i));
        channels.chain(strips.map(|(n, s)| (format!("{}, the strip", s.name), Ear::Strip(n)))).collect()
    }
}

/// The mark over a crossing whose row keys an effect on its column's strip.
pub(super) fn crossing_mark(p: &mut Painter, c: Rect) {
    p.rect(c.x + c.w - 15.0, c.y + 1.0, 14.0, 14.0, 7.0, kit::INK1);
    kit::icon(p, (c.x + c.w - 8.0, c.y + 8.0), 5.0, kit::Icon::Duck, KEYS);
}

/// Whether an effect of `kind` can listen elsewhere.
pub(in super::super) fn listens(kind: u8) -> bool {
    effect_kind(kind).is_some_and(EffectKind::keyed)
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::paint_at;
    use super::super::tests::{mix, tap};
    use super::*;

    #[test]
    fn a_strip_ducks_another_and_is_shown_doing_it_from_both_sides() {
        let mut s = mix();
        (s.create.desk.strip, s.create.desk.tab) = (1, 1);
        paint_at(&mut s, 1920.0, 1080.0);
        s.with_create(|c, s| c.mix_press(s, Mx::Ask(Ask::Duck)));
        paint_at(&mut s, 1920.0, 1080.0);
        assert!(s.rect_of(Target::Create(Cr::Mix(Mx::To(0)))).is_some(), "the master can make way too");
        s.with_create(|c, s| c.mix_press(s, Mx::To(2)));
        let slot = |s: &State| s.create.project.strips[2].inserts[0];
        assert_eq!((slot(&s).kind, slot(&s).key), (duck(), Some(Ear::Strip(1))));
        paint_at(&mut s, 1920.0, 1080.0);
        assert!(s.rect_of(Target::Create(Cr::Mix(Mx::Keys(Ky::Open(2, 0))))).is_some());
        s.create.desk.strip = 2;
        assert!(!s.create.project.can_route(2, 1), "the strip ducked cannot play into the one it waits for");
        s.create.desk.at = Default::default();
        paint_at(&mut s, 890.0, 411.0);
        for _ in 0..30 {
            if s.rect_of(Target::Create(Cr::Mix(Mx::Keys(Ky::Off(2, 0))))).is_none() {
                s.create_wheel(800.0, 300.0, -TOUCH);
                paint_at(&mut s, 890.0, 411.0);
            }
        }
        tap(&mut s, Cr::Mix(Mx::Keys(Ky::Off(2, 0))));
        assert_eq!(slot(&s).key, None);
        // The ducker there already is taken up again.
        s.with_create(|c, s| c.duck_under(s, 1, 2));
        assert_eq!((slot(&s).key, s.create.project.strips[2].inserts[1].kind), (Some(Ear::Strip(1)), 0));
    }
}
