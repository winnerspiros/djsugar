//! The Sets section's timeline: the open set laid out in time on two alternating rows, each song as long as it
//! plays, each join as the zone where both sound, with the wished and the planned energy over them. Edges drag to
//! move a song's entry or exit onto a section, a song drags to a new place, two fingers or Ctrl and the wheel zoom.

use djsugar_engine::songmap::SongMap;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::{ACCENT, AMBER, DIM, LABEL, Prep, Prepare, SOFT, TEXT, chip, colour, fade, hit, sets};
use crate::prepare::chem::{self, Join, Style as Way};
use crate::prepare::set::{self, Pick};
use crate::state::{State, Target};
use crate::theme;

/// What a press on the timeline touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ln {
    /// The switch between the list and the timeline.
    Mode,
    Clip(u16),
    /// A song's right edge, its exit; its left edge, its entry.
    Exit(u16),
    Entry(u16),
    /// The zone where a song and the next sound together.
    Zone(u16),
    /// Empty room and the ruler: a drag pans, a tap puts the play head there.
    Ground,
    /// The song suggested after the last.
    Next,
    Zoom(i8),
    Fit,
    PlayHere,
    /// The set built into a ready mix, opened on the mix editor's lanes.
    AsMix,
    /// A held song's menu: its entry by place, then the menu itself closed.
    Menu(u8),
}

/// The narrowest a song's edge grip gets, as a finger needs it.
const GRIP: f32 = 22.0;
/// A song shorter than this many bars is not trimmed further.
const SHORTEST: u32 = 8;
const MENU: [&str; 4] = ["PLAY FROM HERE", "SUGGEST NEXT", "PIN", "REMOVE"];

/// Where one song of the set sits on the timeline, in the set's seconds, and the part of its file it plays.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slot {
    pub start: f64,
    pub end: f64,
    /// The seconds at its end it shares with the next song.
    pub over: f64,
    pub entry_bar: u32,
    pub exit_bar: u32,
    /// The file's second at its entry.
    pub from: f64,
}

/// A drag under way on the timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Exit(usize, f32),
    Entry(usize, f32),
    Move(usize, f32, f32),
    Pan,
}

/// The timeline's own state beside the Sets section's.
#[derive(Debug, Default)]
pub(super) struct Lane {
    pub(super) on: bool,
    /// Points per second, and the set second at the left edge; zero zoom asks for the whole set to fit.
    zoom: f32,
    pan: f64,
    head: f64,
    area: Rect,
    grab: Option<Grab>,
    pinch: Option<(f32, f32)>,
    slots: Vec<Slot>,
    /// The songs' edge grips, laid over the joins once those are drawn.
    edges: Vec<(Rect, Ln)>,
    /// A held song's menu and where it opens.
    pub(super) menu: Option<(usize, (f32, f32))>,
    next: Option<(u64, Vec<(usize, chem::Chem)>)>,
}

fn file_bar(m: &SongMap, second: f64) -> u32 {
    m.bars.partition_point(|b| b.start <= second).saturating_sub(1) as u32
}

fn bar_second(m: &SongMap, bar: u32) -> f64 {
    m.bars.get(bar as usize).map_or(m.duration, |b| b.start)
}

/// The section start nearest a bar, else the nearest eighth bar: entries and exits land on phrases.
pub fn snap(m: &SongMap, bar: f64) -> u32 {
    let near = m
        .sections
        .iter()
        .map(|s| s.bar)
        .chain([m.bars.len() as u32])
        .min_by(|a, b| (f64::from(*a) - bar).abs().total_cmp(&(f64::from(*b) - bar).abs()));
    match near {
        Some(n) if (f64::from(n) - bar).abs() <= 8.0 => n,
        _ => ((bar / 8.0).round() * 8.0).max(0.0) as u32,
    }
}

/// Lays the set out in time: each song from the bar the join before brings it in at to the bar its own join
/// lets go, the next starting where the join after it starts. Unmapped songs play whole with no overlap.
pub fn lay(maps: &[Option<&SongMap>], seconds: &[f64], joins: &[Option<Join>]) -> Vec<Slot> {
    let mut out: Vec<Slot> = Vec::with_capacity(maps.len());
    let mut t = 0.0;
    for (i, m) in maps.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|k| joins.get(k).copied().flatten()).filter(|j| j.style != Way::Decide);
        let after = joins.get(i).copied().flatten().filter(|j| j.style != Way::Decide && i + 1 < maps.len());
        let slot = match m {
            Some(m) if !m.bars.is_empty() => {
                let last = m.bars.len() as u32;
                let entry = before.map_or(0, |j| j.in_bar.min(last.saturating_sub(SHORTEST)));
                let exit = after.map_or(last, |j| (j.out_bar + j.bars).clamp(entry + 1, last));
                let from = bar_second(m, entry);
                let over_from = after.map_or(bar_second(m, exit), |j| bar_second(m, j.out_bar.max(entry)));
                let (end, over) = (t + bar_second(m, exit) - from, bar_second(m, exit) - over_from);
                Slot { start: t, end, over: over.max(0.0), entry_bar: entry, exit_bar: exit, from }
            }
            _ => Slot { start: t, end: t + seconds.get(i).copied().unwrap_or(0.0).max(30.0), ..Slot::default() },
        };
        t = slot.end - slot.over;
        out.push(slot);
    }
    out
}

fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

impl Lane {
    pub(super) fn moving(&self) -> bool {
        self.grab.is_some() || self.pinch.is_some()
    }

    fn total(&self) -> f64 {
        self.slots.last().map_or(0.0, |s| s.end)
    }

    fn x_of(&self, t: f64) -> f32 {
        self.area.x + ((t - self.pan) as f32) * self.zoom
    }

    fn t_of(&self, x: f32) -> f64 {
        self.pan + f64::from((x - self.area.x) / self.zoom.max(1e-3))
    }

    /// Zooms about a point of the screen, keeping the second under it where it is.
    pub(super) fn zoom_at(&mut self, x: f32, by: f32) {
        let at = self.t_of(x);
        let least = (self.area.w / self.total().max(60.0) as f32 * 0.5).max(0.02);
        self.zoom = (self.zoom * by).clamp(least, 40.0);
        self.pan = (at - f64::from((x - self.area.x) / self.zoom)).max(0.0);
    }

    pub(super) fn pinch(&mut self, x: f32, gap: Option<f32>, by: f32) {
        match gap {
            Some(g) => {
                self.grab = None;
                let (g0, z0) = *self.pinch.get_or_insert((g, self.zoom));
                let by = z0 * g / g0.max(1.0) / self.zoom.max(1e-3);
                self.zoom_at(x, by);
            }
            None => self.zoom_at(x, 1.0 + by),
        }
    }

    /// The wheel: Ctrl zooms, otherwise it pans along the set.
    pub(super) fn wheel(&mut self, x: f32, dy: f32, ctrl: bool) {
        if ctrl {
            self.zoom_at(x, (1.0 + dy * 0.002).clamp(0.5, 2.0));
        } else {
            self.pan = (self.pan - f64::from(dy / self.zoom.max(1e-3))).clamp(0.0, self.total());
        }
    }
}

impl Prepare {
    fn lane_maps(&self) -> Vec<Option<std::sync::Arc<SongMap>>> {
        let at = &self.worked.at;
        at.iter().map(|k| k.and_then(|k| self.pool.get(k)).and_then(|p| p.map.clone())).collect()
    }

    fn lane_pick(&self, i: usize) -> Option<&Pick> {
        self.worked.at.get(i).copied().flatten().and_then(|k| self.pool.get(k))
    }

    /// The set's songs and joins laid out again, and the play head kept inside.
    fn lane_lay(&mut self) {
        let maps = self.lane_maps();
        let refs: Vec<Option<&SongMap>> = maps.iter().map(|m| m.as_deref()).collect();
        let seconds: Vec<f64> = (0..refs.len()).map(|i| self.lane_pick(i).map_or(0.0, |p| p.seconds)).collect();
        let joins: Vec<Option<Join>> = self.worked.joins.iter().map(|c| c.as_ref().map(|c| c.join)).collect();
        self.desk.lane.slots = lay(&refs, &seconds, &joins);
        let total = self.desk.lane.total();
        self.desk.lane.head = self.desk.lane.head.min(total);
    }

    pub(super) fn lane_press(&mut self, s: &mut State, l: Ln) {
        let tap = self.mix.tap.0;
        let lane = &mut self.desk.lane;
        let menu = lane.menu.take();
        match l {
            Ln::Mode => {
                lane.on = !lane.on;
                lane.zoom = 0.0;
            }
            Ln::Clip(i) => self.press(s, Prep::Item(usize::from(i))),
            Ln::Zone(i) => self.press(s, Prep::Join(usize::from(i))),
            Ln::Exit(i) => lane.grab = Some(Grab::Exit(usize::from(i), tap)),
            Ln::Entry(i) => lane.grab = Some(Grab::Entry(usize::from(i), tap)),
            Ln::Ground => lane.head = lane.t_of(tap).clamp(0.0, lane.total()),
            Ln::Next => {
                let len = self.set().map_or(0, |x| x.songs.len());
                if let Some((_, n)) = &self.desk.lane.next
                    && let Some((k, _)) = n.first()
                {
                    let song = self.pool[*k].song.clone();
                    self.add(song, Some(len));
                }
            }
            Ln::Zoom(d) => {
                let mid = lane.area.x + lane.area.w * 0.5;
                lane.zoom_at(mid, if d > 0 { 1.5 } else { 1.0 / 1.5 });
            }
            Ln::Fit => lane.zoom = 0.0,
            Ln::PlayHere => {
                let from = lane.slots.iter().rposition(|x| x.start <= lane.head).unwrap_or(0);
                self.play_from(s, from);
            }
            Ln::AsMix => {
                self.press(s, Prep::Section(super::MIX));
                self.press(s, Prep::Mix(super::Mx::FromSet));
            }
            Ln::Menu(k) => {
                if let Some((i, _)) = menu {
                    match k {
                        0 => self.play_from(s, i),
                        1 => self.open_gap(i + 1),
                        2 => self.press(s, Prep::Pin(i)),
                        _ => self.press(s, Prep::Remove(i)),
                    }
                }
            }
        }
    }

    pub(super) fn lane_hold(&mut self, l: Ln, at: (f32, f32)) {
        if let Ln::Clip(i) = l {
            self.desk.lane.grab = None;
            self.desk.lane.menu = Some((usize::from(i), at));
        }
    }

    pub(super) fn lane_drag(&mut self, l: Ln, x: f32, delta: (f32, f32)) {
        let lane = &mut self.desk.lane;
        if lane.pinch.is_some() {
            return;
        }
        lane.grab = match (l, lane.grab) {
            (Ln::Exit(i), _) => Some(Grab::Exit(usize::from(i), x)),
            (Ln::Entry(i), _) => Some(Grab::Entry(usize::from(i), x)),
            (Ln::Clip(i), Some(Grab::Move(_, x0, _))) => Some(Grab::Move(usize::from(i), x0, x)),
            (Ln::Clip(i), _) if delta.0.abs() > delta.1.abs() => Some(Grab::Move(usize::from(i), x - delta.0, x)),
            (Ln::Ground | Ln::Zone(_), _) => {
                lane.pan = (lane.pan - f64::from(delta.0 / lane.zoom.max(1e-3))).clamp(0.0, lane.total());
                Some(Grab::Pan)
            }
            (_, g) => g,
        };
    }

    /// A finger lifted from the timeline: a trim or a move becomes one step to undo. True when one was under way.
    pub(super) fn lane_release(&mut self) -> bool {
        let lane = &mut self.desk.lane;
        lane.pinch = None;
        let Some(g) = lane.grab.take() else { return false };
        match g {
            Grab::Exit(i, x) => self.lane_trim(i, x, true),
            Grab::Entry(i, x) => self.lane_trim(i, x, false),
            Grab::Move(from, x0, x) if (x - x0).abs() > 12.0 => {
                let lane = &self.desk.lane;
                let t = lane.t_of(x);
                let to = (lane.slots.iter().enumerate())
                    .filter(|&(k, sl)| k != from && (sl.start + sl.end) * 0.5 < t)
                    .count();
                if to != from {
                    self.sets.move_song(self.open, from, to);
                    self.item = Some(to);
                    self.touched();
                }
            }
            _ => {}
        }
        true
    }

    /// The bar a drag on song `i`'s edge lands on, snapped to its sections.
    fn lane_snap(&self, i: usize, x: f32) -> Option<(u32, &SongMap)> {
        let sl = self.desk.lane.slots.get(i)?;
        let m = self.lane_pick(i)?.map.as_deref()?;
        let second = sl.from + (self.desk.lane.t_of(x) - sl.start);
        let bar = f64::from(file_bar(m, second.clamp(0.0, m.duration)));
        Some((snap(m, bar), m))
    }

    fn lane_trim(&mut self, i: usize, x: f32, exit: bool) {
        let Some((bar, m)) = self.lane_snap(i, x) else { return };
        let last = m.bars.len() as u32;
        let Some(sl) = self.desk.lane.slots.get(i).copied() else { return };
        let k = if exit { i } else { i.wrapping_sub(1) };
        let Some(c) = self.worked.joins.get(k).cloned().flatten() else { return };
        let mut j = c.join;
        if j.style == Way::Decide {
            j.style = Way::Blend;
            j.bars = j.bars.max(16);
        }
        if exit {
            let bar = bar.clamp(sl.entry_bar + SHORTEST, last);
            j.out_bar = bar.saturating_sub(j.bars).max(sl.entry_bar);
        } else {
            j.in_bar = bar.min(sl.exit_bar.saturating_sub(SHORTEST));
        }
        if j != c.join {
            self.sets.plan(self.open, k, j);
            self.touched();
        }
    }

    /// The timeline in `r`: tools, ruler, energy, the two rows of songs and the joins between, and its foot.
    pub(super) fn lane_paint(&mut self, p: &mut Painter, s: &mut State, st: &set::Set, r: Rect, bh: f32) {
        self.lane_lay();
        self.lane_tools(p, s, Rect::new(r.x + 10.0, r.y, r.w - 20.0, bh));
        let top = bh + 8.0;
        let ruler_h = 22.0;
        let energy_h = (r.h * 0.16).clamp(34.0, 70.0);
        let area = Rect::new(r.x + 10.0, r.y + top, r.w - 20.0, r.h - top - 8.0);
        self.areas[1] = area;
        let lane = &mut self.desk.lane;
        lane.area = area;
        let total = lane.total().max(1.0);
        if lane.zoom <= 0.0 {
            lane.zoom = (area.w * 0.84).max(40.0) / total as f32;
            lane.pan = 0.0;
        }
        p.rect(area.x, area.y, area.w, area.h, 12.0, fade(theme::WELL, 0xd8));
        hit(s, area, Target::Prepare(Prep::Lane(Ln::Ground)));
        self.lane_ruler(p, Rect::new(area.x, area.y, area.w, ruler_h));
        let rows_y = area.y + ruler_h + energy_h + 6.0;
        let between = 30.0;
        let row_h = ((area.y + area.h - rows_y - between - 8.0) * 0.5).clamp(34.0, 320.0);
        let rows =
            [Rect::new(area.x, rows_y, area.w, row_h), Rect::new(area.x, rows_y + row_h + between, area.w, row_h)];
        for (k, row) in rows.iter().enumerate() {
            p.rect(row.x, row.y, row.w, row.h, 8.0, fade(rgb(0xffffff), 0x05 + k as u32 * 3));
        }
        let energy = Rect::new(area.x, area.y + ruler_h + 4.0, area.w, energy_h - 4.0);
        self.lane_energy(p, st, energy);
        for i in 0..st.songs.len() {
            self.lane_clip(p, s, st, i, rows[i % 2]);
        }
        for i in 0..st.songs.len().saturating_sub(1) {
            self.lane_zone(p, s, i, Rect::new(area.x, rows[0].y, area.w, rows[1].y + row_h - rows[0].y), between);
        }
        self.lane_edges(p, s);
        self.lane_next(p, s, st, rows[st.songs.len() % 2]);
        self.lane_grabbed(p, st, Rect::new(area.x, energy.y, area.w, rows[1].y + row_h - energy.y));
        let lane = &self.desk.lane;
        let hx = lane.x_of(lane.head);
        if hx >= area.x && hx <= area.x + area.w {
            p.rect(hx - 1.0, area.y + 2.0, 2.0, area.h - 4.0, 1.0, fade(TEXT, 0xb0));
            p.tri([(hx - 6.0, area.y + 2.0), (hx + 6.0, area.y + 2.0), (hx, area.y + 10.0)], 1.0, TEXT);
        }
        let lane = &self.desk.lane;
        let words = format!("{} songs  {}  head {}", st.songs.len(), clock(lane.total()), clock(lane.head));
        let w = p.text_width(LABEL, &words);
        p.text(area.x + area.w - w - 8.0, energy.y + 10.0, LABEL, &words);
    }

    fn lane_ruler(&self, p: &mut Painter, r: Rect) {
        let lane = &self.desk.lane;
        let step = [10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0]
            .into_iter()
            .find(|s| s * f64::from(lane.zoom) >= 64.0)
            .unwrap_or(1800.0);
        let mut t = (lane.pan / step).floor() * step;
        while lane.x_of(t) < r.x + r.w {
            let x = lane.x_of(t);
            if x >= r.x {
                p.rect(x, r.y + 13.0, 1.0, r.h - 13.0, 0.0, fade(DIM, 0x90));
                p.text(x + 3.0, r.y + 12.0, LABEL, &clock(t));
            }
            let half = lane.x_of(t + step * 0.5);
            if half >= r.x && half < r.x + r.w {
                p.rect(half, r.y + 17.0, 1.0, r.h - 17.0, 0.0, fade(DIM, 0x50));
            }
            t += step;
        }
        p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
    }

    /// The wished energy as a soft band, the planned one as a line along the songs' bars.
    fn lane_energy(&self, p: &mut Painter, st: &set::Set, r: Rect) {
        let lane = &self.desk.lane;
        let total = lane.total().max(1.0);
        let y = |v: f32| r.y + r.h - v.clamp(0.0, 1.0) * (r.h - 4.0);
        let n = 48;
        let mut last = None;
        for k in 0..=n {
            let t = total * f64::from(k) / f64::from(n);
            let pt = (lane.x_of(t), y(st.shape.at(t as f32 / total as f32)));
            if let Some(a) = last
                && pt.0 >= r.x
                && pt.0 <= r.x + r.w
            {
                p.line(a, pt, 6.0, fade(ACCENT, 0x22));
                p.line(a, pt, 1.5, fade(ACCENT, 0x70));
            }
            last = Some(pt);
        }
        let maps = self.lane_maps();
        for (sl, m) in lane.slots.iter().zip(&maps) {
            let Some(m) = m else { continue };
            let lift = f32::from(m.energy) / 100.0;
            let mut prev = None;
            for b in m.bars.iter().skip(sl.entry_bar as usize).take((sl.exit_bar - sl.entry_bar) as usize) {
                let x = lane.x_of(sl.start + b.start - sl.from);
                let pt = (x, y(lift * (0.55 + 0.45 * f32::from(b.energy) / 10.0)));
                if let Some(a) = prev
                    && x >= r.x
                    && x <= r.x + r.w
                {
                    p.line(a, pt, 1.5, fade(AMBER, 0xc0));
                }
                prev = Some(pt);
            }
        }
        p.text(r.x + 6.0, r.y + 10.0, Style { colour: fade(ACCENT, 0xc0), ..LABEL }, "WISHED");
        p.text(r.x + 56.0, r.y + 10.0, Style { colour: AMBER, ..LABEL }, "PLANNED ENERGY");
    }

    fn lane_clip(&mut self, p: &mut Painter, s: &mut State, st: &set::Set, i: usize, row: Rect) {
        let lane = &self.desk.lane;
        let Some(sl) = lane.slots.get(i).copied() else { return };
        let (mut x0, mut x1) = (lane.x_of(sl.start), lane.x_of(sl.end));
        if let Some(Grab::Move(f, a, b)) = lane.grab
            && f == i
        {
            (x0, x1) = (x0 + b - a, x1 + b - a);
        }
        let (left, right) = (row.x, row.x + row.w);
        if x1 < left || x0 > right {
            return;
        }
        let c = Rect::new(x0.max(left), row.y + 2.0, x1.min(right) - x0.max(left), row.h - 4.0);
        let on = self.item == Some(i);
        let lifted = matches!(lane.grab, Some(Grab::Move(f, ..)) if f == i);
        if on || lifted {
            p.glow(c.x, c.y, c.w, c.h, 8.0, 10.0, fade(ACCENT, 0x48));
        }
        p.rect(c.x, c.y, c.w, c.h, 8.0, if on { fade(ACCENT, 0x30) } else { theme::RAISED });
        let pick = self.lane_pick(i).cloned();
        if let Some(m) = pick.as_ref().and_then(|k| k.map.as_deref()) {
            let n = (sl.exit_bar - sl.entry_bar).max(1) as usize;
            let bw = (x1 - x0) / n as f32;
            let stride = (2.0 / bw.max(0.01)).ceil().max(1.0) as usize;
            let wave = Rect::new(c.x, c.y + 18.0, c.w, c.h - 22.0);
            for b in (sl.entry_bar as usize..sl.exit_bar as usize).step_by(stride) {
                let Some(bar) = m.bars.get(b) else { break };
                let bx = x0 + (b - sl.entry_bar as usize) as f32 * bw;
                if bx + bw * stride as f32 <= wave.x || bx >= wave.x + wave.w {
                    continue;
                }
                let kind = m.sections.iter().find(|s| s.bar as usize <= b && b < (s.bar + s.bars) as usize);
                let ink = kind.map_or(DIM, |s| colour(s.kind));
                let hgt = (f32::from(bar.level) / 100.0).clamp(0.08, 1.0) * wave.h;
                let w = (bw * stride as f32 - 1.0).max(1.0);
                p.rect(bx.max(wave.x), wave.y + (wave.h - hgt) * 0.5, w, hgt, 0.0, fade(ink, 0xb0));
            }
        }
        let song = &st.songs[i];
        let tx = c.x + 8.0;
        let words = format!("{}  {}", i + 1, song.title);
        p.text_in(tx, c.y + 13.0, (c.w - 16.0).max(0.0), Style { colour: TEXT, ..LABEL }, &words);
        let mins = clock(sl.end - sl.start);
        if c.w > 160.0 {
            let w = p.text_width(LABEL, &mins);
            p.text(c.x + c.w - w - 8.0, c.y + 13.0, LABEL, &mins);
        }
        if song.pinned {
            p.rect(c.x + 3.0, c.y + 3.0, 3.0, c.h - 6.0, 1.5, AMBER);
        }
        hit(s, c, Target::Prepare(Prep::Lane(Ln::Clip(i as u16))));
        let grip = GRIP.min(c.w * 0.3);
        if i > 0 && x0 >= left {
            self.desk.lane.edges.push((Rect::new(x0, c.y, grip, c.h), Ln::Entry(i as u16)));
        }
        if i + 1 < st.songs.len() && x1 <= right {
            self.desk.lane.edges.push((Rect::new(x1 - grip, c.y, grip, c.h), Ln::Exit(i as u16)));
        }
    }

    fn lane_edges(&mut self, p: &mut Painter, s: &mut State) {
        for (r, l) in std::mem::take(&mut self.desk.lane.edges) {
            let x = if matches!(l, Ln::Exit(_)) { r.x + r.w - 4.0 } else { r.x + 2.0 };
            let lit = if s.pressed(Target::Prepare(Prep::Lane(l))) { 0xff } else { 0x70 };
            p.rect(x, r.y + r.h * 0.3, 2.0, r.h * 0.4, 1.0, fade(TEXT, lit));
            hit(s, r, Target::Prepare(Prep::Lane(l)));
        }
    }

    /// The join after song `i`: the shared seconds lit in the chemistry's colour, how it is done, and two fades.
    fn lane_zone(&mut self, p: &mut Painter, s: &mut State, i: usize, r: Rect, between: f32) {
        let lane = &self.desk.lane;
        let Some(sl) = lane.slots.get(i).copied() else { return };
        let c = self.worked.joins.get(i).cloned().flatten();
        let ink = c.as_ref().map_or(DIM, |c| chem::colour(c.score));
        let (x0, x1) = (lane.x_of(sl.end - sl.over), lane.x_of(sl.end));
        let (x0, x1) = if x1 - x0 < 6.0 { (x1 - 3.0, x1 + 3.0) } else { (x0, x1) };
        if x1 < r.x || x0 > r.x + r.w {
            return;
        }
        let z = Rect::new(x0.max(r.x), r.y, x1.min(r.x + r.w) - x0.max(r.x), r.h);
        p.rect(z.x, z.y, z.w, z.h, 6.0, fade(ink, 0x26));
        p.outlined(z.x, z.y, z.w, z.h, 6.0, 0, 1.0, fade(ink, 0x90));
        if z.w > 24.0 {
            let (top, bot) = (z.y + 6.0, z.y + z.h - 6.0);
            p.line((x0, top), (x1, bot), 1.5, fade(TEXT, 0x60));
            p.line((x0, bot), (x1, top), 1.5, fade(ink, 0xc0));
        }
        let label = c.as_ref().map_or_else(
            || "JOIN".to_string(),
            |c| match c.join.style {
                Way::Cut | Way::Decide => c.join.style.name().to_uppercase(),
                w => format!("{} {}", w.name().to_uppercase(), c.join.bars),
            },
        );
        let w = (p.text_width(LABEL, &label) + 18.0).max(44.0);
        let mid = (z.x + z.w * 0.5).clamp(r.x + w * 0.5, r.x + r.w - w * 0.5);
        let chip_r = Rect::new(mid - w * 0.5, r.y + r.h * 0.5 - between * 0.5 + 2.0, w, between - 4.0);
        let on = self.join == Some(i) && self.sheet;
        p.glass(
            chip_r.x,
            chip_r.y,
            chip_r.w,
            chip_r.h,
            chip_r.h * 0.5,
            fade(ink, if on { 0x70 } else { 0x38 }),
            0,
            1.0,
        );
        theme::centred(p, chip_r, Style { colour: TEXT, ..LABEL }, &label);
        hit(
            s,
            Rect::new(z.x.min(chip_r.x), z.y, z.w.max(chip_r.w), z.h),
            Target::Prepare(Prep::Lane(Ln::Zone(i as u16))),
        );
        if let Some(c) = &c
            && z.w > chip_r.w + 40.0
        {
            let (word, _) = sets::fits(c.score);
            p.text(chip_r.x + chip_r.w + 6.0, chip_r.y + chip_r.h * 0.5 + 4.0, Style { colour: ink, ..LABEL }, word);
        }
    }

    /// After the last song, the one that fits best next, waiting to be tapped in.
    fn lane_next(&mut self, p: &mut Painter, s: &mut State, st: &set::Set, row: Rect) {
        let len = st.songs.len();
        if self.desk.lane.next.as_ref().is_none_or(|(rev, _)| *rev != self.rev) {
            self.desk.lane.next = Some((self.rev, set::suggest(st, len, &self.pool, 1)));
        }
        let lane = &self.desk.lane;
        let Some((k, c)) = lane.next.as_ref().and_then(|(_, n)| n.first()).cloned() else { return };
        let end = lane.slots.last().map_or(0.0, |x| x.end);
        let x0 = lane.x_of(end) + 8.0;
        if x0 > row.x + row.w - 60.0 {
            return;
        }
        let w = (row.x + row.w - x0).min(240.0);
        let g = Rect::new(x0, row.y + 2.0, w, row.h - 4.0);
        p.outlined(g.x, g.y, g.w, g.h, 8.0, fade(ACCENT, 0x10), 1.0, fade(ACCENT, 0x80));
        p.text(g.x + 10.0, g.y + 15.0, Style { colour: ACCENT, ..LABEL }, "NEXT  +");
        let title = self.pool.get(k).map_or(String::new(), |x| x.song.title.clone());
        p.text_in(g.x + 10.0, g.y + 31.0, g.w - 20.0, Style { colour: TEXT, ..SOFT }, &title);
        if g.h > 46.0 {
            let (word, ink) = sets::fits(c.score);
            p.text_in(g.x + 10.0, g.y + 46.0, g.w - 20.0, Style { colour: ink, ..LABEL }, word);
        }
        hit(s, g, Target::Prepare(Prep::Lane(Ln::Next)));
    }

    /// A trim under way: the line it snaps to, and the bar and section there.
    fn lane_grabbed(&self, p: &mut Painter, st: &set::Set, r: Rect) {
        let (i, x) = match self.desk.lane.grab {
            Some(Grab::Exit(i, x) | Grab::Entry(i, x)) => (i, x),
            _ => return,
        };
        let Some((bar, m)) = self.lane_snap(i, x) else { return };
        let Some(sl) = self.desk.lane.slots.get(i) else { return };
        let sx = self.desk.lane.x_of(sl.start + bar_second(m, bar) - sl.from);
        p.layer();
        p.rect(sx - 1.0, r.y, 2.0, r.h, 1.0, ACCENT);
        let kind = m.sections.iter().find(|s| s.bar == bar).map_or("phrase", |s| s.kind.name());
        let words = format!("{}  bar {}  {}", st.songs[i].title, bar + 1, kind);
        let w = (p.text_width(LABEL, &words) + 20.0).min(r.w);
        let bx = (sx - w * 0.5).clamp(r.x, r.x + r.w - w);
        p.glass(bx, r.y, w, 24.0, 12.0, fade(ACCENT, 0x60), 0, 1.0);
        theme::centred(p, Rect::new(bx, r.y, w, 24.0), Style { colour: TEXT, ..LABEL }, &words);
    }

    /// One row of tools, the most wanted first: what does not fit is left for the list.
    fn lane_tools(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let items: [(&str, bool, Prep); 13] = [
            ("TIMELINE", true, Prep::Lane(Ln::Mode)),
            ("UNDO", false, Prep::Undo),
            ("REDO", false, Prep::Redo),
            ("FIT", false, Prep::Lane(Ln::Fit)),
            ("PLAY FROM HERE", false, Prep::Lane(Ln::PlayHere)),
            ("EDIT AS MIX", false, Prep::Lane(Ln::AsMix)),
            ("PLAN JOINS", false, Prep::PlanAll),
            ("AUTO ORDER", false, Prep::Order),
            ("FILL", false, Prep::Fill),
            ("-", false, Prep::Lane(Ln::Zoom(-1))),
            ("+", false, Prep::Lane(Ln::Zoom(1))),
            ("CURVE", self.desk.curving, Prep::Curve),
            ("CHECK", false, Prep::Check),
        ];
        let mut x = r.x;
        for (label, on, t) in items {
            let w = (p.text_width(super::CHIP, label) + 22.0).max(r.h);
            if x + w > r.x + r.w {
                break;
            }
            chip(p, s, Rect::new(x, r.y, w, r.h), label, on, t);
            x += w + 6.0;
        }
    }

    /// A held song's menu, drawn over everything in `r`.
    pub(super) fn lane_menu(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((i, (x, y))) = self.desk.lane.menu else { return };
        let pinned = self.set().and_then(|x| x.songs.get(i)).is_some_and(|x| x.pinned);
        let row = if self.desk.touch { 44.0 } else { 34.0 };
        let (w, h) = (theme::MENU_W, row * MENU.len() as f32 + 8.0);
        let (mx, my) = (x.clamp(r.x, r.x + r.w - w), y.clamp(r.y, r.y + r.h - h));
        p.layer();
        p.glass(mx, my, w, h, 12.0, fade(theme::MENU, 0xf0), 0, 1.0);
        p.outlined(mx, my, w, h, 12.0, 0, 1.0, theme::MENU_BORDER);
        for (k, label) in MENU.iter().enumerate() {
            let it = Rect::new(mx + 4.0, my + 4.0 + k as f32 * row, w - 8.0, row);
            let t = Target::Prepare(Prep::Lane(Ln::Menu(k as u8)));
            if s.pressed(t) {
                p.rect(it.x, it.y, it.w, it.h, 8.0, theme::MENU_HOVER);
            }
            let words = if k == 2 && pinned { "UNPIN" } else { label };
            p.text(it.x + 12.0, it.y + row * 0.5 + 4.0, Style { colour: TEXT, ..super::CHIP }, words);
            hit(s, it, t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::SETS;
    use super::super::tests::{frame, spot, state, tap};
    use super::*;
    use crate::state::{Key, Mods};

    const DESK: (f32, f32) = (1920.0, 1080.0);
    const SIDE: (f32, f32) = (2316.0 / 2.6, 1080.0 / 2.6);

    fn timeline(n: usize, size: (f32, f32)) -> (State, Painter) {
        let (mut s, mut p) = state(30, size.0, size.1);
        s.prepare_press(Prep::Section(SETS));
        s.prepare_press(Prep::NewSet);
        for k in 0..n {
            s.prepare_press(Prep::Gap(k));
            s.prepare_press(Prep::Offer(0));
        }
        s.prepare_press(Prep::CloseSheet);
        s.prepare_press(Prep::PlanAll);
        frame(&mut s, &mut p, size.0, size.1);
        tap(&mut s, &mut p, Prep::Lane(Ln::Mode), size);
        frame(&mut s, &mut p, size.0, size.1);
        (s, p)
    }

    fn shown(s: &State, l: Ln) -> bool {
        s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Lane(l)))
    }

    #[test]
    fn each_song_starts_where_the_join_before_it_starts() {
        let (a, b) = (super::super::made_map(0), super::super::made_map(1));
        let j = Join { out_bar: 48, in_bar: 8, bars: 16, style: Way::Blend };
        let slots = lay(&[Some(&a), Some(&b)], &[0.0, 0.0], &[Some(j), None]);
        assert_eq!((slots[0].entry_bar, slots[0].exit_bar), (0, 64));
        assert_eq!(slots[1].entry_bar, 8);
        let shared = bar_second(&a, 64) - bar_second(&a, 48);
        assert!((slots[0].over - shared).abs() < 1e-6);
        assert!((slots[1].start - (slots[0].end - shared)).abs() < 1e-6, "{slots:?}");
        assert_eq!(slots[1].exit_bar, b.bars.len() as u32, "the last song plays to its end");
    }

    #[test]
    fn a_song_without_a_map_plays_whole_with_no_overlap() {
        let slots = lay(&[None, None], &[200.0, 180.0], &[None, None]);
        assert_eq!((slots[1].start, slots[1].end, slots[0].over), (200.0, 380.0, 0.0));
    }

    #[test]
    fn an_edge_snaps_to_the_nearest_section_start() {
        let m = super::super::made_map(0);
        let first = m.sections[1].bar;
        assert_eq!(snap(&m, f64::from(first) + 2.4), first);
        assert_eq!(snap(&m, f64::from(first) - 1.6), first);
    }

    #[test]
    fn the_timeline_shows_every_song_every_join_and_what_comes_next() {
        let (mut s, mut p) = timeline(4, DESK);
        assert!(s.prepare.desk.lane.on);
        for i in 0..4 {
            assert!(shown(&s, Ln::Clip(i)), "song {i} drawn");
        }
        for i in 0..3 {
            assert!(shown(&s, Ln::Zone(i)), "join {i} drawn");
        }
        assert!(shown(&s, Ln::Next), "the next song is offered");
        tap(&mut s, &mut p, Prep::Lane(Ln::Next), DESK);
        assert_eq!(s.prepare.set().unwrap().songs.len(), 5, "the offer is put at the end");
        tap(&mut s, &mut p, Prep::Lane(Ln::Mode), DESK);
        assert!(!s.prepare.desk.lane.on && s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Handle(0))));
    }

    #[test]
    fn a_tapped_join_opens_its_plan_and_a_tapped_song_its_card() {
        let (mut s, mut p) = timeline(3, DESK);
        tap(&mut s, &mut p, Prep::Lane(Ln::Zone(1)), DESK);
        assert_eq!((s.prepare.join, s.prepare.desk.front), (Some(1), Some(sets::Front::Join)));
        s.prepare_press(Prep::CloseSheet);
        assert!(s.prepare.desk.lane.on, "closing the plan keeps the timeline");
        tap(&mut s, &mut p, Prep::Lane(Ln::Clip(2)), DESK);
        assert_eq!(s.prepare.item, Some(2));
    }

    #[test]
    fn an_exit_dragged_lands_on_a_section_and_is_one_step_to_undo() {
        let (mut s, mut p) = timeline(3, DESK);
        let before = s.prepare.worked.joins[0].clone().unwrap().join;
        let (x, y) = spot(&s, Prep::Lane(Ln::Exit(0)));
        s.pointer_down(5, x, y);
        for k in 1..=8 {
            s.pointer_move(5, x - k as f32 * 20.0, y);
            frame(&mut s, &mut p, DESK.0, DESK.1);
        }
        s.pointer_up(5, y);
        frame(&mut s, &mut p, DESK.0, DESK.1);
        let after = s.prepare.set().unwrap().songs[0].join.unwrap();
        assert!(after.out_bar < before.out_bar, "{before:?} {after:?}");
        let m = s.prepare.lane_pick(0).unwrap().map.clone().unwrap();
        let exit = after.out_bar + after.bars;
        assert!(m.sections.iter().any(|x| x.bar == exit) || exit % 8 == 0, "exit {exit} sits on a phrase");
        s.prepare_press(Prep::Undo);
        frame(&mut s, &mut p, DESK.0, DESK.1);
        assert_eq!(s.prepare.worked.joins[0].clone().unwrap().join, before);
    }

    #[test]
    fn a_song_dragged_past_the_next_takes_its_place() {
        let (mut s, mut p) = timeline(3, DESK);
        let start: Vec<String> = s.prepare.set().unwrap().songs.iter().map(|x| x.title.clone()).collect();
        let (x, y) = spot(&s, Prep::Lane(Ln::Clip(0)));
        let sl = s.prepare.desk.lane.slots[1];
        let to = s.prepare.desk.lane.x_of(sl.end) + 4.0;
        s.pointer_down(6, x, y);
        for k in 1..=10 {
            s.pointer_move(6, x + (to - x) * k as f32 / 10.0, y);
            frame(&mut s, &mut p, DESK.0, DESK.1);
        }
        s.pointer_up(6, y);
        frame(&mut s, &mut p, DESK.0, DESK.1);
        let now: Vec<String> = s.prepare.set().unwrap().songs.iter().map(|x| x.title.clone()).collect();
        assert_eq!(now, vec![start[1].clone(), start[0].clone(), start[2].clone()]);
    }

    #[test]
    fn a_held_song_opens_its_menu_and_escape_closes_only_the_menu() {
        let (mut s, mut p) = timeline(3, SIDE);
        s.prepare_hold(Prep::Lane(Ln::Clip(1)), (300.0, 200.0));
        frame(&mut s, &mut p, SIDE.0, SIDE.1);
        assert!(shown(&s, Ln::Menu(3)), "the menu is drawn");
        assert!(s.dismiss());
        assert!(s.prepare.desk.lane.menu.is_none() && s.prepare.desk.lane.on, "the timeline stays");
        s.prepare_hold(Prep::Lane(Ln::Clip(1)), (300.0, 200.0));
        frame(&mut s, &mut p, SIDE.0, SIDE.1);
        tap(&mut s, &mut p, Prep::Lane(Ln::Menu(2)), SIDE);
        assert!(s.prepare.set().unwrap().songs[1].pinned, "PIN pins the held song");
    }

    #[test]
    fn ctrl_and_the_wheel_or_two_fingers_zoom_and_fit_shows_the_whole_set() {
        let (mut s, mut p) = timeline(4, DESK);
        let fit = s.prepare.desk.lane.zoom;
        let a = s.prepare.desk.lane.area;
        s.wheel_mods = Mods { ctrl: true, ..Mods::default() };
        assert!(s.prepare_wheel(a.x + a.w * 0.5, a.y + a.h * 0.5, 200.0));
        assert!(s.prepare.desk.lane.zoom > fit * 1.2);
        s.prepare_pinch(a.x + 100.0, Some(100.0), 0.0);
        s.prepare_pinch(a.x + 100.0, Some(50.0), 0.0);
        assert!(s.prepare.desk.lane.zoom < fit * 1.2);
        tap(&mut s, &mut p, Prep::Lane(Ln::Fit), DESK);
        assert!((s.prepare.desk.lane.zoom - fit).abs() < 1e-3);
        s.key(Key::Char('t'), Mods::default());
        assert!(!s.prepare.desk.lane.on, "T switches back to the list");
    }

    #[test]
    #[ignore = "writes pictures for a person to look at"]
    fn pictures_of_the_timeline() {
        std::fs::create_dir_all("/tmp/prep").unwrap();
        for (name, w, h, scale) in [("side", 2316.0, 1080.0, 2.6), ("desk", 1920.0, 1080.0, 1.0)] {
            let size = (w / scale, h / scale);
            let (mut s, mut p) = timeline(7, size);
            s.prepare_press(Prep::Lane(Ln::Clip(2)));
            frame(&mut s, &mut p, size.0, size.1);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-timeline"));
            s.prepare_press(Prep::Lane(Ln::Zone(2)));
            frame(&mut s, &mut p, size.0, size.1);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-timeline-join"));
            s.prepare_press(Prep::CloseSheet);
            s.prepare_hold(Prep::Lane(Ln::Clip(3)), (size.0 * 0.5, size.1 * 0.5));
            frame(&mut s, &mut p, size.0, size.1);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-timeline-menu"));
        }
    }
}
