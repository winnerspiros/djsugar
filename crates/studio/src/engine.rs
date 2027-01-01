//! The audio-thread [`Engine`] and the [`Studio`] handle the app keeps. Commands travel through a bounded queue;
//! a new graph is built on the caller's thread and swapped in whole, and the old one comes back to be freed there.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::Instant;

use crate::Setup;
use crate::capture::{Capture, Writer};
use crate::graph::{BLOCK, Clock, Graph, Laid, Mend};
use crate::loudness::Meter;
use crate::meters::{Meters, STRIPS};
use crate::mixer::Stereo;
use crate::param::ParamId;
use crate::pool::{Helpers, Pool, pool};
use crate::project::Project;
use crate::sample::Bank;
use crate::tempo::Tick;

/// What the app asks of the engine.
#[derive(Debug)]
pub enum Command {
    Play,
    Stop,
    Locate(Tick),
    /// Repeat the project's loop span.
    Looping(bool),
    Param(ParamId, f32),
    /// A live note on a track (velocity 0 lets it go), heard at the next block.
    Note {
        track: u16,
        key: u8,
        velocity: f32,
    },
    /// A note struck again and again while it is held, on the song's lines `every` ticks apart, or as fast by itself
    /// while the song stands still. Sent again it takes the new velocity; 0 lets it go. With no `every`
    /// it is struck no more and rings on, held.
    Repeat {
        track: u16,
        key: u8,
        velocity: f32,
        every: Tick,
    },
    /// A live note let go that an arpeggio's hold does not keep: one only heard for a moment.
    LetGo {
        track: u16,
        key: u8,
    },
    /// How a sounding note is played now (MPE): `bend` in semitones, `pressure` and `slide` 0 to 1.
    Expression {
        track: u16,
        key: u8,
        bend: f32,
        pressure: f32,
        slide: f32,
    },
    /// Every note let go.
    Panic,
    Graph(Box<Graph>),
    /// The strips listened to from now on, in place of those before: made by [`Studio::capture`].
    Capture(Tapped),
    /// A sound from outside heard through a strip, or none: made by [`Studio::play_in`].
    Input(Option<Outside>),
}

/// Strips listened to, on their way to the engine.
#[derive(Debug)]
pub struct Tapped(Vec<Writer>);

/// A sound from outside, such as a microphone's, added to what a strip hears.
pub trait Input: Send + std::fmt::Debug {
    /// Adds the next frames to `left` and `right`; it neither waits nor allocates.
    fn add(&mut self, left: &mut [f32], right: &mut [f32]);
}

/// An [`Input`] and the strip it plays into.
#[derive(Debug)]
pub struct Outside {
    strip: u16,
    sound: Box<dyn Input>,
}

/// What the engine is done with, on its way back to be freed.
#[derive(Debug)]
enum Spent {
    Graph(#[allow(dead_code, reason = "only to be freed")] Box<Graph>),
    Tapped(#[allow(dead_code, reason = "only to be freed")] Tapped),
    Input(#[allow(dead_code, reason = "only to be freed")] Outside),
}

/// What the engine reports, read from any thread.
#[derive(Debug)]
pub struct Telemetry {
    playing: AtomicBool,
    sample: AtomicU64,
    tick: AtomicU64,
    load: AtomicU32,
    late: AtomicU32,
    voices: AtomicU32,
    shares: Box<[AtomicU32]>,
    pub meters: Meters,
}

impl Telemetry {
    fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            sample: AtomicU64::new(0),
            tick: AtomicU64::new(0),
            load: AtomicU32::new(0),
            late: AtomicU32::new(0),
            voices: AtomicU32::new(0),
            shares: (0..STRIPS).map(|_| AtomicU32::new(0)).collect(),
            meters: Meters::default(),
        }
    }

    pub fn playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    /// The sample of the song heard now, late effects counted in.
    pub fn sample(&self) -> u64 {
        self.sample.load(Ordering::Relaxed)
    }

    pub fn tick(&self) -> f64 {
        f64::from_bits(self.tick.load(Ordering::Relaxed))
    }

    /// How much of the time a buffer lasts the engine takes to make it, lately: at 1 the sound breaks up.
    pub fn load(&self) -> f32 {
        f32::from_bits(self.load.load(Ordering::Relaxed))
    }

    /// How many buffers took longer to make than they last, so far.
    pub fn late(&self) -> u32 {
        self.late.load(Ordering::Relaxed)
    }

    /// Starts the count of late buffers anew.
    pub fn forget_late(&self) {
        self.late.store(0, Ordering::Relaxed);
    }

    /// The voices and audio clips sounding now.
    pub fn voices(&self) -> u32 {
        self.voices.load(Ordering::Relaxed)
    }

    /// Strip `id`'s part of the work, its instrument's included, as a share of one core.
    pub fn strip_load(&self, id: u16) -> f32 {
        self.shares.get(usize::from(id)).map_or(0.0, |s| f32::from_bits(s.load(Ordering::Relaxed)))
    }

    /// The strip's loudest sample since the last read (1 is full scale).
    pub fn take_peak(&self, strip: u16) -> f32 {
        let [l, r] = self.meters.take(strip).peak;
        l.max(r)
    }
}

/// A strike of a repeated note: when in the song it fell, and how far apart they come.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Struck {
    pub track: u16,
    pub key: u8,
    pub velocity: f32,
    pub tick: f64,
    /// The line it stands for: its own, or for the first, struck when the key was, the one near it that has no strike
    /// of its own.
    pub line: f64,
    pub every: Tick,
}

/// A note being repeated, and the frames to its next strike.
#[derive(Clone, Copy, Debug)]
struct Repeated {
    track: u16,
    key: u8,
    velocity: f32,
    every: Tick,
    left: usize,
    /// The ticks since its last strike.
    since: f64,
    /// Not struck yet.
    new: bool,
    /// Let go before its first strike: a tap, heard once.
    tap: bool,
}

/// Frames within which a place is on a line: places are whole samples, and lines fall between them.
const HAIR: f64 = 1.5;

/// How long a tap is held, in seconds.
const TAP: f32 = 0.03;

/// A line closer than this part of the way after a strike off the lines is passed by: the two would be a stumble.
const STUMBLE: f64 = 0.35;

/// The most notes repeated at once: every pad of a kit, held by a pedal. One more is struck once.
const REPEATS: usize = 64;

/// The audio thread's half.
#[derive(Debug)]
pub struct Engine {
    graph: Box<Graph>,
    commands: Receiver<Command>,
    trash: SyncSender<Spent>,
    captures: Tapped,
    input: Option<Outside>,
    /// What came from outside for the buffer being made, and how much of it has been played.
    came: Stereo,
    come: (usize, usize),
    telemetry: Arc<Telemetry>,
    repeats: [Option<Repeated>; REPEATS],
    struck: SyncSender<Struck>,
    rate: f32,
    pos: u64,
    playing: bool,
    looping: bool,
    /// The loop last jumped back in, while what sounds late may still be from before the jump.
    wrapped: Option<(u64, u64)>,
    /// Frames played since the last start or jump: the first of them are silent for as long as the sound is late.
    since: u64,
    pool: Pool,
    offline: bool,
    /// Whether the helpers work too, and the share of one core the song lately takes, which decides it.
    shared: bool,
    busy: f32,
    /// The master's loudness; none when rendering to a file.
    loudness: Option<Meter>,
    /// For what an edit cuts off: a strip, an instrument or an effect that sounded and is gone.
    mend: Mend,
}

/// The most frames of an outside sound taken at once.
const CAME: usize = 8192;

/// A song that takes more of one core than the first of these is spread over several, and one that takes less than
/// the second is kept on one again: a light one saves the battery, and waits for no other thread.
const SPREAD: f32 = 0.35;
const GATHER: f32 = 0.2;

/// The most tasks (sources and strips) a song may have to be spread; a bigger one runs on one core.
const TASKS: usize = 4096;

/// How many helpers suit this machine: phones have few fast cores, and the rest of the app needs some.
fn helpers() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let most = if cfg!(any(target_os = "android", target_os = "ios")) { 3 } else { 7 };
    (cores / 2).clamp(1, most + 1) - 1
}

/// The app's half.
#[derive(Debug)]
pub struct Studio {
    commands: SyncSender<Command>,
    trash: Receiver<Spent>,
    struck: Receiver<Struck>,
    telemetry: Arc<Telemetry>,
    setup: Setup,
    laid: RefCell<Laid>,
    _helpers: Helpers,
}

/// Live notes sent from any thread, with the playhead they were played at.
#[derive(Clone, Debug)]
pub struct Notes {
    commands: SyncSender<Command>,
    telemetry: Arc<Telemetry>,
}

impl Notes {
    /// A note on `track` (velocity 0 lets it go); false when the queue is full.
    pub fn note(&self, track: u16, key: u8, velocity: f32) -> bool {
        self.commands.try_send(Command::Note { track, key, velocity }).is_ok()
    }

    /// Lets a note go that no arpeggio is to hold on; false when the queue is full.
    pub fn let_go(&self, track: u16, key: u8) -> bool {
        self.commands.try_send(Command::LetGo { track, key }).is_ok()
    }

    /// A note repeated while it is held: see [`Command::Repeat`]. False when the queue is full.
    pub fn repeat(&self, track: u16, key: u8, velocity: f32, every: Tick) -> bool {
        self.commands.try_send(Command::Repeat { track, key, velocity, every }).is_ok()
    }

    /// A sounding note bent, pressed or slid; false when the queue is full.
    pub fn expression(&self, track: u16, key: u8, bend: f32, pressure: f32, slide: f32) -> bool {
        self.commands.try_send(Command::Expression { track, key, bend, pressure, slide }).is_ok()
    }

    pub fn telemetry(&self) -> &Arc<Telemetry> {
        &self.telemetry
    }
}

/// A studio playing `project`: the handle, and the engine to give the audio callback.
pub fn connect(project: &Project, bank: &Bank, setup: Setup) -> (Studio, Engine) {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let setup = Setup { plugins: Arc::default(), ..setup };
    let (tx, rx) = sync_channel(1024);
    let (trash_tx, trash_rx) = sync_channel(16);
    let (struck_tx, struck) = sync_channel(256);
    let telemetry = Arc::new(Telemetry::new());
    let count = setup.helpers.unwrap_or_else(helpers);
    let (pool, helpers) = pool(count, TASKS, setup.helper_start);
    let mut laid = Laid::default();
    let engine = Engine {
        graph: Box::new(Graph::build_on(project, bank, &setup, &mut laid)),
        commands: rx,
        trash: trash_tx,
        captures: Tapped(Vec::new()),
        input: None,
        came: Stereo::new(CAME),
        come: (0, 0),
        telemetry: telemetry.clone(),
        repeats: [None; REPEATS],
        struck: struck_tx,
        rate: setup.sample_rate,
        pos: 0,
        playing: false,
        looping: false,
        wrapped: None,
        since: 0,
        pool,
        offline: setup.offline,
        shared: setup.offline,
        busy: 0.0,
        loudness: (!setup.offline).then(|| Meter::new(setup.sample_rate)),
        mend: Mend::default(),
    };
    (
        Studio { commands: tx, trash: trash_rx, struck, telemetry, setup, laid: RefCell::new(laid), _helpers: helpers },
        engine,
    )
}

impl Studio {
    /// Queues a command; false when the queue is full (the engine has stopped taking them).
    pub fn send(&self, c: Command) -> bool {
        self.collect();
        !matches!(self.commands.try_send(c), Err(TrySendError::Full(_) | TrySendError::Disconnected(_)))
    }

    /// Frees graphs the engine has let go of and looks after the plugins. Called by every send; call it now and
    /// then when idle.
    pub fn collect(&self) {
        while self.trash.try_recv().is_ok() {}
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.setup.plugins.tend();
    }

    /// Rebuilds the graph for an edited project (here, not on the audio thread) and swaps it in.
    pub fn load(&self, project: &Project, bank: &Bank) -> bool {
        let graph = Graph::build_on(project, bank, &self.setup, &mut self.laid.borrow_mut());
        self.send(Command::Graph(Box::new(graph)))
    }

    /// Listens to these strips from now on, and no longer to those before.
    pub fn capture(&self, of: Vec<Arc<Capture>>) -> bool {
        self.send(Command::Capture(Tapped(of.into_iter().map(Writer::new).collect())))
    }

    /// Plays `sound` into the strip the engine knows as `strip` (0 the master), before its effects; None ends it.
    pub fn play_in(&self, sound: Option<(u16, Box<dyn Input>)>) -> bool {
        self.send(Command::Input(sound.map(|(strip, sound)| Outside { strip, sound })))
    }

    pub fn play(&self) -> bool {
        self.send(Command::Play)
    }

    pub fn stop(&self) -> bool {
        self.send(Command::Stop)
    }

    pub fn locate(&self, tick: Tick) -> bool {
        self.send(Command::Locate(tick))
    }

    pub fn set_param(&self, id: ParamId, value: f32) -> bool {
        self.send(Command::Param(id, value))
    }

    pub fn note(&self, track: u16, key: u8, velocity: f32) -> bool {
        self.send(Command::Note { track, key, velocity })
    }

    pub fn telemetry(&self) -> &Arc<Telemetry> {
        &self.telemetry
    }

    /// The strikes of repeated notes since the last call, in the order they fell.
    pub fn struck(&self) -> impl Iterator<Item = Struck> + '_ {
        self.struck.try_iter()
    }

    /// A sender of live notes for another thread, such as a MIDI device's.
    pub fn notes(&self) -> Notes {
        Notes { commands: self.commands.clone(), telemetry: self.telemetry.clone() }
    }

    /// The plugins this studio runs: their windows, knobs, sounds and health.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn plugins(&self) -> &crate::plugin::Plugins {
        &self.setup.plugins
    }

    pub fn setup(&self) -> &Setup {
        &self.setup
    }
}

impl Engine {
    /// How many frames `ticks` last at the tempo at `here`.
    fn frames(&self, ticks: f64, here: f64) -> f64 {
        ticks / crate::PPQ as f64 * 60.0 / self.graph.tempo.bpm_at(here as Tick) * f64::from(self.rate)
    }

    /// The song's first line `every` ticks apart from sample `pos` on, past it unless `there` counts one just there.
    fn line(&self, pos: u64, every: f64, there: bool) -> u64 {
        let (tempo, origin) = (&self.graph.tempo, -self.graph.tempo.origin as f64);
        let here = tempo.tick_at(pos as f64);
        let (on, hair) = ((here - origin) / every, HAIR / self.frames(every, here));
        let next = if there { (on - hair).ceil() } else { (on + hair).floor() + 1.0 };
        (tempo.sample_at(next * every + origin).round() as u64).max(pos)
    }

    /// The frames from here to the song's next line `every` ticks apart, round the loop's end, or what those last
    /// while it stands still. A line less than `near` ticks away is passed by: that line's sample is given too.
    fn to_line(&self, every: Tick, near: f64) -> (usize, Option<u64>) {
        let step = every.max(1) as f64;
        let long = self.frames(step, self.graph.tempo.tick_at(self.pos as f64));
        if !self.playing {
            return ((long as usize).max(1), None);
        }
        let inside = |&(a, b): &(u64, u64)| self.looping && (a..b).contains(&self.pos);
        let span = self.graph.looped.filter(inside);
        // The frames from a place to the next line, and that line's own place.
        let next = |pos: u64| {
            let at = self.line(pos, step, false);
            match span {
                Some((a, b)) if at >= b => {
                    let first = self.line(a, step, true);
                    if first < b { (b - pos + first - a, first) } else { (at - pos, at) }
                }
                _ => (at - pos, at),
            }
        };
        let (mut frames, at) = next(self.pos);
        let close = (frames as f64) < near / step * long;
        if close {
            frames += next(at).0;
        }
        ((frames as usize).max(1), close.then_some(at))
    }

    fn repeat(&mut self, track: u16, key: u8, velocity: f32, every: Tick) {
        let ours = |r: &Option<Repeated>| r.is_some_and(|r| (r.track, r.key) == (track, key));
        let there = self.repeats.iter().position(ours);
        if every <= 0 && velocity > 0.0 {
            let Some(r) = there.and_then(|i| self.repeats[i].take()) else { return };
            if r.new {
                self.graph.note(track, key, velocity);
            }
        } else if velocity <= 0.0 {
            let Some(r) = there.and_then(|i| self.repeats[i].as_mut()) else { return };
            if r.new {
                r.tap = true;
            } else if !r.tap {
                self.graph.note(track, key, 0.0);
                self.repeats.iter_mut().filter(|r| ours(r)).for_each(|r| *r = None);
            }
        } else if let Some(r) = there.and_then(|i| self.repeats[i].as_mut()) {
            (r.velocity, r.every) = (velocity, every);
            // Struck anew right after a tap, it starts over.
            if std::mem::take(&mut r.tap) {
                (r.left, r.new) = (0, true);
            }
        } else if let Some(free) = self.repeats.iter_mut().find(|r| r.is_none()) {
            *free = Some(Repeated { track, key, velocity, every, left: 0, since: 0.0, new: true, tap: false });
        } else {
            self.graph.note(track, key, velocity);
        }
    }

    /// Strikes `r` once, and tells of it.
    fn sound(&mut self, r: Repeated) {
        let Repeated { track, key, velocity, every, .. } = r;
        self.graph.note(track, key, 0.0);
        self.graph.note(track, key, velocity);
        // To the tick: on a line it is a sample's part off.
        let tick = self.graph.tempo.tick_at(self.pos as f64).round();
        let line = if r.new && self.playing {
            let tempo = &self.graph.tempo;
            let (step, origin) = (every.max(1) as f64, -self.graph.tempo.origin as f64);
            let here = tempo.tick_at(self.pos as f64);
            let behind = (((here - origin) / step + HAIR / self.frames(step, here)).floor() * step + origin).round();
            // A loop that starts between two lines has none before its first.
            let start = self.graph.looped.filter(|&(a, b)| self.looping && (a..b).contains(&self.pos));
            let start = start.map_or(f64::MIN, |l| tempo.tick_at(l.0 as f64).round());
            match self.to_line(every, STUMBLE * step).1 {
                Some(ahead) => tempo.tick_at(ahead as f64).round(),
                None if behind >= start => behind,
                None => tick,
            }
        } else {
            tick
        };
        let _ = self.struck.try_send(Struck { track, key, velocity, tick, line, every });
    }

    /// Strikes the repeated notes whose time has come; the frames until the next one's does.
    fn strike(&mut self) -> usize {
        let mut next = usize::MAX;
        for i in 0..REPEATS {
            let Some(mut r) = self.repeats[i] else { continue };
            if r.left == 0 && r.tap && !r.new {
                self.graph.note(r.track, r.key, 0.0);
                self.repeats[i] = None;
                continue;
            }
            if r.left == 0 {
                self.sound(r);
                let near = if r.new { STUMBLE * r.every as f64 } else { 0.0 };
                let hold = if r.tap { (TAP * self.rate) as usize } else { self.to_line(r.every, near).0 };
                (r.left, r.since, r.new) = (hold, 0.0, false);
                self.repeats[i] = Some(r);
            }
            next = next.min(r.left);
        }
        next
    }

    /// The lines may be elsewhere now: what is repeated while the song plays keeps to them.
    fn lines_moved(&mut self) {
        if self.playing {
            self.again(false);
        }
    }

    /// The song starts, stops or jumps: what is repeated goes on from the line it is on now, or else the next. One due
    /// this moment still is, and a tap ends when it was to. Where the song did not `jump`, the line its last strike stood
    /// for has had it.
    fn again(&mut self, jump: bool) {
        for i in 0..REPEATS {
            let Some(r) = self.repeats[i].filter(|r| !r.new && !r.tap && r.left > 0) else { continue };
            let near = if jump { 0.0 } else { (STUMBLE * r.every as f64 - r.since).max(0.0) };
            let here = self.playing && near == 0.0 && self.line(self.pos, r.every.max(1) as f64, true) <= self.pos + 1;
            let left = if here { 0 } else { self.to_line(r.every, near).0 };
            self.repeats[i] = Some(Repeated { left, ..r });
        }
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Play => {
                if !std::mem::replace(&mut self.playing, true) {
                    self.since = 0;
                    self.graph.chase(self.pos);
                    self.again(true);
                }
            }
            Command::Stop => {
                if std::mem::take(&mut self.playing) {
                    self.graph.cut();
                }
                self.graph.quiet();
                self.again(true);
            }
            Command::Locate(t) => {
                self.pos = self.graph.tempo.sample_at(t.max(0) as f64).round() as u64;
                self.graph.seek(self.pos);
                if self.playing {
                    self.graph.cut();
                    self.graph.chase(self.pos);
                }
                self.wrapped = None;
                self.since = 0;
                self.again(true);
            }
            Command::Looping(on) => {
                self.looping = on;
                self.lines_moved();
            }
            Command::Param(id, v) => self.graph.set_param(id, v),
            Command::Note { track, key, velocity } => self.graph.note(track, key, velocity),
            Command::Repeat { track, key, velocity, every } => self.repeat(track, key, velocity, every),
            Command::LetGo { track, key } => self.graph.let_go(track, key),
            Command::Expression { track, key, bend, pressure, slide } => {
                self.graph.expression(track, key, bend, pressure, slide)
            }
            Command::Panic => {
                self.repeats = [None; REPEATS];
                self.graph.quiet();
            }
            Command::Graph(mut g) => {
                // At the same beat: a new tempo moves where that beat falls.
                let was = self.pos;
                let tick = self.graph.tempo.tick_at(was as f64);
                self.pos = g.tempo.sample_at(tick).round().max(0.0) as u64;
                // A loop that now ends before the playhead takes it along.
                let inside = |l: Option<(u64, u64)>, at: u64| l.is_some_and(|(a, b)| a <= at && at < b);
                if let (true, Some((a, b))) = (self.looping && inside(self.graph.looped, was), g.looped)
                    && self.pos >= b
                {
                    self.pos = a + (self.pos - a) % (b - a).max(1);
                }
                g.seek(self.pos);
                self.wrapped = self.wrapped.and(g.looped);
                if !g.adopt(&mut self.graph, self.pos, was) {
                    self.mend.cut();
                }
                std::mem::swap(&mut self.graph, &mut g);
                self.lines_moved();
                self.spend(Spent::Graph(g));
            }
            Command::Capture(to) => {
                let old = std::mem::replace(&mut self.captures, to);
                self.spend(Spent::Tapped(old));
            }
            Command::Input(to) => {
                self.come = (0, 0);
                if let Some(old) = std::mem::replace(&mut self.input, to) {
                    self.spend(Spent::Input(old));
                }
            }
        }
    }

    /// Sends back what is to be freed.
    fn spend(&self, old: Spent) {
        // A full return queue means the app stopped collecting; keeping it beats freeing it here.
        if let Err(TrySendError::Full(old) | TrySendError::Disconnected(old)) = self.trash.try_send(old) {
            std::mem::forget(old);
        }
    }

    /// Hands the strips listened to what they put out in the block of `n` frames just run.
    fn keep(&mut self, clock: Clock, n: usize) {
        for w in &mut self.captures.0 {
            if !clock.playing {
                w.pause();
                continue;
            }
            let Some((left, right, late)) = self.graph.put_out(w.to.strip()) else { continue };
            // Until its late effects let the first of it through, it is not of the song yet.
            let early = late.saturating_sub(self.since as usize).min(n);
            let mut from = early;
            while from < n {
                // What still sounds from before a jump back ends at the loop's end, inside the block too.
                let at = clock.heard(from, late);
                let left_of = clock.wrapped.filter(|(a, _)| clock.pos + (from as u64) < a + late as u64);
                let run = left_of.map_or(n - from, |(_, b)| (b.saturating_sub(at) as usize).clamp(1, n - from));
                w.put(at, &left[from..from + run], &right[from..from + run]);
                from += run;
            }
        }
    }

    /// Fills `out` (interleaved, `channels` per frame; the first two get the mix). Allocates nothing.
    pub fn process(&mut self, out: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        let frames = out.len() / ch;
        self.buffer(frames, |at, left, right| {
            for (f, (l, r)) in out[at * ch..].chunks_exact_mut(ch).zip(left.iter().zip(right)) {
                f.fill(0.0);
                f[0] = *l;
                if let Some(f) = f.get_mut(1) {
                    *f = *r;
                }
            }
        });
    }

    /// Fills two channel buffers of the same length.
    pub fn process_planar(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.buffer(left.len(), |at, l, r| {
            left[at..at + l.len()].copy_from_slice(l);
            right[at..at + r.len()].copy_from_slice(r);
        });
    }

    /// Runs `frames` frames, handing each block's sound and where it goes to `put`.
    fn buffer(&mut self, frames: usize, mut put: impl FnMut(usize, &[f32], &[f32])) {
        let start = Instant::now();
        let _quiet = crate::dsp::NoDenormals::on();
        let mut done = 0;
        while done < frames {
            let n = self.step(frames - done);
            let (left, right) = self.graph.out_mut(n);
            self.mend.run(left, right);
            put(done, left, right);
            done += n;
        }
        if !self.offline && frames > 0 {
            self.report(frames, start.elapsed().as_secs_f32());
        }
    }

    /// Tells how the buffer of `frames` just made went; it took `took` seconds.
    fn report(&mut self, frames: usize, took: f32) {
        let t = &self.telemetry;
        self.graph.report(&t.meters);
        t.voices.store(self.graph.voices() as u32, Ordering::Relaxed);
        let load = took * self.rate / frames as f32;
        if load > 1.0 {
            t.late.fetch_add(1, Ordering::Relaxed);
        }
        // Up at once and down over about ten buffers, so a buffer that nearly failed is seen.
        let was = t.load();
        t.load.store((if load > was { load } else { was + (load - was) * 0.1 }).to_bits(), Ordering::Relaxed);
    }

    /// Runs one block of at most `want` frames and returns its length; its sound is the graph's last.
    pub(crate) fn step(&mut self, want: usize) -> usize {
        while let Ok(c) = self.commands.try_recv() {
            self.command(c);
        }
        let mut n = want.min(BLOCK).min(self.strike());
        if let Some(o) = &mut self.input {
            // Taken a whole buffer at a time, however a loop's end cuts it up: what brings it goes by the buffer.
            if self.come.0 == self.come.1 {
                self.come = (0, want.min(CAME));
                self.came.clear(self.come.1);
                o.sound.add(&mut self.came.l[..self.come.1], &mut self.came.r[..self.come.1]);
            }
            n = n.min(self.come.1 - self.come.0);
        }
        let span = if self.looping { self.graph.looped } else { None };
        if let Some((a, b)) = span.filter(|_| self.playing)
            && self.pos < b
            && self.pos >= a
        {
            n = n.min((b - self.pos) as usize);
        }
        let clock = Clock { pos: self.pos, playing: self.playing, wrapped: self.wrapped };
        if let Some(o) = &self.input {
            let at = self.come.0..self.come.0 + n;
            self.graph.outside(o.strip, &self.came.l[at.clone()], &self.came.r[at]);
            self.come.0 += n;
        }
        self.graph.run(clock, n, self.shared.then_some(&mut self.pool));
        self.keep(clock, n);
        self.weigh(n);
        if self.repeats.iter().any(Option::is_some) {
            let ticks = n as f64 / self.frames(1.0, self.graph.tempo.tick_at(self.pos as f64));
            self.repeats.iter_mut().flatten().for_each(|r| (r.left, r.since) = (r.left - n, r.since + ticks));
        }
        if self.playing {
            self.pos += n as u64;
            self.since += n as u64;
            if let Some((a, b)) = span
                && self.pos == b
            {
                self.pos = a;
                self.wrapped = span;
                self.graph.wrap((a, b));
            }
            if self.wrapped.is_some_and(|(a, _)| self.pos >= a + self.graph.latency() as u64) {
                self.wrapped = None;
            }
        }
        let t = &self.telemetry;
        let heard = Clock { pos: self.pos, playing: self.playing, wrapped: self.wrapped }
            .heard(0, self.graph.latency().min(self.since as usize));
        t.playing.store(self.playing, Ordering::Relaxed);
        t.sample.store(heard, Ordering::Relaxed);
        t.tick.store(self.graph.tempo.tick_at(heard as f64).to_bits(), Ordering::Relaxed);
        if let Some(live) = &mut self.loudness {
            if t.meters.asked_to_reset() {
                live.reset();
            }
            let (left, right) = self.graph.out();
            if let Some(now) = live.push(&left[..n], &right[..n]) {
                t.meters.put_loudness(now);
            }
            t.meters.put_master(&left[..n], &right[..n]);
            if let Some((l, r)) = self.graph.heard(t.meters.watched()) {
                t.meters.put_scope(&l[..n], &r[..n]);
            }
        }
        n
    }

    /// Counts what the block of `n` frames cost, and decides whether the next is worth spreading over the cores.
    fn weigh(&mut self, n: usize) {
        if self.offline || n == 0 {
            return;
        }
        let per = self.rate * 1e-9 / n as f32;
        let now = self.graph.work() as f32 * per;
        // Help is called for within a few blocks, and let go slowly.
        self.busy += (now - self.busy) * if now > self.busy { 0.3 } else { 0.02 };
        self.shared = self.pool.helpers() > 0 && self.busy > if self.shared { GATHER } else { SPREAD };
        for (id, took) in self.graph.shares() {
            if let Some(s) = self.telemetry.shares.get(usize::from(id)) {
                let was = f32::from_bits(s.load(Ordering::Relaxed));
                s.store((was + (took as f32 * per - was) * 0.05).to_bits(), Ordering::Relaxed);
            }
        }
    }

    /// Where the engine is, in samples.
    pub fn position(&self) -> u64 {
        self.pos
    }

    pub(crate) fn graph(&self) -> &Graph {
        &self.graph
    }

    pub(crate) fn graph_mut(&mut self) -> &mut Graph {
        &mut self.graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::{EffectKind, EffectSpec};
    use crate::instrument::{InstrumentSpec, Kind};
    use crate::param::Slot;
    use crate::project::{Clip, Note, Send, TrackSource};
    use crate::rt_guard::assert_no_alloc;
    use crate::{PPQ, Sample};

    /// A track whose instrument is a sampler of one full-scale sample, so every note start shows as a step.
    fn clicks(p: &mut Project, bank: &mut Bank, notes: Vec<Note>) -> u16 {
        bank.insert(1, Sample::mono(48_000.0, vec![1.0; 48]));
        let mut spec = InstrumentSpec::new(Kind::Sampler { sample: 1, slices: Vec::new() });
        spec.params = vec![0.0, 60.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let pat = p.add_pattern("P", PPQ * 4, notes);
        let t = p.add_track("Clicks", TrackSource::Instrument(spec));
        p.track_mut(t).unwrap().clips.push(Clip::pattern(0, PPQ * 4, pat));
        t
    }

    fn onsets(x: &[f32]) -> Vec<usize> {
        (0..x.len()).filter(|&i| x[i].abs() > 0.05 && (i == 0 || x[i - 1].abs() <= 0.05)).collect()
    }

    fn render(e: &mut Engine, frames: usize, block: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        assert_no_alloc(|| {
            for c in out.chunks_mut(block * 2) {
                e.process(c, 2);
            }
        });
        out.chunks(2).map(|f| f[0]).collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn notes_start_on_their_exact_sample_whatever_the_buffer() {
        let mut p = Project::new("T");
        let mut bank = Bank::default();
        let notes = (0..4).map(|i| Note::new(i * PPQ + i * 7, PPQ / 4, 60, 1.0)).collect();
        clicks(&mut p, &mut bank, notes);
        let want: Vec<usize> = (0..4).map(|i| p.tempo.sample_at((i * PPQ + i * 7) as f64).round() as usize).collect();
        for block in [37, 64, 256, 1000] {
            let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
            s.play();
            let got = onsets(&render(&mut e, 100_000, block));
            assert_eq!(got, want, "block {block}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_loop_repeats_on_the_sample() {
        let mut p = Project::new("L");
        let mut bank = Bank::default();
        clicks(&mut p, &mut bank, vec![Note::new(0, 100, 60, 1.0)]);
        p.looped = Some((0, PPQ));
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.send(Command::Looping(true));
        s.play();
        assert_eq!(onsets(&render(&mut e, 80_000, 333)), [0, 24_000, 48_000, 72_000]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn tempo_changes_move_later_notes() {
        let mut p = Project::new("Tempo");
        let mut bank = Bank::default();
        let notes = (0..4).map(|i| Note::new(i * PPQ, 100, 60, 1.0)).collect();
        clicks(&mut p, &mut bank, notes);
        p.tempo.set(2 * PPQ, 60.0);
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        assert_eq!(onsets(&render(&mut e, 160_000, 512)), [0, 24_000, 48_000, 96_000]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn notes_keep_to_a_gliding_tempo_and_an_edit_of_it_keeps_the_beat() {
        let mut p = Project::new("Glide");
        let mut bank = Bank::default();
        let notes = (0..8).map(|i| Note::new(i * PPQ / 2, 100, 60, 1.0)).collect();
        clicks(&mut p, &mut bank, notes);
        p.tempo.glide(0, 100.0);
        p.tempo.set(3 * PPQ, 160.0);
        p.tempo.set_meter(2 * PPQ, 3, 8);
        let at = |p: &Project, i: i64| p.tempo.sample_at((i * PPQ / 2) as f64).round() as usize;
        let want: Vec<usize> = (0..8).map(|i| at(&p, i)).collect();
        assert!(want[1] - want[0] > want[6] - want[5], "it speeds up");
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        assert_eq!(onsets(&render(&mut e, 90_000, 256)), want);
        // Halfway through the third half beat the song goes to a steady 120: the next note comes when its beat does.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        let here = (want[2] + want[3]) / 2;
        render(&mut e, here, here);
        let tick = p.tempo.tick_at(here as f64);
        p.tempo = crate::TempoMap::new(120.0);
        s.load(&p, &bank);
        let next = onsets(&render(&mut e, 20_000, 256))[0] as f64;
        assert!((next - ((3 * PPQ / 2) as f64 - tick) * 25.0).abs() <= 1.0, "{next}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_held_note_is_repeated_on_the_songs_lines() {
        let mut p = Project::new("Roll");
        let mut bank = Bank::default();
        clicks(&mut p, &mut bank, Vec::new());
        let track = p.tracks[0].id;
        p.looped = Some((0, PPQ));
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.send(Command::Looping(true));
        s.play();
        // Struck at 1000 frames, then on every sixteenth, 6000 frames at 120, round the loop's end too.
        render(&mut e, 1000, 256);
        assert!(s.notes().repeat(track, 60, 1.0, PPQ / 4));
        let got = onsets(&render(&mut e, 29_000, 300));
        assert_eq!(got, [0, 5_000, 11_000, 17_000, 23_000]);
        let told: Vec<f64> = s.struck().map(|x| x.tick).collect();
        assert_eq!(told, [40.0, 240.0, 480.0, 720.0, 0.0]);
        // Twice as fast from its next strike; let go, it stops.
        s.notes().repeat(track, 60, 0.5, PPQ / 8);
        let got = onsets(&render(&mut e, 12_000, 256));
        assert_eq!(got, [0, 3_000, 6_000, 9_000]);
        s.notes().repeat(track, 60, 0.0, PPQ / 8);
        assert!(onsets(&render(&mut e, 12_000, 256)).is_empty());
        // Just before a line, the next strike waits for the one after.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        render(&mut e, 5_500, 100);
        s.notes().repeat(track, 60, 1.0, PPQ / 4);
        assert_eq!(onsets(&render(&mut e, 10_000, 256)), [0, 6_500]);
        assert_eq!(s.struck().map(|x| x.line).collect::<Vec<_>>(), [240.0, 480.0], "each line has one strike");
        // A new tempo under it moves its lines: at 60 a sixteenth is 12,000 frames.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        s.notes().repeat(track, 60, 1.0, PPQ / 4);
        assert_eq!(onsets(&render(&mut e, 3_000, 256)), [0]);
        let mut q = p.clone();
        q.tempo = crate::TempoMap::new(60.0);
        s.load(&q, &bank);
        let x = render(&mut e, 20_000, 256);
        // The first sound after an edit is led in over its first few samples.
        assert_eq!((x[6_000], onsets(&x)[1]), (0.0, 18_000));
        assert!(x[5_000..6_000].iter().all(|v| *v == 0.0) && x[6_001] > 0.0);
        // However often the graph is made anew, every line has its strike, and one only.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        s.notes().repeat(track, 60, 1.0, PPQ / 4);
        for _ in 0..240 {
            render(&mut e, 100, 100);
            s.load(&p, &bank);
        }
        assert_eq!(s.struck().map(|x| x.tick).collect::<Vec<_>>(), [0.0, 240.0, 480.0, 720.0]);
        // Held while the song stands, it is there on the first beat once that plays.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.notes().repeat(track, 60, 1.0, PPQ);
        render(&mut e, 5_000, 256);
        s.play();
        assert_eq!(onsets(&render(&mut e, 30_000, 256)), [0, 24_000]);
        // Let go before the engine came to it, it is struck once.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.notes().repeat(track, 60, 1.0, PPQ / 4);
        s.notes().repeat(track, 60, 0.0, 0);
        assert_eq!((onsets(&render(&mut e, 10_000, 256)), s.struck().count()), (vec![0], 1));
        // Just before the loop's end too: struck at its start again would be a stumble.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.send(Command::Looping(true));
        s.play();
        render(&mut e, 23_500, 100);
        s.notes().repeat(track, 60, 1.0, PPQ / 4);
        assert_eq!(onsets(&render(&mut e, 10_000, 256)), [0, 6_500]);
        // Nor does an edit bring back the line passed by, or the one just struck.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.send(Command::Looping(true));
        s.play();
        render(&mut e, 5_500, 100);
        s.notes().repeat(track, 60, 1.0, PPQ / 4);
        render(&mut e, 100, 100);
        s.load(&p, &bank);
        assert_eq!(onsets(&render(&mut e, 6_401, 6_401)), [6_400]);
        s.load(&p, &bank);
        render(&mut e, 6_100, 256);
        assert_eq!(s.struck().map(|x| x.line).collect::<Vec<_>>(), [240.0, 480.0, 720.0]);
        // Played from a sixteenth into a beat, quarters are still the song's.
        let mut q = p.clone();
        (q.tempo.origin, q.looped) = (PPQ / 4, Some((0, 2 * PPQ)));
        let (s, mut e) = connect(&q, &bank, Setup::new(48_000.0));
        s.send(Command::Looping(true));
        s.play();
        s.notes().repeat(track, 60, 1.0, PPQ);
        assert_eq!(onsets(&render(&mut e, 70_000, 256)), [0, 18_000, 42_000, 66_000]);
        // Round a loop that is no whole number of its lines long, the line ahead is the loop's start.
        let mut q = p.clone();
        q.looped = Some((0, PPQ / 4 * 15));
        let (s, mut e) = connect(&q, &bank, Setup::new(48_000.0));
        s.send(Command::Looping(true));
        s.play();
        render(&mut e, 88_800, 100);
        s.notes().repeat(track, 60, 1.0, PPQ);
        assert_eq!(onsets(&render(&mut e, 27_000, 256)), [0, 25_200]);
        assert_eq!(s.struck().map(|x| x.line).collect::<Vec<_>>(), [0.0, 960.0]);
        // Every pad held by a pedal is struck, and one that is to ring on is struck no more.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        (0..70).for_each(|k| assert!(s.notes().repeat(track, k, 1.0, PPQ / 4)));
        render(&mut e, 256, 256);
        assert_eq!(s.struck().count(), REPEATS);
        (0..70).for_each(|k| assert!(s.notes().repeat(track, k, 1.0, 0)));
        render(&mut e, 13_000, 256);
        assert_eq!(s.struck().count(), 0);
        // Stopped, it goes by its own time, without a hitch in the sound's thread.
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.notes().repeat(track, 60, 1.0, PPQ / 4);
        assert_eq!(onsets(&render(&mut e, 13_000, 256)), [0, 6_000, 12_000]);
        let mut out = vec![0.0; 2 * 9_600];
        crate::rt_guard::assert_no_alloc(|| e.process(&mut out, 2));
    }

    #[test]
    fn faders_sends_and_buses_mix_as_set() {
        let mut p = Project::new("Mix");
        let mut bank = Bank::default();
        bank.insert(9, Sample::mono(48_000.0, vec![0.5; 48_000]));
        let bus = p.add_bus("Bus");
        let t = p.add_track("Audio", TrackSource::Audio);
        let tr = p.track_mut(t).unwrap();
        tr.clips.push(Clip::audio(0, PPQ * 2, 9));
        tr.strip.gain_db = -6.0206;
        tr.strip.sends.push(Send { bus, level_db: 0.0, pre_fader: true });
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        let out = render(&mut e, 4096, 512);
        // Post-fader 0.25 straight to the master, plus 0.5 through the bus at unity.
        assert!((out[2000] - 0.75).abs() < 1e-3, "{}", out[2000]);
        s.set_param(ParamId::new(bus, Slot::Strip, 2), 1.0);
        let out = render(&mut e, 4096, 512);
        assert!((out[2000] - 0.25).abs() < 1e-3, "{}", out[2000]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn automation_moves_the_fader_while_playing() {
        let mut p = Project::new("Auto");
        let mut bank = Bank::default();
        bank.insert(9, Sample::mono(48_000.0, vec![1.0; 96_000]));
        let t = p.add_track("A", TrackSource::Audio);
        let tr = p.track_mut(t).unwrap();
        tr.clips.push(Clip::audio(0, PPQ * 4, 9));
        let mut lane = crate::automation::Lane::new(ParamId::new(t, Slot::Strip, 0));
        lane.put(0, -60.0);
        lane.put(PPQ * 2, 0.0);
        tr.strip.automation.push(lane);
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        let out = render(&mut e, 60_000, 480);
        assert!(out[100] < 0.01);
        assert!((out[50_000] - 1.0).abs() < 1e-3);
        assert!(out[30_000] > out[20_000]);
    }

    #[test]
    fn swapping_graphs_and_live_notes_allocate_nothing() {
        let mut p = Project::new("Swap");
        let mut bank = Bank::default();
        let t = clicks(&mut p, &mut bank, vec![Note::new(0, 100, 60, 1.0)]);
        p.track_mut(t).unwrap().strip.inserts.push(EffectSpec::new(EffectKind::Reverb));
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        render(&mut e, 4096, 256);
        s.load(&p, &bank);
        s.note(t, 64, 1.0);
        render(&mut e, 4096, 256);
        assert!(e.telemetry.playing());
        s.collect();
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn the_voices_sounding_are_counted_and_audio_clips_with_them() {
        let mut p = Project::new("Voices");
        let mut bank = Bank::default();
        bank.insert(9, Sample::mono(48_000.0, vec![0.5; 96_000]));
        let pat = p.add_pattern("Chord", PPQ * 4, [60, 64, 67].map(|k| Note::new(0, PPQ, k, 1.0)).to_vec());
        let t = p.add_track("Synth", TrackSource::Instrument(InstrumentSpec::new(Kind::Synth)));
        p.track_mut(t).unwrap().clips.push(Clip::pattern(0, PPQ * 4, pat));
        let a = p.add_track("Audio", TrackSource::Audio);
        p.track_mut(a).unwrap().clips.push(Clip::audio(0, PPQ * 2, 9));
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        render(&mut e, 512, 256);
        assert_eq!(s.telemetry().voices(), 0, "nothing plays yet");
        s.play();
        render(&mut e, 4096, 256);
        assert_eq!(s.telemetry().voices(), 4, "three keys and a clip");
        // The clip ends after two beats and the chord has died away long before four.
        render(&mut e, 90_000, 256);
        assert_eq!(s.telemetry().voices(), 0);
        s.telemetry().late.store(3, Ordering::Relaxed);
        s.telemetry().forget_late();
        assert_eq!(s.telemetry().late(), 0);
    }
}
