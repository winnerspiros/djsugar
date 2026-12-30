//! The join editor: one join of the open set, opened in the timeline's place. Both songs' waveforms on one bar
//! grid with the window where they meet, the way across picked from drawn tiles, the window's length, tempo and
//! key, each lane's moves drawn and dragged, the join heard rendered offline, and the planner's own beside it.

use std::sync::Arc;
use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::wave::{self, Heard, Side};
use super::{ACCENT, AMBER, BODY, DIM, HEAD, LABEL, Prep, Prepare, SOFT, TEXT, chip, chips, fade, hit};
use crate::prepare::chem::{self, Bend, Curves, Join, LANES, POINTS, STYLES, Style as Way, Tempo};
use crate::prepare::mix::build::{self, SetOptions};
use crate::prepare::mix::check::Kept;
use crate::prepare::mix::export::{self, Job};
use crate::prepare::set::Pick;
use crate::prepare::steer::{self, Auto, Grade, LENGTHS, Quality};
use crate::state::{Key, Mods, State, Target};
use crate::theme;
use djsugar_engine::songmap::SongMap;

/// What a press in the join editor touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Jn {
    Close,
    /// The join before, the join after.
    Step(i8),
    Way(u8),
    Bars(u8),
    /// The tempo choice by its place in [`TEMPOS`].
    Tempo(u8),
    Shift(i8),
    Lane(u8),
    Bend(u8),
    /// A point of the lane open: song 0 or 1, its place.
    Point(u8, u8),
    /// A song's row: a drag slides it on the grid, moving where it leaves or comes in.
    Row(u8),
    /// The window's right edge: a drag sets its length.
    Edge,
    Preview,
    /// On a short screen, the waveforms (0) or the moves (1).
    Page(u8),
    /// The planner's join or the DJ's, shown and heard.
    Compare(bool),
    Reset,
    Copy,
    Paste,
    PasteAll,
    /// Planned again by the player's planner: this join, every join but those set by hand, every join.
    Auto,
    AutoAll,
    RedoAll,
}

/// The tempo choices offered, in order.
const TEMPOS: [(Tempo, &str); 5] = [
    (Tempo::Ramp(0), "RAMP"),
    (Tempo::Ramp(16), "RAMP 16"),
    (Tempo::Ramp(32), "RAMP 32"),
    (Tempo::Jump, "JUMP"),
    (Tempo::Keep, "KEEP"),
];
/// Bars heard either side of the window in a preview, and shown either side of it on the grid.
const AROUND: u32 = 8;
const SIDE_A: u32 = ACCENT;
const SIDE_B: u32 = rgb(0x6fd6ff);

/// The editor's own state beside the Sets section's.
#[derive(Debug, Default)]
pub(super) struct Desk {
    pub(super) open: bool,
    /// The join while a drag is under way, kept as one step once let go.
    draft: Option<Join>,
    /// The planner's join for the one open, by the set's revision and its place.
    auto: Option<(u64, usize, Option<Auto>)>,
    /// Showing and hearing the planner's join instead of the DJ's.
    comparing: bool,
    clip: Option<Join>,
    lane: usize,
    page: u8,
    /// The grid's bars at its edges and where it was drawn; the curve's graph.
    grid: (f64, f64, Rect),
    rows: [Rect; 2],
    graph: Rect,
    grab: Option<(Jn, f32, f32, Join)>,
    heard: Vec<(String, Option<Heard>)>,
    /// The preview rendering, and the deck it plays on once heard.
    preview: Option<(Arc<Job>, Instant)>,
    playing: Option<(Instant, usize, f64)>,
}

impl Desk {
    pub(super) fn moving(&self) -> bool {
        self.grab.is_some() || self.preview.is_some() || self.playing.is_some()
    }
}

/// A way across drawn small in `r`: the two songs' levels as lines, as the way moves them.
pub(super) fn icon(p: &mut Painter, w: Way, r: Rect, ink: u32) {
    let c = Curves::of(w);
    let n = 12;
    let pt = |side: usize, k: usize| {
        let t = k as f32 / n as f32;
        let v = c.at(chem::Lane::Volume, side, t) * c.at(chem::Lane::Music, side, t).max(0.3);
        (r.x + t * r.w, r.y + r.h - v * r.h)
    };
    for (side, col) in [(0, ink), (1, fade(SIDE_B, 0xd0))] {
        for k in 0..n {
            p.line(pt(side, k), pt(side, k + 1), 1.6, col);
        }
    }
    match w {
        Way::BassSwap => p.rect(r.x + r.w * 0.5 - 0.5, r.y, 1.0, r.h, 0.0, fade(AMBER, 0xc0)),
        Way::EchoOut => {
            for k in 1..4 {
                let x = r.x + r.w * (0.25 + 0.15 * k as f32);
                let h = r.h * (0.6 - 0.15 * k as f32);
                p.rect(x, r.y + r.h - h, 1.5, h, 0.0, fade(ink, 0x90 - 0x20 * k));
            }
        }
        Way::LoopOut => p.outlined(r.x + r.w * 0.1, r.y + 1.0, r.w * 0.35, r.h * 0.4, 3.0, 0, 1.0, fade(ink, 0xa0)),
        Way::FilterSweep => p.line((r.x, r.y + r.h), (r.x + r.w, r.y), 1.0, fade(AMBER, 0xa0)),
        Way::Brake => p.arc(r.x + r.w * 0.3, r.y + r.h * 0.4, r.h * 0.3, 1.5, 0.0, 4.5, fade(ink, 0xa0)),
        Way::StemSwap => p.rect(r.x + 1.0, r.y + 1.0, r.w * 0.5, 3.0, 1.5, fade(AMBER, 0xc0)),
        _ => {}
    }
}

/// A way's name where a tile is narrow.
fn nick(w: Way) -> &'static str {
    match w {
        Way::BassSwap => "BASS",
        Way::FilterSweep => "FILTER",
        Way::EchoOut => "ECHO",
        Way::LoopOut => "LOOP",
        Way::StemSwap => "STEMS",
        Way::Blend => "BLEND",
        Way::Cut => "CUT",
        Way::Brake => "BRAKE",
        Way::Decide => "LATER",
    }
}

/// `text` broken at its spaces into at most `most` lines that fit `w`; the last line keeps the rest.
fn wrap(p: &mut Painter, style: Style, text: &str, w: f32, most: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split(' ') {
        let full = lines.len() == most;
        match lines.last_mut() {
            Some(l) if full || p.text_width(style, &format!("{l} {word}")) <= w => {
                l.push(' ');
                l.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

/// The join's line: the way, the parts and keys as it stands, then how safe it is when not good.
fn said(j: &Join, q: &Quality, ma: &SongMap, mb: &SongMap) -> String {
    let why = steer::reason(j, ma, mb);
    if q.grade == Grade::Good { why } else { format!("{why}   {}: {}", q.grade.name(), q.why) }
}

/// How the tempo is handled, in words.
fn tempo_words(j: &Join, ma: &SongMap, mb: &SongMap) -> String {
    if (ma.bpm - mb.bpm).abs() < 0.5 {
        return format!("Both at {:.0} BPM: nothing to bend", ma.bpm);
    }
    let how = match j.tempo {
        Tempo::Ramp(0) => format!("eased over the {} bars", j.bars.max(1)),
        Tempo::Ramp(n) => format!("eased over {n} bars"),
        Tempo::Jump => "jumped as the window opens".into(),
        Tempo::Keep => "the second kept at the first's".into(),
    };
    format!("{:.0} > {:.0} BPM, {how}", ma.bpm, mb.bpm)
}

pub(super) fn grade_ink(g: Grade) -> u32 {
    match g {
        Grade::Good => rgb(0x4fe3a0),
        Grade::Ok => fade(TEXT, 0xc0),
        Grade::Risky => AMBER,
    }
}

/// A badge for how safe a join is, ending at `right`; returns where it starts.
pub(super) fn badge(p: &mut Painter, q: &Quality, right: f32, y: f32, h: f32) -> f32 {
    let ink = grade_ink(q.grade);
    let w = p.text_width(LABEL, q.grade.name()) + 16.0;
    p.outlined(right - w, y, w, h, h * 0.5, fade(ink, 0x24), 1.0, fade(ink, 0xa0));
    theme::centred(p, Rect::new(right - w, y, w, h), Style { colour: ink, ..LABEL }, q.grade.name());
    right - w
}

impl Prepare {
    fn join_picks(&self, i: usize) -> Option<(Pick, Pick)> {
        Some((self.lane_pick(i)?.clone(), self.lane_pick(i + 1)?.clone()))
    }

    /// The DJ's join at `i`, or the one found: what the timeline lays out.
    fn join_now(&self, i: usize) -> Option<Join> {
        self.worked.joins.get(i).cloned().flatten().map(|c| c.join)
    }

    /// The planner's join for the one open, worked out once a revision.
    fn join_auto(&mut self, i: usize) -> Option<Auto> {
        if let Some((rev, at, a)) = &self.desk.join.auto
            && (*rev, *at) == (self.rev, i)
        {
            return a.clone();
        }
        let last = i.checked_sub(1).and_then(|k| self.join_now(k)).map(|j| steer::kind_of(j.style));
        let got = self.join_picks(i).and_then(|(a, b)| steer::auto(&a, &b, last));
        self.desk.join.auto = Some((self.rev, i, got.clone()));
        got
    }

    /// The join shown: the drag's, the planner's while compared, else the DJ's.
    fn join_shown(&mut self, i: usize) -> Option<Join> {
        if let Some(d) = self.desk.join.draft {
            return Some(d);
        }
        if self.desk.join.comparing
            && let Some(a) = self.join_auto(i)
        {
            return Some(a.join);
        }
        self.join_now(i)
    }

    /// The join open changed by `f` and kept as set by hand, one step to undo.
    fn join_edit(&mut self, f: impl FnOnce(&mut Join)) {
        let Some(i) = self.join else { return };
        let Some(mut j) = self.join_shown(i) else { return };
        f(&mut j);
        j.hand = true;
        self.desk.join.comparing = false;
        self.sets.plan(self.open, i, j);
        self.touched();
    }

    /// The lane's points of the join open, the way's own taken first.
    fn join_curves(&mut self, f: impl FnOnce(&mut Curves)) {
        self.join_edit(|j| {
            let mut c = j.curves();
            f(&mut c);
            j.curves = Some(c);
        });
    }

    pub(super) fn join_open(&mut self, i: usize) {
        self.join = Some(i);
        self.desk.join.open = true;
        self.desk.join.draft = None;
        self.desk.join.comparing = false;
        self.sheet = false;
    }

    pub(super) fn join_press(&mut self, s: &mut State, t: Jn) {
        let Some(i) = self.join else { return };
        let last = self.set().map_or(0, |x| x.songs.len().saturating_sub(1));
        match t {
            Jn::Close => {
                self.join_stop(s);
                self.desk.join.open = false;
            }
            Jn::Step(d) => {
                let to = (i as i32 + i32::from(d)).clamp(0, last.max(1) as i32 - 1) as usize;
                self.join_open(to);
            }
            Jn::Way(n) => {
                let w = STYLES[usize::from(n) % STYLES.len()];
                self.join_edit(|j| {
                    j.style = w;
                    j.curves = None;
                    j.bars = match w {
                        Way::Cut | Way::Brake => 1,
                        Way::EchoOut => j.bars.clamp(1, 8),
                        _ => steer::nearest(&LENGTHS, f64::from(j.bars)),
                    };
                });
            }
            Jn::Bars(b) => self.join_edit(|j| j.bars = u32::from(b)),
            Jn::Tempo(n) => self.join_edit(|j| j.tempo = TEMPOS[usize::from(n) % TEMPOS.len()].0),
            Jn::Shift(d) => self.join_edit(|j| j.shift = (j.shift + d).clamp(-6, 6)),
            Jn::Lane(n) => self.desk.join.lane = usize::from(n) % LANES.len(),
            Jn::Page(n) => self.desk.join.page = n.min(1),
            Jn::Bend(n) => {
                let lane = self.desk.join.lane;
                self.join_curves(|c| c.bend[lane] = Bend::ALL[usize::from(n) % Bend::ALL.len()]);
            }
            Jn::Point(..) | Jn::Row(_) | Jn::Edge => {
                let shown = self.join_shown(i);
                self.desk.join.grab = shown.map(|j| (t, self.mix.tap.0, self.mix.tap.1, j));
            }
            Jn::Preview => {
                if self.desk.join.preview.is_some() || self.desk.join.playing.is_some() {
                    self.join_stop(s);
                } else {
                    self.join_hear(s, i);
                }
            }
            Jn::Compare(on) => {
                self.desk.join.comparing = on && self.join_auto(i).is_some();
                if self.desk.join.playing.is_some() || self.desk.join.preview.is_some() {
                    self.join_stop(s);
                    self.join_hear(s, i);
                }
            }
            Jn::Reset => {
                if let Some(a) = self.join_auto(i) {
                    self.sets.plan(self.open, i, a.join);
                    self.touched();
                    Self::say(s, format!("Back to the planner's: {}", a.why));
                }
            }
            Jn::Copy => {
                self.desk.join.clip = self.join_shown(i);
                Self::say(s, "Join copied: paste it on another join".into());
            }
            Jn::Paste | Jn::PasteAll => {
                let Some(from) = self.desk.join.clip else { return };
                let to: Vec<usize> = if t == Jn::Paste { vec![i] } else { (0..last).collect() };
                let n = self.sets.paste(self.open, &to, from, &self.pool);
                self.touched();
                Self::say(
                    s,
                    format!(
                        "{} {} bars pasted on {n} join{}",
                        from.style.name(),
                        from.bars,
                        if n == 1 { "" } else { "s" }
                    ),
                );
            }
            Jn::Auto | Jn::AutoAll | Jn::RedoAll => {
                let only = (t == Jn::Auto).then_some(i);
                let redo = t != Jn::AutoAll;
                self.join_auto_run(s, only, redo);
            }
        }
    }

    /// Plans joins with the player's planner and says what it did.
    pub(super) fn join_auto_run(&mut self, s: &mut State, only: Option<usize>, redo: bool) {
        let done = self.sets.auto(self.open, &self.pool, only, redo);
        let kept = self.set().map_or(0, |x| x.songs.iter().filter(|x| x.join.is_some_and(|j| j.hand)).count());
        let say = match (done.as_slice(), only) {
            ([], _) if kept > 0 => "Every join is set by hand: REDO ALL plans them again".into(),
            ([], _) => "No join could be planned: the songs need their maps".into(),
            ([(_, why)], Some(_)) => why.clone(),
            (d, _) if redo => format!("{} joins planned again by the planner", d.len()),
            (d, _) => format!("{} joins planned by the planner; {kept} set by hand stay", d.len()),
        };
        Self::say(s, say);
        if !done.is_empty() {
            self.touched();
        }
    }

    fn join_stop(&mut self, s: &mut State) {
        if let Some((job, _)) = self.desk.join.preview.take() {
            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some((_, d, _)) = self.desk.join.playing.take() {
            s.stop_preview(d);
        }
    }

    /// The join shown built as the ready mix would play it, a few bars either side, rendered for the decks.
    fn join_hear(&mut self, s: &mut State, i: usize) {
        let (Some(j), Some((mut a, b))) = (self.join_shown(i), self.join_picks(i)) else { return };
        a.song.join = Some(j);
        let Some((mix, _)) = build::transition(&a, &b, SetOptions::default()) else {
            return Self::say(s, "This join cannot be heard yet: both songs need their maps".into());
        };
        let bars = f64::from(j.bars.max(1) + 2 * AROUND);
        self.desk.join.preview = Some((export::preview(mix, Arc::new(Kept), 0.0, bars), Instant::now()));
    }

    /// The preview, once rendered, played on a free deck; stopped once heard.
    fn join_tick(&mut self, s: &mut State) {
        let jd = &mut self.desk.join;
        if let Some((job, t0)) = &jd.preview
            && let Some(got) = job.take()
        {
            let t0 = *t0;
            jd.preview = None;
            match got {
                Ok(paths) if !paths.is_empty() => {
                    crate::log::note(&format!(
                        "Prepare join previewed: rendered in {:.0} ms",
                        t0.elapsed().as_secs_f64() * 1e3
                    ));
                    let secs = self
                        .join
                        .and_then(|i| self.lane_pick(i))
                        .and_then(|p| p.map.as_ref())
                        .map_or(0.0, |m| m.bar_seconds());
                    let bars = f64::from(self.join_shown(self.join.unwrap_or(0)).map_or(1, |j| j.bars) + 2 * AROUND);
                    match s.play_file(&paths[0], "Join preview") {
                        Some(d) => self.desk.join.playing = Some((Instant::now(), d, secs * bars)),
                        None => Self::say(s, "Both decks are playing: the preview waits for a free deck".into()),
                    }
                }
                Ok(_) => {}
                Err(e) => Self::say(s, e),
            }
        }
        if let Some((t0, d, len)) = self.desk.join.playing
            && t0.elapsed().as_secs_f64() > len + 0.5
        {
            self.desk.join.playing = None;
            s.stop_preview(d);
        }
    }

    pub(super) fn join_drag(&mut self, t: Jn, x: f32, y: f32) {
        let jd = &self.desk.join;
        let Some((g, x0, _, j0)) = jd.grab.filter(|g| g.0 == t) else { return };
        let (from, to, r) = jd.grid;
        let per = f64::from(r.w) / (to - from).max(1.0);
        let bars = f64::from(x - x0) / per.max(1e-3);
        let (ma, mb) = match self.join.and_then(|i| self.join_picks(i)) {
            Some((a, b)) => (a.map, b.map),
            None => return,
        };
        let snap = |m: Option<&djsugar_engine::songmap::SongMap>, at: f64| {
            let len = m.map_or(0, |m| m.bars.len() as u32).saturating_sub(1);
            let near = m.and_then(|m| m.sections.iter().map(|s| s.bar).find(|&b| (f64::from(b) - at).abs() <= 1.5));
            near.unwrap_or(((at / 4.0).round() * 4.0).max(0.0) as u32).min(len)
        };
        let mut j = j0;
        match g {
            Jn::Row(0) => j.out_bar = snap(ma.as_deref(), f64::from(j0.out_bar) - bars),
            Jn::Row(_) => j.in_bar = snap(mb.as_deref(), f64::from(j0.in_bar) - bars),
            Jn::Edge => {
                let want = f64::from(j0.bars) + bars;
                j.bars = if j.style == Way::EchoOut {
                    steer::nearest(&[1, 2, 4, 8], want)
                } else {
                    steer::nearest(&LENGTHS, want)
                };
            }
            Jn::Point(side, k) => {
                let gr = jd.graph;
                let v = ((1.0 - (y - gr.y) / gr.h.max(1.0)) * 100.0).round().clamp(0.0, 100.0) as u8;
                let mut c = j.curves();
                c.pts[jd.lane][usize::from(side)][usize::from(k).min(POINTS - 1)] = v;
                j.curves = Some(c);
            }
            _ => return,
        }
        j.hand = true;
        self.desk.join.draft = Some(j);
    }

    pub(super) fn join_release(&mut self) -> bool {
        let Some(_) = self.desk.join.grab.take() else { return false };
        if let (Some(d), Some(i)) = (self.desk.join.draft.take(), self.join)
            && Some(d) != self.join_now(i)
        {
            self.desk.join.comparing = false;
            self.sets.plan(self.open, i, d);
            self.touched();
        }
        true
    }

    /// The editor's keys on a desk: 1 to 8 the way, `[` and `]` the length, arrows slide the songs, Space hears it.
    pub(super) fn join_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        let Some(i) = self.join else { return false };
        let Some(j) = self.join_shown(i) else { return false };
        let k = LENGTHS.iter().position(|&b| b >= j.bars).unwrap_or(1);
        let t = match key {
            Key::Escape => Jn::Close,
            Key::Tab => Jn::Step(if m.shift { -1 } else { 1 }),
            Key::Char(c @ '1'..='8') if !m.ctrl => Jn::Way(c as u8 - b'1'),
            Key::Char('[') => Jn::Bars(LENGTHS[k.saturating_sub(1)] as u8),
            Key::Char(']') => Jn::Bars(LENGTHS[(k + 1).min(LENGTHS.len() - 1)] as u8),
            Key::Char(' ') => Jn::Preview,
            Key::Char('a') if !m.ctrl => Jn::Compare(!self.desk.join.comparing),
            Key::Char('r') if !m.ctrl => Jn::Reset,
            Key::Char('c') if m.ctrl => Jn::Copy,
            Key::Char('v') if m.ctrl => Jn::Paste,
            Key::Left | Key::Right | Key::Up | Key::Down => {
                let d: i32 = if matches!(key, Key::Left | Key::Up) { -4 } else { 4 };
                let leave = matches!(key, Key::Left | Key::Right);
                self.join_edit(|j| {
                    let at = if leave { &mut j.out_bar } else { &mut j.in_bar };
                    *at = (*at as i32 + d).max(0) as u32;
                });
                return true;
            }
            _ => return false,
        };
        self.join_press(s, t);
        true
    }

    /// The editor in `r`, in the timeline's place.
    pub(super) fn join_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect, bh: f32) {
        self.join_tick(s);
        let Some(i) = self.join else { return };
        let n = self.set().map_or(0, |x| x.songs.len());
        let (Some(j), Some((a, b))) = (self.join_shown(i), self.join_picks(i)) else {
            chips(p, s, r.x, r.y, bh, &[("< TIMELINE", false, Prep::Jn(Jn::Close))]);
            return super::empty(
                p,
                r,
                "This join waits",
                "Both songs need their maps before the way across can be set.",
            );
        };
        let (Some(ma), Some(mb)) = (a.map.clone(), b.map.clone()) else { return };
        let auto = self.join_auto(i);
        let q = steer::quality(&j, &ma, &mb);
        let narrow = r.w < 1000.0;
        let gap = 8.0;
        // Head: back, which join, the two songs, how safe, and the planner's reason.
        let mut x = chips(
            p,
            s,
            r.x,
            r.y,
            bh,
            &[("< TIMELINE", false, Prep::Jn(Jn::Close)), ("<", false, Prep::Jn(Jn::Step(-1)))],
        );
        let count = format!("JOIN {} OF {}", i + 1, n.saturating_sub(1));
        p.text(x, r.y + bh * 0.5 + 4.0, Style { colour: TEXT, ..super::CHIP }, &count);
        x += p.text_width(super::CHIP, &count) + 8.0;
        x = chips(p, s, x, r.y, bh, &[(">", false, Prep::Jn(Jn::Step(1)))]) + 6.0;
        let left = badge(p, &q, r.x + r.w, r.y + (bh - 20.0) * 0.5, 20.0);
        let mark = if j.hand { "SET BY HAND" } else { "PLANNED" };
        let mw = p.text_width(LABEL, mark);
        p.text(
            left - mw - 10.0,
            r.y + bh * 0.5 + 3.0,
            Style { colour: if j.hand { ACCENT } else { DIM }, ..LABEL },
            mark,
        );
        let names = format!("{}  >  {}", a.song.title, b.song.title);
        p.text_in(x, r.y + bh * 0.5 + 5.0, (left - mw - 20.0 - x).max(0.0), HEAD, &names);
        let mut y = r.y + bh + 14.0;
        p.text_in(r.x, y, r.w, Style { colour: grade_ink(q.grade), ..SOFT }, &said(&j, &q, &ma, &mb));
        y += 10.0;
        // The ways across as tiles; a short screen showing the moves leaves them to the waveforms' page.
        let short = r.h < 520.0;
        let mut tip = None;
        if !short || self.desk.join.page == 0 {
            let tile_h = if narrow { bh } else { bh + 26.0 };
            let tw = (r.w - gap * 7.0) / 8.0;
            for (k, w) in STYLES.into_iter().enumerate() {
                let t = Rect::new(r.x + k as f32 * (tw + gap), y, tw, tile_h);
                let on = j.style == w;
                let lit = s.lit(Target::Prepare(Prep::Jn(Jn::Way(k as u8))));
                let tint = if on { fade(ACCENT, 0x40) } else { fade(rgb(0xffffff), if lit { 0x1c } else { 0x0b }) };
                p.outlined(t.x, t.y, t.w, t.h, 10.0, tint, 1.0, if on { ACCENT } else { fade(rgb(0xffffff), 0x1c) });
                let ink = if on { TEXT } else { fade(TEXT, 0xc0) };
                let iw = if narrow { 18.0f32.min(t.w * 0.25) } else { 24.0f32.min(t.w * 0.25) };
                let ih = if narrow { t.h - 18.0 } else { 22.0 };
                icon(p, w, Rect::new(t.x + 8.0, t.y + (t.h - ih) * 0.5, iw, ih), if on { ACCENT } else { DIM });
                let tx = t.x + 14.0 + iw;
                let room = t.x + t.w - tx - 6.0;
                if narrow {
                    p.text_in(tx, t.y + t.h * 0.5 + 4.0, room, Style { colour: ink, ..LABEL }, nick(w));
                } else {
                    p.text_in(tx, t.y + 19.0, room, Style { colour: ink, ..super::CHIP }, &w.name().to_uppercase());
                    for (n, line) in wrap(p, LABEL, w.about(), room, 2).iter().enumerate() {
                        p.text_in(tx, t.y + 34.0 + n as f32 * 12.0, room, Style { colour: DIM, ..LABEL }, line);
                    }
                }
                if lit {
                    tip = Some((t, w));
                }
                hit(s, t, Target::Prepare(Prep::Jn(Jn::Way(k as u8))));
            }
            y += tile_h + gap;
        }
        // Length, tempo, key in one row.
        let mut row: Vec<(String, bool, Prep)> = Vec::new();
        let steps: &[u32] = match j.style {
            Way::Cut | Way::Brake => &[],
            Way::EchoOut => &[1, 2, 4, 8],
            _ => &LENGTHS,
        };
        for &b in steps {
            row.push((format!("{b}"), j.bars == b, Prep::Jn(Jn::Bars(b as u8))));
        }
        let bpm = (ma.bpm, mb.bpm);
        let moved = (bpm.0 - bpm.1).abs() >= 0.5;
        if moved {
            for (k, (t, name)) in TEMPOS.iter().enumerate() {
                row.push((name.to_string(), j.tempo == *t, Prep::Jn(Jn::Tempo(k as u8))));
            }
        }
        row.push(("KEY -".into(), false, Prep::Jn(Jn::Shift(-1))));
        row.push(("KEY +".into(), false, Prep::Jn(Jn::Shift(1))));
        let mut x = r.x;
        if !steps.is_empty() {
            p.text(x, y + bh * 0.5 + 3.0, LABEL, "BARS");
            x += 34.0;
        }
        for (k, (label, on, t)) in row.iter().enumerate() {
            if k == steps.len() && moved {
                x += 10.0;
                let tempo = format!("{:.0} > {:.0} BPM", bpm.0, bpm.1);
                p.text(x, y + bh * 0.5 + 3.0, LABEL, &tempo);
                x += p.text_width(LABEL, &tempo) + 8.0;
            }
            if k == row.len() - 2 {
                x += 10.0;
            }
            x = chips(p, s, x, y, bh, &[(label.as_str(), *on, *t)]);
        }
        let key = |m: &djsugar_engine::songmap::SongMap, sh: i32| m.key.map_or("-".into(), |k| k.transpose(sh).wheel());
        let keys = format!(
            "{} > {}{}",
            key(&ma, 0),
            key(&mb, i32::from(j.shift)),
            if j.shift != 0 { format!(" ({:+})", j.shift) } else { String::new() }
        );
        p.text(x + 4.0, y + bh * 0.5 + 4.0, BODY, &keys);
        // A short screen shows the waveforms or the moves, picked at the row's end.
        if short {
            let page = self.desk.join.page;
            let w = p.text_width(super::CHIP, "WAVES") + 22.0;
            let mw = p.text_width(super::CHIP, "MOVES") + 22.0;
            let px = r.x + r.w - w - mw - 6.0;
            chip(p, s, Rect::new(px, y, w, bh), "WAVES", page == 0, Prep::Jn(Jn::Page(0)));
            chip(p, s, Rect::new(px + w + 6.0, y, mw, bh), "MOVES", page == 1, Prep::Jn(Jn::Page(1)));
        }
        y += bh + gap;
        // The tools at the foot; the waveforms take most of what is left, the moves the rest, on one bar grid.
        let foot = r.y + r.h - bh;
        let room = (foot - gap - y).max(80.0);
        let gutter = if narrow { 40.0 } else { 56.0 };
        let span = (-f64::from(AROUND), f64::from(j.bars.max(1) + AROUND));
        let (grid, moves) = if short {
            let all = Rect::new(r.x, y, r.w, room);
            if self.desk.join.page == 0 { (Some(all), None) } else { (None, Some(all)) }
        } else {
            let waves_h = room * 0.58;
            (Some(Rect::new(r.x, y, r.w, waves_h)), Some(Rect::new(r.x, y + waves_h + gap, r.w, room - waves_h - gap)))
        };
        let bars = |g: Rect| Rect::new(g.x + gutter, g.y, g.w - gutter, g.h);
        self.desk.join.grid = (span.0, span.1, bars(grid.or(moves).unwrap_or(r)));
        if let Some(g) = grid {
            self.join_grid(p, s, &j, (&a, &b), g, gutter);
        }
        if let Some(c) = moves {
            self.join_lanes(p, s, &j, c, gutter, if short { bh } else { bh.min(30.0) });
        }
        self.join_tools(p, s, auto.is_some(), short, Rect::new(r.x, foot, r.w, bh));
        if let Some((t, w)) = tip {
            tip_over(p, t, w, r);
        }
    }

    /// Both songs' rows in `r`, the bars right of `gutter`: the window shaded, the points tagged and dragged.
    fn join_grid(&mut self, p: &mut Painter, s: &mut State, j: &Join, (a, b): (&Pick, &Pick), r: Rect, gutter: f32) {
        let (Some(ma), Some(mb)) = (a.map.as_deref(), b.map.as_deref()) else { return };
        let len = f64::from(j.bars.max(1));
        let (from, to) = (-f64::from(AROUND), len + f64::from(AROUND));
        self.join_heard(&a.song.path);
        self.join_heard(&b.song.path);
        let heard = |path: &str| self.desk.join.heard.iter().find(|h| h.0 == path).and_then(|h| h.1.clone());
        let (ha, hb) = (heard(&a.song.path), heard(&b.song.path));
        let sa = Side { map: ma, heard: ha.as_deref(), at: f64::from(j.out_bar), name: &a.song.title, ink: SIDE_A };
        let sb = Side { map: mb, heard: hb.as_deref(), at: f64::from(j.in_bar), name: &b.song.title, ink: SIDE_B };
        let g = Rect::new(r.x + gutter, r.y, r.w - gutter, r.h);
        let rows = wave::pair(p, [&sa, &sb], from, to, g);
        for (row, (word, ink)) in rows.iter().zip([("OUT", SIDE_A), ("IN", SIDE_B)]) {
            p.rect(r.x, row.y, 3.0, row.h, 1.5, ink);
            p.text(r.x + 9.0, row.y + row.h * 0.5 + 3.0, Style { colour: ink, ..LABEL }, word);
        }
        let x_of = |bar: f64| g.x + ((bar - from) / (to - from)) as f32 * g.w;
        let (w0, w1) = (x_of(0.0), x_of(if j.style.overlaps() { len } else { 0.0 }).max(x_of(0.0) + 3.0));
        let ink = if j.style.overlaps() { ACCENT } else { AMBER };
        p.rect(w0, g.y + 14.0, w1 - w0, g.h - 14.0, 4.0, fade(ink, 0x1e));
        p.outlined(w0, g.y + 14.0, w1 - w0, g.h - 14.0, 4.0, 0, 1.5, fade(ink, 0xc0));
        let shown = (g.y + 14.0, rows[1].y + rows[1].h);
        // A's out point and B's in point as handles on the window's left; the right edge sets the length.
        for (k, row) in rows.iter().enumerate() {
            let tag = if k == 0 { format!("OUT  BAR {}", j.out_bar + 1) } else { format!("IN  BAR {}", j.in_bar + 1) };
            let tw = p.text_width(LABEL, &tag) + 12.0;
            p.rect(w0 - tw - 4.0, row.y + 3.0, tw, 15.0, 4.0, fade(if k == 0 { SIDE_A } else { SIDE_B }, 0xd0));
            p.text(w0 - tw + 2.0, row.y + 14.0, Style { colour: rgb(0x151329), ..LABEL }, &tag);
            hit(s, *row, Target::Prepare(Prep::Jn(Jn::Row(k as u8))));
        }
        if j.style.overlaps() || j.style == Way::EchoOut {
            let e = Rect::new(w1 - 11.0, shown.0, 22.0, shown.1 - shown.0);
            p.rect(
                w1 - 3.0,
                e.y + e.h * 0.35,
                6.0,
                e.h * 0.3,
                3.0,
                if s.lit(Target::Prepare(Prep::Jn(Jn::Edge))) { TEXT } else { fade(TEXT, 0xa0) },
            );
            hit(s, e, Target::Prepare(Prep::Jn(Jn::Edge)));
        }
        if let Some((t0, _, len_s)) = self.desk.join.playing {
            let f = (t0.elapsed().as_secs_f64() / len_s.max(1e-3)).clamp(0.0, 1.0);
            let x = g.x + f as f32 * g.w;
            p.rect(x - 1.0, g.y + 14.0, 2.0, g.h - 14.0, 1.0, TEXT);
        }
        self.desk.join.rows = rows;
    }

    fn join_heard(&mut self, path: &str) {
        if !self.desk.join.heard.iter().any(|h| h.0 == path) {
            let h = wave::heard(path);
            self.desk.join.heard.push((path.to_string(), h));
        }
    }

    /// The lanes' chips and the open lane's two lines on the waveforms' bar grid: its name and scale at the left,
    /// the window shaded with its points to drag, the level held either side of it.
    fn join_lanes(&mut self, p: &mut Painter, s: &mut State, j: &Join, r: Rect, gutter: f32, bh: f32) {
        let lane = self.desk.join.lane;
        let cv = j.curves();
        let mut x = r.x;
        for (k, l) in LANES.into_iter().enumerate() {
            let changed = cv.pts[k].iter().flatten().any(|&v| v != l.rest());
            let label = if changed { format!("{} *", l.name()) } else { l.name().to_string() };
            x = chips(p, s, x, r.y, bh, &[(&label, k == lane, Prep::Jn(Jn::Lane(k as u8)))]);
        }
        let mut bx = r.x + r.w;
        for (k, b) in Bend::ALL.into_iter().enumerate().rev() {
            let w = p.text_width(super::CHIP, b.name()) + 22.0;
            bx -= w + 6.0;
            if bx > x + 8.0 {
                chip(p, s, Rect::new(bx, r.y, w, bh), b.name(), cv.bend[lane] == b, Prep::Jn(Jn::Bend(k as u8)));
            }
        }
        let (from, to, g) = self.desk.join.grid;
        let well = Rect::new(r.x + gutter, r.y + bh + 8.0, r.w - gutter, (r.h - bh - 8.0).max(40.0));
        let gr = Rect::new(well.x, well.y + 18.0, well.w, (well.h - 34.0).max(20.0));
        p.rect(well.x, well.y, well.w, well.h, 6.0, theme::WELL);
        wave::ruler(p, from, to, Rect::new(g.x, well.y, g.w, well.h), well.y + well.h - 5.0);
        let x_of = |bar: f64| g.x + ((bar - from) / (to - from).max(1e-3)) as f32 * g.w;
        let (w0, w1) = (x_of(0.0), x_of(f64::from(j.bars.max(1))));
        p.rect(w0, well.y, w1 - w0, well.h, 4.0, fade(ACCENT, 0x12));
        p.outlined(w0, well.y, w1 - w0, well.h, 4.0, 0, 1.0, fade(ACCENT, 0x70));
        let l = LANES[lane];
        let scale = if l == chem::Lane::Filter { ["HIGH", "OPEN", "LOW"] } else { ["100", "50", "0"] };
        p.text_in(r.x, well.y + 10.0, gutter - 6.0, Style { colour: TEXT, ..LABEL }, l.name());
        for k in 0..=4 {
            let yy = gr.y + gr.h * k as f32 / 4.0;
            p.rect(gr.x, yy, gr.w, 1.0, 0.0, fade(TEXT, if k == 2 { 0x20 } else { 0x0c }));
            if k % 2 == 0 {
                let word = scale[k / 2];
                let ww = p.text_width(LABEL, word);
                p.text(gr.x - ww - 6.0, yy + 3.0, LABEL, word);
            }
        }
        let at = |side: usize, t: f32| (w0 + t * (w1 - w0), gr.y + gr.h * (1.0 - cv.at(l, side, t)));
        for (side, ink) in [(0, SIDE_A), (1, SIDE_B)] {
            let (start, end) = (at(side, 0.0), at(side, 1.0));
            p.line((gr.x, start.1), start, 1.5, fade(ink, 0x70));
            p.line(end, (gr.x + gr.w, end.1), 1.5, fade(ink, 0x70));
            let steps = 48;
            for k in 0..steps {
                let (t0, t1) = (k as f32 / steps as f32, (k + 1) as f32 / steps as f32);
                p.line(at(side, t0), at(side, t1), 2.0, ink);
            }
            for k in 0..POINTS {
                let (px, py) = at(side, k as f32 / (POINTS - 1) as f32);
                let t = Target::Prepare(Prep::Jn(Jn::Point(side as u8, k as u8)));
                let size = if s.lit(t) { 12.0 } else { 9.0 };
                p.rect(px - size * 0.5, py - size * 0.5, size, size, size * 0.5, ink);
                let grip = if self.desk.touch { 30.0 } else { 18.0 };
                hit(s, Rect::new(px - grip * 0.5 + side as f32 * 4.0, py - grip * 0.5, grip, grip), t);
            }
        }
        let say = match l {
            chem::Lane::Filter => "under the middle low-passed, over it high-passed",
            chem::Lane::Music | chem::Lane::Vocals => "needs the songs split: heard whole until then",
            _ => "over the window, from its first bar to its last",
        };
        let sw = p.text_width(LABEL, say);
        p.text(well.x + well.w - sw - 8.0, well.y + 12.0, Style { colour: DIM, ..LABEL }, say);
        p.text(well.x + 8.0, well.y + 12.0, Style { colour: SIDE_A, ..LABEL }, "OUT");
        p.text(well.x + 36.0, well.y + 12.0, Style { colour: SIDE_B, ..LABEL }, "IN");
        self.desk.join.graph = gr;
    }

    /// The tools at the foot in groups: hearing it, steps, the planner's beside the DJ's, the clipboard, every join.
    fn join_tools(&mut self, p: &mut Painter, s: &mut State, has_auto: bool, short: bool, r: Rect) {
        let playing = self.desk.join.preview.is_some() || self.desk.join.playing.is_some();
        let comparing = self.desk.join.comparing;
        let mut groups: Vec<Vec<(&str, bool, Prep)>> = Vec::new();
        if !short {
            groups.push(vec![("UNDO", false, Prep::Undo), ("REDO", false, Prep::Redo)]);
        }
        if has_auto {
            groups.push(vec![
                ("YOURS", !comparing, Prep::Jn(Jn::Compare(false))),
                ("AUTO", comparing, Prep::Jn(Jn::Compare(true))),
                ("RESET TO AUTO", false, Prep::Jn(Jn::Reset)),
            ]);
        }
        let mut clip = vec![("COPY", false, Prep::Jn(Jn::Copy))];
        if self.desk.join.clip.is_some() {
            clip.extend([("PASTE", false, Prep::Jn(Jn::Paste)), ("PASTE TO ALL", false, Prep::Jn(Jn::PasteAll))]);
        }
        groups.push(clip);
        groups.push(vec![("AUTO JOINS", false, Prep::Jn(Jn::AutoAll)), ("REDO ALL", false, Prep::Jn(Jn::RedoAll))]);
        // PREVIEW leads, filled, wider than the rest.
        let lead = if playing { "STOP" } else { "PREVIEW" };
        let fit = |p: &Painter, pad: f32, sep: f32, lead_pad: f32| {
            let rest: f32 =
                groups.iter().flatten().map(|(l, ..)| (p.text_width(super::CHIP, l) + pad).max(r.h) + 6.0).sum();
            rest + groups.len() as f32 * sep + p.text_width(super::CHIP, lead) + lead_pad <= r.w
        };
        let roomy = fit(p, 22.0, 18.0, 44.0);
        let (pad, sep) = if roomy { (22.0, 18.0) } else { (14.0, 10.0) };
        let width = |p: &Painter, label: &str| (p.text_width(super::CHIP, label) + pad).max(r.h);
        let lw = if roomy {
            (p.text_width(super::CHIP, lead) + 44.0).max(r.h * 2.6)
        } else {
            p.text_width(super::CHIP, lead) + 32.0
        };
        let lr = Rect::new(r.x, r.y, lw, r.h);
        let lit = s.lit(Target::Prepare(Prep::Jn(Jn::Preview)));
        p.rect(
            lr.x,
            lr.y,
            lr.w,
            lr.h,
            lr.h * 0.5,
            if lit || playing { fade(ACCENT, 0xff) } else { fade(ACCENT, 0xd8) },
        );
        let mark = if playing { "\u{25a0}" } else { "\u{25b6}" };
        let label = format!("{mark}  {lead}");
        theme::centred(p, lr, Style { colour: rgb(0xffffff), ..super::CHIP }, &label);
        hit(s, lr, Target::Prepare(Prep::Jn(Jn::Preview)));
        let mut x = r.x + lw + sep;
        for group in groups {
            let mut first = true;
            for (label, on, t) in group {
                let w = width(p, label);
                if x + w > r.x + r.w {
                    return;
                }
                if first && x > r.x + lw + sep {
                    p.rect(x - sep * 0.5 - 0.5, r.y + r.h * 0.2, 1.0, r.h * 0.6, 0.0, fade(TEXT, 0x30));
                }
                first = false;
                chip(p, s, Rect::new(x, r.y, w, r.h), label, on, t);
                x += w + 6.0;
            }
            x += sep - 6.0;
        }
    }

    /// The join open, told in the side panel: both songs, the parts it leaves and enters, how safe it is and why,
    /// and how its tempo and key are handled.
    pub(super) fn join_panel(&mut self, p: &mut Painter, r: Rect) {
        let Some(i) = self.join else { return };
        let (Some(j), Some((a, b))) = (self.join_shown(i), self.join_picks(i)) else {
            return super::empty(p, r, "This join waits", "Both songs need their maps first.");
        };
        let (Some(ma), Some(mb)) = (a.map.as_deref(), b.map.as_deref()) else { return };
        let q = steer::quality(&j, ma, mb);
        let mut y = r.y + 8.0;
        p.text(r.x, y + 6.0, LABEL, &format!("JOIN {} OF {}", i + 1, self.set().map_or(1, |x| x.songs.len()) - 1));
        badge(p, &q, r.x + r.w, y - 4.0, 20.0);
        y += 26.0;
        let way = match j.style {
            Way::Cut | Way::Brake | Way::Decide => j.style.name().to_uppercase(),
            w => format!("{} OVER {} BARS", w.name().to_uppercase(), j.bars),
        };
        p.text_in(r.x, y + 8.0, r.w, HEAD, &way);
        y += 22.0;
        for line in wrap(p, SOFT, j.style.about(), r.w, 2) {
            p.text_in(r.x, y + 4.0, r.w, SOFT, &line);
            y += 16.0;
        }
        y += 12.0;
        let key = |m: &SongMap, sh: i32| m.key.map_or("-".into(), |k| k.transpose(sh).wheel());
        let sides =
            [("LEAVES", &a, ma, j.out_bar, 0, SIDE_A), ("ENTERS", &b, mb, j.in_bar, i32::from(j.shift), SIDE_B)];
        for (word, pick, m, bar, sh, ink) in sides {
            let card = Rect::new(r.x, y, r.w, 78.0);
            p.outlined(card.x, card.y, card.w, card.h, 10.0, fade(ink, 0x14), 1.0, fade(ink, 0x50));
            p.rect(card.x, card.y + 10.0, 3.0, card.h - 20.0, 1.5, ink);
            p.text(card.x + 14.0, card.y + 18.0, Style { colour: ink, ..LABEL }, word);
            p.text_in(card.x + 14.0, card.y + 38.0, card.w - 24.0, BODY, &pick.song.title);
            let facts = format!("{:.0} BPM   {}   {} at bar {}", m.bpm, key(m, sh), steer::part(m, bar), bar + 1);
            p.text_in(card.x + 14.0, card.y + 60.0, card.w - 24.0, SOFT, &facts);
            y += card.h + 8.0;
        }
        y += 8.0;
        let ink = grade_ink(q.grade);
        p.text(r.x, y + 6.0, Style { colour: ink, ..LABEL }, &format!("{}: WHY", q.grade.name()));
        y += 20.0;
        for why in q.why.split(", ") {
            p.rect(r.x + 2.0, y - 3.0, 4.0, 4.0, 2.0, ink);
            let mut c = why.chars();
            let why: String = c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect());
            p.text_in(r.x + 14.0, y + 1.0, r.w - 14.0, BODY, &why);
            y += 18.0;
        }
        y += 12.0;
        let shift = match j.shift {
            0 => String::new(),
            n => format!(", the second shifted {n:+}"),
        };
        let move_word = chem::key_move(ma.key, mb.key.map(|k| k.transpose(i32::from(j.shift)))).0;
        for (title, line) in [
            ("TEMPO", tempo_words(&j, ma, mb)),
            ("KEY", format!("{} > {}: {move_word}{shift}", key(ma, 0), key(mb, i32::from(j.shift)))),
        ] {
            p.text(r.x, y + 6.0, LABEL, title);
            p.text_in(r.x, y + 24.0, r.w, BODY, &line);
            y += 42.0;
        }
    }
}

/// The full name and line of a way, over the editor under its tile.
fn tip_over(p: &mut Painter, t: Rect, w: Way, r: Rect) {
    let text = format!("{}: {}", w.name().to_uppercase(), w.about());
    let tw = p.text_width(BODY, &text) + 24.0;
    let x = (t.x + (t.w - tw) * 0.5).clamp(r.x, r.x + r.w - tw);
    p.layer();
    p.glass(x, t.y + t.h + 6.0, tw, 30.0, 10.0, fade(theme::PANEL, 0xf0), 0, 1.0);
    p.text(x + 12.0, t.y + t.h + 25.0, BODY, &text);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{spot, state, tap};
    use super::super::{Prep, sets};
    use super::*;

    const DESK: (f32, f32) = (1920.0, 1080.0);
    const SIDE: (f32, f32) = (2316.0 / 2.6, 1080.0 / 2.6);

    fn opened(size: (f32, f32)) -> (State, Painter) {
        let (mut s, mut p) = state(20, size.0, size.1);
        sets::tests::set_of(&mut s, &mut p, 5, size);
        s.prepare_press(Prep::Join(1));
        super::super::tests::frame(&mut s, &mut p, size.0, size.1);
        (s, p)
    }

    fn joined(s: &State, i: usize) -> Join {
        s.prepare.set().unwrap().songs[i].join.expect("planned")
    }

    #[test]
    fn a_tapped_join_opens_the_editor_with_every_way_and_both_songs() {
        for size in [DESK, SIDE] {
            let (mut s, mut p) = opened(size);
            assert!(s.prepare.desk.join.open);
            for k in 0..STYLES.len() as u8 {
                assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Jn(Jn::Way(k)))), "{size:?}: way {k}");
            }
            for t in [Jn::Row(0), Jn::Row(1), Jn::Preview] {
                assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Jn(t))), "{size:?}: {t:?} drawn");
            }
            s.prepare_press(Prep::Jn(Jn::Page(1)));
            super::super::tests::frame(&mut s, &mut p, size.0, size.1);
            for t in [Jn::Point(0, 0), Jn::Point(1, 4), Jn::Bend(2)] {
                assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Jn(t))), "{size:?}: {t:?} drawn");
            }
        }
    }

    #[test]
    fn a_picked_way_and_length_are_kept_as_set_by_hand_and_undone_in_one_step() {
        let (mut s, mut p) = opened(DESK);
        tap(&mut s, &mut p, Prep::Jn(Jn::Way(1)), DESK);
        tap(&mut s, &mut p, Prep::Jn(Jn::Bars(32)), DESK);
        let j = joined(&s, 1);
        assert_eq!((j.style, j.bars, j.hand), (Way::BassSwap, 32, true));
        tap(&mut s, &mut p, Prep::Undo, DESK);
        assert_eq!(joined(&s, 1).style, Way::BassSwap, "one step back");
        assert_ne!(joined(&s, 1).bars, 32);
    }

    #[test]
    fn the_join_line_tells_the_way_picked_not_the_planners() {
        let (mut s, mut p) = opened(DESK);
        for (k, w) in STYLES.into_iter().enumerate() {
            tap(&mut s, &mut p, Prep::Jn(Jn::Way(k as u8)), DESK);
            let (a, b) = s.prepare.join_picks(1).unwrap();
            let (ma, mb) = (a.map.unwrap(), b.map.unwrap());
            let j = joined(&s, 1);
            assert!(said(&j, &steer::quality(&j, &ma, &mb), &ma, &mb).contains(w.name()), "{w:?}");
        }
    }

    #[test]
    fn a_ways_line_breaks_into_lines_that_fit_with_the_rest_on_the_last() {
        let (_, mut p) = opened(DESK);
        let lines = wrap(&mut p, LABEL, "first's voice on second's beat", 70.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(p.text_width(LABEL, &lines[0]) <= 70.0);
        assert_eq!(lines.join(" "), "first's voice on second's beat");
    }

    #[test]
    fn dragging_a_curve_point_reshapes_that_lane_only() {
        let (mut s, mut p) = opened(DESK);
        tap(&mut s, &mut p, Prep::Jn(Jn::Lane(1)), DESK);
        let (x, y) = spot(&s, Prep::Jn(Jn::Point(1, 2)));
        s.pointer_down(1, x, y);
        s.pointer_move(1, x, y + 60.0);
        s.pointer_up(1, y + 60.0);
        let c = joined(&s, 1).curves.expect("drawn");
        assert!(c.pts[1][1][2] < 100, "{:?}", c.pts[1]);
        assert_eq!(c.pts[0], Curves::of(joined(&s, 1).style).pts[0], "the fader is untouched");
    }

    #[test]
    fn auto_joins_keep_the_ones_set_by_hand_until_redo_all() {
        let (mut s, mut p) = opened(DESK);
        tap(&mut s, &mut p, Prep::Jn(Jn::Way(5)), DESK);
        tap(&mut s, &mut p, Prep::Jn(Jn::AutoAll), DESK);
        assert_eq!(joined(&s, 1).style, Way::Cut, "kept");
        assert!(s.prepare.set().unwrap().songs[..4].iter().all(|x| x.join.is_some()), "the rest planned");
        tap(&mut s, &mut p, Prep::Jn(Jn::RedoAll), DESK);
        assert!(!joined(&s, 1).hand, "planned again");
    }

    #[test]
    fn a_copied_join_pastes_on_every_join() {
        let (mut s, mut p) = opened(DESK);
        tap(&mut s, &mut p, Prep::Jn(Jn::Way(3)), DESK);
        tap(&mut s, &mut p, Prep::Jn(Jn::Copy), DESK);
        tap(&mut s, &mut p, Prep::Jn(Jn::PasteAll), DESK);
        assert!((0..4).all(|i| joined(&s, i).style == Way::EchoOut));
    }

    #[test]
    fn the_desk_keys_pick_the_way_step_joins_and_close() {
        let (mut s, mut p) = opened(DESK);
        s.prepare_key(Key::Char('6'), Mods::default());
        assert_eq!(joined(&s, 1).style, Way::Cut);
        s.prepare_key(Key::Tab, Mods::default());
        assert_eq!(s.prepare.join, Some(2));
        s.prepare_key(Key::Escape, Mods::default());
        super::super::tests::frame(&mut s, &mut p, DESK.0, DESK.1);
        assert!(!s.prepare.desk.join.open);
    }

    #[test]
    #[ignore = "writes pictures: cargo test -p djsugar --lib pictures_of_the_join_editor -- --ignored"]
    fn pictures_of_the_join_editor() {
        std::fs::create_dir_all("/tmp/prep").unwrap();
        for (name, w, h, scale) in
            [("desk", 1920.0, 1080.0, 1.0), ("laptop", 1440.0, 900.0, 1.0), ("side", 2316.0, 1080.0, 2.6)]
        {
            let size = (w / scale, h / scale);
            let (mut s, mut p) = opened(size);
            let songs = s.prepare.set().unwrap().songs.clone();
            for (i, song) in songs.iter().enumerate() {
                let m = s.prepare.lane_pick(i).unwrap().map.clone().unwrap();
                let made = Some(super::super::wave::tests::made_heard(&m));
                s.prepare.desk.join.heard.push((song.path.clone(), made.clone()));
                s.prepare.desk.lane.waves.insert(song.path.clone(), (0, made));
            }
            tap(&mut s, &mut p, Prep::Jn(Jn::AutoAll), size);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-join-editor"));
            tap(&mut s, &mut p, Prep::Jn(Jn::Way(1)), size);
            s.prepare_press(Prep::Jn(Jn::Page(1)));
            super::super::tests::frame(&mut s, &mut p, size.0, size.1);
            tap(&mut s, &mut p, Prep::Jn(Jn::Lane(1)), size);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-join-bass-swap"));
            s.prepare_press(Prep::Jn(Jn::Page(0)));
            super::super::tests::frame(&mut s, &mut p, size.0, size.1);
            let (x, y) = spot(&s, Prep::Jn(Jn::Way(7)));
            s.pointer_move(u64::MAX, x, y);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-join-tip"));
            tap(&mut s, &mut p, Prep::Jn(Jn::Close), size);
            if !s.prepare.desk.lane.on {
                s.prepare_press(Prep::Lane(super::super::lane::Ln::Mode));
            }
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-timeline-joins"));
        }
    }
}
