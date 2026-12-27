//! How the player moves: springs that can be sent somewhere else mid-flight, and lists that keep going when flung
//! and give at their ends.

use std::time::Instant;

/// How a spring feels: how hard it pulls, and how much of its swing it keeps (1 settles without passing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feel(pub f32, pub f32);

/// A control answering a finger.
pub const SNAP: Feel = Feel(520.0, 0.9);
/// A sheet or a page arriving.
pub const GLIDE: Feel = Feel(210.0, 1.0);
/// The share of a press's give shown on the frame the finger lands.
const PRESS_AT_ONCE: f32 = 0.7;
/// Something that lands with a little bounce.
pub const BOUNCE: Feel = Feel(330.0, 0.55);
/// Glass sliding into place: quick, and still with barely a sway.
pub const SETTLE: Feel = Feel(420.0, 0.86);

#[derive(Clone, Copy, Debug, Default)]
pub struct Spring {
    pub at: f32,
    vel: f32,
}

impl Spring {
    /// Moves toward `to` for `dt` seconds; within `near` of it and slow, it is there.
    pub fn step(&mut self, to: f32, dt: f32, feel: Feel, near: f32) -> bool {
        // At rest where it is wanted: nothing pulls it.
        if self.at == to && self.vel == 0.0 && near > 0.0 {
            return false;
        }
        let steps = (dt / 0.004).ceil().clamp(1.0, 32.0);
        let h = dt / steps;
        let drag = 2.0 * feel.1 * feel.0.sqrt();
        for _ in 0..steps as usize {
            self.vel += (feel.0 * (to - self.at) - drag * self.vel) * h;
            self.at += self.vel * h;
        }
        let there = !self.at.is_finite() || ((self.at - to).abs() < near && self.vel.abs() < near * 20.0);
        if there {
            *self = Self { at: to, vel: 0.0 };
        }
        !there
    }
}

#[derive(Debug)]
struct Kept {
    spring: Spring,
    seen: u64,
    live: bool,
}

/// The springs of everything on screen, each kept by a key of its owner's choosing.
#[derive(Debug)]
pub struct Springs {
    kept: std::collections::HashMap<u64, Kept>,
    frame: u64,
    last: Instant,
    /// Seconds since the frame before, never long enough to throw a spring.
    pub dt: f32,
    /// Seconds since the player was first drawn, for what moves on its own.
    pub clock: f32,
    /// A step handed in by a test, so it can count frames without waiting on the wall clock.
    pub step: Option<f32>,
}

impl Default for Springs {
    fn default() -> Self {
        Self { kept: std::collections::HashMap::new(), frame: 0, last: Instant::now(), dt: 0.0, clock: 0.0, step: None }
    }
}

/// A key for a spring: what it moves, and which one of those.
pub const fn key(kind: u32, n: u32) -> u64 {
    (kind as u64) << 32 | n as u64
}

impl Springs {
    /// Starts a frame: measures the time passed and lets go of springs nothing asked after for a while.
    pub fn begin(&mut self) {
        self.dt = self.step.unwrap_or_else(|| crate::clock::since(self.last, 0.05));
        self.last = Instant::now();
        self.clock += self.dt;
        self.frame += 1;
        let frame = self.frame;
        self.kept.retain(|_, k| frame - k.seen < 90);
    }

    /// The spring `key` a frame nearer `to`, starting from `from` when it was not drawn of late. `near` is the distance that
    /// counts as arrived: a thousandth for a share of one, a third for pixels.
    pub fn from(&mut self, key: u64, from: f32, to: f32, feel: Feel, near: f32) -> f32 {
        let (dt, frame) = (self.dt, self.frame);
        let fresh = Kept { spring: Spring { at: from, vel: 0.0 }, seen: frame, live: false };
        let k = self.kept.entry(key).or_insert(fresh);
        // One not drawn for a while starts over.
        if frame - k.seen > 2 {
            k.spring = Spring { at: from, vel: 0.0 };
        }
        k.seen = frame;
        k.live = k.spring.step(to, dt, feel, near);
        k.spring.at
    }

    /// The size of a thing under a finger: `to` while `down`, else whole. A press shows on its first frame, most of
    /// its way given at once; the spring only finishes it, and brings it back on letting go.
    pub fn press(&mut self, key: u64, down: bool, to: f32, feel: Feel) -> f32 {
        if down {
            let frame = self.frame;
            let k =
                self.kept.entry(key).or_insert(Kept { spring: Spring { at: 1.0, vel: 0.0 }, seen: frame, live: false });
            let rested = frame - k.seen > 2 || (k.spring.at == 1.0 && k.spring.vel == 0.0);
            if rested {
                k.spring = Spring { at: 1.0 + (to - 1.0) * PRESS_AT_ONCE, vel: 0.0 };
            }
            k.seen = frame;
        }
        self.from(key, 1.0, if down { to } else { 1.0 }, feel, 0.001)
    }

    /// The frame being drawn, counted from the first.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Puts the spring `key` at `at` from here, to go on from there to wherever it is next asked to go.
    pub fn set(&mut self, key: u64, at: f32) {
        self.throw(key, at, 0.0);
    }

    /// Puts the spring `key` at `at` moving at `vel` a second, as a finger let go of it: it carries on from there.
    pub fn throw(&mut self, key: u64, at: f32, vel: f32) {
        let frame = self.frame;
        let k = self.kept.entry(key).or_insert(Kept { spring: Spring { at, vel }, seen: frame, live: true });
        k.spring = Spring { at, vel };
        k.seen = frame;
    }

    /// A share of one, on its way to `to`.
    pub fn unit(&mut self, key: u64, to: f32, feel: Feel) -> f32 {
        self.from(key, to, to, feel, 0.001)
    }

    /// A place in pixels, on its way to `to`.
    pub fn px(&mut self, key: u64, to: f32, feel: Feel) -> f32 {
        self.from(key, to, to, feel, 0.3)
    }

    /// Whether anything drawn this frame is still on its way.
    pub fn moving(&self) -> bool {
        self.kept.values().any(|k| k.live && k.seen == self.frame)
    }
}

/// How far a row moves out of line as it first comes into sight, and how long it takes to come back in.
const ARRIVE: f32 = 26.0;
const ARRIVING: f32 = 0.45;

/// One list's rows already seen and those now sliding in.
#[derive(Debug)]
struct Arrival {
    list: u32,
    /// What the list holds, so rows of new content slide in afresh.
    what: u64,
    /// The rows already come into sight, first to last: rows come into sight in order.
    seen: Option<(usize, usize)>,
    /// Rows sliding in, with how far in they are, 0 to 1; dropped once in.
    coming: Vec<(usize, f32)>,
    /// The frame it was last drawn and stepped in.
    frame: u64,
}

/// Rows that slide into line once, as they first come into sight, and then stand in line wherever they lie.
/// Kept per list: the range of rows seen and the few still arriving. A list not drawn for a few frames, or
/// holding something else, is forgotten, so its rows slide in again when it comes back.
#[derive(Debug, Default)]
pub struct Arrivals {
    lists: Vec<Arrival>,
}

impl Arrivals {
    /// How far right row `n` of `list`, holding `what`, stands this frame `frame`, `dt` seconds after the last.
    pub fn offset(&mut self, list: u32, what: u64, n: usize, frame: u64, dt: f32) -> f32 {
        self.lists.retain(|a| a.frame + 2 >= frame);
        let at = match self.lists.iter().position(|a| a.list == list) {
            Some(i) => i,
            None => {
                self.lists.push(Arrival { list, what, seen: None, coming: Vec::new(), frame });
                self.lists.len() - 1
            }
        };
        let a = &mut self.lists[at];
        if a.what != what {
            (a.what, a.seen) = (what, None);
            a.coming.clear();
        }
        if a.frame != frame {
            a.frame = frame;
            for c in &mut a.coming {
                c.1 += dt / ARRIVING;
            }
            a.coming.retain(|c| c.1 < 1.0);
        }
        match a.seen {
            Some((lo, hi)) if (lo..=hi).contains(&n) => {}
            seen => {
                a.seen = Some(seen.map_or((n, n), |(lo, hi)| (lo.min(n), hi.max(n))));
                a.coming.push((n, 0.0));
            }
        }
        let k = a.coming.iter().find(|c| c.0 == n).map_or(1.0, |c| c.1);
        (1.0 - k).powi(3) * ARRIVE
    }

    /// Forgets the lists not drawn lately, at the start of frame `frame`: a page left while its rows slid in
    /// would otherwise keep the screen drawing for ever.
    pub fn begin(&mut self, frame: u64) {
        self.lists.retain(|a| a.frame + 2 >= frame);
    }

    /// Whether any row is still sliding in.
    pub fn moving(&self) -> bool {
        self.lists.iter().any(|a| !a.coming.is_empty())
    }

    /// How many rows are kept sliding in, for the tests.
    #[cfg(test)]
    pub fn kept(&self) -> usize {
        self.lists.iter().map(|a| a.coming.len()).sum()
    }
}

/// A list's place: dragged, flung to glide on and slow to a stop, and sprung back from past its ends. Flung again
/// while still gliding the same way, it goes on faster.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scroll {
    pub at: f32,
    vel: f32,
    /// The farthest it goes, set by whoever draws the list.
    pub max: f32,
    held: bool,
    moved: Option<Instant>,
    /// The speed it was gliding at when the finger came down, for a fling after it to build on.
    gliding: f32,
    /// When it last moved, for its bar to fade after.
    stirred: Option<Instant>,
    /// The finger now on it came down with the list at its top: only such a pull looks again.
    from_top: bool,
    /// A glide back to the top asked for by the bar of pages: where it set off, how long it has gone and how
    /// long it takes, in seconds.
    homing: Option<(f32, f32, f32)>,
}

/// The fastest a list glides, in points a second.
const FASTEST: f32 = 16_000.0;
/// How quickly a glide slows, a share of its speed lost each second: near the phone's own lists, so a fling
/// lands where the eye expects instead of sliding on.
const FRICTION: f32 = 2.6;
/// Below this a glide is over, in points a second; slower than this the eye sees only a creep.
const STOPS_AT: f32 = 40.0;
/// A list gliding faster than this when touched is only stopped by the touch, not tapped through.
const CAUGHT: f32 = 150.0;
/// How long a list's bar stays after it stops.
const BAR_STAYS: f32 = 0.9;

/// The farthest a list is pulled past an end, in points.
const STRETCH: f32 = 200.0;

/// Where a list at `at` is, past an end of `0..=max`, drawn as [`STRETCH`] bends a finger that went `f` past it:
/// a third of the way at first, never all of [`STRETCH`].
fn stretched(f: f32, max: f32) -> f32 {
    let bend = |over: f32| STRETCH * (1.0 - (-over / (3.0 * STRETCH)).exp());
    if f < 0.0 {
        -bend(-f)
    } else if f > max {
        max + bend(f - max)
    } else {
        f
    }
}

/// Where the finger is that put the list at `at`: [`stretched`] undone.
fn finger(at: f32, max: f32) -> f32 {
    let unbend = |over: f32| -3.0 * STRETCH * (1.0 - (over / STRETCH).min(0.999)).ln();
    if at < 0.0 {
        -unbend(-at)
    } else if at > max {
        max + unbend(at - max)
    } else {
        at
    }
}

/// `at` points moved onto the nearest whole pixel at `scale` pixels a point.
pub fn snap(at: f32, scale: f32) -> f32 {
    if scale > 0.0 { (at * scale).round() / scale } else { at }
}

impl Scroll {
    /// Where the list is drawn at `scale` pixels a point: on a whole pixel, as its words are, so rows and their
    /// words move together and never step a pixel against each other while it scrolls.
    pub fn shown(&self, scale: f32) -> f32 {
        snap(self.at, scale)
    }

    /// Moves with a finger that went `d` along the list. Past an end it follows at a third at first and less the
    /// farther it goes, never more than [`STRETCH`] past: a long pull leaves the end of the list in sight.
    pub fn drag(&mut self, d: f32) {
        let now = crate::clock::now();
        if !self.held {
            self.homing = None;
            self.gliding = self.vel;
            self.vel = 0.0;
            self.from_top = self.at <= 0.0;
        }
        let max = self.max.max(0.0);
        let to = stretched(finger(self.at, max) - d, max);
        let step = self.at - to;
        self.at = to;
        if let Some(t) = self.moved {
            let dt = now.duration_since(t).as_secs_f32().clamp(0.002, 0.1);
            self.vel += (-step / dt - self.vel) * 0.5;
        }
        self.moved = Some(now);
        self.stirred = Some(now);
        self.held = true;
    }

    /// A finger comes down on the list: a glide stops under it at once, as on the phone's own lists. Its speed
    /// is kept for a fling after it to build on. Says whether it was gliding fast enough that the touch was to
    /// stop it, not to tap what is under it.
    pub fn catch(&mut self) -> bool {
        let at = self.at.clamp(0.0, self.max.max(0.0));
        if self.held || self.vel == 0.0 || at != self.at {
            return false;
        }
        let fast = self.vel.abs() > CAUGHT;
        self.from_top = at <= 0.0;
        self.gliding = self.vel;
        self.vel = 0.0;
        self.held = true;
        fast
    }

    /// Whether the finger on it, come down at the top, has pulled it down past `PULL_TO_REFRESH`.
    pub fn pulled(&self) -> bool {
        self.held && self.from_top && self.at < -super::PULL_TO_REFRESH
    }

    /// Let go at a speed of the test's choosing, in points a second: a finger's own is read off the clock.
    #[cfg(test)]
    pub fn fling(&mut self, speed: f32) {
        (self.held, self.moved, self.vel) = (false, None, speed);
    }

    /// The finger lifts: the list keeps the speed it had, and what it was gliding at before if the same way,
    /// unless it had come to rest under the finger.
    pub fn release(&mut self) {
        if !self.held {
            return;
        }
        self.held = false;
        if self.moved.is_none_or(|t| crate::clock::elapsed(t).as_millis() > 90) {
            self.vel = 0.0;
        } else if self.gliding * self.vel > 0.0 {
            self.vel += self.gliding * 0.9;
        }
        self.gliding = 0.0;
        self.vel = self.vel.clamp(-FASTEST, FASTEST);
        self.moved = None;
    }

    /// A wheel or a key: straight there, kept within the ends.
    pub fn nudge(&mut self, d: f32) {
        self.homing = None;
        self.at = (self.at + d).clamp(0.0, self.max.max(0.0));
        self.vel = 0.0;
        self.stirred = Some(crate::clock::now());
    }

    /// Straight to `k` of the way down, 0 to 1, as its bar is dragged.
    pub fn place(&mut self, k: f32) {
        self.homing = None;
        self.at = k.clamp(0.0, 1.0) * self.max.max(0.0);
        self.vel = 0.0;
        self.stirred = Some(crate::clock::now());
    }

    /// A frame of going on: gliding and slowing, and pulled back from past an end, running a little way past it
    /// first if it was gliding fast.
    pub fn step(&mut self, dt: f32) {
        if self.held {
            return;
        }
        // A place lost to a bad sum would keep the screen drawing for ever; it starts over at the top.
        if !self.at.is_finite() || !self.vel.is_finite() {
            (self.at, self.vel) = (0.0, 0.0);
        }
        if let Some((from, gone, takes)) = self.homing {
            // Eased out: quick at first, settling softly on the top.
            // Arrived, it says so for one more frame, so a list whose place at rest is kept elsewhere takes the top.
            let k = ((gone + dt) / takes).clamp(0.0, 1.0);
            self.at = from * (1.0 - k).powi(3);
            self.homing = (gone < takes).then_some((from, gone + dt, takes));
            self.stirred = Some(crate::clock::now());
            return;
        }
        let max = if self.max.is_finite() { self.max.max(0.0) } else { 0.0 };
        let home = self.at.clamp(0.0, max);
        if home != self.at {
            // A spring back to the end, damped so as not to swing out again.
            self.vel += (home - self.at) * 180.0 * dt;
            self.vel *= (-dt * 22.0).exp();
            self.at += self.vel * dt;
            if (self.at - home).abs() < 0.5 && self.vel.abs() < 30.0 {
                self.at = home;
                self.vel = 0.0;
            }
        } else if self.vel != 0.0 {
            self.at += self.vel * dt;
            self.vel *= (-dt * FRICTION).exp();
            if self.vel.abs() < STOPS_AT {
                self.vel = 0.0;
            }
        }
        if self.vel != 0.0 {
            self.stirred = Some(crate::clock::now());
        }
    }

    /// Glides to the top in `takes` seconds from wherever it is, taking over a fling under way.
    pub fn glide_up(&mut self, takes: f32) {
        self.vel = 0.0;
        self.gliding = 0.0;
        self.homing = (self.at > 0.0).then_some((self.at, 0.0, takes.max(0.001)));
        if self.at < 0.0 {
            self.at = 0.0;
        }
    }

    /// Whether it is at its top and still there.
    pub fn at_top(&self) -> bool {
        self.at <= 0.5 && self.homing.is_none() && self.vel == 0.0
    }

    /// Whether a finger or a glide has it, so its place is its own to say.
    pub fn busy(&self) -> bool {
        self.held || self.moving()
    }

    pub fn moving(&self) -> bool {
        !self.held && (self.homing.is_some() || self.vel != 0.0 || self.at < 0.0 || self.at > self.max.max(0.0))
    }

    /// What keeps it from rest, for the log.
    pub fn why(&self) -> String {
        let how = if self.held {
            "held"
        } else if self.homing.is_some() {
            "gliding home"
        } else if self.vel != 0.0 {
            "gliding"
        } else if self.at < 0.0 || self.at > self.max.max(0.0) {
            "past an end"
        } else {
            "its bar fading"
        };
        format!("{how} at {:.0} of {:.0}, {:.0} pt/s", self.at, self.max, self.vel)
    }

    /// How much of its bar shows, 1 while it moves down to 0 a little after it stops.
    pub fn bar(&self) -> f32 {
        if self.held {
            return 1.0;
        }
        self.stirred.map_or(0.0, |t| {
            (1.0 - (crate::clock::elapsed(t).as_secs_f32() - BAR_STAYS * 0.5) / (BAR_STAYS * 0.5)).clamp(0.0, 1.0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row's words are rounded to whole pixels; its pane is not. On the player's 2.36 a scroll offset in thirds
    /// of a pixel made the gap between them change from frame to frame: the shaking the owner saw.
    #[test]
    fn rows_and_their_words_move_together_at_every_offset() {
        let scale = 2.36;
        let gap = |at: f32| {
            let pane = (37.3 - at) * scale;
            let words = (pane + 11.7 * scale).round();
            words - pane
        };
        let mut raw = Vec::new();
        let mut drawn = Vec::new();
        let mut moved = Vec::new();
        for n in 0..40 {
            let at = n as f32 / (3.0 * scale);
            let s = Scroll { at, ..Scroll::default() };
            raw.push(gap(at));
            drawn.push(gap(s.shown(scale)));
            moved.push(s.shown(scale) * scale);
        }
        let spread =
            |v: &[f32]| v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min);
        assert!(spread(&raw) > 0.5, "the raw offset does make words step against their row");
        assert!(spread(&drawn) < 1e-3, "words moved against their row by {} px", spread(&drawn));
        assert!(moved.iter().all(|m| (m - m.round()).abs() < 1e-3), "a list moved by part of a pixel");
    }
    #[test]
    fn a_list_left_while_its_rows_slide_in_lets_the_screen_rest() {
        let mut a = Arrivals::default();
        a.offset(1, 7, 0, 1, 1.0 / 60.0);
        assert!(a.moving());
        for frame in 2..10 {
            a.begin(frame);
        }
        assert!(!a.moving(), "no row of a list no longer drawn is kept moving");
    }

    #[test]
    fn a_touch_stops_a_glide_and_a_slow_one_is_tapped_through() {
        let mut l = Scroll { max: 10_000.0, vel: 2000.0, ..Scroll::default() };
        assert!(l.catch());
        l.step(0.1);
        assert_eq!(l.at, 0.0);
        l.release();
        assert!(!l.moving());
        let mut l = Scroll { max: 10_000.0, vel: 100.0, ..Scroll::default() };
        assert!(!l.catch());
    }

    #[test]
    fn a_spring_arrives_and_stays() {
        let mut s = Spring::default();
        let mut live = true;
        for _ in 0..200 {
            live = s.step(1.0, 0.016, BOUNCE, 0.001);
        }
        assert!(!live && s.at == 1.0);
    }

    #[test]
    fn a_spring_turned_mid_flight_goes_the_new_way() {
        let mut s = Spring::default();
        for _ in 0..5 {
            s.step(1.0, 0.016, GLIDE, 0.001);
        }
        let half = s.at;
        assert!(half > 0.0 && half < 1.0);
        for _ in 0..200 {
            s.step(0.0, 0.016, GLIDE, 0.001);
        }
        assert_eq!(s.at, 0.0);
    }

    #[test]
    fn a_second_fling_the_same_way_goes_faster() {
        let fling = |l: &mut Scroll| {
            l.moved = None;
            for _ in 0..4 {
                l.drag(-40.0);
                crate::clock::pass(std::time::Duration::from_millis(8));
            }
            l.release();
        };
        let mut l = Scroll { max: 1e6, ..Scroll::default() };
        fling(&mut l);
        let once = l.vel;
        assert!(once > 0.0);
        l.step(0.016);
        let carried = l.vel;
        fling(&mut l);
        // On top of the second fling's own speed comes nine tenths of the glide it caught.
        assert!(l.vel > carried * 0.9 + 1.0, "{once} then {}", l.vel);
    }

    #[test]
    fn a_glide_to_the_top_takes_over_a_fling_eases_and_then_rests() {
        let mut l = Scroll { max: 10_000.0, at: 3000.0, vel: 5000.0, ..Scroll::default() };
        l.glide_up(0.3);
        l.step(0.15);
        assert!(l.at > 0.0 && l.at < 1500.0, "eased: more than half way at half time, {}", l.at);
        l.step(0.15);
        assert_eq!(l.at, 0.0);
        l.step(0.016);
        assert!(!l.moving() && l.at_top());
        let mut quick = Scroll { max: 10_000.0, at: 3000.0, ..Scroll::default() };
        quick.glide_up(0.15);
        quick.step(0.15);
        assert_eq!(quick.at, 0.0, "the quicker glide is over in its own time");
    }

    #[test]
    fn a_row_slides_in_once_and_then_stands_in_line_wherever_it_lies() {
        let mut a = Arrivals::default();
        let dt = 1.0 / 120.0;
        // The page opens: the rows in sight arrive together.
        let first: Vec<f32> = (0..8).map(|n| a.offset(1, 7, n, 1, dt)).collect();
        assert!(first.iter().all(|&x| x == ARRIVE), "{first:?}");
        let mut frame = 1;
        for _ in 0..60 {
            frame += 1;
            for n in 0..8 {
                a.offset(1, 7, n, frame, dt);
            }
        }
        assert!((0..8).all(|n| a.offset(1, 7, n, frame, dt) == 0.0), "settled in line");
        assert_eq!(a.kept(), 0, "nothing kept once settled");
        assert!(!a.moving());
        // Scrolled: row 8 comes in and slides, the others stay in line, at rest and in motion.
        frame += 1;
        assert!(a.offset(1, 7, 8, frame, dt) > 0.0);
        assert_eq!(a.offset(1, 7, 3, frame, dt), 0.0);
        assert_eq!(a.kept(), 1);
        for _ in 0..60 {
            frame += 1;
            a.offset(1, 7, 8, frame, dt);
        }
        assert_eq!(a.offset(1, 7, 8, frame, dt), 0.0);
        assert_eq!(a.kept(), 0);
        // Scrolled back: rows seen before do not slide again.
        assert_eq!(a.offset(1, 7, 0, frame, dt), 0.0);
        // New content, or the page left and come back to: slides in again.
        assert!(a.offset(1, 8, 0, frame, dt) > 0.0);
        frame += 10;
        assert!(a.offset(2, 1, 0, frame, dt) > 0.0);
        assert!(a.offset(1, 8, 0, frame, dt) > 0.0, "a list left for a while is forgotten");
    }

    #[test]
    fn a_long_pull_past_an_end_stretches_only_so_far_and_comes_straight_back() {
        let mut l = Scroll { max: 1000.0, at: 900.0, ..Scroll::default() };
        l.drag(-100.0);
        assert_eq!(l.at, 1000.0, "inside the list it follows the finger");
        l.drag(-3.0);
        assert!((l.at - 1001.0).abs() < 0.01, "a third just past the end: {}", l.at);
        l.drag(-300.0);
        assert!(l.at > 1050.0 && l.at < 1100.0, "less than a third farther on: {}", l.at);
        l.drag(303.0);
        assert!((l.at - 1000.0).abs() < 0.5, "the same way back is where it was: {}", l.at);
        l.drag(-5000.0);
        assert!(l.at > 1190.0 && l.at < 1000.0 + STRETCH, "never more than the stretch: {}", l.at);
        let mut top = Scroll { max: 1000.0, ..Scroll::default() };
        top.drag(300.0);
        assert!(top.at < -super::super::PULL_TO_REFRESH, "a pull still refreshes: {}", top.at);
    }

    #[test]
    fn a_list_pulled_past_its_end_comes_back() {
        let mut l = Scroll { max: 100.0, ..Scroll::default() };
        l.drag(60.0);
        assert!(l.at < 0.0);
        l.release();
        for _ in 0..200 {
            l.step(0.016);
        }
        assert!(l.at == 0.0 && !l.moving());
    }
}
