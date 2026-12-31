//! The audio editor: a channel's sample, a song's clip or a take opened up as a waveform or its spectrum, with cut
//! and paste, levels, time, cleaning, Create's own effects and slices, all of it undone a step at a time. Work on
//! the sound runs off the screen's thread, and nothing is written until it is kept.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djsugar_studio::Sample;
use djsugar_studio::fx::EffectKind;
use djsugar_studio::onsets::Onsets;
use djsugar_studio::warp::Kind as Nature;
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::kit::{self, Icon, Look, TOUCH};
use super::record::Dest;
use super::{Cr, Create, SONG, SOUND, say};
use crate::create::pads::{Kit, PADS};
use crate::create::sound::{Slicing, key_shift};
use crate::create::{Insert, Kind, Note, STEP, Sound, cue, render};
use crate::state::{Key, Mods, State, Target};

mod clean;
pub mod doc;
mod esses;
mod fades;
mod flags;
pub mod hints;
mod join;
mod level;
mod ops;
mod paint;
mod paint_view;
mod pick;
pub mod punch;
mod repair;
pub mod row;
mod slices;
mod spectrum;
mod tune;
mod view;
mod whence;

use doc::{Doc, History, Peak, Piece};
pub use ops::Lane;
use ops::{Done, Drawn, Op, Time, Voices};
use paint::{How, Mask, Scale, Sight, Stroke};
pub use pick::Pick;
use view::{EFFECT, KNOB, LEAST, LEVEL, OVER, PAINT, RULER, SLICE, TIME, TOLD};
use whence::{Played, Whence};

/// What a press in the editor touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ed {
    /// The open channel's sample, or the chosen clip's sound, opened.
    Channel,
    Clip,
    Done,
    Play,
    Loop,
    Rec,
    Spectrum,
    Snap,
    /// The selection, or all of it, across the whole width.
    Zoom,
    All,
    History,
    Go(u16),
    Tab(u8),
    Wave,
    Overview,
    Cut,
    Copy,
    Paste,
    PasteMix,
    /// Pasted over what is there, which moves nothing after it.
    Over,
    /// The selection once more after itself, and silence put in as long as it.
    Repeat,
    Blank,
    Delete,
    Crop,
    /// Whether joins that jump are led over.
    Smooth,
    /// The side worked on: both, the left, the right.
    Side,
    Pick(Pick),
    Do(Act),
    /// Worked and played, but not kept.
    Try(Act),
    /// Whether every button only plays its work.
    First,
    Step(Par, i8),
    /// A value pulled up and down, or tapped twice for its start.
    Turn(Par),
    /// A fade's shape: one bend, or an S.
    Curve,
    Effect(i8),
    Knob(u8),
    KnobPage,
    /// The effect's next or last ready-made setting.
    Preset(i8),
    /// The volume, the pan or the pitch drawn over the sound.
    Draw(Lane),
    /// What the sound is, for how it is stretched; and whether its vowels stay when its pitch moves.
    Kind(i8),
    Vowels,
    /// Touches on the spectrum paint with a brush, or pick a box; what is painted let go.
    Brush(bool),
    Unpaint,
    /// What is picked of the spectrum picked at its overtones too.
    Overtones,
    /// How pitches stand over the picture's height.
    Scale(i8),
    /// Whether work is done to each slice of the selection by itself.
    Each,
    /// The last work done once more, here.
    Again,
    /// The open tab's next buttons, where there is no room for all.
    More,
    /// Worked, and what it would take out played.
    Rest(Act),
    /// What is wrong with the sound, for the Clean tab to cure.
    Dirt(clean::Dirt),
    /// The noise's print taken from the selection, or thrown away; and whether it is one that changes.
    Learn,
    Changing,
    Mark,
    Beats,
    Hits,
    /// Where the notes of a tune change, and at even steps of the song's tempo.
    Notes,
    Grid,
    /// Where the sound comes back after a pause.
    Pauses,
    /// So many parts of one length.
    Even,
    /// A part of the Slice tab opened.
    Part(slices::Part),
    /// Whether a marker moved by its flag takes the sound under it along.
    Pull,
    /// The selection made the part a sampler goes round, or that part let go.
    SetLoop,
    /// The tone of the selection kept for others to be matched to, or let go.
    Like,
    /// A finger on the ruler pulls the sound along under it.
    Scrub,
    /// The library's picked song, and the song here rendered to a strip (0 the master), opened.
    Picked,
    Bounce(u16),
    /// The sound of the chosen pad.
    Pad,
    Unmark,
    /// The notes of a tune to move to other keys, opened and shut; all brought to the key, or in tune.
    Tune,
    InKey,
    InTune,
    /// Every note back on the pitch it was sung at.
    AsSung,
    /// What is picked, or each slice, named as a part.
    Region,
    /// The list of markers and parts shown, its next page, one gone to, and one taken away.
    Flags,
    FlagPage,
    Flag(u16),
    Unflag(u16),
    Keys,
    /// Each slice on a pad of a drum machine.
    Pads,
    Channels,
    Keep,
    NewChannel,
    ToSong,
    /// Each slice a clip of its own on the song.
    Clips,
    ToFile,
    /// Each part, or slice, a file of its own in the library.
    Files,
}

/// The work a button asks for, with the values as they stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Gain,
    Normalize,
    Loudness,
    FadeIn,
    FadeOut,
    Reverse,
    Invert,
    Centre,
    Even,
    Swap,
    Mono,
    Width,
    Silence,
    Stretch,
    Speed,
    FitTempo,
    FitBeats,
    FitKey,
    Denoise,
    Declick,
    Declip,
    Decrackle,
    Dehum,
    Depop,
    Deess,
    Deroom,
    Redraw,
    Gate,
    TrimEnds,
    Close,
    Erase,
    Isolate,
    BoxGain,
    Blend,
    Tighten,
    Shuffle,
    Effect,
    Match,
    Round,
    Tune,
    Drawn,
    Voice,
    NoVoice,
}

/// The values stepped by hand, in the order of [`PARS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Par {
    Gain,
    Peak,
    Loudness,
    Width,
    Length,
    Pitch,
    Speed,
    Denoise,
    Clicks,
    Gate,
    BoxGain,
    Sense,
    /// How a grid is spaced: a sixteenth, doubled so many times.
    Grid,
    /// Percent of the way to the tone matched.
    Match,
    /// The key a looped sound is at its own pitch on.
    Root,
    /// Percent of the way hits and notes are pulled.
    Pull,
    /// Hundredths of a semitone with the pitch.
    Cents,
    /// Semitones the vowels are moved.
    Vowels,
    /// Beats of the song a span is made to last; none for the nearest whole beat.
    Beats,
    /// A fade's bend, and the level it goes from or to, in percent.
    Bend,
    Floor,
    /// The longest silence left, in seconds.
    Gap,
    /// Which of [`JOINS`] a cut is led over.
    Join,
    /// How much louder than its print a noise may be and still go, in decibels.
    Over,
    /// How far a pop stands out of the lows, in decibels.
    Pops,
    /// Percent of a room's ring taken out, and the seconds it takes to die away.
    Room,
    Rings,
    /// How far the brush reaches, in points of the screen; how long the picture's looks are; and its decibels from
    /// brightest to darkest.
    Brush,
    Look,
    Depth,
    /// How many even parts, doubled so many times from one; and percent of the way to the grid.
    Parts,
    Tight,
    /// Percent of the way sharp esses are brought down to the voice.
    Esses,
    /// Percent of a note's wavering about its pitch taken out.
    Steady,
}

/// Each value's start, step and ends.
const PARS: [(f32, f32, f32, f32); 34] = [
    (-3.0, 1.0, -48.0, 48.0),
    (-1.0, 1.0, -24.0, 0.0),
    (-14.0, 1.0, -40.0, -6.0),
    (150.0, 10.0, 0.0, 200.0),
    (100.0, 5.0, 10.0, 800.0),
    (0.0, 1.0, -24.0, 24.0),
    (100.0, 5.0, 10.0, 400.0),
    (18.0, 3.0, 3.0, 48.0),
    (50.0, 10.0, 0.0, 100.0),
    (-48.0, 3.0, -90.0, -6.0),
    (-12.0, 3.0, -48.0, 24.0),
    (60.0, 10.0, 0.0, 100.0),
    (2.0, 1.0, 0.0, 6.0),
    (70.0, 10.0, 10.0, 100.0),
    (60.0, 1.0, 1.0, 127.0),
    (100.0, 10.0, 10.0, 100.0),
    (0.0, 5.0, -50.0, 50.0),
    (0.0, 1.0, -12.0, 12.0),
    (0.0, 1.0, 0.0, 64.0),
    (40.0, 10.0, -90.0, 90.0),
    (0.0, 10.0, 0.0, 90.0),
    (0.5, 0.1, 0.1, 5.0),
    (0.0, 1.0, 0.0, JOINS.len() as f32 - 1.0),
    (0.0, 1.0, -12.0, 12.0),
    (12.0, 2.0, 4.0, 30.0),
    (60.0, 10.0, 10.0, 100.0),
    (0.6, 0.1, 0.1, 4.0),
    (20.0, 4.0, 4.0, 80.0),
    (0.0, 1.0, -2.0, 3.0),
    (96.0, 12.0, 36.0, 144.0),
    (4.0, 1.0, 1.0, 7.0),
    (100.0, 10.0, 10.0, 100.0),
    (50.0, 10.0, 10.0, 100.0),
    (0.0, 10.0, 0.0, 100.0),
];

/// How long a cut may be led over: a moment for a click, longer to blend two parts.
const JOINS: [(&str, f32); 8] = [
    ("4 ms", join::OVER),
    ("10 ms", 0.01),
    ("25 ms", 0.025),
    ("50 ms", 0.05),
    ("0.1 s", 0.1),
    ("0.25 s", 0.25),
    ("0.5 s", 0.5),
    ("1 s", 1.0),
];

/// Where an edge or the cursor goes when it is let near something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Snap {
    Off,
    /// Where the sound crosses nothing, so a cut does not click.
    #[default]
    Zero,
    Beat,
    Marks,
}

const TABS: [(Icon, &str); 8] = [
    (Icon::Split, "Edit"),
    (Icon::Volume, "Level"),
    (Icon::Tempo, "Time"),
    (Icon::Wand, "Clean"),
    (Icon::Brush, "Paint"),
    (Icon::Mixer, "Effect"),
    (Icon::Steps, "Slice"),
    (Icon::Save, "Keep"),
];

/// Where the sound came from, and goes back to.
#[derive(Clone, Debug, PartialEq)]
enum Home {
    Channel(PathBuf),
    /// The pads that played this; none known yet while it is being opened.
    Pads(PathBuf, Option<Box<Played>>),
    /// The arrangement's clip that played this file from this step.
    Clip(PathBuf, u32),
    Nowhere,
}

/// The tempo's grid and the key heard in the whole sound.
#[derive(Clone, Copy, Debug, Default)]
struct Heard {
    grid: Option<sugar_analysis::Grid>,
    key: Option<(u8, bool)>,
}

/// What a worker is asked for, and gives back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Want {
    /// Put in place of the span, or only played.
    Apply,
    Try,
    /// Only what it would take out, played.
    Rest,
    Mark,
    Save(Where),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Where {
    Home,
    Channel,
    Song,
    Clips,
    File,
    Files,
    Keys,
    Pads,
    Channels,
}

enum Got {
    Work(Done),
    /// Frames to put markers on.
    Marks(Vec<usize>),
    Tune(Vec<Blob>),
    Files(Vec<PathBuf>),
}

/// A span of the document in one of its states.
type Part = (u64, Range<usize>);
/// The document's state, first frame, frames to a point and columns a waveform was drawn of.
type Seen = (u64, f64, f64, usize);

pub(super) type Slot<T> = Arc<Mutex<Option<T>>>;
type Opening = Slot<Result<Doc, String>>;

struct Job {
    /// The document's step it works on.
    of: u64,
    want: Want,
    label: String,
    span: Range<usize>,
    slot: Slot<Result<Got, String>>,
    since: Instant,
}

/// A note heard in the sound, its key with cents, and how far it is moved.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Blob {
    from: usize,
    to: usize,
    key: f32,
    by: f32,
}

#[derive(Clone, Copy, Debug)]
enum Grab {
    /// The span picked from here on; `was` what was picked before, for a pinch to give back.
    Pick(usize, f32),
    /// The selection's end that moves.
    Edge(bool),
    Overview(f64),
    Scrub,
    /// A marker held, and where it has been brought.
    Flag(usize, Option<usize>),
    /// The effect's knob, and where it stood.
    Knob(u8, f32),
    /// The brush, on the last stroke.
    Brush,
    /// A point of the levels drawn, and whether it was only just put down.
    Point(usize, bool),
    /// A note: which, how far it was moved, and where the finger took it.
    Blob(usize, f32, f32),
    /// A value, and where it stood.
    Par(Par, f32),
    /// A fade pulled in from an end: how long it is now, and the bend it began with.
    Fade {
        out: bool,
        len: usize,
        bend: f32,
    },
}

/// Two fingers on the waveform as they met: the frame under their middle, frames to a point, how tall it was drawn
/// and the gap between them, which is up and down when they lie over one another.
#[derive(Clone, Copy, Debug)]
struct Pinch {
    at: f64,
    per: f64,
    tall: f32,
    gap: f32,
    upright: bool,
    /// The height in the picture under their middle, and how much of its height is seen.
    held: f32,
    seen: f32,
}

/// The spectrum's picture: which, of what (the document's step, the view and size), and its pixels until drawn.
struct Picture {
    key: u64,
    of: (u64, f64, f64, Sight),
    size: (usize, usize),
    px: Option<Vec<u8>>,
}

pub struct Session {
    home: Home,
    name: String,
    hist: History,
    /// The step kept last, to know what leaving would lose.
    kept: u64,
    leaving: Option<Instant>,
    /// The first frame seen, and frames to a point of the screen.
    from: f64,
    per: f64,
    sel: Option<Range<usize>>,
    /// The pitches picked with it in the spectrum.
    band: Option<(f32, f32)>,
    cursor: usize,
    /// The end of the selection that stands still while keys or Shift pull the other.
    anchor: Option<usize>,
    /// The one side worked on: the left (false) or the right.
    side: Option<bool>,
    /// The frame played as the last picture was drawn.
    played: Option<usize>,
    looped: bool,
    spectral: bool,
    /// The waveform over the spectrum.
    both: bool,
    /// Whether the spectrum shows only for the Paint tab.
    lent: bool,
    sight: Sight,
    /// Whether touches on the spectrum paint, what they have painted, and whether overtones go with what is picked.
    brush: bool,
    strokes: Vec<Stroke>,
    /// How long the sound was when they were: at another length they lie over something else.
    long: usize,
    overtones: bool,
    /// What is picked as it was last drawn, and of what view.
    veil: Option<(Mask, Range<usize>, f64, f64, Sight)>,
    /// The pitch under the last touch, and how loud it is there.
    probe: Option<(f32, f32)>,
    snap: Snap,
    tab: usize,
    /// The page of the tab's buttons, on a low screen.
    rows: usize,
    vals: [f32; PARS.len()],
    s_curve: bool,
    fx: Insert,
    /// Its setting picked last; 0 for its own start.
    preset: usize,
    drawn: Drawn,
    /// What touches draw.
    drawing_level: Option<Lane>,
    nature: Nature,
    /// Whether the vowels stay, moved by [`Par::Vowels`], or go with the pitch.
    vowels: bool,
    each: bool,
    /// Whether a marker pulled takes its sound along.
    pulling: bool,
    part: slices::Part,
    last: Option<Op>,
    /// The notes heard, while they are being tuned.
    tune: Option<Vec<Blob>>,
    page: usize,
    dirt: clean::Dirt,
    noise: Option<Box<spectrum::Print>>,
    /// Whether the noise is followed as it changes, when none was learnt.
    changing: bool,
    heard: Option<Heard>,
    hearing: Option<Slot<Heard>>,
    heard_at: Option<u64>,
    /// The step `heard` is of.
    heard_of: Option<u64>,
    /// The sound as it was opened or last kept: how long, and where it had come from.
    base: (usize, Whence),
    /// What plays is work only heard, not the document.
    preview: bool,
    job: Option<Job>,
    /// Takes that came in while something was worked on.
    waiting: Vec<Sample>,
    /// Where the takes in it lie on disk until it is kept.
    safe: Vec<PathBuf>,
    /// What was picked in each step when it was left, by the step's number.
    picked: std::collections::HashMap<u64, Option<Range<usize>>>,
    /// The marker or part being named, by where it is: its place among the others may change meanwhile.
    named: Option<Range<usize>>,
    grab: Option<Grab>,
    was: Option<Range<usize>>,
    tapped: Option<(Instant, (f32, f32))>,
    pinch: Option<Pinch>,
    /// How many times taller than it is the waveform is drawn.
    tall: f32,
    /// Seconds of a beat of the song.
    beat: f64,
    /// Work is only heard, and not put on.
    first: bool,
    list: bool,
    /// Whether the markers' list shows, and its page.
    flagging: bool,
    flag_page: usize,
    wave: Rect,
    over: Rect,
    /// The columns drawn last, with what they were drawn of.
    cols: (Option<Seen>, Vec<Peak>),
    whole: (Option<(u64, usize)>, Vec<Peak>),
    /// The selection's loudest sample, worked out when it changes.
    peak: (Option<Part>, f32),
    /// Its loudness in LUFS and its DC offset, worked out behind.
    loud: (Option<Part>, (f32, f32)),
    louding: Option<Slot<(f32, f32)>>,
    pic: Option<Picture>,
    drawing: Option<Slot<Picture>>,
    pics: u64,
}

/// The editor's own part of Create.
#[derive(Default)]
pub struct Editor {
    open: Option<Box<Session>>,
    opening: Option<(Home, String, Opening)>,
    /// What was cut or copied, kept from one sound to the next.
    clip: Option<(f32, Vec<Piece>)>,
    /// Joins are left as they fall.
    rough: bool,
    /// Where that came from, for what goes by it, and its length.
    from: Option<(Whence, usize)>,
    /// The tone to match others to: of what, and its spectrum once it has been listened to.
    like: Option<(String, Tone)>,
    listening: Option<(String, Slot<Tone>)>,
}

/// A sound's third-octave spectrum.
type Tone = Box<[f32; djsugar_studio::loudness::BANDS.len()]>;

impl std::fmt::Debug for Editor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("editor")
    }
}

/// Runs `f` on a thread of its own and leaves its answer in the slot.
pub(super) fn away<T: Send + 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> Slot<T> {
    let slot: Slot<T> = Arc::default();
    let out = slot.clone();
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
        let got = f();
        if let Ok(mut o) = out.lock() {
            *o = Some(got);
        }
    });
    slot
}

pub(super) fn taken<T>(slot: &Slot<T>) -> Option<T> {
    slot.lock().ok()?.take()
}

fn read(path: &Path) -> Result<Doc, String> {
    let t = sugar_decode::file(path).map_err(|e| e.to_string())?;
    let (left, right) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
    let mut d = Doc::new(Sample::stereo(t.rate as f32, left, right));
    d.mark_as(cue::cues(path));
    Ok(d)
}

/// Seconds of a tune whose notes are heard to be moved.
const TUNES: f64 = 600.0;
/// `name` as a file may be called.
fn tidy(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(60).collect()
}

/// The loudness and DC offset of what has not been listened to.
const UNHEARD: (f32, f32) = (f32::NEG_INFINITY, 0.0);
/// Longer sound than this is not listened to for its tempo and key.
const LISTEN: f64 = 900.0;

fn hear(d: &Doc) -> Heard {
    let s = d.read(0..d.len());
    let frames: Vec<[f32; 2]> = s.left.iter().zip(&s.right).map(|(l, r)| [*l, *r]).collect();
    let rate = s.rate as u32;
    Heard {
        grid: sugar_analysis::grid(rate, &frames).filter(|g| (40.0..=240.0).contains(&g.bpm)),
        key: sugar_analysis::key(rate, &frames).map(|k| (k.tonic, k.minor)),
    }
}

/// Minutes, seconds and thousandths.
fn clock(secs: f64) -> String {
    format!("{}:{:06.3}", (secs / 60.0) as u32, secs % 60.0)
}

/// Writes `r` of the document as a float WAV, which holds every level as it is, with its markers and loop.
fn write(path: &Path, d: &Doc, r: Range<usize>) -> Result<(), String> {
    use djsugar_engine::audio_out::{AudioFormat, ExportWriter};
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut w = ExportWriter::create(path, AudioFormat::Wav(32), d.rate as u32).map_err(err)?;
    let mut flat = Vec::new();
    let mut own = d.clone();
    own.crop(r);
    for p in &own.pieces {
        let r = p.from..p.from + p.len;
        for (l, r) in p.buf.s.left[r.clone()].chunks(8192).zip(p.buf.s.right[r].chunks(8192)) {
            flat.clear();
            flat.extend(l.iter().zip(r).flat_map(|(l, r)| [*l, *r]));
            w.write(&flat).map_err(err)?;
        }
    }
    w.finish().map_err(err)?;
    cue::write(path, &own.cues()).map_err(err)
}

impl Session {
    fn new(home: Home, name: String, doc: Doc) -> Session {
        let long = doc.len();
        let sight = Sight::new(if doc.rate > 0.0 { doc.rate } else { 48_000.0 });
        let base = (doc.len(), doc.whence.clone());
        Session {
            home,
            name,
            hist: History::new("Opened", doc),
            kept: 0,
            leaving: None,
            from: 0.0,
            per: 0.0,
            sel: None,
            band: None,
            cursor: 0,
            anchor: None,
            side: None,
            played: None,
            looped: false,
            spectral: false,
            both: false,
            lent: false,
            sight,
            brush: false,
            strokes: Vec::new(),
            long,
            overtones: false,
            veil: None,
            probe: None,
            snap: Snap::default(),
            tab: 0,
            rows: 0,
            vals: PARS.map(|p| p.0),
            s_curve: true,
            fx: Insert::new(4),
            preset: 0,
            drawn: Drawn::default(),
            drawing_level: None,
            nature: Nature::default(),
            vowels: false,
            each: false,
            pulling: false,
            part: slices::Part::default(),
            last: None,
            tune: None,
            page: 0,
            dirt: clean::Dirt::default(),
            noise: None,
            changing: false,
            heard: None,
            hearing: None,
            heard_at: None,
            heard_of: None,
            base,
            preview: false,
            job: None,
            waiting: Vec::new(),
            safe: Vec::new(),
            picked: Default::default(),
            named: None,
            grab: None,
            was: None,
            tapped: None,
            pinch: None,
            tall: 1.0,
            beat: 0.0,
            first: false,
            list: false,
            flagging: false,
            flag_page: 0,
            wave: Rect::new(0.0, 0.0, 0.0, 0.0),
            over: Rect::new(0.0, 0.0, 0.0, 0.0),
            cols: (None, Vec::new()),
            whole: (None, Vec::new()),
            peak: (None, 0.0),
            loud: (None, UNHEARD),
            louding: None,
            pic: None,
            drawing: None,
            pics: 0,
        }
    }

    fn doc(&self) -> &Doc {
        self.hist.now()
    }

    fn val(&self, p: Par) -> f32 {
        self.vals[p as usize]
    }

    /// The selection, or all of it when nothing is picked.
    fn span(&self) -> Range<usize> {
        self.sel.clone().unwrap_or(0..self.doc().len())
    }

    /// A new state, the picture and readouts of the last gone with it.
    fn push(&mut self, label: impl Into<String>, doc: Doc) {
        self.picked.entry(self.hist.id()).or_insert_with(|| self.sel.clone());
        let (was, id) = (self.doc().clone(), self.hist.id());
        self.hist.push(label.into(), doc);
        self.bring(&was, id);
    }

    /// Takes down what is picked, to be picked again when this step is come back to.
    fn remember(&mut self) {
        self.picked.insert(self.hist.id(), self.sel.clone());
    }

    /// Goes to step `i`; at another length, what was picked there is picked again.
    fn go(&mut self, i: usize) {
        self.remember();
        let (was, id) = (self.doc().clone(), self.hist.id());
        if !self.hist.go(i) {
            return;
        }
        if self.doc().len() != self.long
            && let Some(sel) = self.picked.get(&self.hist.id())
        {
            (self.sel, self.band) = (sel.clone(), None);
        }
        self.bring(&was, id);
    }

    /// Brings along what goes by the sound as it `was` in step `id`: the notes and tempo heard in it, what is painted
    /// and what is drawn over it.
    fn bring(&mut self, was: &Doc, id: u64) {
        if self.doc().sounds_as(was) {
            // Only what is marked has changed: all that was heard still holds.
            let (notes, now) = (self.tune.take(), Some(self.hist.id()));
            for at in [&mut self.heard_at, &mut self.heard_of] {
                *at = if *at == Some(id) { now } else { *at };
            }
            self.settle();
            self.tune = notes;
            return;
        }
        self.strokes.clear();
        let (n, whence) = (self.hist.now().len(), &self.hist.now().whence);
        let same = n == was.len();
        let to = |p: usize| match whence.since(&was.whence, &(p as f64..p as f64 + 1.0)) {
            Some((r, _)) => Some((r.start.round() as usize).min(n)),
            None if p >= was.len() => Some(n),
            None => same.then_some(p),
        };
        for points in &mut self.drawn.lanes {
            points.retain_mut(|p| to(p.0).map(|at| p.0 = at).is_some());
            points.sort_by_key(|p| p.0);
        }
        self.settle();
    }

    /// Keeps the cursor, selection and view inside the document as it is now.
    fn settle(&mut self) {
        // Notes heard in the sound as it was are not where they were.
        self.tune = None;
        if let Some(Grab::Point(..)) = self.grab {
            // The one held may be gone, or another.
            self.grab = None;
        }
        let n = self.doc().len();
        if n != self.long {
            self.strokes.clear();
            self.long = n;
        }
        self.cursor = self.cursor.min(n);
        self.sel = self.sel.take().map(|r| r.start.min(n)..r.end.min(n)).filter(|r| r.len() > 1);
        for points in &mut self.drawn.lanes {
            points.retain(|p| p.0 <= n);
        }
        self.view(self.from, self.per);
    }

    /// The frames that fill the width, at most a point each side over.
    fn fit(&self) -> f64 {
        (self.doc().len().max(64) as f64 / f64::from(self.wave.w.max(1.0))).max(MOST)
    }

    fn view(&mut self, from: f64, per: f64) {
        self.per = if per > 0.0 { per.clamp(MOST, self.fit()) } else { self.fit() };
        let most = self.doc().len() as f64 - self.per * f64::from(self.wave.w);
        self.from = from.clamp(0.0, most.max(0.0));
    }

    fn frame_at(&self, x: f32) -> usize {
        let f = self.from + f64::from(x - self.wave.x) * self.per;
        (f.max(0.0) as usize).min(self.doc().len())
    }

    fn x_of(&self, frame: usize) -> f32 {
        self.wave.x + ((frame as f64 - self.from) / self.per) as f32
    }

    /// Draws the waveform `to` times taller than it is, for what is quiet to be seen.
    fn taller(&mut self, to: f32) {
        self.tall = to.clamp(1.0, 64.0);
    }

    fn zoom(&mut self, x: f32, by: f64) {
        let at = self.from + f64::from(x - self.wave.x) * self.per;
        self.view(self.from, self.per / by);
        self.view(at - f64::from(x - self.wave.x) * self.per, self.per);
    }

    fn zoom_to(&mut self, r: &Range<usize>) {
        self.view(r.start as f64, r.len() as f64 / f64::from(self.wave.w.max(1.0)));
        self.view(r.start as f64, self.per);
    }

    /// `at` moved to what it snaps to, if that is within a finger's reach on the screen.
    fn snapped(&self, at: usize) -> usize {
        let d = self.doc();
        let reach = (self.per * 14.0) as usize;
        let to = match self.snap {
            Snap::Off => return at,
            Snap::Zero => return d.zero_near(at, reach.min((d.rate * 0.02) as usize)),
            Snap::Beat => match self.heard.and_then(|h| h.grid) {
                Some(g) => g.snap(d.rate as u32, at as f64).max(0.0) as usize,
                None => return at,
            },
            Snap::Marks => match d.marks.iter().min_by_key(|m| m.abs_diff(at)) {
                Some(m) => *m,
                None => return at,
            },
        };
        let to = [0, d.len(), to].into_iter().min_by_key(|t| t.abs_diff(at)).unwrap_or(to);
        if to.abs_diff(at) <= reach { to } else { at }
    }

    /// The op a button stands for, over this selection.
    fn op(&self, a: Act, song: &crate::create::Project) -> Result<Op, String> {
        if let Some(op) = self.cleans(a) {
            return Ok(op);
        }
        let v = |p| self.val(p);
        let part = |how| {
            let mask = self.mask().ok_or("Pick a part of the spectrum first")?;
            let from = self.painted().map_or(0, |r| r.start);
            Ok::<_, String>(Op::Paint(Box::new(mask.moved(-(from as f64))), how))
        };
        Ok(match a {
            Act::Gain => Op::Gain(v(Par::Gain)),
            Act::Normalize => Op::Normalize(v(Par::Peak)),
            Act::Loudness => Op::Loudness(v(Par::Loudness)),
            Act::FadeIn => Op::Fade(self.fade(false)),
            Act::FadeOut => Op::Fade(self.fade(true)),
            Act::Reverse => Op::Reverse,
            Act::Invert => Op::Invert,
            Act::Centre => Op::Centre,
            Act::Even if self.side.is_some() => return Err("Pick both sides first".into()),
            Act::Even => Op::Even,
            Act::Swap => Op::Swap,
            Act::Mono => Op::Mono,
            Act::Width => Op::Width(v(Par::Width) / 100.0),
            Act::Silence => Op::Silence,
            Act::Stretch => {
                Op::Stretch(self.time(f64::from(v(Par::Length)) / 100.0, v(Par::Pitch) + v(Par::Cents) / 100.0))
            }
            Act::Speed => Op::Speed(f64::from(v(Par::Speed)) / 100.0),
            Act::FitTempo => {
                let g = self.heard()?.and_then(|h| h.grid).ok_or("No steady beat was heard in it")?;
                Op::Stretch(self.time(g.bpm / f64::from(song.bpm.max(20.0)), 0.0))
            }
            Act::FitBeats => {
                let secs = self.doc().secs(self.span().len());
                Op::Stretch(self.time(self.beats(song, secs) * song.seconds_per_step() * 4.0 / secs.max(1e-3), 0.0))
            }
            Act::FitKey => {
                let k = self.heard()?.and_then(|h| h.key).ok_or("No key was heard in it")?;
                let minor = crate::create::SCALES[song.scale.min(crate::create::SCALES.len() - 1)].1.contains(&3);
                Op::Stretch(self.time(1.0, f32::from(key_shift(k, song.root % 12, minor))))
            }
            Act::Erase => part(How::Level(0.0, 1.0))?,
            Act::Isolate => part(How::Level(1.0, 0.0))?,
            Act::BoxGain => part(How::Level(djsugar_studio::dsp::db_to_gain(v(Par::BoxGain)), 1.0))?,
            Act::Blend => part(How::Blend)?,
            Act::Effect => Op::Effect(Box::new(render::effect(song, &self.fx))),
            Act::Round => Op::Round,
            Act::Tune => {
                let steady = v(Par::Steady) / 100.0;
                let moved = self.tune.iter().flatten().filter(|b| b.by != 0.0 || steady > 0.0);
                let shift = |b: &Blob| tune::Shift { from: b.from, to: b.to, key: b.key, by: b.by };
                let notes: Vec<_> = moved.map(shift).collect();
                if notes.is_empty() {
                    return Err("Drag a note up or down, or turn Steady up, first".into());
                }
                Op::Tune { notes, steady, vowels: self.vowels }
            }
            // It needs the tone kept outside the document: see [`Create::ed_op`].
            Act::Match => return Err("Pick a sound to be like, and tap Like this".into()),
            Act::Tighten => self.tighten(song)?,
            Act::Shuffle => self.shuffle()?,
            Act::Drawn => Op::Shape(Box::new(Drawn { time: self.time(1.0, 0.0), ..self.drawn.clone() })),
            Act::Voice => Op::Voice(Voices::Only),
            Act::NoVoice => Op::Voice(Voices::Without),
            // The rest clean: see [`Session::cleans`].
            _ => return Err(String::new()),
        })
    }

    /// The sound's length and pitch changed as the Time tab stands.
    fn time(&self, ratio: f64, semis: f32) -> Time {
        Time { nature: self.nature, ratio, semis, vowels: self.vowels.then(|| self.val(Par::Vowels)) }
    }

    /// The beats of the song a span of `secs` is fitted to: those asked for, or as many whole ones as are nearest.
    fn beats(&self, song: &crate::create::Project, secs: f64) -> f64 {
        match self.val(Par::Beats) {
            0.0 => (secs / (song.seconds_per_step() * 4.0)).round().max(1.0),
            n => f64::from(n),
        }
    }

    /// Starts `op` over the selection, or each slice of it, on a thread of its own.
    fn work(&mut self, op: Op, want: Want) {
        let d = self.doc();
        let span = match (&op, &d.looped) {
            (Op::Shape(_) | Op::Tune { .. }, _) => 0..d.len(),
            (Op::Paint(m, _), _) if !m.strokes.is_empty() => self.painted().unwrap_or_else(|| self.span()),
            (Op::Round, Some(l)) if self.sel.is_none() => l.span.clone(),
            _ => self.span(),
        };
        self.work_on(op, want, span);
    }

    fn work_on(&mut self, op: Op, want: Want, span: Range<usize>) {
        let d = self.doc().clone();
        let (label, slower) = (op.name().to_owned(), op.slower(span.len()));
        // What was drawn, painted, tuned or cut lies where it was put: only the rest can be done elsewhere.
        let placed = match &op {
            Op::Shape(_) | Op::Bend(..) | Op::Shuffle(..) | Op::Tune { .. } => true,
            Op::Paint(m, _) => !m.strokes.is_empty(),
            _ => false,
        };
        if want == Want::Apply && !placed {
            self.last = Some(op.clone());
        }
        let parts = if self.each && !placed && op != Op::Round { d.regions(&span) } else { Vec::new() };
        let (own, side) = (span.clone(), self.side);
        let slot = away("create-edit", move || {
            let done = if parts.len() > 1 {
                op.each(d.rate, parts.len(), |k| d.read(parts[k].clone()))
            } else {
                let margin = (op.margin() * d.rate) as usize;
                let ends = own.start.saturating_sub(margin)..(own.end + margin).min(d.len());
                op.run(&d.read(ends.clone()), own.start - ends.start, ends.end - own.end)
            };
            let mut done = done?;
            if let Some(right) = side {
                done = done.on_side(right, d.read(own.clone()))?;
            }
            if want == Want::Rest {
                done = done.less(&d.read(own))?;
            }
            Ok(Got::Work(Done { slower, ..done }))
        });
        self.job = Some(Job { of: self.hist.id(), want, label, span, slot, since: crate::clock::now() });
    }

    /// Writes `files` (each a span of the document) in the background, to go to `to` once they are.
    fn save(&mut self, to: Where, files: Vec<(PathBuf, Range<usize>)>) {
        let mut d = self.doc().clone();
        if let Where::Keys | Where::Pads = to {
            d = d.sliced(&self.span());
        }
        let cut = matches!(to, Where::Channels | Where::Clips);
        let slot = away("create-keep", move || {
            for (path, r) in &files {
                if cut {
                    // Cut off in the middle, a slice is let down so it does not click.
                    let own = d.read(r.clone()).faded(0, (d.rate * 0.002) as usize);
                    let n = own.len();
                    write(path, &Doc::new(own), 0..n)?;
                } else {
                    write(path, &d, r.clone())?;
                }
            }
            Ok(Got::Files(files.into_iter().map(|f| f.0).collect()))
        });
        let span = self.span();
        let since = crate::clock::now();
        self.job = Some(Job { of: self.hist.id(), want: Want::Save(to), label: "Keep".into(), span, slot, since });
    }

    /// The tempo and key of the sound as it is now, once it has been listened to.
    fn heard(&self) -> Result<Option<Heard>, String> {
        if self.heard_of == Some(self.hist.id()) {
            return Ok(self.heard);
        }
        Err("Still listening to it: try again in a moment".into())
    }

    /// Listens again once the document has changed and nothing listens yet.
    fn listen(&mut self) {
        if let Some(got) = self.hearing.as_ref().and_then(taken) {
            (self.heard, self.hearing, self.heard_of) = (Some(got), None, self.heard_at);
        }
        if let Some(l) = self.louding.as_ref().and_then(taken) {
            (self.loud.1, self.louding) = (l, None);
        }
        let at = (self.hist.id(), self.span());
        if self.louding.is_none() && self.grab.is_none() && self.loud.0.as_ref() != Some(&at) {
            let d = self.doc().clone();
            self.loud = (Some(at.clone()), UNHEARD);
            let secs = d.secs(at.1.len());
            if secs > 0.0 && secs < LISTEN {
                self.louding = Some(away("create-loudness", move || {
                    let s = d.read(at.1);
                    // Too short a sound has no loudness of its own.
                    let loud = (secs >= 0.4).then(|| djsugar_studio::loudness::measure(&s.left, &s.right, s.rate));
                    (loud.map_or(f32::NEG_INFINITY, |l| l.integrated), level::lean(&s))
                }));
            }
        }
        let d = self.doc();
        let long = d.secs(d.len()) > LISTEN;
        if long {
            // What was heard was of another sound.
            (self.heard, self.heard_of, self.heard_at) = (None, Some(self.hist.id()), None);
        }
        if self.hearing.is_some() || self.heard_at == Some(self.hist.id()) || long {
            return;
        }
        let d = self.doc();
        let d = d.clone();
        self.heard_at = Some(self.hist.id());
        self.hearing = Some(away("create-hear", move || hear(&d)));
    }

    /// The spectrum's picture of the view as it is now, asked for when the one there is of another.
    fn look(&mut self) {
        if let Some(p) = self.drawing.as_ref().and_then(taken) {
            (self.pic, self.drawing) = (Some(p), None);
        }
        let mut sight = self.sight;
        (sight.long, sight.deep) = (self.val(Par::Look) as i8, self.val(Par::Depth));
        let of = (self.hist.id(), self.from, self.per, sight);
        if !self.spectral || self.drawing.is_some() || self.pic.as_ref().is_some_and(|p| p.of == of) {
            return;
        }
        // As many columns as the view has points, and rows as it is high, within a picture's most.
        let size = ((self.wave.w as usize).clamp(64, 1024), (self.wave.h as usize).clamp(64, 384));
        let per = self.per * f64::from(self.wave.w) / size.0 as f64;
        self.pics += 1;
        let (d, key) = (self.doc().clone(), PICTURE + self.pics);
        self.drawing = Some(away("create-spectrum", move || {
            let read = |at: i64, n: usize| {
                let from = at.max(0) as usize;
                let s = d.read(from..(at + n as i64).max(0) as usize);
                let mut x = vec![0.0; n];
                let skip = (from as i64 - at) as usize;
                x[skip.min(n)..].iter_mut().zip(s.left.iter().zip(&s.right)).for_each(|(x, (l, r))| *x = (l + r) * 0.5);
                x
            };
            let px = spectrum::picture(read, d.rate, (of.1, per), &sight, size.0, size.1);
            Picture { key, of, size, px: Some(px) }
        }));
    }

    /// Puts markers in `r`; the slices it is in then.
    fn marked(&mut self, label: &str, r: &Range<usize>, marks: Vec<usize>) -> usize {
        let mut d = self.doc().clone();
        // The span's own start needs none: a slice of nothing would come before it.
        let first = r.start + (d.rate * 0.01) as usize;
        d.set_marks(r, marks.into_iter().filter(|m| *m >= first));
        let n = d.regions(r).len();
        self.push(label, d);
        n
    }

    /// The points touches draw.
    fn points(&mut self) -> &mut Vec<(usize, f32)> {
        &mut self.drawn.lanes[self.drawing_level.unwrap_or_default() as usize]
    }

    /// The effect's knobs at its next or last ready-made setting; the one before the first is its own start.
    fn pick_preset(&mut self, by: i8) {
        let Some(kind) = crate::create::effect_kind(self.fx.kind) else { return };
        let all = kind.presets();
        self.preset = (self.preset as i32 + i32::from(by)).rem_euclid(all.len() as i32 + 1) as usize;
        self.fx = Insert::new(self.fx.kind);
        let Some(p) = self.preset.checked_sub(1).and_then(|k| all.get(k)) else { return };
        let descs = render::insert_descs(self.fx.kind);
        for &(i, v) in p.knobs {
            if let (Some(k), Some(d)) = (self.fx.knobs.get_mut(usize::from(i)), descs.get(usize::from(i))) {
                *k = d.to_unit(v);
            }
        }
    }

    /// Value `p`, `v` when it was taken, pulled by `(dx, dy)`: a step every few points, a tenth of one when `fine`.
    fn turn(&mut self, p: Par, v: f32, (dx, dy): (f32, f32), fine: bool) {
        let (_, step, lo, hi) = PARS[p as usize];
        let by = (dx - dy) / 10.0;
        let to = match p {
            // These are counted, not measured.
            Par::Grid | Par::Root | Par::Join | Par::Look | Par::Parts => v + (by * 0.5).round() * step,
            _ if fine => ((v + by * step * 0.1) / (step * 0.1)).round() * step * 0.1,
            _ => ((v + by * step) / step).round() * step,
        };
        self.vals[p as usize] = to.clamp(lo, hi);
    }

    /// How long cuts and pastes are led over, in words and in seconds.
    fn join(&self) -> (&'static str, f32) {
        JOINS[(self.val(Par::Join) as usize).min(JOINS.len() - 1)]
    }

    /// Whether it is being written, to go to its place.
    fn saves(&self) -> bool {
        self.job.as_ref().is_some_and(|j| matches!(j.want, Want::Save(_)))
    }

    fn dirty(&self) -> bool {
        self.hist.id() != self.kept || !self.waiting.is_empty()
    }
}

/// Points of the screen to a frame at the closest.
const MOST: f64 = 0.05;
/// The spectrum's pictures' names among the app's.
const PICTURE: u64 = 0x5bec_7000_0000_0000;
/// The least of a drag that picks a span, and how near an edge a finger takes it.
const PICKS: f32 = 5.0;
const NEAR: f32 = 16.0;
const TWICE: Duration = Duration::from_millis(350);
/// The most regions given channels of their own at once.
const CHANNELS: usize = 32;
/// The most slices put on the song at once.
const CLIPS: usize = 256;

impl Editor {
    pub fn busy(&self) -> bool {
        let working = |s: &Session| {
            !s.waiting.is_empty()
                || s.job.is_some()
                || s.hearing.is_some()
                || s.louding.is_some()
                || s.drawing.is_some()
        };
        self.opening.is_some() || self.listening.is_some() || self.open.as_ref().is_some_and(|s| working(s))
    }

    /// Another project is open: what was on its way into the last one is not put in it.
    pub fn let_go(&mut self) {
        let into = |j: &mut Job| matches!(j.want, Want::Save(to) if !matches!(to, Where::File | Where::Files));
        if let Some(e) = &mut self.open {
            e.job.take_if(into);
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some() || self.opening.is_some()
    }
}

impl Create {
    /// Whether the editor is what shows now.
    pub(super) fn editing(&self) -> bool {
        self.section == SOUND && self.editor.is_open()
    }

    /// Opens a sound that has no place of its own yet.
    pub(super) fn ed_open_file(&mut self, name: &str, path: PathBuf) {
        self.ed_open(Home::Nowhere, name.into(), path);
    }

    /// Keeps where a take just put in lies on disk, until the sound it is in is kept.
    pub(super) fn ed_safe(&mut self, file: Option<PathBuf>) {
        if let Some(e) = self.editor.open.as_deref_mut() {
            e.safe.extend(file);
        }
    }

    /// Whether the sound open can give way to another: not while it is recorded into, nor, unasked, when not kept.
    pub(super) fn ed_leaves(&mut self, s: &mut State) -> bool {
        if self.rec_edits() {
            say(s, "Recording: stop first".into());
            return false;
        }
        let Some(e) = self.editor.open.as_deref_mut() else { return true };
        if e.saves() {
            say(s, "Still keeping it".into());
            return false;
        }
        if e.dirty() && e.leaving.is_none_or(|at| at.elapsed() > Duration::from_secs(4)) {
            e.leaving = Some(crate::clock::now());
            say(s, format!("{} is not kept yet: tap again to leave it", e.name));
            return false;
        }
        true
    }

    fn ed_open(&mut self, home: Home, name: String, path: PathBuf) {
        self.editor.opening = Some((home, name, away("create-open", move || read(&path))));
        self.section = SOUND;
    }

    /// The loop region, or the whole song, as `strip` puts it out, rendered and opened.
    fn ed_bounce(&mut self, strip: usize) {
        let p = self.project.clone();
        let span = p.looped.filter(|(a, b)| b > a).unwrap_or((0, p.song_steps()));
        let name = p.strips.get(strip).filter(|_| strip > 0).map_or_else(|| p.name.clone(), |s| s.name.clone());
        let make = move || {
            let s = render::bounce(&p, strip, span, 48_000);
            if ops::peak(&s) < 1e-6 { Err("Nothing sounds there".into()) } else { Ok(Doc::new(s)) }
        };
        self.editor.opening = Some((Home::Nowhere, name, away("create-bounce", make)));
        self.section = SOUND;
        self.rec.shut_list();
    }

    fn ed_work(&mut self, op: Op, want: Want) {
        if let Some(e) = self.editor.open.as_deref_mut() {
            e.work(op, want);
        }
    }

    /// The work a button stands for, with the tone to match when that is it.
    fn ed_op(&self, a: Act) -> Result<Op, String> {
        let Some(e) = self.editor.open.as_deref() else { return Err(String::new()) };
        match &self.editor.like {
            Some((_, to)) if a == Act::Match => Ok(Op::Match(to.clone(), e.val(Par::Match) / 100.0)),
            _ => e.op(a, &self.project),
        }
    }

    /// A take recorded in the editor: put in at the cursor or over the selection, or opened when nothing is.
    pub(super) fn ed_take(&mut self, s: &mut State, x: Sample) {
        let Some(e) = self.editor.open.as_deref_mut() else {
            let mut e = Session::new(Home::Nowhere, "Take".into(), Doc::new(x));
            // It is nowhere else yet, so leaving it is asked about.
            e.kept = u64::MAX;
            self.editor.open = Some(Box::new(e));
            self.section = SOUND;
            return;
        };
        if e.job.is_some() {
            // What is being worked on lies where it lay: the take goes in after.
            e.waiting.push(x);
            return say(s, "The take goes in when the work is done".into());
        }
        e.remember();
        let mut d = e.doc().clone();
        let x = if x.rate == d.rate { x } else { ops::respeed(&x, f64::from(x.rate / d.rate)) };
        let r = e.sel.clone().unwrap_or(e.cursor..e.cursor);
        let n = x.len();
        d.replace(r.clone(), doc::whole(Sample { rate: d.rate, ..x }));
        e.sel = Some(r.start..r.start + n);
        e.push("Take", d);
        say(s, "The take is in, and picked".into());
    }

    /// What another press to open a sound would open, when that is the one open already.
    fn ed_same(&self, t: Ed) -> bool {
        let Some(e) = self.editor.open.as_deref() else { return false };
        let file = |c: &crate::create::Channel| match &c.sound {
            Sound::Sample(path, _) => Some(path.clone()),
            _ => None,
        };
        match (t, &e.home) {
            (Ed::Channel, Home::Channel(p)) => {
                self.project.channels.get(self.channel).and_then(file).as_ref() == Some(p)
            }
            (Ed::Clip, Home::Clip(p, at)) => {
                let clip = self.clip.and_then(|i| self.project.clips.get(i));
                clip.is_some_and(|c| c.at == *at && c.kind == Kind::Audio(p.clone()))
            }
            (Ed::Pad, Home::Pads(p, _)) => self.pad_file().as_ref() == Some(p),
            _ => false,
        }
    }

    pub(super) fn ed_press(&mut self, s: &mut State, t: Ed) {
        if matches!(t, Ed::Channel | Ed::Clip | Ed::Picked | Ed::Pad | Ed::Bounce(_)) {
            if self.ed_same(t) {
                self.section = SOUND;
                return;
            }
            if !self.ed_leaves(s) {
                return;
            }
        }
        match t {
            Ed::Channel => {
                if let Some(Sound::Sample(path, _)) = self.project.channels.get(self.channel).map(|c| &c.sound) {
                    let (path, name) = (path.clone(), self.project.channels[self.channel].name.clone());
                    self.ed_open(Home::Channel(path.clone()), name, path);
                }
                return;
            }
            Ed::Clip => {
                let clip = self.clip.and_then(|i| self.project.clips.get(i));
                if let Some((Kind::Audio(path), at)) = clip.map(|c| (c.kind.clone(), c.at)) {
                    self.ed_open(Home::Clip(path.clone(), at), super::stem(&path), path);
                }
                return;
            }
            Ed::Picked => {
                match self.picked.clone() {
                    Some((name, path)) => self.ed_open(Home::Nowhere, name, path),
                    None => say(s, "Pick a song or a sound first".into()),
                }
                return;
            }
            Ed::Pad => {
                if let Some(path) = self.pad_file() {
                    self.ed_open(Home::Pads(path.clone(), None), super::stem(&path), path);
                }
                return;
            }
            Ed::Bounce(strip) => return self.ed_bounce(usize::from(strip)),
            Ed::Rec if self.rec.recording() => return self.rec_end(s),
            Ed::Rec => return self.rec_begin(s, Dest::Editor),
            _ => {}
        }
        if self.ed_held(s, t) {
            return;
        }
        let tap = self.tap;
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        if t != Ed::Done {
            e.leaving = None;
        }
        // The document waits for the work on it: looking, hearing and how the next work is set go on meanwhile.
        let looks = matches!(
            t,
            Ed::Done
                | Ed::Play
                | Ed::Loop
                | Ed::Scrub
                | Ed::Overview
                | Ed::Spectrum
                | Ed::Snap
                | Ed::Zoom
                | Ed::All
                | Ed::Flags
                | Ed::FlagPage
                | Ed::Scale(_)
                | Ed::More
                | Ed::Tab(_)
                | Ed::Part(_)
                | Ed::Dirt(_)
                | Ed::KnobPage
                | Ed::Step(..)
                | Ed::Turn(_)
                | Ed::Knob(_)
                | Ed::Effect(_)
                | Ed::Preset(_)
                | Ed::Kind(_)
                | Ed::First
                | Ed::Smooth
                | Ed::Side
                | Ed::Curve
                | Ed::Vowels
                | Ed::Each
                | Ed::Changing
                | Ed::Overtones
        );
        if e.job.is_some() && !looks {
            return say(s, "Still working on the last one".into());
        }
        match t {
            Ed::Done if e.saves() => say(s, "Still keeping it".into()),
            Ed::Done => {
                if e.dirty() && e.leaving.is_none_or(|at| at.elapsed() > Duration::from_secs(4)) {
                    e.leaving = Some(crate::clock::now());
                    return say(s, "Not kept yet: tap Done again to leave it".into());
                }
                Create::rec_safe_done(std::mem::take(&mut e.safe));
                self.editor.open = None;
                if let Some(d) = &mut self.booth {
                    d.stop();
                }
            }
            Ed::Play => self.ed_play(s),
            Ed::Loop => {
                e.looped ^= true;
                if self.booth.as_ref().is_some_and(|b| b.playing().is_some()) {
                    self.ed_sound(s, None);
                }
            }
            Ed::Spectrum => {
                // The wave, the spectrum, the wave over the spectrum, and round.
                (e.spectral, e.both, e.lent) = (!e.both, e.spectral && !e.both, false);
                (e.band, e.probe) = (None, None);
                e.strokes.clear();
            }
            Ed::Snap => {
                e.snap = match e.snap {
                    Snap::Off => Snap::Zero,
                    Snap::Zero => Snap::Beat,
                    Snap::Beat => Snap::Marks,
                    Snap::Marks => Snap::Off,
                }
            }
            Ed::Zoom => e.closer(),
            Ed::First => e.first ^= true,
            Ed::All => {
                e.sel = Some(0..e.doc().len()).filter(|r| !r.is_empty());
                e.band = None;
            }
            Ed::History => (e.list, e.flagging) = (!e.list, false),
            Ed::Flags => (e.flagging, e.list) = (!e.flagging, false),
            Ed::FlagPage => e.flag_page += 1,
            Ed::Flag(i) => {
                e.go_flag(usize::from(i));
                // What plays goes on from there.
                if self.booth.as_ref().is_some_and(|b| b.playing().is_some()) {
                    self.ed_sound(s, None);
                }
            }
            Ed::Unflag(i) => e.drop_flag(usize::from(i)),
            Ed::Region => match e.add_parts() {
                0 => say(s, "Drag over a part first, or mark some slices".into()),
                1 => say(s, "A region: Markers names it".into()),
                n => say(s, format!("{n} regions")),
            },
            Ed::Go(i) => {
                e.list = false;
                e.go(usize::from(i));
            }
            Ed::Tab(n) => {
                (e.tab, e.rows) = (usize::from(n), 0);
                // Painting is done on the spectrum, which goes again with the tab if it came with it.
                if e.tab == PAINT && !e.spectral {
                    (e.spectral, e.lent) = (true, true);
                } else if e.tab != PAINT && e.lent {
                    (e.spectral, e.both, e.lent, e.band) = (false, false, false, None);
                    e.strokes.clear();
                }
            }
            Ed::Brush(on) => {
                (e.brush, e.band) = (on, None);
                e.strokes.clear();
            }
            Ed::Unpaint => {
                (e.sel, e.band) = (None, None);
                e.strokes.clear();
            }
            Ed::Overtones => e.overtones ^= true,
            Ed::Scale(by) => {
                let n = Scale::ALL.len() as i32;
                e.sight.scale = Scale::ALL[(e.sight.scale as i32 + i32::from(by)).rem_euclid(n) as usize];
                e.sight.seen = (0.0, 1.0);
            }
            Ed::More => e.rows += 1,
            Ed::Wave => e.press(tap, self.fine_drag),
            Ed::Overview => {
                let n = e.doc().len() as f64;
                let at = f64::from((tap.0 - e.over.x) / e.over.w.max(1.0)) * n;
                let wide = e.per * f64::from(e.wave.w);
                // Taken where it is held, or brought there.
                let hold = if (e.from..e.from + wide).contains(&at) { at - e.from } else { wide * 0.5 };
                e.grab = Some(Grab::Overview(hold));
                e.view(at - hold, e.per);
            }
            Ed::Cut
            | Ed::Copy
            | Ed::Delete
            | Ed::Crop
            | Ed::Paste
            | Ed::PasteMix
            | Ed::Over
            | Ed::Repeat
            | Ed::Blank => self.ed_clip(s, t),
            Ed::Smooth => {
                self.editor.rough ^= true;
                if self.editor.rough {
                    say(s, "Cuts are left as they fall".into());
                }
            }
            Ed::Side => {
                e.side = match e.side {
                    None => Some(false),
                    Some(false) => Some(true),
                    Some(true) => None,
                }
            }
            Ed::Pick(p) => {
                let grid = self.project.seconds_per_step() * f64::from(e.val(Par::Grid).exp2());
                if let Err(why) = e.pick(p, grid * f64::from(e.doc().rate)) {
                    say(s, why.into());
                }
            }
            Ed::Do(a) | Ed::Try(a) | Ed::Rest(a) => {
                if e.doc().is_empty() {
                    return;
                }
                let first = e.first && matches!(t, Ed::Do(a) if a != Act::Drawn);
                match self.ed_op(a) {
                    Ok(op) if first => {
                        self.ed_work(op, Want::Try);
                        say(s, "Only heard: tap Hear first again, and work is put on".into());
                    }
                    Ok(op) => self.ed_work(
                        op,
                        match t {
                            Ed::Try(_) => Want::Try,
                            Ed::Rest(_) => Want::Rest,
                            _ => Want::Apply,
                        },
                    ),
                    Err(why) => say(s, why),
                }
            }
            Ed::Step(p, by) => {
                let (_, step, lo, hi) = PARS[p as usize];
                let v = &mut e.vals[p as usize];
                *v = (*v + f32::from(by) * step).clamp(lo, hi);
            }
            Ed::Turn(p) => e.grab = Some(Grab::Par(p, e.val(p))),
            Ed::Curve => e.s_curve ^= true,
            Ed::Effect(by) => {
                let n = EffectKind::ALL.len() as i32;
                let kind = (i32::from(e.fx.kind) - 1 + i32::from(by)).rem_euclid(n) + 1;
                (e.fx, e.page, e.preset) = (Insert::new(kind as u8), 0, 0);
            }
            Ed::Knob(n) => e.grab = e.fx.knobs.get(usize::from(n)).map(|v| Grab::Knob(n, *v)),
            Ed::KnobPage => e.page += 1,
            Ed::Preset(by) => e.pick_preset(by),
            Ed::Draw(lane) => (e.tab, e.drawing_level) = (LEVEL, (e.drawing_level != Some(lane)).then_some(lane)),
            Ed::Kind(by) => {
                let n = Nature::ALL.len() as i32;
                e.nature = Nature::ALL[(e.nature as i32 + i32::from(by)).rem_euclid(n) as usize];
            }
            Ed::Vowels => e.vowels ^= true,
            Ed::Each => {
                e.each ^= true;
                if e.each && e.doc().regions(&e.span()).len() < 2 {
                    say(s, "Work goes to each slice by itself: mark some with Beats, Hits or Mark".into());
                }
            }
            Ed::Again => {
                if let Some(op) = e.last.clone() {
                    e.work(op, if e.first { Want::Try } else { Want::Apply });
                }
            }
            Ed::Dirt(d) => (e.dirt, e.rows) = (d, 0),
            Ed::Changing => (e.changing, e.noise) = (!e.changing || e.noise.is_some(), None),
            Ed::Learn => {
                e.noise = match (&e.noise, &e.sel) {
                    (Some(_), _) => None,
                    (None, Some(r)) if r.len() < spectrum::window(e.doc().rate) * 2 => {
                        return say(s, "Pick a little more of the noise: a fifth of a second at least".into());
                    }
                    (None, Some(r)) => {
                        // Half a minute tells all there is to a noise.
                        let end = r.end.min(r.start + (e.doc().rate * 30.0) as usize);
                        Some(Box::new(spectrum::Print::of(&e.doc().read(r.start..end), true)))
                    }
                    (None, None) => return say(s, "Pick a part with only the noise in it".into()),
                };
            }
            Ed::Mark => {
                let (at, near) = (e.cursor, (e.per * 6.0) as usize);
                let mut d = e.doc().clone();
                d.toggle_mark(at, near);
                e.push("Mark", d);
            }
            Ed::Unmark => {
                let mut d = e.doc().clone();
                d.clear_marks(&e.span());
                e.push("Clear marks", d);
            }
            Ed::Part(p) => (e.part, e.rows) = (p, 0),
            Ed::Pull => e.pulling ^= true,
            Ed::Beats | Ed::Hits | Ed::Notes | Ed::Grid | Ed::Pauses | Ed::Even => self.ed_marks(s, t),
            Ed::Tune if e.tune.take().is_some() => {}
            Ed::Tune => {
                let d = e.doc().clone();
                if d.secs(d.len()) > TUNES {
                    return say(s, "Too long to hear its notes: crop it to a few minutes".into());
                }
                // A voice with its notes moved keeps its mouth, unless told otherwise.
                (e.tab, e.spectral, e.drawing_level, e.vowels) = (TIME, false, None, true);
                let listen = move || {
                    let s = d.read(0..d.len());
                    let note = |n: &djsugar_studio::pitch::Sung| Blob {
                        from: n.from,
                        to: n.to,
                        key: djsugar_studio::pitch::note(&s, n.from, n.to).unwrap_or(f32::from(n.key)),
                        by: 0.0,
                    };
                    Ok(Got::Tune(djsugar_studio::pitch::tune(&s).iter().map(note).collect()))
                };
                let (span, slot) = (e.span(), away("create-tune", listen));
                let since = crate::clock::now();
                e.job = Some(Job {
                    of: e.hist.id(),
                    want: Want::Mark,
                    label: "Hearing its notes".into(),
                    span,
                    slot,
                    since,
                });
            }
            Ed::InKey | Ed::InTune => {
                let (root, scale) = (self.project.root, self.project.scale);
                let pull = e.val(Par::Pull) / 100.0;
                for b in e.tune.iter_mut().flatten() {
                    let near = |k: &i32| (*k as f32 - b.key).abs();
                    let all = (b.key as i32 - 7..=b.key as i32 + 8).filter(|k| (0..128).contains(k));
                    let ok = |k: &i32| t == Ed::InTune || crate::create::in_scale(*k as u8, root, scale);
                    let to = all.filter(ok).min_by(|a, b| near(a).total_cmp(&near(b)));
                    b.by = to.map_or(0.0, |k| (k as f32 - b.key) * pull);
                }
            }
            Ed::AsSung => {
                e.tune.iter_mut().flatten().for_each(|b| b.by = 0.0);
                e.vals[Par::Steady as usize] = PARS[Par::Steady as usize].0;
            }
            Ed::SetLoop => {
                let mut d = e.doc().clone();
                let root = e.val(Par::Root) as u8;
                d.looped = match (e.sel.clone(), &d.looped) {
                    (Some(span), _) => Some(cue::Looped { span, root }),
                    (None, Some(_)) => None,
                    (None, None) => return say(s, "Drag over the part to go round".into()),
                };
                let label = if d.looped.is_some() { "Set loop" } else { "No loop" };
                e.push(label, d);
            }
            Ed::Like => {
                if self.editor.like.take().is_some() {
                    return;
                }
                let (d, span, name) = (e.doc().clone(), e.span(), e.name.clone());
                let tone = move || {
                    let s = d.read(span);
                    Box::new(djsugar_studio::loudness::measure(&s.left, &s.right, s.rate).spectrum)
                };
                self.editor.listening = Some((name, away("create-tone", tone)));
            }
            Ed::Scrub if e.job.is_none() && e.take_flag(tap.0, tap.1) => {}
            Ed::Scrub => {
                let at = e.frame_at(tap.0);
                e.grab = Some(Grab::Scrub);
                if self.start(s)
                    && let (Some(e), Some(desk)) = (self.editor.open.as_deref(), &mut self.booth)
                {
                    desk.scrub(&e.doc().pieces, e.doc().rate, at);
                }
            }
            Ed::Keys => self.ed_save(s, Where::Keys),
            Ed::Pads => self.ed_save(s, Where::Pads),
            Ed::Channels => self.ed_save(s, Where::Channels),
            Ed::Keep => self.ed_save(s, Where::Home),
            Ed::NewChannel => self.ed_save(s, Where::Channel),
            Ed::ToSong => self.ed_save(s, Where::Song),
            Ed::Clips => self.ed_save(s, Where::Clips),
            Ed::ToFile => self.ed_save(s, Where::File),
            Ed::Files => self.ed_save(s, Where::Files),
            Ed::Channel | Ed::Clip | Ed::Pad | Ed::Rec | Ed::Picked | Ed::Bounce(_) => {}
        }
    }

    /// Cut, copy, paste and the rest that only moves sound about.
    fn ed_clip(&mut self, s: &mut State, t: Ed) {
        let beat = self.project.seconds_per_step() * 4.0;
        let smooth = !self.editor.rough;
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let over = e.join().1;
        e.remember();
        let mut d = e.doc().clone();
        if t == Ed::Blank {
            if d.rate == 0.0 {
                d.rate = 48_000.0;
            }
            let at = e.sel.as_ref().map_or(e.cursor, |r| r.start);
            let n = e.sel.as_ref().map_or((beat * f64::from(d.rate)) as usize, |r| r.len());
            d.replace(at..at, doc::whole(doc::silence(d.rate, n)));
            if smooth {
                d.soften(at);
                d.soften(at + n);
            }
            (e.sel, e.cursor) = (Some(at..at + n), at);
            return e.push("Insert silence", d);
        }
        if let Ed::Paste | Ed::PasteMix | Ed::Over = t {
            let Some((rate, pieces)) = self.editor.clip.clone() else {
                return say(s, "Nothing was cut or copied".into());
            };
            let long = doc::length(&pieces);
            let d_rate = if d.rate > 0.0 { d.rate } else { rate };
            let pieces = if rate == d_rate {
                pieces
            } else {
                let x = ops::respeed(&doc::join(rate, &pieces), f64::from(rate / d_rate));
                doc::whole(Sample { rate: d_rate, ..x })
            };
            d.rate = d_rate;
            let r = e.sel.clone().unwrap_or(e.cursor..e.cursor);
            let n = doc::length(&pieces);
            let label = match t {
                Ed::Paste => {
                    d.replace(r.clone(), pieces);
                    "Paste"
                }
                Ed::Over => {
                    // What reaches past the end makes it longer.
                    let fit = (d.len() - r.start).min(n);
                    d.replace(r.start..r.start + fit, doc::cut(&pieces, &(0..fit)));
                    d.replace(r.start + fit..r.start + fit, doc::cut(&pieces, &(fit..n)));
                    "Paste over"
                }
                _ => {
                    d.mix(r.start, &doc::join(d_rate, &pieces));
                    "Mix in"
                }
            };
            // What goes by the sound that was copied goes by it here too.
            if t != Ed::PasteMix
                && let Some((from, was)) = self.editor.from.as_ref().filter(|f| f.1 == long)
            {
                d.whence.pasted(r.start, n, from, *was);
            }
            if smooth && t != Ed::PasteMix {
                d.lead(r.start, over);
                d.lead(r.start + n, over);
            }
            e.sel = Some(r.start..r.start + n);
            return e.push(label, d);
        }
        let Some(r) = e.sel.clone() else { return say(s, "Drag over a part first".into()) };
        if let Ed::Cut | Ed::Copy = t {
            self.editor.clip = Some((d.rate, d.slice(r.clone())));
            self.editor.from = Some((d.whence.copied(&r), r.len()));
        }
        let label = match t {
            Ed::Copy => return say(s, format!("{} copied", clock(d.secs(r.len())))),
            Ed::Crop => {
                d.crop(r);
                (e.cursor, e.sel) = (0, None);
                "Crop"
            }
            Ed::Repeat => {
                let (at, n) = (r.end, r.len());
                d.replace(at..at, d.slice(r));
                if smooth {
                    d.lead(at, over);
                    d.lead(at + n, over);
                }
                (e.cursor, e.sel) = (at, Some(at..at + n));
                e.show(&(at..at));
                "Repeat"
            }
            _ => {
                d.replace(r.clone(), Vec::new());
                if smooth {
                    d.lead(r.start, over);
                }
                (e.cursor, e.sel) = (r.start, None);
                if t == Ed::Cut { "Cut" } else { "Delete" }
            }
        };
        e.push(label, d);
    }

    /// Markers in the selection: on the beats heard in it, at even steps of the song's tempo, or, listened for off
    /// the screen's thread, where something is struck or a tune's notes change.
    fn ed_marks(&mut self, s: &mut State, t: Ed) {
        let step = self.project.seconds_per_step();
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let (r, d) = (e.span(), e.doc().clone());
        let sense = e.val(Par::Sense) / 100.0;
        let quiet = djsugar_studio::dsp::db_to_gain(e.val(Par::Gate));
        let (label, marks): (_, Vec<usize>) = match t {
            Ed::Beats => {
                let g = match e.heard() {
                    Ok(h) => h.and_then(|h| h.grid),
                    Err(why) => return say(s, why),
                };
                let Some(g) = g else { return say(s, "No steady beat was heard in it".into()) };
                let beat = g.beat_frames(d.rate as u32);
                let first = g.first_beat - (g.first_beat / beat).floor() * beat;
                let all = (0..).map(|k| (first + f64::from(k) * beat) as usize);
                ("Mark beats", all.take_while(|m| *m < r.end).collect())
            }
            Ed::Even => {
                let n = e.val(Par::Parts).exp2() as usize;
                ("Cut evenly", (1..n).map(|k| r.start + k * r.len() / n).collect())
            }
            Ed::Grid => {
                let per = step * f64::from(e.val(Par::Grid).exp2()) * f64::from(d.rate);
                let all = (1..).map(|k| r.start + (f64::from(k) * per) as usize);
                ("Mark a grid", all.take_while(|m| *m < r.end).collect())
            }
            _ => {
                let (from, own) = (r.start, r.clone());
                let listen = move || {
                    let s = d.read(own);
                    let at = match t {
                        Ed::Notes => djsugar_studio::pitch::tune(&s).iter().map(|n| n.from).collect(),
                        Ed::Pauses => ops::returns(&s, quiet),
                        _ => Onsets::find(&s).at(sense),
                    };
                    Ok(Got::Marks(at.into_iter().map(|m| m + from).collect()))
                };
                let label = match t {
                    Ed::Notes => "Mark notes",
                    Ed::Pauses => "Mark pauses",
                    _ => "Mark hits",
                };
                let (slot, since) = (away("create-marks", listen), crate::clock::now());
                e.job = Some(Job { of: e.hist.id(), want: Want::Mark, label: label.into(), span: r, slot, since });
                return;
            }
        };
        let n = e.marked(label, &r, marks);
        say(s, format!("{n} slices"));
    }

    /// Plays the selection, or on from the cursor; or stops.
    fn ed_play(&mut self, s: &mut State) {
        if let Some(b) = self.booth.as_mut().filter(|b| b.playing().is_some()) {
            return b.stop();
        }
        self.ed_sound(s, None);
    }

    /// Plays `other` whole, or the document from where it is to be heard.
    fn ed_sound(&mut self, s: &mut State, other: Option<(f32, Vec<Piece>)>) {
        if !self.start(s) {
            return;
        }
        let (Some(e), Some(desk)) = (self.editor.open.as_deref_mut(), &mut self.booth) else { return };
        e.preview = other.is_some();
        if let Some((rate, pieces)) = other {
            return desk.play(&pieces, rate, 0..doc::length(&pieces), e.looped);
        }
        let n = e.doc().len();
        let round = e.doc().looped.as_ref().filter(|_| e.looped).map(|l| l.span.clone());
        let span = e.sel.clone().or(round).unwrap_or(if e.cursor + 1 >= n { 0..n } else { e.cursor..n });
        desk.play(&e.doc().pieces, e.doc().rate, span, e.looped);
    }

    /// Writes the document, or the selection, and sends it where it goes once written.
    fn ed_save(&mut self, s: &mut State, to: Where) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let all = 0..e.doc().len();
        if all.is_empty() {
            return say(s, "There is nothing in it".into());
        }
        let safe = tidy(&e.name);
        if to == Where::Files {
            let parts = e.each_part();
            if parts.len() < 2 {
                return say(s, "Mark some slices or name some regions first".into());
            }
            let format = crate::settings::format_of(&s.settings, crate::settings::Opt::SongFormat);
            let (d, span) = (e.doc().clone(), e.span());
            let slot = away("create-keep", move || {
                let dir = crate::prepare::mix::export::default_dir();
                let one = |(r, part): (Range<usize>, String)| {
                    let s = d.read(r);
                    let frames: Vec<f32> = s.left.iter().zip(&s.right).flat_map(|(l, r)| [*l, *r]).collect();
                    render::keep(&dir, &format!("{safe} {}", tidy(&part)), format, d.rate as u32, &frames)
                };
                parts.into_iter().map(one).collect::<Result<_, _>>().map(Got::Files)
            });
            let since = crate::clock::now();
            e.job = Some(Job { of: e.hist.id(), want: Want::Save(to), label: "Save each".into(), span, slot, since });
            return;
        }
        if to == Where::File {
            let format = crate::settings::format_of(&s.settings, crate::settings::Opt::SongFormat);
            let (pieces, rate) = (e.doc().slice(e.span()), e.doc().rate);
            let span = e.span();
            let slot = away("create-keep", move || {
                let dir = crate::prepare::mix::export::default_dir();
                let s = doc::join(rate, &pieces);
                let frames: Vec<f32> = s.left.iter().zip(&s.right).flat_map(|(l, r)| [*l, *r]).collect();
                render::keep(&dir, &safe, format, rate as u32, &frames).map(|f| Got::Files(vec![f]))
            });
            let since = crate::clock::now();
            e.job = Some(Job { of: e.hist.id(), want: Want::Save(to), label: "Save".into(), span, slot, since });
            return;
        }
        let Some(dir) = super::sound::own_dir("edits") else { return say(s, "No room to keep it".into()) };
        let stamp = super::sound::stamp();
        let file = |k: usize| dir.join(format!("{safe}-{stamp}-{k}.wav"));
        let spans = match to {
            Where::Home => vec![all],
            Where::Channels | Where::Clips => e.doc().clone().sliced(&e.span()).regions(&e.span()),
            _ => vec![e.span()],
        };
        if matches!(to, Where::Keys | Where::Pads) && e.doc().clone().sliced(&e.span()).regions(&e.span()).len() < 2 {
            return say(s, "Cut it into slices first, with Hits or Beats".into());
        }
        let most = if to == Where::Channels { CHANNELS } else { CLIPS };
        if matches!(to, Where::Channels | Where::Clips) && !(2..=most).contains(&spans.len()) {
            return say(s, format!("Mark 2 to {most} slices first, with Beats, Hits or Mark"));
        }
        e.save(to, spans.into_iter().enumerate().map(|(k, r)| (file(k + 1), r)).collect());
    }

    /// What marker or part `i` is called, to be typed over.
    pub(super) fn ed_flag_name(&mut self, i: usize) -> Option<String> {
        let e = self.editor.open.as_deref_mut()?;
        e.named = e.flag_span(i);
        e.flag_name(i)
    }

    pub(super) fn ed_named(&mut self, name: &str) {
        if let Some(e) = self.editor.open.as_deref_mut()
            && let Some(i) = e.named.take().and_then(|span| e.flag_at(&span))
        {
            e.name_flag(i, name);
        }
    }

    /// Puts what was written where it goes.
    fn ed_saved(&mut self, s: &mut State, to: Where, of: u64, span: &Range<usize>, files: Vec<PathBuf>) {
        let Some(e) = self.editor.open.as_deref() else { return };
        let cut = matches!(to, Where::Keys | Where::Pads | Where::Channels | Where::Clips);
        let d = e.doc().clone();
        let (d, name, mut home) = (if cut { d.sliced(span) } else { d }, e.name.clone(), e.home.clone());
        let Some(path) = files.first().cloned() else { return };
        let mut next = Played::next(path.clone(), &d);
        if to == Where::File {
            let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            s.scan();
            return say(s, format!("Saved {file} to the library"));
        }
        if to == Where::Files {
            s.scan();
            return say(s, format!("Saved {} files to the library", files.len()));
        }
        self.edit();
        let per = self.project.seconds_per_step();
        let ticks = |frames: usize| (d.secs(frames) / per * f64::from(STEP)).round() as u32;
        let told = match to {
            Where::Home => match self.ed_home(&mut home, &d, &path, &mut next) {
                Some(how) => format!("{name} is kept{how}"),
                None => {
                    // Where it came from is gone: this is its home from now on.
                    home = Home::Nowhere;
                    self.channel = self.project.add_channel(&name, Sound::Sample(path.clone(), Default::default()));
                    format!("{name} is a channel")
                }
            },
            Where::Song => {
                let len = d.secs(span.len()) / per;
                let (at, len) = (self.cursor, (len.ceil() as u32).max(1));
                self.clip = Some(self.project.add_take(None, path.clone(), at, len));
                self.section = SONG;
                format!("{name} is on the song")
            }
            Where::Clips => {
                let track = self.project.clips.iter().map(|c| c.track + 1).max().unwrap_or(0);
                let regions = d.regions(span);
                let step = |f: usize| (d.secs(f - span.start) / per).round() as u32;
                let mut last = None;
                for (f, r) in files.iter().zip(&regions) {
                    // Two on one step would hide each other.
                    let at = last.map_or(0, |l: u32| l + 1).max(step(r.start));
                    last = Some(at);
                    let len = step(r.end).max(at + 1) - at;
                    let mut c = crate::create::Clip::new(track, self.cursor + at, len, Kind::Audio(f.clone()));
                    d.name_of(r).unwrap_or_default().clone_into(&mut c.name);
                    self.project.clips.push(c);
                }
                self.section = SONG;
                format!("{} slices on the song, each a clip", regions.len())
            }
            Where::Keys => {
                let edit = crate::create::sound::Edit { slicing: Slicing::Marks, ..Default::default() };
                let regions = d.regions(span);
                self.channel = self.project.add_channel(&name, Sound::Sample(path.clone(), edit));
                let notes = regions.iter().enumerate().map_while(|(k, r)| {
                    let key = u8::try_from(k).ok()?.checked_add(djsugar_studio::instrument::FIRST_SLICE_KEY)?;
                    let at = ticks(r.start - span.start);
                    (key < 128).then(|| Note::new(at, ticks(r.end - span.start).max(at + 1) - at, key, 100))
                });
                let notes = notes.collect();
                self.project.patterns[self.pattern].notes[self.channel] = notes;
                self.section = super::PIANO;
                self.roll.centre = true;
                format!("{} slices on the keys, played by the pattern", regions.len())
            }
            Where::Pads => {
                let mut regions = d.regions(span);
                let all = regions.len();
                regions.truncate(PADS);
                let share = |f: usize| ((f - span.start) as f64 / span.len().max(1) as f64) as f32;
                let parts: Vec<(f32, f32)> = regions.iter().map(|r| (share(r.start), share(r.end))).collect();
                let mut kit = Kit::slices(&path, &parts, None);
                for (pad, r) in kit.pads.iter_mut().zip(&regions) {
                    if let Some(own) = d.name_of(r) {
                        own.clone_into(&mut pad.name);
                    }
                }
                self.channel = self.project.add_channel(&name, Sound::Kit(kit));
                let notes = regions.iter().enumerate().map(|(k, r)| {
                    let at = ticks(r.start - span.start);
                    Note::new(at, ticks(r.end - span.start).max(at + 1) - at, Kit::key(k), 100)
                });
                self.project.patterns[self.pattern].notes[self.channel] = notes.collect();
                self.section = super::RACK;
                match all - regions.len() {
                    0 => format!("{all} slices on pads, played by the pattern"),
                    left => format!("{} slices on pads; {left} more did not fit", regions.len()),
                }
            }
            Where::Channels => {
                let regions = d.regions(span);
                let len = self.project.patterns[self.pattern].len;
                for (k, (f, r)) in files.iter().zip(&regions).enumerate() {
                    let own = d.name_of(r).map_or_else(|| format!("{name} {}", k + 1), str::to_owned);
                    let c = self.project.add_channel(&own, Sound::Sample(f.clone(), Default::default()));
                    let step = (ticks(r.start - span.start) + STEP / 2) / STEP;
                    if step < len {
                        self.project.patterns[self.pattern].steps[c][step as usize] = 100;
                    }
                }
                self.section = super::RACK;
                format!("{} slices, each a channel", regions.len())
            }
            Where::Channel | Where::File | Where::Files => {
                self.channel = self.project.add_channel(&name, Sound::Sample(path.clone(), Default::default()));
                format!("{name} is a new channel")
            }
        };
        if let Some(e) = self.editor.open.as_deref_mut()
            && to == Where::Home
        {
            e.kept = of;
            e.base = (d.len(), d.whence.clone());
            if e.waiting.is_empty() {
                Create::rec_safe_done(std::mem::take(&mut e.safe));
            }
            e.home = match &home {
                Home::Clip(_, at) => Home::Clip(path, *at),
                Home::Pads(_, before) if next.anywhere() => {
                    next.before = before.clone();
                    Home::Pads(path, Some(Box::new(next)))
                }
                _ => Home::Channel(path),
            };
        }
        self.start(s);
        say(s, told);
    }

    /// The channel or clip that played the file the document was read from plays `path` now, and a
    /// word on what that changed; none when it is gone. What of the file it played, it plays still, wherever that is.
    fn ed_home(&mut self, home: &mut Home, d: &Doc, path: &Path, next: &mut Played) -> Option<&'static str> {
        let (long, base) = self.editor.open.as_deref()?.base.clone();
        let n = d.len().max(1) as f64;
        match home {
            Home::Channel(was) => {
                let mut found = false;
                for c in &mut self.project.channels {
                    let Sound::Sample(p, e) = &mut c.sound else { continue };
                    if p != was {
                        continue;
                    }
                    found = true;
                    path.clone_into(p);
                    if (e.start, e.end) != (0.0, 1.0) {
                        let of = |share: f32| f64::from(share) * long as f64;
                        let now = d.whence.since(&base, &(of(e.start)..of(e.end)));
                        (e.start, e.end) = match now {
                            Some((r, true)) => ((r.start / n) as f32, (r.end / n) as f32),
                            // Dealt out among the rest, no one part is it any more.
                            Some(_) => (e.start, e.end),
                            None => (0.0, 1.0),
                        };
                    }
                }
                found.then_some("")
            }
            Home::Pads(_, None) => None,
            Home::Pads(_, Some(played)) => {
                let ids = self.project.engine_ids().0;
                // As it was last kept, or as before that where the song was taken back.
                let put = std::iter::successors(Some(&*played), |p| p.before.as_ref()).any(|played| {
                    let all = self.project.channels.iter_mut().zip(&ids).filter_map(|(c, id)| match &mut c.sound {
                        Sound::Kit(k) => played.put(k, *id, d, next).then_some(()),
                        _ => None,
                    });
                    all.count() > 0
                });
                put.then_some("")
            }
            Home::Clip(was, at) => {
                let clips = &self.project.clips;
                let plays = |c: &crate::create::Clip| c.kind == Kind::Audio(was.clone());
                // Moved along the song meanwhile, it is found by its sound when no other plays that.
                let here = clips.iter().position(|c| c.at == *at && plays(c));
                let alone = || clips.iter().position(plays).filter(|_| clips.iter().filter(|c| plays(c)).count() == 1);
                let i = here.or_else(alone)?;
                let mut song = render::tempo_map(&self.project, 0);
                song.prepare(f64::from(d.rate));
                // The tempo a fitted sound goes by: its own, or the one heard in it.
                let heard = self.list.waves.get(was, true).1;
                let c = &mut self.project.clips[i];
                let own = if c.tempo > 0.0 { Some(f64::from(c.tempo)) } else { heard };
                *at = c.at;
                for t in c.takes.iter_mut().filter(|t| *t == was) {
                    path.clone_into(t);
                }
                c.kind = Kind::Audio(path.to_owned());
                if c.fit && own.is_none() {
                    // No beat is heard in it: it fills its clip, whatever it is.
                    return Some("");
                }
                // Frames of the sound to its ticks on the song, as they are played: a fitted one goes by its beats, any
                // other by the time there is from its start, counted by the tempo at the clip before the song's own.
                let (at, off, len) = (f64::from(c.at_ticks()), f64::from(c.offset_ticks()), f64::from(c.len_ticks()));
                let beat = |bpm: f64| 15.0 / bpm.max(20.0) * f64::from(d.rate) / f64::from(STEP);
                let place = |tick: f64| song.sample_at(tick * render::TICK as f64);
                let tick = |frame: f64| song.tick_at(frame) / render::TICK as f64;
                let here = beat(song.bpm_at((at * render::TICK as f64) as i64));
                let fast = f64::from(c.speed);
                let fit = own.filter(|_| c.fit).map(beat);
                let skipped = match fit {
                    Some(per) => off * per,
                    None if off <= at => place(at) - place(at - off),
                    None => off * here,
                };
                let shown = fit.map_or_else(|| place(at + len) - place(at), |per| len * per);
                // Stretched, its own tempo is another; it is told from now on, not heard again.
                let long = long as f64;
                let (a, b) = (skipped * fast, (skipped + shown) * fast);
                // Backwards, it is counted from the end.
                let of = if c.reverse { long - b..long - a } else { a..b };
                let slower = d.whence.slower(&base, &of);
                let fitted = own.filter(|_| c.fit).map(|bpm| bpm / slower);
                c.tempo = fitted.map_or(c.tempo / slower as f32, |bpm| bpm as f32);
                let fitted = fitted.map(beat);
                let to_off = |frames: f64| match fitted {
                    Some(per) => frames / per,
                    None if frames <= place(at) => at - tick(place(at) - frames),
                    None => frames / here,
                };
                let to_len = |frames: f64, fit: Option<f64>| {
                    fit.map_or_else(|| tick(place(at) + frames) - at, |per| frames / per)
                };
                if off == 0.0 && (to_len(long / fast, fit) - len).abs() <= f64::from(STEP) {
                    // One that showed all of the sound shows all of it still.
                    let steps = (to_len(n / fast, fitted) / f64::from(STEP) - 1e-6).ceil() as u32;
                    c.set_ticks(c.at_ticks(), (steps * STEP).max(STEP), 0);
                } else {
                    if let (Some((was, _)), Some((now, true))) = (base.since(&base, &of), d.whence.since(&base, &of)) {
                        let by = if c.reverse { (n - now.end) - (long - was.end) } else { now.start - was.start };
                        let more = (now.end - now.start) - (was.end - was.start);
                        let off = to_off((skipped + by / fast).max(0.0)).round() as u32;
                        let shifted = off != c.offset_ticks();
                        c.set_ticks(
                            c.at_ticks(),
                            to_len((shown + more / fast).max(0.0), fitted).round().max(1.0) as u32,
                            off,
                        );
                        if shifted && c.takes.len() > 1 {
                            // Its other takes begin where it did, so they would be out of step with it.
                            c.takes = vec![path.to_owned()];
                            c.fades = (c.fades.0.min(c.len), c.fades.1.min(c.len));
                            return Some(", without its other takes: it begins elsewhere now");
                        }
                    }
                }
                c.fades = (c.fades.0.min(c.len), c.fades.1.min(c.len));
                Some("")
            }
            Home::Nowhere => None,
        }
    }

    /// Takes in what the workers have done.
    pub(super) fn ed_tick(&mut self, s: &mut State) {
        if let Some((home, name, slot)) = self.editor.opening.take() {
            match taken(&slot) {
                Some(Ok(d)) => {
                    let home = match home {
                        Home::Pads(path, _) => {
                            let played = Played::new(path.clone(), self.parts_of(&path), &d);
                            Home::Pads(path, Some(Box::new(played)))
                        }
                        home => home,
                    };
                    // Only now is the one before it left for good, and what it had on disk with it.
                    let old = self.editor.open.replace(Box::new(Session::new(home, name, d)));
                    Create::rec_safe_done(old.map_or(Vec::new(), |e| e.safe));
                }
                Some(Err(e)) => say(s, e),
                None => self.editor.opening = Some((home, name, slot)),
            }
        }
        if let Some((name, slot)) = self.editor.listening.take() {
            match taken(&slot) {
                Some(tone) => {
                    say(s, format!("Match brings other sounds to the tone of {name}"));
                    self.editor.like = Some((name, tone));
                }
                None => self.editor.listening = Some((name, slot)),
            }
        }
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        e.listen();
        e.look();
        if e.job.is_none() && !e.waiting.is_empty() {
            for (k, x) in std::mem::take(&mut e.waiting).into_iter().enumerate() {
                // One after another: the last is picked, and would be taken over.
                if let Some(e) = self.editor.open.as_deref_mut().filter(|_| k > 0) {
                    (e.cursor, e.sel) = (e.sel.as_ref().map_or(e.cursor, |r| r.end), None);
                }
                self.ed_take(s, x);
            }
            return;
        }
        let smooth = !self.editor.rough;
        let Some(got) = e.job.as_ref().and_then(|j| taken(&j.slot)) else { return };
        let Some(job) = e.job.take() else { return };
        match (got, job.want) {
            (Err(why), _) => say(s, why),
            (Ok(Got::Files(files)), Want::Save(to)) => self.ed_saved(s, to, job.of, &job.span, files),
            (Ok(Got::Tune(notes)), _) => {
                if notes.is_empty() {
                    say(s, "No tune was heard: it takes one note at a time".into());
                } else {
                    e.tune = Some(notes);
                }
            }
            (Ok(Got::Marks(marks)), _) => {
                let n = e.marked(&job.label, &job.span, marks);
                say(s, format!("{n} slices"));
            }
            (Ok(Got::Work(done)), want @ (Want::Try | Want::Rest)) => {
                if want == Want::Rest && ops::peak(&done.sound) < 1e-5 {
                    return say(s, "Nothing would go".into());
                }
                let mut d = Doc::new(done.sound);
                if let Some(t) = &done.tail {
                    d.mix(d.len(), t);
                }
                self.ed_sound(s, Some((d.rate, d.pieces)));
            }
            (Ok(Got::Work(done)), _) => {
                let mut d = e.doc().clone();
                let n = done.sound.len();
                e.remember();
                let way = d.rework(job.span.clone(), doc::whole(done.sound), &done.moved, done.slower);
                // A name being typed stays with its marker.
                e.named = e.named.take().and_then(|span| way.span(&span));
                if let Some(t) = &done.tail {
                    d.mix(job.span.start + n, t);
                }
                if smooth {
                    d.soften(job.span.start);
                    d.soften(job.span.start + n);
                }
                e.strokes.clear();
                if job.label == Op::Shape(Box::default()).name() {
                    (e.drawn, e.drawing_level) = (Drawn::default(), None);
                }
                // What was worked may be a fade's or a slice's part of what is picked: at one length, that stays.
                if let Some(r) = e.sel.as_mut().filter(|_| n != job.span.len()) {
                    *r = job.span.start..job.span.start + n;
                }
                e.push(job.label, d);
                if let Some(t) = done.said {
                    say(s, t);
                }
                // What plays goes on with the sound as it is now; work that was only heard gives way to it.
                let Some(at) = self.booth.as_ref().and_then(|b| b.playing()) else { return };
                let Some(e) = self.editor.open.as_deref() else { return };
                if e.preview || e.looped {
                    self.ed_sound(s, None);
                } else if let Some(b) = self.booth.as_mut().filter(|_| at < e.doc().len()) {
                    b.play(&e.doc().pieces, e.doc().rate, at..e.span().end.max(at), false);
                }
            }
            (Ok(Got::Files(_)), _) => {}
        }
    }

    pub(super) fn ed_drag(&mut self, t: Ed, x: f32, y: f32) {
        let tap = self.tap;
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        match (t, e.grab) {
            (Ed::Wave, _) => e.drag(tap, (x, y)),
            (Ed::Scrub, Some(Grab::Flag(i, to))) => {
                if to.is_some() || (x - tap.0).abs() >= PICKS {
                    e.grab = Some(Grab::Flag(i, Some(e.snapped(e.frame_at(x)))));
                }
            }
            (Ed::Scrub, Some(Grab::Scrub)) => {
                if let Some(b) = &self.booth {
                    b.hold(e.frame_at(x));
                }
            }
            (Ed::Overview, Some(Grab::Overview(hold))) => {
                let at = f64::from((x - e.over.x) / e.over.w.max(1.0)) * e.doc().len() as f64;
                e.view(at - hold, e.per);
            }
            (Ed::Turn(p), Some(Grab::Par(_, v))) => e.turn(p, v, (x - tap.0, y - tap.1), self.fine_drag),
            (Ed::Knob(n), Some(Grab::Knob(_, v))) => {
                if let Some(k) = e.fx.knobs.get_mut(usize::from(n)) {
                    *k = (v + (x - tap.0 - y + tap.1) / 240.0).clamp(0.0, 1.0);
                }
            }
            _ => {}
        }
    }

    /// A finger lifted from the waveform: a tap puts the cursor, twice picks the slice under it.
    pub(super) fn ed_release(&mut self, s: &mut State, t: Ed, at: (f32, f32)) {
        let tap = self.tap;
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let grab = e.grab.take();
        if matches!(grab, Some(Grab::Scrub)) {
            // The cursor stays where the hand let go.
            (e.cursor, e.sel) = (e.snapped(e.frame_at(at.0)), None);
            if let Some(b) = &mut self.booth {
                b.stop();
            }
            return;
        }
        if let Some(Grab::Flag(i, to)) = grab {
            match to {
                Some(to) if e.job.is_none() && e.pulling => {
                    if let Some((op, span)) = e.pulled(i, to) {
                        e.work_on(op, if e.first { Want::Try } else { Want::Apply }, span);
                    }
                }
                Some(to) if e.job.is_none() => {
                    let mut d = e.doc().clone();
                    d.move_mark(i, to);
                    e.push("Move marker", d);
                }
                // Touched and let go, the cursor goes to it.
                _ => (e.cursor, e.sel, e.band) = (e.doc().marks.get(i).copied().unwrap_or(e.cursor), None, None),
            }
            return;
        }
        if let Some(Grab::Par(p, _)) = grab {
            let twice = e.tapped.take().is_some_and(|(when, at)| {
                crate::clock::elapsed(when) < TWICE && (at.0 - tap.0).hypot(at.1 - tap.1) < 24.0
            });
            if (at.0 - tap.0).hypot(at.1 - tap.1) < PICKS {
                if twice {
                    e.vals[p as usize] = PARS[p as usize].0;
                } else {
                    e.tapped = Some((crate::clock::now(), tap));
                }
            }
            return;
        }
        if e.pinch.take().is_some() || t != Ed::Wave {
            return;
        }
        if let Some(Grab::Blob(..)) = grab {
            return;
        }
        // A part whose edge was pulled is as long as what is picked now.
        if let (Some(Grab::Edge(_)), Some(was), Some(now)) = (&grab, e.was.clone(), e.sel.clone()) {
            let name = e.doc().parts.iter().find(|p| p.span == was).map(|p| p.name.clone());
            if let Some(name) = name.filter(|_| was != now && e.job.is_none()) {
                let mut d = e.doc().clone();
                d.parts.retain(|p| p.span != was);
                d.name_part(now, name);
                e.push("Move region", d);
            }
            return;
        }
        if let Some(Grab::Fade { .. }) = grab {
            e.grab = grab;
            e.drop_fade();
            e.grab = None;
            return;
        }
        // A tap on a point already there takes it away.
        if let Some(Grab::Point(i, false)) = grab {
            if (at.0 - tap.0).hypot(at.1 - tap.1) < PICKS && i < e.points().len() {
                e.points().remove(i);
            }
            return;
        }
        if (at.0 - tap.0).abs() >= PICKS || !matches!(grab, Some(Grab::Pick(..))) {
            return;
        }
        if let Some(span) = e.part_at(at.0, at.1) {
            (e.cursor, e.sel, e.band, e.tapped) = (span.start, Some(span), None, None);
            return;
        }
        let here = e.frame_at(at.0);
        let twice = e.tapped.is_some_and(|(when, x)| crate::clock::elapsed(when) < TWICE && (x.0 - at.0).abs() < 24.0);
        if twice {
            (e.sel, e.tapped) = (Some(e.doc().region_at(here)).filter(|r| r.len() > 1), None);
            // Slicing, what is picked is heard at once.
            if e.tab == SLICE {
                self.ed_sound(s, None);
            }
        } else {
            (e.sel, e.band, e.anchor) = (None, None, None);
            e.cursor = e.snapped(here);
            e.listen_at(at);
            e.tapped = Some((crate::clock::now(), at));
        }
    }

    /// Two fingers on the waveform zoom it by the gap between them and move it with their middle; one over the
    /// other, they draw it taller.
    pub(super) fn ed_pinch(&mut self, a: (f32, f32), b: (f32, f32)) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let (beside, over, mid) = ((a.0 - b.0).abs(), (a.1 - b.1).abs(), (a.0 + b.0) * 0.5);
        let gap = |upright: bool| if upright { over } else { beside }.max(20.0);
        let p = match e.pinch {
            Some(p) => p,
            None => {
                // What the first finger began to pick or put down is taken back.
                match e.grab.take() {
                    Some(Grab::Pick(..) | Grab::Edge(_) | Grab::Fade { .. }) => e.sel = e.was.take(),
                    Some(Grab::Point(i, true)) if i < e.points().len() => drop(e.points().remove(i)),
                    Some(Grab::Brush) => drop(e.strokes.pop()),
                    _ => {}
                }
                let (at, upright) = (e.from + f64::from(mid - e.wave.x) * e.per, over > beside);
                let (lo, hi) = e.sight.seen;
                let held = lo + e.height_at((a.1 + b.1) * 0.5) * (hi - lo);
                let gap = gap(upright);
                *e.pinch.insert(Pinch { at, per: e.per, tall: e.tall, gap, upright, held, seen: hi - lo })
            }
        };
        let by = gap(p.upright) / p.gap;
        if p.upright && e.spectral {
            // One over the other, they stretch the pitches and leave the time.
            let wide = (p.seen / by).clamp(0.01, 1.0);
            let lo = p.held - e.height_at((a.1 + b.1) * 0.5) * wide;
            return e.sight.show(lo, lo + wide);
        }
        if p.upright {
            e.taller(p.tall * by);
        } else {
            e.view(e.from, p.per / f64::from(by));
        }
        e.view(p.at - f64::from(mid - e.wave.x) * e.per, e.per);
    }

    pub(super) fn ed_zoom(&mut self, x: f32, y: f32, by: f32) -> bool {
        let editing = self.editing();
        let Some(e) = self.editor.open.as_deref_mut().filter(|e| editing && e.wave.hit(x, y)) else { return false };
        e.zoom(x, f64::from(by));
        true
    }

    pub(super) fn ed_wheel(&mut self, x: f32, y: f32, dy: f32, ctrl: bool) -> bool {
        if ctrl {
            return self.ed_zoom(x, y, if dy > 0.0 { 1.2 } else { 1.0 / 1.2 });
        }
        let editing = self.editing();
        let Some(e) = self.editor.open.as_deref_mut().filter(|e| editing && e.wave.hit(x, y)) else { return false };
        e.view(e.from - f64::from(dy) * e.per, e.per);
        true
    }

    /// Steps the editor's own history back or on; false when it does not show.
    pub(super) fn ed_undo(&mut self, back: bool) -> bool {
        // Behind the files it is not seen, and not stepped.
        let editing = self.editing() && !self.files;
        if editing && self.rec.over() {
            return true;
        }
        let Some(e) = self.editor.open.as_deref_mut().filter(|_| editing) else { return false };
        let to = if back { e.hist.at().checked_sub(1) } else { Some(e.hist.at() + 1) };
        if let Some(i) = to.filter(|_| e.job.is_none()) {
            e.go(i);
        }
        true
    }

    pub(super) fn ed_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if !self.editing() || self.files || self.editor.open.is_none() || self.keys.by_name {
            return false;
        }
        let t = match key {
            Key::Space => Ed::Play,
            Key::Char('x') if m.ctrl => Ed::Cut,
            Key::Char('c') if m.ctrl => Ed::Copy,
            Key::Char('v') if m.ctrl && m.shift => Ed::PasteMix,
            Key::Char('v') if m.ctrl => Ed::Paste,
            Key::Char('b') if m.ctrl => Ed::Over,
            Key::Char('d') if m.ctrl => Ed::Repeat,
            Key::Char('[') => Ed::Pick(Pick::Half),
            Key::Char(']') => Ed::Pick(Pick::Double),
            Key::Char(',') => Ed::Pick(Pick::Along(-1)),
            Key::Char('.') => Ed::Pick(Pick::Along(1)),
            Key::Tab => Ed::Pick(Pick::Part(if m.shift { -1 } else { 1 })),
            Key::Char('a') if m.ctrl => Ed::All,
            Key::Char('t') if m.ctrl => Ed::Crop,
            Key::Char('s') if m.ctrl && !m.shift => Ed::Keep,
            Key::Delete | Key::Backspace if m.shift => Ed::Do(Act::Silence),
            Key::Delete | Key::Backspace => Ed::Delete,
            Key::Char('m') if !m.ctrl => Ed::Mark,
            Key::Char('f') if !m.ctrl => Ed::Flags,
            Key::Char('n') if !m.ctrl => Ed::Region,
            Key::Left | Key::Right if m.ctrl && !m.shift => {
                if let Some(e) = self.editor.open.as_deref_mut() {
                    e.step_flag(key == Key::Right);
                }
                return true;
            }
            Key::Char('l') if !m.ctrl => Ed::Loop,
            Key::Char('r') if !m.ctrl => Ed::Rec,
            Key::Char('s') if !m.ctrl => Ed::Spectrum,
            Key::Char('z') if !m.ctrl => Ed::Zoom,
            Key::Char('b') if !m.ctrl => {
                let on = self.editor.open.as_deref().is_some_and(|e| e.brush);
                Ed::Brush(!on)
            }
            Key::Char(c @ '1'..='8') if !m.ctrl => Ed::Tab(c as u8 - b'1'),
            Key::Char('g') if m.ctrl => Ed::Again,
            Key::Char('h') if !m.ctrl => Ed::First,
            Key::Up | Key::Down => {
                if let Some(e) = self.editor.open.as_deref_mut() {
                    e.taller(e.tall * if key == Key::Up { 1.5 } else { 1.0 / 1.5 });
                }
                return true;
            }
            Key::Escape | Key::Home | Key::End | Key::Left | Key::Right => {
                let Some(e) = self.editor.open.as_deref_mut() else { return false };
                (e.list, e.flagging) = (false, false);
                e.walk(key, m);
                return true;
            }
            _ => return false,
        };
        self.ed_press(s, t);
        true
    }

    pub(super) fn ed_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(mut e) = self.editor.open.take() else {
            let name = self.editor.opening.as_ref().map_or("", |o| o.1.as_str());
            return kit::centred(p, r, kit::BODY, &format!("Opening {name}..."));
        };
        e.beat = self.project.seconds_per_step() * 4.0;
        let playing = self.rec.placed(self.booth.as_ref().and_then(|b| b.playing()));
        let taking = self.rec.recording().then(|| self.rec.stop());
        let snap = match e.snap {
            Snap::Off => "Snap off",
            Snap::Zero => "Snap zero",
            Snap::Beat => "Snap beat",
            Snap::Marks => "Snap mark",
        };
        let items = [
            (if playing.is_some() { "Stop" } else { "Play" }, playing.is_some(), Cr::Edit(Ed::Play)),
            ("Loop", e.looped, Cr::Edit(Ed::Loop)),
            (taking.as_deref().unwrap_or("Rec"), taking.is_some(), Cr::Edit(Ed::Rec)),
            ("Recorder", self.rec.open, Cr::Rec(super::record::Rc::Open)),
            (if e.both { "Both" } else { "Spectrum" }, e.spectral, Cr::Edit(Ed::Spectrum)),
            (snap, e.snap != Snap::Off, Cr::Edit(Ed::Snap)),
            (if e.sel.is_some() { "Zoom" } else { "Fit" }, false, Cr::Edit(Ed::Zoom)),
            ("All", false, Cr::Edit(Ed::All)),
            ("History", e.list, Cr::Edit(Ed::History)),
            ("Done", false, Cr::Edit(Ed::Done)),
        ];
        let (_, top) = self.tool_row(p, s, r, &items);
        let r = Rect::new(r.x, r.y + top, r.w, r.h - top);
        // The recorder has the place of the buttons while it is open.
        if self.rec.open {
            let strip = self.rec_strip(p, r, true);
            let room = strip.room;
            let room = Rect::new(room.x + kit::S2, room.y, room.w - 2.0 * kit::S2, room.h - kit::S1);
            e.sound(p, s, room, playing);
            self.rec_over(p, &e);
            if e.list {
                e.steps(p, s, room);
            }
            self.editor.open = Some(e);
            return self.rec_panel(p, s, strip);
        }
        // The buttons stand at the bottom, as high as they need; the sound has all the rest.
        let like = self.editor.like.as_ref().map(|l| l.0.as_str());
        let tools = e.tools(self.editor.clip.is_some(), !self.editor.rough, like);
        let knobs = if e.tab == EFFECT { KNOB + kit::S1 } else { 0.0 };
        let room = r.h - OVER - RULER - TOLD - LEAST - TOUCH - kit::S2 - kit::S1;
        // Too low for the knobs and the buttons at once, they take turns.
        let turns = knobs > 0.0 && room < knobs + row::HIGH;
        let knobs = if turns && e.rows % 2 == 0 { 0.0 } else { knobs };
        let rows = (((room - knobs) / row::HIGH) as usize).max(1);
        let (shown, places, high, page) = match (turns, knobs > 0.0) {
            (true, true) => (0..0, Vec::new(), -kit::S1, Some((1, 2))),
            (true, false) => {
                let (places, high) = row::places(p, r.w - TOUCH - kit::S1, &tools);
                (0..tools.len(), places, high, Some((0, 2)))
            }
            _ => row::paged(p, r.w, rows, e.rows, &tools),
        };
        let tabs = Rect::new(r.x + kit::S2, r.y + r.h - high - knobs - kit::S2 - TOUCH, r.w - 2.0 * kit::S2, TOUCH);
        let low = tabs.y + TOUCH + kit::S1;
        if knobs > 0.0 {
            let w = r.w - 2.0 * kit::S2 - if turns { TOUCH + kit::S1 } else { 0.0 };
            e.knobs(p, s, Rect::new(r.x + kit::S2, low, w, KNOB));
        }
        row::draw(p, s, (r.x, low + knobs), &places, &tools[shown]);
        if let Some((k, n)) = page {
            let b = Rect::new(r.x + r.w - kit::S2 - TOUCH, low + knobs + high - TOUCH, TOUCH, TOUCH);
            let label = format!("{}/{n}", k + 1);
            kit::button(p, s, b, &label, Look::Quiet, Target::Create(Cr::Edit(Ed::More)));
        }
        let marked = TABS.iter().map(|t| (Some(t.0), t.1));
        let open = |n| Target::Create(Cr::Edit(Ed::Tab(n as u8)));
        kit::marked_tabs(p, s, tabs, marked, (e.tab, e.tab as f32), open);
        e.sound(p, s, Rect::new(r.x + kit::S2, r.y, r.w - 2.0 * kit::S2, tabs.y - r.y - kit::S1), playing);
        if e.list {
            e.steps(p, s, Rect::new(r.x + kit::S2, r.y, r.w - 2.0 * kit::S2, tabs.y - r.y - kit::S1));
        }
        if e.flagging {
            let typed = match &self.naming {
                Some((super::Named::Flag(_), text)) => e.named.clone().map(|span| (span, text.as_str())),
                _ => None,
            };
            e.list_flags(p, s, Rect::new(r.x + kit::S2, r.y, r.w - 2.0 * kit::S2, tabs.y - r.y - kit::S1), typed);
        }
        self.editor.open = Some(e);
    }
}

#[cfg(test)]
mod tests {
    use super::super::RACK;
    use super::view::CLEAN;
    use super::*;
    use crate::create::sound::Edit;
    use crate::state::View;

    const RATE: usize = 8_000;

    /// Create with a channel of `x`, kept in a folder of the test's own, open in the editor.
    fn opened(tag: &str, x: Vec<f32>) -> (State, PathBuf) {
        let dir = std::env::temp_dir().join(format!("create-edit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let path = dir.join("loop.wav");
        let n = x.len();
        write(&path, &Doc::new(Sample::mono(RATE as f32, x)), 0..n).unwrap();
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let trim = Edit { start: 0.25, semis: 2, ..Edit::default() };
        s.create.channel = s.create.project.add_channel("Loop", Sound::Sample(path, trim));
        s.create.section = SOUND;
        press(&mut s, Ed::Channel);
        settle(&mut s);
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        (s, dir)
    }

    fn press(s: &mut State, t: Ed) {
        s.create_press(Cr::Edit(t), (0.0, 0.0));
    }

    /// Waits for the workers, as frames going by would.
    fn settle(s: &mut State) {
        for _ in 0..2_000 {
            s.with_create(|c, s| c.ed_tick(s));
            if !s.create.editor.busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("still working");
    }

    fn ed(s: &mut State) -> &mut Session {
        s.create.editor.open.as_deref_mut().expect("open")
    }

    fn drag(s: &mut State, from: f32, to: f32) {
        let r = ed(s).wave;
        let at = |u: f32| (r.x + u * r.w, r.y + r.h * 0.5);
        s.create_press(Cr::Edit(Ed::Wave), at(from));
        s.create_drag(Cr::Edit(Ed::Wave), at(to).0, at(to).1);
        s.create_release(Cr::Edit(Ed::Wave), at(to));
    }

    fn done(dir: PathBuf) {
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_by_name_keeps_the_song_with_the_editor_open() {
        let (mut s, dir) = opened("by-name", vec![0.1; 4800]);
        s.create.path = None;
        super::super::keys::tests::at_command(&mut s, "Save");
        assert!(s.create.editing() && s.create.path.as_ref().is_some_and(|p| p.is_file()), "{:?}", s.create.path);
        s.create.path = None;
        assert!(s.create_key(Key::Char('s'), Mods { ctrl: true, shift: true, ..Mods::default() }));
        assert!(s.create.path.is_some() && ed(&mut s).job.is_none(), "a version of the song, not the sound");
        // So do its keys, once the editor's own command is taken off them.
        s.create.path = None;
        s.create.shelf.choices.keys.push(("Sound editor/Keep the sound".into(), String::new()));
        assert!(s.create_key(Key::Char('s'), Mods { ctrl: true, ..Mods::default() }));
        assert!(s.create.path.is_some() && ed(&mut s).job.is_none(), "the song is saved, not the sound");
        done(dir);
    }

    #[test]
    fn a_part_dragged_over_is_cut_pasted_undone_and_the_channel_keeps_the_result() {
        let (mut s, dir) = opened("cut", (0..RATE).map(|i| i as f32 / RATE as f32).collect());
        ed(&mut s).snap = Snap::Off;
        press(&mut s, Ed::Smooth);
        drag(&mut s, 0.25, 0.5);
        let r = ed(&mut s).sel.clone().expect("picked");
        assert!(r.start.abs_diff(2_000) < 12 && r.end.abs_diff(4_000) < 12, "{r:?}");
        // The end is pulled on, and past the start it becomes the start.
        drag(&mut s, 0.5, 0.6);
        assert!(ed(&mut s).sel.clone().unwrap().end.abs_diff(4_800) < 12);
        press(&mut s, Ed::Cut);
        let left = RATE - ed(&mut s).doc().len();
        assert!(left.abs_diff(2_800) < 24 && ed(&mut s).sel.is_none());
        press(&mut s, Ed::Paste);
        assert_eq!(ed(&mut s).doc().len(), RATE, "back where the cursor was left");
        assert!(ed(&mut s).doc().read(0..RATE).left.windows(2).all(|w| w[1] >= w[0]), "as it was");
        s.create_press(Cr::Undo, (0.0, 0.0));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!((ed(&mut s).hist.at(), ed(&mut s).doc().len()), (0, RATE), "the transport's Undo steps the editor");
        s.create_press(Cr::Redo, (0.0, 0.0));
        press(&mut s, Ed::Keep);
        settle(&mut s);
        let c = s.create.channel;
        let Sound::Sample(path, e) = s.create.project.channels[c].sound.clone() else { panic!() };
        assert!(path.starts_with(dir.join("create")) && e.semis == 2, "{path:?} {e:?}");
        let start = 2_000.0 / (RATE - left) as f32;
        assert!((e.start - start).abs() < 0.01 && e.end == 1.0, "it still starts where it did: {e:?}");
        assert_eq!(sugar_decode::file(&path).unwrap().frames.len(), RATE - left);
        press(&mut s, Ed::Done);
        assert!(!s.create.editing(), "kept, it leaves at once");
        done(dir);
    }

    #[test]
    fn a_pads_sound_is_edited_and_its_slices_stay_with_their_sounds() {
        use crate::create::pads::Kit;
        let parts = [(0.0, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 1.0)];
        let edited = |tag: &str, how: &dyn Fn(&mut State)| {
            let (mut s, dir) = opened(tag, (0..RATE).map(|i| (i as f32 * 0.2).sin() * 0.25).collect());
            press(&mut s, Ed::Done);
            let kit = Kit::slices(&dir.join("loop.wav"), &parts, Some(120.0));
            s.create.channel = s.create.project.add_channel("Loop", Sound::Kit(kit));
            press(&mut s, Ed::Pad);
            settle(&mut s);
            super::super::tests::paint_at(&mut s, 900.0, 420.0);
            ed(&mut s).snap = Snap::Off;
            how(&mut s);
            settle(&mut s);
            press(&mut s, Ed::Keep);
            settle(&mut s);
            let Sound::Kit(k) = s.create.project.channels[s.create.channel].sound.clone() else { panic!("pads") };
            assert!(k.cut.as_ref().unwrap().starts_with(dir.join("create")), "{:?}", k.cut);
            done(dir);
            k
        };
        let near = |k: &Kit, want: [(f32, f32); 4]| {
            for (i, w) in want.into_iter().enumerate() {
                let p = k.slice(i).unwrap();
                assert!((p.0 - w.0).abs() < 0.01 && (p.1 - w.1).abs() < 0.01, "slice {i}: {p:?}, not {w:?}");
            }
        };
        // Kept, taken back in the song and kept again, the pads play it still.
        let (mut s, dir) = opened("pad-back", vec![0.25; RATE]);
        press(&mut s, Ed::Done);
        let kit = Kit::slices(&dir.join("loop.wav"), &parts, Some(120.0));
        s.create.channel = s.create.project.add_channel("Loop", Sound::Kit(kit));
        press(&mut s, Ed::Pad);
        settle(&mut s);
        let (c, n) = (s.create.channel, s.create.project.channels.len());
        let cut =
            |s: &State| if let Sound::Kit(k) = &s.create.project.channels[c].sound { k.cut.clone() } else { None };
        for back in [true, false] {
            press(&mut s, Ed::Do(Act::Reverse));
            settle(&mut s);
            press(&mut s, Ed::Keep);
            settle(&mut s);
            assert!(cut(&s).unwrap().starts_with(dir.join("create")), "{:?}", cut(&s));
            if back {
                s.create.history.undo(&mut s.create.project);
                assert_eq!(cut(&s), Some(dir.join("loop.wav")));
            }
        }
        assert_eq!(s.create.project.channels.len(), n);
        done(dir);
        // With no pad left to play it, it is a channel, and that one from then on.
        let (mut s, dir) = opened("pad-gone", vec![0.25; RATE]);
        press(&mut s, Ed::Done);
        let kit = Kit::slices(&dir.join("loop.wav"), &parts, Some(120.0));
        s.create.channel = s.create.project.add_channel("Loop", Sound::Kit(kit));
        press(&mut s, Ed::Pad);
        settle(&mut s);
        let c = s.create.channel;
        s.create.project.channels[c].sound = Sound::Kit(Kit::default());
        let n = s.create.project.channels.len();
        for _ in 0..2 {
            press(&mut s, Ed::Do(Act::Reverse));
            settle(&mut s);
            press(&mut s, Ed::Keep);
            settle(&mut s);
        }
        assert_eq!(s.create.project.channels.len(), n + 1);
        done(dir);
        // The first quarter taken out: the rest are where their sound is now, as long as they were.
        let k = edited("pad-cut", &|s| {
            drag(s, 0.0, 0.25);
            press(s, Ed::Delete);
        });
        let t = 1.0 / 3.0;
        near(&k, [(0.0, 0.0), (0.0, t), (t, 2.0 * t), (2.0 * t, 1.0)]);
        assert_eq!(k.bpm, Some(120.0));
        // Half taken out and kept, put back and kept again: each pad has its own slice back.
        let k = edited("pad-back", &|s| {
            drag(s, 0.0, 0.5);
            press(s, Ed::Delete);
            press(s, Ed::Keep);
            settle(s);
            s.create_press(Cr::Undo, (0.0, 0.0));
        });
        near(&k, parts);
        assert_eq!(k.bpm, Some(120.0), "nothing was slowed");
        let k = edited("pad-short", &|s| {
            drag(s, 0.4, 1.0);
            press(s, Ed::Delete);
        });
        assert_eq!((k.bpm, k.slice(3)), (Some(120.0), Some((1.0, 1.0))), "cut short, it is no faster");
        // Cut anew while it is open, a slice still goes along with those beside it; a pad that plays all of it does.
        let k = edited("pad-moved", &|s| {
            if let Sound::Kit(k) = &mut s.create.project.channels[s.create.channel].sound {
                k.move_cut(2, 0.625);
                *k.pad_mut(5) = crate::create::pads::Pad::of("All", k.pads[0].layers[0].source.clone());
            }
            drag(s, 0.0, 0.25);
            press(s, Ed::Delete);
        });
        near(&k, [(0.0, 0.0), (0.0, 0.5), (0.5, 2.0 * t), (2.0 * t, 1.0)]);
        assert_eq!(k.pads[5].layers[0].part, (0.0, 1.0));
        // Twice as long: the same shares, at half the tempo.
        let k = edited("pad-stretch", &|s| {
            ed(s).vals[Par::Length as usize] = 200.0;
            press(s, Ed::Do(Act::Stretch));
        });
        near(&k, parts);
        assert!((k.bpm.unwrap() - 60.0).abs() < 0.5, "{:?}", k.bpm);
    }

    #[test]
    fn work_runs_away_from_the_screen_and_an_unkept_sound_asks_before_it_goes() {
        let (mut s, dir) = opened("work", vec![0.25; RATE]);
        press(&mut s, Ed::First);
        press(&mut s, Ed::Do(Act::Reverse));
        settle(&mut s);
        assert_eq!(ed(&mut s).hist.labels().len(), 1, "heard first, it is not put on");
        press(&mut s, Ed::First);
        // Work that takes its time: its answer is only put in the slot after the next button is pressed.
        let (slot, since) = (Slot::default(), Instant::now());
        let of = ed(&mut s).hist.id();
        ed(&mut s).job = Some(Job { of, want: Want::Mark, label: "Slow".into(), span: 0..RATE, slot, since });
        press(&mut s, Ed::Do(Act::Reverse));
        press(&mut s, Ed::Dirt(clean::Dirt::Hum));
        assert_eq!(ed(&mut s).dirt, clean::Dirt::Hum, "what comes next can be set up meanwhile");
        assert!(ed(&mut s).job.take().is_some_and(|j| j.label == "Slow"), "one at a time");
        press(&mut s, Ed::Do(Act::Normalize));
        settle(&mut s);
        assert_eq!(ed(&mut s).hist.labels().collect::<Vec<_>>(), ["Opened", "Normalize"]);
        let top = ops::peak(&ed(&mut s).doc().read(0..RATE));
        assert!((ops::level(top) + 1.0).abs() < 0.01);
        drag(&mut s, 0.0, 0.5);
        press(&mut s, Ed::Step(Par::Length, 1));
        press(&mut s, Ed::Step(Par::Length, -1));
        ed(&mut s).vals[Par::Length as usize] = 200.0;
        press(&mut s, Ed::Do(Act::Stretch));
        settle(&mut s);
        let n = ed(&mut s).doc().len();
        assert!(n.abs_diff(RATE + RATE / 2) < 64, "half of it twice as long: {n}");
        press(&mut s, Ed::Go(1));
        assert_eq!(ed(&mut s).doc().len(), RATE);
        press(&mut s, Ed::Done);
        assert!(s.create.editing(), "asked first");
        press(&mut s, Ed::Done);
        assert!(!s.create.editing());
        done(dir);
    }

    #[test]
    fn a_brush_over_the_spectrum_takes_a_note_out_where_it_went() {
        let low = |i: usize| (i as f32 * 300.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.3;
        let high = |i: usize| (i as f32 * 2_000.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.3;
        let (mut s, dir) = opened("brush", (0..RATE * 4).map(|i| low(i) + high(i)).collect());
        press(&mut s, Ed::Tab(PAINT as u8));
        press(&mut s, Ed::Brush(true));
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        settle(&mut s);
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        let w = ed(&mut s).wave;
        let y = w.y + (1.0 - ed(&mut s).sight.shown(2_000.0)) * w.h;
        s.create_press(Cr::Edit(Ed::Wave), (w.x + w.w * 0.4, y));
        s.create_drag(Cr::Edit(Ed::Wave), w.x + w.w * 0.6, y);
        s.create_release(Cr::Edit(Ed::Wave), (w.x + w.w * 0.6, y));
        assert!(ed(&mut s).sel.is_none() && ed(&mut s).strokes[0].points.len() > 1);
        press(&mut s, Ed::Mark);
        assert_eq!(ed(&mut s).strokes.len(), 1, "a marker moves nothing under it");
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        press(&mut s, Ed::Do(Act::Erase));
        settle(&mut s);
        assert!(ed(&mut s).strokes.is_empty() && ed(&mut s).doc().len() == RATE * 4);
        let x = ed(&mut s).doc().read(0..RATE * 4).left;
        let off = |r: Range<usize>, f: &dyn Fn(usize) -> f32| r.map(|i| (x[i] - f(i)).abs()).fold(0.0, f32::max);
        assert!(off(15_000..17_000, &low) < 0.02, "gone under it: {}", off(15_000..17_000, &low));
        assert!(off(1_000..9_000, &|i| low(i) + high(i)) < 0.01, "and there before it");
        s.create_press(Cr::Edit(Ed::Wave), (w.x + w.w * 0.4, y));
        s.create_release(Cr::Edit(Ed::Wave), (w.x + w.w * 0.4, y));
        ed(&mut s).sel = Some(0..RATE);
        press(&mut s, Ed::Delete);
        assert!(ed(&mut s).strokes.is_empty(), "what it lay over is somewhere else now");
        // Its tab left, the wave shows again.
        press(&mut s, Ed::Tab(0));
        assert!(!ed(&mut s).spectral);
        done(dir);
    }

    #[test]
    fn a_box_picked_is_looked_at_closely_and_two_fingers_stretch_the_pitches() {
        let (mut s, dir) = opened("sight", (0..RATE * 4).map(|i| (i as f32 * 0.9).sin() * 0.4).collect());
        press(&mut s, Ed::Tab(PAINT as u8));
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        let w = ed(&mut s).wave;
        s.create_press(Cr::Edit(Ed::Wave), (w.x + w.w * 0.4, w.y + w.h * 0.2));
        s.create_drag(Cr::Edit(Ed::Wave), w.x + w.w * 0.6, w.y + w.h * 0.4);
        s.create_release(Cr::Edit(Ed::Wave), (w.x + w.w * 0.6, w.y + w.h * 0.4));
        let (lo, hi) = ed(&mut s).band.expect("a box");
        press(&mut s, Ed::Zoom);
        let sight = ed(&mut s).sight;
        assert!(sight.at(0.0) < lo && sight.at(1.0) > hi && sight.seen.1 - sight.seen.0 < 0.4, "{sight:?}");
        press(&mut s, Ed::Unpaint);
        press(&mut s, Ed::Zoom);
        assert_eq!(ed(&mut s).sight.seen, (0.0, 1.0));
        let mid = (w.x + w.w * 0.5, w.y + w.h * 0.5);
        s.create.ed_pinch((mid.0, mid.1 - 20.0), (mid.0, mid.1 + 20.0));
        s.create.ed_pinch((mid.0, mid.1 - 40.0), (mid.0, mid.1 + 40.0));
        let seen = ed(&mut s).sight.seen;
        assert!((seen.0 - 0.25).abs() < 0.01 && (seen.1 - 0.75).abs() < 0.01, "{seen:?}");
        s.create_release(Cr::Edit(Ed::Wave), mid);
        // A tap tells the pitch there and how loud it is.
        let y = w.y + (1.0 - ed(&mut s).sight.shown(0.9 * RATE as f32 / std::f32::consts::TAU)) * w.h;
        s.create_press(Cr::Edit(Ed::Wave), (mid.0, y));
        s.create_release(Cr::Edit(Ed::Wave), (mid.0, y));
        let (hz, db) = ed(&mut s).probe.expect("told");
        assert!((hz - 1_146.0).abs() < 10.0 && (db + 8.0).abs() < 2.0, "{hz} Hz at {db} dB");
        done(dir);
    }

    #[test]
    fn what_a_cure_would_take_out_is_played_and_nothing_is_changed() {
        let mut x: Vec<f32> = (0..RATE * 2).map(|i| (i as f32 * 0.3).sin() * 0.3).collect();
        x[3_000] = 0.95;
        let (mut s, dir) = opened("rest", x);
        press(&mut s, Ed::Tab(3));
        for (dirt, act) in [(clean::Dirt::Clicks, Act::Declick), (clean::Dirt::Noise, Act::Denoise)] {
            press(&mut s, Ed::Dirt(dirt));
            super::super::tests::paint_at(&mut s, 900.0, 420.0);
            for t in [Ed::Rest(act), Ed::Do(act)] {
                assert!(s.hits.iter().any(|h| h.target == Target::Create(Cr::Edit(t))), "{t:?}");
            }
            press(&mut s, Ed::Rest(act));
            assert!(ed(&mut s).job.as_ref().is_some_and(|j| j.want == Want::Rest));
            settle(&mut s);
            assert_eq!(ed(&mut s).hist.at(), 0, "only heard");
        }
        press(&mut s, Ed::Do(Act::Declick));
        settle(&mut s);
        let x = ed(&mut s).doc().read(0..RATE).left;
        assert!((x[3_000] - (900.0f32).sin() * 0.3).abs() < 0.01, "{}", x[3_000]);
        press(&mut s, Ed::Do(Act::Redraw));
        settle(&mut s);
        assert_eq!(ed(&mut s).hist.at(), 1, "all of it cannot be drawn from nothing");
        done(dir);
    }

    #[test]
    fn a_clip_moved_and_cut_short_is_kept_in_its_place_and_plays_the_same_sound() {
        let (mut s, dir) = opened("moved", (0..RATE * 8).map(|i| (i as f32 * 0.05).sin() * 0.3).collect());
        let path = dir.join("loop.wav");
        s.create.project.bpm = 120.0;
        // The right half of eight seconds, four bars at 120, opened from the song.
        let mut c = crate::create::Clip::new(0, 32, 32, Kind::Audio(path));
        c.offset = 32;
        s.create.project.clips = vec![c];
        s.create.clip = Some(0);
        press(&mut s, Ed::Clip);
        settle(&mut s);
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        ed(&mut s).snap = Snap::Off;
        // A second goes from before it, half a one from inside it.
        ed(&mut s).sel = Some(RATE..RATE * 2);
        press(&mut s, Ed::Delete);
        ed(&mut s).sel = Some(RATE * 4..RATE * 4 + RATE / 2);
        press(&mut s, Ed::Delete);
        s.create.project.clips[0].at = 48;
        press(&mut s, Ed::Keep);
        press(&mut s, Ed::Done);
        assert!(s.create.editing(), "not left while it is written");
        settle(&mut s);
        let n = s.create.project.channels.len();
        let c = &s.create.project.clips[0];
        assert_eq!((c.at, c.offset, c.len), (48, 24, 28));
        press(&mut s, Ed::Do(Act::Reverse));
        settle(&mut s);
        press(&mut s, Ed::Keep);
        settle(&mut s);
        assert_eq!(s.create.project.channels.len(), n, "and again");
        done(dir);
    }

    #[test]
    fn a_clip_of_what_was_pasted_or_moved_about_plays_it_still_and_one_out_of_step_lets_its_takes_go() {
        let (mut s, dir) = opened("astray-clip", (0..RATE * 8).map(|i| (i as f32 * 0.05).sin() * 0.3).collect());
        s.create.project.bpm = 120.0;
        let mut c = crate::create::Clip::new(0, 0, 16, Kind::Audio(dir.join("loop.wav")));
        c.offset = 8;
        s.create.project.clips = vec![c];
        s.create.clip = Some(0);
        press(&mut s, Ed::Clip);
        settle(&mut s);
        let shows = |s: &State| (s.create.project.clips[0].offset, s.create.project.clips[0].len);
        let keep = |s: &mut State| {
            press(s, Ed::Keep);
            settle(s);
        };
        // A second put in before it, and one inside it.
        for at in [0, RATE * 3] {
            (ed(&mut s).cursor, ed(&mut s).sel) = (at, Some(at..at + RATE));
            press(&mut s, Ed::Blank);
        }
        keep(&mut s);
        assert_eq!(shows(&s), (16, 24));
        // It starts inside what was put in, and nothing moves.
        s.create.project.clips[0].offset = 4;
        ed(&mut s).sel = None;
        press(&mut s, Ed::Do(Act::Normalize));
        settle(&mut s);
        keep(&mut s);
        assert_eq!(shows(&s), (4, 24));
        let mut d = ed(&mut s).doc().clone();
        d.marks = (1..10).map(|k| k * RATE).collect();
        ed(&mut s).push("Marks", d);
        press(&mut s, Ed::Do(Act::Shuffle));
        settle(&mut s);
        keep(&mut s);
        assert_eq!(shows(&s), (4, 24), "dealt out, it is left as it is");
        let own = s.create.project.clips[0].kind.clone();
        let Kind::Audio(path) = own else { panic!() };
        s.create.project.clips[0].takes = vec![path, "/other".into()];
        ed(&mut s).sel = Some(0..RATE / 4);
        press(&mut s, Ed::Delete);
        keep(&mut s);
        assert_eq!((shows(&s), s.create.project.clips[0].takes.len()), ((2, 24), 1));
        done(dir);
    }

    #[test]
    fn a_clip_past_a_change_of_tempo_or_fitted_to_it_plays_the_same_part() {
        let (mut s, dir) = opened("tempo-clip", (0..RATE * 20).map(|i| (i as f32 * 0.05).sin() * 0.3).collect());
        (s.create.project.bpm, s.create.project.tempo) = (120.0, vec![(0, 120.0), (32, 120.0), (33, 60.0)]);
        // Cut two bars after the song halves its tempo: four seconds and four more into its file.
        let mut c = crate::create::Clip::new(0, 48, 8, Kind::Audio(dir.join("loop.wav")));
        c.offset = 48;
        s.create.project.clips = vec![c];
        s.create.clip = Some(0);
        press(&mut s, Ed::Clip);
        settle(&mut s);
        let cut = |s: &mut State, r: Range<usize>| {
            ed(s).sel = Some(r);
            press(s, Ed::Delete);
            press(s, Ed::Keep);
            settle(s);
            let c = &s.create.project.clips[0];
            (c.offset_ticks(), c.len_ticks())
        };
        assert_eq!(cut(&mut s, RATE * 11..RATE * 12), (48 * STEP, 8 * STEP), "after what it shows");
        let (off, len) = cut(&mut s, RATE..RATE * 2);
        assert!(
            off.abs_diff(40 * STEP) <= 1 && len.abs_diff(8 * STEP) <= 1,
            "a second is eight steps at the start: {off} {len}"
        );
        let c = &mut s.create.project.clips[0];
        (c.fit, c.tempo) = (true, 120.0);
        c.set_ticks(48 * STEP, 8 * STEP, 32 * STEP);
        assert_eq!(cut(&mut s, 0..RATE), (24 * STEP, 8 * STEP), "by its own beats");
        // Slower by a quarter it is at another tempo, and the same beats of it play.
        ed(&mut s).sel = None;
        ed(&mut s).vals[Par::Length as usize] = 125.0;
        press(&mut s, Ed::Do(Act::Stretch));
        settle(&mut s);
        press(&mut s, Ed::Keep);
        settle(&mut s);
        let c = &s.create.project.clips[0];
        assert!((c.tempo - 96.0).abs() < 0.01, "{}", c.tempo);
        assert!(c.offset_ticks().abs_diff(24 * STEP) <= 1 && c.len_ticks().abs_diff(8 * STEP) <= 1, "{c:?}");
        // Only the part it shows made slower is as good as all of it, and it keeps its tempo while it is not fitted.
        let per = 15.0 / 96.0 * RATE as f64;
        s.create.project.clips[0].fit = true;
        ed(&mut s).sel = Some((20.0 * per) as usize..(36.0 * per) as usize);
        press(&mut s, Ed::Do(Act::Stretch));
        settle(&mut s);
        press(&mut s, Ed::Keep);
        settle(&mut s);
        let c = &mut s.create.project.clips[0];
        assert!((c.tempo - 76.8).abs() < 0.01 && c.len_ticks().abs_diff(8 * STEP) <= 1, "{c:?}");
        (c.fit, c.tempo) = (false, 100.0);
        (c.at, c.offset) = (0, 0);
        ed(&mut s).sel = None;
        press(&mut s, Ed::Do(Act::Stretch));
        settle(&mut s);
        press(&mut s, Ed::Keep);
        settle(&mut s);
        assert!((s.create.project.clips[0].tempo - 80.0).abs() < 0.01);
        done(dir);
    }

    #[test]
    fn what_is_drawn_and_boxed_goes_with_its_sound_and_not_on_without_it() {
        let (mut s, dir) = opened("astray", vec![0.2; RATE]);
        ed(&mut s).drawn.lanes[0] = vec![(1_000, 0.5), (3_000, 0.2), (6_000, 0.9)];
        ed(&mut s).drawing_level = Some(Lane::Volume);
        ed(&mut s).grab = Some(Grab::Point(2, false));
        ed(&mut s).sel = Some(2_000..4_000);
        ed(&mut s).band = Some((300.0, 900.0));
        press(&mut s, Ed::Delete);
        assert_eq!(ed(&mut s).drawn.lanes[0], [(1_000, 0.5), (4_000, 0.9)]);
        assert!(ed(&mut s).grab.is_none() && ed(&mut s).mask().is_none(), "nothing is boxed any more");
        s.create.files = true;
        s.create_key(Key::Delete, Mods::default());
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(
            (ed(&mut s).doc().len(), ed(&mut s).hist.at()),
            (RATE - 2_000, 1),
            "behind the files it is left alone"
        );
        done(dir);
    }

    #[test]
    fn another_sound_takes_the_place_of_an_unkept_one_only_when_asked_twice() {
        let (mut s, dir) = opened("leave", vec![0.25; RATE]);
        press(&mut s, Ed::Do(Act::Reverse));
        settle(&mut s);
        let other = dir.join("other.wav");
        write(&other, &Doc::new(Sample::mono(RATE as f32, vec![0.5; 100])), 0..100).unwrap();
        s.create.picked = Some(("Other".into(), other));
        s.create.section = super::super::SONG;
        press(&mut s, Ed::Channel);
        assert!(s.create.section == SOUND && ed(&mut s).hist.labels().len() == 2, "gone back to as it stands");
        press(&mut s, Ed::Picked);
        settle(&mut s);
        assert_eq!(ed(&mut s).doc().len(), RATE, "told first");
        press(&mut s, Ed::Picked);
        settle(&mut s);
        assert_eq!((ed(&mut s).doc().len(), ed(&mut s).name.as_str()), (100, "Other"));
        done(dir);
    }

    #[test]
    fn a_volume_drawn_over_the_sound_is_put_on_it_and_a_tap_takes_a_point_away() {
        let (mut s, dir) = opened("draw", vec![0.2; RATE]);
        press(&mut s, Ed::Draw(Lane::Volume));
        let r = ed(&mut s).wave;
        let tap = |s: &mut State, u: f32, h: f32| {
            let at = (r.x + u * r.w, r.y + (1.0 - h) * r.h);
            s.create_press(Cr::Edit(Ed::Wave), at);
            s.create_release(Cr::Edit(Ed::Wave), at);
        };
        tap(&mut s, 0.5, 0.5);
        tap(&mut s, 1.0, 0.0);
        tap(&mut s, 0.7, 0.9);
        tap(&mut s, 0.7, 0.9);
        assert_eq!(ed(&mut s).drawn.lanes[0].len(), 2, "the third went again");
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        press(&mut s, Ed::Do(Act::Drawn));
        settle(&mut s);
        let x = ed(&mut s).doc().read(0..RATE).left;
        assert!((x[1_000] - 0.2).abs() < 1e-3 && (x[6_000] - 0.05).abs() < 2e-3 && x[RATE - 1] < 1e-3);
        assert!(ed(&mut s).drawn.is_empty() && ed(&mut s).drawing_level.is_none());
        done(dir);
    }

    #[test]
    fn work_on_each_slice_keeps_the_slices_and_the_last_work_is_done_again() {
        let mut x = vec![0.1; RATE];
        x[RATE / 2..].fill(0.4);
        let (mut s, dir) = opened("each", x);
        ed(&mut s).cursor = RATE / 2;
        press(&mut s, Ed::Mark);
        press(&mut s, Ed::Each);
        ed(&mut s).vals[Par::Speed as usize] = 200.0;
        press(&mut s, Ed::Do(Act::Normalize));
        settle(&mut s);
        let x = ed(&mut s).doc().read(0..RATE).left;
        assert!((x[100] - x[RATE - 100]).abs() < 1e-3, "both as loud");
        press(&mut s, Ed::Do(Act::Speed));
        settle(&mut s);
        assert_eq!((ed(&mut s).doc().len(), ed(&mut s).doc().marks.clone()), (RATE / 2, vec![RATE / 4]));
        press(&mut s, Ed::Again);
        settle(&mut s);
        assert_eq!(ed(&mut s).doc().len(), RATE / 4);
        done(dir);
    }

    #[test]
    fn a_part_is_pasted_over_repeated_and_silence_put_in() {
        let (mut s, dir) = opened("over", (0..RATE).map(|i| i as f32 / RATE as f32).collect());
        press(&mut s, Ed::Smooth);
        ed(&mut s).sel = Some(0..1_000);
        press(&mut s, Ed::Copy);
        (ed(&mut s).sel, ed(&mut s).cursor) = (None, 4_000);
        press(&mut s, Ed::Over);
        let at = |s: &mut State, i: usize| (ed(s).doc().read(i..i + 1).left[0] * RATE as f32).round() as usize;
        assert_eq!((ed(&mut s).doc().len(), at(&mut s, 4_500), at(&mut s, 5_000)), (RATE, 500, 5_000));
        (ed(&mut s).sel, ed(&mut s).cursor) = (None, RATE - 400);
        press(&mut s, Ed::Over);
        assert_eq!((ed(&mut s).doc().len(), at(&mut s, RATE)), (RATE + 600, 400), "past the end it goes on");
        ed(&mut s).sel = Some(100..200);
        press(&mut s, Ed::Repeat);
        press(&mut s, Ed::Repeat);
        assert_eq!((ed(&mut s).sel.clone(), at(&mut s, 350), at(&mut s, 401)), (Some(300..400), 150, 201));
        press(&mut s, Ed::Blank);
        assert_eq!((ed(&mut s).doc().len(), at(&mut s, 350), at(&mut s, 450)), (RATE + 900, 0, 150));
        done(dir);
    }

    #[test]
    fn a_cut_that_would_click_is_led_over() {
        let (mut s, dir) = opened("smooth", (0..RATE).map(|i| if i < 4_000 { 0.5 } else { -0.5 }).collect());
        let jump = |s: &mut State| {
            let x = ed(s).doc().read(0..usize::MAX).left;
            x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
        };
        ed(&mut s).sel = Some(3_000..5_000);
        press(&mut s, Ed::Delete);
        assert!(jump(&mut s) < 0.1, "{}", jump(&mut s));
        // Half of it silenced ends without a jump too.
        ed(&mut s).sel = Some(1_000..2_000);
        press(&mut s, Ed::Do(Act::Silence));
        settle(&mut s);
        assert!(jump(&mut s) < 0.1 && ed(&mut s).doc().read(1_500..1_501).left[0] == 0.0);
        done(dir);
    }

    #[test]
    fn a_cut_led_over_for_longer_blends_the_two_parts() {
        let (mut s, dir) = opened("blend", (0..RATE).map(|i| if i < 4_000 { 0.4 } else { 0.2 }).collect());
        ed(&mut s).vals[Par::Join as usize] = 4.0;
        ed(&mut s).sel = Some(3_000..5_000);
        press(&mut s, Ed::Cut);
        // A tenth of a second at 8 kHz: 400 frames to each side.
        let x = ed(&mut s).doc().read(0..usize::MAX).left;
        let level = |i: usize| (x[i] * 100.0).round() as i32;
        assert_eq!((x.len(), level(2_590), level(3_410)), (6_000, 40, 20));
        assert!((26..=34).contains(&level(3_000)) && level(2_800) > level(3_200), "{}", level(3_000));
        done(dir);
    }

    #[test]
    fn work_on_one_side_leaves_the_other() {
        let (mut s, dir) = opened("side", vec![0.2; RATE]);
        press(&mut s, Ed::Side);
        press(&mut s, Ed::Do(Act::Silence));
        settle(&mut s);
        let x = ed(&mut s).doc().read(0..RATE);
        assert!(x.left.iter().all(|v| *v == 0.0) && x.right.iter().all(|v| (v - 0.2).abs() < 1e-3));
        ed(&mut s).vals[Par::Length as usize] = 200.0;
        press(&mut s, Ed::Do(Act::Stretch));
        settle(&mut s);
        assert_eq!(ed(&mut s).doc().len(), RATE, "one side cannot be longer than the other");
        done(dir);
    }

    #[test]
    fn long_silences_are_shortened_and_the_marks_stay_on_their_sound() {
        let mut x = vec![0.3; RATE * 3];
        x[RATE..RATE * 2].fill(0.0);
        let (mut s, dir) = opened("gaps", x);
        ed(&mut s).cursor = RATE * 2 + 100;
        press(&mut s, Ed::Mark);
        press(&mut s, Ed::Do(Act::Close));
        settle(&mut s);
        let half = RATE / 2;
        assert_eq!(
            (ed(&mut s).doc().len(), ed(&mut s).doc().marks.clone()),
            (RATE * 3 - half, vec![RATE + half + 100])
        );
        press(&mut s, Ed::Do(Act::Close));
        settle(&mut s);
        assert_eq!(ed(&mut s).hist.labels().len(), 3, "nothing more to do is no step");
        done(dir);
    }

    #[test]
    fn a_fade_is_pulled_in_by_its_handle() {
        let (mut s, dir) = opened("handle", vec![0.4; RATE]);
        (ed(&mut s).tab, ed(&mut s).snap) = (1, Snap::Off);
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        let (x, y) = ed(&mut s).handles().expect("over the levels")[0];
        let to = ed(&mut s).x_of(RATE / 4);
        s.create_press(Cr::Edit(Ed::Wave), (x, y));
        s.create_drag(Cr::Edit(Ed::Wave), to, y);
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        s.create_release(Cr::Edit(Ed::Wave), (to, y));
        settle(&mut s);
        let x = ed(&mut s).doc().read(0..RATE).left;
        assert!(x[0] == 0.0 && (x[RATE / 8] - 0.2).abs() < 0.01 && x[RATE / 4 + 20] == 0.4, "{}", x[RATE / 8]);
        assert!(ed(&mut s).hist.labels().last() == Some("Fade in") && ed(&mut s).sel.is_none());
        done(dir);
    }

    #[test]
    fn a_value_is_pulled_and_two_taps_put_it_at_its_start() {
        let (mut s, dir) = opened("turn", vec![0.1; RATE]);
        let t = Cr::Edit(Ed::Turn(Par::Gain));
        let pull = |s: &mut State, by: f32| {
            s.create_press(t, (100.0, 10.0));
            s.create_drag(t, 100.0 + by, 10.0);
            s.create_release(t, (100.0 + by, 10.0));
        };
        pull(&mut s, 90.0);
        assert_eq!(ed(&mut s).val(Par::Gain), 6.0);
        s.wheel_mods.shift = true;
        pull(&mut s, -25.0);
        assert!((ed(&mut s).val(Par::Gain) - 5.7).abs() < 0.11, "a tenth at a time: {}", ed(&mut s).val(Par::Gain));
        s.wheel_mods.shift = false;
        pull(&mut s, 0.0);
        // No finger lands on the same point twice.
        s.create_press(t, (104.0, 12.0));
        s.create_release(t, (104.5, 12.0));
        assert_eq!(ed(&mut s).val(Par::Gain), PARS[0].0);
        done(dir);
    }

    #[test]
    fn the_view_turns_its_page_after_what_plays_unless_moved_away() {
        let mut e = Session::new(Home::Nowhere, "x".into(), Doc::new(Sample::mono(1_000.0, vec![0.0; 10_000])));
        e.wave = Rect::new(0.0, 0.0, 500.0, 100.0);
        e.view(0.0, 1.0);
        e.follow(Some(490));
        e.follow(Some(510));
        assert!(e.from > 400.0 && e.from < 510.0, "{}", e.from);
        e.view(5_000.0, 1.0);
        e.follow(Some(520));
        assert_eq!(e.from, 5_000.0);
    }

    #[test]
    fn an_effects_ready_made_settings_step_round_to_its_own_start() {
        let mut e = Session::new(Home::Nowhere, "x".into(), Doc::default());
        let plain = e.fx;
        let n = crate::create::effect_kind(plain.kind).unwrap().presets().len();
        e.pick_preset(1);
        assert!(n > 0 && e.fx.knobs != plain.knobs);
        e.pick_preset(-1);
        assert_eq!(e.fx, plain);
        e.pick_preset(-1);
        assert_eq!(e.preset, n);
    }

    #[test]
    fn hits_become_slices_on_the_keys_with_notes_that_play_them_back() {
        let mut x = vec![0.0; RATE * 2];
        for k in 0..4 {
            for i in 0..1_500 {
                x[k * RATE / 2 + i] = (i as f32 * 0.7).sin() * 0.8 * (-(i as f32) / 300.0).exp();
            }
        }
        let (mut s, dir) = opened("slice", x);
        s.create.project.bpm = 120.0;
        press(&mut s, Ed::Hits);
        settle(&mut s);
        let marks = ed(&mut s).doc().marks.clone();
        assert!(marks.len() >= 3 && marks.iter().all(|m| (m + 100) % (RATE / 2) < 200), "{marks:?}");
        press(&mut s, Ed::Keys);
        settle(&mut s);
        let c = s.create.channel;
        let Sound::Sample(path, e) = s.create.project.channels[c].sound.clone() else { panic!() };
        assert_eq!((e.slicing, cue::read(&path).len()), (Slicing::Marks, 3), "{marks:?}");
        let n = &s.create.project.patterns[s.create.pattern].notes[c];
        assert_eq!(n.iter().map(|n| n.pitch).collect::<Vec<_>>(), [36, 37, 38, 39]);
        assert!(n[1].at.abs_diff(96) <= 2 && n[3].at.abs_diff(288) <= 2, "a beat apart at 120: {n:?}");
        let p = s.create.project.clone();
        let built = render::to_studio(&p, &p.clips, 0, &mut render::Decoded::default());
        let t = built.project.track(built.tracks[c].unwrap()).unwrap();
        let djsugar_studio::TrackSource::Instrument(i) = &t.source else { panic!() };
        let slices = matches!(&i.kind, djsugar_studio::instrument::Kind::Sampler { slices, .. } if slices.len() == 4);
        assert!(slices, "the keys play them");
        done(dir);
    }

    #[test]
    fn the_song_and_a_strip_of_it_open_as_sound() {
        let (mut s, dir) = opened("bounce", vec![0.1; RATE]);
        press(&mut s, Ed::Done);
        s.create.project = crate::create::Project::default();
        s.create.project.looped = Some((4, 12));
        press(&mut s, Ed::Bounce(1));
        settle(&mut s);
        let secs = s.create.project.seconds_per_step() * 8.0;
        let e = ed(&mut s);
        assert_eq!((e.name.as_str(), &e.home), ("Drums", &Home::Nowhere));
        assert!((e.doc().secs(e.doc().len()) - secs).abs() < 0.01, "the loop region alone");
        press(&mut s, Ed::Done);
        press(&mut s, Ed::Bounce(3));
        settle(&mut s);
        assert!(!s.create.editing(), "nothing plays into that strip");
        done(dir);
    }

    #[test]
    fn a_loop_set_is_kept_in_the_file_and_opens_again() {
        let (mut s, dir) = opened("loop", (0..RATE).map(|i| (i as f32 * 0.21).sin() * 0.5).collect());
        ed(&mut s).snap = Snap::Off;
        drag(&mut s, 0.25, 0.75);
        press(&mut s, Ed::Step(Par::Root, -1));
        press(&mut s, Ed::SetLoop);
        press(&mut s, Ed::Do(Act::Round));
        settle(&mut s);
        let l = ed(&mut s).doc().looped.clone().expect("a loop");
        assert!(l.root == 59 && l.span.len().abs_diff(RATE / 2) < 40, "{l:?}");
        press(&mut s, Ed::Keep);
        settle(&mut s);
        press(&mut s, Ed::Done);
        press(&mut s, Ed::Channel);
        settle(&mut s);
        assert_eq!(ed(&mut s).doc().looped, Some(l));
        done(dir);
    }

    #[test]
    fn hits_played_loosely_are_brought_to_the_songs_steps_and_go_there_as_clips() {
        // Four hits a beat apart at 120, each off by a few hundredths of a second.
        let hits = [0usize, RATE / 2 + 300, RATE - 250, RATE * 3 / 2 + 200];
        let mut x = vec![0.0; RATE * 2];
        for at in hits {
            for i in 0..1_500 {
                x[at + i] += (i as f32 * 0.7).sin() * 0.8 * (-(i as f32) / 300.0).exp();
            }
        }
        let (mut s, dir) = opened("tight", x);
        s.create.project.bpm = 120.0;
        ed(&mut s).heard = None;
        ed(&mut s).nature = Nature::Drums;
        let mut d = ed(&mut s).doc().clone();
        d.marks = hits[1..].to_vec();
        d.names.insert(hits[2], "Snare".into());
        ed(&mut s).push("Hits", d);
        ed(&mut s).heard = None;
        press(&mut s, Ed::Do(Act::Tighten));
        settle(&mut s);
        let d = ed(&mut s).doc().clone();
        assert_eq!((d.marks.clone(), d.len()), (vec![RATE / 2, RATE, RATE * 3 / 2], RATE * 2));
        assert_eq!(d.names.get(&RATE).map(String::as_str), Some("Snare"));
        let found = Onsets::find(&d.read(0..RATE * 2)).at(0.5);
        assert!(found.iter().all(|f| (f + 60) % (RATE / 2) < 120), "the sound went along: {found:?}");
        press(&mut s, Ed::Clips);
        settle(&mut s);
        let clips = &s.create.project.clips;
        let mine: Vec<_> = clips.iter().rev().take(4).rev().map(|c| (c.at - s.create.cursor, c.len)).collect();
        assert_eq!(mine, [(0, 4), (4, 4), (8, 4), (12, 4)]);
        assert_eq!((clips[clips.len() - 2].name.as_str(), s.create.section), ("Snare", SONG));
        done(dir);
    }

    #[test]
    fn a_marker_pulled_takes_its_sound_along_between_its_neighbours() {
        let mut x: Vec<f32> = (0..RATE * 2).map(|i| (i as f32 * 0.2).sin() * 0.05).collect();
        for i in 0..800 {
            x[RATE / 2 + i] += 0.8 * (i as f32 * 0.9).sin() * (-(i as f32) / 200.0).exp();
        }
        let (mut s, dir) = opened("pull", x.clone());
        ed(&mut s).snap = Snap::Off;
        ed(&mut s).nature = Nature::Drums;
        let mut d = ed(&mut s).doc().clone();
        d.marks = vec![RATE / 2, RATE];
        ed(&mut s).push("Marks", d);
        press(&mut s, Ed::Pull);
        let w = ed(&mut s).wave;
        let (from, to) = (ed(&mut s).x_of(RATE / 2), ed(&mut s).x_of(RATE * 3 / 4));
        s.create_press(Cr::Edit(Ed::Scrub), (from, w.y + 4.0));
        s.create_drag(Cr::Edit(Ed::Scrub), to, w.y + 4.0);
        s.create_release(Cr::Edit(Ed::Scrub), (to, w.y + 4.0));
        settle(&mut s);
        let d = ed(&mut s).doc().clone();
        assert!(d.len() == RATE * 2 && d.marks[0].abs_diff(RATE * 3 / 4) < 12 && d.marks[1] == RATE, "{:?}", d.marks);
        let now = d.read(0..RATE * 2).left;
        let loudest = (0..now.len()).max_by(|a, b| now[*a].abs().total_cmp(&now[*b].abs())).unwrap();
        assert!(loudest.abs_diff(d.marks[0]) < 60, "the hit is under it: {loudest}");
        assert!(now[RATE + 100..].iter().zip(&x[RATE + 100..]).all(|(a, b)| a == b), "past the next, nothing moved");
        let mut d = ed(&mut s).doc().clone();
        d.marks = vec![4_000, 8_000, 12_000];
        d.names.insert(4_000, "First".into());
        ed(&mut s).push("Marks", d);
        let (op, span) = ed(&mut s).pulled(1, 9_000).unwrap();
        ed(&mut s).work_on(op, Want::Apply, span);
        settle(&mut s);
        let d = ed(&mut s).doc().clone();
        assert_eq!((d.marks.clone(), d.names.len()), (vec![4_000, 9_000, 12_000], 1), "its neighbours stay");
        press(&mut s, Ed::Unmark);
        press(&mut s, Ed::Even);
        assert_eq!(ed(&mut s).doc().regions(&(0..RATE * 2)).len(), 16);
        done(dir);
    }

    #[test]
    fn a_take_that_comes_while_something_is_worked_on_goes_in_after_it() {
        let (mut s, dir) = opened("wait", vec![0.25; RATE]);
        ed(&mut s).cursor = RATE;
        press(&mut s, Ed::Do(Act::Normalize));
        let kept = ed(&mut s).hist.id();
        for level in [0.5, 0.25] {
            s.with_create(|c, s| c.ed_take(s, Sample::mono(RATE as f32, vec![level; 100])));
        }
        assert_eq!((ed(&mut s).doc().len(), ed(&mut s).hist.id()), (RATE, kept), "not yet");
        settle(&mut s);
        let d = ed(&mut s).doc().clone();
        assert_eq!((d.len(), d.read(RATE..RATE + 1).left[0]), (RATE + 200, 0.5));
        assert_eq!(d.read(RATE + 100..RATE + 101).left[0], 0.25, "and the next after it");
        assert!((d.read(0..1).left[0] - 0.891).abs() < 1e-3, "and the work is done too");
        done(dir);
    }

    #[test]
    fn a_name_typed_while_something_is_worked_on_goes_to_its_own_marker() {
        let (mut s, dir) = opened("late-name", (0..RATE * 2).map(|i| (i as f32 * 0.2).sin() * 0.3).collect());
        let mut d = ed(&mut s).doc().clone();
        d.marks = vec![4_000, 8_000];
        ed(&mut s).push("Marks", d);
        s.create_press(Cr::Rename(crate::sugar::create::Named::Flag(1)), (0.0, 0.0));
        ed(&mut s).sel = Some(0..4_000);
        ed(&mut s).work(Op::Speed(2.0), Want::Apply);
        s.type_text("Second");
        s.key(Key::Enter, Mods::default());
        settle(&mut s);
        let d = ed(&mut s).doc().clone();
        assert_eq!((d.marks.clone(), d.names.get(&6_000).map(String::as_str)), (vec![2_000, 6_000], Some("Second")));
        // Undone, what was picked is as it was picked.
        assert_eq!(ed(&mut s).sel, Some(0..2_000));
        s.create_press(Cr::Undo, (0.0, 0.0));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!((ed(&mut s).sel.clone(), ed(&mut s).doc().len()), (Some(0..4_000), RATE * 2));
        // The work done before the name is: the marker is somewhere else by then.
        s.create_press(Cr::Rename(crate::sugar::create::Named::Flag(1)), (0.0, 0.0));
        ed(&mut s).work(Op::Speed(2.0), Want::Apply);
        settle(&mut s);
        s.type_text("Later");
        s.key(Key::Enter, Mods::default());
        let d = ed(&mut s).doc().clone();
        assert_eq!((d.marks.clone(), d.names.get(&6_000).map(String::as_str)), (vec![2_000, 6_000], Some("Later")));
        done(dir);
    }

    #[test]
    fn regions_alone_are_slices_for_the_keys() {
        let (mut s, dir) = opened("region-keys", (0..RATE * 2).map(|i| (i as f32 * 0.2).sin() * 0.3).collect());
        press(&mut s, Ed::Keys);
        assert!(ed(&mut s).job.is_none(), "one slice is none");
        let mut d = ed(&mut s).doc().clone();
        d.name_part(0..RATE, "A".into());
        d.name_part(RATE..RATE * 2, "B".into());
        ed(&mut s).push("Regions", d);
        press(&mut s, Ed::Keys);
        settle(&mut s);
        let c = s.create.channel;
        let Sound::Sample(path, _) = s.create.project.channels[c].sound.clone() else { panic!() };
        assert_eq!(cue::read(&path), [RATE]);
        assert_eq!(s.create.project.patterns[s.create.pattern].notes[c].len(), 2);
        s.create.section = SOUND;
        press(&mut s, Ed::Pads);
        settle(&mut s);
        let c = s.create.channel;
        let Sound::Kit(k) = s.create.project.channels[c].sound.clone() else { panic!("pads") };
        assert_eq!((k.pads[0].name.as_str(), k.pads[1].name.as_str(), k.slice(1)), ("A", "B", Some((0.5, 1.0))));
        let notes = &s.create.project.patterns[s.create.pattern].notes[c];
        assert_eq!(notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [Kit::key(0), Kit::key(1)]);
        done(dir);
    }

    #[test]
    fn a_tunes_notes_are_dragged_to_other_keys_and_brought_into_the_songs() {
        let hz = |k: f32| 440.0 * ((k - 69.0) / 12.0).exp2();
        let mut x = Vec::new();
        let mut turn = 0.0f32;
        for k in [60.0, 61.3, 64.0] {
            for _ in 0..RATE / 2 {
                turn += hz(k) / RATE as f32;
                x.push((turn.fract() * std::f32::consts::TAU).sin() * 0.5);
            }
        }
        let (mut s, dir) = opened("tune", x);
        (s.create.project.root, s.create.project.scale) = (0, 1);
        press(&mut s, Ed::Tune);
        settle(&mut s);
        let keys: Vec<f32> = ed(&mut s).tune.as_ref().expect("its notes").iter().map(|b| b.key).collect();
        assert!(keys.len() == 3 && (keys[1] - 61.3).abs() < 0.15, "{keys:?}");
        ed(&mut s).cursor = RATE / 4;
        press(&mut s, Ed::Mark);
        assert!(ed(&mut s).tune.is_some(), "a marker changes no note");
        press(&mut s, Ed::InKey);
        let to: Vec<f32> = ed(&mut s).tune.iter().flatten().map(|b| b.key + b.by).collect();
        assert_eq!(to.iter().map(|k| k.round()).collect::<Vec<_>>(), [60.0, 62.0, 64.0], "C sharp is not in C major");
        ed(&mut s).vals[Par::Steady as usize] = 50.0;
        press(&mut s, Ed::AsSung);
        assert!(ed(&mut s).tune.iter().flatten().all(|b| b.by == 0.0) && ed(&mut s).val(Par::Steady) == 0.0);
        press(&mut s, Ed::Do(Act::Tune));
        assert!(ed(&mut s).job.is_none(), "nothing is asked for");
        press(&mut s, Ed::InKey);
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        // The last note taken up by three rows.
        let (r, row) = (ed(&mut s).wave, ed(&mut s).rows_of().1);
        let y = ed(&mut s).key_y(64.0);
        let x = r.x + r.w * 0.85;
        s.create_press(Cr::Edit(Ed::Wave), (x, y));
        s.create_drag(Cr::Edit(Ed::Wave), x, y - 3.0 * row);
        s.create_release(Cr::Edit(Ed::Wave), (x, y - 3.0 * row));
        press(&mut s, Ed::Do(Act::Tune));
        settle(&mut s);
        let d = ed(&mut s).doc().clone();
        let heard = djsugar_studio::pitch::note(&d.read(0..d.len()), RATE + RATE / 8, RATE * 3 / 2 - RATE / 16);
        assert!((heard.expect("a note") - 67.0).abs() < 0.3, "{heard:?}");
        assert!(ed(&mut s).tune.is_none() && d.len() == RATE * 3 / 2);
        done(dir);
    }

    #[test]
    fn a_marker_is_moved_by_its_flag_and_a_part_is_named_listed_and_kept() {
        let (mut s, dir) = opened("flags", (0..RATE).map(|i| (i as f32 * 0.21).sin() * 0.5).collect());
        ed(&mut s).snap = Snap::Off;
        ed(&mut s).cursor = RATE / 4;
        press(&mut s, Ed::Mark);
        let w = ed(&mut s).wave;
        let flag = (ed(&mut s).x_of(RATE / 4), w.y + 4.0);
        s.create_press(Cr::Edit(Ed::Scrub), flag);
        s.create_drag(Cr::Edit(Ed::Scrub), w.x + w.w * 0.5, flag.1);
        s.create_release(Cr::Edit(Ed::Scrub), (w.x + w.w * 0.5, flag.1));
        let at = ed(&mut s).doc().marks[0];
        assert!(at.abs_diff(RATE / 2) < 12, "{at}");
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(ed(&mut s).doc().marks, [RATE / 4]);
        drag(&mut s, 0.5, 0.75);
        press(&mut s, Ed::Region);
        press(&mut s, Ed::Flags);
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        let has = |s: &State, t: Cr| s.hits.iter().any(|h| h.target == Target::Create(t));
        assert!(has(&s, Cr::Rename(crate::sugar::create::Named::Flag(1))) && has(&s, Cr::Edit(Ed::Unflag(0))));
        s.create_press(Cr::Rename(crate::sugar::create::Named::Flag(1)), (0.0, 0.0));
        s.type_text("Chorus");
        s.key(Key::Enter, Mods::default());
        assert_eq!(ed(&mut s).doc().parts[0].name, "Chorus");
        // Its end pulled on, the part is longer; a tap on its bar picks it again.
        drag(&mut s, 0.75, 0.9);
        let part = ed(&mut s).doc().parts[0].span.clone();
        assert!(part.end.abs_diff(RATE * 9 / 10) < 12, "{part:?}");
        drag(&mut s, 0.01, 0.1);
        let foot = (w.x + w.w * 0.6, w.y + w.h - 8.0);
        s.create_press(Cr::Edit(Ed::Wave), foot);
        s.create_release(Cr::Edit(Ed::Wave), foot);
        assert_eq!(ed(&mut s).sel, Some(part.clone()));
        press(&mut s, Ed::Keep);
        settle(&mut s);
        press(&mut s, Ed::Done);
        press(&mut s, Ed::Channel);
        settle(&mut s);
        assert_eq!(ed(&mut s).doc().parts, [cue::Part { span: part, name: "Chorus".into() }]);
        press(&mut s, Ed::Unflag(1));
        press(&mut s, Ed::Region);
        assert_eq!(ed(&mut s).doc().parts.len(), 2, "with nothing picked, each slice");
        done(dir);
    }

    #[test]
    fn marks_go_on_a_grid_of_the_songs_tempo() {
        let (mut s, dir) = opened("grid", vec![0.1; RATE * 2]);
        s.create.project.bpm = 120.0;
        press(&mut s, Ed::Grid);
        assert_eq!(ed(&mut s).doc().marks, [RATE / 2, RATE, RATE * 3 / 2]);
        done(dir);
    }

    #[test]
    fn a_part_is_fitted_to_whole_beats_of_the_song() {
        let (mut s, dir) = opened("beats", (0..RATE * 2).map(|i| (i as f32 * 0.31).sin() * 0.4).collect());
        s.create.project.bpm = 130.0;
        press(&mut s, Ed::Kind(-1));
        assert_eq!(ed(&mut s).nature, Nature::Smooth);
        press(&mut s, Ed::Kind(1));
        press(&mut s, Ed::Do(Act::FitBeats));
        settle(&mut s);
        let beat = 60.0 / 130.0;
        let secs = |s: &mut State| {
            let d = ed(s).doc();
            d.secs(d.len())
        };
        assert!((secs(&mut s) - 4.0 * beat).abs() < 1e-3, "2 s are nearest four beats: {}", secs(&mut s));
        ed(&mut s).vals[Par::Beats as usize] = 8.0;
        press(&mut s, Ed::Do(Act::FitBeats));
        settle(&mut s);
        assert!((secs(&mut s) - 8.0 * beat).abs() < 1e-3);
        done(dir);
    }

    #[test]
    fn a_clip_is_edited_in_its_place_on_the_song() {
        let (mut s, dir) = opened("clip", vec![0.5; RATE * 2]);
        press(&mut s, Ed::Done);
        s.create.project.bpm = 120.0;
        let path = dir.join("loop.wav");
        s.create.clip = Some(s.create.project.add_take(None, path.clone(), 32, 16));
        press(&mut s, Ed::Clip);
        settle(&mut s);
        super::super::tests::paint_at(&mut s, 900.0, 420.0);
        ed(&mut s).snap = Snap::Off;
        drag(&mut s, 0.5, 1.0);
        press(&mut s, Ed::Delete);
        press(&mut s, Ed::Keep);
        settle(&mut s);
        let c = s.create.project.clips.last().unwrap();
        assert_eq!((c.at, c.len), (32, 8), "as long as the sound now is");
        assert!(c.kind != Kind::Audio(path) && c.take_of() == Some((1, 1)));
        done(dir);
    }

    #[test]
    fn two_fingers_zoom_about_their_middle_and_take_back_what_one_began() {
        let (mut s, dir) = opened("pinch", vec![0.1; RATE * 10]);
        let r = ed(&mut s).wave;
        let whole = ed(&mut s).per;
        let mid = r.x + r.w * 0.5;
        s.create_press(Cr::Edit(Ed::Wave), (mid - 50.0, r.y + 9.0));
        s.create_drag(Cr::Edit(Ed::Wave), mid - 20.0, r.y + 9.0);
        s.create.ed_pinch((mid - 50.0, 0.0), (mid + 50.0, 0.0));
        s.create.ed_pinch((mid - 200.0, 0.0), (mid + 200.0, 0.0));
        let e = ed(&mut s);
        assert!((whole / e.per - 4.0).abs() < 0.01 && e.sel.is_none() && e.tall == 1.0);
        assert!(e.frame_at(mid).abs_diff(RATE * 5) < 200, "{}", e.frame_at(mid));
        assert!(s.create.ed_wheel(mid, r.y + 9.0, 1.0, true) && ed(&mut s).per < whole / 4.0);
        let from = ed(&mut s).from;
        assert!(s.create.ed_wheel(mid, r.y + 9.0, -50.0, false) && ed(&mut s).from > from);
        s.create_release(Cr::Edit(Ed::Wave), (mid, r.y + 9.0));
        // One over the other, they draw it taller, and a point only just put down goes again.
        press(&mut s, Ed::Draw(Lane::Volume));
        s.create_press(Cr::Edit(Ed::Wave), (mid, r.y + 40.0));
        assert_eq!(ed(&mut s).drawn.lanes[0].len(), 1);
        let per = ed(&mut s).per;
        s.create.ed_pinch((mid, r.y), (mid + 9.0, r.y + 40.0));
        s.create.ed_pinch((mid, r.y), (mid + 9.0, r.y + 120.0));
        let e = ed(&mut s);
        assert!((e.tall - 3.0).abs() < 0.01 && e.per == per && e.drawn.is_empty());
        (e.sel, e.grab) = (None, None);
        press(&mut s, Ed::Zoom);
        assert_eq!(ed(&mut s).tall, 1.0, "Fit puts it back");
        done(dir);
    }

    #[test]
    fn every_tool_is_on_the_screen_with_room_to_touch_and_none_covers_another() {
        let (mut s, dir) = opened("paint", (0..RATE).map(|i| (i as f32 * 0.3).sin()).collect());
        s.create.editor.clip = Some((RATE as f32, ed(&mut s).doc().pieces.clone()));
        for (w, h) in [(772.0, 360.0), (890.0, 411.0), (412.0, 915.0), (1600.0, 1000.0)] {
            // The tabs, those of many parts once for each.
            let parts = slices::Part::ALL.map(|p| (SLICE, Ed::Part(p)));
            let dirt = clean::Dirt::ALL.map(|d| (CLEAN, Ed::Dirt(d)));
            let paint = [false, true].map(|b| (PAINT, Ed::Brush(b)));
            let rest = [0, 1, 2, EFFECT, 7].map(|t| (t, Ed::Tab(t as u8)));
            for (tab, open) in parts.into_iter().chain(dirt).chain(paint).chain(rest) {
                let name = TABS[tab].1;
                press(&mut s, open);
                for spectral in [false, true] {
                    (ed(&mut s).tab, ed(&mut s).spectral) = (tab, spectral);
                    super::super::tests::paint_at(&mut s, w, h);
                    settle(&mut s);
                    super::super::tests::paint_at(&mut s, w, h);
                    let wave = ed(&mut s).wave;
                    assert!(wave.h >= 70.0, "{name} at {w}x{h}: {wave:?}");
                    let is = |t: Target| matches!(t, Target::Create(Cr::Edit(e)) if !matches!(e, Ed::Wave | Ed::Overview | Ed::Scrub));
                    let tools: Vec<_> = s.hits.iter().filter(|h| is(h.target)).map(|h| (h.target, h.rect)).collect();
                    assert!(tools.len() > TABS.len() + 3);
                    for (i, (t, a)) in tools.iter().enumerate() {
                        let fits = a.x >= -0.5 && a.x + a.w <= w + 0.5 && a.y + a.h <= h + 0.5;
                        assert!(fits && a.w >= TOUCH - 0.5 && a.h >= TOUCH - 0.5, "{t:?} at {w}: {a:?}");
                        for (u, b) in &tools[i + 1..] {
                            let apart = a.x + a.w <= b.x + 0.5
                                || b.x + b.w <= a.x + 0.5
                                || a.y + a.h <= b.y + 0.5
                                || b.y + b.h <= a.y + 0.5;
                            assert!(apart, "{t:?} covers {u:?} at {w}: {a:?} {b:?}");
                        }
                    }
                }
            }
        }
        s.create.section = RACK;
        assert!(!s.create.editing());
        done(dir);
    }

    /// The editor's tabs and its spectrum as pictures on a phone and a desktop, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn editor_shots() {
        let Ok(out) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&out).unwrap();
        let mut noise = djsugar_studio::dsp::Noise::default();
        let x = (0..RATE * 6).map(|i| {
            let (beat, t) = (i % (RATE / 2), i as f32 / RATE as f32);
            let hit = (-(beat as f32) / 700.0).exp();
            let kick = (beat as f32 * 0.05).sin() * hit;
            (kick * 0.6 + noise.white() * hit * 0.2 + (t * 2_600.0).sin() * 0.12 + noise.white() * 0.01) * 0.9
        });
        let (mut s, dir) = opened("shots", x.collect());
        press(&mut s, Ed::Hits);
        settle(&mut s);
        ed(&mut s).name_flag(2, "Fill");
        for (from, name) in [(0, "Verse"), (3, "Chorus")] {
            let mut d = ed(&mut s).doc().clone();
            d.name_part(RATE * from..RATE * (from + 2), name.into());
            ed(&mut s).push("Region", d);
        }
        for (tag, w, h, scale) in
            [("phone", 2316u32, 1080u32, 2.6f32), ("tall", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)]
        {
            let size = (w, h, scale);
            for (tab, (_, name)) in TABS.iter().enumerate() {
                (ed(&mut s).tab, ed(&mut s).spectral, ed(&mut s).rows) = (tab, tab == PAINT, 0);
                let (lw, lh) = (w as f32 / scale, h as f32 / scale);
                super::super::tests::paint_at(&mut s, lw, lh);
                drag(&mut s, 0.2, 0.45);
                ed(&mut s).band = (tab == PAINT).then_some((300.0, 900.0));
                settle(&mut s);
                super::super::tests::shot(
                    &mut s,
                    (w, h, scale),
                    &format!("{out}/{tag}-edit-{}.ppm", name.to_lowercase()),
                );
                if tab == PAINT {
                    press(&mut s, Ed::Brush(true));
                    let w = ed(&mut s).wave;
                    ed(&mut s).vals[Par::Brush as usize] = 12.0;
                    s.create_press(Cr::Edit(Ed::Wave), (w.x + w.w * 0.3, w.y + w.h * 0.4));
                    for (x, y) in [(0.4, 0.3), (0.5, 0.35), (0.6, 0.6), (0.7, 0.62)] {
                        s.create_drag(Cr::Edit(Ed::Wave), w.x + w.w * x, w.y + w.h * y);
                    }
                    s.create_release(Cr::Edit(Ed::Wave), (w.x + w.w * 0.7, w.y + w.h * 0.62));
                    // Each picture is drawn by a painter of its own, which has none of the last one's.
                    ed(&mut s).pic = None;
                    settle(&mut s);
                    let to = format!("{out}/{tag}-edit-brush.ppm");
                    super::super::tests::shot(&mut s, size, &to);
                    press(&mut s, Ed::Brush(false));
                }
                if tab == SLICE {
                    press(&mut s, Ed::Part(slices::Part::Names));
                    press(&mut s, Ed::Flags);
                    let to = format!("{out}/{tag}-edit-markers.ppm");
                    super::super::tests::shot(&mut s, (w, h, scale), &to);
                    press(&mut s, Ed::Flags);
                    press(&mut s, Ed::Part(slices::Part::Cut));
                }
            }
            // A fade out held half pulled in, bent, on one side.
            (ed(&mut s).tab, ed(&mut s).spectral, ed(&mut s).side) = (1, false, Some(false));
            super::super::tests::paint_at(&mut s, w as f32 / scale, h as f32 / scale);
            let (x, y) = ed(&mut s).handles().expect("over the levels")[1];
            let to = (x - ed(&mut s).wave.w * 0.1, y + 40.0);
            s.create_press(Cr::Edit(Ed::Wave), (x, y));
            s.create_drag(Cr::Edit(Ed::Wave), to.0, to.1);
            super::super::tests::shot(&mut s, (w, h, scale), &format!("{out}/{tag}-edit-fade.ppm"));
            (ed(&mut s).grab, ed(&mut s).side) = (None, None);
        }
        done(dir);
    }

    /// A tune's notes on their keys, one of them moved, as pictures.
    #[test]
    #[ignore = "writes pictures"]
    fn tune_shots() {
        let Ok(out) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&out).unwrap();
        let mut x = Vec::new();
        let mut turn = 0.0f32;
        for (k, n) in [(57.2, 3), (60.0, 2), (61.8, 1), (64.1, 4), (62.0, 2), (0.0, 1), (60.3, 5)] {
            let long = RATE * n / 6;
            for i in 0..long {
                let sway = (i as f32 / RATE as f32 * 34.0).sin() * 0.12;
                turn += 440.0 * ((k + sway - 69.0) / 12.0f32).exp2() / RATE as f32;
                let t = i as f32 / long as f32;
                let loud = if k > 0.0 { (t * 14.0).min(1.0) * (1.2 - t).min(1.0) * 0.6 } else { 0.0 };
                let v = turn.fract() * std::f32::consts::TAU;
                x.push((v.sin() + (2.0 * v).sin() * 0.4) * loud);
            }
        }
        let (mut s, dir) = opened("tuneshots", x);
        (s.create.project.root, s.create.project.scale) = (0, 1);
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            press(&mut s, Ed::Tab(2));
            ed(&mut s).tune = None;
            press(&mut s, Ed::Tune);
            settle(&mut s);
            press(&mut s, Ed::InKey);
            if let Some(b) = ed(&mut s).tune.as_mut().and_then(|t| t.get_mut(3)) {
                b.by = 67.0 - b.key;
            }
            super::super::tests::paint_at(&mut s, w as f32 / scale, h as f32 / scale);
            settle(&mut s);
            super::super::tests::shot(&mut s, (w, h, scale), &format!("{out}/{tag}-tune.ppm"));
        }
        done(dir);
    }

    /// How long the work takes on five minutes of stereo; run with `--release -- --ignored --nocapture speed`.
    #[test]
    #[ignore = "measures"]
    fn speed_of_the_editor() {
        let rate = 48_000.0;
        let mut n = djsugar_studio::dsp::Noise::default();
        let side = |n: &mut djsugar_studio::dsp::Noise| -> Vec<f32> {
            (0..48_000 * 300).map(|i| (i as f32 * 0.03).sin() * 0.4 + n.white() * 0.05).collect()
        };
        let s = Sample::stereo(rate, side(&mut n), side(&mut n));
        let time = |name: &str, f: &mut dyn FnMut()| {
            let at = Instant::now();
            f();
            println!("{name}: {:.2} ms", at.elapsed().as_secs_f64() * 1000.0);
        };
        let mut d = Doc::default();
        time("open (peaks)", &mut || d = Doc::new(s.clone()));
        let mut cols = Vec::new();
        time("waveform, all of it, 1600 columns", &mut || d.columns(0.0, 9_000.0, 1_600, &mut cols));
        time("waveform, 300 frames a column", &mut || d.columns(1e6, 300.0, 1_600, &mut cols));
        time("cut a minute, paste it", &mut || {
            let c = d.slice(0..48_000 * 60);
            d.replace(0..48_000 * 60, Vec::new());
            d.replace(48_000 * 100..48_000 * 100, c);
        });
        for op in [
            Op::Gain(-3.0),
            Op::Centre,
            Op::Even,
            Op::Denoise(spectrum::Hiss::Quietest, 18.0, 0.0),
            Op::Denoise(spectrum::Hiss::Changing, 18.0, 0.0),
            Op::Deroom(0.6, 0.6),
            Op::Depop(12.0),
            Op::Deess(0.5),
            Op::Paint(Box::new(Mask { band: Some((300.0, 900.0)), ..Mask::default() }), How::Level(0.0, 1.0)),
            Op::Paint(Box::new(Mask { band: Some((300.0, 900.0)), ..Mask::default() }), How::Blend),
            Op::Declick(0.5, repair::Tick::Click),
            Op::Declick(0.5, repair::Tick::Crackle),
            Op::Declip,
            Op::Dehum,
            Op::Speed(1.1),
            Op::Stretch(Time { ratio: 1.1, ..Time::default() }),
            Op::Stretch(Time { semis: 3.0, vowels: Some(0.0), nature: Nature::Voice, ..Time::default() }),
            Op::Effect(Box::new(djsugar_studio::fx::EffectSpec::new(EffectKind::Reverb))),
        ] {
            time(op.name(), &mut || drop(op.run(&s, 0, 0)));
        }
        let lean = |x: &[f32]| x.iter().enumerate().map(|(i, x)| x + (i as f32 * 1e-6).sin() * 0.1).collect();
        let leant = Sample::stereo(rate, lean(&s.left), lean(&s.right));
        time("DC offset that wanders", &mut || drop(Op::Centre.run(&leant, 0, 0)));
        time("find hits", &mut || drop(Onsets::find(&s).at(0.6)));
        time("picture 900 by 300", &mut || {
            let read =
                |at: i64, n: usize| (0..n).map(|i| s.left[((at.max(0) as usize) + i).min(s.len() - 1)]).collect();
            drop(spectrum::picture(read, rate, (0.0, 16_000.0), &Sight::new(rate), 900, 300));
        });
    }
}
