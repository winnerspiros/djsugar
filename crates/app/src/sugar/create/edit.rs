//! The audio editor: a channel's sample, a song's clip or a take opened up as a waveform or its spectrum, with cut
//! and paste, levels, time, cleaning, Create's own effects and slices, all of it undone a step at a time. Work on
//! the sound runs off the screen's thread, and nothing is written until it is kept.

use std::borrow::Cow;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djsugar_studio::Sample;
use djsugar_studio::fx::EffectKind;
use djsugar_studio::onsets::Onsets;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{self, Look, TOUCH};
use super::record::Dest;
use super::{Cr, Create, SONG, SOUND, hit, say};
use crate::create::sound::{Slicing, key_shift};
use crate::create::{CURVES, Insert, KNOBS, Kind, Note, STEP, Sound, cue, insert_name, look, render};
use crate::state::{Key, Mods, State, Target};
use crate::sugar::fade;

pub mod doc;
mod ops;
mod repair;
pub mod row;
mod spectrum;

use doc::{Doc, History, Peak, Piece};
use ops::{Done, Op, Voices};
use row::Item;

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
    Delete,
    Crop,
    Do(Act),
    /// Worked and played, but not kept.
    Try(Act),
    Step(Par, i8),
    Curve,
    Effect(i8),
    Knob(u8),
    KnobPage,
    /// The open tab's next buttons, where there is no room for all.
    More,
    /// The noise's print taken from the selection, or thrown away.
    Learn,
    Mark,
    Beats,
    Hits,
    Unmark,
    Keys,
    Channels,
    Keep,
    NewChannel,
    ToSong,
    ToFile,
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
    Swap,
    Mono,
    Width,
    Silence,
    Stretch,
    Speed,
    FitTempo,
    FitKey,
    Denoise,
    Declick,
    Declip,
    Dehum,
    Gate,
    TrimEnds,
    Erase,
    Isolate,
    BoxGain,
    Effect,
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
}

/// Each value's start, step and ends.
const PARS: [(f32, f32, f32, f32); 12] = [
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

const TABS: [&str; 7] = ["Edit", "Level", "Time", "Clean", "Effect", "Slice", "Keep"];

/// Where the sound came from, and goes back to.
#[derive(Clone, Debug, PartialEq)]
enum Home {
    Channel(PathBuf),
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
enum Want {
    /// Put in place of the span, or only played.
    Apply,
    Try,
    Save(Where),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Where {
    Home,
    Channel,
    Song,
    File,
    Keys,
    Channels,
}

enum Got {
    Work(Done),
    Files(Vec<PathBuf>),
}

/// The document's state, first frame, frames to a point and columns a waveform was drawn of.
type Seen = (u64, f64, f64, usize);

type Slot<T> = Arc<Mutex<Option<T>>>;
type Opening = Slot<Result<Doc, String>>;

struct Job {
    want: Want,
    label: String,
    span: Range<usize>,
    slot: Slot<Result<Got, String>>,
    since: Instant,
}

#[derive(Clone, Copy, Debug)]
enum Grab {
    /// The span picked from here on; `was` what was picked before, for a pinch to give back.
    Pick(usize, f32),
    /// The selection's end that moves.
    Edge(bool),
    Overview(f64),
    Knob(f32),
}

/// The spectrum's picture: which, of what (the document's step, the view and size), and its pixels until drawn.
struct Picture {
    key: u64,
    of: (u64, f64, f64),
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
    looped: bool,
    spectral: bool,
    snap: Snap,
    tab: usize,
    /// The page of the tab's buttons, on a low screen.
    rows: usize,
    vals: [f32; PARS.len()],
    curve: u8,
    fx: Insert,
    page: usize,
    noise: Option<Box<spectrum::Print>>,
    heard: Option<Heard>,
    hearing: Option<Slot<Heard>>,
    heard_at: Option<u64>,
    job: Option<Job>,
    grab: Option<Grab>,
    was: Option<Range<usize>>,
    tapped: Option<(Instant, f32)>,
    pinch: Option<(f64, f64, f32)>,
    list: bool,
    wave: Rect,
    over: Rect,
    /// The columns drawn last, with what they were drawn of.
    cols: (Option<Seen>, Vec<Peak>),
    whole: (Option<(u64, usize)>, Vec<Peak>),
    /// The selection's loudest sample, worked out when it changes.
    peak: (Option<(u64, Range<usize>)>, f32),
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
}

impl std::fmt::Debug for Editor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("editor")
    }
}

/// Runs `f` on a thread of its own and leaves its answer in the slot.
fn away<T: Send + 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> Slot<T> {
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

fn taken<T>(slot: &Slot<T>) -> Option<T> {
    slot.lock().ok()?.take()
}

fn read(path: &Path) -> Result<Doc, String> {
    let t = sugar_decode::file(path).map_err(|e| e.to_string())?;
    let (left, right) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
    let mut d = Doc::new(Sample::stereo(t.rate as f32, left, right));
    d.marks = cue::read(path);
    d.marks.retain(|m| *m < t.frames.len());
    Ok(d)
}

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

/// Writes `pieces` as a float WAV, which holds every level as it is, with its markers.
fn write(path: &Path, rate: f32, pieces: &[Piece], marks: &[usize]) -> Result<(), String> {
    use djsugar_engine::audio_out::{AudioFormat, ExportWriter};
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut w = ExportWriter::create(path, AudioFormat::Wav(32), rate as u32).map_err(err)?;
    let mut flat = Vec::new();
    for p in pieces {
        let r = p.from..p.from + p.len;
        for (l, r) in p.buf.s.left[r.clone()].chunks(8192).zip(p.buf.s.right[r].chunks(8192)) {
            flat.clear();
            flat.extend(l.iter().zip(r).flat_map(|(l, r)| [*l, *r]));
            w.write(&flat).map_err(err)?;
        }
    }
    w.finish().map_err(err)?;
    cue::write(path, marks).map_err(err)
}

impl Session {
    fn new(home: Home, name: String, doc: Doc) -> Session {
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
            looped: false,
            spectral: false,
            snap: Snap::default(),
            tab: 0,
            rows: 0,
            vals: PARS.map(|p| p.0),
            curve: 3,
            fx: Insert::new(4),
            page: 0,
            noise: None,
            heard: None,
            hearing: None,
            heard_at: None,
            job: None,
            grab: None,
            was: None,
            tapped: None,
            pinch: None,
            list: false,
            wave: Rect::new(0.0, 0.0, 0.0, 0.0),
            over: Rect::new(0.0, 0.0, 0.0, 0.0),
            cols: (None, Vec::new()),
            whole: (None, Vec::new()),
            peak: (None, 0.0),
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
        self.hist.push(label.into(), doc);
        self.settle();
    }

    /// Keeps the cursor, selection and view inside the document as it is now.
    fn settle(&mut self) {
        let n = self.doc().len();
        self.cursor = self.cursor.min(n);
        self.sel = self.sel.take().map(|r| r.start.min(n)..r.end.min(n)).filter(|r| r.len() > 1);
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
        let v = |p| self.val(p);
        let nothing = "Pick a part in the spectrum first";
        let boxed = |inside, outside| self.band.map(|b| Op::Band(b, inside, outside)).ok_or(nothing.to_owned());
        Ok(match a {
            Act::Gain => Op::Gain(v(Par::Gain)),
            Act::Normalize => Op::Normalize(v(Par::Peak)),
            Act::Loudness => Op::Loudness(v(Par::Loudness)),
            Act::FadeIn => Op::FadeIn(self.curve),
            Act::FadeOut => Op::FadeOut(self.curve),
            Act::Reverse => Op::Reverse,
            Act::Invert => Op::Invert,
            Act::Centre => Op::Centre,
            Act::Swap => Op::Swap,
            Act::Mono => Op::Mono,
            Act::Width => Op::Width(v(Par::Width) / 100.0),
            Act::Silence => Op::Silence,
            Act::Stretch => Op::Stretch(f64::from(v(Par::Length)) / 100.0, v(Par::Pitch)),
            Act::Speed => Op::Speed(f64::from(v(Par::Speed)) / 100.0),
            Act::FitTempo => {
                let g = self.heard.and_then(|h| h.grid).ok_or("No steady beat was heard in it")?;
                Op::Stretch(g.bpm / f64::from(song.bpm.max(20.0)), 0.0)
            }
            Act::FitKey => {
                let k = self.heard.and_then(|h| h.key).ok_or("No key was heard in it")?;
                let minor = crate::create::SCALES[song.scale.min(crate::create::SCALES.len() - 1)].1.contains(&3);
                Op::Stretch(1.0, f32::from(key_shift(k, song.root % 12, minor)))
            }
            Act::Denoise => Op::Denoise(self.noise.clone(), v(Par::Denoise)),
            Act::Declick => Op::Declick(v(Par::Clicks) / 100.0),
            Act::Declip => Op::Declip,
            Act::Dehum => Op::Dehum,
            Act::Gate => Op::Gate(v(Par::Gate)),
            Act::TrimEnds => Op::TrimEnds(v(Par::Gate)),
            Act::Erase => boxed(0.0, 1.0)?,
            Act::Isolate => boxed(1.0, 0.0)?,
            Act::BoxGain => boxed(djsugar_studio::dsp::db_to_gain(v(Par::BoxGain)), 1.0)?,
            Act::Effect => Op::Effect(Box::new(render::effect(song, &self.fx))),
            Act::Voice => Op::Voice(Voices::Only),
            Act::NoVoice => Op::Voice(Voices::Without),
        })
    }

    /// Starts `op` over the selection on a thread of its own.
    fn work(&mut self, op: Op, want: Want) {
        let (span, d) = (self.span(), self.doc().clone());
        let margin = (op.margin() * d.rate) as usize;
        let ends = span.start.saturating_sub(margin)..(span.end + margin).min(d.len());
        let label = op.name().to_owned();
        let (lead, after) = (span.start - ends.start, ends.end - span.end);
        let slot = away("create-edit", move || op.run(&d.read(ends), lead, after).map(Got::Work));
        self.job = Some(Job { want, label, span, slot, since: crate::clock::now() });
    }

    /// Writes `files` (each a span of the document) in the background, to go to `to` once they are.
    fn save(&mut self, to: Where, files: Vec<(PathBuf, Range<usize>)>) {
        let d = self.doc().clone();
        let slot = away("create-keep", move || {
            for (path, r) in &files {
                let marks: Vec<usize> =
                    d.marks.iter().filter(|m| **m > r.start && **m < r.end).map(|m| m - r.start).collect();
                write(path, d.rate, &d.slice(r.clone()), &marks)?;
            }
            Ok(Got::Files(files.into_iter().map(|f| f.0).collect()))
        });
        let span = self.span();
        self.job = Some(Job { want: Want::Save(to), label: "Keep".into(), span, slot, since: crate::clock::now() });
    }

    /// Listens again once the document has changed and nothing listens yet.
    fn listen(&mut self) {
        if let Some(got) = self.hearing.as_ref().and_then(taken) {
            (self.heard, self.hearing) = (Some(got), None);
        }
        let d = self.doc();
        if self.hearing.is_some() || self.heard_at == Some(self.hist.id()) || d.secs(d.len()) > LISTEN {
            return;
        }
        let d = d.clone();
        self.heard_at = Some(self.hist.id());
        self.hearing = Some(away("create-hear", move || hear(&d)));
    }

    /// The spectrum's picture of the view as it is now, asked for when the one there is of another.
    fn look(&mut self) {
        if let Some(p) = self.drawing.as_ref().and_then(taken) {
            (self.pic, self.drawing) = (Some(p), None);
        }
        let of = (self.hist.id(), self.from, self.per);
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
            let px = spectrum::picture(read, d.rate, (of.1, per), size.0, size.1);
            Picture { key, of, size, px: Some(px) }
        }));
    }

    fn dirty(&self) -> bool {
        self.hist.id() != self.kept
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
const CHANNELS: usize = 16;

impl Editor {
    pub fn busy(&self) -> bool {
        let working = |s: &Session| s.job.is_some() || s.hearing.is_some() || s.drawing.is_some();
        self.opening.is_some() || self.open.as_ref().is_some_and(|s| working(s))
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

    fn ed_open(&mut self, home: Home, name: String, path: PathBuf) {
        self.editor.opening = Some((home, name, away("create-open", move || read(&path))));
        self.section = SOUND;
    }

    /// A take recorded in the editor: put in at the cursor or over the selection, or opened when nothing is.
    pub(super) fn ed_take(&mut self, s: &mut State, x: Sample) {
        let Some(e) = self.editor.open.as_deref_mut() else {
            self.editor.open = Some(Box::new(Session::new(Home::Nowhere, "Take".into(), Doc::new(x))));
            self.section = SOUND;
            return;
        };
        let mut d = e.doc().clone();
        let x = if x.rate == d.rate { x } else { ops::respeed(&x, f64::from(x.rate / d.rate)) };
        let r = e.sel.clone().unwrap_or(e.cursor..e.cursor);
        let n = x.len();
        d.replace(r.clone(), doc::whole(Sample { rate: d.rate, ..x }));
        e.sel = Some(r.start..r.start + n);
        e.push("Take", d);
        say(s, "The take is in, and picked".into());
    }

    pub(super) fn ed_press(&mut self, s: &mut State, t: Ed) {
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
            Ed::Rec if self.rec.recording() => return self.rec_end(s),
            Ed::Rec => return self.rec_begin(s, Dest::Editor),
            _ => {}
        }
        let tap = self.tap;
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        if t != Ed::Done {
            e.leaving = None;
        }
        // The document waits for the work on it: only looking and hearing go on meanwhile.
        let looks = matches!(
            t,
            Ed::Done
                | Ed::Play
                | Ed::Loop
                | Ed::Spectrum
                | Ed::Snap
                | Ed::Zoom
                | Ed::All
                | Ed::More
                | Ed::Tab(_)
                | Ed::Overview
                | Ed::Step(..)
        );
        if e.job.is_some() && !looks {
            return say(s, "Still working on the last one".into());
        }
        match t {
            Ed::Done => {
                if e.dirty() && e.leaving.is_none_or(|at| at.elapsed() > Duration::from_secs(4)) {
                    e.leaving = Some(crate::clock::now());
                    return say(s, "Not kept yet: tap DONE again to leave it".into());
                }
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
                e.spectral ^= true;
                e.band = None;
            }
            Ed::Snap => {
                e.snap = match e.snap {
                    Snap::Off => Snap::Zero,
                    Snap::Zero => Snap::Beat,
                    Snap::Beat => Snap::Marks,
                    Snap::Marks => Snap::Off,
                }
            }
            Ed::Zoom => match e.sel.clone() {
                Some(r) => e.zoom_to(&r),
                None => e.view(0.0, 0.0),
            },
            Ed::All => {
                e.sel = Some(0..e.doc().len()).filter(|r| !r.is_empty());
                e.band = None;
            }
            Ed::History => e.list ^= true,
            Ed::Go(i) => {
                e.list = false;
                if e.hist.go(usize::from(i)) {
                    e.settle();
                }
            }
            Ed::Tab(n) => (e.tab, e.rows) = (usize::from(n), 0),
            Ed::More => e.rows += 1,
            Ed::Wave => e.press(tap),
            Ed::Overview => {
                let n = e.doc().len() as f64;
                let at = f64::from((tap.0 - e.over.x) / e.over.w.max(1.0)) * n;
                let wide = e.per * f64::from(e.wave.w);
                // Taken where it is held, or brought there.
                let hold = if (e.from..e.from + wide).contains(&at) { at - e.from } else { wide * 0.5 };
                e.grab = Some(Grab::Overview(hold));
                e.view(at - hold, e.per);
            }
            Ed::Cut | Ed::Copy | Ed::Delete | Ed::Crop | Ed::Paste | Ed::PasteMix => self.ed_clip(s, t),
            Ed::Do(a) | Ed::Try(a) => {
                if e.doc().is_empty() {
                    return;
                }
                match e.op(a, &self.project) {
                    Ok(op) => e.work(op, if matches!(t, Ed::Try(_)) { Want::Try } else { Want::Apply }),
                    Err(why) => say(s, why),
                }
            }
            Ed::Step(p, by) => {
                let (_, step, lo, hi) = PARS[p as usize];
                let v = &mut e.vals[p as usize];
                *v = (*v + f32::from(by) * step).clamp(lo, hi);
            }
            Ed::Curve => e.curve = (e.curve + 1) % CURVES.len() as u8,
            Ed::Effect(by) => {
                let n = EffectKind::ALL.len() as i32;
                let kind = (i32::from(e.fx.kind) - 1 + i32::from(by)).rem_euclid(n) + 1;
                (e.fx, e.page) = (Insert::new(kind as u8), 0);
            }
            Ed::Knob(n) => e.grab = e.fx.knobs.get(usize::from(n)).map(|v| Grab::Knob(*v)),
            Ed::KnobPage => e.page += 1,
            Ed::Learn => {
                e.noise = match (&e.noise, &e.sel) {
                    (Some(_), _) => None,
                    (None, Some(r)) => Some(Box::new(spectrum::Print::of(&e.doc().read(r.clone()), true))),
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
                d.set_marks(&e.span(), []);
                e.push("Clear marks", d);
            }
            Ed::Beats | Ed::Hits => self.ed_marks(s, t),
            Ed::Keys => self.ed_save(s, Where::Keys),
            Ed::Channels => self.ed_save(s, Where::Channels),
            Ed::Keep => self.ed_save(s, Where::Home),
            Ed::NewChannel => self.ed_save(s, Where::Channel),
            Ed::ToSong => self.ed_save(s, Where::Song),
            Ed::ToFile => self.ed_save(s, Where::File),
            Ed::Channel | Ed::Clip | Ed::Rec => {}
        }
    }

    /// Cut, copy, paste and the rest that only moves sound about.
    fn ed_clip(&mut self, s: &mut State, t: Ed) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let mut d = e.doc().clone();
        if let Ed::Paste | Ed::PasteMix = t {
            let Some((rate, pieces)) = self.editor.clip.clone() else {
                return say(s, "Nothing was cut or copied".into());
            };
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
            if t == Ed::Paste {
                d.replace(r.clone(), pieces);
            } else {
                d.mix(r.start, &doc::join(d_rate, &pieces));
            }
            e.sel = Some(r.start..r.start + n);
            return e.push(if t == Ed::Paste { "Paste" } else { "Mix in" }, d);
        }
        let Some(r) = e.sel.clone() else { return say(s, "Drag over a part first".into()) };
        if let Ed::Cut | Ed::Copy = t {
            self.editor.clip = Some((d.rate, d.slice(r.clone())));
        }
        let label = match t {
            Ed::Copy => return say(s, format!("{} copied", clock(d.secs(r.len())))),
            Ed::Crop => {
                d.crop(r);
                (e.cursor, e.sel) = (0, None);
                "Crop"
            }
            _ => {
                d.replace(r.clone(), Vec::new());
                (e.cursor, e.sel) = (r.start, None);
                if t == Ed::Cut { "Cut" } else { "Delete" }
            }
        };
        e.push(label, d);
    }

    /// Markers on the beats, or where something is struck, in the selection.
    fn ed_marks(&mut self, s: &mut State, t: Ed) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let (r, mut d) = (e.span(), e.doc().clone());
        let marks: Vec<usize> = if t == Ed::Beats {
            let Some(g) = e.heard.and_then(|h| h.grid) else { return say(s, "No steady beat was heard in it".into()) };
            let beat = g.beat_frames(d.rate as u32);
            let first = g.first_beat - (g.first_beat / beat).floor() * beat;
            (0..).map(|k| (first + f64::from(k) * beat) as usize).take_while(|m| *m < r.end).collect()
        } else {
            let hits = Onsets::find(&d.read(r.clone())).at(e.val(Par::Sense) / 100.0);
            hits.into_iter().map(|h| h + r.start).collect()
        };
        // The span's own start needs none: a slice of nothing would come before it.
        let first = r.start + (d.rate * 0.01) as usize;
        d.set_marks(&r, marks.into_iter().filter(|m| *m >= first));
        let n = d.regions(&r).len();
        e.push(if t == Ed::Beats { "Mark beats" } else { "Mark hits" }, d);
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
        let (Some(e), Some(desk)) = (self.editor.open.as_deref(), &mut self.booth) else { return };
        if let Some((rate, pieces)) = other {
            return desk.play(&pieces, rate, 0..doc::length(&pieces), e.looped);
        }
        let n = e.doc().len();
        let span = e.sel.clone().unwrap_or(if e.cursor + 1 >= n { 0..n } else { e.cursor..n });
        desk.play(&e.doc().pieces, e.doc().rate, span, e.looped);
    }

    /// Writes the document, or the selection, and sends it where it goes once written.
    fn ed_save(&mut self, s: &mut State, to: Where) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let all = 0..e.doc().len();
        if all.is_empty() {
            return say(s, "There is nothing in it".into());
        }
        let safe: String =
            e.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(60).collect();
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
            e.job = Some(Job { want: Want::Save(to), label: "Save".into(), span, slot, since });
            return;
        }
        let Some(dir) = super::sound::own_dir("edits") else { return say(s, "No room to keep it".into()) };
        let stamp = super::sound::stamp();
        let file = |k: usize| dir.join(format!("{safe}-{stamp}-{k}.wav"));
        let spans = match to {
            Where::Home => vec![all],
            Where::Channels => e.doc().regions(&e.span()),
            _ => vec![e.span()],
        };
        if to == Where::Channels && !(2..=CHANNELS).contains(&spans.len()) {
            return say(s, format!("Mark 2 to {CHANNELS} slices first, with BEATS, HITS or MARK"));
        }
        e.save(to, spans.into_iter().enumerate().map(|(k, r)| (file(k + 1), r)).collect());
    }

    /// Puts what was written where it goes.
    fn ed_saved(&mut self, s: &mut State, to: Where, span: &Range<usize>, files: Vec<PathBuf>) {
        let Some(e) = self.editor.open.as_deref() else { return };
        let (d, name, home) = (e.doc().clone(), e.name.clone(), e.home.clone());
        let Some(path) = files.first().cloned() else { return };
        if to == Where::File {
            let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            s.scan();
            return say(s, format!("Saved {file} to the library"));
        }
        self.edit();
        let per = self.project.seconds_per_step();
        let ticks = |frames: usize| (d.secs(frames) / per * f64::from(STEP)).round() as u32;
        let told = match to {
            Where::Home => match self.ed_home(&home, &d, &path) {
                true => format!("{name} is kept"),
                false => {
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
            Where::Channels => {
                let regions = d.regions(span);
                let len = self.project.patterns[self.pattern].len;
                for (k, (f, r)) in files.iter().zip(&regions).enumerate() {
                    let c = self
                        .project
                        .add_channel(&format!("{name} {}", k + 1), Sound::Sample(f.clone(), Default::default()));
                    let step = (ticks(r.start - span.start) + STEP / 2) / STEP;
                    if step < len {
                        self.project.patterns[self.pattern].steps[c][step as usize] = 100;
                    }
                }
                self.section = super::RACK;
                format!("{} slices, each a channel", regions.len())
            }
            Where::Channel | Where::File => {
                self.channel = self.project.add_channel(&name, Sound::Sample(path.clone(), Default::default()));
                format!("{name} is a new channel")
            }
        };
        if let Some(e) = self.editor.open.as_deref_mut()
            && to == Where::Home
        {
            e.kept = e.hist.id();
            e.home = match &home {
                Home::Clip(_, at) => Home::Clip(path, *at),
                _ => Home::Channel(path),
            };
        }
        self.start(s);
        say(s, told);
    }

    /// The channel or clip that played the file the document was read from plays `path` now; false when it is gone.
    fn ed_home(&mut self, home: &Home, d: &Doc, path: &Path) -> bool {
        let secs = d.secs(d.len());
        let same = |was: &Path| sugar_decode::seconds(was).is_some_and(|w| (w - secs).abs() < 0.01);
        match home {
            Home::Channel(was) => {
                let same = same(was);
                let mut found = false;
                for c in &mut self.project.channels {
                    if let Sound::Sample(p, e) = &mut c.sound
                        && p == was
                    {
                        *p = path.to_owned();
                        // Its trim was a share of the old length.
                        if !same {
                            (e.start, e.end) = (0.0, 1.0);
                        }
                        found = true;
                    }
                }
                found
            }
            Home::Clip(was, at) => {
                let steps = |secs: f64| (secs / self.project.seconds_per_step()).ceil().max(1.0) as u32;
                let old = sugar_decode::seconds(was).map(steps);
                let len = steps(secs);
                let plays = |c: &&mut crate::create::Clip| c.at == *at && c.kind == Kind::Audio(was.clone());
                let Some(c) = self.project.clips.iter_mut().find(plays) else { return false };
                for t in c.takes.iter_mut().filter(|t| *t == was) {
                    *t = path.to_owned();
                }
                c.kind = Kind::Audio(path.to_owned());
                // A clip that showed all of the sound shows all of it still.
                if c.offset == 0 && old.is_some_and(|o| c.len.abs_diff(o) <= 1) {
                    c.len = len;
                    c.fades = (c.fades.0.min(len), c.fades.1.min(len));
                }
                true
            }
            Home::Nowhere => false,
        }
    }

    /// Takes in what the workers have done.
    pub(super) fn ed_tick(&mut self, s: &mut State) {
        if let Some((home, name, slot)) = self.editor.opening.take() {
            match taken(&slot) {
                Some(Ok(d)) => self.editor.open = Some(Box::new(Session::new(home, name, d))),
                Some(Err(e)) => say(s, e),
                None => self.editor.opening = Some((home, name, slot)),
            }
        }
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        e.listen();
        e.look();
        let Some(got) = e.job.as_ref().and_then(|j| taken(&j.slot)) else { return };
        let Some(job) = e.job.take() else { return };
        match (got, job.want) {
            (Err(why), _) => say(s, why),
            (Ok(Got::Files(files)), Want::Save(to)) => self.ed_saved(s, to, &job.span, files),
            (Ok(Got::Work(done)), Want::Try) => {
                let mut d = Doc::new(done.sound);
                if let Some(t) = &done.tail {
                    d.mix(d.len(), t);
                }
                self.ed_sound(s, Some((d.rate, d.pieces)));
            }
            (Ok(Got::Work(done)), _) => {
                let mut d = e.doc().clone();
                let n = done.sound.len();
                d.replace(job.span.clone(), doc::whole(done.sound));
                if let Some(t) = &done.tail {
                    d.mix(job.span.start + n, t);
                }
                if let Some(r) = &mut e.sel {
                    *r = job.span.start..job.span.start + n;
                }
                e.push(job.label, d);
                if let Some(t) = done.said {
                    say(s, t);
                }
                // What plays goes on with the sound as it is now.
                if let Some(at) = self.booth.as_ref().and_then(|b| b.playing())
                    && at < e.doc().len()
                    && let Some(b) = &mut self.booth
                {
                    let span = if e.looped { e.span() } else { at..e.span().end.max(at) };
                    b.play(&e.doc().pieces, e.doc().rate, span, e.looped);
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
            (Ed::Overview, Some(Grab::Overview(hold))) => {
                let at = f64::from((x - e.over.x) / e.over.w.max(1.0)) * e.doc().len() as f64;
                e.view(at - hold, e.per);
            }
            (Ed::Knob(n), Some(Grab::Knob(v))) => {
                if let Some(k) = e.fx.knobs.get_mut(usize::from(n)) {
                    *k = (v + (x - tap.0 - y + tap.1) / 240.0).clamp(0.0, 1.0);
                }
            }
            _ => {}
        }
    }

    /// A finger lifted from the waveform: a tap puts the cursor, twice picks the slice under it.
    pub(super) fn ed_release(&mut self, t: Ed, at: (f32, f32)) {
        let tap = self.tap;
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let grab = e.grab.take();
        if e.pinch.take().is_some() || t != Ed::Wave {
            return;
        }
        if (at.0 - tap.0).abs() >= PICKS || !matches!(grab, Some(Grab::Pick(..))) {
            return;
        }
        let here = e.frame_at(at.0);
        let twice = e.tapped.is_some_and(|(when, x)| crate::clock::elapsed(when) < TWICE && (x - at.0).abs() < 24.0);
        if twice {
            (e.sel, e.tapped) = (Some(e.doc().region_at(here)).filter(|r| r.len() > 1), None);
        } else {
            (e.sel, e.band) = (None, None);
            e.cursor = e.snapped(here);
            e.tapped = Some((crate::clock::now(), at.0));
        }
    }

    /// Two fingers on the waveform zoom it by the gap between them and move it with their middle.
    pub(super) fn ed_pinch(&mut self, a: (f32, f32), b: (f32, f32)) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let (gap, mid) = ((a.0 - b.0).abs().max(20.0), (a.0 + b.0) * 0.5);
        let (at, per, was) = match e.pinch {
            Some(p) => p,
            None => {
                // What the first finger began to pick is taken back.
                if let Some(Grab::Pick(..) | Grab::Edge(_)) = e.grab.take() {
                    e.sel = e.was.take();
                }
                let p = (e.from + f64::from(mid - e.wave.x) * e.per, e.per, gap);
                e.pinch = Some(p);
                p
            }
        };
        e.view(e.from, per * f64::from(was / gap));
        e.view(at - f64::from(mid - e.wave.x) * e.per, e.per);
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
        let editing = self.editing();
        let Some(e) = self.editor.open.as_deref_mut().filter(|_| editing) else { return false };
        let to = if back { e.hist.at().checked_sub(1) } else { Some(e.hist.at() + 1) };
        if e.job.is_none() && to.is_some_and(|i| e.hist.go(i)) {
            e.settle();
        }
        true
    }

    pub(super) fn ed_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if !self.editing() || self.editor.open.is_none() {
            return false;
        }
        let t = match key {
            Key::Space => Ed::Play,
            Key::Char('x') if m.ctrl => Ed::Cut,
            Key::Char('c') if m.ctrl => Ed::Copy,
            Key::Char('v') if m.ctrl && m.shift => Ed::PasteMix,
            Key::Char('v') if m.ctrl => Ed::Paste,
            Key::Char('a') if m.ctrl => Ed::All,
            Key::Char('t') if m.ctrl => Ed::Crop,
            Key::Char('s') if m.ctrl => Ed::Keep,
            Key::Delete | Key::Backspace if m.shift => Ed::Do(Act::Silence),
            Key::Delete | Key::Backspace => Ed::Delete,
            Key::Char('m') if !m.ctrl => Ed::Mark,
            Key::Char('l') if !m.ctrl => Ed::Loop,
            Key::Char('r') if !m.ctrl => Ed::Rec,
            Key::Char('s') if !m.ctrl => Ed::Spectrum,
            Key::Char('z') if !m.ctrl => Ed::Zoom,
            Key::Char(c @ '1'..='7') if !m.ctrl => Ed::Tab(c as u8 - b'1'),
            Key::Escape | Key::Home | Key::End | Key::Left | Key::Right => {
                let Some(e) = self.editor.open.as_deref_mut() else { return false };
                let n = e.doc().len();
                let by = ((e.per * if m.shift { 100.0 } else { 10.0 }) as usize).max(1);
                e.cursor = match key {
                    Key::Home => 0,
                    Key::End => n,
                    Key::Left => e.cursor.saturating_sub(by),
                    Key::Right => (e.cursor + by).min(n),
                    _ => e.cursor,
                };
                (e.sel, e.band, e.list) = (None, None, false);
                // The view follows a cursor that leaves it.
                let x = e.x_of(e.cursor);
                if x < e.wave.x || x > e.wave.x + e.wave.w {
                    e.view(e.cursor as f64 - e.per * f64::from(e.wave.w) * 0.5, e.per);
                }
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
        let playing = self.booth.as_ref().and_then(|b| b.playing());
        let taking = self.rec.recording().then(|| format!("Stop {:.1}s", self.rec.seconds()));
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
            ("Spectrum", e.spectral, Cr::Edit(Ed::Spectrum)),
            (snap, e.snap != Snap::Off, Cr::Edit(Ed::Snap)),
            (if e.sel.is_some() { "Zoom" } else { "Fit" }, false, Cr::Edit(Ed::Zoom)),
            ("All", false, Cr::Edit(Ed::All)),
            ("History", e.list, Cr::Edit(Ed::History)),
            ("Done", false, Cr::Edit(Ed::Done)),
        ];
        let (_, top) = self.tool_row(p, s, r, &items);
        let r = Rect::new(r.x, r.y + top, r.w, r.h - top);
        // The buttons stand at the bottom, as high as they need; the sound has all the rest.
        let tools = e.tools(self.editor.clip.is_some());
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
        kit::tabs(p, s, tabs, &TABS, (e.tab, e.tab as f32), |n| Target::Create(Cr::Edit(Ed::Tab(n as u8))));
        e.sound(p, s, Rect::new(r.x + kit::S2, r.y, r.w - 2.0 * kit::S2, tabs.y - r.y - kit::S1), playing);
        if e.list {
            e.steps(p, s, Rect::new(r.x + kit::S2, r.y, r.w - 2.0 * kit::S2, tabs.y - r.y - kit::S1));
        }
        self.editor.open = Some(e);
    }
}

const EFFECT: usize = 4;
/// A knob's cell.
const KNOB: f32 = 60.0;
/// The overview, the ruler and the line of readouts round the waveform.
const OVER: f32 = 22.0;
const RULER: f32 = 18.0;
const TOLD: f32 = 16.0;
/// The least height the waveform keeps.
const LEAST: f32 = 84.0;

impl Session {
    /// The open tab's buttons.
    fn tools(&self, clip: bool) -> Vec<Item<'static>> {
        use row::{button, plain, stepper};
        let ed = Cr::Edit;
        let act = |l: &'static str, a: Act| plain(l, ed(Ed::Do(a)));
        let step = |l: String, p: Par| stepper(l, ed(Ed::Step(p, -1)), ed(Ed::Step(p, 1)));
        let v = |p| self.val(p);
        let lit = |on: bool| if on { Look::On(kit::SUGAR) } else { Look::Plain };
        match self.tab {
            0 => {
                let mut all: Vec<Item<'static>> =
                    [("Cut", Ed::Cut), ("Copy", Ed::Copy)].map(|(l, t)| plain(l, ed(t))).into();
                if clip {
                    all.extend([plain("Paste", ed(Ed::Paste)), plain("Mix in", ed(Ed::PasteMix))]);
                }
                all.extend([plain("Delete", ed(Ed::Delete)), plain("Crop", ed(Ed::Crop))]);
                all.extend([act("Silence", Act::Silence), act("Reverse", Act::Reverse)]);
                all.extend([act("Fade in", Act::FadeIn), act("Fade out", Act::FadeOut), plain("Mark", ed(Ed::Mark))]);
                all
            }
            1 => vec![
                step(format!("{:+.0} dB", v(Par::Gain)), Par::Gain),
                act("Gain", Act::Gain),
                step(format!("{:.0} dB PEAK", v(Par::Peak)), Par::Peak),
                act("Normalize", Act::Normalize),
                step(format!("{:.0} LUFS", v(Par::Loudness)), Par::Loudness),
                act("Loudness", Act::Loudness),
                act("Fade in", Act::FadeIn),
                act("Fade out", Act::FadeOut),
                plain(format!("Curve {}", CURVES[usize::from(self.curve)]), ed(Ed::Curve)),
                step(format!("{:.0}% wide", v(Par::Width)), Par::Width),
                act("Width", Act::Width),
                act("Mono", Act::Mono),
                act("Swap L/R", Act::Swap),
                act("Invert", Act::Invert),
                act("Centre", Act::Centre),
            ],
            2 => vec![
                step(format!("Length {:.0}%", v(Par::Length)), Par::Length),
                step(format!("Pitch {:+.0}", v(Par::Pitch)), Par::Pitch),
                plain("Hear", ed(Ed::Try(Act::Stretch))),
                act("Stretch", Act::Stretch),
                step(format!("Tape {:.0}%", v(Par::Speed)), Par::Speed),
                act("Speed", Act::Speed),
                act("Fit tempo", Act::FitTempo),
                act("Fit key", Act::FitKey),
            ],
            3 => {
                let mut all = vec![
                    button(
                        if self.noise.is_some() { "Noise learnt" } else { "Learn noise" },
                        lit(self.noise.is_some()),
                        ed(Ed::Learn),
                    ),
                    step(format!("-{:.0} dB NOISE", v(Par::Denoise)), Par::Denoise),
                    plain("Hear", ed(Ed::Try(Act::Denoise))),
                    act("Denoise", Act::Denoise),
                    step(format!("Clicks {:.0}%", v(Par::Clicks)), Par::Clicks),
                    act("Declick", Act::Declick),
                    act("Unclip", Act::Declip),
                    act("Hum", Act::Dehum),
                    step(format!("Under {:.0} dB", v(Par::Gate)), Par::Gate),
                    act("Gate", Act::Gate),
                    act("Trim ends", Act::TrimEnds),
                ];
                if self.spectral {
                    all.extend([
                        act("Erase box", Act::Erase),
                        act("Only box", Act::Isolate),
                        step(format!("Box {:+.0} dB", v(Par::BoxGain)), Par::BoxGain),
                        act("Set box", Act::BoxGain),
                    ]);
                }
                all
            }
            EFFECT => {
                let name = insert_name(self.fx.kind).to_uppercase();
                let mut all = vec![stepper(name, ed(Ed::Effect(-1)), ed(Ed::Effect(1)))];
                all.extend([plain("Hear", ed(Ed::Try(Act::Effect))), act("Put on", Act::Effect)]);
                all.extend([act("Voice only", Act::Voice), act("No voice", Act::NoVoice)]);
                all
            }
            5 => vec![
                plain("Mark", ed(Ed::Mark)),
                plain("Beats", ed(Ed::Beats)),
                step(format!("Sense {:.0}%", v(Par::Sense)), Par::Sense),
                plain("Hits", ed(Ed::Hits)),
                plain("Clear", ed(Ed::Unmark)),
                button("Slices to keys", Look::On(kit::SUGAR), ed(Ed::Keys)),
                plain("To channels", ed(Ed::Channels)),
            ],
            _ => vec![
                button("Keep", Look::On(kit::SUGAR), ed(Ed::Keep)),
                plain("New channel", ed(Ed::NewChannel)),
                plain("To song", ed(Ed::ToSong)),
                plain("Save file", ed(Ed::ToFile)),
            ],
        }
    }

    /// The effect's knobs, as many as fit; the rest a page on.
    fn knobs(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let descs = render::insert_descs(self.fx.kind);
        let n = descs.len().min(KNOBS);
        let fit = ((r.w / KNOB) as usize).max(2);
        let per = if n > fit { fit - 1 } else { fit };
        let pages = n.div_ceil(per).max(1);
        self.page %= pages;
        let first = self.page * per;
        for (k, d) in descs.iter().enumerate().take(n).skip(first).take(per) {
            let b = Rect::new(r.x + (k - first) as f32 * KNOB, r.y, KNOB, KNOB);
            look::knob(p, b.x + KNOB * 0.5, b.y + 24.0, 18.0, self.fx.knobs[k], look::hue(k), d.name);
            hit(s, b, Target::Create(Cr::Edit(Ed::Knob(k as u8))));
        }
        if pages > 1 {
            let b = Rect::new(r.x + per as f32 * KNOB, r.y + 6.0, KNOB, TOUCH);
            let label = format!("{}/{pages}", self.page + 1);
            kit::button(p, s, b, &label, Look::Plain, Target::Create(Cr::Edit(Ed::KnobPage)));
        }
    }

    fn press(&mut self, (x, y): (f32, f32)) {
        self.was = self.sel.clone();
        let near = |f: usize| (self.x_of(f) - x).abs();
        if let Some(r) = self.sel.clone() {
            let (a, b) = (near(r.start), near(r.end));
            if a.min(b) < NEAR && !self.spectral {
                self.grab = Some(Grab::Edge(b <= a));
                return;
            }
        }
        self.grab = Some(Grab::Pick(self.snapped(self.frame_at(x)), y));
    }

    fn drag(&mut self, tap: (f32, f32), (x, y): (f32, f32)) {
        // Held past an end, the view runs on that way.
        let past = (x - self.wave.x - self.wave.w).max(0.0) + (x - self.wave.x).min(0.0);
        if past != 0.0 {
            self.view(self.from + f64::from(past) * self.per * 0.25, self.per);
        }
        let to = self.snapped(self.frame_at(x));
        match self.grab {
            Some(Grab::Pick(from, y0)) if (x - tap.0).abs() >= PICKS => {
                self.sel = Some(from.min(to)..from.max(to)).filter(|r| r.len() > 1);
                if let Some(r) = &self.sel {
                    self.cursor = r.start;
                }
                if self.spectral {
                    let hz =
                        |y: f32| spectrum::pitch_at(1.0 - ((y - self.wave.y) / self.wave.h.max(1.0)).clamp(0.0, 1.0));
                    let (a, b) = (hz(y0.max(y)), hz(y0.min(y)));
                    self.band = ((y - y0).abs() >= PICKS).then_some((a, b));
                }
            }
            Some(Grab::Edge(end)) => {
                if let Some(r) = self.sel.clone() {
                    let (still, moved) = if end { (r.start, to) } else { (r.end, to) };
                    // Pulled past the other end, it becomes that end.
                    if (moved > still) != end && moved != still {
                        self.grab = Some(Grab::Edge(!end));
                    }
                    self.sel = Some(still.min(moved)..still.max(moved)).filter(|r| r.len() > 1).or(Some(r));
                    self.cursor = self.sel.as_ref().map_or(self.cursor, |r| r.start);
                }
            }
            _ => {}
        }
    }

    /// The overview, the ruler, the waveform or spectrum with what is picked on it, and the readouts, in `r`.
    fn sound(&mut self, p: &mut Painter, s: &mut State, r: Rect, playing: Option<usize>) {
        let wave = Rect::new(r.x, r.y + OVER + RULER, r.w, (r.h - OVER - RULER - TOLD).max(40.0));
        let (new, all) = (self.wave.w != wave.w, self.per >= self.fit() * 0.999);
        (self.wave, self.over) = (wave, Rect::new(r.x, r.y, r.w, OVER));
        if new {
            // Seen for the first time, or at another width: all of it stays in view if it was.
            self.view(self.from, if all { 0.0 } else { self.per });
        }
        self.look();
        self.overview(p, s, playing);
        self.ruler(p, Rect::new(r.x, r.y + OVER, r.w, RULER));
        p.rect(wave.x, wave.y, wave.w, wave.h, kit::R2, kit::INK0);
        hit(s, wave, Target::Create(Cr::Edit(Ed::Wave)));
        if self.doc().is_empty() {
            return kit::centred(p, wave, kit::BODY, "Empty: record with REC, or paste");
        }
        let inside = |x: f32| x.clamp(wave.x, wave.x + wave.w);
        if let Some(q) = &self.sel {
            let (a, b) = (inside(self.x_of(q.start)), inside(self.x_of(q.end)));
            p.rect(a, wave.y, (b - a).max(1.0), wave.h, 0.0, fade(kit::SUGAR, 0x14));
        }
        if self.spectral && self.picture(p) {
            p.layer();
        } else {
            self.waveform(p, wave);
        }
        let line = |p: &mut Painter, frame: usize, w: f32, tint: u32| {
            let x = self.x_of(frame);
            if x >= wave.x - 1.0 && x <= wave.x + wave.w + 1.0 {
                p.rect(x - w * 0.5, wave.y, w, wave.h, 0.0, tint);
            }
        };
        for m in &self.doc().marks {
            line(p, *m, 1.0, fade(kit::AUDIO, 0xc0));
            let x = self.x_of(*m);
            if x >= wave.x && x + 8.0 <= wave.x + wave.w {
                p.tri([(x, wave.y), (x + 8.0, wave.y), (x, wave.y + 8.0)], 0.5, kit::AUDIO);
            }
        }
        match (&self.sel, self.band.filter(|_| self.spectral)) {
            (Some(q), Some((lo, hi))) => {
                let (a, b) = (inside(self.x_of(q.start)), inside(self.x_of(q.end)));
                let y = |hz: f32| wave.y + (1.0 - spectrum::height_of(hz).clamp(0.0, 1.0)) * wave.h;
                p.outlined(
                    a,
                    y(hi),
                    (b - a).max(2.0),
                    (y(lo) - y(hi)).max(2.0),
                    1.0,
                    fade(kit::TEXT, 0x20),
                    1.5,
                    kit::TEXT,
                );
            }
            (Some(q), None) => {
                for f in [q.start, q.end] {
                    line(p, f, 2.0, kit::SUGAR);
                }
            }
            (None, _) => line(p, self.cursor, 1.5, kit::TEXT),
        }
        if let Some(at) = playing {
            line(p, at, 2.0, kit::PLAY);
        }
        self.told(p, Rect::new(r.x, wave.y + wave.h, r.w, TOLD));
    }

    /// Draws the spectrum's last picture where its sound is now; false while there is none.
    fn picture(&mut self, p: &mut Painter) -> bool {
        let wave = self.wave;
        let Some(pic) = &mut self.pic else { return false };
        let (w, h) = pic.size;
        if let Some(px) = pic.px.take() {
            p.pictures.set(pic.key, w, h, &px);
        }
        // Moved or zoomed since, it is drawn where it belongs until the new one is there.
        let per = pic.of.2 * f64::from(wave.w) / w as f64;
        let col = |x: f64| (self.from + x * self.per - pic.of.1) / per;
        let (a, b) = (col(0.0).clamp(0.0, w as f64).floor(), col(f64::from(wave.w)).clamp(0.0, w as f64).ceil());
        let x = |col: f64| wave.x + ((pic.of.1 + col * per - self.from) / self.per) as f32;
        let (x0, x1) = (x(a).max(wave.x), x(b).min(wave.x + wave.w));
        if b <= a || x1 <= x0 {
            return false;
        }
        let cut = [a as u16, 0, (b - a) as u16, h as u16];
        let drawn = p.picture_cut(pic.key, cut, (x0, wave.y, x1 - x0, wave.h), 0.0, u32::MAX);
        if !drawn {
            // Another picture took its place: made again.
            self.pic = None;
        }
        drawn
    }

    /// Columns of the sound, both sides when it is high enough; joined dots once single samples show.
    fn waveform(&mut self, p: &mut Painter, r: Rect) {
        let wide = (r.w / 1600.0).max(1.0);
        let n = (r.w / wide) as usize;
        let of = (self.hist.id(), self.from, self.per, n);
        if self.cols.0 != Some(of) {
            let mut cols = std::mem::take(&mut self.cols.1);
            self.doc().columns(self.from, self.per * f64::from(wide), n, &mut cols);
            self.cols = (Some(of), cols);
        }
        let two = r.h >= 150.0;
        let lanes: &[usize] = if two { &[0, 2] } else { &[0] };
        let h = r.h / lanes.len() as f32;
        for (k, &side) in lanes.iter().enumerate() {
            let mid = r.y + h * (k as f32 + 0.5);
            let tall = h * 0.48;
            p.rect(r.x, mid - 0.5, r.w, 1.0, 0.0, kit::LINE_SOFT);
            let ends = |c: &Peak| {
                let (lo, hi) = if two { (c[side], c[side + 1]) } else { (c[0].min(c[2]), c[1].max(c[3])) };
                (mid - hi.clamp(-1.0, 1.0) * tall, mid - lo.clamp(-1.0, 1.0) * tall)
            };
            let picked = |x: f32| self.sel.as_ref().is_none_or(|q| x >= self.x_of(q.start) && x <= self.x_of(q.end));
            if self.per < 0.5 {
                let mut last = None;
                let to = self.frame_at(r.x + r.w) + 1;
                let first = self.from as usize;
                let near = self.doc().read(first..to + 1);
                let own = if side == 0 { &near.left } else { &near.right };
                for (i, v) in own.iter().enumerate() {
                    let at = (self.x_of(first + i), mid - v.clamp(-1.0, 1.0) * tall);
                    if at.0 < r.x || at.0 > r.x + r.w {
                        continue;
                    }
                    if let Some(l) = last.replace(at) {
                        p.line(l, at, 1.5, kit::SUGAR);
                    }
                    if self.per < 0.2 {
                        p.disc(at.0, at.1, 2.5, kit::TEXT, kit::SUGAR);
                    }
                }
                continue;
            }
            for (i, c) in self.cols.1.iter().enumerate() {
                let x = r.x + i as f32 * wide;
                let (a, b) = ends(c);
                let over = c[0].min(c[2]) < -1.0 || c[1].max(c[3]) > 1.0;
                let tint = match (over, picked(x)) {
                    (true, _) => kit::REC,
                    (_, true) => kit::SUGAR,
                    _ => fade(kit::SUGAR, 0x90),
                };
                p.rect(x, a, wide, (b - a).max(1.0), 0.0, tint);
            }
        }
    }

    /// All of the sound, small, with what is in view framed.
    fn overview(&mut self, p: &mut Painter, s: &mut State, playing: Option<usize>) {
        let r = self.over;
        let n = (r.w / 2.0) as usize;
        let len = self.doc().len().max(1);
        if self.whole.0 != Some((self.hist.id(), n)) {
            let mut cols = std::mem::take(&mut self.whole.1);
            self.doc().columns(0.0, len as f64 / n.max(1) as f64, n, &mut cols);
            self.whole = (Some((self.hist.id(), n)), cols);
        }
        p.rect(r.x, r.y + 1.0, r.w, r.h - 3.0, kit::R1, kit::INK2);
        let mid = r.y + r.h * 0.5 - 0.5;
        for (i, c) in self.whole.1.iter().enumerate() {
            let v = c[1].max(c[3]).max(-c[0].min(c[2])).min(1.0) * (r.h - 6.0) * 0.5;
            p.rect(r.x + i as f32 * 2.0, mid - v, 1.5, (v * 2.0).max(1.0), 0.0, kit::TEXT3);
        }
        let at = |f: f64| r.x + (f / len as f64) as f32 * r.w;
        let seen = (at(self.from), at((self.from + self.per * f64::from(self.wave.w)).min(len as f64)));
        p.outlined(seen.0, r.y, (seen.1 - seen.0).max(4.0), r.h - 1.0, kit::R1, fade(kit::TEXT, 0x08), 1.0, kit::TEXT2);
        if let Some(q) = &self.sel {
            let (a, b) = (at(q.start as f64), at(q.end as f64));
            p.rect(a, r.y + r.h - 4.0, (b - a).max(1.0), 3.0, 1.0, kit::SUGAR);
        }
        if let Some(f) = playing {
            p.rect(at(f as f64), r.y, 1.5, r.h - 1.0, 0.0, kit::PLAY);
        }
        // The strip is thin: touched a little above and below it too.
        hit(s, Rect::new(r.x, r.y - 6.0, r.w, r.h + RULER + 6.0), Target::Create(Cr::Edit(Ed::Overview)));
    }

    fn ruler(&self, p: &mut Painter, r: Rect) {
        let rate = f64::from(self.doc().rate.max(1.0));
        let per = self.per / rate;
        // The shortest round step at least a label apart.
        let step =
            [0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 60.0, 120.0, 300.0];
        let step = step.into_iter().find(|s| s / per >= 72.0).unwrap_or(600.0);
        let from = self.from / rate;
        let mut k = (from / step).ceil();
        loop {
            let x = r.x + ((k * step - from) / per) as f32;
            if x > r.x + r.w - 40.0 {
                break;
            }
            p.rect(x, r.y + r.h - 6.0, 1.0, 6.0, 0.0, kit::TEXT3);
            let t = k * step;
            let label = if step >= 1.0 {
                format!("{}:{:02}", (t / 60.0) as u32, (t % 60.0) as u32)
            } else {
                clock(t).trim_end_matches('0').trim_end_matches('.').to_owned()
            };
            p.text(x + 3.0, r.y + 12.0, kit::SMALL, &label);
            k += 1.0;
        }
        // The beats heard, while there is room between them.
        let Some(g) = self.heard.and_then(|h| h.grid).filter(|_| self.snap == Snap::Beat) else { return };
        let beat = g.beat_frames(self.doc().rate as u32);
        if beat / self.per < 6.0 {
            return;
        }
        let mut b = g.first_beat + ((self.from - g.first_beat) / beat).ceil() * beat;
        while (b - self.from) / self.per <= f64::from(r.w) {
            p.rect(r.x + ((b - self.from) / self.per) as f32, r.y + r.h - 3.0, 1.5, 3.0, 0.0, kit::SUGAR);
            b += beat;
        }
    }

    /// The line of readouts: what is picked and how long, how loud, the tempo and key, the work under way.
    fn told(&mut self, p: &mut Painter, r: Rect) {
        let q = self.span();
        if self.peak.0.as_ref() != Some(&(self.hist.id(), q.clone())) {
            let mut one = Vec::new();
            self.doc().columns(q.start as f64, q.len().max(1) as f64, 1, &mut one);
            let c = one.first().copied().unwrap_or_default();
            self.peak = (Some((self.hist.id(), q.clone())), c[1].max(c[3]).max(-c[0].min(c[2])));
        }
        let d = self.doc();
        let mut line = match &self.sel {
            Some(q) => format!("{} to {} ({} s)", clock(d.secs(q.start)), clock(d.secs(q.end)), clock(d.secs(q.len()))),
            None => format!("{} of {}", clock(d.secs(self.cursor)), clock(d.secs(d.len()))),
        };
        let mut and = |t: Cow<'_, str>| {
            line.push_str("   ");
            line.push_str(&t);
        };
        and(format!("peak {:.1} dB", ops::level(self.peak.1)).into());
        if let Some((lo, hi)) = self.band {
            and(format!("{lo:.0} to {hi:.0} Hz").into());
        }
        if let Some(h) = self.heard {
            if let Some(g) = h.grid {
                and(format!("{:.1} BPM", g.bpm).into());
            }
            if let Some((tonic, minor)) = h.key {
                and(sugar_analysis::Key { tonic, minor }.name().into());
            }
        }
        and(format!("{:.1} kHz", d.rate / 1000.0).into());
        if let Some(j) = &self.job {
            and(format!("{} {:.0} s...", j.label, crate::clock::elapsed(j.since).as_secs_f32()).into());
        } else if self.dirty() {
            and("not kept".into());
        }
        p.text_in(r.x + 2.0, r.y + 12.0, r.w - 4.0, kit::SMALL, &line);
    }

    /// The steps so far, newest at the bottom, to jump to any.
    fn steps(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let labels: Vec<&str> = self.hist.labels().collect();
        let n = labels.len().min((r.h / TOUCH) as usize).max(1);
        let first = (self.hist.at() + 1 + n / 2).clamp(n, labels.len()) - n;
        let w = r.w.min(280.0);
        let b = Rect::new(r.x + r.w - w, r.y, w, n as f32 * TOUCH);
        p.layer();
        p.outlined(b.x, b.y, b.w, b.h, kit::R3, kit::INK2, 1.0, kit::LINE);
        for (row, (i, l)) in labels.iter().enumerate().skip(first).take(n).enumerate() {
            let q = Rect::new(b.x, b.y + row as f32 * TOUCH, b.w, TOUCH);
            if i == self.hist.at() {
                p.rect(q.x + 2.0, q.y + 2.0, q.w - 4.0, q.h - 4.0, kit::R2, kit::INK4);
            }
            let ink = if i > self.hist.at() { kit::TEXT3 } else { kit::TEXT };
            p.text_in(q.x + kit::S3, q.y + 29.0, q.w - 2.0 * kit::S3, Style { colour: ink, ..kit::BODY }, l);
            hit(s, q, Target::Create(Cr::Edit(Ed::Go(i as u16))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::RACK;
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
        write(&path, RATE as f32, &doc::whole(Sample::mono(RATE as f32, x)), &[]).unwrap();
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
    fn a_part_dragged_over_is_cut_pasted_undone_and_the_channel_keeps_the_result() {
        let (mut s, dir) = opened("cut", (0..RATE).map(|i| i as f32 / RATE as f32).collect());
        ed(&mut s).snap = Snap::Off;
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
        assert_eq!((ed(&mut s).hist.at(), ed(&mut s).doc().len()), (0, RATE), "the transport's UNDO steps the editor");
        s.create_press(Cr::Redo, (0.0, 0.0));
        press(&mut s, Ed::Keep);
        settle(&mut s);
        let c = s.create.channel;
        let Sound::Sample(path, e) = s.create.project.channels[c].sound.clone() else { panic!() };
        assert!(path.starts_with(dir.join("create")) && (e.start, e.semis) == (0.0, 2), "{path:?} {e:?}");
        assert_eq!(sugar_decode::file(&path).unwrap().frames.len(), RATE - left);
        press(&mut s, Ed::Done);
        assert!(!s.create.editing(), "kept, it leaves at once");
        done(dir);
    }

    #[test]
    fn work_runs_away_from_the_screen_and_an_unkept_sound_asks_before_it_goes() {
        let (mut s, dir) = opened("work", vec![0.25; RATE]);
        press(&mut s, Ed::Do(Act::Normalize));
        assert!(ed(&mut s).job.is_some());
        press(&mut s, Ed::Do(Act::Reverse));
        settle(&mut s);
        assert_eq!(ed(&mut s).hist.labels().collect::<Vec<_>>(), ["Opened", "Normalize"], "one at a time");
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
        assert!((whole / e.per - 4.0).abs() < 0.01 && e.sel.is_none());
        assert!(e.frame_at(mid).abs_diff(RATE * 5) < 200, "{}", e.frame_at(mid));
        assert!(s.create.ed_wheel(mid, r.y + 9.0, 1.0, true) && ed(&mut s).per < whole / 4.0);
        let from = ed(&mut s).from;
        assert!(s.create.ed_wheel(mid, r.y + 9.0, -50.0, false) && ed(&mut s).from > from);
        done(dir);
    }

    #[test]
    fn every_tool_is_on_the_screen_with_room_to_touch_and_none_covers_another() {
        let (mut s, dir) = opened("paint", (0..RATE).map(|i| (i as f32 * 0.3).sin()).collect());
        s.create.editor.clip = Some((RATE as f32, ed(&mut s).doc().pieces.clone()));
        for (w, h) in [(772.0, 360.0), (890.0, 411.0), (412.0, 915.0), (1600.0, 1000.0)] {
            for (tab, name) in TABS.iter().enumerate() {
                for spectral in [false, true] {
                    (ed(&mut s).tab, ed(&mut s).spectral) = (tab, spectral);
                    super::super::tests::paint_at(&mut s, w, h);
                    settle(&mut s);
                    super::super::tests::paint_at(&mut s, w, h);
                    let wave = ed(&mut s).wave;
                    assert!(wave.h >= 70.0, "{name} at {w}x{h}: {wave:?}");
                    let is =
                        |t: Target| matches!(t, Target::Create(Cr::Edit(e)) if !matches!(e, Ed::Wave | Ed::Overview));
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
        for (tag, w, h, scale) in
            [("phone", 2316u32, 1080u32, 2.6f32), ("tall", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)]
        {
            for (tab, name) in TABS.iter().enumerate() {
                (ed(&mut s).tab, ed(&mut s).spectral, ed(&mut s).rows) = (tab, tab == 3, 0);
                let (lw, lh) = (w as f32 / scale, h as f32 / scale);
                super::super::tests::paint_at(&mut s, lw, lh);
                drag(&mut s, 0.2, 0.45);
                ed(&mut s).band = (tab == 3).then_some((300.0, 900.0));
                settle(&mut s);
                super::super::tests::shot(
                    &mut s,
                    (w, h, scale),
                    &format!("{out}/{tag}-edit-{}.ppm", name.to_lowercase()),
                );
            }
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
            Op::Denoise(None, 18.0),
            Op::Band((300.0, 900.0), 0.0, 1.0),
            Op::Declick(0.5),
            Op::Declip,
            Op::Dehum,
            Op::Speed(1.1),
            Op::Stretch(1.1, 0.0),
            Op::Effect(Box::new(djsugar_studio::fx::EffectSpec::new(EffectKind::Reverb))),
        ] {
            time(op.name(), &mut || drop(op.run(&s, 0, 0)));
        }
        time("find hits", &mut || drop(Onsets::find(&s).at(0.6)));
        time("picture 900 by 300", &mut || {
            let read =
                |at: i64, n: usize| (0..n).map(|i| s.left[((at.max(0) as usize) + i).min(s.len() - 1)]).collect();
            drop(spectrum::picture(read, rate, (0.0, 16_000.0), 900, 300));
        });
    }
}
