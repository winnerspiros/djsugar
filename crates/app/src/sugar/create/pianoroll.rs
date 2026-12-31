//! The piano roll: notes drawn, painted, cut, muted and chosen by touch or mouse, their levels set in the lane
//! under them, chords stamped, and the tools with knobs heard as they turn. What is drawn is in `pianoroll_view`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djsugar_studio::instrument::presets::{Engine, PRESETS};
use djsugar_studio::instrument::{DRUM_KEYS, DRUM_PARTS, Kind as Inst};
use sugar_layout::Rect;

use super::pianoroll_chords::{self as chords, CHORDS};
use super::pianoroll_phrases as phrases;
use super::pianoroll_step::{Hand, St, Steps};
use super::pianoroll_tools::{self as tools, Ctx, KNOBS, More, Quick, Say, Tool};
use super::pianoroll_touch::{ZOOM_BACK, ZOOM_CHOSEN};
use super::{Cr, Create, LONG_PRESS, PIANO};
use crate::create::render::What;
use crate::create::{Kind, NAMES, NOTE_COLOURS, Note, PPQ, Project, SCALES, STEP, Sound, ideas, in_scale};
use crate::state::{Key, Mods, State, Target};

mod hints;
mod key;
mod marks;
pub use hints::hint;
mod record;
mod send;
mod span;

/// What a touch on the notes does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Draw,
    Paint,
    /// One hit a cell of the snap, put down or taken away as the cells are passed, as on a drum machine.
    Hits,
    Erase,
    Mute,
    Slice,
    Select,
    Zoom,
    Hear,
}

/// The modes and how each reads.
pub const MODES: [(&str, Mode); 9] = [
    ("Draw", Mode::Draw),
    ("Paint", Mode::Paint),
    ("Hits", Mode::Hits),
    ("Erase", Mode::Erase),
    ("Mute", Mode::Mute),
    ("Slice", Mode::Slice),
    ("Select", Mode::Select),
    ("Zoom", Mode::Zoom),
    ("Hear", Mode::Hear),
];

/// The snaps and their ticks: the first follows the zoom, and a bar is as long as the song's. T is a triplet, D is
/// dotted; the last but one holds to the notes around.
pub const SNAPS: [(&str, u32); 19] = [
    ("Auto", 0),
    ("Bar", 0),
    ("1/2", PPQ * 2),
    ("1/4", PPQ),
    ("1/8", PPQ / 2),
    ("1/16", STEP),
    ("1/32", STEP / 2),
    ("1/64", STEP / 4),
    ("1/2T", PPQ * 4 / 3),
    ("1/4T", PPQ * 2 / 3),
    ("1/8T", PPQ / 3),
    ("1/16T", PPQ / 6),
    ("1/32T", PPQ / 12),
    ("1/64T", PPQ / 24),
    ("1/4D", PPQ * 3 / 2),
    ("1/8D", PPQ * 3 / 4),
    ("1/16D", PPQ * 3 / 8),
    ("Notes", 1),
    ("Off", 1),
];
const BAR_SNAP: usize = 1;
const SIXTEENTHS: usize = 5;
pub(super) const NOTES_SNAP: usize = SNAPS.len() - 2;

/// The lane under the notes: which of their levels it shows and sets, short for its button and in full.
pub const LANES: [&str; 8] = ["Vel", "Pan", "Mod X", "Pitch", "Chance", "Rel", "Colour", "Mod Y"];
pub const LANE_NAMES: [&str; 8] = ["Velocity", "Pan", "Mod X", "Fine pitch", "Chance", "Release", "Colour", "Mod Y"];
pub const COLOUR_LANE: usize = 6;
/// The lanes as they are listed and stepped through.
pub const LANE_ORDER: [u8; 8] = [0, 1, 5, 3, 2, 7, 4, 6];

/// Which rows are shown: every key, the scale's, or those with notes.
pub const FOLDS: [&str; 3] = ["All keys", "Scale keys", "Used keys, drums"];

/// The lists the tool row opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    /// What a touch does, and what is done with chosen notes; the second alone where the modes have buttons.
    Mode,
    Notes,
    Channel,
    Snap,
    Key,
    Chord,
    Tools,
    /// Notes suggested to fit what the song plays.
    Ideas,
    /// Phrases kept, to put in at the marker.
    Phrases,
    View,
    Lane,
    /// The open tool's ready-made settings, and the user's own.
    Presets,
}

/// What a press in the piano roll touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pr {
    Grid,
    Keys,
    Ruler,
    Overview,
    Lane,
    /// The seam between the notes and the lane, dragged to size it.
    Seam,
    Menu(Menu),
    /// The list of modes, from a button that shows the one a touch does now.
    Modes(Mode),
    /// The list of the lane that is not the one last touched.
    Other,
    /// The ground round an open list, which shuts it, and the list's own, which scrolls it.
    Away,
    List,
    Mode(Mode),
    Channel(usize),
    Snap(u8),
    Root(u8),
    Scale(u8),
    /// Notes drawn and moved land on the scale.
    Lock,
    Chord(u8),
    Voicing(u8),
    /// A chord of the key, put in where the marker stands.
    Offer(u8),
    /// One of the chords that go well after what is at the marker, put in there.
    Next(u8),
    /// Chords, a bass and a melody on channels of their own.
    WholeTune,
    Progression(u8),
    Feel(u8),
    Catch,
    /// The channel's steps made notes.
    Steps,
    /// The chosen notes, and new ones, given a colour; and those of that colour chosen.
    Colour(u8),
    SameColour,
    /// The chosen notes, or all, kept as a phrase; one put in at the marker, or taken away while FORGET is on.
    Keep,
    /// The same kept as a MIDI file, for other programs too.
    KeepMidi,
    Phrase(u16),
    Forget,
    /// Notes written down from a sound: the open channel's, or the one picked in the browser.
    Listen,
    Quick(Quick),
    /// A tool with knobs opened; in it a knob, its knobs put back, and done with it, kept or not.
    Tool(Tool),
    Knob(u8),
    Reset,
    /// The next idea of an open tool that has many.
    Another,
    Done(bool),
    Fold(u8),
    Ghosts,
    /// The pattern's chords written along the ruler.
    Names,
    /// The browser's picked sound drawn behind the notes.
    Backdrop,
    Follow,
    Aloud,
    Typing,
    /// A take clears the notes it comes to, rather than playing over them.
    Replace,
    /// The beats the chosen notes take go round while the pattern plays.
    LoopSpan,
    /// Notes put in a step at a time.
    Step(St),
    Fit,
    /// The view zoomed, by place in [`super::pianoroll_touch::ZOOMS`].
    Zoom(u8),
    /// The pattern played from the marker.
    FromMarker,
    LaneKind(u8),
    /// Drags in the lane draw a straight line; or move every level by as much.
    Line,
    Together,
    /// Two lanes under the notes, one over the other.
    Second,
    /// An end pulled stretches all the chosen notes, their starts too.
    Stretch,
    /// The lane tall, short or away.
    LaneSize,
    Copy,
    Cut,
    Paste,
    Dup,
    Delete,
    All,
    Invert,
    /// Time put in, or taken out, where the chosen notes are, or a bar of it at the marker.
    Space(bool),
    /// A named place put at the marker, or taken from it; and named place `n` of the pattern tapped.
    MarkHere,
    Mark(u16),
    /// A setting of the open tool's knobs taken, ready-made ones first, or taken away while FORGET is on; and
    /// its knobs as they stand kept as one.
    Preset(u8),
    KeepKnobs,
    /// The chosen notes sent to another channel, and whether a copy of them stays.
    SendTo(usize),
    Copying,
    /// The song's key told from its notes.
    FindKey,
    /// Notes go with the key when it is changed.
    Rekey,
}

/// The part of a note touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Body,
    Start,
    End,
}

/// Something held and moved in the roll. Places are in ticks and rows, so a view scrolled under it holds true.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    /// The chosen notes, by note `i`: moved, or pulled by one end; `new` was put down by this touch.
    Notes {
        i: usize,
        part: Part,
        from: (f32, f32),
        new: bool,
        moved: bool,
    },
    /// Notes laid one after another from the first at `at`, as far as `done` lengths before or after it.
    Paint {
        at: u32,
        done: (i32, i32),
    },
    /// Hits put down, or taken away, in the cells passed.
    Hits(bool),
    Erase,
    Mute(bool),
    Slice {
        from: (f32, f32),
    },
    Lasso {
        from: (f32, f32),
    },
    Zoom {
        from: (f32, f32),
    },
    /// Notes heard as the pointer passes them.
    Hear,
    Keys,
    /// Ticks of the ruler dragged along, and whether far enough to choose the notes there.
    Range {
        from: f32,
        moved: bool,
    },
    /// The overview dragged along, and the steps it showed as that began.
    Overview(f32),
    Lane {
        from: (f32, f32),
    },
    Seam,
    /// The view moved, by the tick and row taken hold of.
    Pan {
        from: (f32, f32),
    },
    /// The open list scrolled from where it was.
    List(f32),
    Knob(u8),
}

/// Where the notes are drawn, to turn a touch into ticks and keys.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub r: Rect,
    /// Pixels to a step and to a row, and the steps and rows scrolled off.
    pub px: f32,
    pub row: f32,
    pub x0: f32,
    pub y0: f32,
}

impl Grid {
    pub fn tick_at(&self, x: f32) -> f32 {
        ((x - self.r.x) / self.px + self.x0) * STEP as f32
    }

    pub fn row_at(&self, y: f32) -> f32 {
        (y - self.r.y) / self.row + self.y0
    }

    pub fn x_of(&self, tick: f32) -> f32 {
        self.r.x + (tick / STEP as f32 - self.x0) * self.px
    }

    pub fn y_of(&self, row: f32) -> f32 {
        self.r.y + (row - self.y0) * self.row
    }
}

/// The keys shown, from the top row down, and the row of each key (the nearest shown one's when folded away).
#[derive(Debug)]
pub struct Rows {
    pub keys: Vec<u8>,
    pub of: [u8; 128],
}

impl Rows {
    fn fill(&mut self, show: impl Fn(u8) -> bool) {
        self.keys.clear();
        self.keys.extend((0..128).rev().filter(|&k| show(k)));
        if self.keys.is_empty() {
            self.keys.extend((0..128).rev());
        }
        let mut row = 0;
        for k in (0..128u8).rev() {
            while row + 1 < self.keys.len() && self.keys[row] > k && k.abs_diff(self.keys[row + 1]) < self.keys[row] - k
            {
                row += 1;
            }
            self.of[usize::from(k)] = row as u8;
        }
    }

    pub fn key(&self, row: f32) -> u8 {
        self.keys[(row.max(0.0) as usize).min(self.keys.len() - 1)]
    }
}

/// A tool with its knobs open: the notes as they were, and which were chosen.
#[derive(Debug)]
pub struct Open {
    pub tool: Tool,
    base: Vec<Note>,
    sel: Vec<usize>,
    /// What the other channels play, for a tool that fits to it, and the rounds they came in before it.
    around: tools::Around,
    loops: Vec<u32>,
}

/// Two fingers on the notes as they met: the gaps between them, the view then, and the tick and row in their
/// middle.
#[derive(Clone, Copy, Debug)]
struct Spread {
    gap: (f32, f32),
    px: f32,
    row: f32,
    at: (f32, f32),
}

/// Notes being written down from a sound on a thread of their own, and what came of it.
type Listening = Arc<Mutex<Option<Result<Vec<Note>, String>>>>;

/// What chosen notes are of: the pattern, the channel's id, and where the project's patterns lie in memory, which
/// is elsewhere once another project, or another step of its history, is opened in its place.
type Place = (usize, u16, usize);

/// A sound being written down, and what it is for: the project, pattern and channel then open, and whether the
/// sound is that channel's own.
#[derive(Debug)]
struct Writing {
    slot: Listening,
    project: String,
    pattern: usize,
    channel: u16,
    own: bool,
}

/// The piano roll's own state.
#[derive(Debug)]
pub struct Roll {
    pub mode: Mode,
    pub snap: usize,
    /// The chosen notes of the open channel, by place, in order; and what they are of.
    pub sel: Vec<usize>,
    on: Place,
    /// The channel's notes as the touch now down found them, those it moves as they were, and whether undo has
    /// kept them.
    before: Vec<Note>,
    pub(super) taken: Vec<Note>,
    pub(super) kept: bool,
    pub hold: Option<Hold>,
    /// What the touch that holds it is on: another finger's moves elsewhere are not its.
    by: Pr,
    /// What is held is held by the mouse's right or middle button.
    pub side: bool,
    /// The touch lets go of the snap.
    free: bool,
    /// Where the pointer was at the last move, and when the touch began.
    pub at: (f32, f32),
    down: Option<Instant>,
    /// Where the touch began, and whether it is the mouse's.
    began: (f32, f32),
    pub mouse: bool,
    /// The note held was not chosen before this touch.
    pub(super) joined: bool,
    /// The last note tapped and when, for a second tap to take away.
    tapped: Option<(usize, Instant)>,
    /// The modifier keys held.
    pub mods: Mods,
    /// What a new note is like: the last one touched. No length is the snap's.
    pub last: Note,
    pub slide: bool,
    /// New notes are slides that carry those they are over.
    pub carry: bool,
    /// Where typed notes, pasted ones and offered chords go, and where the pattern is played from, in ticks.
    pub marker: u32,
    /// The ticks of the pattern played round, when that is not all of it.
    pub part: Option<(u32, u32)>,
    /// When the ruler was last tapped, for a second tap to play from there.
    pub(super) ruled: Option<Instant>,
    /// The place in time whose levels the wheel last turned, and when.
    pub(super) wheeled: Option<(u32, Instant)>,
    /// The tick the pattern is asked to play from.
    pub(super) cue: Option<u32>,
    copied: Vec<Note>,
    pub chord: usize,
    pub voicing: usize,
    pub lock: bool,
    pub fold: usize,
    pub ghosts: bool,
    /// The chords of the pattern are named along the ruler; and the keys sounding in each beat, kept between
    /// frames.
    pub names: bool,
    pub chord_keys: Vec<u128>,
    /// The browser's picked sound is drawn behind the notes.
    pub backdrop: bool,
    pub follow: bool,
    /// Notes are heard as they are put down and moved.
    pub aloud: bool,
    /// The computer's keys play notes in, rather than pick tools.
    pub typing: bool,
    pub steps: Steps,
    pub lane: usize,
    pub line: bool,
    pub together: bool,
    /// The other lane shown, whether it stands over the one last touched, and where it is.
    pub second: Option<usize>,
    pub low: bool,
    pub other_r: Rect,
    pub stretch: bool,
    /// The lane's share of the height; 0 is away.
    pub lane_size: f32,
    /// The list open, and where along the tool row its button is.
    pub menu: Option<Menu>,
    pub menu_x: f32,
    pub list_y: f32,
    pub open: Option<Open>,
    /// Which idea the last whole tune was, and the notes it gave each channel, by id.
    pub tune_idea: i32,
    pub tune: Vec<(u16, Vec<Note>)>,
    /// Each tool's knobs as last left.
    pub knobs: [[i32; KNOBS]; Tool::ALL.len()],
    /// As last drawn.
    pub grid: Grid,
    pub rows: Rows,
    pub lane_r: Rect,
    pub area: Rect,
    pub over: Rect,
    pub sliders: Vec<Rect>,
    /// The notes are to be put in the middle, or fitted to the view, when next drawn.
    pub centre: bool,
    pub fit: bool,
    /// The view before the last zoom asked for: its pixels to a step and row, and its place.
    pub(super) viewed: Option<(f32, f32, f32, f32)>,
    /// Keys to be sounding, those that are, and when they stop.
    want: Vec<u8>,
    rung: Vec<(usize, u8)>,
    hush: Option<Instant>,
    /// The phrases as last looked for, whether a tap on one takes it away, and what is to be told of them.
    pub phrases: Vec<(String, PathBuf)>,
    pub forget: bool,
    told: Option<String>,
    /// The user's own settings of the open tool, as last looked for.
    pub presets: Vec<(String, [i32; KNOBS])>,
    /// Notes sent to another channel leave a copy here.
    pub copying: bool,
    /// Every pitched channel's notes go with the song's key when it is changed.
    pub rekey: bool,
    /// Asked to write a sound down, and the writing under way.
    asked: bool,
    listening: Option<Writing>,
    /// There is no sound to hear notes on.
    deaf: bool,
    spread: Option<Spread>,
    /// When the view last scrolled itself, and whether the playhead was in it then: one scrolled away from is
    /// left be.
    ticked: Option<Instant>,
    seen: bool,
    wipe: record::Wipe,
    /// Kept between frames so that painting one allocates nothing: which notes are chosen, where notes start
    /// in order, and a line of text.
    pub chosen: Vec<bool>,
    pub starts: Vec<(u32, u32, u8)>,
    pub text: String,
    /// The notes in view when last drawn.
    pub shown: usize,
}

impl Default for Roll {
    fn default() -> Self {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        let mut rows = Rows { keys: Vec::new(), of: [0; 128] };
        rows.fill(|_| true);
        Roll {
            mode: Mode::Draw,
            snap: SIXTEENTHS,
            sel: Vec::new(),
            on: Place::default(),
            before: Vec::new(),
            taken: Vec::new(),
            kept: false,
            hold: None,
            by: Pr::Grid,
            side: false,
            free: false,
            at: (0.0, 0.0),
            down: None,
            began: (0.0, 0.0),
            mouse: false,
            joined: false,
            tapped: None,
            mods: Mods::default(),
            last: Note::new(0, 0, 60, 100),
            slide: false,
            carry: false,
            marker: 0,
            part: None,
            ruled: None,
            wheeled: None,
            cue: None,
            copied: Vec::new(),
            chord: 0,
            voicing: 0,
            lock: false,
            fold: 0,
            ghosts: true,
            names: true,
            chord_keys: Vec::new(),
            backdrop: false,
            follow: true,
            aloud: true,
            typing: false,
            steps: Steps::default(),
            lane: 0,
            line: false,
            together: false,
            second: None,
            low: false,
            other_r: none,
            stretch: false,
            lane_size: 0.2,
            menu: None,
            menu_x: 0.0,
            list_y: 0.0,
            open: None,
            tune_idea: 0,
            tune: Vec::new(),
            knobs: Tool::ALL.map(Tool::start),
            grid: Grid { r: none, px: 28.0, row: 0.0, x0: 0.0, y0: 60.0 },
            rows,
            lane_r: none,
            area: none,
            over: none,
            sliders: Vec::new(),
            centre: true,
            fit: false,
            viewed: None,
            want: Vec::new(),
            rung: Vec::new(),
            hush: None,
            phrases: Vec::new(),
            forget: false,
            told: None,
            presets: Vec::new(),
            copying: false,
            rekey: false,
            asked: false,
            listening: None,
            deaf: false,
            spread: None,
            ticked: None,
            wipe: record::Wipe::default(),
            seen: true,
            chosen: Vec::new(),
            starts: Vec::new(),
            text: String::new(),
            shown: 0,
        }
    }
}

/// The least and most pixels to a step and to a row.
const PX: (f32, f32) = (1.5, 240.0);
const ROW: (f32, f32) = (7.0, 56.0);
/// This close to the view's edge a drag begins to scroll it.
const EDGE: f32 = 20.0;
/// A second tap within this takes a note away.
pub(super) const TWICE: Duration = Duration::from_millis(400);
/// A tapped note is heard at least this long.
const RING: Duration = Duration::from_millis(220);
/// Lowest C, then the keys over it, on the computer's two rows of letters.
pub(super) const LOW_KEYS: &str = "zsxdcvgbhnjm";
pub(super) const HIGH_KEYS: &str = "q2w3er5t6y7ui9o0p";

/// Where a lane rests: pan and pitch stand from their middle, the rest from the bottom.
pub fn rest(lane: usize) -> f32 {
    if matches!(lane, 1 | 3) { 0.5 } else { 0.0 }
}

/// A note's level on `lane` of [`LANES`], 0 to 1, and as written.
pub fn level(n: &Note, lane: usize) -> (f32, i32) {
    match lane {
        1 => ((f32::from(n.pan) + 64.0) / 127.0, n.pan.into()),
        2 => (f32::from(n.modulation) / 127.0, n.modulation.into()),
        3 => ((f32::from(n.fine) + 100.0) / 200.0, n.fine.into()),
        4 => (f32::from(n.chance) / 100.0, n.chance.into()),
        5 => (f32::from(n.release) / 127.0, n.release.into()),
        7 => (f32::from(n.mod_y) / 127.0, n.mod_y.into()),
        COLOUR_LANE => (f32::from(n.colour) / (NOTE_COLOURS.len() - 1) as f32, n.colour.into()),
        _ => (f32::from(n.vel) / 127.0, n.vel.into()),
    }
}

/// What a level on `lane` is counted in.
pub fn unit(lane: usize) -> &'static str {
    match lane {
        3 => " ct",
        4 => "%",
        _ => "",
    }
}

/// Sets a note's level on `lane` from `u`, 0 to 1.
pub fn set_level(n: &mut Note, lane: usize, u: f32) {
    match lane {
        1 => n.pan = (u * 127.0 - 64.0).round().clamp(-64.0, 63.0) as i8,
        2 => n.modulation = (u * 127.0).round() as u8,
        3 => n.fine = (u * 200.0 - 100.0).round().clamp(-100.0, 100.0) as i8,
        4 => n.chance = (u * 100.0).round().clamp(1.0, 100.0) as u8,
        5 => n.release = (u * 127.0).round() as u8,
        7 => n.mod_y = (u * 127.0).round() as u8,
        COLOUR_LANE => n.colour = (u * (NOTE_COLOURS.len() - 1) as f32).round() as u8,
        _ => n.vel = (u * 127.0).round().clamp(1.0, 127.0) as u8,
    }
}

/// The drum `sound` plays on `key`, for a kit.
pub fn drum(sound: &Sound, key: u8) -> Option<&str> {
    if let Sound::Kit(k) = sound {
        let on = |i: &usize| k.key_of(*i) == key && !k.pads[*i].layers.is_empty();
        return (0..k.pads.len()).find(on).map(|i| k.pads[i].name.as_str());
    }
    let kit = match sound {
        Sound::Drum(_) => true,
        Sound::Preset(n) => PRESETS.get(usize::from(*n)).is_some_and(|p| matches!(p.engine, Engine::Drums)),
        Sound::Studio(spec) => matches!(spec.kind, Inst::Drums),
        _ => false,
    };
    let part = DRUM_KEYS.iter().position(|&k| k == key).filter(|_| kit)?;
    DRUM_PARTS.get(part).copied()
}

/// The modifier a typed letter is held with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum With {
    None,
    Shift,
    Ctrl,
    Alt,
}

/// The letters and what each does: what the keys read, and what the lists write beside a button.
const TYPED: [(With, char, Pr); 57] = [
    (With::None, 'p', Pr::Mode(Mode::Draw)),
    (With::None, 'b', Pr::Mode(Mode::Paint)),
    (With::None, 'n', Pr::Mode(Mode::Hits)),
    (With::None, 'd', Pr::Mode(Mode::Erase)),
    (With::None, 't', Pr::Mode(Mode::Mute)),
    (With::None, 'c', Pr::Mode(Mode::Slice)),
    (With::None, 'e', Pr::Mode(Mode::Select)),
    (With::None, 'z', Pr::Mode(Mode::Zoom)),
    (With::None, 'y', Pr::Mode(Mode::Hear)),
    (With::None, 'f', Pr::Fit),
    (With::None, 's', Pr::Quick(Quick::Carry)),
    (With::Shift, 's', Pr::Quick(Quick::Slide)),
    (With::None, 'k', Pr::Lock),
    (With::None, 'g', Pr::Ghosts),
    (With::Shift, 'l', Pr::LoopSpan),
    (With::None, 'm', Pr::MarkHere),
    (With::Shift, 'z', Pr::Zoom(ZOOM_BACK)),
    (With::Shift, 'f', Pr::Zoom(ZOOM_CHOSEN)),
    (With::Shift, 'q', Pr::Quick(Quick::Starts)),
    (With::Shift, 'd', Pr::Quick(Quick::Short)),
    (With::Ctrl, 'a', Pr::All),
    (With::Ctrl, 'i', Pr::Invert),
    (With::Ctrl, 'c', Pr::Copy),
    (With::Ctrl, 'x', Pr::Cut),
    (With::Ctrl, 'v', Pr::Paste),
    (With::Ctrl, 'd', Pr::Dup),
    (With::Ctrl, 'b', Pr::Dup),
    (With::Ctrl, 'q', Pr::Quick(Quick::Quantize)),
    (With::Ctrl, 'l', Pr::Quick(Quick::Legato)),
    (With::Ctrl, 'u', Pr::Quick(Quick::Chop)),
    (With::Ctrl, 'g', Pr::Quick(Quick::Glue)),
    (With::Ctrl, 't', Pr::Typing),
    (With::Shift, 't', Pr::Step(St::On)),
    (With::Alt, 'q', Pr::Tool(Tool::Quantize)),
    (With::Alt, 'u', Pr::Tool(Tool::Chop)),
    (With::Alt, 's', Pr::Tool(Tool::Strum)),
    (With::Alt, 'a', Pr::Tool(Tool::Arp)),
    (With::Alt, 'f', Pr::Tool(Tool::Flam)),
    (With::Alt, 'w', Pr::Tool(Tool::Claw)),
    (With::Alt, 'l', Pr::Tool(Tool::Joins)),
    (With::Alt, 'k', Pr::Tool(Tool::Limit)),
    (With::Alt, 'y', Pr::Tool(Tool::Flip)),
    (With::Alt, 'r', Pr::Tool(Tool::Random)),
    (With::Alt, 'x', Pr::Tool(Tool::Levels)),
    (With::Alt, 'o', Pr::Tool(Tool::Lfo)),
    (With::Alt, 'e', Pr::Tool(Tool::Riff)),
    (With::Alt, 'p', Pr::Tool(Tool::Props)),
    (With::Alt, 'd', Pr::Tool(Tool::Echo)),
    (With::Alt, 'h', Pr::Tool(Tool::Euclid)),
    (With::Alt, 't', Pr::Tool(Tool::Stretch)),
    (With::Alt, 'n', Pr::Tool(Tool::Harmony)),
    (With::Alt, 'c', Pr::Tool(Tool::Chords)),
    (With::Alt, 'i', Pr::Tool(Tool::Melody)),
    (With::Alt, 'b', Pr::Tool(Tool::Bass)),
    (With::Alt, 'v', Pr::Tool(Tool::Voices)),
    (With::Alt, 'g', Pr::Tool(Tool::Groove)),
    (With::Alt, 'm', Pr::Quick(Quick::Mute)),
];

/// What `c` does with the modifiers `m`.
fn typed(c: char, m: Mods) -> Option<Pr> {
    let with = match (m.ctrl, m.alt, m.shift, m.meta) {
        (false, false, false, false) => With::None,
        (false, false, true, false) => With::Shift,
        (true, false, _, _) => With::Ctrl,
        (false, true, _, _) => With::Alt,
        _ => return None,
    };
    TYPED.iter().find(|k| k.0 == with && k.1 == c).map(|k| k.2)
}

/// The keys that do `t`, as written beside its button.
pub fn keys_of(t: Pr) -> Option<String> {
    let ctrl = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
    match t {
        Pr::Quick(Quick::Up(by)) => {
            let way = if by > 0 { "Up" } else { "Down" };
            Some(format!("{}+{way}", if by.abs() > 1 { ctrl } else { "Shift" }))
        }
        Pr::Quick(Quick::More(More::KeyUp)) => Some("Alt+Up".into()),
        Pr::Quick(Quick::More(More::KeyDown)) => Some("Alt+Down".into()),
        Pr::Delete => Some("Del".into()),
        Pr::Space(false) => Some(format!("{ctrl}+Del")),
        _ => TYPED.iter().find(|k| k.2 == t).map(|&(with, c, _)| {
            let c = c.to_ascii_uppercase();
            match with {
                With::None => c.to_string(),
                With::Shift => format!("Shift+{c}"),
                With::Ctrl => format!("{ctrl}+{c}"),
                With::Alt => format!("Alt+{c}"),
            }
        }),
    }
}

impl Roll {
    /// Whether a frame is wanted while nothing is touched: a note ringing out, a sound being written down.
    pub fn busy(&self) -> bool {
        self.sounding() || self.listening()
    }

    pub fn sounding(&self) -> bool {
        !self.rung.is_empty() || !self.want.is_empty()
    }

    pub fn listening(&self) -> bool {
        self.asked || self.listening.is_some()
    }

    /// Whether the view scrolls under a pointer held past its edge.
    pub fn gliding(&self) -> bool {
        self.push() != (0.0, 0.0)
    }

    /// Every key heard is let go at the next frame.
    pub(super) fn still(&mut self) {
        self.want.clear();
    }

    /// The keys sounding, a bit each.
    pub fn ringing(&self) -> u128 {
        self.want.iter().fold(0, |m, k| m | 1 << (k & 127))
    }

    /// The ticks between the finest lines drawn, for a snap with a `bar` of so many.
    pub fn line_ticks(&self, bar: u32) -> u32 {
        match SNAPS[self.snap.min(SNAPS.len() - 1)].1 {
            0 if self.snap == BAR_SNAP => bar,
            0 | 1 => STEP,
            t => t,
        }
    }

    /// How fast the view scrolls, in pixels a second: the further the pointer is past the edge the faster.
    fn push(&self) -> (f32, f32) {
        let r = self.grid.r;
        // A finger cannot leave the screen: from a little inside the edge, once it has been dragged there.
        let past = |at: f32, was: f32, lo: f32, hi: f32| {
            let into = if (at - was).abs() > EDGE { EDGE } else { 0.0 };
            (at - hi + into).max(0.0) - (lo + into - at).max(0.0)
        };
        let x = past(self.at.0, self.began.0, r.x, r.x + r.w);
        let y = past(self.at.1, self.began.1, r.y, r.y + r.h);
        let (x, y) = ((x * 12.0).clamp(-1200.0, 1200.0), (y * 8.0).clamp(-800.0, 800.0));
        match self.hold {
            Some(Hold::Notes { part: Part::Body, .. } | Hold::Lasso { .. }) => (x, y),
            Some(Hold::Notes { .. } | Hold::Paint { .. } | Hold::Hits(_) | Hold::Lane { .. } | Hold::Range { .. }) => {
                (x, 0.0)
            }
            _ => (0.0, 0.0),
        }
    }

    /// The view moved by hand: the playhead is not followed until it comes back into it.
    fn go(&mut self, x0: f32, y0: f32) {
        self.scroll_to(x0, y0);
        self.seen = false;
    }

    pub(super) fn scroll_to(&mut self, x0: f32, y0: f32) {
        let g = &mut self.grid;
        g.x0 = x0.max(0.0);
        g.y0 = y0.clamp(0.0, (self.rows.keys.len() as f32 - g.r.h / g.row.max(1.0)).max(0.0));
    }

    /// Zooms time by `bx` and rows by `by` about (x, y), which stays where it is.
    pub(super) fn zoom(&mut self, (x, y): (f32, f32), bx: f32, by: f32) {
        let g = &mut self.grid;
        let (tick, row) = (g.tick_at(x), g.row_at(y));
        g.px = (g.px * bx).clamp(PX.0, PX.1);
        g.row = (g.row * by).clamp(ROW.0, ROW.1);
        let (x0, y0) = (tick / STEP as f32 - (x - g.r.x) / g.px, row - (y - g.r.y) / g.row);
        self.scroll_to(x0, y0);
    }

    /// The view put over the box from tick and row `a` to `b`.
    pub(super) fn show(&mut self, a: (f32, f32), b: (f32, f32)) {
        let g = &mut self.grid;
        let (steps, rows) = ((b.0 - a.0).abs() / STEP as f32, (b.1 - a.1).abs());
        g.px = (g.r.w / steps.max(0.1)).clamp(PX.0, PX.1);
        g.row = (g.r.h / rows.max(1.0)).clamp(ROW.0, ROW.1);
        let spare = g.r.h / g.row - rows;
        self.scroll_to(a.0.min(b.0) / STEP as f32, a.1.min(b.1) - spare.max(0.0) * 0.5);
    }

    /// The row heights, the rows shown and the view settled before they are drawn in `r`.
    pub fn settle(&mut self, r: Rect, notes: &[Note], project: &Project, sound: &Sound, len: u32) {
        self.grid.r = r;
        if self.grid.row == 0.0 {
            self.grid.row = if r.h < 420.0 { 24.0 } else { 18.0 };
        }
        // The rows hold still under a touch: notes moved then would change which are shown.
        if self.hold.is_none() {
            let mut used = [false; 128];
            notes.iter().for_each(|n| used[usize::from(n.pitch & 127)] = true);
            let (root, scale) = (project.root, project.scale);
            match self.fold {
                1 => self.rows.fill(|k| used[usize::from(k)] || in_scale(k, root, scale)),
                2 => self.rows.fill(|k| used[usize::from(k)] || drum(sound, k).is_some()),
                _ => self.rows.fill(|_| true),
            }
        }
        let ends = notes.iter().map(|n| self.rows.of[usize::from(n.pitch & 127)]);
        let (hi, lo) = ends.fold((u8::MAX, 0), |(a, b), r| (a.min(r), b.max(r)));
        let (hi, lo) = if hi > lo { (self.rows.of[60], self.rows.of[60]) } else { (hi, lo) };
        let (hi, lo) = (f32::from(hi), f32::from(lo) + 1.0);
        if std::mem::take(&mut self.fit) {
            let to = notes.iter().map(|n| n.at + n.len).max().unwrap_or(0).max(len);
            self.show((0.0, hi - 2.0), (to as f32 * 1.02, (lo + 2.0).max(hi + 10.0)));
        }
        if std::mem::take(&mut self.centre) {
            let rows = r.h / self.grid.row;
            // Notes over more rows than show start from their top.
            self.grid.y0 = if lo - hi > rows { hi - 1.0 } else { (hi + lo - rows) * 0.5 };
        }
        self.scroll_to(self.grid.x0, self.grid.y0);
    }

    fn list_scroll(&mut self, y: f32) {
        self.list_y = y.max(0.0);
    }
}

impl Create {
    pub(super) fn roll_notes(&self) -> &[Note] {
        let p = self.project.patterns.get(self.pattern).and_then(|p| p.notes.get(self.channel));
        p.map_or(&[], Vec::as_slice)
    }

    /// The ticks between places notes land on; 1 with the snap off, or while a touch has Alt held.
    pub(super) fn snap_ticks(&self) -> u32 {
        if self.roll.free {
            return 1;
        }
        let bar = (self.project.bar_steps() * STEP).max(1);
        match self.roll.snap {
            0 => {
                // The finest of these at least a finger's edge wide on the screen.
                let wide = |t: u32| t as f32 / STEP as f32 * self.roll.grid.px >= 14.0;
                [STEP / 4, STEP / 2, STEP, PPQ / 2, PPQ].into_iter().find(|&t| wide(t)).unwrap_or(bar)
            }
            BAR_SNAP => bar,
            n => SNAPS[n.min(SNAPS.len() - 1)].1,
        }
    }

    pub(super) fn roll_ctx(&self) -> Ctx {
        Ctx {
            snap: self.snap_ticks(),
            bar: self.project.bar_steps() * STEP,
            len: self.project.patterns.get(self.pattern).map_or(0, |p| p.ticks()),
            root: self.project.root,
            scale: self.project.scale,
            lane: self.roll.lane,
            others: self.others_start(),
        }
    }

    /// Where the notes and steps of the pattern's other channels start, in order.
    fn others_start(&self) -> Vec<u32> {
        let Some(p) = self.project.patterns.get(self.pattern) else { return Vec::new() };
        let mut out = Vec::new();
        for (c, ch) in self.project.channels.iter().enumerate().filter(|&(c, _)| c != self.channel) {
            let steps = p.step_notes(c, ch.step_key(), ch.pitched());
            let notes = p.notes.get(c).into_iter().flatten().copied();
            out.extend(steps.chain(notes).filter(|n| !n.carry && !n.mute).map(|n| n.at));
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Keeps the notes for undo, once a touch; what an open tool did is a step of its own before it.
    pub(super) fn roll_edit(&mut self) {
        if self.roll.open.is_some() {
            self.shut_tool(true);
        }
        if !self.roll.kept {
            self.edit();
            self.roll.kept = true;
        }
    }

    /// The open channel's notes become `notes`, of them `sel` chosen.
    pub(super) fn roll_put(&mut self, (notes, sel): tools::Picked) {
        if let Some(n) = self.notes() {
            *n = notes;
            self.roll.sel = sel;
        }
    }

    /// Keeps what is chosen to the channel's notes; another channel or pattern opened chooses none.
    pub(super) fn roll_clamp(&mut self) {
        let len = self.roll_notes().len();
        let id = self.project.channels.get(self.channel).map_or(0, |c| c.id);
        let on = (self.pattern, id, self.project.patterns.as_ptr() as usize);
        if self.roll.on != on {
            let r = &mut self.roll;
            r.centre |= (r.on.0, r.on.1) != (on.0, on.1);
            if r.on.0 != on.0 {
                r.part = None;
            }
            (r.on, r.hold, r.open, r.tapped) = (on, None, None, None);
            r.sel.clear();
            r.hush = r.hush.or_else(|| Some(crate::clock::now()));
        }
        self.roll.sel.retain(|&i| i < len);
    }

    /// The topmost note under (x, y) and the part of it touched. A chosen note's ends reach a little past it, for
    /// a finger.
    pub(super) fn note_at(&self, (x, y): (f32, f32)) -> Option<(usize, Part)> {
        let g = self.roll.grid;
        let row = g.row_at(y);
        if row < 0.0 || row >= self.roll.rows.keys.len() as f32 {
            return None;
        }
        let key = self.roll.rows.key(row);
        let notes = self.roll_notes();
        let ends = |n: &Note| (g.x_of(n.at as f32), g.x_of((n.at + n.len) as f32).max(g.x_of(n.at as f32) + 3.0));
        let on = notes.iter().enumerate().rev().find(|(_, n)| {
            let (a, b) = ends(n);
            n.pitch == key && x >= a && x < b
        });
        if let Some((i, n)) = on {
            let (a, b) = ends(n);
            let edge = ((b - a) / 3.0).min(12.0);
            let chosen = self.roll.sel.binary_search(&i).is_ok();
            let part = if b - x < edge {
                Part::End
            } else if chosen && x - a < edge {
                Part::Start
            } else {
                Part::Body
            };
            return Some((i, part));
        }
        let past = |i: &usize| {
            let n = notes.get(*i)?;
            let (_, b) = ends(n);
            (n.pitch == key && x >= b && x < b + 14.0).then_some((*i, Part::End))
        };
        self.roll.sel.iter().find_map(past)
    }

    /// The ghost under (x, y): another channel with a note there.
    fn ghost_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        let g = self.roll.grid;
        let (tick, key) = (g.tick_at(x), self.roll.rows.key(g.row_at(y)));
        let on = |n: &Note| n.pitch == key && tick >= n.at as f32 && tick < (n.at + n.len) as f32;
        let pat = self.project.patterns.get(self.pattern).filter(|_| self.roll.ghosts)?;
        pat.notes.iter().enumerate().find(|(c, v)| *c != self.channel && v.iter().any(on)).map(|(c, _)| c)
    }

    /// The keys `key` sounds as a touch stamps them: its chord, on the scale when locked to it.
    pub(super) fn stamped(&self, key: u8) -> Vec<u8> {
        let (root, scale) = (self.project.root, self.project.scale);
        let key = if self.roll.lock { chords::nearest(key, root, scale) } else { key };
        let mut keys = chords::stamp(key, self.roll.chord, self.roll.voicing, root, scale);
        if self.roll.lock {
            keys.iter_mut().for_each(|k| *k = chords::nearest(*k, root, scale));
            keys.dedup();
        }
        keys
    }

    /// How long a new note is.
    fn new_len(&self) -> u32 {
        match (self.roll.last.len, SNAPS[self.roll.snap.min(SNAPS.len() - 1)].1) {
            // A grid's own cell; without one, or one that follows the zoom, a step at least.
            (0, 0 | 1) => self.snap_ticks().max(STEP),
            (0, cell) => cell,
            (len, _) => len,
        }
    }

    /// Puts the chord of `keys` down at `at` and rings it; the places of the notes made. One already just there is
    /// left as it is.
    pub(super) fn put_chord(&mut self, at: u32, keys: &[u8]) -> Vec<usize> {
        let new = Note {
            at,
            len: self.new_len(),
            slide: self.roll.slide,
            carry: self.roll.carry,
            mute: false,
            ..self.roll.last
        };
        self.roll_edit();
        self.ring(keys.to_vec());
        let Some(notes) = self.notes() else { return Vec::new() };
        let from = notes.len();
        for &pitch in keys {
            if !notes.iter().any(|n| (n.at, n.pitch, n.carry) == (at, pitch, new.carry)) {
                notes.push(Note { pitch, ..new });
            }
        }
        (from..notes.len()).collect()
    }

    /// Puts the chord of `keys` down at the marker, set out as chosen and `len` long, and the marker after it.
    fn offer(&mut self, keys: &[u8], len: u32) {
        let mut keys: Vec<i32> = keys.iter().map(|&k| k.into()).collect();
        let at = self.roll.marker;
        let was = std::mem::replace(&mut self.roll.last.len, len);
        self.roll.sel = self.put_chord(at, &chords::voiced(&mut keys, self.roll.voicing));
        self.roll.last.len = was;
        self.roll.marker = at + len;
        self.hush();
    }

    /// Asks for `keys` to sound, once the sound has the notes as they now are.
    pub(super) fn ring(&mut self, keys: Vec<u8>) {
        if self.roll.aloud {
            (self.roll.want, self.roll.hush) = (keys, None);
        }
    }

    /// Lets the keys ring out a moment after the touch.
    fn hush(&mut self) {
        if !self.roll.want.is_empty() {
            self.roll.hush = Some(crate::clock::now() + RING);
        }
    }

    /// The sound made ready for notes to be heard on, once; without any, the roll stays silent.
    fn wake(&mut self, s: &mut State) {
        if self.live.is_none() && self.roll.aloud && !self.roll.deaf {
            let said = s.toast.take();
            self.roll.deaf = !self.start(s);
            s.toast = said;
        }
    }

    /// Each frame: keys start and stop sounding, the view follows the playhead, or a pointer held past its edge.
    pub(super) fn roll_tick(&mut self) {
        self.roll_loop_stays();
        self.roll_replace();
        let now = crate::clock::now();
        if self.roll.hush.is_some_and(|t| now >= t) {
            self.roll.want.clear();
            self.roll.hush = None;
        }
        let ch = self.channel;
        if let Some(live) = &self.live {
            let want = &self.roll.want;
            self.roll.rung.retain(|&(c, k)| {
                let on = c == ch && want.contains(&k);
                if !on {
                    live.audition(c, k, 0.0);
                }
                on
            });
            for &k in want {
                if !self.roll.rung.contains(&(ch, k)) {
                    live.audition(ch, k, f32::from(self.roll.last.vel) / 127.0);
                    self.roll.rung.push((ch, k));
                }
            }
        } else {
            self.roll.want.clear();
        }
        let since = self.roll.ticked.replace(now).map_or(0.0, |t| (now - t).as_secs_f32().min(0.05));
        let (x, y) = self.roll.push();
        if (x, y) != (0.0, 0.0) {
            let g = self.roll.grid;
            self.roll.scroll_to(g.x0 + x * since / g.px, g.y0 + y * since / g.row);
            let at = self.roll.at;
            self.roll_moved(at);
        } else if self.section == PIANO {
            let g = self.roll.grid;
            let head = self.roll_head();
            let on = head.is_none_or(|step| step >= g.x0 && step < g.x0 + g.r.w / g.px);
            // The page turns as the playhead runs off it.
            if let Some(step) = head.filter(|_| !on && self.roll.seen && self.roll.follow && self.roll.hold.is_none()) {
                self.roll.grid.x0 = step;
            }
            self.roll.seen |= on;
        }
    }

    /// Starts writing the asked for sound down, and puts what was heard in as notes. A channel's own sound is
    /// written into a new one, to play its tune with another instrument.
    pub(super) fn roll_heard(&mut self, s: &mut State) {
        if let Some(said) = self.roll.told.take() {
            super::say(s, said);
        }
        if let Some(tick) = self.roll.cue.take() {
            self.roll_play(s, tick);
        }
        if std::mem::take(&mut self.roll.asked) {
            let Some(ch) = self.project.channels.get(self.channel) else { return };
            let sound = match &ch.sound {
                Sound::Sample(path, _) => Some(path.clone()),
                _ => None,
            };
            let (own, channel) = (sound.is_some(), ch.id);
            let Some(path) = sound.or_else(|| self.picked.as_ref().map(|p| p.1.clone())) else {
                return super::say(s, "Pick a stem or a sound in the browser first".into());
            };
            let slot = Listening::default();
            let out = slot.clone();
            let (bpm, bar) = (f64::from(self.project.bpm), self.project.bar_steps() * STEP);
            let (project, pattern) = (self.project.name.clone(), self.pattern);
            let writing = Writing { slot, project, pattern, channel, own };
            let made = std::thread::Builder::new().name("create-notes".into()).spawn(move || {
                let got = super::pianoroll_listen::listen(&path, bpm, bar);
                if let Ok(mut o) = out.lock() {
                    *o = Some(got);
                }
            });
            if made.is_ok() {
                self.roll.listening = Some(writing);
                super::say(s, "Writing the sound down as notes".into());
            }
        }
        let Some(w) = &self.roll.listening else { return };
        let Some(got) = w.slot.lock().ok().and_then(|mut g| g.take()) else { return };
        let Some(w) = self.roll.listening.take() else { return };
        match got {
            Ok(notes) => {
                // Written into what was open as it began, wherever the listener has gone since.
                let ch = self.project.channels.iter().position(|c| c.id == w.channel);
                let there = self.project.name == w.project && w.pattern < self.project.patterns.len();
                let Some(ch) = ch.filter(|_| there) else {
                    return super::say(s, "The channel the notes were for is gone".into());
                };
                let n = notes.len();
                self.roll_records();
                self.drop_hold();
                let here = (self.pattern, self.channel) == (w.pattern, ch);
                self.edit();
                let to = if w.own {
                    let name = format!("{} notes", self.project.channels[ch].name);
                    let sound = Sound::Synth { wave: 1, attack: 4, release: 120, glide: 80 };
                    self.project.add_channel(&name, sound)
                } else {
                    ch
                };
                let name = self.project.channels[to].name.clone();
                if let Some(v) = self.project.patterns[w.pattern].notes.get_mut(to) {
                    let from = v.len();
                    v.extend(notes);
                    let new = from..v.len();
                    if here {
                        self.channel = to;
                        self.roll_clamp();
                        self.roll.sel = new.collect();
                        self.roll.centre = true;
                    }
                }
                super::say(s, format!("{n} notes written down in {name}"));
            }
            Err(e) => super::say(s, e),
        }
    }

    /// The step of the open pattern the playhead is at: in a song, where a clip of it plays.
    pub(super) fn roll_head(&self) -> Option<f32> {
        let at = self.head()?;
        let pat = self.project.patterns.get(self.pattern)?;
        if self.what() != What::Song {
            return Some(at);
        }
        let len = (pat.ticks() / STEP).max(1) as f32;
        let on = |c: &&crate::create::Clip| {
            c.kind == Kind::Pattern(self.pattern) && at >= c.at as f32 && at < (c.at + c.len) as f32
        };
        let c = self.project.clips.iter().find(on)?;
        Some((at - c.at as f32 + c.offset as f32) % len)
    }

    /// Before anything outside the roll is pressed: an open tool is kept, or for undo put back, which is all undo
    /// then does.
    pub(super) fn roll_leave(&mut self, undo: bool) -> bool {
        self.roll.menu = None;
        self.drop_hold();
        let was = self.roll.open.is_some();
        self.shut_tool(!undo);
        undo && was
    }

    /// The touch now down does no more: the notes are about to change under it.
    pub(super) fn drop_hold(&mut self) {
        self.roll.side = false;
        self.key_up(Hand::Screen);
        if self.roll.hold.take().is_some() {
            (self.roll.kept, self.roll.free) = (false, false);
            self.hush();
        }
    }

    /// Before keys played are put into the pattern.
    pub(super) fn roll_records(&mut self) {
        self.shut_tool(true);
    }

    /// Notes were added after the others from elsewhere: a touch that moves some of those carries on beside them.
    pub(super) fn roll_recorded(&mut self) {
        let from = self.roll.taken.len();
        if matches!(self.roll.hold, Some(Hold::Notes { .. } | Hold::Lane { .. })) {
            let new: Vec<Note> = self.roll_notes().iter().skip(from).copied().collect();
            self.roll.taken.extend(new);
        }
    }

    /// Lets go of every key heard, at once: the page is left.
    pub(super) fn roll_silence(&mut self) {
        self.drop_hold();
        self.roll.want.clear();
        for (c, k) in std::mem::take(&mut self.roll.rung) {
            if let Some(live) = &self.live {
                live.audition(c, k, 0.0);
            }
        }
    }

    pub(super) fn roll_press(&mut self, s: &mut State, t: Pr) {
        let at = self.tap;
        let t = match t {
            Pr::Modes(_) => Pr::Menu(Menu::Mode),
            Pr::Other => {
                self.lanes_swap();
                Pr::Menu(Menu::Lane)
            }
            t => t,
        };
        // A second finger elsewhere leaves the first what it holds; a button it presses ends that.
        let slides =
            |t: Pr| matches!(t, Pr::Grid | Pr::Keys | Pr::Ruler | Pr::Overview | Pr::Lane | Pr::Seam | Pr::Knob(_));
        let fingers = s.fingers_on(|t| matches!(t, Target::Create(Cr::Roll(_)))).len();
        if self.roll.hold.is_some() && fingers > 1 && slides(t) {
            return;
        }
        self.drop_hold();
        let r = &mut self.roll;
        (r.at, r.began, r.down, r.by) = (at, at, Some(crate::clock::now()), t);
        (r.mods, r.free, r.kept) = (s.wheel_mods, s.wheel_mods.alt, false);
        // The notes underneath are not touched while a tool has them.
        if self.roll.open.is_some() && matches!(t, Pr::Grid | Pr::Lane) {
            self.shut_tool(true);
        }
        if matches!(t, Pr::Grid | Pr::Keys | Pr::Menu(Menu::Chord) | Pr::Quick(_)) {
            self.wake(s);
        }
        match t {
            Pr::Grid => self.grid_down(at),
            Pr::Keys => {
                let key = self.roll.rows.key(self.roll.grid.row_at(at.1));
                if self.roll.mode == Mode::Select || self.roll.mods.ctrl {
                    let on = |i: &usize| self.roll_notes()[*i].pitch == key;
                    self.roll.sel = (0..self.roll_notes().len()).filter(on).collect();
                }
                let keys = self.stamped(key);
                self.key_down(Hand::Screen, &keys);
                // Its own keyboard is heard whether or not notes put down are.
                (self.roll.want, self.roll.hush) = (keys, None);
                self.roll.hold = Some(Hold::Keys);
            }
            Pr::Ruler => self.roll.hold = Some(Hold::Range { from: self.roll.grid.tick_at(at.0), moved: false }),
            Pr::Mark(i) => self.roll_mark_tap(s, usize::from(i)),
            Pr::Overview => {
                self.roll.hold = Some(Hold::Overview(self.roll_span()));
                self.roll_moved(at);
            }
            Pr::Lane => {
                self.lane_under(at);
                self.roll.before = self.roll_notes().to_vec();
                self.roll.taken.clone_from(&self.roll.before);
                self.roll.hold = Some(Hold::Lane { from: at });
                self.lane_down(at);
            }
            Pr::Seam => self.roll.hold = Some(Hold::Seam),
            Pr::Menu(m) => {
                self.roll.menu = if self.roll.menu == Some(m) { None } else { Some(m) };
                (self.roll.menu_x, self.roll.list_y) = (at.0, 0.0);
                self.bars.more = false;
                if m == Menu::Phrases {
                    (self.roll.phrases, self.roll.forget) = (phrases::list(), false);
                }
                if let Some(o) = self.roll.open.as_ref().filter(|_| m == Menu::Presets) {
                    (self.roll.presets, self.roll.forget) = (tools::presets::kept(o.tool), false);
                }
            }
            Pr::Away => self.roll.menu = None,
            Pr::Knob(k) => {
                self.roll.hold = Some(Hold::Knob(k));
                self.knob_to(k, at.0);
            }
            // Chosen when the finger lifts, so the list can be dragged along.
            _ if self.roll.menu.is_some() => self.roll.hold = Some(Hold::List(self.roll.list_y)),
            t => self.roll_do(t),
        }
    }

    /// Does what a button of the roll asks.
    pub(super) fn roll_do(&mut self, t: Pr) {
        self.drop_hold();
        self.roll.kept = false;
        let shuts = matches!(
            t,
            Pr::Mode(_)
                | Pr::Channel(_)
                | Pr::Snap(_)
                | Pr::Tool(_)
                | Pr::LaneKind(_)
                | Pr::Fit
                | Pr::Listen
                | Pr::SendTo(_)
                | Pr::FindKey
        );
        if shuts {
            self.roll.menu = None;
        }
        // An open tool stays for what does not touch the notes; anything else keeps what it did first.
        let beside = matches!(
            t,
            Pr::Done(_)
                | Pr::Reset
                | Pr::Another
                | Pr::Mode(_)
                | Pr::Snap(_)
                | Pr::Lock
                | Pr::Chord(_)
                | Pr::Voicing(_)
                | Pr::Fold(_)
                | Pr::Ghosts
                | Pr::Names
                | Pr::Backdrop
                | Pr::Follow
                | Pr::Replace
                | Pr::MarkHere
                | Pr::LoopSpan
                | Pr::Copying
                | Pr::Rekey
                | Pr::Preset(_)
                | Pr::KeepKnobs
                | Pr::Aloud
                | Pr::Typing
                | Pr::Step(_)
                | Pr::Fit
                | Pr::Zoom(_)
                | Pr::FromMarker
                | Pr::LaneKind(_)
                | Pr::LaneSize
                | Pr::Line
                | Pr::Together
                | Pr::Second
                | Pr::Stretch
                | Pr::Forget
        );
        if !beside {
            self.shut_tool(true);
        }
        let ctx = self.roll_ctx();
        match t {
            Pr::Mode(m) => self.roll.mode = m,
            Pr::Channel(c) => self.channel = c.min(self.project.channels.len() - 1),
            Pr::Snap(n) => {
                (self.roll.snap, self.roll.last.len) = (usize::from(n).min(SNAPS.len() - 1), 0);
                self.run_tool();
            }
            Pr::Root(n) => {
                self.roll_edit();
                let was = (std::mem::replace(&mut self.project.root, n % 12) % 12, self.project.scale);
                self.roll_rekey(was);
            }
            Pr::Scale(n) => {
                self.roll_edit();
                let to = usize::from(n).min(SCALES.len() - 1);
                let was = (self.project.root % 12, std::mem::replace(&mut self.project.scale, to));
                self.roll_rekey(was);
            }
            Pr::Rekey => self.roll.rekey ^= true,
            Pr::Lock => self.roll.lock ^= true,
            Pr::Chord(n) => self.roll.chord = usize::from(n).min(CHORDS.len() - 1),
            Pr::Voicing(n) => self.roll.voicing = usize::from(n),
            Pr::Offer(n) => {
                let (own, borrowed) = chords::offered(self.project.root, self.project.scale);
                let Some(c) = own.into_iter().chain(borrowed).nth(n.into()) else { return };
                self.offer(&c.keys, self.new_len().max(PPQ));
            }
            Pr::Next(n) => {
                if let Some(keys) = self.roll_next_keys(n.into()) {
                    self.offer(&keys, ctx.bar);
                }
            }
            Pr::WholeTune => self.roll.told = Some(self.whole_tune()),
            Pr::Progression(n) => {
                self.add_notes(ideas::progression(ctx.root, ctx.scale, n.into(), ctx.bar));
            }
            Pr::Catch => {
                let v = self.capture.take(self.project.bpm, ctx.snap);
                self.add_notes(v);
            }
            Pr::Steps => {
                self.roll_edit();
                let from = self.roll_notes().to_vec();
                if self.project.steps_to_notes(self.pattern, self.channel) > 0 {
                    // The new ones, among the old in time order.
                    let mut old = from;
                    let mut fresh = |n: &Note| match old.iter().position(|o| o == n) {
                        Some(k) => {
                            old.swap_remove(k);
                            false
                        }
                        None => true,
                    };
                    let sel = self.roll_notes().iter().enumerate().filter(|(_, n)| fresh(n)).map(|(i, _)| i).collect();
                    self.roll.sel = sel;
                    self.roll.centre = true;
                }
            }
            Pr::Colour(n) => {
                let colour = n % NOTE_COLOURS.len() as u8;
                self.roll.last.colour = colour;
                if self.roll.sel.is_empty() {
                    return;
                }
                self.roll_edit();
                let sel = std::mem::take(&mut self.roll.sel);
                if let Some(notes) = self.notes() {
                    sel.iter().for_each(|&i| notes[i].colour = colour);
                }
                self.roll.sel = sel;
            }
            Pr::SameColour => {
                let of = self.roll.last.colour;
                let on = self.roll_notes().iter().enumerate().filter(|(_, n)| n.colour == of);
                self.roll.sel = on.map(|(i, _)| i).collect();
            }
            Pr::Keep | Pr::KeepMidi => {
                let name = self.project.channels[self.channel].name.clone();
                let notes = self.roll_notes();
                let some: Vec<Note> = self.roll.sel.iter().map(|&i| notes[i]).collect();
                let notes = if some.is_empty() { notes } else { &some };
                let kept = if t == Pr::KeepMidi {
                    phrases::keep_midi(&name, notes, self.project.bpm).map(|p| p.display().to_string())
                } else {
                    phrases::keep(&name, notes)
                };
                self.roll.told = Some(kept.map_or_else(|e| e, |name| format!("Kept as {name}")));
                self.roll.phrases = phrases::list();
            }
            Pr::Forget => self.roll.forget ^= true,
            Pr::Phrase(n) => {
                let Some((name, path)) = self.roll.phrases.get(usize::from(n)).cloned() else { return };
                if self.roll.forget {
                    let gone = std::fs::remove_file(&path);
                    self.roll.told = Some(gone.map_or_else(|e| e.to_string(), |()| format!("{name} is gone")));
                    self.roll.phrases = phrases::list();
                } else if let Some(v) = phrases::read(&path) {
                    self.put_at_marker(v);
                    self.ring_chosen();
                } else {
                    self.roll.told = Some(format!("{name} could not be read"));
                }
            }
            Pr::Listen => self.roll.asked = self.roll.listening.is_none(),
            Pr::Feel(n) => {
                self.roll_edit();
                let sel = std::mem::take(&mut self.roll.sel);
                let Some(notes) = self.notes() else { return };
                if sel.is_empty() {
                    ideas::feel(notes, n.into());
                } else {
                    let mut part: Vec<Note> = sel.iter().map(|&i| notes[i]).collect();
                    ideas::feel(&mut part, n.into());
                    sel.iter().zip(part).for_each(|(&i, n)| notes[i] = n);
                }
                self.roll.sel = sel;
            }
            Pr::Quick(q) => {
                // With nothing chosen, SLIDE and GLIDE set how new notes are made.
                if matches!(q, Quick::Slide | Quick::Carry) && self.roll.sel.is_empty() {
                    let r = &mut self.roll;
                    let (slide, carry) = (q == Quick::Slide && !r.slide, q == Quick::Carry && !r.carry);
                    (r.slide, r.carry) = (slide, carry);
                    return;
                }
                if self.roll_notes().is_empty() {
                    return;
                }
                // What only chooses is nothing to undo, and what it chose of all the notes stays chosen.
                let all = self.roll.sel.is_empty() && !q.chooses();
                if !q.chooses() {
                    self.roll_edit();
                }
                let done = tools::quick(q, self.roll_notes(), &self.roll.sel, &ctx);
                self.roll_put(done);
                if all {
                    self.roll.sel.clear();
                }
                if matches!(q, Quick::Up(_) | Quick::More(More::KeyUp | More::KeyDown)) {
                    self.ring_chosen();
                }
            }
            Pr::Tool(tool) => self.open_tool(tool),
            Pr::Another => {
                let Some(tool) = self.roll.open.as_ref().map(|o| o.tool) else { return };
                let Some(k) = tool.idea_knob() else { return };
                let knob = tool.knobs()[k];
                let v = self.roll.knobs[tool as usize][k];
                self.set_knob(tool, k, if v >= knob.hi { knob.lo } else { v + 1 });
            }
            Pr::Reset => {
                if let Some(o) = &self.roll.open {
                    self.roll.knobs[o.tool as usize] = o.tool.start();
                    self.limit_to_notes();
                    self.idea_to_song();
                    self.props_from_notes();
                    self.run_tool();
                }
            }
            Pr::Done(keep) => self.shut_tool(keep),
            Pr::Fold(n) => (self.roll.fold, self.roll.centre) = (n.into(), true),
            Pr::Ghosts => self.roll.ghosts ^= true,
            Pr::Names => self.roll.names ^= true,
            Pr::Backdrop => {
                self.roll.backdrop ^= true;
                if self.roll.backdrop && self.picked.is_none() {
                    self.roll.told = Some("Pick a sound in the browser: it is drawn behind the notes".into());
                }
            }
            Pr::Follow => self.roll.follow ^= true,
            Pr::Aloud => {
                self.roll.aloud ^= true;
                self.roll.want.clear();
            }
            Pr::Typing => self.roll.typing ^= true,
            Pr::Step(t) => self.step_do(t),
            Pr::Replace => self.midi_ways(|m| m.recording.replace ^= true),
            Pr::LoopSpan => self.roll_loop(),
            Pr::Fit => {
                self.roll.keep_view();
                self.roll.fit = true;
            }
            Pr::Zoom(n) => self.roll_zoom_to(n),
            Pr::FromMarker => self.roll.cue = Some(self.roll.marker),
            Pr::LaneKind(n) => {
                let was = std::mem::replace(&mut self.roll.lane, usize::from(n) % LANES.len());
                // The one the other lane shows changes places with it.
                self.roll.second = self.roll.second.map(|o| if o == self.roll.lane { was } else { o });
                self.roll.lane_size = self.roll.lane_size.max(0.2);
                self.run_tool();
            }
            Pr::Line => (self.roll.line, self.roll.together) = (!self.roll.line, false),
            Pr::Together => (self.roll.together, self.roll.line) = (!self.roll.together, false),
            Pr::Second => self.lanes_two(),
            Pr::Stretch => self.roll.stretch ^= true,
            Pr::LaneSize => {
                self.roll.lane_size = match self.roll.lane_size {
                    s if s < 0.1 => 0.2,
                    s if s < 0.35 => 0.45,
                    _ => 0.0,
                };
            }
            Pr::Copy => self.roll_copy(false),
            Pr::Cut => self.roll_copy(true),
            Pr::Paste => self.roll_paste(),
            Pr::Dup => self.roll_dup(),
            Pr::Delete => self.roll_delete(),
            Pr::All => self.roll.sel = (0..self.roll_notes().len()).collect(),
            Pr::Invert => {
                let sel = std::mem::take(&mut self.roll.sel);
                self.roll.sel = (0..self.roll_notes().len()).filter(|i| sel.binary_search(i).is_err()).collect();
            }
            Pr::SendTo(to) => self.roll_send(to),
            Pr::Copying => self.roll.copying ^= true,
            Pr::FindKey => self.roll_find_key(),
            Pr::Preset(n) => {
                let Some(tool) = self.roll.open.as_ref().map(|o| o.tool) else { return };
                let (n, made) = (usize::from(n), tool.presets().len());
                let mine = n.checked_sub(made).and_then(|k| self.roll.presets.get(k)).cloned();
                match (tool.preset(n), mine) {
                    (None, Some((name, _))) if self.roll.forget => {
                        let gone = tools::presets::forget(tool, &name);
                        self.roll.told = Some(gone.map_or_else(|e| e, |()| format!("{name} is gone")));
                        self.roll.presets = tools::presets::kept(tool);
                    }
                    (Some(k), _) | (None, Some((_, k))) => {
                        self.roll.knobs[tool as usize] = k;
                        self.run_tool();
                        self.roll.menu = None;
                    }
                    (None, None) => {}
                }
            }
            Pr::KeepKnobs => {
                let Some(tool) = self.roll.open.as_ref().map(|o| o.tool) else { return };
                let kept = tools::presets::keep(tool, &self.roll.knobs[tool as usize]);
                self.roll.told = Some(kept.map_or_else(|e| e, |name| format!("Kept as {name}")));
                self.roll.presets = tools::presets::kept(tool);
            }
            Pr::MarkHere => self.roll_mark(),
            Pr::Space(insert) => {
                let (snap, notes) = (ctx.snap.max(1), self.roll_notes());
                let sel = || self.roll.sel.iter().filter_map(|&i| notes.get(i));
                // As long as the chosen notes take, out to the snap on both sides.
                let (from, len) = match sel().map(|n| n.at).min().zip(sel().map(|n| n.at + n.len).max()) {
                    Some((a, b)) => (a / snap * snap, b.div_ceil(snap) * snap - a / snap * snap),
                    None => (self.roll.marker, ctx.bar.max(snap)),
                };
                let done = tools::space(notes, from, len, insert);
                if done != notes {
                    // Put in, every note is still there and the chosen ones stay chosen.
                    let sel = if insert { std::mem::take(&mut self.roll.sel) } else { Vec::new() };
                    self.roll_edit();
                    self.roll_put((done, sel));
                }
            }
            Pr::Grid
            | Pr::Keys
            | Pr::Ruler
            | Pr::Overview
            | Pr::Lane
            | Pr::Seam
            | Pr::Menu(_)
            | Pr::Modes(_)
            | Pr::Other
            | Pr::Away
            | Pr::List
            | Pr::Mark(_)
            | Pr::Knob(_) => {}
        }
        self.roll_clamp();
    }

    /// Adds `new` to the channel, from its first bar, and chooses them.
    fn add_notes(&mut self, new: Vec<Note>) {
        if new.is_empty() {
            return;
        }
        self.roll_edit();
        let Some(notes) = self.notes() else { return };
        let from = notes.len();
        notes.extend(new);
        self.roll.sel = (from..notes.len()).collect();
        self.roll.centre = true;
    }

    /// Rings the first chord of the chosen notes a moment, for moves made by keys.
    fn ring_chosen(&mut self) {
        let sel = || self.roll.sel.iter().filter_map(|&i| self.roll_notes().get(i));
        let first = sel().map(|n| n.at).min();
        let keys = sel().filter(|n| Some(n.at) == first).map(|n| n.pitch).collect();
        self.ring(keys);
        self.hush();
    }

    fn grid_down(&mut self, at: (f32, f32)) {
        let g = self.roll.grid;
        let from = (g.tick_at(at.0), g.row_at(at.1));
        self.roll.before = self.roll_notes().to_vec();
        self.roll.taken.clone_from(&self.roll.before);
        let hit = self.note_at(at);
        let m = self.roll.mods;
        let gathers = self.gathers();
        self.roll.hold = match self.roll.mode {
            Mode::Erase => {
                self.roll.sel.clear();
                self.roll.hold = Some(Hold::Erase);
                return self.sweep(at, at);
            }
            Mode::Mute => {
                let on = hit.is_none_or(|(i, _)| !self.roll.taken[i].mute);
                self.roll.hold = Some(Hold::Mute(on));
                return self.sweep(at, at);
            }
            Mode::Slice => Some(Hold::Slice { from }),
            Mode::Hits => return self.hits_down(at, from),
            Mode::Zoom => Some(Hold::Zoom { from }),
            Mode::Hear => {
                self.roll.hold = Some(Hold::Hear);
                return self.scrub(from.0, from.0);
            }
            Mode::Draw | Mode::Paint | Mode::Select => match hit {
                Some((i, part)) => {
                    let sel = &mut self.roll.sel;
                    let chosen = sel.binary_search(&i);
                    if m.ctrl {
                        // One more chosen, or one less.
                        match chosen {
                            Ok(k) => {
                                sel.remove(k);
                                return;
                            }
                            Err(k) => sel.insert(k, i),
                        }
                    } else if let Err(k) = chosen {
                        // Shift, or a finger with the select tool, gathers notes one by one.
                        if m.shift || gathers {
                            sel.insert(k, i);
                        } else {
                            *sel = vec![i];
                        }
                    }
                    self.roll.joined = chosen.is_err();
                    let n = self.roll.taken[i];
                    self.roll.last = Note { mute: false, ..n };
                    self.ring(vec![n.pitch]);
                    Some(Hold::Notes { i, part, from, new: false, moved: false })
                }
                None if m.ctrl || self.roll.mode == Mode::Select => {
                    if !m.shift {
                        self.roll.sel.clear();
                    }
                    Some(Hold::Lasso { from })
                }
                None => {
                    let snap = self.snap_ticks();
                    let tick = from.0.max(0.0) as u32 / snap * snap;
                    let tick = self.magnet(tick as f32, &[]).unwrap_or(tick);
                    let keys = self.stamped(self.roll.rows.key(from.1));
                    let made = self.put_chord(tick, &keys);
                    self.roll.sel = made;
                    self.roll.taken = self.roll_notes().to_vec();
                    match self.roll.sel.first() {
                        Some(&i) if self.roll.mode == Mode::Draw => {
                            Some(Hold::Notes { i, part: Part::Body, from, new: true, moved: false })
                        }
                        _ => Some(Hold::Paint { at: tick, done: (0, 0) }),
                    }
                }
            },
        };
    }

    pub(super) fn roll_drag(&mut self, t: Pr, x: f32, y: f32) {
        if t == self.roll.by {
            self.roll.free = self.roll.mods.alt;
            self.roll_moved((x, y));
        }
    }

    /// The pointer held is now at `at`, or the view has moved under it.
    fn roll_moved(&mut self, at: (f32, f32)) {
        let was = std::mem::replace(&mut self.roll.at, at);
        let g = self.roll.grid;
        let here = (g.tick_at(at.0), g.row_at(at.1));
        let still = (at.0 - self.roll.began.0).hypot(at.1 - self.roll.began.1) < 6.0;
        match self.roll.hold {
            // Held still a moment on empty rows then dragged: the note just put down gives way to a lasso.
            Some(Hold::Notes { new: true, moved: false, from, .. })
                if !still
                    && !self.roll.mouse
                    && self.roll.down.is_some_and(|t| crate::clock::elapsed(t) >= LONG_PRESS) =>
            {
                self.take_back(from);
                self.lasso(from, here);
            }
            Some(Hold::Notes { i, part, from, new, moved }) => {
                if still && !moved {
                    return;
                }
                if !moved && self.roll.mods.shift && part == Part::Body && !new {
                    self.copy_held(i);
                } else {
                    self.roll.hold = Some(Hold::Notes { i, part, from, new, moved: true });
                }
                self.move_notes(here);
            }
            Some(Hold::Paint { at: first, done }) => self.paint_to(first, done, here),
            Some(Hold::Erase | Hold::Mute(_)) => self.sweep(was, at),
            Some(Hold::Hits(on)) => self.hits_to(on, was, at),
            Some(Hold::Lasso { from }) => self.lasso(from, here),
            Some(Hold::Hear) => self.scrub(g.tick_at(was.0), here.0),
            Some(Hold::Keys) => {
                let keys = self.stamped(self.roll.rows.key(here.1));
                if keys != self.roll.want {
                    // Slid to another key, what is played in is that one now; a step put in stays what it was.
                    if !self.roll.steps.on {
                        self.key_up(Hand::Screen);
                        self.key_down(Hand::Screen, &keys);
                    }
                    (self.roll.want, self.roll.hush) = (keys, None);
                }
            }
            Some(Hold::Range { from, moved }) if moved || !still => {
                self.roll.hold = Some(Hold::Range { from, moved: true });
                let (a, b) = (from.min(here.0), from.max(here.0));
                let on = |n: &Note| (n.at as f32) >= a && (n.at as f32) < b;
                let sel = self.roll_notes().iter().enumerate().filter(|(_, n)| on(n)).map(|(i, _)| i).collect();
                self.roll.sel = sel;
            }
            Some(Hold::Overview(len)) => {
                let o = self.roll.over;
                let step = (at.0 - o.x) / o.w.max(1.0) * len;
                self.roll.go(step - g.r.w / g.px * 0.5, g.y0);
            }
            Some(Hold::Lane { from }) => self.lane_drag(from, was, at),
            Some(Hold::Pan { from }) => {
                self.roll.go(from.0 / STEP as f32 - (at.0 - g.r.x) / g.px, from.1 - (at.1 - g.r.y) / g.row);
            }
            Some(Hold::Seam) => {
                let a = self.roll.area;
                let share = (a.y + a.h - at.1) / a.h.max(1.0);
                self.roll.lane_size = if share < 0.08 { 0.0 } else { share.min(0.6) };
            }
            Some(Hold::List(from)) => self.roll.list_scroll(from - (at.1 - self.roll.began.1)),
            Some(Hold::Knob(k)) => self.knob_to(k, at.0),
            Some(Hold::Slice { .. } | Hold::Zoom { .. } | Hold::Range { .. }) | None => {}
        }
    }

    /// What the touch put down is taken away again, for it to choose with instead.
    fn take_back(&mut self, from: (f32, f32)) {
        self.roll_put((self.roll.before.clone(), Vec::new()));
        self.roll.want.clear();
        self.roll.hold = Some(Hold::Lasso { from });
    }

    /// Copies of the chosen notes take their place under the pointer; the notes stay where they were.
    fn copy_held(&mut self, i: usize) {
        let first = self.roll.taken.len();
        let copies: Vec<Note> = self.roll.sel.iter().map(|&k| self.roll.taken[k]).collect();
        let at = self.roll.sel.binary_search(&i).unwrap_or(0);
        self.roll.taken.extend(copies);
        self.roll.sel = (first..self.roll.taken.len()).collect();
        if let Some(Hold::Notes { from, .. }) = self.roll.hold {
            self.roll.hold = Some(Hold::Notes { i: first + at, part: Part::Body, from, new: false, moved: true });
        }
    }

    /// The chosen notes as they were taken, moved or pulled as far as the pointer has gone.
    fn move_notes(&mut self, here: (f32, f32)) {
        let Some(Hold::Notes { i, part, from, .. }) = self.roll.hold else { return };
        let snap = self.snap_ticks() as f32;
        let by = ((here.0 - from.0) / snap).round() * snap;
        let (root, scale) = (self.project.root, self.project.scale);
        let r = &self.roll;
        let first = r.sel.iter().map(|&k| r.taken[k].at).min().unwrap_or(0);
        // A group keeps its shape: it stops where its first note meets the start, or a note the keyboard's end.
        let by = self.pulled(part, by).max(-(first as f32)) as i64;
        let rows = here.1.floor() as i32 - from.1.floor() as i32;
        let row = |n: &Note| i32::from(r.rows.of[usize::from(n.pitch & 127)]);
        let (top, low) = r.sel.iter().map(|&k| row(&r.taken[k])).fold((127, 0), |(a, b), k| (a.min(k), b.max(k)));
        let rows = rows.clamp(-top, (r.rows.keys.len() as i32 - 1 - low).max(-top));
        let mut notes = r.taken.clone();
        let stretched = part != Part::Body && r.sel.len() > 1 && (r.stretch || r.mods.shift);
        if stretched {
            super::pianoroll_touch::stretch(&mut notes, &r.sel, i, part, by as f32);
        }
        for &k in r.sel.iter().filter(|_| !stretched) {
            let n = &mut notes[k];
            let end = i64::from(n.at + n.len);
            let least = i64::from(n.len.min(snap as u32).max(1));
            match part {
                Part::Body => {
                    n.at = (i64::from(n.at) + by) as u32;
                    if rows != 0 {
                        n.pitch = r.rows.keys[(row(n) + rows) as usize];
                        if r.lock {
                            n.pitch = chords::nearest(n.pitch, root, scale);
                        }
                    }
                }
                Part::End => n.len = (i64::from(n.len) + by).max(least) as u32,
                Part::Start => {
                    n.at = (i64::from(n.at) + by).clamp(0, end - least) as u32;
                    n.len = end as u32 - n.at;
                }
            }
        }
        if notes == self.roll_notes() {
            return;
        }
        self.roll_edit();
        let key = notes[i].pitch;
        self.roll.last = Note { mute: false, ..notes[i] };
        // Moved to another row, what is held is heard there: the chord's notes that start with it.
        if part == Part::Body && self.roll_notes().get(i).is_none_or(|n| n.pitch != key) {
            let at = notes[i].at;
            let keys = self.roll.sel.iter().map(|&k| notes[k]).filter(|n| n.at == at).map(|n| n.pitch).collect();
            self.ring(keys);
        }
        let sel = std::mem::take(&mut self.roll.sel);
        self.roll_put((notes, sel));
    }

    /// Notes laid along to the pointer, one after another as long as the last one, on its row.
    fn paint_to(&mut self, first: u32, (lo, hi): (i32, i32), here: (f32, f32)) {
        let len = self.new_len().max(self.snap_ticks()) as i32;
        let k = ((here.0.max(0.0) - first as f32) / len as f32).floor() as i32;
        let new: Vec<i32> = if k > hi {
            (hi + 1..=k).collect()
        } else if k < lo {
            (k..lo).rev().collect()
        } else {
            return;
        };
        let keys = self.stamped(self.roll.rows.key(here.1));
        for k in new {
            if let Ok(at) = u32::try_from(first as i32 + k * len) {
                let free = self.free_keys(at, len as u32, &keys);
                if free.is_empty() {
                    continue;
                }
                let made = self.put_chord(at, &free);
                self.roll.sel.extend(made);
            }
        }
        self.roll.hold = Some(Hold::Paint { at: first, done: (lo.min(k), hi.max(k)) });
    }

    /// Takes away or mutes the notes the pointer passed from `a` to `b`.
    fn sweep(&mut self, a: (f32, f32), b: (f32, f32)) {
        let far = (b.0 - a.0).hypot(b.1 - a.1);
        let steps = (far / 3.0).ceil().max(1.0) as usize;
        for k in 0..=steps {
            let t = k as f32 / steps as f32;
            let Some((i, _)) = self.note_at((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)) else { continue };
            match self.roll.hold {
                Some(Hold::Mute(on)) if self.roll_notes()[i].mute != on => {
                    self.roll_edit();
                    if let Some(n) = self.notes() {
                        n[i].mute = on;
                    }
                }
                Some(Hold::Erase) => {
                    self.roll_edit();
                    if let Some(n) = self.notes() {
                        n.remove(i);
                    }
                }
                _ => {}
            }
        }
    }

    /// Rings what the pointer is on, going from tick `a` to `b`.
    fn scrub(&mut self, a: f32, b: f32) {
        let (lo, hi) = (a.min(b), a.max(b));
        let on = |n: &&Note| !n.mute && (n.at as f32) <= hi && (n.at + n.len) as f32 > lo;
        let keys: Vec<u8> = self.roll_notes().iter().filter(on).map(|n| n.pitch).collect();
        if keys != self.roll.want {
            self.ring(keys);
        }
    }

    /// The notes the box from `a` to `b` (tick, row) touches are chosen, beside those already chosen with Shift.
    fn lasso(&mut self, a: (f32, f32), b: (f32, f32)) {
        let ((t0, t1), (r0, r1)) = ((a.0.min(b.0), a.0.max(b.0)), (a.1.min(b.1), a.1.max(b.1)));
        let on = |n: &Note| {
            let row = f32::from(self.roll.rows.of[usize::from(n.pitch & 127)]);
            (n.at + n.len) as f32 > t0 && (n.at as f32) < t1 && row + 1.0 > r0 && row < r1
        };
        let keep = |i: usize| self.roll.mods.shift && self.roll.sel.binary_search(&i).is_ok();
        let all = self.roll_notes().iter().enumerate();
        let sel = all.filter(|(i, n)| on(n) || keep(*i)).map(|(i, _)| i).collect();
        self.roll.sel = sel;
    }

    /// Steps the overview shows: the pattern, and as far as the view has been scrolled.
    pub(super) fn roll_span(&self) -> f32 {
        let g = self.roll.grid;
        let len = self.project.patterns.get(self.pattern).map_or(16, |p| p.ticks() / STEP);
        (len as f32).max(g.x0 + g.r.w / g.px)
    }

    pub(super) fn lane_u(&self, y: f32) -> f32 {
        let r = self.roll.lane_r;
        (1.0 - (y - r.y - 6.0) / (r.h - 10.0).max(1.0)).clamp(0.0, 1.0)
    }

    /// A touch in the lane sets the notes that start nearest it; with notes chosen, only of them.
    fn lane_down(&mut self, (x, y): (f32, f32)) {
        if self.roll.lane == COLOUR_LANE {
            return self.colour_to(x, x);
        }
        if self.moves_together() {
            return;
        }
        let g = self.roll.grid;
        let far = |n: &Note| (g.x_of(n.at as f32) - x).abs();
        let mine = |i: usize| self.roll.sel.is_empty() || self.roll.sel.binary_search(&i).is_ok();
        let notes = self.roll_notes().iter().enumerate().filter(|(i, _)| mine(*i));
        let near = notes.map(|(_, n)| (far(n), n.at)).min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, at)) = near.filter(|n| n.0 <= (g.px * 0.6).max(24.0)) else { return };
        let u = self.lane_u(y);
        self.set_levels(|n| (n.at == at).then_some(u));
    }

    fn lane_drag(&mut self, from: (f32, f32), was: (f32, f32), at: (f32, f32)) {
        if self.roll.lane == COLOUR_LANE {
            return self.colour_to(was.0, at.0);
        }
        if self.moves_together() {
            return self.lane_shift(self.lane_u(at.1) - self.lane_u(from.1));
        }
        let straight = self.roll.line || self.roll.mods.shift;
        let a = if straight {
            // The line is drawn afresh from where it began over the notes as they were.
            let (taken, sel) = (self.roll.taken.clone(), std::mem::take(&mut self.roll.sel));
            self.roll_put((taken, sel));
            from
        } else {
            was
        };
        let g = self.roll.grid;
        let (u0, u1) = (self.lane_u(a.1), self.lane_u(at.1));
        let (lo, hi) = (a.0.min(at.0) - 1.0, a.0.max(at.0) + 1.0);
        self.set_levels(|n| {
            let x = g.x_of(n.at as f32);
            let t = if (at.0 - a.0).abs() < 1.0 { 1.0 } else { ((x - a.0) / (at.0 - a.0)).clamp(0.0, 1.0) };
            (x >= lo && x <= hi).then_some(u0 + (u1 - u0) * t)
        });
    }

    /// Sets the open lane's level of each note (of the chosen, when there are any) that `to` gives one for.
    pub(super) fn set_levels(&mut self, to: impl Fn(&Note) -> Option<f32>) {
        let lane = self.roll.lane;
        let sel = std::mem::take(&mut self.roll.sel);
        let mine = |i: usize| sel.is_empty() || sel.binary_search(&i).is_ok();
        let some = self.roll_notes().iter().enumerate().any(|(i, n)| mine(i) && to(n).is_some());
        if some {
            self.roll_edit();
        }
        let mut last = None;
        if let Some(notes) = self.notes().filter(|_| some) {
            for (i, n) in notes.iter_mut().enumerate() {
                if let Some(u) = to(n).filter(|_| mine(i)) {
                    set_level(n, lane, u);
                    last = Some(u);
                }
            }
        }
        if let Some(u) = last {
            set_level(&mut self.roll.last, lane, u);
        }
        self.roll.sel = sel;
    }

    pub(super) fn roll_release(&mut self, t: Pr, at: (f32, f32)) -> bool {
        self.roll.spread = None;
        if t != self.roll.by {
            return true;
        }
        self.key_up(Hand::Screen);
        self.hush();
        let still = (at.0 - self.roll.began.0).hypot(at.1 - self.roll.began.1) < 6.0;
        let g = self.roll.grid;
        let here = (g.tick_at(at.0), g.row_at(at.1));
        let now = crate::clock::now();
        match self.roll.hold.take() {
            // A second tap on a note takes it away; one tap on one of several keeps only it.
            Some(Hold::Notes { i, new: false, moved: false, .. }) => {
                let gathers = self.gathers();
                let twice = !gathers && self.roll.tapped.is_some_and(|(k, t)| k == i && now - t < TWICE);
                if twice {
                    self.roll_delete();
                } else if gathers {
                    // One already among them is left out again.
                    if !self.roll.joined {
                        self.roll.sel.retain(|&k| k != i);
                    }
                } else if !self.roll.mods.ctrl && !self.roll.mods.shift {
                    self.roll.sel = vec![i];
                }
                self.roll.tapped = (!twice).then_some((i, now));
            }
            Some(Hold::Slice { from }) => {
                let (a, b) = self.slice_line(from, here);
                let done = tools::slice(self.roll_notes(), a, b, self.snap_ticks());
                if done.0.len() > self.roll_notes().len() {
                    self.roll_edit();
                    self.roll_put(done);
                }
            }
            Some(Hold::Zoom { from }) => {
                self.roll.keep_view();
                if still { self.roll.zoom(at, 1.6, 1.25) } else { self.roll.show(from, here) }
            }
            Some(Hold::Lasso { .. }) if still => {
                // A tap on nothing chooses nothing; on another channel's note, that channel.
                if !self.roll.mods.shift {
                    self.roll.sel.clear();
                }
                if let Some(c) = self.ghost_at(at) {
                    self.channel = c;
                    self.roll_clamp();
                    self.roll.centre = false;
                }
            }
            Some(Hold::Range { moved: false, from }) => self.ruler_tapped(from),
            Some(Hold::Range { moved: true, from }) => self.ruler_dragged(from, here.0),
            // Heard along where it was dragged; tapped, the pattern plays from there.
            Some(Hold::Hear) if still => self.roll.cue = Some(self.roll_snapped(here.0)),
            Some(Hold::List(_)) if still && t != Pr::List => {
                self.roll_do(t);
                self.hush();
            }
            _ => {}
        }
        (self.roll.kept, self.roll.free) = (false, false);
        true
    }

    /// Held a while: a finger on empty rows starts to choose with the note it put down taken back.
    pub(super) fn roll_held(&mut self) {
        if let Some(Hold::Notes { new: true, moved: false, from, .. }) = self.roll.hold.filter(|_| !self.roll.mouse) {
            self.take_back(from);
        }
    }

    /// The middle button takes hold of the notes at `at`, to move the view by.
    pub(super) fn roll_pan(&mut self, at: (f32, f32)) {
        let g = self.roll.grid;
        self.side_down(at, Hold::Pan { from: (g.tick_at(at.0), g.row_at(at.1)) });
    }

    /// The mouse's other buttons hold `hold` from `at` on.
    fn side_down(&mut self, at: (f32, f32), hold: Hold) {
        if hold != Hold::Erase {
            self.drop_hold();
        }
        let r = &mut self.roll;
        (r.at, r.began, r.by, r.hold, r.side) = (at, at, Pr::Grid, Some(hold), true);
    }

    pub(super) fn roll_side(&mut self, at: (f32, f32)) {
        self.roll_moved(at);
    }

    pub(super) fn roll_side_up(&mut self) {
        if self.roll.side {
            self.drop_hold();
        }
    }

    /// A right click: a note is taken away and, dragged on, every note passed; a level is put back. With the zoom
    /// tool it zooms out.
    pub(super) fn roll_click(&mut self, t: Pr, at: (f32, f32)) {
        self.drop_hold();
        self.shut_tool(true);
        match t {
            Pr::Grid if self.roll.mode == Mode::Zoom => self.roll.zoom(at, 1.0 / 1.6, 1.0 / 1.25),
            Pr::Grid => {
                self.roll.kept = false;
                self.side_down(at, Hold::Erase);
                match self.note_at(at) {
                    Some((i, _)) => {
                        if self.roll.sel.binary_search(&i).is_err() {
                            self.roll.sel = vec![i];
                        }
                        self.roll_delete();
                    }
                    None => self.roll.sel.clear(),
                }
            }
            Pr::Lane => {
                self.lane_under(at);
                self.roll.kept = false;
                let u = level(&Note::new(0, 1, 60, 100), self.roll.lane).0;
                let g = self.roll.grid;
                let near = (g.px * 0.6).max(12.0);
                self.set_levels(|n| ((g.x_of(n.at as f32) - at.0).abs() < near).then_some(u));
            }
            _ => {}
        }
    }

    /// Two fingers on the notes zoom them by the gaps between them, across and up on their own, and move them.
    pub(super) fn roll_pinch(&mut self, a: (f32, f32), b: (f32, f32)) {
        let gap = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        let mid = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
        let g = self.roll.grid;
        let new = Spread { gap, px: g.px, row: g.row, at: (g.tick_at(mid.0), g.row_at(mid.1)) };
        let was = *self.roll.spread.get_or_insert(new);
        // Fingers level or upright zoom one way only: the other gap is too small to tell.
        let by = |from: f32, to: f32| if from < 48.0 { 1.0 } else { to.max(8.0) / from };
        let g = &mut self.roll.grid;
        g.px = (was.px * by(was.gap.0, gap.0)).clamp(PX.0, PX.1);
        g.row = (was.row * by(was.gap.1, gap.1)).clamp(ROW.0, ROW.1);
        let to = (was.at.0 / STEP as f32 - (mid.0 - g.r.x) / g.px, was.at.1 - (mid.1 - g.r.y) / g.row);
        self.roll.go(to.0, to.1);
    }

    /// A second finger lands: what the first began is taken back.
    pub(super) fn roll_pinch_starts(&mut self) {
        if self.roll.hold.take().is_some() && self.roll.kept && self.roll.before != self.roll_notes() {
            self.history.undo(&mut self.project);
            self.roll.sel.clear();
        }
        (self.roll.kept, self.roll.free) = (false, false);
        self.roll.want.clear();
        self.roll.spread = None;
        self.clamp();
    }

    pub(super) fn roll_zoom(&mut self, at: (f32, f32), by: f32) {
        self.roll.zoom(at, by, 1.0);
    }

    /// The wheel scrolls the keys, with Shift the time; with Ctrl it zooms time and with Alt the rows, or
    /// over a note turns the level the lane shows. Over a tool's knob it turns it.
    pub(super) fn roll_wheel(&mut self, x: f32, y: f32, dy: f32, m: Mods) {
        if let Some(k) = self.roll.sliders.iter().position(|r| r.hit(x, y)) {
            return self.knob_by(k, if dy > 0.0 { 1 } else { -1 });
        }
        if self.roll.menu.is_some() {
            return self.roll.list_scroll(self.roll.list_y - dy);
        }
        if !m.ctrl && !m.shift && self.lane_under((x, y)) {
            return self.lane_wheel(x, if dy > 0.0 { 1.0 } else { -1.0 }, m.alt);
        }
        let by = 1.1f32.powf((dy / 44.0).clamp(-3.0, 3.0));
        let g = self.roll.grid;
        match (m.ctrl, m.alt, m.shift) {
            (true, ..) => self.roll.zoom((x, y), by, 1.0),
            (_, true, _) => match self.note_at((x, y)) {
                Some((i, _)) if g.r.hit(x, y) => self.note_wheel(i, if dy > 0.0 { 1.0 } else { -1.0 }),
                _ => self.roll.zoom((x, y), 1.0, by),
            },
            (_, _, true) => self.roll.go(g.x0 - dy / g.px, g.y0),
            _ => self.roll.scroll_to(g.x0, g.y0 - dy / g.row),
        }
    }

    pub(super) fn roll_copy(&mut self, cut: bool) {
        let notes = self.roll_notes();
        let some = self.roll.sel.iter().map(|&i| notes[i]);
        let mut v: Vec<Note> = if self.roll.sel.is_empty() { notes.to_vec() } else { some.collect() };
        let from = v.iter().map(|n| n.at).min().unwrap_or(0);
        v.iter_mut().for_each(|n| n.at -= from);
        self.roll.copied = v;
        if cut {
            if self.roll.sel.is_empty() {
                self.roll_do(Pr::All);
            }
            self.roll_delete();
        }
    }

    /// What was copied is put in at the marker, chosen, and the marker goes past it.
    pub(super) fn roll_paste(&mut self) {
        self.put_at_marker(self.roll.copied.clone());
    }

    /// Puts `v` in at the marker, chosen, and moves the marker past it.
    fn put_at_marker(&mut self, v: Vec<Note>) {
        let len = v.iter().map(|n| n.at + n.len).max().unwrap_or(0);
        let at = self.roll.marker;
        self.add_notes(v.into_iter().map(|n| Note { at: n.at + at, ..n }).collect());
        self.roll.centre = false;
        self.roll.marker = at + len.div_ceil(self.snap_ticks()) * self.snap_ticks();
    }

    /// The chosen notes, or all, put again right after themselves and chosen in their place.
    pub(super) fn roll_dup(&mut self) {
        let notes = self.roll_notes();
        let some = self.roll.sel.iter().map(|&i| notes[i]);
        let part: Vec<Note> = if self.roll.sel.is_empty() { notes.to_vec() } else { some.collect() };
        let from = part.iter().map(|n| n.at).min().unwrap_or(0);
        let to = part.iter().map(|n| n.at + n.len).max().unwrap_or(0);
        let grid = self.snap_ticks();
        let by = (to - from).div_ceil(grid) * grid;
        self.add_notes(part.into_iter().map(|n| Note { at: n.at + by, ..n }).collect());
        self.roll.centre = false;
    }

    pub(super) fn roll_delete(&mut self) {
        let sel = std::mem::take(&mut self.roll.sel);
        if sel.is_empty() {
            return;
        }
        self.roll_edit();
        if let Some(n) = self.notes() {
            let mut i = 0;
            n.retain(|_| {
                i += 1;
                sel.binary_search(&(i - 1)).is_err()
            });
        }
    }

    /// Opens a tool on the chosen notes, or all: done at once with its knobs as last left, then as they turn.
    fn open_tool(&mut self, tool: Tool) {
        let base = self.roll_notes().to_vec();
        if base.is_empty() && (!tool.adds() || tool == Tool::Voices) {
            if tool == Tool::Voices {
                self.roll.told = Some("Put a tune in first: voices go with its notes".into());
            }
            return;
        }
        let (mut around, mut loops) = Default::default();
        if tool.suggests() {
            around = self.roll_around(self.channel);
            loops = self.project.patterns[self.pattern].loops.clone();
        }
        self.roll.open = Some(Open { tool, base, sel: self.roll.sel.clone(), around, loops });
        self.limit_to_notes();
        self.idea_to_song();
        self.props_from_notes();
        self.run_tool();
    }

    /// PROPERTIES starts from the first of the notes: what its knobs show is that note's own.
    fn props_from_notes(&mut self) {
        let ctx = self.roll_ctx();
        let Some(o) = self.roll.open.as_ref().filter(|o| o.tool == Tool::Props) else { return };
        if let Some(k) = tools::props_start(&o.base, &o.sel, &ctx) {
            self.roll.knobs[Tool::Props as usize] = k;
        }
    }

    /// A tool that suggests starts as long as the song is, and where its notes lie.
    fn idea_to_song(&mut self) {
        let Some(o) = self.roll.open.as_ref().filter(|o| o.tool.suggests()) else { return };
        let mut k = self.roll.knobs[o.tool as usize];
        tools::fitted(o.tool, &o.base, &o.sel, self.idea_bars(), &mut k);
        self.roll.knobs[o.tool as usize] = k;
    }

    /// LIMIT starts from the notes' own lowest and highest.
    fn limit_to_notes(&mut self) {
        let Some(o) = self.roll.open.as_ref().filter(|o| o.tool == Tool::Limit) else { return };
        let mine = |i: &usize| o.sel.is_empty() || o.sel.binary_search(i).is_ok();
        let keys = o.base.iter().enumerate().filter(|(i, _)| mine(i)).map(|(_, n)| i32::from(n.pitch));
        let (lo, hi) = keys.fold((127, 0), |(lo, hi), k| (k.min(lo), k.max(hi)));
        self.roll.knobs[Tool::Limit as usize][..2].copy_from_slice(&[lo, hi]);
    }

    fn run_tool(&mut self) {
        let mut ctx = self.roll_ctx();
        let Some(o) = &self.roll.open else { return };
        // The pattern is as long as it was before the tool's own notes: what goes round its end goes round that.
        if let Some(p) = self.project.patterns.get(self.pattern) {
            let others = p.notes.iter().enumerate().filter(|(i, _)| *i != self.channel).flat_map(|(_, v)| v);
            let end = others.chain(&o.base).map(|n| n.at + n.len).max().unwrap_or(0);
            ctx.len = (p.len * STEP).max(end.div_ceil(PPQ * 4) * PPQ * 4);
        }
        let k = &self.roll.knobs[o.tool as usize];
        if !o.tool.suggests() {
            let done = o.tool.run(&o.base, &o.sel, k, &ctx);
            return self.roll_put(done);
        }
        let (done, loops) = (tools::suggested(o.tool, &o.base, &o.sel, k, &ctx, &o.around), o.loops.clone());
        self.roll_put((o.base.clone(), Vec::new()));
        self.roll_rounds(loops);
        self.roll_grow(done);
    }

    /// The channels come round after `loops` steps again.
    fn roll_rounds(&mut self, loops: Vec<u32>) {
        if let Some(pat) = self.project.patterns.get_mut(self.pattern).filter(|p| p.loops.len() == loops.len()) {
            pat.loops = loops;
        }
    }

    /// The open channel's notes become `done`, and the others go round under them where they are longer.
    fn roll_grow(&mut self, done: tools::Picked) {
        let was = self.project.patterns.get(self.pattern).map_or(0, |p| p.ticks() / STEP);
        self.roll_put(done);
        self.go_round(was);
    }

    /// Shuts the open tool: what it did is kept as one step for undo, or the notes are put back.
    pub(super) fn shut_tool(&mut self, keep: bool) {
        let Some(o) = self.roll.open.take() else { return };
        if self.roll.menu == Some(Menu::Presets) {
            self.roll.menu = None;
        }
        let whole = o.sel.is_empty();
        let done = (self.roll_notes().to_vec(), std::mem::take(&mut self.roll.sel));
        self.roll_put((o.base, o.sel));
        if o.tool.suggests() {
            self.roll_rounds(o.loops);
        }
        if keep && done.0 != self.roll_notes() {
            self.edit();
            if o.tool.suggests() {
                self.roll_grow(done);
            } else {
                self.roll_put(done);
            }
            if whole && !o.tool.adds() {
                self.roll.sel.clear();
            }
        }
    }

    fn knob_to(&mut self, k: u8, x: f32) {
        let Some(tool) = self.roll.open.as_ref().map(|o| o.tool) else { return };
        let (Some(knob), Some(r)) = (tool.knobs().get(usize::from(k)), self.roll.sliders.get(usize::from(k))) else {
            return;
        };
        let u = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
        // A list's values each have an even part of the slider.
        let v = match knob.say {
            Say::List(of) => ((u * of.len() as f32) as i32).min(knob.hi),
            _ => knob.lo + (u * (knob.hi - knob.lo) as f32).round() as i32,
        };
        self.set_knob(tool, k.into(), v);
    }

    fn knob_by(&mut self, k: usize, by: i32) {
        let Some(tool) = self.roll.open.as_ref().map(|o| o.tool) else { return };
        if let Some(knob) = tool.knobs().get(k) {
            let v = (self.roll.knobs[tool as usize][k] + by).clamp(knob.lo, knob.hi);
            self.set_knob(tool, k, v);
        }
    }

    fn set_knob(&mut self, tool: Tool, k: usize, v: i32) {
        if std::mem::replace(&mut self.roll.knobs[tool as usize][k], v) != v {
            self.run_tool();
        }
    }

    /// The name of the chord the chosen notes make, or while it plays what sounds under the playhead.
    pub(super) fn roll_chord_name(&self) -> Option<String> {
        let notes = self.roll_notes();
        if self.roll.sel.len() > 1 {
            return chords::named(self.roll.sel.iter().filter_map(|&i| notes.get(i)).map(|n| n.pitch));
        }
        let at = (self.roll_head()? * STEP as f32) as u32;
        chords::named(notes.iter().filter(|n| !n.mute && !n.carry && n.at <= at && at < n.at + n.len).map(|n| n.pitch))
    }

    /// The song's key as written on its button.
    pub(super) fn roll_key_name(&self, out: &mut String) {
        out.clear();
        out.push_str(NAMES[usize::from(self.project.root % 12)]);
        out.push(' ');
        out.push_str(SCALES[self.project.scale.min(SCALES.len() - 1)].0);
    }

    /// The keys of the piano roll; false for those it has no use for.
    pub(super) fn roll_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        let snap = if m.alt { 1 } else { i64::from(self.snap_ticks()) };
        let act = match key {
            Key::Escape if self.roll.menu.is_some() => {
                self.roll.menu = None;
                return true;
            }
            Key::Escape if self.roll.open.is_some() => Pr::Done(false),
            Key::Escape if !self.roll.sel.is_empty() => {
                self.roll.sel.clear();
                return true;
            }
            Key::Enter if self.roll.open.is_some() => Pr::Done(true),
            Key::Delete if m.ctrl => Pr::Space(false),
            // A step put in by hand: the arrows and Backspace go along the steps, and what plays in time does too.
            Key::Right if self.roll.steps.on && m == Mods::default() => Pr::Step(St::Rest),
            Key::Backspace if self.roll.steps.on && self.roll.sel.is_empty() => Pr::Step(St::Back),
            Key::Char('=') if self.roll.steps.on && !m.ctrl && !m.alt => Pr::Step(St::Tie),
            Key::Char(c @ (',' | '.')) if self.roll.steps.on && !m.ctrl && !m.alt => {
                let len = self.roll.steps.len;
                Pr::Step(St::Len(if c == ',' { len.saturating_add(1) } else { len.saturating_sub(1) } as u8))
            }
            Key::Delete | Key::Backspace => Pr::Delete,
            Key::Up | Key::Down if m.alt && !m.ctrl => {
                Pr::Quick(Quick::More(if key == Key::Up { More::KeyUp } else { More::KeyDown }))
            }
            Key::Up | Key::Down if m.shift || m.ctrl => {
                let by = if m.ctrl { 12 } else { 1 };
                Pr::Quick(Quick::Up(if key == Key::Up { by } else { -by }))
            }
            Key::Left | Key::Right => {
                let by = if key == Key::Left { -snap } else { snap };
                if m.shift || m.alt {
                    self.drop_hold();
                    self.shut_tool(true);
                    self.roll.kept = false;
                }
                if m.ctrl && m.shift {
                    self.roll_rotate(by);
                } else if m.shift || m.alt {
                    self.roll_nudge(by);
                } else if m.ctrl {
                    self.roll_to_mark(key == Key::Right);
                } else {
                    self.roll.marker = (i64::from(self.roll.marker) + by).max(0) as u32;
                }
                return true;
            }
            Key::Space if m.shift => {
                self.roll.cue = Some(self.roll.marker);
                return true;
            }
            Key::Home => {
                self.roll.marker = 0;
                let y0 = self.roll.grid.y0;
                self.roll.scroll_to(0.0, y0);
                return true;
            }
            Key::PageUp | Key::PageDown => {
                let by = if key == Key::PageUp { 1.25 } else { 0.8 };
                let g = self.roll.grid.r;
                self.roll.zoom((g.x + g.w * 0.5, g.y + g.h * 0.5), by, 1.0);
                return true;
            }
            Key::Char(c)
                if !m.ctrl && !m.alt && !m.meta && !self.keys.by_name && (self.roll.typing || self.roll.steps.on) =>
            {
                let low = LOW_KEYS.find(c).map(|k| 60 + k as u8);
                let Some(key) = low.or_else(|| HIGH_KEYS.find(c).map(|k| 72 + k as u8)) else { return false };
                self.drop_hold();
                self.shut_tool(true);
                self.roll.kept = false;
                self.wake(s);
                let keys = self.stamped(key);
                if self.key_down(Hand::Typed(c), &keys) {
                    keys.into_iter().for_each(|k| {
                        if !self.roll.want.contains(&k) {
                            self.roll.want.push(k);
                        }
                    });
                    self.roll.hush = None;
                    return true;
                }
                let at = self.roll.marker;
                self.put_chord(at, &keys);
                self.hush();
                self.roll.marker = at + snap as u32;
                return true;
            }
            Key::Char('[' | ']') if !m.ctrl && !m.alt => {
                let by = if key == Key::Char(']') { 1 } else { LANE_ORDER.len() - 1 };
                let at = LANE_ORDER.iter().position(|&l| usize::from(l) == self.roll.lane).unwrap_or(0);
                Pr::LaneKind(LANE_ORDER[(at + by) % LANE_ORDER.len()])
            }
            Key::Char(c) => match typed(c, m) {
                Some(t) => t,
                None => return false,
            },
            _ => return false,
        };
        self.roll_do(act);
        true
    }

    /// A letter let go: the note it held ends.
    pub(super) fn roll_key_up(&mut self, c: char) {
        if LOW_KEYS.find(c).or_else(|| HIGH_KEYS.find(c)).is_none() {
            return;
        }
        let ours = self.roll.steps.on || self.roll.steps.holds(Hand::Typed(c));
        self.key_up(Hand::Typed(c));
        if ours {
            let Roll { want, steps, .. } = &mut *self.roll;
            want.retain(|&k| steps.sounds(k));
        }
    }

    /// Moves the chosen notes, or all, by `by` ticks, as far as the first can go.
    fn roll_nudge(&mut self, by: i64) {
        let all = self.roll.sel.is_empty();
        let sel = std::mem::take(&mut self.roll.sel);
        let mine = |i: usize| all || sel.binary_search(&i).is_ok();
        let first = self.roll_notes().iter().enumerate().filter(|(i, _)| mine(*i)).map(|(_, n)| n.at).min();
        let by = by.max(-i64::from(first.unwrap_or(0)));
        if by != 0 && first.is_some() {
            self.roll_edit();
            if let Some(notes) = self.notes() {
                let part = notes.iter_mut().enumerate().filter(|(i, _)| mine(*i));
                part.for_each(|(_, n)| n.at = (i64::from(n.at) + by) as u32);
            }
        }
        self.roll.sel = sel;
    }

    /// Moves the chosen notes, or all, round the pattern.
    fn roll_rotate(&mut self, by: i64) {
        if self.roll_notes().is_empty() {
            return;
        }
        self.roll_edit();
        // Round the pattern's own steps, or the bars its notes start in when they start past those.
        let last = self.roll_notes().iter().map(|n| n.at + 1).max().unwrap_or(0);
        let bar = (self.project.bar_steps() * STEP).max(1);
        let len = self.project.patterns[self.pattern].len * STEP;
        let len = if last > len { last.next_multiple_of(bar) } else { len };
        let sel = std::mem::take(&mut self.roll.sel);
        if let Some(n) = self.notes() {
            tools::rotate(n, &sel, by, len);
        }
        self.roll.sel = sel;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::SONG;
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;

    pub(in super::super) const PHONE: (f32, f32) = (890.0, 411.0);
    pub(in super::super) const DESK: (f32, f32) = (1600.0, 1000.0);
    pub(in super::super) const UPRIGHT: (f32, f32) = (412.0, 915.0);

    pub(in super::super) fn open((w, h): (f32, f32), notes: &[(u32, u32, u8)]) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.fingered = (w, h) != DESK;
        s.create.section = PIANO;
        let made = notes.iter().map(|&(at, len, key)| Note::new(at * STEP, len * STEP, key, 100)).collect();
        s.create.project.patterns[0].notes[4] = made;
        paint_at(&mut s, w, h);
        paint_at(&mut s, w, h);
        s
    }

    pub(in super::super) fn notes(s: &State) -> Vec<(u32, u32, u8)> {
        s.create.roll_notes().iter().map(|n| (n.at / STEP, n.len / STEP, n.pitch)).collect()
    }

    /// The middle of `key`'s row at `step`.
    pub(in super::super) fn at(s: &State, step: f32, key: u8) -> (f32, f32) {
        let g = s.create.roll.grid;
        (g.x_of(step * STEP as f32), g.y_of(f32::from(s.create.roll.rows.of[usize::from(key)]) + 0.5))
    }

    pub(in super::super) fn swipe(s: &mut State, t: Pr, path: &[(f32, f32)]) {
        s.create_press(Cr::Roll(t), path[0]);
        for p in &path[1..] {
            s.create_drag(Cr::Roll(t), p.0, p.1);
        }
        s.create_release(Cr::Roll(t), *path.last().unwrap());
    }

    pub(in super::super) fn mode(s: &mut State, m: Mode) {
        s.create.roll.mode = m;
    }

    pub(in super::super) fn ctrl() -> Mods {
        Mods { ctrl: true, ..Mods::default() }
    }

    pub(in super::super) fn shift() -> Mods {
        Mods { shift: true, ..Mods::default() }
    }

    pub(in super::super) fn alt() -> Mods {
        Mods { alt: true, ..Mods::default() }
    }

    pub(in super::super) fn undo(s: &mut State) {
        s.create_key(Key::Char('z'), ctrl());
    }

    #[test]
    fn a_tap_draws_a_drag_moves_and_the_ends_pull() {
        let mut s = open(DESK, &[]);
        let a = at(&s, 4.5, 60);
        swipe(&mut s, Pr::Grid, &[a]);
        assert_eq!(notes(&s), [(4, 1, 60)]);
        let (a, b) = (at(&s, 4.5, 60), at(&s, 6.5, 63));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(6, 1, 63)]);
        let (a, b) = (at(&s, 6.95, 63), at(&s, 9.95, 63));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(6, 4, 63)], "by its end");
        let (a, b) = (at(&s, 6.05, 63), at(&s, 5.05, 63));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(5, 5, 63)], "by its start, now it is chosen");
        let a = at(&s, 12.5, 60);
        swipe(&mut s, Pr::Grid, &[a]);
        assert_eq!(notes(&s)[1], (12, 5, 60), "a new note is as long as the last one touched");
        for want in [vec![(5, 5, 63)], vec![(6, 4, 63)], vec![(6, 1, 63)], vec![(4, 1, 60)], vec![]] {
            undo(&mut s);
            assert_eq!(notes(&s), want, "each touch is one step of undo");
        }
    }

    #[test]
    fn a_second_tap_or_a_right_click_takes_a_note_away() {
        let mut s = open(DESK, &[(4, 2, 60), (8, 2, 62)]);
        let a = at(&s, 5.0, 60);
        swipe(&mut s, Pr::Grid, &[a]);
        assert_eq!(notes(&s).len(), 2, "one tap only chooses it");
        swipe(&mut s, Pr::Grid, &[a]);
        assert_eq!(notes(&s), [(8, 2, 62)]);
        let b = at(&s, 9.0, 62);
        s.context(b.0, b.1);
        assert!(notes(&s).is_empty());
    }

    #[test]
    fn a_right_drag_erases_every_note_it_passes_as_one_step_and_the_middle_button_moves_the_view() {
        let mut s = open(DESK, &[(0, 1, 60), (4, 1, 60), (8, 1, 60), (12, 1, 64)]);
        let (a, b) = (at(&s, 0.5, 60), at(&s, 9.0, 60));
        s.context(a.0, a.1);
        assert_eq!(notes(&s).len(), 3);
        s.pointer_move(u64::MAX, b.0, b.1);
        assert_eq!(notes(&s), [(12, 1, 64)]);
        s.pointer_move(u64::MAX, f32::NEG_INFINITY, f32::NEG_INFINITY);
        s.create_side_up();
        let c = at(&s, 12.5, 64);
        s.pointer_move(u64::MAX, c.0, c.1);
        assert_eq!(notes(&s), [(12, 1, 64)], "let go, it only passes over");
        undo(&mut s);
        assert_eq!(notes(&s).len(), 4, "one step");
        let g = s.create.roll.grid;
        s.create_pan(c.0, c.1);
        s.pointer_move(u64::MAX, c.0 - g.px * 4.0, c.1 + g.row * 2.0);
        let now = s.create.roll.grid;
        assert!((now.x0 - g.x0 - 4.0).abs() < 0.01 && (now.y0 - g.y0 + 2.0).abs() < 0.01, "{g:?} {now:?}");
        s.create_side_up();
        // The window left, or another view opened, ends it as letting go does.
        let d = at(&s, 0.5, 60);
        for leave in [State::release_all as fn(&mut State), |s| s.create.section = SONG] {
            let c = at(&s, 14.0, 70);
            s.context(c.0, c.1);
            leave(&mut s);
            s.pointer_move(u64::MAX, c.0, c.1 + 1.0);
            s.create.section = PIANO;
            s.pointer_move(u64::MAX, d.0, d.1);
            assert_eq!(notes(&s).len(), 4);
        }
        mode(&mut s, Mode::Zoom);
        s.context(c.0, c.1);
        assert!(s.create.roll.grid.px < g.px && notes(&s).len() == 4);
    }

    #[test]
    fn painting_lays_notes_and_erasing_and_muting_sweep_them() {
        let mut s = open(DESK, &[]);
        mode(&mut s, Mode::Paint);
        let (a, b) = (at(&s, 2.5, 60), at(&s, 6.5, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(2, 1, 60), (3, 1, 60), (4, 1, 60), (5, 1, 60), (6, 1, 60)]);
        mode(&mut s, Mode::Mute);
        let (a, b) = (at(&s, 2.5, 60), at(&s, 3.5, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        let muted: Vec<bool> = s.create.roll_notes().iter().map(|n| n.mute).collect();
        assert_eq!(muted, [true, true, false, false, false]);
        mode(&mut s, Mode::Erase);
        let (a, b) = (at(&s, 3.5, 60), at(&s, 5.5, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(2, 1, 60), (6, 1, 60)], "a fast sweep misses none between");
        undo(&mut s);
        assert_eq!(notes(&s).len(), 5, "and is one step of undo");
    }

    #[test]
    fn a_slice_cuts_every_note_it_crosses() {
        let mut s = open(DESK, &[(0, 8, 60), (0, 8, 64), (0, 8, 72)]);
        mode(&mut s, Mode::Slice);
        let (a, b) = (at(&s, 4.0, 66), at(&s, 4.0, 58));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(0, 4, 60), (4, 4, 60), (0, 4, 64), (4, 4, 64), (0, 8, 72)]);
        let a = at(&s, 6.0, 72);
        swipe(&mut s, Pr::Grid, &[a]);
        assert_eq!(notes(&s)[4..], [(0, 6, 72), (6, 2, 72)], "a tap cuts the one under it");
    }

    #[test]
    fn a_lasso_chooses_notes_that_then_move_duplicate_and_delete_together() {
        let mut s = open(DESK, &[(0, 1, 60), (2, 1, 61), (4, 1, 62), (6, 1, 63)]);
        mode(&mut s, Mode::Select);
        let (a, b) = (at(&s, 0.1, 64), at(&s, 4.5, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(s.create.roll.sel, [0, 1, 2], "the box takes the notes it touches");
        let (a, b) = (at(&s, 2.5, 61), at(&s, 3.5, 63));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(1, 1, 62), (3, 1, 63), (5, 1, 64), (6, 1, 63)]);
        s.create_key(Key::Char('d'), ctrl());
        assert_eq!((notes(&s).len(), s.create.roll.sel.clone()), (7, vec![4, 5, 6]), "the copies are chosen");
        assert_eq!(notes(&s)[4], (6, 1, 62), "right after the notes copied");
        s.create_key(Key::Delete, Mods::default());
        assert_eq!(notes(&s).len(), 4, "the copies go together");
        s.create_key(Key::Char('a'), ctrl());
        s.create_key(Key::Up, ctrl());
        assert_eq!(notes(&s)[0], (1, 1, 74), "an octave up");
        s.create_key(Key::Left, shift());
        s.create_key(Key::Left, shift());
        assert_eq!(notes(&s)[1], (2, 1, 75), "no further left than the first can go");
    }

    #[test]
    fn a_long_press_on_empty_rows_draws_a_lasso_instead_of_a_note() {
        let mut s = open(PHONE, &[(4, 1, 60)]);
        let (a, b) = (at(&s, 0.5, 60), at(&s, 6.5, 60));
        let grid = Cr::Roll(Pr::Grid);
        s.create_press(grid, a);
        crate::clock::pass(LONG_PRESS);
        s.create_drag(grid, b.0, b.1);
        s.create_release(grid, b);
        assert_eq!(notes(&s), [(4, 1, 60)], "no note left behind");
        assert_eq!(s.create.roll.sel, [0], "the note in the box is chosen");
        s.create_press(grid, a);
        s.create_hold(grid, a);
        assert!(matches!(s.create.roll.hold, Some(Hold::Lasso { .. })), "held still, the box begins at once");
        s.create_release(grid, a);
        assert_eq!(notes(&s).len(), 1);
    }

    #[test]
    fn chords_are_stamped_and_the_lock_keeps_the_scale() {
        let mut s = open(DESK, &[]);
        s.create.roll.chord = 5;
        let a = at(&s, 4.5, 60);
        swipe(&mut s, Pr::Grid, &[a]);
        assert_eq!(notes(&s), [(4, 1, 60), (4, 1, 63), (4, 1, 67)], "a minor chord");
        assert_eq!(s.create.roll_chord_name().as_deref(), Some("Cm"));
        undo(&mut s);
        // C minor, the project's own: C#4 lands on C.
        (s.create.roll.chord, s.create.roll.lock) = (0, true);
        let (a, b) = (at(&s, 4.5, 61), at(&s, 4.5, 66));
        swipe(&mut s, Pr::Grid, &[a]);
        assert_eq!(notes(&s), [(4, 1, 60)]);
        let c = at(&s, 4.5, 60);
        swipe(&mut s, Pr::Grid, &[c, b]);
        assert_eq!(notes(&s), [(4, 1, 65)], "and moved to F# it stays on F");
    }

    #[test]
    fn folded_rows_move_notes_along_the_scale() {
        let mut s = open(DESK, &[(0, 1, 60)]);
        s.create.roll_do(Pr::Fold(1));
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create.roll.rows.keys.iter().all(|&k| in_scale(k, 0, 2)));
        let a = at(&s, 0.5, 60);
        let up = (a.0, a.1 - 2.0 * s.create.roll.grid.row);
        swipe(&mut s, Pr::Grid, &[a, up]);
        assert_eq!(notes(&s), [(0, 1, 63)], "two rows are two steps of C minor");
        s.create.roll_do(Pr::Fold(2));
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.create.roll.rows.keys, [63]);
        s.create.project.channels[4].sound = Sound::Drum(0);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.create.roll.rows.keys, [63, 50, 46, 45, 42, 39, 38, 37, 36], "a kit shows its drums");
        assert_eq!(drum(&Sound::Drum(0), 38), Some("Snare"));
        // Pads have the names they were given, on the keys they were put on.
        let mut pads = crate::create::pads::Kit::drums();
        (pads.pads[2].name, pads.pads[2].key) = ("Crack".into(), Some(60));
        let pads = Sound::Kit(pads);
        assert_eq!((drum(&pads, 60), drum(&pads, 38), drum(&pads, 39)), (Some("Crack"), None, Some("Clap")));
    }

    #[test]
    fn the_lane_sets_levels_and_draws_lines() {
        let mut s = open(PHONE, &[(0, 1, 60), (4, 1, 62), (8, 1, 64)]);
        let v = s.create.roll.lane_r;
        assert!(v.h >= 48.0, "tall enough for a finger");
        let x = |s: &State, step: f32| at(s, step, 60).0;
        let (a, b) = ((x(&s, 0.0), v.y), (x(&s, 8.0), v.y + v.h));
        swipe(&mut s, Pr::Lane, &[a, b]);
        let vel: Vec<u8> = s.create.roll_notes().iter().map(|n| n.vel).collect();
        assert_eq!((vel[0], vel[2]), (127, 1));
        assert!((55..75).contains(&vel[1]), "the one between is on the line: {vel:?}");
        s.create_key(Key::Char(']'), Mods::default());
        assert_eq!(LANES[s.create.roll.lane], "Pan");
        s.create.roll.sel = vec![1];
        swipe(&mut s, Pr::Lane, &[a, (b.0, v.y)]);
        let pan: Vec<i8> = s.create.roll_notes().iter().map(|n| n.pan).collect();
        assert_eq!(pan, [0, 63, 0], "with a note chosen, only that one");
        let mid = (x(&s, 4.0), v.y + 20.0);
        s.context(mid.0, mid.1);
        assert_eq!(s.create.roll_notes()[1].pan, 0, "a right click puts it back");
    }

    #[test]
    fn a_tool_is_heard_as_its_knobs_turn_and_kept_or_put_back_as_one() {
        for size in [PHONE, DESK, UPRIGHT] {
            let mut s = open(size, &[(0, 4, 60), (0, 4, 64), (0, 4, 67)]);
            s.create_key(Key::Char('a'), alt());
            assert_eq!(notes(&s), [(0, 0, 60), (1, 0, 64), (2, 0, 67), (3, 0, 60)], "short of a step by the gate");
            paint_at(&mut s, size.0, size.1);
            for k in 0..Tool::Arp.knobs().len() {
                let r = s.rect_of(Target::Create(Cr::Roll(Pr::Knob(k as u8)))).expect("each knob is drawn");
                assert!(r.y + r.h <= size.1 + 0.5 && r.x + r.w <= size.0 + 0.5, "{size:?} knob {k}: {r:?}");
            }
            let r = s.create.roll.sliders[1];
            swipe(&mut s, Pr::Knob(1), &[(r.x + r.w * 0.2, r.y + 20.0)]);
            assert_eq!(notes(&s)[0].2, 67, "Down");
            s.create_key(Key::Escape, Mods::default());
            assert_eq!(notes(&s), [(0, 4, 60), (0, 4, 64), (0, 4, 67)], "put back");
            s.create_key(Key::Char('a'), alt());
            assert_eq!(notes(&s)[0].2, 67, "its knobs are as they were left");
            s.create_key(Key::Enter, Mods::default());
            assert_eq!(notes(&s).len(), 4);
            undo(&mut s);
            assert_eq!(notes(&s).len(), 3, "one step of undo");
            s.create_key(Key::Char('a'), alt());
            undo(&mut s);
            assert!(s.create.roll.open.is_none() && notes(&s).len() == 3, "undo on an open tool only shuts it");
        }
    }

    #[test]
    fn a_notes_properties_are_read_and_set_as_numbers_on_every_screen() {
        for size in [PHONE, DESK, UPRIGHT] {
            let mut s = open(size, &[(4, 2, 60), (6, 2, 64), (20, 1, 72)]);
            s.create.roll.sel = vec![0, 1];
            s.create_key(Key::Char('p'), alt());
            assert_eq!(s.create.roll.knobs[Tool::Props as usize][..7], [1, 5, 0, 2, 0, 60, 100], "the first one's");
            assert_eq!(notes(&s), [(20, 1, 72), (4, 2, 60), (6, 2, 64)], "opened, it changes nothing");
            paint_at(&mut s, size.0, size.1);
            let g = s.create.roll.grid.r;
            assert!(g.w >= 240.0 && g.h >= 48.0, "{size:?}: the notes are still seen: {g:?}");
            for k in 0..Tool::Props.knobs().len() {
                let r = s.rect_of(Target::Create(Cr::Roll(Pr::Knob(k as u8)))).expect("each knob is drawn");
                let inside = r.y + r.h <= size.1 + 0.5 && r.x + r.w <= size.0 + 0.5;
                assert!(inside && r.h >= 47.5 && r.w >= 120.0, "{size:?} knob {k}: {r:?}");
            }
            let r = s.create.roll.sliders[6];
            swipe(&mut s, Pr::Knob(6), &[(r.x + r.w, r.y + 20.0)]);
            let r = s.create.roll.sliders[5];
            s.create.roll_wheel(r.x + 5.0, r.y + 5.0, 1.0, Mods::default());
            s.create_key(Key::Enter, Mods::default());
            let got: Vec<_> = s.create.roll_notes().iter().map(|n| (n.pitch, n.vel)).collect();
            assert_eq!(got, [(72, 100), (61, 127), (65, 127)], "the chosen ones, a key up and at full strength");
            undo(&mut s);
            assert_eq!(notes(&s), [(4, 2, 60), (6, 2, 64), (20, 1, 72)], "one step of undo");
            s.create.roll.sel = vec![2];
            s.create_key(Key::Char('p'), alt());
            assert_eq!(s.create.roll.knobs[Tool::Props as usize][..6], [2, 5, 0, 1, 0, 72], "another note's");
            let r = s.create.roll.sliders[0];
            swipe(&mut s, Pr::Knob(0), &[(r.x, r.y + 20.0)]);
            assert_eq!(notes(&s)[2], (4, 1, 72), "to the first bar");
            swipe(&mut s, Pr::Reset, &[(0.0, 0.0)]);
            assert_eq!(notes(&s)[2], (20, 1, 72), "its own again");
        }
    }

    #[test]
    fn more_is_done_at_once_from_the_lists_and_the_keys() {
        let mut s = open(DESK, &[(0, 4, 60), (0, 4, 64), (0, 4, 67), (8, 4, 62)]);
        (s.create.project.root, s.create.project.scale) = (0, 1);
        swipe(&mut s, Pr::Menu(Menu::Notes), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        for t in [Pr::Tool(Tool::Props), Pr::Quick(Quick::More(More::Tops)), Pr::Quick(Quick::More(More::EveryOther))] {
            assert!(s.rect_of(Target::Create(Cr::Roll(t))).is_some(), "{t:?} is in the list");
        }
        swipe(&mut s, Pr::Quick(Quick::More(More::Tops)), &[(300.0, 300.0)]);
        assert_eq!(s.create.roll.sel, [2, 3], "chosen of all the notes, and still chosen");
        s.create_key(Key::Up, alt());
        assert_eq!(notes(&s), [(0, 4, 60), (0, 4, 64), (0, 4, 69), (8, 4, 64)], "a step up the key");
        undo(&mut s);
        assert_eq!(notes(&s)[2..], [(0, 4, 67), (8, 4, 62)]);
        s.create.roll.sel.clear();
        swipe(&mut s, Pr::Menu(Menu::Tools), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        for m in tools::MORE {
            assert!(
                s.rect_of(Target::Create(Cr::Roll(Pr::Quick(Quick::More(m.1))))).is_some(),
                "{} is in the list",
                m.0
            );
        }
        swipe(&mut s, Pr::Quick(Quick::More(More::InvertUp)), &[(300.0, 300.0)]);
        assert_eq!(notes(&s), [(0, 4, 72), (0, 4, 64), (0, 4, 67), (8, 4, 62)]);
        assert!(s.create.roll.sel.is_empty(), "done to all, none is left chosen");
        assert_eq!(keys_of(Pr::Quick(Quick::More(More::KeyDown))).as_deref(), Some("Alt+Down"));
        s.create_key(Key::Char('d'), alt());
        s.create_key(Key::Enter, Mods::default());
        assert_eq!(notes(&s).len(), 16, "each note and its three echoes");
        s.create.roll.sel = vec![0];
        s.create_key(Key::Char('h'), alt());
        assert_eq!(s.create.roll.open.as_ref().map(|o| o.tool), Some(Tool::Euclid));
        assert_eq!(notes(&s).len(), 15 + 5, "five hits in place of the note");
    }

    #[test]
    fn a_tools_knobs_are_set_from_ready_made_settings_and_the_users_own() {
        let here = std::env::temp_dir().join(format!("dj-roll-presets-{}", std::process::id()));
        crate::store::keep_in(Some(here.clone()));
        let presets = |s: &mut State, size: (f32, f32)| {
            paint_at(s, size.0, size.1);
            let b = s.rect_of(Target::Create(Cr::Roll(Pr::Menu(Menu::Presets)))).expect("the panel has its presets");
            assert!(b.h >= 47.5 && b.y + b.h <= size.1 + 0.5 && b.x + b.w <= size.0 + 0.5, "{size:?}: {b:?}");
            swipe(s, Pr::Menu(Menu::Presets), &[(b.x + 5.0, b.y + 5.0)]);
            paint_at(s, size.0, size.1);
            let list = s.rect_of(Target::Create(Cr::Roll(Pr::List))).expect("the list is open");
            assert!(list.y + list.h <= size.1 + 0.5, "{size:?}: {list:?}");
        };
        for size in [PHONE, DESK, UPRIGHT] {
            let mut s = open(size, &[(0, 4, 60), (0, 4, 64), (0, 4, 67)]);
            s.create_key(Key::Char('h'), alt());
            assert_eq!(notes(&s).len(), 15, "five hits of the chord as it opens");
            presets(&mut s, size);
            swipe(&mut s, Pr::Preset(0), &[(300.0, 300.0)]);
            assert_eq!(notes(&s).len(), 18, "three in eight, twice round");
            assert!(s.create.roll.menu.is_none() && s.create.roll.open.is_some(), "the list shuts, the tool stays");
            for k in 0..Tool::Euclid.knobs().len() {
                let r = s.rect_of(Target::Create(Cr::Roll(Pr::Knob(k as u8)))).expect("each knob is drawn");
                assert!(r.y + r.h <= size.1 + 0.5 && r.x + r.w <= size.0 + 0.5, "{size:?} knob {k}: {r:?}");
            }
        }
        let mut s = open(DESK, &[(0, 4, 60), (0, 4, 64), (0, 4, 67)]);
        s.create_key(Key::Char('h'), alt());
        s.create.roll.knobs[Tool::Euclid as usize][0] = 2;
        presets(&mut s, DESK);
        swipe(&mut s, Pr::KeepKnobs, &[(300.0, 300.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.toast.as_ref().map(|t| t.0.as_str()), Some("Kept as My even hits 1"));
        let mine = Pr::Preset(Tool::Euclid.presets().len() as u8);
        assert!(s.rect_of(Target::Create(Cr::Roll(mine))).is_some(), "it is in the list at once");
        swipe(&mut s, Pr::Preset(1), &[(300.0, 300.0)]);
        assert_eq!(notes(&s).len(), 30, "five in eight, twice round");
        presets(&mut s, DESK);
        swipe(&mut s, mine, &[(300.0, 300.0)]);
        assert_eq!((s.create.roll.knobs[Tool::Euclid as usize][0], notes(&s).len()), (2, 6), "the user's own two hits");
        presets(&mut s, DESK);
        swipe(&mut s, Pr::Forget, &[(300.0, 300.0)]);
        swipe(&mut s, mine, &[(300.0, 300.0)]);
        assert!(s.create.roll.presets.is_empty() && s.create.roll.menu.is_some() && notes(&s).len() == 6);
        s.create_key(Key::Escape, Mods::default());
        s.create_key(Key::Escape, Mods::default());
        assert!(s.create.roll.open.is_none() && s.create.roll.menu.is_none() && notes(&s).len() == 3);
        s.create_key(Key::Char('p'), alt());
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(
            s.rect_of(Target::Create(Cr::Roll(Pr::Menu(Menu::Presets)))).is_none(),
            "a note's own numbers have none"
        );
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(here);
    }

    #[test]
    fn every_tools_panel_fits_every_screen_with_room_left_for_the_notes() {
        for size in [PHONE, DESK, UPRIGHT] {
            for tool in Tool::ALL {
                let mut s = open(size, &[(0, 4, 60), (0, 4, 64), (0, 4, 67), (8, 2, 72)]);
                s.create.roll_do(Pr::Tool(tool));
                assert_eq!(s.create.roll.open.as_ref().map(|o| o.tool), Some(tool), "{tool:?} opens on notes");
                paint_at(&mut s, size.0, size.1);
                let g = s.create.roll.grid.r;
                assert!(g.w >= 240.0 && g.h >= 48.0, "{size:?} {tool:?}: the notes are still seen: {g:?}");
                let inside = |r: Rect| r.y + r.h <= size.1 + 0.5 && r.x + r.w <= size.0 + 0.5 && r.x >= -0.5;
                for k in 0..tool.knobs().len() {
                    let r = s.rect_of(Target::Create(Cr::Roll(Pr::Knob(k as u8)))).expect("each knob is drawn");
                    // A knob with a dice beside it gives the dice its square.
                    assert!(inside(r) && r.h >= 47.5 && r.w >= 80.0, "{size:?} {tool:?} knob {k}: {r:?}");
                }
                let presets = s.rect_of(Target::Create(Cr::Roll(Pr::Menu(Menu::Presets))));
                assert_eq!(presets.is_some(), tool.keeps(), "{tool:?}: a tool that keeps settings has the button");
                assert!(presets.is_none_or(|r| inside(r) && r.h >= 47.5), "{size:?} {tool:?}: {presets:?}");
                let keep = s.rect_of(Target::Create(Cr::Roll(Pr::Done(true)))).expect("Keep is there");
                assert!(inside(keep) && keep.h >= 47.5, "{size:?} {tool:?}: {keep:?}");
            }
        }
    }

    #[test]
    fn every_list_opens_on_every_screen_and_its_buttons_are_big_enough() {
        for (w, h) in [PHONE, DESK, UPRIGHT, (1200.0, 700.0)] {
            let menus = [
                Menu::Mode,
                Menu::Notes,
                Menu::Channel,
                Menu::Snap,
                Menu::Key,
                Menu::Chord,
                Menu::Tools,
                Menu::Ideas,
                Menu::Phrases,
                Menu::View,
                Menu::Lane,
            ];
            for m in menus {
                let mut s = open((w, h), &[(0, 1, 60)]);
                swipe(&mut s, Pr::Menu(m), &[(0.0, 0.0)]);
                paint_at(&mut s, w, h);
                let list = s.rect_of(Target::Create(Cr::Roll(Pr::List))).expect("the list is open");
                assert!(list.y + list.h <= h + 0.5, "{m:?} at {w}");
                let from = s.hits.iter().position(|t| t.target == Target::Create(Cr::Roll(Pr::List))).unwrap();
                let items = &s.hits[from + 1..];
                let items = items.iter().filter(|t| matches!(t.target, Target::Create(Cr::Roll(_))));
                let mut n = 0;
                for b in items {
                    n += 1;
                    assert!(b.rect.w >= 47.5 && b.rect.h >= 47.5, "{m:?} at {w}: {b:?}");
                }
                assert!(n > 0, "{m:?} at {w} has buttons in view");
            }
        }
    }

    #[test]
    fn the_lists_choose_and_scroll() {
        let mut s = open(PHONE, &[]);
        swipe(&mut s, Pr::Menu(Menu::Chord), &[(0.0, 0.0)]);
        paint_at(&mut s, PHONE.0, PHONE.1);
        swipe(&mut s, Pr::Offer(0), &[(300.0, 300.0), (300.0, 200.0)]);
        assert!(notes(&s).is_empty() && s.create.roll.list_y > 0.0, "a drag scrolls the list and presses nothing");
        swipe(&mut s, Pr::Offer(0), &[(300.0, 300.0)]);
        swipe(&mut s, Pr::Offer(3), &[(300.0, 300.0)]);
        assert_eq!(notes(&s)[..4], [(0, 4, 48), (0, 4, 51), (0, 4, 55), (4, 4, 53)], "one after another");
        swipe(&mut s, Pr::Progression(0), &[(300.0, 300.0)]);
        assert_eq!(notes(&s).len(), 22);
        s.create.capture.hear(Instant::now(), 70, 99);
        swipe(&mut s, Pr::Catch, &[(300.0, 300.0)]);
        assert_eq!(notes(&s).len(), 23);
        swipe(&mut s, Pr::Away, &[(5.0, 5.0)]);
        assert!(s.create.roll.menu.is_none());
    }

    #[test]
    fn a_sound_is_written_down_into_a_channel_of_its_own() {
        let mut s = open(DESK, &[]);
        s.create.roll_do(Pr::Listen);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("browser")), "nothing picked, it says what to do");
        let ch = s.create.project.add_channel("Bass stem", Sound::Sample("a.wav".into(), Default::default()));
        s.create.channel = ch;
        paint_at(&mut s, DESK.0, DESK.1);
        s.create.roll.listening = Some(Writing {
            slot: Arc::new(Mutex::new(Some(Ok(vec![Note::new(0, STEP, 40, 90)])))),
            project: s.create.project.name.clone(),
            pattern: 0,
            channel: s.create.project.channels[ch].id,
            own: true,
        });
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!((notes(&s), s.create.channel), (vec![(0, 1, 40)], ch + 1));
        assert_eq!(s.create.project.channels[ch + 1].name, "Bass stem notes");
        undo(&mut s);
        assert_eq!(s.create.project.channels.len(), ch + 1, "one step of undo");
    }

    #[test]
    fn chosen_notes_are_sent_to_another_channel_moved_or_copied() {
        let mut s = open(DESK, &[(0, 4, 60), (0, 4, 64), (0, 4, 67), (4, 4, 72)]);
        s.create.project.patterns[0].notes[3].clear();
        let there = |s: &State| -> Vec<(u32, u8)> {
            s.create.project.patterns[0].notes[3].iter().map(|n| (n.at / STEP, n.pitch)).collect()
        };
        s.create.roll.sel = vec![2, 3];
        swipe(&mut s, Pr::Menu(Menu::Notes), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        let listed = |s: &State, c: usize| s.rect_of(Target::Create(Cr::Roll(Pr::SendTo(c)))).is_some();
        assert!(listed(&s, 3) && listed(&s, 0) && !listed(&s, 4), "every channel but the open one");
        swipe(&mut s, Pr::SendTo(3), &[(300.0, 300.0)]);
        assert_eq!((notes(&s), there(&s)), (vec![(0, 4, 60), (0, 4, 64)], vec![(0, 67), (4, 72)]));
        assert!(s.create.roll.menu.is_none() && s.create.roll.sel.is_empty());
        paint_at(&mut s, DESK.0, DESK.1);
        let name = s.create.project.channels[3].name.clone();
        assert_eq!(s.toast.as_ref().map(|t| t.0.clone()), Some(format!("2 notes moved to {name}")));
        undo(&mut s);
        assert!(notes(&s).len() == 4 && there(&s).is_empty(), "one step of undo");
        s.create.roll_do(Pr::Copying);
        s.create.roll.sel = vec![0];
        s.create.roll_do(Pr::SendTo(3));
        assert_eq!((notes(&s).len(), there(&s), s.create.roll.sel.clone()), (4, vec![(0, 60)], vec![0]), "a copy");
        s.create.roll.sel.clear();
        s.create.roll_do(Pr::Copying);
        s.create.roll_do(Pr::SendTo(3));
        assert!(notes(&s).is_empty() && there(&s).len() == 5, "none chosen: all of them");
        s.create.roll_do(Pr::SendTo(4));
        s.create.roll_do(Pr::SendTo(99));
        assert_eq!(there(&s).len(), 5, "to itself or to no channel nothing goes");
    }

    #[test]
    fn notes_move_with_the_key_when_asked() {
        let mut s = open(DESK, &[(0, 4, 60), (4, 4, 64), (8, 4, 67)]);
        (s.create.project.root, s.create.project.scale) = (0, 1);
        let drum = s.create.project.channels.iter().position(|c| !c.pitched()).expect("a drum");
        s.create.project.patterns[0].notes[drum] = vec![Note::new(0, STEP, 60, 100)];
        swipe(&mut s, Pr::Root(2), &[(0.0, 0.0)]);
        assert_eq!(notes(&s), [(0, 4, 60), (4, 4, 64), (8, 4, 67)], "off, a new key moves nothing");
        undo(&mut s);
        swipe(&mut s, Pr::Menu(Menu::Key), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.rect_of(Target::Create(Cr::Roll(Pr::Rekey))).is_some(), "the list has it");
        swipe(&mut s, Pr::Rekey, &[(300.0, 300.0)]);
        swipe(&mut s, Pr::Root(2), &[(300.0, 300.0)]);
        assert_eq!(notes(&s), [(0, 4, 62), (4, 4, 66), (8, 4, 69)], "up to D");
        assert_eq!(s.create.project.patterns[0].notes[drum][0].pitch, 60, "a drum's key is its sound");
        swipe(&mut s, Pr::Scale(2), &[(300.0, 300.0)]);
        assert_eq!(notes(&s), [(0, 4, 62), (4, 4, 65), (8, 4, 69)], "minor: the third comes down");
        undo(&mut s);
        undo(&mut s);
        assert_eq!(
            (notes(&s)[1], s.create.project.root, s.create.project.scale),
            ((4, 4, 64), 0, 1),
            "undo, key and notes"
        );
    }

    #[test]
    fn a_picked_sound_is_drawn_behind_the_notes() {
        let dir = std::env::temp_dir().join(format!("dj-roll-backdrop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Loop.wav");
        std::fs::write(&path, crate::sounds::wav(1, 8_000, &vec![0.5; 2 * 8_000])).unwrap();
        let mut s = open(DESK, &[(0, 4, 60)]);
        assert!(s.create.roll_backdrop().is_none(), "off, nothing is read");
        swipe(&mut s, Pr::Menu(Menu::View), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.rect_of(Target::Create(Cr::Roll(Pr::Backdrop))).is_some(), "the list has it");
        swipe(&mut s, Pr::Backdrop, &[(300.0, 300.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("browser")), "nothing picked, it says what to do");
        s.create.picked = Some(("Loop".into(), path));
        let from = Instant::now();
        while s.create.roll_backdrop().is_none() && from.elapsed().as_secs() < 20 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let peaks = s.create.roll_backdrop().expect("the sound is read");
        let secs = peaks.frames() as f32 / peaks.rate();
        assert!((secs - 2.0).abs() < 0.05 && peaks.span(0, peaks.frames())[1] > 0.4, "{secs} s");
        let mut p = paint_at(&mut s, DESK.0, DESK.1);
        let mut shapes = |s: &mut State| {
            p.begin(1.0);
            crate::sugar::paint(&mut p, s, DESK.0, DESK.1);
            p.quads().len()
        };
        let with = shapes(&mut s);
        s.create.roll_do(Pr::Backdrop);
        assert!(shapes(&mut s) + 40 < with, "its columns are drawn, and gone when it is off");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn markers_name_places_along_a_pattern_and_the_cursor_goes_to_them() {
        let mut s = open(DESK, &[(0, 4, 60), (40, 4, 64)]);
        let marks = |s: &State| -> Vec<(u32, String)> {
            s.create.project.patterns[0].marks.iter().map(|m| (m.at, m.name.clone())).collect()
        };
        s.create.roll.marker = 16 * STEP;
        s.create_key(Key::Char('m'), Mods::default());
        s.create.roll.marker = 4 * STEP + 3;
        swipe(&mut s, Pr::Menu(Menu::Tools), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.rect_of(Target::Create(Cr::Roll(Pr::MarkHere))).is_some(), "the list has it");
        swipe(&mut s, Pr::MarkHere, &[(300.0, 300.0)]);
        swipe(&mut s, Pr::Away, &[(5.0, 5.0)]);
        assert_eq!(marks(&s), [(4, "Verse".to_string()), (16, "Intro".to_string())], "in order, each a new part");
        s.create.roll.marker = 0;
        s.create_key(Key::Right, ctrl());
        s.create_key(Key::Right, ctrl());
        s.create_key(Key::Right, ctrl());
        assert_eq!(s.create.roll.marker, 16 * STEP, "to the next, and no further than the last");
        s.create_key(Key::Left, ctrl());
        assert_eq!(s.create.roll.marker, 4 * STEP);
        paint_at(&mut s, DESK.0, DESK.1);
        let flag = s.rect_of(Target::Create(Cr::Roll(Pr::Mark(1)))).expect("a marker in view has its flag");
        assert!(flag.w >= 43.5 && flag.h >= 30.0 && flag.y < s.create.roll.grid.r.y, "{flag:?}");
        let ruler = s.create.roll.grid.r.y - 16.0;
        let under = s.hits.iter().rev().find(|h| h.rect.hit(flag.x + 4.0, ruler)).map(|h| h.target);
        assert_eq!(under, Some(Target::Create(Cr::Roll(Pr::Ruler))), "the ruler over it is free");
        swipe(&mut s, Pr::Mark(1), &[(flag.x + 4.0, flag.y + 4.0)]);
        assert_eq!(s.create.roll.marker, 16 * STEP, "a tap takes the marker there");
        swipe(&mut s, Pr::Mark(1), &[(flag.x + 4.0, flag.y + 4.0)]);
        assert!(s.create.naming.is_some(), "a second tap names it");
        s.create.typed_mut().clear();
        s.create.typed_mut().push_str("Hook");
        paint_at(&mut s, DESK.0, DESK.1);
        s.create.typed_end(true);
        assert_eq!(marks(&s)[1], (16, "Hook".to_string()));
        // Kept in the file, and taken away by the same button that put it.
        let back = Project::from_json(&s.create.project.to_json()).expect("it reads back");
        assert_eq!(back.patterns[0].marks, s.create.project.patterns[0].marks);
        s.create_key(Key::Char('m'), Mods::default());
        assert_eq!(marks(&s), [(4, "Verse".to_string())]);
        undo(&mut s);
        assert_eq!(marks(&s).len(), 2, "one step of undo");
    }

    #[test]
    fn the_key_is_found_from_the_notes_and_set() {
        let mut s = open(DESK, &[]);
        let was = (s.create.project.root, s.create.project.scale);
        s.create.project.patterns.iter_mut().flat_map(|p| &mut p.notes).for_each(Vec::clear);
        swipe(&mut s, Pr::Menu(Menu::Key), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.rect_of(Target::Create(Cr::Roll(Pr::FindKey))).is_some(), "the list has it");
        swipe(&mut s, Pr::FindKey, &[(300.0, 300.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.toast.as_ref().map(|t| t.0.as_str()), Some("There are too few notes to tell the key"));
        assert_eq!((s.create.project.root, s.create.project.scale), was);
        let tune = [(0, 62), (4, 66), (8, 69), (12, 62)].map(|(at, key)| Note::new(at * STEP, 4 * STEP, key, 100));
        s.create.project.patterns[0].notes[4] = tune.to_vec();
        // A kit's notes are drums, not notes of the key.
        let kit = s.create.project.channels.iter().position(|c| matches!(c.sound, Sound::Drum(_))).expect("a drum");
        s.create.project.patterns[0].notes[kit] = [61, 63, 68].map(|k| Note::new(0, 96 * STEP, k, 127)).to_vec();
        s.create.roll_do(Pr::FindKey);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!((s.create.project.root, s.create.project.scale), (2, 1));
        assert_eq!(s.toast.as_ref().map(|t| t.0.as_str()), Some("The key is D Major"));
        undo(&mut s);
        assert_eq!((s.create.project.root, s.create.project.scale), was, "undo puts the key back");
    }

    #[test]
    fn steps_become_notes_and_notes_take_colours() {
        let mut s = open(DESK, &[(1, 1, 60)]);
        s.create.project.patterns[0].steps[4][0] = 90;
        s.create.project.patterns[0].steps[4][8] = 70;
        s.create.roll_do(Pr::Steps);
        assert_eq!(notes(&s), [(0, 1, 60), (1, 1, 60), (8, 1, 60)]);
        assert_eq!(s.create.roll.sel, [0, 2], "the new ones are chosen");
        assert!(s.create.project.patterns[0].steps[4].iter().all(|&v| v == 0));
        s.create.roll_do(Pr::Colour(3));
        s.create.roll.sel.clear();
        s.create.roll_do(Pr::SameColour);
        assert_eq!(s.create.roll.sel, [0, 2]);
        undo(&mut s);
        assert!(s.create.roll_notes().iter().all(|n| n.colour == 0));
    }

    #[test]
    fn typed_keys_pick_tools_or_play_notes_in() {
        let mut s = open(DESK, &[]);
        s.create_key(Key::Char('b'), Mods::default());
        assert_eq!(s.create.roll.mode, Mode::Paint);
        s.create_key(Key::Char('t'), ctrl());
        for c in ['z', 'x', 'q'] {
            assert!(s.create_key(Key::Char(c), Mods::default()));
        }
        assert_eq!(notes(&s), [(0, 1, 60), (1, 1, 62), (2, 1, 72)]);
        s.create_key(Key::Char('t'), ctrl());
        s.create_key(Key::Char('3'), Mods::default());
        assert_eq!(s.create.section, SONG, "the other keys go on as they did");
    }

    #[test]
    fn keys_held_together_are_one_step_and_the_marker_waits_for_the_last() {
        use super::super::pianoroll_step::Hand::{Midi, Typed};
        let mut s = open(DESK, &[]);
        let plain = Mods::default();
        assert!(s.create_key(Key::Char('t'), Mods { shift: true, ..plain }) && s.create.roll.steps.on);
        let ch = s.create.channel;
        for key in [60, 64, 67] {
            s.create.step_down(Midi, ch, key, 90);
        }
        s.create.step_up(Midi, ch, 60);
        s.create.step_up(Midi, ch, 64);
        assert_eq!(s.create.roll.marker, 0, "a finger still holds the chord");
        s.create.step_up(Midi, ch, 67);
        assert_eq!((notes(&s), s.create.roll.marker), (vec![(0, 1, 60), (0, 1, 64), (0, 1, 67)], STEP));
        // A rest, a letter an eighth long that repeats itself while held, and a tie.
        s.create_key(Key::Right, plain);
        s.create_key(Key::Char('.'), plain);
        s.create_key(Key::Char('z'), plain);
        s.create_key(Key::Char('z'), plain);
        assert_eq!(s.create.roll.marker, 2 * STEP);
        s.create_key_up(Key::Char('z'));
        s.create_key(Key::Char('='), plain);
        assert_eq!((notes(&s)[3..].to_vec(), s.create.roll.marker), (vec![(2, 4, 60)], 6 * STEP));
        // Back takes the note, then the rest, then the whole chord.
        s.create_key(Key::Backspace, plain);
        assert_eq!((notes(&s).len(), s.create.roll.marker), (3, 2 * STEP));
        s.create_key(Key::Char(','), plain);
        s.create_key(Key::Backspace, plain);
        assert_eq!((notes(&s).len(), s.create.roll.marker), (3, STEP));
        s.create_key(Key::Backspace, plain);
        assert_eq!((notes(&s).len(), s.create.roll.marker), (0, 0));
        // Taken back while it is held, it falls silent as it is let go.
        s.create_key(Key::Char('z'), plain);
        assert_eq!(s.create.roll.want, [60]);
        s.create_key(Key::Backspace, plain);
        s.create_key_up(Key::Char('z'));
        assert_eq!((notes(&s).len(), s.create.roll.want.len()), (0, 0));
        // A chord is one step to undo.
        s.create.step_down(Typed('a'), ch, 60, 90);
        s.create.step_down(Typed('b'), ch, 64, 90);
        s.create.key_up(Typed('a'));
        s.create.key_up(Typed('b'));
        s.create_key(Key::Char('z'), ctrl());
        assert!(notes(&s).is_empty());
    }

    #[test]
    fn a_step_takes_dots_and_triplets_and_goes_back_only_over_its_own_pattern() {
        use super::super::pianoroll_step::{Hand, St};
        let mut s = open(DESK, &[]);
        let ch = s.create.channel;
        let step = |s: &mut State, t| swipe(s, Pr::Step(t), &[(0.0, 0.0)]);
        step(&mut s, St::On);
        step(&mut s, St::Dot);
        assert_eq!(s.create.roll.steps.ticks(), STEP * 3 / 2);
        step(&mut s, St::Triplet);
        assert_eq!(s.create.roll.steps.ticks(), STEP * 2 / 3, "one or the other");
        s.create.step_down(Hand::Midi, ch, 60, 90);
        s.create.step_up(Hand::Midi, ch, 60);
        let was = s.create.pattern;
        s.create.project.patterns.push(s.create.project.patterns[was].clone());
        s.create.pattern = s.create.project.patterns.len() - 1;
        step(&mut s, St::Back);
        assert_eq!((notes(&s).len(), s.create.roll.marker), (1, 0), "what is in another pattern stays");
        step(&mut s, St::On);
        assert!(!s.create.roll.steps.on);
    }

    #[test]
    fn quantize_hears_the_steps_and_notes_of_the_other_channels() {
        let mut s = open(DESK, &[(0, 1, 60), (4, 1, 62)]);
        let (ch, at) = (s.create.channel, s.create.pattern);
        let other = (0..s.create.project.channels.len()).find(|&c| c != ch).expect("a second channel");
        let p = &mut s.create.project.patterns[at];
        p.steps.iter_mut().for_each(|v| v.fill(0));
        p.steps[other][4] = 100;
        p.notes[other] = vec![Note::new(7, STEP, 60, 90), Note { mute: true, ..Note::new(9, STEP, 60, 90) }];
        assert_eq!(s.create.roll_ctx().others, [7, 4 * STEP]);
    }

    #[test]
    fn phrases_are_kept_put_in_and_forgotten() {
        let here = std::env::temp_dir().join(format!("dj-roll-phrases-{}", std::process::id()));
        crate::store::keep_in(Some(here.clone()));
        let mut s = open(DESK, &[(2, 1, 60), (3, 1, 64), (8, 1, 67)]);
        s.create.roll.sel = vec![0, 1];
        swipe(&mut s, Pr::Menu(Menu::Phrases), &[(0.0, 0.0)]);
        swipe(&mut s, Pr::Keep, &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.toast.as_ref().map(|t| t.0.as_str()), Some("Kept as Bass 1"));
        s.create.roll.marker = 12 * STEP;
        swipe(&mut s, Pr::Phrase(0), &[(0.0, 0.0)]);
        assert_eq!(notes(&s)[3..], [(12, 1, 60), (13, 1, 64)]);
        assert_eq!(s.create.roll.marker, 14 * STEP);
        swipe(&mut s, Pr::Forget, &[(0.0, 0.0)]);
        swipe(&mut s, Pr::Phrase(0), &[(0.0, 0.0)]);
        assert!(s.create.roll.phrases.is_empty() && notes(&s).len() == 5);
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(here);
    }

    #[test]
    fn space_is_put_in_and_taken_out_at_the_chosen_notes_or_the_marker() {
        let mut s = open(DESK, &[(0, 2, 60), (4, 2, 62), (5, 2, 64), (12, 1, 65)]);
        s.create.roll.sel = vec![1, 2];
        swipe(&mut s, Pr::Menu(Menu::Tools), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.rect_of(Target::Create(Cr::Roll(Pr::Space(false)))).is_some(), "the list has it");
        swipe(&mut s, Pr::Space(true), &[(300.0, 300.0)]);
        assert_eq!(notes(&s), [(0, 2, 60), (7, 2, 62), (8, 2, 64), (15, 1, 65)], "as long as the chosen notes");
        assert_eq!(s.create.roll.sel, [1, 2]);
        s.create_key(Key::Delete, ctrl());
        assert_eq!(notes(&s), [(0, 2, 60), (12, 1, 65)], "they go, and what came after closes up");
        s.create.roll.marker = STEP;
        s.create.roll_do(Pr::Space(true));
        assert_eq!(notes(&s), [(0, 2, 60), (28, 1, 65)], "none chosen: a bar at the marker");
        undo(&mut s);
        assert_eq!(notes(&s), [(0, 2, 60), (12, 1, 65)]);
    }

    #[test]
    fn notes_are_kept_as_a_midi_file_and_put_in_from_one() {
        let here = std::env::temp_dir().join(format!("dj-roll-midi-{}", std::process::id()));
        crate::store::keep_in(Some(here.clone()));
        let mut s = open(DESK, &[(2, 1, 60), (3, 1, 64), (8, 1, 67)]);
        s.create.roll.sel = vec![1, 2];
        swipe(&mut s, Pr::Menu(Menu::Phrases), &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.rect_of(Target::Create(Cr::Roll(Pr::KeepMidi))).is_some(), "the list has the button");
        swipe(&mut s, Pr::KeepMidi, &[(0.0, 0.0)]);
        paint_at(&mut s, DESK.0, DESK.1);
        let told = s.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(told.starts_with("Kept as ") && told.ends_with("Bass 1.mid"), "where the file is: {told}");
        assert_eq!(s.create.roll.phrases.first().map(|p| p.0.as_str()), Some("Bass 1.mid"));
        s.create.roll.marker = 12 * STEP;
        swipe(&mut s, Pr::Phrase(0), &[(0.0, 0.0)]);
        assert_eq!(notes(&s)[3..], [(12, 1, 64), (17, 1, 67)], "at the marker, from its first note");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(here);
    }

    #[test]
    fn every_key_written_beside_a_button_is_the_buttons() {
        for (i, &(with, c, t)) in TYPED.iter().enumerate() {
            assert!(TYPED[..i].iter().all(|k| (k.0, k.1) != (with, c)), "{c} means two things");
            let m = match with {
                With::None => Mods::default(),
                With::Shift => shift(),
                With::Ctrl => ctrl(),
                With::Alt => alt(),
            };
            assert_eq!(typed(c, m), Some(t));
            assert!(keys_of(t).is_some());
        }
        assert_eq!(keys_of(Pr::Tool(Tool::Arp)).as_deref(), Some("Alt+A"));
        assert_eq!(keys_of(Pr::Quick(Quick::Up(-1))).as_deref(), Some("Shift+Down"));
        assert_eq!(keys_of(Pr::Snap(3)), None);
    }

    #[test]
    fn copies_are_pasted_at_the_marker_and_rotate_round_the_pattern() {
        let mut s = open(DESK, &[(1, 1, 60), (2, 1, 62)]);
        s.create_key(Key::Char('c'), ctrl());
        let x = at(&s, 8.0, 60).0;
        swipe(&mut s, Pr::Ruler, &[(x, 0.0)]);
        assert_eq!(s.create.roll.marker, 8 * STEP);
        s.create_key(Key::Char('v'), ctrl());
        assert_eq!(notes(&s)[2..], [(8, 1, 60), (9, 1, 62)]);
        assert_eq!(s.create.roll.marker, 10 * STEP);
        s.create.roll.sel.clear();
        for _ in 0..2 {
            s.create_key(Key::Left, Mods { shift: true, ..ctrl() });
        }
        assert_eq!(notes(&s)[0], (15, 1, 60));
    }

    #[test]
    fn shift_drags_a_copy_and_the_ruler_chooses_a_span() {
        let mut s = open(DESK, &[(0, 1, 60), (4, 1, 62), (8, 1, 64)]);
        let (a, b) = (at(&s, 0.1, 60).0, at(&s, 5.0, 60).0);
        swipe(&mut s, Pr::Ruler, &[(a - 6.0, 0.0), (b, 0.0)]);
        assert_eq!(s.create.roll.sel, [0, 1]);
        s.wheel_mods = shift();
        let (a, b) = (at(&s, 0.5, 60), at(&s, 1.5, 60));
        swipe(&mut s, Pr::Grid, &[a, b]);
        assert_eq!(notes(&s), [(0, 1, 60), (4, 1, 62), (8, 1, 64), (1, 1, 60), (5, 1, 62)]);
        assert_eq!(s.create.roll.sel, [3, 4], "the copies are what is held");
    }

    #[test]
    fn a_tap_on_a_ghost_opens_its_channel() {
        let mut s = open(DESK, &[(0, 1, 60)]);
        s.create.project.patterns[0].notes[2] = vec![Note::new(4 * STEP, STEP, 62, 90)];
        mode(&mut s, Mode::Select);
        let a = at(&s, 4.5, 62);
        swipe(&mut s, Pr::Grid, &[a]);
        assert_eq!(s.create.channel, 2);
    }

    #[test]
    fn two_fingers_and_the_wheel_zoom_and_move_the_view_about_a_place() {
        let mut s = open(PHONE, &[(0, 1, 60)]);
        let c = &mut s.create;
        let g = c.roll.grid;
        let mid = (g.r.x + 300.0, g.r.y + 100.0);
        let (tick, row) = (g.tick_at(mid.0), g.row_at(mid.1));
        c.roll_pinch((mid.0 - 60.0, mid.1 - 60.0), (mid.0 + 60.0, mid.1 + 60.0));
        c.roll_pinch((mid.0 - 120.0, mid.1 - 60.0), (mid.0 + 120.0, mid.1 + 60.0));
        let g = c.roll.grid;
        assert!((g.px - 56.0).abs() < 0.1 && g.row == 24.0, "apart sideways only time is zoomed: {g:?}");
        assert!((g.tick_at(mid.0) - tick).abs() < 0.5 && (g.row_at(mid.1) - row).abs() < 0.01);
        s.wheel_mods = alt();
        assert!(s.create_wheel(mid.0, mid.1, 44.0));
        assert!(s.create.roll.grid.row > 26.0 && (s.create.roll.grid.row_at(mid.1) - row).abs() < 0.01);
        s.wheel_mods = shift();
        s.create_wheel(mid.0, mid.1, -112.0);
        assert!(s.create.roll.grid.x0 > g.x0 + 1.9);
    }

    #[test]
    fn a_pinch_takes_back_the_note_its_first_finger_put_down() {
        let mut s = open(PHONE, &[]);
        let (a, b) = (at(&s, 2.5, 60), at(&s, 9.5, 58));
        s.pointer_down(1, a.0, a.1);
        assert_eq!(notes(&s).len(), 1);
        s.pointer_down(2, b.0, b.1);
        assert!(notes(&s).is_empty());
        let px = s.create.roll.grid.px;
        s.pointer_move(2, b.0 + 80.0, b.1);
        assert!(s.create.roll.grid.px > px);
        s.pointer_up(1, a.1);
        s.pointer_up(2, b.1);
        assert!(notes(&s).is_empty() && s.create.roll.hold.is_none());
    }

    #[test]
    fn a_pointer_past_the_edge_scrolls_the_view_and_carries_the_note() {
        let mut s = open(PHONE, &[(2, 1, 60)]);
        let a = at(&s, 2.5, 60);
        let g = s.create.roll.grid;
        let grid = Cr::Roll(Pr::Grid);
        s.create_press(grid, a);
        s.create_drag(grid, g.r.x + g.r.w + 60.0, a.1);
        assert!(s.create_moving(), "every refresh moves it");
        let first = notes(&s)[0].0;
        for _ in 0..12 {
            crate::clock::pass(Duration::from_millis(16));
            s.create.roll_tick();
        }
        assert!(s.create.roll.grid.x0 > 3.0 && notes(&s)[0].0 > first);
        s.create_release(grid, (g.r.x + g.r.w + 60.0, a.1));
        assert!(!s.create.roll.gliding());
    }

    #[test]
    fn notes_put_down_are_heard_and_stop_after_the_touch() {
        let mut s = open(DESK, &[]);
        let (live, mut voice) = crate::create::live::Live::start(&s.create.project, s.create.what(), 48_000.0);
        s.create.live = Some(live);
        let mut heard = |s: &mut State, frames: usize| {
            let mut peak = 0.0f32;
            for _ in 0..frames {
                paint_at(s, DESK.0, DESK.1);
                let (mut l, mut r) = (vec![0.0f32; 800], vec![0.0f32; 800]);
                voice.render(&mut l, &mut r);
                peak = l.iter().fold(0.0, |m, x| m.max(x.abs()));
            }
            peak
        };
        assert_eq!(heard(&mut s, 3), 0.0);
        let a = at(&s, 4.5, 60);
        s.create_press(Cr::Roll(Pr::Grid), a);
        assert!(heard(&mut s, 6) > 0.01, "while it is held");
        assert!(s.create.moving());
        s.create_release(Cr::Roll(Pr::Grid), a);
        assert!(heard(&mut s, 60) < 0.001 && !s.create.roll.busy(), "and it rings out");
    }

    #[test]
    fn the_release_lane_is_heard() {
        let mut p = Project::default();
        p.patterns[0].steps.iter_mut().for_each(|s| s.fill(0));
        p.channels[4].sound = Sound::Synth { wave: 1, attack: 2, release: 400, glide: 0 };
        let mut tail = |u: f32| {
            let mut n = Note::new(0, STEP * 4, 60, 100);
            set_level(&mut n, 5, u);
            p.patterns[0].notes[4] = vec![n];
            // From a little after the beat it is let go on.
            let from = (60.0 / p.bpm * 44_100.0 * 1.1) as usize * 2;
            let out = crate::create::render::render(&p, What::Pattern(0), 44_100);
            out[from..from + 20_000].iter().map(|x| x * x).sum::<f32>()
        };
        let (slow, plain, fast) = (tail(0.0), tail(0.5), tail(1.0));
        assert!(slow > plain * 1.3 && fast < plain * 0.3, "{slow} {plain} {fast}");
    }

    #[test]
    fn the_page_turns_with_the_playhead_until_scrolled_away() {
        let mut s = open(PHONE, &[(0, 1, 60), (60, 4, 60)]);
        let (live, mut voice) = crate::create::live::Live::start(&s.create.project, s.create.what(), 48_000.0);
        live.play();
        s.create.live = Some(live);
        s.create.roll.grid.px = 200.0;
        let mut run = |s: &mut State, n: usize| {
            for _ in 0..n {
                let (mut l, mut r) = (vec![0.0f32; 800], vec![0.0f32; 800]);
                voice.render(&mut l, &mut r);
                paint_at(s, PHONE.0, PHONE.1);
            }
        };
        run(&mut s, 60);
        let x0 = s.create.roll.grid.x0;
        assert!(x0 > 3.0, "a second on, the page has turned: {x0}");
        s.wheel_mods = shift();
        let mid = at(&s, x0 + 1.0, 60);
        s.create_wheel(mid.0, mid.1.max(s.create.roll.grid.r.y + 5.0), -4000.0);
        let away = s.create.roll.grid.x0;
        run(&mut s, 5);
        assert_eq!(s.create.roll.grid.x0, away, "scrolled away by hand it stays");
    }

    #[test]
    fn the_beats_of_the_chosen_notes_go_round_while_the_pattern_plays() {
        let mut s = open(PHONE, &[(0, 1, 60), (5, 2, 62), (12, 1, 64)]);
        assert_eq!(s.create.plan(true).part, None, "a pattern plays whole");
        s.create.roll.sel = vec![1];
        s.create_key(Key::Char('l'), shift());
        assert_eq!(s.create.roll_looped(), Some((4 * STEP, 8 * STEP)), "the beat the note is in");
        assert_eq!(s.create.plan(true).part, Some((4 * STEP, 8 * STEP)));
        let (mut live, mut voice) = crate::create::live::Live::start(&s.create.project, s.create.what(), 48_000.0);
        live.plan(s.create.plan(true));
        live.sync(&s.create.project, s.create.what());
        live.play();
        s.create.live = Some(live);
        let mut run = |s: &mut State, n: usize| {
            for _ in 0..n {
                let (mut l, mut r) = (vec![0.0f32; 800], vec![0.0f32; 800]);
                voice.render(&mut l, &mut r);
                paint_at(s, PHONE.0, PHONE.1);
                if let Some(at) = s.create.roll_head() {
                    assert!((4.0..8.0).contains(&at), "the playhead stays in the loop: {at}");
                }
            }
        };
        run(&mut s, 150);
        assert!(s.create.roll_head().is_some(), "and it is playing");
        s.create_key(Key::Char('l'), shift());
        assert_eq!((s.create.roll_looped(), s.create.plan(true).part), (None, None), "let go");
        s.create.roll.sel.clear();
        s.create.roll.marker = 5 * STEP;
        s.create_key(Key::Char('l'), shift());
        let bar = s.create.project.bar_steps();
        assert_eq!(s.create.roll_looped(), Some((0, bar * STEP)), "none chosen: the marker's bar");
        s.create.pattern = s.create.project.add_pattern();
        paint_at(&mut s, PHONE.0, PHONE.1);
        assert_eq!(s.create.roll_looped(), None, "another pattern is not looped");
        let was = s.create.song;
        s.create_key(Key::Char('l'), Mods::default());
        assert_ne!(s.create.song, was, "L alone is still pattern or song, as everywhere in Create");
    }

    #[test]
    fn a_take_that_replaces_clears_only_the_part_that_goes_round() {
        let mut s = open(PHONE, &[(1, 1, 60), (5, 1, 62), (12, 1, 64)]);
        s.create.roll.sel = vec![1];
        s.create_key(Key::Char('l'), shift());
        let (mut live, mut voice) = crate::create::live::Live::start(&s.create.project, s.create.what(), 48_000.0);
        live.plan(s.create.plan(true));
        live.sync(&s.create.project, s.create.what());
        live.play();
        s.create.live = Some(live);
        s.create.recording = true;
        swipe(&mut s, Pr::Replace, &[(0.0, 0.0)]);
        for _ in 0..150 {
            let (mut l, mut r) = (vec![0.0f32; 800], vec![0.0f32; 800]);
            voice.render(&mut l, &mut r);
            paint_at(&mut s, PHONE.0, PHONE.1);
        }
        assert_eq!(notes(&s), [(1, 1, 60), (12, 1, 64)], "the note in the looped beat goes, those outside it stay");
        s.create_key(Key::Char('l'), shift());
        for _ in 0..5 {
            let (mut l, mut r) = (vec![0.0f32; 800], vec![0.0f32; 800]);
            voice.render(&mut l, &mut r);
            paint_at(&mut s, PHONE.0, PHONE.1);
        }
        assert!(notes(&s).contains(&(12, 1, 64)), "the loop let go, what the playhead has not come to yet stands");
    }

    #[test]
    fn a_loop_the_pattern_shrank_away_from_gives_way_to_a_new_one_at_once() {
        let mut s = open(PHONE, &[(1, 1, 60), (40, 1, 62)]);
        s.create.roll.sel = vec![1];
        s.create_key(Key::Char('l'), shift());
        assert_eq!(s.create.roll_looped(), Some((40 * STEP, 44 * STEP)));
        s.create.project.patterns[0].notes[4].remove(1);
        assert_eq!(s.create.roll_looped(), None, "the pattern ends before it");
        paint_at(&mut s, PHONE.0, PHONE.1);
        s.create.roll.sel = vec![0];
        s.create_key(Key::Char('l'), shift());
        assert_eq!(s.create.roll_looped(), Some((0, 4 * STEP)), "one press loops the chosen note's beat");
        s.create.put_project(Project::default(), None);
        assert_eq!(s.create.roll.part, None, "another song starts with no loop");
    }

    #[test]
    fn an_echo_round_the_end_goes_round_the_pattern_as_it_was() {
        let mut s = open(PHONE, &[(12, 1, 60)]);
        let len = s.create.project.patterns[0].ticks();
        s.create_key(Key::Char('d'), alt());
        assert!(s.create.project.patterns[0].ticks() > len, "its echoes run on past the end");
        let round = Tool::Echo.knobs().iter().position(|k| k.name == "Round the end").expect("a knob of Echo");
        s.create.roll.knobs[Tool::Echo as usize][round] = 1;
        s.create.run_tool();
        let starts: Vec<u32> = s.create.roll_notes().iter().map(|n| n.at).collect();
        assert!(starts.len() > 2 && starts.iter().all(|at| *at < len), "{starts:?}");
        assert_eq!(s.create.project.patterns[0].ticks(), len, "and the pattern is as long as it was");
    }

    #[test]
    fn a_take_that_replaces_clears_the_old_notes_as_it_comes_to_them() {
        for replace in [true, false] {
            let mut s = open(PHONE, &[(0, 1, 60), (3, 1, 62), (12, 1, 64)]);
            let (live, mut voice) = crate::create::live::Live::start(&s.create.project, s.create.what(), 48_000.0);
            live.play();
            s.create.live = Some(live);
            s.create.recording = true;
            if replace {
                swipe(&mut s, Pr::Replace, &[(0.0, 0.0)]);
            }
            s.create.roll.sel = vec![2];
            let mut run = |s: &mut State, n: usize| {
                for _ in 0..n {
                    let (mut l, mut r) = (vec![0.0f32; 800], vec![0.0f32; 800]);
                    voice.render(&mut l, &mut r);
                    paint_at(s, PHONE.0, PHONE.1);
                }
            };
            run(&mut s, 45);
            if !replace {
                assert_eq!(notes(&s).len(), 3, "played over, all stay");
                continue;
            }
            assert_eq!(notes(&s), [(12, 1, 64)], "those it came to are gone, the one ahead stands");
            assert!(s.create.roll.sel.is_empty(), "none is chosen by a place that has moved");
            s.create.project.patterns[0].notes[4].push(Note::new(2 * STEP, STEP, 72, 100));
            let len = s.create.project.patterns[0].ticks() / STEP;
            run(&mut s, len as usize * 8);
            assert_eq!(notes(&s), [(2, 1, 72)], "a round on, what the take put in is all there is");
            undo(&mut s);
            assert_eq!(notes(&s), [(0, 1, 60), (3, 1, 62), (12, 1, 64)], "all the take cleared is one step to undo");
            s.create.recording = false;
            s.create.project.patterns[0].notes[4].push(Note::new(0, STEP, 74, 100));
            run(&mut s, len as usize * 8);
            assert_eq!(notes(&s).len(), 4, "not recording, nothing is cleared");
        }
    }

    /// A song of hundreds of bars whose last note ends on the bar: its overview has less than a pixel for it.
    #[test]
    fn a_long_song_is_drawn_and_its_slides_too() {
        let long: Vec<(u32, u32, u8)> = (0..3200).map(|k| (k, 1, 40 + (k % 40) as u8)).collect();
        for size in [PHONE, DESK, UPRIGHT] {
            let mut s = open(size, &long);
            s.create.roll_do(Pr::Quick(Quick::Slide));
            s.create.roll_do(Pr::Fit);
            paint_at(&mut s, size.0, size.1);
        }
    }

    #[test]
    fn the_overview_stays_under_the_pointer() {
        let mut s = open(DESK, &[(0, 1, 60)]);
        let o = s.create.roll.over;
        let span = s.create.roll_span();
        let at = (o.x + o.w * 0.8, o.y + 5.0);
        s.create_press(Cr::Roll(Pr::Overview), at);
        for _ in 0..30 {
            s.create_drag(Cr::Roll(Pr::Overview), at.0, at.1);
            paint_at(&mut s, DESK.0, DESK.1);
        }
        let g = s.create.roll.grid;
        assert!((g.x0 + g.r.w / g.px * 0.5 - span * 0.8).abs() < 1.0, "the view's middle is where it points: {g:?}");
    }

    #[test]
    fn notes_changed_under_a_drag_are_not_lost_and_nothing_breaks() {
        let mut s = open(DESK, &[(0, 1, 60), (4, 1, 62)]);
        let grid = Cr::Roll(Pr::Grid);
        let (a, b, c) = (at(&s, 0.5, 60), at(&s, 2.5, 60), at(&s, 3.5, 60));
        // Keys pressed while a note is held: the drag ends, what they did stays.
        for key in ['d', 'v', 'z'] {
            s.create.roll.sel = vec![0, 1];
            s.create_key(Key::Char('c'), ctrl());
            s.create_press(grid, a);
            s.create_drag(grid, b.0, b.1);
            s.create_key(Key::Char(key), ctrl());
            let now = notes(&s);
            s.create_drag(grid, c.0, c.1);
            s.create_release(grid, c);
            assert_eq!(notes(&s), now, "Ctrl+{key}");
            s.create.project.patterns[0].notes[4].truncate(2);
            s.create.project.patterns[0].notes[4][0].at = 0;
            s.create.project.patterns[0].notes[4][1].at = 4 * STEP;
        }
        // Recorded notes stay beside the one being moved.
        s.create_press(grid, a);
        s.create_drag(grid, b.0, b.1);
        s.create.roll_records();
        s.create.project.patterns[0].notes[4].push(Note::new(8 * STEP, STEP, 72, 90));
        s.create.roll_recorded();
        s.create_drag(grid, c.0, c.1);
        s.create_release(grid, c);
        assert_eq!(notes(&s)[0].0, 3);
        assert_eq!(notes(&s)[2], (8, 1, 72));
        // Space only plays: the drag stays one step of undo.
        let (a, b, d) = (at(&s, 3.5, 60), at(&s, 5.5, 60), at(&s, 7.5, 60));
        s.create_press(grid, a);
        s.create_drag(grid, b.0, b.1);
        s.create_key(Key::Up, Mods::default());
        s.create_drag(grid, d.0, d.1);
        s.create_release(grid, d);
        undo(&mut s);
        assert_eq!(notes(&s)[0].0, 3);
    }

    #[test]
    fn a_held_finger_never_deletes_and_a_pinch_takes_back_only_its_own() {
        let mut s = open(PHONE, &[(2, 2, 60)]);
        s.create.roll_do(Pr::All);
        s.create_key(Key::Right, shift());
        let (on, empty, far) = (at(&s, 4.0, 60), at(&s, 8.5, 60), at(&s, 12.5, 58));
        s.pointer_down(1, on.0, on.1);
        s.pointer_down(2, far.0, far.1);
        s.pointer_move(2, far.0 + 30.0, far.1);
        s.create_hold(Cr::Roll(Pr::Grid), on);
        s.pointer_up(2, far.1);
        s.pointer_up(1, on.1);
        assert_eq!(notes(&s), [(3, 2, 60)], "held through a pinch, a note stays");
        s.pointer_down(1, empty.0, empty.1);
        s.create_hold(Cr::Roll(Pr::Grid), empty);
        s.pointer_down(2, far.0, far.1);
        s.pointer_up(2, far.1);
        s.pointer_up(1, empty.1);
        assert_eq!(notes(&s), [(3, 2, 60)], "the nudge before it is not undone");
        // A second finger on the lane does not turn the first one's drag into levels.
        let (lane, to) = (s.create.roll.lane_r, at(&s, 6.0, 60));
        let on = at(&s, 4.0, 60);
        s.pointer_down(1, on.0, on.1);
        s.pointer_down(2, lane.x + 40.0, lane.y + lane.h - 5.0);
        s.pointer_move(1, to.0, to.1);
        s.pointer_up(2, lane.y + lane.h - 5.0);
        s.pointer_up(1, to.1);
        assert_eq!((notes(&s), s.create.roll_notes()[0].vel), (vec![(5, 2, 60)], 100));
    }

    #[test]
    fn alt_opens_a_tool_on_the_snap_and_edits_beside_an_open_one_stay() {
        let mut s = open(DESK, &[(0, 4, 60)]);
        s.create_key(Key::Char('u'), alt());
        assert_eq!(notes(&s).len(), 4, "cut on the snap, not to ticks");
        s.create_key(Key::Enter, Mods::default());
        assert_eq!(s.create.snap_ticks(), STEP);
        s.create_key(Key::Char('s'), alt());
        s.create.roll_do(Pr::Offer(0));
        assert!(s.create.roll.open.is_none());
        s.create_key(Key::Escape, Mods::default());
        assert_eq!(notes(&s).len(), 7, "the chord put in stays");
    }

    #[test]
    fn rotation_keeps_the_patterns_length_and_bars_follow_the_metre() {
        let mut s = open(DESK, &[(12, 4, 60)]);
        for want in [13, 14, 15, 0] {
            s.create_key(Key::Right, Mods { shift: true, ..ctrl() });
            assert_eq!(notes(&s)[0].0, want);
        }
        s.create.project.sig = (6, 8);
        s.create.roll_do(Pr::Progression(0));
        let mut at: Vec<u32> = s.create.roll.sel.iter().map(|&i| notes(&s)[i].0).collect();
        at.dedup();
        assert_eq!(at, [0, 12, 24, 36], "a chord a bar in six eight");
    }

    #[test]
    fn delete_elsewhere_and_another_project_leave_unseen_notes_alone() {
        let mut s = open(DESK, &[(0, 1, 60), (1, 1, 62)]);
        s.create.roll_do(Pr::All);
        s.create.section = super::super::RACK;
        s.create_key(Key::Delete, Mods::default());
        assert_eq!(notes(&s).len(), 2);
        s.create.project = s.create.project.clone();
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create.roll.sel.is_empty(), "chosen in the project before, not in this one");
    }

    #[test]
    fn a_key_held_as_the_page_is_left_stops() {
        let mut s = open(DESK, &[]);
        let (live, _voice) = crate::create::live::Live::start(&s.create.project, s.create.what(), 48_000.0);
        s.create.live = Some(live);
        s.create_press(Cr::Roll(Pr::Keys), (s.create.roll.area.x + 10.0, s.create.roll.area.y + 50.0));
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(!s.create.roll.rung.is_empty());
        s.view = View::Dj;
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(!s.create.roll.sounding());
    }

    #[test]
    fn a_sound_goes_where_it_was_asked_for() {
        let mut s = open(DESK, &[]);
        let id = s.create.project.channels[4].id;
        let writing = |s: &State, project: String| Writing {
            slot: Arc::new(Mutex::new(Some(Ok(vec![Note::new(0, STEP, 40, 90)])))),
            project,
            pattern: 0,
            channel: id,
            own: s.create.channel == 99,
        };
        s.create.roll.listening = Some(writing(&s, s.create.project.name.clone()));
        s.create.channel = 2;
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!((s.create.channel, notes(&s).len()), (2, 0));
        assert_eq!(s.create.project.patterns[0].notes[4].len(), 1);
        s.create.roll.listening = Some(writing(&s, "Another".into()));
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.create.project.patterns[0].notes[4].len(), 1, "not into another project");
    }

    #[test]
    fn rows_folded_away_answer_with_the_nearest_shown() {
        let mut r = Rows { keys: Vec::new(), of: [0; 128] };
        r.fill(|k| [60, 64, 72].contains(&k));
        assert_eq!(r.keys, [72, 64, 60]);
        assert_eq!((r.of[127], r.of[69], r.of[67], r.of[61], r.of[0]), (0, 0, 1, 2, 2));
        r.fill(|_| false);
        assert_eq!(r.keys.len(), 128, "with nothing to show, all are");
        assert!((0..128).all(|k| r.keys[usize::from(r.of[k])] == k as u8));
    }

    /// The roll as pictures on phones and a desktop, bare, with notes chosen, each list and two tools open,
    /// written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn roll_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let chord = |at: u32, keys: [u8; 3]| keys.map(|k| (at, 7, k));
        let tune = [(0, 3, 72), (3, 1, 74), (4, 2, 75), (6, 2, 79), (8, 4, 77), (12, 1, 75), (13, 3, 74)];
        let mut song: Vec<(u32, u32, u8)> = tune.to_vec();
        song.extend(chord(0, [60, 63, 67]).into_iter().chain(chord(8, [56, 60, 65])));
        let menus = [Menu::Mode, Menu::Key, Menu::Chord, Menu::Tools, Menu::Ideas, Menu::View, Menu::Lane];
        for (tag, w, h, scale) in
            [("phone", 2316u32, 1080u32, 2.6f32), ("desk", 1920, 1080, 1.0), ("upright", 1080, 2316, 2.6)]
        {
            let size = (w as f32 / scale, h as f32 / scale);
            let shoot = |name: &str, set: &dyn Fn(&mut Create)| {
                let mut s = open(size, &song);
                let pat = &mut s.create.project.patterns[0];
                for (i, n) in pat.notes[4].iter_mut().enumerate() {
                    n.vel = 60 + (i * 23 % 67) as u8;
                    (n.slide, n.mute) = (i == 3, i == 5);
                }
                pat.notes[3] = (0..8).map(|k| Note::new(k * 2 * STEP, STEP, 58 + k as u8, 90)).collect();
                set(&mut s.create);
                let mut p = paint_at(&mut s, size.0, size.1);
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, size.0, size.1);
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        row[..px.width as usize * 4].chunks(4).for_each(|c| out.extend_from_slice(&[c[2], c[1], c[0]]));
                    }
                    std::fs::write(format!("{dir}/roll-{tag}-{name}.ppm"), out).unwrap();
                });
            };
            shoot("bare", &|_| {});
            shoot("chosen", &|c| c.roll.sel = vec![7, 8, 9]);
            for m in menus {
                shoot(&format!("{m:?}").to_lowercase(), &|c| c.roll.menu = Some(m));
            }
            shoot("arp", &|c| c.open_tool(Tool::Arp));
            shoot("random", &|c| c.open_tool(Tool::Random));
            shoot("props", &|c| {
                c.roll.sel = vec![7, 8, 9];
                c.open_tool(Tool::Props);
            });
            shoot("chords", &|c| c.open_tool(Tool::Chords));
            shoot("melody", &|c| c.open_tool(Tool::Melody));
            shoot("tune", &|c| c.roll_do(Pr::WholeTune));
            shoot("notes", &|c| c.roll.menu = Some(Menu::Notes));
            shoot("loop", &|c| {
                c.roll.sel = vec![7, 8, 9];
                c.roll_do(Pr::LoopSpan);
            });
            shoot("marks", &|c| {
                c.roll.marker = 8 * STEP;
                c.roll_do(Pr::MarkHere);
                c.roll.marker = 0;
                c.roll_do(Pr::MarkHere);
            });
            shoot("presets", &|c| {
                c.open_tool(Tool::Arp);
                c.roll.presets = vec![("My arpeggio 1".into(), Tool::Arp.start())];
                c.roll.menu = Some(Menu::Presets);
            });
            shoot("snap", &|c| c.roll.menu = Some(Menu::Snap));
            shoot("part", &|c| {
                c.roll.part = Some((4 * STEP, 12 * STEP));
                (c.roll.marker, c.roll.mode) = (4 * STEP, Mode::Hits);
            });
            shoot("slice", &|c| {
                c.roll.mode = Mode::Slice;
                let g = c.roll.grid;
                c.roll.hold = Some(Hold::Slice { from: (3.0 * STEP as f32, 50.0) });
                c.roll.at = (g.x_of(6.0 * STEP as f32), g.y_of(70.0));
            });
            shoot("lanes", &|c| {
                c.roll.mode = Mode::Slice;
                c.roll_do(Pr::Second);
                c.roll.hold = Some(Hold::Slice { from: (2.0 * STEP as f32, 50.0) });
                let g = c.roll.grid;
                c.roll.at = (g.x_of(8.0 * STEP as f32), g.y_of(58.0));
                for (i, n) in c.project.patterns[0].notes[4].iter_mut().enumerate() {
                    n.pan = [-40, 20, 0, 63, -10][i % 5];
                }
            });
            shoot("colours", &|c| {
                (c.roll.lane, c.roll.lane_size) = (COLOUR_LANE, 0.3);
                c.roll.last.colour = 5;
                for (i, n) in c.project.patterns[0].notes[4].iter_mut().enumerate() {
                    n.colour = [0, 1, 5, 6, 10, 3, 14][i % 7];
                }
            });
            shoot("slides", &|c| {
                let slide = |at: u32, len, key| Note { carry: true, ..Note::new(at * STEP, len * STEP, key, 100) };
                let v = &mut c.project.patterns[0].notes[4];
                v.extend([slide(4, 2, 65), slide(10, 4, 80), slide(11, 1, 58)]);
                c.roll.carry = true;
            });
            shoot("step", &|c| {
                c.step_do(St::On);
                c.step_do(St::Dot);
                c.roll.marker = 6 * STEP;
            });
            shoot("quantize", &|c| c.open_tool(Tool::Quantize));
        }
    }

    /// A pattern of ten thousand notes over sixteen channels, as a dense MIDI file reads in.
    #[test]
    #[ignore = "a measurement"]
    fn roll_speed() {
        let mut s = open(DESK, &[]);
        for _ in 0..12 {
            s.create.project.add_channel("Lead", crate::create::Sound::Bass808);
        }
        for ch in &mut s.create.project.patterns[0].notes {
            *ch = (0..10_000u32).map(|i| Note::new(i * 6, 12, (36 + i * 7 % 48) as u8, 100)).collect();
        }
        let mut p = paint_at(&mut s, DESK.0, DESK.1);
        for (name, px, names) in [("close", 28.0, true), ("far", 1.5, true), ("close, no chord names", 28.0, false)] {
            (s.create.roll.grid.px, s.create.roll.names) = (px, names);
            let from = Instant::now();
            for _ in 0..50 {
                p.begin(1.0);
                crate::sugar::paint(&mut p, &mut s, DESK.0, DESK.1);
            }
            eprintln!("roll of 170000 notes, {name}: {:.2} ms a frame", from.elapsed().as_secs_f64() * 20.0);
        }
        s.create.roll_do(Pr::All);
        let (a, b) = (at(&s, 0.1, 60), at(&s, 1.1, 61));
        // Without a snap every move changes every note.
        s.create.roll.snap = SNAPS.len() - 1;
        s.create.tap = a;
        s.create.grid_down(a);
        let from = Instant::now();
        for k in 0..100 {
            s.create.roll_moved((b.0 + k as f32, b.1));
        }
        eprintln!("moving 10000 notes: {:.2} ms a move", from.elapsed().as_secs_f64() * 10.0);
    }
}
