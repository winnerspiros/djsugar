//! The Create view: a beat made from a channel rack of steps, a piano roll of notes, a playlist of clips over
//! bars and a mixer of strips, with the library and its stems to take sounds from. Played and exported offline.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use djsugar_controllers::learn::Learn;
use djsugar_studio::param::{ParamId, STRIP_GAIN, STRIP_PAN, STRIP_SEND, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{fade, hit};
use crate::create::live::Live;
use crate::create::midi;
use crate::create::render::{self, What};
use crate::create::tools::{self, FILLS, TOOLS};
use crate::create::{
    CHORDS, Clip, DRUMS, History, INSERTS, Kind, NAMES, Note, PPQ, Project, SCALES, STEP, Sound, WAVES, in_scale,
};
use crate::state::{Key, Mods, State, Target, View};
use crate::theme;

const TEXT: u32 = theme::TEXT;
const DIM: u32 = theme::DIM;
/// Create's own accent: caramel.
const SUGAR: u32 = rgb(0xffb35c);
const ON_SUGAR: u32 = rgb(0x24170a);
const LABEL: Style = Style::new(10.0, Weight::Bold, DIM);
const BODY: Style = Style::new(12.0, Weight::Regular, TEXT);
const SMALL: Style = Style::new(9.0, Weight::Regular, DIM);
/// A touch target's least side.
const TOUCH: f32 = 48.0;
const SECTIONS: [&str; 5] = ["RACK", "PIANO", "SONG", "MIXER", "BROWSE"];
const RACK: u8 = 0;
const PIANO: u8 = 1;
const SONG: u8 = 2;
const MIXER: u8 = 3;
const BROWSE: u8 = 4;
/// Wider than this, the browser keeps a column of its own.
const WIDE: f32 = 1000.0;
const ROW: f32 = 48.0;
const KEY_ROW: f32 = 16.0;
const LOW: u8 = 24;
const HIGH: u8 = 108;
const SNAPS: [(&str, u32); 4] = [("1/16", STEP), ("1/8", STEP * 2), ("1/4", PPQ), ("1/32", STEP / 2)];
const SIGS: [(u8, u8); 5] = [(4, 4), (3, 4), (6, 8), (7, 8), (5, 4)];
const PLACE: [&str; 3] = ["Pattern", "Audio", "Automation"];
/// The shapes an automation clip is drawn in.
const RAMPS: [(&str, &[(f32, f32)]); 4] = [
    ("Rise", &[(0.0, 0.1), (1.0, 1.0)]),
    ("Fall", &[(0.0, 1.0), (1.0, 0.1)]),
    ("Dip", &[(0.0, 1.0), (0.5, 0.2), (1.0, 1.0)]),
    ("Swell", &[(0.0, 0.2), (0.5, 1.0), (1.0, 0.2)]),
];
/// The computer keys played as a piano from C, for step input.
const PLAY_KEYS: &str = "zsxdcvgbhnjm";
const BROWSE_TABS: [&str; 3] = ["SOUNDS", "LIBRARY", "STEMS"];
const STEM_NAMES: [&str; 4] = ["drums", "bass", "other", "vocals"];

/// What a press in Create touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cr {
    Play,
    /// Keys played on a MIDI keyboard go into the pattern.
    Record,
    /// The next knob touched is bound to the next control moved on a MIDI keyboard.
    Learn,
    Mode,
    Tempo(i8),
    Sig,
    Undo,
    Redo,
    Save,
    Open,
    Export,
    /// The file Export writes: WAV, FLAC or Opus.
    Format,
    Section(u8),
    Pattern(i8),
    NewPattern,
    ClonePattern,
    Channel(usize),
    Mute(usize),
    Volume(usize),
    Route(usize),
    Step(usize, u16),
    RemoveChannel,
    Length,
    /// The next page of steps, when they do not all fit.
    Page,
    Grid,
    Velocity,
    Snap,
    Chord,
    Root,
    Scale,
    Slide,
    Ghost,
    Delete,
    Lane,
    Place,
    Ramp,
    Fader(usize),
    Pan(usize),
    StripMute(usize),
    /// An insert's slot: opens its knobs.
    Insert(usize, u8),
    /// In the open insert: its effect stepped on, a knob turned, the panel closed.
    InsertKind,
    Knob(u8),
    InsertClose,
    Send(usize),
    NewStrip,
    BrowseTab(u8),
    Item(usize),
    AddChannel,
    AddClip,
    /// The note tools row in place of the drawing tools, and back.
    NoteTools,
    Tool(u8),
    ToScale,
    Fill(u8),
    SplitClip,
    CopyClip,
    MidiOut,
    MidiIn,
}

/// Something held and moved.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// A note, by its place in the channel's notes, the ticks and rows from where it was taken, and whether
    /// its end is pulled.
    Note {
        i: usize,
        at: u32,
        pitch: u8,
        len: u32,
        end: bool,
        fresh: bool,
    },
    Clip {
        i: usize,
        at: u32,
        track: usize,
        len: u32,
        end: bool,
        fresh: bool,
    },
    Step {
        fresh: bool,
        vel: u8,
    },
    Level(f32),
    /// Points drawn on an automation clip, by its place.
    Draw(usize),
}

/// What the piano roll and the playlist were last drawn as, to turn a touch into ticks and rows.
#[derive(Clone, Copy, Debug, Default)]
struct Grid {
    r: Rect,
    /// Pixels to a step.
    px: f32,
    /// Steps and rows scrolled off.
    x0: f32,
    y0: f32,
    row: f32,
}

impl Grid {
    fn step_at(&self, x: f32) -> f32 {
        (x - self.r.x) / self.px + self.x0
    }

    fn row_at(&self, y: f32) -> f32 {
        (y - self.r.y) / self.row + self.y0
    }
}

type Job = Arc<Mutex<Option<Result<PathBuf, String>>>>;

/// Create's own state, one field of `State`.
#[derive(Debug)]
pub struct Create {
    pub project: Project,
    history: History,
    section: u8,
    pattern: usize,
    channel: usize,
    song: bool,
    snap: usize,
    chord: usize,
    slide: bool,
    ghost: bool,
    place: usize,
    ramp: usize,
    note: Option<usize>,
    note_tools: bool,
    /// Notes copied, from the first one's start.
    copied: Vec<Note>,
    clip: Option<usize>,
    browse: u8,
    /// The insert whose knobs are open: its strip and slot.
    insert: Option<(usize, u8)>,
    /// Of [`render::FORMATS`].
    format: usize,
    picked: Option<(String, PathBuf)>,
    /// The library's stems as (name, file), found when the tab is opened.
    stems: Vec<(String, PathBuf)>,
    /// Where the step input puts its next note, in ticks.
    rec_at: u32,
    path: Option<PathBuf>,
    /// The export under way, and its answer.
    job: Option<Job>,
    /// The studio playing in the main mix, made at the first play.
    live: Option<Live>,
    recording: bool,
    /// MIDI learn's bindings, kept in the store; and whether a touch arms a knob.
    learn: Option<Learn>,
    learning: bool,
    tap: (f32, f32),
    grab: Option<Grab>,
    piano: Grid,
    lanes: Grid,
    scroll: [f32; 4],
    piano_x: f32,
    piano_y: f32,
    song_x: f32,
    song_px: f32,
    piano_px: f32,
    areas: [Rect; 4],
}

impl Default for Create {
    fn default() -> Self {
        Create {
            project: Project::default(),
            history: History::default(),
            section: RACK,
            pattern: 0,
            channel: 4,
            song: false,
            snap: 0,
            chord: 0,
            slide: false,
            ghost: true,
            place: 0,
            ramp: 0,
            note: None,
            note_tools: false,
            copied: Vec::new(),
            clip: None,
            browse: 0,
            insert: None,
            format: 0,
            picked: None,
            stems: Vec::new(),
            rec_at: 0,
            path: None,
            job: None,
            live: None,
            recording: false,
            learn: None,
            learning: false,
            tap: (0.0, 0.0),
            grab: None,
            piano: Grid::default(),
            lanes: Grid::default(),
            scroll: [0.0; 4],
            piano_x: 0.0,
            piano_y: 30.0,
            song_x: 0.0,
            song_px: 8.0,
            piano_px: 28.0,
            areas: [Rect::new(0.0, 0.0, 0.0, 0.0); 4],
        }
    }
}

/// Where MIDI learn's bindings are kept.
fn learn_file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-learn.txt"))
}

/// The sounds the browser offers before the library's own.
fn sounds() -> Vec<(String, Sound)> {
    let mut v: Vec<(String, Sound)> =
        DRUMS.iter().enumerate().map(|(i, d)| ((*d).to_owned(), Sound::Drum(i as u8))).collect();
    for (name, wave, attack, release) in
        [("Sub bass", 0, 2, 60), ("Saw lead", 1, 5, 120), ("Square pluck", 2, 1, 40), ("Soft pad", 3, 300, 600)]
    {
        v.push((name.to_owned(), Sound::Synth { wave, attack, release, glide: 80 }));
    }
    v.push(("808".to_owned(), Sound::Bass808));
    v
}

impl Create {
    /// Whether it changes while nothing is touched: a render under way or the playhead running.
    pub fn moving(&self) -> bool {
        self.job.is_some() || self.live.as_ref().is_some_and(Live::playing)
    }

    fn edit(&mut self) {
        self.history.keep(&self.project);
    }

    fn snap_ticks(&self) -> u32 {
        SNAPS[self.snap].1
    }

    fn notes(&mut self) -> Option<&mut Vec<Note>> {
        self.project.patterns.get_mut(self.pattern)?.notes.get_mut(self.channel)
    }

    fn clamp(&mut self) {
        let p = &self.project;
        self.pattern = self.pattern.min(p.patterns.len() - 1);
        self.channel = self.channel.min(p.channels.len() - 1);
        self.note = self.note.filter(|&i| p.patterns[self.pattern].notes[self.channel].len() > i);
        self.clip = self.clip.filter(|&i| i < p.clips.len());
    }

    /// The steps the playhead is at, while the studio plays.
    fn playhead(&self) -> Option<f32> {
        self.live.as_ref()?.step()
    }

    fn what(&self) -> What {
        if self.song { What::Song } else { What::Pattern(self.pattern) }
    }

    fn export(&mut self) {
        if self.job.is_some() {
            return;
        }
        let p = self.project.clone();
        let format = render::FORMATS[self.format];
        let job: Job = Arc::default();
        let put = job.clone();
        std::thread::spawn(move || {
            let dir = crate::prepare::mix::export::default_dir();
            let got = render::export(&p, What::Song, &dir, &p.name, format);
            if let Ok(mut g) = put.lock() {
                *g = Some(got);
            }
        });
        self.job = Some(job);
    }

    /// The knob a touch on `t` names for MIDI learn.
    fn learnable(&self, t: Cr) -> Option<ParamId> {
        Some(match t {
            Cr::Volume(c) => ParamId::new(c as u16, Slot::Source, 0),
            Cr::Fader(i) => ParamId::new(i as u16, Slot::Strip, STRIP_GAIN),
            Cr::Pan(i) => ParamId::new(i as u16, Slot::Strip, STRIP_PAN),
            Cr::Send(i) => ParamId::new(i as u16, Slot::Strip, STRIP_SEND),
            Cr::Knob(n) => {
                let (i, k) = self.insert?;
                ParamId::new(i as u16, Slot::Insert(k), n)
            }
            _ => return None,
        })
    }

    /// The bindings, read from the store the first time.
    fn learned(&mut self) -> &mut Learn {
        self.learn.get_or_insert_with(|| {
            let text = learn_file().and_then(|f| std::fs::read_to_string(f).ok());
            Learn::load(&text.unwrap_or_default())
        })
    }

    /// Turns learned knobs from what keyboards sent; a control bound while armed is kept in the store.
    fn take_moves(&mut self) {
        let Some(moved) = self.live.as_ref().map(Live::moved) else { return };
        for m in moved {
            let was = self.learned().armed().is_some();
            let set = self.learned().message(&m);
            if was && self.learned().armed().is_none() {
                self.learning = false;
                let text = self.learned().save();
                if let Some(f) = learn_file() {
                    let _ = std::fs::write(f, text);
                }
            }
            for (key, v) in set {
                if let Ok(id) = key.parse() {
                    self.project.set_learned(ParamId::unpack(id), v);
                }
            }
        }
    }

    /// Puts keys played on a MIDI keyboard into the pattern while recording: on the snap where the loop was, or
    /// stepped in one after another when stopped.
    fn take_keys(&mut self) {
        let Some(heard) = self.live.as_ref().map(Live::heard) else { return };
        if !self.recording || heard.is_empty() {
            return;
        }
        self.edit();
        let snap = self.snap_ticks().max(1);
        for (key, vel, at) in heard {
            let at = match at {
                Some(t) if !self.song => {
                    (t + snap / 2) / snap * snap % self.project.patterns[self.pattern].ticks().max(1)
                }
                Some(_) => continue,
                None => {
                    self.rec_at += snap;
                    self.rec_at - snap
                }
            };
            self.project.record(self.pattern, self.channel, key, vel, at);
        }
    }

    /// Plays or stops the studio in the main mix, beside whatever the decks play.
    fn play(&mut self, s: &mut State) {
        if let Some(live) = self.live.as_ref().filter(|l| l.playing()) {
            return live.stop();
        }
        let what = self.what();
        if self.start(s)
            && let Some(live) = &mut self.live
        {
            live.sync(&self.project, what);
            live.play();
        }
    }

    /// The studio in the main mix with keyboards playing it, made the first time.
    fn start(&mut self, s: &mut State) -> bool {
        if self.live.is_none() {
            let (live, voice) = Live::start(&self.project, self.what(), s.out_rate as f32);
            if !s.set_voice(Some(voice)) {
                say(s, "The sound is not running".into());
                return false;
            }
            if let Some(d) = &s.desk {
                d.set_note_sink(Some(live.sink()));
            }
            self.live = Some(live);
        }
        true
    }

    /// Keeps the studio playing the project as edited, and takes a finished export: told of and looked for.
    fn refresh(&mut self, s: &mut State) {
        self.clamp();
        self.take_moves();
        self.take_keys();
        let what = self.what();
        if let Some(live) = &mut self.live {
            live.sync(&self.project, what);
            live.aim(self.channel);
        }
        let Some(job) = &self.job else { return };
        let Some(got) = job.lock().ok().and_then(|mut g| g.take()) else { return };
        self.job = None;
        match got {
            Ok(path) => {
                crate::log::note(&format!("Create exported {}", path.display()));
                say(s, format!("Saved {} to the library", path.file_name().unwrap_or_default().to_string_lossy()));
                s.scan();
            }
            Err(e) => say(s, e),
        }
    }

    fn save(&mut self, s: &mut State) {
        let Some(dir) = crate::create::projects_dir() else {
            return say(s, "There is nowhere to keep projects".into());
        };
        let path = self.path.clone().unwrap_or_else(|| {
            let name: String =
                self.project.name.chars().map(|c| if c.is_alphanumeric() || c == ' ' { c } else { '_' }).collect();
            dir.join(format!("{name}.json"))
        });
        match self.project.save(&path) {
            Ok(()) => {
                say(s, format!("Saved {}", self.project.name));
                self.path = Some(path);
            }
            Err(e) => say(s, format!("Could not save: {e}")),
        }
    }

    /// Opens the kept project after the one open, newest first.
    fn open(&mut self, s: &mut State) {
        let mut kept: Vec<(std::time::SystemTime, PathBuf)> = crate::create::projects_dir()
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
            .collect();
        kept.sort_by_key(|k| std::cmp::Reverse(k.0));
        let at = self.path.as_ref().and_then(|p| kept.iter().position(|k| &k.1 == p)).map_or(0, |i| i + 1);
        let Some((_, path)) = kept.get(at % kept.len().max(1)).cloned() else {
            return say(s, "No projects are kept yet: Save keeps this one".into());
        };
        match crate::create::Project::load(&path) {
            Some(p) => {
                self.edit();
                self.project = p;
                self.path = Some(path);
                self.clamp();
                say(s, format!("Opened {}", self.project.name));
            }
            None => say(s, format!("{} is not a project", path.display())),
        }
    }

    fn press(&mut self, s: &mut State, t: Cr) {
        self.refresh(s);
        let tap = self.tap;
        self.grab = None;
        if self.learning
            && let Some(id) = self.learnable(t)
        {
            self.learned().arm(&id.pack().to_string());
            return;
        }
        match t {
            Cr::Play => self.play(s),
            Cr::Record => {
                self.recording = !self.recording;
                self.start(s);
            }
            Cr::Learn => {
                self.learning = !self.learning;
                self.learned().cancel();
                self.start(s);
            }
            Cr::Mode => self.song = !self.song,
            Cr::Tempo(by) => {
                self.edit();
                self.project.bpm = (self.project.bpm + f32::from(by)).clamp(40.0, 240.0).round();
            }
            Cr::Sig => {
                self.edit();
                let at = SIGS.iter().position(|&g| g == self.project.sig).map_or(0, |i| i + 1);
                self.project.sig = SIGS[at % SIGS.len()];
            }
            Cr::Undo => {
                self.history.undo(&mut self.project);
                self.note = None;
            }
            Cr::Redo => {
                self.history.redo(&mut self.project);
            }
            Cr::Save => self.save(s),
            Cr::Open => self.open(s),
            Cr::Export => self.export(),
            Cr::Format => self.format = (self.format + 1) % render::FORMATS.len(),
            Cr::Section(n) => {
                self.section = n;
                if n == BROWSE {
                    self.find_stems(s);
                }
            }
            Cr::BrowseTab(n) => {
                self.browse = n;
                self.scroll[3] = 0.0;
                self.find_stems(s);
            }
            Cr::Pattern(by) => {
                let n = self.project.patterns.len() as isize;
                self.pattern = (self.pattern as isize + by as isize).rem_euclid(n) as usize;
                self.note = None;
            }
            Cr::NewPattern => {
                self.edit();
                self.pattern = self.project.add_pattern();
            }
            Cr::ClonePattern => {
                self.edit();
                self.pattern = self.project.clone_pattern(self.pattern);
            }
            Cr::Channel(c) => {
                self.channel = c;
                self.note = None;
                self.grab = Some(Grab::Level(self.scroll[0]));
            }
            Cr::Mute(c) => {
                self.edit();
                self.project.channels[c].mute ^= true;
            }
            Cr::Route(c) => {
                self.edit();
                let n = self.project.strips.len();
                let ch = &mut self.project.channels[c];
                ch.strip = (ch.strip + 1) % n;
            }
            Cr::Volume(c) => {
                self.edit();
                self.grab = Some(Grab::Level(self.project.channels[c].volume));
            }
            Cr::Fader(i) => {
                self.edit();
                self.grab = Some(Grab::Level(self.project.strips[i].volume));
            }
            Cr::Pan(i) => {
                self.edit();
                self.grab = Some(Grab::Level(self.project.strips[i].pan));
            }
            Cr::Insert(i, k) => self.insert = Some((i, k)),
            Cr::InsertKind => {
                if let Some((i, k)) = self.insert {
                    self.edit();
                    let ins = &mut self.project.strips[i].inserts[usize::from(k)];
                    *ins = crate::create::Insert::new((ins.kind + 1) % INSERTS.len() as u8);
                }
            }
            Cr::Knob(n) => {
                if let Some((i, k)) = self.insert {
                    self.edit();
                    self.grab = Some(Grab::Level(self.project.strips[i].inserts[usize::from(k)].knobs[usize::from(n)]));
                }
            }
            Cr::InsertClose => self.insert = None,
            Cr::Send(i) => {
                self.edit();
                self.grab = Some(Grab::Level(self.project.strips[i].send.map_or(0.5, |s| s.1)));
            }
            Cr::StripMute(i) => {
                self.edit();
                self.project.strips[i].mute ^= true;
            }
            Cr::NewStrip => {
                self.edit();
                let n = self.project.strips.len();
                self.project
                    .strips
                    .push(crate::create::Strip { name: format!("Bus {n}"), ..self.project.strips[0].clone() });
                self.project.strips[n].send = None;
            }
            Cr::Step(c, k) => {
                self.edit();
                let step = &mut self.project.patterns[self.pattern].steps[c][usize::from(k)];
                let fresh = *step == 0;
                if fresh {
                    *step = 100;
                }
                self.channel = c;
                self.grab = Some(Grab::Step { fresh, vel: *step });
            }
            Cr::RemoveChannel => {
                self.edit();
                self.project.remove_channel(self.channel);
                self.clamp();
            }
            Cr::Page => self.scroll[1] += 1.0,
            Cr::Length => {
                self.edit();
                let pat = &mut self.project.patterns[self.pattern];
                pat.len = match pat.len {
                    16 => 32,
                    32 => 64,
                    _ => 16,
                };
                for st in &mut pat.steps {
                    st.resize(pat.len as usize, 0);
                }
            }
            Cr::Grid => self.grid_press(tap),
            Cr::Velocity => {
                self.edit();
                self.velocity_at(tap);
            }
            Cr::Snap => self.snap = (self.snap + 1) % SNAPS.len(),
            Cr::Chord => self.chord = (self.chord + 1) % CHORDS.len(),
            Cr::Root => {
                self.edit();
                self.project.root = (self.project.root + 1) % 12;
            }
            Cr::Scale => {
                self.edit();
                self.project.scale = (self.project.scale + 1) % SCALES.len();
            }
            Cr::Slide => {
                self.slide ^= true;
                if let Some(i) = self.note {
                    self.edit();
                    let slide = self.slide;
                    if let Some(n) = self.notes().and_then(|n| n.get_mut(i)) {
                        n.slide = slide;
                    }
                }
            }
            Cr::Ghost => self.ghost ^= true,
            Cr::Delete => self.delete(),
            Cr::NoteTools => self.note_tools ^= true,
            Cr::SplitClip => self.split_clip(),
            Cr::CopyClip => {
                if let Some(i) = self.clip {
                    self.edit();
                    let c = self.project.clips[i].clone();
                    self.project.clips.push(Clip { at: c.at + c.len, ..c });
                    self.clip = Some(self.project.clips.len() - 1);
                }
            }
            Cr::MidiOut => self.midi_out(s),
            Cr::MidiIn => self.midi_in(s),
            Cr::Tool(k) => self.tool(usize::from(k)),
            Cr::ToScale => {
                self.edit();
                let (root, scale, picked) = (self.project.root, self.project.scale, self.note);
                if let Some(n) = self.notes() {
                    tools::to_scale(n, picked, root, scale);
                }
            }
            Cr::Fill(k) => {
                self.edit();
                let (pat, ch) = (self.pattern, self.channel);
                if let Some(steps) = self.project.patterns[pat].steps.get_mut(ch) {
                    tools::fill(steps, FILLS[usize::from(k) % FILLS.len()].1);
                }
            }
            Cr::Lane => self.lane_press(tap),
            Cr::Place => self.place = (self.place + 1) % PLACE.len(),
            Cr::Ramp => {
                self.ramp = (self.ramp + 1) % RAMPS.len();
                let ramp = self.ramp;
                if let Some(i) = self.clip {
                    self.edit();
                    if let Kind::Automation { points, .. } = &mut self.project.clips[i].kind {
                        *points = RAMPS[ramp].1.to_vec();
                    }
                }
            }
            Cr::Item(i) => {
                self.item(i);
                self.grab = Some(Grab::Level(self.scroll[3]));
            }
            Cr::AddChannel => {
                if let Some((name, path)) = self.picked.clone() {
                    self.edit();
                    self.channel = self.project.add_channel(&name, Sound::Sample(path));
                    self.section = RACK;
                }
            }
            Cr::AddClip => {
                if self.picked.is_some() {
                    self.place = 1;
                    self.section = SONG;
                }
            }
        }
        self.clamp();
    }

    /// Cuts the picked clip in two on the bar nearest its middle; automation keeps its points per half.
    fn split_clip(&mut self) {
        let Some(i) = self.clip else { return };
        let bar = self.project.bar_steps().max(1);
        let c = self.project.clips[i].clone();
        if c.len < 2 {
            return;
        }
        let cut = ((c.len / 2 + bar / 2) / bar * bar).clamp(1, c.len - 1);
        self.edit();
        let mut tail = Clip { at: c.at + cut, len: c.len - cut, ..c.clone() };
        if let Kind::Automation { points, .. } = &mut tail.kind {
            let f = cut as f32 / c.len as f32;
            *points = points.iter().filter(|q| q.0 >= f).map(|q| ((q.0 - f) / (1.0 - f), q.1)).collect();
            if points.is_empty() {
                points.push((0.0, 0.5));
            }
        }
        self.project.clips[i].len = cut;
        self.project.clips.push(tail);
    }

    /// Writes the song as a MIDI file beside the exports.
    fn midi_out(&mut self, s: &mut State) {
        let dir = crate::prepare::mix::export::default_dir();
        let path = dir.join(format!("{}.mid", self.project.name));
        let put = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, midi::write(&self.project)));
        match put {
            Ok(()) => say(s, format!("Wrote {}", path.display())),
            Err(e) => say(s, format!("Could not write the MIDI file: {e}")),
        }
    }

    /// Reads the newest MIDI file among the projects and exports into a new pattern.
    fn midi_in(&mut self, s: &mut State) {
        let dirs = crate::create::projects_dir().into_iter().chain([crate::prepare::mix::export::default_dir()]);
        let newest = dirs
            .filter_map(|d| std::fs::read_dir(d).ok())
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("mid") || x == "midi"))
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH))
            .map(|e| e.path());
        let Some(path) = newest else {
            return say(s, "No MIDI files: put one in the projects folder".into());
        };
        let before = self.project.clone();
        match std::fs::read(&path).ok().and_then(|b| midi::import(&mut self.project, &b)) {
            Some(pat) => {
                self.history.keep(&before);
                self.pattern = pat;
                say(s, format!("Read {} into {}", path.display(), self.project.patterns[pat].name));
            }
            None => say(s, format!("{} is not a MIDI file", path.display())),
        }
    }

    /// Runs the note tool `k` of [`TOOLS`] on the open channel's notes.
    fn tool(&mut self, k: usize) {
        self.edit();
        let (grid, picked, tool) = (self.snap_ticks(), self.note, TOOLS[k % TOOLS.len()].1);
        if let Some(n) = self.notes() {
            let now = tools::apply(tool, n, picked, grid);
            self.note = now;
        }
        self.clamp();
    }

    /// Copies the picked note, or all of the channel's, to put down again at the step input.
    fn copy(&mut self, cut: bool) {
        let picked = self.note;
        let Some(n) = self.notes() else { return };
        let mut v: Vec<Note> = match picked {
            Some(i) if i < n.len() => vec![n[i]],
            _ => n.clone(),
        };
        let from = v.iter().map(|n| n.at).min().unwrap_or(0);
        for n in &mut v {
            n.at -= from;
        }
        self.copied = v;
        if cut {
            self.edit();
            match picked {
                Some(_) => self.delete(),
                None => {
                    if let Some(n) = self.notes() {
                        n.clear();
                    }
                }
            }
        }
    }

    fn paste(&mut self) {
        if self.copied.is_empty() {
            return;
        }
        self.edit();
        let (at, v) = (self.rec_at, self.copied.clone());
        let len = v.iter().map(|n| n.at + n.len).max().unwrap_or(0);
        if let Some(n) = self.notes() {
            n.extend(v.into_iter().map(|x| Note { at: x.at + at, ..x }));
        }
        self.rec_at = at + len;
        self.note = None;
    }

    fn item(&mut self, i: usize) {
        match self.browse {
            0 => {
                if let Some((name, sound)) = sounds().into_iter().nth(i) {
                    self.edit();
                    self.channel = self.project.add_channel(&name, sound);
                }
            }
            1 => {}
            _ => self.picked = self.stems.get(i).cloned(),
        }
    }

    fn pick_entry(&mut self, s: &State, i: usize) {
        let e = s.entries.iter().filter(|e| e.path().is_some()).nth(i);
        self.picked = e.and_then(|e| Some((e.title.to_string(), e.path()?.to_owned())));
    }

    fn find_stems(&mut self, s: &State) {
        if self.browse != 2 {
            return;
        }
        self.stems = s
            .entries
            .iter()
            .filter_map(|e| {
                let p = e.path()?;
                match djsugar_engine::stems::find(p)? {
                    djsugar_engine::stems::StemSource::Files(f) => Some((e.title.to_string(), f)),
                    djsugar_engine::stems::StemSource::NiStem(_) => None,
                }
            })
            .flat_map(|(t, f)| {
                f.into_iter().zip(STEM_NAMES).map(move |(p, n)| (format!("{t} - {n}"), p)).collect::<Vec<_>>()
            })
            .collect();
    }

    fn delete(&mut self) {
        if self.section == SONG {
            if let Some(i) = self.clip.take() {
                self.edit();
                self.project.clips.remove(i);
            }
        } else if let Some(i) = self.note.take() {
            self.edit();
            if let Some(n) = self.notes() {
                n.remove(i);
            }
        }
    }

    fn grid_press(&mut self, (x, y): (f32, f32)) {
        let g = self.piano;
        let tick = (g.step_at(x) * STEP as f32).max(0.0) as u32;
        let pitch = (f32::from(HIGH) - g.row_at(y)).clamp(f32::from(LOW), f32::from(HIGH)) as u8;
        let Some(notes) = self.project.patterns.get(self.pattern).and_then(|p| p.notes.get(self.channel)).cloned()
        else {
            return;
        };
        self.edit();
        let found = notes.iter().position(|n| n.pitch == pitch && tick >= n.at && tick < n.at + n.len);
        if let Some(i) = found {
            let n = notes[i];
            let end_x = g.r.x + ((n.at + n.len) as f32 / STEP as f32 - g.x0) * g.px;
            let fresh = self.note != Some(i);
            self.note = Some(i);
            self.slide = n.slide;
            self.grab = Some(Grab::Note { i, at: n.at, pitch: n.pitch, len: n.len, end: end_x - x < 12.0, fresh });
            return;
        }
        let snap = self.snap_ticks();
        let at = tick / snap * snap;
        let len = self.note.and_then(|i| notes.get(i)).map_or(snap.max(STEP), |n| n.len);
        let slide = self.slide;
        let chord = CHORDS[self.chord].1;
        let Some(notes) = self.notes() else { return };
        let i = notes.len();
        for &up in chord {
            let p = pitch.saturating_add(up).min(127);
            notes.push(Note { at, len, pitch: p, vel: 100, slide });
        }
        self.note = Some(i);
        self.grab = Some(Grab::Note { i, at, pitch, len, end: false, fresh: true });
    }

    fn velocity_at(&mut self, (x, y): (f32, f32)) {
        let g = self.piano;
        let r = self.areas[1];
        let tick = (g.step_at(x) * STEP as f32).max(0.0) as u32;
        let vel = ((1.0 - (y - r.y) / r.h.max(1.0)) * 127.0).clamp(1.0, 127.0) as u8;
        let snap = self.snap_ticks();
        if let Some(notes) = self.notes() {
            for n in notes.iter_mut().filter(|n| n.at.abs_diff(tick) < snap) {
                n.vel = vel;
            }
        }
    }

    fn lane_press(&mut self, (x, y): (f32, f32)) {
        let g = self.lanes;
        let step = g.step_at(x).max(0.0) as u32;
        let track = g.row_at(y).max(0.0) as usize;
        let found = self.project.clips.iter().position(|c| c.track == track && step >= c.at && step < c.at + c.len);
        self.edit();
        if let Some(i) = found {
            let c = &self.project.clips[i];
            let end_x = g.r.x + ((c.at + c.len) as f32 - g.x0) * g.px;
            // A chosen automation clip is drawn on: each touch puts a point, a drag a line of them.
            if self.clip == Some(i) && matches!(c.kind, Kind::Automation { .. }) && end_x - x >= 12.0 {
                self.grab = Some(Grab::Draw(i));
                return self.draw_point(i, (x, y));
            }
            let fresh = self.clip != Some(i);
            self.clip = Some(i);
            self.grab = Some(Grab::Clip { i, at: c.at, track: c.track, len: c.len, end: end_x - x < 12.0, fresh });
            return;
        }
        let bar = self.project.bar_steps();
        let at = step / bar * bar;
        let p = &self.project;
        let clip = match self.place {
            0 => Clip { track, at, len: p.patterns[self.pattern].ticks() / STEP, kind: Kind::Pattern(self.pattern) },
            1 => {
                let Some((_, path)) = self.picked.clone() else { return };
                let secs = sugar_decode::seconds(&path).unwrap_or(8.0);
                let len = ((secs / p.seconds_per_step()) as u32).max(1);
                Clip { track, at, len, kind: Kind::Audio(path) }
            }
            _ => {
                let strip = p.channels[self.channel].strip;
                Clip { track, at, len: bar * 4, kind: Kind::Automation { strip, points: RAMPS[self.ramp].1.to_vec() } }
            }
        };
        self.project.clips.push(clip);
        self.clip = Some(self.project.clips.len() - 1);
        self.grab = None;
    }

    /// A point of the automation clip `i` put under (x, y), replacing those close beside it.
    fn draw_point(&mut self, i: usize, (x, y): (f32, f32)) {
        let g = self.lanes;
        let Some(c) = self.project.clips.get_mut(i) else { return };
        let share = ((g.step_at(x) - c.at as f32) / c.len.max(1) as f32).clamp(0.0, 1.0);
        let top = g.r.y + c.track as f32 * g.row - g.y0 * g.row + 3.0;
        let h = g.row - 6.0;
        let level = ((top + h - y) / (h - 6.0)).clamp(0.0, 1.0);
        let Kind::Automation { points, .. } = &mut c.kind else { return };
        let near = 1.0 / c.len.max(1) as f32;
        points.retain(|q| (q.0 - share).abs() > near);
        let at = points.partition_point(|q| q.0 < share);
        points.insert(at, (share, level));
    }

    fn drag(&mut self, t: Cr, x: f32, y: f32) {
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        let level = |v: f32, by: f32, lo: f32| (v + by).clamp(lo, 1.0);
        match (t, self.grab) {
            (Cr::Volume(c), Some(Grab::Level(v))) => self.project.channels[c].volume = level(v, dx / 80.0, 0.0),
            (Cr::Fader(i), Some(Grab::Level(v))) => self.project.strips[i].volume = level(v, -dy / 140.0, 0.0),
            (Cr::Pan(i), Some(Grab::Level(v))) => self.project.strips[i].pan = level(v, dx / 60.0, -1.0),
            (Cr::Knob(n), Some(Grab::Level(v))) => {
                if let Some((i, k)) = self.insert {
                    self.project.strips[i].inserts[usize::from(k)].knobs[usize::from(n)] = level(v, dx / 240.0, 0.0);
                }
            }
            (Cr::Lane, Some(Grab::Draw(i))) => self.draw_point(i, (x, y)),
            (Cr::Send(i), Some(Grab::Level(v))) => {
                if let Some(send) = &mut self.project.strips[i].send {
                    send.1 = level(v, dx / 80.0, 0.0);
                }
            }
            (Cr::Step(c, k), Some(Grab::Step { vel, .. })) => {
                let v = (f32::from(vel) - dy).clamp(1.0, 127.0) as u8;
                self.project.patterns[self.pattern].steps[c][usize::from(k)] = v;
            }
            (Cr::Velocity, _) => self.velocity_at((x, y)),
            (Cr::Grid, Some(Grab::Note { i, at, pitch, len, end, .. })) => {
                let (g, snap) = (self.piano, self.snap_ticks() as f32);
                let by = ((dx / g.px * STEP as f32) / snap).round() * snap;
                let rows = (-dy / g.row).round() as i32;
                if let Some(n) = self.notes().and_then(|n| n.get_mut(i)) {
                    if end {
                        n.len = (len as f32 + by).max(snap) as u32;
                    } else {
                        n.at = (at as f32 + by).max(0.0) as u32;
                        n.pitch = (i32::from(pitch) + rows).clamp(i32::from(LOW), i32::from(HIGH)) as u8;
                    }
                }
            }
            (Cr::Lane, Some(Grab::Clip { i, at, track, len, end, .. })) => {
                let g = self.lanes;
                let beat = (self.project.bar_steps() / 4).max(1) as f32;
                let by = (dx / g.px / beat).round() * beat;
                let c = &mut self.project.clips[i];
                if end {
                    c.len = (len as f32 + by).max(beat) as u32;
                } else {
                    c.at = (at as f32 + by).max(0.0) as u32;
                    c.track = (track as f32 + (dy / g.row).round()).max(0.0) as usize;
                }
            }
            (Cr::Item(_), Some(Grab::Level(from))) => self.scroll[3] = (from - dy).max(0.0),
            (Cr::Step(..) | Cr::Channel(_) | Cr::Mute(_), Some(Grab::Level(from))) => {
                self.scroll[0] = (from - dy).max(0.0);
            }
            _ => {}
        }
    }

    /// A finger lifted: a tap on what was already chosen takes it away, a tap on a mixer control steps it.
    fn release(&mut self, s: &State, t: Cr, at: (f32, f32)) -> bool {
        let still = (at.0 - self.tap.0).hypot(at.1 - self.tap.1) < 6.0;
        let grab = self.grab.take();
        if !still {
            return grab.is_some();
        }
        match (t, grab) {
            (Cr::Grid, Some(Grab::Note { fresh: false, end: false, .. })) => self.delete(),
            (Cr::Lane, Some(Grab::Clip { fresh: false, end: false, .. })) => self.delete(),
            (Cr::Step(c, k), Some(Grab::Step { fresh: false, .. })) => {
                self.project.patterns[self.pattern].steps[c][usize::from(k)] = 0;
            }
            (Cr::Send(i), _) => {
                // Sends go to the strips after this one, then none.
                let n = self.project.strips.len();
                let st = &mut self.project.strips[i];
                let next = st.send.map_or(i + 1, |(to, _)| to + 1);
                st.send = (i > 0 && next < n).then_some((next, st.send.map_or(0.5, |s| s.1)));
            }
            (Cr::Item(i), _) if self.browse == 1 => self.pick_entry(s, i),
            _ => {}
        }
        self.clamp();
        true
    }

    fn key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        match key {
            Key::Space => self.press(s, Cr::Play),
            Key::Char('z') if m.ctrl && m.shift => self.press(s, Cr::Redo),
            Key::Char('z') if m.ctrl => self.press(s, Cr::Undo),
            Key::Char('y') if m.ctrl => self.press(s, Cr::Redo),
            Key::Char('s') if m.ctrl => self.save(s),
            Key::Char('c') if m.ctrl && self.section == PIANO => self.copy(false),
            Key::Char('x') if m.ctrl && self.section == PIANO => self.copy(true),
            Key::Char('v') if m.ctrl && self.section == PIANO => self.paste(),
            Key::Char('q') if m.ctrl && self.section == PIANO => self.tool(tool_of(tools::Tool::Quantize)),
            Key::Char('b') if m.ctrl && self.section == PIANO => self.tool(tool_of(tools::Tool::Duplicate)),
            Key::Up | Key::Down if (m.shift || m.ctrl) && self.section == PIANO => {
                let tool = match (key, m.ctrl) {
                    (Key::Up, true) => tools::Tool::Up12,
                    (Key::Up, false) => tools::Tool::Up1,
                    (_, true) => tools::Tool::Down12,
                    _ => tools::Tool::Down1,
                };
                self.tool(tool_of(tool));
            }
            Key::Escape if self.section == PIANO => self.note = None,
            Key::Delete | Key::Backspace => self.delete(),
            Key::Left => self.rec_at = self.rec_at.saturating_sub(self.snap_ticks()),
            Key::Right => self.rec_at += self.snap_ticks(),
            Key::Char(c @ '1'..='5') if !m.ctrl => self.section = c as u8 - b'1',
            Key::Char(c) if !m.ctrl && !m.alt && self.section == PIANO => {
                let Some(k) = PLAY_KEYS.find(c) else { return false };
                self.edit();
                self.project.record(self.pattern, self.channel, 60 + k as u8, 100, self.rec_at);
                self.rec_at += self.snap_ticks();
            }
            _ => return false,
        }
        self.clamp();
        true
    }

    fn wheel(&mut self, x: f32, y: f32, dy: f32, ctrl: bool) -> bool {
        let Some(n) = self.areas.iter().position(|a| a.hit(x, y)) else { return false };
        match (n, ctrl) {
            (1, true) => self.piano_px = (self.piano_px * if dy > 0.0 { 1.1 } else { 0.9 }).clamp(8.0, 80.0),
            (1, false) => self.piano_y = (self.piano_y - dy / KEY_ROW).clamp(0.0, f32::from(HIGH - LOW)),
            (2, true) => self.song_px = (self.song_px * if dy > 0.0 { 1.1 } else { 0.9 }).clamp(2.0, 40.0),
            (2, false) => self.song_x = (self.song_x - dy / self.song_px).max(0.0),
            _ => self.scroll[n] = (self.scroll[n] - dy).max(0.0),
        }
        true
    }

    fn paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
        self.areas = [Rect::new(0.0, 0.0, 0.0, 0.0); 4];
        let head = self.transport(p, s, r);
        let mut y = r.y + head;
        // The sections; wide, the browser stands in its own column and leaves the control.
        let wide = r.w >= WIDE;
        let shown = if wide { 4 } else { 5 };
        if wide && self.section == BROWSE {
            self.section = RACK;
        }
        let mut x = r.x + 8.0;
        for (n, name) in SECTIONS.iter().take(shown).enumerate() {
            let w = (p.text_width(LABEL, name) + 24.0).max(TOUCH + 12.0);
            chip(p, s, Rect::new(x, y + 2.0, w, 36.0), name, self.section == n as u8, Cr::Section(n as u8));
            x += w + 6.0;
        }
        y += 42.0;
        let mut body = Rect::new(r.x, y, r.w, r.y + r.h - y);
        if wide {
            let bw = (r.w * 0.22).clamp(240.0, 320.0);
            self.browser(p, s, Rect::new(r.x, y, bw, body.h));
            p.rect(r.x + bw, y, 1.0, body.h, 0.0, theme::SEPARATOR);
            body = Rect::new(r.x + bw + 1.0, y, r.w - bw - 1.0, body.h);
        }
        match self.section {
            RACK => self.rack(p, s, body),
            PIANO => self.piano_roll(p, s, body),
            SONG => self.playlist(p, s, body),
            MIXER => self.mixer(p, s, body),
            _ => self.browser(p, s, body),
        }
    }

    /// The transport and project bar; returns its height.
    fn transport(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let h = 56.0;
        p.rect(r.x, r.y, r.w, h, 0.0, theme::CONTROL);
        let (mut x, y) = (r.x + 8.0, r.y + 4.0);
        let playing = self.playhead().is_some();
        let b = Rect::new(x, y, TOUCH, TOUCH);
        let fill = if playing { SUGAR } else { theme::RAISED };
        p.rect(b.x, b.y, b.w, b.h, 8.0, fill);
        let ink = if playing { ON_SUGAR } else { TEXT };
        if playing {
            p.rect(b.x + 15.0, b.y + 17.0, 14.0, 14.0, 2.0, ink);
        } else {
            p.tri([(b.x + 18.0, b.y + 15.0), (b.x + 18.0, b.y + 33.0), (b.x + 33.0, b.y + 24.0)], 1.0, ink);
        }
        hit(s, b, Target::Create(Cr::Play));
        x += TOUCH + 6.0;
        x = chip(p, s, Rect::new(x, y, 52.0, TOUCH), "REC", self.recording, Cr::Record) + 6.0;
        let armed = self.learn.as_ref().is_some_and(|l| l.armed().is_some());
        let learn = if armed { "MOVE" } else { "LEARN" };
        x = chip(p, s, Rect::new(x, y, 64.0, TOUCH), learn, self.learning, Cr::Learn) + 6.0;
        x = chip(p, s, Rect::new(x, y, 64.0, TOUCH), if self.song { "SONG" } else { "PAT" }, self.song, Cr::Mode) + 6.0;
        x = chip(p, s, Rect::new(x, y, TOUCH, TOUCH), "-", false, Cr::Tempo(-1));
        let bpm = format!("{:.0}", self.project.bpm);
        theme::centred(p, Rect::new(x, y, 46.0, 24.0), BODY, &bpm);
        theme::centred(p, Rect::new(x, y + 20.0, 46.0, 18.0), SMALL, "BPM");
        x += 46.0;
        x = chip(p, s, Rect::new(x, y, TOUCH, TOUCH), "+", false, Cr::Tempo(1)) + 6.0;
        let sig = format!("{}/{}", self.project.sig.0, self.project.sig.1);
        x = chip(p, s, Rect::new(x, y, 52.0, TOUCH), &sig, false, Cr::Sig) + 6.0;
        if let Some(at) = self.playhead() {
            let bar = self.project.bar_steps() as f32;
            let t = format!("{}.{}", (at / bar) as u32 + 1, (at % bar / 4.0) as u32 + 1);
            p.text(x, y + 25.0, Style { colour: SUGAR, ..BODY }, &t);
        }
        let export = if self.job.is_some() { "..." } else { "EXPORT" };
        let own = [
            ("UNDO", Cr::Undo),
            ("REDO", Cr::Redo),
            ("SAVE", Cr::Save),
            ("OPEN", Cr::Open),
            (render::FORMATS[self.format].label(), Cr::Format),
            (export, Cr::Export),
        ];
        let widths: Vec<f32> = own.iter().map(|(l, _)| (p.text_width(LABEL, l) + 20.0).max(TOUCH)).collect();
        let all: f32 = widths.iter().sum::<f32>() + 6.0 * own.len() as f32;
        // From the right of the transport: Create is laid out for a landscape phone and up.
        let (mut bx, by, name_to) = (r.x + r.w - all, y, r.x + r.w - all);
        let name_from = x + 50.0;
        for ((label, t), w) in own.into_iter().zip(widths) {
            chip(p, s, Rect::new(bx, by, w, TOUCH), label, t == Cr::Export && export == "...", t);
            bx += w + 6.0;
        }
        if name_to - name_from > 60.0 {
            let ny = by + 25.0;
            p.text_in(name_from, ny, name_to - name_from - 6.0, Style { colour: DIM, ..BODY }, &self.project.name);
        }
        h
    }

    fn pattern_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        // The open channel's fills and rotations in place of the patterns, while TOOLS is on.
        if self.note_tools {
            let mut row: Vec<(&str, bool, Cr)> = vec![("DONE", true, Cr::NoteTools)];
            row.extend(FILLS.iter().enumerate().map(|(k, (l, _))| (*l, false, Cr::Fill(k as u8))));
            return tools(p, s, r, &row).1;
        }
        let y = r.y + 4.0;
        let mut x = chip(p, s, Rect::new(r.x + 8.0, y, TOUCH, 36.0), "<", false, Cr::Pattern(-1));
        let name = &self.project.patterns[self.pattern].name;
        p.text_in(x + 8.0, y + 23.0, 110.0, BODY, name);
        x += 120.0;
        x = chip(p, s, Rect::new(x, y, TOUCH, 36.0), ">", false, Cr::Pattern(1)) + 6.0;
        x = chip(p, s, Rect::new(x, y, TOUCH, 36.0), "NEW", false, Cr::NewPattern) + 6.0;
        x = chip(p, s, Rect::new(x, y, 56.0, 36.0), "CLONE", false, Cr::ClonePattern) + 6.0;
        let len = format!("{} STEPS", self.project.patterns[self.pattern].len);
        if x + 90.0 < r.x + r.w {
            x = chip(p, s, Rect::new(x, y, 84.0, 36.0), &len, false, Cr::Length) + 6.0;
        }
        let w = (p.text_width(LABEL, "TOOLS") + 20.0).max(TOUCH);
        chip(p, s, Rect::new(x.min(r.x + r.w - w - 8.0), y, w, 36.0), "TOOLS", false, Cr::NoteTools);
        44.0
    }

    fn rack(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let top = self.pattern_bar(p, s, r);
        let r = Rect::new(r.x, r.y + top, r.w, r.h - top);
        self.areas[0] = r;
        let left = 260.0;
        let pat = &self.project.patterns[self.pattern];
        let len = pat.len as usize;
        let room = r.w - left - 12.0;
        // As many steps as fit at a touchable size, a page of whole beats at a time.
        let fit = (((room / 28.0) as usize) / 4 * 4).clamp(4, len);
        let pages = len.div_ceil(fit);
        let page = self.scroll[1] as usize % pages;
        let cell = (room / fit as f32).min(48.0);
        let shown = page * fit..(page * fit + fit).min(len);
        let rows = self.project.channels.len();
        let room = (rows as f32 * ROW + ROW - r.h).max(0.0);
        self.scroll[0] = self.scroll[0].min(room);
        let playing = self.playhead().filter(|_| !self.song).map(|a| a as usize % len.max(1));
        for c in 0..rows {
            let y = r.y + c as f32 * ROW - self.scroll[0];
            if y < r.y - 0.5 || y + ROW > r.y + r.h + 0.5 {
                continue;
            }
            let ch = &self.project.channels[c];
            let on = c == self.channel;
            let nb = Rect::new(r.x + 8.0, y + 3.0, 120.0, ROW - 6.0);
            p.rect(nb.x, nb.y, nb.w, nb.h, 6.0, if on { fade(SUGAR, 0x40) } else { theme::RAISED });
            p.text_in(nb.x + 8.0, nb.y + nb.h * 0.5 + 4.0, nb.w - 12.0, BODY, &ch.name);
            hit(s, nb, Target::Create(Cr::Channel(c)));
            let mb = Rect::new(nb.x + nb.w + 4.0, y + 3.0, 34.0, ROW - 6.0);
            let mfill = if ch.mute { theme::WELL } else { fade(SUGAR, 0x90) };
            p.rect(mb.x + 10.0, mb.y + mb.h * 0.5 - 7.0, 14.0, 14.0, 7.0, mfill);
            hit(s, mb, Target::Create(Cr::Mute(c)));
            {
                let vb = Rect::new(mb.x + mb.w + 4.0, y + 3.0, 56.0, ROW - 6.0);
                p.rect(vb.x, vb.y + vb.h * 0.5 - 3.0, vb.w, 6.0, 3.0, theme::WELL);
                p.rect(vb.x, vb.y + vb.h * 0.5 - 3.0, vb.w * ch.volume, 6.0, 3.0, SUGAR);
                hit(s, vb, Target::Create(Cr::Volume(c)));
                let route = format!("{}", ch.strip);
                chip(p, s, Rect::new(vb.x + vb.w + 4.0, y + 3.0, 36.0, ROW - 6.0), &route, false, Cr::Route(c));
            }
            let x0 = r.x + left - (page * fit) as f32 * cell;
            for (k, &v) in pat.steps[c].iter().enumerate() {
                let cx = x0 + k as f32 * cell;
                if !shown.contains(&k) {
                    continue;
                }
                let beat = (k / 4) % 2 == 0;
                let fill = if v > 0 {
                    fade(SUGAR, 0x60 + u32::from(v))
                } else if beat {
                    theme::RAISED
                } else {
                    theme::PRESSED
                };
                let b = Rect::new(cx + 1.5, y + 4.0, cell - 3.0, ROW - 8.0);
                p.rect(b.x, b.y, b.w, b.h, 4.0, fill);
                if playing == Some(k) {
                    p.outlined(b.x, b.y, b.w, b.h, 4.0, 0, 2.0, TEXT);
                }
                hit(s, b, Target::Create(Cr::Step(c, k as u16)));
            }
        }
        let y = r.y + rows as f32 * ROW - self.scroll[0];
        if y < r.y + r.h - 8.0 {
            chip(p, s, Rect::new(r.x + 8.0, y + 4.0, 120.0, 36.0), "REMOVE CHANNEL", false, Cr::RemoveChannel);
            if pages > 1 {
                let label = format!("STEPS {}-{}", shown.start + 1, shown.end);
                chip(p, s, Rect::new(r.x + 134.0, y + 4.0, 100.0, 36.0), &label, false, Cr::Page);
            }
            if pages == 1 {
                p.text(r.x + 140.0, y + 26.0, SMALL, "Add sounds from BROWSE; drag a step up or down for its velocity");
            }
        }
    }

    fn piano_roll(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        // The tools: the channel drawn, the snap, the chord a tap stamps, the scale lit, slides and ghosts.
        let ch = self.project.channels[self.channel].name.clone();
        let snap = SNAPS[self.snap].0;
        let root = NAMES[usize::from(self.project.root)];
        let scale = SCALES[self.project.scale].0;
        let chord = CHORDS[self.chord].0;
        let tools_of = [
            (ch.as_str(), true, Cr::Section(RACK)),
            (snap, false, Cr::Snap),
            (chord, self.chord > 0, Cr::Chord),
            (root, false, Cr::Root),
            (scale, false, Cr::Scale),
            ("SLIDE", self.slide, Cr::Slide),
            ("GHOST", self.ghost, Cr::Ghost),
            ("DEL", false, Cr::Delete),
            ("TOOLS", false, Cr::NoteTools),
        ];
        let mut row: Vec<(&str, bool, Cr)> = vec![("DONE", true, Cr::NoteTools)];
        row.extend(TOOLS.iter().enumerate().map(|(k, (l, _))| (*l, false, Cr::Tool(k as u8))));
        row.push(("FIT SCALE", false, Cr::ToScale));
        let (_, top) = tools(p, s, r, if self.note_tools { &row } else { &tools_of });
        let vel_h = 64.0;
        let keys = 44.0;
        let g = Rect::new(r.x + keys, r.y + top + 14.0, r.w - keys, r.h - top - 14.0 - vel_h);
        self.areas[1] = Rect::new(r.x, g.y, r.w, g.h);
        let rows = f32::from(HIGH - LOW) + 1.0;
        self.piano_y = self.piano_y.min((rows - g.h / KEY_ROW).max(0.0));
        let grid = Grid { r: g, px: self.piano_px, x0: self.piano_x, y0: self.piano_y, row: KEY_ROW };
        self.piano = grid;
        let pat = &self.project.patterns[self.pattern];
        let (root, sc) = (self.project.root, self.project.scale);
        // The rows: in the scale lit, the C of each octave named on its key.
        let first = self.piano_y.floor() as i32;
        for k in first..first + (g.h / KEY_ROW) as i32 + 2 {
            let pitch = i32::from(HIGH) - k;
            if pitch < i32::from(LOW) {
                break;
            }
            let py = g.y + (k as f32 - self.piano_y) * KEY_ROW;
            if py + KEY_ROW < g.y || py > g.y + g.h {
                continue;
            }
            let pitch = pitch as u8;
            let black = matches!(pitch % 12, 1 | 3 | 6 | 8 | 10);
            let (top, h) = (py.max(g.y), (py + KEY_ROW).min(g.y + g.h) - py.max(g.y));
            p.rect(r.x, top, keys - 2.0, h - 1.0, 0.0, if black { rgb(0x202022) } else { rgb(0xd8d4cc) });
            if pitch % 12 == 0 && h > 10.0 {
                p.text(
                    r.x + 4.0,
                    top + h - 4.0,
                    Style { colour: rgb(0x303030), ..SMALL },
                    &format!("C{}", pitch / 12 - 1),
                );
            }
            let lit = in_scale(pitch, root, sc);
            let row = if lit { rgb(0x222224) } else { rgb(0x18181a) };
            p.rect(g.x, top, g.w, h - 1.0, 0.0, row);
            if pitch % 12 == root && h > 2.0 {
                p.rect(g.x, top, g.w, 1.0, 0.0, fade(SUGAR, 0x50));
            }
        }
        // The beat and bar lines.
        let bar = self.project.bar_steps() as f32;
        let mut k = self.piano_x.floor();
        while k < self.piano_x + g.w / self.piano_px {
            let lx = g.x + (k - self.piano_x) * self.piano_px;
            let colour = if k % bar == 0.0 {
                theme::BORDER
            } else if k % 4.0 == 0.0 {
                theme::SEPARATOR
            } else {
                0
            };
            if colour != 0 {
                p.rect(lx, g.y, 1.0, g.h, 0.0, colour);
            }
            if k % bar == 0.0 {
                p.text(lx + 3.0, g.y - 2.0, SMALL, &format!("{}", (k / bar) as u32 + 1));
            }
            k += 1.0;
        }
        let place = |n: &Note| {
            let x = g.x + (n.at as f32 / STEP as f32 - grid.x0) * grid.px;
            let y = g.y + (f32::from(HIGH) - f32::from(n.pitch) - grid.y0) * KEY_ROW;
            Rect::new(x, y, (n.len as f32 / STEP as f32 * grid.px).max(3.0), KEY_ROW - 1.0)
        };
        let inside = |b: &Rect| b.x + b.w > g.x && b.x < g.x + g.w && b.y >= g.y - 0.5 && b.y + b.h <= g.y + g.h + 0.5;
        if self.ghost {
            for (_, notes) in pat.notes.iter().enumerate().filter(|(c, _)| *c != self.channel) {
                for n in notes {
                    let b = place(n);
                    if inside(&b) {
                        p.rect(b.x.max(g.x), b.y, b.w, b.h, 3.0, fade(TEXT, 0x22));
                    }
                }
            }
        }
        for (i, n) in pat.notes[self.channel].iter().enumerate() {
            let b = place(n);
            if !inside(&b) {
                continue;
            }
            let chosen = self.note == Some(i);
            let fill = fade(SUGAR, 0x70 + u32::from(n.vel));
            p.rect(b.x.max(g.x), b.y, b.w, b.h, 3.0, fill);
            if chosen {
                p.outlined(b.x.max(g.x), b.y, b.w, b.h, 3.0, 0, 1.5, TEXT);
            }
            if n.slide {
                p.line((b.x, b.y + b.h), (b.x + 8.0_f32.min(b.w), b.y), 1.5, ON_SUGAR);
            }
        }
        if let Some(at) = self.playhead().filter(|_| !self.song) {
            let lx = g.x + (at - self.piano_x) * self.piano_px;
            if lx >= g.x {
                p.rect(lx, g.y, 2.0, g.h, 0.0, TEXT);
            }
        }
        let rec = g.x + (self.rec_at as f32 / STEP as f32 - self.piano_x) * self.piano_px;
        if rec >= g.x && rec < g.x + g.w {
            p.tri([(rec - 5.0, g.y), (rec + 5.0, g.y), (rec, g.y + 7.0)], 0.5, SUGAR);
        }
        hit(s, g, Target::Create(Cr::Grid));
        // The velocity of each note, a stalk under it.
        let v = Rect::new(g.x, g.y + g.h + 2.0, g.w, vel_h - 4.0);
        p.rect(v.x, v.y, v.w, v.h, 4.0, theme::WELL);
        p.text(r.x + 4.0, v.y + 14.0, SMALL, "VEL");
        for (i, n) in pat.notes[self.channel].iter().enumerate() {
            let x = g.x + (n.at as f32 / STEP as f32 - self.piano_x) * self.piano_px;
            if x < g.x || x > g.x + g.w {
                continue;
            }
            let h = v.h * f32::from(n.vel) / 127.0;
            p.rect(x, v.y + v.h - h, 4.0, h, 2.0, if self.note == Some(i) { TEXT } else { SUGAR });
        }
        self.areas[1] = Rect::new(r.x, g.y, r.w, g.h);
        hit(s, v, Target::Create(Cr::Velocity));
    }

    fn playlist(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let pat = self.project.patterns[self.pattern].name.clone();
        let place = match self.place {
            0 => pat.as_str(),
            1 => self.picked.as_ref().map_or("Audio: pick in BROWSE", |p| p.0.as_str()),
            _ => "Automation",
        };
        let ramp = RAMPS[self.ramp].0;
        let items = [
            (PLACE[self.place], true, Cr::Place),
            ("<", false, Cr::Pattern(-1)),
            (">", false, Cr::Pattern(1)),
            (ramp, false, Cr::Ramp),
            ("SPLIT", false, Cr::SplitClip),
            ("COPY", false, Cr::CopyClip),
            ("DEL", false, Cr::Delete),
            ("MIDI OUT", false, Cr::MidiOut),
            ("MIDI IN", false, Cr::MidiIn),
        ];
        let (x, top) = tools(p, s, r, &items);
        if x + 60.0 < r.x + r.w {
            p.text_in(x, r.y + top - 17.0, r.x + r.w - x - 8.0, Style { colour: DIM, ..BODY }, place);
        }
        let head = 20.0;
        let g = Rect::new(r.x, r.y + top + head, r.w, r.h - top - head);
        self.areas[2] = g;
        let tracks = self.project.clips.iter().map(|c| c.track + 2).max().unwrap_or(0).max(8);
        let row = 48.0;
        let room = (tracks as f32 * row - g.h).max(0.0);
        self.scroll[2] = self.scroll[2].min(room);
        let grid = Grid { r: g, px: self.song_px, x0: self.song_x, y0: self.scroll[2] / row, row };
        self.lanes = grid;
        let bar = self.project.bar_steps() as f32;
        let mut k = (self.song_x / bar).floor() * bar;
        while k < self.song_x + g.w / self.song_px {
            let lx = g.x + (k - self.song_x) * self.song_px;
            if lx >= g.x {
                p.rect(lx, g.y - head, 1.0, g.h + head, 0.0, theme::SEPARATOR);
                p.text(lx + 3.0, g.y - 6.0, SMALL, &format!("{}", (k / bar) as u32 + 1));
            }
            k += bar * if self.song_px * bar < 24.0 { 4.0 } else { 1.0 };
        }
        for t in 0..tracks {
            let ty = g.y + t as f32 * row - self.scroll[2];
            if ty + row > g.y && ty < g.y + g.h {
                p.rect(g.x, ty.max(g.y) + row - 1.0, g.w, 1.0, 0.0, theme::SEPARATOR);
            }
        }
        for (i, c) in self.project.clips.iter().enumerate() {
            let cx = g.x + (c.at as f32 - self.song_x) * self.song_px;
            let cy = g.y + c.track as f32 * row - self.scroll[2];
            let cw = c.len as f32 * self.song_px;
            if cx + cw < g.x || cx > g.x + g.w || cy < g.y || cy + row > g.y + g.h + 0.5 {
                continue;
            }
            let (name, colour) = match &c.kind {
                Kind::Pattern(n) => (self.project.patterns[*n].name.clone(), SUGAR),
                Kind::Audio(path) => {
                    (path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), rgb(0x7fb8ff))
                }
                Kind::Automation { strip, .. } => {
                    (format!("{} volume", self.project.strips[*strip].name), rgb(0x9be38f))
                }
            };
            let b = Rect::new(cx.max(g.x), cy + 3.0, cw - (cx.max(g.x) - cx) - 1.0, row - 6.0);
            p.rect(b.x, b.y, b.w, b.h, 5.0, fade(colour, 0x50));
            p.rect(b.x, b.y, b.w, 3.0, 1.5, colour);
            if let Kind::Automation { points, .. } = &c.kind {
                for w in points.windows(2) {
                    let at = |q: (f32, f32)| (cx + q.0 * cw, b.y + b.h - q.1 * (b.h - 6.0));
                    p.line(at(w[0]), at(w[1]), 1.5, colour);
                }
            }
            if self.clip == Some(i) {
                p.outlined(b.x, b.y, b.w, b.h, 5.0, 0, 1.5, TEXT);
            }
            p.text_in(b.x + 6.0, b.y + 18.0, b.w - 10.0, Style { colour: TEXT, ..SMALL }, &name);
        }
        if let Some(at) = self.playhead().filter(|_| self.song) {
            let lx = g.x + (at - self.song_x) * self.song_px;
            if lx >= g.x {
                p.rect(lx, g.y - head, 2.0, g.h + head, 0.0, TEXT);
            }
        }
        hit(s, g, Target::Create(Cr::Lane));
    }

    fn mixer(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        if let Some((i, k)) = self.insert.filter(|&(i, _)| i < self.project.strips.len()) {
            return self.insert_panel(p, s, r, i, k);
        }
        let w = 96.0;
        self.areas[0] = r;
        let n = self.project.strips.len();
        let room = (n as f32 * w + w - r.w).max(0.0);
        self.scroll[0] = self.scroll[0].min(room);
        for i in 0..n {
            let x = r.x + 8.0 + i as f32 * w - self.scroll[0];
            if x < r.x || x + w > r.x + r.w + 0.5 {
                continue;
            }
            let st = self.project.strips[i].clone();
            p.rect(x, r.y + 4.0, w - 6.0, r.h - 8.0, 8.0, if i == 0 { theme::RAISED } else { theme::CONTROL });
            p.text_in(x + 8.0, r.y + 22.0, w - 20.0, BODY, &st.name);
            let mut y = r.y + 30.0;
            for k in 0..3u8 {
                let ins = st.inserts[usize::from(k)];
                let b = Rect::new(x + 4.0, y, w - 14.0, 40.0);
                p.rect(b.x, b.y, b.w, b.h, 5.0, theme::WELL);
                if ins.kind > 0 {
                    p.rect(b.x, b.y + b.h - 4.0, b.w * ins.knobs[0], 4.0, 2.0, SUGAR);
                }
                let ink = if ins.kind > 0 { TEXT } else { DIM };
                theme::centred(p, b, Style { colour: ink, ..SMALL }, INSERTS[usize::from(ins.kind)]);
                hit(s, b, Target::Create(Cr::Insert(i, k)));
                y += 44.0;
            }
            if i > 0 {
                let b = Rect::new(x + 4.0, y, w - 14.0, 40.0);
                p.rect(b.x, b.y, b.w, b.h, 5.0, theme::WELL);
                let label =
                    st.send.map_or("No send".to_owned(), |(to, _)| format!("> {}", self.project.strips[to].name));
                if let Some((_, l)) = st.send {
                    p.rect(b.x, b.y + b.h - 4.0, b.w * l, 4.0, 2.0, rgb(0x7fb8ff));
                }
                theme::centred(p, b, SMALL, &label);
                hit(s, b, Target::Create(Cr::Send(i)));
            }
            y += 44.0;
            let pb = Rect::new(x + 4.0, y, w - 14.0, 40.0);
            p.rect(pb.x, pb.y + 18.0, pb.w, 4.0, 2.0, theme::WELL);
            p.rect(pb.x + pb.w * (st.pan + 1.0) * 0.5 - 3.0, pb.y + 12.0, 6.0, 16.0, 3.0, TEXT);
            hit(s, pb, Target::Create(Cr::Pan(i)));
            y += 44.0;
            let mb = Rect::new(x + 4.0, y, w - 14.0, 36.0);
            chip(p, s, mb, if st.mute { "MUTED" } else { "MUTE" }, st.mute, Cr::StripMute(i));
            y += 42.0;
            let fb = Rect::new(x + 4.0, y, w - 14.0, r.y + r.h - 12.0 - y);
            if fb.h < 24.0 {
                continue;
            }
            p.rect(fb.x + fb.w * 0.5 - 3.0, fb.y, 6.0, fb.h, 3.0, theme::WELL);
            let ky = fb.y + fb.h * (1.0 - st.volume);
            p.rect(fb.x + fb.w * 0.5 - 3.0, ky, 6.0, fb.y + fb.h - ky, 3.0, fade(SUGAR, 0xa0));
            p.rect(fb.x + 8.0, ky - 8.0, fb.w - 16.0, 16.0, 4.0, TEXT);
            hit(s, fb, Target::Create(Cr::Fader(i)));
        }
        let x = r.x + 8.0 + n as f32 * w - self.scroll[0];
        if x < r.x + r.w - TOUCH {
            chip(p, s, Rect::new(x, r.y + 4.0, 64.0, TOUCH), "+ BUS", false, Cr::NewStrip);
        }
    }

    /// The open insert's every knob over the mixer, each a slider dragged across.
    fn insert_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, i: usize, k: u8) {
        let ins = self.project.strips[i].inserts[usize::from(k)];
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
        let title = format!("{} - insert {}", self.project.strips[i].name, k + 1);
        p.text_in(r.x + 12.0, r.y + 30.0, r.w * 0.4, BODY, &title);
        let kind = INSERTS[usize::from(ins.kind)];
        let x = chip(p, s, Rect::new(r.x + r.w * 0.4 + 12.0, r.y + 4.0, 110.0, TOUCH), kind, true, Cr::InsertKind);
        chip(p, s, Rect::new((x + 8.0).max(r.x + r.w - 96.0), r.y + 4.0, 88.0, TOUCH), "CLOSE", false, Cr::InsertClose);
        let descs = crate::create::render::insert_descs(ins.kind);
        if descs.is_empty() {
            p.text(r.x + 12.0, r.y + 80.0, SMALL, "Off: step the effect on above");
            return;
        }
        // Two columns of knobs when they would not fit in one.
        let top = r.y + 4.0 + TOUCH + 8.0;
        let rows = ((r.y + r.h - top) / (TOUCH + 4.0)).floor().max(1.0) as usize;
        let cols = descs.len().div_ceil(rows).max(1);
        let cw = (r.w - 16.0) / cols as f32;
        for (n, d) in descs.iter().enumerate() {
            let (cx, cy) = (r.x + 8.0 + (n / rows) as f32 * cw, top + (n % rows) as f32 * (TOUCH + 4.0));
            let b = Rect::new(cx, cy, cw - 8.0, TOUCH);
            let u = ins.knobs[n];
            p.rect(b.x, b.y, b.w, b.h, 6.0, theme::WELL);
            p.rect(b.x, b.y, b.w * u, b.h, 6.0, fade(SUGAR, 0x60));
            p.text_in(b.x + 10.0, b.y + 29.0, b.w * 0.6, BODY, d.name);
            let v = format!("{:.2}", d.from_unit(u));
            let vw = p.text_width(SMALL, &v);
            p.text(b.x + b.w - vw - 10.0, b.y + 29.0, SMALL, &v);
            hit(s, b, Target::Create(Cr::Knob(n as u8)));
        }
    }

    fn browser(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.areas[3] = r;
        let mut x = r.x + 8.0;
        for (n, name) in BROWSE_TABS.iter().enumerate() {
            let w = (r.w - 16.0 - 12.0) / 3.0;
            chip(p, s, Rect::new(x, r.y + 4.0, w, 36.0), name, self.browse == n as u8, Cr::BrowseTab(n as u8));
            x += w + 6.0;
        }
        let mut y = r.y + 46.0;
        if self.browse > 0 {
            let name = self.picked.as_ref().map_or("Tap a sound to pick it", |p| p.0.as_str());
            p.text_in(r.x + 10.0, y + 14.0, r.w - 20.0, Style { colour: DIM, ..BODY }, name);
            y += 22.0;
            let w = (r.w - 22.0) * 0.5;
            let on = self.picked.is_some();
            chip(p, s, Rect::new(r.x + 8.0, y, w, 36.0), "+ CHANNEL", on, Cr::AddChannel);
            chip(p, s, Rect::new(r.x + 14.0 + w, y, w, 36.0), "+ CLIP", on, Cr::AddClip);
            y += 42.0;
        }
        let names: Vec<(String, bool)> = match self.browse {
            0 => sounds().into_iter().map(|(n, _)| (n, false)).collect(),
            1 => s
                .entries
                .iter()
                .filter_map(|e| Some((format!("{} - {}", e.artist, e.title), e.path()?.to_owned())))
                .map(|(n, path)| (n, self.picked.as_ref().is_some_and(|p| p.1 == path)))
                .collect(),
            _ => self
                .stems
                .iter()
                .map(|(n, path)| (n.clone(), self.picked.as_ref().is_some_and(|p| &p.1 == path)))
                .collect(),
        };
        if names.is_empty() {
            let why = if self.browse == 2 { "No song's stems are kept yet" } else { "The library is empty" };
            p.text(r.x + 10.0, y + 20.0, SMALL, why);
            return;
        }
        let list = Rect::new(r.x, y, r.w, r.y + r.h - y);
        let room = (names.len() as f32 * ROW - list.h).max(0.0);
        self.scroll[3] = self.scroll[3].min(room);
        let first = (self.scroll[3] / ROW).ceil() as usize;
        for (i, (name, chosen)) in names.iter().enumerate().skip(first) {
            let ry = list.y + i as f32 * ROW - self.scroll[3];
            if ry + ROW > list.y + list.h {
                break;
            }
            let b = Rect::new(r.x + 6.0, ry + 2.0, r.w - 12.0, ROW - 4.0);
            p.rect(b.x, b.y, b.w, b.h, 6.0, if *chosen { fade(SUGAR, 0x40) } else { theme::RAISED });
            let kind = match self.browse {
                0 => match sounds().into_iter().nth(i) {
                    Some((_, Sound::Synth { wave, .. })) => WAVES[usize::from(wave).min(WAVES.len() - 1)],
                    Some((_, Sound::Bass808)) => "808",
                    _ => "DRUM",
                },
                1 => "SONG",
                _ => "STEM",
            };
            p.text_in(b.x + 10.0, b.y + b.h * 0.5 + 4.0, b.w - 70.0, BODY, name);
            let kw = p.text_width(SMALL, kind);
            p.text(b.x + b.w - kw - 10.0, b.y + b.h * 0.5 + 4.0, SMALL, kind);
            hit(s, b, Target::Create(Cr::Item(i)));
        }
    }
}

/// The place of `t` in [`TOOLS`].
fn tool_of(t: tools::Tool) -> usize {
    TOOLS.iter().position(|(_, x)| *x == t).unwrap_or(0)
}

fn say(s: &mut State, text: String) {
    s.toast = Some((text, crate::clock::now()));
}

/// A row of tool buttons along the top of `r`, onto more rows when narrow; where the last ended and the height.
fn tools(p: &mut Painter, s: &mut State, r: Rect, items: &[(&str, bool, Cr)]) -> (f32, f32) {
    let (mut x, mut y) = (r.x + 8.0, r.y + 4.0);
    for &(label, on, t) in items {
        let w = (p.text_width(LABEL, label) + 20.0).max(TOUCH);
        if x + w > r.x + r.w - 8.0 && x > r.x + 8.0 {
            (x, y) = (r.x + 8.0, y + 40.0);
        }
        x = chip(p, s, Rect::new(x, y, w, 36.0), label, on, t) + 6.0;
    }
    (x, y + 40.0 - r.y)
}

/// A rounded button, lit when on; returns where it ends.
fn chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Cr) -> f32 {
    let fill = if on {
        SUGAR
    } else if s.pressed(Target::Create(t)) {
        theme::PRESSED
    } else {
        theme::RAISED
    };
    p.rect(r.x, r.y, r.w, r.h, 8.0, fill);
    theme::centred(p, r, Style { colour: if on { ON_SUGAR } else { TEXT }, ..LABEL }, label);
    hit(s, r, Target::Create(t));
    r.x + r.w
}

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    let mut c = std::mem::take(&mut s.create);
    c.refresh(s);
    c.paint(p, s, r);
    s.create = c;
}

impl State {
    fn with_create<R>(&mut self, f: impl FnOnce(&mut Create, &mut State) -> R) -> R {
        let mut c = std::mem::take(&mut self.create);
        let r = f(&mut c, self);
        self.create = c;
        r
    }

    pub(crate) fn create_press(&mut self, t: Cr, at: (f32, f32)) {
        self.create.tap = at;
        self.with_create(|c, s| c.press(s, t));
    }

    pub(crate) fn create_drag(&mut self, t: Cr, x: f32, y: f32) {
        self.create.drag(t, x, y);
    }

    pub(crate) fn create_release(&mut self, t: Cr, at: (f32, f32)) -> bool {
        self.with_create(|c, s| c.release(s, t, at))
    }

    pub(crate) fn create_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        self.view == View::Create && self.create.wheel(x, y, dy, self.wheel_mods.ctrl)
    }

    /// The keys of Create: Space plays, Ctrl+Z undoes, Ctrl+S saves, the bottom rows play notes in.
    pub(crate) fn create_key(&mut self, key: Key, m: Mods) -> bool {
        self.view == View::Create && self.with_create(|c, s| c.key(s, key, m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint_at(s: &mut State, w: f32, h: f32) -> Painter {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(2.6);
        super::super::paint(&mut p, s, w, h);
        p
    }

    fn tap(s: &mut State, t: Cr) {
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_release(t, at);
    }

    #[test]
    fn every_section_is_drawn_on_a_landscape_phone_and_desktop() {
        for (w, h) in [(890.0, 411.0), (1600.0, 1000.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            for n in 0..5u8 {
                if n == BROWSE && w >= WIDE {
                    continue;
                }
                paint_at(&mut s, w, h);
                tap(&mut s, Cr::Section(n));
                paint_at(&mut s, w, h);
                assert_eq!(s.create.section, n, "{w}: section {n} opens");
                let small = s
                    .hits
                    .iter()
                    .filter(|h| matches!(h.target, Target::Create(Cr::Play | Cr::Section(_) | Cr::Undo)))
                    .find(|h| h.rect.w < 40.0 || h.rect.h < 36.0 || h.rect.x + h.rect.w > w + 0.5);
                assert!(small.is_none(), "{w}: big enough to touch and on the screen: {small:?}");
            }
        }
    }

    #[test]
    fn steps_toggle_and_undo_brings_them_back() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 1200.0, 800.0);
        assert_eq!(s.create.project.patterns[0].steps[0][1], 0);
        tap(&mut s, Cr::Step(0, 1));
        assert_eq!(s.create.project.patterns[0].steps[0][1], 100, "a tap puts a step on");
        paint_at(&mut s, 1200.0, 800.0);
        tap(&mut s, Cr::Step(0, 1));
        assert_eq!(s.create.project.patterns[0].steps[0][1], 0, "and a tap again takes it off");
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.project.patterns[0].steps[0][1], 100, "undo puts it back");
    }

    #[test]
    fn the_piano_roll_stamps_chords_in_the_scale_and_moves_notes() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = PIANO;
        s.create.chord = 2;
        paint_at(&mut s, 1200.0, 800.0);
        let g = s.create.piano;
        let at = (g.r.x + g.px * 4.5, g.r.y + KEY_ROW * 10.5);
        s.create_press(Cr::Grid, at);
        s.create_drag(Cr::Grid, at.0 + g.px * 2.0, at.1);
        s.create_release(Cr::Grid, (at.0 + g.px * 2.0, at.1));
        let notes = &s.create.project.patterns[0].notes[4];
        assert_eq!(notes.len(), 3, "a minor chord is three notes");
        let root = notes[0].pitch;
        assert_eq!([notes[1].pitch - root, notes[2].pitch - root], [3, 7]);
        assert_eq!(notes[0].at, 6 * STEP, "dragged two steps on from where it was stamped");
        s.create_key(Key::Delete, Mods::default());
        assert_eq!(s.create.project.patterns[0].notes[4].len(), 2);
    }

    #[test]
    fn the_playlist_places_patterns_and_automation() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SONG;
        paint_at(&mut s, 1200.0, 800.0);
        let g = s.create.lanes;
        let at = (g.r.x + g.px * 20.0, g.r.y + g.row * 1.5);
        s.create_press(Cr::Lane, at);
        s.create_release(Cr::Lane, at);
        let c = s.create.project.clips.last().unwrap().clone();
        assert_eq!((c.track, c.at, c.kind), (1, 16, Kind::Pattern(0)), "put on the bar tapped");
        s.create.place = 2;
        let at = (g.r.x + g.px * 2.0, g.r.y + g.row * 2.5);
        s.create_press(Cr::Lane, at);
        s.create_release(Cr::Lane, at);
        assert!(matches!(s.create.project.clips.last().unwrap().kind, Kind::Automation { .. }));
        // Chosen, the clip is drawn on by hand: a point where touched, more along the drag.
        let i = s.create.project.clips.len() - 1;
        let low = (g.r.x + g.px * 8.0, g.r.y + g.row * 3.0 - 6.0);
        s.create_press(Cr::Lane, low);
        s.create_drag(Cr::Lane, low.0 + g.px * 6.0, g.r.y + g.row * 2.0 + 8.0);
        s.create_release(Cr::Lane, low);
        let Kind::Automation { points, .. } = &s.create.project.clips[i].kind else { unreachable!() };
        assert!(points.windows(2).all(|w| w[0].0 < w[1].0), "kept in order: {points:?}");
        assert!(points.iter().any(|q| q.1 < 0.1) && points.iter().any(|q| q.1 > 0.9), "{points:?}");
    }

    #[test]
    fn export_steps_through_wav_flac_and_opus() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        for want in [render::Format::Flac, render::Format::Opus, render::Format::Wav] {
            paint_at(&mut s, 890.0, 411.0);
            tap(&mut s, Cr::Format);
            assert_eq!(render::FORMATS[s.create.format], want);
        }
    }

    #[test]
    fn a_touch_while_learning_arms_that_knob_and_a_control_then_turns_it() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.learn = Some(Learn::default());
        s.create.learning = true;
        s.create.section = MIXER;
        paint_at(&mut s, 1200.0, 800.0);
        let before = s.create.project.strips[0].volume;
        tap(&mut s, Cr::Fader(0));
        let id = ParamId::new(0, Slot::Strip, STRIP_GAIN).pack().to_string();
        assert_eq!(s.create.learned().armed(), Some(id.as_str()));
        assert_eq!(s.create.project.strips[0].volume, before, "learning moves nothing");
        let learn = s.create.learned();
        assert!(learn.message(&[0xB0, 7, 0]).is_empty(), "the control moved is bound");
        let set = learn.message(&[0xB0, 7, 127]);
        for (key, v) in set {
            s.create.project.set_learned(ParamId::unpack(key.parse().unwrap()), v);
        }
        assert_eq!(s.create.project.strips[0].volume, 1.0);
    }

    #[test]
    fn the_mixer_steps_inserts_and_sends() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = MIXER;
        paint_at(&mut s, 1200.0, 800.0);
        tap(&mut s, Cr::Send(1));
        assert_eq!(s.create.project.strips[1].send.map(|s| s.0), Some(2));
        // An insert opens its every knob: the effect stepped on, its last knob turned.
        tap(&mut s, Cr::Insert(1, 0));
        paint_at(&mut s, 1200.0, 800.0);
        tap(&mut s, Cr::InsertKind);
        tap(&mut s, Cr::InsertKind);
        paint_at(&mut s, 1200.0, 800.0);
        assert_eq!(s.create.project.strips[1].inserts[0].kind, 2);
        let last = crate::create::render::insert_descs(2).len() as u8 - 1;
        let r = s.rect_of(Target::Create(Cr::Knob(last))).expect("the filter's last knob is shown");
        s.create_press(Cr::Knob(last), (r.x + 10.0, r.y + 10.0));
        s.create_drag(Cr::Knob(last), r.x + 600.0, r.y + 10.0);
        s.create_release(Cr::Knob(last), (r.x + 600.0, r.y + 10.0));
        assert_eq!(s.create.project.strips[1].inserts[0].knobs[usize::from(last)], 1.0);
        tap(&mut s, Cr::InsertClose);
        assert_eq!(s.create.insert, None);
    }

    #[test]
    fn keys_play_notes_in_a_step_at_a_time() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = PIANO;
        for c in ['z', 'x', 'c'] {
            assert!(s.create_key(Key::Char(c), Mods::default()));
        }
        let n: Vec<(u32, u8)> = s.create.project.patterns[0].notes[4].iter().map(|n| (n.at, n.pitch)).collect();
        assert_eq!(n, [(0, 60), (STEP, 62), (STEP * 2, 64)]);
    }

    #[test]
    fn the_note_tools_fills_and_clip_tools_work_from_their_buttons() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::NoteTools);
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Fill(1));
        let ch = s.create.channel;
        let on = s.create.project.patterns[0].steps[ch].iter().filter(|&&v| v > 0).count();
        assert_eq!(on, 4, "FILL 4 lights every fourth step");
        tap(&mut s, Cr::Section(PIANO));
        paint_at(&mut s, 915.0, 412.0);
        s.create.project.patterns[0].notes[ch] = vec![Note { at: 5, len: 30, pitch: 61, vel: 100, slide: false }];
        tap(&mut s, Cr::Tool(0));
        assert_eq!(s.create.project.patterns[0].notes[ch][0].at, 0, "QUANTIZE puts it on the grid");
        s.create_key(Key::Up, Mods { shift: true, ..Mods::default() });
        assert_eq!(s.create.project.patterns[0].notes[ch][0].pitch, 62, "Shift+Up moves it a semitone");
        s.create_key(Key::Char('c'), Mods { ctrl: true, ..Mods::default() });
        s.create_key(Key::Char('v'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.project.patterns[0].notes[ch].len(), 2, "copy and paste");
        tap(&mut s, Cr::Section(SONG));
        paint_at(&mut s, 915.0, 412.0);
        s.create.clip = Some(0);
        s.create.project.clips[0].len = 32;
        tap(&mut s, Cr::SplitClip);
        let lens: Vec<u32> = s.create.project.clips.iter().map(|c| c.len).collect();
        assert_eq!(lens, [16, 16], "SPLIT cuts on the bar");
        tap(&mut s, Cr::CopyClip);
        assert_eq!(s.create.project.clips.len(), 3);
    }
}
