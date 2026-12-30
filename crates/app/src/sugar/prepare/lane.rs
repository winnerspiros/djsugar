//! The Sets section's timeline: the open set laid out in time on two alternating rows, each song as long as it
//! plays, each join as the zone where both sound, with the wished and the planned energy over them. Edges drag to
//! move a song's entry or exit onto a section, a song drags to a new place, two fingers or Ctrl and the wheel zoom.

use std::collections::HashMap;
use std::sync::Arc;

use djsugar_engine::OverviewSlice;
use djsugar_engine::songmap::SongMap;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::{ACCENT, AMBER, DIM, LABEL, Prep, Prepare, SOFT, TEXT, chip, colour, fade, hit, sets};
use crate::prepare::chem::{self, Join, Style as Way};
use crate::prepare::set::{self, Pick};
use crate::state::{Key, Mods, State, Target};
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

/// A song's overview as the analysis cache keeps it.
type Heard = Arc<[OverviewSlice]>;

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
    /// Each song's overview from the analysis cache by path, with the set's revision it was looked for at.
    waves: HashMap<String, (u64, Option<Heard>)>,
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

/// The bass, mids and highs of a waveform column, mixed by their shares of its power.
const LOW: u32 = ACCENT;
const MID: u32 = AMBER;
const HIGH: u32 = rgb(0x8fd8ff);
/// The width of one waveform column, in points.
const COLUMN: f32 = 2.0;

/// `a` turned towards `b` by `k`, channel by channel.
fn tween(a: u32, b: u32, k: f32) -> u32 {
    let k = k.clamp(0.0, 1.0);
    let ch = |c: u32, s: u32| ((c >> s) & 0xff) as f32;
    (0..4).fold(0, |out, n| out | ((ch(a, n * 8) + (ch(b, n * 8) - ch(a, n * 8)) * k).round() as u32) << (n * 8))
}

/// Peak, body, mids' and highs' shares at a second of a song, 0 to 1: from its overview when the analysis
/// kept one, else eased between the levels of its map's bars.
fn sound_at(m: &SongMap, ov: Option<&[OverviewSlice]>, t: f64) -> [f32; 4] {
    if let Some(o) = ov.filter(|o| !o.is_empty() && m.duration > 0.0) {
        let at = ((t / m.duration) * o.len() as f64 - 0.5).clamp(0.0, o.len() as f64 - 1.0);
        let (k, f) = (at as usize, at.fract() as f32);
        let (x, y) = (o[k], o[(k + 1).min(o.len() - 1)]);
        return [0, 1, 2, 3].map(|n| (f32::from(x[n]) + (f32::from(y[n]) - f32::from(x[n])) * f) / 255.0);
    }
    let k = m.bars.partition_point(|b| b.start <= t).saturating_sub(1);
    let (Some(a), b) = (m.bars.get(k), m.bars.get(k + 1)) else { return [0.0; 4] };
    let b = b.unwrap_or(a);
    let span = (b.start - a.start).max(1e-3);
    let f = (((t - a.start) / span) as f32).clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * f) / 100.0;
    let level = mix(a.level, b.level);
    let bands = [0, 1, 2].map(|n| mix(a.bands[n], b.bands[n]).powi(2));
    let all = bands.iter().sum::<f32>();
    let (mids, highs) = if all > 1e-3 { (bands[1] / all, bands[2] / all) } else { (0.35, 0.2) };
    [level, level * (0.55 + 0.04 * f32::from(a.energy)), mids, highs]
}

/// A song's sound in `r`, a column every two points mirrored about the middle: the peaks soft, the body solid,
/// each shaded from the accent for bass through amber for mids to ice for highs.
fn wave(p: &mut Painter, m: &SongMap, ov: Option<&[OverviewSlice]>, second: &dyn Fn(f32) -> f64, r: Rect) {
    if r.h < 6.0 {
        return;
    }
    let mid = r.y + r.h * 0.5;
    let mut x = r.x;
    while x < r.x + r.w {
        let [peak, body, mids, highs] = sound_at(m, ov, second(x + COLUMN * 0.5));
        let ink = tween(tween(LOW, MID, mids * 1.6), HIGH, highs * 2.0);
        let w = COLUMN.min(r.x + r.w - x) - 0.4;
        let (hp, hb) = (peak.clamp(0.02, 1.0) * r.h * 0.5, body.clamp(0.02, 1.0) * r.h * 0.5);
        p.rect(x, mid - hp, w, hp * 2.0, 0.0, fade(ink, 0x50));
        p.rect(x, mid - hb, w, hb * 2.0, 0.0, fade(ink, 0xe0));
        x += COLUMN;
    }
}

/// The song's sections as a thin coloured rule along `r`, the parts it does not play left out.
fn parts(p: &mut Painter, m: &SongMap, second: &dyn Fn(f32) -> f64, r: Rect) {
    let (from, to) = (second(r.x), second(r.x + r.w));
    let per = f64::from(r.w) / (to - from).max(1e-3);
    for sec in &m.sections {
        let (a, b) = (bar_second(m, sec.bar), bar_second(m, sec.bar + sec.bars));
        let (a, b) = (a.max(from), b.min(to));
        if b > a {
            let x = r.x + ((a - from) * per) as f32;
            p.rect(x, r.y, (((b - a) * per) as f32 - 1.0).max(1.0), r.h, 1.0, colour(sec.kind));
        }
    }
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

    /// Reads one song's overview a frame from the analysis cache, looking again for one missing once the set moved on.
    fn lane_waves(&mut self, st: &set::Set) {
        let rev = self.rev;
        let waves = &mut self.desk.lane.waves;
        let due = |x: &&set::Song| !x.path.is_empty() && waves.get(&x.path).is_none_or(|w| w.1.is_none() && w.0 != rev);
        if let Some(song) = st.songs.iter().find(due) {
            let o = djsugar_engine::cache::overview(std::path::Path::new(&song.path)).filter(|o| !o.is_empty());
            waves.insert(song.path.clone(), (rev, o.map(Arc::from)));
        }
    }

    fn lane_times(&self) -> Vec<Slot> {
        let maps = self.lane_maps();
        let refs: Vec<Option<&SongMap>> = maps.iter().map(|m| m.as_deref()).collect();
        let seconds: Vec<f64> = (0..refs.len()).map(|i| self.lane_pick(i).map_or(0.0, |p| p.seconds)).collect();
        let joins: Vec<Option<Join>> = self.worked.joins.iter().map(|c| c.as_ref().map(|c| c.join)).collect();
        lay(&refs, &seconds, &joins)
    }

    /// The open set's lines to print, each song's start as the timeline lays it, and the set's length.
    pub(super) fn set_lines(&self) -> (Vec<set::Line>, f64) {
        let times = self.lane_times();
        let lines = (times.iter().enumerate())
            .map(|(i, sl)| {
                let m = self.lane_pick(i).and_then(|p| p.map.as_deref());
                let key = m.and_then(|m| m.key).map_or(String::new(), |k| k.wheel());
                set::Line { start: sl.start, bpm: m.map_or(0.0, |m| m.bpm), key }
            })
            .collect();
        (lines, times.last().map_or(0.0, |s| s.end))
    }

    /// The set's songs and joins laid out again, and the play head kept inside.
    fn lane_lay(&mut self) {
        self.desk.lane.slots = self.lane_times();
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

    /// The timeline's keys: arrows walk the songs, Alt with them moves one, minus and plus zoom, zero fits,
    /// Home and End go to the set's ends, P plays from the play head.
    pub(super) fn lane_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        let n = self.set().map_or(0, |x| x.songs.len());
        let lane = &mut self.desk.lane;
        match key {
            Key::Left | Key::Right if n > 0 && !m.ctrl => {
                let d = if key == Key::Left { -1 } else { 1 };
                let i = self.item.map_or(0, |i| (i as i32 + d).clamp(0, n as i32 - 1) as usize);
                if m.alt
                    && let Some(from) = self.item.filter(|&f| f != i)
                {
                    self.sets.move_song(self.open, from, i);
                    self.touched();
                    self.lane_lay();
                }
                self.press(s, Prep::Item(i));
                self.lane_show(i);
            }
            Key::Char('-') => self.lane_press(s, Ln::Zoom(-1)),
            Key::Char('=' | '+') => self.lane_press(s, Ln::Zoom(1)),
            Key::Char('0') => lane.zoom = 0.0,
            Key::Home => (lane.pan, lane.head) = (0.0, 0.0),
            Key::End => {
                lane.head = lane.total();
                lane.pan = (lane.total() - f64::from(lane.area.w * 0.8 / lane.zoom.max(1e-3))).max(0.0);
            }
            Key::Char('p') if !m.ctrl => self.lane_press(s, Ln::PlayHere),
            _ => return false,
        }
        true
    }

    /// Pans so song `i` is on screen, the play head at its start.
    fn lane_show(&mut self, i: usize) {
        let lane = &mut self.desk.lane;
        let Some(sl) = lane.slots.get(i).copied() else { return };
        let (a, w) = (lane.x_of(sl.start), lane.area.w);
        if a < lane.area.x || lane.x_of(sl.end) > lane.area.x + w {
            let room = f64::from(w / lane.zoom.max(1e-3));
            lane.pan = (sl.start - room * 0.1).max(0.0);
        }
        lane.head = sl.start;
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
        self.lane_waves(st);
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
        let between = 42.0;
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
        let mut room = area.x;
        for i in 0..st.songs.len().saturating_sub(1) {
            let r = Rect::new(area.x, rows[0].y, area.w, rows[1].y + row_h - rows[0].y);
            room = self.lane_zone(p, s, i, r, between, room);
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
        self.lane_target(p, st, area, energy.y + 10.0);
        self.lane_zoomers(p, s, area);
    }

    /// The wished length as a line across the timeline, and the time the set runs against it.
    fn lane_target(&self, p: &mut Painter, st: &set::Set, area: Rect, y: f32) {
        let lane = &self.desk.lane;
        let (total, target) = (lane.total(), f64::from(st.minutes) * 60.0);
        let n = st.songs.len();
        let (words, ink) = match target - total {
            _ if target <= 0.0 => (format!("{n} songs   {}", clock(total)), DIM),
            left if left >= 0.0 => {
                (format!("{n} songs   {} of {}   {} to go", clock(total), clock(target), clock(left)), DIM)
            }
            over => (format!("{n} songs   {} of {}   {} over", clock(total), clock(target), clock(-over)), AMBER),
        };
        if target > 0.0 {
            let x = lane.x_of(target);
            if x >= area.x && x <= area.x + area.w {
                p.rect(x, area.y + 2.0, 1.5, area.h - 4.0, 0.0, fade(TEXT, 0x50));
                p.text(x + 4.0, area.y + 34.0, Style { colour: TEXT, ..LABEL }, "TARGET");
            }
        }
        let w = p.text_width(LABEL, &words);
        p.text(area.x + area.w - w - 8.0, y, Style { colour: ink, ..LABEL }, &words);
    }

    /// Zoom out, fit and zoom in, kept in the timeline's corner so they are there at every width.
    fn lane_zoomers(&mut self, p: &mut Painter, s: &mut State, area: Rect) {
        let b = if self.desk.touch { 40.0 } else { 30.0 };
        let fit = 2.0 * b;
        let (mut x, y) = (area.x + area.w - (b * 2.0 + fit + 8.0) - 8.0, area.y + 40.0);
        for (label, w, t) in [("-", b, Ln::Zoom(-1)), ("FIT", fit, Ln::Fit), ("+", b, Ln::Zoom(1))] {
            chip(p, s, Rect::new(x, y, w, b), label, false, Prep::Lane(t));
            x += w + 4.0;
        }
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
            let mut prev: Option<(f32, f32)> = None;
            let lift = f32::from(m.energy) / 100.0;
            let bars = m.bars.get(sl.entry_bar as usize..sl.exit_bar as usize).unwrap_or_default();
            for four in bars.chunks(4) {
                let e = four.iter().map(|b| f32::from(b.energy)).sum::<f32>() / four.len() as f32;
                let t = sl.start + (four[0].start + four[four.len() - 1].start) * 0.5 - sl.from;
                let pt = (lane.x_of(t), y(lift * (0.55 + 0.045 * e)));
                if let Some(a) = prev
                    && pt.0 >= r.x
                    && a.0 <= r.x + r.w
                {
                    p.line(a, pt, 2.0, fade(AMBER, 0xd0));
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
            p.glow(c.x, c.y, c.w, c.h, 8.0, 12.0, fade(ACCENT, 0x40));
        }
        p.rect(c.x, c.y, c.w, c.h, 8.0, theme::RAISED);
        let song = &st.songs[i];
        let map = self.lane_pick(i).and_then(|k| k.map.clone());
        let two = c.h > 84.0 && c.w > 90.0;
        let head = if two { 34.0 } else { 20.0 };
        if let Some(m) = map.as_deref() {
            let ov = lane.waves.get(&song.path).and_then(|w| w.1.clone());
            let zoom = lane.zoom.max(1e-3);
            let second = |x: f32| sl.from + f64::from((x - x0) / zoom);
            let body = Rect::new(c.x + 1.0, c.y + head + 5.0, c.w - 2.0, c.h - head - 9.0);
            parts(p, m, &second, Rect::new(c.x + 1.0, c.y + head, c.w - 2.0, 3.0));
            wave(p, m, ov.as_deref(), &second, body);
        }
        let ink = if on { ACCENT } else { TEXT };
        let words = format!("{}  {}", i + 1, song.title);
        let mins = clock(sl.end - sl.start);
        let mw = if c.w > 150.0 { p.text_width(LABEL, &mins) + 8.0 } else { 0.0 };
        p.text_in(c.x + 8.0, c.y + 14.0, (c.w - 16.0 - mw).max(0.0), Style { colour: ink, ..super::CHIP }, &words);
        if mw > 0.0 {
            p.text(c.x + c.w - mw, c.y + 14.0, LABEL, &mins);
        }
        if two {
            let about = map.as_deref().map_or(song.artist.clone(), |m| {
                let key = m.key.map_or("-".into(), |k| k.wheel());
                format!("{}   {:.0} BPM   {key}", song.artist, m.bpm)
            });
            p.text_in(c.x + 8.0, c.y + 28.0, (c.w - 16.0).max(0.0), LABEL, &about);
        }
        if on || lifted {
            p.outlined(c.x, c.y, c.w, c.h, 8.0, 0, 2.0, ACCENT);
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
            let x = if matches!(l, Ln::Exit(_)) { r.x + r.w - 7.0 } else { r.x + 3.0 };
            let lit = if s.pressed(Target::Prepare(Prep::Lane(l))) { 0xff } else { 0xa0 };
            p.rect(x - 1.0, r.y + r.h * 0.32, 6.0, r.h * 0.36, 3.0, fade(theme::WELL, 0xc0));
            p.rect(x + 1.0, r.y + r.h * 0.35, 2.0, r.h * 0.3, 1.0, fade(TEXT, lit));
            hit(s, r, Target::Prepare(Prep::Lane(l)));
        }
    }

    /// The join after song `i`: the shared seconds lit in the chemistry's colour, how it is done, and two fades.
    /// `room` is where the chip before ended: one that would run into it shrinks to a badge. Returns where it ended.
    fn lane_zone(&mut self, p: &mut Painter, s: &mut State, i: usize, r: Rect, between: f32, room: f32) -> f32 {
        let lane = &self.desk.lane;
        let Some(sl) = lane.slots.get(i).copied() else { return room };
        let c = self.worked.joins.get(i).cloned().flatten();
        let ink = c.as_ref().map_or(DIM, |c| chem::colour(c.score));
        let (x0, x1) = (lane.x_of(sl.end - sl.over), lane.x_of(sl.end));
        let (x0, x1) = if x1 - x0 < 6.0 { (x1 - 3.0, x1 + 3.0) } else { (x0, x1) };
        if x1 < r.x || x0 > r.x + r.w {
            return room;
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
        let (fit, warn) = self.lane_fit(i);
        let flagged = self.worked.flags.iter().any(|f| f.at == i);
        let full = (p.text_width(LABEL, &label).max(p.text_width(LABEL, &fit)) + 22.0).max(52.0);
        let fix_w = if flagged { (between - 4.0).max(40.0) + 4.0 } else { 0.0 };
        let centre = z.x + z.w * 0.5;
        let tight = centre - full * 0.5 < room + 4.0;
        let w = if tight { between - 4.0 } else { full };
        let mid = centre.max(room + 4.0 + w * 0.5).clamp(r.x + w * 0.5, r.x + r.w - w * 0.5);
        let chip_r = Rect::new(mid - w * 0.5, r.y + r.h * 0.5 - between * 0.5 + 2.0, w, between - 4.0);
        let on = self.join == Some(i) && self.sheet;
        let tint = fade(if tight && (warn || flagged) { AMBER } else { ink }, if on { 0x70 } else { 0x38 });
        p.glass(chip_r.x, chip_r.y, chip_r.w, chip_r.h, 10.0, tint, 0, 1.0);
        hit(
            s,
            Rect::new(z.x.min(chip_r.x), z.y, z.w.max(chip_r.w), z.h),
            Target::Prepare(Prep::Lane(Ln::Zone(i as u16))),
        );
        if tight {
            let badge = if warn || flagged {
                "!".to_string()
            } else {
                c.as_ref().map_or(String::new(), |c| c.join.bars.to_string())
            };
            theme::centred(p, chip_r, Style { colour: TEXT, ..LABEL }, &badge);
            return chip_r.x + chip_r.w;
        }
        let cx = chip_r.x + chip_r.w * 0.5;
        let lw = p.text_width(LABEL, &label);
        p.text(cx - lw * 0.5, chip_r.y + chip_r.h * 0.5 - 2.0, Style { colour: TEXT, ..LABEL }, &label);
        let fw = p.text_width(LABEL, &fit);
        let fit_ink = if warn { AMBER } else { fade(TEXT, 0xa0) };
        p.text(cx - fw * 0.5, chip_r.y + chip_r.h * 0.5 + 10.0, Style { colour: fit_ink, ..LABEL }, &fit);
        if flagged {
            let fx = Rect::new(chip_r.x + chip_r.w + 4.0, chip_r.y, fix_w - 4.0, chip_r.h);
            p.glass(fx.x, fx.y, fx.w, fx.h, 10.0, fade(AMBER, 0x50), 0, 1.0);
            theme::centred(p, fx, Style { colour: TEXT, ..LABEL }, "FIX");
            hit(s, fx, Target::Prepare(Prep::Fix(i)));
        }
        chip_r.x + chip_r.w + fix_w
    }

    /// The tempo change and the keys at the join after song `i`, and whether either is a stretch.
    fn lane_fit(&self, i: usize) -> (String, bool) {
        let map = |k: usize| self.lane_pick(k).and_then(|p| p.map.as_deref());
        let key = |k: usize| map(k).and_then(|m| m.key).map_or("-".into(), |k| k.wheel());
        let Some(c) = self.worked.joins.get(i).cloned().flatten() else {
            return (format!("{} > {}", key(i), key(i + 1)), false);
        };
        let tempo = if c.stretch.abs() < 0.05 { "=".to_string() } else { format!("{:+.1}%", c.stretch) };
        let warn = c.stretch.abs() > 6.0 || c.parts.key < 0.3;
        (format!("{tempo}  {} > {}", key(i), key(i + 1)), warn)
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
        let items: [(&str, bool, Prep); 10] = [
            ("TIMELINE", true, Prep::Lane(Ln::Mode)),
            ("PLAY FROM HERE", false, Prep::Lane(Ln::PlayHere)),
            ("UNDO", false, Prep::Undo),
            ("REDO", false, Prep::Redo),
            ("PLAN JOINS", false, Prep::PlanAll),
            ("AUTO ORDER", false, Prep::Order),
            ("CHECK", false, Prep::Check),
            ("EDIT AS MIX", false, Prep::Lane(Ln::AsMix)),
            ("CURVE", self.desk.curving, Prep::Curve),
            ("FILL", false, Prep::Fill),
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

    /// An overview as the analysis keeps one, beating over the map's levels, for the pictures.
    fn heard(m: &SongMap) -> Heard {
        (0..256)
            .map(|k| {
                let level = sound_at(m, None, m.duration * k as f64 / 256.0)[0];
                let peak = (level * (0.7 + 0.3 * ((k * 7919) % 13) as f32 / 13.0)).min(1.0);
                let v = |x: f32| (x * 255.0) as u8;
                [v(peak), v(peak * 0.62), (60 + (k * 37) % 120) as u8, (20 + (k * 53) % 90) as u8]
            })
            .collect()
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
    fn the_waveform_follows_the_analysis_overview_between_its_slices() {
        let m = super::super::made_map(0);
        let o: [OverviewSlice; 2] = [[0; 4], [255; 4]];
        let at = |k: f64| sound_at(&m, Some(&o), m.duration * k)[0];
        assert_eq!((at(0.0), at(1.0)), (0.0, 1.0));
        assert!((at(0.5) - 0.5).abs() < 0.01, "eased between slices, {}", at(0.5));
        assert!(sound_at(&m, None, m.duration * 0.5)[0] > 0.0, "without one the map's bars stand in");
    }

    #[test]
    fn arrows_walk_the_songs_alt_moves_one_and_keys_zoom_and_fit() {
        let (mut s, mut p) = timeline(3, DESK);
        let first: Vec<String> = s.prepare.set().unwrap().songs.iter().map(|x| x.title.clone()).collect();
        s.prepare_press(Prep::Lane(Ln::Clip(0)));
        s.key(Key::Right, Mods::default());
        assert_eq!(s.prepare.item, Some(1));
        s.key(Key::Right, Mods { alt: true, ..Mods::default() });
        assert_eq!(s.prepare.item, Some(2));
        assert_eq!(s.prepare.set().unwrap().songs[2].title, first[1], "Alt carries the song along");
        s.key(Key::Char('0'), Mods::default());
        frame(&mut s, &mut p, DESK.0, DESK.1);
        let fit = s.prepare.desk.lane.zoom;
        s.key(Key::Char('='), Mods::default());
        assert!(s.prepare.desk.lane.zoom > fit);
        s.key(Key::Char('0'), Mods::default());
        frame(&mut s, &mut p, DESK.0, DESK.1);
        assert!((s.prepare.desk.lane.zoom - fit).abs() < 1e-3);
    }

    #[test]
    fn a_weak_join_offers_its_fix_on_the_timeline() {
        let (s, _) = timeline(7, DESK);
        let weak: Vec<usize> = s.prepare.worked.flags.iter().map(|f| f.at).collect();
        assert!(!weak.is_empty(), "the made songs clash somewhere");
        for at in weak {
            assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Fix(at))), "join {at} offers FIX");
        }
    }

    #[test]
    #[ignore = "writes pictures for a person to look at"]
    fn pictures_of_the_timeline() {
        std::fs::create_dir_all("/tmp/prep").unwrap();
        let shapes = [("side", 2316.0, 1080.0, 2.6), ("phone", 3088.0, 1440.0, 3.47), ("desk", 1920.0, 1080.0, 1.0)];
        for (name, w, h, scale) in shapes {
            let size = (w / scale, h / scale);
            let (mut s, mut p) = timeline(7, size);
            for (i, song) in s.prepare.set().unwrap().songs.clone().iter().enumerate() {
                let m = s.prepare.lane_pick(i).unwrap().map.clone().unwrap();
                s.prepare.desk.lane.waves.insert(song.path.clone(), (0, Some(heard(&m))));
            }
            tap(&mut s, &mut p, Prep::Lane(Ln::Mode), size);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-set"));
            tap(&mut s, &mut p, Prep::Lane(Ln::Mode), size);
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
