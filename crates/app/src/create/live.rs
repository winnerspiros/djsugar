//! Create heard live: the project built for the studio engine, which plays in the main mix beside the decks.
//! An edit rebuilds the graph on this thread and swaps it in at the same place, so the beat plays on.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};

use djsugar_studio as studio;
use studio::Command;

use super::gear::Map;
use super::keys::{Aim, Hands, Loop, Play, Rules, Stroke, Take};
use super::render::{self, Decoded, TICK, What};
use super::synths::Synths;
use super::{Note, Project, Sound};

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
    /// Which channels keyboards and pads play, and how.
    rules: Arc<Rules>,
    heard: Receiver<Stroke>,
    hear: SyncSender<Stroke>,
    take: Take,
    /// Every message keyboards send and its port, for MIDI learn and the gear's own maps.
    moved: Receiver<Moved>,
    move_to: SyncSender<Moved>,
    /// Set when something came in that the screen has not taken yet.
    waiting: Arc<AtomicBool>,
    /// The engine's tick when last looked at while playing.
    tick: f64,
    listen: super::listen::Listen,
    place: Arc<Place>,
    /// The hardware synths the song plays, once a channel is one, and what tells them of keys played live.
    synths: Option<Synths>,
    gear: Gear,
    rate: f32,
    /// The tempo heard from a clock followed, eased, and whether it ran at the last look.
    followed: Option<(f64, bool)>,
}

/// The channels that play hardware synths: each one's port and MIDI channel, and the synths' handle.
type Gear = Arc<Mutex<Option<(Synths, HashMap<u16, (Arc<str>, u8)>)>>>;

/// Plays a key on `a`'s channel out of its port, if it is a hardware synth.
fn out(gear: &Gear, a: Aim, vel: u8) {
    if let Ok(g) = gear.lock()
        && let Some((synths, to)) = &*g
        && let Some((port, ch)) = to.get(&a.channel)
    {
        synths.now(port, if vel > 0 { [0x90 | ch, a.key, vel] } else { [0x80 | ch, a.key, 64] });
    }
}

/// A message a keyboard sent, and its port.
pub type Moved = (Box<str>, [u8; 3]);

/// What was played on keyboards, as [`Live::heard`] gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heard {
    /// A key going down on a channel, and whether the music plays.
    Down { channel: usize, key: u8, vel: u8, playing: bool },
    /// A note let go of, placed in the music as it plays.
    Note(usize, Note),
}

/// One port's hands, and where each key it holds sounds: the pads' channel apart from the rest.
struct Player {
    port: Box<str>,
    hands: Hands,
    sounding: [[Option<Aim>; 128]; 2],
    /// What its other controls do.
    map: Option<Map>,
}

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
        let (studio, engine) = studio::connect(&b.project, &b.bank, studio::Setup::new(rate));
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
            decoded,
            span,
            rules: Arc::default(),
            heard,
            hear,
            take: Take::default(),
            moved,
            move_to,
            waiting: Arc::default(),
            tick: 0.0,
            listen,
            place,
            synths: None,
            gear: Gear::default(),
            rate,
            followed: None,
        };
        live.placed(p, what);
        live.score(p, &b);
        (live, Box::new(played))
    }

    /// Rebuilds the graph when the project or what is played changed since; true when it did.
    pub fn sync(&mut self, p: &Project, what: What) -> bool {
        self.studio.collect();
        let plan = self.plan;
        if self.built.as_ref().is_some_and(|(b, w, n)| b == p && *w == what && *n == plan) {
            return false;
        }
        let (b, span) = build(p, what, plan, &mut self.decoded);
        self.studio.load(&b.project, &b.bank);
        self.score(p, &b);
        (self.tracks, self.strips, self.span) = (b.tracks, b.strips, span);
        self.built = Some((p.clone(), what, plan));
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

    /// Every note let go of, whatever holds it.
    pub fn panic(&self) {
        self.studio.send(Command::Panic);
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

    /// How keyboards play, for the screen to set.
    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// The browser's player.
    pub fn listen(&self) -> &super::listen::Listen {
        &self.listen
    }

    /// Plays `key` on `channel`'s track at `velocity`, or lets it go at 0: to hear a sound as it is picked.
    pub fn audition(&self, channel: usize, key: u8, velocity: f32) {
        if let Some(track) = self.tracks.get(channel).copied().flatten() {
            self.studio.notes().note(track, key, velocity);
            out(&self.gear, Aim { channel: channel as u16, track, key }, (velocity * 127.0) as u8);
        }
    }

    /// What MIDI keyboards send, played at once on the channel aimed at and kept for [`Live::heard`]: the pedal
    /// holds, and wheels and pressure move the notes held, each alone on an MPE instrument.
    /// What `maps` or MIDI learn give another job plays nothing.
    pub fn sink(&self, maps: Arc<Vec<Map>>) -> djsugar_controllers::NoteSink {
        let (notes, rules, hear) = (self.studio.notes(), self.rules.clone(), self.hear.clone());
        let (moved, waiting, gear) = (self.move_to.clone(), self.waiting.clone(), self.gear.clone());
        let players: Mutex<Vec<Player>> = Mutex::default();
        Arc::new(move |port: &str, m: [u8; 3]| {
            let _ = moved.try_send((port.into(), m));
            waiting.store(true, Ordering::Relaxed);
            let Ok(mut players) = players.lock() else { return };
            let n = players.iter().position(|p| *p.port == *port).unwrap_or_else(|| {
                players.push(Player {
                    port: port.into(),
                    hands: Hands::default(),
                    sounding: [[None; 128]; 2],
                    map: super::gear::find(maps.iter(), port).cloned(),
                });
                players.len() - 1
            });
            let Player { hands, sounding, map, .. } = &mut players[n];
            if rules.is_quiet(m) || map.as_ref().is_some_and(|x| x.message(m).is_some()) {
                return;
            }
            let sounding = &mut sounding[usize::from(m[0] & 0xf == 9)];
            hands.message(m, |p| match p {
                Play::On { key, vel } => {
                    let Some(a) = rules.of(m[0], key) else { return };
                    let vel = super::keys::curve(rules.curve.load(Ordering::Relaxed), vel);
                    sounding[usize::from(key)] = Some(a);
                    notes.note(a.track, a.key, f32::from(vel) / 127.0);
                    out(&gear, a, vel);
                    let tick = notes.telemetry().tick();
                    let _ = hear.try_send(Stroke { channel: a.channel, key: a.key, vel, tick });
                }
                Play::Off { key } => {
                    let Some(a) = sounding[usize::from(key)].take() else { return };
                    notes.note(a.track, a.key, 0.0);
                    out(&gear, a, 0);
                    let tick = notes.telemetry().tick();
                    let _ = hear.try_send(Stroke { channel: a.channel, key: a.key, vel: 0, tick });
                }
                Play::Move { key, bend, pressure, slide } => {
                    if let Some(a) = sounding[usize::from(key)] {
                        notes.expression(a.track, a.key, bend, pressure, slide);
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

    /// What was played since the last call: keys as they go down, and each note once it is let go, held as long
    /// as its key was. Stopping lets go of them all.
    pub fn heard(&mut self) -> Vec<Heard> {
        self.waiting.store(false, Ordering::Relaxed);
        let playing = self.playing();
        let here = Loop {
            lead: self.lead_ticks(),
            span: self.span.max(1) as f64,
            tick: TICK as f64,
            from: self.start_step() * super::STEP,
        };
        let mut out = Vec::new();
        if playing {
            self.tick = self.studio.telemetry().tick();
        } else {
            let left = self.take.finish(self.tick, here);
            out.extend(left.into_iter().map(|(c, n)| Heard::Note(c, n)));
        }
        // A key is struck to what is heard, which the engine played a moment before.
        let bpm = self.built.as_ref().map_or(120.0, |b| f64::from(b.0.bpm));
        let late = djsugar_engine::output_delay() * bpm / 60.0 * studio::PPQ as f64;
        for mut s in self.heard.try_iter() {
            s.tick -= late;
            if s.vel > 0 {
                out.push(Heard::Down { channel: usize::from(s.channel), key: s.key, vel: s.vel, playing });
            }
            if playing && let Some((c, n)) = self.take.stroke(s, here) {
                out.push(Heard::Note(c, n));
            }
        }
        out
    }

    fn lead_ticks(&self) -> f64 {
        f64::from(self.plan.lead * super::STEP) * TICK as f64
    }

    /// The song's step the build starts at.
    fn start_step(&self) -> u32 {
        self.built.as_ref().map_or(0, |(_, w, n)| if *w == What::Song { n.region.map_or(n.from, |r| r.0) } else { 0 })
    }

    /// Messages keyboards sent since the last call.
    pub fn moved(&self) -> Vec<Moved> {
        self.moved.try_iter().collect()
    }

    /// Each strip's loudest sample since the last look, in the order of our strips.
    pub fn peaks(&self, out: &mut Vec<f32>) {
        let t = self.studio.telemetry();
        out.clear();
        out.extend(self.strips.iter().map(|&id| t.take_peak(id)));
    }

    /// The playhead in steps of the loop, while playing.
    pub fn step(&self) -> Option<f32> {
        let t = self.studio.telemetry();
        let at = (t.tick() - self.lead_ticks()).max(0.0).rem_euclid(self.span.max(1) as f64);
        let from = self.start_step() as f32;
        t.playing().then_some((at / (TICK * i64::from(super::STEP)) as f64) as f32 + from)
    }
}

/// The engine's project for `what` played by `plan`: the music from its start moved to after the count-in and
/// looped over its length there. Also that length in the engine's ticks.
fn build(p: &Project, what: What, plan: Plan, decoded: &mut Decoded) -> (render::Built, i64) {
    let (from, to) = match what {
        What::Song => plan.region.unwrap_or((plan.from.min(p.song_steps().saturating_sub(1)), p.song_steps())),
        What::Pattern(i) => (0, p.patterns[i.min(p.patterns.len() - 1)].ticks() / super::STEP),
        What::Launched => (0, render::launch_steps(p)),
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
        (true, _) => render::click(&mut b.project, p, shift, 0, lead + steps),
        (false, 1..) => render::click(&mut b.project, p, shift, 0, lead),
        _ => {}
    }
    let span = i64::from(steps * super::STEP) * TICK;
    let start = i64::from(lead * super::STEP) * TICK;
    b.project.looped = Some((start, start + span));
    (b, span)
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
        assert_eq!(heard[0], Heard::Down { channel: c, key: 64, vel: 127, playing: true });
        let Heard::Note(to, n) = heard[1] else { panic!("{heard:?}") };
        assert_eq!((to, n.pitch, n.vel, heard.len()), (c, 64, 127, 2));
        assert!(!live.waiting());
        assert_eq!(live.moved().last(), Some(&("Keys".into(), [0xB0, 1, 9])), "a knob turned reaches MIDI learn");
        // A pad plays its channel of the rack, on the key its steps play.
        sink("Pads", [0x99, 38, 90]);
        assert_eq!(live.heard()[0], Heard::Down { channel: 2, key: 42, vel: 90, playing: true });
    }
}
