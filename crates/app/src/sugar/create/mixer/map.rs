//! The routing as a map: the channels at the left, every strip as far from the master as its sound has to go, and a
//! line for each way between them. Dragged from one to another, a way is made, changed or taken out.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::kit::{self, S1, S2, S3, S4};
use super::super::{Cr, Create, SMALL, SUGAR, TEXT, TOUCH, fade, hit};
use super::{GRID_PANE, Mx, NAME, SENDS, keys, look, meter_at, tint_of, touch};
use crate::create::{Ear, NOWHERE, Project};
use crate::state::{State, Target};

/// A place on the map, the room between two columns, and the heading's height.
const W: f32 = 124.0;
const GAP: f32 = 72.0;
const HEAD: f32 = 28.0;
const ROW: f32 = TOUCH + S3;

/// Where each channel and then each strip past the master stands, as its column and row, and the master last.
fn places(p: &Project) -> Vec<(usize, usize)> {
    let (nc, ns) = (p.channels.len(), p.strips.len());
    let ways = |i: usize| {
        let s = &p.strips[i];
        s.sends.iter().map(|x| x.to).chain([s.output]).filter(move |&to| to != NOWHERE && to < ns)
    };
    // How many strips a sound still passes; a file that leads round stops growing after as many rounds as strips.
    let mut far = vec![1usize; ns];
    far[0] = 0;
    for _ in 0..ns {
        let next: Vec<usize> =
            (0..ns).map(|i| if i == 0 { 0 } else { 1 + ways(i).map(|to| far[to]).max().unwrap_or(0) }).collect();
        if next == far {
            break;
        }
        far = next.into_iter().map(|d| d.min(ns)).collect();
    }
    let most = far.iter().copied().max().unwrap_or(0);
    let column = |i: usize| 1 + most - far[i];
    // Row by row beside what plays into it, so the lines cross little.
    let mut at = vec![0.0f32; ns];
    let mut order: Vec<usize> = (0..nc).collect();
    order.sort_by_key(|&c| p.channels[c].strip);
    let mut out = vec![(0, 0); nc + ns];
    for (row, &c) in order.iter().enumerate() {
        out[c] = (0, row);
    }
    for col in 1..=1 + most {
        let mut here: Vec<(f32, usize)> = (0..ns)
            .filter(|&i| column(i) == col)
            .map(|i| {
                let channels = (0..nc).filter(|&c| p.channels[c].strip == i).map(|c| out[c].1 as f32);
                let strips = (1..ns).filter(|&k| column(k) < col && ways(k).any(|to| to == i)).map(|k| at[k]);
                let from: Vec<f32> = channels.chain(strips).collect();
                let mean = from.iter().sum::<f32>() / from.len().max(1) as f32;
                (if from.is_empty() { f32::MAX } else { mean }, i)
            })
            .collect();
        here.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (row, &(_, i)) in here.iter().enumerate() {
            at[i] = row as f32;
            out[if i == 0 { nc + ns - 1 } else { nc + i - 1 }] = (col, row);
        }
    }
    out
}

impl Create {
    /// The strip place `n` of the map is; none for a channel.
    fn strip_at(&self, n: usize) -> Option<usize> {
        let (nc, ns) = (self.project.channels.len(), self.project.strips.len());
        n.checked_sub(nc).map(|k| if k + 1 == ns { 0 } else { k + 1 })
    }

    /// Whether a way from place `n` to strip `to` can be made.
    fn leads(&self, n: usize, to: usize) -> bool {
        match self.strip_at(n) {
            None => true,
            Some(i) => i != to && (self.project.can_route(i, to) || self.project.strips[i].output == to),
        }
    }

    pub(super) fn map(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let all = places(&self.project);
        let (nc, ns) = (self.project.channels.len(), self.project.strips.len());
        let (cols, rows) = all.iter().fold((0, 0), |(a, b), x| (a.max(x.0 + 1), b.max(x.1 + 1)));
        let room = Rect::new(r.x, r.y + HEAD, r.w, r.h - HEAD);
        self.desk.panes[usize::from(GRID_PANE)] = r;
        hit(s, r, Target::Create(Cr::Mix(Mx::Ground(GRID_PANE))));
        // Spread over a wide screen, scrolled on a narrow one.
        let gap = ((r.w - 2.0 * S4 - cols as f32 * W) / (cols.max(2) - 1) as f32).clamp(GAP, 180.0);
        let at = &mut self.desk.at[usize::from(GRID_PANE)];
        at.0 = at.0.min((2.0 * S4 + cols as f32 * (W + gap) - gap - room.w).max(0.0));
        at.1 = at.1.min((rows as f32 * ROW + S4 - room.h).max(0.0));
        let (ax, ay) = *at;
        let box_of = |n: usize| {
            let (c, row) = all[n];
            Rect::new(room.x + S4 + c as f32 * (W + gap) - ax, room.y + S2 + row as f32 * ROW - ay, W, TOUCH)
        };
        let place = |i: usize| if i == 0 { nc + ns - 1 } else { nc + i - 1 };
        let from = |b: Rect| (b.x + b.w, b.y + b.h * 0.5);
        let into = |b: Rect| (b.x, b.y + b.h * 0.5);
        // The chosen strip's ways, or all where the one chosen is the master.
        let chosen = self.chosen();
        let mut line = |a: usize, b: usize, ink: u32, w: f32, drop: f32| {
            let near = chosen == 0 || a == place(chosen) || b == place(chosen);
            let ink = if near { ink } else { look::mix(kit::INK1, ink, 0.3) };
            let ((x0, y0), (x1, y1)) = (from(box_of(a)), into(box_of(b)));
            let (y0, y1) = (y0 + drop, y1 + drop);
            let bend = x0 + S3 + (a % 5) as f32 * 5.0;
            for (q, z) in [((x0, y0), (bend, y0)), ((bend, y0), (x1 - S3, y1)), ((x1 - S3, y1), (x1, y1))] {
                p.line(q, z, w, ink);
            }
        };
        for (c, ch) in self.project.channels.iter().enumerate() {
            line(c, place(ch.strip.min(ns - 1)), look::hue(c), 1.5, 0.0);
        }
        for (i, st) in self.project.strips.iter().enumerate().skip(1) {
            for x in &st.sends {
                line(place(i), place(x.to), SENDS, 1.0 + 2.0 * x.level, 8.0);
            }
            if st.output < ns {
                line(place(i), place(st.output), tint_of(i, st), 2.0, 0.0);
            }
        }
        for (i, _, ear) in self.keyed() {
            let a = match ear {
                Ear::Channel(c) => c,
                Ear::Strip(k) => place(k),
            };
            line(a, place(i), keys::KEYS, 1.0, -8.0);
        }
        self.desk.nodes.clear();
        for n in 0..all.len() {
            let b = box_of(n);
            if b.x + b.w <= room.x || b.x >= room.x + room.w || b.y + b.h <= room.y || b.y >= room.y + room.h {
                continue;
            }
            let strip = self.strip_at(n);
            let t = Cr::Mix(Mx::Node(n));
            let (name, tint) = match strip {
                Some(i) => (&self.project.strips[i].name, tint_of(i, &self.project.strips[i])),
                None => (&self.project.channels[n].name, look::hue(n)),
            };
            // Where the wire in hand cannot go is dimmed.
            let open = self.desk.wire.is_none_or(|w| w.0 == n || strip.is_some_and(|to| self.leads(w.0, to)));
            let lit = kit::lift(s, Target::Create(t));
            let picked = strip == Some(chosen);
            let ground = look::mix(look::mix(kit::INK2, tint, if picked { 0.2 } else { 0.06 }), kit::INK4, lit * 0.6);
            let edge = if picked { SUGAR } else { kit::LINE };
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, if open { ground } else { kit::INK1 }, 1.0, edge);
            p.rect(b.x + S2, b.y + S3, 4.0, b.h - 2.0 * S3, 2.0, if open { tint } else { kit::LINE });
            let ink = if open { TEXT } else { kit::TEXT3 };
            p.text_in(b.x + S4 + S1, b.y + 28.0, b.w - S4 - S3, Style { colour: ink, ..NAME }, name);
            if let Some(level) = strip.and_then(|i| self.desk.meters.get(i)).map(|m| m.level()).filter(|l| *l > 1e-3) {
                let full = b.w - S4 - S3;
                p.rect(b.x + S4 + S1, b.y + b.h - 9.0, full * meter_at(20.0 * level.log10()), 3.0, 1.5, kit::PLAY);
            }
            touch(s, b, room, t);
            if let Some(i) = strip {
                self.desk.nodes.push((b, i));
            }
        }
        if let Some((n, to)) = self.desk.wire {
            p.line(from(box_of(n)), to, 2.5, SUGAR);
            p.rect(to.0 - 5.0, to.1 - 5.0, 10.0, 10.0, 5.0, SUGAR);
        }
        p.layer();
        p.rect(r.x, r.y, r.w, HEAD, 0.0, kit::INK1);
        let hint = "Drag across: a send, then the output, then neither";
        p.text_in(r.x + S4, r.y + 18.0, r.w - 260.0, SMALL, hint);
        let mut x = r.x + r.w - S4;
        for (word, ink) in [("Sidechain", keys::KEYS), ("Send", SENDS), ("Output", kit::TEXT2)] {
            x -= p.text_width(kit::CAPTION, word);
            p.text(x, r.y + 18.0, kit::CAPTION, word);
            p.rect(x - 18.0, r.y + 13.5, 14.0, 2.0, 1.0, ink);
            x -= 18.0 + S3;
        }
        p.rect(r.x, r.y + HEAD - 1.0, r.w, 1.0, 0.0, fade(kit::LINE, 0x80));
    }

    /// The end of the wire drawn from place `n` follows the finger.
    pub(super) fn wire_drag(&mut self, n: usize, x: f32, y: f32) {
        if self.desk.wire.is_some() || (x - self.tap.0).hypot(y - self.tap.1) > 8.0 {
            // The master plays into nothing.
            self.desk.wire = (self.strip_at(n) != Some(0)).then_some((n, (x, y)));
        }
    }

    /// Lets go of place `n`: a tap chooses it, a wire dropped on a strip steps the way there.
    pub(super) fn wire_drop(&mut self, n: usize) {
        let Some((_, (x, y))) = self.desk.wire.take() else {
            match self.strip_at(n) {
                Some(i) => self.desk.strip = i,
                None => self.channel = n,
            }
            return;
        };
        let to = self.desk.nodes.iter().find(|b| b.0.hit(x, y)).map(|b| b.1);
        if let Some(to) = to.filter(|&to| self.leads(n, to)) {
            self.cross(n, to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::paint_at;
    use super::super::tests::{mix, tap};
    use super::*;
    use crate::create::SendTo;

    #[test]
    fn every_way_leads_to_the_right_and_a_round_one_ends() {
        let mut p = mix().create.project;
        let (nc, ns) = (p.channels.len(), p.strips.len());
        let ahead = |p: &Project| {
            let at = places(p);
            let col = |i: usize| at[if i == 0 { nc + ns - 1 } else { nc + i - 1 }].0;
            (1..ns).all(|i| {
                let s = &p.strips[i];
                s.sends.iter().map(|x| x.to).chain([s.output]).filter(|&t| t < ns).all(|t| col(t) > col(i))
            })
        };
        assert!(ahead(&p));
        let mut at = places(&p);
        at.sort_unstable();
        at.dedup();
        assert_eq!(at.len(), nc + ns, "no two in one place");
        p.strips[6].sends = vec![SendTo { to: 1, level: 1.0, pre: false }];
        assert_eq!(places(&p).len(), nc + ns);
    }

    #[test]
    fn a_wire_dragged_across_steps_the_way_and_never_makes_a_loop() {
        let mut s = mix();
        s.create.desk.routes = true;
        s.create.desk.map = true;
        paint_at(&mut s, 1920.0, 1080.0);
        let nc = s.create.project.channels.len();
        let node = |i: usize| Cr::Mix(Mx::Node(nc + i - 1));
        let drag = |s: &mut State, a: Cr, b: Cr| {
            let mid = |s: &State, t: Cr| {
                let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the map"));
                (r.x + r.w * 0.5, r.y + r.h * 0.5)
            };
            let (from, to) = (mid(s, a), mid(s, b));
            s.create_press(a, from);
            s.create_drag(a, to.0, to.1);
            paint_at(s, 1920.0, 1080.0);
            s.create_release(a, to);
            paint_at(s, 1920.0, 1080.0);
        };
        drag(&mut s, node(2), node(3));
        assert_eq!(s.create.project.strips[2].sends[0].to, 3);
        drag(&mut s, node(3), node(2));
        assert!(s.create.project.strips[3].sends.is_empty(), "it would come back");
        drag(&mut s, node(2), node(3));
        assert_eq!((s.create.project.strips[2].output, s.create.project.strips[2].sends.len()), (3, 0));
        drag(&mut s, Cr::Mix(Mx::Node(0)), node(5));
        assert_eq!(s.create.project.channels[0].strip, 5);
        let n = s.create.history_len();
        tap(&mut s, node(3));
        assert_eq!((s.create.desk.strip, s.create.history_len()), (3, n), "a tap only chooses");
    }
}
