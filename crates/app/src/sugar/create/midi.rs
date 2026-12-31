//! Create's MIDI: what keyboards play into the pattern or the song, what the gear's controls and surfaces do, and
//! MIDI files in and out.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djsugar_controllers::learn::{Binding, Mode};
use djsugar_controllers::mmc::Transport;
use djsugar_controllers::surface::{Hui, Mackie, Profile, hello};
use djsugar_studio::param::{ParamId, STRIP_GAIN, STRIP_SEND, Slot};

use super::playlist::Hold;
use super::{Cr, Create, PIANO, edit::Ed, record::Rc, say};
use crate::create::devices::{Devices, port_key};
use crate::create::gear::{self, Goal, Map, Moved};
use crate::create::links::{Did, Links, OPEN, Pickup, Tie, on_surface, shown_there};
use crate::create::live::{Heard, Live, Plan};
use crate::create::render::What;
use crate::create::surface::{Act, Shown, Surfaces};
use crate::create::sync::{Buttons, Sync};
use crate::create::{CHANNEL_KNOB, Clip, Kind, Note, Project, Sound, keys, midi};
use crate::state::State;

/// How a take goes into the pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recording {
    /// Notes start on the snap's lines instead of just where they were played.
    pub on_grid: bool,
    /// Notes there already make way for the ones played over them.
    pub replace: bool,
}

impl Default for Recording {
    fn default() -> Self {
        Recording { on_grid: true, replace: false }
    }
}

/// A message from a control surface: its port, what it is, and the bytes.
type Surfaced = (String, Profile, [u8; 3]);
/// The keys a grid's pads play on their own: by port, each note's MIDI channel and key.
type PadKeys = Arc<Mutex<Vec<(String, [Option<(u8, u8)>; 128])>>>;

/// Where how keys, pads and takes work is kept.
pub fn ways_file() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("create-keys.txt"))
}

/// What played when it was paused and how, with the cursor where, the step it had come to, and the studio's count of
/// times it was played or stopped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paused {
    what: What,
    plan: Plan,
    region: Option<(u32, u32)>,
    cursor: u32,
    at: f32,
    turns: u32,
}

/// Create's MIDI state.
#[derive(Debug, Default)]
pub struct Desk {
    pub recording: Recording,
    /// The notes this take has put down, by pattern and channel, so replacing leaves them alone.
    fresh: Vec<(usize, usize, Note)>,
    /// The controls tied by MIDI learn, read from the store the first time.
    pub(super) links: Option<Links>,
    /// Learning ties what is touched to whichever channel or strip is open, not to that one.
    pub follow: bool,
    /// Velocity curve of [`keys::CURVES`], and whether pads play the rack.
    pub curve: u8,
    pub pads_open: bool,
    /// The devices set up otherwise than they come.
    pub(super) devices: Devices,
    /// The maps of known gear, the player's own first.
    maps: Option<Arc<Vec<Map>>>,
    pickup: Pickup,
    /// What each tied control was last shown as, so only changes go back to the gear.
    echoed: HashMap<String, f32>,
    surfaces: Surfaces,
    surfaced: Option<Receiver<Surfaced>>,
    /// The transport buttons of the gear, and the port of each.
    buttons: Option<Receiver<(String, Transport)>>,
    pads: PadKeys,
    /// The gear edited the song since a touch on the screen that is still held began to.
    pub(super) edited: bool,
    /// The place each surface's own hand last put a tied knob, by its key: its port and where.
    by_hand: HashMap<String, (String, f32)>,
    /// Ports of a surface's name that turned out plain knob boxes.
    plain: HashSet<String>,
    /// Where the gear's Pause stopped it, to go on from; anything else that plays, stops or moves it ends that.
    pub(super) paused: Option<Paused>,
    /// The surfaces as heard while another view is shown, apart so their banks stay as they were left here.
    elsewhere: Surfaces,
    /// The keyboards there were at the last look, and when that was.
    keyboards: (Vec<String>, Option<Instant>),
    /// The ports greeted, to greet one plugged in anew.
    met: Vec<String>,
    pub sync: Option<Sync>,
    pub(super) panel: super::midi_panel::Panel,
    pub(super) touches: super::midi_touch::Touches,
}

impl Desk {
    /// As it was set the last time.
    pub fn kept() -> Desk {
        let text = ways_file().filter(|_| !cfg!(test)).and_then(|f| std::fs::read_to_string(f).ok());
        let devices = if cfg!(test) { Devices::default() } else { Devices::load() };
        Desk { devices, ..Desk::read(&text.unwrap_or_default()) }
    }

    fn read(text: &str) -> Desk {
        let has = |w: &str| text.split_whitespace().any(|x| x == w);
        let curve = text.split_whitespace().find_map(|x| x.strip_prefix("curve=")?.parse().ok()).unwrap_or(0);
        Desk {
            recording: Recording { on_grid: !has("as-played"), replace: has("replace") },
            follow: has("follow"),
            curve: if usize::from(curve) < keys::CURVES.len() { curve } else { 0 },
            pads_open: has("pads-open"),
            ..Desk::default()
        }
    }

    /// How keys, pads and takes work, in the words [`Desk::read`] knows.
    pub fn ways(&self) -> String {
        let words = [
            (!self.recording.on_grid, "as-played"),
            (self.recording.replace, "replace"),
            (self.follow, "follow"),
            (self.pads_open, "pads-open"),
        ];
        let on: String = words.iter().filter(|w| w.0).map(|w| format!("{} ", w.1)).collect();
        format!("{on}curve={}", self.curve)
    }
}

/// Buttons MIDI learn and the maps of known gear can press, by name.
pub(super) const ACTIONS: [(&str, Cr); 32] = [
    ("play", Cr::Play),
    ("record", Cr::Record),
    ("click", Cr::Click),
    ("count in", Cr::CountIn),
    ("loop", Cr::Loop),
    ("song or pattern", Cr::Mode),
    ("undo", Cr::Undo),
    ("redo", Cr::Redo),
    ("save", Cr::Save),
    ("marker", Cr::Mark),
    ("launch", Cr::Launch),
    ("beat", Cr::Beat),
    ("pattern back", Cr::Pattern(-1)),
    ("pattern next", Cr::Pattern(1)),
    ("new pattern", Cr::NewPattern),
    ("clone pattern", Cr::ClonePattern),
    ("tempo down", Cr::Tempo(-1)),
    ("tempo up", Cr::Tempo(1)),
    ("solo", Cr::Solo),
    ("catch", Cr::Roll(super::pianoroll::Pr::Catch)),
    ("record a take", Cr::Rec(Rc::Take)),
    ("punch in", Cr::Rec(Rc::PunchIn)),
    ("punch out", Cr::Rec(Rc::PunchOut)),
    ("catch the input", Cr::Rec(Rc::Catch)),
    ("play in the editor", Cr::Edit(Ed::Play)),
    ("record in the editor", Cr::Edit(Ed::Rec)),
    ("mark in the editor", Cr::Edit(Ed::Mark)),
    ("show rack", Cr::Section(super::RACK)),
    ("show piano", Cr::Section(super::PIANO)),
    ("show song", Cr::Section(super::SONG)),
    ("show mixer", Cr::Section(super::MIXER)),
    ("show sound", Cr::Section(super::SOUND)),
];

/// The name a button is learned by; none for one that is not.
pub fn action_name(t: Cr) -> Option<String> {
    let one = |what: &str, n: usize| Some(format!("{what} {}", n + 1));
    match t {
        Cr::Mute(c) => one("mute", c),
        Cr::Channel(c) => one("open", c),
        Cr::StripMute(i) => one("strip mute", i),
        Cr::StripSolo(i) => one("strip solo", i),
        Cr::Step(c, k) => Some(format!("step {} {}", c + 1, k + 1)),
        _ => ACTIONS.iter().find(|a| a.1 == t).map(|a| a.0.to_owned()),
    }
}

/// The button a name presses.
fn action(name: &str) -> Option<Cr> {
    if let Some(a) = ACTIONS.iter().find(|a| a.0 == name) {
        return Some(a.1);
    }
    let (what, n) = name.rsplit_once(' ')?;
    let n = n.parse::<usize>().ok()?.checked_sub(1)?;
    Some(match what {
        "mute" => Cr::Mute(n),
        "open" => Cr::Channel(n),
        "strip mute" => Cr::StripMute(n),
        "strip solo" => Cr::StripSolo(n),
        _ => {
            let c = what.strip_prefix("step ")?.parse::<usize>().ok()?.checked_sub(1)?;
            Cr::Step(c, u16::try_from(n).ok()?)
        }
    })
}

/// Where MIDI learn's ties are kept.
fn learn_file() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("create-learn.txt"))
}

/// The maps of known gear, with the player's own files from `create-maps` in the store before them.
fn read_maps() -> Vec<Map> {
    let own = crate::store::dir().map(|d| d.join("create-maps"));
    let mut files: Vec<_> =
        own.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    let mut maps = Vec::new();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let (got, bad) = gear::read(&text);
        if !bad.is_empty() {
            crate::log::note(&format!("{}: lines {bad:?} say nothing a map knows", f.display()));
        }
        maps.extend(got);
    }
    maps.extend_from_slice(gear::built_in());
    maps
}

impl Create {
    /// Whether keyboards sent something not taken yet.
    pub(super) fn midi_waiting(&self) -> bool {
        self.live.as_ref().is_some_and(Live::waiting)
    }

    /// Puts what is played on keyboards into the open pattern while recording: held as long as the keys were, where
    /// the loop was, or stepped in one after another when stopped. Over the song it goes where the song is.
    pub(super) fn take_keys(&mut self) {
        let Some(heard) = self.live.as_mut().map(Live::heard) else { return };
        let playing = self.live.as_ref().is_some_and(Live::playing);
        if !playing && !self.midi.fresh.is_empty() && heard.is_empty() {
            self.midi.fresh.clear();
        }
        let now = Instant::now();
        for &h in &heard {
            match h {
                Heard::Down { key, vel, channel, playing, along } => {
                    self.capture.hear(now, key, vel);
                    self.pads_heard(channel, key);
                    if self.recording && !playing {
                        self.roll_records();
                        self.edit();
                        // A key that sounds two channels is one step.
                        let step = self.snap_ticks().max(1);
                        let at = if along { self.roll.marker.saturating_sub(step) } else { self.roll.marker };
                        self.project.record(self.pattern, channel, key, vel, at);
                        self.roll.marker = at + step;
                        self.roll_recorded();
                    }
                }
                Heard::Note(channel, n) if self.recording => self.keep_take(channel, n),
                // A roll has lines of its own, finer than the grid may be.
                Heard::Rolled(channel, n, line) if self.recording => {
                    let at = if self.midi.recording.on_grid { line } else { n.at };
                    self.keep_on(channel, Note { at, ..n }, 1);
                }
                Heard::Note(..) | Heard::Rolled(..) => {}
            }
        }
    }

    /// Puts one note of a take down, on the grid when takes go there.
    fn keep_take(&mut self, channel: usize, n: Note) {
        let grid = if self.midi.recording.on_grid { self.snap_ticks().max(1) } else { 1 };
        self.keep_on(channel, n, grid);
    }

    /// Puts one note down on the lines `grid` ticks apart.
    fn keep_on(&mut self, channel: usize, n: Note, grid: u32) {
        self.roll_records();
        if self.midi.fresh.is_empty() {
            self.edit();
        }
        self.dirty = true;
        let ticks = self.project.patterns[self.pattern].ticks().max(1);
        let n = match self.what() {
            What::Song => {
                let n = keys::on_grid(n, grid, u32::MAX);
                Note { at: self.in_song(n.at), ..n }
            }
            _ => keys::on_grid(n, grid, ticks),
        };
        let pattern = self.pattern;
        let fresh = &self.midi.fresh;
        let Some(notes) = self.project.patterns[pattern].notes.get_mut(channel) else { return };
        if self.midi.recording.replace {
            let ours = |x: &Note| fresh.iter().any(|f| (f.0, f.1) == (pattern, channel) && f.2 == *x);
            notes.retain(|x| x.at + x.len <= n.at || x.at >= n.at + n.len || ours(x));
        }
        notes.push(n);
        self.midi.fresh.push((pattern, channel, n));
        self.roll_recorded();
    }

    /// Where in the open pattern the song's tick `at` is: in its clip there, or in one put down on that bar.
    fn in_song(&mut self, at: u32) -> u32 {
        use crate::create::STEP;
        let step = at / STEP;
        let ours = |c: &&Clip| c.kind == Kind::Pattern(self.pattern) && (c.at..c.at + c.len).contains(&step);
        let (from, offset) = match self.project.clips.iter().find(ours) {
            Some(c) => (c.at, c.offset),
            None => {
                let bar = self.project.bar_start(step);
                let track = self.project.clips.iter().map(|c| c.track + 1).max().unwrap_or(0);
                let busy = |t: usize| {
                    let on = |c: &&Clip| c.track == t && c.at <= step && step < c.at + c.len;
                    self.project.clips.iter().any(|c| on(&c))
                };
                let track = (0..track).find(|&t| !busy(t)).unwrap_or(track);
                let len = self.project.patterns[self.pattern].ticks() / STEP;
                self.project.clips.push(Clip::new(track, bar, len.max(1), Kind::Pattern(self.pattern)));
                (bar, 0)
            }
        };
        let ticks = self.project.patterns[self.pattern].ticks().max(1);
        (at - from * STEP + offset * STEP) % ticks
    }

    /// Has keyboards play the open channel and pads the rack, as the panel sets them.
    pub(super) fn aim_keys(&self) {
        if let Some(live) = &self.live {
            live.rules().to_rack.store(!self.midi.pads_open, Ordering::Relaxed);
            live.rules().learning.store(self.armed(), Ordering::Relaxed);
            live.rules().curve.store(self.midi.curve, Ordering::Relaxed);
            live.aim(self.channel);
            live.seat(&self.midi.devices, self.midi.maps.as_deref().map_or(&[], Vec::as_slice));
        }
    }

    /// The ties, read from the store the first time.
    pub(super) fn links(&mut self) -> &mut Links {
        self.midi.links.get_or_insert_with(|| {
            let text = learn_file().filter(|_| !cfg!(test)).and_then(|f| std::fs::read_to_string(f).ok());
            Links::load(&text.unwrap_or_default())
        })
    }

    /// Keeps the ties, and has the notes among them play nothing.
    pub(super) fn keep_links(&mut self) {
        let text = self.links().save();
        if let Some(f) = learn_file().filter(|_| !cfg!(test)) {
            let _ = std::fs::write(f, text);
        }
        let ours = self.links().song();
        if ours != self.project.ties {
            self.edit();
            self.project.ties = ours;
        }
        self.quiet_ties();
    }

    /// Has the ties of the song open now in hand, after another is opened or an undo.
    fn song_ties(&mut self) {
        self.links();
        let ours = &self.project.ties;
        if self.midi.links.as_mut().is_some_and(|l| l.open_song(ours)) {
            self.quiet_ties();
        }
    }

    fn quiet_ties(&mut self) {
        // What was tied or no longer is shows it.
        self.lit_anew();
        self.midi.surfaces.forget(|_| true);
        let ties = self.links().quiet();
        if let Some(live) = &self.live {
            live.rules().quiet(ties);
        }
    }

    /// Has the gear on `port` greeted and shown everything anew, as what its controls do changed.
    pub(super) fn greet_again(&mut self, port: &str) {
        self.midi.met.retain(|p| p != port);
        self.midi.plain.remove(port);
        self.midi.surfaces.forget(|p| p == port);
        self.lit_anew();
    }

    /// Has every tied control told where it stands, wherever it was told or put before.
    fn lit_anew(&mut self) {
        self.midi.echoed.clear();
        self.midi.by_hand.clear();
    }

    pub(super) fn maps(&mut self) -> Arc<Vec<Map>> {
        self.midi.maps.get_or_insert_with(|| Arc::new(read_maps())).clone()
    }

    /// What learning ties a touch on `t` to.
    pub(super) fn tie_of(&self, t: Cr) -> Option<Tie> {
        let Some(id) = self.learnable(t) else {
            return action_name(t).map(Tie::Do).or_else(|| super::midi_touch::tie(t));
        };
        let ours = match id.slot {
            Slot::Source => usize::from(id.strip) == self.channel,
            _ => usize::from(id.strip) == self.open_strip(),
        };
        Some(Tie::Knob(if self.midi.follow && ours { ParamId { strip: OPEN, ..id } } else { id }))
    }

    /// The mixer strip that is open: the one the open channel plays into.
    pub(super) fn open_strip(&self) -> usize {
        self.project.channels.get(self.channel).map_or(0, |c| c.strip)
    }

    /// While learning, a touch on `t` waits for a control to tie it to; whether it was one that can be.
    pub(super) fn learn_touch(&mut self, t: Cr) -> bool {
        if !self.learning
            || matches!(t, Cr::Learn | Cr::Files | Cr::More | Cr::Shield | Cr::Midi(_) | Cr::Audio(_) | Cr::Sheet(_))
        {
            return false;
        }
        let Some(tie) = self.tie_of(t) else { return false };
        self.links().arm(&tie);
        !super::midi_touch::shows(t)
    }

    /// Whether a touched control waits for one of the gear's.
    pub(super) fn armed(&self) -> bool {
        self.midi.links.as_ref().is_some_and(Links::armed)
    }

    /// Where a tied knob is now.
    pub(super) fn tied(&self, t: &Tie) -> Option<f32> {
        match t {
            Tie::Knob(id) => self.project.learned(Tie::at(*id, self.channel, self.open_strip())),
            Tie::Do(_) | Tie::Turn(_) => None,
        }
    }

    /// Does what the controls of keyboards and knob boxes were moved to do: tied ones first, then those the map of
    /// a known unit gives something to do.
    pub(super) fn take_moves(&mut self, s: &mut State) {
        self.song_ties();
        self.take_buttons(s);
        self.finger_tick(s);
        let Some(moved) = self.live.as_ref().map(Live::moved) else { return };
        for (port, m) in moved {
            self.take_move(s, &port, m);
        }
    }

    pub(super) fn take_move(&mut self, s: &mut State, port: &str, m: [u8; 3]) {
        self.midi.panel.hear(port, m);
        if self.key_shown(port, m) || !self.midi.devices.of(port).knobs {
            return;
        }
        if !self.tie_moves(s, port, m, false) {
            self.mapped(s, port, m);
        }
    }

    /// Ties the control a message is of while one is waited for, or does what it is tied to; whether it did either.
    /// One that `steps` is a surface's knob, which sends steps with bit 64 set for down.
    fn tie_moves(&mut self, s: &mut State, port: &str, m: [u8; 3], steps: bool) -> bool {
        self.links();
        let Some(mut links) = self.midi.links.take() else { return false };
        let did = links.message(&port_key(port), &m, |t| self.tied(t));
        let told = links.told();
        self.midi.links = Some(links);
        // Learned a moment ago and an endless one after all: kept so, as part of the same edit.
        if told {
            self.project.ties = self.links().song();
            self.keep_links();
        }
        match did {
            Did::Learned => {
                self.learning = false;
                if steps {
                    self.links().step_signed();
                }
                // Learned again from its page, it stays the one shown.
                let tied = self.links().learned().to_owned();
                self.midi.panel.tie = self.midi.panel.tie.take().map(|_| tied);
                self.keep_links();
                say(s, "Tied: move it to try".into());
            }
            Did::Set(set) if !set.is_empty() => {
                for (t, v) in set {
                    match t {
                        Tie::Knob(id) => {
                            self.gear_turns(Tie::at(id, self.channel, self.open_strip()), v);
                            // Where the hand put it, it is not told to go: a motor would fight the hand.
                            let t = Tie::Knob(id);
                            let key = t.key();
                            let by_hand = |b: &Binding| b.param == key && b.mode == Mode::Absolute;
                            let moved = !matches!(m[0] & 0xf0, 0x80 | 0x90) && self.links().all().iter().any(by_hand);
                            if let Some(v) = self.tied(&t).filter(|_| moved) {
                                self.midi.by_hand.insert(key, (port.to_owned(), v));
                            }
                        }
                        Tie::Do(name) if v >= 0.5 => self.do_action(s, &name),
                        Tie::Do(_) => {}
                        Tie::Turn(name) => {
                            let endless = self.links().endless(&format!("turn {name}"));
                            self.turned_by_gear(s, &name, v, endless);
                        }
                    }
                }
            }
            Did::Set(_) => return false,
        }
        true
    }

    /// Does what the map of `port`'s unit says about a message; whether it says anything.
    fn mapped(&mut self, s: &mut State, port: &str, m: [u8; 3]) -> bool {
        let maps = self.maps();
        let Some((goal, moved)) = self.midi.devices.map(port, &maps).and_then(|x| x.message(m)) else { return false };
        let down = matches!(moved, Moved::To(v) if v >= 0.5);
        let here = |n: &u8| self.midi.surfaces.first() + usize::from(*n);
        let source = |c: usize, i: u8| ParamId::new(c as u16, Slot::Source, i);
        let strip = |i: usize, n: u8| ParamId::new(i as u16, Slot::Strip, n);
        let id = match goal {
            Goal::Knob(n) => match self.project.channels.get(self.channel).map(|c| &c.sound) {
                // A hardware synth's knobs as they stand on its page.
                Some(Sound::Midi(m)) => match m.controls.get(usize::from(*n)) {
                    Some((cc, _)) => source(self.channel, CHANNEL_KNOB + cc),
                    None => return true,
                },
                _ => source(self.channel, CHANNEL_KNOB.saturating_add(*n)),
            },
            Goal::Volume(n) => source(here(n), 0),
            Goal::Pan(n) => source(here(n), 1),
            Goal::Level => source(self.channel, 0),
            Goal::Balance => source(self.channel, 1),
            Goal::Master => strip(0, STRIP_GAIN),
            Goal::Send(n) => strip(self.project.channels.get(here(n)).map_or(0, |c| c.strip), STRIP_SEND),
            Goal::Mute(n) | Goal::Solo(n) | Goal::Select(n) => {
                let act = match goal {
                    Goal::Mute(_) => Act::Mute(here(n)),
                    Goal::Solo(_) => Act::Solo(here(n)),
                    _ => Act::Select(here(n)),
                };
                if down {
                    self.act(s, port, act);
                }
                return true;
            }
            Goal::Do(name) => {
                if down {
                    self.do_action(s, name);
                }
                return true;
            }
        };
        let Some(now) = self.project.learned(id) else { return true };
        let to = match moved {
            Moved::By(clicks) => (now + clicks / 127.0).clamp(0.0, 1.0),
            Moved::To(v) => {
                let jump = self.links().jump;
                if !jump && !self.midi.pickup.takes(&id.pack().to_string(), v, now) {
                    return true;
                }
                v
            }
        };
        self.gear_turns(id, to);
        true
    }

    /// A knob turned by the gear: kept as the last one touched, and written as automation while recording.
    fn gear_turns(&mut self, id: ParamId, to: f32) {
        self.dirty = true;
        self.turned(id);
        self.project.set_learned(id, to);
    }

    /// Presses the button called `name`, or does what only the gear asks for.
    fn do_action(&mut self, s: &mut State, name: &str) {
        if self.tapped(s, name) {
            return;
        }
        let bar = self.project.bar_steps().max(1);
        match name {
            "stop" => {
                // Stopped already, back to the start.
                self.midi.paused = None;
                if self.live.as_ref().is_some_and(Live::playing) { self.play(s) } else { self.cursor = 0 }
            }
            "song back" => {
                self.midi.paused = None;
                self.cursor = self.project.bar_start(self.cursor.saturating_sub(1));
            }
            "song on" => {
                self.midi.paused = None;
                self.cursor = self.project.bar_start(self.cursor) + bar;
            }
            "bank left" => self.midi.surfaces.shift(-(crate::create::surface::STRIPS as isize)),
            "bank right" => self.midi.surfaces.shift(crate::create::surface::STRIPS as isize),
            _ => {
                let Some(t) = action(name) else { return };
                let there = match t {
                    Cr::Mute(c) | Cr::Channel(c) => c < self.project.channels.len(),
                    Cr::Step(c, k) => {
                        let steps = self.project.patterns[self.pattern].steps.get(c);
                        steps.is_some_and(|r| usize::from(k) < r.len())
                    }
                    Cr::StripMute(i) | Cr::StripSolo(i) => i < self.project.strips.len(),
                    _ => true,
                };
                if !there {
                    return;
                }
                // A press and its release on the spot, as a tap would be.
                let learning = std::mem::take(&mut self.learning);
                // Whatever a hand holds on the screen it goes on holding.
                let held = (self.grab.take(), self.list.hold.take(), self.carry.take(), self.touch.pinch.take());
                let (began, stamp) = (self.touch.lane_edit, self.history.stamp);
                let edited = self.midi.edited;
                // How many there are of what is held.
                let kin = |p: &Project| match held.1 {
                    Some(Hold::Marker { .. }) => (p.markers.len(), 0),
                    Some(Hold::Tempo { .. }) => (p.tempo.len(), 0),
                    _ => (p.clips.len(), p.tracks.len()),
                };
                let before = kin(&self.project);
                self.press_now(s, t);
                self.release(s, t, self.tap);
                self.learning = learning;
                // But not what is no longer where it was: an undo may have taken it.
                if !matches!(t, Cr::Undo | Cr::Redo) {
                    let there = kin(&self.project) == before;
                    if there {
                        (self.list.hold, self.touch.lane_edit) = (held.1, began);
                        self.midi.edited = edited || began && self.history.stamp != stamp;
                    }
                    (self.grab, self.carry, self.touch.pinch) = (held.0, held.2, held.3);
                }
            }
        }
    }

    /// Lights and moves the gear's own controls to what they drive, when that changed.
    pub(super) fn echo(&mut self, s: &State) {
        let Some(desk) = &s.desk else { return };
        let (outs, surfaces): (Vec<_>, Vec<_>) =
            desk.outputs().into_iter().partition(|o| o.1.is_none_or(|p| p == Profile::Keys));
        let mut outs: Vec<String> = outs.into_iter().map(|o| o.0).collect();
        if outs.is_empty() && surfaces.is_empty() {
            return;
        }
        let ties: Vec<(String, f32)> = self
            .links()
            .all()
            .iter()
            .map(|b| b.param.clone())
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|k| Some((k.clone(), self.tied(&Tie::parse(&k)?)?)))
            .collect();
        for (key, v) in ties {
            if self.midi.echoed.insert(key.clone(), v) == Some(v) {
                continue;
            }
            // Good for the once: put elsewhere and back again, its motor is to follow.
            let hand = self.midi.by_hand.remove(&key).filter(|h| h.1 == v).map(|h| h.0);
            let others = |o: &&String| hand.as_ref() != Some(*o);
            for o in outs.iter().filter(others) {
                let device = port_key(o);
                self.links().echo(&device, &key, v).iter().for_each(|m| desk.send(o, m));
            }
            for o in surfaces.iter().filter(|o| o.1 != Some(Profile::Hui)).map(|o| &o.0).filter(others) {
                let of = |b: &&Binding| b.param == key && (b.port.is_empty() || b.port == port_key(o));
                let shown: Vec<_> = self.links().all().iter().filter(of).flat_map(|b| on_surface(b, v)).collect();
                shown.iter().for_each(|m| desk.send(o, m));
            }
        }
        outs.extend(surfaces.into_iter().map(|o| o.0).filter(|o| self.midi.plain.contains(o)));
        // A known unit's button lights: mutes, solos, the open channel, playing.
        let maps = self.maps();
        let playing = self.live.as_ref().is_some_and(Live::playing);
        for port in &outs {
            let Some(map) = self.midi.devices.map(port, &maps) else { continue };
            let mut show = vec![(Goal::Do("play".into()), playing), (Goal::Do("record".into()), self.recording)];
            for n in 0..crate::create::surface::STRIPS as u8 {
                let at = self.midi.surfaces.first() + usize::from(n);
                let c = self.project.channels.get(at);
                show.push((Goal::Mute(n), c.is_some_and(|c| c.mute)));
                show.push((Goal::Solo(n), c.is_some_and(|c| c.solo)));
                show.push((Goal::Select(n), c.is_some() && at == self.channel));
            }
            for (goal, on) in show {
                let v = f32::from(u8::from(on));
                if self.midi.echoed.insert(format!("{port}{goal:?}"), v) != Some(v)
                    && let Some(m) = map.echo(&goal, v)
                {
                    desk.send(port, &m);
                }
            }
        }
    }

    /// Has the studio run once there is a keyboard to play it, so its first key sounds. Tried again only when what is
    /// plugged in changes, as there may be no sound to run it in.
    pub(super) fn keys_ready(&mut self, s: &mut State) {
        const LOOK: Duration = Duration::from_millis(500);
        let (was, looked) = &mut self.midi.keyboards;
        if self.live.is_some() || looked.is_some_and(|t| crate::clock::elapsed(t) < LOOK) {
            return;
        }
        *looked = Some(crate::clock::now());
        let ports = s.desk.as_ref().map(crate::controllers::Desk::ports).unwrap_or_default();
        let now: Vec<String> = ports.into_iter().filter(|p| p.1 == "Keyboard").map(|p| p.0).collect();
        if *was != now {
            let any = !now.is_empty();
            *was = now;
            if any {
                self.start(s);
            }
        }
    }

    /// Listens to the keyboards and surfaces plugged in, for the studio just made.
    pub(super) fn hear_gear(&mut self, s: &State) {
        let maps = self.maps();
        self.quiet_ties();
        let (Some(live), Some(d)) = (&self.live, &s.desk) else { return };
        let keys = live.sink(maps);
        d.set_note_sink(Some(keys.clone()));
        let (tx, rx) = sync_channel::<Surfaced>(256);
        let pads = self.midi.pads.clone();
        let waiting = live.waker();
        let rules = live.rules().clone();
        d.set_surface_sink(Some(Arc::new(move |port: &str, profile, m| {
            // Pads that play keys play them at once, on this thread.
            // One tied by hand, or waited for to be, is a button then; let go of, it always is.
            let up = m[0] & 0xf0 == 0x80 || m[2] == 0;
            let button = || {
                let key = port_key(port);
                let works = rules.seats().iter().find(|s| s.is(&key)).is_none_or(|s| s.knobs);
                works && (rules.learning.load(Ordering::Relaxed) || rules.is_quiet(&key, m))
            };
            if matches!(m[0] & 0xf0, 0x80 | 0x90 | 0xa0)
                && (up || !button())
                && let Some((ch, key)) = pads
                    .lock()
                    .ok()
                    .and_then(|p| p.iter().find(|x| x.0 == port).and_then(|x| x.1[usize::from(m[1] & 0x7f)]))
            {
                keys(port, [m[0] & 0xf0 | ch, key, m[2]]);
            }
            let _ = tx.try_send((port.to_string(), profile, m));
            waiting.store(true, Ordering::Relaxed);
        })));
        self.midi.surfaced = Some(rx);
        let (tx, rx) = sync_channel(64);
        let waiting = live.waker();
        d.set_transport_sink(Some(Arc::new(move |port: &str, button| {
            let _ = tx.try_send((port.to_string(), button));
            waiting.store(true, Ordering::Relaxed);
        })));
        self.midi.buttons = Some(rx);
    }

    /// Does what the transport buttons of the gear ask, those that are listened to.
    fn take_buttons(&mut self, s: &mut State) {
        let got: Vec<_> = self.midi.buttons.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for (port, b) in got {
            self.transport_button(s, &port, b);
        }
    }

    /// Whether a transport button of `port` is one that is listened to.
    fn button_heard(&mut self, port: &str, b: Transport) -> bool {
        let sync = self.midi_sync();
        let real_time = matches!(b, Transport::Start | Transport::Continue | Transport::Halt);
        // The clock followed is played and stopped with already.
        let led = sync.follow.as_deref() == Some(port);
        match sync.buttons {
            Buttons::None => false,
            Buttons::Mmc => !real_time,
            Buttons::All => !(real_time && led),
        }
    }

    /// While another view is shown: the gear still stops what plays here, and the rest it did is not kept to happen
    /// all at once when Create is opened again.
    pub(crate) fn gear_elsewhere(&mut self) {
        let got: Vec<_> = self.midi.buttons.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for (port, b) in got {
            let stops = matches!(b, Transport::Stop | Transport::Halt | Transport::Pause);
            if stops && self.button_heard(&port, b) {
                self.halt(b == Transport::Pause);
            }
        }
        let acts: Vec<Surfaced> = self.midi.surfaced.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for (port, profile, m) in acts {
            // A fader moved meanwhile is driven back to where it belongs when Create is opened.
            self.midi.surfaces.forget(|p| p == port);
            self.lit_anew();
            let tied = profile != Profile::Hui && self.links().owns(&port_key(&port), &m);
            let stops = match tied {
                true => self.stop_pressed(&port, m),
                false => {
                    let acts = self.midi.elsewhere.read(&port, profile, m);
                    self.midi.devices.of(&port).knobs && acts.contains(&Act::Stop)
                }
            };
            if stops {
                self.halt(false);
            }
        }
        let moved = self.live.as_ref().map(Live::moved).unwrap_or_default();
        for (port, m) in moved {
            if self.stop_pressed(&port, m) {
                self.halt(false);
            }
        }
    }

    /// Stops the song if it plays, its place kept when it is to go on by the next `pause`.
    fn halt(&mut self, pause: bool) {
        let at = self.playhead();
        if let Some(live) = self.live.as_ref().filter(|l| l.playing()) {
            let counting = live.counting().is_some();
            live.stop();
            let turns = live.turns();
            let (what, plan, cursor) = (self.what(), live.planned(), self.cursor);
            let region = self.plan(false).region;
            // Still counting in, there is nothing to go on with: it is counted in again.
            let at = at.filter(|_| pause && !counting);
            self.midi.paused = at.map(|at| Paused { what, plan, region, cursor, at, turns });
        } else if !pause {
            self.midi.paused = None;
        }
    }

    /// Whether nothing was played, stopped, moved or opened since it was paused.
    fn still_paused(&self, p: &Paused) -> bool {
        let (region, cursor) = (self.plan(false).region, self.cursor);
        (p.what, p.region, p.cursor) == (self.what(), region, cursor)
            && self.live.as_ref().is_some_and(|l| l.turns() == p.turns)
    }

    /// Plays on from where it was paused, at once: it is the same pass that goes on, so no bar is counted in and what
    /// was launched stays as it was laid. It starts where it did, wherever the cursor went while it played.
    fn resume(&mut self, s: &mut State, paused: Option<Paused>) {
        let Some(Paused { what, plan, at, .. }) = paused else { return };
        let plan = Plan { lead: 0, click: self.click, ..plan };
        if self.start(s)
            && let Some(live) = &mut self.live
        {
            live.plan(plan);
            live.sync(&self.project, what);
            live.play();
            live.jump(at);
        }
    }

    /// Whether a message presses a button that stops what plays.
    fn stop_pressed(&mut self, port: &str, m: [u8; 3]) -> bool {
        self.pressed(port, m).iter().any(|name| matches!(name.as_str(), "stop" | "play"))
    }

    /// The names of the buttons a message presses, by a tie or by its unit's map.
    fn pressed(&mut self, port: &str, m: [u8; 3]) -> Vec<String> {
        if self.armed() || !self.midi.devices.of(port).knobs {
            return Vec::new();
        }
        let key = port_key(port);
        let Did::Set(set) = self.links().message(&key, &m, |_| None) else { return Vec::new() };
        if !set.is_empty() {
            let down = |(t, v)| if let Tie::Do(name) = t { (v >= 0.5).then_some(name) } else { None };
            return set.into_iter().filter_map(down).collect();
        }
        let maps = self.maps();
        match self.midi.devices.map(port, &maps).and_then(|x| x.message(m)) {
            Some((Goal::Do(name), Moved::To(v))) if v >= 0.5 => vec![name.clone()],
            _ => Vec::new(),
        }
    }

    fn transport_button(&mut self, s: &mut State, port: &str, b: Transport) {
        if !self.button_heard(port, b) {
            return;
        }
        let playing = self.live.as_ref().is_some_and(Live::playing);
        let paused = self.midi.paused.take().filter(|p| self.still_paused(p));
        match b {
            Transport::Start if !playing => {
                self.cursor = 0;
                self.play(s);
            }
            Transport::Play | Transport::Continue | Transport::Pause if !playing && paused.is_some() => {
                self.resume(s, paused);
            }
            Transport::Play | Transport::Continue if !playing => self.play(s),
            Transport::Stop | Transport::Halt if playing => self.play(s),
            // Pressed again it goes on, but only from a pause of its own.
            Transport::Pause if playing => self.halt(true),
            Transport::Record | Transport::RecordOff => {
                let on = b == Transport::Record;
                if self.recording != on {
                    self.act(s, port, Act::Record);
                }
                if on && !playing {
                    self.play(s);
                }
            }
            Transport::Back => self.do_action(s, "song back"),
            Transport::On => self.do_action(s, "song on"),
            Transport::Locate(to) => {
                let step = self.project.step_at(to);
                self.go(s, step);
            }
            Transport::Start
            | Transport::Play
            | Transport::Continue
            | Transport::Stop
            | Transport::Halt
            | Transport::Pause => {}
        }
    }

    /// Greets gear just plugged in: a grid is put in the mode its pads are read in, and shown everything anew.
    fn greet(&mut self, s: &State) {
        let Some(desk) = &s.desk else { return };
        let ports: Vec<String> = desk.outputs().into_iter().map(|o| o.0).collect();
        if ports == self.midi.met {
            return;
        }
        let maps = self.maps();
        for p in ports.iter().filter(|p| !self.midi.met.contains(p)) {
            let m = hello(p);
            if !m.is_empty() {
                desk.send(p, &m);
            }
            if let Some(map) = self.midi.devices.map(p, &maps) {
                map.hello.iter().for_each(|m| desk.send(p, m));
            }
        }
        self.midi.surfaces.forget(|p| !ports.iter().any(|x| x == p));
        self.lit_anew();
        self.midi.plain.retain(|p| ports.contains(p));
        self.midi.met = ports;
    }

    /// Does what control surfaces ask, then shows them the mixer, transport, clips and steps as they are now.
    pub(super) fn surface(&mut self, s: &mut State) {
        let got: Vec<Surfaced> = self.midi.surfaced.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for (port, profile, m) in got {
            self.midi.panel.hear(&port, m);
            let maps = self.maps();
            let its_own = || self.midi.devices.map(&port, &maps).is_some_and(|x| x.message(m).is_some());
            if m[0] & 0xf0 == 0xe0 && !its_own() && self.midi.plain.remove(&port) {
                // Its faders send as a surface's: it was put in that mode since, and is shown everything.
                self.midi.surfaces.forget(|p| p == port);
            }
            // HUI's controls are told in pieces, which are none by themselves.
            let (hui, plain) = (profile == Profile::Hui, self.midi.plain.contains(&port));
            let mackie = profile == Profile::Mackie && !plain;
            if !self.midi.devices.of(&port).knobs {
                // It works nothing, but one that asks is told that someone is there.
                if hui && m == [0x90, 0, 0] {
                    self.act(s, &port, Act::Reply(Hui::PONG.to_vec()));
                }
                // A fader of it is driven back to where it belongs.
                self.midi.surfaces.fader_moved(&port, m);
                continue;
            }
            if self.armed() && !hui {
                // A hand on a fader is no control yet: the fader is what moves next.
                if !(profile == Profile::Mackie && Mackie::touches(m)) {
                    self.tie_moves(s, &port, m, mackie && Mackie::steps(m));
                }
                continue;
            }
            // One tied by hand does that alone, or nothing until it has hold of it.
            if !hui && self.links().owns(&port_key(&port), &m) {
                self.tie_moves(s, &port, m, false);
                continue;
            }
            // One that speaks no surface's language now is a knob box: its map says what it does.
            if plain && self.mapped(s, &port, m) {
                continue;
            }
            let acts = self.midi.surfaces.read(&port, profile, m);
            if acts.is_empty() && mackie && self.mapped(s, &port, m) {
                self.midi.plain.insert(port.clone());
            }
            for act in acts {
                self.act(s, &port, act);
            }
        }
        self.greet(s);
        let Some(desk) = &s.desk else { return };
        let outs = desk.outputs();
        if !outs.iter().any(|o| o.1.is_some_and(|p| p != Profile::Keys)) {
            return;
        }
        let playing = self.live.as_ref().is_some_and(Live::playing);
        let len = self.project.patterns[self.pattern].len.max(1) as f32;
        let at = self.playhead().unwrap_or(self.cursor as f32);
        let step = self.playhead().filter(|_| !self.song).map(|at| (at % len) as usize);
        let bar = self.project.bar_steps().max(1) as f32;
        let peaks: Vec<f32> = self.desk.meters.iter().map(super::mixer::Meter::level).collect();
        let now = Shown {
            project: &self.project,
            pattern: self.pattern,
            channel: self.channel,
            playing,
            recording: self.recording,
            looping: self.project.looped.is_some(),
            click: self.click,
            step,
            at: ((at / bar) as u32 + 1, (at % bar / 4.0) as u32 + 1, (at % 4.0) as u32 + 1),
            peaks: &peaks,
        };
        let mut played = Vec::new();
        for (port, profile) in outs {
            let Some(profile) = profile.filter(|p| *p != Profile::Keys) else { continue };
            // A knob box that only has a surface's name is lit by its map.
            let plain = self.midi.plain.contains(&port);
            let key = port_key(&port);
            let ties = self.midi.links.as_ref().map_or(&[][..], |l| l.all());
            let (hui, mackie) = (profile == Profile::Hui, profile == Profile::Mackie);
            let on_it = |b: &&Binding| !hui && (b.port.is_empty() || b.port == key);
            let ties: Vec<&Binding> = ties.iter().filter(on_it).collect();
            for m in self.midi.surfaces.show(&port, profile, &now) {
                match ties.iter().find(|b| shown_there(b, &m, mackie)) {
                    _ if plain => {}
                    None => desk.send(&port, &m),
                    // One tied by hand shows what it is tied to; a press has nothing to show.
                    Some(b) if b.param.starts_with("do ") => desk.send(&port, &[m[0], m[1], 0]),
                    Some(_) => {}
                }
            }
            if let Profile::Grid(layout) = profile {
                let keys = std::array::from_fn(|n| self.midi.surfaces.plays(&port, layout, &self.project, n as u8));
                played.push((port, keys));
            }
        }
        if let Ok(mut pads) = self.midi.pads.lock()
            && *pads != played
        {
            *pads = played;
        }
    }

    /// Turns channel `c`'s own knob `i` from where it is.
    fn turn_channel(&mut self, c: usize, i: u8, to: impl Fn(f32) -> f32) {
        let id = ParamId::new(c as u16, Slot::Source, i);
        if let Some(v) = self.project.learned(id) {
            self.gear_turns(id, to(v).clamp(0.0, 1.0));
        }
    }

    /// Does what a surface asks; an edit it makes under a touch of the song still held is not that touch's.
    fn act(&mut self, s: &mut State, port: &str, act: Act) {
        let stamp = self.history.stamp;
        self.act_now(s, port, act);
        self.midi.edited |= self.touch.lane_edit && self.history.stamp != stamp;
    }

    fn act_now(&mut self, s: &mut State, port: &str, act: Act) {
        let playing = self.live.as_ref().is_some_and(Live::playing);
        let channels = self.project.channels.len();
        let there = |c: usize| c < channels;
        match act {
            Act::Volume(c, v) => self.turn_channel(c, 0, |_| v),
            Act::Pan(c, by) => self.turn_channel(c, 1, |v| v + by),
            Act::Centre(c) => self.turn_channel(c, 1, |_| 0.5),
            Act::Turn(id, by) => {
                let now = self.project.learned(id).unwrap_or(0.0);
                let to = by.map_or_else(|| self.project.start(id), |by| (now + by).clamp(0.0, 1.0));
                self.gear_turns(id, to);
            }
            Act::Master(v) => self.gear_turns(ParamId::new(0, Slot::Strip, STRIP_GAIN), v),
            Act::Mute(c) if there(c) => {
                self.edit();
                self.project.channels[c].mute ^= true;
            }
            Act::Solo(c) if there(c) => {
                self.edit();
                self.project.channels[c].solo ^= true;
            }
            Act::Select(c) if there(c) => {
                self.channel = c;
                self.roll.sel.clear();
            }
            Act::Mute(_) | Act::Solo(_) | Act::Select(_) => {}
            Act::Play if !playing => self.play(s),
            Act::Stop if playing => self.play(s),
            Act::Stop => (self.cursor, self.midi.paused) = (0, None),
            Act::Play => {}
            Act::Record => self.recording ^= true,
            Act::Jog(by) => {
                self.midi.paused = None;
                self.cursor = self.cursor.saturating_add_signed(i32::from(by));
            }
            Act::Launch(track, n) => {
                let Some(i) = self.project.clips.iter().enumerate().filter(|c| c.1.track == track).nth(n).map(|c| c.0)
                else {
                    return;
                };
                self.launch_clip(s, i);
            }
            Act::Step(c, k) => {
                let c = c.unwrap_or(self.channel);
                let steps = &self.project.patterns[self.pattern].steps;
                if steps.get(c).is_some_and(|r| k < r.len()) {
                    self.edit();
                    let step = &mut self.project.patterns[self.pattern].steps[c][k];
                    *step = if *step == 0 { 100 } else { 0 };
                }
            }
            Act::Do(name) => self.do_action(s, name),
            Act::Reply(bytes) => {
                if let Some(d) = &s.desk {
                    d.send(port, &bytes);
                }
            }
        }
    }

    /// Writes the song, or the pattern alone, as a MIDI file beside the exports.
    pub(super) fn midi_out(&mut self, s: &mut State, what: What) {
        let dir = crate::prepare::mix::export::default_dir();
        let name = match what {
            What::Pattern(i) => format!("{} - {}", self.project.name, self.project.patterns[i].name),
            _ => self.project.name.clone(),
        };
        let path = crate::create::render::free(&dir, &name, "mid");
        let put = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, midi::write(&self.project, what)));
        match put {
            Ok(()) => say(s, format!("Wrote {}", path.display())),
            Err(e) => say(s, format!("Could not write the MIDI file: {e}")),
        }
    }

    /// Puts a MIDI file's notes on the open channel, in the open pattern from its start.
    pub(super) fn midi_onto(&mut self, s: &mut State, path: &std::path::Path) {
        self.edit();
        let Ok(b) = std::fs::read(path) else { return say(s, format!("{} does not open", path.display())) };
        match midi::into_channel(&mut self.project, self.pattern, self.channel, 0, &b) {
            Some(n) => {
                self.section = PIANO;
                self.roll.centre = true;
                say(s, format!("{n} notes on {}", self.project.channels[self.channel].name));
            }
            None => say(s, format!("{} is not a MIDI file", path.display())),
        }
    }

    /// Adds a MIDI file to the open project, its first pattern opened in the piano roll.
    pub(super) fn midi_in(&mut self, s: &mut State, path: &std::path::Path) {
        let before = self.project.clone();
        match std::fs::read(path).ok().and_then(|b| midi::import(&mut self.project, &b)) {
            Some(pat) => {
                self.history.keep(&before);
                self.dirty = true;
                self.pattern = pat;
                // Its first channel that plays is the one opened.
                let plays = |c: &usize| !self.project.patterns[pat].notes[*c].is_empty();
                if let Some(c) = (before.channels.len()..self.project.channels.len()).find(plays) {
                    self.channel = c;
                }
                self.files = false;
                self.section = PIANO;
                self.roll.centre = true;
                say(s, format!("Read {} into {}", path.display(), self.project.patterns[pat].name));
            }
            None => say(s, format!("{} is not a MIDI file", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use djsugar_controllers::learn::Source;

    use super::*;

    #[test]
    fn learning_ties_a_knob_or_a_button_and_the_gear_then_works_it() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.create.learning = true;
        s.with_create(|c, s| {
            let before = c.project.clone();
            c.press(s, Cr::Fader(0));
            assert!(c.armed() && c.project == before, "learning moves nothing");
            assert_eq!(c.links().message("", &[0xb0, 7, 0], |_| None), Did::Learned);
            let Did::Set(set) = c.links().message("", &[0xb0, 7, 127], |_| None) else { panic!() };
            assert_eq!(set, [(Tie::Knob(ParamId::new(0, Slot::Strip, STRIP_GAIN)), 1.0)]);
            // Every button that can be learned is found again by its name.
            let some = [Cr::Mute(3), Cr::Channel(0), Cr::StripMute(1), Cr::StripSolo(2), Cr::Step(1, 15)];
            for t in some.into_iter().chain(ACTIONS.map(|a| a.1)) {
                assert_eq!(action_name(t).as_deref().and_then(action), Some(t));
            }
            c.learning = false;
            c.do_action(s, "mute 1");
            c.do_action(s, "step 2 3");
            c.do_action(s, "mute 90");
            c.do_action(s, "song on");
            assert!(c.project.channels[0].mute && c.project.patterns[0].steps[1][2] > 0);
            assert_eq!(c.cursor, 16);
            // Pressed again, a step goes off, as a tap on it would do.
            c.do_action(s, "step 2 3");
            assert_eq!(c.project.patterns[0].steps[1][2], 0);
        });
    }

    #[test]
    fn the_gears_transport_buttons_are_heard_as_they_are_set() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.with_create(|c, s| {
            c.transport_button(s, "Keys", Transport::Locate(4.1 * 240.0 / f64::from(c.project.bpm)));
            assert_eq!(c.cursor, 65, "four bars and a bit in");
            c.transport_button(s, "Keys", Transport::Back);
            assert_eq!(c.cursor, 64);
            c.transport_button(s, "Box", Transport::Start);
            assert_eq!(c.cursor, 64, "a drum machine's Start is left alone");
            c.midi_sync().buttons = Buttons::All;
            c.transport_button(s, "Box", Transport::Start);
            assert_eq!(c.cursor, 0);
            c.cursor = 9;
            c.midi_sync().follow = Some("Box".into());
            c.transport_button(s, "Box", Transport::Start);
            assert_eq!(c.cursor, 9, "its clock is followed: it starts by that");
            s.toast = None;
            c.transport_button(s, "Keys", Transport::Pause);
            assert!(s.toast.is_none(), "nothing plays: a pause starts nothing");
            c.transport_button(s, "Keys", Transport::Record);
            assert!(c.recording);
            c.transport_button(s, "Keys", Transport::Record);
            assert!(c.recording, "pressed again it still records");
            c.transport_button(s, "Keys", Transport::RecordOff);
            c.midi_sync().buttons = Buttons::None;
            c.transport_button(s, "Keys", Transport::Record);
            assert!(!c.recording);
        });
    }

    #[test]
    fn a_surfaces_buttons_are_learned_too_and_one_in_its_plain_mode_works_by_its_map() {
        let mut s = State::new(None, |_| None, None, 48_000);
        let (tx, rx) = sync_channel(16);
        s.create.midi.surfaced = Some(rx);
        let send = |s: &mut State, port: &str, m: [u8; 3]| {
            tx.send((port.to_owned(), Profile::Mackie, m)).unwrap();
            s.with_create(|c, s| c.surface(s));
        };
        // Its first mute button, tied to the click.
        s.create.links().arm(&Tie::Do("click".into()));
        send(&mut s, "MCU", [0x90, 0x10, 0x7f]);
        assert!(!s.create.project.channels[0].mute && !s.create.armed());
        let click = s.create.click;
        send(&mut s, "MCU", [0x90, 0x10, 0x7f]);
        assert!(s.create.click != click && !s.create.project.channels[0].mute);
        send(&mut s, "MCU", [0x90, 0x11, 0x7f]);
        assert!(s.create.project.channels[1].mute, "the others are as they were");
        // A fader is told by its touch first, and moves nothing else while it is to be found by its knob.
        let volume = |s: &State, c: usize| s.create.project.channels[c].volume;
        let was = volume(&s, 2);
        s.create.links().arm(&Tie::Knob(ParamId::new(1, Slot::Strip, STRIP_GAIN)));
        for m in [[0x90, 0x6a, 0x7f], [0xe2, 0, 1], [0xe2, 0, 2]] {
            send(&mut s, "MCU", m);
        }
        let source = |s: &mut State| s.create.links().all().last().unwrap().clone();
        assert_eq!(source(&mut s).source, Source::Bend { channel: 2 });
        assert_eq!(volume(&s, 2), was);
        // Its knobs turn both ways, whichever they were learned by.
        s.create.links().arm(&Tie::Knob(ParamId::new(2, Slot::Strip, STRIP_GAIN)));
        for m in [[0xb0, 0x10, 0x41], [0xb0, 0x10, 0x41]] {
            send(&mut s, "MCU", m);
        }
        assert_eq!(source(&mut s).mode, Mode::Signed);
        assert!(s.create.project.ties.iter().all(|l| !l.contains("relative")), "{:?}", s.create.project.ties);
        s.create.history.undo(&mut s.create.project);
        assert_eq!(s.create.project.ties.len(), 1, "one step back forgets it");
        s.create.history.redo(&mut s.create.project);
        assert!((s.create.project.strips[2].volume - (0.8 - 1.0 / 127.0)).abs() < 1e-3);
        s.create.links().jump = true;
        send(&mut s, "X-touch compact", [0xb0, 3, 0]);
        assert_eq!(volume(&s, 2), 0.0);
        s.create.midi.devices.set("X-touch compact", |d| d.knobs = false);
        send(&mut s, "X-touch compact", [0xb0, 3, 127]);
        assert_eq!(volume(&s, 2), 0.0, "told to do nothing");
        // A bend its own map has a use for is no sign of a surface.
        let maps = s.create.midi.maps.replace(Arc::new(gear::read("name Box\nport compact\nbend ch 1 master").0));
        s.create.midi.devices.set("X-touch compact", |d| d.knobs = true);
        send(&mut s, "X-touch compact", [0xe0, 0, 0]);
        assert!(s.create.midi.plain.contains("X-touch compact") && s.create.project.strips[0].volume == 0.0);
        s.create.midi.maps = maps;
        // Put in its surface's mode, it is one again.
        s.create.midi.devices.set("X-touch compact", |d| d.knobs = true);
        assert!(s.create.midi.plain.contains("X-touch compact"));
        send(&mut s, "X-touch compact", [0x90, 0x11, 0x7f]);
        assert!(s.create.midi.plain.contains("X-touch compact"), "a button is no sign of it");
        send(&mut s, "X-touch compact", [0xe3, 0, 64]);
        assert!(s.create.midi.plain.is_empty() && volume(&s, 3) > 0.4);
    }

    #[test]
    fn a_press_on_the_gear_takes_nothing_out_of_a_hand_but_what_is_gone() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.with_create(|c, s| {
            let hold = Some(Hold::Fade { i: 0, out: false, from: 0 });
            (c.list.hold, c.touch.lane_edit) = (hold, true);
            c.do_action(s, "click");
            assert!(c.list.hold.is_some() && c.touch.lane_edit && !c.midi.edited);
            c.do_action(s, "marker");
            assert!(c.list.hold.is_some() && c.midi.edited, "a marker more moves no clip");
            c.midi.edited = false;
            c.act(s, "MCU", Act::Mute(0));
            assert!(c.midi.edited, "a surface's own buttons too");
            c.do_action(s, "undo");
            assert!(c.list.hold.is_none());
        });
    }

    #[test]
    fn a_stop_on_the_gear_is_known_from_any_view() {
        let mut c = Create::default();
        assert_eq!(c.pressed("nanoKONTROL2", [0xb0, 42, 127]), ["stop"]);
        assert!(c.pressed("nanoKONTROL2", [0xb0, 42, 0]).is_empty() && c.pressed("Keys", [0xb0, 42, 127]).is_empty());
        c.links().arm(&Tie::Do("play".into()));
        assert!(c.pressed("Keys", [0x90, 40, 90]).is_empty(), "not while a control waits to be learned");
        c.links().message("Keys", &[0x90, 40, 90], |_| None);
        assert_eq!(c.pressed("Keys", [0x90, 40, 90]), ["play"]);
        c.midi.devices.set("Keys", |d| d.knobs = false);
        assert!(c.pressed("Keys", [0x90, 40, 90]).is_empty());
        let paused =
            Some(Paused { what: What::Song, plan: Plan::default(), region: None, cursor: 0, at: 20.0, turns: 0 });
        c.midi.paused = paused;
        c.halt(true);
        assert_eq!(c.midi.paused, paused, "paused already");
        c.halt(false);
        assert_eq!(c.midi.paused, None);
    }

    #[test]
    fn an_endless_knob_is_kept_as_one_and_the_page_stays_on_what_is_learned_again() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.with_create(|c, s| {
            let learn = |c: &mut Create, s: &mut State, strip: usize, cc: u8, sent: &[u8]| {
                c.learning = true;
                c.press(s, Cr::Fader(strip));
                sent.iter().for_each(|v| c.take_move(s, "Box", [0xb0, cc, *v]));
            };
            learn(c, s, 1, 40, &[1, 1, 1]);
            assert!(c.project.ties[0].contains("relative"), "{:?}", c.project.ties);
            let edits = c.project.clone();
            c.history.undo(&mut c.project);
            assert!(c.project.ties.is_empty(), "one step back forgets it");
            c.project = edits;
            learn(c, s, 2, 41, &[9]);
            c.midi.panel.tie = Some("do play".into());
            learn(c, s, 1, 42, &[9]);
            let want = Tie::Knob(ParamId::new(1, Slot::Strip, STRIP_GAIN)).key();
            assert_eq!(c.midi.panel.tie, Some(want));
        });
    }

    #[test]
    fn how_keys_work_is_kept() {
        let d = Desk {
            curve: 2,
            pads_open: true,
            recording: Recording { on_grid: false, replace: true },
            ..Desk::default()
        };
        let back = Desk::read(&d.ways());
        assert_eq!((back.curve, back.pads_open, back.recording, back.follow), (2, true, d.recording, false));
        assert_eq!(Desk::read("").recording, Recording::default());
        assert_eq!(Desk::read("curve=99").curve, 0);
    }

    #[test]
    fn a_take_replaces_what_it_plays_over_and_the_song_gets_a_clip_for_it() {
        let mut c = Create { recording: true, ..Create::default() };
        c.midi.recording = Recording { on_grid: true, replace: true };
        c.project.patterns[0].notes[4] = vec![Note::new(0, 24, 40, 90), Note::new(96, 24, 41, 90)];
        c.keep_take(4, Note::new(3, 50, 60, 100));
        c.keep_take(4, Note::new(1, 50, 64, 100));
        let got: Vec<_> = c.project.patterns[0].notes[4].iter().map(|n| (n.at, n.pitch)).collect();
        assert_eq!(got, [(96, 41), (0, 60), (0, 64)], "the note under it went, the take's own chord stays");
        // Over the song past its only clip: a clip of the pattern is put on that bar.
        c.song = true;
        c.midi.recording = Recording { on_grid: false, replace: false };
        c.keep_take(4, Note::new(384 + 100, 10, 62, 100));
        assert_eq!((c.project.clips.len(), c.project.clips[1].at, c.project.clips[1].track), (2, 16, 0));
        assert_eq!(c.project.patterns[0].notes[4].last().unwrap().at, 100);
        c.keep_take(4, Note::new(384 + 200, 10, 62, 100));
        assert_eq!(c.project.clips.len(), 2, "the next goes in the same clip");
        c.history.undo(&mut c.project);
        assert_eq!(c.project.patterns[0].notes[4].len(), 2, "one step back takes the whole take away");
    }
}
