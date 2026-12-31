//! The editor's markers and named parts on the screen: drawn over the sound, moved by a finger on the ruler, and
//! listed to be gone to, named and taken away.

use std::ops::Range;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::{Cr, Named, kit};
use super::{Ed, Grab, Session, clock};
use crate::create::look;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use kit::{Icon, Look, TOUCH};

/// How near a flag a finger on the ruler takes it.
const REACH: f32 = 14.0;
/// A part's bar along the foot of the sound.
const BAR: f32 = 16.0;
/// How wide the list is at most.
const WIDE: f32 = 380.0;

/// A marker, or a part when it is a stretch; `i` counts the markers first, then the parts.
pub(super) struct Flag {
    pub i: usize,
    pub span: Range<usize>,
    pub name: String,
}

impl Session {
    /// All that is marked, in order of time.
    pub(super) fn flags(&self) -> Vec<Flag> {
        let d = self.doc();
        let marks = d.marks.iter().map(|m| (*m..*m, d.names.get(m).cloned().unwrap_or_default()));
        let parts = d.parts.iter().map(|p| (p.span.clone(), p.name.clone()));
        let mut all: Vec<Flag> =
            marks.chain(parts).enumerate().map(|(i, (span, name))| Flag { i, span, name }).collect();
        all.sort_by_key(|f| (f.span.start, f.span.end));
        all
    }

    /// What flag `i` is called now, or would be if it had no name.
    pub(super) fn flag_name(&self, i: usize) -> Option<String> {
        let d = self.doc();
        let (name, other) = match d.marks.get(i) {
            Some(m) => (d.names.get(m).map_or("", String::as_str), format!("Marker {}", i + 1)),
            None => {
                let k = i - d.marks.len();
                (d.parts.get(k)?.name.as_str(), format!("Region {}", k + 1))
            }
        };
        Some(if name.is_empty() { other } else { name.to_owned() })
    }

    /// Where flag `i` is, a marker at both ends of nothing; and the flag that is there.
    pub(super) fn flag_span(&self, i: usize) -> Option<Range<usize>> {
        let d = self.doc();
        let part = || d.parts.get(i.checked_sub(d.marks.len())?).map(|p| p.span.clone());
        d.marks.get(i).map(|m| *m..*m).or_else(part)
    }

    pub(super) fn flag_at(&self, span: &Range<usize>) -> Option<usize> {
        self.flags().into_iter().find(|f| f.span == *span).map(|f| f.i)
    }

    pub(super) fn name_flag(&mut self, i: usize, name: &str) {
        let mut d = self.doc().clone();
        match d.marks.get(i) {
            Some(m) => drop(d.names.insert(*m, name.to_owned())),
            None => match d.parts.get_mut(i - d.marks.len()) {
                Some(p) => name.clone_into(&mut p.name),
                None => return,
            },
        }
        self.push("Name", d);
    }

    pub(super) fn drop_flag(&mut self, i: usize) {
        let mut d = self.doc().clone();
        if let Some(&m) = d.marks.get(i) {
            d.toggle_mark(m, 0);
            return self.push("No marker", d);
        }
        let k = i - d.marks.len();
        if k < d.parts.len() {
            d.parts.remove(k);
            self.push("No region", d);
        }
    }

    /// The cursor put on a marker, or a part picked, and brought into view.
    pub(super) fn go_flag(&mut self, i: usize) {
        let Some(span) = self.flag_span(i) else { return };
        (self.cursor, self.band) = (span.start, None);
        self.sel = Some(span.clone()).filter(|s| s.len() > 1);
        self.show(&span);
    }

    /// Moves the view to `span` when it is not in it whole, zooming out only when it does not fit.
    pub(super) fn show(&mut self, span: &Range<usize>) {
        let wide = self.per * f64::from(self.wave.w);
        let (a, b) = (span.start as f64, span.end as f64);
        if a >= self.from && b <= self.from + wide {
            return;
        }
        if b - a > wide {
            return self.zoom_to(span);
        }
        self.view((a + b - wide) * 0.5, self.per);
    }

    /// The marker or part's edge next before or after the cursor, or the selection.
    pub(super) fn step_flag(&mut self, on: bool) {
        let d = self.doc();
        let edges = d.parts.iter().flat_map(|p| [p.span.start, p.span.end]);
        let mut all: Vec<usize> = d.marks.iter().copied().chain(edges).chain([0, d.len()]).collect();
        all.sort_unstable();
        let at = self.cursor;
        let to = if on { all.iter().find(|m| **m > at) } else { all.iter().rev().find(|m| **m < at) };
        if let Some(&to) = to {
            (self.cursor, self.sel, self.band) = (to, None, None);
            self.show(&(to..to));
        }
    }

    /// What is picked named as a part; with nothing picked, every stretch between two markers. How many.
    pub(super) fn add_parts(&mut self) -> usize {
        let mut d = self.doc().clone();
        let spans = match &self.sel {
            Some(r) => vec![r.clone()],
            None if d.marks.is_empty() => return 0,
            None => d.regions(&(0..d.len())),
        };
        let n = spans.len();
        for span in spans {
            let name = d.name_of(&span).map_or_else(|| format!("Region {}", d.parts.len() + 1), str::to_owned);
            d.name_part(span, name);
        }
        self.push(if n == 1 { "Region" } else { "Regions" }, d);
        n
    }

    /// The stretches to be kept one by one and what each is called: the parts, or without any the slices, that are
    /// picked.
    pub(super) fn each_part(&self) -> Vec<(Range<usize>, String)> {
        let (d, own) = (self.doc(), self.span());
        let parts = d.parts.iter().map(|p| p.span.clone()).filter(|p| p.start >= own.start && p.end <= own.end);
        let mut spans: Vec<Range<usize>> = parts.collect();
        if spans.is_empty() {
            spans = d.regions(&own);
        }
        let name = |(k, s): (usize, Range<usize>)| {
            let name = d.name_of(&s).map_or_else(|| (k + 1).to_string(), str::to_owned);
            (s, name)
        };
        spans.into_iter().enumerate().map(name).collect()
    }

    /// A finger on the ruler takes the flag under it; false when it is on none.
    pub(super) fn take_flag(&mut self, x: f32, y: f32) -> bool {
        // Close together, flags leave the upper half of the ruler to be scrubbed on.
        if y < self.wave.y - super::RULER * 0.5 {
            return false;
        }
        let near = |(i, m): (usize, &usize)| (i, (self.x_of(*m) - x).abs());
        let near = self.doc().marks.iter().enumerate().map(near).filter(|n| n.1 < REACH);
        let Some((i, _)) = near.min_by(|a, b| a.1.total_cmp(&b.1)) else { return false };
        self.grab = Some(Grab::Flag(i, None));
        true
    }

    /// The part whose bar along the foot of the sound is at `x`, `y`.
    pub(super) fn part_at(&self, x: f32, y: f32) -> Option<Range<usize>> {
        let foot = self.wave.y + self.wave.h;
        let at = self.frame_at(x);
        let shortest = self.doc().parts.iter().filter(|p| p.span.contains(&at)).min_by_key(|p| p.span.len());
        shortest.filter(|_| y > foot - TOUCH * 0.75 && y <= foot).map(|p| p.span.clone())
    }

    /// Markers with their names, and the parts' bars.
    pub(super) fn draw_flags(&self, p: &mut Painter, wave: Rect) {
        let d = self.doc();
        let inside = |x: f32| x.clamp(wave.x, wave.x + wave.w);
        for (k, part) in d.parts.iter().enumerate() {
            let (a, b) = (inside(self.x_of(part.span.start)), inside(self.x_of(part.span.end)));
            if b - a < 1.0 {
                continue;
            }
            let hue = look::hue(k);
            let y = wave.y + wave.h - BAR - 5.0;
            // Over the spectrum it is seen through.
            let ground = look::mix(kit::INK2, hue, 0.4);
            p.rect(a, y, b - a, BAR, kit::R1, if self.spectral { fade(ground, 0x90) } else { ground });
            p.rect(a, y, 2.5, BAR, 1.25, hue);
            if b - a > 24.0 {
                p.text_in(a + 7.0, y + 11.5, b - a - 10.0, look::CLIP_NAME, &part.name);
            }
        }
        for (i, m) in d.marks.iter().enumerate() {
            let held = match self.grab {
                Some(Grab::Flag(k, Some(to))) if k == i => Some(to),
                _ => None,
            };
            let x = self.x_of(held.unwrap_or(*m));
            if x < wave.x - 1.0 || x > wave.x + wave.w + 1.0 {
                continue;
            }
            let tint = if held.is_some() { look::HEAD } else { kit::AUDIO };
            match d.names.get(m).filter(|_| x + 24.0 < wave.x + wave.w) {
                Some(name) => look::flag(p, (x, wave.y), wave.h, tint, None, name),
                None => {
                    p.rect(x - 0.5, wave.y, 1.0, wave.h, 0.0, fade(tint, 0xc0));
                    if x >= wave.x && x + 8.0 <= wave.x + wave.w {
                        p.tri([(x, wave.y), (x + 8.0, wave.y), (x, wave.y + 8.0)], 0.5, tint);
                    }
                }
            }
        }
    }

    /// All that is marked in a list: gone to, named or taken away at a touch. `typed` is the name being typed.
    pub(super) fn list_flags(&mut self, p: &mut Painter, s: &mut State, r: Rect, typed: Option<(Range<usize>, &str)>) {
        let ed = |t: Ed| Target::Create(Cr::Edit(t));
        let all = self.flags();
        let rows = ((r.h / TOUCH) as usize).saturating_sub(1).max(1);
        let shown = rows.min(all.len().max(2));
        let pages = all.len().div_ceil(rows).max(1);
        self.flag_page %= pages;
        let w = r.w.min(WIDE);
        let b = Rect::new(r.x + r.w - w, r.y, w, (shown + 1) as f32 * TOUCH);
        p.layer();
        kit::sheet(p, b);
        // What is under the sheet is not touched through it.
        hit(s, b, ed(Ed::Flags));
        let middle = |row: usize| b.y + row as f32 * TOUCH;
        p.text(b.x + kit::S4, middle(0) + 29.0, kit::TITLE, "Markers");
        let at = |k: usize| Rect::new(b.x + b.w - (k + 1) as f32 * TOUCH, middle(0), TOUCH, TOUCH);
        kit::icon_button(p, s, at(0), Icon::Close, Look::Quiet, ed(Ed::Flags));
        if pages > 1 {
            let label = format!("{}/{pages}", self.flag_page + 1);
            kit::button(p, s, at(1), &label, Look::Quiet, ed(Ed::FlagPage));
        }
        if all.is_empty() {
            let room = Rect::new(b.x, middle(1), b.w, b.h - TOUCH);
            return kit::empty(
                p,
                room,
                Icon::Mark,
                "Nothing is marked",
                "Mark puts one at the cursor, Region names a part",
            );
        }
        let secs = |f: usize| clock(self.doc().secs(f));
        let marks = self.doc().marks.len();
        for (row, f) in all.iter().skip(self.flag_page * rows).take(rows).enumerate() {
            let q = Rect::new(b.x + 2.0, middle(row + 1), b.w - 4.0, TOUCH);
            let go = ed(Ed::Flag(f.i as u16));
            let chosen = if f.i < marks {
                self.sel.is_none() && self.cursor == f.span.start
            } else {
                self.sel.as_ref() == Some(&f.span)
            };
            kit::row(p, s, q, chosen, go);
            hit(s, Rect::new(q.x, q.y, q.w - 2.0 * TOUCH, q.h), go);
            let (mark, hue) =
                if f.i < marks { (Icon::Mark, kit::AUDIO) } else { (Icon::Select, look::hue(f.i - marks)) };
            kit::badge(p, Rect::new(q.x + kit::S2, q.y + 9.0, 30.0, 30.0), mark, hue);
            let (x, room) = (q.x + 48.0, q.w - 48.0 - 2.0 * TOUCH - kit::S1);
            let own = self.flag_name(f.i).unwrap_or_default();
            let name = typed.as_ref().filter(|t| t.0 == f.span).map_or(own, |t| format!("{}|", t.1));
            let ink = if f.name.is_empty() { kit::TEXT2 } else { kit::TEXT };
            p.text_in(x, q.y + 21.0, room, Style { colour: ink, ..kit::BODY }, &name);
            let time = match f.span.len() {
                0 => secs(f.span.start),
                n => format!("{} for {}", secs(f.span.start), secs(n)),
            };
            p.text_in(x, q.y + 37.0, room, kit::SMALL, &time);
            let side = |k: f32| Rect::new(q.x + q.w - k * TOUCH, q.y, TOUCH, TOUCH);
            kit::icon_button(p, s, side(2.0), Icon::Pencil, Look::Quiet, Target::Create(Cr::Rename(Named::Flag(f.i))));
            kit::icon_button(p, s, side(1.0), Icon::Delete, Look::Quiet, ed(Ed::Unflag(f.i as u16)));
        }
    }
}
