//! Outside plugins (CLAP, VST3, Audio Units), each in a helper process so that a crash or a stall costs one slot only.
//! [`Plugins`] keeps the helpers across edits; a [`Hosted`] is one graph's hold on one. Blocks go to helpers as the
//! ones before come back, [`LATE`] frames late, which the graph makes up for; one not back in time plays dry.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

pub use djsugar_plugin_host::Editor;
use djsugar_plugin_host::shm::BEND;
use djsugar_plugin_host::{
    Action, Connection, Expression, Helper, Limits, Meter, Midi, Options, Param, Plugin, Policy, Status,
    Transport as HostTransport, spawn,
};

use crate::Setup;
use crate::fx::{Block, Effect, EffectKind, PLUGIN_KNOBS, PluginFormat, PluginRef, Transport};
use crate::instrument::Instrument;
use crate::loudness::peak_of;
use crate::mixer::{Late, Stereo};
use crate::param::Slot;
use crate::project::{Project, TrackSource};

/// Frames a helper is given at a time.
const BLOCK: usize = 128;
/// Frames a plugin comes late because of that.
pub const LATE: usize = 2 * BLOCK;
const MAX_EVENTS: usize = 128;
const KNOBS: usize = PLUGIN_KNOBS.len();
/// How long a render to a file waits for a block.
const PATIENCE: Duration = Duration::from_secs(10);
/// How often the helpers are looked after.
const LOOK: Duration = Duration::from_millis(250);

/// Where in the mixer a plugin sits: a strip's id, and its instrument or an insert slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub strip: u16,
    pub slot: Slot,
}

/// How a plugin is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Loading; its slot plays dry until it is there.
    Starting,
    Running,
    /// It failed to load, or crashed or hung too often; the text says which.
    Stopped(String),
}

/// One of a plugin's knobs as it stands, 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Knob {
    pub name: String,
    pub value: f32,
    /// The value as the plugin words it ("2.4 kHz"); empty where it has no words.
    pub text: String,
}

/// A parameter moved in a plugin's own window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Touched {
    pub place: Place,
    pub id: u32,
    pub name: String,
}

/// The song's metres: from which quarter note on, beats to a bar and the note a beat is.
type Metres = Arc<Vec<(f64, u32, u32)>>;

fn metre_at(metres: &Metres, beat: f64) -> Option<Meter> {
    let i = metres.partition_point(|m| m.0 <= beat).max(1) - 1;
    let &(from, beats, unit) = metres.get(i)?;
    let bar = f64::from(beats) * 4.0 / f64::from(unit.max(1));
    Some(Meter { beats, unit, bar: from + ((beat - from) / bar).floor() * bar })
}

fn unit(p: &Param, v: f32) -> f32 {
    let (min, max) = (p.min as f32, p.max as f32);
    if max > min { ((v - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 }
}

/// Locks off the audio thread. What a panic left behind is still whole here: every change is a single store.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Beats that pass in `frames`.
fn beats(t: Transport, frames: usize, rate: f32) -> f64 {
    if t.playing { frames as f64 * t.bpm / 60.0 / f64::from(rate) } else { 0.0 }
}

/// The audio thread's side of one plugin.
struct Stream {
    conn: Option<Connection>,
    effect: bool,
    /// The block being filled, the one the helper has, and the one being played.
    filling: [Vec<f32>; 2],
    given: [Vec<f32>; 2],
    playing: [Vec<f32>; 2],
    /// The same block of every extra output.
    extras: Vec<Stereo>,
    /// The sidechain of the block being filled, and whether there is any.
    side: [Vec<f32>; 2],
    keyed: bool,
    at: usize,
    out: bool,
    /// What the helper has is from before a gap.
    old: bool,
    /// Holds the untouched sound as long as the plugin holds its own.
    held: Late,
    events: Vec<Midi>,
    start: Transport,
    rate: f32,
    deadline: Duration,
    /// Each knob's place among the plugin's parameters with its range, and the value it last got.
    knobs: Vec<Option<(usize, f32, f32)>>,
    turned: [f32; KNOBS],
    /// Notes held, and frames of silence since.
    keys: u128,
    quiet: usize,
    /// How each key was last bent, pressed and slid, to send only what changed.
    played: Box<[[f32; 3]; 128]>,
    /// The MIDI channel each key was last struck on, for it to be let go on the same.
    on: Box<[u8; 128]>,
}

impl Stream {
    fn new(effect: bool, setup: &Setup) -> Self {
        let block = || [vec![0.0; BLOCK], vec![0.0; BLOCK]];
        let half = Duration::from_secs_f32(BLOCK as f32 / setup.sample_rate * 0.5);
        Self {
            conn: None,
            effect,
            filling: block(),
            given: block(),
            playing: block(),
            extras: Vec::new(),
            side: block(),
            keyed: false,
            at: 0,
            out: false,
            old: false,
            held: Late::default(),
            events: Vec::with_capacity(MAX_EVENTS),
            start: Transport::default(),
            rate: setup.sample_rate,
            deadline: if setup.offline { PATIENCE } else { half },
            knobs: Vec::new(),
            turned: [f32::NAN; KNOBS],
            keys: 0,
            quiet: 0,
            played: Box::new([[0.0; 3]; 128]),
            on: Box::new([0; 128]),
        }
    }

    /// [`Stream::run`] for an instrument: adds its sound to `left` and `right`, and its outputs past the first to
    /// `extras` from frame `from` on, or to `left` and `right` where those end.
    fn play(
        &mut self,
        (left, right): (&mut [f32], &mut [f32]),
        (extras, from): (&mut [Stereo], usize),
        mut t: Transport,
        knobs: &[AtomicU32; KNOBS],
        metres: &Metres,
    ) {
        let add = |out: &mut [f32], x: &[f32]| out.iter_mut().zip(x).for_each(|(o, v)| *o += v);
        let mut done = 0;
        while done < left.len() {
            let n = (BLOCK - self.at).min(left.len() - done);
            if self.at == 0 {
                self.start = t;
            }
            t.beat += beats(t, n, self.rate);
            let now = self.at..self.at + n;
            add(&mut left[done..done + n], &self.playing[0][now.clone()]);
            add(&mut right[done..done + n], &self.playing[1][now.clone()]);
            for (i, x) in self.extras.iter().enumerate() {
                let there = from + done..from + done + n;
                let (l, r) = match extras.get_mut(i) {
                    Some(e) => (&mut e.l[there.clone()], &mut e.r[there]),
                    None => (&mut left[done..done + n], &mut right[done..done + n]),
                };
                add(l, &x.l[now.clone()]);
                add(r, &x.r[now.clone()]);
            }
            self.at += n;
            done += n;
            if self.at == BLOCK {
                self.turn(knobs, metres);
            }
        }
    }

    /// Takes a block in and gives back what came in [`LATE`] frames ago, through the plugin.
    fn run(&mut self, b: Block<'_>, knobs: &[AtomicU32; KNOBS], metres: &Metres) {
        let Block { left, right, key, transport: t } = b;
        let mut done = 0;
        while done < left.len() {
            if self.at == 0 {
                self.start = t;
                self.start.beat += beats(t, done, self.rate);
            }
            let n = (BLOCK - self.at).min(left.len() - done);
            for (ch, side) in [&mut *left, &mut *right].into_iter().enumerate() {
                let (new, at) = (&mut side[done..done + n], self.at..self.at + n);
                self.filling[ch][at.clone()].copy_from_slice(new);
                new.copy_from_slice(&self.playing[ch][at]);
            }
            if let Some((l, r)) = key {
                self.side[0][self.at..self.at + n].copy_from_slice(&l[done..done + n]);
                self.side[1][self.at..self.at + n].copy_from_slice(&r[done..done + n]);
                self.keyed = true;
            }
            self.at += n;
            done += n;
            if self.at == BLOCK {
                self.turn(knobs, metres);
            }
        }
    }

    /// Takes up the block the helper has and hands it the one just filled.
    fn turn(&mut self, knobs: &[AtomicU32; KNOBS], metres: &Metres) {
        self.at = 0;
        let [l, r] = &mut self.playing;
        let wet = match &mut self.conn {
            Some(c) if self.out => c.collect([l, r], self.deadline).is_wet(),
            _ => false,
        };
        // One value that is no number would sound on in every echo and filter after this slot.
        let whole = |x: &[f32]| x.iter().sum::<f32>().is_finite();
        let wet = wet && self.playing.iter().all(|x| whole(x));
        let fresh = wet && !self.old;
        if std::mem::take(&mut self.old) {
            self.playing.iter_mut().for_each(|side| side.fill(0.0));
        } else if !wet {
            for (to, dry) in self.playing.iter_mut().zip(&self.given) {
                if self.effect { to.copy_from_slice(dry) } else { to.fill(0.0) }
            }
        }
        for (n, x) in self.extras.iter_mut().enumerate() {
            match self.conn.as_ref().filter(|_| fresh) {
                Some(c) => c.extra(n, [&mut x.l, &mut x.r]),
                None => x.clear(BLOCK),
            }
            if !(whole(&x.l) && whole(&x.r)) {
                x.clear(BLOCK);
            }
        }
        let silent = |x: &[f32]| peak_of(x) < 1e-5;
        let silent = self.playing.iter().all(|x| silent(x)) && self.extras.iter().all(|x| silent(&x.l) && silent(&x.r));
        self.quiet = if silent && self.keys == 0 && self.events.is_empty() { self.quiet + BLOCK } else { 0 };
        self.out = false;
        if let Some(c) = &mut self.conn {
            for (i, knob) in self.knobs.iter().enumerate() {
                let v = f32::from_bits(knobs[i].load(Ordering::Relaxed));
                if let Some((param, min, max)) = *knob
                    && !v.is_nan()
                    && v.to_bits() != self.turned[i].to_bits()
                {
                    self.turned[i] = v;
                    c.set_param(param, min + (max - min) * v);
                }
            }
            let Transport { bpm, beat, playing } = self.start;
            let t = HostTransport { bpm, beat, playing, meter: metre_at(metres, beat) };
            let side = std::mem::take(&mut self.keyed).then_some([&self.side[0][..], &self.side[1][..]]);
            self.out = c.send_keyed([&self.filling[0], &self.filling[1]], side, t, &self.events).is_ok();
        }
        if self.out || self.conn.is_none() {
            self.events.clear();
        } else {
            // It is still on an earlier block: the notes wait, so none hangs.
            self.events.iter_mut().for_each(|e| e.frame = 0);
        }
        std::mem::swap(&mut self.filling, &mut self.given);
        let [l, r] = &mut self.given;
        self.held.run(l, r);
    }

    fn event(&mut self, data: [u8; 3]) {
        self.push(Midi { frame: self.at as u32, data });
    }

    fn push(&mut self, m: Midi) {
        if self.events.len() < MAX_EVENTS {
            self.events.push(m);
        }
    }

    /// Plays key `key` as `value` (0 to 1) says.
    fn express(&mut self, key: u8, kind: Expression, value: f32) {
        self.push(Midi::expression(self.at as u32, key, kind, value));
    }

    fn reset(&mut self) {
        for side in self.filling.iter_mut().chain(&mut self.given).chain(&mut self.playing) {
            side.fill(0.0);
        }
        self.extras.iter_mut().for_each(|x| x.clear(BLOCK));
        self.held.clear();
        self.old = self.out;
    }
}

/// One plugin and its helper, shared by the graphs that play it, the app and the thread that starts it.
struct Slotted {
    /// With the state it was last known to have, to start it again from.
    plugin: Mutex<PluginRef>,
    /// The state the project last gave: a new one there is loaded, one only the plugin has is left alone.
    given: Mutex<Option<Vec<u8>>>,
    /// Nothing was turned here since [`Plugins::state`], and the moves in its window counted then.
    fresh: AtomicBool,
    counted: AtomicU32,
    place: Mutex<Place>,
    effect: bool,
    /// Knob values asked for, as `f32` bits; NaN leaves the plugin's own.
    knobs: [AtomicU32; KNOBS],
    /// What its window is called after its own name: the strip and the slot.
    title: Mutex<String>,
    /// What the project's knobs were last, to tell a turned one from one the plugin's window moved.
    spec: Mutex<Vec<f32>>,
    /// Only ever tried, never waited for, by the audio thread.
    stream: Mutex<Stream>,
    helper: Mutex<Option<Helper>>,
    phase: Mutex<Phase>,
    latency: AtomicUsize,
    /// Frames it may ring for.
    tail: AtomicUsize,
    policy: Mutex<Policy>,
    /// Set when it started or stopped, for the app to build the graph anew.
    changed: Arc<AtomicBool>,
}

impl std::fmt::Debug for Slotted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slotted").field("place", &self.place).field("phase", &self.phase).finish_non_exhaustive()
    }
}

/// What starting a helper takes.
#[derive(Clone, Debug)]
struct Start {
    helper: Option<PathBuf>,
    rate: f32,
    offline: bool,
}

/// How long a strip waits for a plugin to ring out. One that does not say gets ten seconds; one that says little gets
/// a second, as many say nothing rings when something does.
fn ring(tail: Option<u32>, rate: f32) -> usize {
    match tail {
        None => (rate * 10.0) as usize,
        Some(u32::MAX) => usize::MAX,
        Some(t) => (t as usize).max(rate as usize),
    }
}

impl Slotted {
    fn new(p: &PluginRef, params: &[f32], place: Place, setup: &Setup, changed: &Arc<AtomicBool>) -> Arc<Self> {
        let effect = place.slot != Slot::Source;
        // A saved state holds the knobs too, and newer ones when they were turned in the plugin's own window.
        let first = |i: usize| if p.state.is_none() { params.get(i).copied().unwrap_or(f32::NAN) } else { f32::NAN };
        // A plugin too slow for a second straight counts as hung; how much of a core it takes is the maker's call.
        let limits = Limits {
            max_missed: (setup.sample_rate / BLOCK as f32) as u32,
            cpu_budget: f32::INFINITY,
            ..Limits::default()
        };
        Arc::new(Self {
            plugin: Mutex::new(p.clone()),
            given: Mutex::new(p.state.clone()),
            fresh: AtomicBool::new(false),
            counted: AtomicU32::new(0),
            place: Mutex::new(place),
            effect,
            title: Mutex::default(),
            knobs: std::array::from_fn(|i| AtomicU32::new(first(i).to_bits())),
            spec: Mutex::new(params.to_vec()),
            stream: Mutex::new(Stream::new(effect, setup)),
            helper: Mutex::new(None),
            phase: Mutex::new(Phase::Starting),
            latency: AtomicUsize::new(0),
            tail: AtomicUsize::new(ring(None, setup.sample_rate)),
            policy: Mutex::new(Policy::new(limits)),
            changed: changed.clone(),
        })
    }

    /// Changes the stream off the audio thread. Tried again and again rather than waited for, so the audio thread
    /// never has a sleeper to wake when it lets go.
    fn stream(&self) -> MutexGuard<'_, Stream> {
        loop {
            match self.stream.try_lock() {
                Ok(s) => return s,
                Err(TryLockError::Poisoned(s)) => return s.into_inner(),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_micros(200)),
            }
        }
    }

    /// Starts a helper on a thread of its own; the slot plays dry meanwhile.
    fn start(self: &Arc<Self>, start: Start) {
        *lock(&self.phase) = Phase::Starting;
        let (weak, p, title) = (Arc::downgrade(self), lock(&self.plugin).clone(), lock(&self.title).clone());
        let begun = std::thread::Builder::new().name("plugin-start".into()).spawn(move || {
            let started = launch(&p, title, &start);
            // The slot may be gone by now: then so is the helper.
            if let Some(slot) = weak.upgrade() {
                slot.install(started);
            }
        });
        if let Err(e) = begun {
            self.install(Err(e.to_string()));
        }
    }

    fn install(&self, started: Result<(Connection, Helper), String>) {
        let phase = match started {
            Ok((conn, helper)) => {
                let latency = helper.info().latency as usize;
                let held = Late::new(latency);
                let knobs = places(&lock(&self.plugin).knobs, &helper.info().params);
                let extras = if self.effect { 0 } else { helper.info().outputs.len() };
                let mut extras: Vec<Stereo> = (0..extras).map(|_| Stereo::new(BLOCK)).collect();
                *lock(&self.helper) = Some(helper);
                let mut s = self.stream();
                s.held = held;
                s.knobs = knobs;
                s.turned = [f32::NAN; KNOBS];
                s.out = false;
                std::mem::swap(&mut s.extras, &mut extras);
                let old = s.conn.replace(conn);
                drop(s);
                drop((old, extras));
                self.latency.store(latency, Ordering::Relaxed);
                Phase::Running
            }
            Err(e) => Phase::Stopped(e),
        };
        *lock(&self.phase) = phase;
        self.changed.store(true, Ordering::Relaxed);
    }

    /// Lets the helper go; the slot plays dry.
    fn stop(&self, why: String) {
        let conn = self.stream().conn.take();
        drop(conn);
        *lock(&self.helper) = None;
        *lock(&self.phase) = Phase::Stopped(why);
        self.changed.store(true, Ordering::Relaxed);
    }

    /// Brings it to what the project says now. `Err` when only a new start can.
    fn follow(&self, p: &PluginRef, params: &[f32]) -> Result<(), ()> {
        let mut known = lock(&self.plugin);
        let mut spec = lock(&self.spec);
        for (i, v) in params.iter().enumerate().take(KNOBS) {
            // A knob just given to a parameter leaves it where it is until it is turned.
            if known.knobs.get(i) == p.knobs.get(i) && spec.get(i).is_some_and(|was| was != v) {
                self.fresh.store(false, Ordering::Relaxed);
                self.knobs[i].store(v.to_bits(), Ordering::Relaxed);
            }
        }
        *spec = params.to_vec();
        drop(spec);
        if known.knobs != p.knobs {
            for (i, knob) in self.knobs.iter().enumerate() {
                if known.knobs.get(i) != p.knobs.get(i) {
                    knob.store(f32::NAN.to_bits(), Ordering::Relaxed);
                }
            }
            known.knobs.clone_from(&p.knobs);
            if let Some(h) = &*lock(&self.helper) {
                let knobs = places(&p.knobs, &h.info().params);
                if knobs.iter().any(Option::is_none) {
                    known.state = h.save_state().ok().or_else(|| p.state.clone());
                    return Err(());
                }
                let mut s = self.stream();
                s.knobs = knobs;
                s.turned = [f32::NAN; KNOBS];
            }
        }
        let mut given = lock(&self.given);
        if p.state.is_some() && *given != p.state {
            given.clone_from(&p.state);
            // One that was just asked for is what the plugin has already.
            let has = known.state == p.state && self.fresh.load(Ordering::Relaxed);
            known.state.clone_from(&p.state);
            if let (Some(state), Some(h)) = (&p.state, &*lock(&self.helper))
                && !(has && h.touched().0 == self.counted.load(Ordering::Relaxed))
            {
                self.knobs.iter().for_each(|k| k.store(f32::NAN.to_bits(), Ordering::Relaxed));
                if h.load_state(state).is_err() {
                    return Err(());
                }
            }
        }
        Ok(())
    }

    /// Takes up what a running plugin says of its delay and its tail: both can change as it plays.
    fn listen(&self, rate: f32) {
        let Some((latency, tail)) = lock(&self.helper).as_ref().map(|h| (h.latency() as usize, h.tail())) else {
            return;
        };
        self.tail.store(ring(tail, rate), Ordering::Relaxed);
        if self.latency.swap(latency, Ordering::Relaxed) != latency {
            let held = Late::new(latency);
            let old = std::mem::replace(&mut self.stream().held, held);
            drop(old);
            self.changed.store(true, Ordering::Relaxed);
        }
    }

    /// What to do about a helper that crashed or hangs; `None` when it is well.
    fn check(&self) -> Option<(Action, &'static str)> {
        let mut helper = lock(&self.helper);
        let h = helper.as_mut()?;
        let mut policy = lock(&self.policy);
        if h.is_gone() || h.status() != Status::Running {
            return Some((policy.on_crash(), "it crashed"));
        }
        match policy.on_missed(h.missed_in_row()) {
            Action::Keep => None,
            act => Some((act, "it stopped answering")),
        }
    }
}

/// Where each picked parameter id is among the plugin's parameters, with its range.
fn places(ids: &[u32], params: &[Param]) -> Vec<Option<(usize, f32, f32)>> {
    let find = |id: &u32| {
        let i = params.iter().position(|p| p.id == *id)?;
        Some((i, params[i].min as f32, params[i].max as f32))
    };
    ids.iter().take(KNOBS).map(find).collect()
}

fn launch(p: &PluginRef, title: String, start: &Start) -> Result<(Connection, Helper), String> {
    let helper = start.helper.clone().ok_or("this build runs no plugins")?;
    let plugin = match p.format {
        PluginFormat::Clap => Plugin::Clap { file: p.file.clone(), id: p.id.clone() },
        PluginFormat::Vst3 => Plugin::Vst3 { file: p.file.clone(), id: p.id.clone() },
        PluginFormat::AudioUnit => Plugin::Au { id: p.id.clone() },
    };
    let opts = Options {
        helper,
        plugin,
        sample_rate: start.rate as u32,
        max_frames: BLOCK,
        title: Some(format!("{{name}} · {title}")),
        state: p.state.clone(),
        picks: p.knobs.iter().copied().take(KNOBS).enumerate().collect(),
        offline: start.offline,
    };
    spawn(&opts).map_err(|e| e.to_string())
}

/// The plugins a studio runs, by their [`Place`]. The project says which there should be; an edit keeps those that
/// are still wanted running and starts or stops the rest. Everything here is for the app's threads, not the audio one.
#[derive(Debug, Default)]
pub struct Plugins {
    slots: Mutex<Vec<Arc<Slotted>>>,
    changed: Arc<AtomicBool>,
    looked: Mutex<Option<Instant>>,
    start: Mutex<Option<Start>>,
    metres: Mutex<Metres>,
    /// The moves seen in each plugin's window, by its helper's process.
    touches: Mutex<HashMap<u32, u32>>,
}

impl Plugins {
    /// Makes the running plugins those `p` asks for. New ones load in the background, except for a render to a file,
    /// which waits for them.
    pub(crate) fn arrange(&self, p: &Project, setup: &Setup) {
        let mut wanted: Vec<(Place, &PluginRef, &[f32])> = Vec::new();
        let strips = p.tracks.iter().map(|t| (t.id, &t.strip)).chain(p.buses.iter().map(|b| (b.id, &b.strip)));
        for (strip, s) in strips.chain([(0, &p.master)]) {
            for (n, f) in s.inserts.iter().enumerate() {
                if let EffectKind::Plugin(p) = &f.kind {
                    wanted.push((Place { strip, slot: Slot::Insert(n as u8) }, p, &f.params));
                }
            }
        }
        for t in &p.tracks {
            if let TrackSource::Plugin(p) = &t.source {
                wanted.push((Place { strip: t.id, slot: Slot::Source }, p, &[]));
            }
        }
        let start = Start { helper: setup.plugin_helper.clone(), rate: setup.sample_rate, offline: setup.offline };
        *lock(&self.start) = Some(start.clone());
        let quarter = crate::PPQ as f64;
        // In the song's own beats, as the transport tells them.
        let song =
            |n: usize, tick: crate::Tick| (if n == 0 { p.tempo.bar } else { tick + p.tempo.origin }) as f64 / quarter;
        let metres = p.tempo.meters().iter().enumerate().map(|(n, m)| (song(n, m.tick), m.beats, m.unit)).collect();
        *lock(&self.metres) = Arc::new(metres);
        let title = |at: Place| {
            let strip = p.strip_name(at.strip).unwrap_or_default();
            match at.slot {
                Slot::Insert(n) => format!("{strip} · FX {}", n + 1),
                _ => strip.to_string(),
            }
        };
        let mut slots = lock(&self.slots);
        let mut free: Vec<Option<Arc<Slotted>>> = slots.drain(..).map(Some).collect();
        let mut kept: Vec<Option<Arc<Slotted>>> = vec![None; wanted.len()];
        // The same plugin where it was with the sound it had; then one that moved, by its sound; then what is left
        // of the same plugin on the same strip.
        let fits: [fn(&Slotted, Place, &PluginRef) -> bool; 4] = [
            |s, at, p| *lock(&s.place) == at && *lock(&s.given) == p.state,
            |s, at, p| lock(&s.place).strip == at.strip && *lock(&s.given) == p.state,
            |s, at, _| lock(&s.place).strip == at.strip,
            |s, _, p| *lock(&s.given) == p.state,
        ];
        for fits in fits {
            for ((place, p, _), kept) in wanted.iter().zip(&mut kept).filter(|(_, k)| k.is_none()) {
                let same = |s: &Slotted| {
                    let q = lock(&s.plugin);
                    s.effect == (place.slot != Slot::Source) && (q.format, &q.file, &q.id) == (p.format, &p.file, &p.id)
                };
                let found = free.iter_mut().find(|s| s.as_ref().is_some_and(|s| same(s) && fits(s, *place, p)));
                *kept = found.and_then(Option::take);
            }
        }
        for ((place, p, params), kept) in wanted.into_iter().zip(kept) {
            let slot = match kept {
                Some(s) => {
                    *lock(&s.place) = place;
                    if s.follow(p, params).is_err() {
                        s.start(start.clone());
                    }
                    s
                }
                None => {
                    let s = Slotted::new(p, params, place, setup, &self.changed);
                    *lock(&s.title) = title(place);
                    s.start(start.clone());
                    s
                }
            };
            slots.push(slot);
        }
        if setup.offline {
            while slots.iter().any(|s| *lock(&s.phase) == Phase::Starting) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn at(&self, place: Place) -> Option<Arc<Slotted>> {
        lock(&self.slots).iter().find(|s| *lock(&s.place) == place).cloned()
    }

    /// The graph's hold on the plugin at `place`, after [`Plugins::arrange`].
    pub(crate) fn hosted(&self, place: Place) -> Option<Hosted> {
        let slot = self.at(place)?;
        let latency = LATE + slot.latency.load(Ordering::Relaxed);
        let metres = lock(&self.metres).clone();
        // Taken once here: on some systems (macOS) a lock is made the first time it is taken, and that allocates,
        // which the audio thread must not.
        drop(slot.stream.try_lock());
        Some(Hosted { slot, latency, metres, transport: Transport::default() })
    }

    /// Whether a plugin finished loading or stopped since this last asked: load the project again
    /// ([`crate::Studio::load`]) then, so the graph makes up for its delay.
    pub fn changed(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }

    /// Restarts a plugin that crashed or hangs, or stops it for good the second time. Called by every
    /// [`crate::Studio::send`]; call it now and then when idle.
    pub(crate) fn tend(&self) {
        let mut looked = lock(&self.looked);
        if looked.is_some_and(|t| t.elapsed() < LOOK) {
            return;
        }
        *looked = Some(Instant::now());
        let Some(start) = lock(&self.start).clone() else { return };
        for s in lock(&self.slots).iter() {
            match s.check() {
                Some((Action::Disable, why)) => s.stop(why.into()),
                Some((_, why)) => {
                    s.stop(why.into());
                    s.start(start.clone());
                }
                None => s.listen(start.rate),
            }
        }
    }

    pub fn phase(&self, place: Place) -> Option<Phase> {
        self.at(place).map(|s| lock(&s.phase).clone())
    }

    /// Starts a stopped plugin again with the sound it was last known to have.
    pub fn restart(&self, place: Place) {
        let start = lock(&self.start).clone();
        if let (Some(s), Some(start)) = (self.at(place), start)
            && matches!(*lock(&s.phase), Phase::Stopped(_))
        {
            lock(&s.policy).reset();
            s.start(start);
        }
    }

    fn with<R>(&self, place: Place, f: impl FnOnce(&Helper) -> R) -> Option<R> {
        let slot = self.at(place)?;
        let helper = lock(&slot.helper);
        helper.as_ref().map(f)
    }

    /// The plugin's own name for itself, once it runs.
    pub fn name(&self, place: Place) -> Option<String> {
        self.with(place, |h| h.info().name.clone())
    }

    /// The names of an instrument's outputs past the first, for [`crate::Track::outputs`].
    pub fn outputs(&self, place: Place) -> Vec<String> {
        self.with(place, |h| h.info().outputs.clone()).unwrap_or_default()
    }

    /// Its helper's process id, for a report of what is running.
    pub fn process(&self, place: Place) -> Option<u32> {
        self.with(place, Helper::id)
    }

    /// The share of real time it takes (1 is all of one core).
    pub fn load(&self, place: Place) -> f32 {
        self.with(place, Helper::load).unwrap_or(0.0)
    }

    /// Opens or closes the plugin's own window.
    pub fn show_editor(&self, place: Place, open: bool) {
        self.with(place, |h| h.set_editor(open));
    }

    /// Whether its window is up; `Editor::Missing` when it has none.
    pub fn editor(&self, place: Place) -> Editor {
        self.with(place, Helper::editor).unwrap_or(Editor::Closed)
    }

    /// Every parameter it has, as (id, name): what [`PluginRef::knobs`] picks from. Its maker's own choice of the
    /// first ones comes from [`Plugins::suggested`].
    pub fn parameters(&self, place: Place) -> Vec<(u32, String)> {
        self.with(place, |h| h.info().all.clone()).unwrap_or_default()
    }

    /// The parameters its maker puts on hardware knobs, or else its first ones: up to 16 ids.
    pub fn suggested(&self, place: Place) -> Vec<u32> {
        self.with(place, |h| h.info().params.iter().take(KNOBS).map(|p| p.id).collect()).unwrap_or_default()
    }

    /// The slot's knobs ([`PluginRef::knobs`]) as they stand, also when the plugin's window moved them.
    pub fn knobs(&self, place: Place) -> Vec<Knob> {
        let Some(slot) = self.at(place) else { return Vec::new() };
        let ids = lock(&slot.plugin).knobs.clone();
        let helper = lock(&slot.helper);
        let Some(h) = &*helper else { return Vec::new() };
        let (seq, values) = h.param_values();
        let (params, texts) = (&h.info().params, h.param_texts());
        let knob = |id: &u32| {
            let i = params.iter().position(|p| p.id == *id)?;
            let value = if seq == 0 { params[i].value as f32 } else { values[i] };
            Some(Knob { name: params[i].name.clone(), value: unit(&params[i], value), text: texts[i].clone() })
        };
        ids.iter().take(KNOBS).filter_map(knob).collect()
    }

    /// The parameter last moved in any plugin's window since this last asked: what "make automation" and "learn" of
    /// the last knob touched are about, and what a new knob may be given to.
    pub fn touched(&self) -> Option<Touched> {
        let mut seen = lock(&self.touches);
        let mut last = None;
        for s in lock(&self.slots).iter() {
            let helper = lock(&s.helper);
            let Some(h) = &*helper else { continue };
            let (count, id) = h.touched();
            if count != 0 && seen.insert(h.id(), count) != Some(count) {
                let name = h.info().all.iter().find(|p| p.0 == id).map(|p| p.1.clone()).unwrap_or_default();
                last = Some(Touched { place: *lock(&s.place), id, name });
            }
        }
        last
    }

    /// The plugin's whole sound as it is now, to keep as [`PluginRef::state`] when the project is saved. A project
    /// that still has an older one leaves the running plugin as it is. Waits for the plugin, a few seconds at worst.
    pub fn state(&self, place: Place) -> Option<Vec<u8>> {
        let slot = self.at(place)?;
        slot.fresh.store(true, Ordering::Relaxed);
        let state = {
            let helper = lock(&slot.helper);
            let h = helper.as_ref()?;
            slot.counted.store(h.touched().0, Ordering::Relaxed);
            h.save_state().ok()?
        };
        lock(&slot.plugin).state = Some(state.clone());
        Some(state)
    }

    /// Loads one of its own presets, by the reference `djsugar_plugin_host::presets` lists. False when it can't.
    pub fn load_preset(&self, place: Place, reference: &str) -> bool {
        let Some(slot) = self.at(place) else { return false };
        slot.fresh.store(false, Ordering::Relaxed);
        slot.knobs.iter().for_each(|k| k.store(f32::NAN.to_bits(), Ordering::Relaxed));
        lock(&slot.helper).as_ref().is_some_and(|h| h.load_preset(reference).is_ok())
    }
}

/// One graph's hold on a running plugin.
#[derive(Debug)]
pub struct Hosted {
    slot: Arc<Slotted>,
    /// What the graph was built for: a plugin still loading adds its own when it is there ([`Plugins::changed`]).
    latency: usize,
    metres: Metres,
    transport: Transport,
}

impl Hosted {
    /// The stream, unless the app is changing it this very moment.
    fn stream(&self) -> Option<MutexGuard<'_, Stream>> {
        match self.slot.stream.try_lock() {
            Ok(s) => Some(s),
            Err(TryLockError::Poisoned(s)) => Some(s.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    fn play(&mut self, out: (&mut [f32], &mut [f32]), extras: (&mut [Stereo], usize)) {
        let (t, frames) = (self.transport, out.0.len());
        let Some(mut s) = self.stream() else { return };
        s.play(out, extras, t, &self.slot.knobs, &self.metres);
        let passed = beats(t, frames, s.rate);
        drop(s);
        self.transport.beat += passed;
    }

    fn turn(&self, index: usize, value: f32) {
        if let Some(k) = self.slot.knobs.get(index) {
            self.slot.fresh.store(false, Ordering::Relaxed);
            k.store(value.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }
}

impl Effect for Hosted {
    fn set(&mut self, index: usize, value: f32) {
        self.turn(index, value);
    }

    fn process(&mut self, b: Block<'_>) {
        if let Some(mut s) = self.stream() {
            s.run(b, &self.slot.knobs, &self.metres);
        }
    }

    fn reset(&mut self) {
        if let Some(mut s) = self.stream() {
            s.reset();
        }
    }

    fn latency(&self) -> usize {
        self.latency
    }

    fn tail(&self) -> usize {
        self.slot.tail.load(Ordering::Relaxed).saturating_add(self.latency)
    }
}

fn seven(v: f32) -> u8 {
    (v * 127.0).round().clamp(0.0, 127.0) as u8
}

impl Instrument for Hosted {
    fn note_on(&mut self, key: u8, velocity: f32) {
        if let Some(mut s) = self.stream() {
            let on = s.on[usize::from(key & 127)];
            s.event([0x90 | on, key & 127, seven(velocity).max(1)]);
            s.keys |= 1 << (key & 127);
            s.played[usize::from(key & 127)] = [0.0; 3];
        }
    }

    fn note_off(&mut self, key: u8) {
        if let Some(mut s) = self.stream() {
            let on = std::mem::take(&mut s.on[usize::from(key & 127)]);
            s.event([0x80 | on, key & 127, 0]);
            s.keys &= !(1 << (key & 127));
        }
    }

    fn channel(&mut self, key: u8, channel: u8) {
        if let Some(mut s) = self.stream() {
            s.on[usize::from(key & 127)] = channel & 15;
        }
    }

    fn all_off(&mut self) {
        if let Some(mut s) = self.stream() {
            // Every key by itself too: not every plugin knows the message for all.
            let mut keys = std::mem::take(&mut s.keys);
            let mut heard = 1u16;
            while keys != 0 {
                let key = keys.trailing_zeros() as u8;
                let on = std::mem::take(&mut s.on[usize::from(key)]);
                heard |= 1 << on;
                s.event([0x80 | on, key, 0]);
                keys &= keys - 1;
            }
            for on in (0..16u8).filter(|c| heard >> c & 1 == 1) {
                s.event([0xB0 | on, 123, 0]);
            }
        }
    }

    /// Each note on its own, where the plugin can; the wheel and the timbre controller stand in where it can't.
    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        let Some(mut s) = self.stream() else { return };
        let key = key & 127;
        let was = std::mem::replace(&mut s.played[usize::from(key)], [bend, pressure, slide]);
        for (i, (kind, v)) in [
            (Expression::Bend, 0.5 + bend / (2.0 * BEND)),
            (Expression::Pressure, pressure),
            (Expression::Slide, slide),
        ]
        .into_iter()
        .enumerate()
        {
            if s.played[usize::from(key)][i] != was[i] {
                s.express(key, kind, v);
            }
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        if let Some(mut s) = self.stream() {
            s.express(key & 127, Expression::Pan, 0.5 + pan * 0.5);
        }
    }

    fn transport(&mut self, t: Transport) {
        self.transport = t;
    }

    fn idle(&self) -> bool {
        // While the song plays a plugin may start by itself.
        !self.transport.playing && self.stream().is_some_and(|s| s.events.is_empty() && s.quiet > s.rate as usize)
    }

    /// The keys it was told to hold: what it makes of them is its own business.
    fn voices(&self) -> usize {
        self.stream().map_or(0, |s| s.keys.count_ones() as usize)
    }

    fn latency(&self) -> usize {
        self.latency
    }

    fn set(&mut self, index: usize, value: f32) {
        self.turn(index, value);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.play((left, right), (&mut [], 0));
    }

    fn render_split(&mut self, out: &mut Stereo, extras: &mut [Stereo], at: Range<usize>) {
        self.play((&mut out.l[at.clone()], &mut out.r[at.clone()]), (extras, at.start));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectSpec;
    use crate::rt_guard::assert_no_alloc;

    #[test]
    fn a_plugin_hears_the_metre_of_the_song_where_only_part_of_it_plays() {
        let mut p = Project::new("S");
        // Played from the song's 34th beat, inside a bar of four; from the 64th on there are three.
        (p.tempo.origin, p.tempo.bar) = (34 * crate::PPQ, 32 * crate::PPQ);
        p.tempo.set_meter(30 * crate::PPQ, 3, 4);
        let plugins = Plugins::default();
        plugins.arrange(&p, &Setup::new(48_000.0));
        let metres = lock(&plugins.metres).clone();
        let at = |beat: f64| metre_at(&metres, beat).map(|m| (m.beats, m.bar));
        assert_eq!((at(35.0), at(63.0), at(68.0)), (Some((4, 32.0)), Some((4, 60.0)), Some((3, 67.0))));
    }

    #[test]
    fn a_slot_whose_plugin_cannot_run_passes_the_sound_on_in_time() {
        let mut p = Project::new("None");
        let plugin = PluginRef {
            format: PluginFormat::Clap,
            file: "none.clap".into(),
            id: "none".into(),
            state: None,
            knobs: vec![1],
        };
        let t = p.add_track("T", TrackSource::Plugin(plugin.clone()));
        p.track_mut(t).unwrap().strip.inserts.push(EffectSpec::new(EffectKind::Plugin(plugin)));
        let setup = Setup { offline: true, ..Setup::new(48_000.0) };
        setup.plugins.arrange(&p, &setup);
        let insert = Place { strip: t, slot: Slot::Insert(0) };
        assert!(matches!(setup.plugins.phase(insert), Some(Phase::Stopped(_))));
        assert!(setup.plugins.changed() && !setup.plugins.changed());
        let mut fx = setup.plugins.hosted(insert).unwrap();
        let mut inst = setup.plugins.hosted(Place { slot: Slot::Source, ..insert }).unwrap();
        assert_eq!(Effect::latency(&fx), LATE);
        assert_no_alloc(|| {
            // Blocks that do not line up with the helper's.
            for step in 0..30 {
                let (mut l, mut r) = ([0.0; 50], [0.0; 50]);
                for i in 0..50 {
                    (l[i], r[i]) = ((step * 50 + i + 1) as f32, -1.0);
                }
                let transport = Transport { bpm: 120.0, beat: 0.0, playing: true };
                fx.process(Block { left: &mut l, right: &mut r, key: None, transport });
                for (i, v) in l.iter().enumerate() {
                    assert_eq!(*v, (step * 50 + i + 1).saturating_sub(LATE) as f32);
                }
                inst.note_on(60, 1.0);
                inst.note_off(60);
                let (mut l, mut r) = ([0.5; 50], [0.5; 50]);
                inst.render(&mut l, &mut r);
                assert!(l.iter().chain(&r).all(|v| *v == 0.5), "an instrument that is not there is silent");
            }
        });
        // A key is let go on the channel it was struck on; the next is on the first again.
        inst.stream().expect("it is free").events.clear();
        inst.channel(60, 4);
        inst.note_on(60, 1.0);
        inst.note_off(60);
        inst.note_on(60, 1.0);
        inst.channel(64, 9);
        inst.note_on(64, 1.0);
        inst.all_off();
        let sent: Vec<[u8; 2]> =
            inst.stream().expect("it is free").events.iter().map(|e| [e.data[0], e.data[1]]).collect();
        let all_off = [[0x80, 60], [0x89, 64], [0xB0, 123], [0xB9, 123]];
        assert_eq!(sent[..4], [[0x94, 60], [0x84, 60], [0x90, 60], [0x99, 64]]);
        assert_eq!(sent[4..], all_off);
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "miri rounds sines a little differently each call, so the two sounds do not null exactly"
    )]
    fn a_plugins_delay_is_made_up_for_across_the_mixer() {
        use crate::{Bank, Clip, PPQ, Sample, Target, render};
        let mut bank = Bank::default();
        let mut noise = crate::dsp::Noise::default();
        bank.insert(1, Sample::mono(48_000.0, (0..9600).map(|_| noise.white()).collect()));
        let mut p = Project::new("Null");
        for flip in [false, true] {
            let t = p.add_track("T", TrackSource::Audio);
            let t = p.track_mut(t).unwrap();
            t.clips.push(Clip::audio(0, PPQ / 4, 1));
            t.strip.flip = flip;
            if flip {
                t.strip.inserts.push(EffectSpec::new(EffectKind::Plugin(PluginRef {
                    format: PluginFormat::Clap,
                    file: "none.clap".into(),
                    id: "none".into(),
                    state: None,
                    knobs: Vec::new(),
                })));
            }
        }
        let play = |p: &Project| render(p, &bank, &Setup::new(48_000.0), Target::Master, (0, PPQ / 4), 0.0).left;
        assert!(play(&p).iter().all(|v| *v == 0.0), "the same sound, one of them upside down");
        p.tracks[0].strip.mute = true;
        let alone = play(&p);
        assert!(alone[..4800].iter().any(|v| v.abs() > 0.5));
    }
}
