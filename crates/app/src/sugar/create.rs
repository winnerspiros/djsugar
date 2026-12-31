//! The Create view: a beat made from a channel rack of steps, a piano roll of notes, a playlist of clips over
//! bars and a mixer of strips, with the library and its stems to take sounds from. Played and exported offline.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};

use djsugar_controllers::learn::Learn;
use djsugar_controllers::surface::Profile;
use djsugar_studio::fx::EffectKind;
use djsugar_studio::param::{ParamId, STRIP_GAIN, STRIP_PAN, STRIP_SEND, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{fade, hit};

mod kit;
mod mixer;
mod pads;
mod rack_drop;
mod sound;
use crate::create::arrange;
use crate::create::ideas;
use crate::create::live::Live;
use crate::create::live::Plan;
use crate::create::look;
use crate::create::midi;
use crate::create::render::{self, What};
use crate::create::sound::Edit;
use crate::create::surface::{Act, Shown, Surfaces};
use crate::create::tools::{self, FILLS, TOOLS};
use crate::create::{
    CHORDS, COLOURS, CURVES, Clip, DRUMS, History, Kind, NAMES, Note, PPQ, Point, Project, SCALES, STEP, SendTo, Sound,
    TEMPLATES, WAVES, in_scale,
};
use crate::state::{Key, Mods, State, Target, View};
use crate::theme;

use kit::{BODY, LABEL, SMALL, SUGAR, TEXT, TOUCH};
const DIM: u32 = kit::TEXT2;
const ON_SUGAR: u32 = kit::ON_ACCENT;
const SECTIONS: [&str; 6] = ["RACK", "PIANO", "SONG", "MIXER", "SOUND", "BROWSE"];
const RACK: u8 = 0;
const PIANO: u8 = 1;
const SONG: u8 = 2;
const MIXER: u8 = 3;
const SOUND: u8 = 4;
const BROWSE: u8 = 5;
/// Wider than this, the browser keeps a column of its own.
const WIDE: f32 = 1000.0;
const ROW: f32 = 48.0;
const KEY_ROW: f32 = 16.0;
/// From this wide, each rack row has its own volume knob and route.
const RACK_WIDE: f32 = 1100.0;
/// Held this long still on empty rows, a touch draws a lasso instead of a note.
const LONG_PRESS: std::time::Duration = std::time::Duration::from_millis(400);
const LOW: u8 = 24;
const HIGH: u8 = 108;
const SNAPS: [(&str, u32); 4] = [("1/16", STEP), ("1/8", STEP * 2), ("1/4", PPQ), ("1/32", STEP / 2)];
const SIGS: [(u8, u8); 5] = [(4, 4), (3, 4), (6, 8), (7, 8), (5, 4)];
const PLACE: [&str; 4] = ["Pattern", "Audio", "Automation", "FX cue"];
/// The shapes an automation clip is drawn in.
const RAMPS: [(&str, &[(f32, f32)]); 4] = [
    ("Rise", &[(0.0, 0.1), (1.0, 1.0)]),
    ("Fall", &[(0.0, 1.0), (1.0, 0.1)]),
    ("Dip", &[(0.0, 1.0), (0.5, 0.2), (1.0, 1.0)]),
    ("Swell", &[(0.0, 0.2), (0.5, 1.0), (1.0, 0.2)]),
];
fn ramp_points(n: usize) -> Vec<Point> {
    RAMPS[n].1.iter().map(|q| Point::new(q.0, q.1)).collect()
}

/// The computer keys played as a piano from C, for step input.
const PLAY_KEYS: &str = "zsxdcvgbhnjm";
const BROWSE_TABS: [&str; 3] = ["SOUNDS", "LIBRARY", "STEMS"];
/// The piano roll's lower lane: what of each note it shows and sets.
const LANES: [&str; 5] = ["VEL", "PAN", "MOD", "PITCH", "CHANCE"];
/// Edits are kept in the autosave this long after the last one written.
const AUTOSAVE: std::time::Duration = std::time::Duration::from_secs(30);
const AUTOSAVE_NAME: &str = "Autosave.json";
/// The ruler over the playlist: dragged along for the loop region, tapped for where playing starts.
const RULER: f32 = 34.0;
// The song view's own shades: the bed, every other bar, beat lines, the loop and the section markers.
const SONG_BED: u32 = rgb(0x121214);
const SONG_ALT: u32 = rgb(0x161619);
const SONG_BEAT: u32 = rgb(0x1c1c20);
const FAINT: u32 = theme::FAINT;
const LOOP: u32 = rgb(0x5fd4c8);
const MARK: u32 = rgb(0x7fb8ff);
const CUE: u32 = rgb(0xff7a1a);
const CLIP_NAME: Style = Style::new(9.0, Weight::Bold, TEXT);
/// How deep folders are looked through for MIDI files, and how many entries at most.
const MIDI_DEPTH: usize = 3;
const MIDI_LOOK: usize = 4000;
const STEM_NAMES: [&str; 4] = ["drums", "bass", "other", "vocals"];
/// The tempo lane's height and the tempos its bottom and top show.
const TEMPO_ROW: f32 = 30.0;
const TEMPO_LO: f32 = 60.0;
const TEMPO_HI: f32 = 200.0;
const TEMPO: u32 = rgb(0xf5e663);

/// The tempo at height `y` of the tempo lane `r`.
fn tempo_of(r: Rect, y: f32) -> f32 {
    (TEMPO_LO + (r.y + r.h - y) / r.h.max(1.0) * (TEMPO_HI - TEMPO_LO)).clamp(40.0, 240.0)
}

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
    /// The open arrangement grown into a whole song from the pattern shown, or the next section added.
    AutoArrange,
    NextSection,
    CopyClip,
    MidiOut,
    /// A MIDI file of those found, read into a new pattern.
    MidiFile(usize),
    /// The open channel heard alone.
    Solo,
    StripSolo(usize),
    /// The metronome, and a bar of it before playing while recording.
    Click,
    CountIn,
    /// The playlist's ruler: a drag sets the loop region, a tap where playing starts.
    Ruler,
    Mark,
    /// Clears the loop region, or loops the chosen clip when there is none.
    Loop,
    Arrangement,
    NewArrangement,
    /// Taps on clips launch them, looped from the bar, in place of the song.
    Launch,
    Colour,
    /// The panel of templates, recent projects and MIDI files, and its parts.
    Files,
    /// On a phone, the panel of the transport's less used buttons and the tools the bar has no room for.
    More,
    /// The MORE panel's ground, which a tap goes no further than.
    Shield,
    Template(u8),
    Recent(usize),
    /// The browser's search, typed into.
    Find,
    /// The lower lane of the piano roll steps to its next kind.
    LaneKind,
    NoteMute,
    /// The piano roll's lasso mode, and the chosen notes put again after themselves.
    Select,
    Dup,
    /// In the SOUND section: the open channel's preset or sample edit.
    Sound(sound::Sp),
    /// The pads, slices and multi-samples of the SOUND section.
    Pads(pads::Pd),
    /// An empty pattern's invite: the starter beat put in its steps.
    Starter,
    /// Ideas: a progression or melody in the scale, the feel humanize gives, the last phrase played, a beat.
    Progression,
    Melody,
    Feel,
    Capture,
    Beat,
    /// A band of the open EQ, dragged on its curve.
    Eq(u8),
    /// The master's loudness: measure, auto-master, the target, the suggested EQ applied.
    Master(u8),
    /// The song's tempo lane under the ruler, and a metre change stepped at the cursor's bar.
    TempoLane,
    Metre,
    /// The chosen audio clip played backwards, fitted to the tempo, its fades' curve, its next take.
    Reverse,
    Fit,
    Curve,
    Take,
    /// Each track's stem (true) or each pattern written out as Opus.
    ExportParts(bool),
    /// A name touched, to type a new one over it.
    Rename(Named),
}

/// What a new name is typed for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Named {
    Strip(usize),
}

/// Whether two fingers on `t` zoom and move the song view.
fn pans(t: Cr) -> bool {
    matches!(t, Cr::Lane | Cr::Ruler | Cr::TempoLane)
}

/// Two fingers on the song: the gap between them, the zoom, the step under their middle and the rows scrolled
/// when they met, and the middle's height then.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pinch {
    gap: f32,
    px: f32,
    step: f32,
    scroll: f32,
    y: f32,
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
        /// Put down by this touch, so a long press turns it into a lasso.
        new: bool,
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
    /// The ruler pressed at this step, and whether it has been dragged and so kept for undo.
    Ruler(u32, bool),
    /// Points drawn on an automation clip, by its place.
    Draw(usize),
    /// A box drawn over the piano roll to choose the notes it touches.
    Lasso {
        from: (f32, f32),
        to: (f32, f32),
    },
    /// The chosen notes moved together, or their ends pulled; `i` is the one held.
    Group {
        i: usize,
        end: bool,
    },
    /// A fade handle of audio clip `i`, its fade out if `out`, at the length it had.
    Fade {
        i: usize,
        out: bool,
        from: u32,
    },
    /// A point of the tempo lane as it was taken, and whether this touch put it down.
    Tempo {
        i: usize,
        step: u32,
        bpm: f32,
        fresh: bool,
    },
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

/// A message from a control surface: its port, what it is, and the bytes.
type Surfaced = (String, Profile, [u8; 3]);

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
    /// The effect device an FX cue clip placed fires.
    cue: usize,
    note: Option<usize>,
    /// The notes chosen together, by place in the open channel's, and as they were when taken.
    sel: Vec<usize>,
    taken: Vec<Note>,
    /// Touches on empty rows draw a lasso instead of notes; when the touch began, for a long press.
    lasso: bool,
    pressed_at: Option<std::time::Instant>,
    note_tools: bool,
    /// Notes copied, from the first one's start.
    copied: Vec<Note>,
    clip: Option<usize>,
    browse: u8,
    /// The insert whose knobs are open: its strip and slot.
    insert: Option<(usize, u8)>,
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
    /// What each learned control was last shown as, so only changes go back to the gear.
    echoed: HashMap<String, f32>,
    surfaces: Surfaces,
    surfaced: Option<Receiver<Surfaced>>,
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
    /// The song's step playing starts from, and the metronome and count-in.
    cursor: u32,
    click: bool,
    count_in: bool,
    launch: bool,
    /// Of [`LANES`].
    lane: usize,
    /// The browser's search, and whether keys type into it.
    pub(crate) find: String,
    pub(crate) finding: bool,
    /// What is being renamed, and its name as typed so far.
    naming: Option<(Named, String)>,
    /// The file panel is open, with its projects and MIDI files as last looked for.
    files: bool,
    recent: Vec<PathBuf>,
    midis: Vec<PathBuf>,
    files_scroll: [f32; 3],
    /// An edit not yet in the autosave, and when it was last written.
    dirty: bool,
    autosaved: Option<std::time::Instant>,
    ruler: Rect,
    /// The piano roll's lower lane as last drawn.
    vel_lane: Rect,
    panel: sound::Panel,
    pads: Box<pads::Panel>,
    /// The next progression, melody seed, feel and beat the idea buttons give; keys heard lately.
    idea: [usize; 4],
    capture: ideas::Capture,
    desk: Box<mixer::Desk>,
    touch: Box<SongTouch>,
    bars: Box<Bars>,
    /// A sound lifted out of the docked browser, on its way to the rack or the song.
    carry: Option<Box<rack_drop::Carry>>,
}

/// How the bars ease, what a phone's bar holds, and where each view was last laid out.
#[derive(Debug, Default)]
struct Bars {
    areas: [Rect; 4],
    /// The section painted last, and the one before it and when it changed, for the new one to slide in.
    was: Option<u8>,
    swap: Option<(u8, std::time::Instant)>,
    /// The phone's MORE panel: whether open, and when it last opened or shut; when the files panel opened.
    more: bool,
    more_at: Option<std::time::Instant>,
    files_at: Option<std::time::Instant>,
    /// On a phone, the bar's room a section's tools go in, and those that did not fit, for the MORE panel.
    strip: Option<Rect>,
    spill: Vec<(std::ops::Range<usize>, bool, Cr)>,
    spilt: String,
    /// Kept between frames so painting one allocates nothing: the browser's rows and a line of text.
    rows: Vec<(usize, usize, bool)>,
    line: String,
    /// The song's bar starts, and each pattern's used channels and length in steps, for its clips' previews.
    starts: Vec<i64>,
    lanes: Vec<usize>,
    shapes: Vec<(std::ops::Range<usize>, u32)>,
}

/// The song's tempo lane as last drawn, two fingers zooming the song, and whether the touch now down changed
/// the song as it landed, so that a pinch it turns into takes that back.
#[derive(Debug, Default)]
struct SongTouch {
    tempo_lane: Rect,
    pinch: Option<Pinch>,
    lane_edit: bool,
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
            cue: 0,
            note: None,
            sel: Vec::new(),
            taken: Vec::new(),
            lasso: false,
            pressed_at: None,
            note_tools: false,
            copied: Vec::new(),
            clip: None,
            browse: 0,
            insert: None,
            picked: None,
            stems: Vec::new(),
            rec_at: 0,
            path: None,
            job: None,
            live: None,
            recording: false,
            learn: None,
            learning: false,
            echoed: HashMap::new(),
            surfaces: Surfaces::default(),
            surfaced: None,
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
            cursor: 0,
            click: false,
            count_in: false,
            launch: false,
            lane: 0,
            find: String::new(),
            finding: false,
            naming: None,
            files: false,
            recent: Vec::new(),
            midis: Vec::new(),
            files_scroll: [0.0; 3],
            dirty: false,
            autosaved: None,
            ruler: Rect::new(0.0, 0.0, 0.0, 0.0),
            vel_lane: Rect::new(0.0, 0.0, 0.0, 0.0),
            panel: sound::Panel::default(),
            pads: Box::default(),
            idea: [0; 4],
            capture: ideas::Capture::default(),
            desk: Box::default(),
            bars: Box::default(),
            touch: Box::default(),
            carry: None,
        }
    }
}

/// Where MIDI learn's bindings are kept.
fn learn_file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-learn.txt"))
}

/// The sounds the browser offers before the library's own.
fn sounds() -> &'static [(String, Sound)] {
    static SOUNDS: std::sync::LazyLock<Vec<(String, Sound)>> = std::sync::LazyLock::new(|| {
        let mut v: Vec<(String, Sound)> =
            DRUMS.iter().enumerate().map(|(i, d)| ((*d).to_owned(), Sound::Drum(i as u8))).collect();
        for (name, wave, attack, release) in
            [("Sub bass", 0, 2, 60), ("Saw lead", 1, 5, 120), ("Square pluck", 2, 1, 40), ("Soft pad", 3, 300, 600)]
        {
            v.push((name.to_owned(), Sound::Synth { wave, attack, release, glide: 80 }));
        }
        v.push(("808".to_owned(), Sound::Bass808));
        v.push(("Drum pads".to_owned(), Sound::Kit(crate::create::pads::Kit::drums())));
        v.push(("Multi-sample".to_owned(), Sound::Multi(PathBuf::new(), 0)));
        let presets = djsugar_studio::instrument::presets::PRESETS.iter().enumerate();
        v.extend(presets.map(|(i, p)| (p.name.to_owned(), Sound::Preset(i as u16))));
        v
    });
    &SOUNDS
}

/// Where files for Create are looked for: its projects, the exports, the library's folders and the downloads.
fn own_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        crate::create::projects_dir().into_iter().chain([crate::prepare::mix::export::default_dir()]).collect();
    dirs.extend(crate::library::roots());
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Downloads"));
    }
    if cfg!(target_os = "android") {
        dirs.push("/storage/emulated/0/Download".into());
    }
    dirs
}

impl Create {
    /// Whether it changes while nothing is touched: a render under way or the playhead running.
    pub fn moving(&self) -> bool {
        self.job.is_some()
            || self.panel.busy()
            || self.pads.busy()
            || self.desk.busy()
            || self.live.as_ref().is_some_and(Live::playing)
    }

    fn edit(&mut self) {
        self.history.keep(&self.project);
        self.dirty = true;
    }

    /// How playing goes now: from the cursor or around the loop region, with the click and count-in set.
    fn plan(&self, starting: bool) -> Plan {
        let lead = if starting && self.count_in && self.recording { self.project.bar_steps() } else { 0 };
        Plan { region: self.project.looped, from: self.cursor, click: self.click, lead }
    }

    /// The words typed now: a new name, else the browser's search.
    pub(crate) fn typed(&self) -> &str {
        self.naming.as_ref().map_or(&self.find, |n| &n.1)
    }

    pub(crate) fn typed_mut(&mut self) -> &mut String {
        self.naming.as_mut().map_or(&mut self.find, |n| &mut n.1)
    }

    /// Typing ends: a new name is taken when `keep`, unless it is blank.
    pub(crate) fn typed_end(&mut self, keep: bool) {
        self.finding = false;
        let Some((what, text)) = self.naming.take() else { return };
        let name = text.trim();
        if !keep || name.is_empty() {
            return;
        }
        self.edit();
        let slot = match what {
            Named::Strip(i) => self.project.strips.get_mut(i).map(|s| &mut s.name),
        };
        if let Some(slot) = slot {
            name.clone_into(slot);
        }
    }

    /// Starts typing a new name over the old one.
    fn rename(&mut self, s: &mut State, what: Named) {
        let old = match what {
            Named::Strip(i) => self.project.strips.get(i).map(|s| s.name.clone()),
        };
        let Some(old) = old else { return };
        // The whole old name is chosen, so the first letter typed replaces it.
        s.caret = crate::edit::Caret { anchor: 0, at: old.chars().count() };
        self.naming = Some((what, old));
    }

    fn snap_ticks(&self) -> u32 {
        SNAPS[self.snap].1
    }

    fn open_note(&self, i: usize) -> Option<&Note> {
        self.project.patterns.get(self.pattern)?.notes.get(self.channel)?.get(i)
    }

    fn notes(&mut self) -> Option<&mut Vec<Note>> {
        self.project.patterns.get_mut(self.pattern)?.notes.get_mut(self.channel)
    }

    fn clamp(&mut self) {
        let p = &self.project;
        self.pattern = self.pattern.min(p.patterns.len() - 1);
        self.channel = self.channel.min(p.channels.len() - 1);
        let open = p.patterns[self.pattern].notes[self.channel].len();
        self.note = self.note.filter(|&i| open > i);
        self.sel.retain(|&i| i < open);
        self.clip = self.clip.filter(|&i| i < p.clips.len());
    }

    /// The steps the playhead is at, while the studio plays.
    fn playhead(&self) -> Option<f32> {
        self.live.as_ref()?.step()
    }

    /// The FX cue clips under the song's playhead: clip, device and seconds left of it.
    pub(crate) fn fx_cues(&self) -> Vec<(usize, usize, f32)> {
        let Some(at) = self.playhead().filter(|_| self.what() == What::Song) else { return Vec::new() };
        let secs = self.project.seconds_per_step() as f32;
        let clips = self.project.clips.iter().enumerate();
        clips
            .filter_map(|(i, c)| {
                let (from, to) = (c.at as f32, (c.at + c.len) as f32);
                let Kind::Cue(d) = c.kind else { return None };
                (from <= at && at < to).then_some((i, d, (to - at) * secs))
            })
            .collect()
    }

    fn what(&self) -> What {
        if self.launch && self.project.clips.iter().any(|c| c.launched) {
            What::Launched
        } else if self.song {
            What::Song
        } else {
            What::Pattern(self.pattern)
        }
    }

    fn export(&mut self, s: &State) {
        let format = crate::settings::format_of(&s.settings, crate::settings::Opt::SongFormat);
        self.run(move |p, dir| render::export(&p, What::Song, &dir, &p.name, format));
    }

    /// Each stem or pattern written out in the song export format, in a folder of its own.
    fn export_parts(&mut self, s: &State, stems: bool) {
        let format = crate::settings::format_of(&s.settings, crate::settings::Opt::SongFormat);
        self.run(move |p, dir| {
            let dir = dir.join(format!("{} {}", p.name, if stems { "stems" } else { "patterns" }));
            match render::export_parts(&p, stems, &dir, format)? {
                f if f.is_empty() => Err("Nothing sounds to write out".into()),
                _ => Ok(dir),
            }
        });
    }

    /// Writes the project out off this thread, in the exports' folder, unless a write is under way.
    fn run(&mut self, write: impl FnOnce(Project, PathBuf) -> Result<PathBuf, String> + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        let p = self.project.clone();
        let job: Job = Arc::default();
        let put = job.clone();
        std::thread::spawn(move || {
            let got = write(p, crate::prepare::mix::export::default_dir());
            if let Ok(mut g) = put.lock() {
                *g = Some(got);
            }
        });
        self.job = Some(job);
    }

    /// Steps what REV, FIT, the fade curve and TAKE change on the chosen audio clip.
    fn clip_edit(&mut self, t: Cr) {
        let audio = |c: &Clip| matches!(c.kind, Kind::Audio(_));
        let Some(i) = self.clip.filter(|&i| self.project.clips.get(i).is_some_and(audio)) else { return };
        self.edit();
        let c = &mut self.project.clips[i];
        match t {
            Cr::Reverse => c.reverse ^= true,
            Cr::Fit => c.fit ^= true,
            Cr::Curve => c.curve = (c.curve + 1) % CURVES.len() as u8,
            _ => {
                c.next_take();
            }
        }
    }

    /// A touch on the tempo lane takes the point under it, or puts one on the beat at the tempo its height
    /// gives.
    fn tempo_press(&mut self) {
        let (g, (x, y), lane) = (self.lanes, self.tap, self.touch.tempo_lane);
        self.edit();
        self.touch.lane_edit = true;
        let tempo = &mut self.project.tempo;
        let near = tempo.iter().position(|q| ((q.0 as f32 - g.x0) * g.px + g.r.x - x).abs() < 16.0);
        let i = near.unwrap_or_else(|| {
            let step = ((g.step_at(x).max(0.0) / 4.0).round() * 4.0) as u32;
            let i = tempo.partition_point(|q| q.0 < step);
            let bpm = tempo_of(lane, y).round();
            if tempo.get(i).is_some_and(|q| q.0 == step) {
                tempo[i].1 = bpm;
            } else {
                tempo.insert(i, (step, bpm));
            }
            i
        });
        let (step, bpm) = tempo[i];
        self.grab = Some(Grab::Tempo { i, step, bpm, fresh: near.is_none() });
    }

    /// Zooms the song by `by` keeping the step under `x` where it is.
    fn zoom_at(&mut self, x: f32, by: f32) {
        let g = self.lanes;
        let step = g.step_at(x);
        self.song_px = (self.song_px * by).clamp(2.0, 40.0);
        self.song_x = (step - (x - g.r.x) / self.song_px).max(0.0);
    }

    /// A second finger on the song starts a pinch: what the first one began is taken back.
    fn pinch_starts(&mut self) {
        if self.touch.lane_edit {
            self.history.undo(&mut self.project);
            self.clamp();
        }
        (self.grab, self.touch.pinch, self.touch.lane_edit) = (None, None, false);
    }

    /// Two fingers on the song zoom it by the gap between them and move it with their middle; false elsewhere.
    pub(crate) fn pinch(&mut self, a: (f32, f32), b: (f32, f32)) -> bool {
        if self.section != SONG {
            return false;
        }
        let gap = (a.0 - b.0).hypot(a.1 - b.1).max(1.0);
        let mid = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
        let g = self.lanes;
        let at = Pinch { gap, px: self.song_px, step: g.step_at(mid.0), scroll: self.scroll[2], y: mid.1 };
        let pin = *self.touch.pinch.get_or_insert(at);
        self.song_px = (pin.px * gap / pin.gap).clamp(2.0, 40.0);
        self.song_x = (pin.step - (mid.0 - g.r.x) / self.song_px).max(0.0);
        self.scroll[2] = (pin.scroll - (mid.1 - pin.y)).max(0.0);
        true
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

    /// Lights and moves the gear's learned controls to the values they drive, when those changed.
    fn echo(&mut self, s: &State) {
        let Some(desk) = &s.desk else { return };
        let Some(learn) = &self.learn else { return };
        let outs: Vec<String> = desk.outputs().into_iter().filter(|o| o.1.is_none()).map(|o| o.0).collect();
        for b in learn.bindings() {
            let Some(v) = b.param.parse().ok().and_then(|id| self.project.learned(ParamId::unpack(id))) else {
                continue;
            };
            if self.echoed.insert(b.param.clone(), v) == Some(v) || outs.is_empty() {
                continue;
            }
            for m in learn.echo(&b.param, v) {
                outs.iter().for_each(|o| desk.send(o, &m));
            }
        }
    }

    /// Does what control surfaces ask, then shows them the mixer, transport, clips and steps as they are now.
    fn surface(&mut self, s: &mut State) {
        let got: Vec<Surfaced> = self.surfaced.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for (port, profile, m) in got {
            for act in self.surfaces.read(&port, profile, m) {
                self.act(s, &port, act);
            }
        }
        let Some(desk) = &s.desk else { return };
        let playing = self.live.as_ref().is_some_and(Live::playing);
        let len = self.project.patterns[self.pattern].len.max(1) as f32;
        let step = self.playhead().filter(|_| !self.song).map(|at| (at % len) as usize);
        let now = Shown {
            project: &self.project,
            pattern: self.pattern,
            channel: self.channel,
            playing,
            recording: self.recording,
            step,
        };
        for (port, profile) in desk.outputs() {
            let Some(profile) = profile.filter(|p| *p != Profile::Keys) else { continue };
            for m in self.surfaces.show(&port, profile, &now) {
                desk.send(&port, &m);
            }
        }
    }

    fn act(&mut self, s: &mut State, port: &str, act: Act) {
        let playing = self.live.as_ref().is_some_and(Live::playing);
        match act {
            Act::Volume(c, v) => {
                if let Some(ch) = self.project.channels.get_mut(c) {
                    ch.volume = v;
                }
            }
            Act::Mute(c) => {
                if let Some(ch) = self.project.channels.get_mut(c) {
                    ch.mute ^= true;
                }
            }
            Act::Solo(c) => {
                if let Some(ch) = self.project.channels.get_mut(c) {
                    ch.solo ^= true;
                }
            }
            Act::Play if !playing => self.play(s),
            Act::Stop if playing => self.play(s),
            Act::Play | Act::Stop => {}
            Act::Record => self.recording ^= true,
            Act::Jog(by) => self.cursor = self.cursor.saturating_add_signed(i32::from(by)),
            Act::Launch(track, n) => {
                let Some(i) = self.project.clips.iter().enumerate().filter(|c| c.1.track == track).nth(n).map(|c| c.0)
                else {
                    return;
                };
                self.launch = true;
                let on = !self.project.clips[i].launched;
                for c in self.project.clips.iter_mut().filter(|c| c.track == track) {
                    c.launched = false;
                }
                self.project.clips[i].launched = on;
            }
            Act::Step(k) => {
                let pat = &mut self.project.patterns[self.pattern];
                if let Some(step) = pat.steps.get_mut(self.channel).and_then(|r| r.get_mut(k)) {
                    *step = if *step == 0 { 100 } else { 0 };
                }
            }
            Act::Reply(bytes) => {
                if let Some(d) = &s.desk {
                    d.send(port, &bytes);
                }
            }
        }
    }

    /// Puts keys played on a MIDI keyboard into the pattern while recording: on the snap where the loop was, or
    /// stepped in one after another when stopped.
    fn take_keys(&mut self) {
        let Some(heard) = self.live.as_ref().map(Live::heard) else { return };
        let now = std::time::Instant::now();
        for &(key, vel, _) in &heard {
            self.capture.hear(now, key, vel);
        }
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
        let (what, plan) = (self.what(), self.plan(true));
        if self.start(s)
            && let Some(live) = &mut self.live
        {
            live.plan(plan);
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
                let (tx, rx) = sync_channel::<Surfaced>(256);
                d.set_surface_sink(Some(Arc::new(move |port: &str, profile, m| {
                    let _ = tx.try_send((port.to_string(), profile, m));
                })));
                self.surfaced = Some(rx);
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
        self.echo(s);
        self.surface(s);
        let clock = s.clock_in();
        if clock.is_some_and(|c| c.running) {
            self.start(s);
        }
        if let Some(live) = &mut self.live
            && let Some(bpm) = live.follow(clock, f64::from(self.project.bpm))
        {
            self.project.bpm = bpm as f32;
        }
        let what = self.what();
        let (click, plan) = (self.click, self.plan(false));
        if let Some(live) = &mut self.live {
            // Only the click follows while playing: the start and count-in hold until the next play.
            let held = if live.playing() { live.planned() } else { plan };
            live.plan(Plan { click, ..held });
            live.sync(&self.project, what);
            live.aim(self.channel);
        }
        self.sound_tick(s);
        self.pads_tick(s);
        self.desk_tick(s);
        self.autosave();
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
        // The file saved over is kept once as a backup beside it.
        if path.exists() {
            let _ = std::fs::copy(&path, path.with_extension("json.bak"));
        }
        match self.project.save(&path) {
            Ok(()) => {
                say(s, format!("Saved {}", self.project.name));
                self.path = Some(path);
            }
            Err(e) => say(s, format!("Could not save: {e}")),
        }
    }

    /// Saves edits made since the last autosave, at most every [`AUTOSAVE`], beside the projects.
    fn autosave(&mut self) {
        let due = self.autosaved.is_none_or(|t| t.elapsed() >= AUTOSAVE);
        if !self.dirty || !due {
            return;
        }
        self.autosaved = Some(crate::clock::now());
        let Some(dir) = crate::create::projects_dir() else { return };
        if self.project.save(&dir.join(AUTOSAVE_NAME)).is_ok() {
            self.dirty = false;
        }
    }

    /// The kept projects, newest first, the autosave among them.
    fn find_recent(&mut self) {
        let mut kept: Vec<(std::time::SystemTime, PathBuf)> = crate::create::projects_dir()
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
            .collect();
        kept.sort_by_key(|k| std::cmp::Reverse(k.0));
        self.recent = kept.into_iter().map(|k| k.1).collect();
    }

    /// MIDI files in the projects, the exports, the music folders and downloads, newest first.
    fn find_midis(&mut self) {
        let (mut found, mut looked) = (Vec::new(), 0);
        let mut todo: Vec<(PathBuf, usize)> = own_dirs().into_iter().map(|d| (d, 0)).collect();
        while let Some((dir, depth)) = todo.pop() {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                looked += 1;
                if looked > MIDI_LOOK {
                    break;
                }
                let path = e.path();
                if e.file_type().is_ok_and(|k| k.is_dir()) {
                    let hidden = e.file_name().to_string_lossy().starts_with('.');
                    if depth < MIDI_DEPTH && !hidden {
                        todo.push((path, depth + 1));
                    }
                } else if path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("mid") || x.eq_ignore_ascii_case("midi"))
                {
                    let at = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                    found.push((at, path));
                }
            }
        }
        found.sort_by_key(|k| std::cmp::Reverse(k.0));
        let mut seen = std::collections::HashSet::new();
        self.midis = found.into_iter().map(|k| k.1).filter(|p| seen.insert(p.clone())).collect();
    }

    /// Opens a kept project.
    fn open_file(&mut self, s: &mut State, path: PathBuf) {
        match crate::create::Project::load(&path) {
            Ok(p) => {
                self.edit();
                self.project = p;
                // The autosave opens as itself, to be saved under its own name.
                self.path = (path.file_name() != Some(std::ffi::OsStr::new(AUTOSAVE_NAME))).then_some(path);
                self.files = false;
                self.clamp();
                say(s, format!("Opened {}", self.project.name));
            }
            Err(e) => say(s, format!("Could not open {}: {e}", stem(&path))),
        }
    }

    fn press(&mut self, s: &mut State, t: Cr) {
        self.refresh(s);
        let tap = self.tap;
        (self.grab, self.touch.lane_edit) = (None, false);
        // A touch anywhere takes the name typed so far.
        if self.naming.is_some() {
            self.typed_end(true);
        }
        if self.learning
            && let Some(id) = self.learnable(t)
        {
            self.learned().arm(&id.pack().to_string());
            return;
        }
        match t {
            Cr::Sound(t) => self.sound_press(s, t),
            Cr::Pads(t) => self.pads_press(s, t),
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
            Cr::Shield => {}
            Cr::More => {
                self.bars.more ^= true;
                self.bars.more_at = Some(crate::clock::now());
            }
            Cr::Files => {
                self.bars.more = false;
                self.files ^= true;
                if self.files {
                    self.bars.files_at = Some(crate::clock::now());
                    self.find_recent();
                    self.find_midis();
                    self.files_scroll = [0.0; 3];
                }
            }
            Cr::Starter => {
                self.edit();
                let demo = crate::create::template(1).patterns.swap_remove(0);
                let pat = &mut self.project.patterns[self.pattern];
                for (row, from) in pat.steps.iter_mut().zip(&demo.steps) {
                    row.iter_mut().zip(from.iter().cycle()).for_each(|(v, &d)| *v = d);
                }
            }
            Cr::Template(n) => {
                self.edit();
                self.project = crate::create::template(usize::from(n));
                (self.path, self.files, self.cursor) = (None, false, 0);
                self.section = RACK;
            }
            // Opened when the finger lifts, so the lists can be dragged along.
            Cr::Recent(_) => self.grab = Some(Grab::Level(self.files_scroll[1])),
            Cr::MidiFile(_) => self.grab = Some(Grab::Level(self.files_scroll[2])),
            Cr::Solo => {
                self.edit();
                let c = self.channel;
                self.project.channels[c].solo ^= true;
            }
            Cr::StripSolo(i) => {
                self.edit();
                self.project.strips[i].solo ^= true;
            }
            Cr::Click => self.click ^= true,
            Cr::CountIn => self.count_in ^= true,
            Cr::Ruler => {
                let g = self.lanes;
                let at = (g.step_at(self.tap.0).max(0.0) as u32) / self.project.bar_steps().max(1)
                    * self.project.bar_steps();
                self.grab = Some(Grab::Ruler(at, false));
            }
            Cr::AutoArrange => {
                self.edit();
                arrange::auto_arrange(&mut self.project, self.pattern);
                self.clip = None;
                say(s, "A song grown from the pattern: press UNDO to go back".into());
            }
            Cr::NextSection => {
                self.edit();
                let name = arrange::add_next(&mut self.project, self.pattern);
                self.clip = Some(self.project.clips.len() - 1);
                say(s, format!("{name} added at the end"));
            }
            Cr::Mark => {
                self.edit();
                self.project.toggle_marker(self.cursor);
            }
            Cr::Loop => {
                self.edit();
                let clip = self.clip.and_then(|i| self.project.clips.get(i));
                self.project.looped = match (self.project.looped, clip) {
                    (None, Some(c)) => Some((c.at, c.at + c.len)),
                    _ => None,
                };
            }
            Cr::Arrangement => {
                let n = self.project.arrangements.len();
                self.project.open_arrangement((self.project.arrangement + 1) % n);
                self.clip = None;
            }
            Cr::NewArrangement => {
                self.edit();
                self.project.add_arrangement();
                self.clip = None;
            }
            Cr::Launch => {
                self.launch ^= true;
                if !self.launch {
                    for c in &mut self.project.clips {
                        c.launched = false;
                    }
                }
            }
            Cr::Colour => {
                if let Some(i) = self.clip {
                    self.edit();
                    let c = &mut self.project.clips[i];
                    c.colour = (c.colour + 1) % COLOURS.len() as u8;
                }
            }
            Cr::Find => {
                self.finding ^= true;
                self.scroll[3] = 0.0;
            }
            Cr::LaneKind => self.lane = (self.lane + 1) % LANES.len(),
            Cr::NoteMute => {
                if let Some(i) = self.note {
                    self.edit();
                    if let Some(n) = self.notes().and_then(|n| n.get_mut(i)) {
                        n.mute ^= true;
                    }
                }
            }
            Cr::Export => self.export(s),
            Cr::ExportParts(stems) => self.export_parts(s, stems),
            Cr::TempoLane => self.tempo_press(),
            Cr::Metre => {
                self.edit();
                self.project.step_metre(self.cursor, &SIGS);
            }
            Cr::Reverse | Cr::Fit | Cr::Curve | Cr::Take => self.clip_edit(t),
            Cr::Format => {
                s.mix_menu = Some(crate::settings::Opt::SongFormat);
                s.menu_at = s.rect_of(Target::Create(t)).map_or(s.menu_at, |r| (r.x, r.y + r.h + 2.0));
            }
            Cr::Section(n) => {
                self.section = n;
                if n == PIANO {
                    self.centre_notes();
                }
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
                self.sel.clear();
                self.grab = Some(Grab::Level(self.scroll[0]));
            }
            // Muted when the finger lifts: held, it is soloed instead.
            Cr::Mute(_) => self.grab = Some(Grab::Level(self.scroll[0])),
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
                    *ins = crate::create::Insert::new((ins.kind + 1) % (EffectKind::ALL.len() as u8 + 1));
                }
            }
            Cr::Knob(n) => {
                if let Some((i, k)) = self.insert {
                    self.edit();
                    self.grab = Some(Grab::Level(self.project.strips[i].inserts[usize::from(k)].knobs[usize::from(n)]));
                }
            }
            Cr::InsertClose => self.insert = None,
            Cr::Eq(_) => self.edit(),
            Cr::Master(n) => self.desk_press(s, n),
            Cr::Rename(what) => self.rename(s, what),
            Cr::Send(i) => {
                self.edit();
                self.grab = Some(Grab::Level(self.project.strips[i].sends.first().map_or(0.5, |s| s.level)));
            }
            Cr::StripMute(i) => {
                self.edit();
                self.project.strips[i].mute ^= true;
            }
            Cr::NewStrip => {
                self.edit();
                let n = self.project.strips.len();
                self.project.add_strip(&format!("Bus {n}"));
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
                pat.resize(match pat.len {
                    16 => 32,
                    32 => 64,
                    _ => 16,
                });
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
            Cr::Select => self.lasso ^= true,
            Cr::Dup => self.duplicate(),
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
            Cr::Tool(k) => self.tool(usize::from(k)),
            Cr::Progression | Cr::Melody | Cr::Feel | Cr::Capture => self.idea(t),
            Cr::Beat => self.beat(),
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
            Cr::Ramp if self.place == 3 => {
                self.cue = (self.cue + 1) % s.lights.sfx.engine.devices().len().max(1);
                if let Some(i) = self.clip.filter(|&i| matches!(self.project.clips[i].kind, Kind::Cue(_))) {
                    self.edit();
                    self.project.clips[i].kind = Kind::Cue(self.cue);
                }
            }
            Cr::Ramp => {
                self.ramp = (self.ramp + 1) % RAMPS.len();
                let ramp = self.ramp;
                if let Some(i) = self.clip {
                    self.edit();
                    if let Kind::Automation { points, .. } = &mut self.project.clips[i].kind {
                        *points = ramp_points(ramp);
                    }
                }
            }
            // Taken when the finger lifts, so the list can be dragged along and a row dragged out of it.
            Cr::Item(_) => self.grab = Some(Grab::Level(self.scroll[3])),
            Cr::AddChannel => {
                if let Some((name, path)) = self.picked.clone() {
                    self.edit();
                    // A stem follows the song's tempo; a whole song or sound is kept as it is.
                    let edit = Edit { fit_tempo: self.browse == 2, ..Edit::default() };
                    self.channel = self.project.add_channel(&name, Sound::Sample(path, edit));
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

    /// Cuts the picked clip in two on the bar nearest its middle; the second plays on from the cut.
    fn split_clip(&mut self) {
        let Some(i) = self.clip else { return };
        let bar = self.project.bar_steps().max(1);
        let c = self.project.clips[i].clone();
        if c.len < 2 {
            return;
        }
        let cut = ((c.len / 2 + bar / 2) / bar * bar).clamp(1, c.len - 1);
        self.edit();
        self.project.cut_clip(i, c.at_ticks() + cut * STEP);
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

    /// Reads a MIDI file into a new pattern, opened in the piano roll.
    fn midi_in(&mut self, s: &mut State, path: &std::path::Path) {
        let before = self.project.clone();
        match std::fs::read(path).ok().and_then(|b| midi::import(&mut self.project, &b)) {
            Some(pat) => {
                self.history.keep(&before);
                self.dirty = true;
                self.pattern = pat;
                self.files = false;
                self.section = PIANO;
                say(s, format!("Read {} into {}", path.display(), self.project.patterns[pat].name));
            }
            None => say(s, format!("{} is not a MIDI file", path.display())),
        }
    }

    /// Runs the note tool `k` of [`TOOLS`] on the open channel's notes.
    fn tool(&mut self, k: usize) {
        self.edit();
        let (grid, picked, tool) = (self.snap_ticks(), self.note, TOOLS[k % TOOLS.len()].1);
        if self.sel.len() > 1 {
            // Worked on the chosen notes alone, which come back chosen.
            let mut sel = std::mem::take(&mut self.sel);
            sel.sort_unstable();
            sel.dedup();
            let Some(n) = self.notes() else { return };
            let mut part: Vec<Note> = sel.iter().filter_map(|&i| n.get(i).copied()).collect();
            let len = n.len();
            for &i in sel.iter().rev().filter(|&&i| i < len) {
                n.remove(i);
            }
            tools::apply(tool, &mut part, None, grid);
            let from = n.len();
            n.extend(part);
            self.sel = (from..n.len()).collect();
            self.note = None;
        } else if let Some(n) = self.notes() {
            let now = tools::apply(tool, n, picked, grid);
            self.note = now;
        }
        self.clamp();
    }

    /// The chosen notes, or the picked one, put again right after themselves and chosen in their place.
    fn duplicate(&mut self) {
        let picked: Vec<usize> = if self.sel.len() > 1 { self.sel.clone() } else { self.note.into_iter().collect() };
        if picked.is_empty() {
            return self.tool(tool_of(tools::Tool::Duplicate));
        }
        self.edit();
        let grid = self.snap_ticks().max(1);
        let Some(n) = self.notes() else { return };
        let part: Vec<Note> = picked.iter().filter_map(|&i| n.get(i).copied()).collect();
        let from = part.iter().map(|n| n.at).min().unwrap_or(0);
        let to = part.iter().map(|n| n.at + n.len).max().unwrap_or(0);
        let by = (to - from).div_ceil(grid) * grid;
        let first = n.len();
        n.extend(part.into_iter().map(|x| Note { at: x.at + by, ..x }));
        let made = first..n.len();
        if made.len() == 1 {
            self.note = Some(first);
            self.sel.clear();
        } else {
            self.sel = made.collect();
            self.note = None;
        }
    }

    /// The notes the box from `a` to `b` touches become the chosen ones.
    fn choose_within(&mut self, a: (f32, f32), b: (f32, f32)) {
        let g = self.piano;
        let (t0, t1) = (g.step_at(a.0.min(b.0)) * STEP as f32, g.step_at(a.0.max(b.0)) * STEP as f32);
        let (hi, lo) = (f32::from(HIGH) - g.row_at(a.1.min(b.1)), f32::from(HIGH) - g.row_at(a.1.max(b.1)));
        let Some(n) = self.notes() else { return };
        let hit = |x: &Note| {
            let p = f32::from(x.pitch);
            (x.at + x.len) as f32 > t0 && (x.at as f32) < t1 && p > lo && p - 1.0 < hi
        };
        let sel: Vec<usize> = n.iter().enumerate().filter(|(_, x)| hit(x)).map(|(i, _)| i).collect();
        self.note = (sel.len() == 1).then(|| sel[0]);
        self.sel = if sel.len() > 1 { sel } else { Vec::new() };
    }

    /// The roll scrolled so the open channel's notes are in the middle of it.
    fn centre_notes(&mut self) {
        let Some(n) = self.notes() else { return };
        if n.is_empty() {
            return;
        }
        let (lo, hi) = n.iter().fold((127u8, 0u8), |(lo, hi), x| (x.pitch.min(lo), x.pitch.max(hi)));
        let mid = (f32::from(lo) + f32::from(hi)) * 0.5;
        let rows = if self.piano.r.h > 0.0 { self.piano.r.h / KEY_ROW } else { 14.0 };
        self.piano_y = (f32::from(HIGH) - mid - rows * 0.5).clamp(0.0, f32::from(HIGH - LOW));
    }

    /// Puts an idea into the open channel's notes: added for a progression, melody or phrase, the feel
    /// worked over them in place.
    fn idea(&mut self, t: Cr) {
        let (root, scale, sig, bpm, snap) =
            (self.project.root, self.project.scale, self.project.sig.0, self.project.bpm, self.snap_ticks());
        let ticks = self.project.patterns[self.pattern].ticks();
        let new = match t {
            Cr::Progression => {
                self.idea[0] += 1;
                ideas::progression(root, scale, self.idea[0] - 1, sig)
            }
            Cr::Melody => {
                self.idea[1] += 1;
                ideas::melody(root, scale, self.idea[1] as u32, ticks)
            }
            Cr::Capture => self.capture.take(bpm, snap),
            _ => Vec::new(),
        };
        self.edit();
        let (feel, picked) = (self.idea[2], self.note);
        if t == Cr::Feel {
            self.idea[2] += 1;
        }
        let Some(n) = self.notes() else { return };
        if t == Cr::Feel {
            match picked.filter(|&i| i < n.len()) {
                Some(i) => ideas::feel(&mut n[i..=i], feel),
                None => ideas::feel(n, feel),
            }
        } else {
            n.extend(new);
        }
        self.clamp();
    }

    /// Lays the next style's beat over the first four channels' steps, the drums of a new project.
    fn beat(&mut self) {
        self.edit();
        let (_, rows) = ideas::BEATS[self.idea[3] % ideas::BEATS.len()];
        self.idea[3] += 1;
        let p = &mut self.project.patterns[self.pattern];
        for (steps, row) in p.steps.iter_mut().zip(rows) {
            for (i, v) in steps.iter_mut().enumerate() {
                *v = row[i % 16];
            }
        }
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
                if let Some((name, sound)) = sounds().get(i) {
                    self.edit();
                    self.channel = self.project.add_channel(name, sound.clone());
                    self.audition();
                    if self.pads_open() {
                        self.section = SOUND;
                    }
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
        } else if self.sel.len() > 1 {
            self.edit();
            let mut sel = std::mem::take(&mut self.sel);
            sel.sort_unstable();
            sel.dedup();
            if let Some(n) = self.notes() {
                let len = n.len();
                for &i in sel.iter().rev().filter(|&&i| i < len) {
                    n.remove(i);
                }
            }
            self.note = None;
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
        let pitch = (f32::from(HIGH) - g.row_at(y).floor()).clamp(f32::from(LOW), f32::from(HIGH)) as u8;
        let Some(notes) = self.project.patterns.get(self.pattern).and_then(|p| p.notes.get(self.channel)).cloned()
        else {
            return;
        };
        let found = notes.iter().position(|n| n.pitch == pitch && tick >= n.at && tick < n.at + n.len);
        self.pressed_at = Some(std::time::Instant::now());
        if found.is_none() && self.lasso {
            self.grab = Some(Grab::Lasso { from: (x, y), to: (x, y) });
            return;
        }
        self.edit();
        if let Some(i) = found {
            let n = notes[i];
            let end_x = g.r.x + ((n.at + n.len) as f32 / STEP as f32 - g.x0) * g.px;
            let end = end_x - x < 12.0;
            // A note of several chosen moves them all.
            if self.sel.len() > 1 && self.sel.contains(&i) {
                self.taken = self.sel.iter().map(|&k| notes[k]).collect();
                self.grab = Some(Grab::Group { i, end });
                return;
            }
            self.sel.clear();
            let fresh = self.note != Some(i);
            self.note = Some(i);
            self.slide = n.slide;
            self.grab = Some(Grab::Note { i, at: n.at, pitch: n.pitch, len: n.len, end, fresh, new: false });
            return;
        }
        self.sel.clear();
        let snap = self.snap_ticks();
        let at = tick / snap * snap;
        let len = self.note.and_then(|i| notes.get(i)).map_or(snap.max(STEP), |n| n.len);
        let slide = self.slide;
        let chord = CHORDS[self.chord].1;
        let Some(notes) = self.notes() else { return };
        let i = notes.len();
        for &up in chord {
            let p = pitch.saturating_add(up).min(127);
            notes.push(Note { slide, ..Note::new(at, len, p, 100) });
        }
        self.note = Some(i);
        self.grab = Some(Grab::Note { i, at, pitch, len, end: false, fresh: true, new: true });
    }

    /// The lower lane set under (x, y): the shown value of the notes starting near there, top the most.
    fn velocity_at(&mut self, (x, y): (f32, f32)) {
        let (g, r, lane) = (self.piano, self.vel_lane, self.lane);
        let tick = (g.step_at(x) * STEP as f32).max(0.0) as u32;
        let u = (1.0 - (y - r.y) / r.h.max(1.0)).clamp(0.0, 1.0);
        let snap = self.snap_ticks();
        if let Some(notes) = self.notes() {
            for n in notes.iter_mut().filter(|n| n.at.abs_diff(tick) < snap) {
                set_lane(n, lane, u);
            }
        }
    }

    fn lane_press(&mut self, (x, y): (f32, f32)) {
        let g = self.lanes;
        let step = g.step_at(x).max(0.0) as u32;
        let track = g.row_at(y).max(0.0) as usize;
        let found = self.project.clips.iter().position(|c| c.track == track && step >= c.at && step < c.at + c.len);
        // Launching, a tap starts the clip in place of the others on its track, or stops it.
        if self.launch {
            if let Some(i) = found {
                let on = !self.project.clips[i].launched;
                for c in self.project.clips.iter_mut().filter(|c| c.track == track) {
                    c.launched = false;
                }
                self.project.clips[i].launched = on;
                self.clip = Some(i);
            }
            return;
        }
        self.edit();
        self.touch.lane_edit = true;
        if let Some(i) = found {
            let c = &self.project.clips[i];
            let end_x = g.r.x + ((c.at + c.len) as f32 - g.x0) * g.px;
            // A chosen audio clip's fades are pulled by their handles along its title bar.
            let top = g.r.y + (c.track as f32 - g.y0) * g.row;
            if self.clip == Some(i) && matches!(c.kind, Kind::Audio(_)) && y - top < 18.0 {
                let fin = g.r.x + ((c.at + c.fades.0) as f32 - g.x0) * g.px;
                let fout = end_x - c.fades.1 as f32 * g.px;
                let out = (x - fout).abs() < (x - fin).abs();
                if (x - if out { fout } else { fin }).abs() < 16.0 {
                    let from = if out { c.fades.1 } else { c.fades.0 };
                    self.grab = Some(Grab::Fade { i, out, from });
                    return;
                }
            }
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
            0 => Clip::new(track, at, p.patterns[self.pattern].ticks() / STEP, Kind::Pattern(self.pattern)),
            1 => {
                let Some((_, path)) = self.picked.clone() else { return };
                let secs = sugar_decode::seconds(&path).unwrap_or(8.0);
                let len = ((secs / p.seconds_per_step()) as u32).max(1);
                Clip::new(track, at, len, Kind::Audio(path))
            }
            2 => {
                let strip = p.channels[self.channel].strip;
                Clip::new(
                    track,
                    at,
                    bar * 4,
                    Kind::Automation {
                        param: ParamId::new(strip as u16, Slot::Strip, STRIP_GAIN),
                        points: ramp_points(self.ramp),
                    },
                )
            }
            _ => Clip::new(track, at, bar, Kind::Cue(self.cue)),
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
        points.retain(|q| (q.at - share).abs() > near);
        let at = points.partition_point(|q| q.at < share);
        points.insert(at, Point::new(share, level));
    }

    fn drag(&mut self, t: Cr, x: f32, y: f32) {
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        let level = |v: f32, by: f32, lo: f32| (v + by).clamp(lo, 1.0);
        match (t, self.grab) {
            (Cr::Sound(sound::Sp::Wave), _) => self.sound_drag(x),
            (Cr::Pads(t), _) => self.pads_drag(t, x, y),
            (Cr::Volume(c), Some(Grab::Level(v))) => self.project.channels[c].volume = level(v, dx / 80.0, 0.0),
            (Cr::Fader(i), Some(Grab::Level(v))) => {
                self.project.strips[i].volume = mixer::gain(mixer::taper(v) - dy / 180.0);
            }
            (Cr::Pan(i), Some(Grab::Level(v))) => self.project.strips[i].pan = level(v, dx / 60.0, -1.0),
            (Cr::Knob(n), Some(Grab::Level(v))) => {
                if let Some((i, k)) = self.insert {
                    self.project.strips[i].inserts[usize::from(k)].knobs[usize::from(n)] =
                        level(v, (dx - dy) / 240.0, 0.0);
                }
            }
            (Cr::Lane, Some(Grab::Draw(i))) => self.draw_point(i, (x, y)),
            (Cr::Eq(b), _) => self.eq_drag(b, x, y),
            (Cr::Send(i), Some(Grab::Level(v))) => {
                if let Some(send) = self.project.strips[i].sends.first_mut() {
                    send.level = level(v, dx / 80.0, 0.0);
                }
            }
            (Cr::Step(c, k), Some(Grab::Step { vel, .. })) => {
                let v = (f32::from(vel) - dy).clamp(1.0, 127.0) as u8;
                self.project.patterns[self.pattern].steps[c][usize::from(k)] = v;
            }
            (Cr::Velocity, _) => self.velocity_at((x, y)),
            (Cr::Grid, Some(Grab::Lasso { from, .. })) => self.grab = Some(Grab::Lasso { from, to: (x, y) }),
            // Held still a moment on empty rows then dragged: the note just put down becomes a lasso.
            (Cr::Grid, Some(Grab::Note { i, at, pitch, new: true, .. }))
                if self.pressed_at.is_some_and(|t| t.elapsed() >= LONG_PRESS)
                    && self.open_note(i).is_some_and(|n| n.at == at && n.pitch == pitch) =>
            {
                if let Some(n) = self.notes() {
                    n.truncate(i);
                }
                self.note = None;
                self.grab = Some(Grab::Lasso { from: self.tap, to: (x, y) });
            }
            (Cr::Grid, Some(Grab::Group { end, .. })) => {
                let (g, snap) = (self.piano, self.snap_ticks() as f32);
                let by = ((dx / g.px * STEP as f32) / snap).round() * snap;
                let rows = (-dy / g.row).round() as i32;
                // The group keeps its shape: it stops where its first note or an edge would.
                let first = self.taken.iter().map(|n| n.at).min().unwrap_or(0) as f32;
                let by = by.max(-first);
                let (lo, hi) = self.taken.iter().fold((127, 0), |(lo, hi), n| (n.pitch.min(lo), n.pitch.max(hi)));
                let rows = rows.clamp(i32::from(LOW) - i32::from(lo), i32::from(HIGH) - i32::from(hi));
                let (sel, taken) = (self.sel.clone(), self.taken.clone());
                if let Some(notes) = self.notes() {
                    for (&k, t) in sel.iter().zip(&taken) {
                        let Some(n) = notes.get_mut(k) else { continue };
                        if end {
                            n.len = (t.len as f32 + by).max(snap) as u32;
                        } else {
                            n.at = (t.at as f32 + by) as u32;
                            n.pitch = (i32::from(t.pitch) + rows) as u8;
                        }
                    }
                }
            }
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
            (Cr::Lane, Some(Grab::Fade { i, out, from })) => {
                let by = (dx / self.lanes.px).round() as i64;
                let c = &mut self.project.clips[i];
                let other = if out { c.fades.0 } else { c.fades.1 };
                let v = (i64::from(from) + if out { -by } else { by }).clamp(0, i64::from(c.len - other.min(c.len)));
                if out { c.fades.1 = v as u32 } else { c.fades.0 = v as u32 }
            }
            (Cr::TempoLane, Some(Grab::Tempo { i, step, bpm, .. })) => {
                let tempo = &mut self.project.tempo;
                let lo = i.checked_sub(1).map_or(0, |k| tempo[k].0 + 1);
                let hi = tempo.get(i + 1).map_or(u32::MAX, |q| q.0 - 1);
                let to = ((step as f32 + dx / self.lanes.px) / 4.0).round() * 4.0;
                let r = self.touch.tempo_lane;
                let per = (TEMPO_HI - TEMPO_LO) / r.h.max(1.0);
                tempo[i] = ((to.max(0.0) as u32).clamp(lo, hi.max(lo)), (bpm - dy * per).clamp(40.0, 240.0).round());
            }
            (Cr::Item(_), Some(Grab::Level(from))) => self.scroll[3] = (from - dy).max(0.0),
            (Cr::Recent(_), Some(Grab::Level(from))) => self.files_scroll[1] = (from - dy).max(0.0),
            (Cr::MidiFile(_), Some(Grab::Level(from))) => self.files_scroll[2] = (from - dy).max(0.0),
            (Cr::Ruler, Some(Grab::Ruler(from, moved))) => {
                if !moved {
                    self.history.keep(&self.project);
                    self.grab = Some(Grab::Ruler(from, true));
                }
                let bar = self.project.bar_steps().max(1);
                let to = (self.lanes.step_at(x).max(0.0) as u32).div_ceil(bar) * bar;
                let (a, b) = (from.min(to), from.max(to + if to <= from { bar } else { 0 }));
                self.project.looped = (b > a).then_some((a, b));
            }
            (Cr::Step(..) | Cr::Channel(_) | Cr::Mute(_), Some(Grab::Level(from))) => {
                self.scroll[0] = (from - dy).max(0.0);
            }
            _ => {}
        }
    }

    /// A finger lifted: a tap on what was already chosen takes it away, a tap on a mixer control steps it.
    fn release(&mut self, s: &mut State, t: Cr, at: (f32, f32)) -> bool {
        if let Some(c) = self.carry.take() {
            self.grab = None;
            self.put_down(s, *c, at);
            return true;
        }
        if self.touch.pinch.take().is_some() {
            self.grab = None;
            return true;
        }
        if let Cr::Pads(t) = t {
            return self.pads_release(s, t, at);
        }
        let still = (at.0 - self.tap.0).hypot(at.1 - self.tap.1) < 6.0;
        let grab = self.grab.take();
        if let (Cr::Grid, Some(Grab::Lasso { from, .. })) = (t, grab) {
            self.choose_within(from, at);
            return true;
        }
        if !still {
            if let (Cr::Ruler, Some(Grab::Ruler(..))) = (t, grab) {
                self.dirty = true;
            }
            return grab.is_some();
        }
        match (t, grab) {
            // A tap on the ruler puts where playing starts; on a marker, there.
            (Cr::Ruler, Some(Grab::Ruler(bar, _))) => {
                let g = self.lanes;
                let near =
                    self.project.markers.iter().find(|m| ((m.at as f32 - g.x0) * g.px + g.r.x - at.0).abs() < 24.0);
                self.cursor = near.map_or(bar, |m| m.at);
            }
            (Cr::Grid, Some(Grab::Note { fresh: false, end: false, .. })) => self.delete(),
            // A tap on one of several chosen keeps only it.
            (Cr::Grid, Some(Grab::Group { i, .. })) => {
                self.sel.clear();
                self.note = Some(i);
            }
            (Cr::Lane, Some(Grab::Clip { fresh: false, end: false, .. })) => self.delete(),
            // A tap on a tempo point already there takes it away.
            (Cr::TempoLane, Some(Grab::Tempo { i, fresh: false, .. })) => {
                self.project.tempo.remove(i);
            }
            (Cr::Step(c, k), Some(Grab::Step { fresh: false, .. })) => {
                self.project.patterns[self.pattern].steps[c][usize::from(k)] = 0;
            }
            (Cr::Send(i), _) => {
                // Sends go to the strips after this one, then none.
                let n = self.project.strips.len();
                let st = &mut self.project.strips[i];
                let was = st.sends.first().copied();
                let to = was.map_or(i + 1, |x| x.to + 1);
                st.sends.clear();
                if i > 0 && to < n {
                    st.sends.push(SendTo { to, ..was.unwrap_or(SendTo { to, level: 0.5, pre: false }) });
                }
            }
            (Cr::Mute(c), Some(_)) => {
                self.edit();
                self.project.channels[c].mute ^= true;
            }
            (Cr::Item(i), Some(_)) if self.browse == 1 => self.pick_entry(s, i),
            (Cr::Item(i), Some(_)) => self.item(i),
            (Cr::Recent(i), _) => {
                if let Some(path) = self.recent.get(i).cloned() {
                    self.open_file(s, path);
                }
            }
            (Cr::MidiFile(i), _) => {
                if let Some(path) = self.midis.get(i).cloned() {
                    self.midi_in(s, &path);
                }
            }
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
            Key::Escape if self.files => self.files = false,
            Key::Escape if self.section == PIANO && (self.note.is_some() || !self.sel.is_empty()) => {
                self.note = None;
                self.sel.clear();
            }
            Key::Char('a') if m.ctrl && self.section == PIANO => {
                self.sel = (0..self.notes().map_or(0, |n| n.len())).collect();
                self.note = None;
            }
            Key::Char('d') if m.ctrl && self.section == PIANO => self.duplicate(),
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
        if self.pads_wheel(x, y, dy) {
            return true;
        }
        let Some(n) = self.bars.areas.iter().position(|a| a.hit(x, y)) else { return false };
        match (n, ctrl) {
            (1, true) => self.piano_px = (self.piano_px * if dy > 0.0 { 1.1 } else { 0.9 }).clamp(8.0, 80.0),
            (1, false) => self.piano_y = (self.piano_y - dy / KEY_ROW).clamp(0.0, f32::from(HIGH - LOW)),
            (2, true) => self.zoom_at(x, if dy > 0.0 { 1.1 } else { 0.9 }),
            (2, false) => self.song_x = (self.song_x - dy / self.song_px).max(0.0),
            _ => self.scroll[n] = (self.scroll[n] - dy).max(0.0),
        }
        true
    }

    fn paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        self.bars.areas = [Rect::new(0.0, 0.0, 0.0, 0.0); 4];
        // Wide, the browser stands docked in its own column and leaves the switcher.
        let wide = r.w >= WIDE;
        if wide && self.section == BROWSE {
            self.section = RACK;
        }
        if let Some(was) = self.bars.was.filter(|&w| w != self.section) {
            self.bars.swap = Some((was, crate::clock::now()));
        }
        self.bars.was = Some(self.section);
        let slide = self.bars.swap.map(|(from, at)| (from, kit::ease(at, kit::SLIDE)));
        let glide = slide.map_or(f32::from(self.section), |(from, k)| {
            f32::from(from) + (f32::from(self.section) - f32::from(from)) * k
        });
        self.bars.strip = None;
        self.bars.spill.clear();
        self.bars.spilt.clear();
        let body = if wide { self.desk_bar(p, s, r, glide) } else { self.phone_bar(p, s, r, glide) };
        let mark = p.mark();
        if self.files {
            self.files_panel(p, s, body);
            let k = self.bars.files_at.map_or(1.0, |at| kit::ease(at, kit::OPEN));
            p.fade_since(mark, (0.0, (1.0 - k) * kit::S4), k);
        } else {
            match self.section {
                RACK => self.rack(p, s, body),
                PIANO => self.piano_roll(p, s, body),
                SONG => self.playlist(p, s, body),
                MIXER => self.mixer(p, s, body),
                SOUND if self.pads_open() => self.pads_section(p, s, body),
                SOUND => self.sound_section(p, s, body),
                _ => self.browser(p, s, body),
            }
        }
        // A new section slides in from the side it lies on as it fades up.
        if let Some((from, k)) = slide {
            let side = if self.section > from { 1.0 } else { -1.0 };
            p.fade_since(mark, ((1.0 - k) * side * kit::S5, 0.0), k);
            if k >= 1.0 {
                self.bars.swap = None;
            }
        }
        if !wide {
            self.more_panel(p, s, r, body.y);
        }
        self.carried(p, s);
    }

    /// A desktop's bars: the transport, the docked browser and the view switcher; returns the room under them.
    fn desk_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect, glide: f32) -> Rect {
        let head = self.transport(p, s, r);
        let mut y = r.y + head;
        let shown = SECTIONS.len() - 1;
        let bw = (r.w * 0.2).clamp(240.0, 300.0);
        let dock = Rect::new(r.x, y, bw, r.y + r.h - y);
        p.rect(dock.x, dock.y, dock.w, dock.h, 0.0, kit::INK2);
        p.rect(dock.x + bw - 1.0, dock.y, 1.0, dock.h, 0.0, kit::LINE_SOFT);
        let inner = kit::header(p, dock, "BROWSER");
        self.browser(p, s, inner);
        let body = Rect::new(r.x + bw, y, r.w - bw, dock.h);
        // The view switcher: a segmented control kept to a readable width.
        let tw = (shown as f32 * 112.0).min(body.w - 2.0 * kit::S2);
        let bar = Rect::new(body.x + kit::S2, y + kit::S1, tw, kit::SWITCHER - kit::S2);
        let on = (usize::from(self.section), glide);
        kit::tabs(p, s, bar, &SECTIONS[..shown], on, |n| Target::Create(Cr::Section(n as u8)));
        y += kit::SWITCHER;
        p.rect(body.x, y - 1.0, body.w, 1.0, 0.0, kit::LINE_SOFT);
        Rect::new(body.x, y, body.w, r.y + r.h - y)
    }

    /// A phone's one bar: play and record, the sections, the open section's tools in the room left, undo and
    /// MORE for the rest. Too narrow for the tools beside them, they take a second row. Returns the room under.
    fn phone_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect, glide: f32) -> Rect {
        use kit::{Icon, Look};
        let row = TOUCH + 2.0 * kit::S1;
        let y = r.y + kit::S1;
        let roomy = r.w >= 640.0;
        let lit = |on: bool, tint: u32| if on { Look::On(tint) } else { Look::Plain };
        let play = Rect::new(r.x + kit::S2, y, TOUCH, TOUCH);
        let rec = Rect::new(play.x + TOUCH + kit::S1, y, TOUCH, TOUCH);
        let x = if roomy { rec.x + TOUCH + kit::S2 } else { rec.x };
        let more = Rect::new(r.x + r.w - kit::S2 - TOUCH, y, TOUCH, TOUCH);
        let undo = Rect::new(more.x - kit::S1 - TOUCH, y, TOUCH, TOUCH);
        let tw = (SECTIONS.len() as f32 * 52.0).min(more.x - kit::S1 - x);
        let right = if roomy { undo.x } else { more.x } - kit::S2;
        let room = right - (x + tw + kit::S2);
        let (strip, h) = if room >= 3.0 * TOUCH {
            (Rect::new(x + tw + kit::S2, y, room, TOUCH), row)
        } else {
            (Rect::new(r.x + kit::S2, y + row, r.w - 2.0 * kit::S2, TOUCH), 2.0 * row)
        };
        p.gradient(r.x, r.y, r.w, h, 0.0, kit::INK3, kit::INK2, 0.0, 0);
        p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, kit::LINE);
        let playing = self.playhead().is_some();
        let mark = if playing { Icon::Stop } else { Icon::Play };
        kit::icon_button(p, s, play, mark, lit(playing, kit::PLAY), Target::Create(Cr::Play));
        if roomy {
            kit::icon_button(p, s, rec, Icon::Rec, lit(self.recording, kit::REC), Target::Create(Cr::Record));
            kit::icon_button(p, s, undo, Icon::Undo, Look::Quiet, Target::Create(Cr::Undo));
        }
        let on = (usize::from(self.section), glide);
        kit::tabs(p, s, Rect::new(x, y, tw, TOUCH), &SECTIONS, on, |n| Target::Create(Cr::Section(n as u8)));
        kit::icon_button(p, s, more, Icon::More, lit(self.bars.more, SUGAR), Target::Create(Cr::More));
        self.bars.strip = Some(strip);
        Rect::new(r.x, r.y + h, r.w, r.h - h)
    }

    /// The MORE panel dropped under a phone's bar, easing open and shut: the tempo and metre, the transport's
    /// less used buttons, and the open section's tools the bar had no room for. A tap beside it shuts it.
    fn more_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, top: f32) {
        use kit::{Icon, Look};
        let k = self.bars.more_at.map_or(1.0, |at| kit::ease(at, kit::OPEN));
        let k = if self.bars.more { k } else { 1.0 - k };
        if k <= 0.0 && !self.bars.more {
            return;
        }
        if self.bars.more {
            hit(s, r, Target::Create(Cr::More));
        }
        let roomy = r.w >= 640.0;
        let format = crate::settings::format_of(&s.settings, crate::settings::Opt::SongFormat).kind().to_uppercase();
        let counting = self.live.as_ref().and_then(Live::counting);
        let beats = counting.map(|c| format!("{}", (c / (16.0 / f32::from(self.project.sig.1.max(1)))).ceil()));
        let armed = self.learn.as_ref().is_some_and(|l| l.armed().is_some());
        let mut items: Vec<(&str, bool, Cr)> = Vec::new();
        if !roomy {
            items.extend([("REC", self.recording, Cr::Record), ("UNDO", false, Cr::Undo)]);
        }
        items.extend([
            (beats.as_deref().unwrap_or("COUNT"), self.count_in, Cr::CountIn),
            ("CLICK", self.click, Cr::Click),
            (if armed { "MOVE" } else { "LEARN" }, self.learning, Cr::Learn),
            (if self.song { "SONG" } else { "PAT" }, self.song, Cr::Mode),
            ("REDO", false, Cr::Redo),
            ("SAVE", false, Cr::Save),
            ("FILE", false, Cr::Files),
            (&format, false, Cr::Format),
            (if self.job.is_some() { "..." } else { "EXPORT" }, true, Cr::Export),
        ]);
        let spill = std::mem::take(&mut self.bars.spill);
        let spilt = std::mem::take(&mut self.bars.spilt);
        let w = (r.w - 2.0 * kit::S2).min(400.0);
        let x = r.x + r.w - kit::S2 - w;
        let tempo_h = TOUCH + kit::S2;
        let inner = Rect::new(x, top + tempo_h, w, r.h);
        let own = lay(p, inner, items.iter().map(|i| i.0));
        let low = own.last().map_or(inner.y, |b| b.y + b.h + kit::S1);
        let theirs =
            lay(p, Rect::new(x, low + kit::HEADER - kit::S1, w, r.h), spill.iter().map(|i| &spilt[i.0.clone()]));
        let end = theirs.last().map_or(low, |b| b.y + b.h + kit::S1);
        // Its own layer, so the words of what lies under it stay under it.
        p.layer();
        let mark = p.mark();
        p.glow(x, top + kit::S1, w, end - top, kit::R3, 18.0, fade(rgb(0x000000), 0xa0));
        p.outlined(x, top, w, end + kit::S1 - top, kit::R3, kit::INK2, 1.0, kit::LINE);
        hit(s, Rect::new(x, top, w, end + kit::S1 - top), Target::Create(Cr::Shield));
        // The tempo between its steps, and the metre beside them.
        let ty = top + kit::S1;
        kit::icon_button(
            p,
            s,
            Rect::new(x + kit::S2, ty, TOUCH, TOUCH),
            Icon::Minus,
            Look::Plain,
            Target::Create(Cr::Tempo(-1)),
        );
        let tb = Rect::new(x + kit::S2 + TOUCH, ty, 72.0, TOUCH);
        kit::centred(p, Rect::new(tb.x, tb.y + 2.0, tb.w, 26.0), kit::TITLE, &format!("{:.0}", self.project.bpm));
        kit::centred(p, Rect::new(tb.x, tb.y + 26.0, tb.w, 16.0), kit::CAPTION, "BPM");
        let plus = Rect::new(tb.x + tb.w, ty, TOUCH, TOUCH);
        kit::icon_button(p, s, plus, Icon::Plus, Look::Plain, Target::Create(Cr::Tempo(1)));
        let sig = format!("{}/{}", self.project.sig.0, self.project.sig.1);
        kit::button(
            p,
            s,
            Rect::new(plus.x + TOUCH + kit::S2, ty, 64.0, TOUCH),
            &sig,
            Look::Plain,
            Target::Create(Cr::Sig),
        );
        for (b, &(label, on, t)) in own.into_iter().zip(&items) {
            chip(p, s, b, label, on, t);
        }
        if !spill.is_empty() {
            p.text(x + kit::S3, low + kit::HEADER * 0.5 + 1.0, kit::CAPTION, "TOOLS");
        }
        for (b, (label, on, t)) in theirs.into_iter().zip(&spill) {
            chip(p, s, b, &spilt[label.clone()], *on, *t);
        }
        (self.bars.spill, self.bars.spilt) = (spill, spilt);
        p.fade_since(mark, (0.0, (1.0 - k) * -kit::S4), k);
    }

    /// The transport and project bar; returns its height. Three groups: playing (play, record, count-in, click,
    /// learn, pattern or song), the display (where, tempo, metre), and the project (undo, redo, files, export).
    fn transport(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        use kit::{Icon, Look};
        let h = kit::BAR;
        p.gradient(r.x, r.y, r.w, h, 0.0, kit::INK3, kit::INK2, 0.0, 0);
        p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, kit::LINE);
        let y = r.y + (h - TOUCH) * 0.5;
        let playing = self.playhead().is_some();
        // Counting in, the bars to go stand on the count-in button.
        let format = crate::settings::format_of(&s.settings, crate::settings::Opt::SongFormat).kind().to_uppercase();
        let counting = self.live.as_ref().and_then(Live::counting);
        let beats = counting.map(|c| format!("{}", (c / (16.0 / f32::from(self.project.sig.1.max(1)))).ceil()));
        let armed = self.learn.as_ref().is_some_and(|l| l.armed().is_some());
        let sig = format!("{}/{}", self.project.sig.0, self.project.sig.1);
        let lit = |on: bool, tint: u32| if on { Look::On(tint) } else { Look::Plain };
        let left = [
            (beats.as_deref().unwrap_or("COUNT"), lit(self.count_in, SUGAR), Cr::CountIn),
            (if armed { "MOVE" } else { "LEARN" }, lit(self.learning, kit::NOTE), Cr::Learn),
            (if self.song { "SONG" } else { "PAT" }, lit(self.song, SUGAR), Cr::Mode),
        ];
        let export = if self.job.is_some() { "..." } else { "EXPORT" };
        let own = [
            ("SAVE", Look::Quiet, Cr::Save),
            ("FILE", Look::Quiet, Cr::Files),
            (&format, Look::Quiet, Cr::Format),
            (export, Look::On(SUGAR), Cr::Export),
        ];
        // Labels padded then gaps shrunk to fit: nothing may cover its neighbour, nothing is under a touch wide.
        let tempo_w = p.text_width(kit::TITLE, "000") + 4.0;
        let sized = |pad: f32| {
            let width = |l: &str| (p.text_width(kit::LABEL, l) + pad).max(TOUCH);
            let lw: Vec<f32> = left.iter().map(|(l, ..)| width(l)).collect();
            let rw: Vec<f32> = own.iter().map(|(l, ..)| width(l)).collect();
            let sig_w = width(&sig);
            let fixed = 7.0 * TOUCH + tempo_w + sig_w + lw.iter().sum::<f32>() + rw.iter().sum::<f32>();
            (lw, rw, sig_w, fixed)
        };
        const GAPS: f32 = 14.0;
        let fits = |pad: f32| sized(pad).3 + GAPS * kit::S1 + 2.0 * (kit::S2 + kit::S4) <= r.w;
        let (lw, rw, sig_w, fixed) = sized([24.0, 16.0, 8.0].into_iter().find(|&pad| fits(pad)).unwrap_or(2.0));
        let spare = r.w - fixed;
        let gap = (spare / 24.0).clamp(1.0, kit::S1);
        let margin = ((spare - GAPS * gap) / 2.0).clamp(1.0, kit::S2);
        let group = ((spare - GAPS * gap - 2.0 * margin) / 2.0).clamp(gap, kit::S5);
        let mut x = r.x + margin;
        // Play and record lead, larger and lit in their own colours.
        let mark = if playing { Icon::Stop } else { Icon::Play };
        let play = Rect::new(x, y, TOUCH, TOUCH);
        kit::icon_button(p, s, play, mark, lit(playing, kit::PLAY), Target::Create(Cr::Play));
        x += play.w + gap;
        let rec = Rect::new(x, y, TOUCH, TOUCH);
        kit::icon_button(p, s, rec, Icon::Rec, lit(self.recording, kit::REC), Target::Create(Cr::Record));
        x += TOUCH + gap;
        let click = Rect::new(x, y, TOUCH, TOUCH);
        kit::icon_button(p, s, click, Icon::Click, lit(self.click, SUGAR), Target::Create(Cr::Click));
        x += TOUCH + gap;
        for ((label, look, t), w) in left.into_iter().zip(lw) {
            kit::button(p, s, Rect::new(x, y, w, TOUCH), label, look, Target::Create(t));
            x += w + gap;
        }
        x += group - gap;
        // The display: a dark well with where the playhead is, the tempo between its steps, and the metre.
        let well = Rect::new(x, y, 2.0 * TOUCH + tempo_w + gap + sig_w, TOUCH);
        p.outlined(well.x, well.y, well.w, well.h, kit::R2, kit::INK0, 1.0, kit::LINE_SOFT);
        kit::icon_button(p, s, Rect::new(x, y, TOUCH, TOUCH), Icon::Minus, Look::Quiet, Target::Create(Cr::Tempo(-1)));
        let bpm = format!("{:.0}", self.project.bpm);
        let tb = Rect::new(x + TOUCH, y, tempo_w, TOUCH);
        kit::centred(p, Rect::new(tb.x, tb.y + 2.0, tb.w, 26.0), kit::TITLE, &bpm);
        kit::centred(p, Rect::new(tb.x, tb.y + 26.0, tb.w, 16.0), kit::CAPTION, "BPM");
        let plus = Rect::new(tb.x + tb.w, y, TOUCH, TOUCH);
        kit::icon_button(p, s, plus, Icon::Plus, Look::Quiet, Target::Create(Cr::Tempo(1)));
        let sb = Rect::new(plus.x + TOUCH + gap, y, sig_w, TOUCH);
        p.rect(sb.x - gap * 0.5 - 0.5, y + 10.0, 1.0, TOUCH - 20.0, 0.0, kit::LINE);
        kit::button(p, s, sb, &sig, Look::Quiet, Target::Create(Cr::Sig));
        x = sb.x + sb.w + gap;
        let all: f32 = rw.iter().sum::<f32>() + 2.0 * TOUCH + gap * (own.len() + 2) as f32;
        let mut bx = (r.x + r.w - margin - all).max(x - gap + group);
        // Where the music is, large, in the room left; the project's name when stopped.
        let free = bx - x - group;
        if free > 72.0 {
            let (text, st) = match self.playhead() {
                Some(at) => {
                    let bar = self.project.bar_steps() as f32;
                    let t =
                        format!("{}.{}.{}", (at / bar) as u32 + 1, (at % bar / 4.0) as u32 + 1, (at % 4.0) as u32 + 1);
                    (t, Style { colour: kit::PLAY, ..kit::NUMBER })
                }
                None if free > 140.0 => (self.project.name.clone(), Style { colour: kit::TEXT2, ..kit::BODY }),
                None => (String::new(), kit::BODY),
            };
            p.text_in(x + group, y + TOUCH * 0.5 + st.px * 0.36, free, st, &text);
        }
        for (mark, t) in [(Icon::Undo, Cr::Undo), (Icon::Redo, Cr::Redo)] {
            kit::icon_button(p, s, Rect::new(bx, y, TOUCH, TOUCH), mark, Look::Quiet, Target::Create(t));
            bx += TOUCH + gap;
        }
        bx += gap;
        for ((label, look, t), w) in own.into_iter().zip(rw) {
            kit::button(p, s, Rect::new(bx, y, w, TOUCH), label, look, Target::Create(t));
            bx += w + gap;
        }
        h
    }

    /// A row of tool buttons along the top of `r`, onto more rows when narrow; on a phone they stand in the bar's
    /// room instead and those past it wait in the MORE panel. Where the last ended, and the height taken.
    fn tool_row(&mut self, p: &mut Painter, s: &mut State, r: Rect, items: &[(&str, bool, Cr)]) -> (f32, f32) {
        tool_row(&mut self.bars, p, s, r, items)
    }

    fn pattern_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        // The open channel's fills and rotations in place of the patterns, while TOOLS is on.
        if self.note_tools {
            let solo = self.project.channels[self.channel].solo;
            let mut row: Vec<(&str, bool, Cr)> = vec![("DONE", true, Cr::NoteTools), ("SOLO", solo, Cr::Solo)];
            row.extend(FILLS.iter().enumerate().map(|(k, (l, _))| (*l, false, Cr::Fill(k as u8))));
            let beat = format!("{} BEAT", ideas::BEATS[self.idea[3] % ideas::BEATS.len()].0);
            row.push((beat.as_str(), false, Cr::Beat));
            return self.tool_row(p, s, r, &row).1;
        }
        // On a phone: the pattern's name between its steps, the open channel's volume, the rest as tools.
        if let Some(st) = self.bars.strip.take() {
            let c = self.channel;
            let mut x = chip(p, s, Rect::new(st.x, st.y, TOUCH, TOUCH), "<", false, Cr::Pattern(-1));
            let name = &self.project.patterns[self.pattern].name;
            p.text_in(x + kit::S2, st.y + 29.0, 64.0, Style { weight: Weight::Bold, ..BODY }, name);
            x = chip(p, s, Rect::new(x + 72.0, st.y, TOUCH, TOUCH), ">", false, Cr::Pattern(1)) + kit::S1;
            let ch = &self.project.channels[c];
            let vb = Rect::new(x, st.y, TOUCH, TOUCH);
            look::knob(p, vb.x + vb.w * 0.5, vb.y + vb.h * 0.5 - 4.0, 14.0, ch.volume, look::hue(c), "VOL");
            hit(s, vb, Target::Create(Cr::Volume(c)));
            x += TOUCH + kit::S1;
            let len = format!("{} STEPS", self.project.patterns[self.pattern].len);
            let route = format!("MIX {}", ch.strip);
            let rest = [
                ("TOOLS", false, Cr::NoteTools),
                ("NEW", false, Cr::NewPattern),
                ("CLONE", false, Cr::ClonePattern),
                (len.as_str(), false, Cr::Length),
                (route.as_str(), false, Cr::Route(c)),
            ];
            self.bars.strip = Some(Rect::new(x, st.y, st.x + st.w - x, TOUCH));
            self.tool_row(p, s, r, &rest);
            return 0.0;
        }
        let y = r.y + 4.0;
        let mut x = chip(p, s, Rect::new(r.x + 8.0, y, TOUCH, TOUCH), "<", false, Cr::Pattern(-1));
        let name = &self.project.patterns[self.pattern].name;
        p.text_in(x + 10.0, y + 29.0, 100.0, Style { weight: Weight::Bold, ..BODY }, name);
        x += 112.0;
        x = chip(p, s, Rect::new(x, y, TOUCH, TOUCH), ">", false, Cr::Pattern(1)) + 6.0;
        x = chip(p, s, Rect::new(x, y, TOUCH, TOUCH), "NEW", false, Cr::NewPattern) + 6.0;
        x = chip(p, s, Rect::new(x, y, 56.0, TOUCH), "CLONE", false, Cr::ClonePattern) + 6.0;
        let len = format!("{} STEPS", self.project.patterns[self.pattern].len);
        if x + 90.0 < r.x + r.w {
            x = chip(p, s, Rect::new(x, y, 84.0, TOUCH), &len, false, Cr::Length) + 6.0;
        }
        let w = (p.text_width(LABEL, "TOOLS") + 20.0).max(TOUCH);
        // Narrow, the open channel's volume and route stand here instead of on every row.
        let c = self.channel;
        if r.w < RACK_WIDE && x + TOUCH * 2.0 + w + 20.0 < r.x + r.w {
            let ch = &self.project.channels[c];
            let vb = Rect::new(x, y, TOUCH, TOUCH);
            look::knob(p, vb.x + vb.w * 0.5, vb.y + vb.h * 0.5 - 4.0, 14.0, ch.volume, look::hue(c), "VOL");
            hit(s, vb, Target::Create(Cr::Volume(c)));
            let route = format!("MIX {}", ch.strip);
            x = chip(p, s, Rect::new(x + TOUCH + 4.0, y, TOUCH, TOUCH), &route, false, Cr::Route(c)) + 6.0;
        }
        chip(p, s, Rect::new(x.min(r.x + r.w - w - 8.0), y, w, TOUCH), "TOOLS", false, Cr::NoteTools);
        TOUCH + 8.0
    }

    /// New from a template, the recent projects, and MIDI files to read in, side by side.
    fn files_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let w = (r.w - 32.0) / 3.0;
        let heads = ["NEW FROM", "RECENT", "MIDI FILES"];
        for (k, head) in heads.iter().enumerate() {
            let x = r.x + 8.0 + k as f32 * (w + 8.0);
            p.text(x + 4.0, r.y + 28.0, Style { colour: DIM, ..SMALL }, head);
            // The open pattern written out as a MIDI file, beside the ones to read in.
            if k == 2 {
                chip(p, s, Rect::new(x + w - 96.0, r.y + 4.0, 96.0, 36.0), "SAVE MIDI", false, Cr::MidiOut);
            }
            let list = Rect::new(x, r.y + 44.0, w, r.h - 48.0);
            let names: Vec<(String, String)> = match k {
                0 => TEMPLATES.iter().map(|t| ((*t).to_owned(), String::new())).collect(),
                1 => self.recent.iter().map(|p| (stem(p), String::new())).collect(),
                _ => self.midis.iter().map(|p| (stem(p), p.parent().map(stem).unwrap_or_default())).collect(),
            };
            if names.is_empty() {
                let why = if k == 1 { "Nothing kept yet: Save keeps a project" } else { "No .mid files found" };
                p.text_in(x + 4.0, list.y + 20.0, w - 8.0, SMALL, why);
                continue;
            }
            let room = (names.len() as f32 * ROW - list.h).max(0.0);
            self.files_scroll[k] = self.files_scroll[k].min(room);
            let first = (self.files_scroll[k] / ROW).floor() as usize;
            for (i, (name, from)) in names.iter().enumerate().skip(first) {
                let ry = list.y + i as f32 * ROW - self.files_scroll[k];
                if ry + ROW > list.y + list.h {
                    break;
                }
                let b = Rect::new(x, ry.max(list.y) + 2.0, w, ROW - 4.0);
                let t = match k {
                    0 => Cr::Template(i as u8),
                    1 => Cr::Recent(i),
                    _ => Cr::MidiFile(i),
                };
                p.rect(b.x, b.y, b.w, b.h, 6.0, if s.pressed(Target::Create(t)) { kit::INK4 } else { kit::INK3 });
                let y = if from.is_empty() { b.y + b.h * 0.5 + 5.0 } else { b.y + 19.0 };
                p.text_in(b.x + 10.0, y, b.w - 20.0, BODY, name);
                if !from.is_empty() {
                    p.text_in(b.x + 10.0, b.y + 36.0, b.w - 20.0, Style { colour: DIM, ..SMALL }, from);
                }
                hit(s, b, Target::Create(t));
            }
        }
    }

    fn rack(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let top = self.pattern_bar(p, s, r);
        let r = Rect::new(r.x, r.y + top, r.w, r.h - top);
        self.bars.areas[0] = r;
        // Narrow, a row is its name and light, the steps a finger wide; wide, a knob and the route join them.
        let wide = r.w >= RACK_WIDE;
        let name_w = if wide { 150.0 } else { 60.0 };
        let left = 2.0 + name_w + TOUCH + if wide { TOUCH * 2.0 + 8.0 } else { 0.0 } + 2.0;
        let pat = &self.project.patterns[self.pattern];
        let len = pat.len as usize;
        let room = r.w - left - 2.0;
        // As many steps as fit at a touchable size, a page of whole beats at a time.
        let fit = (((room / TOUCH) as usize) / 4 * 4).clamp(4, len.max(4));
        let pages = len.div_ceil(fit);
        let page = self.scroll[1] as usize % pages.max(1);
        let cell = (room / fit as f32).min(64.0);
        let shown = page * fit..(page * fit + fit).min(len);
        let x0 = r.x + left - (page * fit) as f32 * cell;
        let playing = self.playhead().filter(|_| !self.song).map(|a| a as usize % len.max(1));
        // The ruler: each beat numbered, the bar's first brighter, the step playing lit.
        let rule = 18.0;
        let bar = self.project.bar_steps() as usize;
        for k in shown.clone() {
            let cx = x0 + k as f32 * cell;
            if playing == Some(k) {
                p.rect(cx + 2.0, r.y + 2.0, cell - 4.0, rule - 4.0, 3.0, fade(look::HEAD, 0x30));
            }
            if k % 4 == 0 {
                let ink = if k % bar.max(1) == 0 { TEXT } else { DIM };
                let label = format!("{}", k / 4 + 1);
                p.text(cx + 4.0, r.y + 13.0, Style::new(9.0, Weight::Bold, ink), &label);
            }
        }
        let rows_r = Rect::new(r.x, r.y + rule, r.w, r.h - rule);
        let rows = self.project.channels.len();
        let room = (rows as f32 * ROW + ROW - rows_r.h).max(0.0);
        self.scroll[0] = self.scroll[0].min(room);
        for c in 0..rows {
            let y = rows_r.y + c as f32 * ROW - self.scroll[0];
            if y < rows_r.y - 0.5 || y + ROW > rows_r.y + rows_r.h + 0.5 {
                continue;
            }
            let ch = &self.project.channels[c];
            let (on, tint) = (c == self.channel, look::hue(c));
            if on {
                p.rect(r.x, y + 1.0, left + cell * shown.len() as f32, ROW - 2.0, 4.0, fade(tint, 0x12));
            }
            let nb = Rect::new(r.x + 2.0, y + 4.0, name_w, ROW - 8.0);
            let fill = if on { look::mix(tint, rgb(0x161618), 0.55) } else { theme::RAISED };
            p.rect(nb.x, nb.y, nb.w, nb.h, 6.0, fill);
            p.rect(nb.x, nb.y + 6.0, 3.0, nb.h - 12.0, 1.5, tint);
            p.text_in(nb.x + 10.0, nb.y + nb.h * 0.5 + 4.5, nb.w - 14.0, BODY, &ch.name);
            hit(s, nb, Target::Create(Cr::Channel(c)));
            let mb = Rect::new(nb.x + nb.w, y, TOUCH, ROW);
            look::light(p, mb.x + mb.w * 0.5, mb.y + mb.h * 0.5, tint, !ch.mute, ch.solo);
            hit(s, mb, Target::Create(Cr::Mute(c)));
            if wide {
                let vb = Rect::new(mb.x + mb.w, y, TOUCH, ROW);
                look::knob(p, vb.x + vb.w * 0.5, vb.y + vb.h * 0.5 - 4.0, 14.0, ch.volume, tint, "VOL");
                hit(s, vb, Target::Create(Cr::Volume(c)));
                let route = format!("MIX {}", ch.strip);
                chip(p, s, Rect::new(vb.x + vb.w + 4.0, y + 4.0, TOUCH, ROW - 8.0), &route, false, Cr::Route(c));
            }
            for (k, &v) in pat.steps[c].iter().enumerate() {
                if !shown.contains(&k) {
                    continue;
                }
                let cx = x0 + k as f32 * cell;
                let b = Rect::new(cx + 2.0, y + 4.0, cell - 4.0, ROW - 8.0);
                look::pad(p, b, v, tint, k / 4, playing == Some(k));
                hit(s, Rect::new(cx, y, cell, ROW), Target::Create(Cr::Step(c, k as u16)));
            }
        }
        if rows > 0 && pat.steps.iter().flatten().all(|&v| v == 0) && pat.notes.iter().all(Vec::is_empty) {
            let w = (r.w - left - 24.0).min(220.0);
            let b = Rect::new(
                r.x + left + 4.0,
                rows_r.y + (rows_r.h - TOUCH).min(ROW * rows as f32 - TOUCH).max(0.0) * 0.5,
                w,
                TOUCH,
            );
            p.glow(b.x, b.y + 2.0, b.w, b.h, 10.0, 10.0, fade(SUGAR, 0x50));
            p.gradient(b.x, b.y, b.w, b.h, 10.0, look::mix(SUGAR, look::HEAD, 0.2), SUGAR, 0.0, 0);
            theme::centred(p, b, Style { colour: ON_SUGAR, ..LABEL }, "MAKE A BEAT");
            hit(s, b, Target::Create(Cr::Starter));
        }
        let y = rows_r.y + rows as f32 * ROW - self.scroll[0];
        if y < r.y + r.h - 8.0 {
            let mut x =
                chip(p, s, Rect::new(r.x + 4.0, y + 4.0, 132.0, TOUCH), "REMOVE CHANNEL", false, Cr::RemoveChannel);
            if pages > 1 {
                let label = format!("STEPS {}-{}", shown.start + 1, shown.end);
                x = chip(p, s, Rect::new(x + 6.0, y + 4.0, 100.0, TOUCH), &label, false, Cr::Page);
            }
            let hint = "Drag a step up or down for its velocity; add sounds from BROWSE";
            p.text_in(x + 12.0, y + 32.0, r.x + r.w - x - 16.0, SMALL, hint);
        }
    }

    fn piano_roll(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        // The tools: the channel drawn, the snap, the chord a tap stamps, the scale lit, slides and ghosts.
        let ch = self.project.channels[self.channel].name.clone();
        let snap = SNAPS[self.snap].0;
        let root = NAMES[usize::from(self.project.root)];
        let scale = SCALES[self.project.scale].0;
        let chord = CHORDS[self.chord].0;
        let open = &self.project.patterns[self.pattern].notes[self.channel];
        let muted = self.note.and_then(|i| open.get(i)).is_some_and(|n| n.mute);
        let tools_of = [
            (ch.as_str(), true, Cr::Section(RACK)),
            (snap, false, Cr::Snap),
            (chord, self.chord > 0, Cr::Chord),
            (root, false, Cr::Root),
            (scale, false, Cr::Scale),
            ("SLIDE", self.slide, Cr::Slide),
            ("GHOST", self.ghost, Cr::Ghost),
            ("SELECT", self.lasso, Cr::Select),
            ("DUP", false, Cr::Dup),
            ("MUTE", muted, Cr::NoteMute),
            ("DEL", false, Cr::Delete),
            ("TOOLS", false, Cr::NoteTools),
        ];
        let mut row: Vec<(&str, bool, Cr)> = vec![("DONE", true, Cr::NoteTools)];
        row.extend(TOOLS.iter().enumerate().map(|(k, (l, _))| (*l, false, Cr::Tool(k as u8))));
        row.push(("FIT SCALE", false, Cr::ToScale));
        let feel = format!("{} FEEL", ideas::FEELS[self.idea[2] % ideas::FEELS.len()].0);
        let prog = ideas::PROGRESSIONS[self.idea[0] % ideas::PROGRESSIONS.len()].0;
        row.extend([
            (prog, false, Cr::Progression),
            ("MELODY", false, Cr::Melody),
            (feel.as_str(), false, Cr::Feel),
            ("CATCH LAST", !self.capture.is_empty(), Cr::Capture),
        ]);
        let (_, top) = self.tool_row(p, s, r, if self.note_tools { &row } else { &tools_of });
        let vel_h = ((r.h - top) * 0.16).clamp(64.0, 120.0);
        let keys = TOUCH + 2.0;
        let g = Rect::new(r.x + keys, r.y + top + 14.0, r.w - keys, r.h - top - 14.0 - vel_h);
        self.bars.areas[1] = Rect::new(r.x, g.y, r.w, g.h);
        let rows = f32::from(HIGH - LOW) + 1.0;
        self.piano_y = self.piano_y.min((rows - g.h / KEY_ROW).max(0.0));
        let grid = Grid { r: g, px: self.piano_px, x0: self.piano_x, y0: self.piano_y, row: KEY_ROW };
        self.piano = grid;
        let pat = &self.project.patterns[self.pattern];
        let (root, sc) = (self.project.root, self.project.scale);
        let tint = look::hue(self.channel);
        let open = &pat.notes[self.channel];
        let mut chosen = vec![false; open.len()];
        for &i in self.sel.iter().chain(self.note.as_ref()) {
            if let Some(c) = chosen.get_mut(i) {
                *c = true;
            }
        }
        // The pitches held by chosen notes light their keys.
        let mut held = [false; 128];
        for (n, _) in open.iter().zip(&chosen).filter(|(_, c)| **c) {
            held[usize::from(n.pitch.min(127))] = true;
        }
        p.rect(g.x, g.y, g.w, g.h, 0.0, look::GROUND);
        // The rows and the keyboard strip; the root's row edged in the channel's hue.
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
            let (top, h) = (py.max(g.y), (py + KEY_ROW).min(g.y + g.h) - py.max(g.y));
            look::key(p, r.x, top, keys - 2.0, h, pitch, held[usize::from(pitch)]);
            let row = if in_scale(pitch, root, sc) { look::ROW_IN } else { look::ROW_OUT };
            p.rect(g.x, top, g.w, h - 1.0, 0.0, row);
            if pitch % 12 == root && h > 2.0 {
                p.rect(g.x, top + h - 1.0, g.w, 1.0, 0.0, fade(tint, 0x38));
            }
        }
        p.rect(r.x + keys - 2.0, g.y, 2.0, g.h, 0.0, rgb(0x050506));
        // The sixteenth, beat and bar lines, and the ruler's bar numbers.
        let bar = self.project.bar_steps() as f32;
        p.rect(g.x, g.y - 14.0, g.w, 14.0, 0.0, theme::CONTROL);
        let mut k = self.piano_x.floor();
        while k < self.piano_x + g.w / self.piano_px {
            let lx = g.x + (k - self.piano_x) * self.piano_px;
            let colour = if k % bar == 0.0 {
                look::BAR
            } else if k % 4.0 == 0.0 {
                look::BEAT
            } else if self.piano_px >= 12.0 {
                look::SIXTEENTH
            } else {
                0
            };
            if colour != 0 {
                p.rect(lx, g.y, 1.0, g.h, 0.0, colour);
            }
            if k % bar == 0.0 {
                p.rect(lx, g.y - 14.0, 1.0, 14.0, 0.0, look::BAR);
                let label = format!("{}", (k / bar) as u32 + 1);
                p.text(lx + 4.0, g.y - 3.0, Style::new(9.0, Weight::Bold, TEXT), &label);
            } else if k % 4.0 == 0.0 {
                p.rect(lx, g.y - 4.0, 1.0, 4.0, 0.0, look::BEAT);
            }
            k += 1.0;
        }
        let place = |n: &Note| {
            let x = g.x + (n.at as f32 / STEP as f32 - grid.x0) * grid.px;
            let y = g.y + (f32::from(HIGH) - f32::from(n.pitch) - grid.y0) * KEY_ROW;
            Rect::new(x, y + 0.5, (n.len as f32 / STEP as f32 * grid.px - 1.0).max(3.0), KEY_ROW - 1.0)
        };
        let inside = |b: &Rect| b.x + b.w > g.x && b.x < g.x + g.w && b.y >= g.y - 0.5 && b.y + b.h <= g.y + g.h + 0.5;
        let clip = |b: Rect| Rect::new(b.x.max(g.x), b.y, b.w - (g.x - b.x).max(0.0), b.h);
        // The other channels' notes as ghosts in their own hues, to write against.
        if self.ghost {
            for (c, notes) in pat.notes.iter().enumerate().filter(|(c, _)| *c != self.channel) {
                let hue = look::hue(c);
                for n in notes {
                    let b = place(n);
                    if inside(&b) {
                        let b = clip(b);
                        p.outlined(b.x, b.y, b.w, b.h, 3.0, fade(hue, 0x1c), 1.0, fade(hue, 0x50));
                    }
                }
            }
        }
        for (i, n) in open.iter().enumerate() {
            let b = place(n);
            if !inside(&b) {
                continue;
            }
            look::note(p, clip(b), tint, n.vel, n.chance, chosen[i], n.mute, n.pitch);
            if n.slide {
                p.line((b.x, b.y + b.h), (b.x + 8.0_f32.min(b.w), b.y), 1.5, look::HEAD);
            }
        }
        if let Some(Grab::Lasso { from, to }) = self.grab {
            let (x0, y0) = (from.0.min(to.0).max(g.x), from.1.min(to.1).max(g.y));
            let (x1, y1) = (from.0.max(to.0).min(g.x + g.w), from.1.max(to.1).min(g.y + g.h));
            p.outlined(x0, y0, x1 - x0, y1 - y0, 2.0, fade(look::HEAD, 0x14), 1.0, fade(look::HEAD, 0xa0));
        }
        if let Some(at) = self.playhead().filter(|_| !self.song) {
            let lx = g.x + (at - self.piano_x) * self.piano_px;
            if lx >= g.x && lx < g.x + g.w {
                look::head(p, lx, g.y - 14.0, g.h + 14.0);
            }
        }
        let rec = g.x + (self.rec_at as f32 / STEP as f32 - self.piano_x) * self.piano_px;
        if rec >= g.x && rec < g.x + g.w {
            p.tri([(rec - 5.0, g.y - 14.0), (rec + 5.0, g.y - 14.0), (rec, g.y - 7.0)], 0.5, SUGAR);
        }
        hit(s, g, Target::Create(Cr::Grid));
        // The lower lane: each note's velocity, pan, modulation, fine pitch or chance as a stalk with a head.
        // Pan and pitch stand from the middle line.
        let v = Rect::new(g.x, g.y + g.h + 2.0, g.w, vel_h - 4.0);
        self.vel_lane = v;
        p.rect(v.x, v.y, v.w, v.h, 0.0, theme::WELL);
        for q in [0.25, 0.5, 0.75] {
            p.rect(v.x, v.y + v.h * q, v.w, 1.0, 0.0, if q == 0.5 { look::BEAT } else { look::SIXTEENTH });
        }
        let lane = self.lane;
        let centred = matches!(lane, 1 | 3);
        let mut said = None;
        let (top_pad, room) = (6.0, v.h - 8.0);
        for (i, n) in open.iter().enumerate() {
            let x = g.x + (n.at as f32 / STEP as f32 - self.piano_x) * self.piano_px;
            if x < g.x || x > g.x + g.w {
                continue;
            }
            let (u, text) = lane_of(n, lane);
            let (hi, lo) = if centred { (u.max(0.5), u.min(0.5)) } else { (u, 0.0) };
            let (y0, y1) = (v.y + top_pad + room * (1.0 - hi), v.y + top_pad + room * (1.0 - lo));
            let ink = if chosen[i] {
                look::HEAD
            } else if n.mute {
                look::BAR
            } else {
                tint
            };
            p.rect(x, y0, 2.0, (y1 - y0).max(1.0), 1.0, ink);
            let hy = if centred && u < 0.5 { y1 } else { y0 };
            p.disc(x + 1.0, hy, 4.0, look::mix(ink, look::HEAD, 0.35), ink);
            if self.note == Some(i) {
                said = Some((x, text));
            }
        }
        if let Some((x, text)) = said {
            p.text((x + 8.0).min(v.x + v.w - 40.0), v.y + 14.0, Style { colour: TEXT, ..SMALL }, &text);
        }
        let lb = Rect::new(r.x, v.y, keys - 2.0, v.h);
        chip(p, s, lb, LANES[lane], false, Cr::LaneKind);
        self.bars.areas[1] = Rect::new(r.x, g.y, r.w, g.h);
        hit(s, v, Target::Create(Cr::Velocity));
    }

    fn playlist(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let place = match self.place {
            0 => self.project.patterns[self.pattern].name.as_str(),
            1 => self.picked.as_ref().map_or("Audio: pick in BROWSE", |p| p.0.as_str()),
            2 => "Automation",
            _ => "FX cue: fires its device when armed for auto",
        };
        let cue = (self.place == 3).then(|| s.lights.sfx.engine.devices().get(self.cue).map(|d| d.name.clone()));
        let device = cue.flatten();
        let ramp = if self.place == 3 { device.as_deref().unwrap_or("No FX device") } else { RAMPS[self.ramp].0 };
        let arr = self.project.arrangements[self.project.arrangement].name.as_str();
        let looped = self.project.looped.is_some();
        // Only the choosers for what is being placed: patterns to step through, or a ramp or device.
        let automation = self
            .clip
            .and_then(|i| self.project.clips.get(i))
            .is_some_and(|c| matches!(c.kind, Kind::Automation { .. }));
        let mut items = vec![(PLACE[self.place], true, Cr::Place)];
        if self.place == 0 {
            items.extend([("<", false, Cr::Pattern(-1)), (">", false, Cr::Pattern(1))]);
        }
        if self.place >= 2 || automation {
            items.push((ramp, false, Cr::Ramp));
        }
        let audio = self.clip.and_then(|i| self.project.clips.get(i)).filter(|c| matches!(c.kind, Kind::Audio(_)));
        let take = audio.and_then(Clip::take_of).filter(|t| t.1 > 1).map(|(k, n)| format!("TAKE {k}/{n}"));
        let shape = audio.map(|c| format!("FADE {}", CURVES[usize::from(c.curve).min(CURVES.len() - 1)]));
        if let Some(c) = audio {
            items.extend([("REV", c.reverse, Cr::Reverse), ("FIT", c.fit, Cr::Fit)]);
        }
        if let Some(f) = &shape {
            items.push((f.as_str(), false, Cr::Curve));
        }
        if let Some(t) = &take {
            items.push((t.as_str(), false, Cr::Take));
        }
        if self.place == 1 || audio.is_some() {
            let on = self.panel.recording();
            items.push((if on { "STOP TAKE" } else { "REC TAKE" }, on, Cr::Sound(sound::Sp::Record)));
        }
        items.extend([
            ("SPLIT", false, Cr::SplitClip),
            ("COPY", false, Cr::CopyClip),
            ("COLOUR", false, Cr::Colour),
            ("DEL", false, Cr::Delete),
            ("SONG", false, Cr::AutoArrange),
            ("NEXT", false, Cr::NextSection),
            ("MARK", false, Cr::Mark),
            ("LOOP", looped, Cr::Loop),
            ("LAUNCH", self.launch, Cr::Launch),
            (arr, false, Cr::Arrangement),
            ("+", false, Cr::NewArrangement),
            ("METRE", false, Cr::Metre),
            ("STEMS", false, Cr::ExportParts(true)),
            ("PATTERNS", false, Cr::ExportParts(false)),
        ]);
        let (x, top) = tool_row(&mut self.bars, p, s, r, &items);
        if top > 0.0 && x + 60.0 < r.x + r.w {
            p.text_in(x, r.y + top - 17.0, r.x + r.w - x - 8.0, Style { colour: DIM, ..BODY }, place);
        }
        let head = RULER;
        let tracks = self.project.clips.iter().map(|c| c.track + 2).max().unwrap_or(0).max(8);
        let row = 48.0;
        // Track names down the left, as wide as the screen can spare.
        let names_w = if r.w >= WIDE { 120.0 } else { 76.0 };
        let lane = TEMPO_ROW;
        let g = Rect::new(r.x + names_w, r.y + top + head + lane, r.w - names_w, r.h - top - head - lane);
        self.bars.areas[2] = g;
        let room = (tracks as f32 * row - g.h).max(0.0);
        self.scroll[2] = self.scroll[2].min(room);
        let grid = Grid { r: g, px: self.song_px, x0: self.song_x, y0: self.scroll[2] / row, row };
        self.lanes = grid;
        let (song_x, song_px) = (self.song_x, self.song_px);
        let sx = move |step: f32| g.x + (step - song_x) * song_px;
        let ruler = Rect::new(g.x, g.y - head - lane, g.w, head);
        self.ruler = ruler;
        p.rect(r.x, ruler.y, r.w, r.h - top, 0.0, SONG_BED);
        // Bars as the metre lane has them: every other a shade lighter, beats faint, every fourth strongest.
        let end = (self.song_x + g.w / self.song_px).ceil() as i64 + 1;
        let beats = self.project.beats(0, end.max(1));
        let mut bars = std::mem::take(&mut self.bars.starts);
        bars.clear();
        bars.extend(beats.iter().filter(|b| b.1).map(|b| b.0));
        let mut line = std::mem::take(&mut self.bars.line);
        let size = |k: usize| bars.get(k + 1).map_or(i64::from(self.project.bar_steps()), |z| z - bars[k]) as f32;
        let every = if self.song_px * size(0) < 28.0 { 4 } else { 1 };
        for (k, &a) in bars.iter().enumerate() {
            let (x0, x1) = (sx(a as f32).max(g.x), sx(a as f32 + size(k)).min(g.x + g.w));
            if x1 <= g.x {
                continue;
            }
            if k % 2 == 1 && x1 > x0 {
                p.rect(x0, g.y, x1 - x0, g.h, 0.0, SONG_ALT);
            }
            let lx = sx(a as f32);
            if lx >= g.x && k % every == 0 {
                let strong = k % 4 == 0;
                p.rect(lx, g.y, 1.0, g.h, 0.0, if strong { theme::BORDER } else { theme::SEPARATOR });
                p.rect(lx, ruler.y + head - 11.0, 1.0, 11.0, 0.0, if strong { DIM } else { FAINT });
                let st = Style { colour: if strong { TEXT } else { DIM }, ..SMALL };
                p.text(lx + 4.0, ruler.y + head - 4.0, st, number(&mut line, k + 1));
            }
        }
        let beat = 16.0 / f32::from(self.project.sig_at(self.song_x as u32).1.max(1));
        if self.song_px * beat >= 10.0 {
            for &(b, _) in beats.iter().filter(|b| !b.1) {
                let bx = sx(b as f32);
                if bx > g.x && bx < g.x + g.w {
                    p.rect(bx, g.y, 1.0, g.h, 0.0, SONG_BEAT);
                    p.rect(bx, ruler.y + head - 5.0, 1.0, 5.0, 0.0, FAINT);
                }
            }
        }
        self.tempo_lane(p, s, Rect::new(r.x, g.y - lane, r.w, lane), g.x);
        // Rows: a hairline under each, the chosen clip's track lit.
        let picked = self.clip.and_then(|i| self.project.clips.get(i)).map(|c| c.track);
        for t in 0..tracks {
            let ty = g.y + t as f32 * row - self.scroll[2];
            if ty + row > g.y && ty < g.y + g.h {
                if picked == Some(t) {
                    p.rect(g.x, ty.max(g.y), g.w, row, 0.0, fade(TEXT, 0x06));
                }
                p.rect(r.x, ty + row - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
            }
        }
        // The loop region: a bar across the ruler with a handle at each end and a line down from each.
        if let Some((a, b)) = self.project.looped {
            let (x0, x1) = (sx(a as f32).max(g.x), sx(b as f32).min(g.x + g.w));
            if x1 > x0 {
                p.rect(x0, ruler.y + 15.0, x1 - x0, 5.0, 2.5, fade(LOOP, 0xc0));
                for e in [sx(a as f32), sx(b as f32)] {
                    if e >= g.x && e <= g.x + g.w {
                        p.rect(e - 1.0, ruler.y + 12.0, 2.0, 11.0, 1.0, LOOP);
                        p.rect(e - 0.5, g.y, 1.0, g.h, 0.0, fade(LOOP, 0x60));
                    }
                }
            }
        }
        for t in 0..tracks {
            let ty = g.y + t as f32 * row - self.scroll[2];
            if ty + row <= g.y || ty >= g.y + g.h {
                continue;
            }
            let first = self.project.clips.iter().filter(|c| c.track == t).min_by_key(|c| c.at);
            let (name, tint) =
                first.map_or_else(|| (Cow::Owned(format!("Track {}", t + 1)), FAINT), |c| self.clip_look(s, c));
            let lit = picked == Some(t);
            p.rect(r.x, ty, names_w - 1.0, row - 1.0, 0.0, if lit { theme::RAISED } else { theme::PANEL });
            p.rect(r.x + 6.0, ty + 10.0, 3.0, row - 21.0, 1.5, tint);
            let st = Style { colour: if first.is_some() { TEXT } else { FAINT }, ..BODY };
            p.text_in(r.x + 15.0, ty + 20.0, names_w - 21.0, st, &name);
            p.text(r.x + 15.0, ty + 35.0, SMALL, number(&mut line, t + 1));
        }
        p.rect(g.x - 1.0, ruler.y, 1.0, r.h - top, 0.0, theme::BORDER);
        (self.bars.starts, self.bars.line) = (bars, line);
        self.shapes();
        // Clips: a tinted body with what is inside drawn in it, a solid title bar, a lit edge when chosen.
        for (i, c) in self.project.clips.iter().enumerate() {
            let cx = sx(c.at as f32);
            let cy = g.y + c.track as f32 * row - self.scroll[2];
            let cw = c.len as f32 * self.song_px;
            if cx + cw < g.x || cx > g.x + g.w || cy < g.y || cy + row > g.y + g.h + 0.5 {
                continue;
            }
            let (name, colour) = self.clip_look(s, c);
            let b = Rect::new(cx.max(g.x) + 0.5, cy + 2.0, cw - (cx.max(g.x) - cx) - 1.5, row - 5.0);
            let dim = self.launch && !c.launched;
            let chosen = self.clip == Some(i);
            if chosen {
                p.glow(b.x, b.y, b.w, b.h, 4.0, 8.0, fade(colour, 0x70));
            }
            p.gradient(
                b.x,
                b.y,
                b.w,
                b.h,
                4.0,
                fade(colour, if dim { 0x22 } else { 0x48 }),
                fade(colour, if dim { 0x14 } else { 0x30 }),
                1.0,
                fade(colour, 0x90),
            );
            let title = 14.0;
            p.rect(b.x, b.y, b.w, title, 4.0, fade(colour, if dim { 0x60 } else { 0xd8 }));
            p.rect(b.x, b.y + title - 4.0, b.w, 4.0, 0.0, fade(colour, if dim { 0x60 } else { 0xd8 }));
            let body = Rect::new(b.x + 2.0, b.y + title + 2.0, b.w - 4.0, b.h - title - 4.0);
            match &c.kind {
                Kind::Pattern(n) => self.pattern_preview(p, body, cx, c, *n, colour),
                Kind::Automation { points, .. } => {
                    let at = |q: Point| (cx + q.at * cw, body.y + body.h - q.level * body.h);
                    for w in points.windows(2) {
                        let (a, z) = (at(w[0]), at(w[1]));
                        if z.0 >= body.x && a.0 <= body.x + body.w {
                            p.line(a, z, 2.0, colour);
                        }
                    }
                    for q in points {
                        let (px, py) = at(*q);
                        if px >= body.x && px <= body.x + body.w {
                            p.rect(px - 2.0, py - 2.0, 4.0, 4.0, 2.0, TEXT);
                        }
                    }
                }
                Kind::Audio(_) => self.audio_look(p, b, body, (cx, cw), c, colour, chosen),
                Kind::Cue(_) => {
                    p.rect(body.x, body.y + body.h * 0.5, body.w, 1.0, 0.0, fade(colour, 0xa0));
                }
            }
            if chosen {
                p.outlined(b.x, b.y, b.w, b.h, 4.0, 0, 1.5, TEXT);
            }
            let mut nx = b.x + 5.0;
            if c.launched {
                p.tri([(nx, b.y + 3.0), (nx, b.y + 11.0), (nx + 7.0, b.y + 7.0)], 0.5, ON_SUGAR);
                nx += 10.0;
                if let Some(at) = self.playhead().filter(|_| self.what() == What::Launched) {
                    let f = (at % c.len.max(1) as f32) / c.len.max(1) as f32;
                    p.rect(cx, b.y + b.h - 3.0, cw * f, 3.0, 1.5, TEXT);
                }
            }
            let st = Style { colour: if dim { DIM } else { ON_SUGAR }, ..CLIP_NAME };
            p.text_in(nx, b.y + 10.5, b.w - (nx - b.x) - 4.0, st, &name);
        }
        // Section markers: a flag in the ruler and a faint line down the song.
        for m in &self.project.markers {
            let mx = sx(m.at as f32);
            if mx >= g.x && mx < g.x + g.w {
                p.rect(mx, g.y, 1.0, g.h, 0.0, fade(MARK, 0x50));
                let w = p.text_width(CLIP_NAME, &m.name).min(110.0) + 10.0;
                p.rect(mx, ruler.y + 1.0, w, 13.0, 3.0, MARK);
                p.rect(mx, ruler.y + 1.0, 2.0, head - 1.0, 0.0, MARK);
                p.text_in(mx + 5.0, ruler.y + 10.5, w - 8.0, Style { colour: ON_SUGAR, ..CLIP_NAME }, &m.name);
            }
        }
        let cx = sx(self.cursor as f32);
        if cx >= g.x && cx < g.x + g.w {
            p.tri([(cx - 5.0, ruler.y + head - 8.0), (cx + 5.0, ruler.y + head - 8.0), (cx, ruler.y + head)], 0.5, DIM);
        }
        hit(s, ruler, Target::Create(Cr::Ruler));
        if let Some(at) = self.playhead().filter(|_| self.what() == What::Song) {
            let lx = sx(at);
            if lx >= g.x {
                p.glow(lx - 1.0, g.y, 3.0, g.h, 0.0, 6.0, fade(SUGAR, 0x60));
                p.rect(lx - 0.5, ruler.y, 2.0, g.h + head, 0.0, SUGAR);
                p.tri([(lx - 6.0, ruler.y), (lx + 7.0, ruler.y), (lx + 0.5, ruler.y + 8.0)], 0.5, SUGAR);
            }
        }
        hit(s, g, Target::Create(Cr::Lane));
    }

    /// The song's tempo lane in `r` (the song from `x`): its curve, points and metre changes, named at the left.
    fn tempo_lane(&mut self, p: &mut Painter, s: &mut State, r: Rect, x: f32) {
        let (pr, px, x0) = (&self.project, self.song_px, self.song_x);
        let lane = Rect::new(x, r.y, r.w - (x - r.x), r.h);
        self.touch.tempo_lane = lane;
        p.rect(lane.x, lane.y, lane.w, lane.h, 0.0, fade(TEMPO, 0x0a));
        p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
        let y = |bpm: f32| lane.y + lane.h - 3.0 - (bpm - TEMPO_LO) / (TEMPO_HI - TEMPO_LO) * (lane.h - 6.0);
        let y = |bpm: f32| y(bpm).clamp(lane.y + 2.0, lane.y + lane.h - 2.0);
        // Ramps are straight between the points, so the curve is a line from each to the next.
        let right = x0 + lane.w / px;
        let mut knots: Vec<f32> = pr.tempo.iter().map(|q| q.0 as f32).filter(|&t| t > x0 && t < right).collect();
        knots.insert(0, x0);
        knots.push(right);
        let at = |t: f32| (lane.x + (t - x0) * px, y(pr.bpm_at(t)));
        for w in knots.windows(2) {
            p.line(at(w[0]), at(w[1]), 1.5, fade(TEMPO, 0xc0));
        }
        for &(step, bpm) in &pr.tempo {
            let qx = lane.x + (step as f32 - x0) * px;
            if qx >= lane.x - 4.0 && qx <= lane.x + lane.w {
                p.rect(qx - 4.0, y(bpm) - 4.0, 8.0, 8.0, 4.0, TEMPO);
                p.text(qx + 6.0, lane.y + 10.0, Style { colour: TEMPO, ..SMALL }, &format!("{bpm:.0}"));
            }
        }
        for &(step, (n, d)) in &pr.metre {
            let mx = lane.x + (step as f32 - x0) * px;
            if mx >= lane.x && mx < lane.x + lane.w {
                p.rect(mx, lane.y, 2.0, lane.h, 0.0, MARK);
                p.text(mx + 4.0, lane.y + lane.h - 4.0, Style { colour: MARK, ..CLIP_NAME }, &format!("{n}/{d}"));
            }
        }
        let (bpm, sig) = (pr.bpm_at(self.cursor as f32), pr.sig_at(self.cursor));
        p.text(r.x + 15.0, r.y + 12.0, LABEL, "TEMPO");
        p.text(r.x + 15.0, r.y + 24.0, SMALL, &format!("{bpm:.0}  {}/{}", sig.0, sig.1));
        hit(s, lane, Target::Create(Cr::TempoLane));
    }

    /// An audio clip's inside: its takes as lanes, its fades on their curve, their handles when chosen.
    #[allow(clippy::too_many_arguments)]
    fn audio_look(
        &self,
        p: &mut Painter,
        b: Rect,
        body: Rect,
        (cx, cw): (f32, f32),
        c: &Clip,
        colour: u32,
        chosen: bool,
    ) {
        let ink = fade(colour, 0xa0);
        match c.take_of() {
            Some((k, n)) if n > 1 => {
                let h = (body.h / n as f32).min(8.0);
                for t in 0..n {
                    let lit = t + 1 == k;
                    let ty = body.y + body.h - (n - t) as f32 * h;
                    p.rect(
                        body.x,
                        ty + 1.0,
                        body.w,
                        (h - 2.0).max(1.0),
                        1.0,
                        if lit { colour } else { fade(colour, 0x30) },
                    );
                }
            }
            _ => p.rect(body.x, body.y + body.h * 0.5, body.w, 1.0, 0.0, ink),
        }
        let px = self.song_px;
        let (fi, fo) = (c.fades.0 as f32 * px, c.fades.1 as f32 * px);
        let curve = |t: f32| crate::create::curve(c.curve, t);
        // Each fade drawn from the floor up its curve.
        for (from, w, out) in [(cx, fi, false), (cx + cw - fo, fo, true)] {
            if w < 2.0 {
                continue;
            }
            let at = |k: f32| {
                let t = if out { 1.0 - k } else { k };
                (from + k * w, body.y + body.h - curve(t) * body.h)
            };
            for k in 0..12 {
                let (a, z) = (at(k as f32 / 12.0), at((k + 1) as f32 / 12.0));
                if z.0 >= body.x && a.0 <= body.x + body.w {
                    p.line(a, z, 1.5, TEXT);
                }
            }
        }
        if chosen {
            for hx in [cx + fi, cx + cw - fo] {
                if hx >= b.x - 1.0 && hx <= b.x + b.w + 1.0 {
                    p.rect(hx - 5.0, b.y + 2.0, 10.0, 10.0, 5.0, TEXT);
                }
            }
        }
    }

    /// What a clip is called and the colour it is drawn in.
    fn clip_look(&self, s: &State, c: &Clip) -> (Cow<'_, str>, u32) {
        let (name, own) = match &c.kind {
            Kind::Pattern(n) => (Cow::Borrowed(self.project.patterns[*n].name.as_str()), SUGAR),
            Kind::Audio(path) => {
                let mut name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                for (on, tag) in [(c.reverse, "REV "), (c.fit, "FIT ")] {
                    if on {
                        name.insert_str(0, tag);
                    }
                }
                (Cow::Owned(name), MARK)
            }
            Kind::Automation { param, .. } => {
                (Cow::Owned(self.project.knob_label(*param).unwrap_or_else(|| "Automation".into())), kit::AUTO)
            }
            Kind::Cue(d) => {
                let name = s.lights.sfx.engine.devices().get(*d).map_or("FX", |d| d.name.as_str());
                (Cow::Owned(format!("Cue {name}")), CUE)
            }
        };
        let colour = match COLOURS[usize::from(c.colour).min(COLOURS.len() - 1)] {
            0 => own,
            c => rgb(c),
        };
        (name, colour)
    }

    /// Pattern `n` repeated along a clip: a thin row per channel, its steps as ticks and its notes as bars.
    /// Each pattern's channels with something in them and its length in steps, once a frame for every clip.
    fn shapes(&mut self) {
        let b = &mut *self.bars;
        b.lanes.clear();
        b.shapes.clear();
        for pat in &self.project.patterns {
            let from = b.lanes.len();
            let used =
                |&k: &usize| pat.steps[k].iter().any(|&v| v > 0) || pat.notes.get(k).is_some_and(|n| !n.is_empty());
            b.lanes.extend((0..pat.steps.len()).filter(used));
            b.shapes.push((from..b.lanes.len(), (pat.ticks() / STEP).max(1)));
        }
    }

    fn pattern_preview(&self, p: &mut Painter, body: Rect, cx: f32, c: &Clip, n: usize, colour: u32) {
        let pat = &self.project.patterns[n];
        let Some((at, span)) = self.bars.shapes.get(n).cloned() else { return };
        let used = &self.bars.lanes[at];
        if used.is_empty() || body.h < 6.0 {
            return;
        }
        let lane = body.h / used.len() as f32;
        let px = self.song_px;
        let ink = fade(TEXT, 0xb0);
        let right = body.x + body.w;
        for (row, &k) in used.iter().enumerate() {
            let y = body.y + row as f32 * lane;
            let mut rep = 0;
            while rep * span < c.len + c.offset {
                let base = cx + (rep * span) as f32 * px - c.offset as f32 * px;
                if base > right {
                    break;
                }
                for (i, &v) in pat.steps[k].iter().enumerate() {
                    let x = (base + i as f32 * px).max(body.x);
                    if v > 0 && x >= base + i as f32 * px - 2.0 && x < right && x < cx + c.len as f32 * px {
                        // Louder steps stand taller.
                        let hh = (lane * 0.8 * (0.35 + 0.65 * f32::from(v.min(127)) / 127.0)).max(1.0);
                        p.rect(x, y + lane * 0.9 - hh, (px - 1.0).clamp(1.0, 4.0), hh, 0.5, ink);
                    }
                }
                for note in pat.notes.get(k).into_iter().flatten() {
                    let x = base + (note.at / STEP) as f32 * px;
                    let w = (note.len as f32 / STEP as f32 * px - 1.0).max(1.0);
                    let x1 = (x + w).min(right).min(cx + c.len as f32 * px);
                    if x1 > x.max(body.x) {
                        p.rect(x.max(body.x), y + lane * 0.2, x1 - x.max(body.x), (lane * 0.6).max(1.0), 0.5, colour);
                    }
                }
                rep += 1;
            }
        }
    }

    fn browser(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.bars.areas[3] = r;
        let tb = Rect::new(r.x + kit::S2, r.y + kit::S2, r.w - 2.0 * kit::S2, 40.0);
        kit::tabs(p, s, tb, &BROWSE_TABS, (usize::from(self.browse), f32::from(self.browse)), |n| {
            Target::Create(Cr::BrowseTab(n as u8))
        });
        // The search over the list: tapped to type into, the words shown in it.
        let fb = Rect::new(r.x + kit::S2, tb.y + tb.h + kit::S2, r.w - 2.0 * kit::S2, 40.0);
        let edge = if self.finding { SUGAR } else { kit::LINE_SOFT };
        p.outlined(fb.x, fb.y, fb.w, fb.h, kit::R2, kit::INK0, 1.0, edge);
        let (gx, gy) = (fb.x + 18.0, fb.y + fb.h * 0.5 - 1.0);
        p.outlined(gx - 5.0, gy - 5.0, 10.0, 10.0, 5.0, 0, 1.5, kit::TEXT3);
        p.line((gx + 4.0, gy + 4.0), (gx + 7.5, gy + 7.5), 1.5, kit::TEXT3);
        let mut line = std::mem::take(&mut self.bars.line);
        line.clear();
        if self.find.is_empty() && !self.finding {
            line.push_str("Search");
        } else {
            line.push_str(&self.find);
            line.push_str(if self.finding { "|" } else { "" });
        }
        let colour = if self.find.is_empty() { kit::TEXT3 } else { TEXT };
        p.text_in(fb.x + 32.0, fb.y + fb.h * 0.5 + 4.5, fb.w - 44.0, Style { colour, ..BODY }, &line);
        hit(s, kit::touch(fb), Target::Create(Cr::Find));
        let mut y = fb.y + fb.h + 6.0;
        if self.browse > 0 {
            let name = self.picked.as_ref().map_or("Tap a sound to pick it", |p| p.0.as_str());
            p.text_in(r.x + 10.0, y + 14.0, r.w - 20.0, Style { colour: DIM, ..BODY }, name);
            y += 22.0;
            let n = if self.browse == 1 { 3.0 } else { 2.0 };
            let w = (r.w - 16.0 - 6.0 * (n - 1.0)) / n;
            let on = self.picked.is_some();
            chip(p, s, Rect::new(r.x + 8.0, y, w, 36.0), "+ CHANNEL", on, Cr::AddChannel);
            chip(p, s, Rect::new(r.x + 14.0 + w, y, w, 36.0), "+ CLIP", on, Cr::AddClip);
            // A song split into stems on the chip, each a channel in time with the song.
            if self.browse == 1 {
                chip(p, s, Rect::new(r.x + 20.0 + 2.0 * w, y, w, 36.0), "+ STEMS", on, Cr::Sound(sound::Sp::Stems));
            }
            y += 42.0;
        }
        y += self.pads_from_browser(p, s, Rect::new(r.x + 8.0, y, r.w - 16.0, 36.0));
        // Each row's place in the whole list, which taps pick by, where its name is read from, and if chosen.
        let words = self.find.to_lowercase();
        let found = |n: &str| words.split_whitespace().all(|w| n.to_lowercase().contains(w));
        let picked = |path: &std::path::Path| self.picked.as_ref().is_some_and(|p| p.1 == path);
        let song = |line: &mut String, e: &crate::library::Entry| {
            line.clear();
            let _ = write!(line, "{} - {}", e.artist, e.title);
        };
        let mut rows = std::mem::take(&mut self.bars.rows);
        rows.clear();
        match self.browse {
            0 => rows.extend(sounds().iter().enumerate().filter(|(_, n)| found(&n.0)).map(|(i, _)| (i, i, false))),
            1 => {
                let songs = s.entries.iter().enumerate().filter_map(|(k, e)| Some((k, e, e.path()?)));
                for (i, (k, e, path)) in songs.enumerate() {
                    song(&mut line, e);
                    if found(&line) {
                        rows.push((i, k, picked(path)));
                    }
                }
            }
            _ => rows
                .extend(self.stems.iter().enumerate().filter(|(_, n)| found(&n.0)).map(|(i, n)| (i, i, picked(&n.1)))),
        }
        if rows.is_empty() {
            let why = match self.browse {
                _ if words.split_whitespace().next().is_some() => "Nothing found",
                2 => "No song's stems are kept yet",
                _ => "The library is empty",
            };
            p.text(r.x + 10.0, y + 20.0, SMALL, why);
            (self.bars.rows, self.bars.line) = (rows, line);
            return;
        }
        let list = Rect::new(r.x, y, r.w, r.y + r.h - y);
        let room = (rows.len() as f32 * ROW - list.h).max(0.0);
        self.scroll[3] = self.scroll[3].min(room);
        let first = (self.scroll[3] / ROW).ceil() as usize;
        for (row, &(i, k, chosen)) in rows.iter().enumerate().skip(first) {
            let ry = list.y + row as f32 * ROW - self.scroll[3];
            if ry + ROW > list.y + list.h {
                break;
            }
            let b = Rect::new(r.x + kit::S1, ry + 1.0, r.w - 2.0 * kit::S1, ROW - 2.0);
            let t = Target::Create(Cr::Item(i));
            if chosen {
                p.rect(b.x, b.y, b.w, b.h, kit::R2, fade(SUGAR, 0x30));
                p.rect(b.x, b.y + 10.0, 2.0, b.h - 20.0, 1.0, SUGAR);
            } else if s.lit(t) {
                p.rect(b.x, b.y, b.w, b.h, kit::R2, kit::INK3);
            }
            if !chosen && row + 1 < rows.len() {
                p.rect(b.x + kit::S3, b.y + b.h + 0.5, b.w - 2.0 * kit::S3, 1.0, 0.0, kit::LINE_SOFT);
            }
            let kind = match self.browse {
                0 => match sounds().get(k) {
                    Some((_, Sound::Synth { wave, .. })) => WAVES[usize::from(*wave).min(WAVES.len() - 1)],
                    Some((_, Sound::Bass808)) => "808",
                    Some((_, Sound::Multi(..))) => "KEYS",
                    Some((_, Sound::Preset(n))) => {
                        djsugar_studio::instrument::presets::PRESETS[usize::from(*n)].family.name()
                    }
                    _ => "DRUM",
                },
                1 => "SONG",
                _ => "STEM",
            };
            // A tile in the kind's colour leads each row.
            let tint = match kind {
                "DRUM" => SUGAR,
                "SONG" | "STEM" => kit::AUDIO,
                _ => kit::NOTE,
            };
            let tile = Rect::new(b.x + kit::S2, b.y + b.h * 0.5 - 12.0, 24.0, 24.0);
            p.rect(tile.x, tile.y, tile.w, tile.h, kit::R2, fade(tint, 0x2c));
            p.rect(tile.x + 8.0, tile.y + 8.0, 8.0, 8.0, 4.0, tint);
            let name = match self.browse {
                0 => sounds()[k].0.as_str(),
                1 => {
                    song(&mut line, &s.entries[k]);
                    line.as_str()
                }
                _ => self.stems[k].0.as_str(),
            };
            p.text_in(tile.x + tile.w + kit::S3, b.y + b.h * 0.5 + 4.0, b.w - 110.0, BODY, name);
            let caption = Style { colour: kit::TEXT3, ..kit::CAPTION };
            let kw = p.text_width(caption, kind);
            p.text(b.x + b.w - kw - kit::S3, b.y + b.h * 0.5 + 3.5, caption, kind);
            hit(s, b, t);
        }
        (self.bars.rows, self.bars.line) = (rows, line);
    }
}

/// A file's name without its folder or ending.
fn stem(p: &std::path::Path) -> String {
    p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A note's value on lane `lane` of [`LANES`], 0 to 1, and as written.
fn lane_of(n: &Note, lane: usize) -> (f32, String) {
    match lane {
        1 => ((f32::from(n.pan) + 64.0) / 127.0, format!("{}", n.pan)),
        2 => (f32::from(n.modulation) / 127.0, format!("{}", n.modulation)),
        3 => ((f32::from(n.fine) + 100.0) / 200.0, format!("{} ct", n.fine)),
        4 => (f32::from(n.chance) / 100.0, format!("{}%", n.chance)),
        _ => (f32::from(n.vel) / 127.0, format!("{}", n.vel)),
    }
}

/// Sets a note's value on lane `lane` from `u`, 0 to 1.
fn set_lane(n: &mut Note, lane: usize, u: f32) {
    match lane {
        1 => n.pan = (u * 127.0 - 64.0).round().clamp(-64.0, 63.0) as i8,
        2 => n.modulation = (u * 127.0).round() as u8,
        3 => n.fine = (u * 200.0 - 100.0).round().clamp(-100.0, 100.0) as i8,
        4 => n.chance = (u * 100.0).round().clamp(1.0, 100.0) as u8,
        _ => n.vel = (u * 127.0).round().clamp(1.0, 127.0) as u8,
    }
}

/// The place of `t` in [`TOOLS`].
fn tool_of(t: tools::Tool) -> usize {
    TOOLS.iter().position(|(_, x)| *x == t).unwrap_or(0)
}

fn say(s: &mut State, text: String) {
    s.toast = Some((text, crate::clock::now()));
}

/// Where chips for `labels` stand along `r`, a row after another as they wrap.
fn lay<'a>(p: &Painter, r: Rect, labels: impl Iterator<Item = &'a str>) -> Vec<Rect> {
    let mut f = Flow::new(r);
    labels.map(|l| f.next(p, l)).collect()
}

/// `n` written into `line`, for a number painted each frame without a fresh String.
fn number(line: &mut String, n: usize) -> &str {
    line.clear();
    let _ = write!(line, "{n}");
    line
}

/// Chips set along a rect one after another, onto a new row when the next would pass its end.
struct Flow {
    r: Rect,
    x: f32,
    y: f32,
}

impl Flow {
    fn new(r: Rect) -> Self {
        Self { r, x: r.x + 8.0, y: r.y + 4.0 }
    }

    fn next(&mut self, p: &Painter, label: &str) -> Rect {
        let w = (p.text_width(LABEL, label) + 20.0).max(TOUCH);
        if self.x + w > self.r.x + self.r.w - 8.0 && self.x > self.r.x + 8.0 {
            (self.x, self.y) = (self.r.x + 8.0, self.y + TOUCH + 4.0);
        }
        let b = Rect::new(self.x, self.y, w, TOUCH);
        self.x += w + 6.0;
        b
    }
}

/// A row of tool buttons (see [`Create::tool_row`]); where the last ended, and the height taken.
fn tool_row(bars: &mut Bars, p: &mut Painter, s: &mut State, r: Rect, items: &[(&str, bool, Cr)]) -> (f32, f32) {
    if let Some(st) = bars.strip.take() {
        let mut x = st.x;
        for (k, &(label, on, t)) in items.iter().enumerate() {
            let w = (p.text_width(LABEL, label) + 20.0).max(TOUCH);
            if x + w > st.x + st.w {
                for &(l, on, t) in &items[k..] {
                    let from = bars.spilt.len();
                    bars.spilt.push_str(l);
                    bars.spill.push((from..bars.spilt.len(), on, t));
                }
                break;
            }
            x = chip(p, s, Rect::new(x, st.y, w, TOUCH), label, on, t) + kit::S1;
        }
        return (x, 0.0);
    }
    let mut f = Flow::new(r);
    let mut last = None;
    for &(label, on, t) in items {
        let b = f.next(p, label);
        chip(p, s, b, label, on, t);
        last = Some(b);
    }
    let (x, y) = last.map_or((r.x + 8.0, r.y + 4.0), |b: Rect| (b.x + b.w + 6.0, b.y));
    (x, y + TOUCH + 4.0 - r.y)
}

/// A rounded button, lit when on; returns where it ends.
fn chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Cr) -> f32 {
    let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Plain };
    kit::button(p, s, r, label, look, Target::Create(t));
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
        // A second finger on the song zooms and moves it with the first, which then edits nothing.
        if let [a, b] = self.fingers_on(|t| matches!(t, Target::Create(c) if pans(c)))[..]
            && pans(t)
            && self.create.section == SONG
        {
            self.create.pinch_starts();
            self.create.pinch(a, b);
            return;
        }
        self.with_create(|c, s| c.press(s, t));
    }

    pub(crate) fn create_drag(&mut self, t: Cr, x: f32, y: f32) {
        if let [a, b] = self.fingers_on(|t| matches!(t, Target::Create(c) if pans(c)))[..]
            && pans(t)
            && self.create.pinch(a, b)
        {
            return;
        }
        if let Cr::Item(i) = t
            && self.with_create(|c, s| c.lift(s, i, (x, y)))
        {
            return;
        }
        self.create.drag(t, x, y);
    }

    /// Whether holding `t`, or a right click on it, does something of its own.
    pub(crate) fn create_holds(t: Cr) -> bool {
        matches!(t, Cr::Mute(_))
    }

    /// `t` held at `at`, or right clicked: the finger lifting then does nothing more.
    pub(crate) fn create_hold(&mut self, t: Cr, _at: (f32, f32)) {
        self.with_create(|c, _| {
            c.grab = None;
            if let Cr::Mute(i) = t {
                c.edit();
                c.project.channels[i].solo ^= true;
            }
        });
    }

    /// A trackpad's pinch over the song zooms it about the pointer.
    pub(crate) fn create_pinch(&mut self, x: f32, y: f32, by: f32) -> bool {
        let over = self.view == View::Create && self.create.section == SONG && self.create.bars.areas[2].hit(x, y);
        if over {
            self.create.zoom_at(x, (1.0 + by).max(0.01));
        }
        over
    }

    pub(crate) fn create_release(&mut self, t: Cr, at: (f32, f32)) -> bool {
        self.let_go = Some(Box::new((Target::Create(t), crate::clock::now())));
        self.with_create(|c, s| c.release(s, t, at))
    }

    /// Whether something in Create eases: a section sliding in, a panel opening or shutting, a button let go.
    /// Each such frame moves it, so it wants every refresh the screen has.
    pub(crate) fn create_moving(&self) -> bool {
        let busy = |at: Option<std::time::Instant>, d| at.is_some_and(|t| crate::clock::elapsed(t) < d);
        let c = &self.create;
        busy(c.bars.swap.map(|s| s.1), kit::SLIDE)
            || busy(c.bars.more_at, kit::OPEN)
            || busy(c.bars.files_at, kit::OPEN)
            || busy(self.let_go.as_ref().map(|g| g.1), kit::PRESS)
    }

    pub(crate) fn create_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        self.view == View::Create && self.create.wheel(x, y, dy, self.wheel_mods.ctrl)
    }

    /// The keys of Create: Space plays, Ctrl+Z undoes, Ctrl+S saves, the bottom rows play notes in.
    /// Whether what is typed goes to the browser's search.
    pub(crate) fn create_typing(&self) -> bool {
        self.view == View::Create && (self.create.finding || self.create.naming.is_some())
    }

    pub(crate) fn create_key(&mut self, key: Key, m: Mods) -> bool {
        self.view == View::Create && self.with_create(|c, s| c.key(s, key, m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// The size the screen was last painted at, for a tap to open MORE and paint it again.
        static SIZE: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
    }

    pub(super) fn paint_at(s: &mut State, w: f32, h: f32) -> Painter {
        SIZE.set((w, h));
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(2.6);
        super::super::paint(&mut p, s, w, h);
        p
    }

    /// A tap on `t`; on a phone, through MORE when it waits there.
    fn tap(s: &mut State, t: Cr) {
        if s.rect_of(Target::Create(t)).is_none() && s.rect_of(Target::Create(Cr::More)).is_some() {
            tap(s, Cr::More);
            let (w, h) = SIZE.get();
            paint_at(s, w, h);
        }
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_release(t, at);
    }

    #[test]
    fn the_transport_buttons_never_cover_each_other() {
        for (w, h) in [(915.0, 412.0), (800.0, 360.0), (412.0, 915.0), (1920.0, 1080.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            paint_at(&mut s, w, h);
            let bar = s.rect_of(Target::Create(Cr::Play)).expect("the transport is drawn");
            let row: Vec<Rect> = s
                .hits
                .iter()
                .filter(|h| matches!(h.target, Target::Create(_)) && (h.rect.y - bar.y).abs() < 1.0)
                .map(|h| h.rect)
                .collect();
            for (i, a) in row.iter().enumerate() {
                for b in &row[i + 1..] {
                    let apart = a.x + a.w <= b.x + 0.5 || b.x + b.w <= a.x + 0.5;
                    assert!(apart, "at {w}: {a:?} covers {b:?}");
                }
            }
            for t in [Cr::Record, Cr::Learn, Cr::Export] {
                tap(&mut s, t);
                let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} at {w}"));
                assert!(r.w >= TOUCH && r.x + r.w <= w + 0.5, "{t:?} at {w}: {r:?}");
            }
        }
    }

    /// A phone's bars, the transport, the sections and the open section's tools, take a fifth of its height
    /// at most, and a section switched to slides in over frames, not at once.
    #[test]
    fn a_phone_keeps_its_bars_to_a_fifth_and_eases_between_sections() {
        for (w, h) in [(890.0, 411.0), (412.0, 915.0)] {
            for n in [RACK, PIANO, SONG] {
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = View::Create;
                s.create.section = n;
                paint_at(&mut s, w, h);
                let from = s.rect_of(Target::Create(Cr::Play)).expect("the bar is drawn").y - kit::S1;
                // The song's ruler is its timeline, not a bar over it.
                let at = if n == SONG { s.create.ruler } else { s.create.bars.areas[usize::from(n)] };
                let top = at.y - from;
                assert!(top <= (h - from) * 0.2, "{w}x{h} section {n}: the bars take {top} of {}", h - from);
            }
        }
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Section(SONG));
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create_moving(), "the song slides in, paced at every refresh");
        for _ in 0..30 {
            paint_at(&mut s, 890.0, 411.0);
        }
        assert!(!s.create_moving(), "it settles");
    }

    #[test]
    fn every_section_is_drawn_on_a_landscape_phone_and_desktop() {
        for (w, h) in [(890.0, 411.0), (1600.0, 1000.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            for n in 0..SECTIONS.len() as u8 {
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
        assert!(points.windows(2).all(|w| w[0].at < w[1].at), "kept in order: {points:?}");
        assert!(points.iter().any(|q| q.level < 0.1) && points.iter().any(|q| q.level > 0.9), "{points:?}");
    }

    #[test]
    fn the_song_takes_tempo_points_metre_fades_and_takes_by_touch() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SONG;
        paint_at(&mut s, 1200.0, 800.0);
        let (g, lane) = (s.create.lanes, s.create.touch.tempo_lane);
        let at = (g.r.x + (16.0 - g.x0) * g.px, lane.y + lane.h * 0.5);
        let up = (at.0, at.1 - 10.0);
        s.create_press(Cr::TempoLane, at);
        s.create_drag(Cr::TempoLane, up.0, up.1);
        s.create_release(Cr::TempoLane, up);
        assert_eq!(s.create.project.tempo, [(16, 177.0)], "put on the beat at 130, dragged up");
        s.create_press(Cr::TempoLane, up);
        s.create_release(Cr::TempoLane, up);
        assert!(s.create.project.tempo.is_empty(), "a tap on it takes it away");
        s.create.cursor = 20;
        tap(&mut s, Cr::Metre);
        assert_eq!(s.create.project.metre, [(16, (3, 4))]);
        s.create.project.clips.push(Clip::new(1, 0, 32, Kind::Audio("/t/a.opus".into())));
        s.create.clip = Some(1);
        paint_at(&mut s, 1200.0, 800.0);
        for t in [Cr::Reverse, Cr::Fit, Cr::Curve] {
            tap(&mut s, t);
        }
        let c = &s.create.project.clips[1];
        assert!(c.reverse && c.fit && c.curve == 1, "{c:?}");
        let g = s.create.lanes;
        let top = g.r.y + (1.0 - g.y0) * g.row;
        let handle = (g.r.x + (0.0 - g.x0) * g.px + 1.0, top + 6.0);
        s.create_press(Cr::Lane, handle);
        s.create_drag(Cr::Lane, handle.0 + 4.0 * g.px, handle.1);
        s.create_release(Cr::Lane, (handle.0 + 4.0 * g.px, handle.1));
        assert_eq!(s.create.project.clips[1].fades, (4, 0), "the fade in pulled by its handle");
        s.create.project.add_take(Some(1), "/t/b.opus".into(), 0, 0);
        paint_at(&mut s, 1200.0, 800.0);
        tap(&mut s, Cr::Take);
        assert_eq!(s.create.project.clips[1].kind, Kind::Audio("/t/a.opus".into()), "back to the first take");
        assert!(s.rect_of(Target::Create(Cr::ExportParts(true))).is_some());
    }

    #[test]
    fn two_fingers_and_ctrl_wheel_zoom_and_move_the_song() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SONG;
        paint_at(&mut s, 1200.0, 800.0);
        let g = s.create.lanes;
        let (y, clips, px) = (g.r.y + g.row * 2.5, s.create.project.clips.len(), s.create.song_px);
        s.pointer_down(1, g.r.x + 300.0, y);
        s.pointer_down(2, g.r.x + 400.0, y);
        assert_eq!(s.create.project.clips.len(), clips, "the first finger's clip is taken back");
        s.pointer_move(2, g.r.x + 500.0, y);
        assert!((s.create.song_px - px * 2.0).abs() < 1e-3, "twice the gap, twice the zoom");
        s.pointer_move(1, g.r.x + 350.0, y);
        s.pointer_move(2, g.r.x + 550.0, y);
        let mid = g.r.x + 450.0;
        let under = (mid - g.r.x) / s.create.song_px + s.create.song_x;
        assert!((under - (350.0 / px + g.x0)).abs() < 0.01, "the song moves with the fingers: {under}");
        s.pointer_up(2, y);
        s.pointer_up(1, y);
        assert_eq!(s.create.project.clips.len(), clips);
        paint_at(&mut s, 1200.0, 800.0);
        let g = s.create.lanes;
        let x = g.r.x + 200.0;
        let before = g.step_at(x);
        s.create.wheel(x, y, 1.0, true);
        let after = (x - g.r.x) / s.create.song_px + s.create.song_x;
        assert!((after - before).abs() < 0.01 && s.create.song_px > g.px, "zoomed about the pointer");
    }

    #[test]
    fn format_opens_the_song_export_format_menu_and_export_uses_the_pick() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let song = crate::settings::Opt::SongFormat;
        assert_eq!(crate::settings::format_of(&s.settings, song), render::Format::Opus(160), "Opus by default");
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Format);
        assert_eq!(s.mix_menu, Some(song));
        s.press(Target::MixPick(song, render::Format::Flac(24).index()), 0.0, 0.0);
        assert_eq!((s.mix_menu, crate::settings::format_of(&s.settings, song)), (None, render::Format::Flac(24)));
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Format)).is_some(), "the button stays to pick again");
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
        assert_eq!(s.create.project.strips[1].sends.first().map(|s| s.to), Some(2));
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
    fn a_name_touched_is_typed_over_and_kept_by_enter_or_a_touch_elsewhere() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = MIXER;
        let none = Mods::default();
        paint_at(&mut s, 1200.0, 800.0);
        tap(&mut s, Cr::Rename(Named::Strip(1)));
        assert!(s.typing(), "keys go to the name");
        for c in "Kit".chars() {
            s.key(Key::Char(c), none);
        }
        s.key(Key::Enter, none);
        assert_eq!(s.create.project.strips[1].name, "Kit", "the old name was chosen whole, so typing replaced it");
        tap(&mut s, Cr::Rename(Named::Strip(1)));
        s.key(Key::Char('s'), none);
        s.key(Key::Escape, none);
        assert_eq!((s.typing(), s.create.project.strips[1].name.as_str()), (false, "Kit"));
        tap(&mut s, Cr::Rename(Named::Strip(2)));
        s.key(Key::Char('B'), none);
        paint_at(&mut s, 1200.0, 800.0);
        tap(&mut s, Cr::StripMute(1));
        assert_eq!(s.create.project.strips[2].name, "B", "a touch elsewhere takes it");
        assert!(s.create.project.strips[1].mute);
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
        s.create.project.patterns[0].notes[ch] = vec![Note::new(5, 30, 61, 100)];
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

    #[test]
    fn the_idea_buttons_add_progressions_melodies_beats_and_the_last_phrase() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let ch = s.create.channel;
        let at = |s: &mut State, t: Cr| {
            paint_at(s, 915.0, 412.0);
            tap(s, t);
        };
        at(&mut s, Cr::NoteTools);
        at(&mut s, Cr::Beat);
        assert_eq!(s.create.project.patterns[0].steps[0][0], 110, "the house kick on the one");
        at(&mut s, Cr::Section(PIANO));
        at(&mut s, Cr::Progression);
        assert_eq!(s.create.project.patterns[0].notes[ch].len(), 16, "four chords and their bass");
        at(&mut s, Cr::Melody);
        assert!(s.create.project.patterns[0].notes[ch].len() > 16);
        at(&mut s, Cr::Feel);
        s.create.capture.hear(std::time::Instant::now(), 70, 99);
        let before = s.create.project.patterns[0].notes[ch].len();
        at(&mut s, Cr::Capture);
        assert_eq!(s.create.project.patterns[0].notes[ch].len(), before + 1);
        at(&mut s, Cr::Undo);
        assert_eq!(s.create.project.patterns[0].notes[ch].len(), before);
    }

    #[test]
    fn solo_click_markers_loop_arrangements_and_launch_work_from_their_buttons() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::NoteTools);
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Solo);
        assert!(s.create.project.channels[s.create.channel].solo);
        tap(&mut s, Cr::Click);
        tap(&mut s, Cr::CountIn);
        assert!(s.create.click && s.create.count_in);
        s.create.recording = true;
        let plan = s.create.plan(true);
        assert_eq!((plan.click, plan.lead), (true, 16), "a bar counted in while recording");
        s.create.recording = false;
        tap(&mut s, Cr::Section(SONG));
        paint_at(&mut s, 915.0, 412.0);
        s.create.cursor = 16;
        tap(&mut s, Cr::Mark);
        assert_eq!(s.create.project.markers[0].name, "Marker 1");
        s.create.clip = Some(0);
        tap(&mut s, Cr::Loop);
        assert_eq!(s.create.project.looped, Some((0, 16)), "LOOP loops the chosen clip");
        tap(&mut s, Cr::Colour);
        assert_eq!(s.create.project.clips[0].colour, 1);
        tap(&mut s, Cr::NewArrangement);
        assert!(s.create.project.clips.is_empty() && s.create.project.markers.is_empty());
        tap(&mut s, Cr::Arrangement);
        assert_eq!((s.create.project.arrangement, s.create.project.clips.len()), (0, 1), "back to the first");
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Launch);
        paint_at(&mut s, 915.0, 412.0);
        let r = s.create.lanes;
        let at = (r.r.x + 4.0, r.r.y + r.row * 0.5);
        s.create_press(Cr::Lane, at);
        s.create_release(Cr::Lane, at);
        assert!(s.create.project.clips[0].launched, "a tap launches the clip");
        assert_eq!(s.create.what(), What::Launched);
        tap(&mut s, Cr::Launch);
        assert!(!s.create.project.clips[0].launched);
    }

    #[test]
    fn the_ruler_drags_a_loop_region_and_taps_where_playing_starts() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SONG;
        paint_at(&mut s, 915.0, 412.0);
        let g = s.create.lanes;
        let x = |step: f32| g.r.x + (step - g.x0) * g.px + 1.0;
        let y = s.create.ruler.y + 10.0;
        s.create_press(Cr::Ruler, (x(17.0), y));
        s.create_drag(Cr::Ruler, x(40.0), y);
        s.create_release(Cr::Ruler, (x(40.0), y));
        assert_eq!(s.create.project.looped, Some((16, 48)));
        s.create_press(Cr::Ruler, (x(33.0), y));
        s.create_release(Cr::Ruler, (x(33.0), y));
        assert_eq!(s.create.cursor, 32);
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.project.looped, None, "the region undoes");
    }

    #[test]
    fn the_piano_lanes_set_pan_and_chance_and_notes_mute() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = PIANO;
        let ch = s.create.channel;
        s.create.project.patterns[0].notes[ch] = vec![Note::new(0, 24, 60, 100)];
        s.create.note = Some(0);
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::NoteMute);
        assert!(s.create.project.patterns[0].notes[ch][0].mute);
        tap(&mut s, Cr::LaneKind);
        assert_eq!(LANES[s.create.lane], "PAN");
        paint_at(&mut s, 915.0, 412.0);
        let (g, v) = (s.create.piano, s.create.vel_lane);
        let x = g.r.x + (0.0 - g.x0) * g.px + 1.0;
        s.create_press(Cr::Velocity, (x, v.y));
        s.create_release(Cr::Velocity, (x, v.y));
        assert_eq!(s.create.project.patterns[0].notes[ch][0].pan, 63, "the top is right");
        for _ in 0..3 {
            tap(&mut s, Cr::LaneKind);
        }
        assert_eq!(LANES[s.create.lane], "CHANCE");
        s.create_press(Cr::Velocity, (x, v.y + v.h * 0.5));
        s.create_release(Cr::Velocity, (x, v.y + v.h * 0.5));
        assert!((45..=55).contains(&s.create.project.patterns[0].notes[ch][0].chance));
    }

    #[test]
    fn the_browser_search_keeps_matching_sounds_and_picks_them_by_their_place() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = BROWSE;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Find);
        assert!(s.typing());
        s.type_text("808");
        s.key(Key::Enter, Mods::default());
        assert!(!s.create.finding && s.create.find == "808");
        paint_at(&mut s, 915.0, 412.0);
        let shown: Vec<_> = s.hits.iter().filter(|h| matches!(h.target, Target::Create(Cr::Item(_)))).collect();
        assert!(shown.len() >= 2, "the 808 and its presets");
        let i = sounds().iter().position(|(_, k)| *k == Sound::Bass808).unwrap();
        assert!(matches!(shown[0].target, Target::Create(Cr::Item(n)) if n == i));
        let next = sounds().iter().position(|(n, _)| n == "808 long").unwrap();
        assert!(matches!(shown[1].target, Target::Create(Cr::Item(n)) if n == next), "picked by their place");
    }

    #[test]
    fn song_and_next_grow_the_pattern_into_sections() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SONG;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::AutoArrange);
        assert_eq!(s.create.project.markers.len(), 8);
        tap(&mut s, Cr::Undo);
        assert_eq!(s.create.project.clips.len(), 1, "undo brings the loop back");
        tap(&mut s, Cr::NextSection);
        assert_eq!(s.create.project.clips.len(), 2);
        assert_eq!(s.create.project.markers[0].name, "Build");
    }

    #[test]
    fn the_file_panel_starts_from_templates() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Files);
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Template(2));
        assert_eq!(s.create.project.bpm, 140.0);
        assert!(!s.create.files);
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.project.bpm, 124.0, "a template undoes");
    }
    #[test]
    fn an_empty_project_invites_a_beat_in_one_tap() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.project = crate::create::template(0);
        for (w, h) in [(890.0, 411.0), (1600.0, 1000.0)] {
            paint_at(&mut s, w, h);
            let r = s.rect_of(Target::Create(Cr::Starter)).expect("the invite is shown");
            assert!(r.w >= TOUCH && r.h >= TOUCH && r.x + r.w <= w + 0.5, "{w}: {r:?}");
        }
        tap(&mut s, Cr::Starter);
        assert!(s.create.project.patterns[0].steps[0].iter().any(|&v| v > 0), "the beat is in");
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Starter)).is_none(), "and the invite goes");
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert!(s.create.project.patterns[0].steps.iter().flatten().all(|&v| v == 0), "it undoes");
    }

    /// From nothing to a file: a beat, a melody over it, a strip turned down, and the song written out.
    #[test]
    fn a_beat_then_a_melody_then_a_mix_exports_headless() {
        let (w, h) = (890.0, 411.0);
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.project = crate::create::template(0);
        paint_at(&mut s, w, h);
        tap(&mut s, Cr::Starter);
        paint_at(&mut s, w, h);
        tap(&mut s, Cr::Section(PIANO));
        paint_at(&mut s, w, h);
        let g = s.create.piano;
        for k in 0..4 {
            let at = (g.r.x + g.px * (k as f32 * 4.0 + 0.5), g.r.y + KEY_ROW * (k as f32 + 4.5));
            s.create_press(Cr::Grid, at);
            s.create_release(Cr::Grid, at);
            paint_at(&mut s, w, h);
        }
        let ch = s.create.channel;
        assert!(s.create.project.patterns[0].notes[ch].len() >= 4, "the melody is drawn");
        tap(&mut s, Cr::Section(MIXER));
        paint_at(&mut s, w, h);
        let out = s.hits.iter().find(|t| matches!(t.target, Target::Create(_)) && t.rect.y + t.rect.h > h + 0.5);
        assert!(out.is_none(), "the mixer fits the phone: {out:?}");
        let r = s.rect_of(Target::Create(Cr::Fader(1))).expect("the drums' fader");
        assert!(r.w >= TOUCH && r.h >= TOUCH, "a fader big enough to hold: {r:?}");
        let before = s.create.project.strips[1].volume;
        s.create_press(Cr::Fader(1), (r.x + r.w * 0.5, r.y + r.h * 0.5));
        s.create_drag(Cr::Fader(1), r.x + r.w * 0.5, r.y + r.h * 0.5 + 40.0);
        s.create_release(Cr::Fader(1), (r.x + r.w * 0.5, r.y + r.h * 0.5 + 40.0));
        assert!(s.create.project.strips[1].volume < before, "the drums come down");
        let dir = std::env::temp_dir().join(format!("create-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = render::export(&s.create.project, What::Song, &dir, "beat", render::Format::Wav(16)).unwrap();
        assert!(std::fs::metadata(&out).unwrap().len() > 48_000, "a second or more of sound");
        let pcm = render::render(&s.create.project, What::Song, 48_000);
        assert!(pcm.iter().any(|v| v.abs() > 0.01) && pcm.iter().all(|v| v.is_finite()), "heard, never broken");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A busy project painted while scrolled: each frame of each view must stay well inside a frame's time.
    #[test]
    fn scrolling_the_playlist_piano_and_mixer_stays_fast() {
        // A speed budget: llvm-cov's counters (it sets LLVM_PROFILE_FILE) slow every line, so there it says nothing.
        if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
            return;
        }
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        for _ in 0..12 {
            s.create.project.add_channel("Lead", Sound::Synth { wave: 0, attack: 4, release: 80, glide: 0 });
        }
        for c in 0..s.create.project.channels.len() {
            let notes = (0..64).map(|i| Note::new(i * STEP, STEP, 40 + (i % 36) as u8, 100)).collect();
            s.create.project.patterns[0].notes[c] = notes;
        }
        s.create.project.clips =
            (0..400u32).map(|i| Clip::new((i % 8) as usize, (i / 8) * 16, 16, Kind::Pattern(0))).collect();
        let budget = if cfg!(debug_assertions) { 16.0 } else { 4.0 };
        // This thread's own CPU time, not the wall clock: other tests and other builds on the machine take cores
        // and preempt this one, which says nothing of what a frame costs. The best of a few rounds drops the
        // rounds whose caches another process emptied; the work each round does is the same.
        let wall = std::time::Instant::now();
        let cpu_ms =
            || djsugar_engine::thread_cpu_ns().map_or_else(|| wall.elapsed().as_secs_f64() * 1e3, |n| n as f64 / 1e6);
        // Windows counts a thread's time in 15.6 ms ticks: twenty frames of some 4 ms read up to 0.8 ms a frame off,
        // so there a round paints enough frames to take tens of ticks.
        let frames = if cfg!(windows) { 120 } else { 20 };
        // One painter for every frame, as the app keeps one: a new one per frame would lay out and rasterize every
        // letter again into an empty glyph atlas, work no frame on screen does.
        let mut p = paint_at(&mut s, 890.0, 411.0);
        let mut paint = |s: &mut State, w: f32, h: f32| {
            SIZE.set((w, h));
            p.begin(2.6);
            super::super::paint(&mut p, s, w, h);
        };
        for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
            for n in [PIANO, SONG, MIXER, RACK] {
                s.create.section = n;
                paint(&mut s, w, h);
                let ms = (0..5)
                    .map(|_| {
                        let t = cpu_ms();
                        for f in 0..frames {
                            s.create_wheel(w * 0.5, h * 0.6, if f % 2 == 0 { -40.0 } else { 20.0 });
                            paint(&mut s, w, h);
                        }
                        (cpu_ms() - t) / f64::from(frames)
                    })
                    .fold(f64::INFINITY, f64::min);
                eprintln!("create paint: section {n} at {w}: {ms:.2} ms a frame");
                assert!(ms < budget, "section {n} at {w}: {ms:.1} ms a frame");
            }
        }
    }

    #[test]
    fn a_lasso_chooses_notes_that_then_move_duplicate_and_delete_together() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = PIANO;
        s.create.project.patterns[0].notes[4] =
            (0..4).map(|k| Note::new(k * 2 * STEP, STEP, 60 + k as u8, 100)).collect();
        paint_at(&mut s, 1200.0, 800.0);
        tap(&mut s, Cr::Section(PIANO));
        paint_at(&mut s, 1200.0, 800.0);
        let g = s.create.piano;
        let row = |pitch: u8| g.r.y + (f32::from(HIGH) - f32::from(pitch) - g.y0 + 0.5) * KEY_ROW;
        let col = |step: f32| g.r.x + (step - g.x0) * g.px;
        tap(&mut s, Cr::Select);
        // A box over the first three notes.
        let (a, b) = ((col(0.0) + 1.0, row(63) - KEY_ROW), (col(4.5), row(60) + 4.0));
        s.create_press(Cr::Grid, a);
        s.create_drag(Cr::Grid, b.0, b.1);
        s.create_release(Cr::Grid, b);
        assert_eq!(s.create.sel, vec![0, 1, 2], "the box takes the notes it touches");
        // Held on one of them, all three move up two rows and a step on.
        let on = (col(2.5), row(61));
        s.create_press(Cr::Grid, on);
        s.create_drag(Cr::Grid, on.0 + g.px, on.1 - KEY_ROW * 2.0);
        s.create_release(Cr::Grid, (on.0 + g.px, on.1 - KEY_ROW * 2.0));
        let notes = &s.create.project.patterns[0].notes[4];
        let moved: Vec<(u32, u8)> = notes.iter().map(|n| (n.at / STEP, n.pitch)).collect();
        assert_eq!(moved, [(1, 62), (3, 63), (5, 64), (6, 63)], "together, the last left where it was");
        s.create_key(Key::Char('d'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.project.patterns[0].notes[4].len(), 7, "three more after them");
        assert_eq!(s.create.sel, vec![4, 5, 6], "and the copies chosen");
        assert_eq!(s.create.project.patterns[0].notes[4][4].at, 6 * STEP);
        s.create_key(Key::Delete, Mods::default());
        assert_eq!(s.create.project.patterns[0].notes[4].len(), 4, "the copies go together");
        s.create_key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.sel.len(), 4);
    }

    #[test]
    fn a_long_press_on_empty_rows_draws_a_lasso_instead_of_a_note() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = PIANO;
        s.create.project.patterns[0].notes[4] = vec![Note::new(4 * STEP, STEP, 60, 100)];
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Section(PIANO));
        paint_at(&mut s, 890.0, 411.0);
        let g = s.create.piano;
        let y = g.r.y + (f32::from(HIGH) - 60.0 - g.y0 + 0.5) * KEY_ROW;
        assert!(y > g.r.y && y < g.r.y + g.r.h, "the roll opens on its notes");
        let at = (g.r.x + g.px * (0.5 - g.x0), y);
        s.create_press(Cr::Grid, at);
        s.create.pressed_at = Some(std::time::Instant::now() - LONG_PRESS);
        s.create_drag(Cr::Grid, at.0 + g.px * 6.0, at.1 + 2.0);
        s.create_release(Cr::Grid, (at.0 + g.px * 6.0, at.1 + 2.0));
        assert_eq!(s.create.project.patterns[0].notes[4].len(), 1, "no note left behind");
        assert_eq!(s.create.note, Some(0), "the note under the box is chosen");
    }

    /// The rack and piano roll as pictures at phone landscape and desktop sizes, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn rack_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            for (name, section) in [("rack", RACK), ("piano", PIANO)] {
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = View::Create;
                let c = &mut s.create;
                c.section = section;
                c.channel = 4;
                let pat = &mut c.project.patterns[0];
                for (k, (at, len, pitch)) in
                    [(0, 3, 36), (4, 2, 43), (6, 2, 41), (8, 4, 39), (12, 2, 36), (14, 2, 34)].into_iter().enumerate()
                {
                    pat.notes[4].push(Note::new(at * STEP, len * STEP, pitch, 70 + k as u8 * 9));
                    pat.notes[3].push(Note::new(at * STEP, STEP, pitch + 12, 90));
                }
                c.sel = vec![1, 2, 3];
                c.centre_notes();
                let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
                p.begin(scale);
                super::super::paint(&mut p, &mut s, w as f32 / scale, h as f32 / scale);
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for c in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[c[2], c[1], c[0]]);
                        }
                    }
                    std::fs::write(format!("{dir}/{name}_{tag}.ppm"), out).unwrap();
                });
            }
        }
    }

    /// The SONG view as pictures on a landscape phone and a desktop, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn song_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (name, w, h, scale, full) in [
            ("song_phone", 2316, 1080, 2.6, true),
            ("song_desktop", 1920, 1080, 1.0, true),
            ("song_empty", 2316, 1080, 2.6, false),
        ] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            s.create.section = SONG;
            if full {
                s.create.project = crate::create::template(2);
                let p = &mut s.create.project;
                let bar = p.bar_steps();
                let len = p.patterns[0].len;
                p.clips.clear();
                // One pattern per channel, so each track reads as its own part.
                let whole = p.patterns[0].clone();
                p.patterns = (0..5)
                    .map(|k| {
                        let mut one = whole.clone();
                        one.name = p.channels[k].name.clone();
                        (0..one.steps.len()).filter(|&j| j != k).for_each(|j| {
                            one.steps[j].fill(0);
                            one.notes[j].clear();
                        });
                        one
                    })
                    .collect();
                for (track, from, to) in [(0, 0, 16), (1, 4, 16), (2, 8, 16), (3, 4, 12), (4, 8, 16)] {
                    for b in (from..to).step_by((len / bar).max(1) as usize) {
                        let mut c = Clip::new(track, b * bar, len, Kind::Pattern(track));
                        c.colour = [0, 1, 4, 6, 7][track];
                        p.clips.push(c);
                    }
                }
                let param = ParamId::new(p.channels[0].strip as u16, Slot::Strip, STRIP_GAIN);
                let ride = Kind::Automation { param, points: ramp_points(1) };
                p.clips.push(Clip::new(6, 4 * bar, 4 * bar, ride));
                p.markers = ["Intro", "Build", "Drop"]
                    .iter()
                    .zip([0, 4, 8])
                    .map(|(n, b)| crate::create::Marker { at: b * bar, name: (*n).into() })
                    .collect();
                p.looped = Some((8 * bar, 12 * bar));
                p.tempo = vec![(4 * bar, 140.0), (8 * bar, 150.0), (12 * bar, 128.0)];
                p.metre = vec![(12 * bar, (3, 4))];
                let mut take = Clip::new(5, 8 * bar, 4 * bar, Kind::Audio("/takes/Vox.opus".into()));
                (take.fades, take.curve) = ((bar, bar / 2), 3);
                take.takes = vec!["/takes/Vox 1.opus".into(), "/takes/Vox.opus".into(), "/takes/Vox 3.opus".into()];
                p.clips.push(take);
                s.create.clip = Some(3);
                s.create.cursor = 6 * bar;
            }
            let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            p.begin(scale);
            super::super::paint(&mut p, &mut s, w as f32 / scale, h as f32 / scale);
            let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
            gpu.render(&mut p, 0);
            gpu.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for c in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[c[2], c[1], c[0]]);
                    }
                }
                std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
            });
        }
    }

    /// Every section as pictures at the phone's landscape size and a desktop's, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            s.create.project = crate::create::template(3);
            let pr = &mut s.create.project;
            for (i, k) in [0u32, 3, 4, 7, 8, 11, 12, 14].into_iter().enumerate() {
                pr.patterns[0].notes[4].push(Note::new(k * STEP, STEP * 2, [48, 51, 55, 53][i % 4], 70 + 6 * i as u8));
            }
            for t in 0..4usize {
                for b in 0..6u32 {
                    if (t as u32 + b) % 3 != 2 {
                        pr.clips.push(Clip::new(t, b * 16, 16, Kind::Pattern(0)));
                    }
                }
            }
            // One past the sections is the phone's MORE panel open over the song.
            for n in 0..=SECTIONS.len() as u8 {
                let (lw, lh) = (w as f32 / scale, h as f32 / scale);
                if n >= BROWSE && lw >= WIDE {
                    continue;
                }
                let more = usize::from(n) == SECTIONS.len();
                (s.create.section, s.create.bars.more, s.create.bars.was) = (if more { SONG } else { n }, more, None);
                s.create.channel = 4;
                s.create.centre_notes();
                let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
                p.begin(scale);
                super::super::paint(&mut p, &mut s, lw, lh);
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for c in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[c[2], c[1], c[0]]);
                        }
                    }
                    let name = SECTIONS.get(usize::from(n)).map_or("more".into(), |l| l.to_lowercase());
                    std::fs::write(format!("{dir}/{tag}-{name}.ppm"), out).unwrap();
                });
            }
        }
    }
}
