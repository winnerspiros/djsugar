//! Prepare's third section: the owner's mixes and mashups, made by hand or by the model's builders, edited on a
//! timeline of lanes, heard in short previews and exported to a file. The model is `crate::prepare::mix`; this
//! file only draws it and turns touches into its edits.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::clipwave::{self, Waves};
use super::{ACCENT, AMBER, BODY, CHIP, DIM, HEAD, LABEL, Prep, Prepare, SOFT, TEXT, WIDE, chip, empty, fade, hit};
use crate::prepare::map;
use crate::prepare::mix::build::{self, Length, SetOptions};
use crate::prepare::mix::check::{self, Flag, Kept};
use crate::prepare::mix::export::{self, CLUB_LUFS, Exists, Job, Options, Part, SHARE_LUFS};
use crate::prepare::mix::mash::{self, TEMPLATES};
use crate::prepare::mix::{
    self as mx, ALL, At, BASS, Clip, DRUMS, EFFECTS, FadeShape, Mix, Mixes, Move, OTHER, Point, SampleClip, Shape,
    Sound, Span, VOCALS,
};
use crate::prepare::mix::{Control, Play, SongClip};
use crate::settings::Opt;
use crate::state::{State, Target};
use crate::theme;
use sugar_ui::rgb;

/// The touch size the rules ask for, and the better one.
const TOUCH: f32 = 28.0;
const GOOD: f32 = 44.0;
/// An editor narrower than this, beside the panel on a phone, grows its rows for a finger.
const NARROW: f32 = 700.0;
/// An editor narrower than this keeps its view switches in the panel, so its toolbar is one row.
const COMPACT: f32 = 760.0;
/// Bars a preview renders from the play head.
const PREVIEW_BARS: f64 = 16.0;
const MOVES: [(Move, &str); 6] = [
    (Move::EchoOut, "ECHO OUT"),
    (Move::FilterSweep, "FILTER SWEEP"),
    (Move::Riser, "RISER"),
    (Move::Roll, "ROLL"),
    (Move::Brake, "BRAKE"),
    (Move::Cut, "CUT"),
];
const STEMS: [(u8, &str); 4] = [(DRUMS, "DRUMS"), (BASS, "BASS"), (OTHER, "OTHER"), (VOCALS, "VOCALS")];
const LANE_COLOURS: [u32; 4] = [rgb(0x2f74c0), rgb(0xcc79a7), rgb(0x009e73), rgb(0xe8641a)];

/// What a press in the mix section touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mx {
    List,
    Open(u16),
    Back,
    FromSet,
    Length,
    Adventure(i8),
    Mashup,
    /// A library song picked for a mashup or an edit, by its place in the pool.
    Pick(u16),
    FindMashups,
    Proposal(u8),
    IntroEdit,
    OutroEdit,
    LoopEdit,
    Transition,
    Undo,
    Redo,
    Duplicate,
    /// The open mix's name, typed in the name window.
    Rename,
    /// The open mix's notes, typed in the same window.
    Notes,
    /// The export's artist, typed in the same window.
    Artist,
    Delete,
    Relink,
    NewSeed,
    Tempo(i8),
    Rate,
    Panel,
    Zoom(i8),
    Timeline,
    Ruler,
    Clip(u16, u16),
    /// A clip's start (false) or end (true), to trim.
    Edge(u16, u16, bool),
    Lane(u16),
    Mute(u16),
    LaneGain(u16, i8),
    AddLane,
    RemoveLane,
    AddMove(u8),
    AddMaster(u8),
    RemoveMaster(u16),
    AddSample(u8),
    Marker,
    RemoveMarker(u16),
    Op(Op),
    Preview,
    Stop,
    Export,
    /// Plays the mix on the decks as made.
    Decks,
    Sheet,
    CloseSheet,
    SampleRate(u8),
    Loudness(u8),
    Limiter,
    Ceiling,
    Whole(u8),
    Folder(u8),
    Named,
    Exists(u8),
    Cover,
    TrackList,
    Go,
    Cancel,
    SaveCopy,
    CloseMenu,
    /// A list row's menu: rename (0), duplicate (1) or delete (2) that mix.
    RowDo(u16, u8),
    /// A line of points to tap a point onto: an effect clip's amount (lane, clip), or the tempo (TEMPO, TEMPO).
    Curve(u16, u16),
    /// A point of such a line: dragged it moves, held it goes.
    Pt(u16, u16, u16),
    /// A sound file of the user's own, asked of the system's chooser, as a sample clip.
    AddFile,
    /// A check's own mend of what it found, by the flag's index.
    Mend(u16),
    /// Which line of the chosen song takes points, by its place in [`LINES`].
    Line(u8),
    /// The chosen clip's line kept to paste on another.
    Copy,
    /// The play head a bar back (-1) or on (1), or to the start (0).
    Head(i8),
    /// The play head to the chosen song's move.
    Act(u16),
    /// A section of the panel folded or opened, by its place in [`FOLDS`].
    Fold(u8),
    /// The next grid a dragged clip lands on.
    Snap,
    /// Song clips as one row per stem, or as one waveform.
    Stems,
    /// The whole mix fitted to the width.
    Fit,
    /// The other version of the open mix, its copy or its original, at the same play head.
    Ab,
    /// The chosen song shifted to the key of the song under it.
    AutoKey,
    /// The chosen song moved so its phrases start on those of the song under it.
    AutoAlign,
    /// The open mix's fades set by a template of [`TEMPLATES`].
    Template(u8),
    /// The next template a new mix from a set is given, none first.
    Blend,
}

/// The panel's sections that fold.
const FOLDS: [&str; 7] = ["Song", "Mashup", "Automation", "Moves", "Lane", "Mix", "Warnings"];
/// Folded at first: the sections a DJ opens less often.
const FOLDED: u8 = 1 << 3 | 1 << 4 | 1 << 5;
/// The grids a dragged clip snaps to, in bars; none last.
const GRIDS: [(f64, &str); 4] = [(0.25, "SNAP: BEAT"), (1.0, "SNAP: BAR"), (8.0, "SNAP: PHRASE"), (0.0, "SNAP: OFF")];

/// A line of a song clip drawn over it to take points: an EQ band in dB, the filter, or a deck control.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Eq(usize),
    Filter,
    Ctl(Control),
}

const LINES: [(Line, &str); 13] = [
    (Line::Ctl(Control::Volume), "FADER"),
    (Line::Eq(0), "LOW"),
    (Line::Eq(1), "MID"),
    (Line::Eq(2), "HIGH"),
    (Line::Filter, "FILTER"),
    (Line::Ctl(Control::Kill(0)), "KILL LOW"),
    (Line::Ctl(Control::Kill(1)), "KILL MID"),
    (Line::Ctl(Control::Kill(2)), "KILL HIGH"),
    (Line::Ctl(Control::Stem(0)), "DRUMS LEVEL"),
    (Line::Ctl(Control::Stem(1)), "BASS LEVEL"),
    (Line::Ctl(Control::Stem(2)), "OTHER LEVEL"),
    (Line::Ctl(Control::Stem(3)), "VOCALS LEVEL"),
    (Line::Ctl(Control::Pitch), "PITCH"),
];

impl Line {
    /// The values at the bottom and top of the line's box, and its value with no points.
    fn range(self) -> (f32, f32, f32) {
        match self {
            Line::Eq(_) => (-26.0, 6.0, 0.0),
            Line::Filter => (-1.0, 1.0, 0.0),
            Line::Ctl(c) => {
                let (lo, hi) = c.range();
                (lo, hi, c.rest())
            }
        }
    }

    fn of(self, c: &SongClip) -> &[Point] {
        match self {
            Line::Eq(b) => &c.eq[b],
            Line::Filter => &c.filter,
            Line::Ctl(k) => c.autos.iter().find(|a| a.control == k).map_or(&[], |a| &a.points),
        }
    }

    fn of_mut(self, c: &mut SongClip) -> &mut Vec<Point> {
        match self {
            Line::Eq(b) => &mut c.eq[b],
            Line::Filter => &mut c.filter,
            Line::Ctl(k) => c.auto_mut(k),
        }
    }
}

/// The moves a hand makes on a deck, put on the chosen song at the play head.
const ACTS: [(&str, Play); 6] = [
    ("LOOP 1 BEAT", Play::Loop { beats: 1.0, bars: 1.0 }),
    ("LOOP 4 BEATS", Play::Loop { beats: 4.0, bars: 2.0 }),
    ("ROLL 1/4", Play::Roll { beats: 0.25, bars: 0.5 }),
    ("SCRATCH", Play::Scratch { bars: 1.0 }),
    ("BACKSPIN", Play::Backspin { bars: 1.0 }),
    ("BRAKE", Play::Brake { bars: 1.0 }),
];

/// A move in a few words, and the letter marking it on its clip.
fn act_words(a: &Play) -> (String, &'static str) {
    match *a {
        Play::Jump { to, cue: Some(n) } => (format!("CUE {} TO {to:.1} s", n + 1), "J"),
        Play::Jump { to, cue: None } => (format!("JUMP TO {to:.1} s"), "J"),
        Play::Loop { beats, bars } => (format!("LOOP {beats} BEATS, {bars} BARS"), "L"),
        Play::Roll { beats, bars } => (format!("ROLL {beats} BEATS, {bars} BARS"), "R"),
        Play::Scratch { bars } => (format!("SCRATCH {bars} BARS"), "S"),
        Play::Backspin { bars } => (format!("BACKSPIN {bars} BARS"), "B"),
        Play::Brake { bars } => (format!("BRAKE {bars} BARS"), "B"),
    }
}

/// The next shape for every point of a line: held steps, straight lines, then curves.
fn next_shapes(line: &mut [Point]) {
    let next = match line.first().map(|q| q.shape) {
        Some(Shape::Step) => Shape::Line,
        Some(Shape::Line) => Shape::Curve,
        _ => Shape::Step,
    };
    for q in line {
        q.shape = next;
    }
}

fn shape_words(line: &[Point]) -> &'static str {
    match line.first().map(|q| q.shape) {
        Some(Shape::Step) => "SHAPE: STEPS",
        Some(Shape::Line) => "SHAPE: STRAIGHT",
        _ => "SHAPE: CURVED",
    }
}

/// Points copied from a line of `from` values to one of `to`, each kept at the same height.
fn rescaled(points: &[Point], from: (f32, f32), to: (f32, f32)) -> Vec<Point> {
    let k = |v: f32| to.0 + (v - from.0) / (from.1 - from.0).max(1e-6) * (to.1 - to.0);
    points.iter().map(|q| Point { value: k(q.value).clamp(to.0, to.1), ..*q }).collect()
}

/// What the file chooser answered: a path, nothing when closed, or why it failed.
type Chosen = Result<Option<PathBuf>, String>;

/// `format!` on the stack (64 bytes at most), for the editor's labels of figures: no allocation per frame.
macro_rules! sf {
    ($($a:tt)*) => {
        crate::short::short(format_args!($($a)*))
    };
}

/// The lane and clip numbers that name the mix's tempo line in `Mx::Curve` and `Mx::Pt`.
pub const TEMPO: u16 = u16::MAX;

/// Where a line of points was drawn: its box, the values at its bottom and top, and the mix bar of its start.
#[derive(Clone, Copy, Debug)]
struct Curve {
    l: u16,
    c: u16,
    r: Rect,
    lo: f32,
    hi: f32,
    bar0: f64,
}

impl Curve {
    /// The line's bar and value under a point of the screen.
    fn at(&self, pos: (f32, f32), pan: f64, zoom: f32, left: f32) -> (f64, f32) {
        let bar = pan + f64::from((pos.0 - left) / zoom) - self.bar0;
        let k = (1.0 - (pos.1 - self.r.y) / self.r.h.max(1.0)).clamp(0.0, 1.0);
        (bar, self.lo + (self.hi - self.lo) * k)
    }
}

/// An edit of the clip chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Stem(u8),
    Gain(i8),
    FadeIn(i8),
    FadeOut(i8),
    /// The next shape of the fade in (true) or out.
    FadeShape(bool),
    Matched,
    KeyLock,
    Shift(i8),
    Eq(u8),
    Filter(u8),
    Loops(i8),
    Reverse,
    Nudge(i8),
    Split,
    Remove,
    Effect(u8),
    Bars(i8),
    Amount(i8),
    Beats(i8),
    Feedback(i8),
    Pitch(i8),
    Every(i8),
    Times(i8),
    /// Every point of the line shown to its next shape.
    LineShape,
    Paste,
    Clear,
    AddAct(u8),
    RemoveAct(u16),
    /// A stem's level (0 to 200 %) stepped by a tenth, the whole clip long.
    StemLevel(u8, i8),
}

/// A clip held by a finger: which, what of it, and how far it has gone in bars and lanes.
#[derive(Clone, Copy, Debug)]
struct Grab {
    at: At,
    /// 0 moves it, 1 trims its start, 2 its end.
    what: u8,
    bars: f64,
    lane: usize,
}

/// An export under way or done, and its choices.
#[derive(Debug)]
struct Sheet {
    options: Options,
    job: Option<Arc<Job>>,
    started: Option<Instant>,
    /// The result in words: Ok what was made and where, or the model's own sentence.
    said: Option<Result<String, String>>,
    made: Vec<PathBuf>,
    copy: Arc<Mutex<Option<Result<bool, String>>>>,
    scroll: f32,
    /// The folders offered, found once when the sheet opens: finding them reads a file.
    folders: Vec<PathBuf>,
}

/// What a list row says of a mix, worked out on an edit.
#[derive(Clone, Debug, Default)]
struct Facts {
    seconds: f64,
    songs: usize,
}

/// The mix section's own state.
#[derive(Debug)]
pub struct Mixer {
    loaded: bool,
    coming: Arc<Mutex<Option<Mixes>>>,
    /// The chooser's answer for a sample file, put here by its thread; when it was asked.
    file: Arc<Mutex<Option<Chosen>>>,
    choosing: Option<Instant>,
    /// The mix a sound file was asked for, cleared when another is opened or it is shut.
    asked_for: Option<usize>,
    pub mixes: Mixes,
    pub(crate) open: Option<usize>,
    chosen: Option<At>,
    chosen_lane: usize,
    rev: u64,
    seen_rev: u64,
    facts: Vec<Facts>,
    flags: Vec<Flag>,
    reasons: Vec<String>,
    length: Length,
    adventure: f32,
    seed: u64,
    mashing: bool,
    picks: Vec<usize>,
    partners: Vec<(usize, f32, String)>,
    proposals: Vec<build::Proposal>,
    /// Pixels per bar.
    zoom: f32,
    /// The bar at the timeline's left edge.
    pan: f64,
    pub(crate) play_head: f64,
    preview: Option<(Arc<Job>, Instant, f64)>,
    /// A preview playing: since when, from which bar, on which deck.
    heard: Option<(Instant, f64, usize)>,
    sheet: Option<Sheet>,
    menu: Option<(At, (f32, f32))>,
    /// A list row held, or right clicked: its menu, and where.
    row_menu: Option<(usize, (f32, f32))>,
    /// The mix whose delete was pressed once: a second press deletes it, as undo is lost when the app closes.
    sure: Option<usize>,
    /// The lines of points drawn last frame, to tap and drag on.
    curves: Vec<Curve>,
    /// A point held by a finger: its line, its index, where it is now.
    point: Option<(u16, u16, u16, f64, f32)>,
    panel: bool,
    grab: Option<Grab>,
    pinch: Option<(f32, f32)>,
    /// Where the last press landed, for the ruler and the timeline.
    pub(crate) tap: (f32, f32),
    /// The list and the options are beside the timeline (wide windows).
    beside: bool,
    /// The next timeline drawn fits the whole mix to its width.
    fit: bool,
    timeline: Rect,
    lanes_at: Vec<Rect>,
    /// How far the lanes are moved up when they do not all fit, in points.
    lane_scroll: f32,
    list_scroll: f32,
    side_scroll: f32,
    /// The point last tapped and when, so a second tap soon after takes it away.
    point_tap: Option<((u16, u16, u16), Instant)>,
    /// The clip last brought into sight among the lanes.
    shown: Option<At>,
    /// What each mix's last export made, by its name, for "rendered".
    rendered: HashMap<String, (PathBuf, u64)>,
    /// The line of the chosen song that takes points, by its place in [`LINES`].
    line: u8,
    /// A line copied, with the values at its bottom and top.
    copied: Option<(Vec<Point>, (f32, f32))>,
    waves: Waves,
    stem_view: bool,
    /// The editor's width last drawn: a narrow one leaves its view switches to the panel.
    editor_w: f32,
    /// The grid dragged clips land on, by its place in [`GRIDS`].
    grid: u8,
    /// The panel's folded sections, a bit each by [`FOLDS`].
    folded: u8,
    /// The template a new mix from a set is given: none, or one past its place in [`TEMPLATES`].
    blend: u8,
}

impl Default for Mixer {
    fn default() -> Self {
        Mixer {
            loaded: false,
            coming: Arc::default(),
            file: Arc::default(),
            choosing: None,
            asked_for: None,
            mixes: Mixes::default(),
            open: None,
            chosen: None,
            chosen_lane: 0,
            rev: 1,
            seen_rev: 0,
            facts: Vec::new(),
            flags: Vec::new(),
            reasons: Vec::new(),
            length: Length::Whole,
            adventure: 0.3,
            seed: 1,
            mashing: false,
            picks: Vec::new(),
            partners: Vec::new(),
            proposals: Vec::new(),
            zoom: 24.0,
            pan: 0.0,
            play_head: 0.0,
            preview: None,
            heard: None,
            sheet: None,
            menu: None,
            row_menu: None,
            sure: None,
            curves: Vec::new(),
            point: None,
            panel: false,
            grab: None,
            pinch: None,
            tap: (0.0, 0.0),
            beside: false,
            fit: false,
            timeline: Rect::default(),
            lanes_at: Vec::new(),
            lane_scroll: 0.0,
            list_scroll: 0.0,
            side_scroll: 0.0,
            point_tap: None,
            shown: None,
            rendered: HashMap::new(),
            line: 0,
            copied: None,
            waves: Waves::default(),
            stem_view: false,
            editor_w: 0.0,
            grid: 0,
            folded: FOLDED,
            blend: 0,
        }
    }
}

fn map_of(path: &str) -> Option<Arc<djsugar_engine::songmap::SongMap>> {
    map::get(std::path::Path::new(path))
}

/// A clip's length in bars, as drawn.
fn clip_bars(m: &Mix, c: &Clip) -> f64 {
    match c {
        Clip::Song(s) => check::clip_bars(m, s, map_of(&s.path).as_deref()).max(0.25),
        Clip::Effect(e) => e.bars.max(0.25),
        Clip::Sample(s) => (f64::from(s.every) * f64::from(s.times.max(1)) / 4.0).max(0.25),
    }
}

fn mix_bars(m: &Mix) -> f64 {
    m.bars(&|s| check::clip_bars(m, s, map_of(&s.path).as_deref()))
}

fn songs_in(m: &Mix) -> usize {
    let mut seen: Vec<&str> = Vec::new();
    for l in &m.lanes {
        for c in &l.clips {
            if let Clip::Song(s) = c
                && !seen.contains(&s.path.as_str())
            {
                seen.push(&s.path);
            }
        }
    }
    seen.len()
}

/// Trims a clip kept in seconds by `bars` of the mix at its own tempo there: the start (moving the clip's
/// place with it) or the end. Gives the new start and end seconds and the new place in bars.
fn trim_seconds(m: &Mix, at: f64, a: f64, b: f64, bars: f64, start: bool) -> (f64, f64, f64) {
    let t0 = m.seconds(at.max(0.0));
    if start {
        let sec = m.seconds((at + bars).max(0.0)) - t0;
        let na = (a + sec).clamp(0.0, (b - 1.0).max(0.0));
        (na, b, m.bar_at(t0 + (na - a)).max(0.0))
    } else {
        let t1 = t0 + (b - a);
        let end = m.bar_at(t1);
        let sec = m.seconds((end + bars).max(0.0)) - t1;
        (a, (b + sec).max(a + 1.0), at)
    }
}

/// Draws a line's points as dots a finger can take, each 24 points at least, the held one where the finger is.
fn points(
    p: &mut Painter,
    s: &mut State,
    cv: &Curve,
    line: &[Point],
    held: Option<(u16, u16, u16, f64, f32)>,
    bx: &dyn Fn(f64) -> f32,
    span: (f32, f32),
) {
    let y_of = |v: f32| cv.r.y + cv.r.h * (1.0 - (v - cv.lo) / (cv.hi - cv.lo).max(1e-6));
    for (k, pt) in line.iter().enumerate() {
        let (bar, v) = match held {
            Some((l, c, n, bar, v)) if l == cv.l && c == cv.c && usize::from(n) == k => (bar, v),
            _ => (pt.bar, pt.value),
        };
        let (px, py) = (bx(cv.bar0 + bar), y_of(v));
        if px < span.0 - 1.0 || px > span.1 + 1.0 {
            continue;
        }
        p.rect(px - 5.0, py - 5.0, 10.0, 10.0, 5.0, AMBER);
        let half = TOUCH * 0.5;
        hit(s, Rect::new(px - half, py - half, TOUCH, TOUCH), Target::Prepare(t(Mx::Pt(cv.l, cv.c, k as u16))));
    }
}

fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn size_words(bytes: u64) -> String {
    if bytes >= 1 << 20 { format!("{:.1} MB", bytes as f64 / 1048576.0) } else { format!("{} KB", bytes / 1024) }
}

fn next_shape(s: FadeShape) -> FadeShape {
    match s {
        FadeShape::Equal => FadeShape::Line,
        FadeShape::Line => FadeShape::Fast,
        FadeShape::Fast => FadeShape::Equal,
    }
}

fn shape_name(fade_in: bool, s: FadeShape) -> &'static str {
    match (fade_in, s) {
        (true, FadeShape::Equal) => "IN: SMOOTH",
        (true, FadeShape::Line) => "IN: STRAIGHT",
        (true, FadeShape::Fast) => "IN: QUICK",
        (false, FadeShape::Equal) => "OUT: SMOOTH",
        (false, FadeShape::Line) => "OUT: STRAIGHT",
        (false, FadeShape::Fast) => "OUT: QUICK",
    }
}

fn t(m: Mx) -> Prep {
    Prep::Mix(m)
}

/// The first lane shown when scrolled to the end: the last lanes and the shorter master row fill the room, no less.
fn last_first(lanes: usize, master: bool, lh: f32, room: f32) -> usize {
    let mut used = if master { 44.0 } else { 0.0 };
    let mut k = lanes;
    while k > 0 && used + lh + 4.0 <= room + 4.0 {
        used += lh + 4.0;
        k -= 1;
    }
    // At least one lane is always on screen, even where it does not fit with the master.
    k.min(lanes.saturating_sub(1))
}

/// Chips laid left to right, wrapping, drawn only where they lie wholly between `top` and `bottom` (nothing
/// clips), so a scrolled panel shows whole chips.
struct Flow {
    x: f32,
    y: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    h: f32,
}

impl Flow {
    fn new(r: Rect, scroll: f32, h: f32) -> Flow {
        Flow {
            x: r.x + 10.0,
            y: r.y + 8.0 - scroll,
            left: r.x + 10.0,
            right: r.x + r.w - 10.0,
            top: r.y,
            bottom: r.y + r.h,
            h,
        }
    }

    fn seen(&self, h: f32) -> bool {
        self.y >= self.top - 0.5 && self.y + h <= self.bottom + 0.5
    }

    fn chip(&mut self, p: &mut Painter, s: &mut State, label: &str, on: bool, m: Mx) {
        let w = (p.text_width(CHIP, label) + 22.0).max(self.h).min(self.right - self.left);
        if self.x + w > self.right && self.x > self.left {
            self.line();
        }
        if self.seen(self.h) {
            chip(p, s, Rect::new(self.x, self.y, w, self.h), label, on, t(m));
        }
        self.x += w + 6.0;
    }

    /// A section's head across the panel, a touch folding or opening it; tells whether it is open.
    fn fold(&mut self, p: &mut Painter, s: &mut State, k: u8, folded: u8, extra: &str) -> bool {
        self.line();
        let open = folded & (1 << k) == 0;
        let r = Rect::new(self.left - 4.0, self.y, self.right - self.left + 8.0, 30.0);
        if self.seen(r.h) {
            p.rect(r.x, r.y, r.w, r.h, 6.0, fade(TEXT, if open { 0x10 } else { 0x08 }));
            p.text(r.x + 10.0, r.y + 20.0, HEAD, FOLDS[usize::from(k)]);
            let tw = p.text_width(HEAD, FOLDS[usize::from(k)]);
            p.text_in(r.x + tw + 20.0, r.y + 19.0, r.w - tw - 60.0, SOFT, extra);
            theme::centred(p, Rect::new(r.x + r.w - 30.0, r.y, 24.0, r.h), HEAD, if open { "-" } else { "+" });
            hit(s, r, Target::Prepare(t(Mx::Fold(k))));
        }
        self.y += r.h + 8.0;
        open
    }

    /// A field showing what is picked, opening the menu of the others.
    fn dropdown(&mut self, p: &mut Painter, s: &mut State, picked: &str, target: Target) {
        self.line();
        let w = (p.text_width(CHIP, picked) + 48.0).max(200.0).min(self.right - self.left);
        if self.seen(self.h) {
            crate::prefs::dropdown(p, s, Rect::new(self.x, self.y, w, self.h), CHIP, picked, target);
        }
        self.x += w + 6.0;
    }

    fn line(&mut self) {
        if self.x > self.left {
            self.x = self.left;
            self.y += self.h + 6.0;
        }
    }

    fn text(&mut self, p: &mut Painter, style: Style, words: &str) {
        self.line();
        if self.seen(16.0) {
            p.text_in(self.left, self.y + 12.0, self.right - self.left, style, words);
        }
        self.y += 18.0;
    }

    /// A label and a value between a minus and a plus.
    fn stepper(&mut self, p: &mut Painter, s: &mut State, label: &str, value: &str, less: Mx, more: Mx) {
        let w = p.text_width(BODY, value).max(40.0) + 12.0;
        let lw = p.text_width(LABEL, label) + 10.0;
        let need = lw + w + 2.0 * (self.h + 6.0);
        if self.x + need > self.right && self.x > self.left {
            self.line();
        }
        if self.seen(self.h) {
            p.text(self.x, self.y + self.h * 0.5 + 4.0, LABEL, label);
        }
        self.x += lw;
        self.chip(p, s, "-", false, less);
        if self.seen(self.h) {
            theme::centred(p, Rect::new(self.x - 6.0, self.y, w, self.h), BODY, value);
        }
        self.x += w;
        self.chip(p, s, "+", false, more);
        self.x += 8.0;
    }
}

impl Mixer {
    /// What Back closes here, the top first: a menu, the export sheet, then the mix; none on the list.
    pub(super) fn back(&self) -> Option<Mx> {
        if self.menu.is_some() || self.row_menu.is_some() {
            Some(Mx::CloseMenu)
        } else if self.sheet.is_some() {
            Some(Mx::CloseSheet)
        } else {
            self.open.map(|_| Mx::Back)
        }
    }

    pub fn moving(&self) -> bool {
        self.preview.is_some()
            || self.heard.is_some()
            || self.grab.is_some()
            || self.choosing.is_some()
            || self.sheet.as_ref().is_some_and(|x| x.job.is_some())
    }

    fn mix(&self) -> Option<&Mix> {
        self.mixes.mixes.get(self.open?)
    }

    /// An edit was made: the list's facts and the model's flags are worked out again, and the mixes kept.
    /// Keeps a mix's new name as one undoable step, and saves it.
    pub fn rename(&mut self, i: usize, name: &str) {
        if i < self.mixes.mixes.len() && self.mixes.mixes[i].name != name {
            self.mixes.rename(i, name);
            self.edited();
        }
    }

    /// Keeps a mix's notes as one undoable step, and saves them.
    pub fn note(&mut self, i: usize, text: &str) {
        if i < self.mixes.mixes.len() && self.mixes.mixes[i].notes != text {
            self.mixes.edit(i, |m| m.notes = text.into());
            self.edited();
        }
    }

    /// Keeps the artist typed on the export sheet, for this export and the next.
    pub fn artist(&mut self, name: &str) {
        if let Some(sh) = self.sheet.as_mut() {
            sh.options.artist = name.into();
        }
        export::remember_artist(name);
    }

    /// Changes a line of points as one undoable step: the tempo, or the amount of an effect clip of the open mix.
    /// Takes point `k` off a line; the tempo keeps its last point.
    fn remove_point(&mut self, l: u16, c: u16, k: u16) {
        self.point = None;
        if self.edit_line(l, c, |line| {
            if usize::from(k) < line.len() && (l != TEMPO || line.len() > 1) {
                line.remove(usize::from(k));
            }
        }) {
            self.edited();
        }
    }

    fn edit_line(&mut self, l: u16, c: u16, f: impl FnOnce(&mut Vec<Point>)) -> bool {
        let Some(i) = self.open.filter(|&i| i < self.mixes.mixes.len()) else { return false };
        if l == TEMPO {
            let mut line = self.mixes.mixes[i].tempo.clone();
            f(&mut line);
            if line.is_empty() || line == self.mixes.mixes[i].tempo {
                return false;
            }
            self.mixes.set_tempo(i, line);
            return true;
        }
        let at = At { mix: i, lane: usize::from(l), clip: usize::from(c) };
        if let Some(Clip::Song(_)) = self.clip(at) {
            let line = self.line_shown();
            return self.mixes.edit_song(at, |c| f(line.of_mut(c)));
        }
        self.mixes.edit_effect(at, |e| f(&mut e.amount))
    }

    /// Pans the timeline so the play head is in sight, a bar in from its edge.
    fn keep_head_seen(&mut self) {
        let bars = f64::from(self.timeline.w / self.zoom.max(1.0));
        if self.play_head < self.pan || self.play_head > self.pan + bars - 1.0 {
            self.pan = (self.play_head - 1.0).max(0.0);
        }
    }

    fn line_shown(&self) -> Line {
        LINES[usize::from(self.line) % LINES.len()].0
    }

    /// The chosen clip's line shown, with the values at its bottom and top.
    fn line_now(&self) -> Option<(Vec<Point>, (f32, f32))> {
        match self.clip(self.chosen?)? {
            Clip::Song(c) => {
                let line = self.line_shown();
                let (lo, hi, _) = line.range();
                Some((line.of(c).to_vec(), (lo, hi)))
            }
            Clip::Effect(e) => Some((e.amount.clone(), (0.0, 1.0))),
            Clip::Sample(_) => None,
        }
    }

    /// A bar put on the grid chosen.
    fn snapped(&self, bar: f64) -> f64 {
        let g = GRIDS[usize::from(self.grid) % GRIDS.len()].0;
        (if g > 0.0 { (bar / g).round() * g } else { bar }).max(0.0)
    }

    /// The song another lane plays most while the clip at `a` plays: what a mashup's part is fitted against.
    fn base_of(&self, a: At) -> Option<(At, &SongClip)> {
        let m = self.mixes.mixes.get(a.mix)?;
        let Some(Clip::Song(me)) = self.clip(a) else { return None };
        let (from, to) = (me.at, me.at + check::clip_bars(m, me, map_of(&me.path).as_deref()));
        let mut best: Option<(f64, At, &SongClip)> = None;
        for (l, lane) in m.lanes.iter().enumerate().filter(|(l, _)| *l != a.lane) {
            for (c, clip) in lane.clips.iter().enumerate() {
                if let Clip::Song(o) = clip {
                    let end = o.at + check::clip_bars(m, o, map_of(&o.path).as_deref());
                    let both = to.min(end) - from.max(o.at);
                    if both > 0.0 && best.is_none_or(|b| both > b.0) {
                        best = Some((both, At { mix: a.mix, lane: l, clip: c }, o));
                    }
                }
            }
        }
        best.map(|b| (b.1, b.2))
    }

    /// The other version of mix `i`: its copy, or the original it was copied from.
    fn partner(&self, i: usize) -> Option<usize> {
        let name = &self.mixes.mixes.get(i)?.name;
        let root = name.strip_suffix(" (copy)").unwrap_or(name);
        let want = if root.len() < name.len() { root.to_string() } else { format!("{name} (copy)") };
        self.mixes.mixes.iter().position(|m| m.name == want)
    }

    fn curve(&self, l: u16, c: u16) -> Option<Curve> {
        self.curves.iter().find(|v| v.l == l && v.c == c).copied()
    }

    fn edited(&mut self) {
        self.rev += 1;
        if !cfg!(test) {
            let all = self.mixes.clone();
            let _ = std::thread::Builder::new().name("mix-save".into()).spawn(move || mx::save(&all));
        }
    }

    pub(super) fn refresh(&mut self) {
        if !self.loaded {
            self.loaded = true;
            if !cfg!(test) {
                let into = self.coming.clone();
                let _ = std::thread::Builder::new().name("mix-load".into()).spawn(move || {
                    let got = mx::load();
                    if let Ok(mut c) = into.lock() {
                        *c = Some(got);
                    }
                });
            }
        }
        if let Some(got) = self.coming.lock().ok().and_then(|mut c| c.take()) {
            if self.mixes.mixes.is_empty() {
                self.mixes = got;
            }
            self.rev += 1;
        }
        if self.seen_rev == self.rev {
            return;
        }
        self.seen_rev = self.rev;
        self.facts =
            self.mixes.mixes.iter().map(|m| Facts { seconds: m.seconds(mix_bars(m)), songs: songs_in(m) }).collect();
        self.open = self.open.filter(|&i| i < self.mixes.mixes.len());
        self.flags = self.mix().map(|m| check::check(m, &Kept)).unwrap_or_default();
        if let (Some(a), Some(m)) = (self.chosen, self.mix())
            && m.lanes.get(a.lane).is_none_or(|l| a.clip >= l.clips.len())
        {
            self.chosen = None;
        }
    }

    fn opened(&mut self, i: usize, why: &str, t0: Instant) {
        if i >= self.mixes.mixes.len() {
            return;
        }
        if self.open != Some(i) {
            self.asked_for = None;
        }
        self.open = Some(i);
        self.chosen = None;
        self.chosen_lane = 0;
        self.pan = 0.0;
        self.fit = true;
        self.play_head = 0.0;
        self.mashing = false;
        self.rev += 1;
        self.refresh();
        let f = self.facts.get(i).cloned().unwrap_or_default();
        crate::log::note(&format!(
            "Prepare mix \"{}\" {why}: {} songs, {}, {:.1} ms",
            self.mixes.mixes[i].name,
            f.songs,
            clock(f.seconds),
            t0.elapsed().as_secs_f64() * 1e3
        ));
    }

    fn add_made(&mut self, mix: Mix, reasons: Vec<String>, t0: Instant) {
        let i = self.mixes.add(mix);
        self.reasons = reasons;
        self.edited();
        self.opened(i, "made", t0);
    }

    fn picked<'a>(&self, pool: &'a [crate::prepare::set::Pick]) -> Vec<&'a crate::prepare::set::Pick> {
        self.picks.iter().filter_map(|&k| pool.get(k)).collect()
    }

    fn clip(&self, a: At) -> Option<&Clip> {
        self.mixes.mixes.get(a.mix)?.lanes.get(a.lane)?.clips.get(a.clip)
    }

    fn op(&mut self, o: Op) {
        let Some(a) = self.chosen else { return };
        let ph = self.play_head;
        let line = self.line_shown();
        let (lo, hi, _) = line.range();
        let copied = self.copied.clone();
        let m = |f: &mut Mixes| match o {
            Op::Stem(b) => f.edit_song(a, |c| c.stems ^= b),
            Op::Gain(d) => {
                f.edit_song(a, |c| c.gain_db = (c.gain_db + f32::from(d)).clamp(-30.0, 12.0))
                    || f.edit_sample(a, |c| c.gain_db = (c.gain_db + f32::from(d)).clamp(-30.0, 12.0))
            }
            Op::FadeIn(d) => f.edit_song(a, |c| c.fade_in.bars = (c.fade_in.bars + f64::from(d)).clamp(0.0, 32.0)),
            Op::FadeOut(d) => f.edit_song(a, |c| c.fade_out.bars = (c.fade_out.bars + f64::from(d)).clamp(0.0, 32.0)),
            Op::FadeShape(fade_in) => f.edit_song(a, |c| {
                let f = if fade_in { &mut c.fade_in } else { &mut c.fade_out };
                f.shape = next_shape(f.shape);
            }),
            Op::Matched => f.edit_song(a, |c| c.matched = !c.matched),
            Op::KeyLock => f.edit_song(a, |c| c.key_lock = !c.key_lock),
            Op::Shift(d) => f.edit_song(a, |c| c.shift = (c.shift + d).clamp(-12, 12)),
            Op::Eq(b) => f.edit_song(a, |c| {
                let band = &mut c.eq[usize::from(b.min(2))];
                *band = if band.is_empty() {
                    vec![Point { bar: 0.0, value: -6.0, shape: Shape::Step }]
                } else {
                    Vec::new()
                };
            }),
            Op::Filter(k) => f.edit_song(a, |c| {
                let p = |bar: f64, value: f32| Point { bar, value, shape: Shape::Curve };
                c.filter = match k {
                    1 => vec![p(0.0, -0.8), p(8.0, 0.0)],
                    2 => vec![p(0.0, 0.0), p(8.0, 0.8)],
                    _ => Vec::new(),
                };
            }),
            Op::Loops(d) => f.edit_song(a, |c| c.loops = (c.loops as i32 + i32::from(d)).clamp(0, 64) as u32),
            Op::Reverse => f.edit_song(a, |c| c.reverse = !c.reverse),
            Op::Nudge(d) => {
                f.nudge(a, f64::from(d) / 64.0);
                true
            }
            Op::Split => f.split(a, ph),
            Op::Remove => {
                f.remove_clip(a);
                true
            }
            Op::Effect(k) => f.edit_effect(a, |c| c.effect = EFFECTS[usize::from(k) % EFFECTS.len()]),
            Op::Bars(d) => f.edit_effect(a, |c| c.bars = (c.bars + f64::from(d)).clamp(0.25, 64.0)),
            Op::Amount(d) => f.edit_effect(a, |c| {
                for pt in &mut c.amount {
                    pt.value = (pt.value + f32::from(d) * 0.1).clamp(0.0, 1.0);
                }
            }),
            Op::Beats(d) => f.edit_effect(a, |c| {
                c.beats = if d > 0 { (c.beats * 2.0).min(8.0) } else { (c.beats * 0.5).max(0.125) };
            }),
            Op::Feedback(d) => f.edit_effect(a, |c| c.feedback = (c.feedback + f32::from(d) * 0.1).clamp(0.0, 0.95)),
            Op::Pitch(d) => f.edit_sample(a, |c| c.pitch = (c.pitch + f32::from(d)).clamp(-24.0, 24.0)),
            Op::Every(d) => f.edit_sample(a, |c| {
                c.every = if d > 0 {
                    (c.every * 2.0).clamp(1.0, 16.0)
                } else if c.every <= 1.0 {
                    0.0
                } else {
                    c.every * 0.5
                };
            }),
            Op::Times(d) => f.edit_sample(a, |c| c.times = (c.times as i32 + i32::from(d)).clamp(1, 256) as u32),
            Op::LineShape => {
                f.edit_song(a, |c| next_shapes(line.of_mut(c))) || f.edit_effect(a, |e| next_shapes(&mut e.amount))
            }
            Op::Clear => f.edit_song(a, |c| line.of_mut(c).clear()) || f.edit_effect(a, |e| e.amount.clear()),
            Op::Paste => match copied {
                Some((pts, from)) => {
                    f.edit_song(a, |c| *line.of_mut(c) = rescaled(&pts, from, (lo, hi)))
                        || f.edit_effect(a, |e| e.amount = rescaled(&pts, from, (0.0, 1.0)))
                }
                None => false,
            },
            Op::AddAct(k) => f.edit_song(a, |c| c.act(ph - c.at, ACTS[usize::from(k) % ACTS.len()].1)),
            Op::RemoveAct(k) => f.edit_song(a, |c| {
                if usize::from(k) < c.actions.len() {
                    c.actions.remove(usize::from(k));
                }
            }),
            Op::StemLevel(n, d) => f.edit_song(a, |c| {
                let v = (c.auto(Control::Stem(n), 0.0) + f32::from(d) * 0.1).clamp(0.0, 2.0);
                *c.auto_mut(Control::Stem(n)) = vec![Point { bar: 0.0, value: v, shape: Shape::Step }];
            }),
        };
        if m(&mut self.mixes) {
            if o == Op::Remove {
                self.chosen = None;
            }
            self.edited();
        }
    }
}

impl Prepare {
    pub(super) fn mix_press(&mut self, s: &mut State, m: Mx) {
        self.mix.refresh();
        let t0 = Instant::now();
        let x = &mut self.mix;
        let open = x.open;
        match m {
            Mx::List | Mx::Timeline | Mx::Sheet => {}
            Mx::Open(i) => {
                x.menu = None;
                x.reasons.clear();
                x.opened(usize::from(i), "opened", t0);
            }
            Mx::Back => {
                x.open = None;
                x.asked_for = None;
                x.panel = false;
                x.menu = None;
            }
            Mx::FromSet => {
                let Some(st) = self.sets.sets.get(self.open).cloned() else {
                    s.toast =
                        Some(("Make a set in SETS first: a ready mix is built from a set".into(), crate::clock::now()));
                    return;
                };
                if st.songs.is_empty() {
                    s.toast = Some((format!("The set {} has no songs yet", st.name), crate::clock::now()));
                    return;
                }
                let o = SetOptions { length: x.length, adventurous: x.adventure, seed: x.seed };
                let (mut mix, reasons) = build::from_set(&st, &self.pool, o);
                if let Some(&(tp, _)) = TEMPLATES.get(usize::from(x.blend).wrapping_sub(1)) {
                    mash::apply(&mut mix, tp);
                }
                x.add_made(mix, reasons, t0);
            }
            Mx::Length => x.length = if x.length == Length::Whole { Length::Strongest } else { Length::Whole },
            Mx::Adventure(d) => x.adventure = (x.adventure + f32::from(d) * 0.1).clamp(0.0, 1.0),
            Mx::Mashup => {
                x.mashing = !x.mashing;
                x.proposals.clear();
            }
            Mx::Pick(k) => {
                let k = usize::from(k);
                // The pool is made again as the library and the maps change: a pick past its end is gone.
                x.picks.retain(|&p| p < self.pool.len());
                if let Some(at) = x.picks.iter().position(|&p| p == k) {
                    x.picks.remove(at);
                } else {
                    x.picks.push(k);
                }
                x.proposals.clear();
                x.partners = x.picks.first().map(|&f| build::partners(f, &self.pool, 6)).unwrap_or_default();
            }
            Mx::FindMashups => {
                let songs = x.picked(&self.pool);
                x.proposals = build::mashups(&songs, x.seed);
                if x.proposals.is_empty() {
                    s.toast = Some((
                        "These songs give no mashup: no clean voice or no bars to lay it on".into(),
                        crate::clock::now(),
                    ));
                }
            }
            Mx::Proposal(n) => {
                if let Some(pr) = x.proposals.get(usize::from(n)).cloned() {
                    x.add_made(pr.mix, pr.reasons, t0);
                }
            }
            Mx::IntroEdit | Mx::OutroEdit | Mx::LoopEdit | Mx::Transition => {
                let songs = x.picked(&self.pool);
                let made = match (m, songs.as_slice()) {
                    (Mx::IntroEdit, [a, ..]) => {
                        build::intro_edit(a, 16).map(|m| (m, vec!["Sixteen bars of drums before the song".into()]))
                    }
                    (Mx::OutroEdit, [a, ..]) => {
                        build::outro_edit(a, 16).map(|m| (m, vec!["Sixteen bars of drums after the song".into()]))
                    }
                    (Mx::LoopEdit, [a, ..]) => build::extend_loop(a, 16, 8, 4).map(|(m, why)| (m, vec![why])),
                    (Mx::Transition, [a, b, ..]) => {
                        build::transition(a, b, SetOptions { length: x.length, adventurous: x.adventure, seed: x.seed })
                    }
                    _ => None,
                };
                match made {
                    Some((mix, why)) => x.add_made(mix, why, t0),
                    None => {
                        s.toast = Some(("The song's map gives nothing to build that from".into(), crate::clock::now()))
                    }
                }
            }
            Mx::Undo => {
                if x.mixes.undo() {
                    x.edited();
                }
            }
            Mx::Redo => {
                if x.mixes.redo() {
                    x.edited();
                }
            }
            Mx::Rename => {
                if let Some(m) = open.and_then(|i| x.mixes.mixes.get(i)) {
                    s.name_buf = m.name.clone();
                    s.naming = Some(crate::state::Shelf::Recordings);
                    s.naming_mix = open;
                }
            }
            Mx::Artist => {
                if let (Some(sh), Some(_)) = (x.sheet.as_ref(), open) {
                    s.name_buf = sh.options.artist.clone();
                    s.naming = Some(crate::state::Shelf::Recordings);
                    s.naming_mix = open;
                    s.naming_artist = true;
                }
            }
            Mx::Notes => {
                if let Some(m) = open.and_then(|i| x.mixes.mixes.get(i)) {
                    s.name_buf = m.notes.clone();
                    s.naming = Some(crate::state::Shelf::Recordings);
                    s.naming_mix = open;
                    s.naming_note = true;
                }
            }
            Mx::Duplicate => {
                if let Some(i) = open {
                    let j = x.mixes.duplicate(i);
                    x.edited();
                    x.opened(j, "made", t0);
                }
            }
            Mx::Delete => {
                if let Some(i) = open
                    && x.sure.take() != Some(i)
                {
                    x.sure = Some(i);
                    crate::log::note("Prepare mix delete asked once: a second press deletes it");
                } else if let Some(i) = open {
                    x.mixes.delete(i);
                    x.open = None;
                    x.asked_for = None;
                    x.edited();
                }
            }
            Mx::Relink => {
                let n = x.mixes.relink(&self.pool);
                x.edited();
                s.toast = Some((format!("{n} clips found their moved songs"), crate::clock::now()));
            }
            Mx::NewSeed => {
                x.seed = x.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) >> 1;
                if let Some(i) = open {
                    let seed = x.seed;
                    x.mixes.edit(i, |m| m.seed = seed);
                    x.edited();
                }
            }
            Mx::Tempo(d) => {
                if let Some(i) = open {
                    // The whole line moves by the step, so a tempo curve keeps its shape.
                    let mut line = x.mixes.mixes[i].tempo.clone();
                    for q in &mut line {
                        q.value = (q.value + f32::from(d)).clamp(60.0, 200.0);
                    }
                    x.mixes.set_tempo(i, line);
                    x.edited();
                }
            }
            Mx::Rate => {
                if let Some(i) = open {
                    x.mixes.edit(i, |m| m.rate = if m.rate == 44100 { 48000 } else { 44100 });
                    x.edited();
                }
            }
            Mx::Panel => x.panel = !x.panel,
            Mx::Fold(k) => x.folded ^= 1 << (k % FOLDS.len() as u8),
            Mx::Snap => x.grid = (x.grid + 1) % GRIDS.len() as u8,
            Mx::Stems => x.stem_view = !x.stem_view,
            Mx::Fit => x.fit = true,
            Mx::Blend => x.blend = (x.blend + 1) % (TEMPLATES.len() as u8 + 1),
            Mx::Template(k) => {
                if let Some(i) = open {
                    x.mixes.edit(i, |m| mash::apply(m, TEMPLATES[usize::from(k) % TEMPLATES.len()].0));
                    x.edited();
                }
            }
            Mx::Ab => {
                if let Some(j) = open.and_then(|i| x.partner(i)) {
                    let (head, pan, zoom) = (x.play_head, x.pan, x.zoom);
                    let playing = x.preview.is_some() || x.heard.is_some();
                    if let Some((p, ..)) = x.preview.take() {
                        p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    if let Some((_, _, d)) = x.heard.take() {
                        s.stop_preview(d);
                    }
                    x.opened(j, "compared", t0);
                    (x.play_head, x.pan, x.zoom, x.fit) = (head, pan, zoom, false);
                    if playing && let Some(m) = x.mix().cloned() {
                        x.preview = Some((export::preview(m, Arc::new(Kept), head, PREVIEW_BARS), t0, head));
                    }
                }
            }
            Mx::AutoKey | Mx::AutoAlign => {
                let Some(a) = x.chosen else { return };
                let Some((_, base)) = x.base_of(a) else {
                    s.toast = Some(("Lay this song over another first".into(), crate::clock::now()));
                    return;
                };
                let base = base.clone();
                let Some(Clip::Song(me)) = x.clip(a).cloned() else { return };
                let (Some(bm), Some(mm)) = (map_of(&base.path), map_of(&me.path)) else {
                    s.toast = Some(("Both songs need their maps first".into(), crate::clock::now()));
                    return;
                };
                if m == Mx::AutoKey {
                    match mash::key_match(&mm, mx::shifted(bm.key, base.shift)) {
                        Some(k) => {
                            if x.mixes.edit_song(a, |c| c.shift = k) {
                                x.edited();
                            }
                        }
                        None => s.toast = Some(("A key is not known yet".into(), crate::clock::now())),
                    }
                } else {
                    let to = mash::align(&me, &mm, &base, &bm);
                    x.chosen = Some(x.mixes.move_clip(a, a.lane, to, true));
                    x.edited();
                }
            }
            Mx::Zoom(d) => x.zoom = (x.zoom * if d > 0 { 1.5 } else { 1.0 / 1.5 }).clamp(4.0, 400.0),
            Mx::Ruler => {
                let tl = x.timeline;
                x.play_head = (x.pan + f64::from((x.tap.0 - tl.x) / x.zoom)).max(0.0);
            }
            Mx::Clip(l, c) | Mx::Edge(l, c, _) => {
                if let Some(i) = open {
                    x.chosen = Some(At { mix: i, lane: usize::from(l), clip: usize::from(c) });
                    x.chosen_lane = usize::from(l);
                    x.panel = true;
                    x.menu = None;
                }
            }
            Mx::Lane(l) => {
                x.chosen_lane = usize::from(l);
                x.chosen = None;
            }
            Mx::Mute(l) => {
                if let Some(i) = open
                    && let Some(ln) = x.mixes.mixes[i].lanes.get(usize::from(l))
                {
                    let (g, mute) = (ln.gain_db, !ln.mute);
                    x.mixes.set_lane(i, usize::from(l), g, mute);
                    x.edited();
                }
            }
            Mx::LaneGain(l, d) => {
                if let Some(i) = open
                    && let Some(ln) = x.mixes.mixes[i].lanes.get(usize::from(l))
                {
                    let (g, mute) = ((ln.gain_db + f32::from(d)).clamp(-30.0, 12.0), ln.mute);
                    x.mixes.set_lane(i, usize::from(l), g, mute);
                    x.edited();
                }
            }
            Mx::AddLane => {
                if let Some(i) = open {
                    let n = x.mixes.mixes[i].lanes.len() + 1;
                    x.chosen_lane = x.mixes.add_lane(i, &format!("Lane {n}"));
                    x.edited();
                }
            }
            Mx::RemoveLane => {
                if let Some(i) = open
                    && x.mixes.mixes[i].lanes.len() > 1
                {
                    x.mixes.remove_lane(i, x.chosen_lane);
                    x.chosen_lane = 0;
                    x.chosen = None;
                    x.edited();
                }
            }
            Mx::AddMove(k) => {
                if let Some(i) = open {
                    let e = MOVES[usize::from(k) % MOVES.len()].0.clip(mx::snap(x.play_head), 4.0);
                    let lane = x.chosen_lane.min(x.mixes.mixes[i].lanes.len().saturating_sub(1));
                    x.chosen = Some(x.mixes.add_clip(i, lane, Clip::Effect(e)));
                    x.edited();
                }
            }
            Mx::AddMaster(k) => {
                if let Some(i) = open {
                    x.mixes.add_master(i, MOVES[usize::from(k) % MOVES.len()].0.clip(mx::snap(x.play_head), 4.0));
                    x.edited();
                }
            }
            Mx::RemoveMaster(k) => {
                if let Some(i) = open {
                    x.mixes.remove_master(i, usize::from(k));
                    x.edited();
                }
            }
            Mx::AddFile => {
                let into = crate::store::dir().map(|d| d.join("mix-samples"));
                match into {
                    _ if open.is_none() || x.choosing.is_some() => {}
                    None => crate::log::note("Prepare mix sample file not asked: the app has no folder to keep it in"),
                    Some(into) => {
                        x.choosing = Some(t0);
                        x.asked_for = open;
                        crate::log::note("Prepare mix sample file asked of the chooser");
                        if !cfg!(test) {
                            let slot = x.file.clone();
                            let _ = std::thread::Builder::new().name("mix-choose".into()).spawn(move || {
                                let got = crate::choose::sound(&into);
                                if let Ok(mut c) = slot.lock() {
                                    *c = Some(got);
                                }
                            });
                        }
                    }
                }
            }
            Mx::AddSample(n) => {
                if let Some(i) = open {
                    let c = SampleClip {
                        sound: Sound::Kit(0, usize::from(n)),
                        at: mx::snap(x.play_head),
                        gain_db: -6.0,
                        pitch: 0.0,
                        every: 4.0,
                        times: 4,
                    };
                    let lane = x.chosen_lane.min(x.mixes.mixes[i].lanes.len().saturating_sub(1));
                    x.chosen = Some(x.mixes.add_clip(i, lane, Clip::Sample(c)));
                    x.edited();
                }
            }
            Mx::Marker => {
                if let Some(i) = open {
                    let n = x.mixes.mixes[i].markers.len() + 1;
                    x.mixes.add_marker(i, mx::snap(x.play_head), &format!("Marker {n}"));
                    x.edited();
                }
            }
            Mx::RemoveMarker(k) => {
                if let Some(i) = open {
                    x.mixes.remove_marker(i, usize::from(k));
                    x.edited();
                }
            }
            Mx::Op(o) => {
                x.menu = None;
                x.op(o);
            }
            Mx::Preview => {
                if let Some(m) = x.mix().cloned() {
                    x.preview = Some((export::preview(m, Arc::new(Kept), x.play_head, PREVIEW_BARS), t0, x.play_head));
                }
            }
            Mx::Stop => {
                if let Some((p, ..)) = x.preview.take() {
                    p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some((_, _, d)) = x.heard.take() {
                    s.stop_preview(d);
                }
            }
            Mx::Decks => {
                if let Some(m) = x.mix().cloned() {
                    s.play_ready_mix(m);
                }
            }
            Mx::Export => {
                if x.mix().is_some() {
                    let copy = Arc::default();
                    x.sheet = Some(Sheet {
                        options: Options {
                            format: crate::settings::format_of(&s.settings, Opt::MixFormat),
                            ..Options::new(export::default_dir())
                        },
                        job: None,
                        started: None,
                        said: None,
                        made: Vec::new(),
                        copy,
                        scroll: 0.0,
                        folders: folders(),
                    });
                }
            }
            Mx::CloseSheet => {
                if x.sheet.as_ref().is_none_or(|sh| sh.job.is_none()) {
                    x.sheet = None;
                }
            }
            Mx::CloseMenu => {
                x.menu = None;
                x.row_menu = None;
                x.sure = None;
            }
            Mx::Curve(l, c) => {
                if let Some(cv) = x.curve(l, c) {
                    let (bar, v) = cv.at(x.tap, x.pan, x.zoom, x.timeline.x);
                    if x.edit_line(l, c, |line| {
                        mx::put_point(line, bar, v);
                    }) {
                        x.edited();
                    }
                }
            }
            // A second tap on the same point soon after the first takes it away, as a hold does.
            Mx::Pt(l, c, k) => {
                let now = Instant::now();
                let again =
                    x.point_tap.is_some_and(|(q, at)| q == (l, c, k) && now.duration_since(at).as_millis() < 400);
                x.point_tap = if again { None } else { Some(((l, c, k), now)) };
                if again {
                    x.remove_point(l, c, k);
                }
            }
            Mx::Line(n) => x.line = n % LINES.len() as u8,
            Mx::Copy => x.copied = x.line_now().or(x.copied.take()),
            Mx::Head(d) => {
                x.play_head = if d == 0 { 0.0 } else { (x.play_head.floor() + f64::from(d)).max(0.0) };
                x.keep_head_seen();
            }
            Mx::Act(k) => {
                if let Some(Clip::Song(c)) = x.chosen.and_then(|a| x.clip(a))
                    && let Some(act) = c.actions.get(usize::from(k))
                {
                    x.play_head = c.at + act.bar;
                    x.keep_head_seen();
                }
            }
            Mx::Mend(k) => {
                if let (Some(i), Some(fl)) = (open, x.flags.get(usize::from(k)).cloned())
                    && check::mend(&mut x.mixes, i, &fl)
                {
                    x.edited();
                    crate::log::note(&format!("Prepare mix mended: {} ({})", fl.what, fl.fix));
                }
            }
            Mx::RowDo(k, what) => {
                let at_menu = x.row_menu.take();
                let k = usize::from(k);
                if k < x.mixes.mixes.len() {
                    match what {
                        0 => {
                            s.name_buf = x.mixes.mixes[k].name.clone();
                            s.naming = Some(crate::state::Shelf::Recordings);
                            s.naming_mix = Some(k);
                        }
                        1 => {
                            x.mixes.duplicate(k);
                            x.edited();
                        }
                        _ if x.sure.take() != Some(k) => {
                            x.sure = Some(k);
                            x.row_menu = at_menu;
                            crate::log::note("Prepare mix delete asked once: a second press deletes it");
                        }
                        _ => {
                            let name = x.mixes.mixes[k].name.clone();
                            x.mixes.delete(k);
                            x.asked_for = None;
                            x.open = x.open.and_then(|o| match o.cmp(&k) {
                                std::cmp::Ordering::Less => Some(o),
                                std::cmp::Ordering::Equal => None,
                                std::cmp::Ordering::Greater => Some(o - 1),
                            });
                            x.edited();
                            s.toast = Some((format!("Deleted {name}: UNDO brings it back"), crate::clock::now()));
                        }
                    }
                }
            }
            Mx::Go => {
                if let (Some(m), Some(sh)) = (x.mix().cloned(), x.sheet.as_mut())
                    && sh.job.is_none()
                {
                    export::remember_dir(&sh.options.dir);
                    sh.said = None;
                    sh.started = Some(t0);
                    sh.job = Some(export::start(m, Arc::new(Kept), sh.options.clone()));
                }
            }
            Mx::Cancel => {
                if let Some(j) = x.sheet.as_ref().and_then(|sh| sh.job.as_ref()) {
                    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Mx::SaveCopy => {
                if let Some(sh) = &x.sheet
                    && let Some(f) = sh.made.first().cloned()
                {
                    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let back = sh.copy.clone();
                    let _ = std::thread::Builder::new().name("mix-copy".into()).spawn(move || {
                        let got = crate::choose::save(&f, &name);
                        if let Ok(mut b) = back.lock() {
                            *b = Some(got);
                        }
                    });
                }
            }
            _ => {
                if let Some(sh) = &mut x.sheet {
                    let o = &mut sh.options;
                    match m {
                        Mx::SampleRate(k) => o.rate = [None, Some(44100), Some(48000), Some(96000)][usize::from(k) % 4],
                        Mx::Loudness(k) => o.lufs = [Some(SHARE_LUFS), Some(CLUB_LUFS), None][usize::from(k) % 3],
                        Mx::Limiter => o.limiter = !o.limiter,
                        Mx::Ceiling => o.ceiling_db = if o.ceiling_db < -0.5 { -0.3 } else { -1.0 },
                        Mx::Whole(k) => {
                            let ph = x.play_head;
                            let end = x.mixes.mixes.get(open.unwrap_or(0)).map_or(ph, mix_bars);
                            o.part = match k {
                                1 => Part::Lanes,
                                2 => Part::Range(ph, end.max(ph + 1.0)),
                                _ => Part::Whole,
                            };
                        }
                        Mx::Folder(k) => {
                            if let Some(d) = sh.folders.get(usize::from(k)) {
                                o.dir = d.clone();
                            }
                        }
                        Mx::Named => {
                            o.pattern = if o.pattern == "{name}" { "{name} {date}".into() } else { "{name}".into() }
                        }
                        Mx::Exists(k) => o.exists = [Exists::Number, Exists::Replace, Exists::Stop][usize::from(k) % 3],
                        Mx::Cover => o.cover = !o.cover,
                        Mx::TrackList => o.track_list = !o.track_list,
                        _ => {}
                    }
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn mix_panel(&self) -> bool {
        self.mix.panel
    }

    /// A finger held on a clip, or a right click: its menu.
    pub(super) fn mix_hold(&mut self, m: Mx, at: (f32, f32)) {
        if let (Mx::Clip(l, c), Some(i)) = (m, self.mix.open) {
            let a = At { mix: i, lane: usize::from(l), clip: usize::from(c) };
            self.mix.chosen = Some(a);
            self.mix.grab = None;
            self.mix.menu = Some((a, at));
        } else if let Mx::Pt(l, c, k) = m {
            self.mix.remove_point(l, c, k);
        } else if let Mx::Open(k) = m
            && usize::from(k) < self.mix.mixes.mixes.len()
        {
            self.mix.grab = None;
            self.mix.row_menu = Some((usize::from(k), at));
        }
    }

    pub(super) fn mix_drag(&mut self, m: Mx, px: f32, y: f32, delta: (f32, f32)) {
        let x = &mut self.mix;
        if x.pinch.is_some() {
            return;
        }
        match m {
            Mx::Pt(l, c, k) => {
                if let Some(cv) = x.curve(l, c) {
                    let (bar, v) = cv.at((px, y), x.pan, x.zoom, x.timeline.x);
                    x.point = Some((l, c, k, mx::snap(bar.max(0.0)), v));
                }
            }
            Mx::Clip(l, c) | Mx::Edge(l, c, _) if x.open.is_some() && x.menu.is_none() => {
                let what = match m {
                    Mx::Edge(_, _, false) => 1,
                    Mx::Edge(_, _, true) => 2,
                    _ => 0,
                };
                let at = At { mix: x.open.unwrap_or(0), lane: usize::from(l), clip: usize::from(c) };
                let g = x.grab.get_or_insert(Grab { at, what, bars: 0.0, lane: at.lane });
                g.bars += f64::from(delta.0 / x.zoom);
                if what == 0 {
                    g.lane = x.lanes_at.iter().position(|r| y >= r.y && y < r.y + r.h).unwrap_or(g.lane);
                }
            }
            Mx::Ruler => x.play_head = (x.pan + f64::from((px - x.timeline.x) / x.zoom)).max(0.0),
            Mx::Timeline | Mx::Lane(_) => {
                x.pan = (x.pan - f64::from(delta.0 / x.zoom)).max(0.0);
                x.lane_scroll = (x.lane_scroll - delta.1).max(0.0);
            }
            Mx::List | Mx::Open(_) | Mx::Pick(_) | Mx::Proposal(_) => {
                x.list_scroll = (x.list_scroll - delta.1).max(0.0)
            }
            Mx::Sheet | Mx::Folder(_) => {
                if let Some(sh) = &mut x.sheet {
                    sh.scroll = (sh.scroll - delta.1).max(0.0);
                }
            }
            _ => x.side_scroll = (x.side_scroll - delta.1).max(0.0),
        }
    }

    /// The finger lifted: a clip moved or trimmed is put down as one step to undo.
    pub(super) fn mix_release(&mut self) -> bool {
        let x = &mut self.mix;
        x.pinch = None;
        if let Some((l, c, k, bar, v)) = x.point.take() {
            if x.edit_line(l, c, |line| {
                mx::move_point(line, usize::from(k), bar, v);
            }) {
                x.edited();
            }
            return true;
        }
        let Some(g) = x.grab.take() else { return false };
        if g.bars.abs() < 1.0 / 32.0 && g.lane == g.at.lane {
            return false;
        }
        let whole = g.bars.round() as i64;
        let Some(tempo) = x.mixes.mixes.get(g.at.mix).cloned() else { return false };
        let done = match (g.what, x.clip(g.at).cloned()) {
            (0, Some(c)) => {
                let to = x.snapped(c.at() + g.bars);
                x.chosen = Some(x.mixes.move_clip(g.at, g.lane, to, true));
                true
            }
            (w, Some(Clip::Song(_))) => x.mixes.edit_song(g.at, |c| match (&mut c.span, w) {
                (Span::Bars(a, b), 1) => {
                    let na = (i64::from(*a) + whole).clamp(0, i64::from(*b) - 1) as u32;
                    c.at += f64::from(na) - f64::from(*a);
                    *a = na;
                }
                (Span::Bars(a, b), _) => *b = (i64::from(*b) + whole).max(i64::from(*a) + 1) as u32,
                (Span::Seconds(a, b), w) => {
                    let (na, nb, at) = trim_seconds(&tempo, c.at, *a, *b, g.bars, w == 1);
                    (*a, *b, c.at) = (na, nb, at);
                }
            }),
            (1, Some(Clip::Effect(_))) => x.mixes.edit_effect(g.at, |c| {
                let d = mx::snap(g.bars).min(c.bars - 0.25);
                c.at += d;
                c.bars -= d;
            }),
            (_, Some(Clip::Effect(_))) => x.mixes.edit_effect(g.at, |c| c.bars = mx::snap(c.bars + g.bars).max(0.25)),
            (_, Some(Clip::Sample(_))) => x.mixes.edit_sample(g.at, |c| {
                let per = (f64::from(c.every) / 4.0).max(0.25);
                c.times = ((f64::from(c.times) + g.bars / per).round() as i64).clamp(1, 256) as u32;
            }),
            _ => false,
        };
        if done {
            x.edited();
        }
        true
    }

    /// Ctrl and the wheel, or a pinch, zoom the timeline around the finger; the wheel alone moves along it.
    pub(super) fn mix_wheel(&mut self, x0: f32, y: f32, dy: f32, ctrl: bool) -> bool {
        let x = &mut self.mix;
        let tl = x.timeline;
        if let Some(sh) = &mut x.sheet {
            sh.scroll = (sh.scroll - dy).max(0.0);
            return true;
        }
        if x.open.is_none() || !tl.hit(x0, y) {
            if x.sheet.is_some() || x.open.is_none() {
                x.list_scroll = (x.list_scroll - dy).max(0.0);
                if let Some(sh) = &mut x.sheet {
                    sh.scroll = (sh.scroll - dy).max(0.0);
                }
                return true;
            }
            x.side_scroll = (x.side_scroll - dy).max(0.0);
            return true;
        }
        if ctrl {
            x.zoom_at(x0, (dy / 120.0).exp2());
        } else {
            x.pan = (x.pan - f64::from(dy / x.zoom)).max(0.0);
        }
        true
    }

    pub(super) fn mix_pinch(&mut self, x0: f32, gap: Option<f32>, by: f32) {
        let x = &mut self.mix;
        match gap {
            Some(g) => {
                x.grab = None;
                let (g0, z0) = *x.pinch.get_or_insert((g, x.zoom));
                let want = z0 * g / g0.max(1.0);
                x.zoom_at(x0, want / x.zoom);
            }
            None => x.zoom_at(x0, 1.0 + by),
        }
    }

    pub(super) fn mix_tick(&mut self, s: &mut State) {
        let x = &mut self.mix;
        if let Some(got) = x.file.lock().ok().and_then(|mut c| c.take()) {
            let ms = x.choosing.take().map_or(0.0, |t0| t0.elapsed().as_secs_f64() * 1e3);
            match (got, x.open.filter(|&i| x.asked_for.take() == Some(i))) {
                (Ok(Some(path)), Some(i)) if i < x.mixes.mixes.len() => {
                    let c = SampleClip {
                        sound: Sound::File(path.to_string_lossy().into_owned()),
                        at: mx::snap(x.play_head),
                        gain_db: -6.0,
                        pitch: 0.0,
                        every: 0.0,
                        times: 1,
                    };
                    let lane = x.chosen_lane.min(x.mixes.mixes[i].lanes.len().saturating_sub(1));
                    x.chosen = Some(x.mixes.add_clip(i, lane, Clip::Sample(c)));
                    x.edited();
                    crate::log::note(&format!(
                        "Prepare mix sample file {} laid on lane {lane}, {ms:.0} ms after asking",
                        path.display()
                    ));
                }
                (Ok(Some(_)), _) => crate::log::note("Prepare mix sample file came after its mix was shut: not laid"),
                (Ok(None), _) => crate::log::note(&format!(
                    "Prepare mix sample file not chosen: the chooser was closed after {ms:.0} ms"
                )),
                (Err(e), _) => {
                    crate::log::note(&format!("Prepare mix sample file could not be chosen: {e}"));
                    s.toast = Some((format!("The sound file could not be opened: {e}"), crate::clock::now()));
                }
            }
        }
        if let Some((job, t0, from)) = &x.preview
            && let Some(got) = job.take()
        {
            let (t0, from) = (*t0, *from);
            x.preview = None;
            match got {
                Ok(paths) if !paths.is_empty() => {
                    let bytes = std::fs::metadata(&paths[0]).map_or(0, |m| m.len());
                    crate::log::note(&format!(
                        "Prepare mix previewed: {PREVIEW_BARS} bars from bar {from:.1}, rendered in {:.0} ms, {bytes} bytes at {}",
                        t0.elapsed().as_secs_f64() * 1e3,
                        paths[0].display()
                    ));
                    match s.play_file(&paths[0], "Mix preview") {
                        Some(d) => x.heard = Some((Instant::now(), from, d)),
                        None => {
                            s.toast = Some((
                                "Both decks are playing: the preview waits for a free deck".into(),
                                crate::clock::now(),
                            ));
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => s.toast = Some((e, crate::clock::now())),
            }
        }
        if let Some((t0, from, _)) = x.heard {
            match x.mixes.mixes.get(x.open.unwrap_or(usize::MAX)) {
                Some(m) => {
                    let bar = m.bar_at(m.seconds(from) + t0.elapsed().as_secs_f64());
                    if bar > from + PREVIEW_BARS {
                        x.heard = None;
                    } else {
                        x.play_head = bar;
                    }
                }
                // With the mix shut no play head is drawn, and a watch left on would ask for frames for ever.
                None => x.heard = None,
            }
        }
        if let Some(sh) = &mut x.sheet {
            if let Some(job) = &sh.job
                && let Some(got) = job.take()
            {
                sh.job = None;
                let open_name = x.open.and_then(|i| x.mixes.mixes.get(i)).map(|m| m.name.clone()).unwrap_or_default();
                let facts = x.open.and_then(|i| x.facts.get(i).cloned()).unwrap_or_default();
                let ms = sh.started.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1e3);
                match got {
                    Ok(paths) => {
                        let bytes: u64 = paths.iter().map(|p| std::fs::metadata(p).map_or(0, |m| m.len())).sum();
                        let place = sh.options.dir.display().to_string();
                        let names: Vec<String> = paths
                            .iter()
                            .filter_map(|p| p.file_name())
                            .map(|n| n.to_string_lossy().into_owned())
                            .collect();
                        crate::log::note(&format!(
                            "Prepare mix \"{open_name}\" exported: {} songs, {}, {} files, {bytes} bytes in {ms:.0} ms to {place}",
                            facts.songs,
                            clock(facts.seconds),
                            paths.len()
                        ));
                        if let Some(p) = paths.first() {
                            x.rendered.insert(open_name.clone(), (p.clone(), bytes));
                        }
                        sh.said = Some(Ok(format!("Saved {} in {place}, {}", names.join(", "), size_words(bytes))));
                        sh.made = paths;
                    }
                    Err(e) => {
                        crate::log::note(&format!(
                            "Prepare mix \"{open_name}\" export failed after {ms:.0} ms to {}: {e}",
                            sh.options.dir.display()
                        ));
                        sh.said = Some(Err(e));
                    }
                }
            }
            if let Some(got) = sh.copy.lock().ok().and_then(|mut c| c.take()) {
                s.toast = Some((
                    match got {
                        Ok(true) => "A copy is saved where you chose".into(),
                        Ok(false) => "No copy made: the chooser was closed".into(),
                        Err(e) => e,
                    },
                    crate::clock::now(),
                ));
            }
        }
    }
}

impl Mixer {
    /// Has the open export panel make `f`.
    pub(crate) fn sheet_format(&mut self, f: export::Format) {
        if let Some(sh) = &mut self.sheet {
            sh.options.format = f;
            sh.said = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn sheet_dir(&mut self, d: PathBuf) {
        if let Some(sh) = &mut self.sheet {
            sh.options.dir = d;
            sh.said = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn said(&self) -> Option<Result<String, String>> {
        self.sheet.as_ref()?.said.clone()
    }

    /// The export or preview running, if any, for a test to block on instead of watching the clock.
    #[cfg(test)]
    pub(crate) fn running(&self) -> Option<Arc<Job>> {
        self.sheet.as_ref().and_then(|sh| sh.job.clone()).or_else(|| self.preview.as_ref().map(|p| p.0.clone()))
    }

    #[cfg(test)]
    pub(crate) fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    #[cfg(test)]
    pub(crate) fn zoom_now(&self) -> f32 {
        self.zoom
    }

    fn zoom_at(&mut self, x0: f32, by: f32) {
        let tl = self.timeline;
        let under = self.pan + f64::from((x0 - tl.x) / self.zoom);
        self.zoom = (self.zoom * by).clamp(4.0, 400.0);
        self.pan = (under - f64::from((x0 - tl.x) / self.zoom)).max(0.0);
    }
}

/// The folders an export may go to: the one kept, the music folder's DJ Sugar, downloads.
fn folders() -> Vec<PathBuf> {
    let mut v = vec![export::default_dir()];
    if let Some(m) = djsugar_engine::scan::default_music_dir() {
        v.push(m.join("DJ Sugar"));
    }
    if let Some(h) = std::env::var_os("HOME") {
        v.push(PathBuf::from(h).join("Downloads"));
    }
    v.dedup();
    v
}

impl Prepare {
    /// Draws the section in `r`, under the head.
    pub(super) fn mix_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.mix_tick(s);
        self.mix.refresh();
        let wide = r.w >= WIDE;
        self.mix.beside = wide;
        if self.mix.open.is_none() {
            self.mix_list(p, s, r);
        } else if wide {
            let list = Rect::new(r.x, r.y, 230.0, r.h);
            let side = Rect::new(r.x + r.w - 360.0, r.y, 360.0, r.h);
            self.mix_list(p, s, list);
            p.rect(list.x + list.w - 1.0, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
            p.rect(side.x, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
            self.editor(p, s, Rect::new(list.x + list.w, r.y, r.w - list.w - side.w, r.h));
            self.side(p, s, side);
        } else {
            // Beside the editor the panel takes its own width, so no button of the editor's lies under it.
            let pw = if self.mix.panel { (r.w * 0.5).clamp(300.0, 440.0).round() } else { 0.0 };
            self.editor(p, s, Rect::new(r.x, r.y, r.w - pw, r.h));
            if self.mix.panel {
                let head = TOUCH + 14.0;
                let sh = Rect::new(r.x + r.w - pw, r.y, pw, r.h);
                p.layer();
                p.glass(sh.x, sh.y, sh.w, sh.h, 12.0, theme::PANEL, theme::BORDER, 1.0);
                hit(s, sh, Target::Prepare(t(Mx::Sheet)));
                chip(p, s, Rect::new(sh.x + sh.w - 84.0, sh.y + 8.0, 76.0, TOUCH + 4.0), "CLOSE", false, t(Mx::Panel));
                self.side(p, s, Rect::new(sh.x, sh.y + head, sh.w, sh.h - head));
            }
        }
        if let Some((a, at)) = self.mix.menu {
            self.clip_menu(p, s, a, at, r);
        }
        if let Some((k, at)) = self.mix.row_menu {
            self.row_menu(p, s, k, at, r);
        }
        if self.mix.sheet.is_some() {
            self.export_sheet(p, s, r);
        }
    }

    fn mix_list(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        hit(s, r, Target::Prepare(t(Mx::List)));
        let narrow = r.w < 400.0;
        let x = &self.mix;
        let set_name = self.sets.sets.get(self.open).map(|st| st.name.clone());
        let mut f = Flow::new(r, 0.0, if narrow { GOOD } else { TOUCH + 8.0 });
        f.chip(p, s, "NEW MIX FROM A SET", false, Mx::FromSet);
        f.chip(p, s, "NEW MASHUP", x.mashing, Mx::Mashup);
        if !narrow || x.open.is_none() {
            f.chip(p, s, if x.length == Length::Whole { "WHOLE SONGS" } else { "STRONGEST PARTS" }, false, Mx::Length);
            let blend = TEMPLATES.get(usize::from(x.blend).wrapping_sub(1)).map_or("FADES: AS PLANNED", |t| t.1);
            f.chip(p, s, blend, x.blend > 0, Mx::Blend);
            let adv = format!("{:.0} %", x.adventure * 100.0);
            f.stepper(p, s, "ADVENTURE", &adv, Mx::Adventure(-1), Mx::Adventure(1));
        }
        f.line();
        if let Some(n) = &set_name
            && x.open.is_none()
        {
            f.text(p, SOFT, &format!("A new mix is built from the set {n}, with its joins and the songs' maps."));
        }
        let top = f.y + 4.0;
        let body = Rect::new(r.x, top, r.w, (r.y + r.h - top).max(0.0));
        if self.mix.mashing {
            return self.mash_picker(p, s, body);
        }
        let rows = self.mix.mixes.mixes.len();
        if rows == 0 {
            return empty(
                p,
                body,
                "Mixes",
                "No mix yet. Build one from a set in one press, or pick songs for a mashup: the voice of one over the music of another.",
            );
        }
        let rh = if narrow || r.w < WIDE { 64.0 } else { 56.0 };
        let most = (rows as f32 * rh - body.h + 8.0).max(0.0);
        self.mix.list_scroll = self.mix.list_scroll.min(most);
        for k in 0..rows {
            let y = body.y + k as f32 * rh - self.mix.list_scroll;
            if y < body.y - 0.5 {
                continue;
            }
            if y + rh > body.y + body.h + 0.5 {
                break;
            }
            let b = Rect::new(r.x + 8.0, y + 2.0, r.w - 16.0, rh - 4.0);
            let on = self.mix.open == Some(k);
            p.rect(b.x, b.y, b.w, b.h, 8.0, if on { fade(ACCENT, 0x30) } else { theme::PANEL });
            let m = &self.mix.mixes.mixes[k];
            let f = self.mix.facts.get(k).cloned().unwrap_or_default();
            let rendered = self.mix.rendered.get(&m.name).filter(|(p, _)| p.is_file());
            let state = match rendered {
                Some((_, bytes)) => format!("rendered, {}", size_words(*bytes)),
                None => "not rendered".into(),
            };
            // Wide rows show the mix's lanes in small, so mixes are told apart at a glance.
            let ow = if b.w >= 520.0 { (b.w * 0.34).min(320.0) } else { 0.0 };
            let tw = b.w - 24.0 - if ow > 0.0 { ow + 12.0 } else { 0.0 };
            p.text_in(b.x + 12.0, b.y + b.h * 0.5 - 3.0, tw, BODY, &m.name);
            let line = format!("{} songs, {}, {} lanes, {state}", f.songs, clock(f.seconds), m.lanes.len());
            p.text_in(b.x + 12.0, b.y + b.h * 0.5 + 13.0, tw, SOFT, &line);
            if ow > 0.0 && !m.lanes.is_empty() {
                let o = Rect::new(b.x + b.w - ow - 12.0, b.y + 8.0, ow, b.h - 16.0);
                p.rect(o.x, o.y, o.w, o.h, 4.0, theme::WELL);
                let total = mix_bars(m).max(1.0) as f32;
                let lh = ((o.h - 4.0) / m.lanes.len() as f32).min(10.0);
                for (l, lane) in m.lanes.iter().enumerate() {
                    for c in &lane.clips {
                        let x0 = o.x + 2.0 + (o.w - 4.0) * (c.at() as f32 / total).min(1.0);
                        let w = ((o.w - 4.0) * clip_bars(m, c) as f32 / total).max(2.0).min(o.x + o.w - 2.0 - x0);
                        let ink = match c {
                            Clip::Song(_) => LANE_COLOURS[l % LANE_COLOURS.len()],
                            Clip::Effect(_) => rgb(0x8e6bd8),
                            Clip::Sample(_) => rgb(0x3fae6a),
                        };
                        p.rect(x0, o.y + 2.0 + l as f32 * lh, w, (lh - 1.0).max(1.0), 1.5, fade(ink, 0xc0));
                    }
                }
            }
            hit(s, b, Target::Prepare(t(Mx::Open(k as u16))));
        }
    }

    fn mash_picker(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let x = &self.mix;
        let mut f = Flow::new(r, 0.0, TOUCH + 8.0);
        let n = x.picks.len();
        f.text(p, SOFT, &format!("{n} songs picked. Two or more: the voice of one over the music of another."));
        if n >= 2 {
            f.chip(p, s, "FIND MASHUPS", false, Mx::FindMashups);
            f.chip(p, s, "TRANSITION", false, Mx::Transition);
        }
        if n >= 1 {
            f.chip(p, s, "INTRO EDIT", false, Mx::IntroEdit);
            f.chip(p, s, "OUTRO EDIT", false, Mx::OutroEdit);
            f.chip(p, s, "EXTENDED LOOP", false, Mx::LoopEdit);
        }
        f.line();
        let mut y = f.y + 4.0;
        let bottom = r.y + r.h;
        for (k, pr) in x.proposals.iter().enumerate() {
            if y + 52.0 > bottom {
                break;
            }
            let b = Rect::new(r.x + 8.0, y, r.w - 16.0, 48.0);
            p.rect(b.x, b.y, b.w, b.h, 8.0, fade(ACCENT, 0x24));
            p.text_in(b.x + 10.0, b.y + 19.0, b.w - 20.0, BODY, &format!("{:.0}  {}", pr.score * 100.0, pr.mix.name));
            p.text_in(b.x + 10.0, b.y + 37.0, b.w - 20.0, SOFT, &pr.reasons.join("; "));
            hit(s, b, Target::Prepare(t(Mx::Proposal(k as u8))));
            y += 52.0;
        }
        let rh = 48.0;
        let list: Vec<usize> = {
            let mut v: Vec<usize> = x.partners.iter().map(|q| q.0).filter(|&k| k < self.pool.len()).collect();
            let rest: Vec<usize> = (0..self.pool.len()).filter(|k| !v.contains(k)).collect();
            v.extend(rest);
            v
        };
        let body_top = y;
        let most = (list.len() as f32 * rh - (bottom - body_top)).max(0.0);
        self.mix.list_scroll = self.mix.list_scroll.min(most);
        for (row, &k) in list.iter().enumerate() {
            let yy = body_top + row as f32 * rh - self.mix.list_scroll;
            if yy < body_top - 0.5 {
                continue;
            }
            if yy + rh > bottom + 0.5 {
                break;
            }
            let b = Rect::new(r.x + 8.0, yy + 2.0, r.w - 16.0, rh - 4.0);
            let on = self.mix.picks.contains(&k);
            p.rect(b.x, b.y, b.w, b.h, 8.0, if on { fade(ACCENT, 0x40) } else { theme::PANEL });
            let pick = &self.pool[k];
            let why = self.mix.partners.iter().find(|q| q.0 == k).map(|q| format!("goes with the first: {}", q.2));
            p.text_in(b.x + 10.0, b.y + 18.0, b.w - 20.0, BODY, &format!("{} - {}", pick.song.artist, pick.song.title));
            if let Some(w) = why {
                p.text_in(b.x + 10.0, b.y + 34.0, b.w - 20.0, SOFT, &w);
            }
            hit(s, b, Target::Prepare(t(Mx::Pick(k as u16))));
        }
        if self.pool.is_empty() {
            empty(
                p,
                Rect::new(r.x, body_top, r.w, bottom - body_top),
                "Songs",
                "No song is mapped yet: a mashup is built from the songs' maps.",
            );
        }
    }

    fn editor(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(i) = self.mix.open else { return };
        self.mix.editor_w = r.w;
        let h = if r.w < NARROW { GOOD } else { TOUCH + 8.0 };
        let f0 = self.mix.facts.get(i).cloned().unwrap_or_default();
        let (name, bpm) = {
            let m = &self.mix.mixes.mixes[i];
            (m.name.clone(), m.bpm_at(0.0))
        };
        let mut f = Flow::new(Rect::new(r.x, r.y, r.w, r.h), 0.0, h);
        if !self.mix.beside {
            f.chip(p, s, "< MIXES", false, Mx::Back);
        }
        let playing = self.mix.preview.is_some() || self.mix.heard.is_some();
        f.chip(p, s, if playing { "STOP" } else { "PLAY" }, playing, if playing { Mx::Stop } else { Mx::Preview });
        f.chip(p, s, "PLAY ON DECKS", false, Mx::Decks);
        f.chip(p, s, "UNDO", false, Mx::Undo);
        f.chip(p, s, "REDO", false, Mx::Redo);
        if r.w >= NARROW {
            f.x += 6.0;
            f.chip(p, s, "-", false, Mx::Zoom(-1));
            f.chip(p, s, "+", false, Mx::Zoom(1));
        }
        // A narrow editor keeps one row: the view's switches move to the top of the panel.
        if r.w >= COMPACT {
            self.view_chips(p, s, &mut f);
        }
        if r.w >= NARROW {
            f.x += 6.0;
            f.chip(p, s, "EXPORT", false, Mx::Export);
        }
        if !self.mix.beside {
            f.chip(p, s, "MORE", self.mix.panel, Mx::Panel);
        }
        f.line();
        let warn = self.mix.flags.len();
        let words = format!(
            "{name}: {} songs, {}, {bpm:.0} BPM{}",
            f0.songs,
            clock(f0.seconds),
            if warn > 0 { format!(", {warn} warnings") } else { String::new() }
        );
        f.text(p, if warn > 0 { Style { colour: AMBER, ..SOFT } } else { SOFT }, &words);
        // A tap on the title renames the mix, one on the line under it types its notes; each 24 points high.
        let wide = f.right - f.left;
        hit(s, Rect::new(f.left, f.y - 21.0, wide, 24.0), Target::Prepare(t(Mx::Rename)));
        let note = self.mix.mix().map(|m| m.notes.clone()).filter(|n| !n.is_empty());
        f.text(p, SOFT, note.as_deref().unwrap_or("Add a note"));
        hit(s, Rect::new(f.left, f.y - 21.0 + 3.0, wide, 24.0), Target::Prepare(t(Mx::Notes)));
        if let Some((job, ..)) = &self.mix.preview {
            f.text(p, SOFT, &sf!("Rendering the preview: {:.0} %", job.progress() * 100.0));
        }
        let top = f.y + 4.0;
        let tl = Rect::new(r.x, top, r.w, (r.y + r.h - top).max(0.0));
        self.timeline(p, s, tl);
    }

    fn timeline(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(i) = self.mix.open else { return };
        let head_w = if r.w < 500.0 { 64.0 } else { 96.0 };
        let area = Rect::new(r.x + head_w, r.y, r.w - head_w, r.h);
        self.mix.timeline = area;
        if std::mem::take(&mut self.mix.fit) {
            let bars = mix_bars(&self.mix.mixes.mixes[i]).max(4.0);
            self.mix.zoom = ((area.w - 12.0) / bars as f32).clamp(4.0, 400.0);
            self.mix.pan = 0.0;
        }
        hit(s, area, Target::Prepare(t(Mx::Timeline)));
        let x = &mut self.mix;
        let songs = x.mixes.mixes[i].lanes.iter().flat_map(|l| &l.clips);
        x.waves.want(songs.filter_map(|c| if let Clip::Song(c) = c { Some(c.path.as_str()) } else { None }));
        let x = &self.mix;
        let m = &x.mixes.mixes[i];
        let (zoom, pan) = (x.zoom, x.pan);
        let bx = |bar: f64| area.x + ((bar - pan) as f32) * zoom;
        let right = area.x + area.w;
        // The ruler: bars at a step that keeps their numbers apart; a touch sets the play head.
        let ruler = Rect::new(area.x, r.y + TOUCH + 2.0, area.w, TOUCH);
        p.rect(ruler.x, ruler.y, ruler.w, ruler.h, 0.0, theme::WELL);
        let step =
            [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0].into_iter().find(|s| s * f64::from(zoom) >= 40.0).unwrap_or(128.0);
        let mut bar = (pan / step).floor() * step;
        while bx(bar) < right {
            let px = bx(bar);
            if px >= area.x {
                p.rect(px, ruler.y + 14.0, 1.0, ruler.h - 14.0, 0.0, DIM);
                p.text(px + 3.0, ruler.y + 12.0, LABEL, &sf!("{}", bar as i64 + 1));
            }
            bar += step;
        }
        let mut marks: Vec<(f64, &str)> = m.markers.iter().map(|k| (k.bar, k.text.as_str())).collect();
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (k, &(bar, text)) in marks.iter().enumerate() {
            let px = bx(bar);
            // Each name keeps to the room before the next marker.
            let next = marks.get(k + 1).map_or(right, |n| bx(n.0).min(right));
            if px >= area.x && px < right - 4.0 {
                // The line starts under the row of bar numbers so a marker on a numbered bar leaves it readable.
                p.rect(px, ruler.y + 14.0, 2.0, ruler.h - 14.0, 0.0, AMBER);
                p.text_in(
                    px + 4.0,
                    ruler.y + 24.0,
                    (next - px - 8.0).min(160.0),
                    Style { colour: AMBER, ..LABEL },
                    text,
                );
            }
        }
        hit(s, ruler, Target::Prepare(t(Mx::Ruler)));
        // The tempo over the bars, above the ruler: a tap adds a point, a drag moves one, a hold takes it away.
        let tr = Rect::new(area.x, r.y, area.w, TOUCH);
        let (lo, hi) = m.tempo.iter().fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q.value), b.max(q.value)));
        let tempo = Curve { l: TEMPO, c: TEMPO, r: tr, lo: (lo - 10.0).max(20.0), hi: hi + 10.0, bar0: 0.0 };
        p.rect(tr.x, tr.y, tr.w, tr.h, 4.0, theme::WELL);
        let here = mx::value_at(&m.tempo, x.play_head, 120.0);
        p.text_in(r.x + 10.0, tr.y + 18.0, head_w - 14.0, LABEL, &sf!("{here:.0} BPM"));
        let y_of = |v: f32| tr.y + tr.h * (1.0 - (v - tempo.lo) / (tempo.hi - tempo.lo).max(1e-6));
        let mut px = area.x;
        while px < right {
            let v = mx::value_at(&m.tempo, pan + f64::from((px - area.x) / zoom), 120.0);
            p.rect(px, y_of(v) - 1.0, 4.0, 2.0, 1.0, fade(ACCENT, 0xc0));
            px += 4.0;
        }
        hit(s, tr, Target::Prepare(t(Mx::Curve(TEMPO, TEMPO))));
        let mut curves = vec![tempo];
        // The lanes, then the master's effects as a lane of their own.
        let rows = m.lanes.len() as f32 + if m.master.is_empty() { 0.0 } else { 0.7 };
        let room = (r.y + r.h - (ruler.y + ruler.h + 4.0)) / rows.max(1.0) - 4.0;
        let lh = room.clamp(if r.w < NARROW { 72.0 } else { 60.0 }, 140.0);
        let mut y = ruler.y + ruler.h + 4.0;
        let bottom = r.y + r.h;
        // Lanes that do not all fit move up a whole lane at a time under a finger dragged up.
        let fit = (((bottom - y + 4.0) / (lh + 4.0)).floor() as usize).max(1);
        // The master row scrolls with the lanes as their last row, so the order on screen is always true.
        let most_first = last_first(m.lanes.len(), !m.master.is_empty(), lh, bottom - y);
        let mut first = ((x.lane_scroll / (lh + 4.0)) as usize).min(most_first);
        // A clip newly chosen in a lane out of sight brings its lane into sight.
        if let Some(a) = x.chosen.filter(|a| x.shown != Some(*a))
            && (a.lane < first || a.lane >= first + fit)
        {
            first = a.lane.min(most_first);
        }
        let mut lanes_at = vec![Rect::default(); first];
        let flags = &x.flags;
        let chosen = x.chosen;
        let grab = x.grab;
        let held = x.point;
        points(p, s, &tempo, &m.tempo, held, &bx, (area.x, right));
        for (l, lane) in m.lanes.iter().enumerate().skip(first) {
            if y + lh > bottom {
                break;
            }
            let row = Rect::new(area.x, y, area.w, lh);
            lanes_at.push(row);
            let hd = Rect::new(r.x, y, head_w - 4.0, lh);
            p.rect(
                hd.x + 4.0,
                hd.y,
                hd.w - 4.0,
                hd.h,
                6.0,
                if x.chosen_lane == l { theme::PRESSED } else { theme::PANEL },
            );
            p.text_in(hd.x + 10.0, hd.y + 16.0, hd.w - 14.0, LABEL, &lane.name);
            hit(s, hd, Target::Prepare(t(Mx::Lane(l as u16))));
            chip(
                p,
                s,
                Rect::new(hd.x + 8.0, hd.y + lh - TOUCH - 6.0, (hd.w - 14.0).min(52.0), TOUCH),
                "MUTE",
                lane.mute,
                t(Mx::Mute(l as u16)),
            );
            p.rect(row.x, row.y, row.w, row.h, 4.0, fade(theme::WELL, if lane.mute { 0x60 } else { 0xff }));
            hit(s, row, Target::Prepare(t(Mx::Lane(l as u16))));
            for (c, clip) in lane.clips.iter().enumerate() {
                let here = At { mix: i, lane: l, clip: c };
                let len = clip_bars(m, clip);
                let mut at = clip.at();
                let mut end = at + len;
                let mut cy = row.y + 3.0;
                if let Some(g) = grab.filter(|g| g.at == here) {
                    match g.what {
                        0 => {
                            at = x.snapped(at + g.bars);
                            end = at + len;
                            if let Some(lr) = lanes_at.get(g.lane).copied().or_else(|| (g.lane == l).then_some(row)) {
                                cy = lr.y + 3.0;
                            }
                        }
                        1 => at = (at + g.bars).min(end - 0.25),
                        _ => end = (end + g.bars).max(at + 0.25),
                    }
                }
                let (x0, x1) = (bx(at).max(area.x), bx(end).min(right));
                if x1 - x0 < 2.0 {
                    continue;
                }
                let b = Rect::new(x0, cy, x1 - x0 - 1.0, lh - 6.0);
                let warn = flags.iter().any(|f| f.lane == Some(l) && f.clip == Some(c));
                let on = chosen == Some(here);
                let base = match clip {
                    Clip::Song(_) => LANE_COLOURS[l % LANE_COLOURS.len()],
                    Clip::Effect(_) => rgb(0x8e6bd8),
                    Clip::Sample(_) => rgb(0x3fae6a),
                };
                if let Clip::Song(_) = clip {
                    p.rect(b.x, b.y, b.w, b.h, 5.0, fade(rgb(0x0b0a14), 0xe8));
                    p.rect(b.x, b.y, b.w, b.h, 5.0, fade(base, if lane.mute { 0x10 } else { 0x26 }));
                    p.rect(b.x, b.y, b.w, 3.0, 1.5, fade(base, if lane.mute { 0x70 } else { 0xff }));
                } else {
                    p.rect(b.x, b.y, b.w, b.h, 5.0, fade(base, if lane.mute { 0x50 } else { 0xb0 }));
                }
                if on || warn {
                    p.outlined(b.x, b.y, b.w, b.h, 5.0, 0, 2.0, if warn { AMBER } else { TEXT });
                }
                let tw = b.w - 10.0;
                match clip {
                    Clip::Song(sc) => {
                        if let Some(mp) = map_of(&sc.path) {
                            let (a0, a1) = check::source_seconds(sc, Some(&mp));
                            let loops = f64::from(sc.loops.max(1));
                            let (from, bars, back) = (at, len.max(1e-6), sc.reverse);
                            // The file's second under each point across, through the clip's loops and reverse.
                            let second = move |px: f32| {
                                let f =
                                    ((pan + f64::from((px - area.x) / zoom) - from) / bars * loops).clamp(0.0, loops);
                                let k = if f >= loops { 1.0 } else { f.fract() };
                                a0 + (a1 - a0) * if back { 1.0 - k } else { k }
                            };
                            let body = Rect::new(b.x + 1.0, b.y + 4.0, b.w - 2.0, b.h - 5.0);
                            let ov = x.waves.of(&sc.path);
                            if x.stem_view && body.h >= 40.0 {
                                let level = |n: usize| sc.auto(Control::Stem(n as u8), 0.0);
                                clipwave::stems(p, &mp, ov, &second, body, sc.stems, &level);
                            } else {
                                clipwave::draw(p, &mp, ov, &second, body, if lane.mute { 0x60 } else { 0xff });
                            }
                            let tag = p.text_width(LABEL, &sc.title).max(72.0) + 16.0;
                            clipwave::grid(p, &mp, &second, body, zoom * 0.25, b.x + tag);
                            clipwave::sections(p, &mp, &second, body);
                        }
                        let fi = (sc.fade_in.bars as f32 * zoom).min(b.w);
                        let fo = (sc.fade_out.bars as f32 * zoom).min(b.w);
                        if fi > 2.0 {
                            p.line((bx(at).max(b.x), b.y + b.h), (bx(at) + fi, b.y), 1.5, fade(TEXT, 0xc0));
                        }
                        if fo > 2.0 && bx(end) <= right {
                            p.line((bx(end) - fo, b.y), (bx(end), b.y + b.h), 1.5, fade(TEXT, 0xc0));
                        }
                        if tw > 20.0 {
                            let stems: String =
                                STEMS.iter().map(|&(bit, n)| if sc.stems & bit != 0 { &n[..1] } else { "." }).collect();
                            let st = check::stretch(m, sc, map_of(&sc.path).as_deref(), at);
                            let mut line = if sc.stems == ALL { String::new() } else { format!("{stems} ") };
                            if sc.matched && st.abs() >= 0.5 {
                                line.push_str(&sf!("{st:+.0}% "));
                            }
                            if sc.shift != 0 {
                                line.push_str(&sf!("{:+} st ", sc.shift));
                            }
                            if sc.gain_db.abs() >= 0.5 {
                                line.push_str(&sf!("{:+.0} dB", sc.gain_db));
                            }
                            // The name and its changes on a dark tag, readable over the waveform.
                            let nw = p.text_width(LABEL, &sc.title).max(p.text_width(LABEL, &line)) + 12.0;
                            let tag =
                                Rect::new(b.x + 4.0, b.y + 6.0, nw.min(tw), if line.is_empty() { 16.0 } else { 28.0 });
                            p.rect(tag.x, tag.y, tag.w, tag.h, 4.0, fade(rgb(0x0b0a14), 0xc8));
                            p.text_in(
                                tag.x + 6.0,
                                tag.y + 12.0,
                                tag.w - 10.0,
                                Style { colour: TEXT, ..LABEL },
                                &sc.title,
                            );
                            if !line.is_empty() {
                                p.text_in(
                                    tag.x + 6.0,
                                    tag.y + 24.0,
                                    tag.w - 10.0,
                                    Style { colour: AMBER, ..LABEL },
                                    &line,
                                );
                            }
                        }
                        for a in &sc.actions {
                            let ax = bx(at + a.bar);
                            if ax >= b.x + 2.0 && ax <= b.x + b.w - 12.0 {
                                p.rect(ax, b.y + b.h - 16.0, 12.0, 14.0, 3.0, AMBER);
                                let letter = act_words(&a.play).1;
                                theme::centred(
                                    p,
                                    Rect::new(ax, b.y + b.h - 16.0, 12.0, 14.0),
                                    Style { colour: rgb(0x151329), ..LABEL },
                                    letter,
                                );
                            }
                        }
                    }
                    Clip::Effect(e) => {
                        let mut px = b.x + 2.0;
                        while px < b.x + b.w - 2.0 {
                            let v = mx::value_at(&e.amount, pan + f64::from((px - area.x) / zoom) - e.at, 0.0);
                            p.rect(px, b.y + b.h - 4.0 - v * (b.h - 8.0), 3.0, 3.0, 1.5, TEXT);
                            px += 5.0;
                        }
                        if tw > 20.0 {
                            p.text_in(b.x + 6.0, b.y + 15.0, tw, Style { colour: TEXT, ..LABEL }, e.effect.name());
                        }
                    }
                    Clip::Sample(sm) => {
                        let what = match &sm.sound {
                            Sound::Kit(k, n) => format!("kit {} sound {}", k + 1, n + 1),
                            Sound::File(f) => f.rsplit(['/', '\\']).next().unwrap_or(f).to_string(),
                        };
                        if tw > 20.0 {
                            p.text_in(b.x + 6.0, b.y + 15.0, tw, Style { colour: TEXT, ..LABEL }, &what);
                        }
                    }
                }
                if warn && b.w > 30.0 {
                    p.rect(b.x + b.w - 20.0, b.y + 4.0, 16.0, 16.0, 8.0, AMBER);
                    theme::centred(
                        p,
                        Rect::new(b.x + b.w - 20.0, b.y + 4.0, 16.0, 16.0),
                        Style { colour: rgb(0x151329), ..LABEL },
                        "!",
                    );
                }
                hit(s, b, Target::Prepare(t(Mx::Clip(l as u16, c as u16))));
                if b.w >= 3.0 * TOUCH && !matches!(clip, Clip::Sample(_)) {
                    if bx(at) >= area.x {
                        hit(
                            s,
                            Rect::new(b.x, b.y, TOUCH, b.h),
                            Target::Prepare(t(Mx::Edge(l as u16, c as u16, false))),
                        );
                        p.rect(b.x + 3.0, b.y + b.h * 0.3, 3.0, b.h * 0.4, 1.5, fade(TEXT, 0x90));
                    }
                    if bx(end) <= right {
                        hit(
                            s,
                            Rect::new(b.x + b.w - TOUCH, b.y, TOUCH, b.h),
                            Target::Prepare(t(Mx::Edge(l as u16, c as u16, true))),
                        );
                        p.rect(b.x + b.w - 6.0, b.y + b.h * 0.3, 3.0, b.h * 0.4, 1.5, fade(TEXT, 0x90));
                    }
                }
                // The chosen effect's amount: a tap adds a point, a drag moves one, a hold takes it away.
                // A clip narrower than a finger is zoomed into first.
                if let (true, Clip::Effect(e)) = (on, clip)
                    && b.h >= 2.0 * TOUCH
                    && b.w >= TOUCH
                {
                    let cr = Rect::new(b.x, b.y + 20.0, b.w, b.h - 24.0);
                    let cv = Curve { l: l as u16, c: c as u16, r: cr, lo: 0.0, hi: 1.0, bar0: e.at };
                    curves.push(cv);
                    hit(s, cr, Target::Prepare(t(Mx::Curve(cv.l, cv.c))));
                    points(p, s, &cv, &e.amount, held, &bx, (area.x, right));
                }
                // The chosen song's line shown, the same way: its name in the corner, its rest when it has no points.
                if let (true, Clip::Song(sc)) = (on, clip)
                    && b.h >= 2.0 * TOUCH
                    && b.w >= TOUCH
                {
                    let (line, name) = LINES[usize::from(x.line) % LINES.len()];
                    let (lo, hi, rest) = line.range();
                    let cr = Rect::new(b.x, b.y + 20.0, b.w, b.h - 24.0);
                    p.rect(cr.x + 1.0, cr.y, cr.w - 2.0, cr.h, 3.0, fade(rgb(0x000000), 0x48));
                    let cv = Curve { l: l as u16, c: c as u16, r: cr, lo, hi, bar0: at };
                    let pts = line.of(sc);
                    let y_of = |v: f32| cr.y + cr.h * (1.0 - (v - lo) / (hi - lo).max(1e-6));
                    let mut px = cr.x + 2.0;
                    while px < cr.x + cr.w - 2.0 {
                        let v = mx::value_at(pts, pan + f64::from((px - area.x) / zoom) - at, rest);
                        p.rect(px, y_of(v) - 1.0, 3.0, 2.0, 1.0, if pts.is_empty() { fade(TEXT, 0x70) } else { TEXT });
                        px += 3.0;
                    }
                    let nw = (p.text_width(LABEL, name) + 10.0).min(cr.w - 4.0);
                    p.rect(cr.x + cr.w - nw - 4.0, cr.y + 2.0, nw, 15.0, 4.0, fade(rgb(0x000000), 0x90));
                    p.text_in(cr.x + cr.w - nw + 1.0, cr.y + 13.0, nw - 6.0, Style { colour: AMBER, ..LABEL }, name);
                    curves.push(cv);
                    hit(s, cr, Target::Prepare(t(Mx::Curve(cv.l, cv.c))));
                    points(p, s, &cv, pts, held, &bx, (area.x, right));
                }
            }
            y += lh + 4.0;
        }
        let master_shown = !m.master.is_empty() && lanes_at.len() == m.lanes.len() && y + 40.0 <= bottom;
        if master_shown {
            p.text_in(r.x + 10.0, y + 24.0, head_w - 14.0, LABEL, "MASTER");
            p.rect(area.x, y, area.w, 40.0, 4.0, theme::WELL);
            for e in &m.master {
                let (x0, x1) = (bx(e.at).max(area.x), bx(e.at + e.bars).min(right));
                if x1 - x0 > 2.0 {
                    p.rect(x0, y + 3.0, x1 - x0 - 1.0, 34.0, 5.0, fade(rgb(0x8e6bd8), 0xa0));
                    p.text_in(x0 + 6.0, y + 24.0, x1 - x0 - 10.0, LABEL, e.effect.name());
                }
            }
            y += 44.0;
        }
        // Lanes past the foot are said there, as a finger dragged up brings them; the mix's own warnings stop above.
        let below = m.lanes.len().saturating_sub(lanes_at.len()) + usize::from(!m.master.is_empty() && !master_shown);
        let foot = if below > 0 { bottom - 24.0 } else { bottom };
        let mixwide: Vec<&Flag> = flags.iter().filter(|f| f.clip.is_none()).collect();
        for fl in mixwide {
            if y + 18.0 > foot {
                break;
            }
            p.text_in(
                r.x + 10.0,
                y + 13.0,
                r.w - 20.0,
                Style { colour: AMBER, ..SOFT },
                &format!("{} {}", fl.what, fl.fix),
            );
            y += 18.0;
        }
        if below > 0 {
            let words = if below == 1 { "1 more lane below".to_string() } else { format!("{below} more lanes below") };
            let w = 150.0_f32.min(area.w - 8.0);
            p.rect(right - w - 4.0, bottom - 22.0, w, 20.0, 10.0, theme::PANEL);
            p.text_in(right - w + 6.0, bottom - 8.0, w - 16.0, Style { colour: ACCENT, ..LABEL }, &words);
        }
        // The play head over it all.
        let ph = bx(x.play_head);
        if ph >= area.x && ph <= right {
            p.rect(ph - 1.0, r.y, 2.0, (y - r.y).max(ruler.h), 0.0, ACCENT);
            p.rect(ph - 5.0, ruler.y, 10.0, 8.0, 3.0, ACCENT);
        }
        self.mix.lanes_at = lanes_at;
        if self.mix.shown != self.mix.chosen {
            self.mix.shown = self.mix.chosen;
            self.mix.lane_scroll = first as f32 * (lh + 4.0);
        }
        self.mix.lane_scroll = self.mix.lane_scroll.min(first as f32 * (lh + 4.0) + lh * 0.5);
        self.mix.curves = curves;
    }

    /// The panel of options in folding sections: the song chosen, how it fits the song under it, its lines and
    /// moves, its lane, the mix, the warnings.
    fn side(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(i) = self.mix.open else { return };
        hit(s, r, Target::Prepare(t(Mx::Sheet)));
        let h = if r.w < 340.0 { GOOD - 4.0 } else { TOUCH + 4.0 };
        let mut f = Flow::new(r, self.mix.side_scroll, h);
        let x = &self.mix;
        let folded = x.folded;
        let Some(m) = x.mixes.mixes.get(i) else { return };
        let chosen = x.chosen.and_then(|a| Some((a, x.clip(a)?)));
        if x.editor_w < COMPACT {
            self.view_chips(p, s, &mut f);
            f.line();
        }
        if chosen.is_none() {
            f.text(p, SOFT, "Tap a clip to edit it. Drag to move, edges to trim.");
            f.y += 4.0;
        }
        if let Some((a, c)) = chosen {
            let title = match c {
                Clip::Song(sc) => sc.title.clone(),
                Clip::Effect(e) => e.effect.name().to_string(),
                Clip::Sample(_) => "Sample".into(),
            };
            if f.fold(p, s, 0, folded, &title) {
                match c {
                    Clip::Song(sc) => self.song_rows(p, s, &mut f, sc),
                    Clip::Effect(e) => {
                        f.text(p, SOFT, &sf!("From bar {:.2}", e.at + 1.0));
                        for (k, ef) in EFFECTS.iter().enumerate() {
                            f.chip(p, s, ef.name(), *ef == e.effect, Mx::Op(Op::Effect(k as u8)));
                        }
                        f.line();
                        f.stepper(p, s, "BARS", &sf!("{:.2}", e.bars), Mx::Op(Op::Bars(-1)), Mx::Op(Op::Bars(1)));
                        let most = e.amount.iter().map(|q| q.value).fold(0.0f32, f32::max);
                        let amount = sf!("{:.0} %", most * 100.0);
                        f.stepper(p, s, "AMOUNT", &amount, Mx::Op(Op::Amount(-1)), Mx::Op(Op::Amount(1)));
                        f.stepper(p, s, "BEATS", &sf!("{}", e.beats), Mx::Op(Op::Beats(-1)), Mx::Op(Op::Beats(1)));
                        let fb = sf!("{:.0} %", e.feedback * 100.0);
                        f.stepper(p, s, "FEEDBACK", &fb, Mx::Op(Op::Feedback(-1)), Mx::Op(Op::Feedback(1)));
                        f.line();
                        f.text(p, SOFT, &sf!("{} points on the amount: tap the clip to add one", e.amount.len()));
                        f.chip(p, s, shape_words(&e.amount), false, Mx::Op(Op::LineShape));
                        f.chip(p, s, "COPY", false, Mx::Copy);
                        if x.copied.is_some() {
                            f.chip(p, s, "PASTE", false, Mx::Op(Op::Paste));
                        }
                        f.chip(p, s, "CLEAR", false, Mx::Op(Op::Clear));
                    }
                    Clip::Sample(sm) => {
                        f.text(p, SOFT, &sf!("From bar {:.2}", sm.at + 1.0));
                        f.stepper(
                            p,
                            s,
                            "GAIN",
                            &sf!("{:+.0} dB", sm.gain_db),
                            Mx::Op(Op::Gain(-1)),
                            Mx::Op(Op::Gain(1)),
                        );
                        f.stepper(
                            p,
                            s,
                            "PITCH",
                            &sf!("{:+.0} st", sm.pitch),
                            Mx::Op(Op::Pitch(-1)),
                            Mx::Op(Op::Pitch(1)),
                        );
                        let every = sf!("{} beats", sm.every);
                        f.stepper(p, s, "EVERY", &every, Mx::Op(Op::Every(-1)), Mx::Op(Op::Every(1)));
                        f.stepper(p, s, "TIMES", &sf!("{}", sm.times), Mx::Op(Op::Times(-1)), Mx::Op(Op::Times(1)));
                    }
                }
                f.line();
                f.chip(p, s, "NUDGE -", false, Mx::Op(Op::Nudge(-4)));
                f.chip(p, s, "NUDGE +", false, Mx::Op(Op::Nudge(4)));
                f.chip(p, s, "SPLIT", false, Mx::Op(Op::Split));
                f.chip(p, s, "REMOVE", false, Mx::Op(Op::Remove));
                f.line();
                for (k, fl) in x.flags.iter().enumerate() {
                    if fl.lane == Some(a.lane) && fl.clip == Some(a.clip) {
                        f.text(p, Style { colour: AMBER, ..BODY }, &fl.what);
                        if let Some(m) = fl.mend {
                            f.chip(p, s, m.words(), false, Mx::Mend(k as u16));
                            f.line();
                        }
                    }
                }
            }
            if let Clip::Song(sc) = c {
                self.mash_rows(p, s, &mut f, a, sc);
                self.line_rows(p, s, &mut f, sc);
            }
        }
        let x = &self.mix;
        let lane = x.chosen_lane.min(m.lanes.len().saturating_sub(1));
        if let Some(ln) = m.lanes.get(lane)
            && f.fold(p, s, 4, folded, &ln.name)
        {
            f.chip(p, s, "MUTE", ln.mute, Mx::Mute(lane as u16));
            let gain = sf!("{:+.0} dB", ln.gain_db);
            f.stepper(p, s, "GAIN", &gain, Mx::LaneGain(lane as u16, -1), Mx::LaneGain(lane as u16, 1));
            f.line();
            f.text(p, LABEL, "EFFECT AT THE PLAY HEAD");
            for (k, (_, n)) in MOVES.iter().enumerate() {
                f.chip(p, s, n, false, Mx::AddMove(k as u8));
            }
            f.line();
            f.text(p, LABEL, "SAMPLE AT THE PLAY HEAD");
            for k in 0..4u8 {
                f.chip(p, s, &sf!("KIT {}", k + 1), false, Mx::AddSample(k));
            }
            let mine = if x.choosing.is_some() { "CHOOSING..." } else { "YOUR FILE" };
            f.chip(p, s, mine, x.choosing.is_some(), Mx::AddFile);
            f.line();
            f.chip(p, s, "ADD LANE", false, Mx::AddLane);
            f.chip(p, s, "REMOVE LANE", false, Mx::RemoveLane);
        }
        if f.fold(p, s, 5, folded, &sf!("{:.0} BPM, {}", m.bpm_at(0.0), clock(m.seconds(mix_bars(m))))) {
            f.stepper(p, s, "TEMPO", &sf!("{:.0} BPM", m.bpm_at(0.0)), Mx::Tempo(-1), Mx::Tempo(1));
            f.chip(p, s, &sf!("{:.1} kHz", f64::from(m.rate) / 1000.0), false, Mx::Rate);
            f.line();
            f.text(p, LABEL, "FADES FOR EVERY JOIN");
            for (k, (_, n)) in TEMPLATES.iter().enumerate() {
                f.chip(p, s, n, false, Mx::Template(k as u8));
            }
            f.line();
            f.chip(p, s, "MARKER", false, Mx::Marker);
            for (k, mk) in m.markers.iter().enumerate() {
                f.chip(p, s, &format!("{} X", mk.text), false, Mx::RemoveMarker(k as u16));
            }
            f.line();
            f.text(p, LABEL, "MASTER EFFECT AT THE PLAY HEAD");
            for (k, (_, n)) in MOVES.iter().enumerate() {
                f.chip(p, s, n, false, Mx::AddMaster(k as u8));
            }
            for (k, e) in m.master.iter().enumerate() {
                f.chip(p, s, &format!("{} AT {:.0} X", e.effect.name(), e.at + 1.0), false, Mx::RemoveMaster(k as u16));
            }
            f.line();
            f.chip(p, s, "RENAME", false, Mx::Rename);
            f.chip(p, s, "DUPLICATE", false, Mx::Duplicate);
            f.chip(p, s, "NEW SEED", false, Mx::NewSeed);
            f.chip(p, s, "FIND MOVED SONGS", false, Mx::Relink);
            let delete = if x.sure.is_some() && x.sure == x.open { "SURE? DELETE" } else { "DELETE MIX" };
            f.chip(p, s, delete, false, Mx::Delete);
        }
        if !x.flags.is_empty() && f.fold(p, s, 6, folded, &sf!("{}", x.flags.len())) {
            for (k, fl) in x.flags.iter().enumerate() {
                f.text(p, Style { colour: AMBER, ..BODY }, &fl.what);
                f.text(p, SOFT, &fl.fix);
                if let Some(m) = fl.mend {
                    f.chip(p, s, m.words(), false, Mx::Mend(k as u16));
                    f.line();
                }
            }
        }
        if !x.reasons.is_empty() {
            f.line();
            f.y += 8.0;
            f.text(p, LABEL, "HOW IT WAS BUILT");
            for w in &x.reasons {
                f.text(p, SOFT, w);
            }
        }
        let most = (f.y + self.mix.side_scroll - r.y - r.h + 24.0).max(0.0);
        self.mix.side_scroll = self.mix.side_scroll.min(most);
    }

    /// How the timeline shows: the grid clips land on, the whole mix fitted, stems, and the other version.
    fn view_chips(&self, p: &mut Painter, s: &mut State, f: &mut Flow) {
        let x = &self.mix;
        f.chip(p, s, GRIDS[usize::from(x.grid) % GRIDS.len()].1, false, Mx::Snap);
        f.chip(p, s, "FIT", false, Mx::Fit);
        f.chip(p, s, "STEMS", x.stem_view, Mx::Stems);
        if let Some(i) = x.open.filter(|&i| x.partner(i).is_some()) {
            let b = x.mixes.mixes[i].name.ends_with(" (copy)");
            f.chip(p, s, if b { "A/B: B" } else { "A/B: A" }, b, Mx::Ab);
        }
        if x.editor_w < NARROW {
            f.chip(p, s, "ZOOM -", false, Mx::Zoom(-1));
            f.chip(p, s, "ZOOM +", false, Mx::Zoom(1));
            f.chip(p, s, "EXPORT", false, Mx::Export);
        }
    }

    /// The chosen song's own settings: its stems, level, key, fades and play.
    fn song_rows(&self, p: &mut Painter, s: &mut State, f: &mut Flow, sc: &SongClip) {
        let span = match sc.span {
            Span::Bars(a, b) => format!("song bars {} to {}", a + 1, b),
            Span::Seconds(a, b) => format!("song {a:.1} s to {b:.1} s"),
        };
        f.text(p, SOFT, &format!("{}, at bar {:.2}, {span}", sc.artist, sc.at + 1.0));
        for (bit, n) in STEMS {
            f.chip(p, s, n, sc.stems & bit != 0, Mx::Op(Op::Stem(bit)));
        }
        f.line();
        f.stepper(p, s, "GAIN", &sf!("{:+.0} dB", sc.gain_db), Mx::Op(Op::Gain(-1)), Mx::Op(Op::Gain(1)));
        f.stepper(p, s, "KEY", &sf!("{:+} st", sc.shift), Mx::Op(Op::Shift(-1)), Mx::Op(Op::Shift(1)));
        f.line();
        let fade_in = sf!("{:.0} bars", sc.fade_in.bars);
        f.stepper(p, s, "FADE IN", &fade_in, Mx::Op(Op::FadeIn(-1)), Mx::Op(Op::FadeIn(1)));
        f.chip(p, s, shape_name(true, sc.fade_in.shape), false, Mx::Op(Op::FadeShape(true)));
        f.line();
        let fade_out = sf!("{:.0} bars", sc.fade_out.bars);
        f.stepper(p, s, "FADE OUT", &fade_out, Mx::Op(Op::FadeOut(-1)), Mx::Op(Op::FadeOut(1)));
        f.chip(p, s, shape_name(false, sc.fade_out.shape), false, Mx::Op(Op::FadeShape(false)));
        f.line();
        f.stepper(p, s, "LOOPS", &sf!("{}", sc.loops), Mx::Op(Op::Loops(-1)), Mx::Op(Op::Loops(1)));
        f.line();
        f.chip(p, s, "MATCH TEMPO", sc.matched, Mx::Op(Op::Matched));
        f.chip(p, s, "KEY LOCK", sc.key_lock, Mx::Op(Op::KeyLock));
        f.chip(p, s, "REVERSE", sc.reverse, Mx::Op(Op::Reverse));
    }

    /// How the chosen song fits the one under it, the buttons that fit it, and each of its stems' level.
    fn mash_rows(&self, p: &mut Painter, s: &mut State, f: &mut Flow, a: At, sc: &SongClip) {
        let x = &self.mix;
        let base = x.base_of(a);
        let words = base.map_or(String::new(), |(_, b)| format!("over {}", b.title));
        if !f.fold(p, s, 1, x.folded, &words) {
            return;
        }
        let maps = base.map(|(_, b)| (map_of(&sc.path), map_of(&b.path)));
        match (base, maps) {
            (Some((_, b)), Some((Some(mm), Some(bm)))) => {
                let fit = mash::fit(sc, &mm, b, &bm);
                let key = |k: Option<djsugar_engine::key::Key>| k.map_or("?".into(), |k| k.name());
                let good = |ok: bool| Style { colour: if ok { rgb(0x3fae6a) } else { AMBER }, ..BODY };
                let tempo = sf!("Tempo {:.0} to {:.0} BPM, {:+.1} %", mm.bpm, bm.bpm, fit.stretch);
                f.text(p, good(fit.stretch.abs() <= build::MOST_STRETCH * 100.0), &tempo);
                let keys = format!("Key {} on {}: {}", key(fit.keys.0), key(fit.keys.1), fit.key_words);
                f.text(p, good(fit.key_score >= 0.8), &keys);
                f.chip(p, s, "AUTO KEY", false, Mx::AutoKey);
                f.chip(p, s, "AUTO ALIGN", false, Mx::AutoAlign);
            }
            (None, _) => f.text(p, SOFT, "Drag this song over another lane's song to layer them."),
            _ => f.text(p, SOFT, "The songs' maps are not made yet."),
        }
        f.line();
        for (n, (bit, name)) in STEMS.iter().enumerate() {
            let level = sf!("{:.0} %", sc.auto(Control::Stem(n as u8), 0.0) * 100.0);
            let on = sc.stems & bit != 0;
            f.chip(p, s, name, on, Mx::Op(Op::Stem(*bit)));
            f.stepper(p, s, "", &level, Mx::Op(Op::StemLevel(n as u8, -1)), Mx::Op(Op::StemLevel(n as u8, 1)));
            f.line();
        }
    }

    /// The chosen song's lines of points and its moves.
    fn line_rows(&self, p: &mut Painter, s: &mut State, f: &mut Flow, sc: &SongClip) {
        let x = &self.mix;
        let (_, name) = LINES[usize::from(x.line) % LINES.len()];
        if f.fold(p, s, 2, x.folded, name) {
            f.text(p, SOFT, "Pick a line. Tap the clip to add a point, drag to move, hold to remove.");
            for (n, (line, name)) in LINES.iter().enumerate() {
                let used = !line.of(sc).is_empty();
                let words = if used { format!("{name} *") } else { (*name).to_string() };
                f.chip(p, s, &words, usize::from(x.line) == n, Mx::Line(n as u8));
            }
            f.line();
            let shown = LINES[usize::from(x.line) % LINES.len()].0.of(sc);
            f.chip(p, s, shape_words(shown), false, Mx::Op(Op::LineShape));
            f.chip(p, s, "COPY", false, Mx::Copy);
            if x.copied.is_some() {
                f.chip(p, s, "PASTE", false, Mx::Op(Op::Paste));
            }
            f.chip(p, s, "CLEAR", false, Mx::Op(Op::Clear));
            f.line();
            f.text(p, LABEL, "QUICK LINES");
            for (k, n) in ["LOW -6", "MID -6", "HIGH -6"].iter().enumerate() {
                f.chip(p, s, n, !sc.eq[k].is_empty(), Mx::Op(Op::Eq(k as u8)));
            }
            let k = match sc.filter.first() {
                None => 0,
                Some(q) if q.value < -0.1 => 1,
                Some(_) => 2,
            };
            for (n, name) in ["NO FILTER", "LOW PASS OPENS", "HIGH PASS CLOSES"].iter().enumerate() {
                f.chip(p, s, name, k == n, Mx::Op(Op::Filter(n as u8)));
            }
        }
        let count = if sc.actions.is_empty() { String::new() } else { sc.actions.len().to_string() };
        if f.fold(p, s, 3, x.folded, &count) {
            for (k, a) in sc.actions.iter().enumerate() {
                let words = format!("BAR {:.1}: {}", sc.at + a.bar + 1.0, act_words(&a.play).0);
                f.chip(p, s, &words, false, Mx::Act(k as u16));
                f.chip(p, s, "X", false, Mx::Op(Op::RemoveAct(k as u16)));
                f.line();
            }
            f.text(p, LABEL, "AT THE PLAY HEAD");
            for (k, (name, _)) in ACTS.iter().enumerate() {
                f.chip(p, s, name, false, Mx::Op(Op::AddAct(k as u8)));
            }
        }
    }

    fn clip_menu(&mut self, p: &mut Painter, s: &mut State, a: At, at: (f32, f32), r: Rect) {
        let Some(c) = self.mix.clip(a).cloned() else {
            self.mix.menu = None;
            return;
        };
        p.layer();
        hit(s, Rect::new(0.0, 0.0, 1.0e5, 1.0e5), Target::Prepare(t(Mx::CloseMenu)));
        let mut items: Vec<(String, bool, Mx)> = Vec::new();
        if let Clip::Song(sc) = &c {
            for (bit, n) in STEMS {
                items.push((n.into(), sc.stems & bit != 0, Mx::Op(Op::Stem(bit))));
            }
            items.push(("MATCH TEMPO".into(), sc.matched, Mx::Op(Op::Matched)));
        }
        items.push(("SPLIT AT PLAY HEAD".into(), false, Mx::Op(Op::Split)));
        items.push(("NUDGE -".into(), false, Mx::Op(Op::Nudge(-4))));
        items.push(("NUDGE +".into(), false, Mx::Op(Op::Nudge(4))));
        items.push(("ALL OPTIONS".into(), false, Mx::Panel));
        items.push(("REMOVE".into(), false, Mx::Op(Op::Remove)));
        let w = 220.0f32.min(r.w - 16.0);
        let h = items.len() as f32 * GOOD + 12.0;
        let x0 = at.0.clamp(r.x + 8.0, r.x + r.w - w - 8.0);
        let y0 = at.1.clamp(r.y + 8.0, (r.y + r.h - h - 8.0).max(r.y + 8.0));
        p.glass(x0, y0, w, h, 10.0, theme::PANEL, theme::BORDER, 1.0);
        hit(s, Rect::new(x0, y0, w, h), Target::Prepare(t(Mx::Sheet)));
        for (k, (label, on, m)) in items.iter().enumerate() {
            let b = Rect::new(x0 + 6.0, y0 + 6.0 + k as f32 * GOOD, w - 12.0, GOOD - 4.0);
            if b.y + b.h > r.y + r.h {
                break;
            }
            chip(p, s, b, label, *on, t(*m));
        }
    }

    fn row_menu(&mut self, p: &mut Painter, s: &mut State, k: usize, at: (f32, f32), r: Rect) {
        if k >= self.mix.mixes.mixes.len() {
            self.mix.row_menu = None;
            return;
        }
        p.layer();
        hit(s, Rect::new(0.0, 0.0, 1.0e5, 1.0e5), Target::Prepare(t(Mx::CloseMenu)));
        let delete = if self.mix.sure == Some(k) { "SURE? DELETE" } else { "DELETE" };
        let items = [("RENAME", 0u8), ("DUPLICATE", 1), (delete, 2)];
        let w = 200.0f32.min(r.w - 16.0);
        let h = items.len() as f32 * GOOD + 12.0;
        let x0 = at.0.clamp(r.x + 8.0, r.x + r.w - w - 8.0);
        let y0 = at.1.clamp(r.y + 8.0, (r.y + r.h - h - 8.0).max(r.y + 8.0));
        p.glass(x0, y0, w, h, 10.0, theme::PANEL, theme::BORDER, 1.0);
        hit(s, Rect::new(x0, y0, w, h), Target::Prepare(t(Mx::Sheet)));
        for (n, (label, what)) in items.iter().enumerate() {
            let b = Rect::new(x0 + 6.0, y0 + 6.0 + n as f32 * GOOD, w - 12.0, GOOD - 4.0);
            chip(p, s, b, label, false, t(Mx::RowDo(k as u16, *what)));
        }
    }

    fn export_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let name = self.mix.mix().map(|m| m.name.clone()).unwrap_or_default();
        let Some(sh) = &self.mix.sheet else { return };
        p.layer();
        hit(s, Rect::new(0.0, 0.0, 1.0e5, 1.0e5), Target::Prepare(t(Mx::Sheet)));
        // A short wide window (a lying phone) lays the choices in two columns, so all the main ones show at once.
        let two = r.h < 560.0 && r.w >= 760.0;
        let w = (r.w - 16.0).min(if two { 960.0 } else { 600.0 });
        // A narrow window stacks the choices high: there the sheet takes all the height there is.
        let hh = (r.h - 16.0).min(if w < 420.0 { 1000.0 } else { 640.0 });
        let b = Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - hh) * 0.5, w, hh);
        p.glass(b.x, b.y, b.w, b.h, 14.0, theme::PANEL, theme::BORDER, 1.0);
        let h = if w < 420.0 { GOOD - 4.0 } else { TOUCH + 4.0 };
        p.text_in(b.x + 14.0, b.y + 26.0, b.w - 120.0, HEAD, &format!("Export {name}"));
        let busy = sh.job.is_some();
        if !busy {
            chip(p, s, Rect::new(b.x + b.w - 92.0, b.y + 8.0, 84.0, GOOD - 8.0), "CLOSE", false, t(Mx::CloseSheet));
        }
        let o = sh.options.clone();
        let said = sh.said.clone();
        let made = !sh.made.is_empty();
        let progress = sh.job.as_ref().map(|j| j.progress());
        let scroll = sh.scroll;
        // The result and the go button keep the foot; the choices scroll above them.
        // In two columns the result stands beside the buttons, in one row.
        let foot_h = if two { GOOD + 16.0 } else { 2.0 * GOOD + 24.0 };
        let body = Rect::new(b.x, b.y + GOOD, b.w, b.h - GOOD - foot_h);
        hit(s, body, Target::Prepare(t(Mx::Sheet)));
        let half = Rect { w: if two { (b.w * 0.5).floor() } else { b.w }, ..body };
        let mut f = Flow::new(half, scroll, h);
        f.text(p, LABEL, "WHERE");
        f.text(p, SOFT, &o.dir.display().to_string());
        for (k, d) in sh.folders.iter().enumerate() {
            let name = d.file_name().map_or_else(|| d.display().to_string(), |n| n.to_string_lossy().to_uppercase());
            f.chip(p, s, &name, *d == o.dir, Mx::Folder(k as u8));
        }
        f.line();
        f.text(p, LABEL, "FORMAT");
        f.dropdown(p, s, &o.format.label(), Target::MixMenu(Opt::MixFormat));
        f.line();
        let first = f.y;
        if two {
            f = Flow::new(Rect { x: half.x + half.w, ..half }, scroll, h);
        }
        f.text(p, LABEL, "SAMPLE RATE");
        for (k, (n, v)) in
            [("THE MIX'S", None), ("44.1 kHz", Some(44100)), ("48 kHz", Some(48000)), ("96 kHz", Some(96000))]
                .iter()
                .enumerate()
        {
            f.chip(p, s, n, o.rate == *v, Mx::SampleRate(k as u8));
        }
        f.line();
        f.text(p, LABEL, "LOUDNESS");
        for (k, (n, v)) in
            [("SHARING -14 LUFS", Some(SHARE_LUFS)), ("CLUB -9 LUFS", Some(CLUB_LUFS)), ("AS MIXED", None)]
                .iter()
                .enumerate()
        {
            f.chip(p, s, n, o.lufs == *v, Mx::Loudness(k as u8));
        }
        f.chip(p, s, "LIMITER", o.limiter, Mx::Limiter);
        f.chip(p, s, &format!("CEILING {:.1} dB", o.ceiling_db), false, Mx::Ceiling);
        f.line();
        f.text(p, LABEL, "WHAT");
        let k = match o.part {
            Part::Whole => 0,
            Part::Lanes => 1,
            Part::Range(..) => 2,
        };
        for (n, name) in ["ONE FILE", "ONE FILE PER LANE", "FROM THE PLAY HEAD"].iter().enumerate() {
            f.chip(p, s, name, k == n, Mx::Whole(n as u8));
        }
        f.line();
        f.chip(p, s, &format!("ARTIST: {}", o.artist.to_uppercase()), false, Mx::Artist);
        f.chip(p, s, if o.pattern == "{name}" { "NAME: THE MIX'S" } else { "NAME: MIX AND DATE" }, false, Mx::Named);
        for (k, n) in ["IF THERE: NUMBER IT", "REPLACE", "STOP"].iter().enumerate() {
            f.chip(p, s, n, [Exists::Number, Exists::Replace, Exists::Stop][k] == o.exists, Mx::Exists(k as u8));
        }
        f.chip(p, s, "COVER PICTURE", o.cover, Mx::Cover);
        f.chip(p, s, "CUE SHEET AND TRACK LIST", o.track_list, Mx::TrackList);
        f.line();
        let most = (f.y.max(first) + scroll - body.y - body.h + 16.0).max(0.0);
        if let Some(sh) = &mut self.mix.sheet {
            sh.scroll = sh.scroll.min(most);
        }
        let fy = b.y + b.h - foot_h;
        p.rect(b.x + 12.0, fy, b.w - 24.0, 1.0, 0.0, theme::SEPARATOR);
        let bw = ((b.w - 36.0) / 2.0).min(200.0);
        // Beside the two buttons when in one row, under the line over them otherwise.
        let (tx, ty) = if two { (b.x + 30.0 + bw * 2.0, fy + GOOD * 0.5 + 12.0) } else { (b.x + 14.0, fy + 22.0) };
        let tw = b.x + b.w - 14.0 - tx;
        let _ = match (progress, &said) {
            (Some(v), _) => {
                p.text_in(tx, ty, tw, BODY, &format!("Exporting: {:.0} %", v * 100.0));
                p.rect(tx, ty + 8.0, tw, 4.0, 2.0, theme::RAISED);
                p.rect(tx, ty + 8.0, tw * v, 4.0, 2.0, ACCENT);
                0.0
            }
            (None, Some(Ok(w))) => p.text_in(tx, ty, tw, Style { colour: ACCENT, ..BODY }, w),
            (None, Some(Err(e))) => p.text_in(tx, ty, tw, Style { colour: AMBER, ..BODY }, e),
            _ => p.text_in(tx, ty, tw, SOFT, &format!("{} to {}", o.format.label(), o.dir.display())),
        };
        let by = b.y + b.h - GOOD - 8.0;
        if busy {
            chip(p, s, Rect::new(b.x + 14.0, by, bw, GOOD), "CANCEL", false, t(Mx::Cancel));
        } else {
            chip(p, s, Rect::new(b.x + 14.0, by, bw, GOOD), "EXPORT", true, t(Mx::Go));
            if made {
                chip(p, s, Rect::new(b.x + 22.0 + bw, by, bw, GOOD), "SAVE A COPY ELSEWHERE", false, t(Mx::SaveCopy));
            }
        }
        let _ = (TEXT, DIM);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::View;

    fn state() -> (State, Painter) {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.entries.clear();
        s.view = View::Prepare;
        s.prepare.section = super::super::MIX;
        s.prepare.home.out = true;
        let p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
        (s, p)
    }

    fn frame(s: &mut State, p: &mut Painter) {
        p.begin(1.0);
        crate::sugar::paint(p, s, 1366.0, 768.0);
    }

    #[test]
    fn a_mix_is_renamed_in_the_name_window() {
        use crate::state::{Key, Mods};
        let (mut s, _p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("old", 120.0));
        s.prepare.mix.opened(i, "test", Instant::now());
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Rename);
        st.prepare = prep;
        assert_eq!(st.name_buf, "old", "the window opens with the present name");
        st.name_buf.clear();
        st.type_text("new");
        st.key(Key::Enter, Mods::default());
        assert_eq!(st.prepare.mix.mixes.mixes[i].name, "new");
        assert!(st.naming.is_none() && st.naming_mix.is_none());
        assert!(st.prepare.mix.mixes.undo());
        assert_eq!(st.prepare.mix.mixes.mixes[i].name, "old", "undo brings the old name back");
        let (mut prep, mut st) = (std::mem::take(&mut st.prepare), st);
        prep.mix_press(&mut st, Mx::Rename);
        st.prepare = prep;
        st.type_text("zzz");
        st.key(Key::Escape, Mods::default());
        assert_eq!(st.prepare.mix.mixes.mixes[i].name, "old", "Escape changes nothing");
        assert!(st.naming.is_none() && st.naming_mix.is_none());
    }

    #[test]
    fn back_closes_the_sheet_then_the_mix_and_leaves_the_list_to_the_app() {
        use crate::state::{Key, Mods};
        let (mut s, _p) = state();
        let a = s.prepare.mix.mixes.add(Mix::new("a", 120.0));
        s.prepare.mix.opened(a, "test", Instant::now());
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Export);
        assert!(prep.mix.sheet.is_some());
        assert!(prep.key(&mut st, Key::Escape, Mods::default()));
        assert!(prep.mix.sheet.is_none(), "Back closes the sheet first");
        assert_eq!(prep.mix.open, Some(a), "and leaves the mix open under it");
        assert!(prep.key(&mut st, Key::Escape, Mods::default()));
        assert_eq!(prep.mix.open, None, "the next Back shuts the mix");
        assert!(!prep.key(&mut st, Key::Escape, Mods::default()), "on the list Back is the app's, to leave");
    }

    #[test]
    fn the_lanes_scroll_no_further_than_the_master_row_at_the_foot() {
        // Lying phone: room for two 72 point lanes and the 44 point master row, four lanes.
        let room = 2.0 * 76.0 + 44.0;
        assert_eq!(last_first(4, true, 72.0, room), 2, "lanes C, D and MASTER end the room, no lane's room empty");
        assert_eq!(last_first(4, false, 72.0, room), 2, "without a master the last two lanes fill it");
        assert_eq!(last_first(2, true, 72.0, 500.0), 0, "all that fits does not scroll");
        assert_eq!(last_first(3, true, 72.0, 60.0), 2, "the last lane stays on screen in any room");
    }

    #[test]
    fn a_list_row_held_renames_duplicates_and_deletes() {
        use crate::state::{Key, Mods};
        let (mut s, mut p) = state();
        let a = s.prepare.mix.mixes.add(Mix::new("a", 120.0));
        s.prepare.mix.mixes.add(Mix::new("b", 120.0));
        s.prepare.mix_hold(Mx::Open(a as u16), (40.0, 200.0));
        assert_eq!(s.prepare.mix.row_menu.map(|m| m.0), Some(a), "a hold on a row opens its menu");
        frame(&mut s, &mut p);
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::RowDo(a as u16, 0));
        st.prepare = prep;
        assert!(st.prepare.mix.row_menu.is_none());
        assert_eq!(st.name_buf, "a", "Rename opens the name window with the present name");
        st.name_buf.clear();
        st.type_text("renamed");
        st.key(Key::Enter, Mods::default());
        assert_eq!(st.prepare.mix.mixes.mixes[a].name, "renamed");
        let (mut prep, mut st) = (std::mem::take(&mut st.prepare), st);
        prep.mix_press(&mut st, Mx::RowDo(a as u16, 1));
        assert_eq!(prep.mix.mixes.mixes.len(), 3, "Duplicate adds a copy");
        prep.mix_hold(Mx::Open(0), (40.0, 200.0));
        prep.mix_press(&mut st, Mx::RowDo(0, 2));
        assert_eq!(prep.mix.mixes.mixes.len(), 3, "the first Delete only asks, as undo ends with the app");
        assert!(prep.mix.row_menu.is_some(), "and the menu stays up to ask");
        prep.mix_press(&mut st, Mx::RowDo(0, 2));
        assert_eq!(prep.mix.mixes.mixes.len(), 2, "the second Delete takes it away");
        assert!(st.toast.is_some());
        prep.mix_press(&mut st, Mx::Undo);
        assert_eq!(prep.mix.mixes.mixes.len(), 3, "and undo brings it back");
        assert_eq!(prep.mix.mixes.mixes[0].name, "renamed");
    }

    #[test]
    fn an_effect_takes_automation_points_by_tap_drag_and_hold() {
        let (mut s, mut p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("fx", 120.0));
        let l = s.prepare.mix.mixes.add_lane(i, "fx");
        let mut e = Move::FilterSweep.clip(0.0, 8.0);
        e.amount = vec![Point { bar: 0.0, value: 0.5, shape: Shape::Line }];
        let a = s.prepare.mix.mixes.add_clip(i, l, Clip::Effect(e));
        s.prepare.mix.opened(i, "test", Instant::now());
        s.prepare.mix.chosen = Some(a);
        frame(&mut s, &mut p);
        let cv = s.prepare.mix.curve(l as u16, 0).expect("the chosen effect's line is drawn");
        assert!(cv.r.h >= 24.0);
        let amount = |s: &State| match &s.prepare.mix.mixes.mixes[i].lanes[l].clips[0] {
            Clip::Effect(e) => e.amount.clone(),
            _ => Vec::new(),
        };
        let x = &s.prepare.mix;
        let x4 = x.timeline.x + ((4.1 - x.pan) as f32) * x.zoom;
        s.prepare.mix.tap = (x4, cv.r.y + 1.0);
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Curve(l as u16, 0));
        st.prepare = prep;
        let got = amount(&st);
        assert_eq!(got.len(), 2, "a tap adds a point");
        assert_eq!(got[1].bar, 4.0, "on the nearest beat");
        assert!(got[1].value > 0.9);
        let x = &st.prepare.mix;
        let x6 = x.timeline.x + ((6.05 - x.pan) as f32) * x.zoom;
        st.prepare.mix_drag(Mx::Pt(l as u16, 0, 1), x6, cv.r.y + cv.r.h, (1.0, 1.0));
        assert!(st.prepare.mix_release());
        let got = amount(&st);
        assert_eq!((got[1].bar, got[1].value), (6.0, 0.0), "a drag moves it, snapped");
        st.prepare.mix_hold(Mx::Pt(l as u16, 0, 1), (0.0, 0.0));
        assert_eq!(amount(&st).len(), 1, "a hold takes it away");
        assert!(st.prepare.mix.mixes.undo() && st.prepare.mix.mixes.undo());
        assert_eq!(amount(&st)[1].bar, 4.0, "each was one step to undo");
    }

    #[test]
    fn a_song_takes_points_on_the_line_picked_copies_them_and_keeps_moves() {
        use crate::state::{Key, Mods};
        let (mut s, mut p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("song", 120.0));
        let l = s.prepare.mix.mixes.add_lane(i, "a");
        let song = mx::SongClip::new("/nowhere/line.mp3", "A", "B", Span::Seconds(0.0, 32.0), 0.0);
        let a = s.prepare.mix.mixes.add_clip(i, l, Clip::Song(song));
        let b = s.prepare.mix.mixes.add_clip(
            i,
            l,
            Clip::Song(mx::SongClip::new("/nowhere/l2.mp3", "A", "C", Span::Seconds(0.0, 32.0), 12.0)),
        );
        s.prepare.mix.opened(i, "test", Instant::now());
        s.prepare.mix.chosen = Some(a);
        let low = LINES.iter().position(|q| q.1 == "LOW").unwrap() as u8;
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Line(low));
        st.prepare = prep;
        frame(&mut st, &mut p);
        let cv = st.prepare.mix.curve(l as u16, 0).expect("the chosen song's line is drawn");
        let x = &st.prepare.mix;
        st.prepare.mix.tap = (x.timeline.x + ((2.1 - x.pan) as f32) * x.zoom, cv.r.y + cv.r.h - 1.0);
        let (mut prep, mut st) = (std::mem::take(&mut st.prepare), st);
        prep.mix_press(&mut st, Mx::Curve(l as u16, 0));
        let song = |prep: &Prepare, k: usize| match &prep.mix.mixes.mixes[i].lanes[l].clips[k] {
            Clip::Song(c) => c.clone(),
            _ => unreachable!(),
        };
        let eq = song(&prep, 0).eq[0].clone();
        assert_eq!(eq.len(), 1, "a tap puts a point on the low band");
        assert_eq!(eq[0].bar, 2.0, "on the nearest beat");
        assert!(eq[0].value < -24.0, "near the foot of the box: the low cut deep");
        prep.mix_press(&mut st, Mx::Op(Op::LineShape));
        assert_ne!(song(&prep, 0).eq[0][0].shape, eq[0].shape, "the shape steps on");
        prep.key(&mut st, Key::Char('c'), Mods { ctrl: true, ..Mods::default() });
        prep.mix.chosen = Some(b);
        prep.mix_press(&mut st, Mx::Line(0));
        prep.key(&mut st, Key::Char('v'), Mods { ctrl: true, ..Mods::default() });
        let fader = song(&prep, b.clip).autos[0].points.clone();
        assert_eq!(fader.len(), 1, "the copy pastes onto the fader of the other song");
        assert!(fader[0].value < 0.1, "at the same height of its own range");
        prep.mix.play_head = 16.0;
        prep.mix_press(&mut st, Mx::Op(Op::AddAct(0)));
        let acts = song(&prep, b.clip).actions;
        assert_eq!(acts.len(), 1, "a move goes on the song at the play head");
        assert_eq!(acts[0].bar, 4.0, "in the song's own bars");
        prep.key(&mut st, Key::Home, Mods::default());
        assert_eq!(prep.mix.play_head, 0.0);
        prep.mix_press(&mut st, Mx::Act(0));
        assert_eq!(prep.mix.play_head, 16.0, "the move's row takes the play head to it");
        prep.mix_press(&mut st, Mx::Op(Op::RemoveAct(0)));
        assert!(song(&prep, b.clip).actions.is_empty());
    }

    #[test]
    fn the_ruler_dragged_moves_the_play_head_under_the_finger() {
        let (mut s, mut p) = state();
        let mut m = Mix::new("r", 120.0);
        m.lanes.push(crate::prepare::mix::Lane { name: "a".into(), gain_db: 0.0, mute: false, clips: Vec::new() });
        let i = s.prepare.mix.mixes.add(m);
        s.prepare.mix.opened(i, "test", Instant::now());
        frame(&mut s, &mut p);
        let x = &s.prepare.mix;
        let at = x.timeline.x + ((8.0 - x.pan) as f32) * x.zoom;
        s.prepare.mix_drag(Mx::Ruler, at, 0.0, (5.0, 0.0));
        assert!((s.prepare.mix.play_head - 8.0).abs() < 1e-3);
    }

    #[test]
    fn the_tempo_line_takes_points_and_times_follow_it() {
        let (mut s, mut p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("t", 120.0));
        s.prepare.mix.mixes.add_lane(i, "a");
        s.prepare.mix.opened(i, "test", Instant::now());
        frame(&mut s, &mut p);
        let cv = s.prepare.mix.curve(TEMPO, TEMPO).expect("the tempo lane is drawn");
        assert!(cv.r.h >= 24.0 && cv.r.y < s.prepare.mix.timeline.y + 30.0, "above the ruler");
        let before = s.prepare.mix.mixes.mixes[i].seconds(16.0);
        let x = &s.prepare.mix;
        let x8 = x.timeline.x + ((8.0 - x.pan) as f32) * x.zoom;
        s.prepare.mix.tap = (x8, cv.r.y);
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Curve(TEMPO, TEMPO));
        st.prepare = prep;
        let tempo = st.prepare.mix.mixes.mixes[i].tempo.clone();
        assert_eq!(tempo.len(), 2, "a tap adds a tempo point");
        assert_eq!((tempo[1].bar, tempo[1].value), (8.0, 130.0), "on the beat, at the top of the lane");
        let after = st.prepare.mix.mixes.mixes[i].seconds(16.0);
        assert!(after < before, "the mix's times follow its tempo: {before} then {after}");
        let x = &st.prepare.mix;
        let x12 = x.timeline.x + ((12.0 - x.pan) as f32) * x.zoom;
        st.prepare.mix_drag(Mx::Pt(TEMPO, TEMPO, 1), x12, cv.r.y + cv.r.h, (1.0, 0.0));
        assert!(st.prepare.mix_release());
        let tempo = st.prepare.mix.mixes.mixes[i].tempo.clone();
        assert_eq!((tempo[1].bar, tempo[1].value), (12.0, 110.0), "a drag moves it");
        let (mut prep, mut st) = (std::mem::take(&mut st.prepare), st);
        prep.mix_press(&mut st, Mx::Pt(TEMPO, TEMPO, 1));
        assert_eq!(prep.mix.mixes.mixes[i].tempo.len(), 2, "one tap keeps the point");
        prep.mix_press(&mut st, Mx::Pt(TEMPO, TEMPO, 1));
        assert_eq!(prep.mix.mixes.mixes[i].tempo.len(), 1, "a double tap takes it away");
        st.prepare = prep;
        st.prepare.mix_hold(Mx::Pt(TEMPO, TEMPO, 1), (0.0, 0.0));
        st.prepare.mix_hold(Mx::Pt(TEMPO, TEMPO, 0), (0.0, 0.0));
        assert_eq!(st.prepare.mix.mixes.mixes[i].tempo.len(), 1, "a hold removes one, never the last");
        assert!(st.prepare.mix.mixes.undo());
        assert_eq!(st.prepare.mix.mixes.mixes[i].tempo.len(), 2);
    }

    #[test]
    fn a_sound_file_chosen_after_its_mix_was_left_is_not_laid_in_another() {
        let (mut s, _p) = state();
        let a = s.prepare.mix.mixes.add(Mix::new("a", 120.0));
        let b = s.prepare.mix.mixes.add(Mix::new("b", 120.0));
        s.prepare.mix.mixes.add_lane(a, "a");
        s.prepare.mix.mixes.add_lane(b, "b");
        s.prepare.mix.opened(a, "test", Instant::now());
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::AddFile);
        prep.mix.asked_for = Some(a);
        prep.mix_press(&mut st, Mx::Back);
        prep.mix_press(&mut st, Mx::Open(u16::try_from(b).unwrap()));
        *prep.mix.file.lock().unwrap() = Some(Ok(Some(PathBuf::from("/x/hit.wav"))));
        prep.mix_tick(&mut st);
        let clips: usize = prep.mix.mixes.mixes[b].lanes.iter().map(|l| l.clips.len()).sum();
        assert_eq!(clips, 0, "the file asked for mix a is not laid in mix b");
    }

    #[test]
    fn a_chosen_sound_file_becomes_a_clip_on_the_sample_lane() {
        let (mut s, _p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("f", 120.0));
        s.prepare.mix.mixes.add_lane(i, "a");
        s.prepare.mix.opened(i, "test", Instant::now());
        s.prepare.mix.play_head = 8.1;
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::AddFile);
        if crate::store::dir().is_some() {
            assert!(prep.mix.choosing.is_some(), "the chooser is asked, on its own thread outside tests");
        }
        prep.mix.asked_for = Some(i);
        *prep.mix.file.lock().unwrap() = Some(Ok(Some(PathBuf::from("/x/hit.wav"))));
        prep.mix_tick(&mut st);
        assert!(prep.mix.choosing.is_none());
        let a = prep.mix.chosen.expect("the new clip is chosen");
        match prep.mix.clip(a) {
            Some(Clip::Sample(c)) => {
                assert_eq!(c.sound, Sound::File("/x/hit.wav".into()));
                assert_eq!(c.at, 8.0, "at the play head, on the beat");
            }
            other => panic!("not a sample clip: {other:?}"),
        }
        *prep.mix.file.lock().unwrap() = Some(Err("no access".into()));
        prep.mix_tick(&mut st);
        assert!(st.toast.as_ref().is_some_and(|t| t.0.contains("no access")), "a failure is said");
        *prep.mix.file.lock().unwrap() = Some(Ok(None));
        let n = prep.mix.mixes.mixes[i].lanes.iter().map(|l| l.clips.len()).sum::<usize>();
        prep.mix_tick(&mut st);
        assert_eq!(n, prep.mix.mixes.mixes[i].lanes.iter().map(|l| l.clips.len()).sum::<usize>(), "closed: nothing");
    }

    #[test]
    #[ignore = "a measure: prints allocations of one painted frame of the mix editor"]
    fn allocations_of_an_editor_frame() {
        let (mut s, mut p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("bench", 124.0));
        for l in 0..3 {
            let lane = s.prepare.mix.mixes.add_lane(i, &format!("lane {l}"));
            for k in 0..4 {
                let c = mx::SongClip::new(
                    "/x.flac",
                    "Artist",
                    &format!("Song {l} {k}"),
                    Span::Bars(0, 16),
                    k as f64 * 16.0,
                );
                s.prepare.mix.mixes.add_clip(i, lane, Clip::Song(c));
            }
        }
        s.prepare.mix.mixes.add_clip(i, 0, Clip::Effect(Move::FilterSweep.clip(8.0, 8.0)));
        s.prepare.mix.opened(i, "bench", Instant::now());
        for (w, h, scale) in [(1366.0, 768.0, 1.0), (1080.0, 2316.0, 2.6), (2316.0, 1080.0, 2.6)] {
            for _ in 0..3 {
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            let n = crate::bench::allocs(|| {
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            });
            println!("MEASURE mix editor {w}x{h}: {n} allocations per painted frame");
        }
    }

    #[test]
    fn a_check_the_model_can_mend_is_mended_by_its_button() {
        let (mut s, mut p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("m", 120.0));
        let l = s.prepare.mix.mixes.add_lane(i, "a");
        let mut c = mx::SongClip::new("/nowhere.flac", "A", "Song", Span::Bars(0, 8), 0.0);
        c.stems = mx::MUSIC;
        let a = s.prepare.mix.mixes.add_clip(i, l, Clip::Song(c));
        s.prepare.mix.opened(i, "test", Instant::now());
        s.prepare.mix.chosen = Some(a);
        frame(&mut s, &mut p);
        let k =
            s.prepare.mix.flags.iter().position(|f| f.mend.is_some()).expect("stems not kept: the model can mend it");
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Mend(k as u16));
        prep.mix.refresh();
        match prep.mix.clip(a) {
            Some(Clip::Song(c)) => assert_eq!(c.stems, ALL, "played whole"),
            other => panic!("{other:?}"),
        }
        assert!(prep.mix.flags.iter().all(|f| f.mend.is_none()), "the flag is gone");
        assert!(prep.mix.mixes.undo());
        prep.mix.rev += 1;
        prep.mix.refresh();
        assert!(prep.mix.flags.iter().any(|f| f.mend.is_some()), "undo brings it back");
    }

    #[test]
    fn a_mix_takes_notes_in_the_name_window() {
        use crate::state::{Key, Mods};
        let (mut s, _p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("n", 120.0));
        s.prepare.mix.opened(i, "test", Instant::now());
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Notes);
        st.prepare = prep;
        assert!(st.name_buf.is_empty());
        st.type_text("for the late set");
        st.key(Key::Enter, Mods::default());
        assert_eq!(st.prepare.mix.mixes.mixes[i].notes, "for the late set");
        assert_eq!(st.prepare.mix.mixes.mixes[i].name, "n", "the name stays");
        assert!(!st.naming_note && st.naming.is_none());
    }

    #[test]
    fn the_export_sheet_takes_the_artist_in_the_name_window() {
        use crate::state::{Key, Mods};
        let (mut s, _p) = state();
        let i = s.prepare.mix.mixes.add(Mix::new("a", 120.0));
        s.prepare.mix.opened(i, "test", Instant::now());
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Export);
        prep.mix_press(&mut st, Mx::Artist);
        st.prepare = prep;
        assert!(st.naming_artist);
        st.name_buf.clear();
        st.type_text("DJ Test");
        st.key(Key::Enter, Mods::default());
        let sh = st.prepare.mix.sheet.as_ref().expect("the sheet stays open");
        assert_eq!(sh.options.artist, "DJ Test");
        assert_eq!(st.prepare.mix.mixes.mixes[i].name, "a", "the mix keeps its name");
    }

    #[test]
    fn the_export_sheet_takes_the_wheel() {
        let (mut s, mut p) = state();
        let mut m = Mix::new("w", 120.0);
        m.lanes.push(crate::prepare::mix::Lane { name: "a".into(), gain_db: 0.0, mute: false, clips: Vec::new() });
        let i = s.prepare.mix.mixes.add(m);
        s.prepare.mix.opened(i, "test", Instant::now());
        frame(&mut s, &mut p);
        let tl = s.prepare.mix.timeline;
        assert!(tl.w > 0.0 && tl.h > 0.0, "the timeline is drawn");
        s.prepare.mix.pan = 8.0;
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Export);
        assert!(prep.mix.sheet.is_some());
        let (zoom, pan) = (prep.mix.zoom, prep.mix.pan);
        assert!(prep.mix_wheel(tl.x + tl.w / 2.0, tl.y + tl.h / 2.0, 120.0, true));
        assert!(prep.mix_wheel(tl.x + tl.w / 2.0, tl.y + tl.h / 2.0, 120.0, false));
        assert_eq!((prep.mix.zoom, prep.mix.pan), (zoom, pan), "the timeline under the sheet stays put");
    }

    /// The lying phone's window in points, and a mix open in it.
    fn lying() -> (State, Painter, (f32, f32)) {
        let (mut s, p) = state();
        let mut m = Mix::new("l", 120.0);
        m.lanes.push(crate::prepare::mix::Lane { name: "a".into(), gain_db: 0.0, mute: false, clips: Vec::new() });
        let i = s.prepare.mix.mixes.add(m);
        s.prepare.mix.opened(i, "test", Instant::now());
        (s, p, (2316.0 / 2.6, 1080.0 / 2.6))
    }

    fn lying_frame(s: &mut State, p: &mut Painter, (w, h): (f32, f32)) {
        p.begin(1.0);
        crate::sugar::paint(p, s, w, h);
    }

    #[test]
    fn on_a_lying_phone_the_open_panel_covers_no_button_of_the_editor() {
        use crate::state::Target;
        let (mut s, mut p, size) = lying();
        s.prepare.mix.panel = true;
        lying_frame(&mut s, &mut p, size);
        let panel = s.hits.iter().find(|h| h.target == Target::Prepare(t(Mx::Sheet))).map(|h| h.rect).unwrap();
        for m in [Mx::Undo, Mx::Redo, Mx::Panel] {
            // The first of each: the panel's own CLOSE comes later.
            let b = s.hits.iter().find(|h| h.target == Target::Prepare(t(m))).map(|h| h.rect);
            let b = b.unwrap_or_else(|| panic!("{m:?} is on screen"));
            assert!(b.x + b.w <= panel.x, "{m:?} at {b:?} stands clear of the panel at {panel:?}");
            assert!(b.w >= 24.0 && b.h >= 24.0, "{m:?} is big enough to touch");
        }
        for m in [Mx::Export, Mx::Zoom(-1), Mx::Zoom(1)] {
            let b = s.hits.iter().rev().find(|h| h.target == Target::Prepare(t(m))).map(|h| h.rect);
            assert!(b.is_some_and(|b| b.x >= panel.x), "{m:?} moves into the open panel");
        }
    }

    #[test]
    fn on_a_lying_phone_the_export_sheet_shows_its_main_choices_unscrolled() {
        use crate::state::Target;
        let (mut s, mut p, size) = lying();
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Export);
        st.prepare = prep;
        lying_frame(&mut st, &mut p, size);
        let menu = st.hits.iter().rev().find(|h| h.target == Target::MixMenu(Opt::MixFormat)).map(|h| h.rect);
        assert!(menu.is_some_and(|b| b.y >= 0.0 && b.y + b.h <= size.1), "the format's menu shows: {menu:?}");
        let wanted = (0..4).map(Mx::SampleRate).chain((0..3).map(Mx::Loudness));
        for m in wanted.chain([Mx::Whole(0), Mx::Go]) {
            let b = st.hits.iter().rev().find(|h| h.target == Target::Prepare(t(m))).map(|h| h.rect);
            let b = b.unwrap_or_else(|| panic!("{m:?} shows without scrolling"));
            assert!(b.y >= 0.0 && b.y + b.h <= size.1, "{m:?} at {b:?} lies on the screen");
        }
    }

    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_the_mix_editor_on_a_lying_phone() {
        let (mut s, _, _) = lying();
        s.prepare.mix.panel = true;
        crate::picture(&mut s, (2316.0, 1080.0), 2.6, "/tmp/lying/prepare-panel.ppm");
        s.prepare.mix.panel = false;
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Export);
        st.prepare = prep;
        crate::picture(&mut st, (2316.0, 1080.0), 2.6, "/tmp/lying/prepare-export.ppm");
        crate::picture(&mut st, (1920.0, 1080.0), 1.0, "/tmp/lying/prepare-export-desktop.ppm");
    }

    /// A mix of three songs on two lanes with a sweep and some moves, the way a DJ's ready mix looks.
    fn a_full_mix() -> Mix {
        let mut m = Mix::new("Friday warm up", 124.0);
        for (k, name) in ["Deck A", "Deck B", "FX"].into_iter().enumerate() {
            let mut lane =
                crate::prepare::mix::Lane { name: name.into(), gain_db: 0.0, mute: false, clips: Vec::new() };
            if k < 2 {
                for (n, at) in [(k, k as f64 * 24.0), (k + 2, 48.0 + k as f64 * 24.0)] {
                    let path = format!("/nowhere/prep{n}.mp3");
                    let mut c =
                        mx::SongClip::new(&path, &format!("Artist {n}"), &format!("Song {n}"), Span::Bars(0, 40), at);
                    c.fade_in = mx::Fade { bars: 8.0, shape: FadeShape::Equal };
                    c.fade_out = mx::Fade { bars: 8.0, shape: FadeShape::Equal };
                    c.act(16.0, mx::Play::Loop { beats: 4.0, bars: 2.0 });
                    lane.clips.push(Clip::Song(c));
                }
            } else {
                let mut e = Move::FilterSweep.clip(20.0, 8.0);
                e.amount = vec![
                    Point { bar: 0.0, value: 0.1, shape: Shape::Curve },
                    Point { bar: 8.0, value: 0.9, shape: Shape::Line },
                ];
                lane.clips.push(Clip::Effect(e));
            }
            m.lanes.push(lane);
        }
        m
    }

    /// The music of one song under the voice of another, the voice shifted and its drums kept low.
    fn a_mashup() -> Mix {
        let mut m = Mix::new("Song 5 x Song 4", 124.0);
        let mut music = mx::SongClip::new("/nowhere/prep4.mp3", "Artist 4", "Song 4", Span::Bars(0, 64), 0.0);
        music.stems = mx::MUSIC;
        let mut voice = mx::SongClip::new("/nowhere/prep5.mp3", "Artist 5", "Song 5", Span::Bars(8, 40), 8.0);
        voice.stems = VOCALS | DRUMS;
        voice.shift = -2;
        *voice.auto_mut(Control::Stem(0)) = vec![Point { bar: 0.0, value: 0.4, shape: Shape::Step }];
        for (name, c) in [("music", music), ("voice", voice)] {
            let lane =
                crate::prepare::mix::Lane { name: name.into(), clips: vec![Clip::Song(c)], ..Default::default() };
            m.lanes.push(lane);
        }
        m
    }

    /// An overview as the analysis would keep it, made from a map's bar levels.
    fn heard(m: &djsugar_engine::songmap::SongMap) -> clipwave::Heard {
        (0..1024)
            .map(|k| {
                let [level, _, mids, highs] = clipwave::sound_at(m, None, m.duration * k as f64 / 1024.0);
                let peak = (level * (0.6 + 0.4 * ((k * 7919) % 17) as f32 / 17.0)).min(1.0);
                let v = |x: f32| (x.clamp(0.0, 1.0) * 255.0) as u8;
                [v(peak), v(peak * 0.6), v(mids + 0.1 * ((k % 5) as f32 / 5.0)), v(highs)]
            })
            .collect()
    }

    /// Pictures of the mix list, an open mix, a chosen song and the export sheet on desk, laptop and lying phone,
    /// in the folder `PREPARE_SHOTS` names.
    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_the_mix_screens() {
        let Ok(dir) = std::env::var("PREPARE_SHOTS") else { return };
        for (tag, w, h, scale) in
            [("desktop", 1920.0, 1080.0, 1.0), ("laptop", 1366.0, 768.0, 1.0), ("phone", 2316.0, 1080.0, 2.6)]
        {
            let (mut s, _) = super::super::tests::state(8, w / scale, h / scale);
            s.prepare.section = super::super::MIX;
            s.prepare.home.out = true;
            crate::picture(&mut s, (w, h), scale, &format!("{dir}/{tag}-mixes-empty.ppm"));
            for k in 0..3 {
                let mut m = a_full_mix();
                m.name = ["Friday warm up", "Sunset blend", "Friday warm up (copy)"][k].into();
                s.prepare.mix.mixes.add(m);
            }
            s.prepare.mix.mixes.add(a_mashup());
            for n in 0..8 {
                let path = format!("/nowhere/prep{n}.mp3");
                let m = crate::prepare::map::get(std::path::Path::new(&path)).unwrap();
                s.prepare.mix.waves.put(&path, heard(&m));
            }
            s.prepare.mix.edited();
            crate::picture(&mut s, (w, h), scale, &format!("{dir}/{tag}-mixes-list.ppm"));
            s.prepare.mix.opened(0, "test", Instant::now());
            crate::picture(&mut s, (w, h), scale, &format!("{dir}/{tag}-mix-editor.ppm"));
            s.prepare.mix.chosen = Some(At { mix: 0, lane: 0, clip: 0 });
            s.prepare.mix.panel = true;
            crate::picture(&mut s, (w, h), scale, &format!("{dir}/{tag}-mix-song.ppm"));
            s.prepare.mix.opened(3, "test", Instant::now());
            s.prepare.mix.chosen = Some(At { mix: 3, lane: 1, clip: 0 });
            s.prepare.mix.panel = true;
            crate::picture(&mut s, (w, h), scale, &format!("{dir}/{tag}-mashup.ppm"));
            s.prepare.mix.stem_view = true;
            crate::picture(&mut s, (w, h), scale, &format!("{dir}/{tag}-mashup-stems.ppm"));
            s.prepare.mix.stem_view = false;
            s.prepare.mix.opened(0, "test", Instant::now());
            let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
            prep.mix_press(&mut st, Mx::Export);
            st.prepare = prep;
            crate::picture(&mut st, (w, h), scale, &format!("{dir}/{tag}-mix-export.ppm"));
        }
    }

    #[test]
    fn a_clip_dragged_lands_on_the_grid_chosen() {
        let mut x = Mixer::default();
        assert_eq!(x.snapped(3.1), 3.0, "on the beat at first");
        x.grid = 2;
        assert_eq!(x.snapped(5.0), 8.0, "on the phrase");
        x.grid = 3;
        assert_eq!(x.snapped(3.1), 3.1, "anywhere with the grid off");
    }

    #[test]
    fn a_b_opens_the_other_version_at_the_same_play_head() {
        let (mut s, _p) = state();
        let i = s.prepare.mix.mixes.add(a_full_mix());
        s.prepare.mix.opened(i, "test", Instant::now());
        s.prepare.mix.play_head = 17.0;
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Duplicate);
        assert_eq!(prep.mix.open, Some(1));
        prep.mix.play_head = 17.0;
        prep.mix_press(&mut st, Mx::Ab);
        assert_eq!((prep.mix.open, prep.mix.play_head), (Some(0), 17.0));
        prep.mix_press(&mut st, Mx::Ab);
        assert_eq!(prep.mix.open, Some(1), "and back to the copy");
    }

    #[test]
    fn auto_key_and_auto_align_fit_the_voice_to_the_music_under_it() {
        let (mut s, _) = super::super::tests::state(8, 1366.0, 768.0);
        let i = s.prepare.mix.mixes.add(a_mashup());
        s.prepare.mix.opened(i, "test", Instant::now());
        let voice = At { mix: i, lane: 1, clip: 0 };
        s.prepare.mix.chosen = Some(voice);
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::AutoKey);
        let Some(Clip::Song(v)) = prep.mix.clip(voice).cloned() else { panic!("the voice is kept") };
        let (vm, mm) = (map_of(&v.path).unwrap(), map_of("/nowhere/prep4.mp3").unwrap());
        assert_eq!(Some(v.shift), mash::key_match(&vm, mm.key));
        let Some(Clip::Song(music)) = prep.mix.clip(At { mix: i, lane: 0, clip: 0 }).cloned() else { panic!() };
        let want = mash::align(&v, &vm, &music, &mm);
        prep.mix_press(&mut st, Mx::AutoAlign);
        let Some(Clip::Song(v)) = prep.mix.chosen.and_then(|a| prep.mix.clip(a)).cloned() else { panic!() };
        assert_eq!(v.at, want, "the voice moved onto a phrase of the music");
    }

    #[test]
    fn a_template_sets_the_open_mix_fades_in_one_undoable_step() {
        let (mut s, _p) = state();
        let i = s.prepare.mix.mixes.add(a_full_mix());
        s.prepare.mix.opened(i, "test", Instant::now());
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Template(1));
        let fades = |x: &Mixer| match &x.mixes.mixes[i].lanes[0].clips[0] {
            Clip::Song(c) => c.fade_out.bars,
            _ => 0.0,
        };
        assert_eq!(fades(&prep.mix), 0.25);
        prep.mix_press(&mut st, Mx::Undo);
        assert_eq!(fades(&prep.mix), 8.0);
    }

    #[test]
    fn a_section_of_the_panel_folds_and_opens() {
        let (mut s, mut p) = state();
        let i = s.prepare.mix.mixes.add(a_full_mix());
        s.prepare.mix.opened(i, "test", Instant::now());
        frame(&mut s, &mut p);
        let shown = |s: &State| s.hits.iter().any(|h| h.target == Target::Prepare(t(Mx::Marker)));
        assert!(!shown(&s), "the mix's section starts folded");
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Fold(5));
        st.prepare = prep;
        frame(&mut st, &mut p);
        assert!(shown(&st));
    }

    #[test]
    fn two_fingers_spread_on_the_timeline_zoom_it() {
        let (mut s, mut p) = state();
        let mut m = Mix::new("z", 120.0);
        m.lanes.push(crate::prepare::mix::Lane { name: "a".into(), gain_db: 0.0, mute: false, clips: Vec::new() });
        let i = s.prepare.mix.mixes.add(m);
        s.prepare.mix.opened(i, "test", Instant::now());
        frame(&mut s, &mut p);
        frame(&mut s, &mut p);
        let tl = s.prepare.mix.timeline;
        let (cx, cy) = (tl.x + tl.w / 2.0, tl.y + tl.h / 2.0);
        let z0 = s.prepare.mix.zoom;
        s.pointer_down(1, cx - 50.0, cy);
        s.pointer_move(1, cx - 60.0, cy);
        s.pointer_down(2, cx + 50.0, cy);
        for k in 1..=10 {
            let k = k as f32 * 5.0;
            s.pointer_move(1, cx - 60.0 - k, cy);
            s.pointer_move(2, cx + 50.0 + k, cy);
        }
        let z1 = s.prepare.mix.zoom;
        // The pinch starts at the first move of two fingers, a gap of 115, and ends at 210.
        assert!((z1 / z0 - 210.0 / 115.0).abs() < 0.01, "the zoom follows the gap: {z0} to {z1}");
        s.pointer_up(2, cy);
        s.pointer_up(1, cy);
        assert!(s.prepare.mix.pinch.is_none(), "the pinch ends with the fingers");
    }

    #[test]
    fn a_fade_shape_steps_through_its_three() {
        assert_eq!(next_shape(next_shape(next_shape(FadeShape::Equal))), FadeShape::Equal);
        assert_ne!(next_shape(FadeShape::Equal), FadeShape::Equal);
        assert_ne!(shape_name(true, FadeShape::Line), shape_name(false, FadeShape::Line));
    }

    #[test]
    fn a_seconds_clip_trims_at_the_mix_tempo_there() {
        let m = Mix::new("t", 60.0);
        let (a, b, at) = trim_seconds(&m, 2.0, 10.0, 50.0, 1.0, true);
        assert!((a - 14.0).abs() < 1e-6 && b == 50.0 && (at - 3.0).abs() < 1e-6, "{a} {b} {at}");
        let (a, b, at) = trim_seconds(&m, 2.0, 10.0, 50.0, -2.0, false);
        assert!(a == 10.0 && (b - 42.0).abs() < 1e-6 && at == 2.0, "{a} {b} {at}");
    }

    #[test]
    fn a_preview_heard_after_its_mix_is_shut_lets_the_screen_rest() {
        let (mut s, mut p) = state();
        frame(&mut s, &mut p);
        s.prepare.mix.heard = Some((Instant::now(), 0.0, 0));
        frame(&mut s, &mut p);
        assert!(!s.prepare.mix.moving(), "no mix is open, so nothing moves");
    }

    #[test]
    fn partners_and_picks_past_a_shrunk_pool_are_passed_over() {
        let (mut s, mut p) = state();
        frame(&mut s, &mut p);
        s.prepare.mix.mashing = true;
        s.prepare.mix.picks = vec![7];
        s.prepare.mix.partners = vec![(5, 0.5, "a pool that was longer".into())];
        frame(&mut s, &mut p);
        let (mut prep, mut st) = (std::mem::take(&mut s.prepare), s);
        prep.mix_press(&mut st, Mx::Pick(0));
        assert_eq!(prep.mix.picks, [0]);
    }
}
