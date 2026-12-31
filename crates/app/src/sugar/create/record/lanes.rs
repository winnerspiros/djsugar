//! The takes of a performance in lanes under the song, on its own grid: swept across, a take plays there; its lane
//! touched, it plays that piece; an edge between two takes is pulled; a take is heard alone, or the comp made of
//! them written out as one sound.

use std::path::Path;
use std::sync::{Arc, Mutex};

use djsugar_studio::Sample;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::kit::{self, Icon, Look, TOUCH};

use super::super::playlist_wave;
use super::super::{Cr, Create, Grid, SONG, hit, say};
use super::Rc;
use crate::create::look;
use crate::create::takes::{Part, Stack, flat};
use crate::create::{Clip, Kind, Project, STEP};
use crate::state::{State, Target};
use crate::sugar::fade;

/// What a press on the lanes touched, a take by its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ln {
    /// Swept, tapped, or an edge in it pulled.
    Sweep(u8),
    /// Its name: all of it plays.
    All(u8),
    /// Heard alone while it lasts, the comp left as it is.
    Hear(u8),
    /// Taken away, once asked twice.
    Drop(u8),
    /// The comp written out as one sound, a take of its own.
    Flat,
    More,
}

/// A lane's height, and the row of what is done to them all.
const ROW: f32 = TOUCH;
const HEAD: f32 = TOUCH;
/// Names from this wide have a button of their own to take each away.
const WIDE: f32 = 3.0 * TOUCH - 8.0;
/// How near an edge a finger takes it.
const NEAR: f32 = 14.0;

/// A finger on a lane: the take, the tick it came down at, and the clips and the one chosen as they were.
#[derive(Debug)]
struct Sweep {
    take: usize,
    /// The edge pulled, if one was under it.
    edge: Option<u32>,
    clips: Vec<Clip>,
    clip: usize,
    from: u32,
    moved: bool,
}

type Writing = Arc<Mutex<Option<Result<std::path::PathBuf, String>>>>;

#[derive(Debug, Default)]
pub struct Lanes {
    pub open: bool,
    /// The first lane shown.
    first: usize,
    /// The take heard alone.
    pub alone: Option<usize>,
    sweep: Option<Sweep>,
    /// The take to be taken away if asked again.
    sure: Option<usize>,
    writing: Option<(Stack, Writing)>,
}

impl Lanes {
    /// Takes of the performance clip `clip` is of were just made: they are shown, all of them heard.
    pub fn show(&mut self) {
        (self.open, self.alone, self.sure, self.first) = (true, None, None, 0);
    }

    /// Whether a finger is on them: what they were is put back at every move of it.
    pub fn held(&self) -> bool {
        self.sweep.is_some()
    }

    pub fn busy(&self) -> bool {
        self.writing.is_some()
    }

    /// The song with the take heard alone in place of its comp; none when there is none, or it is gone.
    pub fn solo(&self, p: &Project, clip: Option<usize>) -> Option<Project> {
        let (take, i) = (self.alone.filter(|_| self.open)?, clip?);
        let s = p.stack(i).filter(|s| take < s.takes.len())?;
        let mut p = p.clone();
        p.comp_take(i, take, (s.from, s.to));
        Some(p)
    }
}

/// The span swept from tick `from` to `to`, out to the snap on both sides.
fn swept(from: u32, to: u32, snap: u32) -> (u32, u32) {
    let snap = snap.max(1);
    let (a, b) = (from.min(to) / snap * snap, from.max(to).div_ceil(snap) * snap);
    (a, b.max(a + snap))
}

impl Create {
    /// The takes the lanes show: those of the chosen clip.
    fn stacked(&self) -> Option<Stack> {
        self.project.stack(self.clip?)
    }

    /// Whether there are takes to choose from at the chosen clip.
    pub(in super::super) fn has_takes(&self) -> bool {
        self.clip.and_then(|i| self.project.clips.get(i)).is_some_and(|c| c.takes.len() > 1)
    }

    pub(super) fn lanes_show(&mut self, s: &mut State) {
        if self.rec.lanes.open {
            self.rec.lanes = Lanes { writing: self.rec.lanes.writing.take(), ..Lanes::default() };
        } else if let Some(i) = self.clip.filter(|_| self.stacked().is_some()) {
            self.rec.lanes.open = true;
            self.show_clip(i);
        } else {
            say(s, "Choose a sound on the song first, or record one".into());
        }
    }

    pub(super) fn lanes_press(&mut self, s: &mut State, t: Ln) {
        let sure = self.rec.lanes.sure.take();
        let Some(stack) = self.clip.and_then(|i| self.project.stack(i)) else { return };
        let Some(i) = self.clip else { return };
        if !matches!(t, Ln::Hear(_) | Ln::More) && !self.free(self.project.clips[i].track) {
            return say(s, "That track is locked".into());
        }
        let lanes = &mut self.rec.lanes;
        match t {
            Ln::Sweep(k) => {
                let (take, at) = (usize::from(k), self.tick_at(self.tap.0));
                let near = (NEAR / self.lanes.px * STEP as f32) as u32;
                // An edge of what this take plays now, but not the ends of it all.
                let comp = self.project.comp(&stack);
                let edges = comp.iter().filter(|c| c.take == take).flat_map(|c| [c.from, c.to]);
                let inner = edges.filter(|e| *e > stack.from && *e < stack.to && e.abs_diff(at) <= near);
                let edge = inner.min_by_key(|e| e.abs_diff(at));
                let clips = self.project.clips.clone();
                self.rec.lanes.sweep = Some(Sweep { take, edge, clips, clip: i, from: at, moved: false });
            }
            Ln::All(k) => {
                self.edit();
                self.comp_to(i, usize::from(k), (stack.from, stack.to));
            }
            Ln::Hear(k) => {
                let k = usize::from(k);
                lanes.alone = (lanes.alone != Some(k)).then_some(k);
                // It is heard at once, from its start.
                if lanes.alone.is_some() && !self.live.as_ref().is_some_and(|l| l.playing()) {
                    (self.cursor, self.song, self.launch) = (stack.from / STEP, true, false);
                    self.play(s);
                }
            }
            Ln::Drop(k) => {
                let k = usize::from(k);
                if stack.takes.len() < 2 {
                    return say(s, "The only take stays".into());
                }
                if sure != Some(k) {
                    lanes.sure = Some(k);
                    return say(s, format!("Tap again to take away take {}", k + 1));
                }
                lanes.alone = None;
                self.edit();
                self.project.drop_take(i, k);
                self.comp_chosen(&stack, stack.from);
            }
            Ln::Flat => self.lanes_flat(s, stack),
            Ln::More => lanes.first += 1,
        }
    }

    fn tick_at(&self, x: f32) -> u32 {
        (self.lanes.step_at(x).max(0.0) * STEP as f32) as u32
    }

    /// Take `k` plays over `span` of clip `i`'s performance, and a piece of it stays chosen.
    fn comp_to(&mut self, i: usize, k: usize, span: (u32, u32)) {
        let i = self.project.comp_take(i, k, span);
        self.choose(vec![i], Some(i));
        self.rec.lanes.alone = None;
    }

    /// Chooses the piece of performance `s` that plays at `tick`, its clips having changed.
    fn comp_chosen(&mut self, s: &Stack, tick: u32) {
        let here = |c: &Clip| {
            let starts = c.at_ticks().checked_sub(c.offset_ticks()) == Some(s.origin);
            let known = |f: &Path| s.takes.iter().any(|t| t == f);
            starts
                && c.track == s.track
                && (c.at_ticks()..c.end_ticks()).contains(&tick)
                && matches!(&c.kind, Kind::Audio(f) if known(f))
        };
        let i = self.project.clips.iter().position(here);
        self.choose(i.into_iter().collect(), i);
    }

    pub(in super::super) fn lanes_drag(&mut self, x: f32) {
        let (to, snap) = (self.tick_at(x), self.move_snap().max(1));
        let far = (x - self.tap.0).abs() >= 6.0;
        let Some(mut w) = self.rec.lanes.sweep.take() else { return };
        if far && !w.moved {
            self.edit();
            w.moved = true;
        }
        if w.moved {
            // Every move starts over from how it was as the finger came down.
            self.project.clips.clone_from(&w.clips);
            if let Some(stack) = self.project.stack(w.clip) {
                let (take, span) = self.reached(&stack, &w, to, snap);
                self.comp_to(w.clip, take, span);
            }
        }
        self.rec.lanes.sweep = Some(w);
    }

    /// What sweep `w` with the finger at tick `to` does: the take that plays, and where.
    fn reached(&self, stack: &Stack, w: &Sweep, to: u32, snap: u32) -> (usize, (u32, u32)) {
        let Some(e) = w.edge else {
            let (a, b) = swept(w.from, to, snap);
            return (w.take, (a.max(stack.from), b.min(stack.to)));
        };
        // An edge pulled on: what is before it plays further. Pulled back, what is after it does from there.
        let to = ((to + snap / 2) / snap * snap).clamp(stack.from, stack.to);
        let comp = self.project.comp(stack);
        let (side, span) = if to >= e {
            (comp.iter().find(|c| c.to == e), (e, to))
        } else {
            (comp.iter().find(|c| c.from == e), (to, e))
        };
        (side.map_or(w.take, |c| c.take), span)
    }

    pub(in super::super) fn lanes_release(&mut self, x: f32) {
        let Some(w) = self.rec.lanes.sweep.take().filter(|w| !w.moved) else { return };
        let (at, i) = (self.tick_at(x), w.clip);
        // Touched, it plays the piece under the finger.
        let Some(stack) = self.project.stack(i) else { return };
        let comp = self.project.comp(&stack);
        let Some(part) = comp.iter().find(|c| (c.from..c.to).contains(&at)) else { return };
        if part.take != w.take {
            self.edit();
            self.comp_to(i, w.take, (part.from, part.to));
        }
    }

    /// Writes the comp out on a thread of its own.
    fn lanes_flat(&mut self, s: &mut State, stack: Stack) {
        if self.rec.lanes.writing.is_some() {
            return;
        }
        let parts = self.project.parts(&stack);
        if parts.len() < 2 {
            return say(s, "One take plays all of it already".into());
        }
        let Some(dir) = super::super::sound::own_dir("takes") else {
            return say(s, "No room to keep it".into());
        };
        let path = dir.join(format!("comp-{}.opus", super::super::sound::stamp()));
        let slot = Writing::default();
        let give = slot.clone();
        let work = move || {
            let read = |f: &Path| {
                let t = sugar_decode::file(f).map_err(|e| e.to_string())?;
                let (left, right) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
                Ok(Sample { rate: t.rate as f32, left, right })
            };
            let made =
                flat(&parts, 48_000.0, read).and_then(|x| super::super::sound::write_audio(&path, &x)).map(|()| path);
            if let Ok(mut g) = give.lock() {
                *g = Some(made);
            }
        };
        match std::thread::Builder::new().name("create-comp".into()).spawn(work) {
            Ok(_) => self.rec.lanes.writing = Some((stack, slot)),
            Err(e) => say(s, e.to_string()),
        }
    }

    /// Takes in a comp once written: it plays in place of its pieces if they are still as they were.
    pub(super) fn lanes_tick(&mut self, s: &mut State) {
        let Some((stack, slot)) = self.rec.lanes.writing.take() else { return };
        let Some(got) = slot.lock().ok().and_then(|mut g| g.take()) else {
            self.rec.lanes.writing = Some((stack, slot));
            return;
        };
        match got {
            Ok(path) if stack.clips.first().and_then(|&i| self.project.stack(i)).as_ref() == Some(&stack) => {
                self.edit();
                let i = self.project.flatten(&stack, path);
                self.choose(vec![i], Some(i));
                say(s, "The comp is one sound now, its takes behind it".into());
            }
            Ok(_) => say(s, "The takes changed meanwhile: ask again".into()),
            Err(e) => say(s, e),
        }
    }

    /// How high the lanes stand under a song `room` high; none while they are shut or there is nothing in them.
    pub(super) fn lanes_high(&self, room: f32) -> Option<f32> {
        let n = self.rec.lanes.open.then(|| self.stacked()).flatten()?.takes.len();
        // The song keeps its ruler and a track or more.
        let most = ((room - 170.0 - HEAD) / ROW).max(1.0) as usize;
        Some(HEAD + n.min(most) as f32 * ROW + kit::S1)
    }

    /// The steps the takes shown lie over, for another to be recorded there.
    pub(super) fn lanes_span(&self) -> Option<(u32, u32)> {
        let s = self.rec.lanes.open.then(|| self.stacked()).flatten()?;
        Some((s.from / STEP, s.to.div_ceil(STEP)))
    }

    /// The lanes in `r`, in step with the song's grid `g` over them.
    pub(super) fn lanes_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, g: Grid) {
        let Some(stack) = self.stacked() else { return };
        let n = stack.takes.len();
        let shown = (((r.h - HEAD) / ROW) as usize).clamp(1, n);
        p.layer();
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, r.w, 1.0, 0.0, kit::LINE);
        hit(s, r, Target::Create(Cr::Shield));
        let names = g.r.x - r.x;
        self.lanes_head(p, s, Rect::new(r.x, r.y, r.w, HEAD), (n, shown), names < WIDE);
        let first = if shown == n { 0 } else { self.rec.lanes.first % n };
        let comp = self.project.comp(&stack);
        let x = |tick: u32| g.r.x + (tick as f32 / STEP as f32 - g.x0) * g.px;
        for row in 0..shown {
            let k = (first + row) % n;
            let hue = look::hue(k);
            let b = Rect::new(r.x, r.y + HEAD + row as f32 * ROW, r.w, ROW);
            p.rect(b.x, b.y, b.w, 1.0, 0.0, kit::LINE_SOFT);
            self.lane_head(p, s, Rect::new(b.x, b.y, names, ROW), k, hue);
            let lane = Rect::new(g.r.x, b.y + 1.0, g.r.w, ROW - 1.0);
            p.rect(lane.x, lane.y, lane.w, lane.h, 0.0, look::GROUND);
            hit(s, Rect::new(lane.x, b.y, lane.w, ROW), Target::Create(Cr::Rec(Rc::Lane(Ln::Sweep(k as u8)))));
            let inside = |a: u32, b: u32| {
                let (a, b) = (x(a).max(lane.x), x(b).min(lane.x + lane.w));
                (b > a).then(|| Rect::new(a, lane.y + 3.0, b - a, lane.h - 6.0))
            };
            let Some(all) = inside(stack.from, stack.to) else { continue };
            p.rect(all.x, all.y, all.w, all.h, kit::R1, look::mix(kit::INK2, hue, 0.08));
            for c in comp.iter().filter(|c| c.take == k) {
                let Some(q) = inside(c.from, c.to) else { continue };
                p.outlined(q.x, q.y, q.w, q.h, kit::R1, look::mix(kit::INK2, hue, 0.3), 1.0, fade(hue, 0xc0));
            }
            self.lane_wave(p, &stack, (k, hue), (x(stack.from), g.px), &comp, inside);
        }
        // An edge between two takes runs down through them all.
        for c in comp.iter().filter(|c| c.to < stack.to) {
            let e = x(c.to);
            if e >= g.r.x && e <= g.r.x + g.r.w {
                p.rect(e - 0.75, r.y + HEAD, 1.5, shown as f32 * ROW, 0.0, fade(look::HEAD, 0x90));
            }
        }
        if let Some(at) = self.playhead() {
            let e = g.r.x + (at - g.x0) * g.px;
            if self.song && e >= g.r.x && e <= g.r.x + g.r.w {
                p.rect(e, r.y + HEAD, 1.5, shown as f32 * ROW, 0.0, look::HEAD);
            }
        }
    }

    /// What is done to all of them, over the lanes.
    fn lanes_head(&self, p: &mut Painter, s: &mut State, r: Rect, (n, shown): (usize, usize), low: bool) {
        let rec = self.rec.recording();
        let lanes = &self.rec.lanes;
        let ln = |t| Cr::Rec(Rc::Lane(t));
        // The one heard alone, else the one the chosen piece plays.
        let plays = self.clip.and_then(|i| self.project.clips.get(i)?.take_of());
        let k = lanes.alone.or(plays.map(|t| t.0 - 1)).unwrap_or(0);
        let sure = lanes.sure == Some(k);
        // Shorter words where the long ones have no room.
        let mut x = r.x + kit::S2;
        for short in [false, true] {
            let words = |long: &str, brief: &str| if short { brief } else { long }.to_owned();
            let take = if rec { format!("Stop {:.1}s", self.rec.seconds()) } else { words("Another take", "Record") };
            let writing = lanes.writing.is_some();
            let mut items = vec![
                (Icon::Rec, take, if rec { Look::On(kit::REC) } else { Look::Plain }, Cr::Rec(Rc::Take)),
                (
                    Icon::Stems,
                    if writing { "Writing".into() } else { words("Make one sound", "Join") },
                    if writing { Look::On(kit::AUDIO) } else { Look::Quiet },
                    ln(Ln::Flat),
                ),
            ];
            if shown < n {
                items.push((Icon::Next, format!("{shown} of {n}"), Look::Quiet, ln(Ln::More)));
            }
            if low && n > 1 {
                let look = if sure { Look::On(kit::REC) } else { Look::Quiet };
                let label = words(&format!("Delete take {}", k + 1), &format!("Delete {}", k + 1));
                items.push((Icon::Delete, label, look, ln(Ln::Drop(k as u8))));
            }
            items.push((Icon::Check, "Done".into(), Look::Quiet, Cr::Rec(Rc::Takes)));
            let wide = |i: &(Icon, String, Look, Cr)| kit::tool_width(p, Some(i.0), &i.1, false) + kit::S1;
            if !short && x + items.iter().map(wide).sum::<f32>() > r.x + r.w {
                continue;
            }
            for (mark, label, look, t) in items {
                let w = kit::tool_width(p, Some(mark), &label, false);
                kit::tool(p, s, Rect::new(x, r.y + 6.0, w, 36.0), (Some(mark), &label), look, Target::Create(t));
                x += w + kit::S1;
            }
            break;
        }
        let hint = "Sweep across a take to use it there";
        let w = p.text_width(kit::SMALL, hint);
        if x + kit::S3 + w < r.x + r.w {
            p.text(x + kit::S3, r.y + r.h * 0.5 + 4.0, kit::SMALL, hint);
        }
    }

    /// A take's number, touched for all of it, and the buttons that hear it alone and take it away.
    fn lane_head(&self, p: &mut Painter, s: &mut State, r: Rect, k: usize, hue: u32) {
        let lanes = &self.rec.lanes;
        let ln = |t| Target::Create(Cr::Rec(Rc::Lane(t)));
        p.rect(r.x + 5.0, r.y + 8.0, 2.5, r.h - 16.0, 1.25, hue);
        let wide = r.w >= WIDE;
        let hear = Rect::new(r.x + r.w - TOUCH, r.y, TOUCH, r.h);
        let name = Rect::new(r.x, r.y, r.w - if wide { 2.0 } else { 1.0 } * TOUCH, r.h);
        let words = if name.w >= 60.0 { format!("Take {}", k + 1) } else { (k + 1).to_string() };
        p.text_in(
            name.x + 12.0,
            r.y + r.h * 0.5 + 4.5,
            name.w - 12.0,
            Style { colour: kit::TEXT, ..kit::BODY },
            &words,
        );
        hit(s, name, ln(Ln::All(k as u8)));
        let look = |on: bool, tint| if on { Look::On(tint) } else { Look::Quiet };
        let small = |b: Rect| Rect::new(b.x + 6.0, b.y + 6.0, b.w - 12.0, b.h - 12.0);
        kit::icon_button(
            p,
            s,
            small(hear),
            Icon::Volume,
            look(lanes.alone == Some(k), kit::AUTO),
            ln(Ln::Hear(k as u8)),
        );
        if wide {
            let gone = Rect::new(hear.x - TOUCH, r.y, TOUCH, r.h);
            kit::icon_button(
                p,
                s,
                small(gone),
                Icon::Delete,
                look(lanes.sure == Some(k), kit::REC),
                ln(Ln::Drop(k as u8)),
            );
        }
    }

    /// Take `k`'s waveform: bright where it plays, quiet where it waits.
    fn lane_wave(
        &mut self,
        p: &mut Painter,
        stack: &Stack,
        (k, hue): (usize, u32),
        (x0, px): (f32, f32),
        comp: &[Part],
        inside: impl Fn(u32, u32) -> Option<Rect>,
    ) {
        let Some(first) = stack.clips.first().and_then(|&i| self.project.clips.get(i)) else { return };
        let mut c = Clip::new(first.track, 0, 1, Kind::Audio(stack.takes[k].clone()));
        c.set_ticks(stack.from, stack.to - stack.from, stack.from - stack.origin);
        (c.pitch, c.speed) = (first.pitch, first.speed);
        let Some(peaks) = self.list.waves.get(&stack.takes[k], false).0 else { return };
        let per = playlist_wave::frames_per_step(&self.project, &c, &peaks, None);
        let mut at = stack.from;
        let end = Part { from: stack.to, to: stack.to, take: k };
        for part in comp.iter().copied().chain([end]) {
            for (from, to, plays) in [(at, part.from, false), (part.from, part.to, part.take == k)] {
                if let Some(q) = inside(from, to) {
                    let ink = if plays { look::mix(hue, look::HEAD, 0.2) } else { look::mix(kit::INK3, hue, 0.3) };
                    playlist_wave::draw(p, q, (x0, px), &c, &peaks, per, ink);
                }
            }
            at = part.to;
        }
    }

    /// The performance the lanes show, to be found again once undo has changed the clips.
    pub(in super::super) fn lanes_mark(&self) -> Option<(Stack, u32)> {
        let i = self.clip.filter(|_| self.rec.lanes.open)?;
        Some((self.project.stack(i)?, self.project.clips[i].at_ticks()))
    }

    pub(in super::super) fn lanes_find(&mut self, was: Option<(Stack, u32)>) {
        if let Some((stack, at)) = was {
            self.rec.lanes.alone = None;
            self.comp_chosen(&stack, at);
        }
    }

    /// Shuts the lanes, for Escape; false when they do not show.
    pub(in super::super) fn lanes_key(&mut self) -> bool {
        let shut = self.section == SONG && self.lanes_span().is_some() && !self.rec.recording();
        self.rec.lanes.open &= !shut;
        shut
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{paint_at, tap};
    use super::*;
    use crate::state::View;

    const PHONE: (f32, f32) = (890.0, 411.0);

    /// A song with a clip of three takes from bar 2 to 4 chosen, its lanes open.
    fn opened((w, h): (f32, f32)) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let c = &mut s.create;
        c.section = SONG;
        let takes = ["/t/1.opus", "/t/2.opus", "/t/3.opus"].map(std::path::PathBuf::from).to_vec();
        let clip = Clip { takes, ..Clip::new(1, 16, 32, Kind::Audio("/t/3.opus".into())) };
        c.project.clips.push(clip);
        c.clip = Some(c.project.clips.len() - 1);
        paint_at(&mut s, w, h);
        assert!(s.create.has_takes());
        s.create_press(Cr::Rec(Rc::Takes), (0.0, 0.0));
        paint_at(&mut s, w, h);
        s
    }

    fn lane(t: Ln) -> Cr {
        Cr::Rec(Rc::Lane(t))
    }

    /// Where step `step` is on take `k`'s lane.
    fn on(s: &State, k: u8, step: f32) -> (f32, f32) {
        let (g, r) = (s.create.lanes, s.rect_of(Target::Create(lane(Ln::Sweep(k)))).expect("the lane shows"));
        (g.r.x + (step - g.x0) * g.px, r.y + r.h * 0.5)
    }

    fn drag(s: &mut State, k: u8, from: f32, to: f32) {
        let (a, b) = (on(s, k, from), on(s, k, to));
        let t = lane(Ln::Sweep(k));
        s.create_press(t, a);
        s.create_drag(t, (a.0 + b.0) * 0.5, a.1);
        s.create_drag(t, b.0, b.1);
        s.create_release(t, b);
        paint_at(s, PHONE.0, PHONE.1);
    }

    fn comp(s: &State) -> Vec<(u32, u32, usize)> {
        let p = &s.create.project;
        let of = p.stack(s.create.clip.expect("still chosen")).unwrap();
        p.comp(&of).iter().map(|c| (c.from / STEP, c.to / STEP, c.take)).collect()
    }

    #[test]
    fn a_comp_is_swept_together_touched_and_pulled_and_undone_a_sweep_at_a_time() {
        let mut s = opened(PHONE);
        s.create.list.snap = super::super::super::playlist::SNAPS_OF_SONG.iter().position(|x| x.1 == 4 * STEP).unwrap();
        drag(&mut s, 0, 24.5, 31.0);
        assert_eq!(comp(&s), [(16, 24, 2), (24, 32, 0), (32, 48, 2)], "out to the beats swept");
        drag(&mut s, 1, 44.0, 60.0);
        assert_eq!(comp(&s), [(16, 24, 2), (24, 32, 0), (32, 44, 2), (44, 48, 1)], "no further than they go");
        // Touched, a take plays the piece under the finger.
        let at = on(&s, 1, 38.0);
        s.create_press(lane(Ln::Sweep(1)), at);
        s.create_release(lane(Ln::Sweep(1)), at);
        assert_eq!(comp(&s), [(16, 24, 2), (24, 32, 0), (32, 48, 1)]);
        // The edge at 32, held in the lane of the take before it, is pulled on and back.
        drag(&mut s, 0, 32.0, 40.2);
        assert_eq!(comp(&s), [(16, 24, 2), (24, 40, 0), (40, 48, 1)]);
        drag(&mut s, 0, 40.0, 28.0);
        assert_eq!(comp(&s), [(16, 24, 2), (24, 28, 0), (28, 48, 1)]);
        s.create_press(Cr::Undo, (0.0, 0.0));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(comp(&s), [(16, 24, 2), (24, 32, 0), (32, 48, 1)], "a step each");
        s.create_press(lane(Ln::All(0)), (0.0, 0.0));
        assert_eq!(comp(&s), [(16, 48, 0)], "its name: all of it");
        s.create.project.track_mut(1).fixed = true;
        s.create_press(lane(Ln::All(1)), (0.0, 0.0));
        assert_eq!(s.create.project.clips[s.create.clip.unwrap()].take_of(), Some((1, 3)), "locked, it stays");
    }

    #[test]
    fn on_a_low_screen_the_recorder_and_the_takes_give_each_other_their_place() {
        let mut s = opened(PHONE);
        let shown = |s: &mut State| {
            paint_at(s, PHONE.0, PHONE.1);
            let at = |t| s.rect_of(Target::Create(Cr::Rec(t))).is_some();
            (at(Rc::PunchIn), at(Rc::Lane(Ln::Sweep(0))))
        };
        assert_eq!(shown(&mut s), (false, true));
        s.create.rec.open = true;
        assert_eq!(shown(&mut s), (false, true));
        s.create_press(Cr::Rec(Rc::Open), (0.0, 0.0));
        assert_eq!(shown(&mut s), (true, false));
        s.create_press(Cr::Rec(Rc::Takes), (0.0, 0.0));
        assert_eq!(shown(&mut s), (false, true));
    }

    #[test]
    fn one_take_is_heard_alone_and_the_song_stays_as_it_is() {
        let mut s = opened(PHONE);
        let was = s.create.project.clone();
        s.create.rec.lanes.alone = Some(0);
        let clip = s.create.clip;
        let c = &mut s.create;
        let heard = c.rec.heard(&c.project, clip).clone();
        assert_eq!(heard.clips[clip.unwrap()].kind, Kind::Audio("/t/1.opus".into()));
        assert_eq!((&heard.clips[0], &c.project), (&was.clips[0], &was));
        assert!(c.lanes_key() && std::ptr::eq(c.rec.heard(&c.project, clip), &c.project), "shut, all of it again");
        assert!(!c.lanes_key());
    }

    #[test]
    fn a_take_goes_only_when_asked_twice() {
        let mut s = opened(PHONE);
        tap(&mut s, lane(Ln::Drop(2)));
        assert_eq!(s.create.project.clips[1].takes.len(), 3);
        tap(&mut s, lane(Ln::Drop(2)));
        assert_eq!(s.create.project.clips[1].take_of(), Some((2, 2)), "the one before plays");
        assert_eq!(s.create.clip, Some(1));
    }

    #[test]
    fn the_lanes_lie_under_the_song_with_room_to_touch() {
        for (w, h) in [(772.0, 360.0), PHONE, (412.0, 915.0), (1600.0, 1000.0)] {
            for (strip, more) in [(false, 0), (true, 0), (false, 6)] {
                let mut s = opened((w, h));
                let takes = &mut s.create.project.clips[1].takes;
                (0..more).for_each(|k| takes.push(format!("/t/more-{k}.opus").into()));
                s.create.rec.open = strip;
                paint_at(&mut s, w, h);
                let song = s.rect_of(Target::Create(Cr::Lane)).expect("the song still shows");
                assert!(song.h >= 40.0, "{song:?} at {w}");
                let is = |t: Target| matches!(t, Target::Create(Cr::Rec(Rc::Lane(_) | Rc::Take | Rc::Takes)));
                let hits = s.hits.iter().filter(|h| is(h.target) && h.rect.y >= song.y + song.h - 1.0);
                let hits: Vec<_> = hits.map(|h| (h.target, h.rect)).collect();
                let lanes =
                    hits.iter().filter(|h| matches!(h.0, Target::Create(Cr::Rec(Rc::Lane(Ln::Sweep(_)))))).count();
                assert!(lanes >= if h < 400.0 { 1 } else { 2 }, "{lanes} lanes at {w}x{h}");
                for (i, (t, a)) in hits.iter().enumerate() {
                    assert!(
                        a.w >= 30.0 && a.h >= TOUCH - 1.5 && a.x + a.w <= w + 0.5 && a.y + a.h <= h + 0.5,
                        "{t:?} at {w}: {a:?}"
                    );
                    for (u, b) in &hits[i + 1..] {
                        let apart = a.x + a.w <= b.x + 0.5
                            || b.x + b.w <= a.x + 0.5
                            || a.y + a.h <= b.y + 0.5
                            || b.y + b.h <= a.y + 0.5;
                        assert!(apart, "{t:?} covers {u:?} at {w}: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_comp_becomes_one_sound_with_its_takes_behind_it() {
        let dir = std::env::temp_dir().join(format!("create-comp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let mut s = opened(PHONE);
        for (k, v) in [0.2, 0.4, 0.6].into_iter().enumerate() {
            let path = dir.join(format!("{k}.wav"));
            std::fs::write(&path, crate::sounds::wav(2, 48_000, &vec![v; 48_000 * 10])).unwrap();
            s.create.project.clips[1].takes[k] = path.clone();
            s.create.project.clips[1].kind = Kind::Audio(path);
        }
        s.create.project.comp_take(1, 0, (24 * STEP, 32 * STEP));
        s.create_press(lane(Ln::Flat), (0.0, 0.0));
        for _ in 0..1_000 {
            s.with_create(|c, s| c.lanes_tick(s));
            if !s.create.rec.lanes.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let c = &s.create.project.clips[s.create.clip.unwrap()];
        assert_eq!((c.at, c.len, c.take_of()), (16, 32, Some((4, 4))), "{:?}", s.toast);
        let Kind::Audio(path) = &c.kind else { panic!() };
        let x = sugar_decode::file(path).unwrap();
        let per = s.create.project.seconds_per_step() * f64::from(x.rate);
        let level = |step: f64| x.frames[(step * per) as usize][0];
        assert!(
            (level(4.0) - 0.6).abs() < 0.05 && (level(12.0) - 0.2).abs() < 0.05 && (level(20.0) - 0.6).abs() < 0.05
        );
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The lanes with a comp in them, as pictures.
    #[test]
    #[ignore = "writes pictures"]
    fn lanes_shots() {
        let Ok(out) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&out).unwrap();
        let dir = std::env::temp_dir().join(format!("create-lanes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in [("phone", 2316, 1080, 2.6), ("tall", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)]
        {
            let (lw, lh) = (w as f32 / scale, h as f32 / scale);
            let mut s = opened((lw, lh));
            for k in 0..3usize {
                let path = dir.join(format!("{k}.wav"));
                let x = (0..48_000 * 5).flat_map(|i| {
                    let word = ((i / 9_000 * (k + 3)) % 5) as f32 / 5.0;
                    [(i as f32 * 0.03).sin() * word * (-((i % 9_000) as f32) / 5_000.0).exp(); 2]
                });
                std::fs::write(&path, crate::sounds::wav(2, 48_000, &x.collect::<Vec<f32>>())).unwrap();
                s.create.project.clips[1].takes[k] = path.clone();
                s.create.project.clips[1].kind = Kind::Audio(path);
            }
            let i = s.create.project.comp_take(1, 0, (22 * STEP, 30 * STEP));
            let i = s.create.project.comp_take(i, 1, (38 * STEP, 48 * STEP));
            s.create.clip = Some(i);
            s.create.rec.open = tag == "desktop";
            for _ in 0..200 {
                paint_at(&mut s, lw, lh);
                std::thread::sleep(std::time::Duration::from_millis(5));
                if !s.create.list.waves.busy() {
                    break;
                }
            }
            super::super::super::tests::shot(&mut s, (w, h, scale), &format!("{out}/{tag}-lanes.ppm"));
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
