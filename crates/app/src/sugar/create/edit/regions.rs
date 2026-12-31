//! The editor's marks as things of their own: dragged by their flags, named, and listed as the regions between them,
//! to be found, heard, renamed and taken away.

use std::ops::Range;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::{Cr, Create, hit, kit, say};
use super::doc::Doc;
use super::{Ed, Grab, NEAR, PICKS, RULER, Session, clock};
use crate::state::{State, Target};
use kit::{Icon, Look, TOUCH};

/// How far down the waveform a flag can be taken hold of: as far as the ruler's own touch reaches.
const FLAG: f32 = 14.0;
/// The list's width, on a screen with room to spare.
const WIDE: f32 = 340.0;

/// What region `r`, the `k`th, of `sound` is called: by the mark it starts at, or by its number.
pub(super) fn called(d: &Doc, r: &Range<usize>, k: usize, sound: &str) -> String {
    d.name_at(r.start).map_or_else(|| format!("{sound} {}", k + 1), str::to_owned)
}

impl Session {
    /// The mark whose flag is under a finger at (x, y), the nearest of them.
    pub(super) fn flag_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        if y < self.wave.y - RULER * 0.35 || y > self.wave.y + FLAG {
            return None;
        }
        // A flag flies to the right of its mark.
        let off = |m: usize| (self.x_of(m) + 4.0 - x).abs();
        let near = self.doc().marks.iter().enumerate().map(|(i, m)| (i, off(*m)));
        near.min_by(|a, b| a.1.total_cmp(&b.1)).filter(|n| n.1 < NEAR).map(|n| n.0)
    }

    /// Mark `i` follows a finger that came down at `from`, once it has moved enough to be meant.
    pub(super) fn drag_flag(&mut self, i: usize, from: f32, x: f32) {
        let moved = matches!(self.grab, Some(Grab::Flag(_, true)));
        if !moved && (x - from).abs() < PICKS {
            return;
        }
        // Snapping to marks would only hold it to itself.
        let to = if self.snap == super::Snap::Marks { self.frame_at(x) } else { self.snapped(self.frame_at(x)) };
        let mut d = self.moving.take().unwrap_or_else(|| self.hist.now().clone());
        d.move_mark(i, to);
        (self.moving, self.grab) = (Some(d), Some(Grab::Flag(i, true)));
    }

    /// The flag let go: moved, it is a step of the history; only touched, its region is picked.
    pub(super) fn drop_flag(&mut self, i: usize, moved: bool) {
        match self.moving.take().filter(|_| moved) {
            Some(d) if d != *self.hist.now() => self.push("Move mark", d),
            Some(_) => {}
            None => self.pick_region(i + 1),
        }
    }

    /// The document's regions from end to end.
    fn regions_all(&self) -> Vec<Range<usize>> {
        self.doc().regions(&(0..self.doc().len()))
    }

    /// The region that starts at the `n`th mark (0 the sound's start) picked, and brought into view.
    fn pick_region(&mut self, n: usize) {
        let from = n.checked_sub(1).map_or(Some(0), |i| self.doc().marks.get(i).copied());
        let Some(r) = from.map(|f| self.doc().region_at(f)).filter(|r| r.len() > 1) else { return };
        (self.cursor, self.band) = (r.start, None);
        self.sel = Some(r.clone());
        let seen = self.from..self.from + self.per * f64::from(self.wave.w);
        if !seen.contains(&(r.start as f64)) {
            self.view(r.start as f64 - (seen.end - seen.start) * 0.1, self.per);
        }
    }

    /// The names on the flags, where there is room before the next.
    pub(super) fn flags(&self, p: &mut Painter, r: Rect) {
        let d = self.doc();
        for (at, name) in &d.names {
            let x = self.x_of(*at);
            if x < r.x || x > r.x + r.w - 24.0 {
                continue;
            }
            let next = d.marks.get(d.marks.partition_point(|m| m <= at)).map_or(r.x + r.w, |m| self.x_of(*m));
            let room = next.min(r.x + r.w) - x - 14.0;
            if room >= 16.0 {
                let w = (p.text_width(kit::CAPTION, name) + 8.0).min(room);
                p.rect(x + 9.0, r.y + 1.0, w, 14.0, kit::R1, kit::INK2);
                p.text_in(x + 13.0, r.y + 11.5, w - 6.0, Style { colour: kit::TEXT, ..kit::CAPTION }, name);
            }
        }
    }

    /// The regions over the right of the sound: a tap picks and plays one, its mark is named or taken away.
    /// `typed` is the mark being named and its name so far.
    pub(super) fn region_list(&mut self, p: &mut Painter, s: &mut State, r: Rect, typed: Option<(usize, &str)>) {
        let all = self.regions_all();
        // The first region has a mark only when one stands on the sound's very start.
        let marked = usize::from(self.doc().marks.first() == Some(&0));
        let w = r.w.min(WIDE);
        let high = (all.len() as f32 * TOUCH).min(r.h);
        let b = Rect::new(r.x + r.w - w, r.y, w, high.max(TOUCH));
        let scroll = self.regions.unwrap_or(0.0).clamp(0.0, all.len() as f32 * TOUCH - high);
        self.regions = Some(scroll);
        p.layer();
        kit::sheet(p, b);
        let picked = self.sel.clone();
        for (k, q) in all.iter().enumerate() {
            let y = b.y + k as f32 * TOUCH - scroll;
            // Whole rows only: nothing is cut in half at the edges.
            if y < b.y - 0.5 || y + TOUCH > b.y + b.h + 0.5 {
                continue;
            }
            let row = Rect::new(b.x, y, b.w, TOUCH);
            let go = Target::Create(Cr::Edit(Ed::Region(k as u16)));
            kit::row(p, s, row, picked.as_ref() == Some(q), go);
            let mark = (k + marked).checked_sub(1);
            let side = if mark.is_some() { 2.0 * TOUCH } else { 0.0 };
            let name = match typed.filter(|t| Some(t.0) == mark) {
                Some((_, text)) => format!("{text}|"),
                None => called(self.doc(), q, k, "Region"),
            };
            let room = row.w - side - 2.0 * kit::S3;
            p.text_in(row.x + kit::S3, y + 20.0, room, kit::BODY, &name);
            let d = self.doc();
            let when = format!("{}   {:.2} s", clock(d.secs(q.start)), d.secs(q.len()));
            p.text_in(row.x + kit::S3, y + 37.0, room, kit::SMALL, &when);
            hit(s, Rect::new(row.x, y, row.w - side, TOUCH), go);
            if let Some(i) = mark {
                let at = |n: f32| Rect::new(row.x + row.w - n * TOUCH, y, TOUCH, TOUCH);
                let edit = |t: Ed| Target::Create(Cr::Edit(t));
                kit::icon_button(p, s, at(2.0), Icon::Pencil, Look::Quiet, edit(Ed::NameMark(i as u16)));
                kit::icon_button(p, s, at(1.0), Icon::Delete, Look::Quiet, edit(Ed::DropMark(i as u16)));
            }
        }
    }
}

impl Create {
    /// What a mark is called now, for its name to be typed over.
    pub(in super::super) fn ed_mark_name(&self, i: usize) -> Option<String> {
        let d = self.editor.open.as_deref()?.doc();
        Some(d.name_at(*d.marks.get(i)?).unwrap_or_default().to_owned())
    }

    pub(in super::super) fn ed_named(&mut self, i: usize, name: &str) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let mut d = e.doc().clone();
        if let Some(&at) = d.marks.get(i) {
            d.call(at, name);
            e.push("Name mark", d);
        }
    }

    pub(super) fn region_press(&mut self, s: &mut State, t: Ed) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        match t {
            Ed::Regions => {
                e.list = false;
                e.regions = if e.regions.is_some() { None } else { Some(0.0) };
                if e.regions.is_some() && e.doc().marks.is_empty() {
                    say(s, "Mark the sound with Mark, Beats or Hits: each part is listed here".into());
                }
            }
            Ed::Region(k) => {
                e.grab = e.regions.map(Grab::Scroll);
                let marked = usize::from(e.doc().marks.first() == Some(&0));
                e.pick_region(usize::from(k) + marked);
                self.ed_sound(s, None);
            }
            Ed::DropMark(i) => {
                let mut d = e.doc().clone();
                if let Some(&at) = d.marks.get(usize::from(i)) {
                    d.toggle_mark(at, 0);
                    e.push("Clear mark", d);
                }
            }
            Ed::Jump(on) => {
                let d = e.doc();
                let i = d.marks.partition_point(|m| if on { *m <= e.cursor } else { *m < e.cursor });
                let to = if on {
                    d.marks.get(i).copied().unwrap_or(d.len())
                } else {
                    i.checked_sub(1).map_or(0, |k| d.marks[k])
                };
                (e.cursor, e.sel, e.band) = (to, None, None);
                let x = e.x_of(to);
                if x < e.wave.x || x > e.wave.x + e.wave.w {
                    e.view(to as f64 - e.per * f64::from(e.wave.w) * 0.5, e.per);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::SOUND;
    use super::*;
    use crate::state::View;
    use djsugar_studio::Sample;

    fn opened() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SOUND;
        let mut d = Doc::new(Sample::mono(1_000.0, vec![0.2; 1_000]));
        d.marks = vec![200, 600];
        s.create.editor.open = Some(Box::new(Session::new(super::super::Home::Nowhere, "Loop".into(), d)));
        super::super::super::tests::paint_at(&mut s, 900.0, 520.0);
        s
    }

    fn ed(s: &mut State) -> &mut Session {
        s.create.editor.open.as_deref_mut().expect("open")
    }

    #[test]
    fn a_mark_is_dragged_by_its_flag_as_one_step_and_a_tap_on_it_picks_its_region() {
        let mut s = opened();
        ed(&mut s).snap = super::super::Snap::Off;
        let (x, y) = (ed(&mut s).x_of(200) + 2.0, ed(&mut s).wave.y + 4.0);
        let scrub = Cr::Edit(Ed::Scrub);
        s.create_press(scrub, (x, y));
        for k in 1..=10 {
            s.create_drag(scrub, x + k as f32 * 8.0, y);
        }
        s.create_release(scrub, (x + 80.0, y));
        let e = ed(&mut s);
        let want = 200 + (80.0 * e.per) as usize;
        assert!(e.doc().marks[0].abs_diff(want) < 6 && e.doc().marks[1] == 600, "{:?}", e.doc().marks);
        assert_eq!(e.hist.labels().collect::<Vec<_>>(), ["Opened", "Move mark"]);
        let x = ed(&mut s).x_of(600) + 2.0;
        s.create_press(scrub, (x, y));
        s.create_release(scrub, (x, y));
        assert_eq!(ed(&mut s).sel, Some(600..1_000));
        assert_eq!(ed(&mut s).hist.labels().count(), 2, "a tap changes nothing");
    }

    #[test]
    fn regions_are_listed_named_jumped_to_and_taken_away() {
        let mut s = opened();
        let press = |s: &mut State, t: Ed| s.create_press(Cr::Edit(t), (0.0, 0.0));
        press(&mut s, Ed::Regions);
        super::super::super::tests::paint_at(&mut s, 900.0, 520.0);
        for t in [Ed::Region(0), Ed::Region(2), Ed::NameMark(0), Ed::DropMark(1)] {
            let r = s.rect_of(Target::Create(Cr::Edit(t))).unwrap_or_else(|| panic!("{t:?} is listed"));
            assert!(r.w >= TOUCH && r.h >= TOUCH);
        }
        press(&mut s, Ed::NameMark(0));
        s.create.naming.as_mut().unwrap().1 = "Hook".into();
        s.create.typed_end(true);
        assert_eq!(ed(&mut s).doc().name_at(200), Some("Hook"));
        assert_eq!(called(ed(&mut s).doc(), &(200..600), 1, "Loop"), "Hook");
        assert_eq!(called(ed(&mut s).doc(), &(600..1_000), 2, "Loop"), "Loop 3");
        press(&mut s, Ed::Region(1));
        assert_eq!(ed(&mut s).sel, Some(200..600));
        press(&mut s, Ed::Jump(true));
        assert_eq!(ed(&mut s).cursor, 600);
        press(&mut s, Ed::Jump(false));
        press(&mut s, Ed::Jump(false));
        assert_eq!(ed(&mut s).cursor, 0);
        press(&mut s, Ed::DropMark(0));
        assert_eq!((ed(&mut s).doc().marks.clone(), ed(&mut s).doc().names.len()), (vec![600], 0));
    }
}
