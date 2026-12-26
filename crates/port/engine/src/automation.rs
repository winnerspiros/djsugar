//! Automation lanes: Flow's curves for any registry control, played on the audio thread.
//! The engine renders in sub-blocks of at most [`SUB_BLOCK`] frames while a lane runs, and each
//! lane writes its value at every sub-block's end. A hand on the control cancels its lane.

use std::sync::{Mutex, Weak};

use djsugar_control::{ControlHandle, ControlRegistry};

/// Lanes running at once; one more drops the oldest.
pub const MAX_LANES: usize = 256;
/// Breakpoints per lane.
pub const MAX_POINTS: usize = 32;
/// Frames per sub-block while a lane runs: about 0.7 ms at 48 kHz.
pub const SUB_BLOCK: usize = 32;
/// The shortest move between two values, so steps never click.
const MIN_RAMP_SECONDS: f64 = 0.0015;
/// How long a new lane takes writes as the setup sent with it (an effect loading, a loop set), not as a hand.
const SETTLE_SECONDS: f64 = 0.05;
const QUEUE: usize = 256;
/// Presses a block can carry the frame of; more in one block play at its start.
pub(crate) const MAX_PRESSES: usize = 32;
/// Tempo assumed for a lane whose clock has none.
pub(crate) const FALLBACK_BPM: f64 = 120.0;

/// How a lane arrives at a breakpoint from the one before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Linear,
    /// Exponential: even steps in ratio (dB, octaves); quadratic when either end is 0.
    Exp,
    /// Smoothstep.
    SCurve,
    /// Stays on the earlier value, then moves at the breakpoint.
    Hold,
    /// Moves at once to the new value, then stays.
    Step,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub beat: f64,
    pub value: f64,
    pub shape: Shape,
}

/// A lane's breakpoints, in a fixed array so nothing is freed on the audio thread, and a rhythm it may play.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Points {
    p: [Point; MAX_POINTS],
    len: usize,
    pulse: Option<Pulse>,
}

impl Default for Points {
    fn default() -> Self {
        Self { p: [Point::default(); MAX_POINTS], len: 0, pulse: None }
    }
}

/// The shortest step a pulse plays, in beats.
pub const SHORTEST_STEP: f64 = 1.0 / 16.0;
/// Steps a pulse plays at most.
pub const MAX_STEPS: u16 = 1024;

/// A rhythm a lane plays as steps made on the audio thread, as many as it has, over its points while it runs:
/// steps of `div` beats from `start`, swung, each `accel` shorter than the last, played with a chance moving
/// from `density[0]` to `density[1]`; a played step presses `on` for `duty` of it, or with `toggle` flips.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pulse {
    pub start: f64,
    pub div: f64,
    pub steps: u16,
    pub swing: f64,
    pub accel: f64,
    pub density: [f64; 2],
    pub duty: f64,
    pub seed: u32,
    pub on: f64,
    pub off: f64,
    pub toggle: bool,
    /// Only every `every`th played step presses, from the `phase`th: two cues taking turns.
    pub every: u8,
    pub phase: u8,
}

impl Pulse {
    fn first(&self) -> f64 {
        self.div.max(SHORTEST_STEP)
    }

    fn after(&self, len: f64) -> f64 {
        (len * (1.0 - self.accel.clamp(0.0, 0.9))).max(SHORTEST_STEP)
    }

    fn count(&self) -> usize {
        usize::from(self.steps.min(MAX_STEPS))
    }

    /// Whether step `i` is played: the first always, the rest by the density's chance there.
    pub fn played(&self, i: usize) -> bool {
        let n = self.count().saturating_sub(1).max(1) as f64;
        let chance = self.density[0] + (self.density[1] - self.density[0]) * i as f64 / n;
        let h = (u64::from(self.seed) ^ (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)).wrapping_mul(0xff51_afd7);
        i == 0 || (((h >> 40) & 0xffff) as f64 / 65536.0) < chance
    }

    /// How late swing plays step `i` of `len` beats.
    fn late(&self, i: usize, len: f64) -> f64 {
        if i % 2 == 1 {
            self.swing.clamp(0.0, 0.5) * len * 0.5
        } else {
            0.0
        }
    }

    /// Beats a played step holds: `duty` of it, always let go before the next.
    pub fn held(&self, len: f64) -> f64 {
        let room = len * (1.0 - self.swing.clamp(0.0, 0.5) * 0.5) - SHORTEST_STEP * 0.25;
        (len * self.duty).min(room).max(SHORTEST_STEP * 0.25)
    }

    /// Each step: its beat from `start`, swing and all, its length and whether it is played.
    pub fn steps(&self) -> impl Iterator<Item = (f64, f64, bool)> + '_ {
        (0..self.count()).scan((0.0, self.first()), move |s, i| {
            let (t, len) = *s;
            *s = (t + len, self.after(len));
            Some((t + self.late(i, len), len, self.played(i)))
        })
    }

    /// Its beats from the first step to the last's end.
    pub fn beats(&self) -> f64 {
        let (mut t, mut len) = (0.0, self.first());
        for _ in 0..self.count() {
            t += len;
            len = self.after(len);
        }
        t
    }
}

impl Points {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a breakpoint; false when full. Beats must not go backwards.
    pub fn push(&mut self, beat: f64, value: f64, shape: Shape) -> bool {
        if self.len == MAX_POINTS || !beat.is_finite() || !value.is_finite() {
            return false;
        }
        self.p[self.len] = Point { beat, value, shape };
        self.len += 1;
        true
    }

    pub fn as_slice(&self) -> &[Point] {
        &self.p[..self.len]
    }

    /// Plays `pulse` over the points while it runs.
    pub fn with_pulse(mut self, pulse: Pulse) -> Self {
        self.pulse = Some(pulse);
        self
    }

    pub fn pulse(&self) -> Option<&Pulse> {
        self.pulse.as_ref()
    }

    fn clamp(&mut self, lo: f64, hi: f64) {
        for p in &mut self.p[..self.len] {
            p.value = p.value.clamp(lo, hi);
        }
        if let Some(q) = &mut self.pulse {
            (q.on, q.off) = (q.on.clamp(lo, hi), q.off.clamp(lo, hi));
        }
    }
}

/// Whose beats a lane's times count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LaneClock {
    /// The deck's own grid, absolute beats.
    Deck(usize),
    /// The leading deck's grid, absolute beats.
    Master,
    /// Beats from now, at the leading tempo.
    Now,
    /// Beats from now, at the deck's own tempo.
    DeckNow(usize),
    /// Beats on the deck's own grid, tempo changes and all, counted from the beat at this second of its track, at
    /// this many to a bar: the engine counts them through the bars the track was heard to have, whatever their length.
    DeckFrom(usize, f64, f64),
}

/// A lane for the control, replacing its own; without one, stops the control's lane (every lane with no control).
pub struct LaneCommand {
    pub control: Option<ControlHandle>,
    pub lane: Option<(LaneClock, Points)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Timed {
    frame: f64,
    value: f64,
    shape: Shape,
}

struct Lane {
    control: ControlHandle,
    pts: [Timed; MAX_POINTS + 1],
    len: usize,
    /// The control's version after the lane's last write; any other means a hand moved it.
    written: u32,
    /// Until this frame other writes are its setup landing, and the lane plays on over them.
    settle: f64,
    /// The deck whose grid it follows, every block, and each point's beat on that grid.
    follow: Option<usize>,
    beats: [f64; MAX_POINTS],
    pulse: Option<Playing>,
    /// A momentary control: it moves on the frame, unramped, and its presses carry that frame.
    push: bool,
}

/// A pulse as a lane plays it: where its step is, counted on the lane's beats.
#[derive(Clone, Copy, Debug)]
struct Playing {
    pulse: Pulse,
    /// Its first beat on the lane's clock, and frames per beat for a lane with no deck to follow.
    origin: f64,
    lin: (f64, f64),
    end: f64,
    /// The step under way (`None` before the first), its unswung beat and length, played ones so far.
    step: Option<usize>,
    t: f64,
    len: f64,
    hits: usize,
    side: bool,
    value: f64,
    /// Whether the last run left `value` on its step's target, and that target.
    settled: bool,
    target: f64,
}

impl Playing {
    /// The value at frame `end`, and whether it plays there; `frame` puts its beats on frames from `now`.
    fn run(&mut self, now: f64, end: f64, ramp: f64, frame: &dyn Fn(f64) -> f64) -> Option<f64> {
        let q = self.pulse;
        let count = q.count();
        let event = |i: usize, t: f64, len: f64| frame(self.origin + t + q.late(i, len));
        loop {
            let (next, t, len) = match self.step {
                None => (0, 0.0, q.first()),
                Some(i) => (i + 1, self.t + self.len, q.after(self.len)),
            };
            if next >= count || event(next, t, len) > end {
                break;
            }
            (self.step, self.t, self.len) = (Some(next), t, len);
            if q.played(next) {
                self.hits += 1;
                self.side = !self.side;
            }
        }
        let i = self.step?;
        if frame(self.origin + self.end) <= end {
            return None;
        }
        let mine = (self.hits.saturating_sub(1) % usize::from(q.every.max(1))) == usize::from(q.phase);
        let target = if q.toggle {
            if self.side {
                q.on
            } else {
                q.off
            }
        } else {
            let up = event(i, self.t, self.len);
            let held = frame(self.origin + self.t + q.late(i, self.len) + q.held(self.len));
            if q.played(i) && mine && end >= up && end < held {
                q.on
            } else {
                q.off
            }
        };
        // Moves at most a whole swing per shortest ramp, so steps never click.
        let most = (q.on - q.off).abs() * ((end - now) / ramp).min(1.0);
        self.value += (target - self.value).clamp(-most, most);
        self.settled = self.value == target;
        self.target = target;
        Some(self.value)
    }

    /// The first frame after the last run at which its value may move: its next step, its step's let-go
    /// or its end; `now` if it is still ramping to a step's value.
    fn next_change(&self, now: f64, ramp: f64, frame: &dyn Fn(f64) -> f64) -> f64 {
        let q = self.pulse;
        let (next, t, len) = match self.step {
            None => (0, 0.0, q.first()),
            Some(i) => (i + 1, self.t + self.len, q.after(self.len)),
        };
        let mut change = frame(self.origin + self.end);
        if next < q.count() {
            change = change.min(frame(self.origin + t + q.late(next, len)));
        }
        if let Some(i) = self.step {
            if !self.settled {
                // It moves on in a straight line at a whole swing per ramp: a block may run to where it lands.
                let swing = (q.on - q.off).abs();
                if swing <= 0.0 || ramp <= 0.0 {
                    return now;
                }
                return change.min(now + ((self.target - self.value).abs() / swing * ramp).ceil());
            }
            if !q.toggle {
                change = change.min(frame(self.origin + self.t + q.late(i, self.len) + q.held(self.len)));
            }
        }
        change
    }
}

/// The first frame from `now` at which a lane on `pts` stops holding or moving in a straight line: a block may
/// run to it with the value at its end, the engine ramping each control linearly across the block; `now` while it
/// curves.
fn quiet_until(pts: &[Timed], now: f64, ramp: f64) -> f64 {
    let i = pts.iter().rposition(|p| p.frame <= now).unwrap_or(0);
    if now < pts[0].frame {
        return pts[0].frame;
    }
    // Past its last point the next run ends it.
    let Some(b) = pts.get(i + 1) else { return now };
    let a = pts[i];
    if a.value == b.value {
        return b.frame;
    }
    match b.shape {
        Shape::Linear => b.frame,
        Shape::Hold if now < b.frame - ramp => b.frame - ramp,
        Shape::Hold => b.frame,
        Shape::Step if now >= a.frame + ramp => b.frame,
        Shape::Step => a.frame + ramp,
        Shape::SCurve | Shape::Exp => now,
    }
}

/// The value at `frame`, and whether the lane is over.
fn eval(pts: &[Timed], frame: f64, ramp: f64) -> (f64, bool) {
    let i = pts.iter().rposition(|p| p.frame <= frame).unwrap_or(0);
    if frame < pts[0].frame {
        return (pts[0].value, false);
    }
    let Some(b) = pts.get(i + 1) else { return (pts[i].value, true) };
    let a = pts[i];
    let ramped =
        |from: f64| if ramp > 0.0 { ((frame - from) / ramp).clamp(0.0, 1.0) } else { f64::from(frame >= from) };
    let t = ((frame - a.frame) / (b.frame - a.frame).max(1e-9)).clamp(0.0, 1.0);
    let k = match b.shape {
        Shape::Linear => t,
        Shape::SCurve => t * t * (3.0 - 2.0 * t),
        Shape::Hold => ramped(b.frame - ramp),
        Shape::Step => ramped(a.frame),
        Shape::Exp if a.value > 0.0 && b.value > 0.0 => return (a.value * (b.value / a.value).powf(t), false),
        Shape::Exp => t * t,
    };
    (a.value + (b.value - a.value) * k, false)
}

/// The audio thread's lanes.
pub(crate) struct Lanes {
    rx: rtrb::Consumer<LaneCommand>,
    lanes: Vec<Lane>,
    /// Frames rendered since the engine started.
    now: f64,
    ramp: f64,
    settle: f64,
    /// Frames of the whole buffer being rendered, for the latency shown.
    pub(crate) buffer_frames: usize,
    /// Each momentary control pressed in the last block run, and the frame into it the press fell.
    presses: Vec<(ControlHandle, usize)>,
}

impl Lanes {
    pub(crate) fn new(sample_rate: f64) -> (Self, rtrb::Producer<LaneCommand>) {
        let (tx, rx) = rtrb::RingBuffer::new(QUEUE);
        let lanes = Vec::with_capacity(MAX_LANES);
        let ramp = (MIN_RAMP_SECONDS * sample_rate).max(1.0);
        let settle = SETTLE_SECONDS * sample_rate;
        let presses = Vec::with_capacity(MAX_PRESSES);
        (Self { rx, lanes, now: 0.0, ramp, settle, buffer_frames: 0, presses }, tx)
    }

    pub(crate) fn active(&self) -> bool {
        !self.lanes.is_empty() || !self.rx.is_empty()
    }

    pub(crate) fn pop(&mut self) -> Option<LaneCommand> {
        self.rx.pop().ok()
    }

    /// Starts a lane from the control's current value; `frames` gives how many frames from now each point's beat
    /// falls. Following deck `k` from its beat `origin`, the beats are that deck's, holds and steps on its quarters.
    pub(crate) fn add(
        &mut self,
        control: ControlHandle,
        points: &Points,
        follow: Option<(usize, f64)>,
        frames: impl Fn(f64) -> f64,
    ) {
        self.clear(Some(&control));
        if points.len == 0 && points.pulse.is_none() {
            return;
        }
        if self.lanes.len() == MAX_LANES {
            self.lanes.remove(0);
        }
        let mut pts = [Timed::default(); MAX_POINTS + 1];
        pts[0] = Timed { frame: self.now, value: control.get(), shape: Shape::Linear };
        let mut beats = [0.0; MAX_POINTS];
        for (k, p) in points.as_slice().iter().enumerate() {
            beats[k] = match (follow, p.shape) {
                (Some((_, o)), Shape::Hold | Shape::Step) => ((o + p.beat) * 4.0).round() / 4.0,
                (Some((_, o)), _) => o + p.beat,
                (None, _) => p.beat,
            };
            let at = self.now + frames(beats[k]);
            // Never sooner than the last point plus the shortest ramp.
            let frame = at.max(pts[k].frame + self.ramp);
            pts[k + 1] = Timed { frame, value: p.value, shape: p.shape };
        }
        let pulse = points.pulse.map(|q| {
            let origin = follow.map_or(0.0, |f| f.1) + q.start;
            let (f0, f1) = (self.now + frames(origin), self.now + frames(origin + 1.0));
            let (t, len, hits, side) = (0.0, q.first(), 0, false);
            let end = q.beats();
            Playing {
                pulse: q,
                origin,
                lin: (f0 - origin * (f1 - f0), f1 - f0),
                end,
                step: None,
                t,
                len,
                hits,
                side,
                value: q.off,
                settled: false,
                target: 0.0,
            }
        });
        let written = control.version();
        let settle = self.now + self.settle;
        let follow = follow.map(|f| f.0);
        let push = control.behavior() == djsugar_control::Behavior::Push;
        self.lanes.push(Lane { control, pts, len: points.len + 1, written, settle, follow, beats, pulse, push });
    }

    /// The frame into the last block run that `control` was pressed on, if a lane pressed it there.
    /// Whether a lane pressed a momentary control in the last block run.
    pub(crate) fn pressed_any(&self) -> bool {
        !self.presses.is_empty()
    }

    pub(crate) fn pressed_at(&self, control: &ControlHandle) -> Option<usize> {
        self.presses.iter().find(|(c, _)| c.key() == control.key()).map(|p| p.1)
    }

    pub(crate) fn clear(&mut self, control: Option<&ControlHandle>) {
        match control {
            Some(c) => self.lanes.retain(|l| l.control.key() != c.key()),
            None => self.lanes.clear(),
        }
    }

    /// Frames from now over which every lane holds or moves in a straight line, so the mix may render them in one
    /// block, ramping each control to the value written at its end. `at` is as for [`Lanes::run`].
    pub(crate) fn quiet(&self, at: impl Fn(usize, f64) -> Option<f64>) -> f64 {
        if !self.rx.is_empty() {
            return 0.0;
        }
        let now = self.now;
        let mut until = f64::INFINITY;
        for l in &self.lanes {
            let ramp = if l.push { 0.0 } else { self.ramp };
            let mut pts = l.pts;
            if let Some(k) = l.follow {
                for j in 0..l.len - 1 {
                    if let Some(f) = at(k, l.beats[j]) {
                        pts[j + 1].frame = (now + f).max(pts[j].frame + ramp);
                    }
                }
            }
            // A hand on the control: the next run lets the lane go.
            if l.control.version() != l.written {
                return 0.0;
            }
            let mut change = match &l.pulse {
                Some(p) if p.step.is_some() => f64::INFINITY,
                _ => quiet_until(&pts[..l.len], now, ramp),
            };
            if let Some(p) = &l.pulse {
                let (follow, lin) = (l.follow, p.lin);
                let frame = |b: f64| match follow.and_then(|k| at(k, b)) {
                    Some(f) => now + f,
                    None => lin.0 + b * lin.1,
                };
                change = change.min(p.next_change(now, ramp, &frame));
            }
            until = until.min(change);
            if until <= now {
                return 0.0;
            }
        }
        (until - now).max(0.0)
    }

    /// Writes every lane's value at the end of the next `frames`; `at` gives, for a followed deck and a beat on its
    /// grid, the frames from now it falls at the deck's place and speed now, so bends keep points on the beat.
    pub(crate) fn run(&mut self, frames: usize, at: impl Fn(usize, f64) -> Option<f64>) {
        let end = self.now + frames as f64;
        let mut i = 0;
        self.presses.clear();
        while i < self.lanes.len() {
            let l = &mut self.lanes[i];
            let ramp = if l.push { 0.0 } else { self.ramp };
            if let Some(k) = l.follow {
                for j in 0..l.len - 1 {
                    if let Some(f) = at(k, l.beats[j]) {
                        l.pts[j + 1].frame = (self.now + f).max(l.pts[j].frame + ramp);
                    }
                }
            }
            if l.control.version() != l.written {
                if self.now >= l.settle {
                    self.lanes.swap_remove(i);
                    continue;
                }
                // Its setup landed: the lane goes on from there.
                l.pts[0].value = l.control.get();
            }
            let (mut v, mut done) = eval(&l.pts[..l.len], end, ramp);
            let now = self.now;
            if let Some(p) = &mut l.pulse {
                let (follow, lin) = (l.follow, p.lin);
                let frame = |b: f64| match follow.and_then(|k| at(k, b)) {
                    Some(f) => now + f,
                    None => lin.0 + b * lin.1,
                };
                match p.run(now, end, ramp, &frame) {
                    Some(x) => (v, done) = (x, false),
                    None if p.step.is_none() => done = false,
                    None => {}
                }
            }
            if l.push && v > 0.0 && l.control.get() <= 0.0 && self.presses.len() < MAX_PRESSES {
                // The rise: a hold moves at its own point, the other shapes from the point before.
                let edge = |w: &[Timed]| if w[1].shape == Shape::Hold { w[1].frame } else { w[0].frame };
                let mut rise = l.pts[..l.len].windows(2).filter(|w| w[1].value > 0.0 && w[0].value <= 0.0).map(edge);
                let off = rise.find(|&f| f >= self.now && f <= end).map_or(0.0, |f| f - self.now);
                self.presses.push((l.control.clone(), off.min(frames.saturating_sub(1) as f64) as usize));
            }
            l.control.force_from_lane(v);
            l.written = l.control.version();
            if done {
                self.lanes.swap_remove(i);
            } else {
                i += 1;
            }
        }
        self.now = end;
    }
}

/// Where lanes are sent from, off the audio thread.
struct Sender {
    tx: rtrb::Producer<LaneCommand>,
    registry: Weak<ControlRegistry>,
}

static SENDER: Mutex<Option<Sender>> = Mutex::new(None);

pub(crate) fn install(tx: rtrb::Producer<LaneCommand>, registry: Weak<ControlRegistry>) {
    *SENDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Sender { tx, registry });
}

/// The highest value a lane may give a control, for headroom: trims and EQ boosts at +3 dB.
fn ceiling(group: &str, item: &str, max: f64) -> f64 {
    let boost = item == "pregain" || (group.starts_with("[EqualizerRack") && item.starts_with("parameter"));
    if boost {
        max.min(std::f64::consts::SQRT_2)
    } else {
        max
    }
}

/// Sends a lane for `[group],item`, clamped to its range; false if there is no such control or the queue is full.
pub fn send_lane(group: &str, item: &str, clock: LaneClock, mut points: Points) -> bool {
    let mut s = SENDER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = s.as_mut() else { return false };
    let Some(control) = s.registry.upgrade().and_then(|r| r.get(group, item)) else { return false };
    let (lo, hi) = control.range();
    points.clamp(lo, ceiling(group, item, hi));
    crate::output::wake();
    s.tx.push(LaneCommand { control: Some(control), lane: Some((clock, points)) }).is_ok()
}

/// Stops the lane on `[group],item`, or every lane when `None`.
pub fn clear_lane(key: Option<(&str, &str)>) -> bool {
    let mut s = SENDER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = s.as_mut() else { return false };
    let control = match key {
        Some((g, i)) => match s.registry.upgrade().and_then(|r| r.get(g, i)) {
            Some(c) => Some(c),
            None => return false,
        },
        None => None,
    };
    s.tx.push(LaneCommand { control, lane: None }).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_control::Behavior;

    fn lane(points: &[(f64, f64, Shape)]) -> (Lanes, ControlHandle) {
        let reg = ControlRegistry::new();
        let c = reg.create("[Channel1]", "volume", 0.0, 0.0, 1.0, Behavior::Linear);
        let (mut l, _tx) = Lanes::new(48_000.0);
        let mut p = Points::new();
        for &(b, v, s) in points {
            assert!(p.push(b, v, s));
        }
        l.add(c.clone(), &p, None, |b| b * 100.0);
        (l, c)
    }

    #[test]
    fn linear_reaches_each_point() {
        let (mut l, c) = lane(&[(1.0, 1.0, Shape::Linear)]);
        l.run(50, |_, _| None);
        assert!((c.get() - 0.5).abs() < 0.01);
        l.run(50, |_, _| None);
        assert!((c.get() - 1.0).abs() < 1e-9);
        l.run(32, |_, _| None);
        assert!(!l.active());
    }

    #[test]
    fn step_still_ramps() {
        let (mut l, c) = lane(&[(0.0, 1.0, Shape::Step)]);
        l.run(1, |_, _| None);
        assert!(c.get() > 0.0 && c.get() < 0.1, "{}", c.get());
        l.run(100, |_, _| None);
        assert_eq!(c.get(), 1.0);
    }

    #[test]
    fn a_press_carries_its_frame() {
        let reg = ControlRegistry::new();
        let c = reg.push("[Sampler1]", "cue_gotoandplay");
        let (mut l, _tx) = Lanes::new(48_000.0);
        let mut p = Points::new();
        p.push(1.1, 1.0, Shape::Hold);
        p.push(2.0, 0.0, Shape::Hold);
        l.add(c.clone(), &p, None, |b| b * 100.0);
        l.run(96, |_, _| None);
        assert!(!c.get_bool() && l.pressed_at(&c).is_none());
        l.run(32, |_, _| None);
        assert!(c.get_bool());
        assert_eq!(l.pressed_at(&c), Some(110 - 96));
    }

    #[test]
    fn hold_waits_then_moves() {
        let (mut l, c) = lane(&[(0.0, 0.5, Shape::Step), (4.0, 1.0, Shape::Hold)]);
        l.run(150, |_, _| None);
        assert_eq!(c.get(), 0.5);
        l.run(250, |_, _| None);
        assert_eq!(c.get(), 1.0);
    }

    #[test]
    fn exp_and_scurve_shapes() {
        let pts = [
            Timed { frame: 0.0, value: 0.1, shape: Shape::Linear },
            Timed { frame: 100.0, value: 1.0, shape: Shape::Exp },
        ];
        assert!((eval(&pts, 50.0, 1.0).0 - 0.1f64.sqrt()).abs() < 1e-9);
        let pts = [
            Timed { frame: 0.0, value: 0.0, shape: Shape::Linear },
            Timed { frame: 100.0, value: 1.0, shape: Shape::SCurve },
        ];
        assert!(eval(&pts, 25.0, 1.0).0 < 0.25);
    }

    #[test]
    fn setup_landing_with_the_lane_does_not_cancel_it() {
        let (mut l, c) = lane(&[(100.0, 1.0, Shape::Linear)]);
        l.run(32, |_, _| None);
        c.set(0.9);
        l.run(32, |_, _| None);
        assert!(l.active() && c.get() > 0.89 && c.lane_written());
    }

    #[test]
    fn a_followed_lane_moves_with_its_deck() {
        let reg = ControlRegistry::new();
        let c = reg.create("[Channel1]", "volume", 0.0, 0.0, 1.0, Behavior::Linear);
        let (mut l, _tx) = Lanes::new(48_000.0);
        let mut p = Points::new();
        p.push(2.1, 1.0, Shape::Hold);
        l.add(c.clone(), &p, Some((0, 0.0)), |b| b * 100.0);
        // The deck slowed to half: beat 2 (the hold snapped to the quarter) now lands at frame 400.
        l.run(300, |_, b| Some(b * 200.0 - 0.0));
        assert_eq!(c.get(), 0.0);
        l.run(150, |_, b| Some(b * 200.0 - 300.0));
        assert_eq!(c.get(), 1.0);
    }

    #[test]
    fn a_hand_cancels_the_lane() {
        let (mut l, c) = lane(&[(100.0, 1.0, Shape::Linear)]);
        l.run(3000, |_, _| None);
        c.set(0.7);
        l.run(32, |_, _| None);
        assert_eq!(c.get(), 0.7);
        assert!(!l.active());
    }

    #[test]
    fn a_pulse_plays_more_steps_than_points() {
        let reg = ControlRegistry::new();
        let c = reg.create("[Sampler1]", "cue_gotoandplay", 0.0, 0.0, 1.0, Behavior::Linear);
        let (mut l, _tx) = Lanes::new(48_000.0);
        let q = Pulse { div: 0.25, steps: 200, density: [1.0; 2], duty: 0.5, on: 1.0, every: 1, ..Pulse::default() };
        l.add(c.clone(), &Points::new().with_pulse(q), None, |b| b * 3200.0);
        let (mut presses, mut was) = (0, 0.0);
        for _ in 0..(200 * 800 / 32 + 10) {
            l.run(32, |_, _| None);
            let v = c.get();
            presses += usize::from(v > 0.5 && was <= 0.5);
            // Never a jump: every move ramps.
            assert!((v - was).abs() <= 32.0 / 72.0 + 1e-9, "{was} -> {v}");
            was = v;
        }
        assert_eq!(presses, 200);
        assert!(!l.active() && q.steps().count() == 200 && (q.beats() - 50.0).abs() < 1e-9);
    }

    #[test]
    fn a_toggle_pulse_trades_and_takes_turns() {
        let q = Pulse { div: 1.0, steps: 8, density: [1.0; 2], toggle: true, on: 1.0, ..Pulse::default() };
        assert!(q.steps().all(|s| s.2));
        let swung = Pulse { swing: 0.3, accel: 0.4, duty: 0.9, ..q };
        let steps: Vec<_> = swung.steps().collect();
        assert!(steps.windows(2).all(|w| w[1].0 > w[0].0 + swung.held(w[0].1)));
        assert!(steps.iter().all(|s| s.1 >= SHORTEST_STEP));
    }

    #[test]
    fn headroom_caps_boosts() {
        assert_eq!(ceiling("[Channel1]", "pregain", 4.0), std::f64::consts::SQRT_2);
        assert_eq!(ceiling("[Master]", "crossfader", 1.0), 1.0);
    }
}
