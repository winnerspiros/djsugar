//! Create heard live: the project built for the studio engine, which plays in the main mix beside the decks.
//! An edit rebuilds the graph on this thread and swaps it in at the same place, so the beat plays on.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};

use djsugar_controllers::mpe::{Expression, Mpe};
use djsugar_studio as studio;
use studio::Command;
use studio::mixer::Level;
use studio::param::{
    INSERT_MIX, INSERT_ON, ParamId, STRIP_FLIP, STRIP_FX, STRIP_GAIN, STRIP_MUTE, STRIP_PAN, STRIP_SEND, STRIP_SWAP,
    STRIP_TRIM, STRIP_WIDTH, Slot,
};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use super::Sound;
use super::knobs::{CHANNEL_KNOB, CHANNEL_PAN, CHANNEL_VOLUME};
use super::render::{self, Decoded, TICK, What};
use super::{Channel, Project};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::{
    thread::JoinHandle,
    time::{Duration, Instant},
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use studio::fx::PluginRef;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use studio::plugin::{Phase, Place as PluginPlace, Touched};

/// The studio's engine as the main mix's voice, telling the MIDI clock where the song is.
struct Played(studio::Engine, Arc<studio::Telemetry>, Arc<Place>);

impl djsugar_engine::Voice for Played {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.0.process_planar(left, right);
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

#[derive(Debug)]
pub struct Live {
    studio: studio::Studio,
    /// What the graph playing was built from.
    built: Option<(Project, What, Plan)>,
    /// How the next build plays: from where, with a click, after a count-in.
    plan: Plan,
    tracks: Vec<Option<u16>>,
    strips: Vec<u16>,
    decoded: Decoded,
    /// The loop's length in the engine's ticks.
    span: i64,
    /// The studio track keyboards play (above `u16::MAX`: none).
    aim: Arc<AtomicU32>,
    heard: Receiver<Heard>,
    hear: SyncSender<Heard>,
    /// Every message keyboards send, for MIDI learn.
    moved: Receiver<[u8; 3]>,
    move_to: SyncSender<[u8; 3]>,
    place: Arc<Place>,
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

/// A key pressed on a keyboard: pitch, velocity and the engine's tick then.
type Heard = (u8, u8, f64);

/// Where in the song playing starts and loops, the metronome, and the bars counted in first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plan {
    /// The song's steps looped; None for its whole length from `from`.
    pub region: Option<(u32, u32)>,
    pub from: u32,
    pub click: bool,
    /// Steps of clicks before the music, while counting in.
    pub lead: u32,
}

impl Live {
    /// A studio for `p` at `rate`, and the voice to hand the main mix.
    pub fn start(p: &Project, what: What, rate: f32) -> (Live, Box<dyn djsugar_engine::Voice>) {
        let mut decoded = Decoded::default();
        let plan = Plan::default();
        let (b, span) = build(p, what, plan, &mut decoded);
        // The audio thread waits for these, so they run beside it.
        let helper_start = Some(djsugar_engine::background::raise_helper as fn());
        let setup = studio::Setup { helper_start, ..render::setup(rate) };
        let (studio, engine) = studio::connect(&b.project, &b.bank, setup);
        studio.send(Command::Looping(true));
        let (hear, heard) = sync_channel(256);
        let (move_to, moved) = sync_channel(256);
        let aim = Arc::new(AtomicU32::new(u32::MAX));
        let (tracks, strips) = (b.tracks, b.strips);
        let place = Arc::new(Place::default());
        let played = Played(engine, studio.telemetry().clone(), place.clone());
        let live = Live {
            studio,
            built: Some((p.clone(), what, plan)),
            plan,
            tracks,
            strips,
            decoded,
            span,
            aim,
            heard,
            hear,
            moved,
            move_to,
            place,
            followed: None,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            windows: Windows::default(),
        };
        live.placed(p, what);
        (live, Box::new(played))
    }

    /// Rebuilds the graph when the project or what is played changed since; true when it did. Where only knobs
    /// were turned, the engine is told of each and plays on in the graph it has.
    pub fn sync(&mut self, p: &Project, what: What) -> bool {
        self.studio.collect();
        let plan = self.plan;
        self.turn(p, what);
        // A plugin that finished loading or stopped changes how late its strip is: the graph is made anew.
        if !self.plugins_changed() && self.built.as_ref().is_some_and(|(b, w, n)| b == p && *w == what && *n == plan) {
            return false;
        }
        let (b, span) = build(p, what, plan, &mut self.decoded);
        self.studio.load(&b.project, &b.bank);
        (self.tracks, self.strips, self.span) = (b.tracks, b.strips, span);
        self.built = Some((p.clone(), what, plan));
        self.placed(p, what);
        true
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
        self.studio.locate(0);
        self.studio.play();
    }

    /// The count-in still to go, in steps, while it runs.
    pub fn counting(&self) -> Option<f32> {
        let t = self.studio.telemetry();
        let left = f64::from(self.plan.lead) - t.tick() / (TICK * i64::from(super::STEP)) as f64;
        (t.playing() && left > 0.0).then_some(left as f32)
    }

    pub fn stop(&self) {
        self.studio.stop();
        self.studio.send(Command::Panic);
    }

    pub fn playing(&self) -> bool {
        self.studio.telemetry().playing()
    }

    /// Keyboards play `channel`'s track from now on.
    pub fn aim(&self, channel: usize) {
        let t = self.tracks.get(channel).copied().flatten().map_or(u32::MAX, u32::from);
        self.aim.store(t, Ordering::Relaxed);
    }

    /// Plays `key` on `channel`'s track at `velocity`, or lets it go at 0: to hear a sound as it is picked.
    pub fn audition(&self, channel: usize, key: u8, velocity: f32) {
        if let Some(t) = self.tracks.get(channel).copied().flatten() {
            self.studio.notes().note(t, key, velocity);
        }
    }

    /// Plays `key` on `channel` as a keyboard would: recorded too, while recording.
    pub fn tap(&self, channel: usize, key: u8, velocity: f32) {
        self.audition(channel, key, velocity);
        let _ = self.hear.try_send((key, (velocity * 127.0) as u8, self.studio.telemetry().tick()));
    }

    /// The sounds decoded so far, to add to.
    pub fn decoded(&mut self) -> &mut Decoded {
        &mut self.decoded
    }

    /// What the studio's engine tells of itself.
    pub fn telemetry(&self) -> &Arc<studio::Telemetry> {
        self.studio.telemetry()
    }

    /// What MIDI keyboards send, played at once on the aimed track and kept for [`Live::heard`]; an MPE
    /// instrument's bend, pressure and slide move each note on its own.
    pub fn sink(&self) -> djsugar_controllers::NoteSink {
        let (notes, aim, hear, moved) =
            (self.studio.notes(), self.aim.clone(), self.hear.clone(), self.move_to.clone());
        let mpe = Mutex::new(Mpe::default());
        Arc::new(move |[status, key, vel]: [u8; 3]| {
            let _ = moved.try_send([status, key, vel]);
            let Ok(track) = u16::try_from(aim.load(Ordering::Relaxed)) else { return };
            let said = mpe.lock().ok().and_then(|mut m| m.message(&[status, key, vel]));
            if let Some(Expression::Move { note, pitch, pressure, slide, .. }) = said {
                notes.expression(track, note, pitch - f32::from(note), pressure, slide);
            }
            let on = match status & 0xF0 {
                0x90 => vel > 0,
                0x80 => false,
                _ => return,
            };
            notes.note(track, key, if on { f32::from(vel) / 127.0 } else { 0.0 });
            if on {
                let _ = hear.try_send((key, vel, notes.telemetry().tick()));
            }
        })
    }

    /// Keys pressed since the last call: pitch, velocity and where in the loop (in Create's ticks) while playing.
    pub fn heard(&self) -> Vec<(u8, u8, Option<u32>)> {
        let playing = self.playing();
        let (span, lead) = (self.span.max(1) as f64, self.lead_ticks());
        let from = f64::from(self.start_step() * super::STEP);
        self.heard
            .try_iter()
            .map(|(k, v, t)| {
                (k, v, playing.then(|| ((t - lead).max(0.0).rem_euclid(span) / TICK as f64 + from) as u32))
            })
            .collect()
    }

    fn lead_ticks(&self) -> f64 {
        f64::from(self.plan.lead * super::STEP) * TICK as f64
    }

    /// The song's step the build starts at.
    fn start_step(&self) -> u32 {
        self.built.as_ref().map_or(0, |(_, w, n)| if *w == What::Song { n.region.map_or(n.from, |r| r.0) } else { 0 })
    }

    /// Messages keyboards sent since the last call.
    pub fn moved(&self) -> Vec<[u8; 3]> {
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

    /// The playhead in steps of the loop, while playing.
    pub fn step(&self) -> Option<f32> {
        let t = self.studio.telemetry();
        let at = (t.tick() - self.lead_ticks()).max(0.0).rem_euclid(self.span.max(1) as f64);
        let from = self.start_step() as f32;
        t.playing().then_some((at / (TICK * i64::from(super::STEP)) as f64) as f32 + from)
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
        // An instrument's first turned knob writes them all down: only those that differ from the sound's own moved.
        let of = |c: &Channel| c.spec().map(|s| (0..c.descs().len()).map(|i| s.value(i)).collect::<Vec<_>>());
        if x.knobs != y.knobs
            && let (Some(u), Some(v)) = (of(x), of(y))
        {
            u.iter().zip(&v).enumerate().for_each(|(i, (p, q))| put(p != q, CHANNEL_KNOB + i as u8));
        }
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
        (true, _) if what == What::Launched => stage_click(&mut b.project, p),
        (true, _) => render::click(&mut b.project, p, shift, 0, lead + steps),
        (false, 1..) => render::click(&mut b.project, p, shift, 0, lead),
        _ => {}
    }
    let span = i64::from(steps * super::STEP) * TICK;
    let start = i64::from(lead * super::STEP) * TICK;
    b.project.looped = Some((start, start + span));
    (b, span)
}

/// The metronome under the launcher's timeline: a bar of clicks, looped, as launches count in the song's metre.
fn stage_click(sp: &mut studio::Project, p: &Project) {
    let bar = p.bar_steps().max(1);
    let plain = Project { sig: p.sig, ..Project::default() };
    render::click(sp, &plain, 0, 0, bar);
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
        let anew = time(&mut |p, n| p.strips[9].inserts[0].key = (n % 2 == 0).then_some(0));
        eprintln!("a knob {knob:.3} ms, a new graph {anew:.3} ms");
        assert!(knob < anew);
    }

    #[test]
    fn a_keyboard_plays_the_aimed_channel_and_is_heard_for_recording() {
        let p = Project::default();
        let (live, mut voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        let sink = live.sink();
        sink([0x90, 60, 100]);
        assert!(live.heard().is_empty(), "nothing aimed, nothing played");
        let c = p.channels.len() - 1;
        live.aim(c);
        live.play();
        let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
        voice.render(&mut l, &mut r);
        sink([0x90, 64, 127]);
        sink([0x80, 64, 0]);
        sink([0xB0, 1, 9]);
        let heard = live.heard();
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!((heard[0].0, heard[0].1), (64, 127));
        assert!(heard[0].2.is_some(), "played while the loop runs");
        assert_eq!(live.moved().last(), Some(&[0xB0, 1, 9]), "a knob turned reaches MIDI learn");
    }
}
