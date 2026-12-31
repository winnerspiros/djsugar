//! Automation in the song: any knob of the project on a clip's line of points, each moved, eased and bent by hand,
//! shapes and LFOs laid in at a rate, and knobs turned while the song plays with REC on written down as lines.

use super::playlist::{Hold, POINT};
use super::playlist_menu::Menu;
use super::*;
use crate::create::{Point, SLOTS, STRIP_DELAY, TEMPO, level_at};
use djsugar_studio::automation::{Ease, thinned};

/// Done to the open automation clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Au {
    Shape(u8),
    /// The rate the next shape swings at, of [`RATES`].
    Rate(u8),
    /// How the line goes on from the point last touched.
    Ease(Ease),
    Drop,
    Flip,
    Back,
    /// Its swing about its middle halved, or grown half again.
    Halve,
    Grow,
    /// The knob it rides.
    Ride(ParamId),
}

/// The rates shapes swing at, in steps to a swing; 0 is once over the clip.
pub(super) const RATES: [(&str, u32); 7] =
    [("Whole clip", 0), ("4 bars", 64), ("1 bar", 16), ("1/2", 8), ("1/4", 4), ("1/8", 2), ("1/16", 1)];

pub(super) const SHAPES: [&str; 12] = [
    "Rise",
    "Fall",
    "Dip",
    "Swell",
    "Sine",
    "Triangle",
    "Saw up",
    "Saw down",
    "Square",
    "Random steps",
    "Random line",
    "Pump",
];

pub(super) const EASES: [(&str, Ease); 9] = [
    ("Straight", Ease::LINE),
    ("Slow start", Ease::Curve(0.6)),
    ("Fast start", Ease::Curve(-0.6)),
    ("S curve", Ease::Smooth(0.5)),
    ("Hold, then jump", Ease::Hold),
    ("4 stairs", Ease::Steps(4)),
    ("8 stairs", Ease::Steps(8)),
    ("2 waves", Ease::Wave(2)),
    ("4 waves", Ease::Wave(4)),
];

/// The most points a shape lays in one clip.
const MOST: u32 = 512;
/// Knob moves are written down as lines within this share of the knob's travel.
const CLOSE: f32 = 0.01;

/// Shape `n` of [`SHAPES`] over a clip of `len` steps, swinging every `rate` steps.
pub(super) fn shape(n: usize, len: u32, rate: u32) -> Vec<Point> {
    let len = len.max(1);
    let count = if rate == 0 || n < 4 { 1 } else { len.div_ceil(rate).min(MOST) };
    let each = if count == 1 { 1.0 } else { rate as f32 / len as f32 };
    let pt = |at: f32, level: f32, ease: Ease| Point { at, level, ease };
    let mut seed = 0x02f6_e2b1_u32.wrapping_mul(len + n as u32 * 77 + rate) | 1;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    // Half a turn of a cosine from one point to the next: round at the top and the bottom.
    let (line, s) = (Ease::LINE, Ease::Wave(1));
    let mut out = Vec::new();
    for k in 0..count {
        let a = k as f32 * each;
        let at = |f: f32| a + f * each;
        match n {
            0 => out.extend([pt(a, 0.1, line), pt(1.0, 1.0, line)]),
            1 => out.extend([pt(a, 1.0, line), pt(1.0, 0.1, line)]),
            2 => out.extend([pt(a, 1.0, line), pt(0.5, 0.2, line), pt(1.0, 1.0, line)]),
            3 => out.extend([pt(a, 0.2, line), pt(0.5, 1.0, line), pt(1.0, 0.2, line)]),
            4 => out.extend([pt(a, 0.0, s), pt(at(0.5), 1.0, s)]),
            5 => out.extend([pt(a, 0.0, line), pt(at(0.5), 1.0, line)]),
            6 => out.extend([pt(a, 0.0, line), pt(at(0.999), 1.0, Ease::Hold)]),
            7 => out.extend([pt(a, 1.0, line), pt(at(0.999), 0.0, Ease::Hold)]),
            8 => out.extend([pt(a, 1.0, Ease::Hold), pt(at(0.5), 0.0, Ease::Hold)]),
            9 => out.push(pt(a, random(), Ease::Hold)),
            10 => out.push(pt(a, random(), s)),
            // Down on the beat and back up, as a sidechained compressor breathes.
            _ => out.extend([pt(a, 0.1, Ease::Curve(-0.5)), pt(at(0.75), 1.0, Ease::Hold)]),
        }
    }
    // Cut at the clip's end, where the swing it is in ends as far as it got.
    if n >= 4 {
        let end = level_at(&out, 1.0);
        out.retain(|q| q.at < 1.0);
        let end = if matches!(n, 4 | 5) && (count as f32 * each - 1.0).abs() < 1e-4 { 0.0 } else { end };
        out.push(pt(1.0, end, line));
    }
    out
}

/// Whether a line in the song turns knob `id`: the tempo has a lane of its own.
fn rides(id: ParamId) -> bool {
    // The engine takes the delay only in a new build.
    id != TEMPO && (id.slot, id.index) != (Slot::Strip, STRIP_DELAY)
}

/// A knob being turned: the value it had last, and its moves as (step, level).
#[derive(Debug)]
struct Moves {
    id: ParamId,
    last: f32,
    made: Vec<(f32, f32)>,
}

/// The knobs turned while they are written down.
#[derive(Debug, Default)]
pub struct Hand {
    moves: Vec<Moves>,
}

impl Create {
    /// What knob `id` of the project is called, with what it belongs to.
    pub(super) fn knob_name(&self, id: ParamId) -> String {
        self.project.knob_label(id).unwrap_or_else(|| "A knob that is gone".into())
    }

    /// Every knob of channel or strip `n` a line can turn, for the list one is picked from.
    pub(super) fn knobs_of(&self, n: u16, channel: bool) -> Vec<ParamId> {
        // A shape's knobs once the channel has one, or they would crowd the list for nothing.
        let shaped = self.project.channels.get(usize::from(n)).is_some_and(|c| !c.shape.is_empty());
        let slots = 0..if channel { 1 + u8::from(shaped) } else { SLOTS as u8 + 1 };
        let slot = |k: u8| match k {
            0 if channel => Slot::Source,
            _ if channel => Slot::Shape,
            0 => Slot::Strip,
            k => Slot::Insert(k - 1),
        };
        let all = slots.flat_map(|k| (0..=u8::MAX).map(move |i| ParamId::new(n, slot(k), i)));
        all.filter(|&id| rides(id) && self.project.knob(id).is_some()).collect()
    }

    /// The knob the next automation clip rides: the one picked, else the open channel's strip's fader.
    pub(super) fn target(&self) -> ParamId {
        let strip = self.project.channels[self.channel].strip;
        self.list.target.unwrap_or(ParamId::new(strip as u16, Slot::Strip, STRIP_GAIN))
    }

    /// An automation clip of the knob picked, `len` steps long, holding what the knob is at now.
    pub(super) fn automation_clip(&self, track: usize, at: u32, len: u32) -> Clip {
        let param = self.target();
        let level = self.project.learned(param).unwrap_or(0.5);
        let points = [0.0, 1.0].map(|at| Point { at, level, ease: Ease::LINE }).to_vec();
        Clip::new(track, at, len, Kind::Automation { param, points })
    }

    /// Puts automation of `id` on the song, over the loop region or four bars from the cursor's, on the first track
    /// with room, and opens it there.
    pub(super) fn automate(&mut self, s: &mut State, id: ParamId) {
        if !rides(id) || self.project.knob(id).is_none() {
            return say(s, format!("{} is not turned by a line in the song", self.knob_name(id)));
        }
        self.edit();
        (self.list.target, self.place) = (Some(id), 2);
        let (at, len) = match self.project.looped {
            Some((a, b)) => (a, b - a),
            None => (self.project.bar_start(self.cursor), 4 * self.project.bar_steps()),
        };
        let track = self.free_track(at, len);
        let c = self.automation_clip(track, at, len);
        self.project.clips.push(c);
        let i = self.project.clips.len() - 1;
        self.choose(vec![i], Some(i));
        self.section = SONG;
        self.show_clip(i);
        say(s, format!("{} follows a line in the song", self.knob_name(id)));
    }

    /// The first track with nothing on it from step `at` for `len`, after the ones that play there.
    pub(super) fn free_track(&self, at: u32, len: u32) -> usize {
        let hit = |t: usize| self.project.clips.iter().any(|c| c.track == t && c.at < at + len && c.at + c.len > at);
        (0..).find(|&t| self.free(t) && !hit(t)).unwrap_or(0)
    }

    /// Scrolls the song so clip `i` is on the screen.
    pub(super) fn show_clip(&mut self, i: usize) {
        let Some(c) = self.project.clips.get(i) else { return };
        let g = self.lanes.r;
        let at = c.at as f32;
        if g.w > 0.0 && !(self.song_x..self.song_x + g.w * 0.7 / self.song_px).contains(&at) {
            self.song_x = (at - g.w * 0.1 / self.song_px).max(0.0);
        }
        let (y, h) = self.track_box(c.track);
        if g.h > 0.0 && (y < g.y || y + h > g.y + g.h) {
            let per = self.list.row / self.lanes.row.max(1.0);
            self.scroll[2] = (self.scroll[2] + (y - g.y - g.h * 0.3) * per).max(0.0);
        }
    }

    /// Where the line of automation clip `i` is drawn.
    fn line_box(&self, i: usize) -> Rect {
        let g = self.lanes;
        let Some(c) = self.project.clips.get(i) else { return Rect::new(0.0, 0.0, 0.0, 0.0) };
        let x = g.r.x + (c.at_ticks() as f32 / STEP as f32 - g.x0) * g.px;
        let (y, h) = self.track_box(c.track);
        playlist_draw::inside(Rect::new(x, y + 2.0, c.len_ticks() as f32 / STEP as f32 * g.px, h - 5.0))
    }

    fn points(&mut self, i: usize) -> Option<&mut Vec<Point>> {
        match &mut self.project.clips.get_mut(i)?.kind {
            Kind::Automation { points, .. } => Some(points),
            _ => None,
        }
    }

    /// The point of automation clip `i`'s line within a finger's reach of (x, y).
    pub(super) fn point_near(&self, i: usize, (x, y): (f32, f32)) -> Option<usize> {
        let b = self.line_box(i);
        let Kind::Automation { points, .. } = &self.project.clips[i].kind else { return None };
        let far = |q: &Point| (b.x + q.at * b.w - x).hypot(b.y + (1.0 - q.level) * b.h - y);
        let near = points.iter().enumerate().min_by(|a, c| far(a.1).total_cmp(&far(c.1)))?;
        (far(near.1) < self.reach(POINT)).then_some(near.0)
    }

    /// A press on the open automation clip's line: the point there, the handle that bends it between two, or a
    /// point put down where nothing is.
    pub(super) fn line_press(&mut self, i: usize, (x, y): (f32, f32)) {
        let b = self.line_box(i);
        let near = self.point_near(i, (x, y));
        let Some(points) = self.points(i).map(|p| p.clone()) else { return };
        let far = |(px, py): (f32, f32)| (px - x).hypot(py - y);
        if let Some(k) = near {
            self.list.point = k;
            self.list.hold = Some(Hold::Point { i, k, from: points[k], fresh: false });
            return;
        }
        let handle = |k: usize| playlist_draw::bend_at(&points, k).map(|q| (b.x + q.0 * b.w, b.y + (1.0 - q.1) * b.h));
        let reach = self.reach(POINT) * 0.8;
        let bend = (0..points.len()).find(|&k| handle(k).is_some_and(|h| far(h) < reach));
        if let Some(k) = bend {
            self.list.point = k;
            self.list.hold = Some(Hold::Bend { i, k, from: points[k] });
            return;
        }
        self.begin();
        self.list.hold = Some(Hold::Draw(i));
        self.draw_point(i, None, (x, y));
    }

    /// Share `at` along clip `i` on the snap: always on one picked, near its lines on AUTO, never with the snap off.
    fn caught(&self, i: usize, at: f32) -> f32 {
        let c = &self.project.clips[i];
        let (from, len) = (c.at_ticks() as f32, c.len_ticks().max(1) as f32);
        let snap = self.move_snap() as f32;
        if snap <= 1.0 {
            return at;
        }
        let tick = from + at * len;
        let line = (tick / snap).round() * snap;
        let near = (line - tick).abs() / STEP as f32 * self.song_px < 6.0;
        if near || self.list.snap != 0 { (line - from) / len } else { at }
    }

    pub(super) fn line_drag(&mut self, hold: Hold, (x, y): (f32, f32)) {
        match hold {
            Hold::Draw(i) => {
                let k = self.list.point;
                let last = self.points(i).and_then(|v| v.get(k)).map(|q| q.at);
                self.draw_point(i, last, (x, y));
            }
            Hold::Point { i, k, from, .. } => {
                let (dx, dy) = (x - self.tap.0, y - self.tap.1);
                if dx.hypot(dy) < 6.0 && !self.touch.lane_edit {
                    return;
                }
                self.begin();
                let b = self.line_box(i);
                let at = self.caught(i, from.at + dx / b.w.max(1.0));
                let Some(points) = self.points(i) else { return };
                let lo = k.checked_sub(1).map_or(0.0, |n| points[n].at);
                let hi = points.get(k + 1).map_or(1.0, |q| q.at);
                let Some(q) = points.get_mut(k) else { return };
                q.at = at.clamp(lo, hi);
                q.level = (from.level - dy / b.h.max(1.0)).clamp(0.0, 1.0);
            }
            Hold::Bend { i, k, from } => {
                self.begin();
                let dy = self.tap.1 - y;
                let Some(points) = self.points(i) else { return };
                let up = points.get(k + 1).is_some_and(|n| n.level >= from.level);
                let Some(q) = points.get_mut(k) else { return };
                // Pulled up, the line's middle goes up: early on a rise, late on a fall.
                let by = if up { -dy } else { dy } / 60.0;
                let more = |n: u8| (f32::from(n) + (dy / 14.0).round()).clamp(1.0, 64.0) as u8;
                q.ease = match from.ease {
                    Ease::Curve(t) => Ease::Curve((t + by).clamp(-0.98, 0.98)),
                    Ease::Smooth(t) => Ease::Smooth((t + dy / 60.0).clamp(-0.98, 0.98)),
                    Ease::Steps(n) => Ease::Steps(more(n)),
                    Ease::Wave(n) => Ease::Wave(more(n)),
                    Ease::Hold => Ease::Hold,
                };
            }
            _ => {}
        }
    }

    /// A point of the automation clip `i` put under (x, y), replacing those the finger went over since the one it put
    /// down before, at `last`.
    fn draw_point(&mut self, i: usize, last: Option<f32>, (x, y): (f32, f32)) {
        let b = self.line_box(i);
        let at = ((x - b.x) / b.w.max(1.0)).clamp(0.0, 1.0);
        let level = (1.0 - (y - b.y) / b.h.max(1.0)).clamp(0.0, 1.0);
        let near = 3.0 / b.w.max(1.0);
        let Some(points) = self.points(i) else { return };
        // The first and last points stay at the clip's ends, so a line is never lost off them.
        let ease = points.iter().rev().find(|q| q.at <= at).map_or(Ease::LINE, |q| q.ease);
        let last = last.unwrap_or(at);
        let over = |q: &Point| q.at > last.min(at) && q.at < last.max(at);
        points.retain(|q| (q.at - at).abs() > near && !over(q));
        let k = points.partition_point(|q| q.at < at);
        points.insert(k, Point { at, level, ease });
        self.list.point = k;
    }

    /// A line drawn by hand keeps only the points it needs.
    pub(super) fn line_drawn(&mut self, i: usize) {
        let Some(points) = self.points(i) else { return };
        if points.len() < 8 || points.iter().any(|q| q.ease != Ease::LINE) {
            return;
        }
        let all: Vec<(f32, f32)> = points.iter().map(|q| (q.at, q.level)).collect();
        *points = thinned(&all, CLOSE).into_iter().map(|(at, level)| Point { at, level, ease: Ease::LINE }).collect();
        self.list.point = 0;
    }

    pub(super) fn auto_do(&mut self, a: Au) {
        if let Au::Rate(n) = a {
            self.list.rate = usize::from(n) % RATES.len();
            return self.open_menu(Menu::Shape, self.list.menu_at);
        }
        let v = self.chosen_clips();
        let lines: Vec<usize> = v
            .into_iter()
            .filter(|&i| matches!(self.project.clips.get(i).map(|c| &c.kind), Some(Kind::Automation { .. })))
            .collect();
        if lines.is_empty() {
            return;
        }
        self.edit();
        let (rate, point) = (RATES[self.list.rate].1, self.list.point);
        for i in lines {
            let len = self.project.clips[i].len;
            let Kind::Automation { param, points } = &mut self.project.clips[i].kind else { continue };
            let (lo, hi) = points.iter().fold((1.0f32, 0.0f32), |(l, h), q| (l.min(q.level), h.max(q.level)));
            let scale = |points: &mut Vec<Point>, by: f32| {
                let mid = (lo + hi) * 0.5;
                points.iter_mut().for_each(|q| q.level = (mid + (q.level - mid) * by).clamp(0.0, 1.0));
            };
            match a {
                Au::Shape(n) => *points = shape(usize::from(n), len, rate),
                Au::Ease(e) => {
                    if let Some(q) = points.get_mut(point) {
                        q.ease = e;
                    }
                }
                Au::Drop if points.len() > 1 && point < points.len() => {
                    points.remove(point);
                }
                Au::Flip => points.iter_mut().for_each(|q| q.level = 1.0 - q.level),
                Au::Back => reverse(points),
                Au::Halve => scale(points, 0.5),
                Au::Grow => scale(points, 1.5),
                Au::Ride(id) => *param = id,
                Au::Drop | Au::Rate(_) => {}
            }
        }
        if let Au::Ride(id) = a {
            self.list.target = Some(id);
        }
    }

    /// Knob `id` was turned, by hand or from a controller: the one the next automation is offered for.
    pub(super) fn turned(&mut self, id: ParamId) {
        if !rides(id) {
            return;
        }
        self.list.touched = Some(id);
        let last = self.project.learned(id).unwrap_or(0.0);
        if !self.list.auto.moves.iter().any(|m| m.id == id) {
            self.list.auto.moves.push(Moves { id, last, made: Vec::new() });
        }
    }

    /// While the song plays with REC on, notes where each knob touched is; once it stops, or REC does, writes the
    /// moves into the song as lines.
    pub(super) fn auto_tick(&mut self) {
        if self.list.auto.moves.is_empty() {
            return;
        }
        let at = self.playhead().filter(|_| self.takes_knobs() && self.song && !self.launch);
        let Some(at) = at else {
            let done = std::mem::take(&mut self.list.auto.moves);
            return self.write_moves(done);
        };
        let p = &self.project;
        // Back round the loop: what was turned the last time round is written first.
        let back = |m: &Moves| m.made.last().is_some_and(|l| l.0 > at);
        if self.list.auto.moves.iter().any(back) {
            let moves = self.list.auto.moves.iter_mut();
            let done = moves.map(|m| Moves { made: std::mem::take(&mut m.made), ..*m }).collect();
            return self.write_moves(done);
        }
        for m in &mut self.list.auto.moves {
            let v = p.learned(m.id).unwrap_or(m.last);
            if v == m.last {
                continue;
            }
            // Held until now, so the line stays level and then moves.
            if m.made.last().is_none_or(|l| at - l.0 > 1.5) {
                m.made.push((at - 0.1f32.min(at), m.last));
            }
            m.made.push((at, v));
            m.last = v;
        }
    }

    /// Writes each knob's moves over the automation it has there, else on a clip of their own.
    fn write_moves(&mut self, done: Vec<Moves>) {
        for Moves { id, made: moves, .. } in done {
            let (Some(first), Some(last)) = (moves.first().copied(), moves.last().copied()) else { continue };
            self.edit();
            let rides = |c: &Clip| {
                let here = c.at as f32 <= first.0 && (c.at + c.len) as f32 >= last.0;
                here && matches!(&c.kind, Kind::Automation { param, .. } if *param == id)
            };
            let i = self.project.clips.iter().position(rides).unwrap_or_else(|| {
                let bar = self.project.bar_steps().max(1);
                let from = self.project.bar_start(first.0 as u32);
                let len = ((last.0.ceil() as u32).max(from + 1) - from).div_ceil(bar) * bar;
                let track = self.free_track(from, len);
                self.project.clips.push(Clip::new(
                    track,
                    from,
                    len,
                    Kind::Automation { param: id, points: Vec::new() },
                ));
                self.project.clips.len() - 1
            });
            let c = &mut self.project.clips[i];
            let (at, len) = (c.at as f32, c.len.max(1) as f32);
            let share = |t: f32| ((t - at) / len).clamp(0.0, 1.0);
            let Kind::Automation { points, .. } = &mut c.kind else { continue };
            points.retain(|q| q.at < share(first.0) || q.at > share(last.0));
            let k = points.partition_point(|q| q.at < share(first.0));
            let new = thinned(&moves, CLOSE);
            points.splice(k..k, new.into_iter().map(|(t, level)| Point { at: share(t), level, ease: Ease::LINE }));
        }
    }
}

/// The line played from its end to its start, each stretch bent the other way round.
fn reverse(points: &mut [Point]) {
    let eases: Vec<Ease> = points.iter().map(|q| q.ease).collect();
    points.reverse();
    let n = points.len();
    for (k, q) in points.iter_mut().enumerate() {
        q.at = 1.0 - q.at;
        q.ease = match n.checked_sub(k + 2).map(|j| eases[j]) {
            Some(Ease::Curve(t)) => Ease::Curve(-t),
            Some(e) => e,
            None => Ease::LINE,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_swing_at_their_rate_and_end_with_the_clip() {
        for (n, name) in SHAPES.iter().enumerate() {
            for (len, rate) in [(64, 0), (64, 16), (60, 16), (16, 1), (1, 64), (100_000, 1)] {
                let v = shape(n, len, rate);
                assert!(v.len() >= 2 && v.len() <= 2 * MOST as usize + 1, "{name} {len} {rate}: {}", v.len());
                assert!(v.windows(2).all(|w| w[0].at <= w[1].at), "{name} in order");
                assert!(v[0].at == 0.0 && v[v.len() - 1].at == 1.0, "{name} from end to end");
                assert!(v.iter().all(|q| (0.0..=1.0).contains(&q.level)));
            }
        }
        let sine = shape(4, 64, 16);
        let at = |f: f32| level_at(&sine, f);
        assert!((at(0.0625) - 0.5).abs() < 0.01 && at(0.115) > 0.97, "round at the top: {sine:?}");
        assert!(at(0.0) < 0.01 && at(0.125) > 0.99 && at(0.25) < 0.01 && at(0.375) > 0.99, "four swings: {sine:?}");
    }

    #[test]
    fn a_line_reversed_twice_is_the_line_it_was() {
        let was = vec![
            Point { at: 0.0, level: 0.2, ease: Ease::Curve(0.5) },
            Point { at: 0.25, level: 0.9, ease: Ease::Wave(3) },
            Point { at: 1.0, level: 0.4, ease: Ease::LINE },
        ];
        let mut v = was.clone();
        reverse(&mut v);
        assert_eq!((v[0].level, v[1].at), (0.4, 0.75));
        for f in [0.1, 0.8, 0.9] {
            if f > 0.75 {
                assert!((level_at(&v, f) - level_at(&was, 1.0 - f)).abs() < 1e-4, "the bend is heard backwards at {f}");
            }
        }
        reverse(&mut v);
        assert_eq!(v, was);
    }
}
