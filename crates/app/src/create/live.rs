//! Create heard live: the project built for the studio engine, which plays in the main mix beside the decks.
//! An edit rebuilds the graph on this thread and swaps it in at the same place, so the beat plays on.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use djsugar_studio as studio;
use studio::Command;
use studio::mixer::Level;
use studio::param::{
    INSERT_MIX, INSERT_ON, ParamId, STRIP_FLIP, STRIP_FX, STRIP_GAIN, STRIP_MUTE, STRIP_PAN, STRIP_SEND, STRIP_SWAP,
    STRIP_TRIM, STRIP_WIDTH, Slot,
};

use super::devices::{Devices, Seat};
use super::gear::Map;
use super::keys::{Aim, Hands, Loop, Play, Rules, Stroke, Take};
use super::knobs::{CHANNEL_KNOB, CHANNEL_PAN, CHANNEL_VOLUME};
use super::pulse::Click;
use super::render::{self, Decoded, TICK, What};
use super::strike::{Held, Reaches, Strike, Turns};
use super::synths::Synths;
use super::{Channel, Note, Project, Sound};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::{
    thread::JoinHandle,
    time::{Duration, Instant},
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use studio::fx::PluginRef;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use studio::plugin::{Phase, Place as PluginPlace, Touched};

/// The studio's engine as the main mix's voice, telling the MIDI clock where the song is, with the browser's
/// player beside it.
struct Played(studio::Engine, Arc<studio::Telemetry>, Arc<Place>, super::listen::Player, f32);

impl djsugar_engine::Voice for Played {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.0.process_planar(left, right);
        // Frames to the song's next beat, for a sound to come in on.
        let beat = self.1.playing().then(|| {
            let t = self.2.at(self.1.tick());
            let to = t.beat.ceil() - t.beat;
            (to * 60.0 / t.tempo.max(1.0) * f64::from(self.4)) as usize
        });
        self.3.render(left, right, beat);
    }

    fn transport(&self) -> Option<djsugar_engine::Transport> {
        self.1.playing().then(|| self.2.at(self.1.tick()))
    }
}

/// How the engine's ticks map to the song's beats, set at each build: count-in, loop, start and tempo.
#[derive(Debug, Default)]
struct Place {
    lead: AtomicU64,
    span: AtomicU64,
    from: AtomicU64,
    wraps: AtomicBool,
    bpm: AtomicU64,
}

impl Place {
    fn set(&self, lead: f64, span: f64, from: f64, wraps: bool, bpm: f64) {
        for (a, v) in [(&self.lead, lead), (&self.span, span), (&self.from, from), (&self.bpm, bpm)] {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
        self.wraps.store(wraps, Ordering::Relaxed);
    }

    /// The song's beat at the engine's `tick`; a pattern's beats run on through its loops.
    fn at(&self, tick: f64) -> djsugar_engine::Transport {
        let get = |a: &AtomicU64| f64::from_bits(a.load(Ordering::Relaxed));
        let (mut t, span) = (tick - get(&self.lead), get(&self.span).max(1.0));
        if t >= 0.0 && self.wraps.load(Ordering::Relaxed) {
            t = t.rem_euclid(span);
        }
        let beat = t / studio::PPQ as f64 + get(&self.from);
        let tempo = get(&self.bpm);
        djsugar_engine::Transport { beat, tempo, seconds: beat * 60.0 / tempo.max(1.0) }
    }
}

/// The launcher's timeline, in steps: past any set played on it, so it never comes round to its start.
const STAGE: u32 = 1 << 20;

/// A clock followed from this far (beats) off is caught up with a jump.
const DRIFT: f64 = 0.125;

/// How much of the way to the clock's tempo each frame goes, and the change worth a rebuild.
const TEMPO_EASE: f64 = 0.2;
const TEMPO_STEP: f64 = 0.1;

/// Who holds a key: a finger by the pad it is on, a key of the computer's, or a keyboard by its port.
#[derive(Clone, Debug, PartialEq)]
pub enum By {
    Finger(u8),
    Letter,
    Port(Box<str>),
}

/// A key held on a track: how hard and how often it is struck again, if it is.
#[derive(Clone, Debug)]
struct Hold {
    track: u16,
    key: u8,
    by: By,
    roll: Option<(f32, i64)>,
}

impl Hold {
    fn on(&self, track: u16, key: u8) -> bool {
        (self.track, self.key) == (track, key)
    }
}

/// Every key held, once for each finger, once for the computer's keys and once for each of a keyboard's: a note
/// ends as the last lets go of it.
#[derive(Debug, Default)]
struct Holds(Mutex<Vec<Hold>>);

impl Holds {
    fn all(&self) -> MutexGuard<'_, Vec<Hold>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes `h`, in place of what the same key held till now on `was`, and has the engine told by `send` before
    /// another can let go of it.
    fn take(&self, h: Hold, was: Option<(u16, u8)>, send: impl FnOnce()) {
        let mut all = self.all();
        if let Some((track, key)) = was {
            Self::without(&mut all, track, key, &h.by);
        } else if !matches!(h.by, By::Port(_)) {
            all.retain(|o| o.by != h.by || !o.on(h.track, h.key));
        }
        all.push(h);
        send();
    }

    /// One hold of `by` less on `key`; the last of those left on it.
    fn without(all: &mut Vec<Hold>, track: u16, key: u8, by: &By) -> Option<Hold> {
        if let Some(i) = all.iter().position(|h| h.by == *by && h.on(track, key)) {
            all.remove(i);
        }
        all.iter().rev().find(|h| h.on(track, key)).cloned()
    }

    fn any(&self, track: u16, key: u8) -> bool {
        self.all().iter().any(|h| h.on(track, key))
    }

    /// `by` lets go of `key`: true when no one else holds it, so that it is to end. Else it goes on as they hold it.
    fn leave(&self, notes: &studio::Notes, track: u16, key: u8, by: &By) -> bool {
        let mut all = self.all();
        let Some(other) = Self::without(&mut all, track, key, by) else {
            notes.repeat(track, key, 0.0, 0);
            return true;
        };
        // Held without a roll, it rings on.
        let (vel, every) = other.roll.unwrap_or((1.0, 0));
        notes.repeat(track, key, vel, every);
        false
    }
}

/// A strike of a track's to write down on `line` once that has passed.
#[derive(Debug)]
struct Ahead {
    due: std::time::Instant,
    track: u16,
    note: Note,
    line: u32,
}

#[derive(Debug)]
pub struct Live {
    studio: studio::Studio,
    /// What the graph playing was built from.
    built: Option<(Project, What, Plan)>,
    /// How the next build plays: from where, with a click, after a count-in.
    plan: Plan,
    tracks: Vec<Option<u16>>,
    strips: Vec<u16>,
    rings: Vec<Option<i64>>,
    decoded: Decoded,
    /// The loop's length in the engine's ticks.
    span: i64,
    /// Which channels keyboards and pads play, and how.
    rules: Arc<Rules>,
    holds: Arc<Holds>,
    heard: Receiver<Stroke>,
    hear: SyncSender<Stroke>,
    take: Take,
    /// Strikes that stand for a line still to come: written down sooner, they would be played there.
    ahead: Vec<Ahead>,
    /// While playing waits for the first key: those struck since, let go again or not.
    awaited: Option<Vec<Stroke>>,
    /// Every message keyboards send and its port, for MIDI learn and the gear's own maps.
    moved: Receiver<Sent>,
    move_to: SyncSender<Sent>,
    /// Set when something came in that the screen has not taken yet.
    waiting: Arc<AtomicBool>,
    /// The engine's tick when last looked at while playing.
    tick: f64,
    listen: super::listen::Listen,
    place: Arc<Place>,
    /// The keys the screen holds down.
    held: Arc<Mutex<Held>>,
    struck: Turns,
    /// The hardware synths the song plays, once a channel is one, and what tells them of keys played live.
    synths: Option<Synths>,
    gear: Gear,
    rate: f32,
    /// How often it was played or stopped, by whoever did.
    turns: std::cell::Cell<u32>,
    /// The tempo heard from a clock followed, eased, and whether it ran at the last look.
    followed: Option<(f64, bool)>,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    windows: Windows,
}

/// What goes on in the plugins' own windows.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Debug, Default)]
struct Windows {
    /// The knob moved last.
    touched: Option<Touched>,
    /// A plugin whose sound is to be kept once the hand on it rests, and since when it does.
    resting: Option<(PluginPlace, Instant)>,
    asked: Option<Asked>,
    /// Plugins that would not give theirs.
    mute: Vec<PluginPlace>,
}

/// A plugin asked for its sound, and whether that is an edit of its own.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Debug)]
struct Asked {
    at: PluginPlace,
    edit: bool,
    job: JoinHandle<Option<Vec<u8>>>,
}

/// How long a hand rests on a plugin's window before what it did counts as one edit.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const REST: Duration = Duration::from_millis(600);

/// The project with a plugin's sound as it is now, and whether undo should go back to the one before.
#[derive(Debug)]
pub struct Moved {
    pub project: Project,
    pub edit: bool,
}

/// The channels that play hardware synths: each one's port and MIDI channel, and the synths' handle.
type Gear = Arc<Mutex<Option<(Synths, HashMap<u16, (Arc<str>, u8)>)>>>;

/// Plays `s`, or lets go of it at 0, on the engine and out of its port, if it is a hardware synth's; `may` as its
/// arpeggio may hold it on.
fn sound(notes: &studio::Notes, gear: &Gear, s: &Strike, velocity: f32, may: bool) {
    if velocity > 0.0 || may {
        notes.note(s.track, s.key, velocity);
    } else {
        notes.let_go(s.track, s.key);
    }
    if velocity > 0.0 && s.bend != 0.0 {
        notes.expression(s.track, s.key, s.bend, 0.0, 0.0);
    }
    out(gear, s, (velocity * 127.0).ceil() as u8, may);
}

fn out(gear: &Gear, a: &Strike, vel: u8, held: bool) {
    if let Ok(g) = gear.lock()
        && let Some((synths, to)) = &*g
        && to.contains_key(&a.channel)
    {
        synths.key(a.channel, a.key, vel, held);
    }
}

/// Sends controller, wheel or pressure `m` to the hardware synth on `channel`, if it is one; its port and MIDI channel.
fn controls(gear: &Gear, channel: u16, m: [u8; 3]) -> Option<(Arc<str>, u8)> {
    let (port, ch) = gear.lock().ok()?.as_ref()?.1.get(&channel).cloned()?;
    straight(gear, &port, ch, m);
    Some((port, ch))
}

fn straight(gear: &Gear, port: &Arc<str>, ch: u8, [status, a, b]: [u8; 3]) {
    if let Ok(g) = gear.lock()
        && let Some((synths, _)) = &*g
    {
        synths.now(port, [status & 0xf0 | ch, a, b]);
    }
}

/// A message a keyboard sent, and its port.
pub type Sent = (Box<str>, [u8; 3]);

/// What was played on keyboards, as [`Live::heard`] gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heard {
    /// A key going down on a channel, whether the music plays, and whether the same key sounded one before it too.
    Down { channel: usize, key: u8, vel: u8, playing: bool, along: bool },
    /// A key let go.
    Up { channel: usize, key: u8 },
    /// A note let go of, placed in the music as it plays.
    Note(usize, Note),
    /// A strike of a roll as it fell, and the tick of the line it stands for.
    Rolled(usize, Note, u32),
}

/// One port's hands, and where each key it holds sounds.
struct Player {
    port: Box<str>,
    /// Its device, as the seats name it.
    key: String,
    hands: Hands,
    /// The notes held: the part they are of, the key down and where each sounds.
    sounding: Vec<(u8, u8, Aim)>,
    /// The pedals, wheels and pressure held on hardware synths.
    leaning: Vec<Leaning>,
    /// What its other controls do, by its name.
    map: Option<Map>,
}

/// A pedal, wheel or pressure held on a hardware synth: on which channel of the keyboard, which of them, and the synth
/// it was sent to, wherever its channel of the rack goes meanwhile.
struct Leaning {
    from: u8,
    which: [u8; 2],
    port: Arc<str>,
    channel: u8,
    /// A pedal most of the way up, which may rest a little short of it.
    up: bool,
}

/// Where in the song playing starts and loops, the metronome, and the bars counted in first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plan {
    /// The song's steps looped; None for its whole length from `from`.
    pub region: Option<(u32, u32)>,
    pub from: u32,
    pub click: bool,
    /// How the metronome sounds, playing along or counting in.
    pub sound: Click,
    /// Steps of clicks before the music, while counting in.
    pub lead: u32,
    /// The ticks of an open pattern played round, when that is not all of it.
    pub part: Option<(u32, u32)>,
}

impl Live {
    /// A studio for `p` at `rate`, and the voice to hand the main mix.
    #[cfg(test)]
    pub fn start(p: &Project, what: What, rate: f32) -> (Live, Box<dyn djsugar_engine::Voice>) {
        Live::start_with(p, what, rate, Decoded::live())
    }

    /// A studio for `p` at `rate` with the sounds in `decoded` made ready before, and the voice to hand the main mix.
    pub fn start_with(
        p: &Project,
        what: What,
        rate: f32,
        mut decoded: Decoded,
    ) -> (Live, Box<dyn djsugar_engine::Voice>) {
        let plan = Plan::default();
        let (b, span) = build(p, what, plan, &mut decoded);
        // The audio thread waits for these, so they run beside it.
        let helper_start = Some(djsugar_engine::background::raise_helper as fn());
        let setup = studio::Setup { helper_start, ..render::setup(rate) };
        let (studio, engine) = studio::connect(&b.project, &b.bank, setup);
        studio.send(Command::Looping(true));
        let (hear, heard) = sync_channel(256);
        let (move_to, moved) = sync_channel(256);
        let (tracks, strips) = (b.tracks.clone(), b.strips.clone());
        let place = Arc::new(Place::default());
        let (listen, player) = super::listen::connect(rate);
        let played = Played(engine, studio.telemetry().clone(), place.clone(), player, rate);
        let mut live = Live {
            studio,
            built: Some((p.clone(), what, plan)),
            plan,
            tracks,
            strips,
            rings: b.rings.clone(),
            decoded,
            span,
            rules: Arc::default(),
            holds: Arc::default(),
            heard,
            hear,
            take: Take::default(),
            ahead: Vec::new(),
            awaited: None,
            moved,
            move_to,
            waiting: Arc::default(),
            tick: 0.0,
            listen,
            place,
            held: Arc::default(),
            struck: Turns::default(),
            synths: None,
            gear: Gear::default(),
            rate,
            turns: std::cell::Cell::new(0),
            followed: None,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            windows: Windows::default(),
        };
        live.placed(p, what);
        live.rules.reach(p, &live.tracks);
        live.score(p, &b);
        (live, Box::new(played))
    }

    /// Rebuilds the graph when the project or what is played changed since; true when it did. Where only knobs
    /// were turned, the engine is told of each and plays on in the graph it has.
    pub fn sync(&mut self, p: &Project, what: What) -> bool {
        self.studio.collect();
        let plan = self.plan;
        // Who plays what and which gear turns it change nothing of the sound.
        if let Some((b, ..)) = self.built.as_mut().filter(|(b, ..)| b.zones != p.zones || b.ties != p.ties) {
            b.zones.clone_from(&p.zones);
            b.ties.clone_from(&p.ties);
        }
        self.turn(p, what);
        // A plugin that finished loading or stopped changes how late its strip is: the graph is made anew.
        // So is it once a long sound is ready that the last one played without.
        let ready = self.decoded.collect();
        if !ready
            && !self.plugins_changed()
            && self.built.as_ref().is_some_and(|(b, w, n)| b == p && *w == what && *n == plan)
        {
            return false;
        }
        let (b, span) = build(p, what, plan, &mut self.decoded);
        self.studio.load(&b.project, &b.bank);
        self.score(p, &b);
        (self.tracks, self.strips, self.rings, self.span) = (b.tracks, b.strips, b.rings, span);
        self.built = Some((p.clone(), what, plan));
        self.rules.reach(p, &self.tracks);
        self.placed(p, what);
        true
    }

    /// Hands the hardware synths what they play in build `b`; their thread starts with the first of them.
    fn score(&mut self, p: &Project, b: &render::Built) {
        let to: HashMap<u16, (Arc<str>, u8)> = p
            .channels
            .iter()
            .enumerate()
            .filter_map(|(c, ch)| match &ch.sound {
                Sound::Midi(m) if !m.port.is_empty() => Some((c as u16, (m.port.as_str().into(), m.channel & 0xf))),
                _ => None,
            })
            .collect();
        if to.is_empty() && self.synths.is_none() {
            return;
        }
        let synths = self.synths.get_or_insert_with(|| Synths::start(self.studio.telemetry().clone()));
        synths.load(super::synths::score(p, b, b.project.looped.map_or(0, |l| l.0), self.rate));
        if let Ok(mut g) = self.gear.lock() {
            *g = Some((synths.clone(), to));
        }
    }

    /// Sends the knobs turned since the graph was built, when nothing else changed; then it is as built from `p`.
    fn turn(&mut self, p: &Project, what: What) {
        let Some((built, was, plan)) = &mut self.built else { return };
        if *was != what || *plan != self.plan {
            return;
        }
        let ids = turned(built, p);
        if ids.is_empty() {
            return;
        }
        let mut now = built.clone();
        copy_knobs(&mut now, p);
        if now != *p {
            return;
        }
        let set = |id: ParamId| {
            // A hardware synth is told itself.
            if id.slot == Slot::Source
                && id.index >= CHANNEL_KNOB
                && let Some(Sound::Midi(m)) = p.channels.get(usize::from(id.strip)).map(|c| &c.sound)
            {
                let cc = id.index - CHANNEL_KNOB;
                let v = m.controls.iter().find(|c| c.0 == cc)?.1?;
                if let Ok(g) = self.gear.lock()
                    && let Some((synths, to)) = &*g
                    && let Some((port, ch)) = to.get(&id.strip)
                {
                    synths.knob(port, [0xb0 | ch, cc, v.round() as u8]);
                }
                return Some(());
            }
            let (id, v) = render::engine_knob(p, &self.tracks, &self.strips, id, p.learned(id)?)?;
            self.studio.set_param(id, v).then_some(())
        };
        // One the engine has no live knob for, or no room to hear of now, leaves the graph to be made anew.
        if ids.into_iter().all(|id| set(id).is_some()) {
            *built = now;
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn plugins_changed(&self) -> bool {
        self.studio.plugins().changed()
    }

    /// Follows the plugins' own windows, once a frame: what a hand did there comes back as an edit when it rests, so
    /// undo takes it back. A plugin new in the project gives its first sound, for the first undo to go back to.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn plugin_windows(&mut self, p: &Project) -> Option<Moved> {
        let plugins = &self.studio.setup().plugins;
        let w = &mut self.windows;
        if let Some(t) = plugins.touched() {
            w.resting = Some((t.place, Instant::now()));
            w.touched = Some(t);
        }
        if let Some(Asked { at, edit, job }) = w.asked.take_if(|a| a.job.is_finished()) {
            let Some(state) = job.join().ok().flatten() else {
                w.mute.push(at);
                return None;
            };
            let mut project = p.clone();
            let mut states = places(p).into_iter().map(|q| (q == at).then(|| state.clone()));
            put_states(&mut project, &mut states);
            return (project != *p).then_some(Moved { project, edit });
        }
        if w.asked.is_some() {
            return None;
        }
        let (at, edit) = match w.resting.take_if(|r| r.1.elapsed() >= REST) {
            Some((at, _)) => (at, true),
            None => {
                let new = |at: &PluginPlace| {
                    !w.mute.contains(at) && state_of(p, *at).is_none() && plugins.phase(*at) == Some(Phase::Running)
                };
                (places(p).into_iter().find(new)?, false)
            }
        };
        let plugins = plugins.clone();
        w.asked = Some(Asked { at, edit, job: std::thread::spawn(move || plugins.state(at)) });
        None
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub fn plugin_windows(&mut self, _: &Project) -> Option<Moved> {
        None
    }

    /// The knob moved last in a plugin's own window: for LEARN, AUTOMATE and giving it to a slot's knob.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn plugin_touched(&self) -> Option<&Touched> {
        self.windows.touched.as_ref()
    }

    /// Puts every plugin's sound as it is now into `p`, a copy of the project playing, before it is saved or written
    /// out. The plugins are asked side by side: about as long as the slowest takes.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn keep_plugins(&self, p: &mut Project) {
        let places = places(p);
        let plugins = self.studio.plugins();
        let states: Vec<_> = std::thread::scope(|threads| {
            let asked: Vec<_> = places.iter().map(|&at| threads.spawn(move || plugins.state(at))).collect();
            asked.into_iter().map(|t| t.join().ok().flatten()).collect()
        });
        put_states(p, &mut states.into_iter());
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub fn keep_plugins(&self, _: &mut Project) {}

    #[cfg(any(target_os = "android", target_os = "ios"))]
    fn plugins_changed(&self) -> bool {
        false
    }

    /// Tells the voice how this build's ticks map to the song's beats.
    fn placed(&self, p: &Project, what: What) {
        let from = f64::from(self.start_step()) / 4.0;
        let bpm = f64::from(p.bpm_at(self.start_step() as f32));
        self.place.set(self.lead_ticks(), self.span as f64, from, what == What::Song, bpm);
    }

    /// Follows a MIDI clock: its Start or Continue plays from where it is, Stop stops, its beat is kept and its
    /// tempo eased towards. The tempo the project should take, when it moved enough to rebuild for.
    pub fn follow(&mut self, clock: Option<djsugar_engine::clock_in::Reading>, bpm: f64) -> Option<f64> {
        let Some(r) = clock else {
            self.followed = None;
            return None;
        };
        let (eased, ran) = self.followed.unwrap_or((bpm, false));
        let eased = eased + (r.at.tempo - eased) * TEMPO_EASE;
        self.followed = Some((eased, r.running));
        let from = f64::from(self.start_step()) / 4.0;
        let song = self.built.as_ref().is_some_and(|b| b.1 == What::Song);
        let span = self.span.max(1) as f64;
        let lead = self.lead_ticks();
        let tick = |beat: f64| {
            let t = (beat - from) * studio::PPQ as f64;
            lead + if song { t } else { t.rem_euclid(span) }
        };
        match (ran, r.running) {
            (false, true) => {
                self.studio.locate(tick(r.at.beat).max(0.0) as i64);
                self.counted();
                self.studio.play();
            }
            (true, false) => self.stop(),
            (true, true) => {
                let here = self.place.at(self.studio.telemetry().tick()).beat;
                if song && (here - r.at.beat).abs() > DRIFT {
                    self.studio.locate(tick(r.at.beat).max(0.0) as i64);
                }
            }
            (false, false) => {}
        }
        let want = (eased / TEMPO_STEP).round() * TEMPO_STEP;
        ((want - bpm).abs() >= TEMPO_STEP).then_some(want)
    }

    /// How the next build plays; the click can change while playing, the rest takes hold at the next play.
    pub fn plan(&mut self, plan: Plan) {
        self.plan = plan;
    }

    pub fn planned(&self) -> Plan {
        self.plan
    }

    /// Plays from the plan's start, after its count-in.
    pub fn play(&self) {
        self.studio.telemetry().meters.reset_loudness();
        let start = self.built.as_ref().and_then(|b| part(&b.0, b.1, b.2)).map_or(0, |p| i64::from(p.0) * TICK);
        self.studio.locate(start);
        self.counted();
        self.studio.play();
    }

    /// Plays from `tick` of what is played, at once if it plays already.
    pub fn play_at(&self, tick: u32) {
        if !self.playing() {
            self.studio.telemetry().meters.reset_loudness();
        }
        self.studio.locate(i64::from(tick) * TICK);
        self.counted();
        self.studio.play();
    }

    /// A number that is another once it is played or stopped again.
    pub fn turns(&self) -> u32 {
        self.turns.get()
    }

    fn counted(&self) {
        self.turns.set(self.turns.get() + 1);
    }

    /// The count-in still to go, in steps, while it runs.
    pub fn counting(&self) -> Option<f32> {
        let t = self.studio.telemetry();
        let left = f64::from(self.plan.lead) - t.tick() / (TICK * i64::from(super::STEP)) as f64;
        (t.playing() && left > 0.0).then_some(left as f32)
    }

    pub fn stop(&self) {
        // A clock that stops after it says nothing new.
        if self.playing() {
            self.counted();
        }
        self.studio.stop();
    }

    /// Plays on from where it was stopped, as if it had not been.
    pub fn resume(&self) {
        self.counted();
        self.studio.play();
    }

    /// Moves to the song's `step`, playing or not, inside what the last build plays; past its count-in.
    pub fn seek(&self, step: f32) {
        let steps = f64::from((step - self.start_step() as f32).max(0.0));
        let to = steps * f64::from(super::STEP) * TICK as f64;
        self.studio.locate((self.lead_ticks() + to.min((self.span - 1).max(0) as f64)) as i64);
    }

    /// Has the keys struck from now on kept, for the first of them to start the music with; false forgets them.
    pub fn await_key(&mut self, on: bool) {
        self.awaited = on.then(Vec::new);
    }

    /// Whether a key it waited for was struck.
    pub fn key_came(&self) -> bool {
        self.awaited.as_ref().is_some_and(|a| a.iter().any(|s| s.vel > 0))
    }

    /// The music starts with the keys waited for: each is put at its start. Gives those let go of again already.
    pub fn play_awaited(&mut self) -> Vec<(usize, Note)> {
        let (at, here) = (self.lead_ticks(), self.around());
        self.play();
        let came = self.awaited.take().unwrap_or_default();
        let step = f64::from(super::STEP) * TICK as f64;
        let put = |s: Stroke| Stroke { tick: if s.vel > 0 { at } else { at + step }, ..s };
        came.into_iter().filter_map(|s| self.take.stroke(put(s), here)).collect()
    }

    /// Every note let go of, whatever holds it.
    pub fn panic(&self) {
        self.holds.all().clear();
        *self.set_off() = Held::default();
        self.studio.send(Command::Panic);
        if let Some(s) = &self.synths {
            s.panic();
        }
        let synths: Vec<u16> =
            self.gear.lock().ok().and_then(|g| Some(g.as_ref()?.1.keys().copied().collect())).unwrap_or_default();
        // Pedal up, wheel in the middle, and every note off.
        for ch in synths {
            for m in [[0xb0, 64, 0], [0xe0, 0, 64], [0xb0, 123, 0]] {
                controls(&self.gear, ch, m);
            }
        }
    }

    pub fn playing(&self) -> bool {
        self.studio.telemetry().playing()
    }

    /// Keyboards play `channel` from now on, pads the rack's channels.
    pub fn aim(&self, channel: usize) {
        if let Some((p, ..)) = &self.built {
            self.rules.aim(p, channel, &self.tracks);
        }
    }

    /// Has the devices set up in `d` and in the project's zones play as they say.
    pub fn seat(&self, d: &Devices, maps: &[Map]) {
        if let Some((p, ..)) = &self.built {
            self.rules.seat(super::devices::seats(p, &self.tracks, d, maps));
        }
    }

    /// How keyboards play, for the screen to set.
    pub fn rules(&self) -> &Arc<Rules> {
        &self.rules
    }

    /// Keeps what our strips `strips` put out from now on, each on its own; none ends it.
    pub fn capture(&self, strips: &[usize]) -> Vec<Arc<studio::capture::Capture>> {
        let ids = strips.iter().filter_map(|&i| self.strips.get(i));
        let made: Vec<_> = ids.map(|&id| Arc::new(studio::capture::Capture::new(id))).collect();
        self.studio.capture(made.clone());
        made
    }

    /// Our strip the engine knows as `id`.
    pub fn strip_of(&self, id: u16) -> Option<usize> {
        self.strips.iter().position(|&s| s == id)
    }

    /// Plays `sound` through our strip `strip` and its effects; none ends it.
    pub fn play_in(&self, sound: Option<(usize, Box<dyn studio::engine::Input>)>) {
        self.studio.play_in(sound.and_then(|(i, x)| Some((*self.strips.get(i)?, x))));
    }

    /// The browser's player.
    pub fn listen(&self) -> &super::listen::Listen {
        &self.listen
    }

    /// Plays `key` on `channel`, and all layered under it, at `velocity`, or lets it go at 0: to hear a sound as it
    /// is picked.
    pub fn audition(&self, channel: usize, key: u8, velocity: f32) {
        let Some((p, ..)) = &self.built else { return };
        let mut held = self.set_off();
        let Some(track) = self.tracks.get(channel).copied().flatten() else { return };
        let (on, notes) = ((track, key), self.studio.notes());
        // Let go of here, it goes on for whoever holds it.
        if velocity <= 0.0 && self.holds.any(track, key) {
            return;
        }
        held.up(on, |s| sound(&notes, &self.gear, s, 0.0, false));
        if velocity > 0.0 {
            let strikes = self.strikes(p, channel, key, velocity);
            held.down(on, strikes, |s| sound(&notes, &self.gear, s, s.velocity, false));
        }
    }

    /// `key` on `channel`, struck next, held until [`Live::let_go`] of the track given.
    pub fn hold(&self, channel: usize, key: u8, by: By) -> Option<u16> {
        let track = self.tracks.get(channel).copied().flatten()?;
        self.holds.take(Hold { track, key, by, roll: None }, None, || ());
        Some(track)
    }

    /// `by` lets go of `key` on a track, whatever has become of the channel it was struck on. It goes on where another
    /// holds it too.
    pub fn let_go(&self, track: u16, key: u8, by: &By) {
        let (notes, mut held) = (self.studio.notes(), self.set_off());
        if self.holds.leave(&notes, track, key, by) {
            held.up((track, key), |s| sound(&notes, &self.gear, s, 0.0, false));
        }
    }

    #[cfg(test)]
    pub fn holders(&self) -> Vec<By> {
        self.holds.all().iter().map(|h| h.by.clone()).collect()
    }

    /// Whether keys of keyboards are down.
    pub fn gear_holds(&self) -> bool {
        self.holds.all().iter().any(|h| matches!(h.by, By::Port(_)))
    }

    /// Lets go of what keyboards on the ports `gone` picks hold: they are not there to do it.
    pub fn unplugged(&self, gone: impl Fn(&str) -> bool) {
        let all = self.holds.all().clone();
        for h in all.iter().filter(|h| matches!(&h.by, By::Port(p) if gone(p))) {
            self.let_go(h.track, h.key, &h.by);
        }
    }

    /// What the keys held set off. Taken before [`Holds`] wherever both are, so that no one lets go of a key between
    /// another's taking it and its sound.
    fn set_off(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn strikes(&self, p: &Project, channel: usize, key: u8, velocity: f32) -> Vec<Strike> {
        Reaches::of(p, channel, &self.tracks).strikes(key, velocity, self.struck.next())
    }

    /// Plays `key` on `channel` as a keyboard would: recorded too, while recording, as a step long.
    pub fn tap(&self, channel: usize, key: u8, velocity: f32) {
        self.audition(channel, key, velocity);
        // Nothing lifts a tap: an arpeggio takes one step of it.
        let runs = |p: &Project| p.channels.get(channel).is_some_and(|c| c.play.arp != studio::figure::Arp::Off);
        if self.built.as_ref().is_some_and(|(p, ..)| runs(p)) {
            self.audition(channel, key, 0.0);
        }
        let Ok(channel) = u16::try_from(channel) else { return };
        let (tick, vel) = (self.studio.telemetry().tick(), (velocity * 127.0).clamp(1.0, 127.0) as u8);
        for (vel, tick) in [(vel, tick), (0, tick + (studio::PPQ / 4) as f64)] {
            let _ = self.hear.try_send(Stroke { channel, key, vel, tick, along: false });
        }
    }

    /// Whether long sounds are still read or stretched for it.
    pub fn loading(&self) -> bool {
        self.decoded.busy()
    }

    /// Strikes `key` on `channel` for `by` again and again, `every` of the engine's ticks, until sent again at
    /// velocity 0.
    /// The track is given, to be let go of whatever becomes of the channel.
    pub fn roll(&self, channel: usize, key: u8, velocity: f32, every: i64, by: By) -> Option<u16> {
        let track = self.tracks.get(channel).copied().flatten()?;
        self.roll_on(track, key, velocity, every, by);
        Some(track)
    }

    /// [`Live::roll`] on a track it gave.
    pub fn roll_on(&self, track: u16, key: u8, velocity: f32, every: i64, by: By) {
        if velocity <= 0.0 {
            return self.let_go(track, key, &by);
        }
        self.holds.take(Hold { track, key, by, roll: Some((velocity, every)) }, None, || {
            self.studio.notes().repeat(track, key, velocity, every);
        });
    }

    /// How long a step of `channel` sounds, in the engine's ticks, where that is as long as its sample.
    pub fn ring(&self, channel: usize) -> Option<i64> {
        self.rings.get(channel).copied().flatten()
    }

    /// A key of `channel` struck now, or let go at 0, told as a keyboard's is; it is heard by [`Live::audition`].
    pub fn stroke(&self, channel: usize, key: u8, vel: u8) {
        let Ok(channel) = u16::try_from(channel) else { return };
        let _ = self.hear.try_send(Stroke { channel, key, vel, tick: self.studio.telemetry().tick(), along: false });
        self.waiting.store(true, Ordering::Relaxed);
    }

    /// The sounds decoded so far, to add to.
    pub fn decoded(&mut self) -> &mut Decoded {
        &mut self.decoded
    }

    /// What the studio's engine tells of itself.
    pub fn telemetry(&self) -> &Arc<studio::Telemetry> {
        self.studio.telemetry()
    }

    /// What MIDI keyboards send, played at once on the channel aimed at and kept for [`Live::heard`]: the pedal
    /// holds, and wheels and pressure move the notes held, each alone on an MPE instrument.
    /// What `maps` or MIDI learn give another job plays nothing.
    pub fn sink(&self, maps: Arc<Vec<Map>>) -> djsugar_controllers::NoteSink {
        let (notes, rules, hear) = (self.studio.notes(), self.rules.clone(), self.hear.clone());
        let (moved, waiting, gear) = (self.move_to.clone(), self.waiting.clone(), self.gear.clone());
        let players: Mutex<Vec<Player>> = Mutex::default();
        // What keyboards held till now is not let go of here.
        self.unplugged(|_| true);
        let (holds, held) = (self.holds.clone(), self.held.clone());
        Arc::new(move |port: &str, m: [u8; 3]| {
            let _ = moved.try_send((port.into(), m));
            waiting.store(true, Ordering::Relaxed);
            let Ok(mut players) = players.lock() else { return };
            let n = players.iter().position(|p| *p.port == *port).unwrap_or_else(|| {
                players.push(Player {
                    port: port.into(),
                    key: super::devices::port_key(port),
                    hands: Hands::default(),
                    sounding: Vec::new(),
                    leaning: Vec::new(),
                    map: super::gear::find(maps.iter(), port).cloned(),
                });
                players.len() - 1
            });
            let Player { key: device, hands, sounding, leaning, map, .. } = &mut players[n];
            let seats = rules.seats();
            let seat = seats.iter().find(|s| s.is(device));
            let map = match seat.and_then(|s| s.map.as_ref()) {
                Some(picked) => picked.as_deref(),
                None => map.as_ref(),
            };
            let (c, down) = (m[0] & 0xf, m[0] & 0xf0 == 0x90 && m[2] > 0);
            let by = By::Port(port.into());
            let lift = |a: Aim| {
                let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
                if holds.leave(&notes, a.track, a.key, &by) {
                    held.up((a.track, a.key), |s| sound(&notes, &gear, s, 0.0, true));
                }
                drop(held);
                let tick = notes.telemetry().tick();
                let _ = hear.try_send(Stroke { channel: a.channel, key: a.key, vel: 0, tick, along: false });
            };
            // Read another way from now on, it starts anew: what it holds is let go of, as its own keys coming up
            // would no longer say which notes they meant.
            let apart = seat.is_some_and(Seat::parts);
            if hands.apart() != apart {
                sounding.drain(..).for_each(|(_, _, a)| lift(a));
                hands.read_apart(apart);
            }
            // Pads are held apart from keys, and every channel from the others where each is a player.
            let part = if apart { c } else { u8::from(c == 9) };
            // A key tied while it was down is still let go of.
            let off = m[0] & 0xf0 == 0x80 || m[0] & 0xf0 == 0x90 && m[2] == 0;
            let ends = off && sounding.iter().any(|s| (s.0, s.1) == (part, m[1] & 0x7f));
            // One whose knobs work nothing here plays with all of them, as a keyboard's own.
            let works = seat.is_none_or(|s| s.knobs);
            if works && !ends && (rules.is_quiet(device, m) || map.is_some_and(|x| x.message(m).is_some())) {
                return;
            }
            // What is on a channel not listened to does nothing, but what is held from before is let go of.
            let ends = matches!(m[0] & 0xf0, 0x80 | 0x90) && !down;
            let shut = seat.and_then(|s| s.only).is_some_and(|only| only != c);
            let lets_go = match m[0] & 0xf0 {
                0xb0 => m[2] == 0 || m[1] == 64 && m[2] < 64,
                0xd0 => m[1] == 0,
                0xe0 => m[1..] == [0, 64],
                _ => ends,
            };
            if shut && !lets_go {
                return;
            }
            // A hardware synth is sent the wheels, pedals and pressure as they are.
            if matches!(m[0] & 0xf0, 0xb0 | 0xd0 | 0xe0) {
                let open = |key| rules.of(m[0], key);
                let to = if shut {
                    Vec::new()
                } else {
                    seat.map_or_else(|| open(0).into_iter().collect(), |s| s.all(c, open))
                };
                let told: Vec<(Arc<str>, u8)> = to.iter().filter_map(|a| controls(&gear, a.channel, m)).collect();
                let (which, up) = match m[0] & 0xf0 {
                    0xb0 => ([0xb0, m[1]], m[2] == 0),
                    0xd0 => ([0xd0, 0], m[1] == 0),
                    k => ([k, 0], m[1..] == [0, 64]),
                };
                // On a channel not listened to, only what is held from there is meant.
                let same = |l: &Leaning| l.which == which && (!(apart || shut) || l.from == c);
                let half = which == [0xb0, 64] && m[2] < 64;
                if !up {
                    // What is held on it moves with the hand; a pedal pressed anew is another's, and it is up there.
                    leaning.retain_mut(|l| {
                        if !same(l) || told.iter().any(|(p, ch)| *p == l.port && *ch == l.channel) {
                            l.up = if same(l) { half } else { l.up };
                            return true;
                        }
                        let anew = l.up && !half;
                        straight(&gear, &l.port, l.channel, if anew { [m[0], m[1], 0] } else { m });
                        l.up = half;
                        !anew
                    });
                }
                if up {
                    // Let go of, it is let go of on every synth it was held on, whatever is open by then.
                    leaning.retain(|l| {
                        if same(l) && !told.iter().any(|(p, ch)| *p == l.port && *ch == l.channel) {
                            straight(&gear, &l.port, l.channel, m);
                        }
                        !same(l)
                    });
                } else if m[0] & 0xf0 != 0xb0 || matches!(m[1], 1 | 2 | 64..=69) {
                    for (port, channel) in told {
                        if !leaning.iter().any(|l| same(l) && l.port == port && l.channel == channel) {
                            leaning.push(Leaning { from: c, which, port, channel, up: half });
                        }
                    }
                }
            }
            hands.message(m, |p| match p {
                Play::On { key, vel } => {
                    let aims = match seat {
                        Some(s) => s.aims(c, key, |key| rules.of(m[0], key)),
                        None => rules.of(m[0], key).into_iter().collect(),
                    };
                    let touch = seat.and_then(|s| s.curve).unwrap_or_else(|| rules.curve.load(Ordering::Relaxed));
                    let vel = super::keys::curve(touch, vel);
                    let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
                    for (n, a) in aims.into_iter().enumerate() {
                        sounding.push((part, key, a));
                        let vel = f32::from(vel) / 127.0;
                        let roll = rules.rolled(a.channel).map(|every| (vel, every));
                        holds.take(Hold { track: a.track, key: a.key, by: by.clone(), roll }, None, || ());
                        // A repeated key is told of by the engine, strike by strike.
                        if let Some((vel, every)) = roll {
                            notes.repeat(a.track, a.key, vel, every);
                            continue;
                        }
                        let on = (a.track, a.key);
                        held.up(on, |s| sound(&notes, &gear, s, 0.0, false));
                        held.down(on, rules.strikes(a, vel), |s| sound(&notes, &gear, s, s.velocity, true));
                        let tick = notes.telemetry().tick();
                        let vel = (vel * 127.0).round() as u8;
                        let _ = hear.try_send(Stroke { channel: a.channel, key: a.key, vel, tick, along: n > 0 });
                    }
                }
                Play::Off { key } => {
                    sounding.retain(|&(p, k, a)| {
                        let up = (p, k) == (part, key);
                        if up {
                            lift(a);
                        }
                        !up
                    });
                }
                Play::Move { key, bend, pressure, slide } => {
                    let held = held.lock().unwrap_or_else(PoisonError::into_inner);
                    for &(_, _, a) in sounding.iter().filter(|s| (s.0, s.1) == (part, key)) {
                        for s in held.sounding((a.track, a.key)) {
                            notes.expression(s.track, s.key, bend + s.bend, pressure, slide);
                        }
                    }
                }
            });
        })
    }

    /// What tells the screen that something came in.
    pub fn waker(&self) -> Arc<AtomicBool> {
        self.waiting.clone()
    }

    /// Whether keyboards sent something the screen has not taken yet.
    pub fn waiting(&self) -> bool {
        self.waiting.load(Ordering::Relaxed)
    }

    /// `what` is open now: strikes still to be written into something else are not written into it.
    pub fn opened(&mut self, what: What) {
        if self.built.as_ref().is_none_or(|b| b.1 != what) {
            self.ahead.clear();
        }
    }

    /// What was played since the last call: keys as they go down, and each note once it is let go, held as long
    /// as its key was. Stopping lets go of them all.
    pub fn heard(&mut self) -> Vec<Heard> {
        self.waiting.store(false, Ordering::Relaxed);
        let playing = self.playing();
        let here = self.around();
        let mut out = Vec::new();
        if playing {
            self.tick = self.studio.telemetry().tick();
        } else {
            let left = self.take.finish(self.tick, here);
            out.extend(left.into_iter().map(|(c, n)| Heard::Note(c, n)));
        }
        // A key is struck to what is heard, which the engine played a moment before.
        let bpm = self.built.as_ref().map_or(120.0, |b| f64::from(b.0.bpm));
        let moment = std::time::Instant::now();
        for a in self.ahead.extract_if(.., |a| !playing || a.due <= moment) {
            // Its channel may have moved since, or be gone.
            let channel = self.tracks.iter().position(|t| *t == Some(a.track));
            out.extend(channel.map(|c| Heard::Rolled(c, a.note, a.line)));
        }
        let late = djsugar_engine::output_delay() * bpm / 60.0 * studio::PPQ as f64;
        for r in self.studio.struck() {
            let Some(channel) = self.tracks.iter().position(|t| *t == Some(r.track)) else { continue };
            let vel = (r.velocity * 127.0).clamp(1.0, 127.0) as u8;
            // Said to be playing either way: a roll while stopped is no row of steps.
            out.push(Heard::Down { channel, key: r.key, vel, playing: true, along: false });
            // The engine puts each on its line, so nothing is taken off for how late it is heard.
            let half = r.every as f64 * 0.5;
            // Apart from the keys held, one of which may be the same.
            let placed = |tick: f64| {
                let (mut take, on) =
                    (Take::default(), Stroke { channel: channel as u16, key: r.key, vel, tick, along: false });
                take.stroke(on, here);
                take.stroke(Stroke { vel: 0, tick: tick + half, ..on }, here)
            };
            // Those before the music are not of it: the start has a strike of its own.
            let counted = r.tick.max(r.line) < here.lead;
            if playing
                && !counted
                && let Some((c, n)) = placed(r.tick)
            {
                // Its line may lie before the music starts.
                let line = placed(r.line).map_or(n.at, |l| l.1.at);
                // Round the loop's end, a line ahead is behind.
                let to = if r.tick - r.line > r.every as f64 { r.line + here.span - r.tick } else { r.line - r.tick };
                if to > 0.0 {
                    let secs = (to + late) / studio::PPQ as f64 * 60.0 / bpm.max(1.0) + 0.02;
                    let due = moment + std::time::Duration::from_secs_f64(secs);
                    self.ahead.push(Ahead { due, track: r.track, note: n, line });
                } else {
                    out.push(Heard::Rolled(c, n, line));
                }
            }
        }
        for mut s in self.heard.try_iter() {
            s.tick -= late;
            if s.vel > 0 {
                let channel = usize::from(s.channel);
                out.push(Heard::Down { channel, key: s.key, vel: s.vel, playing, along: s.along });
            } else {
                out.push(Heard::Up { channel: usize::from(s.channel), key: s.key });
            }
            if let Some(came) = self.awaited.as_mut().filter(|_| !playing) {
                came.push(s);
            }
            if playing && let Some((c, n)) = self.take.stroke(s, here) {
                out.push(Heard::Note(c, n));
            }
        }
        out
    }

    /// What the music goes round in, for placing what is played along to it.
    fn around(&self) -> Loop {
        Loop {
            lead: self.lead_ticks(),
            span: self.span.max(1) as f64,
            tick: TICK as f64,
            from: self.start_step() * super::STEP,
        }
    }

    fn lead_ticks(&self) -> f64 {
        f64::from(self.plan.lead * super::STEP) * TICK as f64
    }

    /// The song's step the build starts at.
    fn start_step(&self) -> u32 {
        self.built.as_ref().map_or(0, |(_, w, n)| if *w == What::Song { n.region.map_or(n.from, |r| r.0) } else { 0 })
    }

    /// Messages keyboards sent since the last call.
    pub fn moved(&self) -> Vec<Sent> {
        self.moved.try_iter().collect()
    }

    /// Each strip's peaks since the last look and its RMS now, in the order of our strips.
    pub fn levels(&self, out: &mut Vec<Level>) {
        let m = &self.studio.telemetry().meters;
        out.clear();
        out.extend(self.strips.iter().map(|&id| m.take(id)));
    }

    /// What slot `slot` of our strip `strip` turns the sound down by now, in dB (0 or less).
    pub fn reduction(&self, strip: usize, slot: usize) -> f32 {
        self.strips.get(strip).map_or(0.0, |&id| self.studio.telemetry().meters.reduction(id, slot))
    }

    /// Milliseconds our strip `strip` is held back by its own effects, and how late what it hears comes.
    pub fn delay(&self, strip: usize) -> (f32, f32) {
        let ms = |frames: u32| frames as f32 * 1000.0 / self.rate;
        let (held, late) = self.strips.get(strip).map_or((0, 0), |&id| self.studio.telemetry().meters.delay(id));
        (ms(held), ms(late))
    }

    /// The note slot `slot` of our strip `strip` hears, in MIDI keys with cents as the fraction; 0 for none.
    pub fn pitch(&self, strip: usize, slot: usize) -> f32 {
        self.strips.get(strip).map_or(0.0, |&id| self.studio.telemetry().meters.pitch(id, slot))
    }

    /// The outside plugins running, and where one is by our numbers: a strip's slot, or a channel's instrument.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn plugin(&self, n: usize, slot: Option<u8>) -> Option<(&studio::plugin::Plugins, studio::plugin::Place)> {
        let (strip, slot) = match slot {
            Some(k) => (*self.strips.get(n)?, Slot::Insert(k)),
            None => (self.tracks.get(n).copied().flatten()?, Slot::Source),
        };
        Some((self.studio.plugins(), studio::plugin::Place { strip, slot }))
    }

    /// Picks the strip [`Live::scope`] hears.
    pub fn watch(&self, strip: usize) {
        if let Some(&id) = self.strips.get(strip) {
            self.studio.telemetry().meters.watch(id);
        }
    }

    /// The watched strip's newest samples, and how many have been played in all.
    pub fn scope(&self, left: &mut [f32], right: &mut [f32]) -> u64 {
        self.studio.telemetry().meters.scope(left, right)
    }

    /// The master's loudness since playing started.
    pub fn loudness(&self) -> studio::loudness::Live {
        self.studio.telemetry().meters.loudness()
    }

    pub fn rate(&self) -> f32 {
        self.studio.setup().sample_rate
    }

    /// The master's newest samples, whichever strip is watched, and how many have been played in all.
    pub fn master_scope(&self, left: &mut [f32], right: &mut [f32]) -> u64 {
        self.studio.telemetry().meters.master_scope(left, right)
    }

    /// Strip `strip`'s share of one core, with the instruments that play straight into it.
    pub fn strip_load(&self, strip: usize) -> f32 {
        self.strips.get(strip).map_or(0.0, |&id| self.studio.telemetry().strip_load(id))
    }

    /// Channel `channel`'s share of one core.
    pub fn channel_load(&self, channel: usize) -> f32 {
        self.tracks.get(channel).copied().flatten().map_or(0.0, |id| self.studio.telemetry().strip_load(id))
    }

    /// The playhead in steps of the loop, while playing.
    pub fn step(&self) -> Option<f32> {
        self.playing().then(|| self.rests())
    }

    /// Where the playhead is, playing or not.
    pub fn rests(&self) -> f32 {
        let t = self.studio.telemetry();
        let at = (t.tick() - self.lead_ticks()).max(0.0).rem_euclid(self.span.max(1) as f64);
        let from = self.start_step() as f32;
        (at / (TICK * i64::from(super::STEP)) as f64) as f32 + from
    }
}

/// The knobs that stand elsewhere in `b` than in `a`, of the strips, slots, sends and channels both have.
fn turned(a: &Project, b: &Project) -> Vec<ParamId> {
    let mut out = Vec::new();
    for (n, (x, y)) in a.strips.iter().zip(&b.strips).enumerate() {
        let mut put = |moved: bool, slot, index| {
            if moved {
                out.push(ParamId::new(n as u16, slot, index));
            }
        };
        put(x.volume != y.volume, Slot::Strip, STRIP_GAIN);
        put(x.pan != y.pan, Slot::Strip, STRIP_PAN);
        put(x.trim != y.trim, Slot::Strip, STRIP_TRIM);
        put(x.width != y.width, Slot::Strip, STRIP_WIDTH);
        put(x.mute != y.mute, Slot::Strip, STRIP_MUTE);
        put(x.flip != y.flip, Slot::Strip, STRIP_FLIP);
        put(x.swap != y.swap, Slot::Strip, STRIP_SWAP);
        put(x.fx_off != y.fx_off, Slot::Strip, STRIP_FX);
        for (k, (u, v)) in x.sends.iter().zip(&y.sends).enumerate() {
            put(u.level != v.level, Slot::Strip, STRIP_SEND + k as u8);
        }
        for (k, (u, v)) in x.inserts.iter().zip(&y.inserts).enumerate() {
            let slot = Slot::Insert(k as u8);
            put(u.mix != v.mix, slot, INSERT_MIX);
            put(u.off != v.off, slot, INSERT_ON);
            for (i, (p, q)) in u.knobs.iter().zip(&v.knobs).enumerate() {
                put(p != q, slot, i as u8);
            }
        }
    }
    for (n, (x, y)) in a.channels.iter().zip(&b.channels).enumerate() {
        let mut put = |moved: bool, index| {
            if moved {
                out.push(ParamId::new(n as u16, Slot::Source, index));
            }
        };
        put(x.volume != y.volume, CHANNEL_VOLUME);
        put(x.pan != y.pan, CHANNEL_PAN);
        if let (Sound::Midi(u), Sound::Midi(v)) = (&x.sound, &y.sound)
            && u.same_knobs(v)
        {
            u.controls.iter().zip(&v.controls).for_each(|(p, q)| put(p.1 != q.1, CHANNEL_KNOB + p.0));
        }
        // An instrument's first turned knob writes them all down: only those that differ from the sound's own moved.
        let of = |c: &Channel| c.spec().map(|s| (0..c.descs().len()).map(|i| s.value(i)).collect::<Vec<_>>());
        if x.knobs != y.knobs
            && let (Some(u), Some(v)) = (of(x), of(y))
        {
            u.iter().zip(&v).enumerate().for_each(|(i, (p, q))| put(p != q, CHANNEL_KNOB + i as u8));
        }
        let moved = x.shape.iter().zip(&y.shape).zip(0..).filter(|((p, q), _)| p != q);
        out.extend(moved.map(|(_, i)| ParamId::new(n as u16, Slot::Shape, i)));
    }
    out
}

/// Puts every knob [`turned`] looks at in `to` where it stands in `from`.
fn copy_knobs(to: &mut Project, from: &Project) {
    for (x, y) in to.strips.iter_mut().zip(&from.strips) {
        (x.volume, x.pan, x.trim, x.width) = (y.volume, y.pan, y.trim, y.width);
        (x.mute, x.flip, x.swap, x.fx_off) = (y.mute, y.flip, y.swap, y.fx_off);
        x.sends.iter_mut().zip(&y.sends).for_each(|(u, v)| u.level = v.level);
        for (u, v) in x.inserts.iter_mut().zip(&y.inserts) {
            (u.knobs, u.mix, u.off) = (v.knobs, v.mix, v.off);
        }
    }
    for (x, y) in to.channels.iter_mut().zip(&from.channels) {
        (x.volume, x.pan) = (y.volume, y.pan);
        x.knobs.clone_from(&y.knobs);
        if let (Sound::Midi(u), Sound::Midi(v)) = (&mut x.sound, &y.sound)
            && u.same_knobs(v)
        {
            u.controls.clone_from(&v.controls);
        }
        // A shape put around an instrument or taken off it makes it anew.
        if x.shape.is_empty() == y.shape.is_empty() {
            x.shape.clone_from(&y.shape);
        }
    }
}

/// Where the plugins of `p` run: slots strip by strip, then channels.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn places(p: &Project) -> Vec<PluginPlace> {
    let (tracks, strips) = p.engine_ids();
    let slots = p.strips.iter().zip(&strips).flat_map(|(s, &strip)| {
        let used = s.inserts.iter().enumerate().filter(|(_, i)| i.plugin.is_some());
        used.map(move |(k, _)| PluginPlace { strip, slot: studio::Slot::Insert(k as u8) })
    });
    let played = p.channels.iter().zip(&tracks).filter(|(c, _)| matches!(c.sound, Sound::Plugin(_)));
    slots.chain(played.map(|(_, &strip)| PluginPlace { strip, slot: studio::Slot::Source })).collect()
}

/// The sound `p` keeps for the plugin at `at`.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn state_of(p: &Project, at: PluginPlace) -> Option<&Vec<u8>> {
    let (tracks, strips) = p.engine_ids();
    let plugin = match at.slot {
        studio::Slot::Insert(k) => {
            let s = strips.iter().position(|&s| s == at.strip)?;
            p.plugins.get(usize::from(p.strips[s].inserts.get(usize::from(k))?.plugin?))?
        }
        _ => match &p.channels[tracks.iter().position(|&t| t == at.strip)?].sound {
            Sound::Plugin(plugin) => plugin,
            _ => return None,
        },
    };
    plugin.state.as_ref()
}

/// Gives the plugins of `p` their `states`, slots strip by strip and then channels; one without keeps what it has.
/// The project's list is made anew, so sounds no slot has any more are not saved.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn put_states(p: &mut Project, states: &mut dyn Iterator<Item = Option<Vec<u8>>>) {
    let was = std::mem::take(&mut p.plugins);
    for s in 0..p.strips.len() {
        for k in 0..p.strips[s].inserts.len() {
            let Some(n) = p.strips[s].inserts[k].plugin else { continue };
            let state = states.next().flatten();
            let plugin = was.get(usize::from(n)).cloned();
            let kept = plugin.map(|was| p.add_plugin(PluginRef { state: state.or(was.state), ..was }));
            p.strips[s].inserts[k].plugin = kept;
        }
    }
    for c in &mut p.channels {
        if let Sound::Plugin(plugin) = &mut c.sound {
            plugin.state = states.next().flatten().or(plugin.state.take());
        }
    }
}

/// The engine's project for `what` played by `plan`: the music from its start moved to after the count-in and
/// looped over its length there. Also that length in the engine's ticks.
fn build(p: &Project, what: What, plan: Plan, decoded: &mut Decoded) -> (render::Built, i64) {
    let (from, to) = match what {
        What::Song => plan.region.unwrap_or((plan.from.min(p.song_steps().saturating_sub(1)), p.song_steps())),
        What::Pattern(i) => (0, p.patterns[i.min(p.patterns.len() - 1)].ticks() / super::STEP),
        What::Launched => (0, STAGE),
    };
    let lead = plan.lead;
    // Clips cut where playing starts, then moved so that start falls after the count-in.
    let clips: Vec<_> = render::clips(p, what)
        .into_iter()
        .filter(|c| c.end_ticks() > from * super::STEP && c.at < to)
        .map(|c| match (from * super::STEP).checked_sub(c.at_ticks()).and_then(|by| c.halves(by)) {
            Some((_, rest)) => rest,
            None => c,
        })
        .map(|c| super::Clip { at: c.at - from + lead, ..c })
        .collect();
    // Only the song starts anywhere but its beginning.
    let shift = i64::from(lead) - i64::from(from);
    let mut b = render::to_studio(p, &clips, if what == What::Song { shift } else { 0 }, decoded);
    let steps = to.saturating_sub(from).max(1);
    match (plan.click, lead) {
        (true, _) if what == What::Launched => stage_click(&mut b.project, p, &plan.sound),
        (true, _) => render::click(&mut b.project, p, shift, 0, lead + steps, &plan.sound),
        (false, 1..) => render::click(&mut b.project, p, shift, 0, lead, &plan.sound),
        _ => {}
    }
    let span = i64::from(steps * super::STEP) * TICK;
    let start = i64::from(lead * super::STEP) * TICK;
    b.project.looped = Some(match part(p, what, plan) {
        Some((a, z)) => (i64::from(a) * TICK, i64::from(z) * TICK),
        None => (start, start + span),
    });
    (b, span)
}

/// The ticks of its pattern `plan` plays round: none while counting in, which leads to the pattern's start.
fn part(p: &Project, what: What, plan: Plan) -> Option<(u32, u32)> {
    let What::Pattern(i) = what else { return None };
    let len = p.patterns.get(i)?.ticks();
    plan.part.filter(|_| plan.lead == 0).map(|(a, b)| (a, b.min(len))).filter(|(a, b)| a < b)
}

/// The metronome under the launcher's timeline: a bar of clicks, looped, as launches count in the song's metre.
fn stage_click(sp: &mut studio::Project, p: &Project, how: &Click) {
    let bar = p.bar_steps().max(1);
    let plain = Project { sig: p.sig, ..Project::default() };
    render::click(sp, &plain, 0, 0, bar, how);
    if let Some(c) = sp.tracks.last_mut().and_then(|t| t.clips.last_mut()) {
        c.len = i64::from(STAGE * super::STEP) * TICK;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(beat: f64, tempo: f64, running: bool) -> Option<djsugar_engine::clock_in::Reading> {
        let at = djsugar_engine::midi_clock::Snapshot { heard_at: 0.0, beat, tempo, seconds: 0.0, song: false };
        Some(djsugar_engine::clock_in::Reading { at, running })
    }

    #[test]
    fn the_clock_out_hears_the_song_beat_and_a_clock_in_is_followed() {
        let p = Project::default();
        let bpm = f64::from(p.bpm);
        let (mut live, mut voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        let (mut l, mut r) = (vec![0.0f32; 4800], vec![0.0f32; 4800]);
        voice.render(&mut l, &mut r);
        assert_eq!(voice.transport(), None, "stopped, the decks lead the clock");
        let mut want = None;
        for _ in 0..40 {
            want = live.follow(clock(0.0, 100.0, true), bpm).or(want);
        }
        assert_eq!(want, Some(100.0), "eased to the clock's tempo");
        voice.render(&mut l, &mut r);
        assert!(live.playing(), "the clock's Start plays the studio");
        voice.render(&mut l, &mut r);
        let t = voice.transport().expect("playing, the song leads the clock");
        assert!(t.beat > 0.0 && t.tempo == bpm, "{t:?}");
        live.follow(clock(0.5, 100.0, false), bpm);
        voice.render(&mut l, &mut r);
        assert!(!live.playing(), "its Stop stops it");
    }

    #[test]
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn a_saved_project_holds_the_plugins_sounds_as_they_are() {
        use studio::fx::PluginFormat;
        let plugin = |id: &str, state: Option<u8>| PluginRef {
            format: PluginFormat::Clap,
            file: "x.clap".into(),
            id: id.into(),
            state: state.map(|s| vec![s]),
            knobs: vec![1],
        };
        let mut p = Project::default();
        let gone = p.add_plugin(plugin("gone", None));
        let shared = p.add_plugin(plugin("shared", Some(1)));
        assert_ne!(gone, shared);
        p.strips[0].inserts[2].plugin = Some(shared);
        p.strips[1].inserts[0].plugin = Some(shared);
        p.channels[0].sound = Sound::Plugin(plugin("synth", Some(3)));
        let mut asked = [Some(vec![7]), None, Some(vec![9])].into_iter();
        put_states(&mut p, &mut asked);
        let slot = |s: usize, k: usize| &p.plugins[usize::from(p.strips[s].inserts[k].plugin.unwrap())];
        assert_eq!(*slot(0, 2), plugin("shared", Some(7)), "one of the two was turned");
        assert_eq!(*slot(1, 0), plugin("shared", Some(1)), "one that does not answer keeps what it had");
        assert_eq!(p.channels[0].sound, Sound::Plugin(plugin("synth", Some(9))));
        assert_eq!(p.plugins.len(), 2, "a plugin no slot has is not saved");
        let all = places(&p);
        assert_eq!(all.len(), 3);
        let states: Vec<_> = all.iter().map(|&at| state_of(&p, at).cloned()).collect();
        assert_eq!(states, [Some(vec![7]), Some(vec![1]), Some(vec![9])], "in the order they are given");
    }

    #[test]
    fn the_beat_plays_live_and_an_edit_keeps_it_playing() {
        let p = Project::default();
        let (mut live, mut voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        live.play();
        let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
        let mut peak = 0.0f32;
        for _ in 0..20 {
            voice.render(&mut l, &mut r);
            peak = l.iter().fold(peak, |m, s| m.max(s.abs()));
        }
        assert!(live.playing() && peak > 0.01, "the kick is heard live: {peak}");
        let before = live.step().unwrap();
        let mut q = p.clone();
        q.bpm = 130.0;
        assert!(live.sync(&q, What::Pattern(0)) && !live.sync(&q, What::Pattern(0)));
        voice.render(&mut l, &mut r);
        assert!(live.step().unwrap() >= before, "the playhead goes on from where it was");
        live.stop();
        voice.render(&mut l, &mut r);
        assert!(!live.playing());
    }

    #[test]
    fn a_knob_turned_is_heard_in_the_graph_that_plays_and_a_new_effect_makes_another() {
        let mut p = Project::default();
        p.strips[1].inserts[0] = super::super::Insert::new(4);
        p.strips[1].sends = vec![super::super::SendTo { to: 3, level: 0.5, pre: false }];
        let (mut live, mut voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        live.play();
        let (mut l, mut r) = (vec![0.0f32; 48_000], vec![0.0f32; 48_000]);
        let mut loud = |v: &mut Box<dyn djsugar_engine::Voice>| {
            // The first of it still glides to the new levels.
            v.render(&mut l, &mut r);
            v.render(&mut l, &mut r);
            l.iter().fold(0.0f32, |m, s| m.max(s.abs()))
        };
        let before = loud(&mut voice);
        let mut q = p.clone();
        (q.strips[0].volume, q.strips[1].inserts[0].knobs[3], q.strips[1].sends[0].level) = (0.1, 0.9, 0.2);
        (q.strips[1].inserts[0].off, q.strips[2].width, q.channels[0].volume) = (true, 0.3, 0.7);
        q.channels[4].turn(1, 2.0);
        assert!(!live.sync(&q, What::Pattern(0)), "no graph was made for knobs");
        assert!(!live.sync(&q, What::Pattern(0)) && live.built.as_ref().is_some_and(|b| b.0 == q));
        let after = loud(&mut voice);
        assert!(after < before * 0.3 && after > 0.0, "the master came down: {before} to {after}");
        q.strips[1].inserts[1] = super::super::Insert::new(1);
        q.strips[1].volume = 0.5;
        assert!(live.sync(&q, What::Pattern(0)), "another effect is another graph");
    }

    #[test]
    fn a_held_key_is_let_go_of_whichever_way_its_keyboard_is_read_by_then() {
        use super::super::devices::To;
        let mut p = Project::default();
        p.add_zone("Keys", false);
        let (mut live, _voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        live.aim(4);
        let sink = live.sink(Arc::default());
        for to in [To::Each, To::Open] {
            live.seat(&Devices::default(), &[]);
            sink("Keys", [0x92, 60, 100]);
            p.zones[0].to = to;
            live.sync(&p, What::Pattern(0));
            live.seat(&Devices::default(), &[]);
            sink("Keys", [0x82, 60, 0]);
            sink("Keys", [0xb2, 64, 0]);
            let strokes: Vec<_> = live.heard.try_iter().map(|s| (s.channel, s.vel > 0)).collect();
            assert!(matches!(strokes[..], [(a, true), (b, false)] if a == b), "{to:?}: {strokes:?}");
        }
    }

    #[test]
    fn a_hardware_synths_knob_and_wheels_reach_it_without_another_graph() {
        let mut p = Project::default();
        p.set_sound(4, Sound::Midi(super::super::MidiOut { channel: 2, ..super::super::MidiOut::on("Synth") }));
        let (mut live, _voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        // In place of its thread, a list of what it is sent.
        let (tap, sent) = Synths::tapped();
        if let Some((s, _)) = live.gear.lock().unwrap().as_mut() {
            *s = tap;
        }
        let mut q = p.clone();
        q.set_learned(ParamId::new(4, Slot::Source, CHANNEL_KNOB + 74), 1.0);
        assert!(!live.sync(&q, What::Pattern(0)) && !live.sync(&q, What::Pattern(0)), "told, not built anew");
        live.aim(4);
        let sink = live.sink(Arc::default());
        for m in [[0xe0, 0, 80], [0xb0, 64, 127], [0x90, 60, 100], [0xd0, 9, 0]] {
            sink("Keys", m);
        }
        let to = |b| ("Synth".to_owned(), b);
        let mut want = [[0xb2, 74, 127], [0xe2, 0, 80], [0xb2, 64, 127], [0x90, 60, 100], [0xd2, 9, 0]].map(to);
        // The key goes by way of the channel's chord and arpeggio.
        want[3].0 = "channel 4".into();
        assert_eq!(sent(), want);
        live.aim(0);
        sink("Keys", [0xe0, 0, 90]);
        assert_eq!(sent(), [to([0xe2, 0, 90])], "the wheel is held on the synth, and moves it until it is let go of");
        sink("Keys", [0xb0, 1, 9]);
        assert!(sent().is_empty(), "another goes to the open channel, one of the studio's own");
        // The pedal and wheel come up with another channel open: the synth is let go of all the same.
        for m in [[0xb0, 64, 9], [0xb0, 64, 2], [0xe0, 0, 64], [0xe0, 0, 64], [0x80, 60, 0]] {
            sink("Keys", m);
        }
        let got: Vec<_> = sent().into_iter().map(|x| x.1).collect();
        assert_eq!(got[..3], [[0xb2, 64, 9], [0xb2, 64, 2], [0xe2, 0, 64]]);
        assert_eq!((got.len(), got[3]), (4, [0x80, 60, 0]), "{got:?}");
        // Pressed again for the open channel, it is all the way up on the synth it rested on.
        for v in [127, 90, 0] {
            sink("Keys", [0xb0, 64, v]);
        }
        assert_eq!(sent(), [to([0xb2, 64, 0])]);
        live.panic();
        assert_eq!(sent().len(), 3);
        // Two synths, a MIDI channel each: a pedal up on one leaves the other's down, though the rack is reordered.
        let mut p = q.clone();
        p.set_sound(1, Sound::Midi(super::super::MidiOut { channel: 9, ..super::super::MidiOut::on("Other") }));
        p.add_zone("Keys", false);
        p.zones[0].to = super::super::devices::To::Each;
        live.sync(&p, What::Pattern(0));
        let (tap, sent) = Synths::tapped();
        if let Some((s, _)) = live.gear.lock().unwrap().as_mut() {
            *s = tap;
        }
        live.seat(&Devices::default(), &[]);
        for m in [[0xb1, 64, 127], [0xb4, 64, 127], [0xb1, 64, 0]] {
            sink("Keys", m);
        }
        let to = |p: &str, b| (p.to_owned(), b);
        let want = [to("Other", [0xb9, 64, 127]), to("Synth", [0xb2, 64, 127]), to("Other", [0xb9, 64, 0])];
        assert_eq!(sent(), want);
        if let Some((_, to)) = live.gear.lock().unwrap().as_mut() {
            to.remove(&4);
        }
        sink("Keys", [0xb4, 64, 0]);
        assert_eq!(sent(), [to("Synth", [0xb2, 64, 0])]);
    }

    /// What a turned knob costs the screen's thread, against making the graph anew.
    #[test]
    #[ignore = "a measurement"]
    fn turning_a_knob_bench() {
        let mut p = super::super::template(1);
        for n in 0..24 {
            let i = p.add_strip(&format!("Bus {n}"));
            for k in 0..6 {
                p.strips[i].inserts[k] = super::super::Insert::new([4, 6, 14, 5, 3, 16][k]);
            }
        }
        let (mut live, mut voice) = Live::start(&p, What::Song, 48_000.0);
        let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
        let mut time = |edit: &mut dyn FnMut(&mut Project, usize)| {
            let mut spent = std::time::Duration::ZERO;
            for n in 0..50 {
                edit(&mut p, n);
                let t = std::time::Instant::now();
                live.sync(&p, What::Song);
                spent += t.elapsed();
                voice.render(&mut l, &mut r);
            }
            spent.as_secs_f64() * 1e3 / 50.0
        };
        let knob = time(&mut |p, n| p.strips[9].inserts[0].knobs[0] = n as f32 / 50.0);
        let anew =
            time(&mut |p, n| p.strips[9].inserts[0].key = (n % 2 == 0).then_some(crate::create::Ear::Channel(0)));
        eprintln!("a knob {knob:.3} ms, a new graph {anew:.3} ms");
        assert!(knob < anew);
    }

    #[test]
    fn a_keyboard_plays_the_aimed_channel_and_is_heard_for_recording() {
        let p = Project::default();
        let (mut live, mut voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        let sink = live.sink(Arc::default());
        sink("Keys", [0x90, 60, 100]);
        assert!(live.heard().is_empty(), "nothing aimed, nothing played");
        let c = p.channels.len() - 1;
        live.aim(c);
        live.play();
        let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
        voice.render(&mut l, &mut r);
        sink("Keys", [0x90, 64, 127]);
        // Another channel opened while the key is down: it is let go where it sounds.
        live.aim(0);
        voice.render(&mut l, &mut r);
        sink("Keys", [0x80, 64, 0]);
        sink("Keys", [0xB0, 1, 9]);
        assert!(live.waiting());
        let heard = live.heard();
        assert_eq!(heard[0], Heard::Down { channel: c, key: 64, vel: 127, playing: true, along: false });
        assert_eq!(heard[1], Heard::Up { channel: c, key: 64 });
        let Heard::Note(to, n) = heard[2] else { panic!("{heard:?}") };
        assert_eq!((to, n.pitch, n.vel, heard.len()), (c, 64, 127, 3));
        assert!(!live.waiting());
        assert_eq!(live.moved().last(), Some(&("Keys".into(), [0xB0, 1, 9])), "a knob turned reaches MIDI learn");
        // A key learned as it is pressed plays no more, but is let go of.
        sink("Keys", [0x90, 50, 90]);
        live.rules().quiet(vec![(super::super::devices::port_key("Keys"), [0x90, 50])]);
        sink("Keys", [0x80, 50, 0]);
        sink("Keys", [0x90, 50, 90]);
        let heard = live.heard();
        assert_eq!(heard.len(), 3, "down, up and its note, not down again: {heard:?}");
        // A pad plays its channel of the rack, on the key its steps play.
        sink("Pads", [0x99, 38, 90]);
        assert_eq!(live.heard()[0], Heard::Down { channel: 2, key: 42, vel: 90, playing: true, along: false });
        // A pad held on the screen and the controller both rolls until the last lets go, whichever that is.
        live.rules().roll(2, 240);
        let mut strikes = |live: &mut Live| {
            (0..24).for_each(|_| voice.render(&mut l, &mut r));
            live.heard().iter().filter(|h| matches!(h, Heard::Down { .. })).count()
        };
        for screen_first in [true, false] {
            let track = live.roll(2, 42, 0.8, 240, By::Finger(0)).unwrap();
            sink("Pads", [0x99, 38, 90]);
            assert!(strikes(&mut live) > 1);
            let ends: [&dyn Fn(); 2] =
                [&|| live.roll_on(track, 42, 0.0, 0, By::Finger(0)), &|| sink("Pads", [0x89, 38, 0])];
            ends[usize::from(!screen_first)]();
            assert!(strikes(&mut live) > 1, "the other still holds it");
            let ends: [&dyn Fn(); 2] =
                [&|| live.roll_on(track, 42, 0.0, 0, By::Finger(0)), &|| sink("Pads", [0x89, 38, 0])];
            ends[usize::from(screen_first)]();
            strikes(&mut live);
            assert_eq!(strikes(&mut live), 0);
        }
        // One held on a keyboard is written whole, though it is rolled on the screen meanwhile.
        live.rules().roll(2, 0);
        live.play();
        sink("Pads", [0x99, 38, 90]);
        live.roll(2, 42, 0.8, 240, By::Finger(0));
        assert!(strikes(&mut live) > 1);
        live.roll(2, 42, 0.0, 0, By::Finger(0));
        assert_eq!(live.holders(), [By::Port("Pads".into())]);
        sink("Pads", [0x89, 38, 0]);
        let held = live.heard().into_iter().find_map(|h| if let Heard::Note(2, n) = h { Some(n) } else { None });
        assert!(held.is_some_and(|n| n.vel == 90 && n.len > 4), "{held:?}");
        live.rules().roll(2, 240);
        // Pulled out while a pad on it rolls, it is let go of; one left in goes on.
        sink("Pads", [0x99, 38, 90]);
        assert!(strikes(&mut live) > 1 && live.gear_holds());
        live.unplugged(|p| p == "Keys");
        assert!(strikes(&mut live) > 1);
        live.unplugged(|p| p == "Pads");
        strikes(&mut live);
        assert!(strikes(&mut live) == 0 && !live.gear_holds());
    }

    #[test]
    fn two_keyboards_play_two_channels_at_once_each_as_it_is_set_up() {
        use super::super::devices::To;
        let mut p = Project::default();
        let (lead, bass) = (p.channels[3].id, p.channels[4].id);
        for (port, to) in [("Upper", lead), ("Lower", bass)] {
            p.add_zone(port, false);
            p.zones.last_mut().unwrap().to = To::Channel(to);
        }
        p.add_zone("Lower", true);
        (p.zones[2].to, p.zones[2].shift) = (To::Open, 12);
        let mut d = Devices::default();
        d.set("Upper", |x| (x.only, x.curve) = (Some(1), Some(3)));
        let (mut live, _voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        live.aim(0);
        live.seat(&d, &[]);
        let sink = live.sink(Arc::default());
        for (port, m) in [("Upper", [0x91, 60, 20]), ("Lower", [0x90, 60, 90]), ("Upper", [0x90, 61, 90])] {
            sink(port, m);
        }
        let got: Vec<_> = live
            .heard()
            .iter()
            .map(|h| match h {
                Heard::Down { channel, key, vel, along, .. } => (*channel, *key, *vel, *along),
                Heard::Up { .. } | Heard::Note(..) | Heard::Rolled(..) => panic!("{h:?}"),
            })
            .collect();
        let want = [(3, 60, 100, false), (4, 60, 90, false), (0, 72, 90, true)];
        // Set to play one key's channel elsewhere: no graph is made for that, and it is so at once.
        let mut q = p.clone();
        q.zones[0].to = To::Open;
        assert!(!live.sync(&q, What::Pattern(0)));
        // Its pads are a map's buttons, until its knobs are told to work nothing.
        d.set("Upper", |x| (x.only, x.template) = (None, super::super::devices::Template::Named("MIDImix".into())));
        // Told to listen elsewhere with the pedal down, it is let go of all the same.
        for (only, m) in
            [(None, [0xb0, 64, 127]), (None, [0x90, 50, 90]), (Some(5), [0x80, 50, 0]), (Some(5), [0xb0, 64, 0])]
        {
            d.set("Upper", |x| (x.only, x.template) = (only, super::super::devices::Template::None));
            live.seat(&d, &[]);
            sink("Upper", m);
        }
        let strokes: Vec<_> = live.heard.try_iter().map(|s| (s.key, s.vel > 0)).collect();
        assert_eq!(strokes, [(50, true), (50, false)]);
        d.set("Upper", |x| (x.only, x.template) = (None, super::super::devices::Template::Named("MIDImix".into())));
        for (knobs, plays) in [(true, false), (false, true)] {
            d.set("Upper", |x| x.knobs = knobs);
            live.seat(&d, super::super::gear::built_in());
            sink("Upper", [0x90, 1, 90]);
            let heard = live.heard();
            let to = heard.iter().any(|h| matches!(h, Heard::Down { channel: 0, key: 1, .. }));
            assert_eq!(to, plays, "{heard:?}");
        }
        assert_eq!(got, want, "a fixed touch, a layer an octave up, and a channel not listened to left out");
    }
}
