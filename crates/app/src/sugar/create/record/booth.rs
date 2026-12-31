//! What stands between Create's studio and the main mix on the audio thread: it plays the audio editor's sound,
//! lets the player hear the input while recording, and notes at every buffer where the song and the input both
//! were, so a take is laid in time to the sample. Nothing here allocates, frees or waits.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use djsugar_engine::{Transport, Voice};
use djsugar_studio::Telemetry;
use djsugar_studio::dsp::pan_gains;
use djsugar_studio::fx::{Block, Effect, EffectSpec, MOST};

use super::super::edit::doc::{Piece, length};

/// One buffer: how much had been played and had come in as it began, and where the song was as it ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    /// Frames of the main mix since the booth opened, of the input since it did, and of this buffer.
    pub out: u64,
    pub came: u64,
    pub frames: u32,
    /// The studio's place in its own frames.
    pub at: u64,
    pub playing: bool,
}

/// Frames in which a hand on the ruler is caught up with, the fastest it is followed, and the frames its speed takes
/// to turn.
const CHASE: f64 = 2_400.0;
const FASTEST: f64 = 8.0;
const HAND: f64 = 400.0;

/// A span of the editor's sound to play.
#[derive(Debug)]
pub struct Play {
    /// Pieces in order, with the frame each starts at.
    pieces: Vec<(usize, Piece)>,
    from: usize,
    to: usize,
    looped: bool,
    /// Frames of the sound to one of the main mix.
    step: f64,
    at: f64,
    /// Drawn after the place held on the ruler, both ways, as a tape is by hand.
    chased: bool,
    speed: f64,
    /// The piece played last, where the next frame most likely is.
    near: usize,
}

impl Play {
    pub fn new(pieces: &[Piece], span: std::ops::Range<usize>, looped: bool, step: f64) -> Box<Play> {
        let mut at = 0;
        let starts = pieces.iter().map(|p| {
            at += p.len;
            (at - p.len, p.clone())
        });
        Box::new(Play {
            pieces: starts.collect(),
            from: span.start,
            to: span.end,
            looped,
            step,
            at: span.start as f64,
            chased: false,
            speed: 0.0,
            near: 0,
        })
    }

    /// The next frame on the way to `to`, silent once there: the hand's weight smooths the way.
    fn chase(&mut self, to: f64) -> [f32; 2] {
        let want = ((to - self.at) / CHASE).clamp(-FASTEST, FASTEST) * self.step;
        self.speed += (want - self.speed) / HAND;
        self.at = (self.at + self.speed).clamp(self.from as f64, self.to as f64);
        let (i, t) = (self.at as usize, self.at.fract() as f32);
        let (a, b) = (self.frame(i), self.frame(i + 1));
        let loud = (self.speed.abs() * 4.0).min(1.0) as f32;
        [0, 1].map(|c| (a[c] + (b[c] - a[c]) * t) * loud)
    }

    fn frame(&mut self, i: usize) -> [f32; 2] {
        // Between the loop's last frame and its first, the one leads into the other.
        let i = if self.looped && i >= self.to { i - self.to + self.from } else { i };
        let holds = |k: usize| self.pieces.get(k).is_some_and(|(s, p)| (*s..*s + p.len).contains(&i));
        if !holds(self.near) {
            self.near = if holds(self.near + 1) {
                self.near + 1
            } else {
                self.pieces.partition_point(|(s, _)| *s <= i).saturating_sub(1)
            };
        }
        let Some((s, p)) = self.pieces.get(self.near).filter(|(s, p)| (*s..*s + p.len).contains(&i)) else {
            return [0.0; 2];
        };
        let k = p.from + i - s;
        [p.buf.s.left[k], p.buf.s.right[k]]
    }

    /// The next frame of the main mix, between the sound's own frames on a curve through four; none past the end.
    fn next(&mut self) -> Option<[f32; 2]> {
        if self.at >= self.to as f64 {
            if !self.looped || self.to <= self.from {
                return None;
            }
            self.at -= (self.to - self.from) as f64;
        }
        let (i, t) = (self.at as usize, self.at.fract() as f32);
        self.at += self.step;
        if t == 0.0 {
            return Some(self.frame(i));
        }
        let f = [self.frame(i.saturating_sub(1)), self.frame(i), self.frame(i + 1), self.frame(i + 2)];
        Some([0, 1].map(|c| {
            let [a, b, d, e] = f.map(|x| x[c]);
            let (m, n) = ((d - a) * 0.5, (e - b) * 0.5);
            let k = b - d;
            ((2.0 * k + m + n) * t - (3.0 * k + 2.0 * m + n)) * t * t + m * t + b
        }))
    }
}

/// A strip's effects, level and pan put on the input as it is heard back; its take lands on that strip, and sounds
/// the same there.
#[derive(Debug)]
pub struct Chain {
    fx: Vec<(Box<dyn Effect>, f32)>,
    level: (f32, f32),
    /// The input, and what goes round it where an effect is mixed in.
    own: [Vec<f32>; 2],
    dry: [Vec<f32>; 2],
}

/// The most an effect may hold the sound back to be heard through while playing, in seconds.
const HELD: f32 = 0.01;

/// Whether one can sing or play through `e`: it is on, built in and quick enough. Gives it running.
fn quick(e: &EffectSpec, rate: f32) -> Option<Box<dyn Effect>> {
    let mut fx = (!e.bypass && !e.delta).then(|| e.build(rate)).flatten()?;
    e.params.iter().enumerate().for_each(|(i, v)| fx.set(i, *v));
    (fx.latency() as f32 <= HELD * rate).then_some(fx)
}

impl Chain {
    pub fn new(all: &[EffectSpec], (gain, pan): (f32, f32), rate: f32) -> Chain {
        let (l, r) = pan_gains(pan);
        // A pan law's middle is not its loudest; the middle is as it is here.
        let mid = pan_gains(0.0).0.max(1e-6);
        let room = || [vec![0.0; MOST], vec![0.0; MOST]];
        let fx = all.iter().filter_map(|e| Some((quick(e, rate)?, e.mix))).collect();
        Chain { fx, level: (gain * l / mid, gain * r / mid), own: room(), dry: room() }
    }

    /// Runs what is in `own`'s first `n` frames through the strip.
    fn run(&mut self, n: usize) {
        for (fx, mix) in &mut self.fx {
            for (d, o) in self.dry.iter_mut().zip(&self.own) {
                d[..n].copy_from_slice(&o[..n]);
            }
            let [left, right] = &mut self.own;
            fx.process(Block {
                left: &mut left[..n],
                right: &mut right[..n],
                key: None,
                transport: Default::default(),
            });
            for (o, d) in self.own.iter_mut().zip(&self.dry) {
                o[..n].iter_mut().zip(&d[..n]).for_each(|(o, d)| *o = d + (*o - d) * *mix);
            }
        }
    }
}

/// The input as it comes, to be heard: from the input's own thread, its rate and how much of it is wanted.
#[derive(Debug)]
pub struct Hear {
    pub rx: rtrb::Consumer<[f32; 2]>,
    /// Frames of the input to one of the main mix.
    pub step: f64,
    /// Heard through a strip's effects.
    chain: Option<Box<Chain>>,
    at: f64,
    pair: [[f32; 2]; 2],
    /// Whether enough has gathered to run without gaps.
    flows: bool,
    /// The largest number that has come between two buffers: as much is kept waiting, and no more.
    burst: usize,
    was: Option<usize>,
    /// How loud it was at the end of the last buffer.
    loud: f32,
}

/// The most of a burst waited for: a device that stalls for longer is not kept pace with.
const BURST: usize = 1024;

impl Hear {
    pub fn new(rx: rtrb::Consumer<[f32; 2]>, step: f64) -> Hear {
        Hear { rx, step, chain: None, at: 0.0, pair: [[0.0; 2]; 2], flows: false, burst: 0, was: None, loud: 0.0 }
    }

    /// Adds the input to the mix; through a strip, its effects ring on while nothing comes.
    fn mix(&mut self, left: &mut [f32], right: &mut [f32], gain: f32) {
        let Some(mut c) = self.chain.take() else { return self.feed(left, right, gain) };
        for (left, right) in left.chunks_mut(MOST).zip(right.chunks_mut(MOST)) {
            let n = left.len();
            c.own.iter_mut().for_each(|b| b[..n].fill(0.0));
            let [a, b] = &mut c.own;
            self.feed(&mut a[..n], &mut b[..n], gain);
            c.run(n);
            left.iter_mut().zip(&c.own[0]).for_each(|(l, x)| *l += x * c.level.0);
            right.iter_mut().zip(&c.own[1]).for_each(|(r, x)| *r += x * c.level.1);
        }
        self.chain = Some(c);
    }

    /// Mixes it in, brought to `gain` over the buffer so that turning it never clicks.
    fn feed(&mut self, left: &mut [f32], right: &mut [f32], gain: f32) {
        let by = (gain - self.loud) / left.len().max(1) as f32;
        let from = std::mem::replace(&mut self.loud, gain);
        let want = (left.len() as f64 * self.step).ceil() as usize;
        let here = self.rx.slots();
        let more = here.saturating_sub(self.was.unwrap_or(here));
        self.burst = self.burst.max(more).min(BURST);
        let keep = want + self.burst;
        if !self.flows && here < keep {
            self.was = Some(here);
            return;
        }
        self.flows = true;
        // Two devices drift apart; what piles up is skipped before it is heard as an echo.
        if here > keep * 2
            && let Ok(old) = self.rx.read_chunk(here - keep)
        {
            old.commit_all();
        }
        for (k, (l, r)) in left.iter_mut().zip(right).enumerate() {
            while self.at >= 1.0 {
                let Ok(x) = self.rx.pop() else {
                    (self.flows, self.was) = (false, None);
                    return;
                };
                self.pair = [self.pair[1], x];
                self.at -= 1.0;
            }
            let ([a, b], t, gain) = (self.pair, self.at as f32, from + by * (k + 1) as f32);
            *l += (a[0] + (b[0] - a[0]) * t) * gain;
            *r += (a[1] + (b[1] - a[1]) * t) * gain;
            self.at += self.step;
        }
        self.was = Some(self.rx.slots());
    }
}

/// When the input is heard back: all the time, or while nothing runs and inside a span of what does, which is the
/// song in the studio's frames or the editor's sound in its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Always,
    Song(u64, u64),
    Sound(u64, u64),
}

/// Orders for the audio thread, and what it is done with on its way back to be freed.
#[derive(Debug)]
enum Order {
    Play(Option<Box<Play>>),
    Hear(Option<Box<Hear>>),
    Through(Option<Box<Chain>>),
    /// The input's count of what came; None stops the notes.
    Note(Option<Arc<AtomicU64>>),
}

/// What the audio thread tells, read at any time.
#[derive(Debug, Default)]
struct Shown {
    playing: AtomicBool,
    at: AtomicU64,
    /// The frame held on the ruler.
    held: AtomicU64,
    /// When the sound playing now began, in the main mix's frames.
    began: AtomicU64,
    /// How loud the input is heard back, 0 to 1 as f32 bits, and how loud it is just now: not at all outside its span.
    gain: AtomicU32,
    now: AtomicU32,
    /// [`When`] it is: which (0 always, 1 the song, 2 the editor's sound), from and to.
    when: [AtomicU64; 3],
}

/// The screen's end.
#[derive(Debug)]
pub struct Desk {
    orders: rtrb::Producer<Order>,
    spent: rtrb::Consumer<Order>,
    shown: Arc<Shown>,
    beats: rtrb::Consumer<Beat>,
    /// The main mix's rate.
    pub rate: f32,
}

impl Desk {
    fn order(&mut self, o: Order) {
        while self.spent.pop().is_ok() {}
        // Full only when no sound runs, and then nothing is heard anyway.
        let _ = self.orders.push(o);
    }

    /// Plays `span` of `pieces` (at `rate`), round again when `looped`.
    pub fn play(&mut self, pieces: &[Piece], rate: f32, span: std::ops::Range<usize>, looped: bool) {
        self.shown.playing.store(true, Ordering::Relaxed);
        self.shown.at.store(span.start as u64, Ordering::Relaxed);
        // Not yet: a take waiting for it is not over before it began.
        self.shown.began.store(u64::MAX, Ordering::Relaxed);
        self.order(Order::Play(Some(Play::new(pieces, span, looped, f64::from(rate / self.rate)))));
    }

    /// Plays after the frame held on the ruler, forwards and back, until stopped.
    pub fn scrub(&mut self, pieces: &[Piece], rate: f32, at: usize) {
        self.hold(at);
        let mut play = Play::new(pieces, 0..length(pieces), false, f64::from(rate / self.rate));
        (play.chased, play.at) = (true, at as f64);
        self.shown.playing.store(true, Ordering::Relaxed);
        self.shown.at.store(at as u64, Ordering::Relaxed);
        self.order(Order::Play(Some(play)));
    }

    pub fn hold(&self, at: usize) {
        self.shown.held.store(at as u64, Ordering::Relaxed);
    }

    /// When the sound playing now, or played last, began, in the main mix's frames.
    pub fn began(&self) -> u64 {
        self.shown.began.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        self.shown.playing.store(false, Ordering::Relaxed);
        self.order(Order::Play(None));
    }

    /// The frame of the sound playing now.
    pub fn playing(&self) -> Option<usize> {
        self.shown.playing.load(Ordering::Relaxed).then(|| self.shown.at.load(Ordering::Relaxed) as usize)
    }

    /// Hears an input back, or no longer.
    pub fn hear(&mut self, h: Option<Hear>) {
        self.order(Order::Hear(h.map(Box::new)));
    }

    /// `h` to be heard inside the studio instead of beside it, when and as loud as it would be here.
    pub fn within(&self, h: Hear) -> Box<dyn djsugar_studio::engine::Input> {
        Box::new(Within { hear: h, shown: self.shown.clone() })
    }

    /// Hears the input through a strip's effects, or as it is.
    pub fn through(&mut self, c: Option<Chain>) {
        self.order(Order::Through(c.map(Box::new)));
    }

    pub fn loudness(&self, gain: f32) {
        self.shown.gain.store(gain.to_bits(), Ordering::Relaxed);
    }

    pub fn hears(&self, w: When) {
        let (of, from, to) = match w {
            When::Always => (0, 0, 0),
            When::Song(a, b) => (1, a, b),
            When::Sound(a, b) => (2, a, b),
        };
        for (slot, v) in self.shown.when.iter().zip([of, from, to]) {
            slot.store(v, Ordering::Relaxed);
        }
    }

    /// Notes where the song and the input are at each buffer from now on, or stops.
    pub fn note(&mut self, came: Option<Arc<AtomicU64>>) {
        while self.beats.pop().is_ok() {}
        self.order(Order::Note(came));
    }

    pub fn beats(&mut self, out: &mut Vec<Beat>) {
        while let Ok(b) = self.beats.pop() {
            out.push(b);
        }
    }
}

/// An input on its way through a strip of the studio.
#[derive(Debug)]
struct Within {
    hear: Hear,
    shown: Arc<Shown>,
}

impl djsugar_studio::engine::Input for Within {
    fn add(&mut self, left: &mut [f32], right: &mut [f32]) {
        let gain = f32::from_bits(self.shown.now.load(Ordering::Relaxed));
        self.hear.mix(left, right, gain);
    }
}

/// Frames a sound is taken up and let go over, so neither clicks.
const RAMP: f32 = 1.0 / 128.0;

/// The audio thread's end, in the studio's place in the main mix.
struct Booth {
    studio: Box<dyn Voice>,
    song: Arc<Telemetry>,
    orders: rtrb::Consumer<Order>,
    spent: rtrb::Producer<Order>,
    shown: Arc<Shown>,
    beats: rtrb::Producer<Beat>,
    now: Option<Box<Play>>,
    /// The sound to play once the one now has faded.
    next: Option<Option<Box<Play>>>,
    level: f32,
    hear: Option<Box<Hear>>,
    came: Option<Arc<AtomicU64>>,
    out: u64,
    /// The last note taken, whether it was handed over, and how many there were.
    last: Option<(Beat, bool)>,
    noted: u32,
}

impl Booth {
    fn done(&mut self, o: Order) {
        // With no room to send it back it is kept for good: better than freeing it here.
        if let Err(rtrb::PushError::Full(o)) = self.spent.push(o) {
            std::mem::forget(o);
        }
    }

    fn take_orders(&mut self) {
        while let Ok(o) = self.orders.pop() {
            match o {
                Order::Play(p) => {
                    if let Some(Some(old)) = self.next.replace(p) {
                        self.done(Order::Play(Some(old)));
                    }
                }
                Order::Hear(h) => {
                    let old = std::mem::replace(&mut self.hear, h);
                    self.done(Order::Hear(old));
                }
                Order::Through(c) => {
                    let old = match &mut self.hear {
                        Some(h) => std::mem::replace(&mut h.chain, c),
                        None => c,
                    };
                    self.done(Order::Through(old));
                }
                Order::Note(n) => {
                    let old = std::mem::replace(&mut self.came, n);
                    self.last = None;
                    self.done(Order::Note(old));
                }
            }
        }
    }

    /// Notes a buffer. With no screen to take them for a while only one in many is handed over, and both sides of
    /// every jump, which is all it takes to tell the passes.
    fn beat(&mut self, b: Beat) {
        self.noted = self.noted.wrapping_add(1);
        let step = if b.playing { u64::from(b.frames) } else { 0 };
        let goes_on = |p: &Beat| p.playing == b.playing && b.at.wrapping_sub(p.at) == step;
        let jumped = self.last.as_ref().is_none_or(|l| !goes_on(&l.0));
        if let Some((held, false)) = self.last.filter(|_| jumped) {
            let _ = self.beats.push(held);
        }
        let told = jumped || self.beats.slots() > NOTES / 2 || self.noted.is_multiple_of(THIN);
        if told {
            let _ = self.beats.push(b);
        }
        self.last = Some((b, told));
    }

    /// Whether the input is to be heard now.
    fn open(&self) -> bool {
        let [of, from, to] = [0, 1, 2].map(|k| self.shown.when[k].load(Ordering::Relaxed));
        let at = match of {
            1 => self.song.playing().then(|| self.song.sample()),
            2 => self.now.as_ref().map(|p| p.at as u64),
            _ => None,
        };
        at.is_none_or(|at| (from..to).contains(&at))
    }

    fn sound(&mut self, left: &mut [f32], right: &mut [f32]) {
        let held = self.shown.held.load(Ordering::Relaxed) as f64;
        let first = self.out - left.len() as u64;
        for (k, (l, r)) in left.iter_mut().zip(right).enumerate() {
            if self.next.is_some() && (self.level <= 0.0 || self.now.is_none()) {
                let next = self.next.take().flatten();
                let old = std::mem::replace(&mut self.now, next);
                self.level = 0.0;
                self.shown.playing.store(self.now.is_some(), Ordering::Relaxed);
                if self.now.is_some() {
                    self.shown.began.store(first + k as u64, Ordering::Relaxed);
                }
                if old.is_some() {
                    self.done(Order::Play(old));
                }
            }
            let Some(play) = &mut self.now else { return };
            self.level = (self.level + if self.next.is_some() { -RAMP } else { RAMP }).clamp(0.0, 1.0);
            let x = if play.chased { Some(play.chase(held)) } else { play.next() };
            let Some(x) = x else {
                let old = self.now.take();
                self.done(Order::Play(old));
                if self.next.is_none() {
                    self.shown.playing.store(false, Ordering::Relaxed);
                }
                continue;
            };
            *l += x[0] * self.level;
            *r += x[1] * self.level;
        }
        if let Some(play) = self.now.as_ref().filter(|_| self.next.is_none()) {
            self.shown.at.store(play.at as u64, Ordering::Relaxed);
        }
    }
}

impl Voice for Booth {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        // The input is counted before the studio's own work, as close to the buffer's start as can be.
        let came = self.came.as_ref().map(|c| c.load(Ordering::Acquire));
        self.studio.render(left, right);
        if let Some(came) = came {
            let (frames, at) = (left.len() as u32, self.song.sample());
            self.beat(Beat { out: self.out, came, frames, at, playing: self.song.playing() });
        }
        self.out += left.len() as u64;
        self.take_orders();
        self.sound(left, right);
        let gain = f32::from_bits(self.shown.gain.load(Ordering::Relaxed)) * f32::from(u8::from(self.open()));
        self.shown.now.store(gain.to_bits(), Ordering::Relaxed);
        if let Some(h) = &mut self.hear {
            h.mix(left, right, gain);
        }
    }

    fn transport(&self) -> Option<Transport> {
        self.studio.transport()
    }
}

/// Buffers' notes held between two looks, and one in how many is kept once they are half full: over half an hour of
/// short buffers.
const NOTES: usize = 8192;
const THIN: u32 = 64;

/// Puts `studio` (whose place `song` tells) in a booth in a main mix at `rate`: the screen's end, and the voice to
/// hand the mix.
pub fn open(studio: Box<dyn Voice>, song: Arc<Telemetry>, rate: f32) -> (Desk, Box<dyn Voice>) {
    let (orders, orders_rx) = rtrb::RingBuffer::new(32);
    let (spent, spent_rx) = rtrb::RingBuffer::new(64);
    let (beats, beats_rx) = rtrb::RingBuffer::new(NOTES);
    let shown = Arc::new(Shown::default());
    let booth = Booth {
        studio,
        song,
        orders: orders_rx,
        spent,
        shown: shown.clone(),
        beats,
        now: None,
        next: None,
        level: 0.0,
        hear: None,
        came: None,
        out: 0,
        last: None,
        noted: 0,
    };
    (Desk { orders, spent: spent_rx, shown, beats: beats_rx, rate }, Box::new(booth))
}

#[cfg(test)]
mod tests {
    use super::super::super::edit::doc::Doc;
    use super::*;
    use djsugar_studio::Sample;

    struct Quiet;

    impl Voice for Quiet {
        fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
            left.fill(0.0);
            right.fill(0.0);
        }
    }

    fn booth() -> (Desk, Box<dyn Voice>) {
        let p = djsugar_studio::Project::new("t");
        let (studio, _) =
            djsugar_studio::connect(&p, &djsugar_studio::Bank::default(), djsugar_studio::Setup::new(48_000.0));
        open(Box::new(Quiet), studio.telemetry().clone(), 48_000.0)
    }

    fn run(v: &mut Box<dyn Voice>, n: usize) -> Vec<f32> {
        let mut out = Vec::new();
        for _ in 0..n {
            let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
            v.render(&mut l, &mut r);
            out.extend(l);
        }
        out
    }

    #[test]
    fn a_span_plays_across_its_pieces_and_stops_at_its_end() {
        let (mut desk, mut v) = booth();
        let mut d = Doc::new(Sample::mono(48_000.0, (0..4000).map(|i| i as f32 / 4000.0).collect()));
        let head = d.slice(0..1000);
        d.replace(4000..4000, head);
        desk.play(&d.pieces, 48_000.0, 3500..4500, false);
        assert_eq!(desk.playing(), Some(3500));
        let out = run(&mut v, 3);
        assert_eq!((out[200], out[499], out[500]), (3700.0 / 4000.0, 3999.0 / 4000.0, 0.0), "over the join");
        assert_eq!(desk.playing(), Some(4268));
        let out = run(&mut v, 3);
        assert!(out[231] > 0.1 && out[232..].iter().all(|x| *x == 0.0));
        assert_eq!(desk.playing(), None);
    }

    #[test]
    fn a_loop_goes_round_and_a_stop_fades_without_a_click() {
        let (mut desk, mut v) = booth();
        let d = Doc::new(Sample::mono(24_000.0, vec![0.5; 200]));
        desk.play(&d.pieces, 24_000.0, 0..200, true);
        assert!(run(&mut v, 10)[128..].iter().all(|x| (x - 0.5).abs() < 1e-6), "twice as many frames, round and round");
        desk.stop();
        let out = run(&mut v, 2);
        assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.01), "faded");
        assert_eq!((out[200], desk.playing()), (0.0, None));
    }

    #[test]
    fn a_stop_leaves_it_told_when_the_sound_began() {
        let (mut desk, mut v) = booth();
        let d = Doc::new(Sample::mono(48_000.0, vec![0.5; 48_000]));
        run(&mut v, 3);
        desk.play(&d.pieces, 48_000.0, 0..48_000, false);
        run(&mut v, 10);
        assert_eq!(desk.began(), 768);
        desk.stop();
        run(&mut v, 10);
        assert_eq!((desk.began(), desk.playing()), (768, None));
    }

    #[test]
    fn notes_not_taken_for_long_are_thinned_and_never_run_out() {
        let (mut desk, mut v) = booth();
        desk.note(Some(Arc::default()));
        for _ in 0..NOTES * 3 {
            v.render(&mut [0.0; 16], &mut [0.0; 16]);
        }
        let mut all = Vec::new();
        desk.beats(&mut all);
        let last = all.last().unwrap().out;
        assert!(all.len() < NOTES && last > ((NOTES * 3 - 70) * 16) as u64, "{} notes to {last}", all.len());
    }

    #[test]
    fn a_hand_on_the_ruler_pulls_the_sound_both_ways_and_holds_it_still() {
        let (mut desk, mut v) = booth();
        let d = Doc::new(Sample::mono(48_000.0, (0..48_000).map(|i| (i as f32 * 0.05).sin()).collect()));
        desk.scrub(&d.pieces, d.rate, 24_000);
        assert!(run(&mut v, 4).iter().all(|x| *x == 0.0), "held still, it is silent");
        desk.hold(30_000);
        let out = run(&mut v, 60);
        assert!(out.iter().any(|x| x.abs() > 0.3));
        assert!(desk.playing().unwrap().abs_diff(30_000) < 200, "{:?}", desk.playing());
        desk.hold(10_000);
        run(&mut v, 100);
        assert!(desk.playing().unwrap().abs_diff(10_000) < 200, "{:?}", desk.playing());
        desk.stop();
        run(&mut v, 2);
        assert_eq!(desk.playing(), None);
    }

    #[test]
    fn the_input_is_heard_back_at_the_mixs_rate_and_a_dry_run_gathers_again() {
        let (mut desk, mut v) = booth();
        let (mut tx, rx) = rtrb::RingBuffer::new(48_000);
        desk.hear(Some(Hear::new(rx, 44_100.0 / 48_000.0)));
        desk.loudness(1.0);
        let mut n = 0;
        let mut feed = |tx: &mut rtrb::Producer<[f32; 2]>, k: usize| {
            for _ in 0..k {
                let x = (n as f32 * 441.0 * std::f32::consts::TAU / 44_100.0).sin();
                let _ = tx.push([x, x]);
                n += 1;
            }
        };
        let mut out = Vec::new();
        for _ in 0..100 {
            feed(&mut tx, 236);
            out.extend(run(&mut v, 1));
        }
        let ups = out[5_000..25_000].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!((182..=186).contains(&ups), "441 Hz still: {ups} waves in 20000 frames");
        assert!(out[5_000..].windows(2).all(|w| (w[1] - w[0]).abs() < 0.07), "without a gap");
        run(&mut v, 10);
        assert!(run(&mut v, 1).iter().all(|x| *x == 0.0), "nothing comes, nothing is heard");
        feed(&mut tx, 4_000);
        assert!(run(&mut v, 4).iter().any(|x| *x != 0.0));
    }

    #[test]
    fn heard_only_inside_the_punch_the_input_is_silent_on_the_way_to_it() {
        let (mut desk, mut v) = booth();
        let (mut tx, rx) = rtrb::RingBuffer::new(48_000);
        desk.hear(Some(Hear::new(rx, 1.0)));
        desk.loudness(1.0);
        desk.hears(When::Sound(1_024, 2_048));
        let mut run = |v: &mut Box<dyn Voice>, n: usize| {
            let mut out = Vec::new();
            for _ in 0..n {
                (0..256).for_each(|_| assert!(tx.push([0.5; 2]).is_ok()));
                out.extend(run(v, 1));
            }
            out
        };
        assert!(run(&mut v, 8)[1_024..].iter().all(|x| *x == 0.5), "nothing plays: heard");
        let still = super::super::super::edit::doc::whole(Sample::mono(48_000.0, vec![0.0; 4_096]));
        desk.play(&still, 48_000.0, 0..4_096, false);
        let out = run(&mut v, 18);
        // Taken a buffer at a time, brought up and down over one.
        assert!(out[256..768].iter().all(|x| *x == 0.0), "on the way there");
        assert!(out[1_280..1_792].iter().all(|x| *x == 0.5), "inside");
        assert!(out[2_304..3_840].iter().all(|x| *x == 0.0), "past it");
        assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.01), "and no click between");
        assert_eq!(out.last(), Some(&0.5), "over, it is heard again");
    }

    #[test]
    fn the_audio_thread_allocates_nothing_whatever_is_ordered() {
        let (mut desk, mut v) = booth();
        let mut d = Doc::new(Sample::mono(44_100.0, vec![0.5; 5_000]));
        let head = d.slice(0..100);
        d.replace(2_000..2_000, head);
        let (mut tx, rx) = rtrb::RingBuffer::new(8_192);
        (0..8_000).for_each(|_| assert!(tx.push([0.1; 2]).is_ok()));
        desk.hear(Some(Hear::new(rx, 0.9)));
        desk.loudness(1.0);
        desk.note(Some(Arc::default()));
        let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
        for looped in [true, false, true] {
            desk.play(&d.pieces, d.rate, 1_000..3_000, looped);
            assert_eq!(crate::bench::allocs(|| (0..12).for_each(|_| v.render(&mut l, &mut r))), 0);
        }
        desk.stop();
        desk.hear(None);
        desk.note(None);
        assert_eq!(crate::bench::allocs(|| (0..4).for_each(|_| v.render(&mut l, &mut r))), 0);
    }

    #[test]
    fn the_input_is_heard_through_a_strips_effects_without_allocating_and_rings_on() {
        use djsugar_studio::fx::EffectKind;
        let (mut desk, mut v) = booth();
        let (mut tx, rx) = rtrb::RingBuffer::new(48_000);
        desk.hear(Some(Hear::new(rx, 1.0)));
        desk.loudness(1.0);
        let mut off = EffectSpec::new(EffectKind::Distortion);
        off.bypass = true;
        let strip = [EffectSpec::new(EffectKind::Reverb), off];
        let chain = Chain::new(&strip, (0.5, 1.0), 48_000.0);
        assert_eq!(chain.fx.len(), 1, "one passed by is not heard");
        desk.through(Some(chain));
        let feed = |tx: &mut rtrb::Producer<[f32; 2]>, k: usize| {
            for i in 0..480 {
                let x = ((k * 480 + i) as f32 * 0.05).sin();
                tx.push([x, x]).unwrap();
            }
        };
        let (mut l, mut r) = (vec![0.0f32; 480], vec![0.0f32; 480]);
        let (mut left, mut right) = (0.0f32, Vec::new());
        for k in 0..30 {
            if k < 10 {
                feed(&mut tx, k);
            }
            assert_eq!(crate::bench::allocs(|| v.render(&mut l, &mut r)), 0);
            left = l.iter().fold(left, |m, x| m.max(x.abs()));
            right.push(r.iter().fold(0.0f32, |m, x| m.max(x.abs())));
        }
        assert!(left < 1e-3 && right[4] > 0.2, "all to the right: {left} {right:?}");
        assert!(right[25] > 1e-4, "the room rings on after the last of it");
        desk.through(None);
        v.render(&mut l, &mut r);
        v.render(&mut l, &mut r);
        assert!(r.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn every_buffer_notes_where_the_input_and_the_mix_were() {
        let (mut desk, mut v) = booth();
        let came = Arc::new(AtomicU64::new(0));
        desk.note(Some(came.clone()));
        run(&mut v, 1);
        came.store(300, Ordering::Release);
        run(&mut v, 1);
        let mut got = Vec::new();
        desk.beats(&mut got);
        assert_eq!(got.last().map(|b| (b.out, b.came, b.playing)), Some((256, 300, false)));
        desk.note(None);
        run(&mut v, 1);
        desk.beats(&mut got);
        got.clear();
        run(&mut v, 2);
        desk.beats(&mut got);
        assert!(got.is_empty());
    }
}
