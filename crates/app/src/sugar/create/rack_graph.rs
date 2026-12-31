//! The graph editor under the rack: one thing about every step and note of the open channel as bars, each under where
//! it plays, drawn over with a finger or shaped all at once. Which things there are is [`Lane`]'s to say.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::rack::Rk;
use super::rack_steps::{self as steps, Lane, throw};
use super::{BODY, Cr, Create, LABEL, SMALL, TOUCH, chip, fade, hit, kit, say};
use crate::create::{Hit, Note, Pattern, STEP, look};
use crate::state::{State, Target};

/// From this wide each lane has its own button; under it one goes through them all.
const LANES_WIDE: f32 = 900.0;

/// One bar of the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    /// A step that is on.
    Step(usize),
    /// A note of the piano roll, by its place in the channel's list.
    Note(usize),
}

/// The key the graph's pitch lane has in its middle for channel `c`'s notes: the C nearest most of them.
pub fn middle(p: &Pattern, c: usize) -> u8 {
    let mut keys: Vec<u8> = p.notes[c].iter().map(|n| n.pitch).collect();
    keys.sort_unstable();
    keys.get(keys.len() / 2).map_or(60, |k| (k + 6) / 12 * 12)
}

/// Channel `c`'s bars from left to right, and the step each stands at: where it is heard, or for the lane that moves it
/// from there, the step it belongs to.
pub fn bars(p: &Pattern, c: usize, l: Lane) -> Vec<(Bar, f32)> {
    let span = steps::span(p, c);
    let on = (0..span).filter(|&k| p.steps[c][k] > 0).map(|k| (Bar::Step(k), k as f32));
    // With a loop of its own, what lies past it never plays.
    let end = if span < p.len as usize { span as u32 * STEP } else { u32::MAX };
    let at = |n: &Note| match l {
        Lane::Shift => nearest(n.at).min(p.len - 1) as f32,
        _ => n.at as f32 / STEP as f32,
    };
    let notes = p.notes[c].iter().enumerate().filter(|(_, n)| n.at < end);
    let mut all: Vec<_> = on.chain(notes.map(|(i, n)| (Bar::Note(i), at(n)))).collect();
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    all
}

/// The step a tick is nearest to.
fn nearest(at: u32) -> u32 {
    (at + STEP / 2) / STEP
}

/// A bar's velocity and all else about it, as a step has them; pitches are counted from `mid`.
fn read(p: &Pattern, c: usize, mid: u8, b: Bar) -> (u8, Hit) {
    match b {
        Bar::Step(k) => (p.steps[c][k], p.hit(c, k)),
        Bar::Note(i) => {
            let n = &p.notes[c][i];
            let h = Hit {
                pan: n.pan,
                fine: n.fine,
                pitch: (i16::from(n.pitch) - i16::from(mid)).clamp(-127, 127) as i8,
                shift: (i64::from(n.at) - i64::from(nearest(n.at) * STEP)) as i8,
                modulation: n.modulation,
                mod_y: n.mod_y,
                chance: n.chance,
                release: n.release,
            };
            (n.vel, h)
        }
    }
}

/// Lane `l` of a bar, 0 to 1.
fn get(p: &Pattern, c: usize, mid: u8, l: Lane, b: Bar) -> f32 {
    let (vel, h) = read(p, c, mid, b);
    l.get(vel, &h)
}

fn put(p: &mut Pattern, c: usize, mid: u8, l: Lane, b: Bar, u: f32) {
    let (mut vel, mut h) = read(p, c, mid, b);
    l.set(&mut vel, &mut h, u);
    match b {
        Bar::Step(k) => {
            p.steps[c][k] = vel;
            if h != p.hit(c, k) {
                *p.hit_mut(c, k) = h;
            }
        }
        Bar::Note(i) => {
            let end = p.len * STEP - 1;
            let n = &mut p.notes[c][i];
            (n.vel, n.pan, n.fine, n.chance) = (vel, h.pan, h.fine, h.chance);
            (n.modulation, n.mod_y, n.release) = (h.modulation, h.mod_y, h.release);
            match l {
                Lane::Pitch => n.pitch = (i16::from(mid) + i16::from(h.pitch)).clamp(0, 127) as u8,
                // No further than halfway: past that it would belong to the step beside.
                Lane::Shift => {
                    let half = STEP as i32 / 2;
                    let by = i32::from(h.shift).clamp(-half, half - 1);
                    n.at = (nearest(n.at) * STEP).saturating_add_signed(by).min(end);
                }
                _ => {}
            }
        }
    }
}

/// Notes moved in time stand in order again.
fn settle(p: &mut Pattern, c: usize, l: Lane) {
    if l == Lane::Shift {
        p.notes[c].sort_by_key(|n| (n.at, n.pitch));
    }
}

/// Lane `l` of channel `c` drawn from (step, value) `a` to `z`: every bar between them takes the line's value, one
/// drawn over in a repeat of a shorter loop too.
pub fn draw(p: &mut Pattern, c: usize, mid: u8, l: Lane, a: (f32, f32), z: (f32, f32)) {
    let last = z.1;
    let (a, z) = if a.0 <= z.0 { (a, z) } else { (z, a) };
    let (span, w) = (steps::span(p, c) as f32, z.0 - a.0);
    for (b, own) in bars(p, c, l) {
        let again = (0..).map(|r| own + r as f32 * span).take_while(|x| *x < p.len as f32);
        let under: Vec<f32> = again.filter(|&x| x <= z.0 && a.0 < x + 1.0).collect();
        if let Some(x) = under.last() {
            let u = if w > 1.0 { a.1 + (z.1 - a.1) * ((x + 0.5 - a.0) / w).clamp(0.0, 1.0) } else { last };
            put(p, c, mid, l, b, u);
        }
    }
    settle(p, c, l);
}

/// What a tap over the graph does to its whole lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    /// Back to what a step starts with.
    Reset,
    /// A straight line from the first to the last.
    Ramp,
    /// Each nudged up or down a little, from a seed.
    Vary(u32),
    /// Further from where the lane is plain, or nearer to it.
    More,
    Less,
    /// High for low, and the last for the first.
    Flip,
    Back,
    /// Up on the beat and down off it.
    Accent,
    /// A wave a bar long, or by how often it was asked for, a half or a beat.
    Wave(u32),
}

/// The tools over the graph, in the order they stand.
pub const SWEEPS: [(&str, Sweep); 9] = [
    ("Reset", Sweep::Reset),
    ("Ramp", Sweep::Ramp),
    ("Vary", Sweep::Vary(0)),
    ("More", Sweep::More),
    ("Less", Sweep::Less),
    ("Flip", Sweep::Flip),
    ("Reverse", Sweep::Back),
    ("Accent", Sweep::Accent),
    ("Wave", Sweep::Wave(0)),
];

/// Runs `w` over lane `l` of channel `c`.
pub fn sweep(p: &mut Pattern, c: usize, mid: u8, l: Lane, w: Sweep) {
    let all: Vec<(Bar, f32, f32)> = bars(p, c, l).into_iter().map(|(b, x)| (b, x, get(p, c, mid, l, b))).collect();
    let (Some(&(_, a, from)), Some(&(_, z, to))) = (all.first(), all.last()) else { return };
    let plain = if l.centred() { 0.5 } else { 0.0 };
    for (n, &(b, x, u)) in all.iter().enumerate() {
        let beat = (x + 0.25).rem_euclid(steps::BEAT as f32) < 0.5;
        let to = match w {
            Sweep::Reset => l.plain(),
            Sweep::Ramp => from + (to - from) * (x - a) / (z - a).max(1e-3),
            Sweep::Vary(seed) => u + (throw(seed, n) - 0.5) * 0.3,
            Sweep::More => plain + (u - plain) * 1.2,
            Sweep::Less => plain + (u - plain) / 1.2,
            Sweep::Flip => 1.0 - u,
            Sweep::Back => all[all.len() - 1 - n].2,
            Sweep::Accent => u + if beat { 0.1 } else { -0.1 },
            Sweep::Wave(k) => {
                let long = [16.0, 8.0, 4.0][k as usize % 3];
                0.5 + 0.4 * (std::f32::consts::TAU * x / long).sin()
            }
        };
        put(p, c, mid, l, b, to);
    }
    settle(p, c, l);
}

/// A lane kept: where each of its bars stood and its value.
pub type Line = Vec<(f32, f32)>;

pub fn copy(p: &Pattern, c: usize, mid: u8, l: Lane) -> Line {
    bars(p, c, l).into_iter().map(|(b, x)| (x, get(p, c, mid, l, b))).collect()
}

/// Puts a kept line on lane `l`: every bar takes the value that stood nearest to it.
pub fn paste(p: &mut Pattern, c: usize, mid: u8, l: Lane, line: &Line) {
    for (b, x) in bars(p, c, l) {
        let far = |q: &&(f32, f32)| (q.0 - x).abs();
        if let Some(&(_, u)) = line.iter().min_by(|a, b| far(a).total_cmp(&far(b))) {
            put(p, c, mid, l, b, u);
        }
    }
    settle(p, c, l);
}

/// The editor's own state, past the lane shown.
#[derive(Debug)]
pub(super) struct Graph {
    /// The page of tools, where not all of them fit, and how many there were when last drawn.
    page: usize,
    pages: usize,
    line: Option<Line>,
    /// The key in the middle of the pitch lane: it stays while a finger draws.
    pub(super) mid: u8,
}

impl Graph {
    /// Whether there is a line to paste.
    pub(super) fn kept(&self) -> bool {
        self.line.is_some()
    }
}

impl Default for Graph {
    fn default() -> Self {
        Graph { page: 0, pages: 1, line: None, mid: 60 }
    }
}

impl Create {
    pub(super) fn graph_turn(&mut self) {
        self.rack.plot.page = (self.rack.plot.page + 1) % self.rack.plot.pages.max(1);
    }

    /// The open channel's lane kept, or a kept one put on it.
    pub(super) fn graph_line(&mut self, s: &mut State, put: bool) {
        let (c, l, mid) = (self.channel, self.rack.lane, self.rack.plot.mid);
        let name = Lane::ALL.iter().find(|x| x.1 == l).map_or("", |x| x.0);
        let pat = &mut self.project.patterns[self.pattern];
        if !put {
            let line = copy(pat, c, mid, l);
            let what = if line.is_empty() {
                "Put steps or notes on this channel first".into()
            } else {
                self.rack.plot.line = Some(line);
                format!("Copied the {} line: paste it on any lane or channel", name.to_lowercase())
            };
            say(s, what);
        } else if let Some(line) = &self.rack.plot.line {
            paste(pat, c, mid, l, line);
        }
    }

    pub(super) fn graph_sweep(&mut self, n: u8) {
        self.rack.seed += 1;
        let (seed, mid) = (self.rack.seed, self.rack.plot.mid);
        let w = match SWEEPS[usize::from(n) % SWEEPS.len()].1 {
            Sweep::Vary(_) => Sweep::Vary(seed),
            Sweep::Wave(_) => Sweep::Wave(seed),
            w => w,
        };
        sweep(&mut self.project.patterns[self.pattern], self.channel, mid, self.rack.lane, w);
    }

    /// The step and value under a point of the graph editor.
    pub(super) fn graph_at(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let (from, to) = self.rack.seen;
        let b = self.rack.bars;
        let k = ((x - self.rack.x0) / self.rack.cell.max(1.0)).clamp(from as f32, to as f32 - 0.01);
        (k, (1.0 - (y - b.y - 6.0) / (b.h - 12.0).max(1.0)).clamp(0.0, 1.0))
    }

    pub(super) fn graph_draw(&mut self, a: (f32, f32), z: (f32, f32)) {
        let (c, lane, mid) = (self.channel, self.rack.lane, self.rack.plot.mid);
        draw(&mut self.project.patterns[self.pattern], c, mid, lane, a, z);
    }

    /// The lanes and the tools over the graph, on as many pages as they take.
    fn graph_tools(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let lane = self.rack.lane;
        let at = Lane::ALL.iter().position(|l| l.1 == lane).unwrap_or(0);
        let mut items: Vec<(&str, bool, Rk)> = match r.w >= LANES_WIDE {
            true => Lane::ALL.iter().zip(0..).map(|((name, l), n)| (*name, *l == lane, Rk::Lane(n))).collect(),
            false => vec![(Lane::ALL[at].0, true, Rk::Lane((at + 1) as u8))],
        };
        let kept = items.len();
        items.extend(SWEEPS.iter().zip(0..).map(|((name, _), n)| (*name, false, Rk::Sweep(n))));
        items
            .extend([("Copy line", false, Rk::CopyLine), ("Paste line", self.rack.plot.line.is_some(), Rk::PasteLine)]);
        let width = |p: &Painter, name: &str| (p.text_width(LABEL, name) + 20.0).max(TOUCH) + kit::S1;
        let mut x = r.x + kit::S1;
        let mut place = |p: &mut Painter, s: &mut State, (name, on, t): (&str, bool, Rk), gap: f32| {
            let w = width(p, name);
            x += gap;
            chip(p, s, Rect::new(x, r.y + kit::S1, w - kit::S1, TOUCH), name, on, Cr::Rack(t));
            x += w;
        };
        // The lanes stand still; the tools turn over in the room beside them.
        let (lanes, tools) = items.split_at(kept);
        let lanes_w = lanes.iter().map(|i| width(p, i.0)).sum::<f32>() + kit::S2;
        let room = r.w - kit::S1 - lanes_w;
        let all: f32 = tools.iter().map(|i| width(p, i.0)).sum();
        let turn = if all > room { width(p, ">") } else { 0.0 };
        let mut pages: Vec<Vec<(&str, bool, Rk)>> = vec![Vec::new()];
        let mut left = room - turn;
        for &i in tools {
            let w = width(p, i.0);
            if w > left && pages.last().is_some_and(|l| !l.is_empty()) {
                pages.push(Vec::new());
                left = room - turn;
            }
            left -= w;
            if let Some(l) = pages.last_mut() {
                l.push(i);
            }
        }
        let g = &mut self.rack.plot;
        g.pages = pages.len();
        g.page %= g.pages;
        lanes.iter().for_each(|&i| place(p, s, i, 0.0));
        for (n, &i) in pages[g.page].iter().enumerate() {
            place(p, s, i, if n == 0 { kit::S2 } else { 0.0 });
        }
        if pages.len() > 1 {
            place(p, s, (">", false, Rk::MoreTools), 0.0);
        }
    }

    /// The graph editor: its lanes over the open channel's steps and notes as bars, each under where it plays.
    pub(super) fn graph_editor(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, r.w, 1.0, 0.0, kit::LINE);
        self.graph_tools(p, s, r);
        let (left, ..) = Self::left(self.bars.areas[0].w);
        let (c, tint, lane) = (self.channel, self.tint(self.channel), self.rack.lane);
        let top = r.y + TOUCH + kit::S2;
        let (x0, cell, (from, to)) = (self.rack.x0, self.rack.cell, self.rack.seen);
        let v = Rect::new(x0 + from as f32 * cell, top, (to - from) as f32 * cell, r.y + r.h - top - kit::S1);
        self.rack.bars = v;
        p.rect(v.x, v.y, v.w, v.h, kit::R1, look::GROUND);
        let (y0, room) = (v.y + 6.0, v.h - 12.0);
        for k in (from..to).filter(|k| k % steps::BEAT == 0) {
            p.rect(x0 + k as f32 * cell, v.y, 1.0, v.h, 0.0, look::BEAT);
        }
        if lane.centred() {
            p.rect(v.x, y0 + room * 0.5, v.w, 1.0, 0.0, look::BEAT);
        }
        let pat = &self.project.patterns[self.pattern];
        let drawn = self.rack.drawn_at();
        if drawn.is_none() {
            self.rack.plot.mid = middle(pat, c);
        }
        let mid = self.rack.plot.mid;
        let (all, span) = (bars(pat, c, lane), steps::span(pat, c) as f32);
        let mut said = None;
        let w = (cell - 8.0).min(28.0);
        for &(b, own) in &all {
            let (vel, h) = read(pat, c, mid, b);
            let u = lane.get(vel, &h);
            let (hi, lo) = if lane.centred() { (u.max(0.5), u.min(0.5)) } else { (u, 0.0) };
            let (a, z) = (y0 + room * (1.0 - hi), y0 + room * (1.0 - lo));
            for x in (0..).map(|n| own + n as f32 * span).take_while(|x| *x < pat.len as f32) {
                if x < from as f32 - 0.5 || x + 0.5 > to as f32 {
                    continue;
                }
                let bx = x0 + x * cell + (cell - w) * 0.5;
                let ink = if x < span { tint } else { look::mix(tint, kit::INK1, 0.55) };
                p.rect(bx, a, w, (z - a).max(2.0), 2.0, fade(ink, 0x70));
                let tip = if lane.centred() && u < 0.5 { z } else { a };
                p.rect(bx, tip - 1.5, w, 3.0, 1.5, look::mix(ink, look::HEAD, 0.35));
                if drawn.is_some_and(|at| (x..x + 1.0).contains(&at)) {
                    said = Some(match (lane, b) {
                        (Lane::Pitch, Bar::Note(i)) => look::name(pat.notes[c][i].pitch),
                        _ => lane.text(vel, &h),
                    });
                }
            }
        }
        if all.is_empty() {
            let small = Style { colour: kit::TEXT2, ..BODY };
            kit::centred(p, v, small, "Put steps or notes on this channel, then draw over them here");
        }
        // The channel drawn, and the value under the finger.
        let name = &self.project.channels[c].name;
        let word = Lane::ALL.iter().find(|l| l.1 == lane).map_or("", |l| l.0);
        p.text_in(r.x + 10.0, v.y + 16.0, left - 14.0, Style { weight: Weight::Bold, ..BODY }, name);
        p.text_in(r.x + 10.0, v.y + 32.0, left - 14.0, SMALL, said.as_deref().unwrap_or(word));
        hit(s, v, Target::Create(Cr::Rack(Rk::Bars)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::Project;

    /// A pattern with steps on channel 0 and notes on channel 4.
    fn pattern() -> Pattern {
        let mut p = Project::default().patterns.swap_remove(0);
        p.steps[0].fill(0);
        [0, 4, 8, 12].iter().for_each(|&k| p.steps[0][k] = 90);
        p.steps[4].fill(0);
        p.notes[4] =
            vec![Note::new(0, 24, 36, 90), Note::new(3 * STEP + 2, 24, 39, 90), Note::new(8 * STEP, 24, 43, 90)];
        p
    }

    fn vels(p: &Pattern) -> Vec<u8> {
        p.steps[0].iter().copied().filter(|&v| v > 0).collect()
    }

    #[test]
    fn a_line_drawn_sets_steps_and_notes_alike() {
        let mut p = pattern();
        draw(&mut p, 0, 60, Lane::Velocity, (0.0, 0.0), (15.9, 1.0));
        assert!(vels(&p).windows(2).all(|w| w[0] < w[1]) && vels(&p).len() == 4, "{:?}", vels(&p));
        draw(&mut p, 0, 60, Lane::Pan, (4.5, 0.0), (4.6, 0.0));
        assert_eq!((p.hit(0, 4).pan, p.hit(0, 8).pan), (-64, 0));
        let mid = middle(&p, 4);
        assert_eq!(mid, 36, "the C nearest the notes");
        draw(&mut p, 4, mid, Lane::Velocity, (15.9, 1.0), (0.0, 0.0));
        let v: Vec<u8> = p.notes[4].iter().map(|n| n.vel).collect();
        assert!(v.windows(2).all(|w| w[0] < w[1]), "{v:?}");
        draw(&mut p, 4, mid, Lane::Pitch, (3.2, 1.0), (3.2, 1.0));
        assert_eq!(p.notes[4].iter().map(|n| n.pitch).collect::<Vec<_>>(), [36, 60, 43], "only the one under it");
        draw(&mut p, 4, mid, Lane::Shift, (8.5, 0.0), (8.5, 0.0));
        assert_eq!(p.notes[4][2].at, 8 * STEP - STEP / 2, "early by half a step");
        draw(&mut p, 4, mid, Lane::Shift, (8.5, 0.5), (8.5, 0.5));
        assert_eq!(p.notes[4][2].at, 8 * STEP, "and still the ninth step's");
    }

    #[test]
    fn a_repeat_of_a_short_loop_draws_on_what_it_repeats() {
        let mut p = pattern();
        steps::set_span(&mut p, 0, 6);
        p.steps[0][10] = 77;
        draw(&mut p, 0, 60, Lane::Velocity, (10.5, 1.0), (10.5, 1.0));
        assert_eq!((p.steps[0][4], p.steps[0][10]), (127, 77), "step 11 stands for the fifth");
    }

    #[test]
    fn sweeps_shape_the_whole_lane() {
        let run = |l: Lane, w: Sweep| {
            let mut p = pattern();
            draw(&mut p, 0, 60, Lane::Velocity, (0.0, 0.2), (15.9, 0.8));
            draw(&mut p, 0, 60, Lane::Pan, (8.0, 0.75), (8.0, 0.75));
            sweep(&mut p, 0, 60, l, w);
            p
        };
        let was = vels(&run(Lane::Pan, Sweep::Reset));
        assert_eq!(run(Lane::Pan, Sweep::Reset).hit(0, 8).pan, 0);
        assert_eq!(run(Lane::Pan, Sweep::Flip).hit(0, 8).pan, -32);
        let more = vels(&run(Lane::Velocity, Sweep::More));
        assert!(more.iter().zip(&was).all(|(a, b)| a > b) && vels(&run(Lane::Velocity, Sweep::Less)) < was);
        let back = vels(&run(Lane::Velocity, Sweep::Back));
        assert!(back.iter().rev().eq(&was), "{back:?} for {was:?}");
        assert!(vels(&run(Lane::Velocity, Sweep::Accent)).iter().zip(&was).all(|(a, b)| a > b), "all on the beat");
        assert_ne!(vels(&run(Lane::Velocity, Sweep::Vary(3))), was);
        let wave = run(Lane::Pan, Sweep::Wave(0));
        assert!(wave.hit(0, 4).pan > 40 && wave.hit(0, 12).pan < -40);
        let mut p = pattern();
        p.hit_mut(0, 12).pitch = 12;
        sweep(&mut p, 0, 60, Lane::Pitch, Sweep::Ramp);
        assert_eq!([0, 4, 8, 12].map(|k| p.hit(0, k).pitch), [0, 4, 8, 12]);
    }

    #[test]
    fn a_line_copied_goes_on_another_lane_and_channel() {
        let mut p = pattern();
        draw(&mut p, 0, 60, Lane::Velocity, (0.0, 0.0), (15.9, 1.0));
        let line = copy(&p, 0, 60, Lane::Velocity);
        paste(&mut p, 4, 36, Lane::Pan, &line);
        let pans: Vec<i8> = p.notes[4].iter().map(|n| n.pan).collect();
        assert!(pans[0] < pans[1] && pans[1] < pans[2], "{pans:?}");
    }
}
