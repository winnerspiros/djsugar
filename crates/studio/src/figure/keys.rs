//! Keys played live through a [`Figure`]: on the audio thread, without allocating. While the song plays an
//! arpeggio's steps fall on the song's own, to the sample; while it stands still they run on their own from the
//! first key.

use super::{Arp, Chord, Does, Figure, HITS, TONES};
use crate::graph::Clock;
use crate::tempo::{PPQ, TempoMap, Tick, swing};

/// The most keys held, notes sounding or about to, and notes told of at once.
const KEYS: usize = 24;
const NOTES: usize = 128;
/// Marks the key an echo came from: it goes its own way once struck.
const ECHO: u8 = 0x80;
/// The ticks after a step a key may still join it by.
const LATE: f64 = PPQ as f64 / 12.0;

/// A key held, or kept by the arpeggio's hold.
#[derive(Clone, Copy, Debug)]
struct Held {
    key: u8,
    velocity: f32,
    down: bool,
    /// Let go before the arpeggio came to a step: it goes once one has played.
    ends: bool,
    /// Its bend, pressure and slide.
    moves: [f32; 3],
}

/// A note about to start: `wait` frames from now and `ticks` more, for `len` frames, or as long as its key is down.
#[derive(Clone, Copy, Debug)]
struct Waiting {
    wait: f64,
    ticks: f64,
    len: f64,
    key: u8,
    bend: f32,
    velocity: f32,
    /// The key that asked for it, with [`ECHO`] for one that comes again, and which time that is.
    of: u8,
    nth: u8,
}

/// A note sounding, and the frames it has left.
#[derive(Clone, Copy, Debug)]
struct Sounding {
    left: f64,
    key: u8,
    bend: f32,
    of: u8,
    nth: u8,
}

/// A note to start or let go (velocity 0) at a frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Due {
    pub at: usize,
    pub key: u8,
    pub velocity: f32,
    /// Its bend, pressure and slide as it starts.
    pub moves: [f32; 3],
}

/// Where the frames asked for are: the block's clock, the first of them in it, and how many.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Now<'a> {
    pub tempo: &'a TempoMap,
    pub clock: Clock,
    pub from: usize,
    pub frames: usize,
}

/// A few things in a row, without allocating; no more go in once it is full.
#[derive(Clone, Copy, Debug)]
struct Few<T, const N: usize> {
    all: [Option<T>; N],
    len: usize,
}

impl<T: Copy, const N: usize> Few<T, N> {
    const NONE: Self = Few { all: [None; N], len: 0 };

    fn push(&mut self, t: T) -> bool {
        let room = self.len < N;
        if room {
            self.all[self.len] = Some(t);
            self.len += 1;
        }
        room
    }

    fn iter(&self) -> impl Iterator<Item = &T> {
        self.all[..self.len].iter().flatten()
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.all[..self.len].iter_mut().flatten()
    }

    /// Keeps those `f` says to, in order.
    fn retain(&mut self, mut f: impl FnMut(&mut T) -> bool) {
        let mut to = 0;
        for i in 0..self.len {
            if let Some(mut t) = self.all[i]
                && f(&mut t)
            {
                self.all[to] = Some(t);
                to += 1;
            }
        }
        self.len = to;
    }

    fn clear(&mut self) {
        self.len = 0;
    }
}

/// The keys of one track.
#[derive(Debug)]
pub(crate) struct Keys {
    figure: Figure,
    held: Few<Held, KEYS>,
    waiting: Few<Waiting, NOTES>,
    sounding: Few<Sounding, NOTES>,
    due: Few<Due, NOTES>,
    /// The arpeggio's next step since its keys went down, and that nothing of it has played yet.
    step: u64,
    fresh: bool,
    /// Whole frames since the run began, while the song stands still, so that no step falls in two blocks.
    clock: u64,
    /// The step struck last, and the ticks since.
    last: (u64, f64),
    /// Chords struck, for a strum that goes up and down.
    struck: u64,
    /// Frames to a tick, as last heard.
    per: f64,
}

impl Keys {
    pub(crate) fn new(figure: Figure, rate: f32) -> Self {
        Keys {
            figure,
            held: Few::NONE,
            waiting: Few::NONE,
            sounding: Few::NONE,
            due: Few::NONE,
            step: 0,
            fresh: true,
            clock: 0,
            last: (0, 0.0),
            struck: 0,
            per: f64::from(rate) * 0.5 / PPQ as f64,
        }
    }

    fn runs(&self) -> bool {
        self.figure.arp.order != Arp::Off
    }

    /// Whether something starts or ends by itself soon.
    pub(crate) fn busy(&self) -> bool {
        self.runs() && self.held.len > 0 || self.waiting.len > 0 || self.sounding.iter().any(|s| s.left.is_finite())
    }

    pub(crate) fn figure(&self) -> Figure {
        self.figure
    }

    /// Goes on after an edit with the track's `figure` as it is now; `same` when what sounds goes on sounding.
    pub(crate) fn take_up(&mut self, figure: Figure, same: bool) {
        let ran = self.runs();
        self.figure = figure;
        if ran != self.runs() {
            // A chord held is the arpeggio's from here on, or its notes end with it.
            self.waiting.clear();
            self.sounding.iter_mut().for_each(|s| s.left = 0.0);
            (self.step, self.fresh) = (0, true);
        }
        if !(self.runs() && figure.arp.hold) {
            // One let go before its first step still has that to play.
            let (runs, all) = (self.runs(), self.held);
            all.iter().filter(|h| !h.down && !h.ends).for_each(|h| self.cut_short(h.key));
            self.held.retain(|h| h.down || h.ends && runs);
        }
        if !same {
            self.hush();
        }
    }

    /// The instrument let everything go; the keys are still down.
    pub(crate) fn hush(&mut self) {
        self.waiting.clear();
        self.sounding.clear();
    }

    /// Every key let go too.
    pub(crate) fn clear(&mut self) {
        self.hush();
        self.held.clear();
        (self.step, self.fresh) = (0, true);
    }

    /// A key pressed.
    pub(crate) fn press(&mut self, key: u8, velocity: f32) {
        let key = key & 127;
        // Held on by the arpeggio, the last keys make way for the next.
        if self.held.iter().all(|h| !h.down && !h.ends) {
            let kept: Few<Held, KEYS> = std::mem::replace(&mut self.held, Few::NONE);
            kept.iter().for_each(|h| self.cut_short(h.key));
            (self.step, self.fresh) = (0, true);
        }
        self.held.retain(|h| h.key != key);
        self.held.push(Held { key, velocity, down: true, ends: false, moves: [0.0; 3] });
        if self.runs() {
            // A chord's fingers land one after another: all at once, the late ones join the step just struck.
            let a = &self.figure.arp;
            let (k, past) = self.last;
            let all = a.order == Arp::Chord || a.at(k).does == Does::Chord;
            if all && !self.fresh && past < LATE.min(a.step as f64 / 2.0) {
                self.strike(k, 0.0, past, Some(key));
            }
            return;
        }
        let c = if self.figure.drums { Chord::default() } else { self.figure.chord };
        self.waiting.retain(|w| w.of != key);
        for (to, tones, weight) in c.over(key, c.way.down(self.struck)) {
            let (ticks, velocity) = (tones as f64 * c.strum.max(0) as f64, velocity * weight);
            self.sound(Waiting { wait: 0.0, ticks, len: f64::INFINITY, key: to, bend: 0.0, velocity, of: key, nth: 0 });
        }
        self.struck += 1;
    }

    /// A key let go; the arpeggio's hold keeps it only when it `may`.
    pub(crate) fn release(&mut self, key: u8, may: bool) {
        let key = key & 127;
        if self.runs() {
            let hold = may && self.figure.arp.hold;
            let fresh = self.fresh;
            self.held.iter_mut().filter(|h| h.key == key).for_each(|h| (h.down, h.ends) = (false, fresh && !hold));
            self.held.retain(|h| h.down || h.ends || hold || h.key != key);
            if !hold {
                self.cut_short(key);
            }
        } else {
            self.held.retain(|h| h.key != key);
            // Tapped between two blocks it still sounds, a moment.
            self.waiting.retain(|w| {
                if w.of == key {
                    w.len = 1.0;
                }
                w.of != key || w.wait <= 0.0 && w.ticks <= 0.0
            });
        }
        self.sounding.iter_mut().filter(|s| s.of == key && s.left.is_infinite()).for_each(|s| s.left = 0.0);
        // Its echoes last as long as it did, each from when it came.
        let (of, per, step) = (key | ECHO, self.per, self.figure.echoes.step.max(1) as f64);
        let after = |nth: u8| f64::from(nth) * step * per;
        for w in self.waiting.iter_mut().filter(|w| w.of == of && w.len.is_infinite()) {
            w.len = (after(w.nth) - w.wait - w.ticks * per).max(1.0);
        }
        let held = self.sounding.iter_mut().filter(|s| s.of == of && s.left.is_infinite());
        held.for_each(|s| s.left = after(s.nth));
    }

    /// Has `w` played, and its echoes after it. They take half the room at most, so that notes always find some.
    fn sound(&mut self, w: Waiting) {
        self.waiting.push(w);
        let (e, mut velocity) = (self.figure.echoes, w.velocity);
        for nth in 1..=e.count {
            velocity *= e.fall;
            let by = i32::from(e.pitch) * i32::from(nth);
            let to = i32::from(w.key) + by;
            let off = !self.figure.drums && !(0..128).contains(&to);
            if velocity <= 0.01 || off || self.waiting.len >= NOTES / 2 {
                break;
            }
            let (key, bend) = if self.figure.drums { (w.key, w.bend + by as f32) } else { (to as u8, w.bend) };
            let ticks = w.ticks + f64::from(nth) * e.step.max(1) as f64;
            self.waiting.push(Waiting { ticks, key, bend, velocity, of: w.of | ECHO, nth, ..w });
        }
    }

    /// What the arpeggio made of `key` ends within a step, however long its ties would hold it.
    fn cut_short(&mut self, key: u8) {
        let most = self.figure.arp.step.max(1) as f64 * self.per;
        self.waiting.retain(|w| w.of != key || w.wait < most);
        self.waiting.iter_mut().filter(|w| w.of == key).for_each(|w| w.len = w.len.min(most));
        self.sounding.iter_mut().filter(|s| s.of == key && s.left.is_finite()).for_each(|s| s.left = s.left.min(most));
    }

    /// A key bent, pressed or slid: `tell` hears of each note it sounds now.
    pub(crate) fn moved(&mut self, key: u8, moves: [f32; 3], mut tell: impl FnMut(u8, [f32; 3])) {
        self.held.iter_mut().filter(|h| h.key == key).for_each(|h| h.moves = moves);
        for s in self.sounding.iter().filter(|s| s.of == key) {
            tell(s.key, [moves[0] + s.bend, moves[1], moves[2]]);
        }
    }

    /// The notes the arpeggio takes from the keys held, in its order, each once.
    fn pool(&self) -> Few<(u8, f32, u8), { KEYS * TONES }> {
        let mut out = Few::NONE;
        let c = if self.figure.drums { Chord::default() } else { self.figure.chord };
        let mut seen = 0u128;
        for h in self.held.iter() {
            for (key, _, weight) in c.over(h.key, false) {
                if seen & (1 << key) == 0 {
                    seen |= 1 << key;
                    out.push((key, h.velocity * weight, h.key));
                }
            }
        }
        if self.figure.arp.order != Arp::Played {
            out.all[..out.len].sort_unstable_by_key(|n| n.map(|n| n.0));
        }
        out
    }

    /// Plays step `k` of the run, `wait` frames from now, its first `past` ticks gone by already; of one key alone
    /// when `only` says which.
    fn strike(&mut self, k: u64, wait: f64, past: f64, only: Option<u8>) {
        let (a, pool) = (self.figure.arp, self.pool());
        let s = a.at(k);
        let (at, octave) = a.pick(a.taken(k), pool.len, 0);
        let whole = a.order == Arp::Chord || s.does == Does::Chord;
        let (from, to) = if whole { (0, pool.len) } else { (at, (at + 1).min(pool.len)) };
        for stroke in a.strokes(k).take(usize::from(HITS)) {
            let (on, off) = (stroke.at as f64, (stroke.at + stroke.len) as f64);
            if off <= past {
                continue;
            }
            for &(key, velocity, of) in pool.all[from..to].iter().flatten().filter(|n| only.is_none_or(|o| o == n.2)) {
                let (key, bend) = self.figure.moved(key, octave * 12 + i32::from(s.shift));
                self.sound(Waiting {
                    wait: wait + (on - past).max(0.0) * self.per,
                    ticks: 0.0,
                    len: ((off - on.max(past)) * self.per).max(1.0),
                    key,
                    bend,
                    velocity: (velocity * f32::from(s.level) / 100.0).clamp(0.001, 1.0),
                    of,
                    nth: 0,
                });
            }
        }
    }

    /// The song's tick step `k` falls on.
    fn line(&self, k: i64) -> Tick {
        let a = &self.figure.arp;
        swing(k * a.step.max(1), a.grid, a.swing)
    }

    /// The steps that fall in the frames `now`.
    fn steps(&mut self, now: &Now) {
        let a = self.figure.arp;
        let step = a.step.max(1);
        let (per, frames) = (self.per, now.frames as f64);
        let ticks = frames / per;
        if self.fresh {
            self.clock = 0;
        }
        let (start, since) = (now.clock.pos + now.from as u64, self.clock as f64);
        let tick = if now.clock.playing { now.tempo.tick_at(start as f64) } else { since / per };
        // While it plays a step falls on the very frame a written note there does.
        let place = |t: Tick| match now.clock.playing {
            true => now.tempo.sample_at(t as f64).round().max(0.0) - start as f64,
            false => (t as f64 * per).round() - since,
        };
        // The step the first key fell into plays at once if little of it is gone.
        if self.fresh && now.clock.playing {
            let near = (tick as i64).div_euclid(step);
            let into =
                (near - 1..=near + 1).filter(|k| *k >= 0 && place(self.line(*k)) < 0.0).max_by_key(|k| self.line(*k));
            if let Some(k) = into {
                let past = tick - self.line(k) as f64;
                if past <= step as f64 / 2.0 {
                    self.count(k as u64, 0.0, past);
                }
            }
        }
        // Swing puts a short step past the ones after it, so all it may have brought here are looked at.
        let late = (a.grid as f64 * 0.5 * f64::from(a.swing.clamp(0.0, 1.0))) as i64;
        let first = (tick as i64 - late).div_euclid(step) - 1;
        for k in first.max(0)..=((tick + ticks) as i64).div_euclid(step) + 1 {
            let at = place(self.line(k));
            if at >= 0.0 && at < frames {
                self.count(k as u64, at, 0.0);
            }
        }
        self.clock += now.frames as u64;
        self.last.1 += ticks;
    }

    /// Plays the next step, which is step `k` of the song.
    fn count(&mut self, k: u64, wait: f64, past: f64) {
        let k = if self.figure.arp.restart { self.step } else { k };
        self.strike(k, wait, past, None);
        self.last = (k, past - wait / self.per);
        self.step += 1;
        self.fresh = false;
        let all = self.held;
        all.iter().filter(|h| h.ends).for_each(|h| self.cut_short(h.key));
        self.held.retain(|h| !h.ends);
    }

    /// What starts and ends in the frames `now`, in order.
    pub(crate) fn play(&mut self, now: &Now) -> impl Iterator<Item = Due> + '_ {
        self.due.clear();
        let tick = now.tempo.tick_at((now.clock.pos + now.from as u64) as f64);
        let bpm = now.tempo.bpm_at(tick as Tick).max(1.0);
        let per = now.tempo.rate() * 60.0 / (bpm * PPQ as f64);
        if per != self.per {
            // At another tempo the run is as many ticks along.
            self.clock = (self.clock as f64 / self.per * per).ceil() as u64;
            self.per = per;
        }
        if self.runs() && self.held.len > 0 {
            self.steps(now);
        }
        let frames = now.frames as f64;
        let Keys { waiting, sounding, due, held, per, .. } = self;
        let last = now.frames.saturating_sub(1);
        for w in waiting.iter_mut() {
            w.wait += std::mem::take(&mut w.ticks) * *per;
        }
        // In the order they start, so the later of two on one key is the one that sounds on.
        waiting.all[..waiting.len].sort_unstable_by(|a, b| {
            let of = |w: &Option<Waiting>| w.map_or(f64::INFINITY, |w| w.wait);
            of(a).total_cmp(&of(b))
        });
        waiting.retain(|w| {
            // With no room left to tell of it now, it is told of next.
            if w.wait >= frames || due.len + 2 > NOTES || sounding.len == NOTES {
                w.wait = (w.wait - frames).max(0.0);
                return true;
            }
            let at = (w.wait as usize).min(last);
            sounding.retain(|s| {
                if s.key == w.key {
                    due.push(Due { at, key: s.key, velocity: 0.0, moves: [0.0; 3] });
                }
                s.key != w.key
            });
            let moves = held.iter().find(|h| h.key == w.of).map_or([0.0; 3], |h| h.moves);
            let moves = [moves[0] + w.bend, moves[1], moves[2]];
            due.push(Due { at, key: w.key, velocity: w.velocity, moves });
            sounding.push(Sounding { left: w.wait + w.len, key: w.key, bend: w.bend, of: w.of, nth: w.nth });
            false
        });
        sounding.retain(|s| {
            let ends = s.left < frames;
            if ends && due.push(Due { at: (s.left as usize).min(last), key: s.key, velocity: 0.0, moves: [0.0; 3] }) {
                return false;
            }
            s.left = (s.left - frames).max(0.0);
            true
        });
        // Those that end first, where one starts as another ends.
        due.all[..due.len].sort_unstable_by_key(|d| d.map(|d| (d.at, d.velocity > 0.0, d.key)));
        self.due.iter().copied()
    }
}

/// The keys of a track played live somewhere else than in the engine, such as out of a MIDI port.
#[derive(Debug)]
pub struct Player {
    keys: Keys,
    tempo: TempoMap,
}

impl Player {
    /// With the song's `tempo`, prepared for the rate its frames are counted at.
    pub fn new(figure: Figure, tempo: TempoMap) -> Self {
        Player { keys: Keys::new(figure, tempo.rate() as f32), tempo }
    }

    /// Goes on after an edit of the song.
    pub fn take_up(&mut self, figure: Figure, tempo: TempoMap) {
        self.tempo = tempo;
        self.keys.take_up(figure, true);
    }

    /// Whether something starts or ends by itself soon.
    pub fn busy(&self) -> bool {
        self.keys.busy()
    }

    /// A key pressed, or let go at velocity 0; `may` as an arpeggio's hold may keep it.
    pub fn key(&mut self, key: u8, velocity: f32, may: bool) {
        if velocity > 0.0 { self.keys.press(key, velocity) } else { self.keys.release(key, may) }
    }

    /// What starts, and at velocity 0 ends, in the next `frames` frames, from `pos` of the song while it plays.
    pub fn run(&mut self, pos: Option<u64>, frames: usize, mut out: impl FnMut(u8, f32)) {
        let clock = Clock { pos: pos.unwrap_or(0), playing: pos.is_some(), wrapped: None };
        let now = Now { tempo: &self.tempo, clock, from: 0, frames };
        self.keys.play(&now).for_each(|d| out(d.key, d.velocity));
    }

    /// Lets everything go.
    pub fn stop(&mut self, mut out: impl FnMut(u8, f32)) {
        self.keys.sounding.iter().for_each(|s| out(s.key, 0.0));
        self.keys.clear();
    }
}
